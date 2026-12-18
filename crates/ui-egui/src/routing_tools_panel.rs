//! The Tool Database panel (Routing plan §8.4, P6.4, redesigned): the design's tools grouped by
//! kind, with a toolbar on top — the find box and the kind filter, the one primary action (New
//! Tool, which opens the Edit form in create mode), the job's material and machine as chips, and
//! the Library menu — and real two-line rows: the cutter's silhouette, its name, its number on the
//! job's machine and its diameter, over its cutting data for the job's material (or the hint that
//! it has none). The ribbon's Tool Libraries button (`ui.start` of `routing.library.list`) opens
//! it.
//!
//! The tool actions are the engine's own commands, each in the design's undo: New (the create form,
//! which sends `routing.tool.add`), Copy, Edit (the [`crate::dialogs_routing_tool`] form) and
//! Delete (asked twice: the first press arms the row, the second removes it). They live on the row
//! menu (Edit / Copy / Delete, on right-click or the row's dots) and on the keyboard (arrows walk
//! the rows, Enter edits, Delete asks). The library actions — Open, New, Save and Import — reach
//! the tool libraries kept in SolidCraft's per-user data folder, never a hard-coded path, gathered
//! under the Library menu, which names the library Save will write to and prints the reason an
//! item is off beside it, in the menu. Open is a file picker that starts in that folder (a library
//! picked anywhere else is imported into it), and Import one that starts where the last file was
//! picked.
//!
//! Nothing is computed here, on the window thread: the rows are the design's own tools, and the
//! cutting data the Edit form shows is each tool's entry for the job's material and machine, fed
//! through the tool's own fallbacks.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::SolveApp;
use crate::routing_shared::{chip, fit};
use crate::ui_kit;
use solidcraft_engine::feature_routing::{CutMaterial, CuttingFit, JobUnits, LibTool, ToolKind};
use solidcraft_theme::Tokens;

/// The panel's title: the `routing.library.list` command's own name, so the ribbon's Tool Libraries
/// button and the panel say the same word.
pub(crate) const TITLE_KEY: &str = "cmd.routing.library.list";

/// The cutter kinds, in the engine's own order: the panel groups its rows by them in this order.
/// The eight cutter kinds, in the order the panel groups them and the Edit Tool form's create
/// mode offers them.
pub(crate) const KINDS: &[ToolKind] = &[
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

/// The kind's own id — its serde name — for the filter's handles and the group state's keys.
pub(crate) fn kind_id(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::EndMill => "end_mill",
        ToolKind::BallNose => "ball_nose",
        ToolKind::BullNose => "bull_nose",
        ToolKind::TaperedBallNose => "tapered_ball_nose",
        ToolKind::VBit => "v_bit",
        ToolKind::Drill => "drill",
        ToolKind::ThreadMill => "thread_mill",
        ToolKind::Laser => "laser",
    }
}

/// The kind's silhouette, from the icon catalog's model family: rows and group headers carry it,
/// because a ball nose and an end mill differ by a fraction of a mm in the name.
pub(crate) fn kind_icon(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::EndMill => "tool_end_mill",
        ToolKind::BallNose => "tool_ball_nose",
        ToolKind::BullNose => "tool_bull_nose",
        ToolKind::TaperedBallNose => "tool_tapered_ball_nose",
        ToolKind::VBit => "tool_v_bit",
        ToolKind::Drill => "tool_drill",
        ToolKind::ThreadMill => "tool_thread_mill",
        ToolKind::Laser => "tool_laser",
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
    /// The kinds the filter ticks; empty shows every kind.
    kinds: Vec<ToolKind>,
    /// Whether each kind's group is open; absent means open.
    open_kinds: BTreeMap<String, bool>,
    /// The last refusal and the revision it ran on: it stays while the design is as it was.
    pub error: Option<String>,
    refused_at: Option<u64>,
    /// The tool a first Delete asked about: a second Delete removes it.
    pending_delete: Option<String>,
    /// Create mode's watch: the tool count before the form opened, so the pick can follow the tool
    /// OK creates.
    create_watch: Option<usize>,
    /// The row the arrows just moved to: it takes the keyboard focus next frame.
    request_row_focus: Option<String>,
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

/// One of the toolbar's or Library menu's actions.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    New,
    LibOpen,
    LibNew,
    LibSave,
    LibImport,
}

/// What the panel can act on now: the tools in the design, the job's material and machine, and
/// where the tool libraries live.
#[derive(Default)]
struct Gate {
    ids: Vec<String>,
    /// The design holds at least one tool: Save has something to write.
    has_tools: bool,
    /// The system has a per-user data folder: the library commands have somewhere to keep files.
    data_folder: bool,
    /// The job's material and machine, trimmed; the chips show them.
    material: Option<String>,
    machine: Option<String>,
    /// The tool library the design's tools came from: the Save item names it.
    library: Option<String>,
}

impl Gate {
    fn new(app: &SolveApp) -> Self {
        let Some(routing) = app.session.doc.routing.as_ref() else {
            return Self { data_folder: solidcraft_engine::recovery::data_dir().is_some(), ..Self::default() };
        };
        let ids: Vec<String> = routing.tools.tools.iter().map(|t| t.id.clone()).collect();
        let has_tools = !ids.is_empty();
        let trim = |s: &Option<String>| s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        Self {
            ids,
            has_tools,
            data_folder: solidcraft_engine::recovery::data_dir().is_some(),
            material: trim(&routing.setup.material_name),
            machine: trim(&routing.setup.machine_name),
            library: routing.setup.library.clone(),
        }
    }
}

/// Whether one of the Library menu's items can act now, and why it cannot — the menu prints the
/// reason beside the item, in the menu, as the panel's greyed buttons did on hover.
fn can(action: Action, g: &Gate) -> (bool, Option<String>) {
    match action {
        Action::New => (true, None),
        Action::LibOpen | Action::LibNew | Action::LibSave | Action::LibImport if !g.data_folder => {
            (false, Some(tr!("routing_tools_panel.no_data_folder").to_string()))
        }
        Action::LibSave if !g.has_tools => (false, Some(tr!("routing_tools_panel.no_tools_to_save").to_string())),
        Action::LibSave if g.library.is_none() => (false, Some(tr!("routing_tools_panel.no_library").to_string())),
        _ => (true, None),
    }
}

