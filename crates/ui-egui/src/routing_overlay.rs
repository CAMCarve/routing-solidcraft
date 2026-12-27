//! The Routing overlay: every toolpath's computed moves drawn in the 3D view — cuts in the accent
//! colour, plunges in the cut-preview colour, rapids dashed.
//!
//! It reads only what the session has already computed ([`RoutingPaths`]): the result kept for
//! each toolpath's saved fingerprint. Nothing is computed here, on the window thread; a toolpath
//! never computed draws nothing until regenerated. What is drawn is built once per design and set
//! of kept results, and each frame only projects it. One the eye hides is not drawn; one left out of
//! the G-code, or whose design changed since it was computed (stale), is drawn faint, as the result
//! it last had. The same build answers the Browser's rows with each
//! toolpath's state ([`statuses`]), so a row and its lines cannot disagree.
//!
//! The window thread rebuilds only what changed. The states (each toolpath's fingerprint against
//! its sources) are worked out again only when the design or its model changes, not when an eye,
//! a regeneration's progress or the kept results move. A toolpath's lines are thinned once per
//! computed result: while the result it keeps is the same one (the same `Arc`) and its turn-over
//! for side 2 the same, its lines are the ones already built — so an edit elsewhere in the design
//! does not thin a 3D finish's million moves again.
//!
//! [`RoutingPaths`]: solidcraft_engine::feature_routing::RoutingPaths

use std::sync::Arc;

use egui::{Painter, Pos2, Shape, Stroke as Line};
use serde_json::Value;
use solidcraft_engine::Preview;
use solidcraft_engine::Sel;
use solidcraft_engine::Session;
use solidcraft_engine::doc::routing_fingerprint::{ToolpathState, fingerprint, toolpath_state};
use solidcraft_engine::doc::routing_place::shown_setup;
use solidcraft_engine::doc::{Document, ModelState};
use solidcraft_engine::feature_routing::display::{display_lines, turn_of};
use solidcraft_engine::feature_routing::{Op, Segment, Stroke, Tick, TurnOver, ticks_along};

use crate::SolveApp;
use crate::viewport::{Hit, Proj, seg_dist};

/// One toolpath as drawn: its lines, and whether they are what the G-code would cut now: the
/// result of its design as it is, not left out.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Drawn {
    pub id: u64,
    pub up_to_date: bool,
    pub lines: Arc<Vec<Segment>>,
}

/// One toolpath's lines as last thinned, and what they were thinned from: the kept result (held,
/// so its address names it while it lives) and the side-2 turn-over they were drawn back by.
struct Thinned {
    ops: Arc<Vec<Op>>,
    turn: Option<TurnOver>,
    lines: Arc<Vec<Segment>>,
}

/// How close to a drawn line a click may be and still pick its toolpath, pixels: the reach
/// `dialogs_frame`'s tube has.
const TUBE_PX: f32 = 8.0;

/// The spacing between direction ticks on screen, pixels, and the arrowhead's size: fixed in screen
/// space, so the ticks read the same at any zoom.
const TICK_SPACING_PX: f32 = 28.0;
const TICK_SIZE_PX: f32 = 4.5;

/// The drawn toolpath line nearest `pos`, within [`TUBE_PX`]: what a click on the overlay picks.
/// The distance is screen-space over the decimated lines, as `dialogs_frame::tube_near` does for a
/// centreline; a toolpath the eye hides or that is off is not drawn, so it is not picked either.
/// Ties go to the earlier toolpath in the cutting order.
pub(crate) fn toolpath_near(app: &SolveApp, proj: &Proj, pos: Pos2) -> Vec<Hit> {
    let mut best: Option<(f32, u64)> = None;
    for d in drawn(app).iter() {
        for s in d.lines.iter() {
            let (Some(a), Some(b)) = (proj.to_screen(s.a), proj.to_screen(s.b)) else { continue };
            let dd = seg_dist(pos, a, b);
            if dd < TUBE_PX && best.is_none_or(|(best_dd, _)| dd < best_dd) {
                best = Some((dd, d.id));
            }
        }
    }
    best.map_or_else(Vec::new, |(_, id)| vec![Hit::Toolpath { id }])
}

/// What one toolpath's Browser row says about its state: a word plus a glyph, never colour alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowStatus {
    /// A regeneration under way holds the toolpath and has not reached it yet. Once the job
    /// finishes the fingerprint's truth takes over again, kept or not yet adopted.
    Computing,
    UpToDate,
    Stale,
    NeverComputed,
    NeedsAttention,
}

