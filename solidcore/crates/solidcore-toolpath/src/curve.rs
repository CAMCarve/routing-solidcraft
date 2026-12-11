//! Flattening [`Seg2`] segments to polylines and chaining them into paths: the shape every
//! toolpath operation works on, whether it came from a sketch profile or a picked curve.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/lib.rs` (`flatten`, `Path`, `sketch_paths`,
//! `build_loop`, `simplify`) and `crates/engine/src/ops.rs` (`simplify_indices`,
//! `dist_to_segment`).
//!
//! | Rust                 | Upstream             |
//! |----------------------|----------------------|
//! | [`flatten`]          | `flatten`            |
//! | [`Path`]             | `Path`               |
//! | [`chain_paths`]      | `sketch_paths`       |
//! | [`chain_loop`]       | `build_loop`         |
//! | [`simplify`]         | `simplify`           |
//! | [`simplify_indices`] | `simplify_indices`   |
//! | [`dist_to_segment`]  | `dist_to_segment`    |
//!
//! Deviations: upstream's plugin `Curve` JSON is gone — the segments are `cad-values`' `Seg2`,
//! which carries a circle as a full-turn arc and a conic by its weight (upstream by the shape
//! ratio `rho`, clamped to keep the weight finite; here the weight is clamped to the range
//! upstream's clamp gave, and a non-finite weight falls back to an ordinary quadratic).
//! Upstream's arcs always ran anticlockwise from start to end; a `Seg2` arc's sweep carries the
//! direction, negative runs clockwise. Upstream's splines and ellipses were "not yet": a
//! `Seg2` cubic or Bézier flattens through the kernel's one segment evaluator, at its control
//! polygon's length over the step. Upstream's `Sketch` filtered construction curves and looked
//! curves up by id: here the caller leaves out the curves it does not want, and [`chain_loop`]
//! reports a curve by its index. Upstream's `flatten` and `build_loop` returned string errors
//! and `sketch_paths` could not fail at all: here [`chain_loop`] returns a [`ChainError`] and
//! [`chain_paths`] is infallible (a `Seg2` always flattens). Upstream's `build_loop` took a lone
//! open curve for a loop, returning its points without the last one — a ring would cut a closing
//! chord that is not in the design; here a lone piece whose ends do not meet is refused. A
//! non-positive or non-finite step samples at the fewest points instead of dividing by it and
//! hanging, and the chord count is capped (`MAX_CHORDS`), so a step too small or a length that
//! overflows to infinity gives a bounded answer instead of an allocation without bound (upstream
//! turned an infinite length into `usize::MAX` chords and a capacity panic). Upstream's
//! `simplify` indexed its points and its keep flags directly (`pts[a]`, `keep[0]`); here the
//! indices go through `.get()` — the walk never reaches outside the points, and one out of range
//! would skip its split rather than panic — and its squared distances are products rather than
//! `powi(2)`, the same bits. Upstream's `simplify_indices` indexes the same way (`pts[a]`,
//! `keep[0]`, `keep[i]` in its filter); here it goes through `.get()` and a zip as well. The
//! chain tolerance, the sampling formulas and the chaining algorithm are upstream's otherwise.

use std::collections::HashMap;

use cad_geom::det;
use cad_geom::sketch::seg_point_at;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Seg2, Vec2, Vec3};

/// The chain tolerance: segment ends within it join, as upstream's `TOL`.
const TOL: f64 = 1e-3;

/// The most chords one segment may flatten into: a step too small for the length, or a length
/// that overflows, samples at the cap rather than allocating without bound. Upstream's
/// `(len / step).ceil() as usize` turned an infinite length into `usize::MAX` chords and a
/// capacity panic; a 1e-12 step asked for 1e13 chords on an ordinary segment.
const MAX_CHORDS: usize = 1 << 16;

