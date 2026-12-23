//! V-carving: the depth a [`VCarveSpec`]'s bit cuts at every point of a region's medial axis,
//! with flat-area clearing where the depth cap stops the bit from reaching the edges.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/lib.rs` (`Params`, `Toolpath`, `Stats`,
//! `validate`, `vcarve_regions`, `order_passes`) — the V-carve maths, minus the sketch input the
//! plugin's JSON carried.
//!
//! | Rust             | Upstream              |
//! |------------------|-----------------------|
//! | [`VCarveSpec`]   | `Params`              |
//! | [`VCarveError`]  | the validate `Error`  |
//! | [`VCarveResult`] | `Toolpath`            |
//! | [`VCarveStats`]  | `Stats`               |
//! | [`vcarve_regions`] | `vcarve_regions`    |
//!
//! Deviations: upstream's `[f64; 2]`/`[f64; 3]` points are [`Vec2`]s/`Vec3`s and its loops are
//! [`Ring`]s. Upstream's v-carve `Toolpath` is not this crate's [`Toolpath`](crate::Toolpath)
//! (one CAM operation: passes and warnings), so the result is [`VCarveResult`]. Upstream's
//! `vcarve(sketch, params)`
//! wrapper validated, chained the sketch's profiles and set `stats.skipped_counters`; the crate
//! has no sketch type, so the caller composes [`inked_regions`](super::region::inked_regions)
//! with [`vcarve_regions`] and sets the count itself. Upstream's `Params` also carried the
//! machine's quantities (safe Z, feeds, rpm), which the G-code stage (P2.3) and the feature
//! crate's (P2.1) own parameters carry; this spec carries the geometry.
//!
//! [`ramp_angle_deg`] is validated here, as upstream's `validate` checks it, but [`vcarve_regions`]
//! never reads it: the ramp it sets is the G-code stage's ([`ramp_loop`], already public).
//!
//! The checks are upstream's negated comparisons: `!(x > 0.0)` refuses NaN too (`x <= 0.0`
//! would not), and each also refuses an infinity, where upstream let one through to the offset,
//! which panicked on a debug assertion and gave nothing in a release one (as in
//! [`ToolSpec::validate`](super::offset::ToolSpec::validate)). Upstream's messages read the same
//! for an infinity.

use cad_geom::det;
use cad_geom::ring::Ring;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};

use super::curve::simplify;
use super::medial::{chains, medial_axis, prune, TriangulationError};
use super::offset::{concentric_loops, inset, ToolSpec};
use super::order::{region_order, CutOrder, Stop};
use super::pocket::{pocket_tools, PocketError, PocketSpec};
use super::profile::StartAt;
use super::region::{seg_dist, Region};
use super::Toolpath;

/// The V-carve operation's parameters: upstream's `Params` without the machine's quantities
/// (safe Z, feeds, rpm — the feature crate's operation parameters carry those, P2.1). The
/// defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct VCarveSpec {
    /// Included angle of the V-bit, degrees (60, 90, …).
    pub bit_angle_deg: f64,
    /// Deepest the bit may go, mm (positive). Wider areas are left flat-capped.
    pub max_depth: f64,
    /// How far below the surface the carve starts, mm: an inlay's plug seats that deep in its
    /// pocket. The floor's clearing goes down through it in its own layers, so its first is no
    /// deeper than the others (CAMCarve/routing#115); the V-bit's passes and the depths they
    /// report are from the carve's own top. 0: from the surface.
    pub start_depth: f64,
    /// Boundary sampling step, mm. Smaller = more accurate, slower.
    pub step: f64,
    /// Leaf branches shorter than this are pruned as sampling noise, mm.
    pub spur_len: f64,
    /// Polyline simplification tolerance, mm.
    pub simplify_tol: f64,
    /// Flat end mill diameter for clearing the floor where `max_depth` caps the V-bit, mm.
    /// 0 = no clearing (the V-bit alone, flat-capped).
    pub flat_tool_diameter: f64,
    /// Clearing step-over as a fraction of the flat tool's diameter.
    pub stepover: f64,
    /// Clearing depth per layer, mm. 0 = the full depth in one layer.
    pub stepdown: f64,
    /// Highest ridge the V-bit may leave on a floor the end mill can't reach (narrower than
    /// the end mill), mm. Sets the spacing of extra V-bit floor passes. 0 = no extra passes.
    pub floor_ridge: f64,
    /// End mill entry: ramp down along each clearing loop at this angle, degrees from
    /// horizontal. 0 = plunge straight down. Read by the G-code stage's [`ramp_loop`], and
    /// validated here as upstream's `validate` does.
    pub ramp_angle_deg: f64,
    /// The order the shapes are carved in. [`CutOrder::Optimized`]: every pass the nearest one
    /// left, over all the shapes (upstream's way); the others carve each shape to its end first.
    pub order: CutOrder,
    /// Where the carving starts: where the machine does with [`StartAt::Outline`] or
    /// [`StartAt::Nearest`], a place on the shapes' box, or the places picked.
    pub start: StartAt,
    /// [`StartAt::Picked`]'s places.
    pub start_points: Vec<Vec2>,
    /// The floor cleared as a pocket, with one tool or several, in place of the flat tool's
    /// loops: its depth and allowance are the carve's. `flat_tool_diameter` is then the smallest
    /// of its tools'.
    pub clearing: Option<Clearing>,
    /// Carry the centre line on into each outside corner, rising to the top at its point, so the
    /// corners come out sharp rather than rounded where the sampled centre line stops short of
    /// them (CAMCarve/routing#74; off: upstream's carve).
    pub sharpen_corners: bool,
}

/// The least the outline turns at a corner for [`VCarveSpec::sharpen_corners`] to sharpen it,
/// degrees: a gentler turn is a curve's sampling, already smooth.
pub const CORNER_TURN_DEG: f64 = 15.0;

/// How far from an outside corner the centre line's nearest end may be for corner sharpening to
/// carry it on to the corner, in boundary steps, past the pruned spur length.
const SHARPEN_REACH_STEPS: f64 = 12.0;

/// How a V-carve's floor is cleared as a pocket.
#[derive(Debug, Clone, PartialEq)]
pub struct Clearing {
    /// The pocket's settings, its first tool with them.
    pub pocket: PocketSpec,
    /// The tools after it.
    pub more: Vec<ToolSpec>,
}

impl Default for VCarveSpec {
    /// Upstream's `Params::default()`.
    fn default() -> Self {
        VCarveSpec {
            bit_angle_deg: 60.0,
            max_depth: 3.0,
            start_depth: 0.0,
            step: 0.15,
            spur_len: 0.45,
            simplify_tol: 0.005,
            flat_tool_diameter: 0.0,
            stepover: 0.4,
            stepdown: 0.0,
            floor_ridge: 0.1,
            ramp_angle_deg: 3.0,
            order: CutOrder::Optimized,
            start: StartAt::Outline,
            start_points: Vec::new(),
            clearing: None,
            sharpen_corners: false,
        }
    }
}

