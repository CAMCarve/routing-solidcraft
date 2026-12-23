//! What a toolpath's form offers when the design has no tool its kind cuts with: the starter
//! tools, or a new tool of that kind (CAMCarve/routing#116). The form keeps what was typed: the
//! starter library opens beside it, and New Tool puts it aside until its own form closes.

use serde_json::json;
use solidcraft_engine::feature_routing::ToolKind;
use solidcraft_engine_app::routing_libraries::STARTER;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

/// What a button of the form asked for, answered on the next frame ([`tick`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// Open the starter tool library into the design.
    Starters,
    /// Make a tool the kind cuts with.
    New,
}

/// A toolpath's form put aside while a tool is made for it.
pub(crate) struct Aside {
    dialog: Dialog,
    /// The design's session: the form belongs to it.
    session: u64,
}

/// Whether the starter library can be offered: a design that has a library of its own keeps it.
pub(crate) fn offers_starters(app: &SolveApp) -> bool {
    solidcraft_engine::recovery::data_dir().is_some() && app.session.doc.routing.as_ref().is_none_or(|r| r.setup.library.is_none())
}

/// Opens the starter tools into the design, in its undo.
pub(crate) fn open_starters(app: &mut SolveApp) -> Result<(), String> {
    app.run("routing.library.open", json!({"name": STARTER})).map(|_| ())
}

/// Opens New Tool on `kind`, or on the usual one. A toolpath's form that is open waits for it.
pub(crate) fn new_tool(app: &mut SolveApp, kind: Option<ToolKind>) {
    let session = app.session.uid;
    app.routing_form_aside = app.dialog.take_if(|d| matches!(d.kind, Kind::RoutingToolpath(_))).map(|dialog| Aside { dialog, session });
    crate::dialogs_routing_tool::open_create(app, kind);
}

/// Once a frame, before the form is drawn: answers its buttons, and brings back a form put aside
/// once New Tool closes, however it closed. Another command's form lets it go, as it does any
/// open form.
pub(crate) fn tick(app: &mut SolveApp) {
    if let Some(aside) = &app.routing_form_aside
        && app.applying.is_none()
    {
        let same = aside.session == app.session.uid;
        match &app.dialog {
            Some(d) if same && matches!(&d.kind, Kind::RoutingToolEdit(t) if t.creating) => {}
            // New Material, from New Tool: it gives that form back first.
            Some(d) if same && matches!(d.kind, Kind::RoutingMaterial(_)) => {}
            None if same && crate::routing_materials_panel::holds_form(app) => {}
            None if same => app.dialog = app.routing_form_aside.take().map(|a| a.dialog),
            _ => app.routing_form_aside = None,
        }
    }
    let Some(Kind::RoutingToolpath(form)) = app.dialog.as_mut().map(|d| &mut d.kind) else { return };
    let kind = form.makes();
    match form.tool_ask.take() {
        Some(Ask::Starters) => {
            if let Err(e) = open_starters(app) {
                app.set_status(e, true);
            }
        }
        Some(Ask::New) => new_tool(app, kind),
        None => {}
    }
}
