//! Closed 2D loops as filled areas: the signed area a loop encloses, whether a point is inside
//! it, and how far a point is from a region's boundary — the queries the toolpath operations
//! that cut them make.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/lib.rs` (`signed_area`, `point_in_loop`,
//! `Region`, `seg_dist`) and `crates/engine/src/ops.rs` (`distance_to_loops`).
//!
//! | Rust                  | Upstream                          |
//! |-----------------------|-----------------------------------|
//! | [`signed_area`]       | `signed_area`                     |
//! | [`Region`]            | `Region`                          |
//! | [`Region::contains`]  | `Region::contains`, `point_in_loop` |
//! | [`Region::loops`]     | `Region::loops`                   |
//! | [`Region::edge_distance`] | `Region::edge_distance`, `seg_dist` |
//! | [`distance_to_loops`] | `distance_to_loops`          |
//! | [`SketchProfile`]     | `Profile` (its curve ids are [`Seg2`]s here) |
//! | [`inked_regions`], [`inked_profiles`] | `sketch_regions`    |
//! | [`sketch_circles`]    | `sketch_circles`                  |
//!
//! Deviations: the loops are [`Ring`]s, so the signed area and the containment test are
//! `Ring`'s — equivalent shoelace sum and even-odd ray formulas to upstream's, from the one
//! implementation instead of a second copy (the ray test's crossing expression is arranged
//! differently from `point_in_loop`'s, so ties exactly on an edge can differ); upstream's
//! private `point_in_loop` has no counterpart here (`Ring::contains` is the same test);
//! `seg_dist` is crate-private, as upstream's was, feeding [`Region::edge_distance`] and the
//! pocket module's area checks. Upstream's `[f64; 2]` points are [`Vec2`]s, and
//! [`distance_to_loops`] takes its loops as [`Ring`]s, as the crate's other loop parameters do.
//! [`inked_regions`] takes the profiles' curves as [`Seg2`]s the feature crate has converted
//! (upstream's plugin carried them as JSON the engine flattened itself) and chains them with
//! [`chain_loop`]; upstream indexed the outer loops directly, here they are iterated, so an
//! out-of-range index is not a panic but a loop that simply is not there.

use cad_geom::aabb2::Aabb2;
use cad_geom::ring::Ring;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Seg2, Vec2};

use super::curve::{chain_loop, ChainError};

/// A closed loop's signed area: positive when its points run anticlockwise. The same
/// implementation as [`Ring::signed_area`]; an empty loop encloses nothing.
pub fn signed_area(loop_pts: &[Vec2]) -> f64 {
    Ring::new(loop_pts.to_vec()).signed_area()
}

/// A filled area: an outer loop and its holes, each a closed polyline in sketch-plane
/// millimetres whose first point is not repeated at the end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Region {
    /// The outer loop.
    pub outer: Ring<Vec2>,
    /// The holes, each a closed loop inside the outer one.
    pub holes: Vec<Ring<Vec2>>,
}

impl Region {
    /// Whether `p` is inside the outer loop and outside every hole (an even-odd ray test).
    pub fn contains(&self, p: Vec2) -> bool {
        self.outer.contains(p) && !self.holes.iter().any(|h| h.contains(p))
    }

    /// The outer loop, then the holes.
    pub fn loops(&self) -> impl Iterator<Item = &Ring<Vec2>> + Clone {
        std::iter::once(&self.outer).chain(self.holes.iter())
    }

    /// The distance from `p` to the nearest boundary segment. `INFINITY` for a region whose
    /// loops are all empty.
    pub fn edge_distance(&self, p: Vec2) -> f64 {
        let mut best = f64::INFINITY;
        for l in self.loops() {
            best = l
                .edges()
                .fold(best, |best, (a, b)| best.min(seg_dist(p, *a, *b)));
        }
        best
    }
}