/// One toolpath's row state, in the job's cutting order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ToolpathStatus {
    pub id: u64,
    pub state: RowStatus,
    /// Why it needs attention — a source not found or a measurement refused — for the row's tip.
    pub why: Option<String>,
    /// Up to date, with no computed moves here to draw: a design just opened, until the tick has
    /// computed them.
    pub missing: bool,
}

/// What one design draws with one set of kept results, and what its rows say. Rebuilt when the
/// design, the kept results, the running job or the eye changes; `running` is the job's address,
/// its progress and whether it has finished, so a row flips from computing to its truth as the job
/// moves, and again when adoption takes it out.
pub(crate) struct Cache {
    doc: Arc<Document>,
    model: Arc<ModelState>,
    computations: usize,
    running: Option<(usize, usize, usize, bool)>,
    hidden: std::collections::HashSet<u64>,
    /// The bodies hidden in the browser: they leave the job's size, and so X0 Y0.
    bodies: std::collections::BTreeSet<String>,
    drawn: Arc<Vec<Drawn>>,
    statuses: Arc<Vec<ToolpathStatus>>,
    /// Each toolpath's state, in cutting order, for this design and model.
    states: Arc<Vec<(u64, ToolpathState)>>,
    /// Each toolpath's thinned lines, by id: carried into the next build while they still hold.
    thinned: Arc<std::collections::HashMap<u64, Thinned>>,
}

/// What a build works out, for [`Cache`].
struct Built {
    drawn: Vec<Drawn>,
    statuses: Vec<ToolpathStatus>,
    states: Arc<Vec<(u64, ToolpathState)>>,
    thinned: std::collections::HashMap<u64, Thinned>,
}

/// The build `app` would cache now: the lines drawn with `hidden` as the eye's hidden set, and
/// every toolpath's row state, with `bodies` as the bodies hidden in the browser. `prev` is the
/// last build: its states answer while the design, model and hidden bodies are the same ones, and
/// its lines while a toolpath's kept result and turn-over are.
fn build(app: &SolveApp, hidden: &std::collections::HashSet<u64>, bodies: &std::collections::BTreeSet<String>, prev: Option<&Cache>) -> Built {
    let Some(routing) = app.session.doc.routing.as_ref() else {
        return Built { drawn: Vec::new(), statuses: Vec::new(), states: Arc::default(), thinned: Default::default() };
    };
    let model = app.session.model.state();
    let placed = shown_setup(&model, &app.session.doc.canvases, &routing.setup, &routing.job, bodies);
    let states = match prev {
        Some(c) if Arc::ptr_eq(&c.doc, &app.session.doc) && Arc::ptr_eq(&c.model, &model) && c.bodies == *bodies => Arc::clone(&c.states),
        _ => Arc::new(routing.job.toolpaths.iter().map(|tp| (tp.id.0, toolpath_state(&app.session.doc, &model, &placed, tp))).collect()),
    };
    // A job under way computes its queue in order: a toolpath it holds and has not recorded is
    // computing; a finished job (adopted or not yet) says nothing, the fingerprints do.
    let running = app.session.routing_paths.running();
    let (queued, done): (std::collections::HashSet<_>, std::collections::HashSet<_>) = match &running {
        Some(job) if !job.finished() => (job.queued().into_iter().collect(), job.results().iter().map(|r| r.id).collect()),
        _ => (std::collections::HashSet::new(), std::collections::HashSet::new()),
    };
    let mut drawn = Vec::new();
    let mut statuses = Vec::new();
    let mut thinned = std::collections::HashMap::new();
    for tp in routing.job.toolpaths.iter() {
        let Some(tp_state) = states.iter().find(|(id, _)| *id == tp.id.0).map(|(_, st)| st) else { continue };
        let (state, why) = match tp_state {
            ToolpathState::NeedsAttention(why) => (RowStatus::NeedsAttention, Some(why.clone())),
            ToolpathState::UpToDate => (RowStatus::UpToDate, None),
            ToolpathState::Stale => (RowStatus::Stale, None),
            ToolpathState::NeverComputed => (RowStatus::NeverComputed, None),
        };
        let state = if queued.contains(&tp.id) && !done.contains(&tp.id) { RowStatus::Computing } else { state };
        let missing = state == RowStatus::UpToDate && tp.inputs.as_ref().is_none_or(|inputs| app.session.routing_paths.get(tp.id, inputs).is_none());
        statuses.push(ToolpathStatus { id: tp.id.0, state, why, missing });
        let Some(inputs) = &tp.inputs else { continue };
        let Some(ops) = app.session.routing_paths.get(tp.id, inputs) else { continue };
        let turn = turn_of(&placed, tp);
        let last = prev.and_then(|c| c.thinned.get(&tp.id.0)).filter(|t| Arc::ptr_eq(&t.ops, &ops) && t.turn == turn);
        if hidden.contains(&tp.id.0) {
            // Not drawn: its lines are not thinned now, but those already thinned are kept, so
            // showing it again draws them at once.
            if let Some(t) = last {
                thinned.insert(tp.id.0, Thinned { ops: Arc::clone(&t.ops), turn: t.turn, lines: Arc::clone(&t.lines) });
            }
            continue;
        }
        let lines = match last {
            Some(t) => Arc::clone(&t.lines),
            None => Arc::new(display_lines(&placed, tp, &ops)),
        };
        let up_to_date = matches!(tp_state, ToolpathState::UpToDate);
        drawn.push(Drawn { id: tp.id.0, up_to_date: up_to_date && tp.enabled, lines: Arc::clone(&lines) });
        thinned.insert(tp.id.0, Thinned { ops, turn, lines });
    }
    Built { drawn, statuses, states, thinned }
}

