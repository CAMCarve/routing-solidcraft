//! The passes of a toolpath as the machine draws them: the moves it makes between them, and the
//! direction ticks a preview draws into each pass.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`joined_by_travel`,
//! `with_direction_ticks`).
//!
//! | Rust                     | Upstream               |
//! |--------------------------|------------------------|
//! | [`joined_by_travel`]     | `joined_by_travel`     |
//! | [`with_direction_ticks`] | `with_direction_ticks` |
//!
//! Deviations: upstream's `[f64; 3]` points are [`Vec3`]s and its `[f64; 2]` offsets [`Vec2`]s.
//! The formulas, the 1e-9 "same spot" test over all three coordinates, the lift height and the
//! tick geometry are upstream's. Upstream's only caller (`drawing`, not ported) fed the spacing
//! from its own point budget, a positive finite value; here [`with_direction_ticks`] is public
//! API, so a positive finite spacing is required — a zero or negative one would never advance the
//! tick position and would spend the whole budget piling ticks at the start (the review's finding
//! 2).

use cad_values::{Vec2, Vec3};

use super::Pass;

/// Passes' points (each as drawn) joined into one line by the moves the machine makes between
/// them: straight up to `safe_z`, across at that height, and down to the next pass's start. A
/// pass starting where the last ended needs no move. Empty passes are skipped.
pub fn joined_by_travel(passes: &[Vec<Vec3>], safe_z: f64) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::new();
    for pass in passes.iter().filter(|p| !p.is_empty()) {
        if let (Some(&last), Some(&first)) = (out.last(), pass.first()) {
            let same = (last.x - first.x).abs() < 1e-9
                && (last.y - first.y).abs() < 1e-9
                && (last.z - first.z).abs() < 1e-9;
            if !same {
                let up = safe_z.max(last.z).max(first.z);
                out.push(Vec3::new(last.x, last.y, up));
                out.push(Vec3::new(first.x, first.y, up));
            }
        }
        out.extend_from_slice(pass);
    }
    out
}

/// A pass's points for a preview, with a small arrowhead ("tick") drawn into the line every
/// `spacing` mm of feed travel, pointing the way the tool moves. Each tick is a detour from the
/// path: tip, one wing, back to the tip, the other wing, back to the tip, so the pass still draws
/// as one line. Wings lie in the cut plane (XY), `size` mm long, at the tip's depth. Rapids and
/// plunges get none. At most `budget` ticks are added; it is lowered by the number used.
///
/// `spacing` must be positive and finite: a zero or negative one would never advance the tick
/// position, and the whole budget would be spent piling ticks at the start point (the review's
/// finding 2). Anything else gives the pass's own points, the budget untouched.
pub fn with_direction_ticks(pass: &Pass, spacing: f64, size: f64, budget: &mut usize) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::with_capacity(pass.moves.len());
    let Some(first) = pass.moves.first() else {
        return out;
    };
    out.push(first.to);
    if !(spacing > 0.0 && spacing.is_finite()) {
        for m in pass.moves.iter().skip(1) {
            out.push(m.to);
        }
        return out;
    }
    // The first tick sits half a spacing in, so short closed loops still get one.
    let mut next = spacing / 2.0;
    let mut travelled = 0.0;
    for (m, n) in pass.moves.iter().zip(pass.moves.iter().skip(1)) {
        let (a, b) = (m.to, n.to);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = (dx * dx + dy * dy).sqrt();
        if !n.rapid && len > 1e-6 {
            let (ux, uy) = (dx / len, dy / len);
            while *budget > 0 && travelled + len >= next {
                let t = (next - travelled) / len;
                let tip = Vec3::new(a.x + dx * t, a.y + dy * t, a.z + (b.z - a.z) * t);
                let back = Vec2::new(tip.x - ux * size, tip.y - uy * size);
                let side = Vec2::new(-uy * size * 0.5, ux * size * 0.5);
                out.push(tip);
                out.push(Vec3::new(back.x + side.x, back.y + side.y, tip.z));
                out.push(tip);
                out.push(Vec3::new(back.x - side.x, back.y - side.y, tip.z));
                out.push(tip);
                *budget -= 1;
                next += spacing;
            }
            travelled += len;
        }
        out.push(b);
    }
    out
}

#[cfg(test)]
mod tests {
    use cad_values::Vec3;

    use super::{joined_by_travel, with_direction_ticks, Pass};
    use crate::toolpath::Move;

