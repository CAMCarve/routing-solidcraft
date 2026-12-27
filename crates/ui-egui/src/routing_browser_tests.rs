//! The Browser's Toolpaths folder: the rows in cutting order with their state words, the row menu's
//! commands through the harness, the eyes' hidden overlay lines, a running regeneration's rows,
//! the times and attention the folder row adds up, and the folder's own menu.
//! The fixture is the routing overlay tests' `routed`: a double-sided sheet, a Bit and a rectangle
//! profile, not yet computed.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::routing_overlay::{RowStatus, drawn, drawn_for};
use crate::scenario::Harness;
use solidcraft_engine::Sel;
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

/// A regeneration under way holds its queued rows as computing; once it finishes, the fingerprints'
/// truth takes over again (kept or not yet adopted).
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

/// A 100 × 50 × 18 sheet cut from one side, a 6.35 mm Bit and a 40 × 10 rectangle; and the
/// sketch's id. The deep-cut tests need a single-sided job: 25 mm into 18 mm reaches the bed.
fn single_sided() -> (Harness, u64) {
    let mut h = Harness::new();
    run(&mut h, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0}));
    run(&mut h, "routing.tool.add", json!({"name": "Bit", "kind": "end_mill", "diameter": 6.35}));
    let sketch = run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].as_u64().unwrap();
    run(&mut h, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 20]}));
    run(&mut h, "sketch.finish", json!({}));
    (h, sketch)
}

fn profile(h: &mut Harness, sketch: u64, name: &str, depth: f64) -> u64 {
    let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
    run(h, "routing.toolpath.profile", json!({"tool": "Bit", "name": name, "sources": sources, "depth": depth}))["toolpath"]["id"].as_u64().unwrap()
}

/// Frames until the times and checks the worker works out are in.
fn settle(h: &mut Harness) {
    h.frames(1);
    for _ in 0..500 {
        h.frames(1);
        if crate::routing_facts::settled(&h.app) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the estimates never came in");
}

/// The folder row's menu, opened with a right-click on it.
fn folder_menu(h: &mut Harness) -> Vec<crate::ui_kit::Item> {
    h.step(&json!({"click": {"handle": "row:toolpaths"}, "button": "right"})).unwrap();
    assert!(matches!(h.app.menu.target, crate::context_menu::Target::Toolpaths), "the folder's own menu");
    crate::context_menu::items(&h.app, &h.app.menu.target)
}

fn item<'a>(items: &'a [crate::ui_kit::Item], id: &str) -> &'a crate::ui_kit::Item {
    items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("`{id}` among {:?}", items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>()))
}

/// A toolpath's time is the export's count over its kept result: none before it is computed, one
/// after, and the folder adds the times of the toolpaths written to the G-code.
#[test]
fn the_folder_row_adds_the_times_of_the_toolpaths_written() {
    let (mut h, sketch) = single_sided();
    let a = profile(&mut h, sketch, "A", 4.0);
    let b = profile(&mut h, sketch, "B", 2.0);
    settle(&mut h);
    assert_eq!(crate::routing_facts::total(&h.app), (None, 2), "nothing is kept yet: no time, and both counted as without one");
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    settle(&mut h);
    let time = |h: &Harness, id: u64| crate::routing_facts::of(&h.app, id).and_then(|f| f.seconds).unwrap_or_else(|| panic!("{id} has a time"));
    let (ta, tb) = (time(&h, a), time(&h, b));
    assert!(ta > tb && tb > 0.0, "the deeper cut takes longer: {ta} > {tb}");
    let (total, unknown) = crate::routing_facts::total(&h.app);
    let total = total.unwrap();
    assert!((total - (ta + tb)).abs() < 1e-9 && unknown == 0, "{total} = {ta} + {tb}");
    run(&mut h, "routing.toolpath.enable", json!({"toolpath": b, "enabled": false}));
    settle(&mut h);
    assert!((crate::routing_facts::total(&h.app).0.unwrap() - ta).abs() < 1e-9, "a toolpath left out is not counted");
    // The row's tooltip names the tool and the time.
    let tip = crate::browser::toolpath_tip("Bit", true, crate::routing_facts::of(&h.app, a).unwrap());
    assert_eq!(tip.head, format!("Bit · {}", solidcraft_engine::feature_routing::duration_text(ta)));
}

