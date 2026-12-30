//! New Machine and Edit Machine (`routing.machine.add`, `routing.machine.edit`): the form the
//! Machines panel ([`crate::routing_machines_panel`]) opens. OK runs the engine's command, which
//! refuses what the library can't hold and keeps the form open with its reason. Edit sends only
//! the fields changed, so a limit the form shows rounded is never written back rounded, and a
//! field left empty stays unset: the machine follows the job's units, plunges from the clearance
//! height, and sets no limit the export would check. The form changes no job: a design keeps the
//! settings it picked until its job picks the machine again.

use serde_json::{Map, Value, json};
use solidcraft_engine::feature_routing::{BANK_SPINDLES, MachineHead};
use solidcraft_engine::schema::routing::MachineState;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs_routing_2d::HEAD_DIRECTIONS;
use crate::tool_form::{Field, Numeric};

/// The controller's names, which no language translates, as the commands take them.
const DIALECTS: &[(&str, &str)] = &[("grbl", "GRBL"), ("mach", "Mach"), ("masso", "Masso"), ("linux_cnc", "LinuxCNC"), ("marlin", "Marlin")];
/// The G-code units: the machine follows the job's when unset.
const UNITS: &[(&str, &str)] = &[("", "routing_machine.units_job"), ("mm", "routing.setup.mm"), ("inch", "routing.setup.inch")];
const TOOL_CHANGES: &[(&str, &str)] = &[("pause", "routing.setup.pause"), ("m6", "routing.setup.m6")];
/// What the program does after starting the spindle: unset follows the wait setting, as the
/// command's own `null` does.
const SPINDLE_STARTS: &[(&str, &str)] =
    &[("", "routing_machine.spindle_start_unset"), ("pause", "routing.setup.pause"), ("wait", "routing.setup.wait"), ("none", "routing.setup.go_on")];

#[derive(Clone, Debug, Default, PartialEq)]
struct Fields {
    name: String,
    notes: String,
    spindle: bool,
    laser: bool,
    /// The place in [`DIALECTS`].
    dialect: usize,
    /// The place in [`UNITS`]: 0 follows the job.
    units: usize,
    /// The place in [`TOOL_CHANGES`].
    tool_change: usize,
    /// The place in [`SPINDLE_STARTS`]: 0 unset.
    spindle_start: usize,
    spindle_delay_s: f64,
    /// Before a tool change, go to the spot on uncut material, this far in from its front-left
    /// corner.
    change_spot: bool,
    change_spot_x: f64,
    change_spot_y: f64,
    safe_z: f64,
    /// Empty: the plunge starts from the clearance height.
    plunge_gap: String,
    home_x: f64,
    home_y: f64,
    home_z: f64,
    return_home: bool,
    laser_s_max: f64,
    laser_dynamic_power: bool,
    laser_enable_steppers: bool,
    laser_air_assist_codes: bool,
    laser_return_home: bool,
    /// Empty: no limit.
    travel_x: String,
    travel_y: String,
    travel_z: String,
    /// Empty: no limit.
    max_rpm: String,
    max_feed: String,
    /// It has a head of several drills; its rows show then.
    drill_bank: bool,
    head_spindles: f64,
    head_spacing: f64,
    /// The place in [`HEAD_DIRECTIONS`].
    head_direction: usize,
    head_offset_x: f64,
    head_offset_y: f64,
    /// It has a rotary axis; its rows show then.
    rotary: bool,
    /// The place in [`ROTARY_WORDS`].
    rotary_word: usize,
    /// The fastest it turns, degrees a minute; 0: not known.
    rotary_speed: f64,
    /// The place in the library picker: 0 is None, which clears the machine's library.
    library: usize,
}

#[derive(Clone, Debug)]
pub struct MachineForm {
    /// The machine edited; `None` makes a new one.
    id: Option<String>,
    fields: Fields,
    /// The fields as the form opened.
    opened: Fields,
    /// The tool library folder's libraries: what the default-library picker offers, after "None".
    libraries: Vec<String>,
}

/// Open the form on `machine`, or on a new one. `libraries` are the tool library folder's names;
/// a machine pointing at a library the folder does not list keeps it as the picker's last entry,
/// so editing never clears it by accident.
pub(crate) fn open(app: &mut SolveApp, machine: Option<&MachineState>, libraries: &[String]) {
    let mut libraries: Vec<String> = libraries.to_vec();
    if let Some(m) = machine
        && let Some(library) = &m.library
        && !libraries.iter().any(|l| l == library)
    {
        libraries.push(library.clone());
    }
    let fields = machine.map_or_else(default_fields, |m| fields_of(m, &libraries));
    let form = MachineForm { id: machine.map(|m| m.id.clone()), opened: fields.clone(), fields, libraries };
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingMachine(form), Vec::new()));
}

