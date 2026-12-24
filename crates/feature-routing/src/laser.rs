//! Laser cutting: the Laser Profile toolpath's parameters, the laser tool a new one starts from,
//! and the laser's output settings (the machine's Laser section).
//!
//! The maths is solidcore's (`solidcore-toolpath`'s `laser_profile`, the profile's geometry with
//! the tabs becoming bridges), and the writer is `gcode.rs`'s `laser_gcode`.
//!
//! Experimental: not yet tried on a real laser. Check the file, frame it and watch the first cut.

use serde::{Deserialize, Serialize};

use crate::tool::{Tool, ToolKind};

/// The order passes go in when a shape is cut more than once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PassOrder {
    /// Each pass round every shape, then the next: shapes cool between passes.
    #[default]
    EachPass,
    /// Every pass on one shape, then the next shape.
    EachShape,
}

/// The Laser Profile toolpath's parameters. `PartialEq`, as the feature crate's other parameter
/// types carry it for `Kind`'s.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct LaserParams {
    /// The laser: `diameter` its kerf, `feed` its speed, `power_pct`, `passes`, `air_assist`.
    pub tool: Tool,
    pub side: crate::ops::Side,
    /// Material left on the part, mm (negative cuts into it).
    pub allowance: f64,
    pub order: PassOrder,
    /// Bridges per closed shape (0: none), when `bridge_spacing` is 0.
    pub bridges: usize,
    /// One bridge every this far along each shape, mm (0: `bridges` per shape instead).
    pub bridge_spacing: f64,
    /// Uncut length of each bridge, mm.
    pub bridge_length: f64,
    /// Move bridges onto straight stretches, off corners and curves.
    pub bridge_avoid_corners: bool,
    pub step: f64,
    /// How the laser comes onto a cut from the waste beside it (Profile's lead, without the Z:
    /// the laser has no depth to ramp down).
    pub lead: crate::ops::Lead,
    /// How far the laser runs before it is on the cut, mm.
    pub lead_length: f64,
    /// A straight lead's angle to the cut, degrees.
    pub lead_angle_deg: f64,
    /// An arc lead's radius, mm.
    pub lead_radius: f64,
    /// Leave the cut the same way it came on.
    pub lead_out: bool,
    /// Run on past the start of the cut, mm, so the whole outline is cut through (Profile's).
    pub overcut: f64,
    /// This toolpath's power, percent (0: the tool's own).
    pub power_pct: f64,
    /// This toolpath's feed, mm/min (0: the tool's own).
    pub feed: f64,
    /// Lines filling each shape's inside.
    pub fill: LaserFill,
    /// The fill's lines this far apart, mm.
    pub fill_spacing: f64,
    /// The fill's lines at this angle from X, degrees.
    pub fill_angle_deg: f64,
    /// The fill alone, the outline not cut.
    pub fill_only: bool,
    /// The head runs on this far, the laser off, before and after each fill line, mm.
    pub overscan: f64,
    /// How many times the whole toolpath is gone over.
    pub repeats: u32,
    /// Where each closed cut starts: where its outline does, or nearest a corner or the middle of a
    /// side of its box, so a square cut-out's lead starts along an edge, where it has room. Nearest
    /// the tool and places picked are the router's alone.
    pub start_at: crate::ops::StartAt,
}

/// Lines filling a Laser Profile's shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaserFill {
    #[default]
    None,
    /// Parallel lines at the fill angle.
    Hatch,
    /// Those lines and a second set a quarter turn on.
    CrossHatch,
}

impl Default for LaserParams {
    /// The defaults.
    fn default() -> Self {
        LaserParams {
            tool: laser_tool(),
            side: crate::ops::Side::Outside,
            allowance: 0.0,
            order: PassOrder::EachPass,
            bridges: 0,
            bridge_spacing: 0.0,
            bridge_length: 0.5,
            bridge_avoid_corners: true,
            step: 0.15,
            lead: crate::ops::Lead::None,
            lead_length: 5.0,
            lead_angle_deg: 45.0,
            lead_radius: 3.0,
            lead_out: false,
            overcut: 0.0,
            power_pct: 0.0,
            feed: 0.0,
            fill: LaserFill::None,
            fill_spacing: 0.1,
            fill_angle_deg: 0.0,
            fill_only: false,
            overscan: 0.0,
            repeats: 1,
            start_at: crate::ops::StartAt::Outline,
        }
    }
}

/// A laser with the values a new Laser Profile form starts from: a 10 W diode cutting 3 mm
/// plywood slowly, which is a starting point only.
pub fn laser_tool() -> Tool {
    Tool { kind: ToolKind::Laser, diameter: 0.1, feed: 300.0, power_pct: 100.0, passes: 2, flutes: 1, ..Tool::default() }
}

/// How a laser picture's dark parts are burned darker than its light ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PictureShading {
    /// The power follows the shade.
    #[default]
    Grayscale,
    /// Dots at one power, scattered, the closer the darker.
    Dots,
    /// Dots at one power in a regular pattern.
    Pattern,
}

