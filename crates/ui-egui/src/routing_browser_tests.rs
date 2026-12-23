//! The Browser's Toolpaths folder (P6.2): the rows in cutting order with their state words, the
//! row menu's commands through the harness, the eyes' hidden overlay lines, and a running
//! regeneration's rows. The fixture is the routing overlay tests' `routed`: a double-sided sheet,
//! a Bit and a rectangle profile, not yet computed.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::routing_overlay::{RowStatus, drawn, drawn_for};
use crate::scenario::Harness;
use solidcraft_engine::feature_routing::{Regeneration, ToolpathId};

fn run(h: &mut Harness, id: &str, p: Value) -> Value {
    h.app.session.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A double-sided 100 × 50 sheet, a 3.175 mm Bit and a 40 × 10 rectangle at (10, 10), with an
/// outside profile 3 mm deep on side 1, not yet computed; and the toolpath's id.
fn routed() -> (Harness, u64) {
    let mut h = Harness::new();
    run(&mut h, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "job_type": "double_sided"}));
    run(&mut h, "routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "pass_depth": 3.0}));
    let sketch = run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].clone();
    run(&mut h, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 20]}));
    run(&mut h, "sketch.finish", json!({}));
    let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
    let made =
        run(&mut h, "routing.toolpath.profile", json!({"tool": "Bit", "sources": sources, "depth": 3.0, "ramp_angle_deg": 0.0, "material_side": 1}));
    (h, made["toolpath"]["id"].as_u64().unwrap())
}

/// The state one toolpath's row carries — the words the row draws, from the same build the
/// overlay's lines come from.
fn state_of(h: &Harness, id: u64) -> Option<RowStatus> {
    crate::routing_overlay::statuses(&h.app).iter().find(|s| s.id == id).map(|s| s.state)
}

/// The Browser's rows, by label, in the order they are drawn.
fn row_labels(h: &mut Harness) -> Vec<String> {
    let r = h.call("ui.browser", json!({}));
    r["result"]["rows"].as_array().into_iter().flatten().filter_map(|x| x["label"].as_str().map(str::to_string)).collect()
}

/// The folder lists the design's toolpaths in cutting order — a duplicate lands under the next
/// free name, right after the original — and each row carries its state.
#[test]
fn the_folder_lists_the_toolpaths_in_cutting_order() {
    let (mut h, id) = routed();
    run(&mut h, "routing.toolpath.duplicate", json!({"toolpath": "Profile 1"}));
    h.frames(2);
    let labels = row_labels(&mut h);
    let at = |want: &str| labels.iter().position(|l| l == want).unwrap_or_else(|| panic!("`{want}` among {labels:?}"));
    assert!(at("Toolpaths") < at("Profile 1") && at("Profile 1") < at("Profile 2"), "{labels:?}");
    let second = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[1].id.0;
    assert_eq!((state_of(&h, id), state_of(&h, second)), (Some(RowStatus::NeverComputed), Some(RowStatus::NeverComputed)));
}

/// A design change makes the row stale; the job's computation makes it up to date again.
#[test]
fn a_design_change_makes_a_row_stale() {
    let (mut h, id) = routed();
    assert_eq!(state_of(&h, id), Some(RowStatus::NeverComputed));
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(state_of(&h, id), Some(RowStatus::UpToDate));
    run(&mut h, "routing.toolpath.profile", json!({"id": id, "depth": 2.0}));
    assert_eq!(state_of(&h, id), Some(RowStatus::Stale));
}

/// A regeneration under way holds its queued rows as computing; once it finishes, the
/// fingerprints' truth takes over again (kept or not yet adopted — P6.5).
#[test]
fn a_running_regeneration_holds_its_rows_as_computing() {
    let (mut h, id) = routed();
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(state_of(&h, id), Some(RowStatus::UpToDate));
    // A job queued for this toolpath and not yet reached: the row says computing, whatever the
    // fingerprints say. No thread runs it; the job is only ever queued.
    let inputs = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0].inputs.clone().unwrap();
    let job = Arc::new(Regeneration::from_queue(&[(ToolpathId(id), inputs, ())]));
    h.app.session.routing_paths.start(Arc::clone(&job));
    assert_eq!(state_of(&h, id), Some(RowStatus::Computing));
    job.finish();
    assert_eq!(state_of(&h, id), Some(RowStatus::UpToDate), "a finished job says nothing; the fingerprints do");
}

