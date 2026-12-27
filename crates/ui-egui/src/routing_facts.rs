//! What the Browser's Toolpaths folder says about each toolpath beyond its computed state: the
//! time the export would take to cut it, whether it needs attention, and why. The folder row adds
//! the times of the toolpaths written to the G-code and counts the ones that need attention.
//!
//! Nothing is computed for a toolpath here: an estimate is the export's own count over the result
//! the session already keeps for the toolpath's inputs ([`estimate_ops`]), and a toolpath with no
//! kept result has none. Writing that count costs the toolpath's program, and the export's checks
//! walk every move, so both run on a worker thread, never the window's: the window thread only
//! decides which toolpaths need them, once per design revision and computation. A toolpath whose
//! result, setup and fed tools did not change keeps what it had; until a worker's answer is in, a
//! toolpath with new work has no time and no checks. A build without threads works them out in
//! place, as the regeneration itself does.
//!
//! [`estimate_ops`]: solidcraft_engine::feature_routing::estimate_ops

use std::collections::HashMap;
use std::sync::Arc;

use solidcraft_engine::doc::routing::RoutingJob;
use solidcraft_engine::doc::routing_place::shown_setup;
use solidcraft_engine::feature_routing::{Check, CuttingFit, Job, Merge, Op, Setup, Tool, ToolSnapshot, ToolpathDef, cannot_merge, toolpath_checks};

use crate::SolveApp;
use crate::routing_overlay::{RowStatus, ToolpathStatus};

/// What a worker is given for one toolpath: its kept result at the job's feeds, the setups, and
/// the time it had when only the material's box moved (then only the checks are worked out).
struct Work {
    id: u64,
    ops: Arc<Vec<Op>>,
    setup: Setup,
    fed: Vec<Tool>,
    placed: Setup,
    seconds: Option<Option<f64>>,
}

/// A worker's answer: each toolpath's estimate, and how many times it wrote a program for one.
type Answer = (Vec<(u64, Estimated)>, usize);

/// What the rows were worked out for: the document, its revision and the session's computation
/// count.
type Key = (String, u64, usize);

/// The estimates and checks being worked out for `key`.
struct Running {
    key: Key,
    work: Underway,
}

/// Where the work is: on a worker, or done already (no thread was to be had).
enum Underway {
    #[cfg(not(target_arch = "wasm32"))]
    Worker(crate::starting::Worker<Answer>),
    Ready(Answer),
}

/// The facts of the current design's toolpaths, kept on the app between frames.
#[derive(Default)]
pub struct Facts {
    /// What [`Facts::rows`] were worked out for.
    key: Option<Key>,
    /// Each toolpath's estimate and what it was worked out from.
    estimated: HashMap<u64, Estimated>,
    rows: Vec<Fact>,
    running: Option<Running>,
    /// How many estimates have been worked out, for the tests that prove one was reused.
    #[cfg(test)]
    pub(crate) worked_out: usize,
}

/// One toolpath's facts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fact {
    pub id: u64,
    /// The seconds the export would take to cut it, from its kept result; `None` while nothing is
    /// kept for it, its time is still being worked out, or the writer refuses it.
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

fn key_of(app: &SolveApp) -> Key {
    (app.session.document_id.clone(), app.session.revision, app.session.routing_paths.computations())
}

/// Brings the facts up to the design as it is now: takes a finished worker's answer, and when the
/// design, its revision or the kept results changed, starts a worker on what needs working out.
/// `ctx` gets a frame when the worker is done. Called each frame, by the routing tick.
pub fn refresh(app: &mut SolveApp, ctx: &egui::Context) {
    let key = key_of(app);
    let mut facts = std::mem::take(&mut app.routing_facts);
    if let Some(answer) = take_answer(&mut facts) {
        let (key_then, (done, _written)) = answer;
        #[cfg(test)]
        {
            facts.worked_out += _written;
        }
        if key_then == key {
            facts.estimated.extend(done);
            facts.rows = rows_of(app, &facts.estimated);
            facts.key = Some(key);
            app.routing_facts = facts;
            return;
        }
    }
    // A worker still at work answers first: one at a time.
    if facts.running.is_some() || facts.key.as_ref() == Some(&key) {
        app.routing_facts = facts;
        return;
    }
    let work = plan(app, &mut facts);
    facts.rows = rows_of(app, &facts.estimated);
    if work.is_empty() {
        facts.key = Some(key);
    } else {
        facts.running = Some(start(key, work, ctx));
    }
    app.routing_facts = facts;
}

/// Whether the facts are of the design as it is now, with no worker at work.
#[cfg(test)]
pub(crate) fn settled(app: &SolveApp) -> bool {
    app.routing_facts.running.is_none() && app.routing_facts.key.as_ref() == Some(&key_of(app))
}

/// Whether the work under way is on a worker thread (not worked out in place).
#[cfg(test)]
pub(crate) fn on_worker(app: &SolveApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return matches!(app.routing_facts.running, Some(Running { work: Underway::Worker(_), .. }));
    #[cfg(target_arch = "wasm32")]
    false
}

