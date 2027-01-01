//! The toolpath list's own commands: `routing.toolpath.rename`, `.move`, `.reorder`, `.delete`, `.enable`,
//! `.update_tools`, `.merge` and `.unmerge`. A
//! toolpath's parameters, tool and sources change through its kind's command with its `id`; these
//! change its name, its place in the cutting order, whether it is in the job at all, whether the
//! export takes it, or which it is cut in one go with. Each is one undo step
//! and refuses without changing the design.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::routing::{MAX_TOOLPATHS, RoutingJob};
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{MergeEntry, RoutingMergeOrder, ToolpathList, ToolpathMerged, ToolpathSaved};
use solidcraft_engine::{Result, Sel, Session};
use solidcraft_feature_routing::{Job, Merge, MergeOrder, ToolpathDef, ToolpathId, cannot_merge};

use crate::export::MAX_NAMED;
use crate::toolpaths::{checked_name, entry_of, find_toolpath, tools_fit};
use crate::{opt_bool, opt_count, opt_enum, opt_str, reject_unknown_fields, value_of};

pub(crate) const RENAME: &str = "routing.toolpath.rename";
pub(crate) const MOVE: &str = "routing.toolpath.move";
pub(crate) const REORDER: &str = "routing.toolpath.reorder";
pub(crate) const DELETE: &str = "routing.toolpath.delete";
pub(crate) const ENABLE: &str = "routing.toolpath.enable";
pub(crate) const UPDATE_TOOLS: &str = "routing.toolpath.update_tools";
pub(crate) const DUPLICATE: &str = "routing.toolpath.duplicate";
pub(crate) const MERGE: &str = "routing.toolpath.merge";
pub(crate) const UNMERGE: &str = "routing.toolpath.unmerge";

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

/// Refuses a change of the cutting order that would leave a finishing pocket ahead of the pocket it
/// finishes: one that could be cut before stays so.
fn finishes_kept(before: &Job, after: &Job, cmd: &str) -> Result<()> {
    let was = before.finishing_problems();
    let now: Vec<String> = after.finishing_problems().into_iter().filter(|why| !was.contains(why)).collect();
    if now.is_empty() { Ok(()) } else { Err(bad(cmd, format!("that order can't be cut: {}", now.join("; ")))) }
}

pub(crate) fn run_rename(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, RENAME)?;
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
    reject_unknown_fields(p, MOVE)?;
    let routing = job_of(s, MOVE)?;
    let key = key_of(p, MOVE)?;
    let id = find_toolpath(&routing.job.toolpaths, &key, MOVE)?.id;
    let last = routing.job.toolpaths.len().saturating_sub(1);
    let last_u32 = u32::try_from(last).unwrap_or(u32::MAX);
    let Some(to) = opt_count(p, "to", MOVE, 0, last_u32)? else {
        return Err(bad(MOVE, format!("`to` is required: the toolpath's new place in the cutting order, 0 (first) to {last}")));
    };
    let mut moved = routing.job.clone();
    moved.move_to(id, to as usize);
    finishes_kept(&routing.job, &moved, MOVE)?;
    let doc = Arc::make_mut(&mut s.doc);
    doc.routing.get_or_insert_with(RoutingJob::default).job = moved;
    listed(s, MOVE)
}

pub(crate) fn run_reorder(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, REORDER)?;
    let routing = job_of(s, REORDER)?;
    let toolpaths = &routing.job.toolpaths;
    let ids: Vec<ToolpathId> = match p.get("toolpaths") {
        Some(Value::Array(keys)) if !keys.is_empty() && keys.len() <= MAX_NAMED => {
            keys.iter().map(|key| find_toolpath(toolpaths, key, REORDER).map(|t| t.id)).collect::<Result<_>>()?
        }
        None | Some(Value::Null) => return Err(bad(REORDER, "`toolpaths` is required: the ids or names of the toolpaths to move")),
        Some(_) => return Err(bad(REORDER, format!("`toolpaths` must be a list of 1 to {MAX_NAMED} toolpath ids or names"))),
    };
    if let Some(twice) = ids.iter().enumerate().find_map(|(i, id)| ids[..i].contains(id).then_some(*id)) {
        return Err(bad(REORDER, format!("toolpath {} is listed twice in `toolpaths`", twice.0)));
    }
    let before = match p.get("before") {
        None | Some(Value::Null) => None,
        Some(key) => Some(find_toolpath(toolpaths, key, REORDER)?.id),
    };
    if before.is_some_and(|b| ids.contains(&b)) {
        return Err(bad(REORDER, "`before` is one of the toolpaths moved: name one that stays, or leave it out for the end"));
    }
    let order: Vec<ToolpathId> = toolpaths.iter().map(|t| t.id).collect();
    if solidcraft_feature_routing::moved_before(&order, &ids, before) != order {
        let mut moved = routing.job.clone();
        moved.move_before(&ids, before);
        finishes_kept(&routing.job, &moved, REORDER)?;
        let doc = Arc::make_mut(&mut s.doc);
        doc.routing.get_or_insert_with(RoutingJob::default).job = moved;
    }
    listed(s, REORDER)
}

