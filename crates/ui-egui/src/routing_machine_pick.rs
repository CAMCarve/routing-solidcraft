//! The Machine Setup's machine (#91): the user's machines for the form's picker and the job's link
//! to them, and the form's machine actions — reset a row or all of them to the machine, update
//! from a machine edited since, make a machine from the form, delete the one picked, save the
//! form into it, add a machine the list lacks from the design's copy, and Manage machines…
//!
//! The list (`app.routing_machines`) and the link (`app.routing_machine_link`) are read by
//! [`refresh`] when the form opens and after each machine command, so no frame reads the file.
//! The form's rows only read the app, so its buttons are pressed into [`MachineUi`] and run here,
//! from [`tick`], each through the `routing.machine.*` or `routing.machine_setup` command: the form
//! computes nothing on its own.

use serde_json::{Map, Value, json};
use solidcraft_engine::schema::routing::MachineState;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs_routing_setup::{MACHINE, RoutingSetup};

/// The job's machine against the user's list, as `routing.machine_setup` reports it
/// (`machine_link`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Link {
    /// The machine's id in the list, when the design is linked to one.
    pub id: Option<String>,
    pub in_list: bool,
    pub changed: bool,
    /// The settings the job overrides, by the names `reset` takes.
    pub overrides: Vec<String>,
}

impl Link {
    fn of(v: &Value) -> Option<Self> {
        let v = v.as_object()?;
        Some(Self {
            id: v.get("id").and_then(Value::as_str).map(str::to_string),
            in_list: v.get("in_list").and_then(Value::as_bool).unwrap_or(false),
            changed: v.get("changed").and_then(Value::as_bool).unwrap_or(false),
            overrides: v.get("overrides").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
        })
    }
}

/// A machine action that asks first: the second press does it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ask {
    Delete,
    Save,
}

/// The form's machine buttons, pressed this frame, and what waits on a second press.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MachineUi {
    pub reset_all: bool,
    pub update: bool,
    pub new: bool,
    pub create: bool,
    pub delete: bool,
    pub save: bool,
    pub add: bool,
    pub manage: bool,
    /// One per row: its Reset to machine.
    pub resets: Vec<bool>,
    /// New machine… was pressed: the name row and Make the machine show.
    pub naming: bool,
    pub new_name: String,
    pub ask: Option<Ask>,
}

/// Read the user's machines and the job's link to them. A list that can't be read offers none
/// (the Machines panel says why).
pub(crate) fn refresh(app: &mut SolveApp) {
    let list = app.session.execute("routing.machine.list", &json!({}));
    app.routing_machines = list.ok().and_then(|r| serde_json::from_value(r["machines"].clone()).ok()).unwrap_or_default();
    let setup = app.session.execute(MACHINE, &json!({}));
    app.routing_machine_link = setup.ok().and_then(|r| Link::of(&r["machine_link"]));
}

/// A machine command ran elsewhere (the Machines panel, a plugin): the open Machine Setup reads
/// the list and the link again, keeping what is typed in it.
pub(crate) fn changed(app: &mut SolveApp) {
    if form(app).is_none() {
        return;
    }
    refresh(app);
    sync(app);
}

/// The open Machine Setup form.
fn form(app: &mut SolveApp) -> Option<&mut RoutingSetup> {
    match app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::RoutingSetup(s)) if s.machine => Some(s),
        _ => None,
    }
}

/// The app's list and link into the open form.
fn sync(app: &mut SolveApp) {
    let (machines, link) = (app.routing_machines.clone(), app.routing_machine_link.clone());
    let laser = crate::dialogs_routing_setup::has_laser(app);
    if let Some(s) = form(app) {
        s.machines = machines;
        s.link = link;
        if s.picked.as_ref().is_some_and(|id| !s.machines.iter().any(|m| m.id == *id)) {
            s.picked = None;
            s.filled = None;
        }
        s.follow_machine(laser);
    }
}

