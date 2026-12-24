//! Drilling with a head of several spindles that go down together, and what a machine says of its
//! own: how many, how far apart, which way they stand, and where the head is from the router's
//! spindle.

use cad_values::Vec2;
use serde::{Deserialize, Serialize};
use solidcore_toolpath::{BANK_SPINDLES, BankDir, DrillBankSpec, DrillSpec, MAX_BANK_SPACING};

use crate::ops::{CutOrder, DrillParams};
use crate::tool::fmt_num;
use crate::{RoutingError, Tool, err};

/// How far a head may be from the router's spindle, mm.
const MAX_HEAD_OFFSET: f64 = 10_000.0;

/// Which way the other spindles stand from the first, as the machine sees them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadDirection {
    #[default]
    XPlus,
    XMinus,
    YPlus,
    YMinus,
}

impl HeadDirection {
    /// As a person reads it.
    fn words(self) -> &'static str {
        match self {
            HeadDirection::XPlus => "X+",
            HeadDirection::XMinus => "X-",
            HeadDirection::YPlus => "Y+",
            HeadDirection::YMinus => "Y-",
        }
    }
}

/// A head of evenly spaced spindles.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct DrillHead {
    pub spindles: u32,
    /// From one spindle to the next, mm.
    pub spacing: f64,
    /// Which way the others stand from the first.
    pub direction: HeadDirection,
}

impl Default for DrillHead {
    /// The 32 mm system's spacing.
    fn default() -> Self {
        DrillHead { spindles: 5, spacing: 32.0, direction: HeadDirection::default() }
    }
}

impl DrillHead {
    /// The head a toolpath was computed for; none for the router's own spindle.
    pub(crate) fn of(t: &solidcore_toolpath::Toolpath) -> Option<DrillHead> {
        let second = t.also_at.first()?;
        let (direction, spacing) = match (second.x, second.y) {
            (x, y) if x.abs() >= y.abs() => (if x > 0.0 { HeadDirection::XPlus } else { HeadDirection::XMinus }, x.abs()),
            (_, y) => (if y > 0.0 { HeadDirection::YPlus } else { HeadDirection::YMinus }, y.abs()),
        };
        Some(DrillHead { spindles: u32::try_from(t.also_at.len() + 1).ok()?, spacing, direction })
    }

    /// Whether `other` puts its drills in the same places.
    fn same(&self, other: &DrillHead) -> bool {
        self.spindles == other.spindles && self.direction == other.direction && (self.spacing - other.spacing).abs() < 1e-6
    }

    /// The head in a few words.
    fn words(&self) -> String {
        format!("{} spindles {} mm apart towards {}", self.spindles, fmt_num(self.spacing), self.direction.words())
    }
}

/// The drill head of a machine.
#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct MachineHead {
    #[serde(flatten)]
    pub head: DrillHead,
    /// Where the first spindle is from the router's own, mm.
    pub offset_x: f64,
    pub offset_y: f64,
}

impl MachineHead {
    pub(crate) fn check(&self) -> Result<(), RoutingError> {
        let DrillHead { spindles, spacing, .. } = self.head;
        if !BANK_SPINDLES.contains(&spindles) {
            return err(format!("the drill head has {} to {} spindles", BANK_SPINDLES.start(), BANK_SPINDLES.end()));
        }
        if !(spacing > 0.0 && spacing <= MAX_BANK_SPACING) {
            return err(format!("the drill head's spacing must be above 0 and at most {MAX_BANK_SPACING} mm"));
        }
        if !(self.offset_x.abs() <= MAX_HEAD_OFFSET && self.offset_y.abs() <= MAX_HEAD_OFFSET) {
            return err(format!("the drill head is at most {MAX_HEAD_OFFSET} mm from the spindle"));
        }
        Ok(())
    }

    /// Where the first spindle is from the router's.
    pub(crate) fn offset(&self) -> Vec2 {
        Vec2::new(self.offset_x, self.offset_y)
    }

    /// Why a toolpath made for `head` can't be drilled by this one.
    pub(crate) fn cannot_drill(&self, head: &DrillHead) -> Option<String> {
        (!self.head.same(head)).then(|| format!("it is for a head of {}, and the machine's has {}", head.words(), self.head.words()))
    }

    /// What a file drilled by the head says of its X and Y.
    pub(crate) fn said(&self) -> String {
        let place = if self.offset_x.abs().max(self.offset_y.abs()) > 1e-9 {
            format!("the router spindle's, with the first drill X{} Y{} from it", fmt_num(self.offset_x), fmt_num(self.offset_y))
        } else {
            "the first drill's".to_string()
        };
        format!("the drill head has {}: X and Y are {place}. Set Z zero with the head's drills", self.head.words())
    }
}

/// Drilling rows of circles with a drill head, every spindle in a hole at each plunge.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct DrillBankParams {
    pub tool: Tool,
    /// The head it is made for: its machine's when it was made.
    #[serde(flatten)]
    pub head: DrillHead,
    pub depth: f64,
    /// Depth of each peck, mm (0: drill in one go).
    pub peck: f64,
    /// After each peck: true lifts clear of the holes, false lifts `retract_gap`.
    pub full_retract: bool,
    /// The short retract's lift, and the gap above the last peck, mm.
    pub retract_gap: f64,
    /// Pause at the bottom, seconds.
    pub dwell_s: f64,
    /// Pause after every peck as well.
    pub dwell_each_peck: bool,
    /// How far below the material's top the cut starts, mm.
    pub start_depth: f64,
    /// The order of the plunges.
    pub order: CutOrder,
}

impl Default for DrillBankParams {
    /// Drilling's own, with a shelf pin's 5 mm drills.
    fn default() -> Self {
        let d = DrillParams::default();
        DrillBankParams {
            tool: Tool { diameter: 5.0, ..d.tool },
            head: DrillHead::default(),
            depth: d.depth,
            peck: d.peck,
            full_retract: d.full_retract,
            retract_gap: d.retract_gap,
            dwell_s: d.dwell_s,
            dwell_each_peck: d.dwell_each_peck,
            start_depth: d.start_depth,
            order: d.order,
        }
    }
}

impl DrillBankParams {
    /// How each spindle drills.
    pub(crate) fn drilling(&self) -> DrillParams {
        DrillParams {
            tool: self.tool.clone(),
            depth: self.depth,
            peck: self.peck,
            full_retract: self.full_retract,
            retract_gap: self.retract_gap,
            dwell_s: self.dwell_s,
            dwell_each_peck: self.dwell_each_peck,
            min_diameter: 0.0,
            max_diameter: 0.0,
            start_depth: self.start_depth,
            order: self.order,
        }
    }

    /// The operation's spec, over Drilling's.
    pub(crate) fn spec(&self, drill: DrillSpec) -> DrillBankSpec {
        DrillBankSpec {
            drill,
            spindles: self.head.spindles,
            spacing: self.head.spacing,
            direction: match self.head.direction {
                HeadDirection::XPlus => BankDir::XPlus,
                HeadDirection::XMinus => BankDir::XMinus,
                HeadDirection::YPlus => BankDir::YPlus,
                HeadDirection::YMinus => BankDir::YMinus,
            },
        }
    }
}
