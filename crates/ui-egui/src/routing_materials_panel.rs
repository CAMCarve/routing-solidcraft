//! The Materials panel: the user's material database, grouped by category, built like the Tool
//! Database ([`crate::routing_tools_panel`]) with the same rows and keyboard
//! ([`crate::routing_shared`]). The find box looks in a material's other names too. The ribbon's
//! Materials button (`ui.start` of `routing.material.list`) opens it.
//!
//! The database is the user's, not the design's: the rows are what the last `routing.material.*`
//! command replied, read again when the panel is shown and when a material command runs outside
//! it, and nothing here makes an undo step. New and Edit open [`crate::dialogs_routing_material`].
//! Delete is asked twice, and names the design's tools that have cutting data for the material.

use serde_json::{Value, json};
use solidcraft_engine::feature_routing::{JobUnits, LaserUse, Material, MaterialCategory};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::routing_shared::{Row, RowEvents, group_header, number, two_line_row};
use crate::ui_kit;

/// The panel's title: the `routing.material.list` command's own name.
pub(crate) const TITLE_KEY: &str = "cmd.routing.material.list";

/// The categories, in the order the panel groups them and the form offers them.
pub(crate) const CATEGORIES: &[MaterialCategory] = &[
    MaterialCategory::Wood,
    MaterialCategory::Plastic,
    MaterialCategory::Metal,
    MaterialCategory::Foam,
    MaterialCategory::Composite,
    MaterialCategory::Other,
];

pub(crate) fn category_key(category: MaterialCategory) -> &'static str {
    match category {
        MaterialCategory::Wood => "routing_material.category.wood",
        MaterialCategory::Plastic => "routing_material.category.plastic",
        MaterialCategory::Metal => "routing_material.category.metal",
        MaterialCategory::Foam => "routing_material.category.foam",
        MaterialCategory::Composite => "routing_material.category.composite",
        MaterialCategory::Other => "routing_material.category.other",
    }
}

/// The category's own id: its serde name, as the commands take it.
pub(crate) fn category_id(category: MaterialCategory) -> &'static str {
    match category {
        MaterialCategory::Wood => "wood",
        MaterialCategory::Plastic => "plastic",
        MaterialCategory::Metal => "metal",
        MaterialCategory::Foam => "foam",
        MaterialCategory::Composite => "composite",
        MaterialCategory::Other => "other",
    }
}

/// The most tools the delete ask names.
const NAMED_TOOLS: usize = 4;
/// The most materials a line of what Import or Restore Starters did names.
const NAMED_MATERIALS: usize = 12;

#[derive(Default)]
pub struct MaterialsPanel {
    document: String,
    focus_pending: bool,
    /// The database as the last command replied it.
    materials: Vec<Material>,
    /// The database is to be read again before the rows are drawn.
    stale: bool,
    /// The picked material's id.
    pub picked: Option<String>,
    find: String,
    /// The categories the filter ticks; empty shows every one.
    categories: Vec<MaterialCategory>,
    /// The categories whose group is folded.
    folded: Vec<MaterialCategory>,
    /// The last command's refusal, until the next one runs.
    pub error: Option<String>,
    /// What Import or Restore Starters did, until the next command.
    note: Option<String>,
    /// The material a first Delete asked about: a second Delete removes it.
    pending_delete: Option<String>,
    /// The New or Edit form is open: once it closes the database is read again, and a material it
    /// made is picked.
    form_open: bool,
    /// The form the New or Edit form opened over, returned once that closes.
    held: Option<crate::dialogs::Dialog>,
    /// The row the arrows just moved to: it takes the keyboard focus next frame.
    request_row_focus: Option<String>,
}

/// Open the panel for the current document.
pub fn open(app: &mut SolveApp) {
    app.routing_materials_panel =
        Some(MaterialsPanel { document: app.session.document_id.clone(), focus_pending: true, stale: true, ..MaterialsPanel::default() });
}

fn current(app: &SolveApp) -> Option<&MaterialsPanel> {
    app.routing_materials_panel.as_ref().filter(|d| d.document == app.session.document_id)
}

