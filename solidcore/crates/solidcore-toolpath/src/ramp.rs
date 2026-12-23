//! Entering a cut at depth: ramping down along a closed ring or an open polyline at a ramp
//! angle, the plunge a zero angle gives, and the depths a depth splits into.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`ramp_closed`, `ramp_open`,
//! `layer_step`) and `crates/engine/src/lib.rs` (`ramp_loop`).
//!
//! | Rust            | Upstream        |
//! |-----------------|-----------------|
//! | [`layer_step`]  | `layer_step`    |
//! | [`ramp_closed`] | `ramp_closed`   |
//! | [`ramp_open`]   | `ramp_open`     |
//! | [`ramp_loop`]   | `ramp_loop`     |
//!
//! Deviations: upstream's `Params` fields arrive as plain arguments (the parameters are the
//! feature crate's, P2.1). Upstream's `[f64; 2]`/`[f64; 3]` points are [`Vec2`]/[`Vec3`]s, and
//! its `len2` is `det::hypot` and its `tan` is `det::tan` (the pinned transcendentals). Where
//! upstream indexed into its input and panicked, or looped for ever on a non-finite angle or a
//! zero step, this returns the safe answer instead: an empty ring gives no moves, a non-finite
//! angle, depth or segment takes the plunge branch. Angles of 90° or more take the plunge too —
//! a vertical entry; upstream's entry check refused them, and its `tan` is negative above 90°,
//! where its loops would climb for ever. A ramp that would need more than the point cap below
//! to reach depth is refused (`None`) rather than laid down without bound; upstream never met
//! this because its entry check kept angles within 0 to 45 degrees. The ramp formulas, branch
//! structure and tolerances are upstream's otherwise.

use cad_geom::det;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};

/// The most points a ramp may lay down before it is refused: an angle so shallow that the
/// travel to depth would be unbounded (about 1e-9° on a millimetre ring). The cap bounds the
/// ramping, not a ring's own points: a lap of a huge ring is as long as the ring. A refusal
/// beats a silent plunge, which would cut differently from what was asked.
const MAX_RAMP_POINTS: usize = 1 << 16;

/// The depth change between clearing layers: `stepdown` when it is positive — the equal layers
/// into which `max_depth` splits whole — else `max_depth` in one pass (upstream's `layer_step`,
/// its `Params` fields as arguments).
pub fn layer_step(max_depth: f64, stepdown: f64) -> f64 {
    if stepdown > 0.0 {
        max_depth / (max_depth / stepdown).ceil().max(1.0)
    } else {
        max_depth
    }
}

