//! What a toolpath does that someone should know before cutting it, each check with how much it
//! matters: the toolpath's row, `routing.toolpath.paths` and the export all read these, so none of
//! them is quiet about what another says.

use crate::export::{machine_name, machine_speeds, machine_travel};
use crate::rounding::check_rotary;
use crate::tool::fmt_num;
use crate::{JobSetup, Op, Setup, Tool, ToolSnapshot, ToolpathDef, check_against, check_tools};

/// How far past the material's bottom a cut may go and still be the usual way to cut right through,
/// mm: said, but nothing to stop for.
pub(crate) const THROUGH_CUT: f64 = 1.0;

/// One thing to know about a toolpath, in plain words.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    /// The cut may be wrong, or harm the tool, the machine or the part: the row says so, and an
    /// export from the window asks before it writes. Otherwise it is only worth knowing.
    pub serious: bool,
    pub text: String,
}

impl Check {
    pub fn serious(text: impl Into<String>) -> Self {
        Self { serious: true, text: text.into() }
    }
    pub fn note(text: impl Into<String>) -> Self {
        Self { serious: false, text: text.into() }
    }
}

/// Every check of one toolpath's operations, computed and with their tools at the job's feeds:
/// what the export says about them, without the job's own (its material against the machine).
/// `setup` is the job's with the material's box worked out.
pub fn toolpath_checks(ops: &[Op], setup: &Setup) -> Vec<Check> {
    let mut out = check_tools(ops);
    let job = setup.job.unwrap_or_default();
    if setup.job.is_some() {
        out.extend(check_against(ops, &job));
    }
    out.extend(check_lasers(ops, setup));
    out.extend(check_rotary(ops, setup));
    if let Some(m) = &setup.machine_entry {
        let all: Vec<&Op> = ops.iter().collect();
        let name = machine_name(setup, m);
        // No material: that it is too big for the machine is the job's to say, not each row's.
        let bare = JobSetup { width: 0.0, height: 0.0, thickness: 0.0, ..job };
        out.extend(machine_travel(&all, &bare, setup.machine_or_default().safe_z, m, name));
        out.extend(machine_speeds(&all, m, name));
    }
    out
}

/// What to know before a laser burns: shades with a power that doesn't follow the speed, and the
/// room the overscan needs past the material's edges.
pub(crate) fn check_lasers(ops: &[Op], setup: &Setup) -> Vec<Check> {
    let mut out = Vec::new();
    for o in ops.iter().filter(|o| o.tool.is_laser()) {
        let shaded = o.toolpath.powers.iter().flatten().any(|p| !matches!(*p, 0 | u8::MAX));
        if shaded && !setup.laser_or_default().dynamic_power {
            out.push(Check::note(format!(
                "{}: the power is constant (M3), so the ends of lines burn darker, where the head slows down: use M4 in Machine Setup if the laser takes it",
                o.name
            )));
        }
        if let Some((min, max)) = setup.job.as_ref().and_then(|j| j.sheet()) {
            // A cut along the very edge has its line half its width outside.
            let past = o.toolpath.runs_past(min, max);
            if past > o.tool.diameter / 2.0 + 1e-3 {
                out.push(Check::note(format!(
                    "{}: the head runs {} mm past the edge of the material with the laser off: leave that much room on the machine",
                    o.name,
                    fmt_num((past * 100.0).round() / 100.0)
                )));
            }
        }
    }
    out
}

impl ToolSnapshot {
    /// The first of `toolpath`'s tools whose shape in the design is no longer the one the toolpath
    /// was made with: "Bit was 6.35 mm in diameter and is now 3 mm". The toolpath keeps its own copy
    /// of each tool, so it goes on cutting with the old shape until it is updated. `None` when they
    /// are the same, or the tool is gone or was never one of the design's.
    pub fn changed_tool(&self, toolpath: &ToolpathDef, setup: &Setup) -> Option<String> {
        toolpath.kind.tools().into_iter().find_map(|t| {
            let now = self.now(t, setup)?;
            Some(format!("{} {}", now.name(), what_changed(t, &now)?))
        })
    }

    /// Gives each of `toolpath`'s tools whose shape has changed the design's tool as it is now, its
    /// shape and its cutting data, as picking it again does. Returns whether any had.
    pub fn update_tools(&self, toolpath: &mut ToolpathDef, setup: &Setup) -> bool {
        let mut any = false;
        for tool in toolpath.kind.tools_mut() {
            if let Some(now) = self.now(tool, setup).filter(|now| what_changed(tool, now).is_some()) {
                *tool = now;
                any = true;
            }
        }
        any
    }

    /// The design's tool that `tool` is a copy of, as a toolpath picking it now would hold it. Only
    /// by its id: a name can be another tool's by now.
    fn now(&self, tool: &Tool, setup: &Setup) -> Option<Tool> {
        let id = tool.tool_id.as_deref().filter(|id| !id.is_empty())?;
        self.tools.iter().find(|t| t.id == id).map(|t| t.tool_for(&setup.cut_material(), setup.machine_key()))
    }
}

