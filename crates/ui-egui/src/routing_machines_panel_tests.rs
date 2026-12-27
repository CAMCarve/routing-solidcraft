use std::sync::{Mutex, MutexGuard};

use serde_json::{Value, json};
use solidcraft_engine::feature_routing::starter_ids::machine as starter_machine;
use solidcraft_engine::schema::routing::MachineState;

use crate::scenario::{Harness, HeldFile};

/// The machine library is one file per user, so the tests that change it take turns. Each holds
/// the file as it was and puts it back when it ends ([`HeldFile`]), so a run without a private
/// `HOME` leaves the user's machines as they were.
pub(crate) static DATABASE: Mutex<()> = Mutex::new(());

/// The panel's test: the harness, its turn at the library, and the library held as it was.
type Opened = (Harness, MutexGuard<'static, ()>, HeldFile);

/// The panel open in a design with one tool; `None` where the system has no data folder.
fn opened() -> Option<Opened> {
    let dir = solidcraft_engine::recovery::data_dir()?;
    let turn = DATABASE.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(&dir).ok()?;
    let held = HeldFile::hold(dir.join("machines.json")).expect("the machine library is held before a test changes it");
    let mut h = Harness::new();
    h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0})).unwrap();
    h.app.session.execute("routing.tool.add", &json!({"name": "Flat", "kind": "end_mill", "diameter": 6.35})).unwrap();
    h.app.session.execute("routing.machine.restore_starters", &json!({})).unwrap();
    h.call("ui.resize", json!({"width": 1280, "height": 800}));
    h.step(&json!({"start": "routing.machine.list"})).unwrap();
    h.frames(4);
    h.app
        .run_panel_command(
            "panel.resize",
            &json!({"target": {"type": "instance", "id": "machines"}, "size": {"width": 470, "height": 560}, "thickness_only": true}),
        )
        .unwrap();
    h.frames(4);
    Some((h, turn, held))
}

fn listed(h: &mut Harness) -> Vec<MachineState> {
    let reply = h.app.session.execute("routing.machine.list", &json!({})).unwrap();
    serde_json::from_value(reply["machines"].clone()).unwrap()
}

fn add(h: &mut Harness, params: Value) -> String {
    let name = params["name"].as_str().unwrap().to_string();
    let _ = h.app.session.execute("routing.machine.delete", &json!({ "machine": name }));
    h.app.run("routing.machine.add", params).unwrap()["machine"].as_str().unwrap().to_string()
}

fn pick(h: &mut Harness, item: &str, id: &str) {
    h.call("ui.menu", json!({"x": 400.0, "y": 400.0, "target": {"type": "machine", "id": id}}));
    h.frames(2);
    h.call("ui.menuPick", json!({ "item": item }));
    h.frames(2);
}