/// An estimate writes the toolpath's program, so it is worked out once per kept result: an edit
/// elsewhere in the design reuses it, and a new result is estimated anew.
#[test]
fn an_estimate_is_worked_out_once_per_kept_result() {
    let (mut h, sketch) = single_sided();
    let id = profile(&mut h, sketch, "Outside", 4.0);
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    settle(&mut h);
    let first = h.app.routing_facts.worked_out;
    assert_eq!(first, 1, "one estimate for the one kept result");
    run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Elsewhere"}));
    run(&mut h, "sketch.circle.center", json!({"center": [80, 40], "radius": 3}));
    run(&mut h, "sketch.finish", json!({}));
    settle(&mut h);
    assert_eq!(h.app.routing_facts.worked_out, first, "an edit elsewhere reuses the estimate");
    run(&mut h, "routing.toolpath.profile", json!({"id": id, "depth": 2.0}));
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    settle(&mut h);
    assert_eq!(h.app.routing_facts.worked_out, first + 1, "a new result is estimated anew");
}

/// A cut 25 mm deep in 18 mm of material is computed, so its state alone is Up to date; what the
/// export says of it makes its row read Needs attention, with the reason in the tooltip. Made
/// 4 mm deep it reads Up to date. A tool given another size since needs attention too.
#[test]
fn a_toolpath_the_export_warns_about_reads_needs_attention() {
    let (mut h, sketch) = single_sided();
    let id = profile(&mut h, sketch, "Outside", 25.0);
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    settle(&mut h);
    assert_eq!(state_of(&h, id), Some(RowStatus::UpToDate), "the computation itself succeeded");
    let fact = crate::routing_facts::of(&h.app, id).cloned().unwrap();
    assert_eq!(crate::browser::shown_state(RowStatus::UpToDate, fact.attention), RowStatus::NeedsAttention);
    assert!(fact.reasons.iter().any(|r| r.contains("7.00 mm into the bed")), "{:?}", fact.reasons);
    let tip = crate::browser::toolpath_tip("Bit", true, &fact);
    assert!(tip.warning.as_deref().is_some_and(|w| w.contains("into the bed")), "{tip:?}");
    assert_eq!(crate::routing_facts::needing_attention(&h.app), [id]);

    run(&mut h, "routing.toolpath.profile", json!({"id": id, "depth": 4.0}));
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    settle(&mut h);
    let fact = crate::routing_facts::of(&h.app, id).cloned().unwrap();
    assert!(!fact.attention && fact.reasons.is_empty(), "{fact:?}");
    assert!(crate::routing_facts::needing_attention(&h.app).is_empty());

    run(&mut h, "routing.tool.edit", json!({"tool": "Bit", "diameter": 3.0}));
    settle(&mut h);
    let fact = crate::routing_facts::of(&h.app, id).cloned().unwrap();
    assert!(fact.attention, "a changed tool needs attention");
    assert!(fact.reasons.iter().any(|r| r.contains("Bit was 6.35 mm in diameter and is now 3 mm")), "{:?}", fact.reasons);
}

/// The folder row's attention button selects exactly the toolpaths that need attention, and the
/// folder menu's item does the same; with none, the button is gone and the item greyed.
#[test]
fn the_attention_button_selects_the_toolpaths_that_need_it() {
    let (mut h, sketch) = single_sided();
    let deep = profile(&mut h, sketch, "Deep", 25.0);
    let fine = profile(&mut h, sketch, "Fine", 4.0);
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    settle(&mut h);
    let picked = |h: &Harness| -> Vec<u64> {
        h.app.session.selection.iter().filter_map(|s| if let solidcraft_engine::Sel::Toolpath { id } = s { Some(*id) } else { None }).collect()
    };
    h.app.session.selection = vec![solidcraft_engine::Sel::Toolpath { id: fine }];
    h.step(&json!({"click": {"handle": "action:toolpaths"}})).unwrap();
    settle(&mut h);
    assert_eq!(picked(&h), [deep], "only the toolpath needing attention");
    h.app.session.selection.clear();
    let items = folder_menu(&mut h);
    assert!(item(&items, "ui.toolpathsAttention").enabled);
    h.call("ui.menuPick", json!({"item": solidcraft_ui_text::tr_by_id("browser.toolpaths_select_attention")}));
    settle(&mut h);
    assert_eq!(picked(&h), [deep], "the menu's item selects the same");

    run(&mut h, "routing.toolpath.profile", json!({"id": deep, "depth": 4.0}));
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    settle(&mut h);
    assert!(crate::scenario::handle_at("action:toolpaths").is_none(), "nothing needs attention: no button");
    let items = folder_menu(&mut h);
    let off = item(&items, "ui.toolpathsAttention");
    assert!(!off.enabled && off.tip.as_deref() == Some(solidcraft_ui_text::tr_by_id("browser.toolpaths_none_need_attention")));
}

