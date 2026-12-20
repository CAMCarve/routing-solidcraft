//! Job Setup and Machine Setup (`routing.job_setup`, `routing.machine_setup`): the routing job's
//! material and zero, and the machine it is cut on, in one form each. The form opens on what the
//! design holds, read through the command itself, or on the engine's defaults for a design that
//! has no setup yet; OK sends every field the form shows, so the job is exactly what the form
//! says. A row that only matters with another choice (the offset, the second side) shows with it.
//! Lengths are held in mm and shown in the Job Setup's units — the form's own Units choice here,
//! the job's in the Machine Setup (whose own Units is the G-code's) — fractions and inch
//! expressions included (the kit's length field parses them); the commands take mm.

use serde_json::{Map, Value, json};
use solidcraft_engine::doc::routing_place::shown_setup;
use solidcraft_ui_text::tr;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::selection::SelInput;
use crate::tool_form::{Content, Field, Numeric};

pub const JOB: &str = "routing.job_setup";
pub const MACHINE: &str = "routing.machine_setup";

/// What a row edits, and how the engine takes it.
#[derive(Clone, Copy, Debug)]
enum Input {
    /// A length, more than zero: held in mm, shown in the units above.
    Positive,
    /// A length or a position, any sign: held in mm, shown in the units above.
    Signed,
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
    /// A laser's setting: only while the design has a laser (#67).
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
/// Machine Setup's; a job that holds its own keeps it, as the form never sends it.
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

/// The Machine Setup's rows. The plunge height is left as the design holds it (none: the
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
    row("spindle_start", "routing.setup.spindle_start", Input::Choice(SPINDLE_STARTS)),
    Row { shown: Shown::WhenIs("spindle_start", "wait"), ..row("spindle_delay_s", "routing.setup.spindle_delay", Input::Seconds) },
    row("summary", "routing.setup.summary", Input::Toggle),
    // The laser's own settings, sent as `laser` (#67).
    Row { shown: Shown::Laser, ..row("laser.s_max", "routing.setup.laser_s_max", Input::Number(1.0, 100_000.0)) },
    Row { shown: Shown::Laser, ..row("laser.dynamic_power", "routing.setup.laser_dynamic_power", Input::Toggle) },
    Row { shown: Shown::Laser, ..row("laser.enable_steppers", "routing.setup.laser_steppers", Input::Toggle) },
    Row { shown: Shown::Laser, ..row("laser.air_assist_codes", "routing.setup.laser_air_assist", Input::Toggle) },
    Row { shown: Shown::Laser, ..row("laser.return_home", "routing.setup.laser_return_home", Input::Toggle) },
];