    fn v3(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn passes_are_joined_by_the_moves_between_them() {
        // Ported from Carvepath's `passes_are_joined_by_the_moves_between_them`
        // (crates/engine/tests/ops.rs): the same passes at the same safe height give the same
        // line — up over the last point, across at the safe height, down to the next pass's
        // start; a pass starting where the last ended needs no move; an empty pass is skipped.
        let a = vec![v3(0.0, 0.0, -1.0), v3(10.0, 0.0, -1.0)];
        let b = vec![v3(10.0, 0.0, -2.0), v3(0.0, 0.0, -2.0)];
        let c = vec![v3(0.0, 0.0, -2.0), v3(0.0, 5.0, -2.0)];
        let far = vec![v3(50.0, 50.0, -1.0), v3(60.0, 50.0, -1.0)];
        let line = joined_by_travel(&[a, b, c, Vec::new(), far], 5.0);
        assert_eq!(
            line,
            vec![
                v3(0.0, 0.0, -1.0),
                v3(10.0, 0.0, -1.0),
                // Up to the safe height and down again, over the same spot.
                v3(10.0, 0.0, 5.0),
                v3(10.0, 0.0, 5.0),
                v3(10.0, 0.0, -2.0),
                v3(0.0, 0.0, -2.0),
                // Starts where the last ended: no move.
                v3(0.0, 0.0, -2.0),
                v3(0.0, 5.0, -2.0),
                // Up, across at the safe height, down.
                v3(0.0, 5.0, 5.0),
                v3(50.0, 50.0, 5.0),
                v3(50.0, 50.0, -1.0),
                v3(60.0, 50.0, -1.0),
            ]
        );
    }

    #[test]
    fn a_lone_pass_or_an_empty_list_needs_no_moves() {
        // One pass comes back as it is; no passes, no line. The lift height only matters between
        // passes: a pass deeper than the safe height is still lifted to it.
        let a = vec![v3(0.0, 0.0, -3.0), v3(1.0, 0.0, -3.0)];
        assert_eq!(joined_by_travel(std::slice::from_ref(&a), 5.0), a);
        assert!(joined_by_travel(&[], 5.0).is_empty());
        assert!(joined_by_travel(&[Vec::new()], 5.0).is_empty());
        // A pass ending deeper than the safe height lifts to the safe height, not to its own end.
        let b = vec![v3(5.0, 0.0, -3.0)];
        assert_eq!(
            joined_by_travel(&[a, b], 5.0),
            vec![
                v3(0.0, 0.0, -3.0),
                v3(1.0, 0.0, -3.0),
                v3(1.0, 0.0, 5.0),
                v3(5.0, 0.0, 5.0),
                v3(5.0, 0.0, -3.0),
            ]
        );
    }

    #[test]
    fn ticks_point_the_way_the_tool_moves() {
        // Ported from Carvepath's `ticks_point_the_way_the_tool_moves`
        // (crates/engine/tests/ops.rs): along +X, 100 mm at Z -1, ticks every 20 mm with the
        // wings behind the tip; reversed travel puts the wings on the other side; the budget caps
        // the ticks; rapids and plunges get none.
        let pass = Pass {
            moves: vec![
                Move {
                    to: v3(0.0, 0.0, -1.0),
                    rapid: false,
                },
                Move {
                    to: v3(100.0, 0.0, -1.0),
                    rapid: false,
                },
            ],
        };
        let mut budget = 100;
        let pts = with_direction_ticks(&pass, 20.0, 2.0, &mut budget);
        assert_eq!(budget, 95, "ticks at 10, 30, 50, 70, 90");
        assert_eq!(pts.first(), Some(&v3(0.0, 0.0, -1.0)));
        assert_eq!(pts.last(), Some(&v3(100.0, 0.0, -1.0)));
        // First tick: tip at x 10, wings at x 8, either side of the line.
        assert_eq!(pts[1], v3(10.0, 0.0, -1.0));
        assert_eq!(pts[2], v3(8.0, 1.0, -1.0));
        assert_eq!(pts[4], v3(8.0, -1.0, -1.0));
        // Reversed travel puts the wings on the other side of the tip.
        let back = Pass {
            moves: pass.moves.iter().rev().copied().collect(),
        };
        let mut budget = 1;
        let pts = with_direction_ticks(&back, 20.0, 2.0, &mut budget);
        assert_eq!(pts[1], v3(90.0, 0.0, -1.0));
        assert!(pts[2].x > 90.0);
        assert_eq!(budget, 0, "the budget caps the ticks");
        // Rapids and plunges get none.
        let plunge = Pass {
            moves: vec![
                Move {
                    to: v3(0.0, 0.0, 5.0),
                    rapid: true,
                },
                Move {
                    to: v3(0.0, 0.0, -1.0),
                    rapid: false,
                },
                Move {
                    to: v3(50.0, 0.0, 5.0),
                    rapid: true,
                },
            ],
        };
        let mut budget = 100;
        assert_eq!(
            with_direction_ticks(&plunge, 20.0, 2.0, &mut budget).len(),
            3
        );
    }

    #[test]
    fn a_bad_spacing_draws_no_ticks_and_spends_no_budget() {
        // The review's finding 2: with a zero or negative spacing the tick position never
        // advances, so the whole budget is spent piling ticks at the start point (a 100 mm pass
        // with a budget of 1000 gave 5 002 points and an empty budget). A positive finite spacing
        // is required; anything else gives the pass's own points, the budget untouched.
        let pass = Pass {
            moves: vec![
                Move {
                    to: v3(0.0, 0.0, -1.0),
                    rapid: false,
                },
                Move {
                    to: v3(100.0, 0.0, -1.0),
                    rapid: false,
                },
            ],
        };
        for spacing in [0.0, -5.0, f64::NAN, f64::INFINITY] {
            let mut budget = 1000;
            let pts = with_direction_ticks(&pass, spacing, 2.0, &mut budget);
            assert_eq!(
                pts,
                vec![v3(0.0, 0.0, -1.0), v3(100.0, 0.0, -1.0)],
                "spacing {spacing} draws the pass's own points"
            );
            assert_eq!(budget, 1000, "spacing {spacing} spends no budget");
        }
        // A good spacing still ticks, as the oracle above says.
        let mut budget = 1000;
        let pts = with_direction_ticks(&pass, 20.0, 2.0, &mut budget);
        assert_eq!(pts.len(), 27, "five ticks, as the oracle says");
        assert_eq!(budget, 995);
    }
}
