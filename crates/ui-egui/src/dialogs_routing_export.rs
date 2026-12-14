//! File › Export G-code… and the Toolpaths panel's Export (Routing plan, phase 7): the design's
//! toolpaths in cutting order, each ticked or not, and how the job's files are written — one per
//! toolpath, one per tool, or one for the whole job. OK asks for a folder and runs
//! `routing.export_gcode` with the ticked rows, which computes each toolpath from its sources as
//! they are now; a design without a job, or with nothing ticked, refuses before the picker opens.
//!
//! The rows snapshot the design when the window opens, as the Package window's do: the export names
//! the ticked toolpaths by id, and the engine refuses a name the design lacks.

use serde_json::{Value, json};
use solidcraft_ui_text::tr;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;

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
    /// The design's toolpaths in cutting order.
    pub rows: Vec<Row>,
    /// `SPLITS`' place: the export writes one file per toolpath, per tool, or one for the job.
    pub split: usize,
    /// Number each file after what it holds.
    pub numbered: bool,
}

/// Open the window over the design's toolpaths: the ticked ones are the job's on-toolpaths. The
/// File menu's row and the Toolpaths panel's Export both gate on a job with toolpaths, and this
/// holds the same gate: a design without one never opens the window.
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
        .map(|tp| Row { id: tp.id.0, label: format!("{} ({})", tp.name, tp.kind.tool().name()), checked: tp.enabled })
        .collect();
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingExport(RoutingExport { rows, split: 0, numbered: true }), Vec::new()));
    true
}

pub fn command_id(_s: &RoutingExport) -> &'static str {
    "routing.export_gcode"
}

pub fn title(_s: &RoutingExport) -> &'static str {
    "cmd.routing.export_gcode"
}

/// The parameters the engine's export takes for the folder at `path`: the ticked toolpaths by id,
/// in cutting order, the file grouping and the numbering the form says. The job's name is left out
/// — the engine keeps it after the design.
pub fn params(s: &RoutingExport, path: &str) -> Value {
    json!({
        "path": path,
        "toolpaths": s.rows.iter().filter(|r| r.checked).map(|r| r.id).collect::<Vec<u64>>(),
        "files": SPLITS[s.split.min(SPLITS.len() - 1)],
        "numbered": s.numbered,
    })
}

/// The form's rows: the design's toolpaths in cutting order, each ticked or not, then how the
/// files are written and whether they are numbered.
pub fn rows(host: &mut impl ToolBody, s: &mut RoutingExport) {
    for row in &mut s.rows {
        let id = format!("dialog:routing_export:toolpath:{}", row.id);
        host.show([Field::toggle(&id, &row.label, &mut row.checked).target(&id)]);
    }
    let options = [tr("routing_export.split_toolpath"), tr("routing_export.split_tool"), tr("routing_export.split_job")];
    host.show([Field::choice("dialog:routing_export:split", tr("routing_export.split"), &mut s.split, &options)]);
    host.show([Field::toggle("dialog:routing_export:numbered", tr("routing_export.numbered"), &mut s.numbered)]);
}

/// OK: ask where to write, then run the engine's export over the ticked toolpaths. A design
/// without a job, or with nothing ticked, refuses here and the window stays open with its reason;
/// a failure of the command itself is said in the status, as the panel's export is.
pub fn run(app: &mut SolveApp, f: &RoutingExport) -> Result<(), String> {
    let job = app.session.doc.routing.as_ref().is_some_and(|r| r.setup.job.is_some());
    if !job {
        return Err(tr("routing_panel.no_job_setup").to_string());
    }
    if !f.rows.iter().any(|r| r.checked) {
        return Err(tr("routing_export.none_selected").to_string());
    }
    let form = f.clone();
    let document = app.session.document_id.clone();
    app.pick_folder("", move |app, path| {
        let Some(path) = path else { return };
        if app.session.document_id != document {
            return;
        }
        match app.run("routing.export_gcode", params(&form, &path)) {
            Ok(r) => report(app, &path, &r),
            Err(e) => app.set_status(e.to_string(), true),
        }
    });
    Ok(())
}

/// The status once written: how many files, and where. A warning goes to the log, as the
/// Package's do.
pub(crate) fn report(app: &mut SolveApp, path: &str, r: &Value) {
    let shown = crate::display_user_path(path).to_string();
    let count = r["files"].as_array().map_or(0, Vec::len).to_string();
    app.set_localized_status(solidcraft_ui_text::format("routing_export.done", &[("count", &count), ("path", &shown)]), false);
    if let Some(warnings) = r["warnings"].as_array() {
        for w in warnings.iter().filter_map(Value::as_str) {
            app.session.echo(format!("Export: {w}"));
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
            split: 1,
            numbered: false,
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
        assert_eq!(row.label, format!("{}…", solidcraft_ui_text::tr("file_menu.export_gcode")));
        crate::toolbar::run_file_row(&mut h.app, "export_gcode");
        h.frames(3);
        let s = form(&h);
        assert_eq!(s.rows.len(), 1);
        assert_eq!(s.rows[0].label, "Cut (Bit)");
        assert!(s.rows[0].checked, "a toolpath starts as the job leaves it");
        assert_eq!((s.split, s.numbered), (0, true));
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
        let written = std::fs::read_dir(&out).unwrap().count();
        assert_eq!(written, 1, "one file for the one ticked toolpath");
        let want = solidcraft_ui_text::format(
            "routing_export.done",
            &[("count", &"1".to_string()), ("path", &crate::display_user_path(&out.to_string_lossy()).to_string())],
        );
        assert!(
            h.app.messages.iter().any(|m| m.text == want),
            "the status says how many and where: {:?}",
            h.app.messages.iter().map(|m| &m.text).collect::<Vec<_>>()
        );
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
        assert_eq!(err, tr("routing_export.none_selected"));
    }
}
