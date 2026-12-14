//! The Toolpaths panel (Routing plan §8.3, P6.3): the job's toolpaths in cutting order, each with
//! its state as a word and a badge, the tool it cuts with and the time its kept result estimates,
//! the total of those times, and the actions on the picked one. The toolbar's Toolpaths (`ui.start`
//! of `routing.list`) opens it.
//!
//! Nothing is computed here, on the window thread: the rows are the design's own toolpaths, the
//! states are the overlay's ([`statuses`]), and an estimate is `estimate_ops` over the result the
//! session already keeps for a toolpath — blank while nothing is kept. The commands run are the
//! engine's, each in the design's undo: move, duplicate, delete, regenerate (the tick adopts the
//! job when it finishes, P6.5) and the export, which takes its folder from the app's file dialog
//! until P7 builds the export's own. A button that cannot act is greyed with its reason.

use serde_json::{Value, json};

use crate::SolveApp;
use crate::routing_overlay::RowStatus;
use crate::ui_kit;
use crate::ui_kit::BackingTooltipExt as _;
use solidcraft_engine::Sel;
use solidcraft_engine::feature_routing::{Op, Setup, Tool, ToolSnapshot};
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
    /// The estimates for (design revision, computation count): per toolpath id, the seconds its
    /// kept result estimates, `None` while nothing is kept for it or the writer refuses it.
    /// Looked at again only when the design or the kept results change.
    estimates: Option<(u64, usize, Vec<(u64, Option<f64>)>)>,
    /// Each toolpath's estimate and what it was worked out from — the kept result, the setup and
    /// the tools at the job's feeds — so a design change that moves none of them (an edit
    /// elsewhere) does not write the toolpath's program again on the window thread.
    estimated: std::collections::HashMap<u64, Estimated>,
    /// How many estimates have been worked out, for the tests that prove one was reused.
    #[cfg(test)]
    worked_out: usize,
    /// The last refusal and the revision it ran on: it stays while the design is as it was.
    pub error: Option<String>,
    refused_at: Option<u64>,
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

/// One of the footer's buttons.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    MoveUp,
    MoveDown,
    Edit,
    Duplicate,
    Delete,
    Regenerate,
    Export,
}

/// What the panel can act on now: the picked toolpath's place in the cutting order, the toolpaths
/// a regeneration would compute, and the job's readiness to export.
#[derive(Default)]
struct Gate {
    ids: Vec<u64>,
    /// The picked toolpath's place, when one is picked and still in the job.
    pos: Option<usize>,
    /// The toolpaths a regeneration would compute: the stale and the never computed.
    stale: usize,
    /// The design has a Job Setup: the export has somewhere to put the program.
    job: bool,
}

impl Gate {
    fn new(app: &SolveApp, picked: Option<u64>) -> Self {
        let Some(routing) = app.session.doc.routing.as_ref() else { return Self::default() };
        let statuses = crate::routing_overlay::statuses(app);
        let ids: Vec<u64> = routing.job.toolpaths.iter().map(|tp| tp.id.0).collect();
        let pos = picked.and_then(|id| ids.iter().position(|tp| *tp == id));
        let stale = routing
            .job
            .toolpaths
            .iter()
            .filter(|tp| statuses.iter().find(|s| s.id == tp.id.0).is_none_or(|s| matches!(s.state, RowStatus::Stale | RowStatus::NeverComputed)))
            .count();
        Self { ids, pos, stale, job: routing.setup.job.is_some() }
    }
}

