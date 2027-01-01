//! The fingerprint of a toolpath's inputs: the digest of everything the toolpath was last computed
//! from — its sources' exact solved geometry, its parameters and tool, and the setups — saved on
//! the toolpath itself ([`solidcraft_feature_routing::ToolpathDef::inputs`]) and compared with the
//! inputs as they are now, so a design edit marks the toolpath stale or leaves it up to date. A
//! finished computation is adopted only while its fingerprint still matches, and [`toolpath_state`]
//! is the stale and needs-attention rule the design shows.
//!
//! The rules: every number is rounded to 0.1 µm and the solver's flags (`fixed`,
//! `fully_constrained`) are dropped at any depth, so solver noise, sub-0.1 µm moves and constraints
//! that move nothing do not count; a sketch counts through its solved geometry — plane, points,
//! curves, 3D wires and the profiles' curve membership — never through its constraints or solver
//! state; a body through its measured shape and each of its faces' area and centre, so an edit that
//! keeps the whole-body numbers but moves a face is seen. The toolpath's parameters and tool are in
//! the fingerprint too, and it rides on the toolpath under its stable id, not on a map keyed by
//! name — a rename, a reordering or a duplicate-id repair's renumbering leaves the toolpath up to
//! date.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use solidcraft_feature_routing::setup::Side;
use solidcraft_feature_routing::{After, Boundary, Fingerprint, JobSetup, Kind, PocketParams, Setup, SourceRef, ToolpathDef};

use crate::canvas::{Canvas, canvas_object_id};
use crate::routing_follow::{SourceStatus, source_statuses};
use crate::{Document, ModelState};

/// The keys the fingerprint drops at any depth: the solver's flags.
const FLAGS: [&str; 2] = ["fixed", "fully_constrained"];

/// Where a toolpath stands with its last computation, after the design changed.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolpathState {
    /// Its inputs are what they were when it was last computed: the last result is still what it
    /// cuts, and nothing needs doing.
    UpToDate,
    /// Its inputs changed since: the toolpath recomputes in the background and its last result
    /// stays visible until the new one is adopted.
    Stale,
    /// Never computed: no fingerprint saved. The regeneration command queues it.
    NeverComputed,
    /// A source is not found, or its geometry could not be measured: why. It keeps its last good
    /// result until its source is picked again — needs attention, never silently retargeted, and
    /// not merely "stale": a recomputation cannot run on a lost source.
    NeedsAttention(String),
}

