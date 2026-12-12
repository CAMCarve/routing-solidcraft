//! The contracts of `routing.*`: the three parameter schemas and the three result schemas, the
//! key check against them, and what Strict refuses before a handler runs.

use serde_json::json;

use super::{JobSetupParams, JobSetupResult, ListParams, ListResult, MachineSetupParams, MachineSetupResult};
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<JobSetupParams>(),
        &[
            "datum",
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
            "dialect",
            "home_x",
            "home_y",
            "home_z",
            "machine_name",
            "model_gap",
            "model_position",
            "plunge_gap",
            "return_home",
            "safe_z",
            "spindle_delay_s",
            "spindle_start",
            "summary",
            "tool_change",
            "units",
        ],
    );
    assert_keys(input_schema_for::<ListParams>(), &[]);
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
    // What each schema takes, Strict passes on to the handlers.
    for (id, ok) in [
        ("routing.job_setup", json!({"width": 600.0, "datum": "upper_left"})),
        ("routing.machine_setup", json!({"safe_z": 10.0, "dialect": "linux_cnc"})),
        ("routing.list", json!({})),
    ] {
        assert!(s.execute(id, &ok).is_ok(), "{id} {ok} should pass");
    }
}