/// The finished worker's answer, with the key it was started for; nothing while it works.
fn take_answer(facts: &mut Facts) -> Option<(Key, Answer)> {
    let running = facts.running.as_ref()?;
    let polled: Option<Answer> = match &running.work {
        #[cfg(not(target_arch = "wasm32"))]
        Underway::Worker(worker) => match worker.poll() {
            crate::starting::Poll::Running => return None,
            crate::starting::Poll::Done(answer) => Some(answer),
            // It panicked (its crash report is written): its toolpaths stay without a time until
            // the design changes, rather than a new worker panicking each frame.
            crate::starting::Poll::Failed => Some((Vec::new(), 0)),
        },
        Underway::Ready(_) => None,
    };
    #[cfg(target_arch = "wasm32")]
    let _ = polled;
    let running = facts.running.take()?;
    let answer = match running.work {
        Underway::Ready(answer) => answer,
        #[cfg(not(target_arch = "wasm32"))]
        Underway::Worker(_) => polled?,
    };
    Some((running.key, answer))
}

/// Starts the worker on `work`; without a thread, works it out here.
fn start(key: Key, work: Vec<Work>, ctx: &egui::Context) -> Running {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // A refused thread drops what it was given, so the work is kept where both sides reach it.
        let take =
            |slot: &std::sync::Mutex<Option<Vec<Work>>>| slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().unwrap_or_default();
        let shared = Arc::new(std::sync::Mutex::new(Some(work)));
        let theirs = Arc::clone(&shared);
        match crate::starting::Worker::spawn("routing-estimates", ctx.clone(), move || work_out(take(&theirs))) {
            Ok(worker) => Running { key, work: Underway::Worker(worker) },
            Err(_) => Running { key, work: Underway::Ready(work_out(take(&shared))) },
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        Running { key, work: Underway::Ready(work_out(work)) }
    }
}

/// What needs working out, on the window thread and cheap: each toolpath with a kept result keeps
/// its estimate when its result, setup and fed tools did not change, and its checks too when the
/// material's box did not move. The rest is the worker's.
fn plan(app: &SolveApp, facts: &mut Facts) -> Vec<Work> {
    let mut kept = HashMap::new();
    let mut work = Vec::new();
    if let Some(routing) = app.session.doc.routing.as_ref() {
        let session = &app.session;
        let placed = shown_setup(&session.model.state(), &session.doc.canvases, &routing.setup, &routing.job, &session.hidden_body_names());
        for tp in &routing.job.toolpaths {
            let Some(ops) = tp.inputs.as_ref().and_then(|inputs| session.routing_paths.get(tp.id, inputs)) else { continue };
            let fed = fed_tools(&routing.setup, &routing.tools, &ops);
            let last = facts.estimated.remove(&tp.id.0).filter(|e| Arc::ptr_eq(&e.ops, &ops) && e.setup == routing.setup && e.fed == fed);
            match last {
                Some(e) if e.placed == placed => {
                    kept.insert(tp.id.0, e);
                }
                last => {
                    work.push(Work { id: tp.id.0, ops, setup: routing.setup.clone(), fed, placed: placed.clone(), seconds: last.map(|e| e.seconds) })
                }
            }
        }
    }
    facts.estimated = kept;
    work
}

/// The worker's part: each toolpath's time (unless it kept one) and the export's checks of it.
fn work_out(work: Vec<Work>) -> Answer {
    let mut written = 0;
    let done = work
        .into_iter()
        .map(|w| {
            let cut = at_feeds(&w.ops, &w.fed);
            let seconds = w.seconds.unwrap_or_else(|| {
                written += 1;
                estimate(&w.setup, &cut)
            });
            let checks = toolpath_checks(&cut, &w.placed);
            (w.id, Estimated { ops: w.ops, setup: w.setup, fed: w.fed, seconds, placed: w.placed, checks })
        })
        .collect();
    (done, written)
}

/// The toolpath's facts, as last worked out ([`refresh`]).
pub fn of(app: &SolveApp, id: u64) -> Option<&Fact> {
    app.routing_facts.rows.iter().find(|f| f.id == id)
}

/// The toolpath's facts when they are of the design as it is now; `None` while they are being
/// worked out again.
pub fn current_of(app: &SolveApp, id: u64) -> Option<&Fact> {
    (app.routing_facts.key.as_ref() == Some(&key_of(app))).then(|| of(app, id)).flatten()
}

/// The time of the toolpaths written to the G-code that have one, and how many of them have none
/// yet.
pub fn total(app: &SolveApp) -> (Option<f64>, usize) {
    let Some(routing) = app.session.doc.routing.as_ref() else { return (None, 0) };
    let written: Vec<Option<f64>> = routing.job.toolpaths.iter().filter(|t| t.enabled).map(|t| of(app, t.id.0).and_then(|f| f.seconds)).collect();
    let known: Vec<f64> = written.iter().flatten().copied().collect();
    let total = (!known.is_empty()).then(|| known.iter().sum());
    (total, written.len() - known.len())
}

/// The toolpaths that need attention, in cutting order.
pub fn needing_attention(app: &SolveApp) -> Vec<u64> {
    app.routing_facts.rows.iter().filter(|f| f.attention).map(|f| f.id).collect()
}

/// Every toolpath's facts, from its computed state and its estimate.
fn rows_of(app: &SolveApp, estimated: &HashMap<u64, Estimated>) -> Vec<Fact> {
    let Some(routing) = app.session.doc.routing.as_ref() else { return Vec::new() };
    let statuses = crate::routing_overlay::statuses(app);
    routing.job.toolpaths.iter().map(|tp| fact(&statuses, routing, tp, estimated.get(&tp.id.0))).collect()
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
