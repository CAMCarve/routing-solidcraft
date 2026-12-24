//! Fingerprints of a toolpath's inputs: what counts as a change and what doesn't. The rules: solver
//! noise below 0.1 µm and the solver's flags don't count, a moved curve, a changed setup, a gone
//! source do — and the toolpath's own parameters and tool are in the fingerprint too.

use cad_values::Vec2;
use serde_json::json;
use solidcraft_feature_routing::{
    CanvasId, Fingerprint, JobSetup, Kind, MachineSetup, ProfileParams, RoughParams, Setup, SourceRef, Tool, ToolpathDef, ToolpathId,
};
use solidcraft_sketch::{CurveKind, Sketch};

use super::{ToolpathState, fingerprint, toolpath_state};
use crate::expr::Expr;
use crate::routing_follow::{SourceStatus, source_status};
use crate::{Document, FeatureKind, Model, ModelState, PlaneRef};

/// A design with two sketches on the origin plane, each with its own circles: the first holds
/// `c1` at the origin with radius 10 and `c2` at (40, 0) with radius 8 (the routing_follow tests'
/// sketch); the second holds `x1` at (200, 0) with radius 5, an edit elsewhere for the tests.
fn two_sketches() -> (Document, u64) {
    let mut doc = Document::new("Stamped");
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(0.0, 0.0), 10.0, None, Some("c1")).unwrap();
    sk.add_circle(Vec2::new(40.0, 0.0), 8.0, None, Some("c2")).unwrap();
    let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("Sketch1")).unwrap();
    let mut sk = Sketch::new();
    sk.add_circle(Vec2::new(200.0, 0.0), 5.0, None, Some("x1")).unwrap();
    doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("Sketch2")).unwrap();
    (doc, id)
}

/// The design read back and evaluated: the model at the end of its timeline, every feature solved.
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

/// A plate 40 by 20 by 10 named `Plate`, the routing_follow tests' box, with its feature id back.
fn plate(doc: &mut Document) -> u64 {
    let kind: FeatureKind = serde_json::from_value(
        json!({"type": "box", "corner": ["0", "0", "0"], "length": "40", "width": "20", "height": "10", "operation": "new_body"}),
    )
    .unwrap();
    let id = doc.add_feature(kind, Some("Plate")).unwrap();
    if let Some(f) = doc.features.iter_mut().find(|f| f.name == "Plate") {
        f.body_names = vec!["Plate".to_string()];
    }
    id
}

/// A profile toolpath cutting `c1` of `sketch`, at a depth and with a bit of its own, so a
/// parameter or tool edit has something to change.
fn profile_toolpath(sketch: u64) -> ToolpathDef {
    ToolpathDef {
        copies: None,
        enabled: true,
        side: Default::default(),
        id: ToolpathId(1),
        name: "Profile 1".into(),
        sources: vec![SourceRef::Profiles { sketch, loops: vec![vec!["c1".to_string()]], sides: vec![] }],
        inputs: None,
        kind: Kind::Profile(ProfileParams { depth: 6.0, tool: Tool { diameter: 6.0, ..Default::default() }, ..Default::default() }),
    }
}

/// A 3D roughing toolpath cutting the body `Plate`.
fn rough_toolpath() -> ToolpathDef {
    ToolpathDef {
        copies: None,
        enabled: true,
        side: Default::default(),
        id: ToolpathId(2),
        name: "Roughing".into(),
        sources: vec![SourceRef::Body { name: "Plate".into(), seen_pieces: vec![], picked_as: None }],
        inputs: None,
        kind: Kind::Roughing3d(RoughParams::default()),
    }
}

/// The setups the tests compute under: an 18 mm job, no machine half saved yet.
fn setup() -> Setup {
    Setup { job: Some(JobSetup { thickness: 18.0, ..Default::default() }), ..Default::default() }
}

/// The toolpath's fingerprint as it stands now — what is saved when a computation finishes.
fn computed(state: &ModelState, setup: &Setup, def: &ToolpathDef) -> Fingerprint {
    fingerprint(state, &[], setup, def).unwrap_or_else(|why| panic!("the fingerprint should compute: {why}"))
}

