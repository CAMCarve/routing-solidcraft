//! The Toolpaths panel: the job's toolpaths in cutting order as real two-line rows — the kind's
//! icon, the name and the kept result's estimate over the state's badge and its reason in plain
//! sight — under a toolbar (the find box, the All / Attention filter, Regenerate All, the New menu
//! and Export) and over a summary strip pinned below: how many toolpaths there are, their total
//! time, how many need attention, and the job's material and machine as chips. The toolbar's
//! Toolpaths (`ui.start` of `routing.list`) opens it.
//!
//! The footer of seven buttons is gone. The row's own menu is the Browser's
//! ([`crate::browser::toolpath_items`]: edit, duplicate, rename, turn on or off, move,
//! regenerate, delete), on right-click; the eye on a row turns the toolpath off and on; a row's
//! grip drags it to a new place in the cutting order. Nothing is computed here, on the window
//! thread: the rows are the design's own toolpaths, the states are the overlay's, and an estimate
//! is `estimate_ops` over the result the session already keeps for a toolpath — blank while
//! nothing is kept. The commands run are the engine's, each in the design's undo.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::SolveApp;
use crate::routing_overlay::RowStatus;
use crate::routing_shared::{chip, fit};
use crate::ui_kit;
use crate::ui_kit::BackingTooltipExt as _;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::routing::RoutingJob;
use solidcraft_engine::doc::routing_place::shown_setup;
use solidcraft_engine::feature_routing::{
    Check, CuttingFit, Job, Kind, Merge, Op, Setup, Tool, ToolSnapshot, ToolpathDef, cannot_merge, toolpath_checks,
};
use solidcraft_theme::Tokens;

/// The panel's title: the `routing.list` command's own name, so the toolbar's Toolpaths button and
/// the panel say the same word.
pub(crate) const TITLE_KEY: &str = "cmd.routing_list";

/// The panel's state; the rows come from the design and the engine.
#[derive(Default)]
pub struct ToolpathsPanel {
    document: String,
    focus_pending: bool,
    /// The picked toolpath's id.
    pub picked: Option<u64>,
    /// The find box's text: a row whose name does not hold it (any case) is hidden.
    find: String,
    /// The filter: 0 shows every toolpath, 1 only the ones that need attention.
    filter: usize,
    /// The estimates for (design revision, computation count): per toolpath id, the seconds its
    /// kept result estimates, `None` while nothing is kept for it or the writer refuses it.
    /// Looked at again only when the design or the kept results change.
    estimates: Option<(u64, usize, Vec<(u64, Option<f64>)>)>,
    /// Each toolpath's estimate and what it was worked out from — the kept result, the setup and
    /// the tools at the job's feeds — so a design change that moves none of them (an edit
    /// elsewhere) does not write the toolpath's program again on the window thread.
    estimated: HashMap<u64, Estimated>,
    /// How many estimates have been worked out, for the tests that prove one was reused.
    #[cfg(test)]
    worked_out: usize,
    /// The last refusal and the revision it ran on: it stays while the design is as it was.
    pub error: Option<String>,
    refused_at: Option<u64>,
    /// The line below is a warning about what was done, not a refusal.
    warned: bool,
    /// The row a drag is moving: its id and its place in the cutting order when the drag began.
    drag: Option<(u64, usize)>,
}

/// Open the panel for the current document.
pub fn open(app: &mut SolveApp) {
    app.routing_panel = Some(ToolpathsPanel { document: app.session.document_id.clone(), focus_pending: true, ..ToolpathsPanel::default() });
}

pub(crate) fn available(app: &SolveApp) -> bool {
    app.routing_panel.as_ref().is_some_and(|d| d.document == app.session.document_id)
}

pub(crate) fn focus_pending(app: &SolveApp) -> bool {
    app.routing_panel.as_ref().is_some_and(|d| d.document == app.session.document_id && d.focus_pending)
}

pub(crate) fn set_focus_pending(app: &mut SolveApp, pending: bool) {
    if let Some(d) = &mut app.routing_panel
        && d.document == app.session.document_id
    {
        d.focus_pending = pending;
    }
}

/// Draw the same report inside the shared panel's body.
pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Some(mut d) = take_current(app) else { return };
    body(app, ui, &mut d);
    app.routing_panel = Some(d);
}

fn take_current(app: &mut SolveApp) -> Option<ToolpathsPanel> {
    app.routing_panel.take().filter(|d| d.document == app.session.document_id)
}

/// One of the toolbar's or the summary strip's actions.
#[derive(Clone, Debug)]
enum Action {
    /// The tick: every stale and never computed toolpath is computed.
    RegenerateAll,
    /// The export form, over the job's toolpaths.
    Export,
    /// A kind's command from the New menu: its dialog opens on it, as a ribbon button's does.
    New(String),
    /// The job's material chip: what its menu asked for.
    Material(crate::routing_material_pick::Pick),
    /// The job's machine chip: the machine setup form opens.
    MachineSetup,
    /// Templates: the picked toolpath, or every one, kept as a file.
    SaveTemplate,
    /// Templates: a file's toolpaths made over the shapes picked in the view.
    LoadTemplate,
}

/// What the panel can act on now: the toolpaths a regeneration would compute, how many need
/// attention, the job's readiness to export, and the job's material and machine for the chips.
#[derive(Default)]
struct Gate {
    ids: Vec<u64>,
    /// The toolpaths a regeneration would compute: the stale, the never computed, and those up to
    /// date with no computed moves here (a design just opened, its computing stopped).
    stale: usize,
    /// The toolpaths whose source is lost or whose fingerprint refuses: they need attention.
    attention: usize,
    /// The design has a Job Setup: the export has somewhere to put the program.
    job: bool,
    material: String,
    machine: String,
    /// The shapes picked in the view, as toolpath sources: what a template loaded cuts.
    shapes: Vec<Value>,
}

impl Gate {
    fn new(app: &SolveApp, worked: &HashMap<u64, Estimated>) -> Self {
        let shapes = crate::dialogs_routing_2d::view_sources(app, &app.session.selection);
        let Some(routing) = app.session.doc.routing.as_ref() else { return Self { shapes, ..Self::default() } };
        let statuses = crate::routing_overlay::statuses(app);
        let ids: Vec<u64> = routing.job.toolpaths.iter().map(|tp| tp.id.0).collect();
        let stale = routing
            .job
            .toolpaths
            .iter()
            .filter(|tp| {
                statuses.iter().find(|s| s.id == tp.id.0).is_none_or(|s| s.missing || matches!(s.state, RowStatus::Stale | RowStatus::NeverComputed))
            })
            .count();
        let attention = routing.job.toolpaths.iter().filter(|tp| needs_attention(&statuses, routing, tp, worked)).count();
        Self {
            ids,
            stale,
            attention,
            job: routing.setup.job.is_some(),
            material: routing.setup.material_name.clone().unwrap_or_default(),
            machine: routing.setup.machine_name.clone().unwrap_or_default(),
            shapes,
        }
    }
}

/// Whether one of the toolbar's buttons can act now, and why it cannot — the panel greys a button
/// out with the reason on hover, as the Browser's row menu greys an item out with `off_because`.
fn can(action: &Action, g: &Gate) -> (bool, Option<String>) {
    match action {
        Action::RegenerateAll => {
            if g.stale > 0 {
                (true, None)
            } else {
                (false, Some(tr!("routing_panel.nothing_to_regenerate").to_string()))
            }
        }
        Action::Export if g.ids.is_empty() => (false, Some(tr!("routing_panel.no_toolpaths").to_string())),
        Action::Export if !g.job => (false, Some(tr!("routing_panel.no_job_setup").to_string())),
        Action::Export => (true, None),
        Action::SaveTemplate if g.ids.is_empty() => (false, Some(tr!("routing_panel.no_toolpaths").to_string())),
        Action::LoadTemplate if g.shapes.is_empty() => (false, Some(tr!("routing_panel.template_pick_shapes").to_string())),
        Action::New(_) | Action::Material(_) | Action::MachineSetup | Action::SaveTemplate | Action::LoadTemplate => (true, None),
    }
}

/// Run one of the toolbar's or the strip's actions: the engine's own command, each in the design's
/// undo. A refusal stays on the panel while the design is as it was.
fn act(app: &mut SolveApp, d: &mut ToolpathsPanel, action: Action) {
    match action {
        Action::RegenerateAll => run(app, d, "routing.toolpath.regenerate", json!({})),
        // The export form asks which toolpaths go and how the files are written; a design it
        // refuses never opens the window, as the gate above greys the button out.
        Action::Export => {
            crate::dialogs_routing_export::open(app);
        }
        Action::New(cmd) => app.start(&cmd),
        Action::Material(pick) => {
            if let Err(e) = crate::routing_material_pick::act(app, pick) {
                refuse(d, app, e);
            }
        }
        Action::MachineSetup => app.start("routing.machine_setup"),
        Action::SaveTemplate => save_template(app, d),
        Action::LoadTemplate => load_template(app, d),
    }
}

/// The panel of this document, for a file picker's answer: none once another document is open.
fn with_panel(app: &mut SolveApp, document: &str, f: impl FnOnce(&mut SolveApp, &mut ToolpathsPanel)) {
    if app.session.document_id != document {
        return;
    }
    if let Some(mut d) = take_current(app) {
        f(app, &mut d);
        app.routing_panel = Some(d);
    }
}

/// Save as template: the picked toolpath, or every one, as `routing.template.save` gives it,
/// written where the user says. Nothing in the design changes.
fn save_template(app: &mut SolveApp, d: &mut ToolpathsPanel) {
    let params = d.picked.map_or_else(|| json!({}), |id| json!({"toolpaths": [id]}));
    let template = match app.run("routing.template.save", params) {
        Ok(reply) => reply["template"].clone(),
        Err(e) => return refuse(d, app, e),
    };
    let document = d.document.clone();
    app.pick_save("toolpaths.json", &["json"], move |app, path| {
        let Some(path) = path else { return };
        let text = serde_json::to_string_pretty(&template).unwrap_or_default();
        // Written whole or not at all: an older template is never left half replaced.
        let written = solidcraft_engine::io::safe_write::write_atomic(std::path::Path::new(&path), text.as_bytes(), false);
        with_panel(app, &document, |app, d| match written {
            Ok(()) => {
                d.error = None;
                d.refused_at = None;
            }
            Err(e) => refuse(d, app, tr!("routing_panel.template_not_written", why = &e.to_string())),
        });
    });
}

