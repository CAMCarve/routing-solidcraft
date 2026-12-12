//! Fitting the longest arc onto a run of points: what the G-code writer's G2/G3 words need —
//! how many points the arc covers after its start, its centre, and the way it turns. A run whose
//! depth changes in step with the angle turned is one helical arc (a ramp around a circle),
//! which the writer emits as a helix.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`fit_arc`, `circle_through`,
//! `run_turn`, `ARC_TOLERANCE_MM`, `ARC_MIN_STEPS`, `ARC_MAX_RADIUS_MM`).
//!
//! | Rust                  | Upstream             |
//! |-----------------------|----------------------|
//! | [`fit_arc`]           | `fit_arc`            |
//! | [`ARC_TOLERANCE_MM`]  | `ARC_TOLERANCE_MM`   |
//! | [`ARC_MIN_STEPS`]     | `ARC_MIN_STEPS`      |
//! | [`ARC_MAX_RADIUS_MM`] | `ARC_MAX_RADIUS_MM`  |
//!
//! Deviations: upstream's `[f64; 3]` points are [`Vec3`]s and its `[f64; 2]` centres [`Vec2`]s;
//! its atan2, cos and hypot are the pinned `det` ones, the same bits; upstream indexed its points
//! and its runs directly (`pts[e]`, `run[0]`), here the indices go through `.get()` — the walk
//! never reaches outside the points. The formulas are upstream's, v0.1.4's fix included: the way
//! the run turns is read off its going round the centre (in `run_turn`), not off the bend of its
//! first three points, which on a gentle arc can bend the other way within the tolerance — and
//! the wrong G2/G3 sends the controller the long way round the circle.
//!
//! The tolerance, the minimum steps and the maximum radius are the constants here, as upstream's
//! writer and laser pass them; they are not parameters from a design. The writer (P2.3) is what
//! turns a fit into G2/G3 words. Upstream's callers only ever passed those constants, so upstream
//! never fed [`fit_arc`] a hostile one; here they are public API, so a non-negative finite `tol`
//! is required (a NaN or infinite tolerance refuses nothing and would make any one-way run an
//! arc — the review's finding 1). `max_r` and `min_steps` are left as upstream's.

use cad_geom::det;
use cad_values::{Vec2, Vec3};

/// How far, mm, a run of points may stray from the circle to be one arc (upstream's
/// `ARC_TOLERANCE_MM`).
pub const ARC_TOLERANCE_MM: f64 = 0.005;

/// The least steps a run must have to be looked at as an arc (upstream's `ARC_MIN_STEPS`).
pub const ARC_MIN_STEPS: usize = 4;

/// The largest radius, mm, an arc may have (upstream's `ARC_MAX_RADIUS_MM`).
pub const ARC_MAX_RADIUS_MM: f64 = 2000.0;

/// The longest arc starting at `pts[0]`: how many points it covers after the start, its centre
/// (XY) and whether it turns counter-clockwise about that centre. Every point of a run lies
/// within `tol` mm of one circle, turning one way by less than half a turn a step, with a depth
/// that is the start's or changes steadily with the angle turned (a helix, as a ramp makes), and
/// each chord between neighbours bows less than `tol` from the arc, so the arc is the path the
/// points trace. A run must have at least `min_steps` steps, sweep less than a full turn and
/// have a radius of at most `max_r`; straight runs and anything else give `None`.
///
/// `tol` must be non-negative and finite: a NaN or infinite one refuses nothing below, so any
/// one-way run would become an arc however far its points stray from the circle. Anything else
/// gives `None`. `max_r` is not guarded: a NaN one already gives `None` through the comparison,
/// and an infinite one only lifts the radius cap.
pub fn fit_arc(
    pts: &[Vec3],
    tol: f64,
    min_steps: usize,
    max_r: f64,
) -> Option<(usize, Vec2, bool)> {
    if !(tol >= 0.0 && tol.is_finite()) {
        return None;
    }
    let p0 = *pts.first()?;
    let mut best = None;
    let mut e = min_steps;
    while e < pts.len() {
        let (Some(&pm), Some(&pe)) = (pts.get(e / 2), pts.get(e)) else {
            break;
        };
        let Some((c, r)) = circle_through(p0, pm, pe) else {
            break;
        };
        let Some(run) = pts.get(..=e) else {
            break;
        };
        // The way the run goes round the centre, not the bend of its first three points: on a
        // gentle arc those can bend the other way within the tolerance, and the wrong G2/G3 makes
        // the controller go the long way round the circle.
        let Some(ccw) = (r <= max_r).then(|| run_turn(run, c, r, tol)).flatten() else {
            break;
        };
        best = Some((e, c, ccw));
        e += 1;
    }
    best
}

