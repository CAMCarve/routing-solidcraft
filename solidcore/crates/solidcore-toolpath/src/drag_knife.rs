//! A drag knife's path. The blade trails the holder's axis by its offset, along the way the axis
//! last moved, so the axis runs that far ahead of the cut. A turn sharper than the swivel angle is
//! made in place: the axis runs on past the corner until the blade reaches it, then swings round
//! the corner at the offset, turning the blade without cutting more. The blade keeps the heading it
//! was left with between cuts, so each cut plunges where that heading puts the blade on its start
//! and swivels from there. The toolpath takes the blade as pointing along +X when it starts, and
//! turns it back to +X at its end, so every toolpath, and every copy of one, starts the same way.

use cad_geom::det;
use cad_geom::prelude::*;
use cad_values::{Vec2, Vec3};

use super::curve::Path;
use super::{Pass, Toolpath};

/// The most times one curve may be cut.
pub const MAX_DRAG_PASSES: u32 = 10;
/// A swivel is followed in steps of at most this many degrees; the writer fits arcs to them.
const SWIVEL_STEP_DEG: f64 = 5.0;
/// Shorter than this, a step has no direction.
const TINY: f64 = 1e-9;

/// The drag knife's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct DragKnifeSpec {
    /// How far the blade's tip trails the holder's axis, mm.
    pub offset: f64,
    /// How far the blade goes in, mm.
    pub depth: f64,
    /// A turn sharper than this many degrees is made with a swivel.
    pub swivel_angle_deg: f64,
    /// How far a closed curve is cut past its start, so its start is cut through, mm.
    pub overcut: f64,
    /// How many times each curve is cut, at the same depth.
    pub passes: u32,
}

/// Why a drag knife toolpath cannot be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragKnifeError {
    /// The blade offset or the depth is not above 0.
    Invalid,
    /// The swivel angle is not from 0 up to 180 degrees.
    Swivel,
    /// The passes are not 1 to [`MAX_DRAG_PASSES`].
    Passes,
    /// A closed curve's overcut is shorter than the blade offset: its start would not be cut
    /// through.
    Overcut,
}

impl std::fmt::Display for DragKnifeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DragKnifeError::Invalid => write!(f, "drag knife: the blade offset and the depth must be above 0"),
            DragKnifeError::Swivel => write!(f, "drag knife: the swivel angle must be from 0 up to 180 degrees"),
            DragKnifeError::Passes => write!(f, "drag knife: the passes must be from 1 to {MAX_DRAG_PASSES}"),
            DragKnifeError::Overcut => write!(
                f,
                "drag knife: the overcut must be at least the blade offset, or a closed shape's start isn't cut through"
            ),
        }
    }
}

impl std::error::Error for DragKnifeError {}

impl DragKnifeSpec {
    /// The spec's checks; `any_closed`: the overcut is checked too. The comparisons are negated, so
    /// NaN is refused too.
    ///
    /// # Errors
    ///
    /// A value out of its bounds ([`DragKnifeError`]).
    pub fn validate(&self, any_closed: bool) -> Result<(), DragKnifeError> {
        if !(self.offset > 0.0
            && self.offset.is_finite()
            && self.depth > 0.0
            && self.depth.is_finite())
        {
            return Err(DragKnifeError::Invalid);
        }
        if !(self.swivel_angle_deg >= 0.0 && self.swivel_angle_deg < 180.0) {
            return Err(DragKnifeError::Swivel);
        }
        if !(1..=MAX_DRAG_PASSES).contains(&self.passes) {
            return Err(DragKnifeError::Passes);
        }
        if any_closed && !(self.overcut >= self.offset && self.overcut.is_finite()) {
            return Err(DragKnifeError::Overcut);
        }
        Ok(())
    }
}

