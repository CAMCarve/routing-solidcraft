//! Every 2D operation's parameters, as the design keeps them: the defaults and the enums the
//! forms offer.
//!
//! Ported from `CAMCarve/carvepath` `crates/engine/src/ops.rs` at `78e6a0c` (the parameter types
//! and their enums) and `lib.rs` (`Params`, the V-carve parameters, renamed [`VCarveParams`]).
//! The defaults and serde shapes are upstream's; the checks the operations run on them are
//! `solidcore-toolpath`'s, with upstream's messages (the feature crate's tool runs its own
//! [`Tool::validate`](crate::Tool::validate) first, as upstream's operations did).
//!
//! | Rust                  | Upstream                     |
//! |-----------------------|------------------------------|
//! | [`Side`]              | `Side` (cut side)            |
//! | [`Direction`]         | `Direction`                  |
//! | [`TabShape`]          | `TabShape`                   |
//! | [`ProfileParams`]     | `ProfileParams`              |
//! | [`PocketStyle`]       | `PocketStyle`                |
//! | [`PocketParams`]      | `PocketParams`               |
//! | [`DrillParams`]       | `DrillParams`                |
//! | [`ChamferParams`]     | `ChamferParams`              |
//! | [`Fill`]              | `Fill`                       |
//! | [`EngraveParams`]     | `EngraveParams`              |
//! | [`FluteRamp`]         | `FluteRamp`                  |
//! | [`FluteParams`]       | `FluteParams`                |
//! | [`PrismParams`]       | `PrismParams`                |
//! | [`ThreadParams`]      | `ThreadParams`               |
//! | [`InlayParams`]       | `InlayParams`                |
//! | [`VCarveParams`]      | `lib.rs`'s `Params`          |
//!
//! Deviations: upstream's `Params` is [`VCarveParams`] here, so the crate's parameter types read
//! alike; `INLAY_PLUG_GAP` stays (the plug's room beside the pocket when one toolpath cuts both
//! parts). The operations themselves — `profile`, `pocket`, `chamfer_depth`, `cut_width`, the
//! inlay's region maths — are `solidcore-toolpath`'s.

use serde::{Deserialize, Serialize};

use crate::tool::{Tool, ToolKind};

/// Which way round the cut the tool travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Climb,
    Conventional,
}

/// Which side of the region the cut is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Cut outside the region (the region is the part).
    Outside,
    /// Cut inside the region (the region is a hole or opening).
    Inside,
    /// Tool centre on the outline.
    On,
}

/// The shape of a holding tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabShape {
    /// The tool stops, lifts straight up, crosses the tab and plunges again.
    #[default]
    Flat,
    /// The tool ramps up onto the tab and down the far side without stopping.
    Ramped,
}

/// Cutting a closed profile.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ProfileParams {
    pub tool: Tool,
    /// Cut depth, mm (to the bottom of the material for a cut-out).
    pub depth: f64,
    pub side: Side,
    pub direction: Direction,
    /// Material left on the part, mm (negative cuts into it).
    pub allowance: f64,
    /// Ramp-in angle along the path, degrees (0: plunge).
    pub ramp_angle_deg: f64,
    /// Holding tabs per closed loop (0: none), when `tab_spacing` is 0.
    pub tabs: usize,
    /// One tab every this far along each loop, mm (0: `tabs` per loop instead).
    pub tab_spacing: f64,
    pub tab_shape: TabShape,
    /// Move each tab, where there is room, onto a straight stretch of the cut, off corners and
    /// curves, where it is easier to clean up.
    pub tab_avoid_corners: bool,
    /// Tab length along the cut (the material left), mm.
    pub tab_length: f64,
    /// Tab thickness (height left above the bottom of the cut), mm.
    pub tab_thickness: f64,
    /// Material left on the wall by the passes down, then cut away by one last pass at full
    /// depth, mm (0: none). Inside and outside only.
    pub final_pass: f64,
    pub step: f64,
}

