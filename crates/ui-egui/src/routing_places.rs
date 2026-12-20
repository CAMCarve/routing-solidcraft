//! Start points and holding tabs placed by hand for a toolpath: kept in its form, clicked in the
//! view, drawn on the curves they are on (CAMCarve/routing#56, #57).
//!
//! A place is kept as the engine keeps it, a share of the length of the curve it is on, so it
//! moves with the curve. While the form's button is down, a click beside an outline the toolpath
//! cuts adds a place there; a click on a place takes it up, the next click moves it, and a second
//! click on it takes it away. Even tabs and the places where drawn lines cross the cuts come from
//! `routing.toolpath.places`.

use cad_values::Vec3;
use egui::{Painter, Pos2, Shape, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::SolvedSketch;
use solidcraft_engine::feature_routing::{CurvePoint, MAX_POINTS, nearest_place, place_at, polyline};
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs_routing_2d::{CROSSING_LINES, sources_now};
use crate::viewport::{Proj, seg_dist};

/// How near a click must be to a curve, and to a place, in points.
const CURVE_PX: f32 = 16.0;
const PLACE_PX: f32 = 10.0;
/// How finely a curve is followed, mm: the engine's own step for what a toolpath cuts.
const STEP: f64 = 0.15;

/// What is placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Which {
    Start,
    Tab,
}

/// What a button asked the engine for, answered on the next frame ([`answer`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// The even tabs, as placed ones.
    Even,
    /// A tab where each drawn line picked crosses a cut.
    Crossing,
}

/// A form's places.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Places {
    pub(crate) starts: Vec<CurvePoint>,
    pub(crate) tabs: Vec<CurvePoint>,
    /// What clicks in the view place now.
    pub(crate) mode: Option<Which>,
    /// The place taken up, among those of the mode.
    chosen: Option<usize>,
    pub(crate) ask: Option<Ask>,
}

impl Places {
    /// A held kind's places.
    pub(crate) fn held(kind: &Value) -> Self {
        let list = |key: &str| kind.get(key).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
        Self { starts: list("start_points"), tabs: list("tab_points"), ..Self::default() }
    }

    pub(crate) fn of(&self, which: Which) -> &Vec<CurvePoint> {
        match which {
            Which::Start => &self.starts,
            Which::Tab => &self.tabs,
        }
    }

    fn of_mut(&mut self, which: Which) -> &mut Vec<CurvePoint> {
        match which {
            Which::Start => &mut self.starts,
            Which::Tab => &mut self.tabs,
        }
    }

    pub(crate) fn json(&self, which: Which) -> Value {
        self.of(which).iter().map(|p| json!({"sketch": p.sketch, "curve": p.curve, "at": p.at})).collect()
    }

    /// Placing `which` on, or off when it was on.
    pub(crate) fn toggle(&mut self, which: Which) {
        self.mode = (self.mode != Some(which)).then_some(which);
        self.chosen = None;
    }

    pub(crate) fn clear(&mut self, which: Which) {
        self.of_mut(which).clear();
        self.chosen = None;
    }

    /// A click on place `i`: taken up, or away when it was up.
    fn touch(&mut self, which: Which, i: usize) {
        if self.chosen == Some(i) {
            if i < self.of(which).len() {
                self.of_mut(which).remove(i);
            }
            self.chosen = None;
        } else {
            self.chosen = Some(i);
        }
    }

    /// A click beside a curve: the place taken up goes there, or a new one does.
    fn put(&mut self, which: Which, place: CurvePoint) {
        let chosen = self.chosen.take();
        let places = self.of_mut(which);
        if let Some(held) = chosen.and_then(|i| places.get_mut(i)) {
            *held = place;
        } else if places.len() < MAX_POINTS {
            places.push(place);
        }
    }
}

/// The curve `id` of a solved sketch, as a polyline in the sketch's own plane.
fn curve_of(ss: &SolvedSketch, id: &str) -> Option<Vec<cad_values::Vec2>> {
    let i = ss.sketch.curves.iter().position(|c| c.id == id)?;
    Some(polyline(&ss.sketch.segs(i), STEP))
}

