//! What the Browser's Toolpaths folder says about each toolpath beyond its computed state: the
//! time the export would take to cut it, whether it needs attention, and why. The folder row adds
//! the times of the toolpaths written to the G-code and counts the ones that need attention.
//!
//! Nothing is computed for a toolpath here: an estimate is the export's own count over the result
//! the session already keeps for the toolpath's inputs ([`estimate_ops`]), and a toolpath with no
//! kept result has none. Writing that count costs the toolpath's program, so it is worked out once
//! per design revision and computation, and a toolpath whose result, setup and fed tools did not
//! change keeps the one it had.
//!
//! [`estimate_ops`]: solidcraft_engine::feature_routing::estimate_ops

use std::collections::HashMap;
use std::sync::Arc;

use solidcraft_engine::doc::routing::RoutingJob;
use solidcraft_engine::doc::routing_place::shown_setup;
use solidcraft_engine::feature_routing::{Check, CuttingFit, Job, Merge, Op, Setup, Tool, ToolSnapshot, ToolpathDef, cannot_merge, toolpath_checks};

use crate::SolveApp;
use crate::routing_overlay::{RowStatus, ToolpathStatus};

/// The facts of the current design's toolpaths, kept on the app between frames.
#[derive(Default)]
pub struct Facts {
    /// What the rows were worked out for: the document, its revision and the session's
    /// computation count.
    key: Option<(String, u64, usize)>,
    /// Each toolpath's estimate and what it was worked out from.
    estimated: HashMap<u64, Estimated>,
    rows: Vec<Fact>,
    /// How many estimates have been worked out, for the tests that prove one was reused.
    #[cfg(test)]
    pub(crate) worked_out: usize,
}

/// One toolpath's facts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fact {
    pub id: u64,
    /// The seconds the export would take to cut it, from its kept result; `None` while nothing is
    /// kept for it or the writer refuses it.
    pub seconds: Option<f64>,
    /// It needs attention: its sources do, a tool has no cutting data or has changed, its merge
    /// cannot be cut in one go, or what it cuts has a serious warning.
    pub attention: bool,
    /// Why it needs attention, most important first.
    pub reasons: Vec<String>,
    /// What else is worth knowing: the material its cutting data is borrowed from, the merge it is
    /// in, and the export's other warnings.
    pub notes: Vec<String>,
}

/// One toolpath's estimate, and what it was worked out from.
struct Estimated {
    ops: Arc<Vec<Op>>,
    setup: Setup,
    fed: Vec<Tool>,
    seconds: Option<f64>,
    /// The job with the material's box worked out, and what the export says of the toolpath on it.
    placed: Setup,
    checks: Vec<Check>,
}

/// Works the facts out again when the design, its revision or the kept results changed.
pub fn refresh(app: &mut SolveApp) {
    let key = (app.session.document_id.clone(), app.session.revision, app.session.routing_paths.computations());
    if app.routing_facts.key.as_ref() == Some(&key) {
        return;
    }
    let mut facts = std::mem::take(&mut app.routing_facts);
    work_out(app, &mut facts);
    facts.key = Some(key);
    app.routing_facts = facts;
}

/// The toolpath's facts, as last worked out ([`refresh`]).
pub fn of(app: &SolveApp, id: u64) -> Option<&Fact> {
    app.routing_facts.rows.iter().find(|f| f.id == id)
}

/// The time of the toolpaths written to the G-code, and whether any of them has one.
pub fn total(app: &SolveApp) -> Option<f64> {
    let routing = app.session.doc.routing.as_ref()?;
    let written = |id: u64| routing.job.toolpaths.iter().any(|t| t.id.0 == id && t.enabled);
    let mut known = app.routing_facts.rows.iter().filter(|f| written(f.id)).filter_map(|f| f.seconds).peekable();
    known.peek().is_some().then(|| known.sum())
}

/// The toolpaths that need attention, in cutting order.
pub fn needing_attention(app: &SolveApp) -> Vec<u64> {
    app.routing_facts.rows.iter().filter(|f| f.attention).map(|f| f.id).collect()
}

