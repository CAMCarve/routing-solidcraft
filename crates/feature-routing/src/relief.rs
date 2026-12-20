//! The 3D operations' parameters: how the model is placed and sampled, and what the cut leaves.
//!
//! Ported from `CAMCarve/carvepath` `crates/engine/src/relief.rs` at `78e6a0c` (`ReliefSource`,
//! `RasterDir`, `FinishParams`, `RoughParams`).
//!
//! | Rust              | Upstream           |
//! |-------------------|--------------------|
//! | [`ReliefSource`]  | `ReliefSource`     |
//! | [`RasterDir`]     | `RasterDir`        |
//! | [`FinishParams`]  | `FinishParams`     |
//! | [`RoughParams`]   | `RoughParams`      |
//!
//! Deviations: the heightmap sampling and the rasters themselves are `solidcore-toolpath`'s (its
//! `ReliefSource`, `RasterDir`, `FinishSpec`, `RoughSpec` and `Cutter` carry the maths; these
//! types carry the document's serde). A body-vs-image source is a choice the design makes
//! ([`RoughParams::image`], [`FinishParams::image`]); which body or file the reference resolves
//! to is the source reference's business (P3.2), so these hold the placement and depth, not a
//! file name.

use serde::{Deserialize, Serialize};

use crate::image::ImageRelief;
use crate::ops::{Direction, EdgePass};
use crate::tool::Tool;

/// Where to sample the model: its scale, how far down it sits, and how finely.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ReliefSource {
    /// Scale applied to the model in X, Y and Z, about its lowest XY corner.
    pub scale: f64,
    /// Extra scale on Z only (a flatter or deeper relief).
    pub z_scale: f64,
    /// How far below the stock top the model's highest point sits, mm.
    pub top_offset: f64,
    /// Height-map spacing in toolpath mm (0: chosen from the size and tool:
    /// about 600 samples across, no finer than a 24th of the tool).
    pub resolution: f64,
    /// With an automatic resolution: samples across, relative to the standard 600 (the job's
    /// modeling resolution).
    pub detail: f64,
}

impl Default for ReliefSource {
    fn default() -> Self {
        ReliefSource { scale: 1.0, z_scale: 1.0, top_offset: 0.0, resolution: 0.0, detail: 1.0 }
    }
}

/// Which way finishing's raster lines run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RasterDir {
    /// Lines along X.
    #[default]
    X,
    /// Lines along Y.
    Y,
    /// Along X, then again along Y.
    Xy,
    /// At `raster_angle_deg` from X.
    Angle,
}

/// Where a 3D toolpath's tool may go: its centre stays within this, or `boundary_offset` past it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Boundary {
    /// The model's box, with room for the tool to come down beside it.
    #[default]
    Around,
    /// The model's own outline seen from above.
    Model,
    /// The whole material.
    Material,
    /// The closed shapes picked beside the body.
    Shape,
}

/// How 3D finishing covers the surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishPattern {
    /// Lines side by side.
    #[default]
    Raster,
    /// Loops following the boundary, from the middle out.
    Offset,
}

/// How 3D roughing clears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoughPattern {
    /// Level by level, in loops following each area's edge.
    #[default]
    Offset,
    /// Level by level, in lines side by side with a pass round the edge.
    Raster,
    /// In lines side by side that follow the surface down.
    Surface,
}

/// How 3D roughing goes down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DepthOrder {
    /// Every area at one level before the next level.
    #[default]
    EachLevel,
    /// Each area down to its full depth before the next area.
    EachArea,
}

/// 3D finishing: rasters over the compensated surface, leaving its allowance.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct FinishParams {
    /// Usually a ball nose; `tool.stepover` is the line spacing as a
    /// fraction of its diameter (a tapered ball nose: of its ball tip's).
    pub tool: Tool,
    pub direction: RasterDir,
    /// Material left on the surface, mm.
    pub allowance: f64,
    /// How far the path may stray from the sampled surface when points are
    /// merged, mm.
    pub tolerance: f64,
    #[serde(flatten)]
    pub source: ReliefSource,
    /// A grayscale image as the model, instead of a body.
    pub image: Option<ImageRelief>,
    pub boundary: Boundary,
    /// How far past the boundary the tool's centre may go, mm (negative: how far short of it).
    pub boundary_offset: f64,
    pub pattern: FinishPattern,
    /// [`RasterDir::Angle`]'s lines' angle from X, degrees.
    pub raster_angle_deg: f64,
    /// Which way round an offset pattern's loops the tool travels.
    pub cut_direction: Direction,
    /// Lift between an offset pattern's loops.
    pub retract: bool,
    /// The tools that run after `tool`, in order: each cuts what those before it left.
    pub more_tools: Vec<Tool>,
    /// The least height a later tool takes off, mm.
    pub least_detail: f64,
    /// How far a later tool goes on round the places it cuts, mm.
    pub rest_offset: f64,
}

