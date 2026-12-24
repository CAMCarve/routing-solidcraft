//! The 3D and picture toolpaths' dialogs: 3D Roughing, 3D Finishing and Photo V-Carve. The form and
//! its state are the shared toolpath form (`dialogs_routing_2d`); the family's own parts are the
//! sources — a body picked in the view, or a picture from the design's canvases in a drop-down (a
//! canvas has no view pick) — the Model and Picture sections that follow the source and never show
//! together, and the Preview toggle: 3D computes are slow (a body's sampling can take a minute or
//! more on a curved body), so these dialogs open without previewing and compute nothing until the
//! toggle is on. The laser's picture is one of them, for its source and its many moves.
//!
//! Roughing and Finishing cut either a body or a canvas's picture as a relief (`image` nests the
//! picture's placement and depth, the engine's `RoutingImageRelief`); Photo V-Carve cuts a
//! canvas's picture only, its placement and depth rows standing at the top level (the engine's
//! `PhotoParams`), where the two 3D kinds nest them under `image`.

use solidcraft_engine::doc::canvas::object_canvas_id;
use solidcraft_engine::feature_routing::{CanvasId, Kind};

use crate::SolveApp;
use crate::dialogs_routing_2d::{
    DIRECTIONS, EDGE_PASSES, Input, KindDef, MOST, MOST_ALLOWANCE, MoreTools, POWER, Row, START_DEPTH_ROW, Section, Shown, Source, copies_section,
    cut, row, section, side_section,
};

pub const ROUGHING_3D: &str = "routing.toolpath.roughing_3d";
pub const FINISHING_3D: &str = "routing.toolpath.finishing_3d";
pub const PHOTO_VCARVE: &str = "routing.toolpath.photo_vcarve";
pub const LASER_PICTURE: &str = "routing.toolpath.laser_picture";

/// One picture of the design, as the drop-down shows it: its id and its name. The id is what a
/// routing source holds — the number an older design saved, or the 26 characters a random id
/// writes as (#1017's stage 4 makes canvas ids random) — so a picture with a random id shows in
/// the list like a numbered one.
pub fn canvas_options(app: &SolveApp) -> Vec<(CanvasId, String)> {
    app.session.doc.canvases.iter().map(|c| (object_canvas_id(c.id), c.name.clone())).collect()
}

/// Which way finishing's raster lines run, the engine's `RasterDir`.
const RASTER_DIRS: &[(&str, &str)] =
    &[("x", "routing.3d.dir_x"), ("y", "routing.3d.dir_y"), ("xy", "routing.3d.dir_xy"), ("angle", "routing.3d.dir_angle")];
/// Which way Photo V-Carve's grooves run, the engine's `LineDir`. Which way the grooves run: along
/// X or Y, at an angle, or alongside a drawn line picked in the view, whose pick box stands under
/// this row.
const LINE_DIRS: &[(&str, &str)] =
    &[("x", "routing.3d.dir_x"), ("y", "routing.3d.dir_y"), ("angle", "routing.3d.dir_angle"), ("follow", "routing.3d.dir_follow")];

/// Where the tool may go, the engine's `Boundary`.
const BOUNDARIES: &[(&str, &str)] = &[
    ("around", "routing.3d.boundary_around"),
    ("model", "routing.3d.boundary_model"),
    ("material", "routing.3d.boundary_material"),
    ("shape", "routing.3d.boundary_shape"),
];
const ROUGH_PATTERNS: &[(&str, &str)] =
    &[("offset", "routing.2d.offset"), ("raster", "routing.2d.raster"), ("surface", "routing.3d.pattern_surface")];
const FINISH_PATTERNS: &[(&str, &str)] = &[("raster", "routing.2d.raster"), ("offset", "routing.2d.offset")];
const DEPTH_ORDERS: &[(&str, &str)] = &[("each_level", "routing.3d.each_level"), ("each_area", "routing.3d.each_area")];

const BOUNDARY: &str = "routing_3d:boundary";
const BOUNDARY_ROWS: &[Row] = &[
    row("boundary", "routing.3d.boundary_to", Input::Choice(BOUNDARIES)),
    Row { shown: Shown::WhenIsNot("boundary", "around"), ..row("boundary_offset", "routing.3d.boundary_offset", Input::Signed(-MOST, MOST)) },
];

/// The Model section's id, shared by the two 3D kinds so a fold made on one is remembered for the
/// other. The Picture section's too.
const MODEL: &str = "routing_3d:model";
const PICTURE: &str = "routing_3d:picture";

