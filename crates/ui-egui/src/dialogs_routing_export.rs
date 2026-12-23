//! File › Export G-code… and the Toolpaths panel's Export (Routing plan, phase 7): the design's
//! toolpaths that are on, in cutting order, each ticked or not, and how the job's files are
//! written — one per toolpath, one per tool, or one for the whole job. OK asks for a folder and
//! runs `routing.export_gcode` with the ticked rows; a design without a job, or with nothing
//! ticked, refuses before the picker opens. A toolpath that is off is not listed (the engine
//! refuses to write one): a line under the rows says how many are off.
//!
//! The window thread never computes a toolpath (`solidcraft-performance`): the export answers
//! from the results the session keeps for each toolpath's inputs as they are now, and when one
//! is missing — never computed, stale, or computed in another session — OK first starts a
//! regeneration beside the window ([`start`]); the frame the tick adopts it ([`resume`], from
//! `routing_tick`), the files are written from what it kept. A toolpath the regeneration cannot
//! compute stops the export with its reason, and stopping the regeneration stops the export.
//!
//! The rows snapshot the design when the window opens, as the Package window's do: the export names
//! the ticked toolpaths by id, and the engine refuses a name the design lacks.

use serde_json::{Value, json};
use solidcraft_engine::doc::routing_fingerprint::{ToolpathState, fingerprint, toolpath_state};
use solidcraft_engine::doc::routing_place::{part_outside_material, shown_setup};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;
use crate::ui_kit;

/// The engine's `files` values, in the choice's order: one file per toolpath, one per tool, one
/// for the job.
const SPLITS: [&str; 3] = ["toolpath", "tool", "job"];

/// One toolpath's row: its id the export names, the label the row says, and whether it goes.
#[derive(Clone, Debug)]
pub struct Row {
    pub id: u64,
    /// The toolpath's name and its tool, as the row shows them.
    pub label: String,
    pub checked: bool,
}

/// The export form: which toolpaths go, how the files are grouped, and whether they are numbered.
#[derive(Clone, Debug)]
pub struct RoutingExport {
    /// The design's toolpaths that are on, in cutting order.
    pub rows: Vec<Row>,
    /// How many toolpaths are off, and so not listed: the line under the rows says so.
    pub off: usize,
    /// `SPLITS`' place: the export writes one file per toolpath, per tool, or one for the job.
    pub split: usize,
    /// Number each file after what it holds.
    pub numbered: bool,
    /// What is cut reaches outside the material's set size and position: the window says so and
    /// offers Size to part (CAMCarve/routing#49). Ticked only for a design saved before that choice
    /// existed: a size the user set is replaced only when they tick it. `None`: nothing reaches out.
    pub fit_to_part: Option<bool>,
}

/// An export waiting on a regeneration beside the window: the form and folder it was asked with,
/// and the session it belongs to. `retried` is set once a second regeneration has been asked for
/// (one already under way when OK was pressed may not have held every ticked toolpath).
pub struct Pending {
    form: RoutingExport,
    path: String,
    session: u64,
    retried: bool,
}

/// Open the window over the design's toolpaths that are on. The File menu's row and the Toolpaths
/// panel's Export both gate on a job with toolpaths, and this holds the same gate: a design
/// without one never opens the window.
pub fn open(app: &mut SolveApp) -> bool {
    let Some(routing) = app.session.doc.routing.as_ref() else {
        return false;
    };
    if routing.setup.job.is_none() || routing.job.toolpaths.is_empty() {
        return false;
    }
    let rows = routing
        .job
        .toolpaths
        .iter()
        .filter(|tp| tp.enabled)
        .map(|tp| Row { id: tp.id.0, label: format!("{} ({})", tp.name, tp.kind.tool().name()), checked: true })
        .collect();
    let off = routing.job.toolpaths.iter().filter(|tp| !tp.enabled).count();
    let outside = part_outside_material(&app.session.model.state(), &app.session.doc.canvases, &routing.setup, &routing.job);
    let unasked = routing.setup.job.is_some_and(|j| j.fit_to_part.is_none());
    let form = RoutingExport { rows, off, split: 0, numbered: true, fit_to_part: outside.then_some(unasked) };
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingExport(form), Vec::new()));
    true
}