/// Run one of the toolbar's or menu's actions: the engine's own command, in the design's undo, or
/// the form it opens. A refusal stays on the panel while the design is as it was.
fn act(app: &mut SolveApp, d: &mut ToolsPanel, action: Action) {
    match action {
        Action::New => {
            // The create form: OK runs `routing.tool.add`, and the pick follows the tool (the watch
            // below resolves it when the form closes).
            let count = app.session.doc.routing.as_ref().map_or(0, |r| r.tools.tools.len());
            d.create_watch = Some(count);
            crate::dialogs_routing_tool::open_create(app);
        }
        Action::LibOpen => {
            // A file picker, starting in the tool library folder. `routing.library.list` names the
            // folder, and makes it with the starter library the first time; it is read-only, so
            // this runs it through `run` (the ribbon opener intercepts only `start`, not `run`). A
            // refusal (an unreadable folder) stays on the panel and no picker opens; a starter
            // library that could not be written is said there too, and the picker still opens.
            let folder = match app.run("routing.library.list", json!({})) {
                Ok(reply) => {
                    match reply.get("starter_error").and_then(Value::as_str) {
                        Some(why) => refuse(d, app, why),
                        None => {
                            d.error = None;
                            d.refused_at = None;
                        }
                    }
                    reply.get("folder").and_then(Value::as_str).unwrap_or_default().to_string()
                }
                Err(e) => return refuse(d, app, e),
            };
            let document = d.document.clone();
            let start = folder.clone();
            app.pick_file_in(tr!("cmd.routing.library.open"), &["json"], &start, move |app, path| {
                let Some(path) = path else { return };
                if app.session.document_id != document {
                    return;
                }
                let (command, params) = open_call(&path, &folder);
                match app.run(command, params) {
                    Ok(_) => {
                        if let Some(d) = app.routing_tools_panel.as_mut() {
                            d.error = None;
                            d.refused_at = None;
                        }
                    }
                    Err(e) => note_refusal(app, e),
                }
            });
        }
        Action::LibNew => crate::dialogs_routing_tool::open_new_library(app),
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
                    Err(e) => note_refusal(app, e),
                }
            });
        }
    }
}