/// Flatten one segment to a polyline (`start`..=`end`, the end included), each chord at most
/// `step` long. A whole turn takes at least 8 chords (upstream's circle), a partial arc at
/// least 2, a line at least 1. The chord count never passes `MAX_CHORDS`: a step too small,
/// or a length that is not finite, samples at the cap or at the per-kind floor. A segment whose
/// length overflows is not a real one: its floor samples are whatever its arithmetic gives.
pub fn flatten(seg: &Seg2, step: f64) -> Vec<Vec2> {
    // The number of chords a length needs at this step; 0 for a step or a length that cannot be
    // used (a non-positive or non-finite step, or a length that overflows to infinity or is
    // NaN), which leaves the per-kind floor to sample as sparsely as it can.
    let span = |len: f64| {
        if step > 0.0 && step.is_finite() && len.is_finite() {
            (len / step).min(MAX_CHORDS as f64)
        } else {
            0.0
        }
    };
    match *seg {
        Seg2::Line { a, b } => {
            let n = span(a.dist(b)).ceil().max(1.0) as usize;
            (0..=n)
                .map(|i| {
                    let t = i as f64 / n as f64;
                    a + (b - a) * t
                })
                .collect()
        }
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let whole = sweep.abs() >= std::f64::consts::TAU;
            let n = span(radius * sweep.abs())
                .ceil()
                .max(if whole { 8.0 } else { 2.0 }) as usize;
            (0..=n)
                .map(|i| {
                    let t = start + sweep * i as f64 / n as f64;
                    Vec2::new(
                        center.x + radius * det::cos(t),
                        center.y + radius * det::sin(t),
                    )
                })
                .collect()
        }
        Seg2::Conic { a, apex, b, w } => {
            // A rational quadratic Bézier; the apex carries weight `w`.
            let w = if w.is_finite() {
                w.clamp(1e-6, 1e6)
            } else {
                1.0
            };
            let n = span(a.dist(apex) + apex.dist(b)).ceil().max(2.0) as usize;
            (0..=n)
                .map(|i| {
                    let t = i as f64 / n as f64;
                    let (b0, b1, b2) = (
                        det::powi(1.0 - t, 2),
                        2.0 * t * (1.0 - t) * w,
                        det::powi(t, 2),
                    );
                    let d = b0 + b1 + b2;
                    Vec2::new(
                        (b0 * a.x + b1 * apex.x + b2 * b.x) / d,
                        (b0 * a.y + b1 * apex.y + b2 * b.y) / d,
                    )
                })
                .collect()
        }
        // Not in upstream's plugin format: sampled through the kernel's one segment
        // evaluator, spaced by the control polygon's length over the step.
        Seg2::Cubic { p0, p1, p2, p3 } => {
            let n = span(p0.dist(p1) + p1.dist(p2) + p2.dist(p3))
                .ceil()
                .max(2.0) as usize;
            (0..=n)
                .map(|i| seg_point_at(seg, i as f64 / n as f64))
                .collect()
        }
        Seg2::Bezier { n: deg, p } => {
            let poly: f64 = p
                .iter()
                .take(usize::from(deg))
                .zip(p.iter().skip(1))
                .map(|(a, b)| a.dist(*b))
                .sum();
            let n = span(poly).ceil().max(2.0) as usize;
            (0..=n)
                .map(|i| seg_point_at(seg, i as f64 / n as f64))
                .collect()
        }
    }
}

/// A chain of segments joined end to end, as a polyline. A closed path does not repeat its
/// first point at the end.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    /// The points, in order.
    pub points: Vec<Vec2>,
    /// Whether the path closes on itself.
    pub closed: bool,
}

/// Why [`chain_loop`] could not follow its curves into a closed loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainError {
    /// No curves were given: there is no loop to follow.
    Empty,
    /// The curve at index `at` does not meet the chain built so far: its ends are further than
    /// the chain tolerance from the chain's current end.
    Gap {
        /// The index of the curve that did not meet.
        at: usize,
    },
    /// The curves meet end to end but do not close back on the first one.
    NotClosed,
}

impl std::fmt::Display for ChainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChainError::Empty => write!(f, "the loop has no curves"),
            ChainError::Gap { at } => write!(f, "curve {at} does not meet the chain"),
            ChainError::NotClosed => write!(f, "the loop does not close back on its first curve"),
        }
    }
}

impl std::error::Error for ChainError {}

