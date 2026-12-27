//! A toolpath regeneration computing beside the window: `routing.toolpath.regenerate` without
//! `wait` starts a worker, and until a call adopts the results the design still says stale — two
//! Regenerate clicks were the only way to land them. [`tick`] follows the job from its first frame:
//! it is a row of the operations panel (toolpaths done of how many) whose X stops it, and the frame
//! the job finishes, `routing.toolpath.adopt` lands its results into the design — one click's work,
//! and the Browser's rows flip to their truth by themselves (the overlay cache keys on the job).
//!
//! The job belongs to the engine session that started it. A tab switch stops this app tracking
//! it — without cancelling: the other design's session adopts its own results when it is shown
//! again, and this app picks the job up then, finished or not.
//!
//! A design just opened has its toolpaths' fingerprints and none of their moves, so its rows would
//! say up to date with nothing drawn. The tick computes those moves the same way, without being
//! asked; the design itself does not change.

use std::sync::Arc;

use serde_json::json;
use solidcraft_engine::feature_routing::{Fingerprint, Regeneration};

use crate::SolveApp;
use crate::operations::Outcome;

/// A regeneration computing on a worker, tracked for its adoption.
pub struct Regenerating {
    /// The engine session's job: its steps count the row, its flag stops it.
    pub(crate) job: Arc<Regeneration>,
    /// Names the operations-panel row, so a later regeneration is not taken for this one.
    pub(crate) serial: u64,
    /// The session it regenerates for: one in another tab is not this one's.
    session: u64,
}

/// The toolpaths [`compute_missing`] has asked for: the session, the toolpath and its inputs.
pub(crate) type Tried = std::collections::HashSet<(u64, u64, Fingerprint)>;

/// Computes, beside the window, the toolpaths that are up to date with no moves to draw. Each is
/// asked for once for its inputs: one that fails, or whose row's X was pressed, is left to
/// Regenerate. The browser build has no worker to compute on, so it leaves them all to Regenerate.
fn compute_missing(app: &mut SolveApp) {
    if cfg!(target_arch = "wasm32") || app.session.routing_paths.running().is_some() {
        return;
    }
    let statuses = crate::routing_overlay::statuses(app);
    if !statuses.iter().any(|s| s.missing) {
        return;
    }
    let uid = app.session.uid;
    let asked: Vec<_> = app
        .session
        .doc
        .routing
        .iter()
        .flat_map(|r| &r.job.toolpaths)
        .filter(|tp| statuses.iter().any(|s| s.id == tp.id.0 && s.missing))
        .filter_map(|tp| Some((uid, tp.id.0, tp.inputs.clone()?)))
        .collect();
    let before = app.routing_tried.len();
    app.routing_tried.extend(asked);
    if app.routing_tried.len() > before {
        // A refusal leaves the rows for Regenerate, whose own call says why.
        let _ = app.session.execute("routing.toolpath.regenerate", &json!({ "missing": true }));
    }
}

/// The operations-panel row's key for `m`.
pub(crate) fn key(m: &Regenerating) -> String {
    format!("routing:{}", m.serial)
}

/// Each frame: the regeneration ([`regeneration`]), then the toolpaths' times and attention
/// brought up to the design (worked out beside the window), and the export form's times with them.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    regeneration(app, ctx);
    crate::routing_facts::refresh(app, ctx);
    crate::dialogs_routing_export::fill_times(app);
}

