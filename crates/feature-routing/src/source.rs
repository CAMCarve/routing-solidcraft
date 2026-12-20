//! What a toolpath cuts, by persistent reference (decision D2): the design saves references, not
//! geometry, and the toolpath follows the design by them — the way welds name their picks. A
//! reference is the identity data only — a sketch feature's id with the curve ids of the profiles
//! or curves picked, or a body's name; finding what a reference names now is the document's
//! (`doc`'s `routing_follow`), and a reference that can't be found is said, never quietly moved
//! onto something else.
//!
//! Profiles are picked by the curve ids bounding each one's outer loop, the way sheet metal's
//! `ProfileSel::Curves` does (`doc`'s `profile_refs`): content, not position, so a pick survives
//! reorders and parameter edits. Carvepath picked by profile index (its `ToolpathDef::profiles`,
//! `crates/engine/src/job.rs` at `78e6a0c`), which an edit that reorders the profiles breaks; the
//! curve-id set is the native form of the same pick.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{RoutingError, err};

/// The most profiles one source may pick. Bounded as sheet metal's profile selections are: a file
/// is hostile input, and a pick list is read straight from it.
pub const MAX_LOOPS: usize = 64;

/// The most curve ids one picked profile may name. The same bound sheet metal's curve picks carry
/// (`doc`'s `profile_refs`): past it a repeated or excessive id list is refused, not resolved.
pub const MAX_CURVES_PER_LOOP: usize = 512;

/// A canvas's id as a source holds it. Canvas ids are numbered in an older design; #1017's stage 4
/// makes them random, written as 26 characters the way any object id is (`doc`'s `ObjectId`).
/// Untagged, so the two spellings are exactly the two the field holds and will hold: a plain
/// number reads as [`CanvasId::Numbered`], as the field has always held it, and the characters
/// read as [`CanvasId::Text`]. `doc` reads either as an `ObjectId` when a source is resolved,
/// fingerprinted or computed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CanvasId {
    /// A numbered id, exactly as an older design saved it.
    Numbered(u64),
    /// A random id's 26 characters.
    Text(String),
}

impl fmt::Display for CanvasId {
    /// The id as a message shows it: a numbered id as its decimal number, a random one as its
    /// characters — the way `doc`'s `ObjectId` prints itself.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CanvasId::Numbered(number) => write!(f, "{number}"),
            CanvasId::Text(text) => f.write_str(text),
        }
    }
}

/// What one toolpath cuts, by persistent reference (D2). A toolpath holds a list of them; which
/// reference resolves to what now, and what happens when it does not, is `doc`'s
/// (`crate::routing_follow`'s `SourceStatus`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SourceRef {
    /// A sketch's closed profiles: the sketch feature's id, and for each picked profile the ids of
    /// the curves bounding its outer loop. An empty pick list is every closed profile of the
    /// sketch, as Carvepath's was. Content-based: it survives the sketch's reordering and edits,
    /// and a curve deleted from it is lost, never retargeted onto another profile.
    Profiles { sketch: u64, loops: Vec<Vec<String>> },
    /// Specific sketch curves by id — open lines for Fluting and Quick Engrave. Curve ids survive
    /// solves, parameter edits and splits; deleting the curve loses the id for good.
    Curves { sketch: u64, curves: Vec<String> },
    /// A body, by its name in the model (3D toolpaths cut the model, as Carvepath's did through
    /// its `sketch` field). A cut that splits the body makes the source ambiguous — the pieces are
    /// offered, never taken by themselves, the welds' rule for a split face — until `seen_pieces`
    /// answers for every piece (P4's re-pick command fills it, or the user adds a piece as a
    /// source of its own). A renamed body is lost until the source is picked again, the way a
    /// weld's part is.
    Body {
        name: String,
        /// The split pieces the user has already answered for, by their names: a piece not here
        /// keeps the source ambiguous, so a later split is caught too. Skipped when empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        seen_pieces: Vec<String>,
    },
    /// A canvas, by its id in the design: the picture an image toolpath cuts (an image relief,
    /// Photo V-carve), kept with the design (decision D2's image source, 2026-12-13). A deleted
    /// canvas is lost, never retargeted onto another.
    Canvas { canvas: CanvasId },
}

/// A place on a sketch's curve: where a cut starts or a tab stands. It is the curve's, not the
/// plane's, so it stays on its stretch when the sketch changes, and a curve that is deleted takes
/// it along: it is then said to be gone, never moved onto another.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    /// The sketch feature's id.
    pub sketch: u64,
    /// The curve's id in it.
    pub curve: String,
    /// How far along the curve, as a share of its length: 0 its start, 1 its end.
    pub at: f64,
}

/// The most places a toolpath may keep in one list.
pub const MAX_POINTS: usize = 2_000;

impl CurvePoint {
    /// A list of places within the bounds a loaded file must stay inside.
    pub fn check_all(points: &[CurvePoint]) -> Result<(), RoutingError> {
        if points.len() > MAX_POINTS {
            return err(format!("a toolpath keeps {} places; the most is {MAX_POINTS}", points.len()));
        }
        match points.iter().find(|p| !(0.0..=1.0).contains(&p.at)) {
            Some(p) => err(format!("a place on curve `{}` is at {}: it is a share of the curve's length, from 0 to 1", p.curve, p.at)),
            None => Ok(()),
        }
    }
}