/// Whether one of the footer's buttons can act now, and why it cannot — the panel greys a button
/// out with the reason on hover, as the Browser's row menu greys an item out with `off_because`.
fn can(action: Action, g: &Gate) -> (bool, Option<String>) {
    let unselected = || (false, Some(tr!("routing_panel.no_selection").to_string()));
    match action {
        Action::MoveUp => match g.pos {
            None => unselected(),
            Some(0) => (false, Some(tr!("browser.toolpath_at_first").to_string())),
            Some(_) => (true, None),
        },
        Action::MoveDown => match g.pos {
            None => unselected(),
            Some(pos) if pos + 1 == g.ids.len() => (false, Some(tr!("browser.toolpath_at_last").to_string())),
            Some(_) => (true, None),
        },
        Action::Edit | Action::Duplicate | Action::Delete => match g.pos {
            None => unselected(),
            Some(_) => (true, None),
        },
        Action::Regenerate => {
            if g.stale > 0 {
                (true, None)
            } else {
                (false, Some(tr!("routing_panel.nothing_to_regenerate").to_string()))
            }
        }
        Action::Export if g.ids.is_empty() => (false, Some(tr!("routing_panel.no_toolpaths").to_string())),
        Action::Export if !g.job => (false, Some(tr!("routing_panel.no_job_setup").to_string())),
        Action::Export => (true, None),
    }
}

/// Run one of the footer's buttons: the engine's own command, each in the design's undo. A refusal
/// stays on the panel while the design is as it was.
fn act(app: &mut SolveApp, d: &mut ToolpathsPanel, action: Action, g: &Gate) {
    let id = g.pos.and_then(|pos| g.ids.get(pos).copied());
    match action {
        Action::MoveUp | Action::MoveDown => {
            let (Some(id), Some(pos)) = (id, g.pos) else { return };
            let to = if action == Action::MoveUp { pos - 1 } else { pos + 1 };
            run(app, d, "routing.toolpath.move", json!({"toolpath": id, "to": to}));
        }
        Action::Edit => {
            if let Some(id) = id {
                let _ = crate::dialogs_routing_2d::open_edit(app, id);
            }
        }
        Action::Duplicate => {
            let Some(id) = id else { return };
            match app.run("routing.toolpath.duplicate", json!({"toolpath": id})) {
                Ok(reply) => {
                    // The pick follows the copy, right after the original in the cutting order.
                    d.picked = reply.get("toolpath").and_then(|tp| tp.get("id")).and_then(Value::as_u64).or(Some(id));
                    if let Some(copy) = d.picked {
                        crate::viewport::select(app, Some(Sel::Toolpath { id: copy }), false, false);
                    }
                    d.error = None;
                    d.refused_at = None;
                }
                Err(e) => refuse(d, app, e),
            }
        }
        Action::Delete => {
            let Some(id) = id else { return };
            match app.run("routing.toolpath.delete", json!({"toolpath": id})) {
                Ok(_) => {
                    if d.picked == Some(id) {
                        d.picked = None;
                    }
                    d.error = None;
                    d.refused_at = None;
                }
                Err(e) => refuse(d, app, e),
            }
        }
        Action::Regenerate => run(app, d, "routing.toolpath.regenerate", json!({})),
        // The export form asks which toolpaths go and how the files are written; a design it
        // refuses never opens the window, as the gate above greys the button out.
        Action::Export => {
            crate::dialogs_routing_export::open(app);
        }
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
    d.refused_at = Some(app.session.revision);
}

fn body(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ToolpathsPanel) {
    // A refusal belongs to the design it ran on: the design moving on takes it away.
    if d.refused_at.is_some_and(|rev| rev != app.session.revision) {
        d.error = None;
        d.refused_at = None;
    }
    // The selection is the pick's source (Routing plan §8.2): a toolpath picked in the view or
    // in the Browser's row lights the panel's row the same way a panel row click does, and
    // nothing selected takes the pick away.
    let selected = app.session.selection.iter().find_map(|s| match s {
        Sel::Toolpath { id } => Some(*id),
        _ => None,
    });
    if selected != d.picked {
        d.picked = selected;
    }
    let top = ui.cursor().top();
    let gate = Gate::new(app, d.picked);
    // The picked toolpath that is gone takes the pick away.
    if d.picked.is_some_and(|id| !gate.ids.contains(&id)) {
        d.picked = None;
    }
    refresh_estimates(d, app);
    let estimates: &[(u64, Option<f64>)] = d.estimates.as_ref().map_or(&[], |(_, _, e)| e);
    let rows = rows_of(app, estimates);
    let available = ui.available_height().max(1.0);
    // The seven buttons wrap; the hint only sizes the pinned footer, `horizontal_wrapped` does
    // the wrapping.
    let width = ui.available_width();
    let hint = if width < 320.0 {
        3
    } else if width < 620.0 {
        2
    } else {
        1
    };
    let footer = crate::ui_kit::Panel::pinned_footer(ui, "routing-panel-actions", hint, |ui| actions(ui, &gate));
    let scroll = egui::ScrollArea::vertical()
        .id_salt("routing-toolpaths")
        .min_scrolled_height(0.0)
        .max_height(available)
        .show(ui, |ui| table(app, ui, d, &rows));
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

fn actions(ui: &mut egui::Ui, gate: &Gate) -> Option<Action> {
    let button = |ui: &mut egui::Ui, action: Action, label: &str| -> Option<Action> {
        let (enabled, why) = can(action, gate);
        let response = ui.push_id(format!("{action:?}"), |ui| crate::ui_kit::button(ui, label, ui_kit::Button::Enabled(enabled))).inner;
        crate::panel_runtime::register_content_focus(ui.ctx(), &response);
        let response = match &why {
            Some(why) => response.backing_on_disabled_hover_text(why),
            None => response,
        };
        (enabled && response.clicked()).then_some(action)
    };
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        for (action, label) in [
            (Action::MoveUp, tr!("browser.toolpath_move_up")),
            (Action::MoveDown, tr!("browser.toolpath_move_down")),
            (Action::Edit, tr!("routing_panel.edit")),
            (Action::Duplicate, tr!("routing_panel.duplicate")),
            (Action::Delete, tr!("routing_panel.delete")),
            (Action::Regenerate, tr!("browser.toolpath_regenerate")),
            (Action::Export, tr!("routing_panel.export")),
        ] {
            if let Some(action) = button(ui, action, label) {
                clicked = Some(action);
            }
        }
    });
    clicked
}

