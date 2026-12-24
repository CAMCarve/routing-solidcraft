//! Toolpath sources following the design after it changed: what `source_status` resolves against an
//! evaluated model — a sketch edited, profiles reordered, bodies split and renamed, features
//! suppressed — and the guarantee D2 makes: a source that cannot be found is lost or ambiguous,
//! never retargeted onto what the edit leaves behind.

use cad_values::{Plane, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_feature_routing::{CanvasId, Kind, OnTop, PickedSide, ProfileParams, SourceRef, ToolpathDef, ToolpathId};
use solidcraft_sketch::{CurveKind, Sketch};

use super::{SourceStatus, profile_sources, profiles_of_loops, source_status, source_statuses};
use crate::{Document, FeatureKind, Model, PlaneRef};

/// A design with two circles on the origin plane, each its own closed profile: `c1` at the
/// origin with radius 10, `c2` at (40, 0) with radius 8. The sketch feature's id comes back with
/// it, for the sources to name.
fn two_circles() -> (Document, u64) {
    let mut doc = Document::new("Sources");
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(0.0, 0.0), 10.0, None, Some("c1")).unwrap();
    sk.add_circle(Vec2::new(40.0, 0.0), 8.0, None, Some("c2")).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("Sketch1")).unwrap();
    (doc, id)
}

/// The design read back and evaluated: the model at the end of its timeline, every feature
/// solved. A test that needs a feature to fail says so and evaluates the same way.
fn evaluated(doc: &Document) -> Model {
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().filter_map(|r| r.error.as_ref()).collect::<Vec<_>>());
    model
}

/// The sketch feature `sketch`'s mutable model, or a panic naming why it is not one.
fn sketch_of(doc: &mut Document, sketch: u64) -> &mut Sketch {
    let feature = doc.feature_mut(sketch).unwrap();
    let FeatureKind::Sketch { sketch, .. } = &mut feature.kind else {
        panic!("feature {sketch} is not a sketch");
    };
    sketch
}

/// The sketch's circle `id` grown to `r`, its id kept: a parameter edit at the document level.
fn edit_circle(doc: &mut Document, sketch: u64, id: &str, r: f64) {
    let sk = sketch_of(doc, sketch);
    let i = sk.curve_index(id).unwrap();
    let CurveKind::Circle { c, .. } = &sk.curves[i].kind else {
        panic!("{id} is not a circle");
    };
    let c = *c;
    sk.curves[i].kind = CurveKind::Circle { c, r };
}

/// The sketch's curve `id` deleted, its id gone for good.
fn delete_curve(doc: &mut Document, sketch: u64, id: &str) {
    let sk = sketch_of(doc, sketch);
    let i = sk.curve_index(id).unwrap();
    sk.remove_curves(&[i]);
}

/// A feature of `kind` added to the design under `name`.
fn add(doc: &mut Document, name: &str, kind: Value) {
    let kind: FeatureKind = serde_json::from_value(kind).unwrap();
    doc.add_feature(kind, Some(name)).unwrap();
}

/// A box feature whose bodies are named after the feature, the way the design's own builders do.
fn box_named(doc: &mut Document, name: &str, kind: Value) {
    add(doc, name, kind);
    if let Some(f) = doc.features.iter_mut().find(|f| f.name == name) {
        f.body_names = vec![name.to_string()];
    }
}