// The checks below are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
// would not), as in solidcore-kernel's sheet.rs.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
impl VCarveSpec {
    /// Upstream's `validate`: the parameter limits, in upstream's order and with upstream's
    /// messages.
    pub fn validate(&self) -> Result<(), VCarveError> {
        if !(1.0..179.0).contains(&self.bit_angle_deg) {
            return Err(VCarveError::BitAngleOutOfRange);
        }
        if !(self.max_depth > 0.0
            && self.max_depth.is_finite()
            && self.start_depth >= 0.0
            && self.start_depth.is_finite()
            && self.step > 0.0
            && self.step.is_finite())
        {
            return Err(VCarveError::MaxDepthOrStepNotPositive);
        }
        if !(self.flat_tool_diameter >= 0.0
            && self.flat_tool_diameter.is_finite()
            && self.stepdown >= 0.0
            && self.stepdown.is_finite())
        {
            return Err(VCarveError::FlatToolOrStepdownNegative);
        }
        if !(0.0..=45.0).contains(&self.ramp_angle_deg) {
            return Err(VCarveError::RampAngleOutOfRange);
        }
        if self.flat_tool_diameter > 0.0 && !(0.05..=0.95).contains(&self.stepover) {
            return Err(VCarveError::StepoverOutOfRange);
        }
        // The crate's own: upstream never checked `simplify_tol`. A non-finite tolerance leaves
        // `simplify` keeping only each pass's two endpoints, so a curved centre line becomes one
        // straight cut across whatever lies between its ends (the review's probe: a half annulus,
        // radii 8 to 10, whose centre line cut across the letter's counter, up to 1.72 mm deep).
        // A negative one keeps every point (`worst > tol` is always true, so even the points a
        // zero tolerance drops stay), the opposite of a collapse, and meaningless as a request
        // to simplify, so it is refused too. Zero and a large finite tolerance are what they
        // say, so both stay allowed.
        if !(self.simplify_tol >= 0.0 && self.simplify_tol.is_finite()) {
            return Err(VCarveError::SimplifyTolInvalid);
        }
        Ok(())
    }

    /// How many extra V-bit floor passes [`vcarve_regions`] makes at most per floor: offsets
    /// `2 · floor_ridge · tan(half angle)` apart across the flat tool's radius, the floor it
    /// can't reach (offset k while k · spacing < radius, so at most radius / spacing). 0 without a flat tool or a ridge; saturates at `usize::MAX`, so a caller can
    /// bound the work before computing.
    pub fn floor_passes(&self) -> usize {
        if !(self.floor_ridge > 0.0 && self.flat_tool_diameter > 0.0) {
            return 0;
        }
        let spacing = 2.0 * self.floor_ridge * det::tan(self.bit_angle_deg.to_radians() / 2.0);
        let passes = (self.flat_tool_diameter / 2.0 / spacing).floor();
        if passes.is_finite() && passes >= 0.0 && passes < usize::MAX as f64 {
            passes as usize
        } else {
            usize::MAX
        }
    }
}

/// Why [`vcarve_regions`] refused its parameters: upstream's `validate` messages, verbatim,
/// plus the refusals the crate adds — the triangulation's own, and `simplify_tol`'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VCarveError {
    /// The bit angle is not between 1 and 179 degrees.
    BitAngleOutOfRange,
    /// `max_depth` or `step` is not positive.
    MaxDepthOrStepNotPositive,
    /// `flat_tool_diameter` or `stepdown` is negative.
    FlatToolOrStepdownNegative,
    /// The ramp angle is not between 0 (plunge) and 45 degrees.
    RampAngleOutOfRange,
    /// The step-over is not between 0.05 and 0.95 of the flat tool's diameter.
    StepoverOutOfRange,
    /// `simplify_tol` is negative or not finite (the crate's own: upstream never checked it).
    SimplifyTolInvalid,
    /// A region's boundary refused the triangulation.
    Triangulation(TriangulationError),
    /// The clearing refused.
    Clearing(PocketError),
}

impl std::fmt::Display for VCarveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let m = match self {
            VCarveError::BitAngleOutOfRange => "bit angle must be between 1 and 179 degrees",
            VCarveError::MaxDepthOrStepNotPositive => "max_depth and step must be positive",
            VCarveError::FlatToolOrStepdownNegative => {
                "flat_tool_diameter and stepdown must not be negative"
            }
            VCarveError::RampAngleOutOfRange => {
                "ramp_angle_deg must be between 0 (plunge) and 45 degrees"
            }
            VCarveError::StepoverOutOfRange => {
                "stepover must be between 0.05 and 0.95 of the flat tool's diameter"
            }
            VCarveError::SimplifyTolInvalid => "simplify_tol must be non-negative and finite",
            VCarveError::Triangulation(e) => return write!(f, "{e}"),
            VCarveError::Clearing(e) => return write!(f, "clearing: {e}"),
        };
        f.write_str(m)
    }
}

impl std::error::Error for VCarveError {}

/// What a V-carve cut, for the feature crate to post and the preview to draw: the V-bit's
/// passes (ordered to shorten the rapids between them), the flat end mill's clearing loops (cut
/// before the V-bit), the region boundaries the passes trace, and the stats.
#[derive(Debug, Clone, PartialEq)]
pub struct VCarveResult {
    /// The V-bit's passes, in cutting order, each as its points once each (z ≤ 0).
    pub passes: Vec<Vec<Vec3>>,
    /// The flat end mill's passes (closed loops, one per layer), cut before the V-bit.
    pub clearing: Vec<Vec<Vec3>>,
    /// With [`VCarveSpec::clearing`]: each of its tools' cuts, in running order, in place of
    /// `clearing`.
    pub cleared: Vec<Toolpath>,
    /// The boundary loops actually carved, for previews.
    pub loops: Vec<Ring<Vec2>>,
    /// The counts and lengths below.
    pub stats: VCarveStats,
}

/// The V-carve's counts and lengths.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VCarveStats {
    /// Regions carved.
    pub regions: usize,
    /// Profiles nested an odd number of times (the counter of an "O"), left uncut. The caller
    /// sets this from [`inked_regions`](super::region::inked_regions)'s count, as upstream's
    /// `vcarve` did.
    pub skipped_counters: usize,
    /// V-bit passes.
    pub passes: usize,
    /// Points across all V-bit passes.
    pub points: usize,
    /// Total V-bit cutting length, mm.
    pub cut_length_mm: f64,
    /// Deepest point cut, mm below the top.
    pub deepest_mm: f64,
    /// Outside corners the centre line was carried on into ([`VCarveSpec::sharpen_corners`]).
    pub corners_sharpened: usize,
    /// Medial-axis points whose depth was capped at `max_depth`.
    pub clamped_points: usize,
    /// Clearing passes.
    pub clearing_passes: usize,
    /// Total clearing cutting length, mm.
    pub clearing_length_mm: f64,
}

/// The length of one pass: the sum of its segments, as the G-code stage draws them.
fn path_length(pts: &[Vec3]) -> f64 {
    pts.windows(2)
        .map(|w| match w {
            [a, b] => Vec2::new(a.x, a.y).dist(Vec2::new(b.x, b.y)),
            _ => 0.0,
        })
        .sum()
}

