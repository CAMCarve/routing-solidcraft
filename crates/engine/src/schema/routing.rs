//! Contracts and result types for crates/engine-routing (`routing.*`): the Routing command
//! family — a design's Job Setup and CNC Setup halves, its toolpath list, its tools and the
//! tool libraries they come from.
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

/// G-code length units: the program is written in these until the CNC Setup says otherwise.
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

/// Which way a drill head's other spindles stand from its first, as the machine sees them.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingHeadDirection {
    /// Towards higher X.
    XPlus,
    /// Towards lower X.
    XMinus,
    /// Towards higher Y.
    YPlus,
    /// Towards lower Y.
    YMinus,
}

/// A machine's drill head as `routing.machine.add` and `.edit` take it: each field optional.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RoutingDrillHeadParams {
    /// How many spindles it has, 2 to 32 (5 for a new head).
    #[serde(default)]
    #[schemars(schema_with = "optional_spindles_schema")]
    pub spindles: Option<u32>,
    /// From one spindle to the next, mm (32 for a new head).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub spacing: Option<f64>,
    /// Which way the others stand from the first (`x_plus` for a new head).
    #[serde(default)]
    pub direction: Option<RoutingHeadDirection>,
    /// The first spindle's X from the router's own spindle, mm. 0 when the controller keeps the
    /// head's place itself.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub offset_x: Option<f64>,
    /// The first spindle's Y from the router's own spindle, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub offset_y: Option<f64>,
}

/// A machine's drill head: several drills that go down together.
#[derive(Clone, PartialEq, Debug, Deserialize, Serialize, JsonSchema)]
pub struct RoutingDrillHeadState {
    /// How many spindles it has.
    pub spindles: u32,
    /// From one spindle to the next, mm.
    pub spacing: f64,
    /// Which way the others stand from the first.
    pub direction: RoutingHeadDirection,
    /// The first spindle's X from the router's own, mm.
    pub offset_x: f64,
    /// The first spindle's Y from the router's own, mm.
    pub offset_y: f64,
}

fn optional_spindles_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "A count, 2 to 32.",
        "type": ["integer", "null"],
        "minimum": 2,
        "maximum": 32
    })
}

/// The letter a program turns a rotary axis by.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingRotaryWord {
    /// `A`, an axis along X on most machines.
    A,
    /// `B`.
    B,
}

/// A machine's rotary axis as `routing.machine.add` and `.edit` take it: each field optional.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RoutingRotaryParams {
    /// The letter the program turns it by (`a` for a new axis). It lies along X.
    #[serde(default)]
    pub word: Option<RoutingRotaryWord>,
    /// The fastest it turns, degrees a minute; 0: not known, so the tool's feed is always kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_turning_speed_schema")]
    pub max_speed: Option<f64>,
}

/// A machine's rotary axis, along X.
#[derive(Clone, PartialEq, Debug, Deserialize, Serialize, JsonSchema)]
pub struct RoutingRotaryState {
    /// The letter the program turns it by.
    pub word: RoutingRotaryWord,
    /// The fastest it turns, degrees a minute, or `null` when not known.
    pub max_speed: Option<f64>,
}

fn optional_turning_speed_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Degrees a minute, 0 or more (0: not known).",
        "type": ["number", "null"],
        "minimum": 0
    })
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
    /// Whether no size is set, so the material is the box that just holds the part (a new job's
    /// default); giving a size or a position turns it off.
    #[serde(default)]
    pub fit_to_part: Option<bool>,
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

/// Parameters for `routing.machine_setup`: the CNC Setup's fields, every one optional, read
/// or written like [`JobSetupParams`]. `machine_name` belongs to the setup beside it: a call that
/// gives no CNC Setup field but the name writes the name alone and leaves the machine as it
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
    /// Before a tool change, go to a spot on the material that nothing cuts, so the new tool is
    /// zeroed on uncut stock (the export refuses a spot a cut passes over).
    #[serde(default)]
    pub change_spot: Option<bool>,
    /// The tool change spot, in from the material's front-left corner, X (mm, 0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub change_spot_x: Option<f64>,
    /// The tool change spot, in from the material's front-left corner, Y (mm, 0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub change_spot_y: Option<f64>,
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
    /// The machine name the job is cut on. An empty string clears it, and with it the design's
    /// copy of the machine (`machine_entry`): the job's settings stay, as its own.
    #[serde(default)]
    pub machine_name: Option<String>,
    /// A machine of the user's list to pick, by its name or id (any case): the call copies every
    /// setting the machine holds into the job's CNC Setup and laser settings and sets
    /// `machine_name` to the machine's; fields given in the same call override the copied ones.
    /// The design keeps its own copy of the machine, so it opens the same where the library lacks
    /// it, and nothing is ever written back to the machine.
    #[serde(default)]
    pub machine: Option<String>,
    /// Settings put back to the machine's values: every one the machine holds (`"all"`), or a
    /// list of them. Needs the job on a machine in the user's list (a `machine` pick, or the
    /// machine the design already links to).
    #[serde(default)]
    pub reset: Option<MachineReset>,
    /// Bring over the machine's current values for the settings the job does not override, and
    /// leave the overrides alone: for a machine edited after the job picked it.
    #[serde(default)]
    pub update: Option<bool>,
    /// The laser's output settings, each written only when given, over what the design holds (or
    /// the defaults); `null` puts back the defaults. Only the laser's file reads them.
    #[serde(default)]
    pub laser: Option<RoutingLaserSetupParams>,
}

/// `routing.machine_setup`'s `reset`: every setting the machine holds (`"all"`), or the settings
/// named. Read by hand: an untagged enum would not take the named list — and `"all"` is a word the
/// settings are not, which the untagged form reads as the null that never comes.
#[derive(Debug)]
pub enum MachineReset {
    /// Every setting the machine holds.
    All,
    /// The settings named, each once.
    Settings(Vec<MachineSetting>),
}

impl<'de> Deserialize<'de> for MachineReset {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::String(s) if s.trim().eq_ignore_ascii_case("all") => Ok(MachineReset::All),
            serde_json::Value::Array(items) => {
                let mut settings = Vec::with_capacity(items.len());
                for item in items {
                    let name = item.as_str().ok_or_else(|| serde::de::Error::custom("a setting is named by its string"))?;
                    settings.push(
                        serde_json::from_value::<MachineSetting>(serde_json::Value::String(name.to_owned()))
                            .map_err(|_| serde::de::Error::custom(format!("`{name}` is not a setting to reset")))?,
                    );
                }
                Ok(MachineReset::Settings(settings))
            }
            _ => Err(serde::de::Error::custom("`reset` is \"all\" or a list of the settings to put back")),
        }
    }
}

impl JsonSchema for MachineReset {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "MachineReset".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Every setting the machine holds (\"all\"), or the settings to put back to its values, each once.",
            "anyOf": [{"type": "string", "const": "all"}, {"type": "array", "items": generator.subschema_for::<MachineSetting>()}]
        })
    }
}

/// A setting `routing.machine_setup`'s `reset` names: one the machine holds. The laser's are named
/// with a `laser_` prefix; the rest by the CNC Setup's field names. The job's own settings —
/// the model's position and gap — are not the machine's to give back.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum MachineSetting {
    /// Clearance (Z1).
    SafeZ,
    /// Plunge (Z2).
    PlungeGap,
    /// Home X.
    HomeX,
    /// Home Y.
    HomeY,
    /// Home Z.
    HomeZ,
    /// End the program at the home position.
    ReturnHome,
    /// The units the program is written in (a machine that follows the job's units has none to
    /// give back; resetting it leaves the job's).
    Units,
    /// How a tool change is written.
    ToolChange,
    /// Wait after starting the spindle.
    SpindleDelayS,
    /// After starting the spindle: pause, wait or go on.
    SpindleStart,
    /// The controller the G-code is written for.
    Dialect,
    /// The tool change spot: whether it is on, and where (`change_spot`, `change_spot_x` and
    /// `change_spot_y` together).
    ChangeSpot,
    /// The laser's S value for full power.
    LaserSMax,
    /// The laser's M4 rather than M3.
    LaserDynamicPower,
    /// The laser's M17 first.
    LaserEnableSteppers,
    /// The laser's M8/M9 air-assist codes.
    LaserAirAssistCodes,
    /// The laser's end at X0 Y0.
    LaserReturnHome,
}

/// The job's machine as it stands against the user's list: which machine the job is on, whether
/// the list still has it, whether its definition has changed since the job picked it, and which
/// of the job's settings differ from the machine's.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachineLinkState {
    /// The machine name the job holds, as `routing.machine_setup` gives it.
    pub name: String,
    /// The machine's id in the user's list when the design is linked to one — a `machine` pick,
    /// or a name that matches — or `null` when it links to none (a free-text name, or a machine
    /// the list no longer has and the design never picked).
    pub id: Option<String>,
    /// Whether the user's list still has the machine.
    pub in_list: bool,
    /// Whether the machine in the list differs from the design's copy of it. False while the
    /// design links to none.
    pub changed: bool,
    /// The settings the job's CNC Setup and laser settings differ from the machine's, by the
    /// names `reset` takes (`safe_z`, ..., `laser_s_max`, ...): its overrides. Empty while the
    /// design links to none, and when every setting is the machine's.
    pub overrides: Vec<String>,
}

/// The laser's output settings as `routing.machine_setup` takes them: each one optional.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RoutingLaserSetupParams {
    /// The S value for full power (GRBL's `$30`), 1 to 100000.
    #[serde(default)]
    #[schemars(schema_with = "optional_s_max_schema")]
    pub s_max: Option<f64>,
    /// M4, power following speed so corners don't burn, rather than M3's constant power.
    #[serde(default)]
    pub dynamic_power: Option<bool>,
    /// Start with M17 (motors on), which some lasers need to run a file offline.
    #[serde(default)]
    pub enable_steppers: Option<bool>,
    /// Write M8/M9 round toolpaths whose tool has air assist on.
    #[serde(default)]
    pub air_assist_codes: Option<bool>,
    /// Go back to X0 Y0 at the end.
    #[serde(default)]
    pub return_home: Option<bool>,
}

fn optional_s_max_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The S value for full power, 1 to 100000.",
        "type": ["number", "null"],
        "minimum": 1,
        "maximum": 100000
    })
}

/// The laser's output settings a design holds.
#[derive(Clone, PartialEq, Debug, Deserialize, Serialize, JsonSchema)]
pub struct RoutingLaserSetupState {
    /// The S value for full power.
    pub s_max: f64,
    /// M4 (power follows speed) rather than M3.
    pub dynamic_power: bool,
    /// Start with M17.
    pub enable_steppers: bool,
    /// Write M8/M9 for air assist.
    pub air_assist_codes: bool,
    /// Go back to X0 Y0 at the end.
    pub return_home: bool,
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

fn optional_side_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The material's face: 1 or 2.",
        "type": ["integer", "null"],
        "enum": [1, 2, null]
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
    /// Whether no size is set; `width` and `height` are then the part's.
    pub fit_to_part: bool,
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
    /// The design's copy of the material database's entry for that name, or `null` when the
    /// database had none when the job was given it.
    pub material: Option<MaterialState>,
}

/// The CNC Setup as the design holds it: every field present, the crate's defaults where the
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
    /// Home X from X0 Y0 (mm).
    pub home_x: f64,
    /// Home Y from X0 Y0 (mm).
    pub home_y: f64,
    /// Home Z above the material top (mm).
    pub home_z: f64,
    /// End the program at the home position.
    pub return_home: bool,
    /// Before a tool change, go to the spot on the material that nothing cuts.
    pub change_spot: bool,
    /// The tool change spot, in from the material's front-left corner, X (mm).
    pub change_spot_x: f64,
    /// The tool change spot, in from the material's front-left corner, Y (mm).
    pub change_spot_y: f64,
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

/// The result of `routing.machine_setup`: the CNC Setup the design now holds, or `null` when
/// it has none yet, and the machine name and link beside it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachineSetupResult {
    /// The CNC Setup, or `null` when the design has none yet.
    pub machine: Option<MachineSetupState>,
    /// The machine name, or `null` when the design has none.
    pub machine_name: Option<String>,
    /// The job's machine against the user's list — whether it is still there, whether its
    /// definition has changed, and the job's overrides — or `null` when the design has no machine.
    pub machine_link: Option<MachineLinkState>,
    /// The laser's output settings, or `null` while the design has none saved (its laser files
    /// take the defaults: S 1000 at full power, M4, M17, no air-assist codes, back home).
    pub laser: Option<RoutingLaserSetupState>,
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
    /// Whether its tools have cutting data for the job's material.
    pub cutting_data: RoutingCuttingData,
    /// For `cuts_like` and `missing`: which tool, and what it lacks.
    pub cutting_note: Option<String>,
    /// A tool whose shape in the design has changed since the toolpath was made, with both sizes:
    /// the toolpath still cuts with the old one, until `routing.toolpath.update_tools`.
    pub tool_changed: Option<String>,
    /// Off: the export leaves the toolpath out (`routing.toolpath.enable`).
    pub enabled: bool,
    /// The face of the material it cuts: 1, or 2 on a double-sided job.
    pub material_side: u8,
    /// The copies it cuts of itself, or `null` when it cuts one.
    pub copies: Option<RoutingCopies>,
}

/// The copies a toolpath cuts of itself: columns along X and rows along Y, the original the first.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema, PartialEq)]
pub struct RoutingCopies {
    /// How many along X, the original counted.
    pub columns: u32,
    /// How many along Y, the original counted.
    pub rows: u32,
    /// From one copy to the same point of the next along X, mm; negative goes left.
    pub spacing_x: f64,
    /// From one copy to the same point of the next along Y, mm; negative goes down.
    pub spacing_y: f64,
}

/// The copies a toolpath is given. What is left out stays as the toolpath has it; 1 by 1 takes the
/// copies away.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoutingCopiesParams {
    /// How many along X, the original counted: 1 or more. At most 1,000 copies in all.
    pub columns: Option<u32>,
    /// How many along Y, the original counted: 1 or more.
    pub rows: Option<u32>,
    /// From one copy to the same point of the next along X, mm, as seen from above; negative goes
    /// left. Needed with more than one column.
    pub spacing_x: Option<f64>,
    /// From one copy to the same point of the next along Y, mm, as seen from above; negative goes
    /// down. Needed with more than one row.
    pub spacing_y: Option<f64>,
}

/// How a toolpath's tools' cutting data fits the job's material.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingCuttingData {
    /// The material's own, or data that names no material; also when the job names none.
    Own,
    /// The data of the material it cuts like.
    CutsLike,
    /// None for this material: `routing.export_gcode` refuses the toolpath.
    Missing,
}

/// The result of `routing.list`: the design's toolpaths, in cutting order, its tools, and the
/// material and machine of its job, for a reader that may not run the setup commands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResult {
    /// The toolpaths, in cutting order; empty when the design has no routing job yet.
    pub toolpaths: Vec<ToolpathEntry>,
    /// The toolpaths cut in one go (`routing.toolpath.merge`); absent when none are.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub merges: Vec<MergeEntry>,
    /// The design's tools, in their order; empty when it has none.
    pub tools: Vec<ToolState>,
    /// The tool library the design's tools came from, or `null`.
    pub library: Option<String>,
    /// The job's material name, as `routing.job_setup` gives it, or `null`.
    pub material_name: Option<String>,
    /// The design's copy of the material database's entry for that name, as `routing.job_setup`
    /// gives it, or `null`.
    pub material: Option<MaterialState>,
    /// The job's machine name, as `routing.machine_setup` gives it, or `null`.
    pub machine_name: Option<String>,
    /// The job's machine against the user's list, as `routing.machine_setup` gives it, or `null`
    /// when the design has no machine.
    pub machine_link: Option<MachineLinkState>,
    /// The design's copy of its machine as the job picked it: its kind (`spindle`, `laser`) and its
    /// declared settings and limits, as `routing.machine.list` gives a machine; `null` when the job
    /// picked none from the library.
    pub machine: Option<MachineState>,
}