#[test]
fn a_profile_picked_by_curve_ids_is_found_after_the_sketch_is_edited() {
    let (mut doc, sketch) = two_circles();
    let picked = SourceRef::Profiles { sketch, loops: vec![vec!["c1".to_string()]], sides: vec![] };
    let model = evaluated(&doc);
    assert_eq!(source_status(&doc, &model.state(), &picked), SourceStatus::Found);
    // The edit: the circle grows, keeping its id. Curve ids survive solves and parameter edits,
    // so the pick follows the design.
    edit_circle(&mut doc, sketch, "c1", 14.0);
    let model = evaluated(&doc);
    assert_eq!(source_status(&doc, &model.state(), &picked), SourceStatus::Found);
    // The sketch it names is still the sketch it named: its profile is the circle's.
    let state = model.state();
    let ss = state.sketch(sketch).unwrap();
    assert!(
        ss.profiles.iter().any(|p| p.outer_curves == ["c1".to_string()]),
        "{:?}",
        ss.profiles.iter().map(|p| &p.outer_curves).collect::<Vec<_>>()
    );
}

#[test]
fn a_profile_whose_curve_was_deleted_is_lost_and_never_retargeted() {
    let (mut doc, sketch) = two_circles();
    let picked = SourceRef::Profiles { sketch, loops: vec![vec!["c1".to_string()]], sides: vec![] };
    // The edit: c1 is deleted. The edit leaves c2's profile behind.
    delete_curve(&mut doc, sketch, "c1");
    let model = evaluated(&doc);
    match source_status(&doc, &model.state(), &picked) {
        SourceStatus::Lost(why) => assert!(why.contains("c1"), "{why}"),
        other => panic!("a deleted curve's profile must be lost, never resolved onto another: {other:?}"),
    }
    // The profile the edit leaves behind is still found by its own pick: the lost pick did not
    // follow onto it.
    let left = SourceRef::Profiles { sketch, loops: vec![vec!["c2".to_string()]], sides: vec![] };
    assert_eq!(source_status(&doc, &model.state(), &left), SourceStatus::Found);
}

#[test]
fn a_profile_pick_survives_the_profiles_being_reordered() {
    let (mut doc, sketch) = two_circles();
    let model = evaluated(&doc);
    let state = model.state();
    let ss = state.sketch(sketch).unwrap();
    let order: Vec<Vec<String>> = ss.profiles.iter().map(|p| p.outer_curves.clone()).collect();
    // The pick names the second profile's curves, and resolves to it.
    let picked = SourceRef::Profiles { sketch, loops: vec![vec![order[1].first().unwrap().clone()]], sides: vec![] };
    let before = solidcraft_sketch::profile_by_curves(&ss.profiles, &order[1]).unwrap();
    assert_eq!(source_status(&doc, &model.state(), &picked), SourceStatus::Found);
    // The edit: the first profile's curve is deleted and a circle drawn in its place, so the
    // profile list comes back in the other order.
    delete_curve(&mut doc, sketch, &order[0][0]);
    let sk = sketch_of(&mut doc, sketch);
    sk.add_circle(Vec2::new(0.0, 0.0), 10.0, None, Some("c3")).unwrap();
    let model = evaluated(&doc);
    let state = model.state();
    let ss = state.sketch(sketch).unwrap();
    let after = solidcraft_sketch::profile_by_curves(&ss.profiles, &order[1]).unwrap();
    // The same profile, found from its curves and not its place: it is still the one bounded by
    // those curves, however far the list moved it.
    assert_ne!(before, after, "the edit was meant to reorder the profiles: {:?}", ss.profiles.iter().map(|p| &p.outer_curves).collect::<Vec<_>>());
    assert_eq!(ss.profiles[after].outer_curves, order[1]);
    assert_eq!(source_status(&doc, &model.state(), &picked), SourceStatus::Found);
}

#[test]
fn an_empty_pick_stands_for_every_closed_profile() {
    let (doc, sketch) = two_circles();
    let model = evaluated(&doc);
    // Whether any profile exists at all is the compute's concern (P4).
    let all = SourceRef::Profiles { sketch, loops: vec![], sides: vec![] };
    assert_eq!(source_status(&doc, &model.state(), &all), SourceStatus::Found);
    // And so with the sketch gone down to nothing: the pick names nothing lost.
    let mut doc = doc.clone();
    delete_curve(&mut doc, sketch, "c1");
    delete_curve(&mut doc, sketch, "c2");
    let model = evaluated(&doc);
    assert_eq!(source_status(&doc, &model.state(), &all), SourceStatus::Found);
}