/// Why the form cannot open on this design, when [`open`] returns false: the Toolpaths panel's own
/// words — the reason its Export button carries greyed. A person who starts the command with
/// nothing to export (the ribbon's G-code button) is told this in the status line, instead of the
/// button doing nothing.
pub fn refusal(app: &SolveApp) -> Option<String> {
    let no_toolpaths = || Some(tr!("routing_panel.no_toolpaths").to_owned());
    let Some(routing) = app.session.doc.routing.as_ref() else { return no_toolpaths() };
    if routing.job.toolpaths.is_empty() {
        return no_toolpaths();
    }
    if routing.setup.job.is_none() {
        return Some(tr!("routing_panel.no_job_setup").to_owned());
    }
    None
}

pub fn command_id(_s: &RoutingExport) -> &'static str {
    "routing.export_gcode"
}

pub fn title(_s: &RoutingExport) -> &'static str {
    "cmd.routing.export_gcode"
}

/// The ticked toolpaths' ids, in cutting order.
fn ticked(s: &RoutingExport) -> Vec<u64> {
    s.rows.iter().filter(|r| r.checked).map(|r| r.id).collect()
}

/// The parameters the engine's export takes for the folder at `path`: the ticked toolpaths by id,
/// in cutting order, the file grouping and the numbering the form says. The job's name is left out
/// — the engine keeps it after the design.
pub fn params(s: &RoutingExport, path: &str) -> Value {
    json!({
        "path": path,
        "toolpaths": ticked(s),
        "files": SPLITS.get(s.split).copied().unwrap_or("toolpath"),
        "numbered": s.numbered,
    })
}

/// The form's rows: the design's toolpaths that are on, in cutting order, each ticked or not, the
/// line saying how many are off, then how the files are written and whether they are numbered.
pub fn rows(host: &mut impl ToolBody, s: &mut RoutingExport) {
    if let Some(fit) = &mut s.fit_to_part {
        let (note, id) = ("dialog:routing_export:outside", "dialog:routing_export:fit_to_part");
        host.show([Field::hint(note, tr!("routing_export.part_outside")).target(note)]);
        host.show([Field::toggle(id, tr!("routing.setup.fit_to_part"), fit).target(id)]);
    }
    for row in &mut s.rows {
        let id = format!("dialog:routing_export:toolpath:{}", row.id);
        host.show([Field::toggle(&id, &row.label, &mut row.checked).target(&id)]);
    }
    if s.off > 0 {
        let note = solidcraft_ui_text::format("routing_export.off_not_listed", &[("count", &s.off.to_string())]);
        host.show([Field::hint("dialog:routing_export:off", &note).target("dialog:routing_export:off")]);
    }
    let options = [tr!("routing_export.split_toolpath"), tr!("routing_export.split_tool"), tr!("routing_export.split_job")];
    host.show([Field::choice("dialog:routing_export:split", tr!("routing_export.split"), &mut s.split, &options)]);
    host.show([Field::toggle("dialog:routing_export:numbered", tr!("routing_export.numbered"), &mut s.numbered)]);
}

/// OK: ask where to write, then export the ticked toolpaths ([`start`]). A design without a job,
/// or with nothing ticked, refuses here and the window stays open with its reason; a failure of
/// the command itself is said in the status, as the panel's export is.
pub fn run(app: &mut SolveApp, f: &RoutingExport) -> Result<(), String> {
    let job = app.session.doc.routing.as_ref().is_some_and(|r| r.setup.job.is_some());
    if !job {
        return Err(tr!("routing_panel.no_job_setup").to_string());
    }
    if !f.rows.iter().any(|r| r.checked) {
        return Err(tr!("routing_export.none_selected").to_string());
    }
    let form = f.clone();
    let document = app.session.document_id.clone();
    app.pick_folder("", move |app, path| {
        if app.session.document_id != document {
            return;
        }
        match path {
            Some(path) => start(app, form, path),
            // No folder chosen: the form is back, with what was ticked.
            None if app.dialog.is_none() => app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingExport(form), Vec::new())),
            None => {}
        }
    });
    Ok(())
}

