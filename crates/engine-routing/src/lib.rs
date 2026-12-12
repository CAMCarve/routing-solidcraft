//! The Routing command family: a design's CNC routing job — the Job Setup and Machine Setup
//! halves, and the toolpath list.
//!
//! The family keeps the choices; the job model is `solidcraft-feature-routing`'s, the document
//! that stores it is `doc`'s, and the toolpath maths will be `solidcore-toolpath`'s (layer rule:
//! `solidcore/docs/layers.md`). `routing.job_setup` and `routing.machine_setup` read or write
//! with the same call: no parameters read the design, any parameter present writes the fields
//! given and leaves the rest untouched. Every value is parsed and the model's own checks run
//! before anything is saved, so a refusal leaves the design byte-identical; a write is one undo
//! step, taken by the session like every other design edit. `routing.list` reports the design's
//! toolpaths in cutting order, each with the state its sources and setups leave it in (P3.2's
//! references, P3.3's fingerprint).

use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

use solidcraft_doc::routing::RoutingJob;
use solidcraft_doc::routing_fingerprint::{ToolpathState, toolpath_state};
use solidcraft_engine::cmd::CommandSpec;
use solidcraft_engine::params::{bad, bool_, num, str_};
use solidcraft_engine::schema::routing::{
    JobSetupParams, JobSetupResult, JobSetupState, ListParams, ListResult, MachineSetupParams, MachineSetupResult, MachineSetupState, RoutingDatum,
    RoutingDialect, RoutingFlip, RoutingGcodeUnits, RoutingJobType, RoutingJobUnits, RoutingModelPosition, RoutingResolution, RoutingSpindleStart,
    RoutingToolChange, RoutingToolpathState, RoutingZZero, ToolpathEntry,
};
use solidcraft_engine::schema::{TypedContract, output_schema_for};
use solidcraft_engine::{EngineError, Result, Session};
use solidcraft_feature_routing::{
    Datum, Dialect, Flip, JobSetup, JobType, JobUnits, MachineSetup, ModelPosition, Resolution, SpindleStart, ToolChange, Units, ZZero,
};

const JOB_SETUP: &str = "routing.job_setup";
const MACHINE_SETUP: &str = "routing.machine_setup";
const LIST: &str = "routing.list";

const JOB_SETUP_CONTRACT: TypedContract<JobSetupParams> = TypedContract::new();
const MACHINE_SETUP_CONTRACT: TypedContract<MachineSetupParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<ListParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(JOB_SETUP, "Job Setup", solidcraft_engine::checked!("routing.job_setup", run_job_setup))
        .contract(&JOB_SETUP_CONTRACT)
        .output(output_schema_for::<JobSetupResult>)
        .params(
            "no parameters (or all absent) reads the design's Job Setup; any field present writes the fields given and leaves the rest, \
             the model's own checks before anything is saved, a refusal leaving the design unchanged \
             -> job (the Job Setup's fields, or null when the design has none), material_name?; \
             fields: job_type? (single_sided|double_sided), units? (mm|in), width?/height?/thickness? (mm > 0), x?/y? (mm), \
             datum? (lower_left|lower_right|upper_left|upper_right|center), use_offset?, offset_x?/offset_y? (mm), \
             z_zero? (surface|bed), zero_same_side?, flip? (end_over_end|side_over_side), resolution? (standard|high|very_high), \
             model_position? (gap_above|gap_below), model_gap? (mm >= 0), material_name? (empty clears)",
        ),
    CommandSpec::new(MACHINE_SETUP, "Machine Setup", solidcraft_engine::checked!("routing.machine_setup", run_machine_setup))
        .contract(&MACHINE_SETUP_CONTRACT)
        .output(output_schema_for::<MachineSetupResult>)
        .params(
            "no parameters (or all absent) reads the design's Machine Setup; any field present writes the fields given and leaves the rest, \
             the model's own checks before anything is saved, a refusal leaving the design unchanged \
             -> machine (the Machine Setup's fields, or null when the design has none), machine_name?; \
             fields: safe_z? (mm > 0), plunge_gap? (mm >= 0, not above the clearance), model_position? (gap_above|gap_below), \
             model_gap? (mm >= 0), summary?, home_x?/home_y? (mm), home_z? (mm > 0), return_home?, units? (mm|inch), \
             tool_change? (pause|m6), spindle_delay_s? (0..600), spindle_start? (pause|wait|none), \
             dialect? (grbl|mach|masso|linux_cnc|marlin), machine_name? (empty clears)",
        ),
    CommandSpec::new(LIST, "Toolpaths", solidcraft_engine::checked!("routing.list", run_list))
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<ListResult>)
        .params(
            "no parameters -> toolpaths: [{id, name, kind (an object tagged with type), sources (count), state \
                 (up_to_date|stale|never_computed|needs_attention), why?}] in cutting order; empty when the design has no routing job yet",
        )
        .read_only(),
];

