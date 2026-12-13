//! `routing.toolpath.*`: the toolpath commands (P4.3) — a profile or a pocket toolpath created
//! or updated, and a toolpath's passes computed now from its sources as the design holds them.
//!
//! The kind's parameters are the model's (`solidcraft-feature-routing`), the conversion to the
//! operation's spec is the model's (`compute`), and the maths stays in solidcore
//! (`solidcore-toolpath`, the layer rule); what this module keeps is the command's choices:
//! which references resolve to what, which tool the toolpath cuts with, and what is refused
//! before anything is saved. Every value is checked and the model's own checks run before the
//! write, so a refusal leaves the design byte-identical; a write is one undo step, the session's.
//!
//! Computed passes are never saved (decision D2: a design saves references, not results):
//! `routing.toolpath.paths` computes on call and the design is unchanged after it. The background
//! regeneration and the adoption of results are P4.4. The passes come back in the sketch's own
//! coordinates, Z0 on the material's top face — the `compute` contract; placing them onto the
//! machine's datum is the export's (a later P4.3 PR, as upstream's `rebuild` places after it
//! computes).

use std::sync::Arc;

use serde_json::Value;

use solidcore_toolpath::{Region, SketchProfile, inked_regions};
use solidcraft_doc::routing::{MAX_TOOLPATHS, RoutingJob};
use solidcraft_doc::routing_fingerprint::{ToolpathState, toolpath_state};
use solidcraft_doc::routing_follow::{SourceStatus, source_status};
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{
    ComputedMove, ComputedOp, ComputedPass, RoutingDirection, RoutingPocketStyle, RoutingSide, RoutingSourceRef, RoutingTabShape,
    RoutingToolpathState, ToolpathEntry, ToolpathPaths, ToolpathSaved,
};
use solidcraft_engine::{EngineError, Result, Session};
use solidcraft_feature_routing::compute::{Geometry, check, compute};
use solidcraft_feature_routing::{
    Direction, Job, Kind, Op, PocketStyle, Side, SourceRef, TabShape, Tool, ToolKind, ToolSnapshot, ToolpathDef, ToolpathId,
};
use solidcraft_sketch::profile_by_curves;

use crate::tools::{JobPair, NAMED_IN_ERRORS, index_of, on_machine, snapshot};
use crate::{opt_bool, opt_count, opt_enum, opt_num, opt_str, reject_unknown_fields, tool_kind_out, value_of};

pub(crate) const PROFILE: &str = "routing.toolpath.profile";
pub(crate) const POCKET: &str = "routing.toolpath.pocket";
pub(crate) const PATHS: &str = "routing.toolpath.paths";

/// The flattening step the sources are chained at, mm. Upstream's `compute` hardcoded the same
/// step for every sketch geometry it chained (`job.rs`'s `let step = 0.15`); the params' `step`
/// is the offset's own flattening step, as upstream's was.
const SOURCE_STEP: f64 = 0.15;
/// The longest toolpath name, in characters (the tools' bound).
const MAX_NAME: usize = 100;
/// The most holding tabs one profile may ask for: past it a pick is a mistake, not a cut.
const MAX_TABS: u32 = 10_000;
/// The most moves `paths` computes and reports in one call (review P4.3's finding 1, the last
/// line of defence). Deliberately the same number as the work budget `compute` refuses a cut
/// against before it computes the rest (review P4.3's re-review, finding 2): the budget's one-pass
/// estimate moves a few moves either way (tabs, ramps, the links between depth passes), so this
/// refuses the remainder rather than serialise it. Ordinary jobs stay far below it.
const MAX_REPORTED_MOVES: usize = solidcraft_feature_routing::compute::MAX_MOVES;

/// Every key `routing.toolpath.profile` knows.
const PROFILE_KEYS: &[&str] = &[
    "id",
    "name",
    "tool",
    "sources",
    "depth",
    "side",
    "direction",
    "allowance",
    "ramp_angle_deg",
    "tabs",
    "tab_spacing",
    "tab_shape",
    "tab_avoid_corners",
    "tab_length",
    "tab_thickness",
    "final_pass",
    "step",
];
/// Every key `routing.toolpath.pocket` knows.
const POCKET_KEYS: &[&str] =
    &["id", "name", "tool", "sources", "depth", "style", "raster_angle_deg", "allowance", "ramp_angle_deg", "final_pass", "step"];