/// The command that opens the library file `path` Open's picker chose: one in the tool library
/// `folder` opens by its name, so the design names that library; one anywhere else is imported,
/// copied into the folder first, as Import does (never over a different library of its name).
fn open_call(path: &str, folder: &str) -> (&'static str, Value) {
    let real = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let file = std::path::Path::new(path);
    let in_folder = !folder.is_empty() && file.parent().is_some_and(|parent| real(parent) == real(std::path::Path::new(folder)));
    let is_json = file.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"));
    match file.file_stem().and_then(|n| n.to_str()) {
        Some(name) if in_folder && is_json => ("routing.library.open", json!({"name": name})),
        _ => ("routing.library.import", json!({"path": path})),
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

/// Record a refusal on the open panel, wherever it came from: the row menu's Copy runs here.
pub(crate) fn note_refusal(app: &mut SolveApp, error: String) {
    if let Some(d) = app.routing_tools_panel.as_mut().filter(|d| d.document == app.session.document_id) {
        d.error = Some(error);
        d.refused_at = Some(app.session.revision);
    }
}

/// Record the copy the row menu made: the pick follows it. A stale refusal, if any, takes itself
/// away when the design's revision moves on.
pub(crate) fn note_copied(app: &mut SolveApp, copy_id: &str) {
    if let Some(d) = app.routing_tools_panel.as_mut().filter(|d| d.document == app.session.document_id) {
        d.picked = Some(copy_id.to_string());
    }
}

/// The row menu's Delete, from the Browser-style menu handler: asked twice — the first press arms
/// the row, the second removes it, as the panel's own keyboard Delete does.
pub(crate) fn delete_asked(app: &mut SolveApp, id: &str) {
    let Some(mut d) = take_current(app) else {
        return;
    };
    apply_delete(&mut d, app, id);
    app.routing_tools_panel = Some(d);
}

/// One Delete on `id`: the first press arms the row (and picks it, so the strip below names what
/// the second will remove), the second runs the engine's command.
fn apply_delete(d: &mut ToolsPanel, app: &mut SolveApp, id: &str) {
    let armed = d.pending_delete.as_deref() == Some(id);
    if !armed {
        d.picked = Some(id.to_string());
        d.pending_delete = Some(id.to_string());
        return;
    }
    match app.run("routing.tool.delete", json!({"tool": id})) {
        Ok(_) => {
            if d.picked.as_deref() == Some(id) {
                d.picked = None;
            }
            d.pending_delete = None;
            d.error = None;
            d.refused_at = None;
        }
        Err(e) => {
            d.pending_delete = None;
            refuse(d, app, e);
        }
    }
}

/// What the rows and the keyboard produced this frame.
#[derive(Default)]
struct RowEvents {
    /// The row clicked (the pick follows it).
    click: Option<String>,
    /// The row double-clicked, or the row Enter committed on: the Edit form opens on it.
    edit: Option<String>,
    /// A right-click, or the row's dots: the row menu opens there.
    menu: Option<(egui::Pos2, String)>,
    /// Delete pressed on the picked row: the first press arms it, the second removes it.
    delete: Option<String>,
    /// Escape while a row holds the keyboard: the armed delete stands down.
    stand_down: bool,
    /// The visible rows in order, for the arrows to walk.
    visible: Vec<String>,
    /// A row holds the keyboard.
    row_focused: bool,
}

fn body(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ToolsPanel) {
    // A refusal belongs to the design it ran on: the design moving on takes it away.
    if d.refused_at.is_some_and(|rev| rev != app.session.revision) {
        d.error = None;
        d.refused_at = None;
    }
    // Create mode's watch: when the form closed and the design grew a tool, the pick follows it —
    // the engine appends, so the new tool is the last in the design's order.
    if let Some(count_before) = d.create_watch
        && app.dialog.is_none()
    {
        let routing = app.session.doc.routing.as_ref();
        let count = routing.map_or(0, |r| r.tools.tools.len());
        if count > count_before {
            d.picked = routing.and_then(|r| r.tools.tools.last()).map(|t| t.id.clone());
        }
        d.create_watch = None;
    }
    let top = ui.cursor().top();
    let gate = Gate::new(app);
    // The picked tool that is gone takes the pick away, and the delete it was waiting on with it.
    if d.picked.as_ref().is_some_and(|id| !gate.ids.contains(id)) {
        d.picked = None;
    }
    if d.pending_delete.as_ref().is_some_and(|id| !gate.ids.contains(id) || d.picked.as_deref() != Some(id.as_str())) {
        d.pending_delete = None;
    }
    // The row the arrows moved to last frame takes the keyboard this frame.
    let row_focus = d.request_row_focus.take();

    // The toolbar, pinned above the rows: the find box and the kind filter, then the one primary
    // action, the job's chips and the Library menu.
    let mut action = None;
    toolbar(app, ui, d, &gate, &mut action);

    // The rows scroll; the refusal and the delete ask keep their own room below, as the BOM panel
    // keeps its editor's.
    let available = ui.available_height().max(1.0);
    let gap = ui.spacing().item_spacing.y;
    let strip = if d.error.is_some() || d.pending_delete.is_some() { Tokens::get().font_body + 2.0 * gap } else { 0.0 };
    let mut events = RowEvents::default();
    let scroll =
        egui::ScrollArea::vertical().id_salt("routing-tools").min_scrolled_height(0.0).max_height((available - strip).max(1.0)).show(ui, |ui| {
            rows(app, ui, d, &mut events, row_focus.as_deref());
        });
    let mut natural = scroll.content_size.y.min(available) + gap;
    if let Some(e) = &d.error {
        ui.separator();
        ui.label(egui::RichText::new(e).color(Tokens::get().error));
        natural += Tokens::get().font_body + gap * 2.0;
    }
    if let Some(id) = &d.pending_delete {
        let name = tool_name(app, id);
        ui.separator();
        ui.label(tr!("routing_tools_panel.press_again", name = &name));
        natural += Tokens::get().font_body + gap * 2.0;
    }

    // The keyboard on the rows: the arrows walk the pick, Enter edits it, Delete asks, Escape
    // stands the ask down.
    if events.row_focused {
        let (down, up, enter, del, escape) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if enter {
            events.edit = d.picked.clone();
        }
        if del {
            events.delete = d.picked.clone();
        }
        if escape {
            events.stand_down = true;
        }
        if down || up {
            let pos = d.picked.as_ref().and_then(|cur| events.visible.iter().position(|id| id == cur));
            if let Some(pos) = pos {
                let next = if down { pos.saturating_add(1).min(events.visible.len() - 1) } else { pos.saturating_sub(1) };
                let id = events.visible[next].clone();
                d.picked = Some(id.clone());
                d.request_row_focus = Some(id);
            }
        }
    }

    // The row menu: right-click or the row's dots.
    if let Some((at, id)) = events.menu {
        crate::context_menu::open_for(app, at, crate::context_menu::Target::Tool { id });
    }
    if let Some(id) = events.edit {
        let _ = crate::dialogs_routing_tool::open_edit(app, &id);
    }
    if let Some(id) = events.click {
        d.picked = Some(id);
    }
    if events.stand_down {
        d.pending_delete = None;
    }
    if let Some(id) = events.delete {
        apply_delete(d, app, &id);
    }
    if let Some(action) = action {
        act(app, d, action);
    }
    crate::panel_runtime::report_content_extent(ui, top, natural, false);
}

/// The toolbar: the find box and the kind filter on one row, the one primary action, the job's
/// chips and the Library menu on the next. It is pinned above the scroll, so it never scrolls away.
fn toolbar(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ToolsPanel, gate: &Gate, action: &mut Option<Action>) {
    let t = Tokens::get();
    // The find box and the kind filter: the wireframe's flex field beside a fixed button. The
    // horizontal wrapper bounds the row's height — a bare right-to-left scope as the body's direct
    // child would stretch to the body's full height, the way a centred horizontal layout fills the
    // space it is given — and inside it the right-to-left layout keeps the filter's natural width
    // at the row's right end with the find box filling what is left, so neither pushes the other
    // off the edge.
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            kinds_filter(ui, app, d);
            let (_, response) = ui_kit::text_field_reserving(ui, &mut d.find, tr!("routing_tools_panel.find"), 0.0);
            solidcraft_ui_registry::publish_target("routing-tools:find", response.rect);
            if response.changed() {
                // Keep the text to what the field can hold, as the engine holds notes.
                d.find = d.find.chars().take(256).collect();
            }
        });
    });
    // The primary action, the chips and the menu.
    ui.horizontal(|ui| {
        let new = ui.push_id("new-tool", |ui| ui_kit::button(ui, tr!("cmd.routing.tool.add"), ui_kit::Button::Primary)).inner;
        crate::panel_runtime::register_content_focus(ui.ctx(), &new);
        if new.clicked() {
            *action = Some(Action::New);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Right to left: the Library menu at the far right, then the machine chip, the material
            // chip and the "Job:" label.
            if let Some(a) = library_menu(ui, gate) {
                *action = Some(a);
            }
            chip(ui, "routing-tools:chip:machine", gate.machine.as_deref().unwrap_or(""), tr!("routing.setup.machine_name"), || {
                app.start("routing.machine_setup")
            });
            chip(ui, "routing-tools:chip:material", gate.material.as_deref().unwrap_or(""), tr!("routing.setup.material_name"), || {
                app.start("routing.job_setup")
            });
            ui.label(egui::RichText::new(tr!("routing_tools_panel.job")).color(t.form_dim));
        });
    });
}