/// The largest template file read: a template is settings and tools, never a design's geometry,
/// so this is far more than any real one (the tool libraries read 8 MiB).
const MAX_TEMPLATE_BYTES: usize = 8 << 20;

/// Load template: a template file's toolpaths, made over the shapes picked in the view now, in one
/// undo step. A template naming a tool the design lacks is refused as the engine words it.
fn load_template(app: &mut SolveApp, d: &mut ToolpathsPanel) {
    let sources = crate::dialogs_routing_2d::view_sources(app, &app.session.selection);
    let document = d.document.clone();
    app.pick_file(tr!("routing_panel.load_template"), &["json"], move |app, path| {
        let Some(path) = path else { return };
        with_panel(app, &document, |app, d| {
            let template = solidcraft_engine::io::vfs::read(&path, MAX_TEMPLATE_BYTES)
                .map_err(|e| e.to_string())
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string()));
            match template {
                Ok(template) => load(app, d, json!({"template": template, "sources": sources})),
                Err(why) => refuse(d, app, tr!("routing_panel.template_not_read", why = &why)),
            }
        });
    });
}

/// Loads a template: made, the engine's warnings stay below the rows (the design's tools of another
/// shape than the template's, which it cuts with all the same) until the design changes.
fn load(app: &mut SolveApp, d: &mut ToolpathsPanel, params: Value) {
    match app.run("routing.template.load", params) {
        Ok(reply) => {
            let said: Vec<&str> = reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            d.error = (!said.is_empty()).then(|| tr!("routing_panel.template_loaded_with", what = &said.join("\n")));
            d.refused_at = d.error.is_some().then_some(app.session.revision);
            d.warned = d.error.is_some();
        }
        Err(e) => refuse(d, app, e),
    }
}

fn run(app: &mut SolveApp, d: &mut ToolpathsPanel, command: &str, params: Value) {
    match app.run(command, params) {
        Ok(_) => {
            d.error = None;
            d.refused_at = None;
        }
        Err(e) => refuse(d, app, e),
    }
}

fn refuse(d: &mut ToolpathsPanel, app: &SolveApp, e: impl std::fmt::Display) {
    d.error = Some(e.to_string());
    d.warned = false;
    d.refused_at = Some(app.session.revision);
}

fn body(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ToolpathsPanel) {
    // A refusal belongs to the design it ran on: the design moving on takes it away.
    if d.refused_at.is_some_and(|rev| rev != app.session.revision) {
        d.error = None;
        d.refused_at = None;
    }
    // The selection is the pick's source: a toolpath picked in the view or in the Browser's row
    // lights the panel's row the same way a panel row click does, and nothing selected takes the
    // pick away.
    let selected = app.session.selection.iter().find_map(|s| match s {
        Sel::Toolpath { id } => Some(*id),
        _ => None,
    });
    if selected != d.picked {
        d.picked = selected;
    }
    refresh_estimates(d, app);
    let gate = Gate::new(app, &d.estimated);
    // The picked toolpath that is gone takes the pick away.
    if d.picked.is_some_and(|id| !gate.ids.contains(&id)) {
        d.picked = None;
    }
    let estimates: &[(u64, Option<f64>)] = d.estimates.as_ref().map_or(&[], |(_, _, e)| e);
    let rows = rows_of(app, estimates, &d.estimated, &d.find, d.filter);
    let (total_secs, any_estimate) = total_time(app, estimates);
    let t = Tokens::get();
    let gap = ui.spacing().item_spacing.y;
    let mut action = None;
    // Save as template names what it writes: the picked toolpath, or all of them.
    let picked_name =
        d.picked.and_then(|id| app.session.doc.routing.as_ref()?.job.toolpaths.iter().find(|tp| tp.id.0 == id).map(|tp| tp.name.clone()));
    toolbar(ui, d, &gate, picked_name.as_deref(), &mut action);
    let rows_top = ui.cursor().top();
    // The summary strip (a row of chips, so a button's height) and its separator keep their room
    // below the scroll; the refusal its own room below the strip, its real height however many
    // lines it wraps to at the panel's width. It takes half the panel at most, so a very long one
    // can't squeeze the rows out, and scrolls in that.
    let strip = SEPARATOR + ui.spacing().interact_size.y.max(t.control_height - t.space_4) + gap * 3.0;
    let available = ui.available_height().max(1.0);
    let says = d.error.as_ref().map_or(0.0, |e| SEPARATOR + crate::routing_shared::wrapped_height(ui, e) + gap * 3.0);
    let refused = says.min(available * 0.5);
    let mut events = RowEvents::default();
    let scroll = egui::ScrollArea::vertical()
        .id_salt("routing-toolpaths")
        .min_scrolled_height(0.0)
        .max_height((available - strip - refused).max(40.0))
        .show(ui, |ui| {
            if gate.ids.is_empty() {
                empty(ui, app, &mut action);
            } else {
                draw_rows(ui, d, &rows, gate.ids.len(), &mut events);
            }
        });
    // All the rows, not the room they have now: capped at that, the panel would never grow to show them.
    let mut natural = scroll.content_size.y + strip;
    ui.separator();
    if let Some(a) = summary(app, ui, &gate, total_secs, any_estimate)
        && action.is_none()
    {
        action = Some(a);
    }
    if let Some(e) = &d.error {
        ui.separator();
        egui::ScrollArea::vertical().id_salt("routing-toolpaths-says").min_scrolled_height(0.0).show(ui, |ui| {
            let r = ui.label(egui::RichText::new(e).color(if d.warned { t.warning } else { t.error }));
            solidcraft_ui_registry::publish_target("routing-panel:error", r.rect);
        });
        natural += refused;
    }
    // The row's own events: the pick, the Edit form, the row menu, the eye, the tick and the drag.
    if let Some(id) = events.click {
        d.picked = Some(id);
        // The pick is the selection's too: the overlay highlights the lines and the Browser lights
        // the row.
        crate::viewport::select(app, Some(Sel::Toolpath { id }), false, false);
    }
    if let Some(id) = events.edit {
        let _ = crate::dialogs_routing_2d::open_edit(app, id);
    }
    if let Some((at, id)) = events.menu {
        crate::context_menu::open_for(app, at, crate::context_menu::Target::Toolpath { id });
    }
    if let Some(id) = events.eye {
        crate::browser::toggle_toolpath_eye(app, id);
    }
    if let Some((id, on)) = events.tick {
        run(app, d, "routing.toolpath.enable", json!({"toolpath": id, "enabled": on}));
    }
    if let Some(id) = events.update {
        run(app, d, "routing.toolpath.update_tools", json!({"toolpath": id}));
    }
    if let Some((id, to)) = events.moved {
        run(app, d, "routing.toolpath.move", json!({"toolpath": id, "to": to}));
    }
    if let Some(action) = action {
        act(app, d, action);
    }
    crate::panel_runtime::report_content_extent(ui, rows_top, natural, false);
}

/// The toolbar: the find box and the All / Attention filter on top, then Regenerate All, the
/// New menu and Export. It is pinned above the scroll, so it never scrolls away.
fn toolbar(ui: &mut egui::Ui, d: &mut ToolpathsPanel, gate: &Gate, picked: Option<&str>, action: &mut Option<Action>) {
    // The find box and the filter: the wireframe's flex field beside a fixed control. The
    // horizontal wrapper bounds the row's height — a bare right-to-left scope as the body's direct
    // child would stretch to the body's full height, the way a centred horizontal layout fills the
    // space it is given — and inside it the right-to-left layout keeps the filter's natural width
    // at the row's right end with the find box filling what is left, so neither pushes the other
    // off the edge.
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            filter(ui, d, gate.attention);
            let (_, response) = ui_kit::text_field_reserving(ui, &mut d.find, tr!("routing_panel.find"), 0.0);
            solidcraft_ui_registry::publish_target("routing-panel:find", response.rect);
            if response.changed() {
                // Keep the text to what the field can hold, as the engine holds notes.
                d.find = d.find.chars().take(256).collect();
            }
        });
    });
    // The actions: the one filled button at the left, the two quiet ones at the row's right end,
    // as the wireframe has them.
    ui.horizontal(|ui| {
        let label = tr!("routing_panel.regenerate_all", count = &gate.stale.to_string());
        let (enabled, why) = can(&Action::RegenerateAll, gate);
        let style = if enabled { ui_kit::Button::Primary } else { ui_kit::Button::Enabled(false) };
        let regen = ui.push_id("regenerate-all", |ui| ui_kit::button(ui, &label, style)).inner;
        crate::panel_runtime::register_content_focus(ui.ctx(), &regen);
        let regen = match &why {
            Some(why) => regen.backing_on_disabled_hover_text(why),
            None => regen,
        };
        solidcraft_ui_registry::publish_target("routing-panel:regenerate_all", regen.rect);
        if enabled && regen.clicked() {
            *action = Some(Action::RegenerateAll);
        }
        // The two quiet ones at the row's right end: Export… rightmost, New ▾ beside it — the
        // right-to-left scope takes them in that order. The horizontal wrapper bounds the row's
        // height, as the row above's does.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (enabled, why) = can(&Action::Export, gate);
            let style = if enabled { ui_kit::Button::Ghost } else { ui_kit::Button::Enabled(false) };
            let export = ui.push_id("export", |ui| ui_kit::button(ui, tr!("routing_panel.export"), style)).inner;
            crate::panel_runtime::register_content_focus(ui.ctx(), &export);
            let export = match &why {
                Some(why) => export.backing_on_disabled_hover_text(why),
                None => export,
            };
            solidcraft_ui_registry::publish_target("routing-panel:export", export.rect);
            if enabled && export.clicked() {
                *action = Some(Action::Export);
            }
            new_menu(ui, action);
            templates_menu(ui, gate, picked, action);
        });
    });
}

/// The Templates menu: save toolpaths as a template file, and load one onto the shapes picked in
/// the view. An item that can't act now is greyed out with the reason on hover.
fn templates_menu(ui: &mut egui::Ui, gate: &Gate, picked: Option<&str>, action: &mut Option<Action>) {
    let save = match picked {
        Some(name) => tr!("routing_panel.save_template_one", name = name).to_string(),
        None => tr!("routing_panel.save_template_all").to_string(),
    };
    let response = ui_kit::button(ui, format!("{} ▾", tr!("routing_panel.templates")), ui_kit::Button::Ghost);
    solidcraft_ui_registry::publish_target("routing-panel:templates", response.rect);
    let popup =
        ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    popup.show(|ui| {
        ui.set_min_width(190.0);
        for (which, label, handle) in [
            (Action::SaveTemplate, save.as_str(), "routing-panel:templates:save"),
            (Action::LoadTemplate, tr!("routing_panel.load_template"), "routing-panel:templates:load"),
        ] {
            let (enabled, why) = can(&which, gate);
            let item = ui_kit::text_button(ui, label, enabled);
            let item = match &why {
                Some(why) => item.backing_on_disabled_hover_text(why),
                None => item,
            };
            solidcraft_ui_registry::publish_target(handle, item.rect);
            // Closed on a pick: a file picker follows, and the menu would stand open behind it.
            if enabled && item.clicked() {
                *action = Some(which);
                ui.close();
            }
        }
    });
}

