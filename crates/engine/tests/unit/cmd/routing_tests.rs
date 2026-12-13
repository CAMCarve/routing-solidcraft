//! `routing.*`: the Job Setup and Machine Setup read or written with the same call, the toolpath
//! list with the state P3.3 leaves it in, the design's tools, and the tool libraries they come
//! from. A refused call leaves the design exactly what it was; a write is one undo step, taken by
//! the session like every other design edit. The tool library tests run on a temporary folder
//! (`libraries::*_in`), never the user's.

use serde_json::{Value, json};

use solidcraft_doc::routing::RoutingJob;
use solidcraft_doc::routing_fingerprint::fingerprint;
use solidcraft_engine_app::routing_libraries as libraries;
use solidcraft_feature_routing::{Kind, Library, ProfileParams, Setup, SourceRef, ToolpathDef, ToolpathId, starter};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// Refused as bad parameters, and the design is byte-identical after: every value the model's own
/// checks hold, the way the design's load runs them.
fn refuse(s: &mut Session, id: &str, p: Value) {
    let before = s.doc.to_json();
    match s.execute(id, &p) {
        Err(crate::EngineError::BadParams { .. }) => {}
        other => panic!("{id} {p} should be refused as bad parameters: {other:?}"),
    }
    assert_eq!(s.doc.to_json(), before, "{id} {p} changed the design");
}

#[test]
fn blank_design_reads_nulls_and_an_empty_list() {
    let mut s = crate::session();
    let job = run(&mut s, "routing.job_setup", json!({}));
    assert_eq!(job["job"], Value::Null);
    assert_eq!(job["material_name"], Value::Null);
    let machine = run(&mut s, "routing.machine_setup", json!({}));
    assert_eq!(machine["machine"], Value::Null);
    assert_eq!(machine["machine_name"], Value::Null);
    let list = run(&mut s, "routing.list", json!({}));
    assert_eq!(list["toolpaths"], json!([]));
    // Reading creates nothing.
    assert!(s.doc.routing.is_none());
}

#[test]
fn job_setup_write_creates_the_section_and_fills_the_defaults() {
    let mut s = crate::session();
    let r = run(&mut s, "routing.job_setup", json!({"width": 600.0, "height": 400.0, "thickness": 18.0}));
    let job = &r["job"];
    assert_eq!(job["width"], 600.0);
    assert_eq!(job["height"], 400.0);
    assert_eq!(job["thickness"], 18.0);
    // The crate's defaults, where the design had none.
    assert_eq!(job["job_type"], "single_sided");
    assert_eq!(job["units"], "mm");
    assert_eq!(job["datum"], "lower_left");
    assert_eq!(job["z_zero"], "surface");
    assert_eq!(job["resolution"], "standard");
    assert_eq!(job["use_offset"], false);
    assert_eq!(job["model_position"], Value::Null);
    assert_eq!(job["model_gap"], Value::Null);
    let setup = s.doc.routing.as_ref().unwrap().setup.clone();
    assert_eq!(setup.job.as_ref().unwrap().width, 600.0);
    assert_eq!(setup.material_name, None);

    // One undo removes the section the write created.
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.routing.is_none());
}

#[test]
fn job_setup_write_touches_only_the_fields_given() {
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"width": 600.0, "datum": "upper_left", "material_name": "MDF"}));
    let r = run(&mut s, "routing.job_setup", json!({"height": 400.0}));
    let job = &r["job"];
    assert_eq!(job["width"], 600.0, "a field not given must survive");
    assert_eq!(job["datum"], "upper_left");
    assert_eq!(job["height"], 400.0);
    assert_eq!(r["material_name"], "MDF", "the name not given must survive");
}

#[test]
fn job_setup_material_name_set_trimmed_empty_clears() {
    let mut s = crate::session();
    let r = run(&mut s, "routing.job_setup", json!({"width": 300.0, "material_name": "  MDF  "}));
    assert_eq!(r["material_name"], "MDF", "the name is stored trimmed");
    // Absent keeps it; null keeps it; empty clears it; whitespace-only clears it.
    let r = run(&mut s, "routing.job_setup", json!({"height": 200.0}));
    assert_eq!(r["material_name"], "MDF");
    let r = run(&mut s, "routing.job_setup", json!({"material_name": null}));
    assert_eq!(r["material_name"], "MDF");
    let r = run(&mut s, "routing.job_setup", json!({"material_name": ""}));
    assert_eq!(r["material_name"], Value::Null);
    run(&mut s, "routing.job_setup", json!({"material_name": "Ply"}));
    let r = run(&mut s, "routing.job_setup", json!({"material_name": "   "}));
    assert_eq!(r["material_name"], Value::Null);
    // A unicode name is stored as it is given (trimmed).
    let r = run(&mut s, "routing.job_setup", json!({"material_name": " MDF 膠合板 "}));
    assert_eq!(r["material_name"], "MDF 膠合板");
}

#[test]
fn machine_setup_write_creates_the_section_with_defaults_in_the_job_units() {
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"width": 600.0, "units": "in"}));
    let r = run(&mut s, "routing.machine_setup", json!({"safe_z": 10.0}));
    let m = &r["machine"];
    assert_eq!(m["safe_z"], 10.0);
    assert_eq!(m["units"], "inch", "the program follows the Job Setup's units");
    assert_eq!(m["model_position"], "gap_above");
    assert_eq!(m["dialect"], "grbl");
    assert_eq!(m["tool_change"], "pause");
    assert_eq!(m["home_z"], 20.0);
    assert_eq!(m["return_home"], true);
    assert_eq!(m["plunge_gap"], Value::Null, "setups from before it existed: null until given");
    assert_eq!(m["spindle_start"], Value::Null);

    // machine_name, the same rules as the Job Setup's material_name.
    run(&mut s, "routing.machine_setup", json!({"machine_name": "Router 1"}));
    let r = run(&mut s, "routing.machine_setup", json!({"safe_z": 12.0}));
    assert_eq!(r["machine_name"], "Router 1", "the name not given must survive");
    assert_eq!(r["machine"]["safe_z"], 12.0);
    let r = run(&mut s, "routing.machine_setup", json!({"machine_name": ""}));
    assert_eq!(r["machine_name"], Value::Null);
}