/// The kinds of cutter a tool can be.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingToolKind {
    /// Flat end mill.
    EndMill,
    /// Ball nose.
    BallNose,
    /// End mill with rounded corners (`corner_radius`).
    BullNose,
    /// Conical cutter with a ball tip (`tip_radius`; `angle_deg` is the included taper angle).
    TaperedBallNose,
    /// V-bit (`angle_deg`, `tip_diameter`).
    VBit,
    /// Drill.
    Drill,
    /// Thread mill.
    ThreadMill,
    /// Laser: `diameter` is its kerf; it cuts with `power_pct` in `passes` at `feed`.
    Laser,
    /// Keyhole bit: a head of `diameter`, `flute_length` tall, on a narrower `neck_diameter`.
    Keyhole,
    /// Drag knife: a free-swivelling blade whose tip trails the holder's axis by `blade_offset`;
    /// `diameter` is the holder's. It cuts with the spindle off.
    DragKnife,
}

/// Parameters for `routing.tool.add`: a new tool in the design's tools, every field optional. The
/// sizes are the tool's; the cutting data (`pass_depth` to `air_assist`) is for `material`, else the
/// job's, on the job's machine, and a tool given none has none; `number` is the tool's number on the
/// job's machine. A field the command does not know is refused.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolAddParams {
    /// The tool's name, unique among the design's tools (any case).
    #[serde(default)]
    pub name: Option<String>,
    /// Notes kept with the tool.
    #[serde(default)]
    pub notes: Option<String>,
    /// The kind of cutter.
    #[serde(default)]
    pub kind: Option<RoutingToolKind>,
    /// The units its sizes and feeds are shown in (`mm` or `in`); the design stores millimetres
    /// whatever this says, and every size given here is millimetres.
    #[serde(default)]
    pub units: Option<RoutingJobUnits>,
    /// Cutting diameter (mm, more than 0): a V-bit's widest, a tapered ball nose's where the
    /// taper ends, a laser's kerf.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub diameter: Option<f64>,
    /// V-bit or tapered ball nose: the included angle (degrees, more than 0, less than 180).
    #[serde(default)]
    #[schemars(schema_with = "optional_angle_schema")]
    pub angle_deg: Option<f64>,
    /// V-bit: the flat tip's diameter (mm, 0 or more, less than the diameter).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub tip_diameter: Option<f64>,
    /// Tapered ball nose: the tip radius (mm, 0 or more, at most half the diameter).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub tip_radius: Option<f64>,
    /// Keyhole bit: the neck's diameter above the head (mm, more than 0, less than the diameter).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub neck_diameter: Option<f64>,
    /// Drag knife: how far the blade's tip trails the holder's axis (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub blade_offset: Option<f64>,
    /// Bull nose: the corner radius (mm, 0 or more, at most half the diameter).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub corner_radius: Option<f64>,
    /// Number of flutes, 1 to 64.
    #[serde(default)]
    #[schemars(range(min = 1, max = 64))]
    pub flutes: Option<u32>,
    /// Cutting length (mm, 0 or more; 0: not known).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub flute_length: Option<f64>,
    /// The tool number on the job's machine, 1 to 9999, unique on that machine among the design's
    /// tools.
    #[serde(default)]
    #[schemars(range(min = 1, max = 9999))]
    pub number: Option<u32>,
    /// The material whose cutting data the call gives, by any of its names (default: the job's).
    #[serde(default)]
    pub material: Option<String>,
    /// Deepest cut per pass for the material on the job's machine (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub pass_depth: Option<f64>,
    /// Stepover for the material on the job's machine: a fraction of the diameter, 0.05 to
    /// 0.95.
    #[serde(default)]
    #[schemars(schema_with = "optional_tool_stepover_schema")]
    pub stepover: Option<f64>,
    /// Spindle speed for the material on the job's machine (rpm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rate_schema")]
    pub rpm: Option<f64>,
    /// Feed rate for the material on the job's machine (mm/min, more than 0); a laser's speed.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rate_schema")]
    pub feed: Option<f64>,
    /// Plunge rate for the material on the job's machine (mm/min, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rate_schema")]
    pub plunge_feed: Option<f64>,
    /// Laser: power for the material on the job's machine (% of full, more than 0, at most 100).
    #[serde(default)]
    #[schemars(schema_with = "optional_percent_schema")]
    pub power_pct: Option<f64>,
    /// Laser: passes round each shape, 1 to 100.
    #[serde(default)]
    #[schemars(range(min = 1, max = 100))]
    pub passes: Option<u32>,
    /// Laser: air assist on.
    #[serde(default)]
    pub air_assist: Option<bool>,
}

/// Parameters for `routing.tool.edit`: the tool to change, and the fields to write; the rest are
/// left as they are. The cutting data written is for `material`, else the job's, on the job's
/// machine. A field the command does not know is refused.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToolEditParams {
    /// The design tool: its id, its name (any case) or its number on the job's machine (`T3`,
    /// `3`).
    pub tool: String,
    /// The tool's name, unique among the design's tools (any case).
    #[serde(default)]
    pub name: Option<String>,
    /// Notes kept with the tool.
    #[serde(default)]
    pub notes: Option<String>,
    /// The kind of cutter.
    #[serde(default)]
    pub kind: Option<RoutingToolKind>,
    /// The units its sizes and feeds are shown in (`mm` or `in`); the design stores millimetres
    /// whatever this says, and every size given here is millimetres.
    #[serde(default)]
    pub units: Option<RoutingJobUnits>,
    /// Cutting diameter (mm, more than 0): a V-bit's widest, a tapered ball nose's where the
    /// taper ends, a laser's kerf.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub diameter: Option<f64>,
    /// V-bit or tapered ball nose: the included angle (degrees, more than 0, less than 180).
    #[serde(default)]
    #[schemars(schema_with = "optional_angle_schema")]
    pub angle_deg: Option<f64>,
    /// V-bit: the flat tip's diameter (mm, 0 or more, less than the diameter).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub tip_diameter: Option<f64>,
    /// Tapered ball nose: the tip radius (mm, 0 or more, at most half the diameter).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub tip_radius: Option<f64>,
    /// Keyhole bit: the neck's diameter above the head (mm, more than 0, less than the diameter).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub neck_diameter: Option<f64>,
    /// Drag knife: how far the blade's tip trails the holder's axis (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub blade_offset: Option<f64>,
    /// Bull nose: the corner radius (mm, 0 or more, at most half the diameter).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub corner_radius: Option<f64>,
    /// Number of flutes, 1 to 64.
    #[serde(default)]
    #[schemars(range(min = 1, max = 64))]
    pub flutes: Option<u32>,
    /// Cutting length (mm, 0 or more; 0: not known).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub flute_length: Option<f64>,
    /// The tool number on the job's machine, 1 to 9999, unique on that machine among the design's
    /// tools.
    #[serde(default)]
    #[schemars(range(min = 1, max = 9999))]
    pub number: Option<u32>,
    /// The material whose cutting data the call gives, by any of its names (default: the job's).
    #[serde(default)]
    pub material: Option<String>,
    /// Deepest cut per pass for the material on the job's machine (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub pass_depth: Option<f64>,
    /// Stepover for the material on the job's machine: a fraction of the diameter, 0.05 to
    /// 0.95.
    #[serde(default)]
    #[schemars(schema_with = "optional_tool_stepover_schema")]
    pub stepover: Option<f64>,
    /// Spindle speed for the material on the job's machine (rpm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rate_schema")]
    pub rpm: Option<f64>,
    /// Feed rate for the material on the job's machine (mm/min, more than 0); a laser's speed.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rate_schema")]
    pub feed: Option<f64>,
    /// Plunge rate for the material on the job's machine (mm/min, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rate_schema")]
    pub plunge_feed: Option<f64>,
    /// Laser: power for the material on the job's machine (% of full, more than 0, at most 100).
    #[serde(default)]
    #[schemars(schema_with = "optional_percent_schema")]
    pub power_pct: Option<f64>,
    /// Laser: passes round each shape, 1 to 100.
    #[serde(default)]
    #[schemars(range(min = 1, max = 100))]
    pub passes: Option<u32>,
    /// Laser: air assist on.
    #[serde(default)]
    pub air_assist: Option<bool>,
}

/// Parameters for `routing.tool.copy`: the tool to copy, and the copy's name (default: the tool's
/// name with "copy" after it).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToolCopyParams {
    /// The design tool: its id, its name (any case) or its number on the job's machine (`T3`,
    /// `3`).
    pub tool: String,
    /// The copy's name, unique among the design's tools (any case).
    #[serde(default)]
    pub name: Option<String>,
}

/// Parameters for `routing.tool.delete`: the tool to take out of the design's tools. Toolpaths
/// keep their own copy of the tool they cut with, so none changes.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToolDeleteParams {
    /// The design tool: its id, its name (any case) or its number on the job's machine (`T3`,
    /// `3`).
    pub tool: String,
}

/// One material and machine's cutting data for a tool.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolCuttingState {
    /// The material, as the library names it (empty: any).
    pub material: String,
    /// The material's hidden id, which the row is linked by whatever the material is called now;
    /// absent for a row that goes by the name alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_id: Option<String>,
    /// The machine, as the library names it (empty: any).
    pub machine: String,
    /// The machine's hidden id, which the row is linked by whatever the machine is called now;
    /// absent for a row that goes by the name alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// Deepest cut per pass (mm).
    pub pass_depth: f64,
    /// Stepover, a fraction of the diameter.
    pub stepover: f64,
    /// Spindle speed (rpm).
    pub rpm: f64,
    /// Feed rate (mm/min); a laser's speed.
    pub feed: f64,
    /// Plunge rate (mm/min).
    pub plunge_feed: f64,
    /// Laser: power (% of full; 0 for a cutter).
    pub power_pct: f64,
    /// Laser: passes round each shape (0 for a cutter).
    pub passes: u32,
    /// Laser: air assist on.
    pub air_assist: bool,
}

/// A tool number on one machine.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolNumberState {
    /// The machine, as the library names it (empty: any).
    pub machine: String,
    /// The machine's hidden id, which the row is linked by whatever the machine is called now;
    /// absent for a row that goes by the name alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// The tool number on it.
    pub number: u32,
}

/// One of the design's tools, as the design holds it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolState {
    /// The tool's stable id.
    pub id: String,
    /// The tool's name.
    pub name: String,
    /// Notes kept with the tool.
    pub notes: String,
    /// The kind of cutter.
    pub kind: RoutingToolKind,
    /// The units its sizes and feeds are shown in: its own, else inches when its name says so.
    pub units: RoutingJobUnits,
    /// Cutting diameter (mm).
    pub diameter: f64,
    /// Included angle (degrees; V-bit and tapered ball nose).
    pub angle_deg: f64,
    /// Flat tip diameter (mm; V-bit).
    pub tip_diameter: f64,
    /// Tip radius (mm; tapered ball nose).
    pub tip_radius: f64,
    /// Neck diameter (mm; keyhole bit; 0 for other tools).
    pub neck_diameter: f64,
    /// Blade offset (mm; drag knife; 0 for other tools).
    pub blade_offset: f64,
    /// Corner radius (mm; bull nose).
    pub corner_radius: f64,
    /// Number of flutes.
    pub flutes: u32,
    /// Cutting length (mm; 0: not known).
    pub flute_length: f64,
    /// The tool's number on each machine.
    pub numbers: Vec<ToolNumberState>,
    /// The cutting data for each material and machine.
    pub cutting: Vec<ToolCuttingState>,
}

/// The result of `routing.tool.add`, `.edit`, `.copy` and `.delete`: the tool the call added,
/// changed or copied to (`null` for a delete), and the design's tools after it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolResult {
    /// The id of the tool added, changed or made by the copy; `null` for a delete.
    pub tool: Option<String>,
    /// The design's tools, in their order.
    pub tools: Vec<ToolState>,
}

/// Parameters for `routing.library.open`: the tool library whose tools the design takes.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct LibraryOpenParams {
    /// The library's name in the tool library folder (its file name without `.json`). Absent:
    /// the library the design already uses.
    #[serde(default)]
    pub name: Option<String>,
}

/// Parameters for `routing.library.new`: a new tool library in the tool library folder, which
/// the design then uses.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct LibraryNewParams {
    /// The new library's name: 1 to 64 letters, digits, spaces, `-`, `_` or `.`, not one the folder
    /// already has.
    pub name: String,
    /// Start from the starter set of common router bits with researched cutting data (default),
    /// or empty (`false`).
    #[serde(default)]
    pub starter: Option<bool>,
}

/// Parameters for `routing.library.import`: copy a tool library file into the tool library
/// folder, and the design then uses it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct LibraryImportParams {
    /// The JSON tool library file to read.
    pub path: String,
    /// The name it is kept under in the tool library folder. Absent: the file's name without
    /// `.json`.
    #[serde(default)]
    pub name: Option<String>,
}

/// Parameters for `routing.library.save`: write the design's tools to a tool library.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct LibrarySaveParams {
    /// The library to write to (made when the folder has none of that name). Absent: the
    /// library the design uses.
    #[serde(default)]
    pub name: Option<String>,
    /// The ids of the design's tools to write over the library's own of the same id. One the library
    /// has otherwise and that is not listed stays as the library has it, and comes back in `differ`.
    #[serde(default)]
    pub replace: Vec<String>,
}

/// Parameters for `routing.library.list`. Any other key is refused.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct LibraryListParams {
    /// A library in the tool library folder whose tools are given too. The design is unchanged.
    #[serde(default)]
    pub library: Option<String>,
}

/// The result of `routing.library.open`, `.new` and `.import`: the library the design now uses
/// and what was taken from it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LibraryOpened {
    /// The library's name.
    pub library: String,
    /// Its file.
    pub file: String,
    /// How many of its tools the design took (a design tool with the same id is replaced).
    pub tools: usize,
    /// How many of the design's own tools, which the library does not hold, stay beside them.
    pub kept: usize,
    /// The materials the library has cutting data for.
    pub materials: Vec<String>,
    /// The machines the library has cutting data for.
    pub machines: Vec<String>,
}

/// The result of `routing.library.save`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LibrarySaved {
    /// The library written.
    pub library: String,
    /// Its file.
    pub file: String,
    /// How many of the design's tools were new to the library (added to its "My tools" group).
    pub added: usize,
    /// How many replaced a library tool with the same id, as `replace` asked.
    pub updated: usize,
    /// The library's tools the design has otherwise, left as the library has them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub differ: Vec<ToolDiffers>,
    /// How many tools the library holds now.
    pub tools: usize,
}

/// A part of a tool the design and the library have otherwise.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingToolPart {
    /// Its name.
    Name,
    /// Its sizes, or the units they are shown in.
    Shape,
    /// Its feeds, speeds and pass depths.
    Cutting,
    /// Its numbers on the machines.
    Numbers,
    /// Its notes.
    Notes,
}

/// A library tool the design has otherwise.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolDiffers {
    /// Its id, the same in both: what `replace` takes.
    pub id: String,
    /// Its name in the design.
    pub name: String,
    /// Its name in the library.
    pub held_name: String,
    /// What is different.
    pub parts: Vec<RoutingToolPart>,
}

/// One tool library in the tool library folder.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListedToolLibrary {
    /// The library's name (its file name without `.json`).
    pub name: String,
    /// How many tools it holds; `null` when it could not be read.
    pub tools: Option<usize>,
    /// Why it could not be read.
    pub error: Option<String>,
}

/// The result of `routing.library.list`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LibraryListed {
    /// The tool library folder.
    pub folder: String,
    /// The libraries in it, by name.
    pub libraries: Vec<ListedToolLibrary>,
    /// The tools of the library asked for, as `routing.list` gives the design's; `null` when none
    /// was asked for, the folder has none of that name, or it can't be read (`libraries` says why).
    pub library_tools: Option<Vec<ToolState>>,
    /// The library the design uses, or `null`.
    pub design_library: Option<String>,
    /// Why the starter tool library could not be written when the folder was first made, or
    /// `null`: the folder is made with it the first time a library command runs.
    pub starter_error: Option<String>,
}

/// What a material is made of.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMaterialCategory {
    /// Solid wood and wood sheets.
    Wood,
    /// Plastic sheets.
    Plastic,
    /// Metals.
    Metal,
    /// Foams.
    Foam,
    /// Composites.
    Composite,
    /// Anything else.
    Other,
}