/// The drag knife's toolpath along `paths`, in their order: each cut `passes` times, lifting
/// between, at the depth.
///
/// # Errors
///
/// A spec out of its bounds ([`DragKnifeError`]).
pub fn drag_knife(paths: &[Path], p: &DragKnifeSpec) -> Result<Toolpath, DragKnifeError> {
    p.validate(paths.iter().any(|q| q.closed))?;
    let z = -p.depth;
    let swivel = p.swivel_angle_deg.to_radians();
    let mut heading = Vec2::new(1.0, 0.0);
    let mut passes: Vec<Pass> = Vec::new();
    let mut last_point: Option<Vec2> = None;
    for path in paths {
        let route = blade_route(path, p.overcut);
        if route.len() < 2 {
            continue;
        }
        for _ in 0..p.passes {
            let (axis, h) = axis_route(&route, heading, p.offset, swivel);
            heading = h;
            last_point = route.last().copied();
            passes.push(Pass::cut(axis.into_iter().map(|q| Vec3::new(q.x, q.y, z))));
        }
    }
    // The blade is turned back to +X before the tool lifts, so the next toolpath starts as this one did.
    if let (Some(pass), Some(at)) = (passes.last_mut(), last_point) {
        let mut back = Vec::new();
        swing(&mut back, at, heading, Vec2::new(1.0, 0.0), p.offset);
        pass.moves
            .extend(Pass::cut(back.into_iter().map(|q| Vec3::new(q.x, q.y, z))).moves);
    }
    let mut toolpath = Toolpath {
        passes,
        ..Toolpath::default()
    };
    toolpath.notes.push(
        "a drag knife's blade must point along +X when the job starts; the toolpath turns it back to +X at its end".into(),
    );
    Ok(toolpath)
}

/// The route the blade's tip cuts along a path: an open one as drawn; a closed one from the middle
/// of its longest side, round, and on past that start by `overcut`.
fn blade_route(path: &Path, overcut: f64) -> Vec<Vec2> {
    let mut pts: Vec<Vec2> = Vec::with_capacity(path.points.len() + 2);
    for &q in &path.points {
        if pts.last().is_none_or(|l: &Vec2| l.dist(q) > TINY) {
            pts.push(q);
        }
    }
    if !path.closed {
        return pts;
    }
    if pts.len() > 2
        && pts
            .first()
            .zip(pts.last())
            .is_some_and(|(a, b)| a.dist(*b) <= TINY)
    {
        pts.pop();
    }
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let side = |i: usize| (pts.get(i).copied(), pts.get((i + 1) % n).copied());
    let longest = (0..n)
        .filter_map(|i| match side(i) {
            (Some(a), Some(b)) => Some((i, a.dist(b))),
            _ => None,
        })
        .fold(
            (0, -1.0),
            |best, (i, d)| if d > best.1 { (i, d) } else { best },
        );
    let (Some(a), Some(b)) = side(longest.0) else {
        return Vec::new();
    };
    let start = a.lerp(b, 0.5);
    // Round from the start: the longest side's far end, every corner in turn, its near end, the start.
    let mut route = vec![start];
    route.extend((1..=n).filter_map(|k| pts.get((longest.0 + k) % n).copied()));
    route.push(start);
    // On past the start, along the way round, by the overcut.
    let mut left = overcut;
    let mut at = start;
    for k in 1..=n {
        let Some(next) = pts.get((longest.0 + k) % n).copied() else {
            break;
        };
        let d = at.dist(next);
        if d >= left {
            if left > TINY {
                route.push(at.lerp(next, left / d));
            }
            break;
        }
        route.push(next);
        left -= d;
        at = next;
    }
    route
}

/// The holder's axis along a blade route, starting with the blade pointing along `heading`: the
/// points, and the heading it ends with.
fn axis_route(route: &[Vec2], heading: Vec2, r: f64, swivel: f64) -> (Vec<Vec2>, Vec2) {
    let mut out = Vec::new();
    let Some(&first) = route.first() else {
        return (out, heading);
    };
    // Plunged where the blade, as it points, lands on the start.
    out.push(first + heading * r);
    let mut h = heading;
    let mut at = first;
    for &next in route.iter().skip(1) {
        let Some(d) = (next - at).normalized().filter(|_| at.dist(next) > TINY) else {
            continue;
        };
        turn(&mut out, at, h, d, r, swivel);
        out.push(next + d * r);
        h = d;
        at = next;
    }
    (out, h)
}

