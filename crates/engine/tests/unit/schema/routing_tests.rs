//! The contracts of `routing.*`: the parameter and result schemas, the key check against them, and
//! what Strict refuses before a handler runs.

use serde_json::json;

use super::{
    JobSetupParams, JobSetupResult, LibraryImportParams, LibraryListParams, LibraryListed, LibraryNewParams, LibraryOpenParams, LibraryOpened,
    LibrarySaveParams, LibrarySaved, ListParams, ListResult, MachineSetupParams, MachineSetupResult, RoutingCanvasId, RoutingSourceRef,
    ToolAddParams, ToolCopyParams, ToolDeleteParams, ToolEditParams, ToolResult, ToolpathProfileParams,
};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<JobSetupParams>(),
        &[
            "datum",
            "fit_to_part",
            "flip",
            "height",
            "job_type",
            "material_name",
            "model_gap",
            "model_position",
            "offset_x",
            "offset_y",
            "resolution",
            "thickness",
            "units",
            "use_offset",
            "width",
            "x",
            "y",
            "z_zero",
            "zero_same_side",
        ],
    );
    assert_keys(
        input_schema_for::<MachineSetupParams>(),
        &[
            "change_spot",
            "change_spot_x",
            "change_spot_y",
            "dialect",
            "home_x",
            "home_y",
            "home_z",
            "laser",
            "machine",
            "machine_name",
            "model_gap",
            "model_position",
            "plunge_gap",
            "reset",
            "return_home",
            "safe_z",
            "spindle_delay_s",
            "spindle_start",
            "tool_change",
            "units",
            "update",
        ],
    );
    assert_keys(input_schema_for::<ListParams>(), &[]);
    let tool_fields = [
        "air_assist",
        "angle_deg",
        "blade_offset",
        "corner_radius",
        "diameter",
        "feed",
        "flute_length",
        "flutes",
        "kind",
        "material",
        "name",
        "neck_diameter",
        "notes",
        "number",
        "pass_depth",
        "passes",
        "plunge_feed",
        "power_pct",
        "rpm",
        "stepover",
        "tip_diameter",
        "tip_radius",
        "units",
    ];
    assert_keys(input_schema_for::<ToolAddParams>(), &tool_fields);
    let mut edit: Vec<&str> = tool_fields.to_vec();
    edit.push("tool");
    edit.sort_unstable();
    assert_keys(input_schema_for::<ToolEditParams>(), &edit);
    assert_keys(input_schema_for::<ToolCopyParams>(), &["name", "tool"]);
    assert_keys(input_schema_for::<ToolDeleteParams>(), &["tool"]);
    assert_keys(input_schema_for::<LibraryOpenParams>(), &["name"]);
    assert_keys(input_schema_for::<LibrarySaveParams>(), &["name", "replace"]);
    assert_keys(input_schema_for::<LibraryNewParams>(), &["name", "starter"]);
    assert_keys(input_schema_for::<LibraryImportParams>(), &["name", "path"]);
    assert_keys(input_schema_for::<LibraryListParams>(), &["library"]);
    assert_keys(input_schema_for::<crate::schema::routing::MaterialImportParams>(), &["path"]);
}

#[test]
fn valid_results_conform_to_output_schema() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    let r = s.execute("routing.job_setup", &json!({"width": 600.0, "datum": "upper_left", "material_name": "MDF"})).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<JobSetupResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");

    let r = s.execute("routing.machine_setup", &json!({"safe_z": 10.0, "dialect": "linux_cnc", "plunge_gap": 2.0})).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MachineSetupResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");

    let r = s.execute("routing.list", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<ListResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");

    let schema = output_schema_for::<ToolResult>();
    let schema = schema.as_value();
    for (id, p) in [
        (
            "routing.tool.add",
            json!({"name": "6 mm end mill", "diameter": 6.0, "pass_depth": 1.5, "feed": 1200.0, "plunge_feed": 300.0, "rpm": 18000.0}),
        ),
        ("routing.tool.add", json!({"name": "Diode", "kind": "laser", "diameter": 0.1})),
        ("routing.tool.edit", json!({"tool": "6 mm end mill", "rpm": 16000.0, "units": "in"})),
        ("routing.tool.copy", json!({"tool": "6 mm end mill"})),
        ("routing.tool.delete", json!({"tool": "Diode"})),
    ] {
        let r = s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(conforms(schema, schema, &r), "{id}: {r} doesn't match {schema}");
    }
    // The list with tools in it.
    let r = s.execute("routing.list", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r["tools"].as_array().map(Vec::len), Some(2));
    let schema = output_schema_for::<ListResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");

    // The library results, on a temporary folder.
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let made = solidcraft_engine_app::routing_libraries::new_in(&mut s, &json!({"name": "Shop"}), dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<LibraryOpened>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &made), "{made} doesn't match {schema}");
    let saved = solidcraft_engine_app::routing_libraries::save_in(&mut s, &json!({}), dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<LibrarySaved>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &saved), "{saved} doesn't match {schema}");
    let listed = solidcraft_engine_app::routing_libraries::list_in(&mut s, &json!({"library": "Shop"}), dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<LibraryListed>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &listed), "{listed} doesn't match {schema}");
    // The material results, in the same folder.
    use crate::schema::routing::{MaterialListed, MaterialResult, MaterialsImported, MaterialsRestored};
    use solidcraft_engine_app::routing_materials as materials;
    let listed = materials::list_in(&mut s, &json!({}), dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MaterialListed>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &listed), "{listed} doesn't match {schema}");
    let gone = materials::delete_in(&mut s, &json!({"material": "MDF"}), dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MaterialResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &gone), "{gone} doesn't match {schema}");
    let restored = materials::restore_in(&mut s, &json!({}), dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MaterialsRestored>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &restored), "{restored} doesn't match {schema}");
    let file = dir.path().join("other.json");
    let other = r#"{"version": 1, "materials": [{"id": "cork", "name": "Cork"}, {"id": "x", "name": "MDF"}, {"id": "brass", "name": "Brass"}]}"#;
    std::fs::write(&file, other).unwrap_or_else(|e| panic!("{e}"));
    let imported = materials::import_in(&mut s, &json!({"path": file.to_string_lossy()}), dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MaterialsImported>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &imported), "{imported} doesn't match {schema}");
}