/// V-carve the given regions: each one's medial axis pruned of sampling spurs, its centreline
/// cut at the depth the bit's cone gives (capped at `max_depth`), and — when a flat end mill is
/// set — its floor pocketed by the end mill and traced at the capped depth by the V-bit, with
/// extra V-bit passes over the floor the end mill can't reach.
pub fn vcarve_regions(regions: &[Region], p: &VCarveSpec) -> Result<VCarveResult, VCarveError> {
    p.validate()?;
    let tan_half = det::tan(p.bit_angle_deg.to_radians() / 2.0);
    let mut stats = VCarveStats::default();
    let mut passes = Vec::new();
    let mut clearing_passes: Vec<Vec<Vec3>> = Vec::new();
    let mut carved = Vec::new();

    // With every pass put in order at the end, which shape is carved first makes no difference.
    let whole = p.order == CutOrder::Optimized;
    let order: Vec<usize> = if whole {
        (0..regions.len()).collect()
    } else {
        region_order(regions, p.order)
    };
    let mut at = carve_from(regions, p, Vec2::ZERO);
    let mut done: Vec<Vec<Vec3>> = Vec::new();

    for region in order.iter().filter_map(|&i| regions.get(i)) {
        let mut axis = medial_axis(region).map_err(VCarveError::Triangulation)?;
        prune(&mut axis, p.spur_len);

        // Flat-area clearing: the floor is the region inset by w (where the capped V-bit meets
        // the walls); the end mill pockets it.
        let w = p.max_depth * tan_half;
        let r = p.flat_tool_diameter / 2.0;
        let mut pocketed = false;
        if r > 0.0 {
            let floor = inset(&region.outer, &region.holes, w, p.step);
            if !floor.is_empty() {
                let mill_loops = concentric_loops(
                    &region.outer,
                    &region.holes,
                    w,
                    r,
                    p.stepover * p.flat_tool_diameter,
                    p.step,
                );
                pocketed = !mill_loops.is_empty();
                let deepest = p.max_depth + p.start_depth;
                let layers = if p.stepdown > 0.0 {
                    (deepest / p.stepdown).ceil().max(1.0) as usize
                } else {
                    1
                };
                let layers = if p.clearing.is_some() { 0 } else { layers };
                for k in 1..=layers {
                    let z = -deepest * k as f64 / layers as f64;
                    for l in &mill_loops {
                        let mut pass: Vec<Vec3> =
                            l.iter().map(|q| Vec3::new(q.x, q.y, z)).collect();
                        // The loop closes on its first point, as upstream's pass did.
                        if let Some(&first) = pass.first() {
                            pass.push(first);
                        }
                        clearing_passes.push(simplify(&pass, p.simplify_tol));
                    }
                }
                // The V-bit traces the floor's edge at full depth: it cuts the walls to the
                // outline and the floor's corners the end mill can't reach.
                for l in &floor {
                    let mut pass: Vec<Vec3> = l
                        .iter()
                        .map(|q| Vec3::new(q.x, q.y, -p.max_depth))
                        .collect();
                    if let Some(&first) = pass.first() {
                        pass.push(first);
                    }
                    passes.push(simplify(&pass, p.simplify_tol));
                }
                // Floor the end mill can't reach lies within r of the floor's edge. Cover it
                // with V-bit offsets spaced so the ridges between tip passes stay under
                // floor_ridge; skip what the end mill cleared.
                if p.floor_ridge > 0.0 {
                    let spacing = 2.0 * p.floor_ridge * tan_half;
                    let segs: Vec<(Vec2, Vec2)> = mill_loops
                        .iter()
                        .flat_map(|l| l.edges().map(|(a, b)| (*a, *b)))
                        .collect();
                    let cleared =
                        |q: Vec2| segs.iter().any(|(a, b)| seg_dist(q, *a, *b) <= r - 1e-3);
                    let mut k = 1;
                    while f64::from(k) * spacing < r {
                        let band = inset(
                            &region.outer,
                            &region.holes,
                            w + f64::from(k) * spacing,
                            p.step,
                        );
                        if band.is_empty() {
                            break;
                        }
                        for l in &band {
                            let mut ring: Vec<Vec2> = l.to_vec();
                            if let Some(&first) = l.first() {
                                ring.push(first);
                            }
                            let mut run: Vec<Vec3> = Vec::new();
                            for q in ring {
                                if cleared(q) {
                                    if run.len() >= 2 {
                                        passes.push(simplify(&run, p.simplify_tol));
                                    }
                                    run.clear();
                                } else {
                                    run.push(Vec3::new(q.x, q.y, -p.max_depth));
                                }
                            }
                            if run.len() >= 2 {
                                passes.push(simplify(&run, p.simplify_tol));
                            }
                        }
                        k += 1;
                    }
                }
            }
        }
        // Centreline points inside the pocketed area are redundant: trim them.
        let trimmed =
            |n: usize| pocketed && axis.radius.get(n).copied().unwrap_or_default() >= w + r - 1e-9;
        let mut axis_passes: Vec<Vec<Vec3>> = Vec::new();
        for ch in chains(&axis) {
            let mut run: Vec<Vec3> = Vec::new();
            let mut flush = |run: &mut Vec<Vec3>| {
                let pts = simplify(run, p.simplify_tol);
                if pts.len() >= 2 {
                    axis_passes.push(pts);
                }
                run.clear();
            };
            for &n in &ch {
                if trimmed(n) {
                    flush(&mut run);
                    continue;
                }
                let mut z = axis.radius.get(n).copied().unwrap_or_default() / tan_half;
                if z > p.max_depth {
                    // Held by a hair, nothing is left standing.
                    if z > p.max_depth + 1e-6 {
                        stats.clamped_points += 1;
                    }
                    z = p.max_depth;
                }
                stats.deepest_mm = stats.deepest_mm.max(z);
                let pos = axis.pos.get(n).copied().unwrap_or_default();
                run.push(Vec3::new(pos.x, pos.y, -z));
            }
            flush(&mut run);
        }
        if p.sharpen_corners {
            stats.corners_sharpened += sharpen_corners(region, &mut axis_passes, p, tan_half);
        }
        passes.extend(axis_passes);
        if pocketed {
            stats.deepest_mm = stats.deepest_mm.max(p.max_depth);
        }
        carved.extend(region.loops().cloned());
        stats.regions += 1;
        if !whole {
            let from = carve_from(std::slice::from_ref(region), p, at);
            let shape = order_passes(std::mem::take(&mut passes), from);
            if let Some(q) = shape.last().and_then(|pts| pts.last()) {
                at = Vec2::new(q.x, q.y);
            }
            done.extend(shape);
        }
    }
    let passes = if whole {
        order_passes(passes, at)
    } else {
        done
    };
    let cleared = match &p.clearing {
        None => Vec::new(),
        Some(c) => {
            let spec = PocketSpec {
                depth: p.max_depth + p.start_depth,
                allowance: p.max_depth * tan_half,
                order: p.order,
                ..c.pocket.clone()
            };
            match pocket_tools(regions, &c.more, &spec) {
                Ok(all) => all,
                // Every floor is narrower than the tools: the V-bit cuts it all.
                Err(PocketError::ToolTooLarge) => Vec::new(),
                Err(e) => return Err(VCarveError::Clearing(e)),
            }
        }
    };
    stats.passes = passes.len();
    stats.points = passes.iter().map(Vec::len).sum();
    stats.cut_length_mm = passes.iter().map(|p| path_length(p)).sum();
    stats.clearing_passes =
        clearing_passes.len() + cleared.iter().map(|t| t.passes.len()).sum::<usize>();
    stats.clearing_length_mm = clearing_passes.iter().map(|p| path_length(p)).sum::<f64>()
        + cleared.iter().map(Toolpath::cut_length).sum::<f64>();
    Ok(VCarveResult {
        passes,
        clearing: clearing_passes,
        cleared,
        loops: carved,
        stats,
    })
}

