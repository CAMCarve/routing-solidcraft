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

use cad_values::Vec2;
use solidcore_toolpath::{
    ChamferSpec, DrillSpec, EngraveSpec, FluteSpec, Path, PocketSpec, PrismSpec, ProfileSpec, Region, ThreadSpec, ToolSpec, Toolpath, VBitSpec,
    chamfer, chamfer_depth, drill, flute, pocket, prism, profile, quick_engrave, thread_mill,
};

use crate::ops::{
    ChamferParams, Direction, DrillParams, EngraveParams, Fill, FluteParams, FluteRamp, PocketParams, PocketStyle, PrismParams, ProfileParams, Side,
    TabShape, ThreadParams,
};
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
}

/// The geometry a kind cuts; `None` for the kinds this crate does not compute yet.
pub fn needs(kind: &Kind) -> Option<Needs> {
    match kind {
        Kind::Profile(_) | Kind::Pocket(_) | Kind::Chamfer(_) | Kind::Prism(_) => Some(Needs::Regions),
        Kind::Drill(_) | Kind::ThreadMill(_) => Some(Needs::Circles),
        Kind::QuickEngrave(_) | Kind::Fluting(_) => Some(Needs::Lines),
        _ => None,
    }
}

impl Geometry<'_> {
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
        other => return err(format!("the `{}` toolpath kind is not computed yet", other.label())),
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