#[test]
fn strict_refuses_unknown_keys_and_invalid_values() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Strict);
    for bad in [
        json!({"bogus": 1}),
        json!({"width": "wide"}),
        json!({"job_type": "triple_sided"}),
        json!({"datum": "middle"}),
        json!({"use_offset": "yes"}),
        json!({"material_name": 5}),
        json!({"width": 0.0}),
    ] {
        assert!(s.execute("routing.job_setup", &bad).is_err(), "expected refusal for {bad}");
    }
    for bad in
        [json!({"bogus": 1}), json!({"safe_z": "high"}), json!({"dialect": "linuxcnc"}), json!({"units": "cm"}), json!({"spindle_delay_s": 601.0})]
    {
        assert!(s.execute("routing.machine_setup", &bad).is_err(), "expected refusal for {bad}");
    }
    for bad in [json!({"bogus": 1}), json!({"toolpaths": []})] {
        assert!(s.execute("routing.list", &bad).is_err(), "expected refusal for {bad}");
    }
    for bad in [json!({"bogus": 1}), json!({"diameter": 0.0}), json!({"kind": "router"}), json!({"flutes": 0}), json!({"stepover": 1.5})] {
        assert!(s.execute("routing.tool.add", &bad).is_err(), "expected refusal for {bad}");
    }
    for (id, bad) in [
        ("routing.tool.edit", json!({"diameter": 6.0})),
        ("routing.tool.copy", json!({})),
        ("routing.tool.delete", json!({"tool": 3})),
        ("routing.material.list", json!({"name": "MDF"})),
        ("routing.material.add", json!({"name": "X", "laser": "maybe"})),
        ("routing.material.delete", json!({})),
        ("routing.library.new", json!({})),
        ("routing.library.import", json!({"name": "Shop"})),
        ("routing.library.list", json!({"name": "Shop"})),
        ("routing.library.open", json!({"name": 5})),
        ("routing.library.save", json!({"bogus": 1})),
    ] {
        assert!(s.execute(id, &bad).is_err(), "expected refusal for {id} {bad}");
    }
    // What each schema takes, Strict passes on to the handlers.
    for (id, ok) in [
        ("routing.job_setup", json!({"width": 600.0, "datum": "upper_left"})),
        ("routing.machine_setup", json!({"safe_z": 10.0, "dialect": "linux_cnc"})),
        ("routing.list", json!({})),
        ("routing.tool.add", json!({"name": "Bit", "diameter": 3.175, "flutes": 2})),
    ] {
        assert!(s.execute(id, &ok).is_ok(), "{id} {ok} should pass");
    }
}

/// The canvas source's id takes both spellings the model holds: the number an older design
/// saved and the 26 characters a random id writes as (#1017's stage 4 makes canvas ids random).
/// The contract's schema says the same — the id's definition allows a number or characters, and
/// nothing else — and the contract type saves each spelling as it read it.
#[test]
fn a_canvas_source_takes_a_number_or_characters() {
    let schema = input_schema_for::<ToolpathProfileParams>();
    let root = schema.as_value();
    let id = root["$defs"].get("RoutingCanvasId").unwrap_or_else(|| panic!("the canvas id has a definition of its own: {root}"));
    let branches = id["anyOf"].as_array().unwrap_or_else(|| panic!("the canvas id is a union: {id}"));
    assert_eq!(branches.len(), 2, "two spellings, no more: {branches:?}");
    assert_eq!(branches[0]["type"], json!("integer"), "the number an older design saved");
    assert_eq!(branches[1]["type"], json!("string"), "the characters a random id writes as");
    for (value, fits) in
        [(json!(7), true), (json!("4f7a2c9e01b3d5687901234567"), true), (json!(true), false), (json!(-1), false), (json!(1.5), false)]
    {
        assert_eq!(conforms(root, id, &value), fits, "{value}");
    }
    let numbered = RoutingSourceRef::Canvas { canvas: RoutingCanvasId::Numbered(7) };
    assert_eq!(serde_json::to_value(&numbered).unwrap(), json!({"type": "canvas", "canvas": 7}));
    let chars = RoutingSourceRef::Canvas { canvas: RoutingCanvasId::Text("4f7a2c9e01b3d5687901234567".into()) };
    assert_eq!(serde_json::to_value(&chars).unwrap(), json!({"type": "canvas", "canvas": "4f7a2c9e01b3d5687901234567"}));
}
