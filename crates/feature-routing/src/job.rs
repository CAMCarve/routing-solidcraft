//! The toolpath list a design carries, in cutting order: each entry is a toolpath's kind and
//! parameters under a stable id and a name the operator can change.
//!
//! - A toolpath carries a stable [`ToolpathId`]; the list editing (`upsert`, `remove`, `move_to`)
//!   keys on the id, because the name changes (`.rename`) and the commands update by id.
//!   [`Job::fresh_name`] mints names.
//! - `ToolpathDef` holds the definition, its [`SourceRef`]s and the fingerprint of the inputs it
//!   was last computed from (`ToolpathDef::inputs`), so a toolpath renumbered on load keeps its
//!   own.
//! - [`job_tools`] reads the definitions: a computed V-carve runs its clearing tool before the bit,
//!   which the definition does not show. The export's grouping reads the computed runs.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::copies::Copies;
use crate::drill_bank::DrillBankParams;
use crate::fingerprint::Fingerprint;
use crate::image::{ImagePlace, PhotoParams};
use crate::laser::{LaserParams, LaserPictureParams};
use crate::merge::Merge;
use crate::moulding::MouldingParams;
use crate::ops::{
    After, ChamferParams, ChamferSize, DragKnifeParams, DrillParams, EngraveParams, FluteParams, InlayParams, KeyholeParams, PassesBy, PocketParams,
    PrismParams, ProfileParams, SketchHatch, SketchParams, StartAt, StraightInlayParams, TextureParams, ThreadParams, VCarveParams,
};
use crate::relief::{Boundary, FinishParams, ReliefSource, RoughParams};
use crate::rounding::RoundingParams;
use crate::setup::Side;
use crate::source::{CurvePoint, SourceRef};
use crate::tool::{Tool, ToolKind};
use crate::{RoutingError, err};

/// A toolpath's stable id: the name can change, the id does not. As the document's other ids, a
/// plain number; the document's id source mints them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolpathId(pub u64);

/// Which part of an inlay a toolpath cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InlayPart {
    #[default]
    Both,
    Female,
    Male,
}

/// The kind of toolpath and its parameters.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    Vcarve {
        params: VCarveParams,
        v_tool: Tool,
        clear_tool: Option<Tool>,
    },
    Profile(ProfileParams),
    Pocket(PocketParams),
    Drill(DrillParams),
    Chamfer(ChamferParams),
    Inlay {
        inlay: InlayParams,
        params: VCarveParams,
        v_tool: Tool,
        clear_tool: Option<Tool>,
        part: InlayPart,
    },
    QuickEngrave(EngraveParams),
    Fluting(FluteParams),
    Prism(PrismParams),
    ThreadMill(ThreadParams),
    Roughing3d(RoughParams),
    Finishing3d(FinishParams),
    PhotoVcarve(PhotoParams),
    LaserProfile(LaserParams),
    LaserPicture(LaserPictureParams),
    DrillBank(DrillBankParams),
    /// A square blank turned round on a rotary axis.
    Rounding(RoundingParams),
    /// A straight-sided inlay: a pocket and its plug, both pocketed with `pocket`'s end mill.
    /// `pocket.depth` is the pocket's depth.
    StraightInlay {
        inlay: StraightInlayParams,
        pocket: PocketParams,
        part: InlayPart,
    },
    /// Keyhole slots for hanging, one from each picked circle's centre.
    KeyholeSlot(KeyholeParams),
    /// Short scoops of a round-nosed bit in rows across the picked shapes.
    Texture(TextureParams),
    /// A drawn cross-section swept along the picked rails, roughed and finished as a surface.
    Moulding(MouldingParams),
    /// A drag knife's cut along the picked curves: the blade trails the axis, and swivels in place
    /// at sharp turns.
    DragKnife(DragKnifeParams),
    /// The look of a pencil sketch: short wandering V-bit strokes along the picked lines.
    SketchCarve(SketchParams),
}

/// What a setting was before there was a choice.
enum Before {
    Word(&'static str),
    Number(f64),
    Off,
    Empty,
    Null,
}

impl Before {
    fn is(&self, v: &serde_json::Value) -> bool {
        match self {
            Before::Word(w) => v.as_str() == Some(w),
            Before::Number(n) => v.as_f64() == Some(*n),
            Before::Off => v.as_bool() == Some(false),
            Before::Empty => v.as_array().is_some_and(Vec::is_empty),
            Before::Null => v.is_null(),
        }
    }
}

/// The settings added after toolpaths were first saved with their inputs' fingerprint, and what
/// each was before: the object that holds it (none: the kind itself), its name and that value.
/// Those that were something else from kind to kind are in [`Kind::inputs`].
///
/// An inlay's plug always had its own `start_depth`, in the object `inlay`, which is not listed.
const LATER_SETTINGS: &[(&str, &str, Before)] = &[
    ("", "start_depth", Before::Number(0.0)),
    ("params", "start_depth", Before::Number(0.0)),
    ("inlay", "pocket_start_depth", Before::Number(0.0)),
    // Profile.
    ("", "start_at", Before::Word("outline")),
    ("", "start_points", Before::Empty),
    ("", "lead", Before::Word("none")),
    ("", "lead_length", Before::Number(5.0)),
    ("", "lead_angle_deg", Before::Number(45.0)),
    ("", "lead_radius", Before::Number(3.0)),
    ("", "lead_out", Before::Off),
    ("", "overcut", Before::Number(0.0)),
    ("", "final_pass_reversed", Before::Off),
    ("", "sharp_outside_corners", Before::Off),
    ("", "sharp_inside_corners", Before::Off),
    ("", "ramp_distance", Before::Number(0.0)),
    ("", "ramp_on_lead", Before::Off),
    ("", "tab_points", Before::Empty),
    ("", "open_side", Before::Word("on")),
    // A profile's ramp; fluting's `ramp` is never `smooth`.
    ("", "ramp", Before::Word("smooth")),
    ("", "order", Before::Null),
    ("", "more_tools", Before::Empty),
    ("", "edge_pass", Before::Word("last")),
    // A Profile's or Pocket's passes.
    ("", "passes", Before::Word("tool")),
    ("", "pass_count", Before::Number(2.0)),
    ("", "last_pass", Before::Number(0.5)),
    ("", "pass_depths", Before::Empty),
    // V-carve and inlay.
    ("params", "more_clear_tools", Before::Empty),
    ("params", "clear_style", Before::Word("offset")),
    ("params", "clear_angle_deg", Before::Number(0.0)),
    ("params", "clear_direction", Before::Word("climb")),
    ("params", "ramp_distance", Before::Number(0.0)),
    ("params", "order", Before::Word("optimized")),
    ("params", "start_at", Before::Word("outline")),
    ("params", "start_points", Before::Empty),
    ("params", "sharpen_corners", Before::Off),
    // An inlay's plug.
    ("inlay", "plug_to_edge", Before::Off),
    // 3D.
    ("", "boundary", Before::Word("around")),
    ("", "boundary_offset", Before::Number(0.0)),
    ("", "retract", Before::Off),
    ("", "cut_direction", Before::Word("climb")),
    ("", "least_detail", Before::Number(0.05)),
    ("", "rest_offset", Before::Number(0.5)),
    ("", "depth_order", Before::Word("each_level")),
    // The laser's toolpath power and feed over the tool's: 0 is the tool's own, as always.
    ("", "power_pct", Before::Number(0.0)),
    ("", "feed", Before::Number(0.0)),
];

impl Kind {
    /// A finishing pocket's earlier pocket ([`PocketParams::rest_from`]); none for any other.
    pub fn rest_from(&self) -> Option<ToolpathId> {
        match self {
            Kind::Pocket(p) => p.rest_from,
            _ => None,
        }
    }

