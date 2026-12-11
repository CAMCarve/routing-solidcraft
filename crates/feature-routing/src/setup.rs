//! The Job Setup (the material and where the machine's zero is on it) and the Machine Setup
//! (how the program moves over the material and how it is written), as the design keeps them.
//!
//! Ported from `CAMCarve/carvepath` `crates/engine/src/setup.rs` at `78e6a0c`.
//!
//! | Rust                  | Upstream                    |
//! |-----------------------|-----------------------------|
//! | [`Datum`]             | `Datum`                     |
//! | [`ZZero`]             | `ZZero`                     |
//! | [`JobType`]           | `JobType`                   |
//! | [`Flip`]              | `Flip`                      |
//! | [`JobUnits`]          | `JobUnits`                  |
//! | [`Resolution`]        | `Resolution`                |
//! | [`Side`]              | `Side` (double-sided)       |
//! | [`JobSetup`]          | `JobSetup`                  |
//! | [`Units`]             | `Units`                     |
//! | [`ToolChange`]        | `ToolChange`                |
//! | [`SpindleStart`]      | `SpindleStart`              |
//! | [`ModelPosition`]     | `ModelPosition`             |
//! | [`Dialect`]           | `Dialect`                   |
//! | [`MachineSetup`]      | `MachineSetup`              |
//! | [`Setup`]             | `Setup`                     |
//!
//! Deviations: upstream's `[f64; 2]` points are [`Vec2`]s. [`Setup`] has no `laser` field (the
//! laser's output settings are phase 8, decision D4); a design saved with one reads with the
//! field defaulted when phase 8 adds it. [`Dialect`] carries [`Dialect::has_m6`], the one fact
//! [`MachineSetup::check`] needs of the controller's G-code; the spelling of each dialect's G-code
//! (`syntax()`, `Syntax`, `Post`) is the writer's, P2.3. The legacy
//! `spindle_delay` migration lives on as [`MachineSetup::spindle_start`]'s rule, not as a key: a
//! setup without the choice waits when a wait was set, else pauses.
//!
//! Upstream's `JobSetup::flipped` (the side-2 point mirror) is not here: mirroring a point is
//! coordinate maths, which app crates hold none of (`cargo xtask app-geometry`; the inventory tags
//! it M). It lands in solidcore with the first compute that needs it — upstream's `place_side`
//! (P4.3) — as `origin` and `z_shift_for` stay here as the setup's own interpretation of where
//! the zero is and which face Z0 is on.

use crate::{RoutingError, err};
use cad_values::Vec2;
use serde::{Deserialize, Serialize};

/// Which corner or point of the material X0 Y0 is measured from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Datum {
    #[default]
    LowerLeft,
    LowerRight,
    UpperLeft,
    UpperRight,
    Center,
}

/// Where Z0 is: the top of the material, or the machine bed (the material's underside).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ZZero {
    #[default]
    Surface,
    Bed,
}

/// Cut from one side, or from both with the material turned over in between.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobType {
    #[default]
    SingleSided,
    DoubleSided,
}

/// How the material is turned over for side 2: about its X axis (end over end: Y mirrors) or
/// about its Y axis (side over side: X mirrors).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Flip {
    #[default]
    EndOverEnd,
    SideOverSide,
}

/// The units the job's lengths are read in. The document stores millimetres; inches are a
/// display choice of the Job Setup (plan §5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobUnits {
    #[default]
    Mm,
    In,
}

impl JobUnits {
    /// mm in one of these units.
    pub fn mm(self) -> f64 {
        match self {
            JobUnits::Mm => 1.0,
            JobUnits::In => 25.4,
        }
    }
}

/// How finely 3D toolpaths sample their model, unless a toolpath sets its own spacing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    #[default]
    Standard,
    High,
    VeryHigh,
}

impl Resolution {
    /// Samples across the model, relative to Standard's.
    pub fn detail(self) -> f64 {
        match self {
            Resolution::Standard => 1.0,
            Resolution::High => 1.6,
            Resolution::VeryHigh => 2.5,
        }
    }
}

/// Which face of the material a toolpath cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    One,
    Two,
}

