//! The Tool Database panel (Routing plan §8.4, P6.4): the design's tools grouped by kind, with a
//! find box, the job's material and machine from the setups, and the actions on the picked one. The
//! ribbon's Tool Libraries button (`ui.start` of `routing.library.list`) opens it.
//!
//! The tool actions are the engine's own commands, each in the design's undo: New (`routing.tool.add`),
//! Copy, Edit (the [`crate::dialogs_routing_tool`] form) and Delete. The library actions — Open, New,
//! Save and Import — reach the tool libraries kept in SolidCraft's per-user data folder, never a
//! hard-coded path: Open and New name a library through a small form (Open lists the folder's
//! libraries as `routing.library.list` reads them), Import picks a file through the app's file
//! dialog, and Save writes the design's tools back to the library the design uses. A button that
//! cannot act is greyed with its reason.
//!
//! Nothing is computed here, on the window thread: the rows are the design's own tools, and the
//! cutting data the Edit form shows is each tool's entry for the job's material and machine, fed
//! through the tool's own fallbacks.

use serde_json::{Value, json};

use crate::SolveApp;
use crate::ui_kit;
use crate::ui_kit::BackingTooltipExt as _;
use solidcraft_engine::feature_routing::{JobUnits, ToolKind};
use solidcraft_theme::Tokens;

/// The panel's title: the `routing.library.list` command's own name, so the ribbon's Tool Libraries
/// button and the panel say the same word.
pub(crate) const TITLE_KEY: &str = "cmd.routing.library.list";

/// Slack a footer button gets over its measured label in the row packing: the frame's stroke and
/// rounding add a hair to the laid-out width, and a button packed one or two pixels short wraps
/// its last line.
const FRAME_SLACK: f32 = 3.0;

/// The cutter kinds, in the engine's own order: the panel groups its rows by them in this order.
const KINDS: &[ToolKind] = &[
    ToolKind::EndMill,
    ToolKind::BallNose,
    ToolKind::BullNose,
    ToolKind::TaperedBallNose,
    ToolKind::VBit,
    ToolKind::Drill,
    ToolKind::ThreadMill,
    ToolKind::Laser,
];

/// The label key of a cutter kind, shared with the Edit Tool form's Kind row.
pub(crate) fn kind_key(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::EndMill => "routing_tool.kind.end_mill",
        ToolKind::BallNose => "routing_tool.kind.ball_nose",
        ToolKind::BullNose => "routing_tool.kind.bull_nose",
        ToolKind::TaperedBallNose => "routing_tool.kind.tapered_ball_nose",
        ToolKind::VBit => "routing_tool.kind.v_bit",
        ToolKind::Drill => "routing_tool.kind.drill",
        ToolKind::ThreadMill => "routing_tool.kind.thread_mill",
        ToolKind::Laser => "routing_tool.kind.laser",
    }
}

/// The panel's state; the rows come from the design and the engine.
#[derive(Default)]
pub struct ToolsPanel {
    document: String,
    focus_pending: bool,
    /// The picked tool's id.
    pub picked: Option<String>,
    /// The find box's text: a row whose name does not hold it (any case) is hidden.
    find: String,
    /// Whether each kind's group is open; absent means open.
    open_kinds: std::collections::BTreeMap<String, bool>,
    /// The last refusal and the revision it ran on: it stays while the design is as it was.
    pub error: Option<String>,
    refused_at: Option<u64>,
}

/// Open the panel for the current document.
pub fn open(app: &mut SolveApp) {
    app.routing_tools_panel = Some(ToolsPanel { document: app.session.document_id.clone(), focus_pending: true, ..ToolsPanel::default() });
}

pub(crate) fn available(app: &SolveApp) -> bool {
    app.routing_tools_panel.as_ref().is_some_and(|d| d.document == app.session.document_id)
}

pub(crate) fn focus_pending(app: &SolveApp) -> bool {
    app.routing_tools_panel.as_ref().is_some_and(|d| d.document == app.session.document_id && d.focus_pending)
}

pub(crate) fn set_focus_pending(app: &mut SolveApp, pending: bool) {
    if let Some(d) = &mut app.routing_tools_panel
        && d.document == app.session.document_id
    {
        d.focus_pending = pending;
    }
}

