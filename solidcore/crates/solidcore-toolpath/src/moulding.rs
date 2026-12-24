//! Mouldings: a drawn cross-section swept along a rail, as a height map the 3D cuts already know.
//! Each point's height is the section's at its distance from the rail, on the side the section
//! runs to; the rest is the stock's top. Roughing cuts the map as any relief; finishing runs along
//! the rail, at offsets from it across the section, laid onto the map.

use std::collections::HashMap;

use cad_geom::prelude::*;
use cad_geom::ring::Ring;
use cad_values::{Vec2, Vec3};

use super::cutter::{Cutter, CutterShape};
use super::heightmap::{Heightmap, MAX_SAMPLES};
use super::offset::{inset, open_offset};
use super::region::signed_area;
use super::{Pass, Toolpath};

/// The most finishing passes across a section.
pub const MAX_MOULDING_PASSES: usize = 2_000;

/// Which side of the rail the section runs to: outside a closed rail, or right of an open one as
/// it is drawn; inside a closed rail, or left of an open one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouldingSide {
    /// Outside a closed rail; right of an open one.
    #[default]
    Outside,
    /// Inside a closed rail; left of an open one.
    Inside,
}

/// A rail: the line the section runs along.
#[derive(Debug, Clone, PartialEq)]
pub struct Rail {
    /// Its points, in order.
    pub points: Vec<Vec2>,
    /// Whether it closes on itself.
    pub closed: bool,
}

/// The section as the map reads it: its heights below the stock's top at distances from the rail.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// Distances from the rail, rising from 0.
    xs: Vec<f64>,
    /// The heights there, 0 at the section's highest point and below it elsewhere.
    zs: Vec<f64>,
}

impl Section {
    /// How far the section reaches from the rail, mm.
    pub fn width(&self) -> f64 {
        self.xs.last().copied().unwrap_or(0.0)
    }

    /// How far below the top the section goes at its deepest, mm.
    pub fn depth(&self) -> f64 {
        -self.zs.iter().copied().fold(0.0, f64::min)
    }

    /// The section's height at `d` from the rail: its last height beyond its width.
    pub fn height(&self, d: f64) -> f64 {
        let i = self.xs.partition_point(|&x| x < d);
        let at = |k: usize| (self.xs.get(k).copied(), self.zs.get(k).copied());
        match (i.checked_sub(1).map(at), at(i)) {
            (_, (None, _) | (_, None)) => self.zs.last().copied().unwrap_or(0.0),
            (Some((Some(x0), Some(z0))), (Some(x1), Some(z1))) if x1 - x0 >= 1e-12 => {
                z0 + (z1 - z0) * (d - x0) / (x1 - x0)
            }
            // Before the first point, at a point repeated, or past a broken one: the height there.
            (_, (_, Some(z1))) => z1,
        }
    }
}

/// The moulding's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct MouldingSpec {
    /// The section as drawn: x away from the rail, y up.
    pub section: Vec<Vec2>,
    /// The side the section runs to.
    pub side: MouldingSide,
    /// The finishing tool, which the map reaches past the section for.
    pub finish: Cutter,
    /// The map's spacing, mm (0: chosen from the tool and the size).
    pub resolution: f64,
    /// The finishing passes' spacing, mm.
    pub stepover: f64,
    /// The rails' and offsets' flattening step, mm.
    pub step: f64,
}

/// Why a moulding could not be made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MouldingError {
    /// The section has fewer than two points, or a point that is not a number.
    NoSection,
    /// The section turns back on itself: it has two heights at one distance, an overhang no bit
    /// cutting from above can reach.
    Overhang,
    /// The section has no width.
    NoWidth,
    /// There is no rail.
    NoRail,
    /// The finishing tool has no round nose.
    NotRound,
    /// A step, stepover or resolution is not a number that works.
    Invalid,
    /// More finishing passes than [`MAX_MOULDING_PASSES`], or more moves than the map takes.
    TooMany,
    /// Asked to stop.
    Stopped,
}

