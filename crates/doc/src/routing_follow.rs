//! Where a toolpath's sources stand with the design after it changed (P3.2, decision D2): a
//! toolpath's [`SourceRef`]s are persistent references to what it cuts; after an edit, a profile
//! reorder or a body split, this works out what each reference names now. The outcomes mirror the
//! welds' ([`crate::weld_follow::WeldStatus`]): a source found and stable computes; any other
//! outcome is "needs attention", keeps the toolpath's last good result visible, and never silently
//! retargets — a lost pick is never followed onto another profile, a body or a curve.
//!
//! Resolution is strict on purpose. Sheet metal's lenient selection falls back to the best-matching
//! profile with a note (`crate::profile_refs::profile_selection_indices_lenient`); a fallback is a
//! retarget, and CAM cuts what was picked or nothing, so a curve set that no longer bounds exactly
//! one profile is lost or ambiguous, never resolved to its nearest match. Statuses are computed,
//! never saved (the weld precedent): a design saves references only.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_feature_routing::{SourceRef, ToolpathDef};
use solidcraft_sketch::{CurvePick, profile_by_curves};

use crate::canvas::canvas_object_id;
use crate::{Document, Feature, ModelState, SolvedSketch};

/// Where a source stands with the design after it changed.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceStatus {
    /// Found and stable: the toolpath computes from it.
    Found,
    /// The reference is gone — a curve deleted, a body renamed or deleted, a sketch feature
    /// deleted: why. The toolpath keeps its last good result until its source is picked again,
    /// and is never retargeted onto what the edit leaves behind.
    Lost(String),
    /// The reference names several things and cannot be told apart (a change made twins, or a
    /// split body with pieces not yet answered for): why, and how many. The candidates are
    /// offered, never taken by themselves — the welds' rule for a split face, one level down.
    Ambiguous { why: String, candidates: usize },
    /// The source is made by a feature the design leaves out now (suppressed, or rolled back):
    /// why. It comes back when the feature does.
    Suppressed(String),
    /// Resolution failed for another reason — the sketch's feature did not solve: why.
    Failed(String),
}

/// The profiles of `ss` that `loops` pick, each by the curves round it, by index and each once;
/// or the first pick that names none, or can't be told from its twins. Where lines cross, several
/// profiles can be bounded by the same curves (the three areas of two overlapping circles): their
/// picks are alike, so one alone names none of them, but as many picks as there are twins name
/// them all, and nothing is guessed.
pub fn profiles_of_loops<'a>(ss: &SolvedSketch, loops: &'a [Vec<String>]) -> Result<Vec<usize>, (&'a [String], CurvePick)> {
    let set = |curves: &[String]| curves.iter().cloned().collect::<BTreeSet<String>>();
    let mut out: Vec<usize> = Vec::new();
    for curves in loops {
        let found = match profile_by_curves(&ss.profiles, curves) {
            Ok(i) => vec![i],
            Err(CurvePick::Ambiguous(n)) => {
                let want = set(curves);
                let twins: Vec<usize> = ss.profiles.iter().enumerate().filter(|(_, p)| set(&p.outer_curves) == want).map(|(i, _)| i).collect();
                if twins.len() != n || loops.iter().filter(|l| set(l) == want).count() < n {
                    return Err((curves, CurvePick::Ambiguous(n)));
                }
                twins
            }
            Err(e) => return Err((curves, e)),
        };
        for i in found {
            if !out.contains(&i) {
                out.push(i);
            }
        }
    }
    Ok(out)
}

/// Each of `toolpath`'s sources, worked out in the order the design lists them. The toolpath
/// computes only when every status is [`SourceStatus::Found`]; one that is not makes the toolpath
/// "needs attention". A toolpath with no sources works out to no statuses: what an empty source
/// list means for computing is the regeneration command's (P4), not this.
pub fn source_statuses(doc: &Document, state: &ModelState, toolpath: &ToolpathDef) -> Vec<SourceStatus> {
    toolpath.sources.iter().map(|source| source_status(doc, state, source)).collect()
}