/// The material and where the machine's zero is on it.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct JobSetup {
    pub job_type: JobType,
    pub units: JobUnits,
    /// Material size along X and Y, and its thickness, mm.
    pub width: f64,
    pub height: f64,
    pub thickness: f64,
    /// The material's lower-left corner in the design, mm.
    pub x: f64,
    pub y: f64,
    pub datum: Datum,
    /// Whether X0 Y0 is moved from the datum point by the offset.
    pub use_offset: bool,
    /// X0 Y0 is this far from the datum point, mm.
    pub offset_x: f64,
    pub offset_y: f64,
    pub z_zero: ZZero,
    /// Double-sided: Z0 is on the same face of the material for both sides (side 1's), rather
    /// than on whichever face is up.
    pub zero_same_side: bool,
    /// Double-sided: how the material is turned over.
    pub flip: Flip,
    pub resolution: Resolution,
    /// Where a 3D model sits in the material's thickness, and its gap, mm. `None` (designs from
    /// before Job Setup held them): the Machine Setup's, else the gap above, 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_position: Option<ModelPosition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_gap: Option<f64>,
}

impl Default for JobSetup {
    fn default() -> Self {
        JobSetup {
            job_type: JobType::SingleSided,
            units: JobUnits::Mm,
            width: 300.0,
            height: 200.0,
            thickness: 18.0,
            x: 0.0,
            y: 0.0,
            datum: Datum::LowerLeft,
            use_offset: false,
            offset_x: 0.0,
            offset_y: 0.0,
            z_zero: ZZero::Surface,
            zero_same_side: false,
            flip: Flip::EndOverEnd,
            resolution: Resolution::Standard,
            model_position: None,
            model_gap: None,
        }
    }
}

impl JobSetup {
    /// X0 Y0 in design coordinates.
    pub fn origin(&self) -> Vec2 {
        let (fx, fy) = match self.datum {
            Datum::LowerLeft => (0.0, 0.0),
            Datum::LowerRight => (1.0, 0.0),
            Datum::UpperLeft => (0.0, 1.0),
            Datum::UpperRight => (1.0, 1.0),
            Datum::Center => (0.5, 0.5),
        };
        let (ox, oy) = if self.use_offset { (self.offset_x, self.offset_y) } else { (0.0, 0.0) };
        Vec2::new(self.x + fx * self.width + ox, self.y + fy * self.height + oy)
    }
    /// What to add to a Z measured from the top of side 1 to get machine Z.
    pub fn z_shift(&self) -> f64 {
        self.z_shift_for(Side::One)
    }
    /// What to add to a Z measured from the face being cut (the one facing up) to get machine Z.
    /// With `zero_same_side`, Z0 stays on the face it is on for side 1, which is underneath for
    /// side 2 (Z0 on the surface) or on top (Z0 on the bed).
    pub fn z_shift_for(&self, side: Side) -> f64 {
        let normal = match self.z_zero {
            ZZero::Surface => 0.0,
            ZZero::Bed => self.thickness,
        };
        match side {
            Side::Two if self.double_sided() && self.zero_same_side => self.thickness - normal,
            _ => normal,
        }
    }
    pub fn double_sided(&self) -> bool {
        self.job_type == JobType::DoubleSided
    }
    pub fn check(&self) -> Result<(), RoutingError> {
        if self.model_gap.is_some_and(|g| !(g.is_finite() && g >= 0.0)) {
            return err("the model's gap must be 0 or more");
        }
        for (v, what) in [(self.width, "width"), (self.height, "height"), (self.thickness, "thickness")] {
            if !(v.is_finite() && v > 0.0) {
                return err(format!("the material {what} must be more than 0"));
            }
        }
        for v in [self.x, self.y, self.offset_x, self.offset_y] {
            if !v.is_finite() {
                return err("positions must be numbers");
            }
        }
        Ok(())
    }
}

/// G-code length units: the program is written in these until the Machine Setup says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    #[default]
    Mm,
    Inch,
}

/// How a tool change is written: a pause (M0) for a manual change, which GRBL needs, or a
/// T.. M6 for a machine that changes tools itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChange {
    #[default]
    Pause,
    M6,
}

/// What the program does after starting the spindle, before cutting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpindleStart {
    /// Pause (M0) with a message: the operator presses Continue once it is up to speed.
    #[default]
    Pause,
    /// Wait `spindle_delay_s` seconds (G4).
    Wait,
    /// Go straight on.
    None,
}

/// Where a 3D model sits in the material's thickness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelPosition {
    /// The model's top is `model_gap` below the material top.
    #[default]
    GapAbove,
    /// The model's bottom is `model_gap` above the material's underside.
    GapBelow,
}