#[test]
fn a_body_source_on_a_split_body_is_ambiguous_until_every_piece_is_answered() {
    let mut doc = Document::new("Split");
    // A plate 40 by 20 by 10, then a cut through everything taking its middle: the plate comes
    // apart in two pieces.
    box_named(
        &mut doc,
        "Plate",
        json!({"type": "box", "corner": ["0", "0", "0"], "length": "40", "width": "20", "height": "10", "operation": "new_body"}),
    );
    add(&mut doc, "Cut", json!({"type": "box", "corner": ["15", "-5", "-5"], "length": "10", "width": "30", "height": "20", "operation": "cut"}));
    let model = evaluated(&doc);
    let state = model.state();
    let bodies: Vec<(&str, Option<&str>)> = state.bodies.iter().map(|b| (b.name.as_str(), b.split_from.as_deref())).collect();
    // The first piece keeps the name; the piece split off carries the original's name as where
    // it came from, and a name of its own.
    assert!(state.body("Plate").is_some(), "{bodies:?}");
    let piece =
        state.bodies.iter().find(|b| b.split_from.as_deref() == Some("Plate")).unwrap_or_else(|| panic!("no split piece in {bodies:?}")).name.clone();
    // What the source named — the whole body — is no longer what is there: the source is
    // ambiguous, both pieces offered by name, never taken by themselves. The toolpath does not
    // silently narrow to the first piece.
    match source_status(&doc, &state, &SourceRef::Body { name: "Plate".into(), seen_pieces: vec![], picked_as: None }) {
        SourceStatus::Ambiguous { why, candidates } => {
            assert_eq!(candidates, 2, "{why}");
            assert!(why.contains("Plate"), "{why}");
            assert!(why.contains(&piece), "{why}");
            assert!(why.contains("pick which to cut"), "{why}");
        }
        other => panic!("a split body's source must be ambiguous, never taken: {other:?}"),
    }
    // One piece answered for is enough: the re-pick settled the split, and the source is found.
    let answered = SourceRef::Body { name: "Plate".into(), seen_pieces: vec![piece.clone()], picked_as: None };
    assert_eq!(source_status(&doc, &state, &answered), SourceStatus::Found);
    // An answer for a piece that is not there does not settle the split: the real piece is still
    // unanswered, so the source is still ambiguous.
    let extra = SourceRef::Body { name: "Plate".into(), seen_pieces: vec!["Plate (9)".into()], picked_as: None };
    match source_status(&doc, &state, &extra) {
        SourceStatus::Ambiguous { why, .. } => assert!(why.contains("pick which to cut"), "{why}"),
        other => panic!("an unrelated answer must not settle a split: {other:?}"),
    }
    // The piece's own source is found: it is a body by its own name, with no split of its own.
    assert_eq!(source_status(&doc, &state, &SourceRef::Body { name: piece, seen_pieces: vec![], picked_as: None }), SourceStatus::Found);
}

#[test]
fn a_renamed_body_makes_its_source_lost() {
    let mut doc = Document::new("Renamed");
    box_named(
        &mut doc,
        "Plate",
        json!({"type": "box", "corner": ["0", "0", "0"], "length": "40", "width": "20", "height": "10", "operation": "new_body"}),
    );
    let model = evaluated(&doc);
    let src = SourceRef::Body { name: "Plate".into(), seen_pieces: vec![], picked_as: None };
    assert_eq!(source_status(&doc, &model.state(), &src), SourceStatus::Found);
    // The feature's body name changed in place, not through a rename (which renames the design's
    // records, toolpath sources among them, `Document::rename_body_keys`): nothing tells the
    // source, so the old name is lost until it is picked again, never guessed; the new name is
    // found.
    doc.features.iter_mut().filter(|f| f.name == "Plate").for_each(|f| f.body_names = vec!["Panel".into()]);
    let model = evaluated(&doc);
    match source_status(&doc, &model.state(), &src) {
        SourceStatus::Lost(why) => assert!(why.contains("Plate"), "{why}"),
        other => panic!("a renamed body's old name must be lost: {other:?}"),
    }
    assert_eq!(
        source_status(&doc, &model.state(), &SourceRef::Body { name: "Panel".into(), seen_pieces: vec![], picked_as: None }),
        SourceStatus::Found
    );
}