/// The folder menu's Regenerate All has work only while a toolpath is not up to date, and says
/// why it is greyed; Export G-code… opens the export form, which adds the ticked toolpaths' times.
#[test]
fn the_folder_menu_regenerates_and_exports_the_job() {
    let bare = Harness::new();
    assert!(crate::browser::toolpaths_folder_items(&bare.app).is_empty(), "no job, no folder menu");
    let (mut h, sketch) = single_sided();
    let a = profile(&mut h, sketch, "A", 4.0);
    profile(&mut h, sketch, "B", 2.0);
    settle(&mut h);
    let items = folder_menu(&mut h);
    assert!(item(&items, "ui.toolpathsRegenerate").enabled, "two toolpaths never computed");
    assert!(item(&items, "ui.toolpathsExport").enabled);
    h.call("ui.menuPick", json!({"item": solidcraft_ui_text::tr_by_id("browser.toolpaths_regenerate_all")}));
    for _ in 0..200 {
        h.frames(1);
        if [a].iter().all(|id| state_of(&h, *id) == Some(RowStatus::UpToDate)) && crate::routing_facts::total(&h.app).0.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let items = folder_menu(&mut h);
    let regen = item(&items, "ui.toolpathsRegenerate");
    assert!(!regen.enabled, "every toolpath is up to date");
    assert_eq!(regen.tip.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_panel.nothing_to_regenerate")));
    h.call("ui.menuPick", json!({"item": solidcraft_ui_text::tr_by_id("browser.toolpaths_export")}));
    settle(&mut h);
    let Some(crate::dialogs::Kind::RoutingExport(form)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the export form opened") };
    assert_eq!(form.rows.len(), 2);
    let total = crate::routing_facts::total(&h.app).0.unwrap();
    let held: f64 = form.rows.iter().filter_map(|r| r.seconds).sum();
    assert!((held - total).abs() < 1e-9, "the form's rows carry the folder's times");
}

/// Toolpaths, run from search, opens the Browser on its Toolpaths folder: there is no panel.
#[test]
fn the_toolpaths_command_opens_the_browser_folder() {
    let (mut h, sketch) = single_sided();
    profile(&mut h, sketch, "Edge", 4.0);
    h.app.ui.show_browser = false;
    h.app.start("routing.list");
    settle(&mut h);
    assert!(h.app.ui.show_browser, "the Browser is shown");
    assert!(row_labels(&mut h).iter().any(|l| l == "Edge"), "the folder is open on its toolpath: {:?}", row_labels(&mut h));
}

/// The folder menu's Save as Template… keeps the selected toolpaths, or every one, as a file, and
/// Load Template… makes them over the shapes picked in the view. Load is greyed with nothing
/// picked; a template naming a tool the design lacks is refused in the engine's words, in the
/// status line.
#[test]
fn a_template_is_saved_and_loaded_from_the_folder_menu() {
    let dir = std::env::temp_dir().join(format!("solidcraft-routing-folder-template-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("toolpaths.json");
    let chosen = file.to_string_lossy().into_owned();
    let (mut h, sketch) = single_sided();
    profile(&mut h, sketch, "Edge", 4.0);
    settle(&mut h);
    let items = folder_menu(&mut h);
    let load = item(&items, "ui.toolpathsTemplateLoad");
    assert!(!load.enabled && load.tip.as_deref() == Some(solidcraft_ui_text::tr_by_id("routing_panel.template_pick_shapes")));
    let to = chosen.clone();
    h.app.services.pick_save = Some(Box::new(move |_, _| {
        let result = Some(to.clone());
        Box::pin(async move { result })
    }));
    h.call("ui.menuPick", json!({"item": solidcraft_ui_text::tr_by_id("browser.toolpaths_template_save")}));
    h.frames(4);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("the template file")).unwrap();
    assert_eq!(saved["format"], "solidcraft-routing-template", "{saved}");
    assert_eq!(saved["toolpaths"][0]["name"], "Edge");

    let other = run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Other"}))["sketch"].as_u64().unwrap();
    run(&mut h, "sketch.rectangle.two_point", json!({"p0": [60, 10], "p1": [90, 40]}));
    run(&mut h, "sketch.finish", json!({}));
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch: other, index: 0 }];
    let from = chosen.clone();
    h.app.services.pick_file = Some(Box::new(move |_, _, _| {
        let result = Some(from.clone());
        Box::pin(async move { result })
    }));
    settle(&mut h);
    h.app.status = None;
    // The ribbon's Toolpaths menu runs the same load.
    h.app.start("routing.template.load");
    h.frames(4);
    let toolpaths = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths.clone();
    assert_eq!(toolpaths.len(), 2, "{:?}", h.app.status);
    assert_eq!(serde_json::to_value(&toolpaths[1].sources).unwrap()[0]["sketch"], json!(other), "made over the shape picked");
    assert!(h.app.status.is_none(), "the design's tool is the template's: nothing to say");
    // The design's Bit made wider since: loaded all the same, and said.
    run(&mut h, "routing.tool.edit", json!({"tool": "Bit", "diameter": 8.0}));
    settle(&mut h);
    folder_menu(&mut h);
    h.call("ui.menuPick", json!({"item": solidcraft_ui_text::tr_by_id("browser.toolpaths_template_load")}));
    h.frames(4);
    assert_eq!(h.app.session.doc.routing.as_ref().unwrap().job.toolpaths.len(), 3);
    let (said, _, error) = h.app.status.clone().unwrap_or_default();
    assert!(!error && said.contains("Bit"), "a warning, not a refusal: {said}");

    // In a design without the template's tool: the engine's refusal, as it words it.
    let mut bare = Harness::new();
    run(&mut bare, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0}));
    let part = run(&mut bare, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].as_u64().unwrap();
    run(&mut bare, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 20]}));
    run(&mut bare, "sketch.finish", json!({}));
    bare.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch: part, index: 0 }];
    bare.app.services.pick_file = Some(Box::new(move |_, _, _| {
        let result = Some(chosen.clone());
        Box::pin(async move { result })
    }));
    bare.frames(2);
    crate::routing_templates::load(&mut bare.app);
    bare.frames(4);
    let (said, _, error) = bare.app.status.clone().unwrap_or_default();
    assert!(error && said.contains("add them first") && said.contains("Bit"), "{said}");
    assert!(bare.app.session.doc.routing.as_ref().unwrap().job.toolpaths.is_empty(), "nothing is made");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The window thread only hands the work over: right after a refresh that found a new result, the