    /// The toolpath's main tool (V-carve and inlay: the V-bit).
    pub fn tool(&self) -> &Tool {
        match self {
            Kind::Vcarve { v_tool, .. } | Kind::Inlay { v_tool, .. } => v_tool,
            Kind::Profile(p) => &p.tool,
            Kind::Pocket(p) => &p.tool,
            Kind::Drill(p) => &p.tool,
            Kind::Chamfer(p) => &p.tool,
            Kind::QuickEngrave(p) => &p.tool,
            Kind::Fluting(p) => &p.tool,
            Kind::Prism(p) => &p.tool,
            Kind::ThreadMill(p) => &p.tool,
            Kind::Roughing3d(p) => &p.tool,
            Kind::Finishing3d(p) => &p.tool,
            Kind::PhotoVcarve(p) => &p.tool,
            Kind::LaserProfile(p) => &p.tool,
            Kind::LaserPicture(p) => &p.tool,
            Kind::DrillBank(p) => &p.tool,
            Kind::Rounding(p) => &p.tool,
            Kind::StraightInlay { pocket, .. } => &pocket.tool,
            Kind::KeyholeSlot(p) => &p.tool,
            Kind::Texture(p) => &p.tool,
            Kind::Moulding(p) => &p.tool,
            Kind::DragKnife(p) => &p.tool,
            Kind::SketchCarve(p) => &p.tool,
        }
    }
    /// Every tool the toolpath cuts with: its main tool, then a V-carve's or inlay's clearing
    /// tools, or those that run after it.
    pub fn tools(&self) -> Vec<&Tool> {
        let (clearing, more): (Option<&Tool>, &[Tool]) = match self {
            Kind::Vcarve { clear_tool, params, .. } | Kind::Inlay { clear_tool, params, .. } => (clear_tool.as_ref(), &params.more_clear_tools),
            Kind::Pocket(p) | Kind::StraightInlay { pocket: p, .. } => (None, &p.more_tools),
            Kind::Finishing3d(p) => (None, &p.more_tools),
            Kind::Moulding(p) => (p.rough_tool.as_ref(), &[]),
            _ => (None, &[]),
        };
        std::iter::once(self.tool()).chain(clearing).chain(more).collect()
    }
    /// [`Kind::tools`], to change.
    pub fn tools_mut(&mut self) -> Vec<&mut Tool> {
        match self {
            Kind::Vcarve { v_tool, clear_tool, params } | Kind::Inlay { v_tool, clear_tool, params, .. } => {
                std::iter::once(v_tool).chain(clear_tool).chain(&mut params.more_clear_tools).collect()
            }
            Kind::Pocket(p) | Kind::StraightInlay { pocket: p, .. } => std::iter::once(&mut p.tool).chain(&mut p.more_tools).collect(),
            Kind::Finishing3d(p) => std::iter::once(&mut p.tool).chain(&mut p.more_tools).collect(),
            Kind::Moulding(p) => std::iter::once(&mut p.tool).chain(&mut p.rough_tool).collect(),
            other => vec![other.tool_mut()],
        }
    }
    /// The toolpath's main tool, to change (V-carve and inlay: the V-bit).
    pub fn tool_mut(&mut self) -> &mut Tool {
        match self {
            Kind::Vcarve { v_tool, .. } | Kind::Inlay { v_tool, .. } => v_tool,
            Kind::Profile(p) => &mut p.tool,
            Kind::Pocket(p) => &mut p.tool,
            Kind::Drill(p) => &mut p.tool,
            Kind::Chamfer(p) => &mut p.tool,
            Kind::QuickEngrave(p) => &mut p.tool,
            Kind::Fluting(p) => &mut p.tool,
            Kind::Prism(p) => &mut p.tool,
            Kind::ThreadMill(p) => &mut p.tool,
            Kind::Roughing3d(p) => &mut p.tool,
            Kind::Finishing3d(p) => &mut p.tool,
            Kind::PhotoVcarve(p) => &mut p.tool,
            Kind::LaserProfile(p) => &mut p.tool,
            Kind::LaserPicture(p) => &mut p.tool,
            Kind::DrillBank(p) => &mut p.tool,
            Kind::Rounding(p) => &mut p.tool,
            Kind::StraightInlay { pocket, .. } => &mut pocket.tool,
            Kind::KeyholeSlot(p) => &mut p.tool,
            Kind::Texture(p) => &mut p.tool,
            Kind::Moulding(p) => &mut p.tool,
            Kind::DragKnife(p) => &mut p.tool,
            Kind::SketchCarve(p) => &mut p.tool,
        }
    }
    /// The depth the toolpath is set to cut, mm, for the kinds that have one setting for it
    /// (V-carve: its deepest). `None` for those whose depth follows the geometry or a model.
    pub fn depth(&self) -> Option<f64> {
        match self {
            Kind::Vcarve { params, .. } => Some(params.max_depth),
            Kind::Profile(p) => Some(p.depth),
            Kind::Pocket(p) | Kind::StraightInlay { pocket: p, .. } => Some(p.depth),
            Kind::Drill(p) => Some(p.depth),
            Kind::DrillBank(p) => Some(p.depth),
            Kind::KeyholeSlot(p) => Some(p.depth),
            Kind::DragKnife(p) => Some(p.depth),
            Kind::QuickEngrave(p) => Some(p.depth),
            Kind::Fluting(p) => Some(p.depth),
            Kind::PhotoVcarve(p) => Some(p.max_depth),
            Kind::Texture(p) => Some(p.depth),
            Kind::SketchCarve(p) => Some(p.depth),
            _ => None,
        }
    }
    /// The tool types this kind of toolpath can cut with.
    pub fn accepts(&self) -> &'static [ToolKind] {
        use ToolKind::*;
        match self {
            Kind::Vcarve { .. } | Kind::Inlay { .. } | Kind::Prism(_) | Kind::PhotoVcarve(_) => &[VBit],
            // A ball nose cuts a chamfer at a set angle.
            Kind::Chamfer(_) => &[VBit, BallNose],
            Kind::Profile(_) => &[EndMill, BullNose, VBit],
            Kind::Pocket(_) => &[EndMill, BullNose],
            // A bull nose's rounded bottom edge would leave a fillet in the pocket's floor that
            // keeps the plug's square edge from seating.
            // Its flat end leaves the round.
            Kind::StraightInlay { .. } | Kind::Rounding(_) => &[EndMill],
            Kind::Drill(_) | Kind::DrillBank(_) => &[Drill, EndMill],
            Kind::QuickEngrave(_) => &[VBit, EndMill],
            Kind::Fluting(_) => &[BallNose, VBit, EndMill],
            Kind::ThreadMill(_) => &[ThreadMill],
            Kind::Roughing3d(_) | Kind::Finishing3d(_) => &[EndMill, BallNose, BullNose, TaperedBallNose],
            Kind::LaserProfile(_) | Kind::LaserPicture(_) => &[Laser],
            Kind::KeyholeSlot(_) => &[Keyhole],
            Kind::Texture(_) => &[BallNose, BullNose, TaperedBallNose],
            // The finish; the roughing tool is checked on its own.
            Kind::Moulding(_) => &[BallNose, TaperedBallNose],
            Kind::DragKnife(_) => &[DragKnife],
            Kind::SketchCarve(_) => &[VBit],
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Kind::Vcarve { .. } => "V-carve",
            Kind::Profile(_) => "Profile",
            Kind::Pocket(_) => "Pocket",
            Kind::Drill(_) => "Drilling",
            Kind::Chamfer(_) => "Chamfer",
            Kind::Inlay { .. } => "V-carve inlay",
            Kind::QuickEngrave(_) => "Quick Engrave",
            Kind::Fluting(_) => "Fluting",
            Kind::Prism(_) => "Prism",
            Kind::ThreadMill(_) => "Thread Milling",
            Kind::Roughing3d(_) => "3D Roughing",
            Kind::Finishing3d(_) => "3D Finishing",
            Kind::PhotoVcarve(_) => "Photo V-carve",
            Kind::LaserProfile(_) => "Laser Profile",
            Kind::LaserPicture(_) => "Laser Picture",
            Kind::DrillBank(_) => "Drill Bank",
            Kind::Rounding(_) => "Rounding",
            Kind::StraightInlay { .. } => "Straight inlay",
            Kind::KeyholeSlot(_) => "Keyhole slot",
            Kind::Texture(_) => "Texture",
            Kind::Moulding(_) => "Molding",
            Kind::DragKnife(_) => "Drag knife",
            Kind::SketchCarve(_) => "Sketch carving",
        }
    }
    /// For 3D toolpaths: how the model is placed, and the finest tool
    /// diameter the model must be sampled for.
    pub fn relief(&self) -> Option<(&ReliefSource, f64)> {
        match self {
            Kind::Roughing3d(p) if p.image.is_none() => Some((&p.source, p.tool.diameter)),
            Kind::Finishing3d(p) if p.image.is_none() => Some((&p.source, p.more_tools.iter().map(|t| t.diameter).fold(p.tool.diameter, f64::min))),
            _ => None,
        }
    }
    /// How far below the material's top the cut starts, mm: what its depths are measured from.
    pub fn start_depth(&self) -> f64 {
        match self {
            Kind::Vcarve { params, .. } => params.start_depth,
            Kind::Inlay { inlay, .. } => inlay.pocket_start_depth,
            Kind::Profile(p) => p.start_depth,
            Kind::Pocket(p) | Kind::StraightInlay { pocket: p, .. } => p.start_depth,
            Kind::Drill(p) => p.start_depth,
            Kind::DrillBank(p) => p.start_depth,
            Kind::KeyholeSlot(p) => p.start_depth,
            Kind::DragKnife(p) => p.start_depth,
            Kind::Chamfer(p) => p.start_depth,
            Kind::QuickEngrave(p) => p.start_depth,
            Kind::Fluting(p) => p.start_depth,
            Kind::Prism(p) => p.start_depth,
            Kind::ThreadMill(p) => p.start_depth,
            Kind::PhotoVcarve(p) => p.start_depth,
            Kind::Texture(p) => p.start_depth,
            Kind::Moulding(p) => p.start_depth,
            Kind::SketchCarve(p) => p.start_depth,
            Kind::Roughing3d(_) | Kind::Finishing3d(_) | Kind::LaserProfile(_) | Kind::LaserPicture(_) | Kind::Rounding(_) => 0.0,
        }
    }
    /// The places picked on curves that the cut depends on.
    pub fn places(&self) -> impl Iterator<Item = &CurvePoint> {
        let (starts, tabs): (&[CurvePoint], &[CurvePoint]) = match self {
            Kind::Profile(p) => (if p.start_at == StartAt::Picked { &p.start_points } else { &[] }, &p.tab_points),
            Kind::Vcarve { params, .. } if params.start_at == StartAt::Picked => (&params.start_points, &[]),
            _ => (&[], &[]),
        };
        starts.iter().chain(tabs)
    }
    /// The kind without the places picked on a design's curves (for a template): its start points
    /// and tab points cleared, and a start at picked places back at the default. What is left is
    /// the kind's own settings, which another design can take.
    pub fn drop_places(&mut self) {
        match self {
            Kind::Profile(p) => {
                p.start_points.clear();
                p.tab_points.clear();
                if p.start_at == StartAt::Picked {
                    p.start_at = StartAt::default();
                }
            }
            // An inlay's carve takes no picked starts, but its params may still hold some from a
            // V-carve it was once: none of this design's curves go into a template.
            Kind::Vcarve { params, .. } | Kind::Inlay { params, .. } => {
                params.start_points.clear();
                if params.start_at == StartAt::Picked {
                    params.start_at = StartAt::default();
                }
            }
            // A sketch id means nothing in another design: the moulding asks for its section again.
            Kind::Moulding(p) => p.section_sketch = None,
            _ => {}
        }
    }
    /// The sketch a toolpath reads besides its sources: a moulding's section. Its geometry is an
    /// input, and losing it needs attention as a lost source does.
    pub fn section_sketch(&self) -> Option<u64> {
        match self {
            Kind::Moulding(p) => p.section_sketch,
            _ => None,
        }
    }
    /// Where a 3D toolpath's tool may go.
    pub fn boundary(&self) -> Option<Boundary> {
        match self {
            Kind::Roughing3d(p) => Some(p.boundary),
            Kind::Finishing3d(p) => Some(p.boundary),
            _ => None,
        }
    }
    /// The kind's parameters as a toolpath's inputs: its saved form without the settings that came
    /// later, where they are as the toolpaths from before them were cut. A toolpath last computed
    /// then is so still up to date, and reads as changed once one of them is set.
    pub fn inputs(&self) -> Result<serde_json::Value, serde_json::Error> {
        let mut all = serde_json::to_value(self)?;
        let own: &[(&str, &str, Before)] = match self {
            Kind::Pocket(_) => &[("", "direction", Before::Word("climb")), ("", "order", Before::Word("as_selected"))],
            // The retract gap and the dwell after every peck: as drilling always was.
            Kind::Drill(_) => &[
                ("", "order", Before::Word("optimized")),
                ("", "retract_gap", Before::Number(solidcore_toolpath::RETRACT_GAP)),
                ("", "dwell_each_peck", Before::Off),
            ],
            // Sized by its width, no overcut and the line at the bevel's bottom: the chamfer as it
            // always was.
            Kind::Chamfer(_) => &[
                ("", "order", Before::Word("as_selected")),
                ("", "size_by", Before::Word("width")),
                ("", "overcut", Before::Number(0.0)),
                ("", "line_at", Before::Word("bottom")),
            ],
            // Once over the pattern, no nose cone, no diamond drag.
            Kind::QuickEngrave(_) => &[
                ("", "order", Before::Word("as_selected")),
                ("", "pass_count", Before::Number(1.0)),
                ("", "nose_cone", Before::Off),
                ("", "diamond_drag", Before::Off),
            ],
            // Ramps by their length, as they always were.
            Kind::Fluting(_) => &[("", "order", Before::Word("as_selected")), ("", "ramp_by", Before::Word("length"))],
            Kind::Prism(_) => &[("", "order", Before::Word("as_selected"))],
            // As threads were always milled.
            Kind::ThreadMill(_) => &[
                ("", "order", Before::Word("as_selected")),
                ("", "fit_allowance", Before::Number(0.0)),
                ("", "direction", Before::Word("climb")),
                ("", "tool_points", Before::Number(1.0)),
                ("", "clear_first", Before::Off),
            ],
            Kind::Roughing3d(_) => &[("", "pattern", Before::Word("offset")), ("", "raster_angle_deg", Before::Number(0.0))],
            // No fill, the outline cut, once over.
            Kind::LaserProfile(_) => &[
                ("", "fill", Before::Word("none")),
                ("", "fill_only", Before::Off),
                ("", "overscan", Before::Number(0.0)),
                ("", "repeats", Before::Number(1.0)),
                // Where its outline starts, as every laser cut did.
                ("", "start_at", Before::Word("outline")),
            ],
            // Grooves one way, at no angle.
            Kind::PhotoVcarve(_) => &[("", "line_angle_deg", Before::Number(0.0)), ("", "cross_hatch", Before::Off)],
            Kind::Finishing3d(_) => &[("", "pattern", Before::Word("raster")), ("", "raster_angle_deg", Before::Number(0.0))],
            _ => &[],
        };
        // The values of the passes' other choices cut nothing: changing one leaves the toolpath as
        // it was.
        let unread: &[&str] = match self {
            Kind::Profile(ProfileParams { passes, .. }) | Kind::Pocket(PocketParams { passes, .. }) => match passes {
                PassesBy::Tool => &["pass_count", "last_pass", "pass_depths"],
                PassesBy::Count => &["last_pass", "pass_depths"],
                PassesBy::Last => &["pass_count", "pass_depths"],
                PassesBy::Each => &["pass_count", "last_pass"],
            },
            // The ramp's size not read.
            Kind::Fluting(f) if f.ramp_by == crate::RampBy::Percent => &["ramp_length"],
            Kind::Fluting(_) => &["ramp_pct"],
            // Without a fill, its spacing and angle.
            Kind::LaserProfile(l) if l.fill == crate::LaserFill::None => &["fill_spacing", "fill_angle_deg"],
            // The least power, read only where the power follows the shade.
            Kind::LaserPicture(p) if p.shading != crate::PictureShading::Grayscale => &["min_power_pct"],
            // The line angle, read only by grooves at an angle.
            Kind::PhotoVcarve(p) if p.direction != crate::LineDir::Angle => &["line_angle_deg"],
            // The size the chamfer is not given by, and the face angle a V-bit sets itself.
            Kind::Chamfer(c) => match (c.size_by, c.tool.kind == ToolKind::BallNose) {
                (ChamferSize::Width, false) => &["depth", "angle_deg"],
                (ChamferSize::Width, true) => &["depth"],
                (ChamferSize::Depth, false) => &["width", "angle_deg"],
                (ChamferSize::Depth, true) => &["width"],
            },
            // A diamond drag is pressed, not cut to a depth; a cutter is not pressed.
            Kind::QuickEngrave(e) if e.diamond_drag => &["depth", "nose_cone"],
            Kind::QuickEngrave(_) => &["drag_pressure"],
            // Without hatching, its strokes' settings.
            Kind::SketchCarve(k) if k.hatch == SketchHatch::None => &["hatch_length", "hatch_spacing", "hatch_angle_deg"],
            _ => &[],
        };
        if let Some(fields) = all.as_object_mut() {
            for key in unread {
                fields.remove(*key);
            }
        }
        // A straight inlay's pocket settings are its own, read as a pocket's are.
        if let Kind::StraightInlay { pocket, .. } = self
            && let Some(fields) = all.get_mut("pocket").and_then(serde_json::Value::as_object_mut)
        {
            let unread: &[&str] = match pocket.passes {
                PassesBy::Tool => &["pass_count", "last_pass", "pass_depths"],
                PassesBy::Count => &["last_pass", "pass_depths"],
                PassesBy::Last => &["pass_count", "pass_depths"],
                PassesBy::Each => &["pass_count", "last_pass"],
            };
            for key in unread {
                fields.remove(*key);
            }
        }
        for (holder, key, before) in LATER_SETTINGS.iter().chain(own) {
            let at = if holder.is_empty() { Some(&mut all) } else { all.get_mut(*holder) };
            if let Some(fields) = at.and_then(serde_json::Value::as_object_mut)
                && fields.get(*key).is_some_and(|v| before.is(v))
            {
                fields.remove(*key);
            }
        }
        // A final pass used to cut a place the passes down can't reach to full depth in one go.
        // Those saved from before read as changed, so none is cut that way again.
        let final_pass = match self {
            Kind::Profile(p) => p.final_pass,
            Kind::Pocket(p) => p.final_pass,
            _ => 0.0,
        };
        if final_pass > 0.0
            && let Some(fields) = all.as_object_mut()
        {
            fields.insert("final_pass_by_levels".into(), true.into());
        }
        Ok(all)
    }
    /// For toolpaths made from an image: where it is placed.
    pub fn image(&self) -> Option<&ImagePlace> {
        match self {
            Kind::Roughing3d(p) => p.image.as_ref().map(|i| &i.place),
            Kind::Finishing3d(p) => p.image.as_ref().map(|i| &i.place),
            Kind::PhotoVcarve(p) => Some(&p.place),
            Kind::LaserPicture(p) => Some(&p.place),
            _ => None,
        }
    }
    /// Use a library tool for this toolpath: its exact shape, flutes, cutting length, tool number
    /// and name. Sizes, angles, speeds and feeds stay as the toolpath has them (the form starts
    /// from the library's, and an edit there is this toolpath's own).
    pub fn use_library_tool(&mut self, lib: &Tool) -> Result<(), RoutingError> {
        if !self.accepts().contains(&lib.kind) {
            let names: Vec<String> = self.accepts().iter().map(|k| format!("{k:?}")).collect();
            return err(format!("{} is a {:?}; {} needs {}", lib.name(), lib.kind, self.label(), names.join(" or ")));
        }
        // V-bit toolpaths whose forms have no diameter field: the bit's diameter can only come
        // from the library (it sets how deep the bit reaches at full width).
        let no_diameter_field = matches!(self, Kind::Vcarve { .. } | Kind::Inlay { .. } | Kind::Chamfer(_) | Kind::Prism(_) | Kind::PhotoVcarve(_));
        let t = self.tool_mut();
        if no_diameter_field {
            t.diameter = lib.diameter;
        }
        if !matches!(t.kind, ToolKind::Drill | ToolKind::ThreadMill) || t.kind != lib.kind {
            t.kind = lib.kind;
        }
        t.flutes = lib.flutes;
        t.flute_length = lib.flute_length;
        t.corner_radius = lib.corner_radius;
        t.tip_radius = lib.tip_radius;
        t.neck_diameter = lib.neck_diameter;
        t.blade_offset = lib.blade_offset;
        if lib.kind == ToolKind::TaperedBallNose {
            t.angle_deg = lib.angle_deg;
        }
        t.number = lib.number;
        t.library_name = lib.library_name.clone();
        t.tool_id = lib.tool_id.clone();
        t.material = lib.material.clone();
        t.material_id = lib.material_id.clone();
        // The machine its feeds are for, with the material.
        t.machine = lib.machine.clone();
        t.machine_id = lib.machine_id.clone();
        Ok(())
    }
}

