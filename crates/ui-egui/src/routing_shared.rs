//! The small pieces the routing library panels share: the job's material and machine chips, the
//! text ellipsised to a row, and the number formatting they show. One implementation each, so the
//! panels draw them alike. The Tool Library and the Materials
//! panel also share their group headers, their two-line rows and the keyboard on them; the Materials and
//! the Machines panel the list they draw, and what they say of a command that changed several.

use serde_json::Value;
use solidcraft_theme::Tokens;

use crate::ui_kit::{self, BackingTooltipExt as _};

/// The room egui gives a separator line, shared by the library panels' own lines.
pub(crate) const SEPARATOR: f32 = 6.0;

/// One of the job's chips: the material or the machine, or the field's name when the job has not
/// set it.
pub(crate) fn chip(ui: &mut egui::Ui, handle: &str, value: &str, placeholder: &str) -> egui::Response {
    let t = Tokens::get();
    let set = !value.is_empty();
    let text = if set { value } else { placeholder };
    let ink = if set { t.form_ink } else { t.form_dim };
    let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(t.font_small), ink);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(galley.size().x + t.space_12, t.control_height - t.space_4), egui::Sense::click());
    if response.clicked() {
        response.request_focus();
    }
    if response.hovered() {
        ui.painter().rect_filled(rect, rect.height() / 2.0, t.hover);
    } else {
        ui.painter().rect_filled(rect, rect.height() / 2.0, t.overlay);
    }
    let at = egui::Align2::CENTER_CENTER.anchor_size(rect.center(), galley.size()).min;
    ui.painter().galley(at, galley, ink);
    solidcraft_ui_registry::publish_target(handle, rect);
    response.backing_on_hover_text(if set { text.to_string() } else { placeholder.to_string() })
}

/// The height of a line of body text as the panel shows it, wrapped at the panel's width.
pub(crate) fn wrapped_height(ui: &egui::Ui, text: &str) -> f32 {
    // The colour does not change the height; any theme colour measures the same.
    ui.painter().layout(text.to_owned(), egui::TextStyle::Body.resolve(ui.style()), Tokens::get().form_ink, ui.available_width()).size().y
}

/// The text trimmed to fit `width`, ending in an ellipsis when it does not: the longest prefix
/// that fits with the ellipsis, by binary search over the characters.
pub(crate) fn fit(ui: &egui::Ui, text: &str, width: f32, font: egui::FontId) -> String {
    let fits = |candidate: &str| {
        // The colour does not change the galley's size; any theme colour measures the same.
        let galley = ui.painter().layout_no_wrap(candidate.to_string(), font.clone(), Tokens::get().form_ink);
        galley.size().x <= width
    };
    if fits(text) || width <= 8.0 {
        return text.to_string();
    }
    let mut lo = 0usize;
    let mut hi = text.chars().count();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = text.chars().take(mid).collect();
        if fits(&format!("{candidate}…")) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        return "…".to_string();
    }
    let prefix: String = text.chars().take(lo).collect();
    format!("{prefix}…")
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
    /// The row clicked (the pick follows it).
    pub click: Option<String>,
    /// The row double-clicked, or the row Enter committed on: its Edit form opens.
    pub edit: Option<String>,
    /// A right-click, or the row's dots: the row menu opens there.
    pub menu: Option<(egui::Pos2, String)>,
    /// Delete pressed on the picked row: it is asked about.
    pub delete: Option<String>,
    /// The rows in the order they were drawn, for the arrows to walk.
    pub visible: Vec<String>,
    /// A row holds the keyboard.
    row_focused: bool,
}

impl RowEvents {
    /// The keyboard on the rows: Enter edits the pick, Delete asks, and the arrows
    /// walk it. The row the arrows moved to, which takes the keyboard next frame.
    pub(crate) fn keys(&mut self, ui: &egui::Ui, picked: Option<&str>) -> Option<String> {
        if !self.row_focused {
            return None;
        }
        let (down, up, enter, del) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
            )
        });
        if enter {
            self.edit = picked.map(str::to_string);
        }
        if del {
            self.delete = picked.map(str::to_string);
        }
        if !down && !up {
            return None;
        }
        let at = self.visible.iter().position(|id| Some(id.as_str()) == picked)?;
        let next = if down { at + 1 } else { at.saturating_sub(1) };
        self.visible.get(next.min(self.visible.len() - 1)).cloned()
    }
}

/// A group's header over its rows: the fold, the group's icon when it has one, and its label. A
/// click folds or unfolds it. `handle` is also the header's target.
pub(crate) fn group_header(ui: &mut egui::Ui, handle: &str, icon: Option<&'static str>, label: String, open: &mut bool) {
    let t = Tokens::get();
    let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), t.control_height + t.space_2));
    let response = ui.interact(rect, egui::Id::unique(("routing-group", handle)), egui::Sense::click());
    ui.advance_cursor_after_rect(rect);
    if response.clicked() {
        *open = !*open;
        response.request_focus();
    }
    let ink = if response.hovered() || response.has_focus() { t.form_ink } else { t.form_dim };
    if response.hovered() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    ui_kit::disclosure(ui.painter(), egui::pos2(rect.left() + t.space_12, rect.center().y), *open, ink);
    let mut label_x = t.space_24;
    if let Some(icon) = icon {
        let at = egui::pos2(rect.left() + t.space_24 + t.space_4, rect.center().y);
        ui_kit::tint::icon(ui.painter(), egui::Rect::from_center_size(at, egui::vec2(t.space_16, t.space_16)), icon, 1.0);
        label_x += t.space_4 + t.space_16 + t.space_8;
    }
    let galley = ui.painter().layout_no_wrap(label, egui::FontId::proportional(t.font_label), ink);
    let at = egui::Align2::LEFT_CENTER.anchor_size(rect.left_center() + egui::vec2(label_x, 0.0), galley.size()).min;
    ui.painter().galley(at, galley, ink);
    solidcraft_ui_registry::publish_target(handle, rect);
}

