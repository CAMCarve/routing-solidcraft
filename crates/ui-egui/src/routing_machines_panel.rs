//! The Machines panel: the user's machine library, built like the Materials panel
//! ([`crate::routing_materials_panel`]) with the same rows and keyboard ([`crate::routing_shared`]).
//! The ribbon's Machines button (`ui.start` of `routing.machine.list`) opens it, and the Machine
//! Setup's Manage machines… button does too (#91).
//!
//! The library is the user's, not the design's: the rows are what the last `routing.machine.*`
//! command replied, read again when the panel is shown and when a machine command runs outside
//! it, and nothing here makes an undo step. New and Edit open [`crate::dialogs_routing_machine`].
//! Delete is asked twice, and names the design's tools that have cutting data for the machine or a
//! tool number on it. Editing changes no job by itself: a design keeps the settings it picked
//! until its job picks the machine again.

use serde_json::{Value, json};
use solidcraft_engine::schema::routing::{MachineState, RoutingDialect};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::routing_shared::{Row, RowEvents, two_line_row};
use crate::ui_kit;

/// The panel's title: the `routing.machine.list` command's own name.
pub(crate) const TITLE_KEY: &str = "cmd.routing.machine.list";

/// The most tools the delete ask names.
const NAMED_TOOLS: usize = 4;
/// The most machines a line of what Restore Starters did names.
const NAMED_MACHINES: usize = 12;

#[derive(Default)]
pub struct MachinesPanel {
    document: String,
    focus_pending: bool,
    /// The library as the last command replied it.
    machines: Vec<MachineState>,
    /// The machine the design's job is cut on: its `machine_name`, read from the design each frame.
    design_machine: Option<String>,
    /// The library is to be read again before the rows are drawn.
    stale: bool,
    /// The picked machine's id.
    pub picked: Option<String>,
    find: String,
    /// Show only machines with a spindle.
    spindle_only: bool,
    /// Show only machines with a laser.
    laser_only: bool,
    /// The last command's refusal, until the next one runs.
    pub error: Option<String>,
    /// What Restore Starters did, until the next command.
    note: Option<String>,
    /// The New or Edit form is open: once it closes the library is read again, and a machine it
    /// made is picked.
    form_open: bool,
    /// The form the New or Edit form opened over, returned once that closes.
    held: Option<crate::dialogs::Dialog>,
    /// The row the arrows just moved to: it takes the keyboard focus next frame.
    request_row_focus: Option<String>,
    /// The tool library folder's library names, for the form's default-library picker; read when
    /// a form opens, as the folder is made with a starter library the first time it runs.
    libraries: Vec<String>,
}

/// Open the panel for the current document.
pub fn open(app: &mut SolveApp) {
    app.routing_machines_panel =
        Some(MachinesPanel { document: app.session.document_id.clone(), focus_pending: true, stale: true, ..MachinesPanel::default() });
}

fn current(app: &SolveApp) -> Option<&MachinesPanel> {
    app.routing_machines_panel.as_ref().filter(|d| d.document == app.session.document_id)
}

pub(crate) fn available(app: &SolveApp) -> bool {
    current(app).is_some()
}

pub(crate) fn focus_pending(app: &SolveApp) -> bool {
    current(app).is_some_and(|d| d.focus_pending)
}

pub(crate) fn set_focus_pending(app: &mut SolveApp, pending: bool) {
    if let Some(d) = &mut app.routing_machines_panel
        && d.document == app.session.document_id
    {
        d.focus_pending = pending;
        // Shown again: another design's panel, or another SolidCraft, may have changed the library.
        d.stale |= pending;
    }
}

/// A command ran: one that changes the library has the panel read it again. The job's machine,
/// which the row's "this job" chip follows, is read from the design each frame instead, so a pick,
/// an undo or a plugin's change moves the chip whatever ran it.
pub(crate) fn command_ran(app: &mut SolveApp, id: &str) {
    if id.starts_with("routing.machine.") && id != "routing.machine.list" {
        if let Some(d) = &mut app.routing_machines_panel {
            d.stale = true;
        }
        // The open Machine Setup's picker reads the list again (#91).
        crate::routing_machine_pick::changed(app);
    }
}

/// Whether the panel lists the machine `id`, for the row menu.
pub(crate) fn holds(app: &SolveApp, id: &str) -> bool {
    current(app).is_some_and(|d| d.find_id(id).is_some())
}