/// One toolpath of the job: its kind and parameters, under a stable id and a name, cutting what its
/// [`SourceRef`]s reference. A design with no sources for a toolpath saves none: the field is
/// skipped when empty.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ToolpathDef {
    pub id: ToolpathId,
    pub name: String,
    /// What this toolpath cuts, by persistent reference, in the order the design lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRef>,
    /// The fingerprint of everything this toolpath was last computed from: its sources' exact
    /// geometry, its parameters and tool, and the setups, as a [`Fingerprint`] the document takes
    /// (`doc`'s `routing_fingerprint`). Different from the inputs as they are now, the toolpath is
    /// stale and recomputes in the background. None until it is computed; skipped when None, so a
    /// design with no computed toolpaths saves the same bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Fingerprint>,
    /// Off, the toolpath stays in the design and computes as before, but the export leaves it out.
    /// Saved only when off, so a design with every toolpath on saves the same bytes.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub enabled: bool,
    /// The face of the material it cuts, for a double-sided job: side 2 is drawn as seen from above
    /// with side 1 up and turned over before it is computed (the Job Setup's
    /// [`crate::JobSetup::turn_for`]). Saved only for side 2, so a design with every toolpath on
    /// side 1 saves the same bytes. Saved as `material_side`: the kind's fields are flattened
    /// beside it, and a profile's own `side` (inside, outside or on) is one of them.
    #[serde(rename = "material_side", default, skip_serializing_if = "Side::is_one")]
    pub side: Side,
    /// The copies it cuts of itself, in a grid. Saved only when there are any, so a design without
    /// copies saves the same bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copies: Option<Copies>,
    #[serde(flatten)]
    pub kind: Kind,
}