/// The toolpath with its fingerprint saved, as a computed toolpath is.
fn with_inputs(state: &ModelState, setup: &Setup, def: &ToolpathDef) -> ToolpathDef {
    let mut def = def.clone();
    def.inputs = Some(computed(state, setup, &def));
    def
}

/// A 100 × 40 × 10 plate named `Plate`, with a 5 × 5 × 5 pocket cut from the top at each x in
/// `pocket_xs` (the pockets span y 17.5–22.5, centred, and z 5 to the top face); the plate's
/// feature id and the pockets', in order.
fn pocketed_plate(doc: &mut Document, pocket_xs: &[f64]) -> (u64, Vec<u64>) {
    let kind: FeatureKind = serde_json::from_value(
        json!({"type": "box", "corner": ["0", "0", "0"], "length": "100", "width": "40", "height": "10", "operation": "new_body"}),
    )
    .unwrap();
    let plate = doc.add_feature(kind, Some("Plate")).unwrap();
    if let Some(f) = doc.features.iter_mut().find(|f| f.name == "Plate") {
        f.body_names = vec!["Plate".to_string()];
    }
    let mut pockets = Vec::with_capacity(pocket_xs.len());
    for (n, x) in pocket_xs.iter().enumerate() {
        let kind: FeatureKind = serde_json::from_value(json!({
            "type": "box",
            "corner": [format!("{x}"), "17.5", "5"],
            "length": "5",
            "width": "5",
            "height": "5",
            "operation": "cut",
        }))
        .unwrap();
        pockets.push(doc.add_feature(kind, Some(&format!("Pocket{}", n + 1))).unwrap());
    }
    (plate, pockets)
}

/// The box feature `id`'s corner x expression set to `x`, its y and z kept.
fn move_box_x(doc: &mut Document, id: u64, x: f64) {
    let feature = doc.feature_mut(id).unwrap();
    let FeatureKind::Box { corner, .. } = &mut feature.kind else {
        panic!("feature {id} is not a box");
    };
    corner[0] = Expr::new(format!("{x}"));
}

/// The body `name`'s whole-body numbers — volume, area, centroid and box — rounded to the
/// fingerprint's quantum (0.1 µm), the way its `settled` rounds them: two states equal here are
/// states the four whole-body numbers alone cannot tell apart.
fn whole_body(state: &ModelState, name: &str) -> Vec<f64> {
    let body = state.body(name).unwrap();
    let m = solidcraft_kernel::measure_mass(&body.body).unwrap();
    let q = |v: f64| {
        let r = (v * 1e4).round() / 1e4;
        if r == 0.0 { 0.0 } else { r }
    };
    vec![
        q(m.volume),
        q(m.area),
        q(m.centroid.x),
        q(m.centroid.y),
        q(m.centroid.z),
        q(m.bbox.min.x),
        q(m.bbox.min.y),
        q(m.bbox.min.z),
        q(m.bbox.max.x),
        q(m.bbox.max.y),
        q(m.bbox.max.z),
    ]
}

#[test]
fn an_unrelated_edit_leaves_the_toolpath_up_to_date() {
    let (mut doc, sketch) = two_sketches();
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &profile_toolpath(sketch));
    let state = model.state();
    assert_eq!(toolpath_state(&doc, &state, &setup(), &def), ToolpathState::UpToDate);
    // The same inputs always give the same digest, across calls.
    assert_eq!(computed(&state, &setup(), &def), computed(&state, &setup(), &def));
    // The edits: the other sketch's curve grown, and an unrelated body made. Neither is what the
    // toolpath cuts, and neither is in the sketch its source names.
    let other = doc.features.iter().find(|f| f.name == "Sketch2").map(|f| f.id).unwrap();
    let sk = sketch_of(&mut doc, other);
    let i = sk.curve_index("x1").unwrap();
    if let CurveKind::Circle { c, .. } = &sk.curves[i].kind {
        let c = *c;
        sk.curves[i].kind = CurveKind::Circle { c, r: 6.0 };
    }
    plate(&mut doc);
    let model = evaluated(&doc);
    let state = model.state();
    assert_eq!(toolpath_state(&doc, &state, &setup(), &def), ToolpathState::UpToDate, "an edit elsewhere in the design must not stale the toolpath");
}

