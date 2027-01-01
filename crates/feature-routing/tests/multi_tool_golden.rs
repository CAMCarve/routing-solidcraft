//! Toolpaths saved with several tools in one — a pocket's `more_tools`, a V-carve's clearing tool
//! and its `more_clear_tools` — compute and write the G-code they wrote before the separate
//! roughing and finishing toolpaths came (CAMCarve/routing#205): byte for byte the files in
//! `tests/data/gcode/`, written from these same saved toolpaths by the code before that change
//! (`routing` at 10fa3ce6ff). Nothing is split or changed on open. As for the other goldens there
//! is no bless mechanism: after a deliberate change of output, update the files by hand.

use cad_geom::ring::Ring;
use cad_values::Vec2;
use solidcore_toolpath::Region;
use solidcraft_feature_routing::compute::{Geometry, compute};
use solidcraft_feature_routing::{Op, ToolpathDef, job_gcode};

/// A 90 × 60 mm panel with a 6 mm slot off one side and a square island: the big tool fits neither
/// the slot nor the gaps beside the island.
fn panel() -> Vec<Region> {
    let v = |x: f64, y: f64| Vec2::new(x, y);
    let ring = |pts: &[[f64; 2]]| Ring::new(pts.iter().map(|&[x, y]| v(x, y)).collect());
    vec![Region {
        outer: ring(&[[0.0, 0.0], [90.0, 0.0], [90.0, 27.0], [110.0, 27.0], [110.0, 33.0], [90.0, 33.0], [90.0, 60.0], [0.0, 60.0]]),
        holes: vec![ring(&[[30.0, 20.0], [30.0, 40.0], [50.0, 40.0], [50.0, 20.0]])],
    }]
}

/// A toolpath as a design saved it before #205.
fn saved(json: &str) -> ToolpathDef {
    serde_json::from_str(json).unwrap()
}

fn program(def: &ToolpathDef, regions: &[Region], outlines: bool) -> String {
    let geometry = if outlines { Geometry::Outlines { regions, lines: &[], starts: &[], tabs: &[] } } else { Geometry::Regions(regions) };
    let ops: Vec<Op> = compute(&def.kind, &def.name, &geometry).unwrap();
    job_gcode(&ops, &def.name, 5.0, None).unwrap()
}

const POCKET: &str = r#"{"id": 3, "name": "Door Panel Pocket", "type": "pocket",
    "tool": {"kind": "end_mill", "diameter": 12.7, "pass_depth": 3.0, "number": 1, "feed": 2000, "plunge": 600, "rpm": 16000},
    "more_tools": [{"kind": "end_mill", "diameter": 3.175, "pass_depth": 2.0, "number": 2, "feed": 1200, "plunge": 400, "rpm": 18000}],
    "depth": 6.0, "allowance": 0.0, "final_pass": 0.3, "ramp_angle_deg": 5.0}"#;

const VCARVE: &str = r#"{"id": 4, "name": "Sign", "type": "vcarve",
    "params": {"bit_angle_deg": 90.0, "max_depth": 3.0,
        "more_clear_tools": [{"kind": "end_mill", "diameter": 3.175, "pass_depth": 1.5, "number": 3, "feed": 1200, "plunge": 400, "rpm": 18000}]},
    "v_tool": {"kind": "v_bit", "diameter": 12.7, "angle_deg": 90.0, "number": 4, "feed": 1500, "plunge": 500, "rpm": 18000},
    "clear_tool": {"kind": "end_mill", "diameter": 6.35, "pass_depth": 1.5, "number": 5, "feed": 1800, "plunge": 500, "rpm": 16000}}"#;

fn check(file: &str, got: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/gcode").join(file);
    let want = std::fs::read_to_string(&path).unwrap();
    if let Some((n, (a, b))) = want.lines().zip(got.lines()).enumerate().find(|(_, (a, b))| a != b) {
        panic!("{file}: line {} differs:\n want {a}\n  got {b}", n + 1);
    }
    assert_eq!(want, got, "{file}: the same lines, but not the same bytes");
}

#[test]
fn a_pocket_saved_with_more_tools_cuts_and_writes_as_before() {
    check("multi-tool-pocket.nc", &program(&saved(POCKET), &panel(), false));
}

#[test]
fn a_vcarve_saved_with_clearing_tools_cuts_and_writes_as_before() {
    check("multi-tool-vcarve.nc", &program(&saved(VCARVE), &panel(), true));
}
