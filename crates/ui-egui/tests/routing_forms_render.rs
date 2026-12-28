//! Screenshots of the newer toolpath forms, rendered from the egui meshes
//! without a GPU, like [`crate::machines_panel_render`]: the Thread Mill's presets, Photo V-Carve
//! following a drawn line, a cut laid onto a body, Select by filter, and the Browser's Toolpaths
//! folder with its menu. Ignored in the usual runs: `cargo test --test integration routing_forms -- --ignored`.

use std::collections::HashMap;

use egui::{ColorImage, TextureId};
use serde_json::{Value, json};
use solidcraft_ui_egui::scenario::Harness;

use crate::raster;

const W: u32 = 1280;
const H: u32 = 900;
/// The Browser shots' size, the window size the review rules ask for.
const WIDE: egui::Vec2 = egui::vec2(1280.0, 720.0);

fn shots_dir() -> std::path::PathBuf {
    std::env::var_os("SOLIDCRAFT_SCENARIO_SHOTS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/routing-forms-review"))
}

/// Painted on a fresh context, as the Machines panel's shots are, at the usual size.
fn shoot(h: &mut Harness, name: &str) {
    shoot_after(h, name, &[]);
}

/// Painted on a fresh context at the usual size, after clicking `clicks` there in turn: a popup's open
/// state and a section's fold live in the context, so they are clicked in the one painted.
fn shoot_after(h: &mut Harness, name: &str, clicks: &[&str]) {
    shoot_sized(h, name, clicks, egui::vec2(W as f32, H as f32));
}

/// [`shoot_after`] at another window size: the small-window check.
fn shoot_sized(h: &mut Harness, name: &str, clicks: &[&str], size: egui::Vec2) {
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
        // `hold:<from>><to>`: a press on one handle dragged onto another and held there, for the
        // drop mark; `<to>@<dy>` holds it `dy` points below the handle.
        if let Some((from, to)) = step.strip_prefix("hold:").and_then(|s| s.split_once('>')) {
            let at = |handle: &str| solidcraft_ui_registry::handle_at(handle).unwrap_or_else(|| panic!("{name}: {handle} is drawn"));
            let (to, dy) = to.split_once('@').map_or((to, 0.0), |(to, dy)| (to, dy.parse::<f32>().unwrap_or_else(|_| panic!("{name}: {dy}"))));
            let (from, to) = (at(from), at(to) + egui::vec2(0.0, dy));
            let press =
                egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
            raster::paint_at(h, &mut textures, vec![egui::Event::PointerMoved(from), press], size);
            for i in 1..=8 {
                raster::paint_at(h, &mut textures, vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 8.0))], size);
            }
            continue;
        }
        // `right:<handle>`: a right-click there, which opens its menu.
        let (handle, which) = match step.strip_prefix("right:") {
            Some(handle) => (handle, egui::PointerButton::Secondary),
            None => (*step, egui::PointerButton::Primary),
        };
        let at = solidcraft_ui_registry::handle_at(handle).unwrap_or_else(|| panic!("{name}: {handle} is drawn"));
        let button = |pressed| egui::Event::PointerButton { pos: at, button: which, pressed, modifiers: egui::Modifiers::NONE };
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

