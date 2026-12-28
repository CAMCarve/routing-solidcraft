//! The small pieces the routing library panels share: the job's material and machine chips, the
//! text ellipsised to a row, and the number formatting they show. One implementation each, so the
//! panels draw them alike. The Tools and the Materials
//! panel also share their group headers, their two-line rows and the keyboard on them; the Materials and
//! the Machines panel the list they draw, and what they say of a command that changed several.

use serde_json::Value;
use solidcraft_theme::Tokens;

use crate::ui_kit::{self, BackingTooltipExt as _};

/// The ribbon tab the library panels belong to.
pub(crate) const ROUTING_TAB: &str = "ROUTING";

/// Whether the person took the Routing tab off the ribbon.
fn routing_tab_hidden(app: &crate::SolveApp) -> bool {
    app.preferences.hidden_toolbar_tabs.iter().any(|tab| tab == ROUTING_TAB)
}

/// Whether the library panels may show: on the Routing tab, or anywhere when the person took that
/// tab off the ribbon (the command search still opens them).
pub(crate) fn on_routing_tab(app: &crate::SolveApp) -> bool {
    app.ui.tab == ROUTING_TAB || routing_tab_hidden(app)
}

/// Bring the Routing tab forward, for a library panel opened from elsewhere (the command search,
/// a form's button): it shows only there. A ribbon without the tab is left as it is.
pub(crate) fn show_routing_tab(app: &mut crate::SolveApp) {
    if !on_routing_tab(app) {
        app.ui.tab = ROUTING_TAB.to_string();
    }
}

/// The id of a library panel's header button that adds one (a tool, a machine, a material).
pub(crate) const NEW: &str = "new";

/// One action of a library panel's header: its button (only [`NEW`]) or a row of its ⋯ menu. `why`
/// is the reason it cannot act now; it is off while there is one.
pub(crate) struct HeaderAction {
    pub id: &'static str,
    pub label: String,
    pub why: Option<String>,
}

impl HeaderAction {
    pub(crate) fn new(id: &'static str, label: impl Into<String>, why: Option<String>) -> Self {
        Self { id, label: label.into(), why }
    }
}

/// The room egui gives a separator line, shared by the library panels' own lines.
pub(crate) const SEPARATOR: f32 = 6.0;

/// One of the job's chips: the material or the machine, or `placeholder` ("No material") when the
/// job has not set it. The kit's chip; `handle` is its target.
pub(crate) fn chip(ui: &mut egui::Ui, handle: &str, value: &str, placeholder: &str) -> egui::Response {
    let text = if value.is_empty() { placeholder } else { value };
    let response = ui_kit::choice_chip(ui, handle, text, false);
    solidcraft_ui_registry::publish_target(handle, response.rect);
    response.backing_on_hover_text(text.to_string())
}

/// A panel's filter beside its find box: the kit's dropdown, as wide as what it shows, that stays
/// open while its boxes are ticked. `handle` is its target; `add` draws the choices.
pub(crate) fn filter_menu(ui: &mut egui::Ui, handle: &str, current: &str, add: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let t = Tokens::get();
    let width =
        ui.painter().layout_no_wrap(current.to_owned(), egui::FontId::proportional(t.font_label), t.form_ink).size().x + t.space_24 + t.space_8;
    let response = ui
        .allocate_ui(egui::vec2(width, t.control_height), |ui| {
            ui_kit::dropdown_menu_with_close_behavior(ui, handle, current, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                ui.set_min_width(180.0);
                add(ui);
            })
        })
        .inner;
    solidcraft_ui_registry::publish_target(handle, response.rect);
    response
}

/// The height of a line of body text as the panel shows it, wrapped at the panel's width.
pub(crate) fn wrapped_height(ui: &egui::Ui, text: &str) -> f32 {
    // The colour does not change the height; any theme colour measures the same.
    ui.painter().layout(text.to_owned(), egui::TextStyle::Body.resolve(ui.style()), Tokens::get().form_ink, ui.available_width()).size().y
}

/// A number as shown: up to `decimals` places, trailing zeros dropped (the 2D dialogs' own form).
pub(crate) fn number(v: f64, decimals: u8) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let text = format!("{v:.decimals$}", decimals = usize::from(decimals));
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-" { "0".into() } else { text.to_string() }
}