/// The row menu of a machine.
pub(crate) fn menu_items(app: &SolveApp, id: &str) -> Vec<crate::ui_kit::Item> {
    use crate::ui_kit::Item;
    if !holds(app, id) {
        return Vec::new();
    }
    let item = |command: &str, label: &str, icon: &'static str| Item::action(command, label, icon).with(json!({ "machine": id }));
    vec![
        item("ui.machineEdit", tr!("routing_machines_panel.menu_edit"), "edit"),
        item("ui.machineCopy", tr!("routing_machines_panel.menu_copy"), "copy"),
        Item::sep(),
        item("ui.machineDelete", tr!("routing_machines_panel.menu_delete"), "delete"),
    ]
}

/// Run one of [`menu_items`] on the machine `id`.
pub(crate) fn menu_pick(app: &mut SolveApp, command: &str, id: &str) {
    with_panel(app, |app, d| match command {
        "ui.machineEdit" => edit(app, d, id),
        "ui.machineCopy" => {
            if let Some(reply) = run(app, d, "routing.machine.copy", json!({ "machine": id })) {
                d.picked = reply["machine"].as_str().map(str::to_string);
            }
        }
        _ => delete_asked(app, d, id),
    });
}

pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    let menu = with_panel(app, |app, d| body(app, ui, d)).flatten();
    if let Some((at, id)) = menu {
        crate::context_menu::open_for(app, at, crate::context_menu::Target::Machine { id });
    }
}

fn with_panel<T>(app: &mut SolveApp, f: impl FnOnce(&mut SolveApp, &mut MachinesPanel) -> T) -> Option<T> {
    let mut d = app.routing_machines_panel.take().filter(|d| d.document == app.session.document_id)?;
    let out = f(app, &mut d);
    app.routing_machines_panel = Some(d);
    Some(out)
}

impl MachinesPanel {
    fn find_id(&self, id: &str) -> Option<&MachineState> {
        self.machines.iter().find(|m| m.id == id)
    }
}

/// Run a machine command: the panel takes the library from its reply, or keeps its refusal.
fn run(app: &mut SolveApp, d: &mut MachinesPanel, command: &str, params: Value) -> Option<Value> {
    d.note = None;
    d.error = None;
    let read = app.run(command, params).and_then(|reply| {
        let machines = serde_json::from_value(reply["machines"].clone()).map_err(|e| e.to_string())?;
        Ok((reply, machines))
    });
    match read {
        Ok((reply, machines)) => {
            d.machines = machines;
            Some(reply)
        }
        Err(e) => {
            d.error = Some(e);
            None
        }
    }
}

/// The tool library folder's library names, for the form's default-library picker. Empty when
/// the folder can't be read; the form then offers the machine's own library and nothing else.
fn tool_libraries(app: &mut SolveApp) -> Vec<String> {
    app.run("routing.library.list", json!({}))
        .ok()
        .and_then(|reply| reply["libraries"].as_array().cloned())
        .map_or_else(Vec::new, |libs| libs.iter().filter_map(|l| l["name"].as_str().map(str::to_string)).collect())
}

fn edit(app: &mut SolveApp, d: &mut MachinesPanel, id: &str) {
    if let Some(m) = d.machines.iter().find(|m| m.id == id) {
        d.held = crate::routing_material_pick::set_aside(app);
        d.libraries = tool_libraries(app);
        crate::dialogs_routing_machine::open(app, Some(m), &d.libraries);
        d.form_open = true;
    }
}

/// Asks before the machine `id` is deleted.
fn delete_asked(app: &mut SolveApp, d: &mut MachinesPanel, id: &str) {
    d.picked = Some(id.to_string());
    if let Some(m) = d.find_id(id) {
        let text = delete_ask(app, m);
        crate::routing_confirm::ask(app, crate::routing_confirm::Ask::DeleteMachine { id: id.to_string(), form: false }, &m.name, text);
    }
}

/// Deletes the machine `id`, once that was confirmed.
pub(crate) fn delete(app: &mut SolveApp, id: &str) {
    with_panel(app, |app, d| run(app, d, "routing.machine.delete", json!({ "machine": id })));
}

