//! `routing.toolpath.*`: the toolpath commands — a profile or a pocket toolpath created or updated,
//! and a toolpath's passes computed now from its sources as the design holds them.
//!
//! The kind's parameters are the model's (`solidcraft-feature-routing`), the conversion to the
//! operation's spec is the model's (`compute`), and the maths stays in solidcore
//! (`solidcore-toolpath`, the layer rule); what this module keeps is the command's choices:
//! which references resolve to what, which tool the toolpath cuts with, and what is refused
//! before anything is saved. Every value is checked and the model's own checks run before the
//! write, so a refusal leaves the design byte-identical; a write is one undo step, the session's.
//!
//! Computed passes are never saved (a design saves references, not results):
//! `routing.toolpath.paths` computes on call and the design is unchanged after it. The background
//! regeneration and the adoption of results are `regenerate.rs`'s. The passes come back in the
//! sketch's own coordinates, Z0 on the material's top face — the `compute` contract; placing them
//! onto the machine's datum is the export's.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::{Value, json};

use cad_values::{Region2, Vec3};
use solidcore_toolpath::{
    ChainError, Gray, OnTop, Path, Region, SketchProfile, TurnOver, chain_paths, crossings, evenly_placed, inked_profiles, inked_regions,
    length_on_rings, nearest_place, off_rings, path_off_rings, place_at, polyline, within_ring,
};
use solidcraft_doc::ModelState;
use solidcraft_doc::canvas::{Canvas, canvas_object_id, object_canvas_id};
use solidcraft_doc::routing::{MAX_TOOLPATHS, RoutingJob};
use solidcraft_doc::routing_fingerprint::{ToolpathState, fingerprint, toolpath_state};
use solidcraft_doc::routing_follow::{SourceStatus, profile_sources, profiles_of_loops, source_status};
use solidcraft_doc::routing_place::shown_setup;
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{
    ComputedMove, ComputedOp, ComputedPass, PlacesResult, RoutingBoundary, RoutingCanvasId, RoutingChamferLine, RoutingChamferSize, RoutingCopies,
    RoutingCopiesParams, RoutingCurvePoint, RoutingCurveSide, RoutingCutOrder, RoutingCuttingData, RoutingDepthOrder, RoutingDirection,
    RoutingEdgePass, RoutingFill, RoutingFinishPattern, RoutingFluteRamp, RoutingImageRelief, RoutingInlayPart, RoutingLaserFill, RoutingLead,
    RoutingLineDir, RoutingMouldingSide, RoutingOpenSide, RoutingPassOrder, RoutingPasses, RoutingPictureShading, RoutingPlace, RoutingPocketStyle,
    RoutingRampBy, RoutingRampStyle, RoutingRasterDir, RoutingRoughPattern, RoutingSide, RoutingSidedCurve, RoutingSketchHatch, RoutingSourceRef,
    RoutingStartAt, RoutingTabShape, RoutingToolpathState, TemplateLoaded, ToolpathEntry, ToolpathPaths, ToolpathSaved,
};
use solidcraft_engine::{EngineError, Result, Session};
use solidcraft_feature_routing::compute::{
    Geometry, MAX_MORE_TOOLS, ModelSamples, Needs, check, compute, compute_until, model_grid, needs, projected, projects, renamed, turned_picture,
};
use solidcraft_feature_routing::display::{shown, turn_of};
use solidcraft_feature_routing::setup::{Setup, Side as JobSide};
use solidcraft_feature_routing::{
    Boundary, CanvasId, ChamferLine, ChamferSize, Copies, CurvePoint, CutOrder, CuttingFit, DepthOrder, Direction, DrillBankParams, EdgePass, Fill,
    FinishParams, FinishPattern, FluteRamp, ImagePlace, ImageRelief, InlayPart, Job, Kind, LaserFill, Lead, LineDir, MAX_CURVES_PER_LOOP, MAX_POINTS,
    MouldingParams, MouldingSide, Op, OpenSide, PassOrder, PassesBy, PhotoParams, PickedSide, PictureShading, PocketStyle, ProfileParams, RampBy,
    RampStyle, RasterDir, ReliefSource, RoughParams, RoughPattern, Side, SidedPick, SketchHatch, SourceRef, StartAt, TabShape, Tool, ToolKind,
    ToolSnapshot, ToolpathDef, ToolpathId, what_changed,
};
use solidcraft_kernel::{BoolOp, planar_regions_boolean};

use crate::tools::{JobPair, NAMED_IN_ERRORS, index_of, on_machine, snapshot};
use crate::{opt_bool, opt_count, opt_enum, opt_num, opt_str, reject_unknown_fields, tool_kind_out, value_of};

pub(crate) const PROFILE: &str = "routing.toolpath.profile";
pub(crate) const LASER_PROFILE: &str = "routing.toolpath.laser_profile";
pub(crate) const POCKET: &str = "routing.toolpath.pocket";
pub(crate) const PLACES: &str = "routing.toolpath.places";
pub(crate) const PATHS: &str = "routing.toolpath.paths";
pub(crate) const DRILL: &str = "routing.toolpath.drill";
pub(crate) const DRILL_BANK: &str = "routing.toolpath.drill_bank";
pub(crate) const ROUNDING: &str = "routing.toolpath.rounding";
pub(crate) const KEYHOLE: &str = "routing.toolpath.keyhole";
pub(crate) const DRAG_KNIFE: &str = "routing.toolpath.drag_knife";
pub(crate) const THREAD_MILL: &str = "routing.toolpath.thread_mill";
pub(crate) const CHAMFER: &str = "routing.toolpath.chamfer";
pub(crate) const ROUGHING_3D: &str = "routing.toolpath.roughing_3d";
pub(crate) const MOULDING: &str = "routing.toolpath.moulding";
pub(crate) const FINISHING_3D: &str = "routing.toolpath.finishing_3d";
pub(crate) const LASER_PICTURE: &str = "routing.toolpath.laser_picture";
pub(crate) const PHOTO_VCARVE: &str = "routing.toolpath.photo_vcarve";
pub(crate) const VCARVE: &str = "routing.toolpath.vcarve";
pub(crate) const INLAY: &str = "routing.toolpath.inlay";
pub(crate) const STRAIGHT_INLAY: &str = "routing.toolpath.straight_inlay";
pub(crate) const PRISM: &str = "routing.toolpath.prism";
pub(crate) const QUICK_ENGRAVE: &str = "routing.toolpath.quick_engrave";
pub(crate) const FLUTING: &str = "routing.toolpath.fluting";
pub(crate) const TEXTURE: &str = "routing.toolpath.texture";
pub(crate) const SKETCH_CARVE: &str = "routing.toolpath.sketch_carve";

/// The flattening step the sources are chained at, mm.
const SOURCE_STEP: f64 = 0.15;
/// How far apart two segments of a picked profile may end and still join, mm, when the profiles a
/// pocket picks are united: a solved sketch's profiles close to rounding.
const JOIN_TOLERANCE: f64 = 1e-6;
/// The longest toolpath name, in characters (the tools' bound).
const MAX_NAME: usize = 100;
/// The most holding tabs one profile may ask for: past it a pick is a mistake, not a cut.
const MAX_TABS: u32 = 10_000;
/// The most bridges one laser shape may ask for, as the tabs' bound above.
const MAX_BRIDGES: u32 = 10_000;
/// The most moves `paths` computes and reports in one call (the last line of defence). Deliberately
/// the same number as the work budget `compute` refuses a cut against before it computes the rest:
/// the budget's one-pass estimate moves a few moves either way (tabs, ramps, the links between
/// depth passes), so this refuses the remainder rather than serialise it. Ordinary jobs stay far
/// below it.
const MAX_REPORTED_MOVES: usize = solidcraft_feature_routing::compute::MAX_MOVES;

/// Above the body's top, each sampling ray starts this far up, mm: clear of the body.
const RAY_START_MM: f64 = 1.0;

/// How many rays a body is read with at once: some 20 lots for a map of 600 points a side.
const RAYS_AT_ONCE: usize = 1 << 14;
/// The most radial passes one thread may ask for.
const MAX_RADIAL_PASSES: u32 = 100;
/// The most thread points a thread mill may have (solidcore's `MAX_TOOL_POINTS`).
const MAX_TOOL_POINTS: u32 = 100;

pub(crate) fn run_profile(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, PROFILE)?;
    toolpath_write(s, p, PROFILE, Kind::Profile(ProfileParams::fresh()), profile_fields)
}

pub(crate) fn run_laser_profile(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, LASER_PROFILE)?;
    toolpath_write(s, p, LASER_PROFILE, Kind::LaserProfile(Default::default()), laser_profile_fields)
}

pub(crate) fn run_pocket(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, POCKET)?;
    let more = more_tools_given(s, p, "more_tools", POCKET, CLEARING_TOOLS)?;
    let rest_from = rest_from_given(s, p, POCKET)?;
    toolpath_write(s, p, POCKET, Kind::Pocket(Default::default()), |kind, p, cmd| {
        if let (Some(rest_from), Kind::Pocket(params)) = (rest_from, &mut *kind) {
            params.rest_from = rest_from;
        }
        pocket_fields(kind, p, cmd, more)
    })
}

/// A pocket's `rest_from`: absent, unchanged; null, none; else the job's toolpath it names, by id.
fn rest_from_given(s: &Session, p: &Value, cmd: &str) -> Result<Option<Option<ToolpathId>>> {
    match p.get("rest_from") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(key) => {
            let all = s.doc.routing.as_ref().map(|r| r.job.toolpaths.as_slice()).unwrap_or_default();
            let found = find_toolpath(all, key, cmd)?;
            if !matches!(found.kind, Kind::Pocket(_)) {
                return Err(bad(cmd, format!("`rest_from`: {} is a {}; a finishing pocket finishes a pocket", found.name, found.kind.label())));
            }
            Ok(Some(Some(found.id)))
        }
    }
}

pub(crate) fn run_drill(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, DRILL)?;
    toolpath_write(s, p, DRILL, Kind::Drill(Default::default()), drill_fields)
}

pub(crate) fn run_thread_mill(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, THREAD_MILL)?;
    toolpath_write(s, p, THREAD_MILL, Kind::ThreadMill(Default::default()), thread_mill_fields)
}

pub(crate) fn run_chamfer(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, CHAMFER)?;
    toolpath_write(s, p, CHAMFER, Kind::Chamfer(Default::default()), chamfer_fields)
}

pub(crate) fn run_vcarve(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, VCARVE)?;
    let clear = clearing_given(s, p, VCARVE)?;
    let fresh = Kind::Vcarve { params: Default::default(), v_tool: Tool::default(), clear_tool: None };
    toolpath_write(s, p, VCARVE, fresh, |kind, p, cmd| vcarve_fields(kind, p, cmd, clear))
}

pub(crate) fn run_inlay(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, INLAY)?;
    let clear = clearing_given(s, p, INLAY)?;
    let fresh =
        Kind::Inlay { inlay: Default::default(), params: Default::default(), v_tool: Tool::default(), clear_tool: None, part: InlayPart::default() };
    toolpath_write(s, p, INLAY, fresh, |kind, p, cmd| vcarve_fields(kind, p, cmd, clear))
}

pub(crate) fn run_straight_inlay(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, STRAIGHT_INLAY)?;
    let more = more_tools_given(s, p, "more_tools", STRAIGHT_INLAY, &[ToolKind::EndMill])?;
    let fresh = Kind::StraightInlay { inlay: Default::default(), pocket: Default::default(), part: InlayPart::default() };
    toolpath_write(s, p, STRAIGHT_INLAY, fresh, |kind, p, cmd| straight_inlay_fields(kind, p, cmd, more))
}

pub(crate) fn run_texture(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, TEXTURE)?;
    toolpath_write(s, p, TEXTURE, Kind::Texture(Default::default()), texture_fields)
}

fn texture_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::Texture(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "depth", cmd, &mut params.depth)?;
    set_num(p, "length", cmd, &mut params.length)?;
    set_num(p, "spacing", cmd, &mut params.spacing)?;
    set_num(p, "spread", cmd, &mut params.spread)?;
    set_num(p, "angle_deg", cmd, &mut params.angle_deg)?;
    if let Some(seed) = opt_count(p, "seed", cmd, 0, u32::MAX)? {
        params.seed = seed;
    }
    set_num(p, "step", cmd, &mut params.step)?;
    set_num(p, "start_depth", cmd, &mut params.start_depth)
}

pub(crate) fn run_sketch_carve(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, SKETCH_CARVE)?;
    toolpath_write(s, p, SKETCH_CARVE, Kind::SketchCarve(Default::default()), sketch_carve_fields)
}

fn sketch_carve_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::SketchCarve(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "depth", cmd, &mut params.depth)?;
    set_num(p, "length", cmd, &mut params.length)?;
    set_num(p, "spacing", cmd, &mut params.spacing)?;
    set_num(p, "wander", cmd, &mut params.wander)?;
    if let Some(layers) = opt_count(p, "layers", cmd, 1, solidcore_toolpath::MAX_SKETCH_LAYERS)? {
        params.layers = layers;
    }
    set_enum(p, "hatch", cmd, &mut params.hatch, |v: RoutingSketchHatch| match v {
        RoutingSketchHatch::None => SketchHatch::None,
        RoutingSketchHatch::Across => SketchHatch::Across,
    })?;
    set_num(p, "hatch_length", cmd, &mut params.hatch_length)?;
    set_num(p, "hatch_spacing", cmd, &mut params.hatch_spacing)?;
    set_num(p, "hatch_angle_deg", cmd, &mut params.hatch_angle_deg)?;
    set_num(p, "spread", cmd, &mut params.spread)?;
    if let Some(seed) = opt_count(p, "seed", cmd, 0, u32::MAX)? {
        params.seed = seed;
    }
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)
}

/// Whether `kind` can be cut with the tools it has: each of a type it takes (the tools that clear
/// for it have their own), and the model's own checks.
pub(crate) fn tools_fit(kind: &Kind) -> std::result::Result<(), String> {
    let main = kind.accepts();
    let beside = if matches!(kind, Kind::Finishing3d(_)) { main } else { CLEARING_TOOLS };
    for (k, tool) in kind.tools().into_iter().enumerate() {
        let takes = if k == 0 { main } else { beside };
        if !takes.contains(&tool.kind) {
            return Err(format!("{} needs another kind of tool than {}", kind.label(), tool.name()));
        }
    }
    check(kind).map_err(|e| e.0)
}

/// The tools that clear a flat floor.
const CLEARING_TOOLS: &[ToolKind] = &[ToolKind::EndMill, ToolKind::BullNose];

/// The tools that run beside a toolpath's first, as the call gives them: absent, the toolpath
/// keeps its own (`None`); null or an empty list, none; else each a design tool's id, name or
/// number on the job's machine, of a kind `allowed` holds, with the job's cutting data.
fn more_tools_given(s: &Session, p: &Value, key: &str, cmd: &str, allowed: &[ToolKind]) -> Result<Option<Vec<Tool>>> {
    let keys = match p.get(key) {
        None => return Ok(None),
        Some(Value::Null) => return Ok(Some(Vec::new())),
        Some(v) => serde_json::from_value::<Vec<String>>(v.clone())
            .map_err(|_| bad(cmd, format!("`{key}` must be a list of design tools, each its id, name or number on the job's machine")))?,
    };
    if keys.len() > MAX_MORE_TOOLS {
        return Err(bad(cmd, format!("`{key}` holds {} tools: at most {MAX_MORE_TOOLS}", keys.len())));
    }
    let (tools, pair) = (snapshot(s), JobPair::of(s));
    let mut out = Vec::with_capacity(keys.len());
    for name in &keys {
        let tool = picked_tool(&tools, name.trim(), &pair, cmd)?;
        if !allowed.contains(&tool.kind) {
            let names: Vec<&str> = allowed.iter().map(|k| tool_kind_name(*k)).collect();
            return Err(bad(cmd, format!("{} is a {}; `{key}` takes {}", tool.name(), tool_kind_name(tool.kind), names.join(" or "))));
        }
        out.push(tool);
    }
    Ok(Some(out))
}

/// A V-carve's or an inlay's clearing tools, as the call gives them.
struct ClearingGiven {
    first: Option<Option<Tool>>,
    more: Option<Vec<Tool>>,
}

fn clearing_given(s: &Session, p: &Value, cmd: &str) -> Result<ClearingGiven> {
    Ok(ClearingGiven { first: clear_tool_given(s, p, cmd)?, more: more_tools_given(s, p, "more_clear_tools", cmd, CLEARING_TOOLS)? })
}

/// A V-carve's or an inlay's clearing tool as the call gives it: absent, the toolpath keeps its
/// own (`None`); null, it cuts with the V-bit alone (`Some(None)`); a design tool's id, name or
/// number on the job's machine, that flat end mill (or bull nose) with the job's cutting data.
fn clear_tool_given(s: &Session, p: &Value, cmd: &str) -> Result<Option<Option<Tool>>> {
    match p.get("clear_tool") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(key)) => {
            let tool = picked_tool(&snapshot(s), key.trim(), &JobPair::of(s), cmd)?;
            if !CLEARING_TOOLS.contains(&tool.kind) {
                return Err(bad(cmd, format!("{} is a {}; the clearing tool is an end mill or bull nose", tool.name(), tool_kind_name(tool.kind))));
            }
            Ok(Some(Some(tool)))
        }
        Some(_) => Err(bad(cmd, "`clear_tool` must be a design tool's id, name or number on the job's machine, or null for the V-bit alone")),
    }
}

pub(crate) fn run_prism(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, PRISM)?;
    toolpath_write(s, p, PRISM, Kind::Prism(Default::default()), prism_fields)
}

pub(crate) fn run_quick_engrave(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, QUICK_ENGRAVE)?;
    toolpath_write(s, p, QUICK_ENGRAVE, Kind::QuickEngrave(Default::default()), quick_engrave_fields)
}

pub(crate) fn run_fluting(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, FLUTING)?;
    toolpath_write(s, p, FLUTING, Kind::Fluting(Default::default()), fluting_fields)
}