/// One row of a menu: its label at the left and a note at the right, the reason it is off when it
/// is. True when the row was clicked and can act. `handle` is its target.
pub(crate) fn menu_row(ui: &mut egui::Ui, handle: &str, label: &str, note: Option<&str>, enabled: bool) -> bool {
    let t = Tokens::get();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), t.control_height), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label.to_string()));
    if enabled && response.clicked() {
        response.request_focus();
        return true;
    }
    if enabled && response.hovered() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    let ink = if enabled { t.form_ink } else { t.form_dim };
    let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(t.font_label), ink);
    // The label at the row's left and its reason at the right, both on the row's middle.
    let at = egui::Align2::LEFT_CENTER.anchor_size(rect.left_center() + egui::vec2(t.space_8, 0.0), galley.size()).min;
    ui.painter().galley(at, galley, ink);
    if let Some(note) = note {
        let g = ui.painter().layout_no_wrap(note.to_string(), egui::FontId::proportional(t.font_small), t.form_dim);
        let at = egui::Align2::RIGHT_CENTER.anchor_size(rect.right_center() - egui::vec2(t.space_8, 0.0), g.size()).min;
        ui.painter().galley(at, g, t.form_dim);
    }
    solidcraft_ui_registry::publish_target(handle, rect);
    false
}

/// What a panel's rows and the keyboard on them produced this frame.
#[derive(Default)]
pub(crate) struct RowEvents {
    /// The row picked by a click or the arrows (the pick follows it).
    pub click: Option<String>,
    /// The row double-clicked, or the row Enter opened: its Edit form opens.
    pub edit: Option<String>,
    /// A right-click: the row menu opens there.
    pub menu: Option<(egui::Pos2, String)>,
    /// Delete pressed on the picked row: it is asked about.
    pub delete: Option<String>,
    /// The groups folded or unfolded: their key and whether they are open now.
    pub folds: Vec<(String, bool)>,
}

/// A panel's list for one frame: its groups and rows in the order they are drawn, drawn by the kit's
/// Browser ([`List::show`]).
#[derive(Default)]
pub(crate) struct List {
    entries: Vec<Entry>,
}

enum Entry {
    Group { key: String, handle: String, icon: Option<&'static str>, label: String, open: bool },
    Item { id: String, handle: String, icon: &'static str, name: String, figures: String, second: String, picked: bool, depth: usize },
}

/// One row of a panel: its icon, its name and its figures, over a second line.
pub(crate) struct Row<'a> {
    pub id: &'a str,
    /// The row's target.
    pub handle: String,
    pub icon: &'static str,
    pub name: &'a str,
    /// The figures after the name, the rightmost first.
    pub right: &'a [String],
    pub second: &'a str,
    pub picked: bool,
}

/// The kit Browser's id of a row, from its handle: stable from frame to frame.
fn node_id(handle: &str) -> ui_kit::browser::NodeId {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::hash::DefaultHasher::new();
    handle.hash(&mut hasher);
    hasher.finish()
}

impl List {
    /// A group's header over its rows: its fold, its icon when it has one, and its label. `key` is
    /// what [`RowEvents::folds`] names it by; `handle` its target.
    pub(crate) fn group(&mut self, key: &str, handle: &str, icon: Option<&'static str>, label: String, open: bool) {
        self.entries.push(Entry::Group { key: key.to_string(), handle: handle.to_string(), icon, label, open });
    }

    /// One row, under the last group when there is one.
    pub(crate) fn row(&mut self, row: &Row<'_>) {
        let depth = usize::from(self.entries.iter().any(|e| matches!(e, Entry::Group { .. })));
        let figures = row.right.iter().rev().cloned().collect::<Vec<_>>().join("   ");
        self.entries.push(Entry::Item {
            id: row.id.to_string(),
            handle: row.handle.clone(),
            icon: row.icon,
            name: row.name.to_string(),
            figures,
            second: row.second.to_string(),
            picked: row.picked,
            depth,
        });
    }