/// Whether a laser may cut a material.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingLaserUse {
    /// Not known.
    Unknown,
    /// It may.
    Yes,
    /// It must not.
    No,
}

/// Parameters for `routing.material.list` and `.restore_starters`: none. Any key is refused.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct MaterialListParams {}

/// Parameters for `routing.material.add`: the new material's fields.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MaterialAddParams {
    /// Its name (1 to 64 characters; no other material's, nor another's other name, in any case).
    pub name: String,
    /// What it is made of (default `other`).
    #[serde(default)]
    pub category: Option<RoutingMaterialCategory>,
    /// Other names that find it (any case; no other material's).
    #[serde(default)]
    #[schemars(length(max = 32))]
    pub other_names: Option<Vec<String>>,
    /// Common sheet thicknesses (mm, more than 0).
    #[serde(default)]
    #[schemars(length(max = 64))]
    pub thicknesses: Option<Vec<f64>>,
    /// Notes kept with it.
    #[serde(default)]
    pub notes: Option<String>,
    /// A hazard to show when it is picked.
    #[serde(default)]
    pub warning: Option<String>,
    /// Whether a laser may cut it.
    #[serde(default)]
    pub laser: Option<RoutingLaserUse>,
    /// The material (id or name) whose cutting data serves when a tool has none for this one;
    /// an empty string clears it.
    #[serde(default)]
    pub cuts_like: Option<String>,
}

/// Parameters for `routing.material.edit`: the material, and the fields to change.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MaterialEditParams {
    /// The material: its id, its name or one of its other names (any case).
    pub material: String,
    /// Its new name.
    #[serde(default)]
    pub name: Option<String>,
    /// What it is made of.
    #[serde(default)]
    pub category: Option<RoutingMaterialCategory>,
    /// Other names that find it (any case; no other material's).
    #[serde(default)]
    #[schemars(length(max = 32))]
    pub other_names: Option<Vec<String>>,
    /// Common sheet thicknesses (mm, more than 0).
    #[serde(default)]
    #[schemars(length(max = 64))]
    pub thicknesses: Option<Vec<f64>>,
    /// Notes kept with it.
    #[serde(default)]
    pub notes: Option<String>,
    /// A hazard to show when it is picked.
    #[serde(default)]
    pub warning: Option<String>,
    /// Whether a laser may cut it.
    #[serde(default)]
    pub laser: Option<RoutingLaserUse>,
    /// The material (id or name) whose cutting data serves when a tool has none for this one;
    /// an empty string clears it.
    #[serde(default)]
    pub cuts_like: Option<String>,
}

/// Parameters for `routing.material.copy`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MaterialCopyParams {
    /// The material: its id, its name or one of its other names (any case).
    pub material: String,
    /// The copy's name (default: the material's name with "copy" after it).
    #[serde(default)]
    pub name: Option<String>,
}

/// Parameters for `routing.material.delete`. Designs keep their own copy of their material.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MaterialDeleteParams {
    /// The material: its id, its name or one of its other names (any case).
    pub material: String,
}

/// One material.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MaterialState {
    /// Its stable id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// What it is made of.
    pub category: RoutingMaterialCategory,
    /// Other names that find it.
    pub other_names: Vec<String>,
    /// Common sheet thicknesses (mm).
    pub thicknesses: Vec<f64>,
    /// Notes kept with it.
    pub notes: String,
    /// A hazard to show when it is picked (empty: none noted).
    pub warning: String,
    /// Whether a laser may cut it.
    pub laser: RoutingLaserUse,
    /// The id of the material whose cutting data serves when a tool has none for this one.
    pub cuts_like: Option<String>,
}

/// The result of `routing.material.list`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MaterialListed {
    /// The material database's file.
    pub file: String,
    /// Its materials, in its order.
    pub materials: Vec<MaterialState>,
    /// The name of the material the design's job is cut from, or `null`.
    pub design_material: Option<String>,
    /// Why the file could not be made with the starter materials, or `null`.
    pub starter_error: Option<String>,
}

/// The result of `routing.material.add`, `.edit`, `.copy` and `.delete`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MaterialResult {
    /// The id of the material added, changed or copied to; `null` for a delete.
    pub material: Option<String>,
    /// A delete: the names of the materials that cut like the one deleted, and now name none.
    pub unlinked: Vec<String>,
    /// The database's materials after the call.
    pub materials: Vec<MaterialState>,
    /// What the call could not do for you: tool libraries left holding data under a name the
    /// material no longer goes by, named. Empty for most calls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// A starter material not restored, as another material has one of its names.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MaterialSkipped {
    /// The name of the material left out.
    pub name: String,
    /// The material that has one of its names.
    pub held_by: String,
}

/// Parameters for `routing.material.import`: add a material database file's materials to the user's.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MaterialImportParams {
    /// The JSON material database file to read. It is not changed.
    pub path: String,
}

/// The result of `routing.material.import`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MaterialsImported {
    /// The names of the materials added.
    pub added: Vec<String>,
    /// The ones left out: another material has one of their names.
    pub skipped: Vec<MaterialSkipped>,
    /// The names of the ones the database already has and the file has differently: they stay as
    /// they were.
    pub kept: Vec<String>,
    /// The names of the ones added that cut like a material left out: they now name none.
    pub unlinked: Vec<String>,
    /// The database's materials after the call.
    pub materials: Vec<MaterialState>,
}

/// The result of `routing.material.restore_starters`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MaterialsRestored {
    /// The names of the starter materials added.
    pub added: Vec<String>,
    /// The ones left out.
    pub skipped: Vec<MaterialSkipped>,
    /// The database's materials after the call.
    pub materials: Vec<MaterialState>,
}

/// Parameters for `routing.machine.list` and `.restore_starters`: none. Any key is refused.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct MachineListParams {}

/// Parameters for `routing.machine.add`: the new machine's fields. A machine has a spindle, a
/// laser or both; the G-code fields are the CNC Setup's, and the model position stays with the
/// job.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MachineAddParams {
    /// Its name (1 to 64 characters; no other machine's, in any case).
    pub name: String,
    /// The id to keep: a machine a design holds, put back in the library under the id the design
    /// links to it by. Refused when another machine has it. Left out, the machine gets a new one.
    #[serde(default)]
    pub id: Option<String>,
    /// Notes kept with it.
    #[serde(default)]
    pub notes: Option<String>,
    /// Whether it has a spindle (a router).
    #[serde(default)]
    pub spindle: Option<bool>,
    /// Whether it has a laser.
    #[serde(default)]
    pub laser: Option<bool>,
    /// The controller the G-code is written for.
    #[serde(default)]
    pub dialect: Option<RoutingDialect>,
    /// The units the program is written in (`mm` or `inch`); `null` follows the job's units again.
    #[serde(default)]
    pub units: Option<RoutingGcodeUnits>,
    /// How a tool change is written (`pause` or `m6`).
    #[serde(default)]
    pub tool_change: Option<RoutingToolChange>,
    /// After starting the spindle: pause (`pause`), wait (`wait`) or go on (`none`); `null`
    /// follows the wait again.
    #[serde(default)]
    pub spindle_start: Option<RoutingSpindleStart>,
    /// Wait after starting the spindle, seconds (0 to 600).
    #[serde(default)]
    #[schemars(schema_with = "optional_seconds_schema")]
    pub spindle_delay_s: Option<f64>,
    /// Clearance (Z1): rapid moves happen this far above the material top (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub safe_z: Option<f64>,
    /// Plunge (Z2): rapid down to this far above the material, then plunge at the plunge feed
    /// (mm, 0 or more, not above the clearance); `null` plunges from the clearance height again.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub plunge_gap: Option<f64>,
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
    /// Before a tool change, go to a spot on the material that nothing cuts, so the new tool is
    /// zeroed on uncut stock (the export refuses a spot a cut passes over).
    #[serde(default)]
    pub change_spot: Option<bool>,
    /// The tool change spot, in from the material's front-left corner, X (mm, 0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub change_spot_x: Option<f64>,
    /// The tool change spot, in from the material's front-left corner, Y (mm, 0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub change_spot_y: Option<f64>,
    /// The laser's output settings, each written only when given, over the defaults (the xTool D1
    /// Pro's); `null` puts the defaults back.
    #[serde(default)]
    pub laser_setup: Option<RoutingLaserSetupParams>,
    /// The machine's X travel (mm, more than 0); `null` clears it.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub travel_x: Option<f64>,
    /// The machine's Y travel (mm, more than 0); `null` clears it.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub travel_y: Option<f64>,
    /// The machine's Z travel (mm, more than 0); `null` clears it.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub travel_z: Option<f64>,
    /// The fastest the spindle turns (rpm, more than 0); `null` clears it.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rpm_schema")]
    pub max_rpm: Option<f64>,
    /// The fastest the machine feeds (mm/min, more than 0); `null` clears it.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_feed_schema")]
    pub max_feed: Option<f64>,
    /// The head of several drills beside the router's spindle, for `routing.toolpath.drill_bank`:
    /// the fields given go over what the machine has; `null`: it has none.
    #[serde(default)]
    pub drill_bank: Option<RoutingDrillHeadParams>,
    /// The rotary axis the work can be turned on, for `routing.toolpath.rounding`: the fields given
    /// go over what the machine has; `null`: it has none.
    #[serde(default)]
    pub rotary: Option<RoutingRotaryParams>,
    /// The default tool library: its file name in the tool library folder, without
    /// `.json`, which several machines may share; an empty string clears it.
    #[serde(default)]
    pub library: Option<String>,
}

fn optional_positive_rpm_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Revolutions per minute, more than 0.",
        "type": ["number", "null"],
        "exclusiveMinimum": 0
    })
}

fn optional_positive_feed_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Millimetres per minute, more than 0.",
        "type": ["number", "null"],
        "exclusiveMinimum": 0
    })
}

/// Parameters for `routing.machine.edit`: the machine, and the fields to change.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MachineEditParams {
    /// The machine: its id or its name (any case).
    pub machine: String,
    /// Its new name.
    #[serde(default)]
    pub name: Option<String>,
    /// Notes kept with it.
    #[serde(default)]
    pub notes: Option<String>,
    /// Whether it has a spindle (a router).
    #[serde(default)]
    pub spindle: Option<bool>,
    /// Whether it has a laser.
    #[serde(default)]
    pub laser: Option<bool>,
    /// The controller the G-code is written for.
    #[serde(default)]
    pub dialect: Option<RoutingDialect>,
    /// The units the program is written in (`mm` or `inch`); `null` follows the job's units again.
    #[serde(default)]
    pub units: Option<RoutingGcodeUnits>,
    /// How a tool change is written (`pause` or `m6`).
    #[serde(default)]
    pub tool_change: Option<RoutingToolChange>,
    /// After starting the spindle: pause (`pause`), wait (`wait`) or go on (`none`); `null`
    /// follows the wait again.
    #[serde(default)]
    pub spindle_start: Option<RoutingSpindleStart>,
    /// Wait after starting the spindle, seconds (0 to 600).
    #[serde(default)]
    #[schemars(schema_with = "optional_seconds_schema")]
    pub spindle_delay_s: Option<f64>,
    /// Clearance (Z1) (mm, more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub safe_z: Option<f64>,
    /// Plunge (Z2) (mm, 0 or more, not above the clearance); `null` plunges from the clearance
    /// height again.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub plunge_gap: Option<f64>,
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
    /// Before a tool change, go to a spot on the material that nothing cuts, so the new tool is
    /// zeroed on uncut stock (the export refuses a spot a cut passes over).
    #[serde(default)]
    pub change_spot: Option<bool>,
    /// The tool change spot, in from the material's front-left corner, X (mm, 0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub change_spot_x: Option<f64>,
    /// The tool change spot, in from the material's front-left corner, Y (mm, 0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub change_spot_y: Option<f64>,
    /// The laser's output settings, each written only when given, over what the machine holds;
    /// `null` puts the defaults (the xTool D1 Pro's) back.
    #[serde(default)]
    pub laser_setup: Option<RoutingLaserSetupParams>,
    /// The machine's X travel (mm, more than 0); `null` clears it.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub travel_x: Option<f64>,
    /// The machine's Y travel (mm, more than 0); `null` clears it.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub travel_y: Option<f64>,
    /// The machine's Z travel (mm, more than 0); `null` clears it.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub travel_z: Option<f64>,
    /// The fastest the spindle turns (rpm, more than 0); `null` clears it.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rpm_schema")]
    pub max_rpm: Option<f64>,
    /// The fastest the machine feeds (mm/min, more than 0); `null` clears it.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_feed_schema")]
    pub max_feed: Option<f64>,
    /// The head of several drills beside the router's spindle, for `routing.toolpath.drill_bank`:
    /// the fields given go over what the machine has; `null`: it has none.
    #[serde(default)]
    pub drill_bank: Option<RoutingDrillHeadParams>,
    /// The rotary axis the work can be turned on, for `routing.toolpath.rounding`: the fields given
    /// go over what the machine has; `null`: it has none.
    #[serde(default)]
    pub rotary: Option<RoutingRotaryParams>,
    /// The default tool library: its file name in the tool library folder, without
    /// `.json`, which several machines may share; an empty string clears it.
    #[serde(default)]
    pub library: Option<String>,
}

/// Parameters for `routing.machine.copy`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MachineCopyParams {
    /// The machine: its id or its name (any case).
    pub machine: String,
    /// The copy's name (default: the machine's name with "copy" after it).
    #[serde(default)]
    pub name: Option<String>,
}

/// Parameters for `routing.machine.delete`. Designs keep the settings they picked.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MachineDeleteParams {
    /// The machine: its id or its name (any case).
    pub machine: String,
}

/// One machine of the user's library.
#[derive(Clone, PartialEq, Debug, Deserialize, Serialize, JsonSchema)]
pub struct MachineState {
    /// Its stable id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Notes kept with it.
    pub notes: String,
    /// Whether it has a spindle (a router).
    pub spindle: bool,
    /// Whether it has a laser.
    pub laser: bool,
    /// The controller the G-code is written for.
    pub dialect: RoutingDialect,
    /// The units the program is written in, or `null` when the machine follows the job's units.
    pub units: Option<RoutingGcodeUnits>,
    /// How a tool change is written.
    pub tool_change: RoutingToolChange,
    /// After starting the spindle: pause, wait or go on, or `null` when none was set (wait when a
    /// wait was set, else pause).
    pub spindle_start: Option<RoutingSpindleStart>,
    /// Wait after starting the spindle, seconds.
    pub spindle_delay_s: f64,
    /// Clearance (Z1) (mm).
    pub safe_z: f64,
    /// Plunge (Z2) (mm), or `null` for a plunge from the clearance height.
    pub plunge_gap: Option<f64>,
    /// Home X from X0 Y0 (mm).
    pub home_x: f64,
    /// Home Y from X0 Y0 (mm).
    pub home_y: f64,
    /// Home Z above the material top (mm).
    pub home_z: f64,
    /// End the program at the home position.
    pub return_home: bool,
    /// Before a tool change, go to the spot on the material that nothing cuts.
    pub change_spot: bool,
    /// The tool change spot, in from the material's front-left corner, X (mm).
    pub change_spot_x: f64,
    /// The tool change spot, in from the material's front-left corner, Y (mm).
    pub change_spot_y: f64,
    /// The laser's output settings.
    pub laser_setup: RoutingLaserSetupState,
    /// The machine's X travel (mm), or `null` when not known.
    pub travel_x: Option<f64>,
    /// The machine's Y travel (mm), or `null` when not known.
    pub travel_y: Option<f64>,
    /// The machine's Z travel (mm), or `null` when not known.
    pub travel_z: Option<f64>,
    /// The fastest the spindle turns (rpm), or `null` when not known.
    pub max_rpm: Option<f64>,
    /// The fastest the machine feeds (mm/min), or `null` when not known.
    pub max_feed: Option<f64>,
    /// The head of several drills beside the router's spindle, or `null`.
    #[serde(default)]
    pub drill_bank: Option<RoutingDrillHeadState>,
    /// The rotary axis the work can be turned on, or `null`.
    #[serde(default)]
    pub rotary: Option<RoutingRotaryState>,
    /// The default tool library: its file name, or `null` for the design's own.
    pub library: Option<String>,
}