#[test]
fn moving_a_picked_curve_makes_it_stale() {
    let (mut doc, sketch) = two_sketches();
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &profile_toolpath(sketch));
    // A 1 mm move: the circle grows, its id kept.
    edit_circle(&mut doc, sketch, "c1", 11.0);
    let model = evaluated(&doc);
    let state = model.state();
    assert_eq!(toolpath_state(&doc, &state, &setup(), &def), ToolpathState::Stale);
    assert_ne!(computed(&state, &setup(), &def), def.inputs.clone().unwrap(), "what changed is what the fingerprint is taken of");
    // The source is still found: the edit moved geometry, it did not lose the pick.
    assert_eq!(source_status(&doc, &state, &def.sources[0]), SourceStatus::Found);
}

#[test]
fn solver_noise_and_flags_do_not_count() {
    let (mut doc, sketch) = two_sketches();
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &profile_toolpath(sketch));
    // The noise rule: a move far below a micron is solver noise, not a change.
    edit_circle(&mut doc, sketch, "c1", 10.0 + 1e-9);
    let model = evaluated(&doc);
    let state = model.state();
    assert_eq!(toolpath_state(&doc, &state, &setup(), &def), ToolpathState::UpToDate, "a 1e-9 mm move is below the quantum");
    // And the solver's flags: marking every point fixed changes no geometry, and the flags are
    // dropped from the fingerprint at any depth.
    let sk = sketch_of(&mut doc, sketch);
    for p in sk.points.iter_mut() {
        p.fixed = true;
    }
    let model = evaluated(&doc);
    let state = model.state();
    assert_eq!(toolpath_state(&doc, &state, &setup(), &def), ToolpathState::UpToDate, "a flag is not geometry");
}

#[test]
fn a_setup_change_makes_it_stale() {
    let (doc, sketch) = two_sketches();
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &profile_toolpath(sketch));
    // The setup rule: the material gets thinner.
    let mut thinner = setup();
    thinner.job.as_mut().unwrap().thickness = 12.0;
    assert_eq!(toolpath_state(&doc, &model.state(), &thinner, &def), ToolpathState::Stale);
    // The machine's safe height, and the material the job is cut in (which picks the tools'
    // cutting data) are setups too.
    let mut higher = setup();
    higher.machine = Some(MachineSetup { safe_z: 5.0, ..Default::default() });
    assert_eq!(toolpath_state(&doc, &model.state(), &higher, &def), ToolpathState::Stale);
    let mut mdf = setup();
    mdf.material_name = Some("MDF".into());
    assert_eq!(toolpath_state(&doc, &model.state(), &mdf, &def), ToolpathState::Stale);
    // The same setups as when it was computed: up to date.
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &def), ToolpathState::UpToDate);
}

#[test]
fn a_parameter_or_tool_change_makes_it_stale() {
    let (doc, sketch) = two_sketches();
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &profile_toolpath(sketch));
    // The toolpath's own parameters and bit are inputs of its computation, and the native compute
    // is a background job, so an edit must stale it.
    let mut deeper = def.clone();
    match &mut deeper.kind {
        Kind::Profile(p) => p.depth = 7.0,
        _ => panic!("not a profile"),
    }
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &deeper), ToolpathState::Stale);
    let mut smaller = def.clone();
    match &mut smaller.kind {
        Kind::Profile(p) => p.tool.diameter = 3.0,
        _ => panic!("not a profile"),
    }
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &smaller), ToolpathState::Stale);
}

#[test]
fn copies_are_an_input_and_none_changes_nothing() {
    let (doc, sketch) = two_sketches();
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &profile_toolpath(sketch));
    // A design from before copies has no `copies` key, and one without any saves none.
    let saved = serde_json::to_value(&def).unwrap();
    assert!(saved.get("copies").is_none(), "{saved}");
    let mut copied = def.clone();
    copied.copies = Some(solidcraft_feature_routing::Copies { columns: 2, rows: 1, spacing_x: 60.0, spacing_y: 0.0 });
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &copied), ToolpathState::Stale);
    let back: ToolpathDef = serde_json::from_value(serde_json::to_value(&copied).unwrap()).unwrap();
    assert_eq!(back, copied);
}

