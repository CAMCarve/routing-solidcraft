//! Turning a square blank round on a rotary axis, and what a machine says of its own.

use serde::{Deserialize, Serialize};
use solidcore_toolpath::{Pass, RoundingSpec, Turning};

use crate::checks::Check;
use crate::compute::tool_spec;
use crate::export::machine_name;
use crate::setup::{Dialect, JobSetup, Units, ZZero};
use crate::tool::fmt_num;
use crate::{Op, RoutingError, Setup, Tool, err};

/// How far the blank's height and thickness may differ and still be a square, mm.
const SQUARE_WITHIN: f64 = 0.5;
/// How far above the turning corners the tool must travel, mm.
const CLEAR_OF_CORNERS: f64 = 2.0;
/// The fastest an axis may be said to turn, degrees a minute.
const MAX_ROTARY_SPEED: f64 = 1_000_000.0;
/// How much of each end a new toolpath leaves square, mm.
const END_LEFT: f64 = 10.0;

/// The letter a program turns the axis by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RotaryWord {
    #[default]
    A,
    B,
}

impl RotaryWord {
    /// As a program writes it.
    pub fn letter(self) -> char {
        match self {
            RotaryWord::A => 'A',
            RotaryWord::B => 'B',
        }
    }
}

/// The rotary axis of a machine: it lies along X.
#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct MachineRotary {
    pub word: RotaryWord,
    /// The fastest it turns, degrees a minute. None: not known, so the tool's feed is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_speed: Option<f64>,
}

impl MachineRotary {
    pub(crate) fn check(&self) -> Result<(), RoutingError> {
        if self.max_speed.is_some_and(|v| !(v > 0.0 && v <= MAX_ROTARY_SPEED)) {
            return err(format!("the rotary axis's fastest speed must be above 0 and at most {MAX_ROTARY_SPEED} degrees a minute"));
        }
        Ok(())
    }
}

/// Turning the job's square blank round.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct RoundingParams {
    pub tool: Tool,
    /// The finished diameter, mm.
    pub diameter: f64,
    /// Where the stretch turned round starts, from the blank's lower X end, mm.
    pub start_x: f64,
    pub length: f64,
    /// Left on all round, mm.
    pub allowance: f64,
}

impl Default for RoundingParams {
    fn default() -> Self {
        RoundingParams { tool: Tool::default(), diameter: 40.0, start_x: END_LEFT, length: 100.0, allowance: 0.0 }
    }
}

impl RoundingParams {
    /// For a new toolpath: the largest that fits the job's blank, both ends left square.
    pub fn for_blank(job: Option<&JobSetup>) -> Self {
        let own = Self::default();
        let Some(job) = job.filter(|j| j.sheet().is_some()) else { return own };
        let (long, side) = (job.width, job.thickness.min(job.height));
        RoundingParams {
            diameter: if side > 0.0 { side } else { own.diameter },
            length: if long > 2.0 * END_LEFT { long - 2.0 * END_LEFT } else { own.length },
            ..own
        }
    }

    /// What can be told without the blank.
    pub(crate) fn check(&self) -> Result<(), RoutingError> {
        self.tool.validate("rounding")?;
        if !(self.allowance >= 0.0 && self.allowance <= 1_000.0) {
            return err("the allowance is between 0 and 1000 mm");
        }
        if !(self.start_x >= 0.0 && self.start_x.is_finite()) {
            return err("the stretch to round starts at the blank's end or inside it: 0 mm or more");
        }
        let side = self.diameter + 2.0 * self.allowance;
        self.spec([side, side], 0.0, 0.0).validate().map_err(|e| RoutingError(e.to_string()))
    }

    fn spec(&self, [across, thick]: [f64; 2], center_y: f64, left: f64) -> RoundingSpec {
        let from_x = left + self.start_x;
        RoundingSpec {
            tool: tool_spec(&self.tool),
            across,
            thick,
            center_y,
            from_x,
            to_x: from_x + self.length,
            diameter: self.diameter + 2.0 * self.allowance,
        }
    }

    /// The cut in the job's blank, which must be square.
    pub(crate) fn in_blank(&self, job: Option<&JobSetup>) -> Result<RoundingSpec, RoutingError> {
        let Some(job) = job.filter(|j| j.sheet().is_some()) else {
            return err("rounding cuts the job's material: set the blank's size in the Job Setup");
        };
        if job.double_sided() {
            return err("rounding turns the blank all the way round: make the Job Setup's job type single sided");
        }
        let (across, thick) = (job.height, job.thickness);
        if !((across - thick).abs() <= SQUARE_WITHIN) {
            return err(format!(
                "rounding needs a square blank: the material is {} mm in Y and {} mm thick. Correct the Job Setup",
                fmt_num(across),
                fmt_num(thick)
            ));
        }
        if self.start_x + self.length > job.width + 1e-6 {
            return err(format!("the stretch to round runs past the blank's end: the blank is {} mm long in X", fmt_num(job.width)));
        }
        Ok(self.spec([across, thick], job.y + across / 2.0, job.x))
    }
}