impl Default for ProfileParams {
    fn default() -> Self {
        ProfileParams {
            tool: Tool::default(),
            depth: 6.0,
            side: Side::Outside,
            direction: Direction::Climb,
            allowance: 0.0,
            ramp_angle_deg: 3.0,
            tabs: 0,
            tab_spacing: 0.0,
            tab_shape: TabShape::Flat,
            tab_avoid_corners: false,
            tab_length: 6.0,
            tab_thickness: 1.5,
            final_pass: 0.0,
            step: 0.15,
        }
    }
}

/// How a pocket's floor is cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PocketStyle {
    /// Concentric loops following the outline.
    Offset,
    /// Back-and-forth lines at `raster_angle_deg`, then a pass around the edge.
    Raster,
}

/// Clearing a region down to a depth.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PocketParams {
    pub tool: Tool,
    pub depth: f64,
    pub style: PocketStyle,
    pub raster_angle_deg: f64,
    /// Material left on the walls, mm.
    pub allowance: f64,
    pub ramp_angle_deg: f64,
    /// Material left on the walls by the clearing, then cut away by one last lap of each wall
    /// at full depth, mm (0: none). The floor is cleared as before.
    pub final_pass: f64,
    pub step: f64,
}

impl Default for PocketParams {
    fn default() -> Self {
        PocketParams {
            tool: Tool::default(),
            depth: 3.0,
            style: PocketStyle::Offset,
            raster_angle_deg: 0.0,
            allowance: 0.0,
            ramp_angle_deg: 3.0,
            final_pass: 0.0,
            step: 0.15,
        }
    }
}

/// Drilling the sketch's circles.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct DrillParams {
    pub tool: Tool,
    pub depth: f64,
    /// Depth of each peck, mm (0: drill in one go).
    pub peck: f64,
    /// After each peck: true lifts clear of the hole, false lifts 0.5 mm to break the chip.
    pub full_retract: bool,
    /// Pause at the bottom, seconds.
    pub dwell_s: f64,
    /// Only circles with a diameter in this range, mm (0: no limit).
    pub min_diameter: f64,
    pub max_diameter: f64,
}

impl Default for DrillParams {
    fn default() -> Self {
        DrillParams {
            tool: Tool { kind: ToolKind::Drill, diameter: 3.0, feed: 300.0, plunge_feed: 300.0, ..Tool::default() },
            depth: 6.0,
            peck: 2.0,
            full_retract: true,
            dwell_s: 0.0,
            min_diameter: 0.0,
            max_diameter: 0.0,
        }
    }
}

/// A chamfer along a region's edges, with a V-bit.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ChamferParams {
    /// A V-bit.
    pub tool: Tool,
    /// Width of the chamfer across the top face, mm.
    pub width: f64,
    /// Outside: chamfer the edges of a part (air outside the region).
    /// Inside: chamfer the edges of a hole or pocket (air inside the region).
    pub side: Side,
    pub direction: Direction,
    pub step: f64,
}

impl Default for ChamferParams {
    fn default() -> Self {
        ChamferParams {
            tool: Tool { kind: ToolKind::VBit, angle_deg: 90.0, diameter: 12.7, pass_depth: 3.0, ..Tool::default() },
            width: 1.0,
            side: Side::Outside,
            direction: Direction::Climb,
            step: 0.15,
        }
    }
}

/// How an engraving's shapes are filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// Along the lines only.
    #[default]
    None,
    /// Closed shapes filled with loops following the outline.
    Offset,
    /// Closed shapes filled with back-and-forth lines.
    Raster,
}

/// Quick engrave: the sketch's lines and filled shapes, carved at a depth.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct EngraveParams {
    /// A V-bit (or engraving cutter) or an end mill.
    pub tool: Tool,
    pub depth: f64,
    pub fill: Fill,
    /// Fill line spacing as a fraction of the cut's width at depth.
    pub fill_stepover: f64,
    pub raster_angle_deg: f64,
    pub step: f64,
}

impl Default for EngraveParams {
    fn default() -> Self {
        EngraveParams {
            tool: Tool { kind: ToolKind::VBit, angle_deg: 30.0, tip_diameter: 0.2, pass_depth: 1.0, ..Tool::default() },
            depth: 0.3,
            fill: Fill::None,
            fill_stepover: 0.5,
            raster_angle_deg: 0.0,
            step: 0.15,
        }
    }
}