impl std::fmt::Display for MouldingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            MouldingError::NoSection => "moulding: the section needs at least two points",
            MouldingError::Overhang => {
                "moulding: the section turns back under itself, an overhang a bit cutting from above cannot reach: draw it so each distance from the rail has one height"
            }
            MouldingError::NoWidth => "moulding: the section has no width: draw it running away from the rail",
            MouldingError::NoRail => "moulding: there is no rail to run the section along",
            MouldingError::NotRound => {
                "moulding: the finishing tool must be round-nosed: a ball nose or a tapered ball nose"
            }
            MouldingError::Invalid => "moulding: the stepover, the step and the resolution must be above 0",
            MouldingError::TooMany => {
                "moulding: the finishing passes are more moves than a toolpath may have: widen the stepover or shorten the rail"
            }
            MouldingError::Stopped => "moulding: stopped",
        })
    }
}

impl std::error::Error for MouldingError {}

/// The section from its drawn points: whichever end is nearer the left starts it, its leftmost
/// point sits on the rail and its highest point at the top.
pub fn moulding_section(points: &[Vec2]) -> Result<Section, MouldingError> {
    if points.len() < 2 || points.iter().any(|q| !q.x.is_finite() || !q.y.is_finite()) {
        return Err(MouldingError::NoSection);
    }
    let mut pts = points.to_vec();
    if pts.first().map(|q| q.x) > pts.last().map(|q| q.x) {
        pts.reverse();
    }
    pts.dedup_by(|a, b| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
    if pts
        .windows(2)
        .any(|w| matches!(w, [a, b] if b.x < a.x - 1e-9))
    {
        return Err(MouldingError::Overhang);
    }
    let x0 = pts.first().map_or(0.0, |q| q.x);
    let top = pts.iter().map(|q| q.y).fold(f64::MIN, f64::max);
    let xs: Vec<f64> = pts.iter().map(|q| q.x - x0).collect();
    if xs.last().copied().unwrap_or(0.0) < 1e-6 {
        return Err(MouldingError::NoWidth);
    }
    Ok(Section {
        xs,
        zs: pts.iter().map(|q| q.y - top).collect(),
    })
}

/// How far past the section's foot the finishing ball's centre goes, for a map `d` apart: its
/// radius and one sample. The cut reaches a radius further, and so does the map's foot.
pub fn past_foot(radius: f64, d: f64) -> f64 {
    radius + d
}

/// One segment of a rail, and whether it starts or ends an open rail: past such an end the
/// moulding stops square.
#[derive(Clone, Copy)]
struct Seg {
    a: Vec2,
    b: Vec2,
    open_start: bool,
    open_end: bool,
}

/// The segments of the rails.
fn segments(rails: &[Rail]) -> Vec<Seg> {
    let mut out = Vec::new();
    for r in rails {
        let mut own: Vec<(Vec2, Vec2)> = r
            .points
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some((*a, *b)),
                _ => None,
            })
            .collect();
        if r.closed {
            if let (Some(&a), Some(&b)) = (r.points.last(), r.points.first()) {
                own.push((a, b));
            }
        }
        own.retain(|(a, b)| a.dist(*b) > 1e-12);
        let last = own.len().saturating_sub(1);
        out.extend(own.into_iter().enumerate().map(|(k, (a, b))| Seg {
            a,
            b,
            open_start: !r.closed && k == 0,
            open_end: !r.closed && k == last,
        }));
    }
    out
}