#[test]
fn setups_refuse_values_the_model_refuses() {
    let mut s = crate::session();
    refuse(&mut s, "routing.job_setup", json!({"width": 0.0}));
    refuse(&mut s, "routing.job_setup", json!({"width": -10.0}));
    refuse(&mut s, "routing.job_setup", json!({"height": 0.0}));
    refuse(&mut s, "routing.job_setup", json!({"thickness": -2.0}));
    refuse(&mut s, "routing.job_setup", json!({"model_gap": -1.0}));
    refuse(&mut s, "routing.job_setup", json!({"x": "10"}));
    refuse(&mut s, "routing.job_setup", json!({"job_type": "triple_sided"}));
    refuse(&mut s, "routing.job_setup", json!({"datum": "middle"}));
    refuse(&mut s, "routing.job_setup", json!({"units": "cm"}));
    refuse(&mut s, "routing.job_setup", json!({"use_offset": "yes"}));
    refuse(&mut s, "routing.job_setup", json!({"use_offset": 1}));
    refuse(&mut s, "routing.job_setup", json!({"material_name": 5}));
    refuse(&mut s, "routing.job_setup", json!({"resolution": "ultra"}));
    // On a blank design a refusal creates nothing.
    assert!(s.doc.routing.is_none());

    refuse(&mut s, "routing.machine_setup", json!({"safe_z": 0.0}));
    refuse(&mut s, "routing.machine_setup", json!({"safe_z": -5.0}));
    refuse(&mut s, "routing.machine_setup", json!({"home_z": 0.0}));
    refuse(&mut s, "routing.machine_setup", json!({"spindle_delay_s": 601.0}));
    refuse(&mut s, "routing.machine_setup", json!({"spindle_delay_s": -1.0}));
    refuse(&mut s, "routing.machine_setup", json!({"model_gap": -1.0}));
    refuse(&mut s, "routing.machine_setup", json!({"dialect": "linuxcnc"}));
    refuse(&mut s, "routing.machine_setup", json!({"tool_change": "m6", "dialect": "marlin"}));
    // The plunge gap (Z2) against the default clearance (Z1, 5 mm).
    refuse(&mut s, "routing.machine_setup", json!({"plunge_gap": -0.5}));
    refuse(&mut s, "routing.machine_setup", json!({"plunge_gap": 6.0}));
    assert!(s.doc.routing.is_none());

    // A refusal on a design with a section leaves the section exactly as it was.
    run(&mut s, "routing.job_setup", json!({"width": 600.0, "thickness": 18.0}));
    refuse(&mut s, "routing.job_setup", json!({"width": 0.0, "thickness": 12.0}));
    let job = s.doc.routing.as_ref().unwrap().setup.job.unwrap();
    assert_eq!(job.width, 600.0, "a refused write must not take the good fields with it");
    assert_eq!(job.thickness, 18.0);
}

#[test]
fn a_name_alone_writes_the_name_and_invents_no_setup() {
    let mut s = crate::session();
    // Review P4.1, finding 1: the names belong to the setups, not to the job or the machine. On a
    // blank design a name alone must not invent a Job Setup — one would get an export past P2.4's
    // gate, on stock nobody set.
    let r = run(&mut s, "routing.job_setup", json!({"material_name": "MDF"}));
    assert_eq!(r["job"], Value::Null, "a name alone invents no Job Setup");
    assert_eq!(r["material_name"], "MDF");
    let setup = s.doc.routing.as_ref().unwrap().setup.clone();
    assert!(setup.job.is_none(), "the design holds no Job Setup after a name-only write");
    assert_eq!(setup.material_name.as_deref(), Some("MDF"));

    // The same rule for the machine name.
    let r = run(&mut s, "routing.machine_setup", json!({"machine_name": "Router 1"}));
    assert_eq!(r["machine"], Value::Null, "a name alone invents no Machine Setup");
    assert_eq!(r["machine_name"], "Router 1");
    let setup = s.doc.routing.as_ref().unwrap().setup.clone();
    assert!(setup.machine.is_none());
    assert_eq!(setup.machine_name.as_deref(), Some("Router 1"));

    // With a job present, a name alone leaves it exactly as it was.
    run(&mut s, "routing.job_setup", json!({"width": 600.0, "thickness": 18.0}));
    let r = run(&mut s, "routing.job_setup", json!({"material_name": "Ply"}));
    assert_eq!(r["job"]["width"], 600.0, "the job survives a name-only write");
    assert_eq!(r["job"]["thickness"], 18.0);
    assert_eq!(r["material_name"], "Ply");

    // Clearing a name the design does not hold opens no section.
    let mut blank = crate::session();
    let r = run(&mut blank, "routing.job_setup", json!({"material_name": "   "}));
    assert_eq!(r["material_name"], Value::Null);
    assert!(blank.doc.routing.is_none(), "clearing an absent name changes nothing");
    let r = run(&mut blank, "routing.machine_setup", json!({"machine_name": ""}));
    assert_eq!(r["machine_name"], Value::Null);
    assert!(blank.doc.routing.is_none());
}