/// Whether `held` names `m`, by its name or its id, in any case — the library's own folding
/// (`to_lowercase`, so "FRÄSE" is "Fräse"), not ASCII's.
fn names_machine(held: &str, m: &MachineState) -> bool {
    let held = held.trim().to_lowercase();
    !held.is_empty() && (held == m.name.trim().to_lowercase() || held == m.id.to_lowercase())
}

/// The design's tools that have cutting data for `m` under its name or id, or a tool number on it.
fn tools_with_data(app: &SolveApp, m: &MachineState) -> Vec<String> {
    let tools = app.session.doc.routing.as_ref().map_or(&[][..], |r| &r.tools.tools);
    tools
        .iter()
        .filter(|t| t.cutting.iter().any(|c| names_machine(&c.machine, m)) || t.numbers.iter().any(|n| names_machine(&n.machine, m)))
        .map(|t| t.name.clone())
        .collect()
}

/// What the delete ask says.
fn delete_ask(app: &SolveApp, m: &MachineState) -> String {
    let tools = tools_with_data(app, m);
    if tools.is_empty() {
        return tr!("routing_confirm.machine").to_string();
    }
    let mut names = tools.iter().take(NAMED_TOOLS).cloned().collect::<Vec<_>>().join(", ");
    if tools.len() > NAMED_TOOLS {
        names.push_str(&format!(", … ({})", tools.len()));
    }
    tr!("routing_machines_panel.delete_used", tools = &names)
}

fn body(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut MachinesPanel) -> Option<(egui::Pos2, String)> {
    if app.dialog.as_ref().is_some_and(|d| !matches!(d.kind, crate::dialogs::Kind::RoutingMachine(_))) {
        // Another form took the place of the panel's: the one put aside is given up with it.
        d.form_open = false;
        d.held = None;
    }
    if d.form_open && app.dialog.is_none() {
        d.form_open = false;
        let before: Vec<String> = d.machines.iter().map(|m| m.id.clone()).collect();
        run(app, d, "routing.machine.list", json!({}));
        let made = d.machines.iter().find(|m| !before.contains(&m.id));
        if let Some(held) = d.held.take() {
            crate::routing_material_pick::put_back(app, held, None);
        }
        if let Some(made) = made {
            d.picked = Some(made.id.clone());
        }
        d.stale = false;
    }
    if std::mem::take(&mut d.stale)
        && let Some(reply) = run(app, d, "routing.machine.list", json!({}))
    {
        // The file could not be made: the starter machines are listed, with the reason.
        d.error = reply["starter_error"].as_str().map(str::to_string);
    }
    // A picked machine that is gone takes the pick away.
    if d.picked.as_ref().is_some_and(|id| d.find_id(id).is_none()) {
        d.picked = None;
    }
    // The job's machine, from the design itself: a pick, a rename, an undo or a plugin's change
    // moves the "this job" chip on the next frame.
    d.design_machine = app.session.doc.routing.as_ref().and_then(|r| r.setup.machine_name.clone());
    let row_focus = d.request_row_focus.take();
    toolbar(app, ui, d);
    let rows_top = ui.cursor().top();

    // The rows scroll; what there is to say keeps its own room below them.
    let t = Tokens::get();
    let gap = ui.spacing().item_spacing.y;
    let says = strip(d);
    let available = ui.available_height().max(1.0);
    let room: f32 = says
        .iter()
        .map(|(text, ink)| {
            ui.painter().layout(text.clone(), egui::TextStyle::Body.resolve(ui.style()), *ink, ui.available_width()).size().y + 2.0 * gap
        })
        .sum();
    let room = if says.is_empty() { 0.0 } else { (room + t.space_8 + gap).min(available * 0.5) };
    let mut events = RowEvents::default();
    let scroll = egui::ScrollArea::vertical()
        .id_salt("routing-machines")
        .min_scrolled_height(0.0)
        .max_height((available - room).max(1.0))
        .show(ui, |ui| rows(ui, d, &mut events, row_focus.as_deref()));
    if !says.is_empty() {
        ui.separator();
        egui::ScrollArea::vertical().id_salt("routing-machines-says").min_scrolled_height(0.0).show(ui, |ui| {
            for (text, ink) in says {
                ui.label(egui::RichText::new(text).color(ink));
            }
        });
    }

    if let Some(id) = events.keys(ui, d.picked.as_deref()) {
        d.picked = Some(id.clone());
        d.request_row_focus = Some(id);
    }
    if let Some(id) = events.click {
        d.picked = Some(id);
        d.note = None;
    }
    if let Some(id) = events.edit {
        edit(app, d, &id);
    }
    if let Some(id) = events.delete {
        delete_asked(app, d, &id);
    }
    // All the rows, not the room they have now: capped at that, the panel would never grow to show them.
    crate::panel_runtime::report_content_extent(ui, rows_top, scroll.content_size.y + gap + room, false);
    events.menu
}