/// Writes each number given over the field it names.
fn set_num(p: &Value, key: &str, cmd: &str, field: &mut f64) -> Result<()> {
    if let Some(v) = opt_num(p, key, cmd)? {
        *field = v;
    }
    Ok(())
}

/// Writes each boolean given over the field it names.
fn set_bool(p: &Value, key: &str, cmd: &str, field: &mut bool) -> Result<()> {
    if let Some(v) = opt_bool(p, key, cmd)? {
        *field = v;
    }
    Ok(())
}

/// Writes each of the model's choices given over the field it names.
fn set_enum<C: serde::de::DeserializeOwned, M>(p: &Value, key: &str, cmd: &str, field: &mut M, model: impl Fn(C) -> M) -> Result<()> {
    if let Some(v) = opt_enum::<C>(p, key, cmd)? {
        *field = model(v);
    }
    Ok(())
}

/// The most passes a count may ask for; the model's own check bounds them the same.
const MAX_PASS_COUNT: u32 = 1_000;

/// A list of lengths, mm, each a finite number; null clears it. The model checks their order.
fn set_lengths(p: &Value, key: &str, cmd: &str, field: &mut Vec<f64>) -> Result<()> {
    let given: Vec<f64> = match p.get(key) {
        None => return Ok(()),
        Some(Value::Null) => Vec::new(),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("`{key}`: {e}")))?,
    };
    if given.len() > MAX_PASS_COUNT as usize {
        return Err(bad(cmd, format!("`{key}` lists {} depths: at most {MAX_PASS_COUNT}", given.len())));
    }
    *field = given;
    Ok(())
}

/// Writes the list of places given over the one held; null empties it.
fn set_places(p: &Value, key: &str, cmd: &str, field: &mut Vec<CurvePoint>) -> Result<()> {
    let given: Vec<RoutingCurvePoint> = match p.get(key) {
        None => return Ok(()),
        Some(Value::Null) => Vec::new(),
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("`{key}`: {e}")))?,
    };
    *field = given.into_iter().map(|g| CurvePoint { sketch: g.sketch, curve: g.curve, at: g.at }).collect();
    Ok(())
}

/// The kind a field writer was handed was not its own: a programming error, never the caller's.
fn wrong_kind(cmd: &str) -> EngineError {
    EngineError::Internal(cmd.to_string(), "the kind does not match the command".into())
}

pub(crate) fn run_roughing_3d(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, ROUGHING_3D)?;
    toolpath_write(s, p, ROUGHING_3D, Kind::Roughing3d(RoughParams::default()), roughing_3d_fields)
}

pub(crate) fn run_moulding(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, MOULDING)?;
    // The roughing tool: absent, kept; null, none; a design tool, with the job's cutting data.
    let rough: Option<Option<Tool>> = match p.get("rough_tool") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(key)) => {
            let tool = picked_tool(&snapshot(s), key.trim(), &JobPair::of(s), MOULDING)?;
            if !matches!(tool.kind, ToolKind::EndMill | ToolKind::BallNose) {
                return Err(bad(
                    MOULDING,
                    format!("{} is a {}; a molding is roughed with an end mill or a ball nose", tool.name(), tool_kind_name(tool.kind)),
                ));
            }
            Some(Some(tool))
        }
        Some(_) => {
            return Err(bad(MOULDING, "`rough_tool` must be a design tool's id, name or number on the job's machine, or null for no roughing"));
        }
    };
    // The section's sketch must be one of this design's.
    let section = opt_id(p, "section_sketch", MOULDING)?;
    if let Some(id) = section
        && s.model.state().sketch(id).is_none()
    {
        return Err(bad(MOULDING, format!("`section_sketch`: there is no sketch with id {id}")));
    }
    toolpath_write(s, p, MOULDING, Kind::Moulding(MouldingParams::default()), |kind, p, cmd| moulding_fields(kind, p, cmd, rough, section))
}

fn moulding_fields(kind: &mut Kind, p: &Value, cmd: &str, rough: Option<Option<Tool>>, section: Option<u64>) -> Result<()> {
    let Kind::Moulding(params) = kind else { return Err(wrong_kind(cmd)) };
    if let Some(rough) = rough {
        params.rough_tool = rough;
    }
    if section.is_some() {
        params.section_sketch = section;
    }
    // Made or changed here, it needs its section; only a template's comes without one.
    if params.section_sketch.is_none() {
        return Err(bad(cmd, "the molding has no section: pick the sketch its cross-section is drawn in (`section_sketch`)"));
    }
    set_enum(p, "side", cmd, &mut params.side, |v: RoutingMouldingSide| match v {
        RoutingMouldingSide::Outside => MouldingSide::Outside,
        RoutingMouldingSide::Inside => MouldingSide::Inside,
    })?;
    set_num(p, "stepover", cmd, &mut params.stepover)?;
    set_num(p, "allowance", cmd, &mut params.allowance)?;
    set_num(p, "resolution", cmd, &mut params.resolution)?;
    set_num(p, "step", cmd, &mut params.step)?;
    set_num(p, "start_depth", cmd, &mut params.start_depth)
}

pub(crate) fn run_finishing_3d(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, FINISHING_3D)?;
    let fresh = Kind::Finishing3d(FinishParams::default());
    let more = more_tools_given(s, p, "more_tools", FINISHING_3D, fresh.accepts())?;
    toolpath_write(s, p, FINISHING_3D, fresh, |kind, p, cmd| finishing_3d_fields(kind, p, cmd, more))
}

pub(crate) fn run_photo_vcarve(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, PHOTO_VCARVE)?;
    toolpath_write(s, p, PHOTO_VCARVE, Kind::PhotoVcarve(PhotoParams::default()), photo_vcarve_fields)
}

pub(crate) fn run_laser_picture(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, LASER_PICTURE)?;
    toolpath_write(s, p, LASER_PICTURE, Kind::LaserPicture(Default::default()), laser_picture_fields)
}

fn laser_picture_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::LaserPicture(params) = kind else { return Err(wrong_kind(cmd)) };
    place_fields(p, cmd, &mut params.place)?;
    set_num(p, "line_spacing", cmd, &mut params.line_spacing)?;
    set_num(p, "line_angle_deg", cmd, &mut params.line_angle_deg)?;
    set_enum(p, "shading", cmd, &mut params.shading, |v: RoutingPictureShading| match v {
        RoutingPictureShading::Grayscale => PictureShading::Grayscale,
        RoutingPictureShading::Dots => PictureShading::Dots,
        RoutingPictureShading::Pattern => PictureShading::Pattern,
    })?;
    set_num(p, "power_pct", cmd, &mut params.power_pct)?;
    set_num(p, "min_power_pct", cmd, &mut params.min_power_pct)?;
    set_num(p, "feed", cmd, &mut params.feed)?;
    set_num(p, "overscan", cmd, &mut params.overscan)?;
    set_bool(p, "both_ways", cmd, &mut params.both_ways)?;
    set_bool(p, "skip_white", cmd, &mut params.skip_white)
}

/// Where a picture lies, as a call gives it.
fn place_fields(p: &Value, cmd: &str, place: &mut ImagePlace) -> Result<()> {
    set_num(p, "width", cmd, &mut place.width)?;
    set_num(p, "x", cmd, &mut place.x)?;
    set_num(p, "y", cmd, &mut place.y)?;
    set_bool(p, "invert", cmd, &mut place.invert)
}

fn photo_vcarve_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::PhotoVcarve(params) = kind else { return Err(wrong_kind(cmd)) };
    place_fields(p, cmd, &mut params.place)?;
    set_num(p, "line_spacing", cmd, &mut params.line_spacing)?;
    set_num(p, "max_depth", cmd, &mut params.max_depth)?;
    set_num(p, "min_depth", cmd, &mut params.min_depth)?;
    if let Some(v) = opt_enum::<RoutingLineDir>(p, "direction", cmd)? {
        params.direction = match v {
            RoutingLineDir::X => LineDir::X,
            RoutingLineDir::Y => LineDir::Y,
            RoutingLineDir::Angle => LineDir::Angle,
            RoutingLineDir::Follow => LineDir::Follow,
        };
    }
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_num(p, "lift_length", cmd, &mut params.lift_length)?;
    // At an angle, cross-hatched.
    set_num(p, "line_angle_deg", cmd, &mut params.line_angle_deg)?;
    set_bool(p, "cross_hatch", cmd, &mut params.cross_hatch)
}

/// A 3D toolpath's picture placement as the call gives it, written over the toolpath's own (a
/// new one: the defaults). Whether the toolpath has a picture at all is its source's
/// ([`image_fit`]).
fn image_fields(p: &Value, cmd: &str, image: &mut Option<ImageRelief>) -> Result<()> {
    let Some(v) = p.get("image") else { return Ok(()) };
    let given: RoutingImageRelief = serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("`image`: {e}")))?;
    let img = image.get_or_insert_with(ImageRelief::default);
    for (value, field) in
        [(given.width, &mut img.place.width), (given.x, &mut img.place.x), (given.y, &mut img.place.y), (given.depth, &mut img.depth)]
    {
        if let Some(v) = value {
            if !v.is_finite() {
                return Err(bad(cmd, "`image`'s numbers must be finite"));
            }
            *field = v;
        }
    }
    if let Some(invert) = given.invert {
        img.place.invert = invert;
    }
    Ok(())
}

/// A 3D toolpath's picture goes with its source: made from a canvas it has one (the defaults
/// until a call places it), cut from a body it has none, and a placement given for a body is
/// refused rather than kept unused.
fn image_fit(kind: &mut Kind, sources: &[SourceRef], placed: bool, cmd: &str) -> Result<()> {
    let label = kind.label();
    let image = match kind {
        Kind::Roughing3d(p) => &mut p.image,
        Kind::Finishing3d(p) => &mut p.image,
        _ => return Ok(()),
    };
    if sources.iter().any(|s| matches!(s, SourceRef::Canvas { .. })) {
        image.get_or_insert_with(ImageRelief::default);
    } else if placed {
        return Err(bad(cmd, format!("`image` places a canvas's picture; this {label} is cut from a body")));
    } else {
        *image = None;
    }
    Ok(())
}

fn roughing_3d_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::Roughing3d(params) = kind else { return Err(wrong_kind(cmd)) };
    image_fields(p, cmd, &mut params.image)?;
    set_num(p, "allowance", cmd, &mut params.allowance)?;
    set_num(p, "ramp_angle_deg", cmd, &mut params.ramp_angle_deg)?;
    set_enum(p, "boundary", cmd, &mut params.boundary, boundary)?;
    set_num(p, "boundary_offset", cmd, &mut params.boundary_offset)?;
    set_enum(p, "pattern", cmd, &mut params.pattern, rough_pattern)?;
    set_num(p, "raster_angle_deg", cmd, &mut params.raster_angle_deg)?;
    set_enum(p, "edge_pass", cmd, &mut params.edge_pass, edge_pass)?;
    set_enum(p, "depth_order", cmd, &mut params.depth_order, depth_order)?;
    source_fields(p, cmd, &mut params.source)
}

fn finishing_3d_fields(kind: &mut Kind, p: &Value, cmd: &str, more: Option<Vec<Tool>>) -> Result<()> {
    let Kind::Finishing3d(params) = kind else { return Err(wrong_kind(cmd)) };
    if let Some(more) = more {
        params.more_tools = more;
    }
    set_enum(p, "boundary", cmd, &mut params.boundary, boundary)?;
    set_num(p, "boundary_offset", cmd, &mut params.boundary_offset)?;
    set_enum(p, "pattern", cmd, &mut params.pattern, finish_pattern)?;
    set_num(p, "raster_angle_deg", cmd, &mut params.raster_angle_deg)?;
    set_enum(p, "cut_direction", cmd, &mut params.cut_direction, direction)?;
    set_bool(p, "retract", cmd, &mut params.retract)?;
    set_num(p, "least_detail", cmd, &mut params.least_detail)?;
    set_num(p, "rest_offset", cmd, &mut params.rest_offset)?;
    if let Some(v) = opt_enum::<RoutingRasterDir>(p, "direction", cmd)? {
        params.direction = match v {
            RoutingRasterDir::X => RasterDir::X,
            RoutingRasterDir::Y => RasterDir::Y,
            RoutingRasterDir::Xy => RasterDir::Xy,
            RoutingRasterDir::Angle => RasterDir::Angle,
        };
    }
    image_fields(p, cmd, &mut params.image)?;
    set_num(p, "allowance", cmd, &mut params.allowance)?;
    set_num(p, "tolerance", cmd, &mut params.tolerance)?;
    source_fields(p, cmd, &mut params.source)
}

/// How a 3D toolpath places and samples its model.
fn source_fields(p: &Value, cmd: &str, source: &mut ReliefSource) -> Result<()> {
    set_num(p, "scale", cmd, &mut source.scale)?;
    set_num(p, "z_scale", cmd, &mut source.z_scale)?;
    set_num(p, "top_offset", cmd, &mut source.top_offset)?;
    set_num(p, "resolution", cmd, &mut source.resolution)
}

/// A 3D toolpath cuts one body or one canvas's picture, Photo V-carve one picture, and only they
/// cut those: the sources a write gives are refused here when they are not what the kind cuts,
/// before anything is saved. A 3D toolpath whose boundary is a shape names that shape's profiles
/// beside the model; a 2D or V-carve toolpath may name one body beside its sketch sources, the
/// surface it is laid onto.
fn sources_fit(kind: &Kind, sources: &[SourceRef], cmd: &str) -> Result<()> {
    let bodies = sources.iter().filter(|s| matches!(s, SourceRef::Body { .. })).count();
    let canvases = sources.iter().filter(|s| matches!(s, SourceRef::Canvas { .. })).count();
    let shapes = sources.iter().filter(|s| matches!(s, SourceRef::Profiles { .. })).count();
    if kind.boundary() == Some(Boundary::Shape) {
        if shapes == 0 {
            return Err(bad(cmd, "the boundary is a shape: give its closed profiles as `profiles` sources beside the model"));
        }
        if shapes + bodies + canvases != sources.len() || bodies + canvases != 1 {
            return Err(bad(cmd, format!("a {} cuts one body or one canvas, inside the closed profiles given beside it", kind.label())));
        }
        return Ok(());
    }
    match needs(kind) {
        Needs::Model if bodies != 1 || sources.len() != 1 => {
            Err(bad(cmd, format!("a {} cuts one body: give one `body` source, by the body's name", kind.label())))
        }
        // Grooves that follow a drawn line: the canvas, and the line's curves beside it.
        Needs::Image if follows_line(kind) => {
            let curves = sources.iter().filter(|s| matches!(s, SourceRef::Curves { .. })).count();
            if canvases != 1 || curves == 0 || canvases + curves != sources.len() {
                Err(bad(
                    cmd,
                    format!(
                        "a {} whose grooves follow a line cuts one canvas: give one `canvas` source and the line's `curves` beside it",
                        kind.label()
                    ),
                ))
            } else {
                Ok(())
            }
        }
        Needs::Image if canvases != 1 || sources.len() != 1 => {
            Err(bad(cmd, format!("a {} made from a picture cuts one canvas: give one `canvas` source, by the canvas's id", kind.label())))
        }
        Needs::Blank if !sources.is_empty() => Err(bad(cmd, format!("a {} cuts the job's material: it takes no `sources`", kind.label()))),
        Needs::Model | Needs::Image | Needs::Blank => Ok(()),
        _ if bodies > 0 && matches!(kind, Kind::Moulding(_)) => {
            Err(bad(cmd, "a molding runs along sketch lines: give its rails as `profiles` or `curves` sources"))
        }
        // One body beside a 2D or V-carve toolpath's sketch: the surface it is laid onto.
        _ if bodies == 1 && projects(kind) && sources.len() > 1 => Ok(()),
        _ if bodies > 0 && projects(kind) => {
            Err(bad(cmd, format!("a {} is laid onto one body, given beside the sketch sources it cuts", kind.label())))
        }
        _ if bodies > 0 => Err(bad(cmd, format!("a {} cuts sketch geometry; a `body` source is for the 3D toolpaths", kind.label()))),
        _ if canvases > 0 => Err(bad(cmd, format!("a {} cuts sketch geometry; a `canvas` source is for the picture toolpaths", kind.label()))),
        _ => Ok(()),
    }
}

/// A new one takes the largest round that fits the job's blank.
pub(crate) fn run_rounding(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, ROUNDING)?;
    let job = s.doc.routing.as_ref().and_then(|r| r.setup.job.as_ref());
    let fresh = solidcraft_feature_routing::RoundingParams::for_blank(job);
    toolpath_write(s, p, ROUNDING, Kind::Rounding(fresh), rounding_fields)
}

fn rounding_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::Rounding(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "diameter", cmd, &mut params.diameter)?;
    set_num(p, "start_x", cmd, &mut params.start_x)?;
    set_num(p, "length", cmd, &mut params.length)?;
    set_num(p, "allowance", cmd, &mut params.allowance)
}

/// A new one is for the drill head of the job's machine, when it has one.
pub(crate) fn run_drill_bank(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, DRILL_BANK)?;
    let machine = s.doc.routing.as_ref().and_then(|r| r.setup.machine_entry.as_ref());
    let head = machine.and_then(|m| m.drill_bank).map(|b| b.head).unwrap_or_default();
    toolpath_write(s, p, DRILL_BANK, Kind::DrillBank(DrillBankParams { head, ..Default::default() }), drill_bank_fields)
}

