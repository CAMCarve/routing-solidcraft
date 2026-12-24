//! Screenshots of the newer toolpath forms, rendered from the egui meshes
//! without a GPU, like [`crate::machines_panel_render`]: the Thread Mill's presets, Photo V-Carve
//! following a drawn line, a cut laid onto a body, Select by filter, and the Toolpaths panel's
//! Templates menu. Ignored in the usual runs: `cargo test --test integration routing_forms -- --ignored`.

use std::collections::HashMap;

use egui::{ColorImage, TextureId};
use serde_json::{Value, json};
use solidcraft_ui_egui::scenario::Harness;

use crate::raster;

const W: u32 = 1280;
const H: u32 = 900;

fn shots_dir() -> std::path::PathBuf {
    std::env::var_os("SOLIDCRAFT_SCENARIO_SHOTS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/routing-forms-review"))
}

/// Painted on a fresh context, as the Machines panel's shots are, at the usual size.
fn shoot(h: &mut Harness, name: &str) {
    shoot_after(h, name, &[], egui::vec2(W as f32, H as f32));
}

/// Painted on a fresh context at `size`, after clicking `clicks` there in turn: a popup's open
/// state and a section's fold live in the context, so they are clicked in the one painted.
fn shoot_after(h: &mut Harness, name: &str, clicks: &[&str], size: egui::Vec2) {
    let dir = shots_dir();
    std::fs::create_dir_all(&dir).unwrap();
    h.ctx = egui::Context::default();
    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
    solidcraft_theme::apply(&h.ctx);
    let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
    for _ in 0..8 {
        raster::paint_at(h, &mut textures, vec![], size);
    }
    for step in clicks {
        // `wheel:<handle>`: the wheel turned over that handle, scrolling down what holds it.
        if let Some(handle) = step.strip_prefix("wheel:") {
            let at = solidcraft_ui_registry::handle_at(handle).unwrap_or_else(|| panic!("{name}: {handle} is drawn"));
            let wheel = egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -800.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            };
            raster::paint_at(h, &mut textures, vec![egui::Event::PointerMoved(at), wheel], size);
            for _ in 0..8 {
                raster::paint_at(h, &mut textures, vec![], size);
            }
            continue;
        }
        let handle = step;
        let at = solidcraft_ui_registry::handle_at(handle).unwrap_or_else(|| panic!("{name}: {handle} is drawn"));
        let button =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        raster::paint_at(h, &mut textures, vec![egui::Event::PointerMoved(at), button(true)], size);
        raster::paint_at(h, &mut textures, vec![button(false)], size);
        for _ in 0..4 {
            raster::paint_at(h, &mut textures, vec![], size);
        }
    }
    let output = raster::paint_at(h, &mut textures, vec![], size);
    raster::raster(h, &textures, output).save(dir.join(format!("{name}.png"))).unwrap();
}

/// Runs a command on the design, which must take it.
fn run(h: &mut Harness, command: &str, p: Value) -> Value {
    h.app.session.execute(command, &p).unwrap_or_else(|e| panic!("{command}: {e}"))
}

/// A job with a tool of each kind the shots use, a 40 x 10 mm part and a block under it.
fn job() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": W, "height": H}));
    run(&mut h, "routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0}));
    run(&mut h, "routing.tool.add", json!({"name": "6 mm end mill", "kind": "end_mill", "diameter": 6.0}));
    run(&mut h, "routing.tool.add", json!({"name": "60° V-bit", "kind": "v_bit", "diameter": 12.0, "angle_deg": 60.0}));
    run(&mut h, "routing.tool.add", json!({"name": "Thread mill", "kind": "thread_mill", "diameter": 6.35}));
    let part = run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].as_u64().unwrap();
    run(&mut h, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 20]}));
    run(&mut h, "sketch.finish", json!({}));
    (h, part)
}

fn edit(h: &mut Harness, made: &Value) {
    let id = made["toolpath"]["id"].as_u64().unwrap();
    assert!(solidcraft_ui_egui::dialogs_routing_2d::open_edit(&mut h.app, id));
    h.frames(4);
}