/// What the panel says under its rows: the refusal or what Restore Starters did;
/// else the picked machine's notes.
fn strip(d: &MachinesPanel) -> Vec<(String, egui::Color32)> {
    let t = Tokens::get();
    let mut says = Vec::new();
    if let Some(e) = &d.error {
        says.push((e.clone(), t.error));
    }
    if let Some(note) = &d.note {
        says.push((note.clone(), t.form_ink));
    } else if let Some(m) = d.picked.as_deref().and_then(|id| d.find_id(id))
        && !m.notes.is_empty()
    {
        says.push((m.notes.clone(), t.form_dim));
    }
    says
}

/// The find box and the spindle/laser filter on one row; New Machine and Restore Starters on the
/// next.
fn toolbar(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut MachinesPanel) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            filter(ui, d);
            let (_, response) = ui_kit::text_field_reserving(ui, &mut d.find, tr!("routing_machines_panel.find"), 0.0);
            solidcraft_ui_registry::publish_target("routing-machines:find", response.rect);
            if response.changed() {
                d.find = d.find.chars().take(256).collect();
            }
        });
    });
    ui.horizontal(|ui| {
        let new = ui.push_id("new-machine", |ui| ui_kit::button(ui, tr!("cmd.routing.machine.add"), ui_kit::Button::Primary)).inner;
        solidcraft_ui_registry::publish_target("routing-machines:new", new.rect);
        crate::panel_runtime::register_content_focus(ui.ctx(), &new);
        if new.clicked() {
            d.held = crate::routing_material_pick::set_aside(app);
            d.libraries = tool_libraries(app);
            crate::dialogs_routing_machine::open(app, None, &d.libraries);
            d.form_open = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let restore = ui_kit::button(ui, tr!("routing_machines_panel.restore"), ui_kit::Button::Ghost);
            solidcraft_ui_registry::publish_target("routing-machines:restore", restore.rect);
            if restore.clicked()
                && let Some(reply) = run(app, d, "routing.machine.restore_starters", json!({}))
            {
                d.note = Some(restored(&reply));
            }
            let export = ui_kit::button(ui, tr!("routing_machines_panel.export"), ui_kit::Button::Ghost);
            solidcraft_ui_registry::publish_target("routing-machines:export", export.rect);
            if export.clicked() {
                pick_export(app, d);
            }
            let import = ui_kit::button(ui, tr!("routing_machines_panel.import"), ui_kit::Button::Ghost);
            solidcraft_ui_registry::publish_target("routing-machines:import", import.rect);
            if import.clicked() {
                pick_import(app, d);
            }
        });
    });
}

/// Pick a machines file and add or update its machines in the user's library (#95).
fn pick_import(app: &mut SolveApp, d: &MachinesPanel) {
    let document = d.document.clone();
    app.pick_file(tr!("cmd.routing.machine.import"), &["json"], move |app, path| {
        let Some(path) = path else { return };
        if app.session.document_id != document {
            return;
        }
        import(app, &path, &[]);
    });
}

/// Imports the machines file `path`, writing over the library's machines `replace` names; one it has
/// otherwise and that is not named stays, and is asked about.
pub(crate) fn import(app: &mut SolveApp, path: &str, replace: &[String]) {
    let mut asks = None;
    with_panel(app, |app, d| {
        if let Some(reply) = run(app, d, "routing.machine.import", json!({ "path": path, "replace": replace })) {
            d.note = Some(imported(&reply));
            asks = Some(reply).filter(|_| replace.is_empty());
        }
    });
    if let Some(reply) = asks {
        crate::routing_confirm::replace_machines(app, path, &reply);
    }
}