/// The Model rows: how the body is placed and sampled (the engine's `ReliefSource`). Shown only
/// while the source is a body — the engine refuses a body cut's picture placement, and a canvas
/// cut's scale would go unused.
const MODEL_ROWS: &[Row] = &[
    Row { shown: Shown::BodySource, ..row("scale", "ui.scale", Input::Ratio(0.001, 1000.0)) },
    Row { shown: Shown::BodySource, ..row("z_scale", "routing.3d.z_scale", Input::Ratio(0.001, 1000.0)) },
    Row { shown: Shown::BodySource, ..row("top_offset", "routing.3d.top_offset", Input::Signed(-MOST, MOST)) },
    Row { shown: Shown::BodySource, ..row("resolution", "routing.3d.resolution", Input::Length(0.0, MOST)) },
];

/// The Picture rows: where the picture lies and how deep it carves (the engine's `ImageRelief`,
/// held as the `image` object — the row keys' dots are the shared form's nesting). Shown only
/// while the source is a canvas.
const PICTURE_ROWS: &[Row] = &[
    Row { shown: Shown::CanvasSource, ..row("image.width", "ui.width", Input::Length(0.0, MOST)) },
    Row { shown: Shown::CanvasSource, ..row("image.x", "routing.3d.x", Input::Signed(-MOST, MOST)) },
    Row { shown: Shown::CanvasSource, ..row("image.y", "routing.3d.y", Input::Signed(-MOST, MOST)) },
    Row { shown: Shown::CanvasSource, ..row("image.invert", "routing.3d.invert", Input::Toggle) },
    Row { shown: Shown::CanvasSource, ..row("image.depth", "ui.depth", Input::Length(0.0, MOST)) },
];

const ROUGHING_SECTIONS: &[Section] = &[
    cut(&[
        row("pattern", "routing.2d.style", Input::Choice(ROUGH_PATTERNS)),
        Row { shown: Shown::WhenIsNot("pattern", "offset"), ..row("raster_angle_deg", "routing.2d.raster_angle", Input::Angle(0.0, 360.0)) },
        Row { shown: Shown::WhenIs("pattern", "raster"), ..row("edge_pass", "routing.2d.edge_pass", Input::Choice(EDGE_PASSES)) },
        row("depth_order", "routing.3d.depth_order", Input::Choice(DEPTH_ORDERS)),
        row("allowance", "routing.2d.allowance", Input::Length(0.0, MOST_ALLOWANCE)),
        row("ramp_angle_deg", "routing.2d.ramp_angle", Input::Angle(0.0, 90.0)),
    ]),
    section(BOUNDARY, "routing.3d.boundary", BOUNDARY_ROWS),
    section(MODEL, "routing.3d.model", MODEL_ROWS),
    section(PICTURE, "routing.3d.picture", PICTURE_ROWS),
    side_section(),
    copies_section(),
];

const FINISHING_SECTIONS: &[Section] = &[
    cut(&[
        row("pattern", "routing.2d.style", Input::Choice(FINISH_PATTERNS)),
        Row { shown: Shown::WhenIs("pattern", "raster"), ..row("direction", "ui.direction", Input::Choice(RASTER_DIRS)) },
        Row { shown: Shown::WhenIs("direction", "angle"), ..row("raster_angle_deg", "routing.2d.raster_angle", Input::Angle(0.0, 360.0)) },
        Row { shown: Shown::WhenIs("pattern", "offset"), ..row("cut_direction", "ui.direction", Input::Choice(DIRECTIONS)) },
        Row { shown: Shown::WhenIs("pattern", "offset"), ..row("retract", "routing.3d.retract", Input::Toggle) },
        row("allowance", "routing.2d.allowance", Input::Length(0.0, MOST_ALLOWANCE)),
        row("tolerance", "routing.3d.tolerance", Input::Length(0.0, MOST)),
        Row { shown: Shown::MoreTools, ..row("least_detail", "routing.3d.least_detail", Input::Length(0.0, MOST)) },
        Row { shown: Shown::MoreTools, ..row("rest_offset", "routing.3d.rest_offset", Input::Length(0.0, MOST)) },
    ]),
    section(BOUNDARY, "routing.3d.boundary", BOUNDARY_ROWS),
    section(MODEL, "routing.3d.model", MODEL_ROWS),
    section(PICTURE, "routing.3d.picture", PICTURE_ROWS),
    side_section(),
    copies_section(),
];

