use serde_json::json;
use solidcraft_engine::feature_routing::{ToolKind, starter_materials};

use super::*;
use crate::scenario::Harness;

fn setup(material: &str) -> Harness {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width": 1280, "height": 1300}));
    h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": material})).unwrap();
    h.app.session.execute("routing.machine_setup", &json!({"machine_name": "Shop"})).unwrap();
    h
}

fn job_material(h: &Harness) -> Option<String> {
    h.app.session.doc.routing.as_ref().unwrap().setup.material_name.clone()
}

fn pick_in_form(h: &mut Harness, label: &str) {
    h.step(&json!({"click": {"handle": "dialog:routing_job:material_name"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": format!("dialog:Material:{label}")}})).unwrap();
    h.frames(2);
}

#[test]
fn the_choices_keep_the_name_held_and_say_when_the_database_lacks_it() {
    crate::i18n::install();
    let db = starter_materials().materials;
    let c = Choices::new(&db, &["Acrylic", "Unobtainium", "unobtainium"], true);
    assert_eq!((c.names[0].as_str(), c.labels[0].as_str()), ("", "No material"));
    assert_eq!((c.names[1].as_str(), c.labels[1].as_str()), ("Unobtainium", "Unobtainium — not in database"));
    assert_eq!(c.names.len(), db.len() + 2, "each material once");
    let at = c.place("acrylic").unwrap();
    assert_eq!((c.names[at].as_str(), c.labels[at].as_str()), ("Acrylic", "Cast acrylic"), "the job's own word for it stays");
    assert_eq!(c.headings.first(), Some(&(2, "Wood".to_string())));
    assert!(Choices::new(&db, &[], false).place("").is_none());
}

/// OK on an unchanged form keeps a material the database doesn't have, and a pick gives the job
/// the database's.
#[test]
fn the_job_setup_picks_its_material_from_the_database() {
    let mut h = setup("Unobtainium");
    for (pick, then) in [(None, "Unobtainium"), (Some("Hardwood"), "Hardwood")] {
        h.app.start("routing.job_setup");
        h.frames(3);
        if let Some(label) = pick {
            pick_in_form(&mut h, label);
        }
        h.step(&json!({"widget": "OK"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert_eq!(job_material(&h).as_deref(), Some(then));
    }
    assert!(h.app.session.doc.routing.as_ref().unwrap().setup.material.is_some(), "the design keeps its copy");
}

#[test]
fn the_chips_change_the_jobs_material() {
    let (start, chip) = ("routing.library.list", "routing-tools:chip:material");
    let mut h = setup("MDF");
    h.step(&json!({ "start": start })).unwrap();
    h.frames(4);
    let undo = h.app.session.undo.len();
    h.step(&json!({"click": {"handle": chip}})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"handle": format!("{chip}:Hardwood")}})).unwrap();
    h.frames(3);
    assert_eq!(job_material(&h).as_deref(), Some("Hardwood"), "{chip}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert_eq!(h.app.session.doc.routing.as_ref().unwrap().setup.job.as_ref().unwrap().width, 100.0, "the rest of the job stays");
}

/// The Job Setup has no Manage Materials button: the Materials panel is on the ribbon. New Material
/// in the panel, with the form open, gives the form back as it was left, with the material just made.
#[test]
fn new_material_beside_the_job_setup_gives_it_back() {
    if solidcraft_engine::recovery::data_dir().is_none() {
        return;
    }
    let _turn = crate::routing_materials_panel::tests::DATABASE.lock().unwrap_or_else(|e| e.into_inner());
    let name = "Pick test wax";
    let mut h = setup("MDF");
    let _ = h.app.session.execute("routing.material.delete", &json!({ "material": name }));
    h.step(&json!({"start": "routing.material.list"})).unwrap();
    h.frames(4);
    assert!(h.app.routing_materials_panel.is_some(), "the panel is open");
    h.app.start("routing.job_setup");
    h.frames(3);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::RoutingSetup(_))), "the Job Setup is open");
    assert!(crate::scenario::handle_at("dialog:routing_job:manage").is_none(), "with no Manage Materials button");
    // The panel's New Material, as its header runs it: the form open beside the panel covers the
    // header's right end, where the button is.
    crate::routing_materials_panel::header_action(&mut h.app, crate::routing_shared::NEW);
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:routing_material:name"}})).unwrap();
    h.step(&json!({ "text": name })).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "OK"})).unwrap();
    h.settle();
    h.frames(3);
    let Some(Kind::RoutingSetup(s)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the Job Setup comes back") };
    assert_eq!(s.name, name);
    h.app.run("routing.material.delete", json!({ "material": name })).unwrap();
}