/// The distance from `p` to the segment `a`..=`b`, clamped to the segment's ends (upstream's
/// `seg_dist`; crate-private here as upstream's was, shared with the pocket module's area
/// checks).
pub(crate) fn seg_dist(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 {
        0.0
    } else {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / l2).clamp(0.0, 1.0)
    };
    p.dist(Vec2::new(a.x + t * dx, a.y + t * dy))
}

/// The distance from `p` to the nearest segment of any of `loops` (upstream's
/// `distance_to_loops`, in `ops.rs`). `f64::MAX` for no loops at all, as upstream's fold gives.
pub fn distance_to_loops(p: Vec2, loops: &[Ring<Vec2>]) -> f64 {
    loops
        .iter()
        .flat_map(|l| l.iter().zip(l.iter().cycle().skip(1)))
        .map(|(a, b)| seg_dist(p, *a, *b))
        .fold(f64::MAX, f64::min)
}

/// The narrowest gap between the outlines of two different regions, when it is under `within`: a
/// cutter that wide going round one of them cuts into the other. `None` when every two stand at
/// least that far apart. Two outlines that cross count as the gap at their nearest corner.
pub fn narrowest_gap(regions: &[Region], within: f64) -> Option<f64> {
    let boxes: Vec<Aabb2> = regions
        .iter()
        .map(|r| {
            let mut b = Aabb2::EMPTY;
            r.outer.iter().for_each(|p| b.add(*p));
            b
        })
        .collect();
    let mut least = within;
    // The nearest points of two outlines include a corner of one of them.
    for (i, (a, box_a)) in regions.iter().zip(&boxes).enumerate() {
        for (j, (b, box_b)) in regions.iter().zip(&boxes).enumerate() {
            if i == j || !box_a.inflated(least).meets(box_b) {
                continue;
            }
            for p in a.loops().flat_map(|l| l.iter()) {
                if box_b.distance_to(*p) < least {
                    least = least.min(b.edge_distance(*p));
                }
            }
        }
    }
    (least < within).then_some(least)
}

/// One profile of a sketch: its outer loop's curves, then each hole's curves, each a chain
/// joined end to end. The feature crate hands over the sketch's curves as [`Seg2`]s; upstream's
/// plugin carried them as JSON (with an `index` and curve ids) that the engine looked up and
/// flattened itself.
#[derive(Clone, Debug, PartialEq)]
pub struct SketchProfile {
    /// The outer loop's curves, in order.
    pub outer: Vec<Seg2>,
    /// Each hole's curves, in order.
    pub holes: Vec<Vec<Seg2>>,
}

/// The inked regions of a sketch's profiles: each profile with its holes, leaving out profiles
/// nested an odd number of times (the counter of an "O"). Also returns how many were left out.
///
/// Upstream: `CAMCarve/carvepath` `crates/engine/src/lib.rs` (`sketch_regions`).
pub fn inked_regions(
    profiles: &[SketchProfile],
    step: f64,
) -> Result<(Vec<Region>, usize), ChainError> {
    let outers = outer_loops(profiles, step)?;
    let mut regions = Vec::new();
    let mut skipped = 0;
    for (i, (outer, prof)) in outers.iter().zip(profiles.iter()).enumerate() {
        if nested_odd(&outers, i, step) {
            skipped += 1;
            continue;
        }
        let holes = prof
            .holes
            .iter()
            .map(|h| chain_loop(h, step).map(Ring::new))
            .collect::<Result<Vec<_>, _>>()?;
        regions.push(Region {
            outer: outer.clone(),
            holes,
        });
    }
    Ok((regions, skipped))
}

/// Which of a sketch's profiles [`inked_regions`] keeps, by their place in `profiles`: for a
/// caller that joins the profiles' exact curves before they are flattened.
pub fn inked_profiles(profiles: &[SketchProfile], step: f64) -> Result<Vec<usize>, ChainError> {
    let outers = outer_loops(profiles, step)?;
    Ok((0..outers.len())
        .filter(|&i| !nested_odd(&outers, i, step))
        .collect())
}

