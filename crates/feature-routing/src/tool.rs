//! The tools a design carries: the cutter's kind and shape, its cutting data (feeds, speed,
//! step-over, flutes), and the limits [`Tool::validate`] enforces.

use crate::{RoutingError, err};
use cad_geom::det;
use serde::{Deserialize, Serialize};

/// The finest and the widest step-over a tool takes, fractions of its diameter: what
/// [`Tool::validate`] allows, which every toolpath with a cutter runs (3D finishing too), so a
/// tool cannot be given one its toolpaths refuse.
pub const MIN_STEPOVER: f64 = 0.05;
pub const MAX_STEPOVER: f64 = 0.95;

/// The kinds of cutter a toolpath can run with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    EndMill,
    BallNose,
    /// An end mill with rounded corners (`corner_radius`).
    BullNose,
    /// A conical cutter with a ball tip (`tip_radius`, `angle_deg` the included taper angle).
    TaperedBallNose,
    VBit,
    Drill,
    ThreadMill,
    /// A laser: `diameter` is its kerf; it cuts with `power_pct` in `passes` at `feed`.
    Laser,
    /// A keyhole bit: a head of `diameter` and `flute_length` tall on a narrower neck
    /// (`neck_diameter`), which undercuts a slot for a screw head to hang in.
    Keyhole,
    /// A drag knife: a blade that swivels freely, its tip trailing the holder's axis by
    /// `blade_offset`; `diameter` is the holder's. It cuts with the spindle off.
    DragKnife,
}

/// A cutter and the speeds it runs at.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Tool {
    pub kind: ToolKind,
    /// Cutting diameter, mm (for a V-bit: its widest diameter, informational).
    pub diameter: f64,
    /// V-bit included angle, degrees.
    pub angle_deg: f64,
    /// V-bit flat tip diameter, mm (0 = pointed).
    pub tip_diameter: f64,
    /// Feed, mm/min.
    pub feed: f64,
    /// Plunge feed, mm/min.
    pub plunge_feed: f64,
    /// Spindle speed, rpm (written as M3 S...).
    pub rpm: f64,
    /// Deepest cut per pass, mm.
    pub pass_depth: f64,
    /// Step-over as a fraction of the diameter; a tapered ball nose's, of its ball tip's
    /// diameter (`stepover_width`).
    pub stepover: f64,
    /// Number of cutting flutes (for chip load).
    pub flutes: u32,
    /// Cutting length, mm (0: not known). Cuts deeper than this are flagged.
    pub flute_length: f64,
    /// Bull nose: corner radius, mm.
    pub corner_radius: f64,
    /// Tapered ball nose: radius of the ball tip, mm.
    pub tip_radius: f64,
    /// Keyhole bit: the neck's diameter above the head, mm.
    #[serde(skip_serializing_if = "is_zero")]
    pub neck_diameter: f64,
    /// Drag knife: how far the blade's tip trails the holder's axis, mm.
    #[serde(skip_serializing_if = "is_zero")]
    pub blade_offset: f64,
    /// The machine's tool number, from the tool library (None: numbered in running order).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// The tool library entry it came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library_name: Option<String>,
    /// The design tool's hidden id: what the toolpath follows the tool by, so a renamed tool keeps
    /// its toolpaths. `None` (older toolpaths): found by `library_name`, else its number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_id: Option<String>,
    /// The material whose cutting data its feeds and speed are, when it came from the Tool
    /// Database: a G-code export for another material takes that material's instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// That material's hidden id in the material database, when known: a renamed material is still
    /// the one the feeds were for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_id: Option<String>,
    /// The machine those feeds are for, by name, when known: a job moved to another machine takes
    /// that machine's. `None` (older toolpaths): any machine's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// That machine's hidden id, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// Laser: power, % of full.
    #[serde(skip_serializing_if = "is_zero")]
    pub power_pct: f64,
    /// Laser: times round each shape (0 reads as 1).
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub passes: u32,
    /// Laser: air assist on while it cuts.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub air_assist: bool,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}
fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