/// Pick where to write every machine, to move them to another computer (#95).
fn pick_export(app: &mut SolveApp, d: &MachinesPanel) {
    let document = d.document.clone();
    app.pick_save("machines.json", &["json"], move |app, path| {
        let Some(path) = path else { return };
        if app.session.document_id != document {
            return;
        }
        with_panel(app, |app, d| {
            if let Some(reply) = run(app, d, "routing.machine.export", json!({ "path": path })) {
                let count = reply["machines"].as_array().map_or(0, Vec::len);
                d.note = Some(tr!("routing_machines_panel.exported", count = &count.to_string()));
            }
        });
    });
}

/// What Import did: the machines added and updated, and the ones another machine's name kept out.
fn imported(reply: &Value) -> String {
    let names = |key: &str| -> Vec<&str> { reply[key].as_array().into_iter().flatten().filter_map(Value::as_str).collect() };
    let (added, updated) = (names("added"), names("updated"));
    let mut says: Vec<String> = Vec::new();
    if !added.is_empty() {
        says.push(tr!("routing_machines_panel.imported", names = &added.join(", ")));
    }
    if !updated.is_empty() {
        says.push(tr!("routing_machines_panel.import_updated", names = &updated.join(", ")));
    }
    let kept: Vec<&str> = reply["differ"].as_array().into_iter().flatten().filter_map(|m| m["held_name"].as_str()).collect();
    if !kept.is_empty() {
        says.push(tr!("routing_machines_panel.import_kept", names = &kept.join(", ")));
    }
    if says.is_empty() {
        says.push(tr!("routing_machines_panel.nothing_to_import").to_string());
    }
    says.extend(skipped_lines(reply));
    says.join("\n")
}