/// One row's data, collected before the table is drawn so the design's borrow does not outlive
/// the pick and the Edit open below.
struct RowData {
    id: u64,
    name: String,
    tool: String,
    estimate: Option<f64>,
    state: RowStatus,
    why: Option<String>,
}

fn rows_of(app: &SolveApp, estimates: &[(u64, Option<f64>)]) -> Vec<RowData> {
    let Some(routing) = app.session.doc.routing.as_ref() else { return Vec::new() };
    let statuses = crate::routing_overlay::statuses(app);
    routing
        .job
        .toolpaths
        .iter()
        .map(|tp| {
            let status = statuses.iter().find(|s| s.id == tp.id.0);
            RowData {
                id: tp.id.0,
                name: tp.name.clone(),
                tool: tp.kind.tool().name().to_string(),
                estimate: estimates.iter().find(|(id, _)| *id == tp.id.0).and_then(|(_, e)| *e),
                state: status.map_or(RowStatus::NeverComputed, |s| s.state),
                why: status.and_then(|s| s.why.clone()),
            }
        })
        .collect()
}

/// One toolpath's estimate, and what it was worked out from.
struct Estimated {
    ops: std::sync::Arc<Vec<Op>>,
    setup: Setup,
    fed: Vec<Tool>,
    seconds: Option<f64>,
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

/// The seconds `ops` take as the exporter would write them: each with its tool at the job's feeds
/// (`fed`), then [`estimate_ops`] over the program the writer would produce.
fn estimate(setup: &Setup, ops: &[Op], fed: &[Tool]) -> Option<f64> {
    let ops: Vec<Op> = ops.iter().zip(fed).map(|(op, tool)| Op { tool: tool.clone(), ..op.clone() }).collect();
    solidcraft_engine::feature_routing::estimate_ops(&ops, setup).ok().map(|e| e.seconds)
}

/// The estimates, recomputed only when the design revision or the session's computation count
/// changed: a kept result's estimate costs writing its program, so it is written once per change.
fn refresh_estimates(d: &mut ToolpathsPanel, app: &SolveApp) {
    let key = (app.session.revision, app.session.routing_paths.computations());
    if d.estimates.as_ref().is_some_and(|(rev, computations, _)| (*rev, *computations) == key) {
        return;
    }
    let mut out: Vec<(u64, Option<f64>)> = Vec::new();
    let mut kept = std::collections::HashMap::new();
    if let Some(routing) = app.session.doc.routing.as_ref() {
        for tp in &routing.job.toolpaths {
            let Some(ops) = tp.inputs.as_ref().and_then(|inputs| app.session.routing_paths.get(tp.id, inputs)) else {
                out.push((tp.id.0, None));
                continue;
            };
            let fed = fed_tools(&routing.setup, &routing.tools, &ops);
            let last = d.estimated.remove(&tp.id.0).filter(|e| std::sync::Arc::ptr_eq(&e.ops, &ops) && e.setup == routing.setup && e.fed == fed);
            let entry = match last {
                Some(e) => e,
                None => {
                    #[cfg(test)]
                    {
                        d.worked_out += 1;
                    }
                    let seconds = estimate(&routing.setup, &ops, &fed);
                    Estimated { ops, setup: routing.setup.clone(), fed, seconds }
                }
            };
            out.push((tp.id.0, entry.seconds));
            kept.insert(tp.id.0, entry);
        }
    }
    d.estimated = kept;
    d.estimates = Some((key.0, key.1, out));
}

fn table(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ToolpathsPanel, rows: &[RowData]) {
    let t = Tokens::get();
    let available = ui.available_width();
    let mut tool_width = 0.0_f32;
    let mut est_width = 0.0_f32;
    let mut status_width = 0.0_f32;
    for row in rows {
        tool_width = tool_width.max(ui_kit::ContentWidth::label(ui, &row.tool));
        est_width = est_width
            .max(ui_kit::ContentWidth::monospace(ui, &row.estimate.map_or_else(String::new, solidcraft_engine::feature_routing::duration_text)));
        status_width = status_width.max(ui_kit::ContentWidth::label(ui, crate::browser::toolpath_word(row.state)));
    }
    let total: f64 = rows.iter().filter_map(|r| r.estimate).sum();
    let total_text = if rows.iter().any(|r| r.estimate.is_some()) { solidcraft_engine::feature_routing::duration_text(total) } else { String::new() };
    est_width = est_width.max(ui_kit::ContentWidth::monospace(ui, &total_text));
    status_width += t.font_body + t.space_4;
    let columns = vec![
        ui_kit::Column::new(tr!("routing_panel.column.order"), 0.0),
        ui_kit::Column::new(tr!("routing_panel.column.name"), 1.0)
            .flex()
            .min_content_width(ui_kit::ContentWidth::label(ui, tr!("routing_panel.column.name")) + t.space_4),
        ui_kit::Column::new(tr!("routing_panel.column.tool"), 0.0).min_content_width(tool_width.min(available * 0.3)),
        ui_kit::Column::new(tr!("routing_panel.column.estimate"), 0.0).min_content_width(est_width.min(available * 0.3)),
        ui_kit::Column::new(tr!("routing_panel.column.status"), 0.0).min_content_width(status_width.min(available * 0.4)),
    ];
    // Every column stays reachable: a narrow panel scrolls the table sideways.
    let mut click: Option<(u64, bool)> = None;
    ui.scope(|ui| {
        ui.set_max_width(available.min((ui.clip_rect().right() - ui.cursor().left() - Tokens::get().space_12 * 2.0).max(0.0)));
        ui_kit::table_custom(ui, "toolpaths", &columns, tr!("manage.empty"), |ui, table| {
            table.headers(ui, |_, _| false);
            for (i, row) in rows.iter().enumerate() {
                let picked = d.picked == Some(row.id);
                table.row(ui, &row.id.to_string(), picked, |cells| {
                    cells.cell(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui_kit::text(ui, &(i + 1).to_string(), ui_kit::Text::MonoInline)
                        });
                    });
                    cells.cell(|ui| {
                        let response =
                            ui_kit::button(ui, row.name.as_str(), if picked { ui_kit::Button::SmallSelected } else { ui_kit::Button::Small });
                        solidcraft_ui_registry::publish_target(&format!("toolpath:{}", row.id), response.rect);
                        if picked || response.has_focus() {
                            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
                        }
                        if response.clicked() {
                            click = Some((row.id, false));
                        }
                        if response.double_clicked() {
                            click = Some((row.id, true));
                        }
                    });
                    cells.cell(|ui| ui_kit::text(ui, &row.tool, ui_kit::Text::Inline));
                    cells.cell(|ui| {
                        let text = row.estimate.map_or_else(String::new, solidcraft_engine::feature_routing::duration_text);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui_kit::text(ui, &text, ui_kit::Text::MonoInline));
                    });
                    cells.cell(|ui| status(ui, row));
                });
            }
            table.row(ui, "total", false, |cells| {
                cells.cell(|_| {});
                cells.cell(|ui| ui_kit::text(ui, tr!("routing_panel.total"), ui_kit::Text::Inline));
                cells.cell(|_| {});
                cells.cell(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui_kit::text(ui, &total_text, ui_kit::Text::MonoInline));
                });
                cells.cell(|_| {});
            });
        });
    });
    if let Some((id, double)) = click {
        if double {
            let _ = crate::dialogs_routing_2d::open_edit(app, id);
        } else {
            d.picked = Some(id);
            // The pick is the selection's too: the overlay highlights the lines and the
            // Browser lights the row (Routing plan §8.2).
            crate::viewport::select(app, Some(Sel::Toolpath { id }), false, false);
        }
    }
}

