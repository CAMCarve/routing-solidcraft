//! Contracts and result types for crates/engine-routing (`routing.*`): the Routing command
//! family — a design's Job Setup and Machine Setup halves, and its toolpath list.
//!
//! The parameter and state types mirror `solidcraft-feature-routing`'s setup types the way
//! `schema/cam.rs` mirrors the cam internals: the model crate carries no schema derives, so the
//! contract repeats the shapes (same field names, same `snake_case` enum values) and the command
//! converts between the two. `routing.job_setup` and `routing.machine_setup` read or write with
//! the same call: no parameters read the design, any parameter present writes the fields given
//! and leaves the rest untouched.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

/// Cut from one side, or from both with the material turned over in between.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingJobType {
    /// Cut from one side only.
    SingleSided,
    /// Cut from both sides, the material turned over in between.
    DoubleSided,
}

/// The units the job's lengths are read in. The design stores millimetres; inches are a display
/// choice of the Job Setup.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingJobUnits {
    /// Millimetres.
    Mm,
    /// Inches (the design still stores millimetres).
    In,
}

/// Which corner or point of the material X0 Y0 is measured from.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingDatum {
    /// The material's lower-left corner.
    LowerLeft,
    /// The material's lower-right corner.
    LowerRight,
    /// The material's upper-left corner.
    UpperLeft,
    /// The material's upper-right corner.
    UpperRight,
    /// The material's centre.
    Center,
}

/// Where Z0 is: the top of the material, or the machine bed (the material's underside).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingZZero {
    /// The material's top face.
    Surface,
    /// The machine bed, the material's underside.
    Bed,
}

/// How the material is turned over for side 2: about its X axis (end over end: Y mirrors) or
/// about its Y axis (side over side: X mirrors).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingFlip {
    /// End over end: Y mirrors.
    EndOverEnd,
    /// Side over side: X mirrors.
    SideOverSide,
}

/// How finely 3D toolpaths sample their model, unless a toolpath sets its own spacing.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingResolution {
    /// Standard detail.
    Standard,
    /// 1.6 times Standard's samples.
    High,
    /// 2.5 times Standard's samples.
    VeryHigh,
}

/// Where a 3D model sits in the material's thickness.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingModelPosition {
    /// The model's top is the gap below the material top.
    GapAbove,
    /// The model's bottom is the gap above the material's underside.
    GapBelow,
}

/// G-code length units: the program is written in these until the Machine Setup says otherwise.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingGcodeUnits {
    /// Millimetres.
    Mm,
    /// Inches.
    Inch,
}

/// How a tool change is written: a pause (M0) for a manual change, which GRBL needs, or a
/// T.. M6 for a machine that changes tools itself.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingToolChange {
    /// A pause (M0) for a manual change.
    Pause,
    /// A T.. M6 for a machine that changes tools itself.
    M6,
}

/// What the program does after starting the spindle, before cutting.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingSpindleStart {
    /// Pause (M0) with a message: the operator presses Continue once it is up to speed.
    Pause,
    /// Wait the spindle delay (G4).
    Wait,
    /// Go straight on.
    None,
}

/// The controller the G-code is written for.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingDialect {
    /// GRBL, grblHAL, FluidNC and Buildbotics.
    Grbl,
    /// Mach3, Mach4 and UCCNC.
    Mach,
    /// Masso G3.
    Masso,
    /// LinuxCNC.
    LinuxCnc,
    /// Marlin (MPCNC, LowRider).
    Marlin,
}

/// Where a toolpath stands with its last computation, after the design changed.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingToolpathState {
    /// Its inputs are what they were when it was last computed: the last result is still what it
    /// cuts, and nothing needs doing.
    UpToDate,
    /// Its inputs changed since: it recomputes in the background and its last result stays
    /// visible until the new one is adopted.
    Stale,
    /// Never computed: no fingerprint saved.
    NeverComputed,
    /// A source is not found, or its geometry could not be measured: `why` says which. It keeps
    /// its last good result until its source is picked again.
    NeedsAttention,
}