fn on() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's `skip_serializing_if` passes a reference
fn is_on(enabled: &bool) -> bool {
    *enabled
}

/// The job's toolpaths, in cutting order.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Job {
    #[serde(default)]
    pub toolpaths: Vec<ToolpathDef>,
    /// Those cut together; each toolpath in one at most.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merges: Vec<Merge>,
}

impl Job {
    /// `cut` (a toolpath of this job, as it is cut) with what it finishes after read in: a
    /// finishing pocket ([`PocketParams::rest_from`]) takes the shapes, side, copies, depth and start
    /// depth of the pocket it finishes, and the pockets before it ([`After`]), each as `prepare`
    /// makes it for cutting. Any other toolpath comes back as it is. One that cannot be read (the
    /// pocket is gone, is not a pocket, or is not ahead of it) carries why, and computing it says so.
    pub fn resolved(&self, mut cut: ToolpathDef, prepare: impl Fn(&ToolpathDef) -> ToolpathDef) -> ToolpathDef {
        let Kind::Pocket(p) = &cut.kind else { return cut };
        let Some(first) = p.rest_from else { return cut };
        let chain = match self.finishes_after(cut.id, first) {
            Ok(chain) => chain,
            Err(why) => {
                if let Kind::Pocket(p) = &mut cut.kind {
                    p.after = Some(After::Refused(format!("{}: {why}", cut.name)));
                }
                return cut;
            }
        };
        let earlier: Vec<PocketParams> = chain
            .iter()
            .filter_map(|d| match prepare(d).kind {
                Kind::Pocket(e) => Some(PocketParams { rest_from: None, after: None, ..e }),
                _ => None,
            })
            .collect();
        let (Some(root), Some(base)) = (chain.first(), earlier.first()) else { return cut };
        cut.sources = root.sources.clone();
        cut.side = root.side;
        cut.copies = root.copies;
        if let Kind::Pocket(p) = &mut cut.kind {
            (p.depth, p.start_depth) = (base.depth, base.start_depth);
            p.after = Some(After::Pockets(earlier));
        }
        cut
    }

