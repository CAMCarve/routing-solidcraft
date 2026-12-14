//! The Routing overlay: every toolpath's computed moves drawn in the 3D view (Routing plan §5.5,
//! P6.1) — cuts in the accent colour, plunges in the cut-preview colour, rapids dashed.
//!
//! It reads only what the session has already computed ([`RoutingPaths`]): the result kept for
//! each toolpath's saved fingerprint. Nothing is computed here, on the window thread; a toolpath
//! never computed draws nothing until regenerated. What is drawn is built once per design and set
//! of kept results, and each frame only projects it. A toolpath turned off is not drawn; one the
//! Browser's eye hides is not drawn; one whose design changed since it was computed (stale) is
//! drawn faint, as the result it last had. The same build answers the Browser's rows with each
//! toolpath's state ([`statuses`]), so a row and its lines cannot disagree.
//!
//! [`RoutingPaths`]: solidcraft_engine::feature_routing::RoutingPaths

use std::sync::Arc;

use egui::{Painter, Pos2, Shape, Stroke as Line};
use serde_json::Value;
use solidcraft_engine::Preview;
use solidcraft_engine::Session;
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::routing_fingerprint::{ToolpathState, fingerprint, toolpath_state};
use solidcraft_engine::feature_routing::display::display_lines;
use solidcraft_engine::feature_routing::{Segment, Stroke};

use crate::SolveApp;
use crate::viewport::Proj;

/// One toolpath as drawn: its lines, and whether they are the result of its design as it is now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Drawn {
    pub id: u64,
    pub up_to_date: bool,
    pub lines: Vec<Segment>,
}

/// What one toolpath's Browser row says about its state: a word plus a glyph, never colour alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowStatus {
    /// A regeneration under way holds the toolpath and has not reached it yet. Once the job
    /// finishes the fingerprint's truth takes over again, kept or not yet adopted (P6.5).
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
}

/// What one design draws with one set of kept results, and what its rows say. Rebuilt when the
/// design, the kept results, the running job or the eye changes; `running` is the job's address,
/// its progress and whether it has finished, so a row flips from computing to its truth as the job
/// moves, and again when adoption takes it out.
pub(crate) struct Cache {
    doc: Arc<Document>,
    computations: usize,
    running: Option<(usize, usize, usize, bool)>,
    hidden: std::collections::HashSet<u64>,
    drawn: Arc<Vec<Drawn>>,
    statuses: Arc<Vec<ToolpathStatus>>,
}

/// The build `app` would cache now: the lines drawn with `hidden` as the eye's hidden set, and
/// every toolpath's row state.
fn build(app: &SolveApp, hidden: &std::collections::HashSet<u64>) -> (Vec<Drawn>, Vec<ToolpathStatus>) {
    let Some(routing) = app.session.doc.routing.as_ref() else { return (Vec::new(), Vec::new()) };
    let model = app.session.model.state();
    // A job under way computes its queue in order: a toolpath it holds and has not recorded is
    // computing; a finished job (adopted or not yet) says nothing, the fingerprints do.
    let running = app.session.routing_paths.running();
    let (queued, done): (std::collections::HashSet<_>, std::collections::HashSet<_>) = match &running {
        Some(job) if !job.finished() => (job.queued().into_iter().collect(), job.results().iter().map(|r| r.id).collect()),
        _ => (std::collections::HashSet::new(), std::collections::HashSet::new()),
    };
    let mut drawn = Vec::new();
    let mut statuses = Vec::new();
    for tp in routing.job.toolpaths.iter() {
        let tp_state = toolpath_state(&app.session.doc, &model, &routing.setup, tp);
        let (state, why) = match &tp_state {
            ToolpathState::NeedsAttention(why) => (RowStatus::NeedsAttention, Some(why.clone())),
            ToolpathState::UpToDate => (RowStatus::UpToDate, None),
            ToolpathState::Stale => (RowStatus::Stale, None),
            ToolpathState::NeverComputed => (RowStatus::NeverComputed, None),
        };
        let state = if queued.contains(&tp.id) && !done.contains(&tp.id) { RowStatus::Computing } else { state };
        statuses.push(ToolpathStatus { id: tp.id.0, state, why });
        if !tp.enabled || hidden.contains(&tp.id.0) {
            continue;
        }
        let Some(inputs) = &tp.inputs else { continue };
        let Some(ops) = app.session.routing_paths.get(tp.id, inputs) else { continue };
        let up_to_date = matches!(tp_state, ToolpathState::UpToDate);
        drawn.push(Drawn { id: tp.id.0, up_to_date, lines: display_lines(&routing.setup, tp, &ops) });
    }
    (drawn, statuses)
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
    let hidden = app.toolpath_eye.clone();
    let Ok(mut cache) = app.viewport.routing_overlay.lock() else {
        let (drawn, statuses) = build(app, &hidden);
        return Some(Arc::new(Cache { doc: doc.clone(), computations, running, hidden, drawn: Arc::new(drawn), statuses: Arc::new(statuses) }));
    };
    if let Some(c) = cache.as_ref()
        && Arc::ptr_eq(&c.doc, doc)
        && c.computations == computations
        && c.running == running
        && c.hidden == hidden
    {
        return Some(Arc::clone(cache.as_ref().unwrap()));
    }
    let (drawn, statuses) = build(app, &hidden);
    *cache = Some(Arc::new(Cache { doc: doc.clone(), computations, running, hidden, drawn: Arc::new(drawn), statuses: Arc::new(statuses) }));
    Some(Arc::clone(cache.as_ref().unwrap()))
}

