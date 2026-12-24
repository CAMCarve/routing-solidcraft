//! Burning a picture with a laser: straight lines across it, the power following how dark it is, or
//! dots at one power for a laser whose power can't vary.
//!
//! The picture is read in a grid of square dots a line spacing wide, turned to the lines' angle.
//! Each line is a pass, split where there is enough white to cross at full speed; the power of each
//! of its moves is in [`Toolpath::powers`].
//!
//! Experimental: not yet tried on a real laser.

use cad_geom::det;
use cad_values::{Vec2, Vec3};

use super::image::{Gray, ImageError, ImagePlace};
use super::laser::LASER_DARK_Z;
use super::{Move, Pass, Toolpath};

/// How dark parts are burned darker than light ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shading {
    /// The power follows the shade.
    #[default]
    Grayscale,
    /// Dots at full power, the closer the darker, each dot's error passed on to its neighbours.
    ErrorDiffusion,
    /// Dots at full power in a regular pattern.
    Ordered,
}

/// The laser picture's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct LaserPictureSpec {
    /// Where the picture lies.
    pub place: ImagePlace,
    /// Between lines, and the size of a dot along them, mm.
    pub line_spacing: f64,
    /// The lines' angle from X, degrees, counter-clockwise.
    pub line_angle_deg: f64,
    /// How shades are burned.
    pub shading: Shading,
    /// The power of the lightest shade that burns, as a share of the full power, 0 to 1. For
    /// [`Shading::Grayscale`].
    pub min_power: f64,
    /// How far the head runs on, the laser off, before and after each stretch, mm.
    pub overscan: f64,
    /// Every other line is burned running back.
    pub both_ways: bool,
    /// Long runs of white are crossed at full speed, not at the burning speed.
    pub skip_white: bool,
}

impl Default for LaserPictureSpec {
    fn default() -> Self {
        LaserPictureSpec {
            place: ImagePlace::default(),
            line_spacing: 0.1,
            line_angle_deg: 0.0,
            shading: Shading::Grayscale,
            min_power: 0.0,
            overscan: 2.0,
            both_ways: true,
            skip_white: true,
        }
    }
}

/// The finest line spacing, mm: a fifth of a diode laser's dot.
pub const MIN_PICTURE_SPACING: f64 = 0.02;
/// The longest overscan, mm.
pub const MAX_PICTURE_OVERSCAN: f64 = 100.0;
/// The most dots a picture is read as: 200 by 200 mm at 0.1 mm.
pub const MAX_PICTURE_DOTS: usize = 4_000_000;
/// The most moves a picture may be burned with.
pub const MAX_PICTURE_MOVES: usize = 1_000_000;
/// The shades of grayscale, white among them.
const SHADES: u8 = 64;
/// White of fewer dots than this is crossed at the burning speed: stopping for it takes longer.
const SHORT_WHITE: usize = 10;

/// Why a picture could not be burned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaserPictureError {
    /// The picture or its place.
    Image(ImageError),
    /// The line spacing is below [`MIN_PICTURE_SPACING`], or not a number.
    Spacing,
    /// The angle is not a finite number.
    Angle,
    /// The least power is outside 0 to 1.
    MinPower,
    /// The overscan is outside 0 to [`MAX_PICTURE_OVERSCAN`].
    Overscan,
    /// More dots than [`MAX_PICTURE_DOTS`].
    TooManyDots,
    /// More moves than [`MAX_PICTURE_MOVES`].
    TooManyMoves,
    /// Nothing to burn: white throughout.
    AllWhite,
    /// The caller's `stop` said so.
    Stopped,
}

