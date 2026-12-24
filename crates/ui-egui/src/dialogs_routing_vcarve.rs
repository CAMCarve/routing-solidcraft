//! The V-carve family's dialogs: V-Carve and Inlay. The form and its state are the 2D kinds'
//! (`dialogs_routing_2d`); the family's own parts are its two pickers — the V-bit the carve
//! follows, and the clearing tool ("none", or the flat end mill or bull nose that clears the floor
//! where the carve is capped) — and the flat floor's explanation, a help line under the max-depth
//! field. An inlay's plug, when the part is "both", is placed beside the pocket by the engine; the
//! preview draws it with the pocket, as it draws every computed op.
//!
//! The engine's held kinds nest their rows (`params`, an inlay's own under `inlay`); the shared
//! form flattens them (`flatten_held`), so the rows read their keys wherever the design holds
//! them. "None" for the clearing tool sends `clear_tool: null`, not nothing: on an update,
//! leaving the key out would keep the toolpath's own clearing tool.

use solidcraft_engine::feature_routing::{InlayPart, Kind, Tool};

use crate::dialogs_routing_2d::{
    DIRECTIONS, Input, KindDef, MOST, MoreTools, ORDER_ROW, POCKET_STYLES, RAMP_DISTANCE_ROW, Row, START_DEPTH_ROW, Section, Shown, Source,
    copies_section, cut, row, side_section, start_section,
};

pub const VCARVE: &str = "routing.toolpath.vcarve";
pub const INLAY: &str = "routing.toolpath.inlay";

/// The clearing section: the rows the clearing tool works with, shared by both kinds (the
/// section's id is stable, so a fold made on one is remembered for the other).
const CLEARING: &str = "routing_vcarve:clearing";

/// An inlay's part: the engine's `InlayPart`, its default (both) first.
pub(crate) const PARTS: &[(&str, &str)] =
    &[("both", "routing.vcarve.part_both"), ("female", "routing.vcarve.part_female"), ("male", "routing.vcarve.part_male")];

const fn clearing(rows: &'static [Row]) -> Section {
    section(CLEARING, "routing.vcarve.clearing", rows)
}

const fn section(id: &'static str, label: &'static str, rows: &'static [Row]) -> Section {
    crate::dialogs_routing_2d::section(id, label, rows)
}

/// Corner sharpening: the carve carried on into each outside corner.
const SHARPEN_ROW: Row = row("sharpen_corners", "routing.vcarve.sharpen_corners", Input::Toggle);

/// The clearing rows, the engine's own ranges: the step-over a fraction of the clearing tool's
/// diameter, the rest lengths in mm.
const CLEARING_ROWS: &[Row] = &[
    row("clear_style", "routing.2d.style", Input::Choice(POCKET_STYLES)),
    Row { shown: Shown::WhenIs("clear_style", "raster"), ..row("clear_angle_deg", "routing.2d.raster_angle", Input::Angle(0.0, 360.0)) },
    row("clear_direction", "ui.direction", Input::Choice(DIRECTIONS)),
    row("stepover", "routing.vcarve.stepover", Input::Ratio(0.05, 0.95)),
    row("stepdown", "routing.vcarve.stepdown", Input::Length(0.0, MOST)),
    row("floor_ridge", "routing.vcarve.floor_ridge", Input::Length(0.0, MOST)),
    row("ramp_angle_deg", "routing.2d.ramp_angle", Input::Angle(0.0, 45.0)),
    RAMP_DISTANCE_ROW,
];

const VCARVE_SECTIONS: &[Section] = &[
    cut(&[
        Row { help: Some("routing.vcarve.max_depth_help"), ..row("max_depth", "routing.vcarve.max_depth", Input::Length(0.0, MOST)) },
        START_DEPTH_ROW,
        SHARPEN_ROW,
        ORDER_ROW,
    ]),
    start_section(),
    clearing(CLEARING_ROWS),
    side_section(),
    copies_section(),
];

const INLAY_SECTIONS: &[Section] = &[
    cut(&[
        row("part", "routing.vcarve.part", Input::Choice(PARTS)),
        row("pocket_depth", "routing.vcarve.pocket_depth", Input::Length(0.0, MOST)),
        row("pocket_start_depth", "routing.vcarve.pocket_start_depth", Input::Length(0.0, MOST)),
        row("start_depth", "routing.vcarve.start_depth", Input::Length(0.0, MOST)),
        row("male_depth", "routing.vcarve.male_depth", Input::Length(0.0, MOST)),
        Row { shown: Shown::WhenIs("part", "male"), ..row("plug_to_edge", "routing.vcarve.plug_to_edge", Input::Toggle) },
        row("margin", "routing.vcarve.margin", Input::Length(0.0, MOST)),
        SHARPEN_ROW,
        ORDER_ROW,
    ]),
    clearing(CLEARING_ROWS),
    side_section(),
    copies_section(),
];

