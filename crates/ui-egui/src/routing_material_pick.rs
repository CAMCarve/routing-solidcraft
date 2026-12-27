//! Picking a material: one list of the user's material database, grouped by category, for the Job
//! Setup form, the Edit Tool form and the material chips of the routing panels, each with a way to
//! the Materials panel ([`crate::routing_materials_panel`]) where the list is managed.
//!
//! The list comes from `app.routing_materials`, read by [`refresh`] when a picker opens and after a
//! material command, so no frame reads the file.

use serde_json::json;
use solidcraft_engine::feature_routing::{CutMaterial, Material, Materials, starter_materials};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::routing_materials_panel::{CATEGORIES, category_key};
use crate::routing_shared::{chip, menu_row};
use crate::ui_kit;

/// Read the material database. One that can't be read offers nothing (the Materials panel says
/// why); a system with no data folder offers the starter materials, as its jobs look them up.
pub(crate) fn refresh(app: &mut SolveApp) {
    app.routing_materials = if solidcraft_engine::recovery::data_dir().is_none() {
        starter_materials().materials
    } else {
        let reply = app.session.execute("routing.material.list", &json!({}));
        reply.ok().and_then(|r| serde_json::from_value(r["materials"].clone()).ok()).unwrap_or_default()
    };
}

/// The materials a picker offers: what each choice is called, and the name it gives.
pub(crate) struct Choices {
    pub names: Vec<String>,
    pub labels: Vec<String>,
    /// The category over the choice at each place.
    pub headings: Vec<(usize, String)>,
}

impl Choices {
    /// The database's materials. First, with `none`, no material; then each of `held` the database
    /// doesn't have, said so. One it has under another name keeps the name held, so a form that
    /// changes nothing writes the same name back.
    pub(crate) fn new(materials: &[Material], held: &[&str], none: bool) -> Self {
        let mut out = Self { names: Vec::new(), labels: Vec::new(), headings: Vec::new() };
        if none {
            out.push("", tr!("routing_material_pick.none").to_string());
        }
        for name in held.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
            if out.place(name).is_none() && !materials.iter().any(|m| m.is_named(name)) {
                out.push(name, tr!("routing_material_pick.not_in_database", name = name));
            }
        }
        for category in CATEGORIES {
            let mut group: Vec<&Material> = materials.iter().filter(|m| m.category == *category).collect();
            if group.is_empty() {
                continue;
            }
            group.sort_by_key(|m| m.name.to_lowercase());
            out.headings.push((out.names.len(), solidcraft_ui_text::tr_by_id(category_key(*category)).to_string()));
            for m in group {
                let name = held.iter().find(|n| m.is_named(n)).copied().unwrap_or(&m.name);
                out.push(name, m.name.clone());
            }
        }
        out
    }

    fn push(&mut self, name: &str, label: String) {
        self.names.push(name.trim().to_string());
        self.labels.push(label);
    }

    /// Where the choice giving `name` is.
    pub(crate) fn place(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n.eq_ignore_ascii_case(name.trim()))
    }
}

/// The material `name` as cutting data is looked up for it: the job's own copy when it is the
/// job's, else the database's.
pub(crate) fn cut_material(app: &SolveApp, name: &str) -> CutMaterial {
    let job = app.session.doc.routing.as_ref().map(|r| r.setup.cut_material()).unwrap_or_default();
    if name.trim().is_empty() || job.is_named(name) {
        return if name.trim().is_empty() { CutMaterial::default() } else { job };
    }
    let found = app.routing_materials.iter().find(|m| m.is_named(name)).map(|m| {
        let like = m.cuts_like.as_ref().and_then(|id| app.routing_materials.iter().find(|o| o.id == *id));
        Materials { materials: std::iter::once(m).chain(like).cloned().collect(), ..Materials::default() }
    });
    found.and_then(|db| db.for_job(name)).map_or_else(|| CutMaterial::named(name), |m| CutMaterial::of(name, &m))
}

/// What a material chip's menu asked for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Pick {
    /// The menu opened: the database is to be read.
    Opened,
    /// Give the job this material; empty for none.
    Job(String),
    /// Open the Materials panel.
    Manage,
}

/// The job's material as a chip, and the menu under it that changes it.
pub(crate) fn material_chip(ui: &mut egui::Ui, handle: &str, app: &SolveApp, value: &str) -> Option<Pick> {
    let response = chip(ui, handle, value, tr!("routing_library_panels.no_material"));
    let mut pick = response.clicked().then_some(Pick::Opened);
    let popup = ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClick);
    popup.show(|ui| {
        ui.set_width(260.0);
        let height = (ui.ctx().content_rect().height() * 0.5).min(320.0);
        let choices = Choices::new(&app.routing_materials, &[value], true);
        let at = choices.place(value);
        egui::ScrollArea::vertical().id_salt((handle, "materials")).max_height(height).show(ui, |ui| {
            for (i, (name, label)) in choices.names.iter().zip(&choices.labels).enumerate() {
                if let Some((_, heading)) = choices.headings.iter().find(|(place, _)| *place == i) {
                    let t = Tokens::get();
                    ui.label(egui::RichText::new(heading).color(t.form_dim).size(t.font_small));
                }
                let here = (at == Some(i) && !name.is_empty()).then(|| tr!("routing_materials_panel.in_job"));
                if menu_row(ui, &format!("{handle}:{label}"), label, here, true) && at != Some(i) {
                    pick = Some(Pick::Job(name.clone()));
                }
            }
        });
        ui.separator();
        if menu_row(ui, &format!("{handle}:manage"), tr!("routing_material_pick.manage"), None, true) {
            pick = Some(Pick::Manage);
        }
    });
    pick
}

/// Do what a chip's menu asked; `Err` is the job setup's refusal.
pub(crate) fn act(app: &mut SolveApp, pick: Pick) -> Result<(), String> {
    match pick {
        Pick::Opened => refresh(app),
        Pick::Job(name) => return app.run("routing.job_setup", json!({ "material_name": name })).map(|_| ()),
        Pick::Manage => app.start("routing.material.list"),
    }
    Ok(())
}

/// Open the Materials panel when a form's Manage Materials button asked for it: a form's rows
/// can't, as they only read the app.
pub(crate) fn tick(app: &mut SolveApp) {
    let asked = match app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::RoutingSetup(s)) => std::mem::take(&mut s.manage),
        Some(Kind::RoutingToolEdit(s)) => std::mem::take(&mut s.manage),
        _ => false,
    };
    if asked {
        app.start("routing.material.list");
    }
}

/// Put the form open now aside, when it is one that picks a material: New or Edit Material opens
/// in its place, and [`put_back`] returns it.
pub(crate) fn set_aside(app: &mut SolveApp) -> Option<crate::dialogs::Dialog> {
    app.dialog.take_if(|d| matches!(d.kind, Kind::RoutingSetup(_) | Kind::RoutingToolEdit(_)))
}

/// Return the form [`set_aside`] kept; the Job Setup picks the material just made.
pub(crate) fn put_back(app: &mut SolveApp, mut held: crate::dialogs::Dialog, made: Option<&str>) {
    if let (Kind::RoutingSetup(s), Some(name)) = (&mut held.kind, made)
        && !s.machine
    {
        s.name = name.to_string();
    }
    app.dialog = Some(held);
}

#[cfg(test)]
#[path = "routing_material_pick_tests.rs"]
mod tests;