/// Cut once around a closed ring (the first point not repeated) at depth `z`, entering at
/// `start_z` (the depth already cleared above, `start_z >= z`) by ramping down along the ring at
/// `angle_deg` (lapping as often as needed), then one full lap at depth so the ramp's shallow
/// part is cut too. Angle 0, or 90° or more (a vertical entry): start at depth. The result
/// starts at `ring[0]` and follows the ring's direction; it ends where the ramp reached depth,
/// after the lap. An empty ring gives no moves. `None` when the ramp would need more than the
/// point cap to reach depth — an angle so shallow the travel is unbounded: refuse rather than
/// plunge where a ramp was asked for.
pub fn ramp_closed(ring: &[Vec2], z: f64, start_z: f64, angle_deg: f64) -> Option<Vec<Vec3>> {
    let n = ring.len();
    let Some(&r0) = ring.first() else {
        return Some(Vec::new());
    };
    let at = |q: Vec2, zz: f64| Vec3::new(q.x, q.y, zz);
    let perimeter: f64 = ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .take(n)
        .map(|(a, b)| det::hypot(b.x - a.x, b.y - a.y))
        .sum();
    // A non-positive angle, an angle too steep to ramp down (90° or more is a vertical entry),
    // a ring too small to follow, or nothing left to clear: plunge, start at depth and go once
    // around.
    let drop = start_z - z;
    if !angle_deg.is_finite()
        || angle_deg <= 0.0
        || angle_deg >= 90.0
        || n < 2
        || !perimeter.is_finite()
        || perimeter < 1e-6
        || !drop.is_finite()
        || drop < 1e-9
    {
        let mut out: Vec<Vec3> = ring.iter().map(|&q| at(q, z)).collect();
        out.push(at(r0, z));
        return Some(out);
    }
    let slope = det::tan(angle_deg.to_radians());
    let mut cur = at(r0, start_z);
    let mut out = vec![cur];
    // `cur` lies on segment i -> i+1 (or at vertex i).
    // The next ring point after `cur`'s segment, wrapping around: ring[1], ring[2], ...
    let mut i = 0;
    let mut ahead = ring.iter().cycle().skip(1);
    for &next in &mut ahead {
        if out.len() >= MAX_RAMP_POINTS {
            // The angle is so shallow the ramp would lap without end: refuse.
            return None;
        }
        let seg = det::hypot(next.x - cur.x, next.y - cur.y);
        let z_next = cur.z - seg * slope;
        if z_next <= z {
            // Depth is reached part-way along this segment.
            let t = if seg > 0.0 {
                (cur.z - z) / slope / seg
            } else {
                0.0
            };
            cur = Vec3::new(
                cur.x + (next.x - cur.x) * t,
                cur.y + (next.y - cur.y) * t,
                z,
            );
            out.push(cur);
            break;
        }
        cur = Vec3::new(next.x, next.y, z_next);
        out.push(cur);
        i = (i + 1) % n;
    }
    // One full lap at depth, back to where the ramp ended.
    let end = cur;
    out.extend(ring.iter().cycle().skip(i + 1).take(n).map(|&v| at(v, z)));
    out.push(end);
    Some(out)
}

/// Cut along an open polyline at depth `z`, entering from `start_z` (`start_z >= z`) by ramping
/// back and forth along its first segment, then returning to its start at depth. A first segment
/// shorter than 0.5 mm is too short to ramp on, so the ramp runs on over the ones after it, as far
/// as it needs (CAMCarve/routing#115: a round pocket's first raster line is one). Angle 0, or 90°
/// or more (a vertical entry), or a whole path shorter than 0.5 mm, or a non-finite angle: start
/// at depth. `None` when the ramp would need more than the point cap to reach
/// depth — an angle so shallow the travel is unbounded.
pub fn ramp_open(poly: &[Vec2], z: f64, start_z: f64, angle_deg: f64) -> Option<Vec<Vec3>> {
    let at = |q: Vec2, zz: f64| Vec3::new(q.x, q.y, zz);
    let plain = || poly.iter().map(|&q| at(q, z)).collect::<Vec<Vec3>>();
    let drop = start_z - z;
    if !angle_deg.is_finite()
        || angle_deg <= 0.0
        || angle_deg >= 90.0
        || poly.len() < 2
        || !drop.is_finite()
        || drop < 1e-9
    {
        return Some(plain());
    }
    let (Some(&a), Some(&b)) = (poly.first(), poly.get(1)) else {
        // Unreachable while `poly.len() >= 2`; fall back to the plunge rather than panic.
        return Some(plain());
    };
    let seg = det::hypot(b.x - a.x, b.y - a.y);
    let slope = det::tan(angle_deg.to_radians());
    if !seg.is_finite() {
        return Some(plain());
    }
    if seg < LEAST_RAMP {
        return ramp_along(poly, z, start_z, slope);
    }
    let mut out = vec![at(a, start_z)];
    let mut zc = start_z;
    let mut forward = true;
    while zc > z + 1e-12 {
        if out.len() >= MAX_RAMP_POINTS {
            // The angle is so shallow the back-and-forth would go on without end: refuse.
            return None;
        }
        let full_drop = seg * slope;
        let (from, to) = if forward { (a, b) } else { (b, a) };
        if zc - full_drop <= z {
            let t = (zc - z) / full_drop;
            out.push(Vec3::new(
                from.x + (to.x - from.x) * t,
                from.y + (to.y - from.y) * t,
                z,
            ));
            zc = z;
        } else {
            zc -= full_drop;
            out.push(at(to, zc));
        }
        forward = !forward;
    }
    out.push(at(a, z));
    out.extend(poly.iter().skip(1).map(|&q| at(q, z)));
    Some(out)
}

