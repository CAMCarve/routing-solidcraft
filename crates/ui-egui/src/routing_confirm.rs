//! The questions the Routing tab asks before something is lost: deleting a tool, a machine, a
//! material or a toolpath, writing a job's settings into a machine, and opening another toolpath
//! over a form with changes (CAMCarve/routing#117). One question waits at a time, in SolidCraft's
//! own confirmation; nothing happens until it is answered.

use serde_json::json;

use crate::SolveApp;
use crate::ui_kit;

/// What is asked about, by id: a rename meanwhile changes nothing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ask {
    DeleteTool(String),
    DeleteToolpath(u64),
    /// `form`: asked from the Machine Setup, which reads its list again.
    DeleteMachine {
        id: String,
        form: bool,
    },
    DeleteMaterial(String),
    /// The Machine Setup's settings into the machine's definition.
    SaveMachine(String),
    /// Another toolpath's form, over one with changes.
    OpenToolpath(u64),
}

/// A question waiting for its answer.
pub(crate) struct Confirm {
    ask: Ask,
    /// The design's session it was asked in: it waits while another tab's design is shown.
    session: u64,
    name: String,
    text: String,
}

/// Ask `ask` about the thing called `name`, saying `text`.
pub(crate) fn ask(app: &mut SolveApp, ask: Ask, name: &str, text: String) {
    app.routing_confirm = Some(Confirm { ask, session: app.session.uid, name: name.to_string(), text });
}

/// Asks before the toolpath `id` is deleted. A toolpath the design no longer has asks nothing.
pub(crate) fn delete_toolpath(app: &mut SolveApp, id: u64) {
    if let Some(name) = toolpath_name(app, id) {
        ask(app, Ask::DeleteToolpath(id), &name, tr!("routing_confirm.toolpath").to_string());
    }
}

pub(crate) fn toolpath_name(app: &SolveApp, id: u64) -> Option<String> {
    app.session.doc.routing.as_ref()?.job.toolpaths.iter().find(|t| t.id.0 == id).map(|t| t.name.clone())
}

/// The question waiting, while there is one.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(confirm) = app.routing_confirm.take_if(|c| c.session == app.session.uid) else { return };
    let name = confirm.name.as_str();
    let (icon, title, ok, tone) = match confirm.ask {
        Ask::SaveMachine(_) => ("save", tr!("routing_confirm.save_title", name = name), tr!("routing_confirm.save"), ui_kit::Tone::Warning),
        Ask::OpenToolpath(_) => ("warning", tr!("routing_confirm.open_title", name = name), tr!("routing_confirm.discard"), ui_kit::Tone::Warning),
        _ => ("delete", tr!("routing_confirm.delete_title", name = name), solidcraft_ui_text::tr_label("Delete"), ui_kit::Tone::Danger),
    };
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_routing_confirm"), icon, &title)
        .tone(tone)
        .actions(ok, tr!("ui.cancel"), None)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &confirm.text, ui_kit::Text::Note("routing_confirm:text"));
        });
    match action {
        ui_kit::Action::Ok => answer(app, confirm.ask),
        ui_kit::Action::None if !closed => app.routing_confirm = Some(confirm),
        // Escape answers the question, not the form under it.
        _ => ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
        }),
    }
}

fn answer(app: &mut SolveApp, ask: Ask) {
    match ask {
        Ask::DeleteTool(id) => crate::routing_tools_panel::delete(app, &id),
        Ask::DeleteToolpath(id) => {
            if let Err(e) = app.run("routing.toolpath.delete", json!({ "toolpath": id })) {
                app.set_status(e, true);
            }
        }
        Ask::DeleteMachine { id, form: true } => crate::routing_machine_pick::delete(app, &id),
        Ask::DeleteMachine { id, form: false } => crate::routing_machines_panel::delete(app, &id),
        Ask::DeleteMaterial(id) => crate::routing_materials_panel::delete(app, &id),
        Ask::SaveMachine(id) => crate::routing_machine_pick::save(app, &id),
        Ask::OpenToolpath(id) => {
            app.dialog = None;
            crate::dialogs_routing_2d::open_edit(app, id);
        }
    }
}
