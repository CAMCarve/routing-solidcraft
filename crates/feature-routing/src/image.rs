//! The photo V-carve's parameters and the image reliefs' placement.
//!
//! Ported from `CAMCarve/carvepath` `crates/engine/src/image.rs` at `78e6a0c` (`ImagePlace`,
//! `ImageRelief`, `LineDir`, `PhotoParams`).
//!
//! | Rust              | Upstream           |
//! |-------------------|--------------------|
//! | [`ImagePlace`]    | `ImagePlace`       |
//! | [`ImageRelief`]   | `ImageRelief`      |
//! | [`LineDir`]       | `LineDir`          |
//! | [`PhotoParams`]   | `PhotoParams`      |
//!
//! Deviations: upstream's `ImagePlace` named the image file in the plugin's "images" folder — a
//! host workaround. Natively the image is a source reference (P3.2), so [`ImagePlace`] holds the
//! placement only, as `solidcore-toolpath`'s does, dropping the name one. The width rule is not
//! repeated here: `solidcore-toolpath`'s `ImagePlace::check` runs it, more strictly (with the
//! image's proportions and finiteness), when P4.3 places the image — two validators of one value
//! drift (the P2.1 review's finding 1). The relief's sampling (`heightmap`) and the grooves
//! themselves are `solidcore-toolpath`'s, and the photo groove's black depth is computed there
//! (`PhotoSpec::black_depth`).

use serde::{Deserialize, Serialize};

use crate::tool::Tool;

/// Where an image lies on the stock.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ImagePlace {
    /// Width on the stock, mm.
    pub width: f64,
    /// Height on the stock, mm; `None`: the image's own proportions set it. Not a setting of the
    /// document's: the engine sets it from the canvas's shown proportions when a canvas is shown
    /// stretched apart from its picture's shape (#45), on the toolpath it computes, so it never
    /// loads or saves.
    #[serde(skip)]
    pub height: Option<f64>,
    /// Lower-left corner on the stock, mm.
    pub x: f64,
    pub y: f64,
    /// Swap black and white.
    pub invert: bool,
}

impl Default for ImagePlace {
    fn default() -> Self {
        ImagePlace { width: 100.0, height: None, x: 0.0, y: 0.0, invert: false }
    }
}

/// A grayscale image as a relief: where it lies, and how tall it stands.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ImageRelief {
    #[serde(flatten)]
    pub place: ImagePlace,
    /// Height from black to white, mm.
    pub depth: f64,
}

impl Default for ImageRelief {
    fn default() -> Self {
        ImageRelief { place: ImagePlace::default(), depth: 3.0 }
    }
}

/// Which way Photo V-carve's grooves run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineDir {
    #[default]
    X,
    Y,
    /// At the line angle from X (CAMCarve/routing#79).
    Angle,
    /// Alongside a picked drawn line, each groove a spacing further off (#79).
    Follow,
}

/// Photo V-carve: raster grooves cut with a V-bit, deeper (so wider and
/// darker) where the image is dark.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PhotoParams {
    pub tool: Tool,
    #[serde(flatten)]
    pub place: ImagePlace,
    /// Distance between grooves, mm.
    pub line_spacing: f64,
    /// Depth for black, mm (0: grooves just touch at black).
    pub max_depth: f64,
    /// Depth for white, mm (0: no cut at white).
    pub min_depth: f64,
    pub direction: LineDir,
    /// Lift over white runs at least this long, mm.
    pub lift_length: f64,
    /// How far below the material's top white is, mm; the grooves' depths are measured from there.
    pub start_depth: f64,
    /// The grooves' angle from X, degrees, when they run at an angle (#79).
    pub line_angle_deg: f64,
    /// A second set of grooves at 90 degrees to the first (#79).
    pub cross_hatch: bool,
}

impl Default for PhotoParams {
    fn default() -> Self {
        PhotoParams {
            tool: Tool { kind: crate::tool::ToolKind::VBit, angle_deg: 60.0, ..Tool::default() },
            place: ImagePlace::default(),
            line_spacing: 1.0,
            max_depth: 0.0,
            min_depth: 0.0,
            direction: LineDir::X,
            lift_length: 2.0,
            start_depth: 0.0,
            line_angle_deg: 0.0,
            cross_hatch: false,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;
    use crate::tool::ToolKind;

    #[test]
    fn defaults_are_upstreams() {
        let p = ImagePlace::default();
        assert_eq!((p.width, p.x, p.y, p.invert), (100.0, 0.0, 0.0, false));
        assert!(p.height.is_none(), "the picture's own proportions until the engine says otherwise");
        let r = ImageRelief::default();
        assert_eq!(r.depth, 3.0);
        let p = PhotoParams::default();
        assert_eq!((p.tool.kind, p.tool.angle_deg), (ToolKind::VBit, 60.0));
        assert_eq!((p.line_spacing, p.max_depth, p.min_depth), (1.0, 0.0, 0.0));
        assert_eq!((p.direction, p.lift_length), (LineDir::X, 2.0));
    }

    #[test]
    fn photo_params_flatten_their_place_and_round_trip() {
        let mut p =
            PhotoParams { line_spacing: 0.5, place: ImagePlace { width: 80.0, invert: true, ..ImagePlace::default() }, ..PhotoParams::default() };
        p.place.height = Some(20.0); // the engine's height: it must not ride out with the document.
        let json = serde_json::to_string(&p).unwrap();
        // The place's fields sit beside the operation's own, as upstream's flatten did. The
        // engine's height is the engine's: it is neither saved nor loaded (#45).
        assert!(json.contains("\"width\":80.0") && json.contains("\"line_spacing\":0.5"), "{json}");
        assert!(!json.contains("\"height\""), "{json}");
        let back: PhotoParams = serde_json::from_str(&json).unwrap();
        assert!(back.place.height.is_none(), "loading gives the picture's own proportions");
        assert_eq!((back.place.width, back.place.x, back.place.y, back.place.invert), (80.0, 0.0, 0.0, true));
        assert_eq!(back.line_spacing, 0.5);
        assert_eq!(back.tool.kind, ToolKind::VBit);
    }
}