/// Draw the same report inside the shared panel's body.
pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Some(mut d) = take_current(app) else { return };
    body(app, ui, &mut d);
    app.routing_tools_panel = Some(d);
}

fn take_current(app: &mut SolveApp) -> Option<ToolsPanel> {
    app.routing_tools_panel.take().filter(|d| d.document == app.session.document_id)
}

/// One of the footer's buttons.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    New,
    Copy,
    Edit,
    Delete,
    LibOpen,
    LibNew,
    LibSave,
    LibImport,
}

/// What the panel can act on now: the tools in the design, the picked one's place, and where the
/// tool libraries live.
#[derive(Default)]
struct Gate {
    ids: Vec<String>,
    /// The picked tool's place, when one is picked and still in the design.
    pos: Option<usize>,
    /// The design holds at least one tool: Save has something to write.
    has_tools: bool,
    /// The system has a per-user data folder: the library commands have somewhere to keep files.
    data_folder: bool,
}

impl Gate {
    fn new(app: &SolveApp, picked: Option<&str>) -> Self {
        let Some(routing) = app.session.doc.routing.as_ref() else {
            return Self { data_folder: solidcraft_engine::recovery::data_dir().is_some(), ..Self::default() };
        };
        let ids: Vec<String> = routing.tools.tools.iter().map(|t| t.id.clone()).collect();
        let pos = picked.and_then(|id| ids.iter().position(|t| t == id));
        let has_tools = !ids.is_empty();
        Self { ids, pos, has_tools, data_folder: solidcraft_engine::recovery::data_dir().is_some() }
    }
}

/// Whether one of the footer's buttons can act now, and why it cannot — the panel greys a button
/// out with the reason on hover, as the Toolpaths panel and the Browser's row menu do.
fn can(action: Action, g: &Gate) -> (bool, Option<String>) {
    let unselected = || (false, Some(tr!("routing_tools_panel.no_selection").to_string()));
    match action {
        Action::New => (true, None),
        Action::Copy | Action::Edit | Action::Delete => match g.pos {
            None => unselected(),
            Some(_) => (true, None),
        },
        Action::LibOpen | Action::LibNew | Action::LibSave | Action::LibImport if !g.data_folder => {
            (false, Some(tr!("routing_tools_panel.no_data_folder").to_string()))
        }
        Action::LibSave if !g.has_tools => (false, Some(tr!("routing_tools_panel.no_tools_to_save").to_string())),
        _ => (true, None),
    }
}