/// All the curves, chained into paths where their ends meet (only where exactly two curve ends
/// meet; at a junction of three or more, paths stop). A piece that closes on itself (a circle)
/// is a closed path of its own. The caller leaves out the curves it does not want in the cut
/// (construction lines, upstream's `construction` flag).
pub fn chain_paths(curves: &[Seg2], step: f64) -> Vec<Path> {
    let mut pieces: Vec<Vec<Vec2>> = Vec::new();
    for c in curves {
        let piece = flatten(c, step);
        // A piece too short to follow (flatten always gives at least two points, so this is
        // upstream's guard kept for a change in `flatten`).
        if piece.len() >= 2 {
            pieces.push(piece);
        }
    }
    // The ends of every open piece, to find where exactly two meet.
    let key = |q: &Vec2| ((q.x / TOL).round() as i64, (q.y / TOL).round() as i64);
    let mut ends: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, p) in pieces.iter().enumerate() {
        if start(p).dist(end(p)) > TOL {
            ends.entry(key(&start(p))).or_default().push(i);
            ends.entry(key(&end(p))).or_default().push(i);
        }
    }
    let mut used = vec![false; pieces.len()];
    let mut out = Vec::new();
    for i in 0..pieces.len() {
        let Some(used_i) = used.get_mut(i) else {
            continue;
        };
        if *used_i {
            continue;
        }
        *used_i = true;
        let Some(mut chain) = pieces.get(i).cloned() else {
            continue;
        };
        if start(&chain).dist(end(&chain)) <= TOL {
            chain.pop();
            out.push(Path {
                points: chain,
                closed: true,
            });
            continue;
        }
        // Grow forward, then backward, through ends shared by exactly two pieces.
        for _dir in 0..2 {
            loop {
                let tail = end(&chain);
                let Some(cands) = ends.get(&key(&tail)) else {
                    break;
                };
                if cands.len() != 2 {
                    break;
                }
                let Some(&j) = cands
                    .iter()
                    .find(|&&j| !used.get(j).copied().unwrap_or(true))
                else {
                    break;
                };
                if let Some(slot) = used.get_mut(j) {
                    *slot = true;
                }
                let Some(mut q) = pieces.get(j).cloned() else {
                    break;
                };
                if start(&q).dist(tail) > end(&q).dist(tail) {
                    q.reverse();
                }
                chain.extend(q.into_iter().skip(1));
            }
            chain.reverse();
        }
        let closed = chain.len() > 2 && start(&chain).dist(end(&chain)) <= TOL;
        if closed {
            chain.pop();
        }
        out.push(Path {
            points: chain,
            closed,
        });
    }
    out
}

/// Join the curves end to end into one closed polyline (the first point not repeated). The
/// curves may be listed in any order and direction; each is placed at whichever of its ends is
/// nearer the chain's current end. A lone curve is a loop only when its own ends meet: an open
/// one taken as a ring would cut a closing chord that is not in the design, so it is refused.
pub fn chain_loop(curves: &[Seg2], step: f64) -> Result<Vec<Vec2>, ChainError> {
    let pieces: Vec<Vec<Vec2>> = curves.iter().map(|c| flatten(c, step)).collect();
    if pieces.is_empty() {
        return Err(ChainError::Empty);
    }
    if pieces.len() == 1 {
        // A lone piece is its own loop only when its ends meet; its last point then repeats
        // its first and is dropped.
        let mut p = pieces.first().cloned().unwrap_or_default();
        if p.len() >= 2 && start(&p).dist(end(&p)) <= TOL {
            p.pop();
            return Ok(p);
        }
        return Err(ChainError::NotClosed);
    }
    let mut iter = pieces.into_iter();
    let Some(mut out) = iter.next() else {
        // Unreachable: `pieces` is non-empty.
        return Err(ChainError::Empty);
    };
    let Some(second) = iter.next() else {
        // Unreachable: `pieces` holds at least two.
        return Err(ChainError::Empty);
    };
    // Orient the first piece so that its end touches the second piece.
    let near = end(&out)
        .dist(start(&second))
        .min(end(&out).dist(end(&second)));
    if near > TOL {
        out.reverse();
    }
    // Join the rest, each at whichever of its ends is nearer, and refuse a gap.
    let mut rest: Vec<Vec<Vec2>> = Vec::new();
    rest.push(second);
    rest.extend(iter);
    for (k, mut p) in rest.into_iter().enumerate() {
        let cur = end(&out);
        if start(&p).dist(cur) > end(&p).dist(cur) {
            p.reverse();
        }
        if start(&p).dist(cur) > TOL {
            return Err(ChainError::Gap { at: k + 1 });
        }
        out.extend(p.into_iter().skip(1));
    }
    if start(&out).dist(end(&out)) > TOL {
        return Err(ChainError::NotClosed);
    }
    out.pop();
    Ok(out)
}

/// The first point of a run. Runs are built non-empty; an empty one gives the default rather
/// than a panic, as upstream's `end` did.
fn start(p: &[Vec2]) -> Vec2 {
    p.first().copied().unwrap_or_default()
}

/// The last point of a run, as [`start`] is its first.
fn end(p: &[Vec2]) -> Vec2 {
    p.last().copied().unwrap_or_default()
}

