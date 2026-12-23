//! Offsetting a region's loops: the 2D offset every cut's path is built from, and the side of
//! the region a cut is on.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/clearing.rs` (`inset`, `pocket`, `pline`,
//! `flatten_pline`) and `crates/engine/src/ops.rs` (`Side`, `side_loops`).
//!
//! | Rust                 | Upstream                                          |
//! |----------------------|---------------------------------------------------|
//! | [`Side`]             | `Side`                                            |
//! | [`ToolSpec`]         | the tool quantities the operations read off `Tool` |
//! | [`inset`]            | `inset`                                           |
//! | [`concentric_loops`] | `clearing::pocket` (imported in `ops.rs` as `concentric_loops`) |
//! | [`side_loops`]       | `side_loops`                                      |
//!
//! The offset itself is `cavalier_contours` (routing#4): the version Carvepath and SolidCraft's
//! `crates/io` use, so the ported offsets cut what Carvepath cut and the oracle tests keep
//! upstream's numbers. Every call into it goes through [`inset`], behind whose signature the
//! offset can be replaced if SolidCraft's maintainers ever refuse the dependency.
//!
//! Deviations: upstream's `[f64; 2]` points are [`Vec2`]s and its loops are [`Ring`]s (`Ring`
//! derefs to the slice, so the slice-based functions take the loops directly; [`orient`] and
//! [`Piece`] take owned points where they reverse or reorder them). [`flatten_pline`] calls the
//! pinned transcendentals (`det`) instead of `f64`'s trigonometry, as the rest of the crate
//! does. An arc whose step is not positive or not finite, or whose length is not finite, is left
//! at its two ends, and one whose chord count would pass [`MAX_ARC_POINTS`] samples at the cap,
//! where upstream divided by the step and allocated without bound. [`inset`] is upstream's with
//! one addition: a non-finite `d` gives no loops, where upstream passed it to cavalier unchecked
//! (its spatial index panics on the debug assertions in a dev build, and returns nothing in a
//! release one). [`Side`] and [`side_loops`] are upstream's, [`concentric_loops`] with its
//! 10 000-loop cap. [`ToolSpec`] carries no tool kind and no cutting data beyond the five
//! quantities the operations read: the tool types are the feature crate's (P2.1), which computes
//! `stepover_width` from its own tool. Upstream's `Tool::validate` runs as [`ToolSpec::validate`]
//! for those five quantities; the tool-kind checks and the 0.05–0.95 step-over fraction stay
//! with the feature crate's tool.

use cad_geom::det;
use cad_geom::ring::Ring;
use cad_values::Vec2;
use cavalier_contours::polyline::{
    seg_arc_radius_and_center, PlineSource, PlineSourceMut, Polyline,
};
use cavalier_contours::shape_algorithms::{Shape, ShapeOffsetOptions};

use super::region::{distance_to_loops, signed_area, Region};

/// Which side of the region a cut is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    /// Cut outside the region (the region is the part).
    #[default]
    Outside,
    /// Cut inside the region (the region is a hole or opening).
    Inside,
    /// Tool centre on the outline.
    On,
}

/// The tool quantities the profile and pocket operations read. Upstream's `Tool` is the feature
/// crate's parameter type (P2.1), with cutting data per material and machine; the operations
/// read only these five, and the feature crate's tool computes them (`stepover_width` is a
/// fraction of the diameter for an end mill, of the ball tip for a tapered ball nose).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    /// Cutting diameter, mm.
    pub diameter: f64,
    /// Deepest cut per pass, mm.
    pub pass_depth: f64,
    /// Step-over, mm.
    pub stepover_width: f64,
    /// Feed, mm/min.
    pub feed: f64,
    /// Plunge feed, mm/min.
    pub plunge_feed: f64,
}

impl Default for ToolSpec {
    /// Upstream's `Tool::default()` (an end mill): the same five quantities at the same values.
    fn default() -> Self {
        ToolSpec {
            diameter: 3.175,
            pass_depth: 1.5,
            stepover_width: 0.4 * 3.175,
            feed: 1000.0,
            plunge_feed: 300.0,
        }
    }
}

impl ToolSpec {
    /// The tool's cutting radius, mm.
    pub fn radius(&self) -> f64 {
        self.diameter / 2.0
    }

