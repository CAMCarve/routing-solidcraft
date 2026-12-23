//! `routing.toolpath.regenerate`: computes the toolpaths whose inputs changed, or that were never
//! computed, in the background, and adopts what finished. `routing.toolpath.adopt` is the window's
//! per-frame tick's call: it adopts a finished background regeneration without queuing anything.
//!
//! A call first adopts the session's finished regeneration: each result whose toolpath's inputs
//! still match the fingerprint it was computed from is kept (`RoutingPaths`) and its fingerprint
//! written into the design; a result from inputs that changed since is dropped,
//! and the toolpath is queued again. A fingerprint is what was computed, not an edit: writing it
//! is no undo step, and what could be redone still can be (CAMCarve/routing#120). Then it queues the toolpaths asked for (one, or all) that are
//! stale, never computed, or up to date with no kept result, skips those up to date and those
//! that need attention (a lost source is never computed from a guess), and starts a worker on a
//! snapshot of the design: the design's `Arc` and the model's, so an edit made meanwhile never
//! reaches it. The worker checks a cancel flag before each toolpath and during a 3D one; a cancelled or failed result
//! is never adopted. `wait` runs the queue in place and adopts it in the same call (scripts and
//! tests, and a toolpath form's OK, whose moves its preview kept already; the window otherwise never
//! waits), as does a build with no threads (the browser). With a regeneration under way a call
//! starts nothing, but still writes the toolpaths whose moves are kept as computed. `missing` queues
//! only the toolpaths that are up to date with no kept result: a design just opened has the
//! fingerprints it was saved with and no moves, and computing them changes nothing in it.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::canvas::Canvas;
use solidcraft_doc::routing::RoutingJob;
use solidcraft_doc::routing_fingerprint::{ToolpathState, fingerprint, toolpath_state};
use solidcraft_doc::routing_place::shown_setup;
use solidcraft_doc::{Document, ModelState};
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{RegenerateResult, RegeneratedToolpath};
use solidcraft_engine::{Result, Session};
use solidcraft_feature_routing::{Fingerprint, Regenerated, Regeneration, ToolpathDef, ToolpathId};

use crate::toolpaths::{computed_in, find_toolpath};
use crate::{opt_bool, reject_unknown_fields, value_of};

pub(crate) const REGENERATE: &str = "routing.toolpath.regenerate";
pub(crate) const ADOPT: &str = "routing.toolpath.adopt";
const KEYS: &[&str] = &["toolpath", "wait", "cancel", "missing"];

pub(crate) fn run_regenerate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = REGENERATE;
    reject_unknown_fields(p, cmd, KEYS)?;
    let wait = opt_bool(p, "wait", cmd)?.unwrap_or(false);
    let cancel = opt_bool(p, "cancel", cmd)?.unwrap_or(false);
    let missing = opt_bool(p, "missing", cmd)?.unwrap_or(false);
    let routing = s.doc.routing.clone().unwrap_or_default();
    // The toolpaths asked for, checked before anything changes.
    let asked: Vec<ToolpathDef> = match p.get("toolpath") {
        None | Some(Value::Null) => routing.job.toolpaths.clone(),
        Some(key) => vec![find_toolpath(&routing.job.toolpaths, key, cmd)?.clone()],
    };
    if cancel {
        if wait {
            return Err(bad(cmd, "`cancel` stops the regeneration under way; it does not start one, so `wait` has nothing to wait for"));
        }
        let running = s.routing_paths.running();
        if let Some(job) = &running {
            job.cancel();
        }
        let mut reply = RegenerateResult { running: running.is_some_and(|j| !j.finished()), ..RegenerateResult::default() };
        adopt_finished(s, &mut reply);
        return value_of(&reply, cmd);
    }

    let mut reply = RegenerateResult::default();
    adopt_finished(s, &mut reply);
    // One regeneration at a time: with one under way nothing new is computed, and the next call
    // adopts it. A toolpath whose moves are kept already is written as computed all the same.
    let busy = s.routing_paths.running().is_some();

    // The queue, from the design as it is now (after any adoption above).
    let doc = Arc::clone(&s.doc);
    let model = s.model.state();
    let hidden = s.hidden_body_names();
    let setup = doc.routing.as_ref().map(|r| shown_setup(&model, &doc.canvases, &r.setup, &r.job, &hidden)).unwrap_or_default();
    let mut queue: Vec<(ToolpathId, Fingerprint, ToolpathDef)> = Vec::new();
    let mut from_kept: Vec<(ToolpathId, Fingerprint)> = Vec::new();
    for asked in &asked {
        // Re-read: an adoption may have written its fingerprint.
        let Some(tp) = doc.routing.as_ref().and_then(|r| r.job.toolpaths.iter().find(|t| t.id == asked.id)) else {
            continue;
        };
        let entry = |why: Option<String>| RegeneratedToolpath { id: tp.id.0, name: tp.name.clone(), why };
        match toolpath_state(&doc, &model, &setup, tp) {
            ToolpathState::NeedsAttention(why) => reply.skipped.push(entry(Some(why))),
            ToolpathState::Stale | ToolpathState::NeverComputed if missing => {}
            state => {
                let cut = doc.routing.as_ref().map_or_else(|| tp.clone(), |r| r.tools.for_job(tp, &setup));
                let Ok(inputs) = fingerprint(&model, &doc.canvases, &setup, &cut) else {
                    reply.skipped.push(entry(Some("its inputs could not be read".into())));
                    continue;
                };
                if s.routing_paths.get(tp.id, &inputs).is_some() {
                    // Kept from before (an undo back to it, or `paths` computed it): nothing to
                    // compute; a fingerprint the design lacks is written as an adoption is.
                    if matches!(state, ToolpathState::UpToDate) {
                        reply.up_to_date.push(entry(None));
                    } else {
                        reply.adopted.push(entry(None));
                        from_kept.push((tp.id, inputs));
                    }
                } else {
                    reply.queued.push(entry(None));
                    queue.push((tp.id, inputs, cut));
                }
            }
        }
    }
    write_inputs(s, from_kept);
    if busy {
        reply.running = true;
        reply.queued.clear();
        return value_of(&reply, cmd);
    }
    if queue.is_empty() {
        return value_of(&reply, cmd);
    }

    let job = Arc::new(Regeneration::from_queue(&queue));
    s.routing_paths.start(Arc::clone(&job));
    let paths = Arc::clone(&s.routing_paths);
    let work = move || {
        job.run(&queue, |tp| {
            paths.counted();
            computed_in(&model, &doc.canvases, &setup, tp, REGENERATE, &|| job.is_cancelled()).map_err(|e| e.to_string())
        })
    };
    if wait || !spawn(work.clone()) {
        work();
        adopt_finished(s, &mut reply);
    } else {
        reply.running = true;
    }
    value_of(&reply, cmd)
}