#[test]
fn a_field_the_command_does_not_know_is_refused() {
    let mut s = crate::session();
    // Review P4.1, finding 2: the read-or-write shape would let a typo read as a successful
    // write. Refused at every check level, naming the field and the fields there are.
    let before = s.doc.to_json();
    let err = s.execute("routing.job_setup", &json!({"widht": 600.0})).expect_err("a typo'd field is refused");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains("unknown field `widht`"), "{msg}");
    assert!(msg.contains("fields: ") && msg.contains("width") && msg.contains("material_name"), "the refusal lists the fields: {msg}");
    assert_eq!(s.doc.to_json(), before, "a refusal changes nothing");

    refuse(&mut s, "routing.machine_setup", json!({"safte_z": 5.0}));
    // A typo beside a good field is refused too: the good field must not smuggle it past.
    refuse(&mut s, "routing.job_setup", json!({"widht": 600.0, "width": 600.0}));
    // Several unknown fields are named together.
    let err = s.execute("routing.job_setup", &json!({"widht": 1.0, "heigth": 2.0})).expect_err("refused");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains("unknown fields") && msg.contains("`widht`") && msg.contains("`heigth`"), "{msg}");
    assert!(s.doc.routing.is_none());

    // An empty call still reads.
    let r = run(&mut s, "routing.job_setup", json!({}));
    assert_eq!(r["job"], Value::Null);

    // At the strict level the contract refuses the same calls through its `deny_unknown_fields`,
    // and a good write still goes through.
    s.param_check = crate::schema::ParamCheck::Strict;
    refuse(&mut s, "routing.job_setup", json!({"widht": 600.0}));
    refuse(&mut s, "routing.machine_setup", json!({"machine_nam": "Router 1"}));
    let r = run(&mut s, "routing.job_setup", json!({"width": 600.0}));
    assert_eq!(r["job"]["width"], 600.0);
}

#[test]
fn a_number_out_of_range_is_refused_as_out_of_range() {
    let mut s = crate::session();
    // Review P4.1, finding 3: 1e308 is a number; the refusal must say it is out of range, not
    // that it is not a number.
    let err = s.execute("routing.job_setup", &json!({"width": 1e308})).expect_err("1e308 is refused");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains("out of range") && msg.contains("1e9"), "{msg}");
    assert!(!msg.contains("must be a number"), "a number out of range is not refused as a wrong type: {msg}");

    // A value that is not a number still says so.
    let err = s.execute("routing.job_setup", &json!({"width": "wide"})).expect_err("text is refused");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains("must be a number") && !msg.contains("out of range"), "{msg}");

    refuse(&mut s, "routing.machine_setup", json!({"safe_z": 1e308}));
    refuse(&mut s, "routing.job_setup", json!({"offset_x": 1e308}));
    assert!(s.doc.routing.is_none(), "a refusal on a blank design creates nothing");

    // A number in range still writes.
    let r = run(&mut s, "routing.job_setup", json!({"width": 600.0, "thickness": 18.0}));
    assert_eq!(r["job"]["width"], 600.0);
}

#[test]
fn hostile_params_never_panic() {
    let mut s = crate::session();
    // Every wrong type, every out-of-range value and every unknown variant the two setups take,
    // refused without a panic and without a change to the design.
    let job_bad = [
        json!({"width": "wide"}),
        json!({"width": true}),
        json!({"width": [1]}),
        json!({"width": {"mm": 1}}),
        json!({"width": 0.0}),
        json!({"width": -1e300}),
        json!({"height": 0}),
        json!({"thickness": "eighteen"}),
        json!({"x": "10"}),
        json!({"x": true}),
        json!({"y": "10mm"}),
        json!({"offset_x": []}),
        json!({"model_gap": -1}),
        json!({"model_gap": "none"}),
        json!({"job_type": "both"}),
        json!({"job_type": "SINGLE_SIDED"}),
        json!({"job_type": 1}),
        json!({"units": "cm"}),
        json!({"units": ""}),
        json!({"datum": "middle"}),
        json!({"use_offset": "yes"}),
        json!({"use_offset": 1}),
        json!({"z_zero": "top"}),
        json!({"flip": "end"}),
        json!({"resolution": "ultra"}),
        json!({"model_position": "above"}),
        json!({"material_name": 5}),
        json!({"material_name": true}),
        json!({"material_name": ["MDF"]}),
    ];
    for p in job_bad {
        refuse(&mut s, "routing.job_setup", p);
    }
    let machine_bad = [
        json!({"safe_z": "high"}),
        json!({"safe_z": 0}),
        json!({"safe_z": -1.0}),
        json!({"plunge_gap": "low"}),
        json!({"plunge_gap": -0.5}),
        json!({"plunge_gap": 6.0}),
        json!({"model_position": "above"}),
        json!({"model_gap": -1}),
        json!({"summary": "yes"}),
        json!({"home_x": "10"}),
        json!({"home_y": "10"}),
        json!({"home_z": 0}),
        json!({"return_home": 1}),
        json!({"units": "cm"}),
        json!({"tool_change": "manual"}),
        json!({"tool_change": "m6", "dialect": "marlin"}),
        json!({"spindle_delay_s": -1}),
        json!({"spindle_delay_s": 600.5}),
        json!({"spindle_delay_s": "3"}),
        json!({"spindle_start": "go"}),
        json!({"dialect": "linuxcnc"}),
        json!({"dialect": ""}),
        json!({"machine_name": 5}),
    ];
    for p in machine_bad {
        refuse(&mut s, "routing.machine_setup", p);
    }
    assert!(s.doc.routing.is_none(), "no hostile call may create the routing section");

    // routing.list takes no parameters: at the default check level anything given is ignored, so
    // it can't be made to fail — but it must never panic on it.
    for p in [json!({}), json!({"bogus": 1}), json!([1, 2, 3]), json!("list"), json!(null)] {
        let r = run(&mut s, "routing.list", p);
        assert_eq!(r["toolpaths"], json!([]), "a blank design lists no toolpaths, whatever is given");
    }
}