fn work_out(app: &SolveApp, facts: &mut Facts) {
    let mut kept = HashMap::new();
    let mut rows = Vec::new();
    if let Some(routing) = app.session.doc.routing.as_ref() {
        let statuses = crate::routing_overlay::statuses(app);
        let session = &app.session;
        let placed = shown_setup(&session.model.state(), &session.doc.canvases, &routing.setup, &routing.job, &session.hidden_body_names());
        for tp in &routing.job.toolpaths {
            let entry = tp.inputs.as_ref().and_then(|inputs| session.routing_paths.get(tp.id, inputs)).map(|ops| {
                let fed = fed_tools(&routing.setup, &routing.tools, &ops);
                let last = facts.estimated.remove(&tp.id.0).filter(|e| Arc::ptr_eq(&e.ops, &ops) && e.setup == routing.setup && e.fed == fed);
                match last {
                    Some(e) if e.placed == placed => e,
                    // Only the material's box moved: the time is the same, the checks may not be.
                    Some(e) => Estimated { placed: placed.clone(), checks: toolpath_checks(&at_feeds(&ops, &fed), &placed), ..e },
                    None => {
                        #[cfg(test)]
                        {
                            facts.worked_out += 1;
                        }
                        let cut = at_feeds(&ops, &fed);
                        let (seconds, checks) = (estimate(&routing.setup, &cut), toolpath_checks(&cut, &placed));
                        Estimated { ops, setup: routing.setup.clone(), fed, seconds, placed: placed.clone(), checks }
                    }
                }
            });
            rows.push(fact(&statuses, routing, tp, entry.as_ref()));
            if let Some(entry) = entry {
                kept.insert(tp.id.0, entry);
            }
        }
    }
    facts.estimated = kept;
    facts.rows = rows;
}

/// A toolpath's facts from its computed state and its estimate.
fn fact(statuses: &[ToolpathStatus], routing: &RoutingJob, tp: &ToolpathDef, worked: Option<&Estimated>) -> Fact {
    let status = statuses.iter().find(|s| s.id == tp.id.0);
    let state = status.map(|s| s.state);
    // The export's checks belong to the result only while that is of the design as it is now.
    let checks: &[Check] = worked.filter(|_| state == Some(RowStatus::UpToDate)).map_or(&[], |e| &e.checks);
    let merge = routing.job.merge_of(tp.id);
    let broken = merge.and_then(|m| broken_merge(&routing.job, m));
    let (cutting, no_cutting) = cutting_note(routing, tp);
    let mut reasons = Vec::new();
    let mut notes = Vec::new();
    if let Some(why) = status.and_then(|s| s.why.clone()) {
        reasons.push(why);
    }
    if let (Some(m), Some(why)) = (merge, &broken) {
        reasons.push(format!("{}: {why}", tr!("routing_panel.merged_in", name = &m.name)));
    }
    if let Some(how) = routing.tools.changed_tool(tp, &routing.setup) {
        reasons.push(format!("{}: {how}", tr!("routing_panel.tool_changed")));
    }
    match cutting {
        Some(none) if no_cutting => reasons.push(none),
        Some(like) => notes.push(like),
        None => {}
    }
    for check in checks {
        if check.serious {
            reasons.push(check.text.clone());
        } else {
            notes.push(check.text.clone());
        }
    }
    if let (Some(m), None) = (merge, &broken) {
        notes.push(tr!("routing_panel.merged_in", name = &m.name));
    }
    let attention = state == Some(RowStatus::NeedsAttention) || !reasons.is_empty();
    Fact { id: tp.id.0, seconds: worked.and_then(|e| e.seconds), attention, reasons, notes }
}

/// Why a merge cannot be cut in one go as its toolpaths are now: the export refuses it.
fn broken_merge(job: &Job, merge: &Merge) -> Option<String> {
    let of_it: Vec<&ToolpathDef> = job.toolpaths.iter().filter(|t| t.enabled && merge.toolpaths.contains(&t.id)).collect();
    cannot_merge(&of_it)
}

/// What a toolpath says about its tools' cutting data, and whether a tool has none.
fn cutting_note(routing: &RoutingJob, tp: &ToolpathDef) -> (Option<String>, bool) {
    let material = routing.setup.material_name.as_deref().unwrap_or_default();
    let mut like = None;
    for tool in tp.kind.tools() {
        match routing.tools.feeds_for_job(&mut tool.clone(), &routing.setup) {
            CuttingFit::Own => {}
            CuttingFit::Missing => return (Some(tr!("routing_panel.no_cutting_for", material = material, tool = &tool.name())), true),
            CuttingFit::Like(other) => like = Some(tr!("routing_tools_panel.cuts_like", material = material, like = &other)),
        }
    }
    (like, false)
}

/// Each operation's tool at the job's feeds: the export's own step.
fn fed_tools(setup: &Setup, tools: &ToolSnapshot, ops: &[Op]) -> Vec<Tool> {
    ops.iter()
        .map(|op| {
            let mut tool = op.tool.clone();
            tools.feeds_for_job(&mut tool, setup);
            tool
        })
        .collect()
}

/// `ops` as the exporter takes them: each with its tool at the job's feeds (`fed`).
fn at_feeds(ops: &[Op], fed: &[Tool]) -> Vec<Op> {
    ops.iter().zip(fed).map(|(op, tool)| Op { tool: tool.clone(), ..op.clone() }).collect()
}

/// The seconds `ops` ([`at_feeds`]) take as the exporter would write them.
fn estimate(setup: &Setup, ops: &[Op]) -> Option<f64> {
    solidcraft_engine::feature_routing::estimate_ops(ops, setup).ok().map(|e| e.seconds)
}