pub(crate) fn available(app: &SolveApp) -> bool {
    current(app).is_some()
}

pub(crate) fn focus_pending(app: &SolveApp) -> bool {
    current(app).is_some_and(|d| d.focus_pending)
}

pub(crate) fn set_focus_pending(app: &mut SolveApp, pending: bool) {
    if let Some(d) = &mut app.routing_materials_panel
        && d.document == app.session.document_id
    {
        d.focus_pending = pending;
        // Shown again: another design's panel, or another SolidCraft, may have changed the database.
        d.stale |= pending;
    }
}

/// A command ran: one that changes the database has the pickers and the panel read it again.
pub(crate) fn command_ran(app: &mut SolveApp, id: &str) {
    if id.starts_with("routing.material.") && id != "routing.material.list" {
        crate::routing_material_pick::refresh(app);
        if let Some(d) = &mut app.routing_materials_panel {
            d.stale = true;
        }
    }
}

/// Whether the panel lists the material `id`, for the row menu.
pub(crate) fn holds(app: &SolveApp, id: &str) -> bool {
    current(app).is_some_and(|d| d.find_id(id).is_some())
}

/// The row menu of a material.
pub(crate) fn menu_items(app: &SolveApp, id: &str) -> Vec<crate::ui_kit::Item> {
    use crate::ui_kit::Item;
    if !holds(app, id) {
        return Vec::new();
    }
    let item = |command: &str, label: &str, icon: &'static str| Item::action(command, label, icon).with(json!({ "material": id }));
    vec![item("ui.materialEdit", "Edit", "edit"), item("ui.materialCopy", "Copy", "copy"), Item::sep(), item("ui.materialDelete", "Delete", "delete")]
}

/// Run one of [`menu_items`] on the material `id`.
pub(crate) fn menu_pick(app: &mut SolveApp, command: &str, id: &str) {
    with_panel(app, |app, d| match command {
        "ui.materialEdit" => edit(app, d, id),
        "ui.materialCopy" => {
            if let Some(reply) = run(app, d, "routing.material.copy", json!({ "material": id })) {
                d.picked = reply["material"].as_str().map(str::to_string);
            }
        }
        _ => delete_asked(app, d, id),
    });
}

pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    let menu = with_panel(app, |app, d| body(app, ui, d)).flatten();
    if let Some((at, id)) = menu {
        crate::context_menu::open_for(app, at, crate::context_menu::Target::Material { id });
    }
}

fn with_panel<T>(app: &mut SolveApp, f: impl FnOnce(&mut SolveApp, &mut MaterialsPanel) -> T) -> Option<T> {
    let mut d = app.routing_materials_panel.take().filter(|d| d.document == app.session.document_id)?;
    let out = f(app, &mut d);
    app.routing_materials_panel = Some(d);
    Some(out)
}

impl MaterialsPanel {
    fn find_id(&self, id: &str) -> Option<&Material> {
        self.materials.iter().find(|m| m.id == id)
    }
}

/// Run a material command: the panel takes the database from its reply, or keeps its refusal.
fn run(app: &mut SolveApp, d: &mut MaterialsPanel, command: &str, params: Value) -> Option<Value> {
    d.note = None;
    d.error = None;
    let read = app.run(command, params).and_then(|reply| {
        let materials = serde_json::from_value(reply["materials"].clone()).map_err(|e| e.to_string())?;
        Ok((reply, materials))
    });
    match read {
        Ok((reply, materials)) => {
            d.materials = materials;
            Some(reply)
        }
        Err(e) => {
            d.error = Some(e);
            None
        }
    }
}

fn edit(app: &mut SolveApp, d: &mut MaterialsPanel, id: &str) {
    if let Some(m) = d.materials.iter().find(|m| m.id == id) {
        d.held = crate::routing_material_pick::set_aside(app);
        crate::dialogs_routing_material::open(app, Some(m), &d.materials);
        d.form_open = true;
    }
}

/// One Delete on `id`: the first press arms the row and picks it, the second removes it.
fn delete_asked(app: &mut SolveApp, d: &mut MaterialsPanel, id: &str) {
    if d.pending_delete.as_deref() != Some(id) {
        d.picked = Some(id.to_string());
        d.pending_delete = Some(id.to_string());
        return;
    }
    d.pending_delete = None;
    run(app, d, "routing.material.delete", json!({ "material": id }));
}

