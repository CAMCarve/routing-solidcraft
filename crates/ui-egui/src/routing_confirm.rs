//! The questions the Routing tab asks before something is lost: deleting a tool, a machine, a
//! material or a toolpath, writing a job's settings into a machine, writing over a library's tools or
//! machines (CAMCarve/routing#119), and opening another toolpath over a form with changes
//! (CAMCarve/routing#117). One question waits at a time, in SolidCraft's
//! own confirmation; nothing happens until it is answered.

use serde_json::{Value, json};

use crate::SolveApp;
use crate::ui_kit;

/// The most room the things to tick take before they scroll.
const CHOICES_HEIGHT: f32 = 240.0;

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
    /// The library's tools the design has otherwise: the ones ticked are written over.
    ReplaceTools {
        library: String,
    },
    /// The machines the file `path` has otherwise: the ones ticked are written over.
    ReplaceMachines {
        path: String,
    },
}

/// One of the things a question lists, to tick.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Choice {
    pub id: String,
    pub label: String,
    pub on: bool,
}

/// A question waiting for its answer.
pub(crate) struct Confirm {
    ask: Ask,
    /// The design's session it was asked in: it waits while another tab's design is shown.
    session: u64,
    name: String,
    text: String,
    choices: Vec<Choice>,
}

/// Ask `ask` about the thing called `name`, saying `text`.
pub(crate) fn ask(app: &mut SolveApp, ask: Ask, name: &str, text: String) {
    app.routing_confirm = Some(Confirm { ask, session: app.session.uid, name: name.to_string(), text, choices: Vec::new() });
}

/// Asks which of the library's tools a save left as they were to replace with the design's, when the
/// save's `reply` has any. They are ticked: the save was asked for.
pub(crate) fn replace_tools(app: &mut SolveApp, reply: &Value) {
    let part = |p: &Value| match p.as_str() {
        Some("name") => tr!("routing_tool.name"),
        Some("shape") => tr!("routing_tool.section_geometry"),
        Some("cutting") => tr!("routing_tool.section_cutting"),
        Some("numbers") => tr!("routing_tool.number"),
        _ => tr!("routing_tool.notes"),
    };
    let what = |d: &Value| d["parts"].as_array().into_iter().flatten().map(part).collect::<Vec<_>>().join(", ");
    let library = reply["library"].as_str().unwrap_or_default().to_string();
    let text = tr!("routing_confirm.replace_tools").to_string();
    choose(app, Ask::ReplaceTools { library: library.clone() }, &library, text, choices(reply, true, what));
}

/// Asks which of the library's machines an import left as they were to replace with the file's, when
/// the import's `reply` has any. None is ticked: the user's own stay.
pub(crate) fn replace_machines(app: &mut SolveApp, path: &str, reply: &Value) {
    let text = tr!("routing_confirm.replace_machines").to_string();
    choose(app, Ask::ReplaceMachines { path: path.to_string() }, "", text, choices(reply, false, |_| String::new()));
}

fn choices(reply: &Value, on: bool, what: impl Fn(&Value) -> String) -> Vec<Choice> {
    let choice = |d: &Value| {
        let text = |key: &str| d[key].as_str().unwrap_or_default();
        let (name, held, what) = (text("name"), text("held_name"), what(d));
        let named = if name == held { name.to_string() } else { format!("{held} → {name}") };
        Choice { id: text("id").to_string(), label: if what.is_empty() { named } else { format!("{named}: {what}") }, on }
    };
    reply["differ"].as_array().into_iter().flatten().map(choice).collect()
}

fn choose(app: &mut SolveApp, ask: Ask, name: &str, text: String, choices: Vec<Choice>) {
    if !choices.is_empty() {
        app.routing_confirm = Some(Confirm { ask, session: app.session.uid, name: name.to_string(), text, choices });
    }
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
    let Some(mut confirm) = app.routing_confirm.take_if(|c| c.session == app.session.uid) else { return };
    let name = confirm.name.as_str();
    let (icon, title, ok, tone) = match confirm.ask {
        Ask::SaveMachine(_) => ("save", tr!("routing_confirm.save_title", name = name), tr!("routing_confirm.save"), ui_kit::Tone::Warning),
        Ask::OpenToolpath(_) => ("warning", tr!("routing_confirm.open_title", name = name), tr!("routing_confirm.discard"), ui_kit::Tone::Warning),
        Ask::ReplaceTools { .. } => {
            ("save", tr!("routing_confirm.replace_tools_title", name = name), tr!("routing_confirm.replace"), ui_kit::Tone::Warning)
        }
        Ask::ReplaceMachines { .. } => {
            ("import", tr!("routing_confirm.replace_machines_title").to_string(), tr!("routing_confirm.replace"), ui_kit::Tone::Warning)
        }
        _ => ("delete", tr!("routing_confirm.delete_title", name = name), solidcraft_ui_text::tr_label("Delete"), ui_kit::Tone::Danger),
    };
    // Replacing nothing is Keep's.
    let valid = confirm.choices.is_empty() || confirm.choices.iter().any(|c| c.on);
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_routing_confirm"), icon, &title)
        .tone(tone)
        .actions(ok, if confirm.choices.is_empty() { tr!("ui.cancel") } else { tr!("routing_confirm.keep") }, None)
        .show(ctx, valid, |ui| {
            ui_kit::text(ui, &confirm.text, ui_kit::Text::Note("routing_confirm:text"));
            if !confirm.choices.is_empty() {
                egui::ScrollArea::vertical().max_height(CHOICES_HEIGHT).show(ui, |ui| {
                    for choice in &mut confirm.choices {
                        let tick = ui_kit::checkbox(ui, &choice.label, &mut choice.on);
                        solidcraft_ui_registry::publish_target(&format!("routing_confirm:choice:{}", choice.id), tick.rect);
                    }
                });
            }
        });
    match action {
        ui_kit::Action::Ok => answer(app, confirm.ask, confirm.choices.into_iter().filter(|c| c.on).map(|c| c.id).collect()),
        ui_kit::Action::None if !closed => app.routing_confirm = Some(confirm),
        // Escape answers the question, not the form under it.
        _ => ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
        }),
    }
}

fn answer(app: &mut SolveApp, ask: Ask, ticked: Vec<String>) {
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
        Ask::ReplaceTools { library } => crate::routing_tools_panel::save_library(app, json!({ "name": library, "replace": ticked })),
        Ask::ReplaceMachines { path } => crate::routing_machines_panel::import(app, &path, &ticked),
        Ask::OpenToolpath(id) => {
            app.dialog = None;
            crate::dialogs_routing_2d::open_edit(app, id);
        }
    }
}