/// The build now: rebuilt when the design or the kept results change, else the last. `None` when
/// the design holds no toolpaths.
fn current(app: &SolveApp) -> Option<Arc<Cache>> {
    let doc = &app.session.doc;
    if doc.routing.as_ref().is_none_or(|r| r.job.toolpaths.is_empty()) {
        return None;
    }
    let computations = app.session.routing_paths.computations();
    let running = app.session.routing_paths.running().as_ref().map(|job| {
        let (done, total) = job.steps();
        (Arc::as_ptr(job) as usize, done, total, job.finished())
    });
    // The Browser's eyes hide a toolpath's lines; the Toolpaths folder's eye hides them all while
    // it holds, each row keeping its own eye. Folded into one set, so the cache below sees the
    // folder's toggle as the change it is and the kept thinnings still answer a show.
    let mut hidden = app.toolpath_eye.clone();
    if app.session.folder_hidden(crate::browser::TOOLPATHS) {
        hidden.extend(doc.routing.iter().flat_map(|r| r.job.toolpaths.iter().map(|tp| tp.id.0)));
    }
    let model = app.session.model.state();
    let bodies = app.session.hidden_body_names();
    let cache_of = |b: Built, model: Arc<ModelState>, hidden, bodies| Cache {
        doc: doc.clone(),
        model,
        computations,
        running,
        hidden,
        bodies,
        drawn: Arc::new(b.drawn),
        statuses: Arc::new(b.statuses),
        states: b.states,
        thinned: Arc::new(b.thinned),
    };
    let Ok(mut cache) = app.viewport.routing_overlay.lock() else {
        return Some(Arc::new(cache_of(build(app, &hidden, &bodies, None), model, hidden, bodies)));
    };
    if let Some(c) = cache.as_ref()
        && Arc::ptr_eq(&c.doc, doc)
        && Arc::ptr_eq(&c.model, &model)
        && c.computations == computations
        && c.running == running
        && c.hidden == hidden
        && c.bodies == bodies
    {
        return Some(Arc::clone(c));
    }
    let built = build(app, &hidden, &bodies, cache.as_deref());
    let fresh = Arc::new(cache_of(built, model, hidden, bodies));
    *cache = Some(Arc::clone(&fresh));
    Some(fresh)
}

/// How one drawn toolpath looks: faint when its lines are not what the G-code would cut now, and
/// marked when its Browser row says it needs attention.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Look {
    pub faint: bool,
    pub attention: bool,
}

/// The look of a drawn toolpath, from the state its Browser row shows ([`crate::browser::shown_state`]
/// over its facts), so the row and its lines cannot disagree.
fn look_of(app: &SolveApp, statuses: &[ToolpathStatus], d: &Drawn) -> Look {
    let state = statuses.iter().find(|s| s.id == d.id).map_or(RowStatus::NeverComputed, |s| s.state);
    let attention = crate::routing_facts::of(app, d.id).is_some_and(|f| f.attention);
    Look { faint: !d.up_to_date, attention: crate::browser::shown_state(state, attention) == RowStatus::NeedsAttention }
}

/// Each toolpath drawn now and its look, in cutting order.
#[cfg(test)]
pub(crate) fn looks(app: &SolveApp) -> Vec<(u64, Look)> {
    let Some(c) = current(app) else { return Vec::new() };
    c.drawn.iter().map(|d| (d.id, look_of(app, &c.statuses, d))).collect()
}

/// The toolpaths drawn now: built when the design or the kept results change, else the last.
pub(crate) fn drawn(app: &SolveApp) -> Arc<Vec<Drawn>> {
    current(app).map_or_else(Arc::default, |c| c.drawn.clone())
}

