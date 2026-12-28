//! The Edit Tool form's live 2-D profile: the tool's silhouette drawn from the geometry fields as
//! they stand, with its diameter and flute length called out. It redraws every frame, so typing a
//! sharper angle or a longer flute is seen at once. Nothing is computed from the design: the spec is
//! the form's own values, in the tool's units.

use cad_geom::det::DetMath;
use solidcraft_engine::feature_routing::ToolKind;
use solidcraft_theme::Tokens;

use crate::routing_shared::number;

/// What the figure draws: the kind and the geometry fields as the form holds them.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub kind: ToolKind,
    /// Cutting diameter, in the tool's units (a V-bit: its widest; a tapered ball nose: where the
    /// taper ends).
    pub diameter: f64,
    pub angle_deg: f64,
    pub tip_diameter: f64,
    pub tip_radius: f64,
    /// A keyhole bit's neck above its head; 0 for other tools.
    pub neck_diameter: f64,
    /// A drag knife's blade offset; 0 for other tools.
    pub blade_offset: f64,
    pub corner_radius: f64,
    /// Cutting length; 0 when not known, and the figure draws a schematic body instead.
    pub flute_length: f64,
    /// The unit label the form's length fields show ("mm" or "in"), for the callouts.
    pub unit: &'static str,
    /// The places a length shows, the app's preference.
    pub decimals: u8,
}

/// The figure's room: wide enough for the callouts beside the tool, tall enough for the shank.
const WIDTH: f32 = 230.0;
const HEIGHT: f32 = 210.0;

