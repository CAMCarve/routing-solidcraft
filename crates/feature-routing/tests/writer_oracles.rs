//! Three of Carvepath's oracle tests the writer makes portable, over geometry solidcore
//! computes: a thread program, an outside profile whose corners come out as arcs, and the G4
//! dwell line at the bottom of every hole. Ported from `CAMCarve/carvepath` (Apache-2.0)
//! `crates/engine/tests/ops2.rs` (`thread_gcode_rises_one_pitch_per_turn`, l.202) and
//! `crates/engine/tests/ops.rs` (`an_outside_profile_writes_its_corners_as_arcs`, l.839,
//! `drilling_dwell_is_written`, l.596), under upstream's names and numbers.
//!
//! Upstream's operation builders return an `Operation` with the passes inside it; the port splits
//! that (solidcore returns a `Toolpath`, the writer pairs it with a name and a tool), so the tests
//! wrap the toolpath in an `Op` — the pairing P4.3's builders will do. The two V-carve G-code
//! shape tests (`gcode_is_well_formed`, `two_tool_gcode_orders_clearing_first_with_a_pause`) wait
//! for P4.3: they need `vcarve_operations` (P4.3 orchestration) and the OB lettering fixture,
//! which is test-private in solidcore-toolpath.

use cad_geom::{det, ring::Ring};
use cad_values::Vec2;
use solidcore_toolpath::{DrillSpec, ProfileSpec, Region, ThreadSpec, ToolSpec, drill, profile, thread_mill};
use solidcraft_feature_routing::{Op, Post, Tool, ToolKind, job_gcode, job_gcode_post};

/// A 40 x 20 plate (upstream's `rect_region`, its loop anticlockwise as the port's is).
fn rect_region() -> Vec<Region> {
    let v = |x: f64, y: f64| Vec2::new(x, y);
    vec![Region { outer: Ring::new(vec![v(0.0, 0.0), v(40.0, 0.0), v(40.0, 20.0), v(0.0, 20.0)]), holes: vec![] }]
}

#[test]
fn thread_gcode_rises_one_pitch_per_turn() {
    // Ported from Carvepath's `thread_gcode_rises_one_pitch_per_turn`. The helix's rise per turn
    // is solidcore's to prove (the ported thread oracle does); this is the program around it.
    let p =
        ThreadSpec { tool: ToolSpec { diameter: 3.0, ..ToolSpec::default() }, pitch: 1.25, length: 5.0, radial_passes: 1, ..ThreadSpec::default() };
    let toolpath = thread_mill(&[(Vec2::new(0.0, 0.0), 4.0)], &p).unwrap();
    let op = Op { name: "Thread 1".into(), tool: Tool { kind: ToolKind::ThreadMill, diameter: 3.0, ..Tool::default() }, toolpath };
    let g = job_gcode(&[op], "thread", 5.0, None).unwrap();
    assert!(g.contains("3 mm thread mill") && g.contains("M3 S"));
}

#[test]
fn an_outside_profile_writes_its_corners_as_arcs() {
    // Ported from Carvepath's `an_outside_profile_writes_its_corners_as_arcs`.
    let p = ProfileSpec {
        tool: ToolSpec { diameter: 6.35, pass_depth: 2.0, stepover_width: 0.4 * 6.35, ..ToolSpec::default() },
        depth: 2.0,
        ramp_angle_deg: 0.0,
        ..ProfileSpec::default()
    };
    let toolpath = profile(&rect_region(), &p).unwrap();
    let op = Op { name: "Profile 1".into(), tool: Tool { kind: ToolKind::EndMill, diameter: 6.35, pass_depth: 2.0, ..Tool::default() }, toolpath };
    let with = job_gcode(std::slice::from_ref(&op), "t", 5.0, None).unwrap();
    let without = job_gcode_post(std::slice::from_ref(&op), "t", &Post { arcs: false, ..Post::plain(5.0) }, None).unwrap();
    let count = |g: &str, w: &str| g.lines().filter(|l| l.starts_with(w)).count();
    let passes = op.toolpath.passes.len();
    // Climb on an outside profile runs clockwise: four G2 corners a pass, nothing counter-clockwise.
    assert_eq!(count(&with, "G2 "), 4 * passes, "{with}");
    assert!(passes >= 1);
    assert_eq!(count(&with, "G3 "), 0);
    assert!(count(&with, "G1 ") * 4 < count(&without, "G1 "), "far fewer lines");
    // Each arc is the tool's radius about a corner of the part, and ends where the lines did.
    for l in with.lines().filter(|l| l.starts_with("G2 ")) {
        let word = |k: char| l.split_whitespace().find(|w| w.starts_with(k)).and_then(|w| w[1..].parse::<f64>().ok()).unwrap();
        assert!((det::hypot(word('I'), word('J')) - 3.175).abs() < 1e-3, "{l}");
        let (x, y) = (word('X'), word('Y'));
        assert!(without.contains(&format!("X{x:.4} Y{y:.4}")), "the arc ends on the original path: {l}");
    }
}

#[test]
fn drilling_dwell_is_written() {
    // Ported from Carvepath's `drilling_dwell_is_written` (tests/ops.rs:596): the G4 line the
    // writer puts at the bottom of every hole. P1.4 ported the maths side (the dwell rides on
    // the result, `drilling_carries_its_dwell_time`); STATUS assigned this line to P2.3.
    let p = DrillSpec { depth: 3.0, peck: 0.0, dwell_s: 0.5, ..DrillSpec::default() };
    // Carvepath's three holes (its `circles_sketch`'s arcs; the port's drill takes the circles
    // directly — parsing the sketch into them is the app's, P4.3).
    let circles = vec![(Vec2::new(10.0, 10.0), 2.5), (Vec2::new(30.0, 10.0), 1.5), (Vec2::new(20.0, 25.0), 4.0)];
    let toolpath = drill(&circles, &p).unwrap();
    // Upstream's `DrillParams::default()` tool: the 3 mm drill the writer must see to dwell.
    let op = Op {
        name: "Drilling".into(),
        tool: Tool { kind: ToolKind::Drill, diameter: 3.0, feed: 300.0, plunge_feed: 300.0, ..Tool::default() },
        toolpath,
    };
    let g = job_gcode(&[op], "holes", 5.0, None).unwrap();
    assert_eq!(g.matches("G4 P0.50").count(), 3, "one dwell per hole");
}