/// Carries the centre line on into each outside corner of `region` (#74): the end of an axis
/// pass nearest the corner goes straight on to the corner's point, each point as deep as the
/// V-bit may go there without crossing the outline (its distance to it over the half angle's
/// tangent, at most the carve's depth), so the last is on the top at the point. A corner whose
/// nearest free end is already on it, or past the reach, or whose way to it leaves the region, is
/// left as it is; each end is carried to one corner at most. Returns how many were sharpened.
fn sharpen_corners(
    region: &Region,
    axis_passes: &mut [Vec<Vec3>],
    p: &VCarveSpec,
    tan_half: f64,
) -> usize {
    let reach = SHARPEN_REACH_STEPS * p.step + p.spur_len;
    let min_cos = det::cos(CORNER_TURN_DEG.to_radians());
    let unit = |v: Vec2| {
        let l = det::hypot(v.x, v.y);
        (l > 1e-12).then(|| Vec2::new(v.x / l, v.y / l))
    };
    let flat = |q: Vec3, v: Vec2| det::hypot(q.x - v.x, q.y - v.y);
    // The pass ends already carried on: (pass, its last end or its first).
    let mut used: Vec<(usize, bool)> = Vec::new();
    let mut sharpened = 0;
    for l in region.loops() {
        let pts: Vec<Vec2> = l.iter().copied().collect();
        let n = pts.len();
        for (k, &v) in pts.iter().enumerate() {
            let (Some(&a), Some(&b)) = (pts.get((k + n - 1) % n), pts.get((k + 1) % n)) else {
                continue;
            };
            let (Some(ua), Some(ub)) = (unit(a - v), unit(b - v)) else {
                continue;
            };
            // The outline turns at v by the angle between (v - a) and (b - v).
            if -(ua.x * ub.x + ua.y * ub.y) >= min_cos {
                continue;
            }
            // An outside corner: the region lies between its two edges, along the bisector.
            let Some(bis) = unit(ua + ub) else { continue };
            if !region.contains(v + bis * 1e-4) {
                continue;
            }
            let mut nearest: Option<(usize, bool, Vec3)> = None;
            for (i, pass) in axis_passes.iter().enumerate() {
                for (at_end, e) in [(false, pass.first()), (true, pass.last())] {
                    let Some(&e) = e else { continue };
                    if used.contains(&(i, at_end)) {
                        continue;
                    }
                    if nearest.is_none_or(|(_, _, best)| flat(e, v) < flat(best, v)) {
                        nearest = Some((i, at_end, e));
                    }
                }
            }
            let Some((i, at_end, e)) = nearest else {
                continue;
            };
            let gap = flat(e, v);
            if !(1e-3..=reach).contains(&gap) {
                continue;
            }
            let from = Vec2::new(e.x, e.y);
            let steps = ((gap / (p.step / 2.0)).ceil() as usize).max(1);
            let mut way: Vec<Vec3> = Vec::new();
            let mut inside = true;
            for s in 1..=steps {
                let q = from + (v - from) * (s as f64 / steps as f64);
                let last = s == steps;
                inside &= last || region.contains(q);
                let d = if last { 0.0 } else { region.edge_distance(q) };
                way.push(Vec3::new(q.x, q.y, -(d / tan_half).min(p.max_depth)));
            }
            let Some(pass) = axis_passes.get_mut(i) else {
                continue;
            };
            if !inside {
                continue;
            }
            if at_end {
                pass.extend(way);
            } else {
                way.reverse();
                way.extend(pass.iter().copied());
                *pass = way;
            }
            used.push((i, at_end));
            sharpened += 1;
        }
    }
    sharpened
}

/// Where the carving of `regions` starts, the tool coming from `at`.
fn carve_from(regions: &[Region], p: &VCarveSpec, at: Vec2) -> Vec2 {
    let bounds = Stop::around(regions.iter().flat_map(|r| r.outer.iter()));
    match (p.start, bounds) {
        (StartAt::Outline | StartAt::Nearest, _) | (_, None) => at,
        // The place picked nearest these shapes.
        (StartAt::Picked, Some(_)) => p
            .start_points
            .iter()
            .min_by(|a, b| {
                let d = |q: &Vec2| {
                    regions
                        .iter()
                        .map(|r| r.edge_distance(*q))
                        .fold(f64::MAX, f64::min)
                };
                d(a).total_cmp(&d(b))
            })
            .copied()
            .unwrap_or(at),
        (place, Some(b)) => place.on_box(b.lo, b.hi).unwrap_or(at),
    }
}

/// Greedy ordering of passes to shorten rapid moves; passes may be reversed.
/// The tool comes from `at`.
fn order_passes(mut passes: Vec<Vec<Vec3>>, mut at: Vec2) -> Vec<Vec<Vec3>> {
    passes.retain(|p| !p.is_empty());
    let mut out = Vec::with_capacity(passes.len());
    while !passes.is_empty() {
        let (mut best, mut best_d, mut rev) = (0, f64::INFINITY, false);
        for (i, p) in passes.iter().enumerate() {
            let (Some(s), Some(e)) = (p.first().copied(), p.last().copied()) else {
                continue;
            };
            let ds = at.dist(Vec2::new(s.x, s.y));
            let de = at.dist(Vec2::new(e.x, e.y));
            if ds < best_d {
                (best, best_d, rev) = (i, ds, false);
            }
            if de < best_d {
                (best, best_d, rev) = (i, de, true);
            }
        }
        let mut p = passes.swap_remove(best);
        if rev {
            p.reverse();
        }
        if let Some(&e) = p.last() {
            at = Vec2::new(e.x, e.y);
        }
        out.push(p);
    }
    out
}

#[cfg(test)]
mod tests {
    use cad_geom::det;
    use cad_values::{Seg2, Vec2, Vec3};

    use super::{vcarve_regions, Clearing, VCarveError, VCarveResult, VCarveSpec};
    use crate::ob::{ob_profiles, ob_regions};
    use crate::region::{inked_regions, seg_dist, Region, SketchProfile};