pub(crate) fn run_delete(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, DELETE)?;
    let routing = job_of(s, DELETE)?;
    let key = key_of(p, DELETE)?;
    let tp = find_toolpath(&routing.job.toolpaths, &key, DELETE)?;
    let id = tp.id;
    let finishing: Vec<&str> = routing.job.finished_by(id).iter().map(|t| t.name.as_str()).collect();
    if !finishing.is_empty() {
        return Err(bad(
            DELETE,
            format!(
                "{} is finished by {}, which cut what it leaves: delete {} first, or have {} finish after another pocket",
                tp.name,
                finishing.join(" and "),
                if finishing.len() == 1 { "that" } else { "those" },
                if finishing.len() == 1 { "it" } else { "them" },
            ),
        ));
    }
    let doc = Arc::make_mut(&mut s.doc);
    let job = &mut doc.routing.get_or_insert_with(RoutingJob::default).job;
    job.remove(id);
    let left: Vec<_> = job.toolpaths.iter().map(|t| t.id).collect();
    s.routing_paths.retain_toolpaths(&left);
    // A selection of the deleted toolpath goes with it: the selection is not saved and is no undo
    // step, so it is simply dropped.
    s.selection.retain(|sel| !matches!(sel, Sel::Toolpath { id: gone } if *gone == id.0));
    listed(s, DELETE)
}

pub(crate) fn run_enable(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, ENABLE)?;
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
/// toolpath was made: the shape and its cutting data, as picking the tool again does. Refused when
/// the toolpath can't be cut with the new shape, or nothing has changed.
pub(crate) fn run_update_tools(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, UPDATE_TOOLS)?;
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

/// A copy of a toolpath: its kind, parameters, sources and side, turned on, under the name given or
/// the next free name of its kind, placed right after it in the cutting order, in one undo step. A
/// result the original has kept for its inputs is kept for the copy too, so the copy is up to date
/// and drawn at once; without one, the copy is never computed.
pub(crate) fn run_duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, DUPLICATE)?;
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

/// Merges toolpaths, or with `id` changes a merge: which are cut in one go, under what name and in
/// which order. They come together in the list, after the first of them. One undo step.
pub(crate) fn run_merge(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, MERGE)?;
    let routing = job_of(s, MERGE)?;
    let mut job = routing.job.clone();
    let old = match p.get("id") {
        None | Some(Value::Null) => None,
        Some(key) => Some(find_merge(&job, key, "id", MERGE)?.clone()),
    };
    let ids: Vec<ToolpathId> = match p.get("toolpaths") {
        None | Some(Value::Null) => match &old {
            Some(m) => m.toolpaths.clone(),
            None => return Err(bad(MERGE, "`toolpaths` is required: the ids or names of two toolpaths or more")),
        },
        Some(Value::Array(keys)) if keys.len() <= MAX_NAMED => {
            keys.iter().map(|key| find_toolpath(&job.toolpaths, key, MERGE).map(|t| t.id)).collect::<Result<_>>()?
        }
        Some(_) => return Err(bad(MERGE, format!("`toolpaths` must be a list of toolpath ids or names, at most {MAX_NAMED}"))),
    };
    let order = match opt_enum::<RoutingMergeOrder>(p, "order", MERGE)? {
        Some(RoutingMergeOrder::Listed) => MergeOrder::Listed,
        Some(RoutingMergeOrder::Shortest) => MergeOrder::Shortest,
        None => old.as_ref().map(|m| m.order).unwrap_or_default(),
    };
    // Without the merge being changed, whose name and toolpaths are its own to keep.
    job.merges.retain(|m| Some(m.id) != old.as_ref().map(|o| o.id));
    let members: Vec<&ToolpathDef> = job.toolpaths.iter().filter(|t| ids.contains(&t.id)).collect();
    if members.len() < 2 {
        return Err(bad(MERGE, "a merge needs two toolpaths or more"));
    }
    for tp in &members {
        if let Some(m) = job.merge_of(tp.id) {
            return Err(bad(MERGE, format!("{} is already merged, in {}: take that apart first (routing.toolpath.unmerge)", tp.name, m.name)));
        }
    }
    if let Some(why) = cannot_merge(&members) {
        return Err(bad(MERGE, why));
    }
    let toolpaths: Vec<ToolpathId> = members.iter().map(|t| t.id).collect();
    let name = match (opt_str(p, "name", MERGE)?, &old) {
        (Some(given), _) => checked_name(given.trim(), &job, None, MERGE)?,
        (None, Some(m)) => m.name.clone(),
        (None, None) => job.fresh_name("Merged"),
    };
    let next = s.doc.next_id.checked_add(1).ok_or_else(|| bad(MERGE, "the design's identifier space is exhausted"))?;
    let merge = Merge { id: old.as_ref().map_or(s.doc.next_id, |m| m.id), name, toolpaths, order };
    // Together, where the first is.
    let first = job.toolpaths.iter().position(|t| merge.toolpaths.contains(&t.id)).unwrap_or(0);
    let (together, rest): (Vec<_>, Vec<_>) = job.toolpaths.drain(..).partition(|t| merge.toolpaths.contains(&t.id));
    job.toolpaths = rest;
    job.toolpaths.splice(first..first, together);
    finishes_kept(&routing.job, &job, MERGE)?;
    job.merges.push(merge.clone());
    let doc = Arc::make_mut(&mut s.doc);
    if old.is_none() {
        doc.next_id = next;
    }
    doc.routing.get_or_insert_with(RoutingJob::default).job = job;
    let ToolpathList { toolpaths } = list_of(s, MERGE)?;
    let job = s.doc.routing.as_ref().map(|r| &r.job);
    let merge = job.map_or_else(|| merge_entry(&Job::default(), &merge), |job| merge_entry(job, &merge));
    value_of(&ToolpathMerged { merge, toolpaths }, MERGE)
}

