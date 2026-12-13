//! Turning a toolpath's kind into cuttable geometry (P4.3): the kind's parameters become a
//! solidcore spec and the resolved geometry goes in, and what comes out is the writer's [`Op`]s —
//! the same ops the G-code writer reads, so a toolpath computed here exports without another
//! conversion. The geometry maths stays in solidcore (the layer rule); this crate keeps the
//! choices: which spec each kind's parameters build, which tool quantity the maths reads, and
//! what an operation is named.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/job.rs` (`compute`) and
//! `crates/engine/src/ops.rs` (the operations), Apache-2.0, re-licensed into SolidCraft by
//! CAMCarve. The references a toolpath cuts are resolved by the caller (the app crate, which has
//! the design); this module computes from what they resolve to and nothing else.

use cad_values::{Vec2, Vec3};
use solidcore_toolpath::{
    ChamferSpec, DrillSpec, EngraveSpec, FluteSpec, InlaySpec, Pass, Path, PocketSpec, PrismSpec, ProfileSpec, Region, ThreadSpec, ToolSpec,
    Toolpath, VBitSpec, VCarveResult, VCarveSpec, chamfer, chamfer_depth, drill, flute, inlay, inlay_plug_shift, layer_step, pocket, prism, profile,
    quick_engrave, ramp_loop, thread_mill, vcarve_regions,
};

use solidcore_toolpath::{
    Cutter, CutterShape, FinishSpec, GridSpec, Heightmap, RasterDir as SpecRasterDir, ReliefOpError, ReliefSource as SpecSource, RoughSpec,
    finishing, roughing,
};

use crate::job::InlayPart;
use crate::ops::{
    ChamferParams, Direction, DrillParams, EngraveParams, Fill, FluteParams, FluteRamp, InlayParams, PocketParams, PocketStyle, PrismParams,
    ProfileParams, Side, TabShape, ThreadParams, VCarveParams,
};
use crate::relief::{FinishParams, RasterDir, ReliefSource, RoughParams};
use crate::setup::Setup;
use crate::tool::ToolKind;
use crate::{Kind, Op, RoutingError, Tool, err};

/// What a toolpath cuts, resolved from its [`SourceRef`]s by the caller: the kind says which
/// geometry it reads, and the caller resolves its sources to that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Geometry<'a> {
    /// Closed regions in the sketch plane: what a profile, pocket, chamfer or prism cuts.
    Regions(&'a [Region]),
    /// Circles as (centre, radius): what drilling and thread milling cut.
    Circles(&'a [(Vec2, f64)]),
    /// Chained sketch lines, and the closed regions among them: fluting follows the open lines,
    /// quick engrave follows every line and fills the regions when asked.
    Lines {
        /// The sketch's curves chained end to end (upstream's `sketch_paths`).
        paths: &'a [Path],
        /// The closed regions the same curves bound (upstream's `sketch_regions`).
        regions: &'a [Region],
    },
    /// A body's top surface, sampled where [`model_grid`] says: what the 3D kinds cut.
    Model(&'a ModelSamples),
}

/// A body's top surface as the caller read it on the grid [`model_grid`] gave, and the setup
/// that places it in the material. The caller samples (it has the kernel); this crate turns the
/// samples into the height map the 3D operations cut.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelSamples {
    /// The grid the samples were read on.
    pub grid: GridSpec,
    /// The body's box, model coordinates: its lowest corner.
    pub min: [f64; 3],
    /// Its highest corner.
    pub max: [f64; 3],
    /// The body's highest point straight above each grid point (model Z), row-major from the
    /// bottom row; `None` where the body is not there.
    pub samples: Vec<Option<f64>>,
    /// The job's setups: the model's position and gap in the material (P2.1's rule).
    pub setup: Setup,
}

/// What each kind reads, for the caller to resolve its sources to ([`Kind`]'s geometry).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    /// Closed regions.
    Regions,
    /// Circles.
    Circles,
    /// Chained lines and the regions they bound.
    Lines,
    /// A body's top surface ([`ModelSamples`]).
    Model,
}

/// The geometry a kind cuts; `None` for the kinds this crate does not compute yet.
pub fn needs(kind: &Kind) -> Option<Needs> {
    match kind {
        Kind::Profile(_) | Kind::Pocket(_) | Kind::Chamfer(_) | Kind::Prism(_) | Kind::Vcarve { .. } | Kind::Inlay { .. } => Some(Needs::Regions),
        Kind::Drill(_) | Kind::ThreadMill(_) => Some(Needs::Circles),
        Kind::QuickEngrave(_) | Kind::Fluting(_) => Some(Needs::Lines),
        // A 3D toolpath made from an image reads the image, not a body: not computed yet.
        Kind::Roughing3d(RoughParams { image: None, .. }) | Kind::Finishing3d(FinishParams { image: None, .. }) => Some(Needs::Model),
        _ => None,
    }
}

impl Geometry<'_> {
    fn model(&self, what: &str) -> Result<&ModelSamples, RoutingError> {
        match self {
            Geometry::Model(m) => Ok(m),
            _ => err(format!("{what} cuts a body")),
        }
    }
    fn regions(&self, what: &str) -> Result<&[Region], RoutingError> {
        match self {
            Geometry::Regions(r) => Ok(r),
            _ => err(format!("{what} cuts closed sketch profiles")),
        }
    }
    fn circles(&self, what: &str) -> Result<&[(Vec2, f64)], RoutingError> {
        match self {
            Geometry::Circles(c) => Ok(c),
            _ => err(format!("{what} cuts sketch circles")),
        }
    }
    fn lines(&self, what: &str) -> Result<(&[Path], &[Region]), RoutingError> {
        match self {
            Geometry::Lines { paths, regions } => Ok((paths, regions)),
            _ => err(format!("{what} follows sketch lines")),
        }
    }
}

