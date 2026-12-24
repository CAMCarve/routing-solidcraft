//! Texture: short scoops of a round-nosed bit laid in rows across an area, for a hand-tooled
//! look. Each scoop goes in at the surface, dips smoothly to its depth at its middle and comes back
//! up at its far end, like a gouge stroke. Each scoop's place, length and depth vary at random
//! within a spread, from a seed, so the same settings always give the same scoops.

use cad_geom::det;
use cad_geom::ring::Ring;
use cad_values::{Vec2, Vec3};

use super::cutter::{Cutter, CutterShape};
use super::offset::inset;
use super::pocket::scan_spans;
use super::region::Region;
use super::strokes::{dip, stroke_points, Random};
use super::{Pass, Toolpath};

/// The most scoops one texture may have.
pub const MAX_TEXTURE_STROKES: usize = 20_000;

/// The most moves one texture may have, the routing crate's own limit on a toolpath.
pub const MAX_TEXTURE_MOVES: usize = 250_000;

/// The longest scoop, mm.
pub const MAX_STROKE_LENGTH: f64 = 1000.0;

/// How far apart a scoop's points are along it, mm.
const SAMPLE_STEP: f64 = 1.0;

/// Where the next scoop starts along a row, as a fraction of a scoop's length: they overlap by a
/// quarter.
const PITCH: f64 = 0.75;

/// The texture's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct TextureSpec {
    /// A ball nose, bull nose or tapered ball nose.
    pub tool: Cutter,
    /// The deepest any scoop goes below the stock's top, mm.
    pub depth: f64,
    /// A scoop's length, mm.
    pub length: f64,
    /// Between the rows, mm.
    pub spacing: f64,
    /// How much each scoop varies, 0 to 1: its length either way and its depth only shallower by up
    /// to that fraction, and its place along and across its row by up to half that fraction of the
    /// length and the spacing either way.
    pub spread: f64,
    /// The strokes' direction, degrees anticlockwise from +X.
    pub angle_deg: f64,
    /// Another seed, another pattern from the same settings.
    pub seed: u32,
    /// The area's flattening step, mm.
    pub step: f64,
}

/// Why [`texture`] refused its parameters or found nothing to cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextureError {
    /// The depth, length, spacing, angle or step is not a number that works.
    Invalid,
    /// The spread is outside 0 to 1.
    Spread,
    /// The tool has no round nose to scoop with.
    NotRound,
    /// The tool's own sizes are wrong.
    Tool,
    /// More scoops than [`MAX_TEXTURE_STROKES`], or more moves than [`MAX_TEXTURE_MOVES`].
    TooMany,
    /// No shapes, or none with room for the bit inside them.
    NoArea,
    /// Room for the bit, but no scoop lands in it.
    NoScoops,
}

impl std::fmt::Display for TextureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TextureError::Invalid => write!(
                f,
                "texture: the depth, the spacing and the step must be above 0, and the scoops' length above 0 and at most {MAX_STROKE_LENGTH} mm"
            ),
            TextureError::Spread => f.write_str("texture: the spread must be from 0 to 1"),
            TextureError::NotRound => f.write_str(
                "texture: the scoops need a round-nosed bit: a ball nose, a bull nose or a tapered ball nose",
            ),
            TextureError::Tool => f.write_str("texture: the tool's sizes are not ones a cutter can have"),
            TextureError::TooMany => write!(
                f,
                "texture: more than {MAX_TEXTURE_STROKES} scoops or {MAX_TEXTURE_MOVES} moves: widen the spacing, or texture a smaller area"
            ),
            TextureError::NoArea => f.write_str(
                "texture: no closed shape with room for the bit inside it, at the depth asked for",
            ),
            TextureError::NoScoops => f.write_str(
                "texture: no scoop lands in the shapes: make the scoops shorter or shallower, or the spacing smaller",
            ),
        }
    }
}

impl std::error::Error for TextureError {}

impl TextureSpec {
    /// The spec's checks. The comparisons are negated, so NaN is refused too.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), TextureError> {
        if !(self.depth > 0.0
            && self.depth.is_finite()
            && self.length > 0.0
            && self.length <= MAX_STROKE_LENGTH
            && self.spacing > 0.0
            && self.spacing.is_finite()
            && self.step > 0.0
            && self.step.is_finite()
            && self.angle_deg.is_finite())
        {
            return Err(TextureError::Invalid);
        }
        if !(0.0..=1.0).contains(&self.spread) {
            return Err(TextureError::Spread);
        }
        self.tool
            .validate("texture")
            .map_err(|_| TextureError::Tool)?;
        if !matches!(
            self.tool.shape,
            CutterShape::Ball | CutterShape::Bull { .. } | CutterShape::TaperedBall { .. }
        ) {
            return Err(TextureError::NotRound);
        }
        Ok(())
    }
}