/// The shortest path a ramp runs back and forth on, mm: on less, it is a plunge.
const LEAST_RAMP: f64 = 0.5;

/// Whether an open path is long enough to go down along ([`ramp_open`]). One that is not is a
/// raster's sliver at the rim, which the lap of the edge cuts where there is one.
pub(crate) fn can_ramp_on(path: &[Vec2]) -> bool {
    path_run(path) >= LEAST_RAMP
}

fn path_run(path: &[Vec2]) -> f64 {
    path.iter()
        .zip(path.iter().skip(1))
        .map(|(a, b)| a.dist(*b))
        .sum()
}

/// [`ramp_open`] for a path that starts with a short segment: down the slope along the path until
/// deep enough, or back and forth over as much of it as there is, then back over it at depth to
/// the start and on along the whole path. The path's own start is cut to depth on the way back.
fn ramp_along(poly: &[Vec2], z: f64, start_z: f64, slope: f64) -> Option<Vec<Vec3>> {
    let at = |q: Vec2, zz: f64| Vec3::new(q.x, q.y, zz);
    let length = path_run(poly);
    if !length.is_finite() || length < LEAST_RAMP {
        return Some(poly.iter().map(|&q| at(q, z)).collect());
    }
    let mut out: Vec<Vec3> = Vec::new();
    let mut zc = start_z;
    let (mut i, mut forward) = (0usize, true);
    out.extend(poly.first().map(|&q| at(q, zc)));
    // `i` is the point the ramp has got to; each step goes on to the next, turning at the ends.
    while zc > z + 1e-12 {
        if out.len() >= MAX_RAMP_POINTS {
            return None;
        }
        if i + 1 >= poly.len() {
            forward = false;
        } else if i == 0 {
            forward = true;
        }
        let j = if forward { i + 1 } else { i - 1 };
        let (from, to) = (*poly.get(i)?, *poly.get(j)?);
        let drop = from.dist(to) * slope;
        if zc - drop <= z {
            let t = if drop > 0.0 { (zc - z) / drop } else { 0.0 };
            out.push(at(from + (to - from) * t, z));
            zc = z;
            if !forward {
                i = j;
            }
        } else {
            zc -= drop;
            out.push(at(to, zc));
            i = j;
        }
    }
    // Back to the start at depth: over the points between, then the whole path.
    out.extend(poly.iter().take(i + 1).rev().map(|&q| at(q, z)));
    out.extend(poly.iter().skip(1).map(|&q| at(q, z)));
    Some(out)
}

/// The moves that cut one closed clearing pass: `pass` is the loop at depth `pass[0].z` (its
/// first point may be repeated at the end), entering from `start_z` by ramping at `angle_deg`.
/// Returns the start point and the moves after it — the same moves [`ramp_closed`] gives, split
/// at its first point. An empty pass gives the zero point and no moves (upstream indexed into
/// the pass and panicked); `None` when [`ramp_closed`] refuses the ramp.
pub fn ramp_loop(pass: &[Vec3], start_z: f64, angle_deg: f64) -> Option<(Vec3, Vec<Vec3>)> {
    let Some(&first) = pass.first() else {
        return Some((Vec3::ZERO, Vec::new()));
    };
    let z = first.z;
    // The ring of distinct points (the pass repeats its first point at the end).
    let mut ring: Vec<Vec3> = pass.to_vec();
    if ring.len() > 1
        && ring
            .first()
            .zip(ring.last())
            .is_some_and(|(f, l)| det::hypot(f.x - l.x, f.y - l.y) < 1e-9)
    {
        ring.pop();
    }
    let flat: Vec<Vec2> = ring.iter().map(|p| Vec2::new(p.x, p.y)).collect();
    let mut out = ramp_closed(&flat, z, start_z, angle_deg)?.into_iter();
    let start = out.next().unwrap_or(Vec3::ZERO);
    Some((start, out.collect()))
}

