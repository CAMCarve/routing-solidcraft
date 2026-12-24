//! The material's box when no size is set: the box that just holds the part, wherever it is drawn.
//! The one reading of it, for the G-code, the checks against the material, the turn-over of side 2
//! and the fingerprints, so they always agree.
//!
//! The part is what the job's toolpaths cut — all of them, on or off and exported or not, so files
//! exported apart share one zero — with every shown body lying under or over it, so a pocket in the
//! corner of a plate is measured from the plate. A hidden body is left out (a spare or a fixture
//! beside the part), unless a toolpath cuts it.

use std::collections::BTreeSet;

use cad_geom::Aabb2;
use cad_geom::profile::Seg2Geom as _;
use cad_values::{Seg2, Vec2, Vec3};
use solidcraft_feature_routing::compute::{Needs, model_footprint, needs};
use solidcraft_feature_routing::{Job, Kind, MouldingSide, OnTop, Setup, SourceRef, ToolpathDef, boxes_overlap};
use solidcraft_sketch::CurveKind;

use crate::canvas::{Canvas, canvas_object_id};
use crate::routing_follow::profiles_of_loops;
use crate::{ModelState, SolvedSketch};

/// The least width or height of a material that is the part's own size, mm.
const LEAST_SIZE: f64 = 1e-3;

/// `setup` with the material's size and place: the part's box when no size is set, as saved
/// otherwise (and while no toolpath says what the part is).
///
/// # Errors
///
/// With why, when what a toolpath cuts cannot be found or measured: the box of the rest is
/// another box, and a zero must not move unsaid.
///
/// `hidden` names the bodies hidden in the browser (`Session::hidden_body_names`).
pub fn placed_setup(model: &ModelState, canvases: &[Canvas], setup: &Setup, job: &Job, hidden: &BTreeSet<String>) -> Result<Setup, String> {
    let mut placed = setup.clone();
    if let Some(j) = placed.job.as_mut().filter(|j| j.fitted())
        && let Some(part) = part_box(model, canvases, setup, job, hidden)?
    {
        // A part that is a single straight line has no width: the material still has some.
        let size = part.size();
        (j.width, j.height) = (size.x.max(LEAST_SIZE), size.y.max(LEAST_SIZE));
        (j.x, j.y) = (part.min.x, part.min.y);
        // Said, not left to `fitted`'s reading of a design from before: it has a size now.
        j.fit_to_part = Some(true);
    }
    Ok(placed)
}

/// [`placed_setup`] for showing the job: as saved when the part cannot be measured (the toolpath
/// at fault says so itself, and an export refuses).
pub fn shown_setup(model: &ModelState, canvases: &[Canvas], setup: &Setup, job: &Job, hidden: &BTreeSet<String>) -> Setup {
    placed_setup(model, canvases, setup, job, hidden).unwrap_or_else(|_| setup.clone())
}

/// Whether a size and position are set and what the toolpaths that are on cut reaches outside
/// them: X0 Y0 is then a point of a box that does not hold the part. `false` when that cannot be
/// told.
pub fn part_outside_material(model: &ModelState, canvases: &[Canvas], setup: &Setup, job: &Job) -> bool {
    let Some(j) = setup.job.as_ref().filter(|j| !j.fitted()) else { return false };
    let on = Job { toolpaths: job.toolpaths.iter().filter(|tp| tp.enabled).cloned().collect(), ..Job::default() };
    let Ok(cut) = cut_box(model, canvases, setup, &on) else { return false };
    let tol = 1e-3;
    !cut.is_empty() && (cut.min.x < j.x - tol || cut.min.y < j.y - tol || cut.max.x > j.x + j.width + tol || cut.max.y > j.y + j.height + tol)
}