fn drill_bank_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::DrillBank(params) = kind else { return Err(wrong_kind(cmd)) };
    let spindles = solidcraft_feature_routing::BANK_SPINDLES;
    if let Some(n) = opt_count(p, "spindles", cmd, *spindles.start(), *spindles.end())? {
        params.head.spindles = n;
    }
    set_num(p, "spacing", cmd, &mut params.head.spacing)?;
    set_enum(p, "direction", cmd, &mut params.head.direction, crate::head_direction)?;
    set_num(p, "depth", cmd, &mut params.depth)?;
    set_num(p, "peck", cmd, &mut params.peck)?;
    set_bool(p, "full_retract", cmd, &mut params.full_retract)?;
    set_num(p, "retract_gap", cmd, &mut params.retract_gap)?;
    set_num(p, "dwell_s", cmd, &mut params.dwell_s)?;
    set_bool(p, "dwell_each_peck", cmd, &mut params.dwell_each_peck)?;
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)
}

fn drill_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::Drill(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "depth", cmd, &mut params.depth)?;
    set_num(p, "peck", cmd, &mut params.peck)?;
    set_bool(p, "full_retract", cmd, &mut params.full_retract)?;
    set_num(p, "retract_gap", cmd, &mut params.retract_gap)?;
    set_num(p, "dwell_s", cmd, &mut params.dwell_s)?;
    set_bool(p, "dwell_each_peck", cmd, &mut params.dwell_each_peck)?;
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)?;
    set_num(p, "min_diameter", cmd, &mut params.min_diameter)?;
    set_num(p, "max_diameter", cmd, &mut params.max_diameter)
}

pub(crate) fn run_keyhole(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, KEYHOLE)?;
    toolpath_write(s, p, KEYHOLE, Kind::KeyholeSlot(Default::default()), keyhole_fields)
}

fn keyhole_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::KeyholeSlot(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "depth", cmd, &mut params.depth)?;
    set_num(p, "length", cmd, &mut params.length)?;
    set_num(p, "angle_deg", cmd, &mut params.angle_deg)?;
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)
}

pub(crate) fn run_drag_knife(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, DRAG_KNIFE)?;
    toolpath_write(s, p, DRAG_KNIFE, Kind::DragKnife(Default::default()), drag_knife_fields)
}

fn drag_knife_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::DragKnife(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "depth", cmd, &mut params.depth)?;
    set_num(p, "swivel_angle_deg", cmd, &mut params.swivel_angle_deg)?;
    set_num(p, "overcut", cmd, &mut params.overcut)?;
    if let Some(v) = opt_count(p, "passes", cmd, 1, solidcore_toolpath::MAX_DRAG_PASSES)? {
        params.passes = v;
    }
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)
}

fn thread_mill_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::ThreadMill(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "pitch", cmd, &mut params.pitch)?;
    set_num(p, "length", cmd, &mut params.length)?;
    set_bool(p, "internal", cmd, &mut params.internal)?;
    set_bool(p, "right_hand", cmd, &mut params.right_hand)?;
    set_num(p, "major_diameter", cmd, &mut params.major_diameter)?;
    set_num(p, "thread_depth", cmd, &mut params.thread_depth)?;
    if let Some(v) = opt_count(p, "radial_passes", cmd, 1, MAX_RADIAL_PASSES)? {
        params.radial_passes = v as usize;
    }
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)?;
    set_num(p, "min_diameter", cmd, &mut params.min_diameter)?;
    set_num(p, "max_diameter", cmd, &mut params.max_diameter)?;
    // The fit, the direction, a multi-point tool and clearing first.
    set_num(p, "fit_allowance", cmd, &mut params.fit_allowance)?;
    if let Some(v) = opt_enum::<RoutingDirection>(p, "direction", cmd)? {
        params.direction = direction(v);
    }
    if let Some(v) = opt_count(p, "tool_points", cmd, 1, MAX_TOOL_POINTS)? {
        params.tool_points = v;
    }
    set_bool(p, "clear_first", cmd, &mut params.clear_first)
}

fn chamfer_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::Chamfer(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)?;
    set_num(p, "width", cmd, &mut params.width)?;
    // The chamfer's later settings.
    set_enum(p, "size_by", cmd, &mut params.size_by, |v: RoutingChamferSize| match v {
        RoutingChamferSize::Width => ChamferSize::Width,
        RoutingChamferSize::Depth => ChamferSize::Depth,
    })?;
    set_num(p, "depth", cmd, &mut params.depth)?;
    set_num(p, "overcut", cmd, &mut params.overcut)?;
    set_enum(p, "line_at", cmd, &mut params.line_at, |v: RoutingChamferLine| match v {
        RoutingChamferLine::Bottom => ChamferLine::Bottom,
        RoutingChamferLine::Top => ChamferLine::Top,
    })?;
    set_num(p, "angle_deg", cmd, &mut params.angle_deg)?;
    if let Some(v) = opt_enum::<RoutingSide>(p, "side", cmd)? {
        params.side = side(v);
    }
    if let Some(v) = opt_enum::<RoutingDirection>(p, "direction", cmd)? {
        params.direction = direction(v);
    }
    set_num(p, "step", cmd, &mut params.step)
}

/// A V-carve's or an inlay's fields: the carve's own, then (an inlay) the inlay's.
fn vcarve_fields(kind: &mut Kind, p: &Value, cmd: &str, clear: ClearingGiven) -> Result<()> {
    let (params, clear_tool) = match kind {
        Kind::Vcarve { params, clear_tool, .. } => {
            set_num(p, "max_depth", cmd, &mut params.max_depth)?;
            set_num(p, "start_depth", cmd, &mut params.start_depth)?;
            set_enum(p, "start_at", cmd, &mut params.start_at, start_at)?;
            set_places(p, "start_points", cmd, &mut params.start_points)?;
            (params, clear_tool)
        }
        Kind::Inlay { inlay, params, clear_tool, part, .. } => {
            set_num(p, "pocket_depth", cmd, &mut inlay.pocket_depth)?;
            set_num(p, "pocket_start_depth", cmd, &mut inlay.pocket_start_depth)?;
            set_num(p, "start_depth", cmd, &mut inlay.start_depth)?;
            set_num(p, "male_depth", cmd, &mut inlay.male_depth)?;
            set_num(p, "margin", cmd, &mut inlay.margin)?;
            set_bool(p, "plug_to_edge", cmd, &mut inlay.plug_to_edge)?;
            if let Some(v) = opt_enum::<RoutingInlayPart>(p, "part", cmd)? {
                *part = inlay_part(v);
            }
            (params, clear_tool)
        }
        _ => return Err(wrong_kind(cmd)),
    };
    if let Some(first) = clear.first {
        // No first clearing tool is no clearing at all: those after it go with it.
        if first.is_none() && clear.more.is_none() {
            params.more_clear_tools.clear();
        }
        *clear_tool = first;
    }
    if let Some(more) = clear.more {
        params.more_clear_tools = more;
    }
    set_enum(p, "clear_style", cmd, &mut params.clear_style, pocket_style)?;
    set_num(p, "clear_angle_deg", cmd, &mut params.clear_angle_deg)?;
    set_enum(p, "clear_direction", cmd, &mut params.clear_direction, direction)?;
    set_num(p, "ramp_distance", cmd, &mut params.ramp_distance)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)?;
    set_num(p, "stepover", cmd, &mut params.stepover)?;
    set_num(p, "stepdown", cmd, &mut params.stepdown)?;
    set_num(p, "floor_ridge", cmd, &mut params.floor_ridge)?;
    set_bool(p, "sharpen_corners", cmd, &mut params.sharpen_corners)?;
    set_num(p, "ramp_angle_deg", cmd, &mut params.ramp_angle_deg)?;
    set_num(p, "step", cmd, &mut params.step)
}

fn inlay_part(v: RoutingInlayPart) -> InlayPart {
    match v {
        RoutingInlayPart::Both => InlayPart::Both,
        RoutingInlayPart::Female => InlayPart::Female,
        RoutingInlayPart::Male => InlayPart::Male,
    }
}

fn prism_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::Prism(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)?;
    set_num(p, "height", cmd, &mut params.height)?;
    if let Some(v) = opt_enum::<RoutingDirection>(p, "direction", cmd)? {
        params.direction = direction(v);
    }
    set_num(p, "step", cmd, &mut params.step)
}

fn quick_engrave_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::QuickEngrave(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)?;
    set_num(p, "depth", cmd, &mut params.depth)?;
    if let Some(v) = opt_enum::<RoutingFill>(p, "fill", cmd)? {
        params.fill = fill(v);
    }
    set_num(p, "fill_stepover", cmd, &mut params.fill_stepover)?;
    set_num(p, "raster_angle_deg", cmd, &mut params.raster_angle_deg)?;
    // Over the pattern more than once, and the nose cone.
    if let Some(n) = p.get("pass_count").filter(|v| !v.is_null()) {
        params.pass_count =
            n.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad(cmd, "`pass_count` must be a whole number from 1 to 50"))?;
    }
    set_bool(p, "nose_cone", cmd, &mut params.nose_cone)?;
    // A spring-loaded diamond scratching with the spindle off.
    set_bool(p, "diamond_drag", cmd, &mut params.diamond_drag)?;
    set_num(p, "drag_pressure", cmd, &mut params.drag_pressure)?;
    set_num(p, "step", cmd, &mut params.step)
}

fn fluting_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::Fluting(params) = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)?;
    set_num(p, "depth", cmd, &mut params.depth)?;
    if let Some(v) = opt_enum::<RoutingFluteRamp>(p, "ramp", cmd)? {
        params.ramp = flute_ramp(v);
    }
    set_num(p, "ramp_length", cmd, &mut params.ramp_length)?;
    // A ramp as a share of its line.
    set_enum(p, "ramp_by", cmd, &mut params.ramp_by, |v: RoutingRampBy| match v {
        RoutingRampBy::Length => RampBy::Length,
        RoutingRampBy::Percent => RampBy::Percent,
    })?;
    set_num(p, "ramp_pct", cmd, &mut params.ramp_pct)?;
    set_bool(p, "smooth", cmd, &mut params.smooth)?;
    set_num(p, "step", cmd, &mut params.step)
}

/// The profile parameters a call gives, written over the kind's (a create's default, an update's
/// held ones). The model's own checks run on the kind before the write ([`toolpath_write`]), so
/// no bound is repeated here: a value the spec refuses is refused with the model's message.
fn profile_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::Profile(params) = kind else {
        return Err(EngineError::Internal(cmd.to_string(), "the kind is not a profile".into()));
    };
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    if let Some(v) = opt_enum::<RoutingCutOrder>(p, "order", cmd)? {
        params.order = Some(cut_order(v));
    }
    set_enum(p, "start_at", cmd, &mut params.start_at, start_at)?;
    set_places(p, "start_points", cmd, &mut params.start_points)?;
    set_enum(p, "lead", cmd, &mut params.lead, lead)?;
    set_num(p, "lead_length", cmd, &mut params.lead_length)?;
    set_num(p, "lead_angle_deg", cmd, &mut params.lead_angle_deg)?;
    set_num(p, "lead_radius", cmd, &mut params.lead_radius)?;
    set_bool(p, "lead_out", cmd, &mut params.lead_out)?;
    set_num(p, "overcut", cmd, &mut params.overcut)?;
    set_bool(p, "final_pass_reversed", cmd, &mut params.final_pass_reversed)?;
    set_bool(p, "sharp_outside_corners", cmd, &mut params.sharp_outside_corners)?;
    set_bool(p, "sharp_inside_corners", cmd, &mut params.sharp_inside_corners)?;
    set_enum(p, "ramp", cmd, &mut params.ramp, ramp_style)?;
    set_num(p, "ramp_distance", cmd, &mut params.ramp_distance)?;
    set_bool(p, "ramp_on_lead", cmd, &mut params.ramp_on_lead)?;
    set_places(p, "tab_points", cmd, &mut params.tab_points)?;
    set_enum(p, "open_side", cmd, &mut params.open_side, open_side)?;
    if let Some(v) = opt_num(p, "depth", cmd)? {
        params.depth = v;
    }
    if let Some(v) = opt_enum::<RoutingSide>(p, "side", cmd)? {
        params.side = side(v);
    }
    if let Some(v) = opt_enum::<RoutingDirection>(p, "direction", cmd)? {
        params.direction = direction(v);
    }
    if let Some(v) = opt_num(p, "allowance", cmd)? {
        params.allowance = v;
    }
    if let Some(v) = opt_num(p, "ramp_angle_deg", cmd)? {
        params.ramp_angle_deg = v;
    }
    if let Some(v) = opt_count(p, "tabs", cmd, 0, MAX_TABS)? {
        params.tabs = v as usize;
    }
    if let Some(v) = opt_num(p, "tab_spacing", cmd)? {
        params.tab_spacing = v;
    }
    if let Some(v) = opt_enum::<RoutingTabShape>(p, "tab_shape", cmd)? {
        params.tab_shape = tab_shape(v);
    }
    if let Some(v) = opt_bool(p, "tab_avoid_corners", cmd)? {
        params.tab_avoid_corners = v;
    }
    if let Some(v) = opt_num(p, "tab_length", cmd)? {
        params.tab_length = v;
    }
    if let Some(v) = opt_num(p, "tab_thickness", cmd)? {
        params.tab_thickness = v;
    }
    if let Some(v) = opt_num(p, "final_pass", cmd)? {
        params.final_pass = v;
    }
    set_enum(p, "passes", cmd, &mut params.passes, passes_by)?;
    if let Some(v) = opt_count(p, "pass_count", cmd, 1, MAX_PASS_COUNT)? {
        params.pass_count = v;
    }
    set_num(p, "last_pass", cmd, &mut params.last_pass)?;
    set_lengths(p, "pass_depths", cmd, &mut params.pass_depths)?;
    if let Some(v) = opt_num(p, "step", cmd)? {
        params.step = v;
    }
    Ok(())
}

/// The laser parameters a call gives, written over the kind's (a create's default, an update's
/// held ones). The model's own checks run on the kind before the write ([`toolpath_write`]), so
/// no bound is repeated here: a value the spec refuses is refused with the model's message, and
/// the tool's kind ("the tool must be a laser") with [`check`]'s.
fn laser_profile_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::LaserProfile(params) = kind else {
        return Err(EngineError::Internal(cmd.to_string(), "the kind is not a laser profile".into()));
    };
    if let Some(v) = opt_enum::<RoutingSide>(p, "side", cmd)? {
        params.side = side(v);
    }
    if let Some(v) = opt_num(p, "allowance", cmd)? {
        params.allowance = v;
    }
    if let Some(v) = opt_enum::<RoutingPassOrder>(p, "order", cmd)? {
        params.order = pass_order(v);
    }
    if let Some(v) = opt_count(p, "bridges", cmd, 0, MAX_BRIDGES)? {
        params.bridges = v as usize;
    }
    if let Some(v) = opt_num(p, "bridge_spacing", cmd)? {
        params.bridge_spacing = v;
    }
    if let Some(v) = opt_num(p, "bridge_length", cmd)? {
        params.bridge_length = v;
    }
    if let Some(v) = opt_bool(p, "bridge_avoid_corners", cmd)? {
        params.bridge_avoid_corners = v;
    }
    if let Some(v) = opt_num(p, "step", cmd)? {
        params.step = v;
    }
    set_enum(p, "lead", cmd, &mut params.lead, lead)?;
    set_num(p, "lead_length", cmd, &mut params.lead_length)?;
    set_num(p, "lead_angle_deg", cmd, &mut params.lead_angle_deg)?;
    set_num(p, "lead_radius", cmd, &mut params.lead_radius)?;
    set_bool(p, "lead_out", cmd, &mut params.lead_out)?;
    set_num(p, "overcut", cmd, &mut params.overcut)?;
    set_num(p, "power_pct", cmd, &mut params.power_pct)?;
    set_num(p, "feed", cmd, &mut params.feed)?;
    // A hatch or cross-hatch fill, its overscan, and the repeats.
    set_enum(p, "fill", cmd, &mut params.fill, |v: RoutingLaserFill| match v {
        RoutingLaserFill::None => LaserFill::None,
        RoutingLaserFill::Hatch => LaserFill::Hatch,
        RoutingLaserFill::CrossHatch => LaserFill::CrossHatch,
    })?;
    set_num(p, "fill_spacing", cmd, &mut params.fill_spacing)?;
    set_num(p, "fill_angle_deg", cmd, &mut params.fill_angle_deg)?;
    set_bool(p, "fill_only", cmd, &mut params.fill_only)?;
    set_num(p, "overscan", cmd, &mut params.overscan)?;
    // Where each closed cut starts; nearest the tool and places picked are refused by the
    // operation's own check.
    set_enum(p, "start_at", cmd, &mut params.start_at, start_at)?;
    if let Some(v) = opt_count(p, "repeats", cmd, 1, MAX_LASER_REPEATS)? {
        params.repeats = v;
    }
    Ok(())
}

/// The most times a laser toolpath may be gone over (solidcore's `MAX_REPEATS`).
const MAX_LASER_REPEATS: u32 = 100;

/// The pocket parameters a call gives, written over the kind's.
fn pocket_fields(kind: &mut Kind, p: &Value, cmd: &str, more: Option<Vec<Tool>>) -> Result<()> {
    let (Kind::Pocket(params) | Kind::StraightInlay { pocket: params, .. }) = kind else {
        return Err(EngineError::Internal(cmd.to_string(), "the kind is not a pocket".into()));
    };
    if let Some(more) = more {
        params.more_tools = more;
    }
    set_num(p, "start_depth", cmd, &mut params.start_depth)?;
    set_enum(p, "edge_pass", cmd, &mut params.edge_pass, edge_pass)?;
    set_num(p, "ramp_distance", cmd, &mut params.ramp_distance)?;
    set_enum(p, "order", cmd, &mut params.order, cut_order)?;
    if let Some(v) = opt_num(p, "depth", cmd)? {
        params.depth = v;
    }
    if let Some(v) = opt_enum::<RoutingPocketStyle>(p, "style", cmd)? {
        params.style = pocket_style(v);
    }
    if let Some(v) = opt_enum::<RoutingDirection>(p, "direction", cmd)? {
        params.direction = direction(v);
    }
    if let Some(v) = opt_num(p, "raster_angle_deg", cmd)? {
        params.raster_angle_deg = v;
    }
    if let Some(v) = opt_num(p, "allowance", cmd)? {
        params.allowance = v;
    }
    if let Some(v) = opt_num(p, "ramp_angle_deg", cmd)? {
        params.ramp_angle_deg = v;
    }
    if let Some(v) = opt_num(p, "final_pass", cmd)? {
        params.final_pass = v;
    }
    set_enum(p, "passes", cmd, &mut params.passes, passes_by)?;
    if let Some(v) = opt_count(p, "pass_count", cmd, 1, MAX_PASS_COUNT)? {
        params.pass_count = v;
    }
    set_num(p, "last_pass", cmd, &mut params.last_pass)?;
    set_lengths(p, "pass_depths", cmd, &mut params.pass_depths)?;
    if let Some(v) = opt_num(p, "step", cmd)? {
        params.step = v;
    }
    Ok(())
}