/// The result of `routing.machine.list`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachineListed {
    /// The machine library's file.
    pub file: String,
    /// Its machines, in its order.
    pub machines: Vec<MachineState>,
    /// The machine name the design's job is cut on, or `null`.
    pub design_machine: Option<String>,
    /// Why the file could not be made with the starter machines, or `null`.
    pub starter_error: Option<String>,
}

/// The result of `routing.machine.add`, `.edit`, `.copy` and `.delete`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachineResult {
    /// The id of the machine added, changed or copied to; `null` for a delete.
    pub machine: Option<String>,
    /// The library's machines after the call.
    pub machines: Vec<MachineState>,
    /// What the call could not do for you: a renamed machine's data left under its old name in tool
    /// libraries other than its own, named. Empty for most calls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// A starter machine not restored, as another machine has its name.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachineSkipped {
    /// The name of the machine left out.
    pub name: String,
    /// The machine that has its name.
    pub held_by: String,
}

/// Parameters for `routing.machine.import`: add or update machines from a machines file.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MachineImportParams {
    /// The JSON machines file to read, as `routing.machine.export` writes one. It is not changed.
    pub path: String,
    /// The ids of the file's machines to write over the library's own of the same id. One the library
    /// has otherwise and that is not listed stays as the library has it, and comes back in `differ`.
    #[serde(default)]
    pub replace: Vec<String>,
}

/// The result of `routing.machine.import`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachinesImported {
    /// The names of the machines added.
    pub added: Vec<String>,
    /// The names of the machines the library had by id, now as the file has them, as `replace` asked.
    pub updated: Vec<String>,
    /// The library's machines the file has otherwise, left as the library has them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub differ: Vec<MachineDiffers>,
    /// The ones left out: another machine has their name.
    pub skipped: Vec<MachineSkipped>,
    /// The library's machines after the call.
    pub machines: Vec<MachineState>,
}

/// A machine of the library that the file has otherwise.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachineDiffers {
    /// Its id, the same in both: what `replace` takes.
    pub id: String,
    /// Its name in the file.
    pub name: String,
    /// Its name in the library.
    pub held_name: String,
}

/// Parameters for `routing.machine.export`: write machines to a file, to move them to another
/// computer.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MachineExportParams {
    /// The `.json` file to write.
    pub path: String,
    /// The machines to write, by id or name (any case); every machine when left out.
    #[serde(default)]
    pub machines: Option<Vec<String>>,
}

/// The result of `routing.machine.export`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachinesExported {
    /// The file written.
    pub path: String,
    /// The names of the machines in it, in the library's order.
    pub machines: Vec<String>,
}

/// The result of `routing.machine.restore_starters`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MachinesRestored {
    /// The names of the starter machines added.
    pub added: Vec<String>,
    /// The ones left out.
    pub skipped: Vec<MachineSkipped>,
    /// The library's machines after the call.
    pub machines: Vec<MachineState>,
}

fn optional_angle_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Degrees, more than 0 and less than 180.",
        "type": ["number", "null"],
        "exclusiveMinimum": 0,
        "exclusiveMaximum": 180
    })
}

fn optional_spread_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "A fraction from 0 to 1.",
        "type": ["number", "null"],
        "minimum": 0,
        "maximum": 1
    })
}

fn optional_fraction_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "A fraction, more than 0 and at most 1.",
        "type": ["number", "null"],
        "exclusiveMinimum": 0,
        "maximum": 1
    })
}

/// A tool's step-over: `feature-routing`'s `MIN_STEPOVER` to `MAX_STEPOVER`, which its toolpaths allow.
fn optional_tool_stepover_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "A fraction of the tool's diameter, 0.05 to 0.95.",
        "type": ["number", "null"],
        "minimum": 0.05,
        "maximum": 0.95
    })
}

fn optional_positive_rate_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "A rate, more than 0.",
        "type": ["number", "null"],
        "exclusiveMinimum": 0
    })
}

fn optional_percent_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Percent, more than 0 and at most 100.",
        "type": ["number", "null"],
        "exclusiveMinimum": 0,
        "maximum": 100
    })
}

/// A toolpath's power over its tool's: 0 is the tool's own, the rest a percentage of full power.
fn optional_override_percent_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Percent, 0 for the tool's own, otherwise more than 0 and at most 100.",
        "type": ["number", "null"],
        "minimum": 0,
        "maximum": 100
    })
}

/// A toolpath's feed over its tool's: 0 is the tool's own, the rest a speed in mm/min.
fn optional_override_feed_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Millimetres per minute, 0 for the tool's own, otherwise more than 0.",
        "type": ["number", "null"],
        "minimum": 0
    })
}

/// What sizes a chamfer.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingChamferSize {
    /// Its width across the top face.
    Width,
    /// Its depth.
    Depth,
}

/// Which end of a chamfer's bevel the drawn line is at.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingChamferLine {
    /// The bevel runs down to the line.
    Bottom,
    /// The bevel starts at the line and runs down away from it.
    Top,
}

/// Which side of a region a profile cuts on.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingSide {
    /// Cut outside the region (the region is the part).
    Outside,
    /// Cut inside the region (the region is a hole or opening).
    Inside,
    /// Tool centre on the outline.
    On,
}

/// Which way round the cut the tool travels.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingDirection {
    /// Climb milling: with a clockwise spindle the material stays on the tool's right.
    Climb,
    /// Conventional milling: the material on the tool's left.
    Conventional,
}

/// The order passes go in when a shape is cut more than once (the laser's).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingPassOrder {
    /// Each pass round every shape, then the next: shapes cool between passes.
    EachPass,
    /// Every pass on one shape, then the next shape.
    EachShape,
}

/// The shape of a profile's holding tab.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingTabShape {
    /// The tool stops, lifts straight up, crosses the tab and plunges again.
    Flat,
    /// The tool ramps up onto the tab and down the far side without stopping.
    Ramped,
}

/// How a Profile's or a Pocket's depth is split into passes.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingPasses {
    /// Equal passes, each at most the tool's pass depth.
    Tool,
    /// `pass_count` equal passes.
    Count,
    /// Equal passes by the tool's pass depth, then a last pass `last_pass` thick.
    Last,
    /// The depths `pass_depths` lists.
    Each,
}

/// How a pocket's floor is cleared.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingPocketStyle {
    /// Concentric loops following the outline.
    Offset,
    /// Back-and-forth lines at `raster_angle_deg`, then a pass around the edge.
    Raster,
}

/// How an engraving's closed shapes are filled.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingFill {
    /// Along the lines only.
    None,
    /// Loops following each closed shape's outline.
    Offset,
    /// Back-and-forth lines at `raster_angle_deg`.
    Raster,
    /// Back-and-forth lines at `raster_angle_deg`, then a second set at 90° to them.
    CrossHatch,
}

/// How a Laser Profile fills its shapes' insides.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingLaserFill {
    /// No fill: the outline alone.
    None,
    /// Parallel lines at `fill_angle_deg`, `fill_spacing` apart.
    Hatch,
    /// Those lines, then a second set at 90° to them.
    CrossHatch,
}

/// How a flute's ramps are sized.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingRampBy {
    /// By the ramp's length.
    Length,
    /// As a percentage of each line's length.
    Percent,
}

/// Which ends of a fluted line ramp.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingFluteRamp {
    /// Full depth along the whole line.
    Full,
    /// Ramp down from the start.
    Start,
    /// Ramp up to the end.
    End,
    /// Both ends ramp: a flute that tapers in and out.
    Both,
}

/// The order a toolpath cuts its shapes in. A shape inside another is always cut before it.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingCutOrder {
    /// As they were picked.
    AsSelected,
    /// The shortest way round, by the nearest next.
    Optimized,
    /// From the left to the right.
    LeftToRight,
    /// From the bottom to the top.
    BottomToTop,
    /// In rows, every other one back.
    Grid,
}

/// Where on each closed outline the cut starts.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingStartAt {
    /// Where the outline was drawn from.
    Outline,
    /// The nearest to where the tool is.
    Nearest,
    /// By the lower left of the outline's box.
    BottomLeft,
    /// By the middle of its bottom.
    Bottom,
    /// By its lower right.
    BottomRight,
    /// By the middle of its left side.
    Left,
    /// By the middle of its right side.
    Right,
    /// By its upper left.
    TopLeft,
    /// By the middle of its top.
    Top,
    /// By its upper right.
    TopRight,
    /// At the places in `start_points`.
    Picked,
}

/// How the tool comes to a profile's cut.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingLead {
    /// Straight down onto it.
    None,
    /// Along a straight line beside the part.
    Straight,
    /// Round an arc that meets the cut along it.
    Arc,
}

/// How the tool ramps down into a profile's cut.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingRampStyle {
    /// On along the cut, down each pass at its start.
    Smooth,
    /// Back and forth over one stretch.
    Zigzag,
    /// All the way round, down without a stop.
    Spiral,
}

/// Where a profile cuts an open line, seen along it as it was drawn.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingOpenSide {
    /// The tool's centre on the line.
    On,
    /// Beside it, on its left.
    Left,
    /// Beside it, on its right.
    Right,
}

/// When a raster goes round the edge.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingEdgePass {
    /// Before the lines.
    First,
    /// After the lines.
    Last,
    /// Not at all: the lines' ends are left as they are.
    None,
}

/// Where a 3D toolpath's tool may go.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingBoundary {
    /// Over the model, and round it.
    Around,
    /// Over the model, as seen from above.
    Model,
    /// Over the whole material.
    Material,
    /// Inside the closed profiles given as sources.
    Shape,
}

/// How 3D roughing clears.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingRoughPattern {
    /// Level by level, in loops that follow the outline.
    Offset,
    /// Level by level, in straight lines.
    Raster,
    /// In straight lines that follow the surface, level by level down to it.
    Surface,
}

/// How 3D finishing goes over the model.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingFinishPattern {
    /// In straight lines.
    Raster,
    /// In loops that follow the boundary.
    Offset,
}

/// Whether 3D roughing goes down everywhere together.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingDepthOrder {
    /// One level everywhere, then the next.
    EachLevel,
    /// One area to its bottom, then the next.
    EachArea,
}

/// A place on a drawn curve, kept as a share of the curve's length so that it moves with it.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RoutingCurvePoint {
    /// The sketch feature's id.
    pub sketch: u64,
    /// The curve's id in it.
    pub curve: String,
    /// How far along the curve, as a share of its length: 0 its start, 1 its end.
    #[schemars(schema_with = "share_schema")]
    pub at: f64,
}

fn share_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "A share of a length, 0 to 1.", "type": "number", "minimum": 0, "maximum": 1})
}

/// Parameters for `routing.toolpath.places`: places on sketch curves to start a cut at or to hold
/// a part by. One of `near`, `count` or `spacing`, and `crossing`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathPlacesParams {
    /// The curves to find places on: `profiles` or `curves` sources, as a toolpath takes them.
    pub sources: Vec<RoutingSourceRef>,
    /// The nearest place to this point, [x, y], mm, seen from above.
    #[serde(default)]
    pub near: Option<[f64; 2]>,
    /// So many places evenly round each outline (and along each open line).
    #[serde(default)]
    pub count: Option<u32>,
    /// One place about every this far along each outline, mm; more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub spacing: Option<f64>,
    /// The places where these drawn lines cross the curves: a `curves` or `profiles` source.
    #[serde(default)]
    pub crossing: Option<RoutingSourceRef>,
}

/// One place `routing.toolpath.places` found.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RoutingPlace {
    /// The sketch feature's id.
    pub sketch: u64,
    /// The curve's id in it.
    pub curve: String,
    /// How far along the curve, as a share of its length.
    pub at: f64,
    /// Where it is now, mm, seen from above.
    pub x: f64,
    /// Where it is now, mm, seen from above.
    pub y: f64,
}

/// Which shapes `routing.toolpath.select` picks.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingShapes {
    /// Closed shapes and open curves (the default).
    Any,
    /// Closed shapes only.
    Closed,
    /// Open curves only: those bounding no closed shape.
    Open,
}

/// Parameters for `routing.toolpath.select`: shapes picked by a filter, as a toolpath's sources.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathSelectParams {
    /// The sketches to pick from, by feature id: a sketch is what a layer is elsewhere. Absent:
    /// every sketch flat on the material's top.
    #[serde(default)]
    pub sketches: Option<Vec<u64>>,
    /// Closed shapes, open curves, or both (the default).
    #[serde(default)]
    pub shapes: Option<RoutingShapes>,
    /// Only shapes whose box, seen from above, has its longer side at least this long, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub min_size: Option<f64>,
    /// Only shapes whose box's longer side is at most this long, mm (0: no limit).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub max_size: Option<f64>,
}

/// What `routing.toolpath.select` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SelectResult {
    /// The shapes picked, as the sources a toolpath takes: one `profiles` source a sketch for its
    /// closed shapes, one `curves` source for its open curves.
    pub sources: Vec<RoutingSourceRef>,
    /// How many shapes and curves were picked.
    pub shapes: u64,
}

/// Parameters for `routing.template.save`: toolpaths as a template.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct TemplateSaveParams {
    /// The toolpaths to save, by id or name. Absent: every toolpath, in the job's order.
    #[serde(default)]
    pub toolpaths: Option<Vec<serde_json::Value>>,
}

/// What `routing.template.save` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TemplateSaved {
    /// The template, to keep as a file and give to `routing.template.load`: `format`
    /// (`solidcraft-routing-template`), `version` (1) and `toolpaths`, each its `name`,
    /// `material_side`, its `copies` when it has any, and `kind` (its settings and tools, as a design saves them, without the
    /// places picked on the design's curves). No sources.
    pub template: serde_json::Value,
}

/// Parameters for `routing.template.load`: a template's toolpaths made in this design.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TemplateLoadParams {
    /// What `routing.template.save` gave.
    pub template: serde_json::Value,
    /// What every one of the template's toolpaths cuts, as a toolpath takes them.
    pub sources: Vec<RoutingSourceRef>,
}

/// What `routing.template.load` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TemplateLoaded {
    /// The toolpaths made, in the template's order.
    pub toolpaths: Vec<ToolpathEntry>,
    /// The tools of the design's that are another shape than the template was made with.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// What `routing.toolpath.places` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlacesResult {
    /// The places found, to give (without `x` and `y`) as a toolpath's `start_points` or
    /// `tab_points`.
    pub places: Vec<RoutingPlace>,
}

/// The side of a sketch curve a profile lies on.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoutingCurveSide {
    /// Inside a circle or an arc's circle.
    Inside,
    /// Outside it.
    Outside,
    /// Left of a line, seen from its start to its end.
    Left,
    /// Right of it.
    Right,
    /// On both sides: the profile's edge runs along the curve one way and back the other.
    Both,
}

/// A curve round a picked profile and the side of it the profile lies on.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoutingSidedCurve {
    /// The curve's id.
    pub curve: String,
    /// The side the profile lies on.
    pub side: RoutingCurveSide,
}