/// Whether the call gives any Job Setup field: absent and null both read as "not given", so a
/// call that gives none reads the design.
fn writes_job_setup(p: &Value) -> bool {
    const KEYS: &[&str] = &[
        "job_type",
        "units",
        "width",
        "height",
        "thickness",
        "x",
        "y",
        "datum",
        "use_offset",
        "offset_x",
        "offset_y",
        "z_zero",
        "zero_same_side",
        "flip",
        "resolution",
        "model_position",
        "model_gap",
        "material_name",
    ];
    KEYS.iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null()))
}

/// Whether the call gives any Machine Setup field, read like [`writes_job_setup`].
fn writes_machine_setup(p: &Value) -> bool {
    const KEYS: &[&str] = &[
        "safe_z",
        "plunge_gap",
        "model_position",
        "model_gap",
        "summary",
        "home_x",
        "home_y",
        "home_z",
        "return_home",
        "units",
        "tool_change",
        "spindle_delay_s",
        "spindle_start",
        "dialect",
        "machine_name",
    ];
    KEYS.iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null()))
}

/// A numeric parameter: absent or null reads as "not given"; a present value that is not a finite
/// number is refused.
fn opt_num(p: &Value, key: &str, cmd: &str) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => num(p, key).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a number"))),
    }
}

/// A boolean parameter, read like [`opt_num`].
fn opt_bool(p: &Value, key: &str, cmd: &str) -> Result<Option<bool>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => bool_(p, key).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be true or false"))),
    }
}

/// A string parameter, read like [`opt_num`].
fn opt_str(p: &Value, key: &str, cmd: &str) -> Result<Option<String>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => str_(p, key).map(str::to_string).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be a string"))),
    }
}

/// An enum parameter, read like [`opt_num`]: the contract's variants are the model's own, so a
/// value the model does not take is refused with serde's list of what it does.
fn opt_enum<T: serde::de::DeserializeOwned>(p: &Value, key: &str, cmd: &str) -> Result<Option<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| bad(cmd, format!("`{key}`: {e}"))),
    }
}