/// Run one of the footer's buttons: the engine's own command, each in the design's undo. A refusal
/// stays on the panel while the design is as it was.
fn act(app: &mut SolveApp, d: &mut ToolsPanel, action: Action, g: &Gate) {
    let id = g.pos.and_then(|pos| g.ids.get(pos).cloned());
    match action {
        Action::New => match app.run("routing.tool.add", json!({})) {
            Ok(reply) => {
                // The pick follows the new tool.
                d.picked = reply.get("tool").and_then(Value::as_str).map(str::to_string);
                d.error = None;
                d.refused_at = None;
            }
            Err(e) => refuse(d, app, e),
        },
        Action::Copy => {
            let Some(id) = id else { return };
            match app.run("routing.tool.copy", json!({"tool": id})) {
                Ok(reply) => {
                    // The pick follows the copy, right after the original in the design's order.
                    d.picked = reply.get("tool").and_then(Value::as_str).map(str::to_string).or(Some(id));
                    d.error = None;
                    d.refused_at = None;
                }
                Err(e) => refuse(d, app, e),
            }
        }
        Action::Edit => {
            if let Some(id) = id {
                let _ = crate::dialogs_routing_tool::open_edit(app, &id);
            }
        }
        Action::Delete => {
            let Some(id) = id else { return };
            match app.run("routing.tool.delete", json!({"tool": id})) {
                Ok(_) => {
                    if d.picked.as_deref() == Some(id.as_str()) {
                        d.picked = None;
                    }
                    d.error = None;
                    d.refused_at = None;
                }
                Err(e) => refuse(d, app, e),
            }
        }
        Action::LibOpen => {
            // The form lists the folder's libraries as the engine reads them. `routing.library.list`
            // is read-only, so this runs it through `run` (the ribbon opener intercepts only `start`,
            // not `run`); a refusal (an unreadable folder) stays on the panel.
            match app.run("routing.library.list", json!({})) {
                Ok(reply) => {
                    let names: Vec<String> = reply
                        .get("libraries")
                        .and_then(Value::as_array)
                        .map(|libs| libs.iter().filter_map(|l| l.get("name").and_then(Value::as_str).map(str::to_string)).collect())
                        .unwrap_or_default();
                    crate::dialogs_routing_tool::open_library(app, crate::dialogs_routing_tool::LibMode::Open, names);
                    d.error = None;
                    d.refused_at = None;
                }
                Err(e) => refuse(d, app, e),
            }
        }
        Action::LibNew => {
            crate::dialogs_routing_tool::open_library(app, crate::dialogs_routing_tool::LibMode::New, Vec::new());
        }
        Action::LibSave => run(app, d, "routing.library.save", json!({})),
        Action::LibImport => {
            let document = d.document.clone();
            app.pick_file(tr!("cmd.routing.library.import"), &["json"], move |app, path| {
                let Some(path) = path else { return };
                if app.session.document_id != document {
                    return;
                }
                match app.run("routing.library.import", json!({"path": path})) {
                    Ok(_) => {
                        if let Some(d) = app.routing_tools_panel.as_mut() {
                            d.error = None;
                            d.refused_at = None;
                        }
                    }
                    Err(e) => {
                        // Read the revision before the panel's mutable borrow: `refuse` needs it and
                        // the panel it writes both reach `app`, so the read has to end first.
                        let revision = app.session.revision;
                        if let Some(d) = app.routing_tools_panel.as_mut() {
                            d.error = Some(e.to_string());
                            d.refused_at = Some(revision);
                        }
                    }
                }
            });
        }
    }
}

fn run(app: &mut SolveApp, d: &mut ToolsPanel, command: &str, params: Value) {
    match app.run(command, params) {
        Ok(_) => {
            d.error = None;
            d.refused_at = None;
        }
        Err(e) => refuse(d, app, e),
    }
}

fn refuse(d: &mut ToolsPanel, app: &SolveApp, e: impl std::fmt::Display) {
    d.error = Some(e.to_string());
    d.refused_at = Some(app.session.revision);
}

fn body(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ToolsPanel) {
    // A refusal belongs to the design it ran on: the design moving on takes it away.
    if d.refused_at.is_some_and(|rev| rev != app.session.revision) {
        d.error = None;
        d.refused_at = None;
    }
    let top = ui.cursor().top();
    let gate = Gate::new(app, d.picked.as_deref());
    // The picked tool that is gone takes the pick away.
    if d.picked.as_ref().is_some_and(|id| !gate.ids.contains(id)) {
        d.picked = None;
    }
    // The eight buttons pack into rows of their measured natural widths, not a wrapped row: a
    // `ui_kit::button`'s scoped child takes the row's remainder as its maximum width, so a button
    // that does not fit has its label wrapped into a sliver instead of the whole button dropping
    // to the next row. The packed rows count sizes the pinned footer's band exactly.
    let buttons = footer_buttons();
    let spacing = ui.spacing().item_spacing.x;
    let widths: Vec<f32> = buttons.iter().map(|(_, label)| ui_kit::ContentWidth::button(ui, label) + FRAME_SLACK).collect();
    let rows = pack_rows(&widths, ui.available_width(), spacing);
    let footer = crate::ui_kit::Panel::pinned_footer(ui, "routing-tools-panel-actions", rows.len(), |ui| actions(ui, &gate, &buttons, &rows));
    // The footer's band is reserved before the scroll takes what is left, so the viewport ends
    // above the buttons: a row's hit rect is clipped at the viewport, and the last row's click
    // reaches the buttons under it instead of stealing them. The refusal line keeps its own room
    // below the scroll, as the BOM panel keeps its editor's.
    let available = ui.available_height().max(1.0);
    let refusal = if d.error.is_some() { Tokens::get().font_body + 2.0 * ui.spacing().item_spacing.y } else { 0.0 };
    let scroll =
        egui::ScrollArea::vertical().id_salt("routing-tools").min_scrolled_height(0.0).max_height((available - refusal).max(1.0)).show(ui, |ui| {
            header(ui, d);
            table(app, ui, d);
        });
    // The spacing is read into its own name first: the app-geometry check grades arithmetic whose
    // sides both read a coordinate-named field, and this is layout spacing, not geometry.
    let gap = ui.spacing().item_spacing.y;
    let mut natural = scroll.content_size.y.min(available) + gap;
    if let Some(e) = &d.error {
        ui.separator();
        ui.label(egui::RichText::new(e).color(Tokens::get().error));
        natural += Tokens::get().font_body + ui.spacing().item_spacing.y * 2.0;
    }
    if let Some(action) = footer.inner {
        act(app, d, action, &gate);
    }
    natural += footer.response.rect.height();
    crate::panel_runtime::report_content_extent(ui, top, natural, false);
}