/// Laser picture: a canvas's picture burned line by line.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct LaserPictureParams {
    pub tool: Tool,
    #[serde(flatten)]
    pub place: crate::image::ImagePlace,
    /// Between lines, and the size of a dot along them, mm.
    pub line_spacing: f64,
    /// The lines' angle from X, degrees.
    pub line_angle_deg: f64,
    pub shading: PictureShading,
    /// This toolpath's power, percent (0: the tool's own): black's, and every dot's.
    pub power_pct: f64,
    /// The power of the lightest shade that burns, percent, with [`PictureShading::Grayscale`].
    pub min_power_pct: f64,
    /// This toolpath's feed, mm/min (0: the tool's own).
    pub feed: f64,
    /// How far the head runs on, the laser off, before and after each stretch, mm.
    pub overscan: f64,
    /// Every other line is burned running back.
    pub both_ways: bool,
    /// Long runs of white are crossed at full speed.
    pub skip_white: bool,
}

impl Default for LaserPictureParams {
    fn default() -> Self {
        LaserPictureParams {
            tool: laser_tool(),
            place: crate::image::ImagePlace::default(),
            line_spacing: 0.1,
            line_angle_deg: 0.0,
            shading: PictureShading::Grayscale,
            power_pct: 0.0,
            min_power_pct: 0.0,
            feed: 0.0,
            overscan: 2.0,
            both_ways: true,
            skip_white: true,
        }
    }
}

impl LaserPictureParams {
    /// The tool as this toolpath burns with it: its own power and feed where it has them, and once
    /// over, however many passes the tool takes to cut.
    pub(crate) fn burning_tool(&self) -> Tool {
        let mut tool = Tool { passes: 1, ..self.tool.clone() };
        if self.power_pct > 0.0 {
            tool.power_pct = self.power_pct;
        }
        if self.feed > 0.0 {
            tool.feed = self.feed;
        }
        tool
    }
}

/// The laser's output settings (Machine Setup › Laser). Written for the xTool D1 Pro; any GRBL-
/// family controller - GRBL, grblHAL, FluidNC - in laser mode ($32=1) reads the same, and only that
/// family: Ruida DSP, Trocen, galvo and vendor protocols are out of scope
/// (`docs/design/routing-laser-scope.md`).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct LaserSetup {
    /// The S value for full power (GRBL's $30; 1000 on the D1 Pro).
    pub s_max: f64,
    /// M4, power following speed so corners don't burn, rather than M3's constant power.
    pub dynamic_power: bool,
    /// Start with M17 (motors on), which the D1 Pro needs when it runs a file offline.
    pub enable_steppers: bool,
    /// Write M8/M9 round toolpaths with air assist on.
    pub air_assist_codes: bool,
    /// Go back to X0 Y0 at the end.
    pub return_home: bool,
}

impl Default for LaserSetup {
    /// The defaults.
    fn default() -> Self {
        LaserSetup { s_max: 1000.0, dynamic_power: true, enable_steppers: true, air_assist_codes: false, return_home: true }
    }
}

impl LaserSetup {
    /// Whether the settings can be written, or why not.
    pub fn check(&self) -> Result<(), String> {
        if !(self.s_max >= 1.0 && self.s_max <= 100_000.0) {
            return Err("the laser's full-power S must be 1 to 100000".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp, clippy::panic)]
    use super::*;

    #[test]
    fn the_defaults_are_upstreams() {
        let p = LaserParams::default();
        assert_eq!(p.tool, laser_tool());
        assert_eq!(p.side, crate::ops::Side::Outside);
        assert_eq!(p.allowance, 0.0);
        assert_eq!(p.order, PassOrder::EachPass);
        assert_eq!(p.bridges, 0);
        assert_eq!(p.bridge_spacing, 0.0);
        assert_eq!(p.bridge_length, 0.5);
        assert!(p.bridge_avoid_corners);
        assert_eq!(p.step, 0.15);
        // The lead, overcut and toolpath overrides start at nothing: a toolpath that sets none
        // exports exactly as before.
        assert_eq!(p.lead, crate::ops::Lead::None);
        assert_eq!(p.lead_length, 5.0);
        assert_eq!(p.lead_angle_deg, 45.0);
        assert_eq!(p.lead_radius, 3.0);
        assert!(!p.lead_out);
        assert_eq!(p.overcut, 0.0);
        assert_eq!(p.power_pct, 0.0);
        assert_eq!(p.feed, 0.0);
        let t = laser_tool();
        assert!(t.is_laser());
        assert_eq!((t.diameter, t.feed, t.power_pct, t.passes, t.flutes), (0.1, 300.0, 100.0, 2, 1));

        let ls = LaserSetup::default();
        assert_eq!(ls.s_max, 1000.0);
        assert!(ls.dynamic_power && ls.enable_steppers && ls.return_home);
        assert!(!ls.air_assist_codes, "M8 changes the power on some D1 Pro firmware: off by default");
        assert!(ls.check().is_ok());
        assert_eq!(LaserSetup { s_max: 0.5, ..ls }.check().unwrap_err(), "the laser's full-power S must be 1 to 100000");
        assert!(LaserSetup { s_max: 100_001.0, ..ls }.check().is_err());
    }
}
