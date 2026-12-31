//! The Job Setup (the material and where the machine's zero is on it) and the CNC Setup
//! (how the program moves over the material and how it is written), as the design keeps them.
//!
//! [`JobSetup::turn_for`] is the setup's own reading of it — which line the material turns over
//! about — as `origin` and `z_shift_for` are of where the zero is and which face Z0 is on.

use crate::{RoutingError, err};
use cad_geom::Aabb2;
use cad_values::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcore_toolpath::DwellWord;
use solidcore_toolpath::TurnOver;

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

/// The units the job's lengths are read in. The document stores millimetres; inches are a display
/// choice of the Job Setup.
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    One,
    Two,
}

impl Side {
    /// Side 1, the side every toolpath cuts unless it is put on side 2.
    pub fn is_one(&self) -> bool {
        *self == Side::One
    }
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
    /// Whether no size is set: the material is then the box that just holds the part, and `width`,
    /// `height`, `x` and `y` are not read. `None` (designs from before this): [`JobSetup::fitted`]
    /// says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit_to_part: Option<bool>,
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
    /// before Job Setup held them): the CNC Setup's, else the gap above, 0.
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
            fit_to_part: None,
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
    /// Whether the material is the box that just holds the part, no size having been set. A design
    /// from before it could say so had none set when it holds the size and place every new job
    /// opened with; any other size or place is the user's and is kept.
    pub fn fitted(&self) -> bool {
        self.fit_to_part.unwrap_or_else(|| {
            let new = JobSetup::default();
            (self.width, self.height, self.x, self.y) == (new.width, new.height, new.x, new.y)
        })
    }
    /// The material's lower-left and upper-right corners in the design, when it has a size of its
    /// own (not [`JobSetup::fitted`]).
    pub fn sheet(&self) -> Option<(Vec2, Vec2)> {
        (!self.fitted()).then(|| self.rectangle()).map(|b| (b.min, b.max))
    }
    /// The rectangle the material fills in the design, seen from above.
    pub fn rectangle(&self) -> Aabb2 {
        Aabb2 { min: Vec2::new(self.x, self.y), max: Vec2::new(self.x + self.width, self.y + self.height) }
    }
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

    /// How a toolpath on `side` is turned over before it is computed: side 2 of a double-sided job
    /// turns about the material's middle by the job's flip (end over end: about its middle in Y;
    /// side over side: in X), so its sources, drawn as seen from above with side 1 up, are cut
    /// where the machine sees them. Side 1, or any toolpath of a single-sided job: not turned.
    pub fn turn_for(&self, side: Side) -> Option<TurnOver> {
        if side == Side::One || !self.double_sided() {
            return None;
        }
        Some(match self.flip {
            Flip::EndOverEnd => TurnOver::EndOverEnd { mid: self.y + self.height / 2.0 },
            Flip::SideOverSide => TurnOver::SideOverSide { mid: self.x + self.width / 2.0 },
        })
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

/// G-code length units: the program is written in these until the CNC Setup says otherwise.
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
    /// reads the full spelling of each dialect's G-code from its `syntax()`.
    pub fn has_m6(self) -> bool {
        self != Dialect::Marlin
    }

    /// How its G-code is spelled. Taken from each controller's documentation; only GRBL (on a
    /// Buildbotics controller) has been run on a machine. The `m6` flag comes from [`has_m6`],
    /// the one source, so [`MachineSetup::check`] and the writer can't disagree about it.
    pub fn syntax(self) -> Syntax {
        let g = Syntax { m6: self.has_m6(), ..Syntax::GRBL };
        match self {
            Dialect::Grbl => g,
            // G4 P is seconds or milliseconds by a General Config checkbox (Mach3, UCCNC): seconds,
            // as NIST's G-code has it. A tool's length comes from the tool table with G43 H.
            Dialect::Mach => Syntax { tool_offset: true, extension: "tap", ..g },
            // G04 P is milliseconds. M6 measures the new tool and sets its offset itself, so no G43.
            Dialect::Masso => Syntax { dwell: DwellWord::PMillis, ..g },
            // M6 loads the tool; G43 H applies its length from the tool table.
            Dialect::LinuxCnc => Syntax { tool_offset: true, end: Some("M2"), extension: "ngc", ..g },
            // ; comments, M117 messages, G4 P in milliseconds, one command a line, no M6 or M30
            // (`m6` false comes from `has_m6`, as everywhere here).
            Dialect::Marlin => Syntax {
                comment: Comment::Semicolon,
                pause: Pause::M117M0,
                dwell: DwellWord::PMillis,
                end: None,
                one_code_per_line: true,
                extension: "gcode",
                ..g
            },
        }
    }
}

/// How a comment is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comment {
    /// `( text )`
    Paren,
    /// `; text`
    Semicolon,
}