/// The ticked toolpaths the session keeps no result for, for their inputs as they are now: the
/// export would compute them on the window thread, so a regeneration computes them first. A
/// toolpath the design no longer has is not counted: the engine refuses it with its own reason.
fn unready(app: &SolveApp, ids: &[u64]) -> Vec<u64> {
    let Some(routing) = app.session.doc.routing.as_ref() else { return Vec::new() };
    let model = app.session.model.state();
    let placed = shown_setup(&model, &app.session.doc.canvases, &routing.setup, &routing.job, &app.session.hidden_body_names());
    ids.iter()
        .copied()
        .filter(|id| {
            routing.job.toolpaths.iter().find(|t| t.id.0 == *id).is_some_and(|tp| {
                fingerprint(&model, &app.session.doc.canvases, &placed, &routing.tools.for_job(tp, &routing.setup))
                    .ok()
                    .and_then(|inputs| app.session.routing_paths.get(tp.id, &inputs))
                    .is_none()
            })
        })
        .collect()
}

/// Export `form` into the folder at `path`: at once when every ticked toolpath's result is kept,
/// else after a regeneration beside the window computes the missing ones ([`resume`]).
pub(crate) fn start(app: &mut SolveApp, form: RoutingExport, path: String) {
    // Saved in the Job Setup, as ticking it there is: the next export has the same zero.
    if form.fit_to_part == Some(true)
        && let Err(e) = app.run("routing.job_setup", json!({"fit_to_part": true}))
    {
        app.set_status(e.to_string(), true);
        return;
    }
    if unready(app, &ticked(&form)).is_empty() {
        write(app, &form, &path);
        return;
    }
    match app.run("routing.toolpath.regenerate", json!({})) {
        Ok(reply) => {
            app.routing_export_pending = Some(Pending { form, path, session: app.session.uid, retried: false });
            app.set_localized_status(tr!("routing_export.computing").to_string(), false);
            // Nothing started (every missing toolpath needs attention): settle it now.
            if reply["running"] != true {
                resume(app, Some(&reply));
            }
        }
        Err(e) => app.set_status(e.to_string(), true),
    }
}

/// Carry on an export that waited on a regeneration: called by the tick once it has adopted the
/// regeneration (with the adoption's reply), or when none is under way. Writes the files when
/// every ticked toolpath's result is now kept; asks once more when a regeneration that was already
/// running did not hold them all; otherwise stops with the reason of each toolpath left. A stopped
/// regeneration stops the export. An export of another tab's design waits for that design.
pub(crate) fn resume(app: &mut SolveApp, reply: Option<&Value>) {
    let Some(mut p) = app.routing_export_pending.take() else { return };
    if p.session != app.session.uid {
        app.routing_export_pending = Some(p);
        return;
    }
    if reply.is_some_and(|r| r["cancelled"] == true) {
        app.set_localized_status(tr!("routing_export.stopped").to_string(), true);
        return;
    }
    let mut left = unready(app, &ticked(&p.form));
    let mut reply = reply.cloned();
    if !left.is_empty() && !p.retried {
        p.retried = true;
        if let Ok(again) = app.run("routing.toolpath.regenerate", json!({})) {
            if again["running"] == true {
                app.routing_export_pending = Some(p);
                return;
            }
            // Computed in place (a build without worker threads) or adopted on the way in.
            left = unready(app, &ticked(&p.form));
            reply = Some(again);
        }
    }
    if left.is_empty() {
        write(app, &p.form, &p.path);
        return;
    }
    let why = left_reasons(app, &left, reply.as_ref());
    app.set_localized_status(solidcraft_ui_text::format("routing_export.not_computed", &[("toolpaths", &why)]), true);
}