#[test]
fn a_curve_pick_survives_an_edit_and_is_lost_when_the_curve_is_deleted() {
    let mut doc = Document::new("Curves");
    let mut sk = Sketch::new();
    // An open line, not part of any profile: what Fluting and Quick Engrave cut.
    sk.add_line(Vec2::new(-10.0, 5.0), Vec2::new(10.0, 5.0), None, None, Some("l1")).unwrap();
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("Sketch1")).unwrap();
    let picked = SourceRef::Curves { sketch, curves: vec!["l1".into()] };
    let model = evaluated(&doc);
    assert_eq!(source_status(&doc, &model.state(), &picked), SourceStatus::Found);
    // The edit: an endpoint moves, keeping the curve's id.
    {
        let sk = sketch_of(&mut doc, sketch);
        let i = sk.curve_index("l1").unwrap();
        let CurveKind::Line { a, b } = &sk.curves[i].kind else { panic!("l1 is not a line") };
        let end = if b == &0 { *a } else { *b };
        sk.points[end].pos = Vec2::new(12.0, 7.0);
    }
    let model = evaluated(&doc);
    assert_eq!(source_status(&doc, &model.state(), &picked), SourceStatus::Found);
    // Deleted: lost, naming the curve.
    delete_curve(&mut doc, sketch, "l1");
    let model = evaluated(&doc);
    match source_status(&doc, &model.state(), &picked) {
        SourceStatus::Lost(why) => assert!(why.contains("l1"), "{why}"),
        other => panic!("a deleted curve must be lost: {other:?}"),
    }
}

#[test]
fn a_source_made_by_a_suppressed_feature_is_suppressed() {
    let (mut doc, sketch) = two_circles();
    let picked = SourceRef::Profiles { sketch, loops: vec![vec!["c1".to_string()]], sides: vec![] };
    doc.feature_mut(sketch).unwrap().suppressed = true;
    let model = evaluated(&doc);
    match source_status(&doc, &model.state(), &picked) {
        SourceStatus::Suppressed(why) => assert!(why.contains("suppressed"), "{why}"),
        other => panic!("a suppressed sketch's source must be suppressed: {other:?}"),
    }
    // It comes back when the feature does.
    doc.feature_mut(sketch).unwrap().suppressed = false;
    let model = evaluated(&doc);
    assert_eq!(source_status(&doc, &model.state(), &picked), SourceStatus::Found);
}

#[test]
fn a_body_whose_maker_is_suppressed_is_suppressed() {
    let mut doc = Document::new("Suppressed");
    box_named(
        &mut doc,
        "Plate",
        json!({"type": "box", "corner": ["0", "0", "0"], "length": "40", "width": "20", "height": "10", "operation": "new_body"}),
    );
    let src = SourceRef::Body { name: "Plate".into(), seen_pieces: vec![], picked_as: None };
    let model = evaluated(&doc);
    assert_eq!(source_status(&doc, &model.state(), &src), SourceStatus::Found);
    let plate = doc.find_feature("Plate").unwrap().id;
    doc.feature_mut(plate).unwrap().suppressed = true;
    let model = evaluated(&doc);
    match source_status(&doc, &model.state(), &src) {
        SourceStatus::Suppressed(why) => assert!(why.contains("Plate"), "{why}"),
        other => panic!("a suppressed body's source must be suppressed: {other:?}"),
    }
}