/// Where `source` stands with the design after it changed.
pub fn source_status(doc: &Document, state: &ModelState, source: &SourceRef) -> SourceStatus {
    match source {
        SourceRef::Profiles { sketch, loops } => {
            let ss = match solved(doc, state, *sketch) {
                Ok(ss) => ss,
                Err(status) => return status,
            };
            if loops.is_empty() {
                // Every closed profile of the sketch, as Carvepath's empty pick was: whatever
                // exists now. Whether any profile exists at all is the compute's concern (P4).
                return SourceStatus::Found;
            }
            match profiles_of_loops(ss, loops) {
                Ok(_) => SourceStatus::Found,
                Err((curves, CurvePick::Missing)) => SourceStatus::Lost(format!(
                    "no profile of sketch `{}` is bounded by exactly the curves {:?} (a curve was deleted, or another curve now cuts the region)",
                    ss.name, curves
                )),
                Err((curves, CurvePick::Ambiguous(n))) => SourceStatus::Ambiguous {
                    why: format!(
                        "{} profiles of sketch `{}` are bounded by exactly the curves {:?}; the candidates are offered, never taken by themselves",
                        n, ss.name, curves
                    ),
                    candidates: n,
                },
            }
        }
        SourceRef::Curves { sketch, curves } => {
            let ss = match solved(doc, state, *sketch) {
                Ok(ss) => ss,
                Err(status) => return status,
            };
            for id in curves {
                if !ss.sketch.curves.iter().any(|c| &c.id == id) {
                    return SourceStatus::Lost(format!("curve `{id}` of sketch `{}` is gone (it was deleted): pick it again", ss.name));
                }
            }
            SourceStatus::Found
        }
        SourceRef::Body { name, seen_pieces, .. } => {
            if state.body(name).is_none() {
                // Gone: a feature the design leaves out keeps the names it made, so the body may
                // come back when the feature does (the welds' rule for their parts).
                let out = left_out(&doc.features, doc.marker);
                for (f, why) in out.values() {
                    if f.body_names.iter().any(|b| b == name) {
                        return SourceStatus::Suppressed(format!("body `{name}` is made by a feature the design leaves out ({why})"));
                    }
                }
                return SourceStatus::Lost(format!("body `{name}` is gone (it was renamed or deleted): pick it again"));
            }
            // Found — but a cut may have split it. The first piece keeps the name and the piece
            // split off carries `split_from`; what the source named, the whole body, is no longer
            // what is there, so the pieces are offered and never taken by themselves, the welds'
            // rule for a split face one level down. Only a split-off piece answered for in
            // `seen_pieces` (P4's re-pick command, or the user adding the piece as a source of its
            // own) settles it, so a later split is caught too. An unsplit body has no piece to
            // answer for and is found.
            let pieces: Vec<&str> = state.bodies.iter().filter(|b| b.split_from.as_deref() == Some(name.as_str())).map(|b| b.name.as_str()).collect();
            let unanswered: Vec<&&str> = pieces.iter().filter(|p| !seen_pieces.iter().any(|s| s == *p)).collect();
            if !unanswered.is_empty() {
                let listed: Vec<String> = std::iter::once(name.as_str()).chain(pieces.iter().copied()).map(|p| format!("`{p}`")).collect();
                return SourceStatus::Ambiguous {
                    why: format!("body `{name}` was split into {} pieces: {}; pick which to cut", listed.len(), listed.join(", ")),
                    candidates: listed.len(),
                };
            }
            SourceStatus::Found
        }
        // A canvas is the design's own (its picture is kept with it): found while the design
        // holds it, lost for good once it is deleted, never retargeted onto another canvas.
        SourceRef::Canvas { canvas } => match canvas_object_id(canvas) {
            // The source carries the canvas's id: a number in an older design, the 26 characters
            // a random id writes as (#1017's stage 4 makes canvas ids random).
            Ok(object_id) if doc.canvases.iter().any(|c| c.id == object_id) => SourceStatus::Found,
            Ok(_) => SourceStatus::Lost(format!("canvas {canvas} is gone (it was deleted): pick it again")),
            Err(why) => SourceStatus::Lost(format!("{why}: pick it again")),
        },
    }
}

#[cfg(test)]
#[path = "routing_follow_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

/// The solved sketch a source names, or why there is none: a feature the design leaves out makes
/// its sketch [`SourceStatus::Suppressed`], a feature deleted makes it [`SourceStatus::Lost`], and
/// a feature that is there but did not solve [`SourceStatus::Failed`].
fn solved<'a>(doc: &'a Document, state: &'a ModelState, sketch: u64) -> Result<&'a SolvedSketch, SourceStatus> {
    if let Some(ss) = state.sketch(sketch) {
        return Ok(ss);
    }
    let out = left_out(&doc.features, doc.marker);
    if let Some((f, why)) = out.get(&sketch) {
        return Err(SourceStatus::Suppressed(format!("sketch `{}` is made by a feature the design leaves out ({why})", f.name)));
    }
    match doc.features.iter().find(|f| f.id == sketch) {
        Some(f) => Err(SourceStatus::Failed(format!("sketch `{}` did not solve; see the design's errors", f.name))),
        None => Err(SourceStatus::Lost(format!("sketch feature {sketch} is gone (it was deleted): pick it again"))),
    }
}

/// The features `features` leaves out of its model, by id: each with why (suppressed, or rolled
/// back by the timeline `marker`). The routing counterpart of the welds' (`weld_follow`'s is its
/// own, private, on picks); this keeps the routing outcomes independent of it.
fn left_out(features: &[Feature], marker: Option<usize>) -> BTreeMap<u64, (&Feature, &'static str)> {
    let rolled_back = |i: usize| marker.is_some_and(|m| i >= m);
    features
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let why = if f.suppressed {
                "suppressed"
            } else if rolled_back(i) {
                "rolled back"
            } else {
                return None;
            };
            Some((f.id, (f, why)))
        })
        .collect()
}