impl std::fmt::Display for LaserPictureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LaserPictureError::Image(e) => write!(f, "{e}"),
            LaserPictureError::Spacing => {
                write!(f, "the line spacing must be at least {MIN_PICTURE_SPACING} mm")
            }
            LaserPictureError::Angle => f.write_str("the line angle must be a finite number"),
            LaserPictureError::MinPower => {
                f.write_str("the lowest power must be between 0 and the highest")
            }
            LaserPictureError::Overscan => {
                write!(f, "the overscan must be 0 to {MAX_PICTURE_OVERSCAN} mm")
            }
            LaserPictureError::TooManyDots => write!(
                f,
                "the picture is more than {MAX_PICTURE_DOTS} dots at this line spacing: widen the spacing or make the picture smaller"
            ),
            LaserPictureError::TooManyMoves => write!(
                f,
                "the picture takes more than {MAX_PICTURE_MOVES} moves at this line spacing: widen the spacing or make the picture smaller"
            ),
            LaserPictureError::AllWhite => {
                f.write_str("the picture is white throughout: nothing to burn")
            }
            LaserPictureError::Stopped => f.write_str("stopped"),
        }
    }
}

impl std::error::Error for LaserPictureError {}

impl LaserPictureSpec {
    /// Whether the numbers that need no picture can be burned with.
    pub fn validate(&self) -> Result<(), LaserPictureError> {
        if !(self.line_spacing.is_finite() && self.line_spacing >= MIN_PICTURE_SPACING) {
            return Err(LaserPictureError::Spacing);
        }
        if !self.line_angle_deg.is_finite() {
            return Err(LaserPictureError::Angle);
        }
        if !(0.0..=1.0).contains(&self.min_power) {
            return Err(LaserPictureError::MinPower);
        }
        if !(0.0..=MAX_PICTURE_OVERSCAN).contains(&self.overscan) {
            return Err(LaserPictureError::Overscan);
        }
        Ok(())
    }

    /// The power of a shade, 1 to [`SHADES`] less 1 from the lightest to black, of 255.
    fn power(&self, shade: u8) -> u8 {
        if shade == 0 {
            return 0;
        }
        let dark = f64::from(shade) / f64::from(SHADES - 1);
        let share = self.min_power + (1.0 - self.min_power) * dark;
        // At least 1: a burning move is never written as one with the laser off.
        (share * 255.0).round().clamp(1.0, 255.0) as u8
    }
}

/// The lines over the picture's rectangle: a grid of dots turned to their angle, `n` along a line
/// and `lines` across, centred on the rectangle's middle.
struct Dots {
    mid: Vec2,
    along: Vec2,
    across: Vec2,
    size: f64,
    n: usize,
    lines: usize,
}

impl Dots {
    fn new(w: f64, h: f64, p: &LaserPictureSpec) -> Result<Dots, LaserPictureError> {
        let (s, c) = det::sin_cos(p.line_angle_deg.to_radians());
        let size = p.line_spacing;
        // Whole dots only, so that lines along an edge stay inside it.
        let count = |extent: f64| (extent / size + 1e-6).floor().max(1.0);
        let n = count(w * c.abs() + h * s.abs());
        let lines = count(w * s.abs() + h * c.abs());
        // Not a number: a size too large to count.
        if (n * lines).is_nan() || n * lines > MAX_PICTURE_DOTS as f64 {
            return Err(LaserPictureError::TooManyDots);
        }
        Ok(Dots {
            mid: Vec2::new(p.place.x + w / 2.0, p.place.y + h / 2.0),
            along: Vec2::new(c, s),
            across: Vec2::new(-s, c),
            size,
            n: n as usize,
            lines: lines as usize,
        })
    }

    /// The point `i` dots along line `j`; a half is a dot's middle.
    fn at(&self, i: f64, j: usize) -> Vec2 {
        let u = (i - self.n as f64 / 2.0) * self.size;
        let v = (j as f64 + 0.5 - self.lines as f64 / 2.0) * self.size;
        self.mid + self.along * u + self.across * v
    }
}