/// How the tool goes down into each pass of a cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RampShape {
    /// Down along the cut, which then goes once round at depth.
    #[default]
    Along,
    /// Out along the cut and back while going down, to start the pass where it went in.
    BackAndForth,
    /// Down all the way round, pass after pass without lifting, and once round at the bottom.
    Spiral,
}

/// The angle that goes down `drop` over `distance` along the cut, degrees; with no distance, the
/// angle given.
pub fn ramp_angle(drop: f64, angle_deg: f64, distance: f64) -> f64 {
    if distance > 0.0 && distance.is_finite() {
        det::atan(drop / distance).to_degrees()
    } else {
        angle_deg
    }
}

/// The first `length` of a path: a closed one runs on round, an open one ends where it ends.
fn first_of(path: &[Vec2], closed: bool, length: f64) -> Vec<Vec2> {
    let Some(&start) = path.first() else {
        return Vec::new();
    };
    let mut out = vec![start];
    let (mut at, mut left) = (start, length);
    let round = if closed { path.len() } else { 0 };
    for &q in path.iter().skip(1).chain(path.iter().take(round.min(1))) {
        let l = det::hypot(q.x - at.x, q.y - at.y);
        if l >= left {
            let t = if l > 0.0 { left / l } else { 0.0 };
            out.push(Vec2::new(at.x + (q.x - at.x) * t, at.y + (q.y - at.y) * t));
            return out;
        }
        left -= l;
        at = q;
        out.push(q);
    }
    out
}

/// Out along a path and back while going down from `start_z` to `z` at `angle_deg`, ending where
/// it began: each leg on its own, its points in the order they are cut, the second running back
/// over the first. No legs when there is nothing to go down, the angle is a plunge, or the path
/// is shorter than the 0.5 mm [`ramp_open`] ramps along too. `None`
/// when the ramp would need more than the point cap.
pub fn back_and_forth(
    path: &[Vec2],
    closed: bool,
    z: f64,
    start_z: f64,
    angle_deg: f64,
) -> Option<Vec<Vec<Vec3>>> {
    let drop = start_z - z;
    let long: f64 = path
        .iter()
        .zip(path.iter().skip(1))
        .chain(path.last().zip(path.first()).filter(|_| closed))
        .map(|(a, b)| det::hypot(b.x - a.x, b.y - a.y))
        .sum();
    let ramps = angle_deg > 0.0 && angle_deg < 90.0;
    let down = drop > 1e-9 && drop.is_finite();
    let room = long >= 0.5 && long.is_finite();
    if !ramps || !down || !room {
        return Some(Vec::new());
    }
    let travel = drop / det::tan(angle_deg.to_radians());
    // Half of a closed cut at most, so a leg never meets its own start.
    let most = if closed { long / 2.0 } else { long };
    let trips = (travel / (2.0 * most) - 1e-9).ceil().max(1.0);
    let leg = travel / (2.0 * trips);
    let run = first_of(path, closed, leg);
    let points = trips * run.len() as f64 * 2.0;
    if points > MAX_RAMP_POINTS as f64 || !points.is_finite() {
        return None;
    }
    let mut far = vec![0.0];
    for (a, b) in run.iter().zip(run.iter().skip(1)) {
        far.push(far.last().copied().unwrap_or(0.0) + det::hypot(b.x - a.x, b.y - a.y));
    }
    let whole = far.last().copied().unwrap_or(0.0).max(1e-12);
    let legs = trips as usize * 2;
    let per = drop / legs as f64;
    Some(
        (0..legs)
            .map(|k| {
                let top = start_z - per * k as f64;
                let at = |(q, s): (&Vec2, &f64), back: bool| {
                    let part = if back { 1.0 - s / whole } else { s / whole };
                    Vec3::new(q.x, q.y, top - per * part)
                };
                let pts = run.iter().zip(&far);
                if k % 2 == 0 {
                    pts.map(|p| at(p, false)).collect()
                } else {
                    pts.rev().map(|p| at(p, true)).collect()
                }
            })
            .collect(),
    )
}