/// Parameters for `routing.job_setup`: the Job Setup's fields, every one optional. No parameters
/// (or all absent) read the design's Job Setup; any present writes the fields given and leaves
/// the rest untouched. `material_name` belongs to the setup beside the Job Setup: a call that
/// gives no Job Setup field but the name writes the name alone and leaves the job as it is, and
/// an empty string clears it. A field the command does not know is refused.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct JobSetupParams {
    /// Cut from one side (`single_sided`) or both (`double_sided`).
    #[serde(default)]
    pub job_type: Option<RoutingJobType>,
    /// The units the job's lengths are read in (`mm` or `in`; the design stores millimetres).
    #[serde(default)]
    pub units: Option<RoutingJobUnits>,
    /// Material width along X (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub width: Option<f64>,
    /// Material height along Y (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub height: Option<f64>,
    /// Material thickness (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub thickness: Option<f64>,
    /// The material's lower-left corner in the design, X (mm).
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub x: Option<f64>,
    /// The material's lower-left corner in the design, Y (mm).
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub y: Option<f64>,
    /// Which corner or point of the material X0 Y0 is measured from.
    #[serde(default)]
    pub datum: Option<RoutingDatum>,
    /// Whether X0 Y0 is moved from the datum point by the offset.
    #[serde(default)]
    pub use_offset: Option<bool>,
    /// X0 Y0 is this far from the datum point, X (mm).
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub offset_x: Option<f64>,
    /// X0 Y0 is this far from the datum point, Y (mm).
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub offset_y: Option<f64>,
    /// Where Z0 is: the material's top (`surface`) or the machine bed (`bed`).
    #[serde(default)]
    pub z_zero: Option<RoutingZZero>,
    /// Double-sided: Z0 is on the same face of the material for both sides.
    #[serde(default)]
    pub zero_same_side: Option<bool>,
    /// Double-sided: how the material is turned over (`end_over_end` or `side_over_side`).
    #[serde(default)]
    pub flip: Option<RoutingFlip>,
    /// How finely 3D toolpaths sample their model (`standard`, `high` or `very_high`).
    #[serde(default)]
    pub resolution: Option<RoutingResolution>,
    /// Where a 3D model sits in the material's thickness (`gap_above` or `gap_below`).
    #[serde(default)]
    pub model_position: Option<RoutingModelPosition>,
    /// The model's gap, mm (0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub model_gap: Option<f64>,
    /// The material name the tool library's cutting data is looked up by. An empty string clears
    /// it.
    #[serde(default)]
    pub material_name: Option<String>,
}

/// Parameters for `routing.machine_setup`: the Machine Setup's fields, every one optional, read
/// or written like [`JobSetupParams`]. `machine_name` belongs to the setup beside it: a call that
/// gives no Machine Setup field but the name writes the name alone and leaves the machine as it
/// is, and an empty string clears it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MachineSetupParams {
    /// Clearance (Z1): rapid moves happen this far above the material top (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub safe_z: Option<f64>,
    /// Plunge (Z2): rapid down to this far above the material, then plunge at the plunge feed
    /// (mm, 0 or more, not above the clearance).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub plunge_gap: Option<f64>,
    /// Where a 3D model sits in the material's thickness (`gap_above` or `gap_below`).
    #[serde(default)]
    pub model_position: Option<RoutingModelPosition>,
    /// The model's gap above or below, mm (0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub model_gap: Option<f64>,
    /// List the material and setup above the toolpaths in the Toolpaths list.
    #[serde(default)]
    pub summary: Option<bool>,
    /// Home X from X0 Y0 (mm).
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub home_x: Option<f64>,
    /// Home Y from X0 Y0 (mm).
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub home_y: Option<f64>,
    /// Home Z above the material top (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub home_z: Option<f64>,
    /// End the program at the home position.
    #[serde(default)]
    pub return_home: Option<bool>,
    /// The units the program is written in (`mm` or `inch`).
    #[serde(default)]
    pub units: Option<RoutingGcodeUnits>,
    /// How a tool change is written (`pause` or `m6`).
    #[serde(default)]
    pub tool_change: Option<RoutingToolChange>,
    /// Wait after starting the spindle, seconds (0 to 600).
    #[serde(default)]
    #[schemars(schema_with = "optional_seconds_schema")]
    pub spindle_delay_s: Option<f64>,
    /// After starting the spindle: pause (`pause`), wait (`wait`) or go on (`none`).
    #[serde(default)]
    pub spindle_start: Option<RoutingSpindleStart>,
    /// The controller the G-code is written for.
    #[serde(default)]
    pub dialect: Option<RoutingDialect>,
    /// The machine name the job is cut on. An empty string clears it.
    #[serde(default)]
    pub machine_name: Option<String>,
}

/// Parameters for `routing.list`: none. Any key is refused.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ListParams {}

fn optional_positive_mm_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Millimetres, more than 0.",
        "type": ["number", "null"],
        "exclusiveMinimum": 0
    })
}

fn optional_finite_mm_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Millimetres, a finite number.",
        "type": ["number", "null"]
    })
}

fn optional_nonnegative_mm_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Millimetres, 0 or more.",
        "type": ["number", "null"],
        "minimum": 0
    })
}

