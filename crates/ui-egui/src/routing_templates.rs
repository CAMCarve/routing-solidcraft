//! Toolpath templates from the Browser's Toolpaths folder and the ribbon: Save as Template keeps
//! the selected toolpaths, or every one, as a file; Load Template makes a file's toolpaths over the
//! shapes picked in the view, in one undo step. What the engine refuses or warns about goes to the
//! status line, as every other Browser action's does.

use serde_json::{Value, json};
use solidcraft_engine::Sel;

use crate::SolveApp;

/// The largest template file read: a template is settings and tools, never a design's geometry,
/// so this is far more than any real one (the tool libraries read 8 MiB).
const MAX_TEMPLATE_BYTES: usize = 8 << 20;

/// The toolpaths selected now, in cutting order; none means every toolpath.
fn selected(app: &SolveApp) -> Vec<u64> {
    let Some(routing) = app.session.doc.routing.as_ref() else { return Vec::new() };
    routing
        .job
        .toolpaths
        .iter()
        .map(|tp| tp.id.0)
        .filter(|id| app.session.selection.iter().any(|s| matches!(s, Sel::Toolpath { id: picked } if picked == id)))
        .collect()
}

/// Why Save as Template cannot run now.
pub(crate) fn save_off(app: &SolveApp) -> Option<String> {
    let none = app.session.doc.routing.as_ref().is_none_or(|r| r.job.toolpaths.is_empty());
    none.then(|| tr!("routing_panel.no_toolpaths").to_string())
}

/// Why Load Template cannot run now: it makes its toolpaths over the shapes picked in the view.
pub(crate) fn load_off(app: &SolveApp) -> Option<String> {
    let shapes = crate::dialogs_routing_2d::view_sources(app, &app.session.selection);
    shapes.is_empty().then(|| tr!("routing_panel.template_pick_shapes").to_string())
}

/// Save as Template: the selected toolpaths, or every one, as `routing.template.save` gives them,
/// written where the user says. Nothing in the design changes.
pub fn save(app: &mut SolveApp) {
    let ids = selected(app);
    let params = if ids.is_empty() { json!({}) } else { json!({ "toolpaths": ids }) };
    let template = match app.run("routing.template.save", params) {
        Ok(reply) => reply["template"].clone(),
        Err(e) => return app.set_status(e.to_string(), true),
    };
    app.pick_save("toolpaths.json", &["json"], move |app, path| {
        let Some(path) = path else { return };
        let text = serde_json::to_string_pretty(&template).unwrap_or_default();
        // Written whole or not at all: an older template is never left half replaced.
        if let Err(e) = solidcraft_engine::io::safe_write::write_atomic(std::path::Path::new(&path), text.as_bytes(), false) {
            app.set_status(tr!("routing_panel.template_not_written", why = &e.to_string()), true);
        }
    });
}

/// Load Template: a template file's toolpaths, made over the shapes picked in the view now, in one
/// undo step. A template naming a tool the design lacks is refused as the engine words it.
pub fn load(app: &mut SolveApp) {
    if let Some(why) = load_off(app) {
        return app.set_status(why, true);
    }
    let sources = crate::dialogs_routing_2d::view_sources(app, &app.session.selection);
    let document = app.session.document_id.clone();
    app.pick_file(tr!("routing_panel.load_template"), &["json"], move |app, path| {
        let Some(path) = path else { return };
        // The answer belongs to the design that asked: another one open now makes nothing.
        if app.session.document_id != document {
            return;
        }
        let template = solidcraft_engine::io::vfs::read(&path, MAX_TEMPLATE_BYTES)
            .map_err(|e| e.to_string())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string()));
        match template {
            Ok(template) => {
                let reply = app.run("routing.template.load", json!({ "template": template, "sources": sources }));
                made(app, reply);
            }
            Err(why) => app.set_status(tr!("routing_panel.template_not_read", why = &why), true),
        }
    });
}

/// What loading a template said: the engine's warnings (the design's tools of another shape than
/// the template's, which it cuts with all the same) or its refusal, in the status line.
fn made(app: &mut SolveApp, reply: Result<Value, impl std::fmt::Display>) {
    match reply {
        Ok(reply) => {
            let said: Vec<&str> = reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            if !said.is_empty() {
                app.set_status(tr!("routing_panel.template_loaded_with", what = &said.join("\n")), false);
            }
        }
        Err(e) => app.set_status(e.to_string(), true),
    }
}