/// The most passes one cut may ask for (review P4.3's finding 1): `pass_depths` splits the depth
/// by the tool's pass depth without limit, and `paths` computes and serialises the whole result in
/// one synchronous call, so a tiny pass depth (a typo, a radians angle, a unit slip) is an
/// out-of-memory away. Carvepath never needed more than a few hundred.
const MAX_PASSES: usize = 1_000;
/// The ramp angle: 0 plunges, a ramp runs in this band, and anything else is refused — outside it
/// a ramp is a mistake that cuts something other than asked, and a shallower angle only adds
/// length (the ramp runs `depth / tan(angle)` mm round the ring, lap after lap).
const MIN_RAMP_ANGLE_DEG: f64 = 0.5;
const MAX_RAMP_ANGLE_DEG: f64 = 90.0;
/// An allowance no larger in size than something physical: the ring's length grows with it, and
/// the spec checks bound only what the maths needs.
const MAX_ALLOWANCE_MM: f64 = 1_000.0;
/// The finest flattening and sampling step a kind may ask for, mm. A step is how finely curves
/// are followed: fluting samples each line at it, and the offsets flatten their arcs at it, so the
/// work grows as one over the step. Carvepath's step is 0.15 mm; a hundredth of a millimetre is
/// below anything a router cuts.
const MIN_STEP_MM: f64 = 0.01;
/// The most helical turns one thread may ask for: its length over the pitch, times the radial
/// passes (each turn is a few dozen moves round each circle).
const MAX_THREAD_TURNS: usize = 2_000;
/// The narrowest spacing an engraving's fill may ask for, mm: the fill's rows (or loops) are its
/// fill step-over times the cut's width apart, and their count grows as one over it.
const MIN_FILL_SPACING_MM: f64 = 0.01;
/// The most moves one toolpath may compute in all (review P4.3's re-review, finding 2). The input
/// bounds keep every parameter finite, but the work is the region's size over the tool's diameter
/// times the pass count: a tiny diameter multiplies a pocket's rings without end (a Ø 0.01 tool
/// over 100 passes computed 3.7 million moves — minutes of work and gigabytes of memory — before
/// the result was refused). Every depth pass of a profile or a pocket cuts the same XY paths, so
/// one pass answers for the whole: its move count times the pass count is what the cut asks for,
/// and past this bound it is refused before the rest is computed ([`within_budget`]). The count
/// is an estimate — tabs, ramps and the links between depth passes move a few moves either way —
/// so `paths` keeps its report cap, the same number, as the last line of defence.
pub const MAX_MOVES: usize = 250_000;

/// The count `pass_depths` makes: the depth over the tool's pass depth, at least one — the same
/// formula the maths splits the depth by, so the bounds and the budget count the same passes.
fn pass_count(depth: f64, pass_depth: f64) -> usize {
    (depth / pass_depth - 1e-9).ceil().max(1.0) as usize
}

/// The bounds on what a cut may ask for (review P4.3's finding 1). They run where the spec checks
/// run — before the write and before every compute — so a design file holding an out-of-bound
/// value is refused on the path that would use it, and P4.4's background regeneration inherits
/// the same bounds. The maths itself stays in solidcore: these are the model's choices about what
/// a toolpath may ask a machine for. The work the bounds cannot see — the region's size over the
/// tool's diameter — is bounded at compute time instead ([`MAX_MOVES`], the re-review's finding 2).
///
/// The inputs are the ones the checks that ran before refuse otherwise: `depth` and `pass_depth`
/// finite and above 0 (the tool's and the spec's own checks), so the count below is finite.
fn bounded(depth: f64, pass_depth: f64, ramp_angle_deg: f64, allowance: f64) -> Result<(), RoutingError> {
    let passes = pass_count(depth, pass_depth);
    if passes > MAX_PASSES {
        return err(format!(
            "the cut is {depth} mm deep and the tool takes {pass_depth} mm a pass: that is {passes} passes, more than the {MAX_PASSES} a toolpath may ask for; give the tool a deeper pass or cut shallower"
        ));
    }
    if ramp_angle_deg != 0.0 && !(MIN_RAMP_ANGLE_DEG..=MAX_RAMP_ANGLE_DEG).contains(&ramp_angle_deg) {
        return err(format!(
            "the ramp angle is {ramp_angle_deg} degrees: it is 0 (a plunge) or between {MIN_RAMP_ANGLE_DEG} and {MAX_RAMP_ANGLE_DEG}; outside that it cuts something other than asked"
        ));
    }
    if allowance.abs() > MAX_ALLOWANCE_MM {
        return err(format!(
            "the allowance is {allowance} mm: an allowance is at most {MAX_ALLOWANCE_MM} mm in size; a larger one cuts far outside the part"
        ));
    }
    Ok(())
}

