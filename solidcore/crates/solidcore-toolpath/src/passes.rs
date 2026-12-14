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
//! | [`ticks_along`]          | — (new: the overlay's screen-space ticks need the stations and directions apart) |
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

/// One direction tick's station on a path: where the tick sits, and the way the path runs there
/// as a unit vector.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tick {
    /// Where the tick sits, in the polyline's units.
    pub at: Vec3,
    /// The way the path runs at the tick, a unit vector in the polyline's units.
    pub direction: Vec3,
}

/// The points and directions at a fixed `spacing` along `path`: where direction ticks go and
/// which way each points. No upstream counterpart — the overlay's screen-space ticks (Routing
/// plan §8.2) need the stations and directions apart, where [`with_direction_ticks`] draws the
/// arrowhead into the line itself; the walk is the same one, half a spacing in and then every
/// `spacing` of travelled length, each station taking the direction of the segment it falls on
/// (a station exactly at a joint takes the segment ending there). Segments no longer than 1e-6
/// carry no tick and do not advance. `spacing` must be positive and finite, as
/// [`with_direction_ticks`] requires it; anything else gives no stations.
pub fn ticks_along(path: &[Vec3], spacing: f64) -> Vec<Tick> {
    let mut out = Vec::new();
    if !(spacing > 0.0 && spacing.is_finite()) || path.len() < 2 {
        return out;
    }
    let mut next = spacing / 2.0;
    let mut travelled = 0.0;
    for w in path.windows(2) {
        // `windows(2)` always yields two points; the pattern keeps the walk free of indexing.
        let [a, b] = w else { continue };
        let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
        let len = (dx * dx + dy * dy + dz * dz).sqrt();
        if len <= 1e-6 {
            continue;
        }
        let inv = 1.0 / len;
        while travelled + len >= next {
            let t = (next - travelled) * inv;
            out.push(Tick {
                at: Vec3::new(a.x + dx * t, a.y + dy * t, a.z + dz * t),
                direction: Vec3::new(dx * inv, dy * inv, dz * inv),
            });
            next += spacing;
        }
        travelled += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use cad_values::Vec3;

    use super::{joined_by_travel, ticks_along, with_direction_ticks, Pass};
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

    #[test]
    fn ticks_sit_every_spacing_along_a_polyline() {
        // The same walk as `with_direction_ticks`' oracle: along +X, 100 mm at Z -1, stations
        // every 20 mm sit at 10, 30, 50, 70, 90 — half a spacing in first — each pointing the
        // way the line runs. Reversed travel reverses every direction.
        let line: Vec<Vec3> = (0..=100).map(|x| v3(f64::from(x), 0.0, -1.0)).collect();
        let ticks = ticks_along(&line, 20.0);
        assert_eq!(
            ticks.iter().map(|t| t.at.x).collect::<Vec<_>>(),
            vec![10.0, 30.0, 50.0, 70.0, 90.0]
        );
        for t in &ticks {
            assert_eq!(t.direction, v3(1.0, 0.0, 0.0));
            assert_eq!(t.at.z, -1.0);
        }
        let back: Vec<Vec3> = line.iter().rev().copied().collect();
        let ticks = ticks_along(&back, 20.0);
        assert_eq!(
            ticks.iter().map(|t| t.at.x).collect::<Vec<_>>(),
            vec![90.0, 70.0, 50.0, 30.0, 10.0]
        );
        for t in &ticks {
            assert_eq!(t.direction, v3(-1.0, 0.0, 0.0));
        }
    }

    #[test]
    fn a_bend_keeps_the_direction_of_the_segment_ending_there() {
        // An L: along +X for 30, then +Y for 40, stations every 20. The station at 30 sits
        // exactly on the joint and takes the segment ending there; 50 and 70 run up the second
        // leg, the last at its end.
        let l = vec![v3(0.0, 0.0, 0.0), v3(30.0, 0.0, 0.0), v3(30.0, 40.0, 0.0)];
        let ticks = ticks_along(&l, 20.0);
        assert_eq!(
            ticks.iter().map(|t| (t.at.x, t.at.y)).collect::<Vec<_>>(),
            vec![(10.0, 0.0), (30.0, 0.0), (30.0, 20.0), (30.0, 40.0)]
        );
        assert_eq!(ticks[0].direction, v3(1.0, 0.0, 0.0));
        assert_eq!(
            ticks[1].direction,
            v3(1.0, 0.0, 0.0),
            "the joint's station takes the segment ending there"
        );
        assert_eq!(ticks[2].direction, v3(0.0, 1.0, 0.0));
        assert_eq!(ticks[3].direction, v3(0.0, 1.0, 0.0));
    }

    #[test]
    fn degenerate_points_and_a_bad_spacing_carry_no_ticks() {
        // Duplicated points carry no tick and do not advance the walk: a 48 mm run after them
        // ticks at 12 and 36 (quarter positions, exact in binary floating point), and stops
        // (60 is past its end).
        let jittery = vec![
            v3(0.0, 0.0, 0.0),
            v3(0.0, 0.0, 0.0),
            v3(48.0, 0.0, 0.0),
            v3(48.0, 0.0, 0.0),
        ];
        assert_eq!(
            ticks_along(&jittery, 24.0)
                .iter()
                .map(|t| t.at.x)
                .collect::<Vec<_>>(),
            vec![12.0, 36.0]
        );
        // A path shorter than half a spacing, or holding fewer than two points, gets none.
        assert!(ticks_along(&[v3(0.0, 0.0, 0.0), v3(9.0, 0.0, 0.0)], 20.0).is_empty());
        assert!(ticks_along(&[v3(0.0, 0.0, 0.0)], 20.0).is_empty());
        assert!(ticks_along(&[], 20.0).is_empty());
        // A closed loop gets its half-spacing-in station and every spacing after it: an 80 mm
        // round at a 50 spacing ticks at 25 (up the first side) and 75 (down the last).
        let round = vec![
            v3(0.0, 0.0, 0.0),
            v3(20.0, 0.0, 0.0),
            v3(20.0, 20.0, 0.0),
            v3(0.0, 20.0, 0.0),
            v3(0.0, 0.0, 0.0),
        ];
        let ticks = ticks_along(&round, 50.0);
        assert_eq!(
            ticks.iter().map(|t| (t.at.x, t.at.y)).collect::<Vec<_>>(),
            vec![(20.0, 5.0), (0.0, 5.0)]
        );
        assert_eq!(ticks[0].direction, v3(0.0, 1.0, 0.0));
        assert_eq!(ticks[1].direction, v3(0.0, -1.0, 0.0));
        // A spacing that is not positive and finite gives nothing, as with_direction_ticks says.
        let line: Vec<Vec3> = (0..=100).map(|x| v3(f64::from(x), 0.0, -1.0)).collect();
        for spacing in [0.0, -5.0, f64::NAN, f64::INFINITY] {
            assert!(
                ticks_along(&line, spacing).is_empty(),
                "spacing {spacing} gives no stations"
            );
        }
    }
}