    fn v2(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// Upstream's `rect_sketch`: a 20 x 4 mm rectangle, chained through the same
    /// `inked_regions` a sketch goes through (its medial axis is known exactly).
    fn rect_regions() -> Vec<Region> {
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line {
            a: v2(a[0], a[1]),
            b: v2(b[0], b[1]),
        };
        let prof = SketchProfile {
            outer: vec![
                line([0.0, 0.0], [20.0, 0.0]),
                line([20.0, 0.0], [20.0, 4.0]),
                line([20.0, 4.0], [0.0, 4.0]),
                line([0.0, 4.0], [0.0, 0.0]),
            ],
            holes: vec![],
        };
        inked_regions(&[prof], 0.15).unwrap().0
    }

    /// The distance from `p` to the nearest segment of any pass (upstream's `near_pass`).
    fn near_pass(p: Vec2, passes: &[Vec<Vec3>]) -> f64 {
        passes
            .iter()
            .flat_map(|ps| ps.windows(2))
            .map(|w| seg_dist(p, v2(w[0].x, w[0].y), v2(w[1].x, w[1].y)))
            .fold(f64::MAX, f64::min)
    }

    #[test]
    fn rectangle_centreline_depth_is_exact() {
        // Ported from Carvepath's `rectangle_centreline_depth_is_exact`.
        // 90° bit: depth = distance to edge. Centre line y = 2 sits 2 mm from the long edges.
        let p = VCarveSpec {
            bit_angle_deg: 90.0,
            max_depth: 10.0,
            ..VCarveSpec::default()
        };
        let tp = vcarve_regions(&rect_regions(), &p).unwrap();
        let deepest = tp.stats.deepest_mm;
        assert!((deepest - 2.0).abs() < 0.02, "deepest {deepest}");
        // The centre line runs along y = 2 at depth 2 from x = 2 to x = 18
        // (simplification leaves it as one straight segment).
        let centre = tp
            .passes
            .iter()
            .flat_map(|p| p.windows(2))
            .find(|w| (w[0].x - w[1].x).abs() > 10.0)
            .expect("a long centre segment");
        for q in centre {
            assert!((q.y - 2.0).abs() < 0.02, "off centre: {q:?}");
            assert!((q.z + 2.0).abs() < 0.02, "wrong depth: {q:?}");
        }
        let (xa, xb) = (centre[0].x.min(centre[1].x), centre[0].x.max(centre[1].x));
        assert!(
            (xa - 2.0).abs() < 0.05 && (xb - 18.0).abs() < 0.05,
            "centre spans {xa}..{xb}"
        );
        // The four corner branches reach (nearly) to the corners, at ~zero depth.
        for c in [[0.0, 0.0], [20.0, 0.0], [20.0, 4.0], [0.0, 4.0]] {
            let near = tp
                .passes
                .iter()
                .flatten()
                .map(|q| {
                    (
                        (det::powi(q.x - c[0], 2) + det::powi(q.y - c[1], 2)).sqrt(),
                        q.z,
                    )
                })
                .fold((f64::MAX, 0.0), |a, b| if b.0 < a.0 { b } else { a });
            assert!(near.0 < 0.3, "corner {c:?} not reached: {near:?}");
            assert!(near.1 > -0.3);
        }
    }

    #[test]
    fn ob_lettering_carves_two_regions_and_skips_counters() {
        // Ported from Carvepath's `ob_lettering_carves_two_regions_and_skips_counters`.
        // Upstream's `vcarve` set `skipped_counters` itself; here the caller counts from
        // `inked_regions`, so the test checks the count there.
        let (regions, skipped) = inked_regions(&ob_profiles(), 0.15).unwrap();
        let tp = vcarve_regions(&regions, &VCarveSpec::default()).unwrap();
        assert_eq!(tp.stats.regions, 2, "O and b");
        assert_eq!(skipped, 2, "the holes of O and b");
        assert!(tp.stats.passes > 0);
    }

    #[test]
    fn ob_groove_never_cuts_past_the_letter_edges() {
        // Ported from Carvepath's `ob_groove_never_cuts_past_the_letter_edges`.
        // For every toolpath point the cone footprint (depth * tan(θ/2)) must not
        // exceed the distance to the nearest edge, i.e. the cut stays in the letter.
        let p = VCarveSpec::default();
        let tp = vcarve_regions(&ob_regions(), &p).unwrap();
        let tan_half = det::tan(p.bit_angle_deg.to_radians() / 2.0);
        let segs: Vec<(Vec2, Vec2)> = tp
            .loops
            .iter()
            .flat_map(|l| l.edges().map(|(a, b)| (*a, *b)))
            .collect();
        let mut worst = 0.0f64;
        for pass in &tp.passes {
            for q in pass {
                let edge = segs
                    .iter()
                    .map(|(a, b)| seg_dist(v2(q.x, q.y), *a, *b))
                    .fold(f64::MAX, f64::min);
                let footprint = -q.z * tan_half;
                worst = worst.max(footprint - edge);
            }
        }
        // Allow simplification tolerance plus sampling error.
        assert!(worst < 0.03, "groove overshoots an edge by {worst:.4} mm");
    }

    #[test]
    fn ob_depth_matches_stroke_width() {
        // Ported from Carvepath's `ob_depth_matches_stroke_width`.
        // The O's side stroke is 21.22 - 18.45 = 2.77 mm wide, so a 60° bit at its
        // centre goes (2.77/2)/tan(30°) = 2.40 mm deep. The deepest spot overall is
        // where the b's stem meets its bowl (about 3.1 mm across: ~2.7 mm deep).
        let tp = vcarve_regions(&ob_regions(), &VCarveSpec::default()).unwrap();
        let d = tp.stats.deepest_mm;
        assert!(d > 2.4 && d < 3.0, "deepest {d}");
        let at_o_side = tp
            .passes
            .iter()
            .flatten()
            .filter(|q| q.x > 19.0 && q.x < 21.0 && (q.y - 10.09).abs() < 0.3)
            .map(|q| -q.z)
            .fold(0.0, f64::max);
        assert!(
            (at_o_side - 2.40).abs() < 0.05,
            "depth at the O's right side {at_o_side}"
        );
    }

    #[test]
    fn max_depth_clamps() {
        // Ported from Carvepath's `max_depth_clamps`.
        let p = VCarveSpec {
            max_depth: 1.0,
            ..VCarveSpec::default()
        };
        let tp = vcarve_regions(&ob_regions(), &p).unwrap();
        assert!(tp.stats.deepest_mm <= 1.0 + 1e-9);
        assert!(tp.stats.clamped_points > 0);
    }

    // ------------------------------------------------------------ clearing ----

    #[test]
    fn no_flat_tool_means_no_clearing() {
        // Ported from Carvepath's `no_flat_tool_means_no_clearing`.
        let p = VCarveSpec {
            max_depth: 1.0,
            ..VCarveSpec::default()
        };
        let tp = vcarve_regions(&ob_regions(), &p).unwrap();
        assert!(tp.clearing.is_empty());
        assert_eq!(tp.stats.clearing_passes, 0);
    }

    #[test]
    fn rectangle_floor_is_pocketed_and_walls_traced() {
        // Ported from Carvepath's `rectangle_floor_is_pocketed_and_walls_traced`.
        // 20 x 4 rectangle, 90° bit capped at 1 mm: the floor is x 1..19, y 1..3.
        // A 1 mm end mill (r 0.5) pockets it: first loop inset 1.5 (y 1.5..2.5),
        // then 1.9 (y 1.9..2.1), then nothing.
        let p = VCarveSpec {
            bit_angle_deg: 90.0,
            max_depth: 1.0,
            flat_tool_diameter: 1.0,
            stepover: 0.4,
            ..VCarveSpec::default()
        };
        let tp = vcarve_regions(&rect_regions(), &p).unwrap();
        assert_eq!(tp.stats.clearing_passes, 2, "{:?}", tp.stats);
        for pass in &tp.clearing {
            for q in pass {
                assert!((q.z + 1.0).abs() < 1e-9, "clearing at depth 1");
                assert!(
                    q.x >= 1.5 - 1e-6
                        && q.x <= 18.5 + 1e-6
                        && q.y >= 1.5 - 1e-6
                        && q.y <= 2.5 + 1e-6,
                    "end mill too close to a wall: {q:?}"
                );
            }
        }
        // The V-bit traces the floor's edge (the rectangle x 1..19, y 1..3) at depth 1.
        let edge_pts: Vec<_> = tp
            .passes
            .iter()
            .flatten()
            .filter(|q| (q.z + 1.0).abs() < 1e-6)
            .collect();
        assert!(
            edge_pts
                .iter()
                .any(|q| (q.x - 1.0).abs() < 1e-3 && (q.y - 1.0).abs() < 1e-3),
            "floor corner traced"
        );
        assert!(
            edge_pts
                .iter()
                .any(|q| (q.x - 19.0).abs() < 1e-3 && (q.y - 3.0).abs() < 1e-3),
            "floor corner traced"
        );
        // No V-bit centreline left in the middle of the pocketed floor.
        assert!(
            !tp.passes
                .iter()
                .flatten()
                .any(|q| q.x > 3.0 && q.x < 17.0 && (q.y - 2.0).abs() < 0.3),
            "centreline should be trimmed"
        );
        // Every floor point is cleared by the end mill, except small cusps in the
        // floor's corners (within r·√2 of a corner) that the V-bit's edge pass touches.
        let r = 0.5;
        let corners = [[1.0, 1.0], [19.0, 1.0], [19.0, 3.0], [1.0, 3.0]];
        let mut x = 1.0;
        while x <= 19.0 {
            let mut y = 1.0;
            while y <= 3.0 {
                let covered = near_pass(v2(x, y), &tp.clearing) <= r + 1e-6;
                let cusp = corners.iter().any(|c| {
                    (det::powi(x - c[0], 2) + det::powi(y - c[1], 2)).sqrt()
                        <= r * 2f64.sqrt() + 1e-6
                });
                assert!(covered || cusp, "floor point ({x:.2}, {y:.2}) left uncut");
                y += 0.1;
            }
            x += 0.1;
        }
    }

    #[test]
    fn ob_clearing_stays_off_the_walls() {
        // Ported from Carvepath's `ob_clearing_stays_off_the_walls`.
        // 60° bit capped at 1 mm: walls meet the floor w = tan(30°) = 0.577 mm in from
        // the outline; a 1 mm end mill's centre must stay at least w + r from it.
        let p = VCarveSpec {
            max_depth: 1.0,
            flat_tool_diameter: 1.0,
            ..VCarveSpec::default()
        };
        let tp = vcarve_regions(&ob_regions(), &p).unwrap();
        assert!(
            tp.stats.clearing_passes > 0,
            "the O and b strokes are wide enough to pocket"
        );
        let w = det::tan(30f64.to_radians());
        let segs: Vec<(Vec2, Vec2)> = tp
            .loops
            .iter()
            .flat_map(|l| l.edges().map(|(a, b)| (*a, *b)))
            .collect();
        let mut closest = f64::MAX;
        for q in tp.clearing.iter().flatten() {
            let d = segs
                .iter()
                .map(|(a, b)| seg_dist(v2(q.x, q.y), *a, *b))
                .fold(f64::MAX, f64::min);
            closest = closest.min(d);
        }
        assert!(
            closest >= w + 0.5 - 0.01,
            "end mill centre {closest:.4} mm from an edge (needs ≥ {:.4})",
            w + 0.5
        );
        // The V-bit still never cuts past an edge.
        let tan_half = w;
        for q in tp.passes.iter().flatten() {
            let d = segs
                .iter()
                .map(|(a, b)| seg_dist(v2(q.x, q.y), *a, *b))
                .fold(f64::MAX, f64::min);
            assert!(-q.z * tan_half <= d + 0.03, "V-bit overshoots at {q:?}");
        }
    }

    #[test]
    fn stepdown_makes_layers() {
        // Ported from Carvepath's `stepdown_makes_layers`.
        let p = VCarveSpec {
            max_depth: 1.0,
            flat_tool_diameter: 1.0,
            stepdown: 0.4,
            ..VCarveSpec::default()
        };
        let tp = vcarve_regions(&ob_regions(), &p).unwrap();
        let mut depths: Vec<i64> = tp
            .clearing
            .iter()
            .map(|ps| (ps[0].z * 1000.0).round() as i64)
            .collect();
        depths.sort_unstable();
        depths.dedup();
        assert_eq!(depths, vec![-1000, -667, -333], "three layers of 1/3 mm");
    }

    #[test]
    fn narrow_floor_gets_vbit_floor_passes_with_low_ridges() {
        // Ported from Carvepath's
        // `narrow_floor_gets_vbit_floor_passes_with_low_ridges`.
        // 20 x 4 rectangle, 90° bit capped at 1 mm: floor y 1..3 (2 mm wide).
        // A 3 mm end mill (r 1.5) can't fit (needs inset 2.5 > half-width 2), so
        // the V-bit covers the floor. With floor_ridge 0.1 the passes are ≤ 0.2 mm
        // apart: every floor point is within 0.1 mm of a tip pass at depth 1,
        // so ridges stay ≤ 0.1 mm (tan 45° = 1).
        let p = VCarveSpec {
            bit_angle_deg: 90.0,
            max_depth: 1.0,
            flat_tool_diameter: 3.0,
            floor_ridge: 0.1,
            ..VCarveSpec::default()
        };
        let tp = vcarve_regions(&rect_regions(), &p).unwrap();
        assert!(tp.clearing.is_empty(), "end mill does not fit");
        let floor_passes: Vec<Vec<Vec3>> = tp
            .passes
            .iter()
            .map(|ps| {
                ps.iter()
                    .copied()
                    .filter(|q| (q.z + 1.0).abs() < 1e-6)
                    .collect::<Vec<_>>()
            })
            .filter(|ps: &Vec<Vec3>| ps.len() >= 2)
            .collect();
        let mut worst = 0.0f64;
        let mut x = 1.2; // keep clear of the floor's corners (diagonal branches)
        while x <= 18.8 {
            let mut y = 1.0;
            while y <= 3.0 {
                worst = worst.max(near_pass(v2(x, y), &floor_passes));
                y += 0.05;
            }
            x += 0.1;
        }
        assert!(
            worst <= 0.1 + 0.02,
            "floor point {worst:.3} mm from the nearest tip pass"
        );
    }

    #[test]
    fn floor_passes_skip_what_the_end_mill_cleared() {
        // Ported from Carvepath's `floor_passes_skip_what_the_end_mill_cleared`.
        // With a 1 mm end mill that fits, the extra V-bit floor passes add nothing
        // inside the pocketed area of the rectangle.
        let p = VCarveSpec {
            bit_angle_deg: 90.0,
            max_depth: 1.0,
            flat_tool_diameter: 1.0,
            ..VCarveSpec::default()
        };
        let tp = vcarve_regions(&rect_regions(), &p).unwrap();
        for q in tp.passes.iter().flatten() {
            let inner = q.x > 1.6 && q.x < 18.4 && q.y > 1.6 && q.y < 2.4;
            assert!(!inner, "V-bit pass inside the pocketed floor at {q:?}");
        }
    }

    #[test]
    fn vcarve_spec_refuses_bad_parameters_with_upstreams_messages() {
        // Not ported from upstream: Carvepath had no tests for its `validate`. Pins
        // the typed refusals and their messages, and the NaN and infinity refusals
        // the negated comparisons add (upstream let an infinity through to the
        // offset, which panicked in a debug build and gave nothing in a release
        // one; a NaN fails every comparison and sailed through).
        let bad = |p: VCarveSpec, want: &str| {
            let e = p.validate().expect_err("refused");
            assert_eq!(e.to_string(), want);
        };
        bad(
            VCarveSpec {
                bit_angle_deg: 0.5,
                ..VCarveSpec::default()
            },
            "bit angle must be between 1 and 179 degrees",
        );
        bad(
            VCarveSpec {
                bit_angle_deg: 180.0,
                ..VCarveSpec::default()
            },
            "bit angle must be between 1 and 179 degrees",
        );
        bad(
            VCarveSpec {
                bit_angle_deg: f64::NAN,
                ..VCarveSpec::default()
            },
            "bit angle must be between 1 and 179 degrees",
        );
        bad(
            VCarveSpec {
                max_depth: 0.0,
                ..VCarveSpec::default()
            },
            "max_depth and step must be positive",
        );
        bad(
            VCarveSpec {
                max_depth: f64::NAN,
                ..VCarveSpec::default()
            },
            "max_depth and step must be positive",
        );
        bad(
            VCarveSpec {
                max_depth: f64::INFINITY,
                ..VCarveSpec::default()
            },
            "max_depth and step must be positive",
        );
        bad(
            VCarveSpec {
                step: 0.0,
                ..VCarveSpec::default()
            },
            "max_depth and step must be positive",
        );
        bad(
            VCarveSpec {
                flat_tool_diameter: -1.0,
                ..VCarveSpec::default()
            },
            "flat_tool_diameter and stepdown must not be negative",
        );
        bad(
            VCarveSpec {
                stepdown: -0.1,
                ..VCarveSpec::default()
            },
            "flat_tool_diameter and stepdown must not be negative",
        );
        bad(
            VCarveSpec {
                ramp_angle_deg: -1.0,
                ..VCarveSpec::default()
            },
            "ramp_angle_deg must be between 0 (plunge) and 45 degrees",
        );
        bad(
            VCarveSpec {
                ramp_angle_deg: 45.5,
                ..VCarveSpec::default()
            },
            "ramp_angle_deg must be between 0 (plunge) and 45 degrees",
        );
        bad(
            VCarveSpec {
                flat_tool_diameter: 1.0,
                stepover: 0.04,
                ..VCarveSpec::default()
            },
            "stepover must be between 0.05 and 0.95 of the flat tool's diameter",
        );
        bad(
            VCarveSpec {
                flat_tool_diameter: 1.0,
                stepover: 0.96,
                ..VCarveSpec::default()
            },
            "stepover must be between 0.05 and 0.95 of the flat tool's diameter",
        );
        // The step-over fraction is checked only with a flat tool set (upstream's
        // condition). The bit angle's range is half-open — 179 itself is refused,
        // as upstream's was (the same `(1.0..179.0).contains(...)`), though the
        // message says "between 1 and 179": parity first, the quirk is upstream's.
        // The ramp and step-over ranges are inclusive.
        VCarveSpec {
            flat_tool_diameter: 0.0,
            stepover: 0.99,
            ..VCarveSpec::default()
        }
        .validate()
        .unwrap();
        VCarveSpec {
            bit_angle_deg: 1.0,
            ..VCarveSpec::default()
        }
        .validate()
        .unwrap();
        bad(
            VCarveSpec {
                bit_angle_deg: 179.0,
                ..VCarveSpec::default()
            },
            "bit angle must be between 1 and 179 degrees",
        );
        VCarveSpec {
            ramp_angle_deg: 0.0,
            ..VCarveSpec::default()
        }
        .validate()
        .unwrap();
        VCarveSpec {
            ramp_angle_deg: 45.0,
            ..VCarveSpec::default()
        }
        .validate()
        .unwrap();
        VCarveSpec {
            flat_tool_diameter: 1.0,
            stepover: 0.05,
            ..VCarveSpec::default()
        }
        .validate()
        .unwrap();
        VCarveSpec {
            flat_tool_diameter: 1.0,
            stepover: 0.95,
            ..VCarveSpec::default()
        }
        .validate()
        .unwrap();
    }

    #[test]
    fn a_non_finite_simplify_tol_is_refused() {
        // Not ported from upstream: Carvepath never checked `simplify_tol` (it had no
        // tests for its `validate` at all). The message is the crate's own. A
        // non-finite or negative tolerance leaves `simplify` keeping only each pass's
        // two endpoints, so a curved centre line becomes one straight cut across
        // whatever lies between its ends — the review's probe: a half annulus, radii 8
        // to 10, whose centre line cut across the letter's counter, up to 1.72 mm deep.
        // Zero keeps the passes whole and a large finite tolerance simplifies hard, so
        // both stay allowed.
        for tol in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.005] {
            let e = VCarveSpec {
                simplify_tol: tol,
                ..VCarveSpec::default()
            }
            .validate()
            .expect_err("refused");
            assert_eq!(e, VCarveError::SimplifyTolInvalid);
            assert_eq!(
                e.to_string(),
                "simplify_tol must be non-negative and finite"
            );
        }
        VCarveSpec {
            simplify_tol: 0.0,
            ..VCarveSpec::default()
        }
        .validate()
        .unwrap();
        VCarveSpec {
            simplify_tol: 5.0,
            ..VCarveSpec::default()
        }
        .validate()
        .unwrap();
    }

