//! `routing.*`: the Job Setup and Machine Setup read or written with the same call, and the
//! toolpath list with the state P3.3 leaves it in. A refused call leaves the design exactly what
//! it was; a write is one undo step, taken by the session like every other design edit.

use serde_json::{Value, json};

use solidcraft_doc::routing::RoutingJob;
use solidcraft_doc::routing_fingerprint::fingerprint;
use solidcraft_feature_routing::{Kind, ProfileParams, Setup, SourceRef, ToolpathDef, ToolpathId};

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