/// The 8 by 8 ordered pattern's threshold at a dot, above 0 and below 1.
fn threshold(i: usize, j: usize) -> f64 {
    let (x, y) = (i % 8, j % 8);
    let q = x ^ y;
    let bit = |v: usize, b: usize| (v >> b) & 1;
    let rank = bit(q, 0) << 5
        | bit(y, 0) << 4
        | bit(q, 1) << 3
        | bit(y, 1) << 2
        | bit(q, 2) << 1
        | bit(y, 2);
    (rank as f64 + 0.5) / 64.0
}

/// Burns the picture, asking `stop` line by line whether to go on. The dots are as wide as the
/// lines are apart: the spot's own width is not taken off the ends of a stretch.
pub fn laser_picture(
    g: &Gray,
    p: &LaserPictureSpec,
    stop: &dyn Fn() -> bool,
) -> Result<Toolpath, LaserPictureError> {
    p.validate()?;
    p.place.check(g).map_err(LaserPictureError::Image)?;
    let (w, h) = (p.place.width, p.place.height(g));
    let dots = Dots::new(w, h, p)?;
    // A picture finer than the dots is averaged over them, or its detail would flicker.
    let g = g.shrink_to((w.max(h) / p.line_spacing).ceil() as usize);
    let mut out = Toolpath::default();
    let mut count = 0;
    // The errors passed on to this line and to the next, with a dot to spare at either end.
    let mut here = vec![0.0; dots.n + 2];
    let mut next = vec![0.0; dots.n + 2];
    let mut shades: Vec<u8> = Vec::with_capacity(dots.n);
    let mut back = false;
    for j in 0..dots.lines {
        if stop() {
            return Err(LaserPictureError::Stopped);
        }
        shades.clear();
        shades.resize(dots.n, 0);
        next.fill(0.0);
        for k in 0..dots.n {
            let i = if back { dots.n - 1 - k } else { k };
            let q = dots.at(i as f64 + 0.5, j);
            // Outside the picture, as a turned line's ends are, there is nothing to burn.
            let Some(light) = p.place.value(&g, q.x, q.y) else {
                continue;
            };
            let dark = 1.0 - light;
            let shade = match p.shading {
                Shading::Grayscale => (dark * f64::from(SHADES - 1)).round() as u8,
                Shading::Ordered => u8::from(dark > threshold(i, j)) * (SHADES - 1),
                Shading::ErrorDiffusion => {
                    let want = dark + here.get(i + 1).copied().unwrap_or(0.0);
                    let on = want >= 0.5;
                    let error = want - f64::from(u8::from(on));
                    // Floyd and Steinberg's shares: ahead, then behind, below and ahead below.
                    let (ahead, behind) = if back { (i, i + 2) } else { (i + 2, i) };
                    let share = |row: &mut [f64], at: usize, of: f64| {
                        if let Some(e) = row.get_mut(at) {
                            *e += error * of / 16.0;
                        }
                    };
                    share(&mut here, ahead, 7.0);
                    share(&mut next, behind, 3.0);
                    share(&mut next, i + 1, 5.0);
                    share(&mut next, ahead, 1.0);
                    u8::from(on) * (SHADES - 1)
                }
            };
            if let Some(s) = shades.get_mut(i) {
                *s = shade;
            }
        }
        std::mem::swap(&mut here, &mut next);
        let mut stretches = stretches(&shades, p);
        if stretches.is_empty() {
            continue;
        }
        if back {
            stretches.reverse();
        }
        for (from, to) in stretches {
            let (pass, powers) = burn(&dots, j, &shades, (from, to), back, p);
            count += pass.moves.len();
            if count > MAX_PICTURE_MOVES {
                return Err(LaserPictureError::TooManyMoves);
            }
            out.passes.push(pass);
            out.powers.push(powers);
        }
        back = p.both_ways && !back;
    }
    if out.passes.is_empty() {
        return Err(LaserPictureError::AllWhite);
    }
    Ok(out)
}