/// Each toolpath left uncomputed, by name, with why: the regeneration's own reason when its reply
/// gives one, else the toolpath's state.
fn left_reasons(app: &SolveApp, left: &[u64], reply: Option<&Value>) -> String {
    let Some(routing) = app.session.doc.routing.as_ref() else { return String::new() };
    let model = app.session.model.state();
    let placed = shown_setup(&model, &app.session.doc.canvases, &routing.setup, &routing.job, &app.session.hidden_body_names());
    let from_reply = |id: u64| -> Option<String> {
        let r = reply?;
        ["failed", "skipped", "discarded"]
            .iter()
            .find_map(|list| r[*list].as_array()?.iter().find(|e| e["id"].as_u64() == Some(id)).and_then(|e| e["why"].as_str()).map(str::to_string))
    };
    left.iter()
        .filter_map(|id| routing.job.toolpaths.iter().find(|t| t.id.0 == *id))
        .map(|tp| {
            let why = from_reply(tp.id.0).or_else(|| match toolpath_state(&app.session.doc, &model, &placed, tp) {
                ToolpathState::NeedsAttention(why) => Some(why),
                _ => None,
            });
            match why {
                Some(why) => format!("{}: {why}", tp.name),
                None => tp.name.clone(),
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Run the engine's export over `form` into `path`, and say how it went. With a serious warning
/// nothing is written: the warnings are shown first ([`show_ask`]).
fn write(app: &mut SolveApp, form: &RoutingExport, path: &str) {
    let mut p = params(form, path);
    p["hold_serious"] = json!(true);
    match app.run("routing.export_gcode", p) {
        Ok(r) if r["held"] == true => {
            let serious = r["serious"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_string)).collect();
            app.routing_export_ask =
                Some(Ask { form: form.clone(), path: path.to_string(), session: app.session.uid, revision: app.session.revision, serious });
        }
        Ok(r) => report(app, path, &r),
        Err(e) => app.set_status(e.to_string(), true),
    }
}

/// An export that has not been written yet, because of what its toolpaths do: the form and folder
/// it was asked with, the design it read, and its serious warnings.
pub(crate) struct Ask {
    form: RoutingExport,
    path: String,
    session: u64,
    revision: u64,
    serious: Vec<String>,
}

/// The window with an export's serious warnings, while one waits for its answer: Export Anyway
/// writes the files, Cancel writes nothing. It waits while another tab's design is shown.
pub(crate) fn show_ask(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(ask) = app.routing_export_ask.take_if(|a| a.session == app.session.uid) else { return };
    let t = solidcraft_theme::Tokens::get();
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_routing_export_ask"), "warning", tr!("routing_export.ask_title"))
        .actions(tr!("routing_export.ask_ok"), tr!("ui.cancel"), None)
        .cards(1.5)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, true, |ui| {
            ui_kit::text(ui, tr!("routing_export.ask_text"), ui_kit::Text::Note("routing_export_ask:text"));
            egui::ScrollArea::vertical().max_height(t.form_card_width).show(ui, |ui| {
                for (i, w) in ask.serious.iter().enumerate() {
                    ui_kit::text(ui, w, ui_kit::Text::Error(&format!("routing_export_ask:{i}")));
                }
            });
        });
    match action {
        // The design changed under the window: its checks are read again.
        ui_kit::Action::Ok if app.session.revision != ask.revision => start(app, ask.form, ask.path),
        ui_kit::Action::Ok => match app.run("routing.export_gcode", params(&ask.form, &ask.path)) {
            Ok(r) => report(app, &ask.path, &r),
            Err(e) => app.set_status(e.to_string(), true),
        },
        ui_kit::Action::None if !closed => app.routing_export_ask = Some(ask),
        _ => {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            app.set_localized_status(tr!("routing_export.not_written").to_string(), false);
        }
    }
}

/// The status once written: how many files, and where. A warning goes to the log, as the
/// Package's do.
pub(crate) fn report(app: &mut SolveApp, path: &str, r: &Value) {
    let shown = crate::display_user_path(path).to_string();
    let count = r["files"].as_array().map_or(0, Vec::len).to_string();
    let said = match r["copy"].as_u64() {
        Some(n) => solidcraft_ui_text::format("routing_export.done_copy", &[("count", &count), ("path", &shown), ("copy", &n.to_string())]),
        None => solidcraft_ui_text::format("routing_export.done", &[("count", &count), ("path", &shown)]),
    };
    app.set_localized_status(said, false);
    if let Some(warnings) = r["warnings"].as_array() {
        for w in warnings.iter().filter_map(Value::as_str) {
            app.session.echo(solidcraft_ui_text::format("routing_export.warning", &[("warning", w)]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    /// A design with a job, a tool and a sketch to cut from — as routing_panel's tests build it.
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

    fn form(h: &Harness) -> RoutingExport {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::RoutingExport(s)) => s.clone(),
            _ => panic!("no export form: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone())),
        }
    }

    /// The File menu's Export G-code row, inside the export submenu.
    fn export_row(h: &Harness) -> crate::ui_kit::Item {
        crate::toolbar::file_rows(&h.app)
            .into_iter()
            .find(|i| i.id == "file.menu.export")
            .and_then(|sub| sub.children.into_iter().find(|c| c.id == "export_gcode"))
            .expect("the export submenu carries the G-code row")
    }

    /// The parameters name the ticked toolpaths by id, in cutting order, and say the grouping.
    #[test]
    fn params_name_the_ticked_toolpaths_and_the_grouping() {
        let s = RoutingExport {
            rows: vec![
                Row { id: 7, label: "Profile (Bit)".into(), checked: true },
                Row { id: 9, label: "Pocket (Bit)".into(), checked: false },
                Row { id: 11, label: "Drill (Bit)".into(), checked: true },
            ],
            off: 0,
            split: 1,
            numbered: false,
            fit_to_part: None,
        };
        assert_eq!(params(&s, "/cuts"), json!({"path": "/cuts", "toolpaths": [7, 11], "files": "tool", "numbered": false}));
    }

    /// The window opens over the job's toolpaths, each row named after its toolpath and tool, and
    /// only a job with cuts has anything to write. The File menu's row follows the same gate.
    #[test]
    fn the_menu_row_opens_the_dialog_over_the_jobs_toolpaths() {
        let mut h = Harness::new();
        assert!(!open(&mut h.app), "a design without routing never opens the window");
        let (mut h, sketch) = routed();
        assert!(!open(&mut h.app), "a job without toolpaths has nothing to write");
        let row = export_row(&h);
        assert!(!row.enabled, "the row stays greyed until the job has a toolpath");
        make_profile(&mut h, sketch, "Cut", 4.0);
        let row = export_row(&h);
        assert!(row.enabled, "the row offers once the job has a toolpath");
        assert_eq!(row.label, format!("{}…", tr!("file_menu.export_gcode")));
        crate::toolbar::run_file_row(&mut h.app, "export_gcode");
        h.frames(3);
        let s = form(&h);
        assert_eq!(s.rows.len(), 1);
        assert_eq!(s.rows[0].label, "Cut (Bit)");
        assert!(s.rows[0].checked, "a toolpath starts as the job leaves it");
        assert_eq!((s.split, s.numbered), (0, true));
    }

    /// The ribbon's G-code button runs `app.start` through the ribbon's intent, not `ui.start`:
    /// starting the command opens the form over the job's toolpaths. Left to the generic start
    /// path it ran the engine command with no folder — the files computed, none written, the
    /// answer dropped — and showed nothing.
    #[test]
    fn starting_the_command_starts_the_form() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        h.app.start("routing.export_gcode");
        h.frames(2);
        let s = form(&h);
        assert_eq!(s.rows.len(), 1);
        assert_eq!(s.rows[0].label, "Cut (Bit)");
    }

    /// The real button: the ROUTING tab's promoted G-code button, clicked where it sits in the
    /// ribbon — the whole path a hand takes, down to the intent the button posts.
    #[test]
    fn the_ribbons_g_code_button_click_opens_the_form() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        h.call("ui.resize", json!({"width": 1800, "height": 900}));
        h.call("ui.set", json!({"tab": "ROUTING"}));
        h.frames(3);
        h.step(&json!({"click": {"handle": "toolbar:routing.export_gcode"}})).unwrap();
        h.frames(3);
        let s = form(&h);
        assert_eq!(s.rows[0].label, "Cut (Bit)");
    }

    /// Nothing to export — no routing at all, or a job without a toolpath — the status says so,
    /// with the Toolpaths panel's own words, instead of the button doing nothing.
    #[test]
    fn starting_the_command_with_nothing_to_export_says_why() {
        let mut h = Harness::new();
        // The very words the Toolpaths panel's Export carries greyed, read in this thread's
        // language — the harness has pinned it by now, so this is what the status line holds.
        let want = solidcraft_ui_text::tr_by_id("routing_panel.no_toolpaths").to_owned();
        h.app.start("routing.export_gcode");
        h.frames(2);
        assert!(h.app.dialog.is_none());
        assert!(statuses(&h).contains(&want), "a design without routing says: {:?}", statuses(&h));
        let (mut h, _sketch) = routed();
        h.app.start("routing.export_gcode");
        h.frames(2);
        assert!(h.app.dialog.is_none());
        assert!(statuses(&h).contains(&want), "a job without toolpaths says: {:?}", statuses(&h));
    }

    /// OK asks for a folder and writes one file per ticked toolpath; the status says how many and
    /// where. A row left unticked is not written.
    #[test]
    fn ok_writes_the_ticked_toolpaths_and_says_where() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        make_profile(&mut h, sketch, "Trace", 2.0);
        assert!(open(&mut h.app));
        h.frames(3);
        // Untick the second row in the open form.
        if let Some(Kind::RoutingExport(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.rows.iter_mut().find(|r| r.label.starts_with("Trace")).unwrap().checked = false;
        }
        let out = h.dir.join("cuts");
        std::fs::create_dir_all(&out).unwrap();
        let answer = out.to_string_lossy().into_owned();
        h.app.services.pick_folder = Some(Box::new(move |_: &str| Box::pin(std::future::ready(Some(answer.clone())))));
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        // Nothing was computed yet: the export waits on a regeneration beside the window, and
        // writes the frame the tick adopts it.
        settle_export(&mut h);
        let written = std::fs::read_dir(&out).unwrap().count();
        assert_eq!(written, 1, "one file for the one ticked toolpath");
        let want = solidcraft_ui_text::format("routing_export.done", &[("count", "1"), ("path", crate::display_user_path(&out.to_string_lossy()))]);
        assert!(
            h.app.messages.iter().any(|m| m.text == want),
            "the status says how many and where: {:?}",
            h.app.messages.iter().map(|m| &m.text).collect::<Vec<_>>()
        );
    }

    /// CAMCarve/routing#49, #50: a design whose set size the cut reaches outside says so in the
    /// window and offers Size to part. Where the user set the size it is unticked, and OK keeps the
    /// size unless they tick it; a design saved before there was that choice has it ticked. One whose
    /// cut stays inside is asked nothing, nor is one whose toolpath reaching out is off.
    #[test]
    fn a_part_outside_its_material_is_offered_its_own_size() {
        // The material's corner, whether the design is from before the choice, whether its box is
        // clicked, and whether the toolpath is on.
        for (x, before, click, on) in [
            (0.0, false, false, true),
            (0.0, false, true, true),
            (0.0, true, false, true),
            (0.0, true, true, true),
            (10.0, false, false, true),
            (0.0, false, false, false),
        ] {
            let (mut h, sketch) = routed();
            let id = make_profile(&mut h, sketch, "Cut", 4.0);
            // The part is 10..50 by 10..20.
            let set = json!({"width": 40.0, "height": 10.0, "x": x, "y": x, "datum": "center"});
            h.app.session.execute("routing.job_setup", &set).unwrap();
            if before {
                let mut doc: Value = serde_json::from_str(&h.app.session.doc.to_json()).unwrap();
                doc["routing"]["setup"]["job"].as_object_mut().unwrap().remove("fit_to_part").unwrap();
                h.app.session.doc = std::sync::Arc::new(solidcraft_engine::doc::Document::from_json(&doc.to_string()).unwrap());
            }
            if !on {
                h.app.session.execute("routing.toolpath.enable", &json!({"toolpath": id, "enabled": false})).unwrap();
            }
            assert!(open(&mut h.app));
            h.frames(3);
            let case = format!("{x} {before} {click} {on}");
            let asked = crate::scenario::handle_at("dialog:routing_export:fit_to_part").is_some();
            let offered = x == 0.0 && on;
            assert_eq!((asked, form(&h).fit_to_part), (offered, offered.then_some(before)), "{case}");
            if !on {
                continue;
            }
            if click {
                h.step(&json!({"click": {"handle": "dialog:routing_export:fit_to_part"}})).unwrap();
                assert_eq!(form(&h).fit_to_part, Some(!before), "{case}");
            }
            let out = h.dir.join("zero");
            let s = form(&h);
            // Closed, as its OK closes it: the question has an OK of its own.
            h.app.dialog = None;
            start(&mut h.app, s, out.to_string_lossy().into_owned());
            settle_export(&mut h);
            h.frames(3);
            let fits = offered && before != click;
            // A part outside its material is serious: the export asks before it writes.
            assert_eq!(h.app.routing_export_ask.is_some(), !fits, "{case}");
            if !fits {
                h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
                h.frames(3);
            }
            let job = h.app.session.execute("routing.job_setup", &json!({})).unwrap()["job"].clone();
            assert_eq!(job["fit_to_part"], json!(fits), "{case}: {job}");
            if !fits {
                assert_eq!((&job["width"], &job["height"], &job["x"]), (&json!(40.0), &json!(10.0), &json!(x)), "{case}: the size set is kept");
            }
            let file = std::fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
            let program = std::fs::read_to_string(file).unwrap();
            assert_eq!(program.contains("goes outside the material"), !fits, "{case}: {program}");
        }
    }

    /// A second export to the same folder keeps the first's file and says what it wrote instead.
    #[test]
    fn a_second_export_keeps_the_first_and_says_so() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        assert!(open(&mut h.app));
        let s = form(&h);
        let out = h.dir.join("twice");
        let path = out.to_string_lossy().into_owned();
        for _ in 0..2 {
            start(&mut h.app, s.clone(), path.clone());
            settle_export(&mut h);
        }
        assert!(out.join("Cut.nc").is_file() && out.join("Cut copy 1.nc").is_file());
        let want =
            solidcraft_ui_text::format("routing_export.done_copy", &[("count", "1"), ("path", crate::display_user_path(&path)), ("copy", "1")]);
        assert!(statuses(&h).contains(&want), "{:?}", statuses(&h));
    }

    /// Draws frames until a waiting export has written (or stopped), however long the worker
    /// takes; the bound only stops a hung test.
    fn settle_export(h: &mut Harness) {
        let start = std::time::Instant::now();
        while h.app.routing_export_pending.is_some() || h.app.routing_regenerating.is_some() {
            assert!(start.elapsed() < std::time::Duration::from_secs(60), "the export never finished");
            std::thread::sleep(std::time::Duration::from_millis(2));
            h.frames(1);
        }
    }

    fn statuses(h: &Harness) -> Vec<String> {
        h.app.messages.iter().map(|m| m.text.clone()).collect()
    }

    /// Review fix (P7.1): the window thread never computes a toolpath for the export. A job never
    /// computed is computed by a regeneration beside the window — `start` returns with nothing
    /// written and the computation counted on the worker — and the files are written the frame
    /// the tick adopts it, from what it kept: nothing more is computed.
    #[test]
    fn an_export_of_uncomputed_toolpaths_computes_beside_the_window_then_writes() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        make_profile(&mut h, sketch, "Trace", 2.0);
        assert!(open(&mut h.app));
        let s = form(&h);
        let out = h.dir.join("later");
        std::fs::create_dir_all(&out).unwrap();
        start(&mut h.app, s, out.to_string_lossy().into_owned());
        assert!(h.app.routing_export_pending.is_some(), "the export waits on the regeneration");
        assert!(h.app.session.routing_paths.running().is_some(), "a regeneration runs beside the window");
        settle_export(&mut h);
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2, "both toolpaths written: {:?}", statuses(&h));
        assert_eq!(h.app.session.routing_paths.computations(), 2, "only the regeneration computed, once per toolpath");
    }

    /// With every ticked toolpath's result kept, the export writes at once: no regeneration.
    #[test]
    fn an_export_of_computed_toolpaths_writes_at_once() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        h.app.session.execute("routing.toolpath.regenerate", &json!({"wait": true})).unwrap();
        let counted = h.app.session.routing_paths.computations();
        assert!(open(&mut h.app));
        let s = form(&h);
        let out = h.dir.join("now");
        std::fs::create_dir_all(&out).unwrap();
        start(&mut h.app, s, out.to_string_lossy().into_owned());
        assert!(h.app.routing_export_pending.is_none() && h.app.session.routing_paths.running().is_none(), "nothing to wait for");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
        assert_eq!(h.app.session.routing_paths.computations(), counted, "the kept result answered");
    }

    /// A toolpath the regeneration cannot compute stops the export with its name and reason, and
    /// nothing is written.
    #[test]
    fn a_toolpath_that_cannot_be_computed_stops_the_export_with_its_reason() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        assert!(open(&mut h.app));
        let s = form(&h);
        // The sketch goes: the toolpath's source is lost, so it needs attention and is skipped.
        h.app.session.execute("timeline.delete", &json!({"feature": sketch.to_string()})).unwrap();
        let out = h.dir.join("never");
        std::fs::create_dir_all(&out).unwrap();
        start(&mut h.app, s, out.to_string_lossy().into_owned());
        settle_export(&mut h);
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "nothing written");
        let said = statuses(&h);
        assert!(said.iter().any(|m| m.contains("Cut:")), "the status names the toolpath and why: {said:?}");
    }

    /// CAMCarve/routing#113: an export with a serious warning writes nothing until it is answered:
    /// Cancel leaves the folder empty, Export Anyway writes the file.
    #[test]
    fn a_serious_warning_is_asked_about_before_anything_is_written() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 25.0);
        let out = h.dir.join("asked");
        std::fs::create_dir_all(&out).unwrap();
        let files = |out: &std::path::Path| std::fs::read_dir(out).unwrap().count();
        for (button, written) in [("dialog:cancel", 0), ("dialog:ok", 1)] {
            assert!(open(&mut h.app));
            let s = form(&h);
            h.app.dialog = None;
            start(&mut h.app, s, out.to_string_lossy().into_owned());
            settle_export(&mut h);
            h.frames(3);
            let ask = h.app.routing_export_ask.as_ref().expect("the warnings are shown");
            assert!(ask.serious.iter().any(|w| w.contains("7.00 mm into the bed")), "{:?}", ask.serious);
            assert_eq!(files(&out), 0, "nothing is written while it asks");
            h.step(&json!({"click": {"handle": button}})).unwrap();
            h.frames(3);
            assert!(h.app.routing_export_ask.is_none());
            assert_eq!(files(&out), written, "{button}: {:?}", statuses(&h));
        }
    }

    /// No folder chosen: the form is back with its ticks, and nothing is written.
    #[test]
    fn cancelling_the_folder_picker_returns_to_the_form() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        let spare = make_profile(&mut h, sketch, "Spare", 2.0);
        h.app.services.pick_folder = Some(Box::new(|_: &str| Box::pin(std::future::ready(None))));
        assert!(open(&mut h.app));
        h.frames(3);
        h.step(&json!({"click": {"handle": format!("dialog:routing_export:toolpath:{spare}")}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.frames(4);
        assert_eq!(form(&h).rows.iter().map(|r| r.checked).collect::<Vec<_>>(), [true, false]);
    }

    /// Stopping the regeneration stops the export: nothing is written.
    #[test]
    fn stopping_the_regeneration_stops_the_export() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        assert!(open(&mut h.app));
        let s = form(&h);
        let out = h.dir.join("stopped");
        std::fs::create_dir_all(&out).unwrap();
        start(&mut h.app, s, out.to_string_lossy().into_owned());
        h.frames(1);
        assert!(crate::routing_tick::cancel(&mut h.app), "the regeneration is under way");
        settle_export(&mut h);
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "nothing written");
        assert!(statuses(&h).iter().any(|m| m == tr!("routing_export.stopped")), "{:?}", statuses(&h));
    }

    /// A toolpath that is off is not listed (the engine would refuse it): the line under the rows
    /// says how many are off.
    #[test]
    fn a_toolpath_that_is_off_is_not_listed() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        let off = make_profile(&mut h, sketch, "Spare", 2.0);
        h.app.session.execute("routing.toolpath.enable", &json!({"toolpath": off, "enabled": false})).unwrap();
        assert!(open(&mut h.app));
        let s = form(&h);
        assert_eq!(s.rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["Cut (Bit)"]);
        assert_eq!(s.off, 1);
        h.frames(3);
        assert!(crate::scenario::handle_at("dialog:routing_export:off").is_some(), "the line says one is off");
    }

    /// With nothing ticked the run refuses before the folder picker opens, and the window stays
    /// open with the reason.
    #[test]
    fn nothing_ticked_is_refused_before_the_picker_opens() {
        let (mut h, sketch) = routed();
        make_profile(&mut h, sketch, "Cut", 4.0);
        assert!(open(&mut h.app));
        h.frames(3);
        let mut s = form(&h);
        for row in &mut s.rows {
            row.checked = false;
        }
        // A picker that would hang the test if it were ever reached.
        h.app.services.pick_folder = Some(Box::new(|_: &str| Box::pin(std::future::pending())));
        let err = run(&mut h.app, &s).unwrap_err();
        assert_eq!(err, tr!("routing_export.none_selected"));
    }
}