impl Default for Tool {
    fn default() -> Self {
        Tool {
            kind: ToolKind::EndMill,
            diameter: 3.175,
            angle_deg: 90.0,
            tip_diameter: 0.0,
            feed: 1000.0,
            plunge_feed: 300.0,
            rpm: 18000.0,
            pass_depth: 1.5,
            stepover: 0.4,
            flutes: 2,
            flute_length: 0.0,
            corner_radius: 0.0,
            tip_radius: 0.0,
            neck_diameter: 0.0,
            blade_offset: 0.0,
            number: None,
            library_name: None,
            tool_id: None,
            material: None,
            material_id: None,
            machine: None,
            machine_id: None,
            power_pct: 0.0,
            passes: 0,
            air_assist: false,
        }
    }
}

impl Tool {
    pub fn is_laser(&self) -> bool {
        self.kind == ToolKind::Laser
    }
    /// Laser: how many times round each shape (0 reads as 1).
    pub fn laser_passes(&self) -> u32 {
        self.passes.max(1)
    }
    pub fn radius(&self) -> f64 {
        self.diameter / 2.0
    }
    /// The width `stepover` is a fraction of, mm: a tapered ball nose's ball tip (its cutting
    /// diameter is the far wider taper end), otherwise the diameter.
    pub fn stepover_base(&self) -> f64 {
        if self.kind == ToolKind::TaperedBallNose && self.tip_radius > 0.0 { 2.0 * self.tip_radius } else { self.diameter }
    }
    /// Step-over, mm.
    pub fn stepover_width(&self) -> f64 {
        self.stepover * self.stepover_base()
    }
    pub fn tan_half(&self) -> f64 {
        det::tan(self.angle_deg.to_radians() / 2.0)
    }
    /// Chip load, mm per tooth: feed / (rpm x flutes). None without speeds or flutes.
    pub fn chip_load(&self) -> Option<f64> {
        (self.rpm > 0.0 && self.flutes > 0).then(|| self.feed / (self.rpm * self.flutes as f64))
    }
    /// The deepest cut the tool can make: its flute length, and for a V-bit with a known diameter
    /// the depth at which it is full width. None when neither is known.
    pub fn max_cut_depth(&self) -> Option<f64> {
        // A keyhole bit's head is meant to go below the surface: its reach is the neck's length,
        // which the tool doesn't hold.
        if self.kind == ToolKind::Keyhole {
            return None;
        }
        let mut m = if self.flute_length > 0.0 { Some(self.flute_length) } else { None };
        if self.kind == ToolKind::VBit && self.diameter > self.tip_diameter && self.tan_half() > 0.0 {
            let full = (self.diameter - self.tip_diameter) / (2.0 * self.tan_half());
            m = Some(m.map_or(full, |x: f64| x.min(full)));
        }
        m
    }
    /// A keyhole bit's head height (its cutting length); 0 for any other tool, whose cutting length
    /// is not part of its shape.
    pub fn keyhole_head(&self) -> f64 {
        if self.kind == ToolKind::Keyhole { self.flute_length } else { 0.0 }
    }
    /// A name that tells tools apart in the job ("6.35 mm end mill").
    pub fn name(&self) -> String {
        if let Some(n) = &self.library_name {
            return n.clone();
        }
        match self.kind {
            ToolKind::BullNose => format!("{} mm bull nose (r{})", fmt_num(self.diameter), fmt_num(self.corner_radius)),
            ToolKind::TaperedBallNose => format!("{}deg tapered ball nose (r{} tip)", fmt_num(self.angle_deg), fmt_num(self.tip_radius)),
            ToolKind::EndMill => format!("{} mm end mill", fmt_num(self.diameter)),
            ToolKind::BallNose => format!("{} mm ball nose", fmt_num(self.diameter)),
            ToolKind::Drill => format!("{} mm drill", fmt_num(self.diameter)),
            ToolKind::ThreadMill => format!("{} mm thread mill", fmt_num(self.diameter)),
            ToolKind::Laser => format!("laser ({} mm kerf)", fmt_num(self.diameter)),
            ToolKind::Keyhole => format!("{} mm keyhole bit", fmt_num(self.diameter)),
            ToolKind::DragKnife => format!("drag knife ({} mm offset)", fmt_num(self.blade_offset)),
            ToolKind::VBit if self.tip_diameter > 0.0 => {
                format!("{}deg V-bit ({} mm flat tip)", fmt_num(self.angle_deg), fmt_num(self.tip_diameter))
            }
            ToolKind::VBit => format!("{}deg V-bit", fmt_num(self.angle_deg)),
        }
    }
    /// Whether this and `other` are one cutter in the spindle, so no tool change is needed between
    /// them: the same tool (by its hidden id where both have one, else by name) with the same
    /// cutting shape. A toolpath keeps its own copy of its tool, so a name can be another tool's by
    /// now, and one tool's shape can have been changed between two toolpaths.
    pub fn same_cutter(&self, other: &Tool) -> bool {
        let same_tool = match (&self.tool_id, &other.tool_id) {
            (Some(a), Some(b)) => a == b,
            _ => self.name() == other.name(),
        };
        same_tool && self.same_shape(other)
    }
    /// Whether this and `other` cut the same shape: one kind of tool, of the same sizes.
    pub fn same_shape(&self, other: &Tool) -> bool {
        let shape = |t: &Tool| {
            [t.diameter, t.angle_deg, t.tip_diameter, t.corner_radius, t.tip_radius, t.neck_diameter, t.keyhole_head(), t.blade_offset]
                .map(f64::to_bits)
        };
        self.kind == other.kind && shape(self) == shape(other)
    }
    /// The limits every operation reads. Infinity is refused too. Two checks are only here, as no
    /// solidcore spec carries the value: the spindle speed (the program's `S` word; 0 stays
    /// allowed) and the V-bit's flat tip diameter (matching `VBitSpec::validate`'s).
    pub fn validate(&self, what: &str) -> Result<(), RoutingError> {
        let bad = |m: &str| err(format!("{what}: {m}"));
        if self.kind == ToolKind::Laser {
            if !(self.diameter >= 0.0 && self.diameter < 5.0) {
                return bad("the kerf must be 0 to 5 mm");
            }
            if !(self.power_pct > 0.0 && self.power_pct <= 100.0) {
                return bad("laser power must be above 0 and at most 100%");
            }
            if !(self.feed > 0.0 && self.feed.is_finite()) {
                return bad("the laser's speed must be positive");
            }
            if self.passes > 100 {
                return bad("at most 100 passes");
            }
            return Ok(());
        }
        if !(self.diameter > 0.0 && self.diameter.is_finite()) && self.kind != ToolKind::VBit {
            return bad("tool diameter must be positive");
        }
        if self.kind == ToolKind::VBit && !(1.0..179.0).contains(&self.angle_deg) {
            return bad("V-bit angle must be between 1 and 179 degrees");
        }
        // The crate's own, matching `VBitSpec::validate`'s: a negative tip put the tool centre
        // inside the part.
        if self.kind == ToolKind::VBit && !(self.tip_diameter >= 0.0 && self.tip_diameter.is_finite()) {
            return bad("the V-bit's flat tip diameter must not be negative");
        }
        if self.kind == ToolKind::BullNose && !(self.corner_radius >= 0.0 && self.corner_radius <= self.radius()) {
            return bad("the corner radius must be between 0 and the tool's radius");
        }
        if self.kind == ToolKind::TaperedBallNose && !(self.tip_radius > 0.0 && self.tip_radius.is_finite() && (0.1..90.0).contains(&self.angle_deg))
        {
            return bad("a tapered ball nose needs a tip radius above 0 and a taper angle between 0.1 and 90 degrees");
        }
        if self.kind == ToolKind::Keyhole
            && !(self.neck_diameter > 0.0 && self.neck_diameter < self.diameter && self.flute_length > 0.0 && self.flute_length.is_finite())
        {
            return bad("a keyhole bit needs a neck narrower than its head, and the head's height (its cutting length)");
        }
        if self.kind == ToolKind::DragKnife && !(self.blade_offset > 0.0 && self.blade_offset.is_finite()) {
            return bad("a drag knife needs its blade offset: how far the blade's tip trails the holder's axis, above 0");
        }
        if !(self.feed > 0.0 && self.feed.is_finite() && self.plunge_feed > 0.0 && self.plunge_feed.is_finite()) {
            return bad("feeds must be positive");
        }
        // The crate's own: the speed reaches the program's `S` word, and no solidcore spec carries
        // it, so nothing downstream refuses it either. 0 stays allowed; the laser branch above
        // returns before this, so a spindle-less toolpath is unaffected.
        if !(self.rpm >= 0.0 && self.rpm.is_finite()) {
            return bad("the spindle speed must be 0 or above");
        }
        if !(self.pass_depth > 0.0 && self.pass_depth.is_finite()) {
            return bad("pass depth must be positive");
        }
        if !(MIN_STEPOVER..=MAX_STEPOVER).contains(&self.stepover) {
            return bad("step-over must be between 0.05 and 0.95 of the tool diameter");
        }
        Ok(())
    }
}