/// The All / Attention filter: the kit's segmented control, the Attention segment carrying how
/// many toolpaths need attention in its label.
fn filter(ui: &mut egui::Ui, d: &mut ToolpathsPanel, attention: usize) {
    let all = tr!("routing_panel.filter_all");
    let counted = tr!("routing_panel.filter_attention_count", count = &attention.to_string());
    let plain = tr!("routing_panel.filter_attention");
    let labels = [all, if attention > 0 { counted.as_str() } else { plain }];
    let mut selected = d.filter.min(1);
    let targets = ["routing-panel:filter:all", "routing-panel:filter:attention"];
    // The filter keeps its natural width: a segmented control laid out to fill the row would take
    // the whole of it, and the find box beside it its left-over sliver — in a right-to-left row
    // the overflow even reaches past the panel's edge, taking the find box and the rows below it
    // out of reach of the pointer.
    ui_kit::segmented(ui, &mut selected, &labels, ui_kit::Segments { targets: &targets, intrinsic: true, ..Default::default() });
    d.filter = selected;
}

/// The New menu: the fourteen kinds in their dialog modules' groups — 2D, V-carve, 3D. A row
/// starts the kind's command, so its dialog opens on the engine's own defaults, exactly as a
/// ribbon button's does.
fn new_menu(ui: &mut egui::Ui, action: &mut Option<Action>) {
    let t = Tokens::get();
    let response = ui_kit::button(ui, format!("{} ▾", tr!("routing_panel.new")), ui_kit::Button::Ghost);
    solidcraft_ui_registry::publish_target("routing-panel:new", response.rect);
    let popup =
        ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    popup.show(|ui| {
        ui.set_min_width(190.0);
        let heading = |ui: &mut egui::Ui, text: &str| {
            ui.add_space(t.space_4);
            ui.label(egui::RichText::new(text).color(t.form_dim).size(t.font_small));
        };
        heading(ui, tr!("routing_panel.menu_2d"));
        for (cmd, label) in [
            ("routing.toolpath.profile", tr!("cmd.routing.toolpath.profile")),
            ("routing.toolpath.pocket", tr!("cmd.routing.toolpath.pocket")),
            ("routing.toolpath.straight_inlay", tr!("cmd.routing.toolpath.straight_inlay")),
            ("routing.toolpath.drill", tr!("cmd.routing.toolpath.drill")),
            ("routing.toolpath.drill_bank", tr!("cmd.routing.toolpath.drill_bank")),
            ("routing.toolpath.keyhole", tr!("cmd.routing.toolpath.keyhole")),
            ("routing.toolpath.drag_knife", tr!("cmd.routing.toolpath.drag_knife")),
            ("routing.toolpath.chamfer", tr!("cmd.routing.toolpath.chamfer")),
            ("routing.toolpath.rounding", tr!("cmd.routing.toolpath.rounding")),
            ("routing.toolpath.quick_engrave", tr!("cmd.routing.toolpath.quick_engrave")),
            ("routing.toolpath.fluting", tr!("cmd.routing.toolpath.fluting")),
            ("routing.toolpath.prism", tr!("cmd.routing.toolpath.prism")),
            ("routing.toolpath.thread_mill", tr!("cmd.routing.toolpath.thread_mill")),
            ("routing.toolpath.laser_profile", tr!("cmd.routing.toolpath.laser_profile")),
            ("routing.toolpath.laser_picture", tr!("cmd.routing.toolpath.laser_picture")),
            ("routing.toolpath.texture", tr!("cmd.routing.toolpath.texture")),
            ("routing.toolpath.moulding", tr!("cmd.routing.toolpath.moulding")),
            ("routing.toolpath.sketch_carve", tr!("cmd.routing.toolpath.sketch_carve")),
        ] {
            new_item(ui, cmd, label, action);
        }
        heading(ui, tr!("routing_panel.menu_vcarve"));
        for (cmd, label) in
            [("routing.toolpath.vcarve", tr!("cmd.routing.toolpath.vcarve")), ("routing.toolpath.inlay", tr!("cmd.routing.toolpath.inlay"))]
        {
            new_item(ui, cmd, label, action);
        }
        heading(ui, tr!("routing_panel.menu_3d"));
        for (cmd, label) in [
            ("routing.toolpath.roughing_3d", tr!("cmd.routing.toolpath.roughing_3d")),
            ("routing.toolpath.finishing_3d", tr!("cmd.routing.toolpath.finishing_3d")),
            ("routing.toolpath.photo_vcarve", tr!("cmd.routing.toolpath.photo_vcarve")),
        ] {
            new_item(ui, cmd, label, action);
        }
    });
}

/// One row of the New menu: the kind's translated command label. A pick closes the menu.
fn new_item(ui: &mut egui::Ui, cmd: &str, label: &str, action: &mut Option<Action>) {
    let response = ui_kit::text_button(ui, label, true);
    let handle = format!("routing-panel:new:{cmd}");
    solidcraft_ui_registry::publish_target(&handle, response.rect);
    if response.clicked() {
        *action = Some(Action::New(cmd.to_string()));
        ui.close();
    }
}

/// The summary strip pinned below the rows: the count, the total time and the attention count on
/// the left, the job's material and machine as chips on the right. Returns the action a chip
/// click asks for.
fn summary(app: &SolveApp, ui: &mut egui::Ui, gate: &Gate, total_secs: f64, any_estimate: bool) -> Option<Action> {
    let t = Tokens::get();
    let mut clicked = None;
    ui.horizontal(|ui| {
        let note = |ui: &mut egui::Ui, text: String| {
            ui.label(egui::RichText::new(text).color(t.form_dim).size(t.font_small));
        };
        let count = if gate.ids.len() == 1 {
            tr!("routing_panel.count_one", count = &gate.ids.len().to_string())
        } else {
            tr!("routing_panel.count_many", count = &gate.ids.len().to_string())
        };
        note(ui, count);
        if any_estimate {
            note(ui, "·".to_string());
            note(ui, tr!("routing_panel.total_time", time = &solidcraft_engine::feature_routing::duration_text(total_secs)));
        }
        if gate.attention > 0 {
            note(ui, "·".to_string());
            let attention = if gate.attention == 1 {
                tr!("routing_panel.attention_one", count = &gate.attention.to_string())
            } else {
                tr!("routing_panel.attention_many", count = &gate.attention.to_string())
            };
            note(ui, attention);
        }
        // The job's chips at the row's right end: the machine, then the material, then the label.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if chip(ui, "routing-panel:chip:machine", gate.machine.as_str(), tr!("routing.setup.machine_name")).clicked() {
                clicked = Some(Action::MachineSetup);
            }
            note(ui, "·".to_string());
            if let Some(pick) = crate::routing_material_pick::material_chip(ui, "routing-panel:chip:material", app, &gate.material) {
                clicked = Some(Action::Material(pick));
            }
            ui.label(egui::RichText::new(tr!("routing_panel.job")).color(t.form_dim).size(t.font_small));
        });
    });
    clicked
}

/// The visible rows, and the drag that moves them: each row is one widget — where a click lands
/// decides what it does (the grip starts the drag, the eye shows and hides its lines, the tick puts
/// it in the G-code or leaves it out, the row itself picks it).
#[derive(Default)]
struct RowEvents {
    /// The row clicked (the pick follows it).
    click: Option<u64>,
    /// The row double-clicked: the Edit form opens on it.
    edit: Option<u64>,
    /// A right-click: the row menu opens there.
    menu: Option<(egui::Pos2, u64)>,
    /// The eye was clicked: the toolpath's lines show or hide, as the Browser's eye does.
    eye: Option<u64>,
    /// The tick was clicked: the toolpath goes in the G-code or stays out of it.
    tick: Option<(u64, bool)>,
    /// The update button of a row whose tool changed was clicked: it takes the tool as it is now.
    update: Option<u64>,
    /// A drag ended on a new place: the row moves there in the cutting order.
    moved: Option<(u64, usize)>,
}

/// The room egui gives a separator line, shared with the Tool Library panel's own lines.
pub(crate) const SEPARATOR: f32 = 6.0;
const GRIP: u8 = 1;
const EYE: u8 = 2;
const UPDATE: u8 = 3;
const TICK: u8 = 4;

/// A design with no toolpaths: what to do next. Before the job is set up, that is the job.
fn empty(ui: &mut egui::Ui, app: &SolveApp, action: &mut Option<Action>) {
    let ready = app.session.doc.routing.as_ref().is_some_and(|r| r.setup.job.is_some());
    let text = if ready { tr!("routing_panel.empty") } else { tr!("routing_panel.empty_no_job") };
    let said = ui.label(egui::RichText::new(text).color(Tokens::get().form_dim));
    solidcraft_ui_registry::publish_target("routing-panel:empty", said.rect);
    if !ready {
        let setup = ui_kit::button(ui, tr!("cmd.routing.job_setup"), ui_kit::Button::Ghost);
        solidcraft_ui_registry::publish_target("routing-panel:job_setup", setup.rect);
        if setup.clicked() {
            *action = Some(Action::New("routing.job_setup".into()));
        }
    }
}