    /// Upstream's `Tool::validate`, for the five quantities this spec carries, minus the
    /// tool-kind checks: upstream's `Tool` is every kind (laser, V-bit, bull-nose, tapered ball
    /// nose), and its 0.05–0.95 step-over fraction is a kind check the feature crate's tool
    /// makes (P2.1), whose step-over is a fraction of the diameter and, for a tapered ball nose,
    /// off its tip. This spec carries the step-over as a width, so the check is that the width
    /// is positive, finite and no more than the diameter. Every check also refuses an infinity:
    /// `> 0.0` alone lets one through, and an infinite quantity gave silent or untrue results
    /// (the re-review's probe: an infinite diameter or pass depth made `profile()` return `Ok`
    /// with no passes and `pocket()` say "the tool is too large"); upstream's messages read the
    /// same for an infinity. `what` names the operation, for the message's prefix, as upstream's
    /// does (`format!("{what}: {m}")`).
    // The checks below are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
    // would not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self, what: &'static str) -> Result<(), ToolError> {
        let bad = |check| ToolError { what, check };
        if !(self.diameter > 0.0 && self.diameter.is_finite()) {
            return Err(bad(ToolCheck::DiameterNotPositive));
        }
        if !(self.feed > 0.0
            && self.feed.is_finite()
            && self.plunge_feed > 0.0
            && self.plunge_feed.is_finite())
        {
            return Err(bad(ToolCheck::FeedsNotPositive));
        }
        if !(self.pass_depth > 0.0 && self.pass_depth.is_finite()) {
            return Err(bad(ToolCheck::PassDepthNotPositive));
        }
        if !(self.stepover_width > 0.0
            && self.stepover_width.is_finite()
            && self.stepover_width <= self.diameter)
        {
            return Err(bad(ToolCheck::StepoverNotWithinDiameter));
        }
        Ok(())
    }
}

/// Why a [`ToolSpec`] failed [`ToolSpec::validate`]: upstream's `Tool::validate` messages,
/// prefixed with the operation's name, as upstream's did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolError {
    /// The operation's name, the message's prefix.
    what: &'static str,
    /// Which check refused.
    check: ToolCheck,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolCheck {
    DiameterNotPositive,
    FeedsNotPositive,
    PassDepthNotPositive,
    StepoverNotWithinDiameter,
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let m = match self.check {
            ToolCheck::DiameterNotPositive => "tool diameter must be positive",
            ToolCheck::FeedsNotPositive => "feeds must be positive",
            ToolCheck::PassDepthNotPositive => "pass depth must be positive",
            ToolCheck::StepoverNotWithinDiameter => {
                "step-over width must be positive, finite and no more than the tool's diameter"
            }
        };
        write!(f, "{}: {m}", self.what)
    }
}

impl std::error::Error for ToolError {}

/// The most chord samples one offset arc takes: an arc too long for the step samples at the cap
/// rather than allocating without bound (as `curve.rs` caps its chord count). A 0.15 mm step
/// over 9.8 km.
const MAX_ARC_POINTS: usize = 1 << 16;

/// A loop as a closed polyline for the offset, running anticlockwise when `ccw` (the filled
/// area on its left; a hole runs clockwise).
fn pline(l: &[Vec2], ccw: bool) -> Polyline<f64> {
    let mut pts: Vec<Vec2> = l.to_vec();
    if (signed_area(&pts) > 0.0) != ccw {
        pts.reverse();
    }
    let mut p = Polyline::new_closed();
    for q in pts {
        p.add(q.x, q.y, 0.0);
    }
    // Repeated and collinear points make the offset's slice stitching trip over
    // zero-length pieces; drop them first.
    p.remove_redundant(1e-7).unwrap_or(p)
}