/// Draw the profile in a band of `ui`'s width and the figure's own height, centred.
pub fn show(ui: &mut egui::Ui, spec: &Spec) {
    let t = Tokens::get();
    let width = ui.available_width().min(WIDTH);
    let (response, painter) = ui.allocate_painter(egui::vec2(width, HEIGHT), egui::Sense::hover());
    let rect = response.rect;
    solidcraft_ui_registry::publish_rect("dialog:routing_tool:figure", rect);
    // The drawing space: the tool stands on a baseline near the bottom, its axis at the centre,
    // or left of it when the flute callout beside it needs the room.
    let (diameter_text, flute_text) = callouts(spec);
    let font = egui::FontId::monospace(t.font_small);
    let flute_galley = flute_text.map(|text| painter.layout_no_wrap(text, font.clone(), t.form_dim));
    let baseline = rect.bottom() - 34.0;
    let top = rect.top() + 10.0;
    let label_w = flute_galley.as_ref().map_or(0.0, |g| g.size().x);
    let (Fit { scale, body_w, body_h, shank_h }, axis) = place(spec, rect.width(), baseline - top, label_w);
    let axis = rect.left() + axis;
    let diameter = (spec.diameter as f32).max(0.001);
    let shank_w = (diameter * 0.625) * scale;
    let body_top = baseline - body_h;
    let shank_top = body_top - shank_h;
    // The centre line, dashed, above and below the tool.
    painter.extend(crate::ui_kit::dashed_line(
        &[egui::pos2(axis, top - 4.0), egui::pos2(axis, baseline + 8.0)],
        rect,
        egui::Stroke::new(1.0, t.dialog_rule),
        2.0,
        4.0,
    ));
    let fill = t.control_fill;
    let ink = t.form_ink;
    // The shank; a keyhole bit's stands on its neck, drawn with its head below.
    if spec.kind != ToolKind::Keyhole {
        let shank = egui::Rect::from_min_max(egui::pos2(axis - shank_w / 2.0, shank_top), egui::pos2(axis + shank_w / 2.0, body_top));
        painter.rect(shank, t.radius_sm as f32, fill, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
    }
    // The body, per kind: a straight-sided cutter with its tip, or the laser's nozzle and beam.
    match spec.kind {
        ToolKind::EndMill => {
            let body = egui::Rect::from_min_max(egui::pos2(axis - body_w / 2.0, body_top), egui::pos2(axis + body_w / 2.0, baseline));
            painter.rect(body, t.radius_sm as f32, fill, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
            flutes(&painter, axis, body_top, baseline, body_w, ink);
        }
        ToolKind::BallNose => {
            let r = body_w / 2.0;
            let straight = (body_h - r).max(0.0);
            let centre = egui::pos2(axis, body_top + straight);
            let mut path = vec2_path(axis - r, body_top);
            path.push(egui::pos2(axis + r, body_top));
            path.push(egui::pos2(axis + r, centre.y));
            // The ball's half circle, from the right side round to the left.
            for i in 1..=16 {
                let a = std::f32::consts::PI * i as f32 / 16.0;
                path.push(centre + egui::vec2(r * a.det_cos(), r * a.det_sin()));
            }
            path.push(egui::pos2(axis - r, body_top));
            painter.add(egui::Shape::convex_polygon(path, fill, egui::Stroke::new(1.5, ink)));
            flutes(&painter, axis, body_top, centre.y, body_w, ink);
        }
        ToolKind::BullNose => {
            let r = (spec.corner_radius as f32 * scale).min(body_w / 2.0).min(body_h / 2.0);
            let mut path = vec2_path(axis - body_w / 2.0, body_top);
            path.push(egui::pos2(axis + body_w / 2.0, body_top));
            path.push(egui::pos2(axis + body_w / 2.0, baseline - r));
            path.push(egui::pos2(axis + body_w / 2.0 - r, baseline));
            path.push(egui::pos2(axis - body_w / 2.0 + r, baseline));
            path.push(egui::pos2(axis - body_w / 2.0, baseline - r));
            painter.add(egui::Shape::convex_polygon(path, fill, egui::Stroke::new(1.5, ink)));
            flutes(&painter, axis, body_top, baseline - r, body_w, ink);
        }
        ToolKind::TaperedBallNose => {
            // The taper ends where the diameter is; the ball tip hangs below it at `tip_radius`.
            let tip_r = (spec.tip_radius as f32 * scale).max(1.5);
            let taper_h = (body_h - tip_r * 2.0).max(2.0);
            let centre = egui::pos2(axis, body_top + taper_h + tip_r);
            let mut path = vec2_path(axis - body_w / 2.0, body_top);
            path.push(egui::pos2(axis + body_w / 2.0, body_top));
            path.push(egui::pos2(axis + tip_r, body_top + taper_h));
            for i in 1..=16 {
                let a = std::f32::consts::PI * i as f32 / 16.0;
                path.push(centre + egui::vec2(tip_r * a.det_cos(), tip_r * a.det_sin()));
            }
            path.push(egui::pos2(axis - tip_r, body_top + taper_h));
            painter.add(egui::Shape::convex_polygon(path, fill, egui::Stroke::new(1.5, ink)));
        }
        ToolKind::VBit => {
            // The angle opens the flanks from the widest point down to the flat tip (a point when
            // the tip diameter is 0).
            let tip = (spec.tip_diameter as f32 * scale).min(body_w);
            let half_angle = (spec.angle_deg as f32).to_radians() / 2.0;
            // The flank runs from the widest point down to the tip: the drop is the radial
            // difference over the tangent of the half angle — a 90° bit's drop is its radius,
            // tan 45° being 1. (Dividing by the half angle's radians instead drew the point 27%
            // too deep at 90°; the drill below has always run the tangent.)
            let drop = (((body_w - tip) / 2.0) / half_angle.det_tan()).min(body_h);
            let mut path = vec2_path(axis - body_w / 2.0, body_top);
            path.push(egui::pos2(axis + body_w / 2.0, body_top));
            path.push(egui::pos2(axis + tip / 2.0, body_top + drop));
            path.push(egui::pos2(axis - tip / 2.0, body_top + drop));
            painter.add(egui::Shape::convex_polygon(path, fill, egui::Stroke::new(1.5, ink)));
        }
        ToolKind::Drill => {
            // The body, then the point: two flanks meeting at the centre.
            let point_h = (body_w / 2.0 / (118.0f32.to_radians() / 2.0).det_tan()).min(body_h * 0.4);
            let mut path = vec2_path(axis - body_w / 2.0, body_top);
            path.push(egui::pos2(axis + body_w / 2.0, body_top));
            path.push(egui::pos2(axis + body_w / 2.0, baseline - point_h));
            path.push(egui::pos2(axis, baseline));
            path.push(egui::pos2(axis - body_w / 2.0, baseline - point_h));
            painter.add(egui::Shape::convex_polygon(path, fill, egui::Stroke::new(1.5, ink)));
            flutes(&painter, axis, body_top, baseline - point_h, body_w, ink);
        }
        ToolKind::ThreadMill => {
            // The body, with a thread's notches stroked down each flank.
            let body = egui::Rect::from_min_max(egui::pos2(axis - body_w / 2.0, body_top), egui::pos2(axis + body_w / 2.0, baseline));
            painter.rect(body, t.radius_sm as f32, fill, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
            let notches = 4;
            let stroke = egui::Stroke::new(1.0, ink);
            for i in 0..notches {
                let y = body_top + body_h * (i + 1) as f32 / (notches + 1) as f32;
                painter.line_segment([egui::pos2(axis + body_w / 2.0, y - 2.5), egui::pos2(axis + body_w / 2.0 - 3.5, y)], stroke);
                painter.line_segment([egui::pos2(axis + body_w / 2.0 - 3.5, y), egui::pos2(axis + body_w / 2.0, y + 2.5)], stroke);
                painter.line_segment([egui::pos2(axis - body_w / 2.0, y - 2.5), egui::pos2(axis - body_w / 2.0 + 3.5, y)], stroke);
                painter.line_segment([egui::pos2(axis - body_w / 2.0 + 3.5, y), egui::pos2(axis - body_w / 2.0, y + 2.5)], stroke);
            }
        }
        ToolKind::Keyhole => {
            // The shank's top half, the narrow neck below it, and the head at the bottom.
            let neck_w = ((spec.neck_diameter as f32) * scale).clamp(2.0, body_w);
            let neck_top = shank_top + shank_h / 2.0;
            let shank = egui::Rect::from_min_max(egui::pos2(axis - shank_w / 2.0, shank_top), egui::pos2(axis + shank_w / 2.0, neck_top));
            painter.rect(shank, t.radius_sm as f32, fill, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
            let neck = egui::Rect::from_min_max(egui::pos2(axis - neck_w / 2.0, neck_top), egui::pos2(axis + neck_w / 2.0, body_top));
            painter.rect(neck, 0.0, fill, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
            let head = egui::Rect::from_min_max(egui::pos2(axis - body_w / 2.0, body_top), egui::pos2(axis + body_w / 2.0, baseline));
            painter.rect(head, t.radius_sm as f32, fill, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
        }
        ToolKind::DragKnife => {
            // The holder, and the blade below it, its tip trailing the axis by the offset.
            let holder = egui::Rect::from_min_max(egui::pos2(axis - body_w / 2.0, body_top), egui::pos2(axis + body_w / 2.0, baseline - 10.0));
            painter.rect(holder, t.radius_sm as f32, fill, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
            let trail = ((spec.blade_offset as f32) * scale).clamp(3.0, body_w);
            let blade = [egui::pos2(axis - 2.0, baseline - 10.0), egui::pos2(axis + 2.0, baseline - 10.0), egui::pos2(axis - trail, baseline)];
            painter.add(egui::Shape::convex_polygon(blade.to_vec(), fill, egui::Stroke::new(1.5, ink)));
        }
        ToolKind::Laser => {
            // The nozzle, the beam down to the work, and the work's surface.
            let nozzle_w = diameter * 0.8 * scale;
            let nozzle = egui::Rect::from_min_max(egui::pos2(axis - nozzle_w / 2.0, shank_top), egui::pos2(axis + nozzle_w / 2.0, body_top));
            painter.rect(nozzle, t.radius_sm as f32, fill, egui::Stroke::new(1.5, ink), egui::StrokeKind::Inside);
            painter.line_segment([egui::pos2(axis, body_top + 2.0), egui::pos2(axis, baseline - 6.0)], egui::Stroke::new(3.0, t.accent));
            let work = egui::Rect::from_min_max(egui::pos2(axis - body_w, baseline - 6.0), egui::pos2(axis + body_w, baseline));
            painter.rect_filled(work, 1.0, t.form_dim);
        }
    }
    // The diameter callout under the tool: a rule with end ticks and the value.
    let y = baseline + 14.0;
    painter.line_segment([egui::pos2(axis - body_w / 2.0, y), egui::pos2(axis + body_w / 2.0, y)], egui::Stroke::new(1.0, t.form_dim));
    painter.line_segment([egui::pos2(axis - body_w / 2.0, y - 4.0), egui::pos2(axis - body_w / 2.0, y + 4.0)], egui::Stroke::new(1.0, t.form_dim));
    painter.line_segment([egui::pos2(axis + body_w / 2.0, y - 4.0), egui::pos2(axis + body_w / 2.0, y + 4.0)], egui::Stroke::new(1.0, t.form_dim));
    let galley = painter.layout_no_wrap(diameter_text, font, t.form_dim);
    painter.galley(egui::pos2(axis - galley.size().x / 2.0, y + 6.0), galley, t.form_dim);
    // The flute length beside the body, in the catalogue's word for it.
    if let Some(galley) = flute_galley {
        let x = axis + body_w / 2.0 + RULE_GAP;
        painter.line_segment([egui::pos2(x, body_top), egui::pos2(x, baseline)], egui::Stroke::new(1.0, t.form_dim));
        painter.galley(egui::pos2(x + LABEL_GAP, (body_top + baseline) / 2.0 - galley.size().y / 2.0), galley, t.form_dim);
    }
}

/// From the body's side to the flute rule, and from the rule to its label, in points.
const RULE_GAP: f32 = 12.0;
const LABEL_GAP: f32 = 6.0;
/// The room kept at the figure's sides, in points.
const EDGE: f32 = 4.0;

/// The callouts' text: the diameter under the tool, and the flute length beside it (a keyhole
/// bit's head height), none for a tool without one.
fn callouts(spec: &Spec) -> (String, Option<String>) {
    let diameter = format!("Ø {} {}", number(spec.diameter, places(spec)), spec.unit);
    let flute = (spec.flute_length > 0.0).then(|| {
        let length = number(spec.flute_length, places(spec));
        if spec.kind == ToolKind::Keyhole {
            tr!("routing_tools_panel.head", length = &length)
        } else {
            tr!("routing_tools_panel.flute", length = &length)
        }
    });
    (diameter, flute)
}

/// The tool's size and its axis, from the figure's left, so the flute callout `label_w` wide fits
/// beside it: the axis is the centre while it fits, else moved left; a tool too wide for even
/// that is drawn smaller.
fn place(spec: &Spec, width: f32, height: f32, label_w: f32) -> (Fit, f32) {
    let mut fitted = fit(spec, width, height);
    if label_w <= 0.0 {
        return (fitted, width / 2.0);
    }
    let beside = RULE_GAP + LABEL_GAP + label_w;
    // The widest body that fits with its left side at the edge and the callout at the right.
    let room = (width - 2.0 * EDGE - beside).max(width * 0.15);
    if fitted.body_w > room {
        fitted = fit(spec, room / BODY_SHARE, height);
    }
    let over = (width / 2.0 + fitted.body_w / 2.0 + beside) - (width - EDGE);
    let leftmost = EDGE + fitted.body_w / 2.0;
    (fitted, (width / 2.0 - over.max(0.0)).max(leftmost))
}

/// The places a callout shows: the app's setting, but at least 4 in inches, so a fractional-inch
/// tool reads exactly (0.125, 0.0625). Trailing zeros are dropped, so 0.5 stays 0.5.
fn places(spec: &Spec) -> u8 {
    if spec.unit == "in" { spec.decimals.max(4) } else { spec.decimals }
}

/// The widest the body is drawn, as a share of the figure's width.
const BODY_SHARE: f32 = 0.40;

/// The tool's size on the figure, in points: the scale from the tool's units, and the body's and
/// the shank's sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    scale: f32,
    body_w: f32,
    body_h: f32,
    shank_h: f32,
}

/// Fit the tool into `width` by `height`: the widest part is the diameter (the shank is
/// narrower), the height the body and the shank. Every length is the tool's own, so an inch tool
/// is drawn as its millimetre twin is: the shank follows the tool's proportions, never a fixed
/// length in one unit. The floor only shows on a short tool: a 6 mm end mill with a 12 mm flute
/// keeps the 4.2 mm shank it had.
fn fit(spec: &Spec, width: f32, height: f32) -> Fit {
    let diameter = (spec.diameter as f32).max(0.001);
    let body = if spec.flute_length > 0.0 { spec.flute_length as f32 } else { diameter * 3.0 };
    let shank = (body * 0.35).max(diameter * 0.5);
    let scale = ((width * BODY_SHARE) / diameter).min(height / (body + shank));
    Fit { scale, body_w: diameter * scale, body_h: body * scale, shank_h: shank * scale }
}

/// The two flute lines down an end mill's body.
fn flutes(painter: &egui::Painter, axis: f32, top: f32, bottom: f32, body_w: f32, ink: egui::Color32) {
    if body_w < 10.0 {
        return;
    }
    let stroke = egui::Stroke::new(1.0, ink);
    for dx in [-body_w / 4.0, body_w / 4.0] {
        painter.line_segment([egui::pos2(axis + dx, top + 3.0), egui::pos2(axis + dx, bottom - 2.0)], stroke);
    }
}

fn vec2_path(left: f32, top: f32) -> Vec<egui::Pos2> {
    vec![egui::pos2(left, top)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end_mill(diameter: f64, flute_length: f64, unit: &'static str) -> Spec {
        Spec {
            kind: ToolKind::EndMill,
            diameter,
            angle_deg: 0.0,
            tip_diameter: 0.0,
            tip_radius: 0.0,
            neck_diameter: 0.0,
            blade_offset: 0.0,
            corner_radius: 0.0,
            flute_length,
            unit,
            decimals: 3,
        }
    }

    /// An inch tool's callouts give its fractional size exactly; a millimetre tool's keep the
    /// app's places.
    #[test]
    fn an_inch_tools_callouts_are_exact() {
        // The flute callout is translated: the catalogs must be in, whichever test ran first.
        crate::i18n::install();
        let at = |d: f64, unit: &'static str| callouts(&Spec { decimals: 2, ..end_mill(d, d * 4.0, unit) });
        assert_eq!(at(0.125, "in").0, "Ø 0.125 in");
        assert_eq!(at(0.0625, "in").0, "Ø 0.0625 in");
        assert_eq!(at(0.5, "in").0, "Ø 0.5 in");
        assert_eq!(at(6.35, "mm").0, "Ø 6.35 mm");
        let flute = at(0.125, "in").1.unwrap_or_default();
        assert!(flute.contains("0.5") && !flute.contains("0.50"), "{flute}");
        assert!(at(6.35, "mm").1.unwrap_or_default().contains("25.4"));
        assert_eq!(callouts(&end_mill(6.0, 0.0, "mm")).1, None, "no flute length, no callout");
    }

    /// The flute callout stays inside the figure: a tool wide for its length with a long label
    /// (a 20 mm flute shown in inches) moves left to make room, an extreme one is drawn smaller,
    /// and a tool whose label fits stays centred at its full size.
    #[test]
    fn the_flute_callout_stays_inside_the_figure() {
        let (w, h) = (230.0, 166.0);
        let inside = |spec: &Spec, label_w: f32| {
            let (f, axis) = place(spec, w, h, label_w);
            let left = axis - f.body_w / 2.0;
            let right = axis + f.body_w / 2.0 + RULE_GAP + LABEL_GAP + label_w;
            assert!(left >= EDGE - 1e-3 && right <= w - EDGE + 1e-3, "{left}..{right} for {label_w}");
            (f, axis)
        };
        let wide = end_mill(0.75, 0.7874, "in");
        let (f, axis) = inside(&wide, 79.0);
        assert!(axis < w / 2.0, "moved left: {axis}");
        assert_eq!(f, fit(&wide, w, h), "moving was enough: full size");
        let (f, _) = inside(&wide, 150.0);
        assert!(f.body_w < fit(&wide, w, h).body_w, "too long to fit beside it: drawn smaller");
        let quarter = end_mill(0.25, 1.0, "in");
        let (f, axis) = inside(&quarter, 50.0);
        assert_eq!((f, axis), (fit(&quarter, w, h), w / 2.0), "a label that fits changes nothing");
        assert_eq!(place(&end_mill(6.0, 0.0, "mm"), w, h, 0.0).1, w / 2.0);
    }

    /// A 1/8 in end mill with a 1/2 in flute is drawn as its millimetre twin is, and its flutes
    /// fill most of the figure's height: the shank no longer stands 4 in tall over it.
    #[test]
    fn an_inch_tool_is_drawn_as_its_millimetre_twin() {
        let (w, h) = (230.0, 166.0);
        for (d, flute) in [(0.125, 0.5), (0.25, 0.75), (0.125, 0.0)] {
            let inch = fit(&end_mill(d, flute, "in"), w, h);
            let mm = fit(&end_mill(d * 25.4, flute * 25.4, "mm"), w, h);
            for (a, b) in [(inch.body_w, mm.body_w), (inch.body_h, mm.body_h), (inch.shank_h, mm.shank_h)] {
                assert!((a - b).abs() < 0.01, "{d} in: {inch:?} against {mm:?}");
            }
            assert!(inch.body_h + inch.shank_h > h * 0.95 || inch.body_w > w * 0.39, "the tool fills the figure: {inch:?}");
            assert!(inch.body_h > inch.shank_h, "the flutes are most of it: {inch:?}");
        }
        // A millimetre tool is drawn as before: its shank was 0.35 of its flutes, and still is.
        let six = fit(&end_mill(6.0, 12.0, "mm"), w, h);
        assert!((six.shank_h / six.body_h - 0.35).abs() < 0.001, "{six:?}");
    }
}