/// The moulding as a height map: the section's height at each point's distance from the nearest
/// rail, on the section's side, out to its width and a finishing tool's radius past it; the stock's
/// top everywhere else. A closed rail's loops run anticlockwise round what they hold, so outside is
/// to their right.
pub fn moulding_map(
    rails: &[Rail],
    p: &MouldingSpec,
    stop: &dyn Fn() -> bool,
) -> Result<(Heightmap, Section), MouldingError> {
    let section = moulding_section(&p.section)?;
    p.finish
        .validate("moulding")
        .map_err(|_| MouldingError::NotRound)?;
    if !matches!(
        p.finish.shape,
        CutterShape::Ball | CutterShape::TaperedBall { .. }
    ) {
        return Err(MouldingError::NotRound);
    }
    if !(p.resolution >= 0.0 && p.resolution.is_finite() && p.step > 0.0 && p.step.is_finite()) {
        return Err(MouldingError::Invalid);
    }
    let segs = segments(rails);
    if segs.is_empty() {
        return Err(MouldingError::NoRail);
    }
    // Fine enough for the tool, coarse enough to stay within the samples a map may have.
    let fine = if p.resolution > 0.0 {
        p.resolution
    } else {
        (p.finish.stepover_base() / 16.0).max(0.02)
    };
    let radius = p.finish.radius();
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for q in segs.iter().flat_map(|s| [s.a, s.b]) {
        (x0, y0, x1, y1) = (x0.min(q.x), y0.min(q.y), x1.max(q.x), y1.max(q.y));
    }
    let margin = section.width() + p.finish.diameter + 4.0 * fine;
    (x0, y0, x1, y1) = (x0 - margin, y0 - margin, x1 + margin, y1 + margin);
    let (w, h) = (x1 - x0, y1 - y0);
    let d = fine.max((w * h / MAX_SAMPLES as f64).sqrt() * 1.01);
    let nx = ((w / d).ceil() as usize).saturating_add(1);
    let ny = ((h / d).ceil() as usize).saturating_add(1);
    // The finish's last pass stands a radius and a sample past the foot, clear of where the map
    // blends the section into the foot, and the foot runs on a radius and a sample beyond that, so
    // the ball reaches its depth there. Past an open rail's end it runs as far, square.
    let reach = section.width() + past_foot(radius, d);
    let kept = reach + radius + d;
    // The segments by the cells of a grid as wide as the furthest distance kept: a point's nearest
    // segment within it is in its own cell or one beside it.
    let cell = kept.max(d);
    let key = |q: Vec2| {
        (
            ((q.x - x0) / cell).floor() as i64,
            ((q.y - y0) / cell).floor() as i64,
        )
    };
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (k, seg) in segs.iter().enumerate() {
        let (ka, kb) = (key(seg.a), key(seg.b));
        for i in ka.0.min(kb.0)..=ka.0.max(kb.0) {
            for j in ka.1.min(kb.1)..=ka.1.max(kb.1) {
                grid.entry((i, j)).or_default().push(k);
            }
        }
    }
    let want_left = p.side == MouldingSide::Inside;
    let mut z = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        if stop() {
            return Err(MouldingError::Stopped);
        }
        let y = y0 + j as f64 * d;
        for i in 0..nx {
            let q = Vec2::new(x0 + i as f64 * d, y);
            let (ci, cj) = key(q);
            // The nearest segment, and on which side of it the point is: where two are as near (at
            // a corner they share), the one the point is furthest to the side of.
            let mut best = (f64::MAX, 0.0f64, 0.0f64);
            for di in -1..=1 {
                for dj in -1..=1 {
                    let Some(ks) = grid.get(&(ci + di, cj + dj)) else {
                        continue;
                    };
                    for seg in ks.iter().filter_map(|&k| segs.get(k).copied()) {
                        let (a, b) = (seg.a, seg.b);
                        let ab = b - a;
                        let l2 = ab.x * ab.x + ab.y * ab.y;
                        let along = ((q.x - a.x) * ab.x + (q.y - a.y) * ab.y) / l2;
                        let t = along.clamp(0.0, 1.0);
                        // How far past an open end of the rail, along it.
                        let past = if seg.open_start && along < 0.0 {
                            -along * l2.sqrt()
                        } else if seg.open_end && along > 1.0 {
                            (along - 1.0) * l2.sqrt()
                        } else {
                            0.0
                        };
                        // Too far past its end for this rail's moulding: another rail may cut here.
                        if past > radius + d {
                            continue;
                        }
                        let dist = q.dist(Vec2::new(a.x + t * ab.x, a.y + t * ab.y));
                        let side = (ab.x * (q.y - a.y) - ab.y * (q.x - a.x)) / l2.sqrt();
                        if dist < best.0 - 1e-9
                            || (dist < best.0 + 1e-9 && side.abs() > best.1.abs())
                        {
                            best = (dist, side, past);
                        }
                    }
                }
            }
            let (dist, side, past) = best;
            let ours = if want_left { side > 0.0 } else { side < 0.0 };
            // Past an open end the section goes on square, by the rail's side distance, as far as
            // the ball reaches past the end's last pass.
            let from_rail = if past > 0.0 { side.abs() } else { dist };
            z.push(if ours && from_rail <= kept && past <= radius + d {
                section.height(from_rail.min(reach))
            } else {
                0.0
            });
        }
    }
    let map = Heightmap {
        nx,
        ny,
        x0,
        y0,
        d,
        // Past the map is the stock's top.
        floor: 0.0,
        z,
    };
    Ok((map, section))
}

