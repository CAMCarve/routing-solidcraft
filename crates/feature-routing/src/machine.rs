//! The machine library: the machines a job is cut on, kept per user (one file,
//! [`MACHINES_FILE`]) and picked by name or id. A machine is found by its name in any case; two
//! machines can't share one.
//!
//! What a machine holds is the G-code half of the design's CNC Setup — the model position stays
//! with the job — plus the laser's output settings
//! ([`LaserSetup`]), optional travel and speed limits, and the default tool database. The
//! settings are checked as the design's own [`MachineSetup::check`] and [`LaserSetup::check`]
//! check them, so a machine and a setup can't disagree about what is possible.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::laser::LaserSetup;
use crate::setup::{Dialect, MachineSetup, ModelPosition, SpindleStart, ToolChange, Units};
use crate::{RoutingError, err};

/// The library's file name in SolidCraft's per-user data folder.
pub const MACHINES_FILE: &str = "machines.json";
/// The format version written.
pub const MACHINES_VERSION: u32 = 1;
/// The most machines the library keeps.
pub const MAX_MACHINES: usize = 200;

const MAX_NAME: usize = 64;
const MAX_NOTES: usize = 4_000;
/// The most of any limit: a travel in mm, a spindle speed in rpm, a feed in mm/min. Generous
/// past any hobby machine, so a unit slip is caught rather than kept.
const MAX_LIMIT: f64 = 100_000.0;

/// One machine.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Machine {
    /// Stable id: a job given the machine keeps it.
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// It has a spindle (a router).
    pub spindle: bool,
    /// It has a laser. A machine has one, the other or both.
    pub laser: bool,
    /// The controller the G-code is written for.
    pub dialect: Dialect,
    /// The units the program is written in. `None`: the job's units, as a design with no Machine
    /// Setup writes them today — a machine need not pin them.
    pub units: Option<Units>,
    /// How a tool change is written.
    pub tool_change: ToolChange,
    /// After starting the spindle: pause, wait or go on. `None`: wait when a wait was set, else
    /// pause, as the design's CNC Setup reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spindle_start: Option<SpindleStart>,
    /// Wait after starting the spindle, seconds.
    pub spindle_delay_s: f64,
    /// Before a tool change, go to a spot on the material that nothing cuts (CNC Setup's
    /// `change_spot`); machines from before it existed: on, at the default spot. Each is written
    /// only when it is not the default, so a machine file that never set it stays as it was.
    #[serde(skip_serializing_if = "crate::setup::is_true")]
    pub change_spot: bool,
    /// The spot, in from the material's front-left corner, mm.
    #[serde(skip_serializing_if = "crate::setup::is_default_spot")]
    pub change_spot_x: f64,
    #[serde(skip_serializing_if = "crate::setup::is_default_spot")]
    pub change_spot_y: f64,
    /// Clearance (Z1): rapid moves happen this far above the material top, mm.
    pub safe_z: f64,
    /// Plunge (Z2): rapid down to this far above the material, then plunge at the plunge feed,
    /// mm. `None`: plunge from the clearance height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plunge_gap: Option<f64>,
    /// Home: where the program starts and, with `return_home`, ends. X and Y from X0 Y0; Z above
    /// the material top, mm.
    pub home_x: f64,
    pub home_y: f64,
    pub home_z: f64,
    pub return_home: bool,
    /// The laser's output settings. Kept whether or not the machine has a laser, as the design
    /// keeps its laser settings for every job.
    pub laser_setup: LaserSetup,
    /// The machine's X travel, mm. `None`: not known, so nothing is checked against it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub travel_x: Option<f64>,
    /// The machine's Y travel, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub travel_y: Option<f64>,
    /// The machine's Z travel, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub travel_z: Option<f64>,
    /// The fastest the spindle turns, rpm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rpm: Option<f64>,
    /// The fastest the machine feeds, mm/min.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_feed: Option<f64>,
    /// The head of several drills that go down together, beside the router's spindle. `None`: it
    /// has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drill_bank: Option<crate::MachineHead>,
    /// The rotary axis the work can be turned on. `None`: it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotary: Option<crate::MachineRotary>,
    /// The default tool library: its file name in the tool library folder, without
    /// `.json`. Several machines may share one. `None`: the design's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    /// That library's hidden id, which the machine links to it by; `library` is its name, shown,
    /// and the fallback when the folder holds no library with the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_id: Option<String>,
}