/// The kind filter beside the find box: "All kinds", or how many kinds are ticked, over a list of
/// the eight kinds with how many tools each holds under the find box.
fn kinds_filter(ui: &mut egui::Ui, app: &SolveApp, d: &mut ToolsPanel) {
    let label = if d.kinds.is_empty() {
        tr!("routing_tools_panel.all_kinds").to_string()
    } else {
        let count = d.kinds.len().to_string();
        tr!("routing_tools_panel.n_kinds", count = &count)
    };
    let response = ui_kit::button(ui, format!("{label} ▾"), ui_kit::Button::Ghost);
    solidcraft_ui_registry::publish_target("routing-tools:kind_filter", response.rect);
    let popup =
        ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    popup.show(|ui| {
        ui.set_min_width(180.0);
        // The counts are read before the rows borrow the panel mutably below.
        let counts = kind_counts(app, &d.find);
        let all = ui_kit::text_button(ui, tr!("routing_tools_panel.all_kinds"), !d.kinds.is_empty());
        solidcraft_ui_registry::publish_target("routing-tools:kind_filter:all", all.rect);
        if all.clicked() {
            d.kinds.clear();
        }
        for kind in KINDS {
            let count = counts.iter().find(|(k, _)| k == &kind_id(*kind)).map_or(0, |(_, n)| *n);
            let label = format!("{} ({})", solidcraft_ui_text::tr_by_id(kind_key(*kind)), count);
            let mut on = d.kinds.contains(kind);
            let r = ui_kit::checkbox(ui, &label, &mut on);
            solidcraft_ui_registry::publish_target(&format!("routing-tools:kind_filter:{}", kind_id(*kind)), r.rect);
            if r.changed() {
                if on {
                    if !d.kinds.contains(kind) {
                        d.kinds.push(*kind);
                    }
                } else {
                    d.kinds.retain(|k| k != kind);
                }
            }
        }
    });
}

/// How many tools of each kind the design holds under the find box, the kind filter aside.
fn kind_counts(app: &SolveApp, find: &str) -> Vec<(&'static str, usize)> {
    let Some(routing) = app.session.doc.routing.as_ref() else { return Vec::new() };
    let find = find.to_lowercase();
    KINDS
        .iter()
        .map(|kind| {
            let n =
                routing.tools.tools.iter().filter(|t| t.geometry.kind == *kind && (find.is_empty() || t.name.to_lowercase().contains(&find))).count();
            (kind_id(*kind), n)
        })
        .collect()
}

/// The Library menu button: the four rare library actions, with the reason an item is off printed
/// beside it in the menu. Returns the action its row asked for.
fn library_menu(ui: &mut egui::Ui, gate: &Gate) -> Option<Action> {
    let response = ui_kit::button(ui, tr!("routing_tools_panel.library"), ui_kit::Button::Ghost);
    solidcraft_ui_registry::publish_target("routing-tools:library", response.rect);
    let popup =
        ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let mut chosen = None;
    popup.show(|ui| {
        ui.set_min_width(240.0);
        let mut row = |ui: &mut egui::Ui, handle: &str, action: Action, label: String| {
            let (enabled, why) = can(action, gate);
            if menu_row(ui, handle, &label, why.as_deref().filter(|_| !enabled), enabled) {
                chosen = Some(action);
            }
        };
        row(ui, "open", Action::LibOpen, tr!("cmd.routing.library.open").to_string());
        row(ui, "new", Action::LibNew, tr!("cmd.routing.library.new").to_string());
        row(ui, "import", Action::LibImport, tr!("cmd.routing.library.import").to_string());
        ui.separator();
        let label = match gate.library.as_deref() {
            Some(name) => tr!("routing_tools_panel.save_to", name = name),
            None => tr!("cmd.routing.library.save").to_string(),
        };
        row(ui, "save", Action::LibSave, label);
    });
    chosen
}

/// One row of the Library menu: the action's label at the left, and the reason it is off beside
/// it when it is off. True when the row was clicked and can act.
fn menu_row(ui: &mut egui::Ui, handle: &str, label: &str, why: Option<&str>, enabled: bool) -> bool {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), t.control_height), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label.to_string()));
    if enabled && response.clicked() {
        response.request_focus();
        return true;
    }
    if enabled && response.hovered() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    let ink = if enabled { t.form_ink } else { t.form_dim };
    let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(t.font_label), ink);
    // The label at the row's left and its reason at the right, both on the row's middle.
    let at = egui::Align2::LEFT_CENTER.anchor_size(rect.left_center() + egui::vec2(t.space_8, 0.0), galley.size()).min;
    ui.painter().galley(at, galley, ink);
    if let Some(why) = why {
        let g = ui.painter().layout_no_wrap(why.to_string(), egui::FontId::proportional(t.font_small), t.form_dim);
        let at = egui::Align2::RIGHT_CENTER.anchor_size(rect.right_center() - egui::vec2(t.space_8, 0.0), g.size()).min;
        ui.painter().galley(at, g, t.form_dim);
    }
    solidcraft_ui_registry::publish_target(&format!("routing-tools:lib:{handle}"), rect);
    false
}

/// One row's data, collected before the rows are drawn so the design's borrow does not outlive the
/// pick and the Edit open below.
struct RowData {
    id: String,
    name: String,
    kind: ToolKind,
    /// The diameter in the tool's own units, as "Ø 6.35".
    diameter: String,
    /// The tool's number on the job's machine, when it has one.
    number: Option<u32>,
    /// The second line: the tool's cutting data for the job's material, or the hint that it has
    /// none.
    cutting: String,
    /// Whether the second line shows real data (false: the hint, in the dimmer ink).
    has_cutting: bool,
}

fn rows_of(app: &SolveApp, find: &str) -> Vec<RowData> {
    let Some(routing) = app.session.doc.routing.as_ref() else { return Vec::new() };
    let machine = routing.setup.machine_name.clone().unwrap_or_default();
    let material = routing.setup.cut_material();
    let find = find.to_lowercase();
    routing
        .tools
        .tools
        .iter()
        .filter(|t| find.is_empty() || t.name.to_lowercase().contains(&find))
        .map(|t| {
            let units = t.units();
            let (cutting, has_cutting) = cutting_line(t, units, &material, &machine);
            RowData {
                id: t.id.clone(),
                name: t.name.clone(),
                kind: t.geometry.kind,
                diameter: format!("Ø {}", number(t.geometry.diameter / units.mm())),
                number: t.number_on(&machine),
                cutting,
                has_cutting,
            }
        })
        .collect()
}