#[test]
fn list_reports_toolpaths_in_order_with_their_state() {
    let setup = Setup { material_name: Some("MDF".into()), ..Default::default() };
    let mk = |id: u64, name: &str, sources: Vec<SourceRef>| ToolpathDef {
        id: ToolpathId(id),
        name: name.into(),
        sources,
        inputs: None,
        kind: Kind::Profile(ProfileParams::default()),
    };
    // Never computed: no fingerprint saved.
    let fresh = mk(1, "Fresh profile", vec![]);
    // Up to date: the fingerprint saved is of exactly these inputs.
    let mut done = mk(2, "Computed profile", vec![]);
    done.inputs = Some(fingerprint(&solidcraft_doc::ModelState::default(), &setup, &done).unwrap());
    // Stale: its fingerprint was taken from a setup this design no longer holds.
    let mut stale = mk(3, "Stale profile", vec![]);
    let other = Setup { material_name: Some("Ply".into()), ..Default::default() };
    stale.inputs = Some(fingerprint(&solidcraft_doc::ModelState::default(), &other, &stale).unwrap());
    // A lost source: needs attention, with why.
    let lost = mk(4, "Lost body", vec![SourceRef::Body { name: "gone".into(), seen_pieces: Vec::new() }]);

    let mut routing = RoutingJob { setup, ..Default::default() };
    routing.job.toolpaths.extend([fresh, done, stale, lost]);
    let doc = solidcraft_doc::Document { routing: Some(routing), ..Default::default() };
    let mut s = crate::session_new(doc);

    let r = run(&mut s, "routing.list", json!({}));
    let tps = r["toolpaths"].as_array().unwrap();
    assert_eq!(tps.len(), 4, "the toolpaths, in cutting order");
    assert_eq!(tps[0]["id"], 1);
    assert_eq!(tps[0]["name"], "Fresh profile");
    assert_eq!(tps[0]["kind"]["type"], "profile");
    assert_eq!(tps[0]["sources"], 0);
    assert_eq!(tps[0]["state"], "never_computed");
    assert_eq!(tps[0]["why"], Value::Null);
    assert_eq!(tps[1]["id"], 2);
    assert_eq!(tps[1]["state"], "up_to_date");
    assert_eq!(tps[2]["id"], 3);
    assert_eq!(tps[2]["state"], "stale");
    assert_eq!(tps[3]["id"], 4);
    assert_eq!(tps[3]["sources"], 1);
    assert_eq!(tps[3]["state"], "needs_attention");
    let why = tps[3]["why"].as_str().unwrap_or_else(|| panic!("needs_attention must say why: {}", tps[3]));
    assert!(why.contains("gone"), "why should name the lost body: {why}");

    // Reading changes nothing: the list is the same call after call.
    let r2 = run(&mut s, "routing.list", json!({}));
    assert_eq!(r, r2);
}

/// The design's tools, as `routing.list` reports them.
fn tools(s: &mut Session) -> Vec<Value> {
    run(s, "routing.list", json!({}))["tools"].as_array().cloned().unwrap_or_default()
}

/// A library command run on `dir`, refused as bad parameters, with the design and the folder
/// unchanged after.
fn refuse_in(s: &mut Session, f: fn(&mut Session, &Value, &std::path::Path) -> crate::Result<Value>, p: Value, dir: &std::path::Path) {
    let before = s.doc.to_json();
    let files = folder_files(dir);
    match f(s, &p, dir) {
        Err(crate::EngineError::BadParams { .. }) => {}
        other => panic!("{p} should be refused as bad parameters: {other:?}"),
    }
    assert_eq!(s.doc.to_json(), before, "{p} changed the design");
    assert_eq!(folder_files(dir), files, "{p} changed the tool library folder");
}

/// Every file in `dir` with its bytes, sorted.
fn folder_files(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap_or_default()))
            .collect(),
        Err(_) => Vec::new(),
    };
    out.sort();
    out
}

fn read_library(dir: &std::path::Path, name: &str) -> Library {
    let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
    Library::parse(&text).unwrap()
}

#[test]
fn a_new_tool_takes_defaults_a_free_name_and_the_next_number() {
    let mut s = crate::session();
    let r = run(&mut s, "routing.tool.add", json!({}));
    assert_eq!(r["tool"], "new-tool");
    let t = &r["tools"][0];
    assert_eq!(t["name"], "New tool");
    assert_eq!(t["kind"], "end_mill");
    // The model's default cutter, 1/4 in, and the model's default cutting data.
    assert_eq!(t["diameter"], 6.35);
    assert_eq!(t["flutes"], 2);
    assert_eq!(t["numbers"], json!([{"machine": "", "number": 1}]));
    assert_eq!(t["cutting"][0]["feed"], 1000.0);
    assert_eq!(t["cutting"][0]["plunge_feed"], 300.0);
    assert_eq!(t["cutting"][0]["rpm"], 18000.0);

    let r = run(&mut s, "routing.tool.add", json!({"diameter": 3.175, "flutes": 1, "kind": "ball_nose"}));
    assert_eq!(r["tool"], "new-tool-2");
    let t = &r["tools"][1];
    assert_eq!(t["name"], "New tool 2");
    assert_eq!(t["kind"], "ball_nose");
    assert_eq!(t["diameter"], 3.175);
    assert_eq!(t["numbers"][0]["number"], 2, "the number after the highest");

    // A new laser starts at full power in one pass.
    let r = run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.08, "feed": 600.0}));
    assert_eq!(r["tools"][2]["cutting"][0]["power_pct"], 100.0);
    assert_eq!(r["tools"][2]["cutting"][0]["passes"], 1);

    // Each add is one undo step.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(tools(&mut s).len(), 2);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(tools(&mut s).is_empty());
}