/// The fields a new machine opens with: the library's own defaults, as `routing.machine.add`
/// makes them with no fields given.
fn default_fields() -> Fields {
    let d = solidcraft_engine::feature_routing::Machine::default();
    Fields {
        spindle: d.spindle,
        laser: d.laser,
        dialect: place(DIALECTS, &serde_id(&d.dialect)),
        units: place(UNITS, &serde_id(&d.units)),
        tool_change: place(TOOL_CHANGES, &serde_id(&d.tool_change)),
        spindle_start: place(SPINDLE_STARTS, &serde_id(&d.spindle_start)),
        spindle_delay_s: d.spindle_delay_s,
        change_spot: d.change_spot,
        change_spot_x: d.change_spot_x,
        change_spot_y: d.change_spot_y,
        safe_z: d.safe_z,
        plunge_gap: d.plunge_gap.map(|v| crate::routing_shared::number(v, 3)).unwrap_or_default(),
        home_x: d.home_x,
        home_y: d.home_y,
        home_z: d.home_z,
        return_home: d.return_home,
        laser_s_max: d.laser_setup.s_max,
        laser_dynamic_power: d.laser_setup.dynamic_power,
        laser_enable_steppers: d.laser_setup.enable_steppers,
        laser_air_assist_codes: d.laser_setup.air_assist_codes,
        laser_return_home: d.laser_setup.return_home,
        travel_x: d.travel_x.map(|v| crate::routing_shared::number(v, 3)).unwrap_or_default(),
        travel_y: d.travel_y.map(|v| crate::routing_shared::number(v, 3)).unwrap_or_default(),
        travel_z: d.travel_z.map(|v| crate::routing_shared::number(v, 3)).unwrap_or_default(),
        max_rpm: d.max_rpm.map(|v| crate::routing_shared::number(v, 0)).unwrap_or_default(),
        max_feed: d.max_feed.map(|v| crate::routing_shared::number(v, 0)).unwrap_or_default(),
        library: 0,
        rotary: d.rotary.is_some(),
        rotary_word: 0,
        rotary_speed: 0.0,
        ..head_fields(d.drill_bank)
    }
}

/// The letters a program turns the axis by, as they are written.
const ROTARY_WORDS: &[(&str, &str)] = &[("a", "routing_machine.rotary_a"), ("b", "routing_machine.rotary_b")];

/// The drill head's fields; a machine with none opens on a new head's, hidden until it has one.
fn head_fields(held: Option<MachineHead>) -> Fields {
    let b = held.unwrap_or_default();
    Fields {
        drill_bank: held.is_some(),
        head_spindles: f64::from(b.head.spindles),
        head_spacing: b.head.spacing,
        head_direction: place(HEAD_DIRECTIONS, &serde_id(&b.head.direction)),
        head_offset_x: b.offset_x,
        head_offset_y: b.offset_y,
        ..Fields::default()
    }
}