/// A straight inlay's fields: its pocket's, as a pocket takes them, then the inlay's own.
fn straight_inlay_fields(kind: &mut Kind, p: &Value, cmd: &str, more: Option<Vec<Tool>>) -> Result<()> {
    pocket_fields(kind, p, cmd, more)?;
    let Kind::StraightInlay { inlay, part, .. } = kind else { return Err(wrong_kind(cmd)) };
    set_num(p, "clearance", cmd, &mut inlay.clearance)?;
    set_num(p, "plug_height", cmd, &mut inlay.plug_height)?;
    set_num(p, "margin", cmd, &mut inlay.margin)?;
    set_bool(p, "plug_to_edge", cmd, &mut inlay.plug_to_edge)?;
    if let Some(v) = opt_enum::<RoutingInlayPart>(p, "part", cmd)? {
        *part = inlay_part(v);
    }
    Ok(())
}

/// One toolpath created or updated: `id` given picks the one to update, absent creates. Everything
/// is parsed and checked before the write — the sources' bounds and statuses, the tool's clash and
/// the kind's acceptance of it, the name's room, the model's own parameter checks — so any refusal
/// leaves the design byte-identical and opens no routing section a design did not have.
fn toolpath_write(s: &mut Session, p: &Value, cmd: &str, fresh: Kind, fields: impl FnOnce(&mut Kind, &Value, &str) -> Result<()>) -> Result<Value> {
    let id = opt_id(p, "id", cmd)?;
    let updating = id.is_some();

    // The tool: given, it is the design's tool under its id, name or number on the job's machine,
    // copied into the toolpath with the job's cutting data; required on create.
    let tools = snapshot(s);
    let pair = JobPair::of(s);
    let tool_given = opt_str(p, "tool", cmd)?;
    let picked: Option<Tool> = match &tool_given {
        Some(key) => Some(picked_tool(&tools, key.trim(), &pair, cmd)?),
        None if !updating => {
            return Err(bad(cmd, "`tool` is required: a design tool's id, name or number on the job's machine"));
        }
        None => None,
    };

    // The sources: given, they replace the toolpath's; required on create.
    let sources: Option<Vec<SourceRef>> = match p.get("sources") {
        None | Some(Value::Null) if needs(&fresh) == Needs::Blank => Some(Vec::new()),
        None | Some(Value::Null) => None,
        Some(v) => {
            // Parsed through the contract's source type, which refuses fields the model would
            // silently drop: a typo (`loop` for `loops`) is a refusal, not a source that cuts
            // something else than asked.
            let parsed: Vec<SourceRef> = serde_json::from_value::<Vec<RoutingSourceRef>>(v.clone())
                .map_err(|e| bad(cmd, format!("`sources`: {e}")))?
                .iter()
                .map(|r| source_model(r).map_err(|why| bad(cmd, format!("`sources`: {why}"))))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            if parsed.is_empty() {
                return Err(bad(cmd, "`sources` must name at least one source"));
            }
            for source in &parsed {
                source.validate().map_err(|e| bad(cmd, e.0))?;
            }
            Some(parsed)
        }
    };

    let routing = s.doc.routing.clone().unwrap_or_default();
    let existing = match id {
        Some(id) => Some(
            routing.job.toolpaths.iter().find(|t| t.id == ToolpathId(id)).cloned().ok_or_else(|| bad(cmd, format!("no toolpath with id {id}")))?,
        ),
        None => None,
    };

    // The kind: a create's defaults or the held one, the given parameters over it, the picked tool
    // in its place. A call may only write the kind it is: a pocket toolpath is not a profile with
    // other parameters.
    let mut kind = match (&existing, fresh) {
        (None, fresh) => fresh,
        (Some(t), fresh) => {
            let held = t.kind.clone();
            if std::mem::discriminant(&held) != std::mem::discriminant(&fresh) {
                return Err(bad(cmd, format!("toolpath `{}` is a {}, not a {}", t.name, held.label(), fresh.label())));
            }
            held
        }
    };
    fields(&mut kind, p, cmd)?;
    // A finishing pocket cuts the shapes of the pocket it finishes, on its side, with its copies:
    // it holds none of its own. One made an ordinary pocket again needs its own.
    let finishing = matches!(&kind, Kind::Pocket(params) if params.rest_from.is_some());
    let held_sources = existing.as_ref().map(|t| t.sources.as_slice()).unwrap_or_default();
    let sources = if finishing {
        for key in ["sources", "material_side", "copies"] {
            if p.get(key).is_some_and(|v| !v.is_null()) {
                return Err(bad(
                    cmd,
                    format!("a finishing pocket takes no `{key}`: it cuts the shapes of the pocket it finishes (`rest_from`), as that one does"),
                ));
            }
        }
        Some(Vec::new())
    } else if sources.is_none() && held_sources.is_empty() && needs(&kind) != Needs::Blank {
        return Err(bad(cmd, "`sources` is required: what the toolpath cuts, by persistent reference"));
    } else {
        sources
    };
    image_fit(&mut kind, sources.as_deref().unwrap_or(held_sources), p.get("image").is_some(), cmd)?;
    if let Some(tool) = picked {
        if !kind.accepts().contains(&tool.kind) {
            let names: Vec<&str> = kind.accepts().iter().map(|k| tool_kind_name(*k)).collect();
            return Err(bad(cmd, format!("{} is a {}; {} needs {}", tool.name(), tool_kind_name(tool.kind), kind.label(), names.join(" or "))));
        }
        *kind.tool_mut() = tool;
    }

    // The model's own checks on the parameters and the tool, before anything is saved.
    check(&kind).map_err(|e| bad(cmd, e.0))?;

    // The side: given, 1 or 2; absent, the toolpath's own (a create: side 1).
    let side = match p.get("material_side") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_u64() {
            Some(1) => Some(JobSide::One),
            Some(2) => Some(JobSide::Two),
            _ => return Err(bad(cmd, "`material_side` must be 1 or 2: the face of the material the toolpath cuts")),
        },
    };

    // The copies: what is given over the toolpath's own.
    let copies = copies_given(p, existing.as_ref().and_then(|t| t.copies), cmd)?;
    if let Some(copies) = &copies {
        copies.check(&kind).map_err(|e| bad(cmd, e.0))?;
    }

    // The name: given, it is this toolpath's alone; absent, a fresh one of the kind's label.
    let name_given = opt_str(p, "name", cmd)?;
    let name = match name_given {
        Some(n) => Some(checked_name(n.trim(), &routing.job, existing.as_ref().map(|t| t.id), cmd)?),
        None if updating => None,
        None => Some(routing.job.fresh_name(kind.label())),
    };

    // The sources' statuses: every one found, the way the list's rule is — a lost or ambiguous
    // source is refused here, never computed from a guess — and of the kind the toolpath cuts.
    if let Some(sources) = sources.as_ref().filter(|_| !finishing) {
        sources_fit(&kind, sources, cmd)?;
        check_found(s, sources, cmd)?;
    } else if p.get("boundary").is_some() && kind.boundary() == Some(Boundary::Shape) {
        // The boundary became a shape: the held sources must name one.
        sources_fit(&kind, held_sources, cmd)?;
    }

    // The job's room for a new toolpath and the counter's next value, both read and checked before
    // the write begins: a refusal leaves the design untouched, not leaning on the engine's rollback
    // of a half-made change.
    let (new_id, next_id) = match id {
        Some(id) => (ToolpathId(id), s.doc.next_id),
        None => {
            if routing.job.toolpaths.len() >= MAX_TOOLPATHS {
                return Err(bad(cmd, format!("the job already has {MAX_TOOLPATHS} toolpaths, the most it keeps")));
            }
            let fresh = s.doc.next_id;
            let next = fresh.checked_add(1).ok_or_else(|| bad(cmd, "the design's identifier space is exhausted"))?;
            (ToolpathId(fresh), next)
        }
    };

    let existing_name = existing.as_ref().map(|t| t.name.clone());
    let existing_sources = existing.as_ref().map(|t| t.sources.clone());
    let existing_inputs = existing.as_ref().and_then(|t| t.inputs.clone());
    let def = ToolpathDef {
        // An update keeps whether the toolpath is on; a create is on.
        enabled: existing.as_ref().is_none_or(|t| t.enabled),
        side: if finishing { JobSide::One } else { side.or(existing.as_ref().map(|t| t.side)).unwrap_or_default() },
        copies: if finishing { None } else { copies },
        id: new_id,
        name: name.or(existing_name).unwrap_or_default(),
        sources: sources.or(existing_sources).unwrap_or_default(),
        // A create has no fingerprint (never computed); an update keeps the one it was last
        // computed from, and the state it reports then says whether it still matches.
        inputs: existing_inputs,
        kind,
    };
    // The pockets it finishes are ahead of it, and those that finish it stay after it.
    let mut job = routing.job.clone();
    job.upsert(def.clone());
    if let Some(first) = def.kind.rest_from() {
        job.finishes_after(def.id, first).map_err(|why| bad(cmd, format!("{}: {why}", def.name)))?;
        if let Some(m) = job.merge_of(def.id) {
            return Err(bad(
                cmd,
                format!(
                    "{} is merged, in {}: take it out first (routing.toolpath.unmerge), as a finishing pocket is cut on its own",
                    def.name, m.name
                ),
            ));
        }
    }

    // The write: one undo step, the id from the design's shared counter.
    let doc = Arc::make_mut(&mut s.doc);
    let routing = doc.routing.get_or_insert_with(RoutingJob::default);
    if !updating {
        doc.next_id = next_id;
    }
    routing.job = job;
    let entry = entry_of(s, &def, cmd)?;
    value_of(&ToolpathSaved { toolpath: entry }, cmd)
}

/// The copies a call leaves the toolpath with: `copies`'s fields over the `held` ones, and none when
/// they come to the original alone.
fn copies_given(p: &Value, held: Option<Copies>, cmd: &str) -> Result<Option<Copies>> {
    let Some(given) = p.get("copies").filter(|v| !v.is_null()) else { return Ok(held) };
    let given: RoutingCopiesParams = serde_json::from_value(given.clone()).map_err(|e| bad(cmd, format!("`copies`: {e}")))?;
    let held = held.unwrap_or(Copies::ONE);
    let copies = Copies {
        columns: given.columns.unwrap_or(held.columns),
        rows: given.rows.unwrap_or(held.rows),
        spacing_x: given.spacing_x.unwrap_or(held.spacing_x),
        spacing_y: given.spacing_y.unwrap_or(held.spacing_y),
    };
    Ok(copies.some())
}

/// The toolpath's copies as `routing.list` gives them.
pub(crate) fn copies_of(tp: &ToolpathDef) -> Option<RoutingCopies> {
    tp.copies.map(|c| RoutingCopies { columns: c.columns, rows: c.rows, spacing_x: c.spacing_x, spacing_y: c.spacing_y })
}

/// The toolpath `paths` computes, as its `toolpath` parameter gave it: a whole number is its id; a
/// string is its id first, then its name, so a toolpath named "7" never shadows toolpath 7.
enum ToolpathKey {
    Id(u64),
    Text(String),
}

/// The toolpath `key` names among `all`: a whole number is its id; a string is its id first, then
/// its name in any case. A key naming none is refused with the job's names, capped.
pub(crate) fn find_toolpath<'a>(all: &'a [ToolpathDef], key: &Value, cmd: &str) -> Result<&'a ToolpathDef> {
    let key = match key {
        Value::Null => return Err(bad(cmd, "`toolpath` is required: its id or name")),
        Value::Number(n) => ToolpathKey::Id(n.as_u64().ok_or_else(|| bad(cmd, "`toolpath` must be a whole number or a name"))?),
        Value::String(s) if !s.trim().is_empty() => ToolpathKey::Text(s.trim().to_string()),
        Value::String(_) => return Err(bad(cmd, "`toolpath` is required: its id or name")),
        _ => return Err(bad(cmd, "`toolpath` must be a whole number (its id) or a string (its id or name)")),
    };
    let shown_key = match &key {
        ToolpathKey::Id(id) => id.to_string(),
        ToolpathKey::Text(s) => s.clone(),
    };
    match &key {
        ToolpathKey::Id(id) => all.iter().find(|t| t.id == ToolpathId(*id)),
        ToolpathKey::Text(s) => all.iter().find(|t| t.id.0.to_string() == *s).or_else(|| all.iter().find(|t| t.name.trim().eq_ignore_ascii_case(s))),
    }
    .ok_or_else(|| {
        let names: Vec<&str> = all.iter().map(|t| t.name.as_str()).collect();
        if names.is_empty() {
            bad(cmd, format!("no toolpath `{shown_key}`: the job has no toolpaths yet"))
        } else {
            // The list is capped as the tool commands' lists are: a job at the most it keeps would
            // otherwise join every name into the refusal.
            let more = names.len().saturating_sub(NAMED_IN_ERRORS);
            let shown = names.iter().take(NAMED_IN_ERRORS).copied().collect::<Vec<_>>().join(", ");
            let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
            bad(cmd, format!("no toolpath `{shown_key}`; its toolpaths: {shown}{tail}"))
        }
    })
}

/// `routing.toolpath.select`: shapes picked by a filter, not one by one.
pub(crate) const SELECT: &str = "routing.toolpath.select";
/// `routing.template.save`: toolpaths as a template another design can load.
pub(crate) const TEMPLATE_SAVE: &str = "routing.template.save";
/// `routing.template.load`: a template's toolpaths made in this design.
pub(crate) const TEMPLATE_LOAD: &str = "routing.template.load";
/// What a template says it is, and the one version there is.
const TEMPLATE_FORMAT: &str = "solidcraft-routing-template";
const TEMPLATE_VERSION: u64 = 1;

/// `routing.toolpath.select`: the shapes of the sketches named (every sketch flat on the material
/// otherwise; a sketch is what a layer is elsewhere), closed, open or both, whose box seen from
/// above has its longer side in the size range, as the sources a toolpath takes: each sketch's
/// closed shapes as a `profiles` source picking them, its open curves (each on its own, those
/// bounding no closed shape) as a `curves` source, and more of either past what one may pick.
/// Read-only.
pub(crate) fn run_select(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, SELECT)?;
    let (closed, open) = match opt_str(p, "shapes", SELECT)?.as_deref() {
        None | Some("any") => (true, true),
        Some("closed") => (true, false),
        Some("open") => (false, true),
        Some(other) => return Err(bad(SELECT, format!("`shapes` is closed, open or any, not `{other}`"))),
    };
    let min = opt_num(p, "min_size", SELECT)?.unwrap_or(0.0);
    let max = opt_num(p, "max_size", SELECT)?.unwrap_or(0.0);
    if !(min >= 0.0 && max >= 0.0 && min.is_finite() && max.is_finite()) {
        return Err(bad(SELECT, "`min_size` and `max_size` are mm, 0 or more (0: no limit)"));
    }
    let fits = |size: f64| size >= min - 1e-9 && (max <= 0.0 || size <= max + 1e-9);
    let model = s.model.state();
    let wanted: Option<Vec<u64>> = match p.get("sketches") {
        None | Some(Value::Null) => None,
        Some(v) => Some(serde_json::from_value(v.clone()).map_err(|_| bad(SELECT, "`sketches` is a list of sketch feature ids"))?),
    };
    let sketches: Vec<&solidcraft_doc::SolvedSketch> = match &wanted {
        None => model.sketches.iter().map(|ss| &**ss).filter(|ss| OnTop::of(&ss.plane).is_some()).collect(),
        Some(ids) => {
            ids.iter().map(|id| model.sketch(*id).ok_or_else(|| bad(SELECT, format!("no sketch feature {id}")))).collect::<Result<Vec<_>>>()?
        }
    };
    // The longer side of the box round some segments, seen from above.
    let size_of = |top: &OnTop, segs: &[cad_values::Seg2]| {
        let size = top.bounds(segs).size();
        size.x.max(size.y)
    };
    let mut sources = Vec::new();
    let mut shapes = 0usize;
    for ss in sketches {
        let Some(top) = OnTop::of(&ss.plane) else {
            return Err(bad(SELECT, format!("sketch '{}' is not parallel to the material's top: a router cuts from above", ss.name)));
        };
        if closed {
            let picked: Vec<usize> =
                ss.profiles.iter().enumerate().filter(|(_, pr)| fits(size_of(&top, &pr.region.outer.segs))).map(|(i, _)| i).collect();
            shapes += picked.len();
            sources.extend(profile_sources(ss, &picked).into_iter().map(|source| json!(source)));
        }
        if open {
            let bounding: BTreeSet<&str> =
                ss.profiles.iter().flat_map(|pr| pr.outer_curves.iter().chain(pr.hole_curves.iter().flatten())).map(String::as_str).collect();
            let curves: Vec<String> = ss
                .sketch
                .curves
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.construction && !bounding.contains(c.id.as_str()))
                .filter(|(ci, _)| fits(size_of(&top, &ss.sketch.segs(*ci))))
                .map(|(_, c)| c.id.clone())
                .collect();
            shapes += curves.len();
            sources.extend(curves.chunks(MAX_CURVES_PER_LOOP).map(|lot| json!({"type": "curves", "sketch": ss.feature, "curves": lot})));
        }
    }
    Ok(json!({"sources": sources, "shapes": shapes}))
}