#[test]
fn cutting_data_is_the_job_materials_on_the_job_machine() {
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"material_name": "MDF"}));
    run(&mut s, "routing.machine_setup", json!({"machine_name": "Router"}));
    let r = run(&mut s, "routing.tool.add", json!({"name": "Bit", "feed": 1500.0, "pass_depth": 3.0}));
    let t = &r["tools"][0];
    assert_eq!(
        t["cutting"],
        json!([{
            "material": "MDF", "machine": "Router", "pass_depth": 3.0, "stepover": 0.4, "rpm": 18000.0, "feed": 1500.0,
            "plunge_feed": 300.0, "power_pct": 0.0, "passes": 0, "air_assist": false
        }])
    );
    assert_eq!(t["numbers"], json!([{"machine": "Router", "number": 1}]));

    // Another material: its own entry, made from what the tool reads for it now (the MDF entry,
    // the only one), so the field given is the only one that differs; MDF's stays.
    run(&mut s, "routing.job_setup", json!({"material_name": "Oak"}));
    let r = run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "feed": 900.0}));
    let cutting = r["tools"][0]["cutting"].as_array().unwrap().clone();
    assert_eq!(cutting.len(), 2);
    assert_eq!(cutting[0]["material"], "MDF");
    assert_eq!(cutting[0]["feed"], 1500.0);
    assert_eq!(cutting[1]["material"], "Oak");
    assert_eq!(cutting[1]["machine"], "Router");
    assert_eq!(cutting[1]["feed"], 900.0);
    assert_eq!(cutting[1]["pass_depth"], 3.0, "taken from what the tool read for Oak before");

    // The material in another case is the same material: the entry is edited, not doubled.
    run(&mut s, "routing.job_setup", json!({"material_name": "oak"}));
    let r = run(&mut s, "routing.tool.edit", json!({"tool": "bit", "rpm": 16000.0}));
    assert_eq!(r["tools"][0]["cutting"].as_array().map(Vec::len), Some(2));
    assert_eq!(r["tools"][0]["cutting"][1]["rpm"], 16000.0);

    // A size is the tool's, whatever the material.
    let r = run(&mut s, "routing.tool.edit", json!({"tool": "T1", "diameter": 6.0, "notes": "spiral upcut"}));
    assert_eq!(r["tool"], "bit");
    assert_eq!(r["tools"][0]["diameter"], 6.0);
    assert_eq!(r["tools"][0]["notes"], "spiral upcut");
}