#[test]
fn a_pick_whose_curves_bound_several_profiles_is_ambiguous_never_taken() {
    let mut doc = Document::new("Twins");
    let mut sk = Sketch::new();
    // A circle cut by a line across its middle: both halves answer to the same curve set, the
    // case the curve pick's ambiguity is for.
    sk.add_circle(Vec2::new(0.0, 0.0), 10.0, None, Some("c1")).unwrap();
    sk.add_line(Vec2::new(-10.0, 0.0), Vec2::new(10.0, 0.0), None, None, Some("l1")).unwrap();
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("Sketch1")).unwrap();
    let model = evaluated(&doc);
    let state = model.state();
    let ss = state.sketch(sketch).unwrap();
    // Both halves are profiles bounded by exactly the picked curves.
    let bounds: Vec<Vec<String>> = ss.profiles.iter().map(|p| p.outer_curves.clone()).collect();
    assert!(bounds.iter().filter(|b| b.len() == 2).count() >= 2, "the cut was meant to make twins: {bounds:?}");
    let picked = SourceRef::Profiles { sketch, loops: vec![vec!["c1".to_string(), "l1".into()]], sides: vec![] };
    match source_status(&doc, &model.state(), &picked) {
        SourceStatus::Ambiguous { candidates, why } => {
            assert_eq!(candidates, 2, "{why}");
            assert!(why.contains("c1"), "{why}");
        }
        other => panic!("a pick finding several profiles must be ambiguous, never taken: {other:?}"),
    }
}

/// The three areas of two overlapping circles are bounded by the same two curves: each picked alone
/// is saved with its sides and is found again, itself and no other, after a circle grows and when the
/// design is read back. Sides that fit none of them leave the pick ambiguous.
#[test]
fn one_of_several_profiles_round_the_same_curves_is_told_by_its_sides() {
    let mut doc = Document::new("Twins");
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(0.0, 0.0), 10.0, None, Some("c1")).unwrap();
    sk.add_circle(Vec2::new(12.0, 0.0), 10.0, None, Some("c2")).unwrap();
    sk.add_circle(Vec2::new(50.0, 0.0), 5.0, None, Some("c3")).unwrap();
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("Sketch1")).unwrap();
    let model = evaluated(&doc);
    let state = model.state();
    let ss = state.sketch(sketch).unwrap();
    assert_eq!(ss.profiles.len(), 4);
    let top = OnTop::of(&ss.plane).unwrap();
    let mut names = std::collections::BTreeSet::new();
    let mut picks = Vec::new();
    for (i, profile) in ss.profiles.iter().enumerate() {
        let [source] = &profile_sources(ss, &[i])[..] else { panic!("one source for one pick") };
        let SourceRef::Profiles { loops, sides, .. } = source else { panic!("{source:?}") };
        assert_eq!(profiles_of_loops(ss, loops, sides), Ok(vec![i]));
        // Only a pick its curves can't name has sides.
        assert_eq!(sides.is_empty(), profile.outer_curves == ["c3"], "{source:?}");
        names.insert(format!("{sides:?}"));
        picks.push((source.clone(), top.bounds(&profile.region.outer.segs)));
    }
    assert_eq!(names.len(), 4, "{names:?}");
    // All of them in one source name all of them.
    let [SourceRef::Profiles { loops, sides, .. }] = &profile_sources(ss, &[0, 1, 2, 3])[..] else { panic!("one source") };
    assert_eq!(profiles_of_loops(ss, loops, sides), Ok(vec![0, 1, 2, 3]));

    edit_circle(&mut doc, sketch, "c2", 11.0);
    let model = evaluated(&doc);
    let state = model.state();
    let ss = state.sketch(sketch).unwrap();
    for (source, was) in &picks {
        assert_eq!(source_status(&doc, &state, source), SourceStatus::Found);
        let SourceRef::Profiles { loops, sides, .. } = source else { panic!("{source:?}") };
        let [now] = profiles_of_loops(ss, loops, sides).unwrap()[..] else { panic!("one profile") };
        let now = top.bounds(&ss.profiles[now].region.outer.segs);
        // The second circle grew by 1 mm, so no side of an area moved further than that.
        for (a, b) in [(now.min.x, was.min.x), (now.max.x, was.max.x)] {
            assert!((a - b).abs() < 1.01, "{a} was {b}");
        }
    }

    let (SourceRef::Profiles { loops, sides, .. }, _) = &picks[0] else { panic!("profiles") };
    let mut none = sides.clone();
    none[0].iter_mut().for_each(|s| s.side = PickedSide::Left);
    let lost = SourceRef::Profiles { sketch, loops: loops.clone(), sides: none };
    assert!(matches!(source_status(&doc, &state, &lost), SourceStatus::Ambiguous { candidates: 3, .. }));
}