/// Where a place is now, or `None` when its curve is gone.
fn world(app: &SolveApp, p: &CurvePoint) -> Option<Vec3> {
    let model = app.session.model.state();
    let ss = model.sketch(p.sketch)?;
    Some(ss.plane.to_world(place_at(&curve_of(ss, &p.curve)?, p.at)?))
}

/// The sketches and curves `sources` pick: a profile pick with no loops is every curve.
fn curves_of(sources: &[Value]) -> Vec<(u64, Option<Vec<String>>)> {
    let text = |v: &Value| v.as_str().map(str::to_string);
    sources
        .iter()
        .filter_map(|s| {
            let sketch = s.get("sketch")?.as_u64()?;
            let ids: Vec<String> = match (s.get("loops").and_then(Value::as_array), s.get("curves").and_then(Value::as_array)) {
                (Some(loops), _) => loops.iter().filter_map(Value::as_array).flatten().filter_map(text).collect(),
                (None, Some(curves)) => curves.iter().filter_map(text).collect(),
                _ => return None,
            };
            Some((sketch, (!ids.is_empty()).then_some(ids)))
        })
        .collect()
}

/// The place on the curves of `sources` nearest to a click, when the click is beside one.
fn place_under(app: &SolveApp, proj: &Proj, sources: &[Value], pos: Pos2) -> Option<CurvePoint> {
    let model = app.session.model.state();
    let (origin, direction) = proj.ray(pos);
    let mut best: Option<(f32, CurvePoint)> = None;
    for (sketch, ids) in curves_of(sources) {
        let Some(ss) = model.sketch(sketch) else { continue };
        let Some(hit) = ss.plane.intersect_ray(origin, direction) else { continue };
        let at = ss.plane.to_local(hit);
        // A profile's holes are cut too, and their curves are not among its outer loop's.
        let holes = |id: &String| {
            ss.profiles.iter().any(|p| {
                ids.as_ref().is_some_and(|ids| p.outer_curves.iter().all(|c| ids.contains(c))) && p.hole_curves.iter().flatten().any(|c| c == id)
            })
        };
        for c in ss.sketch.curves.iter().filter(|c| !c.construction) {
            if ids.as_ref().is_some_and(|ids| !ids.contains(&c.id)) && !holes(&c.id) {
                continue;
            }
            let Some(place) = curve_of(ss, &c.id).and_then(|line| nearest_place(&line, at)) else { continue };
            let Some(shown) = proj.to_screen(ss.plane.to_world(place.point)) else { continue };
            let far = seg_dist(pos, shown, shown);
            if far <= CURVE_PX && best.as_ref().is_none_or(|(d, _)| far < *d) {
                best = Some((far, CurvePoint { sketch, curve: c.id.clone(), at: place.at }));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// A click in the view while a toolpath's form places start points or tabs. True when the click
/// was for that: every click is, until the form's button is pressed again.
pub(crate) fn click(app: &mut SolveApp, proj: &Proj, pos: Pos2) -> bool {
    let Some(dialog) = app.dialog.as_ref() else { return false };
    let Kind::RoutingToolpath(form) = &dialog.kind else { return false };
    let Some(which) = form.places.mode else { return false };
    if app.applying.is_some() {
        return true;
    }
    let near = form.places.of(which).iter().enumerate().filter_map(|(i, p)| {
        let at = proj.to_screen(world(app, p)?)?;
        let d = seg_dist(pos, at, at);
        (d <= PLACE_PX).then_some((d, i))
    });
    let held = near.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, i)| i);
    let put = if held.is_none() { place_under(app, proj, &sources_now(app, form, &dialog.inputs), pos) } else { None };
    if let Some(Kind::RoutingToolpath(form)) = app.dialog.as_mut().map(|d| &mut d.kind) {
        match (held, put) {
            (Some(i), _) => form.places.touch(which, i),
            (None, Some(place)) => form.places.put(which, place),
            (None, None) => {}
        }
    }
    true
}

/// Answers what a form's button asked for ([`Ask`]).
pub(crate) fn answer(app: &mut SolveApp) {
    let Some(dialog) = app.dialog.as_ref() else { return };
    let Kind::RoutingToolpath(form) = &dialog.kind else { return };
    let Some(ask) = form.places.ask else { return };
    let sources = sources_now(app, form, &dialog.inputs);
    let mut asked: Vec<Value> = Vec::new();
    match ask {
        Ask::Even => asked.extend(form.even_tabs()),
        Ask::Crossing => {
            let mut lines: Vec<(u64, Vec<String>)> = Vec::new();
            for sel in dialog.inputs.iter().filter(|i| i.label == CROSSING_LINES).flat_map(|i| &i.items) {
                let Sel::SketchCurve { id, sketch: Some(sketch) } = sel else { continue };
                match lines.iter_mut().find(|(s, _)| s == sketch) {
                    Some((_, ids)) => ids.push(id.clone()),
                    None => lines.push((*sketch, vec![id.clone()])),
                }
            }
            asked.extend(lines.into_iter().map(|(sketch, curves)| json!({"crossing": {"type": "curves", "sketch": sketch, "curves": curves}})));
        }
    }
    let mut found: Vec<CurvePoint> = Vec::new();
    let mut refused = None;
    if !sources.is_empty() {
        for mut params in asked {
            if let Some(p) = params.as_object_mut() {
                p.insert("sources".into(), Value::Array(sources.clone()));
            }
            match app.session.execute("routing.toolpath.places", &params) {
                Ok(reply) => found.extend(reply.get("places").and_then(Value::as_array).into_iter().flatten().filter_map(|p| {
                    Some(CurvePoint { sketch: p.get("sketch")?.as_u64()?, curve: p.get("curve")?.as_str()?.to_string(), at: p.get("at")?.as_f64()? })
                })),
                Err(e) => refused = Some(e.to_string()),
            }
        }
    }
    let Some(dialog) = app.dialog.as_mut() else { return };
    if let Kind::RoutingToolpath(form) = &mut dialog.kind {
        form.places.ask = None;
        form.places.chosen = None;
        if refused.is_none() {
            let tabs = &mut form.places.tabs;
            match ask {
                Ask::Even if !found.is_empty() => *tabs = found,
                Ask::Even => {}
                // Pressed twice, a crossing holds one tab.
                Ask::Crossing => {
                    let same = |a: &CurvePoint, b: &CurvePoint| a.sketch == b.sketch && a.curve == b.curve && (a.at - b.at).abs() < 1e-9;
                    let fresh: Vec<CurvePoint> = found.into_iter().filter(|p| !tabs.iter().any(|t| same(t, p))).collect();
                    tabs.extend(fresh);
                    tabs.truncate(MAX_POINTS);
                }
            }
        }
    }
    dialog.pick_refused = None;
    if let Some(why) = refused {
        app.set_status(why, true);
    }
}

/// Draws an open toolpath form's places: a ring where a cut starts, a filled square where a tab
/// stands, larger for the one taken up.
pub(crate) fn draw(app: &SolveApp, painter: &Painter, proj: &Proj) {
    let Some(Kind::RoutingToolpath(form)) = app.dialog.as_ref().map(|d| &d.kind) else { return };
    let t = solidcraft_theme::Tokens::get();
    let marks = |which: Which| form.places.of(which).iter().enumerate().map(move |(i, p)| (which, i, p));
    let starts = marks(Which::Start).filter(|_| form.picks_starts());
    for (which, i, p) in starts.chain(marks(Which::Tab)) {
        let Some(at) = world(app, p).and_then(|w| proj.to_screen(w)) else { continue };
        let up = form.places.mode == Some(which) && form.places.chosen == Some(i);
        let size = if up { 7.0 } else { 5.0 };
        let ink = if up { t.sel_edge } else { t.accent };
        match which {
            Which::Start => painter.add(Shape::circle_stroke(at, size, Stroke::new(2.0, ink))),
            Which::Tab => painter.add(Shape::rect_filled(egui::Rect::from_center_size(at, egui::Vec2::splat(size * 2.0)), 1.0, ink)),
        };
    }
}