/// Run the Machine Setup form's buttons pressed this frame.
pub(crate) fn tick(app: &mut SolveApp) {
    let units = crate::dialogs_routing_setup::job_gcode_units(app);
    let Some(s) = form(app) else { return };
    let ui = std::mem::take(&mut s.machine_ui);
    // What stays from frame to frame: the name being typed, and an ask waiting.
    s.machine_ui =
        MachineUi { naming: ui.naming, new_name: ui.new_name.clone(), ask: ui.ask, resets: vec![false; ui.resets.len()], ..MachineUi::default() };
    let known = s.known().map(|m| m.id.clone());
    let rows: Vec<&'static str> = s.row_keys();
    let pressed_ask = ui.delete || ui.save;
    if !pressed_ask && (ui.reset_all || ui.update || ui.new || ui.create || ui.add || ui.manage || ui.resets.iter().any(|r| *r)) {
        s.machine_ui.ask = None;
    }
    if ui.manage {
        app.start("routing.machine.list");
        return;
    }
    if ui.new {
        s.machine_ui.naming = !ui.naming;
        s.machine_ui.new_name.clear();
        return;
    }
    if let Some(key) = ui.resets.iter().position(|r| *r).and_then(|i| rows.get(i)) {
        reload_after(app, json!({ "reset": [key.replace('.', "_")] }));
        return;
    }
    if ui.reset_all {
        reload_after(app, json!({ "reset": "all" }));
        return;
    }
    if ui.update {
        reload_after(app, json!({ "update": true }));
        return;
    }
    if ui.create {
        create(app);
        return;
    }
    if ui.add {
        add_copy(app);
        return;
    }
    let Some(id) = known else { return };
    let asked = |ask: Ask| ui.ask == Some(ask);
    if ui.delete {
        if !asked(Ask::Delete) {
            s.machine_ui.ask = Some(Ask::Delete);
            return;
        }
        s.machine_ui.ask = None;
        run(app, "routing.machine.delete", json!({ "machine": id }));
    } else if ui.save {
        if !asked(Ask::Save) {
            s.machine_ui.ask = Some(Ask::Save);
            return;
        }
        s.machine_ui.ask = None;
        let follows = s.known().is_some_and(|m| m.units.is_none());
        let mut p = s.settings();
        p.insert("machine".into(), json!(id));
        if follows {
            keep_following_units(&mut p, units);
        }
        run(app, "routing.machine.edit", Value::Object(p));
    }
}

/// A command for the library, run from the form: a refusal stands on the form, and the list and
/// the link are read again either way.
fn run(app: &mut SolveApp, command: &str, params: Value) -> Option<Value> {
    let out = app.run(command, params);
    let reply = match out {
        Ok(reply) => Some(reply),
        Err(e) => {
            if let Some(d) = app.dialog.as_mut() {
                d.error = Some(e);
            }
            None
        }
    };
    refresh(app);
    sync(app);
    reply
}

/// `routing.machine_setup` with `params` — a reset or an update, which writes the job — and the
/// form opened again on what it wrote.
fn reload_after(app: &mut SolveApp, params: Value) {
    if let Err(e) = app.run(MACHINE, params) {
        if let Some(d) = app.dialog.as_mut() {
            d.error = Some(e);
        }
        return;
    }
    refresh(app);
    if let Some((Kind::RoutingSetup(fresh), _)) = crate::dialogs_routing_setup::start(app, MACHINE)
        && let Some(d) = app.dialog.as_mut()
    {
        d.kind = Kind::RoutingSetup(fresh);
        d.error = None;
    }
}

/// New machine… then Make the machine: a machine made from the form's settings under the name
/// typed, which the form then picks.
fn create(app: &mut SolveApp) {
    let units = crate::dialogs_routing_setup::job_gcode_units(app);
    let Some(s) = form(app) else { return };
    let name = s.machine_ui.new_name.trim().to_string();
    if name.is_empty() {
        return;
    }
    let mut p = s.settings();
    p.insert("name".into(), json!(name));
    p.insert("spindle".into(), json!(s.spindle));
    p.insert("laser".into(), json!(s.laser));
    keep_following_units(&mut p, units);
    if let Some(reply) = run(app, "routing.machine.add", Value::Object(p))
        && let Some(id) = reply["machine"].as_str().map(str::to_string)
    {
        let units = crate::dialogs_routing_setup::job_gcode_units(app);
        if let Some(s) = form(app) {
            s.machine_ui.naming = false;
            s.machine_ui.new_name.clear();
            s.pick(&id, units);
        }
    }
}