/// Which ends of a fluted line ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FluteRamp {
    /// Full depth along the whole line.
    Full,
    /// Ramp down from the start.
    Start,
    /// Ramp up to the end.
    End,
    /// Both ends ramp: a flute that tapers in and out.
    #[default]
    Both,
}

/// Fluting: the tool runs along each open line, its depth following the ramp profile.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct FluteParams {
    /// Usually a ball nose or a V-bit.
    pub tool: Tool,
    pub depth: f64,
    pub ramp: FluteRamp,
    /// Length of each ramp, mm (0: half the line, a full taper).
    pub ramp_length: f64,
    /// Smooth (eased) ramps instead of straight ones.
    pub smooth: bool,
    pub step: f64,
}

impl Default for FluteParams {
    fn default() -> Self {
        FluteParams {
            tool: Tool { kind: ToolKind::BallNose, diameter: 6.35, pass_depth: 3.0, ..Tool::default() },
            depth: 3.0,
            ramp: FluteRamp::Both,
            ramp_length: 0.0,
            smooth: true,
            step: 0.15,
        }
    }
}

/// Prism carving: each shape becomes a raised bevelled prism.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PrismParams {
    /// A V-bit: its angle sets the bevel.
    pub tool: Tool,
    /// Depth of the bevel at the shape's edge, mm. 0: deep enough that the
    /// widest part of each shape peaks exactly at the surface.
    pub height: f64,
    pub direction: Direction,
    pub step: f64,
}

impl Default for PrismParams {
    fn default() -> Self {
        PrismParams {
            tool: Tool { kind: ToolKind::VBit, angle_deg: 90.0, diameter: 25.4, pass_depth: 3.0, ..Tool::default() },
            height: 0.0,
            direction: Direction::Climb,
            step: 0.15,
        }
    }
}

/// Thread milling: helical passes round each circle.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ThreadParams {
    /// A single-form thread mill: its cutting diameter.
    pub tool: Tool,
    /// Thread pitch, mm.
    pub pitch: f64,
    /// Length of thread down from the top, mm.
    pub length: f64,
    /// Internal (a threaded hole; the circle is the hole) or external (a
    /// threaded boss; the circle is the boss).
    pub internal: bool,
    pub right_hand: bool,
    /// Major diameter, mm (0: the circle's diameter).
    pub major_diameter: f64,
    /// Radial thread depth, mm (0: 0.6134 × pitch, ISO metric).
    pub thread_depth: f64,
    /// Radial passes to reach full thread depth.
    pub radial_passes: usize,
    pub min_diameter: f64,
    pub max_diameter: f64,
}

impl Default for ThreadParams {
    fn default() -> Self {
        ThreadParams {
            tool: Tool { kind: ToolKind::ThreadMill, diameter: 4.0, feed: 300.0, plunge_feed: 200.0, ..Tool::default() },
            pitch: 1.0,
            length: 8.0,
            internal: true,
            right_hand: true,
            major_diameter: 0.0,
            thread_depth: 0.0,
            radial_passes: 2,
            min_diameter: 0.0,
            max_diameter: 0.0,
        }
    }
}

/// A V-carve inlay: the female pocket and the male plug carved as one job.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct InlayParams {
    /// Female pocket depth (flat depth of its V-carve), mm.
    pub pocket_depth: f64,
    /// Male start depth, mm: the male V-carve starts this far below the
    /// surface. The plug seats when its face is this deep in the pocket, so
    /// the gap under it is pocket_depth - start_depth.
    pub start_depth: f64,
    /// How far the male carve goes below its start depth, mm.
    pub male_depth: f64,
    /// Background around the male plug, mm.
    pub margin: f64,
}

impl Default for InlayParams {
    fn default() -> Self {
        InlayParams { pocket_depth: 5.0, start_depth: 2.5, male_depth: 5.0, margin: 5.0 }
    }
}