/// The controller the G-code is written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialect {
    /// GRBL, grblHAL, FluidNC and Buildbotics (Onefinity, Shapeoko, LongMill, X-Carve).
    #[default]
    Grbl,
    /// Mach3, Mach4 and UCCNC.
    Mach,
    /// Masso G3.
    Masso,
    LinuxCnc,
    /// Marlin (MPCNC, LowRider).
    Marlin,
}

impl Dialect {
    pub const ALL: [Dialect; 5] = [Dialect::Grbl, Dialect::Mach, Dialect::Masso, Dialect::LinuxCnc, Dialect::Marlin];

    /// Its name in messages.
    pub fn name(self) -> &'static str {
        match self {
            Dialect::Grbl => "GRBL",
            Dialect::Mach => "Mach",
            Dialect::Masso => "Masso",
            Dialect::LinuxCnc => "LinuxCNC",
            Dialect::Marlin => "Marlin",
        }
    }

    /// Whether the controller has a tool change command (M6). Only Marlin has none; the writer
    /// (P2.3) reads the full spelling of each dialect's G-code from its `syntax()`.
    pub fn has_m6(self) -> bool {
        self != Dialect::Marlin
    }
}

/// The Machine Setup: how the program moves over the material and how it is written. (Its model
/// position and gap are read only for designs from before the Job Setup held them.)
/// (Its thickness, XY datum and Z zero are the Job Setup's, shared with it.)
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct MachineSetup {
    /// Clearance (Z1): rapid moves happen this far above the material top, mm.
    pub safe_z: f64,
    /// Plunge (Z2): rapid down to this far above the material, then plunge at the plunge feed,
    /// mm. `None` (setups from before it existed): plunge from the clearance height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plunge_gap: Option<f64>,
    pub model_position: ModelPosition,
    /// The gap above or below the model, mm.
    pub model_gap: f64,
    /// List the material and setup above the toolpaths in the Toolpaths list.
    pub summary: bool,
    /// Home: where the program starts and, with `return_home`, ends. X and Y from X0 Y0; Z above
    /// the material top, mm.
    pub home_x: f64,
    pub home_y: f64,
    pub home_z: f64,
    pub return_home: bool,
    pub units: Units,
    pub tool_change: ToolChange,
    /// Wait after starting the spindle, seconds (with [`SpindleStart::Wait`]).
    pub spindle_delay_s: f64,
    /// After starting the spindle: pause, wait or go on. `None` (setups from before it
    /// existed): wait when a wait was set, else pause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spindle_start: Option<SpindleStart>,
    /// The controller the G-code is written for. Setups from before it existed: GRBL.
    #[serde(default)]
    pub dialect: Dialect,
}

impl Default for MachineSetup {
    fn default() -> Self {
        MachineSetup {
            safe_z: 5.0,
            plunge_gap: None,
            model_position: ModelPosition::GapAbove,
            model_gap: 0.0,
            summary: false,
            home_x: 0.0,
            home_y: 0.0,
            home_z: 20.0,
            return_home: true,
            units: Units::Mm,
            tool_change: ToolChange::Pause,
            spindle_delay_s: 0.0,
            spindle_start: None,
            dialect: Dialect::Grbl,
        }
    }
}

impl MachineSetup {
    /// What the program does after starting the spindle.
    pub fn spindle_start(&self) -> SpindleStart {
        self.spindle_start.unwrap_or(if self.spindle_delay_s > 0.0 { SpindleStart::Wait } else { SpindleStart::Pause })
    }
    /// How far below the material top a model `model_thickness` thick has its top, for a
    /// material `thickness` thick. Gap below: what is left above it; never above the top.
    pub fn model_gap_above(&self, thickness: f64, model_thickness: f64) -> f64 {
        match self.model_position {
            ModelPosition::GapAbove => self.model_gap,
            ModelPosition::GapBelow => (thickness - self.model_gap - model_thickness).max(0.0),
        }
    }
    pub fn check(&self) -> Result<(), RoutingError> {
        if !(self.safe_z.is_finite() && self.safe_z > 0.0) {
            return err("safe Z must be above the material (more than 0)");
        }
        if let Some(z2) = self.plunge_gap {
            if !(z2.is_finite() && z2 >= 0.0) {
                return err("the plunge gap (Z2) can't be below the material");
            }
            if z2 > self.safe_z {
                return err("the plunge gap (Z2) must not be above the clearance (Z1)");
            }
        }
        if !(self.model_gap.is_finite() && self.model_gap >= 0.0) {
            return err("the model gap can't be negative");
        }
        if !(self.home_z.is_finite() && self.home_z > 0.0) {
            return err("home Z must be above the material (more than 0)");
        }
        if !(self.home_x.is_finite() && self.home_y.is_finite()) {
            return err("the home position must be numbers");
        }
        if self.tool_change == ToolChange::M6 && !self.dialect.has_m6() {
            return err(format!("{} has no tool change command (M6): choose Pause for tool changes", self.dialect.name()));
        }
        if !(self.spindle_delay_s.is_finite() && (0.0..=600.0).contains(&self.spindle_delay_s)) {
            return err("the spindle wait must be 0 to 600 seconds");
        }
        Ok(())
    }
}