impl SourceRef {
    /// Whether this reference is within the bounds a loaded file must stay inside: the pick lists
    /// are bounded as the design's other lists are, so a hostile file cannot make the resolver
    /// walk an unbounded list. Called from the design's load path (`doc`'s routing section).
    pub fn validate(&self) -> Result<(), RoutingError> {
        match self {
            SourceRef::Profiles { loops, .. } => {
                if loops.len() > MAX_LOOPS {
                    return err(format!("a source picks {} profiles; the most is {MAX_LOOPS}", loops.len()));
                }
                for curves in loops {
                    if curves.len() > MAX_CURVES_PER_LOOP {
                        return err(format!("a source's picked profile names {} curves; the most is {MAX_CURVES_PER_LOOP}", curves.len()));
                    }
                }
            }
            SourceRef::Curves { curves, .. } => {
                if curves.len() > MAX_CURVES_PER_LOOP {
                    return err(format!("a source picks {} curves; the most is {MAX_CURVES_PER_LOOP}", curves.len()));
                }
            }
            SourceRef::Body { seen_pieces, .. } => {
                if seen_pieces.len() > MAX_LOOPS {
                    return err(format!("a source answers for {} split pieces; the most is {MAX_LOOPS}", seen_pieces.len()));
                }
            }
            SourceRef::Canvas { .. } => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use serde_json::from_value;

    use super::*;

    #[test]
    fn a_source_round_trips_through_its_type_tag() {
        let sources = vec![
            SourceRef::Profiles { sketch: 7, loops: vec![vec!["c1".to_string(), "c2".into()], vec![]] },
            SourceRef::Curves { sketch: 7, curves: vec!["l1".into()] },
            SourceRef::Body { name: "Body1".into(), seen_pieces: vec![] },
            SourceRef::Canvas { canvas: CanvasId::Numbered(7) },
        ];
        let text = serde_json::to_string(&sources).unwrap();
        // The tag says the variant; the ids and names ride as they are, and a numbered canvas id
        // rides as the plain number the field has always held. An empty seen_pieces saves no
        // field, the way an empty sources list does.
        assert!(text.contains(r#""type":"profiles""#), "{text}");
        assert!(text.contains(r#""type":"curves""#), "{text}");
        assert!(text.contains(r#""type":"body""#), "{text}");
        assert!(text.contains(r#""canvas":7"#), "{text}");
        assert!(!text.contains("seen_pieces"), "{text}");
        assert_eq!(from_value::<Vec<SourceRef>>(serde_json::from_str(&text).unwrap()).unwrap(), sources);
    }

    /// A canvas's id reads and saves the way its two spellings are: a plain number, as an older
    /// design saved it, and a random id's 26 characters. A message shows each as itself. A shape
    /// neither spelling is — a negative or fractional number, a boolean, a missing field — is
    /// refused.
    #[test]
    fn a_canvas_id_reads_either_spelling_and_saves_it_unchanged() {
        let numbered: SourceRef = from_value(serde_json::json!({"type": "canvas", "canvas": 7})).unwrap();
        assert_eq!(numbered, SourceRef::Canvas { canvas: CanvasId::Numbered(7) });
        let chars = "4f7a2c9e01b3d5687901234567";
        let random: SourceRef = from_value(serde_json::json!({"type": "canvas", "canvas": chars})).unwrap();
        assert_eq!(random, SourceRef::Canvas { canvas: CanvasId::Text(chars.to_string()) });
        // Each saves as it read: the number a plain number, the characters a string.
        assert_eq!(serde_json::to_value(&numbered).unwrap(), serde_json::json!({"type": "canvas", "canvas": 7}));
        assert_eq!(serde_json::to_value(&random).unwrap(), serde_json::json!({"type": "canvas", "canvas": chars}));
        assert_eq!(CanvasId::Numbered(7).to_string(), "7");
        assert_eq!(CanvasId::Text(chars.to_string()).to_string(), chars);
        assert!(from_value::<SourceRef>(serde_json::json!({"type": "canvas", "canvas": -1})).is_err());
        assert!(from_value::<SourceRef>(serde_json::json!({"type": "canvas", "canvas": 1.5})).is_err());
        assert!(from_value::<SourceRef>(serde_json::json!({"type": "canvas", "canvas": true})).is_err());
        assert!(from_value::<SourceRef>(serde_json::json!({"type": "canvas"})).is_err());
    }

    #[test]
    fn an_unknown_source_type_is_refused() {
        let err = from_value::<SourceRef>(serde_json::json!({"type": "nonsense", "sketch": 1})).unwrap_err();
        assert!(!err.to_string().is_empty());
    }

    #[test]
    fn a_source_past_its_bounds_is_refused() {
        let ok = SourceRef::Profiles { sketch: 1, loops: vec![vec!["c1".into(); MAX_CURVES_PER_LOOP]; MAX_LOOPS] };
        ok.validate().unwrap();
        let too_many_loops = SourceRef::Profiles { sketch: 1, loops: vec![vec!["c1".into()]; MAX_LOOPS + 1] };
        assert!(too_many_loops.validate().unwrap_err().to_string().contains("profiles"));
        let too_many_curves = SourceRef::Profiles { sketch: 1, loops: vec![vec!["c1".into(); MAX_CURVES_PER_LOOP + 1]] };
        assert!(too_many_curves.validate().unwrap_err().to_string().contains("curves"));
        let too_many_curve_picks = SourceRef::Curves { sketch: 1, curves: vec!["l1".into(); MAX_CURVES_PER_LOOP + 1] };
        assert!(too_many_curve_picks.validate().unwrap_err().to_string().contains("curves"));
        SourceRef::Body { name: "Body1".into(), seen_pieces: vec![] }.validate().unwrap();
        let too_many_pieces = SourceRef::Body { name: "Body1".into(), seen_pieces: vec!["p".into(); MAX_LOOPS + 1] };
        assert!(too_many_pieces.validate().unwrap_err().to_string().contains("pieces"));
        let answered = SourceRef::Body { name: "Body1".into(), seen_pieces: vec!["Plate".into(), "Plate (2)".into()] };
        answered.validate().unwrap();
    }
}