/// One two-line row of a panel: its icon, its name and the figures at the right, over a second line.
pub(crate) struct Row<'a> {
    pub id: &'a str,
    /// The row's target, and its widget's identity.
    pub handle: String,
    pub icon: &'static str,
    pub name: &'a str,
    /// The figures at the first line's right end, the rightmost first.
    pub right: &'a [String],
    pub second: &'a str,
    /// Whether the second line is data (false: a hint, in the dimmer ink).
    pub has_data: bool,
    pub picked: bool,
    /// The row takes the keyboard this frame: the arrows moved to it.
    pub take_focus: bool,
}

/// Draw `row`. A click picks it, a double-click edits it, a right-click or its dots open its menu.
pub(crate) fn two_line_row(ui: &mut egui::Ui, row: &Row<'_>, events: &mut RowEvents) {
    let t = Tokens::get();
    let height = t.font_body + t.font_small + t.space_12 + t.space_4;
    let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), height));
    let response = ui.interact(rect, egui::Id::unique(("routing-row", row.handle.as_str())), egui::Sense::click());
    ui.advance_cursor_after_rect(rect);
    // The row is a button to the keyboard and the harness: its name is its accessible label.
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, row.name.to_string()));
    if row.picked {
        ui.painter().rect_filled(rect, t.control_radius, t.selected_bg);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    let ink = if row.picked { t.selected_ink } else { t.form_ink };
    let dim = if row.picked { t.selected_ink } else { t.form_dim };
    let icon = egui::Rect::from_center_size(egui::pos2(rect.left() + t.space_16, rect.center().y), egui::vec2(t.space_16, t.space_16));
    ui_kit::tint::icon(ui.painter(), icon, row.icon, 1.0);
    // Line one: the figures from the right end, over room for the dots, then the name in what is left.
    let text_left = rect.left() + t.space_8 + t.space_16 + t.space_8;
    let text_right = rect.right() - t.space_24 - t.space_8;
    let line1 = rect.top() + t.space_4;
    let mut x = text_right;
    for figure in row.right {
        let galley = ui.painter().layout_no_wrap(figure.clone(), egui::FontId::monospace(t.font_small), dim);
        x -= galley.size().x;
        ui.painter().galley(egui::pos2(x, line1), galley, dim);
        x -= t.space_12;
    }
    let name = fit(ui, row.name, x - text_left, egui::FontId::proportional(t.font_body));
    let galley = ui.painter().layout_no_wrap(name, egui::FontId::proportional(t.font_body), ink);
    ui.painter().galley(egui::pos2(text_left, line1), galley, ink);
    // Line two.
    let second_ink = if row.has_data { dim } else { t.form_dim.lerp_to_gamma(t.control_fill, 0.4) };
    let second = fit(ui, row.second, text_right - text_left, egui::FontId::proportional(t.font_small));
    let galley = ui.painter().layout_no_wrap(second, egui::FontId::proportional(t.font_small), second_ink);
    ui.painter().galley(egui::pos2(text_left, line1 + t.font_body + t.space_2), galley, second_ink);
    // The dots at the right: the row menu's affordance, on hover and on the picked row.
    let dots = egui::Rect::from_min_size(egui::pos2(rect.right() - t.space_24, rect.top()), egui::vec2(t.space_24, rect.height()));
    if response.hovered() || row.picked {
        for i in 0..3 {
            ui.painter().circle_filled(egui::pos2(dots.center().x - 4.0 + i as f32 * 4.0, rect.center().y), 1.4, dim);
        }
    }
    let id = || row.id.to_string();
    let at = response.interact_pointer_pos().unwrap_or(rect.center());
    if response.clicked() {
        response.request_focus();
        if dots.contains(at) {
            events.menu = Some((at, id()));
        } else {
            events.click = Some(id());
        }
    }
    if response.double_clicked() {
        events.edit = Some(id());
    }
    if response.secondary_clicked() {
        events.menu = Some((at, id()));
    }
    events.row_focused |= response.has_focus();
    if row.take_focus {
        response.request_focus();
    }
    if row.picked || response.has_focus() {
        crate::panel_runtime::register_content_focus(ui.ctx(), &response);
    }
    solidcraft_ui_registry::publish_target(&row.handle, rect);
    events.visible.push(id());
}

/// A panel's list, scrolling, over what the panel has to say (`says`: each line and its ink), which
/// keeps its own room below, at most half. `target` names the two scrolls.
pub(crate) fn list_over_says(
    ui: &mut egui::Ui,
    target: &str,
    says: Vec<(String, egui::Color32)>,
    rows: impl FnOnce(&mut egui::Ui, &mut RowEvents),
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
    let mut events = RowEvents::default();
    let scroll = egui::ScrollArea::vertical()
        .id_salt(target)
        .min_scrolled_height(0.0)
        .max_height((available - room).max(1.0))
        .show(ui, |ui| rows(ui, &mut events));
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