    /// Draw the list with the kit's Browser in the caller's scroll: a click or the arrows pick a row,
    /// a double-click or Enter opens it, a right-click opens its menu, Left and Right fold a group,
    /// and Delete asks about the picked row while the list has the keyboard. With a form open
    /// (`form_open`), Enter and Delete are the form's: its OK, and its fields' editing.
    pub(crate) fn show(self, ui: &mut egui::Ui, state: &mut ui_kit::browser::BrowserState, picked: Option<&str>, form_open: bool) -> RowEvents {
        use ui_kit::browser::{Browser, Event, Node, NodeMenu, Selectable, Style};
        let mut ids: Vec<(ui_kit::browser::NodeId, String, bool)> = Vec::new();
        let output = Browser::new(state, Style::default(), 0).scroll(false).keyboard(true).enter_opens(!form_open).show(ui, |rows| {
            for entry in &self.entries {
                match entry {
                    Entry::Group { key, handle, icon, label, open } => {
                        let id = node_id(handle);
                        ids.push((id, key.clone(), true));
                        let row = ui_kit::Row { fold: Some(*open), icon: icon.unwrap_or(""), label, handle: Some(handle), ..Default::default() };
                        let out = rows.row(Node { id, key: handle, row, click_folds: true, ..Default::default() });
                        if let Some(rect) = out.rect {
                            solidcraft_ui_registry::publish_target(handle, rect);
                        }
                    }
                    Entry::Item { id: item, handle, icon, name, figures, second, picked, depth } => {
                        let id = node_id(handle);
                        ids.push((id, item.clone(), false));
                        let row = ui_kit::Row {
                            depth: *depth,
                            icon,
                            label: name,
                            name: true,
                            handle: Some(handle),
                            selected: *picked,
                            secondary: figures,
                            subtitle: second,
                            ..Default::default()
                        };
                        let out = rows.row(Node { id, key: handle, row, select: Selectable::Yes(0), menu: NodeMenu::Host, ..Default::default() });
                        if let Some(rect) = out.rect {
                            solidcraft_ui_registry::publish_target(handle, rect);
                        }
                        // The row is an item of a list to a screen reader: its name is its label.
                        if let Some(widget) = out.widget {
                            rows.ui().ctx().accesskit_node_builder(widget, |node| {
                                node.set_role(egui::accesskit::Role::ListItem);
                                node.set_label(name.as_str());
                            });
                        }
                    }
                }
            }
        });
        let name_of = |id: ui_kit::browser::NodeId| ids.iter().find(|(n, ..)| *n == id).map(|(_, name, group)| (name.clone(), *group));
        let mut events = RowEvents::default();
        for event in output.events {
            match event {
                Event::Select { id, .. } => events.click = name_of(id).filter(|(_, group)| !group).map(|(name, _)| name),
                Event::Open(id) => events.edit = name_of(id).filter(|(_, group)| !group).map(|(name, _)| name),
                Event::Menu { id, at } => events.menu = name_of(id).filter(|(_, group)| !group).map(|(name, _)| (at, name)),
                Event::Fold { id, open } => {
                    if let Some((key, true)) = name_of(id) {
                        events.folds.push((key, open));
                    }
                }
                _ => {}
            }
        }
        // Not while a form, a text field or a modal card has the keys: Backspace there edits text.
        let keys_free = !form_open && !ui.ctx().egui_wants_keyboard_input() && !ui_kit::Container::modal_input_blocked(ui.ctx());
        if state.focused() && keys_free {
            let ctx = ui.ctx();
            let held = (ctx.viewport_id(), ctx.cumulative_pass_nr());
            ctx.data_mut(|d| d.insert_temp(keys_id(), held));
        }
        if state.focused() && keys_free && ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)) {
            events.delete = picked.map(str::to_string);
        }
        events
    }
}

/// A panel's list, scrolling, over what the panel has to say (`says`: each line and its ink), which
/// keeps its own room below, at most half. `target` names the two scrolls.
pub(crate) fn list_over_says(
    ui: &mut egui::Ui,
    target: &str,
    says: Vec<(String, egui::Color32)>,
    rows: impl FnOnce(&mut egui::Ui) -> RowEvents,
) -> RowEvents {
    let rows_top = ui.cursor().top();
    let gap = ui.spacing().item_spacing.y;
    let available = ui.available_height().max(1.0);
    let room: f32 = says
        .iter()
        .map(|(text, ink)| {
            ui.painter().layout(text.clone(), egui::TextStyle::Body.resolve(ui.style()), *ink, ui.available_width()).size().y + 2.0 * gap
        })
        .sum();
    let room = if says.is_empty() { 0.0 } else { (room + Tokens::get().space_8 + gap).min(available * 0.5) };
    let scroll = egui::ScrollArea::vertical().id_salt(target).min_scrolled_height(0.0).max_height((available - room).max(1.0)).show(ui, rows);
    let events = scroll.inner;
    if !says.is_empty() {
        ui.separator();
        egui::ScrollArea::vertical().id_salt(format!("{target}-says")).min_scrolled_height(0.0).show(ui, |ui| {
            for (text, ink) in says {
                ui.label(egui::RichText::new(text).color(ink));
            }
        });
    }
    // All the rows, not the room they have now: capped at that, the panel would never grow to show them.
    crate::panel_runtime::report_content_extent(ui, rows_top, scroll.content_size.y + gap + room, false);
    events
}