/// The row's second line: the tool's cutting data for the job's material, in the tool's own units,
/// with a note when it is the data of the one it cuts like; or the hint that the tool has none.
fn cutting_line(tool: &LibTool, units: JobUnits, material: &CutMaterial, machine: &str) -> (String, bool) {
    let (cut, fit) = tool.cutting_for(material, machine);
    if material.is_unnamed() && tool.cutting.iter().all(|c| !c.material.is_empty()) {
        return (tr!("routing_tools_panel.no_cutting").to_string(), false);
    }
    let note = match &fit {
        CuttingFit::Missing => return (tr!("routing_tools_panel.no_cutting_for", material = material.name()), false),
        CuttingFit::Like(like) => tr!("routing_tools_panel.cuts_like", material = material.name(), like = like),
        CuttingFit::Own => cut.material.clone(),
    };
    let unit = unit_name(units);
    if tool.geometry.kind == ToolKind::Laser {
        let power = number(cut.power_pct);
        let passes = cut.passes.to_string();
        let mut line = tr!("routing_tools_panel.laser_data", power = &power, passes = &passes);
        if cut.air_assist {
            line.push_str(&format!(" · {}", tr!("routing_tools_panel.air_assist")));
        }
        return (if fit == CuttingFit::Own { line } else { format!("{note} · {line}") }, true);
    }
    let (feed, rpm, pass, stepover) =
        (number(cut.feed / units.mm()), number(cut.rpm), number(cut.pass_depth / units.mm()), number(cut.stepover * 100.0));
    let data = tr!("routing_tools_panel.cutting_data", feed = &feed, unit = unit, rpm = &rpm, pass = &pass, stepover = &stepover);
    if note.is_empty() { (data, true) } else { (format!("{note} · {data}"), true) }
}

/// The tool's name, for the delete ask's line.
fn tool_name(app: &SolveApp, id: &str) -> String {
    app.session.doc.routing.as_ref().and_then(|r| r.tools.tools.iter().find(|t| t.id == id)).map(|t| t.name.clone()).unwrap_or_default()
}

/// The panel's number places: up to three, trailing zeros dropped — the shared form, with the
/// panel's places.
fn number(v: f64) -> String {
    crate::routing_shared::number(v, 3)
}

fn unit_name(units: JobUnits) -> &'static str {
    match units {
        JobUnits::Mm => "mm",
        JobUnits::In => "in",
    }
}

/// The grouped, two-line rows: a collapsible header per kind that holds tools under the filters,
/// then the rows themselves.
fn rows(app: &SolveApp, ui: &mut egui::Ui, d: &mut ToolsPanel, events: &mut RowEvents, row_focus: Option<&str>) {
    let t = Tokens::get();
    let find = d.find.clone();
    let all = rows_of(app, &find);
    let visible: Vec<&RowData> = all.iter().filter(|r| d.kinds.is_empty() || d.kinds.contains(&r.kind)).collect();
    if all.is_empty() {
        events.visible = Vec::new();
        ui.label(tr!("manage.empty"));
        return;
    }
    if visible.is_empty() {
        events.visible = Vec::new();
        ui.label(tr!("routing_tools_panel.no_matches"));
        return;
    }
    // The ids the arrows walk, collected as the rows are drawn below: the drawn order is the
    // kinds' grouped order with the collapsed groups' rows left out, and walking the filtered
    // list's storage order would jump over collapsed groups and land on rows nobody sees.
    let mut drawn: Vec<String> = Vec::with_capacity(visible.len());
    for kind in KINDS {
        let group: Vec<&&RowData> = visible.iter().filter(|r| r.kind == *kind).collect();
        if group.is_empty() {
            continue;
        }
        let key = kind_key(*kind);
        let mut open = d.open_kinds.get(key).copied().unwrap_or(true);
        // The header: the fold, the kind's silhouette, its name and how many tools it holds.
        let height = t.control_height + t.space_2;
        let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), height));
        let response = ui.interact(rect, egui::Id::unique(("routing-tools-group", kind_id(*kind))), egui::Sense::click());
        ui.advance_cursor_after_rect(rect);
        if response.clicked() {
            open = !open;
            response.request_focus();
        }
        let ink = if response.hovered() || response.has_focus() { t.form_ink } else { t.form_dim };
        if response.hovered() {
            ui.painter().rect_filled(rect, t.control_radius, t.hover);
        }
        ui_kit::disclosure(ui.painter(), egui::pos2(rect.left() + t.space_12, rect.center().y), open, ink);
        let icon =
            egui::Rect::from_center_size(egui::pos2(rect.left() + t.space_24 + t.space_4, rect.center().y), egui::vec2(t.space_16, t.space_16));
        ui_kit::tint::icon(ui.painter(), icon, kind_icon(*kind), 1.0);
        // The header names the kind with the kind's own catalog label — the same string the New
        // menu, the kind filter and the Edit Tool form carry — and brackets the count: "End mill
        // (3)", not "End mills (3)". Pluralising each kind's name would make the header a
        // different string from the kind's name everywhere else, and the count already carries
        // the number. (Review decision, recorded with the panel's fixes.)
        let galley = ui.painter().layout_no_wrap(
            format!("{} ({})", solidcraft_ui_text::tr_by_id(key), group.len()),
            egui::FontId::proportional(t.font_label),
            ink,
        );
        // The label after the disclosure and the icon, on the header's middle.
        let label_x = t.space_24 + t.space_4 + t.space_16 + t.space_8;
        let at = egui::Align2::LEFT_CENTER.anchor_size(rect.left_center() + egui::vec2(label_x, 0.0), galley.size()).min;
        ui.painter().galley(at, galley, ink);
        solidcraft_ui_registry::publish_target(&format!("routing-tools:group:{}", kind_id(*kind)), rect);
        d.open_kinds.insert(key.to_string(), open);
        if !open {
            continue;
        }
        for row in group {
            tool_row(ui, d, row, events, row_focus);
            drawn.push(row.id.clone());
        }
    }
    events.visible = drawn;
}