#[test]
fn a_source_on_a_deleted_sketch_is_lost() {
    let (mut doc, sketch) = two_circles();
    let picked = SourceRef::Profiles { sketch, loops: vec![vec!["c1".to_string()]], sides: vec![] };
    doc.delete_feature(sketch).unwrap();
    let model = evaluated(&doc);
    match source_status(&doc, &model.state(), &picked) {
        SourceStatus::Lost(why) => assert!(why.contains("gone"), "{why}"),
        other => panic!("a deleted sketch's source must be lost: {other:?}"),
    }
}

#[test]
fn a_sketch_that_does_not_solve_makes_its_source_failed() {
    use solidcraft_geom::prelude::*;

    let mut doc = Document::new("Failed");
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(0.0, 0.0), 10.0, None, Some("c1")).unwrap();
    // The sketch is placed on a face by a name no face in the design answers to: its plane
    // cannot be resolved, the sketch's feature fails, and there is no solved sketch to resolve
    // against — the way a face's root going away asks for the face to be picked again.
    let plane = PlaneRef::Face {
        plane: Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap(),
        at: Vec3::new(0.0, 0.0, 0.0),
        name: Some("F99:side:l99".into()),
        anchor: None,
        centred: false,
    };
    let sketch = doc.add_feature(FeatureKind::Sketch { plane, sketch: sk }, Some("Sketch1")).unwrap();
    let picked = SourceRef::Profiles { sketch, loops: vec![vec!["c1".to_string()]], sides: vec![] };
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().any(|r| r.error.is_some()), "the sketch was meant to fail");
    assert!(model.state().sketch(sketch).is_none(), "a failed sketch has no solved sketch");
    match source_status(&doc, &model.state(), &picked) {
        SourceStatus::Failed(why) => assert!(why.contains("Sketch1"), "{why}"),
        other => panic!("a sketch that does not solve must be failed: {other:?}"),
    }
}

#[test]
fn a_toolpath_works_out_its_sources_in_order() {
    let (doc, sketch) = two_circles();
    let toolpath = ToolpathDef {
        copies: None,
        enabled: true,
        side: Default::default(),
        id: ToolpathId(1),
        name: "Profile 1".into(),
        sources: vec![
            SourceRef::Profiles { sketch, loops: vec![vec!["c1".to_string()]], sides: vec![] },
            SourceRef::Body { name: "Body1".into(), seen_pieces: vec![], picked_as: None },
        ],
        inputs: None,
        kind: Kind::Profile(ProfileParams::default()),
    };
    let model = evaluated(&doc);
    let statuses = source_statuses(&doc, &model.state(), &toolpath);
    // One status per source, in the order the design lists them: the profile found, the body
    // this design does not make lost.
    assert_eq!(statuses.len(), 2);
    assert_eq!(statuses[0], SourceStatus::Found);
    match &statuses[1] {
        SourceStatus::Lost(why) => assert!(why.contains("Body1"), "{why}"),
        other => panic!("{other:?}"),
    }
    // A toolpath with no sources works out to no statuses.
    let bare = ToolpathDef {
        copies: None,
        enabled: true,
        side: Default::default(),
        id: ToolpathId(2),
        name: "Bare".into(),
        sources: vec![],
        inputs: None,
        kind: Kind::Profile(ProfileParams::default()),
    };
    assert!(source_statuses(&doc, &model.state(), &bare).is_empty());
}