/// Room between the pocket and the plug when one toolpath cuts both, mm.
pub const INLAY_PLUG_GAP: f64 = 10.0;

/// The V-carve itself: the bit's angle and how deep it may go, the boundary
/// sampling, and the flat end mill that clears the floor where `max_depth`
/// caps the bit. Upstream's `lib.rs::Params`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct VCarveParams {
    /// Included angle of the V-bit, degrees (60, 90, …).
    pub bit_angle_deg: f64,
    /// Deepest the bit may go, mm (positive). Wider areas are left flat-capped.
    pub max_depth: f64,
    /// Boundary sampling step, mm. Smaller = more accurate, slower.
    pub step: f64,
    /// Leaf branches shorter than this are pruned as sampling noise, mm.
    pub spur_len: f64,
    /// Polyline simplification tolerance, mm.
    pub simplify_tol: f64,
    pub safe_z: f64,
    pub feed: f64,
    pub plunge_feed: f64,
    /// Flat end mill diameter for clearing the floor where `max_depth` caps the
    /// V-bit, mm. 0 = no clearing (the V-bit alone, flat-capped).
    pub flat_tool_diameter: f64,
    /// Clearing step-over as a fraction of the flat tool's diameter.
    pub stepover: f64,
    /// Clearing depth per layer, mm. 0 = the full depth in one layer.
    pub stepdown: f64,
    /// Highest ridge the V-bit may leave on a floor the end mill can't reach
    /// (narrower than the end mill), mm. Sets the spacing of extra V-bit floor
    /// passes. 0 = no extra passes.
    pub floor_ridge: f64,
    /// End mill entry: ramp down along each clearing loop at this angle,
    /// degrees from horizontal. 0 = plunge straight down.
    pub ramp_angle_deg: f64,
    /// Spindle speed, rpm (M3 S...).
    pub rpm: f64,
}

impl Default for VCarveParams {
    fn default() -> Self {
        VCarveParams {
            bit_angle_deg: 60.0,
            max_depth: 3.0,
            step: 0.15,
            spur_len: 0.45,
            simplify_tol: 0.005,
            safe_z: 5.0,
            feed: 1000.0,
            plunge_feed: 300.0,
            flat_tool_diameter: 0.0,
            stepover: 0.4,
            stepdown: 0.0,
            floor_ridge: 0.1,
            ramp_angle_deg: 3.0,
            rpm: 18000.0,
        }
    }
}

