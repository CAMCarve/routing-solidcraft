//! What a toolpath cuts, by persistent reference: the design saves references, not geometry, and
//! the toolpath follows the design by them — the way welds name their picks. A reference is the
//! identity data only — a sketch feature's id with the curve ids of the profiles or curves picked,
//! or a body's name; finding what a reference names now is the document's (`doc`'s
//! `routing_follow`), and a reference that can't be found is said, never quietly moved onto
//! something else.
//!
//! Profiles are picked by the curve ids bounding each one's outer loop, the way sheet metal's
//! `ProfileSel::Curves` does (`doc`'s `profile_refs`): content, not position, so a pick survives
//! reorders and parameter edits.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{RoutingError, err};

/// The most profiles one source may pick. Bounded as sheet metal's profile selections are: a file
/// is hostile input, and a pick list is read straight from it.
pub const MAX_LOOPS: usize = 64;

/// The most curve ids one picked profile may name. The same bound sheet metal's curve picks carry
/// (`doc`'s `profile_refs`): past it a repeated or excessive id list is refused, not resolved.
pub const MAX_CURVES_PER_LOOP: usize = 512;

/// The most characters a body source's names may have: the most `body.rename` gives a body.
pub const MAX_BODY_NAME: usize = 128;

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

/// Which side of a sketch curve a region lies on: inside or outside a circle or an arc, left or right
/// of a line seen from its start to its end, or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickedSide {
    /// Inside the circle or the arc's circle.
    Inside,
    /// Outside it.
    Outside,
    /// Left of the line.
    Left,
    /// Right of it.
    Right,
    /// On both sides: the region's edge runs along the curve one way and back the other.
    Both,
}

/// A curve round a picked profile and the side of it the profile lies on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidedPick {
    /// The curve's id.
    pub curve: String,
    /// The side the profile lies on.
    pub side: PickedSide,
}