/// An arc's centre relative to its start, in the plane: the I and J a controller's G2/G3 word
/// carries (upstream's writer works them out from the fit's centre, ops.rs l.1663). `start` is
/// the arc's first point; its Z is ignored, as the arc is planar and I and J are always in XY.
pub fn arc_offsets(start: Vec3, centre: Vec2) -> (f64, f64) {
    (centre.x - start.x, centre.y - start.y)
}

/// The circle in XY through three points, or `None` when they are (nearly) in a line.
fn circle_through(a: Vec3, b: Vec3, c: Vec3) -> Option<(Vec2, f64)> {
    let (bx, by, cx, cy) = (b.x - a.x, b.y - a.y, c.x - a.x, c.y - a.y);
    let d = 2.0 * (bx * cy - by * cx);
    if d.abs() < 1e-12 {
        return None;
    }
    let (b2, c2) = (bx * bx + by * by, cx * cx + cy * cy);
    let ux = (cy * b2 - by * c2) / d;
    let uy = (bx * c2 - cx * b2) / d;
    let r = (ux * ux + uy * uy).sqrt();
    r.is_finite().then_some((Vec2::new(a.x + ux, a.y + uy), r))
}

/// Whether `run` traces an arc of the circle `c`, `r` (see [`fit_arc`]): `Some(true)` when it
/// turns counter-clockwise about `c`, `Some(false)` clockwise, `None` when it is no such arc.
fn run_turn(run: &[Vec3], c: Vec2, r: f64, tol: f64) -> Option<bool> {
    let angle = |p: Vec3| det::atan2(p.y - c.y, p.x - c.x);
    let mut swept = 0.0;
    let mut sign = 0.0;
    // The angle turned at each point, to check the depth against.
    let mut turned = Vec::with_capacity(run.len());
    turned.push(0.0);
    for (&p, &q) in run.iter().zip(run.iter().skip(1)) {
        if (det::hypot(q.x - c.x, q.y - c.y) - r).abs() > tol {
            return None;
        }
        let mut d = angle(q) - angle(p);
        if d > std::f64::consts::PI {
            d -= std::f64::consts::TAU;
        } else if d < -std::f64::consts::PI {
            d += std::f64::consts::TAU;
        }
        // Each step turns the same way, by a visible amount.
        if d.abs() < 1e-9 || (sign != 0.0 && d.signum() != sign) {
            return None;
        }
        sign = d.signum();
        // The chord's bow from the arc (its sagitta) stays within tolerance.
        if r * (1.0 - det::cos(d.abs() / 2.0)) > tol {
            return None;
        }
        swept += d.abs();
        turned.push(swept);
    }
    if swept >= std::f64::consts::TAU - 1e-3 {
        return None;
    }
    // Depth: level, or changing in step with the angle (a helix); anything else stays lines.
    let (Some(&first), Some(&last)) = (run.first(), run.last()) else {
        return None;
    };
    let (z0, z1) = (first.z, last.z);
    let helical = run
        .iter()
        .zip(&turned)
        .all(|(p, t)| (p.z - (z0 + (z1 - z0) * t / swept)).abs() <= 1e-4);
    helical.then_some(sign > 0.0)
}

#[cfg(test)]
mod tests {
    use cad_geom::det;
    use cad_values::{Vec2, Vec3};

    use super::{arc_offsets, fit_arc, ARC_MAX_RADIUS_MM, ARC_MIN_STEPS, ARC_TOLERANCE_MM};

    /// Points along a circle's arc, `steps` chords from `from_deg` to `to_deg` at depth `z`.
    fn arc_points(c: Vec2, r: f64, from_deg: f64, to_deg: f64, steps: usize, z: f64) -> Vec<Vec3> {
        (0..=steps)
            .map(|i| {
                let a = (from_deg + (to_deg - from_deg) * i as f64 / steps as f64).to_radians();
                Vec3::new(c.x + r * det::cos(a), c.y + r * det::sin(a), z)
            })
            .collect()
    }

