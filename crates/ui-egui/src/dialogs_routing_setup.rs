//! Job Setup and CNC Setup (`routing.job_setup`, `routing.machine_setup`): the routing job's
//! material and zero, and the machine it is cut on, in one form each. The form opens on what the
//! design holds, read through the command itself, or on the engine's defaults for a design that
//! has no setup yet; OK sends every field the form shows, so the job is exactly what the form
//! says. A row that only matters with another choice (the offset, the second side) shows with it.
//! Lengths are held in mm and shown in the Job Setup's units — the form's own Units choice here,
//! the job's in the CNC Setup (whose own Units is the G-code's) — fractions and inch
//! expressions included (the kit's length field parses them); the commands take mm.
//!
//! The CNC Setup picks the job's machine from the user's list: picking one fills every row from
//! it, and OK sends the pick with only the rows changed since, which the job then holds as its own.
//! A row the job holds as its own is marked, with Reset to machine; the form's machine actions run
//! their commands from [`crate::routing_machine_pick`].

use serde_json::{Map, Value, json};
use solidcraft_engine::doc::routing_place::shown_setup;
use solidcraft_ui_text::tr;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::routing_machine_pick::{Choices, Link, MachineUi};
use crate::selection::SelInput;
use crate::tool_form::{Content, Field, Numeric};
use solidcraft_engine::schema::routing::MachineState;

pub const JOB: &str = "routing.job_setup";
pub const MACHINE: &str = "routing.machine_setup";

/// What a row edits, and how the engine takes it.
#[derive(Clone, Copy, Debug)]
enum Input {
    /// A length, more than zero: held in mm, shown in the units above.
    Positive,
    /// A length or a position, any sign: held in mm, shown in the units above.
    Signed,
    /// A length, 0 or more: held in mm, shown in the units above.
    Length,
    /// Seconds, 0 to 600.
    Seconds,
    /// A plain number in a range (a laser's full-power S).
    Number(f64, f64),
    /// One of the engine's values, each with its label key (or a name that is not translated,
    /// a controller's).
    Choice(&'static [(&'static str, &'static str)]),
    Toggle,
}

/// When a row is shown: always, or only with a toggle on or off or a choice made.
#[derive(Clone, Copy, Debug)]
enum Shown {
    Always,
    With(&'static str),
    Without(&'static str),
    WhenIs(&'static str, &'static str),
    /// A laser's setting: only while the design has a laser.
    Laser,
}

/// One row: the engine's key, its label key and its input.
#[derive(Clone, Copy, Debug)]
struct Row {
    key: &'static str,
    label: &'static str,
    input: Input,
    shown: Shown,
}

const fn row(key: &'static str, label: &'static str, input: Input) -> Row {
    Row { key, label, input, shown: Shown::Always }
}

const JOB_TYPES: &[(&str, &str)] = &[("single_sided", "routing.setup.single_sided"), ("double_sided", "routing.setup.double_sided")];
const JOB_UNITS: &[(&str, &str)] = &[("mm", "routing.setup.mm"), ("in", "routing.setup.inch")];
const DATUMS: &[(&str, &str)] = &[
    ("lower_left", "routing.setup.lower_left"),
    ("lower_right", "routing.setup.lower_right"),
    ("upper_left", "routing.setup.upper_left"),
    ("upper_right", "routing.setup.upper_right"),
    ("center", "routing.setup.centre"),
];
const Z_ZEROS: &[(&str, &str)] = &[("surface", "routing.setup.material_top"), ("bed", "routing.setup.machine_bed")];
const FLIPS: &[(&str, &str)] = &[("end_over_end", "routing.setup.end_over_end"), ("side_over_side", "routing.setup.side_over_side")];
const RESOLUTIONS: &[(&str, &str)] =
    &[("standard", "routing.setup.standard"), ("high", "routing.setup.high"), ("very_high", "routing.setup.very_high")];
const GCODE_UNITS: &[(&str, &str)] = &[("mm", "routing.setup.mm"), ("inch", "routing.setup.inch")];
const TOOL_CHANGES: &[(&str, &str)] = &[("pause", "routing.setup.pause"), ("m6", "routing.setup.m6")];
const SPINDLE_STARTS: &[(&str, &str)] = &[("pause", "routing.setup.pause"), ("wait", "routing.setup.wait"), ("none", "routing.setup.go_on")];
/// Controllers go by their own names, in every language.
const DIALECTS: &[(&str, &str)] = &[("grbl", "GRBL"), ("mach", "Mach"), ("masso", "Masso"), ("linux_cnc", "LinuxCNC"), ("marlin", "Marlin")];

/// The Job Setup's rows, in the form's order. The 3D model's place in the material is the
/// CNC Setup's; a job that holds its own keeps it, as the form never sends it.
const JOB_ROWS: &[Row] = &[
    row("job_type", "routing.setup.job_type", Input::Choice(JOB_TYPES)),
    row("units", "ui.units", Input::Choice(JOB_UNITS)),
    row("fit_to_part", "routing.setup.fit_to_part", Input::Toggle),
    Row { shown: Shown::Without("fit_to_part"), ..row("width", "ui.width", Input::Positive) },
    Row { shown: Shown::Without("fit_to_part"), ..row("height", "ui.height", Input::Positive) },
    row("thickness", "ui.thickness", Input::Positive),
    Row { shown: Shown::Without("fit_to_part"), ..row("x", "routing.setup.x", Input::Signed) },
    Row { shown: Shown::Without("fit_to_part"), ..row("y", "routing.setup.y", Input::Signed) },
    row("datum", "routing.setup.datum", Input::Choice(DATUMS)),
    row("use_offset", "routing.setup.use_offset", Input::Toggle),
    Row { shown: Shown::With("use_offset"), ..row("offset_x", "routing.setup.offset_x", Input::Signed) },
    Row { shown: Shown::With("use_offset"), ..row("offset_y", "routing.setup.offset_y", Input::Signed) },
    row("z_zero", "routing.setup.z_zero", Input::Choice(Z_ZEROS)),
    Row { shown: Shown::WhenIs("job_type", "double_sided"), ..row("flip", "routing.setup.flip", Input::Choice(FLIPS)) },
    Row { shown: Shown::WhenIs("job_type", "double_sided"), ..row("zero_same_side", "routing.setup.zero_same_side", Input::Toggle) },
    row("resolution", "routing.setup.resolution", Input::Choice(RESOLUTIONS)),
];

/// The CNC Setup's rows. The plunge height is left as the design holds it (none: the
/// clearance), as the form never sends it.
const MACHINE_ROWS: &[Row] = &[
    row("safe_z", "routing.setup.safe_z", Input::Positive),
    row("home_x", "routing.setup.home_x", Input::Signed),
    row("home_y", "routing.setup.home_y", Input::Signed),
    row("home_z", "routing.setup.home_z", Input::Positive),
    row("return_home", "routing.setup.return_home", Input::Toggle),
    row("units", "routing.setup.gcode_units", Input::Choice(GCODE_UNITS)),
    row("dialect", "routing.setup.dialect", Input::Choice(DIALECTS)),
    row("tool_change", "routing.setup.tool_change", Input::Choice(TOOL_CHANGES)),
    // Where the tool is changed: over material nothing cuts, so the new tool is zeroed on it.
    row("change_spot", "routing.setup.change_spot", Input::Toggle),
    Row { shown: Shown::With("change_spot"), ..row("change_spot_x", "routing.setup.change_spot_x", Input::Length) },
    Row { shown: Shown::With("change_spot"), ..row("change_spot_y", "routing.setup.change_spot_y", Input::Length) },
    row("spindle_start", "routing.setup.spindle_start", Input::Choice(SPINDLE_STARTS)),
    Row { shown: Shown::WhenIs("spindle_start", "wait"), ..row("spindle_delay_s", "routing.setup.spindle_delay", Input::Seconds) },
    // The laser's own settings, sent as `laser`.
    Row { shown: Shown::Laser, ..row("laser.s_max", "routing.setup.laser_s_max", Input::Number(1.0, 100_000.0)) },
    Row { shown: Shown::Laser, ..row("laser.dynamic_power", "routing.setup.laser_dynamic_power", Input::Toggle) },
    Row { shown: Shown::Laser, ..row("laser.enable_steppers", "routing.setup.laser_steppers", Input::Toggle) },
    Row { shown: Shown::Laser, ..row("laser.air_assist_codes", "routing.setup.laser_air_assist", Input::Toggle) },
    Row { shown: Shown::Laser, ..row("laser.return_home", "routing.setup.laser_return_home", Input::Toggle) },
];

/// The spindle's rows: hidden for a machine with no spindle.
const SPINDLE_ROWS: &[&str] = &["tool_change", "change_spot", "change_spot_x", "change_spot_y", "spindle_start", "spindle_delay_s"];

/// The laser's defaults, for a design with none saved: the model's own (`LaserSetup::default`),
/// under the names the command takes, so the two cannot differ.
fn laser_defaults() -> Map<String, Value> {
    serde_json::to_value(solidcraft_engine::feature_routing::LaserSetup::default()).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// Whether the design has a laser: a laser tool, a laser toolpath, or laser settings saved.
pub(crate) fn has_laser(app: &SolveApp) -> bool {
    app.session.doc.routing.as_ref().is_some_and(|r| {
        r.setup.laser.is_some()
            || r.tools.tools.iter().any(|t| t.geometry.kind == solidcraft_engine::feature_routing::ToolKind::Laser)
            || r.job.toolpaths.iter().any(|tp| {
                matches!(
                    tp.kind,
                    solidcraft_engine::feature_routing::Kind::LaserProfile(_) | solidcraft_engine::feature_routing::Kind::LaserPicture(_)
                )
            })
    })
}

/// A row's value as the form holds it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Slot {
    Number(f64),
    Choice(usize),
    Toggle(bool),
}

/// The form: which setup, a value for each of its rows, and the name beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct RoutingSetup {
    pub machine: bool,
    slots: Vec<Slot>,
    /// The material name (Job Setup) or the machine name (CNC Setup); empty clears it.
    pub name: String,
    /// The CNC Setup shows and sends the laser's settings: the machine has a laser, or, with
    /// no machine known, the design has one.
    pub(crate) laser: bool,
    /// The CNC Setup shows the spindle's rows (tool change, spindle start and wait): no machine
    /// known, or one with a spindle.
    pub(crate) spindle: bool,
    /// The user's machines, for the picker, as read when the form opened or a machine command ran.
    pub(crate) machines: Vec<MachineState>,
    /// The job's machine against that list, as `routing.machine_setup` reported it.
    pub(crate) link: Option<Link>,
    /// The machine picked in this form, by id: OK sends it as `machine`.
    pub(crate) picked: Option<String>,
    /// The rows as the pick filled them: OK sends only the rows changed since, the job's own.
    pub(crate) filled: Option<Vec<Slot>>,
    /// The machine buttons pressed, run by [`crate::routing_machine_pick::tick`].
    pub(crate) machine_ui: MachineUi,
    /// Every row as the form opened: Update leaves the ones changed since.
    opened: Vec<Slot>,
    /// Each row's machine value, once Reset or Update put it there: OK leaves the row out while it
    /// is still that, and the machine's own value stands.
    back: Vec<Option<Slot>>,
    /// The rows reset, and whether the machine's changes were taken: OK's `reset` and `update`.
    reset_keys: Vec<&'static str>,
    updated: bool,
}

impl RoutingSetup {
    fn rows(&self) -> &'static [Row] {
        if self.machine { MACHINE_ROWS } else { JOB_ROWS }
    }