/// `routing.toolpath.adopt`: adopts the session's finished background regeneration into the
/// design, without queuing or computing anything — the window's per-frame tick's call, and the
/// answer for a script that wants the results to land now. A regeneration still under way is
/// left alone (`running` says so); a cancelled run adopts nothing ([`adopt_finished`]).
pub(crate) fn run_adopt(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = ADOPT;
    reject_unknown_fields(p, cmd, &[])?;
    let mut reply = RegenerateResult::default();
    adopt_finished(s, &mut reply);
    reply.running = s.routing_paths.running().is_some_and(|job| !job.finished());
    value_of(&reply, cmd)
}

/// Starts `work` on a named worker thread; false when there is none to be had (a build without
/// threads, or one the system refuses), for the caller to run it in place.
#[cfg(not(target_arch = "wasm32"))]
fn spawn(work: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new().name("routing-paths".into()).spawn(work).is_ok()
}

#[cfg(target_arch = "wasm32")]
fn spawn(_work: impl FnOnce() + Send + 'static) -> bool {
    false
}

/// Adopts the session's finished regeneration into the design and the kept results: a result
/// whose toolpath's inputs still match is kept and its fingerprint written; a result from changed inputs is dropped (the toolpath
/// stays stale, and is queued again); a failure is reported. A cancelled run adopts nothing.
fn adopt_finished(s: &mut Session, reply: &mut RegenerateResult) {
    let Some(job) = s.routing_paths.take_finished() else {
        return;
    };
    if job.is_cancelled() {
        reply.cancelled = true;
        return;
    }
    let model = s.model.state();
    let Some(routing) = s.doc.routing.clone() else {
        return;
    };
    // The canvases' pictures are shared, not copied: a clone is a handful of reference counts.
    let canvases = s.doc.canvases.clone();
    let hidden = s.hidden_body_names();
    let mut writes: Vec<(ToolpathId, Fingerprint)> = Vec::new();
    for Regenerated { id, inputs, outcome } in job.results() {
        let Some(tp) = routing.job.toolpaths.iter().find(|t| t.id == id) else {
            continue;
        };
        let entry = |why: Option<String>| RegeneratedToolpath { id: id.0, name: tp.name.clone(), why };
        match outcome {
            Err(why) => reply.failed.push(entry(Some(why))),
            Ok(ops) => {
                if current(&model, &canvases, &routing, tp, &hidden).as_ref() != Some(&inputs) {
                    reply.discarded.push(entry(Some("its inputs changed while it was computed".into())));
                    continue;
                }
                s.routing_paths.keep(id, inputs.clone(), ops);
                if tp.inputs.as_ref() != Some(&inputs) {
                    writes.push((id, inputs));
                }
                reply.adopted.push(entry(None));
            }
        }
    }
    write_inputs(s, writes);
}

/// Writes each toolpath's adopted fingerprint into the design.
fn write_inputs(s: &mut Session, writes: Vec<(ToolpathId, Fingerprint)>) {
    if writes.is_empty() {
        return;
    }
    let doc: &mut Document = Arc::make_mut(&mut s.doc);
    let job = &mut doc.routing.get_or_insert_with(RoutingJob::default).job;
    for (id, inputs) in writes {
        if let Some(tp) = job.toolpaths.iter_mut().find(|t| t.id == id) {
            tp.inputs = Some(inputs);
        }
    }
}

/// The toolpath's inputs' fingerprint now.
fn current(model: &ModelState, canvases: &[Canvas], routing: &RoutingJob, tp: &ToolpathDef, hidden: &BTreeSet<String>) -> Option<Fingerprint> {
    let placed = shown_setup(model, canvases, &routing.setup, &routing.job, hidden);
    fingerprint(model, canvases, &placed, &routing.tools.for_job(tp, &routing.setup)).ok()
}