/// The kinds this file's dialogs make, in the ribbon's order.
pub(crate) const KINDS: &[KindDef] = &[
    KindDef {
        command: VCARVE,
        title: "cmd.routing.toolpath.vcarve",
        sections: VCARVE_SECTIONS,
        source: Source::Profiles,
        clear: true,
        preview_toggle: false,
        more: Some(MoreTools { key: "more_clear_tools", label: "routing.2d.more_clearing_tool", clears: true }),
        starts: true,
        tabs: false,
        default: || Kind::Vcarve { params: Default::default(), v_tool: Tool::default(), clear_tool: None },
    },
    KindDef {
        command: INLAY,
        title: "cmd.routing.toolpath.inlay",
        sections: INLAY_SECTIONS,
        source: Source::Profiles,
        clear: true,
        preview_toggle: false,
        more: Some(MoreTools { key: "more_clear_tools", label: "routing.2d.more_clearing_tool", clears: true }),
        starts: false,
        tabs: false,
        default: || Kind::Inlay {
            inlay: Default::default(),
            params: Default::default(),
            v_tool: Tool::default(),
            clear_tool: None,
            part: InlayPart::default(),
        },
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::Kind as DialogKind;
    use crate::dialogs_routing_2d::{RoutingToolpath, Slot, clear_tool_options, def_of_command, job_units, tool_options};
    use crate::scenario::{Harness, handle_at};
    use serde_json::{Value, json};
    use solidcraft_engine::Sel;

    fn form(h: &Harness) -> RoutingToolpath {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(DialogKind::RoutingToolpath(s)) => s.clone(),
            _ => panic!("no toolpath form: {:?}", h.app.status),
        }
    }

    /// An inlay opens ready to cut: on the design's clearing tool, which its plug needs.
    #[test]
    fn an_inlay_opens_with_a_clearing_tool() {
        let (mut h, sketch) = routed();
        h.app.start(INLAY);
        h.frames(3);
        assert_eq!((form(&h).value_of("part"), form(&h).clear), (Some(json!("both")), 1));
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Profile { sketch, index: 0 });
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let kind = h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"][0]["kind"].clone();
        assert!(kind["clear_tool"].is_object(), "{kind}");
    }

    /// A job with a V-bit, an end mill, a bull nose and a drill, and a sketch holding one
    /// rectangle at (10, 10) to (50, 20), and the sketch's id.
    fn routed() -> (Harness, u64) {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "V", "kind": "v_bit", "diameter": 6.35, "angle_deg": 60.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Bit", "kind": "end_mill", "diameter": 6.35})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Bull", "kind": "bull_nose", "diameter": 6.35, "corner_radius": 1.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Drill", "kind": "drill", "diameter": 3.175})).unwrap();
        let sketch = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Part"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.rectangle.two_point", &json!({"p0": [10, 10], "p1": [50, 20]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        (h, sketch)
    }

    fn set(h: &mut Harness, key: &str, slot: Slot) {
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.set_slot(key, slot);
        }
    }

    /// A held kind's row value: the V-carve family's engine kinds nest the carve's rows under
    /// `params` and an inlay's own under `inlay`.
    fn held_value(held: &Value, key: &str) -> Value {
        for group in ["inlay", "params"] {
            if let Some(v) = held.get(group).and_then(|g| g.get(key)) {
                return v.clone();
            }
        }
        held.get(key).cloned().unwrap_or(Value::Null)
    }

    /// Both kinds open from the ribbon on the engine's own defaults: the values OK would send are
    /// the ones the engine holds for a toolpath made with the required fields only, and "none"
    /// stands for the clearing tool (the engine's fresh kind has none). An inlay's default part is
    /// "both", whose plug the engine will not make without a clearing tool, so the inlay is made
    /// with one here; the form still opens on "none", a cutting choice the engine refuses only at
    /// the plug.
    #[test]
    fn every_kind_opens_on_the_engines_defaults() {
        for command in [VCARVE, INLAY] {
            let (mut h, sketch) = routed();
            let def = def_of_command(command).unwrap();
            let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
            let made = h
                .app
                .session
                .execute(command, &json!({"tool": "V", "sources": sources, "clear_tool": "Bit"}))
                .unwrap_or_else(|e| panic!("{command}: {e}"));
            let held = made["toolpath"]["kind"].clone();
            let opened = RoutingToolpath::fresh(def, job_units(&h.app)).params(&h.app).unwrap();
            for (key, value) in &opened {
                // The toolpath's own, not its kind's: held as none, shown as one by one.
                if key == "copies" {
                    assert_eq!((&made["toolpath"][key], value), (&Value::Null, &json!({"columns": 1, "rows": 1})), "{}", command);
                    continue;
                }
                if matches!(key.as_str(), "tool" | "name" | "id" | "type" | "material_side" | "clear_tool") {
                    continue;
                }
                let engine = held_value(&held, key);
                assert_eq!(&engine, value, "{command}: {key} opens as {value}, the engine holds {engine}");
            }
            assert_eq!(opened["clear_tool"], Value::Null, "{command}: the form opens on the V-bit alone");
        }
    }

    /// The V-carve form the ribbon opens shows the fields the kind has, on the engine's defaults,
    /// with the flat floor's help line under the max-depth field, and OK writes the toolpath the
    /// form shows in one undo step.
    #[test]
    fn the_vcarve_form_writes_the_toolpath_it_shows() {
        let (mut h, sketch) = routed();
        h.app.start(VCARVE);
        h.frames(3);
        assert_eq!(form(&h).value_of("max_depth"), Some(json!(3.0)), "the engine's default max depth");
        assert!(handle_at("dialog:routing_2d:max_depth").is_some(), "the fields are drawn");
        assert!(handle_at("dialog:routing_2d:max_depth__help").is_some(), "the flat floor's help line is");
        assert!(handle_at("dialog:routing_2d:clear_tool").is_some(), "and so is the clearing picker");
        set(&mut h, "max_depth", Slot::Number(5.0));
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.clear = 1;
        }
        h.frames(2);
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Profile { sketch, index: 0 });
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        assert_eq!(tp["kind"]["params"]["max_depth"].as_f64(), Some(5.0));
        assert_eq!(tp["kind"]["v_tool"]["library_name"].as_str(), Some("V"), "the V-bit the picker held");
        assert_eq!(tp["kind"]["clear_tool"]["library_name"].as_str(), Some("Bit"), "the clearing tool the picker held");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        h.app.session.execute("edit.undo", &json!({})).unwrap();
        assert!(
            h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"].as_array().unwrap().is_empty(),
            "one undo step takes the toolpath away"
        );
    }

    /// A V-carve with a clearing tool OKs with `clear_tool`, and "none" leaves it out: the form
    /// sends null rather than nothing, so an update clears the toolpath's own clearing tool too.
    #[test]
    fn the_clearing_picker_sends_the_tool_or_null() {
        let (mut h, sketch) = routed();
        let mut s = RoutingToolpath::fresh(def_of_command(VCARVE).unwrap(), job_units(&h.app));
        s.clear = 1;
        let p = s.params(&h.app).unwrap();
        let bit = h.app.session.doc.routing.as_ref().unwrap().tools.find("Bit", "").unwrap().id.clone();
        assert_eq!(p["clear_tool"], json!(bit), "the picker's tool by its id");
        let s = RoutingToolpath::fresh(def_of_command(VCARVE).unwrap(), job_units(&h.app));
        let p = s.params(&h.app).unwrap();
        assert_eq!(p["clear_tool"], Value::Null, "none sends null, not nothing");
        // The engine takes both, and an edit back to "none" takes the clearing tool off again.
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h.app.session.execute(VCARVE, &json!({"tool": "V", "sources": sources, "clear_tool": "Bit"})).unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        assert!(made["toolpath"]["kind"]["clear_tool"].is_object());
        let Some((kind, _inputs)) = crate::dialogs_routing_2d::edit(&h.app, id) else { panic!("the toolpath opens") };
        let DialogKind::RoutingToolpath(mut s) = kind else { panic!("on its own kind") };
        assert_eq!(s.clear, 1, "the picker opens on the tool it cleared with");
        s.clear = 0;
        let p = s.params(&h.app).unwrap();
        assert_eq!(p["clear_tool"], Value::Null);
        let made = h.app.session.execute(VCARVE, &json!({"id": id, "clear_tool": null})).unwrap();
        assert!(made["toolpath"]["kind"]["clear_tool"].is_null(), "the update clears the clearing tool");
    }

    /// An edit reopens the form filled in from the toolpath — the nested rows lifted — and OK
    /// changes only what the form changed: the toolpath's order, enabled state and side are kept.
    #[test]
    fn an_edit_reopens_filled_and_keeps_what_it_does_not_show() {
        let (mut h, sketch) = routed();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "job_type": "double_sided"})).unwrap();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h
            .app
            .session
            .execute(VCARVE, &json!({"tool": "V", "sources": sources, "max_depth": 4.0, "clear_tool": "Bit", "material_side": 2}))
            .unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        h.app.session.execute("routing.toolpath.enable", &json!({"toolpath": id, "enabled": false})).unwrap();
        let Some((kind, inputs)) = crate::dialogs_routing_2d::edit(&h.app, id) else { panic!("the toolpath opens") };
        let s = match &kind {
            DialogKind::RoutingToolpath(s) => s.clone(),
            _ => panic!("the toolpath opens on its own kind"),
        };
        assert_eq!((s.id, s.name.as_str(), s.value_of("max_depth")), (Some(id), "V-carve 1", Some(json!(4.0))), "the form opens on the toolpath");
        assert_eq!(s.value_of("material_side"), Some(json!(2)), "the side it holds");
        assert_eq!(s.tool, 0, "the picker opens on the V-bit it cut with");
        assert_eq!(s.clear, 1, "and the clearing tool it cleared with");
        h.app.dialog = Some(crate::dialogs::Dialog::new(kind, inputs));
        h.frames(2);
        set(&mut h, "max_depth", Slot::Number(7.5));
        h.frames(2);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Profile { sketch, index: 0 }], "the form shows what it cuts");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        assert_eq!(
            (tp["kind"]["params"]["max_depth"].as_f64(), tp["enabled"].as_bool(), tp["material_side"].as_u64()),
            (Some(7.5), Some(false), Some(2)),
            "the edit keeps what the form does not show"
        );
        assert_eq!(tp["kind"]["clear_tool"]["library_name"].as_str(), Some("Bit"), "and the clearing tool");
    }

    /// Opening a form and pressing OK changes no value, however large.
    #[test]
    fn a_form_opened_and_closed_changes_no_large_value() {
        let (mut h, sketch) = routed();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        crate::dialogs_routing_2d::reopens_unchanged(
            &mut h,
            VCARVE,
            &json!({"tool": "V", "sources": sources, "max_depth": 600.0, "start_depth": 600.0, "clear_angle_deg": -30.0, "clear_style": "raster"}),
        );
        crate::dialogs_routing_2d::reopens_unchanged(
            &mut h,
            INLAY,
            &json!({"tool": "V", "sources": sources, "part": "female", "pocket_start_depth": 600.0, "margin": 600.0}),
        );
    }

    /// An edit of a V-carve whose clearing tool the design no longer holds keeps it. The clearing
    /// picker offers "none", the kept tool (chosen), then the design's; kept, OK sends no
    /// `clear_tool`, so the toolpath keeps clearing with it.
    #[test]
    fn an_edit_keeps_a_clearing_tool_the_design_no_longer_holds() {
        let (mut h, sketch) = routed();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h.app.session.execute(VCARVE, &json!({"tool": "V", "sources": sources, "max_depth": 4.0, "clear_tool": "Bit"})).unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        h.app.session.execute("routing.tool.delete", &json!({"tool": "Bit"})).unwrap();
        let Some((DialogKind::RoutingToolpath(mut s), _)) = crate::dialogs_routing_2d::edit(&h.app, id) else { panic!("the toolpath opens") };
        assert_eq!((s.kept_clear.as_deref(), s.clear), (Some("Bit"), 1), "the kept clearing tool, chosen");
        assert_eq!(s.kept_tool, None, "the V-bit is still the design's");
        assert!(!s.params(&h.app).unwrap().contains_key("clear_tool"), "kept: no clearing tool sent");
        s.clear = 0;
        assert_eq!(s.params(&h.app).unwrap().get("clear_tool"), Some(&Value::Null), "none: the V-bit alone");
        s.clear = 2;
        let bull = h.app.session.doc.routing.as_ref().unwrap().tools.find("Bull", "").unwrap().id.clone();
        assert_eq!(s.params(&h.app).unwrap().get("clear_tool"), Some(&json!(bull)), "the design's first clearing tool after the kept one");
        let p = s.params(&h.app).unwrap();
        h.app.session.execute(VCARVE, &Value::Object(p)).unwrap();
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        assert_eq!(list["toolpaths"][0]["kind"]["clear_tool"]["library_name"].as_str(), Some("Bull"));
    }

    /// An inlay with the part "both" previews the plug beside the pocket: the engine places it,
    /// as a separate operation, and the preview draws every computed operation.
    #[test]
    fn an_inlay_with_both_previews_the_plug_beside_the_pocket() {
        let (mut h, sketch) = routed();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h.app.session.execute(INLAY, &json!({"tool": "V", "sources": sources, "clear_tool": "Bit"})).unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        let paths = h.app.session.execute("routing.toolpath.paths", &json!({"toolpath": id})).unwrap();
        let names: Vec<&str> = paths["ops"].as_array().unwrap().iter().filter_map(|o| o["name"].as_str()).collect();
        assert!(names.len() >= 2, "the pocket and the plug compute as their own operations: {names:?}");
        assert!(names.iter().any(|n| n.ends_with("- plug")), "the engine places the plug beside the pocket, and the preview shows both: {names:?}");
    }

    /// A plug needs a flat end mill to clear its background: with the part "both" and the
    /// clearing picker on "none", the engine refuses, and the form stays open with its reason.
    #[test]
    fn a_plug_without_a_clearing_tool_is_refused_and_the_form_stays_open() {
        let (mut h, sketch) = routed();
        h.app.start(INLAY);
        h.frames(3);
        // The form opens on the design's clearing tool: none is the user's choice.
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.clear = 0;
        }
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Profile { sketch, index: 0 });
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_some(), "the refusal keeps the form open");
        let refused = h.app.preview.error.clone().unwrap_or_default();
        assert!(refused.contains("plug"), "the engine says why, with the form kept open: {refused:?}");
    }

    /// The inch job shows inches and takes fractions: the shared length mechanism behaves the
    /// same in the V-carve family's form.
    #[test]
    fn an_inch_job_shows_inches_and_takes_fractions() {
        let (mut h, _sketch) = routed();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "units": "in"})).unwrap();
        h.app.start(VCARVE);
        h.frames(3);
        assert!(!h.widgets("0.1181 in").is_empty(), "3 mm shows as 0.1181 in, in the job's units");
        // The form's own check finishes a few frames after it opens and its line moves the rows:
        // wait for the field to stop moving before aiming a click at it.
        let mut last = None;
        let mut still = 0;
        for _ in 0..60 {
            h.frames(1);
            let at = crate::scenario::rect_of("dialog:length:Max depth");
            still = if at == last && at.is_some() { still + 1 } else { 0 };
            last = at;
            if still >= 2 {
                break;
            }
        }
        h.step(&json!({"click": {"handle": "dialog:length:Max depth"}})).unwrap();
        h.frames(4);
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "1/4"})).unwrap();
        // Tab leaves the field, which takes what was typed (Enter would be the dialog's OK).
        h.step(&json!({"key": "Tab"})).unwrap();
        h.frames(2);
        assert_eq!(form(&h).value_of("max_depth"), Some(json!(6.35)), "typing 1/4 sends 6.35 mm");
    }

    /// The pickers list only the tools each cut with: the V-bit alone for the carve, the flat end
    /// mills and bull noses for the clearing tool.
    #[test]
    fn the_pickers_list_only_suitable_tools() {
        let (h, _sketch) = routed();
        let vcarve = def_of_command(VCARVE).unwrap();
        let mains = tool_options(&h.app, vcarve);
        let main: Vec<&str> = mains.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(main, ["V"], "only the V-bit carves");
        let clears = clear_tool_options(&h.app);
        let clear: Vec<&str> = clears.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(clear, ["Bit", "Bull"], "only the flat end mill and the bull nose clear");
    }

    /// A value the form cannot hold is refused before the command runs; hostile values never
    /// panic, in the form or in the engine.
    #[test]
    fn hostile_values_never_panic() {
        let (mut h, sketch) = routed();
        let mut s = RoutingToolpath::fresh(def_of_command(VCARVE).unwrap(), job_units(&h.app));
        s.set_slot("max_depth", Slot::Number(f64::NAN));
        assert!(s.params(&h.app).is_err(), "NaN is refused before the command runs");
        for bad in [f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
            let mut s = RoutingToolpath::fresh(def_of_command(VCARVE).unwrap(), job_units(&h.app));
            s.set_slot("max_depth", Slot::Number(bad));
            let _ = s.params(&h.app);
            // The engine takes what the form sends and never panics on it.
            let _ = h.app.session.execute(
                VCARVE,
                &json!({"tool": "V", "sources": [{"type": "profiles", "sketch": sketch, "loops": []}], "max_depth": if bad.is_finite() { bad } else { 1.0 } }),
            );
        }
    }
}
