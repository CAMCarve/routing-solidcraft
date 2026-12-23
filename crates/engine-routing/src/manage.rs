//! The toolpath list's own commands: `routing.toolpath.rename`, `.move`, `.delete`, `.enable` and
//! `.update_tools`. A
//! toolpath's parameters, tool and sources change through its kind's command with its `id`; these
//! change its name, its place in the cutting order, whether it is in the job at all, or whether the
//! export takes it. Each is one undo step
//! and refuses without changing the design.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::routing::{MAX_TOOLPATHS, RoutingJob};
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{ToolpathList, ToolpathSaved};
use solidcraft_engine::{Result, Sel, Session};
use solidcraft_feature_routing::{ToolpathDef, ToolpathId};

use crate::toolpaths::{checked_name, entry_of, find_toolpath, tools_fit};
use crate::{opt_bool, opt_count, opt_str, reject_unknown_fields, value_of};

pub(crate) const RENAME: &str = "routing.toolpath.rename";
pub(crate) const MOVE: &str = "routing.toolpath.move";
pub(crate) const DELETE: &str = "routing.toolpath.delete";
pub(crate) const ENABLE: &str = "routing.toolpath.enable";
pub(crate) const UPDATE_TOOLS: &str = "routing.toolpath.update_tools";
pub(crate) const DUPLICATE: &str = "routing.toolpath.duplicate";
const RENAME_KEYS: &[&str] = &["toolpath", "name"];
const MOVE_KEYS: &[&str] = &["toolpath", "to"];
const DELETE_KEYS: &[&str] = &["toolpath"];
const ENABLE_KEYS: &[&str] = &["toolpath", "enabled"];
const UPDATE_TOOLS_KEYS: &[&str] = &["toolpath"];
const DUPLICATE_KEYS: &[&str] = &["toolpath", "name"];

/// The design's routing job, or a refusal naming the command: these act on a toolpath, so a
/// design without a job has none to act on.
fn job_of(s: &Session, cmd: &str) -> Result<RoutingJob> {
    s.doc.routing.clone().ok_or_else(|| bad(cmd, "the design has no routing job yet: no toolpath to change"))
}

/// The `toolpath` key, required.
fn key_of(p: &Value, cmd: &str) -> Result<Value> {
    match p.get("toolpath") {
        None | Some(Value::Null) => Err(bad(cmd, "`toolpath` is required: its id or name")),
        Some(v) => Ok(v.clone()),
    }
}

pub(crate) fn run_rename(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, RENAME, RENAME_KEYS)?;
    let routing = job_of(s, RENAME)?;
    let key = key_of(p, RENAME)?;
    let tp = find_toolpath(&routing.job.toolpaths, &key, RENAME)?.clone();
    let Some(given) = opt_str(p, "name", RENAME)? else {
        return Err(bad(RENAME, "`name` is required: the toolpath's new name"));
    };
    let name = checked_name(given.trim(), &routing.job, Some(tp.id), RENAME)?;
    let doc = Arc::make_mut(&mut s.doc);
    let job = &mut doc.routing.get_or_insert_with(RoutingJob::default).job;
    let mut renamed = tp;
    renamed.name = name;
    job.upsert(renamed.clone());
    let entry = entry_of(s, &renamed, RENAME)?;
    value_of(&ToolpathSaved { toolpath: entry }, RENAME)
}

pub(crate) fn run_move(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, MOVE, MOVE_KEYS)?;
    let routing = job_of(s, MOVE)?;
    let key = key_of(p, MOVE)?;
    let id = find_toolpath(&routing.job.toolpaths, &key, MOVE)?.id;
    let last = routing.job.toolpaths.len().saturating_sub(1);
    let last_u32 = u32::try_from(last).unwrap_or(u32::MAX);
    let Some(to) = opt_count(p, "to", MOVE, 0, last_u32)? else {
        return Err(bad(MOVE, format!("`to` is required: the toolpath's new place in the cutting order, 0 (first) to {last}")));
    };
    let doc = Arc::make_mut(&mut s.doc);
    doc.routing.get_or_insert_with(RoutingJob::default).job.move_to(id, to as usize);
    listed(s, MOVE)
}

pub(crate) fn run_delete(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, DELETE, DELETE_KEYS)?;
    let routing = job_of(s, DELETE)?;
    let key = key_of(p, DELETE)?;
    let id = find_toolpath(&routing.job.toolpaths, &key, DELETE)?.id;
    let doc = Arc::make_mut(&mut s.doc);
    let job = &mut doc.routing.get_or_insert_with(RoutingJob::default).job;
    job.remove(id);
    let left: Vec<_> = job.toolpaths.iter().map(|t| t.id).collect();
    s.routing_paths.retain_toolpaths(&left);
    // A selection of the deleted toolpath goes with it: the selection is not saved and is no
    // undo step, so it is simply dropped (Routing plan §8.2).
    s.selection.retain(|sel| !matches!(sel, Sel::Toolpath { id: gone } if *gone == id.0));
    listed(s, DELETE)
}