    fn command(&self) -> &'static str {
        if self.machine { MACHINE } else { JOB }
    }

    fn name_key(&self) -> &'static str {
        if self.machine { "machine_name" } else { "material_name" }
    }

    /// The form on `state`, the command's own reading of the setup (`job` or `machine` and the
    /// name); a setup the design does not have yet opens on the engine's defaults.
    fn from_state(machine: bool, state: &Value) -> Self {
        let (part, name) = if machine { ("machine", "machine_name") } else { ("job", "material_name") };
        let defaults = if machine { machine_defaults() } else { job_defaults() };
        let held = state.get(part).and_then(Value::as_object);
        let rows = if machine { MACHINE_ROWS } else { JOB_ROWS };
        let laser = laser_defaults();
        let slots: Vec<Slot> = rows
            .iter()
            .map(|r| {
                if let Some(key) = r.key.strip_prefix("laser.") {
                    let value = state.get("laser").and_then(|l| l.get(key)).filter(|v| !v.is_null()).or_else(|| laser.get(key));
                    return slot(r, value, None);
                }
                let value = held.and_then(|h| h.get(r.key)).filter(|v| !v.is_null()).or_else(|| defaults.get(r.key));
                slot(r, value, held)
            })
            .collect();
        Self {
            machine,
            name: state.get(name).and_then(Value::as_str).unwrap_or_default().to_string(),
            laser: false,
            spindle: true,
            machines: Vec::new(),
            link: None,
            picked: None,
            filled: None,
            opened: slots.clone(),
            slots,
            back: vec![None; rows.len()],
            reset_keys: Vec::new(),
            updated: false,
            machine_ui: MachineUi { resets: vec![false; rows.len()], ..MachineUi::default() },
        }
    }

    /// The engine keys of the rows, in the form's order.
    pub(crate) fn row_keys(&self) -> Vec<&'static str> {
        self.rows().iter().map(|r| r.key).collect()
    }

    /// The machine the form is on: the one picked here, else the list's machine the job links to.
    pub(crate) fn known(&self) -> Option<&MachineState> {
        let id = self.picked.as_deref().or_else(|| self.linked().and_then(|l| l.id.as_deref()))?;
        self.machines.iter().find(|m| m.id == id)
    }

    /// The job's link to a machine of the list, while the form is still on it: another pick, No
    /// machine among them, leaves it.
    fn linked(&self) -> Option<&Link> {
        self.link.as_ref().filter(|l| l.in_list && self.picked.is_none() && !self.name.trim().is_empty())
    }

    /// Put the rows `which` takes back to the machine's values, in the form only: OK writes them.
    pub(crate) fn reset(&mut self, which: impl Fn(&str) -> bool, job_units: &str) {
        let Some(m) = self.known().cloned() else { return };
        let keys: Vec<&'static str> = self.row_keys().into_iter().filter(|k| which(k) && self.overridden(k)).collect();
        for key in keys {
            self.take_row(&m, key, job_units);
            self.reset_keys.push(key);
        }
    }

    /// Bring the machine's values as they are now to every row the job does not hold as its own
    /// and that was not changed in the form, in the form only: OK writes them.
    pub(crate) fn update(&mut self, job_units: &str) {
        let Some(m) = self.known().cloned() else { return };
        for (i, key) in self.row_keys().into_iter().enumerate() {
            if !self.overridden(key) && self.opened.get(i) == self.slots.get(i) {
                self.take_row(&m, key, job_units);
            }
        }
        self.updated = true;
    }

    /// The row `key` as the machine has it, left out of what OK sends while it is still that.
    fn take_row(&mut self, m: &MachineState, key: &str, job_units: &str) {
        let Some((i, row)) = self.rows().iter().enumerate().find(|(_, r)| r.key == key) else { return };
        if let (Some(value), Some(at), Some(back)) = (machine_slot(m, row, job_units), self.slots.get_mut(i), self.back.get_mut(i)) {
            *at = value.clone();
            *back = Some(value);
        }
    }

    /// The rows that follow the machine: the laser's with a laser, the spindle's with a spindle;
    /// with no machine known, the laser's while the design has a laser and the spindle's.
    pub(crate) fn follow_machine(&mut self, design_has_laser: bool) {
        let (laser, spindle) = self.known().map_or((design_has_laser, true), |m| (m.laser, m.spindle));
        self.laser = laser;
        self.spindle = spindle;
    }

    /// Pick `id` from the list: every row filled from the machine — the G-code units the job's
    /// (`job_units`, `mm` or `inch`) where the machine pins none — and its name.
    pub(crate) fn pick(&mut self, id: &str, job_units: &str) {
        let Some(m) = self.machines.iter().find(|m| m.id == id).cloned() else { return };
        for (r, at) in MACHINE_ROWS.iter().zip(self.slots.iter_mut()) {
            if let Some(value) = machine_slot(&m, r, job_units) {
                *at = value;
            }
        }
        self.leave_link();
        self.name = m.name.clone();
        self.picked = Some(m.id.clone());
        self.filled = Some(self.slots.clone());
        self.laser = m.laser;
        self.spindle = m.spindle;
    }

    /// The resets and the update waiting for OK belong to the machine the form was on.
    fn leave_link(&mut self) {
        self.back.fill(None);
        self.reset_keys.clear();
        self.updated = false;
    }

    /// The form's settings as `routing.machine.add` and `routing.machine.edit` take them.
    pub(crate) fn settings(&self) -> Map<String, Value> {
        crate::routing_machine_pick::settings_of(self.rows().iter().zip(&self.slots).map(|(r, s)| (r.key, slot_value(Some(r), s))))
    }

    /// Whether the row is one the job holds as its own: a setting that differs from the machine's,
    /// as the link reports it. Not while a pick in this form waits for OK, nor once it was reset.
    fn overridden(&self, key: &str) -> bool {
        !self.reset_keys.contains(&key) && self.linked().is_some_and(|l| l.overrides.iter().any(|o| *o == key.replace('.', "_")))
    }

    fn value_of(&self, key: &str) -> Option<Value> {
        let i = self.rows().iter().position(|r| r.key == key)?;
        self.slots.get(i).map(|s| slot_value(self.rows().get(i), s))
    }

    fn shown(&self, r: &Row) -> bool {
        match r.shown {
            Shown::Always => true,
            Shown::With(key) => self.value_of(key) == Some(Value::Bool(true)),
            Shown::Without(key) => self.value_of(key) == Some(Value::Bool(false)),
            Shown::WhenIs(key, value) => self.value_of(key).as_ref().and_then(Value::as_str) == Some(value),
            Shown::Laser => self.laser,
        }
    }

    /// Whether a row shows: its own rule, and the spindle's rows only with a spindle.
    fn visible(&self, r: &Row) -> bool {
        if self.machine && !self.spindle && SPINDLE_ROWS.contains(&r.key) {
            return false;
        }
        self.shown(r)
    }

    /// The parameters OK sends: every row shown, and the name. A machine picked in the form is
    /// sent as `machine`, with only the rows changed since the pick filled them: the job's own.
    pub fn params(&self) -> Result<Value, String> {
        let mut p = Map::new();
        if let Some(id) = &self.picked {
            p.insert("machine".into(), json!(id));
        }
        for (i, (r, s)) in self.rows().iter().zip(&self.slots).enumerate() {
            if !self.visible(r) {
                continue;
            }
            if self.picked.is_some() && self.filled.as_ref().and_then(|f| f.get(i)) == Some(s) {
                continue;
            }
            let back = self.back.get(i).and_then(Option::as_ref);
            if back == Some(s) {
                continue;
            }
            // On a machine, a row left as it opened keeps following it: sending what the form shows
            // for a setting the machine leaves open would make it the job's own.
            if back.is_none() && self.linked().is_some() && self.opened.get(i) == Some(s) {
                continue;
            }
            if let Slot::Number(v) = s
                && !v.is_finite()
            {
                return Err(tr!("routing.setup.not_a_number", field = tr(r.label)));
            }
            if let Some(key) = r.key.strip_prefix("laser.") {
                let laser = p.entry("laser").or_insert_with(|| Value::Object(Map::new()));
                if let Value::Object(laser) = laser {
                    laser.insert(key.into(), slot_value(Some(r), s));
                }
                continue;
            }
            p.insert(r.key.into(), slot_value(Some(r), s));
        }
        // The machine's values the form took, by the command's own reset and update: they also
        // bring the design's copy of the machine along.
        if self.updated {
            p.insert("update".into(), Value::Bool(true));
        }
        if !self.reset_keys.is_empty() {
            p.insert("reset".into(), self.reset_keys.iter().map(|k| json!(k.replace('.', "_"))).collect());
        }
        // A pick names the job's machine itself.
        if self.picked.is_none() {
            p.insert(self.name_key().into(), Value::String(self.name.trim().to_string()));
        }
        Ok(Value::Object(p))
    }
}