/// What the job's toolpaths cut, seen from above; empty with no toolpaths.
fn cut_box(model: &ModelState, canvases: &[Canvas], setup: &Setup, job: &Job) -> Result<Aabb2, String> {
    let mut cut = Aabb2::EMPTY;
    for tp in &job.toolpaths {
        let mut one = Aabb2::EMPTY;
        for source in &tp.sources {
            let b = source_box(model, canvases, setup, tp, source).map_err(|why| {
                format!(
                    "the part's box cannot be worked out: {}: {why}. Pick it again, or set the material's size and position in Job Setup",
                    tp.name
                )
            })?;
            one = one.union(&moulding_reach(model, tp).map_or(b, |by| b.inflated(by)));
        }
        cut = cut.union(&tp.copies.map_or(one, |c| c.grid().bounds(one)));
    }
    Ok(cut)
}

/// How far a moulding's cut reaches past its rails: the section's width, the finishing tool's
/// diameter, and a sample of the map the ball stands clear of (the resolution set, else an eighth
/// of the diameter, more than the map chooses). `None` for the other kinds, and for a moulding
/// cut inside closed shapes alone, which stays within them; a section not picked or gone counts as
/// none.
fn moulding_reach(model: &ModelState, tp: &ToolpathDef) -> Option<f64> {
    let Kind::Moulding(p) = &tp.kind else { return None };
    let closed_only = tp.sources.iter().all(|s| matches!(s, SourceRef::Profiles { .. }));
    if p.side == MouldingSide::Inside && closed_only {
        return None;
    }
    let ss = p.section_sketch.and_then(|id| model.sketch(id));
    let xs = ss.into_iter().flat_map(|ss| (0..ss.sketch.curves.len()).flat_map(|i| ss.sketch.segs(i)));
    // Sampled, so an arc's bulge counts.
    let (lo, hi) = xs
        .flat_map(|seg| (0..=16).map(move |k| seg.point_at(f64::from(k) / 16.0).x))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
    let width = if hi >= lo { hi - lo } else { 0.0 };
    Some(width + p.tool.diameter + p.resolution.max(p.tool.diameter / 8.0))
}

/// The part seen from above; `None` with no toolpaths. What the toolpaths cut counts whether
/// shown or not; of the other bodies, only those not in `hidden`.
fn part_box(model: &ModelState, canvases: &[Canvas], setup: &Setup, job: &Job, hidden: &BTreeSet<String>) -> Result<Option<Aabb2>, String> {
    let cut = cut_box(model, canvases, setup, job)?;
    if cut.is_empty() {
        return Ok(None);
    }
    let mut part = cut;
    // A body cut at another scale is not the part at its own size.
    let scaled = |name: &str| {
        let cuts = |tp: &ToolpathDef| tp.sources.iter().any(|s| matches!(s, SourceRef::Body { name: n, .. } if n == name));
        job.toolpaths.iter().any(|tp| tp.kind.relief().is_some_and(|(r, _)| (r.scale - 1.0).abs() > f64::EPSILON) && cuts(tp))
    };
    for body in model.bodies.iter().filter(|b| !scaled(&b.name) && !hidden.contains(&b.name)) {
        let b = body.body.exact_bounds().map_err(|e| format!("the part's box cannot be worked out: body `{}`: {e}", body.name))?;
        let b = seen_from_above(&b);
        if boxes_overlap(&b, &cut) {
            part = part.union(&b);
        }
    }
    Ok(Some(part))
}

fn seen_from_above(b: &cad_geom::Aabb3) -> Aabb2 {
    [Vec2::new(b.min.x, b.min.y), Vec2::new(b.max.x, b.max.y)].into_iter().collect()
}