#[test]
fn tool_edits_that_break_a_rule_are_refused_and_change_nothing() {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Flat", "number": 3}));
    run(&mut s, "routing.tool.add", json!({"name": "V", "kind": "v_bit", "diameter": 12.0, "angle_deg": 60.0}));
    for p in [
        // Another tool's name, in any case, or its number.
        json!({"tool": "V", "name": "flat"}),
        json!({"tool": "V", "number": 3}),
        json!({"tool": "V", "name": "  "}),
        // A V-bit's tip as wide as the bit.
        json!({"tool": "V", "tip_diameter": 12.0}),
        // A bull nose's corner radius past half the diameter.
        json!({"tool": "Flat", "kind": "bull_nose", "corner_radius": 3.2}),
        // A tapered ball nose's tip radius past half the diameter.
        json!({"tool": "Flat", "kind": "tapered_ball_nose", "tip_radius": 4.0}),
        // A cutter turned into a laser has no power in its cutting data.
        json!({"tool": "Flat", "kind": "laser"}),
        // No such tool, no tool, and a field the command does not know.
        json!({"tool": "Missing", "feed": 100.0}),
        json!({"tool": "T9", "feed": 100.0}),
        json!({"feed": 100.0}),
        json!({"tool": "Flat", "widht": 6.0}),
    ] {
        refuse(&mut s, "routing.tool.edit", p);
    }
    refuse(&mut s, "routing.tool.add", json!({"name": "FLAT"}));
    refuse(&mut s, "routing.tool.add", json!({"name": "Other", "number": 3}));
    refuse(&mut s, "routing.tool.add", json!({"name": "x".repeat(101)}));
    refuse(&mut s, "routing.tool.copy", json!({"tool": "Flat", "name": "V"}));
    refuse(&mut s, "routing.tool.delete", json!({"tool": "Nothing"}));
    // An edit that gives the values the tool already has changes nothing: no undo step either.
    let before = s.doc.to_json();
    run(&mut s, "routing.tool.edit", json!({"tool": "Flat", "number": 3}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_copy_is_the_same_cutter_with_its_own_name_id_and_number() {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 6.0, "feed": 1400.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Drill", "kind": "drill"}));
    let r = run(&mut s, "routing.tool.copy", json!({"tool": "Bit"}));
    assert_eq!(r["tool"], "bit-copy");
    let names: Vec<&str> = r["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["Bit", "Bit copy", "Drill"], "placed after the tool it copies");
    let copy = &r["tools"][1];
    assert_eq!(copy["diameter"], 6.0);
    assert_eq!(copy["cutting"][0]["feed"], 1400.0);
    assert_eq!(copy["numbers"][0]["number"], 3, "the next free number");
    let r = run(&mut s, "routing.tool.copy", json!({"tool": "bit"}));
    assert_eq!(r["tools"][1]["name"], "Bit copy 2", "a copy's name is free too");
    let r = run(&mut s, "routing.tool.copy", json!({"tool": "Drill", "name": "Drill 2"}));
    assert_eq!(r["tool"], "drill-2");

    // Delete takes the tool out; undo puts it back where it was.
    let before = tools(&mut s);
    let names: Vec<&str> = before.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["Bit", "Bit copy 2", "Bit copy", "Drill", "Drill 2"]);
    let r = run(&mut s, "routing.tool.delete", json!({"tool": "Bit copy"}));
    assert_eq!(r["tool"], Value::Null);
    assert_eq!(r["tools"].as_array().map(Vec::len), Some(4));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(tools(&mut s), before);
}

#[test]
fn hostile_tool_params_never_panic() {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Bit"}));
    let fields = [
        json!({"name": 5}),
        json!({"name": ["Bit"]}),
        json!({"notes": true}),
        json!({"notes": "n".repeat(4001)}),
        json!({"kind": "router"}),
        json!({"kind": 1}),
        json!({"units": "cm"}),
        json!({"diameter": 0}),
        json!({"diameter": -6}),
        json!({"diameter": "6"}),
        json!({"diameter": 1e308}),
        json!({"angle_deg": 0}),
        json!({"angle_deg": 180}),
        json!({"tip_diameter": -1}),
        json!({"tip_radius": "r"}),
        json!({"corner_radius": -0.5}),
        json!({"flutes": 0}),
        json!({"flutes": 2.5}),
        json!({"flutes": 65}),
        json!({"flutes": -1}),
        json!({"flute_length": -1}),
        json!({"number": 0}),
        json!({"number": 10000}),
        json!({"number": 1.5}),
        json!({"number": "T1"}),
        json!({"pass_depth": 0}),
        json!({"stepover": 0}),
        json!({"stepover": 1.01}),
        json!({"rpm": -1}),
        json!({"feed": 0}),
        json!({"plunge_feed": "fast"}),
        json!({"power_pct": 0}),
        json!({"power_pct": 101}),
        json!({"passes": 0}),
        json!({"passes": 101}),
        json!({"air_assist": "on"}),
        json!({"tool": "Bit"}),
    ];
    for p in &fields {
        refuse(&mut s, "routing.tool.add", p.clone());
        let mut edit = p.clone();
        if let Some(o) = edit.as_object_mut() {
            o.entry("tool").or_insert(json!("Bit"));
        }
        if p.get("tool").is_none() {
            refuse(&mut s, "routing.tool.edit", edit);
        }
    }
    for p in
        [json!({}), json!({"tool": 1}), json!({"tool": ""}), json!({"tool": null}), json!({"tool": "Bit", "name": 2}), json!({"tool": "Bit", "x": 1})]
    {
        refuse(&mut s, "routing.tool.copy", p.clone());
        if p.get("name").is_none() && p.get("x").is_none() {
            refuse(&mut s, "routing.tool.delete", p);
        }
    }
    // Not an object at all: nothing to read, so nothing is written either way.
    for p in [json!([1, 2]), json!("add"), json!(null), json!(7)] {
        for id in ["routing.tool.edit", "routing.tool.copy", "routing.tool.delete"] {
            refuse(&mut s, id, p.clone());
        }
        let _ = s.execute("routing.tool.add", &p);
    }
}

#[test]
fn a_new_library_starts_from_the_starter_set_and_the_design_takes_its_tools() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let r = libraries::new_in(&mut s, &json!({"name": "Shop"}), dir.path()).unwrap();
    let count = starter().tools().count();
    assert_eq!(r["library"], "Shop");
    assert_eq!(r["tools"], count);
    assert_eq!(r["kept"], 0);
    assert_eq!(read_library(dir.path(), "Shop"), starter(), "the file holds the starter set, read back unchanged");
    let list = run(&mut s, "routing.list", json!({}));
    assert_eq!(list["library"], "Shop");
    assert_eq!(list["tools"].as_array().map(Vec::len), Some(count));
    assert_eq!(s.doc.routing.as_ref().unwrap().setup.library.as_deref(), Some("Shop"));
    // The design's copy is the library's tools exactly, in its order.
    let lib_tools: Vec<_> = starter().tools().map(|(_, t)| t.clone()).collect();
    assert_eq!(s.doc.routing.as_ref().unwrap().tools.tools, lib_tools);

    // (The undo step is the session's, taken when the command runs through `execute`, as for every
    // design edit: these calls run the command on a temporary folder directly.)
    let mut s = crate::session();

    // An empty one, on request; a name the folder already has is refused.
    let r = libraries::new_in(&mut s, &json!({"name": "Blank", "starter": false}), dir.path()).unwrap();
    assert_eq!(r["tools"], 0);
    refuse_in(&mut s, libraries::new_in, json!({"name": "Shop"}), dir.path());
    refuse_in(&mut s, libraries::new_in, json!({"name": "shop.json"}), dir.path());

    let listed = libraries::list_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!(listed["libraries"], json!([{"name": "Blank", "tools": 0, "error": null}, {"name": "Shop", "tools": count, "error": null}]));
    assert_eq!(listed["design_library"], "Blank");
}

#[test]
fn open_and_save_carry_tools_between_the_design_and_its_library() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    libraries::new_in(&mut s, &json!({"name": "Shop"}), dir.path()).unwrap();
    let first = starter().tools().next().map(|(g, t)| (g.name.clone(), t.clone())).unwrap();
    // A design tool of its own, and an edit to a library tool, in the design only.
    run(&mut s, "routing.tool.add", json!({"name": "My bit", "number": 90}));
    run(&mut s, "routing.tool.edit", json!({"tool": first.1.id, "notes": "resharpened"}));
    assert_eq!(read_library(dir.path(), "Shop"), starter(), "tool edits change the design, never the file");

    let before = s.doc.to_json();
    let r = libraries::save_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!(s.doc.to_json(), before, "a save leaves the design as it is");
    assert_eq!(r["added"], 1);
    assert_eq!(r["updated"], starter().tools().count());
    assert_eq!(r["tools"], starter().tools().count() + 1);
    let lib = read_library(dir.path(), "Shop");
    // The edited tool is replaced where it stood, in its group; the new one is in "My tools".
    let (group, t) = lib.tools().find(|(_, t)| t.id == first.1.id).unwrap();
    assert_eq!(group.name, first.0);
    assert_eq!(t.notes, "resharpened");
    let (group, t) = lib.tools().find(|(_, t)| t.name == "My bit").unwrap();
    assert_eq!(group.name, "My tools");
    assert_eq!(t.number_on(""), Some(90));
    assert_eq!(lib.materials, starter().materials, "the library's materials stay");

    // A fresh design opens it: every tool, the edit and the design's own tool included.
    let mut fresh = crate::session();
    let r = libraries::open_in(&mut fresh, &json!({"name": "Shop"}), dir.path()).unwrap();
    assert_eq!(r["tools"], starter().tools().count() + 1);
    assert_eq!(fresh.doc.routing.as_ref().unwrap().tools.find(&first.1.id, "").map(|t| t.notes.as_str()), Some("resharpened"));

    // Opening a library keeps the design's tools it does not hold, and replaces those it does.
    let mut mine = crate::session();
    run(&mut mine, "routing.tool.add", json!({"name": "Only mine"}));
    libraries::new_in(&mut mine, &json!({"name": "Other", "starter": false}), dir.path()).unwrap();
    let r = libraries::open_in(&mut mine, &json!({"name": "Shop"}), dir.path()).unwrap();
    assert_eq!(r["kept"], 1);
    assert!(tools(&mut mine).iter().any(|t| t["name"] == "Only mine"));
    // With no name, open re-reads the design's own library.
    let r = libraries::open_in(&mut mine, &json!({}), dir.path()).unwrap();
    assert_eq!(r["library"], "Shop");

    // Save under a new name makes that library.
    let r = libraries::save_in(&mut mine, &json!({"name": "Copy"}), dir.path()).unwrap();
    assert_eq!(r["added"], r["tools"]);
    assert!(dir.path().join("Copy.json").is_file());
}

#[test]
fn library_refusals_name_the_problem_and_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    // Nothing to open or save yet.
    refuse_in(&mut s, libraries::open_in, json!({}), dir.path());
    refuse_in(&mut s, libraries::open_in, json!({"name": "Missing"}), dir.path());
    refuse_in(&mut s, libraries::save_in, json!({"name": "Shop"}), dir.path());
    // Names that are no file name in the folder.
    for name in ["", "  ", "../Shop", "a/b", "a\\b", ".hidden", "trailing.", "CON", "nul", "x:y", "tab\there", &"n".repeat(65)] {
        refuse_in(&mut s, libraries::new_in, json!({"name": name}), dir.path());
        refuse_in(&mut s, libraries::open_in, json!({"name": name}), dir.path());
    }
    for p in [json!({}), json!({"name": 5}), json!({"name": "Shop", "starter": "yes"}), json!({"name": "Shop", "tools": []})] {
        refuse_in(&mut s, libraries::new_in, p, dir.path());
    }
    refuse_in(&mut s, libraries::list_in, json!({"bogus": 1}), dir.path());
    refuse_in(&mut s, libraries::save_in, json!({"name": ["Shop"]}), dir.path());
    assert!(s.doc.routing.is_none());

    // A broken file in the folder is reported by list and refused by open, never taken in part.
    std::fs::write(dir.path().join("Broken.json"), "{\"groups\": [{\"tools\": [{\"id\": \"a\", \"name\": \"\"}]}]}").unwrap();
    std::fs::write(dir.path().join("Garbage.json"), "not json").unwrap();
    std::fs::write(dir.path().join("Future.json"), "{\"version\": 99}").unwrap();
    for name in ["Broken", "Garbage", "Future"] {
        refuse_in(&mut s, libraries::open_in, json!({"name": name}), dir.path());
    }
    let listed = libraries::list_in(&mut s, &json!({}), dir.path()).unwrap();
    let rows = listed["libraries"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r["tools"].is_null() && r["error"].is_string()), "{listed}");
    // A save onto a broken file never overwrites it.
    run(&mut s, "routing.tool.add", json!({}));
    refuse_in(&mut s, libraries::save_in, json!({"name": "Garbage"}), dir.path());
}

