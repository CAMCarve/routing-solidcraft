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

use solidcore_toolpath::{PocketSpec, ProfileSpec, Region, ToolSpec, pocket, profile};

use crate::ops::{Direction, PocketParams, PocketStyle, ProfileParams, Side, TabShape};
use crate::{Kind, Op, RoutingError, Tool, err};

/// What a toolpath cuts, resolved from its [`SourceRef`]s by the caller. The variants join with
/// the kinds that use them: this PR carries the region-based kinds; the curve, circle, path and
/// body variants land with their kinds (drill, fluting, the 3D kinds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Geometry<'a> {
    /// Closed regions in the sketch plane: what a profile or a pocket cuts.
    Regions(&'a [Region]),
}

impl Geometry<'_> {
    /// The regions: this PR's geometry is all regions; the curve, circle, path and body variants
    /// join with the kinds that read them, and each then answers for its own kind.
    fn regions(&self) -> &[Region] {
        match self {
            Geometry::Regions(r) => r,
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

/// The bounds on what a cut may ask for (review P4.3's finding 1). They run where the spec checks
/// run — before the write and before every compute — so a design file holding an out-of-bound
/// value is refused on the path that would use it, and P4.4's background regeneration inherits
/// the same bounds. The maths itself stays in solidcore: these are the model's choices about what
/// a toolpath may ask a machine for.
///
/// The inputs are the ones the checks that ran before refuse otherwise: `depth` and `pass_depth`
/// finite and above 0 (the tool's and the spec's own checks), so the count below is finite.
fn bounded(depth: f64, pass_depth: f64, ramp_angle_deg: f64, allowance: f64) -> Result<(), RoutingError> {
    // The count `pass_depths` makes: the depth over the tool's pass depth, at least one.
    let passes = (depth / pass_depth - 1e-9).ceil().max(1.0) as usize;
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
        other => return err(format!("the `{}` toolpath kind is not computed yet", other.label())),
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
            let regions = geometry.regions();
            let toolpath = profile(regions, &spec_profile(p)).map_err(|e| RoutingError(e.to_string()))?;
            Ok(vec![Op { name: name.to_string(), tool: p.tool.clone(), toolpath }])
        }
        Kind::Pocket(p) => {
            let regions = geometry.regions();
            let toolpath = pocket(regions, &spec_pocket(p)).map_err(|e| RoutingError(e.to_string()))?;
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