/// A row's slot as the machine has it: the G-code units are the job's (`job_units`, `mm` or `inch`)
/// where the machine pins none. `None` for a row the machine does not say.
fn machine_slot(m: &MachineState, r: &Row, job_units: &str) -> Option<Slot> {
    let machine = serde_json::to_value(m).ok()?;
    let obj = machine.as_object()?;
    let value = if let Some(k) = r.key.strip_prefix("laser.") {
        obj.get("laser_setup").and_then(|l| l.get(k)).cloned()
    } else if r.key == "units" {
        Some(obj.get("units").filter(|u| !u.is_null()).cloned().unwrap_or_else(|| json!(job_units)))
    } else {
        obj.get(r.key).cloned()
    };
    if value.as_ref().is_none_or(Value::is_null) && r.key != "spindle_start" {
        return None;
    }
    Some(slot(r, value.as_ref().filter(|v| !v.is_null()), Some(obj)))
}

/// The engine's defaults for a design with no Job Setup (`JobSetup::default`); the test
/// `a_new_designs_form_opens_on_the_engines_defaults` keeps them the engine's. One differs: the
/// form opens a new job with Size to part off, so the material's size shows until the user hides
/// it. The command run without a size still fits the part.
fn job_defaults() -> Map<String, Value> {
    let v = json!({
        "job_type": "single_sided", "units": "mm", "width": 300.0, "height": 200.0, "thickness": 18.0,
        "x": 0.0, "y": 0.0, "fit_to_part": false, "datum": "lower_left", "use_offset": false, "offset_x": 0.0, "offset_y": 0.0,
        "z_zero": "surface", "zero_same_side": false, "flip": "end_over_end", "resolution": "standard",
    });
    v.as_object().cloned().unwrap_or_default()
}

/// The engine's defaults for a design with no CNC Setup (`MachineSetup::default`).
fn machine_defaults() -> Map<String, Value> {
    let v = json!({
        "safe_z": 5.0, "home_x": 0.0, "home_y": 0.0, "home_z": 20.0, "return_home": true, "units": "mm",
        "dialect": "grbl", "tool_change": "pause", "spindle_start": "pause", "spindle_delay_s": 0.0,
        "change_spot": true, "change_spot_x": 25.4, "change_spot_y": 25.4,
    });
    v.as_object().cloned().unwrap_or_default()
}

/// A row's slot from a value. The spindle's start, when the setup does not say, is what the
/// engine does: wait when there is a delay, else pause.
fn slot(r: &Row, value: Option<&Value>, held: Option<&Map<String, Value>>) -> Slot {
    match r.input {
        Input::Positive | Input::Signed | Input::Length | Input::Seconds | Input::Number(..) => {
            Slot::Number(value.and_then(Value::as_f64).unwrap_or(0.0))
        }
        Input::Toggle => Slot::Toggle(value.and_then(Value::as_bool).unwrap_or(false)),
        Input::Choice(options) => {
            let mut name = value.and_then(Value::as_str);
            if r.key == "spindle_start" && held.is_some_and(|h| h.get("spindle_start").is_none_or(Value::is_null)) {
                let delay = held.and_then(|h| h.get("spindle_delay_s")).and_then(Value::as_f64).unwrap_or(0.0);
                name = Some(if delay > 0.0 { "wait" } else { "pause" });
            }
            Slot::Choice(options.iter().position(|(v, _)| Some(*v) == name).unwrap_or(0))
        }
    }
}