impl Default for Machine {
    /// The built-in defaults: the G-code half as [`MachineSetup::default`] and the laser half as
    /// [`LaserSetup::default`], the xTool D1 Pro's.
    fn default() -> Self {
        let m = MachineSetup::default();
        Machine {
            id: String::new(),
            name: String::new(),
            notes: String::new(),
            spindle: false,
            laser: false,
            dialect: m.dialect,
            units: None,
            tool_change: m.tool_change,
            spindle_start: m.spindle_start,
            spindle_delay_s: m.spindle_delay_s,
            change_spot: m.change_spot,
            change_spot_x: m.change_spot_x,
            change_spot_y: m.change_spot_y,
            safe_z: m.safe_z,
            plunge_gap: m.plunge_gap,
            home_x: m.home_x,
            home_y: m.home_y,
            home_z: m.home_z,
            return_home: m.return_home,
            laser_setup: LaserSetup::default(),
            travel_x: None,
            travel_y: None,
            travel_z: None,
            max_rpm: None,
            max_feed: None,
            drill_bank: None,
            rotary: None,
            library: None,
            library_id: None,
        }
    }
}

impl Machine {
    /// The G-code half as the design's CNC Setup, for the design's own checks and for a job
    /// that picks the machine. The model position stays with the job, so it is not the
    /// machine's to copy. A machine that pins no units reads `mm` here: the
    /// checks never read the units, and a pick gives the job's own units.
    pub fn machine_setup(&self) -> MachineSetup {
        MachineSetup {
            safe_z: self.safe_z,
            plunge_gap: self.plunge_gap,
            model_position: ModelPosition::GapAbove,
            model_gap: 0.0,
            home_x: self.home_x,
            home_y: self.home_y,
            home_z: self.home_z,
            return_home: self.return_home,
            units: self.units.unwrap_or_default(),
            tool_change: self.tool_change,
            spindle_delay_s: self.spindle_delay_s,
            spindle_start: self.spindle_start,
            dialect: self.dialect,
            change_spot: self.change_spot,
            change_spot_x: self.change_spot_x,
            change_spot_y: self.change_spot_y,
        }
    }

    /// Whether `name` — a machine name as a job holds it — is this machine: its id, or its name in
    /// any case. A machine the list no longer has is still named by its own name.
    pub fn is_named(&self, name: &str) -> bool {
        self.id == name.trim() || folded(&self.name) == folded(name)
    }
}