    #[test]
    fn points_along_a_circle_are_one_arc_turning_their_way() {
        // Ported from Carvepath's `points_along_a_circle_are_one_arc_turning_their_way`
        // (crates/engine/tests/ops.rs): the same quarter turn of the same circle at the same
        // sampling fits as one arc, the same way round; the reverse runs clockwise; an arc then a
        // straight run stops where the circle does.
        let ccw = arc_points(Vec2::new(10.0, 5.0), 3.175, 0.0, 90.0, 24, -2.0);
        let (e, c, turns_ccw) =
            fit_arc(&ccw, ARC_TOLERANCE_MM, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM).unwrap();
        assert_eq!(e, 24, "the whole quarter turn");
        assert!(
            (c.x - 10.0).abs() < 1e-6 && (c.y - 5.0).abs() < 1e-6,
            "{c:?}"
        );
        assert!(turns_ccw);
        let cw = arc_points(Vec2::new(10.0, 5.0), 3.175, 90.0, 0.0, 24, -2.0);
        assert!(
            !fit_arc(&cw, ARC_TOLERANCE_MM, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM)
                .unwrap()
                .2
        );
        // An arc then a straight run: the arc stops where the circle does.
        let mut then_line = ccw.clone();
        then_line.extend([
            Vec3::new(10.0 - 5.0, 8.175, -2.0),
            Vec3::new(10.0 - 10.0, 8.175, -2.0),
        ]);
        assert_eq!(
            fit_arc(
                &then_line,
                ARC_TOLERANCE_MM,
                ARC_MIN_STEPS,
                ARC_MAX_RADIUS_MM
            )
            .unwrap()
            .0,
            24
        );
    }

    #[test]
    fn a_nearly_straight_arc_turns_the_way_its_points_go_round_the_centre() {
        // Ported from Carvepath's
        // `a_nearly_straight_arc_turns_the_way_its_points_go_round_the_centre`
        // (crates/engine/tests/ops.rs) — v0.1.4's fix: a gentle arc, as 3D roughing makes, 2
        // degrees of a 71.6 mm circle, counter-clockwise. Its second point lies 4 µm inside the
        // circle (within the tolerance), so the first three points alone bend clockwise. G2 here
        // would send the controller 358 degrees the long way round.
        let mut gentle = arc_points(Vec2::ZERO, 71.6, 88.0, 90.0, 8, -1.0);
        let a = 88.25_f64.to_radians();
        gentle[1] = Vec3::new(
            (71.6 - 0.004) * det::cos(a),
            (71.6 - 0.004) * det::sin(a),
            -1.0,
        );
        let (e, _, ccw) =
            fit_arc(&gentle, ARC_TOLERANCE_MM, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM).unwrap();
        assert_eq!(e, 8);
        assert!(ccw, "counter-clockwise round the centre: G3");
        let mut back = gentle.clone();
        back.reverse();
        // Reversed, the nudged point is second from the end; nudge the new second point outward
        // (the same flip for a clockwise run).
        let a = 89.75_f64.to_radians();
        back[1] = Vec3::new(
            (71.6 + 0.004) * det::cos(a),
            (71.6 + 0.004) * det::sin(a),
            -1.0,
        );
        assert!(
            !fit_arc(&back, ARC_TOLERANCE_MM, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM)
                .unwrap()
                .2,
            "clockwise: G2"
        );
    }

    #[test]
    fn a_steady_ramp_around_a_circle_is_one_helical_arc() {
        // Ported from Carvepath's `a_steady_ramp_around_a_circle_is_one_helical_arc`
        // (crates/engine/tests/ops.rs): a half turn whose depth falls 0.02 mm a step is one
        // helical arc, still turning counter-clockwise.
        let mut helix = arc_points(Vec2::ZERO, 5.0, 0.0, 180.0, 72, 0.0);
        for (i, p) in helix.iter_mut().enumerate() {
            p.z = -0.02 * i as f64;
        }
        let (e, _, ccw) =
            fit_arc(&helix, ARC_TOLERANCE_MM, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM).unwrap();
        assert_eq!(e, 72);
        assert!(ccw);
    }