/// The stretches of a line to burn, each from a dot up to another: the whole line from its first
/// dark dot to its last, or with [`LaserPictureSpec::skip_white`] parted by the runs of white too
/// long for the overscans on both sides of them.
fn stretches(shades: &[u8], p: &LaserPictureSpec) -> Vec<(usize, usize)> {
    let room = (2.0 * p.overscan / p.line_spacing).ceil() as usize;
    let long = room.max(SHORT_WHITE);
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, _) in shades.iter().enumerate().filter(|(_, s)| **s > 0) {
        match out.last_mut() {
            Some((_, to)) if !p.skip_white || i - *to <= long => *to = i + 1,
            _ => out.push((i, i + 1)),
        }
    }
    out
}

/// One stretch as a pass, a move for each run of one shade, with each move's power.
fn burn(
    dots: &Dots,
    j: usize,
    shades: &[u8],
    (from, to): (usize, usize),
    back: bool,
    p: &LaserPictureSpec,
) -> (Pass, Vec<u8>) {
    let place = |q: Vec2, power: u8| Move {
        to: Vec3::new(q.x, q.y, if power == 0 { LASER_DARK_Z } else { 0.0 }),
        rapid: false,
    };
    // The runs of one shade: where each ends, and its power.
    let mut runs: Vec<(usize, u8)> = Vec::new();
    let mut add = |end: usize, shade: u8| {
        let power = p.power(shade);
        match runs.last_mut() {
            Some((to, last)) if *last == power => *to = end,
            _ => runs.push((end, power)),
        }
    };
    let shade = |i: usize| shades.get(i).copied().unwrap_or(0);
    if back {
        (from..to).rev().for_each(|i| add(i, shade(i)));
    } else {
        (from..to).for_each(|i| add(i + 1, shade(i)));
    }
    let start = dots.at(if back { to } else { from } as f64, j);
    let run_on = if back { -dots.along } else { dots.along } * p.overscan;
    let (mut moves, mut powers) = (Vec::with_capacity(runs.len() + 3), Vec::new());
    let mut go = |q: Vec2, power: u8| {
        moves.push(place(q, power));
        powers.push(power);
    };
    if p.overscan > 0.0 {
        go(start - run_on, 0);
    }
    go(start, 0);
    let mut end = start;
    for (to, power) in runs {
        end = dots.at(to as f64, j);
        go(end, power);
    }
    if p.overscan > 0.0 {
        go(end + run_on, 0);
    }
    (Pass { moves }, powers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(w: usize, h: usize, f: impl Fn(usize, usize) -> f64) -> Gray {
        let px = (0..w * h)
            .map(|k| (f(k % w, k / w) * 65535.0).round() as u16)
            .collect();
        Gray { w, h, px }
    }

    /// A spec of 1 mm dots over a picture `width` mm wide with its corner at (10, 20).
    fn spec(width: f64) -> LaserPictureSpec {
        LaserPictureSpec {
            place: ImagePlace {
                width,
                x: 10.0,
                y: 20.0,
                ..ImagePlace::default()
            },
            line_spacing: 1.0,
            ..LaserPictureSpec::default()
        }
    }

    fn run(g: &Gray, p: &LaserPictureSpec) -> Result<Toolpath, LaserPictureError> {
        laser_picture(g, p, &|| false)
    }

    /// Each pass as its moves' X, Y and power.
    fn moves(t: &Toolpath) -> Vec<Vec<(f64, f64, u8)>> {
        let round = |v: f64| (v * 1e6).round() / 1e6;
        t.passes
            .iter()
            .zip(&t.powers)
            .map(|(pass, powers)| {
                assert_eq!(pass.moves.len(), powers.len());
                let at = pass.moves.iter().zip(powers);
                at.map(|(m, p)| (round(m.to.x), round(m.to.y), *p))
                    .collect()
            })
            .collect()
    }

    /// 4 by 2 dots: the lower row black, white, black, black; the upper white, black, black, gray.
    /// The lowest line first, the next running back.
    #[test]
    fn a_small_picture_is_burned_line_by_line() {
        let g = gray(4, 2, |i, j| match (i, j) {
            (0, 0) | (1, 1) => 1.0,
            (3, 0) => 32.0 / 63.0,
            _ => 0.0,
        });
        let want = vec![
            vec![
                (8.0, 20.5, 0),
                (10.0, 20.5, 0),
                (11.0, 20.5, 255),
                (12.0, 20.5, 0),
                (14.0, 20.5, 255),
                (16.0, 20.5, 0),
            ],
            vec![
                (16.0, 21.5, 0),
                (14.0, 21.5, 0),
                // 31 of 63 shades dark: 255 x 31 / 63 = 125.5.
                (13.0, 21.5, 125),
                (11.0, 21.5, 255),
                (9.0, 21.5, 0),
            ],
        ];
        let t = run(&g, &spec(4.0)).unwrap();
        assert_eq!(moves(&t), want);
        // Off moves are as high as a fill's overscan, the others at the work.
        for (m, p) in t
            .passes
            .iter()
            .flat_map(|p| &p.moves)
            .zip(t.powers.iter().flatten())
        {
            assert_eq!(super::super::laser_dark(m), *p == 0);
        }
        // One way only, and no overscan: the second line starts at its left.
        let one_way = LaserPictureSpec {
            both_ways: false,
            overscan: 0.0,
            ..spec(4.0)
        };
        let second = moves(&run(&g, &one_way).unwrap()).remove(1);
        assert_eq!(
            second,
            [(11.0, 21.5, 0), (13.0, 21.5, 255), (14.0, 21.5, 125)]
        );
    }

    /// A ramp from white to black: the power rises with every shade, from the least to full.
    #[test]
    fn the_power_follows_the_shade() {
        let g = gray(64, 1, |i, _| 1.0 - i as f64 / 63.0);
        let p = LaserPictureSpec {
            overscan: 0.0,
            min_power: 0.2,
            ..spec(64.0)
        };
        let t = run(&g, &p).unwrap();
        let powers = &t.powers[0];
        // The first dot is white and trimmed; the start of the pass is off.
        assert_eq!(powers.len(), 64);
        assert_eq!((powers[0], powers[63]), (0, 255));
        // The lightest: 0.2 + 0.8 / 63 of 255.
        assert_eq!(powers[1], 54);
        assert!(powers.windows(2).all(|w| w[0] < w[1]), "{powers:?}");
        // With no least power the lightest shade still burns.
        let p = LaserPictureSpec {
            min_power: 0.0,
            ..p
        };
        assert_eq!(run(&g, &p).unwrap().powers[0][1], 4);
    }

    /// An even gray becomes dots of full power over that share of the picture.
    #[test]
    fn dither_burns_the_share_that_is_dark() {
        for dark in [0.1, 0.25, 0.5, 0.8] {
            let g = gray(100, 100, |_, _| 1.0 - dark);
            for shading in [Shading::ErrorDiffusion, Shading::Ordered] {
                let p = LaserPictureSpec {
                    shading,
                    overscan: 0.0,
                    ..spec(100.0)
                };
                let t = run(&g, &p).unwrap();
                let mut lit = 0.0;
                for (pass, powers) in t.passes.iter().zip(&t.powers) {
                    for (w, power) in pass.moves.windows(2).zip(powers.iter().skip(1)) {
                        assert!(*power == 0 || *power == 255);
                        if *power > 0 {
                            lit += (w[1].to.x - w[0].to.x).abs();
                        }
                    }
                }
                assert!(
                    (lit / 10_000.0 - dark).abs() < 0.01,
                    "{shading:?} {dark}: {lit}"
                );
            }
        }
    }

    #[test]
    fn the_ordered_pattern_uses_every_threshold_once() {
        let mut all: Vec<f64> = (0..64).map(|k| threshold(k % 8, k / 8) * 64.0).collect();
        all.sort_by(f64::total_cmp);
        let want: Vec<f64> = (0..64).map(|k| f64::from(k) + 0.5).collect();
        assert_eq!(all, want);
    }

    /// Two dark dots 20 mm apart: parted by a fast crossing, or joined at the burning speed.
    #[test]
    fn long_white_is_crossed_at_full_speed() {
        let g = gray(22, 1, |i, _| if i == 0 || i == 21 { 0.0 } else { 1.0 });
        assert_eq!(run(&g, &spec(22.0)).unwrap().passes.len(), 2);
        let joined = LaserPictureSpec {
            skip_white: false,
            ..spec(22.0)
        };
        assert_eq!(run(&g, &joined).unwrap().passes.len(), 1);
        // No room for two overscans of 11 mm between them.
        let wide = LaserPictureSpec {
            overscan: 11.0,
            ..spec(22.0)
        };
        assert_eq!(run(&g, &wide).unwrap().passes.len(), 1);
    }

    /// Turned lines stay on the picture to half a dot, and cover it.
    #[test]
    fn turned_lines_cover_the_picture() {
        let g = gray(10, 10, |_, _| 0.0);
        for angle in [30.0, 45.0, 90.0, -60.0, 180.0] {
            let p = LaserPictureSpec {
                line_angle_deg: angle,
                line_spacing: 0.1,
                overscan: 0.0,
                ..spec(20.0)
            };
            let t = run(&g, &p).unwrap();
            let mut area = 0.0;
            for m in t.passes.iter().map(|p| &p.moves) {
                for w in m.windows(2) {
                    let (a, b) = (w[0].to, w[1].to);
                    area += det::hypot(b.x - a.x, b.y - a.y) * 0.1;
                }
                for m in m {
                    assert!((m.to.x - 20.0).abs() < 10.05 && (m.to.y - 30.0).abs() < 10.05);
                }
            }
            assert!((area - 400.0).abs() < 4.0, "{angle}: {area}");
        }
    }

    #[test]
    fn what_cannot_be_burned_is_refused() {
        let g = gray(10, 10, |_, _| 0.0);
        let with = |f: &dyn Fn(&mut LaserPictureSpec)| {
            let mut p = spec(10.0);
            f(&mut p);
            run(&g, &p).unwrap_err()
        };
        assert_eq!(with(&|p| p.line_spacing = 0.01), LaserPictureError::Spacing);
        assert_eq!(
            with(&|p| p.line_spacing = f64::NAN),
            LaserPictureError::Spacing
        );
        assert_eq!(
            with(&|p| p.line_angle_deg = f64::INFINITY),
            LaserPictureError::Angle
        );
        assert_eq!(with(&|p| p.min_power = 1.1), LaserPictureError::MinPower);
        assert_eq!(with(&|p| p.overscan = -1.0), LaserPictureError::Overscan);
        assert_eq!(
            with(&|p| p.place.width = 0.0),
            LaserPictureError::Image(ImageError::WidthNotPositive)
        );
        assert_eq!(
            with(&|p| p.place.width = 1e6),
            LaserPictureError::TooManyDots
        );
        let white = gray(10, 10, |_, _| 1.0);
        assert_eq!(
            run(&white, &spec(10.0)).unwrap_err(),
            LaserPictureError::AllWhite
        );
        // A move a dot: 1100 by 1000 dots, every other one black.
        let stripes = gray(1100, 1000, |i, _| f64::from(u8::from(i % 2 == 0)));
        assert_eq!(
            run(&stripes, &spec(1100.0)).unwrap_err(),
            LaserPictureError::TooManyMoves
        );
        assert_eq!(
            laser_picture(&g, &spec(10.0), &|| true).unwrap_err(),
            LaserPictureError::Stopped
        );
    }
}