#[test]
fn import_copies_a_library_file_into_the_folder_once() {
    let folder = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere.path().join("bits.json");
    std::fs::write(&file, starter().to_text()).unwrap();
    let path = file.to_string_lossy().into_owned();

    let mut s = crate::session();
    let r = libraries::import_in(&mut s, &json!({"path": path}), folder.path()).unwrap();
    assert_eq!(r["library"], "bits", "named after the file");
    assert_eq!(read_library(folder.path(), "bits"), starter());
    assert_eq!(s.doc.routing.as_ref().unwrap().setup.library.as_deref(), Some("bits"));
    // The same library again is used as it is.
    let r = libraries::import_in(&mut s, &json!({"path": path}), folder.path()).unwrap();
    assert_eq!(r["tools"], starter().tools().count());
    // Under another name, a second copy.
    libraries::import_in(&mut s, &json!({"path": path, "name": "Shop bits"}), folder.path()).unwrap();
    assert!(folder.path().join("Shop bits.json").is_file());

    // A different library under a name the folder has is refused; the folder's copy stays.
    std::fs::write(&file, Library::default().to_text()).unwrap();
    refuse_in(&mut s, libraries::import_in, json!({"path": path}), folder.path());
    // Not a JSON tool library, not readable, or broken.
    let vtdb = elsewhere.path().join("tools.vtdb");
    std::fs::write(&vtdb, b"SQLite format 3\0").unwrap();
    let garbage = elsewhere.path().join("garbage.json");
    std::fs::write(&garbage, b"\xff\xfe not text").unwrap();
    let nameless = elsewhere.path().join("nameless.json");
    std::fs::write(&nameless, "{\"groups\": [{\"tools\": [{\"id\": \"a\", \"name\": \"\"}]}]}").unwrap();
    for p in [
        json!({"path": vtdb.to_string_lossy()}),
        json!({"path": garbage.to_string_lossy()}),
        json!({"path": nameless.to_string_lossy()}),
        json!({"path": elsewhere.path().join("missing.json").to_string_lossy()}),
        json!({"path": ""}),
        json!({"path": 5}),
        json!({}),
        json!({"path": path, "name": "../up"}),
        json!({"path": path, "bogus": true}),
    ] {
        refuse_in(&mut s, libraries::import_in, p, folder.path());
    }
}