/// Photo V-Carve's rows, at the top level: the engine's `PhotoParams` holds its placement beside
/// its depths, not under an `image`. A picture kind: its source is the drop-down alone.
const PHOTO_SECTIONS: &[Section] = &[
    cut(&[
        row("width", "ui.width", Input::Length(0.0, MOST)),
        row("x", "routing.3d.x", Input::Signed(-MOST, MOST)),
        row("y", "routing.3d.y", Input::Signed(-MOST, MOST)),
        row("invert", "routing.3d.invert", Input::Toggle),
        row("line_spacing", "routing.3d.line_spacing", Input::Length(0.0, MOST)),
        row("max_depth", "routing.vcarve.max_depth", Input::Length(0.0, MOST)),
        row("min_depth", "routing.3d.min_depth", Input::Length(0.0, MOST)),
        row("direction", "ui.direction", Input::Choice(LINE_DIRS)),
        Row { shown: Shown::WhenIs("direction", "angle"), ..row("line_angle_deg", "routing.3d.line_angle", Input::Angle(0.0, 180.0)) },
        row("cross_hatch", "routing.3d.cross_hatch", Input::Toggle),
        START_DEPTH_ROW,
        row("lift_length", "routing.3d.lift_length", Input::Length(0.0, MOST)),
    ]),
    side_section(),
    copies_section(),
];

/// How a laser burns shades, the engine's `PictureShading`.
const SHADINGS: &[(&str, &str)] =
    &[("grayscale", "routing.picture.shades"), ("dots", "routing.picture.dots"), ("pattern", "routing.picture.dot_pattern")];

const LASER_PICTURE_SECTIONS: &[Section] = &[
    cut(&[
        row("width", "ui.width", Input::Length(0.0, MOST)),
        row("x", "routing.3d.x", Input::Signed(-MOST, MOST)),
        row("y", "routing.3d.y", Input::Signed(-MOST, MOST)),
        row("invert", "routing.3d.invert", Input::Toggle),
        row("line_spacing", "routing.3d.line_spacing", Input::Length(0.0, MOST)),
        row("line_angle_deg", "routing.3d.line_angle", Input::Angle(0.0, 180.0)),
        row("both_ways", "routing.picture.both_ways", Input::Toggle),
        row("skip_white", "routing.picture.skip_white", Input::Toggle),
        row("overscan", "routing.laser.overscan", Input::Length(0.0, 100.0)),
    ]),
    section(
        POWER,
        "routing.laser.power_section",
        &[
            row("shading", "routing.picture.shading", Input::Choice(SHADINGS)),
            Row { help: Some("routing.laser.power_help"), ..row("power_pct", "routing.laser.power", Input::Percent) },
            Row {
                shown: Shown::WhenIs("shading", "grayscale"),
                help: Some("routing.picture.min_power_help"),
                ..row("min_power_pct", "routing.picture.min_power", Input::Percent)
            },
            Row { help: Some("routing.laser.feed_help"), ..row("feed", "routing.laser.feed", Input::Feed) },
        ],
    ),
    side_section(),
    copies_section(),
];