/// The kind's parameters checked before anything is saved, as the operation would check them:
/// the tool under the operation's name, the spec, and the bounds on what a cut may ask for
/// ([`bounded`]). A design file can hold a kind this crate does not compute yet; it is refused
/// here, never panicked on.
pub fn check(kind: &Kind) -> Result<(), RoutingError> {
    match kind {
        Kind::Profile(p) => {
            p.tool.validate("profile")?;
            spec_profile(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            bounded(p.depth, p.tool.pass_depth, p.ramp_angle_deg, p.allowance)?;
        }
        Kind::Pocket(p) => {
            p.tool.validate("pocket")?;
            spec_pocket(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            bounded(p.depth, p.tool.pass_depth, p.ramp_angle_deg, p.allowance)?;
        }
        Kind::Drill(p) => {
            p.tool.validate("drilling")?;
            spec_drill(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            not_negative(&[("min_diameter", p.min_diameter), ("max_diameter", p.max_diameter)])?;
            // Each hole is drilled in pecks: the depth over the peck (0: one go).
            if p.peck > 0.0 {
                passes_within(pass_count(p.depth, p.peck), "pecks", "drill deeper pecks or shallower")?;
            }
        }
        Kind::Chamfer(p) => {
            p.tool.validate("chamfer")?;
            let spec = spec_chamfer(p);
            spec.validate().map_err(|e| RoutingError(e.to_string()))?;
            step_within(p.step)?;
            passes_within(pass_count(chamfer_depth(&spec), p.tool.pass_depth), "passes", "give the tool a deeper pass or cut narrower")?;
        }
        Kind::QuickEngrave(p) => {
            p.tool.validate("quick engrave")?;
            let spec = spec_engrave(p);
            spec.validate().map_err(|e| RoutingError(e.to_string()))?;
            if p.fill != Fill::None {
                step_within(p.step)?;
                let spacing = p.fill_stepover * solidcore_toolpath::cut_width(&spec.tool, spec.v.as_ref(), p.depth);
                if !(spacing >= MIN_FILL_SPACING_MM) {
                    return err(format!(
                        "the fill's rows would be {spacing} mm apart, closer than {MIN_FILL_SPACING_MM} mm; engrave deeper, with a wider tool, or a wider fill step-over"
                    ));
                }
            }
        }
        Kind::Fluting(p) => {
            p.tool.validate("fluting")?;
            spec_flute(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            step_within(p.step)?;
        }
        Kind::Prism(p) => {
            p.tool.validate("prism")?;
            spec_prism(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            step_within(p.step)?;
            if p.height > 0.0 {
                passes_within(pass_count(p.height, p.tool.pass_depth), "passes", "give the tool a deeper pass or a lower prism")?;
            }
        }
        Kind::ThreadMill(p) => {
            p.tool.validate("thread milling")?;
            spec_thread(p).validate().map_err(|e| RoutingError(e.to_string()))?;
            not_negative(&[
                ("major_diameter", p.major_diameter),
                ("thread_depth", p.thread_depth),
                ("min_diameter", p.min_diameter),
                ("max_diameter", p.max_diameter),
            ])?;
            let turns = (p.length / p.pitch).ceil().max(1.0) as usize;
            let all = turns.saturating_mul(p.radial_passes);
            if all > MAX_THREAD_TURNS {
                return err(format!(
                    "the thread is {turns} turns over {} radial passes, {all} in all, more than the {MAX_THREAD_TURNS} a toolpath may ask for; use fewer radial passes, a coarser pitch or a shorter thread",
                    p.radial_passes
                ));
            }
        }
        Kind::Vcarve { params, v_tool, clear_tool } => check_vcarve(params, v_tool, clear_tool.as_ref(), params.max_depth)?,
        Kind::Inlay { inlay: ip, params, v_tool, clear_tool, part } => {
            // The inlay's own parameter check, before any shape (no shapes: nothing is carved).
            inlay(&[], &spec_inlay(ip), &spec_vcarve(params, v_tool, clear_tool.as_ref())).map_err(|e| RoutingError(e.to_string()))?;
            // The plug's background must be cleared flat around it: an uncut background keeps the
            // plug from seating in the pocket (upstream's rule and wording).
            if *part != InlayPart::Female && clear_tool.is_none() {
                return err(
                    "the plug (male) needs a flat end mill to clear its background (a clearing tool); without it the uncut background keeps the plug from seating",
                );
            }
            check_vcarve(params, v_tool, clear_tool.as_ref(), ip.pocket_depth.max(ip.male_depth))?;
        }
        Kind::Roughing3d(p @ RoughParams { image: None, .. }) => {
            p.tool.validate("3D roughing")?;
            cutter(&p.tool).validate("3D roughing").map_err(|e| RoutingError(e.to_string()))?;
            spec_source(&p.source, &Setup::default()).check().map_err(|e| RoutingError(e.to_string()))?;
            relief_numbers(p.tool.stepover, p.allowance, &[p.tool.pass_depth, p.ramp_angle_deg])?;
            resolution_within(p.source.resolution)?;
            if !(p.tool.pass_depth > 0.0) {
                return Err(RoutingError(ReliefOpError::StepdownNotPositive.to_string()));
            }
            // The pass count is the model's depth over the step-down, known once it is read
            // ([`compute`]); the ramp and the allowance are bounded here, as the 2D kinds' are.
            bounded(p.tool.pass_depth, p.tool.pass_depth, p.ramp_angle_deg, p.allowance)?;
        }
        Kind::Finishing3d(p @ FinishParams { image: None, .. }) => {
            p.tool.validate("3D finishing")?;
            cutter(&p.tool).validate("3D finishing").map_err(|e| RoutingError(e.to_string()))?;
            spec_source(&p.source, &Setup::default()).check().map_err(|e| RoutingError(e.to_string()))?;
            relief_numbers(p.tool.stepover, p.allowance, &[p.tolerance])?;
            resolution_within(p.source.resolution)?;
            if !(p.tolerance >= 0.0) {
                return err(format!("the tolerance is {} mm: it must be 0 or more", p.tolerance));
            }
            bounded(1.0, 1.0, 0.0, p.allowance)?;
        }
        other => return err(format!("the `{}` toolpath kind is not computed yet", other.label())),
    }
    Ok(())
}

/// A 3D toolpath's own sampling spacing: 0 (automatic) or no finer than [`MIN_STEP_MM`], as a
/// flattening step is. The sample count is capped either way; this keeps a spacing asked for
/// from meaning something other than what it says.
fn resolution_within(resolution: f64) -> Result<(), RoutingError> {
    if resolution == 0.0 {
        return Ok(());
    }
    if !(resolution.is_finite() && resolution >= MIN_STEP_MM) {
        return err(format!("the resolution is {resolution} mm: 0 (automatic) or at least {MIN_STEP_MM} mm"));
    }
    Ok(())
}

/// The 3D operations' own checks on their numbers, with their messages: the step-over a
/// fraction above 0 and at most 1, the allowance 0 or more, and every number finite.
fn relief_numbers(stepover: f64, allowance: f64, others: &[f64]) -> Result<(), RoutingError> {
    if !(stepover > 0.0 && stepover <= 1.0) {
        return Err(RoutingError(ReliefOpError::StepoverOutOfRange.to_string()));
    }
    if !(allowance.is_finite() && others.iter().all(|v| v.is_finite())) {
        return Err(RoutingError(ReliefOpError::NotFinite.to_string()));
    }
    if allowance < 0.0 {
        return Err(RoutingError(ReliefOpError::AllowanceNegative.to_string()));
    }
    Ok(())
}

/// Where to read the body for a 3D toolpath: the grid over its box (`min`, `max`, model
/// coordinates), as fine as the kind's resolution and tool ask, at most
/// [`solidcore_toolpath::MAX_SAMPLES`] points. The caller reads the body's top at each point and
/// hands the samples back as [`Geometry::Model`].
pub fn model_grid(kind: &Kind, min: [f64; 3], max: [f64; 3], setup: &Setup) -> Result<GridSpec, RoutingError> {
    let (source, diameter) = kind.relief().ok_or_else(|| RoutingError(format!("a {} is not cut from a body", kind.label())))?;
    spec_source(source, setup).grid(min, max, diameter).map_err(|e| RoutingError(e.to_string()))
}

/// The model as the cut sees it: the samples as heights below the material top, lowered by the
/// setup's model position and gap (upstream's `gap_for_map`: the gap above a model as thick as
/// its depth below its own top), then grown past the body's box so the tool comes down beside it
/// (v0.1.5's border).
fn relief_map(source: &ReliefSource, m: &ModelSamples, cutter: &Cutter, allowance: f64) -> Result<Heightmap, RoutingError> {
    let mut map = spec_source(source, &m.setup).heightmap(&m.grid, m.min, m.max, &m.samples).map_err(|e| RoutingError(e.to_string()))?;
    let gap = m.setup.model_gap_above(map.model_depth() - source.top_offset).unwrap_or(0.0);
    map.lower(gap);
    map.bordered_for(cutter, allowance).ok_or_else(|| RoutingError("the model's height map is too large to grow past its box".into()))
}

/// The source as the maths reads it, with the Job Setup's modelling resolution as its detail
/// (upstream's `with_detail`: 1, 1.6 or 2.5 times the standard sampling; a toolpath with its own
/// spacing keeps it). No Job Setup: the standard.
fn spec_source(s: &ReliefSource, setup: &Setup) -> SpecSource {
    let detail = setup.job.map_or(1.0, |j| j.resolution.detail());
    SpecSource { scale: s.scale, z_scale: s.z_scale, top_offset: s.top_offset, resolution: s.resolution, detail }
}

/// The tool as the 3D maths reads it: its diameter and the shape of its end.
fn cutter(t: &Tool) -> Cutter {
    let shape = match t.kind {
        ToolKind::BallNose => CutterShape::Ball,
        ToolKind::BullNose => CutterShape::Bull { corner_radius: t.corner_radius },
        ToolKind::TaperedBallNose => CutterShape::TaperedBall { tip_radius: t.tip_radius, angle_deg: t.angle_deg },
        ToolKind::VBit => CutterShape::VBit { angle_deg: t.angle_deg, tip_diameter: t.tip_diameter },
        _ => CutterShape::Flat,
    };
    Cutter { diameter: t.diameter, shape }
}

fn spec_rough(p: &RoughParams) -> RoughSpec {
    RoughSpec {
        tool: cutter(&p.tool),
        stepover: p.tool.stepover,
        stepdown: p.tool.pass_depth,
        allowance: p.allowance,
        ramp_angle_deg: p.ramp_angle_deg,
    }
}

fn spec_finish(p: &FinishParams) -> FinishSpec {
    let direction = match p.direction {
        RasterDir::X => SpecRasterDir::X,
        RasterDir::Y => SpecRasterDir::Y,
        RasterDir::Xy => SpecRasterDir::Xy,
    };
    FinishSpec { tool: cutter(&p.tool), stepover: p.tool.stepover, direction, allowance: p.allowance, tolerance: p.tolerance }
}

/// A V-carve's (or an inlay's) tools and parameters, and the passes its clearing may ask for
/// down to `depth`.
fn check_vcarve(params: &VCarveParams, v_tool: &Tool, clear_tool: Option<&Tool>, depth: f64) -> Result<(), RoutingError> {
    v_tool.validate("V-carve")?;
    if let Some(clear) = clear_tool {
        clear.validate("V-carve clearing")?;
    }
    let spec = spec_vcarve(params, v_tool, clear_tool);
    spec.validate().map_err(|e| RoutingError(e.to_string()))?;
    step_within(params.step)?;
    if !(params.floor_ridge >= 0.0 && params.floor_ridge.is_finite()) {
        return err("floor_ridge must be 0 (no extra floor passes) or more");
    }
    passes_within(spec.floor_passes(), "floor passes", "allow a higher floor_ridge")?;
    if params.stepdown > 0.0 {
        passes_within(pass_count(depth, params.stepdown), "clearing layers", "clear in deeper layers")?;
    }
    Ok(())
}

/// Sizes where 0 means "none" or "work it out": a negative one is a mistake, not a smaller
/// "none" (the commands' contract says 0 or more, and the operations read anything at or below
/// 0 as unset, so it would cut as if the field were left out).
fn not_negative(sizes: &[(&str, f64)]) -> Result<(), RoutingError> {
    for (name, v) in sizes {
        if !(*v >= 0.0) {
            return err(format!("`{name}` is {v}: it must be 0 or more (0: none)"));
        }
    }
    Ok(())
}

/// A pass (or peck) count within [`MAX_PASSES`].
fn passes_within(passes: usize, what: &str, way_out: &str) -> Result<(), RoutingError> {
    if passes > MAX_PASSES {
        return err(format!("that is {passes} {what}, more than the {MAX_PASSES} a toolpath may ask for; {way_out}"));
    }
    Ok(())
}

/// A flattening or sampling step no finer than [`MIN_STEP_MM`].
fn step_within(step: f64) -> Result<(), RoutingError> {
    if !(step >= MIN_STEP_MM) {
        return err(format!("the step is {step} mm, finer than the {MIN_STEP_MM} mm a toolpath may ask for"));
    }
    Ok(())
}

/// A computed result within the work budget ([`MAX_MOVES`]): the kinds without a one-pass probe
/// are bounded by their inputs ([`check`]) and read against the budget once computed, so `paths`
/// and the regeneration never keep a result past it.
fn result_within(toolpath: &Toolpath) -> Result<(), RoutingError> {
    let moves: usize = toolpath.passes.iter().map(|pass| pass.moves.len()).sum();
    if moves > MAX_MOVES {
        return err(format!(
            "the cut is {moves} moves, more than the {MAX_MOVES} a toolpath may ask for; cut fewer shapes, with a larger tool or a coarser step"
        ));
    }
    Ok(())
}

/// The work budget ([`MAX_MOVES`], review P4.3's re-review, finding 2): `probe` is the same cut
/// for a single pass, and every depth pass cuts the same XY paths, so its move count times the
/// pass count is what the cut asks for — refused past the bound, before the rest is computed.
fn within_budget(probe: &Toolpath, passes: usize) -> Result<(), RoutingError> {
    let per_pass: usize = probe.passes.iter().map(|pass| pass.moves.len()).sum();
    let total = per_pass.saturating_mul(passes);
    if total > MAX_MOVES {
        let (asked, way_out) = if passes == 1 {
            (format!("the cut is {total} moves in one pass"), "cut with a larger tool or a wider step-over")
        } else {
            (
                format!("the cut is {per_pass} moves a pass over {passes} passes, {total} in all"),
                "cut with a larger tool, a wider step-over, or fewer passes",
            )
        };
        return err(format!("{asked}, more than the {MAX_MOVES} a toolpath may ask for; {way_out}"));
    }
    Ok(())
}

/// The kind's operations over the geometry its sources resolve to: one [`Op`] per operation the
/// kind makes, named as upstream's `compute` names them (a single-operation kind takes the
/// toolpath's name), each carrying the tool the kind cuts with.
pub fn compute(kind: &Kind, name: &str, geometry: &Geometry) -> Result<Vec<Op>, RoutingError> {
    check(kind)?;
    match kind {
        Kind::Profile(p) => {
            let regions = geometry.regions(kind.label())?;
            let passes = pass_count(p.depth, p.tool.pass_depth);
            // The work budget ([`MAX_MOVES`]): one pass answers for the whole, so the probe — the
            // same cut at a single pass, the tool's pass depth lifted to the full depth — is
            // computed first and its count read against the bound before the rest is. With a
            // single pass asked, the probe is the computation itself and its result is the answer.
            let mut probe = spec_profile(p);
            probe.tool.pass_depth = p.depth;
            let toolpath = match profile(regions, &probe) {
                Ok(one) => {
                    within_budget(&one, passes)?;
                    if passes == 1 { one } else { profile(regions, &spec_profile(p)).map_err(|e| RoutingError(e.to_string()))? }
                }
                // The probe cuts the whole depth in one pass, which a ramp sized for one pass of
                // the real cut may not reach: its refusal is the probe's, not the cut's, so the
                // real cut is computed and its result read against the budget instead.
                Err(_) if passes > 1 => {
                    let all = profile(regions, &spec_profile(p)).map_err(|e| RoutingError(e.to_string()))?;
                    result_within(&all)?;
                    all
                }
                Err(e) => return Err(RoutingError(e.to_string())),
            };
            Ok(vec![Op { name: name.to_string(), tool: p.tool.clone(), toolpath }])
        }
        Kind::Pocket(p) => {
            let regions = geometry.regions(kind.label())?;
            let passes = pass_count(p.depth, p.tool.pass_depth);
            // The work budget ([`MAX_MOVES`]), as for a profile: the probe first, the bound read
            // against it before the rest is computed.
            let mut probe = spec_pocket(p);
            probe.tool.pass_depth = p.depth;
            let toolpath = match pocket(regions, &probe) {
                Ok(one) => {
                    within_budget(&one, passes)?;
                    if passes == 1 { one } else { pocket(regions, &spec_pocket(p)).map_err(|e| RoutingError(e.to_string()))? }
                }
                // The probe cuts the whole depth in one pass, which a ramp sized for one pass of
                // the real cut may not reach: its refusal is the probe's, not the cut's, so the
                // real cut is computed and its result read against the budget instead.
                Err(_) if passes > 1 => {
                    let all = pocket(regions, &spec_pocket(p)).map_err(|e| RoutingError(e.to_string()))?;
                    result_within(&all)?;
                    all
                }
                Err(e) => return Err(RoutingError(e.to_string())),
            };
            Ok(vec![Op { name: name.to_string(), tool: p.tool.clone(), toolpath }])
        }
        Kind::Drill(p) => {
            let circles = geometry.circles(kind.label())?;
            single(name, &p.tool, drill(circles, &spec_drill(p)).map_err(|e| RoutingError(e.to_string()))?)
        }
        Kind::ThreadMill(p) => {
            let circles = geometry.circles(kind.label())?;
            single(name, &p.tool, thread_mill(circles, &spec_thread(p)).map_err(|e| RoutingError(e.to_string()))?)
        }
        Kind::Chamfer(p) => {
            let regions = geometry.regions(kind.label())?;
            single(name, &p.tool, chamfer(regions, &spec_chamfer(p)).map_err(|e| RoutingError(e.to_string()))?)
        }
        Kind::Prism(p) => {
            let regions = geometry.regions(kind.label())?;
            single(name, &p.tool, prism(regions, &spec_prism(p)).map_err(|e| RoutingError(e.to_string()))?)
        }
        Kind::QuickEngrave(p) => {
            let (paths, regions) = geometry.lines(kind.label())?;
            // The fill reads the regions only when one is asked for, as upstream's `compute` did.
            let regions: &[Region] = if p.fill == Fill::None { &[] } else { regions };
            single(name, &p.tool, quick_engrave(paths, regions, &spec_engrave(p)).map_err(|e| RoutingError(e.to_string()))?)
        }
        Kind::Fluting(p) => {
            let (paths, _) = geometry.lines(kind.label())?;
            single(name, &p.tool, flute(paths, &spec_flute(p)).map_err(|e| RoutingError(e.to_string()))?)
        }
        Kind::Vcarve { params, v_tool, clear_tool } => {
            let regions = geometry.regions(kind.label())?;
            let result = vcarve_regions(regions, &spec_vcarve(params, v_tool, clear_tool.as_ref())).map_err(|e| RoutingError(e.to_string()))?;
            within(vcarve_ops(&result, params, params.max_depth, v_tool, clear_tool.as_ref(), name)?)
        }
        Kind::Inlay { inlay: ip, params, v_tool, clear_tool, part } => {
            let regions = geometry.regions(kind.label())?;
            let (female, male) =
                inlay(regions, &spec_inlay(ip), &spec_vcarve(params, v_tool, clear_tool.as_ref())).map_err(|e| RoutingError(e.to_string()))?;
            let pocket = || vcarve_ops(&female, params, ip.pocket_depth, v_tool, clear_tool.as_ref(), &format!("{name} - pocket"));
            let plug = || -> Result<Vec<Op>, RoutingError> {
                let mut ops = vcarve_ops(&male, params, ip.male_depth, v_tool, clear_tool.as_ref(), &format!("{name} - plug"))?;
                if *part == InlayPart::Both {
                    // Cut in one place, the plug would cut away its own pocket: it goes beside it.
                    let dx = inlay_plug_shift(regions, ip.margin);
                    for op in &mut ops {
                        op.toolpath.shift(Vec3::new(dx, 0.0, 0.0));
                    }
                }
                Ok(ops)
            };
            within(match part {
                InlayPart::Female => pocket()?,
                InlayPart::Male => plug()?,
                InlayPart::Both => {
                    let mut ops = pocket()?;
                    ops.extend(plug()?);
                    ops
                }
            })
        }
        Kind::Roughing3d(p) => {
            let m = geometry.model(kind.label())?;
            let spec = spec_rough(p);
            let map = relief_map(&p.source, m, &spec.tool, p.allowance)?;
            // The levels are the model's depth over the step-down: bounded as the 2D kinds' passes
            // are, now that the depth is known.
            passes_within(pass_count(map.model_depth(), p.tool.pass_depth), "levels", "give the tool a deeper pass")?;
            let toolpath = roughing(&map, &spec).map_err(|e| RoutingError(e.to_string()))?;
            result_within(&toolpath)?;
            Ok(vec![Op { name: name.to_string(), tool: p.tool.clone(), toolpath }])
        }
        Kind::Finishing3d(p) => {
            let m = geometry.model(kind.label())?;
            let spec = spec_finish(p);
            let map = relief_map(&p.source, m, &spec.tool, p.allowance)?;
            let toolpath = finishing(&map, &spec).map_err(|e| RoutingError(e.to_string()))?;
            result_within(&toolpath)?;
            Ok(vec![Op { name: name.to_string(), tool: p.tool.clone(), toolpath }])
        }
        // Unreachable after `check`, which refuses every other kind; the match still has to be
        // exhaustive, and this is the honest answer for a kind that slips through.
        other => err(format!("the `{}` toolpath kind is not computed yet", other.label())),
    }
}

/// The five quantities the maths reads (P2.1's split): the tool's cutting diameter, its deepest
/// cut per pass, its step-over as a width, and its two feeds. The tool kind's checks are the
/// feature crate's ([`Tool::validate`]); the toolpath holds the tool, so no library is read here.
fn tool_spec(t: &Tool) -> ToolSpec {
    ToolSpec { diameter: t.diameter, pass_depth: t.pass_depth, stepover_width: t.stepover_width(), feed: t.feed, plunge_feed: t.plunge_feed }
}

/// The profile parameters as the operation's spec: the same fields, the tool reduced to what the
/// maths reads.
fn spec_profile(p: &ProfileParams) -> ProfileSpec {
    ProfileSpec {
        tool: tool_spec(&p.tool),
        depth: p.depth,
        side: match p.side {
            Side::Outside => solidcore_toolpath::Side::Outside,
            Side::Inside => solidcore_toolpath::Side::Inside,
            Side::On => solidcore_toolpath::Side::On,
        },
        direction: match p.direction {
            Direction::Climb => solidcore_toolpath::Direction::Climb,
            Direction::Conventional => solidcore_toolpath::Direction::Conventional,
        },
        allowance: p.allowance,
        ramp_angle_deg: p.ramp_angle_deg,
        tabs: p.tabs,
        tab_spacing: p.tab_spacing,
        tab_shape: match p.tab_shape {
            TabShape::Flat => solidcore_toolpath::TabShape::Flat,
            TabShape::Ramped => solidcore_toolpath::TabShape::Ramped,
        },
        tab_avoid_corners: p.tab_avoid_corners,
        tab_length: p.tab_length,
        tab_thickness: p.tab_thickness,
        final_pass: p.final_pass,
        step: p.step,
    }
}

/// The pocket parameters as the operation's spec.
fn spec_pocket(p: &PocketParams) -> PocketSpec {
    PocketSpec {
        tool: tool_spec(&p.tool),
        depth: p.depth,
        style: match p.style {
            PocketStyle::Offset => solidcore_toolpath::PocketStyle::Offset,
            PocketStyle::Raster => solidcore_toolpath::PocketStyle::Raster,
        },
        raster_angle_deg: p.raster_angle_deg,
        allowance: p.allowance,
        ramp_angle_deg: p.ramp_angle_deg,
        final_pass: p.final_pass,
        step: p.step,
    }
}

/// Several operations within the work budget, all together.
fn within(ops: Vec<Op>) -> Result<Vec<Op>, RoutingError> {
    let all = Toolpath { passes: ops.iter().flat_map(|o| o.toolpath.passes.iter().cloned()).collect(), ..Toolpath::default() };
    result_within(&all)?;
    Ok(ops)
}

/// A V-carve result as operations (upstream's `vcarve_operations`): the clearing tool's, when
/// there is one and something to clear, each loop entered by a ramp down from the layer above
/// (or the surface); then the V-bit's, at the bit angle the carve was computed for. The clearing
/// is named "<name> (clearing)" and comes first. `depth` is the carve's deepest, for the layers.
fn vcarve_ops(
    result: &VCarveResult,
    params: &VCarveParams,
    depth: f64,
    v_tool: &Tool,
    clear_tool: Option<&Tool>,
    name: &str,
) -> Result<Vec<Op>, RoutingError> {
    let mut ops = Vec::new();
    if let (Some(clear), false) = (clear_tool, result.clearing.is_empty()) {
        let step = layer_step(depth, params.stepdown);
        let mut passes = Vec::with_capacity(result.clearing.len());
        for pass in &result.clearing {
            let z = pass.first().map_or(0.0, |q| q.z);
            let Some((start, moves)) = ramp_loop(pass, (z + step).min(0.0), params.ramp_angle_deg) else {
                return err(format!("{name}: a clearing loop's ramp could not be made"));
            };
            passes.push(Pass::cut(std::iter::once(start).chain(moves)));
        }
        ops.push(Op { name: format!("{name} (clearing)"), tool: clear.clone(), toolpath: Toolpath { passes, ..Toolpath::default() } });
    }
    let passes = result.passes.iter().map(|q| Pass::cut(q.iter().copied())).collect();
    ops.push(Op { name: name.to_string(), tool: v_tool.clone(), toolpath: Toolpath { passes, ..Toolpath::default() } });
    Ok(ops)
}

/// The V-carve parameters as the operation's spec: the clearing tool's diameter is the flat
/// tool's (none: 0, the V-bit alone), and the bit angle the V-bit's own (upstream kept a copy in
/// the parameters, which a tool change could leave behind).
fn spec_vcarve(p: &VCarveParams, v_tool: &Tool, clear_tool: Option<&Tool>) -> VCarveSpec {
    VCarveSpec {
        bit_angle_deg: v_tool.angle_deg,
        max_depth: p.max_depth,
        step: p.step,
        spur_len: p.spur_len,
        simplify_tol: p.simplify_tol,
        flat_tool_diameter: clear_tool.map_or(0.0, |t| t.diameter),
        stepover: p.stepover,
        stepdown: p.stepdown,
        floor_ridge: p.floor_ridge,
        ramp_angle_deg: p.ramp_angle_deg,
    }
}

/// The inlay parameters as the operation's spec.
fn spec_inlay(p: &InlayParams) -> InlaySpec {
    InlaySpec { pocket_depth: p.pocket_depth, start_depth: p.start_depth, male_depth: p.male_depth, margin: p.margin }
}

/// A single-operation kind's result as its one [`Op`], named after the toolpath, once it is within
/// the work budget.
fn single(name: &str, tool: &Tool, toolpath: Toolpath) -> Result<Vec<Op>, RoutingError> {
    result_within(&toolpath)?;
    Ok(vec![Op { name: name.to_string(), tool: tool.clone(), toolpath }])
}

/// A V-bit as the maths reads it: its angle, flat tip and depth per pass.
fn vbit_spec(t: &Tool) -> VBitSpec {
    VBitSpec { angle_deg: t.angle_deg, tip_diameter: t.tip_diameter, pass_depth: t.pass_depth }
}

fn side_spec(side: Side) -> solidcore_toolpath::Side {
    match side {
        Side::Outside => solidcore_toolpath::Side::Outside,
        Side::Inside => solidcore_toolpath::Side::Inside,
        Side::On => solidcore_toolpath::Side::On,
    }
}

fn direction_spec(direction: Direction) -> solidcore_toolpath::Direction {
    match direction {
        Direction::Climb => solidcore_toolpath::Direction::Climb,
        Direction::Conventional => solidcore_toolpath::Direction::Conventional,
    }
}

/// The drilling parameters as the operation's spec.
fn spec_drill(p: &DrillParams) -> DrillSpec {
    DrillSpec {
        tool: tool_spec(&p.tool),
        depth: p.depth,
        peck: p.peck,
        full_retract: p.full_retract,
        dwell_s: p.dwell_s,
        min_diameter: p.min_diameter,
        max_diameter: p.max_diameter,
    }
}

/// The thread-milling parameters as the operation's spec.
fn spec_thread(p: &ThreadParams) -> ThreadSpec {
    ThreadSpec {
        tool: tool_spec(&p.tool),
        pitch: p.pitch,
        length: p.length,
        internal: p.internal,
        right_hand: p.right_hand,
        major_diameter: p.major_diameter,
        thread_depth: p.thread_depth,
        radial_passes: p.radial_passes,
        min_diameter: p.min_diameter,
        max_diameter: p.max_diameter,
    }
}

/// The chamfer parameters as the operation's spec: the V-bit as the maths reads it.
fn spec_chamfer(p: &ChamferParams) -> ChamferSpec {
    ChamferSpec { tool: vbit_spec(&p.tool), width: p.width, side: side_spec(p.side), direction: direction_spec(p.direction), step: p.step }
}

/// The prism parameters as the operation's spec.
fn spec_prism(p: &PrismParams) -> PrismSpec {
    PrismSpec { tool: vbit_spec(&p.tool), height: p.height, direction: direction_spec(p.direction), step: p.step }
}

/// The quick-engrave parameters as the operation's spec: a V-bit's cone sizes the cut's width,
/// any other tool cuts its own diameter (upstream's `quick_engrave`).
fn spec_engrave(p: &EngraveParams) -> EngraveSpec {
    EngraveSpec {
        tool: tool_spec(&p.tool),
        v: (p.tool.kind == crate::ToolKind::VBit).then(|| vbit_spec(&p.tool)),
        depth: p.depth,
        fill: match p.fill {
            Fill::None => solidcore_toolpath::Fill::None,
            Fill::Offset => solidcore_toolpath::Fill::Offset,
            Fill::Raster => solidcore_toolpath::Fill::Raster,
        },
        fill_stepover: p.fill_stepover,
        raster_angle_deg: p.raster_angle_deg,
        step: p.step,
    }
}

/// The fluting parameters as the operation's spec.
fn spec_flute(p: &FluteParams) -> FluteSpec {
    FluteSpec {
        tool: tool_spec(&p.tool),
        depth: p.depth,
        ramp: match p.ramp {
            FluteRamp::Full => solidcore_toolpath::FluteRamp::Full,
            FluteRamp::Start => solidcore_toolpath::FluteRamp::Start,
            FluteRamp::End => solidcore_toolpath::FluteRamp::End,
            FluteRamp::Both => solidcore_toolpath::FluteRamp::Both,
        },
        ramp_length: p.ramp_length,
        smooth: p.smooth,
        step: p.step,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
mod relief_tests {
    use super::*;
    use crate::setup::{JobSetup, MachineSetup, ModelPosition, Resolution};

    /// A dome 10 mm high on a 40 × 40 mm slab (a spherical cap of radius 25 over a 20 mm base
    /// radius, its foot at Z 0): the samples a caller reads from such a body, on the grid
    /// [`model_grid`] gives for `kind`.
    fn dome(kind: &Kind, setup: &Setup) -> ModelSamples {
        let (min, max) = ([0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
        let grid = model_grid(kind, min, max, setup).unwrap();
        let samples = (0..grid.count())
            .map(|k| {
                let p = grid.point(k);
                let (dx, dy) = (p.x - 20.0, p.y - 20.0);
                let r2 = dx * dx + dy * dy;
                Some(((625.0 - r2).max(0.0).sqrt() - 15.0).max(0.0))
            })
            .collect();
        ModelSamples { grid, min, max, samples, setup: setup.clone() }
    }

    fn rough() -> Kind {
        let mut p = RoughParams::default();
        p.source.resolution = 0.5;
        Kind::Roughing3d(p)
    }

    fn finish() -> Kind {
        let mut p = FinishParams::default();
        p.source.resolution = 0.5;
        Kind::Finishing3d(p)
    }

    fn zs(ops: &[Op]) -> (f64, f64) {
        let all = ops.iter().flat_map(|o| o.toolpath.passes.iter()).flat_map(|p| p.moves.iter()).filter(|m| !m.rapid).map(|m| m.to.z);
        all.fold((f64::MAX, f64::MIN), |(lo, hi), z| (lo.min(z), hi.max(z)))
    }

    /// Roughing clears down in levels to the slab, leaving its allowance over the dome; finishing
    /// runs its tip over the dome's top and down beside it to the slab.
    #[test]
    fn a_dome_is_roughed_in_levels_and_finished_over_its_top() {
        let setup = Setup::default();
        let kind = rough();
        assert_eq!(needs(&kind), Some(Needs::Model));
        let ops = compute(&kind, "Roughing", &Geometry::Model(&dome(&kind, &setup))).unwrap();
        assert_eq!((ops.len(), ops[0].name.as_str()), (1, "Roughing"));
        let (lo, _) = zs(&ops);
        assert!((-10.0 - 1e-6..=-9.0).contains(&lo), "roughing reaches the slab, 10 mm down, not past it: {lo}");
        // The 9.7 mm to clear (the slab less the allowance) in equal levels of at most the tool's
        // 1 mm pass: ten of 0.97 mm, each cut flat at its level.
        let mut at: std::collections::BTreeMap<i64, usize> = std::collections::BTreeMap::new();
        for m in ops[0].toolpath.passes.iter().flat_map(|p| p.moves.iter()).filter(|m| !m.rapid) {
            *at.entry((m.to.z * 100.0).round() as i64).or_default() += 1;
        }
        let levels: Vec<i64> = at.into_iter().filter(|(_, n)| *n >= 20).map(|(z, _)| z).collect();
        for k in 1..=10 {
            assert!(levels.contains(&(-97 * k)), "a level {:.2} mm down: {levels:?}", 0.97 * k as f64);
        }
        assert_eq!(levels.first(), Some(&-970), "none deeper than 9.7 mm: {levels:?}");

        let kind = finish();
        let ops = compute(&kind, "Finishing", &Geometry::Model(&dome(&kind, &setup))).unwrap();
        let (lo, hi) = zs(&ops);
        assert!(hi.abs() < 0.05, "the tip touches the dome's top, at the material top: {hi}");
        assert!((lo + 10.0).abs() < 0.05, "and comes down beside it to the slab: {lo}");
    }

    /// The setup places the model: with the gap below, a 10 mm model in 18 mm material 2 mm off
    /// the bed sits 6 mm down, and every cut goes 6 mm deeper. No Job Setup leaves it at the top.
    #[test]
    fn the_setup_lowers_the_model_into_the_material() {
        let mut setup = Setup {
            job: Some(JobSetup { thickness: 18.0, ..JobSetup::default() }),
            machine: Some(MachineSetup { model_position: ModelPosition::GapBelow, model_gap: 2.0, ..MachineSetup::default() }),
            ..Setup::default()
        };
        let kind = finish();
        let (lo, hi) = zs(&compute(&kind, "F", &Geometry::Model(&dome(&kind, &setup))).unwrap());
        assert!((hi + 6.0).abs() < 0.05 && (lo + 16.0).abs() < 0.05, "6 mm down: {hi} to {lo}");
        setup.job = None;
        let (lo, hi) = zs(&compute(&kind, "F", &Geometry::Model(&dome(&kind, &setup))).unwrap());
        assert!(hi.abs() < 0.05 && (lo + 10.0).abs() < 0.05, "no material to place it in: at the top, {hi} to {lo}");
    }

    /// The Job Setup's modelling resolution samples the model more finely when the toolpath
    /// leaves its spacing to it; a toolpath with its own spacing keeps it.
    #[test]
    fn the_job_resolution_sets_the_sampling() {
        // 40 mm across: the tool's 24th sets the standard spacing (0.13 mm) and the very high
        // one's (0.05 mm), within the sample cap.
        let (min, max) = ([0.0, 0.0, 0.0], [40.0, 40.0, 10.0]);
        let fine = Setup { job: Some(JobSetup { resolution: Resolution::VeryHigh, ..JobSetup::default() }), ..Setup::default() };
        let automatic = Kind::Roughing3d(RoughParams::default());
        let standard = model_grid(&automatic, min, max, &Setup::default()).unwrap().count();
        assert!(model_grid(&automatic, min, max, &fine).unwrap().count() > 4 * standard, "2.5 times the samples across");
        let own = rough();
        assert_eq!(model_grid(&own, min, max, &Setup::default()).unwrap(), model_grid(&own, min, max, &fine).unwrap());
    }

    /// A 3D toolpath's own numbers are checked before anything is read, with the operation's
    /// messages; a 2D toolpath has no model to read, and one made from an image is not computed
    /// from a body.
    #[test]
    fn a_3d_toolpaths_numbers_are_checked_before_the_model_is_read() {
        let with = |f: &dyn Fn(&mut RoughParams)| {
            let mut p = RoughParams::default();
            f(&mut p);
            check(&Kind::Roughing3d(p)).map_err(|e| e.0)
        };
        assert!(with(&|_| ()).is_ok());
        assert!(with(&|p| p.tool.stepover = 0.0).is_err());
        assert!(with(&|p| p.tool.stepover = 1.5).is_err());
        assert!(with(&|p| p.allowance = -1.0).is_err());
        assert!(with(&|p| p.allowance = f64::NAN).is_err());
        assert!(with(&|p| p.ramp_angle_deg = 95.0).is_err());
        assert!(with(&|p| p.source.scale = 0.0).is_err());
        assert!(check(&Kind::Finishing3d(FinishParams { tolerance: -0.1, ..FinishParams::default() })).is_err());
        let profile = Kind::Profile(Default::default());
        assert!(model_grid(&profile, [0.0; 3], [1.0; 3], &Setup::default()).is_err());
        let imaged = RoughParams { image: Some(Default::default()), ..RoughParams::default() };
        assert_eq!(needs(&Kind::Roughing3d(imaged)), None);
        // A body's map that reads nothing: refused, not cut from nothing.
        let kind = rough();
        let mut empty = dome(&kind, &Setup::default());
        empty.samples.iter_mut().for_each(|s| *s = None);
        assert!(compute(&kind, "R", &Geometry::Model(&empty)).is_err());
        // Regions handed to a 3D kind: refused with what it cuts.
        assert!(compute(&kind, "R", &Geometry::Regions(&[])).unwrap_err().0.contains("body"));
    }
}