fn draw_rows(ui: &mut egui::Ui, d: &mut ToolpathsPanel, rows: &[RowData], total: usize, events: &mut RowEvents) {
    let t = Tokens::get();
    if rows.is_empty() {
        ui.label(egui::RichText::new(tr!("routing_panel.no_matches")).color(t.form_dim));
        return;
    }
    let height = t.font_body + t.font_small + t.space_12 + t.space_4;
    // The grip drags only while every toolpath is drawn: a filtered list hides rows, and a landing
    // point read against the hidden ones would put the dragged row past them. A filter that hides
    // nothing keeps the reorder.
    let drag_ok = rows.len() == total;
    // Every row's place and rect, for the drag's landing point once the rows are drawn.
    let mut record: Vec<(u64, usize, egui::Rect)> = Vec::with_capacity(rows.len());
    let mut stopped: Option<u64> = None;
    for row in rows {
        let picked = d.picked == Some(row.id);
        let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), height));
        let id = egui::Id::unique(("routing-toolpaths-row", row.id));
        let resp = ui.interact(rect, id, egui::Sense::click_and_drag());
        ui.advance_cursor_after_rect(rect);
        // The row is a button to the keyboard and the harness: its name is its accessible label.
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, row.name.clone()));
        // The row's own handle keeps the panel's own name (the Browser's rows carry their own),
        // and the drag's landing point is the row it passes over.
        solidcraft_ui_registry::publish_target(&format!("toolpath:{}", row.id), rect);
        // The grip at the row's left, the eye at its right end over the second line.
        let grip_r = egui::Rect::from_min_size(rect.left_top(), egui::vec2(t.space_16, rect.height()));
        let line1_cy = rect.top() + t.space_4 + t.font_body / 2.0;
        let line2_cy = rect.top() + t.space_4 + t.font_body + t.space_4 + t.font_small / 2.0;
        let eye_r = egui::Rect::from_center_size(
            egui::pos2(rect.right() - t.space_4 - t.space_8, line2_cy),
            egui::vec2(t.space_16 + t.space_4, t.font_small + t.space_8),
        );
        // The grip and the eye are the row's own targets: a press on the grip starts the drag, a
        // click on the eye shows or hides its lines, one on the tick puts it in the G-code or not.
        solidcraft_ui_registry::publish_target(&format!("routing-panel:grip:{}", row.id), grip_r);
        solidcraft_ui_registry::publish_target(&format!("routing-panel:eye:{}", row.id), eye_r);
        let tick_r = eye_r.translate(egui::vec2(-eye_r.width(), 0.0));
        solidcraft_ui_registry::publish_target(&format!("routing-panel:tick:{}", row.id), tick_r);
        // A changed tool's update button, just before the tick.
        let update_r = tick_r.translate(egui::vec2(-tick_r.width(), 0.0));
        let updates = row.tool_changed.is_some();
        if updates {
            solidcraft_ui_registry::publish_target(&format!("routing-panel:update:{}", row.id), update_r);
        }
        let at = |p: egui::Pos2| -> u8 {
            if updates && update_r.contains(p) {
                UPDATE
            } else if grip_r.contains(p) {
                if drag_ok { GRIP } else { 0 }
            } else if eye_r.contains(p) {
                EYE
            } else if tick_r.contains(p) {
                TICK
            } else {
                0
            }
        };
        let press_on = ui.input(|i| i.pointer.press_origin()).map_or(0, at);
        let click_on = resp.interact_pointer_pos().map_or(0, at);
        let hover_on = resp.hover_pos().map_or(0, at);
        if picked {
            ui.painter().rect_filled(rect, t.control_radius, t.selected_bg);
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, t.control_radius, t.hover);
        }
        // The grip: two columns of three dots, the drag's handle. It reads as off while a filter
        // hides rows, because a press on it then does nothing.
        let dragging = d.drag.as_ref().is_some_and(|(drag_id, _)| *drag_id == row.id);
        let grip_ink = if !drag_ok {
            // The off grip: the dim ink at the kit's disabled fade (the toggle's own, in
            // `actions.rs`) — a press on it doing nothing reads as the grip being off, not as it
            // being merely idle.
            t.text_dim.gamma_multiply(0.35)
        } else if resp.hovered() || dragging {
            t.text
        } else {
            t.text_dim
        };
        let centre = grip_r.center();
        for (dx, dy) in [(-2.0, -3.0), (2.0, -3.0), (-2.0, 0.0), (2.0, 0.0), (-2.0, 3.0), (2.0, 3.0)] {
            ui.painter().circle_filled(egui::pos2(centre.x + dx, centre.y + dy), 1.1, grip_ink);
        }
        // The kind's icon, the artwork of the command that makes it (the Browser's own mapping).
        let icon_rect =
            egui::Rect::from_center_size(egui::pos2(grip_r.right() + t.space_4 + t.space_8, line1_cy), egui::vec2(t.space_16, t.space_16));
        ui_kit::tint::icon(ui.painter(), icon_rect, row.icon, if row.enabled { 1.0 } else { 0.45 });
        // Line one: the name, then the estimate at the right.
        let ink = if picked {
            t.selected_ink
        } else if row.enabled {
            t.form_ink
        } else {
            t.form_dim
        };
        let dim = if picked { t.selected_ink } else { t.form_dim };
        let est = row.estimate.map_or_else(|| "—".to_string(), solidcraft_engine::feature_routing::duration_text);
        let mono = egui::FontId::monospace(t.font_small);
        let g_est = ui.painter().layout_no_wrap(est, mono.clone(), dim);
        let est_x = rect.right() - t.space_8 - g_est.size().x;
        ui.painter().galley(egui::pos2(est_x, line1_cy - g_est.size().y / 2.0), g_est, dim);
        let text_left = icon_rect.right() + t.space_8;
        let name = fit(ui, &row.name, est_x - t.space_12 - text_left, egui::FontId::proportional(t.font_body));
        let g_name = ui.painter().layout_no_wrap(name, egui::FontId::proportional(t.font_body), ink);
        ui.painter().galley(egui::pos2(text_left, line1_cy - g_name.size().y / 2.0), g_name, ink);
        // Line two: the state's badge, then the reason in plain sight — the lost source's word,
        // or the turned-off note, or the state and the tool it cuts with.
        let badge = crate::browser::toolpath_badge(row.state);
        let size = t.font_small + 2.0;
        let centre = egui::pos2(icon_rect.left() + size / 2.0, line2_cy);
        if badge.outlined {
            ui.painter().circle_stroke(centre, size / 2.0 - 1.0, egui::Stroke::new(1.5, t.text_dim));
        } else {
            ui.painter().circle_filled(centre, size / 2.0, badge.fill);
            if !badge.glyph.is_empty() {
                ui_kit::icons::paint_ink(
                    ui.painter(),
                    egui::Rect::from_center_size(centre, egui::vec2(size * 0.66, size * 0.66)),
                    badge.glyph,
                    badge.ink,
                );
            }
        }
        let text2 = if !row.enabled {
            format!("{} · {}", tr!("routing_panel.turned_off"), row.kind_word)
        } else if let Some(why) = &row.why {
            why.clone()
        } else if let Some((name, Some(why))) = &row.merged {
            format!("{}: {why}", tr!("routing_panel.merged_in", name = name))
        } else if let Some(how) = &row.tool_changed {
            format!("{}: {how}", tr!("routing_panel.tool_changed"))
        } else if let Some(c) = row.checks.iter().find(|c| c.serious && !row.no_cutting) {
            c.text.clone()
        } else {
            let state = crate::browser::toolpath_word(row.state);
            let merged = row.merged.as_ref().map(|(name, _)| format!(" · {}", tr!("routing_panel.merged_in", name = name))).unwrap_or_default();
            match &row.cutting {
                Some(none) if row.no_cutting => none.clone(),
                Some(like) => format!("{state} · {}{merged} · {like}", row.tool),
                None => format!("{state} · {}{merged}", row.tool),
            }
        };
        let ink2 = if picked {
            t.selected_ink
        } else if row.enabled
            && (row.why.is_some()
                || row.merged.as_ref().is_some_and(|(_, why)| why.is_some())
                || row.no_cutting
                || updates
                || row.checks.iter().any(|c| c.serious))
        {
            t.warning
        } else {
            t.form_dim
        };
        let text2_left = centre.x + size / 2.0 + t.space_8;
        let text2 =
            fit(ui, &text2, if updates { update_r.left() } else { tick_r.left() } - t.space_8 - text2_left, egui::FontId::proportional(t.font_small));
        let g_text2 = ui.painter().layout_no_wrap(text2, egui::FontId::proportional(t.font_small), ink2);
        ui.painter().galley(egui::pos2(text2_left, line2_cy - g_text2.size().y / 2.0), g_text2, ink2);
        // The eye: whether the view shows the toolpath's lines, the Browser tree's own glyphs. The
        // tick: whether it goes in the G-code. Their tips name what the click does.
        let eye_size = t.space_12 + t.space_3;
        let eye_r2 = egui::Rect::from_center_size(eye_r.center(), egui::vec2(eye_size, eye_size));
        ui_kit::icons::paint_icon(
            ui.painter(),
            eye_r2,
            if row.shown { "eye" } else { "suppress" },
            if row.shown && !resp.hovered() { 0.55 } else { 0.85 },
        );
        ui_kit::row_check(ui, tick_r.center(), row.enabled, hover_on == TICK);
        if updates {
            let at = egui::Rect::from_center_size(update_r.center(), egui::vec2(eye_size, eye_size));
            ui_kit::icons::paint_icon(ui.painter(), at, "update", if hover_on == UPDATE { 1.0 } else { 0.85 });
        }
        // The tip takes the response by value and gives it back. Over the row it is all that its
        // checks say: the line has room for the start of one.
        let resp = if hover_on == EYE {
            resp.backing_on_hover_text(if row.shown { tr!("routing_panel.hide") } else { tr!("routing_panel.show") })
        } else if hover_on == TICK {
            resp.backing_on_hover_text(if row.enabled { tr!("routing_panel.leave_out") } else { tr!("routing_panel.include") })
        } else if hover_on == UPDATE {
            resp.backing_on_hover_text(tr!("routing_panel.update_tool"))
        } else if hover_on == 0 && (updates || !row.checks.is_empty()) {
            let all: Vec<&str> = row.tool_changed.iter().map(String::as_str).chain(row.checks.iter().map(|c| c.text.as_str())).collect();
            resp.backing_on_hover_text(all.join("\n"))
        } else {
            resp
        };
        record.push((row.id, row.pos, rect));
        // The interactions.
        if resp.drag_started() && press_on == GRIP {
            d.drag = Some((row.id, row.pos));
        }
        if resp.drag_stopped() && d.drag.as_ref().is_some_and(|(drag_id, _)| *drag_id == row.id) {
            stopped = Some(row.id);
        }
        if resp.clicked() && !resp.drag_stopped() && !resp.dragged() && click_on == 0 {
            events.click = Some(row.id);
        }
        if resp.double_clicked() && !resp.drag_stopped() && click_on == 0 {
            events.edit = Some(row.id);
        }
        if resp.clicked() && !resp.drag_stopped() && click_on == EYE {
            events.eye = Some(row.id);
        }
        if resp.clicked() && !resp.drag_stopped() && click_on == TICK {
            events.tick = Some((row.id, !row.enabled));
        }
        if resp.clicked() && !resp.drag_stopped() && click_on == UPDATE {
            events.update = Some(row.id);
        }
        if resp.secondary_clicked() {
            let at = resp.interact_pointer_pos().unwrap_or(rect.center());
            events.menu = Some((at, row.id));
        }
        if picked || resp.has_focus() {
            crate::panel_runtime::register_content_focus(ui.ctx(), &resp);
        }
    }
    // A drag under way: where it would land, drawn as a line between the rows; where it stops,
    // the row moves there in the cutting order.
    if let Some((drag_id, from)) = d.drag {
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let excl: Vec<&(u64, usize, egui::Rect)> = record.iter().filter(|(id, _, _)| *id != drag_id).collect();
        let last = total.saturating_sub(1);
        let mut to = from;
        let mut line_y: Option<f32> = None;
        if let Some(pointer) = pointer {
            for (i, (_, jpos, r)) in excl.iter().enumerate() {
                if pointer.y < r.center().y {
                    // The drop lands above this row's middle: the row goes before it.
                    to = if *jpos > from { jpos - 1 } else { *jpos };
                    line_y = Some(r.top());
                    break;
                }
                if pointer.y < r.bottom() {
                    // The drop lands in this row's lower half: the row goes after it, before the
                    // next one — or at the list's end when it is the last.
                    to = match excl.get(i + 1) {
                        Some((_, npos, _)) => {
                            if *npos > from {
                                npos - 1
                            } else {
                                *npos
                            }
                        }
                        None => (*jpos + 1).min(last),
                    };
                    line_y = Some(r.bottom());
                    break;
                }
            }
            if line_y.is_none()
                && let Some((_, jpos, r)) = excl.last()
            {
                // Below every row: after the last.
                to = (*jpos + 1).min(last);
                line_y = Some(r.bottom());
            }
        }
        if let (Some(y), Some((_, _, r))) = (line_y, record.first()) {
            ui.painter().line_segment([egui::pos2(r.left() + t.space_8, y), egui::pos2(r.right() - t.space_8, y)], egui::Stroke::new(2.0, t.accent));
        }
        if stopped == Some(drag_id) {
            d.drag = None;
            if to != from {
                events.moved = Some((drag_id, to));
            }
        }
    }
}