/// The most the blank's corners stand above Z 0 while one of `ops` turns it.
fn corners(ops: impl IntoIterator<Item = f64>) -> f64 {
    ops.into_iter().fold(0.0, f64::max)
}

/// The machine's rotary axis, when one of `ops` (each with its toolpath's name) turns the work.
/// Refused where the program would not do what the toolpath shows.
pub(crate) fn rotary_can_turn<'a>(ops: impl IntoIterator<Item = (&'a Op, &'a str)>, setup: &Setup) -> Result<(), RoutingError> {
    let turned: Vec<(f64, &str)> = ops.into_iter().filter_map(|(o, n)| Some((o.toolpath.turning.as_ref()?.above, n))).collect();
    let Some((_, toolpath)) = turned.first() else { return Ok(()) };
    let Some(m) = &setup.machine_entry else {
        return err(format!("{toolpath} turns the blank on a rotary axis: pick the machine that has one (Machine Setup), then export"));
    };
    if m.rotary.is_none() {
        let name = machine_name(setup, m);
        return err(format!("{toolpath} turns the blank on a rotary axis, but the machine {name} has none: set it in the machine"));
    }
    let post = setup.machine_or_default();
    if post.dialect == Dialect::Marlin {
        return err(format!("{toolpath} turns the blank on a rotary axis, which Marlin can't be told to do: pick another controller"));
    }
    if post.units == Units::Inch {
        return err(format!("{toolpath} turns the blank in degrees, which some controllers scale in an inch program: set the machine's units to mm"));
    }
    if setup.job.is_some_and(|j| j.z_zero == ZZero::Bed) {
        return err(format!("{toolpath} needs Z zero on the top of the square blank: set it in the Job Setup"));
    }
    let above = corners(turned.iter().map(|(above, _)| *above));
    if post.safe_z < above + CLEAR_OF_CORNERS {
        return err(format!(
            "{toolpath}: the blank's corners stand {above:.1} mm above its top as it turns, and the clearance height is {} mm. Set it to at least {:.1} mm (Machine Setup)",
            fmt_num(post.safe_z),
            ((above + CLEAR_OF_CORNERS) * 10.0).ceil() / 10.0
        ));
    }
    Ok(())
}

/// What a file that turns the work says of how to set it up.
pub(crate) fn said(ops: &[Op], word: RotaryWord) -> Option<String> {
    let turned: Vec<f64> = ops.iter().filter_map(|o| Some(o.toolpath.turning.as_ref()?.above)).collect();
    let above = corners(turned.iter().copied());
    let a = word.letter();
    (!turned.is_empty()).then(|| {
        format!(
            "the blank turns on the {a} axis: before the start a flat face is up at {a}0 and Z zero is on it. Its corners come {above:.1} mm above Z zero. The turning moves are in inverse time, G93"
        )
    })
}

/// What someone should know of a controller asked to turn the work.
pub(crate) fn check_rotary(ops: &[Op], setup: &Setup) -> Vec<Check> {
    let turns = ops.iter().any(|o| o.toolpath.turning.is_some());
    if !turns || setup.machine_or_default().dialect != Dialect::Grbl {
        return Vec::new();
    }
    vec![Check::note("GRBL itself has no rotary axis: the controller must be one with it, such as grblHAL or FluidNC, and read G93")]
}

/// One turned pass as lines of code, from the tool over its start at the safe height: lengths by
/// `u`, each cut timed in minutes.
pub(crate) fn turned_pass(turning: &Turning, i: usize, pass: &Pass, tool: &Tool, axis: MachineRotary, u: impl Fn(f64) -> f64) -> Vec<String> {
    let word = axis.word.letter();
    let mut out = Vec::new();
    let mut before = None;
    for (k, m) in pass.moves.iter().enumerate() {
        let q = m.to;
        let place = format!("X{:.4} Y{:.4} Z{:.4}", u(q.x), u(q.y), u(q.z));
        match before {
            Some(a) if !m.rapid => {
                if out.last().is_none_or(|l: &String| l.starts_with("G0")) {
                    out.push("G93".to_string());
                }
                let minutes = turning.minutes(i, k, [a, q], [tool.feed, tool.plunge_feed], axis.max_speed);
                let degrees = turning.degrees.get(i).and_then(|d| d.get(k)).copied().unwrap_or(0.0);
                out.push(format!("G1 {place} {word}{degrees:.3} F{:.4}", (1.0 / minutes).clamp(1e-4, 1e6)));
            }
            _ => out.push(format!("G0 {place}")),
        }
        before = Some(q);
    }
    out.push("G94".to_string());
    out
}