fn run_job_setup(s: &mut Session, p: &Value) -> Result<Value> {
    if !writes_job_setup(p) {
        return job_setup_result(s, JOB_SETUP);
    }
    let mut job = s.doc.routing.as_ref().and_then(|r| r.setup.job).unwrap_or_default();
    if let Some(v) = opt_num(p, "width", JOB_SETUP)? {
        job.width = v;
    }
    if let Some(v) = opt_num(p, "height", JOB_SETUP)? {
        job.height = v;
    }
    if let Some(v) = opt_num(p, "thickness", JOB_SETUP)? {
        job.thickness = v;
    }
    if let Some(v) = opt_num(p, "x", JOB_SETUP)? {
        job.x = v;
    }
    if let Some(v) = opt_num(p, "y", JOB_SETUP)? {
        job.y = v;
    }
    if let Some(v) = opt_num(p, "offset_x", JOB_SETUP)? {
        job.offset_x = v;
    }
    if let Some(v) = opt_num(p, "offset_y", JOB_SETUP)? {
        job.offset_y = v;
    }
    if let Some(v) = opt_num(p, "model_gap", JOB_SETUP)? {
        job.model_gap = Some(v);
    }
    if let Some(v) = opt_bool(p, "use_offset", JOB_SETUP)? {
        job.use_offset = v;
    }
    if let Some(v) = opt_bool(p, "zero_same_side", JOB_SETUP)? {
        job.zero_same_side = v;
    }
    if let Some(v) = opt_enum(p, "job_type", JOB_SETUP)? {
        job.job_type = job_type(v);
    }
    if let Some(v) = opt_enum(p, "units", JOB_SETUP)? {
        job.units = job_units(v);
    }
    if let Some(v) = opt_enum(p, "datum", JOB_SETUP)? {
        job.datum = datum(v);
    }
    if let Some(v) = opt_enum(p, "z_zero", JOB_SETUP)? {
        job.z_zero = z_zero(v);
    }
    if let Some(v) = opt_enum(p, "flip", JOB_SETUP)? {
        job.flip = flip(v);
    }
    if let Some(v) = opt_enum(p, "resolution", JOB_SETUP)? {
        job.resolution = resolution(v);
    }
    if let Some(v) = opt_enum(p, "model_position", JOB_SETUP)? {
        job.model_position = Some(model_position(v));
    }
    // The model's own checks, the way the design's load runs them: a refusal names the value and
    // leaves the design untouched.
    job.check().map_err(|e| bad(JOB_SETUP, e.0))?;
    // material_name: absent or null keeps what the design holds; a given string sets it, trimmed;
    // an empty or whitespace-only string clears it.
    let material = match opt_str(p, "material_name", JOB_SETUP)? {
        None => s.doc.routing.as_ref().and_then(|r| r.setup.material_name.clone()),
        Some(name) => {
            let trimmed = name.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    };
    let doc = Arc::make_mut(&mut s.doc);
    let setup = &mut doc.routing.get_or_insert_with(RoutingJob::default).setup;
    setup.job = Some(job);
    setup.material_name = material;
    job_setup_result(s, JOB_SETUP)
}

fn run_machine_setup(s: &mut Session, p: &Value) -> Result<Value> {
    if !writes_machine_setup(p) {
        return machine_setup_result(s, MACHINE_SETUP);
    }
    // A design with no Machine Setup yet gets the one the design's own reading gives: the
    // defaults, with G-code in the Job Setup's units.
    let mut machine = s.doc.routing.as_ref().map(|r| r.setup.machine_or_default()).unwrap_or_default();
    if let Some(v) = opt_num(p, "safe_z", MACHINE_SETUP)? {
        machine.safe_z = v;
    }
    if let Some(v) = opt_num(p, "plunge_gap", MACHINE_SETUP)? {
        machine.plunge_gap = Some(v);
    }
    if let Some(v) = opt_num(p, "model_gap", MACHINE_SETUP)? {
        machine.model_gap = v;
    }
    if let Some(v) = opt_num(p, "home_x", MACHINE_SETUP)? {
        machine.home_x = v;
    }
    if let Some(v) = opt_num(p, "home_y", MACHINE_SETUP)? {
        machine.home_y = v;
    }
    if let Some(v) = opt_num(p, "home_z", MACHINE_SETUP)? {
        machine.home_z = v;
    }
    if let Some(v) = opt_num(p, "spindle_delay_s", MACHINE_SETUP)? {
        machine.spindle_delay_s = v;
    }
    if let Some(v) = opt_bool(p, "summary", MACHINE_SETUP)? {
        machine.summary = v;
    }
    if let Some(v) = opt_bool(p, "return_home", MACHINE_SETUP)? {
        machine.return_home = v;
    }
    if let Some(v) = opt_enum(p, "model_position", MACHINE_SETUP)? {
        machine.model_position = model_position(v);
    }
    if let Some(v) = opt_enum(p, "units", MACHINE_SETUP)? {
        machine.units = gcode_units(v);
    }
    if let Some(v) = opt_enum(p, "tool_change", MACHINE_SETUP)? {
        machine.tool_change = tool_change(v);
    }
    if let Some(v) = opt_enum(p, "spindle_start", MACHINE_SETUP)? {
        machine.spindle_start = Some(spindle_start(v));
    }
    if let Some(v) = opt_enum(p, "dialect", MACHINE_SETUP)? {
        machine.dialect = dialect(v);
    }
    machine.check().map_err(|e| bad(MACHINE_SETUP, e.0))?;
    // machine_name: the same rules as the Job Setup's material_name.
    let machine_name = match opt_str(p, "machine_name", MACHINE_SETUP)? {
        None => s.doc.routing.as_ref().and_then(|r| r.setup.machine_name.clone()),
        Some(name) => {
            let trimmed = name.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    };
    let doc = Arc::make_mut(&mut s.doc);
    let setup = &mut doc.routing.get_or_insert_with(RoutingJob::default).setup;
    setup.machine = Some(machine);
    setup.machine_name = machine_name;
    machine_setup_result(s, MACHINE_SETUP)
}

fn run_list(s: &mut Session, _p: &Value) -> Result<Value> {
    let Some(routing) = s.doc.routing.as_ref() else {
        return value_of(&ListResult { toolpaths: Vec::new() }, LIST);
    };
    let model = s.model.state();
    let mut toolpaths = Vec::with_capacity(routing.job.toolpaths.len());
    for tp in &routing.job.toolpaths {
        // P3.3's state: the design's sources and setups as they are now, against the fingerprint
        // the toolpath was last computed from.
        let (state, why) = match toolpath_state(&s.doc, &model, &routing.setup, tp) {
            ToolpathState::UpToDate => (RoutingToolpathState::UpToDate, None),
            ToolpathState::Stale => (RoutingToolpathState::Stale, None),
            ToolpathState::NeverComputed => (RoutingToolpathState::NeverComputed, None),
            ToolpathState::NeedsAttention(w) => (RoutingToolpathState::NeedsAttention, Some(w)),
        };
        toolpaths.push(ToolpathEntry {
            id: tp.id.0,
            name: tp.name.clone(),
            kind: serde_json::to_value(&tp.kind)
                .map_err(|e| EngineError::Internal(LIST.to_string(), format!("the toolpath's kind could not be serialized: {e}")))?,
            sources: tp.sources.len(),
            state,
            why,
        });
    }
    value_of(&ListResult { toolpaths }, LIST)
}

/// The Job Setup as the design holds it, or nulls when it has none yet.
fn job_setup_result(s: &Session, cmd: &str) -> Result<Value> {
    let setup = s.doc.routing.as_ref().map(|r| &r.setup);
    value_of(
        &JobSetupResult { job: setup.and_then(|s| s.job.as_ref()).map(job_setup_state), material_name: setup.and_then(|s| s.material_name.clone()) },
        cmd,
    )
}

/// The Machine Setup as the design holds it, or nulls when it has none yet.
fn machine_setup_result(s: &Session, cmd: &str) -> Result<Value> {
    let setup = s.doc.routing.as_ref().map(|r| &r.setup);
    value_of(
        &MachineSetupResult {
            machine: setup.and_then(|s| s.machine.as_ref()).map(machine_setup_state),
            machine_name: setup.and_then(|s| s.machine_name.clone()),
        },
        cmd,
    )
}

fn value_of<T: Serialize>(v: &T, cmd: &str) -> Result<Value> {
    serde_json::to_value(v).map_err(|e| EngineError::Internal(cmd.to_string(), format!("the result could not be serialized: {e}")))
}

fn job_setup_state(job: &JobSetup) -> JobSetupState {
    JobSetupState {
        job_type: job_type_out(job.job_type),
        units: job_units_out(job.units),
        width: job.width,
        height: job.height,
        thickness: job.thickness,
        x: job.x,
        y: job.y,
        datum: datum_out(job.datum),
        use_offset: job.use_offset,
        offset_x: job.offset_x,
        offset_y: job.offset_y,
        z_zero: z_zero_out(job.z_zero),
        zero_same_side: job.zero_same_side,
        flip: flip_out(job.flip),
        resolution: resolution_out(job.resolution),
        model_position: job.model_position.map(model_position_out),
        model_gap: job.model_gap,
    }
}

fn machine_setup_state(machine: &MachineSetup) -> MachineSetupState {
    MachineSetupState {
        safe_z: machine.safe_z,
        plunge_gap: machine.plunge_gap,
        model_position: model_position_out(machine.model_position),
        model_gap: machine.model_gap,
        summary: machine.summary,
        home_x: machine.home_x,
        home_y: machine.home_y,
        home_z: machine.home_z,
        return_home: machine.return_home,
        units: gcode_units_out(machine.units),
        tool_change: tool_change_out(machine.tool_change),
        spindle_delay_s: machine.spindle_delay_s,
        spindle_start: machine.spindle_start.map(spindle_start_out),
        dialect: dialect_out(machine.dialect),
    }
}

/// The contract's enums and the model's carry the same variants, in the same `snake_case` spellings;
/// each pair of conversions is one list, so a variant added on one side fails to compile until the
/// other carries it too.
macro_rules! enum_pair {
    ($in:ident, $out:ident, $contract:ty, $model:ty { $($v:ident),+ $(,)? }) => {
        fn $in(v: $contract) -> $model {
            match v {
                $(<$contract>::$v => <$model>::$v),+
            }
        }
        fn $out(v: $model) -> $contract {
            match v {
                $(<$model>::$v => <$contract>::$v),+
            }
        }
    };
}

enum_pair!(job_type, job_type_out, RoutingJobType, JobType { SingleSided, DoubleSided });
enum_pair!(job_units, job_units_out, RoutingJobUnits, JobUnits { Mm, In });
enum_pair!(datum, datum_out, RoutingDatum, Datum { LowerLeft, LowerRight, UpperLeft, UpperRight, Center });
enum_pair!(z_zero, z_zero_out, RoutingZZero, ZZero { Surface, Bed });
enum_pair!(flip, flip_out, RoutingFlip, Flip { EndOverEnd, SideOverSide });
enum_pair!(resolution, resolution_out, RoutingResolution, Resolution { Standard, High, VeryHigh });
enum_pair!(model_position, model_position_out, RoutingModelPosition, ModelPosition { GapAbove, GapBelow });
enum_pair!(gcode_units, gcode_units_out, RoutingGcodeUnits, Units { Mm, Inch });
enum_pair!(tool_change, tool_change_out, RoutingToolChange, ToolChange { Pause, M6 });
enum_pair!(spindle_start, spindle_start_out, RoutingSpindleStart, SpindleStart { Pause, Wait, None });
enum_pair!(dialect, dialect_out, RoutingDialect, Dialect { Grbl, Mach, Masso, LinuxCnc, Marlin });
