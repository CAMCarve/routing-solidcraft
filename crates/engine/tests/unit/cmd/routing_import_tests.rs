//! `routing.import_carvepath` (P10.1): a design's Carvepath plugin metadata — the job under
//! `org.carvepath.job` (or the older `org.vcarve-plugin.job`), the setups under
//! `org.carvepath.setup` and the tool copy under `org.carvepath.tools` — converted into the
//! design's routing job. Anything that cannot be mapped is reported, never guessed: a laser
//! toolpath is taken like any other (phase 8, P8.1, its tool checked to be a laser), a sketch or
//! picture gone from the design leaves the toolpath without a source and said, and the plugin's
//! metadata is left in place. The import is one undo step; a refusal leaves the design
//! byte-identical.
//!
//! The fixtures here build the metadata the way the plugin writes it (its `job.rs`, `setup.rs`
//! and `library.rs` shapes, verified against the plugin's source); a design saved by the
//! installed plugin itself runs in `carvepath_fixture_imports_a_real_design`.

use serde_json::{Value, json};

use solidcraft_doc::routing::RoutingJob;
use solidcraft_feature_routing::{Kind, SourceRef, ToolKind, ToolpathId};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// Refused as bad parameters, and the design is byte-identical after.
fn refuse(s: &mut Session, id: &str, p: Value) {
    let before = s.doc.to_json();
    match s.execute(id, &p) {
        Err(crate::EngineError::BadParams { .. }) => {}
        other => panic!("{id} {p} should be refused as bad parameters: {other:?}"),
    }
    assert_eq!(s.doc.to_json(), before, "{id} {p} changed the design");
}

/// A session with the design's one tool (a 3.175 mm end mill) and a solved sketch of a
/// 100 x 50 rectangle at the origin; the sketch feature's id, for a source.
fn routed_session() -> (Session, u64) {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    let sketch = made["sketch"].as_u64().expect("sketch.create names the sketch");
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    (s, sketch)
}