/// Takes a merge apart: its toolpaths stay as they are, cut one by one again.
pub(crate) fn run_unmerge(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, UNMERGE)?;
    let routing = job_of(s, UNMERGE)?;
    let id = find_merge(&routing.job, p.get("merge").unwrap_or(&Value::Null), "merge", UNMERGE)?.id;
    let doc = Arc::make_mut(&mut s.doc);
    doc.routing.get_or_insert_with(RoutingJob::default).job.merges.retain(|m| m.id != id);
    listed(s, UNMERGE)
}

/// The merge `key` names: by its id, else by its name in any case.
fn find_merge<'a>(job: &'a Job, key: &Value, field: &str, cmd: &str) -> Result<&'a Merge> {
    let found = match key {
        Value::Number(n) => job.merges.iter().find(|m| Some(m.id) == n.as_u64()),
        Value::String(t) => {
            let t = t.trim();
            job.merges.iter().find(|m| m.id.to_string() == t).or_else(|| job.merges.iter().find(|m| m.name.trim().eq_ignore_ascii_case(t)))
        }
        _ => return Err(bad(cmd, format!("`{field}` is required: the id or name of merged toolpaths"))),
    };
    found.ok_or_else(|| bad(cmd, format!("the job has no merged toolpaths `{}`", key.as_str().map_or_else(|| key.to_string(), str::to_string))))
}

/// A merge as `routing.list` reports it, its toolpaths in cutting order.
pub(crate) fn merge_entry(job: &Job, m: &Merge) -> MergeEntry {
    let members: Vec<&ToolpathDef> = job.toolpaths.iter().filter(|t| m.toolpaths.contains(&t.id)).collect();
    MergeEntry {
        id: m.id,
        name: m.name.clone(),
        toolpaths: members.iter().map(|t| t.id.0).collect(),
        order: match m.order {
            MergeOrder::Listed => RoutingMergeOrder::Listed,
            MergeOrder::Shortest => RoutingMergeOrder::Shortest,
        },
        why: cannot_merge(&members),
    }
}

/// The job's toolpaths as `routing.list` reports them, in cutting order.
fn listed(s: &Session, cmd: &str) -> Result<Value> {
    value_of(&list_of(s, cmd)?, cmd)
}

fn list_of(s: &Session, cmd: &str) -> Result<ToolpathList> {
    let defs = s.doc.routing.as_ref().map(|r| r.job.toolpaths.clone()).unwrap_or_default();
    let mut toolpaths = Vec::with_capacity(defs.len());
    for tp in &defs {
        toolpaths.push(entry_of(s, tp, cmd)?);
    }
    Ok(ToolpathList { toolpaths })
}