fn slot_value(r: Option<&Row>, s: &Slot) -> Value {
    match (r.map(|r| r.input), s) {
        (Some(Input::Choice(options)), Slot::Choice(i)) => options.get(*i).map_or(Value::Null, |(v, _)| Value::String((*v).into())),
        (_, Slot::Number(v)) => json!(v),
        (_, Slot::Toggle(b)) => Value::Bool(*b),
        (_, Slot::Choice(_)) => Value::Null,
    }
}

/// The form a ribbon click opens, on the setup as the design holds it. The design's setup is
/// saved under the commands' own names (`job`, `machine`, their fields and values, and the
/// names beside them), so it reads as the commands read it, without running one.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    let machine = match id {
        JOB => false,
        MACHINE => true,
        _ => return None,
    };
    let setup = app.session.doc.routing.as_ref().map(|r| {
        // With the material's box, so turning Size to part off starts from the part's.
        let mut setup = shown_setup(&app.session.model.state(), &app.session.doc.canvases, &r.setup, &r.job, &app.session.hidden_body_names());
        if let Some(job) = setup.job.as_mut() {
            job.fit_to_part = Some(job.fitted());
        }
        setup
    });
    let state = setup.and_then(|s| serde_json::to_value(s).ok()).unwrap_or(Value::Null);
    let mut form = RoutingSetup::from_state(machine, &state);
    form.laser = machine && has_laser(app);
    if machine {
        form.machines = app.routing_machines.clone();
        form.link = app.routing_machine_link.clone();
        form.follow_machine(has_laser(app));
        form.opened = form.slots.clone();
    }
    Some((Kind::RoutingSetup(form), vec![]))
}

pub fn command_id(s: &RoutingSetup) -> &'static str {
    s.command()
}

pub fn title(s: &RoutingSetup) -> &'static str {
    if s.machine { "cmd.routing.machine_setup" } else { "cmd.routing.job_setup" }
}

/// The job's units as the G-code's (`mm` or `inch`): what a machine that pins no units takes.
pub(crate) fn job_gcode_units(app: &SolveApp) -> &'static str {
    match app.session.doc.routing.as_ref().and_then(|r| r.setup.job.as_ref()).map(|j| j.units) {
        Some(solidcraft_engine::feature_routing::JobUnits::In) => "inch",
        _ => "mm",
    }
}

/// The unit the length rows show and take their entries in: the Job Setup form's own Units choice —
/// the form holds millimetres, so switching it converts every length still in the form — or, for
/// the CNC Setup, the Job Setup's: the CNC Setup's own Units is the G-code's, not the
/// lengths'.
fn length_units(app: &SolveApp, s: &RoutingSetup) -> &'static str {
    if s.machine {
        let units = app.session.doc.routing.as_ref().map_or_default(|r| r.setup.job.as_ref().map_or_default(|j| j.units));
        match units {
            solidcraft_engine::feature_routing::JobUnits::Mm => "mm",
            solidcraft_engine::feature_routing::JobUnits::In => "in",
        }
    } else {
        match s.value_of("units").as_ref().and_then(Value::as_str) {
            Some("in") => "in",
            _ => "mm",
        }
    }
}

/// The form's rows. Labels and choices are translated once per frame, before the rows borrow
/// the values they edit.
pub fn rows(app: &SolveApp, host: &mut impl ToolBody, s: &mut RoutingSetup) {
    let rows = s.rows();
    let units = length_units(app, s);
    let decimals = app.preferences.length_decimals;
    let shown: Vec<bool> = rows.iter().map(|r| s.visible(r)).collect();
    // A row the job holds as its own reads so, with Reset to machine under it.
    let marked: Vec<bool> = rows.iter().map(|r| s.machine && s.overridden(r.key)).collect();
    let labels: Vec<String> = rows
        .iter()
        .zip(&marked)
        .map(|(r, m)| if *m { tr!("routing_machine_setup.overridden", label = tr(r.label)) } else { tr(r.label).to_string() })
        .collect();
    let options: Vec<Vec<&str>> = rows
        .iter()
        .map(|r| match r.input {
            Input::Choice(o) if std::ptr::eq(o, DIALECTS) => o.iter().map(|(_, label)| *label).collect(),
            Input::Choice(o) => o.iter().map(|(_, key)| tr(*key)).collect(),
            _ => Vec::new(),
        })
        .collect();
    let prefix = if s.machine { "dialog:routing_machine:" } else { "dialog:routing_job:" };
    let targets: Vec<String> = rows.iter().map(|r| format!("{prefix}{}", r.key)).collect();
    let reset_ids: Vec<String> = rows.iter().map(|r| format!("reset_{}", r.key)).collect();
    let reset_targets: Vec<String> = rows.iter().map(|r| format!("{prefix}reset:{}", r.key)).collect();
    let reset_label = tr!("routing_machine_setup.reset_row");
    let name_label = tr(if s.machine { "routing.setup.machine_name" } else { "routing.setup.material_name" });
    let name_key = s.name_key();
    let name_target = format!("{prefix}{name_key}");
    let choices = crate::routing_material_pick::Choices::new(&app.routing_materials, &[&s.name], true);
    let names: Vec<&str> = choices.labels.iter().map(String::as_str).collect();
    let headings: Vec<(usize, &str)> = choices.headings.iter().map(|(at, heading)| (*at, heading.as_str())).collect();
    let opened = choices.place(&s.name).unwrap_or(0);
    let mut picked = opened;
    // The CNC Setup's machine, read before the rows borrow the form.
    let machines = Choices::new(&s.machines, &s.name);
    let machine_labels: Vec<&str> = machines.labels.iter().map(String::as_str).collect();
    let linked = s.linked().and_then(|l| l.id.clone());
    let machine_opened = machines.place(s.picked.as_deref(), linked.as_deref(), &s.name);
    let mut machine_picked = machine_opened;
    let in_list = s.known().is_some();
    let on_link = s.picked.is_none();
    let orphan = on_link && !s.name.trim().is_empty() && !s.link.as_ref().is_some_and(|l| l.in_list);
    let changed = !s.updated && s.linked().is_some_and(|l| l.changed);
    let any_marked = marked.iter().any(|m| *m);
    let mut fields = Vec::new();
    let mut laser = Vec::new();
    let resets = s.machine_ui.resets.iter_mut();
    for (i, ((r, slot), reset)) in rows.iter().zip(s.slots.iter_mut()).zip(resets).enumerate() {
        if !shown.get(i).copied().unwrap_or(false) {
            continue;
        }
        let (Some(label), Some(target), Some(choices)) = (labels.get(i).map(String::as_str), targets.get(i), options.get(i)) else { continue };
        let field = match (r.input, slot) {
            (Input::Positive, Slot::Number(v)) => Field::numeric(r.key, Numeric::BoundedLength(label, v, units, decimals, 0.001..=1e6, 0.5)),
            (Input::Signed, Slot::Number(v)) => Field::numeric(r.key, Numeric::BoundedLength(label, v, units, decimals, -1e6..=1e6, 0.5)),
            (Input::Length, Slot::Number(v)) => Field::numeric(r.key, Numeric::BoundedLength(label, v, units, decimals, 0.0..=1e6, 0.5)),
            (Input::Seconds, Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, 0.0..=600.0, 0.5, " s")),
            (Input::Number(lo, hi), Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, lo..=hi, 1.0, "")),
            (Input::Toggle, Slot::Toggle(b)) => Field::toggle(r.key, label, b),
            (Input::Choice(_), Slot::Choice(c)) => Field::choice(r.key, label, c, choices),
            _ => continue,
        };
        // The laser's settings stand in a section of their own.
        let group = if r.key.starts_with("laser.") { &mut laser } else { &mut fields };
        group.push(field.target(target));
        if marked.get(i).copied().unwrap_or(false)
            && let (Some(id), Some(at)) = (reset_ids.get(i), reset_targets.get(i))
        {
            group.push(Field::action(id, reset_label, true, reset).target(at));
        }
    }
    if s.machine {
        // Field by field: the rows above hold the Reset to machine presses.
        let MachineUi {
            ref mut add,
            ref mut update,
            ref mut reset_all,
            ref mut new,
            ref naming,
            ref mut new_name,
            ref mut create,
            ref mut save,
            ref mut delete,
            ref mut manage,
            ..
        } = s.machine_ui;
        let mut head = vec![Field::choice(name_key, name_label, &mut machine_picked, &machine_labels).target(&name_target)];
        if orphan {
            head.push(Field::hint("machine_not_in_list", tr!("routing_machine_setup.not_in_list")));
            head.push(Field::action("machine_add", tr!("routing_machine_setup.add_it"), true, add).target("dialog:routing_machine:add"));
        }
        if changed {
            head.push(Field::hint("machine_changed", tr!("routing_machine_setup.changed")));
            head.push(Field::action("machine_update", tr!("routing_machine_setup.update"), true, update).target("dialog:routing_machine:update"));
        }
        fields.splice(0..0, head);
        if !laser.is_empty() {
            fields.push(Field::section("laser", tr!("routing.setup.laser"), true, laser));
        }
        if any_marked {
            fields.push(
                Field::action("machine_reset_all", tr!("routing_machine_setup.reset_all"), true, reset_all)
                    .target("dialog:routing_machine:reset_all"),
            );
        }
        fields.push(Field::action("machine_new", tr!("routing_machine_setup.new"), true, new).target("dialog:routing_machine:new"));
        if *naming {
            let can_make = !new_name.trim().is_empty();
            fields
                .push(Field::text("machine_new_name", tr!("routing_machine_setup.new_name"), new_name, "").target("dialog:routing_machine:new_name"));
            fields
                .push(Field::action("machine_create", tr!("routing_machine_setup.create"), can_make, create).target("dialog:routing_machine:create"));
        }
        fields.push(Field::action("machine_save", tr!("routing_machine_setup.save"), in_list, save).target("dialog:routing_machine:save"));
        fields.push(Field::action("machine_delete", tr!("routing_machine_setup.delete"), in_list, delete).target("dialog:routing_machine:delete"));
        fields.push(Field::action("machine_manage", tr!("routing_machine_setup.manage"), true, manage).target("dialog:routing_machine:manage"));
        host.show(fields);
        if machine_picked != machine_opened {
            match (machines.ids.get(machine_picked), machines.names.get(machine_picked)) {
                (Some(Some(id)), _) => s.pick(id, job_gcode_units(app)),
                (Some(None), Some(name)) => {
                    // No machine, or the job's name the list lacks: the rows stay the job's.
                    s.name = name.clone();
                    s.picked = None;
                    s.filled = None;
                    s.leave_link();
                    s.laser = has_laser(app);
                    s.spindle = true;
                }
                _ => {}
            }
        }
        return;
    }
    let choice = Content::GroupedChoice { label: name_label, selected: &mut picked, options: &names, headings: &headings };
    fields.push(Field::content(name_key, choice).target(&name_target));
    // The dropdown is too narrow for a long name and this beside it.
    if !s.name.trim().is_empty() && !app.routing_materials.iter().any(|m| m.is_named(&s.name)) {
        fields.push(Field::hint("material_unknown", tr!("routing_material_pick.unknown")));
    }
    host.show(fields);
    if picked != opened
        && let Some(name) = choices.names.get(picked)
    {
        s.name = name.clone();
    }
}