/// What Restore Starters did: the machines added, and the ones another machine's name kept out.
fn restored(reply: &Value) -> String {
    let added: Vec<&str> = reply["added"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut says = if added.is_empty() {
        tr!("routing_machines_panel.nothing_to_restore").to_string()
    } else {
        tr!("routing_machines_panel.restored", names = &added.join(", "))
    };
    for line in skipped_lines(reply) {
        says.push('\n');
        says.push_str(&line);
    }
    says
}

/// A line for each machine a reply says another one's name kept out, the first few when many.
fn skipped_lines(reply: &Value) -> Vec<String> {
    let skipped = reply["skipped"].as_array().map_or(&[][..], Vec::as_slice);
    let mut says: Vec<String> = skipped
        .iter()
        .take(NAMED_MACHINES)
        .map(|s| {
            let (name, held_by) = (s["name"].as_str().unwrap_or_default(), s["held_by"].as_str().unwrap_or_default());
            tr!("routing_machines_panel.restore_skipped", name = name, held_by = held_by)
        })
        .collect();
    if skipped.len() > NAMED_MACHINES {
        says.push(format!("… ({})", skipped.len()));
    }
    says
}

/// The spindle/laser filter beside the find box, with how many machines each holds under the find
/// box.
fn filter(ui: &mut egui::Ui, d: &mut MachinesPanel) {
    let label = match (d.spindle_only, d.laser_only) {
        (false, false) => tr!("routing_machines_panel.all_machines").to_string(),
        (true, false) => tr!("routing_machines_panel.with_spindle").to_string(),
        (false, true) => tr!("routing_machines_panel.with_laser").to_string(),
        (true, true) => tr!("routing_machines_panel.filtered").to_string(),
    };
    let response = ui_kit::button(ui, format!("{label} ▾"), ui_kit::Button::Ghost);
    solidcraft_ui_registry::publish_target("routing-machines:filter", response.rect);
    let popup =
        ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    popup.show(|ui| {
        ui.set_min_width(180.0);
        let all = ui_kit::text_button(ui, tr!("routing_machines_panel.all_machines"), true);
        solidcraft_ui_registry::publish_target("routing-machines:filter:all", all.rect);
        if all.clicked() {
            d.spindle_only = false;
            d.laser_only = false;
        }
        let counts = [
            ("spindle", tr!("routing_machines_panel.with_spindle"), d.filter_count(|m| m.spindle)),
            ("laser", tr!("routing_machines_panel.with_laser"), d.filter_count(|m| m.laser)),
        ];
        for (id, label, count) in counts {
            let mut on = if id == "spindle" { d.spindle_only } else { d.laser_only };
            let r = ui_kit::checkbox(ui, &format!("{label} ({count})"), &mut on);
            solidcraft_ui_registry::publish_target(&format!("routing-machines:filter:{id}"), r.rect);
            if r.changed() {
                if id == "spindle" {
                    d.spindle_only = on;
                } else {
                    d.laser_only = on;
                }
            }
        }
    });
}

impl MachinesPanel {
    /// How many machines have the filter's feature, under the find box.
    fn filter_count(&self, has: impl Fn(&MachineState) -> bool) -> usize {
        self.machines.iter().filter(|m| found(m, &self.find) && has(m)).count()
    }
}

/// Whether the machine's name holds the find box's text, in any case.
fn found(m: &MachineState, find: &str) -> bool {
    let find = find.trim().to_lowercase();
    find.is_empty() || m.name.to_lowercase().contains(&find)
}

/// The rows, by name: the machine's name over its spindle and laser, travel, top speed and
/// controller, with "this job" at the right when the job is cut on it.
fn rows(ui: &mut egui::Ui, d: &mut MachinesPanel, events: &mut RowEvents, row_focus: Option<&str>) {
    let shown = |m: &&MachineState| found(m, &d.find) && (!d.spindle_only || m.spindle) && (!d.laser_only || m.laser);
    let mut visible: Vec<&MachineState> = d.machines.iter().filter(shown).collect();
    if visible.is_empty() {
        // An unreadable library says so below: it isn't an empty one.
        if d.machines.is_empty() && d.error.is_none() {
            ui.label(tr!("routing_machines_panel.empty"));
        } else if !d.machines.is_empty() {
            ui.label(tr!("routing_machines_panel.no_matches"));
        }
        return;
    }
    visible.sort_by_key(|m| m.name.to_lowercase());
    for m in visible {
        let right: Vec<String> = d
            .design_machine
            .as_deref()
            .filter(|n| names_machine(n, m))
            .map(|_| tr!("routing_materials_panel.in_job").to_string())
            .into_iter()
            .collect();
        let second = second_line(m);
        let row = Row {
            id: &m.id,
            handle: format!("machine:{}", m.id),
            icon: "routing_machine_list",
            name: &m.name,
            right: &right,
            second: &second,
            has_data: true,
            picked: d.picked.as_deref() == Some(m.id.as_str()),
            take_focus: row_focus == Some(m.id.as_str()),
        };
        two_line_row(ui, &row, events);
    }
}

/// The row's second line: what the machine has, how far it travels, how fast its spindle turns
/// and which controller the G-code is written for.
fn second_line(m: &MachineState) -> String {
    let mut parts = Vec::new();
    match (m.spindle, m.laser) {
        (true, true) => parts.push(tr!("routing_machines_panel.router_and_laser").to_string()),
        (true, false) => parts.push(tr!("routing_machines_panel.router").to_string()),
        (false, true) => parts.push(tr!("routing_machines_panel.laser").to_string()),
        (false, false) => {}
    }
    if let Some(travel) = travel(m) {
        parts.push(travel);
    }
    if let Some(rpm) = m.max_rpm {
        parts.push(format!("{} rpm", crate::routing_shared::number(rpm, 0)));
    }
    parts.push(dialect_name(m.dialect).to_string());
    parts.join(" · ")
}

/// The machine's travel as `X × Y × Z mm`, an unknown axis a question mark; `None` when it is not
/// known at all.
fn travel(m: &MachineState) -> Option<String> {
    let axis = |v: Option<f64>| v.map_or_else(|| "?".to_string(), |x| crate::routing_shared::number(x, 1));
    match (m.travel_x, m.travel_y, m.travel_z) {
        (None, None, None) => None,
        _ => Some(format!("{} × {} × {} mm", axis(m.travel_x), axis(m.travel_y), axis(m.travel_z))),
    }
}

/// The controller's name, which no language translates (the Machine Setup form's own list).
fn dialect_name(dialect: RoutingDialect) -> &'static str {
    match dialect {
        RoutingDialect::Grbl => "GRBL",
        RoutingDialect::Mach => "Mach",
        RoutingDialect::Masso => "Masso",
        RoutingDialect::LinuxCnc => "LinuxCNC",
        RoutingDialect::Marlin => "Marlin",
    }
}

#[cfg(test)]
#[path = "routing_machines_panel_tests.rs"]
pub(crate) mod tests;