/// How far from its axis `tool` cuts when its tip is `depth` into the stock: the widest radius
/// whose profile is no higher than the depth, its whole radius once the depth reaches it.
pub fn cut_half_width(tool: &Cutter, depth: f64) -> f64 {
    let big = tool.radius();
    if tool.profile_height(big) <= depth {
        return big;
    }
    // The profile rises from the axis outward: halve the bracket 60 times, well past a nanometre.
    let (mut lo, mut hi) = (0.0, big);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if tool.profile_height(mid) <= depth {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// The scoops over `regions`: rows `spacing` apart at the angle, alternate rows offset by half a
/// scoop's step, each scoop one pass. A scoop is cut only inside the shapes inset by the width the
/// bit cuts at the full depth, so nothing is cut outside them; one cut off at an edge starts below
/// the surface, and its first move is the plunge there.
pub fn texture(regions: &[Region], p: &TextureSpec) -> Result<Toolpath, TextureError> {
    p.validate()?;
    let half = cut_half_width(&p.tool, p.depth);
    let loops: Vec<Ring<Vec2>> = regions
        .iter()
        .flat_map(|r| inset(&r.outer, &r.holes, half, p.step))
        .collect();
    if loops.is_empty() {
        return Err(TextureError::NoArea);
    }
    let (s, c) = det::sin_cos(p.angle_deg.to_radians());
    let rot = |q: Vec2| Vec2::new(q.x * c + q.y * s, -q.x * s + q.y * c);
    let unrot = |q: Vec2| Vec2::new(q.x * c - q.y * s, q.x * s + q.y * c);
    let rl: Vec<Ring<Vec2>> = loops
        .iter()
        .map(|l| Ring::new(l.iter().map(|&q| rot(q)).collect()))
        .collect();
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for q in rl.iter().flatten() {
        (x0, x1, y0, y1) = (x0.min(q.x), x1.max(q.x), y0.min(q.y), y1.max(q.y));
    }
    let pitch = PITCH * p.length;
    // The rows stand centred in the area, the first and last inside it: one on its edge would find
    // nothing to cut. Counted as floats first, so a tiny spacing can't overflow.
    let height = y1 - y0;
    let rows = ((height / p.spacing).ceil().max(1.0) as usize).max(1);
    let first_row = y0 + (height - p.spacing * (rows - 1) as f64) / 2.0;
    let per_row = (((x1 - x0 + p.length) / pitch).ceil() as usize).saturating_add(2);
    if rows.saturating_mul(per_row) > MAX_TEXTURE_STROKES.saturating_mul(4) {
        return Err(TextureError::TooMany);
    }
    let mut random = Random::new(p.seed);
    let mut passes: Vec<Pass> = Vec::new();
    let (mut scoops, mut moves) = (0usize, 0usize);
    for row in 0..rows {
        let y = first_row + p.spacing * row as f64;
        let phase = if row % 2 == 1 { pitch / 2.0 } else { 0.0 };
        let mut cuts: Vec<Pass> = Vec::new();
        for k in 0..per_row {
            // Four draws a scoop, whether or not it lands inside: a scoop's numbers don't depend
            // on whether its neighbours were cut.
            let (u_len, u_depth, u_along, u_across) =
                (random.unit(), random.unit(), random.unit(), random.unit());
            // Never shorter than a tenth of the length: a spread of 1 could otherwise give none.
            let length = (p.length * (1.0 + p.spread * (2.0 * u_len - 1.0))).max(p.length * 0.1);
            let depth = p.depth * (1.0 - p.spread * u_depth);
            let start =
                x0 - p.length + phase + pitch * k as f64 + p.spread * p.length * (u_along - 0.5);
            // Moved at random, but kept off the area's edges, where nothing would be found.
            let inner = (height / 100.0).min(0.01);
            let at = (y + p.spread * p.spacing * (u_across - 0.5)).clamp(y0 + inner, y1 - inner);
            let end = start + length;
            // A later scoop may start before this one at a spread past 0.75: only the rest of the
            // row is skipped by its place, not by this scoop's.
            if start > x1 {
                continue;
            }
            for (a, b) in scan_spans(&rl, at) {
                let (from, to) = (a.max(start), b.min(end));
                if to - from <= 1e-6 {
                    continue;
                }
                scoops += 1;
                if scoops > MAX_TEXTURE_STROKES {
                    return Err(TextureError::TooMany);
                }
                let xs = stroke_points(start, length, [from, to], SAMPLE_STEP);
                moves = moves.saturating_add(xs.len());
                if moves > MAX_TEXTURE_MOVES {
                    return Err(TextureError::TooMany);
                }
                let points = xs.into_iter().map(|x| {
                    let q = unrot(Vec2::new(x, at));
                    Vec3::new(q.x, q.y, dip(depth, (x - start) / length))
                });
                cuts.push(Pass::cut(points));
            }
        }
        // Alternate rows run back the other way, so the travel between them is short.
        if row % 2 == 1 {
            cuts.reverse();
            for cut in &mut cuts {
                cut.moves.reverse();
            }
        }
        passes.extend(cuts);
    }
    if passes.is_empty() {
        return Err(TextureError::NoScoops);
    }
    let mut warnings = Vec::new();
    if p.depth > p.tool.profile_height(p.tool.radius()) + 1e-9 {
        warnings.push(format!(
            "the scoops are {} mm deep, deeper than the bit's rounded nose is tall: their sides come out straight",
            p.depth
        ));
    }
    Ok(Toolpath {
        passes,
        warnings,
        ..Toolpath::default()
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    fn square(side: f64) -> Region {
        Region {
            outer: Ring::new(vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(side, 0.0),
                Vec2::new(side, side),
                Vec2::new(0.0, side),
            ]),
            holes: Vec::new(),
        }
    }

    fn spec() -> TextureSpec {
        TextureSpec {
            tool: Cutter {
                diameter: 6.0,
                shape: CutterShape::Ball,
            },
            depth: 1.5,
            length: 25.0,
            spacing: 6.0,
            spread: 0.3,
            angle_deg: 0.0,
            seed: 1,
            step: 0.1,
        }
    }

    /// The same seed gives the same scoops, and another seed others.
    #[test]
    fn a_seed_gives_the_same_scoops_every_time() {
        let area = [square(100.0)];
        let a = texture(&area, &spec()).unwrap();
        assert!(a.passes.len() > 20, "{}", a.passes.len());
        assert_eq!(a, texture(&area, &spec()).unwrap());
        let other = texture(&area, &TextureSpec { seed: 2, ..spec() }).unwrap();
        assert_ne!(a, other);
    }

    /// With the widest spread no scoop goes deeper than the depth, the deepest reaches near it,
    /// and with none every full scoop reaches it.
    #[test]
    fn no_scoop_goes_deeper_than_the_depth() {
        let area = [square(100.0)];
        let deepest = |t: &Toolpath| {
            t.passes
                .iter()
                .flat_map(|p| &p.moves)
                .map(|m| m.to.z)
                .fold(0.0, f64::min)
        };
        let wide = texture(
            &area,
            &TextureSpec {
                spread: 1.0,
                ..spec()
            },
        )
        .unwrap();
        assert!(deepest(&wide) >= -1.5 - 1e-9, "{}", deepest(&wide));
        let even = texture(
            &area,
            &TextureSpec {
                spread: 0.0,
                ..spec()
            },
        )
        .unwrap();
        assert!((deepest(&even) + 1.5).abs() < 0.01, "{}", deepest(&even));
        assert!(even
            .passes
            .iter()
            .flat_map(|p| &p.moves)
            .all(|m| !m.rapid && m.to.z <= 1e-9));
    }

    /// Nothing is cut outside the shape: every point is in from the edge by at least the width the
    /// ball cuts at the depth.
    #[test]
    fn nothing_is_cut_outside_the_shape() {
        let t = texture(
            &[square(80.0)],
            &TextureSpec {
                spread: 1.0,
                angle_deg: 30.0,
                ..spec()
            },
        )
        .unwrap();
        let half = cut_half_width(&spec().tool, 1.5);
        assert!(
            (half - (1.5f64 * (6.0 - 1.5)).sqrt()).abs() < 1e-9,
            "{half}"
        );
        for m in t.passes.iter().flat_map(|p| &p.moves) {
            let q = m.to;
            let room = q.x.min(q.y).min(80.0 - q.x).min(80.0 - q.y);
            assert!(room >= half - 0.05, "{q:?} is {room} from the edge");
        }
    }

    /// A scoop runs into the surface at its start and out at its end; one cut off at an edge
    /// starts below the surface.
    #[test]
    fn a_scoop_dips_and_rises() {
        let t = texture(
            &[square(200.0)],
            &TextureSpec {
                spread: 0.0,
                ..spec()
            },
        )
        .unwrap();
        let whole = t
            .passes
            .iter()
            .find(|p| p.moves.first().is_some_and(|m| m.to.z.abs() < 1e-9))
            .unwrap();
        let (first, last) = (whole.moves[0].to, whole.moves.last().unwrap().to);
        assert!(
            first.z.abs() < 1e-9 && last.z.abs() < 1e-9,
            "{first:?} {last:?}"
        );
        assert!(t
            .passes
            .iter()
            .any(|p| p.moves.first().is_some_and(|m| m.to.z < -0.1)));
    }

    /// The refusals.
    #[test]
    fn bad_settings_are_refused() {
        let area = [square(100.0)];
        let flat = Cutter {
            diameter: 6.0,
            shape: CutterShape::Flat,
        };
        assert_eq!(
            texture(
                &area,
                &TextureSpec {
                    tool: flat,
                    ..spec()
                }
            ),
            Err(TextureError::NotRound)
        );
        assert_eq!(
            texture(
                &area,
                &TextureSpec {
                    spread: 1.5,
                    ..spec()
                }
            ),
            Err(TextureError::Spread)
        );
        assert_eq!(
            texture(
                &area,
                &TextureSpec {
                    depth: 0.0,
                    ..spec()
                }
            ),
            Err(TextureError::Invalid)
        );
        assert_eq!(texture(&[square(4.0)], &spec()), Err(TextureError::NoArea));
        let tiny = TextureSpec {
            spacing: 0.01,
            length: 0.5,
            ..spec()
        };
        assert_eq!(texture(&[square(500.0)], &tiny), Err(TextureError::TooMany));
        let deep = texture(
            &area,
            &TextureSpec {
                depth: 4.0,
                ..spec()
            },
        )
        .unwrap();
        assert_eq!(deep.warnings.len(), 1, "{:?}", deep.warnings);
    }

    fn strip(width: f64, height: f64) -> Region {
        Region {
            outer: Ring::new(vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(width, 0.0),
                Vec2::new(width, height),
                Vec2::new(0.0, height),
            ]),
            holes: Vec::new(),
        }
    }

    /// The rows stand centred: a shape under half a spacing tall still gets its row, and a taller
    /// one keeps as much room above its top row as below its bottom one.
    #[test]
    fn the_rows_stand_centred_in_the_area() {
        let even = TextureSpec {
            spread: 0.0,
            ..spec()
        };
        for height in [6.0, 7.0, 8.0] {
            let t = texture(&[strip(200.0, height)], &even).unwrap();
            assert!(t.passes.len() > 5, "{height}: {}", t.passes.len());
        }
        let t = texture(&[strip(200.0, 20.0)], &even).unwrap();
        let ys: Vec<f64> = t.passes.iter().map(|p| p.moves[0].to.y).collect();
        let (low, high) = ys
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), &y| (a.min(y), b.max(y)));
        assert!(((low - 3.0) - (17.0 - high)).abs() < 1e-6, "{low} {high}");
        // Too narrow for the bit at all: refused, not an empty toolpath.
        assert_eq!(
            texture(&[strip(200.0, 5.0)], &even),
            Err(TextureError::NoArea)
        );
    }

    /// A tiny spacing or length is refused as too many scoops, never an overflow.
    #[test]
    fn a_tiny_spacing_or_length_is_too_many() {
        let area = [square(100.0)];
        for p in [
            TextureSpec {
                spacing: 1e-300,
                ..spec()
            },
            TextureSpec {
                length: 1e-300,
                ..spec()
            },
        ] {
            assert_eq!(texture(&area, &p), Err(TextureError::TooMany));
        }
    }

    /// A scoop 1 mm long still reaches its depth at its middle.
    #[test]
    fn a_short_scoop_reaches_its_depth() {
        let t = texture(
            &[square(30.0)],
            &TextureSpec {
                length: 1.0,
                spread: 0.0,
                spacing: 10.0,
                ..spec()
            },
        )
        .unwrap();
        // The whole ones, in and out at the surface; those cut off at an edge stop short.
        let whole = |p: &&Pass| {
            [p.moves.first(), p.moves.last()]
                .iter()
                .all(|m| m.is_some_and(|m| m.to.z.abs() < 1e-9))
        };
        assert!(t.passes.iter().filter(whole).count() > 10);
        for pass in t.passes.iter().filter(whole) {
            let deepest = pass.moves.iter().map(|m| m.to.z).fold(0.0, f64::min);
            assert!((deepest + 1.5).abs() < 1e-9, "{deepest}");
        }
    }
}