/// The names of the design's tools that have cutting data for `m`, under any of its names.
fn tools_with_data(app: &SolveApp, m: &Material) -> Vec<String> {
    let tools = app.session.doc.routing.as_ref().map_or(&[][..], |r| &r.tools.tools);
    let ours = |c: &solidcraft_engine::feature_routing::Cutting| match c.material_id.as_deref() {
        Some(id) => id == m.id,
        None => m.is_named(&c.material),
    };
    tools.iter().filter(|t| t.cutting.iter().any(ours)).map(|t| t.name.clone()).collect()
}

/// What the delete ask says.
fn delete_ask(app: &SolveApp, m: &Material) -> String {
    let tools = tools_with_data(app, m);
    if tools.is_empty() {
        return tr!("routing_tools_panel.press_again", name = &m.name);
    }
    let mut names = tools.iter().take(NAMED_TOOLS).cloned().collect::<Vec<_>>().join(", ");
    if tools.len() > NAMED_TOOLS {
        names.push_str(&format!(", … ({})", tools.len()));
    }
    tr!("routing_materials_panel.delete_used", name = &m.name, tools = &names)
}

/// The units the panel and the form show thicknesses in: the job's.
pub(crate) fn job_units(app: &SolveApp) -> JobUnits {
    app.session.doc.routing.as_ref().and_then(|r| r.setup.job.as_ref()).map_or(JobUnits::Mm, |j| j.units)
}

pub(crate) fn unit_name(units: JobUnits) -> &'static str {
    match units {
        JobUnits::Mm => "mm",
        JobUnits::In => "in",
    }
}

/// Thicknesses as a list in `units`: "6.35, 19.05".
pub(crate) fn thickness_list(thicknesses: &[f64], units: JobUnits) -> String {
    thicknesses.iter().map(|t| number(t / units.mm(), 4)).collect::<Vec<_>>().join(", ")
}

fn body(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut MaterialsPanel) -> Option<(egui::Pos2, String)> {
    if app.dialog.as_ref().is_some_and(|d| !matches!(d.kind, crate::dialogs::Kind::RoutingMaterial(_))) {
        // Another form took the place of the panel's: the one put aside is given up with it.
        d.form_open = false;
        d.held = None;
    }
    if d.form_open && app.dialog.is_none() {
        d.form_open = false;
        let before: Vec<String> = d.materials.iter().map(|m| m.id.clone()).collect();
        run(app, d, "routing.material.list", json!({}));
        let made = d.materials.iter().find(|m| !before.contains(&m.id));
        if let Some(held) = d.held.take() {
            crate::routing_material_pick::put_back(app, held, made.map(|m| m.name.as_str()));
        }
        if let Some(made) = made {
            d.picked = Some(made.id.clone());
        }
        d.stale = false;
    }
    if std::mem::take(&mut d.stale)
        && let Some(reply) = run(app, d, "routing.material.list", json!({}))
    {
        // The file could not be made: the starter materials are listed, with the reason.
        d.error = reply["starter_error"].as_str().map(str::to_string);
    }
    // A picked material that is gone takes the pick away, and the delete waiting on it.
    if d.picked.as_ref().is_some_and(|id| d.find_id(id).is_none()) {
        d.picked = None;
    }
    if d.pending_delete != d.picked {
        d.pending_delete = None;
    }
    let row_focus = d.request_row_focus.take();
    toolbar(app, ui, d);
    let rows_top = ui.cursor().top();

    // The rows scroll; what there is to say keeps its own room below them.
    let t = Tokens::get();
    let gap = ui.spacing().item_spacing.y;
    let says = strip(app, d);
    let available = ui.available_height().max(1.0);
    let room: f32 = says
        .iter()
        .map(|(text, ink)| {
            ui.painter().layout(text.clone(), egui::TextStyle::Body.resolve(ui.style()), *ink, ui.available_width()).size().y + 2.0 * gap
        })
        .sum();
    let room = if says.is_empty() { 0.0 } else { (room + t.space_8 + gap).min(available * 0.5) };
    let mut events = RowEvents::default();
    let scroll = egui::ScrollArea::vertical()
        .id_salt("routing-materials")
        .min_scrolled_height(0.0)
        .max_height((available - room).max(1.0))
        .show(ui, |ui| rows(app, ui, d, &mut events, row_focus.as_deref()));
    if !says.is_empty() {
        ui.separator();
        egui::ScrollArea::vertical().id_salt("routing-materials-says").min_scrolled_height(0.0).show(ui, |ui| {
            for (text, ink) in says {
                ui.label(egui::RichText::new(text).color(ink));
            }
        });
    }

    if let Some(id) = events.keys(ui, d.picked.as_deref()) {
        d.picked = Some(id.clone());
        d.request_row_focus = Some(id);
    }
    if events.stand_down {
        d.pending_delete = None;
    }
    if let Some(id) = events.click {
        d.picked = Some(id);
        d.note = None;
    }
    if let Some(id) = events.edit {
        edit(app, d, &id);
    }
    if let Some(id) = events.delete {
        delete_asked(app, d, &id);
    }
    // All the rows, not the room they have now: capped at that, the panel would never grow to show them.
    crate::panel_runtime::report_content_extent(ui, rows_top, scroll.content_size.y + gap + room, false);
    events.menu
}