/// What the Browser's toolpath rows say now: one entry per toolpath, in cutting order.
pub(crate) fn statuses(app: &SolveApp) -> Arc<Vec<ToolpathStatus>> {
    current(app).map_or_else(Arc::default, |c| c.statuses.clone())
}

/// The lines `app` draws with `hidden` as the eye's hidden set: the filter the Browser's eyes
/// drive, taken as a parameter so a test drives it without the session's own state.
#[cfg(test)]
pub(crate) fn drawn_for(app: &SolveApp, hidden: &std::collections::HashSet<u64>) -> Vec<Drawn> {
    build(app, hidden, &app.session.hidden_body_names(), None).drawn
}

/// The toolpath lines a routing dialog's live preview computed: the `routing.toolpath.paths`
/// command the dialog's commands run names its toolpath in its reply, the preview's document
/// holds it (a create has already run on the scratch copy), and the scratch copy shares the
/// session's routing-paths cache, so the result it kept is read back here — from the preview's
/// own model and document, the inputs it computed from rather than the design's. `None` when the
/// preview ran no paths command, refused, or nothing was kept for it: the dialog shows the
/// refusal, and the view draws nothing extra.
pub(crate) fn preview_lines(s: &Session, p: &Preview, cmds: &[(String, Value)]) -> Option<(u64, Vec<Segment>)> {
    let reply = cmds.iter().zip(p.replies.iter()).find(|((c, _), _)| c == "routing.toolpath.paths")?.1;
    let id = reply.get("toolpath").and_then(Value::as_u64)?;
    let routing = p.doc.routing.as_ref()?;
    let tp = routing.job.toolpaths.iter().find(|t| t.id.0 == id)?;
    let cut = routing.tools.for_job(tp, &routing.setup);
    let model = p.model.state();
    let placed = shown_setup(&model, &p.doc.canvases, &routing.setup, &routing.job, &s.hidden_body_names());
    let inputs = fingerprint(&model, &p.doc.canvases, &placed, &cut).ok()?;
    let ops = s.routing_paths.get(tp.id, &inputs)?;
    Some((id, display_lines(&placed, tp, &ops)))
}

/// What the export would ask about before writing the toolpath a routing dialog's preview computed,
/// a line each: the `serious` checks of the reply [`preview_lines`] reads. `None` when there are none.
pub(crate) fn preview_serious(p: &Preview, cmds: &[(String, Value)]) -> Option<String> {
    let reply = cmds.iter().zip(p.replies.iter()).find(|((c, _), _)| c == "routing.toolpath.paths")?.1;
    let serious: Vec<&str> = reply["serious"].as_array()?.iter().filter_map(Value::as_str).collect();
    (!serious.is_empty()).then(|| serious.join("\n"))
}