impl Default for FinishParams {
    fn default() -> Self {
        FinishParams {
            tool: Tool { kind: crate::tool::ToolKind::BallNose, diameter: 3.175, stepover: 0.1, pass_depth: 100.0, ..Tool::default() },
            direction: RasterDir::X,
            allowance: 0.0,
            tolerance: 0.005,
            source: ReliefSource::default(),
            image: None,
            boundary: Boundary::Around,
            boundary_offset: 0.0,
            pattern: FinishPattern::Raster,
            raster_angle_deg: 0.0,
            cut_direction: Direction::Climb,
            retract: false,
            more_tools: Vec::new(),
            least_detail: 0.05,
            rest_offset: 0.5,
        }
    }
}

/// 3D roughing: contours down to the allowance, leaving room for finishing.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct RoughParams {
    /// Usually an end mill; `tool.pass_depth` is the step-down and
    /// `tool.stepover` the step-over as a fraction of its diameter.
    pub tool: Tool,
    /// Material left over the surface for finishing, mm.
    pub allowance: f64,
    pub ramp_angle_deg: f64,
    #[serde(flatten)]
    pub source: ReliefSource,
    /// A grayscale image as the model, instead of a body.
    pub image: Option<ImageRelief>,
    pub boundary: Boundary,
    /// How far past the boundary the tool's centre may go, mm (negative: how far short of it).
    pub boundary_offset: f64,
    pub pattern: RoughPattern,
    /// The lines' angle from X, degrees.
    pub raster_angle_deg: f64,
    /// When [`RoughPattern::Raster`] goes round each area's edge.
    pub edge_pass: EdgePass,
    pub depth_order: DepthOrder,
}

impl Default for RoughParams {
    fn default() -> Self {
        RoughParams {
            tool: Tool { kind: crate::tool::ToolKind::EndMill, diameter: 3.175, stepover: 0.4, pass_depth: 1.0, ..Tool::default() },
            allowance: 0.3,
            ramp_angle_deg: 3.0,
            source: ReliefSource::default(),
            image: None,
            boundary: Boundary::Around,
            boundary_offset: 0.0,
            pattern: RoughPattern::Offset,
            raster_angle_deg: 0.0,
            edge_pass: EdgePass::Last,
            depth_order: DepthOrder::EachLevel,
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
        let r = ReliefSource::default();
        assert_eq!((r.scale, r.z_scale, r.top_offset, r.resolution, r.detail), (1.0, 1.0, 0.0, 0.0, 1.0));

        let f = FinishParams::default();
        assert_eq!((f.tool.kind, f.tool.diameter, f.tool.stepover, f.tool.pass_depth), (ToolKind::BallNose, 3.175, 0.1, 100.0));
        assert_eq!((f.direction, f.allowance, f.tolerance), (RasterDir::X, 0.0, 0.005));
        assert_eq!(f.source, ReliefSource::default());
        assert_eq!(f.image, None);

        let r = RoughParams::default();
        assert_eq!((r.tool.kind, r.tool.diameter, r.tool.stepover, r.tool.pass_depth), (ToolKind::EndMill, 3.175, 0.4, 1.0));
        assert_eq!((r.allowance, r.ramp_angle_deg), (0.3, 3.0));
        assert_eq!(r.image, None);
    }

    #[test]
    fn the_source_flattens_into_the_params() {
        // Upstream's JSON shape: the source's fields sit beside the operation's own.
        let json = serde_json::to_string(&FinishParams { tolerance: 0.01, ..FinishParams::default() }).unwrap();
        assert!(json.contains("\"tolerance\":0.01"), "{json}");
        assert!(json.contains("\"scale\":1.0") && json.contains("\"detail\":1.0"), "{json}");
        let back: FinishParams = serde_json::from_str(&json).unwrap();
        assert_eq!(back, FinishParams { tolerance: 0.01, ..FinishParams::default() });
        // A partial source fills from the defaults.
        let partial: RoughParams = serde_json::from_str(r#"{"allowance":0.5,"top_offset":2.0}"#).unwrap();
        assert_eq!(partial.allowance, 0.5);
        assert_eq!(partial.source.top_offset, 2.0);
        assert_eq!(partial.source.scale, 1.0);
    }
}