/// How far a tool must reach down beside the work for the cut's deepest: from the turning corners.
pub(crate) fn above(op: &Op) -> f64 {
    op.toolpath.turning.as_ref().map_or(0.0, |t| t.above)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::compute::{Geometry, compute};
    use crate::setup::{JobType, MachineSetup, Side};
    use crate::{Copies, Kind, Machine, Split, ToolKind, check_tools, export_files};

    /// A 120 x 50 x 50 mm blank rounded to 40 mm from X 10 to X 110 with a 10 mm end mill: four
    /// levels from corners 35.355 mm out, 23 turns along each.
    fn params() -> RoundingParams {
        let tool = Tool { diameter: 10.0, pass_depth: 5.0, stepover: 0.4, feed: 1000.0, plunge_feed: 500.0, ..Tool::default() };
        RoundingParams { tool, diameter: 40.0, start_x: 10.0, length: 100.0, allowance: 0.0 }
    }
    fn job() -> JobSetup {
        JobSetup { width: 120.0, height: 50.0, thickness: 50.0, fit_to_part: Some(false), ..JobSetup::default() }
    }
    fn setup() -> Setup {
        let rotary = Some(MachineRotary::default());
        let machine = Machine { spindle: true, rotary, ..Machine::default() };
        Setup {
            job: Some(job()),
            machine: Some(MachineSetup { safe_z: 15.0, ..MachineSetup::default() }),
            machine_name: Some("Shop".into()),
            machine_entry: Some(machine),
            ..Setup::default()
        }
    }
    fn op(p: RoundingParams, job: &JobSetup) -> Result<Op, RoutingError> {
        Ok(compute(&Kind::Rounding(p), "Round", &Geometry::Blank(Some(job)))?.remove(0))
    }
    fn program(setup: &Setup) -> Result<String, RoutingError> {
        let ops = vec![("Round".to_string(), op(params(), &job()).unwrap(), Side::One)];
        Ok(export_files(ops, setup, Split::Job, "Job", false)?.0.remove(0).gcode)
    }

    /// The first turn in place takes 2 pi 35.355 / 1000 minutes: F is one over that, 4.5016. Each
    /// level starts and ends at A0, turned 26 times.
    #[test]
    fn the_program_turns_the_blank_in_inverse_time() {
        let g = program(&setup()).unwrap();
        assert!(g.contains("A720.000 F4.5016"), "{g}");
        assert_eq!([g.matches("G93\n").count(), g.matches("G94\n").count(), g.matches("G92 A0\n").count()], [4, 4, 4], "{g}");
        assert_eq!(g.matches(&format!("A{}.000 ", 26 * 360)).count(), 4, "{g}");
        let turned: Vec<f64> =
            g.lines().filter(|l| l.starts_with("G1")).map(|l| l.split(" A").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap()).collect();
        assert_eq!(turned.len(), 4 * 26);
        assert!(turned.iter().all(|a| *a <= 26.0 * 360.0), "no angle grows past one level's turns");
        // The floor is 5 mm under the top face, and nothing is deeper.
        assert!(g.contains("Z-5.0000 A") && g.contains("deepest 5.000 mm"), "{g}");
        assert!(!g.contains("G2 ") && !g.contains("G3 "), "no arcs");
        // Nothing turns before the tool is over the corners, 10.4 mm up.
        assert!(g.find("G0 Z15.000").unwrap() < g.find("G0 A0").unwrap());
        assert!(g.contains("a flat face is up at A0 and Z zero is on it. Its corners come 10.4 mm above Z zero"), "{g}");
        assert!(g.contains("grblHAL or FluidNC"), "{g}");
    }

    /// The axis's own fastest: a turn at 900 degrees a minute is 0.4 minutes, F 2.5. Letter B.
    #[test]
    fn the_axis_is_never_turned_faster_than_it_can() {
        let mut s = setup();
        s.machine_entry.as_mut().unwrap().rotary = Some(MachineRotary { word: RotaryWord::B, max_speed: Some(900.0) });
        let g = program(&s).unwrap();
        assert!(g.contains("B720.000 F2.5000") && g.contains("G92 B0"), "{g}");
        assert!(!g.contains(" A"), "{g}");
        // The time is what the program asks for: 104 turns at 0.4 minutes, and the rapids.
        let e = crate::estimate_ops(&[op(params(), &job()).unwrap()], &s).unwrap();
        assert!(e.seconds > 104.0 * 24.0 && e.seconds < 104.0 * 24.0 + 60.0, "{}", e.seconds);
    }

    #[test]
    fn a_program_that_would_not_turn_it_is_refused() {
        let refused = |f: &dyn Fn(&mut Setup)| {
            let mut s = setup();
            f(&mut s);
            program(&s).unwrap_err().0
        };
        assert!(refused(&|s| s.machine_entry = None).contains("pick the machine that has one"));
        assert!(refused(&|s| s.machine_entry.as_mut().unwrap().rotary = None).contains("Shop has none"));
        assert!(refused(&|s| s.machine.as_mut().unwrap().dialect = Dialect::Marlin).contains("Marlin"));
        assert!(refused(&|s| s.machine.as_mut().unwrap().units = Units::Inch).contains("units to mm"));
        assert!(refused(&|s| s.job.as_mut().unwrap().z_zero = ZZero::Bed).contains("Z zero on the top"));
        // The corners are 10.355 mm up: 12.4 mm clears them.
        assert!(refused(&|s| s.machine.as_mut().unwrap().safe_z = 12.0).contains("at least 12.4 mm"));
        let mut s = setup();
        s.machine.as_mut().unwrap().safe_z = 12.4;
        assert!(program(&s).is_ok());
    }

    #[test]
    fn the_blank_must_be_square_and_hold_the_stretch() {
        let with = |f: &dyn Fn(&mut RoundingParams, &mut JobSetup)| {
            let (mut p, mut j) = (params(), job());
            f(&mut p, &mut j);
            op(p, &j).map(|_| ()).map_err(|e| e.0)
        };
        assert!(with(&|_, j| j.thickness = 49.6).is_ok());
        // Its floor is 20 mm from its own middle: 4.8 mm under the top.
        let thin = op(params(), &JobSetup { thickness: 49.6, ..job() }).unwrap();
        assert!((thin.toolpath.deepest() - 4.8).abs() < 1e-9);
        assert!(with(&|_, j| j.thickness = 49.0).unwrap_err().contains("50 mm in Y and 49 mm thick"));
        assert!(with(&|p, _| p.length = 111.0).unwrap_err().contains("past the blank's end"));
        assert!(with(&|p, _| p.allowance = 5.1).unwrap_err().contains("at most the blank's side"));
        assert!(with(&|_, j| j.job_type = JobType::DoubleSided).unwrap_err().contains("single sided"));
        assert!(with(&|_, j| j.fit_to_part = Some(true)).unwrap_err().contains("set the blank's size"));
        assert!(crate::compute::check(&Kind::Rounding(RoundingParams { start_x: -1.0, ..params() })).is_err());
        assert!(crate::compute::check(&Kind::Rounding(RoundingParams::default())).is_ok());
        let new = RoundingParams::for_blank(Some(&job()));
        assert_eq!((new.diameter, new.start_x, new.length), (50.0, 10.0, 100.0));
        let two = Copies { columns: 2, rows: 1, spacing_x: 10.0, spacing_y: 0.0 };
        assert!(two.check(&Kind::Rounding(params())).is_err());
    }

    /// The shoulder left at the ends is as high as the corners: 15.355 mm over the finished round.
    #[test]
    fn the_tool_must_reach_down_from_the_corners() {
        let long = |flute_length: f64| {
            let p = params();
            let tool = Tool { kind: ToolKind::EndMill, flute_length, ..p.tool.clone() };
            check_tools(&[op(RoundingParams { tool, ..p }, &job()).unwrap()])
        };
        assert!(long(15.3)[0].text.contains("cuts 15.36 mm deep"));
        assert!(long(15.4).is_empty());
    }

    #[test]
    fn a_rotary_axis_is_checked_with_its_machine() {
        let machine = |max_speed| Machine {
            name: "Shop".into(),
            spindle: true,
            rotary: Some(MachineRotary { max_speed, ..MachineRotary::default() }),
            ..Machine::default()
        };
        for (speed, ok) in [(None, true), (Some(3600.0), true), (Some(0.0), false), (Some(f64::NAN), false)] {
            assert_eq!(machine(speed).rotary.unwrap().check().is_ok(), ok, "{speed:?}");
        }
        let saved = serde_json::to_value(machine(Some(3600.0))).unwrap();
        assert_eq!(saved["rotary"], serde_json::json!({"word": "a", "max_speed": 3600.0}));
        assert!(serde_json::to_value(Machine::default()).unwrap().get("rotary").is_none());
    }
}
