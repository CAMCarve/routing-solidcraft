//! The Machines panel's evidence: the list at 1280×720 and in a small window, and the New Machine
//! form over it. Rendered from the egui meshes without a GPU, like [`crate::disclosure_render`].

use solidcraft_engine::feature_routing::starter_ids::machine as starter_machine;
use std::collections::HashMap;

use egui::{ColorImage, TextureId};
use serde_json::json;
use solidcraft_ui_egui::scenario::Harness;

use crate::raster;

fn shots_dir() -> std::path::PathBuf {
    std::env::var_os("SOLIDCRAFT_SCENARIO_SHOTS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/machines-panel-review"))
}

/// The panel open on the user's machine library, resized to fit the window.
fn opened(width: u32, height: u32) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": width, "height": height}));
    h.app.start("routing.machine.list");
    h.frames(4);
    h.app
        .run_panel_command(
            "panel.resize",
            &json!({
                "target": {"type": "instance", "id": "machines"},
                "size": {"width": (470.0_f32).min(width as f32 - 40.0), "height": (560.0_f32).min(height as f32 - 40.0)},
                "thickness_only": true
            }),
        )
        .unwrap();
    h.frames(4);
    h
}

/// The list, painted on a fresh context: the software renderer needs the fonts and theme it sets up,
/// and a context with no texture state of its own, so the first paint allocates every texture into
/// the fresh map below (a context that already drew would hand back partial deltas for textures the
/// map never saw). The harness's own context is left alone until here, its frames untouched: a
/// context that has already drawn keeps texture state the fresh map never saw.
fn shoot(h: &mut Harness, width: u32, height: u32, name: &str) {
    let dir = shots_dir();
    std::fs::create_dir_all(&dir).unwrap();
    h.ctx = egui::Context::default();
    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
    solidcraft_theme::apply(&h.ctx);
    let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
    let size = egui::vec2(width as f32, height as f32);
    for _ in 0..8 {
        raster::paint_at(h, &mut textures, vec![], size);
    }
    let output = raster::paint_at(h, &mut textures, vec![], size);
    raster::raster(h, &textures, output).save(dir.join(format!("machines-{name}.png"))).unwrap();
}

#[test]
fn the_machines_panel_renders_at_full_and_small_sizes() {
    // The panel reads the user's machine library; without a data folder there is nothing to show.
    let Some(dir) = solidcraft_engine::recovery::data_dir() else { return };
    // The shots go on a public pull request: they show the starter machines only, never the
    // user's own. The library is held as it was and put back when the test ends; without the file
    // the panel's first read makes it with the starters in it.
    std::fs::create_dir_all(&dir).unwrap();
    let _held = solidcraft_ui_egui::scenario::HeldFile::hold(dir.join("machines.json")).unwrap();
    let _ = std::fs::remove_file(dir.join("machines.json"));
    for (width, height) in [(1280, 720), (860, 580)] {
        let mut h = opened(width, height);
        assert!(h.app.routing_machines_panel.is_some(), "the Machines panel is open");
        shoot(&mut h, width, height, &format!("{width}x{height}"));
    }
    let mut h = opened(1280, 720);
    // The button's published target, as the find and Restore buttons are clicked: the row's own
    // handle, not the accessibility tree, so the form opens whether or not the tree is at hand.
    h.step(&json!({"click": {"handle": "routing-machines:new"}})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(solidcraft_ui_egui::dialogs::Kind::RoutingMachine(_))));
    shoot(&mut h, 1280, 720, "1280x720-new");
}

/// CAMCarve/routing#91's evidence: the Machine Setup on a job that picked the starter router and
/// holds one setting as its own, at 1280×720 and in a small window, the starter machines only.
#[test]
fn the_machine_setup_renders_with_its_machine() {
    let Some(dir) = solidcraft_engine::recovery::data_dir() else { return };
    std::fs::create_dir_all(&dir).unwrap();
    let _held = solidcraft_ui_egui::scenario::HeldFile::hold(dir.join("machines.json")).unwrap();
    let _ = std::fs::remove_file(dir.join("machines.json"));
    for (width, height) in [(1280, 720), (860, 580)] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": width, "height": height}));
        h.app.session.execute("routing.machine_setup", &json!({"machine": starter_machine::GENERIC_GRBL_ROUTER})).unwrap();
        h.app.session.execute("routing.machine_setup", &json!({"safe_z": 12.0})).unwrap();
        h.app.start("routing.machine_setup");
        h.frames(4);
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(solidcraft_ui_egui::dialogs::Kind::RoutingSetup(_))));
        shoot(&mut h, width, height, &format!("setup-{width}x{height}"));
    }
}