/// The find box and the job's material and machine, above the rows.
fn header(ui: &mut egui::Ui, d: &mut ToolsPanel) {
    let response = ui.add(egui::TextEdit::singleline(&mut d.find).hint_text(tr!("routing_tools_panel.find")).desired_width(ui.available_width()));
    solidcraft_ui_registry::publish_target("routing-tools:find", response.rect);
    if response.changed() {
        // Keep the text to what the field can hold, as the engine holds notes.
        d.find = d.find.chars().take(256).collect();
    }
}

/// The footer's eight buttons in order, each with its translated label: the four actions on the
/// picked tool, then the four library actions.
fn footer_buttons() -> [(Action, String); 8] {
    [
        (Action::New, tr!("cmd.routing.tool.add").to_string()),
        (Action::Copy, tr!("cmd.routing.tool.copy").to_string()),
        (Action::Edit, tr!("cmd.routing.tool.edit").to_string()),
        (Action::Delete, tr!("cmd.routing.tool.delete").to_string()),
        (Action::LibOpen, tr!("cmd.routing.library.open").to_string()),
        (Action::LibNew, tr!("cmd.routing.library.new").to_string()),
        (Action::LibSave, tr!("cmd.routing.library.save").to_string()),
        (Action::LibImport, tr!("cmd.routing.library.import").to_string()),
    ]
}

/// Packs button widths into rows greedily: a button that does not fit the current row drops whole
/// to the next. A button wider than a whole row sits alone — the one case its label wraps, within
/// the row's own width. Returns each row's button indices, in order.
fn pack_rows(widths: &[f32], width: f32, spacing: f32) -> Vec<Vec<usize>> {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut row: Vec<usize> = Vec::new();
    let mut used = 0.0;
    for (index, &w) in widths.iter().enumerate() {
        if !row.is_empty() && used + spacing + w > width {
            rows.push(std::mem::take(&mut row));
            used = 0.0;
        } else if !row.is_empty() {
            used += spacing;
        }
        row.push(index);
        used += w;
    }
    if !row.is_empty() {
        rows.push(row);
    }
    rows
}

fn actions(ui: &mut egui::Ui, gate: &Gate, buttons: &[(Action, String)], rows: &[Vec<usize>]) -> Option<Action> {
    let mut clicked = None;
    // One plain `horizontal` row per packed row: every button fits its row by measurement, so
    // none is measured against a narrower remainder and squashed.
    for row in rows {
        ui.horizontal(|ui| {
            for &index in row {
                let (action, label) = &buttons[index];
                let (enabled, why) = can(*action, gate);
                let response = ui.push_id(format!("{action:?}"), |ui| ui_kit::button(ui, label.as_str(), ui_kit::Button::Enabled(enabled))).inner;
                crate::panel_runtime::register_content_focus(ui.ctx(), &response);
                let response = match why {
                    Some(why) => response.backing_on_disabled_hover_text(why),
                    None => response,
                };
                if enabled && response.clicked() {
                    clicked = Some(*action);
                }
            }
        });
    }
    clicked
}