/// toolpath has no time yet and a worker is at it; the time comes in on a later frame.
#[test]
fn the_estimates_are_worked_out_beside_the_window() {
    let (mut h, sketch) = single_sided();
    let id = profile(&mut h, sketch, "Outside", 4.0);
    settle(&mut h);
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    let ctx = egui::Context::default();
    crate::routing_facts::refresh(&mut h.app, &ctx);
    assert!(!crate::routing_facts::settled(&h.app), "the work is under way");
    assert!(crate::routing_facts::on_worker(&h.app), "on a worker thread, not worked out in place");
    assert_eq!(crate::routing_facts::of(&h.app, id).and_then(|f| f.seconds), None, "no time on the window thread");
    settle(&mut h);
    assert!(crate::routing_facts::of(&h.app, id).and_then(|f| f.seconds).is_some_and(|s| s > 0.0), "the worker's time came in");
}

/// The export form opened while the times are still being worked out, with the Browser hidden,
/// fills them in as they come: the facts follow the design from the routing tick, not from the
/// Browser's drawing.
#[test]
fn the_export_form_fills_in_the_times_as_they_come() {
    let (mut h, sketch) = single_sided();
    profile(&mut h, sketch, "Outside", 4.0);
    h.app.ui.show_browser = false;
    crate::browser::close_shared_panel(&mut h.app, "browser");
    settle(&mut h);
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    assert!(crate::dialogs_routing_export::open(&mut h.app), "the form opens on the job");
    let times = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::RoutingExport(form)) => form.rows.iter().map(|r| r.seconds).collect::<Vec<_>>(),
        _ => panic!("the export form is open"),
    };
    assert_eq!(times(&h), [None], "not worked out yet when the form opened");
    settle(&mut h);
    assert!(times(&h)[0].is_some_and(|s| s > 0.0), "filled in once the worker answered: {:?}", times(&h));
}