/// What the panel says under its rows: the refusal, the delete ask or what Import or Restore did; else the
/// picked material's warning and notes.
fn strip(app: &SolveApp, d: &MaterialsPanel) -> Vec<(String, egui::Color32)> {
    let t = Tokens::get();
    let mut says = Vec::new();
    if let Some(e) = &d.error {
        says.push((e.clone(), t.error));
    }
    if let Some(m) = d.pending_delete.as_deref().and_then(|id| d.find_id(id)) {
        says.push((delete_ask(app, m), t.form_ink));
    } else if let Some(note) = &d.note {
        says.push((note.clone(), t.form_ink));
    } else if let Some(m) = d.picked.as_deref().and_then(|id| d.find_id(id)) {
        if !m.warning.is_empty() {
            says.push((m.warning.clone(), t.warning));
        }
        if !m.notes.is_empty() {
            says.push((m.notes.clone(), t.form_dim));
        }
    }
    says
}

/// Whether the panel has a form to give back once New or Edit Material closes.
pub(crate) fn holds_form(app: &SolveApp) -> bool {
    app.routing_materials_panel.as_ref().is_some_and(|d| d.held.is_some())
}

/// The find box and the category filter on one row; New Material, Import and Restore Starters on the
/// next.
fn toolbar(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut MaterialsPanel) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            category_filter(ui, d);
            let (_, response) = ui_kit::text_field_reserving(ui, &mut d.find, tr!("routing_materials_panel.find"), 0.0);
            solidcraft_ui_registry::publish_target("routing-materials:find", response.rect);
            if response.changed() {
                d.find = d.find.chars().take(256).collect();
            }
        });
    });
    ui.horizontal(|ui| {
        let new = ui.push_id("new-material", |ui| ui_kit::button(ui, tr!("cmd.routing.material.add"), ui_kit::Button::Primary)).inner;
        crate::panel_runtime::register_content_focus(ui.ctx(), &new);
        if new.clicked() {
            d.held = crate::routing_material_pick::set_aside(app);
            crate::dialogs_routing_material::open(app, None, &d.materials);
            d.form_open = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let restore = ui_kit::button(ui, tr!("routing_materials_panel.restore"), ui_kit::Button::Ghost);
            solidcraft_ui_registry::publish_target("routing-materials:restore", restore.rect);
            if restore.clicked()
                && let Some(reply) = run(app, d, "routing.material.restore_starters", json!({}))
            {
                d.note = Some(restored(&reply));
            }
            let import = ui_kit::button(ui, tr!("routing_materials_panel.import"), ui_kit::Button::Ghost);
            solidcraft_ui_registry::publish_target("routing-materials:import", import.rect);
            if import.clicked() {
                pick_import(app, d);
            }
        });
    });
}