/// The fingerprint of `toolpath`'s inputs as they are now: its sources' solved geometry, its
/// parameters and tool, and the setups — a SHA-256 digest of a canonical JSON value, in hex
/// ([`solidcraft_feature_routing::Fingerprint`]).
///
/// The same inputs always give the same digest, across runs and builds; the value's keys are
/// sorted and its numbers rounded to 0.1 µm, so nothing that does not move what the toolpath cuts
/// changes it.
///
/// `toolpath` is the toolpath as the job cuts it (`ToolSnapshot::for_job`): its tools' pass depth
/// and stepover follow the job's material, and the passes follow them.
///
/// # Errors
///
/// With why, when a source could not be measured: a sketch that did not solve, a body that is
/// gone, or the kernel refusing a measure. [`toolpath_state`] checks the sources' statuses first
/// and turns this into [`ToolpathState::NeedsAttention`].
pub fn fingerprint(state: &ModelState, canvases: &[Canvas], setup: &Setup, toolpath: &ToolpathDef) -> Result<Fingerprint, String> {
    let mut seen: BTreeMap<u64, Value> = BTreeMap::new();
    let mut sources = Vec::with_capacity(toolpath.sources.len());
    for source in &toolpath.sources {
        sources.push(source_input(state, canvases, source, &mut seen)?);
    }
    // A setting that came later, left as the cut always was, adds nothing: a toolpath fingerprinted
    // before it is still up to date.
    let kind = toolpath.kind.inputs().map_err(|e| format!("a toolpath's parameters did not serialize: {e}"))?;
    // The material's box moves a toolpath only when it is turned over about the material's middle
    // (side 2), or when it is cut over the whole material. The part's own box grows with every
    // other toolpath, and the rest of side 1 stays up to date; how the box came about is no input.
    // A design from before reads the same.
    let mut job = setup.job;
    if let Some(j) = job.as_mut() {
        if j.fitted() && j.turn_for(toolpath.side).is_none() && toolpath.kind.boundary() != Some(Boundary::Material) {
            let new = JobSetup::default();
            (j.width, j.height, j.x, j.y) = (new.width, new.height, new.x, new.y);
        }
        j.fit_to_part = None;
    }
    let mut value = json!({
        // The payload's version: a change to what goes in is a new fingerprint for every
        // toolpath, which is what it should be.
        "v": 1,
        "setup": {
            "job": job,
            "machine": setup.machine.clone(),
            "material": setup.material_name.clone(),
        },
        "kind": kind,
        "sources": sources,
    });
    // The job's machine: its cutting data is looked up for it, so a change of machine feeds the
    // toolpath again, as a change of material does. By the machine's hidden id when the job picked
    // one from the library, so renaming the machine is no change; else by its name, folded. A job
    // with no machine adds nothing, so its toolpaths fingerprinted before machines were linked stay
    // up to date.
    let key = setup.machine_key();
    if let Some(id) = key.id {
        value["setup"]["machine_id"] = json!(id);
    } else if !key.name.trim().is_empty() {
        value["setup"]["machine_name"] = json!(key.name.trim().to_lowercase());
    }
    // A side-2 toolpath is computed turned over: its side is an input. Side 1 adds nothing, so a
    // toolpath fingerprinted before sides existed is still up to date.
    if toolpath.side == Side::Two {
        value["side"] = json!(2);
    }
    // Its copies are part of the cut. None adds nothing, so a toolpath fingerprinted before there
    // were copies is still up to date.
    if let Some(copies) = &toolpath.copies {
        value["copies"] = json!(copies);
    }
    // A place picked on a curve moves with it: the sketch it is on is an input too, when no source
    // brings it already. One that is gone reads as none, which the cut says.
    let mut places: Vec<Value> = Vec::new();
    for point in toolpath.kind.places() {
        if !seen.contains_key(&point.sketch) {
            places.push(sketch_input(state, point.sketch, &mut seen).unwrap_or(Value::Null));
        }
    }
    if !places.is_empty() {
        value["places"] = json!(places);
    }
    // A moulding's section is drawn in a sketch of its own, read beside the rails: an input too.
    // None picked (a template's moulding), or gone, needs attention: the section must be picked.
    if let Kind::Moulding(p) = &toolpath.kind {
        let id = p.section_sketch.ok_or_else(|| "the molding has no section: pick the sketch its cross-section is drawn in".to_string())?;
        if state.sketch(id).is_none() {
            return Err("the molding's section sketch is gone: pick the sketch its cross-section is drawn in again".into());
        }
        value["section"] = sketch_input(state, id, &mut seen)?;
    }
    let text = settled(&value, &FLAGS).to_string();
    let digest = Sha256::digest(text.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    // The hex we just wrote is a fingerprint by construction; parsing keeps the type's one rule.
    Fingerprint::parse(&hex).map_err(|e| e.0)
}

/// Where `toolpath` stands with its last computation, after the design changed.
///
/// A source that is not found makes the toolpath need attention first: a lost source must be picked
/// again, and calling that "stale" would queue a recomputation that cannot run. Otherwise the saved
/// fingerprint against the inputs as they are now: none, never computed; the same, up to date;
/// different, stale.
pub fn toolpath_state(doc: &Document, state: &ModelState, setup: &Setup, toolpath: &ToolpathDef) -> ToolpathState {
    // A finishing pocket cuts the shapes of the pocket it finishes, and needs that pocket ahead of it.
    let cut = doc.routing.as_ref().map(|r| r.cut_of(toolpath, setup));
    let cut = cut.as_ref().unwrap_or(toolpath);
    if let Kind::Pocket(PocketParams { after: Some(After::Refused(why)), .. }) = &cut.kind {
        return ToolpathState::NeedsAttention(why.clone());
    }
    for status in source_statuses(doc, state, cut) {
        if !matches!(status, SourceStatus::Found) {
            return ToolpathState::NeedsAttention(attention(&status));
        }
    }
    match fingerprint(state, &doc.canvases, setup, cut) {
        Err(why) => ToolpathState::NeedsAttention(why),
        Ok(now) => match &toolpath.inputs {
            None => ToolpathState::NeverComputed,
            Some(then) if then == &now => ToolpathState::UpToDate,
            Some(_) => ToolpathState::Stale,
        },
    }
}

/// What a source's status says, for [`ToolpathState::NeedsAttention`].
fn attention(status: &SourceStatus) -> String {
    match status {
        SourceStatus::Lost(why) | SourceStatus::Suppressed(why) | SourceStatus::Failed(why) | SourceStatus::Ambiguous { why, .. } => why.clone(),
        SourceStatus::Found => "a source is not found".into(),
    }
}

/// One source's part of the fingerprint: the pick itself and the geometry it names.
fn source_input(state: &ModelState, canvases: &[Canvas], source: &SourceRef, seen: &mut BTreeMap<u64, Value>) -> Result<Value, String> {
    match source {
        // A canvas through the picture as it shows: its bytes' digest, the orientation it is turned
        // by, and — only when the canvas shows its picture at other than the picture's own
        // proportions — those proportions, the shown height over the shown width. A canvas
        // stretched apart from its picture's shape is cut as it shows, so the proportions are part
        // of the cut; an unstretched canvas keeps the fingerprint it had before, however it is
        // moved, faded or resized (its ratio lands a hair either side of the rounding midpoint
        // depending on the width — 800 x 531 pixels is exactly 0.66375 — so a plain resize must not
        // read as a change).
        SourceRef::Canvas { canvas } => {
            let object_id = canvas_object_id(canvas)?;
            let c = canvases.iter().find(|c| c.id == object_id).ok_or_else(|| format!("canvas {canvas} is gone (it was deleted)"))?;
            let digest: String = Sha256::digest(c.data.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
            let mut input = json!({
                "type": "canvas",
                "canvas": canvas,
                "picture": digest,
                "orientation": c.orientation,
            });
            if let Some(stretch) = c.shown_stretch(state) {
                input["stretch"] = json!(stretch);
            }
            Ok(input)
        }
        SourceRef::Profiles { sketch, loops, sides } => {
            let mut input = json!({
                "type": "profiles",
                "sketch": sketch_input(state, *sketch, seen)?,
                "loops": loops,
            });
            // Only when there are any, so a toolpath without them keeps its fingerprint.
            if !sides.is_empty() {
                input["sides"] = json!(sides);
            }
            Ok(input)
        }
        SourceRef::Curves { sketch, curves } => Ok(json!({
            "type": "curves",
            "sketch": sketch_input(state, *sketch, seen)?,
            "curves": curves,
        })),
        SourceRef::Body { name, seen_pieces, picked_as } => {
            let body = state.body(name).ok_or_else(|| format!("body `{name}` is gone (it was renamed or deleted)"))?;
            let measure = solidcraft_kernel::measure_mass(&body.body).map_err(|e| format!("body `{name}` could not be measured: {e}"))?;
            // The body's shape face by face, not only its mass properties: an edit that moves
            // material symmetrically about the centre keeps volume, area, centroid and box, so the
            // four whole-body numbers alone would leave a symmetrically edited body up to date and
            // the toolpath would cut the old shape. Each face's area and centroid, sorted so the
            // face order does not matter, catches any face moving or changing size. A mesh body has
            // no B-rep faces (`face_centroid` gives `None` for it); its four whole-body numbers
            // still ride.
            let mut faces: Vec<[f64; 4]> = Vec::new();
            for i in 0..body.body.face_count() {
                if let Some((area, c)) = body.body.face_centroid(i).map_err(|e| format!("body `{name}`'s faces could not be measured: {e}"))? {
                    faces.push([area, c.x, c.y, c.z]);
                }
            }
            faces.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            Ok(json!({
                "type": "body",
                // The name it was picked by: a body renamed since is the same input.
                "name": picked_as.as_deref().unwrap_or(name),
                "seen_pieces": seen_pieces,
                "measure": {
                    "volume": measure.volume,
                    "area": measure.area,
                    "centroid": [measure.centroid.x, measure.centroid.y, measure.centroid.z],
                    "bbox": {
                        "min": [measure.bbox.min.x, measure.bbox.min.y, measure.bbox.min.z],
                        "max": [measure.bbox.max.x, measure.bbox.max.y, measure.bbox.max.z],
                    },
                },
                "faces": serde_json::to_value(&faces).map_err(|e| format!("body `{name}`'s faces did not serialize: {e}"))?,
            }))
        }
    }
}

/// The sketch's solved geometry, once per sketch per [`fingerprint`] call: its world plane, the
/// solved points, its curves, its 3D wires, and its profiles' curve membership and shape. The
/// constraints, patterns, links and offsets are out — they count only through what they move — and
/// so is the derived `region` geometry of each profile, which is made from the curves.
fn sketch_input(state: &ModelState, sketch: u64, seen: &mut BTreeMap<u64, Value>) -> Result<Value, String> {
    if let Some(v) = seen.get(&sketch) {
        return Ok(v.clone());
    }
    let ss = state.sketch(sketch).ok_or_else(|| format!("sketch {sketch} did not solve; see the design's errors"))?;
    let sk = &ss.sketch;
    let mut curves = Vec::with_capacity(sk.curves.len());
    for c in sk.curves.iter() {
        curves.push(serde_json::to_value(c).map_err(|e| format!("a sketch curve did not serialize: {e}"))?);
    }
    let value = json!({
        "plane": ss.plane,
        "points": sk.points.iter().map(|p| json!([p.pos.x, p.pos.y])).collect::<Vec<_>>(),
        "curves": curves,
        "wires": serde_json::to_value(&sk.wires).map_err(|e| format!("a sketch's 3D curves did not serialize: {e}"))?,
        "profiles": ss.profiles.iter().map(|p| json!({
            "outer": p.outer_curves.clone(),
            "holes": p.hole_curves.clone(),
            "area": p.area,
            "centroid": [p.centroid.x, p.centroid.y],
        })).collect::<Vec<_>>(),
        "profiles_3d": ss.profiles_3d.iter().map(|p| json!({
            "plane": p.plane,
            "outer": p.outer_curves.clone(),
            "holes": p.hole_curves.clone(),
            "area": p.area,
            "centroid": [p.centroid.x, p.centroid.y, p.centroid.z],
        })).collect::<Vec<_>>(),
    });
    seen.insert(sketch, value.clone());
    Ok(value)
}

/// A JSON value with its numbers rounded to 0.1 µm and the `drop`ped keys left out, at any depth:
/// Solver noise below a tenth of a micron and flags don't count.
fn settled(v: &Value, drop: &[&str]) -> Value {
    match v {
        Value::Number(n) => n.as_f64().map_or(Value::Null, |f| {
            let r = (f * 1e4).round() / 1e4;
            // -0 and 0 alike.
            json!(if r == 0.0 { 0.0 } else { r })
        }),
        Value::Array(a) => Value::Array(a.iter().map(|x| settled(x, drop)).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().filter(|(k, _)| !drop.contains(&k.as_str())).map(|(k, x)| (k.clone(), settled(x, drop))).collect())
        }
        other => other.clone(),
    }
}

#[cfg(test)]
#[path = "routing_fingerprint_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