/// The toolpaths drawn now: built when the design or the kept results change, else the last.
pub(crate) fn drawn(app: &SolveApp) -> Arc<Vec<Drawn>> {
    current(app).map_or_else(|| Arc::default(), |c| c.drawn.clone())
}

/// What the Browser's toolpath rows say now: one entry per toolpath, in cutting order.
pub(crate) fn statuses(app: &SolveApp) -> Arc<Vec<ToolpathStatus>> {
    current(app).map_or_else(|| Arc::default(), |c| c.statuses.clone())
}

/// The lines `app` draws with `hidden` as the eye's hidden set: the filter the Browser's eyes
/// drive, taken as a parameter so a test drives it without the session's own state.
#[cfg(test)]
pub(crate) fn drawn_for(app: &SolveApp, hidden: &std::collections::HashSet<u64>) -> Vec<Drawn> {
    build(app, hidden).0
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
    let inputs = fingerprint(&p.model.state(), &p.doc.canvases, &routing.setup, tp).ok()?;
    let ops = s.routing_paths.get(tp.id, &inputs)?;
    Some((id, display_lines(&routing.setup, tp, &ops)))
}

/// Draws the toolpaths over the view. Joined segments of one kind are drawn as one line, so a
/// toolpath costs a shape per run, not per move. A routing dialog's live preview is drawn
/// highlighted over them, and the toolpath it edits is left out, so its design's own result is
/// not drawn twice beside the preview's.
pub(crate) fn draw(app: &SolveApp, painter: &Painter, proj: &Proj) {
    let drawn = drawn(app);
    let editing = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::RoutingToolpath(s)) => s.id,
        _ => None,
    };
    let preview = app.preview.routing.as_ref();
    if drawn.is_empty() && preview.is_none() {
        return;
    }
    let t = solidcraft_theme::Tokens::get();
    for d in drawn.iter() {
        if editing.is_some_and(|id| id == d.id) {
            continue;
        }
        let faint = |c: egui::Color32| if d.up_to_date { c } else { c.gamma_multiply(0.35) };
        let line = |s: Stroke| match s {
            Stroke::Cut => Line::new(1.5, faint(t.accent)),
            Stroke::Plunge => Line::new(1.5, faint(t.preview_cut)),
            Stroke::Rapid => Line::new(1.0, faint(t.construction_geom)),
        };
        for (stroke, points) in runs(&d.lines, proj) {
            if stroke == Stroke::Rapid {
                painter.extend(Shape::dashed_line(&points, line(stroke), 4.0, 3.0));
            } else {
                painter.add(Shape::line(points, line(stroke)));
            }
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
    /// while nothing changes.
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

    /// An edit since the toolpath was computed draws it faint, as it last was; a toolpath turned
    /// off is not drawn.
    #[test]
    fn stale_toolpaths_draw_faint_and_off_ones_not_at_all() {
        let (mut h, id) = routed(1);
        run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
        run(&mut h, "routing.toolpath.profile", json!({"id": id, "depth": 2.0}));
        let d = drawn(&h.app);
        assert_eq!(d.len(), 1);
        assert!(!d[0].up_to_date, "stale until computed again");
        assert_eq!(span(&d[0], 2), (-3.0, -3.0), "the result it last had");
        run(&mut h, "routing.toolpath.enable", json!({"toolpath": id, "enabled": false}));
        assert!(drawn(&h.app).is_empty());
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
}