/// One source a toolpath cuts, as `routing.toolpath.profile` and `.pocket` take them: the model's
/// `SourceRef` repeated here the way this module repeats the model's other types (same field
/// names, same `snake_case` tag). A profile or a pocket cuts `profiles` sources; the other
/// variants belong to kinds that are not computed yet and are refused by name.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RoutingSourceRef {
    /// A sketch's closed profiles: the sketch feature's id, and for each picked profile the ids
    /// of the curves bounding its outer loop. An empty pick list is every closed profile of the
    /// sketch. Content-based: it survives reordering and edits, and a curve deleted from it is
    /// lost, never retargeted onto another profile.
    Profiles {
        /// The sketch feature's id.
        sketch: u64,
        /// The picked profiles' bounding curve ids; empty: every closed profile of the sketch.
        #[serde(default)]
        loops: Vec<Vec<String>>,
        /// For each of `loops`, in its order, the side of every curve the profile lies on: which one
        /// is meant where several profiles are bounded by the same curves (the three areas of two
        /// overlapping circles). An empty list for a loop whose curves name one profile; absent when
        /// none needs it. `routing.toolpath.select` gives them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sides: Vec<Vec<RoutingSidedCurve>>,
    },
    /// Specific sketch curves by id (open lines for Fluting and Quick Engrave).
    Curves {
        /// The sketch feature's id.
        sketch: u64,
        /// The curve ids.
        curves: Vec<String>,
    },
    /// A body, by its name in the model (the 3D kinds cut the model). Beside a profile's,
    /// pocket's, V-carve's, drilling's, chamfer's, Quick Engrave's or fluting's sketch sources, the
    /// surface the cut is laid onto: its depths measured down from the body's top, not the
    /// material's.
    Body {
        /// The body's name.
        name: String,
        /// The split pieces the user has already answered for, by their names.
        #[serde(default)]
        seen_pieces: Vec<String>,
    },
    /// A canvas, by its id in the design: the picture an image toolpath cuts.
    Canvas {
        /// The canvas's id: the number an older design saved, or the 26 characters a random id
        /// writes as (#1017's stage 4 makes canvas ids random).
        canvas: RoutingCanvasId,
    },
}

/// A canvas's id, as the commands take it: the number an older design saved, or the 26 characters
/// a random id writes as (#1017's stage 4 makes canvas ids random). The model's `CanvasId`
/// repeated here the way this module repeats the model's other types: untagged, so a number reads
/// as the number the field has always held and the characters as the characters.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(untagged)]
pub enum RoutingCanvasId {
    /// The number an older design saved.
    Numbered(u64),
    /// A random id's 26 characters.
    Text(String),
}

/// Parameters for `routing.toolpath.profile`: a profile toolpath, created or updated. Every
/// field optional: `id` picks the toolpath to update (absent: create), `tool` and `sources` are
/// required on create and keep their values on update when absent, and the kind's fields write
/// only the ones given. A field the command does not know is refused.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathProfileParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Profile N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. A profile cuts `profiles` sources.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Cut depth, mm, more than 0 (to the bottom of the material for a cut-out). The tool's pass
    /// depth splits it into passes: a toolpath may not ask for more than 1,000.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// Which side of the region the cut is on.
    #[serde(default)]
    pub side: Option<RoutingSide>,
    /// Which way round the cut the tool travels.
    #[serde(default)]
    pub direction: Option<RoutingDirection>,
    /// Material left on the part, mm; negative cuts into it; at most 1,000 mm in size.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub allowance: Option<f64>,
    /// Ramp-in angle along the path, degrees; 0: plunge, or 0.5 to 90: a ramp. A ramp too shallow
    /// to reach the depth is refused when the toolpath computes.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub ramp_angle_deg: Option<f64>,
    /// Holding tabs per closed loop (0: none), when `tab_spacing` is 0.
    #[serde(default)]
    pub tabs: Option<u32>,
    /// One tab every this far along each loop, mm (0: `tabs` per loop instead).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub tab_spacing: Option<f64>,
    /// The shape of a holding tab.
    #[serde(default)]
    pub tab_shape: Option<RoutingTabShape>,
    /// Move each tab, where there is room, onto a straight stretch of the cut, off corners and
    /// curves.
    #[serde(default)]
    pub tab_avoid_corners: Option<bool>,
    /// Tab length along the cut (the material left), mm, more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub tab_length: Option<f64>,
    /// Tab thickness (height left above the bottom of the cut), mm, more than 0 and less than
    /// the depth.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub tab_thickness: Option<f64>,
    /// Material left on the wall by the passes down, then cut away by one last pass at full
    /// depth, mm, 0 or more; inside and outside only, and less than the tool's radius.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub final_pass: Option<f64>,
    /// How the depth is split into passes; absent on create: by the tool's pass depth.
    #[serde(default)]
    pub passes: Option<RoutingPasses>,
    /// For `passes` count: how many equal passes, 1 or more.
    #[serde(default)]
    pub pass_count: Option<u32>,
    /// For `passes` last: the last pass's thickness, mm, more than 0 and less than the depth.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub last_pass: Option<f64>,
    /// For `passes` each: each pass's depth from the start depth, mm, each deeper than the one
    /// before and none below the depth; a last pass at the depth is added when the list ends above
    /// it.
    #[serde(default)]
    pub pass_depths: Option<Vec<f64>>,
    /// The offset's flattening step, mm, more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
    /// Where on each closed outline the cut starts.
    #[serde(default)]
    pub start_at: Option<RoutingStartAt>,
    /// The places the cuts start at when `start_at` is `picked`, as `routing.toolpath.places` finds them.
    #[serde(default)]
    pub start_points: Option<Vec<RoutingCurvePoint>>,
    /// How the tool comes to the cut. A lead that would enter the part, or another shape's cut, is made shorter or left out, with a warning.
    #[serde(default)]
    pub lead: Option<RoutingLead>,
    /// A straight lead's length, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub lead_length: Option<f64>,
    /// A straight lead's angle to the cut, degrees.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub lead_angle_deg: Option<f64>,
    /// An arc lead's radius, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub lead_radius: Option<f64>,
    /// Leave the cut as it was come to.
    #[serde(default)]
    pub lead_out: Option<bool>,
    /// Go on past the start by this much before leaving, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub overcut: Option<f64>,
    /// Cut the last pass the other way round.
    #[serde(default)]
    pub final_pass_reversed: Option<bool>,
    /// Run on past outside corners, so they are left sharp, not rolled round.
    #[serde(default)]
    pub sharp_outside_corners: Option<bool>,
    /// A V-bit climbs into inside corners, so they come out sharp.
    #[serde(default)]
    pub sharp_inside_corners: Option<bool>,
    /// How the tool ramps down.
    #[serde(default)]
    pub ramp: Option<RoutingRampStyle>,
    /// Ramp down over this distance, mm, in place of the ramp's angle; 0: by the angle.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub ramp_distance: Option<f64>,
    /// Ramp down along the lead, not along the cut.
    #[serde(default)]
    pub ramp_on_lead: Option<bool>,
    /// Holding tabs placed by hand, as `routing.toolpath.places` finds them; given, they take the place of `tabs` and `tab_spacing`.
    #[serde(default)]
    pub tab_points: Option<Vec<RoutingCurvePoint>>,
    /// Where the cut is on an open line.
    #[serde(default)]
    pub open_side: Option<RoutingOpenSide>,
}

/// Parameters for `routing.toolpath.laser_profile`: a laser profile toolpath, created or updated.
/// The same create/update shape as `routing.toolpath.profile`; the tool must be a laser (the
/// command refuses any other kind), and the cut has no depth — the laser cuts through in one go,
/// its power, feed and passes coming off the tool, which this toolpath may set its own power and
/// feed over.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathLaserProfileParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Laser Profile N"; taken on update:
    /// must be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design laser's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. A laser profile cuts `profiles` sources, and `curves`
    /// sources whose lines close.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Which side of the region the cut is on.
    #[serde(default)]
    pub side: Option<RoutingSide>,
    /// Material left on the part, mm; negative cuts into it; at most 1,000 mm in size.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub allowance: Option<f64>,
    /// The order passes go in when a shape is cut more than once.
    #[serde(default)]
    pub order: Option<RoutingPassOrder>,
    /// Bridges per closed shape (0: none), when `bridge_spacing` is 0.
    #[serde(default)]
    pub bridges: Option<u32>,
    /// One bridge every this far along each shape, mm (0: `bridges` per shape instead).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub bridge_spacing: Option<f64>,
    /// Uncut length of each bridge, mm, more than 0 when bridges are on.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub bridge_length: Option<f64>,
    /// Move bridges, where there is room, onto straight stretches of the cut, off corners and
    /// curves.
    #[serde(default)]
    pub bridge_avoid_corners: Option<bool>,
    /// The offset's flattening step, mm, more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How the laser comes onto the cut from the waste beside it. A lead that would enter the
    /// part, or another shape's cut, is made shorter or left out, with a warning.
    #[serde(default)]
    pub lead: Option<RoutingLead>,
    /// A straight lead's length, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub lead_length: Option<f64>,
    /// A straight lead's angle to the cut, degrees.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub lead_angle_deg: Option<f64>,
    /// An arc lead's radius, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub lead_radius: Option<f64>,
    /// Leave the cut as it was come to.
    #[serde(default)]
    pub lead_out: Option<bool>,
    /// Go on past the start of the cut by this much before leaving, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub overcut: Option<f64>,
    /// This toolpath's power, percent (0: the tool's own).
    #[serde(default)]
    #[schemars(schema_with = "optional_override_percent_schema")]
    pub power_pct: Option<f64>,
    /// This toolpath's feed, mm/min (0: the tool's own).
    #[serde(default)]
    #[schemars(schema_with = "optional_override_feed_schema")]
    pub feed: Option<f64>,
    /// Lines filling each shape's inside (default none).
    #[serde(default)]
    pub fill: Option<RoutingLaserFill>,
    /// The fill's lines this far apart, mm (above 0; default 0.1).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub fill_spacing: Option<f64>,
    /// The fill's lines at this angle from X, degrees (default 0).
    #[serde(default)]
    pub fill_angle_deg: Option<f64>,
    /// The fill alone, the outline not cut (default false; needs a fill).
    #[serde(default)]
    pub fill_only: Option<bool>,
    /// The head runs on this far, the laser off, before and after each fill line, mm (default 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub overscan: Option<f64>,
    /// How many times the whole toolpath is gone over, 1 to 100 (default 1).
    #[serde(default)]
    pub repeats: Option<u32>,
    /// Where each closed cut starts: `outline` (default) or a corner or the middle of a side of
    /// its box (`bottom`, `left`, `top_right`, …); `nearest` and `picked` are refused.
    #[serde(default)]
    pub start_at: Option<RoutingStartAt>,
}

/// Parameters for `routing.toolpath.pocket`: a pocket toolpath, created or updated. The same
/// create/update shape as `routing.toolpath.profile`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathPocketParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Pocket N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. A pocket cuts `profiles` sources.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Cut depth, mm, more than 0. The tool's pass depth splits it into passes: a toolpath may
    /// not ask for more than 1,000.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// How the floor is cleared.
    #[serde(default)]
    pub style: Option<RoutingPocketStyle>,
    /// Which way round its loops and walls the tool travels; a raster's lines run both ways.
    /// Absent on create: climb.
    #[serde(default)]
    pub direction: Option<RoutingDirection>,
    /// The raster's angle, degrees.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub raster_angle_deg: Option<f64>,
    /// Material left on the walls, mm; negative cuts into them; at most 1,000 mm in size.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub allowance: Option<f64>,
    /// Ramp-in angle along the path, degrees; 0: plunge, or 0.5 to 90: a ramp. A ramp too shallow
    /// to reach the depth is refused when the toolpath computes.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub ramp_angle_deg: Option<f64>,
    /// Material left on the walls by the clearing, then cut away by one last lap of each wall
    /// at full depth, mm, 0 or more; less than the tool's radius.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub final_pass: Option<f64>,
    /// How the depth is split into passes; absent on create: by the tool's pass depth.
    #[serde(default)]
    pub passes: Option<RoutingPasses>,
    /// For `passes` count: how many equal passes, 1 or more.
    #[serde(default)]
    pub pass_count: Option<u32>,
    /// For `passes` last: the last pass's thickness, mm, more than 0 and less than the depth.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub last_pass: Option<f64>,
    /// For `passes` each: each pass's depth from the start depth, mm, each deeper than the one
    /// before and none below the depth; a last pass at the depth is added when the list ends above
    /// it.
    #[serde(default)]
    pub pass_depths: Option<Vec<f64>>,
    /// The offset's flattening step, mm, more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// Smaller tools that clear, in turn, what the one before could not reach: design tools' ids, names or numbers on the job's machine; an empty list: none. Each is its own operation with its tool change. Kept for pockets saved with them: a new pocket cuts with one tool, and a finishing pocket (`rest_from`) after it cuts what it leaves.
    #[serde(default)]
    pub more_tools: Option<Vec<String>>,
    /// A finishing pocket: the earlier pocket of the job it finishes, by id or name; null: an
    /// ordinary pocket again, which needs `sources`. It cuts that pocket's shapes to its depth, with
    /// its own tool, and only what that pocket's tools could not reach (corners, narrow places) and
    /// the material they left on the walls, to this pocket's `allowance`; never the floor. It takes
    /// no `sources`, `material_side` or `copies` and reads no `depth` or `start_depth`: all are that
    /// pocket's. Saved by the pocket's id, so a rename keeps it.
    #[serde(default)]
    #[schemars(schema_with = "optional_toolpath_key_schema")]
    pub rest_from: Option<serde_json::Value>,
    /// When a raster goes round the edge.
    #[serde(default)]
    pub edge_pass: Option<RoutingEdgePass>,
    /// Ramp down over this distance, mm, in place of the ramp's angle; 0: by the angle.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub ramp_distance: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// Parameters for `routing.toolpath.texture`: a texture toolpath, created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathTextureParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Texture N"; taken on update: must be
    /// no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The round-nosed bit it cuts with: a design tool's id, name or number on the job's machine.
    /// Required on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// The closed shapes it covers, by persistent reference. Required on create (at least one);
    /// absent on update: the toolpath keeps its sources.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2. Absent on create: 1; on
    /// update: kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// The deepest any scoop goes below the top, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// A scoop's length, mm: above 0, at most 1,000.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub length: Option<f64>,
    /// Between the rows, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub spacing: Option<f64>,
    /// How much each scoop varies, 0 to 1: its length and place either way, its depth only
    /// shallower.
    #[serde(default)]
    #[schemars(schema_with = "optional_spread_schema")]
    pub spread: Option<f64>,
    /// The strokes' direction, degrees anticlockwise from +X.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub angle_deg: Option<f64>,
    /// Another seed, another pattern from the same settings.
    #[serde(default)]
    pub seed: Option<u32>,
    /// The shapes' flattening step, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
}

/// Whether short strokes cross a sketch carving's lines.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingSketchHatch {
    /// The strokes along the lines only.
    None,
    /// Short strokes across the lines too, for shading.
    Across,
}

/// Parameters for `routing.toolpath.sketch_carve`: a sketch carving toolpath, created or updated,
/// as `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathSketchCarveParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Sketch carving N"; taken on update:
    /// must be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The V-bit it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// The curves it carves along, open or closed, by persistent reference. Required on create (at
    /// least one); absent on update: the toolpath keeps its sources.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2. Absent on create: 1; on
    /// update: kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// The deepest a stroke goes below the top, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// A stroke's length, mm: above 0, at most 1,000.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub length: Option<f64>,
    /// How far along the line each stroke starts from the last, mm: at most the length.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub spacing: Option<f64>,
    /// How far a stroke may stray either side of the line, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub wander: Option<f64>,
    /// Layers of strokes over each line, each with its own randomness: 1 to 5.
    #[serde(default)]
    pub layers: Option<u32>,
    /// Short strokes across the lines, or none.
    #[serde(default)]
    pub hatch: Option<RoutingSketchHatch>,
    /// A hatch stroke's length, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub hatch_length: Option<f64>,
    /// How far apart the hatch strokes are along the line, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub hatch_spacing: Option<f64>,
    /// The hatch strokes' angle to the line, degrees: above 0, below 180.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub hatch_angle_deg: Option<f64>,
    /// How much each stroke varies, 0 to 1: its length and place either way, its depth only
    /// shallower.
    #[serde(default)]
    #[schemars(schema_with = "optional_spread_schema")]
    pub spread: Option<f64>,
    /// Another seed, another pattern from the same settings.
    #[serde(default)]
    pub seed: Option<u32>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order the lines are carved in.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// Parameters for `routing.toolpath.straight_inlay`: a straight-sided inlay toolpath, created or