fn tool_form(h: &mut Harness) -> &mut crate::dialogs_routing_tool::EditTool {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::RoutingToolEdit(s)) => s,
        _ => panic!("no tool form"),
    }
}

fn show(h: &mut Harness, label: &str) {
    h.step(&json!({"click": {"handle": "dialog:routing_tool:material"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": format!("dialog:Material:{label}")}})).unwrap();
    h.frames(2);
    assert_eq!(tool_form(h).material, label);
}

/// The tool form shows each material's own data, keeps what was typed for one while another is
/// shown, and OK writes both in one undo step. The job's material stays as it was.
#[test]
fn the_tool_form_edits_the_data_of_any_material() {
    let mut h = setup("MDF");
    h.app
        .session
        .execute(
            "routing.tool.add",
            &json!({"name": "Flat", "diameter": 6.35, "feed": 1000.0, "plunge_feed": 300.0, "rpm": 18000.0, "pass_depth": 1.5}),
        )
        .unwrap();
    let id = h.app.session.doc.routing.as_ref().unwrap().tools.tools[0].id.clone();
    assert!(crate::dialogs_routing_tool::open_edit(&mut h.app, &id));
    h.frames(3);
    assert_eq!(tool_form(&mut h).material, "MDF", "it opens on the job's material");
    tool_form(&mut h).feed = 1111.0;
    h.frames(2);
    show(&mut h, "Softwood");
    assert_eq!(tool_form(&mut h).feed, 1000.0, "the tool's numbers, not the ones typed for MDF");
    tool_form(&mut h).feed = 222.0;
    show(&mut h, "Hardwood");
    show(&mut h, "Softwood");
    assert_eq!(tool_form(&mut h).feed, 222.0, "what was typed for it comes back");
    let undo = h.app.session.undo.len();
    h.step(&json!({"widget": "OK"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let tool = &h.app.session.doc.routing.as_ref().unwrap().tools.tools[0];
    let feeds: Vec<(&str, f64)> = tool.cutting.iter().map(|c| (c.material.as_str(), c.feed)).collect();
    assert_eq!(feeds, [("MDF", 1111.0), ("Softwood", 222.0)], "and nothing for Hardwood, which was only looked at");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert_eq!(job_material(&h).as_deref(), Some("MDF"));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.routing.as_ref().unwrap().tools.tools[0].cutting.len(), 1, "one Undo takes both back");
}

#[test]
fn a_lasers_form_has_its_power_and_passes() {
    let mut h = setup("MDF");
    h.app
        .session
        .execute("routing.tool.add", &json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 600.0, "power_pct": 80.0, "passes": 2}))
        .unwrap();
    let id = h.app.session.doc.routing.as_ref().unwrap().tools.tools[0].id.clone();
    assert!(crate::dialogs_routing_tool::open_edit(&mut h.app, &id));
    h.frames(3);
    let s = tool_form(&mut h);
    assert_eq!((s.kind, s.power_pct, s.passes, s.air_assist), (ToolKind::Laser, 80.0, 2, false));
    (s.power_pct, s.passes, s.air_assist) = (60.0, 3, true);
    h.frames(2);
    h.step(&json!({"widget": "OK"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let c = &h.app.session.doc.routing.as_ref().unwrap().tools.tools[0].cutting[0];
    assert_eq!((c.power_pct, c.passes, c.air_assist), (60.0, 3, true));
}

/// A laser whose power was never set opens at 0 and OK refuses it, so a rename can't give it full
/// power.
#[test]
fn a_lasers_missing_power_is_never_guessed() {
    let mut h = setup("MDF");
    h.app
        .session
        .execute("routing.tool.add", &json!({"name": "Diode", "kind": "laser", "diameter": 0.1, "feed": 600.0, "power_pct": 100.0, "passes": 1}))
        .unwrap();
    let id = h.app.session.doc.routing.as_ref().unwrap().tools.tools[0].id.clone();
    let mut doc = (*h.app.session.doc).clone();
    doc.routing.as_mut().unwrap().tools.tools[0].cutting[0].power_pct = 0.0;
    h.app.session.doc = std::sync::Arc::new(doc);
    assert!(crate::dialogs_routing_tool::open_edit(&mut h.app, &id));
    h.frames(3);
    assert_eq!(tool_form(&mut h).power_pct, 0.0);
    tool_form(&mut h).name = "Renamed".into();
    h.step(&json!({"widget": "OK"})).unwrap();
    h.settle();
    let error = h.app.dialog.as_ref().and_then(|d| d.error.clone()).expect("the form stays open with the reason");
    assert!(error.contains("power_pct"), "{error}");
    assert_eq!(h.app.session.doc.routing.as_ref().unwrap().tools.tools[0].name, "Diode");
}