    #[test]
    fn lines_coarse_polygons_and_uneven_depths_are_not_arcs() {
        // Ported from Carvepath's
        // `lines_coarse_polygons_and_uneven_depths_are_not_arcs`
        // (crates/engine/tests/ops.rs): a straight run, an octagon's corners (on a circle, but
        // its sides bow far from it), a depth that changes unevenly along the circle, and a full
        // circle (no single arc sweeps a whole turn) are not one arc.
        let fit = |p: &[Vec3]| fit_arc(p, ARC_TOLERANCE_MM, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM);
        let line: Vec<Vec3> = (0..10)
            .map(|i| Vec3::new(f64::from(i), 0.0, -1.0))
            .collect();
        assert!(fit(&line).is_none(), "a straight run");
        // An octagon's corners lie on a circle, but its sides bow far from it: not an arc.
        assert!(fit(&arc_points(Vec2::ZERO, 20.0, 0.0, 270.0, 6, -1.0)).is_none());
        // A depth that changes unevenly along the circle stays lines.
        let mut uneven = arc_points(Vec2::ZERO, 5.0, 0.0, 180.0, 72, -1.0);
        for (i, p) in uneven.iter_mut().enumerate() {
            p.z = -0.001 * (i * i) as f64;
        }
        assert!(fit(&uneven).is_none());
        // A full circle is split: no single arc sweeps a whole turn.
        let full = arc_points(Vec2::ZERO, 5.0, 0.0, 360.0, 72, -1.0);
        assert!(fit(&full).unwrap().0 < 72);
    }

    #[test]
    fn a_bad_tolerance_refuses_every_run() {
        // The review's finding 1: with a NaN or infinite `tol`, the distance and sagitta checks
        // (`x > tol`) refuse nothing, and any one-way run that turns steadily through its first,
        // middle and last points becomes an arc however far its other points stray from the
        // circle — an octagon's corners among them. The guard refuses before the walk; the
        // "not arcs" cases still give `None`, and so does a run the real tolerance fits.
        let line: Vec<Vec3> = (0..10)
            .map(|i| Vec3::new(f64::from(i), 0.0, -1.0))
            .collect();
        let octagon = arc_points(Vec2::ZERO, 20.0, 0.0, 270.0, 6, -1.0);
        let quarter = arc_points(Vec2::new(10.0, 5.0), 3.175, 0.0, 90.0, 24, -2.0);
        for bad in [f64::NAN, f64::INFINITY, -1.0] {
            let fit = |p: &[Vec3]| fit_arc(p, bad, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM);
            assert!(fit(&line).is_none(), "a straight run at tol {bad}");
            assert!(fit(&octagon).is_none(), "an octagon at tol {bad}");
            assert!(fit(&quarter).is_none(), "a quarter turn at tol {bad}");
        }
        // The same quarter turn fits with the real tolerance.
        assert!(fit_arc(&quarter, ARC_TOLERANCE_MM, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM).is_some());
    }

    #[test]
    fn arc_offsets_are_the_centre_measured_from_the_start() {
        // The writer's I and J. Offsets the other way, and the start's Z ignored (the arc is
        // planar).
        let (i, j) = arc_offsets(Vec3::new(1.0, 2.0, -3.0), Vec2::new(4.0, 6.0));
        assert!(
            (i - 3.0).abs() < 1e-12 && (j - 4.0).abs() < 1e-12,
            "{i} {j}"
        );
        let (i, j) = arc_offsets(Vec3::new(5.0, 0.5, 9.0), Vec2::new(2.0, 1.0));
        assert!(
            (i + 3.0).abs() < 1e-12 && (j - 0.5).abs() < 1e-12,
            "{i} {j}"
        );
        // The offsets of a fit: the start is on the circle, so they sit at its radius.
        let pts = arc_points(Vec2::new(0.0, 0.0), 2.5, 0.0, 90.0, 24, -1.0);
        let (e, c, _ccw) =
            fit_arc(&pts, ARC_TOLERANCE_MM, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM).unwrap();
        let (i, j) = arc_offsets(pts[0], c);
        assert!((det::hypot(i, j) - 2.5).abs() < 1e-9, "radius {i} {j}");
        assert_eq!(pts[e].z, -1.0);
    }
}