#[test]
fn library_commands_are_in_the_file_group_and_tool_commands_in_none() {
    for id in ["routing.library.open", "routing.library.save", "routing.library.new", "routing.library.import", "routing.library.list"] {
        assert_eq!(solidcraft_engine::plugin::command_group(id), Some("file"), "{id}");
    }
    for id in ["routing.tool.add", "routing.tool.edit", "routing.tool.copy", "routing.tool.delete", "routing.list"] {
        assert_eq!(solidcraft_engine::plugin::command_group(id), None, "{id}");
    }
}

/// Review P4.2, finding 1: two tools sharing a number on one machine would be one tool to the
/// machine, so no library brings a clash into a design and no save writes one into a library.
#[test]
fn a_library_never_brings_or_takes_a_tool_number_clash() {
    let dir = tempfile::tempdir().unwrap();
    let lib = starter();
    let machine = lib.machines.first().cloned().unwrap();
    let (taken_by, number) = lib.tools().find_map(|(_, t)| t.number_on(&machine).map(|n| (t.name.clone(), n))).unwrap();
    std::fs::write(dir.path().join("Shop.json"), lib.to_text()).unwrap();

    // A design on that machine whose own tool holds the number: opening the library is refused,
    // naming the number, the machine and both tools; nothing is renumbered.
    let mut s = crate::session();
    run(&mut s, "routing.machine_setup", json!({"machine_name": machine.to_uppercase()}));
    run(&mut s, "routing.tool.add", json!({"name": "My own bit", "number": number}));
    let before = s.doc.to_json();
    let err = libraries::open_in(&mut s, &json!({"name": "Shop"}), dir.path()).unwrap_err().to_string();
    assert!(err.contains(&format!("T{number}")) && err.contains("My own bit") && err.contains(&taken_by), "{err}");
    assert_eq!(s.doc.to_json(), before);
    // New and import refuse before writing any file.
    refuse_in(&mut s, libraries::new_in, json!({"name": "Fresh"}), dir.path());
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere.path().join("bits.json");
    std::fs::write(&file, lib.to_text()).unwrap();
    refuse_in(&mut s, libraries::import_in, json!({"path": file.to_string_lossy()}), dir.path());

    // Saving the design into the library would put two tools at that number in it: refused, the
    // file left as it was.
    refuse_in(&mut s, libraries::save_in, json!({"name": "Shop"}), dir.path());
    assert_eq!(read_library(dir.path(), "Shop"), lib);

    // Another number: no clash, and the library comes in.
    run(&mut s, "routing.tool.edit", json!({"tool": "My own bit", "number": 9000}));
    let r = libraries::open_in(&mut s, &json!({"name": "Shop"}), dir.path()).unwrap();
    assert_eq!(r["kept"], 1);

    // A library file that clashes within itself is refused too.
    let mut twice = lib.clone();
    let first = twice.groups[0].tools[0].clone();
    let mut second = twice.groups[0].tools[1].clone();
    second.numbers = first.numbers.clone();
    twice.groups[0].tools[1] = second;
    std::fs::write(dir.path().join("Twice.json"), twice.to_text()).unwrap();
    refuse_in(&mut crate::session(), libraries::open_in, json!({"name": "Twice"}), dir.path());
}

#[test]
fn tool_numbers_stay_in_range_and_refusals_name_few_tools() {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Last", "number": 9999}));
    // Past 9999 the lowest free number is taken (review P4.2, nit 1).
    let r = run(&mut s, "routing.tool.add", json!({}));
    assert_eq!(r["tools"][1]["numbers"][0]["number"], 1);
    let r = run(&mut s, "routing.tool.copy", json!({"tool": "Last"}));
    assert_eq!(r["tools"][1]["numbers"][0]["number"], 2);
    for k in 0..25 {
        run(&mut s, "routing.tool.add", json!({"name": format!("Bit {k}")}));
    }
    // A refusal lists the first 20 names and counts the rest (review P4.2, nit 2).
    let err = s.execute("routing.tool.edit", &json!({"tool": "Missing", "feed": 1.0})).unwrap_err().to_string();
    assert!(err.contains("and 8 more"), "{err}");
}

#[test]
fn stray_files_never_stop_the_libraries_being_listed() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    libraries::new_in(&mut s, &json!({"name": "Shop"}), dir.path()).unwrap();
    // More stray files than libraries are listed (review P4.2, nit 4).
    for k in 0..300 {
        std::fs::write(dir.path().join(format!("note {k}.txt")), "x").unwrap();
    }
    let listed = libraries::list_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!(listed["libraries"].as_array().map(Vec::len), Some(1), "{listed}");
    // A library that can't be read is never overwritten by an import, and the refusal says why
    // (review P4.2, nit 6).
    std::fs::write(dir.path().join("Broken.json"), "not json").unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere.path().join("Broken.json");
    std::fs::write(&file, starter().to_text()).unwrap();
    let err = libraries::import_in(&mut s, &json!({"path": file.to_string_lossy()}), dir.path()).unwrap_err().to_string();
    assert!(err.contains("can't be read"), "{err}");
    assert_eq!(std::fs::read_to_string(dir.path().join("Broken.json")).unwrap(), "not json");
}