pub(crate) fn fmt_num(x: f64) -> String {
    let s = format!("{x:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn tool_defaults_are_upstreams() {
        let t = Tool::default();
        assert_eq!(t.kind, ToolKind::EndMill);
        assert_eq!(t.diameter, 3.175);
        assert_eq!(t.angle_deg, 90.0);
        assert_eq!(t.tip_diameter, 0.0);
        assert_eq!(t.feed, 1000.0);
        assert_eq!(t.plunge_feed, 300.0);
        assert_eq!(t.rpm, 18000.0);
        assert_eq!(t.pass_depth, 1.5);
        assert_eq!(t.stepover, 0.4);
        assert_eq!(t.flutes, 2);
        assert_eq!(t.flute_length, 0.0);
        assert_eq!(t.corner_radius, 0.0);
        assert_eq!(t.tip_radius, 0.0);
        assert!(t.number.is_none() && t.library_name.is_none() && t.material.is_none());
        assert_eq!((t.power_pct, t.passes, t.air_assist), (0.0, 0, false));
        // The five quantities the maths reads (solidcore-toolpath's `ToolSpec::default`), at the
        // same values: the conversion hands these over unchanged.
        assert_eq!(t.stepover_width(), 0.4 * 3.175);
    }

    #[test]
    fn geometry_quantities() {
        let t = Tool::default();
        assert_eq!(t.radius(), 3.175 / 2.0);
        assert_eq!(t.stepover_base(), 3.175, "not a tapered ball nose: the diameter");
        // A tapered ball nose's step-over is of its ball tip's diameter.
        let taper = Tool { kind: ToolKind::TaperedBallNose, diameter: 6.0, tip_radius: 0.5, stepover: 0.2, ..Tool::default() };
        assert_eq!(taper.stepover_base(), 1.0);
        assert_eq!(taper.stepover_width(), 0.2);
        // tan(90/2) = tan(45 deg) = 1; tan(60/2) = tan(30 deg).
        assert!((t.tan_half() - 1.0).abs() < 1e-12);
        let v = Tool { kind: ToolKind::VBit, angle_deg: 60.0, ..Tool::default() };
        assert!((v.tan_half() - det::tan(30.0_f64.to_radians())).abs() < 1e-12);
    }

    #[test]
    fn chip_load_and_max_cut_depth() {
        let t = Tool::default();
        assert!((t.chip_load().unwrap() - 1000.0 / (18000.0 * 2.0)).abs() < 1e-12);
        assert_eq!(Tool { rpm: 0.0, ..t.clone() }.chip_load(), None);
        assert_eq!(Tool { flutes: 0, ..t.clone() }.chip_load(), None);
        // An end mill: its flute length, when known.
        assert_eq!(Tool { flute_length: 5.0, ..t.clone() }.max_cut_depth(), Some(5.0));
        assert_eq!(t.max_cut_depth(), None, "no flute length, not a V-bit");
        // A V-bit: the depth at which it is full width, or the shorter of the two.
        let v = Tool { kind: ToolKind::VBit, angle_deg: 60.0, diameter: 25.4, tip_diameter: 0.0, ..t.clone() };
        let full = 25.4 / (2.0 * v.tan_half());
        assert!((full - 21.997).abs() < 0.01, "{full}");
        assert_eq!(v.max_cut_depth(), Some(full));
        assert_eq!(Tool { flute_length: 10.0, ..v }.max_cut_depth(), Some(10.0), "the shorter of the two");
        // A V-bit no wider than its tip: no full-width depth.
        assert_eq!(Tool { kind: ToolKind::VBit, diameter: 0.2, tip_diameter: 0.2, ..t }.max_cut_depth(), None);
    }

    #[test]
    fn names_tell_tools_apart() {
        assert_eq!(Tool::default().name(), "3.175 mm end mill");
        assert_eq!(Tool { kind: ToolKind::BallNose, diameter: 6.35, ..Tool::default() }.name(), "6.35 mm ball nose");
        assert_eq!(Tool { kind: ToolKind::BullNose, diameter: 6.35, corner_radius: 1.0, ..Tool::default() }.name(), "6.35 mm bull nose (r1)");
        assert_eq!(
            Tool { kind: ToolKind::TaperedBallNose, angle_deg: 30.0, tip_radius: 0.5, ..Tool::default() }.name(),
            "30deg tapered ball nose (r0.5 tip)"
        );
        assert_eq!(Tool { kind: ToolKind::Drill, diameter: 3.0, ..Tool::default() }.name(), "3 mm drill");
        assert_eq!(Tool { kind: ToolKind::ThreadMill, diameter: 4.0, ..Tool::default() }.name(), "4 mm thread mill");
        assert_eq!(Tool { kind: ToolKind::Laser, diameter: 0.1, ..Tool::default() }.name(), "laser (0.1 mm kerf)");
        let v = Tool { kind: ToolKind::VBit, angle_deg: 60.0, ..Tool::default() };
        assert_eq!(v.name(), "60deg V-bit");
        assert_eq!(Tool { tip_diameter: 0.2, ..v }.name(), "60deg V-bit (0.2 mm flat tip)");
        assert_eq!(Tool { library_name: Some("6 mm upcut".into()), ..Tool::default() }.name(), "6 mm upcut", "the library's name wins");
    }

    #[test]
    fn validate_refuses_what_it_cannot_cut_with() {
        assert!(Tool::default().validate("profile").is_ok());
        let e = |t: Tool| t.validate("profile").unwrap_err().to_string();
        assert_eq!(e(Tool { diameter: 0.0, ..Tool::default() }), "profile: tool diameter must be positive");
        assert_eq!(e(Tool { diameter: f64::INFINITY, ..Tool::default() }), "profile: tool diameter must be positive");
        // A V-bit's diameter is informational: exempt.
        assert!(Tool { kind: ToolKind::VBit, diameter: 0.0, ..Tool::default() }.validate("profile").is_ok());
        assert_eq!(e(Tool { kind: ToolKind::VBit, angle_deg: 0.5, ..Tool::default() }), "profile: V-bit angle must be between 1 and 179 degrees");
        assert_eq!(e(Tool { kind: ToolKind::VBit, angle_deg: 180.0, ..Tool::default() }), "profile: V-bit angle must be between 1 and 179 degrees");
        assert!(Tool { kind: ToolKind::VBit, angle_deg: 1.0, ..Tool::default() }.validate("profile").is_ok());
        assert!(Tool { kind: ToolKind::VBit, angle_deg: 178.5, ..Tool::default() }.validate("profile").is_ok());
        assert_eq!(e(Tool { kind: ToolKind::VBit, angle_deg: 179.0, ..Tool::default() }), "profile: V-bit angle must be between 1 and 179 degrees");
        assert_eq!(
            e(Tool { kind: ToolKind::BullNose, diameter: 4.0, corner_radius: 2.5, ..Tool::default() }),
            "profile: the corner radius must be between 0 and the tool's radius"
        );
        assert!(Tool { kind: ToolKind::BullNose, diameter: 4.0, corner_radius: 2.0, ..Tool::default() }.validate("profile").is_ok());
        assert_eq!(
            e(Tool { kind: ToolKind::TaperedBallNose, tip_radius: 0.0, angle_deg: 30.0, ..Tool::default() }),
            "profile: a tapered ball nose needs a tip radius above 0 and a taper angle between 0.1 and 90 degrees"
        );
        assert_eq!(
            e(Tool { kind: ToolKind::TaperedBallNose, tip_radius: 0.5, angle_deg: 91.0, ..Tool::default() }),
            "profile: a tapered ball nose needs a tip radius above 0 and a taper angle between 0.1 and 90 degrees"
        );
        assert_eq!(e(Tool { feed: 0.0, ..Tool::default() }), "profile: feeds must be positive");
        assert_eq!(e(Tool { plunge_feed: f64::NAN, ..Tool::default() }), "profile: feeds must be positive");
        // The crate's own: the spindle speed reaches the program's S word, and no spec carries it.
        assert_eq!(e(Tool { rpm: -1.0, ..Tool::default() }), "profile: the spindle speed must be 0 or above");
        assert_eq!(e(Tool { rpm: f64::NAN, ..Tool::default() }), "profile: the spindle speed must be 0 or above");
        assert_eq!(e(Tool { rpm: f64::INFINITY, ..Tool::default() }), "profile: the spindle speed must be 0 or above");
        // 0 stays allowed, as the message says; a toolpath with no spindle is the laser's, and its
        // branch returns above before this check.
        assert!(Tool { rpm: 0.0, ..Tool::default() }.validate("profile").is_ok());
        assert!(
            Tool { kind: ToolKind::Laser, diameter: 0.1, power_pct: 80.0, feed: 1200.0, rpm: f64::NAN, ..Tool::default() }.validate("laser").is_ok()
        );
        // The V-bit's flat tip diameter, as `VBitSpec::validate`'s refuses it.
        assert_eq!(
            e(Tool { kind: ToolKind::VBit, tip_diameter: -1.0, ..Tool::default() }),
            "profile: the V-bit's flat tip diameter must not be negative"
        );
        assert_eq!(
            e(Tool { kind: ToolKind::VBit, tip_diameter: f64::NAN, ..Tool::default() }),
            "profile: the V-bit's flat tip diameter must not be negative"
        );
        assert!(Tool { kind: ToolKind::VBit, tip_diameter: 0.2, ..Tool::default() }.validate("profile").is_ok());
        assert_eq!(e(Tool { pass_depth: -1.0, ..Tool::default() }), "profile: pass depth must be positive");
        assert_eq!(e(Tool { stepover: 0.04, ..Tool::default() }), "profile: step-over must be between 0.05 and 0.95 of the tool diameter");
        assert_eq!(e(Tool { stepover: 0.96, ..Tool::default() }), "profile: step-over must be between 0.05 and 0.95 of the tool diameter");
        // The fraction's ends are inside.
        assert!(Tool { stepover: 0.05, ..Tool::default() }.validate("profile").is_ok());
        assert!(Tool { stepover: 0.95, ..Tool::default() }.validate("profile").is_ok());
    }

    #[test]
    fn a_laser_is_checked_by_its_own_rules() {
        let laser = || Tool { kind: ToolKind::Laser, diameter: 0.1, power_pct: 80.0, feed: 1200.0, passes: 2, ..Tool::default() };
        assert!(laser().validate("laser").is_ok());
        assert!(laser().is_laser());
        let e = |t: Tool| t.validate("laser").unwrap_err().to_string();
        assert_eq!(e(Tool { diameter: 6.0, ..laser() }), "laser: the kerf must be 0 to 5 mm");
        // A kerf of 0 (a traced line) is inside the half-open `0..5`.
        assert!(Tool { diameter: 0.0, ..laser() }.validate("laser").is_ok());
        assert_eq!(e(Tool { diameter: 5.0, ..laser() }), "laser: the kerf must be 0 to 5 mm");
        assert_eq!(e(Tool { power_pct: 0.0, ..laser() }), "laser: laser power must be above 0 and at most 100%");
        assert_eq!(e(Tool { power_pct: 100.5, ..laser() }), "laser: laser power must be above 0 and at most 100%");
        assert!(Tool { power_pct: 100.0, ..laser() }.validate("laser").is_ok());
        assert_eq!(e(Tool { feed: f64::INFINITY, ..laser() }), "laser: the laser's speed must be positive");
        assert_eq!(e(Tool { passes: 101, ..laser() }), "laser: at most 100 passes");
        assert!(Tool { passes: 100, ..laser() }.validate("laser").is_ok());
    }

    #[test]
    fn tools_round_trip_through_json() {
        let t = Tool { kind: ToolKind::VBit, angle_deg: 60.0, number: Some(3), library_name: Some("60deg 0.2 tip".into()), ..Tool::default() };
        let json = serde_json::to_string(&t).unwrap();
        let back: Tool = serde_json::from_str(&json).unwrap();
        assert_eq!(back, t);
        // The skipped fields stay out while empty, and a partial tool fills from the defaults.
        let partial: Tool = serde_json::from_str(r#"{"diameter":6}"#).unwrap();
        assert_eq!(partial.diameter, 6.0);
        assert_eq!(partial.kind, ToolKind::EndMill);
        assert_eq!(partial.feed, 1000.0);
        let bare = serde_json::to_string(&Tool::default()).unwrap();
        assert!(!bare.contains("number") && !bare.contains("power_pct") && !bare.contains("air_assist"));
    }
}