/// Pick a material database file and add its materials to the user's.
fn pick_import(app: &mut SolveApp, d: &MaterialsPanel) {
    let document = d.document.clone();
    app.pick_file(tr!("cmd.routing.material.import"), &["json"], move |app, path| {
        let Some(path) = path else { return };
        if app.session.document_id != document {
            return;
        }
        with_panel(app, |app, d| {
            if let Some(reply) = run(app, d, "routing.material.import", json!({ "path": path })) {
                d.note = Some(imported(&reply));
            }
        });
    });
}

/// What Import did: the materials added, and for the rest why each was not or is not as in the file.
fn imported(reply: &Value) -> String {
    let names = |key: &str| {
        let all: Vec<&str> = reply[key].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        (!all.is_empty()).then(|| named(&all))
    };
    let mut says = vec![match names("added") {
        Some(names) => tr!("routing_materials_panel.imported", names = &names),
        None => tr!("routing_materials_panel.nothing_to_import").to_string(),
    }];
    says.extend(skipped_lines(reply));
    says.extend(names("kept").map(|names| tr!("routing_materials_panel.import_kept", names = &names)));
    says.extend(names("unlinked").map(|names| tr!("routing_materials_panel.import_unlinked", names = &names)));
    says.join("\n")
}

/// The first few of `names`, and how many there are when that isn't all.
fn named(names: &[&str]) -> String {
    let mut says = names.iter().take(NAMED_MATERIALS).copied().collect::<Vec<_>>().join(", ");
    if names.len() > NAMED_MATERIALS {
        says.push_str(&format!(", … ({})", names.len()));
    }
    says
}

/// A line for each material a reply says another one's name kept out, the first few when many.
fn skipped_lines(reply: &Value) -> Vec<String> {
    let skipped = reply["skipped"].as_array().map_or(&[][..], Vec::as_slice);
    let mut says: Vec<String> = skipped
        .iter()
        .take(NAMED_MATERIALS)
        .map(|s| {
            let (name, held_by) = (s["name"].as_str().unwrap_or_default(), s["held_by"].as_str().unwrap_or_default());
            tr!("routing_materials_panel.restore_skipped", name = name, held_by = held_by)
        })
        .collect();
    if skipped.len() > NAMED_MATERIALS {
        says.push(format!("… ({})", skipped.len()));
    }
    says
}