/// A session with a sketch of two rectangles side by side, so a pick can tell the profiles apart.
fn two_profiles_session() -> (Session, u64) {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    let sketch = made["sketch"].as_u64().expect("sketch.create names the sketch");
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [60, 0], "p1": [100, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    (s, sketch)
}

/// The design's metadata, as `document.metadata.set` takes another tool's data.
fn set_metadata(s: &mut Session, key: &str, value: Value) {
    run(s, "document.metadata.set", json!({"key": key, "value": value}));
}

/// A profile toolpath of the plugin's job, as its `org.carvepath.job` holds it: the name, the
/// sketch it cuts, its picks and the kind's own fields flattened beside them.
fn plugin_profile(name: &str, sketch: &str, profiles: &[usize]) -> Value {
    json!({
        "name": name,
        "sketch": sketch,
        "profiles": profiles,
        "type": "profile",
        "depth": 6.0,
        "side": "outside",
        "direction": "climb",
        "tool": {"kind": "end_mill", "diameter": 3.175, "feed": 1000.0, "plunge_feed": 300.0, "pass_depth": 3.0},
    })
}

#[test]
fn import_maps_a_plugin_job_setup_and_tools_into_the_routing_job() {
    let (mut s, sketch) = routed_session();
    set_metadata(
        &mut s,
        "org.carvepath.job",
        json!({"version": 4, "toolpaths": [plugin_profile("Outer", "Field", &[])], "seconds": {"Outer": 12.5}, "sources": {"Outer": "abc"}}),
    );
    set_metadata(
        &mut s,
        "org.carvepath.setup",
        json!({"job": {"job_type": "single_sided", "units": "mm", "width": 600.0, "height": 400.0, "thickness": 18.0}, "machine": {"safe_z": 5.0}, "material_name": "Oak", "machine_name": "Shapeoko"}),
    );
    set_metadata(
        &mut s,
        "org.carvepath.tools",
        json!({"library": "Shop", "database": {"materials": ["Oak"], "machines": ["Shapeoko"], "groups": [{"name": "Mills", "tools": [{"id": "t1", "name": "6 mm end mill", "notes": "", "geometry": {"kind": "end_mill", "diameter": 6.35, "angle_deg": 90.0}, "cutting": [{"material": "Oak", "machine": "Shapeoko", "feed": 1200.0}], "numbers": [{"machine": "Shapeoko", "number": 1}]}]}]}}),
    );

    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    assert_eq!(r["updated"], 0);
    assert_eq!(r["skipped"], json!([]));
    assert_eq!(r["needs_a_source"], json!([]));
    assert_eq!(r["drawings"], json!([]));

    // The job: the toolpath, its kind's parameters as the plugin held them, and its source.
    let routing: &RoutingJob = s.doc.routing.as_ref().expect("the import made the routing section");
    let tp = &routing.job.toolpaths[0];
    assert_eq!(tp.name, "Outer");
    assert_eq!(tp.sources, vec![SourceRef::Profiles { sketch, loops: vec![] }], "nothing picked: every closed profile");
    assert!(tp.inputs.is_none(), "never computed: the design recomputes it");
    assert!(tp.enabled);
    match &tp.kind {
        solidcraft_feature_routing::Kind::Profile(p) => {
            assert!((p.depth - 6.0).abs() < 1e-9);
            assert!((p.tool.diameter - 3.175).abs() < 1e-9);
        }
        other => panic!("a profile toolpath: {other:?}"),
    }
    // The setups and the tool copy.
    let job = routing.setup.job.as_ref().expect("the plugin's job setup");
    assert!((job.width - 600.0).abs() < 1e-9);
    assert!((job.thickness - 18.0).abs() < 1e-9);
    assert_eq!(routing.setup.material_name.as_deref(), Some("Oak"));
    assert_eq!(routing.setup.machine_name.as_deref(), Some("Shapeoko"));
    assert_eq!(routing.tools.library.as_deref(), Some("Shop"));
    assert_eq!(routing.tools.tools.len(), 1);
    assert_eq!(routing.tools.tools[0].name, "6 mm end mill");
    assert_eq!(routing.tools.tools[0].number_on("Shapeoko"), Some(1));
    let tp_id = tp.id.0.to_string();

    // The plugin's metadata is left in place, so the plugin still opens the design.
    let meta = run(&mut s, "document.metadata", json!({}))["metadata"].clone();
    assert!(meta.get("org.carvepath.job").is_some());
    assert!(meta.get("org.carvepath.setup").is_some());
    assert!(meta.get("org.carvepath.tools").is_some());

    // And the toolpath really cuts: its source resolves and computes to its depth.
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": tp_id}));
    assert!((paths["deepest"].as_f64().unwrap() - 6.0).abs() < 1e-9, "{}", paths["deepest"]);
    let _ = sketch;
}

#[test]
fn import_maps_picked_profile_indices_to_the_curves_they_bound() {
    let (mut s, sketch) = two_profiles_session();
    // The second profile's curves, as the design's own inspect gives them.
    let insp = run(&mut s, "sketch.inspect", json!({"sketch": sketch}));
    let want = insp["profiles"][1]["curves"].as_array().expect("the second profile has curves").clone();
    assert!(!want.is_empty());

    set_metadata(&mut s, "org.carvepath.job", json!({"version": 4, "toolpaths": [plugin_profile("One box", "Field", &[1])]}));
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    assert_eq!(r["needs_a_source"], json!([]), "{r}");

    let routing: &RoutingJob = s.doc.routing.as_ref().expect("routing");
    let want: Vec<String> = want.iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(
        routing.job.toolpaths[0].sources,
        vec![SourceRef::Profiles { sketch, loops: vec![want] }],
        "the picked profile index became the curve ids bounding its outer loop"
    );
    // It cuts that one box: the path reaches its depth, inside the second rectangle alone.
    let tp_id = routing.job.toolpaths[0].id.0.to_string();
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": tp_id}));
    assert!((paths["deepest"].as_f64().unwrap() - 6.0).abs() < 1e-9, "{}", paths["deepest"]);
}

#[test]
fn import_maps_curve_picks_and_says_when_one_is_gone() {
    let (mut s, sketch) = routed_session();
    let insp = run(&mut s, "sketch.inspect", json!({"sketch": sketch}));
    let ids: Vec<String> = insp["curves"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_string()).collect();
    assert!(ids.len() >= 2);

    set_metadata(
        &mut s,
        "org.carvepath.job",
        json!({"version": 4, "toolpaths": [{
            "name": "Lines", "sketch": "Field", "curves": [ids[0].clone(), "gone-curve"],
            "type": "fluting", "depth": 3.0, "ramp": "both", "ramp_length": 0.0, "smooth": true, "step": 0.15,
            "tool": {"kind": "ball_nose", "diameter": 6.35, "feed": 900.0, "plunge_feed": 300.0, "pass_depth": 3.0},
        }]}),
    );
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    let attention = r["needs_a_source"].as_array().unwrap();
    assert_eq!(attention.len(), 1, "the gone curve is said: {r}");
    assert_eq!(attention[0]["name"], "Lines");
    assert!(attention[0]["why"].as_str().unwrap().contains("gone-curve"), "{}", attention[0]["why"]);

    let routing: &RoutingJob = s.doc.routing.as_ref().expect("routing");
    assert_eq!(
        routing.job.toolpaths[0].sources,
        vec![SourceRef::Curves { sketch, curves: vec![ids[0].clone(), "gone-curve".to_string()] }],
        "the picked curve ids are kept as they are; the list says what is lost"
    );
}

#[test]
fn import_says_when_the_sketch_is_not_in_the_design() {
    let (mut s, _sketch) = routed_session();
    set_metadata(&mut s, "org.carvepath.job", json!({"version": 4, "toolpaths": [plugin_profile("Outer", "Ghost", &[])]}));
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    let attention = r["needs_a_source"].as_array().unwrap();
    assert_eq!(attention.len(), 1, "{r}");
    assert!(attention[0]["why"].as_str().unwrap().contains("Ghost"), "{}", attention[0]["why"]);
    let routing: &RoutingJob = s.doc.routing.as_ref().expect("routing");
    assert!(routing.job.toolpaths[0].sources.is_empty(), "no source is made from a sketch that is not there");
}

#[test]
fn import_says_when_every_picked_profile_is_gone() {
    let (mut s, _sketch) = routed_session();
    set_metadata(&mut s, "org.carvepath.job", json!({"version": 4, "toolpaths": [plugin_profile("Outer", "Field", &[9])]}));
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    let attention = r["needs_a_source"].as_array().unwrap();
    assert_eq!(attention.len(), 1, "{r}");
    assert!(attention[0]["why"].as_str().unwrap().contains("profile 9"), "{}", attention[0]["why"]);
}

#[test]
fn import_takes_a_3d_toolpaths_body_and_says_for_a_picture() {
    let (mut s, _sketch) = routed_session();
    set_metadata(
        &mut s,
        "org.carvepath.job",
        json!({"version": 4, "toolpaths": [
            {"name": "Rough", "sketch": "Model", "type": "roughing3d", "allowance": 0.3, "ramp_angle_deg": 3.0, "scale": 1.0, "z_scale": 1.0, "top_offset": 0.0, "resolution": 0.0, "detail": 1.0, "image": null,
             "tool": {"kind": "end_mill", "diameter": 3.175, "feed": 1000.0, "plunge_feed": 300.0, "pass_depth": 1.0, "stepover": 0.4}},
            {"name": "Photo", "sketch": "", "type": "photo_vcarve", "image": "sign.png", "width": 100.0, "x": 0.0, "y": 0.0, "invert": false,
             "line_spacing": 1.0, "max_depth": 2.0, "min_depth": 0.0, "direction": "x", "lift_length": 2.0,
             "tool": {"kind": "v_bit", "diameter": 3.0, "angle_deg": 60.0, "feed": 800.0, "plunge_feed": 200.0}},
        ]}),
    );
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 2, "{r}");
    let attention = r["needs_a_source"].as_array().unwrap();
    assert_eq!(attention.len(), 1, "only the picture needs a source: {r}");
    assert_eq!(attention[0]["name"], "Photo");

    let routing: &RoutingJob = s.doc.routing.as_ref().expect("routing");
    assert_eq!(routing.job.toolpaths[0].sources, vec![SourceRef::Body { name: "Model".to_string(), seen_pieces: vec![], picked_as: None }]);
    assert!(routing.job.toolpaths[1].sources.is_empty());
}