/// How the program stops for the operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pause {
    /// `(MSG, text)` then `M0`: controllers that show MSG comments show the text.
    MsgM0,
    /// `M117 text` (a message on the screen) then `M0`. Marlin's `M0 text` would read a
    /// message starting `S2`... or `P5`... as a time-out.
    M117M0,
}

/// The parts of a G-code program that differ between controllers. The writer reads only this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Syntax {
    pub comment: Comment,
    pub pause: Pause,
    /// How a dwell of some seconds is written: solidcore's `DwellWord`, the one enum the time
    /// estimate reads too.
    pub dwell: DwellWord,
    /// Number each line of code (N10, N20, ...); comment lines are not numbered.
    pub line_numbers: bool,
    /// A `%` line first and last.
    pub percent: bool,
    /// The program's last line: `M30` or `M2`; `None`: none (Marlin's M30 deletes a file).
    pub end: Option<&'static str>,
    /// One command a line: `G21` and `G90` on lines of their own, and no `G17` (Marlin runs
    /// only a line's first command, and knows G17 only in some builds).
    pub one_code_per_line: bool,
    /// The controller has an `M6` tool change; without one, tool changes are pauses. Set from
    /// [`Dialect::has_m6`], the one source.
    pub m6: bool,
    /// After `T.. M6`, `G43 H..` applies the tool table's length for that tool.
    pub tool_offset: bool,
    /// The extension of its files, without the dot.
    pub extension: &'static str,
}

impl Syntax {
    /// The line that waits `s` seconds, with `places` decimals where it is written in seconds.
    pub fn dwell_code(&self, s: f64, places: usize) -> String {
        match self.dwell {
            DwellWord::PSeconds => format!("G4 P{s:.places$}"),
            DwellWord::PMillis => format!("G4 P{:.0}", s * 1000.0),
            DwellWord::SSeconds => format!("G4 S{s:.places$}"),
        }
    }

    /// GRBL. Buildbotics and LinuxCNC read it too.
    pub const GRBL: Syntax = Syntax {
        comment: Comment::Paren,
        pause: Pause::MsgM0,
        dwell: DwellWord::PSeconds,
        line_numbers: false,
        percent: false,
        end: Some("M30"),
        one_code_per_line: false,
        m6: true,
        tool_offset: false,
        extension: "nc",
    };
}

/// The CNC Setup: how the program moves over the material and how it is written. (Its model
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
    /// Before a tool change, go to a spot on the material that nothing cuts, so the new tool can be
    /// zeroed on uncut stock (owner, 2026-12-30). Setups from before it existed: on, at the default
    /// spot.
    /// Each is written only when it is not the default, so files that never set it stay as they were.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub change_spot: bool,
    /// The spot, in from the material's front-left corner (its lowest X and Y), mm.
    #[serde(default = "default_spot", skip_serializing_if = "is_default_spot")]
    pub change_spot_x: f64,
    #[serde(default = "default_spot", skip_serializing_if = "is_default_spot")]
    pub change_spot_y: f64,
}

/// The tool change spot's default distance in from the material's front-left corner: 1 in.
pub const CHANGE_SPOT_IN: f64 = 25.4;

fn default_true() -> bool {
    true
}

fn default_spot() -> f64 {
    CHANGE_SPOT_IN
}

pub(crate) fn is_true(v: &bool) -> bool {
    *v
}

#[allow(clippy::float_cmp)]
pub(crate) fn is_default_spot(v: &f64) -> bool {
    *v == CHANGE_SPOT_IN
}

impl Default for MachineSetup {
    fn default() -> Self {
        MachineSetup {
            safe_z: 5.0,
            plunge_gap: None,
            model_position: ModelPosition::GapAbove,
            model_gap: 0.0,
            home_x: 0.0,
            home_y: 0.0,
            home_z: 20.0,
            return_home: true,
            units: Units::Mm,
            tool_change: ToolChange::Pause,
            spindle_delay_s: 0.0,
            spindle_start: None,
            dialect: Dialect::Grbl,
            change_spot: true,
            change_spot_x: CHANGE_SPOT_IN,
            change_spot_y: CHANGE_SPOT_IN,
        }
    }
}