/// The finishing passes: along each rail at offsets from it across the section's width, laid onto
/// `map` as `tool`'s tip follows it. Open rails' passes run alternate ways.
pub fn moulding_finish(
    rails: &[Rail],
    p: &MouldingSpec,
    map: &Heightmap,
    section: &Section,
    stop: &dyn Fn() -> bool,
) -> Result<Toolpath, MouldingError> {
    if !(p.stepover > 0.0 && p.stepover.is_finite()) {
        return Err(MouldingError::Invalid);
    }
    // The section's width and as far past it as the ball must stand to reach down to the foot.
    let width = section.width() + past_foot(p.finish.radius(), map.d);
    let n = (width / p.stepover).ceil().max(1.0);
    if n > MAX_MOULDING_PASSES as f64 {
        return Err(MouldingError::TooMany);
    }
    let n = n as usize;
    let mut passes: Vec<Pass> = Vec::new();
    for k in 0..=n {
        if stop() {
            return Err(MouldingError::Stopped);
        }
        let dist = width * k as f64 / n as f64;
        for rail in rails {
            let lines: Vec<Vec<Vec2>> = if rail.closed {
                // A loop's outside is to its right when it runs anticlockwise, and to its left
                // when it runs clockwise (a hole's).
                let ccw = signed_area(&rail.points) > 0.0;
                let outward = (p.side == MouldingSide::Outside) == ccw;
                let signed = if outward { -dist } else { dist };
                let loops: Vec<Ring<Vec2>> = if dist < 1e-12 {
                    vec![Ring::new(rail.points.clone())]
                } else {
                    inset(&rail.points, &[], signed, p.step)
                };
                loops
                    .into_iter()
                    .map(|l| {
                        let mut pts: Vec<Vec2> = l.iter().copied().collect();
                        if let Some(&first) = pts.first() {
                            pts.push(first);
                        }
                        pts
                    })
                    .collect()
            } else {
                let left = if p.side == MouldingSide::Inside {
                    dist
                } else {
                    -dist
                };
                let mut lines = open_offset(&rail.points, left, p.step);
                if k % 2 == 1 {
                    for l in &mut lines {
                        l.reverse();
                    }
                }
                lines
            };
            passes.extend(
                lines
                    .into_iter()
                    .filter(|l| l.len() >= 2)
                    .map(|l| Pass::cut(l.into_iter().map(|q| Vec3::new(q.x, q.y, 0.0)))),
            );
        }
    }
    let flat = Toolpath {
        passes,
        ..Toolpath::default()
    };
    let surface = map
        .compensate_until(&p.finish, 0.0, stop)
        .ok_or(MouldingError::Stopped)?;
    surface.project(&flat).ok_or(MouldingError::TooMany)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    /// A quarter round 6 mm across: x from 0 to 6, its height falling from the top to 6 below.
    fn quarter_round() -> Vec<Vec2> {
        (0..=24)
            .map(|i| {
                let a = std::f64::consts::FRAC_PI_2 * f64::from(i) / 24.0;
                Vec2::new(
                    6.0 * cad_geom::det::sin(a),
                    6.0 * cad_geom::det::cos(a) - 6.0,
                )
            })
            .collect()
    }

    fn spec(side: MouldingSide) -> MouldingSpec {
        MouldingSpec {
            section: quarter_round(),
            side,
            finish: Cutter {
                diameter: 3.175,
                shape: CutterShape::Ball,
            },
            resolution: 0.1,
            stepover: 0.3,
            step: 0.1,
        }
    }

    fn square(side: f64) -> Rail {
        Rail {
            points: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(side, 0.0),
                Vec2::new(side, side),
                Vec2::new(0.0, side),
            ],
            closed: true,
        }
    }

    /// The section reads from its leftmost point, heights from its highest; one drawn the other
    /// way round is the same section.
    #[test]
    fn a_section_reads_from_the_rail_out() {
        let s = moulding_section(&quarter_round()).unwrap();
        assert!((s.width() - 6.0).abs() < 1e-9 && (s.depth() - 6.0).abs() < 1e-9);
        assert!(s.height(0.0).abs() < 1e-9 && (s.height(6.0) + 6.0).abs() < 1e-9);
        assert!(
            (s.height(20.0) + 6.0).abs() < 1e-9,
            "past its width, its last height"
        );
        let mut back = quarter_round();
        back.reverse();
        assert_eq!(moulding_section(&back).unwrap(), s);
    }

    /// A section that turns back on itself, or has no width, is refused.
    #[test]
    fn an_overhang_is_refused() {
        let hook = [
            Vec2::new(0.0, 0.0),
            Vec2::new(5.0, -2.0),
            Vec2::new(3.0, -4.0),
            Vec2::new(8.0, -5.0),
        ];
        assert_eq!(moulding_section(&hook), Err(MouldingError::Overhang));
        let upright = [Vec2::new(0.0, 0.0), Vec2::new(0.0, -5.0)];
        assert_eq!(moulding_section(&upright), Err(MouldingError::NoWidth));
    }

    /// Round a square's outside, the map follows the quarter round at its distance outside the
    /// square, and leaves the square itself and the stock past the reach at the top.
    #[test]
    fn the_map_follows_the_section_outside_a_square() {
        let (map, _) =
            moulding_map(&[square(40.0)], &spec(MouldingSide::Outside), &|| false).unwrap();
        let at = |x: f64, y: f64| map.sample(x, y);
        assert!(at(20.0, 20.0).abs() < 1e-9, "inside the square: untouched");
        for d in [0.5_f64, 2.0, 4.0, 5.5] {
            let want = (36.0 - d * d).sqrt() - 6.0;
            let got = at(20.0, -d);
            assert!((got - want).abs() < 0.1, "{d} out: {got} for {want}");
        }
        assert!(at(20.0, -20.0).abs() < 1e-9, "past the reach: the top");
    }

    /// Inside, the section runs into the square from its edge.
    #[test]
    fn inside_the_section_runs_in() {
        let (map, _) =
            moulding_map(&[square(40.0)], &spec(MouldingSide::Inside), &|| false).unwrap();
        assert!(map.sample(20.0, -3.0).abs() < 1e-9);
        assert!((map.sample(20.0, 3.0) - ((36.0f64 - 9.0).sqrt() - 6.0)).abs() < 0.1);
    }

    /// The finished surface stays on the quarter round: the ball's tip, laid on the map, never
    /// cuts below the section's height, and every pass lies outside the square.
    #[test]
    fn the_finish_follows_the_moulding() {
        let rails = [square(40.0)];
        let p = spec(MouldingSide::Outside);
        let (map, section) = moulding_map(&rails, &p, &|| false).unwrap();
        let t = moulding_finish(&rails, &p, &map, &section, &|| false).unwrap();
        assert!(t.passes.len() >= 20, "{}", t.passes.len());
        for m in t.passes.iter().flat_map(|p| &p.moves) {
            let q = m.to;
            assert!(
                q.z >= map.sample(q.x, q.y) - 1e-6,
                "{q:?} cuts below the moulding"
            );
            let outside = q.x < -1e-6 || q.y < -1e-6 || q.x > 40.0 + 1e-6 || q.y > 40.0 + 1e-6;
            // On the rail the map's grid may put the tip a few microns low; a cut into the top
            // would be far deeper.
            assert!(outside || q.z > -0.01, "{q:?} is inside the square");
        }
    }

    /// An open rail's section runs to its right or its left.
    #[test]
    fn an_open_rail_takes_its_side() {
        let line = Rail {
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(50.0, 0.0)],
            closed: false,
        };
        let (right, _) = moulding_map(
            std::slice::from_ref(&line),
            &spec(MouldingSide::Outside),
            &|| false,
        )
        .unwrap();
        assert!(right.sample(25.0, -3.0) < -0.5 && right.sample(25.0, 3.0).abs() < 1e-9);
        let (left, _) = moulding_map(&[line], &spec(MouldingSide::Inside), &|| false).unwrap();
        assert!(left.sample(25.0, 3.0) < -0.5 && left.sample(25.0, -3.0).abs() < 1e-9);
    }

    /// A flat end mill can't finish a moulding.
    #[test]
    fn a_flat_finishing_tool_is_refused() {
        let p = MouldingSpec {
            finish: Cutter {
                diameter: 6.0,
                shape: CutterShape::Flat,
            },
            ..spec(MouldingSide::Outside)
        };
        assert_eq!(
            moulding_map(&[square(40.0)], &p, &|| false).map(|_| ()),
            Err(MouldingError::NotRound)
        );
    }

    /// A large ball round a square drawn as short segments: the foot runs on all the way round
    /// past the reach, and the last finishing pass is at the foot's depth everywhere.
    #[test]
    fn a_large_ball_finds_the_foot_on_a_rail_of_short_segments() {
        let mut points = Vec::new();
        for side in 0..4 {
            for k in 0..80 {
                let t = f64::from(k);
                points.push(match side {
                    0 => Vec2::new(t, 0.0),
                    1 => Vec2::new(80.0, t),
                    2 => Vec2::new(80.0 - t, 80.0),
                    _ => Vec2::new(0.0, 80.0 - t),
                });
            }
        }
        let rails = [Rail {
            points,
            closed: true,
        }];
        let p = MouldingSpec {
            finish: Cutter {
                diameter: 12.7,
                shape: CutterShape::Ball,
            },
            resolution: 0.25,
            stepover: 1.0,
            ..spec(MouldingSide::Outside)
        };
        let (map, section) = moulding_map(&rails, &p, &|| false).unwrap();
        let foot = section.height(section.width());
        // Between the reach and a radius past it, on every side.
        for k in 0..80 {
            let t = f64::from(k) + 0.5;
            let out = 6.0 + 6.35 + 3.0;
            for (x, y) in [(t, -out), (80.0 + out, t), (t, 80.0 + out), (-out, t)] {
                assert!(
                    (map.sample(x, y) - foot).abs() < 1e-6,
                    "({x}, {y}): {}",
                    map.sample(x, y)
                );
            }
        }
        let t = moulding_finish(&rails, &p, &map, &section, &|| false).unwrap();
        let last = t.passes.last().unwrap();
        for m in &last.moves {
            assert!((m.to.z - foot).abs() < 0.05, "{:?}", m.to);
        }
    }

    /// Past an open line's ends the moulding stops square, a finishing tool's radius on.
    #[test]
    fn an_open_rail_ends_square_a_radius_past_its_end() {
        let line = Rail {
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(50.0, 0.0)],
            closed: false,
        };
        let p = spec(MouldingSide::Outside);
        let (map, section) = moulding_map(std::slice::from_ref(&line), &p, &|| false).unwrap();
        let r = p.finish.radius();
        // Right of the line is below it; 3 mm out the section is partway down.
        let at3 = section.height(3.0);
        assert!(at3 < -0.5);
        for x in [-r + 0.2, 25.0, 50.0 + r - 0.2] {
            assert!(
                (map.sample(x, -3.0) - at3).abs() < 0.05,
                "{x}: {}",
                map.sample(x, -3.0)
            );
        }
        for x in [-r - 0.3, 50.0 + r + 0.3] {
            assert!(
                map.sample(x, -3.0).abs() < 1e-9,
                "{x}: {}",
                map.sample(x, -3.0)
            );
        }
        // The last finishing pass is at the foot's depth right to the line's two ends.
        let t = moulding_finish(&[line], &p, &map, &section, &|| false).unwrap();
        let foot = section.height(section.width());
        let last = t.passes.last().unwrap();
        let ends = [
            last.moves.first().unwrap().to,
            last.moves.last().unwrap().to,
        ];
        for q in ends {
            assert!((q.z - foot).abs() < 0.05, "{q:?}");
        }
        let xs = [ends[0].x.min(ends[1].x), ends[0].x.max(ends[1].x)];
        assert!(xs[0].abs() < 1e-6 && (xs[1] - 50.0).abs() < 1e-6, "{xs:?}");
    }

    /// A point too far past one line's end belongs to another line's section beside it, though
    /// the end is nearer.
    #[test]
    fn past_an_open_end_another_rail_claims_the_point() {
        // The first line ends at x = 35; the second runs down x = 40, its section to the west.
        let first = Rail {
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(35.0, 0.0)],
            closed: false,
        };
        let second = Rail {
            points: vec![Vec2::new(40.0, 20.0), Vec2::new(40.0, -20.0)],
            closed: false,
        };
        let p = spec(MouldingSide::Outside);
        let (map, section) = moulding_map(&[first, second], &p, &|| false).unwrap();
        // 2.4 mm past the first line's end, past the ball's reach there, and 2.6 mm from the second.
        let (x, y) = (37.4, -0.1);
        let want = section.height(2.6);
        assert!(want < -0.3, "{want}");
        assert!(
            (map.sample(x, y) - want).abs() < 0.15,
            "{} against {want}",
            map.sample(x, y)
        );
    }
}