#[test]
fn a_rename_does_not_stale() {
    let (doc, sketch) = two_sketches();
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &profile_toolpath(sketch));
    // Native's stable id makes the rename inert: the fingerprint is taken of the inputs, and the
    // name is not one.
    let mut renamed = def.clone();
    renamed.name = "Profile one".into();
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &renamed), ToolpathState::UpToDate);
}

#[test]
fn a_gone_source_needs_attention_not_merely_stale() {
    let (mut doc, sketch) = two_sketches();
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &profile_toolpath(sketch));
    // The gone-source rule: the curve is deleted, the sketch still solves onto c2's profile — but
    // the pick is lost, and a lost source must be picked again, not queued for a recomputation that
    // cannot run.
    delete_curve(&mut doc, sketch, "c1");
    let model = evaluated(&doc);
    match toolpath_state(&doc, &model.state(), &setup(), &def) {
        ToolpathState::NeedsAttention(why) => assert!(why.contains("c1"), "{why}"),
        other => panic!("a deleted curve's toolpath must need attention, not {other:?}"),
    }
}

#[test]
fn resizing_a_body_makes_it_stale() {
    let mut doc = Document::new("Bodied");
    let plate_id = plate(&mut doc);
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &rough_toolpath());
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &def), ToolpathState::UpToDate);
    // The edit: the plate grows a millimetre, in place, its name kept.
    let feature = doc.feature_mut(plate_id).unwrap();
    let FeatureKind::Box { length, .. } = &mut feature.kind else {
        panic!("Plate is not a box");
    };
    *length = "41".into();
    let model = evaluated(&doc);
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &def), ToolpathState::Stale);
    // The body's gone: needs attention, the way a gone sketch is.
    doc.features.retain(|f| f.id != plate_id);
    let model = evaluated(&doc);
    match toolpath_state(&doc, &model.state(), &setup(), &def) {
        ToolpathState::NeedsAttention(why) => assert!(why.contains("Plate"), "{why}"),
        other => panic!("a gone body's toolpath must need attention, not {other:?}"),
    }
}

#[test]
fn a_split_answer_and_the_seen_pieces_ride_the_fingerprint() {
    let mut doc = Document::new("Bodied");
    plate(&mut doc);
    let model = evaluated(&doc);
    let state = model.state();
    let def = rough_toolpath();
    let plain = computed(&state, &setup(), &def);
    // Answering a split piece changes what the toolpath cuts, so it is in the fingerprint: the
    // same design, the same body, a different answer, a different fingerprint.
    let mut answered = def.clone();
    answered.sources = vec![SourceRef::Body { name: "Plate".into(), seen_pieces: vec!["Plate (2)".into()], picked_as: None }];
    assert_ne!(computed(&state, &setup(), &answered), plain);
    // The fingerprint is a value like any other: the same answer gives the same digest.
    assert_eq!(computed(&state, &setup(), &answered), computed(&state, &setup(), &answered));
}

#[test]
fn a_toolpath_without_sources_still_fingerprints_its_parameters() {
    let (doc, _sketch) = two_sketches();
    let model = evaluated(&doc);
    // A toolpath with no sources (a design with none saves none): its fingerprint is its
    // parameters, tool and the setups — and an edit to any of them stales it.
    let def = ToolpathDef {
        copies: None,
        enabled: true,
        side: Default::default(),
        id: ToolpathId(3),
        name: "Drill".into(),
        sources: vec![],
        inputs: None,
        kind: Kind::Profile(ProfileParams::default()),
    };
    let def = with_inputs(&model.state(), &setup(), &def);
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &def), ToolpathState::UpToDate);
    let mut deeper = def.clone();
    match &mut deeper.kind {
        Kind::Profile(p) => p.depth = 5.0,
        _ => panic!("not a profile"),
    }
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &deeper), ToolpathState::Stale);
}