/// Draws the toolpaths over the view. Joined segments of one kind are drawn as one line, so a
/// toolpath costs a shape per run, not per move. A routing dialog's live preview is drawn
/// highlighted over them, and the toolpath it edits is left out, so its design's own result is
/// not drawn twice beside the preview's.
pub(crate) fn draw(app: &SolveApp, painter: &Painter, proj: &Proj) {
    let cache = current(app);
    let drawn = cache.as_ref().map_or_else(Arc::default, |c| Arc::clone(&c.drawn));
    let statuses = cache.as_ref().map_or_else(Arc::default, |c| Arc::clone(&c.statuses));
    let editing = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::RoutingToolpath(s)) => s.id,
        _ => None,
    };
    let preview = app.preview.routing.as_ref();
    crate::routing_places::draw(app, painter, proj);
    if drawn.is_empty() && preview.is_none() {
        return;
    }
    let t = solidcraft_theme::Tokens::get();
    // The selected toolpaths draw highlighted — thicker, in the selection colour: a row picked in
    // the panel, a line clicked in the view, a Browser row.
    let selected: std::collections::HashSet<u64> = app
        .session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::Toolpath { id } => Some(*id),
            _ => None,
        })
        .collect();
    for d in drawn.iter() {
        if editing.is_some_and(|id| id == d.id) {
            continue;
        }
        let is_sel = selected.contains(&d.id);
        let look = look_of(app, &statuses, d);
        let faint = |c: egui::Color32| if look.faint { c.gamma_multiply(0.35) } else { c };
        // A toolpath that needs attention cuts in the warning colour, and a warning sign marks
        // where its cutting starts: the shape says it, not the colour alone.
        let cut_ink = if look.attention { t.warning } else { t.accent };
        let ink = |c: egui::Color32| if is_sel { t.sel_edge } else { faint(c) };
        // A selected toolpath's lines thicken: the cuts and plunges by a full pixel, the thin
        // dashes by half, so the highlight reads without swallowing the drawing.
        let width = |base: f32, delta: f32| if is_sel { base + delta } else { base };
        let line = |s: Stroke| match s {
            Stroke::Cut => Line::new(width(1.5, 1.0), ink(cut_ink)),
            Stroke::Plunge => Line::new(width(1.5, 1.0), ink(t.preview_cut)),
            Stroke::Rapid => Line::new(width(1.0, 0.5), ink(t.construction_geom)),
        };
        let rr = runs(&d.lines, proj);
        for (stroke, points) in rr.iter() {
            if *stroke == Stroke::Rapid {
                painter.extend(Shape::dashed_line(points, line(*stroke), 4.0, 3.0));
            } else {
                painter.add(Shape::line(points.clone(), line(*stroke)));
            }
        }
        // Direction ticks: arrowheads along the cuts at a fixed screen spacing. Where along the
        // path they sit is the maths crate's ([`ticks_along`]), walked over the projected run so
        // the spacing is the screen's; the arrowhead is painted here, the same wings
        // `with_direction_ticks` draws into a line.
        for (stroke, points) in rr.iter() {
            if *stroke != Stroke::Cut || points.len() < 2 {
                continue;
            }
            let path: Vec<cad_values::Vec3> = points.iter().map(|p| cad_values::Vec3::new(p.x as f64, p.y as f64, 0.0)).collect();
            let tick_ink = line(Stroke::Cut).color;
            for tick in ticks_along(&path, TICK_SPACING_PX as f64) {
                draw_tick(painter, tick, tick_ink);
            }
        }
        if let Some(at) = sign_at(look, &rr) {
            draw_warning_sign(painter, at, faint(t.warning), t.panel);
        }
    }
    if let Some((_, lines)) = preview {
        let line = |s: Stroke| match s {
            Stroke::Cut => Line::new(3.0, t.accent),
            Stroke::Plunge => Line::new(3.0, t.preview_cut),
            Stroke::Rapid => Line::new(1.5, t.construction_geom),
        };
        for (stroke, points) in runs(lines, proj) {
            if stroke == Stroke::Rapid {
                painter.extend(Shape::dashed_line(&points, line(stroke), 4.0, 3.0));
            } else {
                painter.add(Shape::line(points, line(stroke)));
            }
        }
    }
}

/// One direction tick's arrowhead: the tip at the station and the wings a tick's size behind it,
/// either side — the geometry [`with_direction_ticks`] draws into a line, painted here in screen
/// space. The direction comes from the maths crate's station; a direction that projects to
/// nothing draws no arrowhead.
fn draw_tick(painter: &Painter, tick: Tick, ink: egui::Color32) {
    let dir = egui::Vec2::new(tick.direction.x as f32, tick.direction.y as f32);
    let len = dir.length();
    if !(len > 1e-6) {
        return;
    }
    let dir = dir / len;
    let tip = Pos2::new(tick.at.x as f32, tick.at.y as f32);
    let back = tip - dir * TICK_SIZE_PX;
    let side = egui::Vec2::new(-dir.y, dir.x) * TICK_SIZE_PX * 0.5;
    painter.add(Shape::line(vec![back + side, tip, back - side], Line::new(1.0, ink)));
}

/// The size of the warning sign over a toolpath that needs attention, pixels: fixed in screen
/// space, as the ticks are.
const SIGN_PX: f32 = 20.0;

/// Where a toolpath's warning sign stands: at the first point of its first cut, and only when it
/// needs attention.
fn sign_at(look: Look, runs: &[(Stroke, Vec<Pos2>)]) -> Option<Pos2> {
    look.attention.then(|| runs.iter().find(|(stroke, points)| *stroke == Stroke::Cut && !points.is_empty()).map(|(_, points)| points[0]))?
}

/// A warning sign, a filled triangle holding an exclamation mark, standing just above `at` on a
/// round backing in the panel's colour, so it reads over a deep cut's many passes.
fn draw_warning_sign(painter: &Painter, at: Pos2, fill: egui::Color32, backing: egui::Color32) {
    let base = at.y - 5.0;
    let half = SIGN_PX * 0.5;
    let top = base - SIGN_PX * 0.9;
    let alpha = fill.a() as f32 / 255.0;
    let ink = egui::Color32::from_gray(20).gamma_multiply(alpha);
    let middle = Pos2::new(at.x, base - SIGN_PX * 0.38);
    painter.add(Shape::Circle(egui::epaint::CircleShape {
        center: middle,
        radius: SIGN_PX * 0.72,
        fill: backing.gamma_multiply(alpha),
        stroke: Line::new(1.0, ink),
    }));
    painter.add(Shape::convex_polygon(
        vec![Pos2::new(at.x, top), Pos2::new(at.x + half, base), Pos2::new(at.x - half, base)],
        fill,
        Line::new(1.0, ink),
    ));
    painter.add(Shape::line_segment([Pos2::new(at.x, top + 5.5), Pos2::new(at.x, base - 6.5)], Line::new(2.0, ink)));
    painter.add(Shape::circle_filled(Pos2::new(at.x, base - 3.2), 1.2, ink));
}