/// What Restore Starters did: the materials added, and the ones another material's name kept out.
fn restored(reply: &Value) -> String {
    let added: Vec<&str> = reply["added"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut says = if added.is_empty() {
        tr!("routing_materials_panel.nothing_to_restore").to_string()
    } else {
        tr!("routing_materials_panel.restored", names = &added.join(", "))
    };
    for line in skipped_lines(reply) {
        says.push('\n');
        says.push_str(&line);
    }
    says
}

/// The category filter beside the find box, with how many materials each holds under the find box.
fn category_filter(ui: &mut egui::Ui, d: &mut MaterialsPanel) {
    let label = match d.categories.as_slice() {
        [] => tr!("routing_materials_panel.all_categories").to_string(),
        [one] => solidcraft_ui_text::tr_by_id(category_key(*one)).to_string(),
        many => tr!("routing_materials_panel.n_categories", count = &many.len().to_string()),
    };
    let response = ui_kit::button(ui, format!("{label} ▾"), ui_kit::Button::Ghost);
    solidcraft_ui_registry::publish_target("routing-materials:filter", response.rect);
    let popup =
        ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    popup.show(|ui| {
        ui.set_min_width(180.0);
        let all = ui_kit::text_button(ui, tr!("routing_materials_panel.all_categories"), !d.categories.is_empty());
        solidcraft_ui_registry::publish_target("routing-materials:filter:all", all.rect);
        if all.clicked() {
            d.categories.clear();
        }
        for category in CATEGORIES {
            let count = d.materials.iter().filter(|m| m.category == *category && found(m, &d.find)).count();
            let label = format!("{} ({count})", solidcraft_ui_text::tr_by_id(category_key(*category)));
            let mut on = d.categories.contains(category);
            let r = ui_kit::checkbox(ui, &label, &mut on);
            solidcraft_ui_registry::publish_target(&format!("routing-materials:filter:{}", category_id(*category)), r.rect);
            if r.changed() {
                d.categories.retain(|c| c != category);
                if on {
                    d.categories.push(*category);
                }
            }
        }
    });
}

/// Whether one of the material's names holds the find box's text, in any case.
fn found(m: &Material, find: &str) -> bool {
    let find = find.trim().to_lowercase();
    find.is_empty() || m.names().any(|n| n.to_lowercase().contains(&find))
}

/// The grouped rows: a header per category that holds a match, then its materials by name.
fn rows(app: &SolveApp, ui: &mut egui::Ui, d: &mut MaterialsPanel, events: &mut RowEvents, row_focus: Option<&str>) {
    let shown = |m: &&Material| found(m, &d.find) && (d.categories.is_empty() || d.categories.contains(&m.category));
    let mut visible: Vec<&Material> = d.materials.iter().filter(shown).collect();
    if visible.is_empty() {
        // An unreadable database says so below: it isn't an empty one.
        if d.materials.is_empty() && d.error.is_none() {
            ui.label(tr!("routing_materials_panel.empty"));
        } else if !d.materials.is_empty() {
            ui.label(tr!("routing_materials_panel.no_matches"));
        }
        return;
    }
    visible.sort_by_key(|m| m.name.to_lowercase());
    let units = job_units(app);
    let setup = app.session.doc.routing.as_ref().map(|r| &r.setup);
    let job = setup.and_then(|s| s.material_name.as_deref()).filter(|n| !n.trim().is_empty());
    // The job's material by its id when the job picked it from the database (#96), else by name.
    let job_id = setup.and_then(|s| s.material.as_ref()).map(|m| m.material.id.as_str()).filter(|i| !i.is_empty());
    let in_job = |m: &Material| match job_id {
        Some(id) => m.id == id,
        None => job.is_some_and(|n| m.is_named(n)),
    };
    let mut folded = d.folded.clone();
    for category in CATEGORIES {
        let group: Vec<&&Material> = visible.iter().filter(|m| m.category == *category).collect();
        if group.is_empty() {
            continue;
        }
        let mut open = !folded.contains(category);
        let label = format!("{} ({})", solidcraft_ui_text::tr_by_id(category_key(*category)), group.len());
        group_header(ui, &format!("routing-materials:group:{}", category_id(*category)), None, label, &mut open);
        folded.retain(|c| c != category);
        if !open {
            folded.push(*category);
            continue;
        }
        for m in group {
            let right: Vec<String> = in_job(m).then(|| tr!("routing_materials_panel.in_job").to_string()).into_iter().collect();
            let second = second_line(m, &d.materials, units);
            let row = Row {
                id: &m.id,
                handle: format!("material:{}", m.id),
                icon: "material",
                name: &m.name,
                right: &right,
                second: second.as_deref().unwrap_or(tr!("routing_materials_panel.no_details")),
                has_data: second.is_some(),
                picked: d.picked.as_deref() == Some(m.id.as_str()),
                take_focus: row_focus == Some(m.id.as_str()),
            };
            two_line_row(ui, &row, events);
        }
    }
    d.folded = folded;
}

/// The row's second line: the sheet thicknesses, what it cuts like, and that a laser must not cut
/// it. `None` when the material says none of them.
fn second_line(m: &Material, all: &[Material], units: JobUnits) -> Option<String> {
    let mut parts = Vec::new();
    if !m.thicknesses.is_empty() {
        parts.push(format!("{} {}", thickness_list(&m.thicknesses, units), unit_name(units)));
    }
    if let Some(like) = m.cuts_like.as_deref().and_then(|id| all.iter().find(|o| o.id == id)) {
        parts.push(tr!("routing_materials_panel.cuts_like", like = &like.name));
    }
    if m.laser == LaserUse::No {
        parts.push(tr!("routing_materials_panel.no_laser").to_string());
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[cfg(test)]
#[path = "routing_materials_panel_tests.rs"]
pub(crate) mod tests;