/// The kinds this file's dialogs make, in the ribbon's order.
pub(crate) const KINDS: &[KindDef] = &[
    KindDef {
        command: ROUGHING_3D,
        title: "cmd.routing.toolpath.roughing_3d",
        sections: ROUGHING_SECTIONS,
        source: Source::Body,
        clear: false,
        preview_toggle: true,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::Roughing3d(Default::default()),
    },
    KindDef {
        command: FINISHING_3D,
        title: "cmd.routing.toolpath.finishing_3d",
        sections: FINISHING_SECTIONS,
        source: Source::Body,
        clear: false,
        preview_toggle: true,
        more: Some(MoreTools { key: "more_tools", label: "routing.3d.more_tool", clears: false }),
        starts: false,
        tabs: false,
        default: || Kind::Finishing3d(Default::default()),
    },
    KindDef {
        command: PHOTO_VCARVE,
        title: "cmd.routing.toolpath.photo_vcarve",
        sections: PHOTO_SECTIONS,
        source: Source::Canvas,
        clear: false,
        preview_toggle: true,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::PhotoVcarve(Default::default()),
    },
    KindDef {
        command: LASER_PICTURE,
        title: "cmd.routing.toolpath.laser_picture",
        sections: LASER_PICTURE_SECTIONS,
        source: Source::Canvas,
        clear: false,
        preview_toggle: true,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::LaserPicture(Default::default()),
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::Kind as DialogKind;
    use crate::dialogs_routing_2d::{RoutingToolpath, Slot, def_of_command, def_of_kind, job_units};
    use crate::scenario::{Harness, handle_at};
    use serde_json::{Value, json};
    use solidcraft_engine::Sel;

    fn form(h: &Harness) -> RoutingToolpath {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(DialogKind::RoutingToolpath(s)) => s.clone(),
            _ => panic!("no toolpath form: {:?}", h.app.status),
        }
    }

    fn set(h: &mut Harness, key: &str, slot: Slot) {
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.set_slot(key, slot);
        }
    }

    /// A job with a flat end mill, a ball nose and a V-bit, a block body, and a small picture
    /// inserted as a canvas; the block's name and the canvas's id come back with it.
    fn routed() -> (Harness, u64) {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0})).unwrap();
        h.app
            .session
            .execute("routing.tool.add", &json!({"name": "Bit", "kind": "end_mill", "diameter": 6.35, "pass_depth": 2.0, "stepover": 0.4}))
            .unwrap();
        h.app
            .session
            .execute("routing.tool.add", &json!({"name": "Ball", "kind": "ball_nose", "diameter": 3.175, "pass_depth": 10.0, "stepover": 0.1}))
            .unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "V", "kind": "v_bit", "diameter": 6.35, "angle_deg": 60.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Laser", "kind": "laser", "diameter": 0.1, "power_pct": 60.0})).unwrap();
        h.app
            .session
            .execute("solid.box", &json!({"length": 40.0, "width": 30.0, "height": 10.0, "corner": [0, 0, 0], "body_name": "Block"}))
            .unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([120, 120, 120, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let placed = h
            .app
            .session
            .execute("canvas.insert", &json!({"path": crate::scenario::image_file(&png.into_inner()), "plane": "XY", "name": "Picture"}))
            .unwrap();
        let canvas = placed["canvas"].as_u64().expect("canvas.insert gives the canvas's id");
        (h, canvas)
    }

    /// All the kinds open from the ribbon on the engine's own defaults: the values OK would send
    /// are the ones the engine holds for a toolpath made with the required fields only.
    #[test]
    fn every_kind_opens_on_the_engines_defaults() {
        for (command, tool) in [(ROUGHING_3D, "Bit"), (FINISHING_3D, "Bit"), (PHOTO_VCARVE, "V"), (LASER_PICTURE, "Laser")] {
            let (mut h, canvas) = routed();
            let def = def_of_command(command).unwrap();
            let sources = json!([{"type": "canvas", "canvas": canvas}]);
            let made = h.app.session.execute(command, &json!({"tool": tool, "sources": sources})).unwrap();
            let held = made["toolpath"]["kind"].clone();
            let opened = RoutingToolpath::fresh(def, job_units(&h.app)).params(&h.app).unwrap();
            for (key, value) in &opened {
                // The toolpath's own, not its kind's: held as none, shown as one by one.
                if key == "copies" {
                    assert_eq!((&made["toolpath"][key], value), (&Value::Null, &json!({"columns": 1, "rows": 1})), "{}", command);
                    continue;
                }
                if matches!(key.as_str(), "tool" | "name" | "id" | "type" | "material_side") {
                    continue;
                }
                // The picture rows read the engine's `image` object's fields.
                let engine = match key.split_once('.') {
                    Some((group, field)) => held.get(group).and_then(|g| g.get(field)).cloned().unwrap_or(Value::Null),
                    None => held.get(key).cloned().unwrap_or(Value::Null),
                };
                assert_eq!(&engine, value, "{command}: {key} opens as {value}, the engine holds {engine}");
            }
        }
    }

    /// The lines' angle goes with the raster's direction: an offset pattern has neither.
    #[test]
    fn an_offset_finish_shows_no_line_angle() {
        let (mut h, _) = routed();
        h.app.start(FINISHING_3D);
        h.frames(3);
        let angled = RASTER_DIRS.iter().position(|(word, _)| *word == "angle").unwrap();
        set(&mut h, "direction", Slot::Choice(angled));
        for (word, shown) in [("raster", true), ("offset", false)] {
            let at = FINISH_PATTERNS.iter().position(|(w, _)| *w == word).unwrap();
            set(&mut h, "pattern", Slot::Choice(at));
            assert_eq!(form(&h).params(&h.app).unwrap().contains_key("raster_angle_deg"), shown, "{word}");
        }
    }

    /// The roughing form with a body pick OKs the toolpath the form shows in one undo step: the
    /// body source, the cutting rows, and the Model rows (the Picture rows stay out — the engine
    /// refuses a picture placement for a body cut).
    #[test]
    fn the_roughing_form_writes_the_toolpath_it_shows() {
        let (mut h, _canvas) = routed();
        h.app.start(ROUGHING_3D);
        h.frames(3);
        assert_eq!(form(&h).value_of("allowance"), Some(json!(0.3)), "the engine's default allowance");
        assert!(handle_at("dialog:routing_2d:allowance").is_some(), "the fields are drawn");
        assert!(handle_at("dialog:routing_2d:canvas").is_some(), "the picture picker is");
        assert!(handle_at("dialog:routing_2d:preview").is_some(), "and the Preview toggle");
        set(&mut h, "allowance", Slot::Number(0.8));
        set(&mut h, "scale", Slot::Number(1.5));
        h.frames(2);
        // The pick: the block's body.
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Body { name: "Block".into() });
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        assert_eq!(tp["kind"]["allowance"].as_f64(), Some(0.8));
        assert_eq!(tp["kind"]["scale"].as_f64(), Some(1.5));
        assert_eq!(tp["kind"]["image"], Value::Null, "a body cut holds no picture");
        // The list carries only the source count; the doc holds the ref itself.
        let held = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0].sources.clone();
        assert!(
            matches!(&held[..], [solidcraft_engine::feature_routing::SourceRef::Body { name, .. }] if name == "Block"),
            "the body the form picked: {held:?}"
        );
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        h.app.session.execute("edit.undo", &json!({})).unwrap();
        assert!(
            h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"].as_array().unwrap().is_empty(),
            "one undo step takes the toolpath away"
        );
    }

    /// A picture in the drop-down turns the source into a canvas: the Picture section's rows go
    /// out as the engine's `image` object, the Model rows stay out, and the pick is the canvas —
    /// the body pick in the view is left behind (the two sections never show together).
    #[test]
    fn a_picture_source_sends_the_image_object_and_the_canvas() {
        let (mut h, canvas) = routed();
        h.app.start(ROUGHING_3D);
        h.frames(3);
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.canvas = 1;
        }
        set(&mut h, "image.width", Slot::Number(40.0));
        set(&mut h, "image.depth", Slot::Number(2.5));
        h.frames(2);
        // The body pick is still in the form's pick box; the picture takes precedence.
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Body { name: "Block".into() });
        h.frames(2);
        let cmds = crate::dialogs_routing_2d::commands(&h.app, &form(&h), &h.app.dialog.as_ref().unwrap().inputs).unwrap();
        assert_eq!(cmds[0].1["sources"], json!([{"type": "canvas", "canvas": canvas}]), "the picture is the source");
        assert_eq!(cmds[0].1["image"]["width"].as_f64(), Some(40.0));
        assert_eq!(cmds[0].1["image"]["depth"].as_f64(), Some(2.5));
        assert!(cmds[0].1.get("scale").is_none(), "the Model rows stay out of a canvas cut");
        // And OK writes it: the toolpath cuts the picture as a relief.
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        let held = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0].sources.clone();
        assert!(
            matches!(&held[..], [solidcraft_engine::feature_routing::SourceRef::Canvas { canvas: c }] if *c == solidcraft_engine::feature_routing::CanvasId::Numbered(canvas)),
            "the picture is the source: {held:?}"
        );
        assert_eq!(tp["kind"]["image"]["width"].as_f64(), Some(40.0), "the picture's width the form set");
        assert_eq!(tp["kind"]["image"]["depth"].as_f64(), Some(2.5));
    }

    /// The Model and Picture sections never show together: the form holds one source, a body or a
    /// canvas, and each section's rows go with it.
    #[test]
    fn the_model_and_picture_sections_never_show_together() {
        let (mut h, _canvas) = routed();
        h.app.start(ROUGHING_3D);
        h.frames(3);
        let body = form(&h).params(&h.app).unwrap();
        assert!(body.get("scale").is_some() && body.get("image").is_none(), "a body cut shows the Model rows");
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.canvas = 1;
        }
        h.frames(2);
        let picture = form(&h).params(&h.app).unwrap();
        assert!(picture["image"]["width"].is_number() && picture.get("scale").is_none(), "a canvas cut shows the Picture rows");
        // The finishing form behaves the same (the two 3D kinds share the sections).
        let (mut h, _canvas) = routed();
        h.app.start(FINISHING_3D);
        h.frames(3);
        let body = form(&h).params(&h.app).unwrap();
        assert!(body.get("tolerance").is_some() && body.get("scale").is_some() && body.get("image").is_none());
    }

    /// Photo V-Carve is a picture kind: no body pick at all, its source the drop-down alone, and
    /// with none chosen the engine refuses the create with its own reason, the form kept open.
    #[test]
    fn photo_vcarve_takes_a_canvas_only() {
        let (mut h, canvas) = routed();
        h.app.start(PHOTO_VCARVE);
        h.frames(3);
        // A canvas has no view pick: the one pick box is the line the grooves can follow, shown
        // under the direction row while they do.
        let inputs = &h.app.dialog.as_ref().unwrap().inputs;
        assert!(
            matches!(&inputs[..], [one] if one.label == crate::dialogs_routing_2d::FOLLOW_LINES && one.follows_control),
            "a canvas has no view pick"
        );
        assert_eq!(form(&h).value_of("width"), Some(json!(100.0)), "the engine's default picture width");
        // Without a picture chosen, the engine refuses: the form stays open with its reason.
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_some(), "the refusal keeps the form open");
        let refused = h.app.dialog.as_ref().unwrap().error.clone().unwrap_or_default();
        assert!(refused.contains("sources"), "the engine says why: {refused:?}");
        // With the picture chosen, OK writes the toolpath: the placement rows at the top level.
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.canvas = 1;
        }
        set(&mut h, "line_spacing", Slot::Number(0.5));
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        let held = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0].sources.clone();
        assert!(
            matches!(&held[..], [solidcraft_engine::feature_routing::SourceRef::Canvas { canvas: c }] if *c == solidcraft_engine::feature_routing::CanvasId::Numbered(canvas)),
            "the picture is the source: {held:?}"
        );
        assert_eq!(tp["kind"]["line_spacing"].as_f64(), Some(0.5));
        assert!(tp["kind"].get("image").is_none(), "Photo V-Carve's rows stand at the top level");
    }

    /// The lowest power belongs to shades: with dots, which burn at one power, its row goes and it is
    /// not sent.
    #[test]
    fn a_laser_picture_of_dots_has_no_lowest_power() {
        let (mut h, _) = routed();
        h.app.start(LASER_PICTURE);
        h.frames(3);
        for (word, shown) in [("grayscale", true), ("dots", false), ("pattern", false)] {
            let at = SHADINGS.iter().position(|(w, _)| *w == word).unwrap();
            set(&mut h, "shading", Slot::Choice(at));
            h.frames(2);
            let sent = form(&h).params(&h.app).unwrap();
            assert_eq!(sent["shading"], json!(word));
            assert_eq!(sent.contains_key("min_power_pct"), shown, "{word}");
        }
    }

    /// Grooves that follow a line. The form picks the line's curves under the direction row; with
    /// none picked, or curves that don't join end to end, it shows the command's refusal as it is.
    /// With one line it writes the toolpath, which opens again on that line.
    #[test]
    fn photo_grooves_follow_the_line_picked() {
        let (mut h, _canvas) = routed();
        let line = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Line"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.line", &json!({"points": [[10, 10], [60, 10]]})).unwrap();
        h.app.session.execute("sketch.line", &json!({"points": [[10, 30], [60, 30]]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        let inspected = h.app.session.execute("sketch.inspect", &json!({"sketch": line})).unwrap();
        let curves: Vec<Sel> = inspected["curves"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| Sel::SketchCurve { id: c["id"].as_str().unwrap().to_string(), sketch: Some(line) })
            .collect();
        assert_eq!(curves.len(), 2, "two lines apart");
        h.app.start(PHOTO_VCARVE);
        h.frames(3);
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.canvas = 1;
        }
        let follow = LINE_DIRS.iter().position(|(w, _)| *w == "follow").unwrap();
        set(&mut h, "direction", Slot::Choice(follow));
        let pick = |h: &mut Harness, items: &[Sel]| {
            let box_ = h.app.dialog.as_mut().unwrap().inputs.iter_mut().find(|i| i.label == crate::dialogs_routing_2d::FOLLOW_LINES).unwrap();
            box_.items = items.to_vec();
            h.frames(2);
        };
        let ok = |h: &mut Harness| {
            h.step(&json!({"key": "Enter"})).unwrap();
            h.settle();
            h.app.dialog.as_ref().map(|d| d.error.clone().unwrap_or_default())
        };
        pick(&mut h, &[]);
        // With no line the canvas goes alone, and the engine's source check says what is missing.
        let refused = ok(&mut h).expect("no line: the form stays open");
        assert!(refused.contains("the line's `curves`"), "the command's refusal: {refused:?}");
        pick(&mut h, &curves);
        let refused = ok(&mut h).expect("two lines apart: the form stays open");
        assert!(refused.contains("join end to end"), "the command's refusal: {refused:?}");
        pick(&mut h, &curves[..1]);
        assert_eq!(ok(&mut h), None, "one line: the toolpath is written");
        let tp = &h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0];
        let held = serde_json::to_value(&tp.sources).unwrap();
        assert_eq!(held.as_array().map(Vec::len), Some(2), "the picture and the line: {held}");
        assert_eq!(held[1]["type"], "curves", "{held}");
        let id = tp.id.0;
        let Some((DialogKind::RoutingToolpath(s), inputs)) = crate::dialogs_routing_2d::edit(&h.app, id) else { panic!("the toolpath opens") };
        assert_eq!(inputs[0].items, curves[..1], "an edit opens on its line");
        let sent = crate::dialogs_routing_2d::commands(&h.app, &s, &inputs).unwrap();
        assert!(sent[0].1.get("sources").is_none(), "kept, so not sent again");
    }

    /// A picture with a random id is listed in the drop-down like a numbered one, and picking it
    /// writes the source in the characters its id writes as; an edit of that toolpath opens on it
    /// again (the list filtered to numbered ids, so a random-id picture vanished from it and could
    /// never be picked from the form).
    #[test]
    fn a_random_id_picture_is_listed_picked_and_reopened() {
        let (mut h, _canvas) = routed();
        let id = solidcraft_engine::doc::ids::ObjectId::from_random_bits(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
        let chars = id.encode();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba([120, 120, 120, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        h.app.session.doc_mut().canvases.push(solidcraft_engine::doc::canvas::Canvas {
            id,
            name: "Random Picture".into(),
            format: "png".into(),
            data: png.into_inner().into(),
            pixels: [8, 8],
            orientation: 1,
            plane: solidcraft_engine::doc::PlaneRef::Origin { name: "XY".into() },
            center: cad_values::Vec2::new(0.0, 0.0),
            width: 8.0,
            height: None,
            angle: 0.0,
            opacity: 1.0,
            flip: false,
            visible: true,
            locked: false,
            component: 0,
            anchor: None,
        });
        // The drop-down lists it, after the numbered picture.
        let at = canvas_options(&h.app)
            .iter()
            .position(|(cid, name)| *cid == CanvasId::Text(chars.clone()) && name == "Random Picture")
            .expect("the random-id picture is listed");
        h.app.start(PHOTO_VCARVE);
        h.frames(3);
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.canvas = at + 1;
        }
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let held = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0].sources.clone();
        assert!(
            matches!(&held[..], [solidcraft_engine::feature_routing::SourceRef::Canvas { canvas: c }] if *c == CanvasId::Text(chars.clone())),
            "the picture is the source: {held:?}"
        );
        // An edit of that toolpath opens on it: the picker is on the random picture.
        let toolpath = h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"][0]["id"].as_u64().unwrap();
        let Some((kind, _)) = crate::dialogs_routing_2d::edit(&h.app, toolpath) else { panic!("the toolpath opens") };
        let s = match &kind {
            DialogKind::RoutingToolpath(s) => s.clone(),
            _ => panic!("the toolpath opens on its own kind"),
        };
        assert_eq!(s.canvas, at + 1, "the edit opens on the picture it cuts");
    }

    /// The 3D dialogs open without previewing — opening and editing values runs no preview — and
    /// the Preview toggle turns one on: the preview's toolpath lines arrive only with it on.
    #[test]
    fn the_preview_toggle_gates_the_preview() {
        let (mut h, _canvas) = routed();
        h.app.start(ROUGHING_3D);
        h.frames(3);
        assert!(!form(&h).preview, "the dialog opens without previewing");
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Body { name: "Block".into() });
        h.frames(30);
        h.settle();
        assert!(h.app.preview.routing.is_none(), "opening and picking run no preview");
        assert!(h.app.preview.error.is_none(), "and nothing is refused either");
        // The toggle on: the preview computes the toolpath and its lines arrive. The compute runs
        // on the preview worker, so each frame waits for it to answer.
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.preview = true;
        }
        h.frames_after_preview(30);
        let routing = h.app.preview.routing.take();
        assert!(routing.is_some(), "the toggle on runs one preview: {:?}", h.app.preview.error);
        let (toolpath, segments) = routing.unwrap();
        assert!(!segments.is_empty(), "the roughing's lines draw: {toolpath}");
    }

    /// An edit reopens the form filled in from the toolpath — the picture's rows lifted from the
    /// engine's `image` object, the picture picker on the canvas it cuts — and OK changes only
    /// what the form changed.
    #[test]
    fn an_edit_reopens_filled_and_keeps_what_it_does_not_show() {
        let (mut h, canvas) = routed();
        let sources = json!([{"type": "canvas", "canvas": canvas}]);
        let made = h
            .app
            .session
            .execute(ROUGHING_3D, &json!({"tool": "Bit", "sources": sources, "allowance": 0.6, "image": {"width": 30.0, "depth": 2.0}}))
            .unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        h.app.session.execute("routing.toolpath.enable", &json!({"toolpath": id, "enabled": false})).unwrap();
        let Some((kind, inputs)) = crate::dialogs_routing_2d::edit(&h.app, id) else { panic!("the toolpath opens") };
        let s = match &kind {
            DialogKind::RoutingToolpath(s) => s.clone(),
            _ => panic!("the toolpath opens on its own kind"),
        };
        assert_eq!((s.id, s.name.as_str(), s.value_of("allowance")), (Some(id), "3D Roughing 1", Some(json!(0.6))), "the form opens on the toolpath");
        assert_eq!(s.canvas, 1, "the picture picker opens on the canvas it cuts");
        assert_eq!(s.value_of("image.width"), Some(json!(30.0)), "the picture's rows lifted from `image`");
        assert_eq!(s.value_of("image.depth"), Some(json!(2.0)));
        assert!(!s.preview, "the edit opens without previewing too");
        h.app.dialog = Some(crate::dialogs::Dialog::new(kind, inputs));
        h.frames(2);
        set(&mut h, "allowance", Slot::Number(0.9));
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        assert_eq!((tp["id"].as_u64(), tp["kind"]["allowance"].as_f64(), tp["enabled"].as_bool()), (Some(id), Some(0.9), Some(false)));
        assert_eq!(tp["kind"]["image"]["depth"].as_f64(), Some(2.0), "the edit keeps the picture's depth");
    }

    /// Opening a form and pressing OK changes no value: a picture 700 mm wide stays that wide.
    #[test]
    fn a_form_opened_and_closed_changes_no_large_value() {
        let (mut h, canvas) = routed();
        let sources = json!([{"type": "canvas", "canvas": canvas}]);
        let image = json!({"width": 700.0, "x": -600.0, "y": 600.0, "depth": 2.0});
        let reopen = crate::dialogs_routing_2d::reopens_unchanged;
        reopen(&mut h, ROUGHING_3D, &json!({"tool": "Bit", "sources": sources, "image": image, "resolution": 12.0}));
        reopen(&mut h, FINISHING_3D, &json!({"tool": "Ball", "sources": sources, "image": image, "resolution": 12.0}));
        reopen(
            &mut h,
            PHOTO_VCARVE,
            &json!({"tool": "V", "sources": sources, "width": 700.0, "x": -600.0, "line_spacing": 120.0, "start_depth": 600.0}),
        );
    }

    /// A value the form cannot hold is refused before the command runs; hostile values never
    /// panic, in the form or in the engine.
    #[test]
    fn hostile_values_never_panic() {
        let (mut h, canvas) = routed();
        let mut s = RoutingToolpath::fresh(def_of_command(ROUGHING_3D).unwrap(), job_units(&h.app));
        s.set_slot("allowance", Slot::Number(f64::NAN));
        assert!(s.params(&h.app).is_err(), "NaN is refused before the command runs");
        for bad in [f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
            let mut s = RoutingToolpath::fresh(def_of_command(PHOTO_VCARVE).unwrap(), job_units(&h.app));
            s.set_slot("line_spacing", Slot::Number(bad));
            let _ = s.params(&h.app);
            // The engine takes what the form sends and never panics on it.
            let _ = h.app.session.execute(
                PHOTO_VCARVE,
                &json!({
                    "tool": "V",
                    "sources": [{"type": "canvas", "canvas": canvas}],
                    "line_spacing": if bad.is_finite() { bad } else { 1.0 },
                }),
            );
        }
    }

    /// A held 3D kind finds its definition back (the Toolpaths folder's Edit), and the definition
    /// carries the family's traits: the body-or-canvas source and the Preview toggle.
    #[test]
    fn a_held_3d_kind_finds_its_definition_back() {
        let (mut h, canvas) = routed();
        let sources = json!([{"type": "canvas", "canvas": canvas}]);
        let made = h.app.session.execute(FINISHING_3D, &json!({"tool": "Ball", "sources": sources})).unwrap();
        let held: Kind = serde_json::from_value(made["toolpath"]["kind"].clone()).unwrap();
        let def = def_of_kind(&held).expect("a held 3D kind finds its definition");
        assert_eq!(def.command, FINISHING_3D);
        assert!(matches!(def.source, Source::Body), "finishing cuts a body or a canvas");
        assert!(def.preview_toggle, "and opens without previewing");
        let mut s = RoutingToolpath::fresh(def, job_units(&h.app));
        assert!(!s.previews(), "the toggle gates the preview");
        s.preview = true;
        assert!(s.previews(), "and the toggle turns it on");
    }
}