/// The segments as screen polylines: each run of joined segments of one kind, projected. A point
/// behind the camera ends the run.
fn runs(lines: &[Segment], proj: &Proj) -> Vec<(Stroke, Vec<Pos2>)> {
    let mut out: Vec<(Stroke, Vec<Pos2>)> = Vec::new();
    let mut last: Option<(Stroke, cad_values::Vec3)> = None;
    for s in lines {
        let (Some(a), Some(b)) = (proj.to_screen(s.a), proj.to_screen(s.b)) else {
            last = None;
            continue;
        };
        match (last, out.last_mut()) {
            (Some((k, end)), Some((_, points))) if k == s.stroke && end == s.a => points.push(b),
            _ => out.push((s.stroke, vec![a, b])),
        }
        last = Some((s.stroke, s.b));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;
    use serde_json::{Value, json};

    fn run(h: &mut Harness, id: &str, p: Value) -> Value {
        h.app.session.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    /// A double-sided 100 × 50 sheet, a 3.175 mm Bit and a 40 × 10 rectangle at (10, 10), with
    /// an outside profile 3 mm deep on `side`, not yet computed; and its toolpath's id.
    fn routed(side: u8) -> (Harness, Value) {
        let mut h = Harness::new();
        run(&mut h, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "job_type": "double_sided"}));
        run(&mut h, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
        let sketch = run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].clone();
        run(&mut h, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 20]}));
        run(&mut h, "sketch.finish", json!({}));
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = run(
            &mut h,
            "routing.toolpath.profile",
            json!({"tool": "Bit", "sources": sources, "depth": 3.0, "ramp_angle_deg": 0.0, "material_side": side}),
        );
        (h, made["toolpath"]["id"].clone())
    }

    /// The least and most of coordinate `i` over the cut segments' ends.
    fn span(d: &Drawn, i: usize) -> (f64, f64) {
        let pick = |p: cad_values::Vec3| [p.x, p.y, p.z][i];
        d.lines
            .iter()
            .filter(|s| s.stroke == Stroke::Cut)
            .flat_map(|s| [pick(s.a), pick(s.b)])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)))
    }

    /// Nothing is drawn until the toolpath is computed; then its plunge from the top and its cut
    /// round the rectangle, the tool's radius outside it, 3 mm down — and the same lines again
    /// while nothing changes. An edit elsewhere in the design does not thin a toolpath's lines
    /// again on the window thread — the build after it draws the very lines of the build before
    /// (the same `Arc`) while the toolpath's kept result and turn-over are the same — and the
    /// states are worked out again only for a new design or model, not for an eye. A new result for
    /// the toolpath is thinned anew.
    #[test]
    fn an_unrelated_edit_reuses_the_thinned_lines() {
        let (mut h, id) = routed(1);
        let id = id.as_u64().unwrap();
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        let lines = |h: &Harness| drawn(&h.app).iter().find(|d| d.id == id).map(|d| Arc::clone(&d.lines)).expect("drawn");
        let before = lines(&h);
        // An unrelated edit: a second sketch the toolpath does not cut.
        run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Elsewhere"}));
        run(&mut h, "sketch.circle.center", json!({"center": [80, 40], "radius": 3}));
        run(&mut h, "sketch.finish", json!({}));
        assert!(Arc::ptr_eq(&before, &lines(&h)), "the same lines, not thinned again");
        // An eye toggle elsewhere keeps the states of the build before.
        let states = current(&h.app).map(|c| Arc::clone(&c.states)).unwrap();
        h.app.toolpath_eye.insert(9999);
        assert!(Arc::ptr_eq(&states, &current(&h.app).map(|c| Arc::clone(&c.states)).unwrap()), "an eye works out no state");
        // A new result is thinned anew.
        run(&mut h, "routing.toolpath.profile", json!({"id": id, "depth": 2.0}));
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        assert!(!Arc::ptr_eq(&before, &lines(&h)), "a new result draws new lines");
    }

    /// The Toolpaths folder's eye is the folder's: it hides every toolpath's lines while it holds,
    /// the rows keep their own eyes untouched, and showing the folder again brings back what no
    /// row's eye hides. The Browser sends the design's own `toolpaths` key to browser.visibility,
    /// which refuses it without the engine's acceptance of the standalone key.
    #[test]
    fn the_toolpaths_folder_eye_hides_every_lines_and_back() {
        let (mut h, id) = routed(1);
        let id = id.as_u64().unwrap();
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        assert_eq!(drawn(&h.app).len(), 1, "drawn");
        // A row's own eye hides its toolpath alone, and shows it again.
        h.app.toolpath_eye.insert(id);
        assert!(drawn(&h.app).is_empty(), "the row's eye hides it");
        h.app.toolpath_eye.remove(&id);
        assert_eq!(drawn(&h.app).len(), 1, "and shows it again");
        // The folder's eye hides them all; the row's eye state never changes.
        crate::browser::toggle_folder(&mut h.app, crate::browser::TOOLPATHS);
        assert!(h.app.session.folder_hidden(crate::browser::TOOLPATHS), "the folder hides");
        assert!(drawn(&h.app).is_empty(), "and the lines with it");
        crate::browser::toggle_folder(&mut h.app, crate::browser::TOOLPATHS);
        assert!(!h.app.session.folder_hidden(crate::browser::TOOLPATHS), "showing brings the folder back");
        assert!(h.app.toolpath_eye.is_empty(), "the row's own eye stayed as it was");
        assert_eq!(drawn(&h.app).len(), 1, "and the lines with it");
    }

    #[test]
    fn a_computed_toolpath_draws_its_moves() {
        let (mut h, _) = routed(1);
        assert!(drawn(&h.app).is_empty(), "never computed: nothing to draw, and nothing computed to draw it");
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        let d = drawn(&h.app);
        assert_eq!(d.len(), 1);
        assert!(d[0].up_to_date);
        let first = d[0].lines.first().map(|s| (s.stroke, s.a.z, s.b.z));
        assert_eq!(first, Some((Stroke::Plunge, 0.0, -3.0)));
        let r = 3.175 / 2.0;
        // Drawn within the display's thinning of the computed cut (DISPLAY_TOLERANCE, 0.02 mm).
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() <= 0.021 && (a.1 - b.1).abs() <= 0.021;
        let (x, y) = (span(&d[0], 0), span(&d[0], 1));
        assert!(near(x, (10.0 - r, 50.0 + r)) && near(y, (10.0 - r, 20.0 + r)), "x {x:?} y {y:?}");
        assert_eq!(span(&d[0], 2), (-3.0, -3.0));
        assert!(Arc::ptr_eq(&d, &drawn(&h.app)), "built once, drawn every frame");
    }

    /// An edit since the toolpath was computed draws it faint, as it last was; so is one
    /// left out of the G-code.
    #[test]
    fn stale_toolpaths_and_ones_left_out_draw_faint() {
        let (mut h, id) = routed(1);
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        run(&mut h, "routing.toolpath.profile", json!({"id": id, "depth": 2.0}));
        let d = drawn(&h.app);
        assert_eq!(d.len(), 1);
        assert!(!d[0].up_to_date, "stale until computed again");
        assert_eq!(span(&d[0], 2), (-3.0, -3.0), "the result it last had");
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        assert!(drawn(&h.app)[0].up_to_date);
        run(&mut h, "routing.toolpath.enable", json!({"toolpath": id, "enabled": false}));
        assert!(!drawn(&h.app)[0].up_to_date, "left out of the G-code, it shows faint: the eye hides it");
    }

    /// Frames until the facts the Browser's rows show (times, checks) are in.
    fn facts_in(h: &mut Harness) {
        for _ in 0..500 {
            h.frames(1);
            if crate::routing_facts::settled(&h.app) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the facts never came in");
    }

    /// The state the toolpath's Browser row shows.
    fn row_state(h: &Harness, id: u64) -> RowStatus {
        let status = statuses(&h.app).iter().find(|s| s.id == id).map(|s| s.state).unwrap();
        crate::browser::shown_state(status, crate::routing_facts::of(&h.app, id).is_some_and(|f| f.attention))
    }

    /// A toolpath whose Browser row needs attention is drawn as needing attention: a profile
    /// 25 mm deep in the 18 mm sheet, which the export warns reaches into the bed, though its
    /// result is up to date. Up to date, stale and left out still draw as they did.
    #[test]
    fn a_toolpath_needing_attention_is_drawn_so() {
        let (mut h, id) = routed(1);
        let id = id.as_u64().unwrap();
        let plain = Look { faint: false, attention: false };
        let faint = Look { faint: true, attention: false };
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        facts_in(&mut h);
        assert_eq!(row_state(&h, id), RowStatus::UpToDate);
        assert_eq!(looks(&h.app), vec![(id, plain)], "up to date");
        run(&mut h, "routing.toolpath.profile", json!({"id": id, "depth": 25.0}));
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        facts_in(&mut h);
        assert_eq!(row_state(&h, id), RowStatus::NeedsAttention, "{:?}", crate::routing_facts::of(&h.app, id));
        assert!(drawn(&h.app)[0].up_to_date, "its result is the design's as it is");
        assert_eq!(looks(&h.app), vec![(id, Look { faint: false, attention: true })], "drawn as its row shows it");
        run(&mut h, "routing.toolpath.profile", json!({"id": id, "depth": 2.0}));
        facts_in(&mut h);
        assert_eq!(row_state(&h, id), RowStatus::Stale);
        assert_eq!(looks(&h.app), vec![(id, faint)], "stale");
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        facts_in(&mut h);
        assert_eq!(looks(&h.app), vec![(id, plain)], "up to date again");
        run(&mut h, "routing.toolpath.enable", json!({"toolpath": id, "enabled": false}));
        facts_in(&mut h);
        assert_eq!(looks(&h.app), vec![(id, faint)], "left out of the G-code");
    }

    /// The sign stands where the first cut starts, after any rapid or plunge, and only on a
    /// toolpath that needs attention.
    #[test]
    fn the_warning_sign_marks_where_cutting_starts_only_when_attention_is_needed() {
        let runs = vec![
            (Stroke::Rapid, vec![Pos2::new(0.0, 0.0), Pos2::new(10.0, 0.0)]),
            (Stroke::Plunge, vec![Pos2::new(10.0, 0.0), Pos2::new(10.0, 5.0)]),
            (Stroke::Cut, vec![Pos2::new(10.0, 5.0), Pos2::new(40.0, 5.0)]),
            (Stroke::Cut, vec![Pos2::new(50.0, 5.0), Pos2::new(60.0, 5.0)]),
        ];
        assert_eq!(sign_at(Look { faint: false, attention: true }, &runs), Some(Pos2::new(10.0, 5.0)));
        assert_eq!(sign_at(Look { faint: true, attention: true }, &runs), Some(Pos2::new(10.0, 5.0)), "a faint one too");
        assert_eq!(sign_at(Look { faint: false, attention: false }, &runs), None);
        assert_eq!(sign_at(Look { faint: false, attention: true }, &runs[..2]), None, "no cut, no sign");
    }

    /// Side 2 is computed turned over (end over end about Y 25) and drawn back where it was
    /// drawn: y 10..20 plus the tool's radius, not 30..40.
    #[test]
    fn side_2_is_drawn_where_it_was_drawn() {
        let (mut h, _) = routed(2);
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        let d = drawn(&h.app);
        let r = 3.175 / 2.0;
        let (lo, hi) = span(&d[0], 1);
        // Within the display's thinning (0.02 mm) of the cut as drawn on side 1.
        assert!((lo - (10.0 - r)).abs() <= 0.021 && (hi - (20.0 + r)).abs() <= 0.021, "{lo}..{hi}");
    }

    /// A top view of the sheet, as `brush_3d`'s tests set one up.
    fn top_proj(h: &mut Harness) -> Proj {
        h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
        h.step(&json!({"call": "ui.camera", "params": {"target": [30, 15, 0], "distance": 120}})).unwrap();
        crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap())
    }

    /// A click on a drawn line picks its toolpath, a click far from every line picks nothing, and a
    /// hidden toolpath is not drawn and so not picked either.
    #[test]
    fn clicks_near_drawn_lines_pick_their_toolpath() {
        let (mut h, id) = routed(1);
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        let proj = top_proj(&mut h);
        let want = id.as_u64().unwrap();
        let d = drawn(&h.app);
        let cut = d[0].lines.iter().find(|s| s.stroke == Stroke::Cut).expect("the computed profile cuts");
        let at = proj.to_screen(cut.a).expect("the sheet is in the top view");
        let hits = toolpath_near(&h.app, &proj, at);
        assert_eq!(hits, vec![Hit::Toolpath { id: want }], "a click on the line picks its toolpath");
        // A click well off the job picks nothing.
        let far = Pos2::new(at.x + 400.0, at.y + 400.0);
        assert!(toolpath_near(&h.app, &proj, far).is_empty(), "a click far from every line picks nothing");
        // Hidden: not drawn, so not picked either.
        crate::browser::toggle_toolpath_eye(&mut h.app, want);
        assert!(drawn(&h.app).is_empty());
        assert!(toolpath_near(&h.app, &proj, at).is_empty(), "a hidden toolpath is not picked");
    }
}