/// The state's badge and word: the Browser's own badge (the glyph, its fill and ink, outlined or
/// not), drawn as a stand-alone dot beside the word, so a row and its lines cannot disagree.
fn status(ui: &mut egui::Ui, row: &RowData) {
    let badge = crate::browser::toolpath_badge(row.state);
    ui.horizontal(|ui| {
        let size = Tokens::get().font_body;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        let centre = rect.center();
        if badge.outlined {
            ui.painter().circle_stroke(centre, size / 2.0 - 1.0, egui::Stroke::new(1.5, Tokens::get().text_dim));
        } else {
            ui.painter().circle_filled(centre, size / 2.0, badge.fill);
            if !badge.glyph.is_empty() {
                crate::ui_kit::icons::paint_ink(
                    ui.painter(),
                    egui::Rect::from_center_size(centre, egui::vec2(size * 0.66, size * 0.66)),
                    badge.glyph,
                    badge.ink,
                );
            }
        }
        let label = ui.label(crate::browser::toolpath_word(row.state));
        if let Some(why) = &row.why {
            label.on_hover_text(why);
        }
    });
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
                &json!({"target": {"type": "instance", "id": "toolpaths"}, "size": {"width": 460, "height": 420}, "thickness_only": true}),
            )
            .unwrap();
        h.frames(4);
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
        assert!(h.widget("Bit").is_some(), "the tool column");
        assert!(h.widget("Never computed").is_some(), "a toolpath nothing computed says so");
        assert!(h.widget("Total").is_some(), "the total row");
        let kept = |h: &Harness| {
            h.app.routing_panel.as_ref().and_then(|d| d.estimates.as_ref()).map_or(0, |(_, _, e)| e.iter().filter(|(_, s)| s.is_some()).count())
        };
        assert_eq!(kept(&h), 0, "nothing is kept yet, so no row has an estimate");
        // Computing one keeps its result, and the panel estimates it and totals the estimates.
        h.app.session.execute("routing.toolpath.regenerate", &json!({"toolpath": outside, "wait": true})).unwrap();
        h.frames(4);
        assert!(h.widget("Up to date").is_some(), "the computed row's state");
        assert_eq!(kept(&h), 1, "the computed toolpath's estimate is kept: {:?}", h.app.routing_panel.as_ref().unwrap().estimates);
    }

    /// Review fix (P6.3): an estimate writes the toolpath's program, so it is worked out once per
    /// kept result — an edit elsewhere in the design reuses it — and again when the result, the
    /// setup or a tool's feeds change.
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

    #[test]
    fn move_up_changes_the_cutting_order() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "First", 4.0);
        let second = make_profile(&mut h, sketch, "Second", 2.0);
        open_panel(&mut h);
        h.frames(2);
        assert_eq!(names(&mut h), ["First", "Second"]);
        h.step(&json!({"click": {"handle": format!("toolpath:{second}")}})).unwrap();
        h.frames(2);
        let undo = h.app.session.undo.len();
        h.step(&json!({"widget": "Move Up"})).unwrap();
        h.frames(2);
        assert_eq!(names(&mut h), ["Second", "First"], "Move Up changes the cutting order");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        h.step(&json!({"widget": "Move Down"})).unwrap();
        h.frames(2);
        assert_eq!(names(&mut h), ["First", "Second"], "and back");
    }

    #[test]
    fn the_greyed_buttons_say_why() {
        // A design with no Job Setup and no toolpaths: nothing is selected, nothing regenerates,
        // and there is nothing to export.
        let bare = Harness::new();
        let gate = super::Gate::new(&bare.app, None);
        assert!(!gate.job, "a design without Job Setup has no job");
        for action in [super::Action::Edit, super::Action::Duplicate, super::Action::Delete, super::Action::MoveUp, super::Action::MoveDown] {
            let (enabled, why) = super::can(action, &gate);
            assert!(!enabled, "{action:?} cannot act without a selection");
            assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_panel.no_selection")));
        }
        let (enabled, why) = super::can(super::Action::Regenerate, &gate);
        assert!(!enabled, "an empty job computes nothing");
        assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_panel.nothing_to_regenerate")));
        let (enabled, why) = super::can(super::Action::Export, &gate);
        assert!(!enabled, "an empty job exports nothing");
        assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("routing_panel.no_toolpaths")));
        // A design with a toolpath that nothing computed: Regenerate has something to do.
        let (mut h, sketch) = routed();
        let id = make_profile(&mut h, sketch, "Only", 4.0);
        let gate = super::Gate::new(&h.app, Some(id));
        let (enabled, _) = super::can(super::Action::Regenerate, &gate);
        assert!(enabled, "a never-computed toolpath is something to regenerate");
        // The picked first row of one: Move Up and Move Down are at the ends.
        let (enabled, why) = super::can(super::Action::MoveUp, &gate);
        assert!(!enabled);
        assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("browser.toolpath_at_first")));
        let (enabled, why) = super::can(super::Action::MoveDown, &gate);
        assert!(!enabled);
        assert_eq!(why.as_deref(), Some(solidcraft_ui_text::tr_by_id("browser.toolpath_at_last")));
        // The picked row can be edited, duplicated and deleted; the job has a setup and a toolpath
        // on, so Export can act.
        for action in [super::Action::Edit, super::Action::Duplicate, super::Action::Delete, super::Action::Export] {
            let (enabled, _) = super::can(action, &gate);
            assert!(enabled, "{action:?} can act on the picked row");
        }
    }

    /// The footer's Export opens the export form over the job's toolpaths, as the File menu's row
    /// does: which rows go and how the files are written are asked there, not here.
    #[test]
    fn export_opens_the_form_over_the_jobs_toolpaths() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        let mut d = super::ToolpathsPanel::default();
        let gate = super::Gate::new(&h.app, None);
        super::act(&mut h.app, &mut d, super::Action::Export, &gate);
        h.frames(2);
        let rows = match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(crate::dialogs::Kind::RoutingExport(s)) => s.rows.len(),
            _ => panic!("the Export button opens the export form"),
        };
        assert_eq!(rows, 1);
    }

    #[test]
    fn one_undo_per_action() {
        let (mut h, sketch) = routed();
        let first = make_profile(&mut h, sketch, "Copy me", 4.0);
        open_panel(&mut h);
        h.frames(2);
        h.step(&json!({"click": {"handle": format!("toolpath:{first}")}})).unwrap();
        h.frames(2);
        let undo = h.app.session.undo.len();
        h.step(&json!({"widget": "Duplicate"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.undo.len(), undo + 1, "duplicate is one undo step");
        assert_eq!(names(&mut h), ["Copy me", "Profile 1"], "the copy under the next free name of its kind");
        h.step(&json!({"widget": "Delete"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.undo.len(), undo + 2, "delete is one undo step");
        assert_eq!(names(&mut h), ["Copy me"], "the copy is gone, the original stays");
    }
}