/// Add it to my machines: the machine the design keeps a copy of, put back in the user's list as
/// it was picked. A name with no copy (a design from before the machine list) becomes a machine
/// of the form's settings.
fn add_copy(app: &mut SolveApp) {
    let copy = app.session.doc.routing.as_ref().and_then(|r| r.setup.machine_entry.clone());
    // The copy keeps its id, so the job's link (by id, #93) finds it again.
    let params = match copy.and_then(|m| serde_json::to_value(m).ok()) {
        Some(Value::Object(m)) => Value::Object(m),
        _ => {
            let Some(s) = form(app) else { return };
            if s.name.trim().is_empty() {
                return;
            }
            let mut p = s.settings();
            p.insert("name".into(), json!(s.name.trim()));
            p.insert("spindle".into(), json!(s.spindle));
            p.insert("laser".into(), json!(s.laser));
            Value::Object(p)
        }
    };
    run(app, "routing.machine.add", params);
}

/// G-code units that are the job's leave a machine following the job's units rather than pin them:
/// the form shows the job's units for such a machine, and writing them would fix it to this job's.
fn keep_following_units(p: &mut Map<String, Value>, job_units: &str) {
    if p.get("units").and_then(Value::as_str) == Some(job_units) {
        p.remove("units");
    }
}

/// The machines the picker offers, by name: first No machine, then the job's machine when the list
/// lacks it, said so, then the list's.
pub(crate) struct Choices {
    /// Each choice's machine id, `None` for No machine and for a machine the list lacks.
    pub ids: Vec<Option<String>>,
    /// The name each gives the job.
    pub names: Vec<String>,
    pub labels: Vec<String>,
}

impl Choices {
    pub(crate) fn new(machines: &[MachineState], held: &str) -> Self {
        let mut out = Self { ids: vec![None], names: vec![String::new()], labels: vec![tr!("routing_machine_setup.none").to_string()] };
        let held = held.trim();
        if !held.is_empty() && !machines.iter().any(|m| names_machine(held, m)) {
            out.ids.push(None);
            out.names.push(held.to_string());
            out.labels.push(tr!("routing_machine_setup.not_in_list_choice", name = held));
        }
        let mut sorted: Vec<&MachineState> = machines.iter().collect();
        sorted.sort_by_key(|m| m.name.to_lowercase());
        for m in sorted {
            out.ids.push(Some(m.id.clone()));
            out.names.push(m.name.clone());
            out.labels.push(m.name.clone());
        }
        out
    }

    /// The choice the form shows: the machine picked, else the one the name links to, else the
    /// name the list lacks, else No machine.
    pub(crate) fn place(&self, picked: Option<&str>, linked: Option<&str>, name: &str) -> usize {
        let by_id = |id: &str| self.ids.iter().position(|i| i.as_deref() == Some(id));
        picked
            .and_then(by_id)
            .or_else(|| linked.and_then(by_id))
            .or_else(|| {
                (!name.trim().is_empty()).then(|| self.names.iter().position(|n| n.trim().to_lowercase() == name.trim().to_lowercase())).flatten()
            })
            .unwrap_or(0)
    }
}

/// Whether `held` names `m`, by its name or its id, in any case (the library's folding).
pub(crate) fn names_machine(held: &str, m: &MachineState) -> bool {
    let held = held.trim().to_lowercase();
    !held.is_empty() && (held == m.name.trim().to_lowercase() || held == m.id.to_lowercase())
}

/// The settings `routing.machine.add` and `routing.machine.edit` take, from a form's values by
/// the commands' own names: the laser's in `laser_setup`.
pub(crate) fn settings_of(values: impl IntoIterator<Item = (&'static str, Value)>) -> Map<String, Value> {
    let mut p = Map::new();
    let mut laser = Map::new();
    for (key, value) in values {
        if let Some(k) = key.strip_prefix("laser.") {
            laser.insert(k.into(), value);
        } else if key != "summary" {
            p.insert(key.into(), value);
        }
    }
    if !laser.is_empty() {
        p.insert("laser_setup".into(), Value::Object(laser));
    }
    p
}