/// The fields a machine opens with.
fn fields_of(m: &MachineState, libraries: &[String]) -> Fields {
    Fields {
        name: m.name.clone(),
        notes: m.notes.clone(),
        spindle: m.spindle,
        laser: m.laser,
        dialect: place(DIALECTS, &serde_id(&m.dialect)),
        // `None` serialises to null, which places at 0: the machine follows the job's units.
        units: place(UNITS, &serde_id(&m.units)),
        tool_change: place(TOOL_CHANGES, &serde_id(&m.tool_change)),
        spindle_start: place(SPINDLE_STARTS, &serde_id(&m.spindle_start)),
        spindle_delay_s: m.spindle_delay_s,
        change_spot: m.change_spot,
        change_spot_x: m.change_spot_x,
        change_spot_y: m.change_spot_y,
        safe_z: m.safe_z,
        plunge_gap: m.plunge_gap.map(|v| crate::routing_shared::number(v, 3)).unwrap_or_default(),
        home_x: m.home_x,
        home_y: m.home_y,
        home_z: m.home_z,
        return_home: m.return_home,
        laser_s_max: m.laser_setup.s_max,
        laser_dynamic_power: m.laser_setup.dynamic_power,
        laser_enable_steppers: m.laser_setup.enable_steppers,
        laser_air_assist_codes: m.laser_setup.air_assist_codes,
        laser_return_home: m.laser_setup.return_home,
        travel_x: m.travel_x.map(|v| crate::routing_shared::number(v, 3)).unwrap_or_default(),
        travel_y: m.travel_y.map(|v| crate::routing_shared::number(v, 3)).unwrap_or_default(),
        travel_z: m.travel_z.map(|v| crate::routing_shared::number(v, 3)).unwrap_or_default(),
        max_rpm: m.max_rpm.map(|v| crate::routing_shared::number(v, 0)).unwrap_or_default(),
        max_feed: m.max_feed.map(|v| crate::routing_shared::number(v, 0)).unwrap_or_default(),
        library: m.library.as_ref().and_then(|lib| libraries.iter().position(|l| l == lib)).map_or(0, |at| at + 1),
        rotary: m.rotary.is_some(),
        rotary_word: m.rotary.as_ref().map_or(0, |r| place(ROTARY_WORDS, &serde_id(&r.word))),
        rotary_speed: m.rotary.as_ref().and_then(|r| r.max_speed).unwrap_or(0.0),
        // The state has the model's own field names.
        ..head_fields(m.drill_bank.as_ref().and_then(|b| serde_json::to_value(b).ok()).and_then(|v| serde_json::from_value(v).ok()))
    }
}

/// Where `id` sits in a choice list; `""` and anything unknown sit at 0, the unset entry.
fn place(options: &[(&str, &str)], id: &str) -> usize {
    options.iter().position(|(o, _)| *o == id).unwrap_or(0)
}

fn id_at(options: &[(&'static str, &'static str)], at: usize) -> &'static str {
    options.get(at).map_or("", |(o, _)| o)
}

/// A value's serde name, or `""` for `null`.
fn serde_id<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