#[test]
fn import_takes_laser_toolpaths() {
    let (mut s, _sketch) = routed_session();
    set_metadata(
        &mut s,
        "org.carvepath.job",
        json!({"version": 4, "toolpaths": [
            plugin_profile("Outer", "Field", &[]),
            {"name": "Cut out", "sketch": "Field", "type": "laser_profile", "side": "outside", "allowance": 0.0, "order": "each_pass", "bridges": 0, "bridge_spacing": 0.0, "bridge_length": 0.5, "bridge_avoid_corners": true, "step": 0.15,
             "tool": {"kind": "laser", "diameter": 0.1, "feed": 300.0, "power_pct": 100.0, "passes": 2}},
        ]}),
    );
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 2, "{r}");
    assert_eq!(r["skipped"].as_array().unwrap().len(), 0, "{r}");
    let routing: &RoutingJob = s.doc.routing.as_ref().expect("routing");
    assert_eq!(routing.job.toolpaths.len(), 2);
    assert_eq!(routing.job.toolpaths[0].name, "Outer");
    let Kind::LaserProfile(p) = &routing.job.toolpaths[1].kind else {
        panic!("the laser toolpath is held as a laser profile: {:?}", routing.job.toolpaths[1].kind);
    };
    assert_eq!((p.tool.kind, p.tool.feed, p.tool.passes), (ToolKind::Laser, 300.0, 2));
    assert_eq!(routing.job.toolpaths[1].sources.len(), 1, "the sketch's profiles are the source");
}