/// `routing.template.save`: the toolpaths named (every toolpath otherwise), in the job's order, as
/// a template: each one's name, side and settings with its tools, and nothing of this design's
/// own: no sources, and no places picked on its curves. Read-only.
pub(crate) fn run_template_save(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, TEMPLATE_SAVE)?;
    let Some(routing) = s.doc.routing.as_ref() else {
        return Err(bad(TEMPLATE_SAVE, "the design has no routing job yet: no toolpaths to save"));
    };
    let all = &routing.job.toolpaths;
    let picked: Vec<&ToolpathDef> = match p.get("toolpaths") {
        None | Some(Value::Null) => all.iter().collect(),
        Some(Value::Array(keys)) => keys.iter().map(|k| find_toolpath(all, k, TEMPLATE_SAVE)).collect::<Result<Vec<_>>>()?,
        Some(_) => return Err(bad(TEMPLATE_SAVE, "`toolpaths` is a list of toolpath ids or names")),
    };
    if picked.is_empty() {
        return Err(bad(TEMPLATE_SAVE, "the job has no toolpaths to save"));
    }
    let mut toolpaths = Vec::new();
    for (k, tp) in picked.iter().enumerate() {
        let mut kind = tp.kind.clone();
        kind.drop_places();
        // A finishing pocket names the pocket it finishes by its place among the template's
        // toolpaths: the ids are this design's, and a loaded template's are new.
        let finishes = match kind.rest_from() {
            None => None,
            Some(first) => match picked[..k].iter().position(|t| t.id == first) {
                Some(j) => Some(j),
                None => {
                    let name = all.iter().find(|t| t.id == first).map_or("a pocket that is gone", |t| t.name.as_str());
                    return Err(bad(TEMPLATE_SAVE, format!("{} finishes {name}: save that in the template too, ahead of it", tp.name)));
                }
            },
        };
        if let Kind::Pocket(p) = &mut kind {
            p.rest_from = None;
        }
        let kind = serde_json::to_value(&kind).map_err(|e| bad(TEMPLATE_SAVE, format!("{}: {e}", tp.name)))?;
        let side = if tp.side == JobSide::Two { 2 } else { 1 };
        let mut entry = json!({"name": tp.name, "material_side": side, "kind": kind});
        if let Some(j) = finishes {
            entry["finishes"] = json!(j);
        }
        if let Some(copies) = &tp.copies {
            entry["copies"] = json!(copies);
        }
        toolpaths.push(entry);
    }
    Ok(json!({"template": {"format": TEMPLATE_FORMAT, "version": TEMPLATE_VERSION, "toolpaths": toolpaths}}))
}

/// `routing.template.load`: every toolpath of a template made in this design on the `sources`
/// given, in one undo step, or none. Each tool is this design's tool the template's came from
/// (its library entry, else its name), with the job's cutting data; a template naming a tool the
/// design lacks is refused with the tools to add. A name the job has already is made fresh.
pub(crate) fn run_template_load(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = TEMPLATE_LOAD;
    reject_unknown_fields(p, cmd)?;
    let template = p.get("template").ok_or_else(|| bad(cmd, "`template` is required: what routing.template.save gave"))?;
    if template.get("format").and_then(Value::as_str) != Some(TEMPLATE_FORMAT) {
        return Err(bad(cmd, "`template` is not a toolpath template: routing.template.save makes one"));
    }
    if template.get("version").and_then(Value::as_u64) != Some(TEMPLATE_VERSION) {
        return Err(bad(cmd, format!("this template is a version this release does not read (it reads version {TEMPLATE_VERSION})")));
    }
    let entries = template.get("toolpaths").and_then(Value::as_array).filter(|t| !t.is_empty());
    let entries = entries.ok_or_else(|| bad(cmd, "the template has no toolpaths"))?;
    let sources: Vec<SourceRef> = match p.get("sources") {
        Some(v) => serde_json::from_value::<Vec<RoutingSourceRef>>(v.clone())
            .map_err(|e| bad(cmd, format!("`sources`: {e}")))?
            .iter()
            .map(|r| source_model(r).map_err(|why| bad(cmd, format!("`sources`: {why}"))))
            .collect::<Result<Vec<_>>>()?,
        None => Vec::new(),
    };
    for source in &sources {
        source.validate().map_err(|e| bad(cmd, format!("`sources`: {}", e.0)))?;
    }
    check_found(s, &sources, cmd)?;
    let tools = snapshot(s);
    let pair = JobPair::of(s);
    let mut job = s.doc.routing.as_ref().map(|r| r.job.clone()).unwrap_or_default();
    if job.toolpaths.len().saturating_add(entries.len()) > MAX_TOOLPATHS {
        return Err(bad(cmd, format!("the job keeps at most {MAX_TOOLPATHS} toolpaths: this template's would be more")));
    }
    let mut next = s.doc.next_id;
    let mut made = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    // Each entry's new id and whether it is a pocket, for a finishing pocket's `finishes`, which
    // names an earlier pocket entry.
    let mut ids: Vec<(ToolpathId, bool)> = Vec::new();
    for entry in entries {
        let name = entry.get("name").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let mut kind: Kind = serde_json::from_value(entry.get("kind").cloned().unwrap_or(Value::Null))
            .map_err(|e| bad(cmd, format!("the template's toolpath `{name}`: {e}")))?;
        kind.drop_places();
        let id = ToolpathId(next);
        next = next.checked_add(1).ok_or_else(|| bad(cmd, "the design's identifier space is exhausted"))?;
        let ahead = ids.len();
        ids.push((id, matches!(kind, Kind::Pocket(_))));
        match (entry.get("finishes"), &mut kind) {
            (None | Some(Value::Null), Kind::Pocket(p)) => p.rest_from = None,
            (None | Some(Value::Null), _) => {}
            (Some(j), Kind::Pocket(p)) => {
                let earlier = j.as_u64().and_then(|j| usize::try_from(j).ok()).filter(|j| *j < ahead).and_then(|j| ids.get(j));
                let Some((earlier, true)) = earlier.copied() else {
                    return Err(bad(cmd, format!("the template's toolpath `{name}` finishes a toolpath that is not a pocket ahead of it")));
                };
                p.rest_from = Some(earlier);
            }
            (Some(_), _) => return Err(bad(cmd, format!("the template's toolpath `{name}` finishes another, and only a pocket does"))),
        }
        let finishing = kind.rest_from().is_some();
        for tool in kind.tools_mut() {
            // By the tool's id first: in the design the template came from, a tool renamed since is
            // still that tool, and another given its old name is not. Another design's tools have
            // ids of their own, so there, and for a tool with no id, it goes by the library entry's
            // name, else the tool's own.
            let key = tool.library_name.clone().unwrap_or_else(|| tool.name());
            let by_id = tool.tool_id.as_deref().and_then(|id| tools.find(id, pair.machine()).filter(|t| t.id == id));
            match by_id.or_else(|| tools.find(&key, pair.machine())) {
                Some(found) => {
                    let now = found.tool_for(&pair.cut, pair.machine());
                    // The design's tool cuts, in whatever shape: said, never taken without a word.
                    if let Some(how) = what_changed(tool, &now) {
                        warnings
                            .push(format!("the design's {} is not the shape the template's toolpath `{name}` was made with: it {how}", now.name()));
                    }
                    *tool = now;
                }
                None => missing.push(key),
            }
        }
        if !missing.is_empty() {
            continue;
        }
        tools_fit(&kind).map_err(|e| bad(cmd, format!("the template's toolpath `{name}`: {e}")))?;
        // One that cuts the job's material takes none of the picks, and a finishing pocket cuts
        // those of the pocket it finishes, on its side, with its copies.
        let sources = if needs(&kind) == Needs::Blank || finishing { Vec::new() } else { sources.clone() };
        if sources.is_empty() && needs(&kind) != Needs::Blank && !finishing {
            return Err(bad(cmd, "`sources` is required: name at least one source for the template's toolpaths to cut"));
        }
        if !finishing {
            sources_fit(&kind, &sources, cmd)?;
        }
        let side = match entry.get("material_side").and_then(Value::as_u64) {
            _ if finishing => JobSide::One,
            None | Some(1) => JobSide::One,
            Some(2) => JobSide::Two,
            Some(_) => return Err(bad(cmd, format!("the template's toolpath `{name}`: its side is 1 or 2"))),
        };
        let copies = if finishing { None } else { copies_given(entry, None, cmd)? };
        if let Some(copies) = &copies {
            copies.check(&kind).map_err(|e| bad(cmd, format!("the template's toolpath `{name}`: {}", e.0)))?;
        }
        let taken = job.toolpaths.iter().any(|t| t.name.trim().eq_ignore_ascii_case(&name));
        let name = if name.is_empty() {
            job.fresh_name(kind.label())
        } else if taken {
            job.fresh_name(&name)
        } else {
            checked_name(&name, &job, None, cmd)?
        };
        let def = ToolpathDef { enabled: true, side, copies, id, name, sources, inputs: None, kind };
        job.upsert(def.clone());
        made.push(def);
    }
    if !missing.is_empty() {
        missing.sort();
        missing.dedup();
        return Err(bad(cmd, format!("the design has none of these tools the template uses: {}; add them first", missing.join(", "))));
    }
    // The write: one undo step.
    let doc = Arc::make_mut(&mut s.doc);
    doc.next_id = next;
    doc.routing.get_or_insert_with(RoutingJob::default).job = job;
    let entries = made.iter().map(|def| entry_of(s, def, cmd)).collect::<Result<Vec<_>>>()?;
    value_of(&TemplateLoaded { toolpaths: entries, warnings }, cmd)
}

/// `routing.toolpath.paths`: the toolpath's operations computed now from its sources as the
/// design holds them. Read-only: nothing is saved, the design is unchanged after the call.
pub(crate) fn run_paths(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, PATHS)?;
    let Some(routing) = s.doc.routing.as_ref() else {
        return Err(bad(PATHS, "the design has no routing job yet: no toolpath to compute"));
    };
    let key = p.get("toolpath").cloned().unwrap_or(Value::Null);
    let tp = &routing.cut_of(find_toolpath(&routing.job.toolpaths, &key, PATHS)?, &routing.setup);

    check_found(s, &tp.sources, PATHS)?;
    // A kept result from these very inputs answers without computing (an undo back to it, a
    // regeneration that adopted it); a new one is kept for the next call.
    let model = s.model.state();
    let placed = shown_setup(&model, &s.doc.canvases, &routing.setup, &routing.job, &s.hidden_body_names());
    let inputs = fingerprint(&model, &s.doc.canvases, &placed, tp).ok();
    let kept = inputs.as_ref().and_then(|f| s.routing_paths.get(tp.id, f));
    let fresh = kept.is_none();
    let ops: Arc<Vec<Op>> = match kept {
        Some(ops) => ops,
        None => {
            s.routing_paths.counted();
            Arc::new(computed(s, tp, PATHS)?)
        }
    };

    // The last line of defence: the bounds in `compute::check` and the work budget in `compute`
    // keep ordinary jobs far below this, and a result past it would be tens of megabytes of JSON in
    // one synchronous call, so it is refused rather than serialised.
    let moves: usize = ops.iter().map(|o| o.toolpath.passes.iter().map(|pass| pass.moves.len()).sum::<usize>()).sum();
    if moves > MAX_REPORTED_MOVES {
        return Err(bad(
            PATHS,
            format!(
                "the toolpath computes {moves} moves, more than the {MAX_REPORTED_MOVES} `paths` reports in one call: a picture needs wider lines or less size to be reported (it still exports), a cut a deeper pass or less depth"
            ),
        ));
    }
    if fresh && let Some(inputs) = inputs {
        s.routing_paths.keep(tp.id, inputs, Arc::clone(&ops));
    }

    // A kept result may have been computed under the toolpath's old name. Side 2 is computed turned
    // over: shown back where it was drawn.
    let ops = renamed(&tp.kind, &ops, &tp.name);
    let ops = shown(&placed, tp, &ops);
    let deepest = ops.iter().map(|o| o.toolpath.deepest()).fold(0.0, f64::max);
    let cut_length = ops.iter().map(|o| o.toolpath.cut_length()).sum();
    // What the export says about these operations.
    let all = solidcraft_feature_routing::toolpath_checks(&ops, &placed);
    let serious = all.iter().filter(|c| c.serious).map(|c| c.text.clone()).collect();
    let checks = all.into_iter().map(|c| c.text).collect();
    let ops: Vec<ComputedOp> = ops
        .iter()
        .map(|o| ComputedOp {
            name: o.name.clone(),
            tool: o.tool.name(),
            tool_kind: tool_kind_out(o.tool.kind),
            diameter: o.tool.diameter,
            passes: o
                .toolpath
                .passes
                .iter()
                .map(|pass| ComputedPass {
                    moves: pass.moves.iter().map(|m| ComputedMove { to: [m.to.x, m.to.y, m.to.z], rapid: m.rapid }).collect(),
                })
                .collect(),
            dwell_s: o.toolpath.dwell_s,
            dwell_each_peck: o.toolpath.dwell_each_peck,
            warnings: o.toolpath.warnings.iter().chain(&o.toolpath.notes).cloned().collect(),
        })
        .collect();
    value_of(&ToolpathPaths { toolpath: tp.id.0, name: tp.name.clone(), ops, deepest, cut_length, checks, serious }, PATHS)
}

/// A whole number id: absent or null reads as "not given"; a present value that is not a whole
/// number is refused as one.
fn opt_id(p: &Value, key: &str, cmd: &str) -> Result<Option<u64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a whole number"))),
    }
}

/// The design's tool `key`, as the toolpath cuts with it: its geometry with the job's material's
/// and machine's cutting data (`tool_for`), the same pick the tool commands read. A design file can
/// hold a tool number clash (`check()` never looks at numbers): a toolpath copying a number another
/// tool holds would post an ambiguous `T` word, so the clash is refused here, the way
/// `routing.tool.edit` refuses a clashing number.
fn picked_tool(tools: &ToolSnapshot, key: &str, pair: &JobPair, cmd: &str) -> Result<Tool> {
    let at = index_of(tools, key, pair, cmd)?;
    // The index came from a lookup on this slice, so it holds; `.get` is the crash-safety rule's
    // form.
    let Some(found) = tools.tools.get(at) else {
        return Err(bad(cmd, format!("the design's tools changed under the call: no tool `{key}`")));
    };
    if let Some(n) = found.number_on(pair.key())
        && let Some(other) = tools.tools.iter().find(|o| o.id != found.id && o.number_on(pair.key()) == Some(n))
    {
        return Err(bad(
            cmd,
            format!(
                "T{n} is {}'s and {}'s number{}: the design's tools clash; give one of them another number before the toolpath cuts with it",
                found.name,
                other.name,
                on_machine(pair.machine())
            ),
        ));
    }
    Ok(found.tool_for(&pair.cut, pair.key()))
}

/// The tool kind as a person reads it ("end mill" and "V-bit", never the Rust names).
fn tool_kind_name(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::EndMill => "end mill",
        ToolKind::BallNose => "ball nose",
        ToolKind::BullNose => "bull nose",
        ToolKind::TaperedBallNose => "tapered ball nose",
        ToolKind::VBit => "V-bit",
        ToolKind::Drill => "drill",
        ToolKind::ThreadMill => "thread mill",
        ToolKind::Laser => "laser",
        ToolKind::Keyhole => "keyhole bit",
        ToolKind::DragKnife => "drag knife",
    }
}