impl MachineSetup {
    /// What the program does after starting the spindle.
    pub fn spindle_start(&self) -> SpindleStart {
        self.spindle_start.unwrap_or(if self.spindle_delay_s > 0.0 { SpindleStart::Wait } else { SpindleStart::Pause })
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
        if !(self.change_spot_x.is_finite() && self.change_spot_y.is_finite() && self.change_spot_x >= 0.0 && self.change_spot_y >= 0.0) {
            return err("the tool change spot is measured in from the material's front-left corner: give it as 0 or more in X and Y");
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
    /// The material database's entry for `material_name`, as it was when the job was given it.
    /// None when the database had none, and in designs from before the database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<crate::JobMaterial>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_name: Option<String>,
    /// The machine library's entry for the job's machine, as it was when the job picked it — the
    /// design's own copy, the way the `material` field keeps the material database's: the design
    /// opens the same on a computer whose library lacks the machine, and the engine can say which
    /// of the job's settings differ from the machine's (its overrides). None in designs from
    /// before the pick: `machine_name` alone, linked where it matches a machine in the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_entry: Option<crate::Machine>,
    /// The tool database the job's tools come from: a file's name in the tool library folder,
    /// without `.json`. None until one is loaded for the design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    /// That library's hidden id, which the job links to it by; `library` is the name it is shown by
    /// and found by when the folder holds no library with the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_id: Option<String>,
    /// The laser's output settings (CNC Setup › Laser); None until saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laser: Option<crate::laser::LaserSetup>,
    /// The 3D model's thickness as last read by a 3D toolpath, mm: shown in the Job Setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_thickness: Option<f64>,
}

impl Setup {
    /// The job's machine as its cutting data and tool numbers are looked up: the hidden id of the
    /// machine picked from the library (its copy's), and the name the job holds.
    pub fn machine_key(&self) -> crate::MachineKey<'_> {
        crate::MachineKey {
            id: self.machine_entry.as_ref().map(|m| m.id.as_str()).filter(|i| !i.is_empty()),
            name: self.machine_name.as_deref().unwrap_or_default(),
        }
    }

    /// The job's material as cutting data is looked up for it: its names, and those of the one it
    /// cuts like. The database's entry counts only while it is the named material's.
    pub fn cut_material(&self) -> crate::CutMaterial {
        let name = self.material_name.as_deref().unwrap_or_default();
        match self.material.as_ref().filter(|m| m.material.is_named(name)) {
            Some(m) => crate::CutMaterial::of(name, m),
            None => crate::CutMaterial::named(name),
        }
    }
    /// The laser's settings, or the defaults (the xTool D1 Pro's) before any are saved.
    pub fn laser_or_default(&self) -> crate::laser::LaserSetup {
        self.laser.unwrap_or_default()
    }
    /// The CNC Setup, or before one is saved the defaults, with G-code in the Job Setup's
    /// units (a job set up in inches gets inch G-code until the CNC Setup says otherwise).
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
    /// CNC Setup's, else the gap above, 0.
    pub fn model_placement(&self) -> (ModelPosition, f64) {
        let m = self.machine;
        let j = self.job;
        let position = j.and_then(|j| j.model_position).or(m.map(|m| m.model_position)).unwrap_or_default();
        let gap = j.and_then(|j| j.model_gap).or(m.map(|m| m.model_gap)).unwrap_or(0.0);
        (position, gap)
    }
    /// How far below the material top a model `model_thickness` thick sits, mm; `None` without
    /// a Job Setup (no material to place it in). A gap below that the material has no room for is
    /// refused, never made smaller; with none asked for, a model too thick starts at the top.
    pub fn model_gap_above(&self, model_thickness: f64) -> Result<Option<f64>, RoutingError> {
        let Some(j) = self.job else { return Ok(None) };
        let (position, gap) = self.model_placement();
        Ok(Some(match position {
            ModelPosition::GapAbove => gap,
            ModelPosition::GapBelow => {
                let above = j.thickness - gap - model_thickness;
                // The thickness is measured from samples: a hair over still fits.
                if gap > 0.0 && above < -0.01 {
                    return Err(RoutingError(format!(
                        "the {gap:.2} mm gap below the model doesn't fit: the model is {model_thickness:.2} mm thick and the material {:.2} mm. Use a smaller gap, a thinner model or thicker material",
                        j.thickness
                    )));
                }
                above.max(0.0)
            }
        }))
    }
}

/// How the program is written, in machine coordinates. The writer (`crate::gcode`) reads only this;
/// [`Post::from_setup`] builds it from the design's setups.
#[derive(Debug, Clone, PartialEq)]
pub struct Post {
    /// Rapid height, machine Z, mm.
    pub safe_z: f64,
    /// Start and end position, machine coordinates, mm; `None`: no home moves.
    pub home: Option<Vec3>,
    pub return_home: bool,
    pub units: Units,
    pub tool_change: ToolChange,
    pub spindle_delay_s: f64,
    pub spindle_start: SpindleStart,
    /// What Z0 is, for the program's comments.
    pub z_zero: ZZero,
    /// Machine Z of the material top (0, or the thickness with Z0 on the bed), for depths.
    pub surface_z: f64,
    /// Plunge (Z2), machine Z: rapid down to here before feeding into the material.
    pub plunge_z: Option<f64>,
    /// Write a run of moves along a circle as one arc (G2/G3) rather than many short lines.
    pub arcs: bool,
    /// How the controller wants it spelled: comments, pauses, dwells, line numbers.
    pub syntax: Syntax,
    /// The axis the work is turned on, for the toolpaths that turn it.
    pub rotary: crate::MachineRotary,
    /// Where the head goes, at the safe height, before a tool change: machine X and Y, mm. `None`:
    /// the change happens where the last cut ended.
    pub change_spot: Option<Vec2>,
}

impl Post {
    /// With Z0 on the face for `side` (see [`JobSetup::z_shift_for`]).
    pub fn for_side(setup: &Setup, fallback_safe_z: f64, side: Side) -> Post {
        let mut post = Post::from_setup(setup, fallback_safe_z);
        if let Some(j) = setup.job {
            let d = j.z_shift_for(side) - j.z_shift();
            post.safe_z += d;
            post.surface_z += d;
            if let Some(z) = post.plunge_z.as_mut() {
                *z += d;
            }
            if let Some(h) = post.home.as_mut() {
                h.z += d;
            }
        }
        post
    }