/// Both halves, as kept in the design. Either may be missing: toolpaths then keep the design's
/// own XY and Z0 on the material top, and the program the built-in defaults.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Setup {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<JobSetup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineSetup>,
    /// The material and machine the job is cut in and on: the tool library's cutting data for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_name: Option<String>,
    /// The tool database the job's tools come from: a file's name in the tool library folder,
    /// without `.json`. None until one is loaded for the design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    /// The 3D model's thickness as last read by a 3D toolpath, mm: shown in the Job Setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_thickness: Option<f64>,
}

impl Setup {
    /// The Machine Setup, or before one is saved the defaults, with G-code in the Job Setup's
    /// units (a job set up in inches gets inch G-code until the Machine Setup says otherwise).
    pub fn machine_or_default(&self) -> MachineSetup {
        self.machine.unwrap_or_else(|| MachineSetup {
            units: match self.job.map(|j| j.units) {
                Some(JobUnits::In) => Units::Inch,
                _ => Units::Mm,
            },
            ..MachineSetup::default()
        })
    }
    /// Where a 3D model sits: the Job Setup's position and gap, else (designs from before) the
    /// Machine Setup's, else the gap above, 0.
    pub fn model_placement(&self) -> (ModelPosition, f64) {
        let m = self.machine;
        let j = self.job;
        let position = j.and_then(|j| j.model_position).or(m.map(|m| m.model_position)).unwrap_or_default();
        let gap = j.and_then(|j| j.model_gap).or(m.map(|m| m.model_gap)).unwrap_or(0.0);
        (position, gap)
    }
    /// How far below the material top a model `model_thickness` thick sits, mm; `None` without
    /// a Job Setup (no material to place it in).
    pub fn model_gap_above(&self, model_thickness: f64) -> Option<f64> {
        let j = self.job?;
        let (position, gap) = self.model_placement();
        Some(match position {
            ModelPosition::GapAbove => gap,
            ModelPosition::GapBelow => (j.thickness - gap - model_thickness).max(0.0),
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn job_setup_defaults() {
        let j = JobSetup::default();
        assert_eq!((j.job_type, j.units), (JobType::SingleSided, JobUnits::Mm));
        assert_eq!((j.width, j.height, j.thickness), (300.0, 200.0, 18.0));
        assert_eq!((j.datum, j.z_zero, j.flip, j.resolution), (Datum::LowerLeft, ZZero::Surface, Flip::EndOverEnd, Resolution::Standard));
        assert!(!j.use_offset && !j.zero_same_side && !j.double_sided());
        assert_eq!((j.model_position, j.model_gap), (None, None));
        assert_eq!(JobUnits::Mm.mm(), 1.0);
        assert_eq!(JobUnits::In.mm(), 25.4);
        assert_eq!(Resolution::Standard.detail(), 1.0);
        assert_eq!(Resolution::High.detail(), 1.6);
        assert_eq!(Resolution::VeryHigh.detail(), 2.5);
    }

    #[test]
    fn machine_setup_defaults() {
        let m = MachineSetup::default();
        assert_eq!(m.safe_z, 5.0);
        assert_eq!(m.plunge_gap, None);
        assert_eq!(m.model_position, ModelPosition::GapAbove);
        assert_eq!(m.model_gap, 0.0);
        assert!(!m.summary && m.return_home);
        assert_eq!((m.home_x, m.home_y, m.home_z), (0.0, 0.0, 20.0));
        assert_eq!((m.units, m.tool_change), (Units::Mm, ToolChange::Pause));
        assert_eq!(m.spindle_delay_s, 0.0);
        assert_eq!(m.spindle_start, None);
        assert_eq!(m.dialect, Dialect::Grbl);
        assert_eq!(m.spindle_start(), SpindleStart::Pause, "no wait was set: pause");
    }

    #[test]
    fn dialect_defaults_to_grbl_and_only_marlin_lacks_m6() {
        assert_eq!(Dialect::default(), Dialect::Grbl);
        assert_eq!(Dialect::ALL.len(), 5);
        for d in Dialect::ALL {
            assert_eq!(d.has_m6(), d != Dialect::Marlin, "{d:?}");
        }
        assert_eq!(Dialect::LinuxCnc.name(), "LinuxCNC");
    }

    #[test]
    fn a_setup_saved_before_the_spindle_start_choice_keeps_its_wait() {
        let old: MachineSetup = serde_json::from_value(serde_json::json!({
            "safe_z": 5.0, "model_position": "gap_above", "model_gap": 0.0, "summary": false,
            "home_x": 0.0, "home_y": 0.0, "home_z": 20.0, "return_home": true, "units": "mm",
            "tool_change": "pause", "spindle_delay_s": 4.0
        }))
        .unwrap();
        assert_eq!(old.spindle_start(), SpindleStart::Wait, "a wait was set: keep waiting");
        assert_eq!(MachineSetup { spindle_delay_s: 0.0, ..old }.spindle_start(), SpindleStart::Pause, "no wait was set: pause");
    }

    #[test]
    fn older_setups_read_with_the_new_fields_defaulted() {
        let old = serde_json::json!({ "job": { "width": 120.0, "height": 80.0, "thickness": 9.0, "x": 0.0, "y": 0.0, "datum": "center", "offset_x": 0.0, "offset_y": 0.0, "z_zero": "bed" } });
        let s: Setup = serde_json::from_value(old).unwrap();
        let j = s.job.unwrap();
        assert_eq!((j.job_type, j.width, j.height, j.thickness), (JobType::SingleSided, 120.0, 80.0, 9.0));
        assert_eq!((j.datum, j.z_zero), (Datum::Center, ZZero::Bed));
        // Everything the old design did not have reads as its default.
        assert_eq!((j.units, j.flip, j.resolution), (JobUnits::Mm, Flip::EndOverEnd, Resolution::Standard));
        assert!(!j.use_offset && !j.zero_same_side);
        assert_eq!((j.model_position, j.model_gap), (None, None));
        assert_eq!(s.machine, None);
        assert_eq!((s.material_name, s.machine_name, s.library, s.model_thickness), (None, None, None, None));
    }

    #[test]
    fn a_machine_setup_saved_before_the_dialect_reads_as_grbl() {
        let mut old = serde_json::to_value(MachineSetup::default()).unwrap();
        old.as_object_mut().unwrap().remove("dialect");
        let m: MachineSetup = serde_json::from_value(old).unwrap();
        assert_eq!(m.dialect, Dialect::Grbl);
    }

    #[test]
    fn the_model_placement_is_the_job_setups_with_older_designs_read_from_the_machine_setup() {
        let job = JobSetup { thickness: 20.0, ..JobSetup::default() };
        // A design from before: the gap lived in the Machine Setup.
        let older = Setup {
            job: Some(job),
            machine: Some(MachineSetup { model_position: ModelPosition::GapBelow, model_gap: 2.0, ..MachineSetup::default() }),
            ..Setup::default()
        };
        assert_eq!(older.model_placement(), (ModelPosition::GapBelow, 2.0));
        assert_eq!(older.model_gap_above(10.0), Some(8.0), "20 thick, 10 mm model, 2 mm below it");
        // Saved from the Job Setup now: the job's own placement wins.
        let newer = Setup { job: Some(JobSetup { model_position: Some(ModelPosition::GapAbove), model_gap: Some(1.5), ..job }), ..older.clone() };
        assert_eq!(newer.model_gap_above(10.0), Some(1.5));
        // And it applies with no Machine Setup at all.
        let job_only = Setup { machine: None, ..newer.clone() };
        assert_eq!(job_only.model_gap_above(10.0), Some(1.5));
        // No Job Setup: no material to place a model in.
        assert_eq!(Setup::default().model_gap_above(10.0), None);
    }

    #[test]
    fn g_code_units_follow_the_job_s_until_a_machine_setup_is_saved() {
        let inch_job = Some(JobSetup { units: JobUnits::In, ..JobSetup::default() });
        let unsaved = Setup { job: inch_job, ..Setup::default() };
        assert_eq!(unsaved.machine_or_default().units, Units::Inch);
        // A saved Machine Setup keeps its own choice.
        let saved = Setup { job: inch_job, machine: Some(MachineSetup { units: Units::Mm, ..MachineSetup::default() }), ..Setup::default() };
        assert_eq!(saved.machine_or_default().units, Units::Mm);
        // No setup at all: mm, as always.
        assert_eq!(Setup::default().machine_or_default().units, Units::Mm);
    }

    #[test]
    fn datum_points_and_z_shifts() {
        let j = JobSetup { width: 100.0, height: 50.0, thickness: 12.0, x: 10.0, y: 20.0, ..JobSetup::default() };
        assert_eq!(j.origin(), Vec2::new(10.0, 20.0));
        assert_eq!(JobSetup { datum: Datum::UpperRight, ..j }.origin(), Vec2::new(110.0, 70.0));
        assert_eq!(JobSetup { datum: Datum::Center, use_offset: true, offset_x: 1.0, offset_y: -2.0, ..j }.origin(), Vec2::new(61.0, 43.0));
        // An offset without Use Offset is kept but not applied.
        assert_eq!(JobSetup { datum: Datum::Center, offset_x: 1.0, offset_y: -2.0, ..j }.origin(), Vec2::new(60.0, 45.0));
        // Z0 on the surface: nothing to shift. On the bed: the thickness.
        assert_eq!(j.z_shift(), 0.0);
        assert_eq!(JobSetup { z_zero: ZZero::Bed, ..j }.z_shift(), 12.0);
        // Double-sided with Z0 on the same face: side 2's face is the other one.
        let two_sided = JobSetup { job_type: JobType::DoubleSided, zero_same_side: true, z_zero: ZZero::Surface, ..j };
        assert_eq!(two_sided.z_shift_for(Side::Two), 12.0);
        let bed_two_sided = JobSetup { z_zero: ZZero::Bed, ..two_sided };
        assert_eq!(bed_two_sided.z_shift_for(Side::Two), 0.0);
        // Single-sided: side 2 shifts like side 1.
        assert_eq!(two_sided.z_shift_for(Side::One), 0.0);
    }

    #[test]
    fn checks_refuse_the_impossible() {
        assert!(JobSetup::default().check().is_ok());
        assert_eq!(
            JobSetup { width: f64::INFINITY, ..JobSetup::default() }.check().unwrap_err().to_string(),
            "the material width must be more than 0"
        );
        assert_eq!(
            JobSetup { thickness: -1.0, ..JobSetup::default() }.check().unwrap_err().to_string(),
            "the material thickness must be more than 0"
        );
        assert_eq!(JobSetup { model_gap: Some(-0.5), ..JobSetup::default() }.check().unwrap_err().to_string(), "the model's gap must be 0 or more");
        assert_eq!(JobSetup { x: f64::NAN, ..JobSetup::default() }.check().unwrap_err().to_string(), "positions must be numbers");

        assert!(MachineSetup::default().check().is_ok());
        assert_eq!(
            MachineSetup { safe_z: 0.0, ..MachineSetup::default() }.check().unwrap_err().to_string(),
            "safe Z must be above the material (more than 0)"
        );
        assert_eq!(
            MachineSetup { plunge_gap: Some(7.0), ..MachineSetup::default() }.check().unwrap_err().to_string(),
            "the plunge gap (Z2) must not be above the clearance (Z1)"
        );
        assert_eq!(
            MachineSetup { home_z: f64::INFINITY, ..MachineSetup::default() }.check().unwrap_err().to_string(),
            "home Z must be above the material (more than 0)"
        );
        assert_eq!(
            MachineSetup { home_x: f64::NAN, ..MachineSetup::default() }.check().unwrap_err().to_string(),
            "the home position must be numbers"
        );
        assert_eq!(
            MachineSetup { tool_change: ToolChange::M6, dialect: Dialect::Marlin, ..MachineSetup::default() }.check().unwrap_err().to_string(),
            "Marlin has no tool change command (M6): choose Pause for tool changes"
        );
        for d in Dialect::ALL.into_iter().filter(|d| *d != Dialect::Marlin) {
            assert!(MachineSetup { dialect: d, tool_change: ToolChange::M6, ..MachineSetup::default() }.check().is_ok(), "{d:?}");
        }
        assert_eq!(
            MachineSetup { spindle_delay_s: 601.0, ..MachineSetup::default() }.check().unwrap_err().to_string(),
            "the spindle wait must be 0 to 600 seconds"
        );
    }
}