/// Every key `routing.toolpath.paths` knows.
const PATHS_KEYS: &[&str] = &["toolpath"];

pub(crate) fn run_profile(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, PROFILE, PROFILE_KEYS)?;
    toolpath_write(s, p, PROFILE, Kind::Profile(Default::default()), profile_fields)
}

pub(crate) fn run_pocket(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, POCKET, POCKET_KEYS)?;
    toolpath_write(s, p, POCKET, Kind::Pocket(Default::default()), pocket_fields)
}

/// The profile parameters a call gives, written over the kind's (a create's default, an update's
/// held ones). The model's own checks run on the kind before the write ([`toolpath_write`]), so
/// no bound is repeated here: a value the spec refuses is refused with the model's message.
fn profile_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::Profile(params) = kind else {
        return Err(EngineError::Internal(cmd.to_string(), "the kind is not a profile".into()));
    };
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
    if let Some(v) = opt_num(p, "step", cmd)? {
        params.step = v;
    }
    Ok(())
}

/// The pocket parameters a call gives, written over the kind's.
fn pocket_fields(kind: &mut Kind, p: &Value, cmd: &str) -> Result<()> {
    let Kind::Pocket(params) = kind else {
        return Err(EngineError::Internal(cmd.to_string(), "the kind is not a pocket".into()));
    };
    if let Some(v) = opt_num(p, "depth", cmd)? {
        params.depth = v;
    }
    if let Some(v) = opt_enum::<RoutingPocketStyle>(p, "style", cmd)? {
        params.style = pocket_style(v);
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
    if let Some(v) = opt_num(p, "step", cmd)? {
        params.step = v;
    }
    Ok(())
}

/// One toolpath created or updated: `id` given picks the one to update, absent creates. Everything
/// is parsed and checked before the write — the sources' bounds and statuses, the tool's clash and
/// the kind's acceptance of it, the name's room, the model's own parameter checks — so any refusal
/// leaves the design byte-identical and opens no routing section a design did not have.
fn toolpath_write(s: &mut Session, p: &Value, cmd: &str, fresh: Kind, fields: fn(&mut Kind, &Value, &str) -> Result<()>) -> Result<Value> {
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
        None | Some(Value::Null) => {
            if !updating {
                return Err(bad(cmd, "`sources` is required: what the toolpath cuts, by persistent reference"));
            }
            None
        }
        Some(v) => {
            // Parsed through the contract's source type, which refuses fields the model would
            // silently drop: a typo (`loop` for `loops`) is a refusal, not a source that cuts
            // something else than asked.
            let parsed: Vec<SourceRef> = serde_json::from_value::<Vec<RoutingSourceRef>>(v.clone())
                .map_err(|e| bad(cmd, format!("`sources`: {e}")))?
                .iter()
                .map(source_model)
                .collect();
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
    if let Some(tool) = picked {
        if !kind.accepts().contains(&tool.kind) {
            let names: Vec<&str> = kind.accepts().iter().map(|k| tool_kind_name(*k)).collect();
            return Err(bad(cmd, format!("{} is a {}; {} needs {}", tool.name(), tool_kind_name(tool.kind), kind.label(), names.join(" or "))));
        }
        *kind.tool_mut() = tool;
    }

    // The model's own checks on the parameters and the tool, before anything is saved.
    check(&kind).map_err(|e| bad(cmd, e.0))?;

    // The name: given, it is this toolpath's alone; absent, a fresh one of the kind's label.
    let name_given = opt_str(p, "name", cmd)?;
    let name = match name_given {
        Some(n) => Some(checked_name(n.trim(), &routing.job, existing.as_ref().map(|t| t.id), cmd)?),
        None if updating => None,
        None => Some(routing.job.fresh_name(kind.label())),
    };

    // The sources' statuses: every one found, the way the list's rule is (P3.2) — a lost or
    // ambiguous source is refused here, never computed from a guess.
    if let Some(sources) = &sources {
        check_found(s, sources, cmd)?;
    }

    // The job's room for a new toolpath and the counter's next value, both read and checked
    // before the write begins (review P4.3's nit 4): a refusal leaves the design untouched, not
    // leaning on the engine's rollback of a half-made change.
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

    // The write: one undo step, the id from the design's shared counter.
    let doc = Arc::make_mut(&mut s.doc);
    let routing = doc.routing.get_or_insert_with(RoutingJob::default);
    if !updating {
        doc.next_id = next_id;
    }
    let existing_name = existing.as_ref().map(|t| t.name.clone());
    let existing_sources = existing.as_ref().map(|t| t.sources.clone());
    let existing_inputs = existing.as_ref().and_then(|t| t.inputs.clone());
    let def = ToolpathDef {
        id: new_id,
        name: name.or(existing_name).unwrap_or_default(),
        sources: sources.or(existing_sources).unwrap_or_default(),
        // A create has no fingerprint (never computed); an update keeps the one it was last
        // computed from, and the state it reports then says whether it still matches.
        inputs: existing_inputs,
        kind,
    };
    routing.job.upsert(def.clone());
    let entry = entry_of(s, &def, cmd)?;
    value_of(&ToolpathSaved { toolpath: entry }, cmd)
}

/// The toolpath `paths` computes, as its `toolpath` parameter gave it: a whole number is its id;
/// a string is its id first, then its name, so a toolpath named "7" never shadows toolpath 7
/// (review P4.3's nit 2).
enum ToolpathKey {
    Id(u64),
    Text(String),
}

/// `routing.toolpath.paths`: the toolpath's operations computed now from its sources as the
/// design holds them. Read-only: nothing is saved, the design is unchanged after the call.
pub(crate) fn run_paths(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, PATHS, PATHS_KEYS)?;
    let Some(routing) = s.doc.routing.as_ref() else {
        return Err(bad(PATHS, "the design has no routing job yet: no toolpath to compute"));
    };
    let key = match p.get("toolpath") {
        None | Some(Value::Null) => return Err(bad(PATHS, "`toolpath` is required: its id or name")),
        Some(Value::Number(n)) => ToolpathKey::Id(n.as_u64().ok_or_else(|| bad(PATHS, "`toolpath` must be a whole number or a name"))?),
        Some(Value::String(s)) if !s.trim().is_empty() => ToolpathKey::Text(s.trim().to_string()),
        Some(Value::String(_)) => return Err(bad(PATHS, "`toolpath` is required: its id or name")),
        Some(_) => return Err(bad(PATHS, "`toolpath` must be a whole number (its id) or a string (its id or name)")),
    };
    let shown_key = match &key {
        ToolpathKey::Id(id) => id.to_string(),
        ToolpathKey::Text(s) => s.clone(),
    };
    let tp = match &key {
        ToolpathKey::Id(id) => routing.job.toolpaths.iter().find(|t| t.id == ToolpathId(*id)),
        ToolpathKey::Text(s) => routing
            .job
            .toolpaths
            .iter()
            .find(|t| t.id.0.to_string() == *s)
            .or_else(|| routing.job.toolpaths.iter().find(|t| t.name.trim().eq_ignore_ascii_case(s))),
    }
    .ok_or_else(|| {
        let names: Vec<&str> = routing.job.toolpaths.iter().map(|t| t.name.as_str()).collect();
        if names.is_empty() {
            bad(PATHS, format!("no toolpath `{shown_key}`: the job has no toolpaths yet"))
        } else {
            // The list is capped as the tool commands' lists are (review P4.3's nit 3): a job
            // at the most it keeps would otherwise join every name into the refusal.
            let more = names.len().saturating_sub(NAMED_IN_ERRORS);
            let shown = names.iter().take(NAMED_IN_ERRORS).copied().collect::<Vec<_>>().join(", ");
            let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
            bad(PATHS, format!("no toolpath `{shown_key}`; its toolpaths: {shown}{tail}"))
        }
    })?;

    check_found(s, &tp.sources, PATHS)?;
    let regions = regions_of(s, tp, PATHS)?;
    let ops: Vec<Op> = compute(&tp.kind, &tp.name, &Geometry::Regions(&regions)).map_err(|e| bad(PATHS, e.0))?;

    // The last line of defence (review P4.3's finding 1): the bounds in `compute::check` and the
    // work budget in `compute` (the re-review's finding 2) keep ordinary jobs far below this, and
    // a result past it would be tens of megabytes of JSON in one synchronous call, so it is
    // refused rather than serialised.
    let moves: usize = ops.iter().map(|o| o.toolpath.passes.iter().map(|pass| pass.moves.len()).sum::<usize>()).sum();
    if moves > MAX_REPORTED_MOVES {
        return Err(bad(
            PATHS,
            format!(
                "the toolpath computes {moves} moves, more than the {MAX_REPORTED_MOVES} `paths` reports in one call: give the tool a deeper pass or cut shallower"
            ),
        ));
    }

    let deepest = ops.iter().map(|o| o.toolpath.deepest()).fold(0.0, f64::max);
    let cut_length = ops.iter().map(|o| o.toolpath.cut_length()).sum();
    // The tool's own checks and the operations' warnings (the writer's `check_tools`); the
    // job-against-material checks (`check_against`) read machine coordinates and come with the
    // placement, a later P4.3 PR.
    let checks = solidcraft_feature_routing::check_tools(&ops);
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
            warnings: o.toolpath.warnings.clone(),
        })
        .collect();
    value_of(&ToolpathPaths { toolpath: tp.id.0, name: tp.name.clone(), ops, deepest, cut_length, checks }, PATHS)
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
/// and machine's cutting data (`tool_for`), the same pick the tool commands read. A design file
/// can hold a tool number clash (`check()` never looks at numbers, review P4.2's carry): a
/// toolpath copying a number another tool holds would post an ambiguous `T` word, so the clash is
/// refused here, the way `routing.tool.edit` refuses a clashing number.
fn picked_tool(tools: &ToolSnapshot, key: &str, pair: &JobPair, cmd: &str) -> Result<Tool> {
    let at = index_of(tools, key, pair, cmd)?;
    // The index came from a lookup on this slice, so it holds; `.get` is the crash-safety
    // rule's form (review P4.3's nit 5).
    let Some(found) = tools.tools.get(at) else {
        return Err(bad(cmd, format!("the design's tools changed under the call: no tool `{key}`")));
    };
    if let Some(n) = found.number_on(pair.machine())
        && let Some(other) = tools.tools.iter().find(|o| o.id != found.id && o.number_on(pair.machine()) == Some(n))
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
    let material = pair.material.clone().unwrap_or_default();
    Ok(found.tool_for(&material, pair.machine()))
}