/// A name as given: trimmed, not empty, not too long, and no other toolpath's or merge's (any
/// case): each can be a file's name.
pub(crate) fn checked_name(name: &str, job: &Job, except: Option<ToolpathId>, cmd: &str) -> Result<String> {
    if name.is_empty() {
        return Err(bad(cmd, "`name` must not be empty"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(bad(cmd, format!("`name` is longer than {MAX_NAME} characters")));
    }
    if job.toolpaths.iter().any(|t| Some(t.id) != except && t.name.trim().eq_ignore_ascii_case(name)) {
        return Err(bad(cmd, format!("the job already has a toolpath named `{name}`")));
    }
    if job.merges.iter().any(|m| m.name.trim().eq_ignore_ascii_case(name)) {
        return Err(bad(cmd, format!("the job already has merged toolpaths named `{name}`")));
    }
    Ok(name.to_string())
}

/// Every source found, the list's rule: a lost, ambiguous, suppressed or failed source is refused
/// with the status's why, never computed from a guess.
pub(crate) fn check_found(s: &Session, sources: &[SourceRef], cmd: &str) -> Result<()> {
    let model = s.model.state();
    for source in sources {
        match source_status(&s.doc, &model, source) {
            SourceStatus::Found => {}
            SourceStatus::Lost(why) | SourceStatus::Suppressed(why) | SourceStatus::Failed(why) => return Err(bad(cmd, why)),
            SourceStatus::Ambiguous { why, .. } => return Err(bad(cmd, why)),
        }
    }
    Ok(())
}

/// The operations of `tp`, the toolpath as the job cuts it (`ToolSnapshot::for_job`), computed now
/// from its sources, each resolved to the geometry its kind cuts (`compute::needs`): regions,
/// circles, or chained lines with the regions they bound.
pub(crate) fn computed(s: &Session, tp: &ToolpathDef, cmd: &str) -> Result<Vec<Op>> {
    let model = s.model.state();
    let setup = s.doc.routing.as_ref().map(|r| shown_setup(&model, &s.doc.canvases, &r.setup, &r.job, &s.hidden_body_names())).unwrap_or_default();
    computed_in(&model, &s.doc.canvases, &setup, tp, cmd, &|| false)
}

/// [`computed`] from a snapshot of the model and the design's canvases (the regeneration's
/// worker computes from one).
///
/// A side-2 toolpath of a double-sided job is computed turned over: its sources, drawn as seen from
/// above with side 1 up, are mirrored across the material first, so the operation cuts what the
/// machine sees and climb stays climb, pockets clear climb and threads stay right-handed. Its
/// operations are in that turned frame; [`shown`] turns them back for showing on the design.
///
/// A toolpath with copies is computed once and what it cuts repeated at each copy's place.
pub(crate) fn computed_in(
    model: &ModelState,
    canvases: &[Canvas],
    setup: &Setup,
    tp: &ToolpathDef,
    cmd: &str,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<Op>> {
    let Some(copies) = &tp.copies else { return computed_once(model, canvases, setup, tp, cmd, stop) };
    copies.check(&tp.kind).map_err(|e| bad(cmd, format!("{}: {}", tp.name, e.0)))?;
    let ops = computed_once(model, canvases, setup, tp, cmd, stop)?;
    copies.repeat(ops, turn_of(setup, tp), setup).map_err(|e| bad(cmd, format!("{}: {}", tp.name, e.0)))
}

/// [`computed_in`] for the original alone.
fn computed_once(model: &ModelState, canvases: &[Canvas], setup: &Setup, tp: &ToolpathDef, cmd: &str, stop: &dyn Fn() -> bool) -> Result<Vec<Op>> {
    // A 2D or V-carve toolpath with a body beside its sketch sources is laid onto the body's
    // surface: computed flat from the sketch, then each cut moved down onto it.
    let is_body = |s: &SourceRef| matches!(s, SourceRef::Body { .. });
    if projects(&tp.kind) && tp.sources.iter().any(is_body) {
        let flat = ToolpathDef { sources: tp.sources.iter().filter(|s| !is_body(s)).cloned().collect(), ..tp.clone() };
        let ops = computed_flat(model, canvases, setup, &flat, cmd, stop)?;
        // The body read as a finishing toolpath reads it, at its own resolution.
        let stand_in = ToolpathDef {
            kind: Kind::Finishing3d(FinishParams::default()),
            sources: tp.sources.iter().filter(|s| is_body(s)).cloned().collect(),
            ..tp.clone()
        };
        let samples = model_of(model, setup, &stand_in, turn_of(setup, tp), cmd, stop)?;
        return projected(ops, &samples).map_err(|e| bad(cmd, e.0));
    }
    computed_flat(model, canvases, setup, tp, cmd, stop)
}

/// [`computed_in`] for a toolpath cut as drawn, from its own sources.
fn computed_flat(model: &ModelState, canvases: &[Canvas], setup: &Setup, tp: &ToolpathDef, cmd: &str, stop: &dyn Fn() -> bool) -> Result<Vec<Op>> {
    let turn = turn_of(setup, tp);
    match needs(&tp.kind) {
        Needs::Regions => {
            // A laser cuts picked lines that close on themselves; the others cut closed regions.
            let mut regions = match tp.kind {
                Kind::LaserProfile(_) => match outlines_of(model, tp, cmd)? {
                    (regions, lines) if lines.is_empty() => regions,
                    _ => {
                        return Err(bad(
                            cmd,
                            format!("{}: some of the picked lines don't join into a closed shape, and a laser profile cuts closed shapes", tp.name),
                        ));
                    }
                },
                _ => regions_of(model, tp, cmd)?,
            };
            if let Some(t) = turn {
                regions = regions.iter().map(|r| t.region(r)).collect();
            }
            // An inlay, of either kind, is given the material too: its plug's background may run out to its edges.
            // Side 2's turn is across the material, which it leaves where it is.
            let geometry = match tp.kind {
                Kind::Inlay { .. } | Kind::StraightInlay { .. } => {
                    Geometry::OnSheet { regions: &regions, sheet: setup.job.as_ref().and_then(|j| j.sheet()) }
                }
                _ => Geometry::Regions(&regions),
            };
            compute(&tp.kind, &tp.name, &geometry).map_err(|e| bad(cmd, e.0))
        }
        Needs::Outlines => {
            let (mut regions, mut lines) = outlines_of(model, tp, cmd)?;
            if let Some(t) = turn {
                regions = regions.iter().map(|r| t.region(r)).collect();
                lines = lines.iter().map(|l| t.path(l)).collect();
            }
            // A line cut beside is cut on the side it has as drawn, seen from above with side 1 up:
            // turned over, its left is its right, so it is followed from its other end.
            let beside = matches!(&tp.kind, Kind::Profile(p) if p.open_side != OpenSide::On);
            if turn.is_some() && beside {
                lines.iter_mut().for_each(|l| l.points.reverse());
            }
            let lines: Vec<Vec<cad_values::Vec2>> = lines.into_iter().map(|l| l.points).collect();
            let (starts, tabs): (&[CurvePoint], &[CurvePoint]) = match &tp.kind {
                Kind::Profile(p) => (if p.start_at == StartAt::Picked { &p.start_points } else { &[] }, &p.tab_points),
                Kind::Vcarve { params, .. } if params.start_at == StartAt::Picked => (&params.start_points, &[]),
                _ => (&[], &[]),
            };
            let placed = |points: &[CurvePoint]| -> Vec<Option<cad_values::Vec2>> {
                points.iter().map(|p| place_of(model, p).map(|q| turn.map_or(q, |t| t.point(q)))).collect()
            };
            let (starts, tabs) = (placed(starts), placed(tabs));
            let geometry = Geometry::Outlines { regions: &regions, lines: &lines, starts: &starts, tabs: &tabs };
            compute(&tp.kind, &tp.name, &geometry).map_err(|e| bad(cmd, e.0))
        }
        Needs::Circles => {
            let mut circles = circles_of(model, tp, cmd)?;
            if let Some(t) = turn {
                circles = circles.into_iter().map(|c| t.circle(c)).collect();
            }
            compute(&tp.kind, &tp.name, &Geometry::Circles(&circles)).map_err(|e| bad(cmd, e.0))
        }
        Needs::Blank => compute(&tp.kind, &tp.name, &Geometry::Blank(setup.job.as_ref())).map_err(|e| bad(cmd, e.0)),
        Needs::Lines => {
            let (mut paths, mut regions) = lines_of(model, tp, cmd)?;
            if let Some(t) = turn {
                paths = paths.iter().map(|p| t.path(p)).collect();
                regions = regions.iter().map(|r| t.region(r)).collect();
            }
            compute(&tp.kind, &tp.name, &Geometry::Lines { paths: &paths, regions: &regions }).map_err(|e| bad(cmd, e.0))
        }
        Needs::Moulding => {
            // The section is drawn as seen from the rail, so turning the material over would cut
            // it facing the other way: a moulding is cut on side 1.
            if turn.is_some() {
                return Err(bad(cmd, format!("{}: a molding is cut on side 1; cut it on that side, or draw it on the other face", tp.name)));
            }
            let (regions, lines) = outlines_of(model, tp, cmd)?;
            let lines: Vec<Vec<cad_values::Vec2>> = lines.into_iter().map(|l| l.points).collect();
            let section = section_of(model, tp, cmd)?;
            compute_until(&tp.kind, &tp.name, &Geometry::Moulding { regions: &regions, lines: &lines, section: &section }, stop)
                .map_err(|e| bad(cmd, e.0))
        }
        Needs::Model => {
            let samples = model_of(model, setup, tp, turn, cmd, stop)?;
            compute_until(&tp.kind, &tp.name, &Geometry::Model(&samples), stop).map_err(|e| bad(cmd, e.0))
        }
        Needs::Image => {
            let (gray, stretch) = image_of(canvases, model, tp, cmd)?;
            // The cut follows the proportions the canvas shows: the place's height is the canvas's
            // shown height over its width, at the toolpath's own width. The kind is a clone for the
            // compute; the job's own definition keeps the sizes the user entered.
            let mut kind = tp.kind.clone();
            if let Some(ratio) = stretch {
                shown_height(&mut kind, ratio);
            }
            let shape = boundary_shape(model, tp, turn, cmd)?;
            let guide = guide_line(model, tp, cmd)?;
            match turn {
                None => compute_until(&kind, &tp.name, &Geometry::Image { gray: &gray, setup, shape: &shape, guide: &guide }, stop),
                Some(t) => {
                    let (kind, gray) = turned_picture(&kind, &gray, t);
                    let guide: Vec<cad_values::Vec2> = guide.iter().map(|&q| t.point(q)).collect();
                    compute_until(&kind, &tp.name, &Geometry::Image { gray: &gray, setup, shape: &shape, guide: &guide }, stop)
                }
            }
            .map_err(|e| bad(cmd, e.0))
        }
    }
}

/// Whether a Photo V-carve's grooves follow a drawn line.
fn follows_line(kind: &Kind) -> bool {
    matches!(kind, Kind::PhotoVcarve(p) if p.direction == LineDir::Follow)
}

/// The drawn line a Photo V-carve's grooves follow, on the material's top: the picked curves
/// chained end to end into one line. None when the grooves follow no line.
fn guide_line(model: &ModelState, tp: &ToolpathDef, cmd: &str) -> Result<Vec<cad_values::Vec2>> {
    if !follows_line(&tp.kind) {
        return Ok(Vec::new());
    }
    let mut lines = Vec::new();
    for source in tp.sources.iter().filter(|s| matches!(s, SourceRef::Curves { .. })) {
        let ss = sketch_of(model, tp, source, cmd)?;
        let top = on_top(ss, tp, cmd)?;
        let segs: Vec<cad_values::Seg2> = picked_curves(ss, source).into_iter().flat_map(|ci| ss.sketch.segs(ci)).collect();
        lines.extend(chain_paths(&segs, SOURCE_STEP).into_iter().map(|path| top.path(&path)));
    }
    match lines.as_slice() {
        // A closed line comes back to its first point, so the grooves go round it.
        [line] => {
            let mut points = line.points.clone();
            if let (true, Some(&first)) = (line.closed, points.first())
                && points.last() != Some(&first)
            {
                points.push(first);
            }
            Ok(points)
        }
        [] => Err(bad(cmd, format!("{}: the grooves follow a line and none is picked: pick its curves", tp.name))),
        _ => Err(bad(cmd, format!("{}: the grooves follow one line: pick curves that join end to end", tp.name))),
    }
}

/// The shapes a 3D toolpath's boundary follows, in the frame it is computed in; none when it
/// follows none.
fn boundary_shape(model: &ModelState, tp: &ToolpathDef, turn: Option<TurnOver>, cmd: &str) -> Result<Vec<Region>> {
    if tp.kind.boundary() != Some(Boundary::Shape) {
        return Ok(Vec::new());
    }
    let shapes: Vec<&SourceRef> = tp.sources.iter().filter(|s| matches!(s, SourceRef::Profiles { .. })).collect();
    if shapes.is_empty() {
        return Err(bad(cmd, format!("{}: the boundary is a shape and none is picked: pick its closed profiles", tp.name)));
    }
    let regions = regions_from(model, tp, &shapes, cmd)?;
    Ok(turn.map_or_else(|| regions.clone(), |t| regions.iter().map(|r| t.region(r)).collect()))
}

/// A picked place as it is now, seen from above on the material's top; `None` when its curve, or
/// its sketch, is gone or no longer flat on the material.
fn place_of(model: &ModelState, p: &CurvePoint) -> Option<cad_values::Vec2> {
    place_at(&curve_on_top(model, p.sketch, &p.curve)?, p.at)
}

/// A drawn curve as a polyline where it lies on the material's top, in the order it was drawn.
fn curve_on_top(model: &ModelState, sketch: u64, curve: &str) -> Option<Vec<cad_values::Vec2>> {
    let ss = model.sketch(sketch)?;
    let top = OnTop::of(&ss.plane)?;
    let ci = ss.sketch.curves.iter().position(|c| c.id == curve)?;
    Some(polyline(&ss.sketch.segs(ci), SOURCE_STEP).into_iter().map(|q| top.point(q)).collect())
}

/// What a profile, a V-carve or a laser profile cuts: the closed shapes its sources pick, those of
/// one sketch that touch joined into the outline they make together, and the open
/// lines of those a profile picks as curves. Curves that close on themselves are shapes, and so are
/// the shapes picked curves close where they don't chain ([`shapes_among`]), each cut as picked.
fn outlines_of(model: &ModelState, tp: &ToolpathDef, cmd: &str) -> Result<(Vec<Region>, Vec<Path>)> {
    let by_curve =
        |s: &&SourceRef| matches!(s, SourceRef::Curves { .. }) && matches!(tp.kind, Kind::Profile(_) | Kind::LaserProfile(_) | Kind::Moulding(_));
    let (curves, shapes): (Vec<&SourceRef>, Vec<&SourceRef>) = tp.sources.iter().partition(by_curve);
    let mut regions = if shapes.is_empty() && !curves.is_empty() { Vec::new() } else { regions_from(model, tp, &shapes, cmd)? };
    let mut lines = Vec::new();
    for source in curves {
        let ss = sketch_of(model, tp, source, cmd)?;
        let top = on_top(ss, tp, cmd)?;
        let segs: Vec<cad_values::Seg2> = picked_curves(ss, source).into_iter().flat_map(|ci| ss.sketch.segs(ci)).collect();
        if segs.is_empty() {
            return Err(bad(cmd, format!("{}: sketch '{}' has no lines to cut", tp.name, ss.name)));
        }
        let (closed, open): (Vec<Path>, Vec<Path>) = chain_paths(&segs, SOURCE_STEP).into_iter().partition(|p| p.closed);
        let rings: Vec<Vec<cad_values::Vec2>> = closed.into_iter().map(|p| p.points).collect();
        let (found, edges) = if open.is_empty() { (Vec::new(), Vec::new()) } else { shapes_among(ss, source, &rings, cmd)? };
        regions.extend(rings.into_iter().map(|r| top.region(&Region { outer: r.into_iter().collect(), holes: Vec::new() })));
        regions.extend(found.iter().map(|r| top.region(r)));
        // What the found shapes don't take is cut as a line.
        for line in open {
            lines.extend(off_rings(&line.points, &edges, SOURCE_STEP).into_iter().map(|points| top.path(&Path { points, closed: false })));
        }
    }
    Ok((regions, lines))
}

/// The shapes picked lines close where they don't chain into a loop, as where two rectangles drawn
/// side by side share a corner and four line ends meet: the sketch's profiles whose outer curves
/// are all picked, each cut round its outer loop as a shape of its own, never joined to another
/// (a hole is cut only as the loop its own lines close), and one inside another is cut too. A
/// profile is left out when it lies within a loop the lines did close and runs along it: that loop
/// is already cut, or the profile is a piece of it a line across it makes. A shape drawn inside a
/// closed loop and flush against it can't be told from such a piece: it is left out too, and its
/// lines are cut as open lines, with the warning. Also returns the shapes' outlines, which the lines left
/// over are cut off.
fn shapes_among(
    ss: &solidcraft_doc::SolvedSketch,
    source: &SourceRef,
    closed: &[Vec<cad_values::Vec2>],
    cmd: &str,
) -> Result<(Vec<Region>, Vec<Vec<cad_values::Vec2>>)> {
    let picked = picked_curves(ss, source);
    let ids: Vec<&str> = picked.iter().filter_map(|ci| ss.sketch.curves.get(*ci)).map(|c| c.id.as_str()).collect();
    let covered = |outer: &[cad_values::Vec2]| {
        closed
            .iter()
            .any(|ring| within_ring(outer, ring, SOURCE_STEP) && length_on_rings(outer, std::slice::from_ref(ring), SOURCE_STEP) > SOURCE_STEP)
    };
    let shapes: Vec<SketchProfile> = ss
        .profiles
        .iter()
        .filter(|pr| pr.outer_curves.iter().all(|id| ids.contains(&id.as_str())))
        .map(|pr| SketchProfile { holes: Vec::new(), ..sketch_profile(pr) })
        .filter(|sp| !covered(&polyline(&sp.outer, SOURCE_STEP)))
        .collect();
    let edges = shapes.iter().map(|sp| polyline(&sp.outer, SOURCE_STEP)).collect();
    // Each on its own, so one inside another (a window drawn the same way inside a plate) is cut
    // too, on the side asked.
    let mut found = Vec::new();
    for sp in &shapes {
        let (one, _) = inked_regions(std::slice::from_ref(sp), SOURCE_STEP).map_err(|e| bad(cmd, format!("sketch `{}`: {e}", ss.name)))?;
        found.extend(one);
    }
    Ok((found, edges))
}

/// A moulding's section: the one open line drawn in its section sketch, in that sketch's own x and
/// y, x running away from the rail and y up.
fn section_of(model: &ModelState, tp: &ToolpathDef, cmd: &str) -> Result<Vec<cad_values::Vec2>> {
    let Some(id) = tp.kind.section_sketch() else {
        return Err(bad(cmd, format!("{}: the molding has no section: pick the sketch its cross-section is drawn in", tp.name)));
    };
    let Some(ss) = model.sketch(id) else {
        return Err(bad(cmd, format!("{}: the molding's section sketch is gone: pick the sketch its cross-section is drawn in", tp.name)));
    };
    let segs: Vec<cad_values::Seg2> = (0..ss.sketch.curves.len()).flat_map(|ci| ss.sketch.segs(ci)).collect();
    let mut open = chain_paths(&segs, SOURCE_STEP).into_iter().filter(|p| !p.closed);
    match (open.next(), open.next()) {
        (Some(path), None) => Ok(path.points),
        (None, _) => Err(bad(cmd, format!("{}: sketch '{}' holds no open line to use as the molding's section", tp.name, ss.name))),
        (Some(_), Some(_)) => Err(bad(
            cmd,
            format!(
                "{}: sketch '{}' holds more than one open line: draw the molding's section as one joined line in a sketch of its own",
                tp.name, ss.name
            ),
        )),
    }
}

/// `routing.toolpath.places`: places on the curves `sources` pick, to start a cut at or to hold
/// the part by: the nearest to a point, so many evenly round each outline, or where drawn lines
/// cross. Read-only.
pub(crate) fn run_places(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, PLACES)?;
    let given: Vec<RoutingSourceRef> =
        serde_json::from_value(p.get("sources").cloned().unwrap_or_default()).map_err(|e| bad(PLACES, format!("`sources`: {e}")))?;
    let sources: Vec<SourceRef> =
        given.iter().map(|r| source_model(r).map_err(|why| bad(PLACES, format!("`sources`: {why}")))).collect::<std::result::Result<_, _>>()?;
    for source in &sources {
        source.validate().map_err(|e| bad(PLACES, e.0))?;
    }
    check_found(s, &sources, PLACES)?;
    let model = s.model.state();
    // Every curve picked, where it lies.
    let mut curves: Vec<(u64, String, Vec<cad_values::Vec2>)> = Vec::new();
    for source in &sources {
        let (SourceRef::Profiles { sketch, .. } | SourceRef::Curves { sketch, .. }) = source else {
            return Err(bad(PLACES, "places are on sketch curves: give `profiles` or `curves` sources"));
        };
        let Some(ss) = model.sketch(*sketch) else { continue };
        for id in picked_curves(ss, source).into_iter().filter_map(|ci| ss.sketch.curves.get(ci)).map(|c| &c.id) {
            if let Some(line) = curve_on_top(&model, *sketch, id).filter(|_| !curves.iter().any(|(s, c, _)| s == sketch && c == id)) {
                curves.push((*sketch, id.clone(), line));
            }
        }
    }
    let nearest = |q: cad_values::Vec2| -> Option<RoutingPlace> {
        let all = curves.iter().filter_map(|(sketch, curve, line)| nearest_place(line, q).map(|at| (sketch, curve, at)));
        let (sketch, curve, at) = all.min_by(|a, b| a.2.distance.total_cmp(&b.2.distance))?;
        Some(RoutingPlace { sketch: *sketch, curve: curve.clone(), at: at.at, x: at.point.x, y: at.point.y })
    };
    let mut places: Vec<RoutingPlace> = Vec::new();
    let count = opt_count(p, "count", PLACES, 1, MAX_POINTS as u32)?;
    let spacing = opt_num(p, "spacing", PLACES)?;
    match (p.get("near"), p.get("crossing"), count, spacing) {
        (Some(near), None, None, None) => {
            let [x, y]: [f64; 2] = serde_json::from_value(near.clone()).map_err(|_| bad(PLACES, "`near` must be [x, y], mm, seen from above"))?;
            places.extend(nearest(cad_values::Vec2::new(x, y)));
        }
        (None, None, count, spacing) if count.is_some() || spacing.is_some() => {
            if spacing.is_some_and(|d| !(d > 0.0) || !d.is_finite()) {
                return Err(bad(PLACES, "`spacing` must be more than 0 mm"));
            }
            let asked = ToolpathDef {
                id: ToolpathId(0),
                name: "Places".into(),
                enabled: true,
                side: JobSide::One,
                sources,
                kind: Kind::Profile(ProfileParams::default()),
                copies: None,
                inputs: None,
            };
            let (regions, lines) = outlines_of(&model, &asked, PLACES)?;
            let rings = regions.iter().flat_map(Region::loops).map(|r| Path { points: r.iter().copied().collect(), closed: true });
            for path in rings.chain(lines) {
                let room = MAX_POINTS.saturating_sub(places.len());
                places.extend(evenly_placed(&path, count.map_or(0, |n| n as usize), spacing.unwrap_or(0.0), room).into_iter().filter_map(nearest));
            }
        }
        (None, Some(crossing), None, None) => {
            let line: RoutingSourceRef = serde_json::from_value(crossing.clone()).map_err(|e| bad(PLACES, format!("`crossing`: {e}")))?;
            let line = source_model(&line).map_err(|why| bad(PLACES, format!("`crossing`: {why}")))?;
            line.validate().map_err(|e| bad(PLACES, e.0))?;
            check_found(s, std::slice::from_ref(&line), PLACES)?;
            let (SourceRef::Profiles { sketch, .. } | SourceRef::Curves { sketch, .. }) = &line else {
                return Err(bad(PLACES, "`crossing` takes drawn lines: a `curves` or `profiles` source"));
            };
            let over: Vec<Vec<cad_values::Vec2>> = model
                .sketch(*sketch)
                .map(|ss| {
                    picked_curves(ss, &line)
                        .into_iter()
                        .filter_map(|ci| ss.sketch.curves.get(ci))
                        .filter_map(|c| curve_on_top(&model, *sketch, &c.id))
                        .collect()
                })
                .unwrap_or_default();
            for (sketch, curve, at) in &curves {
                for other in &over {
                    let met = crossings(at, other).into_iter();
                    places.extend(met.map(|c| RoutingPlace { sketch: *sketch, curve: curve.clone(), at: c.at, x: c.point.x, y: c.point.y }));
                }
            }
        }
        _ => return Err(bad(PLACES, "give one of `near` ([x, y]), `count` or `spacing` (evenly round each outline), or `crossing` (drawn lines)")),
    }
    if places.len() > MAX_POINTS {
        return Err(bad(PLACES, format!("that makes {} places: at most {MAX_POINTS}", places.len())));
    }
    value_of(&PlacesResult { places }, PLACES)
}

/// An image toolpath's picture: its canvas's, in gray as the canvas shows it (the engine's
/// `canvas_gray`), read where compute runs — on the regeneration's worker, never the window. With
/// the proportions the canvas shows them at when they differ from the picture's own: a canvas
/// stretched apart from its picture's shape is cut as it shows, the picture's rows blending as
/// [`Gray::at` does]. The canvas's own sizes are the user's and are never changed; only the cut's
/// picture follows.
fn image_of(canvases: &[Canvas], model: &ModelState, tp: &ToolpathDef, cmd: &str) -> Result<(Gray, Option<f64>)> {
    let Some(canvas) = tp.sources.iter().find_map(|s| if let SourceRef::Canvas { canvas } = s { Some(canvas) } else { None }) else {
        return Err(bad(cmd, format!("a {} made from a picture cuts one canvas: its source is the canvas, by id", tp.kind.label())));
    };
    let object_id = canvas_object_id(canvas).map_err(|why| bad(cmd, why))?;
    let c =
        canvases.iter().find(|c| c.id == object_id).ok_or_else(|| bad(cmd, format!("canvas {canvas} is gone (it was deleted): pick it again")))?;
    let (w, h, px) = solidcraft_engine::cmd::canvas_gray(c).map_err(|e| bad(cmd, format!("canvas `{}`: {e}", c.name)))?;
    // The proportions the canvas shows its picture at: an anchored canvas's frame when it resolves,
    // its own width and height otherwise; `None` when the canvas shows the picture's own
    // proportions — the cut follows the picture as it is.
    let stretch = c.shown_stretch(model);
    Ok((Gray { w, h, px }, stretch))
}

/// A picture toolpath's place, its height set to the canvas's shown proportions: the cut stands as
/// tall as the canvas shows, at the width the toolpath places. Only the picture toolpaths' places
/// carry a picture ([`needs`]); any other kind is no image toolpath.
fn shown_height(kind: &mut Kind, ratio: f64) {
    match kind {
        Kind::Roughing3d(RoughParams { image: Some(img), .. }) | Kind::Finishing3d(FinishParams { image: Some(img), .. }) => {
            img.place.height = Some(img.place.width * ratio);
        }
        Kind::PhotoVcarve(p) => p.place.height = Some(p.place.width * ratio),
        Kind::LaserPicture(p) => p.place.height = Some(p.place.width * ratio),
        _ => {}
    }
}

/// How far [`grazed_height`] moves a ray the kernel refuses, in mm, smallest first: the kernel
/// answers a ray 1e-5 mm (10 nm) off a sphere's widest line, and a larger move is tried only when
/// every ray of the smaller one is refused. On a curved side a move across reads the height a
/// little higher than the side's widest point (on a side of 18 mm radius: 0.00007 mm at 1e-5 mm,
/// 0.06 mm at 1e-3 mm), never lower, so the tool only ever leaves material there.
const GRAZE_NUDGES_MM: [f64; 3] = [1e-5, 1e-4, 1e-3];

/// The height where a ray straight down from `from` meets `body`, for a ray
/// [`fire_rays`](solidcraft_engine::kernel::Body::fire_rays) could not answer. First as one ray
/// ([`ray_meeting`](solidcraft_engine::kernel::Body::ray_meeting) answers a point with no normal,
/// such as a sphere's top). One the kernel refuses even so (a ray that grazes a curved side,
/// touching it along the side's widest line) is read again moved each way across by the first of
/// [`GRAZE_NUDGES_MM`] that the kernel answers, and the highest of those answers is the height, so
/// the tool never cuts below the side. Only when every moved ray is refused too is the body
/// unreadable there.
fn grazed_height(body: &solidcraft_engine::kernel::Body, from: Vec3, down: Vec3) -> std::result::Result<Option<f64>, String> {
    let refused = match body.ray_meeting(from, down) {
        Ok(met) => return Ok(met.map(|(point, _)| point.z)),
        Err(e) => e.to_string(),
    };
    for d in GRAZE_NUDGES_MM {
        let mut answered = false;
        let mut height: Option<f64> = None;
        for (dx, dy) in [(d, 0.0), (-d, 0.0), (0.0, d), (0.0, -d)] {
            if let Ok(met) = body.ray_meeting(Vec3::new(from.x + dx, from.y + dy, from.z), down) {
                answered = true;
                if let Some((point, _)) = met {
                    height = Some(height.map_or(point.z, |h| h.max(point.z)));
                }
            }
        }
        if answered {
            return Ok(height);
        }
    }
    Err(refused)
}

/// A 3D toolpath's body, read where [`model_grid`] says: a ray straight down at each grid point,
/// from above the body, and the first face it meets is the body's top there (the exact shape, no
/// mesh). A ray that meets nothing leaves the point empty; one the kernel cannot answer refuses the
/// whole, rather than cut where nothing is known.
///
/// Turned over (side 2), the grid covers the turned-over box and each point reads the body at
/// the point it turns back to, so the samples are the body as the machine sees it.
fn model_of(model: &ModelState, setup: &Setup, tp: &ToolpathDef, turn: Option<TurnOver>, cmd: &str, stop: &dyn Fn() -> bool) -> Result<ModelSamples> {
    let Some(name) = tp.sources.iter().find_map(|s| if let SourceRef::Body { name, .. } = s { Some(name) } else { None }) else {
        return Err(bad(cmd, format!("a {} cuts one body: its source is the body, by name", tp.kind.label())));
    };
    let body = model.body(name).ok_or_else(|| bad(cmd, format!("body `{name}` is gone (it was renamed or deleted): pick it again")))?;
    let measure = solidcraft_engine::kernel::measure_mass(&body.body).map_err(|e| bad(cmd, format!("body `{name}` could not be measured: {e}")))?;
    let (lo, hi) = (measure.bbox.min, measure.bbox.max);
    let (min, max) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
    let (min, max) = turn.map_or((min, max), |t| t.bounds(min, max));
    let grid = model_grid(&tp.kind, min, max, setup).map_err(|e| bad(cmd, format!("body `{name}`: {}", e.0)))?;
    let start = hi.z + RAY_START_MM;
    let down = Vec3::new(0.0, 0.0, -1.0);
    let rays: Vec<(Vec3, Vec3)> = (0..grid.count())
        .map(|k| {
            let at = grid.point(k);
            let at = turn.map_or(at, |t| t.point(at));
            (Vec3::new(at.x, at.y, start), down)
        })
        .collect();
    let mut samples = Vec::with_capacity(rays.len());
    // In lots, so a stopped toolpath stops between them.
    for lot in rays.chunks(RAYS_AT_ONCE) {
        if stop() {
            return Err(EngineError::Cancelled(cmd.to_string()));
        }
        for (hit, &(from, down)) in body.body.fire_rays(lot).into_iter().zip(lot) {
            // A point where the face has no normal (a sphere's top, a cone's tip) still has a height,
            // which is all that is read here.
            let height = match hit {
                Ok(hit) => hit.map(|h| h.point.z),
                Err(_) => grazed_height(&body.body, from, down).map_err(|e| bad(cmd, format!("body `{name}` could not be read: {e}")))?,
            };
            samples.push(height);
        }
    }
    let shape = boundary_shape(model, tp, turn, cmd)?;
    Ok(ModelSamples { grid, min, max, samples, setup: setup.clone(), shape })
}

/// The curves a sketch source picks, by index into the sketch's curve list, construction curves
/// left out: a `profiles` source with no loops is every curve of the sketch, with loops the curves
/// bounding them; a `curves` source names its own. The source statuses were checked before this, so
/// a named curve is there.
fn picked_curves(ss: &solidcraft_doc::SolvedSketch, source: &SourceRef) -> Vec<usize> {
    let wanted: Option<Vec<&String>> = match source {
        SourceRef::Profiles { loops, .. } if loops.is_empty() => None,
        SourceRef::Profiles { loops, .. } => Some(loops.iter().flatten().collect()),
        SourceRef::Curves { curves, .. } => Some(curves.iter().collect()),
        SourceRef::Body { .. } | SourceRef::Canvas { .. } => Some(Vec::new()),
    };
    ss.sketch
        .curves
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.construction)
        .filter(|(_, c)| wanted.as_ref().is_none_or(|w| w.iter().any(|id| **id == c.id)))
        .map(|(i, _)| i)
        .collect()
}

/// The solved sketch a sketch source names; a body source is refused for the sketch kinds.
fn sketch_of<'m>(model: &'m solidcraft_doc::ModelState, tp: &ToolpathDef, source: &SourceRef, cmd: &str) -> Result<&'m solidcraft_doc::SolvedSketch> {
    let sketch = match source {
        SourceRef::Profiles { sketch, .. } | SourceRef::Curves { sketch, .. } => *sketch,
        SourceRef::Body { .. } => return Err(bad(cmd, format!("a {} cuts sketch geometry; this source is a body", tp.kind.label()))),
        SourceRef::Canvas { .. } => return Err(bad(cmd, format!("a {} cuts sketch geometry; this source is a canvas", tp.kind.label()))),
    };
    model.sketch(sketch).ok_or_else(|| bad(cmd, format!("sketch feature {sketch} is gone (it was deleted): pick it again")))
}