#[test]
fn import_takes_a_laser_toolpath_whose_tool_is_not_a_laser_as_said() {
    let (mut s, _sketch) = routed_session();
    set_metadata(
        &mut s,
        "org.carvepath.job",
        json!({"version": 4, "toolpaths": [
            {"name": "Cut out", "sketch": "Field", "type": "laser_profile", "tool": {"kind": "end_mill", "diameter": 3.0}},
        ]}),
    );
    // Refused outright: nothing else in the job, so the model's "the tool must be a laser" refusal
    // leaves the import with nothing to take.
    refuse(&mut s, "routing.import_carvepath", json!({}));
}

#[test]
fn import_reads_the_legacy_job_key() {
    let (mut s, sketch) = routed_session();
    // The plugin before the rename: no picks, no drawn, no form — every closed profile.
    set_metadata(
        &mut s,
        "org.vcarve-plugin.job",
        json!({"version": 1, "toolpaths": [{
            "name": "Old cut", "sketch": "Field", "type": "profile", "depth": 4.0, "side": "outside", "direction": "climb", "step": 0.15,
            "tool": {"kind": "end_mill", "diameter": 3.175, "feed": 1000.0, "plunge_feed": 300.0},
        }]}),
    );
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    let routing: &RoutingJob = s.doc.routing.as_ref().expect("routing");
    assert_eq!(routing.job.toolpaths[0].name, "Old cut");
    assert_eq!(routing.job.toolpaths[0].sources, vec![SourceRef::Profiles { sketch, loops: vec![] }]);
}