/// The kind's command label, for the turned-off row's second line: the same translated word the
/// New menu and the row menu carry.
fn kind_word(kind: &Kind) -> &'static str {
    match kind {
        Kind::Profile(_) => tr!("cmd.routing.toolpath.profile"),
        Kind::Pocket(_) => tr!("cmd.routing.toolpath.pocket"),
        Kind::Drill(_) => tr!("cmd.routing.toolpath.drill"),
        Kind::DrillBank(_) => tr!("cmd.routing.toolpath.drill_bank"),
        Kind::Rounding(_) => tr!("cmd.routing.toolpath.rounding"),
        Kind::KeyholeSlot(_) => tr!("cmd.routing.toolpath.keyhole"),
        Kind::DragKnife(_) => tr!("cmd.routing.toolpath.drag_knife"),
        Kind::Chamfer(_) => tr!("cmd.routing.toolpath.chamfer"),
        Kind::Vcarve { .. } => tr!("cmd.routing.toolpath.vcarve"),
        Kind::Inlay { .. } => tr!("cmd.routing.toolpath.inlay"),
        Kind::StraightInlay { .. } => tr!("cmd.routing.toolpath.straight_inlay"),
        Kind::QuickEngrave(_) => tr!("cmd.routing.toolpath.quick_engrave"),
        Kind::Fluting(_) => tr!("cmd.routing.toolpath.fluting"),
        Kind::Prism(_) => tr!("cmd.routing.toolpath.prism"),
        Kind::ThreadMill(_) => tr!("cmd.routing.toolpath.thread_mill"),
        Kind::Roughing3d(_) => tr!("cmd.routing.toolpath.roughing_3d"),
        Kind::Finishing3d(_) => tr!("cmd.routing.toolpath.finishing_3d"),
        Kind::PhotoVcarve(_) => tr!("cmd.routing.toolpath.photo_vcarve"),
        Kind::LaserProfile(_) => tr!("cmd.routing.toolpath.laser_profile"),
        Kind::LaserPicture(_) => tr!("cmd.routing.toolpath.laser_picture"),
        Kind::Texture(_) => tr!("cmd.routing.toolpath.texture"),
        Kind::Moulding(_) => tr!("cmd.routing.toolpath.moulding"),
        Kind::SketchCarve(_) => tr!("cmd.routing.toolpath.sketch_carve"),
    }
}

/// One row's data, collected before the rows are drawn so the design's borrow does not outlive
/// the pick and the Edit open below.
struct RowData {
    id: u64,
    /// The row's place in the cutting order: the full job's, not the filtered list's — a drag's
    /// landing point is read against it.
    pos: usize,
    name: String,
    tool: String,
    /// The kind's icon: the artwork of the command that makes it.
    icon: &'static str,
    /// The kind's command label, for the turned-off row.
    kind_word: &'static str,
    estimate: Option<f64>,
    state: RowStatus,
    why: Option<String>,
    /// What the row says about its tools' cutting data for the job's material, when it is not the
    /// material's own.
    cutting: Option<String>,
    /// A tool has no cutting data for the material: the export refuses the toolpath.
    no_cutting: bool,
    /// A tool whose shape in the design changed since the toolpath was made, with both sizes.
    tool_changed: Option<String>,
    /// The name of what it is merged in, and why that cannot be cut in one go as it is now.
    merged: Option<(String, Option<String>)>,
    /// What the export will say about the toolpath, from its result while that is up to date.
    checks: Vec<Check>,
    enabled: bool,
    /// Its lines show in the view: the Browser's eye.
    shown: bool,
}

/// Whether the toolpath's row asks for attention: its sources do, a tool has no cutting data or
/// has changed, or what it cuts has a serious warning.
fn needs_attention(
    statuses: &[crate::routing_overlay::ToolpathStatus],
    routing: &RoutingJob,
    tp: &ToolpathDef,
    worked: &HashMap<u64, Estimated>,
) -> bool {
    let state = statuses.iter().find(|s| s.id == tp.id.0).map(|s| s.state);
    state == Some(RowStatus::NeedsAttention)
        || cutting_note(routing, tp).1
        || routing.tools.changed_tool(tp, &routing.setup).is_some()
        || routing.job.merge_of(tp.id).is_some_and(|m| broken_merge(&routing.job, m).is_some())
        || checks_of(state, tp, worked).iter().any(|c| c.serious)
}

/// The checks of the toolpath's result; none while that is not of the design as it is now.
fn checks_of<'a>(state: Option<RowStatus>, tp: &ToolpathDef, worked: &'a HashMap<u64, Estimated>) -> &'a [Check] {
    worked.get(&tp.id.0).filter(|_| state == Some(RowStatus::UpToDate)).map_or(&[], |e| &e.checks)
}

/// Why a merge cannot be cut in one go as its toolpaths are now: the export refuses it.
fn broken_merge(job: &Job, merge: &Merge) -> Option<String> {
    let of_it: Vec<&ToolpathDef> = job.toolpaths.iter().filter(|t| t.enabled && merge.toolpaths.contains(&t.id)).collect();
    cannot_merge(&of_it)
}

/// What a toolpath's row says about its tools' cutting data, and whether a tool has none.
fn cutting_note(routing: &RoutingJob, tp: &ToolpathDef) -> (Option<String>, bool) {
    let material = routing.setup.material_name.as_deref().unwrap_or_default();
    let mut like = None;
    for tool in tp.kind.tools() {
        match routing.tools.feeds_for_job(&mut tool.clone(), &routing.setup) {
            CuttingFit::Own => {}
            CuttingFit::Missing => return (Some(tr!("routing_panel.no_cutting_for", material = material, tool = &tool.name())), true),
            CuttingFit::Like(other) => like = Some(tr!("routing_tools_panel.cuts_like", material = material, like = &other)),
        }
    }
    (like, false)
}

fn rows_of(app: &SolveApp, estimates: &[(u64, Option<f64>)], worked: &HashMap<u64, Estimated>, find: &str, filter: usize) -> Vec<RowData> {
    let Some(routing) = app.session.doc.routing.as_ref() else { return Vec::new() };
    let statuses = crate::routing_overlay::statuses(app);
    let find = find.to_lowercase();
    routing
        .job
        .toolpaths
        .iter()
        .enumerate()
        .filter(|(_, tp)| find.is_empty() || tp.name.to_lowercase().contains(&find))
        .filter(|(_, tp)| filter != 1 || needs_attention(&statuses, routing, tp, worked))
        .map(|(pos, tp)| {
            let status = statuses.iter().find(|s| s.id == tp.id.0);
            let (cutting, no_cutting) = cutting_note(routing, tp);
            RowData {
                cutting,
                no_cutting,
                tool_changed: routing.tools.changed_tool(tp, &routing.setup),
                merged: routing.job.merge_of(tp.id).map(|m| (m.name.clone(), broken_merge(&routing.job, m))),
                checks: checks_of(status.map(|s| s.state), tp, worked).to_vec(),
                id: tp.id.0,
                pos,
                name: tp.name.clone(),
                tool: tp.kind.tool().name().to_string(),
                icon: crate::browser::toolpath_icon(&tp.kind),
                kind_word: kind_word(&tp.kind),
                estimate: estimates.iter().find(|(id, _)| *id == tp.id.0).and_then(|(_, e)| *e),
                state: status.map_or(RowStatus::NeverComputed, |s| s.state),
                why: status.and_then(|s| s.why.clone()),
                enabled: tp.enabled,
                shown: !app.toolpath_eye.contains(&tp.id.0),
            }
        })
        .collect()
}

/// The time of the toolpaths that go in the G-code, and whether any of them has one.
fn total_time(app: &SolveApp, estimates: &[(u64, Option<f64>)]) -> (f64, bool) {
    let written = |id: u64| app.session.doc.routing.as_ref().is_some_and(|r| r.job.toolpaths.iter().any(|t| t.id.0 == id && t.enabled));
    let mut known = estimates.iter().filter(|(id, _)| written(*id)).filter_map(|(_, s)| *s).peekable();
    let any = known.peek().is_some();
    (known.sum(), any)
}

/// One toolpath's estimate, and what it was worked out from.
struct Estimated {
    ops: std::sync::Arc<Vec<Op>>,
    setup: Setup,
    fed: Vec<Tool>,
    seconds: Option<f64>,
    /// The job with the material's box worked out, and what the export says of the toolpath on it.
    placed: Setup,
    checks: Vec<Check>,
}