    #[test]
    fn floor_passes_count_the_offsets_across_the_flat_tools_radius() {
        // A 90° bit: tan 45° = 1, so 0.1 mm ridges are 0.2 mm apart, at most 15 of them across
        // a Ø6 tool's 3 mm radius. The default 60° bit: 0.2 · tan 30° = 0.11547 mm apart,
        // 3 / 0.11547 = 25.98, so 25.
        let spec = |angle: f64, ridge: f64, flat: f64| VCarveSpec {
            bit_angle_deg: angle,
            floor_ridge: ridge,
            flat_tool_diameter: flat,
            ..VCarveSpec::default()
        };
        assert_eq!(spec(90.0, 0.1, 6.0).floor_passes(), 15);
        assert_eq!(spec(60.0, 0.1, 6.0).floor_passes(), 25);
        assert_eq!(
            spec(60.0, 0.0, 6.0).floor_passes(),
            0,
            "no ridge: no floor passes"
        );
        assert_eq!(
            spec(60.0, 0.1, 0.0).floor_passes(),
            0,
            "no flat tool: no floor"
        );
        assert_eq!(
            spec(60.0, 1e-300, 6.0).floor_passes(),
            usize::MAX,
            "saturates"
        );
        assert_eq!(
            spec(60.0, f64::MIN_POSITIVE * 1e-10, 6.0).floor_passes(),
            usize::MAX,
            "a zero spacing saturates"
        );
    }