/// Flatten a closed polyline with arc segments (bulges) to points, sampling each arc's chords
/// every `step` mm.
fn flatten_pline<P: PlineSource<Num = f64>>(p: &P, step: f64) -> Vec<Vec2> {
    let n = p.vertex_count();
    let mut out = Vec::new();
    for i in 0..n {
        let a = p.at(i);
        let b = p.at((i + 1) % n);
        out.push(Vec2::new(a.x, a.y));
        if a.bulge.abs() > 1e-9 {
            // Arc from a to b; included angle = 4 atan(bulge), signed (+ = CCW).
            let theta = 4.0 * det::atan(a.bulge);
            let (r, c) = seg_arc_radius_and_center(a, b);
            let (cx, cy) = (c.x, c.y);
            let a0 = det::atan2(a.y - cy, a.x - cx);
            let arc = r * theta.abs();
            // A step that is not positive or not finite, or an arc length that is not finite,
            // leaves the arc at its two ends (upstream divided by the step and allocated
            // without bound); a usable one caps at MAX_ARC_POINTS chords.
            let segs = if step.is_finite() && step > 0.0 && arc.is_finite() {
                (arc / step).ceil().max(2.0).min(MAX_ARC_POINTS as f64) as usize
            } else {
                1
            };
            for k in 1..segs {
                let t = a0 + theta * k as f64 / segs as f64;
                out.push(Vec2::new(cx + r * det::cos(t), cy + r * det::sin(t)));
            }
        }
    }
    out
}