fn optional_seconds_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Seconds, 0 to 600.",
        "type": ["number", "null"],
        "minimum": 0,
        "maximum": 600
    })
}

/// The Job Setup as the design holds it: every field present, the crate's defaults where the
/// design had none.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JobSetupState {
    /// Cut from one side or both.
    pub job_type: RoutingJobType,
    /// The units the job's lengths are read in.
    pub units: RoutingJobUnits,
    /// Material width along X (mm).
    pub width: f64,
    /// Material height along Y (mm).
    pub height: f64,
    /// Material thickness (mm).
    pub thickness: f64,
    /// The material's lower-left corner in the design, X (mm).
    pub x: f64,
    /// The material's lower-left corner in the design, Y (mm).
    pub y: f64,
    /// Which corner or point of the material X0 Y0 is measured from.
    pub datum: RoutingDatum,
    /// Whether X0 Y0 is moved from the datum point by the offset.
    pub use_offset: bool,
    /// X0 Y0 is this far from the datum point, X (mm).
    pub offset_x: f64,
    /// X0 Y0 is this far from the datum point, Y (mm).
    pub offset_y: f64,
    /// Where Z0 is: the material's top or the machine bed.
    pub z_zero: RoutingZZero,
    /// Double-sided: Z0 is on the same face of the material for both sides.
    pub zero_same_side: bool,
    /// Double-sided: how the material is turned over.
    pub flip: RoutingFlip,
    /// How finely 3D toolpaths sample their model.
    pub resolution: RoutingResolution,
    /// Where a 3D model sits in the material's thickness, when the Job Setup holds one.
    pub model_position: Option<RoutingModelPosition>,
    /// The model's gap, mm, when the Job Setup holds one.
    pub model_gap: Option<f64>,
}

/// The result of `routing.job_setup`: the Job Setup the design now holds, or `null` when it has
/// none yet, and the material name beside it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JobSetupResult {
    /// The Job Setup, or `null` when the design has none yet.
    pub job: Option<JobSetupState>,
    /// The material name, or `null` when the design has none.
    pub material_name: Option<String>,
}

/// The Machine Setup as the design holds it: every field present, the crate's defaults where the
/// design had none.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachineSetupState {
    /// Clearance (Z1) (mm).
    pub safe_z: f64,
    /// Plunge (Z2) (mm), or `null` when the setup predates it.
    pub plunge_gap: Option<f64>,
    /// Where a 3D model sits in the material's thickness.
    pub model_position: RoutingModelPosition,
    /// The model's gap above or below (mm).
    pub model_gap: f64,
    /// List the material and setup above the toolpaths in the Toolpaths list.
    pub summary: bool,
    /// Home X from X0 Y0 (mm).
    pub home_x: f64,
    /// Home Y from X0 Y0 (mm).
    pub home_y: f64,
    /// Home Z above the material top (mm).
    pub home_z: f64,
    /// End the program at the home position.
    pub return_home: bool,
    /// The units the program is written in.
    pub units: RoutingGcodeUnits,
    /// How a tool change is written.
    pub tool_change: RoutingToolChange,
    /// Wait after starting the spindle, seconds.
    pub spindle_delay_s: f64,
    /// After starting the spindle: pause, wait or go on, or `null` when the setup predates it.
    pub spindle_start: Option<RoutingSpindleStart>,
    /// The controller the G-code is written for.
    pub dialect: RoutingDialect,
}

/// The result of `routing.machine_setup`: the Machine Setup the design now holds, or `null` when
/// it has none yet, and the machine name beside it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachineSetupResult {
    /// The Machine Setup, or `null` when the design has none yet.
    pub machine: Option<MachineSetupState>,
    /// The machine name, or `null` when the design has none.
    pub machine_name: Option<String>,
}

/// One toolpath of the design's list, in cutting order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolpathEntry {
    /// The toolpath's stable id.
    pub id: u64,
    /// The toolpath's name.
    pub name: String,
    /// The toolpath's kind and parameters, as the design holds them: an object tagged with
    /// `type` (`profile`, `pocket`, `vcarve`, ...).
    pub kind: serde_json::Value,
    /// How many sources the toolpath cuts.
    pub sources: usize,
    /// Where the toolpath stands with its last computation.
    pub state: RoutingToolpathState,
    /// For `needs_attention`: which source is not found, or could not be measured.
    pub why: Option<String>,
}

/// The result of `routing.list`: the design's toolpaths, in cutting order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResult {
    /// The toolpaths, in cutting order; empty when the design has no routing job yet.
    pub toolpaths: Vec<ToolpathEntry>,
}