/// Drop the points a chord covers: the first and last points are kept, and a stretch between two
/// kept points splits further wherever a point between them is more than `tol` from the chord
/// (upstream's `simplify`, its recursive Douglas-Peucker test on an explicit stack). A point
/// exactly `tol` off stays dropped, and of equal worst deviations the first wins (upstream's
/// strict `>`). Fewer than three points come back as they are.
pub fn simplify(pts: &[Vec3], tol: f64) -> Vec<Vec3> {
    let n = pts.len();
    if n < 3 {
        return pts.to_vec();
    }
    let mut keep = vec![false; n];
    if let Some(first) = keep.get_mut(0) {
        *first = true;
    }
    if let Some(last) = keep.get_mut(n - 1) {
        *last = true;
    }
    let mut stack = vec![(0, n - 1)];
    while let Some((a, b)) = stack.pop() {
        let (Some(&pa), Some(&pb)) = (pts.get(a), pts.get(b)) else {
            continue;
        };
        let (dx, dy, dz) = (pb.x - pa.x, pb.y - pa.y, pb.z - pa.z);
        let l2 = dx * dx + dy * dy + dz * dz;
        let (mut worst, mut idx) = (0.0, a);
        for (i, q) in pts.iter().enumerate().take(b).skip(a + 1) {
            let (ax, ay, az) = (q.x - pa.x, q.y - pa.y, q.z - pa.z);
            let t = if l2 == 0.0 {
                0.0
            } else {
                (ax * dx + ay * dy + az * dz) / l2
            };
            let t = t.clamp(0.0, 1.0);
            let (ex, ey, ez) = (ax - t * dx, ay - t * dy, az - t * dz);
            let d = (ex * ex + ey * ey + ez * ez).sqrt();
            if d > worst {
                worst = d;
                idx = i;
            }
        }
        if worst > tol {
            if let Some(k) = keep.get_mut(idx) {
                *k = true;
            }
            stack.push((a, idx));
            stack.push((idx, b));
        }
    }
    pts.iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(p, _)| *p)
        .collect()
}

/// The indices of `pts` a line needs to stay within `tol` of every point (upstream's
/// `simplify_indices`, Douglas–Peucker in 3D on an explicit stack, as [`simplify`] is): the
/// first and last always, in order. A point exactly `tol` off stays dropped, and of equal worst
/// deviations the first wins (upstream's strict `>`), as here. Fewer than three points come back
/// as they are.
pub fn simplify_indices(pts: &[Vec3], tol: f64) -> Vec<usize> {
    let n = pts.len();
    if n <= 2 {
        return (0..n).collect();
    }
    let mut keep = vec![false; n];
    if let Some(first) = keep.get_mut(0) {
        *first = true;
    }
    if let Some(last) = keep.get_mut(n - 1) {
        *last = true;
    }
    // A stack, not recursion: a pass can have hundreds of thousands of points.
    let mut stack = vec![(0usize, n - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (Some(&pa), Some(&pb)) = (pts.get(a), pts.get(b)) else {
            continue;
        };
        let (mut far, mut worst) = (a, -1.0f64);
        for (i, p) in pts.iter().enumerate().take(b).skip(a + 1) {
            let d = dist_to_segment(*p, pa, pb);
            if d > worst {
                (far, worst) = (i, d);
            }
        }
        if worst > tol {
            if let Some(k) = keep.get_mut(far) {
                *k = true;
            }
            stack.push((a, far));
            stack.push((far, b));
        }
    }
    (0..n)
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(i, _)| i)
        .collect()
}