/// updated: a pocket and its plug, both pocketed with a flat end mill. The pocket's own fields, as
/// `routing.toolpath.pocket` takes them, but for the allowance, which a straight inlay leaves at 0.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathStraightInlayParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Straight inlay N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The flat end mill it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. A straight inlay cuts `profiles` sources.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// The pocket's depth, mm, more than 0. The tool's pass depth splits it into passes: a toolpath may
    /// not ask for more than 1,000.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// How the floor is cleared.
    #[serde(default)]
    pub style: Option<RoutingPocketStyle>,
    /// Which way round its loops and walls the tool travels; a raster's lines run both ways.
    /// Absent on create: climb.
    #[serde(default)]
    pub direction: Option<RoutingDirection>,
    /// The raster's angle, degrees.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub raster_angle_deg: Option<f64>,
    /// Ramp-in angle along the path, degrees; 0: plunge, or 0.5 to 90: a ramp. A ramp too shallow
    /// to reach the depth is refused when the toolpath computes.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub ramp_angle_deg: Option<f64>,
    /// Material left on the walls by the clearing, then cut away by one last lap of each wall
    /// at full depth, mm, 0 or more; less than the tool's radius.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub final_pass: Option<f64>,
    /// How the depth is split into passes; absent on create: by the tool's pass depth.
    #[serde(default)]
    pub passes: Option<RoutingPasses>,
    /// For `passes` count: how many equal passes, 1 or more.
    #[serde(default)]
    pub pass_count: Option<u32>,
    /// For `passes` last: the last pass's thickness, mm, more than 0 and less than the depth.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub last_pass: Option<f64>,
    /// For `passes` each: each pass's depth from the start depth, mm, each deeper than the one
    /// before and none below the depth; a last pass at the depth is added when the list ends above
    /// it.
    #[serde(default)]
    pub pass_depths: Option<Vec<f64>>,
    /// The offset's flattening step, mm, more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// Smaller flat end mills that clear, in turn, what the one before could not reach: design tools' ids, names or numbers on the job's machine; an empty list: none. Each is its own operation with its tool change.
    #[serde(default)]
    pub more_tools: Option<Vec<String>>,
    /// When a raster goes round the edge.
    #[serde(default)]
    pub edge_pass: Option<RoutingEdgePass>,
    /// Ramp down over this distance, mm, in place of the ramp's angle; 0: by the angle.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub ramp_distance: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
    /// The gap between the plug and the pocket's walls, on each side, mm, 0 or more.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub clearance: Option<f64>,
    /// How tall the plug stands, mm: how deep its background is cleared. At least the pocket's
    /// depth.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub plug_height: Option<f64>,
    /// The block around the plug, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub margin: Option<f64>,
    /// The plug's background runs out to the edges of the job's material in place of the margin
    /// (default false): the plug is cut on its own sheet, so not with `part` both, and the
    /// material needs a size of its own.
    #[serde(default)]
    pub plug_to_edge: Option<bool>,
    /// Which part it cuts: both (the plug beside the pocket), the pocket (female) or the plug
    /// (male).
    #[serde(default)]
    pub part: Option<RoutingInlayPart>,
}

/// Parameters for `routing.toolpath.drill`: a drilling toolpath created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathDrillParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Drilling N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. Drilling cuts the circles its sources pick (a `profiles` source with no loops: every circle of the sketch).
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Depth of each hole below the top, mm, more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// Depth of each peck, mm, 0 or more (0: drill in one go). A hole may not ask for more than 1,000 pecks.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub peck: Option<f64>,
    /// After each peck: true lifts clear of the hole, false lifts `retract_gap` to break the chip.
    #[serde(default)]
    pub full_retract: Option<bool>,
    /// The short retract's lift, and the gap above the last peck the tool comes back down to
    /// quickly, mm: above 0, at most 10 (default 0.5).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub retract_gap: Option<f64>,
    /// Pause at the bottom of each hole, seconds.
    #[serde(default)]
    #[schemars(schema_with = "optional_seconds_schema")]
    pub dwell_s: Option<f64>,
    /// Pause after every peck too, not only at the bottom (default false).
    #[serde(default)]
    pub dwell_each_peck: Option<bool>,
    /// Only circles at least this diameter, mm (0: no limit).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub min_diameter: Option<f64>,
    /// Only circles at most this diameter, mm (0: no limit).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub max_diameter: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// Parameters for `routing.toolpath.rounding`: a rounding toolpath created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape). It cuts the job's
/// material, so it takes no sources.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathRoundingParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Rounding N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The flat end mill it cuts with: a design tool's id, name or number on the job's machine.
    /// Required on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// The finished diameter, mm: at most the blank's side, which is what a create without it takes.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub diameter: Option<f64>,
    /// Where the stretch turned round starts, from the blank's lower X end, mm (a create: 10).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_x: Option<f64>,
    /// How long that stretch is, mm: at least the tool's diameter (a create: to 10 mm from the
    /// blank's other end).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub length: Option<f64>,
    /// Left on all round, mm, 0 or more.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub allowance: Option<f64>,
}

/// Parameters for `routing.toolpath.drill_bank`: a drill bank toolpath created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathDrillBankParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Drill Bank N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. The head drills the circles its sources pick (a `profiles` source with no loops: every circle of
    /// the sketch) that are its drills' size and stand in rows it fits; the others are left out, and
    /// counted in the warnings.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Depth of each hole below the top, mm, more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// Depth of each peck, mm, 0 or more (0: drill in one go). A hole may not ask for more than 1,000 pecks.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub peck: Option<f64>,
    /// After each peck: true lifts clear of the hole, false lifts `retract_gap` to break the chip.
    #[serde(default)]
    pub full_retract: Option<bool>,
    /// The short retract's lift, and the gap above the last peck the tool comes back down to
    /// quickly, mm: above 0, at most 10 (default 0.5).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub retract_gap: Option<f64>,
    /// Pause at the bottom of each hole, seconds.
    #[serde(default)]
    #[schemars(schema_with = "optional_seconds_schema")]
    pub dwell_s: Option<f64>,
    /// Pause after every peck too, not only at the bottom (default false).
    #[serde(default)]
    pub dwell_each_peck: Option<bool>,
    /// How many spindles the head has, 2 to 32; every one goes down at each plunge. A create without
    /// it takes the head of the job's machine.
    #[serde(default)]
    #[schemars(schema_with = "optional_spindles_schema")]
    pub spindles: Option<u32>,
    /// From one spindle to the next, mm, more than the drills' diameter.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub spacing: Option<f64>,
    /// Which way the other spindles stand from the first, as the machine sees them.
    #[serde(default)]
    pub direction: Option<RoutingHeadDirection>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order of the plunges.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// Parameters for `routing.toolpath.keyhole`: keyhole slots for hanging, created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathKeyholeParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Keyhole slot N"; taken on update:
    /// must be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The keyhole bit it cuts with: a design tool's id, name or number on the job's machine.
    /// Required on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. A slot starts at the centre of each circle its
    /// sources pick (a `profiles` source with no loops: every circle of the sketch).
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2. Absent on create: 1; on
    /// update: kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Depth of the slot's floor below the top, mm: more than the bit's head height, so a lip is left
    /// over the head.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// The slot's length, from the circle's centre to the far end's, mm: above 0, at most 1,000.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub length: Option<f64>,
    /// The slot's direction, degrees anticlockwise from +X (90: up).
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub angle_deg: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order the slots are cut in.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// Parameters for `routing.toolpath.thread_mill`: a thread milling toolpath created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathThreadMillParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Thread Milling N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. Thread milling cuts the circles its sources pick.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Thread pitch, mm, more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub pitch: Option<f64>,
    /// Length of thread down from the top, mm, more than 0. Its turns (length over pitch) times the radial passes may not pass 2,000.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub length: Option<f64>,
    /// True: a threaded hole (the circle is the hole); false: a threaded boss.
    #[serde(default)]
    pub internal: Option<bool>,
    /// True: a right-hand thread.
    #[serde(default)]
    pub right_hand: Option<bool>,
    /// Major diameter, mm (0: the circle's diameter).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub major_diameter: Option<f64>,
    /// Radial thread depth, mm (0: 0.6134 x pitch, ISO metric).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub thread_depth: Option<f64>,
    /// Radial passes to reach the full thread depth, 1 to 100.
    #[serde(default)]
    pub radial_passes: Option<u32>,
    /// How much looser the thread is cut, radially, mm (default 0): a hole's further out, a
    /// boss's further in.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub fit_allowance: Option<f64>,
    /// Climb (the default) or conventional; the thread's hand is kept either way.
    #[serde(default)]
    pub direction: Option<RoutingDirection>,
    /// The tool's thread points, one pitch apart, 1 to 100 (default 1): each turn cuts a band of
    /// that many.
    #[serde(default)]
    pub tool_points: Option<u32>,
    /// A hole's thread: bore the hole to the thread's minor diameter first (default false).
    #[serde(default)]
    pub clear_first: Option<bool>,
    /// Only circles at least this diameter, mm (0: no limit).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub min_diameter: Option<f64>,
    /// Only circles at most this diameter, mm (0: no limit).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub max_diameter: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// Parameters for `routing.toolpath.vcarve`: a V-carve toolpath created or updated, as
/// `routing.toolpath.profile` takes its own. The V-bit follows each shape's centre line, as deep
/// as the shape is wide, down to `max_depth`; deeper, the floor is flat.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathVcarveParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "V-carve N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The V-bit it carves with: a design tool's id, name or number on the job's machine; its
    /// angle is the carve's. Required on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it carves, by persistent reference: `profiles` sources (closed shapes). Required on
    /// create (at least one); absent on update: the toolpath keeps its sources.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// The deepest the V-bit goes, mm; where a shape is wider, its floor is flat at this depth.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub max_depth: Option<f64>,
    /// The flat end mill (or bull nose) that clears the floor where the carve is capped: a
    /// design tool's id, name or number on the job's machine; null: the V-bit alone (the floor
    /// left as the V-bit's ridges). Absent on update: the toolpath keeps its own.
    #[serde(default)]
    #[schemars(schema_with = "optional_tool_key_or_null_schema")]
    pub clear_tool: Option<serde_json::Value>,
    /// The clearing tool's step-over, 0.05..0.95 of its diameter.
    #[serde(default)]
    #[schemars(schema_with = "optional_fraction_schema")]
    pub stepover: Option<f64>,
    /// The clearing's depth per layer, mm; 0: the whole depth in one layer.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub stepdown: Option<f64>,
    /// The highest ridge the V-bit may leave on floor the clearing tool can't reach, mm; sets
    /// the spacing of the V-bit's extra floor passes. 0: no extra passes.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub floor_ridge: Option<f64>,
    /// Carry the carve on into each outside corner, rising to the top at its point, so the
    /// corners come out sharp (default false).
    #[serde(default)]
    pub sharpen_corners: Option<bool>,
    /// The clearing tool's entry: ramps down along each loop at this angle from horizontal,
    /// 0..45 degrees; 0 plunges.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub ramp_angle_deg: Option<f64>,
    /// The shapes' sampling step, mm, at least 0.01.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// More clearing tools, each for what the one before could not reach: design tools' ids, names or numbers on the job's machine; an empty list: none.
    #[serde(default)]
    pub more_clear_tools: Option<Vec<String>>,
    /// How the floor is cleared.
    #[serde(default)]
    pub clear_style: Option<RoutingPocketStyle>,
    /// The clearing raster's angle, degrees.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub clear_angle_deg: Option<f64>,
    /// Which way round the clearing goes.
    #[serde(default)]
    pub clear_direction: Option<RoutingDirection>,
    /// Ramp down over this distance, mm, in place of the ramp's angle; 0: by the angle.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub ramp_distance: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
    /// Where on each outline the clearing and the carving start.
    #[serde(default)]
    pub start_at: Option<RoutingStartAt>,
    /// The places to start at when `start_at` is `picked`, as `routing.toolpath.places` finds them.
    #[serde(default)]
    pub start_points: Option<Vec<RoutingCurvePoint>>,
}

/// Which part of a V-carve inlay a toolpath cuts.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingInlayPart {
    /// The pocket and the plug, the plug beside the pocket.
    Both,
    /// The pocket (female) alone.
    Female,
    /// The plug (male) alone: the shapes mirrored, carved from a block around them.
    Male,
}

/// Parameters for `routing.toolpath.inlay`: a V-carve inlay toolpath created or updated, as
/// `routing.toolpath.profile` takes its own. The pocket is the shapes V-carved; the plug is
/// their mirror image V-carved from a block, starting `start_depth` down, so it seats in the
/// pocket with a gap of `pocket_depth - start_depth` under it.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathInlayParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "V-carve inlay N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The V-bit it carves with: a design tool's id, name or number on the job's machine; its
    /// angle is the carve's. Required on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it carves, by persistent reference: `profiles` sources (closed shapes). Required on
    /// create (at least one); absent on update: the toolpath keeps its sources.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// The pocket's depth, mm; more than `start_depth`.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub pocket_depth: Option<f64>,
    /// How far below the surface the plug's carve starts, mm; less than `pocket_depth`.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// How far below its start the plug's carve goes, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub male_depth: Option<f64>,
    /// The block around the plug, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub margin: Option<f64>,
    /// The plug's background runs out to the edges of the job's material in place of the margin
    /// (default false): the plug is cut on its own sheet, so not with `part` both, and the
    /// material needs a size of its own.
    #[serde(default)]
    pub plug_to_edge: Option<bool>,
    /// Which part it cuts; a plug needs a `clear_tool` for its background.
    #[serde(default)]
    pub part: Option<RoutingInlayPart>,
    /// The flat end mill (or bull nose) that clears the floor where the carve is capped: a
    /// design tool's id, name or number on the job's machine; null: the V-bit alone (the floor
    /// left as the V-bit's ridges). Absent on update: the toolpath keeps its own.
    #[serde(default)]
    #[schemars(schema_with = "optional_tool_key_or_null_schema")]
    pub clear_tool: Option<serde_json::Value>,
    /// The clearing tool's step-over, 0.05..0.95 of its diameter.
    #[serde(default)]
    #[schemars(schema_with = "optional_fraction_schema")]
    pub stepover: Option<f64>,
    /// The clearing's depth per layer, mm; 0: the whole depth in one layer.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub stepdown: Option<f64>,
    /// The highest ridge the V-bit may leave on floor the clearing tool can't reach, mm; sets
    /// the spacing of the V-bit's extra floor passes. 0: no extra passes.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub floor_ridge: Option<f64>,
    /// Carry the carve on into each outside corner, rising to the top at its point, so the
    /// corners come out sharp (default false).
    #[serde(default)]
    pub sharpen_corners: Option<bool>,
    /// The clearing tool's entry: ramps down along each loop at this angle from horizontal,
    /// 0..45 degrees; 0 plunges.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub ramp_angle_deg: Option<f64>,
    /// The shapes' sampling step, mm, at least 0.01.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the pocket starts, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub pocket_start_depth: Option<f64>,
    /// More clearing tools, each for what the one before could not reach: design tools' ids, names or numbers on the job's machine; an empty list: none.
    #[serde(default)]
    pub more_clear_tools: Option<Vec<String>>,
    /// How the floor is cleared.
    #[serde(default)]
    pub clear_style: Option<RoutingPocketStyle>,
    /// The clearing raster's angle, degrees.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub clear_angle_deg: Option<f64>,
    /// Which way round the clearing goes.
    #[serde(default)]
    pub clear_direction: Option<RoutingDirection>,
    /// Ramp down over this distance, mm, in place of the ramp's angle; 0: by the angle.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub ramp_distance: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// A design tool's id, name or number as text, or null, optional: `clear_tool`'s schema.
fn optional_tool_key_or_null_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["string", "null"], "minLength": 1})
}