/// The command OK runs.
pub fn commands(s: &RoutingSetup) -> Result<Vec<(String, Value)>, String> {
    Ok(vec![(s.command().to_string(), s.params()?)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{Harness, handle_at};
    use solidcraft_engine::feature_routing::starter_ids::machine as starter_machine;

    fn form(h: &Harness) -> RoutingSetup {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::RoutingSetup(s)) => s.clone(),
            _ => panic!("no setup form: {:?}", h.app.status),
        }
    }

    fn set(h: &mut Harness, key: &str, slot: Slot) {
        if let Some(Kind::RoutingSetup(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind)
            && let Some(i) = s.rows().iter().position(|r| r.key == key)
            && let Some(at) = s.slots.get_mut(i)
        {
            *at = slot;
        }
    }

    /// A design with no setup opens each form on what the engine would make of it: the values
    /// OK would send are the ones the engine fills in when one field is given.
    #[test]
    fn a_new_designs_form_opens_on_the_engines_defaults() {
        for (machine, id, part, one) in [(false, JOB, "job", json!({"thickness": 18.0})), (true, MACHINE, "machine", json!({"safe_z": 5.0}))] {
            let mut h = Harness::new();
            let empty = h.app.session.execute(id, &json!({})).unwrap();
            assert!(empty[part].is_null(), "{empty}");
            let opened = RoutingSetup::from_state(machine, &empty).params().unwrap();
            h.app.session.execute(id, &one).unwrap();
            let engine = h.app.session.execute(id, &json!({})).unwrap();
            for (key, value) in opened.as_object().unwrap() {
                if key == "material_name" || key == "machine_name" {
                    continue;
                }
                // The form's one choice of its own: a new job opens with its size showing.
                if key == "fit_to_part" {
                    assert_eq!((value, &engine[part][key]), (&json!(false), &json!(true)), "{id}: the form opens with Size to part off");
                    continue;
                }
                // The engine keeps no start mode until one is given and derives it: waiting with a
                // delay, else pausing. The form opens on what that derives to.
                let made = match engine[part].get(key) {
                    Some(Value::Null) if key == "spindle_start" => {
                        json!(if engine[part]["spindle_delay_s"].as_f64().unwrap_or(0.0) > 0.0 { "wait" } else { "pause" })
                    }
                    other => other.cloned().unwrap_or(Value::Null),
                };
                assert_eq!(&made, value, "{id}: {key} opens as {value}, the engine makes {}", engine[part]);
            }
        }
    }

    /// The form reads the design's setup as the commands read it: the same values open either way.
    #[test]
    fn the_design_and_the_command_read_the_same_setup() {
        let mut h = Harness::new();
        h.app.session.execute(JOB, &json!({"width": 410.0, "datum": "center", "units": "in", "material_name": "MDF"})).unwrap();
        h.app.session.execute(MACHINE, &json!({"dialect": "linux_cnc", "units": "inch", "spindle_delay_s": 3.0, "machine_name": "Shop"})).unwrap();
        for (machine, id) in [(false, JOB), (true, MACHINE)] {
            let read = h.app.session.execute(id, &json!({})).unwrap();
            let Some((Kind::RoutingSetup(opened), _)) = start(&h.app, id) else { panic!("{id} opens no form") };
            assert_eq!(opened, RoutingSetup::from_state(machine, &read), "{id}");
        }
        let Some((Kind::RoutingSetup(m), _)) = start(&h.app, MACHINE) else { panic!() };
        assert_eq!((m.value_of("spindle_start"), m.name.as_str()), (Some(json!("wait")), "Shop"), "a delay without a start mode waits");
    }

    /// The Job Setup opens from the ribbon, shows the offset only with Use offset and the second
    /// side's rows only for a double-sided job, and OK writes the job and the material in one
    /// undo step.
    #[test]
    fn the_job_form_writes_the_job_the_form_shows() {
        let mut h = Harness::new();
        h.app.start(JOB);
        h.frames(3);
        assert_eq!(form(&h).value_of("width"), Some(json!(300.0)));
        assert!(handle_at("dialog:routing_job:thickness").is_some(), "the fields are drawn");
        assert!(handle_at("dialog:routing_job:offset_x").is_none(), "no offset until it is used");
        assert!(handle_at("dialog:routing_job:flip").is_none(), "one side has nothing to turn over");
        assert!(handle_at("dialog:routing_job:width").is_some(), "a new job's size shows");
        set(&mut h, "width", Slot::Number(610.0));
        set(&mut h, "thickness", Slot::Number(12.5));
        set(&mut h, "use_offset", Slot::Toggle(true));
        set(&mut h, "offset_x", Slot::Number(5.0));
        set(&mut h, "job_type", Slot::Choice(1));
        if let Some(Kind::RoutingSetup(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.name = " Birch ply ".into();
        }
        h.frames(2);
        assert!(handle_at("dialog:routing_job:offset_x").is_some() && handle_at("dialog:routing_job:flip").is_some());
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let job = h.app.session.execute(JOB, &json!({})).unwrap();
        assert_eq!(
            (&job["job"]["width"], &job["job"]["thickness"], &job["job"]["offset_x"], &job["job"]["job_type"], &job["material_name"]),
            (&json!(610.0), &json!(12.5), &json!(5.0), &json!("double_sided"), &json!("Birch ply"))
        );
        // Opening again shows what was written.
        h.app.start(JOB);
        h.frames(2);
        assert_eq!((form(&h).value_of("width"), form(&h).name.as_str()), (Some(json!(610.0)), "Birch ply"));
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        h.app.session.execute("edit.undo", &json!({})).unwrap();
        assert!(h.app.session.execute(JOB, &json!({})).unwrap()["job"].is_null(), "one undo step takes the whole setup away");
    }

    /// A new job opens with Size to part off: the size and position show, and OK writes them.
    /// Turning Size to part on hides them, and a job that fits the part opens that way.
    #[test]
    fn a_new_job_shows_the_size_until_size_to_part_is_turned_on() {
        let mut h = Harness::new();
        h.app.start(JOB);
        h.frames(3);
        let keys = ["width", "height", "x", "y"].map(|k| format!("dialog:routing_job:{k}"));
        assert_eq!(form(&h).value_of("fit_to_part"), Some(json!(false)), "Size to part starts off");
        assert!(keys.iter().all(|k| handle_at(k).is_some()), "the size and position show");
        set(&mut h, "x", Slot::Number(12.0));
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let job = &h.app.session.execute(JOB, &json!({})).unwrap()["job"];
        assert_eq!(
            (&job["fit_to_part"], &job["width"], &job["height"], &job["x"], &job["y"]),
            (&json!(false), &json!(300.0), &json!(200.0), &json!(12.0), &json!(0.0))
        );
        h.app.start(JOB);
        h.frames(3);
        set(&mut h, "fit_to_part", Slot::Toggle(true));
        h.frames(2);
        assert!(keys.iter().all(|k| handle_at(k).is_none()), "Size to part hides them");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!(h.app.session.execute(JOB, &json!({})).unwrap()["job"]["fit_to_part"], json!(true));
        h.app.start(JOB);
        h.frames(3);
        assert_eq!(form(&h).value_of("fit_to_part"), Some(json!(true)), "a job that fits the part opens so");
        assert!(keys.iter().all(|k| handle_at(k).is_none()));
    }

    /// The CNC Setup writes the controller and how the spindle starts; the wait shows only
    /// when the spindle waits.
    #[test]
    fn the_machine_form_writes_the_controller_and_the_spindle_wait() {
        let mut h = Harness::new();
        h.app.start(MACHINE);
        h.frames(3);
        assert!(handle_at("dialog:routing_machine:dialect").is_some());
        assert!(handle_at("dialog:routing_machine:spindle_delay_s").is_none(), "no wait to set while the spindle pauses");
        set(&mut h, "dialect", Slot::Choice(3));
        set(&mut h, "spindle_start", Slot::Choice(1));
        set(&mut h, "spindle_delay_s", Slot::Number(4.0));
        h.frames(2);
        assert!(handle_at("dialog:routing_machine:spindle_delay_s").is_some());
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let m = h.app.session.execute(MACHINE, &json!({})).unwrap();
        assert_eq!(
            (&m["machine"]["dialect"], &m["machine"]["spindle_start"], &m["machine"]["spindle_delay_s"]),
            (&json!("linux_cnc"), &json!("wait"), &json!(4.0))
        );
    }

    /// The Units choice shows every length in the units it picks: 300 mm reads as 11.811 in once
    /// the form switches to inches, and back again on the way. The form holds millimetres either
    /// way — the kit's length field does the showing and the parsing — so OK always sends mm.
    #[test]
    fn the_units_choice_shows_every_length_in_its_units() {
        let mut h = Harness::new();
        h.app.preferences.length_decimals = 2;
        h.app.start(JOB);
        set(&mut h, "fit_to_part", Slot::Toggle(false));
        h.frames(3);
        assert!(!h.widgets("300.00 mm").is_empty(), "a fresh form opens in millimetres");
        set(&mut h, "units", Slot::Choice(1));
        h.frames(2);
        assert!(!h.widgets("11.811 in").is_empty(), "switching to inches converts the lengths still showing the setup's values");
        assert!(h.widgets("300.00 mm").is_empty(), "nothing shows millimetres while the form is in inches");
        set(&mut h, "units", Slot::Choice(0));
        h.frames(2);
        assert!(!h.widgets("300.00 mm").is_empty(), "and back on the way");
    }

    /// The units choice is enforced on the entries, not only on what is shown: typing 2 into an
    /// inch job's Width sends 50.8 mm, and a fraction types as inches too.
    #[test]
    fn an_entry_in_the_jobs_units_sends_millimetres() {
        let mut h = Harness::new();
        h.app.session.execute(JOB, &json!({"units": "in"})).unwrap();
        h.app.start(JOB);
        set(&mut h, "fit_to_part", Slot::Toggle(false));
        h.frames(3);
        assert!(!h.widgets("11.811 in").is_empty(), "the saved inch job opens in inches");
        // The kit publishes the length field's own input under its label; queued input is taken
        // one pointer event a frame, so a click needs a few frames before the field holds the
        // keyboard (the 2D dialogs' inch test does it the same way).
        h.step(&json!({"click": {"handle": "dialog:length:Width"}})).unwrap();
        h.frames(4);
        assert!(h.ctx.memory(|m| m.focused()).is_some(), "the click puts the keyboard in the field");
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "2"})).unwrap();
        // Tab leaves the field, which takes what was typed (Enter would be the dialog's OK).
        h.step(&json!({"key": "Tab"})).unwrap();
        h.frames(2);
        assert_eq!(form(&h).value_of("width"), Some(json!(50.8)), "typing 2 in sends 50.8 mm");
        h.step(&json!({"click": {"handle": "dialog:length:Width"}})).unwrap();
        h.frames(4);
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "1/4"})).unwrap();
        h.step(&json!({"key": "Tab"})).unwrap();
        h.frames(2);
        assert_eq!(form(&h).value_of("width"), Some(json!(6.35)), "typing 1/4 in an inch job sends 6.35 mm");
    }

    /// The CNC Setup's lengths show in the Job Setup's units — its own Units is the G-code's,
    /// not the lengths': a 5 mm clearance reads as 0.1969 in on an inch job.
    #[test]
    fn the_machine_form_shows_lengths_in_the_jobs_units() {
        let mut h = Harness::new();
        h.app.preferences.length_decimals = 2;
        h.app.session.execute(JOB, &json!({"units": "in"})).unwrap();
        h.app.start(MACHINE);
        h.frames(3);
        assert!(!h.widgets("0.1969 in").is_empty(), "the 5 mm clearance shows in the job's units");
        assert!(handle_at("dialog:routing_machine:units").is_some(), "the G-code's units stay the form's own choice");
    }

    /// A value the form cannot hold is refused before the command runs; a setup the engine
    /// refuses (an M6 tool change on a controller without one) keeps the form open with the
    /// engine's reason, and writes nothing.
    #[test]
    fn a_setup_the_engine_refuses_keeps_the_form_open() {
        let mut s = RoutingSetup::from_state(false, &json!({"job": null}));
        let thickness = s.rows().iter().position(|r| r.key == "thickness").unwrap();
        s.slots[thickness] = Slot::Number(f64::NAN);
        assert!(commands(&s).is_err());
        let mut h = Harness::new();
        h.app.start(MACHINE);
        h.frames(2);
        set(&mut h, "dialect", Slot::Choice(4));
        set(&mut h, "tool_change", Slot::Choice(1));
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let error = h.app.dialog.as_ref().and_then(|d| d.error.clone());
        assert!(error.as_deref().is_some_and(|e| e.contains("M6")), "the engine's reason stays on the form: {error:?}");
        assert!(h.app.session.execute(MACHINE, &json!({})).unwrap()["machine"].is_null(), "nothing written");
    }

    /// The CNC Setup has a Laser section only while the design has a laser; OK there saves the
    /// laser's settings with the machine's in one undo step.
    #[test]
    fn the_machine_form_sets_the_lasers_output_when_the_design_has_one() {
        let mut h = Harness::new();
        h.app.start(MACHINE);
        h.frames(3);
        assert!(handle_at("dialog:routing_machine:laser.s_max").is_none(), "no laser, no Laser section");
        assert!(form(&h).params().unwrap().get("laser").is_none(), "nor are its settings sent");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();

        h.app.session.execute("routing.tool.add", &json!({"name": "Diode", "kind": "laser", "diameter": 0.1})).unwrap();
        h.app.start(MACHINE);
        h.frames(3);
        assert!(handle_at("dialog:routing_machine:laser.s_max").is_some(), "the Laser section with a laser tool");
        // On the engine's defaults, every one: what a design with none saved exports with.
        let defaults = serde_json::to_value(solidcraft_engine::feature_routing::LaserSetup::default()).unwrap();
        for key in ["s_max", "dynamic_power", "enable_steppers", "air_assist_codes", "return_home"] {
            assert_eq!(form(&h).value_of(&format!("laser.{key}")).as_ref(), defaults.get(key), "{key} opens on the default");
        }
        assert_eq!(form(&h).value_of("laser.s_max"), Some(json!(1000.0)));
        set(&mut h, "laser.s_max", Slot::Number(255.0));
        set(&mut h, "laser.dynamic_power", Slot::Toggle(false));
        h.frames(1);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let read = h.app.session.execute(MACHINE, &json!({})).unwrap();
        assert_eq!((&read["laser"]["s_max"], &read["laser"]["dynamic_power"]), (&json!(255.0), &json!(false)));
        assert!(read["machine"].is_object(), "and the machine's own fields, as before");
        // Opening again shows what was saved; one undo takes both back.
        h.app.start(MACHINE);
        h.frames(2);
        assert_eq!(form(&h).value_of("laser.s_max"), Some(json!(255.0)));
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        h.app.session.execute("edit.undo", &json!({})).unwrap();
        let read = h.app.session.execute(MACHINE, &json!({})).unwrap();
        assert!(read["laser"].is_null() && read["machine"].is_null(), "{read}");
    }

    /// These tests read and change the user's machine library: they take turns at it with the
    /// Machines panel's tests and hold the file as it was ([`crate::scenario::HeldFile`]), starting
    /// from the starter machines alone. `None` where the system has no data folder.
    fn on_machines() -> Option<(Harness, std::sync::MutexGuard<'static, ()>, crate::scenario::HeldFile)> {
        let dir = solidcraft_engine::recovery::data_dir()?;
        let turn = crate::routing_machines_panel::tests::DATABASE.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::create_dir_all(&dir).ok()?;
        let held = crate::scenario::HeldFile::hold(dir.join("machines.json")).ok()?;
        let _ = std::fs::remove_file(dir.join("machines.json"));
        let mut h = Harness::new();
        h.app.session.execute("routing.machine.list", &json!({})).unwrap();
        Some((h, turn, held))
    }

    /// The machine library file as it stands.
    fn library() -> String {
        let dir = solidcraft_engine::recovery::data_dir().unwrap();
        std::fs::read_to_string(dir.join("machines.json")).unwrap_or_default()
    }

    fn listed(h: &mut Harness) -> Vec<MachineState> {
        serde_json::from_value(h.app.session.execute("routing.machine.list", &json!({})).unwrap()["machines"].clone()).unwrap()
    }

    fn open_machine(h: &mut Harness) {
        h.app.start(MACHINE);
        h.frames(3);
    }

    fn click(h: &mut Harness, handle: &str) {
        h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
        h.frames(3);
    }

    /// Pick a machine in the open form, as the picker does.
    fn pick_in_form(h: &mut Harness, id: &str) {
        let units = job_gcode_units(&h.app);
        if let Some(Kind::RoutingSetup(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.pick(id, units);
        }
        h.frames(2);
    }

    fn machine_read(h: &mut Harness) -> Value {
        h.app.session.execute(MACHINE, &json!({})).unwrap()
    }

    /// Picking a machine fills every row from it; OK writes the pick and the one row changed
    /// since, as the job's own, and leaves the machine's definition in the file as it was.
    #[test]
    fn picking_a_machine_fills_the_form_and_ok_writes_the_job_only() {
        let Some((mut h, _turn, _held)) = on_machines() else { return };
        open_machine(&mut h);
        assert!(handle_at("dialog:routing_machine:machine_name").is_some(), "the machine is a choice of the user's");
        let router = listed(&mut h).into_iter().find(|m| m.id == starter_machine::GENERIC_GRBL_ROUTER).unwrap();
        pick_in_form(&mut h, starter_machine::GENERIC_GRBL_ROUTER);
        assert_eq!(form(&h).value_of("safe_z"), Some(json!(router.safe_z)), "the pick fills the rows");
        assert_eq!(form(&h).value_of("home_z"), Some(json!(router.home_z)));
        set(&mut h, "safe_z", Slot::Number(router.safe_z + 4.0));
        let sent = form(&h).params().unwrap();
        assert_eq!(
            sent,
            json!({"machine": starter_machine::GENERIC_GRBL_ROUTER, "safe_z": router.safe_z + 4.0}),
            "the pick, and only the row changed since"
        );
        let before = library();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let read = machine_read(&mut h);
        assert_eq!(read["machine_name"], "Generic GRBL router");
        assert_eq!(read["machine_link"]["id"], starter_machine::GENERIC_GRBL_ROUTER);
        assert_eq!(read["machine_link"]["overrides"], json!(["safe_z"]));
        assert_eq!(library(), before, "OK changes the job only: the machine's definition is unchanged");
    }

    /// A row the job holds as its own is marked, with Reset to machine; Reset all puts every row
    /// back. Both change the form only: OK writes them, with what else was changed.
    #[test]
    fn an_overridden_row_is_marked_and_resets_to_the_machine() {
        let Some((mut h, _turn, _held)) = on_machines() else { return };
        h.app.session.execute(MACHINE, &json!({"machine": starter_machine::GENERIC_GRBL_ROUTER})).unwrap();
        let router = listed(&mut h).into_iter().find(|m| m.id == starter_machine::GENERIC_GRBL_ROUTER).unwrap();
        h.app.session.execute(MACHINE, &json!({"safe_z": 11.0, "home_z": 44.0})).unwrap();
        open_machine(&mut h);
        assert!(handle_at("dialog:routing_machine:reset:safe_z").is_some() && handle_at("dialog:routing_machine:reset:home_z").is_some());
        assert!(handle_at("dialog:routing_machine:reset:home_x").is_none(), "a row on the machine's value has nothing to reset");
        assert!(
            !h.widgets(&tr!("routing_machine_setup.overridden", label = tr!("routing.setup.safe_z"))).is_empty(),
            "the row reads as the job's own"
        );
        click(&mut h, "dialog:routing_machine:reset:safe_z");
        assert_eq!(form(&h).value_of("safe_z"), Some(json!(router.safe_z)), "the form shows the machine's");
        assert_eq!(machine_read(&mut h)["machine"]["safe_z"], json!(11.0), "nothing is written before OK");
        assert!(handle_at("dialog:routing_machine:reset:safe_z").is_none() && handle_at("dialog:routing_machine:reset:home_z").is_some());
        set(&mut h, "home_x", Slot::Number(3.0));
        click(&mut h, "dialog:routing_machine:reset_all");
        assert_eq!(form(&h).value_of("home_x"), Some(json!(3.0)), "what was typed stays");
        assert!(handle_at("dialog:routing_machine:reset_all").is_none(), "nothing left to reset");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let read = machine_read(&mut h);
        assert_eq!((&read["machine"]["safe_z"], &read["machine"]["home_z"]), (&json!(router.safe_z), &json!(router.home_z)));
        assert_eq!(read["machine_link"]["overrides"], json!(["home_x"]), "OK writes the resets and the row typed");
    }

    /// A machine edited since the job picked it: a line says so, and Update brings over its new
    /// values for the rows the job does not override.
    #[test]
    fn update_brings_over_a_machine_edited_since() {
        let Some((mut h, _turn, _held)) = on_machines() else { return };
        h.app.session.execute(MACHINE, &json!({"machine": starter_machine::GENERIC_GRBL_ROUTER})).unwrap();
        h.app.session.execute(MACHINE, &json!({"safe_z": 11.0})).unwrap();
        h.app
            .session
            .execute("routing.machine.edit", &json!({"machine": starter_machine::GENERIC_GRBL_ROUTER, "home_z": 33.0, "safe_z": 6.5}))
            .unwrap();
        open_machine(&mut h);
        assert!(handle_at("dialog:routing_machine:update").is_some(), "the machine has changed");
        click(&mut h, "dialog:routing_machine:update");
        assert!(handle_at("dialog:routing_machine:update").is_none(), "the form has the new values");
        assert_ne!(machine_read(&mut h)["machine"]["home_z"], json!(33.0), "nothing is written before OK");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let read = machine_read(&mut h);
        assert_eq!((&read["machine"]["home_z"], &read["machine"]["safe_z"]), (&json!(33.0), &json!(11.0)), "the new value, and the override kept");
        assert_eq!(read["machine_link"]["changed"], false);
    }

    /// New machine… makes a machine of the form's settings under the name typed and picks it.
    /// Delete machine asks first, then deletes it; the job keeps its settings and says its machine
    /// is not in the list, and Add it to my machines puts the design's copy back.
    #[test]
    fn new_delete_and_add_a_machine_from_the_form() {
        let Some((mut h, _turn, _held)) = on_machines() else { return };
        open_machine(&mut h);
        set(&mut h, "safe_z", Slot::Number(8.0));
        click(&mut h, "dialog:routing_machine:new");
        click(&mut h, "dialog:routing_machine:new_name");
        h.step(&json!({"text": "Shop router"})).unwrap();
        h.frames(2);
        click(&mut h, "dialog:routing_machine:create");
        let made = listed(&mut h).into_iter().find(|m| m.name == "Shop router").expect("the machine is made");
        assert_eq!(made.safe_z, 8.0, "from the form's settings");
        assert_eq!(form(&h).picked.as_deref(), Some(made.id.as_str()), "and the form picks it");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!(machine_read(&mut h)["machine_link"]["id"], json!(made.id));

        open_machine(&mut h);
        click(&mut h, "dialog:routing_machine:delete");
        assert!(listed(&mut h).iter().any(|m| m.id == made.id), "the first press only asks");
        let settings = machine_read(&mut h)["machine"].clone();
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(3);
        assert!(h.app.dialog.is_some() && listed(&mut h).iter().any(|m| m.id == made.id), "Cancel keeps the machine and the form");
        click(&mut h, "dialog:routing_machine:delete");
        // By its label: the form under it has an OK too.
        click(&mut h, "dialog:Delete");
        assert!(listed(&mut h).iter().all(|m| m.id != made.id), "the confirmation deletes it");
        let read = machine_read(&mut h);
        assert_eq!((&read["machine"], &read["machine_link"]["in_list"]), (&settings, &json!(false)), "the job keeps its settings");
        assert!(handle_at("dialog:routing_machine:add").is_some(), "the job's machine is not in the list");
        click(&mut h, "dialog:routing_machine:add");
        let back = listed(&mut h).into_iter().find(|m| m.name == "Shop router").expect("the copy is in the list again");
        assert_eq!(back.safe_z, 8.0);
        assert_eq!(machine_read(&mut h)["machine_link"]["in_list"], true);
    }

    /// Save to machine asks first, then writes the form's settings into the machine's definition.
    #[test]
    fn save_to_machine_asks_then_writes_the_machine() {
        let Some((mut h, _turn, _held)) = on_machines() else { return };
        h.app.session.execute(MACHINE, &json!({"machine": starter_machine::GENERIC_GRBL_ROUTER})).unwrap();
        open_machine(&mut h);
        set(&mut h, "home_z", Slot::Number(51.0));
        let before = library();
        click(&mut h, "dialog:routing_machine:save");
        assert_eq!(library(), before, "the press only asks");
        click(&mut h, "dialog:Save");
        let router = listed(&mut h).into_iter().find(|m| m.id == starter_machine::GENERIC_GRBL_ROUTER).unwrap();
        assert_eq!(router.home_z, 51.0, "the confirmation writes the machine");
    }

    /// No machine picked on a job that has one shows as picked, leaves no machine for Delete or
    /// Save to act on, and OK takes the job off its machine.
    #[test]
    fn no_machine_shows_as_chosen_and_ok_leaves_the_machine() {
        let Some((mut h, _turn, _held)) = on_machines() else { return };
        h.app.session.execute(MACHINE, &json!({"machine": starter_machine::GENERIC_GRBL_ROUTER})).unwrap();
        open_machine(&mut h);
        click(&mut h, "dialog:routing_machine:machine_name");
        let none = tr!("routing_machine_setup.none");
        h.step(&json!({"click": {"handle": format!("dialog:{}:{none}", tr!("routing.setup.machine_name"))}})).unwrap();
        h.frames(3);
        let s = form(&h);
        assert!(s.name.is_empty() && s.known().is_none(), "{:?}", s.name);
        assert_eq!(Choices::new(&s.machines, &s.name).place(s.picked.as_deref(), s.linked().and_then(|l| l.id.as_deref()), &s.name), 0);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!(machine_read(&mut h)["machine_link"], Value::Null);
    }

    /// A laser-only machine hides the spindle's rows; a machine with no laser hides the laser's.
    #[test]
    fn the_rows_follow_the_machines_spindle_and_laser() {
        let Some((mut h, _turn, _held)) = on_machines() else { return };
        h.app.session.execute(MACHINE, &json!({"machine": starter_machine::XTOOL_D1_PRO})).unwrap();
        open_machine(&mut h);
        assert!(handle_at("dialog:routing_machine:laser.s_max").is_some(), "a laser's machine shows its rows");
        assert!(handle_at("dialog:routing_machine:tool_change").is_none() && handle_at("dialog:routing_machine:spindle_start").is_none());
        pick_in_form(&mut h, starter_machine::GENERIC_GRBL_ROUTER);
        assert!(handle_at("dialog:routing_machine:laser.s_max").is_none(), "a router with no laser has none");
        assert!(handle_at("dialog:routing_machine:tool_change").is_some());
    }
}
