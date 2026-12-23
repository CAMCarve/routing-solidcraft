use std::sync::{Mutex, MutexGuard};

use serde_json::{Value, json};
use solidcraft_engine::feature_routing::Material;
use solidcraft_engine::feature_routing::starter_ids::material as starter_material;

use crate::scenario::Harness;

/// The database is one file per user, so the tests that change it take turns. Each makes and
/// removes materials of its own and leaves the rest alone.
pub(crate) static DATABASE: Mutex<()> = Mutex::new(());

/// The panel open in a design whose job is in MDF and whose one tool has cutting data for it;
/// `None` where the system has no data folder.
fn opened() -> Option<(Harness, MutexGuard<'static, ()>)> {
    solidcraft_engine::recovery::data_dir()?;
    let turn = DATABASE.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = Harness::new();
    h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"})).unwrap();
    h.app.session.execute("routing.tool.add", &json!({"name": "Flat", "kind": "end_mill", "diameter": 6.35})).unwrap();
    h.app.session.execute("routing.material.restore_starters", &json!({})).unwrap();
    h.call("ui.resize", json!({"width": 1280, "height": 800}));
    h.step(&json!({"start": "routing.material.list"})).unwrap();
    h.frames(4);
    h.app
        .run_panel_command(
            "panel.resize",
            &json!({"target": {"type": "instance", "id": "materials"}, "size": {"width": 470, "height": 560}, "thickness_only": true}),
        )
        .unwrap();
    h.frames(4);
    Some((h, turn))
}

fn listed(h: &mut Harness) -> Vec<Material> {
    let reply = h.app.session.execute("routing.material.list", &json!({})).unwrap();
    serde_json::from_value(reply["materials"].clone()).unwrap()
}

fn add(h: &mut Harness, params: Value) -> String {
    let name = params["name"].as_str().unwrap().to_string();
    let _ = h.app.session.execute("routing.material.delete", &json!({ "material": name }));
    h.app.run("routing.material.add", params).unwrap()["material"].as_str().unwrap().to_string()
}

fn pick(h: &mut Harness, item: &str, id: &str) {
    h.call("ui.menu", json!({"x": 400.0, "y": 400.0, "target": {"type": "material", "id": id}}));
    h.frames(2);
    h.call("ui.menuPick", json!({ "item": item }));
    h.frames(2);
}