/// What one toolpath cuts, by persistent reference. A toolpath holds a list of them; which
/// reference resolves to what now, and what happens when it does not, is `doc`'s
/// (`crate::routing_follow`'s `SourceStatus`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SourceRef {
    /// A sketch's closed profiles: the sketch feature's id, and for each picked profile the ids of
    /// the curves bounding its outer loop. An empty pick list is every closed profile of the
    /// sketch. Content-based: it survives the sketch's reordering and edits, and a curve deleted
    /// from it is lost, never retargeted onto another profile.
    Profiles {
        sketch: u64,
        loops: Vec<Vec<String>>,
        /// For each of `loops`, in its order, the side of every curve the profile lies on, where the
        /// curves alone name several profiles (where lines cross: the three areas of two overlapping
        /// circles); empty for a loop whose curves name one. Skipped when no loop has any.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sides: Vec<Vec<SidedPick>>,
    },
    /// Specific sketch curves by id — open lines for Fluting and Quick Engrave. Curve ids survive
    /// solves, parameter edits and splits; deleting the curve loses the id for good.
    Curves { sketch: u64, curves: Vec<String> },
    /// A body, by its name in the model. A cut that splits the body makes the source ambiguous —
    /// the pieces are offered, never taken by themselves, the welds' rule for a split face — until
    /// `seen_pieces` answers for every piece (P4's re-pick command fills it, or the user adds a
    /// piece as a source of its own). A body renamed in the design is followed
    /// ([`SourceRef::rename_bodies`]): SolidCraft keeps a body by its name and renames what names
    /// it, so the source does the same. A body deleted is lost until the source is picked again.
    Body {
        name: String,
        /// The split pieces the user has already answered for, by their names: a piece not here
        /// keeps the source ambiguous, so a later split is caught too. Skipped when empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        seen_pieces: Vec<String>,
        /// The name the body was picked by, once it has been renamed: the toolpath's fingerprint
        /// reads this one, so a rename alone leaves the toolpath up to date. `None` (and skipped)
        /// while the body has the name it was picked by, as in every older design.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picked_as: Option<String>,
    },
    /// A canvas, by its id in the design: the picture an image toolpath cuts (an image relief,
    /// Photo V-carve), kept with the design. A deleted canvas is lost, never retargeted onto
    /// another.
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
    /// Follow the design's body renames, `old` to `new`, all at once (a chain or a swap is one
    /// step): a body source names its body's new name, and keeps the name it was picked by for its
    /// fingerprint; its answered split pieces follow too. A body given a renamed body's old name is
    /// not taken in its place. Whether anything changed.
    pub fn rename_bodies(&mut self, renames: &HashMap<&str, &str>) -> bool {
        let SourceRef::Body { name, seen_pieces, picked_as } = self else {
            return false;
        };
        let mut changed = false;
        if let Some(&new) = renames.get(name.as_str()) {
            let old = std::mem::replace(name, new.to_string());
            let first = picked_as.take().unwrap_or(old);
            // Renamed back to the name it was picked by: nothing to keep.
            *picked_as = (first != *name).then_some(first);
            changed = true;
        }
        for piece in seen_pieces.iter_mut() {
            if let Some(&new) = renames.get(piece.as_str()) {
                *piece = new.to_string();
                changed = true;
            }
        }
        changed
    }

    /// Whether this reference is within the bounds a loaded file must stay inside: the pick lists
    /// are bounded as the design's other lists are, so a hostile file cannot make the resolver
    /// walk an unbounded list. Called from the design's load path (`doc`'s routing section).
    pub fn validate(&self) -> Result<(), RoutingError> {
        match self {
            SourceRef::Profiles { loops, sides, .. } => {
                if loops.len() > MAX_LOOPS {
                    return err(format!("a source picks {} profiles; the most is {MAX_LOOPS}", loops.len()));
                }
                for curves in loops {
                    if curves.len() > MAX_CURVES_PER_LOOP {
                        return err(format!("a source's picked profile names {} curves; the most is {MAX_CURVES_PER_LOOP}", curves.len()));
                    }
                }
                if !sides.is_empty() && sides.len() != loops.len() {
                    return err(format!("a source gives sides for {} of its {} picked profiles: one list each, or none", sides.len(), loops.len()));
                }
                if let Some(sided) = sides.iter().find(|s| s.len() > MAX_CURVES_PER_LOOP) {
                    return err(format!("a source gives the sides of {} curves; the most is {MAX_CURVES_PER_LOOP}", sided.len()));
                }
            }
            SourceRef::Curves { curves, .. } => {
                if curves.len() > MAX_CURVES_PER_LOOP {
                    return err(format!("a source picks {} curves; the most is {MAX_CURVES_PER_LOOP}", curves.len()));
                }
            }
            SourceRef::Body { seen_pieces, picked_as, .. } => {
                if picked_as.as_ref().is_some_and(|n| n.chars().count() > MAX_BODY_NAME) {
                    return err(format!("a body source was picked by a name longer than {MAX_BODY_NAME} characters"));
                }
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
            SourceRef::Profiles { sketch: 7, loops: vec![vec!["c1".to_string(), "c2".into()], vec![]], sides: vec![] },
            SourceRef::Curves { sketch: 7, curves: vec!["l1".into()] },
            SourceRef::Body { name: "Body1".into(), seen_pieces: vec![], picked_as: None },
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
        let ok = SourceRef::Profiles { sketch: 1, loops: vec![vec!["c1".into(); MAX_CURVES_PER_LOOP]; MAX_LOOPS], sides: vec![] };
        ok.validate().unwrap();
        let too_many_loops = SourceRef::Profiles { sketch: 1, loops: vec![vec!["c1".into()]; MAX_LOOPS + 1], sides: vec![] };
        assert!(too_many_loops.validate().unwrap_err().to_string().contains("profiles"));
        let sided = |n: usize, curves: usize| SourceRef::Profiles {
            sketch: 1,
            loops: vec![vec!["c1".into()]; 2],
            sides: vec![vec![SidedPick { curve: "c1".into(), side: PickedSide::Left }; curves]; n],
        };
        assert!(sided(2, 1).validate().is_ok());
        assert!(sided(1, 1).validate().unwrap_err().to_string().contains("sides"));
        assert!(sided(2, MAX_CURVES_PER_LOOP + 1).validate().unwrap_err().to_string().contains("sides"));
        let too_many_curves = SourceRef::Profiles { sketch: 1, loops: vec![vec!["c1".into(); MAX_CURVES_PER_LOOP + 1]], sides: vec![] };
        assert!(too_many_curves.validate().unwrap_err().to_string().contains("curves"));
        let too_many_curve_picks = SourceRef::Curves { sketch: 1, curves: vec!["l1".into(); MAX_CURVES_PER_LOOP + 1] };
        assert!(too_many_curve_picks.validate().unwrap_err().to_string().contains("curves"));
        SourceRef::Body { name: "Body1".into(), seen_pieces: vec![], picked_as: None }.validate().unwrap();
        let too_many_pieces = SourceRef::Body { name: "Body1".into(), seen_pieces: vec!["p".into(); MAX_LOOPS + 1], picked_as: None };
        assert!(too_many_pieces.validate().unwrap_err().to_string().contains("pieces"));
        let answered = SourceRef::Body { name: "Body1".into(), seen_pieces: vec!["Plate".into(), "Plate (2)".into()], picked_as: None };
        answered.validate().unwrap();
    }

    /// A body source follows its body's rename and keeps the name it was picked by; renamed back,
    /// it keeps none; a swap is one step; answered pieces follow; other sources are left alone.
    #[test]
    fn a_body_source_follows_its_body_renamed() {
        let body = |name: &str, pieces: &[&str], picked_as: Option<&str>| SourceRef::Body {
            name: name.into(),
            seen_pieces: pieces.iter().map(|p| p.to_string()).collect(),
            picked_as: picked_as.map(Into::into),
        };
        let renames = |pairs: &[(&'static str, &'static str)]| pairs.iter().copied().collect::<HashMap<&str, &str>>();
        let mut s = body("Plate", &["Plate (2)"], None);
        assert!(s.rename_bodies(&renames(&[("Plate", "Base"), ("Plate (2)", "Offcut")])));
        assert_eq!(s, body("Base", &["Offcut"], Some("Plate")));
        // Renamed again: still the name it was picked by.
        assert!(s.rename_bodies(&renames(&[("Base", "Top")])));
        assert_eq!(s, body("Top", &["Offcut"], Some("Plate")));
        // Back to it: nothing to keep.
        assert!(s.rename_bodies(&renames(&[("Top", "Plate")])));
        assert_eq!(s, body("Plate", &["Offcut"], None));
        // A swap: each source takes its own body's new name, not the other's.
        let (mut a, mut b) = (body("A", &[], None), body("B", &[], None));
        let swap = renames(&[("A", "B"), ("B", "A")]);
        assert!(a.rename_bodies(&swap) && b.rename_bodies(&swap));
        assert_eq!((a, b), (body("B", &[], Some("A")), body("A", &[], Some("B"))));
        // Another body's rename, and the other kinds of source: no change.
        let mut other = body("Plate", &[], None);
        assert!(!other.rename_bodies(&renames(&[("Lid", "Top")])));
        let mut curves = SourceRef::Curves { sketch: 1, curves: vec!["Plate".into()] };
        assert!(!curves.rename_bodies(&renames(&[("Plate", "Base")])));
        // An older design's source, without the field, reads as picked by its own name.
        let old: SourceRef = from_value(serde_json::json!({"type": "body", "name": "Plate"})).unwrap();
        assert_eq!(old, body("Plate", &[], None));
        assert!(!serde_json::to_string(&old).unwrap().contains("picked_as"));
        // A hostile file's name is bounded.
        assert!(body("Plate", &[], Some(&"x".repeat(MAX_BODY_NAME + 1))).validate().is_err());
    }
}