/// One tool's row: its silhouette, name, number and diameter over its cutting data for the job's
/// material. A click picks it, a double-click or Enter edits it, a right-click or its dots open
/// the row menu.
fn tool_row(ui: &mut egui::Ui, d: &mut ToolsPanel, row: &RowData, events: &mut RowEvents, row_focus: Option<&str>) {
    let t = Tokens::get();
    let picked = d.picked.as_deref() == Some(row.id.as_str());
    let height = t.font_body + t.font_small + t.space_12 + t.space_4;
    let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), height));
    let id = egui::Id::unique(("routing-tools-row", row.id.as_str()));
    let response = ui.interact(rect, id, egui::Sense::click());
    ui.advance_cursor_after_rect(rect);
    // The row is a button to the keyboard and the harness: its name is its accessible label.
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, row.name.clone()));
    if picked {
        ui.painter().rect_filled(rect, t.control_radius, t.selected_bg);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    let ink = if picked { t.selected_ink } else { t.form_ink };
    // The kind's silhouette at the left.
    let icon = egui::Rect::from_center_size(egui::pos2(rect.left() + t.space_8 + t.space_8, rect.center().y), egui::vec2(t.space_16, t.space_16));
    ui_kit::tint::icon(ui.painter(), icon, kind_icon(row.kind), 1.0);
    // Line one: the name, then the number and the diameter at the right, over room for the dots.
    let text_left = rect.left() + t.space_8 + t.space_16 + t.space_8;
    let gutter = t.space_24;
    let line1 = rect.top() + t.space_4;
    let name = fit(ui, &row.name, rect.right() - gutter - t.space_8 - text_left, egui::FontId::proportional(t.font_body));
    let galley = ui.painter().layout_no_wrap(name, egui::FontId::proportional(t.font_body), ink);
    ui.painter().galley(egui::pos2(text_left, line1), galley, ink);
    let mono = egui::FontId::monospace(t.font_small);
    let dim = if picked { t.selected_ink } else { t.form_dim };
    let tno = row.number.map_or_else(|| "—".to_string(), |n| format!("T{n}"));
    let g_tno = ui.painter().layout_no_wrap(tno, mono.clone(), dim);
    let g_dia = ui.painter().layout_no_wrap(row.diameter.clone(), mono, dim);
    let mut x = rect.right() - gutter - t.space_8;
    // The width is read before the galley moves into the painter.
    let dia_w = g_dia.size().x;
    ui.painter().galley(egui::pos2(x - dia_w, line1), g_dia, dim);
    x -= dia_w + t.space_12;
    ui.painter().galley(egui::pos2(x - g_tno.size().x, line1), g_tno, dim);
    // Line two: the cutting data for the job's material, or the hint that it has none.
    let cut_ink = if row.has_cutting { dim } else { t.form_dim.lerp_to_gamma(t.control_fill, 0.4) };
    let cutting = fit(ui, &row.cutting, rect.right() - gutter - t.space_8 - text_left, egui::FontId::proportional(t.font_small));
    let galley = ui.painter().layout_no_wrap(cutting, egui::FontId::proportional(t.font_small), cut_ink);
    ui.painter().galley(egui::pos2(text_left, line1 + t.font_body + t.space_2), galley, cut_ink);
    // The dots at the right: the row menu's affordance, on hover and on the picked row.
    let dots = egui::Rect::from_min_size(egui::pos2(rect.right() - gutter, rect.top()), egui::vec2(gutter, rect.height()));
    if response.hovered() || picked {
        let cx = dots.center().x;
        let cy = rect.center().y;
        for i in 0..3 {
            ui.painter().circle_filled(egui::pos2(cx - 4.0 + i as f32 * 4.0, cy), 1.4, dim);
        }
    }
    // The interactions.
    if response.clicked() {
        response.request_focus();
        let at = response.interact_pointer_pos().unwrap_or(rect.center());
        if dots.contains(at) {
            events.menu = Some((at, row.id.clone()));
        } else {
            events.click = Some(row.id.clone());
        }
    }
    if response.double_clicked() {
        events.edit = Some(row.id.clone());
    }
    if response.secondary_clicked() {
        let at = response.interact_pointer_pos().unwrap_or(rect.center());
        events.menu = Some((at, row.id.clone()));
    }
    if response.has_focus() {
        events.row_focused = true;
    }
    if row_focus == Some(row.id.as_str()) {
        response.request_focus();
    }
    if picked || response.has_focus() {
        crate::panel_runtime::register_content_focus(ui.ctx(), &response);
    }
    solidcraft_ui_registry::publish_target(&format!("tool:{}", row.id), rect);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::scenario::Harness;

    /// A fresh scratch folder for one test, removed when it ends.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("solidcraft-routing-tools-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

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
                &json!({"target": {"type": "instance", "id": "tools"}, "size": {"width": 470, "height": 560}, "thickness_only": true}),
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
        // The rows are the design's own tools, as buttons; the kind groups and the job's chips sit
        // above them (group headers are not accesskit widgets).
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

    /// Open's pick: a library in the tool library folder opens by its name, any other file is
    /// imported (copied into the folder first).
    #[test]
    fn a_library_picked_in_the_folder_opens_and_one_elsewhere_imports() {
        let folder = Scratch::new("folder");
        let elsewhere = Scratch::new("elsewhere");
        let inside = folder.path().join("Shop.json");
        let outside = elsewhere.path().join("Bits.json");
        for f in [&inside, &outside] {
            std::fs::write(f, "{}").unwrap();
        }
        let dir = folder.path().to_string_lossy().into_owned();
        let call = |path: &std::path::Path, dir: &str| super::open_call(&path.to_string_lossy(), dir);
        assert_eq!(call(&inside, &dir), ("routing.library.open", json!({"name": "Shop"})));
        // The folder named with a trailing separator, as a host may give it, is the same folder.
        assert_eq!(call(&inside, &format!("{dir}{}", std::path::MAIN_SEPARATOR)), ("routing.library.open", json!({"name": "Shop"})));
        assert_eq!(call(&outside, &dir), ("routing.library.import", json!({"path": outside.to_string_lossy()})));
        // No folder known: every pick imports, and Import says what is wrong.
        assert_eq!(call(&inside, ""), ("routing.library.import", json!({"path": inside.to_string_lossy()})));
        let text = folder.path().join("notes.txt");
        assert_eq!(call(&text, &dir), ("routing.library.import", json!({"path": text.to_string_lossy()})));
    }

    /// Open is a file picker that starts in the tool library folder, never a form to type a
    /// library's name in (CAMCarve/routing#23). A library picked from anywhere is copied into the
    /// folder and the design takes its tools; a cancel changes nothing.
    #[test]
    fn open_picks_a_library_file_starting_in_the_tool_library_folder() {
        use std::sync::{Arc, Mutex};
        let Some(data) = solidcraft_engine::recovery::data_dir() else { return };
        let folder = data.join("tool-libraries");
        let mut h = tooled();
        open_panel(&mut h);
        let starts: Arc<Mutex<Vec<String>>> = Arc::default();
        let answer: Arc<Mutex<Option<String>>> = Arc::default();
        let (seen, given) = (starts.clone(), answer.clone());
        h.app.services.pick_file = Some(Box::new(move |_, exts, start| {
            assert_eq!(exts, ["json"]);
            seen.lock().unwrap().push(start.to_string());
            let picked = given.lock().unwrap().clone();
            Box::pin(async move { picked })
        }));
        let open = |h: &mut Harness| {
            let mut d = h.app.routing_tools_panel.take().unwrap();
            super::act(&mut h.app, &mut d, super::Action::LibOpen);
            h.app.routing_tools_panel = Some(d);
            h.frames(4);
        };
        let before = h.app.session.doc.to_json();
        open(&mut h);
        assert_eq!(*starts.lock().unwrap(), [folder.to_string_lossy().into_owned()], "the picker starts in the tool library folder");
        assert!(h.app.dialog.is_none(), "no name form opens");
        assert_eq!(h.app.session.doc.to_json(), before, "a cancel changes nothing");

        // A library from elsewhere, under a name no other test uses.
        let elsewhere = Scratch::new("picked");
        let name = format!("Picked {}", std::process::id());
        let file = elsewhere.path().join(format!("{name}.json"));
        let lib = solidcraft_engine::feature_routing::starter();
        std::fs::write(&file, lib.to_text()).unwrap();
        *answer.lock().unwrap() = Some(file.to_string_lossy().into_owned());
        open(&mut h);
        let copied = folder.join(format!("{name}.json"));
        let listed = h.app.session.execute("routing.list", &json!({})).unwrap();
        let _ = std::fs::remove_file(&copied);
        assert_eq!(h.app.routing_tools_panel.as_ref().and_then(|d| d.error.clone()), None);
        assert_eq!(listed["library"].as_str(), Some(name.as_str()), "the design uses the picked library: {listed}");
        assert_eq!(listed["tools"].as_array().map(Vec::len), Some(3 + lib.tools().count()), "its tools beside the design's three");
    }

    #[test]
    fn new_opens_the_create_form_and_ok_makes_the_tool() {
        // D6: New Tool opens the Edit form in create mode; OK runs `routing.tool.add`, and the pick
        // follows the tool it made. No blank tool is left behind.
        let mut h = tooled();
        open_panel(&mut h);
        h.frames(2);
        let undo = h.app.session.undo.len();
        h.step(&json!({"widget": "New Tool"})).unwrap();
        h.frames(2);
        let Some(crate::dialogs::Kind::RoutingToolEdit(form)) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("New Tool opens the create form: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        };
        assert!(form.creating, "the form is in create mode");
        assert_eq!(tools(&mut h).len(), 3, "nothing is created until OK");
        if let Some(crate::dialogs::Kind::RoutingToolEdit(form)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            form.diameter = 9.525;
        }
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert_eq!(tools(&mut h).len(), 4, "OK created the tool");
        assert!(tools(&mut h).iter().any(|(name, _, dia, _)| name == "New tool" && (*dia - 9.525).abs() < 1e-9), "the tool the form says");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        let picked = h.app.routing_tools_panel.as_ref().unwrap().picked.clone().unwrap();
        assert_eq!(
            picked,
            h.app.session.execute("routing.list", &json!({})).unwrap()["tools"][3]["id"].as_str().unwrap(),
            "the pick follows the new tool"
        );
    }

    #[test]
    fn edit_from_the_row_menu_changes_the_tool() {
        // The row menu's Edit opens the form on the row's tool; changing its diameter and pressing
        // OK writes it.
        let mut h = tooled();
        open_panel(&mut h);
        h.frames(2);
        let flat = h.app.session.execute("routing.list", &json!({})).unwrap()["tools"][0]["id"].as_str().unwrap().to_string();
        h.call("ui.menu", json!({"x": 400.0, "y": 400.0, "target": {"type": "tool", "id": flat}}));
        h.frames(2);
        h.call("ui.menuPick", json!({"item": "ui.toolEdit"}));
        h.frames(2);
        let Some(crate::dialogs::Kind::RoutingToolEdit(form)) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("the row menu's Edit opens the form: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        };
        assert_eq!(form.id, flat);
        if let Some(crate::dialogs::Kind::RoutingToolEdit(form)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            form.diameter = 9.525;
        }
        h.frames(2);
        // The row menu opens the form while the panel still holds the keyboard, so a bare Enter is
        // not the app's "nothing focused" apply; the OK button is the action that always writes it.
        h.step(&json!({"widget": "OK"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert!(tools(&mut h).iter().any(|(name, _, dia, _)| name == "Flat" && (*dia - 9.525).abs() < 1e-9), "the edited tool");
    }

    #[test]
    fn delete_asks_twice_and_the_toolpath_keeps_its_copy() {
        // The shipped contract: a toolpath keeps its own `Tool` copy, so deleting the design's tool
        // succeeds while toolpaths cut on. The first Delete arms the row, the second removes it.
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
        h.call("ui.menu", json!({"x": 400.0, "y": 400.0, "target": {"type": "tool", "id": flat.clone()}}));
        h.frames(2);
        h.call("ui.menuPick", json!({"item": "ui.toolDelete"}));
        h.frames(2);
        assert_eq!(tools(&mut h).len(), 3, "the first Delete only arms the row");
        h.call("ui.menu", json!({"x": 400.0, "y": 400.0, "target": {"type": "tool", "id": flat.clone()}}));
        h.frames(2);
        h.call("ui.menuPick", json!({"item": "ui.toolDelete"}));
        h.frames(2);
        assert_eq!(tools(&mut h).len(), 2, "the second removes it");
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        assert!(list["toolpaths"].as_array().unwrap().iter().any(|tp| tp["id"].as_u64() == Some(toolpath)), "the toolpath stays");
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
        h.call("ui.menu", json!({"x": 400.0, "y": 400.0, "target": {"type": "tool", "id": flat}}));
        h.frames(2);
        h.call("ui.menuPick", json!({"item": "ui.toolCopy"}));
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
    fn the_kind_filter_keeps_only_the_ticked_kinds() {
        let mut h = tooled();
        open_panel(&mut h);
        h.frames(2);
        // Tick End mill: the ball nose and the V-bit leave the list.
        h.step(&json!({"click": {"handle": "routing-tools:kind_filter"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "routing-tools:kind_filter:end_mill"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "routing-tools:kind_filter"}})).unwrap();
        h.frames(2);
        assert!(h.widget("Flat").is_some(), "the end mill stays");
        assert!(h.widget("Ball").is_none() && h.widget("V").is_none(), "the other kinds leave");
        // "All kinds" clears the filter.
        h.step(&json!({"click": {"handle": "routing-tools:kind_filter"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "routing-tools:kind_filter:all"}})).unwrap();
        h.frames(2);
        assert!(h.widget("Ball").is_some() && h.widget("V").is_some(), "clearing brings them back");
    }

    #[test]
    fn the_arrows_walk_the_rows_and_enter_edits() {
        // The keyboard on the rows: Down moves the pick, Enter opens the Edit form on it.
        let mut h = tooled();
        open_panel(&mut h);
        h.frames(2);
        let flat = h.app.session.execute("routing.list", &json!({})).unwrap()["tools"][0]["id"].as_str().unwrap().to_string();
        h.step(&json!({"click": {"handle": format!("tool:{flat}")}})).unwrap();
        h.frames(2);
        h.step(&json!({"key": "ArrowDown"})).unwrap();
        h.frames(2);
        let picked = h.app.routing_tools_panel.as_ref().unwrap().picked.clone().unwrap();
        assert_eq!(
            picked,
            h.app.session.execute("routing.list", &json!({})).unwrap()["tools"][1]["id"].as_str().unwrap(),
            "Down moved the pick to the next row"
        );
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(
            matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::RoutingToolEdit(_))),
            "Enter opens the form: {:?}",
            h.app.dialog.as_ref().and_then(|d| d.error.clone())
        );
    }

    /// The arrows walk the rows as they are drawn — in the kinds' grouped order, and never a
    /// collapsed group's — not the filtered list's storage order (the review's bug): a design whose
    /// tools were added in a different order than the groups draw them, then a collapsed group.
    #[test]
    fn the_arrows_walk_the_drawn_rows_not_the_stored_ones() {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"})).unwrap();
        h.app.session.execute("routing.machine_setup", &json!({"machine_name": "Shop"})).unwrap();
        // Added in the reverse of the drawn order: the V-bit first, so the storage order is
        // [V, Flat] while the rows draw Flat (end mills), then V (V-bits).
        h.app.session.execute("routing.tool.add", &json!({"name": "V", "kind": "v_bit", "diameter": 6.0, "angle_deg": 60.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Flat", "kind": "end_mill", "diameter": 6.35})).unwrap();
        open_panel(&mut h);
        h.frames(2);
        let listed = h.app.session.execute("routing.list", &json!({})).unwrap()["tools"].clone();
        let id_of =
            |name: &str| listed.as_array().unwrap().iter().find(|t| t["name"].as_str() == Some(name)).unwrap()["id"].as_str().unwrap().to_string();
        let (flat, v) = (id_of("Flat"), id_of("V"));
        // Pick the first drawn row and go down: the next drawn row is V — not a clamp on the
        // storage order's last row, which is where the old walk left the pick.
        h.step(&json!({"click": {"handle": format!("tool:{flat}")}})).unwrap();
        h.frames(2);
        h.step(&json!({"key": "ArrowDown"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.routing_tools_panel.as_ref().unwrap().picked.as_deref(), Some(v.as_str()), "Down follows the drawn order");
        // Collapse the V-bit group: its row leaves the list, and the walk never lands on it.
        h.step(&json!({"click": {"handle": "routing-tools:group:v_bit"}})).unwrap();
        h.frames(2);
        assert!(h.widget("V").is_none(), "the collapsed group's rows leave the list");
        h.step(&json!({"click": {"handle": format!("tool:{flat}")}})).unwrap();
        h.frames(2);
        h.step(&json!({"key": "ArrowUp"})).unwrap();
        h.frames(2);
        assert_eq!(
            h.app.routing_tools_panel.as_ref().unwrap().picked.as_deref(),
            Some(flat.as_str()),
            "Up from the first drawn row stays — the collapsed group's row is not above it"
        );
    }

    /// The second line shows the cutting data in the tool's own units: an inch tool's pass depth
    /// comes through its scale like its feed does (the review's bug: the millimetres showed under
    /// an "in" label).
    #[test]
    fn an_inch_tools_cutting_line_is_in_inches() {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"})).unwrap();
        h.app.session.execute("routing.machine_setup", &json!({"machine_name": "Shop"})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Quarter inch", "kind": "end_mill", "diameter": 6.35})).unwrap();
        let routing = h.app.session.doc.routing.as_ref().unwrap();
        let tool = &routing.tools.tools[0];
        let (line, has) = super::cutting_line(tool, tool.units(), &super::CutMaterial::named("MDF"), "Shop");
        assert!(has, "the tool has cutting data for the job's material");
        assert!(line.contains("39.37 in/min"), "the feed in inches a minute: {line}");
        assert!(line.contains("0.059 in/pass"), "the pass depth in inches, not millimetres: {line}");
    }

    #[test]
    fn the_greyed_menu_items_say_why() {
        // A design with no tools: Save has nothing to write, and with no library the design uses,
        // it has nowhere to write to.
        let bare = Harness::new();
        let gate = super::Gate::new(&bare.app);
        assert!(!gate.has_tools, "a design without tools has none");
        let (enabled, why) = super::can(super::Action::LibSave, &gate);
        assert!(!enabled, "an empty design saves no tools");
        assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_tools_panel.no_tools_to_save")));
        let (enabled, _) = super::can(super::Action::New, &gate);
        assert!(enabled, "New always acts");
        // With a tool but no library, Save is off saying the design uses no library.
        let h = tooled();
        let gate = super::Gate::new(&h.app);
        assert!(gate.has_tools);
        let (enabled, why) = super::can(super::Action::LibSave, &gate);
        if gate.library.is_none() {
            assert!(!enabled, "a design that uses no library saves nowhere");
            assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_tools_panel.no_library")));
        } else {
            assert!(enabled, "the design's library can be saved to");
        }
    }
}