/// What one source gives its toolpath to cut, seen from above.
fn source_box(model: &ModelState, canvases: &[Canvas], setup: &Setup, tp: &ToolpathDef, source: &SourceRef) -> Result<Aabb2, String> {
    let sketch = |id: u64| model.sketch(id).ok_or_else(|| format!("sketch feature {id} is gone (it was deleted)"));
    match source {
        SourceRef::Body { name, .. } => {
            let body = model.body(name).ok_or_else(|| format!("body `{name}` is gone (it was renamed or deleted)"))?;
            let b = body.body.exact_bounds().map_err(|e| format!("body `{name}` could not be measured: {e}"))?;
            // A 3D toolpath cuts it at its scale, grown from a corner.
            let Some((relief, _)) = tp.kind.relief() else { return Ok(seen_from_above(&b)) };
            let turn = setup.job.and_then(|j| j.turn_for(tp.side));
            let (lo, hi) = model_footprint(relief, [b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z], turn);
            Ok(seen_from_above(&cad_geom::Aabb3 { min: Vec3::new(lo[0], lo[1], lo[2]), max: Vec3::new(hi[0], hi[1], hi[2]) }))
        }
        // The picture lies where the toolpath puts it, in the proportions it is shown.
        SourceRef::Canvas { canvas } => {
            let id = canvas_object_id(canvas)?;
            let c = canvases.iter().find(|c| c.id == id).ok_or_else(|| format!("canvas {canvas} is gone (it was deleted)"))?;
            let Some(at) = tp.kind.image() else { return Ok(Aabb2::EMPTY) };
            let corner = Vec2::new(at.x, at.y);
            // As the cut takes them: the shown shape where the canvas is stretched, its frame's too,
            // else the picture's own.
            let [pw, ph] = c.shown_pixels().map(f64::from);
            let tall = c.shown_stretch(model).unwrap_or(ph / pw.max(1.0));
            Ok([corner, corner + Vec2::new(at.width, at.width * tall)].into_iter().collect())
        }
        SourceRef::Profiles { sketch: id, loops, sides } => {
            // Beside a model, they say where the tool may go, not what is cut.
            if matches!(needs(&tp.kind), Needs::Model | Needs::Image) {
                return Ok(Aabb2::EMPTY);
            }
            let ss = sketch(*id)?;
            if !matches!(needs(&tp.kind), Needs::Regions | Needs::Outlines) {
                return curves_box(tp, ss, |c| loops.is_empty() || loops.iter().flatten().any(|l| l == c));
            }
            let mut segs: Vec<Seg2> = Vec::new();
            if loops.is_empty() {
                segs.extend(ss.profiles.iter().flat_map(|p| p.region.outer.segs.iter().cloned()));
            }
            let picked = profiles_of_loops(ss, loops, sides).map_err(|_| format!("a picked profile of sketch `{}` is gone", ss.name))?;
            for i in picked {
                segs.extend(ss.profiles.get(i).into_iter().flat_map(|p| p.region.outer.segs.iter().cloned()));
            }
            box_on_top(ss, &segs)
        }
        SourceRef::Curves { sketch: id, curves } => curves_box(tp, sketch(*id)?, |c| curves.iter().any(|w| w == c)),
    }
}

/// The box of the sketch's curves `wanted` names, whole, as a toolpath along lines or on circles
/// cuts them: construction curves left out, and circles alone for one that cuts circles.
fn curves_box(tp: &ToolpathDef, ss: &SolvedSketch, wanted: impl Fn(&str) -> bool) -> Result<Aabb2, String> {
    let circles = matches!(needs(&tp.kind), Needs::Circles);
    let curves = ss.sketch.curves.iter().enumerate();
    let cut = curves.filter(|(_, c)| !c.construction && wanted(&c.id) && (!circles || matches!(c.kind, CurveKind::Circle { .. })));
    let segs: Vec<Seg2> = cut.flat_map(|(i, _)| ss.sketch.segs(i)).collect();
    box_on_top(ss, &segs)
}

fn box_on_top(ss: &SolvedSketch, segs: &[Seg2]) -> Result<Aabb2, String> {
    let top = OnTop::of(&ss.plane).ok_or_else(|| format!("sketch `{}` is not parallel to the XY plane", ss.name))?;
    Ok(top.bounds(segs))
}