/// The first `most` of `names`, and how many there are when that isn't all.
pub(crate) fn first_names<T: AsRef<str>>(names: &[T], most: usize) -> String {
    let mut says = names.iter().take(most).map(AsRef::as_ref).collect::<Vec<&str>>().join(", ");
    if names.len() > most {
        says.push_str(&format!(", … ({})", names.len()));
    }
    says
}

/// A line for each entry a command's reply says it left out, by its name and the name of the one that
/// kept it out: the first few when many.
pub(crate) fn skipped_lines(reply: &Value, line: impl Fn(&str, &str) -> String) -> Vec<String> {
    const MOST: usize = 12;
    let skipped = reply["skipped"].as_array().map_or(&[][..], Vec::as_slice);
    let mut says: Vec<String> =
        skipped.iter().take(MOST).map(|s| line(s["name"].as_str().unwrap_or_default(), s["held_by"].as_str().unwrap_or_default())).collect();
    if skipped.len() > MOST {
        says.push(format!("… ({})", skipped.len()));
    }
    says
}

/// How tall a right-hand panel opens with no size of its own asked for, in a 1280 × 720 window.
#[cfg(test)]
pub(crate) fn opened_height(h: &mut crate::scenario::Harness, start: &str, instance: &str) -> f32 {
    h.call("ui.resize", serde_json::json!({"width": 1280, "height": 720}));
    h.step(&serde_json::json!({ "start": start })).unwrap();
    h.frames(8);
    panel_height(h, instance)
}

/// How tall the panel `instance` is now.
#[cfg(test)]
pub(crate) fn panel_height(h: &crate::scenario::Harness, instance: &str) -> f32 {
    let frame = h.app.universal_panel_frame().unwrap();
    let section = frame.layout.sections.iter().find(|s| s.instance.0 == instance).unwrap();
    crate::panel_runtime::egui_rect(section.outer).height()
}

/// Press a library panel's header action as a person does: its header button, or else its row of
/// the header's ⋯ menu, opened first. `instance` is the panel (`tools`, `machines`, `materials`).
#[cfg(test)]
pub(crate) fn press_header(h: &mut crate::scenario::Harness, instance: &str, action: &str) {
    use crate::panel_runtime::{HostControlTarget, HostPointerTarget};
    use solidcraft_engine::panels::{ControlId, InstanceId};
    let id = InstanceId(instance.into());
    let button = HostControlTarget::Pointer(HostPointerTarget::HeaderAction { instance: id.clone(), action: ControlId(action.into()) });
    let row = HostControlTarget::Content { instance: id.clone(), action: ControlId(action.into()) };
    if host_control(h, &button).is_none() {
        host_click(h, &HostControlTarget::Pointer(HostPointerTarget::Menu { instance: id }));
        host_click(h, &row);
    } else {
        host_click(h, &button);
    }
}

#[cfg(test)]
fn host_control(h: &crate::scenario::Harness, target: &crate::panel_runtime::HostControlTarget) -> Option<egui::Rect> {
    let frame = h.app.universal_panel_frame()?;
    frame.controls.iter().find(|c| &c.target == target).map(|c| crate::panel_runtime::egui_rect(c.bounds))
}

/// A host control clicked at its centre.
#[cfg(test)]
fn host_click(h: &mut crate::scenario::Harness, target: &crate::panel_runtime::HostControlTarget) {
    let at = host_control(h, target).unwrap_or_else(|| panic!("missing host control {target:?}")).center();
    h.call("ui.click", serde_json::json!({"x": at.x, "y": at.y}));
    h.frames(3);
}

/// The window, and its pass, in which a Routing library list was last drawn with a row holding
/// the keyboard.
pub(crate) fn keys_id() -> egui::Id {
    egui::Id::unique("routing_list_holds_keys")
}

/// Whether a row of the Tools, Materials or Machines panel holds the keyboard: its list was drawn
/// with the keys in this window, this pass or the last. A list hidden behind another tab or
/// workspace keeps its focus flag but isn't drawn, so it doesn't count; nor does one in a panel
/// popped out into its own window, whose passes are counted apart. The app's own Delete and
/// Backspace leave the design selection alone then: the row asks about its own item.
pub(crate) fn a_list_has_keys(ctx: &egui::Context) -> bool {
    let here = ctx.viewport_id();
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(egui::ViewportId, u64)>(keys_id())).is_some_and(|(window, at)| window == here && at + 1 >= pass)
}