/// The eye hides a toolpath's overlay lines and shows them again: the hidden set is the session's,
/// and the overlay's build follows it.
#[test]
fn the_eyes_hide_the_lines_and_they_come_back() {
    let (mut h, id) = routed();
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    assert_eq!(drawn(&h.app).len(), 1);
    let hidden: HashSet<u64> = [id].into_iter().collect();
    assert!(drawn_for(&h.app, &hidden).is_empty(), "the hidden set filters the build");
    assert_eq!(drawn_for(&h.app, &HashSet::new()).len(), 1);
    h.app.toolpath_eye.insert(id);
    assert!(drawn(&h.app).is_empty(), "the row's eye hides the lines");
    h.app.toolpath_eye.remove(&id);
    assert_eq!(drawn(&h.app).len(), 1);
}

/// The row menu: the toolpath's commands, the first row's Move Up greyed with a reason, and the
/// commands acting through the menu.
#[test]
fn the_rows_menu_commands_act_on_the_toolpath() {
    let (mut h, id) = routed();
    run(&mut h, "routing.toolpath.duplicate", json!({"toolpath": "Profile 1"}));
    h.frames(2);
    let menu_of = |h: &mut Harness, id: u64| {
        h.step(&json!({"click": {"handle": format!("row:toolpath:{id}")}, "button": "right"})).unwrap();
        crate::context_menu::items(&h.app, &h.app.menu.target)
    };
    let items = menu_of(&mut h, id);
    let item = |want: &str| {
        items
            .iter()
            .find(|i| i.label == want)
            .unwrap_or_else(|| panic!("`{want}` among {:?}", items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>()))
    };
    assert_eq!(item("Edit").id, "ui.toolpathEdit");
    assert!(item("Duplicate Toolpath").enabled && item("Rename").enabled && item("Regenerate").enabled && item("Delete").enabled);
    assert!(item("Leave Out of the G-code").enabled, "the toolpath is on");
    assert!(!item("Move Up").enabled, "the first toolpath cannot move up");
    assert!(item("Move Up").tip.is_some(), "the greyed item says why");
    assert!(item("Move Down").enabled, "a second toolpath follows");
    let reply = h.call("ui.menuPick", json!({"item": "Leave Out of the G-code"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(!h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0].enabled, "the menu left it out");
    // The toolpath left out offers Include; the last row's Move Down is greyed at the end.
    let items = menu_of(&mut h, id);
    assert!(items.iter().any(|i| i.label == "Include in the G-code" && i.enabled), "Include comes back");
    crate::context_menu::close(&mut h.app);
    let second = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[1].id.0;
    let items = menu_of(&mut h, second);
    let item = |want: &str| items.iter().find(|i| i.label == want).unwrap_or_else(|| panic!("`{want}`"));
    assert!(item("Move Up").enabled && !item("Move Down").enabled, "the last toolpath cannot move down");
    // Delete asks first.
    for (button, left) in [("dialog:cancel", 2), ("dialog:ok", 1)] {
        menu_of(&mut h, second);
        h.call("ui.menuPick", json!({"item": "Delete"}));
        h.frames(2);
        h.step(&json!({"click": {"handle": button}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.routing.as_ref().unwrap().job.toolpaths.len(), left, "{button}");
    }
}

/// A double-click on a row opens Edit: the toolpath dialog's form on its own parameters.
#[test]
fn a_double_click_opens_the_toolpath_for_editing() {
    let (mut h, id) = routed();
    h.frames(2);
    h.step(&json!({"click": {"handle": format!("row:toolpath:{id}")}, "double": true})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::RoutingToolpath(_))), "the edit form opened");
}