/// How the shape `now` differs from the shape `was`; `None` when it does not.
pub fn what_changed(was: &Tool, now: &Tool) -> Option<String> {
    if was.kind != now.kind {
        return Some("is now another kind of tool".into());
    }
    let sizes = [
        ("in diameter", " mm", was.diameter, now.diameter),
        ("at its angle", " degrees", was.angle_deg, now.angle_deg),
        ("at its flat tip", " mm", was.tip_diameter, now.tip_diameter),
        ("at its corner radius", " mm", was.corner_radius, now.corner_radius),
        ("at its tip radius", " mm", was.tip_radius, now.tip_radius),
        ("at its neck", " mm", was.neck_diameter, now.neck_diameter),
        ("in blade offset", " mm", was.blade_offset, now.blade_offset),
        ("in flute length", " mm", was.flute_length, now.flute_length),
    ];
    let said: Vec<String> = sizes
        .into_iter()
        .filter(|(_, _, a, b)| (a - b).abs() > 1e-6)
        .map(|(what, unit, a, b)| format!("was {}{unit} {what} and is now {}{unit}", fmt_num(a), fmt_num(b)))
        .collect();
    (!said.is_empty()).then(|| said.join(", "))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::{Kind, LibTool, Move, Pass, ProfileParams, Toolpath, ToolpathId};
    use cad_values::Vec3;

    fn op(name: &str, tool: Tool, to: [f64; 3]) -> Op {
        let passes = vec![Pass { moves: vec![Move { to: Vec3::new(to[0], to[1], to[2]), rapid: false }] }];
        Op { name: name.into(), tool, toolpath: Toolpath { passes, ..Toolpath::default() } }
    }

    fn setup() -> Setup {
        Setup { job: Some(JobSetup { width: 100.0, height: 50.0, thickness: 18.0, ..JobSetup::default() }), ..Setup::default() }
    }

    /// 25 mm deep in 18 mm of material is serious; the half millimetre that cuts right through is
    /// only said.
    #[test]
    fn a_cut_into_the_bed_is_serious_and_a_cut_right_through_is_not() {
        let tool = Tool { flute_length: 0.0, ..Tool::default() };
        let at = |z: f64| toolpath_checks(&[op("Cut", tool.clone(), [5.0, 5.0, z])], &setup());
        let deep = at(-25.0);
        assert!(deep.len() == 1 && deep[0].serious && deep[0].text.contains("7.00 mm into the bed"), "{deep:?}");
        let through = at(-18.5);
        assert!(through.len() == 1 && !through[0].serious && through[0].text.contains("0.50 mm into the bed"), "{through:?}");
        assert!(at(-18.0).is_empty());
    }

    /// Two toolpaths with one tool at different feeds are both checked: only the tool's first use
    /// was, so the second's 9000 mm/min went unsaid.
    #[test]
    fn every_toolpaths_speeds_are_checked_not_only_a_tools_first_use() {
        let mut setup = setup();
        setup.machine_entry = Some(crate::Machine { name: "Shop".into(), max_feed: Some(3000.0), ..crate::Machine::default() });
        let bit = |feed: f64| Tool { feed, library_name: Some("Bit".into()), flute_length: 0.0, ..Tool::default() };
        let checks = toolpath_checks(&[op("Slow", bit(2000.0), [5.0, 5.0, -1.0]), op("Fast", bit(9000.0), [5.0, 5.0, -1.0])], &setup);
        assert!(checks.len() == 1 && checks[0].serious, "{checks:?}");
        assert!(checks[0].text.starts_with("Fast: Bit feeds at 9000 mm/min"), "{checks:?}");
    }

    /// A tool given another size is said with both sizes, and updating takes the size and the
    /// cutting data. A rename or new feeds are no change of shape, and another tool under the old
    /// one's name is not it.
    #[test]
    fn a_tool_whose_shape_changed_is_said_and_updated() {
        let setup = setup();
        let mut lib = LibTool { id: "a".into(), name: "Bit".into(), ..LibTool::default() };
        lib.geometry.diameter = 6.0;
        let made = |lib: &LibTool| ToolpathDef {
            copies: None,
            id: ToolpathId(1),
            name: "Cut".into(),
            enabled: true,
            side: crate::setup::Side::One,
            sources: Vec::new(),
            inputs: None,
            kind: Kind::Profile(ProfileParams { tool: lib.tool_for(&setup.cut_material(), setup.machine_key()), ..ProfileParams::default() }),
        };
        let mut tp = made(&lib);
        let design = |tools: Vec<LibTool>| ToolSnapshot { tools, ..ToolSnapshot::default() };
        assert_eq!(design(vec![lib.clone()]).changed_tool(&tp, &setup), None);
        lib.name = "Spiral".into();
        assert_eq!(design(vec![lib.clone()]).changed_tool(&tp, &setup), None);
        let other = LibTool { id: "b".into(), name: "Bit".into(), ..lib.clone() };
        lib.geometry.diameter = 3.0;
        let now = design(vec![other, lib]);
        assert_eq!(now.changed_tool(&tp, &setup).as_deref(), Some("Spiral was 6 mm in diameter and is now 3 mm"));
        assert!(now.update_tools(&mut tp, &setup));
        assert!((tp.kind.tool().diameter - 3.0).abs() < 1e-9 && tp.kind.tool().name() == "Spiral");
        assert!(now.changed_tool(&tp, &setup).is_none() && !now.update_tools(&mut tp, &setup));
    }
}