impl MachineForm {
    fn params(&self) -> Result<Value, String> {
        let (f, was) = (&self.fields, &self.opened);
        let mut p = Map::new();
        if let Some(id) = &self.id {
            p.insert("machine".into(), json!(id));
        }
        if f.name.trim().is_empty() {
            return Err(tr!("routing_machine.name_required").to_string());
        }
        let new = self.id.is_none();
        // The map goes in as a parameter, not a capture: the fields that may be unset are inserted
        // directly below (their typed parse can refuse), and a capturing closure would hold `p`.
        let send = |p: &mut Map<String, Value>, key: &str, changed: bool, value: Value| {
            if new || changed {
                p.insert(key.into(), value);
            }
        };
        send(&mut p, "name", f.name != was.name, json!(f.name.trim()));
        send(&mut p, "notes", f.notes != was.notes, json!(f.notes.trim()));
        send(&mut p, "spindle", f.spindle != was.spindle, json!(f.spindle));
        send(&mut p, "laser", f.laser != was.laser, json!(f.laser));
        send(&mut p, "dialect", f.dialect != was.dialect, json!(id_at(DIALECTS, f.dialect)));
        let units = id_at(UNITS, f.units);
        send(&mut p, "units", f.units != was.units, json!(if units.is_empty() { Value::Null } else { json!(units) }));
        send(&mut p, "tool_change", f.tool_change != was.tool_change, json!(id_at(TOOL_CHANGES, f.tool_change)));
        let start = id_at(SPINDLE_STARTS, f.spindle_start);
        send(&mut p, "spindle_start", f.spindle_start != was.spindle_start, json!(if start.is_empty() { Value::Null } else { json!(start) }));
        send(&mut p, "spindle_delay_s", (f.spindle_delay_s - was.spindle_delay_s).abs() > f64::EPSILON, json!(f.spindle_delay_s));
        send(&mut p, "change_spot", f.change_spot != was.change_spot, json!(f.change_spot));
        send(&mut p, "change_spot_x", (f.change_spot_x - was.change_spot_x).abs() > f64::EPSILON, json!(f.change_spot_x));
        send(&mut p, "change_spot_y", (f.change_spot_y - was.change_spot_y).abs() > f64::EPSILON, json!(f.change_spot_y));
        send(&mut p, "safe_z", (f.safe_z - was.safe_z).abs() > f64::EPSILON, json!(f.safe_z));
        if new || f.plunge_gap != was.plunge_gap {
            p.insert("plunge_gap".into(), json!(opt_length(&f.plunge_gap)?));
        }
        send(&mut p, "home_x", (f.home_x - was.home_x).abs() > f64::EPSILON, json!(f.home_x));
        send(&mut p, "home_y", (f.home_y - was.home_y).abs() > f64::EPSILON, json!(f.home_y));
        send(&mut p, "home_z", (f.home_z - was.home_z).abs() > f64::EPSILON, json!(f.home_z));
        send(&mut p, "return_home", f.return_home != was.return_home, json!(f.return_home));
        let laser_changed = (f.laser_s_max - was.laser_s_max).abs() > f64::EPSILON
            || f.laser_dynamic_power != was.laser_dynamic_power
            || f.laser_enable_steppers != was.laser_enable_steppers
            || f.laser_air_assist_codes != was.laser_air_assist_codes
            || f.laser_return_home != was.laser_return_home;
        if new || laser_changed {
            p.insert(
                "laser_setup".into(),
                json!({
                    "s_max": f.laser_s_max,
                    "dynamic_power": f.laser_dynamic_power,
                    "enable_steppers": f.laser_enable_steppers,
                    "air_assist_codes": f.laser_air_assist_codes,
                    "return_home": f.laser_return_home,
                }),
            );
        }
        if new || f.travel_x != was.travel_x {
            p.insert("travel_x".into(), json!(opt_length(&f.travel_x)?));
        }
        if new || f.travel_y != was.travel_y {
            p.insert("travel_y".into(), json!(opt_length(&f.travel_y)?));
        }
        if new || f.travel_z != was.travel_z {
            p.insert("travel_z".into(), json!(opt_length(&f.travel_z)?));
        }
        if new || f.max_rpm != was.max_rpm {
            p.insert("max_rpm".into(), json!(opt_number(&f.max_rpm)?));
        }
        if new || f.max_feed != was.max_feed {
            p.insert("max_feed".into(), json!(opt_number(&f.max_feed)?));
        }
        let head = |f: &Fields| {
            f.drill_bank.then(|| {
                json!({
                    "spindles": f.head_spindles.round() as u32,
                    "spacing": f.head_spacing,
                    "direction": id_at(HEAD_DIRECTIONS, f.head_direction),
                    "offset_x": f.head_offset_x,
                    "offset_y": f.head_offset_y,
                })
            })
        };
        let given = head(f).filter(|_| f.spindle);
        if new || given != head(was).filter(|_| was.spindle) {
            p.insert("drill_bank".into(), given.unwrap_or(Value::Null));
        }
        let rotary = |f: &Fields| f.rotary.then(|| json!({"word": id_at(ROTARY_WORDS, f.rotary_word), "max_speed": f.rotary_speed}));
        let given = rotary(f).filter(|_| f.spindle);
        if new || given != rotary(was).filter(|_| was.spindle) {
            p.insert("rotary".into(), given.unwrap_or(Value::Null));
        }
        if new || f.library != was.library {
            p.insert("library".into(), json!(self.library_name(f.library)));
        }
        Ok(Value::Object(p))
    }

    /// The library the picker's entry `at` names: `""` for None, which clears the machine's.
    fn library_name(&self, at: usize) -> &str {
        at.checked_sub(1).and_then(|at| self.libraries.get(at)).map_or("", String::as_str)
    }
}

/// A typed length in mm, or `None` when the field is empty (unset).
fn opt_length(text: &str) -> Result<Option<f64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    crate::prefs::parse_length_mm(text, 1.0).map(Some).ok_or_else(|| tr!("routing_machine.bad_length", entry = text))
}

/// A typed number, or `None` when the field is empty (unset).
fn opt_number(text: &str) -> Result<Option<f64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<f64>().ok().filter(|v| v.is_finite()).map(Some).ok_or_else(|| tr!("routing_machine.bad_number", entry = text))
}

pub fn command_id(s: &MachineForm) -> &'static str {
    if s.id.is_none() { "routing.machine.add" } else { "routing.machine.edit" }
}

pub fn title(s: &MachineForm) -> &'static str {
    if s.id.is_none() { "cmd.routing.machine.add" } else { "cmd.routing.machine.edit" }
}

pub fn commands(s: &MachineForm) -> Result<Vec<(String, Value)>, String> {
    Ok(vec![(command_id(s).to_string(), s.params()?)])
}