/// The axis's way from heading `from` to `to` at the corner `at`: nothing for no turn, straight on
/// for a turn up to the swivel angle (the blade follows it round), else a swivel.
fn turn(out: &mut Vec<Vec2>, at: Vec2, from: Vec2, to: Vec2, r: f64, swivel: f64) {
    let angle = det::atan2(from.cross(to), from.dot(to)).abs();
    if angle <= TINY {
        return;
    }
    if angle <= swivel {
        out.push(at + to * r);
    } else {
        swing(out, at, from, to, r);
    }
}

/// The axis swung round `at` at radius `r`, from heading `from` to `to` the short way, in steps.
fn swing(out: &mut Vec<Vec2>, at: Vec2, from: Vec2, to: Vec2, r: f64) {
    let angle = det::atan2(from.cross(to), from.dot(to));
    if angle.abs() <= TINY {
        return;
    }
    // Less a hair, so a turn of a whole number of steps isn't given one more for its rounding.
    let steps = (angle.abs().to_degrees() / SWIVEL_STEP_DEG - 1e-9)
        .ceil()
        .max(1.0) as u32;
    for s in 1..=steps {
        let (sin, cos) = det::sin_cos(angle * f64::from(s) / f64::from(steps));
        let dir = Vec2::new(from.x * cos - from.y * sin, from.x * sin + from.y * cos);
        out.push(at + dir * r);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn spec() -> DragKnifeSpec {
        DragKnifeSpec {
            offset: 0.5,
            depth: 0.3,
            swivel_angle_deg: 30.0,
            overcut: 1.0,
            passes: 1,
        }
    }

    fn path(points: &[(f64, f64)], closed: bool) -> Path {
        Path {
            points: points.iter().map(|&(x, y)| Vec2::new(x, y)).collect(),
            closed,
        }
    }

    fn points(pass: &Pass) -> Vec<Vec2> {
        pass.moves
            .iter()
            .map(|m| Vec2::new(m.to.x, m.to.y))
            .collect()
    }

    fn near(a: Vec2, x: f64, y: f64) -> bool {
        (a.x - x).abs() < 1e-9 && (a.y - y).abs() < 1e-9
    }

    /// A square: plunged half an offset past the middle of its first side, the axis overshoots
    /// each corner by the offset and swivels round it, the blade's trail along each straight run
    /// stays on the square, and the cut runs on past its start by the overcut.
    #[test]
    fn a_square_overshoots_and_swivels_at_each_corner() {
        let square = path(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)], true);
        let tp = drag_knife(&[square], &spec()).unwrap();
        assert_eq!(tp.passes.len(), 1);
        let axis = points(&tp.passes[0]);
        assert!(near(axis[0], 5.5, 0.0), "{:?}", axis[0]);
        for (x, y) in [(10.5, 0.0), (10.0, 10.5), (-0.5, 10.0), (0.0, -0.5)] {
            assert!(
                axis.iter().any(|&q| near(q, x, y)),
                "no overshoot to ({x}, {y})"
            );
        }
        assert!(near(*axis.last().unwrap(), 6.5, 0.0), "{:?}", axis.last());
        assert!(tp.passes[0]
            .moves
            .iter()
            .all(|m| (m.to.z + 0.3).abs() < 1e-12));
        let on_square = |q: Vec2| {
            let edge =
                (q.x.abs()
                    .min((q.x - 10.0).abs())
                    .min(q.y.abs())
                    .min((q.y - 10.0).abs()))
                    < 0.01;
            edge && (-0.01..=10.01).contains(&q.x) && (-0.01..=10.01).contains(&q.y)
        };
        for w in axis.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a.dist(b) > 1.0 {
                let u = (b - a).normalized().unwrap();
                assert!(
                    on_square(a - u * 0.5) && on_square(b - u * 0.5),
                    "{a:?} -> {b:?}"
                );
            } else {
                // A swivel step: on the circle of the offset round a corner.
                let corner = [(10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)]
                    .iter()
                    .any(|&(x, y)| (b.dist(Vec2::new(x, y)) - 0.5).abs() < 1e-9);
                assert!(corner || near(b, 6.5, 0.0), "{b:?}");
            }
        }
    }

    /// A turn up to the swivel angle is followed round; a sharper one is swivelled in 5° steps.
    #[test]
    fn only_a_sharp_turn_swivels() {
        let bend = |deg: f64| {
            let (s, c) = det::sin_cos(deg.to_radians());
            path(
                &[(0.0, 0.0), (10.0, 0.0), (10.0 + 10.0 * c, 10.0 * s)],
                false,
            )
        };
        let axis = |deg: f64| points(&drag_knife(&[bend(deg)], &spec()).unwrap().passes[0]);
        // Plunge, the corner's overshoot, the turn's one step, the end; then back to +X at the end.
        assert_eq!(axis(20.0).len(), 4 + 4);
        assert_eq!(axis(40.0).len(), 2 + 8 + 1 + 8);
    }

    /// An open line ends the offset past its end; the next cut plunges along the heading the last
    /// one left and swivels round its start; the toolpath ends with the blade turned back to +X.
    #[test]
    fn open_lines_end_past_their_end_and_start_from_the_last_heading() {
        let a = path(&[(0.0, 0.0), (10.0, 0.0)], false);
        let b = path(&[(20.0, 0.0), (20.0, 10.0)], false);
        let tp = drag_knife(&[a, b], &spec()).unwrap();
        let (first, second) = (points(&tp.passes[0]), points(&tp.passes[1]));
        assert_eq!(first.len(), 2);
        assert!(near(first[0], 0.5, 0.0) && near(first[1], 10.5, 0.0));
        assert!(near(second[0], 20.5, 0.0), "{:?}", second[0]);
        assert!(second.iter().any(|&q| near(q, 20.0, 0.5)));
        assert!(second.iter().any(|&q| near(q, 20.0, 10.5)));
        assert!(
            near(*second.last().unwrap(), 20.5, 10.0),
            "{:?}",
            second.last()
        );
    }

    /// Each curve is cut its passes, one after the other, each a pass of its own.
    #[test]
    fn passes_repeat_each_curve() {
        let a = path(&[(0.0, 0.0), (10.0, 0.0)], false);
        let b = path(&[(0.0, 5.0), (10.0, 5.0)], false);
        let tp = drag_knife(
            &[a, b],
            &DragKnifeSpec {
                passes: 2,
                ..spec()
            },
        )
        .unwrap();
        let starts: Vec<f64> = tp.passes.iter().map(|q| q.moves[0].to.y).collect();
        assert_eq!(starts, [0.0, 0.0, 5.0, 5.0]);
    }

    #[test]
    fn what_cannot_be_cut_is_refused() {
        let open = [path(&[(0.0, 0.0), (10.0, 0.0)], false)];
        let closed = [path(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], true)];
        let refused = |s: DragKnifeSpec, paths: &[Path]| drag_knife(paths, &s).unwrap_err();
        assert_eq!(
            refused(
                DragKnifeSpec {
                    offset: 0.0,
                    ..spec()
                },
                &open
            ),
            DragKnifeError::Invalid
        );
        assert_eq!(
            refused(
                DragKnifeSpec {
                    depth: f64::NAN,
                    ..spec()
                },
                &open
            ),
            DragKnifeError::Invalid
        );
        assert_eq!(
            refused(
                DragKnifeSpec {
                    swivel_angle_deg: 180.0,
                    ..spec()
                },
                &open
            ),
            DragKnifeError::Swivel
        );
        assert_eq!(
            refused(
                DragKnifeSpec {
                    passes: 0,
                    ..spec()
                },
                &open
            ),
            DragKnifeError::Passes
        );
        assert_eq!(
            refused(
                DragKnifeSpec {
                    passes: 11,
                    ..spec()
                },
                &open
            ),
            DragKnifeError::Passes
        );
        assert_eq!(
            refused(
                DragKnifeSpec {
                    overcut: 0.4,
                    ..spec()
                },
                &closed
            ),
            DragKnifeError::Overcut
        );
        assert!(
            drag_knife(
                &open,
                &DragKnifeSpec {
                    overcut: 0.0,
                    ..spec()
                }
            )
            .is_ok(),
            "an open line needs no overcut"
        );
    }
}