    #[test]
    fn several_tools_clear_a_carve_s_floor_inside_its_walls() {
        let region = vec![Region {
            outer: cad_geom::ring::Ring::new(vec![
                v2(0.0, 0.0),
                v2(60.0, 0.0),
                v2(60.0, 40.0),
                v2(0.0, 40.0),
            ]),
            holes: vec![cad_geom::ring::Ring::new(vec![
                v2(20.0, 14.0),
                v2(20.0, 26.0),
                v2(34.0, 26.0),
                v2(34.0, 14.0),
            ])],
        }];
        let tool = |d: f64| crate::ToolSpec {
            diameter: d,
            pass_depth: 1.0,
            stepover_width: 0.4 * d,
            ..Default::default()
        };
        for style in [crate::PocketStyle::Offset, crate::PocketStyle::Raster] {
            for direction in [crate::Direction::Climb, crate::Direction::Conventional] {
                for order in [crate::CutOrder::Optimized, crate::CutOrder::LeftToRight] {
                    let p = VCarveSpec {
                        bit_angle_deg: 90.0,
                        max_depth: 2.0,
                        flat_tool_diameter: 2.0,
                        order,
                        clearing: Some(Clearing {
                            pocket: crate::PocketSpec {
                                tool: tool(8.0),
                                style,
                                direction,
                                raster_angle_deg: 45.0,
                                ..Default::default()
                            },
                            more: vec![tool(2.0)],
                        }),
                        ..VCarveSpec::default()
                    };
                    let got = vcarve_regions(&region, &p).unwrap();
                    assert_eq!(got.cleared.len(), 2);
                    assert!(!got.passes.is_empty());
                    for (op, r) in got.cleared.iter().zip([4.0, 1.0]) {
                        assert!(!op.passes.is_empty());
                        for w in op.passes.iter().flat_map(|q| q.moves.windows(2)) {
                            for k in 0..=8 {
                                let q = w[0].to + (w[1].to - w[0].to) * (f64::from(k) / 8.0);
                                if q.z >= 0.0 {
                                    continue;
                                }
                                // The wall runs in as it goes down: 2 mm at the floor.
                                let at = v2(q.x, q.y);
                                assert!(q.z >= -2.0 - 1e-9 && region[0].contains(at), "{q:?}");
                                assert!(
                                    region[0].edge_distance(at) > r - q.z - 0.04,
                                    "{style:?}: {q:?} with a tool of {r} mm"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    /// CAMCarve/routing#74: with corner sharpening the centre line goes on into every outside
    /// corner and reaches the top at its point, never deeper than the outline allows on the way;
    /// inside corners and a curve's sampled vertices are left alone, and off changes nothing.
    #[test]
    fn sharpened_corners_reach_the_top_at_every_outside_corner() {
        let shape = |outer: Vec<Seg2>| {
            inked_regions(
                &[SketchProfile {
                    outer,
                    holes: vec![],
                }],
                0.15,
            )
            .unwrap()
            .0
        };
        let poly = |pts: &[Vec2]| {
            let n = pts.len();
            shape(
                (0..n)
                    .map(|k| Seg2::Line {
                        a: pts[k],
                        b: pts[(k + 1) % n],
                    })
                    .collect(),
            )
        };
        let ngon = |n: usize| -> Vec<Vec2> {
            (0..n)
                .map(|k| {
                    let a = std::f64::consts::TAU * k as f64 / n as f64 + 0.3;
                    v2(10.0 * det::cos(a), 10.0 * det::sin(a))
                })
                .collect()
        };
        let ell = [
            v2(0.0, 0.0),
            v2(12.0, 0.0),
            v2(12.0, 4.0),
            v2(4.0, 4.0),
            v2(4.0, 12.0),
            v2(0.0, 12.0),
        ];
        // Each shape, its corners, and how many are outside ones.
        let cases: Vec<(&str, Vec<Vec2>, usize)> = vec![
            ("L", ell.to_vec(), 5),
            ("triangle", ngon(3), 3),
            ("12-gon", ngon(12), 12),
        ];
        for (name, corners, outside) in &cases {
            let regions = poly(corners);
            for (max_depth, flat_tool_diameter) in [(20.0, 0.0), (0.8, 0.0), (0.8, 3.0)] {
                let base = VCarveSpec {
                    bit_angle_deg: 90.0,
                    max_depth,
                    flat_tool_diameter,
                    ..VCarveSpec::default()
                };
                let off = vcarve_regions(&regions, &base).unwrap();
                let on = vcarve_regions(
                    &regions,
                    &VCarveSpec {
                        sharpen_corners: true,
                        ..base.clone()
                    },
                )
                .unwrap();
                assert_eq!(off.stats.corners_sharpened, 0);
                assert_eq!(
                    on.stats.corners_sharpened, *outside,
                    "{name} {max_depth} {flat_tool_diameter}"
                );
                let tan = det::tan(45f64.to_radians());
                // Every outside corner: a pass ends on it, at the top. Before, none did.
                let reached = |r: &VCarveResult, c: Vec2| {
                    r.passes
                        .iter()
                        .flatten()
                        .any(|q| det::hypot(q.x - c.x, q.y - c.y) < 1e-9 && q.z.abs() < 1e-9)
                };
                let region = &regions[0];
                let is_outside = |c: Vec2| {
                    let k = corners.iter().position(|x| *x == c).unwrap();
                    let n = corners.len();
                    let (a, b) = (corners[(k + n - 1) % n], corners[(k + 1) % n]);
                    let mid = v2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
                    region.contains(c + (mid - c) * 1e-3)
                };
                for &c in corners {
                    assert!(!reached(&off, c), "{name}: off reaches {c:?}");
                    assert_eq!(
                        reached(&on, c),
                        is_outside(c),
                        "{name} {max_depth} {flat_tool_diameter}: {c:?}"
                    );
                }
                // No point cuts past the outline: its depth over the half angle's tangent is
                // never more than its distance to it.
                for q in on.passes.iter().flatten() {
                    let room = region.edge_distance(v2(q.x, q.y));
                    assert!(
                        -q.z * tan <= room + 2e-3,
                        "{name}: {q:?} is {} deep with {room} of room",
                        -q.z
                    );
                }
            }
        }
        // A circle's sampled vertices turn far less than a corner: nothing to sharpen.
        let circle = shape(vec![Seg2::Arc {
            center: v2(0.0, 0.0),
            radius: 5.0,
            start: 0.0,
            sweep: std::f64::consts::TAU,
        }]);
        let on = vcarve_regions(
            &circle,
            &VCarveSpec {
                sharpen_corners: true,
                ..VCarveSpec::default()
            },
        )
        .unwrap();
        assert_eq!(on.stats.corners_sharpened, 0);
    }
}