pub fn rows(app: &crate::SolveApp, host: &mut impl ToolBody, s: &mut MachineForm) {
    let dialects: Vec<&str> = DIALECTS.iter().map(|(_, name)| *name).collect();
    let units: Vec<&str> = UNITS.iter().map(|(_, key)| solidcraft_ui_text::tr_by_id(key)).collect();
    let tool_changes: Vec<&str> = TOOL_CHANGES.iter().map(|(_, key)| solidcraft_ui_text::tr_by_id(key)).collect();
    let spindle_starts: Vec<&str> = SPINDLE_STARTS.iter().map(|(_, key)| solidcraft_ui_text::tr_by_id(key)).collect();
    let lib_options: Vec<String> = std::iter::once(tr!("routing_machine.library_none").to_string()).chain(s.libraries.iter().cloned()).collect();
    let lib_options: Vec<&str> = lib_options.iter().map(String::as_str).collect();
    let decimals = app.preferences.length_decimals;
    let f = &mut s.fields;
    // The spindle's rows show only for a machine with a spindle, and the laser's only for one with
    // a laser. A hidden row keeps its value, so turning the toggle back on loses nothing; the
    // toggles' new state shows from the next frame.
    let (spindle, laser) = (f.spindle, f.laser);
    let mut limits = vec![
        Field::text("travel_x", tr!("routing_machine.travel_x"), &mut f.travel_x, "").target("dialog:routing_machine:travel_x"),
        Field::text("travel_y", tr!("routing_machine.travel_y"), &mut f.travel_y, "").target("dialog:routing_machine:travel_y"),
        Field::text("travel_z", tr!("routing_machine.travel_z"), &mut f.travel_z, "").target("dialog:routing_machine:travel_z"),
    ];
    if spindle {
        limits.push(Field::text("max_rpm", tr!("routing_machine.max_rpm"), &mut f.max_rpm, "").target("dialog:routing_machine:max_rpm"));
    }
    limits.push(Field::text("max_feed", tr!("routing_machine.max_feed"), &mut f.max_feed, "").target("dialog:routing_machine:max_feed"));
    limits.push(Field::hint("limits_hint", tr!("routing_machine.limits_hint")));
    let laser_rows = vec![
        Field::numeric("laser_s_max", Numeric::Number(tr!("routing.setup.laser_s_max"), &mut f.laser_s_max, 1.0..=100_000.0, 1.0, ""))
            .target("dialog:routing_machine:laser_s_max"),
        Field::toggle("laser_dynamic_power", tr!("routing.setup.laser_dynamic_power"), &mut f.laser_dynamic_power)
            .target("dialog:routing_machine:laser_dynamic_power"),
        Field::toggle("laser_enable_steppers", tr!("routing.setup.laser_steppers"), &mut f.laser_enable_steppers)
            .target("dialog:routing_machine:laser_enable_steppers"),
        Field::toggle("laser_air_assist_codes", tr!("routing.setup.laser_air_assist"), &mut f.laser_air_assist_codes)
            .target("dialog:routing_machine:laser_air_assist_codes"),
        Field::toggle("laser_return_home", tr!("routing.setup.laser_return_home"), &mut f.laser_return_home)
            .target("dialog:routing_machine:laser_return_home"),
    ];
    let head_directions: Vec<&str> = HEAD_DIRECTIONS.iter().map(|(_, key)| solidcraft_ui_text::tr_by_id(key)).collect();
    let rotary_words: Vec<&str> = ROTARY_WORDS.iter().map(|(_, key)| solidcraft_ui_text::tr_by_id(key)).collect();
    let has_rotary = f.rotary;
    let mut rotary_rows = vec![Field::toggle("rotary", tr!("routing_machine.rotary"), &mut f.rotary).target("dialog:routing_machine:rotary")];
    if has_rotary {
        rotary_rows.extend([
            Field::choice("rotary_word", tr!("routing_machine.rotary_word"), &mut f.rotary_word, &rotary_words)
                .target("dialog:routing_machine:rotary_word"),
            Field::numeric("rotary_speed", Numeric::Number(tr!("routing_machine.rotary_speed"), &mut f.rotary_speed, 0.0..=1e6, 100.0, " °/min"))
                .target("dialog:routing_machine:rotary_speed"),
            Field::hint("rotary_hint", tr!("routing_machine.rotary_hint")),
        ]);
    }
    let has_head = f.drill_bank;
    let mut head_rows =
        vec![Field::toggle("drill_bank", tr!("routing_machine.drill_bank"), &mut f.drill_bank).target("dialog:routing_machine:drill_bank")];
    if has_head {
        let most = f64::from(*BANK_SPINDLES.start())..=f64::from(*BANK_SPINDLES.end());
        head_rows.extend([
            Field::numeric("head_spindles", Numeric::Number(tr!("routing.head.spindles"), &mut f.head_spindles, most, 1.0, ""))
                .target("dialog:routing_machine:head_spindles"),
            Field::numeric(
                "head_spacing",
                Numeric::BoundedLength(tr!("routing.head.spacing"), &mut f.head_spacing, "mm", decimals, 0.01..=1000.0, 0.5),
            )
            .target("dialog:routing_machine:head_spacing"),
            Field::choice("head_direction", tr!("routing.head.direction"), &mut f.head_direction, &head_directions)
                .target("dialog:routing_machine:head_direction"),
            Field::numeric(
                "head_offset_x",
                Numeric::BoundedLength(tr!("routing_machine.head_offset_x"), &mut f.head_offset_x, "mm", decimals, -1e4..=1e4, 0.5),
            )
            .target("dialog:routing_machine:head_offset_x"),
            Field::numeric(
                "head_offset_y",
                Numeric::BoundedLength(tr!("routing_machine.head_offset_y"), &mut f.head_offset_y, "mm", decimals, -1e4..=1e4, 0.5),
            )
            .target("dialog:routing_machine:head_offset_y"),
            Field::hint("head_hint", tr!("routing_machine.head_hint")),
        ]);
    }
    // Read before the rows borrow the fields: the spot's place shows only while it is on.
    let spot = f.change_spot;
    let mut rows = vec![
        Field::text("name", tr!("routing_tool.name"), &mut f.name, "").target("dialog:routing_machine:name"),
        Field::text("notes", tr!("routing_tool.notes"), &mut f.notes, "").target("dialog:routing_machine:notes"),
        Field::toggle("spindle", tr!("routing_machine.spindle"), &mut f.spindle).target("dialog:routing_machine:spindle"),
        Field::toggle("laser", tr!("routing_machine.laser"), &mut f.laser).target("dialog:routing_machine:laser"),
        Field::choice("dialect", tr!("routing.setup.dialect"), &mut f.dialect, &dialects).target("dialog:routing_machine:dialect"),
        Field::choice("units", tr!("routing.setup.gcode_units"), &mut f.units, &units).target("dialog:routing_machine:units"),
    ];
    if spindle {
        rows.extend([
            Field::choice("tool_change", tr!("routing.setup.tool_change"), &mut f.tool_change, &tool_changes)
                .target("dialog:routing_machine:tool_change"),
            Field::toggle("change_spot", tr!("routing.setup.change_spot"), &mut f.change_spot).target("dialog:routing_machine:change_spot"),
        ]);
        if spot {
            rows.extend([
                Field::numeric(
                    "change_spot_x",
                    Numeric::BoundedLength(tr!("routing.setup.change_spot_x"), &mut f.change_spot_x, "mm", decimals, 0.0..=1e6, 0.5),
                )
                .target("dialog:routing_machine:change_spot_x"),
                Field::numeric(
                    "change_spot_y",
                    Numeric::BoundedLength(tr!("routing.setup.change_spot_y"), &mut f.change_spot_y, "mm", decimals, 0.0..=1e6, 0.5),
                )
                .target("dialog:routing_machine:change_spot_y"),
            ]);
        }
        rows.extend([
            Field::choice("spindle_start", tr!("routing.setup.spindle_start"), &mut f.spindle_start, &spindle_starts)
                .target("dialog:routing_machine:spindle_start"),
            Field::numeric("spindle_delay_s", Numeric::Number(tr!("routing.setup.spindle_delay"), &mut f.spindle_delay_s, 0.0..=600.0, 0.5, " s"))
                .target("dialog:routing_machine:spindle_delay_s"),
        ]);
    }
    rows.extend([
        Field::numeric("safe_z", Numeric::BoundedLength(tr!("routing.setup.safe_z"), &mut f.safe_z, "mm", decimals, 0.001..=1e6, 0.5))
            .target("dialog:routing_machine:safe_z"),
        Field::text("plunge_gap", tr!("routing_machine.plunge_gap"), &mut f.plunge_gap, "").target("dialog:routing_machine:plunge_gap"),
        Field::hint("plunge_gap_hint", tr!("routing_machine.plunge_gap_hint")),
        Field::numeric("home_x", Numeric::BoundedLength(tr!("routing.setup.home_x"), &mut f.home_x, "mm", decimals, -1e6..=1e6, 0.5))
            .target("dialog:routing_machine:home_x"),
        Field::numeric("home_y", Numeric::BoundedLength(tr!("routing.setup.home_y"), &mut f.home_y, "mm", decimals, -1e6..=1e6, 0.5))
            .target("dialog:routing_machine:home_y"),
        Field::numeric("home_z", Numeric::BoundedLength(tr!("routing.setup.home_z"), &mut f.home_z, "mm", decimals, 0.001..=1e6, 0.5))
            .target("dialog:routing_machine:home_z"),
        Field::toggle("return_home", tr!("routing.setup.return_home"), &mut f.return_home).target("dialog:routing_machine:return_home"),
        Field::section("limits", tr!("routing_machine.limits"), true, limits),
    ]);
    if spindle {
        rows.push(Field::section("drill_head", tr!("routing.head.section"), true, head_rows));
        rows.push(Field::section("rotary_axis", tr!("routing_machine.rotary_section"), true, rotary_rows));
    }
    if laser {
        rows.push(Field::section("laser_settings", tr!("routing.setup.laser"), true, laser_rows));
    }
    rows.push(Field::choice("library", tr!("routing_machine.library"), &mut f.library, &lib_options).target("dialog:routing_machine:library"));
    host.show(rows);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edited(change: impl FnOnce(&mut Fields)) -> Result<Value, String> {
        let opened =
            Fields { name: "Test router".into(), spindle: true, travel_x: "1000".into(), max_rpm: "18000".into(), units: 1, ..Fields::default() };
        let mut form = MachineForm { id: Some("test-router".into()), fields: opened.clone(), opened, libraries: vec!["shop-tools".into()] };
        change(&mut form.fields);
        form.params()
    }

    /// A head is sent whole, taken away with `null`, and left alone when nothing of it changed; its
    /// values are as the machine holds them.
    #[test]
    fn a_drill_head_is_sent_whole_or_taken_away() {
        let head = |spindles: u32| json!({"spindles": spindles, "spacing": 32.0, "direction": "x_plus", "offset_x": 0.0, "offset_y": 0.0});
        let fresh = |f: &mut Fields| {
            *f = Fields {
                name: f.name.clone(),
                spindle: true,
                travel_x: f.travel_x.clone(),
                max_rpm: f.max_rpm.clone(),
                units: f.units,
                ..head_fields(None)
            }
        };
        let on = |f: &mut Fields| {
            fresh(f);
            f.drill_bank = true;
            f.head_spindles = 7.0;
        };
        assert_eq!(edited(fresh), Ok(json!({"machine": "test-router"})), "no head: nothing sent");
        assert_eq!(edited(on), Ok(json!({"machine": "test-router", "drill_bank": head(7)})));
        let held = MachineHead { offset_x: -100.0, ..MachineHead::default() };
        let opened = Fields { name: "Shop".into(), spindle: true, ..head_fields(Some(held)) };
        let mut form = MachineForm { id: Some("shop".into()), fields: opened.clone(), opened, libraries: vec![] };
        assert_eq!(form.params(), Ok(json!({"machine": "shop"})));
        form.fields.drill_bank = false;
        assert_eq!(form.params(), Ok(json!({"machine": "shop", "drill_bank": null})));
    }

    #[test]
    fn a_rotary_axis_is_sent_whole_or_taken_away() {
        let opened = |rotary| Fields { name: "Shop".into(), spindle: true, rotary, rotary_speed: 3600.0, ..head_fields(None) };
        let sent =
            |was: bool, now: bool| MachineForm { id: Some("shop".into()), fields: opened(now), opened: opened(was), libraries: vec![] }.params();
        assert_eq!(sent(true, true), Ok(json!({"machine": "shop"})));
        assert_eq!(sent(false, true), Ok(json!({"machine": "shop", "rotary": {"word": "a", "max_speed": 3600.0}})));
        assert_eq!(sent(true, false), Ok(json!({"machine": "shop", "rotary": null})));
    }

    #[test]
    fn edit_sends_only_what_changed() {
        assert_eq!(edited(|_| {}), Ok(json!({"machine": "test-router"})));
        assert_eq!(edited(|f| f.notes = "  Oiled  ".into()), Ok(json!({"machine": "test-router", "notes": "Oiled"})));
        assert_eq!(edited(|f| f.laser = true), Ok(json!({"machine": "test-router", "laser": true})));
        assert_eq!(edited(|f| f.units = 0), Ok(json!({"machine": "test-router", "units": null})));
        assert_eq!(edited(|f| f.dialect = 4), Ok(json!({"machine": "test-router", "dialect": "marlin"})));
        assert!(edited(|f| f.name = "  ".into()).is_err());
    }

    #[test]
    fn empty_fields_clear_and_typed_ones_parse() {
        assert_eq!(edited(|f| f.travel_x = String::new()), Ok(json!({"machine": "test-router", "travel_x": null})));
        assert_eq!(edited(|f| f.max_rpm = " 20000 ".into()), Ok(json!({"machine": "test-router", "max_rpm": 20000.0})));
        assert_eq!(edited(|f| f.plunge_gap = "2.5".into()), Ok(json!({"machine": "test-router", "plunge_gap": 2.5})));
        assert_eq!(edited(|f| f.library = 1), Ok(json!({"machine": "test-router", "library": "shop-tools"})));
        // Moving a machine off its library to the picker's None clears it; a machine that opens on
        // None and stays there changes nothing, as every other unchanged field does.
        let mut form = MachineForm {
            id: Some("test-router".into()),
            fields: Fields { name: "Test router".into(), library: 1, ..Fields::default() },
            opened: Fields { name: "Test router".into(), library: 1, ..Fields::default() },
            libraries: vec!["shop-tools".into()],
        };
        form.fields.library = 0;
        assert_eq!(form.params(), Ok(json!({"machine": "test-router", "library": ""})));
        assert_eq!(edited(|f| f.library = 0), Ok(json!({"machine": "test-router"})));
        // A refused parse keeps the form open with its reason. Whether the catalog is loaded
        // depends on which tests ran first in the process: the reason is then the text, with the
        // entry in it, else the message id.
        let refused = |e: &str, id: &str, entry: &str| e == id || e.contains(entry);
        let err = edited(|f| f.travel_x = "far".into()).unwrap_err();
        assert!(refused(&err, "routing_machine.bad_length", "far"), "{err}");
        let err = edited(|f| f.max_rpm = "fast".into()).unwrap_err();
        assert!(refused(&err, "routing_machine.bad_number", "fast"), "{err}");
    }

    #[test]
    fn a_new_machine_sends_every_field() {
        let mut form = MachineForm { id: None, fields: Fields::default(), opened: Fields::default(), libraries: Vec::new() };
        form.fields.name = "Second router".into();
        let sent = form.params().unwrap();
        for key in [
            "name",
            "notes",
            "spindle",
            "laser",
            "dialect",
            "units",
            "tool_change",
            "spindle_start",
            "spindle_delay_s",
            "change_spot",
            "change_spot_x",
            "change_spot_y",
            "safe_z",
            "plunge_gap",
            "home_x",
            "home_y",
            "home_z",
            "return_home",
            "laser_setup",
            "travel_x",
            "travel_y",
            "travel_z",
            "max_rpm",
            "max_feed",
            "library",
        ] {
            assert!(sent.get(key).is_some(), "{key} is sent for a new machine");
        }
        assert_eq!(sent["name"], "Second router");
        assert_eq!(sent["units"], Value::Null, "the machine follows the job's units until told otherwise");
    }

    /// The new form's fields are the library's own defaults, as `routing.machine.add` makes them.
    #[test]
    fn the_new_form_opens_on_the_library_defaults() {
        let d = solidcraft_engine::feature_routing::Machine::default();
        let f = default_fields();
        assert_eq!((f.spindle, f.laser), (d.spindle, d.laser));
        assert_eq!(f.dialect, place(DIALECTS, &serde_id(&d.dialect)));
        assert_eq!(f.units, place(UNITS, &serde_id(&d.units)), "unset units follow the job");
        assert_eq!(f.spindle_start, place(SPINDLE_STARTS, &serde_id(&d.spindle_start)));
        assert_eq!(f.safe_z, d.safe_z);
        assert_eq!(f.home_z, d.home_z);
        assert_eq!(f.laser_s_max, d.laser_setup.s_max);
        assert!(f.travel_x.is_empty() && f.max_rpm.is_empty() && f.plunge_gap.is_empty(), "no limit is set until one is typed");
    }
}