/// Parameters for `routing.toolpath.chamfer`: a chamfer toolpath created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathChamferParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Chamfer N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. A chamfer cuts `profiles` sources, with a V-bit.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Width of the chamfer across the top face, mm; more than the V-bit's tip radius.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub width: Option<f64>,
    /// What sizes the chamfer: its `width` (the default) or its `depth`.
    #[serde(default)]
    pub size_by: Option<RoutingChamferSize>,
    /// Depth of the chamfer, mm, when it is sized by its depth.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// How much deeper the cut goes along the same face, so the tip ends off the edge, mm, 0 to
    /// 50 (default 0); only with the line at the bevel's bottom.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub overcut: Option<f64>,
    /// Which end of the bevel the drawn line is at: `bottom` (the default: the bevel runs down to
    /// the line, an edge broken) or `top` (it starts at the line and runs down away from it).
    #[serde(default)]
    pub line_at: Option<RoutingChamferLine>,
    /// A ball nose's face angle from vertical, degrees, 1 to 89 (default 45); a V-bit's face is
    /// at half its own angle.
    #[serde(default)]
    pub angle_deg: Option<f64>,
    /// Outside: the edges of a part; inside: the edges of a hole or pocket.
    #[serde(default)]
    pub side: Option<RoutingSide>,
    /// Which way round the edge the tool travels.
    #[serde(default)]
    pub direction: Option<RoutingDirection>,
    /// The offset's flattening step, mm, at least 0.01.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// Parameters for `routing.toolpath.prism`: a prism toolpath created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathPrismParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Prism N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. A prism cuts `profiles` sources, with a V-bit.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Depth of the bevel at the shape's edge, mm (0: deep enough that the widest part of each shape peaks at the surface).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub height: Option<f64>,
    /// Which way round the shape the tool travels.
    #[serde(default)]
    pub direction: Option<RoutingDirection>,
    /// The offset's flattening step, mm, at least 0.01.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// Parameters for `routing.toolpath.quick_engrave`: a quick engrave toolpath created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathQuickEngraveParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Quick Engrave N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. Quick engrave follows every line its sources pick, and fills the closed shapes among them when asked.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Engraving depth, mm, more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// How closed shapes are filled.
    #[serde(default)]
    pub fill: Option<RoutingFill>,
    /// Fill line spacing as a fraction of the cut's width at depth, 0.05 to 1.
    #[serde(default)]
    #[schemars(schema_with = "optional_fraction_schema")]
    pub fill_stepover: Option<f64>,
    /// The raster fill's angle, degrees.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub raster_angle_deg: Option<f64>,
    /// How many times the tool goes over the whole pattern, each time at the same depth, 1 to 50
    /// (default 1).
    #[serde(default)]
    pub pass_count: Option<u32>,
    /// The cutter runs in a spring-loaded nose cone riding the top, standing `depth` out of it
    /// (default false); the toolpath says to set it so.
    #[serde(default)]
    pub nose_cone: Option<bool>,
    /// A spring-loaded diamond drag scratches the lines with the spindle off (default false):
    /// the tool is a V-bit whose tip diameter is the line's width; no fill, and `depth` is not
    /// read.
    #[serde(default)]
    pub diamond_drag: Option<bool>,
    /// How far the diamond drag's tip goes below the top, mm, 0.05 to 5 (default 0.5): the
    /// spring's pre-load.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub drag_pressure: Option<f64>,
    /// The fill's flattening step, mm, at least 0.01.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// Parameters for `routing.toolpath.fluting`: a fluting toolpath created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathFlutingParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Fluting N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: the toolpath keeps its tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts, by persistent reference. Required on create (at least one); absent on
    /// update: the toolpath keeps its sources. Fluting runs along the open lines its sources pick.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Flute depth, mm, more than 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// Which ends of each line ramp.
    #[serde(default)]
    pub ramp: Option<RoutingFluteRamp>,
    /// Length of each ramp, mm (0: half the line, a full taper).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub ramp_length: Option<f64>,
    /// Whether each ramp is given by `ramp_length` (the default) or as `ramp_pct` of its line.
    #[serde(default)]
    pub ramp_by: Option<RoutingRampBy>,
    /// Each ramp as this percentage of its line's own length, more than 0 and at most 100
    /// (default 25), when `ramp_by` is percent.
    #[serde(default)]
    pub ramp_pct: Option<f64>,
    /// Smooth (eased) ramps instead of straight ones.
    #[serde(default)]
    pub smooth: Option<bool>,
    /// The sampling step along each line, mm, at least 0.01.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order the shapes are cut in; a shape inside another is always cut before it.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}

/// How `routing.export_gcode` splits the toolpaths into files.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingExportSplit {
    /// A file for each toolpath, named after it.
    Toolpath,
    /// A file for each run of one tool in cutting order, named after the toolpaths in it.
    Tool,
    /// One file for the whole job, pausing at each tool change.
    Job,
}

/// Parameters for `routing.export_gcode`: the design's toolpaths as G-code files for the job's
/// machine. Nothing in the design changes.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ExportGcodeParams {
    /// Where to write: a path ending `.zip` writes one zip of the files, any other path is a
    /// folder (made when missing) the files are written into. A file already there is never
    /// replaced: the export is written as "<name> copy 1" beside it. Absent: nothing is written and the
    /// reply carries each file's text.
    #[serde(default)]
    pub path: Option<String>,
    /// The toolpaths to export, by id or name (at most 1,000), exported in cutting order. Absent:
    /// every toolpath.
    #[serde(default)]
    #[schemars(schema_with = "toolpath_keys_schema")]
    pub toolpaths: Option<Vec<serde_json::Value>>,
    /// How the toolpaths split into files. Absent: a file for each toolpath.
    #[serde(default)]
    pub files: Option<RoutingExportSplit>,
    /// Number the files in cutting order when there is more than one ("Sign - 1 Profile.nc").
    /// Absent: true. A single file for the job is never numbered.
    #[serde(default)]
    pub numbered: Option<bool>,
    /// The job's name: the single job file's name, and the start of each toolpath or tool file's
    /// ("<name> - 1 Profile.nc", its first 60 characters), so two designs' files never share a
    /// name. Absent: the design's name, or "Routing job" for a design with none.
    #[serde(default)]
    pub name: Option<String>,
    /// True: when any warning is serious, write nothing and answer `held` with the warnings, so
    /// they can be read first; call again without it to write. Absent: false.
    #[serde(default)]
    pub hold_serious: Option<bool>,
}

fn toolpath_keys_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Toolpath ids (whole numbers) or ids or names as strings.",
        "type": ["array", "null"],
        "items": {"type": ["integer", "string"], "minimum": 0},
        "minItems": 1,
        "maxItems": 1000
    })
}

/// One file `routing.export_gcode` made.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GcodeFile {
    /// The file's name, with the controller's extension.
    pub name: String,
    /// What it holds: its toolpaths' names, or the job's name.
    pub holds: String,
    /// The program's size, bytes.
    pub bytes: usize,
    /// The program, when no path was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gcode: Option<String>,
}

/// What `routing.export_gcode` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GcodeExport {
    /// Where the files were written, when a path was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Files of those names were already there and were kept: these are "<name> copy <this>".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy: Option<u32>,
    /// The files, in cutting order.
    pub files: Vec<GcodeFile>,
    /// What the job does that the tools or the material may not allow (cuts deeper than a tool
    /// reaches, into the bed, or off the material); also the first file's opening comments.
    pub warnings: Vec<String>,
    /// The warnings among them that someone should read before cutting: the cut may be wrong, or
    /// harm the tool, the machine or the part. The others are only worth knowing.
    pub serious: Vec<String>,
    /// With `hold_serious`: there are serious warnings, so nothing was written.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
}

/// Parameters for `routing.toolpath.rename`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathRenameParams {
    /// The toolpath: its id, or its id or name as a string.
    #[schemars(schema_with = "toolpath_key_schema")]
    pub toolpath: serde_json::Value,
    /// Its new name: no other toolpath's, in any case; at most 100 characters.
    pub name: String,
}

/// Parameters for `routing.toolpath.enable`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathEnableParams {
    /// The toolpath: its id, or its id or name as a string.
    #[schemars(schema_with = "toolpath_key_schema")]
    pub toolpath: serde_json::Value,
    /// True: the export takes it; false: the export leaves it out (it stays in the design).
    pub enabled: bool,
}

/// Parameters for `routing.toolpath.update_tools`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathUpdateToolsParams {
    /// The toolpath: its id, or its id or name as a string.
    #[schemars(schema_with = "toolpath_key_schema")]
    pub toolpath: serde_json::Value,
}

/// Parameters for `routing.toolpath.move`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathMoveParams {
    /// The toolpath: its id, or its id or name as a string.
    #[schemars(schema_with = "toolpath_key_schema")]
    pub toolpath: serde_json::Value,
    /// Its new place in the cutting order, from 0 (first) to the number of toolpaths less one.
    pub to: u32,
}

/// Parameters for `routing.toolpath.reorder`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathReorderParams {
    /// The toolpaths to move, by id or name: they move together, in the cutting order they had.
    #[schemars(schema_with = "toolpath_list_schema")]
    pub toolpaths: Vec<serde_json::Value>,
    /// The toolpath they go before, by id or name, not one of them; absent: the end of the order.
    #[serde(default)]
    #[schemars(schema_with = "optional_toolpath_key_schema")]
    pub before: Option<serde_json::Value>,
}

/// Parameters for `routing.toolpath.delete`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathDeleteParams {
    /// The toolpath: its id, or its id or name as a string.
    #[schemars(schema_with = "toolpath_key_schema")]
    pub toolpath: serde_json::Value,
}

/// Parameters for `routing.toolpath.duplicate`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathDuplicateParams {
    /// The toolpath to copy: its id, or its id or name as a string.
    #[schemars(schema_with = "toolpath_key_schema")]
    pub toolpath: serde_json::Value,
    /// The copy's name; absent: the next free name of its kind.
    pub name: Option<String>,
}

/// The job's toolpaths after a move or a delete.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolpathList {
    /// The toolpaths, in cutting order, as `routing.list` gives them.
    pub toolpaths: Vec<ToolpathEntry>,
}

/// The order merged toolpaths are cut in.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMergeOrder {
    /// One toolpath after another, in cutting order.
    Listed,
    /// The nearest piece next, whichever toolpath it is of; a piece still waits for those listed
    /// before it that cut in the same place.
    Shortest,
}

/// Toolpaths cut in one go.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MergeEntry {
    /// The merge's id.
    pub id: u64,
    /// Its name: its file's, with a file for each toolpath.
    pub name: String,
    /// Its toolpaths' ids, in cutting order.
    pub toolpaths: Vec<u64>,
    /// The order they are cut in.
    pub order: RoutingMergeOrder,
    /// Why they can't be cut in one go as they are now (another tool or side since); the export
    /// refuses them until that is put right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// Parameters for `routing.toolpath.merge`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathMergeParams {
    /// The merge to change, by its id or name; absent: a new one.
    #[serde(default)]
    #[schemars(schema_with = "optional_merge_key_schema")]
    pub id: Option<serde_json::Value>,
    /// Two toolpaths or more, by id or name: all of one tool, on one side, in no other merge.
    /// Absent with `id`: those it has.
    #[serde(default)]
    #[schemars(schema_with = "toolpath_keys_schema")]
    pub toolpaths: Option<Vec<serde_json::Value>>,
    /// The merge's name, no toolpath's or other merge's; absent: the one it has, or the next free
    /// "Merged".
    pub name: Option<String>,
    /// The order they are cut in; absent: the one it has, or `listed`.
    pub order: Option<RoutingMergeOrder>,
}

/// Parameters for `routing.toolpath.unmerge`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathUnmergeParams {
    /// The merge to take apart: its id or name.
    #[schemars(schema_with = "merge_key_schema")]
    pub merge: serde_json::Value,
}

/// What `routing.toolpath.merge` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolpathMerged {
    /// The merge.
    pub merge: MergeEntry,
    /// The job's toolpaths, in cutting order: the merged ones are together now.
    pub toolpaths: Vec<ToolpathEntry>,
}

/// Parameters for `routing.toolpath.regenerate`.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct RegenerateParams {
    /// The toolpath to regenerate: its id, or its id or name as a string. Absent: every toolpath
    /// that needs it.
    #[serde(default)]
    #[schemars(schema_with = "optional_toolpath_key_schema")]
    pub toolpath: Option<serde_json::Value>,
    /// Compute in place and adopt in the same call (scripts and tests). Absent: false, the work
    /// runs in the background and the next call adopts it.
    #[serde(default)]
    pub wait: Option<bool>,
    /// Stop the regeneration under way before its next toolpath; nothing it computed is adopted.
    #[serde(default)]
    pub cancel: Option<bool>,
    /// Compute only the toolpaths that are up to date but have no computed moves here, as in a
    /// design just opened: the design does not change. Absent: false.
    #[serde(default)]
    pub missing: Option<bool>,
}

fn optional_toolpath_key_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The toolpath's id (a whole number) or its id or name as a string.",
        "type": ["integer", "string", "null"],
        "minimum": 0
    })
}

/// `routing.toolpath.adopt` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RegenerateAdoptParams {}

/// One toolpath in `routing.toolpath.regenerate`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RegeneratedToolpath {
    /// Its id.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// Why it was skipped, discarded or failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// What `routing.toolpath.regenerate` did.
#[derive(Debug, Serialize, JsonSchema, Default)]
pub struct RegenerateResult {
    /// Toolpaths queued for computing now.
    pub queued: Vec<RegeneratedToolpath>,
    /// Toolpaths already up to date, their results kept.
    pub up_to_date: Vec<RegeneratedToolpath>,
    /// Toolpaths not computed, and why (a source needs attention).
    pub skipped: Vec<RegeneratedToolpath>,
    /// Toolpaths whose results were adopted: kept, their fingerprints written into the design.
    pub adopted: Vec<RegeneratedToolpath>,
    /// Results dropped because the toolpath's inputs changed while they were computed.
    pub discarded: Vec<RegeneratedToolpath>,
    /// Toolpaths whose computation failed, and why.
    pub failed: Vec<RegeneratedToolpath>,
    /// Whether a regeneration is still under way (the next call adopts it).
    pub running: bool,
    /// Whether the finished regeneration was cancelled (nothing of it adopted).
    pub cancelled: bool,
}

/// Parameters for `routing.toolpath.paths`: the toolpath to compute now.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathPathsParams {
    /// The toolpath to compute: its id (a whole number, or the id written as a string) or its
    /// name (any case). An id is matched before a name.
    #[schemars(schema_with = "toolpath_key_schema")]
    pub toolpath: serde_json::Value,
}

fn optional_merge_key_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The merge's id (a whole number) or its id or name as a string.",
        "type": ["integer", "string", "null"],
        "minimum": 0
    })
}

fn merge_key_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The merge's id (a whole number) or its id or name as a string.",
        "type": ["integer", "string"],
        "minimum": 0
    })
}

fn toolpath_list_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Toolpath ids (whole numbers) or ids or names as strings.",
        "type": "array",
        "items": {"type": ["integer", "string"], "minimum": 0},
        "minItems": 1,
        "maxItems": 1000
    })
}

fn toolpath_key_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The toolpath's id (a whole number) or its id or name as a string.",
        "type": ["integer", "string"],
        "minimum": 0
    })
}

/// The result of `routing.toolpath.profile` and `.pocket`: the toolpath as the design now holds
/// it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolpathSaved {
    /// The toolpath, as `routing.list` reports it: its id, name, kind as held, source count,
    /// state and why. A new toolpath is `never_computed`; an update keeps the state its sources
    /// and the fingerprint it was last computed from leave it.
    pub toolpath: ToolpathEntry,
}

/// One move of a computed pass: the point the tool centre goes to, and whether the machine runs
/// it as a rapid or as a cut at the feed rate.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ComputedMove {
    /// The point, `[x, y, z]` in the sketch's plane, mm, Z0 on the material's top face.
    pub to: [f64; 3],
    /// A rapid (the writer's G0, not a cut); false: a cutting move at the feed.
    pub rapid: bool,
}

/// One pass of a computed operation: its moves in order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ComputedPass {
    /// The moves, in order.
    pub moves: Vec<ComputedMove>,
}

/// One computed operation: a toolpath's operation as the G-code writer reads it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ComputedOp {
    /// The operation's name (the toolpath's name for the kinds computed so far).
    pub name: String,
    /// The tool it was cut with: its name as the design knows it, its kind, and its cutting
    /// diameter in mm.
    pub tool: String,
    pub tool_kind: RoutingToolKind,
    pub diameter: f64,
    /// The passes, in cutting order.
    pub passes: Vec<ComputedPass>,
    /// Pause at the bottom of each drilled hole, seconds (0 for the kinds computed so far).
    pub dwell_s: f64,
    /// The same pause after every peck too, not only at the bottom; left out when not.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dwell_each_peck: bool,
    /// What the operation could not do as asked, for the user and the G-code's comments.
    pub warnings: Vec<String>,
}