/// A canvas source is found while the design holds the canvas and lost once it is deleted,
/// never moved onto the canvas left behind.
#[test]
fn a_canvas_source_is_lost_when_its_canvas_is_deleted() {
    let (mut doc, _) = two_circles();
    let canvas = |id: u64| crate::canvas::Canvas {
        id: crate::ids::ObjectId::numbered(id),
        name: format!("Picture{id}"),
        format: "png".into(),
        data: b"bytes".into(),
        pixels: [2, 1],
        orientation: 1,
        plane: PlaneRef::Origin { name: "XY".into() },
        center: Vec2::new(0.0, 0.0),
        width: 10.0,
        height: None,
        angle: 0.0,
        opacity: 1.0,
        flip: false,
        visible: true,
        locked: false,
        component: 0,
        anchor: None,
    };
    doc.canvases.push(canvas(5));
    doc.canvases.push(canvas(6));
    let model = evaluated(&doc);
    let source = SourceRef::Canvas { canvas: CanvasId::Numbered(5) };
    assert_eq!(source_status(&doc, &model.state(), &source), SourceStatus::Found);
    doc.canvases.retain(|c| c.id != crate::ids::ObjectId::numbered(5));
    let SourceStatus::Lost(why) = source_status(&doc, &model.state(), &source) else {
        panic!("a deleted canvas is lost");
    };
    assert!(why.contains("canvas 5"), "{why}");
}

/// A canvas with a random id (#1017's stage 4 makes canvas ids random) is found by a source
/// holding its 26 characters, and lost the way a numbered canvas is once it is deleted. A source
/// whose characters are not an id this design writes says what is wrong with them.
#[test]
fn a_canvas_source_finds_a_canvas_by_its_random_id() {
    let (mut doc, _) = two_circles();
    let id = crate::ids::ObjectId::from_random_bits(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
    let chars = id.encode();
    doc.canvases.push(crate::canvas::Canvas {
        id,
        name: "Random Picture".into(),
        format: "png".into(),
        data: b"bytes".into(),
        pixels: [2, 1],
        orientation: 1,
        plane: PlaneRef::Origin { name: "XY".into() },
        center: Vec2::new(0.0, 0.0),
        width: 10.0,
        height: None,
        angle: 0.0,
        opacity: 1.0,
        flip: false,
        visible: true,
        locked: false,
        component: 0,
        anchor: None,
    });
    // Evaluated as it stands, not read back: a canvas's own id still loads as a number only
    // until #1017's stage 4 gives canvases random ids, and the resolver works on the design as
    // the session holds it.
    let mut model = Model::new();
    model.evaluate(&doc);
    let source = SourceRef::Canvas { canvas: CanvasId::Text(chars.clone()) };
    assert_eq!(source_status(&doc, &model.state(), &source), SourceStatus::Found);
    doc.canvases.clear();
    let SourceStatus::Lost(why) = source_status(&doc, &model.state(), &source) else {
        panic!("a deleted canvas is lost");
    };
    assert!(why.contains(&chars), "{why}");
    let not_an_id = SourceRef::Canvas { canvas: CanvasId::Text("not an id".into()) };
    let SourceStatus::Lost(why) = source_status(&doc, &model.state(), &not_an_id) else {
        panic!("characters that are not an id are lost");
    };
    assert!(why.contains("not an id"), "{why}");
}
