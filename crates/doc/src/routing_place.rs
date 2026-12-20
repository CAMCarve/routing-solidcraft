//! The material's box when no size is set (CAMCarve/routing#49): the box that just holds the part,
//! wherever it is drawn. The one reading of it, for the G-code, the checks against the material,
//! the turn-over of side 2 and the fingerprints, so they always agree.
//!
//! The part is what the job's toolpaths cut — all of them, on or off and exported or not, so
//! files exported apart share one zero — with every body lying under or over it, so a pocket in
//! the corner of a plate is measured from the plate.

use cad_geom::Aabb2;
use cad_values::{Seg2, Vec2};
use solidcraft_feature_routing::compute::{Needs, needs};
use solidcraft_feature_routing::{Job, OnTop, Setup, SourceRef, ToolpathDef, boxes_overlap};
use solidcraft_sketch::{CurveKind, profile_by_curves};

use crate::canvas::Canvas;
use crate::{ModelState, SolvedSketch, ids::ObjectId};

/// The least width or height of a material that is the part's own size, mm.
const LEAST_SIZE: f64 = 1e-3;

/// `setup` with the material's size and place: the part's box when no size is set, as saved
/// otherwise (and while no toolpath says what the part is).
///
/// # Errors
///
/// With why, when what a toolpath cuts cannot be found or measured: the box of the rest is
/// another box, and a zero must not move unsaid.
pub fn placed_setup(model: &ModelState, canvases: &[Canvas], setup: &Setup, job: &Job) -> Result<Setup, String> {
    let mut placed = setup.clone();
    if let Some(j) = placed.job.as_mut().filter(|j| j.fitted())
        && let Some(part) = part_box(model, canvases, job)?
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
pub fn shown_setup(model: &ModelState, canvases: &[Canvas], setup: &Setup, job: &Job) -> Setup {
    placed_setup(model, canvases, setup, job).unwrap_or_else(|_| setup.clone())
}

/// Whether a size and position are set and what the toolpaths cut reaches outside them: X0 Y0 is
/// then a point of a box the part is not in. `false` when that cannot be told.
pub fn part_outside_material(model: &ModelState, canvases: &[Canvas], setup: &Setup, job: &Job) -> bool {
    let Some(j) = setup.job.as_ref().filter(|j| !j.fitted()) else { return false };
    let Ok(cut) = cut_box(model, canvases, job) else { return false };
    let tol = 1e-3;
    !cut.is_empty() && (cut.min.x < j.x - tol || cut.min.y < j.y - tol || cut.max.x > j.x + j.width + tol || cut.max.y > j.y + j.height + tol)
}

/// What the job's toolpaths cut, seen from above; empty with no toolpaths.
fn cut_box(model: &ModelState, canvases: &[Canvas], job: &Job) -> Result<Aabb2, String> {
    let mut cut = Aabb2::EMPTY;
    for tp in &job.toolpaths {
        for source in &tp.sources {
            let b = source_box(model, canvases, tp, source).map_err(|why| {
                format!(
                    "the part's box cannot be worked out: {}: {why}. Pick it again, or set the material's size and position in Job Setup",
                    tp.name
                )
            })?;
            cut = cut.union(&b);
        }
    }
    Ok(cut)
}

/// The part seen from above; `None` with no toolpaths.
fn part_box(model: &ModelState, canvases: &[Canvas], job: &Job) -> Result<Option<Aabb2>, String> {
    let cut = cut_box(model, canvases, job)?;
    if cut.is_empty() {
        return Ok(None);
    }
    let mut part = cut;
    for body in &model.bodies {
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
fn source_box(model: &ModelState, canvases: &[Canvas], tp: &ToolpathDef, source: &SourceRef) -> Result<Aabb2, String> {
    let sketch = |id: u64| model.sketch(id).ok_or_else(|| format!("sketch feature {id} is gone (it was deleted)"));
    match source {
        SourceRef::Body { name, .. } => {
            let body = model.body(name).ok_or_else(|| format!("body `{name}` is gone (it was renamed or deleted)"))?;
            Ok(seen_from_above(&body.body.exact_bounds().map_err(|e| format!("body `{name}` could not be measured: {e}"))?))
        }
        // The picture lies where the toolpath puts it, in the proportions it is shown.
        SourceRef::Canvas { canvas } => {
            let c =
                canvases.iter().find(|c| c.id == ObjectId::numbered(*canvas)).ok_or_else(|| format!("canvas {canvas} is gone (it was deleted)"))?;
            let Some(at) = tp.kind.image() else { return Ok(Aabb2::EMPTY) };
            let corner = Vec2::new(at.x, at.y);
            let size = Vec2::new(c.width, c.height()) * (at.width / c.width);
            Ok([corner, corner + size].into_iter().collect())
        }
        SourceRef::Profiles { sketch: id, loops } => {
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
            for curves in loops {
                let i = profile_by_curves(&ss.profiles, curves).map_err(|_| format!("a picked profile of sketch `{}` is gone", ss.name))?;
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