    /// The plain program: mm, Z0 on the material top, no home moves.
    pub fn plain(safe_z: f64) -> Post {
        Post {
            safe_z,
            home: None,
            return_home: false,
            units: Units::Mm,
            tool_change: ToolChange::Pause,
            spindle_delay_s: 0.0,
            spindle_start: SpindleStart::None,
            z_zero: ZZero::Surface,
            surface_z: 0.0,
            plunge_z: None,
            arcs: true,
            syntax: Syntax::GRBL,
            rotary: crate::MachineRotary::default(),
            change_spot: None,
        }
    }

    /// From the design's setup; `fallback_safe_z` when there is no CNC Setup.
    pub fn from_setup(setup: &Setup, fallback_safe_z: f64) -> Post {
        let job = setup.job;
        let dz = job.map_or(0.0, |j| j.z_shift());
        let z_zero = job.map_or(ZZero::Surface, |j| j.z_zero);
        let rotary = setup.machine_entry.as_ref().and_then(|m| m.rotary).unwrap_or_default();
        // The spot in machine X and Y: in from the material's front-left corner, then moved as the
        // operations are (`export::place_side`), from X0 Y0. Side 2's operations were computed
        // turned over onto the same rectangle, so the spot is the same for both sides.
        let change_spot = |m: &MachineSetup| {
            let j = job.as_ref()?;
            m.change_spot.then(|| {
                let (corner, origin) = (j.rectangle().min, j.origin());
                Vec2::new(corner.x + m.change_spot_x - origin.x, corner.y + m.change_spot_y - origin.y)
            })
        };
        match setup.machine {
            None => {
                // A design with a Job Setup but no CNC Setup still cuts from the default
                // machine's home (owner, 2026-12-16: every file ends with a return to the origin) —
                // and the panel's estimate, built from this same post, counts those moves too, so
                // the two agree. No Job Setup: The plain post, no home moves (the no-setup golden
                // pins it). `for_side` shifts the home's Z like every other height, so a side's
                // file lands on the same machine Z the saved-machine path does.
                let m = setup.machine_or_default();
                Post {
                    safe_z: fallback_safe_z + dz,
                    home: job.is_some().then(|| Vec3::new(m.home_x, m.home_y, m.home_z + dz)),
                    return_home: job.is_some(),
                    z_zero,
                    surface_z: dz,
                    spindle_start: SpindleStart::Pause,
                    units: m.units,
                    rotary,
                    change_spot: change_spot(&m),
                    ..Post::plain(fallback_safe_z)
                }
            }
            Some(m) => Post {
                safe_z: m.safe_z + dz,
                home: Some(Vec3::new(m.home_x, m.home_y, m.home_z + dz)),
                return_home: m.return_home,
                units: m.units,
                tool_change: if m.dialect.syntax().m6 { m.tool_change } else { ToolChange::Pause },
                spindle_delay_s: m.spindle_delay_s,
                spindle_start: m.spindle_start(),
                z_zero,
                surface_z: dz,
                plunge_z: m.plunge_gap.map(|g| g + dz),
                arcs: true,
                syntax: m.dialect.syntax(),
                rotary,
                change_spot: change_spot(&m),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    /// CAMCarve/routing#201: on, 1 in from the corner, also for a CNC Setup saved before it; a
    /// spot outside the corner, or not a number, is refused.
    #[test]
    fn the_tool_change_spot_defaults_on_one_inch_in() {
        let m = MachineSetup::default();
        assert!(m.change_spot && m.change_spot_x == 25.4 && m.change_spot_y == 25.4);
        let old: MachineSetup = serde_json::from_value(serde_json::json!({"safe_z": 6.0})).unwrap();
        assert!(old.change_spot && old.change_spot_x == 25.4 && old.change_spot_y == 25.4);
        for (x, y) in [(-1.0, 0.0), (0.0, f64::NAN), (f64::INFINITY, 1.0)] {
            let e = MachineSetup { change_spot_x: x, change_spot_y: y, ..m }.check().unwrap_err();
            assert!(e.0.contains("tool change spot"), "{}", e.0);
        }
        assert!(MachineSetup { change_spot_x: 0.0, change_spot_y: 0.0, ..m }.check().is_ok());
    }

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
        assert!(m.return_home);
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
        // `summary` is a field older designs saved (the CNC Setup's toggle, since removed): it is
        // read past.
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
        // A design from before: the gap lived in the CNC Setup.
        let older = Setup {
            job: Some(job),
            machine: Some(MachineSetup { model_position: ModelPosition::GapBelow, model_gap: 2.0, ..MachineSetup::default() }),
            ..Setup::default()
        };
        assert_eq!(older.model_placement(), (ModelPosition::GapBelow, 2.0));
        assert_eq!(older.model_gap_above(10.0).unwrap(), Some(8.0), "20 thick, 10 mm model, 2 mm below it");
        assert_eq!(older.model_gap_above(18.0).unwrap(), Some(0.0), "just fits");
        let refused = older.model_gap_above(19.0).unwrap_err().0;
        assert!(refused.contains("2.00 mm gap") && refused.contains("19.00 mm") && refused.contains("20.00 mm"), "never made smaller: {refused}");
        // Saved from the Job Setup now: the job's own placement wins.
        let newer = Setup { job: Some(JobSetup { model_position: Some(ModelPosition::GapAbove), model_gap: Some(1.5), ..job }), ..older.clone() };
        assert_eq!(newer.model_gap_above(10.0).unwrap(), Some(1.5));
        // And it applies with no CNC Setup at all.
        let job_only = Setup { machine: None, ..newer.clone() };
        assert_eq!(job_only.model_gap_above(10.0).unwrap(), Some(1.5));
        // No Job Setup: no material to place a model in.
        assert_eq!(Setup::default().model_gap_above(10.0).unwrap(), None);
    }

    #[test]
    fn g_code_units_follow_the_job_s_until_a_machine_setup_is_saved() {
        let inch_job = Some(JobSetup { units: JobUnits::In, ..JobSetup::default() });
        let unsaved = Setup { job: inch_job, ..Setup::default() };
        assert_eq!(unsaved.machine_or_default().units, Units::Inch);
        // A saved CNC Setup keeps its own choice.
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