fn outer_loops(profiles: &[SketchProfile], step: f64) -> Result<Vec<Ring<Vec2>>, ChainError> {
    profiles
        .iter()
        .map(|p| chain_loop(&p.outer, step).map(Ring::new))
        .collect()
}

/// Whether an odd number of the other outer loops contain loop `i`.
fn nested_odd(outers: &[Ring<Vec2>], i: usize, step: f64) -> bool {
    let Some(outer) = outers.get(i) else {
        return false;
    };
    let nesting = outers
        .iter()
        .enumerate()
        .filter(|&(j, oj)| {
            j != i && inside(outer, oj, step) && !oj.iter().all(|q| outer.contains(*q))
        })
        .count();
    nesting % 2 == 1
}

/// Whether `inner` lies in `outer`, two loops that do not cross. The probe is `inner`'s first
/// point, as upstream's was; a chained loop is never empty (`chain_loop` refuses open and empty
/// curves), and an empty one lies in nothing. Where the loops touch, that point can be on
/// `outer` itself, where the ray test answers either way (and an arc the two share is flattened
/// at different points, up to half a `step` apart), so within a step of `outer` the probe is the
/// point of `inner`, its edges' middles included, farthest from it. Loops side by side have one
/// clearly outside: two profiles of one sketch never share their whole outlines.
fn inside(inner: &Ring<Vec2>, outer: &Ring<Vec2>, step: f64) -> bool {
    let off = |p: Vec2| {
        outer
            .edges()
            .map(|(a, b)| seg_dist(p, *a, *b))
            .fold(f64::INFINITY, f64::min)
    };
    let Some(first) = inner.first().copied() else {
        return false;
    };
    if off(first) > step {
        return outer.contains(first);
    }
    let middles = inner
        .edges()
        .map(|(a, b)| Vec2::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0));
    inner
        .iter()
        .copied()
        .chain(middles)
        .map(|p| (off(p), p))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .is_some_and(|(_, p)| outer.contains(p))
}