/// Round a closed ring down from the surface to the last of `depths`, a lap for each, and once
/// more round at the bottom: one pass, the tool never lifting.
pub fn spiral(ring: &[Vec2], depths: &[f64]) -> Vec<Vec3> {
    let Some(&start) = ring.first() else {
        return Vec::new();
    };
    let round: Vec<Vec2> = ring
        .iter()
        .skip(1)
        .chain(std::iter::once(&start))
        .copied()
        .collect();
    let mut far = Vec::with_capacity(round.len());
    let (mut at, mut long) = (start, 0.0);
    for q in &round {
        long += det::hypot(q.x - at.x, q.y - at.y);
        far.push(long);
        at = *q;
    }
    let mut out = vec![Vec3::new(start.x, start.y, 0.0)];
    let mut top = 0.0;
    for &d in depths {
        out.extend(round.iter().zip(&far).map(|(q, s)| {
            let part = if long > 0.0 { s / long } else { 1.0 };
            Vec3::new(q.x, q.y, -(top + (d - top) * part))
        }));
        top = d;
    }
    out.extend(round.iter().map(|q| Vec3::new(q.x, q.y, -top)));
    out
}

#[cfg(test)]
mod tests {
    use cad_geom::det;
    use cad_values::{Vec2, Vec3};

    use super::{layer_step, ramp_closed, ramp_loop, ramp_open};