/// The laser's defaults, for a design with none saved: the model's own (`LaserSetup::default`),
/// under the names the command takes, so the two cannot differ.
fn laser_defaults() -> Map<String, Value> {
    serde_json::to_value(solidcraft_engine::feature_routing::LaserSetup::default()).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// Whether the design has a laser: a laser tool, a laser toolpath, or laser settings saved.
fn has_laser(app: &SolveApp) -> bool {
    app.session.doc.routing.as_ref().is_some_and(|r| {
        r.setup.laser.is_some()
            || r.tools.tools.iter().any(|t| t.geometry.kind == solidcraft_engine::feature_routing::ToolKind::Laser)
            || r.job.toolpaths.iter().any(|tp| matches!(tp.kind, solidcraft_engine::feature_routing::Kind::LaserProfile(_)))
    })
}

/// A row's value as the form holds it.
#[derive(Clone, Debug, PartialEq)]
enum Slot {
    Number(f64),
    Choice(usize),
    Toggle(bool),
}

/// The form: which setup, a value for each of its rows, and the name beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct RoutingSetup {
    pub machine: bool,
    slots: Vec<Slot>,
    /// The material name (Job Setup) or the machine name (Machine Setup); empty clears it.
    pub name: String,
    /// Manage Materials was pressed: [`crate::routing_material_pick::tick`] opens the panel.
    pub(crate) manage: bool,
    /// The Machine Setup shows and sends the laser's settings: the design has a laser.
    pub(crate) laser: bool,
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
        let slots = rows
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
        Self { machine, slots, name: state.get(name).and_then(Value::as_str).unwrap_or_default().to_string(), manage: false, laser: false }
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

    /// The parameters OK sends: every row shown, and the name.
    pub fn params(&self) -> Result<Value, String> {
        let mut p = Map::new();
        for (r, s) in self.rows().iter().zip(&self.slots) {
            if !self.shown(r) {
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
        p.insert(self.name_key().into(), Value::String(self.name.trim().to_string()));
        Ok(Value::Object(p))
    }
}

/// The engine's defaults for a design with no Job Setup (`JobSetup::default`); the test
/// `a_new_designs_form_opens_on_the_engines_defaults` keeps them the engine's.
fn job_defaults() -> Map<String, Value> {
    let v = json!({
        "job_type": "single_sided", "units": "mm", "width": 300.0, "height": 200.0, "thickness": 18.0,
        "x": 0.0, "y": 0.0, "fit_to_part": true, "datum": "lower_left", "use_offset": false, "offset_x": 0.0, "offset_y": 0.0,
        "z_zero": "surface", "zero_same_side": false, "flip": "end_over_end", "resolution": "standard",
    });
    v.as_object().cloned().unwrap_or_default()
}

/// The engine's defaults for a design with no Machine Setup (`MachineSetup::default`).
fn machine_defaults() -> Map<String, Value> {
    let v = json!({
        "safe_z": 5.0, "home_x": 0.0, "home_y": 0.0, "home_z": 20.0, "return_home": true, "units": "mm",
        "dialect": "grbl", "tool_change": "pause", "spindle_start": "pause", "spindle_delay_s": 0.0, "summary": false,
    });
    v.as_object().cloned().unwrap_or_default()
}

/// A row's slot from a value. The spindle's start, when the setup does not say, is what the
/// engine does: wait when there is a delay, else pause.
fn slot(r: &Row, value: Option<&Value>, held: Option<&Map<String, Value>>) -> Slot {
    match r.input {
        Input::Positive | Input::Signed | Input::Seconds | Input::Number(..) => Slot::Number(value.and_then(Value::as_f64).unwrap_or(0.0)),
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
    Some((Kind::RoutingSetup(form), vec![]))
}

pub fn command_id(s: &RoutingSetup) -> &'static str {
    s.command()
}

pub fn title(s: &RoutingSetup) -> &'static str {
    if s.machine { "cmd.routing.machine_setup" } else { "cmd.routing.job_setup" }
}

/// The unit the length rows show and take their entries in: the Job Setup form's own Units
/// choice — the form holds millimetres, so switching it converts every length still in the form,
/// the way Carvepath's form did — or, for the Machine Setup, the Job Setup's: the Machine Setup's
/// own Units is the G-code's, not the lengths' (Carvepath's machine form showed the job's units
/// and kept its Units for the program).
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
    let shown: Vec<bool> = rows.iter().map(|r| s.shown(r)).collect();
    let labels: Vec<&str> = rows.iter().map(|r| tr(r.label)).collect();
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
    let name_label = tr(if s.machine { "routing.setup.machine_name" } else { "routing.setup.material_name" });
    let name_key = s.name_key();
    let name_target = format!("{prefix}{name_key}");
    let choices = crate::routing_material_pick::Choices::new(&app.routing_materials, &[&s.name], true);
    let names: Vec<&str> = choices.labels.iter().map(String::as_str).collect();
    let headings: Vec<(usize, &str)> = choices.headings.iter().map(|(at, heading)| (*at, heading.as_str())).collect();
    let opened = choices.place(&s.name).unwrap_or(0);
    let mut picked = opened;
    let mut fields = Vec::new();
    let mut laser = Vec::new();
    for (i, (r, slot)) in rows.iter().zip(s.slots.iter_mut()).enumerate() {
        if !shown.get(i).copied().unwrap_or(false) {
            continue;
        }
        let (Some(label), Some(target), Some(choices)) = (labels.get(i).copied(), targets.get(i), options.get(i)) else { continue };
        let field = match (r.input, slot) {
            (Input::Positive, Slot::Number(v)) => Field::numeric(r.key, Numeric::BoundedLength(label, v, units, decimals, 0.001..=1e6, 0.5)),
            (Input::Signed, Slot::Number(v)) => Field::numeric(r.key, Numeric::BoundedLength(label, v, units, decimals, -1e6..=1e6, 0.5)),
            (Input::Seconds, Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, 0.0..=600.0, 0.5, " s")),
            (Input::Number(lo, hi), Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, lo..=hi, 1.0, "")),
            (Input::Toggle, Slot::Toggle(b)) => Field::toggle(r.key, label, b),
            (Input::Choice(_), Slot::Choice(c)) => Field::choice(r.key, label, c, choices),
            _ => continue,
        };
        // The laser's settings stand in a section of their own.
        if r.key.starts_with("laser.") {
            laser.push(field.target(target));
        } else {
            fields.push(field.target(target));
        }
    }
    if s.machine {
        fields.push(Field::text(name_key, name_label, &mut s.name, "").target(&name_target));
        if !laser.is_empty() {
            fields.push(Field::section("laser", tr("routing.setup.laser"), true, laser));
        }
        host.show(fields);
        return;
    }
    let choice = Content::GroupedChoice { label: name_label, selected: &mut picked, options: &names, headings: &headings };
    fields.push(Field::content(name_key, choice).target(&name_target));
    // The dropdown is too narrow for a long name and this beside it.
    if !s.name.trim().is_empty() && !app.routing_materials.iter().any(|m| m.is_named(&s.name)) {
        fields.push(Field::hint("material_unknown", tr!("routing_material_pick.unknown")));
    }
    fields.push(Field::action("manage_materials", tr!("routing_material_pick.manage"), true, &mut s.manage).target("dialog:routing_job:manage"));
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
        assert!(handle_at("dialog:routing_job:width").is_none(), "the size is the part's until one is set");
        set(&mut h, "fit_to_part", Slot::Toggle(false));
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

    /// A new job has no size set and the form asks for none; with Size to part off, the size and
    /// position show, and OK writes them.
    #[test]
    fn the_size_and_position_show_once_the_material_is_not_the_parts_size() {
        let mut h = Harness::new();
        h.app.start(JOB);
        h.frames(3);
        let keys = ["width", "height", "x", "y"].map(|k| format!("dialog:routing_job:{k}"));
        assert!(handle_at("dialog:routing_job:fit_to_part").is_some());
        assert!(keys.iter().all(|k| handle_at(k).is_none()), "nothing to type while it is the part's");
        set(&mut h, "fit_to_part", Slot::Toggle(false));
        set(&mut h, "x", Slot::Number(12.0));
        h.frames(2);
        assert!(keys.iter().all(|k| handle_at(k).is_some()));
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let job = &h.app.session.execute(JOB, &json!({})).unwrap()["job"];
        assert_eq!((&job["fit_to_part"], &job["x"], &job["y"]), (&json!(false), &json!(12.0), &json!(0.0)));
    }

    /// The Machine Setup writes the controller and how the spindle starts; the wait shows only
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

    /// The Machine Setup's lengths show in the Job Setup's units — its own Units is the G-code's,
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

    /// CAMCarve/routing#67: the Machine Setup has a Laser section only while the design has a
    /// laser; OK there saves the laser's settings with the machine's in one undo step.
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
}