pub(crate) fn run_enable(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, ENABLE, ENABLE_KEYS)?;
    let routing = job_of(s, ENABLE)?;
    let key = key_of(p, ENABLE)?;
    let tp = find_toolpath(&routing.job.toolpaths, &key, ENABLE)?.clone();
    let Some(enabled) = opt_bool(p, "enabled", ENABLE)? else {
        return Err(bad(ENABLE, "`enabled` is required: true to export the toolpath, false to leave it out"));
    };
    let mut changed = tp;
    changed.enabled = enabled;
    let doc = Arc::make_mut(&mut s.doc);
    doc.routing.get_or_insert_with(RoutingJob::default).job.upsert(changed.clone());
    let entry = entry_of(s, &changed, ENABLE)?;
    value_of(&ToolpathSaved { toolpath: entry }, ENABLE)
}

/// Gives the toolpath the design's tools as they are now, where one's shape has changed since the
/// toolpath was made (CAMCarve/routing#113): the shape and its cutting data, as picking the tool
/// again does. Refused when the toolpath can't be cut with the new shape, or nothing has changed.
pub(crate) fn run_update_tools(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, UPDATE_TOOLS, UPDATE_TOOLS_KEYS)?;
    let routing = job_of(s, UPDATE_TOOLS)?;
    let key = key_of(p, UPDATE_TOOLS)?;
    let mut tp = find_toolpath(&routing.job.toolpaths, &key, UPDATE_TOOLS)?.clone();
    if !routing.tools.update_tools(&mut tp, &routing.setup) {
        return Err(bad(UPDATE_TOOLS, format!("{}'s tools have the shape they had when it was made: nothing to update", tp.name)));
    }
    tools_fit(&tp.kind).map_err(|e| bad(UPDATE_TOOLS, format!("{} cannot be cut with its tools as they are now: {e}", tp.name)))?;
    let doc = Arc::make_mut(&mut s.doc);
    doc.routing.get_or_insert_with(RoutingJob::default).job.upsert(tp.clone());
    let entry = entry_of(s, &tp, UPDATE_TOOLS)?;
    value_of(&ToolpathSaved { toolpath: entry }, UPDATE_TOOLS)
}

/// A copy of a toolpath (owner, 2026-12-13): its kind, parameters, sources and side, turned on,
/// under the name given or the next free name of its kind, placed right after it in the cutting
/// order, in one undo step. A result the original has kept for its inputs is kept for the copy
/// too, so the copy is up to date and drawn at once; without one, the copy is never computed.
pub(crate) fn run_duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, DUPLICATE, DUPLICATE_KEYS)?;
    let routing = job_of(s, DUPLICATE)?;
    let key = key_of(p, DUPLICATE)?;
    let original = find_toolpath(&routing.job.toolpaths, &key, DUPLICATE)?.clone();
    if routing.job.toolpaths.len() >= MAX_TOOLPATHS {
        return Err(bad(DUPLICATE, format!("the job already has {MAX_TOOLPATHS} toolpaths, the most it keeps")));
    }
    let name = match opt_str(p, "name", DUPLICATE)? {
        Some(given) => checked_name(given.trim(), &routing.job, None, DUPLICATE)?,
        None => routing.job.fresh_name(original.kind.label()),
    };
    let id = ToolpathId(s.doc.next_id);
    let next = s.doc.next_id.checked_add(1).ok_or_else(|| bad(DUPLICATE, "the design's identifier space is exhausted"))?;
    let place = routing.job.toolpaths.iter().position(|t| t.id == original.id).map_or(routing.job.toolpaths.len(), |i| i + 1);
    let kept = original.inputs.as_ref().and_then(|inputs| s.routing_paths.get(original.id, inputs).map(|ops| (inputs.clone(), ops)));
    let copy = ToolpathDef { id, name, enabled: true, inputs: kept.as_ref().map(|(inputs, _)| inputs.clone()), ..original };
    let doc = Arc::make_mut(&mut s.doc);
    doc.next_id = next;
    let job = &mut doc.routing.get_or_insert_with(RoutingJob::default).job;
    job.upsert(copy.clone());
    job.move_to(id, place);
    if let Some((inputs, ops)) = kept {
        s.routing_paths.keep(id, inputs, ops);
    }
    let entry = entry_of(s, &copy, DUPLICATE)?;
    value_of(&ToolpathSaved { toolpath: entry }, DUPLICATE)
}

/// The job's toolpaths as `routing.list` reports them, in cutting order.
fn listed(s: &Session, cmd: &str) -> Result<Value> {
    let defs = s.doc.routing.as_ref().map(|r| r.job.toolpaths.clone()).unwrap_or_default();
    let mut toolpaths = Vec::with_capacity(defs.len());
    for tp in &defs {
        toolpaths.push(entry_of(s, tp, cmd)?);
    }
    value_of(&ToolpathList { toolpaths }, cmd)
}