/// An open line offset by `d`, to its left (negative: to its right): the lines that are left of
/// it, flattened, each running the way the line does. A `d` of 0 is the line itself.
pub(crate) fn open_offset(line: &[Vec2], d: f64, step: f64) -> Vec<Vec<Vec2>> {
    if line.len() < 2 || !d.is_finite() {
        return Vec::new();
    }
    if d.abs() < 1e-12 {
        return vec![line.to_vec()];
    }
    let mut p = Polyline::new();
    for q in line {
        p.add(q.x, q.y, 0.0);
    }
    let p = p.remove_redundant(1e-7).unwrap_or(p);
    p.parallel_offset(d)
        .iter()
        .map(|o| {
            let mut pts = flatten_pline(o, step);
            // Flattened as a closed line, it runs on from its last point back to its first along
            // a straight side, which adds no point of its own.
            pts.dedup_by(|a, b| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
            pts
        })
        .filter(|l| l.len() >= 2)
        .collect()
}

/// A region as filled loops (outer + holes), offset inward by `d` (negative: outward). Returns
/// the offset loops (outer boundaries and holes alike), flattened: the shape's anticlockwise
/// loops first, then its clockwise ones, each at least three points. A non-finite `d` gives no
/// loops: upstream passed it to cavalier unchecked, whose spatial index panics on its debug
/// assertions in a dev build and returns nothing in a release one.
pub fn inset(outer: &[Vec2], holes: &[Ring<Vec2>], d: f64, step: f64) -> Vec<Ring<Vec2>> {
    if !d.is_finite() {
        return Vec::new();
    }
    let mut plines = vec![pline(outer, true)];
    plines.extend(holes.iter().map(|h| pline(h, false)));
    let shape = Shape::from_plines(plines);
    let off = if d.abs() < 1e-12 {
        shape
    } else {
        shape.parallel_offset(d, &ShapeOffsetOptions::default())
    };
    off.ccw_plines
        .iter()
        .chain(off.cw_plines.iter())
        .map(|ip| Ring::new(flatten_pline(&ip.polyline, step)))
        .filter(|l| l.len() >= 3)
        .collect()
}

/// Concentric pocketing loops for a flat end mill of radius `r`, starting at `start` inside the
/// region (the floor's edge) and stepping `stepover` inward until nothing is left. Innermost
/// loops come first (cut from the middle out).
///
/// With loops more than `r` apart the tool does not reach the middle of the last one, nor all of a
/// lobe or a corner the next loop is not in: a loop `r` further in goes round what would be left
/// standing (CAMCarve/routing#115). Loops further apart than the tool is wide are an open fill:
/// they are left as asked.
pub fn concentric_loops(
    outer: &[Vec2],
    holes: &[Ring<Vec2>],
    start: f64,
    r: f64,
    stepover: f64,
    step: f64,
) -> Vec<Ring<Vec2>> {
    let mut rings: Vec<Vec<Ring<Vec2>>> = Vec::new();
    let mut d = start + r;
    // Upstream's cap: a stepover too small to ever clear the region stops at 10 000 loops
    // rather than stepping for ever.
    for _ in 0..10_000 {
        let loops = inset(outer, holes, d, step);
        if loops.is_empty() {
            break;
        }
        let gap = if stepover > r + 1e-9 && stepover <= 2.0 * r + 1e-9 {
            let next = inset(outer, holes, d + stepover, step);
            let mut left = inset(outer, holes, d + r, step);
            left.retain(|l| l.iter().any(|&q| distance_to_loops(q, &next) > r + 1e-6));
            left
        } else {
            Vec::new()
        };
        rings.push(loops);
        rings.push(gap);
        d += stepover;
    }
    rings.into_iter().rev().flatten().collect()
}

/// Offset loops for a cut on `side` of the region at tool-centre distance `d`, each with whether
/// the material is inside it.
pub fn side_loops(region: &Region, side: Side, d: f64, step: f64) -> Vec<(Ring<Vec2>, bool)> {
    let signed = match side {
        Side::Outside | Side::On => -d,
        Side::Inside => d,
    };
    let loops: Vec<Ring<Vec2>> = if side == Side::On && d.abs() < 1e-12 {
        region.loops().cloned().collect()
    } else {
        inset(&region.outer, &region.holes, signed, step)
    };
    loops
        .into_iter()
        .map(|l| {
            // Loops of the offset shape run CCW around filled area, CW around
            // holes. Outside: the material is the region, inside the filled
            // area. Inside: the material is outside the region.
            let ccw = signed_area(&l) > 0.0;
            let material_inside = match side {
                Side::Outside | Side::On => ccw,
                Side::Inside => !ccw,
            };
            (l, material_inside)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use cad_geom::ring::Ring;
    use cad_values::Vec2;

    use super::{concentric_loops, inset, side_loops, Side};
    use crate::region::distance_to_loops;
    use crate::Region;

    fn v2(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }
    fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring<Vec2> {
        Ring::new(vec![v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)])
    }

    #[test]
    fn inset_offsets_a_square_inward_and_outward_by_the_distance() {
        // Hand-checked. Inward by 1 (an erosion): the 10x10 square becomes the 8x8 square at
        // (1, 1)..(9, 9), mitred corners — straight edges, so the sampled loop's area is exact
        // (signed area +64, anticlockwise — the filled area runs anticlockwise). Outward by
        // 1 (d = -1, a dilation): the boundary is the square swept by a 1 mm disc — the
        // Minkowski sum, exactly what a round tool cuts around a part's outside — so each
        // convex corner becomes a quarter arc of radius 1 centred on the corner, and the true
        // area is Steiner's A + P*d + pi*d^2 = 100 + 40 + pi. The arcs are sampled into chords
        // every ~0.15 mm, so the loop's area falls short of the true one by the chords' total
        // sag (~0.011 mm^2 here); 0.02 covers that. Every point of either lies 1 mm from the
        // square's own loops: the straight stretches run parallel at the offset distance, and
        // the corner arcs sit on their corners' radius.
        let s = square(0.0, 0.0, 10.0, 10.0);
        let loops = vec![s.clone()];
        let inner = inset(&s, &[], 1.0, 0.15);
        assert_eq!(inner.len(), 1, "one loop, anticlockwise first");
        assert!(
            (inner[0].signed_area() - 64.0).abs() < 1e-9,
            "{:?}",
            inner[0]
        );
        for l in &inner {
            for &q in l {
                let d = distance_to_loops(q, &loops);
                assert!((d - 1.0).abs() < 1e-9, "point {q:?} is {d} from the square");
            }
        }
        let outer = inset(&s, &[], -1.0, 0.15);
        assert_eq!(outer.len(), 1);
        assert!(
            (outer[0].signed_area() - (140.0 + std::f64::consts::PI)).abs() < 0.02,
            "{:?}",
            outer[0]
        );
        for l in &outer {
            for &q in l {
                let d = distance_to_loops(q, &loops);
                assert!((d - 1.0).abs() < 1e-9, "point {q:?} is {d} from the square");
            }
        }
    }

    #[test]
    fn inset_grows_the_holes_of_a_region_as_it_shrinks_its_outline() {
        // Hand-checked: the 40x20 plate with a 10x6 hole (15..25 by 7..13) offset inward by 1.
        // The outline is eroded: it becomes 38x18 with mitred corners — straight edges, so the
        // area is exact (+684, anticlockwise, first). The hole is dilated (it grows by 1 all
        // round): its boundary sweeps a 1 mm disc, so its corners become quarter arcs of radius
        // 1 and its true area is Steiner's 60 + 32*1 + pi = 92 + pi (clockwise, second — holes
        // run clockwise); sampled into chords the area falls short of that by the chords' total
        // sag (~0.011 mm^2), which 0.02 covers. Every point is 1 mm from the region's boundary:
        // the outline's points from the plate's edges, the hole's from the hole's own edges
        // (both more than 1 mm from the other's loops here).
        let plate = Region {
            outer: square(0.0, 0.0, 40.0, 20.0),
            holes: vec![Ring::new(vec![
                v2(15.0, 7.0),
                v2(25.0, 7.0),
                v2(25.0, 13.0),
                v2(15.0, 13.0),
            ])],
        };
        let boundary = vec![plate.outer.clone(), plate.holes[0].clone()];
        let loops = inset(&plate.outer, &plate.holes, 1.0, 0.15);
        assert_eq!(loops.len(), 2, "the outline and the grown hole");
        assert!(loops[0].signed_area() > 0.0 && (loops[0].signed_area() - 684.0).abs() < 1e-9);
        let grown = -(92.0 + std::f64::consts::PI);
        assert!(
            (loops[1].signed_area() - grown).abs() < 0.02,
            "the hole's area: {:?}",
            loops[1]
        );
        for l in &loops {
            for &q in l {
                let d = distance_to_loops(q, &boundary);
                assert!(
                    (d - 1.0).abs() < 1e-9,
                    "point {q:?} is {d} from the boundary"
                );
            }
        }
    }

    #[test]
    fn concentric_loops_step_in_from_the_middle_out() {
        // Hand-checked: the 40x40 square, tool radius 1 starting at the floor's edge (start 0),
        // stepping 5: loops at d = 1, 6, 11, 16 (38x38, 28x28, 18x18, 8x8 — areas 1444, 784,
        // 324, 64), then d = 21 is wider than the square and nothing is left. Innermost first:
        // 64, 324, 784, 1444.
        let s = square(0.0, 0.0, 40.0, 40.0);
        let loops = concentric_loops(&s, &[], 0.0, 1.0, 5.0, 0.15);
        let areas: Vec<f64> = loops.iter().map(Ring::signed_area).collect();
        assert_eq!(
            areas,
            vec![64.0, 324.0, 784.0, 1444.0],
            "innermost first, each 5 mm out: {areas:?}"
        );
        assert!(
            loops.iter().all(|l| l.signed_area() > 0.0),
            "all anticlockwise"
        );
    }

    /// CAMCarve/routing#115: whatever the stepover, the tool passes over every point it can get to.
    /// Measured on a grid over a square whose middle the last loop stopped 3 mm short of, a round
    /// pocket, and two rooms with a neck between, one of which runs out of loops first.
    #[test]
    fn the_loops_leave_nothing_standing_at_any_stepover() {
        let round = Ring::new(
            (0..90)
                .map(|k| cad_geom::det::sin_cos(f64::from(k) * 4f64.to_radians()))
                .map(|(s, c)| v2(20.0 + 14.3 * c, 20.0 + 14.3 * s))
                .collect(),
        );
        let rooms = Ring::new(vec![
            v2(0.0, 0.0),
            v2(16.0, 0.0),
            v2(16.0, 5.0),
            v2(20.0, 5.0),
            v2(20.0, 0.0),
            v2(45.0, 0.0),
            v2(45.0, 25.0),
            v2(20.0, 25.0),
            v2(20.0, 12.0),
            v2(16.0, 12.0),
            v2(16.0, 17.0),
            v2(0.0, 17.0),
        ]);
        let r = 3.0;
        for shape in [square(0.0, 0.0, 30.0, 30.0), round, rooms] {
            // Where the tool's middle can go: a point nearer than `r` to one is reached.
            let edge = inset(&shape, &[], r, 0.05);
            for part in [0.4, 0.5, 0.6, 0.75, 0.9, 1.0] {
                let loops = concentric_loops(&shape, &[], 0.0, r, part * 2.0 * r, 0.05);
                for (i, j) in (0..90).flat_map(|i| (0..60).map(move |j| (i, j))) {
                    let q = v2(f64::from(i) * 0.5 + 0.1, f64::from(j) * 0.5 + 0.1);
                    if edge.iter().any(|l| l.contains(q)) {
                        let d = distance_to_loops(q, &loops);
                        assert!(
                            d <= r + 0.02,
                            "{part}: {q:?} is {d:.2} mm from the nearest loop"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn side_loops_offsets_the_region_to_the_cut_side() {
        // Hand-checked: the 40x20 plate. Outside at d = 1.5: one loop 1.5 mm outside the plate
        // — the plate swept by a 1.5 mm disc, so its true area is Steiner's
        // 800 + 120*1.5 + pi*1.5^2 = 980 + 2.25*pi (anticlockwise — the material, the plate,
        // is inside it); sampled into chords the area falls short of that by the chords' total
        // sag (~0.011 mm^2), which 0.02 covers. On at d = 0: the region's own loops, unchanged.
        // Inside at d = 1.5: one loop 1.5 mm inside the plate, mitred — straight edges, so the
        // area is exact (37x17, +629; the offset shape's filled area still runs anticlockwise,
        // but the material is outside the region, so the flag says false).
        let plate = Region {
            outer: square(0.0, 0.0, 40.0, 20.0),
            holes: vec![],
        };
        let out = side_loops(&plate, Side::Outside, 1.5, 0.15);
        assert_eq!(out.len(), 1);
        let grown = 980.0 + 2.25 * std::f64::consts::PI;
        assert!(
            (out[0].0.signed_area() - grown).abs() < 0.02,
            "{:?}",
            out[0].0
        );
        assert!(out[0].1, "the material is inside an outside cut's loop");
        let edge = vec![plate.outer.clone()];
        for &q in &out[0].0 {
            let d = distance_to_loops(q, &edge);
            assert!((d - 1.5).abs() < 1e-9, "point {q:?} is {d} from the plate");
        }
        let on = side_loops(&plate, Side::On, 0.0, 0.15);
        assert_eq!(on.len(), 1);
        assert_eq!(on[0].0, plate.outer, "on the line: the region's own loop");
        assert!(on[0].1);
        let inside = side_loops(&plate, Side::Inside, 1.5, 0.15);
        assert_eq!(inside.len(), 1);
        assert!((inside[0].0.signed_area() - 629.0).abs() < 1e-9);
        assert!(!inside[0].1, "the material is outside an inside cut's loop");
    }

    #[test]
    fn side_loops_keeps_a_region_with_a_hole_as_two_loops() {
        // Hand-checked: the plate with a hole, outside at d = 1.5: the grown outline first
        // (anticlockwise, the material inside it) and the grown hole second (clockwise, the
        // material not inside it).
        let plate = Region {
            outer: square(0.0, 0.0, 40.0, 20.0),
            holes: vec![Ring::new(vec![
                v2(15.0, 7.0),
                v2(25.0, 7.0),
                v2(25.0, 13.0),
                v2(15.0, 13.0),
            ])],
        };
        let loops = side_loops(&plate, Side::Outside, 1.5, 0.15);
        assert_eq!(loops.len(), 2);
        assert!(
            loops[0].0.signed_area() > 0.0 && loops[0].1,
            "the outline, material inside"
        );
        assert!(
            loops[1].0.signed_area() < 0.0 && !loops[1].1,
            "the hole, material outside"
        );
    }

    #[test]
    fn a_non_finite_distance_gives_no_loops() {
        // Upstream passed `d` to cavalier unchecked: its spatial index panicked on the debug
        // assertions in a dev build and returned nothing in a release one. `inset` refuses a
        // non-finite distance itself; the operations refuse the non-finite allowances and the
        // steps that are not positive and finite, which feed it.
        let s = square(0.0, 0.0, 10.0, 10.0);
        for d in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(inset(&s, &[], d, 0.15).is_empty(), "d = {d}");
        }
        assert!(
            !inset(&s, &[], 1.0, 0.15).is_empty(),
            "a finite distance still offsets"
        );
    }
}