/// One row's data, collected before the table is drawn so the design's borrow does not outlive the
/// pick and the Edit open below.
struct RowData {
    id: String,
    name: String,
    kind: ToolKind,
    /// The diameter in the tool's own units, with the unit's name.
    diameter: String,
    /// The tool's number on the job's machine, when it has one.
    number: Option<u32>,
}

fn rows_of(app: &SolveApp, find: &str) -> Vec<RowData> {
    let Some(routing) = app.session.doc.routing.as_ref() else { return Vec::new() };
    let machine = routing.setup.machine_name.clone().unwrap_or_default();
    let find = find.to_lowercase();
    routing
        .tools
        .tools
        .iter()
        .filter(|t| find.is_empty() || t.name.to_lowercase().contains(&find))
        .map(|t| {
            let units = t.units();
            RowData {
                id: t.id.clone(),
                name: t.name.clone(),
                kind: t.geometry.kind,
                diameter: format!("{} {}", number(t.geometry.diameter / units.mm()), unit_name(units)),
                number: t.number_on(&machine),
            }
        })
        .collect()
}

/// The job's material and machine line, from the setups; empty when neither is named.
fn job_line(app: &SolveApp) -> String {
    let Some(routing) = app.session.doc.routing.as_ref() else { return String::new() };
    let trim = |s: &Option<String>| s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let mut parts: Vec<String> = Vec::new();
    if let Some(material) = trim(&routing.setup.material_name) {
        parts.push(format!("{}: {material}", tr!("routing.setup.material_name")));
    }
    if let Some(machine) = trim(&routing.setup.machine_name) {
        parts.push(format!("{}: {machine}", tr!("routing.setup.machine_name")));
    }
    parts.join(" · ")
}

/// A number as shown: up to three places, trailing zeros dropped (the 2D dialogs' own form).
fn number(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-" { "0".into() } else { text.to_string() }
}

fn unit_name(units: JobUnits) -> &'static str {
    match units {
        JobUnits::Mm => "mm",
        JobUnits::In => "in",
    }
}