    /// The pockets toolpath `id` finishes after, starting from `first`, the one that runs first
    /// first; or why not.
    pub fn finishes_after(&self, id: ToolpathId, first: ToolpathId) -> Result<Vec<&ToolpathDef>, String> {
        let at = |id: ToolpathId| self.toolpaths.iter().position(|t| t.id == id);
        let mut place = at(id).unwrap_or(self.toolpaths.len());
        let mut next = Some(first);
        let mut chain = Vec::new();
        while let Some(id) = next {
            let Some(k) = at(id) else {
                return Err("the pocket it finishes after is gone: pick the one it finishes".into());
            };
            let def = &self.toolpaths[k];
            let Kind::Pocket(p) = &def.kind else {
                return Err(format!("it finishes after {}, which is not a pocket", def.name));
            };
            // Each runs before the one that finishes it, so no chain comes round again.
            if k >= place {
                return Err(format!("it is cut before {}, the pocket it finishes after: move it after that one", def.name));
            }
            chain.push(def);
            (place, next) = (k, p.rest_from);
        }
        chain.reverse();
        Ok(chain)
    }

    /// Why the job's finishing pockets can't be cut as the list stands, each as its name and why.
    pub fn finishing_problems(&self) -> Vec<String> {
        self.toolpaths
            .iter()
            .filter_map(|t| t.kind.rest_from().and_then(|first| self.finishes_after(t.id, first).err()).map(|why| format!("{}: {why}", t.name)))
            .collect()
    }

    /// The toolpaths that finish after toolpath `id`: those whose [`PocketParams::rest_from`] names it.
    pub fn finished_by(&self, id: ToolpathId) -> Vec<&ToolpathDef> {
        self.toolpaths.iter().filter(|t| t.kind.rest_from() == Some(id)).collect()
    }

    /// Add or replace (by id, keeping its place in the list).
    pub fn upsert(&mut self, def: ToolpathDef) {
        match self.toolpaths.iter_mut().find(|t| t.id == def.id) {
            Some(t) => *t = def,
            None => self.toolpaths.push(def),
        }
    }
    pub fn remove(&mut self, id: ToolpathId) -> bool {
        let n = self.toolpaths.len();
        self.toolpaths.retain(|t| t.id != id);
        self.leave_merges(|t| t == id);
        n != self.toolpaths.len()
    }
    /// Move the toolpaths `ids` together just before `before` (to the end without it), keeping
    /// the order they had. Returns whether the order changed.
    pub fn move_before(&mut self, ids: &[ToolpathId], before: Option<ToolpathId>) -> bool {
        let order: Vec<ToolpathId> = self.toolpaths.iter().map(|t| t.id).collect();
        let moved = moved_before(&order, ids, before);
        if moved == order {
            return false;
        }
        let mut by_id: Vec<Option<ToolpathDef>> = std::mem::take(&mut self.toolpaths).into_iter().map(Some).collect();
        self.toolpaths =
            moved.iter().filter_map(|id| order.iter().position(|o| o == id).and_then(|i| by_id.get_mut(i)).and_then(Option::take)).collect();
        true
    }
    /// Move a toolpath to a 0-based position in the list.
    pub fn move_to(&mut self, id: ToolpathId, position: usize) -> bool {
        match self.toolpaths.iter().position(|t| t.id == id) {
            Some(i) => {
                let t = self.toolpaths.remove(i);
                let pos = position.min(self.toolpaths.len());
                self.toolpaths.insert(pos, t);
                true
            }
            None => false,
        }
    }
    /// A name not yet used: "Profile 1", "Profile 2", ...
    pub fn fresh_name(&self, base: &str) -> String {
        let taken: BTreeSet<&str> = self.toolpaths.iter().map(|t| t.name.as_str()).chain(self.merges.iter().map(|m| m.name.as_str())).collect();
        let mut i = 1usize;
        loop {
            let n = format!("{base} {i}");
            if !taken.contains(n.as_str()) {
                return n;
            }
            i += 1;
        }
    }
}

/// `order` with the items of `set` taken out and put back together just before `before` (at the
/// end when `before` is absent, in `set` or not in `order`), in the order they had in `order`.
/// Items of `set` not in `order` are left out.
pub fn moved_before<T: PartialEq + Copy>(order: &[T], set: &[T], before: Option<T>) -> Vec<T> {
    let moving: Vec<T> = order.iter().copied().filter(|t| set.contains(t)).collect();
    let mut rest: Vec<T> = order.iter().copied().filter(|t| !set.contains(t)).collect();
    let at = before.and_then(|b| rest.iter().position(|t| *t == b)).unwrap_or(rest.len());
    rest.splice(at..at, moving);
    rest
}