/// Frames for half a second: the toolpaths' times come from a worker beside the window.
fn frames_for_the_times(h: &mut Harness) {
    for _ in 0..50 {
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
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
    shoot_after(&mut h, "105-select-by-filter", &clicks);

    // The Browser's Toolpaths folder with its total time, and the folder's menu.
    let (mut h, part) = job();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    run(
        &mut h,
        "routing.toolpath.profile",
        json!({"tool": "6 mm end mill", "name": "Edge", "depth": 4.0, "sources": [{"type": "profiles", "sketch": part, "loops": []}]}),
    );
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    h.step(&json!({"start": "routing.list"})).unwrap();
    frames_for_the_times(&mut h);
    shoot_sized(&mut h, "105-toolpaths-folder", &[], WIDE);
    shoot_sized(&mut h, "105-toolpaths-folder-menu", &["right:row:toolpaths"], WIDE);
    // The Routing tab's ribbon: Sketch, Job, Toolpaths, Output and Libraries, in a large window and
    // a small one.
    shoot_sized(&mut h, "105-routing-ribbon", &["tab:ROUTING"], WIDE);
    shoot_sized(&mut h, "106-routing-ribbon-small-window", &["tab:ROUTING"], egui::vec2(800.0, 600.0));
    // The export form, with the ticked toolpaths' cutting time.
    h.app.start("routing.export_gcode");
    h.frames(4);
    shoot_sized(&mut h, "105-export-time", &[], WIDE);

    // A second toolpath cutting 25 mm into 18 mm of material: it needs attention, and the folder
    // row's warning button selects it.
    let (mut h, part) = job();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    let sources = json!([{"type": "profiles", "sketch": part, "loops": []}]);
    run(&mut h, "routing.toolpath.profile", json!({"tool": "6 mm end mill", "name": "Edge", "depth": 4.0, "sources": sources}));
    run(&mut h, "routing.toolpath.profile", json!({"tool": "6 mm end mill", "name": "Too deep", "depth": 25.0, "sources": sources}));
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    h.step(&json!({"start": "routing.list"})).unwrap();
    frames_for_the_times(&mut h);
    shoot_sized(&mut h, "105-toolpaths-attention", &[], WIDE);
    shoot_sized(&mut h, "105-toolpaths-attention-selected", &["action:toolpaths"], WIDE);
    h.call("ui.resize", json!({"width": 800, "height": 600}));
    shoot_sized(&mut h, "105-toolpaths-small-window", &[], egui::vec2(800.0, 600.0));

    // The three libraries open together: one card of tabs on the right, each tab in turn, and the
    // header's ⋯ menu; then the small window.
    let (mut h, _) = job();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    for start in ["routing.material.list", "routing.machine.list", "routing.library.list"] {
        h.step(&json!({ "start": start })).unwrap();
        h.frames(6);
    }
    shoot_sized(&mut h, "107-libraries-tools", &[], WIDE);
    h.step(&json!({"start": "routing.material.list"})).unwrap();
    h.frames(6);
    shoot_sized(&mut h, "107-libraries-materials", &[], WIDE);
    h.step(&json!({"start": "routing.machine.list"})).unwrap();
    h.frames(6);
    shoot_sized(&mut h, "107-libraries-machines", &[], WIDE);
    h.call("ui.resize", json!({"width": 800, "height": 600}));
    h.step(&json!({"start": "routing.library.list"})).unwrap();
    h.frames(6);
    shoot_sized(&mut h, "108-libraries-small-window", &[], egui::vec2(800.0, 600.0));

    // The Job Setup of a new job: Size to part off with the size and position showing, then on.
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.start("routing.job_setup");
    h.frames(4);
    shoot_sized(&mut h, "110-job-setup-new", &[], WIDE);
    shoot_sized(&mut h, "110-job-setup-new-small-window", &[], egui::vec2(800.0, 600.0));
    shoot_sized(&mut h, "110-job-setup-size-to-part", &["dialog:routing_job:fit_to_part"], WIDE);

    // Three toolpaths in the Browser, the third dragged over the first: the drop line above it.
    let (mut h, part) = job();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    let sources = json!([{"type": "profiles", "sketch": part, "loops": []}]);
    for name in ["Outline", "Pocket pass", "Final edge"] {
        run(&mut h, "routing.toolpath.profile", json!({"tool": "6 mm end mill", "name": name, "depth": 3.0, "sources": sources}));
    }
    h.settle();
    let ids: Vec<u64> = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths.iter().map(|t| t.id.0).collect();
    let hold = format!("hold:row:toolpath:{}>row:toolpath:{}", ids[2], ids[0]);
    shoot_sized(&mut h, "109-toolpath-drag", &[&hold], WIDE);
    shoot_sized(&mut h, "109-toolpath-drag-small-window", &[&hold], egui::vec2(800.0, 600.0));
    // The first dragged below the last row: the drop line under it, for the end of the order.
    let below = format!("hold:row:toolpath:{}>row:toolpath:{}@10", ids[0], ids[2]);
    shoot_sized(&mut h, "112-toolpath-drag-to-end", &[&below], WIDE);
    shoot_sized(&mut h, "112-toolpath-drag-to-end-small-window", &[&below], egui::vec2(800.0, 600.0));
    // The first and the third selected, the third dragged over the second: both move.
    run(&mut h, "select.set", json!({"items": [{"type": "toolpath", "id": ids[0]}, {"type": "toolpath", "id": ids[2]}]}));
    h.settle();
    let both = format!("hold:row:toolpath:{}>row:toolpath:{}", ids[2], ids[1]);
    shoot_sized(&mut h, "113-toolpaths-drag-together", &[&both], WIDE);
    shoot_sized(&mut h, "113-toolpaths-drag-together-small-window", &[&both], egui::vec2(800.0, 600.0));

    // Two computed profiles, one cut 25 mm deep in the 18 mm sheet: its row and its lines in the
    // view both say it needs attention.
    let (mut h, part) = job();
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    let sources = json!([{"type": "profiles", "sketch": part, "loops": []}]);
    run(&mut h, "routing.toolpath.profile", json!({"tool": "6 mm end mill", "name": "Outline", "depth": 3.0, "sources": sources}));
    let second = run(&mut h, "sketch.create", json!({"plane": "XY", "name": "Second part"}))["sketch"].as_u64().unwrap();
    run(&mut h, "sketch.rectangle.two_point", json!({"p0": [60, 25], "p1": [90, 40]}));
    run(&mut h, "sketch.finish", json!({}));
    let deep = json!([{"type": "profiles", "sketch": second, "loops": []}]);
    run(&mut h, "routing.toolpath.profile", json!({"tool": "6 mm end mill", "name": "Too deep", "depth": 25.0, "sources": deep}));
    run(&mut h, "routing.toolpath.regenerate", json!({"wait": true}));
    frames_for_the_times(&mut h);
    h.settle();
    shoot_sized(&mut h, "111-toolpath-needs-attention", &[], WIDE);
    h.call("ui.resize", json!({"width": 800, "height": 600}));
    h.frames(4);
    shoot_sized(&mut h, "111-toolpath-needs-attention-small-window", &[], egui::vec2(800.0, 600.0));

    // A new Profile ends in Apply and Done: after one Apply the form stays open, emptied of its
    // picks, and the toolpath it made is in the Browser.
    let (mut h, part) = job();
    run(&mut h, "select.set", json!({"items": [{"type": "profile", "sketch": part, "index": 0}]}));
    h.app.start("routing.toolpath.profile");
    h.frames(4);
    shoot_sized(&mut h, "118-profile-form-apply", &[], WIDE);
    h.step(&json!({"click": {"handle": "dialog:apply"}})).unwrap();
    h.frames(8);
    shoot_sized(&mut h, "118-profile-form-after-apply", &[], WIDE);
    shoot_sized(&mut h, "118-profile-form-after-apply-small-window", &[], egui::vec2(800.0, 600.0));

    // German and Korean: the Routing ribbon and the new Profile form, to check the words fit.
    for lang in ["de", "ko"] {
        let (mut h, _) = job();
        h.call("ui.prefs", json!({"language": lang}));
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.frames(4);
        shoot_sized(&mut h, &format!("116-routing-ribbon-{lang}"), &["tab:ROUTING"], WIDE);
        shoot_sized(&mut h, &format!("116-routing-ribbon-{lang}-small-window"), &["tab:ROUTING"], egui::vec2(800.0, 600.0));
        h.app.start("routing.toolpath.profile");
        h.frames(6);
        shoot_sized(&mut h, &format!("117-profile-form-{lang}"), &[], WIDE);
        shoot_sized(&mut h, &format!("117-profile-form-{lang}-small-window"), &[], egui::vec2(800.0, 600.0));
        h.call("ui.prefs", json!({"language": "en"}));
    }

    // The Edit Tool form's drawing: a 1/8 in end mill with a 1/2 in flute, a 6 mm one with a
    // 12 mm flute, which keeps the look it had, and a wide, short bit in inches.
    for (shot, tool) in [
        (
            "114-tool-figure-eighth-inch",
            json!({"name": "1/8 in end mill", "kind": "end_mill", "units": "in", "diameter": 3.175, "flute_length": 12.7}),
        ),
        ("115-tool-figure-6-mm", json!({"name": "6 mm long", "kind": "end_mill", "diameter": 6.0, "flute_length": 12.0})),
        // A wide, short bit shown in inches: its long flute callout stays inside the figure.
        (
            "119-tool-figure-wide-short-inch",
            json!({"name": "3/4 in surfacing bit", "kind": "end_mill", "units": "in", "diameter": 19.05, "flute_length": 20.0}),
        ),
    ] {
        let (mut h, _) = job();
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        let id = run(&mut h, "routing.tool.add", tool)["tool"]["id"].as_str().map(str::to_string);
        h.step(&json!({"start": "routing.library.list"})).unwrap();
        h.frames(4);
        let id = id.unwrap_or_else(|| {
            run(&mut h, "routing.list", json!({}))["tools"].as_array().unwrap().last().unwrap()["id"].as_str().unwrap().to_string()
        });
        h.call("ui.menu", json!({"x": 400.0, "y": 400.0, "target": {"type": "tool", "id": id}}));
        h.frames(2);
        h.call("ui.menuPick", json!({"item": "ui.toolEdit"}));
        h.frames(4);
        assert!(h.app.dialog.is_some(), "the Edit Tool form is open for {shot}");
        shoot_sized(&mut h, shot, &[], WIDE);
        h.call("ui.resize", json!({"width": 800, "height": 600}));
        h.frames(4);
        shoot_sized(&mut h, &format!("{shot}-small-window"), &[], egui::vec2(800.0, 600.0));
    }
}