/// Each operation's tool at the job's feeds: the export's own step.
fn fed_tools(setup: &Setup, tools: &ToolSnapshot, ops: &[Op]) -> Vec<Tool> {
    ops.iter()
        .map(|op| {
            let mut tool = op.tool.clone();
            tools.feeds_for_job(&mut tool, setup);
            tool
        })
        .collect()
}

/// `ops` as the exporter takes them: each with its tool at the job's feeds (`fed`).
fn at_feeds(ops: &[Op], fed: &[Tool]) -> Vec<Op> {
    ops.iter().zip(fed).map(|(op, tool)| Op { tool: tool.clone(), ..op.clone() }).collect()
}

/// The seconds `ops` ([`at_feeds`]) take as the exporter would write them: [`estimate_ops`] over the program the writer would produce.
fn estimate(setup: &Setup, ops: &[Op]) -> Option<f64> {
    solidcraft_engine::feature_routing::estimate_ops(ops, setup).ok().map(|e| e.seconds)
}

/// The estimates, recomputed only when the design revision or the session's computation count
/// changed: a kept result's estimate costs writing its program, so it is written once per change.
fn refresh_estimates(d: &mut ToolpathsPanel, app: &SolveApp) {
    let key = (app.session.revision, app.session.routing_paths.computations());
    if d.estimates.as_ref().is_some_and(|(rev, computations, _)| (*rev, *computations) == key) {
        return;
    }
    let mut out: Vec<(u64, Option<f64>)> = Vec::new();
    let mut kept = HashMap::new();
    if let Some(routing) = app.session.doc.routing.as_ref() {
        let (session, canvases) = (&app.session, &app.session.doc.canvases);
        let placed = shown_setup(&session.model.state(), canvases, &routing.setup, &routing.job, &session.hidden_body_names());
        for tp in &routing.job.toolpaths {
            let Some(ops) = tp.inputs.as_ref().and_then(|inputs| app.session.routing_paths.get(tp.id, inputs)) else {
                out.push((tp.id.0, None));
                continue;
            };
            let fed = fed_tools(&routing.setup, &routing.tools, &ops);
            let last = d.estimated.remove(&tp.id.0).filter(|e| std::sync::Arc::ptr_eq(&e.ops, &ops) && e.setup == routing.setup && e.fed == fed);
            let entry = match last {
                Some(e) if e.placed == placed => e,
                // Only the material's box moved: the time is the same, the checks may not be.
                Some(e) => {
                    let checks = toolpath_checks(&at_feeds(&ops, &fed), &placed);
                    Estimated { placed: placed.clone(), checks, ..e }
                }
                None => {
                    #[cfg(test)]
                    {
                        d.worked_out += 1;
                    }
                    let cut = at_feeds(&ops, &fed);
                    let (seconds, checks) = (estimate(&routing.setup, &cut), toolpath_checks(&cut, &placed));
                    Estimated { ops, setup: routing.setup.clone(), fed, seconds, placed: placed.clone(), checks }
                }
            };
            out.push((tp.id.0, entry.seconds));
            kept.insert(tp.id.0, entry);
        }
    }
    d.estimated = kept;
    d.estimates = Some((key.0, key.1, out));
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::scenario::Harness;

    /// A design ready to cut: a job setup, a tool, and a rectangular sketch to cut.
    fn routed() -> (Harness, u64) {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Bit", "kind": "end_mill", "diameter": 6.35})).unwrap();
        let sketch = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Part"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.rectangle.two_point", &json!({"p0": [10, 10], "p1": [50, 20]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        (h, sketch)
    }

    fn make_profile(h: &mut Harness, sketch: u64, name: &str, depth: f64) -> u64 {
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made =
            h.app.session.execute("routing.toolpath.profile", &json!({"tool": "Bit", "name": name, "sources": sources, "depth": depth})).unwrap();
        made["toolpath"]["id"].as_u64().unwrap()
    }

    fn open_panel(h: &mut Harness) {
        h.call("ui.resize", json!({"width": 1280, "height": 800}));
        h.step(&json!({"start": "routing.list"})).unwrap();
        h.frames(4);
        h.app
            .run_panel_command(
                "panel.resize",
                &json!({"target": {"type": "instance", "id": "toolpaths"}, "size": {"width": 470, "height": 520}, "thickness_only": true}),
            )
            .unwrap();
        h.frames(4);
    }

    /// Like the Tool Library, the panel kept to the room it opened with.
    #[test]
    fn with_many_toolpaths_the_panel_opens_tall() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Only", 3.0);
        let few = crate::routing_shared::opened_height(&mut h, "routing.list", "toolpaths");
        let add = |h: &mut Harness, sketch| {
            for i in 0..20 {
                make_profile(h, sketch, &format!("Cut {i}"), 3.0);
            }
        };
        add(&mut h, sketch);
        h.frames(8);
        let grown = crate::routing_shared::panel_height(&h, "toolpaths");
        let (mut h, sketch) = routed();
        add(&mut h, sketch);
        let many = crate::routing_shared::opened_height(&mut h, "routing.list", "toolpaths");
        // The window leaves a right-hand panel about 373.
        assert!(many > 350.0, "{many} with 20 toolpaths, {few} with one");
        assert!(few < many, "one toolpath takes only the room it needs: {few}");
        assert!(grown > 350.0, "{grown} once 20 toolpaths are added to the open panel's one, {few} before");
    }

    /// The summary strip under the rows is whole, whether the panel has room to spare or not: its
    /// room was a line of small text's, and the panel's edge cut its chips.
    #[test]
    fn the_summary_strip_is_never_cut_off() {
        for count in [1, 20] {
            let (mut h, sketch) = routed();
            for i in 0..count {
                make_profile(&mut h, sketch, &format!("Cut {i}"), 3.0);
            }
            crate::routing_shared::opened_height(&mut h, "routing.list", "toolpaths");
            let frame = h.app.universal_panel_frame().unwrap();
            let section = frame.layout.sections.iter().find(|s| s.instance.0 == "toolpaths").unwrap();
            let panel = crate::panel_runtime::egui_rect(section.outer);
            let chip = solidcraft_ui_registry::rect_of("routing-panel:chip:machine").unwrap();
            assert!(chip.bottom() <= panel.bottom(), "{count} toolpaths: the strip ends at {}, the panel at {}", chip.bottom(), panel.bottom());
        }
    }

    /// A refusal under the rows is whole however many lines it wraps to, with more toolpaths than
    /// fit, and the strip above it too: its room was one line's, and the panel's edge cut the rest.
    /// One too long for the panel leaves the rows half of it.
    #[test]
    fn a_wrapped_refusal_is_whole_with_more_toolpaths_than_fit() {
        let (mut h, sketch) = routed();
        for i in 0..20 {
            make_profile(&mut h, sketch, &format!("Cut {i}"), 3.0);
        }
        open_panel(&mut h);
        let line = "Cut 3 can't be cut: the sketch it follows was deleted, so pick what it cuts again in its form, then regenerate it";
        for times in [1, 2, 40] {
            let text = vec![line; times].join(". ");
            let mut d = h.app.routing_panel.take().expect("the panel is open");
            super::refuse(&mut d, &h.app, &text);
            h.app.routing_panel = Some(d);
            h.frames(4);
            let frame = h.app.universal_panel_frame().unwrap();
            let section = frame.layout.sections.iter().find(|s| s.instance.0 == "toolpaths").unwrap();
            let panel = crate::panel_runtime::egui_rect(section.outer);
            let chip = solidcraft_ui_registry::rect_of("routing-panel:chip:machine").unwrap();
            assert!(chip.bottom() <= panel.bottom(), "{times}: the strip ends at {}, the panel at {}", chip.bottom(), panel.bottom());
            let error = solidcraft_ui_registry::rect_of("routing-panel:error").expect("the refusal's line is published");
            if times < 40 {
                assert!(error.height() > 20.0, "{times}: it wraps: {}", error.height());
                assert!(error.bottom() <= panel.bottom(), "{times}: it ends at {}, the panel at {}", error.bottom(), panel.bottom());
            } else {
                assert!(error.top() > panel.center().y - 60.0, "the rows keep their half: it starts at {}, {panel:?}", error.top());
            }
        }
    }

    fn names(h: &mut Harness) -> Vec<String> {
        h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tp| tp["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn the_panel_lists_rows_with_state_tool_and_estimate() {
        let (mut h, sketch) = routed();
        let outside = make_profile(&mut h, sketch, "Outside", 4.0);
        make_profile(&mut h, sketch, "Inside", 2.0);
        open_panel(&mut h);
        h.frames(2);
        assert!(h.app.routing_panel.is_some(), "ui.start of routing.list opens the panel");
        assert!(h.widget("Outside").is_some() && h.widget("Inside").is_some(), "both rows are listed");
        // The summary strip counts the job's toolpaths.
        assert!(h.widget("2 toolpaths").is_some(), "the strip counts them: {:?}", h.widgets("2 toolpaths"));
        let kept = |h: &Harness| {
            h.app.routing_panel.as_ref().and_then(|d| d.estimates.as_ref()).map_or(0, |(_, _, e)| e.iter().filter(|(_, s)| s.is_some()).count())
        };
        assert_eq!(kept(&h), 0, "nothing is kept yet, so no row has an estimate");
        // Computing one keeps its result, and the panel estimates it.
        h.app.session.execute("routing.toolpath.regenerate", &json!({"toolpath": outside, "wait": true})).unwrap();
        h.frames(4);
        assert_eq!(kept(&h), 1, "the computed toolpath's estimate is kept: {:?}", h.app.routing_panel.as_ref().unwrap().estimates);
        // The rows carry the estimates the panel keeps, so the check reads the kept cache.
        let estimates: &[(u64, Option<f64>)] = h.app.routing_panel.as_ref().and_then(|d| d.estimates.as_ref()).map_or(&[], |(_, _, e)| e);
        let rows = super::rows_of(&h.app, estimates, &Default::default(), "", 0);
        let outside = rows.iter().find(|r| r.name == "Outside").unwrap();
        assert!(matches!(outside.state, super::super::routing_overlay::RowStatus::UpToDate), "the computed row's state");
        assert!(outside.estimate.is_some(), "the computed row carries its estimate");
        assert!(rows.iter().all(|r| r.enabled), "the job's toolpaths are on");
    }

    /// An estimate writes the toolpath's program, so it is worked out once per kept result — an
    /// edit elsewhere in the design reuses it — and again when the result, the setup or a tool's
    /// feeds change.
    #[test]
    fn an_estimate_is_worked_out_once_per_kept_result() {
        let (mut h, sketch) = routed();
        let id = make_profile(&mut h, sketch, "Outside", 4.0);
        h.app.session.execute("routing.toolpath.regenerate", &json!({"wait": true})).unwrap();
        open_panel(&mut h);
        h.frames(2);
        let worked = |h: &Harness| h.app.routing_panel.as_ref().map_or(0, |d| d.worked_out);
        let first = worked(&h);
        assert_eq!(first, 1, "one estimate for the one kept result");
        h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Elsewhere"})).unwrap();
        h.app.session.execute("sketch.circle.center", &json!({"center": [80, 40], "radius": 3})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        h.frames(2);
        assert_eq!(worked(&h), first, "an edit elsewhere reuses the estimate");
        h.app.session.execute("routing.toolpath.profile", &json!({"id": id, "depth": 2.0})).unwrap();
        h.app.session.execute("routing.toolpath.regenerate", &json!({"wait": true})).unwrap();
        h.frames(2);
        assert_eq!(worked(&h), first + 1, "a new result is estimated anew");
    }

    /// A cut 25 mm deep in 18 mm of material says so on its row, and is there under Attention; made
    /// 4 mm deep, it is not. A tool given another size since says "Tool changed", and the row's
    /// button takes it.
    #[test]
    fn a_row_says_what_the_export_would_and_that_its_tool_changed() {
        let (mut h, sketch) = routed();
        let id = make_profile(&mut h, sketch, "Outside", 25.0);
        h.app.session.execute("routing.toolpath.regenerate", &json!({"wait": true})).unwrap();
        open_panel(&mut h);
        h.frames(2);
        let row = |h: &Harness, filter: usize| {
            let d = h.app.routing_panel.as_ref().unwrap();
            super::rows_of(&h.app, &[], &d.estimated, "", filter).into_iter().next()
        };
        let deep = row(&h, 1).expect("under Attention");
        assert!(deep.checks.iter().any(|c| c.serious && c.text.contains("7.00 mm into the bed")), "{:?}", deep.checks);
        h.app.session.execute("routing.toolpath.profile", &json!({"id": id, "depth": 4.0})).unwrap();
        h.frames(2);
        assert!(row(&h, 1).is_none(), "the last result's checks are not the design's now");
        h.app.session.execute("routing.toolpath.regenerate", &json!({"wait": true})).unwrap();
        h.frames(2);
        assert!(row(&h, 1).is_none() && row(&h, 0).unwrap().checks.is_empty());

        let button = format!("routing-panel:update:{id}");
        assert!(crate::scenario::handle_at(&button).is_none());
        h.app.session.execute("routing.tool.edit", &json!({"tool": "Bit", "diameter": 3.0})).unwrap();
        h.frames(3);
        let changed = row(&h, 1).expect("under Attention").tool_changed;
        assert_eq!(changed.as_deref(), Some("Bit was 6.35 mm in diameter and is now 3 mm"));
        h.step(&json!({"click": {"handle": button}})).unwrap();
        h.frames(3);
        assert!(row(&h, 0).unwrap().tool_changed.is_none());
        assert!((h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0].kind.tool().diameter - 3.0).abs() < 1e-9);
    }

    #[test]
    fn the_find_box_hides_the_rows_that_do_not_match() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Outside", 4.0);
        make_profile(&mut h, sketch, "Inside", 2.0);
        open_panel(&mut h);
        h.frames(2);
        h.step(&json!({"click": {"handle": "routing-panel:find"}})).unwrap();
        h.step(&json!({"text": "inside"})).unwrap();
        h.frames(2);
        assert!(h.widget("Inside").is_some(), "the find box keeps the matching row");
        assert!(h.widget("Outside").is_none(), "and hides the other");
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"key": "Backspace"})).unwrap();
        h.frames(2);
        assert!(h.widget("Outside").is_some() && h.widget("Inside").is_some(), "clearing the box brings both back");
    }

    /// The Attention filter keeps only the rows that need attention: a healthy design has none,
    /// so the filter shows the placeholder — and the gate counts what the strip and the segment
    /// carry.
    #[test]
    fn the_attention_filter_keeps_only_the_rows_that_need_it() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Outside", 4.0);
        make_profile(&mut h, sketch, "Inside", 2.0);
        let gate = super::Gate::new(&h.app, &Default::default());
        assert_eq!(gate.attention, 0, "a healthy design needs no attention");
        assert_eq!(gate.stale, 2, "both are never computed");
        assert!(super::rows_of(&h.app, &[], &Default::default(), "", 0).len() == 2, "every row shows without the filter");
        assert!(super::rows_of(&h.app, &[], &Default::default(), "", 1).is_empty(), "the filter keeps none when none needs attention");
        open_panel(&mut h);
        h.frames(2);
        h.app.routing_panel.as_mut().unwrap().filter = 1;
        h.frames(2);
        assert!(h.widget("No toolpaths match the filters").is_some(), "the filtered-out list says so");
        // A find that matches nothing says the same.
        h.app.routing_panel.as_mut().unwrap().filter = 0;
        h.app.routing_panel.as_mut().unwrap().find = "zzz".to_string();
        h.frames(2);
        assert!(h.widget("No toolpaths match the filters").is_some(), "the find box's empty list says so");
    }

    #[test]
    fn the_tick_leaves_a_toolpath_out_of_the_g_code_and_puts_it_back() {
        let (mut h, sketch) = routed();
        let id = make_profile(&mut h, sketch, "Outside", 4.0);
        open_panel(&mut h);
        h.frames(2);
        let enabled = |h: &mut Harness| h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"][0]["enabled"].as_bool().unwrap();
        let undo = h.app.session.undo.len();
        h.step(&json!({"click": {"handle": format!("routing-panel:tick:{id}")}})).unwrap();
        h.frames(2);
        assert!(!enabled(&mut h), "the tick leaves the toolpath out");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        let rows = super::rows_of(&h.app, &[], &Default::default(), "", 0);
        assert!(!rows[0].enabled, "the row carries the state");
        h.step(&json!({"click": {"handle": format!("routing-panel:tick:{id}")}})).unwrap();
        h.frames(2);
        assert!(enabled(&mut h), "and on again");
        assert_eq!(h.app.session.undo.len(), undo + 2, "one undo step each way");
    }

    /// The eye is the view's: the Browser's own, no undo step, and the G-code keeps the toolpath.
    #[test]
    fn the_eye_hides_the_lines_only() {
        let (mut h, sketch) = routed();
        let id = make_profile(&mut h, sketch, "Outside", 4.0);
        open_panel(&mut h);
        h.frames(2);
        let undo = h.app.session.undo.len();
        for hidden in [true, false] {
            h.step(&json!({"click": {"handle": format!("routing-panel:eye:{id}")}})).unwrap();
            h.frames(2);
            assert_eq!(h.app.toolpath_eye.contains(&id), hidden);
            let rows = super::rows_of(&h.app, &[], &Default::default(), "", 0);
            assert_eq!((rows[0].shown, rows[0].enabled), (!hidden, true));
        }
        assert_eq!(h.app.session.undo.len(), undo, "a view choice is no undo step");
    }

    /// The ribbon lights the button of the kind whose form is open, whatever ran last.
    #[test]
    fn the_ribbon_lights_the_form_opened_from_a_row() {
        let (mut h, sketch) = routed();
        let id = make_profile(&mut h, sketch, "Outside", 4.0);
        h.app.last_command = Some(("routing.toolpath.pocket".into(), "Pocket".into()));
        assert!(crate::dialogs_routing_2d::open_edit(&mut h.app, id));
        let lit = |id: &str| crate::toolbar::shows_pressed(&h.app, id);
        assert!(lit("routing.toolpath.profile") && !lit("routing.toolpath.pocket"));
    }

    /// The total is the G-code's: a toolpath left out adds nothing to it.
    #[test]
    fn the_total_time_leaves_out_what_is_not_written() {
        let (mut h, sketch) = routed();
        let a = make_profile(&mut h, sketch, "A", 4.0);
        let b = make_profile(&mut h, sketch, "B", 4.0);
        let estimates = [(a, Some(60.0)), (b, Some(30.0))];
        assert_eq!(super::total_time(&h.app, &estimates), (90.0, true));
        h.app.session.execute("routing.toolpath.enable", &json!({"toolpath": b, "enabled": false})).unwrap();
        assert_eq!(super::total_time(&h.app, &estimates), (60.0, true));
        h.app.session.execute("routing.toolpath.enable", &json!({"toolpath": a, "enabled": false})).unwrap();
        assert_eq!(super::total_time(&h.app, &estimates), (0.0, false));
    }

    #[test]
    fn the_new_menu_opens_the_kind_dialog() {
        let (mut h, _sketch) = routed();
        open_panel(&mut h);
        h.frames(2);
        h.step(&json!({"click": {"handle": "routing-panel:new"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "routing-panel:new:routing.toolpath.profile"}})).unwrap();
        h.frames(2);
        assert!(
            matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::RoutingToolpath(_))),
            "the New menu's row opens the kind's dialog, as a ribbon button's does"
        );
        assert!(crate::scenario::handle_at("routing-panel:new:routing.toolpath.pocket").is_none(), "the menu closed");
        assert!(crate::toolbar::shows_pressed(&h.app, "routing.toolpath.profile"), "the ribbon lights the form's button");
    }

    #[test]
    fn a_drag_moves_a_row_in_the_cutting_order() {
        let (mut h, sketch) = routed();
        let first = make_profile(&mut h, sketch, "First", 4.0);
        let second = make_profile(&mut h, sketch, "Second", 2.0);
        open_panel(&mut h);
        h.frames(2);
        assert_eq!(names(&mut h), ["First", "Second"]);
        let undo = h.app.session.undo.len();
        // The grip drags the first row onto the second's lower half: the order swaps.
        h.step(&json!({"drag": [{"handle": format!("routing-panel:grip:{first}")}, {"handle": format!("toolpath:{second}")}]})).unwrap();
        h.frames(2);
        assert_eq!(names(&mut h), ["Second", "First"], "the drag reorders the cutting order");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    }

    /// The grip is off while a filter hides rows: the landing point is read against the drawn rows,
    /// and a drop below the last visible one would put the row past the hidden ones. A drag under a
    /// filter moves nothing; clearing it reorders as before.
    #[test]
    fn a_drag_under_a_filter_moves_nothing() {
        let (mut h, sketch) = routed();
        let first = make_profile(&mut h, sketch, "First", 4.0);
        make_profile(&mut h, sketch, "Second", 3.0);
        let third = make_profile(&mut h, sketch, "Third", 2.0);
        open_panel(&mut h);
        h.frames(2);
        assert_eq!(names(&mut h), ["First", "Second", "Third"]);
        // The find box hides Second: the list no longer shows every toolpath, so the grips are off.
        h.app.routing_panel.as_mut().unwrap().find = "ir".to_string();
        h.frames(2);
        let rows = super::rows_of(&h.app, &[], &Default::default(), "ir", 0);
        assert_eq!(rows.len(), 2, "First and Third hold \"ir\", Second does not");
        let undo = h.app.session.undo.len();
        h.step(&json!({"drag": [{"handle": format!("routing-panel:grip:{first}")}, {"handle": format!("toolpath:{third}")}]})).unwrap();
        h.frames(2);
        assert_eq!(names(&mut h), ["First", "Second", "Third"], "a drag under a filter moves nothing");
        assert_eq!(h.app.session.undo.len(), undo, "and spends no undo step");
        // Clearing the find box brings the grips back: the same drag lands First after Third.
        h.app.routing_panel.as_mut().unwrap().find = String::new();
        h.frames(2);
        h.step(&json!({"drag": [{"handle": format!("routing-panel:grip:{first}")}, {"handle": format!("toolpath:{third}")}]})).unwrap();
        h.frames(2);
        assert_eq!(names(&mut h), ["Second", "Third", "First"], "the same drag reorders once every row is drawn");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    }

    /// The New menu offers the laser too: its row opens the laser form, the same dialog the
    /// ribbon's button opens.
    #[test]
    fn the_new_menu_offers_the_laser_too() {
        let (mut h, _sketch) = routed();
        open_panel(&mut h);
        h.frames(2);
        h.step(&json!({"click": {"handle": "routing-panel:new"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "routing-panel:new:routing.toolpath.laser_profile"}})).unwrap();
        h.frames(2);
        let s = match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(crate::dialogs::Kind::RoutingToolpath(s)) => s,
            _ => panic!("the New menu's laser row opens a toolpath form"),
        };
        assert_eq!(
            crate::dialogs_routing_2d::title(s),
            crate::dialogs_routing_2d::def_of_command(crate::dialogs_routing_2d::LASER_PROFILE).unwrap().title,
            "the form that opens is the laser's"
        );
    }

    /// A laser row names its kind with the command's translated label — the catalog's, as the
    /// ribbon's button and the New menu carry it — not a hard-coded English word.
    #[test]
    fn a_laser_row_names_its_kind_with_the_translated_label() {
        let (mut h, sketch) = routed();
        h.app
            .session
            .execute("routing.tool.add", &json!({"name": "Laser", "kind": "laser", "diameter": 0.1, "feed": 600.0, "power_pct": 100.0, "passes": 1}))
            .unwrap();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        h.app.session.execute("routing.toolpath.laser_profile", &json!({"tool": "Laser", "name": "Cut", "sources": sources})).unwrap();
        let rows = super::rows_of(&h.app, &[], &Default::default(), "", 0);
        assert_eq!(rows.len(), 1, "the job's one toolpath");
        assert_eq!(rows[0].kind_word, solidcraft_ui_text::tr_by_id("cmd.routing.toolpath.laser_profile"), "the row's kind word is the command label");
    }

    #[test]
    fn the_row_menu_is_the_browsers_own() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "First", 4.0);
        let second = make_profile(&mut h, sketch, "Second", 2.0);
        open_panel(&mut h);
        h.frames(2);
        // The menu on a row is the Browser's: Target::Toolpath opens it, and its items run.
        h.call("ui.menu", json!({"x": 400.0, "y": 400.0, "target": {"type": "toolpath", "id": second}}));
        h.frames(2);
        h.call("ui.menuPick", json!({"item": "Move Up"}));
        h.frames(2);
        assert_eq!(names(&mut h), ["Second", "First"], "the row menu's Move Up changes the cutting order");
        h.call("ui.menu", json!({"x": 400.0, "y": 400.0, "target": {"type": "toolpath", "id": second}}));
        h.frames(2);
        h.call("ui.menuPick", json!({"item": "Duplicate Toolpath"}));
        h.frames(2);
        assert_eq!(names(&mut h).len(), 3, "the row menu's Duplicate copies the toolpath");
    }

    #[test]
    fn an_empty_panel_says_what_to_do_next() {
        let mut h = Harness::new();
        open_panel(&mut h);
        let drawn = |target: &str| crate::scenario::handle_at(target).is_some();
        assert!(drawn("routing-panel:empty") && drawn("routing-panel:job_setup"), "the job comes first");
        h.step(&json!({"click": {"handle": "routing-panel:job_setup"}})).unwrap();
        h.frames(3);
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::RoutingSetup(_))));
        let (mut h, _) = routed();
        open_panel(&mut h);
        assert!(drawn("routing-panel:empty") && !drawn("routing-panel:job_setup"), "then a toolpath, from New");
    }

    #[test]
    fn the_greyed_buttons_say_why() {
        // A design with no Job Setup and no toolpaths: nothing regenerates, and there is nothing
        // to export.
        let bare = Harness::new();
        let gate = super::Gate::new(&bare.app, &Default::default());
        assert!(!gate.job, "a design without Job Setup has no job");
        let (enabled, why) = super::can(&super::Action::RegenerateAll, &gate);
        assert!(!enabled, "an empty job computes nothing");
        assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_panel.nothing_to_regenerate")));
        let (enabled, why) = super::can(&super::Action::Export, &gate);
        assert!(!enabled, "an empty job exports nothing");
        assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_panel.no_toolpaths")));
        // A design with a toolpath that nothing computed: Regenerate All has something to do.
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Only", 4.0);
        let gate = super::Gate::new(&h.app, &Default::default());
        assert_eq!(gate.stale, 1, "the never-computed toolpath is something to regenerate");
        let (enabled, _) = super::can(&super::Action::RegenerateAll, &gate);
        assert!(enabled);
        let (enabled, _) = super::can(&super::Action::Export, &gate);
        assert!(enabled, "the job has a setup and a toolpath on, so Export can act");
    }

    /// The Templates menu saves the toolpaths as a file and loads one onto the shapes picked in the
    /// view. Load is greyed out with nothing picked, and a template naming a tool the design lacks
    /// is refused in the engine's words.
    #[test]
    fn a_template_is_saved_and_loaded_onto_the_shapes_picked() {
        let dir = std::env::temp_dir().join(format!("solidcraft-routing-template-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("toolpaths.json");
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Edge", 4.0);
        open_panel(&mut h);
        let gate = super::Gate::new(&h.app, &Default::default());
        let (enabled, why) = super::can(&super::Action::LoadTemplate, &gate);
        assert!(!enabled, "nothing picked to load onto");
        assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_panel.template_pick_shapes")));
        let chosen = file.to_string_lossy().into_owned();
        let to = chosen.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| {
            let result = Some(to.clone());
            Box::pin(async move { result })
        }));
        let menu = |h: &mut Harness, item: &str| {
            h.step(&json!({"click": {"handle": "routing-panel:templates"}})).unwrap();
            h.frames(2);
            h.step(&json!({"click": {"handle": item}})).unwrap();
            h.frames(4);
        };
        menu(&mut h, "routing-panel:templates:save");
        let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).expect("the template file")).unwrap();
        assert_eq!(saved["format"], "solidcraft-routing-template", "{saved}");
        assert_eq!(saved["toolpaths"][0]["name"], "Edge");
        // Another shape, picked in the view: the template's toolpath is made over it.
        let other = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Other"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.rectangle.two_point", &json!({"p0": [60, 10], "p1": [90, 40]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch: other, index: 0 }];
        let from = chosen.clone();
        h.app.services.pick_file = Some(Box::new(move |_, _, _| {
            let result = Some(from.clone());
            Box::pin(async move { result })
        }));
        h.frames(2);
        menu(&mut h, "routing-panel:templates:load");
        let toolpaths = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths.clone();
        assert_eq!(toolpaths.len(), 2, "{:?}", h.app.routing_panel.as_ref().and_then(|d| d.error.clone()));
        let held = serde_json::to_value(&toolpaths[1].sources).unwrap();
        assert_eq!(held[0]["sketch"], json!(other), "made over the shape picked: {held}");
        assert!(h.app.routing_panel.as_ref().unwrap().error.is_none(), "the design's tool is the template's: nothing to say");
        // The design's Bit made wider since: loaded all the same, and said.
        h.app.session.execute("routing.tool.edit", &json!({"tool": "Bit", "diameter": 8.0})).unwrap();
        h.frames(2);
        menu(&mut h, "routing-panel:templates:load");
        let d = h.app.routing_panel.as_ref().unwrap();
        assert_eq!(h.app.session.doc.routing.as_ref().unwrap().job.toolpaths.len(), 3);
        let said = d.error.clone().unwrap_or_default();
        assert!(d.warned && said.contains("Bit"), "{said}");
        assert!(crate::scenario::handle_at("routing-panel:error").is_some(), "shown below the rows");
        // In a design without the template's tool: the engine's refusal, as it words it.
        let mut bare = Harness::new();
        bare.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0})).unwrap();
        let part = bare.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Part"})).unwrap()["sketch"].as_u64().unwrap();
        bare.app.session.execute("sketch.rectangle.two_point", &json!({"p0": [10, 10], "p1": [50, 20]})).unwrap();
        bare.app.session.execute("sketch.finish", &json!({})).unwrap();
        open_panel(&mut bare);
        bare.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch: part, index: 0 }];
        bare.app.services.pick_file = Some(Box::new(move |_, _, _| {
            let result = Some(chosen.clone());
            Box::pin(async move { result })
        }));
        bare.frames(2);
        menu(&mut bare, "routing-panel:templates:load");
        let said = bare.app.routing_panel.as_ref().and_then(|d| d.error.clone()).unwrap_or_default();
        assert!(said.contains("add them first") && said.contains("Bit"), "{said}");
        assert!(bare.app.session.doc.routing.as_ref().unwrap().job.toolpaths.is_empty(), "nothing is made");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The toolbar's Export opens the export form over the job's toolpaths, as the File menu's row
    /// does: which rows go and how the files are written are asked there, not here.
    #[test]
    fn export_opens_the_form_over_the_jobs_toolpaths() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        let mut d = super::ToolpathsPanel::default();
        super::act(&mut h.app, &mut d, super::Action::Export);
        h.frames(2);
        let rows = match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(crate::dialogs::Kind::RoutingExport(s)) => s.rows.len(),
            _ => panic!("the Export button opens the export form"),
        };
        assert_eq!(rows, 1);
    }
}