/// The distance from `p` to the segment `a`–`b`, in 3D (upstream's `dist_to_segment`): the
/// perpendicular's foot when it falls between the ends, and the nearer end's otherwise.
pub fn dist_to_segment(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
    let (ax, ay, az) = (p.x - a.x, p.y - a.y, p.z - a.z);
    let len2 = dx * dx + dy * dy + dz * dz;
    let t = if len2 > 0.0 {
        ((ax * dx + ay * dy + az * dz) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (ex, ey, ez) = (ax - dx * t, ay - dy * t, az - dz * t);
    (ex * ex + ey * ey + ez * ez).sqrt()
}

#[cfg(test)]
mod tests {
    use cad_geom::det;
    use cad_values::{Seg2, Vec2, Vec3};

    use super::{
        chain_loop, chain_paths, dist_to_segment, flatten, simplify, simplify_indices, ChainError,
        Path, MAX_CHORDS,
    };

    fn p(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
        Seg2::Line {
            a: p(a.0, a.1),
            b: p(b.0, b.1),
        }
    }

    fn arc(center: (f64, f64), radius: f64, start: f64, sweep: f64) -> Seg2 {
        Seg2::Arc {
            center: p(center.0, center.1),
            radius,
            start,
            sweep,
        }
    }

    fn dist(a: &Vec2, b: &Vec2) -> f64 {
        det::hypot(a.x - b.x, a.y - b.y)
    }

    #[test]
    fn curves_chain_into_open_and_closed_paths() {
        // Ported from Carvepath's `curves_chain_into_open_and_closed_paths` (its sketch JSON
        // becomes a plain segment list; the construction line is left out, as the caller does).
        // An open L of two lines plus an arc continuing it; a closed triangle; a circle; and a
        // junction of three lines that stops chains.
        let curves = [
            line((0.0, 0.0), (10.0, 0.0)),
            line((10.0, 10.0), (10.0, 0.0)),
            // From (20, 10) anticlockwise to (10, 10) about (15, 10): a half turn.
            arc((15.0, 10.0), 5.0, 0.0, std::f64::consts::PI),
            line((30.0, 0.0), (40.0, 0.0)),
            line((40.0, 0.0), (35.0, 8.0)),
            line((35.0, 8.0), (30.0, 0.0)),
            // A circle: a full turn, a closed path of its own.
            arc((60.0, 5.0), 3.0, 0.0, std::f64::consts::TAU),
            line((0.0, 30.0), (10.0, 30.0)),
            line((10.0, 30.0), (20.0, 30.0)),
            line((10.0, 30.0), (10.0, 40.0)),
        ];
        let paths = chain_paths(&curves, 0.2);
        let closed: Vec<&Path> = paths.iter().filter(|path| path.closed).collect();
        let open: Vec<&Path> = paths.iter().filter(|path| !path.closed).collect();
        assert_eq!(closed.len(), 2, "the triangle and the circle");
        // The L and the arc are one open path from (0, 0) to (20, 10) (or reversed), 10+10+π·5
        // long; the sampled chords fall a little short of the arc's length.
        let lpath = open
            .iter()
            .find(|path| path.points.iter().any(|q| q.x == 0.0 && q.y == 0.0))
            .copied()
            .expect("the L path starts at (0, 0)");
        let len: f64 = lpath
            .points
            .windows(2)
            .map(|w| det::hypot(w[1].x - w[0].x, w[1].y - w[0].y))
            .sum();
        assert!(
            (len - (20.0 + std::f64::consts::PI * 5.0)).abs() < 0.05,
            "length {len}"
        );
        let ends = [lpath.points[0], *lpath.points.last().unwrap()];
        assert!(
            ends.contains(&p(0.0, 0.0))
                && ends
                    .iter()
                    .any(|e| (e.x - 20.0).abs() < 1e-9 && (e.y - 10.0).abs() < 1e-9),
            "ends {ends:?}"
        );
        // The three-lines junction: three separate open paths meet there, and the whole set is
        // the L path plus those three (the triangle closed, the circle closed).
        let at_junction = open
            .iter()
            .filter(|path| {
                path.points
                    .iter()
                    .any(|q| (q.x - 10.0).abs() < 1e-9 && (q.y - 30.0).abs() < 1e-9)
            })
            .count();
        assert_eq!(at_junction, 3);
        assert_eq!(open.len(), 4);
    }

    #[test]
    fn flatten_samples_a_line_within_the_step() {
        // Hand-checked: a 10 mm line at step 1 takes 10 chords, 11 points, ends exact.
        let pts = flatten(&line((0.0, 0.0), (10.0, 0.0)), 1.0);
        assert_eq!(pts.len(), 11);
        assert_eq!(pts[0], p(0.0, 0.0));
        assert_eq!(*pts.last().unwrap(), p(10.0, 0.0));
        for w in pts.windows(2) {
            assert!((w[1].x - w[0].x - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn flatten_closes_a_circle_and_honours_the_step() {
        // Hand-checked: a unit circle at step 0.5 takes ceil(2π/0.5) = 13 chords; the last
        // point repeats the first and every point sits on the circle.
        let pts = flatten(&arc((0.0, 0.0), 1.0, 0.0, std::f64::consts::TAU), 0.5);
        assert_eq!(pts.len(), 14);
        assert!(dist(&pts[0], pts.last().unwrap()) < 1e-12);
        for q in &pts {
            let r = (q.x * q.x + q.y * q.y).sqrt();
            assert!((r - 1.0).abs() < 1e-12, "point {q:?} at r {r}");
        }
        for w in pts.windows(2) {
            let chord = det::hypot(w[1].x - w[0].x, w[1].y - w[0].y);
            assert!(chord <= 0.5 + 1e-12, "chord {chord}");
        }
    }

    #[test]
    fn flatten_runs_an_arc_the_way_its_sweep_points() {
        // Hand-checked: the half turn anticlockwise from (1, 0) passes through (0, 1); the
        // same turn clockwise passes through (0, -1). Upstream's arcs only ran anticlockwise.
        let ccw = flatten(&arc((0.0, 0.0), 1.0, 0.0, std::f64::consts::PI), 1.0);
        assert!(ccw
            .iter()
            .any(|q| (q.x).abs() < 1e-12 && (q.y - 1.0).abs() < 1e-12));
        let cw = flatten(&arc((0.0, 0.0), 1.0, 0.0, -std::f64::consts::PI), 1.0);
        assert!(cw
            .iter()
            .any(|q| (q.x).abs() < 1e-12 && (q.y + 1.0).abs() < 1e-12));
    }

    #[test]
    fn flatten_a_conic_hits_its_rational_quadratic_midpoint() {
        // Hand-checked at t = 1/2 with weight 1: the control polygon is 2·sqrt(8) long, so at
        // step 1 the middle of the 6 chords is exactly t = 1/2, where the weights give
        // (0.25·a + 0.5·apex + 0.25·b) / 1 = (0, 1).
        let seg = Seg2::Conic {
            a: p(-2.0, 0.0),
            apex: p(0.0, 2.0),
            b: p(2.0, 0.0),
            w: 1.0,
        };
        let pts = flatten(&seg, 1.0);
        assert_eq!(pts[0], p(-2.0, 0.0));
        assert_eq!(*pts.last().unwrap(), p(2.0, 0.0));
        let mid = *pts.get(pts.len() / 2).unwrap();
        assert!(
            (mid.x).abs() < 1e-12 && (mid.y - 1.0).abs() < 1e-12,
            "midpoint {mid:?}"
        );
    }

    #[test]
    fn flatten_a_cubic_hits_its_control_based_midpoint() {
        // Hand-checked: a cubic with controls (0,0) (0,10) (10,10) (10,0) passes through
        // (5, 7.5) at t = 1/2.
        let seg = Seg2::Cubic {
            p0: p(0.0, 0.0),
            p1: p(0.0, 10.0),
            p2: p(10.0, 10.0),
            p3: p(10.0, 0.0),
        };
        let pts = flatten(&seg, 1.0);
        assert_eq!(pts[0], p(0.0, 0.0));
        assert_eq!(*pts.last().unwrap(), p(10.0, 0.0));
        let mid = *pts.get(pts.len() / 2).unwrap();
        assert!(
            (mid.x - 5.0).abs() < 1e-12 && (mid.y - 7.5).abs() < 1e-12,
            "midpoint {mid:?}"
        );
    }

    #[test]
    fn flatten_bounds_its_chord_count() {
        // New (the review's hostile inputs; upstream turned these into an allocation without
        // bound, or into usize::MAX chords and a capacity panic): a step too small caps at
        // MAX_CHORDS chords, and a length that overflows to infinity samples at the floor.
        let pts = flatten(&line((0.0, 0.0), (10.0, 0.0)), 1e-12);
        assert_eq!(
            pts.len(),
            MAX_CHORDS + 1,
            "the chord count caps instead of allocating without bound"
        );
        assert_eq!(pts[0], p(0.0, 0.0));
        assert_eq!(*pts.last().unwrap(), p(10.0, 0.0));
        // 1e308 - (-1e308) overflows to infinity, so the line's length is not usable: the line
        // samples as its floor, two points. The points themselves are whatever the segment's
        // arithmetic gives (inf minus a finite end overflows); the segment is not a real one,
        // and the answer is bounded and ends.
        let huge = line((-1e308, 0.0), (1e308, 0.0));
        let pts = flatten(&huge, 0.1);
        assert_eq!(pts.len(), 2, "an overflowing length samples at the floor");
        // chain_paths inherits the bound: the same segments chain without exhausting memory.
        let paths = chain_paths(&[huge, line((0.0, 0.0), (10.0, 0.0))], 1e-12);
        assert!(
            paths.iter().all(|path| path.points.len() <= MAX_CHORDS + 1),
            "every chained path is bounded"
        );
    }

    #[test]
    fn chain_loop_joins_curves_into_a_closed_polyline() {
        // Hand-checked: the four sides of a 10x10 square, listed in any order and direction,
        // chain into the four corners with the first point not repeated.
        let curves = [
            line((10.0, 10.0), (0.0, 10.0)),
            line((0.0, 0.0), (0.0, 10.0)),
            line((0.0, 0.0), (10.0, 0.0)),
            line((10.0, 0.0), (10.0, 10.0)),
        ];
        let pts = chain_loop(&curves, 20.0).unwrap_or_default();
        assert_eq!(pts.len(), 4);
        let mut xs: Vec<f64> = pts.iter().map(|q| q.x.abs()).collect();
        let mut ys: Vec<f64> = pts.iter().map(|q| q.y.abs()).collect();
        xs.sort_by(f64::total_cmp);
        ys.sort_by(f64::total_cmp);
        assert_eq!(xs, vec![0.0, 0.0, 10.0, 10.0]);
        assert_eq!(ys, vec![0.0, 0.0, 10.0, 10.0]);
        // A lone full-turn arc is its own loop: at least 8 points, all on the circle.
        let one = chain_loop(&[arc((0.0, 0.0), 1.0, 0.0, std::f64::consts::TAU)], 0.5)
            .unwrap_or_default();
        assert!(one.len() >= 8);
        for q in &one {
            let r = (q.x * q.x + q.y * q.y).sqrt();
            assert!((r - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn chain_loop_refuses_a_gap_and_an_open_end() {
        // Two lines that do not meet, and three that meet end to end but never close back.
        let gap = chain_loop(
            &[
                line((0.0, 0.0), (10.0, 0.0)),
                line((20.0, 0.0), (20.0, 10.0)),
            ],
            20.0,
        )
        .expect_err("a gap stops the chain");
        assert_eq!(gap, ChainError::Gap { at: 1 });
        let open = chain_loop(
            &[
                line((0.0, 0.0), (10.0, 0.0)),
                line((10.0, 0.0), (20.0, 0.0)),
                line((20.0, 0.0), (30.0, 10.0)),
            ],
            20.0,
        )
        .expect_err("an open chain does not close");
        assert_eq!(open, ChainError::NotClosed);
        // A lone open curve is not a loop: taken as a ring it would cut a closing chord that
        // is not in the design (upstream's `build_loop` returned its points without the last).
        let lone_line = chain_loop(&[line((0.0, 0.0), (10.0, 0.0))], 20.0)
            .expect_err("a lone open line is not a loop");
        assert_eq!(lone_line, ChainError::NotClosed);
        let lone_arc = chain_loop(&[arc((0.0, 0.0), 1.0, 0.0, std::f64::consts::PI)], 20.0)
            .expect_err("a lone open arc is not a loop");
        assert_eq!(lone_arc, ChainError::NotClosed);
        assert_eq!(chain_loop(&[], 20.0), Err(ChainError::Empty));
    }

    fn v3(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn simplify_drops_the_points_a_chord_covers() {
        // Hand-checked: on a straight line the middles are within the tolerance of the
        // end-to-end chord, so only the ends stay; a corner is 0.7 mm off its chord and stays;
        // a depth change is a deviation too, in 3D.
        let line = [
            v3(0.0, 0.0, 0.0),
            v3(1.0, 0.0, 0.0),
            v3(2.0, 0.0, 0.0),
            v3(3.0, 0.0, 0.0),
        ];
        assert_eq!(
            simplify(&line, 0.002),
            vec![v3(0.0, 0.0, 0.0), v3(3.0, 0.0, 0.0)],
            "the middles are on the chord"
        );
        let corner = [v3(0.0, 0.0, 0.0), v3(1.0, 0.0, 0.0), v3(1.0, 1.0, 0.0)];
        assert_eq!(
            simplify(&corner, 0.002),
            corner.to_vec(),
            "the corner is 0.7 mm off the chord"
        );
        let ramp = [v3(0.0, 0.0, 0.0), v3(1.0, 0.0, -1.0), v3(2.0, 0.0, 0.0)];
        assert_eq!(
            simplify(&ramp, 0.002),
            ramp.to_vec(),
            "1 mm of depth is a deviation"
        );
        // Fewer than three points come back as they are.
        assert_eq!(
            simplify(&[v3(0.0, 0.0, 0.0)], 0.25),
            vec![v3(0.0, 0.0, 0.0)]
        );
        assert!(simplify(&[], 0.25).is_empty());
        assert_eq!(
            simplify(&[v3(0.0, 0.0, 0.0), v3(1.0, 1.0, 0.0)], 0.25),
            vec![v3(0.0, 0.0, 0.0), v3(1.0, 1.0, 0.0)]
        );
    }

    #[test]
    fn simplify_drops_a_point_exactly_at_the_tolerance() {
        // Upstream's test is strict (`worst > tol`), so a point exactly tol off its chord is
        // dropped and one a hair further off is kept. 0.25 and its square are exact in binary,
        // so the deviation is exactly 0.25.
        let at = [v3(0.0, 0.0, 0.0), v3(1.0, 0.25, 0.0), v3(2.0, 0.0, 0.0)];
        assert_eq!(
            simplify(&at, 0.25),
            vec![v3(0.0, 0.0, 0.0), v3(2.0, 0.0, 0.0)],
            "exactly at the tolerance: dropped"
        );
        assert_eq!(
            simplify(&at, 0.24),
            at.to_vec(),
            "a hair over the tolerance: kept"
        );
    }

    #[test]
    fn simplify_keeps_every_point_within_the_tolerance() {
        // Upstream's `simplifying_keeps_every_point_within_the_tolerance` (crates/engine/tests/
        // ops.rs, on its simplify_indices): after simplifying, the first and last points stay,
        // the run thins, and every original point lies within tol of the chord between the kept
        // points that bracket it. Hand-checked on a 90-degree arc of radius 25 sampled every
        // degree (91 points, 0.44 mm apart): halving until each chord's sagitta reaches the
        // 0.02 mm tolerance leaves chords near 2.8 degrees (sagitta 0.0075 mm), so the arc
        // thins to about a third of its points; the exact count depends on ties, the invariant
        // does not.
        let arc: Vec<Vec3> = (0..=90)
            .map(|k| {
                let a = (f64::from(k)).to_radians();
                v3(25.0 * det::cos(a), 25.0 * det::sin(a), 0.0)
            })
            .collect();
        assert_eq!(arc.len(), 91);
        let kept = simplify(&arc, 0.02);
        assert_eq!(kept.first(), Some(&arc[0]), "the first point stays");
        assert_eq!(
            kept.last(),
            Some(&arc[arc.len() - 1]),
            "the last point stays"
        );
        assert!(
            kept.len() < arc.len() / 2,
            "the arc thins: {} of {}",
            kept.len(),
            arc.len()
        );
        // Every original point is within tol of the kept chord that brackets it.
        let mut i = 0;
        for w in kept.windows(2) {
            while arc.get(i).is_some_and(|&q| q != w[1]) {
                let d = dist_to_segment(arc[i], w[0], w[1]);
                assert!(d <= 0.02 + 1e-12, "point {i} is {d} from the chord");
                i += 1;
            }
            i += 1;
        }
        assert_eq!(i, arc.len(), "every point is bracketed by a kept chord");
    }

    #[test]
    fn simplifying_keeps_every_point_within_the_tolerance() {
        // Ported from Carvepath's `simplifying_keeps_every_point_within_the_tolerance`
        // (crates/engine/tests/ops.rs). Upstream's case was a relief job's passes — arcs
        // sampled at 0.15 mm; the relief is P1.6's — so the runs here are arcs sampled at
        // 0.15 mm the same way, plus a straight run. The same assertions: the ends kept, the
        // middles thinned well, and every point within the tolerance of the kept line through
        // the points between two kept ones.
        let tol = 0.02;
        let arc = |c: (f64, f64), r: f64, from_deg: f64, to_deg: f64, steps: usize, z: f64| {
            (0..=steps)
                .map(|i| {
                    let a = (from_deg + (to_deg - from_deg) * i as f64 / steps as f64).to_radians();
                    v3(c.0 + r * det::cos(a), c.1 + r * det::sin(a), z)
                })
                .collect::<Vec<Vec3>>()
        };
        let runs: Vec<Vec<Vec3>> = vec![
            // A 50 mm radius half turn at 0.15 mm a chord (1048 points).
            arc((0.0, 0.0), 50.0, 0.0, 180.0, 1047, -1.0),
            // A 10 mm radius quarter turn at 0.15 mm a chord (105 points).
            arc((20.0, 20.0), 10.0, 0.0, 90.0, 104, -2.0),
            // A straight run at 0.1 mm a chord, which thins to its two ends.
            (0..=100)
                .map(|i| v3(f64::from(i) * 0.1, 30.0, -1.0))
                .collect(),
        ];
        for pts in &runs {
            let keep = simplify_indices(pts, tol);
            assert_eq!(keep.first(), Some(&0));
            assert_eq!(keep.last(), Some(&(pts.len() - 1)));
            assert!(
                keep.len() < pts.len() / 3 || pts.len() < 10,
                "arcs sampled at 0.15 mm thin well: {} of {}",
                keep.len(),
                pts.len()
            );
            for w in keep.windows(2) {
                for p in &pts[w[0]..=w[1]] {
                    assert!(dist_to_segment(*p, pts[w[0]], pts[w[1]]) <= tol + 1e-12);
                }
            }
        }
    }
}