fn find(h: &mut Harness, text: &str) {
    h.step(&json!({"click": {"handle": "routing-machines:find"}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({ "text": text })).unwrap();
    h.frames(2);
}

#[test]
fn the_panel_finds_a_machine_by_its_name_and_filters_by_spindle_and_laser() {
    let Some((mut h, _turn, _held)) = opened() else { return };
    assert!(h.app.routing_machines_panel.is_some(), "ui.start of routing.machine.list opens the panel");
    assert!(h.widget("Generic GRBL router").is_some() && h.widget("xTool D1 Pro").is_some(), "the starter machines are listed");
    h.step(&json!({"click": {"handle": "routing-machines:filter"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "routing-machines:filter:spindle"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "routing-machines:filter"}})).unwrap();
    h.frames(2);
    assert!(h.widget("Generic GRBL router").is_some());
    assert!(h.widget("xTool D1 Pro").is_none(), "the laser is filtered out");
    h.step(&json!({"click": {"handle": "routing-machines:filter"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "routing-machines:filter:all"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "routing-machines:filter"}})).unwrap();
    h.frames(2);
    assert!(h.widget("xTool D1 Pro").is_some(), "All machines brings the list back");
    find(&mut h, "d1");
    assert!(h.widget("xTool D1 Pro").is_some());
    assert!(h.widget("Generic GRBL router").is_none());
}

#[test]
fn new_makes_a_machine_and_edit_changes_it() {
    let Some((mut h, _turn, _held)) = opened() else { return };
    let _ = h.app.session.execute("routing.machine.delete", &json!({"machine": "Panel test plasma"}));
    let undo = h.app.session.undo.len();
    h.step(&json!({"widget": "New Machine"})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::RoutingMachine(_))));
    h.step(&json!({"click": {"handle": "dialog:routing_machine:name"}})).unwrap();
    h.step(&json!({"text": "Panel test plasma"})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:routing_machine:spindle"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:routing_machine:travel_x"}})).unwrap();
    h.step(&json!({"text": "1200"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "OK"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let made = listed(&mut h).into_iter().find(|m| m.name == "Panel test plasma").expect("OK made the machine");
    assert!(made.spindle && made.travel_x == Some(1200.0));
    assert_eq!(h.app.session.undo.len(), undo, "the library is not the design's");
    h.frames(2);
    assert_eq!(h.app.routing_machines_panel.as_ref().unwrap().picked.as_deref(), Some(made.id.as_str()), "the pick follows it");

    pick(&mut h, "ui.machineEdit", &made.id);
    h.step(&json!({"click": {"handle": "dialog:routing_machine:notes"}})).unwrap();
    h.step(&json!({"text": "Table full"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget": "OK"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let now = listed(&mut h).into_iter().find(|m| m.id == made.id).unwrap();
    assert_eq!(now, MachineState { notes: "Table full".into(), ..now.clone() });
    h.app.run("routing.machine.delete", json!({"machine": made.id})).unwrap();
}

#[test]
fn delete_asks_first_and_names_the_tools_with_data() {
    let Some((mut h, _turn, _held)) = opened() else { return };
    let id = add(&mut h, json!({"name": "Panel test plasma", "spindle": true}));
    let flat = h.app.session.doc.routing.as_ref().unwrap().tools.tools[0].id.clone();
    // The job picks the machine, so the tool's cutting data knows it by its name.
    h.app.session.execute("routing.machine_setup", &json!({"machine": "Panel test plasma"})).unwrap();
    let data = json!({"tool": flat, "feed": 900.0, "plunge_feed": 300.0, "rpm": 16000.0, "pass_depth": 1.0});
    h.app.session.execute("routing.tool.edit", &data).unwrap();
    h.frames(3);
    pick(&mut h, "ui.machineDelete", &id);
    let m = listed(&mut h).into_iter().find(|m| m.id == id).expect("the first Delete only asks");
    let ask = super::delete_ask(&h.app, &m);
    assert!(ask.contains("Flat"), "{ask}");
    let tools = h.app.session.doc.routing.as_ref().unwrap().tools.clone();
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    h.frames(2);
    assert!(listed(&mut h).iter().any(|m| m.id == id), "Cancel keeps it");
    pick(&mut h, "ui.machineDelete", &id);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.frames(2);
    assert!(listed(&mut h).iter().all(|m| m.id != id), "the confirmation removes it");
    assert_eq!(h.app.session.doc.routing.as_ref().unwrap().tools, tools, "the tools keep their data");
}

#[test]
fn the_arrows_walk_the_rows_and_enter_edits() {
    let Some((mut h, _turn, _held)) = opened() else { return };
    let picked = |h: &Harness| h.app.routing_machines_panel.as_ref().unwrap().picked.clone().unwrap_or_default();
    h.step(&json!({"click": {"handle": format!("machine:{}", starter_machine::GENERIC_GRBL_ROUTER)}})).unwrap();
    h.frames(2);
    assert_eq!(picked(&h), starter_machine::GENERIC_GRBL_ROUTER);
    h.step(&json!({"key": "ArrowDown"})).unwrap();
    h.frames(2);
    assert_eq!(picked(&h), starter_machine::XTOOL_D1_PRO, "Down moves the pick to the next row drawn");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::RoutingMachine(_))), "Enter edits it");
}

/// A machine another client adds shows in the open panel; Copy picks the copy.
#[test]
fn the_panel_follows_changes_made_elsewhere() {
    let Some((mut h, _turn, _held)) = opened() else { return };
    let id = add(&mut h, json!({"name": "Panel test gantry", "spindle": true}));
    h.frames(3);
    assert!(super::holds(&h.app, &id));
    pick(&mut h, "ui.machineCopy", &id);
    let copy = h.app.routing_machines_panel.as_ref().unwrap().picked.clone().unwrap();
    assert_ne!(copy, id);
    assert_eq!(listed(&mut h).iter().find(|m| m.id == copy).unwrap().name, "Panel test gantry copy");
    for id in [id, copy] {
        h.app.run("routing.machine.delete", json!({"machine": id})).unwrap();
    }
}

/// Restore Starters brings back what was deleted and says what another machine's name kept out.
/// The machine it leaves out holds the starter's name on purpose; the test ends with both
/// starters back in the library, as `restore_starters` left it.
#[test]
fn restore_starters_says_what_it_added_and_what_it_left() {
    let Some((mut h, _turn, _held)) = opened() else { return };
    // A machine of the test's own under the laser's name, with an id of its own: `add` gives a new
    // machine the name's own id — the starter's, once the starter is deleted — and the restore
    // would take it for the starter itself, so the library is written directly. The test holds
    // the file (`opened`), which puts the user's library back when it ends. Version 1 is the
    // machine library's; the machine's own fields default.
    let dir = solidcraft_engine::recovery::data_dir().unwrap();
    std::fs::write(
        dir.join("machines.json"),
        r#"{"version": 1, "machines": [{"id": "panel-test-laser", "name": "xTool D1 Pro", "spindle": false, "laser": true}]}"#,
    )
    .unwrap();
    h.frames(2);
    crate::routing_shared::press_header(&mut h, "machines", "restore");
    h.frames(3);
    let note = h.app.routing_machines_panel.as_ref().unwrap().note.clone().expect("the panel says what it did");
    assert!(note.contains("Restored: Generic GRBL router"), "{note}");
    assert!(note.contains("xTool D1 Pro was left out"), "{note}");
    h.app.run("routing.machine.delete", json!({"machine": "panel-test-laser"})).unwrap();
    crate::routing_shared::press_header(&mut h, "machines", "restore");
    h.frames(3);
    let note = h.app.routing_machines_panel.as_ref().unwrap().note.clone().unwrap();
    assert!(note.starts_with("Restored: xTool D1 Pro"), "{note}");
    let machines = listed(&mut h);
    assert!(machines.iter().any(|m| m.id == starter_machine::XTOOL_D1_PRO), "the laser starter is back");
    assert!(machines.iter().any(|m| m.id == starter_machine::GENERIC_GRBL_ROUTER), "the router starter is back");
    assert!(!machines.iter().any(|m| m.id == "panel-test-laser"), "the machine of the test is gone");
}

/// The form shows the spindle's rows only for a machine with a spindle, and the laser's only for
/// one with a laser; a hidden row keeps its value.
#[test]
fn the_form_shows_the_spindle_and_laser_rows_a_machine_has() {
    let Some((mut h, _turn, _held)) = opened() else { return };
    pick(&mut h, "ui.machineEdit", starter_machine::XTOOL_D1_PRO);
    h.frames(2);
    assert!(h.widget("S at full power").is_some(), "the laser's rows show for a laser");
    assert!(h.widget("After spindle start").is_none(), "no spindle rows for a laser alone");
    h.step(&json!({"click": {"handle": "dialog:routing_machine:spindle"}})).unwrap();
    h.frames(2);
    assert!(h.widget("After spindle start").is_some(), "turning the spindle on shows its rows");
    h.step(&json!({"click": {"handle": "dialog:routing_machine:laser"}})).unwrap();
    h.frames(2);
    assert!(h.widget("S at full power").is_none(), "turning the laser off hides its rows");
    let crate::dialogs::Kind::RoutingMachine(form) = &h.app.dialog.as_ref().unwrap().kind else { panic!("the form is open") };
    let sent = crate::dialogs_routing_machine::commands(form).unwrap();
    assert_eq!(sent[0].1, json!({"machine": starter_machine::XTOOL_D1_PRO, "spindle": true, "laser": false}), "a hidden row keeps its value");
}

/// The "this job" chip follows the job's machine as the job picks it, and back on undo.
#[test]
fn the_job_chip_follows_a_pick_and_its_undo() {
    let Some((mut h, _turn, _held)) = opened() else { return };
    let chip = |h: &Harness| h.app.routing_machines_panel.as_ref().unwrap().design_machine.clone();
    h.app.run("routing.machine_setup", json!({"machine": starter_machine::XTOOL_D1_PRO})).unwrap();
    h.frames(2);
    assert_eq!(chip(&h).as_deref(), Some("xTool D1 Pro"));
    assert!(h.app.routing_machines_panel.as_ref().unwrap().machines.iter().any(|m| super::names_machine("XTOOL D1 PRO", m)));
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert_eq!(chip(&h), None, "undo takes the pick back, and the chip with it");
}

/// The card the Routing libraries are docked in, when the layout shows it: where it is drawn and
/// its tabs.
fn libraries_card(h: &Harness) -> Option<(egui::Rect, Vec<String>)> {
    let frame = h.app.universal_panel_frame()?;
    let layout = h.app.panel_runtime.as_ref()?.runtime().layout().layout();
    let section = layout.sections.iter().find(|s| s.tabs.iter().any(|tab| ["tools", "materials", "machines"].contains(&tab.0.as_str())))?;
    let drawn = frame.layout.sections.iter().find(|s| section.tabs.contains(&s.instance))?;
    Some((crate::panel_runtime::egui_rect(drawn.outer), section.tabs.iter().map(|tab| tab.0.clone()).collect()))
}

/// The three libraries open as tabs of one card on the right, inside the window at 1280 × 720 and
/// in a small one, so the model stays in view; another tab hides them, and they come back where
/// they were.
#[test]
fn the_libraries_dock_together_and_leave_with_the_routing_tab() {
    let Some((mut h, _turn, _held)) = opened() else { return };
    let _materials = crate::routing_materials_panel::tests::DATABASE.lock().unwrap_or_else(|e| e.into_inner());
    for (width, height) in [(1280, 720), (900, 600)] {
        h.call("ui.resize", json!({"width": width, "height": height}));
        for start in ["routing.library.list", "routing.material.list", "routing.machine.list"] {
            h.step(&json!({ "start": start })).unwrap();
            h.frames(6);
        }
        assert_eq!(h.app.ui.tab, "ROUTING");
        let (card, mut tabs) = libraries_card(&h).unwrap_or_else(|| panic!("the libraries are shown at {width} × {height}"));
        tabs.sort();
        assert_eq!(tabs, ["machines", "materials", "tools"], "one card holds the three");
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, height as f32));
        assert!(window.contains_rect(card), "{card:?} is inside the {width} × {height} window");
        assert!(
            card.right() > width as f32 - 20.0 && card.width() < width as f32 * 0.6,
            "{card:?} is docked at the right, leaving the model in view"
        );
        // Another tab hides them; the Routing tab brings them back where they were.
        h.app.ui.tab = "MODEL".into();
        h.frames(6);
        assert!(libraries_card(&h).is_none(), "the Model tab shows no Routing library");
        assert!(h.app.routing_tools_panel.is_some(), "hidden, not closed");
        h.app.ui.tab = "ROUTING".into();
        h.frames(6);
        assert_eq!(libraries_card(&h).map(|(rect, _)| rect), Some(card), "they come back where they were");
    }
}

/// The header holds New and the ⋯ menu the library's other actions; nothing is left out.
#[test]
fn the_headers_hold_every_library_action() {
    let h = Harness::new();
    let ids = |actions: Vec<crate::routing_shared::HeaderAction>| actions.into_iter().map(|a| a.id).collect::<Vec<_>>();
    assert_eq!(ids(crate::routing_tools_panel::header_actions(&h.app)), ["new", "library-open", "library-new", "library-import", "library-save"]);
    assert_eq!(ids(crate::routing_machines_panel::header_actions(&h.app)), ["new", "import", "export", "restore"]);
    assert_eq!(ids(crate::routing_materials_panel::header_actions(&h.app)), ["new", "import", "restore"]);
    // Save is off in a design with no tools, and says why.
    let save = crate::routing_tools_panel::header_actions(&h.app).into_iter().find(|a| a.id == "library-save").unwrap();
    assert!(save.why.is_some(), "nothing to save");
}