/// The result of `routing.toolpath.paths`: the toolpath's operations, computed now from its
/// sources as the design holds them, in the sketch's own coordinates (Z0 on the material's top
/// face; placement onto the machine's datum is the export's). Nothing is saved: the design is
/// unchanged by the call.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolpathPaths {
    /// The toolpath's id.
    pub toolpath: u64,
    /// The toolpath's name.
    pub name: String,
    /// The operations, in cutting order.
    pub ops: Vec<ComputedOp>,
    /// The deepest cut below Z0 across the operations, mm (every move counted, rapids included,
    /// as the estimate's is).
    pub deepest: f64,
    /// The total length of the feed moves across the operations, mm (within each pass, as the
    /// estimate's is).
    pub cut_length: f64,
    /// What the export would say about this toolpath: a cut deeper than the tool reaches, into the
    /// bed or off the material, past the machine's limits, and each operation's own.
    pub checks: Vec<String>,
    /// The checks among them that someone should read before cutting.
    pub serious: Vec<String>,
}

fn optional_finite_degrees_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Degrees, a finite number.",
        "type": ["number", "null"]
    })
}

/// Which way 3D finishing's raster lines run.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingRasterDir {
    /// Lines along X.
    X,
    /// Lines along Y.
    Y,
    /// Along X, then again along Y.
    Xy,
    /// Along lines at `raster_angle_deg`.
    Angle,
}

/// Parameters for `routing.toolpath.roughing_3d`: a 3D roughing toolpath created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape). It cuts one body:
/// contours down in levels of the tool's pass depth, leaving the allowance over the model.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathRoughing3dParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "3D Roughing N"; taken on update:
    /// must be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with: a design tool's id, name or number on the job's machine (an end
    /// mill, ball nose, bull nose or tapered ball nose). Its pass depth is the step-down and its
    /// step-over the step between rings. Required on create; absent on update: kept.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts: one `body` source, or one `canvas` source (the picture as a relief).
    /// Required on create; absent on update: kept.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Where the picture lies and how deep it carves, for a toolpath made from a canvas (its
    /// source a `canvas`); refused for one cut from a body. The fields given write over the
    /// toolpath's own (on create: a 100 mm wide picture at the origin, 3 mm deep).
    #[serde(default)]
    pub image: Option<RoutingImageRelief>,
    /// Material left over the model for finishing, mm (0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub allowance: Option<f64>,
    /// The ramp into each level, degrees from horizontal (0: plunge).
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub ramp_angle_deg: Option<f64>,
    /// Scale applied to the model in X, Y and Z, about its lowest corner (more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rate_schema")]
    pub scale: Option<f64>,
    /// Extra scale on Z only (more than 0): a flatter or deeper relief.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rate_schema")]
    pub z_scale: Option<f64>,
    /// How far below the material top the model's highest point sits, mm, before the Job
    /// Setup's model position.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub top_offset: Option<f64>,
    /// The sampling spacing, mm (0: from the model's size, the tool and the Job Setup's
    /// resolution).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub resolution: Option<f64>,
    /// Where the tool may go.
    #[serde(default)]
    pub boundary: Option<RoutingBoundary>,
    /// How far past the boundary, mm; negative: short of it.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub boundary_offset: Option<f64>,
    /// How the material is cleared.
    #[serde(default)]
    pub pattern: Option<RoutingRoughPattern>,
    /// The straight lines' angle, degrees.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub raster_angle_deg: Option<f64>,
    /// When a raster goes round each level's edge.
    #[serde(default)]
    pub edge_pass: Option<RoutingEdgePass>,
    /// Down everywhere together, or one area at a time.
    #[serde(default)]
    pub depth_order: Option<RoutingDepthOrder>,
}

/// Parameters for `routing.toolpath.finishing_3d`: a 3D finishing toolpath created or updated,
/// the same create-or-update shape. Raster lines with the tool's tip on the model, leaving the
/// allowance.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathFinishing3dParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "3D Finishing N"; taken on update:
    /// must be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The tool it cuts with, usually a ball nose: its step-over is the line spacing. Required
    /// on create; absent on update: kept.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts: one `body` source, or one `canvas` source (the picture as a relief).
    /// Required on create; absent on update: kept.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// Where the picture lies and how deep it carves, for a toolpath made from a canvas (its
    /// source a `canvas`); refused for one cut from a body. The fields given write over the
    /// toolpath's own (on create: a 100 mm wide picture at the origin, 3 mm deep).
    #[serde(default)]
    pub image: Option<RoutingImageRelief>,
    /// Which way the lines run.
    #[serde(default)]
    pub direction: Option<RoutingRasterDir>,
    /// Material left on the model, mm (0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub allowance: Option<f64>,
    /// How far the path may stray from the sampled surface when points are merged, mm (0 or
    /// more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub tolerance: Option<f64>,
    /// Scale applied to the model in X, Y and Z, about its lowest corner (more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rate_schema")]
    pub scale: Option<f64>,
    /// Extra scale on Z only (more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_rate_schema")]
    pub z_scale: Option<f64>,
    /// How far below the material top the model's highest point sits, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub top_offset: Option<f64>,
    /// The sampling spacing, mm (0: automatic).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub resolution: Option<f64>,
    /// Where the tool may go.
    #[serde(default)]
    pub boundary: Option<RoutingBoundary>,
    /// How far past the boundary, mm; negative: short of it.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub boundary_offset: Option<f64>,
    /// How the model is gone over.
    #[serde(default)]
    pub pattern: Option<RoutingFinishPattern>,
    /// The lines' angle, degrees, when `direction` is `angle`.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub raster_angle_deg: Option<f64>,
    /// Which way round an offset's loops go.
    #[serde(default)]
    pub cut_direction: Option<RoutingDirection>,
    /// Lift between an offset's loops, not step across.
    #[serde(default)]
    pub retract: Option<bool>,
    /// Finer tools that go, in turn, over the detail the one before could not reach: design tools' ids, names or numbers on the job's machine; an empty list: none.
    #[serde(default)]
    pub more_tools: Option<Vec<String>>,
    /// The least material left standing that a finer tool goes back for, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub least_detail: Option<f64>,
    /// How far past that detail it goes, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub rest_offset: Option<f64>,
}

/// Where a picture lies on the stock, as a 3D toolpath made from a canvas reads it: its
/// lower-left corner and width (the height follows the picture's proportions), and how deep
/// black carves below white. Each field absent keeps the toolpath's own.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct RoutingImageRelief {
    /// The picture's width on the stock, mm (more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub width: Option<f64>,
    /// Its lower-left corner's X on the stock, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub x: Option<f64>,
    /// Its lower-left corner's Y on the stock, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub y: Option<f64>,
    /// Swap black and white: white carves deepest.
    #[serde(default)]
    pub invert: Option<bool>,
    /// How far black sits below white, mm (more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
}

/// Which way Photo V-carve's grooves run.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingLineDir {
    /// Grooves along X.
    X,
    /// Grooves along Y.
    Y,
    /// Grooves at `line_angle_deg` from X.
    Angle,
    /// Grooves alongside a drawn line: give its `curves` as sources beside the canvas.
    Follow,
}

/// Parameters for `routing.toolpath.photo_vcarve`: a Photo V-carve toolpath created or updated,
/// the same create-or-update shape as `routing.toolpath.profile`. Raster grooves cut with a V-bit
/// across a canvas's picture, each as deep (so as wide and as dark) as the picture is dark there.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathPhotoVcarveParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Photo V-carve N"; taken on update:
    /// must be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The V-bit it cuts with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: kept.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts: one `canvas` source. Required on create; absent on update: kept.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// The picture's width on the stock, mm (more than 0); the height follows its proportions.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub width: Option<f64>,
    /// The picture's lower-left corner's X on the stock, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub x: Option<f64>,
    /// The picture's lower-left corner's Y on the stock, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub y: Option<f64>,
    /// Swap black and white.
    #[serde(default)]
    pub invert: Option<bool>,
    /// The distance between grooves, mm (more than 0).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub line_spacing: Option<f64>,
    /// The depth for black, mm (0: where neighbouring grooves just meet).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub max_depth: Option<f64>,
    /// The depth for white, mm (0: no cut at white; at most the black depth).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub min_depth: Option<f64>,
    /// Which way the grooves run.
    #[serde(default)]
    pub direction: Option<RoutingLineDir>,
    /// The grooves' angle from X, degrees, counter-clockwise, with `direction` `angle` (default 0).
    #[serde(default)]
    pub line_angle_deg: Option<f64>,
    /// A second set of grooves at 90 degrees to the first (default false; not with `follow`).
    #[serde(default)]
    pub cross_hatch: Option<bool>,
    /// The tool lifts over white stretches at least this long, mm (0 or more).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub lift_length: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
}

/// How a laser picture's shades are burned.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingPictureShading {
    /// The power follows the shade.
    Grayscale,
    /// Dots at one power, scattered: the closer, the darker.
    Dots,
    /// Dots at one power in a regular pattern.
    Pattern,
}

/// Parameters for `routing.toolpath.laser_picture`: a laser picture toolpath created or updated, the
/// same create-or-update shape as `routing.toolpath.profile`. A canvas's picture burned by a laser,
/// line by line.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathLaserPictureParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Laser Picture N"; taken on update:
    /// must be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The laser it burns with: a design tool's id, name or number on the job's machine. Required
    /// on create; absent on update: kept.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts: one `canvas` source. Required on create; absent on update: kept.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2 (side 2 is drawn as seen
    /// from above with side 1 up, and turned over to be cut). Absent on create: 1; on update:
    /// kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// The picture's width on the stock, mm (more than 0); the height follows its proportions.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub width: Option<f64>,
    /// The picture's lower-left corner's X on the stock, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub x: Option<f64>,
    /// The picture's lower-left corner's Y on the stock, mm.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_mm_schema")]
    pub y: Option<f64>,
    /// Swap black and white.
    #[serde(default)]
    pub invert: Option<bool>,
    /// The distance between lines, and the size of a dot, mm (at least 0.02; default 0.1).
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub line_spacing: Option<f64>,
    /// The lines' angle from X, degrees, counter-clockwise (default 0).
    #[serde(default)]
    pub line_angle_deg: Option<f64>,
    /// How shades are burned (default `grayscale`).
    #[serde(default)]
    pub shading: Option<RoutingPictureShading>,
    /// The power for black, and for every dot, percent (0: the tool's own).
    #[serde(default)]
    #[schemars(schema_with = "optional_override_percent_schema")]
    pub power_pct: Option<f64>,
    /// The power for the lightest shade that burns, percent, with `grayscale` (default 0; at most
    /// the power for black).
    #[serde(default)]
    #[schemars(schema_with = "optional_override_percent_schema")]
    pub min_power_pct: Option<f64>,
    /// The feed, mm/min (0: the tool's own).
    #[serde(default)]
    pub feed: Option<f64>,
    /// The head runs on this far, the laser off, before and after each stretch, mm (at most 100;
    /// default 2).
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub overscan: Option<f64>,
    /// Burn every other line running back (default true).
    #[serde(default)]
    pub both_ways: Option<bool>,
    /// Cross long runs of white at full speed (default true).
    #[serde(default)]
    pub skip_white: Option<bool>,
}

/// Which side of its rail a moulding's section runs to.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMouldingSide {
    /// Outside a closed rail; right of an open one as drawn.
    Outside,
    /// Inside a closed rail; left of an open one.
    Inside,
}

/// Parameters for `routing.toolpath.moulding`: a moulding created or updated, as
/// `routing.toolpath.profile` takes its own (the same create-or-update shape). A cross-section
/// drawn in a sketch of its own is swept along the rails, the sketch lines picked as `sources`,
/// and the surface it makes is roughed and finished.
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathMouldingParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Molding N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The finishing tool: a ball nose or tapered ball nose, a design tool's id, name or number on
    /// the job's machine. Required on create; absent on update: kept.
    #[serde(default)]
    pub tool: Option<String>,
    /// The roughing tool, an end mill or ball nose; null: no roughing. Absent on create: none; on
    /// update: kept.
    #[serde(default)]
    pub rough_tool: Option<String>,
    /// The rails: `profiles` sources (closed shapes) and `curves` sources (open lines). Required on
    /// create; absent on update: kept.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts: only 1, for a moulding. Absent: 1.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// The sketch feature holding the section, by its id: one open line, x away from the rail and
    /// y up, its top the material's top. Required before the toolpath can be computed.
    #[serde(default)]
    pub section_sketch: Option<u64>,
    /// Which side of the rail the section runs to. Absent on create: outside.
    #[serde(default)]
    pub side: Option<RoutingMouldingSide>,
    /// The finishing passes' spacing, a fraction of the finishing tool's diameter. Absent on
    /// create: 0.1.
    #[serde(default)]
    #[schemars(schema_with = "optional_fraction_schema")]
    pub stepover: Option<f64>,
    /// Left on the surface by the roughing for the finish, mm. Absent on create: 0.3.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub allowance: Option<f64>,
    /// The surface's sampling, mm (0: chosen from the tool and the size). Absent on create: 0.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub resolution: Option<f64>,
    /// How finely the rails' curves are followed, mm. Absent on create: 0.15.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub step: Option<f64>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
}

/// Parameters for `routing.toolpath.drag_knife`: a drag knife's cut along picked curves, created
/// or updated, as `routing.toolpath.profile` takes its own (the same create-or-update shape).
#[derive(Debug, Deserialize, JsonSchema, Default)]
#[schemars(deny_unknown_fields)]
pub struct ToolpathDragKnifeParams {
    /// The toolpath to update, by its id. Absent: a new toolpath is created.
    #[serde(default)]
    pub id: Option<u64>,
    /// The toolpath's name. Absent on create: the next free "Drag knife N"; taken on update: must
    /// be no other toolpath's.
    #[serde(default)]
    pub name: Option<String>,
    /// The drag knife it cuts with: a design tool's id, name or number on the job's machine.
    /// Required on create; absent on update: kept.
    #[serde(default)]
    pub tool: Option<String>,
    /// What it cuts: `curves` or `profiles` sources, open and closed. Required on create; absent
    /// on update: kept.
    #[serde(default)]
    pub sources: Option<Vec<RoutingSourceRef>>,
    /// The face of the material it cuts on a double-sided job: 1 or 2. Absent on create: 1; on
    /// update: kept.
    #[serde(default)]
    #[schemars(schema_with = "optional_side_schema")]
    pub material_side: Option<u8>,
    /// The copies the toolpath cuts of itself, in a grid. A create without it cuts one; an update
    /// without it keeps what the toolpath has.
    #[serde(default)]
    pub copies: Option<RoutingCopiesParams>,
    /// How far the blade goes in, mm. Absent on create: 0.3.
    #[serde(default)]
    #[schemars(schema_with = "optional_positive_mm_schema")]
    pub depth: Option<f64>,
    /// A turn sharper than this many degrees swivels the blade in place: 0 up to 180. Absent on
    /// create: 30.
    #[serde(default)]
    #[schemars(schema_with = "optional_finite_degrees_schema")]
    pub swivel_angle_deg: Option<f64>,
    /// How far a closed curve is cut past its start, mm: at least the blade offset. Absent on
    /// create: 1.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub overcut: Option<f64>,
    /// How many times each curve is cut, at the same depth, lifting between: 1 to 10. Absent on
    /// create: 1.
    #[serde(default)]
    pub passes: Option<u32>,
    /// How far below the material's top the cut starts, mm: its depths are measured from there.
    #[serde(default)]
    #[schemars(schema_with = "optional_nonnegative_mm_schema")]
    pub start_depth: Option<f64>,
    /// The order the curves are cut in.
    #[serde(default)]
    pub order: Option<RoutingCutOrder>,
}
