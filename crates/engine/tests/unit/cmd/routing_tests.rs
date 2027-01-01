//! `routing.*`: the Job Setup and CNC Setup read or written with the same call, the toolpath
//! list with the state its sources leave it in, the design's tools, and the tool libraries they
//! come from. A refused call leaves the design exactly what it was; a write is one undo step, taken
//! by the session like every other design edit. The tool library tests run on a temporary folder
//! (`libraries::*_in`), never the user's.

use serde_json::{Value, json};
use solidcraft_feature_routing::starter_ids::{machine as starter_machine, material as starter_material, tool as starter_tool};
use std::sync::Arc;

use solidcraft_doc::routing::{MAX_TOOLPATHS, RoutingJob};
use solidcraft_doc::routing_fingerprint::fingerprint;
use solidcraft_engine_app::routing_libraries as libraries;
use solidcraft_engine_app::routing_machines as machines;
use solidcraft_engine_app::routing_materials as materials;
use solidcraft_feature_routing::{CanvasId, Kind, LibTool, Library, Number, ProfileParams, Setup, SourceRef, ToolpathDef, ToolpathId, starter};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// Refused as bad parameters, and the design is byte-identical after: every value the model's own
/// checks hold, the way the design's load runs them.
fn refuse(s: &mut Session, id: &str, p: Value) -> String {
    let before = s.doc.to_json();
    let why = match s.execute(id, &p) {
        Err(e @ crate::EngineError::BadParams { .. }) => e.to_string(),
        other => panic!("{id} {p} should be refused as bad parameters: {other:?}"),
    };
    assert_eq!(s.doc.to_json(), before, "{id} {p} changed the design");
    why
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

/// A plugin's form may only read, so `routing.list` gives what the two setup commands do.
#[test]
fn list_gives_the_jobs_material_and_machine() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let list = run(&mut s, "routing.list", json!({}));
    for key in ["material_name", "material", "machine_name"] {
        assert_eq!(list.get(key), Some(&Value::Null), "{key}");
    }
    run(&mut s, "routing.job_setup", json!({"material_name": "MDF"}));
    // The machine half goes through the calls that take a folder: a design's machine link reads the
    // machine library, and the tests must never touch the user's folder.
    setup_in(&mut s, json!({"machine_name": "Router 1"}), dir.path());
    let list = list_at(&mut s, dir.path());
    let job = run(&mut s, "routing.job_setup", json!({}));
    assert_eq!((&list["material_name"], &list["material"]), (&job["material_name"], &job["material"]));
    assert_eq!(list["material"]["name"], "MDF", "the database's entry, not only the name");
    assert_eq!(list["machine_name"], "Router 1");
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

    // machine_name, the same rules as the Job Setup's material_name. The name half goes through the
    // call that takes a folder: naming a machine reads the machine library, and the tests must
    // never touch the user's folder.
    let dir = tempfile::tempdir().unwrap();
    setup_in(&mut s, json!({"machine_name": "Router 1"}), dir.path());
    let r = setup_in(&mut s, json!({"safe_z": 12.0}), dir.path());
    assert_eq!(r["machine_name"], "Router 1", "the name not given must survive");
    assert_eq!(r["machine"]["safe_z"], 12.0);
    let r = setup_in(&mut s, json!({"machine_name": ""}), dir.path());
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
    // The names belong to the setups, not to the job or the machine. On a blank design a name alone
    // must not invent a Job Setup — one would get an export past its Job Setup check, on stock
    // nobody set.
    let r = run(&mut s, "routing.job_setup", json!({"material_name": "MDF"}));
    assert_eq!(r["job"], Value::Null, "a name alone invents no Job Setup");
    assert_eq!(r["material_name"], "MDF");
    let setup = s.doc.routing.as_ref().unwrap().setup.clone();
    assert!(setup.job.is_none(), "the design holds no Job Setup after a name-only write");
    assert_eq!(setup.material_name.as_deref(), Some("MDF"));

    // The same rule for the machine name — through the call that takes a folder, since naming a
    // machine reads the machine library and the tests must never touch the user's folder.
    let dir = tempfile::tempdir().unwrap();
    let r = setup_in(&mut s, json!({"machine_name": "Router 1"}), dir.path());
    assert_eq!(r["machine"], Value::Null, "a name alone invents no CNC Setup");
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
    // The read-or-write shape would let a typo read as a successful write. Refused at every check
    // level, naming the field and the fields there are.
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
    // 1e308 is a number; the refusal must say it is out of range, not that it is not a number.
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
        // The removed summary toggle: an older script that still sends it is told.
        json!({"summary": true}),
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
        copies: None,
        enabled: true,
        side: Default::default(),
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
    done.inputs = Some(fingerprint(&solidcraft_doc::ModelState::default(), &[], &setup, &done).unwrap());
    // Stale: its fingerprint was taken from a setup this design no longer holds.
    let mut stale = mk(3, "Stale profile", vec![]);
    let other = Setup { material_name: Some("Ply".into()), ..Default::default() };
    stale.inputs = Some(fingerprint(&solidcraft_doc::ModelState::default(), &[], &other, &stale).unwrap());
    // A lost source: needs attention, with why.
    let lost = mk(4, "Lost body", vec![SourceRef::Body { name: "gone".into(), seen_pieces: Vec::new(), picked_as: None }]);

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
    // The file's hidden id is SolidCraft's own, given when it writes the file: the tests compare
    // what the library holds.
    Library { id: String::new(), ..read_library_with_id(dir, name) }
}

fn read_library_with_id(dir: &std::path::Path, name: &str) -> Library {
    let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
    Library::parse(&text).unwrap()
}

#[test]
fn a_new_tool_takes_defaults_a_free_name_and_the_next_number() {
    let mut s = crate::session();
    let r = run(&mut s, "routing.tool.add", json!({}));
    // A new tool's id is a hidden GUID, not made from its name.
    let first = r["tool"].as_str().unwrap().to_string();
    // "tool" can't turn up by chance: the GUIDs' letters leave out o and l.
    assert!(first.len() == 26 && !first.contains("tool"), "{first}");
    let t = &r["tools"][0];
    assert_eq!(t["id"], first.as_str());
    assert_eq!(t["name"], "New tool");
    assert_eq!(t["kind"], "end_mill");
    // The model's default cutter, 1/4 in, with no cutting data: none was given.
    assert_eq!(t["diameter"], 6.35);
    assert_eq!(t["flutes"], 2);
    assert_eq!(t["numbers"], json!([{"machine": "", "number": 1}]));
    assert_eq!(t["cutting"], json!([]));

    let r = run(&mut s, "routing.tool.add", json!({"diameter": 3.175, "flutes": 1, "kind": "ball_nose"}));
    assert!(r["tool"].as_str().is_some_and(|id| id != first && id.len() == 26), "its own id");
    let t = &r["tools"][1];
    assert_eq!(t["name"], "New tool 2");
    assert_eq!(t["kind"], "ball_nose");
    assert_eq!(t["diameter"], 3.175);
    assert_eq!(t["numbers"][0]["number"], 2, "the number after the highest");

    // A new laser given a speed alone starts at full power in one pass.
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
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"material_name": "MDF"}));
    // Through the call that takes a folder: naming the job's machine reads the machine library.
    setup_in(&mut s, json!({"machine_name": "Router"}), dir.path());
    let r = run(&mut s, "routing.tool.add", json!({"name": "Bit", "feed": 1500.0, "pass_depth": 3.0, "plunge_feed": 300.0, "rpm": 18000.0}));
    let bit = r["tool"].clone();
    let t = &r["tools"][0];
    // The material the library knows by its hidden id; the machine is one it does not hold.
    let mdf = s.doc.routing.as_ref().and_then(|j| j.setup.material.as_ref()).map(|m| m.material.id.clone()).unwrap();
    assert_eq!(
        t["cutting"],
        json!([{
            "material": "MDF", "material_id": mdf, "machine": "Router", "pass_depth": 3.0, "stepover": 0.4, "rpm": 18000.0, "feed": 1500.0,
            "plunge_feed": 300.0, "power_pct": 0.0, "passes": 0, "air_assist": false
        }])
    );
    assert_eq!(t["numbers"], json!([{"machine": "Router", "number": 1}]));

    // Another material: its own entry, whole. One field alone is refused: the rest would be MDF's.
    run(&mut s, "routing.job_setup", json!({"material_name": "Oak"}));
    let why = refuse(&mut s, "routing.tool.edit", json!({"tool": "Bit", "feed": 900.0}));
    assert!(why.contains("Oak") && why.contains("`pass_depth`, `rpm`, `plunge_feed`"), "{why}");
    let r = run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "feed": 900.0, "plunge_feed": 250.0, "rpm": 17000.0, "pass_depth": 2.0}));
    let cutting = r["tools"][0]["cutting"].as_array().unwrap().clone();
    assert_eq!(cutting.len(), 2);
    assert_eq!(cutting[0]["material"], "MDF");
    assert_eq!(cutting[0]["feed"], 1500.0);
    assert_eq!(cutting[1]["material"], "Oak");
    assert_eq!(cutting[1]["machine"], "Router");
    assert_eq!(cutting[1]["feed"], 900.0);
    assert_eq!(cutting[1]["pass_depth"], 2.0);

    // The material in another case is the same material: the entry is edited, not doubled.
    run(&mut s, "routing.job_setup", json!({"material_name": "oak"}));
    let r = run(&mut s, "routing.tool.edit", json!({"tool": "bit", "rpm": 16000.0}));
    assert_eq!(r["tools"][0]["cutting"].as_array().map(Vec::len), Some(2));
    assert_eq!(r["tools"][0]["cutting"][1]["rpm"], 16000.0);

    // A size is the tool's, whatever the material.
    let r = run(&mut s, "routing.tool.edit", json!({"tool": "T1", "diameter": 6.0, "notes": "spiral upcut"}));
    assert_eq!(r["tool"], bit);
    assert_eq!(r["tools"][0]["diameter"], 6.0);
    assert_eq!(r["tools"][0]["notes"], "spiral upcut");
}

#[test]
fn tool_edits_that_break_a_rule_are_refused_and_change_nothing() {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Flat", "number": 3, "feed": 1000.0}));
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

/// Both ends of the stepover a tool takes are ones a pocket takes too, and a refusal names the
/// range.
#[test]
fn a_tool_at_either_stepover_limit_cuts_a_pocket() {
    let (mut s, sketch) = routed_session();
    for (name, stepover) in [("Fine", 0.05), ("Wide", 0.95)] {
        run(&mut s, "routing.tool.add", json!({"name": name, "diameter": 6.0, "stepover": stepover}));
        run(&mut s, "routing.toolpath.pocket", json!({"tool": name, "sources": all_profiles(sketch), "depth": 2.0}));
    }
    for stepover in [0.02, 1.0] {
        let e = s.execute("routing.tool.edit", &json!({"tool": "Wide", "stepover": stepover})).unwrap_err().to_string();
        assert!(e.contains("0.05 to 0.95"), "{e}");
    }
}

#[test]
fn a_copy_is_the_same_cutter_with_its_own_name_id_and_number() {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 6.0, "feed": 1400.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Drill", "kind": "drill"}));
    let r = run(&mut s, "routing.tool.copy", json!({"tool": "Bit"}));
    assert_eq!(r["tool"], r["tools"][1]["id"], "the copy's own id");
    assert_ne!(r["tools"][1]["id"], r["tools"][0]["id"]);
    let names: Vec<&str> = r["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["Bit", "Bit copy", "Drill"], "placed after the tool it copies");
    let copy = &r["tools"][1];
    assert_eq!(copy["diameter"], 6.0);
    assert_eq!(copy["cutting"][0]["feed"], 1400.0);
    assert_eq!(copy["numbers"][0]["number"], 3, "the next free number");
    let r = run(&mut s, "routing.tool.copy", json!({"tool": "bit"}));
    assert_eq!(r["tools"][1]["name"], "Bit copy 2", "a copy's name is free too");
    let r = run(&mut s, "routing.tool.copy", json!({"tool": "Drill", "name": "Drill 2"}));
    let copied = r["tools"].as_array().unwrap().iter().find(|t| t["name"] == "Drill 2").unwrap()["id"].clone();
    assert_eq!(r["tool"], copied);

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
        json!({"stepover": 0.049}),
        json!({"stepover": 0.96}),
        json!({"stepover": 1.0}),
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

/// A plugin's form may only read, so a library's tools can be had without opening it.
#[test]
fn list_gives_the_tools_of_a_library_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    assert_eq!(libraries::list_in(&mut s, &json!({}), dir.path()).unwrap()["library_tools"], Value::Null, "none asked for");
    // The folder was there already, so it isn't given the starter set: a library of its own.
    std::fs::write(dir.path().join("Starter tools.json"), starter().to_text()).unwrap();
    let listed = libraries::list_in(&mut s, &json!({"library": " starter tools "}), dir.path()).unwrap();
    let tools = listed["library_tools"].as_array().unwrap();
    assert_eq!(tools.len(), starter().tools().count());
    assert!(s.doc.routing.is_none(), "the design is unchanged");
    // As `routing.list` gives them once the library is open.
    libraries::open_in(&mut s, &json!({"name": "Starter tools"}), dir.path()).unwrap();
    assert_eq!(run(&mut s, "routing.list", json!({}))["tools"], listed["library_tools"]);
    // None of that name, a name that is a path, and a broken file give none.
    std::fs::write(dir.path().join("Broken.json"), "not json").unwrap();
    for name in ["Shop", "../Starter tools", "", "Broken"] {
        let listed = libraries::list_in(&mut s, &json!({"library": name}), dir.path()).unwrap();
        assert_eq!(listed["library_tools"], Value::Null, "{name}");
    }
    refuse_in(&mut s, libraries::list_in, json!({"library": 5}), dir.path());
    // A plugin, whose commands reach no folder, is given the same, and not where the folder is.
    let plugins = solidcraft_engine::io::vfs::scoped(Some(Default::default()), || {
        let list = || libraries::list_in(&mut s, &json!({"library": "Starter tools"}), dir.path());
        materials::app_files(dir.path(), "routing.library.list", list).unwrap()
    });
    assert_eq!(plugins["library_tools"].as_array().unwrap().len(), tools.len());
    assert!(!plugins.to_string().contains(&*dir.path().to_string_lossy()), "{plugins}");
}

/// The tool library folder is made with the starter set in it, as `Starter tools`, by whichever
/// library command runs first, so a new user has tools to open. Once the folder is there it is the
/// user's: the starter library is never written over, and one the user deleted stays deleted.
#[test]
fn the_folder_is_made_with_the_starter_library_and_never_written_over() {
    let count = starter().tools().count();
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("tool-libraries");
    let mut s = crate::session();
    let listed = libraries::list_in(&mut s, &json!({}), &dir).unwrap();
    assert_eq!(listed["libraries"], json!([{"name": "Starter tools", "tools": count, "error": null}]));
    assert_eq!(listed["starter_error"], Value::Null);
    assert_eq!(read_library(&dir, libraries::STARTER), starter(), "the file holds the starter set");
    let r = libraries::open_in(&mut s, &json!({"name": "Starter tools"}), &dir).unwrap();
    assert_eq!((r["library"].as_str(), r["tools"].as_u64()), (Some("Starter tools"), Some(count as u64)));

    // An edited starter library is kept as the user left it.
    let edited = Library::default();
    std::fs::write(dir.join("Starter tools.json"), edited.to_text()).unwrap();
    libraries::list_in(&mut s, &json!({}), &dir).unwrap();
    assert_eq!(read_library(&dir, libraries::STARTER), edited, "never written over");
    // A deleted one stays deleted.
    std::fs::remove_file(dir.join("Starter tools.json")).unwrap();
    let listed = libraries::list_in(&mut s, &json!({}), &dir).unwrap();
    assert_eq!(listed["libraries"], json!([]));
    assert!(!dir.join("Starter tools.json").exists());

    // Whichever command runs first makes it: Open the starter library itself, New, Import, Save.
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere.path().join("bits.json");
    std::fs::write(&file, Library::default().to_text()).unwrap();
    let first = |f: fn(&mut Session, &Value, &std::path::Path) -> crate::Result<Value>, p: Value| {
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("tool-libraries");
        let mut s = crate::session();
        run(&mut s, "routing.tool.add", json!({"name": "My bit", "number": 99}));
        f(&mut s, &p, &dir).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(read_library(&dir, libraries::STARTER), starter(), "{p}");
    };
    first(libraries::open_in, json!({"name": "Starter tools"}));
    first(libraries::new_in, json!({"name": "Shop", "starter": false}));
    first(libraries::import_in, json!({"path": file.to_string_lossy()}));
    first(libraries::save_in, json!({"name": "Shop"}));

    // A folder that can't be made (a file stands where its parent would be): the list still
    // answers, empty, and says why the starter library is missing.
    let blocked = parent.path().join("not-a-folder");
    std::fs::write(&blocked, "a file").unwrap();
    let listed = libraries::list_in(&mut s, &json!({}), &blocked.join("tool-libraries")).unwrap();
    assert_eq!(listed["libraries"], json!([]));
    let why = listed["starter_error"].as_str().unwrap_or_default();
    assert!(why.contains("the tool library folder can't be made"), "{listed}");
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
    assert_eq!((&r["added"], &r["updated"]), (&json!(1), &json!(0)));
    // The library's own of the tool edited stays, and the reply says what differs.
    let differ = json!([{"id": first.1.id, "name": first.1.name, "held_name": first.1.name, "parts": ["notes"]}]);
    assert_eq!(r["differ"], differ);
    let held = read_library(dir.path(), "Shop");
    assert_eq!(held.tools().find(|(_, t)| t.id == first.1.id).unwrap().1, &first.1);
    refuse_in(&mut s, libraries::save_in, json!({"replace": ["no such tool"]}), dir.path());
    let r = libraries::save_in(&mut s, &json!({"replace": [first.1.id]}), dir.path()).unwrap();
    assert_eq!((&r["added"], &r["updated"], r.get("differ")), (&json!(0), &json!(1), None));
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

/// A material given with no data for it would do nothing: refused, as on `routing.tool.edit`.
#[test]
fn a_tool_added_for_a_material_needs_data_for_it() {
    let mut s = crate::session();
    let why = refuse(&mut s, "routing.tool.add", json!({"name": "Bare", "material": "Aluminium"}));
    assert!(why.contains("give some of it too"), "{why}");
}

/// A tool added with no cutting data has none, so an export refuses it until it gets some: made-up
/// numbers would read as the material's own.
#[test]
fn a_tool_added_without_data_has_none_for_the_jobs_material() {
    for first in ["Aluminium", ""] {
        let (mut s, sketch) = routed_session();
        run(&mut s, "routing.job_setup", json!({"material_name": first}));
        run(&mut s, "routing.tool.add", json!({"name": "Bare", "diameter": 6.0}));
        run(&mut s, "routing.toolpath.pocket", json!({"name": "P", "tool": "Bare", "sources": all_profiles(sketch), "depth": 2.0}));
        // A job that named no material when the tool was added gets one now.
        run(&mut s, "routing.job_setup", json!({"material_name": "Aluminium"}));
        let list = run(&mut s, "routing.list", json!({}));
        let path = list["toolpaths"].as_array().unwrap().iter().find(|t| t["name"] == "P").unwrap().clone();
        assert_eq!((&path["cutting_data"], &path["cutting_note"]), (&json!("missing"), &json!("Bare has no cutting data for Aluminium")), "{first}");
    }
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"material_name": "Aluminium"}));
    let why = refuse(&mut s, "routing.tool.add", json!({"name": "Part", "feed": 400.0}));
    assert!(why.contains("Aluminium") && why.contains("`pass_depth`, `rpm`, `plunge_feed`"), "{why}");
}

/// `material` writes another material's data than the job's, on the job's machine, under any of its
/// names; its first data is given whole, as the job's is.
#[test]
fn a_tools_data_is_written_for_the_material_the_call_names() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"}));
    // Through the call that takes a folder: naming the job's machine reads the machine library, and
    // a "Shop" on the machine that runs the tests must not link to a "Shop" in the user's own list.
    setup_in(&mut s, json!({"machine_name": "Shop"}), dir.path());
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 6.0, "feed": 1500.0, "pass_depth": 1.5, "plunge_feed": 300.0, "rpm": 18000.0}));
    let whole = json!({"tool": "Bit", "material": "Aluminum", "feed": 400.0, "plunge_feed": 100.0, "rpm": 18000.0, "pass_depth": 0.5});
    let r = run(&mut s, "routing.tool.edit", whole);
    let cutting = &r["tools"][0]["cutting"];
    assert_eq!(cutting.as_array().unwrap().len(), 2, "{cutting}");
    assert_eq!((&cutting[0]["feed"], &cutting[1]["feed"]), (&json!(1500.0), &json!(400.0)), "the job's data stays");
    assert_eq!((&cutting[1]["material"], &cutting[1]["machine"]), (&json!("Aluminum"), &json!("Shop")));
    // Another of its names finds the same entry.
    let r = run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "material": "aluminium", "feed": 450.0}));
    assert_eq!((r["tools"][0]["cutting"].as_array().unwrap().len(), &r["tools"][0]["cutting"][1]["feed"]), (2, &json!(450.0)));
    assert_eq!(s.doc.routing.as_ref().unwrap().setup.material_name.as_deref(), Some("MDF"), "the job's material stays");

    let before = s.doc.to_json();
    for p in [
        json!({"tool": "Bit", "material": "ABS", "feed": 400.0}),
        json!({"tool": "Bit", "material": " ", "feed": 400.0}),
        json!({"tool": "Bit", "material": "ABS"}),
    ] {
        assert!(s.execute("routing.tool.edit", &p).is_err(), "{p}");
    }
    assert_eq!(s.doc.to_json(), before);
    let r = run(
        &mut s,
        "routing.tool.add",
        json!({"name": "Foam bit", "material": "XPS foam", "feed": 2500.0, "pass_depth": 1.5, "plunge_feed": 300.0, "rpm": 18000.0}),
    );
    assert_eq!(r["tools"][1]["cutting"][0]["material"], "XPS foam");
}

/// The names in a material command's reply, in order.
fn material_names(r: &Value) -> Vec<String> {
    r["materials"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()).collect()
}

fn machine_names(r: &Value) -> Vec<String> {
    r["machines"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap().to_string()).collect()
}

/// A starter library from before the newer materials gets their cutting data once, on the next
/// library command, after a copy of it as it was. The user's own changes stay, an entry deleted
/// later stays deleted, and a library that can't be read is left alone.
#[test]
fn an_older_starter_library_gets_the_newer_cutting_data_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Starter tools.json");
    let newer = |m: &str| matches!(m, "XPS foam" | "G10 / FR4");
    let mut old = starter();
    old.materials.retain(|m| !newer(m));
    for t in old.groups.iter_mut().flat_map(|g| &mut g.tools) {
        t.cutting.retain(|c| !newer(&c.material));
    }
    old.groups[0].tools[0].cutting[0].feed = 1234.0;
    old.groups[0].tools.push(solidcraft_feature_routing::LibTool { id: "mine".into(), name: "Mine".into(), ..Default::default() });
    std::fs::write(&file, old.to_text()).unwrap();
    let mut s = crate::session();

    let listed = libraries::list_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!(listed["starter_error"], Value::Null);
    assert_eq!(listed["libraries"].as_array().map(Vec::len), Some(1), "the copy is not listed: {listed}");
    let now = read_library(dir.path(), libraries::STARTER);
    let held = |lib: &Library, id: &str| lib.tools().find(|(_, t)| t.id == id).unwrap().1.clone();
    assert!(held(&now, starter_tool::END_MILL_1_4_IN).cutting.iter().any(|c| c.material == "XPS foam"));
    assert_eq!(held(&now, starter_tool::END_MILL_1_8_IN).cutting[0].feed, 1234.0, "the user's own value stays");
    assert_eq!(held(&now, "mine"), held(&old, "mine"));
    assert_eq!(std::fs::read_to_string(dir.path().join("Starter tools.json.bak")).unwrap(), old.to_text());

    // Deleted afterwards, it stays deleted.
    std::fs::write(&file, old.to_text()).unwrap();
    libraries::list_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!(read_library(dir.path(), libraries::STARTER), old);

    let broken = tempfile::tempdir().unwrap();
    std::fs::write(broken.path().join("Starter tools.json"), "not json").unwrap();
    let files = folder_files(broken.path());
    let listed = libraries::list_in(&mut s, &json!({}), broken.path()).unwrap();
    assert!(listed["starter_error"].is_string(), "{listed}");
    assert_eq!(folder_files(broken.path()), files);
}

#[test]
fn the_material_database_is_made_once_with_the_starter_materials() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("materials.json");
    let mut s = crate::session();
    let r = materials::list_in(&mut s, &json!({}), dir.path()).unwrap();
    assert!(file.is_file(), "the first command makes it");
    assert_eq!(r["starter_error"], Value::Null);
    let names = material_names(&r);
    assert_eq!(names.len(), 19);
    assert!(names.iter().any(|n| n == "Cast acrylic"));
    // A starter material deleted stays deleted, until the starters are asked for again.
    materials::delete_in(&mut s, &json!({"material": "Brass"}), dir.path()).unwrap();
    assert_eq!(material_names(&materials::list_in(&mut s, &json!({}), dir.path()).unwrap()).len(), 18);
    let r = materials::restore_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!((&r["added"], material_names(&r).len()), (&json!(["Brass"]), 19));
    assert!(s.doc.routing.is_none(), "the design is not touched");
}

/// A plugin's commands reach no folder, and it was offered the starter materials alone.
#[test]
fn a_plugin_sees_the_materials_the_user_added() {
    use solidcraft_engine::io::vfs;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut s = Session::default();
    materials::add_in(&mut s, &json!({"name": "Shop board", "category": "wood", "cuts_like": "Hardwood"}), dir).unwrap();
    let listed = vfs::scoped(Some(Default::default()), || {
        assert!(vfs::read(&dir.join("materials.json").to_string_lossy(), 1 << 20).is_err(), "the caller itself reaches nothing");
        let r = materials::app_files(dir, "routing.material.list", || materials::list_in(&mut s, &json!({}), dir)).unwrap();
        assert!(vfs::current_scope().is_some(), "and still reaches nothing after the list");
        let job = materials::for_job_in(dir, "shop board").expect("the job finds the user's material");
        assert_eq!(job.material.name, "Shop board");
        r
    });
    assert!(material_names(&listed).contains(&"Shop board".to_string()), "{listed}");
    assert!(!listed.to_string().contains(&*dir.to_string_lossy()), "the folder's place is not the caller's to know: {listed}");
    // A broken file is refused, without the path either.
    std::fs::write(dir.join("materials.json"), "{").unwrap();
    let e = vfs::scoped(Some(Default::default()), || {
        materials::app_files(dir, "routing.material.list", || materials::list_in(&mut s, &json!({}), dir)).unwrap_err().to_string()
    });
    assert!(!e.contains(&*dir.to_string_lossy()), "{e}");
    // But with what is wrong with it.
    let own = materials::list_in(&mut s, &json!({}), dir).unwrap_err().to_string();
    assert_eq!(e, own.replace(&*dir.to_string_lossy(), "SolidCraft"));
    assert!(e.contains("SolidCraft") && e.contains("materials.json"), "{e}");
}

#[test]
fn materials_are_added_edited_copied_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let of = |r: &Value, name: &str| r["materials"].as_array().unwrap().iter().find(|m| m["name"] == name).cloned().unwrap();
    let r = materials::add_in(
        &mut s,
        &json!({"name": " Bamboo ", "category": "wood", "other_names": ["Bamboo ply"], "thicknesses": [6, 19.05], "cuts_like": "oak", "laser": "yes"}),
        dir.path(),
    )
    .unwrap();
    // A new material's id is a hidden GUID, not made from its name.
    let id = r["material"].as_str().unwrap().to_string();
    assert!(id.len() == 26 && !id.contains("bamboo"), "{id}");
    let m = of(&r, "Bamboo");
    assert_eq!(m["id"], id.as_str());
    assert_eq!(
        (&m["name"], &m["category"], &m["thicknesses"], &m["cuts_like"]),
        (&json!("Bamboo"), &json!("wood"), &json!([6.0, 19.05]), &json!(starter_material::HARDWOOD))
    );
    // One field changes; the rest stay. An empty cuts_like clears it.
    let r = materials::edit_in(&mut s, &json!({"material": "bamboo PLY", "notes": "Splinters", "cuts_like": ""}), dir.path()).unwrap();
    let m = of(&r, "Bamboo");
    assert_eq!((&m["notes"], &m["cuts_like"], &m["other_names"]), (&json!("Splinters"), &Value::Null, &json!(["Bamboo ply"])));
    let r = materials::copy_in(&mut s, &json!({"material": "bamboo"}), dir.path()).unwrap();
    assert!(r["material"].as_str().is_some_and(|c| c != id && c.len() == 26), "the copy has its own id");
    assert_eq!((&of(&r, "Bamboo copy")["notes"], &of(&r, "Bamboo copy")["other_names"]), (&json!("Splinters"), &json!([])));
    let r = materials::delete_in(&mut s, &json!({"material": starter_material::HARDWOOD}), dir.path()).unwrap();
    assert_eq!(r["unlinked"], json!(["Baltic birch plywood"]));
}

#[test]
fn a_bad_material_call_is_refused_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    materials::list_in(&mut s, &json!({}), dir.path()).unwrap();
    for p in [
        json!({}),
        json!({"name": ""}),
        json!({"name": 5}),
        json!({"name": "PLEXIGLASS"}),
        json!({"name": "n".repeat(65)}),
        json!({"name": "X", "other_names": ["mdf"]}),
        json!({"name": "X", "other_names": ["x"]}),
        json!({"name": "X", "other_names": "y"}),
        json!({"name": "X", "other_names": [1]}),
        json!({"name": "X", "thicknesses": [0]}),
        json!({"name": "X", "thicknesses": [-3]}),
        json!({"name": "X", "thicknesses": ["3"]}),
        json!({"name": "X", "category": "cheese"}),
        json!({"name": "X", "laser": true}),
        json!({"name": "X", "cuts_like": "Unobtainium"}),
        json!({"name": "X", "bogus": 1}),
    ] {
        refuse_in(&mut s, materials::add_in, p, dir.path());
    }
    for p in [
        json!({"name": "X"}),
        json!({"material": "gone"}),
        json!({"material": starter_material::MDF, "cuts_like": starter_material::MDF}),
        json!({"material": starter_material::MDF, "name": "Brass"}),
    ] {
        refuse_in(&mut s, materials::edit_in, p, dir.path());
    }
    refuse_in(&mut s, materials::copy_in, json!({"material": starter_material::MDF, "name": "brass"}), dir.path());
    refuse_in(&mut s, materials::delete_in, json!({"material": ""}), dir.path());
    // A file that can't be read is the user's only copy: every command refuses and none writes.
    let file = dir.path().join("materials.json");
    for broken in ["", "{", "{\"version\": 99}"] {
        std::fs::write(&file, broken).unwrap();
        refuse_in(&mut s, materials::list_in, json!({}), dir.path());
        refuse_in(&mut s, materials::add_in, json!({"name": "X"}), dir.path());
        refuse_in(&mut s, materials::restore_in, json!({}), dir.path());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
    }
}

/// A file's materials join the user's; what the user has stays as it is.
#[test]
fn a_material_file_is_merged_into_the_users_database() {
    let temp = tempfile::tempdir().unwrap();
    let (dir, file) = (temp.path().join("data"), temp.path().join("shop.JSON"));
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"material_name": "MDF"}));
    let design = s.doc.to_json();
    materials::list_in(&mut s, &json!({}), &dir).unwrap();
    materials::edit_in(&mut s, &json!({"material": starter_material::MDF, "notes": "mine"}), &dir).unwrap();
    let text = json!({"version": 1, "materials": [
        {"id": starter_material::MDF, "name": "MDF", "notes": "theirs"},
        {"id": starter_material::SOFTWOOD, "name": "Softwood"},
        {"id": "acrylic-sheet", "name": "Plexiglass"},
        {"id": "cork", "name": "Cork", "cuts_like": starter_material::SOFTWOOD},
        {"id": "display-acrylic", "name": "Display acrylic", "cuts_like": "acrylic-sheet"},
    ]})
    .to_string();
    std::fs::write(&file, &text).unwrap();
    let p = json!({"path": file.to_string_lossy()});
    let r = materials::import_in(&mut s, &p, &dir).unwrap();
    assert_eq!(
        (&r["added"], &r["skipped"], &r["kept"], &r["unlinked"]),
        (
            &json!(["Cork", "Display acrylic"]),
            &json!([{"name": "Plexiglass", "held_by": "Cast acrylic"}]),
            &json!(["MDF", "Softwood"]),
            &json!(["Display acrylic"])
        )
    );
    let now = materials::list_in(&mut s, &json!({}), &dir).unwrap();
    assert_eq!((&now["materials"], material_names(&now).len()), (&r["materials"], 21), "the reply is what the file holds now");
    let of = |id: &str| now["materials"].as_array().unwrap().iter().find(|m| m["id"] == id).cloned().unwrap();
    assert_eq!((&of(starter_material::MDF)["notes"], &of("cork")["cuts_like"]), (&json!("mine"), &json!(starter_material::SOFTWOOD)));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "the imported file is left as it is");
    assert_eq!(s.doc.to_json(), design, "the design is not touched");
    // Again: nothing is new, and nothing is written.
    let files = folder_files(&dir);
    let r = materials::import_in(&mut s, &p, &dir).unwrap();
    // Display acrylic lost its link on the way in, so it differs from the file's too.
    assert_eq!((&r["added"], &r["kept"]), (&json!([]), &json!(["MDF", "Softwood", "Display acrylic"])));
    assert_eq!(folder_files(&dir), files);
    // Before any other command, the starter materials are there to merge into.
    let fresh = temp.path().join("fresh");
    assert_eq!(material_names(&materials::import_in(&mut s, &p, &fresh).unwrap()).len(), 21);
    assert!(fresh.join("materials.json").is_file());
}

#[test]
fn a_material_file_that_is_not_one_changes_nothing() {
    let (dir, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut s = crate::session();
    materials::list_in(&mut s, &json!({}), dir.path()).unwrap();
    let good = r#"{"version": 1, "materials": [{"id": "cork", "name": "Cork"}]}"#;
    let path = |name: &str, text: &str| {
        let file = from.path().join(name);
        std::fs::write(&file, text).unwrap();
        json!({"path": file.to_string_lossy()})
    };
    let many: Vec<Value> = (0..990).map(|i| json!({"id": format!("m{i}"), "name": format!("Many {i}")})).collect();
    let refused = [
        json!({}),
        json!({"path": ""}),
        json!({"path": 5}),
        json!({"path": from.path().join("gone.json").to_string_lossy()}),
        json!({"path": from.path().to_string_lossy()}),
        path("good.txt", good),
        path("empty.json", ""),
        path("broken.json", "{"),
        path("other-program.json", "{\"name\": \"x\"}"),
        path("newer.json", &good.replace("1,", "2,")),
        path("twice.json", r#"{"materials": [{"id": "a", "name": "A"}, {"id": "b", "name": "a"}]}"#),
        path("tools.json", &starter().to_text()),
        path("too-many.json", &json!({"version": 1, "materials": many}).to_string()),
        path("large.json", &format!("{good}{}", " ".repeat(8 << 20))),
    ];
    for p in refused {
        refuse_in(&mut s, materials::import_in, p, dir.path());
    }
    let mut extra = path("good.json", good);
    extra["name"] = json!("Shop");
    refuse_in(&mut s, materials::import_in, extra, dir.path());
    // The user's own database can't be read: it is never written over.
    std::fs::write(dir.path().join("materials.json"), "{").unwrap();
    refuse_in(&mut s, materials::import_in, path("good.json", good), dir.path());
}

/// The job keeps its own copy of its material, found by any of its names, with the one it cuts
/// like; the name stays as it was given. A name the database lacks is kept alone.
#[test]
fn a_job_keeps_its_own_copy_of_its_material() {
    let mut s = crate::session();
    let r = run(&mut s, "routing.job_setup", json!({"material_name": "Plexiglass"}));
    assert_eq!((&r["material_name"], &r["material"]["id"]), (&json!("Plexiglass"), &json!(starter_material::CAST_ACRYLIC)));
    run(&mut s, "routing.job_setup", json!({"material_name": "Baltic birch plywood", "width": 300.0}));
    let held = s.doc.routing.as_ref().unwrap().setup.material.clone().unwrap();
    assert_eq!(
        (held.material.id.as_str(), held.cuts_like.unwrap().id.as_str()),
        (starter_material::BALTIC_BIRCH_PLYWOOD, starter_material::HARDWOOD)
    );
    // A call that doesn't name the material leaves it.
    let r = run(&mut s, "routing.job_setup", json!({"width": 310.0}));
    assert_eq!(r["material"]["id"], starter_material::BALTIC_BIRCH_PLYWOOD);
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(back.routing, s.doc.routing, "saved with the design");
    // Another computer's material: naming it again keeps the copy this database can't replace.
    let doc = std::sync::Arc::make_mut(&mut s.doc);
    let setup = &mut doc.routing.as_mut().unwrap().setup;
    setup.material_name = Some("Their stock".into());
    let r = run(&mut s, "routing.job_setup", json!({"material_name": "Their stock"}));
    assert_eq!(r["material"]["id"], starter_material::BALTIC_BIRCH_PLYWOOD);
    let r = run(&mut s, "routing.job_setup", json!({"material_name": "Unobtainium"}));
    assert_eq!((&r["material_name"], &r["material"]), (&json!("Unobtainium"), &Value::Null));
    run(&mut s, "routing.job_setup", json!({"material_name": "MDF"}));
    let r = run(&mut s, "routing.job_setup", json!({"material_name": ""}));
    assert_eq!((&r["material_name"], &r["material"]), (&Value::Null, &Value::Null));
}

/// The machine library is one file in the user's data folder, made on the first command with the
/// starter machines, and the design is not touched.
#[test]
fn the_machine_library_is_made_once_with_the_starter_machines() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("machines.json");
    let mut s = crate::session();
    let r = machines::list_in(&mut s, &json!({}), dir.path()).unwrap();
    assert!(file.is_file(), "the first command makes it");
    assert_eq!((&r["starter_error"], &r["design_machine"]), (&Value::Null, &Value::Null));
    let mut names = machine_names(&r);
    names.sort();
    assert_eq!(names, ["Generic GRBL router", "xTool D1 Pro"]);
    // A starter machine deleted stays deleted, until the starters are asked for again.
    machines::delete_in(&mut s, &json!({"machine": "Generic GRBL router"}), dir.path()).unwrap();
    let r = machines::list_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!(machine_names(&r), ["xTool D1 Pro"]);
    let r = machines::restore_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!((&r["added"], machine_names(&r).len()), (&json!(["Generic GRBL router"]), 2));
    assert!(s.doc.routing.is_none(), "the design is not touched");
}

/// The file that is there is never made again: a machine missing from it stays missing, and
/// listing rewrites nothing.
#[test]
fn the_machine_library_file_is_never_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("machines.json");
    let mut s = crate::session();
    let mut old = solidcraft_feature_routing::starter_machines();
    old.machines.remove(0);
    std::fs::write(&file, old.to_text()).unwrap();
    let before = std::fs::read(&file).unwrap();
    machines::list_in(&mut s, &json!({}), dir.path()).unwrap();
    machines::list_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), before, "listing makes nothing again");
    let r = machines::list_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!(machine_names(&r), ["xTool D1 Pro"]);
}

#[test]
fn machines_are_added_edited_copied_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let of = |r: &Value, name: &str| r["machines"].as_array().unwrap().iter().find(|m| m["name"] == name).cloned().unwrap();
    let r = machines::add_in(
        &mut s,
        &json!({"name": " Shop Bot ", "spindle": true, "dialect": "marlin", "safe_z": 3.0, "plunge_gap": 1.0, "home_z": 25.0,
                "laser_setup": {"s_max": 500.0, "air_assist_codes": true}, "travel_x": 400.0, "max_rpm": 12000.0,
                "library": "Starter tools"}),
        dir.path(),
    )
    .unwrap();
    // A new machine's id is a hidden GUID, not made from its name.
    let id = r["machine"].as_str().unwrap().to_string();
    assert!(id.len() == 26 && !id.contains("shop"), "{id}");
    let m = of(&r, "Shop Bot");
    assert_eq!(m["id"], id.as_str());
    assert_eq!(
        (&m["name"], &m["spindle"], &m["dialect"], &m["safe_z"], &m["laser_setup"]["s_max"], &m["travel_x"], &m["library"]),
        (&json!("Shop Bot"), &json!(true), &json!("marlin"), &json!(3.0), &json!(500.0), &json!(400.0), &json!("Starter tools"))
    );
    // One field changes; the rest stay.
    let r = machines::edit_in(&mut s, &json!({"machine": "SHOP BOT", "notes": "Z probe"}), dir.path()).unwrap();
    let m = of(&r, "Shop Bot");
    assert_eq!((&m["notes"], &m["safe_z"], &m["library"]), (&json!("Z probe"), &json!(3.0), &json!("Starter tools")));
    // The copy keeps the machine's settings, including the tool library it points at.
    let r = machines::copy_in(&mut s, &json!({"machine": "Shop Bot"}), dir.path()).unwrap();
    assert!(r["machine"].as_str().is_some_and(|c| c != id && c.len() == 26), "the copy has its own id");
    let m = of(&r, "Shop Bot copy");
    assert_eq!(
        (&m["name"], &m["notes"], &m["dialect"], &m["library"]),
        (&json!("Shop Bot copy"), &json!("Z probe"), &json!("marlin"), &json!("Starter tools"))
    );
    // `laser_setup: null` puts the defaults back and an empty notes clears, on the machine given;
    // the copy keeps what it was copied with.
    let r = machines::edit_in(&mut s, &json!({"machine": "Shop Bot", "laser_setup": null, "notes": ""}), dir.path()).unwrap();
    assert_eq!(
        (&of(&r, "Shop Bot")["laser_setup"]["s_max"], &of(&r, "Shop Bot")["notes"], &of(&r, "Shop Bot copy")["laser_setup"]["s_max"]),
        (&json!(1000.0), &json!(""), &json!(500.0))
    );
    let r = machines::delete_in(&mut s, &json!({"machine": "Generic GRBL router"}), dir.path()).unwrap();
    assert_eq!(r["machine"], Value::Null);
    assert_eq!(machine_names(&r), ["xTool D1 Pro", "Shop Bot", "Shop Bot copy"]);
}

/// A field that may be unset takes `null` back to unset — the units, the spindle start, the plunge
/// gap, the travels and the two limits — and the file, read back, holds the unset state.
#[test]
fn a_set_field_goes_back_to_unset_when_null_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("machines.json");
    let mut s = crate::session();
    let of = |r: &Value, name: &str| r["machines"].as_array().unwrap().iter().find(|m| m["name"] == name).cloned().unwrap();
    let r = machines::add_in(
        &mut s,
        &json!({"name": "Shop Bot", "spindle": true, "units": "inch", "spindle_start": "wait", "plunge_gap": 1.0,
                "travel_x": 400.0, "travel_y": 300.0, "travel_z": 150.0, "max_rpm": 12000.0, "max_feed": 900.0}),
        dir.path(),
    )
    .unwrap();
    let m = of(&r, "Shop Bot");
    assert_eq!(
        (&m["units"], &m["spindle_start"], &m["plunge_gap"], &m["travel_x"], &m["max_rpm"], &m["max_feed"]),
        (&json!("inch"), &json!("wait"), &json!(1.0), &json!(400.0), &json!(12000.0), &json!(900.0))
    );
    // One edit clears them all; the file, read back, holds the unset state, so the limits warn on
    // no export until the user sets them again.
    let r = machines::edit_in(
        &mut s,
        &json!({"machine": "Shop Bot", "units": null, "spindle_start": null, "plunge_gap": null, "travel_x": null,
                "travel_y": null, "travel_z": null, "max_rpm": null, "max_feed": null}),
        dir.path(),
    )
    .unwrap();
    let m = of(&r, "Shop Bot");
    assert_eq!(
        (&m["units"], &m["spindle_start"], &m["plunge_gap"], &m["travel_x"], &m["travel_y"], &m["travel_z"], &m["max_rpm"], &m["max_feed"]),
        (&Value::Null, &Value::Null, &Value::Null, &Value::Null, &Value::Null, &Value::Null, &Value::Null, &Value::Null)
    );
    let db = solidcraft_feature_routing::Machines::parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let m = db.find("Shop Bot").unwrap();
    assert_eq!(
        (&m.units, &m.spindle_start, &m.plunge_gap, &m.travel_x, &m.travel_y, &m.travel_z, &m.max_rpm, &m.max_feed),
        (&None, &None, &None, &None, &None, &None, &None, &None)
    );
    // A field not given stays as it is, and the machine's own settings are never touched by a
    // clearing call: one limit set again leaves the rest unset.
    let r = machines::edit_in(&mut s, &json!({"machine": "Shop Bot", "travel_x": 500.0}), dir.path()).unwrap();
    let m = of(&r, "Shop Bot");
    assert_eq!(
        (&m["travel_x"], &m["travel_y"], &m["max_rpm"], &m["units"], &m["safe_z"]),
        (&json!(500.0), &Value::Null, &Value::Null, &Value::Null, &json!(5.0))
    );
}

#[test]
fn a_bad_machine_call_is_refused_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    machines::list_in(&mut s, &json!({}), dir.path()).unwrap();
    for p in [
        json!({}),
        json!({"name": ""}),
        json!({"name": 5}),
        json!({"name": "xTool D1 Pro"}),
        json!({"name": "XTOOL D1 PRO"}),
        json!({"name": "n".repeat(65)}),
        json!({"name": "X"}),
        json!({"name": "X", "spindle": false, "laser": false}),
        json!({"name": "X", "spindle": true, "safe_z": 0.0}),
        json!({"name": "X", "spindle": true, "plunge_gap": -1.0}),
        json!({"name": "X", "spindle": true, "home_z": 0.0}),
        json!({"name": "X", "spindle": true, "dialect": "marlin", "tool_change": "m6"}),
        json!({"name": "X", "spindle": true, "spindle_delay_s": 601.0}),
        json!({"name": "X", "spindle": true, "laser_setup": {"s_max": 0.5}}),
        json!({"name": "X", "spindle": true, "travel_x": 0.0}),
        json!({"name": "X", "spindle": true, "max_rpm": -5.0}),
        json!({"name": "X", "spindle": true, "library": "a/b"}),
        json!({"name": "X", "spindle": true, "library": "x.json"}),
        json!({"name": "X", "spindle": "yes"}),
        json!({"name": "X", "spindle": true, "bogus": 1}),
    ] {
        refuse_in(&mut s, machines::add_in, p, dir.path());
    }
    for p in [
        json!({"name": "X"}),
        json!({"machine": "gone"}),
        json!({"machine": "Generic GRBL router", "name": "xTool D1 Pro"}),
        json!({"machine": "Generic GRBL router", "spindle": false}),
    ] {
        refuse_in(&mut s, machines::edit_in, p, dir.path());
    }
    refuse_in(&mut s, machines::copy_in, json!({"machine": "xTool D1 Pro", "name": "Generic GRBL router"}), dir.path());
    refuse_in(&mut s, machines::delete_in, json!({"machine": ""}), dir.path());
    // A file that can't be read, or is newer than this build reads, is the user's only copy:
    // every command refuses and none writes.
    let file = dir.path().join("machines.json");
    for broken in ["", "{", "{\"version\": 99}"] {
        std::fs::write(&file, broken).unwrap();
        refuse_in(&mut s, machines::list_in, json!({}), dir.path());
        refuse_in(&mut s, machines::add_in, json!({"name": "X", "spindle": true}), dir.path());
        refuse_in(&mut s, machines::restore_in, json!({}), dir.path());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
    }
}

// The job picks a machine.

/// `routing.machine_setup` on the machine library in `dir`.
fn setup_in(s: &mut Session, p: Value, dir: &std::path::Path) -> Value {
    solidcraft_engine_app::routing_machine_setup(s, &p, Some(dir)).unwrap()
}

/// `routing.list` on the machine library in `dir`.
fn list_at(s: &mut Session, dir: &std::path::Path) -> Value {
    solidcraft_engine_app::routing_list(s, &json!({}), Some(dir)).unwrap()
}

/// The design's copy of its machine, read from the session.
fn machine_entry(s: &Session) -> Option<solidcraft_feature_routing::Machine> {
    s.doc.routing.as_ref().and_then(|r| r.setup.machine_entry.clone())
}

/// A design from before the pick: a free-text machine name and the job's own settings, no copy of
/// the machine — set on the document directly, as an older design file reads it.
fn make_old_design(s: &mut Session, name: &str, safe_z: f64) {
    let doc = Arc::make_mut(&mut s.doc);
    let setup = &mut doc.routing.get_or_insert_with(RoutingJob::default).setup;
    setup.machine_name = Some(name.into());
    let machine = solidcraft_feature_routing::MachineSetup { safe_z, ..Default::default() };
    setup.machine = Some(machine);
    setup.machine_entry = None;
}

#[test]
fn picking_a_machine_copies_its_settings_and_writes_nothing_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    // The job's own rows stay the job's: the model's gap is the design's, not the machine's.
    setup_in(&mut s, json!({"model_gap": 2.0}), dir.path());
    let r = setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    // The pick sets the name, copies every setting the machine holds, and links by id.
    assert_eq!(r["machine_name"], "Generic GRBL router");
    let link = &r["machine_link"];
    assert_eq!(link["name"], "Generic GRBL router");
    assert_eq!(link["id"], starter_machine::GENERIC_GRBL_ROUTER);
    assert_eq!(link["in_list"], true);
    assert_eq!(link["changed"], false);
    assert_eq!(link["overrides"], json!([]));
    // The design keeps its own copy of the machine, and the machine's settings are the job's.
    let entry = machine_entry(&s).expect("the design keeps its copy");
    assert_eq!(entry.id, starter_machine::GENERIC_GRBL_ROUTER);
    let machine = s.doc.routing.as_ref().unwrap().setup.machine.expect("a CNC Setup");
    assert_eq!(machine.safe_z, entry.safe_z);
    assert_eq!(machine.home_x, entry.home_x);
    assert_eq!(machine.model_gap, 2.0, "the job's own rows stay the job's");
    // Picking and then changing the job leaves machines.json exactly as it was — read back. The
    // library file does not exist yet: a pick never writes one.
    assert!(!dir.path().join("machines.json").exists(), "a pick never writes the library");
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER, "safe_z": 7.0}), dir.path());
    assert!(!dir.path().join("machines.json").exists(), "a pick and an override never write the library");
    // With the library file there, a pick and an override leave its bytes untouched — read back.
    let file = dir.path().join("machines.json");
    std::fs::write(&file, solidcraft_feature_routing::starter_machines().to_text()).unwrap();
    let before = std::fs::read(&file).unwrap();
    setup_in(&mut s, json!({"machine": starter_machine::XTOOL_D1_PRO}), dir.path());
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER, "safe_z": 6.0}), dir.path());
    assert_eq!(std::fs::read(&file).unwrap(), before, "a pick never writes the library");
    assert_eq!(machine_entry(&s).unwrap().id, starter_machine::GENERIC_GRBL_ROUTER);
    // The job's override reads as an override, not as a change to the machine.
    let r = setup_in(&mut s, json!({}), dir.path());
    let link = &r["machine_link"];
    assert_eq!(link["changed"], false, "the machine has not changed");
    assert_eq!(link["overrides"], json!(["safe_z"]));
}

#[test]
fn a_pick_takes_the_machines_laser_settings_and_fields_given_override_the_copied_ones() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let r = setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    // The pick copies the machine's laser settings into the job's.
    let laser = r["laser"].clone();
    assert!(!laser.is_null(), "a machine with laser settings gives them to the job");
    let starter = solidcraft_feature_routing::starter_machines();
    let m = starter.find("Generic GRBL router").unwrap();
    assert_eq!(laser["s_max"], m.laser_setup.s_max);
    // Fields given in the same call override what was copied.
    let r = setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER, "safe_z": 9.5}), dir.path());
    assert_eq!(r["machine"]["safe_z"], 9.5, "the given field wins over the copied one");
    let machine = s.doc.routing.as_ref().unwrap().setup.machine.unwrap();
    assert_eq!(machine.safe_z, 9.5);
    // The override stays an override: the design's copy keeps the machine's own value.
    let entry = machine_entry(&s).unwrap();
    assert_eq!(entry.safe_z, m.safe_z, "the copy is the machine's, not the job's override");
    let r = setup_in(&mut s, json!({}), dir.path());
    assert_eq!(r["machine_link"]["overrides"], json!(["safe_z"]));
}

#[test]
fn reset_puts_settings_back_to_the_machines_values() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    let starter = solidcraft_feature_routing::starter_machines();
    let live = starter.find("Generic GRBL router").unwrap();
    // The job overrides three settings…
    setup_in(&mut s, json!({"safe_z": 1.0, "plunge_gap": 0.0, "home_x": 12.0}), dir.path());
    let r = setup_in(&mut s, json!({}), dir.path());
    assert_eq!(r["machine_link"]["overrides"], json!(["safe_z", "plunge_gap", "home_x"]));
    // …and `reset` puts back the ones named, leaving the rest.
    let r = setup_in(&mut s, json!({"reset": ["safe_z"]}), dir.path());
    assert_eq!(r["machine"]["safe_z"], live.safe_z);
    assert_eq!(r["machine"]["plunge_gap"], 0.0, "a setting not named stays as the job set it");
    let r = setup_in(&mut s, json!({}), dir.path());
    assert_eq!(r["machine_link"]["overrides"], json!(["plunge_gap", "home_x"]), "a reset setting stays reset");
    // `reset: "all"` puts every setting back.
    setup_in(&mut s, json!({"dialect": "mach"}), dir.path());
    let r = setup_in(&mut s, json!({"reset": "all"}), dir.path());
    assert_eq!(r["machine"]["safe_z"], live.safe_z);
    assert!(r["machine"]["plunge_gap"].is_null(), "the machine's unset plunge gap goes back as unset");
    assert_eq!(r["machine"]["dialect"], "grbl");
    let r = setup_in(&mut s, json!({}), dir.path());
    assert_eq!(r["machine_link"]["overrides"], json!([]), "everything is back to the machine's");
}

#[test]
fn update_bringing_the_machines_current_values_keeps_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    // The job overrides one setting and edits the machine in the library.
    setup_in(&mut s, json!({"safe_z": 1.0}), dir.path());
    let mut live = solidcraft_feature_routing::starter_machines();
    let machine = live.machines.iter_mut().find(|m| m.id == starter_machine::GENERIC_GRBL_ROUTER).unwrap();
    machine.home_x = 33.0;
    machine.notes = "edited after the job picked it".into();
    std::fs::write(dir.path().join("machines.json"), live.to_text()).unwrap();
    // The report says the definition has changed, and the override is still the job's.
    let r = setup_in(&mut s, json!({}), dir.path());
    assert_eq!(r["machine_link"]["changed"], true);
    assert_eq!(r["machine_link"]["overrides"], json!(["safe_z"]));
    // `update` takes the machine's new value for the settings the job does not override, and
    // leaves the override alone.
    let r = setup_in(&mut s, json!({"update": true}), dir.path());
    assert_eq!(r["machine"]["home_x"], 33.0);
    assert_eq!(r["machine"]["safe_z"], 1.0, "the override stays");
    let r = setup_in(&mut s, json!({}), dir.path());
    let link = &r["machine_link"];
    assert_eq!(link["changed"], false, "every setting now matches the machine's");
    assert_eq!(link["overrides"], json!(["safe_z"]), "only the override is left");
}

#[test]
fn an_older_design_links_by_name_and_keeps_its_own_settings_as_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    // A design from before the pick: a free-text name, no copy of the machine. The name links to
    // the list's machine in any case.
    make_old_design(&mut s, "generic grbl ROUTER", 2.0);
    let r = setup_in(&mut s, json!({}), dir.path());
    let link = &r["machine_link"];
    assert_eq!(link["name"], "generic grbl ROUTER", "the design's name stays as it wrote it");
    assert_eq!(link["in_list"], true, "the name links in any case");
    assert_eq!(link["id"], starter_machine::GENERIC_GRBL_ROUTER);
    // The design's settings that differ from the machine read as overrides.
    assert_eq!(link["overrides"], json!(["safe_z"]));
    // A write pins the link: the copy is the machine as it is now, by its id from here on.
    setup_in(&mut s, json!({"plunge_gap": 0.5}), dir.path());
    let entry = machine_entry(&s).expect("a write pins the link");
    assert_eq!(entry.id, starter_machine::GENERIC_GRBL_ROUTER);
    // The design keeps its own settings where the machine is gone: the name alone, never renamed
    // or dropped.
    let mut orphan = crate::session();
    make_old_design(&mut orphan, "ShopBot", 3.0);
    let r = setup_in(&mut orphan, json!({}), dir.path());
    assert_eq!(r["machine_name"], "ShopBot");
    assert_eq!(r["machine_link"]["in_list"], false, "reported as not in the list");
    assert_eq!(r["machine"]["safe_z"], 3.0, "kept as it is, never renamed or dropped");
    assert_eq!(r["machine_link"]["overrides"], json!([]), "no machine to differ from");
}

#[test]
fn reset_and_update_refuse_when_the_machine_is_gone_and_pick_needs_a_library() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    // The machine is deleted from the library; the job keeps its settings and is told.
    let mut live = solidcraft_feature_routing::starter_machines();
    live.machines.retain(|m| m.id != starter_machine::GENERIC_GRBL_ROUTER);
    std::fs::write(dir.path().join("machines.json"), live.to_text()).unwrap();
    let before = s.doc.to_json();
    for p in [json!({"reset": "all"}), json!({"update": true})] {
        match solidcraft_engine_app::routing_machine_setup(&mut s, &p, Some(dir.path())) {
            Err(solidcraft_engine::EngineError::BadParams { .. }) => {}
            other => panic!("{p} should be refused: {other:?}"),
        }
    }
    assert_eq!(s.doc.to_json(), before, "a refusal changes nothing");
    let r = setup_in(&mut s, json!({}), dir.path());
    assert_eq!(r["machine_link"]["in_list"], false);
    // A pick, reset or update with no library folder to read is refused.
    match solidcraft_engine_app::routing_machine_setup(&mut s, &json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), None) {
        Err(solidcraft_engine::EngineError::BadParams { .. }) => {}
        other => panic!("a pick with no data folder should be refused: {other:?}"),
    }
}

#[test]
fn clearing_the_name_unlinks_the_machines_copy_and_routing_list_reports_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    // Clearing the name unlinks: the job's settings stay, as its own.
    let r = setup_in(&mut s, json!({"machine_name": ""}), dir.path());
    assert_eq!(r["machine_name"], Value::Null);
    assert!(machine_entry(&s).is_none(), "the copy goes with the name");
    assert!(r["machine_link"].is_null(), "no name, no link to report");
    // routing.list gives the job's machine and its link, through the call that takes a folder: the
    // link reads the machine library in `dir`, where the pick left the starter machine.
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    let list = list_at(&mut s, dir.path());
    assert_eq!(list["machine_name"], "Generic GRBL router");
    assert_eq!(list["machine_link"]["name"], "Generic GRBL router");
    assert_eq!(list["machine_link"]["id"], starter_machine::GENERIC_GRBL_ROUTER);
    assert_eq!(list["machine_link"]["in_list"], true);
    assert_eq!(list["machine_link"]["changed"], false);
    assert_eq!(list["machine_link"]["overrides"], json!([]));
}

/// The job's settings and its copy belong to the machine picked, and the name is what its cutting
/// data and tool numbers are looked up by — a pick never goes apart from a different name.
#[test]
fn a_pick_with_a_different_name_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let before = s.doc.to_json();
    let err = match solidcraft_engine_app::routing_machine_setup(
        &mut s,
        &json!({"machine": starter_machine::GENERIC_GRBL_ROUTER, "machine_name": "Shop"}),
        Some(dir.path()),
    ) {
        Err(e) => e.to_string(),
        Ok(r) => panic!("a pick with a different name should be refused: {r}"),
    };
    assert!(err.contains("Shop") && err.contains("Generic GRBL router"), "{err}");
    assert_eq!(s.doc.to_json(), before, "a refusal changes nothing");
    // A name that is the machine picked — its own, in any case — is the pick's own: it goes through.
    let r = setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER, "machine_name": "Generic GRBL Router"}), dir.path());
    assert_eq!(r["machine_name"], "Generic GRBL Router");
    assert_eq!(machine_entry(&s).unwrap().id, starter_machine::GENERIC_GRBL_ROUTER);
    // An empty name clears the link the pick just made: a different name too, and refused.
    let before = s.doc.to_json();
    let err = match solidcraft_engine_app::routing_machine_setup(
        &mut s,
        &json!({"machine": starter_machine::GENERIC_GRBL_ROUTER, "machine_name": ""}),
        Some(dir.path()),
    ) {
        Err(e) => e.to_string(),
        Ok(r) => panic!("a pick with an empty name should be refused: {r}"),
    };
    assert!(err.contains("Generic GRBL router"), "{err}");
    assert_eq!(s.doc.to_json(), before, "a refusal changes nothing");
}

/// A new name on a linked job drops the copy, as clearing does — the job's settings stay, as its
/// own — and links by name where the list has that machine.
#[test]
fn a_new_name_on_a_linked_job_drops_the_copy_and_links_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let picked = setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    let settings = picked["machine"].clone();
    let r = setup_in(&mut s, json!({"machine_name": "xTool D1 Pro"}), dir.path());
    assert_eq!(r["machine_name"], "xTool D1 Pro");
    assert_eq!(machine_entry(&s).unwrap().id, starter_machine::XTOOL_D1_PRO, "the list has it: the link pins it");
    assert_eq!(r["machine_link"]["in_list"], true);
    assert_eq!(r["machine"], settings, "the job's settings stay, as its own");
    // A name the list doesn't have: kept and reported not in the list, with no copy to pin.
    let r = setup_in(&mut s, json!({"machine_name": "ShopBot"}), dir.path());
    assert_eq!(r["machine_name"], "ShopBot");
    assert!(machine_entry(&s).is_none());
    assert_eq!(r["machine_link"]["in_list"], false);
    // A spelling of the machine the job is on keeps the copy: the same machine under another name.
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    let r = setup_in(&mut s, json!({"machine_name": "GENERIC GRBL ROUTER"}), dir.path());
    assert_eq!(r["machine_name"], "GENERIC GRBL ROUTER");
    assert_eq!(machine_entry(&s).unwrap().id, starter_machine::GENERIC_GRBL_ROUTER, "the copy stays: the same machine");
    assert_eq!(r["machine_link"]["in_list"], true);
}

/// The G-code units follow the job's until the machine says otherwise. A machine that pins no units
/// takes the job's at the pick; a Job Setup unit change after the pick reads as an override until
/// `reset` or `update` puts the job's units back; the machine itself reads unchanged throughout.
#[test]
fn a_machine_that_pins_no_units_follows_the_jobs_units() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    // A job in inch G-code picks a machine that pins no units: the pick takes the job's.
    run(&mut s, "routing.job_setup", json!({"units": "in"}));
    let r = setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    assert_eq!(r["machine"]["units"], "inch");
    assert_eq!(r["machine_link"]["overrides"], json!([]));
    // A Job Setup unit change after the pick: the job's units differ from the machine's value —
    // the job's — so they read as an override.
    run(&mut s, "routing.job_setup", json!({"units": "mm"}));
    let r = setup_in(&mut s, json!({}), dir.path());
    assert_eq!(r["machine_link"]["overrides"], json!(["units"]), "the job's units have moved since the pick");
    assert_eq!(r["machine_link"]["changed"], false, "the machine has not changed");
    // `update` keeps every override the link reports, units too: the job's mm G-code stays inch.
    let r = setup_in(&mut s, json!({"update": true}), dir.path());
    assert_eq!(r["machine"]["units"], "inch", "update keeps the override");
    assert_eq!(r["machine_link"]["overrides"], json!(["units"]));
    // `reset` puts them back: the job's units.
    let r = setup_in(&mut s, json!({"reset": ["units"]}), dir.path());
    assert_eq!(r["machine"]["units"], "mm");
    assert_eq!(setup_in(&mut s, json!({}), dir.path())["machine_link"]["overrides"], json!([]));
    // `reset: "all"` too.
    run(&mut s, "routing.job_setup", json!({"units": "in"}));
    let r = setup_in(&mut s, json!({"reset": "all"}), dir.path());
    assert_eq!(r["machine"]["units"], "inch");
    assert_eq!(setup_in(&mut s, json!({}), dir.path())["machine_link"]["overrides"], json!([]));
}

/// A machine that pins units keeps them, whatever the job says — a Job Setup unit change after the
/// pick does not carry over to it.
#[test]
fn update_keeps_a_units_override_on_a_machine_that_pins_none() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"units": "mm"}));
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    // The job sets inch G-code on purpose: an override the link lists.
    let r = setup_in(&mut s, json!({"units": "inch"}), dir.path());
    assert_eq!(r["machine_link"]["overrides"], json!(["units"]));
    // The machine is edited in the library; `update` takes the edit and keeps the override.
    let mut live = solidcraft_feature_routing::starter_machines();
    let router = live.machines.iter_mut().find(|m| m.id == starter_machine::GENERIC_GRBL_ROUTER).unwrap();
    assert!(router.units.is_none(), "the starter router follows the job's units");
    router.safe_z += 3.0;
    let safe_z = router.safe_z;
    std::fs::write(dir.path().join("machines.json"), live.to_text()).unwrap();
    assert_eq!(setup_in(&mut s, json!({}), dir.path())["machine_link"]["changed"], true);
    let r = setup_in(&mut s, json!({"update": true}), dir.path());
    assert_eq!(r["machine"]["safe_z"].as_f64(), Some(safe_z), "update takes the machine's edit");
    assert_eq!(r["machine"]["units"], "inch", "and keeps the job's own units");
    assert_eq!(r["machine_link"]["overrides"], json!(["units"]));
    assert_eq!(r["machine_link"]["changed"], false);
}

/// The machine edited on a setting the job overrides. `update` keeps the override and takes the
/// rest, and the machine no longer reads as changed: the design's copy is the machine as it is now.
#[test]
fn update_clears_changed_when_the_machine_edits_an_overridden_setting() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    setup_in(&mut s, json!({"safe_z": 11.0}), dir.path());
    let mut live = solidcraft_feature_routing::starter_machines();
    let router = live.machines.iter_mut().find(|m| m.id == starter_machine::GENERIC_GRBL_ROUTER).unwrap();
    router.safe_z = 6.5;
    router.home_z = 33.0;
    std::fs::write(dir.path().join("machines.json"), live.to_text()).unwrap();
    let r = setup_in(&mut s, json!({"update": true}), dir.path());
    assert_eq!((&r["machine"]["home_z"], &r["machine"]["safe_z"]), (&json!(33.0), &json!(11.0)), "the edit taken, the override kept");
    assert_eq!(r["machine_link"]["overrides"], json!(["safe_z"]));
    assert_eq!(r["machine_link"]["changed"], false);
}

#[test]
fn a_machine_that_pins_units_keeps_them_whatever_the_job_says() {
    let dir = tempfile::tempdir().unwrap();
    let mut live = solidcraft_feature_routing::starter_machines();
    live.machines.iter_mut().find(|m| m.id == starter_machine::GENERIC_GRBL_ROUTER).unwrap().units = Some(solidcraft_feature_routing::Units::Inch);
    std::fs::write(dir.path().join("machines.json"), live.to_text()).unwrap();
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"units": "mm"}));
    // The pick takes the machine's own units, not the job's.
    let r = setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    assert_eq!(r["machine"]["units"], "inch");
    // A Job Setup change after the pick does not carry over: the machine pins its units.
    run(&mut s, "routing.job_setup", json!({"units": "in"}));
    let r = setup_in(&mut s, json!({}), dir.path());
    assert_eq!(r["machine_link"]["overrides"], json!([]));
    assert_eq!(r["machine_link"]["changed"], false);
}

/// A plugin's or an agent's file scope must not tell the job's machine link the user's list is
/// empty. `routing.list` reads the library through the same unscoped read `routing.machine.list`
/// uses, and the folder stays hidden from the reply as there hides it.
#[test]
fn the_machine_link_reads_the_users_list_under_a_file_scope() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    // Under a scope that reaches no folder the raw read is refused — the link would say the list
    // has no machine. Through `app_files`, as the command runs it, the user's list is read all the
    // same.
    let plugins = solidcraft_engine::io::vfs::scoped(Some(Default::default()), || {
        machines::app_files(dir.path(), "routing.list", || solidcraft_engine_app::routing_list(&mut s, &json!({}), Some(dir.path())))
    })
    .unwrap();
    assert_eq!(plugins["machine_link"]["in_list"], true, "the user's list is read, not refused");
    assert_eq!(plugins["machine_link"]["id"], starter_machine::GENERIC_GRBL_ROUTER);
    assert!(!plugins.to_string().contains(&*dir.path().to_string_lossy()), "{plugins}");
}

#[test]
fn library_and_export_commands_are_in_the_file_group_and_tool_commands_in_none() {
    // The G-code export writes files where it is told, so it needs the file grant too.
    for id in [
        "routing.library.open",
        "routing.library.save",
        "routing.library.new",
        "routing.library.import",
        "routing.material.add",
        "routing.material.edit",
        "routing.material.copy",
        "routing.material.delete",
        "routing.material.import",
        "routing.material.restore_starters",
        "routing.machine.add",
        "routing.machine.edit",
        "routing.machine.copy",
        "routing.machine.delete",
        "routing.machine.import",
        "routing.machine.export",
        "routing.machine.restore_starters",
        "routing.export_gcode",
    ] {
        assert_eq!(solidcraft_engine::plugin::command_group(id), Some("file"), "{id}");
    }
    for id in [
        "routing.tool.add",
        "routing.tool.edit",
        "routing.tool.copy",
        "routing.tool.delete",
        "routing.list",
        // A plugin offers the user's materials, and their tools' speeds and feeds, without the file
        // grant: both only read.
        "routing.material.list",
        "routing.library.list",
        // ...and the user's machines, and the job's own machine through routing.list.
        "routing.machine.list",
        "routing.machine_setup",
        "routing.toolpath.drill",
        "routing.toolpath.paths",
    ] {
        assert_eq!(solidcraft_engine::plugin::command_group(id), None, "{id}");
    }
}

/// Two tools sharing a number on one machine would be one tool to the machine, so no library brings
/// a clash into a design and no save writes one into a library.
#[test]
fn a_library_never_brings_or_takes_a_tool_number_clash() {
    let dir = tempfile::tempdir().unwrap();
    let lib = starter();
    let machine = lib.machines.first().cloned().unwrap();
    let (taken_by, number) = lib.tools().find_map(|(_, t)| t.number_on(&machine).map(|n| (t.name.clone(), n))).unwrap();
    std::fs::write(dir.path().join("Shop.json"), lib.to_text()).unwrap();

    // A design on that machine whose own tool holds the number: opening the library is refused,
    // naming the number, the machine and both tools; nothing is renumbered. The machine name goes
    // through the call that takes a folder: naming a machine reads the machine library in `dir`,
    // not the user's.
    let mut s = crate::session();
    setup_in(&mut s, json!({"machine_name": machine.to_uppercase()}), dir.path());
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
    // Past 9999 the lowest free number is taken.
    let r = run(&mut s, "routing.tool.add", json!({}));
    assert_eq!(r["tools"][1]["numbers"][0]["number"], 1);
    let r = run(&mut s, "routing.tool.copy", json!({"tool": "Last"}));
    assert_eq!(r["tools"][1]["numbers"][0]["number"], 2);
    for k in 0..25 {
        run(&mut s, "routing.tool.add", json!({"name": format!("Bit {k}")}));
    }
    // A refusal lists the first 20 names and counts the rest.
    let err = s.execute("routing.tool.edit", &json!({"tool": "Missing", "feed": 1.0})).unwrap_err().to_string();
    assert!(err.contains("and 8 more"), "{err}");
}

#[test]
fn stray_files_never_stop_the_libraries_being_listed() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    libraries::new_in(&mut s, &json!({"name": "Shop"}), dir.path()).unwrap();
    // More stray files than libraries are listed.
    for k in 0..300 {
        std::fs::write(dir.path().join(format!("note {k}.txt")), "x").unwrap();
    }
    let listed = libraries::list_in(&mut s, &json!({}), dir.path()).unwrap();
    assert_eq!(listed["libraries"].as_array().map(Vec::len), Some(1), "{listed}");
    // A library that can't be read is never overwritten by an import, and the refusal says why.
    std::fs::write(dir.path().join("Broken.json"), "not json").unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere.path().join("Broken.json");
    std::fs::write(&file, starter().to_text()).unwrap();
    let err = libraries::import_in(&mut s, &json!({"path": file.to_string_lossy()}), dir.path()).unwrap_err().to_string();
    assert!(err.contains("can't be read"), "{err}");
    assert_eq!(std::fs::read_to_string(dir.path().join("Broken.json")).unwrap(), "not json");
}

// The toolpath commands — profile and pocket created or updated, and the passes computed now. The
// designs carry the design's one tool (a 3.175 mm end mill, 3 mm a pass) and a solved sketch; the
// numbers below are derived by hand from the tool's radius (1.5875 mm) and the region's extents.

/// A session with the design's one tool (a 3.175 mm end mill, 3 mm a pass, the default 0.4
/// step-over: 1.27 mm) and a solved sketch of a 100 x 50 rectangle at the origin; the sketch
/// feature's id, for a source.
fn routed_session() -> (Session, u64) {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    let sketch = made["sketch"].as_u64().expect("sketch.create names the sketch");
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    (s, sketch)
}

/// The sources picking every closed profile of `sketch`, as a call gives them.
fn all_profiles(sketch: u64) -> Value {
    json!([{"type": "profiles", "sketch": sketch, "loops": []}])
}

/// The extents of one pass's moves: the least and most x, y and z.
fn pass_extents(pass: &Value) -> (f64, f64, f64, f64, f64, f64) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for m in pass["moves"].as_array().unwrap_or_else(|| panic!("the pass has moves: {pass}")) {
        let to = m["to"].as_array().unwrap_or_else(|| panic!("the move has a point: {m}"));
        for k in 0..3 {
            let v = to[k].as_f64().unwrap_or_else(|| panic!("the move has a number: {m}"));
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    (lo[0], hi[0], lo[1], hi[1], lo[2], hi[2])
}

/// The extents of a computed operation's moves: the least and most x, y and z over every pass.
fn extents(op: &Value) -> (f64, f64, f64, f64, f64, f64) {
    let passes = op["passes"].as_array().unwrap_or_else(|| panic!("the operation has passes: {op}"));
    let mut all = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for pass in passes {
        let (lo0, hi0, lo1, hi1, lo2, hi2) = pass_extents(pass);
        all[0] = all[0].min(lo0);
        hi[0] = hi[0].max(hi0);
        all[1] = all[1].min(lo1);
        hi[1] = hi[1].max(hi1);
        all[2] = all[2].min(lo2);
        hi[2] = hi[2].max(hi2);
    }
    (all[0], hi[0], all[1], hi[1], all[2], hi[2])
}

/// The depth of each pass of an operation that plunges (ramp angle 0): one z a pass.
fn pass_levels(op: &Value) -> Vec<f64> {
    op["passes"].as_array().unwrap().iter().map(|pass| pass["moves"][0]["to"][2].as_f64().unwrap()).collect()
}

/// A Profile's and a Pocket's passes are set by the tool (3 mm a pass), a count, a thin last pass
/// or each pass's depth; what can't cut the depth is refused, and a toolpath that leaves them as
/// they were is up to date still.
#[test]
fn a_profile_or_pocket_cuts_the_passes_it_sets() {
    let (mut s, sketch) = routed_session();
    for (cmd, extra) in [("routing.toolpath.profile", json!({})), ("routing.toolpath.pocket", json!({"style": "raster", "edge_pass": "none"}))] {
        let mut p = json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0, "ramp_angle_deg": 0.0});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let id = run(&mut s, cmd, p)["toolpath"]["id"].clone();
        let levels = |s: &mut Session, set: Value| {
            let mut set = set;
            set["id"] = id.clone();
            run(s, cmd, set);
            let mut seen: Vec<f64> = Vec::new();
            for op in run(s, "routing.toolpath.paths", json!({"toolpath": id}))["ops"].as_array().unwrap() {
                for z in pass_levels(op) {
                    if seen.last().is_none_or(|last| (last - z).abs() > 1e-9) {
                        seen.push(z);
                    }
                }
            }
            seen
        };
        assert_eq!(levels(&mut s, json!({})), [-3.0, -6.0], "{cmd}: by the tool");
        assert_eq!(levels(&mut s, json!({"passes": "count", "pass_count": 4})), [-1.5, -3.0, -4.5, -6.0], "{cmd}: four");
        assert_eq!(levels(&mut s, json!({"passes": "last", "last_pass": 0.5})), [-2.75, -5.5, -6.0], "{cmd}: thin last");
        assert_eq!(levels(&mut s, json!({"passes": "each", "pass_depths": [1.0, 5.0]})), [-1.0, -5.0, -6.0], "{cmd}: each");
        for (bad, why) in [
            (json!({"passes": "count", "pass_count": 0}), "pass_count"),
            (json!({"passes": "last", "last_pass": 6.0}), "the last pass must be"),
            (json!({"passes": "each", "pass_depths": []}), "list the depth"),
            (json!({"passes": "each", "pass_depths": [3.0, 2.0]}), "each deeper"),
            (json!({"passes": "each", "pass_depths": [2.0, 7.0]}), "deeper than the cut"),
        ] {
            let mut bad = bad;
            bad["id"] = id.clone();
            let e = refuse(&mut s, cmd, bad);
            assert!(e.contains(why), "{cmd}: {e}");
        }
        // Back to the tool's passes: the count, the last pass and the depths left in it cut
        // nothing, so its fingerprint is the one it had before passes could be set.
        run(&mut s, cmd, json!({"id": id, "passes": "tool"}));
        run(&mut s, "routing.toolpath.regenerate", json!({"toolpath": id, "wait": true}));
        let tp = run(&mut s, "routing.list", json!({}))["toolpaths"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone();
        let kind = &tp["kind"];
        assert_eq!((kind["passes"].as_str(), kind["pass_count"].as_u64()), (Some("tool"), Some(4)), "{cmd}: the values are kept");
        assert_eq!(tp["state"], "up_to_date");
    }
}

#[test]
fn profile_toolpath_measures_the_cut_through_paths() {
    let (mut s, sketch) = routed_session();
    let created =
        run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0, "ramp_angle_deg": 0.0}));
    assert_eq!(created["toolpath"]["name"], "Profile 1", "the name not given: the next free one");
    assert_eq!(created["toolpath"]["kind"]["type"], "profile");
    assert_eq!(created["toolpath"]["state"], "never_computed");
    assert_eq!(created["toolpath"]["sources"], 1);
    let id = created["toolpath"]["id"].as_u64().expect("a toolpath has an id");

    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": id.to_string()}));
    assert_eq!(paths["name"], "Profile 1");
    assert!((paths["deepest"].as_f64().unwrap() - 6.0).abs() < 1e-9, "{}", paths["deepest"]);
    assert!(paths["checks"].as_array().unwrap().is_empty(), "nothing the tools could not give: {paths}");
    let ops = paths["ops"].as_array().unwrap();
    assert_eq!(ops.len(), 1, "one operation for the one region");
    let op = &ops[0];
    assert_eq!(op["name"], "Profile 1", "the single-operation kind takes the toolpath's name");
    assert_eq!(op["tool"], "Bit", "the tool is the design's, as picked");
    assert_eq!(op["tool_kind"], "end_mill");
    assert!((op["diameter"].as_f64().unwrap() - 3.175).abs() < 1e-12);
    assert_eq!(op["dwell_s"], 0.0);
    assert!(op["warnings"].as_array().unwrap().is_empty());

    // Two passes: 6 mm in steps of at most the tool's 3 mm a pass, each a full lap.
    let passes = op["passes"].as_array().unwrap();
    assert_eq!(passes.len(), 2, "pass_depths(6, 3)");
    // A plunge (angle 0): every move of a pass sits at that pass's depth; no travel inside the
    // result (the writer adds the moves between passes).
    for (i, pass) in passes.iter().enumerate() {
        let z = -3.0 * (i as f64 + 1.0);
        for m in pass["moves"].as_array().unwrap() {
            assert!((m["to"][2].as_f64().unwrap() - z).abs() < 1e-9, "pass {i}: {m}");
            assert_eq!(m["rapid"], false, "every move of a cut pass is a cut");
        }
    }
    // Extents: the rectangle offset outside by the tool's radius. The straight runs of the offset
    // ring are exact, and the corner arcs' extremes are their tangent points, which the chord
    // sampling keeps: X and Y reach exactly -1.5875 and 100 + 1.5875 (50 + 1.5875).
    let (xmin, xmax, ymin, ymax, _, _) = extents(op);
    assert!((xmin + 1.5875).abs() < 1e-6, "{xmin}");
    assert!((xmax - 101.5875).abs() < 1e-6, "{xmax}");
    assert!((ymin + 1.5875).abs() < 1e-6, "{ymin}");
    assert!((ymax - 51.5875).abs() < 1e-6, "{ymax}");
    // Cut length: two laps of the offset ring. The ring's true perimeter is the rectangle's
    // 2 x (100 + 50) plus the four corner arcs — one full circle of the radius: 300 +
    // 2 pi x 1.5875 = 309.9746, so two laps are 619.9491 mm. The arcs are chords (17 per
    // corner at the 0.15 mm step), which fall a hair inside: a hair over 619.9, under the
    // analytic value.
    let cut = paths["cut_length"].as_f64().unwrap();
    let analytic = 2.0 * (2.0 * (100.0 + 50.0) + 2.0 * std::f64::consts::PI * 1.5875);
    assert!(cut > analytic - 0.05 && cut <= analytic + 1e-6, "{cut} against {analytic}");
}

#[test]
fn laser_profile_toolpath_computes_through_paths() {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 300.0, "passes": 2}));
    let created = run(&mut s, "routing.toolpath.laser_profile", json!({"tool": "Diode", "sources": all_profiles(sketch), "bridges": 0}));
    assert_eq!(created["toolpath"]["name"], "Laser Profile 1", "the name not given: the next free one");
    assert_eq!(created["toolpath"]["kind"]["type"], "laser_profile");
    assert_eq!(created["toolpath"]["state"], "never_computed");
    assert_eq!(created["toolpath"]["sources"], 1);
    let id = created["toolpath"]["id"].as_u64().expect("a toolpath has an id");

    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": id.to_string()}));
    assert_eq!(paths["name"], "Laser Profile 1");
    assert!(paths["checks"].as_array().unwrap().is_empty(), "nothing the tools could not give: {paths}");
    let ops = paths["ops"].as_array().unwrap();
    assert_eq!(ops.len(), 1, "one operation for the one region");
    let op = &ops[0];
    assert_eq!(op["name"], "Laser Profile 1", "the single-operation kind takes the toolpath's name");
    assert_eq!(op["tool"], "Diode", "the tool is the design's, as picked");
    assert_eq!(op["tool_kind"], "laser");
    assert!((op["diameter"].as_f64().unwrap() - 0.1).abs() < 1e-12, "the kerf is the tool's diameter");

    // The laser cuts through in one go: two passes (the tool's), every move at Z 0.
    let passes = op["passes"].as_array().unwrap();
    assert_eq!(passes.len(), 2, "the tool's 2 passes round the one region");
    for (i, pass) in passes.iter().enumerate() {
        for m in pass["moves"].as_array().unwrap() {
            assert_eq!(m["to"][2].as_f64().unwrap(), 0.0, "pass {i}: the laser never moves Z: {m}");
            assert_eq!(m["rapid"], false, "every move of a cut pass is a cut");
        }
    }
    // Extents: the rectangle offset outside by half the kerf (0.05). Both a miter and a rounded
    // corner reach the same extremes, and the offset ring's straight runs are exact.
    let (xmin, xmax, ymin, ymax, _, _) = extents(op);
    assert!((xmin + 0.05).abs() < 1e-6, "{xmin}");
    assert!((xmax - 100.05).abs() < 1e-6, "{xmax}");
    assert!((ymin + 0.05).abs() < 1e-6, "{ymin}");
    assert!((ymax - 50.05).abs() < 1e-6, "{ymax}");
}

/// A Laser Profile hatch-fills its shape, runs on past each line's ends with the laser off, and
/// goes over the whole toolpath again, through the command and into the laser's program.
#[test]
fn a_laser_profile_hatch_fills_overscans_and_repeats() {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.job_setup", json!({"thickness": 3.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 300.0, "power_pct": 80.0, "passes": 1}));
    let made = run(
        &mut s,
        "routing.toolpath.laser_profile",
        json!({"tool": "Diode", "sources": all_profiles(sketch), "bridges": 0, "fill": "hatch", "fill_spacing": 5.0, "overscan": 2.0, "repeats": 2}),
    );
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"].to_string()}));
    let passes = paths["ops"][0]["passes"].as_array().unwrap();
    // 49.9 mm across inside the kerf at 5 mm: 10 lines, then the outline; twice over.
    assert_eq!(passes.len(), 22, "{}", passes.len());
    let first = passes[0]["moves"].as_array().unwrap();
    assert_eq!(first.len(), 4, "dark, dark, lit, dark: {first:?}");
    assert!(first[0]["to"][2].as_f64().unwrap() > 0.0 && first[2]["to"][2].as_f64().unwrap() == 0.0);
    let program = run(&mut s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    // The overscan's runs at no power, the line at the laser's, the program never moving Z.
    let dark_lines = program.lines().filter(|l| l.starts_with("G1 ") && l.contains(" S0")).count();
    // Each line: the G0 to its overscan's start, then dark onto it and dark off its end.
    assert_eq!(dark_lines, 2 * 10 * 2, "two dark runs a line, ten lines, twice:\n{program}");
    assert!(program.contains(" S800"), "the power back on the lines");
    assert!(!program.lines().any(|l| l.starts_with('G') && l.contains(" Z")), "no Z");
    // Refusals: a fill of no spacing, no fill and no outline, repeats out of range.
    for bad in [json!({"fill": "hatch", "fill_spacing": 0.0}), json!({"fill_only": true}), json!({"repeats": 0}), json!({"repeats": 101})] {
        let mut p = json!({"tool": "Diode", "sources": all_profiles(sketch), "bridges": 0});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert!(s.execute("routing.toolpath.laser_profile", &p).is_err(), "{bad} refused");
    }
}

/// A square cut out by the laser starts in its corner, where its lead has no room; started at the
/// middle of its bottom edge, the lead runs. Nearest the tool and places picked are the router's,
/// refused, leaving the design as it was.
#[test]
fn a_laser_cut_out_started_along_an_edge_gets_its_lead() {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.job_setup", json!({"thickness": 3.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 300.0, "power_pct": 80.0, "passes": 1}));
    let base = json!({"tool": "Diode", "sources": all_profiles(sketch), "bridges": 0, "side": "inside", "lead": "straight", "lead_length": 5.0, "lead_out": true});
    let warnings = |s: &mut Session, extra: Value| {
        let mut p = base.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let made = run(s, "routing.toolpath.laser_profile", p);
        let paths = run(s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"].to_string()}));
        paths["ops"][0]["warnings"].to_string()
    };
    assert!(warnings(&mut s, json!({})).contains("no room for a lead"), "the corner start");
    let along = warnings(&mut s, json!({"start_at": "bottom"}));
    assert!(!along.contains("no room for a lead"), "{along}");
    let before = serde_json::to_string(&*s.doc).unwrap();
    for bad in ["nearest", "picked"] {
        let mut p = base.clone();
        p["start_at"] = json!(bad);
        assert!(s.execute("routing.toolpath.laser_profile", &p).is_err(), "{bad} refused");
    }
    assert_eq!(serde_json::to_string(&*s.doc).unwrap(), before, "nothing made");
}

/// The laser's settings are saved in the CNC Setup, apart from the machine's own fields, and
/// its files are written with them: full power at S255 and M3 here, in one undo step, saved with
/// the design; `null` puts back the defaults; a full-power S out of range is refused, leaving the
/// design as it was.
#[test]
fn the_machine_setup_saves_the_lasers_settings_and_its_file_uses_them() {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.job_setup", json!({"thickness": 3.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 300.0, "power_pct": 80.0, "passes": 1}));
    run(&mut s, "routing.toolpath.laser_profile", json!({"tool": "Diode", "sources": all_profiles(sketch), "bridges": 0}));
    let program = |s: &mut Session| run(s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    assert_eq!(run(&mut s, "routing.machine_setup", json!({}))["laser"], Value::Null, "none saved");
    let before = program(&mut s);
    assert!(before.contains("M4 S0") && before.contains("S800 ") && before.contains("M17"), "the defaults:\n{before}");

    let r = run(&mut s, "routing.machine_setup", json!({"laser": {"s_max": 255.0, "dynamic_power": false}}));
    assert_eq!(r["laser"], json!({"s_max": 255.0, "dynamic_power": false, "enable_steppers": true, "air_assist_codes": false, "return_home": true}));
    assert_eq!(r["machine"], Value::Null, "the machine's own fields are not written");
    let after = program(&mut s);
    assert!(after.contains("M3 S0") && after.contains("S204 ") && !after.contains("S800"), "80% of S255, M3:\n{after}");
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(back.routing, s.doc.routing, "saved with the design");

    // Written over what is held; a bad S leaves it as it was.
    run(&mut s, "routing.machine_setup", json!({"safe_z": 8.0, "laser": {"return_home": false}}));
    let held = s.doc.routing.as_ref().unwrap().setup.laser.unwrap();
    assert_eq!((held.s_max, held.return_home), (255.0, false));
    for bad in [json!({"s_max": 0.0}), json!({"s_max": 200_000.0}), json!({"power": 1})] {
        let e = refuse(&mut s, "routing.machine_setup", json!({"laser": bad}));
        assert!(e.contains("S must be 1 to 100000") || e.contains("unknown field"), "{e}");
        assert_eq!(s.doc.routing.as_ref().unwrap().setup.laser, Some(held));
    }

    // One undo step each.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.routing.as_ref().unwrap().setup.laser.map(|l| l.return_home), Some(true));
    run(&mut s, "routing.machine_setup", json!({"laser": null}));
    assert_eq!(s.doc.routing.as_ref().unwrap().setup.laser, None, "null: the defaults again");
    assert_eq!(program(&mut s), before);
}

#[test]
fn laser_profile_refuses_a_router_tool() {
    let (mut s, sketch) = routed_session();
    // The session's tool is an end mill: a laser profile must refuse it, with the model's own
    // message, and the design is unchanged.
    let before = s.doc.to_json();
    match s.execute("routing.toolpath.laser_profile", &json!({"tool": "Bit", "sources": all_profiles(sketch)})) {
        Err(crate::EngineError::BadParams { .. }) => {}
        other => panic!("a laser profile with a router tool should be refused: {other:?}"),
    }
    assert_eq!(s.doc.to_json(), before, "the refusal leaves the design unchanged");
}

/// The laser's own rows — how it comes onto its cuts and off again, the overcut, and this
/// toolpath's power and feed over the tool's — take the values they hold and refuse the ones they
/// cannot, as the Profile's rows do, and a good set is held as given.
#[test]
fn hostile_laser_settings_never_panic() {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 300.0, "power_pct": 80.0, "passes": 1}));
    let made = run(&mut s, "routing.toolpath.laser_profile", json!({"tool": "Diode", "sources": all_profiles(sketch), "bridges": 0}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    for (key, bad) in [
        ("lead", json!("wavy")),
        ("lead_length", json!(-1.0)),
        ("lead_angle_deg", json!(720.0)),
        ("lead_radius", json!(-3.0)),
        ("lead_out", json!("yes")),
        ("overcut", json!(-1.0)),
        ("power_pct", json!(101.0)),
        ("power_pct", json!(-1.0)),
        ("power_pct", json!("half")),
        ("feed", json!(-1.0)),
        ("feed", json!("fast")),
    ] {
        let mut p = json!({"id": id});
        p[key] = bad;
        refuse(&mut s, "routing.toolpath.laser_profile", p);
    }
    // The good set, on the toolpath it updates: held as given.
    let good = run(
        &mut s,
        "routing.toolpath.laser_profile",
        json!({"id": id, "lead": "arc", "lead_length": 4.0, "lead_angle_deg": 30.0, "lead_radius": 2.0, "lead_out": true, "overcut": 0.2, "power_pct": 60.0, "feed": 750.0}),
    );
    let kind = &good["toolpath"]["kind"];
    assert_eq!(
        (
            kind["lead"].as_str(),
            kind["lead_length"].as_f64(),
            kind["lead_angle_deg"].as_f64(),
            kind["lead_radius"].as_f64(),
            kind["lead_out"].as_bool(),
            kind["overcut"].as_f64(),
            kind["power_pct"].as_f64(),
            kind["feed"].as_f64(),
        ),
        (Some("arc"), Some(4.0), Some(30.0), Some(2.0), Some(true), Some(0.2), Some(60.0), Some(750.0)),
        "the good set is held as given"
    );
}

/// A toolpath's power and feed over the tool's reach the file: 50% of the machine's S1000 goes as
/// S500 and the toolpath's 900 as F900, on each pass's first cut and in the operation's comment —
/// not the tool's own 80% and 300.
#[test]
fn the_lasers_power_and_feed_overrides_reach_the_file() {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.job_setup", json!({"thickness": 3.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 300.0, "power_pct": 80.0, "passes": 1}));
    run(
        &mut s,
        "routing.toolpath.laser_profile",
        json!({"tool": "Diode", "sources": all_profiles(sketch), "bridges": 0, "power_pct": 50.0, "feed": 900.0}),
    );
    let program = run(&mut s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    assert!(program.contains("S500 F900"), "the override on the pass's first cut:\n{program}");
    assert!(program.contains("50% at 900 mm/min"), "the operation's comment:\n{program}");
    assert!(!program.contains("S800") && !program.contains("F300"), "the tool's own power and speed are over:\n{program}");
}

#[test]
fn pocket_toolpath_clears_the_region_through_paths() {
    let (mut s, sketch) = routed_session();
    let created =
        run(&mut s, "routing.toolpath.pocket", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0, "ramp_angle_deg": 0.0}));
    assert_eq!(created["toolpath"]["name"], "Pocket 1");
    assert_eq!(created["toolpath"]["kind"]["type"], "pocket");
    let id = created["toolpath"]["id"].as_u64().unwrap();

    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": id.to_string()}));
    assert!((paths["deepest"].as_f64().unwrap() - 6.0).abs() < 1e-9, "{}", paths["deepest"]);
    let op = &paths["ops"][0];
    // Extents: the outermost clearing loop, the tool centre one radius inside the wall — the
    // region inset by 1.5875 (100 - 1.5875 = 98.4125, 50 - 1.5875 = 48.4125), sharp corners (an
    // inward offset of a rectangle keeps them).
    let (xmin, xmax, ymin, ymax, _, _) = extents(op);
    assert!((xmin - 1.5875).abs() < 1e-6, "{xmin}");
    assert!((xmax - 98.4125).abs() < 1e-6, "{xmax}");
    assert!((ymin - 1.5875).abs() < 1e-6, "{ymin}");
    assert!((ymax - 48.4125).abs() < 1e-6, "{ymax}");
    // Depth 6 in steps of at most the tool's 3 mm a pass, so the two depth passes at -3 and -6;
    // a plunge, so every move sits at one of them and both depths appear.
    let passes = op["passes"].as_array().unwrap();
    assert!(passes.len() >= 2, "at least the two depth passes: {}", passes.len());
    let mut zs: Vec<f64> = Vec::new();
    for pass in passes {
        for m in pass["moves"].as_array().unwrap() {
            let z = m["to"][2].as_f64().unwrap();
            assert!((z + 3.0).abs() < 1e-9 || (z + 6.0).abs() < 1e-9, "{m}");
            zs.push(z);
        }
    }
    assert!(zs.iter().any(|z| (z + 3.0).abs() < 1e-9), "the shallow depth pass: {zs:?}");
    assert!(zs.iter().any(|z| (z + 6.0).abs() < 1e-9), "the deep depth pass: {zs:?}");
    assert!((paths["cut_length"].as_f64().unwrap()) > 0.0);
}

/// A session with a Ø 3.175 end mill and a solved sketch drawn by `shapes`; the sketch's id and
/// the curves bounding each of its closed profiles, for picking them one by one.
fn drawn_session(shapes: &[(&str, Value)]) -> (Session, u64, Vec<Value>) {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Shapes"}));
    let sketch = made["sketch"].as_u64().unwrap();
    for (command, params) in shapes {
        run(&mut s, command, params.clone());
    }
    run(&mut s, "sketch.finish", json!({}));
    let seen = run(&mut s, "sketch.inspect", json!({"sketch": sketch}));
    let profiles = seen["profiles"].as_array().unwrap().iter().map(|p| p["curves"].clone()).collect();
    (s, sketch, profiles)
}

/// The lines a pocket of `sources` cuts, one depth pass, plunging: each pass's moves end to end.
fn pocket_cuts(s: &mut Session, sources: Value) -> Vec<[[f64; 2]; 2]> {
    let made = run(s, "routing.toolpath.pocket", json!({"tool": "Bit", "sources": sources, "depth": 3.0, "ramp_angle_deg": 0.0}));
    let paths = run(s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"].to_string()}));
    let mut cuts = Vec::new();
    for pass in paths["ops"][0]["passes"].as_array().unwrap() {
        let at = |m: &Value| [m["to"][0].as_f64().unwrap(), m["to"][1].as_f64().unwrap()];
        let moves = pass["moves"].as_array().unwrap();
        cuts.extend(moves.windows(2).filter(|w| w[1]["rapid"] == false).map(|w| [at(&w[0]), at(&w[1])]));
    }
    cuts
}

/// How near the tool's centre comes to `p`: within its radius, the material there is cut.
fn nearest(cuts: &[[[f64; 2]; 2]], p: [f64; 2]) -> f64 {
    let to = |[a, b]: &[[f64; 2]; 2]| {
        let d = [b[0] - a[0], b[1] - a[1]];
        let l2 = d[0] * d[0] + d[1] * d[1];
        let t = if l2 == 0.0 { 0.0 } else { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0) };
        let off = [a[0] + t * d[0] - p[0], a[1] + t * d[1] - p[1]];
        (off[0] * off[0] + off[1] * off[1]).sqrt()
    };
    cuts.iter().map(to).fold(f64::INFINITY, f64::min)
}

/// A pocket of touching profiles clears the outline they make together. A slot (25.8 between its
/// centres, 20.1 wide), a 60 x 5.5 bar along it and a 16 x 8 block in its middle: the lines inside
/// the shape bound nothing. Cleared one by one, each profile stops the tool's centre its radius
/// short of every line, and leaves its corners.
#[test]
fn a_pocket_of_touching_profiles_clears_their_joined_outline() {
    let (mut s, sketch, profiles) = drawn_session(&[
        ("sketch.slot.center_to_center", json!({"p0": [0, 0], "p1": [25.8, 0], "width": 20.1})),
        ("sketch.rectangle.two_point", json!({"p0": [-17.1, -2.75], "p1": [42.9, 2.75]})),
        ("sketch.rectangle.two_point", json!({"p0": [4.9, -4.0], "p1": [20.9, 4.0]})),
    ]);
    assert!(profiles.len() >= 7, "the lines divide the shape: {profiles:?}");
    const R: f64 = 1.5875;
    let one_by_one: Vec<Value> = profiles.iter().map(|p| json!({"type": "profiles", "sketch": sketch, "loops": [p]})).collect();
    for (how, sources) in [
        ("every profile", all_profiles(sketch)),
        ("all picked in one source", json!([{"type": "profiles", "sketch": sketch, "loops": profiles}])),
        ("a source each", json!(one_by_one)),
    ] {
        let cuts = pocket_cuts(&mut s, sources);
        // The tool crosses each inside line: the block's sides and ends, the bar's sides and the
        // slot's round ends. Its centre comes nearer than its radius (1.27 mm between loops); one
        // that only follows the line stays the radius away.
        for p in
            [[12.9, 4.0], [12.9, -4.0], [4.9, 0.0], [4.9, 3.5], [20.9, -3.5], [0.0, 2.75], [0.0, -2.75], [25.8, 2.75], [-10.05, 0.0], [35.85, 0.0]]
        {
            let near = nearest(&cuts, p);
            assert!(near < 1.4, "{how}: the line at {p:?} is not crossed, the tool's centre no nearer than {near}");
        }
        // And the outline holds: the bar's ends, the slot's sides, and the corners where the
        // bar's sides (y = 2.75) leave the slot's round ends (x = -sqrt(10.05^2 - 2.75^2)).
        let xs = || cuts.iter().flatten().map(|p| p[0]);
        let ys = || cuts.iter().flatten().map(|p| p[1]);
        let (x0, x1) = (xs().fold(f64::INFINITY, f64::min), xs().fold(f64::NEG_INFINITY, f64::max));
        let (y0, y1) = (ys().fold(f64::INFINITY, f64::min), ys().fold(f64::NEG_INFINITY, f64::max));
        assert!((x0 + 17.1 - R).abs() < 1e-3 && (x1 - 42.9 + R).abs() < 1e-3, "{how}: {x0}..{x1}");
        assert!((y0 + 10.05 - R).abs() < 0.01 && (y1 - 10.05 + R).abs() < 0.01, "{how}: {y0}..{y1}");
        let corner = (10.05_f64 * 10.05 - 2.75 * 2.75).sqrt();
        for p in [[-corner, 2.75], [-corner, -2.75], [25.8 + corner, 2.75], [25.8 + corner, -2.75]] {
            let near = nearest(&cuts, p);
            assert!((near - R).abs() < 0.01, "{how}: the tool passes the corner {p:?} at its radius, not {near}");
        }
    }
}

/// Shapes drawn apart still join: two rectangles side by side, each with its own line along the
/// edge they share (one longer than the other), and two that overlap.
#[test]
fn a_pocket_joins_rectangles_that_each_have_their_own_line() {
    let rect = |p0: [i32; 2], p1: [i32; 2]| ("sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    for (how, shapes, inside) in [
        ("side by side", [rect([0, 0], [20, 20]), rect([20, -10], [40, 30])], vec![[20.0, 10.0]]),
        ("overlapping", [rect([0, 0], [25, 20]), rect([15, 5], [40, 30])], vec![[25.0, 12.0], [15.0, 12.0], [20.0, 5.0], [20.0, 20.0]]),
    ] {
        let (mut s, sketch, profiles) = drawn_session(&shapes);
        for sources in [all_profiles(sketch), json!([{"type": "profiles", "sketch": sketch, "loops": profiles}])] {
            let cuts = pocket_cuts(&mut s, sources);
            for p in &inside {
                assert!(nearest(&cuts, *p) < 1.4, "{how}: the line at {p:?} is crossed, not {} away", nearest(&cuts, *p));
            }
        }
    }
}

/// How near any cutting move of `op` comes to `p`, seen from above.
fn nearest_cut(op: &Value, p: [f64; 2]) -> f64 {
    let pts = cut_points(op);
    let cuts: Vec<[[f64; 2]; 2]> = pts.windows(2).map(|w| [[w[0][0], w[0][1]], [w[1][0], w[1][1]]]).collect();
    nearest(&cuts, p)
}

/// Every toolpath that cuts closed shapes follows the outline touching
/// profiles make together, as a pocket clears it: a profile, outside or inside, a V-carve and
/// a chamfer of two squares side by side never run along the line between them. Each square cut by
/// itself, the tool comes within its radius of the line's middle (and the V-carve to its ends).
#[test]
fn touching_profiles_are_cut_as_their_joined_outline() {
    let rect = |p0: [i32; 2], p1: [i32; 2]| ("sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    let (mut s, sketch, profiles) = drawn_session(&[rect([0, 0], [20, 20]), rect([20, 0], [40, 20])]);
    assert!(profiles.len() >= 2, "two squares: {profiles:?}");
    run(&mut s, "routing.tool.add", json!({"name": "V90", "kind": "v_bit", "diameter": 12.7, "angle_deg": 90.0, "pass_depth": 10.0}));
    let picked = json!([{"type": "profiles", "sketch": sketch, "loops": profiles}]);
    for sources in [all_profiles(sketch), picked] {
        for side in ["outside", "inside"] {
            let p = json!({"tool": "Bit", "sources": sources, "depth": 3.0, "side": side, "ramp_angle_deg": 0.0});
            let op = computed_op(&mut s, "routing.toolpath.profile", p);
            let near = nearest_cut(&op, [20.0, 10.0]);
            assert!(near > 5.0, "{side} profile: the line between the squares is cut, the tool {near} from its middle");
        }
        let op = computed_op(&mut s, "routing.toolpath.vcarve", json!({"tool": "V90", "sources": sources, "max_depth": 10.0}));
        let near = nearest_cut(&op, [20.0, 0.0]);
        assert!(near > 5.0, "V-carve: carved toward the line's end, {near} from it");
        let op = computed_op(&mut s, "routing.toolpath.chamfer", json!({"tool": "V90", "sources": sources, "width": 2.0}));
        let near = nearest_cut(&op, [20.0, 10.0]);
        assert!(near > 5.0, "chamfer: the line between the squares is chamfered, {near} from its middle");
    }
}

/// A ring picked alone keeps its hole: its outside profile runs round the hole too, inside it, as
/// the disk in the hole's is outside it.
#[test]
fn a_ring_profiled_alone_keeps_its_hole() {
    const R: f64 = 1.5875;
    let (mut s, sketch, profiles) = drawn_session(&[
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 20})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 8})),
    ]);
    let mut nears: Vec<f64> = profiles
        .iter()
        .map(|one| {
            let sources = json!([{"type": "profiles", "sketch": sketch, "loops": [one]}]);
            let p = json!({"tool": "Bit", "sources": sources, "depth": 3.0, "side": "outside", "ramp_angle_deg": 0.0});
            nearest_cut(&computed_op(&mut s, "routing.toolpath.profile", p), [0.0, 0.0])
        })
        .collect();
    nears.sort_by(f64::total_cmp);
    assert_eq!(nears.len(), 2, "a ring and a disk: {profiles:?}");
    assert!((nears[0] - (8.0 - R)).abs() < 0.05 && (nears[1] - (8.0 + R)).abs() < 0.05, "{nears:?}");
}

/// An engraved "O" is filled as a ring: the disk in its hole shares the hole's line with it, but
/// is nested in it, so it is left out before touching shapes are joined, and its middle stays
/// unfilled.
#[test]
fn an_engraved_rings_fill_leaves_its_hole_empty() {
    let (mut s, sketch, _) = drawn_session(&[
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 20})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 8})),
    ]);
    run(&mut s, "routing.tool.add", json!({"name": "V90", "kind": "v_bit", "diameter": 12.7, "angle_deg": 90.0}));
    let p = json!({"tool": "V90", "sources": all_profiles(sketch), "depth": 0.3, "fill": "raster"});
    let op = computed_op(&mut s, "routing.toolpath.quick_engrave", p);
    // The feed moves, not their ends: a fill row runs from edge to edge.
    let mut cuts: Vec<[[f64; 2]; 2]> = Vec::new();
    for pass in op["passes"].as_array().unwrap() {
        let at = |m: &Value| [m["to"][0].as_f64().unwrap(), m["to"][1].as_f64().unwrap()];
        let moves = pass["moves"].as_array().unwrap();
        cuts.extend(moves.windows(2).filter(|w| w[1]["rapid"] == false).map(|w| [at(&w[0]), at(&w[1])]));
    }
    let mid = |[a, b]: &[[f64; 2]; 2]| {
        let (x, y) = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
        (x * x + y * y).sqrt()
    };
    assert!(cuts.iter().any(|c| mid(c) > 9.0 && mid(c) < 19.0), "the ring is filled");
    let inside = nearest(&cuts, [0.0, 0.0]);
    // The hole's line is cut as chords, a little inside the circle; a filled hole is cut through
    // its middle.
    assert!(inside > 8.0 - 0.05, "nothing is cut inside the hole's line, the nearest {inside} from the middle");
}

/// A session with one rectangle from `p0` to `p1` and a pocket of it called P.
fn pocketed(p0: [f64; 2], p1: [f64; 2]) -> Session {
    let (mut s, sketch, _) = drawn_session(&[("sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}))]);
    run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "rpm": 18000, "feed": 1000, "plunge_feed": 300}));
    run(&mut s, "routing.toolpath.pocket", json!({"name": "P", "tool": "Bit", "sources": all_profiles(sketch), "depth": 3.0, "ramp_angle_deg": 0.0}));
    s
}

/// The middle of what the exported program cuts, from its feed moves, and its warnings.
fn cut_middle(s: &mut Session, params: Value) -> ([f64; 2], Vec<Value>) {
    let r = run(s, "routing.export_gcode", params);
    let word = |l: &str, w: char| l.split_whitespace().find_map(|t| t.strip_prefix(w)).and_then(|n| n.parse::<f64>().ok());
    let mut at = [0.0; 2];
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for line in r["files"][0]["gcode"].as_str().unwrap().lines().filter(|l| l.starts_with('G')) {
        at = [word(line, 'X').unwrap_or(at[0]), word(line, 'Y').unwrap_or(at[1])];
        if line.starts_with("G1 ") {
            for i in 0..2 {
                (lo[i], hi[i]) = (lo[i].min(at[i]), hi[i].max(at[i]));
            }
        }
    }
    assert!(lo[0] < hi[0], "the program cuts");
    ([(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0], r["warnings"].as_array().unwrap().clone())
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 2e-3 && (a[1] - b[1]).abs() < 2e-3
}

/// Every zero point, and where it is across a box and up it.
const POINTS: [(&str, [f64; 2]); 5] =
    [("lower_left", [0.0, 0.0]), ("lower_right", [1.0, 0.0]), ("upper_left", [0.0, 1.0]), ("upper_right", [1.0, 1.0]), ("center", [0.5, 0.5])];

/// With no size set, X0 Y0 is the chosen point of the part's box wherever the part is drawn; with a
/// size and position set, the chosen point of that box.
#[test]
fn the_zero_is_the_chosen_point_of_the_box_wherever_the_part_is_drawn() {
    for at in [[-30.0, -10.0], [0.0, 0.0], [200.0, 70.0], [-500.0, 33.0]] {
        let mut s = pocketed(at, [at[0] + 60.0, at[1] + 20.0]);
        run(&mut s, "routing.job_setup", json!({"thickness": 18.0}));
        // The box's size, and how far its corner lies from the part's.
        for (size, [dx, dy]) in [(None, [0.0, 0.0]), (Some([100.0, 50.0]), [-30.0, -5.0]), (Some([60.0, 20.0]), [0.0, 0.0])] {
            if let Some([w, h]) = size {
                run(&mut s, "routing.job_setup", json!({"width": w, "height": h, "x": at[0] + dx, "y": at[1] + dy}));
            }
            let [w, h] = size.unwrap_or([60.0, 20.0]);
            for (point, [fx, fy]) in POINTS {
                run(&mut s, "routing.job_setup", json!({"datum": point}));
                let (middle, warnings) = cut_middle(&mut s, json!({}));
                assert!(near(middle, [30.0 - dx - fx * w, 10.0 - dy - fy * h]), "{at:?} {size:?} {point}: {middle:?}");
                assert!(warnings.is_empty(), "{warnings:?}");
            }
        }
    }
}

/// A size or a position given is kept, from the box the material was; asking for both the part's
/// box and a given one is refused.
#[test]
fn a_size_or_a_position_given_is_kept() {
    let mut s = pocketed([200.0, 70.0], [260.0, 90.0]);
    let of = |j: &Value| ["fit_to_part", "width", "height", "x", "y"].map(|k| j["job"][k].clone());
    let r = run(&mut s, "routing.job_setup", json!({"datum": "center"}));
    assert_eq!(of(&r), [json!(true), json!(60.0), json!(20.0), json!(200.0), json!(70.0)]);
    let r = run(&mut s, "routing.job_setup", json!({"width": 100.0}));
    assert_eq!(of(&r), [json!(false), json!(100.0), json!(20.0), json!(200.0), json!(70.0)]);
    // The centre of a box that is set is that box's, not the part's.
    assert!(near(cut_middle(&mut s, json!({})).0, [-20.0, 0.0]));
    let r = run(&mut s, "routing.job_setup", json!({"fit_to_part": true}));
    assert_eq!(of(&r), [json!(true), json!(60.0), json!(20.0), json!(200.0), json!(70.0)]);
    let e = s.execute("routing.job_setup", &json!({"fit_to_part": true, "x": 9.0})).unwrap_err().to_string();
    assert!(e.contains("not both"), "{e}");
}

/// The body under a pocket is the part: its middle is the zero, not the pocket's.
#[test]
fn a_pocket_in_a_plates_corner_is_measured_from_the_plates_middle() {
    let mut s = pocketed([10.0, 10.0], [30.0, 30.0]);
    run(&mut s, "solid.box", json!({"length": 200.0, "width": 100.0, "height": 18.0, "corner": [0.0, 0.0, -18.0]}));
    // Beside it, touching nothing that is cut: not the part.
    run(&mut s, "solid.box", json!({"length": 50.0, "width": 50.0, "height": 18.0, "corner": [500.0, 0.0, -18.0]}));
    run(&mut s, "routing.job_setup", json!({"datum": "center", "thickness": 18.0}));
    let (middle, _) = cut_middle(&mut s, json!({}));
    assert!(near(middle, [20.0 - 100.0, 20.0 - 50.0]), "{middle:?}");
}

/// A hidden body is not the part. With the plate under the pocket hidden, the material is the
/// pocket's own box and its middle the zero; shown again, the plate's.
#[test]
fn a_hidden_body_is_left_out_of_the_jobs_size() {
    let mut s = pocketed([10.0, 10.0], [30.0, 30.0]);
    run(&mut s, "solid.box", json!({"length": 200.0, "width": 100.0, "height": 18.0, "corner": [0.0, 0.0, -18.0]}));
    let plate = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    let size = |s: &mut Session| {
        let j = run(s, "routing.job_setup", json!({"datum": "center", "thickness": 18.0}))["job"].clone();
        [j["width"].as_f64().unwrap(), j["height"].as_f64().unwrap()]
    };
    assert_eq!(size(&mut s), [200.0, 100.0], "shown, the plate is the part");
    run(&mut s, "browser.visibility", json!({"items": [plate], "visible": false}));
    assert_eq!(size(&mut s), [20.0, 20.0], "hidden, the pocket is");
    let (middle, _) = cut_middle(&mut s, json!({}));
    assert!(near(middle, [0.0, 0.0]), "the zero is the pocket's middle: {middle:?}");
    run(&mut s, "browser.visibility", json!({"items": [plate], "visible": true}));
    assert_eq!(size(&mut s), [200.0, 100.0]);
    let (middle, _) = cut_middle(&mut s, json!({}));
    assert!(near(middle, [20.0 - 100.0, 20.0 - 50.0]), "the plate's middle again: {middle:?}");
}

/// Only what is hidden in the browser leaves the job's size. While a sketch is edited, a body a
/// later feature removes is not shown, yet it counts as it did; and Isolate is a way of looking:
/// the size stays what it was before the first Isolate, whichever bodies are isolated, until
/// Unisolate.
#[test]
fn neither_a_sketch_edit_nor_isolate_changes_the_jobs_size() {
    let size = |s: &mut Session| {
        let j = run(s, "routing.job_setup", json!({}))["job"].clone();
        [j["width"].as_f64().unwrap(), j["height"].as_f64().unwrap()]
    };
    // A plate, removed after the sketch `Edited`; rolled back to the sketch, the plate is there.
    let mut s = pocketed([10.0, 10.0], [30.0, 30.0]);
    run(&mut s, "routing.job_setup", json!({"datum": "center", "thickness": 18.0}));
    run(&mut s, "solid.box", json!({"length": 200.0, "width": 100.0, "height": 18.0, "corner": [0.0, 0.0, -18.0]}));
    let plate = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Edited"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.remove", json!({"bodies": [plate]}));
    assert_eq!(size(&mut s), [20.0, 20.0], "removed, the pocket is the part");
    run(&mut s, "timeline.roll_to", json!({"feature": "Edited"}));
    assert_eq!(size(&mut s), [200.0, 100.0], "rolled back, the plate is");
    run(&mut s, "sketch.edit", json!({"sketch": "Edited"}));
    assert!(s.body_removed_later(&plate) && !s.body_visible(&plate), "the sketch edit hides the plate");
    assert_eq!(size(&mut s), [200.0, 100.0], "and the size is as it was");
    run(&mut s, "sketch.finish", json!({}));

    // Isolate: a plate, and a block beside it hidden first.
    let mut s = pocketed([10.0, 10.0], [30.0, 30.0]);
    run(&mut s, "routing.job_setup", json!({"datum": "center", "thickness": 18.0}));
    run(&mut s, "solid.box", json!({"length": 200.0, "width": 100.0, "height": 18.0, "corner": [0.0, 0.0, -18.0]}));
    let plate = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "solid.box", json!({"length": 20.0, "width": 20.0, "height": 18.0, "corner": [300.0, 0.0, -18.0]}));
    let block = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "browser.visibility", json!({"items": [block], "visible": false}));
    assert_eq!(size(&mut s), [200.0, 100.0], "the hidden block is left out");
    for (isolated, why) in [(&block, "the block isolated stays out, the plate Isolate hid counts"), (&plate, "the plate isolated")] {
        run(&mut s, "select.set", json!({"items": [{"type": "body", "name": isolated}]}));
        run(&mut s, "browser.isolate", json!({}));
        assert!(s.body_visible(isolated), "{why}: isolated");
        assert_eq!(size(&mut s), [200.0, 100.0], "{why}");
    }
    run(&mut s, "browser.unisolate", json!({}));
    assert!(!s.body_visible(&block), "Unisolate hides the block again");
    assert_eq!(size(&mut s), [200.0, 100.0]);
}

/// A line engraved along a plate's very edge is cut on the plate: the plate is the part, as it is
/// for one inside it. One beside the plate is the part on its own.
#[test]
fn a_line_along_a_plates_edge_is_measured_from_the_plate() {
    for (x, want) in
        [(0.0, [200.0, 100.0, 0.0, 0.0]), (1.0, [200.0, 100.0, 0.0, 0.0]), (200.0, [200.0, 100.0, 0.0, 0.0]), (-5.0, [0.001, 40.0, -5.0, 20.0])]
    {
        let (mut s, sketch, _) = drawn_session(&[("sketch.line", json!({"points": [[x, 20.0], [x, 60.0]]}))]);
        run(&mut s, "solid.box", json!({"length": 200.0, "width": 100.0, "height": 18.0, "corner": [0.0, 0.0, -18.0]}));
        run(&mut s, "routing.tool.add", json!({"name": "V90", "kind": "v_bit", "diameter": 12.0, "angle_deg": 90.0}));
        run(&mut s, "routing.toolpath.quick_engrave", json!({"tool": "V90", "sources": all_profiles(sketch), "depth": 0.3}));
        let r = run(&mut s, "routing.job_setup", json!({"datum": "center", "thickness": 18.0}));
        let got = ["width", "height", "x", "y"].map(|k| r["job"][k].as_f64().unwrap());
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{x}: {got:?}");
    }
}

/// A 3D toolpath at another scale cuts another size, grown from a corner: the box is what is cut,
/// smaller or larger than the body, and on side 2 it grows from the corner that side does.
#[test]
fn a_scaled_models_box_is_what_is_cut() {
    for (scale, side, want) in [
        (1.0, 1, [40.0, 20.0, 10.0, 30.0]),
        (2.0, 1, [80.0, 40.0, 10.0, 30.0]),
        (0.5, 1, [20.0, 10.0, 10.0, 30.0]),
        (2.0, 2, [80.0, 40.0, 10.0, 10.0]),
    ] {
        let mut s = pocketed([0.0, 0.0], [60.0, 20.0]);
        run(&mut s, "routing.toolpath.delete", json!({"toolpath": "P"}));
        run(&mut s, "solid.box", json!({"length": 40.0, "width": 20.0, "height": 6.0, "corner": [10.0, 30.0, -6.0]}));
        run(
            &mut s,
            "routing.tool.add",
            json!({"name": "Ball", "kind": "ball_nose", "diameter": 6.0, "rpm": 18000, "feed": 1000, "plunge_feed": 300}),
        );
        let body = json!([{"type": "body", "name": "Body1"}]);
        let job = json!({"datum": "center", "thickness": 18.0, "job_type": "double_sided"});
        run(&mut s, "routing.job_setup", job);
        let cut = json!({"name": "F", "tool": "Ball", "sources": body, "scale": scale, "resolution": 1.0, "material_side": side});
        run(&mut s, "routing.toolpath.finishing_3d", cut);
        let r = run(&mut s, "routing.job_setup", json!({}));
        let got = ["width", "height", "x", "y"].map(|k| r["job"][k].as_f64().unwrap());
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{scale} {side}: {got:?}");
        // Cut round the model by the same on every side, to within a pass.
        let (middle, _) = cut_middle(&mut s, json!({}));
        assert!(middle.iter().all(|v| v.abs() < 1.5), "{scale} {side}: the zero is the cut's middle, not {middle:?} off it");
    }
}

/// A 3D cut over the whole material is cut again when the part's own box grows, as that is the
/// material; one round its model is not.
#[test]
fn a_cut_over_the_whole_material_follows_the_parts_box() {
    for (boundary, state) in [("around", "up_to_date"), ("material", "stale")] {
        let mut s = pocketed([0.0, 0.0], [60.0, 20.0]);
        run(&mut s, "routing.job_setup", json!({"thickness": 18.0}));
        run(&mut s, "solid.box", json!({"length": 40.0, "width": 20.0, "height": 6.0, "corner": [10.0, 0.0, -6.0]}));
        run(
            &mut s,
            "routing.tool.add",
            json!({"name": "Ball", "kind": "ball_nose", "diameter": 6.0, "rpm": 18000, "feed": 1000, "plunge_feed": 300}),
        );
        let cut = json!({"name": "F", "tool": "Ball", "sources": [{"type": "body", "name": "Body1"}], "resolution": 1.0, "boundary": boundary});
        run(&mut s, "routing.toolpath.finishing_3d", cut);
        run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
        let of = |s: &mut Session| {
            let listed = run(s, "routing.list", json!({}));
            listed["toolpaths"].as_array().unwrap().iter().find(|t| t["name"] == "F").unwrap()["state"].clone()
        };
        assert_eq!(of(&mut s), json!("up_to_date"), "{boundary}: computed");
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Far"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100.0, 40.0], "p1": [140.0, 60.0]}));
        run(&mut s, "sketch.finish", json!({}));
        let id = sketch["sketch"].as_u64().or(sketch["id"].as_u64()).or(sketch["feature"].as_u64()).unwrap();
        run(&mut s, "routing.toolpath.pocket", json!({"name": "Q", "tool": "Bit", "sources": all_profiles(id), "depth": 3.0, "ramp_angle_deg": 0.0}));
        assert_eq!(of(&mut s), json!(state), "{boundary}: after the box grew");
    }
}

/// Files exported apart share the zero, side 2 is turned over about the same middle, and a second
/// toolpath leaves the first up to date.
#[test]
fn every_file_of_a_fitted_job_shares_its_zero() {
    let mut s = pocketed([0.0, 0.0], [60.0, 20.0]);
    run(&mut s, "routing.job_setup", json!({"datum": "center", "thickness": 18.0, "job_type": "double_sided"}));
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Far"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [100.0, 40.0], "p1": [140.0, 60.0]}));
    run(&mut s, "sketch.finish", json!({}));
    let id = sketch["sketch"].as_u64().or(sketch["id"].as_u64()).or(sketch["feature"].as_u64()).unwrap();
    run(
        &mut s,
        "routing.toolpath.pocket",
        json!({"name": "Q", "tool": "Bit", "sources": all_profiles(id), "depth": 3.0, "ramp_angle_deg": 0.0, "material_side": 2}),
    );
    let listed = run(&mut s, "routing.list", json!({}));
    assert_eq!(listed["toolpaths"][0]["state"], json!("up_to_date"), "{listed}");
    // The part is 0..140 by 0..60: P's middle is 40 left of and 20 below it.
    assert!(near(cut_middle(&mut s, json!({"toolpaths": ["P"]})).0, [-40.0, -20.0]));
    // Q's is 50 right of and 20 above it, seen from above; turned end over end, 20 below.
    assert!(near(cut_middle(&mut s, json!({"toolpaths": ["Q"]})).0, [50.0, -20.0]));
}

/// A design saved before the part's box could be the material: one still at the size and place a
/// new job opened with had none set, and its export says the zero moved; any other keeps its box,
/// and a part outside it is said.
#[test]
fn a_design_from_before_keeps_the_box_it_was_given() {
    let saved = |job: Value| {
        let mut s = pocketed([200.0, 70.0], [260.0, 90.0]);
        run(&mut s, "routing.job_setup", job);
        let doc = std::sync::Arc::make_mut(&mut s.doc);
        doc.routing.as_mut().unwrap().setup.job.as_mut().unwrap().fit_to_part = None;
        s
    };
    let mut s = saved(json!({"datum": "center", "width": 300.0, "height": 200.0, "x": 0.0, "y": 0.0}));
    let (middle, warnings) = cut_middle(&mut s, json!({}));
    assert!(near(middle, [0.0, 0.0]), "{middle:?}");
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("the part's own box")), "{warnings:?}");
    let mut s = saved(json!({"datum": "center", "width": 400.0, "height": 200.0, "x": 0.0, "y": 0.0}));
    assert_eq!(cut_middle(&mut s, json!({})), ([30.0, -20.0], vec![]));
    let mut s = saved(json!({"datum": "center", "width": 60.0, "height": 20.0, "x": 0.0, "y": 0.0}));
    let (_, warnings) = cut_middle(&mut s, json!({}));
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("turn on Size to part")), "{warnings:?}");
}

/// A zero does not move unsaid: with a toolpath's source gone, the export is refused.
#[test]
fn a_fitted_job_with_a_lost_source_is_not_exported() {
    let mut s = pocketed([0.0, 0.0], [60.0, 20.0]);
    run(&mut s, "routing.job_setup", json!({"datum": "center"}));
    let doc = std::sync::Arc::make_mut(&mut s.doc);
    let job = &mut doc.routing.as_mut().unwrap().job;
    let mut lost = job.toolpaths[0].clone();
    lost.id = solidcraft_engine::feature_routing::ToolpathId(9_999);
    lost.name = "Lost".into();
    lost.enabled = false;
    lost.sources = vec![solidcraft_engine::feature_routing::SourceRef::Body { name: "Gone".into(), seen_pieces: vec![], picked_as: None }];
    job.toolpaths.push(lost);
    let e = s.execute("routing.export_gcode", &json!({"toolpaths": ["P"]})).unwrap_err().to_string();
    assert!(e.contains("cannot be worked out") && e.contains("Lost"), "{e}");
}

/// A ring keeps its island; picked with the disc that fills it, the two are one area.
#[test]
fn a_pocket_fills_a_rings_hole_only_when_it_is_picked_too() {
    let (mut s, sketch, profiles) = drawn_session(&[
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 20})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 8})),
    ]);
    assert_eq!(profiles.len(), 2, "{profiles:?}");
    let picked = |loops: &[Value]| json!([{"type": "profiles", "sketch": sketch, "loops": loops}]);
    // Every profile leaves nested ones out, as the counter of an "O" is.
    let island = pocket_cuts(&mut s, all_profiles(sketch));
    assert!(nearest(&island, [0.0, 0.0]) > 9.5, "8 and the radius: {}", nearest(&island, [0.0, 0.0]));
    let both = pocket_cuts(&mut s, picked(&profiles));
    assert!(nearest(&both, [0.0, 0.0]) <= 1.5875 && nearest(&both, [8.0, 0.0]) <= 1.5875, "the island and its edge are cut");
}

/// Two quarters of a square that meet only at its middle are two areas: nothing is cut through
/// the point they share, nor in the quarters not picked.
#[test]
fn a_pocket_of_profiles_that_meet_at_a_corner_keeps_both() {
    let (mut s, sketch, profiles) = drawn_session(&[
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]})),
        ("sketch.line", json!({"points": [[20, 0], [20, 40]]})),
        ("sketch.line", json!({"points": [[0, 20], [40, 20]]})),
    ]);
    assert_eq!(profiles.len(), 4, "{profiles:?}");
    let seen = run(&mut s, "sketch.inspect", json!({"sketch": sketch}));
    let quarter = |x: f64, y: f64| {
        let all = seen["profiles"].as_array().unwrap();
        let at = |p: &&Value| {
            let c = &p["centroid_sketch"];
            (c[0].as_f64().unwrap() - x).abs() < 1e-6 && (c[1].as_f64().unwrap() - y).abs() < 1e-6
        };
        all.iter().find(at).unwrap()["curves"].clone()
    };
    let pick = |loops: Value| json!([{"type": "profiles", "sketch": sketch, "loops": loops}]);
    let cuts = pocket_cuts(&mut s, pick(json!([quarter(10.0, 10.0), quarter(30.0, 30.0)])));
    assert!(nearest(&cuts, [10.0, 10.0]) <= 1.5875 && nearest(&cuts, [30.0, 30.0]) <= 1.5875, "both are cleared");
    assert!(nearest(&cuts, [20.0, 20.0]) > 1.5875, "not through the corner");
    assert!(nearest(&cuts, [25.0, 15.0]) > 1.5875 && nearest(&cuts, [15.0, 25.0]) > 1.5875, "nor in the other two");
}

/// A profile on the line follows the joined outline of touching shapes, as beside the line: the
/// line two rectangles share is not cut. Picked by their edges, the shapes are cut as picked.
#[test]
fn a_profile_on_the_line_follows_the_joined_outline() {
    let (mut s, sketch, profiles) = drawn_session(&[
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]})),
        ("sketch.line", json!({"points": [[20, 0], [20, 20]]})),
    ]);
    assert_eq!(profiles.len(), 2, "{profiles:?}");
    let source = json!([{"type": "profiles", "sketch": sketch, "loops": profiles}]);
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": source, "depth": 3.0, "side": "on", "ramp_angle_deg": 0.0}));
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"].to_string()}));
    let op = &paths["ops"][0];
    assert_eq!(op["passes"].as_array().unwrap().len(), 1, "one lap round both rectangles: {op}");
    let (xmin, xmax, ymin, ymax, _, _) = extents(op);
    assert!(xmin.abs() < 1e-6 && (xmax - 40.0).abs() < 1e-6, "{xmin}, {xmax}");
    assert!(ymin.abs() < 1e-6 && (ymax - 20.0).abs() < 1e-6, "{ymin}, {ymax}");
    // Every cut lies on the outer outline: none runs down the shared line at x = 20.
    for m in op["passes"][0]["moves"].as_array().unwrap().iter().filter(|m| m["rapid"] != true) {
        let (x, y) = (m["to"][0].as_f64().unwrap(), m["to"][1].as_f64().unwrap());
        let on_edge = x.abs() < 1e-6 || (x - 40.0).abs() < 1e-6 || y.abs() < 1e-6 || (y - 20.0).abs() < 1e-6;
        assert!(on_edge, "a cut inside the outline at ({x}, {y})");
    }
    // A laser on the line follows the same joined outline: nothing is burnt down the shared line.
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 300.0}));
    let laser = json!({"tool": "Diode", "sources": source, "side": "on", "bridges": 0});
    let made = run(&mut s, "routing.toolpath.laser_profile", laser);
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"].to_string()}));
    let burns = paths["ops"][0]["passes"].as_array().unwrap().iter().flat_map(|p| p["moves"].as_array().unwrap().clone());
    for m in burns.filter(|m| m["rapid"] != true) {
        let (x, y) = (m["to"][0].as_f64().unwrap(), m["to"][1].as_f64().unwrap());
        assert!(!(x > 1.0 && x < 39.0 && y > 1.0 && y < 19.0), "a burn inside the outline at ({x}, {y})");
    }
    // The same rectangles picked by their edges are cut as picked, never joined: the shared line
    // at x = 20 is cut.
    let mut ids: Vec<Value> = Vec::new();
    for id in profiles.iter().flat_map(|p| p.as_array().unwrap().clone()) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let edges = json!([{"type": "curves", "sketch": sketch, "curves": ids}]);
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": edges, "depth": 3.0, "side": "on", "ramp_angle_deg": 0.0}));
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"].to_string()}));
    // A pass of its own runs down x = 20, from one end of the line to the other.
    let shared = paths["ops"][0]["passes"].as_array().unwrap().iter().any(|p| {
        let ends: Vec<(f64, f64)> =
            p["moves"].as_array().unwrap().iter().map(|m| (m["to"][0].as_f64().unwrap(), m["to"][1].as_f64().unwrap())).collect();
        ends.iter().all(|(x, _)| (x - 20.0).abs() < 1e-6)
            && ends.iter().any(|(_, y)| y.abs() < 1e-6)
            && ends.iter().any(|(_, y)| (y - 20.0).abs() < 1e-6)
    });
    assert!(shared, "the shared line is cut when picked as an edge: {}", paths["ops"][0]);
    // The outer edges still close into one lap of the 40 x 20 rectangle.
    let lap = paths["ops"][0]["passes"].as_array().unwrap().iter().any(|p| {
        let ends: Vec<(f64, f64)> =
            p["moves"].as_array().unwrap().iter().map(|m| (m["to"][0].as_f64().unwrap(), m["to"][1].as_f64().unwrap())).collect();
        let corner = |cx: f64, cy: f64| ends.iter().any(|(x, y)| (x - cx).abs() < 1e-6 && (y - cy).abs() < 1e-6);
        corner(0.0, 20.0) && corner(40.0, 20.0) && corner(40.0, 0.0) && corner(0.0, 0.0)
    });
    assert!(lap, "one closed lap round the outer edges: {}", paths["ops"][0]);
}

/// Two rectangles drawn side by side meet four line ends at each end of the side they share, so
/// their picked edges chain into no loop. The shapes they close are found all the same and each is
/// cut outside on its own; a picked line that closes no shape is cut as Open lines says, with a
/// warning when the side asked is outside or inside.
#[test]
fn picked_edges_that_dont_chain_are_cut_as_the_shapes_they_close() {
    let (mut s, sketch, profiles) = drawn_session(&[
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]})),
        ("sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [40, 20]})),
        ("sketch.line", json!({"points": [[60, 0], [80, 0]]})),
    ]);
    assert_eq!(profiles.len(), 2, "{profiles:?}");
    let seen = run(&mut s, "sketch.inspect", json!({"sketch": sketch}));
    let all: Vec<Value> = seen["curves"].as_array().unwrap().iter().map(|c| c["id"].clone()).collect();
    let mut rects: Vec<Value> = Vec::new();
    for id in profiles.iter().flat_map(|p| p.as_array().unwrap().clone()) {
        if !rects.contains(&id) {
            rects.push(id);
        }
    }
    let r = 3.175 / 2.0;
    let laps = |s: &mut Session, curves: &[Value], name: &str| -> Value {
        let source = json!([{"type": "curves", "sketch": sketch, "curves": curves}]);
        let made = run(s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": source, "depth": 3.0, "side": "outside", "name": name}));
        let paths = run(s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"].to_string()}));
        paths["ops"][0].clone()
    };
    let span = |pass: &Value| -> (f64, f64, f64, f64) {
        let xy: Vec<(f64, f64)> =
            pass["moves"].as_array().unwrap().iter().map(|m| (m["to"][0].as_f64().unwrap(), m["to"][1].as_f64().unwrap())).collect();
        let x0 = xy.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        let x1 = xy.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
        let y0 = xy.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let y1 = xy.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
        (x0, x1, y0, y1)
    };
    // The rectangles' edges alone: two laps, each a tool radius outside its own rectangle.
    let op = laps(&mut s, &rects, "Edges");
    let passes = op["passes"].as_array().unwrap();
    assert_eq!(passes.len(), 2, "a lap round each rectangle: {op}");
    let mut spans: Vec<(f64, f64, f64, f64)> = passes.iter().map(span).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    for ((x0, x1, y0, y1), left) in spans.iter().zip([0.0, 20.0]) {
        assert!((x0 - (left - r)).abs() < 1e-3 && (x1 - (left + 20.0 + r)).abs() < 1e-3, "{x0}..{x1} for the rectangle at x = {left}");
        assert!((y0 + r).abs() < 1e-3 && (y1 - (20.0 + r)).abs() < 1e-3, "{y0}..{y1}");
    }
    // Cut outside each, the laps run into the other rectangle, which the spacing check says; no
    // line is left open.
    let warnings = op["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("cuts into the next shape")), "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.as_str().unwrap().contains("are open") || w.as_str().unwrap().contains("is open")), "{warnings:?}");
    // A circle inside the left rectangle, and one touching its left side from outside, all edges
    // picked: each circle closes on itself and is cut once, outside it; the rectangles are still
    // found, the left one without the circle as a hole, so nothing is cut inside the circle.
    let (mut s2, sketch2, _) = drawn_session(&[
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]})),
        ("sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [40, 20]})),
        ("sketch.circle.center", json!({"center": [10, 10], "radius": 4})),
        ("sketch.circle.center", json!({"center": [-10, 10], "radius": 10})),
    ]);
    let seen = run(&mut s2, "sketch.inspect", json!({"sketch": sketch2}));
    let every: Vec<Value> = seen["curves"].as_array().unwrap().iter().map(|c| c["id"].clone()).collect();
    let source = json!([{"type": "curves", "sketch": sketch2, "curves": every}]);
    let made = run(&mut s2, "routing.toolpath.profile", json!({"tool": "Bit", "sources": source, "depth": 3.0, "side": "outside"}));
    let paths = run(&mut s2, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"].to_string()}));
    let passes = paths["ops"][0]["passes"].as_array().unwrap();
    assert_eq!(passes.len(), 4, "two rectangles and two circles: {}", paths["ops"][0]);
    let small: Vec<(f64, f64, f64, f64)> = passes.iter().map(span).filter(|(x0, x1, _, _)| *x0 > 1.0 && *x1 < 19.0).collect();
    assert_eq!(small.len(), 1, "the inner circle cut once: {small:?}");
    let (x0, x1, ..) = small[0];
    assert!((x0 - (6.0 - r)).abs() < 0.05 && (x1 - (14.0 + r)).abs() < 0.05, "outside the inner circle: {x0}..{x1}");
    // A plate drawn as two rectangles side by side, with a window in the left one drawn the same
    // way: the window's two rectangles, inside the plate's, are found and cut too.
    let (mut s3, sketch3, _) = drawn_session(&[
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]})),
        ("sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [40, 20]})),
        ("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [10, 15]})),
        ("sketch.rectangle.two_point", json!({"p0": [10, 5], "p1": [15, 15]})),
    ]);
    let seen = run(&mut s3, "sketch.inspect", json!({"sketch": sketch3}));
    let every: Vec<Value> = seen["curves"].as_array().unwrap().iter().map(|c| c["id"].clone()).collect();
    let source = json!([{"type": "curves", "sketch": sketch3, "curves": every}]);
    let made = run(&mut s3, "routing.toolpath.profile", json!({"tool": "Bit", "sources": source, "depth": 3.0, "side": "outside"}));
    let paths = run(&mut s3, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"].to_string()}));
    let passes = paths["ops"][0]["passes"].as_array().unwrap();
    assert_eq!(passes.len(), 4, "the plate's two rectangles and the window's two: {}", paths["ops"][0]);
    let inner = passes.iter().map(span).filter(|(x0, x1, _, _)| *x0 > 1.0 && *x1 < 19.0).count();
    assert_eq!(inner, 2, "the window's two rectangles, each cut: {}", paths["ops"][0]);
    // A laser profile, which cuts only closed shapes, cuts the two as well.
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 300.0}));
    let edges = json!([{"type": "curves", "sketch": sketch, "curves": rects}]);
    let ops = computed_ops(&mut s, "routing.toolpath.laser_profile", json!({"tool": "Diode", "sources": edges, "bridges": 0}));
    assert_eq!(ops[0]["passes"].as_array().unwrap().len(), 2, "{}", ops[0]);
    // With the open line too: it is cut on the line, and the warning says so.
    let op = laps(&mut s, &all, "With the line");
    assert_eq!(op["passes"].as_array().unwrap().len(), 3, "{op}");
    let warnings = op["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains("1 picked line is open")), "{warnings:?}");
}

#[test]
fn profile_inside_and_on_follow_the_region() {
    // A 40 x 20 rectangle at (30, 15) on a sketch of its own: inside, the tool centre runs one
    // radius inside the region's wall; on, it runs the outline itself.
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    let sketch = made["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 15], "p1": [70, 35]}));
    run(&mut s, "sketch.finish", json!({}));

    let inside = run(
        &mut s,
        "routing.toolpath.profile",
        json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0, "side": "inside", "ramp_angle_deg": 0.0}),
    );
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": inside["toolpath"]["id"].to_string()}));
    let (xmin, xmax, ymin, ymax, _, _) = extents(&paths["ops"][0]);
    assert!((xmin - 31.5875).abs() < 1e-6, "{xmin}");
    assert!((xmax - 68.4125).abs() < 1e-6, "{xmax}");
    assert!((ymin - 16.5875).abs() < 1e-6, "{ymin}");
    assert!((ymax - 33.4125).abs() < 1e-6, "{ymax}");
    assert!((paths["deepest"].as_f64().unwrap() - 6.0).abs() < 1e-9);

    let on = run(
        &mut s,
        "routing.toolpath.profile",
        json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0, "side": "on", "ramp_angle_deg": 0.0}),
    );
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": on["toolpath"]["id"].to_string()}));
    let (xmin, xmax, ymin, ymax, _, _) = extents(&paths["ops"][0]);
    assert!((xmin - 30.0).abs() < 1e-6, "{xmin}");
    assert!((xmax - 70.0).abs() < 1e-6, "{xmax}");
    assert!((ymin - 15.0).abs() < 1e-6, "{ymin}");
    assert!((ymax - 35.0).abs() < 1e-6, "{ymax}");
}

#[test]
fn final_pass_roughs_wide_then_laps_the_outline() {
    let (mut s, sketch) = routed_session();
    let created = run(
        &mut s,
        "routing.toolpath.profile",
        json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0, "final_pass": 1.0, "ramp_angle_deg": 0.0}),
    );
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": created["toolpath"]["id"].to_string()}));
    let op = &paths["ops"][0];
    // Three passes: the two depth passes at the outline one final_pass further out, then the lap
    // of the outline itself at full depth.
    let passes = op["passes"].as_array().unwrap();
    assert_eq!(passes.len(), 3, "two roughing passes, then the final lap");
    let rough = pass_extents(&passes[0]);
    assert!((rough.0 + 2.5875).abs() < 1e-6 && (rough.1 - 102.5875).abs() < 1e-6, "{rough:?}");
    assert!((rough.2 + 2.5875).abs() < 1e-6 && (rough.3 - 52.5875).abs() < 1e-6, "{rough:?}");
    let last = pass_extents(&passes[2]);
    assert!((last.0 + 1.5875).abs() < 1e-6 && (last.1 - 101.5875).abs() < 1e-6, "{last:?}");
    assert!((last.2 + 1.5875).abs() < 1e-6 && (last.3 - 51.5875).abs() < 1e-6, "{last:?}");
    // The lap runs at full depth (a plunge cannot refuse): every move at -6.
    for m in passes[2]["moves"].as_array().unwrap() {
        assert!((m["to"][2].as_f64().unwrap() + 6.0).abs() < 1e-9, "{m}");
    }
    assert!((paths["deepest"].as_f64().unwrap() - 6.0).abs() < 1e-9);
}

#[test]
fn tabs_hold_the_tool_above_the_part_on_the_passes_that_reach_them() {
    let (mut s, sketch) = routed_session();
    let created = run(
        &mut s,
        "routing.toolpath.profile",
        json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0, "tabs": 2, "ramp_angle_deg": 0.0}),
    );
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": created["toolpath"]["id"].to_string()}));
    let op = &paths["ops"][0];
    assert!(op["warnings"].as_array().unwrap().is_empty(), "two tabs fit a 310 mm lap: {op}");
    let passes = op["passes"].as_array().unwrap();
    assert_eq!(passes.len(), 2, "the tabs do not add passes");
    // The tabs hold 1.5 mm above the bottom of the cut (the default thickness): z = -4.5. The
    // first pass (3 mm) never reaches the tabs' top, so it is a plain lap at -3.
    for m in passes[0]["moves"].as_array().unwrap() {
        assert!((m["to"][2].as_f64().unwrap() + 3.0).abs() < 1e-9, "{m}");
    }
    // The last pass lifts over the two tabs and keeps cutting around them.
    let zs: Vec<f64> = passes[1]["moves"].as_array().unwrap().iter().map(|m| m["to"][2].as_f64().unwrap()).collect();
    assert!(zs.iter().any(|z| (z + 4.5).abs() < 1e-9), "the tabs' tops at -4.5: {zs:?}");
    assert!(zs.iter().any(|z| (z + 6.0).abs() < 1e-9), "the cut still reaches -6: {zs:?}");
    assert!((paths["deepest"].as_f64().unwrap() - 6.0).abs() < 1e-9);
}

#[test]
fn a_tool_number_clash_in_the_design_is_refused() {
    // Check() never looks at tool numbers, so a design file can hold a clash; a toolpath copying a
    // clashing number would post an ambiguous T word, so it is refused here, the way
    // routing.tool.edit refuses a clashing number.
    let mut s = crate::session();
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    let sketch = made["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let clashing =
        |name: &str| LibTool { id: name.into(), name: name.into(), numbers: vec![Number { number: 1, ..Number::default() }], ..LibTool::default() };
    let mut routing = RoutingJob::default();
    routing.tools.tools = vec![clashing("One"), clashing("Two")];
    {
        let doc = Arc::make_mut(&mut s.doc);
        doc.routing = Some(routing);
    }

    let before = s.doc.to_json();
    let err = s
        .execute("routing.toolpath.profile", &json!({"tool": "One", "sources": all_profiles(sketch), "depth": 6.0}))
        .expect_err("a clashing tool number is refused");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains("T1") && msg.contains("One") && msg.contains("Two"), "{msg}");
    assert_eq!(s.doc.to_json(), before, "the refusal changes nothing");

    // A tool whose number is alone is taken, even when another tool holds a different number.
    {
        let doc = Arc::make_mut(&mut s.doc);
        doc.routing.as_mut().unwrap().tools.tools[1].numbers[0].number = 2;
    }
    let r = run(&mut s, "routing.toolpath.profile", json!({"tool": "One", "sources": all_profiles(sketch), "depth": 6.0}));
    assert_eq!(r["toolpath"]["name"], "Profile 1");
}

#[test]
fn toolpath_create_and_update_touch_only_what_is_given() {
    let (mut s, sketch) = routed_session();
    let a = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let b = run(&mut s, "routing.toolpath.pocket", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 4.0}));
    assert_eq!(a["toolpath"]["name"], "Profile 1");
    assert_eq!(b["toolpath"]["name"], "Pocket 1", "the pocket's fresh name is its own kind's");
    let id_a = a["toolpath"]["id"].as_u64().unwrap();
    let id_b = b["toolpath"]["id"].as_u64().unwrap();
    assert_ne!(id_a, id_b, "two creates take two ids from the design's counter");

    // A taken name is refused, any case, and the design is unchanged.
    refuse(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "name": "pocket 1"}));

    // Update: the given field replaces, the absent ones keep.
    let r = run(&mut s, "routing.toolpath.profile", json!({"id": id_a, "depth": 9.0}));
    assert_eq!(r["toolpath"]["id"], id_a);
    assert_eq!(r["toolpath"]["name"], "Profile 1", "the name not given survives");
    let list = run(&mut s, "routing.list", json!({}));
    let kind = &list["toolpaths"][0]["kind"];
    assert_eq!(kind["type"], "profile");
    assert_eq!(kind["depth"], 9.0, "the field given replaced");
    assert_eq!(kind["side"], "outside", "a field not given keeps its value");
    assert_eq!(kind["tool"]["diameter"], 3.175, "the tool not given keeps the toolpath's");
    // The kept tool still computes.
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": id_a.to_string()}));
    assert_eq!(paths["ops"][0]["tool"], "Bit");

    // One undo takes the update back.
    run(&mut s, "edit.undo", json!({}));
    let list = run(&mut s, "routing.list", json!({}));
    assert_eq!(list["toolpaths"][0]["kind"]["depth"], 6.0);

    // A missing id, and a pocket command over a profile toolpath, are refused.
    refuse(&mut s, "routing.toolpath.profile", json!({"id": 999, "depth": 1.0}));
    refuse(&mut s, "routing.toolpath.pocket", json!({"id": id_a, "depth": 1.0}));
    // A create without a tool or without sources is refused.
    refuse(&mut s, "routing.toolpath.profile", json!({"sources": all_profiles(sketch)}));
    refuse(&mut s, "routing.toolpath.profile", json!({"tool": "Bit"}));
}

/// A selected toolpath travels with the selection commands: `select.set` takes `{"type":
/// "toolpath", "id": N}`, `selection.get` gives it back with the job's name, a stale id is inert,
/// and deleting the toolpath drops the selection with it — the selection is not saved and is no
/// undo step.
#[test]
fn toolpath_selection_round_trips_and_delete_drops_it() {
    let (mut s, sketch) = routed_session();
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let id = made["toolpath"]["id"].as_u64().unwrap();

    run(&mut s, "select.set", json!({"items": [{"type": "toolpath", "id": id}]}));
    let r = run(&mut s, "selection.get", json!({"detail": true}));
    assert_eq!(r["count"], 1, "{r}");
    let item = &r["items"][0];
    assert_eq!(item["kind"], "toolpath", "{r}");
    assert_eq!(item["id"], id, "{r}");
    assert_eq!(item["name"], made["toolpath"]["name"], "the detail gives the job's name: {r}");

    // A stale id is inert: selecting a toolpath that is not there is fine, and the detail simply
    // carries no name.
    run(&mut s, "select.set", json!({"items": [{"type": "toolpath", "id": 999}]}));
    let r = run(&mut s, "selection.get", json!({"detail": true}));
    assert_eq!(r["count"], 1, "{r}");
    assert_eq!(r["items"][0]["kind"], "toolpath", "{r}");
    assert!(r["items"][0].get("name").is_none(), "an id with no toolpath carries no name: {r}");

    // Deleting the toolpath drops its selection: the stale pick is not resurrected.
    run(&mut s, "select.set", json!({"items": [{"type": "toolpath", "id": id}]}));
    run(&mut s, "routing.toolpath.delete", json!({"toolpath": id}));
    let r = run(&mut s, "selection.get", json!({}));
    assert_eq!(r["count"], 0, "the deleted toolpath's selection goes with it: {r}");
}

#[test]
fn toolpath_sources_are_checked_before_anything_is_saved() {
    let (mut s, sketch) = routed_session();

    // A source naming a sketch that is not in the design: lost, refused with the status's why.
    let before = s.doc.to_json();
    let err = s
        .execute(
            "routing.toolpath.profile",
            &json!({"tool": "Bit", "sources": json!([{"type": "profiles", "sketch": 999999, "loops": []}]), "depth": 6.0}),
        )
        .expect_err("a lost source is refused");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains("999999") && msg.contains("gone"), "{msg}");
    assert_eq!(s.doc.to_json(), before);

    // A Curves source on a profile: the kind cuts sketch profiles, and says so.
    refuse(
        &mut s,
        "routing.toolpath.profile",
        json!({"tool": "Bit", "sources": json!([{"type": "curves", "sketch": sketch, "curves": ["c1"]}]), "depth": 6.0}),
    );

    // A toolpath computed after its source went lost: refused with the why, never a guess.
    {
        let doc = Arc::make_mut(&mut s.doc);
        doc.routing.as_mut().unwrap().job.toolpaths.push(ToolpathDef {
            copies: None,
            enabled: true,
            side: Default::default(),
            id: ToolpathId(78),
            name: "Ghost".into(),
            sources: vec![SourceRef::Profiles { sketch: 999999, loops: vec![], sides: vec![] }],
            inputs: None,
            kind: Kind::Profile(ProfileParams::default()),
        });
    }
    let err = s.execute("routing.toolpath.paths", &json!({"toolpath": "Ghost"})).expect_err("a lost source is refused");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains("gone"), "{msg}");

    // A file's toolpath whose source is not what its kind cuts (a picture's relief naming a
    // sketch): refused with what it cuts, never a panic.
    {
        let doc = Arc::make_mut(&mut s.doc);
        doc.routing.as_mut().unwrap().job.toolpaths.push(ToolpathDef {
            copies: None,
            enabled: true,
            side: Default::default(),
            id: ToolpathId(77),
            name: "Rough".into(),
            sources: vec![SourceRef::Profiles { sketch, loops: vec![], sides: vec![] }],
            inputs: None,
            kind: Kind::Roughing3d(solidcraft_feature_routing::RoughParams {
                image: Some(Default::default()),
                ..solidcraft_feature_routing::RoughParams::default()
            }),
        });
    }
    let err = s.execute("routing.toolpath.paths", &json!({"toolpath": "Rough"})).expect_err("the kind is refused");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains("3D Roughing") && msg.contains("one canvas"), "{msg}");
}

#[test]
fn paths_look_up_by_id_and_name_and_change_nothing() {
    let (mut s, sketch) = routed_session();
    let created = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0, "name": "Edge"}));
    let id = created["toolpath"]["id"].as_u64().unwrap();
    let before = s.doc.to_json();
    let by_id = run(&mut s, "routing.toolpath.paths", json!({"toolpath": id.to_string()}));
    let by_name = run(&mut s, "routing.toolpath.paths", json!({"toolpath": "edge"}));
    assert_eq!(by_id, by_name, "the id and the name, any case, reach the same toolpath");
    assert_eq!(by_name["name"], "Edge");
    assert_eq!(s.doc.to_json(), before, "paths computes and reports; it never saves");

    // Missing: refused, naming the toolpaths the job has.
    let err = s.execute("routing.toolpath.paths", &json!({"toolpath": "Nope"})).expect_err("a missing toolpath is refused");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains("Edge"), "{msg}");
    refuse(&mut s, "routing.toolpath.paths", json!({}));
    refuse(&mut s, "routing.toolpath.paths", json!({"toolpath": ""}));
    // A whole number is an id: one the job does not have is refused.
    refuse(&mut s, "routing.toolpath.paths", json!({"toolpath": id + 1000}));
    refuse(&mut s, "routing.toolpath.paths", json!({"toolpath": "Edge", "x": 1}));
}

#[test]
fn paths_lookup_matches_the_id_before_the_name() {
    let (mut s, sketch) = routed_session();
    let first = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let first_id = first["toolpath"]["id"].as_u64().unwrap();
    let second = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let second_id = second["toolpath"]["id"].as_u64().unwrap();
    // Name the first toolpath after the second's id: a lookup that matched names and ids in one
    // pass would take the first toolpath's name, shadowing the id.
    run(&mut s, "routing.toolpath.profile", json!({"id": first_id, "name": second_id.to_string()}));
    // The id wins over the name, and a bare number is an id.
    let by_name = run(&mut s, "routing.toolpath.paths", json!({"toolpath": second_id.to_string()}));
    assert_eq!(by_name["toolpath"], json!(second_id), "the name shadowed the id");
    let by_number = run(&mut s, "routing.toolpath.paths", json!({"toolpath": second_id}));
    assert_eq!(by_number["toolpath"], json!(second_id));
    assert_eq!(by_number["name"], second["toolpath"]["name"]);
}

#[test]
fn a_toolpath_would_not_ask_for_endless_passes() {
    let (mut s, sketch) = routed_session();
    // 6 mm at 0.001 mm a pass is 6,000 passes: the tool itself is fine (any positive pass depth is
    // a valid tool.3's finding 1 records `routing.tool.edit`'s gap), but no toolpath may ask for
    // more than 1,000 passes, and `paths` computes and serialises the whole result in one
    // synchronous call.
    run(&mut s, "routing.tool.add", json!({"name": "Creep", "kind": "end_mill", "diameter": 3.175, "pass_depth": 0.001}));
    let before = s.doc.to_json();
    let err =
        s.execute("routing.toolpath.profile", &json!({"tool": "Creep", "sources": all_profiles(sketch), "depth": 6.0})).expect_err("6,000 passes");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains("6000") && msg.contains("1000"), "{msg}");
    assert_eq!(s.doc.to_json(), before, "the refusal changed the design");
    refuse(&mut s, "routing.toolpath.pocket", json!({"tool": "Creep", "sources": all_profiles(sketch), "depth": 6.0}));
    // Below the bound the same tool cuts: 0.5 mm is 500 passes, inside the 1,000.
    let ok = run(&mut s, "routing.toolpath.profile", json!({"tool": "Creep", "sources": all_profiles(sketch), "depth": 0.5}));
    assert_eq!(ok["toolpath"]["name"], "Profile 1");
}

#[test]
fn a_tiny_tool_does_not_grow_the_work_without_end() {
    let (mut s, sketch) = routed_session();
    // The tool's diameter is only "above 0", and a pocket's rings are spaced by stepover ×
    // diameter, so a tiny diameter multiplies the ring count — Ø 0.01 over 100 passes computed 3.7
    // million moves, minutes of work and gigabytes of memory, before the result was refused. The
    // work budget refuses it after one pass's work instead: the probe computes a single pass and
    // reads its count times the pass count against the bound before the rest is computed.
    run(&mut s, "routing.tool.add", json!({"name": "Hair", "kind": "end_mill", "diameter": 0.01, "pass_depth": 0.06}));
    let created =
        run(&mut s, "routing.toolpath.pocket", json!({"tool": "Hair", "sources": all_profiles(sketch), "depth": 6.0, "ramp_angle_deg": 0.0}));
    let id = created["toolpath"]["id"].as_u64().unwrap();
    let before = s.doc.to_json();
    let err = s.execute("routing.toolpath.paths", &json!({"toolpath": id})).expect_err("3.7 million moves");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    // The work budget's refusal, not the report cap's: it names the bound, the passes, and that
    // the count is one pass times them — "in all" is the budget's, which fires before the
    // computation; the cap's ("computes ... reports") fires after it.
    assert!(msg.contains("250000") && msg.contains("100 passes") && msg.contains("in all"), "{msg}");
    assert_eq!(s.doc.to_json(), before, "the refusal changed the design");
}

#[test]
fn a_job_refuses_toolpaths_past_the_most_it_keeps() {
    let (mut s, sketch) = routed_session();
    {
        let doc = Arc::make_mut(&mut s.doc);
        let routing = doc.routing.as_mut().unwrap();
        for k in 0..MAX_TOOLPATHS {
            routing.job.toolpaths.push(ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId((k + 1) as u64),
                name: format!("Filled {}", k + 1),
                sources: vec![],
                inputs: None,
                kind: Kind::Profile(ProfileParams::default()),
            });
        }
    }
    let before = s.doc.to_json();
    let err =
        s.execute("routing.toolpath.profile", &json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0})).expect_err("the job is full");
    let crate::EngineError::BadParams { msg, .. } = &err else {
        panic!("{err}");
    };
    assert!(msg.contains(&MAX_TOOLPATHS.to_string()), "{msg}");
    assert_eq!(s.doc.to_json(), before, "the refusal changed the design");
}

#[test]
fn hostile_toolpath_params_never_panic() {
    let (mut s, sketch) = routed_session();
    let bad = [
        // Numbers: wrong types, out of range, out of bounds the model refuses.
        json!({"depth": "six"}),
        json!({"depth": true}),
        json!({"depth": [6]}),
        json!({"depth": 0.0}),
        json!({"depth": -1.0}),
        json!({"depth": 1e308}),
        json!({"allowance": "wide"}),
        json!({"ramp_angle_deg": "down"}),
        json!({"ramp_angle_deg": 1e308}),
        json!({"tabs": "2"}),
        json!({"tabs": 1.5}),
        json!({"tabs": -1}),
        json!({"tab_spacing": -0.5}),
        // The tab's own bounds check only with tabs on: with none asked, a zero length or
        // thickness sits unused and is no mistake yet.
        json!({"tabs": 2, "tab_length": 0.0}),
        json!({"tabs": 2, "tab_thickness": 0.0}),
        json!({"final_pass": -0.5}),
        json!({"final_pass": 2.0}),
        json!({"step": 0.0}),
        json!({"step": "fine"}),
        json!({"step": 1e308}),
        // Enums: a variant the model does not take.
        json!({"side": "sideways"}),
        json!({"side": 1}),
        json!({"direction": "up"}),
        json!({"tab_shape": "pointy"}),
        json!({"style": "spiral"}),
        json!({"raster_angle_deg": "east"}),
        // Booleans and strings.
        json!({"tab_avoid_corners": "yes"}),
        json!({"name": 5}),
        json!({"name": ["Edge"]}),
        json!({"name": ""}),
        json!({"name": "  "}),
        json!({"name": "x".repeat(101)}),
        json!({"tool": 5}),
        json!({"tool": ""}),
        json!({"tool": "Missing"}),
        // Ids: not whole numbers. (A null id reads as "not given", as everywhere: a create.)
        json!({"id": "first"}),
        json!({"id": 1.5}),
        json!({"id": -1}),
        // Sources: empty, not a list, bad shapes.
        json!({"sources": []}),
        json!({"sources": {}}),
        json!({"sources": [{"type": "profiles", "sketch": "x", "loops": []}]}),
        json!({"sources": [{"type": "nope", "sketch": 1, "loops": []}]}),
        json!({"sources": [{"type": "profiles"}]}),
        json!({"sources": [{"type": "profiles", "sketch": 1, "loops": [[]], "extra": 1}]}),
        // Unknown fields.
        json!({"x": 1}),
        json!({"depth": 6.0, "bogus": true}),
    ];
    for p in &bad {
        let mut q = p.clone();
        let obj = q.as_object_mut().unwrap();
        obj.entry("tool").or_insert(json!("Bit"));
        obj.entry("sources").or_insert(all_profiles(sketch));
        // Both write commands: a field one of them does not take is an unknown field there, and
        // a bad value is bad in both — every one of these is a refusal, never a write.
        refuse(&mut s, "routing.toolpath.profile", q.clone());
        refuse(&mut s, "routing.toolpath.pocket", q);
    }
    // The bounds on what a cut may ask for, on an otherwise valid call: a ramp outside 0 or 0.5–90
    // cuts something other than asked, and an allowance past 1,000 mm in size grows the ring
    // without end. (The pass-count bound needs a tool's pass depth; a dedicated test seeds one.)
    for p in [
        json!({"ramp_angle_deg": 0.001}),
        json!({"ramp_angle_deg": -5.0}),
        json!({"ramp_angle_deg": 95.0}),
        json!({"allowance": 1e6}),
        json!({"allowance": -1e6}),
    ] {
        let mut q = p.clone();
        let obj = q.as_object_mut().unwrap();
        obj.insert("tool".into(), json!("Bit"));
        obj.insert("sources".into(), all_profiles(sketch));
        obj.insert("depth".into(), json!(6.0));
        refuse(&mut s, "routing.toolpath.profile", q.clone());
        refuse(&mut s, "routing.toolpath.pocket", q);
    }
    // A source with a field the model does not have, on a sketch that is there and a pick that
    // would otherwise resolve to every profile: only the contract's strict parse refuses it, so a
    // typo (`loop` for `loops`) is never a toolpath that cuts something other than what was asked.
    for id in ["routing.toolpath.profile", "routing.toolpath.pocket"] {
        refuse(&mut s, id, json!({"tool": "Bit", "sources": [{"type": "profiles", "sketch": sketch, "loops": [], "loop": []}], "depth": 6.0}));
    }
    // paths: not a string, nothing given, unknown fields.
    for p in [json!({"toolpath": 5}), json!({}), json!({"toolpath": null}), json!({"toolpath": "", "x": 1})] {
        refuse(&mut s, "routing.toolpath.paths", p);
    }
    // Not an object at all: nothing to read, so nothing is written either way.
    for p in [json!([1, 2]), json!("profile"), json!(null), json!(7)] {
        for id in ["routing.toolpath.profile", "routing.toolpath.pocket", "routing.toolpath.paths"] {
            refuse(&mut s, id, p.clone());
        }
    }
}

/// A session with one tool of each kind the 2D kinds cut with, and three sketches: two circles
/// (Ø6 at (10, 10), Ø10 at (40, 10)), a 20 × 10 rectangle from the origin, and a 50 mm line
/// along X. Returns the sketches' ids: holes, rectangle, line.
fn shapes_session() -> (Session, u64, u64, u64) {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Drill3", "kind": "drill", "diameter": 3.0}));
    run(&mut s, "routing.tool.add", json!({"name": "TM", "kind": "thread_mill", "diameter": 4.0}));
    run(&mut s, "routing.tool.add", json!({"name": "V90", "kind": "v_bit", "diameter": 12.7, "angle_deg": 90.0, "pass_depth": 10.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Ball", "kind": "ball_nose", "diameter": 6.35, "pass_depth": 10.0}));
    let sketch = |s: &mut Session, name: &str| run(s, "sketch.create", json!({"plane": "XY", "name": name}))["sketch"].as_u64().expect("a sketch id");
    let holes = sketch(&mut s, "Holes");
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 10], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let rect = sketch(&mut s, "Box");
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let line = sketch(&mut s, "Line");
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    (s, holes, rect, line)
}

/// Shapes picked by a filter (closed or open, by size, from some sketches), and a template of
/// toolpaths saved and loaded into this design and another, its tools found there or the missing
/// ones named.
#[test]
fn shapes_by_filter_and_toolpath_templates() {
    let (mut s, holes, rect, line) = shapes_session();
    // Closed and at most 8 mm across: the Ø6 hole alone.
    let small = run(&mut s, "routing.toolpath.select", json!({"shapes": "closed", "max_size": 8.0}));
    assert_eq!(small["shapes"], 1, "{small}");
    assert_eq!(small["sources"][0]["sketch"], holes);
    // Open: the line, in its own sketch.
    let open = run(&mut s, "routing.toolpath.select", json!({"shapes": "open"}));
    assert_eq!(open["shapes"], 1, "{open}");
    assert_eq!((open["sources"][0]["type"].as_str(), &open["sources"][0]["sketch"]), (Some("curves"), &json!(line)));
    // Every shape of the box's sketch, at least 15 mm: the rectangle.
    let boxed = run(&mut s, "routing.toolpath.select", json!({"sketches": [rect], "min_size": 15.0}));
    assert_eq!(boxed["shapes"], 1, "{boxed}");
    // The picked sources cut: drilling the small hole.
    let op = computed_op(
        &mut s,
        "routing.toolpath.drill",
        json!({"tool": "Drill3", "sources": small["sources"], "depth": 6.0, "peck": 2.0, "name": "Small"}),
    );
    assert!(!op["passes"].as_array().unwrap().is_empty());

    // A template of that drilling, loaded on both holes: the same settings, a fresh name.
    let template = run(&mut s, "routing.template.save", json!({"toolpaths": ["Small"]}))["template"].clone();
    assert_eq!(template["toolpaths"].as_array().map(Vec::len), Some(1));
    assert!(template["toolpaths"][0].get("sources").is_none(), "no sources in a template");
    let loaded = run(&mut s, "routing.template.load", json!({"template": template, "sources": all_profiles(holes)}));
    let made = &loaded["toolpaths"][0];
    assert_eq!(made["name"], "Small 1", "{made}");
    let saved = s.doc.routing.as_ref().unwrap().job.toolpaths.iter().find(|t| t.name == "Small 1").unwrap().kind.clone();
    let Kind::Drill(d) = saved else { panic!("a drilling") };
    assert_eq!((d.depth, d.peck), (6.0, 2.0));

    // By the tool's id: in the design it came from, the drill renamed is still the template's tool,
    // and another tool given its old name is not. Another design's tools have ids of their own, so
    // there a template goes by the name.
    run(&mut s, "routing.tool.edit", json!({"tool": "Drill3", "name": "Small drill"}));
    run(&mut s, "routing.tool.add", json!({"name": "Drill3", "kind": "drill", "diameter": 5.0}));
    run(&mut s, "routing.template.load", json!({"template": template, "sources": all_profiles(holes)}));
    let job = &s.doc.routing.as_ref().unwrap().job;
    let tool = job.toolpaths.last().unwrap().kind.tools().first().copied().cloned().unwrap();
    assert_eq!((tool.name(), tool.diameter), ("Small drill".to_string(), 3.0), "{tool:?}");

    // Another design without the drill: refused, naming it; with it, made.
    let mut other = crate::session();
    let sk = run(&mut other, "sketch.create", json!({"plane": "XY", "name": "Holes"}))["sketch"].as_u64().unwrap();
    run(&mut other, "sketch.circle.center", json!({"center": [5, 5], "radius": 2}));
    run(&mut other, "sketch.finish", json!({}));
    let e = other.execute("routing.template.load", &json!({"template": template, "sources": all_profiles(sk)})).unwrap_err().to_string();
    assert!(e.contains("Drill3"), "{e}");
    assert!(other.doc.routing.as_ref().is_none_or(|r| r.job.toolpaths.is_empty()), "nothing made");
    run(&mut other, "routing.tool.add", json!({"name": "Drill3", "kind": "drill", "diameter": 3.0}));
    let loaded = run(&mut other, "routing.template.load", json!({"template": template, "sources": all_profiles(sk)}));
    assert_eq!(loaded["toolpaths"][0]["name"], "Small");
    // Not a template, or of a version this release does not read: refused.
    assert!(other.execute("routing.template.load", &json!({"template": {"toolpaths": []}, "sources": all_profiles(sk)})).is_err());
    let mut newer = template.clone();
    newer["version"] = json!(2);
    assert!(other.execute("routing.template.load", &json!({"template": newer, "sources": all_profiles(sk)})).is_err());
}

/// A template takes no more shapes in one source than a toolpath may hold, and says so when the
/// design's tool of that name is another shape than the template's.
#[test]
fn a_template_checks_its_shapes_and_says_which_tools_differ() {
    let (mut s, holes, _, _) = shapes_session();
    run(&mut s, "routing.toolpath.drill", json!({"tool": "Drill3", "sources": all_profiles(holes), "depth": 6.0, "name": "Small"}));
    let template = run(&mut s, "routing.template.save", json!({}))["template"].clone();
    let same = run(&mut s, "routing.template.load", json!({"template": template, "sources": all_profiles(holes)}));
    assert!(same.get("warnings").is_none(), "{same}");
    let count = |s: &Session| s.doc.routing.as_ref().map_or(0, |r| r.job.toolpaths.len());
    let before = count(&s);
    let picks = |n: usize| json!([{"type": "profiles", "sketch": holes, "loops": vec![["c1"]; n]}]);
    let e = s.execute("routing.template.load", &json!({"template": template, "sources": picks(65)})).unwrap_err().to_string();
    assert!(e.contains("65") && e.contains("64"), "{e}");
    assert_eq!(count(&s), before, "nothing made");

    let mut other = crate::session();
    let sk = run(&mut other, "sketch.create", json!({"plane": "XY", "name": "Holes"}))["sketch"].as_u64().unwrap();
    run(&mut other, "sketch.circle.center", json!({"center": [5, 5], "radius": 2}));
    run(&mut other, "sketch.finish", json!({}));
    run(&mut other, "routing.tool.add", json!({"name": "Drill3", "kind": "drill", "diameter": 4.0}));
    let loaded = run(&mut other, "routing.template.load", json!({"template": template, "sources": all_profiles(sk)}));
    let said = loaded["warnings"].as_array().unwrap();
    assert_eq!(said.len(), 1, "{loaded}");
    let said = said[0].as_str().unwrap();
    assert!(said.contains("Drill3") && said.contains("Small") && said.contains("3 mm") && said.contains("4 mm"), "{said}");
}

/// More closed shapes than one source may pick (64) come as several sources a toolpath takes.
#[test]
fn many_shapes_are_picked_as_several_sources() {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Drill3", "kind": "drill", "diameter": 3.0}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}))["sketch"].as_u64().unwrap();
    for i in 0..70 {
        run(&mut s, "sketch.circle.center", json!({"center": [10 * (i % 10), 10 * (i / 10)], "radius": 2}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let found = run(&mut s, "routing.toolpath.select", json!({"shapes": "closed"}));
    let sizes: Vec<usize> = found["sources"].as_array().unwrap().iter().map(|r| r["loops"].as_array().unwrap().len()).collect();
    assert_eq!((&found["shapes"], sizes), (&json!(70), vec![64, 6]));
    let op = computed_op(&mut s, "routing.toolpath.drill", json!({"tool": "Drill3", "sources": found["sources"], "depth": 2.0}));
    assert_eq!(cut_points(&op).len(), 70, "one plunge a hole; sketch {sk}");
}

/// The one operation `cmd` with `p` computes, through `routing.toolpath.paths`.
fn computed_op(s: &mut Session, cmd: &str, p: Value) -> Value {
    let made = run(s, cmd, p);
    let id = made["toolpath"]["id"].clone();
    let paths = run(s, "routing.toolpath.paths", json!({"toolpath": id}));
    let ops = paths["ops"].as_array().unwrap_or_else(|| panic!("paths has ops: {paths}"));
    assert_eq!(ops.len(), 1, "{cmd} makes one operation");
    ops[0].clone()
}

/// Every cutting move's point, in order.
fn cut_points(op: &Value) -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    for pass in op["passes"].as_array().unwrap_or_else(|| panic!("passes: {op}")) {
        for m in pass["moves"].as_array().unwrap_or_else(|| panic!("moves: {pass}")) {
            if m["rapid"] == false {
                let to = &m["to"];
                out.push([to[0].as_f64().unwrap(), to[1].as_f64().unwrap(), to[2].as_f64().unwrap()]);
            }
        }
    }
    out
}

#[test]
fn drilling_pecks_each_circle_to_depth() {
    let (mut s, holes, _, _) = shapes_session();
    let op = computed_op(&mut s, "routing.toolpath.drill", json!({"tool": "Drill3", "sources": all_profiles(holes), "depth": 6.0, "peck": 2.0}));
    let cuts = cut_points(&op);
    // Every cut is straight down at a circle's centre, (10, 10) or (40, 10).
    for p in &cuts {
        assert!(((p[0] - 10.0).abs() < 1e-9 || (p[0] - 40.0).abs() < 1e-9) && (p[1] - 10.0).abs() < 1e-9, "a cut off a hole centre: {p:?}");
    }
    // 6 mm in 2 mm pecks: -2, -4 and -6 at each hole, so six cutting moves.
    let mut depths: Vec<f64> = cuts.iter().map(|p| p[2]).collect();
    depths.sort_by(f64::total_cmp);
    assert_eq!(depths, vec![-6.0, -6.0, -4.0, -4.0, -2.0, -2.0]);
    // Only circles in the diameter range: the Ø6 one alone.
    let op =
        computed_op(&mut s, "routing.toolpath.drill", json!({"tool": "Drill3", "sources": all_profiles(holes), "depth": 6.0, "max_diameter": 8.0}));
    assert!(cut_points(&op).iter().all(|p| (p[0] - 10.0).abs() < 1e-9), "only the Ø6 circle is drilled");
}

/// The retract gap and the dwell after every peck, through the command.
#[test]
fn drilling_takes_a_retract_gap_and_a_dwell_after_every_peck() {
    let (mut s, holes, _, _) = shapes_session();
    let p = json!({"tool": "Drill3", "sources": all_profiles(holes), "depth": 4.0, "peck": 2.0, "full_retract": false,
        "retract_gap": 0.3, "max_diameter": 8.0});
    let op = computed_op(&mut s, "routing.toolpath.drill", p.clone());
    let rapids: Vec<f64> =
        op["passes"][0]["moves"].as_array().unwrap().iter().filter(|m| m["rapid"] == true).map(|m| m["to"][2].as_f64().unwrap()).collect();
    // The chip break lifts 0.3 from -2, and the tool comes back down to 0.3 above it.
    assert!(rapids.iter().filter(|z| (**z + 1.7).abs() < 1e-9).count() == 2, "{rapids:?}");
    for gap in [0.0, 10.5] {
        let mut bad = p.clone();
        bad["retract_gap"] = json!(gap);
        let why = s.execute("routing.toolpath.drill", &bad).unwrap_err().to_string();
        assert!(why.contains("retract gap"), "{why}");
    }
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0}));
    let mut dwelt = p.clone();
    dwelt["dwell_s"] = json!(0.5);
    let id = run(&mut s, "routing.toolpath.drill", dwelt.clone())["toolpath"]["id"].clone();
    let g4 = |s: &mut Session| {
        let r = run(s, "routing.export_gcode", json!({"files": "job"}));
        r["files"][0]["gcode"].as_str().unwrap().matches("G4 ").count()
    };
    let at_bottom = g4(&mut s);
    run(&mut s, "routing.toolpath.drill", json!({"id": id, "dwell_each_peck": true}));
    assert_eq!(g4(&mut s), at_bottom + 1, "one more dwell: after the first of the hole's two pecks");
}

#[test]
fn thread_milling_follows_the_hole_at_its_cutting_radius() {
    let (mut s, holes, _, _) = shapes_session();
    let op = computed_op(
        &mut s,
        "routing.toolpath.thread_mill",
        json!({"tool": "TM", "sources": all_profiles(holes), "pitch": 1.0, "length": 3.0, "radial_passes": 1, "min_diameter": 9.0}),
    );
    // The Ø10 hole only; an internal thread at full depth puts the Ø4 tool's centre on radius
    // 5 - 2 = 3 at the bottom, so the helix spans x 37..43 and y 7..13, down to the length.
    let (x0, x1, y0, y1, z0, _) = extents(&op);
    assert!((x0 - 37.0).abs() < 1e-6 && (x1 - 43.0).abs() < 1e-6, "x {x0}..{x1}");
    assert!((y0 - 7.0).abs() < 1e-6 && (y1 - 13.0).abs() < 1e-6, "y {y0}..{y1}");
    assert!((z0 + 3.0).abs() < 1e-9, "the thread's length: {z0}");
    // Three turns of 1 mm pitch: the cut's depth falls by 3 mm over the helix, never upward.
    let cuts = cut_points(&op);
    let helix: Vec<f64> = cuts.iter().map(|p| p[2]).collect();
    assert!(helix.windows(2).all(|w| w[1] >= w[0] - 1e-9) || helix.windows(2).all(|w| w[1] <= w[0] + 1e-9), "a helix runs one way in Z");
}

/// A fit allowance, conventional milling, a multi-point tool and a hole cleared first, through the
/// command.
#[test]
fn thread_milling_takes_a_fit_a_direction_tool_points_and_clears_first() {
    let (mut s, holes, _, _) = shapes_session();
    let thread = |s: &mut Session, extra: Value| {
        let mut p = json!({"tool": "TM", "sources": all_profiles(holes), "pitch": 1.0, "length": 4.0, "radial_passes": 1, "min_diameter": 9.0});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let made = run(s, "routing.toolpath.thread_mill", p);
        run(s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"]}))["ops"][0].clone()
    };
    // 0.2 looser: the Ø4 tool's centre on radius 3.2 at full depth, not 3.
    let (x0, x1, _, _, _, _) = extents(&thread(&mut s, json!({"fit_allowance": 0.2, "name": "Loose"})));
    assert!((x0 - 36.8).abs() < 1e-6 && (x1 - 43.2).abs() < 1e-6, "x {x0}..{x1}");
    // Conventional in a hole: the helix comes down instead of going up.
    let first_and_last = |op: &Value| {
        let pass = &op["passes"][0]["moves"];
        let n = pass.as_array().unwrap().len();
        (pass[3]["to"][2].as_f64().unwrap(), pass[n - 2]["to"][2].as_f64().unwrap())
    };
    let (a, b) = first_and_last(&thread(&mut s, json!({"name": "Climb"})));
    assert!(b > a, "climb goes up: {a} -> {b}");
    let (a, b) = first_and_last(&thread(&mut s, json!({"direction": "conventional", "name": "Conventional"})));
    assert!(b < a, "conventional comes down: {a} -> {b}");
    // Two points, 4 turns: two bands of a turn each.
    assert_eq!(thread(&mut s, json!({"tool_points": 2, "name": "Two points"}))["passes"].as_array().unwrap().len(), 2);
    // Cleared first: a bore before the thread.
    assert_eq!(thread(&mut s, json!({"clear_first": true, "name": "Cleared"}))["passes"].as_array().unwrap().len(), 2);
    for bad in
        [json!({"fit_allowance": -0.1}), json!({"tool_points": 0}), json!({"tool_points": 101}), json!({"clear_first": true, "internal": false})]
    {
        let mut p = json!({"tool": "TM", "sources": all_profiles(holes), "pitch": 1.0, "length": 4.0});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert!(s.execute("routing.toolpath.thread_mill", &p).is_err(), "{bad} refused");
    }
}

/// A chamfer sized by its depth, an overcut that takes the tip off the edge, the line at the
/// bevel's top, and a ball nose's chamfer at a set angle, through the command.
#[test]
fn a_chamfer_by_depth_with_an_overcut_the_line_at_the_top_or_a_ball_nose() {
    let (mut s, _, rect, _) = shapes_session();
    let chamfer = |s: &mut Session, extra: Value| {
        let mut p = json!({"tool": "V90", "sources": all_profiles(rect)});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        extents(&computed_op(s, "routing.toolpath.chamfer", p))
    };
    // By depth: 1.5 deep, the 90° bit's tip on the rectangle's edge.
    let (x0, _, _, _, z0, _) = chamfer(&mut s, json!({"size_by": "depth", "depth": 1.5}));
    assert!((z0 + 1.5).abs() < 1e-9 && x0.abs() < 1e-9, "x0 {x0} z0 {z0}");
    // A 2 mm chamfer and 0.5 overcut: 2.5 deep, the tip 0.5 off the edge.
    let (x0, _, _, _, z0, _) = chamfer(&mut s, json!({"width": 2.0, "overcut": 0.5}));
    assert!((z0 + 2.5).abs() < 1e-9 && (x0 + 0.5).abs() < 1e-6, "x0 {x0} z0 {z0}");
    // The line at the top: 2 deep, the tip 2 out, so the flank meets the line on the top face.
    let (x0, _, _, _, z0, _) = chamfer(&mut s, json!({"width": 2.0, "line_at": "top"}));
    assert!((z0 + 2.0).abs() < 1e-9 && (x0 + 2.0).abs() < 1e-6, "x0 {x0} z0 {z0}");
    let p = json!({"tool": "V90", "sources": all_profiles(rect), "width": 2.0, "line_at": "top", "overcut": 0.5});
    let why = s.execute("routing.toolpath.chamfer", &p).unwrap_err().to_string();
    assert!(why.contains("overcut"), "{why}");
    // A ball nose at 45°, 2 mm wide: its last pass touches the face at the line, the ball's tip
    // r·(1 - sin 45°) below it.
    run(&mut s, "routing.tool.add", json!({"name": "Ball6", "kind": "ball_nose", "diameter": 6.0, "stepover": 0.1}));
    let op = computed_op(&mut s, "routing.toolpath.chamfer", json!({"tool": "Ball6", "sources": all_profiles(rect), "width": 2.0}));
    let (_, _, _, _, z0, _) = extents(&op);
    let tip = -2.0 - 3.0 * (1.0 - cad_geom::det::sin(45f64.to_radians()));
    assert!((z0 - tip).abs() < 1e-6, "{z0} vs {tip}");
    assert!(op["passes"].as_array().unwrap().len() > 3, "passes a stepover apart down the face");
}

#[test]
fn chamfer_and_prism_cut_as_deep_as_the_v_bit_reaches() {
    let (mut s, _, rect, _) = shapes_session();
    // A 90° V-bit's cut is as wide as it is deep: a 2 mm chamfer is 2 mm deep, its tip on the
    // rectangle's edge.
    let op = computed_op(&mut s, "routing.toolpath.chamfer", json!({"tool": "V90", "sources": all_profiles(rect), "width": 2.0}));
    let (x0, x1, y0, y1, z0, z1) = extents(&op);
    assert!((z0 + 2.0).abs() < 1e-9 && (z1 + 2.0).abs() < 1e-9, "z {z0}..{z1}");
    assert!(x0.abs() < 1e-9 && (x1 - 20.0).abs() < 1e-9 && y0.abs() < 1e-9 && (y1 - 10.0).abs() < 1e-9, "on the edge");
    // A prism with no height peaks each shape at the surface: the 10 mm-wide rectangle's
    // half-width, 5 mm, under a 90° bit.
    let op = computed_op(&mut s, "routing.toolpath.prism", json!({"tool": "V90", "sources": all_profiles(rect)}));
    let (_, _, _, _, z0, _) = extents(&op);
    assert!((z0 + 5.0).abs() < 1e-9, "the prism's depth: {z0}");
}

/// A cross-hatch fill, a number of passes and a nose cone, through the command.
#[test]
fn quick_engrave_cross_hatches_goes_over_again_and_notes_a_nose_cone() {
    let (mut s, _, rect, _) = shapes_session();
    let engrave = |s: &mut Session, extra: Value| {
        let mut p = json!({"tool": "V90", "sources": all_profiles(rect), "depth": 0.3});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let made = run(s, "routing.toolpath.quick_engrave", p);
        run(s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"]}))["ops"][0].clone()
    };
    // Cross-hatch: the raster's rows along X, and rows along Y as well.
    let runs = |op: &Value, along_x: bool| {
        // Pass by pass: the jump from one pass's end to the next's start is not a cut.
        let each: Vec<Value> = op["passes"].as_array().unwrap().iter().map(|pass| json!({"passes": [pass]})).collect();
        each.iter()
            .map(cut_points)
            .flat_map(|pts| pts.windows(2).map(|w| [w[0], w[1]]).collect::<Vec<_>>())
            .filter(|w| {
                let (dx, dy) = ((w[1][0] - w[0][0]).abs(), (w[1][1] - w[0][1]).abs());
                let inside = |p: &[f64; 3]| p[0] > 0.2 && p[0] < 19.8 && p[1] > 0.2 && p[1] < 9.8;
                inside(&w[0]) && inside(&w[1]) && if along_x { dx > 1.0 && dy < 1e-9 } else { dy > 1.0 && dx < 1e-9 }
            })
            .count()
    };
    let raster = engrave(&mut s, json!({"fill": "raster", "name": "Raster"}));
    let hatch = engrave(&mut s, json!({"fill": "cross_hatch", "name": "Hatch"}));
    assert!(runs(&raster, true) > 0 && runs(&raster, false) == 0, "raster: {} along X, {} along Y", runs(&raster, true), runs(&raster, false));
    assert!(runs(&hatch, true) > 0 && runs(&hatch, false) > 0, "rows both ways");
    // Three passes: the outline three times over, every cut at the one depth.
    let once = engrave(&mut s, json!({"name": "Once"}));
    let thrice = engrave(&mut s, json!({"pass_count": 3, "name": "Thrice"}));
    assert_eq!(cut_points(&thrice).len(), 3 * cut_points(&once).len());
    assert!(cut_points(&thrice).iter().all(|p| (p[2] + 0.3).abs() < 1e-9));
    for bad in [json!(0), json!(51), json!(1.5), json!("two")] {
        let p = json!({"tool": "V90", "sources": all_profiles(rect), "depth": 0.3, "pass_count": bad});
        assert!(s.execute("routing.toolpath.quick_engrave", &p).is_err(), "pass_count {bad} refused");
    }
    // A nose cone: the same cut, and a note to set the cutter's reach.
    let nose = engrave(&mut s, json!({"nose_cone": true, "name": "Nose"}));
    assert_eq!(cut_points(&nose), cut_points(&once));
    let notes = nose["warnings"].to_string();
    assert!(notes.contains("nose cone") && notes.contains("0.3 mm"), "{nose}");
}

/// A diamond drag on Quick Engrave scratches the lines at its pressure with the spindle off, and
/// says how wide and deep the line is.
#[test]
fn quick_engrave_drags_a_diamond_with_the_spindle_off() {
    let (mut s, _, rect, _) = shapes_session();
    // A 90° diamond with a 0.2 mm tip: the line is 0.2 mm wide and about 0.1 mm deep.
    run(&mut s, "routing.tool.add", json!({"name": "Diamond", "kind": "v_bit", "diameter": 3.0, "angle_deg": 90.0, "tip_diameter": 0.2}));
    let drag = json!({"tool": "Diamond", "sources": all_profiles(rect), "depth": 0.3, "diamond_drag": true, "drag_pressure": 0.8, "name": "Drag"});
    let made = run(&mut s, "routing.toolpath.quick_engrave", drag.clone());
    let op = run(&mut s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"]}))["ops"][0].clone();
    assert!(cut_points(&op).iter().all(|p| (p[2] + 0.8).abs() < 1e-9), "every cut at the pressure, not the depth");
    let notes = op["warnings"].to_string();
    assert!(notes.contains("spindle off") && notes.contains("0.2 mm wide") && notes.contains("0.1 mm deep"), "{notes}");
    run(&mut s, "routing.job_setup", json!({"thickness": 3.0}));
    let program = run(&mut s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    assert!(program.lines().any(|l| l == "M5") && !program.lines().any(|l| l.starts_with("M3 ")), "the spindle never starts:\n{program}");
    // Refused: a tool other than a V-bit, a V-bit with no tip, a fill, a pressure out of range.
    run(&mut s, "routing.tool.add", json!({"name": "Sharp", "kind": "v_bit", "diameter": 3.0, "angle_deg": 90.0}));
    run(&mut s, "routing.tool.add", json!({"name": "EM3", "kind": "end_mill", "diameter": 3.0}));
    for (extra, why) in [
        (json!({"tool": "EM3"}), "a V-bit"),
        (json!({"tool": "Sharp"}), "tip diameter"),
        (json!({"fill": "raster"}), "the lines only"),
        (json!({"drag_pressure": 0.01}), "pressure"),
        (json!({"drag_pressure": 6.0}), "pressure"),
    ] {
        let mut p = drag.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p["name"] = json!("Bad");
        let e = s.execute("routing.toolpath.quick_engrave", &p).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains(why), "{extra}: {e}");
    }
}

/// Fluting's ramps as a percentage of each line: the 50 mm line ramps over 10 mm at 20%; out of
/// range it is refused.
#[test]
fn fluting_ramps_by_a_percentage_of_the_line() {
    let (mut s, _, _, line) = shapes_session();
    let op = computed_op(
        &mut s,
        "routing.toolpath.fluting",
        json!({"tool": "Ball", "sources": all_profiles(line), "depth": 3.0, "ramp": "start", "ramp_by": "percent", "ramp_pct": 20.0, "smooth": false}),
    );
    for p in cut_points(&op) {
        let want = if p[0] >= 10.0 { -3.0 } else { -3.0 * p[0] / 10.0 };
        assert!((p[2] - want).abs() < 1e-9, "{p:?}: not {want}");
    }
    for bad in [json!(0.0), json!(150.0), json!("half")] {
        let p = json!({"tool": "Ball", "sources": all_profiles(line), "depth": 3.0, "ramp_by": "percent", "ramp_pct": bad});
        assert!(s.execute("routing.toolpath.fluting", &p).is_err(), "ramp_pct {bad} refused");
    }
}

#[test]
fn quick_engrave_and_fluting_follow_the_lines() {
    let (mut s, _, rect, line) = shapes_session();
    let op = computed_op(&mut s, "routing.toolpath.quick_engrave", json!({"tool": "V90", "sources": all_profiles(rect), "depth": 0.3}));
    let cuts = cut_points(&op);
    assert!(cuts.iter().all(|p| (p[2] + 0.3).abs() < 1e-9), "every cut at the engraving's depth");
    let on_edge = |p: &[f64; 3]| p[0].abs() < 1e-9 || (p[0] - 20.0).abs() < 1e-9 || p[1].abs() < 1e-9 || (p[1] - 10.0).abs() < 1e-9;
    assert!(cuts.iter().all(on_edge), "along the rectangle's outline");
    // A fill adds rows inside the outline.
    let filled =
        computed_op(&mut s, "routing.toolpath.quick_engrave", json!({"tool": "V90", "sources": all_profiles(rect), "depth": 0.3, "fill": "raster"}));
    assert!(cut_points(&filled).iter().any(|p| !on_edge(p)), "the fill cuts inside the outline");
    // Fluting, ramped both ends over 10 mm: full depth through the middle, shallow at both ends.
    let op = computed_op(
        &mut s,
        "routing.toolpath.fluting",
        json!({"tool": "Ball", "sources": all_profiles(line), "depth": 3.0, "ramp": "both", "ramp_length": 10.0}),
    );
    let cuts = cut_points(&op);
    // Every sample from x 10 to x 40, past both 10 mm ramps, is at full depth.
    let middle: Vec<&[f64; 3]> = cuts.iter().filter(|p| p[0] >= 10.0 + 1e-6 && p[0] <= 40.0 - 1e-6).collect();
    assert!(!middle.is_empty() && middle.iter().all(|p| (p[2] + 3.0).abs() < 1e-9), "full depth in the middle: {middle:?}");
    let (first, last) = (cuts.first().unwrap(), cuts.last().unwrap());
    assert!(first[2] > -1e-9 && last[2] > -1e-9, "both ends rise to the surface: {first:?} {last:?}");
    assert!(cuts.iter().all(|p| p[1].abs() < 1e-9 && p[2] >= -3.0 - 1e-9), "along the line, never past the depth");
}

#[test]
fn a_2d_kind_refuses_geometry_it_cannot_cut() {
    let (mut s, holes, rect, line) = shapes_session();
    // Drilling a sketch without circles, fluting a closed rectangle (no open lines): refused at
    // compute, the saved toolpath left as it was.
    let made = run(&mut s, "routing.toolpath.drill", json!({"tool": "Drill3", "sources": all_profiles(rect), "depth": 3.0}));
    let id = made["toolpath"]["id"].clone();
    refuse(&mut s, "routing.toolpath.paths", json!({"toolpath": id}));
    // A V-bit kind refuses an end mill; a chamfer refuses an open line (no closed profile).
    refuse(&mut s, "routing.toolpath.chamfer", json!({"tool": "Drill3", "sources": all_profiles(rect), "width": 1.0}));
    let made = run(&mut s, "routing.toolpath.fluting", json!({"tool": "Ball", "sources": all_profiles(holes), "depth": 1.0}));
    let id = made["toolpath"]["id"].clone();
    refuse(&mut s, "routing.toolpath.paths", json!({"toolpath": id}));
    let _ = line;
}

#[test]
fn hostile_2d_kind_params_never_panic() {
    let (mut s, holes, rect, line) = shapes_session();
    let cases: [(&str, &str, u64, Vec<Value>); 6] = [
        (
            "routing.toolpath.drill",
            "Drill3",
            holes,
            vec![
                json!({"depth": -1.0}),
                json!({"peck": -1.0}),
                json!({"peck": "x"}),
                json!({"dwell_s": 1e9}),
                json!({"full_retract": "yes"}),
                json!({"min_diameter": -1.0}),
                json!({"depth": 1000.0, "peck": 0.001}),
                json!({"ramp": "both"}),
            ],
        ),
        (
            "routing.toolpath.thread_mill",
            "TM",
            holes,
            vec![
                json!({"pitch": 0.0}),
                json!({"pitch": -1.0}),
                json!({"length": 0.0}),
                json!({"radial_passes": 0}),
                json!({"radial_passes": 101}),
                json!({"radial_passes": 1.5}),
                json!({"internal": 1}),
                json!({"pitch": 0.001, "length": 100.0}),
                json!({"thread_depth": -1.0}),
            ],
        ),
        (
            "routing.toolpath.chamfer",
            "V90",
            rect,
            vec![
                json!({"width": 0.0}),
                json!({"width": -2.0}),
                json!({"side": "on_top"}),
                json!({"direction": 3}),
                json!({"step": 0.0}),
                json!({"step": 1e-6}),
                json!({"width": 1e6}),
                // The later settings, each out of its range; `depth` is one of them now.
                json!({"size_by": "depth", "depth": -2.0}),
                json!({"size_by": "height"}),
                json!({"overcut": -0.5}),
                json!({"overcut": 1e6}),
                json!({"line_at": "middle"}),
                json!({"line_at": "top", "overcut": 0.5}),
                json!({"height": 2.0}),
            ],
        ),
        (
            "routing.toolpath.prism",
            "V90",
            rect,
            vec![json!({"height": -1.0}), json!({"step": 0.0}), json!({"direction": "sideways"}), json!({"width": 1.0})],
        ),
        (
            "routing.toolpath.quick_engrave",
            "V90",
            rect,
            vec![
                json!({"depth": 0.0}),
                json!({"fill": "spiral"}),
                // The fill's own bounds check only with a fill on (as a pocket's tabs do).
                json!({"fill": "offset", "fill_stepover": 0.0}),
                json!({"fill": "offset", "fill_stepover": 2.0}),
                json!({"fill": "raster", "step": 0.0}),
                json!({"raster_angle_deg": "north"}),
                json!({"fill": "raster", "fill_stepover": 0.05, "depth": 1e-6}),
                json!({"ramp": "start"}),
            ],
        ),
        (
            "routing.toolpath.fluting",
            "Ball",
            line,
            vec![
                json!({"depth": 0.0}),
                json!({"ramp": "middle"}),
                json!({"ramp_length": -1.0}),
                json!({"smooth": "very"}),
                json!({"step": 0.0}),
                json!({"step": 1e-9}),
                json!({"fill": "none"}),
            ],
        ),
    ];
    for (cmd, tool, sketch, bad) in cases {
        for p in bad {
            let mut q = p.clone();
            let obj = q.as_object_mut().unwrap();
            obj.entry("tool").or_insert(json!(tool));
            obj.entry("sources").or_insert(all_profiles(sketch));
            refuse(&mut s, cmd, q);
        }
        // The shared fields, for every kind.
        for p in
            [json!({"tool": 5}), json!({"tool": "Missing"}), json!({"sources": []}), json!({"name": ""}), json!({"id": 1.5}), json!({"bogus": 1})]
        {
            let mut q = p.clone();
            let obj = q.as_object_mut().unwrap();
            obj.entry("tool").or_insert(json!(tool));
            obj.entry("sources").or_insert(all_profiles(sketch));
            refuse(&mut s, cmd, q);
        }
    }
}

#[test]
fn paths_takes_the_toolpath_as_a_number_or_a_string() {
    let (mut s, holes, _, _) = shapes_session();
    let made = run(&mut s, "routing.toolpath.drill", json!({"tool": "Drill3", "sources": all_profiles(holes), "depth": 2.0, "name": "Holes"}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    for key in [json!(id), json!(id.to_string()), json!("holes")] {
        let r = run(&mut s, "routing.toolpath.paths", json!({"toolpath": key}));
        assert_eq!(r["ops"][0]["name"], "Holes", "{key}");
    }
}

/// A job built by commands for the export: 100 × 50 × 18 mm material from the origin, a Ø3.175
/// end mill (3 mm passes) and a Ø3 drill, a 40 × 20 rectangle from (10, 10) profiled outside 6 mm
/// deep (two passes, no ramp), and a Ø6 hole at (30, 20) drilled 3 mm. Returns the session.
fn export_session() -> Session {
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Drill3", "kind": "drill", "diameter": 3.0}));
    let part = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let hole = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [30, 20], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "routing.toolpath.profile",
        json!({"name": "Outline", "tool": "Bit", "sources": all_profiles(part), "depth": 6.0, "ramp_angle_deg": 0.0}),
    );
    run(&mut s, "routing.toolpath.drill", json!({"name": "Hole", "tool": "Drill3", "sources": all_profiles(hole), "depth": 3.0}));
    s
}

/// Every cutting move's point in a G-code program's G1 lines (X, Y, Z as the line gives them,
/// the last given when a word is left out).
fn g1_points(gcode: &str) -> Vec<[f64; 3]> {
    let mut at = [0.0f64; 3];
    let mut out = Vec::new();
    for line in gcode.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let moving = words.first().is_some_and(|w| *w == "G1" || *w == "G01" || *w == "G0" || *w == "G00");
        if !moving {
            continue;
        }
        for w in &words[1..] {
            let (axis, v) = w.split_at(1);
            let Ok(v) = v.parse::<f64>() else { continue };
            match axis {
                "X" => at[0] = v,
                "Y" => at[1] = v,
                "Z" => at[2] = v,
                _ => {}
            }
        }
        if words[0] == "G1" || words[0] == "G01" {
            out.push(at);
        }
    }
    out
}

#[test]
fn export_gcode_writes_the_job_as_the_golden_program() {
    let mut s = export_session();
    let before = s.doc.to_json();
    let r = run(&mut s, "routing.export_gcode", json!({"files": "job", "name": "Panel"}));
    assert_eq!(s.doc.to_json(), before, "an export changes nothing");
    let files = r["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{r}");
    assert_eq!(files[0]["name"], "Panel.nc");
    let gcode = files[0]["gcode"].as_str().unwrap();
    assert_eq!(files[0]["bytes"].as_u64().unwrap() as usize, gcode.len());
    // The whole program, against the file generated once from this design and checked by hand:
    // the profile's two 3 mm passes 1.5875 mm outside the 40 × 20 rectangle, then the tool change
    // at the spot 1 in from the material's corner (X25.4 Y25.4) and the hole at X30 Y20 to Z-3. With no machine setup the job's default home (X0 Y0) applies:
    // the program moves there first and returns there at Z20 when it ends.
    let golden = include_str!("routing_export_panel.nc");
    if gcode != golden {
        let line = gcode.lines().zip(golden.lines()).position(|(a, b)| a != b).unwrap_or(gcode.lines().count().min(golden.lines().count()));
        panic!("the program differs from the golden at line {}:\n{gcode}", line + 1);
    }
}

#[test]
fn export_gcode_places_the_job_at_its_datum_and_z_zero() {
    let mut s = export_session();
    let at_origin = run(&mut s, "routing.export_gcode", json!({"toolpaths": ["Outline"]}));
    let base = g1_points(at_origin["files"][0]["gcode"].as_str().unwrap());
    // The profile's outside offset: X 8.4125..51.5875, down to Z-6.
    let lo = |i: usize| base.iter().map(|p| p[i]).fold(f64::INFINITY, f64::min);
    let hi = |i: usize| base.iter().map(|p| p[i]).fold(f64::NEG_INFINITY, f64::max);
    assert!((lo(0) - 8.4125).abs() < 1e-3 && (hi(0) - 51.5875).abs() < 1e-3, "x {}..{}", lo(0), hi(0));
    assert!((lo(2) + 6.0).abs() < 1e-3, "z {}", lo(2));
    // X0 Y0 at the material's centre (50, 25), Z0 on the bed (18 mm below the top): every cut
    // moves by (-50, -25, +18).
    run(&mut s, "routing.job_setup", json!({"datum": "center", "z_zero": "bed"}));
    let moved = run(&mut s, "routing.export_gcode", json!({"toolpaths": ["Outline"]}));
    let placed = g1_points(moved["files"][0]["gcode"].as_str().unwrap());
    assert_eq!(placed.len(), base.len());
    for (a, b) in base.iter().zip(&placed) {
        assert!((b[0] - (a[0] - 50.0)).abs() < 1e-3 && (b[1] - (a[1] - 25.0)).abs() < 1e-3 && (b[2] - (a[2] + 18.0)).abs() < 1e-3, "{a:?} -> {b:?}");
    }
}

#[test]
fn export_gcode_splits_names_and_writes_files() {
    let mut s = export_session();
    // A file per toolpath, numbered in cutting order.
    let r = run(&mut s, "routing.export_gcode", json!({}));
    let names: Vec<&str> = r["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Untitled - 1 Outline.nc", "Untitled - 2 Hole.nc"], "the design's name, then the number and the toolpath");
    let listed = run(&mut s, "routing.list", json!({}));
    let hole = listed["toolpaths"][1]["id"].as_u64().unwrap();
    let r = run(&mut s, "routing.export_gcode", json!({"numbered": false, "toolpaths": [hole, "outline"]}));
    let names: Vec<&str> = r["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Untitled - Outline.nc", "Untitled - Hole.nc"], "cutting order, whatever order they were named in");
    // The job's name, given, starts every file's; so does the design's own name.
    let r = run(&mut s, "routing.export_gcode", json!({"name": "Kitchen door"}));
    let names: Vec<&str> = r["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Kitchen door - 1 Outline.nc", "Kitchen door - 2 Hole.nc"]);
    s.doc_mut().name = "Bath door".into();
    let r = run(&mut s, "routing.export_gcode", json!({}));
    assert_eq!(r["files"][0]["name"], "Bath door - 1 Outline.nc");
    s.doc_mut().name = "Untitled".into();
    // Into a folder, and into a zip: the same programs as the reply's text.
    let text = run(&mut s, "routing.export_gcode", json!({}));
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("out");
    let written = run(&mut s, "routing.export_gcode", json!({"path": folder.to_string_lossy()}));
    assert!(written["files"][0].get("gcode").is_none(), "a written export carries no text");
    for f in text["files"].as_array().unwrap() {
        let on_disk = std::fs::read_to_string(folder.join(f["name"].as_str().unwrap())).unwrap();
        assert_eq!(on_disk, f["gcode"].as_str().unwrap());
    }
    let zip_path = dir.path().join("job.zip");
    run(&mut s, "routing.export_gcode", json!({"path": zip_path.to_string_lossy()}));
    let zipped = solidcraft_io::safe_zip::read(
        &std::fs::read(&zip_path).unwrap(),
        solidcraft_io::safe_zip::Limits { max_entries: 16, max_entry_bytes: 1 << 20, max_total_bytes: 1 << 22 },
    )
    .unwrap();
    let in_zip: Vec<(&str, &[u8])> = zipped.iter().map(|f| (f.path.as_str(), f.bytes.as_slice())).collect();
    let expected: Vec<(&str, &[u8])> =
        text["files"].as_array().unwrap().iter().map(|f| (f["name"].as_str().unwrap(), f["gcode"].as_str().unwrap().as_bytes())).collect();
    assert_eq!(in_zip, expected);
}

/// A pocket cuts climb unless asked: the choice changes its program and leaves it stale, and a
/// climb one is the toolpath it was before pockets had the choice.
#[test]
fn a_pocket_is_cut_the_way_it_is_asked() {
    let mut s = pocketed([0.0, 0.0], [60.0, 20.0]);
    run(&mut s, "routing.job_setup", json!({"thickness": 18.0}));
    let program = |s: &mut Session| run(s, "routing.export_gcode", json!({}))["files"][0]["gcode"].as_str().unwrap().to_string();
    let listed = run(&mut s, "routing.list", json!({}));
    let id = listed["toolpaths"][0]["id"].as_u64().unwrap();
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let climb = program(&mut s);
    let r = run(&mut s, "routing.toolpath.pocket", json!({"id": id, "direction": "climb"}));
    assert_eq!(r["toolpath"]["kind"]["direction"], "climb");
    assert_eq!(state_of(&mut s, id), "up_to_date");
    run(&mut s, "routing.toolpath.pocket", json!({"id": id, "direction": "conventional"}));
    assert_ne!(state_of(&mut s, id), "up_to_date");
    assert_ne!(program(&mut s), climb);
    refuse(&mut s, "routing.toolpath.pocket", json!({"id": id, "direction": "sideways"}));
}

/// An export never replaces a file: with any of its names taken, all of it is the next copy.
#[test]
fn an_export_never_replaces_a_file() {
    let mut s = export_session();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Untitled - 2 Hole.nc"), "mine").unwrap();
    let p = json!({"path": dir.path().to_string_lossy()});
    for n in 1..=2 {
        let r = run(&mut s, "routing.export_gcode", p.clone());
        assert_eq!(r["copy"], n);
        for (f, name) in
            r["files"].as_array().unwrap().iter().zip([format!("Untitled - 1 Outline copy {n}.nc"), format!("Untitled - 2 Hole copy {n}.nc")])
        {
            assert_eq!(f["name"], name);
            assert_eq!(std::fs::read(dir.path().join(&name)).unwrap().len(), f["bytes"].as_u64().unwrap() as usize);
        }
    }
    assert!(!dir.path().join("Untitled - 1 Outline.nc").exists(), "the files of one export stay together");
    assert_eq!(std::fs::read_to_string(dir.path().join("Untitled - 2 Hole.nc")).unwrap(), "mine");
    let zip = dir.path().join("job.zip");
    let first = run(&mut s, "routing.export_gcode", json!({"path": zip.to_string_lossy()}));
    assert!(first.get("copy").is_none());
    let held = std::fs::read(&zip).unwrap();
    let r = run(&mut s, "routing.export_gcode", json!({"path": zip.to_string_lossy()}));
    assert_eq!(r["path"], dir.path().join("job copy 1.zip").to_string_lossy().as_ref());
    assert!(dir.path().join("job copy 1.zip").is_file());
    assert_eq!(std::fs::read(&zip).unwrap(), held);
}

/// A renamed toolpath's program and warnings say its name now, though its kept result was computed
/// under the old one.
#[test]
fn an_export_after_a_rename_says_the_new_name() {
    let mut s = pocketed([200.0, 70.0], [260.0, 90.0]);
    run(&mut s, "routing.job_setup", json!({"width": 60.0, "height": 20.0, "x": 0.0, "y": 0.0}));
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    run(&mut s, "routing.toolpath.rename", json!({"toolpath": "P", "name": "Pocket 33"}));
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": "Pocket 33"}));
    assert_eq!((&paths["name"], &paths["ops"][0]["name"]), (&json!("Pocket 33"), &json!("Pocket 33")), "the paths say it too");
    let r = run(&mut s, "routing.export_gcode", json!({}));
    assert!(r["warnings"][0].as_str().unwrap().starts_with("Pocket 33 goes outside"), "{}", r["warnings"]);
    assert!(r["files"][0]["gcode"].as_str().unwrap().contains("( -- Pocket 33 -- )"));
}

/// A kept result is exported under the names a fresh one has, renamed or not: an inlay's pocket and
/// plug stay told apart, and only what clears is called clearing.
#[test]
fn an_inlays_export_names_its_parts_after_a_rename() {
    let (mut s, _, rect, _) = shapes_session();
    for (name, kind, d) in [("Flat3", "end_mill", 3.0), ("V", "v_bit", 12.0)] {
        run(
            &mut s,
            "routing.tool.add",
            json!({"name": name, "kind": kind, "diameter": d, "pass_depth": 10.0, "rpm": 18000, "feed": 1000, "plunge_feed": 300}),
        );
    }
    run(&mut s, "routing.job_setup", json!({"thickness": 18.0}));
    // Its cuts, or its small material, leave no room for the tool change spot
    // (CAMCarve/routing#201), and the spot is not what it tests.
    run(&mut s, "routing.machine_setup", json!({"change_spot": false}));
    let inlay = json!({"tool": "V", "clear_tool": "Flat3", "sources": all_profiles(rect), "pocket_depth": 2.0, "start_depth": 1.0, "male_depth": 2.0,
        "margin": 10.0, "part": "both", "name": "Star"});
    run(&mut s, "routing.toolpath.inlay", inlay);
    let names = |s: &mut Session| -> Vec<String> {
        let r = run(s, "routing.export_gcode", json!({"files": "job"}));
        let files = r["files"].as_array().unwrap().iter().map(|f| f["gcode"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        files.iter().flat_map(|g| g.lines()).filter_map(|l| l.strip_prefix("( -- ")?.strip_suffix(" -- )").map(str::to_string)).collect()
    };
    let fresh = names(&mut s);
    assert!(fresh.len() >= 4 && fresh.iter().any(|n| n.contains("- plug")), "{fresh:?}");
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(names(&mut s), fresh, "kept");
    run(&mut s, "routing.toolpath.rename", json!({"toolpath": "Star", "name": "Moon"}));
    let moon: Vec<String> = fresh.iter().map(|n| n.replace("Star", "Moon")).collect();
    assert_eq!(names(&mut s), moon, "renamed");
}

#[test]
fn export_gcode_refuses_what_it_cannot_write() {
    // No Job Setup: nothing to place the job on.
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 3.0}));
    refuse(&mut s, "routing.export_gcode", json!({}));
    // A toolpath on side 2 of a single-sided job: it would be cut on the wrong face.
    let mut s = export_session();
    let outline = outline_id(&mut s);
    run(&mut s, "routing.toolpath.profile", json!({"id": outline, "material_side": 2}));
    refuse(&mut s, "routing.export_gcode", json!({}));
    run(&mut s, "routing.toolpath.profile", json!({"id": outline, "material_side": 1}));
    for p in [
        json!({"toolpaths": []}),
        json!({"toolpaths": ["Missing"]}),
        json!({"toolpaths": [99]}),
        json!({"toolpaths": "Outline"}),
        json!({"toolpaths": [1.5]}),
        json!({"toolpaths": [true]}),
        json!({"files": "sheet"}),
        json!({"files": 1}),
        json!({"numbered": "yes"}),
        json!({"name": ""}),
        json!({"name": 5}),
        json!({"path": 5}),
        json!({"bogus": 1}),
    ] {
        refuse(&mut s, "routing.export_gcode", p);
    }
}

/// The export answers from the result the session keeps for a toolpath's inputs as they are now —
/// what a regeneration beside the window computed — giving the toolpath's own tool the job
/// material's feeds as a fresh computation does: the same program, byte for byte, and nothing
/// computed. The tools were picked for MDF and the job is now Oak, so the feeds are rewritten
/// (F2000 for the end mill, Oak's), and the V-carve's clearing tool rides along as computed.
#[test]
fn export_answers_from_the_kept_result_with_the_same_program() {
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"}));
    // Its cuts, or its small material, leave no room for the tool change spot
    // (CAMCarve/routing#201), and the spot is not what it tests.
    run(&mut s, "routing.machine_setup", json!({"change_spot": false}));
    run(
        &mut s,
        "routing.tool.add",
        json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0, "feed": 1000.0, "plunge_feed": 300.0, "rpm": 18000.0}),
    );
    run(
        &mut s,
        "routing.tool.add",
        json!({"name": "V", "kind": "v_bit", "diameter": 12.7, "angle_deg": 60.0, "pass_depth": 1.5, "feed": 800.0, "plunge_feed": 300.0, "rpm": 18000.0}),
    );
    let part = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "routing.toolpath.profile",
        json!({"name": "Outline", "tool": "Bit", "sources": all_profiles(part), "depth": 6.0, "ramp_angle_deg": 0.0}),
    );
    run(
        &mut s,
        "routing.toolpath.vcarve",
        json!({"name": "Carve", "tool": "V", "clear_tool": "Bit", "sources": all_profiles(part), "max_depth": 1.5}),
    );
    run(&mut s, "routing.job_setup", json!({"material_name": "Oak"}));
    // No data for Oak yet: nothing is written, and each tool is named, the clearing tool's too.
    let why = refuse(&mut s, "routing.export_gcode", json!({"files": "job"}));
    assert!(why.contains("no cutting data for Oak: Bit (toolpath Outline), V (toolpath Carve)"), "{why}");
    assert_eq!(s.routing_paths.computations(), 0, "refused before anything is computed");
    let listed = run(&mut s, "routing.list", json!({}));
    assert_eq!(listed["toolpaths"][0]["cutting_data"], "missing");
    assert_eq!(listed["toolpaths"][0]["cutting_note"], "Bit has no cutting data for Oak");
    run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "feed": 2000.0, "plunge_feed": 500.0, "rpm": 18000.0, "pass_depth": 3.0}));
    let why = refuse(&mut s, "routing.export_gcode", json!({"files": "job"}));
    assert!(why.contains("V (toolpath Carve)") && !why.contains("Bit"), "{why}");
    run(&mut s, "routing.tool.edit", json!({"tool": "V", "feed": 1600.0, "plunge_feed": 400.0, "rpm": 18000.0, "pass_depth": 3.0}));
    assert_eq!(run(&mut s, "routing.list", json!({}))["toolpaths"][1]["cutting_data"], "own");

    let program =
        |s: &mut Session| run(s, "routing.export_gcode", json!({"files": "job", "name": "Panel"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    let before = s.routing_paths.computations();
    let fresh = program(&mut s);
    assert_eq!(s.routing_paths.computations(), before + 2, "nothing kept yet: both toolpaths computed");
    assert!(fresh.contains("F2000"), "the job material's feed is written:\n{fresh}");
    assert!(!fresh.contains("F1000") && !fresh.contains("F800"), "no tool keeps MDF's feed, the clearing tool included:\n{fresh}");
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let counted = s.routing_paths.computations();
    let kept = program(&mut s);
    assert_eq!(s.routing_paths.computations(), counted, "the kept results answered: nothing was computed");
    assert_eq!(kept, fresh, "the kept results write the same program");
}

/// The job's material changes: the toolpath goes stale, and its passes are the new material's, by
/// `paths`, a regeneration and the export alike. So are they when the data itself comes later.
#[test]
fn a_toolpaths_passes_follow_the_jobs_material() {
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"}));
    run(
        &mut s,
        "routing.tool.add",
        json!({"name": "Bit", "diameter": 6.0, "pass_depth": 3.0, "stepover": 0.4, "feed": 1000.0, "plunge_feed": 300.0, "rpm": 18000.0}),
    );
    let part = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "routing.toolpath.pocket", json!({"name": "P", "tool": "Bit", "sources": all_profiles(part), "depth": 6.0, "ramp_angle_deg": 0.0}));
    let levels = |points: Vec<f64>| {
        let mut z: Vec<i64> = points.into_iter().map(|z| (z * 1000.0).round() as i64).filter(|z| *z < 0).collect();
        z.sort_unstable();
        z.dedup();
        z.len()
    };
    let computed = |s: &mut Session| {
        let r = run(s, "routing.toolpath.paths", json!({"toolpath": "P"}));
        let moves = r["ops"].as_array().unwrap().iter().flat_map(|o| o["passes"].as_array().unwrap().clone());
        levels(moves.flat_map(|p| p["moves"].as_array().unwrap().clone()).map(|m| m["to"][2].as_f64().unwrap()).collect())
    };
    let state = |s: &mut Session| run(s, "routing.list", json!({}))["toolpaths"][0]["state"].as_str().unwrap().to_string();
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!((computed(&mut s), state(&mut s).as_str()), (2, "up_to_date"), "6 mm at MDF's 3 mm a pass");

    run(&mut s, "routing.job_setup", json!({"material_name": "Aluminium"}));
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(state(&mut s), "up_to_date");
    // Its data arrives after that regeneration: the toolpath is stale again.
    run(
        &mut s,
        "routing.tool.edit",
        json!({"tool": "Bit", "feed": 1050.0, "plunge_feed": 200.0, "rpm": 12000.0, "pass_depth": 0.5, "stepover": 0.25}),
    );
    assert_eq!(state(&mut s), "stale");
    let program = |s: &mut Session| run(s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    let fresh = program(&mut s);
    assert_eq!(levels(g1_points(&fresh).into_iter().map(|p| p[2]).collect()), 12, "6 mm at aluminium's 0.5 mm a pass");
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!((computed(&mut s), state(&mut s).as_str()), (12, "up_to_date"));
    assert_eq!(program(&mut s), fresh, "the kept result writes the same program");

    // Back in MDF, the toolpath is as it was made.
    run(&mut s, "routing.job_setup", json!({"material_name": "MDF"}));
    assert_eq!(computed(&mut s), 2);
}

/// A tool with data under two names of one material: an edit writes the entry the toolpaths read,
/// the one under the job's own name for it.
#[test]
fn an_edit_writes_the_entry_the_toolpaths_read() {
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"material_name": "Cast acrylic"}));
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "feed": 1000.0, "pass_depth": 1.5, "plunge_feed": 300.0, "rpm": 18000.0}));
    let routing = std::sync::Arc::make_mut(&mut s.doc).routing.as_mut().unwrap();
    let first = routing.tools.tools[0].cutting[0].clone();
    // An older row under another of the material's names, with no id.
    routing.tools.tools[0].cutting.push(solidcraft_feature_routing::Cutting { material: "Plexiglass".into(), material_id: None, ..first });
    routing.setup.material_name = Some("Plexiglass".into());
    routing.setup.material = solidcraft_feature_routing::starter_materials().for_job("Plexiglass");
    let r = run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "feed": 1500.0}));
    let cutting = &r["tools"][0]["cutting"];
    // The row with the material's id is the material's own whatever it is named: the edit writes
    // it, and it is what the toolpaths read.
    assert_eq!((&cutting[0]["feed"], &cutting[1]["feed"]), (&json!(1500.0), &json!(1000.0)));
    let setup = s.doc.routing.as_ref().unwrap().setup.clone();
    let read = s.doc.routing.as_ref().unwrap().tools.tools[0].cutting_for(&setup.cut_material(), setup.machine_key()).0;
    assert_eq!(read.feed, 1500.0, "the entry written is the one the toolpaths read");
}

/// A material with no data of its own cuts with the one it cuts like, and says so in the list, the
/// export's warnings and the file.
#[test]
fn an_export_with_a_like_materials_data_says_so() {
    let mut s = export_session();
    run(&mut s, "routing.job_setup", json!({"material_name": "Hardwood"}));
    for tool in ["Bit", "Drill3"] {
        run(&mut s, "routing.tool.edit", json!({"tool": tool, "feed": 1234.0, "plunge_feed": 300.0, "rpm": 18000.0, "pass_depth": 3.0}));
    }
    let hardwood = solidcraft_feature_routing::starter_materials().for_job("Baltic birch plywood");
    let setup = &mut std::sync::Arc::make_mut(&mut s.doc).routing.as_mut().unwrap().setup;
    (setup.material_name, setup.material) = (Some("Baltic birch plywood".into()), hardwood);
    // Data that names no material stands behind the like material's.
    let listed = run(&mut s, "routing.list", json!({}));
    assert_eq!(listed["toolpaths"][0]["cutting_data"], "cuts_like");
    let r = run(&mut s, "routing.export_gcode", json!({"files": "job"}));
    let gcode = r["files"][0]["gcode"].as_str().unwrap();
    let note = "it cuts with its Hardwood data";
    assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains(note)), "{}", r["warnings"]);
    assert!(gcode.contains(note) && gcode.contains("F1234"), "{gcode}");
}

/// The job's toolpath names in cutting order.
fn order(s: &mut Session) -> Vec<String> {
    let listed = run(s, "routing.list", json!({}));
    listed["toolpaths"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

#[test]
fn toolpaths_are_renamed_moved_and_deleted_one_undo_step_each() {
    let (mut s, sketch) = routed_session();
    for name in ["A", "B", "C"] {
        run(&mut s, "routing.toolpath.profile", json!({"name": name, "tool": "Bit", "sources": all_profiles(sketch), "depth": 3.0}));
    }
    let r = run(&mut s, "routing.toolpath.rename", json!({"toolpath": "b", "name": "  Middle  "}));
    assert_eq!(r["toolpath"]["name"], "Middle");
    assert_eq!(order(&mut s), ["A", "Middle", "C"]);
    let r = run(&mut s, "routing.toolpath.move", json!({"toolpath": "C", "to": 0}));
    let names: Vec<&str> = r["toolpaths"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["C", "A", "Middle"]);
    let r = run(&mut s, "routing.toolpath.delete", json!({"toolpath": "A"}));
    assert_eq!(r["toolpaths"].as_array().unwrap().len(), 2);
    assert_eq!(order(&mut s), ["C", "Middle"]);
    // Each is one undo step.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(order(&mut s), ["C", "A", "Middle"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(order(&mut s), ["A", "Middle", "C"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(order(&mut s), ["A", "B", "C"]);
}

/// Several toolpaths move together before another, or to the end, in the cutting order they had,
/// whatever order they are named in: one undo step each. A reorder that leaves the order as it
/// is changes nothing.
#[test]
fn several_toolpaths_move_together_in_one_undo_step() {
    let (mut s, sketch) = routed_session();
    for name in ["A", "B", "C", "D"] {
        run(&mut s, "routing.toolpath.profile", json!({"name": name, "tool": "Bit", "sources": all_profiles(sketch), "depth": 3.0}));
    }
    let undo = s.undo.len();
    let r = run(&mut s, "routing.toolpath.reorder", json!({"toolpaths": ["D", "B"], "before": "A"}));
    let names: Vec<&str> = r["toolpaths"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["B", "D", "A", "C"], "B and D before A, in the order they had");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    run(&mut s, "routing.toolpath.reorder", json!({"toolpaths": ["B", "A"]}));
    assert_eq!(order(&mut s), ["D", "C", "B", "A"], "to the end");
    run(&mut s, "routing.toolpath.reorder", json!({"toolpaths": ["C", "B"], "before": "A"}));
    assert_eq!(order(&mut s), ["D", "C", "B", "A"], "already there");
    assert_eq!(s.undo.len(), undo + 2, "no undo step for no change");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(order(&mut s), ["B", "D", "A", "C"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(order(&mut s), ["A", "B", "C", "D"]);
}

#[test]
fn hostile_toolpath_list_params_never_panic() {
    let mut s = crate::session();
    // No routing job: nothing to act on.
    refuse(&mut s, "routing.toolpath.delete", json!({"toolpath": "A"}));
    let (mut s, sketch) = routed_session();
    for name in ["A", "B"] {
        run(&mut s, "routing.toolpath.profile", json!({"name": name, "tool": "Bit", "sources": all_profiles(sketch), "depth": 3.0}));
    }
    for (cmd, p) in [
        ("routing.toolpath.rename", json!({"toolpath": "A"})),
        ("routing.toolpath.rename", json!({"toolpath": "A", "name": "b"})),
        ("routing.toolpath.rename", json!({"toolpath": "A", "name": ""})),
        ("routing.toolpath.rename", json!({"toolpath": "A", "name": "x".repeat(101)})),
        ("routing.toolpath.rename", json!({"toolpath": "Missing", "name": "C"})),
        ("routing.toolpath.rename", json!({"name": "C"})),
        ("routing.toolpath.rename", json!({"toolpath": "A", "name": 5})),
        ("routing.toolpath.move", json!({"toolpath": "A"})),
        ("routing.toolpath.move", json!({"toolpath": "A", "to": 2})),
        ("routing.toolpath.move", json!({"toolpath": "A", "to": -1})),
        ("routing.toolpath.move", json!({"toolpath": "A", "to": 0.5})),
        ("routing.toolpath.move", json!({"toolpath": "A", "to": "first"})),
        ("routing.toolpath.reorder", json!({})),
        ("routing.toolpath.reorder", json!({"toolpaths": []})),
        ("routing.toolpath.reorder", json!({"toolpaths": "A"})),
        ("routing.toolpath.reorder", json!({"toolpaths": ["A", "a"]})),
        ("routing.toolpath.reorder", json!({"toolpaths": ["Missing"]})),
        ("routing.toolpath.reorder", json!({"toolpaths": ["A"], "before": "A"})),
        ("routing.toolpath.reorder", json!({"toolpaths": ["A"], "before": "Missing"})),
        ("routing.toolpath.reorder", json!({"toolpaths": ["A"], "before": [1]})),
        ("routing.toolpath.reorder", json!({"toolpaths": ["A"], "bogus": 1})),
        ("routing.toolpath.merge", json!({})),
        ("routing.toolpath.merge", json!({"toolpaths": "A"})),
        ("routing.toolpath.merge", json!({"toolpaths": ["A"]})),
        ("routing.toolpath.merge", json!({"toolpaths": ["A", "a"]})),
        ("routing.toolpath.merge", json!({"toolpaths": ["A", "Missing"]})),
        ("routing.toolpath.merge", json!({"toolpaths": ["A", "B"], "name": "b"})),
        ("routing.toolpath.merge", json!({"toolpaths": ["A", "B"], "order": "best"})),
        ("routing.toolpath.merge", json!({"toolpaths": ["A", "B"], "id": 5})),
        ("routing.toolpath.unmerge", json!({})),
        ("routing.toolpath.unmerge", json!({"merge": "A"})),
        ("routing.toolpath.unmerge", json!({"merge": [1]})),
        ("routing.toolpath.delete", json!({})),
        ("routing.toolpath.delete", json!({"toolpath": [1]})),
        ("routing.toolpath.delete", json!({"toolpath": 99999})),
        ("routing.toolpath.delete", json!({"toolpath": "A", "bogus": 1})),
    ] {
        refuse(&mut s, cmd, p);
    }
}

/// The names of the files an export writes and the first one's program.
fn exported(s: &mut Session, p: Value) -> (Vec<String>, String) {
    let r = run(s, "routing.export_gcode", p);
    let files = r["files"].as_array().unwrap();
    (files.iter().map(|f| f["name"].as_str().unwrap().to_string()).collect(), files[0]["gcode"].as_str().unwrap().to_string())
}

/// Toolpaths merged are cut in one go, in one file, at the first one's place, and stay toolpaths of
/// their own: changed, turned off, deleted and undone like any other.
#[test]
fn merged_toolpaths_are_cut_in_one_go() {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.job_setup", json!({"width": 200.0, "height": 200.0, "thickness": 18.0}));
    for (name, depth) in [("A", 3.0), ("B", 4.0), ("C", 5.0)] {
        run(&mut s, "routing.toolpath.profile", json!({"name": name, "tool": "Bit", "sources": all_profiles(sketch), "depth": depth}));
    }
    assert_eq!(exported(&mut s, json!({})).0, ["Untitled - 1 A.nc", "Untitled - 2 B.nc", "Untitled - 3 C.nc"]);
    let r = run(&mut s, "routing.toolpath.merge", json!({"toolpaths": ["C", "A"], "name": "Both"}));
    assert_eq!((&r["merge"]["name"], &r["merge"]["order"], &r["merge"]["why"]), (&json!("Both"), &json!("listed"), &Value::Null));
    assert_eq!(order(&mut s), ["A", "C", "B"], "together, where the first is");
    let (files, program) = exported(&mut s, json!({}));
    assert_eq!(files, ["Untitled - 1 Both.nc", "Untitled - 2 B.nc"]);
    // One tool load and one spindle start for the two, each under its own name.
    assert_eq!((program.matches("==== tool").count(), program.matches("M3 S").count()), (1, 1), "{program}");
    assert!(program.find("-- A --").unwrap() < program.find("-- C --").unwrap());

    // Another in, by the merge's name; the order changed; the rest as it was.
    let id = r["merge"]["id"].as_u64().unwrap();
    refuse(&mut s, "routing.toolpath.merge", json!({"toolpaths": ["B", "C"]}));
    let r = run(&mut s, "routing.toolpath.merge", json!({"id": "both", "toolpaths": ["A", "B", "C"], "order": "shortest"}));
    assert_eq!((r["merge"]["id"].as_u64(), &r["merge"]["name"]), (Some(id), &json!("Both")));
    assert_eq!(exported(&mut s, json!({})).0, ["Untitled - Both.nc"]);
    // No toolpath takes its name.
    refuse(&mut s, "routing.toolpath.rename", json!({"toolpath": "A", "name": "both"}));

    // One left on is a toolpath like any other.
    for name in ["A", "B"] {
        run(&mut s, "routing.toolpath.enable", json!({"toolpath": name, "enabled": false}));
    }
    assert_eq!(exported(&mut s, json!({})).0, ["Untitled - C.nc"]);
    for name in ["A", "B"] {
        run(&mut s, "routing.toolpath.enable", json!({"toolpath": name, "enabled": true}));
    }

    // Another tool since: said in the list, and the export refuses until it is put right.
    run(&mut s, "routing.tool.add", json!({"name": "Other", "kind": "end_mill", "diameter": 3.0}));
    let b = run(&mut s, "routing.list", json!({}))["toolpaths"].as_array().unwrap().iter().find(|t| t["name"] == "B").unwrap()["id"].clone();
    run(&mut s, "routing.toolpath.profile", json!({"id": b, "tool": "Other"}));
    let why = run(&mut s, "routing.list", json!({}))["merges"][0]["why"].as_str().unwrap().to_string();
    assert!(why.contains("cuts with"), "{why}");
    assert!(refuse(&mut s, "routing.export_gcode", json!({})).contains("Both can't be cut in one go"));
    run(&mut s, "edit.undo", json!({}));

    // Two deleted: the merge goes with the second, and undo brings it back.
    run(&mut s, "routing.toolpath.delete", json!({"toolpath": "A"}));
    assert_eq!(run(&mut s, "routing.list", json!({}))["merges"][0]["toolpaths"].as_array().unwrap().len(), 2);
    run(&mut s, "routing.toolpath.delete", json!({"toolpath": "B"}));
    assert_eq!(run(&mut s, "routing.list", json!({}))["merges"], Value::Null);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "routing.toolpath.unmerge", json!({"merge": id}));
    assert_eq!(run(&mut s, "routing.list", json!({}))["merges"], Value::Null);
    // As the list has them since the first merge put C after A.
    assert_eq!(exported(&mut s, json!({})).0, ["Untitled - 1 C.nc", "Untitled - 2 B.nc"]);
}

/// A row of twelve 5 mm holes and one of three, 32 mm apart, and one of 8 mm that would lengthen
/// the first, drilled by a machine's head of five: three plunges, the last going back into three
/// holes, and the rest left out and counted. A new toolpath takes the machine's head; the export
/// moves the router's spindle, and refuses a machine whose head has changed until the toolpath is
/// set to it. On side 2 the head stands as it did.
#[test]
fn a_drill_bank_drills_rows_with_the_machines_head() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let head = json!({"spindles": 5, "spacing": 32.0, "direction": "x_plus", "offset_x": -100.0, "offset_y": 0.0});
    let edit = |p: Value| machines::edit_in(&mut crate::session(), &p, dir.path());
    let router = starter_machine::GENERIC_GRBL_ROUTER;
    let r = edit(json!({"machine": router, "drill_bank": {"offset_x": -100.0}})).unwrap();
    assert_eq!(r["machines"][0]["drill_bank"], head, "the 32 mm system's, with the field given");
    for bad in [json!({"spindles": 1}), json!({"spindles": 33}), json!({"spacing": 0.0}), json!({"offset_x": 1e9}), json!({"pitch": 32})] {
        assert!(edit(json!({"machine": router, "drill_bank": bad})).is_err(), "{bad}");
    }
    assert!(edit(json!({"machine": starter_machine::XTOOL_D1_PRO, "drill_bank": {}})).unwrap_err().to_string().contains("spindle"));

    setup_in(&mut s, json!({"machine": router}), dir.path());
    run(
        &mut s,
        "routing.job_setup",
        json!({"width": 500.0, "height": 200.0, "thickness": 18.0, "job_type": "double_sided", "flip": "side_over_side"}),
    );
    run(&mut s, "routing.tool.add", json!({"name": "Pins", "kind": "drill", "diameter": 5.0}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}))["sketch"].as_u64().unwrap();
    let mut hole = |x: f64, y: f64, r: f64| run(&mut s, "sketch.circle.center", json!({"center": [x, y], "radius": r}));
    for k in 0..12 {
        hole(20.0 + 32.0 * f64::from(k), 40.0, 2.5);
    }
    for k in 0..3 {
        hole(20.0 + 32.0 * f64::from(k), 120.0, 2.5);
    }
    hole(404.0, 40.0, 4.0);
    run(&mut s, "sketch.finish", json!({}));

    let cmd = "routing.toolpath.drill_bank";
    let made = run(&mut s, cmd, json!({"tool": "Pins", "sources": all_profiles(sketch), "depth": 10.0, "peck": 0.0}));
    let kind = &made["toolpath"]["kind"];
    assert_eq!((&kind["spindles"], &kind["spacing"], &kind["direction"]), (&json!(5), &json!(32.0), &json!("x_plus")));
    let id = made["toolpath"]["id"].clone();
    let paths = |s: &mut Session| run(s, "routing.toolpath.paths", json!({"toolpath": id.to_string()}));
    let shown = paths(&mut s);
    let xs = |shown: &Value| -> Vec<i64> {
        let passes = shown["ops"][0]["passes"].as_array().unwrap();
        let mut xs: Vec<i64> = passes.iter().map(|p| p["moves"][0]["to"][0].as_f64().unwrap().round() as i64).collect();
        xs.sort_unstable();
        xs
    };
    assert_eq!(xs(&shown), [20, 180, 244], "{shown}");
    let said = shown.to_string();
    assert!(
        said.contains("3 of the 16 picked holes are not in a row") && said.contains("1 of the 16 picked holes are not the drills' 5 mm"),
        "{said}"
    );

    // The spindle is 100 mm to the right of the first drill; X0 is the material's corner.
    let program = run(&mut s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    for x in [120, 280, 344] {
        assert!(program.contains(&format!("G0 X{x}.0000 Y40.0000")), "{x}: {program}");
    }

    // On side 2 the 500 mm sheet is turned over: the first row runs from 128 to 480 there, and the
    // head still stands towards X+.
    run(&mut s, cmd, json!({"id": id, "material_side": 2}));
    let program = run(&mut s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    for x in [228, 388, 452] {
        assert!(program.contains(&format!("G0 X{x}.0000 Y40.0000")), "{x}: {program}");
    }
    run(&mut s, cmd, json!({"id": id, "material_side": 1}));

    // The machine's head changes: the job says so, and takes it with an update. The toolpath stays
    // as it was made, and the export refuses until it is set to the new head.
    edit(json!({"machine": router, "drill_bank": {"spindles": 6}})).unwrap();
    assert_eq!(setup_in(&mut s, json!({}), dir.path())["machine_link"]["changed"], true);
    let r = setup_in(&mut s, json!({"update": true}), dir.path());
    assert_eq!(r["machine_link"]["changed"], false);
    assert!(refuse(&mut s, "routing.export_gcode", json!({})).contains("it is for a head of 5 spindles 32 mm apart toward X+"));
    run(&mut s, cmd, json!({"id": id, "spindles": 6}));
    run(&mut s, "routing.export_gcode", json!({}));
    assert_eq!(xs(&paths(&mut s)), [20, 212]);

    // Nothing the head can't drill, and no drill wider than the spacing.
    for (bad, why) in [
        (json!({"spindles": 1}), "spindles"),
        (json!({"spindles": 33}), "spindles"),
        (json!({"spacing": 4.0}), "spacing"),
        (json!({"depth": -1.0}), "depth"),
        (json!({"direction": "up"}), "direction"),
    ] {
        let mut p = json!({"id": id});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        let said = refuse(&mut s, cmd, p);
        assert!(said.contains(why), "{said}");
    }
}

/// A square blank turned round: no sources, the job's material its default, and the file only for a
/// machine that can turn it.
#[test]
fn rounding_turns_the_jobs_blank_on_the_machines_axis() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let edit = |p: Value| machines::edit_in(&mut crate::session(), &p, dir.path());
    let router = starter_machine::GENERIC_GRBL_ROUTER;
    let cmd = "routing.toolpath.rounding";
    setup_in(&mut s, json!({"machine": router, "safe_z": 15.0}), dir.path());
    run(
        &mut s,
        "routing.tool.add",
        json!({"name": "Mill", "kind": "end_mill", "diameter": 10.0, "pass_depth": 5.0, "stepover": 0.4, "feed": 1000.0}),
    );
    run(&mut s, "routing.job_setup", json!({"width": 120.0, "height": 50.0, "thickness": 50.0}));
    let made = run(&mut s, cmd, json!({"tool": "Mill"}));
    let (id, kind) = (made["toolpath"]["id"].clone(), &made["toolpath"]["kind"]);
    assert_eq!((&kind["diameter"], &kind["start_x"], &kind["length"]), (&json!(50.0), &json!(10.0), &json!(100.0)), "{made}");
    run(&mut s, cmd, json!({"id": id, "diameter": 40.0}));
    // Four levels, each 26 turns the tool stands over the axis for.
    let shown = run(&mut s, "routing.toolpath.paths", json!({"toolpath": id.to_string()}));
    let passes = shown["ops"][0]["passes"].as_array().unwrap();
    assert_eq!(passes.iter().map(|p| p["moves"].as_array().unwrap().len()).collect::<Vec<_>>(), [27; 4]);
    run(&mut s, "routing.toolpath.regenerate", json!({"toolpath": id, "wait": true}));
    let id_n = id.as_u64().unwrap();
    assert_eq!(state_of(&mut s, id_n), "up_to_date");

    // The machine has no axis until it is given one, which the job takes with an update.
    assert!(refuse(&mut s, "routing.export_gcode", json!({})).contains("has none"));
    let r = edit(json!({"machine": router, "rotary": {"max_speed": 3600.0}})).unwrap();
    assert_eq!(r["machines"][0]["rotary"], json!({"word": "a", "max_speed": 3600.0}));
    for bad in [json!({"max_speed": -1.0}), json!({"word": "c"}), json!({"speed": 1})] {
        assert!(edit(json!({"machine": router, "rotary": bad})).is_err(), "{bad}");
    }
    assert_eq!(setup_in(&mut s, json!({}), dir.path())["machine_link"]["changed"], true);
    setup_in(&mut s, json!({"update": true}), dir.path());
    setup_in(&mut s, json!({"safe_z": 15.0}), dir.path());
    let program = run(&mut s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    assert_eq!(program.matches("A9360.000").count(), 4, "{program}");
    assert_eq!(program.matches("G92 A0").count(), 4);
    let r = edit(json!({"machine": router, "rotary": null})).unwrap();
    assert_eq!(r["machines"][0]["rotary"], Value::Null);

    // Another blank makes it out of date; a blank that isn't square is refused when it is computed.
    run(&mut s, "routing.job_setup", json!({"width": 130.0}));
    assert_eq!(state_of(&mut s, id_n), "stale");
    run(&mut s, "routing.job_setup", json!({"thickness": 40.0}));
    assert!(refuse(&mut s, "routing.toolpath.paths", json!({"toolpath": id.to_string()})).contains("square blank"));

    let picked = json!({"tool": "Mill", "sources": [{"type": "body", "name": "Block"}]});
    assert!(refuse(&mut s, cmd, picked).contains("sources"));
    assert!(refuse(&mut s, cmd, json!({"id": id, "copies": {"columns": 2}})).contains("copies"));
}

/// The flip that mirrors Y turns a head's rows round, never the head: ten holes along Y from 20 to
/// 308 on a 400 mm sheet run from 92 to 380 turned over, and the head still stands towards Y+ from
/// its first drill.
#[test]
fn a_drill_head_along_y_keeps_its_direction_on_a_sheet_turned_end_over_end() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let router = starter_machine::GENERIC_GRBL_ROUTER;
    let head = json!({"direction": "y_plus", "offset_y": -50.0});
    machines::edit_in(&mut crate::session(), &json!({"machine": router, "drill_bank": head}), dir.path()).unwrap();
    setup_in(&mut s, json!({"machine": router}), dir.path());
    let job = json!({"width": 200.0, "height": 400.0, "thickness": 18.0, "job_type": "double_sided", "flip": "end_over_end"});
    run(&mut s, "routing.job_setup", job);
    run(&mut s, "routing.tool.add", json!({"name": "Pins", "kind": "drill", "diameter": 5.0}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Holes"}))["sketch"].as_u64().unwrap();
    for k in 0..10 {
        run(&mut s, "sketch.circle.center", json!({"center": [40.0, 20.0 + 32.0 * f64::from(k)], "radius": 2.5}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let made =
        run(&mut s, "routing.toolpath.drill_bank", json!({"tool": "Pins", "sources": all_profiles(sketch), "depth": 10.0, "material_side": 2}));
    assert_eq!(made["toolpath"]["kind"]["direction"], "y_plus");
    let program = run(&mut s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    // The first drills at 92 and 252, and the spindle 50 mm further.
    let mut at: Vec<&str> = program.lines().filter(|l| l.starts_with("G0 X40.0000") && !l.contains('Z')).collect();
    at.sort_unstable();
    assert_eq!(at, ["G0 X40.0000 Y142.0000", "G0 X40.0000 Y302.0000"], "{program}");
}

/// The state `routing.list` reports for toolpath `id`.
fn state_of(s: &mut Session, id: u64) -> String {
    let listed = run(s, "routing.list", json!({}));
    let tp = listed["toolpaths"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap_or_else(|| panic!("toolpath {id}: {listed}"));
    tp["state"].as_str().unwrap().to_string()
}

/// The ids a regenerate reply lists under `key`.
fn ids(reply: &Value, key: &str) -> Vec<u64> {
    reply[key].as_array().unwrap_or_else(|| panic!("{key}: {reply}")).iter().map(|t| t["id"].as_u64().unwrap()).collect()
}

/// Waits for the session's background regeneration to finish (bounded: a few seconds at most for
/// these toolpaths; the bound only stops a hung test).
fn settle(s: &Session) {
    let start = std::time::Instant::now();
    while s.routing_paths.running().is_some_and(|job| !job.finished()) {
        assert!(start.elapsed() < std::time::Duration::from_secs(60), "the regeneration did not finish");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// `missing` computes only what is up to date with no moves here, as in a design just opened: a
/// stale toolpath is left alone, and the design does not change.
#[test]
fn regenerate_missing_computes_only_the_up_to_date() {
    let (mut s, sketch) = routed_session();
    let mut ids_made = Vec::new();
    for depth in [6.0, 4.0] {
        let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": depth}));
        ids_made.push(made["toolpath"]["id"].as_u64().unwrap());
    }
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    run(&mut s, "routing.toolpath.profile", json!({"id": ids_made[1], "depth": 5.0}));
    // The design as a file would bring it: its fingerprints, and none of the moves.
    let mut opened = Session::new((*s.doc).clone());
    let before = std::sync::Arc::clone(&opened.doc);
    let r = run(&mut opened, "routing.toolpath.regenerate", json!({"missing": true, "wait": true}));
    assert_eq!((ids(&r, "queued"), ids(&r, "adopted")), (vec![ids_made[0]], vec![ids_made[0]]), "{r}");
    assert!(std::sync::Arc::ptr_eq(&before, &opened.doc), "nothing is written");
    assert_eq!(state_of(&mut opened, ids_made[1]), "stale");
    let r = run(&mut opened, "routing.toolpath.regenerate", json!({"missing": true, "wait": true}));
    assert!(ids(&r, "queued").is_empty(), "there is nothing more to compute: {r}");
}

#[test]
fn regenerate_adopts_and_undo_finds_the_earlier_result_without_computing() {
    let (mut s, sketch) = routed_session();
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    assert_eq!(state_of(&mut s, id), "never_computed");
    let r = run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!((ids(&r, "queued"), ids(&r, "adopted")), (vec![id], vec![id]), "{r}");
    assert_eq!(state_of(&mut s, id), "up_to_date");
    // Up to date and kept: `paths` answers from the kept result, and a second regenerate has
    // nothing to do.
    let counted = s.routing_paths.computations();
    run(&mut s, "routing.toolpath.paths", json!({"toolpath": id}));
    let r = run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!((ids(&r, "queued"), ids(&r, "up_to_date")), (vec![], vec![id]), "{r}");
    assert_eq!(s.routing_paths.computations(), counted, "nothing computed again");
    // An edit makes it stale; regenerating computes the new cut.
    run(&mut s, "routing.toolpath.profile", json!({"id": id, "depth": 9.0}));
    assert_eq!(state_of(&mut s, id), "stale");
    let r = run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(ids(&r, "adopted"), vec![id], "{r}");
    assert_eq!(s.routing_paths.computations(), counted + 1);
    let deep = run(&mut s, "routing.toolpath.paths", json!({"toolpath": id}));
    assert_eq!(deep["deepest"], 9.0);
    // Undo takes back the edit, not the regeneration: at 6 mm with the first fingerprint, the
    // toolpath is up to date again and its 6 mm cut comes back from the kept results, not computed.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(state_of(&mut s, id), "up_to_date");
    let back = run(&mut s, "routing.toolpath.paths", json!({"toolpath": id}));
    assert_eq!(back["deepest"], 6.0);
    assert_eq!(s.routing_paths.computations(), counted + 1, "the earlier result was kept");
    // Redo brings back the edit with what it was regenerated to.
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(state_of(&mut s, id), "up_to_date");
    assert_eq!(run(&mut s, "routing.toolpath.paths", json!({"toolpath": id}))["deepest"], 9.0);
}

/// A regeneration that finishes after an undo leaves what can be redone, and is no undo step of its
/// own.
#[test]
fn a_finished_regeneration_keeps_redo() {
    let (mut s, sketch) = routed_session();
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    run(&mut s, "routing.toolpath.profile", json!({"id": id, "depth": 9.0}));
    run(&mut s, "edit.undo", json!({}));
    let steps = (s.undo.len(), s.redo.len());
    assert_eq!(steps.1, 1);
    run(&mut s, "routing.toolpath.regenerate", json!({}));
    settle(&s);
    let r = run(&mut s, "routing.toolpath.adopt", json!({}));
    assert_eq!(ids(&r, "adopted"), vec![id], "{r}");
    assert_eq!(state_of(&mut s, id), "up_to_date");
    assert_eq!((s.undo.len(), s.redo.len()), steps);
    run(&mut s, "edit.redo", json!({}));
    let routing = s.doc.routing.as_ref().unwrap();
    assert!(matches!(&routing.job.toolpaths[0].kind, solidcraft_feature_routing::Kind::Profile(p) if p.depth == 9.0));
}

#[test]
fn a_result_from_inputs_that_changed_meanwhile_is_discarded() {
    let (mut s, sketch) = routed_session();
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    // In the background, from a snapshot; the design changes before the result is adopted.
    let r = run(&mut s, "routing.toolpath.regenerate", json!({}));
    assert_eq!(ids(&r, "queued"), vec![id], "{r}");
    run(&mut s, "routing.toolpath.profile", json!({"id": id, "depth": 9.0}));
    settle(&s);
    assert_eq!(state_of(&mut s, id), "never_computed", "nothing is adopted until a call adopts it");
    // The next call drops the 6 mm result and computes the 9 mm one.
    let r = run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!((ids(&r, "discarded"), ids(&r, "adopted")), (vec![id], vec![id]), "{r}");
    assert_eq!(state_of(&mut s, id), "up_to_date");
    assert_eq!(run(&mut s, "routing.toolpath.paths", json!({"toolpath": id}))["deepest"], 9.0);
}

#[test]
fn a_cancelled_regeneration_adopts_nothing() {
    let (mut s, sketch) = routed_session();
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    run(&mut s, "routing.toolpath.regenerate", json!({}));
    // Cancelled while it runs, or after it finished but before a call adopted it: either way its
    // result is never adopted, and the call that takes it up says it was cancelled.
    let first = run(&mut s, "routing.toolpath.regenerate", json!({"cancel": true}));
    settle(&s);
    let second = run(&mut s, "routing.toolpath.regenerate", json!({"cancel": true}));
    assert!(first["cancelled"] == true || second["cancelled"] == true, "{first} {second}");
    assert!(ids(&first, "adopted").is_empty() && ids(&second, "adopted").is_empty());
    assert_eq!(state_of(&mut s, id), "never_computed");
    // Asked again, it computes.
    let r = run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(ids(&r, "adopted"), vec![id], "{r}");
}

/// The adoption call lands a finished background regeneration on its own — one click's work without
/// a second Regenerate; this is the call the window's per-frame tick drives.
#[test]
fn adopt_lands_a_finished_regeneration_without_a_second_regenerate() {
    let (mut s, sketch) = routed_session();
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    let r = run(&mut s, "routing.toolpath.regenerate", json!({}));
    assert_eq!(ids(&r, "queued"), vec![id], "{r}");
    assert!(r["running"] == true, "{r}");
    settle(&s);
    // Nothing is adopted until a call adopts it…
    assert_eq!(state_of(&mut s, id), "never_computed");
    // …and the adoption call lands it: kept, its fingerprint written, up to date.
    let a = run(&mut s, "routing.toolpath.adopt", json!({}));
    assert_eq!(ids(&a, "adopted"), vec![id], "{a}");
    assert_eq!(state_of(&mut s, id), "up_to_date");
    assert_eq!(run(&mut s, "routing.toolpath.paths", json!({"toolpath": id}))["deepest"], 6.0);
    // With the fingerprint gone, the kept result answers the next Regenerate without computing.
    Arc::make_mut(&mut s.doc).routing.as_mut().unwrap().job.toolpaths[0].inputs = None;
    assert_eq!(state_of(&mut s, id), "never_computed");
    let counted = s.routing_paths.computations();
    let r = run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(ids(&r, "adopted"), vec![id], "{r}");
    assert_eq!(s.routing_paths.computations(), counted, "the kept result answered");
}

/// The adoption call reports a cancelled run and adopts nothing of it. The cancel flag is set
/// unconditionally, so it makes no difference whether it lands while the run is under way or
/// after it has finished — either way the adoption says it was cancelled.
#[test]
fn the_adopt_call_reports_a_cancelled_regeneration_and_adopts_nothing() {
    let (mut s, sketch) = routed_session();
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    run(&mut s, "routing.toolpath.regenerate", json!({}));
    if let Some(job) = s.routing_paths.running() {
        job.cancel();
    }
    settle(&s);
    let a = run(&mut s, "routing.toolpath.adopt", json!({}));
    assert!(a["cancelled"] == true, "{a}");
    assert!(ids(&a, "adopted").is_empty(), "{a}");
    assert_eq!(state_of(&mut s, id), "never_computed");
    // Asked again, it computes.
    let r = run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(ids(&r, "adopted"), vec![id], "{r}");
}

#[test]
fn regenerate_skips_a_toolpath_whose_source_needs_attention() {
    let (mut s, sketch) = routed_session();
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    {
        let doc = Arc::make_mut(&mut s.doc);
        doc.routing.as_mut().unwrap().job.toolpaths.push(ToolpathDef {
            copies: None,
            enabled: true,
            side: Default::default(),
            id: ToolpathId(78),
            name: "Ghost".into(),
            sources: vec![SourceRef::Profiles { sketch: 999999, loops: vec![], sides: vec![] }],
            inputs: None,
            kind: Kind::Profile(ProfileParams::default()),
        });
    }
    let r = run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!((ids(&r, "adopted"), ids(&r, "skipped")), (vec![id], vec![78]), "{r}");
    assert!(r["skipped"][0]["why"].as_str().is_some_and(|w| !w.is_empty()), "{r}");
    // One toolpath by name.
    run(&mut s, "routing.toolpath.profile", json!({"id": id, "depth": 3.0}));
    let r = run(&mut s, "routing.toolpath.regenerate", json!({"toolpath": "ghost", "wait": true}));
    assert_eq!((ids(&r, "adopted"), ids(&r, "skipped")), (vec![], vec![78]), "{r}");
    assert_eq!(state_of(&mut s, id), "stale", "only the toolpath asked for");
}

/// A toolpath whose source is gone is repaired by picking its sources again through its kind
/// command: the reason goes, the rest of its settings stay, and it is computed as any other.
#[test]
fn picking_sources_again_repairs_a_toolpath_that_needs_attention() {
    let (mut s, sketch) = routed_session();
    {
        let doc = Arc::make_mut(&mut s.doc);
        doc.routing.get_or_insert_with(Default::default).job.toolpaths.push(ToolpathDef {
            copies: None,
            enabled: true,
            side: Default::default(),
            id: ToolpathId(78),
            name: "Ghost".into(),
            sources: vec![SourceRef::Profiles { sketch: 999999, loops: vec![], sides: vec![] }],
            inputs: None,
            kind: Kind::Profile(ProfileParams { depth: 4.5, ..ProfileParams::default() }),
        });
    }
    let entry = |s: &mut Session| run(s, "routing.list", json!({}))["toolpaths"][0].clone();
    assert_eq!(entry(&mut s)["state"], "needs_attention", "{}", entry(&mut s));
    let fixed = run(&mut s, "routing.toolpath.profile", json!({"id": 78, "sources": all_profiles(sketch)}));
    assert_eq!(fixed["toolpath"]["name"], "Ghost", "{fixed}");
    let now = entry(&mut s);
    assert!(now["state"] != "needs_attention" && now["why"].is_null(), "{now}");
    let r = run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(ids(&r, "adopted"), vec![78], "{r}");
    // The depth it had is the depth it cuts: the 100 x 50 field profiled to -4.5.
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": "78"}));
    let (.., z0, _) = extents(&paths["ops"][0]);
    assert!((z0 + 4.5).abs() < 1e-9, "{z0}");
}

#[test]
fn hostile_regenerate_params_never_panic() {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0}));
    for p in [
        json!({"toolpath": "Missing"}),
        json!({"toolpath": 99999}),
        json!({"toolpath": 1.5}),
        json!({"toolpath": [1]}),
        json!({"toolpath": ""}),
        json!({"wait": "yes"}),
        json!({"cancel": 1}),
        json!({"cancel": true, "wait": true}),
        json!({"bogus": 1}),
    ] {
        refuse(&mut s, "routing.toolpath.regenerate", p);
    }
}

/// Every operation `cmd` with `p` computes, through `routing.toolpath.paths`.
fn computed_ops(s: &mut Session, cmd: &str, p: Value) -> Vec<Value> {
    let made = run(s, cmd, p);
    let id = made["toolpath"]["id"].clone();
    let paths = run(s, "routing.toolpath.paths", json!({"toolpath": id}));
    paths["ops"].as_array().unwrap_or_else(|| panic!("paths has ops: {paths}")).clone()
}

/// With `sharpen_corners` the V-carve reaches each of the rectangle's four corners at the top;
/// without it, none.
#[test]
fn vcarving_sharpens_the_outside_corners_when_asked() {
    let (mut s, _, rect, _) = shapes_session();
    let corners = [[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]];
    for sharpen in [false, true] {
        let ops = computed_ops(
            &mut s,
            "routing.toolpath.vcarve",
            json!({"tool": "V90", "sources": all_profiles(rect), "max_depth": 10.0, "sharpen_corners": sharpen}),
        );
        let pts = cut_points(&ops[0]);
        for c in corners {
            let reached = pts.iter().any(|p| (p[0] - c[0]).abs() < 1e-6 && (p[1] - c[1]).abs() < 1e-6 && p[2].abs() < 1e-6);
            assert_eq!(reached, sharpen, "corner {c:?} with sharpen_corners {sharpen}");
        }
    }
}

#[test]
fn vcarving_follows_the_centre_line_as_deep_as_the_shape_is_wide() {
    let (mut s, _, rect, _) = shapes_session();
    run(&mut s, "routing.tool.add", json!({"name": "Flat6", "kind": "end_mill", "diameter": 6.0, "pass_depth": 10.0}));
    // A 90° V-bit cuts as deep as it is half wide: in the 20 × 10 rectangle the deepest point is
    // the centre line y = 5, 5 mm from both long sides, so 5 mm deep.
    let ops = computed_ops(&mut s, "routing.toolpath.vcarve", json!({"tool": "V90", "sources": all_profiles(rect), "max_depth": 10.0}));
    assert_eq!(ops.len(), 1, "no clearing tool: the V-bit alone");
    let (x0, x1, y0, y1, z0, z1) = extents(&ops[0]);
    assert!((z0 + 5.0).abs() < 0.05, "the deepest cut: {z0}");
    assert!(z1 <= 1e-9, "never above the surface: {z1}");
    assert!(x0 >= -1e-6 && x1 <= 20.0 + 1e-6 && y0 >= -1e-6 && y1 <= 10.0 + 1e-6, "inside the shape: {x0}..{x1}, {y0}..{y1}");
    for p in cut_points(&ops[0]).iter().filter(|p| p[2] < -4.9) {
        assert!((p[1] - 5.0).abs() < 0.1, "the deepest cuts lie on the centre line: {p:?}");
    }
    // Capped at 1 mm, the V-bit's floor is flat; the end mill clears it first. The floor is the
    // rectangle inset by 1 mm, [1, 19] × [1, 9]; the Ø6 mill's centre keeps 3 mm inside that,
    // [4, 16] × [4, 6], and the clearing goes no deeper than the cap.
    let ops = computed_ops(
        &mut s,
        "routing.toolpath.vcarve",
        json!({"tool": "V90", "sources": all_profiles(rect), "max_depth": 1.0, "clear_tool": "Flat6", "name": "Sign"}),
    );
    assert_eq!(ops.len(), 2, "the clearing, then the V-bit");
    assert_eq!(ops[0]["name"], "Sign (clearing)");
    assert_eq!(ops[0]["tool"], "Flat6");
    assert_eq!(ops[1]["name"], "Sign");
    let (x0, x1, y0, y1, z0, _) = extents(&ops[0]);
    assert!((z0 + 1.0).abs() < 1e-9, "the clearing's floor: {z0}");
    assert!(x0 >= 4.0 - 0.01 && x1 <= 16.0 + 0.01 && y0 >= 4.0 - 0.01 && y1 <= 6.0 + 0.01, "the mill's centre: {x0}..{x1}, {y0}..{y1}");
    let (_, _, _, _, z0, _) = extents(&ops[1]);
    assert!((-1.0 - 1e-9..-1.0 + 1e-6).contains(&z0), "the V-bit stops at the cap: {z0}");
}

/// A plug cut on its own sheet clears its background out to the material's edges; beside its
/// pocket, or on a material that fits the part, it is refused.
#[test]
fn an_inlay_plug_clears_out_to_the_sheet_edge_when_asked() {
    let (mut s, _, rect, _) = shapes_session();
    run(&mut s, "routing.tool.add", json!({"name": "Flat3", "kind": "end_mill", "diameter": 3.0, "pass_depth": 10.0}));
    let plug = |extra: Value| {
        let mut p = json!({"tool": "V90", "sources": all_profiles(rect), "pocket_depth": 2.0, "start_depth": 1.0, "male_depth": 2.0,
            "margin": 5.0, "clear_tool": "Flat3", "part": "male", "plug_to_edge": true});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    // The material fits the part: no edge to run to.
    run(&mut s, "routing.job_setup", json!({"fit_to_part": true}));
    let made = run(&mut s, "routing.toolpath.inlay", plug(json!({"name": "Fitted"})));
    let why = s.execute("routing.toolpath.paths", &json!({"toolpath": made["toolpath"]["id"]})).unwrap_err().to_string();
    assert!(why.contains("Job Setup"), "{why}");
    // A 60 × 40 sheet from (-20, -15): the rectangle [0, 20] × [0, 10] lies on it, and the
    // plug's clearing reaches toward its edges, far past the 5 mm margin, never past them.
    run(&mut s, "routing.job_setup", json!({"fit_to_part": false, "width": 60.0, "height": 40.0, "x": -20.0, "y": -15.0}));
    let ops = computed_ops(&mut s, "routing.toolpath.inlay", plug(json!({"name": "Edge"})));
    let (x0, x1, y0, y1, _, _) = extents(&ops[0]);
    assert!(x0 >= -20.0 - 1e-6 && x1 <= 40.0 + 1e-6 && y0 >= -15.0 - 1e-6 && y1 <= 25.0 + 1e-6, "on the sheet: {x0}..{x1}, {y0}..{y1}");
    assert!(x0 < -10.0 && x1 > 30.0 && y0 < -10.0 && y1 > 20.0, "out past the margin toward the edges: {x0}..{x1}, {y0}..{y1}");
    // Beside its pocket the plug shares the sheet: refused.
    let why = s.execute("routing.toolpath.inlay", &plug(json!({"part": "both", "name": "Beside"}))).unwrap_err().to_string();
    assert!(why.contains("own sheet"), "{why}");
}

/// A moulding: a cove drawn in a sketch of its own, run round the rectangle with the ball. The
/// finish goes as deep as the cove and little farther out than its width and the ball's radius; a
/// section sketch the design doesn't have, a missing section and a flat finishing tool are
/// refused.
#[test]
fn a_moulding_runs_its_section_round_the_shape() {
    let (mut s, _, rect, _) = shapes_session();
    let cove = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cove"}))["sketch"].as_u64().expect("a sketch id");
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [102, -0.5], [104, -2], [106, -6]]}));
    run(&mut s, "sketch.finish", json!({}));
    let moulding = json!({"tool": "Ball", "sources": all_profiles(rect), "section_sketch": cove, "stepover": 0.25, "name": "Edge"});
    let ops = computed_ops(&mut s, "routing.toolpath.moulding", moulding.clone());
    assert_eq!(ops.len(), 1);
    // The section, the ball's radius and a sample of the map past its foot, at most.
    let reach = 6.0 + 6.35 * 0.5 * 1.25 + 0.05;
    let (x0, x1, y0, y1, z0, _) = extents(&ops[0]);
    assert!(x0 >= -reach && x1 <= 20.0 + reach, "{x0}..{x1}");
    assert!(y0 >= -reach && y1 <= 10.0 + reach, "{y0}..{y1}");
    assert!((-6.05..=-5.0).contains(&z0), "{z0}");
    let with = |extra: Value| {
        let mut p = moulding.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let why = refuse(&mut s, "routing.toolpath.moulding", with(json!({"section_sketch": 99_999})));
    assert!(why.contains("no sketch with id"), "{why}");
    let mut bare = moulding.clone();
    bare.as_object_mut().unwrap().remove("section_sketch");
    let why = refuse(&mut s, "routing.toolpath.moulding", bare);
    assert!(why.contains("no section"), "{why}");
    run(&mut s, "routing.tool.add", json!({"name": "Flat", "kind": "end_mill", "diameter": 6.0}));
    refuse(&mut s, "routing.toolpath.moulding", with(json!({"tool": "Flat"})));
}

/// A moulding follows its section's sketch: editing it makes the toolpath stale, deleting it asks
/// for attention, and a template brings no section. It is cut on side 1 only, and a material that
/// fits the part leaves room for the section and the ball past its foot.
#[test]
fn a_moulding_follows_its_section_sketch() {
    let (mut s, _, rect, _) = shapes_session();
    let cove = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cove"}))["sketch"].as_u64().expect("a sketch id");
    run(&mut s, "sketch.line", json!({"points": [[100, 0], [102, -0.5], [104, -2], [106, -6]]}));
    run(&mut s, "sketch.finish", json!({}));
    let made = run(
        &mut s,
        "routing.toolpath.moulding",
        json!({"tool": "Ball", "sources": all_profiles(rect), "section_sketch": cove, "stepover": 0.25, "name": "Edge"}),
    );
    let id = made["toolpath"]["id"].as_u64().unwrap();
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(state_of(&mut s, id), "up_to_date");

    // Room for the 6 mm section and the 6.35 mm ball past its foot, round the 20 x 10 rectangle.
    let j = run(&mut s, "routing.job_setup", json!({"fit_to_part": true}))["job"].clone();
    let (w, h) = (j["width"].as_f64().unwrap(), j["height"].as_f64().unwrap());
    assert!(w >= 20.0 + 2.0 * (6.0 + 6.35) && h >= 10.0 + 2.0 * (6.0 + 6.35), "{w} x {h}");

    // On side 2 of a two-sided job it is refused when computed, saying why.
    run(&mut s, "routing.job_setup", json!({"job_type": "double_sided", "flip": "side_over_side"}));
    run(&mut s, "routing.toolpath.moulding", json!({"id": id, "material_side": 2}));
    let why = s.execute("routing.toolpath.paths", &json!({"toolpath": id})).unwrap_err().to_string();
    assert!(why.contains("cut on side 1"), "{why}");
    run(&mut s, "routing.toolpath.moulding", json!({"id": id, "material_side": 1}));
    run(&mut s, "routing.job_setup", json!({"job_type": "single_sided"}));

    // A template keeps the settings but not the section: the loaded one asks for it.
    let template = run(&mut s, "routing.template.save", json!({"toolpaths": ["Edge"]}))["template"].clone();
    assert!(template["toolpaths"][0]["section_sketch"].is_null(), "{template}");
    let loaded = run(&mut s, "routing.template.load", json!({"template": template, "sources": all_profiles(rect)}));
    let from_template = loaded["toolpaths"][0]["id"].as_u64().unwrap();
    assert_eq!(state_of(&mut s, from_template), "needs_attention");

    // Editing the section makes the toolpath stale.
    run(&mut s, "sketch.edit", json!({"sketch": "Cove"}));
    run(&mut s, "sketch.line", json!({"points": [[106, -6], [108, -6]]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(state_of(&mut s, id), "stale");

    // Deleting it asks for attention, saying what is gone.
    run(&mut s, "timeline.delete", json!({"feature": "Cove"}));
    assert_eq!(state_of(&mut s, id), "needs_attention");
    let listed = run(&mut s, "routing.list", json!({}));
    let why = listed["toolpaths"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap()["why"].clone();
    assert!(why.as_str().is_some_and(|w| w.contains("section sketch")), "{why}");
}

/// A texture: scoops over the rectangle, none deeper than the depth and none outside the
/// rectangle inset by the width the ball cuts at that depth; the same seed the same scoops, another
/// seed others; a spread past 1 and a flat end mill refused.
#[test]
fn texture_scoops_stay_inside_and_follow_the_seed() {
    let (mut s, _, rect, _) = shapes_session();
    let texture = json!({"tool": "Ball", "sources": all_profiles(rect), "depth": 1.5, "length": 6.0, "spacing": 2.0, "spread": 0.5, "name": "Panel"});
    let ops = computed_ops(&mut s, "routing.toolpath.texture", texture.clone());
    assert_eq!(ops.len(), 1);
    // A 6.35 mm ball 1.5 mm deep cuts 2.70 mm either side of its axis.
    let half = (1.5f64 * (6.35 - 1.5)).sqrt();
    let (x0, x1, y0, y1, z0, _) = extents(&ops[0]);
    assert!(x0 >= half - 0.05 && x1 <= 20.0 - half + 0.05, "{x0}..{x1}");
    assert!(y0 >= half - 0.05 && y1 <= 10.0 - half + 0.05, "{y0}..{y1}");
    assert!(z0 >= -1.5 - 1e-9, "{z0}");
    let with = |extra: Value| {
        let mut p = texture.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let again = computed_ops(&mut s, "routing.toolpath.texture", with(json!({"name": "Again"})));
    assert_eq!(again[0]["passes"], ops[0]["passes"]);
    let other = computed_ops(&mut s, "routing.toolpath.texture", with(json!({"name": "Other", "seed": 9})));
    assert_ne!(other[0]["passes"], ops[0]["passes"]);
    refuse(&mut s, "routing.toolpath.texture", with(json!({"spread": 2.0})));
    run(&mut s, "routing.tool.add", json!({"name": "Flat", "kind": "end_mill", "diameter": 6.0}));
    refuse(&mut s, "routing.toolpath.texture", with(json!({"tool": "Flat"})));
}

/// Sketch carving round the rectangle: strokes along its sides, none deeper than the depth or
/// farther than the wander off a side, ending at its corners; the same seed the same strokes,
/// another seed others; spacing past the length, six layers and a ball nose refused.
#[test]
fn sketch_carving_strokes_along_the_lines() {
    let (mut s, _, rect, _) = shapes_session();
    let sketch = json!({"tool": "V90", "sources": all_profiles(rect), "depth": 0.5, "length": 6.0, "spacing": 4.0, "wander": 0.3, "name": "Sketch"});
    let ops = computed_ops(&mut s, "routing.toolpath.sketch_carve", sketch.clone());
    assert_eq!(ops.len(), 1);
    // The rectangle runs from (0, 0) to (20, 10).
    let (x0, x1, y0, y1, z0, _) = extents(&ops[0]);
    assert!(x0 >= -0.3 - 1e-6 && x1 <= 20.3 + 1e-6, "{x0}..{x1}");
    assert!(y0 >= -0.3 - 1e-6 && y1 <= 10.3 + 1e-6, "{y0}..{y1}");
    assert!((-0.5 - 1e-9..-0.2).contains(&z0), "{z0}");
    let with = |extra: Value| {
        let mut p = sketch.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let again = computed_ops(&mut s, "routing.toolpath.sketch_carve", with(json!({"name": "Again"})));
    assert_eq!(again[0]["passes"], ops[0]["passes"]);
    let other = computed_ops(&mut s, "routing.toolpath.sketch_carve", with(json!({"name": "Other", "seed": 9})));
    assert_ne!(other[0]["passes"], ops[0]["passes"]);
    refuse(&mut s, "routing.toolpath.sketch_carve", with(json!({"spacing": 7.0})));
    refuse(&mut s, "routing.toolpath.sketch_carve", with(json!({"layers": 6})));
    refuse(&mut s, "routing.toolpath.sketch_carve", with(json!({"tool": "Ball"})));
}

/// Keyhole slots: one from each circle's centre, at the depth, run the length at the angle and
/// back. A keyhole bit only, its neck narrower than its head, and a slot at least as deep as the
/// head is tall.
#[test]
fn keyhole_slots_run_from_each_circle() {
    let (mut s, holes, _, _) = shapes_session();
    run(&mut s, "routing.tool.add", json!({"name": "KH", "kind": "keyhole", "diameter": 9.525, "neck_diameter": 4.7625, "flute_length": 3.175}));
    let slot = json!({"tool": "KH", "sources": all_profiles(holes), "depth": 6.0, "length": 12.0, "angle_deg": 90.0, "name": "Hang", "order": "left_to_right"});
    let ops = computed_ops(&mut s, "routing.toolpath.keyhole", slot.clone());
    assert_eq!(ops.len(), 1);
    // The circles' centres are (10, 10) and (40, 10): each slot runs up to y = 22.
    let (x0, x1, y0, y1, z0, _) = extents(&ops[0]);
    assert!((x0 - 10.0).abs() < 1e-6 && (x1 - 40.0).abs() < 1e-6, "{x0}..{x1}");
    assert!((y0 - 10.0).abs() < 1e-6 && (y1 - 22.0).abs() < 1e-6, "{y0}..{y1}");
    assert!((z0 + 6.0).abs() < 1e-6, "{z0}");
    let with = |extra: Value| {
        let mut p = slot.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    // Shallower than the head: no lip.
    refuse(&mut s, "routing.toolpath.keyhole", with(json!({"depth": 2.0})));
    refuse(&mut s, "routing.toolpath.keyhole", with(json!({"length": 0.0})));
    // A drill is no keyhole bit.
    refuse(&mut s, "routing.toolpath.keyhole", with(json!({"tool": "Drill3"})));
    // A keyhole bit with no neck, or one as wide as its head, is refused.
    refuse(&mut s, "routing.tool.add", json!({"name": "KH2", "kind": "keyhole", "diameter": 9.525, "neck_diameter": 9.525, "flute_length": 3.175}));
    refuse(&mut s, "routing.tool.add", json!({"name": "KH3", "kind": "keyhole", "diameter": 9.525, "flute_length": 3.175}));
}

/// A drag knife round the rectangle: the axis runs the blade offset ahead of the cut, overshooting
/// each corner by it, with the spindle off; a tool with a spindle speed, one without an offset, an
/// overcut shorter than the offset and a tool that isn't a drag knife are refused.
#[test]
fn a_drag_knife_runs_ahead_of_its_cut() {
    let (mut s, _, rect, _) = shapes_session();
    run(&mut s, "routing.tool.add", json!({"name": "Knife", "kind": "drag_knife", "diameter": 6.35, "blade_offset": 0.5}));
    let cut = json!({"tool": "Knife", "sources": all_profiles(rect), "depth": 0.4, "name": "Card"});
    let ops = computed_ops(&mut s, "routing.toolpath.drag_knife", cut.clone());
    assert_eq!(ops.len(), 1);
    // The rectangle is 20 by 10: each corner is overshot by 0.5.
    let (x0, x1, y0, y1, z0, z1) = extents(&ops[0]);
    assert!((x0 + 0.5).abs() < 1e-6 && (x1 - 20.5).abs() < 1e-6, "{x0}..{x1}");
    assert!((y0 + 0.5).abs() < 1e-6 && (y1 - 10.5).abs() < 1e-6, "{y0}..{y1}");
    assert!((z0 + 0.4).abs() < 1e-6 && (z1 + 0.4).abs() < 1e-6, "{z0}..{z1}");
    let with = |extra: Value| {
        let mut p = cut.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    refuse(&mut s, "routing.toolpath.drag_knife", with(json!({"overcut": 0.2})));
    refuse(&mut s, "routing.toolpath.drag_knife", with(json!({"passes": 11})));
    refuse(&mut s, "routing.toolpath.drag_knife", with(json!({"tool": "Drill3"})));
    refuse(&mut s, "routing.tool.add", json!({"name": "Knife2", "kind": "drag_knife", "diameter": 6.35}));
    refuse(&mut s, "routing.tool.add", json!({"name": "Knife3", "kind": "drag_knife", "diameter": 6.35, "blade_offset": 0.5, "rpm": 12000.0}));

    // Cutting data with its feeds alone: no speed or pass depth is asked for, and the speed is 0.
    let knife = json!({"name": "Knife4", "kind": "drag_knife", "diameter": 6.35, "blade_offset": 0.5, "feed": 1500.0, "plunge_feed": 600.0});
    let r = run(&mut s, "routing.tool.add", knife);
    let t = r["tools"].as_array().unwrap().iter().find(|t| t["name"] == "Knife4").unwrap();
    assert_eq!((t["cutting"][0]["feed"].as_f64(), t["cutting"][0]["rpm"].as_f64()), (Some(1500.0), Some(0.0)), "{t}");
    run(
        &mut s,
        "routing.tool.add",
        json!({"name": "Knife5", "kind": "drag_knife", "diameter": 6.35, "blade_offset": 0.5, "feed": 900.0, "plunge_feed": 300.0, "rpm": 0.0}),
    );
}

/// Touching shapes picked for a drag knife are cut out along their joined outline: the line two
/// rectangles share is not cut. Picked as curves, every line is cut as drawn.
#[test]
fn a_drag_knife_cuts_touching_shapes_out_along_their_joined_outline() {
    let (mut s, sketch, profiles) = drawn_session(&[
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]})),
        ("sketch.line", json!({"points": [[20, 0], [20, 20]]})),
    ]);
    assert_eq!(profiles.len(), 2, "{profiles:?}");
    run(&mut s, "routing.tool.add", json!({"name": "Knife", "kind": "drag_knife", "diameter": 6.35, "blade_offset": 0.5}));
    let shapes = json!([{"type": "profiles", "sketch": sketch, "loops": profiles}]);
    let ops = computed_ops(&mut s, "routing.toolpath.drag_knife", json!({"tool": "Knife", "sources": shapes, "depth": 0.4}));
    let cuts = |op: &Value| -> Vec<(f64, f64)> {
        let moves = op["passes"].as_array().unwrap().iter().flat_map(|p| p["moves"].as_array().unwrap().iter());
        moves.filter(|m| m["rapid"] != true).map(|m| (m["to"][0].as_f64().unwrap(), m["to"][1].as_f64().unwrap())).collect()
    };
    assert_eq!(ops[0]["passes"].as_array().unwrap().len(), 1, "one cut round both rectangles: {}", ops[0]);
    // The blade swings round each corner by its offset, so the cut keeps within 0.5 mm of the
    // outline; none runs down the shared line at x = 20.
    let inside = |&(x, y): &(f64, f64)| x > 1.0 && x < 39.0 && y > 1.0 && y < 19.0;
    assert!(!cuts(&ops[0]).iter().any(inside), "a cut inside the outline: {:?}", cuts(&ops[0]));
    // The same lines picked as curves: the shared line is cut too.
    let mut ids: Vec<Value> = Vec::new();
    for id in profiles.iter().flat_map(|p| p.as_array().unwrap().clone()) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let curves = json!([{"type": "curves", "sketch": sketch, "curves": ids}]);
    let ops = computed_ops(&mut s, "routing.toolpath.drag_knife", json!({"tool": "Knife", "sources": curves, "depth": 0.4, "name": "Lines"}));
    assert!(cuts(&ops[0]).iter().any(inside), "the shared line is cut when picked as a curve");
    // The two rectangles in two sources, as the window splits a large pick: still joined.
    let split: Vec<Value> = profiles.iter().map(|p| json!({"type": "profiles", "sketch": sketch, "loops": [p]})).collect();
    let ops = computed_ops(&mut s, "routing.toolpath.drag_knife", json!({"tool": "Knife", "sources": split, "depth": 0.4, "name": "Split"}));
    assert_eq!(ops[0]["passes"].as_array().unwrap().len(), 1, "one cut round both: {}", ops[0]);
    assert!(!cuts(&ops[0]).iter().any(inside), "a cut inside the outline: {:?}", cuts(&ops[0]));
}

/// A drag knife given a whole sketch cuts its shapes out along their outline and, as drawn, every
/// piece of its lines on no shape's edge; a sketch of open lines alone is cut too.
#[test]
fn a_drag_knife_given_a_whole_sketch_cuts_its_open_lines_too() {
    let (mut s, sketch, _) = drawn_session(&[
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})),
        ("sketch.line", json!({"points": [[30, 0], [50, 0]]})),
    ]);
    run(&mut s, "routing.tool.add", json!({"name": "Knife", "kind": "drag_knife", "diameter": 6.35, "blade_offset": 0.5}));
    let ops = computed_ops(&mut s, "routing.toolpath.drag_knife", json!({"tool": "Knife", "sources": all_profiles(sketch), "depth": 0.4}));
    let passes = ops[0]["passes"].as_array().unwrap();
    assert_eq!(passes.len(), 2, "the rectangle and the line: {}", ops[0]);
    let (x0, x1, ..) = extents(&ops[0]);
    assert!((x1 - 50.0).abs() < 0.6 && x0 < 0.0, "{x0}..{x1}");
    // A line across a 20 x 10 rectangle and 5 mm past each side: its two ends are cut, its middle,
    // between the two halves it splits the rectangle into, is not.
    let (mut s, sketch, _) = drawn_session(&[
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})),
        ("sketch.line", json!({"points": [[-5, 5], [25, 5]]})),
    ]);
    run(&mut s, "routing.tool.add", json!({"name": "Knife", "kind": "drag_knife", "diameter": 6.35, "blade_offset": 0.5}));
    let ops = computed_ops(&mut s, "routing.toolpath.drag_knife", json!({"tool": "Knife", "sources": all_profiles(sketch), "depth": 0.4}));
    let passes = ops[0]["passes"].as_array().unwrap();
    assert_eq!(passes.len(), 3, "the outline and the two ends: {}", ops[0]);
    let cut: Vec<(f64, f64)> = passes
        .iter()
        .flat_map(|p| p["moves"].as_array().unwrap().iter())
        .filter(|m| m["rapid"] != true)
        .map(|m| (m["to"][0].as_f64().unwrap(), m["to"][1].as_f64().unwrap()))
        .collect();
    // Each end is cut from its far end to within a blade offset (0.5 mm) or so of the rectangle's
    // side: the holder runs that far off the blade's tip.
    let on_line = |x0: f64, x1: f64| cut.iter().any(|(x, y)| (y - 5.0).abs() < 1e-6 && *x >= x0 && *x <= x1);
    assert!(on_line(-5.5, -4.0) && on_line(-1.0, 1.0), "the end left of the rectangle: {cut:?}");
    assert!(on_line(19.0, 21.0) && on_line(24.5, 25.5), "the end right of the rectangle: {cut:?}");
    assert!(!cut.iter().any(|(x, y)| *x > 1.0 && *x < 19.0 && *y > 1.0 && *y < 9.0), "a cut inside the outline: {cut:?}");
    // A circle crossed by the line, away from the rectangle: the line splits it into two halves, so
    // the circle is a shape's edge and the line's middle lies between them; only the line's ends
    // outside it are cut, and the circle's outline once, as one closed cut.
    let (mut s, sketch, _) =
        drawn_session(&[("sketch.circle.center", json!({"center": [0, 0], "radius": 10})), ("sketch.line", json!({"points": [[-15, 0], [15, 0]]}))]);
    run(&mut s, "routing.tool.add", json!({"name": "Knife", "kind": "drag_knife", "diameter": 6.35, "blade_offset": 0.5}));
    let ops = computed_ops(&mut s, "routing.toolpath.drag_knife", json!({"tool": "Knife", "sources": all_profiles(sketch), "depth": 0.4}));
    assert_eq!(ops[0]["passes"].as_array().unwrap().len(), 3, "the circle and the line's two ends: {}", ops[0]);
    let (mut s, sketch, _) = drawn_session(&[("sketch.line", json!({"points": [[0, 0], [40, 0], [40, 20]]}))]);
    run(&mut s, "routing.tool.add", json!({"name": "Knife", "kind": "drag_knife", "diameter": 6.35, "blade_offset": 0.5}));
    let ops = computed_ops(&mut s, "routing.toolpath.drag_knife", json!({"tool": "Knife", "sources": all_profiles(sketch), "depth": 0.4}));
    assert_eq!(ops[0]["passes"].as_array().unwrap().len(), 1, "the open line alone: {}", ops[0]);
}

/// A straight inlay: the rectangle pocketed with an end mill, and its mirrored plug left standing
/// beside it, its background cleared as deep as the plug is tall. What would spoil the fit is
/// refused.
#[test]
fn a_straight_inlay_cuts_the_pocket_and_the_plug_beside_it() {
    let (mut s, _, rect, _) = shapes_session();
    run(&mut s, "routing.tool.add", json!({"name": "Flat3", "kind": "end_mill", "diameter": 3.0, "pass_depth": 10.0}));
    let shape = json!({"tool": "Flat3", "sources": all_profiles(rect), "depth": 2.0, "plug_height": 3.0, "clearance": 0.1, "margin": 10.0});
    let with = |extra: Value| {
        let mut p = shape.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let ops = computed_ops(&mut s, "routing.toolpath.straight_inlay", with(json!({"part": "female", "name": "Star"})));
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["name"], "Star - pocket");
    let (x0, x1, _, _, z0, _) = extents(&ops[0]);
    assert!((z0 + 2.0).abs() < 1e-6, "the pocket's depth: {z0}");
    assert!(x0 >= -1e-6 && x1 <= 20.0 + 1e-6, "{x0}..{x1}");
    let ops = computed_ops(&mut s, "routing.toolpath.straight_inlay", with(json!({"part": "both", "name": "Both"})));
    assert_eq!(ops.iter().map(|o| o["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Both - pocket", "Both - plug"]);
    let (x0, _, _, _, z0, _) = extents(&ops[1]);
    assert!(x0 > 20.0 && (z0 + 3.0).abs() < 1e-6, "the plug beside the pocket, 3 mm tall: {x0}, {z0}");
    // No allowance: it would spoil the fit.
    refuse(&mut s, "routing.toolpath.straight_inlay", with(json!({"allowance": 0.1})));
    // A plug shorter than the pocket is deep would not reach its floor.
    refuse(&mut s, "routing.toolpath.straight_inlay", with(json!({"plug_height": 1.0})));
    // Flat end mills only.
    refuse(&mut s, "routing.toolpath.straight_inlay", with(json!({"tool": "Ball"})));
    refuse(&mut s, "routing.toolpath.straight_inlay", with(json!({"more_tools": ["Ball"]})));
}

#[test]
fn an_inlay_cuts_the_pocket_and_the_mirrored_plug_beside_it() {
    let (mut s, _, rect, _) = shapes_session();
    run(&mut s, "routing.tool.add", json!({"name": "Flat3", "kind": "end_mill", "diameter": 3.0, "pass_depth": 10.0}));
    let shape = json!({"tool": "V90", "sources": all_profiles(rect), "pocket_depth": 2.0, "start_depth": 1.0, "male_depth": 2.0, "margin": 10.0});
    let with = |extra: Value| {
        let mut p = shape.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    // The pocket alone: the rectangle V-carved, capped at its 2 mm depth (the shape is 5 mm
    // half wide).
    let ops = computed_ops(&mut s, "routing.toolpath.inlay", with(json!({"part": "female", "name": "Star"})));
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["name"], "Star - pocket");
    let (x0, x1, _, _, z0, _) = extents(&ops[0]);
    assert!((z0 + 2.0).abs() < 1e-6, "the pocket's depth: {z0}");
    assert!(x0 >= -1e-6 && x1 <= 20.0 + 1e-6);
    // A plug needs a clearing tool for its background.
    refuse(&mut s, "routing.toolpath.inlay", with(json!({"part": "male"})));
    // Both: the plug carved from a block 10 mm round the mirrored shape, [-10, 30], moved along
    // X by the shape's width, the margin and the 10 mm gap (20 + 10 + 10 = 40) to [30, 70]; its
    // carve starts 1 mm down and goes 2 mm further. The Ø3 mill fits both floors: the pocket's
    // is the shape inset by its 2 mm depth (6 mm wide), the plug's the 10 mm block's frame inset
    // by 2 mm from each side (6 mm wide).
    let ops = computed_ops(&mut s, "routing.toolpath.inlay", with(json!({"part": "both", "clear_tool": "Flat3", "name": "Both"})));
    let names: Vec<&str> = ops.iter().map(|o| o["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Both - pocket (clearing)", "Both - pocket", "Both - plug (clearing)", "Both - plug"]);
    for op in &ops[..2] {
        let (_, x1, _, _, _, _) = extents(op);
        assert!(x1 <= 20.0 + 1e-6, "the pocket stays on the shape: {x1}");
    }
    for op in &ops[2..] {
        let (x0, x1, _, _, _, _) = extents(op);
        assert!(x0 >= 30.0 - 0.01 && x1 <= 70.0 + 0.01, "the plug beside the pocket: {x0}..{x1}");
    }
    let (_, _, _, _, z0, z1) = extents(&ops[3]);
    assert!(z1 <= -1.0 + 1e-9 && z0 >= -3.0 - 1e-9, "the plug's carve from 1 to 3 mm down: {z0}..{z1}");
}

#[test]
fn hostile_vcarve_and_inlay_params_never_panic() {
    let (mut s, _, rect, _) = shapes_session();
    run(&mut s, "routing.tool.add", json!({"name": "Flat6", "kind": "end_mill", "diameter": 6.0, "pass_depth": 10.0}));
    let carve = [
        json!({"max_depth": 0.0}),
        json!({"max_depth": -1.0}),
        json!({"max_depth": "x"}),
        json!({"clear_tool": "V90"}),
        json!({"clear_tool": "Missing"}),
        json!({"clear_tool": 5}),
        json!({"clear_tool": "Flat6", "stepover": 0.0}),
        json!({"clear_tool": "Flat6", "stepover": 2.0}),
        json!({"stepdown": -1.0}),
        json!({"clear_tool": "Flat6", "max_depth": 1000.0, "stepdown": 0.001}),
        json!({"floor_ridge": -1.0}),
        json!({"clear_tool": "Flat6", "floor_ridge": 1e-12}),
        json!({"ramp_angle_deg": 90.0}),
        json!({"step": 0.0}),
        json!({"step": 1e-9}),
        json!({"tool": "Ball"}),
    ];
    let inlay = [
        json!({"pocket_depth": 0.0}),
        json!({"start_depth": 5.0, "pocket_depth": 5.0}),
        json!({"start_depth": -1.0}),
        json!({"male_depth": 0.0}),
        json!({"margin": -1.0}),
        json!({"part": "both"}),
        json!({"part": "middle"}),
        json!({"max_depth": 3.0}),
    ];
    for (cmd, cases) in [("routing.toolpath.vcarve", &carve[..]), ("routing.toolpath.inlay", &inlay[..])] {
        // Each inlay case cuts the pocket alone unless it names a part, so it is refused for its
        // own reason and not for the plug's missing clearing tool.
        for p in cases.iter().chain(&carve) {
            let mut q = p.clone();
            let obj = q.as_object_mut().unwrap();
            if cmd == "routing.toolpath.inlay" {
                obj.entry("part").or_insert(json!("female"));
            }
            obj.entry("tool").or_insert(json!("V90"));
            obj.entry("sources").or_insert(all_profiles(rect));
            refuse(&mut s, cmd, q);
        }
    }
}

/// `hold_serious` writes nothing when a warning is serious and says which; a tool changed since the
/// toolpath was made is one, until `update_tools` takes it.
#[test]
fn an_export_can_hold_for_serious_warnings_and_a_changed_tool_is_one() {
    let mut s = export_session();
    let hold = json!({"toolpaths": ["Outline"], "hold_serious": true});
    let r = run(&mut s, "routing.export_gcode", hold.clone());
    assert_eq!(r["serious"], json!([]), "{r}");
    assert!(r.get("held").is_none() && r["files"][0]["gcode"].is_string());
    let list = run(&mut s, "routing.list", json!({}));
    let outline = &list["toolpaths"][0];
    assert_eq!((&outline["name"], &outline["tool_changed"]), (&json!("Outline"), &Value::Null));
    refuse(&mut s, "routing.toolpath.update_tools", json!({"toolpath": "Outline"}));

    let tool = outline["kind"]["tool"]["library_name"].as_str().unwrap().to_string();
    let was = outline["kind"]["tool"]["diameter"].as_f64().unwrap();
    run(&mut s, "routing.tool.edit", json!({"tool": tool, "diameter": was / 2.0}));
    let list = run(&mut s, "routing.list", json!({}));
    assert!(list["toolpaths"][0]["tool_changed"].as_str().unwrap().contains("in diameter and is now"), "{list}");
    assert_eq!(list["toolpaths"][0]["kind"]["tool"]["diameter"], json!(was), "it keeps its own until it is updated");
    let r = run(&mut s, "routing.export_gcode", hold.clone());
    assert_eq!(r["held"], true);
    assert!(r["files"][0].get("gcode").is_none() && r["serious"][0].as_str().unwrap().starts_with("Outline: "), "{r}");
    // Without it the file is written, with the same warning.
    let r = run(&mut s, "routing.export_gcode", json!({"toolpaths": ["Outline"]}));
    assert!(r["files"][0]["gcode"].is_string() && r["serious"].as_array().unwrap().len() == 1);

    let r = run(&mut s, "routing.toolpath.update_tools", json!({"toolpath": "Outline"}));
    assert_eq!(r["toolpath"]["tool_changed"], Value::Null);
    assert_eq!(r["toolpath"]["kind"]["tool"]["diameter"], json!(was / 2.0));
    assert!(run(&mut s, "routing.export_gcode", hold).get("held").is_none());
    run(&mut s, "edit.undo", json!({}));
    assert!(run(&mut s, "routing.list", json!({}))["toolpaths"][0]["tool_changed"].is_string(), "one undo step");
}

/// What nobody can change by asking again is a note: a carve with a flat-tipped V-bit says every
/// cut is wider, and its export is not held.
#[test]
fn a_flat_tipped_v_bit_does_not_hold_an_export() {
    let mut s = export_session();
    run(
        &mut s,
        "routing.tool.add",
        json!({"name": "V", "kind": "v_bit", "diameter": 12.7, "angle_deg": 60.0, "tip_diameter": 0.2, "pass_depth": 1.5}),
    );
    let part = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sign"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [60, 10], "p1": [90, 14]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "routing.toolpath.vcarve", json!({"name": "Carve", "tool": "V", "sources": all_profiles(part), "max_depth": 5.0}));
    let r = run(&mut s, "routing.export_gcode", json!({"toolpaths": ["Carve"], "hold_serious": true}));
    assert!(r.get("held").is_none() && r["serious"] == json!([]), "{r}");
    let gcode = r["files"][0]["gcode"].as_str().unwrap();
    assert!(gcode.contains("NOTE:") && gcode.contains("0.2 mm"), "the program still says it: {gcode}");
}

/// A template of a V-carve with a clearing tool loads: the clearing end mill is not held to the
/// V-bit the carve needs.
#[test]
fn a_template_keeps_a_v_carves_clearing_tool() {
    let mut s = export_session();
    run(&mut s, "routing.tool.add", json!({"name": "V", "kind": "v_bit", "diameter": 12.7, "angle_deg": 60.0, "pass_depth": 1.5}));
    let part = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sign"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [60, 10], "p1": [90, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "routing.toolpath.vcarve",
        json!({"name": "Carve", "tool": "V", "clear_tool": "Bit", "sources": all_profiles(part), "max_depth": 1.5}),
    );
    let template = run(&mut s, "routing.template.save", json!({"toolpaths": ["Carve"]}))["template"].clone();
    let r = run(&mut s, "routing.template.load", json!({"template": template, "sources": all_profiles(part)}));
    assert_eq!(r["toolpaths"].as_array().map(Vec::len), Some(1), "{r}");
}

#[test]
fn an_off_toolpath_stays_in_the_design_and_out_of_the_export() {
    let mut s = export_session();
    let saved_on = s.doc.to_json();
    let r = run(&mut s, "routing.toolpath.enable", json!({"toolpath": "Hole", "enabled": false}));
    assert_eq!(r["toolpath"]["enabled"], false);
    assert!(s.doc.to_json().contains("\"enabled\": false") || s.doc.to_json().contains("\"enabled\":false"), "saved when off");
    let list = run(&mut s, "routing.list", json!({}));
    let enabled: Vec<bool> = list["toolpaths"].as_array().unwrap().iter().map(|t| t["enabled"].as_bool().unwrap()).collect();
    assert_eq!(enabled, [true, false], "still listed, in its place");
    // The export takes the toolpaths that are on: the profile's file alone.
    let out = run(&mut s, "routing.export_gcode", json!({}));
    let names: Vec<&str> = out["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(out["files"][0]["holds"].as_str().unwrap().contains("Outline"), "{out}");
    // Naming it is refused rather than exported against the choice.
    refuse(&mut s, "routing.export_gcode", json!({"toolpaths": ["Hole"]}));
    // On again, the design saves the bytes it saved before it was turned off.
    run(&mut s, "routing.toolpath.enable", json!({"toolpath": "Hole", "enabled": true}));
    assert_eq!(s.doc.to_json(), saved_on, "on: the field is not saved");
    // Each change is one undo step.
    run(&mut s, "edit.undo", json!({}));
    let list = run(&mut s, "routing.list", json!({}));
    assert_eq!(list["toolpaths"][1]["enabled"], false);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), saved_on);
}

#[test]
fn hostile_enable_params_never_panic() {
    let mut s = crate::session();
    refuse(&mut s, "routing.toolpath.enable", json!({"toolpath": "Hole", "enabled": false}));
    let mut s = export_session();
    for p in [
        json!({}),
        json!({"toolpath": "Hole"}),
        json!({"enabled": false}),
        json!({"toolpath": "Missing", "enabled": false}),
        json!({"toolpath": "Hole", "enabled": "no"}),
        json!({"toolpath": "Hole", "enabled": 0}),
        json!({"toolpath": 1.5, "enabled": false}),
        json!({"toolpath": "Hole", "enabled": false, "bogus": 1}),
    ] {
        refuse(&mut s, "routing.toolpath.enable", p);
    }
}

/// A block 40 × 30 × 10 mm, its foot at Z 0, with a round pocket Ø 10 and 6 deep cut into its
/// top at (20, 15), and two tools for it: what the 3D toolpaths cut.
fn block_session() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 7, "base": [20, 15, 4], "operation": "cut", "targets": ["Block"]}));
    run(&mut s, "routing.tool.add", json!({"name": "Flat", "kind": "end_mill", "diameter": 3.175, "pass_depth": 2.0, "stepover": 0.4}));
    run(&mut s, "routing.tool.add", json!({"name": "Ball", "kind": "ball_nose", "diameter": 3.175, "pass_depth": 10.0, "stepover": 0.1}));
    s
}

fn block() -> Value {
    json!([{"type": "body", "name": "Block"}])
}

/// A profile with the block beside its sketch is laid onto the block's top: 1 mm deep where the top
/// is, and 1 mm below the floor of the round pocket where its line crosses it. Without the body it
/// cuts flat; a body alone, or two, is refused.
#[test]
fn a_profile_laid_onto_the_model_keeps_its_depth_below_the_surface() {
    let mut s = block_session();
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
    let sketch = made["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 12], "p1": [35, 18]}));
    run(&mut s, "sketch.finish", json!({}));
    let profile = |s: &mut Session, sources: Value, name: &str| {
        computed_op(
            s,
            "routing.toolpath.profile",
            json!({"tool": "Flat", "sources": sources, "depth": 1.0, "side": "on", "ramp_angle_deg": 0.0, "name": name}),
        )
    };
    let mut with_body = all_profiles(sketch);
    with_body.as_array_mut().unwrap().extend(block().as_array().unwrap().clone());
    let flat = cut_points(&profile(&mut s, all_profiles(sketch), "Flat"));
    assert!(flat.iter().filter(|p| p[2] < 0.0).all(|p| (p[2] + 1.0).abs() < 1e-6), "flat: 1 mm down all round");
    let laid = cut_points(&profile(&mut s, with_body, "Laid"));
    // Along the bottom edge (y = 12): over the block's top at x < 10, over the pocket's floor
    // (6 mm down) at x 18..22, where the circle of radius 5 about (20, 15) is 4 mm wide each side.
    let at =
        |x0: f64, x1: f64| -> Vec<f64> { laid.iter().filter(|p| (p[1] - 12.0).abs() < 1e-6 && (x0..x1).contains(&p[0])).map(|p| p[2]).collect() };
    let (top, floor) = (at(6.0, 10.0), at(18.0, 22.0));
    assert!(!top.is_empty() && top.iter().all(|z| (z + 1.0).abs() < 0.05), "1 mm below the top: {top:?}");
    assert!(!floor.is_empty() && floor.iter().all(|z| (z + 7.0).abs() < 0.05), "1 mm below the pocket's floor: {floor:?}");
    // Refused: a body alone, and two bodies.
    let alone = s.execute("routing.toolpath.profile", &json!({"tool": "Flat", "sources": block(), "depth": 1.0}));
    assert!(alone.is_err());
    let mut two = all_profiles(sketch);
    two.as_array_mut().unwrap().extend([json!({"type": "body", "name": "Block"}), json!({"type": "body", "name": "Block"})]);
    assert!(s.execute("routing.toolpath.profile", &json!({"tool": "Flat", "sources": two, "depth": 1.0})).is_err());
}

/// Finishing reads the block's exact shape: the ball's tip rides the top at the material top,
/// drops into the pocket to its floor 6 mm down, and comes down beside the block to its foot.
/// Roughing clears in levels of the tool's pass depth, never below the foot, and leaves its
/// allowance over the pocket's floor.
#[test]
fn the_3d_toolpaths_cut_the_bodys_exact_shape() {
    let mut s = block_session();
    let op = computed_op(&mut s, "routing.toolpath.finishing_3d", json!({"tool": "Ball", "sources": block(), "resolution": 0.25}));
    let (x0, x1, y0, y1, lo, hi) = extents(&op);
    assert!(hi.abs() < 0.02, "the top is the material top: {hi}");
    assert!((lo + 10.0).abs() < 0.02, "beside the block, down to its foot: {lo}");
    assert!(x0 < 0.0 && x1 > 40.0 && y0 < 0.0 && y1 > 30.0, "the lines run past the block: {x0}..{x1}, {y0}..{y1}");
    // In the pocket the ball reaches its floor. The lines are simplified, so a flat stretch of
    // floor is one segment: its ends are where the tip first touches the floor, up to the
    // pocket's radius less the ball's (5 - 1.59 mm) from the centre.
    let floor = cut_points(&op)
        .into_iter()
        .filter(|p| (p[0] - 20.0) * (p[0] - 20.0) + (p[1] - 15.0) * (p[1] - 15.0) < 4.5 * 4.5)
        .map(|p| p[2])
        .fold(f64::MAX, f64::min);
    assert!((floor + 6.0).abs() < 0.05, "the pocket's floor, 6 mm down: {floor}");

    let op = computed_op(&mut s, "routing.toolpath.roughing_3d", json!({"tool": "Flat", "sources": block(), "resolution": 0.25}));
    let (_, _, _, _, lo, _) = extents(&op);
    assert!((-10.0 - 1e-6..=-9.0).contains(&lo), "roughing reaches the foot and no further: {lo}");
    let in_pocket = cut_points(&op)
        .into_iter()
        .filter(|p| (p[0] - 20.0) * (p[0] - 20.0) + (p[1] - 15.0) * (p[1] - 15.0) < 2.0 * 2.0)
        .map(|p| p[2])
        .fold(f64::MAX, f64::min);
    assert!(in_pocket >= -6.0 + 0.3 - 0.05, "the allowance stays over the pocket's floor: {in_pocket}");
}

/// A sphere's top point has no normal of its own, and its height is all a 3D toolpath needs there:
/// the ball's tip rides the sphere, as far from its centre as the two radii make it.
#[test]
fn a_3d_toolpath_cuts_a_body_with_a_round_top() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"center": [110, 85, -12], "radius": 18, "body_name": "Ball top"}));
    run(&mut s, "routing.tool.add", json!({"name": "Flat", "kind": "end_mill", "diameter": 6.0, "pass_depth": 2.0, "stepover": 0.4}));
    run(&mut s, "routing.tool.add", json!({"name": "Ball", "kind": "ball_nose", "diameter": 6.0, "pass_depth": 10.0, "stepover": 0.1}));
    let top = json!([{"type": "body", "name": "Ball top"}]);
    let op = computed_op(&mut s, "routing.toolpath.finishing_3d", json!({"tool": "Ball", "sources": top}));
    let (_, _, _, _, _, hi) = extents(&op);
    assert!(hi.abs() < 0.02, "the sphere's top is the material top: {hi}");
    let mut seen = 0;
    for p in cut_points(&op) {
        let off = (p[0] - 110.0) * (p[0] - 110.0) + (p[1] - 85.0) * (p[1] - 85.0);
        if off < 10.0 * 10.0 {
            // The tool's ball (3 mm) rests on the sphere (18 mm), whose top is at 0.
            let want = (21.0_f64 * 21.0 - off).sqrt() - 21.0;
            assert!((p[2] - want).abs() < 0.1, "{p:?}: {want}");
            seen += 1;
        }
    }
    assert!(seen > 20, "the top is cut: {seen} points");
    let op = computed_op(&mut s, "routing.toolpath.roughing_3d", json!({"tool": "Flat", "sources": top}));
    assert!(!cut_points(&op).is_empty());
}

/// With a regeneration under way nothing new is computed, but a toolpath whose moves are kept
/// already is written as computed: a form's OK, whose preview kept them, is not left waiting. One
/// with nothing kept stays never computed, for the next call.
#[test]
fn a_regeneration_under_way_still_writes_what_is_kept() {
    let mut s = block_session();
    let kept = run(&mut s, "routing.toolpath.finishing_3d", json!({"tool": "Ball", "sources": block(), "resolution": 0.5}))["toolpath"]["id"].clone();
    let other = run(&mut s, "routing.toolpath.roughing_3d", json!({"tool": "Flat", "sources": block(), "resolution": 0.5}))["toolpath"]["id"].clone();
    run(&mut s, "routing.toolpath.paths", json!({"toolpath": kept}));
    // A regeneration that never finishes: it holds the session's one place for a running one.
    let busy = Arc::new(solidcraft_feature_routing::Regeneration::from_queue::<()>(&[]));
    s.routing_paths.start(Arc::clone(&busy));
    let counted = s.routing_paths.computations();
    let reply = run(&mut s, "routing.toolpath.regenerate", json!({}));
    assert_eq!(reply["running"], true, "{reply}");
    assert!(reply["queued"].as_array().unwrap().is_empty(), "nothing is queued behind it: {reply}");
    assert_eq!(reply["adopted"][0]["id"], kept, "{reply}");
    assert_eq!(s.routing_paths.computations(), counted, "nothing was computed");
    let listed = run(&mut s, "routing.list", json!({}));
    let state = |id: &Value| listed["toolpaths"].as_array().unwrap().iter().find(|t| t["id"] == *id).unwrap()["state"].clone();
    assert_eq!((state(&kept), state(&other)), (json!("up_to_date"), json!("never_computed")));
    assert!(Arc::ptr_eq(&s.routing_paths.running().unwrap(), &busy), "the one under way is left alone");
}

/// A toolpath's body source follows its body renamed, as SolidCraft's own records that name a body
/// do, and stays up to date: the body is the same. A new body given the old name is not taken in
/// its place, and undo puts the old name back.
#[test]
fn a_body_source_follows_its_body_renamed() {
    let mut s = block_session();
    let id = run(&mut s, "routing.toolpath.finishing_3d", json!({"tool": "Ball", "sources": block(), "resolution": 0.5}))["toolpath"]["id"].clone();
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let state = |s: &mut Session| {
        let listed = run(s, "routing.list", json!({}));
        listed["toolpaths"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap()["state"].clone()
    };
    assert_eq!(state(&mut s), json!("up_to_date"));
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Plinth"}));
    let source = |s: &Session| s.doc.routing.as_ref().unwrap().job.toolpaths[0].sources[0].clone();
    assert_eq!(
        source(&s),
        solidcraft_engine::feature_routing::SourceRef::Body { name: "Plinth".into(), seen_pieces: vec![], picked_as: Some("Block".into()) }
    );
    assert_eq!(state(&mut s), json!("up_to_date"), "the same body, renamed");
    // Another body given the old name: the toolpath still cuts the plinth.
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "Block"}));
    assert!(matches!(source(&s), solidcraft_engine::feature_routing::SourceRef::Body { name, .. } if name == "Plinth"));
    assert_eq!(state(&mut s), json!("up_to_date"));
    // Undone, both steps: the source names the block again, as it was picked.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(source(&s), solidcraft_engine::feature_routing::SourceRef::Body { name: "Block".into(), seen_pieces: vec![], picked_as: None });
    assert_eq!(state(&mut s), json!("up_to_date"));
}

/// The Job Setup places the model in the material: a 10 mm block in 25 mm material 5 mm off
/// the bed sits 10 mm down, and the whole cut goes with it. The toolpath is out of date once the
/// setup changes, and computes again from the new one.
#[test]
fn the_job_setup_lowers_the_3d_cut() {
    let mut s = block_session();
    let made = run(&mut s, "routing.toolpath.finishing_3d", json!({"tool": "Ball", "sources": block(), "resolution": 0.5}));
    let id = made["toolpath"]["id"].clone();
    run(&mut s, "routing.job_setup", json!({"thickness": 25.0}));
    run(&mut s, "routing.machine_setup", json!({"model_position": "gap_below", "model_gap": 5.0}));
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": id}));
    let (_, _, _, _, lo, hi) = extents(&paths["ops"][0]);
    assert!((hi + 10.0).abs() < 0.02 && (lo + 20.0).abs() < 0.02, "10 mm down: {hi} to {lo}");
}

/// A 3D toolpath cuts one body, and only a 3D toolpath cuts a body; a body that is gone is
/// refused by name. Each refusal leaves the design as it was.
#[test]
fn a_3d_toolpath_cuts_one_body_and_only_it_does() {
    let mut s = block_session();
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Field"}));
    let sketch = made["sketch"].as_u64().expect("a sketch");
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = serde_json::to_string(&*s.doc).expect("the design serializes");
    for (cmd, p) in [
        ("routing.toolpath.roughing_3d", json!({"tool": "Flat", "sources": all_profiles(sketch)})),
        ("routing.toolpath.roughing_3d", json!({"tool": "Flat", "sources": [{"type": "body", "name": "Block"}, {"type": "body", "name": "Block"}]})),
        ("routing.toolpath.finishing_3d", json!({"tool": "Ball", "sources": [{"type": "body", "name": "Nothing"}]})),
        ("routing.toolpath.profile", json!({"tool": "Flat", "sources": block(), "depth": 1.0})),
    ] {
        refuse(&mut s, cmd, p);
        assert_eq!(serde_json::to_string(&*s.doc).expect("the design serializes"), before, "{cmd} changed the design");
    }
}

/// Hostile parameters for the 3D toolpaths: refused, never a panic, the design unchanged.
#[test]
fn hostile_3d_params_never_panic() {
    let mut s = block_session();
    for (cmd, tool) in [("routing.toolpath.roughing_3d", "Flat"), ("routing.toolpath.finishing_3d", "Ball")] {
        let before = serde_json::to_string(&*s.doc).expect("the design serializes");
        for bad in [
            json!({"allowance": -1.0}),
            json!({"allowance": "lots"}),
            json!({"scale": 0.0}),
            json!({"z_scale": -2.0}),
            json!({"scale": 1e300}),
            json!({"top_offset": "deep"}),
            json!({"resolution": -0.5}),
            json!({"resolution": 1e-300}),
            json!({"depth": 2.0}),
            json!({"direction": "diagonal"}),
            json!({"ramp_angle_deg": 95.0}),
            json!({"tolerance": -1.0}),
        ] {
            let mut p = json!({"tool": tool, "sources": block()});
            for (k, v) in bad.as_object().expect("an object") {
                p[k] = v.clone();
            }
            let made = s.execute(cmd, &p);
            if made.is_ok() {
                // Taken (a field the other 3D kind has, in range): undone, so each value starts
                // from the same design.
                s.execute("edit.undo", &json!({})).expect("undo");
            }
            assert_eq!(serde_json::to_string(&*s.doc).expect("the design serializes"), before, "{cmd} {bad}");
        }
    }
}

/// The half-black picture's PNG bytes: 40 × 20 pixels, its left half black and its right half
/// white.
fn half_black_png() -> Vec<u8> {
    let img = image::RgbaImage::from_fn(40, 20, |x, _| if x < 20 { image::Rgba([0, 0, 0, 255]) } else { image::Rgba([255, 255, 255, 255]) });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// The half-black picture as a PNG file for `canvas.insert`.
fn half_black() -> String {
    crate::tests::image_file(&half_black_png())
}

/// The block session with the half-black picture as a canvas and a 60° V-bit; the canvas's id
/// comes back with it.
fn picture_session() -> (Session, u64) {
    let mut s = block_session();
    run(&mut s, "routing.tool.add", json!({"name": "V", "kind": "v_bit", "diameter": 12.0, "angle_deg": 60.0, "pass_depth": 10.0}));
    let placed = run(&mut s, "canvas.insert", json!({"path": half_black(), "plane": "XY", "width": 40, "name": "Picture"}));
    let id = placed["canvas"].as_u64().unwrap_or_else(|| panic!("canvas.insert gives the canvas's id: {placed}"));
    (s, id)
}

fn picture(id: u64) -> Value {
    json!([{"type": "canvas", "canvas": id}])
}

/// The picture as a 3 mm relief, 40 mm wide at the origin (so 20 mm tall): the ball finishes the
/// white half at the material top and the black half 3 mm down, the stock round it at the
/// relief's floor; roughing clears the black half in levels and leaves the white half uncut.
/// Regeneration computes it on its worker from the same picture.
#[test]
fn an_image_relief_carves_black_deep_and_leaves_white_at_the_top() {
    let (mut s, id) = picture_session();
    let image = json!({"width": 40, "x": 0, "y": 0, "depth": 3});
    let op =
        computed_op(&mut s, "routing.toolpath.finishing_3d", json!({"tool": "Ball", "sources": picture(id), "image": image, "resolution": 0.25}));
    let (_, _, _, _, lo, hi) = extents(&op);
    assert!(hi.abs() < 0.02, "white is the material top: {hi}");
    assert!((lo + 3.0).abs() < 0.02, "black is the relief's depth down: {lo}");
    let points = cut_points(&op);
    let inside = |p: &[f64; 3], x0: f64, x1: f64| (x0..=x1).contains(&p[0]) && (4.0..16.0).contains(&p[1]);
    // The lines are simplified, so a flat stretch is one segment, from the picture's edge to the
    // step between the halves. The step is the ball's way up: white reaches a pixel into black (the
    // relief keeps the brightest pixel within reach, so thin ridges stay) and the ball's edge meets
    // it first.
    let white: Vec<f64> = points.iter().filter(|p| inside(p, 18.7, 40.0)).map(|p| p[2]).collect();
    let black: Vec<f64> = points.iter().filter(|p| inside(p, 0.0, 17.0)).map(|p| p[2]).collect();
    assert!(!white.is_empty() && white.iter().all(|z| z.abs() < 0.02), "the white half at the top: {white:?}");
    assert!(!black.is_empty() && black.iter().all(|z| (z + 3.0).abs() < 0.02), "the black half 3 mm down: {black:?}");

    let op = computed_op(&mut s, "routing.toolpath.roughing_3d", json!({"tool": "Flat", "sources": picture(id), "image": image, "resolution": 0.25}));
    let points = cut_points(&op);
    let lowest = points.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    assert!((-3.0 - 1e-6..-2.0).contains(&lowest), "levels down to the relief's floor, its allowance kept: {lowest}");
    assert!(points.iter().filter(|p| inside(p, 24.0, 38.0)).all(|p| p[2] > -0.01), "the white half is left uncut");

    let r = run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(r["adopted"].as_array().map(Vec::len), Some(2), "both computed on the worker: {r}");
    assert!(r["failed"].as_array().is_some_and(Vec::is_empty), "{r}");
}

/// Photo V-carve cuts one groove a millimetre, each as deep as the picture is dark: 20 grooves
/// across the 20 mm picture, 1.5 mm deep over the black half, lifting over the white half.
#[test]
fn photo_vcarve_grooves_follow_the_dark() {
    let (mut s, id) = picture_session();
    let op = computed_op(
        &mut s,
        "routing.toolpath.photo_vcarve",
        json!({"tool": "V", "sources": picture(id), "width": 40, "line_spacing": 1.0, "max_depth": 1.5}),
    );
    let points = cut_points(&op);
    let lowest = points.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    assert!((lowest + 1.5).abs() < 1e-6, "black carves the full depth: {lowest}");
    let mut grooves: Vec<i64> = points.iter().filter(|p| p[2] < -1.4).map(|p| (p[1] * 1000.0).round() as i64).collect();
    grooves.sort_unstable();
    grooves.dedup();
    assert_eq!(grooves.len(), 20, "one groove a millimetre: {grooves:?}");
    assert!(points.iter().filter(|p| p[0] > 22.0).all(|p| p[2] > -0.01), "nothing cut over the white half");
}

/// A laser burns the picture's black half in a line a millimetre at the toolpath's own power, passing
/// the white half by, and the exported program never moves Z. It is computed on the worker, listed up
/// to date, cut again in copies and kept through an update of one field.
#[test]
fn a_laser_picture_burns_the_dark() {
    let (mut s, id) = picture_session();
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 60.0, "thickness": 3.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 3000.0, "power_pct": 80.0, "passes": 3}));
    let cmd = "routing.toolpath.laser_picture";
    let made =
        run(&mut s, cmd, json!({"tool": "Diode", "sources": picture(id), "width": 40, "x": 5, "y": 5, "line_spacing": 1.0, "power_pct": 50.0}));
    assert_eq!(made["toolpath"]["name"], "Laser Picture 1");
    let key = made["toolpath"]["id"].clone();
    let shown = run(&mut s, "routing.toolpath.paths", json!({"toolpath": key.to_string()}));
    assert_eq!(shown["ops"][0]["passes"].as_array().map(Vec::len), Some(20), "a line a millimetre");
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(run(&mut s, "routing.list", json!({}))["toolpaths"][0]["state"], "up_to_date");

    let program = |s: &mut Session| run(s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    let plain = program(&mut s);
    assert!(!plain.lines().any(|l| l.starts_with('G') && l.contains(" Z")), "no Z");
    // Half of 1000 on the black half's 20 lines; the runs beside them are off.
    assert_eq!(plain.lines().filter(|l| l.ends_with(" S500")).count(), 20, "{plain}");
    let lit: Vec<[f64; 3]> = g1_points(&plain);
    assert!(lit.iter().all(|p| p[0] < 5.0 + 23.0), "the white half is passed by");

    // One field changes alone; dots keep the power.
    let dots = run(&mut s, cmd, json!({"id": key, "shading": "dots", "copies": {"columns": 1, "rows": 2, "spacing_y": 22.0}}));
    assert_eq!((&dots["toolpath"]["kind"]["shading"], &dots["toolpath"]["kind"]["power_pct"]), (&json!("dots"), &json!(50.0)));
    assert_eq!(program(&mut s).lines().filter(|l| l.ends_with(" S500")).count(), 40, "both copies have their power");

    // Not a laser, too fine, too much power, a lowest above it, or no picture.
    for (bad, why) in [
        (json!({"tool": "V"}), "Laser"),
        (json!({"line_spacing": 0.01}), "0.02"),
        (json!({"shading": "grayscale", "min_power_pct": 60.0}), "lowest power"),
        (json!({"overscan": 500.0}), "overscan"),
    ] {
        let mut p = json!({"id": key});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        let said = refuse(&mut s, cmd, p);
        assert!(said.contains(why), "{said}");
    }
}

/// Photo V-carve's grooves at an angle, cross-hatched, and alongside a drawn line given beside the
/// canvas, through the command.
#[test]
fn photo_vcarve_grooves_at_an_angle_cross_hatched_or_along_a_drawn_line() {
    let (mut s, id) = picture_session();
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Guide"}));
    let sketch = made["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[5.0, 10.0], [35.0, 10.0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let seen = run(&mut s, "sketch.inspect", json!({"sketch": sketch}));
    let curve = seen["curves"][0]["id"].clone();
    let photo = |extra: Value| {
        let mut p = json!({"tool": "V", "sources": picture(id), "width": 40, "line_spacing": 1.0, "max_depth": 1.5});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let deep = |op: &Value| cut_points(op).into_iter().filter(|p| p[2] < -1.4).collect::<Vec<_>>();
    // At 90 degrees: the grooves run along Y, one a millimetre across the black half.
    let op = computed_op(&mut s, "routing.toolpath.photo_vcarve", photo(json!({"direction": "angle", "line_angle_deg": 90.0, "name": "Up"})));
    let mut xs: Vec<i64> = deep(&op).iter().map(|p| (p[0] * 1000.0).round() as i64).collect();
    xs.sort_unstable();
    xs.dedup();
    assert!((18..=21).contains(&xs.len()), "a groove a millimetre along Y over the black half: {xs:?}");
    // Cross-hatched along X: the 20 grooves along X and the ones along Y both cut.
    let plain = cut_points(&computed_op(&mut s, "routing.toolpath.photo_vcarve", photo(json!({"name": "Plain"})))).len();
    let hatched = cut_points(&computed_op(&mut s, "routing.toolpath.photo_vcarve", photo(json!({"cross_hatch": true, "name": "Hatched"})))).len();
    assert!(hatched > plain, "{hatched} > {plain}");
    // Alongside the line at y = 10: grooves along X, a whole millimetre off it.
    let mut follow = photo(json!({"direction": "follow", "name": "Along"}));
    follow["sources"] = json!([{"type": "canvas", "canvas": id}, {"type": "curves", "sketch": sketch, "curves": [curve]}]);
    let op = computed_op(&mut s, "routing.toolpath.photo_vcarve", follow.clone());
    let points = deep(&op);
    assert!(!points.is_empty());
    for p in &points {
        let off = p[1] - 10.0;
        assert!((off - off.round()).abs() < 1e-6, "a whole millimetre off the line: {p:?}");
    }
    // Following with no line, or cross-hatched, is refused.
    assert!(s.execute("routing.toolpath.photo_vcarve", &photo(json!({"direction": "follow"}))).is_err());
    let mut both = follow;
    both["cross_hatch"] = json!(true);
    both["name"] = json!("Both");
    let made = run(&mut s, "routing.toolpath.photo_vcarve", both);
    let computed = s.execute("routing.toolpath.paths", &json!({"toolpath": made["toolpath"]["id"]}));
    assert!(computed.is_err() || computed.unwrap()["ops"].as_array().is_none_or(Vec::is_empty), "following cross-hatched cuts nothing");
}

/// A canvas stretched apart from its picture's shape is cut as it shows: Photo V-carve's grooves
/// span the canvas's shown height, not the picture's own proportions — the picture's rows follow
/// the canvas — and the cut leaves the canvas's entered sizes as the user set them.
#[test]
fn a_stretched_canvas_is_cut_as_it_shows() {
    let (mut s, id) = picture_session();
    let photo = json!({"tool": "V", "sources": picture(id), "width": 40, "line_spacing": 1.0, "max_depth": 1.5});
    let deep_rows = |op: &Value| {
        let mut grooves: Vec<i64> = cut_points(op).iter().filter(|p| p[2] < -1.4).map(|p| (p[1] * 1000.0).round() as i64).collect();
        grooves.sort_unstable();
        grooves.dedup();
        grooves.len()
    };
    // Unstretched, the cut is the picture's own shape: 20 mm tall, so 20 grooves, one per
    // millimetre.
    let op = computed_op(&mut s, "routing.toolpath.photo_vcarve", photo.clone());
    assert_eq!(deep_rows(&op), 20, "the picture's own proportions until the canvas is stretched");
    // The canvas stretched to 40 x 80: the cut follows it, 80 grooves over the 80 mm it shows.
    run(&mut s, "canvas.edit", json!({"canvas": id, "height": 80}));
    let canvases = serde_json::to_string(&s.doc.canvases).expect("the canvases serialize");
    let op = computed_op(&mut s, "routing.toolpath.photo_vcarve", photo);
    assert_eq!(deep_rows(&op), 80, "the canvas's shown height, not the picture's own shape");
    assert_eq!(
        serde_json::to_string(&s.doc.canvases).expect("the canvases serialize"),
        canvases,
        "the cut leaves the canvas's entered sizes as they are"
    );
}

/// The part's box holds a picture as it is cut: at its own shape, stretched, or in a sketch's
/// frame, whatever height the canvas had before it followed one.
#[test]
fn the_parts_box_holds_a_picture_as_it_is_cut() {
    let (mut s, id) = picture_session();
    let cut = json!({"tool": "V", "sources": picture(id), "width": 40, "x": 500, "y": 0, "line_spacing": 1.0, "max_depth": 1.5});
    run(&mut s, "routing.toolpath.photo_vcarve", cut);
    let size = |s: &mut Session| {
        let r = run(s, "routing.job_setup", json!({"thickness": 18.0}));
        ["x", "width", "height"].map(|k| (r["job"][k].as_f64().unwrap() * 1e6).round() / 1e6)
    };
    assert_eq!(size(&mut s), [500.0, 40.0, 20.0], "the picture's own shape");
    run(&mut s, "canvas.edit", json!({"canvas": id, "height": 80}));
    assert_eq!(size(&mut s), [500.0, 40.0, 80.0], "stretched");
    // A frame 10 wide and 30 tall, which the canvas's own 40 x 80 says nothing of.
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0.0, 0.0], "p1": [10.0, 30.0]}));
    run(&mut s, "sketch.finish", json!({}));
    let corner = |k: &str| r["corners"][k].as_str().unwrap().to_string();
    let anchor = solidcraft_doc::canvas::CanvasAnchor {
        sketch: sketch["sketch"].as_u64().or(sketch["id"].as_u64()).or(sketch["feature"].as_u64()).unwrap(),
        bottom_left: corner("bottom_left"),
        bottom_right: corner("bottom_right"),
        top_left: Some(corner("top_left")),
    };
    s.doc_mut().canvases.iter_mut().for_each(|c| c.anchor = Some(anchor.clone()));
    assert_eq!(size(&mut s), [500.0, 40.0, 120.0], "in a frame");
}

/// A canvas with a random id (#1017's stage 4 makes canvas ids random) is picked and cut the
/// same way a numbered one is: the toolpath's source holds the id's 26 characters, and the
/// picture computes from it.
#[test]
fn a_random_id_canvas_is_picked_and_cut() {
    let (mut s, _id) = picture_session();
    let id = solidcraft_doc::ids::ObjectId::from_random_bits(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
    let chars = id.encode();
    s.doc_mut().canvases.push(solidcraft_doc::canvas::Canvas {
        id,
        name: "Random Picture".into(),
        format: "png".into(),
        data: half_black_png().into(),
        pixels: [40, 20],
        orientation: 1,
        plane: solidcraft_doc::PlaneRef::Origin { name: "XY".into() },
        center: cad_values::Vec2::new(0.0, 0.0),
        width: 40.0,
        height: None,
        angle: 0.0,
        opacity: 1.0,
        flip: false,
        visible: true,
        locked: false,
        component: 0,
        anchor: None,
    });
    let op = computed_op(
        &mut s,
        "routing.toolpath.photo_vcarve",
        json!({"tool": "V", "sources": [{"type": "canvas", "canvas": chars}], "width": 40, "line_spacing": 1.0, "max_depth": 1.5}),
    );
    let points = cut_points(&op);
    let lowest = points.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    assert!((lowest + 1.5).abs() < 1e-6, "the random-id picture carves the full depth: {lowest}");
}

/// The two spellings of one id are one source: a numbered id's 26 characters name the same canvas
/// the number names, and the toolpath holds the number the picture listings hold it as, so an edit
/// of the toolpath opens on the picture.
#[test]
fn a_numbered_id_in_characters_is_the_number_the_listings_hold() {
    let (mut s, id) = picture_session();
    let chars = solidcraft_doc::ids::ObjectId::numbered(id).encode();
    computed_op(
        &mut s,
        "routing.toolpath.photo_vcarve",
        json!({"tool": "V", "sources": [{"type": "canvas", "canvas": chars}], "width": 40, "line_spacing": 1.0, "max_depth": 1.5}),
    );
    let held = s.doc.routing.as_ref().unwrap().job.toolpaths[0].sources.clone();
    assert!(matches!(&held[..], [SourceRef::Canvas { canvas: c }] if *c == CanvasId::Numbered(id)), "the characters hold as the number: {held:?}");
}

/// An image toolpath cuts one canvas, and only an image toolpath cuts one; a placement is for a
/// picture, not a body; a canvas deleted afterwards makes the toolpath need its source again.
#[test]
fn an_image_toolpath_cuts_one_canvas_and_only_it_does() {
    let (mut s, id) = picture_session();
    let refused =
        |s: &mut Session, cmd: &str, p: Value| s.execute(cmd, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{cmd} {p} is refused"));
    let why = refused(&mut s, "routing.toolpath.photo_vcarve", json!({"tool": "V", "sources": block()}));
    assert!(why.contains("`canvas` source"), "{why}");
    let why = refused(&mut s, "routing.toolpath.profile", json!({"tool": "Flat", "sources": picture(id)}));
    assert!(why.contains("canvas"), "{why}");
    let why = refused(&mut s, "routing.toolpath.roughing_3d", json!({"tool": "Flat", "sources": block(), "image": {"depth": 2}}));
    assert!(why.contains("`image`"), "{why}");
    let why = refused(&mut s, "routing.toolpath.photo_vcarve", json!({"tool": "V", "sources": picture(id + 1000)}));
    assert!(why.contains(&format!("canvas {}", id + 1000)), "{why}");
    let why = refused(
        &mut s,
        "routing.toolpath.finishing_3d",
        json!({"tool": "Ball", "sources": [{"type": "canvas", "canvas": id}, {"type": "body", "name": "Block"}]}),
    );
    assert!(why.contains("one `canvas` source"), "{why}");

    // A 3D toolpath moved from its picture to a body drops the picture and cuts the body.
    let made = run(&mut s, "routing.toolpath.finishing_3d", json!({"tool": "Ball", "sources": picture(id), "resolution": 0.5}));
    let tp = made["toolpath"]["id"].clone();
    run(&mut s, "routing.toolpath.finishing_3d", json!({"id": tp, "sources": block()}));
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": tp}));
    let (x0, x1, ..) = extents(&paths["ops"][0]);
    assert!(x0 < 0.0 && x1 > 40.0, "the block's raster: {x0}..{x1}");

    let photo = run(&mut s, "routing.toolpath.photo_vcarve", json!({"tool": "V", "sources": picture(id)}));
    run(&mut s, "canvas.delete", json!({"canvas": id}));
    let why = refused(&mut s, "routing.toolpath.paths", json!({"toolpath": photo["toolpath"]["id"]}));
    assert!(why.contains(&format!("canvas {id}")) && why.contains("gone"), "{why}");
}

#[test]
fn hostile_image_params_never_panic() {
    let (mut s, id) = picture_session();
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1}));
    // A misspelled field is refused by name, not dropped.
    for cmd in ["routing.toolpath.roughing_3d", "routing.toolpath.finishing_3d"] {
        let said = refuse(&mut s, cmd, json!({"tool": "Ball", "sources": picture(id), "image": {"widht": 10}}));
        assert!(said.contains("widht"), "{said}");
    }
    for (cmd, tool, bad) in [
        ("routing.toolpath.roughing_3d", "Flat", json!({"image": {"width": 0}})),
        ("routing.toolpath.roughing_3d", "Flat", json!({"image": {"width": -5}})),
        ("routing.toolpath.roughing_3d", "Flat", json!({"image": {"depth": 0}})),
        ("routing.toolpath.roughing_3d", "Flat", json!({"image": {"depth": 1e9}})),
        ("routing.toolpath.roughing_3d", "Flat", json!({"image": {"x": 1e308, "width": 1e308}})),
        ("routing.toolpath.roughing_3d", "Flat", json!({"image": {"widht": 10}})),
        ("routing.toolpath.roughing_3d", "Flat", json!({"image": "big"})),
        ("routing.toolpath.finishing_3d", "Ball", json!({"image": {"invert": "yes"}})),
        ("routing.toolpath.finishing_3d", "Ball", json!({"image": null})),
        ("routing.toolpath.finishing_3d", "Ball", json!({"top_offset": -1.0})),
        ("routing.toolpath.photo_vcarve", "V", json!({"line_spacing": 0.0})),
        ("routing.toolpath.photo_vcarve", "V", json!({"line_spacing": 1e-9})),
        ("routing.toolpath.photo_vcarve", "V", json!({"min_depth": 5.0, "max_depth": 1.0})),
        ("routing.toolpath.photo_vcarve", "V", json!({"lift_length": "far"})),
        ("routing.toolpath.photo_vcarve", "V", json!({"direction": "z"})),
        ("routing.toolpath.photo_vcarve", "V", json!({"width": 1e308})),
        ("routing.toolpath.photo_vcarve", "Flat", json!({})),
        ("routing.toolpath.laser_picture", "Diode", json!({"width": 1e308})),
        ("routing.toolpath.laser_picture", "Diode", json!({"line_spacing": 1e-300})),
        ("routing.toolpath.laser_picture", "Diode", json!({"line_angle_deg": 1e300})),
        ("routing.toolpath.laser_picture", "Diode", json!({"overscan": -1.0})),
        ("routing.toolpath.laser_picture", "Diode", json!({"shading": "gray"})),
        ("routing.toolpath.laser_picture", "Diode", json!({"power_pct": 1e-300, "min_power_pct": 1e-300})),
        ("routing.toolpath.laser_picture", "Diode", json!({"feed": "fast"})),
        ("routing.toolpath.laser_picture", "Flat", json!({})),
    ] {
        let before = serde_json::to_string(&*s.doc).expect("the design serializes");
        let mut p = json!({"tool": tool, "sources": picture(id)});
        for (k, v) in bad.as_object().expect("an object") {
            p[k] = v.clone();
        }
        // Taken: computing it answers or refuses, never panics; then undone.
        if let Ok(made) = s.execute(cmd, &p) {
            let _ = s.execute("routing.toolpath.paths", &json!({"toolpath": made["toolpath"]["id"]}));
            s.execute("edit.undo", &json!({})).expect("undo");
        }
        assert_eq!(serde_json::to_string(&*s.doc).expect("the design serializes"), before, "{cmd} {bad}");
    }
}

/// A double-sided 100 × 50 × 18 sheet (turned end over end): a Bit and a thread mill, a 40 × 10
/// rectangle at (10, 10) and a Ø10 hole at (75, 25).
fn two_sided_session() -> (Session, u64, u64) {
    let mut s = crate::session();
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "job_type": "double_sided"}));
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
    run(&mut s, "routing.tool.add", json!({"name": "TM", "kind": "thread_mill", "diameter": 4.0}));
    let part = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    let hole = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [75, 25], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    (s, part, hole)
}

/// Twice the signed area the cut's XY points sweep (the shoelace sum): positive when the cut
/// goes anticlockwise seen from above the face being cut.
fn turning(points: &[[f64; 3]]) -> f64 {
    points.windows(2).map(|w| w[0][0] * w[1][1] - w[1][0] * w[0][1]).sum()
}

/// The export session's profile toolpath's id.
fn outline_id(s: &mut Session) -> Value {
    let list = run(s, "routing.list", json!({}));
    list["toolpaths"].as_array().and_then(|t| t.iter().find(|t| t["name"] == "Outline")).map(|t| t["id"].clone()).expect("the Outline toolpath")
}

/// The arc words a program cuts with, in order: G2 (clockwise) or G3 (anticlockwise).
fn arc_words(gcode: &str) -> Vec<&str> {
    gcode.lines().filter_map(|l| l.split_whitespace().next()).filter(|w| matches!(*w, "G2" | "G02" | "G3" | "G03")).collect()
}

/// The G-code of the exported file whose name, after the design's ("Untitled - "), starts with `prefix`.
fn file_gcode(r: &Value, prefix: &str) -> String {
    let files = r["files"].as_array().unwrap_or_else(|| panic!("files: {r}"));
    let f = files
        .iter()
        .find(|f| f["name"].as_str().is_some_and(|n| n.strip_prefix("Untitled - ").is_some_and(|n| n.starts_with(prefix))))
        .unwrap_or_else(|| panic!("no {prefix} file: {r}"));
    f["gcode"].as_str().unwrap().to_string()
}

/// The same outside profile on side 1 and on side 2: side 2 shows where it was drawn, and is
/// cut where the machine sees it once the sheet is turned end over end — Y mirrored about the
/// sheet's middle (25), X kept — going round the same way as side 1's, so a climb cut stays
/// climb on the turned sheet. A thread milled on side 2 keeps its hand the same way.
#[test]
fn a_side_2_toolpath_is_cut_turned_over_and_keeps_its_direction() {
    let (mut s, part, hole) = two_sided_session();
    let profile = |side: u8, name: &str| json!({"name": name, "tool": "Bit", "sources": all_profiles(part), "depth": 3.0, "ramp_angle_deg": 0.0, "material_side": side});
    let top = run(&mut s, "routing.toolpath.profile", profile(1, "Top"));
    let bottom = run(&mut s, "routing.toolpath.profile", profile(2, "Bottom"));
    assert_eq!(bottom["toolpath"]["material_side"], 2, "{bottom}");
    let shown = |s: &mut Session, made: &Value| {
        let paths = run(s, "routing.toolpath.paths", json!({"toolpath": made["toolpath"]["id"]}));
        extents(&paths["ops"][0])
    };
    let (a, b) = (shown(&mut s, &top), shown(&mut s, &bottom));
    assert!([a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3].iter().all(|d| d.abs() < 1e-9), "side 2 is shown where it was drawn: {a:?} vs {b:?}");

    let r = run(&mut s, "routing.export_gcode", json!({}));
    let one: Vec<[f64; 3]> = g1_points(&file_gcode(&r, "side 1 - ")).into_iter().filter(|p| p[2] < -2.9).collect();
    let two: Vec<[f64; 3]> = g1_points(&file_gcode(&r, "side 2 - ")).into_iter().filter(|p| p[2] < -2.9).collect();
    let span = |pts: &[[f64; 3]], i: usize| pts.iter().map(|p| p[i]).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let r_tool = 3.175 / 2.0;
    let ((y0, y1), (v0, v1)) = (span(&one, 1), span(&two, 1));
    assert!((y0 - (10.0 - r_tool)).abs() < 1e-3 && (y1 - (20.0 + r_tool)).abs() < 1e-3, "side 1 as drawn: {y0}..{y1}");
    assert!((v0 - (30.0 - r_tool)).abs() < 1e-3 && (v1 - (40.0 + r_tool)).abs() < 1e-3, "side 2 mirrored about Y 25: {v0}..{v1}");
    assert_eq!(span(&one, 0), span(&two, 0), "X kept");
    let (t1, t2) = (turning(&one), turning(&two));
    assert!(t1.abs() > 1.0 && t1.signum() == t2.signum(), "both sides go round the same way: {t1} and {t2}");

    // A thread: side 2's helix turns the same way as side 1's on the machine, so it is the
    // same hand.
    let mut s = two_sided_session().0;
    let thread = |side: u8, name: &str| json!({"name": name, "tool": "TM", "sources": all_profiles(hole), "pitch": 1.0, "length": 3.0, "radial_passes": 1, "material_side": side});
    run(&mut s, "routing.toolpath.thread_mill", thread(1, "Thread up"));
    run(&mut s, "routing.toolpath.thread_mill", thread(2, "Thread down"));
    let r = run(&mut s, "routing.export_gcode", json!({}));
    let (g1, g2) = (file_gcode(&r, "side 1 - "), file_gcode(&r, "side 2 - "));
    let (one, two) = (g1_points(&g1), g1_points(&g2));
    // The hole's centre is on the line the sheet turns about (Y 25): the same place on both
    // sides, so only the hand can tell them apart.
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
    assert!(near(span(&one, 1), span(&two, 1)) && near(span(&one, 0), span(&two, 0)), "the same hole");
    // The helix is written as arcs: the same arc words, so the same way round, at the same
    // depths: the same hand.
    let (a1, a2) = (arc_words(&g1), arc_words(&g2));
    assert!(!a1.is_empty() && a1 == a2, "the same hand: {a1:?} and {a2:?}");
}

/// The side is checked as it is written, shown in the list, an input of the fingerprint, and a
/// side-2 toolpath is refused by an export that has only side 1.
#[test]
fn a_toolpaths_side_is_one_or_two_and_needs_a_double_sided_job() {
    let (mut s, part, _) = two_sided_session();
    for bad in [json!(0), json!(3), json!("two"), json!(1.5), json!(-1)] {
        refuse(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(part), "material_side": bad}));
    }
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(part), "depth": 3.0}));
    assert_eq!(made["toolpath"]["material_side"], 1, "side 1 unless put on side 2");
    let id = made["toolpath"]["id"].clone();
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let state = |s: &mut Session| run(s, "routing.list", json!({}))["toolpaths"][0]["state"].clone();
    assert_eq!(state(&mut s), "up_to_date");
    run(&mut s, "routing.toolpath.profile", json!({"id": id, "material_side": 2}));
    assert_eq!(state(&mut s), "stale", "moved to side 2: computed again, turned over");
    // An update that does not name the side keeps it, and a toolpath turned off stays off.
    run(&mut s, "routing.toolpath.enable", json!({"toolpath": id, "enabled": false}));
    let saved = |s: &Session| serde_json::to_value(&s.doc.routing.as_ref().expect("a routing job").job.toolpaths[0]).expect("a toolpath saves");
    let before = saved(&s);
    let kept = run(&mut s, "routing.toolpath.profile", json!({"id": id, "depth": 4.0}));
    assert_eq!((kept["toolpath"]["material_side"].clone(), kept["toolpath"]["enabled"].clone()), (json!(2), json!(false)));
    // Only the depth changed in what the design saves, and the toolpath stays out of the export.
    let mut expected = before;
    expected["depth"] = json!(4.0);
    assert_eq!(saved(&s), expected);
    let why = s.execute("routing.export_gcode", &json!({})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(why.contains("every toolpath is off"), "{why}");
    run(&mut s, "routing.toolpath.enable", json!({"toolpath": id, "enabled": true}));
    run(&mut s, "routing.job_setup", json!({"job_type": "single_sided"}));
    let why = s.execute("routing.export_gcode", &json!({})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(why.contains("cuts side 2"), "{why}");
}

/// A Bit and a 40 × 10 rectangle at the sketch's origin, on `plane`; and the outside profile of
/// it, 3 mm deep: its cut points (the moves at full depth).
fn profile_on(plane: Value) -> Result<Vec<[f64; 3]>, String> {
    let mut s = crate::session();
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": plane, "name": "Part"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 3.0, "ramp_angle_deg": 0.0}));
    let paths = s.execute("routing.toolpath.paths", &json!({"toolpath": made["toolpath"]["id"]})).map_err(|e| e.to_string())?;
    Ok(cut_points(&paths["ops"][0]).into_iter().filter(|p| p[2] < -2.9).collect())
}

/// A sketch is cut where it lies seen from above, on any plane parallel to the material's top:
/// raised and moved, it moves the cut and not its depth; facing down, the cut is its mirror image
/// and still goes round the way the drawn one does, so climb stays climb. A sketch on a side is
/// refused: a router cuts from above.
#[test]
fn a_sketch_is_cut_where_it_lies_seen_from_above() {
    let span = |pts: &[[f64; 3]], i: usize| pts.iter().map(|p| p[i]).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
    let r = 3.175 / 2.0;
    let flat = profile_on(json!("XY")).unwrap();
    assert!(near(span(&flat, 0), (-r, 40.0 + r)) && near(span(&flat, 1), (-r, 10.0 + r)), "{:?}", span(&flat, 1));

    // Raised 18 mm and moved to (100, 50): the same cut 100 right and 50 up, as deep.
    let moved = profile_on(json!({"origin": [100, 50, 18], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]})).unwrap();
    assert!(near(span(&moved, 0), (100.0 - r, 140.0 + r)) && near(span(&moved, 1), (50.0 - r, 60.0 + r)), "{:?}", span(&moved, 0));
    assert!(moved.iter().all(|p| (p[2] + 3.0).abs() < 1e-9), "the plane's height is not a depth");

    // Facing down (y along −Y): seen from above the rectangle lies at y −10..0, and the cut goes
    // round the same way as the one drawn facing up.
    let down = profile_on(json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, -1, 0]})).unwrap();
    assert!(near(span(&down, 1), (-10.0 - r, r)), "{:?}", span(&down, 1));
    let (t_flat, t_down) = (turning(&flat), turning(&down));
    assert!(t_flat.abs() > 1.0 && t_flat.signum() == t_down.signum(), "the same hand: {t_flat} and {t_down}");

    let why = profile_on(json!("XZ")).unwrap_err();
    assert!(why.contains("not parallel to the XY plane"), "{why}");
}

/// Every kind of toolpath takes copies: a new kind whose parameters leave them out is caught here.
#[test]
fn every_kind_of_toolpath_takes_copies() {
    let taken: Vec<_> = super::command_specs().iter().filter_map(|c| Some((c.id, c.contract?.allowed_keys()))).collect();
    let kinds: Vec<_> = taken.iter().filter(|(_, keys)| keys.contains("sources") && keys.contains("material_side")).collect();
    assert!(kinds.len() >= 15, "{} kinds found", kinds.len());
    let without: Vec<&str> = kinds.iter().filter(|(_, keys)| !keys.contains("copies")).map(|(id, _)| *id).collect();
    assert!(without.is_empty(), "no `copies`: {without:?}");
}

/// A toolpath's copies: made with it, changed a field at a time, taken away by 1 by 1; stale when
/// they change, in the exported file and in a template, and the part they make up is what the
/// material is fitted to.
#[test]
fn a_toolpath_cuts_copies_of_itself_in_a_grid() {
    let (mut s, part, _) = two_sided_session();
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let r = 3.175 / 2.0;
    let shown = |s: &mut Session| extents(&run(s, "routing.toolpath.paths", json!({"toolpath": "Bars"}))["ops"][0]);
    // The part is 40 by 10 mm from (10, 10); the sheet is 100 by 50.
    let made = run(
        &mut s,
        "routing.toolpath.profile",
        json!({"name": "Bars", "tool": "Bit", "sources": all_profiles(part), "depth": 3.0, "ramp_angle_deg": 0.0,
               "copies": {"columns": 2, "rows": 2, "spacing_x": 45.0, "spacing_y": 15.0}}),
    );
    assert_eq!(made["toolpath"]["copies"], json!({"columns": 2, "rows": 2, "spacing_x": 45.0, "spacing_y": 15.0}));
    let (x0, x1, y0, y1, ..) = shown(&mut s);
    assert!(near(x0, 10.0 - r) && near(x1, 95.0 + r) && near(y0, 10.0 - r) && near(y1, 35.0 + r), "{x0}..{x1}, {y0}..{y1}");
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(run(&mut s, "routing.list", json!({}))["toolpaths"][0]["state"], "up_to_date");

    // One field changes alone, and the toolpath is stale. On side 2 the copies are still shown where
    // they are seen from above.
    let id = made["toolpath"]["id"].clone();
    let fewer = run(&mut s, "routing.toolpath.profile", json!({"id": id, "copies": {"columns": 1}}));
    assert_eq!(fewer["toolpath"]["copies"], json!({"columns": 1, "rows": 2, "spacing_x": 45.0, "spacing_y": 15.0}));
    assert_eq!(fewer["toolpath"]["state"], "stale");
    let up = shown(&mut s);
    run(&mut s, "routing.toolpath.profile", json!({"id": id, "material_side": 2}));
    let down = shown(&mut s);
    assert!(near(up.1, 50.0 + r) && near(up.3, 35.0 + r));
    assert!(near(up.0, down.0) && near(up.1, down.1) && near(up.2, down.2) && near(up.3, down.3), "{up:?} and {down:?}");
    run(&mut s, "routing.toolpath.profile", json!({"id": id, "material_side": 1}));

    // The file cuts both: the plunges to the full depth are 15 mm apart.
    let files = run(&mut s, "routing.export_gcode", json!({}));
    let cut: Vec<f64> = g1_points(files["files"][0]["gcode"].as_str().unwrap()).iter().filter(|p| p[2] < -2.9).map(|p| p[1]).collect();
    let (lo, hi) = cut.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), y| (lo.min(*y), hi.max(*y)));
    assert!((lo - (10.0 - r)).abs() < 1e-3 && (hi - (35.0 + r)).abs() < 1e-3, "{lo}..{hi}");

    // A template keeps them.
    let template = run(&mut s, "routing.template.save", json!({}))["template"].clone();
    let loaded = run(&mut s, "routing.template.load", json!({"template": template, "sources": all_profiles(part)}));
    assert_eq!(loaded["toolpaths"][0]["copies"]["rows"], 2, "{loaded}");
    run(&mut s, "edit.undo", json!({}));

    // Refused, the design left as it was.
    for (copies, why) in [
        (json!({"columns": 0}), "at least 1"),
        (json!({"columns": 3, "spacing_x": 0.0}), "column spacing is 0"),
        (json!({"columns": 1001}), "copies, more than"),
        (json!({"cols": 2}), "cols"),
        (json!(2), "copies"),
    ] {
        let said = refuse(&mut s, "routing.toolpath.profile", json!({"id": id, "copies": copies}));
        assert!(said.contains(why), "{said}");
    }

    // A material that fits the part holds the copies too: X0 Y0 is their corner.
    let fitted = |s: &Session| {
        let r = s.doc.routing.as_ref().unwrap();
        let mut setup = r.setup.clone();
        setup.job.as_mut().unwrap().fit_to_part = Some(true);
        let model = s.model.state();
        let job = solidcraft_doc::routing_place::placed_setup(&model, &s.doc.canvases, &setup, &r.job, &s.hidden_body_names()).unwrap().job.unwrap();
        (job.x, job.y, job.width, job.height)
    };
    run(&mut s, "routing.toolpath.profile", json!({"id": id, "copies": {"columns": 2, "spacing_x": -45.0}}));
    assert_eq!(fitted(&s), (-35.0, 10.0, 85.0, 25.0));

    let one = run(&mut s, "routing.toolpath.profile", json!({"id": id, "copies": {"columns": 1, "rows": 1}}));
    assert_eq!(one["toolpath"]["copies"], Value::Null);
    assert_eq!(fitted(&s), (10.0, 10.0, 40.0, 10.0));
}

/// Duplicate copies a toolpath right after it, under the next free name of its kind: the same
/// kind, parameters, sources and side, turned on, up to date when the original's result is kept;
/// one undo removes it; a name given is checked as any other.
#[test]
fn duplicate_copies_a_toolpath_right_after_it() {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "job_type": "double_sided"}));
    let first = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 4.5, "material_side": 2}));
    run(&mut s, "routing.toolpath.pocket", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 2.0}));
    run(&mut s, "routing.toolpath.enable", json!({"toolpath": first["toolpath"]["id"], "enabled": false}));
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let before = s.doc.to_json();

    let copy = run(&mut s, "routing.toolpath.duplicate", json!({"toolpath": "Profile 1"}));
    let names = |s: &mut Session| -> Vec<String> {
        run(s, "routing.list", json!({}))["toolpaths"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(names(&mut s), ["Profile 1", "Profile 2", "Pocket 1"], "right after the original, the next free name of its kind");
    let t = &copy["toolpath"];
    assert_eq!((t["enabled"].clone(), t["material_side"].clone(), t["state"].clone()), (json!(true), json!(2), json!("up_to_date")), "{copy}");
    let id = t["id"].as_u64().unwrap();
    assert_ne!(Some(id), first["toolpath"]["id"].as_u64());
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": "Profile 2"}));
    let (.., z0, _) = extents(&paths["ops"][0]);
    assert!((z0 + 4.5).abs() < 1e-9, "the same depth: {z0}");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before, "one undo step");

    let named = run(&mut s, "routing.toolpath.duplicate", json!({"toolpath": "Pocket 1", "name": "Second pocket"}));
    assert_eq!(named["toolpath"]["name"], "Second pocket");
    for bad in [
        json!({"toolpath": "Pocket 1", "name": "profile 1"}),
        json!({"toolpath": "Pocket 1", "name": ""}),
        json!({"toolpath": "nothing"}),
        json!({}),
        json!({"toolpath": "Pocket 1", "extra": 1}),
        json!({"toolpath": 1.5}),
        json!({"toolpath": "Pocket 1", "name": 7}),
    ] {
        let before = s.doc.to_json();
        refuse(&mut s, "routing.toolpath.duplicate", bad);
        assert_eq!(s.doc.to_json(), before, "a refusal changes nothing");
    }
}

/// A rectangle drawn on a face-down plane at the same place as one drawn on XY cuts the same on
/// side 2: the sketch is placed where it lies seen from above, then turned over with the sheet, so
/// both programs are the same — the same Y mirrored about the sheet's middle, the same direction
/// round.
#[test]
fn a_face_down_sketch_on_side_2_cuts_as_the_same_drawing_on_xy() {
    let program = |plane: Value, p0: [f64; 2], p1: [f64; 2]| {
        let mut s = crate::session();
        run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "job_type": "double_sided"}));
        run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
        let sketch = run(&mut s, "sketch.create", json!({"plane": plane, "name": "Part"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "routing.toolpath.profile",
            json!({"name": "Bottom", "tool": "Bit", "sources": all_profiles(sketch), "depth": 3.0, "ramp_angle_deg": 0.0, "material_side": 2}),
        );
        let r = run(&mut s, "routing.export_gcode", json!({}));
        g1_points(&file_gcode(&r, "side 2 - "))
    };
    // On XY: x 10..50, y 10..20. Facing down (sketch y along world −Y): sketch y −20..−10 is world
    // y 10..20, the same rectangle.
    let flat = program(json!("XY"), [10.0, 10.0], [50.0, 20.0]);
    let down = program(json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, -1, 0]}), [10.0, -20.0], [50.0, -10.0]);
    let cuts = |pts: &[[f64; 3]]| pts.iter().filter(|p| p[2] < -2.9).copied().collect::<Vec<_>>();
    let (flat, down) = (cuts(&flat), cuts(&down));
    let span = |pts: &[[f64; 3]], i: usize| pts.iter().map(|p| p[i]).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let r = 3.175 / 2.0;
    let (y0, y1) = span(&down, 1);
    assert!((y0 - (30.0 - r)).abs() < 1e-3 && (y1 - (40.0 + r)).abs() < 1e-3, "turned over about Y 25: {y0}..{y1}");
    assert_eq!((span(&flat, 0), span(&flat, 1)), (span(&down, 0), span(&down, 1)), "the same place");
    let (t1, t2) = (turning(&flat), turning(&down));
    assert!(t1.abs() > 1.0 && t1.signum() == t2.signum(), "the same direction: {t1} and {t2}");
}

/// Every 2D kind starts its cut as far down as it is told, and is as much deeper for it.
#[test]
fn a_start_depth_takes_the_whole_cut_down() {
    let (mut s, _, rect, _) = shapes_session();
    run(&mut s, "routing.tool.add", json!({"name": "Flat6", "kind": "end_mill", "diameter": 6.0, "pass_depth": 2.0}));
    for (cmd, p) in [
        ("routing.toolpath.profile", json!({"tool": "Flat6", "depth": 2.0})),
        ("routing.toolpath.pocket", json!({"tool": "Flat6", "depth": 2.0})),
        ("routing.toolpath.quick_engrave", json!({"tool": "V90", "depth": 1.0})),
        ("routing.toolpath.vcarve", json!({"tool": "V90", "max_depth": 1.0})),
        ("routing.toolpath.chamfer", json!({"tool": "V90", "width": 1.0})),
    ] {
        let mut p = p;
        p["sources"] = all_profiles(rect);
        let made = run(&mut s, cmd, p);
        let id = made["toolpath"]["id"].as_u64().unwrap();
        let deepest = |s: &mut Session| run(s, "routing.toolpath.paths", json!({"toolpath": id}))["deepest"].as_f64().unwrap();
        let was = deepest(&mut s);
        run(&mut s, cmd, json!({"id": id, "start_depth": 1.25}));
        let now = deepest(&mut s);
        assert!((now - was - 1.25).abs() < 1e-9, "{cmd}: {was} to {now}");
        refuse(&mut s, cmd, json!({"id": id, "start_depth": -1.0}));
    }
}

/// The least distance from the tool's centre to any of `centres`, over everything an operation
/// cuts, and how many laps it makes.
fn clear_of(op: &Value, centres: &[[f64; 2]]) -> (f64, usize) {
    let passes = op["passes"].as_array().unwrap();
    let points = passes.iter().flat_map(|p| p["moves"].as_array().unwrap()).map(|m| [0, 1].map(|k| m["to"][k].as_f64().unwrap()));
    let far = |q: [f64; 2], c: &[f64; 2]| ((q[0] - c[0]) * (q[0] - c[0]) + (q[1] - c[1]) * (q[1] - c[1])).sqrt();
    let least = points.flat_map(|q| centres.iter().map(move |c| far(q, c))).fold(f64::INFINITY, f64::min);
    (least, passes.len())
}

/// The outside of a sketch whose lines cross: a new profile or laser cut goes once round the
/// joined outline of the regions picked, though the three areas of two overlapping circles are
/// bounded by the same two curves. One such area by its curves alone can't be told from the others,
/// and is refused; with the sides `routing.toolpath.select` gives, it is cut alone.
#[test]
fn a_profile_cuts_round_the_outside_of_touching_shapes() {
    const R: f64 = 1.5875;
    let circle = |x: i32| ("sketch.circle.center", json!({"center": [x, 0], "radius": 10}));
    let (mut s, sketch, profiles) = drawn_session(&[circle(0), circle(12)]);
    assert_eq!(profiles.len(), 3, "{profiles:?}");
    let picked = json!([{"type": "profiles", "sketch": sketch, "loops": profiles}]);
    let given = |sources: &Value, more: Value| {
        let mut p = json!({"tool": "Bit", "sources": sources, "depth": 3.0, "ramp_angle_deg": 0.0});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        p
    };
    for sources in [all_profiles(sketch), picked.clone()] {
        let op = computed_op(&mut s, "routing.toolpath.profile", given(&sources, json!({})));
        let (x0, x1, y0, y1, ..) = extents(&op);
        for (got, want) in [(x0, -10.0 - R), (x1, 22.0 + R), (y0, -10.0 - R), (y1, 10.0 + R)] {
            assert!((got - want).abs() < 0.02, "{got} for {want}");
        }
        let (least, laps) = clear_of(&op, &[[0.0, 0.0], [12.0, 0.0]]);
        assert!(least > 10.0 + R - 0.02 && laps == 1, "{least} from a centre, {laps} laps");
    }
    refuse(&mut s, "routing.toolpath.profile", given(&json!([{"type": "profiles", "sketch": sketch, "loops": [profiles[0]]}]), json!({})));

    // The circles cross at (6, 8) and (6, -8): the areas reach from x = -10, 2 and 6.
    let found = run(&mut s, "routing.toolpath.select", json!({"shapes": "closed"}));
    let (loops, sides) = (&found["sources"][0]["loops"], &found["sources"][0]["sides"]);
    let mut cut: Vec<[f64; 4]> = Vec::new();
    let mut digests = std::collections::BTreeSet::new();
    for k in 0..3 {
        let one = json!([{"type": "profiles", "sketch": sketch, "loops": [loops[k]], "sides": [sides[k]]}]);
        let op = computed_op(&mut s, "routing.toolpath.profile", given(&one, json!({})));
        let (x0, x1, y0, y1, ..) = extents(&op);
        cut.push([x0, x1, y0, y1]);
        let made = run(&mut s, "routing.list", json!({}))["toolpaths"].as_array().unwrap().last().unwrap()["id"].clone();
        run(&mut s, "routing.toolpath.regenerate", json!({"toolpath": made, "wait": true}));
        let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let last = saved["routing"]["job"]["toolpaths"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["sources"], one);
        digests.insert(last["inputs"].as_str().unwrap().to_string());
    }
    cut.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let want = [[-10.0, 6.0, -10.0, 10.0], [2.0, 10.0, -8.0, 8.0], [6.0, 22.0, -10.0, 10.0]];
    for (got, want) in cut.iter().zip(want) {
        for (k, (g, w)) in got.iter().zip(want).enumerate() {
            let w = if k % 2 == 0 { w - R } else { w + R };
            assert!((g - w).abs() < 0.02, "{got:?} for {want:?}");
        }
    }
    assert_eq!(digests.len(), 3, "each area has its own fingerprint: {digests:?}");

    run(&mut s, "routing.tool.add", json!({"name": "Laser", "kind": "laser", "diameter": 0.2, "power_pct": 80.0}));
    let laser = |sources: &Value| json!({"tool": "Laser", "sources": sources});
    let op = computed_op(&mut s, "routing.toolpath.laser_profile", laser(&picked));
    let (x0, x1, ..) = extents(&op);
    assert!((x0 + 10.1).abs() < 0.02 && (x1 - 22.1).abs() < 0.02, "{x0}..{x1}");
    assert!(clear_of(&op, &[[0.0, 0.0], [12.0, 0.0]]).0 > 10.07);
}

/// A rectangle with a line across it, cut outside by its four edges, picked as lines: one lap
/// round it, the line across left alone. A laser cuts the same edges, and refuses ones that don't
/// join up.
#[test]
fn a_profile_cuts_the_outside_by_the_edges_picked() {
    const R: f64 = 1.5875;
    let (mut s, sketch, _) = drawn_session(&[
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]})),
        ("sketch.line", json!({"points": [[20, 0], [20, 20]]})),
    ]);
    let seen = run(&mut s, "sketch.inspect", json!({"sketch": sketch}));
    let ids: Vec<Value> = seen["curves"].as_array().unwrap().iter().map(|c| c["id"].clone()).collect();
    assert_eq!(ids.len(), 5, "{seen}");
    let edges = |n: usize| json!([{"type": "curves", "sketch": sketch, "curves": ids[..n]}]);
    let op = computed_op(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": edges(4), "depth": 3.0, "ramp_angle_deg": 0.0}));
    let (x0, x1, y0, y1, ..) = extents(&op);
    for (got, want) in [(x0, -R), (x1, 40.0 + R), (y0, -R), (y1, 20.0 + R)] {
        assert!((got - want).abs() < 1e-3, "{got} for {want}");
    }
    assert_eq!(op["passes"].as_array().unwrap().len(), 1);
    run(&mut s, "routing.tool.add", json!({"name": "Laser", "kind": "laser", "diameter": 0.2, "power_pct": 80.0}));
    let op = computed_op(&mut s, "routing.toolpath.laser_profile", json!({"tool": "Laser", "sources": edges(4)}));
    let (x0, x1, ..) = extents(&op);
    assert!((x0 + 0.1).abs() < 1e-3 && (x1 - 40.1).abs() < 1e-3, "{x0}..{x1}");
    let made = run(&mut s, "routing.toolpath.laser_profile", json!({"tool": "Laser", "sources": edges(3)}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    let e = s.execute("routing.toolpath.paths", &json!({"toolpath": id})).unwrap_err().to_string();
    assert!(e.contains("don't join into a closed shape"), "{e}");
}

/// An open line is cut along itself, or the tool's radius to its left or its right as it was
/// drawn.
#[test]
fn a_profile_cuts_open_lines_on_them_or_to_a_side() {
    let (mut s, sketch, _) = drawn_session(&[("sketch.line", json!({"points": [[0, 0], [40, 0]]}))]);
    let seen = run(&mut s, "sketch.inspect", json!({"sketch": sketch}));
    let curve = seen["curves"][0]["id"].clone();
    let sources = json!([{"type": "curves", "sketch": sketch, "curves": [curve]}]);
    for (side, y) in [("on", 0.0), ("left", 1.5875), ("right", -1.5875)] {
        let op = computed_op(
            &mut s,
            "routing.toolpath.profile",
            json!({"tool": "Bit", "sources": sources, "depth": 3.0, "ramp_angle_deg": 0.0, "open_side": side}),
        );
        let (x0, x1, y0, y1, lo, _) = extents(&op);
        assert!(x0.abs() < 1e-6 && (x1 - 40.0).abs() < 1e-6 && (lo + 3.0).abs() < 1e-9, "{side}: {op}");
        assert!((y0 - y).abs() < 1e-6 && (y1 - y).abs() < 1e-6, "{side}: {y0}..{y1}");
    }
}

/// Where the cut stands up over tabs: the highest place of the last pass near `at`.
fn held_at(op: &Value, at: [f64; 2]) -> bool {
    let last = op["passes"].as_array().unwrap().last().unwrap();
    let point = |m: &Value| [0, 1, 2].map(|k| m["to"][k].as_f64().unwrap());
    let deep = extents(op).4;
    last["moves"].as_array().unwrap().windows(2).any(|w| {
        let (a, b) = (point(&w[0]), point(&w[1]));
        a[2] > deep + 0.5 && b[2] > deep + 0.5 && nearest(&[[[a[0], a[1]], [b[0], b[1]]]], at) < 2.0
    })
}

/// Tabs placed on the outline: evenly, at a click, where a drawn line crosses it. They stay on
/// their stretch when the sketch changes, and one whose stretch is gone is reported.
#[test]
fn placed_tabs_stay_on_their_stretch_and_a_lost_one_is_reported() {
    let (mut s, sketch) = routed_session();
    let places = |s: &mut Session, mut p: Value| {
        p["sources"] = all_profiles(sketch);
        run(s, "routing.toolpath.places", p)["places"].as_array().unwrap().clone()
    };
    let at = |p: &Value| [p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()];
    let point = |p: &Value| json!({"sketch": p["sketch"], "curve": p["curve"], "at": p["at"]});
    assert_eq!(places(&mut s, json!({"count": 4})).len(), 4);
    assert!(places(&mut s, json!({"spacing": 50.0})).len() >= 6, "300 mm round");
    let before = s.doc.to_json();
    let clicked = places(&mut s, json!({"near": [25.0, -4.0]}));
    assert_eq!(s.doc.to_json(), before, "asking changes nothing");
    assert!(near(at(&clicked[0]), [25.0, 0.0]), "{clicked:?}");

    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Across"}));
    let across = made["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[70, -10], [70, 60]]}));
    run(&mut s, "sketch.finish", json!({}));
    let line = run(&mut s, "sketch.inspect", json!({"sketch": across}))["curves"][0]["id"].clone();
    let crossed = places(&mut s, json!({"crossing": {"type": "curves", "sketch": across, "curves": [line]}}));
    assert_eq!(crossed.len(), 2, "both sides of the rectangle");
    assert!(crossed.iter().all(|p| (at(p)[0] - 70.0).abs() < 1e-6));

    let tabs: Vec<Value> = clicked.iter().chain(&crossed).map(point).collect();
    let made = run(
        &mut s,
        "routing.toolpath.profile",
        json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 6.0, "ramp_angle_deg": 0.0, "tabs": 8, "tab_length": 6.0, "tab_thickness": 2.0, "tab_points": tabs}),
    );
    let id = made["toolpath"]["id"].as_u64().unwrap();
    let paths = |s: &mut Session| run(s, "routing.toolpath.paths", json!({"toolpath": id}));
    let op = paths(&mut s)["ops"][0].clone();
    for q in [[25.0, 0.0], [70.0, 0.0], [70.0, 50.0]] {
        assert!(held_at(&op, q), "a tab at {q:?}");
    }
    assert!(!held_at(&op, [0.0, 25.0]) && !held_at(&op, [100.0, 25.0]), "the placed tabs take the even ones' place");
    assert!(op["warnings"].as_array().unwrap().is_empty(), "{op}");

    // The clicked tab's line goes: two hold, and the third is reported.
    let gone = clicked[0]["curve"].clone();
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let text = doc.to_string();
    assert!(text.contains(&format!("\"curve\":{gone}")));
    for t in doc.pointer_mut("/routing/job/toolpaths").unwrap().as_array_mut().unwrap() {
        t["tab_points"][0]["curve"] = json!("gone");
    }
    s.doc = Arc::new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    let warned = paths(&mut s)["ops"][0]["warnings"].to_string();
    assert!(warned.contains("tab"), "{warned}");
}

/// A pocket's tools are each their own operation, exported in order with their own tool; what is
/// not a clearing tool of the design is refused.
#[test]
fn a_pocket_with_several_tools_exports_each_with_its_tool() {
    let (mut s, sketch, _) = drawn_session(&[("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}))]);
    for (name, d) in [("Big", 12.0), ("Small", 3.0)] {
        run(
            &mut s,
            "routing.tool.add",
            json!({"name": name, "kind": "end_mill", "diameter": d, "pass_depth": 3.0, "rpm": 18000, "feed": 1000, "plunge_feed": 300}),
        );
    }
    run(&mut s, "routing.tool.add", json!({"name": "V", "kind": "v_bit", "diameter": 12.0, "angle_deg": 60.0}));
    run(&mut s, "routing.job_setup", json!({"thickness": 18.0}));
    // Its cuts, or its small material, leave no room for the tool change spot
    // (CAMCarve/routing#201), and the spot is not what it tests.
    run(&mut s, "routing.machine_setup", json!({"change_spot": false}));
    let made = run(
        &mut s,
        "routing.toolpath.pocket",
        json!({"name": "Tray", "tool": "Big", "more_tools": ["Small"], "sources": all_profiles(sketch), "depth": 3.0}),
    );
    let id = made["toolpath"]["id"].as_u64().unwrap();
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": id}));
    let tools: Vec<&str> = paths["ops"].as_array().unwrap().iter().map(|o| o["tool"].as_str().unwrap()).collect();
    assert_eq!(tools, ["Big", "Small"]);
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let out = run(&mut s, "routing.export_gcode", json!({}));
    let held: String = out["files"].as_array().unwrap().iter().map(|f| f.to_string()).collect();
    assert!(held.contains("Big") && held.contains("Small"), "{held}");
    for bad in [json!(["V"]), json!(["Nothing"]), json!("Small"), json!(vec!["Small"; 9]), json!([1])] {
        refuse(&mut s, "routing.toolpath.pocket", json!({"id": id, "more_tools": bad}));
    }
    // An edit that does not name them keeps them; an empty list takes them out.
    let r = run(&mut s, "routing.toolpath.pocket", json!({"id": id, "edge_pass": "first"}));
    assert_eq!(r["toolpath"]["kind"]["more_tools"].as_array().unwrap().len(), 1);
    let r = run(&mut s, "routing.toolpath.pocket", json!({"id": id, "more_tools": []}));
    assert_eq!(r["toolpath"]["kind"]["more_tools"].as_array().map_or(0, Vec::len), 0);
}

/// A shape bounds a 3D cut, and must be given for it.
#[test]
fn a_3d_cut_stays_in_the_shape_that_bounds_it() {
    let mut s = block_session();
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Area"}));
    let sketch = made["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 5], "p1": [30, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    let sources = json!([{"type": "body", "name": "Block"}, {"type": "profiles", "sketch": sketch, "loops": []}]);
    for (cmd, tool) in [("routing.toolpath.finishing_3d", "Ball"), ("routing.toolpath.roughing_3d", "Flat")] {
        let op = computed_op(&mut s, cmd, json!({"tool": tool, "sources": sources, "resolution": 0.25, "boundary": "shape", "boundary_offset": 1.0}));
        let (x0, x1, y0, y1, _, _) = extents(&op);
        assert!(x0 > 8.7 && x1 < 31.3 && y0 > 3.7 && y1 < 26.3, "{cmd}: {x0}..{x1}, {y0}..{y1}");
        refuse(&mut s, cmd, json!({"tool": tool, "sources": block(), "boundary": "shape"}));
        refuse(&mut s, cmd, json!({"tool": tool, "sources": sources}));
    }
}

/// A design saved before these settings opens with its toolpaths as they were, and up to date.
#[test]
fn toolpaths_saved_without_the_later_settings_stay_up_to_date() {
    const LATER: &[&str] = &[
        "start_depth",
        "order",
        "start_at",
        "start_points",
        "lead",
        "lead_length",
        "lead_angle_deg",
        "lead_radius",
        "lead_out",
        "overcut",
        "final_pass_reversed",
        "sharp_outside_corners",
        "sharp_inside_corners",
        "ramp",
        "ramp_distance",
        "ramp_on_lead",
        "tab_points",
        "open_side",
        "more_tools",
        "edge_pass",
        "more_clear_tools",
        "clear_style",
        "clear_angle_deg",
        "clear_direction",
        "boundary",
        "boundary_offset",
        "retract",
        "cut_direction",
        "least_detail",
        "rest_offset",
        "pattern",
        "raster_angle_deg",
        "depth_order",
        "direction",
        // The laser's toolpath power and feed over the tool's.
        "power_pct",
        "feed",
    ];
    let (mut s, _, rect, _) = shapes_session();
    run(&mut s, "routing.tool.add", json!({"name": "Flat2", "kind": "end_mill", "diameter": 2.0, "pass_depth": 2.0}));
    run(&mut s, "routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 300.0, "passes": 1}));
    let pocket = run(&mut s, "routing.toolpath.pocket", json!({"tool": "Flat2", "sources": all_profiles(rect), "depth": 2.0}));
    let carve =
        run(&mut s, "routing.toolpath.vcarve", json!({"tool": "V90", "clear_tool": "Flat2", "sources": all_profiles(rect), "max_depth": 1.0}));
    let laser = run(&mut s, "routing.toolpath.laser_profile", json!({"tool": "Diode", "sources": all_profiles(rect), "bridges": 0}));
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let ids = [&pocket, &carve, &laser].map(|m| m["toolpath"]["id"].as_u64().unwrap());
    let was: Vec<Value> = ids.iter().map(|id| run(&mut s, "routing.toolpath.paths", json!({"toolpath": id}))["ops"].clone()).collect();
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let mut gone = 0;
    for t in doc.pointer_mut("/routing/job/toolpaths").unwrap().as_array_mut().unwrap() {
        // The kind's fields stand beside the toolpath's own.
        let kind = t.as_object_mut().unwrap();
        let raster = kind.remove("raster_angle_deg");
        for key in LATER {
            gone += usize::from(kind.remove(*key).is_some());
        }
        // A pocket always had its angle.
        kind.extend(raster.map(|v| ("raster_angle_deg".to_string(), v)));
        if let Some(params) = kind.get_mut("params").and_then(Value::as_object_mut) {
            for key in LATER {
                gone += usize::from(params.remove(*key).is_some());
            }
        }
    }
    assert!(gone > 5, "the later settings were there to take out");
    s.doc = Arc::new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    for (id, was) in ids.iter().zip(was) {
        assert_eq!(state_of(&mut s, *id), "up_to_date");
        assert_eq!(run(&mut s, "routing.toolpath.paths", json!({"toolpath": id}))["ops"], was);
    }
}

#[test]
fn hostile_cut_settings_never_panic() {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.tool.add", json!({"name": "V90", "kind": "v_bit", "diameter": 12.0, "angle_deg": 90.0}));
    let made = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 3.0}));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    for (key, bad) in [
        ("start_depth", json!(1e300)),
        ("start_depth", json!("deep")),
        ("order", json!("random")),
        ("start_at", json!("middle")),
        ("start_points", json!([{"sketch": sketch}])),
        ("start_points", json!([{"sketch": sketch, "curve": "c", "at": 7.0}])),
        ("lead", json!("wavy")),
        ("lead_length", json!(-1.0)),
        ("lead_angle_deg", json!(720.0)),
        ("lead_radius", json!(-3.0)),
        ("lead_out", json!("yes")),
        ("overcut", json!(-1.0)),
        ("ramp", json!("steep")),
        ("ramp_distance", json!(-5.0)),
        ("tab_points", json!("all")),
        ("open_side", json!("middle")),
    ] {
        let mut p = json!({"id": id});
        p[key] = bad;
        refuse(&mut s, "routing.toolpath.profile", p);
    }
    for p in [
        json!({}),
        json!({"sources": all_profiles(sketch)}),
        json!({"sources": all_profiles(sketch), "count": 0}),
        json!({"sources": all_profiles(sketch), "count": 4, "near": [0, 0]}),
        json!({"sources": all_profiles(sketch), "spacing": 0.0}),
        json!({"sources": all_profiles(sketch), "near": [0]}),
        json!({"sources": all_profiles(sketch), "near": "here"}),
        json!({"sources": all_profiles(99999), "near": [0, 0]}),
        json!({"sources": [{"type": "body", "name": "B"}], "near": [0, 0]}),
        json!({"sources": all_profiles(sketch), "crossing": 3}),
    ] {
        refuse(&mut s, "routing.toolpath.places", p);
    }
}

/// `routing.machine_setup` on temporary machine and tool library folders.
fn setup_at(s: &mut Session, p: Value, machines_dir: &std::path::Path, tools_dir: &std::path::Path) -> crate::Result<Value> {
    solidcraft_engine_app::routing_machine_setup_at(s, &p, Some(machines_dir), Some(tools_dir))
}

/// Picking a machine gives the job the machine's default tool database; a design that already chose
/// one keeps it; two machines with the same database give the same library; a machine whose
/// database the folder lacks is refused and changes nothing.
#[test]
fn a_pick_gives_the_job_its_machines_tool_database() {
    let (mdir, tdir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut scratch = crate::session();
    libraries::new_in(&mut scratch, &json!({"name": "Shop tools"}), tdir.path()).unwrap();
    libraries::new_in(&mut scratch, &json!({"name": "Mine", "starter": false}), tdir.path()).unwrap();
    for (name, library) in [("Shop router", "Shop tools"), ("Second router", "shop TOOLS"), ("Ghost router", "Nowhere")] {
        machines::add_in(&mut scratch, &json!({"name": name, "spindle": true, "library": library}), mdir.path()).unwrap();
    }
    let lib_of = |s: &Session| s.doc.routing.as_ref().and_then(|r| r.setup.library.clone());
    let tools_of = |s: &Session| s.doc.routing.as_ref().map(|r| r.tools.tools.clone()).unwrap_or_default();

    let mut s = crate::session();
    setup_at(&mut s, json!({"machine": "Shop router"}), mdir.path(), tdir.path()).unwrap();
    assert_eq!(lib_of(&s).as_deref(), Some("Shop tools"), "the machine's tool database");
    assert!(!tools_of(&s).is_empty(), "and its tools");
    let mut other = crate::session();
    setup_at(&mut other, json!({"machine": "Second router"}), mdir.path(), tdir.path()).unwrap();
    assert_eq!((lib_of(&other), tools_of(&other)), (lib_of(&s), tools_of(&s)), "the same database, the same library");

    let mut chose = crate::session();
    libraries::open_in(&mut chose, &json!({"name": "Mine"}), tdir.path()).unwrap();
    setup_at(&mut chose, json!({"machine": "Shop router"}), mdir.path(), tdir.path()).unwrap();
    assert_eq!(lib_of(&chose).as_deref(), Some("Mine"), "a design that chose one keeps it");
    assert!(tools_of(&chose).is_empty());

    let mut ghost = crate::session();
    let before = ghost.doc.to_json();
    let why = setup_at(&mut ghost, json!({"machine": "Ghost router"}), mdir.path(), tdir.path()).unwrap_err().to_string();
    assert!(why.contains("Nowhere") && why.contains("Ghost router"), "{why}");
    assert_eq!(ghost.doc.to_json(), before, "a refusal changes nothing");
}

/// Changing the job's machine feeds its toolpaths again from the new machine's cutting data and
/// marks them out of date; a tool with no data of the new machine's own takes the material's data
/// from another machine, as before; back on the first machine the toolpath is as it was made. (The
/// pick is one document write, so one undo step through the session, as every
/// `routing.machine_setup` call.)
#[test]
fn changing_the_jobs_machine_feeds_its_toolpaths_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    machines::add_in(&mut s, &json!({"name": "Second router", "spindle": true}), dir.path()).unwrap();
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"}));
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 6.0, "pass_depth": 3.0, "feed": 1111.0, "plunge_feed": 300.0, "rpm": 18000.0}));
    let part = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "routing.toolpath.pocket", json!({"name": "P", "tool": "Bit", "sources": all_profiles(part), "depth": 6.0, "ramp_angle_deg": 0.0}));
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let state = |s: &mut Session| run(s, "routing.list", json!({}))["toolpaths"][0]["state"].as_str().unwrap().to_string();
    let program = |s: &mut Session| run(s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    assert_eq!(state(&mut s), "up_to_date");
    assert!(program(&mut s).contains("F1111"), "the router's feed");

    setup_in(&mut s, json!({"machine": "Second router"}), dir.path());
    assert_eq!(state(&mut s), "stale", "a change of machine marks the toolpath out of date");
    // No data of the new machine's own yet: the material's data from another machine serves, as
    // a tool's cutting data always has (that machine's, else any machine's).
    assert!(program(&mut s).contains("F1111"), "the material's data from the other machine");
    setup_in(&mut s, json!({"machine": starter_machine::GENERIC_GRBL_ROUTER}), dir.path());
    assert_eq!(state(&mut s), "up_to_date", "back on the router, the toolpath is as it was made");

    setup_in(&mut s, json!({"machine": "Second router"}), dir.path());
    run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "feed": 1777.0, "plunge_feed": 250.0, "rpm": 16000.0, "pass_depth": 3.0}));
    let fed = program(&mut s);
    assert!(fed.contains("F1777") && !fed.contains("F1111"), "the new machine's feed");
}

/// Cutting data and tool numbers link to the job's machine by its hidden id, so a rename needs no
/// relinking: the toolpaths stay up to date and cut with the same data. The rename only refreshes
/// the name shown, and gives the id to older rows that went by the name in the design and the
/// machine's own library; another library holding such rows is left alone and named in a warning.
#[test]
fn renaming_a_machine_keeps_its_links() {
    let (mdir, tdir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut s = crate::session();
    libraries::new_in(&mut s, &json!({"name": "Shop tools", "starter": false}), tdir.path()).unwrap();
    let id = machines::add_in(&mut s, &json!({"name": "Shop router", "spindle": true, "library": "Shop tools"}), mdir.path()).unwrap()["machine"]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"}));
    setup_at(&mut s, json!({"machine": "Shop router"}), mdir.path(), tdir.path()).unwrap();
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 6.0, "feed": 1500.0, "pass_depth": 3.0, "plunge_feed": 300.0, "rpm": 18000.0}));
    let tool = s.doc.routing.as_ref().unwrap().tools.tools[0].clone();
    assert!(!tool.cutting.is_empty() && tool.cutting.iter().all(|c| c.machine_id.as_deref() == Some(id.as_str())), "{tool:?}");
    assert!(tool.numbers.iter().all(|n| n.machine_id.as_deref() == Some(id.as_str())), "{tool:?}");
    let part = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "routing.toolpath.pocket", json!({"name": "P", "tool": "Bit", "sources": all_profiles(part), "depth": 6.0, "ramp_angle_deg": 0.0}));
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    libraries::save_in(&mut s, &json!({}), tdir.path()).unwrap();
    // An older library: its rows go by the machine's name alone.
    let mut old = s.doc.routing.as_ref().unwrap().tools.clone();
    for t in &mut old.tools {
        t.cutting.iter_mut().for_each(|c| c.machine_id = None);
        t.numbers.iter_mut().for_each(|n| n.machine_id = None);
    }
    let older = Library { groups: vec![solidcraft_feature_routing::Group { name: "Bits".into(), tools: old.tools }], ..Library::default() };
    std::fs::write(tdir.path().join("Other tools.json"), serde_json::to_string(&older).unwrap()).unwrap();

    let r = machines::edit_at(&mut s, &json!({"machine": id, "name": "Big router"}), mdir.path(), Some(tdir.path())).unwrap();
    let warned = r["warnings"].to_string();
    assert!(warned.contains("Other tools") && !warned.contains("Shop tools"), "{warned}");
    let state = run(&mut s, "routing.list", json!({}))["toolpaths"][0]["state"].clone();
    assert_eq!(state, "up_to_date", "a rename changes nothing a toolpath reads");
    let gcode = run(&mut s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    assert!(gcode.contains("F1500"), "the same data after the rename");
    let routing = s.doc.routing.as_ref().unwrap();
    assert_eq!(routing.setup.machine_name.as_deref(), Some("Big router"), "the name shown follows");
    let tool = &routing.tools.tools[0];
    assert!(tool.cutting.iter().all(|c| c.machine == "Big router") && tool.numbers.iter().all(|n| n.machine == "Big router"), "{tool:?}");
    let read = |name: &str| Library::parse(&std::fs::read_to_string(tdir.path().join(format!("{name}.json"))).unwrap()).unwrap();
    assert!(
        read("Shop tools").tools().all(|(_, t)| t.cutting.iter().all(|c| c.machine == "Big router" && c.machine_id.as_deref() == Some(id.as_str())))
    );
    assert!(read("Other tools").names_machine("Shop router"), "another library is not changed");
}

/// A rename refused because another machine has the name leaves the machine's own tool library as
/// it was too.
#[test]
fn a_refused_machine_rename_changes_nothing() {
    let (mdir, tdir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut s = crate::session();
    let add = |s: &mut Session, p: Value| machines::add_in(s, &p, mdir.path()).unwrap()["machine"].as_str().unwrap().to_string();
    let id = add(&mut s, json!({"name": "Shop router", "spindle": true, "library": "Shop tools"}));
    add(&mut s, json!({"name": "Big router", "spindle": true}));
    let number = solidcraft_feature_routing::Number { machine: "Shop router".into(), number: 3, machine_id: None };
    let tool = LibTool { id: "bit".into(), name: "Bit".into(), numbers: vec![number], ..LibTool::default() };
    let lib = Library { groups: vec![solidcraft_feature_routing::Group { name: "Bits".into(), tools: vec![tool] }], ..Library::default() };
    let (tools, all) = (tdir.path().join("Shop tools.json"), mdir.path().join("machines.json"));
    std::fs::write(&tools, serde_json::to_string(&lib).unwrap()).unwrap();
    let files = || (std::fs::read(&tools).unwrap(), std::fs::read(&all).unwrap());
    let before = files();
    machines::edit_at(&mut s, &json!({"machine": id, "name": "Big router"}), mdir.path(), Some(tdir.path())).unwrap_err();
    assert_eq!(files(), before);
}

/// What another program keeps in the library files stays in them when SolidCraft writes them, on
/// the tool, machine or material it was on.
#[test]
fn library_files_keep_the_fields_solidcraft_does_not_know() {
    let (dir, tdir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut s = crate::session();
    let mark = |file: &std::path::Path, list: &str| {
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        v["maker"] = json!("Shop");
        v[list][0]["colour"] = json!("red");
        std::fs::write(file, v.to_string()).unwrap();
        v[list][0].clone()
    };
    let marked = |file: &std::path::Path, list: &str| {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let found = v[list].as_array().unwrap().iter().find(|m| m["colour"] == "red").cloned();
        (v["maker"] == "Shop", found)
    };
    machines::add_in(&mut s, &json!({"name": "Shop router", "spindle": true}), dir.path()).unwrap();
    let file = dir.path().join("machines.json");
    let first = mark(&file, "machines");
    machines::edit_in(&mut s, &json!({"machine": first["id"], "notes": "Z probe"}), dir.path()).unwrap();
    let (kept, machine) = marked(&file, "machines");
    let machine = machine.expect("the machine keeps it");
    assert!(kept && machine["id"] == first["id"] && machine["notes"] == "Z probe", "{machine}");

    materials::add_in(&mut s, &json!({"name": "Shop board", "category": "wood"}), dir.path()).unwrap();
    let file = dir.path().join("materials.json");
    let first = mark(&file, "materials");
    materials::edit_in(&mut s, &json!({"material": first["id"], "notes": "Pine"}), dir.path()).unwrap();
    let (kept, material) = marked(&file, "materials");
    assert!(kept && material.is_some_and(|m| m["id"] == first["id"] && m["notes"] == "Pine"));

    libraries::new_in(&mut s, &json!({"name": "Shop"}), tdir.path()).unwrap();
    let file = tdir.path().join("Shop.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    v["groups"][0]["tools"][0]["coating"] = json!("TiN");
    let id = v["groups"][0]["tools"][0]["id"].clone();
    std::fs::write(&file, v.to_string()).unwrap();
    run(&mut s, "routing.tool.edit", json!({"tool": id, "notes": "resharpened"}));
    libraries::save_in(&mut s, &json!({"replace": [id]}), tdir.path()).unwrap();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let tool = &v["groups"][0]["tools"][0];
    assert_eq!((&tool["coating"], &tool["notes"]), (&json!("TiN"), &json!("resharpened")));
}

/// A design whose copy is of another machine of the same name (made on another computer) is not on
/// the machine renamed here: its job keeps its machine's name.
#[test]
fn renaming_a_machine_leaves_a_design_on_another_of_its_name() {
    let mdir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let id =
        machines::add_in(&mut s, &json!({"name": "Shop router", "spindle": true}), mdir.path()).unwrap()["machine"].as_str().unwrap().to_string();
    let other = solidcraft_feature_routing::Machine { id: "made-elsewhere".into(), name: "Shop router".into(), ..Default::default() };
    {
        let doc = std::sync::Arc::make_mut(&mut s.doc);
        let job = doc.routing.get_or_insert_with(Default::default);
        job.setup.machine_name = Some("Shop router".into());
        job.setup.machine_entry = Some(other);
    }
    machines::edit_at(&mut s, &json!({"machine": id, "name": "Big router"}), mdir.path(), None).unwrap();
    let setup = &s.doc.routing.as_ref().unwrap().setup;
    assert_eq!(setup.machine_name.as_deref(), Some("Shop router"));
    assert_eq!(setup.machine_entry.as_ref().map(|m| m.name.as_str()), Some("Shop router"));
}

/// A row and a job that both carry a machine id match by id alone, whatever either is named; a row
/// without one goes by the name, in any case.
#[test]
fn cutting_rows_match_the_machine_by_id_then_by_name() {
    use solidcraft_feature_routing::{CutMaterial, Cutting, MachineKey};
    let row = |machine: &str, id: Option<&str>, feed: f64| Cutting {
        material: "MDF".into(),
        machine: machine.into(),
        machine_id: id.map(str::to_string),
        feed,
        ..Cutting::default()
    };
    let tool =
        LibTool { cutting: vec![row("Old name", Some("A"), 111.0), row("Shop", None, 222.0), row("Twin", Some("B"), 333.0)], ..LibTool::default() };
    let mdf = CutMaterial::named("MDF");
    let feed = |id: Option<&str>, name: &str| tool.cutting_for(&mdf, MachineKey { id, name }).0.feed;
    assert_eq!(feed(Some("A"), "New name"), 111.0, "by id, whatever the name");
    assert_eq!(feed(Some("C"), "shop"), 222.0, "a row with no id goes by the name");
    assert_eq!(feed(Some("A"), "Twin"), 111.0, "another machine's row of the same name is not this one's");
    assert_eq!(feed(None, "twin"), 333.0, "a job with no id goes by the name");
}

/// A plugin, whose commands reach no folder, reads the job's machine — its kind and declared
/// settings — through `routing.list`, and the user's machines through `routing.machine.list`, as it
/// reads the materials; neither tells it where the folder is. Everything that changes the machine
/// library, or reads or writes a file it is told, needs the file grant.
#[test]
fn a_plugin_reads_the_jobs_machine_and_the_machine_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    machines::add_in(&mut s, &json!({"name": "Shop combo", "spindle": true, "laser": true, "max_rpm": 18000.0, "travel_x": 600.0}), dir.path())
        .unwrap();
    setup_in(&mut s, json!({"machine": "Shop combo"}), dir.path());
    let plugins = solidcraft_engine::io::vfs::scoped(Some(Default::default()), || {
        machines::app_files(dir.path(), "routing.list", || solidcraft_engine_app::routing_list(&mut s, &json!({}), Some(dir.path())))
    })
    .unwrap();
    let m = &plugins["machine"];
    assert_eq!(
        (&m["name"], &m["spindle"], &m["laser"], &m["max_rpm"], &m["travel_x"]),
        (&json!("Shop combo"), &json!(true), &json!(true), &json!(18000.0), &json!(600.0))
    );
    assert!(!plugins.to_string().contains(&*dir.path().to_string_lossy()), "{plugins}");
    let listed = solidcraft_engine::io::vfs::scoped(Some(Default::default()), || {
        machines::app_files(dir.path(), "routing.machine.list", || machines::list_in(&mut s, &json!({}), dir.path()))
    })
    .unwrap();
    assert!(machine_names(&listed).contains(&"Shop combo".to_string()), "{listed}");
    assert!(!listed.to_string().contains(&*dir.path().to_string_lossy()), "{listed}");
    // A design with no machine picked gives none.
    let bare = run(&mut crate::session(), "routing.list", json!({}));
    assert_eq!(bare["machine"], Value::Null);
    assert_eq!(solidcraft_engine::plugin::command_group("routing.machine.list"), None);
    for id in ["routing.machine.import", "routing.machine.export", "routing.machine.add"] {
        assert_eq!(solidcraft_engine::plugin::command_group(id), Some("file"), "{id}");
    }
}

/// Export, then import on an empty folder, gives the same machines back; a machine the library has
/// by id is updated, one whose name another machine has is left out and reported; a newer or broken
/// file is refused and nothing is written.
#[test]
fn machines_move_between_computers_by_export_and_import() {
    let (here, there) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = here.path().join("moved.json").to_string_lossy().into_owned();
    let mut s = crate::session();
    machines::add_in(
        &mut s,
        &json!({"name": "Shop router", "spindle": true, "max_feed": 5000.0, "travel_z": 120.0, "library": "Shop tools"}),
        here.path(),
    )
    .unwrap();
    let all = machines::export_in(&mut s, &json!({"path": file}), here.path()).unwrap();
    assert!(all["machines"].as_array().unwrap().iter().any(|n| n == "Shop router"), "{all}");
    let r = machines::import_in(&mut s, &json!({"path": file}), there.path()).unwrap();
    assert_eq!(r["added"], json!(["Shop router"]));
    let mine = machines::list_in(&mut s, &json!({}), here.path()).unwrap();
    let theirs = machines::list_in(&mut s, &json!({}), there.path()).unwrap();
    assert_eq!(mine["machines"], theirs["machines"], "the same machines back, ids and all");

    // Only the machines asked for; an edit made here updates the machine there by its id.
    machines::edit_in(&mut s, &json!({"machine": "Shop router", "max_feed": 6000.0}), here.path()).unwrap();
    let one = machines::export_in(&mut s, &json!({"path": file, "machines": ["shop ROUTER"]}), here.path()).unwrap();
    assert_eq!(one["machines"], json!(["Shop router"]));
    let kept = machines::import_in(&mut s, &json!({"path": file}), there.path()).unwrap();
    let id = mine["machines"].as_array().unwrap().iter().find(|m| m["name"] == "Shop router").unwrap()["id"].clone();
    assert_eq!(kept["differ"], json!([{"id": id, "name": "Shop router", "held_name": "Shop router"}]));
    let feed = |r: &Value| r["machines"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap()["max_feed"].clone();
    assert_eq!((&kept["updated"], feed(&kept)), (&json!([]), json!(5000.0)), "the machine there stays");
    let r = machines::import_in(&mut s, &json!({"path": file, "replace": [id]}), there.path()).unwrap();
    assert_eq!((&r["added"], &r["updated"], feed(&r)), (&json!([]), &json!(["Shop router"]), json!(6000.0)));
    // Another machine of that name, with its own id, is left out.
    let elsewhere = tempfile::tempdir().unwrap();
    machines::add_in(&mut s, &json!({"name": "Shop router", "spindle": true}), elsewhere.path()).unwrap();
    let r = machines::import_in(&mut s, &json!({"path": file}), elsewhere.path()).unwrap();
    assert_eq!((&r["skipped"][0]["name"], &r["skipped"][0]["held_by"]), (&json!("Shop router"), &json!("Shop router")));

    // A newer file and a broken one are refused, and the empty folder stays empty.
    let empty = tempfile::tempdir().unwrap();
    let newer = here.path().join("newer.json");
    std::fs::write(&newer, r#"{"version": 999, "machines": []}"#).unwrap();
    let broken = here.path().join("broken.json");
    std::fs::write(&broken, "{ not json").unwrap();
    for bad in [&newer, &broken] {
        let why = machines::import_in(&mut s, &json!({"path": bad.to_string_lossy()}), empty.path()).unwrap_err().to_string();
        assert!(why.contains(&*bad.to_string_lossy()), "{why}");
    }
    assert!(std::fs::read_dir(empty.path()).unwrap().next().is_none(), "nothing written");
    let why = machines::export_in(&mut s, &json!({"path": file, "machines": ["Nowhere"]}), here.path()).unwrap_err().to_string();
    assert!(why.contains("Nowhere"), "{why}");
}

/// A caller kept to some folders (a plugin, or an agent) exports the machines into those and
/// nowhere else.
#[test]
fn machines_are_exported_only_where_the_caller_may_write() {
    use solidcraft_engine::io::vfs::{self, PathScope};
    let (library, granted, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut s = crate::session();
    machines::add_in(&mut s, &json!({"name": "Shop router", "spindle": true}), library.path()).unwrap();
    let scope = PathScope::new([granted.path().to_path_buf(), library.path().to_path_buf()]);
    let (inside, outside) = (granted.path().join("machines.json"), other.path().join("machines.json"));
    vfs::scoped(Some(scope), || {
        machines::export_in(&mut s, &json!({"path": inside.to_string_lossy()}), library.path()).unwrap();
        machines::export_in(&mut s, &json!({"path": outside.to_string_lossy()}), library.path()).unwrap_err();
    });
    assert!(inside.exists() && !outside.exists());
}

/// Every example on the Machines page runs, in its order, on temporary machine and tool library
/// folders; a file an example names is put in a temporary folder too.
#[test]
fn the_machines_page_examples_run() {
    let page = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/book/src/guide/routing-machines.md")).unwrap();
    let (mdir, tdir, files) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut s = crate::session();
    let mut ran = 0;
    let mut in_block = false;
    for line in page.lines() {
        if line.starts_with("```") {
            in_block = line == "```text";
            continue;
        }
        let Some((id, params)) = line.split_once(' ').filter(|_| in_block) else { continue };
        let mut p: Value = serde_json::from_str(params).unwrap_or_else(|e| panic!("{line}: {e}"));
        if let Some(path) = p.get("path").and_then(Value::as_str) {
            p["path"] = json!(files.path().join(path).to_string_lossy());
        }
        let done = match id {
            "routing.machine.add" => machines::add_in(&mut s, &p, mdir.path()),
            "routing.machine.edit" => machines::edit_at(&mut s, &p, mdir.path(), Some(tdir.path())),
            "routing.machine.export" => machines::export_in(&mut s, &p, mdir.path()),
            "routing.machine.import" => machines::import_in(&mut s, &p, mdir.path()),
            "routing.machine_setup" => setup_at(&mut s, p, mdir.path(), tdir.path()),
            other => panic!("the page's example {other} has no seam here: add one"),
        };
        done.unwrap_or_else(|e| panic!("{line}: {e}"));
        ran += 1;
    }
    assert!(ran >= 6, "the page's examples were found: {ran}");
}

/// A machine a design holds goes back in the library under the id the design links it by; an id
/// another machine has is refused.
#[test]
fn a_machine_put_back_keeps_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    let r = machines::add_in(&mut s, &json!({"name": "Back again", "id": "0123456789abcdefghjkmnpqrs", "spindle": true}), dir.path()).unwrap();
    assert_eq!(r["machine"], "0123456789abcdefghjkmnpqrs");
    let why =
        machines::add_in(&mut s, &json!({"name": "Other", "id": "0123456789abcdefghjkmnpqrs", "spindle": true}), dir.path()).unwrap_err().to_string();
    assert!(why.contains("Back again"), "{why}");
}

/// Cutting data links to its material by the material's id, so a row stays the material's under any
/// name; a row with another material's id is not this one's even when it shares a name; a row
/// without an id goes by the names, as older files do.
#[test]
fn cutting_rows_match_the_material_by_id_then_by_name() {
    use solidcraft_feature_routing::{CutMaterial, Cutting, JobMaterial, Material};
    let row = |material: &str, id: Option<&str>, feed: f64| Cutting {
        material: material.into(),
        material_id: id.map(str::to_string),
        feed,
        ..Cutting::default()
    };
    let job = |id: &str, name: &str| {
        CutMaterial::of(name, &JobMaterial { material: Material { id: id.into(), name: name.into(), ..Material::default() }, cuts_like: None })
    };
    let tool =
        LibTool { cutting: vec![row("Old name", Some("A"), 111.0), row("Twin", Some("B"), 222.0), row("Plain", None, 333.0)], ..LibTool::default() };
    let feed = |m: &CutMaterial| tool.cutting_for(m, "").0.feed;
    assert_eq!(feed(&job("A", "New name")), 111.0, "by id, whatever the name");
    assert_ne!(feed(&job("A", "Twin")), 222.0, "another material's row of the same name is not this one's");
    assert_eq!(feed(&job("C", "plain")), 333.0, "a row with no id goes by the name");
    assert_eq!(feed(&CutMaterial::named("twin")), 222.0, "a job with no id goes by the name");
}

/// Renaming a material gives its id to the design's cutting rows that went by the old name alone,
/// labelled with the new name, so they stay its data; a tool library holding such rows is left
/// alone and named in a warning.
#[test]
fn renaming_a_material_keeps_its_cutting_data() {
    let (mdir, tdir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut s = crate::session();
    let id =
        materials::add_in(&mut s, &json!({"name": "Shop board", "category": "wood"}), mdir.path()).unwrap()["material"].as_str().unwrap().to_string();
    let old_row =
        || solidcraft_feature_routing::Cutting { material: "Shop board".into(), feed: 1234.0, ..solidcraft_feature_routing::Cutting::default() };
    let tool = LibTool { id: "bit".into(), name: "Bit".into(), cutting: vec![old_row()], ..LibTool::default() };
    let routing = Arc::make_mut(&mut s.doc).routing.get_or_insert_with(RoutingJob::default);
    routing.tools.tools.push(tool.clone());
    let older = Library { groups: vec![solidcraft_feature_routing::Group { name: "Bits".into(), tools: vec![tool] }], ..Library::default() };
    std::fs::write(tdir.path().join("Old shop.json"), serde_json::to_string(&older).unwrap()).unwrap();

    let r = materials::edit_at(&mut s, &json!({"material": "Shop board", "name": "Workshop board"}), mdir.path(), Some(tdir.path())).unwrap();
    assert!(r["warnings"].to_string().contains("Old shop"), "{r}");
    let row = &s.doc.routing.as_ref().unwrap().tools.tools[0].cutting[0];
    assert_eq!((row.material.as_str(), row.material_id.as_deref(), row.feed), ("Workshop board", Some(id.as_str()), 1234.0));
    let lib = Library::parse(&std::fs::read_to_string(tdir.path().join("Old shop.json")).unwrap()).unwrap();
    assert!(lib.names_material(&["Shop board".to_string()]), "another library is not changed");
    // An edit that keeps every name changes nothing in the design and warns of nothing.
    let before = s.doc.to_json();
    let r = materials::edit_at(&mut s, &json!({"material": "Workshop board", "notes": "Pine"}), mdir.path(), Some(tdir.path())).unwrap();
    assert!(r.get("warnings").is_none(), "{r}");
    assert_eq!(s.doc.to_json(), before);
}

/// A toolpath follows its tool by the design tool's id, so renaming the tool leaves the toolpath on
/// it, cutting with its data; another tool given the old name is not the toolpath's.
#[test]
fn a_renamed_tool_keeps_its_toolpaths() {
    let mut s = export_session();
    let data = json!({"feed": 1234.0, "plunge_feed": 300.0, "rpm": 18000.0, "pass_depth": 3.0});
    let with = |tool: &str, extra: Value| {
        let mut p = data.clone();
        p["tool"] = json!(tool);
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    run(&mut s, "routing.job_setup", json!({"material_name": "Hardwood"}));
    for tool in ["Bit", "Drill3"] {
        run(&mut s, "routing.tool.edit", with(tool, json!({})));
    }
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let tool_id = s
        .doc
        .routing
        .as_ref()
        .unwrap()
        .job
        .toolpaths
        .iter()
        .find_map(|tp| tp.kind.tools().into_iter().find(|t| t.name() == "Bit").and_then(|t| t.tool_id.clone()));
    assert!(tool_id.is_some(), "the toolpath holds its tool's id");
    run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "name": "Spiral"}));
    // Another tool takes the old name, with other data: it is not the toolpath's tool.
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 3.0, "feed": 4321.0, "plunge_feed": 300.0, "rpm": 18000.0, "pass_depth": 1.0}));
    // The material changes, so the toolpath's tool is fed again, from its own tool's data.
    run(&mut s, "routing.job_setup", json!({"material_name": "MDF"}));
    run(&mut s, "routing.tool.edit", with("Spiral", json!({"feed": 1555.0})));
    run(&mut s, "routing.tool.edit", with("Drill3", json!({})));
    run(&mut s, "routing.tool.edit", with("Bit", json!({"feed": 4444.0, "pass_depth": 1.0})));
    let gcode = run(&mut s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    assert!(gcode.contains("F1555") && !gcode.contains("F4444"), "{gcode}");
}

/// A design and a machine link to their tool library by its hidden id, so a library file renamed on
/// disk is still theirs; an older file gains the id when it is opened.
#[test]
fn a_renamed_tool_library_file_keeps_its_links() {
    let dir = tempfile::tempdir().unwrap();
    let tools = dir.path().join("tools");
    let mdir = dir.path().join("machines");
    let mut s = crate::session();
    libraries::new_in(&mut s, &json!({"name": "Shop"}), &tools).unwrap();
    let lib = read_library_with_id(&tools, "Shop");
    assert_eq!(lib.id.len(), 26, "a new library has an id");
    let setup = &s.doc.routing.as_ref().unwrap().setup;
    assert_eq!(setup.library_id.as_deref(), Some(lib.id.as_str()));

    // A machine pointing at the library holds its id too.
    let r = machines::edit_at(&mut s, &json!({"machine": starter_machine::GENERIC_GRBL_ROUTER, "library": "Shop"}), &mdir, Some(&tools)).unwrap();
    assert!(r["machines"].as_array().unwrap().iter().any(|m| m["library"] == "Shop"));
    let file: String = std::fs::read_dir(&mdir).unwrap().filter_map(|f| std::fs::read_to_string(f.unwrap().path()).ok()).collect();
    assert!(file.contains(&format!("\"library_id\": \"{}\"", lib.id)), "{file}");

    // The file is renamed on disk: the design's open and save still find it by its id.
    std::fs::rename(tools.join("Shop.json"), tools.join("Workshop.json")).unwrap();
    let r = libraries::open_in(&mut s, &json!({}), &tools).unwrap();
    assert_eq!(r["library"], "Workshop");
    assert_eq!(s.doc.routing.as_ref().unwrap().setup.library.as_deref(), Some("Workshop"), "the name shown follows the file");
    let r = libraries::save_in(&mut s, &json!({}), &tools).unwrap();
    assert_eq!(r["library"], "Workshop");
    assert!(!tools.join("Shop.json").exists(), "no new library under the old name");

    // An older file without an id gains one when it is opened, keeping its tools.
    let mut old = read_library_with_id(&tools, "Workshop");
    old.id.clear();
    std::fs::write(tools.join("Old.json"), old.to_text()).unwrap();
    libraries::open_in(&mut s, &json!({"name": "Old"}), &tools).unwrap();
    let stamped = read_library_with_id(&tools, "Old");
    assert!(stamped.id.len() == 26 && stamped.id != lib.id, "its own id");
    assert_eq!(stamped.tools().count(), old.tools().count());
}

/// A tool renamed, and its old name given to another cutter, are two tools in the program: one file
/// stops to change between them, and a file per tool keeps them apart.
#[test]
fn a_reused_tool_name_still_changes_tools() {
    let mut s = export_session();
    // Its cuts, or its small material, leave no room for the tool change spot
    // (CAMCarve/routing#201), and the spot is not what it tests.
    run(&mut s, "routing.machine_setup", json!({"change_spot": false}));
    run(&mut s, "routing.toolpath.delete", json!({"toolpath": "Hole"}));
    let sources = serde_json::to_value(&s.doc.routing.as_ref().unwrap().job.toolpaths[0].sources).unwrap();
    run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "name": "Spiral"}));
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 6.0, "pass_depth": 3.0}));
    run(&mut s, "routing.toolpath.pocket", json!({"name": "Floor", "tool": "Bit", "sources": sources, "depth": 3.0}));
    let files = |s: &mut Session, split: &str| run(s, "routing.export_gcode", json!({"files": split}))["files"].as_array().unwrap().clone();
    let job = files(&mut s, "job");
    let g = job[0]["gcode"].as_str().unwrap();
    assert!(g.contains(": Spiral ====") && g.contains(": Bit ===="), "both tools are named as they are now: {g}");
    assert_eq!(g.matches("==== change to the Bit").count(), 1, "one stop, for the second tool: {g}");
    assert_eq!(files(&mut s, "tool").len(), 2, "a file for each tool");
}

/// A program loads each tool by the number it has now, on the job's machine. A tool no longer in
/// the design never loads another one under its old number, and two tools under one number are
/// refused when the machine changes tools by number.
#[test]
fn an_exported_tool_number_follows_the_tool_and_the_machine() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = export_session();
    run(&mut s, "routing.toolpath.delete", json!({"toolpath": "Hole"}));
    machines::add_in(&mut s, &json!({"name": "Second router", "spindle": true}), dir.path()).unwrap();
    setup_in(&mut s, json!({"tool_change": "m6"}), dir.path());
    let program = |s: &mut Session| run(s, "routing.export_gcode", json!({"files": "job"}))["files"][0]["gcode"].as_str().unwrap().to_string();
    let loads = |g: &str| g.lines().filter(|l| l.ends_with(" M6")).map(str::to_string).collect::<Vec<_>>();
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(loads(&program(&mut s)), ["T1 M6"]);

    // Renumbered, and its old number given to another tool.
    run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "number": 5}));
    run(&mut s, "routing.tool.add", json!({"name": "Other", "diameter": 3.0, "number": 1}));
    assert_eq!(loads(&program(&mut s)), ["T5 M6"]);
    let state = run(&mut s, "routing.list", json!({}))["toolpaths"][0]["state"].clone();
    assert_eq!(state, "up_to_date", "a number changes nothing that is cut");

    // On another machine it has that machine's number.
    setup_in(&mut s, json!({"machine": "Second router", "tool_change": "m6"}), dir.path());
    run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "number": 7}));
    assert_eq!(loads(&program(&mut s)), ["T7 M6"]);

    // Deleted from the design: its last number can be any tool's, so it is loaded by hand.
    run(&mut s, "routing.tool.delete", json!({"tool": "Bit"}));
    let g = program(&mut s);
    assert!(loads(&g).is_empty() && g.contains("Load the Bit by hand"), "{g}");

    // Its name given to a tool of another size: the program asks for the old one by its size.
    run(&mut s, "routing.tool.add", json!({"name": "Bit", "diameter": 6.0, "number": 2}));
    let by_size = |g: &str| loads(g).is_empty() && g.contains("Load the 3.175 mm end mill by hand") && !g.contains("Load the Bit");
    let g = program(&mut s);
    assert!(by_size(&g), "{g}");

    // The same for a toolpath from before tools had ids, which goes by the name: the 6 mm tool is
    // not its tool. Once the tool of that name has its size again, it is.
    let mut doc = (*s.doc).clone();
    for tool in doc.routing.as_mut().unwrap().job.toolpaths[0].kind.tools_mut() {
        tool.tool_id = None;
    }
    s.doc = std::sync::Arc::new(doc);
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let g = program(&mut s);
    assert!(by_size(&g), "{g}");
    run(&mut s, "routing.tool.edit", json!({"tool": "Bit", "diameter": 3.175}));
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(loads(&program(&mut s)), ["T2 M6"]);
}

/// Two tools under one number cannot both be loaded by it, so a program with M6 tool changes is
/// refused, naming them. With a pause to change by hand it is written.
#[test]
fn two_tools_under_one_number_are_refused_with_m6() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = export_session();
    let set = |s: &mut Session| {
        let mut doc = (*s.doc).clone();
        let numbers = doc.routing.as_ref().unwrap().tools.tools[0].numbers.clone();
        doc.routing.as_mut().unwrap().tools.tools[1].numbers = numbers;
        s.doc = std::sync::Arc::new(doc);
    };
    set(&mut s);
    run(&mut s, "routing.export_gcode", json!({"files": "job"}));
    setup_in(&mut s, json!({"tool_change": "m6"}), dir.path());
    let msg = refuse(&mut s, "routing.export_gcode", json!({"files": "job"}));
    assert!(msg.contains("Bit") && msg.contains("Drill3") && msg.contains("tool 1"), "{msg}");
}

/// A 100 x 50 pocket roughed with a 12 mm end mill that leaves 0.5 mm on the walls, and the
/// finishing pocket after it with the Ø 3.175 bit: the session, the sketch and the two toolpaths'
/// ids.
fn roughed_and_finished() -> (Session, u64, u64, u64) {
    let (mut s, sketch) = routed_session();
    run(&mut s, "routing.tool.add", json!({"name": "Big", "diameter": 12.0, "pass_depth": 3.0}));
    let rough = run(
        &mut s,
        "routing.toolpath.pocket",
        json!({"name": "Panel (roughing)", "tool": "Big", "sources": all_profiles(sketch), "depth": 6.0, "start_depth": 1.0, "allowance": 0.5, "ramp_angle_deg": 0.0}),
    );
    let rough = rough["toolpath"]["id"].as_u64().unwrap();
    let finish = run(
        &mut s,
        "routing.toolpath.pocket",
        json!({"name": "Panel (finishing)", "tool": "Bit", "rest_from": "Panel (roughing)", "ramp_angle_deg": 0.0}),
    );
    assert_eq!(finish["toolpath"]["kind"]["rest_from"], rough, "saved by the rough pocket's id: {finish}");
    assert_eq!(finish["toolpath"]["sources"], 0, "it holds no shapes of its own");
    (s, sketch, rough, finish["toolpath"]["id"].as_u64().unwrap())
}

fn states(s: &mut Session) -> Vec<String> {
    let list = run(s, "routing.list", json!({}));
    list["toolpaths"].as_array().unwrap().iter().map(|t| t["state"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_finishing_pocket_cuts_only_the_corners_and_walls_the_rough_pocket_left_at_its_depth() {
    let (mut s, _, _, finish) = roughed_and_finished();
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": finish}));
    assert_eq!(paths["ops"].as_array().unwrap().len(), 1, "one tool: {paths}");
    // The rough pocket's 6 mm, from its 1 mm start depth: the finishing pocket's own are not read.
    assert!((paths["deepest"].as_f64().unwrap() - 7.0).abs() < 1e-9, "{}", paths["deepest"]);
    let (xmin, xmax, ymin, ymax, _, _) = extents(&paths["ops"][0]);
    // The walls to their drawn size: the bit's centre its radius from them.
    for (got, want) in [(xmin, 1.5875), (xmax, 98.4125), (ymin, 1.5875), (ymax, 48.4125)] {
        assert!((got - want).abs() < 1e-6, "{got} for {want}");
    }
    let mut cutting = 0;
    for pass in paths["ops"][0]["passes"].as_array().unwrap() {
        for m in pass["moves"].as_array().unwrap() {
            let (x, y, z) = (m["to"][0].as_f64().unwrap(), m["to"][1].as_f64().unwrap(), m["to"][2].as_f64().unwrap());
            if z >= -1.0 {
                continue;
            }
            cutting += 1;
            // No floor: only in the band the 12 mm tool left beside the walls, and its corners.
            let wall = x.min(100.0 - x).min(y).min(50.0 - y);
            assert!(wall < 6.0 + 0.5 + 1.5875 + 0.1, "({x}, {y}, {z}) is on the floor the rough pocket cleared");
        }
    }
    assert!(cutting > 0);
    // The rough pocket alone never came nearer the walls than its radius and allowance.
    let rough = run(&mut s, "routing.toolpath.paths", json!({"toolpath": "Panel (roughing)"}));
    let (rx, _, _, _, _, _) = extents(&rough["ops"][0]);
    assert!((rx - 6.5).abs() < 1e-6, "{rx}");
}

#[test]
fn a_finishing_pocket_goes_out_of_date_with_the_pocket_it_finishes() {
    let (mut s, _, rough, _) = roughed_and_finished();
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(states(&mut s), ["up_to_date", "up_to_date"]);
    for change in [json!({"allowance": 0.3}), json!({"depth": 5.0}), json!({"tool": "Bit"})] {
        let mut p = change.clone();
        p["id"] = json!(rough);
        run(&mut s, "routing.toolpath.pocket", p);
        assert_eq!(states(&mut s), ["stale", "stale"], "after {change}");
        run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
        assert_eq!(states(&mut s), ["up_to_date", "up_to_date"], "after {change}");
    }
    // And with its shapes.
    let (mut s, _, rough, _) = roughed_and_finished();
    run(&mut s, "routing.toolpath.regenerate", json!({"wait": true}));
    let made = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Other"}));
    let other = made["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "routing.toolpath.pocket", json!({"id": rough, "sources": all_profiles(other)}));
    assert_eq!(states(&mut s), ["stale", "stale"]);
}

#[test]
fn a_pocket_a_finishing_pocket_needs_is_not_deleted_or_moved_after_it() {
    let (mut s, _, rough, finish) = roughed_and_finished();
    let why = refuse(&mut s, "routing.toolpath.delete", json!({"toolpath": rough}));
    assert!(why.contains("Panel (roughing) is finished by Panel (finishing)") && why.contains("delete that first"), "{why}");
    let why = refuse(&mut s, "routing.toolpath.move", json!({"toolpath": finish, "to": 0}));
    assert!(why.contains("can't be cut") && why.contains("move it after"), "{why}");
    let why = refuse(&mut s, "routing.toolpath.reorder", json!({"toolpaths": [rough]}));
    assert!(why.contains("can't be cut"), "{why}");
    assert_eq!(run(&mut s, "routing.list", json!({}))["toolpaths"].as_array().unwrap().len(), 2, "nothing changed");
    // The finishing pocket itself goes, and then the rough one may.
    run(&mut s, "routing.toolpath.delete", json!({"toolpath": finish}));
    run(&mut s, "routing.toolpath.delete", json!({"toolpath": rough}));
}

#[test]
fn a_finishing_pocket_is_refused_what_it_cannot_cut() {
    let (mut s, sketch) = routed_session();
    let profile = run(&mut s, "routing.toolpath.profile", json!({"tool": "Bit", "sources": all_profiles(sketch), "depth": 2.0}));
    let why = refuse(&mut s, "routing.toolpath.pocket", json!({"tool": "Bit", "rest_from": profile["toolpath"]["id"]}));
    assert!(why.contains("a finishing pocket finishes a pocket"), "{why}");
    let why = refuse(&mut s, "routing.toolpath.pocket", json!({"tool": "Bit", "rest_from": "Nothing"}));
    assert!(why.contains("Nothing"), "{why}");
    let (mut s, sketch, rough, finish) = roughed_and_finished();
    for (extra, says) in [
        (json!({"sources": all_profiles(sketch)}), "takes no `sources`"),
        (json!({"material_side": 2}), "takes no `material_side`"),
        (json!({"copies": {"columns": 2}}), "takes no `copies`"),
        (json!({"more_tools": ["Big"]}), "one tool"),
    ] {
        let mut p = extra.clone();
        p["tool"] = json!("Bit");
        p["rest_from"] = json!(rough);
        let why = refuse(&mut s, "routing.toolpath.pocket", p);
        assert!(why.contains(says), "{extra}: {why}");
    }
    // A pocket can't finish one cut after it, nor itself.
    let why = refuse(&mut s, "routing.toolpath.pocket", json!({"id": rough, "rest_from": finish}));
    assert!(why.contains("move it after"), "{why}");
    // Made an ordinary pocket again, it needs shapes of its own.
    let why = refuse(&mut s, "routing.toolpath.pocket", json!({"id": finish, "rest_from": null}));
    assert!(why.contains("`sources` is required"), "{why}");
}

#[test]
fn a_finishing_pocket_is_its_own_file_with_its_own_tool() {
    let (mut s, _, _, _) = roughed_and_finished();
    run(&mut s, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0}));
    let files = run(&mut s, "routing.export_gcode", json!({}))["files"].as_array().unwrap().clone();
    assert_eq!(files.len(), 2, "a file for each toolpath: {files:?}");
    for (file, tool) in files.iter().zip([": Big ====", ": Bit ===="]) {
        let gcode = file["gcode"].as_str().unwrap();
        assert_eq!(gcode.matches("==== tool").count(), 1, "one tool in {}:\n{gcode}", file["name"]);
        assert!(gcode.contains(tool), "{tool} in {}:\n{gcode}", file["name"]);
    }
}

#[test]
fn a_template_keeps_which_pocket_a_finishing_pocket_finishes() {
    let (mut s, sketch, rough, finish) = roughed_and_finished();
    let why = refuse(&mut s, "routing.template.save", json!({"toolpaths": [finish]}));
    assert!(why.contains("finishes Panel (roughing)"), "{why}");
    let template = run(&mut s, "routing.template.save", json!({}))["template"].clone();
    assert_eq!(template["toolpaths"][1]["finishes"], 0, "{template}");
    let loaded = run(&mut s, "routing.template.load", json!({"template": template, "sources": all_profiles(sketch)}));
    let made = loaded["toolpaths"].as_array().unwrap();
    let (new_rough, new_finish) = (&made[0], &made[1]);
    assert_ne!(new_rough["id"], rough);
    assert_eq!(new_finish["kind"]["rest_from"], new_rough["id"], "{loaded}");
    assert_eq!(new_finish["sources"], 0);
    let paths = run(&mut s, "routing.toolpath.paths", json!({"toolpath": new_finish["id"]}));
    assert!((paths["deepest"].as_f64().unwrap() - 7.0).abs() < 1e-9);
}

#[test]
fn a_finishing_pocket_is_never_merged() {
    let (mut s, sketch, rough, finish) = roughed_and_finished();
    // Another toolpath with the finishing pocket's bit, and the finish merged with it: cut where the
    // first of them is, it could come ahead of the rough pocket.
    let other = run(&mut s, "routing.toolpath.pocket", json!({"name": "Other", "tool": "Bit", "sources": all_profiles(sketch), "depth": 1.0}));
    let other = other["toolpath"]["id"].as_u64().unwrap();
    for order in ["listed", "shortest"] {
        let why = refuse(&mut s, "routing.toolpath.merge", json!({"toolpaths": [other, finish], "order": order}));
        assert!(why.contains("Panel (finishing) finishes another pocket"), "{why}");
    }
    // A merged toolpath is not made a finishing pocket either, even one after the rough pocket.
    let second = run(&mut s, "routing.toolpath.pocket", json!({"name": "Second", "tool": "Bit", "sources": all_profiles(sketch), "depth": 1.0}));
    let second = second["toolpath"]["id"].as_u64().unwrap();
    run(&mut s, "routing.toolpath.merge", json!({"toolpaths": [other, second]}));
    let why = refuse(&mut s, "routing.toolpath.pocket", json!({"id": second, "rest_from": rough}));
    assert!(why.contains("is merged"), "{why}");
}

#[test]
fn a_template_that_finishes_nothing_it_has_is_refused() {
    let (mut s, sketch, _, _) = roughed_and_finished();
    let template = run(&mut s, "routing.template.save", json!({}))["template"].clone();
    for (finishes, at) in [(json!(u64::MAX), 1), (json!(1), 1), (json!(-1), 1), (json!("0"), 1), (json!(0), 0)] {
        let mut bad = template.clone();
        bad["toolpaths"][at]["finishes"] = finishes.clone();
        let why = refuse(&mut s, "routing.template.load", json!({"template": bad, "sources": all_profiles(sketch)}));
        assert!(why.contains("finishes a toolpath that is not a pocket ahead of it"), "{finishes}: {why}");
    }
    // Finishing a profile.
    run(&mut s, "routing.toolpath.profile", json!({"name": "Edge", "tool": "Bit", "sources": all_profiles(sketch), "depth": 1.0}));
    let mut bad = run(&mut s, "routing.template.save", json!({"toolpaths": ["Edge", "Panel (roughing)"]}))["template"].clone();
    bad["toolpaths"][1]["finishes"] = json!(0);
    let why = refuse(&mut s, "routing.template.load", json!({"template": bad, "sources": all_profiles(sketch)}));
    assert!(why.contains("not a pocket ahead of it"), "{why}");
}