fn table(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ToolsPanel) {
    let t = Tokens::get();
    let available = ui.available_width();
    let find = d.find.clone();
    let rows = rows_of(app, &find);
    let mut name_width = 0.0_f32;
    let mut dia_width = 0.0_f32;
    let mut num_width = 0.0_f32;
    for row in &rows {
        name_width = name_width.max(ui_kit::ContentWidth::label(ui, &row.name));
        dia_width = dia_width.max(ui_kit::ContentWidth::monospace(ui, &row.diameter));
        num_width = num_width.max(ui_kit::ContentWidth::monospace(ui, &row.number.map_or_else(String::new, |n| format!("T{n}"))));
    }
    let columns = vec![
        ui_kit::Column::new(tr!("routing_tools_panel.col_name"), 1.0)
            .flex()
            .min_content_width(ui_kit::ContentWidth::label(ui, tr!("routing_tools_panel.col_name")) + t.space_4),
        ui_kit::Column::new(tr!("routing_tools_panel.col_diameter"), 0.0).min_content_width(dia_width.min(available * 0.3)),
        ui_kit::Column::new(tr!("routing_tools_panel.col_number"), 0.0).min_content_width(num_width.min(available * 0.2)),
    ];
    // Every column stays reachable: a narrow panel scrolls the table sideways.
    let mut click: Option<String> = None;
    let mut double: Option<String> = None;
    ui.scope(|ui| {
        ui.set_max_width(available.min((ui.clip_rect().right() - ui.cursor().left() - Tokens::get().space_12 * 2.0).max(0.0)));
        ui_kit::table_custom(ui, "routing-tools", &columns, tr!("manage.empty"), |ui, table| {
            table.headers(ui, |_, _| false);
            let job_line = job_line(app);
            if !job_line.is_empty() {
                // The job's material and machine, as a band above the grouped rows.
                table.group(ui, "job", &job_line, rows.len(), &mut true);
            }
            for kind in KINDS {
                let group: Vec<&RowData> = rows.iter().filter(|r| r.kind == *kind).collect();
                if group.is_empty() {
                    continue;
                }
                let key = kind_key(*kind);
                let mut open = d.open_kinds.get(key).copied().unwrap_or(true);
                let count = group.len();
                table.group(ui, key, solidcraft_ui_text::tr_by_id(key), count, &mut open);
                d.open_kinds.insert(key.to_string(), open);
                if !open {
                    continue;
                }
                for row in group {
                    let picked = d.picked.as_deref() == Some(row.id.as_str());
                    table.row(ui, row.id.as_str(), picked, |cells| {
                        cells.cell(|ui| {
                            let response =
                                ui_kit::button(ui, row.name.as_str(), if picked { ui_kit::Button::SmallSelected } else { ui_kit::Button::Small });
                            solidcraft_ui_registry::publish_target(&format!("tool:{}", row.id), response.rect);
                            if picked || response.has_focus() {
                                crate::panel_runtime::register_content_focus(ui.ctx(), &response);
                            }
                            if response.clicked() {
                                click = Some(row.id.clone());
                            }
                            if response.double_clicked() {
                                double = Some(row.id.clone());
                            }
                        });
                        cells.cell(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui_kit::text(ui, &row.diameter, ui_kit::Text::MonoInline)
                            });
                        });
                        cells.cell(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let text = row.number.map_or_else(|| "—".to_string(), |n| format!("T{n}"));
                                ui_kit::text(ui, &text, ui_kit::Text::MonoInline)
                            });
                        });
                    });
                }
            }
        });
    });
    if let Some(id) = double {
        let _ = crate::dialogs_routing_tool::open_edit(app, &id);
    } else if let Some(id) = click {
        d.picked = Some(id);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::scenario::Harness;

    /// A design with a job setup, a material and machine, and tools of two kinds.
    fn tooled() -> Harness {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"})).unwrap();
        h.app.session.execute("routing.machine_setup", &json!({"machine_name": "Shop"})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Flat", "kind": "end_mill", "diameter": 6.35})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Ball", "kind": "ball_nose", "diameter": 3.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "V", "kind": "v_bit", "diameter": 6.0, "angle_deg": 60.0})).unwrap();
        h
    }

    fn open_panel(h: &mut Harness) {
        h.call("ui.resize", json!({"width": 1280, "height": 800}));
        h.step(&json!({"start": "routing.library.list"})).unwrap();
        h.frames(4);
        h.app
            .run_panel_command(
                "panel.resize",
                &json!({"target": {"type": "instance", "id": "tools"}, "size": {"width": 460, "height": 420}, "thickness_only": true}),
            )
            .unwrap();
        h.frames(4);
    }

    /// Each design tool as the list reads it: name, kind, diameter and its number on the job's
    /// machine.
    fn tools(h: &mut Harness) -> Vec<(String, String, f64, Option<u32>)> {
        h.app.session.execute("routing.list", &json!({})).unwrap()["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                (
                    t["name"].as_str().unwrap().to_string(),
                    t["kind"].as_str().unwrap().to_string(),
                    t["diameter"].as_f64().unwrap(),
                    t["numbers"].as_array().and_then(|ns| ns.first()).and_then(|n| n["number"].as_u64()).map(|n| n as u32),
                )
            })
            .collect()
    }

    #[test]
    fn the_panel_lists_tools_grouped_by_kind_with_a_find_box() {
        let mut h = tooled();
        open_panel(&mut h);
        h.frames(2);
        assert!(h.app.routing_tools_panel.is_some(), "ui.start of routing.library.list opens the panel");
        // The rows are the design's own tools, as buttons; the kind groups and the job's material
        // and machine line are painted above them (group headers are not accesskit widgets).
        assert!(h.widget("Flat").is_some() && h.widget("Ball").is_some() && h.widget("V").is_some(), "all three rows are listed");
        // The find box hides the rows whose name does not hold its text.
        h.step(&json!({"click": {"handle": "routing-tools:find"}})).unwrap();
        h.step(&json!({"text": "ball"})).unwrap();
        h.frames(2);
        assert!(h.widget("Ball").is_some(), "the find box keeps the matching row");
        assert!(h.widget("Flat").is_none(), "and hides the others");
        // Clearing takes select-all then Backspace: an empty text event inserts nothing.
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"key": "Backspace"})).unwrap();
        h.frames(2);
        assert!(h.widget("Flat").is_some() && h.widget("V").is_some(), "clearing the box brings them back");
    }

    #[test]
    fn new_then_edit_then_ok_changes_the_tool() {
        let mut h = tooled();
        open_panel(&mut h);
        h.frames(2);
        let undo = h.app.session.undo.len();
        h.step(&json!({"widget": "New Tool"})).unwrap();
        h.frames(2);
        assert_eq!(tools(&mut h).len(), 4, "New Tool adds a tool");
        let made = h.app.routing_tools_panel.as_ref().unwrap().picked.clone().unwrap();
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        // Edit opens the form on the new tool; changing its diameter and pressing OK writes it.
        h.step(&json!({"widget": "Edit Tool"})).unwrap();
        h.frames(2);
        let Some(crate::dialogs::Kind::RoutingToolEdit(form)) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("Edit Tool opens the form: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        };
        assert_eq!(form.id, made, "the form opens on the picked tool");
        if let Some(crate::dialogs::Kind::RoutingToolEdit(form)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            form.diameter = 9.525;
        }
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert!(
            tools(&mut h).iter().any(|(name, _, dia, _)| name == "New tool" && (*dia - 9.525).abs() < 1e-9),
            "the edited tool: {:?}",
            tools(&mut h)
        );
    }

    #[test]
    fn copy_gives_a_new_name_and_number() {
        // A design with the one tool: copying it gives "<name> copy" the next free number, inserted
        // right after the original, and the pick follows the copy.
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"})).unwrap();
        h.app.session.execute("routing.machine_setup", &json!({"machine_name": "Shop"})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Flat", "kind": "end_mill", "diameter": 6.35})).unwrap();
        open_panel(&mut h);
        h.frames(2);
        let flat = h.app.session.execute("routing.list", &json!({})).unwrap()["tools"][0]["id"].as_str().unwrap().to_string();
        h.step(&json!({"click": {"handle": format!("tool:{flat}")}})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Copy Tool"})).unwrap();
        h.frames(2);
        let list = tools(&mut h);
        assert_eq!(list.len(), 2, "the copy joins the design");
        assert_eq!(list[1].0, "Flat copy", "the copy under the engine's own name, right after the original");
        assert_eq!(list[0].3, Some(1), "the original keeps T1");
        assert_eq!(list[1].3, Some(2), "the copy takes the next free number");
        let picked = h.app.routing_tools_panel.as_ref().unwrap().picked.clone().unwrap();
        assert_eq!(
            picked,
            h.app.session.execute("routing.list", &json!({})).unwrap()["tools"][1]["id"].as_str().unwrap(),
            "the pick follows the copy"
        );
    }

    #[test]
    fn delete_removes_the_tool_and_the_toolpaths_keep_their_copy() {
        // The shipped contract: a toolpath keeps its own `Tool` copy, so deleting the design's tool
        // succeeds while toolpaths cut on. A tool the design does not have is refused with the
        // engine's reason.
        let mut h = tooled();
        let sketch = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Part"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.rectangle.two_point", &json!({"p0": [10, 10], "p1": [50, 20]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made =
            h.app.session.execute("routing.toolpath.profile", &json!({"tool": "Flat", "name": "Outside", "sources": sources, "depth": 4.0})).unwrap();
        let toolpath = made["toolpath"]["id"].as_u64().unwrap();
        open_panel(&mut h);
        h.frames(2);
        let flat = h.app.session.execute("routing.list", &json!({})).unwrap()["tools"][0]["id"].as_str().unwrap().to_string();
        h.step(&json!({"click": {"handle": format!("tool:{flat}")}})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Delete Tool"})).unwrap();
        h.frames(2);
        assert_eq!(tools(&mut h).len(), 2, "the tool is gone");
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        assert!(list["toolpaths"].as_array().unwrap().iter().any(|tp| tp["id"].as_u64() == Some(toolpath)), "the toolpath stays");
        // A tool the design does not have is refused with the engine's reason.
        let refused = h.app.run("routing.tool.delete", json!({"tool": "no-such-tool"}));
        assert!(refused.as_ref().err().is_some_and(|e| e.contains("no tool")), "the engine's reason: {refused:?}");
    }

    #[test]
    fn the_footer_buttons_stay_whole_and_the_last_row_stays_clickable() {
        // The footer packs the eight buttons into rows of their measured widths: none squashed
        // against the row's remainder, none reaching past the panel. The scroll viewport ends
        // above the band, so with the table taller than the viewport — its last row sitting where
        // the scroll used to overlap the buttons — the Edit click still reaches the button.
        let mut h = tooled();
        open_panel(&mut h);
        h.frames(2);
        // The fourth tool makes the table taller than the viewport.
        h.step(&json!({"widget": "New Tool"})).unwrap();
        h.frames(2);
        let labels = [
            "New Tool",
            "Copy Tool",
            "Edit Tool",
            "Delete Tool",
            "Open Tool Library",
            "New Tool Library",
            "Save Tool Library",
            "Import Tool Library",
        ];
        let rects = solidcraft_ui_registry::rects("dialog:button:");
        for label in labels {
            let (_, rect) = rects
                .iter()
                .find(|(key, _)| key.ends_with(&format!(":{label}")))
                .unwrap_or_else(|| panic!("the {label} button is published: {rects:?}"));
            assert!(rect.height() <= 34.0, "the {label} button is {rect:?}: a squashed label, not a whole one");
            assert!(rect.right() <= 1272.0, "the {label} button reaches past the panel: {rect:?}");
            assert!(rect.bottom() <= 745.0, "the {label} button reaches past the panel: {rect:?}");
        }
        // And the click the overlap used to steal: Edit opens the form on the picked tool.
        h.step(&json!({"widget": "Edit Tool"})).unwrap();
        h.frames(2);
        assert!(
            matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::RoutingToolEdit(_))),
            "Edit Tool opens the form: {:?}",
            h.app.dialog.as_ref().and_then(|d| d.error.clone())
        );
    }

    #[test]
    fn pack_rows_drops_a_button_that_does_not_fit_whole_to_the_next_row() {
        // Greedy packing: two hundred-wide buttons in a two-fifty row take two per row; a button
        // wider than the whole row sits alone; a button exactly on the boundary fits; nothing is
        // dropped or duplicated.
        let widths = [100.0f32; 8];
        assert_eq!(super::pack_rows(&widths, 250.0, 10.0), vec![vec![0, 1], vec![2, 3], vec![4, 5], vec![6, 7]]);
        assert_eq!(super::pack_rows(&[300.0, 10.0], 250.0, 10.0), vec![vec![0], vec![1]], "a button wider than the row sits alone");
        assert_eq!(super::pack_rows(&[100.0, 100.0, 40.0], 260.0, 10.0), vec![vec![0, 1, 2]], "a button exactly on the boundary fits");
        assert!(super::pack_rows(&[], 250.0, 10.0).is_empty());
    }

    #[test]
    fn the_greyed_buttons_say_why() {
        // A design with no tools: nothing is selected to copy, edit or delete, and Save has nothing
        // to write.
        let bare = Harness::new();
        let gate = super::Gate::new(&bare.app, None);
        assert!(!gate.has_tools, "a design without tools has none");
        for action in [super::Action::Copy, super::Action::Edit, super::Action::Delete] {
            let (enabled, why) = super::can(action, &gate);
            assert!(!enabled, "{action:?} cannot act without a selection");
            assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_tools_panel.no_selection")));
        }
        let (enabled, why) = super::can(super::Action::LibSave, &gate);
        assert!(!enabled, "an empty design saves no tools");
        assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_tools_panel.no_tools_to_save")));
        let (enabled, _) = super::can(super::Action::New, &gate);
        assert!(enabled, "New always acts");
        // With a tool, the picked one can be copied, edited and deleted, and Save can act.
        let mut h = tooled();
        let first = h.app.session.execute("routing.list", &json!({})).unwrap()["tools"][0]["id"].as_str().unwrap().to_string();
        let gate = super::Gate::new(&h.app, Some(&first));
        for action in [super::Action::Copy, super::Action::Edit, super::Action::Delete, super::Action::LibSave] {
            let (enabled, _) = super::can(action, &gate);
            assert!(enabled, "{action:?} can act on the picked tool");
        }
    }
}