/// The circles the toolpath's sources pick, as (centre, radius).
fn circles_of(model: &ModelState, tp: &ToolpathDef, cmd: &str) -> Result<Vec<(cad_values::Vec2, f64)>> {
    if tp.sources.is_empty() {
        return Err(bad(cmd, format!("{}: the toolpath has no sources: pick what it cuts", tp.name)));
    }
    let mut out = Vec::new();
    for source in &tp.sources {
        let ss = sketch_of(model, tp, source, cmd)?;
        let top = on_top(ss, tp, cmd)?;
        for ci in picked_curves(ss, source) {
            let is_circle = ss.sketch.curves.get(ci).is_some_and(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Circle { .. }));
            if let (true, Some(c), Some(r)) = (is_circle, ss.sketch.center(ci), ss.sketch.radius(ci)) {
                out.push(top.circle((c, r)));
            }
        }
        if out.is_empty() {
            return Err(bad(cmd, format!("{}: sketch '{}' has no circles to cut", tp.name, ss.name)));
        }
    }
    Ok(out)
}

/// The lines the toolpath's sources pick, chained end to end, with the closed regions among the
/// sketch's profiles whose curves are all picked (what an engraving's fill fills). A drag knife's
/// picked shapes are their joined outline instead ([`knife_outlines`]).
fn lines_of(model: &ModelState, tp: &ToolpathDef, cmd: &str) -> Result<(Vec<Path>, Vec<Region>)> {
    if tp.sources.is_empty() {
        return Err(bad(cmd, format!("{}: the toolpath has no sources: pick what it cuts", tp.name)));
    }
    let mut paths = Vec::new();
    let mut regions = Vec::new();
    let knife = matches!(tp.kind, Kind::DragKnife(_));
    if knife {
        paths = knife_outlines(model, tp, cmd)?;
    }
    for source in &tp.sources {
        if knife && matches!(source, SourceRef::Profiles { .. }) {
            continue;
        }
        let ss = sketch_of(model, tp, source, cmd)?;
        let top = on_top(ss, tp, cmd)?;
        let picked = picked_curves(ss, source);
        let segs: Vec<cad_values::Seg2> = picked.iter().flat_map(|ci| ss.sketch.segs(*ci)).collect();
        if segs.is_empty() {
            return Err(bad(cmd, format!("{}: sketch '{}' has no lines to cut", tp.name, ss.name)));
        }
        paths.extend(chain_paths(&segs, SOURCE_STEP).iter().map(|p| top.path(p)));
        let ids: Vec<&str> = picked.iter().filter_map(|ci| ss.sketch.curves.get(*ci)).map(|c| c.id.as_str()).collect();
        // The shapes the picked lines close, the nested ones left out (the counter of an "O" stays
        // empty), then those that touch filled as one, so no line between them is left standing.
        let closed: Vec<&solidcraft_sketch::Profile> =
            ss.profiles.iter().filter(|pr| pr.outer_curves.iter().all(|id| ids.contains(&id.as_str()))).collect();
        let shapes: Vec<SketchProfile> = closed.iter().map(|pr| sketch_profile(pr)).collect();
        let kept = inked_profiles(&shapes, SOURCE_STEP).map_err(|e| bad(cmd, format!("sketch `{}`: {e}", ss.name)))?;
        let inside: Vec<&solidcraft_sketch::Profile> = kept.into_iter().filter_map(|i| closed.get(i).copied()).collect();
        let inside = joined_profiles(&inside).map_err(|e| bad(cmd, format!("sketch `{}`: the picked profiles could not be joined: {e}", ss.name)))?;
        let (found, _skipped) = inked_regions(&inside, SOURCE_STEP).map_err(|e| bad(cmd, format!("sketch `{}`: {e}", ss.name)))?;
        regions.extend(found.iter().map(|r| top.region(r)));
    }
    Ok((paths, regions))
}

