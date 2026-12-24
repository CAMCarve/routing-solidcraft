//! The window an export with serious warnings waits behind: what its toolpaths do, and Export
//! Anyway or Cancel. Nothing is written until it is answered.

use crate::SolveApp;
use crate::dialogs_routing_export::{self, RoutingExport};
use crate::ui_kit;

/// An export that has not been written yet, because of what its toolpaths do: the form and folder
/// it was asked with, the design it read, and its serious warnings.
pub(crate) struct Ask {
    pub(crate) form: RoutingExport,
    pub(crate) path: String,
    pub(crate) session: u64,
    pub(crate) revision: u64,
    pub(crate) serious: Vec<String>,
}

/// The window with an export's serious warnings, while one waits for its answer: Export Anyway
/// writes the files, Cancel writes nothing. It waits while another tab's design is shown.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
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
        ui_kit::Action::Ok if app.session.revision != ask.revision => dialogs_routing_export::start(app, ask.form, ask.path),
        ui_kit::Action::Ok => match app.run("routing.export_gcode", dialogs_routing_export::params(&ask.form, &ask.path)) {
            Ok(r) => dialogs_routing_export::report(app, &ask.path, &r),
            Err(e) => app.set_status(e.to_string(), true),
        },
        ui_kit::Action::None if !closed => app.routing_export_ask = Some(ask),
        _ => {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            app.set_localized_status(tr!("routing_export.not_written").to_string(), false);
        }
    }
}
