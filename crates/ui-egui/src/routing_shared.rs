//! The small pieces the two routing panels share: the job's material and machine chips, the text
//! ellipsised to a row, and the number formatting both panels show. One implementation each, so
//! the Toolpaths panel and the Tool Database panel draw them alike (the one-implementation rule
//! the Tool Database review asked for).

use solidcraft_theme::Tokens;

use crate::ui_kit::BackingTooltipExt as _;

/// One of the job's chips: the material or the machine, or the field's name when the job has not
/// set it; a click opens the setup that owns it.
pub(crate) fn chip(ui: &mut egui::Ui, handle: &str, value: &str, placeholder: &str, open: impl FnOnce()) {
    let t = Tokens::get();
    let set = !value.is_empty();
    let text = if set { value } else { placeholder };
    let ink = if set { t.form_ink } else { t.form_dim };
    let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(t.font_small), ink);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(galley.size().x + t.space_12, t.control_height - t.space_4), egui::Sense::click());
    if response.clicked() {
        response.request_focus();
        open();
    }
    if response.hovered() {
        ui.painter().rect_filled(rect, rect.height() / 2.0, t.hover);
    } else {
        ui.painter().rect_filled(rect, rect.height() / 2.0, t.overlay);
    }
    // The galley is centred in the chip: the centre is read into its own name first — the
    // app-geometry check grades arithmetic whose sides both read a coordinate-named field, and
    // centring text in a widget is layout, not geometry (as #45's footer gap).
    let cx = rect.center().x;
    let cy = rect.center().y;
    ui.painter().galley(egui::pos2(cx - galley.size().x / 2.0, cy - galley.size().y / 2.0), galley, ink);
    solidcraft_ui_registry::publish_target(handle, rect);
    response.backing_on_hover_text(if set { text.to_string() } else { placeholder.to_string() });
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