#[test]
fn a_never_computed_toolpath_is_never_computed() {
    let (doc, sketch) = two_sketches();
    let model = evaluated(&doc);
    // No fingerprint saved: the toolpath has never been computed, which is not "stale" and not "up
    // to date" (nothing to show).
    let def = profile_toolpath(sketch);
    assert_eq!(def.inputs, None);
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &def), ToolpathState::NeverComputed);
}

#[test]
fn the_fingerprint_payload_is_the_inputs_and_their_geometry() {
    // The digest is over a canonical value; what matters here is that it is stable and that two
    // designs differing in any input differ. The exact payload is not asserted (it would break on
    // every rule change); its two halves are: the value's shape is exercised by the tests above,
    // and the digest's length and shape are the fingerprint type's rule, tested in the crate.
    let (doc, sketch) = two_sketches();
    let model = evaluated(&doc);
    let def = profile_toolpath(sketch);
    let fp = computed(&model.state(), &setup(), &def);
    assert_eq!(fp.as_str().len(), 64);
    assert!(fp.as_str().chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    // The toolpath as a computed one is: its fingerprint saved, and up to date.
    let def = with_inputs(&model.state(), &setup(), &def);
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &def), ToolpathState::UpToDate);
    // A design with a curve moved elsewhere gives a different digest...
    let mut doc2 = doc.clone();
    edit_circle(&mut doc2, sketch, "c2", 9.0);
    let model2 = evaluated(&doc2);
    assert_ne!(computed(&model2.state(), &setup(), &def), fp, "the same sketch's geometry is in every pick's fingerprint");
    // ...and an edit inside the picked sketch stales the toolpath even when the curve moved is not
    // the one picked: the whole solved sketch is what the fingerprint is taken of, and the pick
    // itself is never retargeted — it is found, and the toolpath is stale.
    assert_eq!(toolpath_state(&doc2, &model2.state(), &setup(), &def), ToolpathState::Stale);
    // ...and so does the toolpath's own depth changed.
    let mut def2 = def.clone();
    match &mut def2.kind {
        Kind::Profile(p) => p.depth = 7.0,
        _ => panic!("not a profile"),
    }
    assert_ne!(computed(&model.state(), &setup(), &def2), fp);
}

#[test]
fn a_symmetric_body_edit_makes_it_stale() {
    // A 100 × 40 × 10 plate with two 5 × 5 × 5 pockets at x = 20–25 and 75–80, both moved 10 mm
    // inwards, symmetrically about the plate's centre. The move keeps volume, area, centroid and
    // box, so the four whole-body numbers alone left the toolpath up to date and it would have cut
    // the old pockets; the body's faces ride the fingerprint, and they moved.
    let mut doc = Document::new("Bodied");
    let (_plate, pockets) = pocketed_plate(&mut doc, &[20.0, 75.0]);
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &rough_toolpath());
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &def), ToolpathState::UpToDate);
    let before = whole_body(&model.state(), "Plate");
    // The edit: both pockets move 10 mm inwards.
    move_box_x(&mut doc, pockets[0], 30.0);
    move_box_x(&mut doc, pockets[1], 65.0);
    let model = evaluated(&doc);
    assert_eq!(whole_body(&model.state(), "Plate"), before, "the probe's edit keeps the whole-body numbers at the quantum");
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &def), ToolpathState::Stale, "the pockets moved: the faces say so");
}

#[test]
fn a_pocket_moved_to_its_mirror_position_makes_it_stale() {
    // The mirror case: the plate's one pocket moved to its mirror position across the centre plane
    // (x = 50), from 20–25 to 75–80.
    let mut doc = Document::new("Bodied");
    let (_plate, pockets) = pocketed_plate(&mut doc, &[20.0]);
    let model = evaluated(&doc);
    let def = with_inputs(&model.state(), &setup(), &rough_toolpath());
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &def), ToolpathState::UpToDate);
    move_box_x(&mut doc, pockets[0], 75.0);
    let model = evaluated(&doc);
    assert_eq!(toolpath_state(&doc, &model.state(), &setup(), &def), ToolpathState::Stale);
}