fn find(h: &mut Harness, text: &str) {
    h.step(&json!({"click": {"handle": "routing-materials:find"}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({ "text": text })).unwrap();
    h.frames(2);
}

#[test]
fn the_panel_finds_a_material_by_any_of_its_names_and_filters_by_category() {
    let Some((mut h, _turn)) = opened() else { return };
    assert!(h.app.routing_materials_panel.is_some(), "ui.start of routing.material.list opens the panel");
    assert!(h.widget("MDF").is_some() && h.widget("Baltic birch plywood").is_some(), "the starter materials are listed");
    find(&mut h, "plexi");
    assert!(h.widget("Cast acrylic").is_some(), "Plexiglass is one of its other names");
    assert!(h.widget("MDF").is_none());
    find(&mut h, "a");
    h.step(&json!({"click": {"handle": "routing-materials:filter"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "routing-materials:filter:metal"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "routing-materials:filter"}})).unwrap();
    h.frames(2);
    assert!(h.widget("Aluminium").is_some());
    assert!(h.widget("Cast acrylic").is_none(), "plastics are filtered out");
}

#[test]
fn new_makes_a_material_and_edit_changes_it() {
    let Some((mut h, _turn)) = opened() else { return };
    let _ = h.app.session.execute("routing.material.delete", &json!({"material": "Panel test cork"}));
    let undo = h.app.session.undo.len();
    h.step(&json!({"widget": "New Material"})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::RoutingMaterial(_))));
    h.step(&json!({"click": {"handle": "dialog:routing_material:name"}})).unwrap();
    h.step(&json!({"text": "Panel test cork"})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:routing_material:thicknesses"}})).unwrap();
    h.step(&json!({"text": "3, 1/4 in"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "OK"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let made = listed(&mut h).into_iter().find(|m| m.name == "Panel test cork").expect("OK made the material");
    assert_eq!(made.thicknesses, [3.0, 6.35]);
    assert_eq!(h.app.session.undo.len(), undo, "the database is not the design's");
    h.frames(2);
    assert_eq!(h.app.routing_materials_panel.as_ref().unwrap().picked.as_deref(), Some(made.id.as_str()), "the pick follows it");

    pick(&mut h, "ui.materialEdit", &made.id);
    h.step(&json!({"click": {"handle": "dialog:routing_material:notes"}})).unwrap();
    h.step(&json!({"text": "Crumbles"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "OK"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let now = listed(&mut h).into_iter().find(|m| m.id == made.id).unwrap();
    assert_eq!(now, Material { notes: "Crumbles".into(), ..made.clone() });
    h.app.run("routing.material.delete", json!({"material": made.id})).unwrap();
}

#[test]
fn delete_asks_first_and_names_the_tools_with_data() {
    let Some((mut h, _turn)) = opened() else { return };
    let id = add(&mut h, json!({"name": "Panel test slate", "other_names": ["Panel test shale"]}));
    let flat = h.app.session.doc.routing.as_ref().unwrap().tools.tools[0].id.clone();
    // The tool knows the material by its other name.
    h.app.session.execute("routing.job_setup", &json!({"material_name": "Panel test shale"})).unwrap();
    let data = json!({"tool": flat, "feed": 900.0, "plunge_feed": 300.0, "rpm": 16000.0, "pass_depth": 1.0});
    h.app.session.execute("routing.tool.edit", &data).unwrap();
    h.frames(3);
    pick(&mut h, "ui.materialDelete", &id);
    let m = listed(&mut h).into_iter().find(|m| m.id == id).expect("the first Delete only asks");
    let ask = super::delete_ask(&h.app, &m);
    assert!(ask.contains("Flat"), "{ask}");
    let tools = h.app.session.doc.routing.as_ref().unwrap().tools.clone();
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    h.frames(2);
    assert!(listed(&mut h).iter().any(|m| m.id == id), "Cancel keeps it");
    pick(&mut h, "ui.materialDelete", &id);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(2);
    assert!(listed(&mut h).iter().all(|m| m.id != id), "the confirmation removes it");
    assert_eq!(h.app.session.doc.routing.as_ref().unwrap().tools, tools, "the tools keep their data");
}

#[test]
fn the_arrows_walk_the_rows_and_enter_edits() {
    let Some((mut h, _turn)) = opened() else { return };
    let picked = |h: &Harness| h.app.routing_materials_panel.as_ref().unwrap().picked.clone().unwrap_or_default();
    find(&mut h, "acrylic");
    h.step(&json!({"click": {"handle": format!("material:{}", starter_material::CAST_ACRYLIC)}})).unwrap();
    h.frames(2);
    assert_eq!(picked(&h), starter_material::CAST_ACRYLIC);
    h.step(&json!({"key": "ArrowDown"})).unwrap();
    h.frames(2);
    assert_eq!(picked(&h), starter_material::EXTRUDED_ACRYLIC, "Down moves the pick to the next row drawn");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::RoutingMaterial(_))), "Enter edits it");
}

/// A material another client adds shows in the open panel; Copy picks the copy.
#[test]
fn the_panel_follows_changes_made_elsewhere() {
    let Some((mut h, _turn)) = opened() else { return };
    let id = add(&mut h, json!({"name": "Panel test linoleum"}));
    h.frames(3);
    assert!(super::holds(&h.app, &id));
    pick(&mut h, "ui.materialCopy", &id);
    let copy = h.app.routing_materials_panel.as_ref().unwrap().picked.clone().unwrap();
    assert_ne!(copy, id);
    assert_eq!(listed(&mut h).iter().find(|m| m.id == copy).unwrap().name, "Panel test linoleum copy");
    for id in [id, copy] {
        h.app.run("routing.material.delete", json!({"material": id})).unwrap();
    }
}

/// CAMCarve/routing#42: Import picks a file, adds its materials to the user's and says what it did;
/// a cancel does nothing, and a file that is no material database is refused in the panel.
#[test]
fn import_adds_a_picked_files_materials_and_says_what_it_left() {
    use std::sync::Arc;
    let Some((mut h, _turn)) = opened() else { return };
    let _ = h.app.session.execute("routing.material.delete", &json!({"material": "Panel test felt"}));
    let file = h.dir.join("shop.json");
    let text = json!({"version": 1, "materials": [{"id": "panel-test-felt", "name": "Panel test felt"}, {"id": "theirs", "name": "Plexiglass"}]});
    std::fs::write(&file, text.to_string()).unwrap();
    let answer: Arc<Mutex<Option<String>>> = Arc::default();
    let given = answer.clone();
    h.app.services.pick_file = Some(Box::new(move |_, exts, _| {
        assert_eq!(exts, ["json"]);
        Box::pin(std::future::ready(given.lock().unwrap().clone()))
    }));
    let import = |h: &mut Harness, path: Option<String>| {
        *answer.lock().unwrap() = path;
        h.step(&json!({"click": {"handle": "routing-materials:import"}})).unwrap();
        h.frames(4);
        let d = h.app.routing_materials_panel.as_ref().unwrap();
        (d.note.clone(), d.error.clone())
    };
    let before = listed(&mut h);
    let undo = h.app.session.undo.len();
    assert_eq!(import(&mut h, None), (None, None), "a cancel does nothing");
    assert_eq!(listed(&mut h), before);

    let (note, error) = import(&mut h, Some(file.to_string_lossy().into_owned()));
    assert_eq!(error, None);
    let note = note.expect("the panel says what it did");
    assert!(note.starts_with("Imported: Panel test felt\n") && note.contains("Plexiglass was left out: Cast acrylic"), "{note}");
    assert!(super::holds(&h.app, "panel-test-felt"), "the panel lists it");
    assert_eq!(h.app.session.undo.len(), undo, "the database is not the design's");

    let (note, _) = import(&mut h, Some(file.to_string_lossy().into_owned()));
    assert!(note.unwrap().starts_with("Nothing new to import"));
    std::fs::write(&file, "{}").unwrap();
    let (note, error) = import(&mut h, Some(file.to_string_lossy().into_owned()));
    assert!(note.is_none() && error.unwrap().contains("holds no materials"));
    h.app.run("routing.material.delete", json!({"material": "panel-test-felt"})).unwrap();
}