/// Take up a regeneration the session has under way (or finished and not yet adopted), keep the
/// window drawing while one runs, and the frame it finishes, adopt its results into the design.
fn regeneration(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(m) = &app.routing_regenerating {
        let theirs = m.session == app.session.uid;
        if m.job.finished() || !theirs {
            let Some(m) = app.routing_regenerating.take() else { return };
            if theirs {
                let outcome = if m.job.is_cancelled() { Outcome::Cancelled } else { Outcome::Done };
                // The adoption writes the fingerprints, which is no undo step. A refusal here is a bug worth seeing — the results
                // stay for the next regenerate to adopt, and the row says why it failed.
                let (outcome, reply) = match app.run("routing.toolpath.adopt", json!({})) {
                    Ok(reply) => (outcome, Some(reply)),
                    Err(why) => (Outcome::Failed(why), None),
                };
                crate::operations::ended(app, &key(&m), outcome);
                // A G-code export that waited on this regeneration writes now, from what it kept.
                crate::dialogs_routing_export::resume(app, reply.as_ref());
            }
            // Another tab's job runs on for its own session, and this app owes it nothing: no
            // cancel, no row — it is picked up again when that design is shown.
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
    }
    if app.routing_regenerating.is_none() {
        compute_missing(app);
    }
    if app.routing_regenerating.is_none()
        && let Some(job) = app.session.routing_paths.running()
    {
        app.routing_regenerating = Some(Regenerating { job, serial: crate::operations::serial(), session: app.session.uid });
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    } else if app.routing_regenerating.is_none() && app.routing_export_pending.is_some() {
        // An export waiting on a regeneration that some other call adopted first (a Regenerate
        // click, the panel's Regenerate): nothing is left to wait for, so it goes on now.
        crate::dialogs_routing_export::resume(app, None);
    }
}

/// Stop the regeneration under way (Esc, or its row's X): it stops at its next toolpath, or
/// inside a 3D one, and nothing of it is adopted. `false` when none is running.
pub fn cancel(app: &mut SolveApp) -> bool {
    match &app.routing_regenerating {
        Some(m) if !m.job.is_cancelled() => {
            m.job.cancel();
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::scenario::Harness;
    use serde_json::{Value, json};

    fn run(h: &mut Harness, id: &str, p: Value) -> Value {
        h.app.session.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    /// A double-sided 100 × 50 sheet, a 3.175 mm Bit and a 40 × 10 rectangle at (10, 10), with an
    /// outside profile 3 mm deep, not yet computed — the Browser tests' fixture — and the
    /// toolpath's id.
    fn routed(h: &mut Harness) -> u64 {
        run(h, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "job_type": "double_sided"}));
        run(h, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
        let sketch = run(h, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].clone();
        run(h, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 20]}));
        run(h, "sketch.finish", json!({}));
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made =
            run(h, "routing.toolpath.profile", json!({"tool": "Bit", "sources": sources, "depth": 3.0, "ramp_angle_deg": 0.0, "material_side": 1}));
        made["toolpath"]["id"].as_u64().unwrap()
    }

    /// The state one toolpath's row carries — the same build the overlay's lines come from.
    fn state_of(h: &Harness, id: u64) -> Option<crate::routing_overlay::RowStatus> {
        crate::routing_overlay::statuses(&h.app).iter().find(|s| s.id == id).map(|s| s.state)
    }

    /// How the operation `key` ended, as `ui.operations` lists it.
    fn ended_as(h: &mut Harness, key: &str) -> Option<String> {
        let reply = h.call("ui.operations", json!({}));
        let finished = reply["result"]["finished"].as_array().cloned().unwrap_or_default();
        finished.iter().find(|f| f["key"].as_str() == Some(key)).map(|f| f["outcome"].as_str().unwrap_or_default().to_string())
    }

    /// Draws the frames until the tracked regeneration has landed, however long the worker takes
    /// (the bound only stops a hung test).
    fn settle(h: &mut Harness) {
        let start = std::time::Instant::now();
        while h.app.routing_regenerating.is_some() {
            assert!(start.elapsed() < std::time::Duration::from_secs(60), "the regeneration was not adopted");
            std::thread::sleep(std::time::Duration::from_millis(2));
            h.frames(1);
        }
    }

    /// The regeneration computes beside the window — a row counts its toolpaths, and its X stops it
    /// — and the frame it finishes, its results are adopted into the design: no second Regenerate
    /// click, and the Browser's row flips to up to date by itself.
    #[test]
    fn a_background_regeneration_is_adopted_by_the_tick() {
        let mut h = Harness::new();
        let id = routed(&mut h);
        let r = run(&mut h, "routing.toolpath.regenerate", json!({}));
        assert_eq!(r["queued"][0]["id"], json!(id), "{r}");
        assert!(r["running"] == true, "{r}");
        h.frames(1);
        let m = h.app.routing_regenerating.as_ref().expect("the tick tracks the job");
        let key = super::key(m);
        let row = crate::operations::current(&h.app).into_iter().find(|r| r.key == key).expect("the regeneration is an operation");
        assert!(row.cancellable(), "the row's X stops it");
        assert_eq!(row.steps.map(|(_, total)| total), Some(1), "{row:?}");
        settle(&mut h);
        assert_eq!(state_of(&h, id), Some(crate::routing_overlay::RowStatus::UpToDate), "the tick adopted it, no second click");
        assert_eq!(ended_as(&mut h, &key).as_deref(), Some("done"), "the row ended done");
        h.frames(1);
        assert!(h.app.routing_regenerating.is_none(), "nothing is tracked again");
    }

    /// A design opened from its file draws its toolpaths without being asked, and is not changed by
    /// it: no undo step, nothing to save. Stopped, it is not tried again, and Regenerate All
    /// offers it.
    #[test]
    fn an_opened_design_draws_its_toolpaths() {
        for stop in [false, true] {
            let mut h = Harness::new();
            let id = routed(&mut h);
            run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
            let path = h.dir.join(format!("saved-{stop}.sc")).to_string_lossy().to_string();
            run(&mut h, "file.save", json!({"path": path}));
            h.app.session = solidcraft_engine::Session::default();
            run(&mut h, "doc.open", json!({"path": path}));
            assert!(
                crate::routing_overlay::statuses(&h.app)[0].missing && crate::routing_overlay::drawn(&h.app).is_empty(),
                "the bug: nothing drawn"
            );
            let doc = std::sync::Arc::clone(&h.app.session.doc);
            h.frames(1);
            if stop {
                assert!(super::cancel(&mut h.app));
            }
            settle(&mut h);
            h.frames(3);
            assert_eq!(state_of(&h, id), Some(crate::routing_overlay::RowStatus::UpToDate));
            assert!(h.app.routing_regenerating.is_none(), "tried once");
            assert_eq!(crate::routing_overlay::drawn(&h.app).len(), usize::from(!stop));
            assert_eq!(crate::routing_overlay::statuses(&h.app)[0].missing, stop);
            assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "the design is not changed");
            assert!(!h.app.session.is_dirty(), "nor has it anything to save");
        }
    }

    /// Computing the missing moves after an undo leaves the redo there.
    #[test]
    fn drawing_after_an_undo_keeps_the_redo() {
        let mut h = Harness::new();
        let id = routed(&mut h);
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        let path = h.dir.join("saved.sc").to_string_lossy().to_string();
        run(&mut h, "file.save", json!({"path": path}));
        h.app.session = solidcraft_engine::Session::default();
        run(&mut h, "doc.open", json!({"path": path}));
        run(&mut h, "routing.toolpath.profile", json!({"id": id, "depth": 5.0}));
        run(&mut h, "edit.undo", json!({}));
        h.frames(1);
        settle(&mut h);
        assert_eq!(crate::routing_overlay::drawn(&h.app).len(), 1, "drawn at the first depth");
        run(&mut h, "edit.redo", json!({}));
        assert_eq!(state_of(&h, id), Some(crate::routing_overlay::RowStatus::Stale), "the edit is back");
    }

    /// The row's X stops the regeneration at its next toolpath: nothing is adopted, the row ends
    /// cancelled, and asking again computes. The cancel flag is set whether the job still runs or
    /// has finished but not yet been taken, so the outcome does not race the worker.
    #[test]
    fn the_rows_x_stops_the_regeneration_and_nothing_is_adopted() {
        let mut h = Harness::new();
        let id = routed(&mut h);
        run(&mut h, "routing.toolpath.regenerate", json!({}));
        h.frames(1);
        let m = h.app.routing_regenerating.as_ref().expect("the tick tracks the job");
        let key = super::key(m);
        assert!(super::cancel(&mut h.app), "the row's cancel stops it");
        settle(&mut h);
        assert_eq!(state_of(&h, id), Some(crate::routing_overlay::RowStatus::NeverComputed), "nothing was adopted");
        assert_eq!(ended_as(&mut h, &key).as_deref(), Some("cancelled"), "the row ended cancelled");
        let r = run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        assert_eq!(r["adopted"][0]["id"], json!(id), "{r}");
    }
}