/// A canvas source counts through its picture: new bytes, a new orientation or a new proportion
/// make the toolpath stale; moving or fading the canvas on the screen, or resizing it at the
/// picture's own proportions, leaves it up to date (the toolpath places the picture itself at its
/// own width). A canvas stretched apart from its picture's shape is cut as it shows, and its shown
/// proportions are part of the fingerprint. A deleted canvas cannot be fingerprinted, and says why.
#[test]
fn a_canvas_source_rides_the_fingerprint_by_its_picture() {
    let (doc, _) = two_sketches();
    let model = evaluated(&doc);
    let picture = crate::canvas::Canvas {
        id: crate::ids::ObjectId::numbered(9),
        name: "Picture".into(),
        format: "png".into(),
        data: b"first picture".into(),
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
    let def = ToolpathDef { sources: vec![SourceRef::Canvas { canvas: CanvasId::Numbered(9) }], ..rough_toolpath() };
    let at = |c: &crate::canvas::Canvas| fingerprint(&model.state(), std::slice::from_ref(c), &setup(), &def).unwrap();
    let before = at(&picture);
    let shown_elsewhere = crate::canvas::Canvas { center: Vec2::new(50.0, 20.0), width: 30.0, opacity: 0.2, ..picture.clone() };
    assert_eq!(at(&shown_elsewhere), before, "where the canvas shows and how large are the view's; its proportions are not");
    let resized = crate::canvas::Canvas { width: 30.0, height: Some(15.0), ..picture.clone() };
    assert_eq!(at(&resized), before, "a resize at the picture's own proportions is the same cut");
    let stretched = crate::canvas::Canvas { height: Some(20.0), ..picture.clone() };
    assert_ne!(at(&stretched), before, "a canvas stretched apart from its picture's shape is a new cut");
    // The stretch rides the fingerprint only when shown: an unstretched canvas keeps the shape the
    // fingerprint had before proportions were in it, key for key (the digest is opaque, so its
    // input is read).
    let input = |c: &crate::canvas::Canvas| {
        super::source_input(&model.state(), std::slice::from_ref(c), &def.sources[0], &mut std::collections::BTreeMap::new()).unwrap()
    };
    let plain = input(&picture);
    let keys = plain.as_object().unwrap();
    assert_eq!(keys.len(), 4, "an unstretched canvas says nothing of proportions: {plain}");
    assert!(!keys.contains_key("stretch"), "{plain}");
    assert_eq!(input(&stretched).get("stretch"), Some(&serde_json::json!(2.0)), "a stretched canvas says the proportions it shows");
    let new_bytes = crate::canvas::Canvas { data: b"second picture".into(), ..picture.clone() };
    assert_ne!(at(&new_bytes), before, "a new picture is a new cut");
    let turned = crate::canvas::Canvas { orientation: 6, ..picture.clone() };
    assert_ne!(at(&turned), before, "a turned picture is a new cut");
    let why = fingerprint(&model.state(), &[], &setup(), &def).unwrap_err();
    assert!(why.contains("canvas 9"), "{why}");
}

/// A canvas whose shown proportions land a hair either side of the picture's own — as every plain
/// resize does, since a ratio like 531/800 stores below its midpoint while the shown height over
/// the shown width stores above it for most widths — is not a stretch: an exact comparison, or one
/// rounded to the fourth decimal, would read the plainest resize as a new cut.
#[test]
fn a_resize_at_the_midpoint_of_its_ratio_is_not_a_stretch() {
    let (doc, _) = two_sketches();
    let model = evaluated(&doc);
    let picture = crate::canvas::Canvas {
        id: crate::ids::ObjectId::numbered(9),
        name: "Picture".into(),
        format: "png".into(),
        data: b"the bytes are the bytes".into(),
        pixels: [800, 531],
        orientation: 1,
        plane: PlaneRef::Origin { name: "XY".into() },
        center: Vec2::new(0.0, 0.0),
        width: 40.0,
        height: None,
        angle: 0.0,
        opacity: 1.0,
        flip: false,
        visible: true,
        locked: false,
        component: 0,
        anchor: None,
    };
    let def = ToolpathDef { sources: vec![SourceRef::Canvas { canvas: CanvasId::Numbered(9) }], ..rough_toolpath() };
    let at = |c: &crate::canvas::Canvas| fingerprint(&model.state(), std::slice::from_ref(c), &setup(), &def).unwrap();
    let before = at(&picture);
    // The picture's ratio is exactly 0.66375, the fourth decimal's midpoint: 40 mm wide stands
    // it 26.55 mm, and each way of writing that lands a hair from the others.
    let written = crate::canvas::Canvas { height: Some(26.55), ..picture.clone() };
    assert_eq!(at(&written), before, "the height written out at the picture's proportions");
    let wider = crate::canvas::Canvas { width: 80.0, ..picture.clone() };
    assert_eq!(at(&wider), before, "and a resize at the picture's proportions, any width");
    let stretched = crate::canvas::Canvas { height: Some(20.0), ..picture.clone() };
    assert_ne!(at(&stretched), before, "a shape apart from the picture's is a new cut");
}

/// An anchored canvas shows across its anchor's frame, so the frame's proportions are the shown
/// ones: a frame at the picture's own shape leaves the cut as it was, a frame stretched taller is a
/// new cut. A frame without a top-left corner stands the picture at its own proportions.
#[test]
fn an_anchored_canvas_counts_the_frame_it_shows() {
    // A sketch holding the three named corners a canvas follows, their positions the design's.
    let anchored = |tl_y: f64| -> (Document, u64) {
        let mut doc = Document::new("Anchored");
        let mut sk = Sketch::new();
        sk.add_point(Vec2::new(0.0, 0.0), Some("bl")).unwrap();
        sk.add_point(Vec2::new(10.0, 0.0), Some("br")).unwrap();
        sk.add_point(Vec2::new(0.0, tl_y), Some("tl")).unwrap();
        let id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("Sketch1")).unwrap();
        (doc, id)
    };
    let (doc, sketch) = anchored(5.0);
    let model = evaluated(&doc);
    let (tall_doc, tall_sketch) = anchored(20.0);
    let tall_model = evaluated(&tall_doc);
    let canvas = |anchor: Option<crate::canvas::CanvasAnchor>| crate::canvas::Canvas {
        id: crate::ids::ObjectId::numbered(9),
        name: "Picture".into(),
        format: "png".into(),
        data: b"first picture".into(),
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
        anchor,
    };
    let anchor = |sketch: u64, tl: Option<&str>| crate::canvas::CanvasAnchor {
        sketch,
        bottom_left: "bl".into(),
        bottom_right: "br".into(),
        top_left: tl.map(str::to_string),
    };
    let def = || ToolpathDef { sources: vec![SourceRef::Canvas { canvas: CanvasId::Numbered(9) }], ..rough_toolpath() };
    let at = |m: &Model, c: &crate::canvas::Canvas| fingerprint(&m.state(), std::slice::from_ref(c), &setup(), &def()).unwrap();
    // The frame 10 x 5 is the picture's own proportions: the cut is the unanchored picture's.
    let shown = at(&model, &canvas(Some(anchor(sketch, Some("tl")))));
    assert_eq!(shown, at(&model, &canvas(None)), "a frame at the picture's proportions cuts the picture as it is");
    // A frame without a top-left corner stands the picture at its own proportions too.
    assert_eq!(at(&model, &canvas(Some(anchor(sketch, None)))), shown, "a frame without its top corner keeps the picture's shape");
    // The same frame's points 20 mm up: the canvas shows itself twice as tall — a new cut.
    assert_ne!(at(&tall_model, &canvas(Some(anchor(tall_sketch, Some("tl"))))), shown, "a frame stretched apart from the picture's shape");
    // A frame a hair off the picture's shape — the solver accepts up to 1e-6 mm, so a frame
    // dimensioned to the picture's shape can land a hair either side after a solve — keeps the
    // fingerprint: the cut has not changed. The frame's own points are exact here; the test stands
    // in for the solver's hair.
    let (near_doc, near_sketch) = anchored(5.0 + 1e-8);
    let near_model = evaluated(&near_doc);
    assert_eq!(
        at(&near_model, &canvas(Some(anchor(near_sketch, Some("tl"))))),
        shown,
        "a frame a hair off the picture's shape is the picture's shape"
    );
}
