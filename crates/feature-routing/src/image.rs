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
//! placement only, as `solidcore-toolpath`'s does; [`ImagePlace::check`] keeps the width rule and
//! drops the name one. The relief's sampling (`heightmap`) and the grooves themselves are
//! `solidcore-toolpath`'s, and the photo groove's black depth is computed there
//! (`PhotoSpec::black_depth`).

use serde::{Deserialize, Serialize};

use crate::RoutingError;
use crate::err;
use crate::tool::Tool;

/// Where an image lies on the stock.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ImagePlace {
    /// Width on the stock, mm (the height follows the image's proportions).
    pub width: f64,
    /// Lower-left corner on the stock, mm.
    pub x: f64,
    pub y: f64,
    /// Swap black and white.
    pub invert: bool,
}

impl Default for ImagePlace {
    fn default() -> Self {
        ImagePlace { width: 100.0, x: 0.0, y: 0.0, invert: false }
    }
}

impl ImagePlace {
    pub fn check(&self) -> Result<(), RoutingError> {
        if !(self.width > 0.0) {
            return err("image width must be above 0");
        }
        Ok(())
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
        let r = ImageRelief::default();
        assert_eq!(r.depth, 3.0);
        let p = PhotoParams::default();
        assert_eq!((p.tool.kind, p.tool.angle_deg), (ToolKind::VBit, 60.0));
        assert_eq!((p.line_spacing, p.max_depth, p.min_depth), (1.0, 0.0, 0.0));
        assert_eq!((p.direction, p.lift_length), (LineDir::X, 2.0));
    }

    #[test]
    fn the_place_check_keeps_the_width_rule() {
        assert!(ImagePlace::default().check().is_ok());
        // Upstream's "no image named" went with the file name: the image is a source reference.
        assert_eq!(ImagePlace { width: 0.0, ..ImagePlace::default() }.check().unwrap_err().to_string(), "image width must be above 0");
        assert_eq!(ImagePlace { width: -1.0, ..ImagePlace::default() }.check().unwrap_err().to_string(), "image width must be above 0");
    }

    #[test]
    fn photo_params_flatten_their_place_and_round_trip() {
        let p = PhotoParams { line_spacing: 0.5, place: ImagePlace { width: 80.0, invert: true, ..ImagePlace::default() }, ..PhotoParams::default() };
        let json = serde_json::to_string(&p).unwrap();
        // The place's fields sit beside the operation's own, as upstream's flatten did.
        assert!(json.contains("\"width\":80.0") && json.contains("\"line_spacing\":0.5"), "{json}");
        let back: PhotoParams = serde_json::from_str(&json).unwrap();
        assert_eq!(back.place, p.place);
        assert_eq!(back.line_spacing, 0.5);
        assert_eq!(back.tool.kind, ToolKind::VBit);
    }
}