impl VCarveParams {
    /// The limits upstream's `validate` set, in upstream's order, under upstream's messages.
    /// Upstream's `<= 0.0` let NaN through (it is neither above nor below); the checks are written
    /// `!(x > 0.0)`, which refuses NaN as well, as solidcore's do.
    pub fn validate(&self) -> Result<(), crate::RoutingError> {
        if !(1.0..179.0).contains(&self.bit_angle_deg) {
            return crate::err("bit angle must be between 1 and 179 degrees");
        }
        if !(self.max_depth > 0.0) || !(self.step > 0.0) {
            return crate::err("max_depth and step must be positive");
        }
        if !(self.flat_tool_diameter >= 0.0) || !(self.stepdown >= 0.0) {
            return crate::err("flat_tool_diameter and stepdown must not be negative");
        }
        if !(0.0..=45.0).contains(&self.ramp_angle_deg) {
            return crate::err("ramp_angle_deg must be between 0 (plunge) and 45 degrees");
        }
        if self.flat_tool_diameter > 0.0 && !(0.05..=0.95).contains(&self.stepover) {
            return crate::err("stepover must be between 0.05 and 0.95 of the flat tool's diameter");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn param_defaults_are_upstreams() {
        let p = ProfileParams::default();
        assert_eq!((p.depth, p.side, p.direction), (6.0, Side::Outside, Direction::Climb));
        assert_eq!((p.allowance, p.ramp_angle_deg, p.tabs, p.tab_spacing), (0.0, 3.0, 0, 0.0));
        assert_eq!((p.tab_shape, p.tab_avoid_corners, p.tab_length, p.tab_thickness), (TabShape::Flat, false, 6.0, 1.5));
        assert_eq!((p.final_pass, p.step), (0.0, 0.15));
        assert_eq!(p.tool, Tool::default());

        let p = PocketParams::default();
        assert_eq!((p.depth, p.style, p.raster_angle_deg), (3.0, PocketStyle::Offset, 0.0));
        assert_eq!((p.allowance, p.ramp_angle_deg, p.final_pass, p.step), (0.0, 3.0, 0.0, 0.15));

        let p = DrillParams::default();
        assert_eq!(p.tool.kind, ToolKind::Drill);
        assert_eq!((p.tool.diameter, p.tool.feed, p.tool.plunge_feed), (3.0, 300.0, 300.0));
        assert_eq!((p.depth, p.peck, p.full_retract, p.dwell_s), (6.0, 2.0, true, 0.0));
        assert_eq!((p.min_diameter, p.max_diameter), (0.0, 0.0));

        let p = ChamferParams::default();
        assert_eq!((p.tool.kind, p.tool.angle_deg, p.tool.diameter, p.tool.pass_depth), (ToolKind::VBit, 90.0, 12.7, 3.0));
        assert_eq!((p.width, p.side, p.direction, p.step), (1.0, Side::Outside, Direction::Climb, 0.15));

        let p = EngraveParams::default();
        assert_eq!((p.tool.kind, p.tool.angle_deg, p.tool.tip_diameter, p.tool.pass_depth), (ToolKind::VBit, 30.0, 0.2, 1.0));
        assert_eq!((p.depth, p.fill, p.fill_stepover, p.raster_angle_deg, p.step), (0.3, Fill::None, 0.5, 0.0, 0.15));

        let p = FluteParams::default();
        assert_eq!((p.tool.kind, p.tool.diameter, p.tool.pass_depth), (ToolKind::BallNose, 6.35, 3.0));
        assert_eq!((p.depth, p.ramp, p.ramp_length, p.smooth, p.step), (3.0, FluteRamp::Both, 0.0, true, 0.15));

        let p = PrismParams::default();
        assert_eq!((p.tool.kind, p.tool.angle_deg, p.tool.diameter, p.tool.pass_depth), (ToolKind::VBit, 90.0, 25.4, 3.0));
        assert_eq!((p.height, p.direction, p.step), (0.0, Direction::Climb, 0.15));

        let p = ThreadParams::default();
        assert_eq!((p.tool.kind, p.tool.diameter, p.tool.feed, p.tool.plunge_feed), (ToolKind::ThreadMill, 4.0, 300.0, 200.0));
        assert_eq!((p.pitch, p.length, p.internal, p.right_hand), (1.0, 8.0, true, true));
        assert_eq!((p.major_diameter, p.thread_depth, p.radial_passes), (0.0, 0.0, 2));
        assert_eq!((p.min_diameter, p.max_diameter), (0.0, 0.0));

        let p = InlayParams::default();
        assert_eq!((p.pocket_depth, p.start_depth, p.male_depth, p.margin), (5.0, 2.5, 5.0, 5.0));
        assert_eq!(INLAY_PLUG_GAP, 10.0);

        let p = VCarveParams::default();
        assert_eq!(
            (p.bit_angle_deg, p.max_depth, p.step, p.spur_len, p.simplify_tol, p.safe_z, p.feed, p.plunge_feed, p.flat_tool_diameter),
            (60.0, 3.0, 0.15, 0.45, 0.005, 5.0, 1000.0, 300.0, 0.0)
        );
        assert_eq!((p.stepover, p.stepdown, p.floor_ridge, p.ramp_angle_deg, p.rpm), (0.4, 0.0, 0.1, 3.0, 18000.0));
    }

    #[test]
    fn enums_carry_their_default() {
        assert_eq!(TabShape::default(), TabShape::Flat);
        assert_eq!(Fill::default(), Fill::None);
        assert_eq!(FluteRamp::default(), FluteRamp::Both);
        // The serde spellings are upstream's snake_case.
        let json = serde_json::to_string(&Side::Inside).unwrap();
        assert_eq!(json, "\"inside\"");
        assert_eq!(serde_json::from_str::<Direction>("\"conventional\"").unwrap(), Direction::Conventional);
        assert_eq!(serde_json::from_str::<PocketStyle>("\"raster\"").unwrap(), PocketStyle::Raster);
        assert_eq!(serde_json::from_str::<FluteRamp>("\"full\"").unwrap(), FluteRamp::Full);
    }

    #[test]
    fn vcarve_params_validate() {
        assert!(VCarveParams::default().validate().is_ok());
        let e = |p: VCarveParams| p.validate().unwrap_err().to_string();
        assert_eq!(e(VCarveParams { bit_angle_deg: 0.5, ..VCarveParams::default() }), "bit angle must be between 1 and 179 degrees");
        assert_eq!(e(VCarveParams { bit_angle_deg: 180.0, ..VCarveParams::default() }), "bit angle must be between 1 and 179 degrees");
        // Upstream's range is `1.0..179.0`, half-open: 1 is in, 179 is out.
        assert!(VCarveParams { bit_angle_deg: 1.0, ..VCarveParams::default() }.validate().is_ok());
        assert!(VCarveParams { bit_angle_deg: 178.5, ..VCarveParams::default() }.validate().is_ok());
        assert_eq!(e(VCarveParams { bit_angle_deg: 179.0, ..VCarveParams::default() }), "bit angle must be between 1 and 179 degrees");
        assert_eq!(e(VCarveParams { max_depth: 0.0, ..VCarveParams::default() }), "max_depth and step must be positive");
        assert_eq!(e(VCarveParams { step: -1.0, ..VCarveParams::default() }), "max_depth and step must be positive");
        // NaN is neither above nor below: refused, where upstream's `<= 0.0` passed it.
        assert_eq!(e(VCarveParams { max_depth: f64::NAN, ..VCarveParams::default() }), "max_depth and step must be positive");
        assert_eq!(e(VCarveParams { flat_tool_diameter: -0.5, ..VCarveParams::default() }), "flat_tool_diameter and stepdown must not be negative");
        assert_eq!(e(VCarveParams { ramp_angle_deg: 46.0, ..VCarveParams::default() }), "ramp_angle_deg must be between 0 (plunge) and 45 degrees");
        assert!(VCarveParams { ramp_angle_deg: 0.0, ..VCarveParams::default() }.validate().is_ok());
        assert!(VCarveParams { ramp_angle_deg: 45.0, ..VCarveParams::default() }.validate().is_ok());
        // The step-over fraction is checked only with a clearing tool.
        assert!(VCarveParams { stepover: 0.99, ..VCarveParams::default() }.validate().is_ok());
        assert_eq!(
            e(VCarveParams { flat_tool_diameter: 6.0, stepover: 0.99, ..VCarveParams::default() }),
            "stepover must be between 0.05 and 0.95 of the flat tool's diameter"
        );
        assert!(VCarveParams { flat_tool_diameter: 6.0, stepover: 0.05, ..VCarveParams::default() }.validate().is_ok());
    }

    #[test]
    fn partial_params_fill_from_defaults() {
        // What a form sends: only some fields.
        let p: ProfileParams = serde_json::from_str(r#"{"depth":4.0,"side":"inside","tool":{"diameter":6}}"#).unwrap();
        assert_eq!(p.depth, 4.0);
        assert_eq!(p.side, Side::Inside);
        assert_eq!(p.tool.diameter, 6.0);
        assert_eq!(p.tool.kind, ToolKind::EndMill);
        assert_eq!(p.direction, Direction::Climb);
        assert_eq!(p.tab_thickness, 1.5);

        let d: DrillParams = serde_json::from_str(r#"{"tool":{"kind":"drill","diameter":3.0}}"#).unwrap();
        assert_eq!(d.depth, 6.0);
        assert_eq!(d.peck, 2.0);

        let v: VCarveParams = serde_json::from_str(r#"{"max_depth":1.0}"#).unwrap();
        assert_eq!(v.max_depth, 1.0);
        assert_eq!(v.bit_angle_deg, 60.0);
    }
}