fn folded(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The library.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Machines {
    pub version: u32,
    pub machines: Vec<Machine>,
}

impl Default for Machines {
    fn default() -> Self {
        Machines { version: MACHINES_VERSION, machines: Vec::new() }
    }
}

impl Machines {
    /// Read and check a library file.
    pub fn parse(text: &str) -> Result<Machines, RoutingError> {
        let db: Machines = serde_json::from_str(text).map_err(|e| RoutingError(format!("the machine library can't be read: {e}")))?;
        if db.version > MACHINES_VERSION {
            return err(format!("the machine library is format {}, newer than this SolidCraft reads ({MACHINES_VERSION})", db.version));
        }
        db.check()?;
        Ok(Machines { version: MACHINES_VERSION, ..db })
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// A machine by id, else by its name (any case).
    pub fn find(&self, key: &str) -> Option<&Machine> {
        let key = key.trim();
        self.machines.iter().find(|m| m.id == key).or_else(|| self.machines.iter().find(|m| folded(&m.name) == folded(key)))
    }

    /// Take out the machine `id`. The designs that name it keep their own copy.
    pub fn remove(&mut self, id: &str) {
        self.machines.retain(|m| m.id != id);
    }

    /// Add the starter machines the library lacks, leaving every machine it has as it is. A
    /// starter whose id is here is the same machine and stays as it is here; one whose name
    /// another machine holds is left out. Returns the names added, and for each left out its name
    /// and the machine in its place.
    pub fn restore_starters(&mut self) -> (Vec<String>, Vec<(String, String)>) {
        let mut added = Vec::new();
        let mut skipped = Vec::new();
        for starter in starter_machines().machines {
            if self.machines.iter().any(|m| m.id == starter.id) {
                continue;
            }
            if let Some(held) = self.machines.iter().find(|m| folded(&m.name) == folded(&starter.name)) {
                skipped.push((starter.name.clone(), held.name.clone()));
                continue;
            }
            added.push(starter.name.clone());
            self.machines.push(starter);
        }
        (added, skipped)
    }

    /// What every library holds to, read or written: ids and names of one machine each, names and
    /// notes in range, a spindle or a laser, the settings within what [`MachineSetup::check`] and
    /// [`LaserSetup::check`] check, the limits above 0 and generous, and the tool library a file's
    /// name.
    pub fn check(&self) -> Result<(), RoutingError> {
        if self.machines.len() > MAX_MACHINES {
            return err(format!("the library keeps at most {MAX_MACHINES} machines"));
        }
        let mut ids = BTreeSet::new();
        let mut names: BTreeMap<String, &str> = BTreeMap::new();
        for m in &self.machines {
            check_machine(m)?;
            if !ids.insert(m.id.as_str()) {
                return err(format!("two machines share the id '{}'", m.id));
            }
            if let Some(first) = names.insert(folded(&m.name), &m.name) {
                return err(format!("the name '{}' is used twice: by {first} and {}", m.name.trim(), m.name));
            }
        }
        Ok(())
    }
}

fn check_machine(m: &Machine) -> Result<(), RoutingError> {
    if m.id.trim().is_empty() {
        return err("every machine needs an id");
    }
    if m.name.trim().is_empty() {
        return err("every machine needs a name");
    }
    if m.name.chars().count() > MAX_NAME {
        return err(format!("a machine's name is at most {MAX_NAME} characters"));
    }
    if m.notes.chars().count() > MAX_NOTES {
        return err(format!("{}: the notes are at most {MAX_NOTES} characters", m.name));
    }
    if !m.spindle && !m.laser {
        return err(format!("{}: a machine has a spindle, a laser or both", m.name));
    }
    // The G-code half, checked as the design's CNC Setup is checked. The machine's name goes
    // in front, so a library of several machines says which one is wrong.
    m.machine_setup().check().map_err(|e| RoutingError(format!("{}: {}", m.name, e.0)))?;
    // The laser's settings, checked as the design's LaserSetup is checked.
    m.laser_setup.check().map_err(|e| RoutingError(format!("{}: {e}", m.name)))?;
    for (v, what) in [
        (m.travel_x, "the X travel must be above 0 and at most 100000 mm"),
        (m.travel_y, "the Y travel must be above 0 and at most 100000 mm"),
        (m.travel_z, "the Z travel must be above 0 and at most 100000 mm"),
        (m.max_rpm, "the maximum spindle speed must be above 0 and at most 100000 rpm"),
        (m.max_feed, "the maximum feed must be above 0 and at most 100000 mm/min"),
    ] {
        if let Some(v) = v
            && !(v.is_finite() && v > 0.0 && v <= MAX_LIMIT)
        {
            return err(format!("{}: {what}", m.name));
        }
    }
    if let Some(head) = &m.drill_bank {
        if !m.spindle {
            return err(format!("{}: only a machine with a spindle has a drill head", m.name));
        }
        head.check().map_err(|e| RoutingError(format!("{}: {}", m.name, e.0)))?;
    }
    if let Some(rotary) = &m.rotary {
        if !m.spindle {
            return err(format!("{}: only a machine with a spindle cuts on a rotary axis", m.name));
        }
        rotary.check().map_err(|e| RoutingError(format!("{}: {}", m.name, e.0)))?;
    }
    if let Some(lib) = &m.library {
        let lib = lib.trim();
        if lib.is_empty() {
            return err(format!("{}: the tool library's name can't be empty", m.name));
        }
        if lib.contains('/') || lib.contains('\\') {
            return err(format!("{}: the tool library is a file's name, not a path", m.name));
        }
        if lib.to_ascii_lowercase().ends_with(".json") {
            return err(format!("{}: the tool library's name is given without .json", m.name));
        }
    }
    Ok(())
}

/// The machines the library is made with: today's built-in defaults, one router and one laser.
///
/// The generic GRBL router holds [`MachineSetup::default`]; the xTool D1 Pro holds
/// [`LaserSetup::default`] over it, the settings a GRBL-family controller in laser mode (`$32=1`)
/// reads. A job picks either by name; the designs made before the library keep the built-in
/// defaults of their own.
pub fn starter_machines() -> Machines {
    let router = Machine {
        id: crate::starter_ids::machine::GENERIC_GRBL_ROUTER.into(),
        name: "Generic GRBL router".into(),
        notes: "Any GRBL-family router — Shapeoko, Onefinity, LongMill, X-Carve and the like — at the built-in defaults.".into(),
        spindle: true,
        ..Machine::default()
    };
    let d1 = Machine {
        id: crate::starter_ids::machine::XTOOL_D1_PRO.into(),
        name: "xTool D1 Pro".into(),
        notes: "The diode laser at its defaults: S 1000 at full power, M4, M17, back home at the end. Any GRBL-family controller in laser \
                mode ($32=1) reads the same settings."
            .into(),
        laser: true,
        ..Machine::default()
    };
    Machines { version: MACHINES_VERSION, machines: vec![router, d1] }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::starter_ids::machine::{GENERIC_GRBL_ROUTER, XTOOL_D1_PRO};

    #[test]
    fn the_starter_set_passes_its_own_checks_and_reads_back() {
        let db = starter_machines();
        db.check().unwrap();
        assert_eq!(db.machines.len(), 2);
        assert_eq!(Machines::parse(&db.to_text()).unwrap(), db);
        // The router is the built-in G-code defaults; the laser adds the D1 Pro's laser settings.
        let router = db.find("Generic GRBL router").unwrap();
        assert_eq!(router.machine_setup(), MachineSetup::default());
        assert_eq!(router.laser_setup, LaserSetup::default());
        // Both starters follow the job's units, as a design with no CNC Setup does today.
        assert!(router.units.is_none(), "the starter holds today's built-in defaults");
        let d1 = db.find(XTOOL_D1_PRO).unwrap();
        assert!((d1.spindle, d1.laser) == (false, true));
        assert!(d1.units.is_none());
        assert_eq!(d1.laser_setup.s_max, 1000.0);
    }

    #[test]
    fn a_machine_is_found_by_its_id_and_name_in_any_case() {
        let db = starter_machines();
        for (key, id) in [
            (XTOOL_D1_PRO, XTOOL_D1_PRO),
            (" XTOOL D1 PRO ", XTOOL_D1_PRO),
            (GENERIC_GRBL_ROUTER, GENERIC_GRBL_ROUTER),
            ("Generic GRBL ROUTER", GENERIC_GRBL_ROUTER),
        ] {
            assert_eq!(db.find(key).map(|m| m.id.as_str()), Some(id), "{key}");
        }
        assert!(db.find("Unobtainium").is_none());
    }

    #[test]
    fn a_broken_library_is_refused_with_the_reason() {
        let refused = |change: &dyn Fn(&mut Machines)| {
            let mut db = starter_machines();
            change(&mut db);
            Machines::parse(&db.to_text()).unwrap_err().to_string()
        };
        assert!(refused(&|d| d.machines[1].name = "generic grbl router".into()).contains("used twice"));
        assert!(refused(&|d| d.machines[1].id = GENERIC_GRBL_ROUTER.into()).contains("share the id"));
        assert!(
            refused(&|d| {
                d.machines[0].spindle = false;
            })
            .contains("spindle, a laser or both")
        );
        // The machine's name goes in front of the design's own check's words too.
        assert!(refused(&|d| d.machines[0].safe_z = 0.0).contains("Generic GRBL router: safe Z"));
        assert!(refused(&|d| d.machines[0].plunge_gap = Some(-1.0)).contains("plunge gap"));
        assert!(refused(&|d| d.machines[0].home_z = 0.0).contains("home Z"));
        assert!(
            refused(&|d| {
                d.machines[0].dialect = Dialect::Marlin;
                d.machines[0].tool_change = ToolChange::M6;
            })
            .contains("no tool change command")
        );
        assert!(refused(&|d| d.machines[0].spindle_delay_s = 601.0).contains("spindle wait"));
        assert!(refused(&|d| d.machines[1].laser_setup.s_max = 0.5).contains("full-power S"));
        assert!(refused(&|d| d.machines[0].travel_x = Some(0.0)).contains("X travel"));
        assert!(refused(&|d| d.machines[0].max_rpm = Some(-5.0)).contains("spindle speed"));
        assert!(refused(&|d| d.machines[0].library = Some("a/b".into())).contains("not a path"));
        assert!(refused(&|d| d.machines[0].library = Some("tools.json".into())).contains("without .json"));
        assert!(refused(&|d| d.machines[0].name = " ".into()).contains("needs a name"));
        assert!(refused(&|d| d.machines[0].name = "n".repeat(65)).contains("at most 64"));
        assert!(refused(&|d| d.machines[0].notes = "n".repeat(4_001)).contains("at most 4000"));
        assert!(refused(&|d| d.version = 2).contains("newer"));
        assert!(Machines::parse("").is_err(), "an empty file is a broken one, not an empty library");
    }

    #[test]
    fn restoring_adds_only_what_is_missing_and_changes_nothing_else() {
        let mut db = starter_machines();
        db.remove(GENERIC_GRBL_ROUTER);
        db.remove(XTOOL_D1_PRO);
        db.machines.push(Machine { id: "shop-d1".into(), name: "xTool D1 Pro".into(), laser: true, notes: "mine".into(), ..Machine::default() });
        let (added, skipped) = db.restore_starters();
        assert_eq!(added, ["Generic GRBL router"]);
        assert_eq!(skipped, [("xTool D1 Pro".to_string(), "xTool D1 Pro".to_string())], "its name is the user's machine's");
        assert_eq!(db.machines[0].notes, "mine");
        db.check().unwrap();
        assert_eq!(db.restore_starters().0, Vec::<String>::new());
    }

    /// The G-code half of a machine is the design's CNC Setup field for field, so a job that
    /// picks a machine copies one into the other. A machine that follows the job's units reads
    /// `mm` in the setup, which the checks never read.
    #[test]
    fn a_machines_setup_carries_every_g_code_field() {
        let m = Machine {
            safe_z: 3.0,
            plunge_gap: Some(1.0),
            home_x: -5.0,
            home_y: 10.0,
            home_z: 25.0,
            return_home: false,
            units: Some(Units::Inch),
            tool_change: ToolChange::M6,
            spindle_delay_s: 2.5,
            spindle_start: Some(SpindleStart::Wait),
            dialect: Dialect::LinuxCnc,
            ..Machine::default()
        };
        let s = m.machine_setup();
        assert_eq!(
            s,
            MachineSetup {
                safe_z: 3.0,
                plunge_gap: Some(1.0),
                home_x: -5.0,
                home_y: 10.0,
                home_z: 25.0,
                return_home: false,
                units: Units::Inch,
                tool_change: ToolChange::M6,
                spindle_delay_s: 2.5,
                spindle_start: Some(SpindleStart::Wait),
                dialect: Dialect::LinuxCnc,
                ..MachineSetup::default()
            }
        );
        assert_eq!(Machine { units: None, ..Machine::default() }.machine_setup().units, Units::Mm);
    }
}