#[test]
#[ignore = "writes review screenshots"]
fn routing_forms_render_for_review() {
    // An M20 x 2.5 thread reopens on its series and size.
    let (mut h, _) = job();
    let hole = run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Hole"}))["sketch"].as_u64().unwrap();
    run(&mut h, "sketch.circle.center", json!({"center": [70, 30], "radius": 10}));
    run(&mut h, "sketch.finish", json!({}));
    let made = run(
        &mut h,
        "routing.toolpath.thread_mill",
        json!({"tool": "Thread mill", "name": "M20 thread", "sources": [{"type": "profiles", "sketch": hole, "loops": []}], "pitch": 2.5, "major_diameter": 20.0, "length": 10.0}),
    );
    edit(&mut h, &made);
    shoot(&mut h, "102-thread-mill-presets");

    // Photo V-Carve grooves along a drawn line.
    let (mut h, _) = job();
    let dir = std::env::temp_dir().join(format!("routing-forms-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("picture.png");
    image::RgbaImage::from_fn(64, 64, |x, y| image::Rgba([(x * 4) as u8, (y * 4) as u8, 128, 255])).save(&png).unwrap();
    let canvas = run(&mut h, "canvas.insert", json!({"path": png.to_string_lossy(), "plane": "XY", "name": "Picture"}))["canvas"].as_u64().unwrap();
    let line = run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Line"}))["sketch"].as_u64().unwrap();
    run(&mut h, "sketch.line", json!({"points": [[5, 25], [45, 40], [90, 25]]}));
    run(&mut h, "sketch.finish", json!({}));
    let curves: Vec<Value> =
        run(&mut h, "sketch.inspect", json!({"sketch": line}))["curves"].as_array().unwrap().iter().map(|c| c["id"].clone()).collect();
    let made = run(
        &mut h,
        "routing.toolpath.photo_vcarve",
        json!({"tool": "60° V-bit", "name": "Photo along the line", "direction": "follow",
               "sources": [{"type": "canvas", "canvas": canvas}, {"type": "curves", "sketch": line, "curves": [curves[0]]}]}),
    );
    edit(&mut h, &made);
    shoot(&mut h, "103-photo-follow-line");
    let _ = std::fs::remove_dir_all(&dir);

    // A pocket laid onto the block.
    let (mut h, part) = job();
    run(&mut h, "solid.box", json!({"length": 60.0, "width": 30.0, "height": 10.0, "corner": [0, 0, -10], "body_name": "Block"}));
    let made = run(
        &mut h,
        "routing.toolpath.pocket",
        json!({"tool": "6 mm end mill", "name": "Pocket on the block", "depth": 2.0,
               "sources": [{"type": "profiles", "sketch": part, "loops": []}, {"type": "body", "name": "Block"}]}),
    );
    edit(&mut h, &made);
    shoot(&mut h, "104-lay-onto-body");

    // Select by filter, unfolded, after a Select.
    let (mut h, _) = job();
    h.app.start("routing.toolpath.profile");
    h.frames(4);
    // Cut, Tabs and Entry folded and the form scrolled down, so Select by filter is in view.
    let clicks = [
        "dialog:section:Cut",
        "dialog:section:Tabs",
        "dialog:section:Entry",
        "dialog:section:Select by filter",
        "wheel:dialog:routing_2d:filter_shapes",
        "dialog:routing_2d:filter_select",
    ];
    shoot_after(&mut h, "105-select-by-filter", &clicks, egui::vec2(W as f32, H as f32));

    // The Toolpaths panel's toolbar, and its Templates menu open on a picked row.
    let (mut h, part) = job();
    run(
        &mut h,
        "routing.toolpath.profile",
        json!({"tool": "6 mm end mill", "name": "Edge", "depth": 4.0, "sources": [{"type": "profiles", "sketch": part, "loops": []}]}),
    );
    h.step(&json!({"start": "routing.list"})).unwrap();
    h.frames(4);
    h.app
        .run_panel_command(
            "panel.resize",
            &json!({"target": {"type": "instance", "id": "toolpaths"}, "size": {"width": 470, "height": 520}, "thickness_only": true}),
        )
        .unwrap();
    h.frames(4);
    shoot(&mut h, "105-toolpaths-toolbar");
    shoot_after(&mut h, "105-templates-menu", &["routing-panel:templates"], egui::vec2(W as f32, H as f32));
}