/// What a drag knife cuts of its `profiles` sources: the shapes they pick cut out along their
/// joined outline, all sources together, so no line between two that touch is cut, even when the
/// window split one sketch's pick into several sources. A source picking a whole sketch also cuts,
/// as drawn, every piece of its lines that lies on no shape's edge.
fn knife_outlines(model: &ModelState, tp: &ToolpathDef, cmd: &str) -> Result<Vec<Path>> {
    let mut shaped: Vec<&SourceRef> = Vec::new();
    let mut paths = Vec::new();
    for source in &tp.sources {
        let SourceRef::Profiles { loops, .. } = source else { continue };
        if !loops.is_empty() {
            shaped.push(source);
            continue;
        }
        let ss = sketch_of(model, tp, source, cmd)?;
        let top = on_top(ss, tp, cmd)?;
        // Every shape's edges, holes too: what the outlines cut, or what lies between two shapes
        // that touch, which is left uncut. A line within the flattening step of an edge counts as
        // on it, so one leaving an edge at a shallow angle starts being cut a little way along.
        let edges: Vec<Vec<cad_values::Vec2>> = ss
            .profiles
            .iter()
            .map(|pr| region_profile(&pr.region))
            .flat_map(|sp| std::iter::once(sp.outer).chain(sp.holes))
            .map(|segs| polyline(&segs, SOURCE_STEP))
            .collect();
        let segs: Vec<cad_values::Seg2> = picked_curves(ss, source).into_iter().flat_map(|ci| ss.sketch.segs(ci)).collect();
        let before = paths.len();
        for line in chain_paths(&segs, SOURCE_STEP) {
            paths.extend(path_off_rings(&line, &edges, SOURCE_STEP).iter().map(|piece| top.path(piece)));
        }
        if !ss.profiles.is_empty() {
            shaped.push(source);
        } else if paths.len() == before {
            return Err(bad(cmd, format!("{}: sketch '{}' has no lines to cut", tp.name, ss.name)));
        }
    }
    if !shaped.is_empty() {
        let outlines = regions_from(model, tp, &shaped, cmd)?;
        let rings = outlines.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes));
        paths.extend(rings.map(|ring| Path { points: ring.to_vec(), closed: true }));
    }
    Ok(paths)
}

/// The regions the toolpath's sources resolve to now: every source a `profiles` source (the kinds
/// computed so far cut profiles), each found (checked before this), chained at [`SOURCE_STEP`]. An
/// empty pick is every closed profile of the sketch, nested ones left out as `inked_regions` leaves
/// them (the counter of an "O"); a pick is the profiles its curves bound.
///
/// The profiles of one sketch that touch are one region, their joined outline
/// ([`joined_profiles`]): a pocket clears the area they make together, and a chamfer, a prism, an
/// inlay, a laser or a profile follows its edge, on the line too, never a line between two of them.
fn regions_of(model: &ModelState, tp: &ToolpathDef, cmd: &str) -> Result<Vec<Region>> {
    regions_from(model, tp, &tp.sources.iter().collect::<Vec<_>>(), cmd)
}

/// [`regions_of`] for some of the toolpath's sources: profiles of one sketch that touch are one region.
fn regions_from(model: &ModelState, tp: &ToolpathDef, sources: &[&SourceRef], cmd: &str) -> Result<Vec<Region>> {
    if sources.is_empty() {
        return Err(bad(cmd, format!("{}: the toolpath has no sources: pick what it cuts", tp.name)));
    }
    let mut picks: Vec<(&solidcraft_doc::SolvedSketch, Vec<usize>)> = Vec::new();
    for source in sources.iter().copied() {
        let (sketch, loops, sides) = match source {
            SourceRef::Profiles { sketch, loops, sides } => (sketch, loops, sides),
            SourceRef::Curves { .. } => {
                return Err(bad(cmd, format!("a {} cuts sketch profiles; this source is a curve pick", tp.kind.label())));
            }
            SourceRef::Body { .. } => {
                return Err(bad(cmd, format!("a {} cuts sketch profiles; this source is a body", tp.kind.label())));
            }
            SourceRef::Canvas { .. } => {
                return Err(bad(cmd, format!("a {} cuts sketch profiles; this source is a canvas", tp.kind.label())));
            }
        };
        let Some(ss) = model.sketch(*sketch) else {
            // The status check ran on the same design and model and said found; the sketch is
            // there. A design change cannot happen inside one call, so this is the defensive
            // answer, never a retarget.
            return Err(bad(cmd, format!("sketch feature {sketch} is gone (it was deleted): pick it again")));
        };
        let unread = |e: ChainError| bad(cmd, format!("sketch `{}`: {e}", ss.name));
        let picked = if loops.is_empty() {
            let profiles: Vec<SketchProfile> = ss.profiles.iter().map(sketch_profile).collect();
            let inked = inked_profiles(&profiles, SOURCE_STEP).map_err(unread)?;
            if inked.is_empty() {
                return Err(bad(cmd, format!("{}: sketch '{}' has no closed profiles", tp.name, ss.name)));
            }
            inked
        } else {
            profiles_of_loops(ss, loops, sides)
                .map_err(|(curves, e)| bad(cmd, format!("no profile of sketch `{}` is bounded by exactly the curves {curves:?} ({e:?})", ss.name)))?
        };
        // Two sources may pick from one sketch: what they pick is joined together.
        match picks.iter_mut().find(|(of, _)| of.feature == ss.feature) {
            Some((_, all)) => all.extend(picked),
            None => picks.push((ss, picked)),
        }
    }
    let mut out: Vec<Region> = Vec::new();
    for (ss, picked) in picks {
        let top = on_top(ss, tp, cmd)?;
        // The indices came from lookups on this slice, so every one is there; one that is not is
        // refused, never left out of the cut.
        let found = picked.iter().map(|i| {
            ss.profiles.get(*i).ok_or_else(|| bad(cmd, format!("profile {i} of sketch `{}` is gone (it was deleted): pick it again", ss.name)))
        });
        let profiles = found.collect::<Result<Vec<&solidcraft_sketch::Profile>>>()?;
        let shapes =
            joined_profiles(&profiles).map_err(|e| bad(cmd, format!("sketch `{}`: the picked profiles could not be joined: {e}", ss.name)))?;
        for shape in shapes {
            let (regions, _skipped) = inked_regions(&[shape], SOURCE_STEP).map_err(|e| bad(cmd, format!("sketch `{}`: {e}", ss.name)))?;
            out.extend(regions.iter().map(|r| top.region(r)));
        }
    }
    Ok(out)
}

/// The picked profiles of one sketch as the areas a toolpath cuts: those that share a sketch
/// curve are united, so a line between two of them bounds nothing, and one that shares none is
/// itself. Exact (the kernel's planar union), before any flattening: two profiles flatten an arc
/// they share at different points, which would leave slivers between them.
fn joined_profiles(profiles: &[&solidcraft_sketch::Profile]) -> std::result::Result<Vec<SketchProfile>, solidcraft_kernel::KernelError> {
    let mut groups: Vec<(BTreeSet<&str>, Vec<Region2>)> = Vec::new();
    for p in profiles {
        let mut curves: BTreeSet<&str> = p.outer_curves.iter().chain(p.hole_curves.iter().flatten()).map(String::as_str).collect();
        let mut regions = Vec::new();
        // Every group this profile touches becomes one, where the first of them was.
        let mut at = groups.len();
        for i in (0..groups.len()).rev() {
            if groups.get(i).is_some_and(|(of, _)| !of.is_disjoint(&curves)) {
                let (of, mut had) = groups.remove(i);
                curves.extend(of);
                had.append(&mut regions);
                regions = had;
                at = i;
            }
        }
        if !regions.contains(&p.region) {
            regions.push(p.region.clone());
        }
        groups.insert(at.min(groups.len()), (curves, regions));
    }
    let mut out = Vec::new();
    for (_, regions) in groups {
        let united = match regions.split_first() {
            Some((first, rest)) if !rest.is_empty() => planar_regions_boolean(std::slice::from_ref(first), rest, BoolOp::Union, JOIN_TOLERANCE)?,
            _ => regions,
        };
        out.extend(united.iter().map(region_profile));
    }
    Ok(out)
}

/// Where `ss`'s own coordinates lie on the material's top (solidcore's [`OnTop`]): a sketch on
/// any plane parallel to the XY plane is cut where it lies seen from above, its plane's height
/// not used (depths are measured from the material's top), and one facing down as the mirror
/// image it is from above. A sketch on any other plane cannot be cut from above and is refused.
fn on_top(ss: &solidcraft_doc::SolvedSketch, tp: &ToolpathDef, cmd: &str) -> Result<OnTop> {
    OnTop::of(&ss.plane).ok_or_else(|| {
        bad(
            cmd,
            format!(
                "{}: sketch '{}' is not parallel to the XY plane, and a router cuts from above: draw it on a plane parallel to the material's top",
                tp.name, ss.name
            ),
        )
    })
}

/// One of a sketch's solved profiles as the maths' [`SketchProfile`]: its region's loops' exact
/// segments. The flattening and chaining are `inked_regions`' (solidcore), not this crate's.
fn sketch_profile(p: &solidcraft_sketch::Profile) -> SketchProfile {
    region_profile(&p.region)
}

/// A region's loops' exact segments as the maths' [`SketchProfile`].
fn region_profile(r: &Region2) -> SketchProfile {
    SketchProfile { outer: r.outer.segs.clone(), holes: r.holes.iter().map(|h| h.segs.clone()).collect() }
}

/// How `tp`'s tools' cutting data fits the job's material, the worst of them, and what to say
/// about it.
pub(crate) fn cutting_of(routing: &RoutingJob, tp: &ToolpathDef) -> (RoutingCuttingData, Option<String>) {
    let material = routing.setup.material_name.as_deref().unwrap_or_default();
    let mut like = None;
    for tool in tp.kind.tools() {
        match routing.tools.feeds_for_job(&mut tool.clone(), &routing.setup) {
            CuttingFit::Own => {}
            CuttingFit::Missing => return (RoutingCuttingData::Missing, Some(format!("{} has no cutting data for {material}", tool.name()))),
            CuttingFit::Like(other) => like = like.or(Some(like_note(&tool.name(), material, &other))),
        }
    }
    if like.is_some() { (RoutingCuttingData::CutsLike, like) } else { (RoutingCuttingData::Own, None) }
}

/// The note on a tool cutting the job's material with the data of the one it cuts like.
pub(crate) fn like_note(tool: &str, material: &str, like: &str) -> String {
    format!("{tool} has no cutting data for {material}: it cuts with its {like} data")
}

/// The toolpath's entry as `routing.list` reports it, with the state the design's sources and
/// setups leave it in.
pub(crate) fn entry_of(s: &Session, tp: &ToolpathDef, cmd: &str) -> Result<ToolpathEntry> {
    let model = s.model.state();
    let Some(routing) = s.doc.routing.as_ref() else {
        return Err(EngineError::Internal(cmd.to_string(), "the toolpath's routing section is missing".into()));
    };
    let (state, why) =
        match toolpath_state(&s.doc, &model, &shown_setup(&model, &s.doc.canvases, &routing.setup, &routing.job, &s.hidden_body_names()), tp) {
            ToolpathState::UpToDate => (RoutingToolpathState::UpToDate, None),
            ToolpathState::Stale => (RoutingToolpathState::Stale, None),
            ToolpathState::NeverComputed => (RoutingToolpathState::NeverComputed, None),
            ToolpathState::NeedsAttention(w) => (RoutingToolpathState::NeedsAttention, Some(w)),
        };
    let (cutting_data, cutting_note) = cutting_of(routing, tp);
    Ok(ToolpathEntry {
        cutting_data,
        cutting_note,
        tool_changed: routing.tools.changed_tool(tp, &routing.setup),
        id: tp.id.0,
        name: tp.name.clone(),
        kind: serde_json::to_value(&tp.kind)
            .map_err(|e| EngineError::Internal(cmd.to_string(), format!("the toolpath's kind could not be serialized: {e}")))?,
        sources: tp.sources.len(),
        state,
        why,
        enabled: tp.enabled,
        material_side: if tp.side == JobSide::Two { 2 } else { 1 },
        copies: copies_of(tp),
    })
}

/// The contract's enums and the model's carry the same variants, in the same `snake_case`
/// spellings; these are the contract-to-model half of the pairing (`crate`'s `enum_pair!` makes
/// both halves at once, and nothing reads these back out of a result yet — a toolpath's kind is
/// reported as the model holds it). The reverse half arrives with the result that prints them, and
/// the pair then fails to compile until both sides carry the new variant.
fn side(v: RoutingSide) -> Side {
    match v {
        RoutingSide::Outside => Side::Outside,
        RoutingSide::Inside => Side::Inside,
        RoutingSide::On => Side::On,
    }
}

fn passes_by(v: RoutingPasses) -> PassesBy {
    match v {
        RoutingPasses::Tool => PassesBy::Tool,
        RoutingPasses::Count => PassesBy::Count,
        RoutingPasses::Last => PassesBy::Last,
        RoutingPasses::Each => PassesBy::Each,
    }
}

fn direction(v: RoutingDirection) -> Direction {
    match v {
        RoutingDirection::Climb => Direction::Climb,
        RoutingDirection::Conventional => Direction::Conventional,
    }
}

fn pass_order(v: RoutingPassOrder) -> PassOrder {
    match v {
        RoutingPassOrder::EachPass => PassOrder::EachPass,
        RoutingPassOrder::EachShape => PassOrder::EachShape,
    }
}

fn tab_shape(v: RoutingTabShape) -> TabShape {
    match v {
        RoutingTabShape::Flat => TabShape::Flat,
        RoutingTabShape::Ramped => TabShape::Ramped,
    }
}

fn pocket_style(v: RoutingPocketStyle) -> PocketStyle {
    match v {
        RoutingPocketStyle::Offset => PocketStyle::Offset,
        RoutingPocketStyle::Raster => PocketStyle::Raster,
    }
}

/// The contract's choice as the model's, one list for each, so a variant added to the contract
/// fails to compile until the model carries it.
macro_rules! enum_in {
    ($name:ident, $contract:ident, $model:ident { $($v:ident),+ $(,)? }) => {
        fn $name(v: $contract) -> $model {
            match v {
                $($contract::$v => $model::$v),+
            }
        }
    };
}

enum_in!(cut_order, RoutingCutOrder, CutOrder { AsSelected, Optimized, LeftToRight, BottomToTop, Grid });
enum_in!(start_at, RoutingStartAt, StartAt { Outline, Nearest, BottomLeft, Bottom, BottomRight, Left, Right, TopLeft, Top, TopRight, Picked });
enum_in!(lead, RoutingLead, Lead { None, Straight, Arc });
enum_in!(ramp_style, RoutingRampStyle, RampStyle { Smooth, Zigzag, Spiral });
enum_in!(open_side, RoutingOpenSide, OpenSide { On, Left, Right });
enum_in!(edge_pass, RoutingEdgePass, EdgePass { First, Last, None });
enum_in!(boundary, RoutingBoundary, Boundary { Around, Model, Material, Shape });
enum_in!(rough_pattern, RoutingRoughPattern, RoughPattern { Offset, Raster, Surface });
enum_in!(finish_pattern, RoutingFinishPattern, FinishPattern { Raster, Offset });
enum_in!(depth_order, RoutingDepthOrder, DepthOrder { EachLevel, EachArea });

fn fill(v: RoutingFill) -> Fill {
    match v {
        RoutingFill::None => Fill::None,
        RoutingFill::Offset => Fill::Offset,
        RoutingFill::Raster => Fill::Raster,
        RoutingFill::CrossHatch => Fill::CrossHatch,
    }
}

fn flute_ramp(v: RoutingFluteRamp) -> FluteRamp {
    match v {
        RoutingFluteRamp::Full => FluteRamp::Full,
        RoutingFluteRamp::Start => FluteRamp::Start,
        RoutingFluteRamp::End => FluteRamp::End,
        RoutingFluteRamp::Both => FluteRamp::Both,
    }
}

/// The contract's source as the design holds it: the same reference, so the command refuses a
/// field the model does not have rather than dropping it and cutting something else.
fn source_model(r: &RoutingSourceRef) -> std::result::Result<SourceRef, String> {
    match r {
        RoutingSourceRef::Profiles { sketch, loops, sides } => {
            let sides = sides.iter().map(|sided| sided.iter().map(sided_pick).collect()).collect();
            Ok(SourceRef::Profiles { sketch: *sketch, loops: loops.clone(), sides })
        }
        RoutingSourceRef::Curves { sketch, curves } => Ok(SourceRef::Curves { sketch: *sketch, curves: curves.clone() }),
        RoutingSourceRef::Body { name, seen_pieces } => Ok(SourceRef::Body { name: name.clone(), seen_pieces: seen_pieces.clone(), picked_as: None }),
        RoutingSourceRef::Canvas { canvas } => Ok(SourceRef::Canvas { canvas: canvas_model(canvas)? }),
    }
}

fn sided_pick(s: &RoutingSidedCurve) -> SidedPick {
    let side = match s.side {
        RoutingCurveSide::Inside => PickedSide::Inside,
        RoutingCurveSide::Outside => PickedSide::Outside,
        RoutingCurveSide::Left => PickedSide::Left,
        RoutingCurveSide::Right => PickedSide::Right,
        RoutingCurveSide::Both => PickedSide::Both,
    };
    SidedPick { curve: s.curve.clone(), side }
}

/// The contract's canvas id as the model holds it: the number and the characters each read as
/// the model's own spelling, so the command refuses a shape the model does not have rather than
/// dropping it and cutting something else. One id's two spellings become one: a numbered id's
/// characters decode to the canvas the number names, and the picture listings hold that canvas as
/// the number, so a source saved in the characters spelling still opens on its picture in an edit.
fn canvas_model(c: &RoutingCanvasId) -> std::result::Result<CanvasId, String> {
    let id = match c {
        RoutingCanvasId::Numbered(number) => CanvasId::Numbered(*number),
        RoutingCanvasId::Text(text) => CanvasId::Text(text.clone()),
    };
    let object_id = canvas_object_id(&id)?;
    Ok(object_canvas_id(object_id))
}