/// The circles of a sketch, as (centre, radius) pairs: its full-turn arcs. Upstream's
/// `sketch_circles` scanned the sketch's curve list for non-construction circles; the seam here
/// is the flat [`Seg2`] list the feature crate (P2.1) hands over, construction curves already
/// left out. A full-turn arc — `sweep.abs() >= TAU`, the crate's own whole-circle convention
/// ([`crate::curve::flatten`] treats it as a whole circle) — is a circle, however it is turned;
/// a partial arc, a line or any other segment is not.
pub fn sketch_circles(segs: &[Seg2]) -> Vec<(Vec2, f64)> {
    segs.iter()
        .filter_map(|s| match s {
            Seg2::Arc {
                center,
                radius,
                sweep,
                ..
            } if sweep.abs() >= std::f64::consts::TAU => Some((*center, *radius)),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use cad_geom::ring::Ring;
    use cad_values::{Seg2, Vec2};

    use super::{
        inked_profiles, narrowest_gap, signed_area, sketch_circles, Region, SketchProfile,
    };

    fn ring(pts: &[[f64; 2]]) -> Ring<Vec2> {
        Ring::new(pts.iter().map(|&[x, y]| Vec2::new(x, y)).collect())
    }

    #[test]
    fn an_empty_region_contains_nothing() {
        // Ported from Carvepath's `an_empty_region_contains_nothing`.
        let empty = Region {
            outer: Ring::new(vec![]),
            holes: vec![],
        };
        assert!(!empty.contains(Vec2::new(0.0, 0.0)));
        assert_eq!(empty.edge_distance(Vec2::new(0.0, 0.0)), f64::INFINITY);
        assert_eq!(signed_area(&[]), 0.0);
    }

    /// Hand-checked: squares 4 mm apart side by side, one 3-4-5 away across the corner, and one
    /// standing 2 mm inside another's hole.
    #[test]
    fn the_narrowest_gap_is_between_two_regions_and_only_under_the_limit() {
        let square =
            |x: f64, y: f64, s: f64| ring(&[[x, y], [x + s, y], [x + s, y + s], [x, y + s]]);
        let part = |outer: Ring<Vec2>| Region {
            outer,
            holes: vec![],
        };
        let row = [part(square(0.0, 0.0, 10.0)), part(square(14.0, 0.0, 10.0))];
        assert_eq!(narrowest_gap(&row, 6.35), Some(4.0));
        assert_eq!(
            narrowest_gap(&row, 4.0),
            None,
            "a cutter as wide as the gap"
        );
        assert_eq!(narrowest_gap(&row[..1], 6.35), None);
        let across = [part(square(0.0, 0.0, 10.0)), part(square(13.0, 14.0, 5.0))];
        assert_eq!(narrowest_gap(&across, 6.35), Some(5.0));
        let ringed = Region {
            outer: square(0.0, 0.0, 40.0),
            holes: vec![square(10.0, 10.0, 20.0)],
        };
        let nested = [ringed, part(square(12.0, 12.0, 16.0))];
        assert_eq!(narrowest_gap(&nested, 6.35), Some(2.0));
    }

    #[test]
    fn signed_area_is_the_shoelace_sum_over_edges() {
        // Hand-checked: the triangle (0,0) (1,0) (0,1) runs anticlockwise and encloses 0.5;
        // the 2x2 square encloses 4.
        let tri = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 1.0),
        ];
        assert_eq!(signed_area(&tri), 0.5);
        let mut cw = tri;
        cw.reverse();
        assert_eq!(signed_area(&cw), -0.5);
        let sq = [
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(2.0, 2.0),
            Vec2::new(0.0, 2.0),
        ];
        assert_eq!(signed_area(&sq), 4.0);
    }

    #[test]
    fn contains_splits_a_square_by_an_even_odd_ray() {
        // Hand-checked against a ray from the point along +x across the 4x4 square.
        let sq = ring(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]]);
        let region = Region {
            outer: sq,
            holes: vec![],
        };
        assert!(region.contains(Vec2::new(2.0, 2.0)));
        assert!(region.contains(Vec2::new(0.5, 3.5)));
        assert!(!region.contains(Vec2::new(5.0, 5.0)));
        assert!(!region.contains(Vec2::new(-1.0, 2.0)));
        // A two-point "loop" cancels out and contains nothing, as upstream's ray test does.
        let sliver = Region {
            outer: ring(&[[0.0, 0.0], [4.0, 0.0]]),
            holes: vec![],
        };
        assert!(!sliver.contains(Vec2::new(2.0, 0.5)));
    }

    #[test]
    fn a_hole_excludes_what_is_inside_it() {
        // The 6x6 square with a 2x2 hole centred in it.
        let region = Region {
            outer: ring(&[[0.0, 0.0], [6.0, 0.0], [6.0, 6.0], [0.0, 6.0]]),
            holes: vec![ring(&[[2.0, 2.0], [4.0, 2.0], [4.0, 4.0], [2.0, 4.0]])],
        };
        assert!(region.contains(Vec2::new(1.0, 1.0)));
        assert!(region.contains(Vec2::new(5.0, 5.0)));
        assert!(!region.contains(Vec2::new(3.0, 3.0)));
        assert!(!region.contains(Vec2::new(7.0, 7.0)));
    }

    #[test]
    fn edge_distance_measures_to_the_nearest_segment() {
        // Hand-checked against the 4x4 square: the centre is 2 from every side, a point beyond
        // the right side is 2 from it, a point below the bottom is 1 from it, a corner point is
        // on the boundary.
        let region = Region {
            outer: ring(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]]),
            holes: vec![],
        };
        assert_eq!(region.edge_distance(Vec2::new(2.0, 2.0)), 2.0);
        assert_eq!(region.edge_distance(Vec2::new(6.0, 2.0)), 2.0);
        assert_eq!(region.edge_distance(Vec2::new(2.0, -1.0)), 1.0);
        assert_eq!(region.edge_distance(Vec2::new(4.0, 4.0)), 0.0);
        // With a hole, the nearest boundary may be the hole's: the centre of the 2x2 hole is
        // 1 from its walls, nearer than the outer square's 3.
        let with_hole = Region {
            outer: ring(&[[0.0, 0.0], [6.0, 0.0], [6.0, 6.0], [0.0, 6.0]]),
            holes: vec![ring(&[[2.0, 2.0], [4.0, 2.0], [4.0, 4.0], [2.0, 4.0]])],
        };
        assert_eq!(with_hole.edge_distance(Vec2::new(3.0, 3.0)), 1.0);
        assert_eq!(with_hole.edge_distance(Vec2::new(10.0, 3.0)), 4.0);
    }

    #[test]
    fn profiles_side_by_side_are_never_nested_in_each_other() {
        // A U, the block that fills its notch (every corner of it on the U's outline) and a
        // square against the U's side, each starting at every one of its corners and wound both
        // ways: the probe falls on a shared line in many of them. CAMCarve/routing#48.
        let polygon = |pts: &[[f64; 2]], from: usize, back: bool| {
            let mut p: Vec<Vec2> = pts.iter().map(|&[x, y]| Vec2::new(x, y)).collect();
            p.rotate_left(from % pts.len());
            if back {
                p.reverse();
            }
            let ends = p.iter().zip(p.iter().cycle().skip(1));
            SketchProfile {
                outer: ends.map(|(a, b)| Seg2::Line { a: *a, b: *b }).collect(),
                holes: vec![],
            }
        };
        let u = [
            [0.0, 0.0],
            [9.0, 0.0],
            [9.0, 6.0],
            [6.0, 6.0],
            [6.0, 3.0],
            [3.0, 3.0],
            [3.0, 6.0],
            [0.0, 6.0],
        ];
        let notch = [[3.0, 3.0], [6.0, 3.0], [6.0, 6.0], [3.0, 6.0]];
        let side = [[9.0, 0.0], [15.0, 0.0], [15.0, 6.0], [9.0, 6.0]];
        // Nested in the U for real, well inside it: left out, as an "O"'s counter is.
        let counter = [[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]];
        for from in 0..8 {
            for back in [false, true] {
                let all = [
                    polygon(&u, from, back),
                    polygon(&notch, from, back),
                    polygon(&side, from, back),
                    polygon(&counter, from, back),
                ];
                assert_eq!(
                    inked_profiles(&all, 0.15).unwrap(),
                    [0, 1, 2],
                    "{from} {back}"
                );
            }
        }
    }

    #[test]
    fn sketch_circles_takes_full_turn_arcs_and_nothing_else() {
        // The seam's own semantics (upstream scanned its sketch's curve list for circles): a
        // circle here is a full-turn arc in the flat segment list, however it is turned; a
        // partial arc and a line are not.
        let segs = [
            Seg2::Arc {
                center: Vec2::new(10.0, 10.0),
                radius: 2.5,
                start: 0.0,
                sweep: std::f64::consts::TAU,
            },
            Seg2::Arc {
                center: Vec2::new(30.0, 10.0),
                radius: 1.5,
                start: 0.0,
                sweep: -std::f64::consts::TAU,
            },
            Seg2::Arc {
                center: Vec2::new(20.0, 25.0),
                radius: 4.0,
                start: 0.0,
                sweep: std::f64::consts::TAU / 2.0,
            },
            Seg2::Line {
                a: Vec2::ZERO,
                b: Vec2::new(5.0, 0.0),
            },
        ];
        assert_eq!(
            sketch_circles(&segs),
            vec![(Vec2::new(10.0, 10.0), 2.5), (Vec2::new(30.0, 10.0), 1.5)]
        );
    }
}