/// The tool kind as a person reads it (review P4.3's nit 1: the P2.2 carry asks for "end mill"
/// and "V-bit" in messages, never the Rust names).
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
    }
}

/// A name as given: trimmed, not empty, not too long, and no other toolpath's (any case).
fn checked_name(name: &str, job: &Job, except: Option<ToolpathId>, cmd: &str) -> Result<String> {
    if name.is_empty() {
        return Err(bad(cmd, "`name` must not be empty"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(bad(cmd, format!("`name` is longer than {MAX_NAME} characters")));
    }
    if job.toolpaths.iter().any(|t| Some(t.id) != except && t.name.trim().eq_ignore_ascii_case(name)) {
        return Err(bad(cmd, format!("the job already has a toolpath named `{name}`")));
    }
    Ok(name.to_string())
}

/// Every source found, the list's rule (P3.2): a lost, ambiguous, suppressed or failed source is
/// refused with the status's why, never computed from a guess.
fn check_found(s: &Session, sources: &[SourceRef], cmd: &str) -> Result<()> {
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

/// The regions the toolpath's sources resolve to now: every source a `profiles` source (the kinds
/// computed so far cut profiles), each found (checked before this), chained at [`SOURCE_STEP`].
/// An empty pick is every closed profile of the sketch, nested ones left out as `inked_regions`
/// leaves them (the counter of an "O"); a pick is the profiles its curves bound, as upstream's
/// `picked_regions` took them. Upstream's messages: `job.rs`'s `compute`.
fn regions_of(s: &Session, tp: &ToolpathDef, cmd: &str) -> Result<Vec<Region>> {
    if tp.sources.is_empty() {
        return Err(bad(cmd, format!("{}: the toolpath has no sources: pick what it cuts", tp.name)));
    }
    let model = s.model.state();
    let mut out: Vec<Region> = Vec::new();
    for source in &tp.sources {
        let (sketch, loops) = match source {
            SourceRef::Profiles { sketch, loops } => (sketch, loops),
            SourceRef::Curves { .. } => {
                return Err(bad(cmd, format!("a {} cuts sketch profiles; this source is a curve pick", tp.kind.label())));
            }
            SourceRef::Body { .. } => {
                return Err(bad(cmd, format!("a {} cuts sketch profiles; this source is a body", tp.kind.label())));
            }
        };
        let Some(ss) = model.sketch(*sketch) else {
            // The status check ran on the same design and model and said found; the sketch is
            // there. A design change cannot happen inside one call, so this is the defensive
            // answer, never a retarget.
            return Err(bad(cmd, format!("sketch feature {sketch} is gone (it was deleted): pick it again")));
        };
        if loops.is_empty() {
            let profiles: Vec<SketchProfile> = ss.profiles.iter().map(sketch_profile).collect();
            let (regions, _skipped) = inked_regions(&profiles, SOURCE_STEP).map_err(|e| bad(cmd, format!("sketch `{}`: {e}", ss.name)))?;
            if regions.is_empty() {
                return Err(bad(cmd, format!("{}: sketch '{}' has no closed profiles", tp.name, ss.name)));
            }
            out.extend(regions);
        } else {
            for curves in loops {
                let i = profile_by_curves(&ss.profiles, curves)
                    .map_err(|e| bad(cmd, format!("no profile of sketch `{}` is bounded by exactly the curves {curves:?} ({e:?})", ss.name)))?;
                // The index came from a lookup on this slice, so it holds; `.get` is the
                // crash-safety rule's form (review P4.3's nit 5).
                let Some(picked) = ss.profiles.get(i) else {
                    return Err(bad(cmd, format!("profile {i} of sketch `{}` is gone (it was deleted): pick it again", ss.name)));
                };
                let (regions, _skipped) =
                    inked_regions(&[sketch_profile(picked)], SOURCE_STEP).map_err(|e| bad(cmd, format!("sketch `{}`: {e}", ss.name)))?;
                out.extend(regions);
            }
        }
    }
    Ok(out)
}

/// One of a sketch's solved profiles as the maths' [`SketchProfile`]: its region's loops' exact
/// segments. The flattening and chaining are `inked_regions`' (solidcore), not this crate's.
fn sketch_profile(p: &solidcraft_sketch::Profile) -> SketchProfile {
    SketchProfile { outer: p.region.outer.segs.clone(), holes: p.region.holes.iter().map(|h| h.segs.clone()).collect() }
}

/// The toolpath's entry as `routing.list` reports it, with the state the design's sources and
/// setups leave it in (P3.3).
fn entry_of(s: &Session, tp: &ToolpathDef, cmd: &str) -> Result<ToolpathEntry> {
    let model = s.model.state();
    let Some(routing) = s.doc.routing.as_ref() else {
        return Err(EngineError::Internal(cmd.to_string(), "the toolpath's routing section is missing".into()));
    };
    let (state, why) = match toolpath_state(&s.doc, &model, &routing.setup, tp) {
        ToolpathState::UpToDate => (RoutingToolpathState::UpToDate, None),
        ToolpathState::Stale => (RoutingToolpathState::Stale, None),
        ToolpathState::NeverComputed => (RoutingToolpathState::NeverComputed, None),
        ToolpathState::NeedsAttention(w) => (RoutingToolpathState::NeedsAttention, Some(w)),
    };
    Ok(ToolpathEntry {
        id: tp.id.0,
        name: tp.name.clone(),
        kind: serde_json::to_value(&tp.kind)
            .map_err(|e| EngineError::Internal(cmd.to_string(), format!("the toolpath's kind could not be serialized: {e}")))?,
        sources: tp.sources.len(),
        state,
        why,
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

fn direction(v: RoutingDirection) -> Direction {
    match v {
        RoutingDirection::Climb => Direction::Climb,
        RoutingDirection::Conventional => Direction::Conventional,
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

/// The contract's source as the design holds it: the same reference, so the command refuses a
/// field the model does not have rather than dropping it and cutting something else.
fn source_model(r: &RoutingSourceRef) -> SourceRef {
    match r {
        RoutingSourceRef::Profiles { sketch, loops } => SourceRef::Profiles { sketch: *sketch, loops: loops.clone() },
        RoutingSourceRef::Curves { sketch, curves } => SourceRef::Curves { sketch: *sketch, curves: curves.clone() },
        RoutingSourceRef::Body { name, seen_pieces } => SourceRef::Body { name: name.clone(), seen_pieces: seen_pieces.clone() },
    }
}