/// The toolpaths' ids in cutting order.
fn cutting_order(h: &Harness) -> Vec<u64> {
    h.app.session.doc.routing.as_ref().map(|r| r.job.toolpaths.iter().map(|t| t.id.0).collect()).unwrap_or_default()
}

/// Cmd-click picks several toolpath rows; dragging one of them moves them all, in the cutting
/// order they had, in one undo step. An unselected row still drags alone.
#[test]
fn several_selected_toolpaths_drag_together_in_one_undo_step() {
    use crate::scenario::handle_at;
    let (mut h, _) = routed();
    run(&mut h, "routing.toolpath.duplicate", json!({"toolpath": "Profile 1"}));
    run(&mut h, "routing.toolpath.duplicate", json!({"toolpath": "Profile 2"}));
    run(&mut h, "routing.toolpath.duplicate", json!({"toolpath": "Profile 3"}));
    h.settle();
    let order = cutting_order(&h);
    let (a, b, c, d) = (order[0], order[1], order[2], order[3]);
    let row = |id: u64| handle_at(&format!("row:toolpath:{id}")).unwrap_or_else(|| panic!("toolpath {id}'s row is drawn"));
    let click = |h: &mut Harness, at: egui::Pos2, modifiers: egui::Modifiers| {
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
        h.frame_with_modifiers(vec![egui::Event::PointerMoved(at)], modifiers);
        h.frame_with_modifiers(vec![button(true)], modifiers);
        h.frame_with_modifiers(vec![button(false)], modifiers);
        h.frame_with_modifiers(Vec::new(), egui::Modifiers::NONE);
        h.settle();
    };
    let drag = |h: &mut Harness, from: egui::Pos2, to: egui::Pos2| {
        assert_eq!(h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": to.x, "y1": to.y, "steps": 12}))["ok"], true);
        h.settle();
    };
    let selected = |h: &Harness| -> Vec<u64> {
        h.app.session.selection.iter().filter_map(|s| if let Sel::Toolpath { id } = s { Some(*id) } else { None }).collect()
    };

    click(&mut h, row(a), egui::Modifiers::NONE);
    click(&mut h, row(c), egui::Modifiers::COMMAND);
    assert_eq!(selected(&h), vec![a, c], "Cmd-click adds a row");
    let undo = h.app.session.undo.len();
    drag(&mut h, row(c), row(d));
    assert_eq!(cutting_order(&h), vec![b, a, c, d], "Profile 1 and 3 before Profile 4, in their order");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert_eq!(cutting_order(&h), vec![a, b, c, d]);

    // Below the last row: both to the end.
    click(&mut h, row(a), egui::Modifiers::NONE);
    click(&mut h, row(c), egui::Modifiers::COMMAND);
    assert_eq!(selected(&h), vec![a, c]);
    drag(&mut h, row(a), row(d) + egui::vec2(0.0, 10.0));
    assert_eq!(cutting_order(&h), vec![b, d, a, c], "both to the end");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();

    // A set holding the last toolpath drops below the last row it doesn't hold: Profile 1 and 4
    // below Profile 3 go to the end, in their order.
    click(&mut h, row(a), egui::Modifiers::NONE);
    click(&mut h, row(d), egui::Modifiers::COMMAND);
    assert_eq!(selected(&h), vec![a, d]);
    drag(&mut h, row(a), row(c) + egui::vec2(0.0, 10.0));
    assert_eq!(cutting_order(&h), vec![b, c, a, d], "both below Profile 3");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();

    // An unselected row drags alone, the selection as it was.
    click(&mut h, row(a), egui::Modifiers::NONE);
    click(&mut h, row(c), egui::Modifiers::COMMAND);
    drag(&mut h, row(d), row(a));
    assert_eq!(cutting_order(&h), vec![d, a, b, c], "Profile 4 alone");
    assert_eq!(selected(&h), vec![a, c], "the selection as it was");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();

    // Cmd-click on a selected row takes it out.
    click(&mut h, row(a), egui::Modifiers::NONE);
    click(&mut h, row(c), egui::Modifiers::COMMAND);
    click(&mut h, row(c), egui::Modifiers::COMMAND);
    assert_eq!(selected(&h), vec![a]);
}

/// Dragging a toolpath's row onto another's puts it before that one in the cutting order, in one
/// undo step; onto the folder row, or below the last row, at the end. The G-code is written in that order. Esc during a
/// drag leaves the order and the undo history as they were.
#[test]
fn a_dragged_toolpath_row_changes_the_cutting_order_in_one_undo_step() {
    use crate::scenario::handle_at;
    let (mut h, first) = routed();
    run(&mut h, "routing.toolpath.duplicate", json!({"toolpath": "Profile 1"}));
    run(&mut h, "routing.toolpath.duplicate", json!({"toolpath": "Profile 2"}));
    h.settle();
    let order = cutting_order(&h);
    let (a, b, c) = (order[0], order[1], order[2]);
    assert_eq!(a, first);
    let row = |id: u64| handle_at(&format!("row:toolpath:{id}")).unwrap_or_else(|| panic!("toolpath {id}'s row is drawn"));
    let drag = |h: &mut Harness, from: egui::Pos2, to: egui::Pos2| {
        assert_eq!(h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": to.x, "y1": to.y, "steps": 12}))["ok"], true);
        h.settle();
    };

    let undo = h.app.session.undo.len();
    drag(&mut h, row(c), row(a));
    assert_eq!(cutting_order(&h), vec![c, a, b], "Profile 3 went before Profile 1");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    let labels = row_labels(&mut h);
    let at = |want: &str| labels.iter().position(|l| l == want).unwrap_or_else(|| panic!("`{want}` among {labels:?}"));
    assert!(at("Profile 3") < at("Profile 1") && at("Profile 1") < at("Profile 2"), "the rows follow: {labels:?}");
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    // The job is written one numbered file per toolpath, in cutting order.
    let export = run(&mut h, "routing.export_gcode", json!({}));
    let files: Vec<&str> = export["files"].as_array().into_iter().flatten().filter_map(|f| f["holds"].as_str()).collect();
    assert_eq!(files, ["Profile 3", "Profile 1", "Profile 2"], "the G-code follows");

    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert_eq!(cutting_order(&h), vec![a, b, c], "one undo takes the drop back");

    drag(&mut h, row(a), handle_at("row:toolpaths").unwrap());
    assert_eq!(cutting_order(&h), vec![b, c, a], "onto the folder: to the end");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();

    // Below the last row (its bottom part, where the line shows under it): to the end, in one
    // undo step. Its top part is still before it.
    let undo = h.app.session.undo.len();
    drag(&mut h, row(a), row(c) + egui::vec2(0.0, 10.0));
    assert_eq!(cutting_order(&h), vec![b, c, a], "below the last row: to the end");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    drag(&mut h, row(a), row(c) - egui::vec2(0.0, 10.0));
    assert_eq!(cutting_order(&h), vec![b, a, c], "the last row's top: before it");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    // Another row's bottom part is not after it: a toolpath dropped there goes before it.
    drag(&mut h, row(c), row(a) + egui::vec2(0.0, 10.0));
    assert_eq!(cutting_order(&h), vec![c, a, b], "only the last row takes a drop after it");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();

    // Esc mid-drag: the release over Profile 1 lands nothing.
    let undo = h.app.session.undo.len();
    let (from, to) = (row(c), row(a));
    let button = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame_with(vec![egui::Event::PointerMoved(from)]);
    h.frame_with(vec![button(from, true)]);
    for i in 1..=8 {
        h.frame_with(vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 8.0))]);
    }
    assert!(egui::DragAndDrop::has_any_payload(&h.ctx), "the drag is under way");
    h.frame_with(vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    h.frame_with(vec![button(to, false)]);
    h.settle();
    assert_eq!(cutting_order(&h), vec![a, b, c], "Esc left the order");
    assert_eq!(h.app.session.undo.len(), undo, "and the undo history");
}