    fn p2(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn p3(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn layer_step_splits_the_depth_into_whole_layers() {
        // Hand-checked: 1 mm in layers of at most 0.5 is 0.5; in layers of at most 0.3 it is
        // 1/4 (4 layers of 0.25); with no stepdown it is the whole depth.
        assert_eq!(layer_step(1.0, 0.5), 0.5);
        assert_eq!(layer_step(1.0, 0.3), 0.25);
        assert_eq!(layer_step(1.0, 0.0), 1.0);
        assert!((layer_step(2.5, 1.0) - 2.5 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn short_loops_lap_around_while_ramping() {
        // Ported from Carvepath's `short_loops_lap_around_while_ramping`: a 2 mm square loop,
        // 1 mm deep at 3°, so the ramp is 1/tan(3°) long and laps about 2.4 times.
        let pass = [
            p3(0.0, 0.0, -1.0),
            p3(2.0, 0.0, -1.0),
            p3(2.0, 2.0, -1.0),
            p3(0.0, 2.0, -1.0),
            p3(0.0, 0.0, -1.0),
        ];
        let (start, mv) = ramp_loop(&pass, 0.0, 3.0).expect("a 3° ramp fits its cap");
        assert_eq!(start.z, 0.0, "the first layer ramps from the stock top");
        let ramp_len: f64 = std::iter::once(start)
            .chain(mv.iter().copied())
            .collect::<Vec<Vec3>>()
            .windows(2)
            .take_while(|w| w[0].z > -1.0 + 1e-9)
            .map(|w| det::hypot(w[1].x - w[0].x, w[1].y - w[0].y))
            .sum();
        let expected = 1.0 / det::tan(3f64.to_radians());
        assert!(
            (ramp_len - expected).abs() < 1e-6,
            "ramp {ramp_len:.4} mm, expected {expected:.4}"
        );
        assert!(
            mv.iter()
                .all(|q| q.x >= -1e-9 && q.x <= 2.0 + 1e-9 && q.y >= -1e-9 && q.y <= 2.0 + 1e-9),
            "stays on the loop"
        );
    }

    #[test]
    fn zero_ramp_angle_plunges() {
        // Ported from Carvepath's `zero_ramp_angle_plunges`: with no ramp angle the tool starts
        // at depth and every move is at depth.
        let pass = [
            p3(0.0, 0.0, -1.0),
            p3(4.0, 0.0, -1.0),
            p3(4.0, 3.0, -1.0),
            p3(0.0, 0.0, -1.0),
        ];
        let (start, mv) = ramp_loop(&pass, 0.0, 0.0).expect("a plunge always succeeds");
        assert!((start.z + 1.0).abs() < 1e-9, "plunge straight to depth");
        assert!(mv.iter().all(|q| (q.z + 1.0).abs() < 1e-9));
    }

    #[test]
    fn the_ramp_never_outruns_its_angle_and_the_loop_is_cut_at_depth() {
        // The P1.1 half of Carvepath's `end_mill_ramps_in_and_cuts_every_loop_fully_at_depth`,
        // on a hand-built 10x5 rectangle: no move drops faster than the ramp angle allows, and
        // the loop is cut over its full length at the final depth.
        let ring = [p2(0.0, 0.0), p2(10.0, 0.0), p2(10.0, 5.0), p2(0.0, 5.0)];
        let out = ramp_closed(&ring, -1.0, 0.0, 3.0).expect("a 3° ramp fits its cap");
        let slope = det::tan(3f64.to_radians());
        for w in out.windows(2) {
            let horiz = det::hypot(w[1].x - w[0].x, w[1].y - w[0].y);
            let drop = w[0].z - w[1].z;
            assert!(
                drop <= horiz * slope + 1e-4,
                "ramp too steep: {:?} -> {:?}",
                w[0],
                w[1]
            );
        }
        let perimeter: f64 = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .take(ring.len())
            .map(|(a, b)| det::hypot(b.x - a.x, b.y - a.y))
            .sum();
        let at_depth: f64 = out
            .windows(2)
            .filter(|w| (w[0].z + 1.0).abs() < 1e-9 && (w[1].z + 1.0).abs() < 1e-9)
            .map(|w| det::hypot(w[1].x - w[0].x, w[1].y - w[0].y))
            .sum();
        assert!(
            at_depth >= perimeter - 1e-6,
            "{at_depth:.3} of {perimeter:.3} mm cut at depth"
        );
    }

    #[test]
    fn ramp_loop_is_ramp_closed_split_at_its_first_point() {
        // New (Carvepath lacked it): the two entry points agree, moves and all, on the same
        // ramped 2 mm square.
        let sq = [p2(0.0, 0.0), p2(2.0, 0.0), p2(2.0, 2.0), p2(0.0, 2.0)];
        let pass = [
            p3(0.0, 0.0, -1.0),
            p3(2.0, 0.0, -1.0),
            p3(2.0, 2.0, -1.0),
            p3(0.0, 2.0, -1.0),
            p3(0.0, 0.0, -1.0),
        ];
        let (start, mv) = ramp_loop(&pass, 0.0, 3.0).expect("a 3° ramp fits its cap");
        let whole = ramp_closed(&sq, -1.0, 0.0, 3.0).expect("a 3° ramp fits its cap");
        let joined: Vec<Vec3> = std::iter::once(start).chain(mv.iter().copied()).collect();
        assert_eq!(joined, whole);
    }

    #[test]
    fn an_open_path_ramps_back_and_forth_on_its_first_segment() {
        // New (Carvepath's `ramp_open` had no test): a 10 mm first segment at 3° drops
        // 10*tan(3°) ≈ 0.524 per trip, so reaching 1 mm deep takes one full trip and one
        // part-way trip back; the ramp stays on the first segment, then the path follows at
        // depth from its start.
        let poly = [p2(0.0, 0.0), p2(10.0, 0.0), p2(10.0, 5.0)];
        let out = ramp_open(&poly, -1.0, 0.0, 3.0).expect("a 3° ramp fits its cap");
        assert_eq!(
            out.len(),
            6,
            "start, full trip, part-way trip at depth, back at start, then the rest"
        );
        assert_eq!(out[0], p3(0.0, 0.0, 0.0));
        assert_eq!(out[1], p3(10.0, 0.0, -10.0 * det::tan(3f64.to_radians())));
        assert!(
            out[1..3].iter().all(|q| q.y.abs() < 1e-12),
            "the ramp stays on the first segment"
        );
        assert!(
            (out[2].z + 1.0).abs() < 1e-12,
            "the part-way trip reaches depth"
        );
        assert!(
            out[2].x > 0.0 && out[2].x < 10.0,
            "part-way back: {:?}",
            out[2]
        );
        assert_eq!(out[3], p3(0.0, 0.0, -1.0), "back at the start, at depth");
        assert_eq!(out[4], p3(10.0, 0.0, -1.0));
        assert_eq!(out[5], p3(10.0, 5.0, -1.0));
        let drop = out[0].z - out[1].z;
        let horiz = (out[1].x - out[0].x).abs();
        assert!(
            (drop - horiz * det::tan(3f64.to_radians())).abs() < 1e-9,
            "the first trip drops at the ramp angle"
        );
    }

    #[test]
    fn a_zero_angle_or_a_short_first_segment_plunges() {
        // New: both plunge conditions, hand-checked.
        let poly = [p2(0.0, 0.0), p2(10.0, 0.0), p2(10.0, 5.0)];
        let flat = ramp_open(&poly, -1.0, 0.0, 0.0).expect("a plunge always succeeds");
        assert_eq!(
            flat,
            vec![p3(0.0, 0.0, -1.0), p3(10.0, 0.0, -1.0), p3(10.0, 5.0, -1.0)]
        );
        let short = [p2(0.0, 0.0), p2(0.2, 0.0), p2(0.2, 0.2)];
        let flat = ramp_open(&short, -1.0, 0.0, 3.0).expect("a plunge always succeeds");
        assert_eq!(
            flat,
            vec![p3(0.0, 0.0, -1.0), p3(0.2, 0.0, -1.0), p3(0.2, 0.2, -1.0)]
        );
    }

    /// CAMCarve/routing#115: a path whose first segment is too short to ramp on ramps over the
    /// ones after it, never steeper than asked, and then cuts the whole path at depth. 1 mm at 3°
    /// is 19.08 mm of ramp: three trips over a 5.2 mm path and part of a fourth.
    #[test]
    fn a_short_first_segment_ramps_on_over_the_next() {
        let poly = [p2(0.0, 0.0), p2(0.2, 0.0), p2(0.2, 5.0)];
        let slope = det::tan(3f64.to_radians());
        for depth in [0.1, 0.27, 1.0] {
            let out = ramp_open(&poly, -depth, 0.0, 3.0).expect("a 3° ramp fits its cap");
            assert_eq!(out[0], p3(0.0, 0.0, 0.0));
            for w in out.windows(2) {
                let run = det::hypot(w[1].x - w[0].x, w[1].y - w[0].y);
                assert!(w[0].z - w[1].z <= run * slope + 1e-9, "{depth}: {w:?}");
            }
            let n = out.len();
            assert_eq!(
                out[n - 3..],
                poly.map(|q| p3(q.x, q.y, -depth)),
                "the whole path at depth, from its start"
            );
        }
    }

    #[test]
    fn empty_and_degenerate_inputs_give_no_moves() {
        // New (Carvepath indexed into these and panicked): empty rings and passes give no
        // moves, and a one-point ring plunges in place.
        assert!(ramp_closed(&[], -1.0, 0.0, 3.0)
            .expect("an empty ring is not a refusal")
            .is_empty());
        assert_eq!(
            ramp_loop(&[], 0.0, 3.0),
            Some((Vec3::ZERO, Vec::new())),
            "an empty pass gives the zero point and no moves"
        );
        assert!(ramp_open(&[], -1.0, 0.0, 3.0)
            .expect("an empty path is not a refusal")
            .is_empty());
        let one = [p2(1.0, 1.0)];
        let out = ramp_closed(&one, -1.0, 0.0, 3.0).expect("a one-point ring plunges");
        assert_eq!(out, vec![p3(1.0, 1.0, -1.0), p3(1.0, 1.0, -1.0)]);
        // A non-finite angle takes the plunge instead of looping for ever.
        let sq = [p2(0.0, 0.0), p2(2.0, 0.0), p2(2.0, 2.0), p2(0.0, 2.0)];
        let out = ramp_closed(&sq, -1.0, 0.0, f64::NAN).expect("a plunge always succeeds");
        assert!(out.iter().all(|q| (q.z + 1.0).abs() < 1e-9));
        let out = ramp_open(&sq, -1.0, 0.0, f64::NAN).expect("a plunge always succeeds");
        assert!(out.iter().all(|q| (q.z + 1.0).abs() < 1e-9));
    }

    #[test]
    fn a_steep_angle_plunges_and_a_so_shallow_one_is_refused() {
        // New (the review's hostile inputs; Carvepath's entry check refused these angles, so
        // its loops never met them): 90° or more is a vertical entry — a plunge, every move at
        // depth, the ring or path followed once. Above 90° tan is negative, so the old code's
        // depth would climb on every step and never be reached.
        let sq = [p2(0.0, 0.0), p2(2.0, 0.0), p2(2.0, 2.0), p2(0.0, 2.0)];
        let pass = [
            p3(0.0, 0.0, -1.0),
            p3(2.0, 0.0, -1.0),
            p3(2.0, 2.0, -1.0),
            p3(0.0, 2.0, -1.0),
            p3(0.0, 0.0, -1.0),
        ];
        for &angle in &[90.0, 120.0, 180.0] {
            let out = ramp_closed(&sq, -1.0, 0.0, angle).expect("a plunge always succeeds");
            assert!(
                out.iter().all(|q| (q.z + 1.0).abs() < 1e-9),
                "angle {angle}: every move at depth"
            );
            assert_eq!(
                out.len(),
                5,
                "angle {angle}: the ring once, its first point repeated"
            );
            let out = ramp_open(&sq, -1.0, 0.0, angle).expect("a plunge always succeeds");
            assert!(
                out.iter().all(|q| (q.z + 1.0).abs() < 1e-9),
                "angle {angle}: every move at depth"
            );
            assert_eq!(out.len(), 4, "angle {angle}: the path once");
            let (start, mv) = ramp_loop(&pass, 0.0, angle).expect("a plunge always succeeds");
            assert!(
                (start.z + 1.0).abs() < 1e-9,
                "angle {angle}: ramp_loop plunges too"
            );
            assert!(mv.iter().all(|q| (q.z + 1.0).abs() < 1e-9), "angle {angle}");
        }
        // About 1e-9°: the ramp would travel some 3e11 mm to reach a millimetre deep, so it
        // passes the plunge guards and exceeds the point cap. Refused, not silently plunged —
        // and it ends, rather than allocating without bound.
        assert!(
            ramp_closed(&sq, -1.0, 0.0, 1e-9).is_none(),
            "1e-9° on a 2 mm ring is refused"
        );
        assert!(
            ramp_open(&sq, -1.0, 0.0, 1e-9).is_none(),
            "1e-9° back and forth is refused"
        );
        assert!(
            ramp_loop(&pass, 0.0, 1e-9).is_none(),
            "ramp_loop refuses the same ramp"
        );
        // A shallow angle that fits its cap still ramps, and reaches depth: the refusal is
        // only for the unbounded cases. 30° drops tan(30°) per mm, so this 1 mm ramp ends
        // inside its first lap.
        let out = ramp_closed(&sq, -1.0, 0.0, 30.0).expect("30° fits its cap");
        assert!(
            out.iter().any(|q| (q.z + 1.0).abs() < 1e-9),
            "30° reaches depth"
        );
        assert!(
            out.len() < 64,
            "30° on a 2 mm ring takes a few chords: {}",
            out.len()
        );
    }
}