#[test]
fn import_without_carvepath_data_is_refused() {
    let (mut s, _sketch) = routed_session();
    refuse(&mut s, "routing.import_carvepath", json!({}));
    refuse(&mut s, "routing.import_carvepath", json!({"delete_drawings": true}));
    refuse(&mut s, "routing.import_carvepath", json!({"nonsense": 1}));
}

#[test]
fn import_of_a_job_without_toolpaths_is_refused() {
    let (mut s, _sketch) = routed_session();
    set_metadata(&mut s, "org.carvepath.job", json!({"version": 4, "toolpaths": []}));
    refuse(&mut s, "routing.import_carvepath", json!({}));
}

#[test]
fn import_is_one_undo_step() {
    let (mut s, _sketch) = routed_session();
    set_metadata(
        &mut s,
        "org.carvepath.job",
        json!({"version": 4, "toolpaths": [plugin_profile("Outer", "Field", &[]), plugin_profile("Inner", "Field", &[0])]}),
    );
    set_metadata(&mut s, "org.carvepath.setup", json!({"job": {"width": 600.0, "height": 400.0, "thickness": 18.0}}));
    set_metadata(&mut s, "org.carvepath.tools", json!({"library": "Shop", "database": {"groups": []}}));
    let before = s.doc.routing.clone().unwrap_or_default();
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 2, "{r}");
    assert_ne!(s.doc.routing.as_ref().expect("the import made the routing section"), &before, "the job, the setup and the tools went in");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.routing.as_ref().cloned().unwrap_or_default(), before, "one undo step took the job, the setup and the tools back");
}

#[test]
fn import_updates_a_toolpath_of_the_same_name_and_keeps_its_id_and_state() {
    let (mut s, sketch) = routed_session();
    let made = run(
        &mut s,
        "routing.toolpath.profile",
        json!({"tool": "Bit", "name": "Outer", "sources": [{"type": "profiles", "sketch": sketch, "loops": []}], "depth": 6.0, "ramp_angle_deg": 0.0}),
    );
    let id = made["toolpath"]["id"].as_u64().unwrap();
    run(&mut s, "routing.toolpath.enable", json!({"toolpath": id.to_string(), "enabled": false}));

    set_metadata(&mut s, "org.carvepath.job", json!({"version": 4, "toolpaths": [plugin_profile("Outer", "Field", &[])]}));
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 0, "{r}");
    assert_eq!(r["updated"], 1, "{r}");
    let routing: &RoutingJob = s.doc.routing.as_ref().expect("routing");
    assert_eq!(routing.job.toolpaths.len(), 1);
    assert_eq!(routing.job.toolpaths[0].id, ToolpathId(id), "the id is kept");
    assert!(!routing.job.toolpaths[0].enabled, "the off state is kept");

    // Another kind under the same name is said, not overwritten: with nothing else to import the
    // call is refused with the reason, and the design is as it was.
    set_metadata(
        &mut s,
        "org.carvepath.job",
        json!({"version": 4, "toolpaths": [{
            "name": "Outer", "sketch": "Field", "type": "pocket", "depth": 3.0, "style": "offset", "raster_angle_deg": 0.0, "allowance": 0.0, "ramp_angle_deg": 3.0, "final_pass": 0.0, "step": 0.15,
            "tool": {"kind": "end_mill", "diameter": 3.175},
        }]}),
    );
    let before = s.doc.to_json();
    match s.execute("routing.import_carvepath", &json!({})) {
        Err(e) => {
            let msg = e.to_string();
            assert!(msg.contains("already has a Profile"), "{msg}");
            assert!(msg.contains("Outer"), "{msg}");
        }
        Ok(v) => panic!("a job of only a clashing toolpath is refused, not imported: {v}"),
    }
    assert_eq!(s.doc.to_json(), before, "the refusal left the design byte-identical");
}

