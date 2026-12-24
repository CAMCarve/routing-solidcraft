//! A moulding: a drawn cross-section swept along the picked rails, roughed and finished as a 3D
//! surface.

use serde::{Deserialize, Serialize};

use crate::tool::{Tool, ToolKind};

/// Which side of the rail the section runs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MouldingSide {
    /// Outside a closed rail (an edge moulding round a panel); right of an open one as drawn.
    #[default]
    Outside,
    /// Inside a closed rail (a raised field); left of an open one.
    Inside,
}

/// A moulding's settings.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct MouldingParams {
    /// The finishing tool: a ball nose or a tapered ball nose.
    pub tool: Tool,
    /// The roughing tool, a flat end mill or a ball nose; `None`: no roughing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rough_tool: Option<Tool>,
    /// The sketch holding the section, by its hidden id; `None` until one is picked (and in a
    /// template, which carries no sketch of this design).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section_sketch: Option<u64>,
    /// Which side of the rail the section runs to.
    pub side: MouldingSide,
    /// The finishing passes' spacing, as a fraction of the finishing tool's diameter.
    pub stepover: f64,
    /// Left on the surface by the roughing for the finish, mm.
    pub allowance: f64,
    /// The surface's sampling, mm (0: chosen from the tool and the size).
    pub resolution: f64,
    /// The rails' flattening step, mm.
    pub step: f64,
    /// How far below the material's top the cut starts, mm; its depths are measured from there.
    pub start_depth: f64,
}

impl Default for MouldingParams {
    fn default() -> Self {
        MouldingParams {
            tool: Tool { kind: ToolKind::BallNose, diameter: 3.175, stepover: 0.1, pass_depth: 100.0, ..Tool::default() },
            rough_tool: None,
            section_sketch: None,
            side: MouldingSide::Outside,
            stepover: 0.1,
            allowance: 0.3,
            resolution: 0.0,
            step: 0.15,
            start_depth: 0.0,
        }
    }
}