/// The tools a job uses, in the order they run: each toolpath's tool, a tool repeated in a row
/// counted once. See the module header for what the definitions do not show.
pub fn job_tools(defs: &[ToolpathDef]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in defs {
        let n = d.kind.tool().name();
        if out.last() != Some(&n) {
            out.push(n);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp, clippy::panic)]
    use super::*;

    /// A set moves together before a toolpath or to the end, in the order it had: on
    /// [1, 2, 3, 4, 5], {2, 4} before 1, {4, 2} before 5 (the order they had, not the one given),
    /// {1, 3} to the end, and {2, 3} before 4 (where they are: no change).
    #[test]
    fn a_set_moves_together_in_the_order_it_had() {
        let order = [1, 2, 3, 4, 5];
        assert_eq!(moved_before(&order, &[2, 4], Some(1)), vec![2, 4, 1, 3, 5]);
        assert_eq!(moved_before(&order, &[4, 2], Some(5)), vec![1, 3, 2, 4, 5]);
        assert_eq!(moved_before(&order, &[1, 3], None), vec![2, 4, 5, 1, 3]);
        assert_eq!(moved_before(&order, &[2, 3], Some(4)), order.to_vec());
        assert_eq!(moved_before(&order, &[2, 9], Some(1)), vec![2, 1, 3, 4, 5], "one not in the order is left out");
    }

    fn def(id: u64, name: &str, kind: Kind) -> ToolpathDef {
        ToolpathDef {
            copies: None,
            enabled: true,
            side: Default::default(),
            id: ToolpathId(id),
            name: name.into(),
            sources: vec![],
            inputs: None,
            kind,
        }
    }

    #[test]
    fn list_editing() {
        let mut job = Job::default();
        for (id, name) in [(1, "A"), (2, "B"), (3, "C")] {
            job.upsert(def(id, name, Kind::Drill(DrillParams::default())));
        }
        assert_eq!(job.toolpaths.len(), 3);
        // Replace by id, keeping its place.
        job.upsert(def(2, "B", Kind::Drill(DrillParams { depth: 9.0, ..DrillParams::default() })));
        assert_eq!(job.toolpaths.len(), 3);
        match &job.toolpaths[1].kind {
            Kind::Drill(p) => assert_eq!(p.depth, 9.0),
            _ => panic!("wrong kind"),
        }
        assert!(job.move_to(ToolpathId(3), 0));
        assert!(!job.move_to(ToolpathId(99), 0), "an id not in the list");
        assert!(job.remove(ToolpathId(2)));
        assert!(!job.remove(ToolpathId(2)), "gone");
        assert_eq!(job.toolpaths.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), vec!["C", "A"]);
        assert_eq!(job.fresh_name("A"), "A 1");
        job.upsert(def(4, "A 1", Kind::Drill(DrillParams::default())));
        assert_eq!(job.fresh_name("A"), "A 2", "the next free name");
        // A position past the end lands at the end.
        assert!(job.move_to(ToolpathId(1), 99));
        assert_eq!(job.toolpaths.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), vec!["C", "A 1", "A"]);
    }

    #[test]
    fn kinds_name_their_tool_and_depth() {
        let vbit = Tool { kind: ToolKind::VBit, ..Tool::default() };
        let v = Kind::Vcarve { params: VCarveParams { max_depth: 2.0, ..VCarveParams::default() }, v_tool: vbit.clone(), clear_tool: None };
        assert_eq!(v.depth(), Some(2.0));
        assert_eq!(Kind::Profile(ProfileParams { depth: 4.0, ..ProfileParams::default() }).depth(), Some(4.0));
        assert_eq!(Kind::Chamfer(ChamferParams::default()).depth(), None, "the depth follows the geometry");
        assert_eq!(v.tool(), &vbit, "the V-carve's main tool is the V-bit");
        let inlay_v = Tool { kind: ToolKind::VBit, angle_deg: 90.0, ..Tool::default() };
        let inlay =
            Kind::Inlay { inlay: Default::default(), params: VCarveParams::default(), v_tool: inlay_v, clear_tool: None, part: InlayPart::Female };
        assert_eq!(inlay.tool().angle_deg, 90.0);
    }

    #[test]
    fn each_kind_accepts_its_tools() {
        use ToolKind::*;
        assert_eq!(Kind::Profile(ProfileParams::default()).accepts(), &[EndMill, BullNose, VBit]);
        assert_eq!(Kind::Drill(DrillParams::default()).accepts(), &[Drill, EndMill]);
        assert_eq!(Kind::Chamfer(ChamferParams::default()).accepts(), &[VBit, BallNose]);
        assert_eq!(Kind::QuickEngrave(EngraveParams::default()).accepts(), &[VBit, EndMill]);
        assert_eq!(Kind::Fluting(FluteParams::default()).accepts(), &[BallNose, VBit, EndMill]);
        assert_eq!(Kind::ThreadMill(ThreadParams::default()).accepts(), &[ThreadMill]);
        assert_eq!(Kind::Roughing3d(RoughParams::default()).accepts(), &[EndMill, BallNose, BullNose, TaperedBallNose]);
        assert_eq!(Kind::Vcarve { params: VCarveParams::default(), v_tool: Tool::default(), clear_tool: None }.accepts(), &[VBit]);
    }

    /// A texture is cut with round-nosed bits alone, to its depth from its start, and saves as its
    /// own type.
    #[test]
    fn a_texture_is_cut_with_a_round_nosed_bit() {
        let kind = Kind::Texture(TextureParams { depth: 2.0, start_depth: 0.5, seed: 42, ..TextureParams::default() });
        assert_eq!(kind.accepts(), &[ToolKind::BallNose, ToolKind::BullNose, ToolKind::TaperedBallNose]);
        assert_eq!(kind.label(), "Texture");
        assert_eq!((kind.depth(), kind.start_depth()), (Some(2.0), 0.5));
        let saved = serde_json::to_value(&kind).unwrap();
        assert_eq!((saved["type"].as_str(), saved["seed"].as_u64()), (Some("texture"), Some(42)));
        let back: Kind = serde_json::from_value(saved).unwrap();
        assert_eq!(back, kind);
    }

    /// Sketch carving is cut with a V-bit alone, to its depth from its start; without hatching, the
    /// hatch settings change nothing it cuts.
    #[test]
    fn sketch_carving_is_cut_with_a_v_bit() {
        let kind = Kind::SketchCarve(SketchParams { depth: 1.0, start_depth: 0.5, seed: 9, ..SketchParams::default() });
        assert_eq!(kind.accepts(), &[ToolKind::VBit]);
        assert_eq!((kind.label(), kind.depth(), kind.start_depth()), ("Sketch carving", Some(1.0), 0.5));
        let saved = serde_json::to_value(&kind).unwrap();
        assert_eq!((saved["type"].as_str(), saved["hatch"].as_str()), (Some("sketch_carve"), Some("none")));
        let back: Kind = serde_json::from_value(saved).unwrap();
        assert_eq!(back, kind);
    }

    /// A keyhole slot is cut with a keyhole bit alone, to its depth from its start; its tool saves
    /// its neck, and a tool without one saves none.
    #[test]
    fn a_keyhole_slot_is_cut_with_a_keyhole_bit() {
        let kind = Kind::KeyholeSlot(KeyholeParams { depth: 7.0, start_depth: 0.5, ..KeyholeParams::default() });
        assert_eq!(kind.accepts(), &[ToolKind::Keyhole]);
        assert_eq!(kind.label(), "Keyhole slot");
        assert_eq!((kind.depth(), kind.start_depth()), (Some(7.0), 0.5));
        let saved = serde_json::to_value(&kind).unwrap();
        assert_eq!((saved["type"].as_str(), saved["tool"]["kind"].as_str()), (Some("keyhole_slot"), Some("keyhole")));
        assert_eq!(saved["tool"]["neck_diameter"], 4.7625);
        assert!(serde_json::to_value(Tool::default()).unwrap().get("neck_diameter").is_none(), "other tools save as they did");
        let back: Kind = serde_json::from_value(saved).unwrap();
        assert_eq!(back, kind);
    }

    /// A straight inlay is its pocket's tools, depth and start, cut with flat end mills alone; the
    /// pass choices its pocket doesn't read leave its inputs alone, as a pocket's do.
    #[test]
    fn a_straight_inlay_is_its_pockets_tools_and_depth() {
        let end_mill = |d: f64| Tool { diameter: d, ..Tool::default() };
        let pocket = PocketParams { tool: end_mill(6.0), more_tools: vec![end_mill(3.0)], depth: 5.0, start_depth: 1.0, ..PocketParams::default() };
        let kind = Kind::StraightInlay { inlay: StraightInlayParams::default(), pocket, part: InlayPart::Both };
        assert_eq!(kind.accepts(), &[ToolKind::EndMill]);
        assert_eq!(kind.label(), "Straight inlay");
        assert_eq!(kind.tools().iter().map(|t| t.diameter).collect::<Vec<_>>(), [6.0, 3.0]);
        assert_eq!((kind.depth(), kind.start_depth()), (Some(5.0), 1.0));
        let mut by_count = kind.clone();
        let Kind::StraightInlay { pocket, .. } = &mut by_count else { panic!("a straight inlay") };
        pocket.last_pass = 0.7;
        assert_eq!(by_count.inputs().unwrap(), kind.inputs().unwrap(), "the last pass is read only by passes set by it");
        assert!(kind.inputs().unwrap()["pocket"].get("pass_count").is_none());
        let back: Kind = serde_json::from_value(serde_json::to_value(&kind).unwrap()).unwrap();
        assert_eq!(back, kind);
        assert_eq!(serde_json::to_value(&kind).unwrap()["type"], "straight_inlay");
    }

    #[test]
    fn labels_and_relief_image_accessors() {
        assert_eq!(Kind::Profile(ProfileParams::default()).label(), "Profile");
        assert_eq!(Kind::Vcarve { params: VCarveParams::default(), v_tool: Tool::default(), clear_tool: None }.label(), "V-carve");
        assert_eq!(
            Kind::Inlay {
                inlay: Default::default(),
                params: VCarveParams::default(),
                v_tool: Tool::default(),
                clear_tool: None,
                part: InlayPart::Both
            }
            .label(),
            "V-carve inlay"
        );
        assert_eq!(Kind::PhotoVcarve(Default::default()).label(), "Photo V-carve");
        // A body 3D toolpath shows its source; an image one shows its placement.
        let rough = Kind::Roughing3d(RoughParams::default());
        let (source, diameter) = rough.relief().unwrap();
        assert_eq!(source.scale, 1.0);
        assert_eq!(diameter, 3.175);
        assert!(rough.image().is_none());
        let photo = Kind::PhotoVcarve(PhotoParams::default());
        assert_eq!(photo.image().unwrap().width, 100.0);
        assert!(photo.relief().is_none(), "an image toolpath has no body source");
    }

    #[test]
    fn job_tools_group_consecutive_runs() {
        let em = || Tool { kind: ToolKind::EndMill, diameter: 3.0, ..Tool::default() };
        let vbit = Tool { kind: ToolKind::VBit, angle_deg: 60.0, ..Tool::default() };
        let defs = vec![
            def(1, "A", Kind::Profile(ProfileParams { tool: em(), ..ProfileParams::default() })),
            def(2, "B", Kind::Profile(ProfileParams { tool: Tool { diameter: 6.0, ..em() }, ..ProfileParams::default() })),
            def(3, "C", Kind::Vcarve { params: VCarveParams::default(), v_tool: vbit, clear_tool: None }),
        ];
        assert_eq!(job_tools(&defs), vec!["3 mm end mill", "6 mm end mill", "60deg V-bit"]);
        // The same tool in a row counts once.
        let same = vec![
            def(1, "A", Kind::Profile(ProfileParams { tool: em(), ..ProfileParams::default() })),
            def(2, "B", Kind::Pocket(PocketParams { tool: em(), ..PocketParams::default() })),
        ];
        assert_eq!(job_tools(&same), vec!["3 mm end mill"]);
    }

    #[test]
    fn a_job_round_trips_through_json() {
        let mut job = Job::default();
        job.upsert(def(
            1,
            "Letters",
            Kind::Vcarve {
                params: VCarveParams { max_depth: 1.0, flat_tool_diameter: 1.0, ..VCarveParams::default() },
                v_tool: Tool::default(),
                clear_tool: None,
            },
        ));
        let second = job.fresh_name("Profile");
        job.upsert(def(2, &second, Kind::Profile(ProfileParams { depth: 4.0, ..ProfileParams::default() })));
        let json = serde_json::to_string(&job).unwrap();
        assert!(json.contains(r#""type":"profile""#) && json.contains(r#""type":"vcarve""#), "{json}");
        let back: Job = serde_json::from_str(&json).unwrap();
        assert_eq!(back.toolpaths.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), vec!["Letters", "Profile 1"]);
        assert_eq!(back.toolpaths.iter().map(|t| t.id).collect::<Vec<_>>(), vec![ToolpathId(1), ToolpathId(2)]);
        match &back.toolpaths[0].kind {
            Kind::Vcarve { params, .. } => assert_eq!(params.max_depth, 1.0),
            _ => panic!("wrong kind"),
        }
        match &back.toolpaths[1].kind {
            Kind::Profile(p) => assert_eq!(p.depth, 4.0),
            _ => panic!("wrong kind"),
        }
    }

    /// `tool_mut` reaches the tool each kind holds: the V-carve's V-bit and a params' tool.
    #[test]
    fn tool_mut_reaches_the_tool() {
        let mut k = Kind::Vcarve { params: VCarveParams::default(), v_tool: Tool::default(), clear_tool: None };
        k.tool_mut().flutes = 3;
        assert_eq!(k.tool().flutes, 3, "the V-carve's V-bit");
        let mut k = Kind::Pocket(PocketParams::default());
        k.tool_mut().diameter = 6.0;
        assert_eq!(k.tool().diameter, 6.0);
    }

    /// A library tool's shape, flutes, cutting length, number and name go into the toolpath; its
    /// sizes, angles, speeds and feeds stay the toolpath's own (a form edit is that toolpath's).
    #[test]
    fn use_library_tool_takes_the_libraries_shape() {
        let lib_tool = Tool {
            kind: ToolKind::EndMill,
            diameter: 6.35,
            flutes: 2,
            flute_length: 25.4,
            number: Some(3),
            library_name: Some("1/4 in end mill".into()),
            material: Some("MDF".into()),
            feed: 3660.0,
            rpm: 16000.0,
            ..Tool::default()
        };
        // A profile's form has its own diameter: it stays; the kind follows the library tool.
        let mut k = Kind::Profile(ProfileParams { tool: Tool { diameter: 3.175, ..Tool::default() }, ..ProfileParams::default() });
        k.use_library_tool(&lib_tool).unwrap();
        let t = k.tool();
        assert_eq!(t.diameter, 3.175);
        assert_eq!(t.kind, ToolKind::EndMill);
        assert_eq!(t.flute_length, 25.4);
        assert_eq!(t.number, Some(3));
        assert_eq!(t.library_name.as_deref(), Some("1/4 in end mill"));
        assert_eq!(t.material.as_deref(), Some("MDF"));
        assert_eq!((t.feed, t.rpm), (1000.0, 18000.0), "the toolpath's own speeds and feeds");

        // A V-carve's form has no diameter field: the bit's diameter can only come from the
        // library (it sets how deep the bit reaches at full width). The angle stays its own.
        // A 12.7 mm 90 deg V-bit reaches 6.35 mm, not the 1.59 the toolpath's own 3.175 would.
        let vbit = Tool { kind: ToolKind::VBit, diameter: 12.7, angle_deg: 60.0, number: Some(9), ..Tool::default() };
        let mut k = Kind::Vcarve { params: VCarveParams::default(), v_tool: Tool { diameter: 3.175, ..Tool::default() }, clear_tool: None };
        k.use_library_tool(&vbit).unwrap();
        let t = k.tool();
        assert_eq!(t.diameter, 12.7);
        assert_eq!(t.number, Some(9));
        assert_eq!(t.angle_deg, 90.0, "the toolpath's own angle");
        assert!((t.max_cut_depth().unwrap() - 6.35).abs() < 1e-9);

        // A tapered ball nose's taper angle comes with it.
        let tapered = Tool { kind: ToolKind::TaperedBallNose, diameter: 6.35, angle_deg: 7.2, tip_radius: 0.8, ..Tool::default() };
        let mut k = Kind::Roughing3d(RoughParams::default());
        k.use_library_tool(&tapered).unwrap();
        let t = k.tool();
        assert_eq!((t.kind, t.angle_deg, t.tip_radius), (ToolKind::TaperedBallNose, 7.2, 0.8));

        // A kind refuses a tool it cannot cut with.
        let mut k = Kind::Vcarve { params: VCarveParams::default(), v_tool: Tool::default(), clear_tool: None };
        let refused = k.use_library_tool(&lib_tool).unwrap_err();
        assert_eq!(refused.0, "1/4 in end mill is a EndMill; V-carve needs VBit");
    }

    fn every_kind() -> Vec<Kind> {
        vec![
            Kind::Profile(Default::default()),
            Kind::Pocket(Default::default()),
            Kind::Drill(Default::default()),
            Kind::Chamfer(Default::default()),
            Kind::QuickEngrave(Default::default()),
            Kind::Fluting(Default::default()),
            Kind::Prism(Default::default()),
            Kind::ThreadMill(Default::default()),
            Kind::Vcarve { params: Default::default(), v_tool: Tool::default(), clear_tool: None },
            Kind::Inlay {
                inlay: Default::default(),
                params: Default::default(),
                v_tool: Tool::default(),
                clear_tool: None,
                part: Default::default(),
            },
            Kind::Roughing3d(Default::default()),
            Kind::Finishing3d(Default::default()),
            Kind::PhotoVcarve(Default::default()),
            Kind::LaserProfile(Default::default()),
        ]
    }

    /// The settings that came after toolpaths were first saved add nothing to their inputs while
    /// they are as the cut always was: the keys here are those of SolidCraft 0.68.0's designs.
    #[test]
    fn a_toolpath_from_before_the_later_settings_has_the_inputs_it_had() {
        let keys = |v: &serde_json::Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
        let mut seen = String::new();
        for kind in every_kind() {
            let v = kind.inputs().unwrap();
            seen.push_str(&format!("{}: {}\n", v["type"].as_str().unwrap(), keys(&v)));
            for nested in ["params", "inlay"] {
                if let Some(v) = v.get(nested) {
                    seen.push_str(&format!("  {nested}: {}\n", keys(v)));
                }
            }
            // And such a design loads, as the toolpath it was.
            assert_eq!(serde_json::from_value::<Kind>(v).unwrap(), kind);
        }
        assert_eq!(seen, include_str!("testdata/kinds_before.txt"));
    }

    /// A pass setting's values that the chosen way of setting passes does not read cut nothing:
    /// changing them leaves a toolpath's inputs as they were. The value it reads does not.
    #[test]
    fn the_pass_values_a_choice_does_not_read_are_no_inputs() {
        let profile = |p: ProfileParams| Kind::Profile(p).inputs().unwrap();
        let pocket = |p: PocketParams| Kind::Pocket(p).inputs().unwrap();
        let others = ProfileParams { pass_count: 7, last_pass: 1.0, pass_depths: vec![1.0], ..Default::default() };
        assert_eq!(profile(others.clone()), profile(Default::default()), "by the tool, none is read");
        let count = |n| ProfileParams { passes: PassesBy::Count, pass_count: n, ..Default::default() };
        assert_eq!(profile(ProfileParams { last_pass: 2.0, ..count(3) }), profile(count(3)));
        assert_ne!(profile(count(4)), profile(count(3)), "the count is read");
        let last = |t| PocketParams { passes: PassesBy::Last, last_pass: t, ..Default::default() };
        assert_eq!(pocket(PocketParams { pass_count: 9, ..last(0.4) }), pocket(last(0.4)));
        assert_ne!(pocket(last(0.3)), pocket(last(0.4)), "the last pass is read");
        let each = |d: Vec<f64>| PocketParams { passes: PassesBy::Each, pass_depths: d, ..Default::default() };
        assert_eq!(pocket(PocketParams { last_pass: 0.9, ..each(vec![1.0]) }), pocket(each(vec![1.0])));
        assert_ne!(pocket(each(vec![1.0])), pocket(each(vec![2.0])), "the depths are read");
    }

    /// A toolpath with a final pass, last computed before a narrow place was cut level by level,
    /// reads as changed: its saved form alone is no longer its inputs. One without is as it was.
    #[test]
    fn a_final_pass_from_before_the_levels_reads_as_changed() {
        for (kind, changed) in [
            (Kind::Profile(ProfileParams { final_pass: 0.5, ..Default::default() }), true),
            (Kind::Pocket(PocketParams { final_pass: 0.5, ..Default::default() }), true),
            (Kind::Profile(Default::default()), false),
            (Kind::Pocket(Default::default()), false),
        ] {
            assert_eq!(kind.inputs().unwrap().get("final_pass_by_levels").is_some(), changed);
            assert!(serde_json::to_value(&kind).unwrap().get("final_pass_by_levels").is_none(), "it is not saved as a setting");
        }
    }

    #[test]
    fn a_later_setting_that_is_set_is_an_input() {
        let p = ProfileParams::default();
        for changed in [
            ProfileParams { start_depth: 1.0, ..p.clone() },
            ProfileParams { order: Some(crate::CutOrder::AsSelected), ..p.clone() },
            ProfileParams { lead: crate::Lead::Arc, ..p.clone() },
            ProfileParams { tab_points: vec![CurvePoint { sketch: 1, curve: "c".into(), at: 0.5 }], ..p.clone() },
            ProfileParams { open_side: crate::OpenSide::Left, ..p.clone() },
        ] {
            assert_ne!(Kind::Profile(changed).inputs().unwrap(), Kind::Profile(p.clone()).inputs().unwrap());
        }
        let p = FinishParams::default();
        for changed in [
            FinishParams { boundary: Boundary::Shape, ..p.clone() },
            FinishParams { more_tools: vec![Tool::default()], ..p.clone() },
            FinishParams { pattern: crate::FinishPattern::Offset, ..p.clone() },
        ] {
            assert_ne!(Kind::Finishing3d(changed).inputs().unwrap(), Kind::Finishing3d(p.clone()).inputs().unwrap());
        }
    }

    /// A template keeps no places picked on the design's curves, an inlay's leftover V-carve starts
    /// included.
    #[test]
    fn a_template_drops_every_picked_place() {
        let at = || vec![CurvePoint { sketch: 1, curve: "c".into(), at: 0.5 }];
        let mut profile =
            Kind::Profile(ProfileParams { start_at: StartAt::Picked, start_points: at(), tab_points: at(), ..ProfileParams::default() });
        let params = VCarveParams { start_at: StartAt::Picked, start_points: at(), ..VCarveParams::default() };
        let mut vcarve = Kind::Vcarve { params: params.clone(), v_tool: Tool::default(), clear_tool: None };
        let mut inlay = Kind::Inlay { inlay: InlayParams::default(), params, v_tool: Tool::default(), clear_tool: None, part: InlayPart::Both };
        for kind in [&mut profile, &mut vcarve, &mut inlay] {
            kind.drop_places();
            let json = serde_json::to_string(&*kind).unwrap();
            assert!(!json.contains("\"curve\""), "{json}");
            assert!(!json.contains("\"picked\""), "{json}");
        }
    }

    fn sketch(id: u64) -> SourceRef {
        SourceRef::Profiles { sketch: id, loops: vec![], sides: vec![] }
    }

    fn finishing(tool: f64, after: u64) -> Kind {
        Kind::Pocket(PocketParams { tool: Tool { diameter: tool, ..Tool::default() }, rest_from: Some(ToolpathId(after)), ..PocketParams::default() })
    }

    fn after_of(def: &ToolpathDef) -> &After {
        match &def.kind {
            Kind::Pocket(PocketParams { after: Some(after), .. }) => after,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_finishing_pocket_takes_the_shapes_depths_and_tools_of_the_pockets_it_finishes() {
        let rough =
            PocketParams { tool: Tool { diameter: 8.0, ..Tool::default() }, depth: 6.0, start_depth: 1.0, allowance: 0.5, ..PocketParams::default() };
        let mut first = def(1, "Rough", Kind::Pocket(rough.clone()));
        first.sources = vec![sketch(7)];
        first.side = Side::Two;
        let job = Job { toolpaths: vec![first, def(2, "Finish", finishing(3.0, 1)), def(3, "Corners", finishing(1.5, 2))], merges: vec![] };
        // The tools as the job cuts them: a feed the job's material gives.
        let prepare = |d: &ToolpathDef| {
            let mut d = d.clone();
            d.kind.tools_mut().into_iter().for_each(|t| t.feed = 1234.0);
            d
        };
        let corners = job.resolved(prepare(&job.toolpaths[2]), prepare);
        assert_eq!(corners.sources, vec![sketch(7)]);
        assert_eq!(corners.side, Side::Two);
        let Kind::Pocket(p) = &corners.kind else { panic!() };
        assert_eq!((p.depth, p.start_depth, p.tool.diameter), (6.0, 1.0, 1.5));
        let After::Pockets(earlier) = after_of(&corners) else { panic!("{:?}", after_of(&corners)) };
        let tools: Vec<(f64, f64, f64)> = earlier.iter().map(|e| (e.tool.diameter, e.allowance, e.tool.feed)).collect();
        assert_eq!(tools, vec![(8.0, 0.5, 1234.0), (3.0, 0.0, 1234.0)]);
        assert!(earlier.iter().all(|e| e.rest_from.is_none() && e.after.is_none()));
        // It is read for cutting only: saved, a finishing pocket names the one it finishes and no more.
        let saved = serde_json::to_value(&job.toolpaths[2]).unwrap();
        assert_eq!(saved["rest_from"], 2);
        assert!(saved.get("after").is_none());
        let read: ToolpathDef = serde_json::from_value(serde_json::to_value(&corners).unwrap()).unwrap();
        assert!(matches!(&read.kind, Kind::Pocket(p) if p.after.is_none()), "never read back");
        // An ordinary pocket saves as before, and comes back as it is.
        assert!(serde_json::to_value(&job.toolpaths[0]).unwrap().get("rest_from").is_none());
        assert_eq!(job.resolved(job.toolpaths[0].clone(), Clone::clone), job.toolpaths[0]);
        assert_eq!(job.finished_by(ToolpathId(1)).iter().map(|d| d.id).collect::<Vec<_>>(), vec![ToolpathId(2)]);
    }

    #[test]
    fn a_finishing_pocket_says_why_when_what_it_finishes_is_gone_is_not_a_pocket_or_comes_after_it() {
        let profile = def(4, "Outline", Kind::Profile(ProfileParams::default()));
        let cases = [
            (vec![def(2, "Finish", finishing(3.0, 1))], "is gone"),
            (vec![profile, def(2, "Finish", finishing(3.0, 4))], "Outline, which is not a pocket"),
            (vec![def(2, "Finish", finishing(3.0, 1)), def(1, "Rough", Kind::Pocket(PocketParams::default()))], "move it after"),
            (vec![def(2, "Finish", finishing(3.0, 2))], "move it after"),
        ];
        for (toolpaths, says) in cases {
            let job = Job { toolpaths, merges: vec![] };
            let finish = job.toolpaths.iter().find(|t| t.id == ToolpathId(2)).unwrap();
            match after_of(&job.resolved(finish.clone(), Clone::clone)) {
                After::Refused(why) => assert!(why.starts_with("Finish: ") && why.contains(says), "{why}"),
                other => panic!("{other:?}"),
            }
        }
    }
}