#[test]
fn import_keeps_one_toolpath_per_name_as_the_plugins_list_did() {
    let (mut s, _sketch) = routed_session();
    set_metadata(
        &mut s,
        "org.carvepath.job",
        json!({"version": 4, "toolpaths": [plugin_profile("Outer", "Field", &[]), plugin_profile("Outer", "Field", &[0])]}),
    );
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    let skipped = r["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 1, "{r}");
    assert!(skipped[0]["why"].as_str().unwrap().contains("same name"), "{}", skipped[0]["why"]);
}

#[test]
fn import_says_what_it_does_not_take() {
    let (mut s, _sketch) = routed_session();
    let long_name = "x".repeat(101);
    set_metadata(
        &mut s,
        "org.carvepath.job",
        json!({"version": 4, "toolpaths": [
            plugin_profile("Outer", "Field", &[]),
            {"name": "Nonsense", "sketch": "Field", "type": "wat"},
            {"name": long_name.clone(), "sketch": "Field", "type": "profile", "depth": 1.0, "tool": {"kind": "end_mill", "diameter": 3.0}},
            {"name": "", "sketch": "Field", "type": "profile", "depth": 1.0, "tool": {"kind": "end_mill", "diameter": 3.0}},
        ]}),
    );
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    let skipped = r["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 3, "{r}");
    let whys: Vec<&str> = skipped.iter().map(|s| s["why"].as_str().unwrap()).collect();
    assert!(whys.iter().any(|w| w.contains("does not take")), "{whys:?}");
    assert!(whys.iter().any(|w| w.contains("100")), "{whys:?}");
}

#[test]
fn import_of_a_bad_setup_is_refused_and_changes_nothing() {
    let (mut s, _sketch) = routed_session();
    set_metadata(&mut s, "org.carvepath.job", json!({"version": 4, "toolpaths": [plugin_profile("Outer", "Field", &[])]}));
    set_metadata(&mut s, "org.carvepath.setup", json!({"job": 5}));
    refuse(&mut s, "routing.import_carvepath", json!({}));
    // Without the bad setup, the same job imports.
    run(&mut s, "document.metadata.set", json!({"key": "org.carvepath.setup", "value": Value::Null}));
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
}

#[test]
fn import_takes_setup_and_tools_only_when_the_design_has_them() {
    let (mut s, _sketch) = routed_session();
    set_metadata(&mut s, "org.carvepath.job", json!({"version": 4, "toolpaths": [plugin_profile("Outer", "Field", &[])]}));
    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    let routing: &RoutingJob = s.doc.routing.as_ref().expect("routing");
    assert!(routing.setup.job.is_none(), "no setup metadata: the design's setup is left as it was");
    assert_eq!(routing.tools.tools.len(), 1, "no tools metadata: only the design's own tool is there");
    assert_eq!(routing.tools.tools[0].name, "Bit");
}

#[test]
fn import_offers_the_drawings_and_deletes_them_when_asked() {
    let (mut s, _sketch) = routed_session();
    // The plugin's drawing for its toolpath: a sketch named "<name> toolpath".
    let drawing = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outer toolpath"}));
    let drawing_id = drawing["sketch"].as_u64().unwrap();
    set_metadata(&mut s, "org.carvepath.job", json!({"version": 4, "toolpaths": [plugin_profile("Outer", "Field", &[])]}));

    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    let drawings = r["drawings"].as_array().unwrap();
    assert_eq!(drawings.len(), 1, "the drawing is offered: {r}");
    assert_eq!(drawings[0]["id"], drawing_id);
    assert_eq!(drawings[0]["name"], "Outer toolpath");
    assert_eq!(r["drawings_deleted"], json!([]), "nothing is deleted unless asked");
    // The sketch is still there.
    let listed = run(&mut s, "document.inspect", json!({}))["sketches"].as_array().unwrap().clone();
    assert!(listed.iter().any(|sk| sk["id"] == drawing_id), "the drawing stays until asked");

    // Asked: it goes, in the same one undo step as the import would have been.
    let r = run(&mut s, "routing.import_carvepath", json!({"delete_drawings": true}));
    assert_eq!(r["updated"], 1, "the second import updates the toolpath it took: {r}");
    assert_eq!(r["drawings_deleted"], json!(["Outer toolpath"]), "{r}");
    let listed = run(&mut s, "document.inspect", json!({}))["sketches"].as_array().unwrap().clone();
    assert!(!listed.iter().any(|sk| sk["id"] == drawing_id), "the drawing is gone");
}

/// `carvepath-board-0.63.0.sc`: a design made with the installed Carvepath plugin (v0.5.0) on
/// SolidCraft 0.63.0 — a scratch 100 x 50 board sketch, a 150 x 100 x 18 job setup, a grbl machine
/// setup, the plugin's starter tool database copied into the design, and one profile toolpath
/// around the whole board ("Board edge", picked profile 0, drawn as its own sketch). Saved with
/// `file.save_as`; the test opens the saved file, so no plugin runs at test time.
#[test]
fn carvepath_fixture_imports_a_real_design() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/carvepath-board-0.63.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));

    // The board sketch, and the curves its first profile bounds, as the design's own inspect gives
    // them: the toolpath picked profile 0.
    let insp = run(&mut s, "sketch.inspect", json!({"sketch": 1}));
    let want: Vec<String> = insp["profiles"][0]["curves"]
        .as_array()
        .expect("the board sketch has profiles")
        .iter()
        .map(|v| v.as_str().expect("curve ids are strings").to_string())
        .collect();
    assert!(!want.is_empty());

    let r = run(&mut s, "routing.import_carvepath", json!({}));
    assert_eq!(r["imported"], 1, "{r}");
    assert_eq!(r["updated"], 0);
    assert_eq!(r["skipped"], json!([]), "{r}");
    assert_eq!(r["needs_a_source"], json!([]), "{r}");

    // The plugin's drawing for the toolpath is offered.
    let drawings = r["drawings"].as_array().expect("the plugin drew the toolpath");
    assert_eq!(drawings.len(), 1, "{r}");
    assert_eq!(drawings[0]["name"], "Board edge toolpath");

    let routing: &RoutingJob = s.doc.routing.as_ref().expect("the import made the routing section");
    let tp = &routing.job.toolpaths[0];
    assert_eq!(tp.name, "Board edge");
    assert_eq!(tp.sources, vec![SourceRef::Profiles { sketch: 1, loops: vec![want] }], "the picked profile became its curves");
    match &tp.kind {
        solidcraft_feature_routing::Kind::Profile(p) => {
            assert!((p.depth - 6.0).abs() < 1e-9);
            assert!((p.tool.diameter - 3.175).abs() < 1e-9, "the database tool's diameter: {:?}", p.tool);
        }
        other => panic!("a profile toolpath: {other:?}"),
    }

    // The plugin's job and machine setups, and its starter database's tools, as the design's.
    let job = routing.setup.job.as_ref().expect("the plugin's job setup");
    assert!((job.width - 150.0).abs() < 1e-9);
    assert!((job.height - 100.0).abs() < 1e-9);
    assert!((job.thickness - 18.0).abs() < 1e-9);
    assert!(routing.setup.machine.is_some(), "the grbl machine setup");
    assert_eq!(routing.tools.library.as_deref(), Some("carvepath-tools"));
    assert_eq!(routing.tools.tools.len(), 13, "the starter database's tools");
    assert!(routing.tools.tools.iter().any(|t| t.name == "1/8 in end mill"), "the tool the job cuts with");
    let tp_id = tp.id.0.to_string();

    // The plugin's metadata is left in place, so the plugin still opens the design.
    let meta = run(&mut s, "document.metadata", json!({}))["metadata"].clone();
    assert!(meta.get("org.carvepath.job").is_some());
    assert!(meta.get("org.carvepath.setup").is_some());
    assert!(meta.get("org.carvepath.tools").is_some());

    // And the toolpath really cuts: its source resolves and computes to its depth.
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": tp_id}));
    assert!((paths["deepest"].as_f64().unwrap() - 6.0).abs() < 1e-9, "{}", paths["deepest"]);
}
