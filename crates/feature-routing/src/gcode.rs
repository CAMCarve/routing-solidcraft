//! The G-code writer: the job's operations and the machine's post in, one G-code program out,
//! spelled as the controller wants it. Consecutive operations with the same tool run together (a
//! change of speed between them lifts to safe Z and sets the new speed); between tools the spindle
//! stops and either pauses for a manual change or writes the machine's own `T.. M6`.
//!
//! The post itself (`Post`, `Syntax`, `Comment`, `Pause`, `Dialect::syntax`) is in
//! [`crate::setup`]. An [`Op`] is a computed `Toolpath` (its passes, dwell and warnings) with this
//! crate's name and tool. The arc fit (`fit_arc`), an arc's I and J (`arc_offsets`) and the plunge
//! detection (`straight_down`) are solidcore's: the writer keeps the machine's choices, not the
//! coordinate maths.
//!
//! - The writers check every number the program would contain and refuse one that is not finite,
//!   naming it: an infinity would be written as `Finf`, a NaN as `M3 SNaN`.
//! - [`estimate_ops`] does not move the operations to machine coordinates first. Placement moves
//!   and mirrors points, which cannot change a move's length, so only a double-sided job's side 2,
//!   where the Z shift changes the retract heights, differs from the program's own time. A job of
//!   nothing but lasers is estimated from the laser program, in GRBL's spelling. `RAPID` is the
//!   crate's own constant and valid, so the estimate's refusal of an invalid rapid speed is
//!   unreachable and reads as a default estimate rather than a panic.
//! - [`laser_gcode`] caps an arc's run at [`ARC_MAX_POINTS`], as [`job_gcode_notes`] does
//!   (`fit_arc`'s work grows with the square of the run).

use crate::checks::{Check, THROUGH_CUT};
use crate::laser::LaserSetup;
use crate::setup::{Comment, Pause, Post, SpindleStart, ToolChange, Units, ZZero};
use crate::{JobSetup, RoutingError, Tool, err};
use cad_values::Vec3;
use solidcore_toolpath::{
    ARC_MAX_RADIUS_MM, ARC_MIN_STEPS, ARC_TOLERANCE_MM, DwellWord, Estimate, RAPID, Toolpath, arc_offsets, arc_writes_whole, estimate, fit_arc,
    straight_down,
};

/// The longest run of moves the writer will fit as one arc: `fit_arc` is quadratic in it, and a 20
/// 000-point gentle arc took 5.2 s in a release build.
const ARC_MAX_POINTS: usize = 4096;

/// One operation as the writer sees it: what it is called, the tool it was cut with, and its
/// toolpath.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    /// The operation's name, as the job lists it ("Profile 1").
    pub name: String,
    /// The tool it was cut with.
    pub tool: Tool,
    /// Its passes, the drill dwell and the parameters' warnings.
    pub toolpath: Toolpath,
}

impl Op {
    /// The box it cuts, seen from above, its tool's centre: a laser's without the runs it makes with
    /// the laser off. Empty when nothing is cut.
    pub fn cut_bounds(&self) -> cad_geom::Aabb2 {
        if self.tool.is_laser() { self.toolpath.burn_bounds() } else { self.toolpath.cut_bounds() }
    }

    /// Whether a head of several drills cuts it, not the router's spindle.
    pub(crate) fn by_head(&self) -> bool {
        !self.toolpath.also_at.is_empty()
    }
}

/// The operations a program's head lists: each once, with all of its pieces. A merge cut by the
/// shortest travel comes back to a toolpath for each of them.
fn once_each<'a>(ops: &[&'a Op]) -> Vec<(&'a Op, Vec<&'a Op>)> {
    let mut out: Vec<(&Op, Vec<&Op>)> = Vec::new();
    for &o in ops {
        match out.iter_mut().find(|(first, _)| first.name == o.name && first.tool == o.tool) {
            Some((_, all)) => all.push(o),
            None => out.push((o, vec![o])),
        }
    }
    out
}

/// The program being written, a line at a time, spelled as `syntax` says.
struct Out<'a> {
    g: String,
    syntax: &'a crate::setup::Syntax,
    /// The last line number written.
    n: u32,
}

impl Out<'_> {
    /// One line of code (numbered when the syntax numbers lines).
    fn line(&mut self, code: &str) {
        if self.syntax.line_numbers {
            self.n += 10;
            self.g.push_str(&format!("N{} ", self.n));
        }
        self.g.push_str(code);
        self.g.push('\n');
    }

    /// A comment on a line of its own. Brackets in `text` (a tool's "(r1)", a design's name) are
    /// dropped: GRBL has no nested comments, and would read what follows the first `)` as code.
    fn comment(&mut self, text: &str) {
        let text = comment_text(text);
        match self.syntax.comment {
            Comment::Paren => self.g.push_str(&format!("( {text} )\n")),
            Comment::Semicolon => self.g.push_str(&format!("; {text}\n")),
        }
    }

    /// Stop until the operator resumes, showing `msg` where the controller can.
    fn pause(&mut self, msg: &str) {
        match self.syntax.pause {
            Pause::MsgM0 => {
                self.g.push_str(&format!("(MSG, {})\n", comment_text(msg)));
                self.line("M0");
            }
            Pause::M117M0 => {
                self.line(&format!("M117 {}", comment_text(msg)));
                self.line("M0");
            }
        }
    }

    /// Wait `s` seconds, written with `places` decimals.
    fn dwell(&mut self, s: f64, places: usize) {
        let code = self.syntax.dwell_code(s, places);
        self.line(&code);
    }
}

/// `text` made safe inside a comment or message: no brackets, no line breaks.
fn comment_text(text: &str) -> String {
    text.replace(['(', ')'], "").replace(['\n', '\r'], " ")
}

/// Start the spindle (or change its speed) and give it time to reach speed, as the CNC Setup
/// says: a pause for the operator, a dwell, or nothing.
fn spindle_on(out: &mut Out, rpm: f64, post: &Post) {
    // A speed of 0 is a tool that cuts with the spindle stopped, a diamond drag: `M3 S0` would
    // switch on a spindle whose speed the controller does not set, so it is stopped.
    if rpm <= 0.0 {
        out.line("M5");
        return;
    }
    out.line(&format!("M3 S{rpm:.0}"));
    match post.spindle_start {
        SpindleStart::Pause => out.pause(&format!("Spindle starting at {rpm:.0} RPM: press Continue once it is up to speed")),
        SpindleStart::Wait if post.spindle_delay_s > 0.0 => out.dwell(post.spindle_delay_s, 1),
        _ => {}
    }
}

/// Write a list of operations as one G-code program (GRBL / LinuxCNC style, mm, absolute,
/// Z0 = stock top). Consecutive operations with the same tool run together (a change of speed
/// between them lifts to safe Z and sets the new speed); between tools the spindle stops and
/// M0 pauses for the change (GRBL rejects M6). `only_tool`: write just the operations of that
/// tool (as [`Tool::name`] gives it), for one file per tool.
pub fn job_gcode(ops: &[Op], title: &str, safe_z: f64, only_tool: Option<&str>) -> Result<String, RoutingError> {
    job_gcode_post(ops, title, &Post::plain(safe_z), only_tool)
}

/// [`job_gcode`] with the machine's own output choices: rapid height, home moves, units, tool
/// changes, spindle wait and the controller's syntax. Operations are in machine coordinates.
pub fn job_gcode_post(ops: &[Op], title: &str, post: &Post, only_tool: Option<&str>) -> Result<String, RoutingError> {
    job_gcode_notes(ops, title, post, only_tool, &[])
}

/// [`job_gcode_post`] with `notes` (warnings, say) as comments at the top, before the title.
pub fn job_gcode_notes(ops: &[Op], title: &str, post: &Post, only_tool: Option<&str>, notes: &[String]) -> Result<String, RoutingError> {
    let inch = post.units == Units::Inch;
    // Lengths and feeds in the program's units.
    let u = |v: f64| if inch { v / 25.4 } else { v };
    // The step the coordinates are written to, four decimals of the program's unit, in mm.
    let written = if inch { 25.4e-4 } else { 1e-4 };
    let feed = |v: f64| if inch { format!("{:.1}", v / 25.4) } else { format!("{v:.0}") };
    let safe = if inch { format!("{:.4}", u(post.safe_z)) } else { format!("{:.3}", post.safe_z) };
    let zero = match post.z_zero {
        ZZero::Surface => "top of stock",
        ZZero::Bed => "machine bed",
    };
    let rezero = match post.z_zero {
        ZZero::Surface => "stock top",
        ZZero::Bed => "machine bed",
    };
    let ops: Vec<&Op> = ops.iter().filter(|o| only_tool.is_none_or(|t| o.tool.name() == t)).collect();
    // Every number the program would contain. A controller reads `SNaN`, `Zinf` or `PNaN` at best
    // as a refusal and at worst as motion it did not ask for, and the writer is the last place to
    // stop one: it is public, a library file or a hostile design can reach it with any value. The
    // operations' `> 0` checks let `+inf` through, and `Tool::validate`/`MachineSetup::check`
    // refuse most of these values, but the writer calls neither — so it checks what it emits, each
    // by name.
    for o in &ops {
        let ok = o.tool.feed > 0.0 && o.tool.feed.is_finite() && o.tool.plunge_feed > 0.0 && o.tool.plunge_feed.is_finite();
        if !ok {
            return err(format!("{}: the tool's feeds must be positive numbers", o.name));
        }
        if !o.tool.rpm.is_finite() {
            return err(format!("{}: the tool's speed must be a finite number", o.name));
        }
        if !o.toolpath.dwell_s.is_finite() {
            return err(format!("{}: the dwell must be a finite number of seconds", o.name));
        }
        for p in &o.toolpath.passes {
            for mv in &p.moves {
                if !(mv.to.x.is_finite() && mv.to.y.is_finite() && mv.to.z.is_finite()) {
                    return err(format!("{}: a move's coordinates must be finite numbers", o.name));
                }
            }
        }
    }
    if !post.safe_z.is_finite() {
        return err("the safe height must be a finite number");
    }
    if !post.surface_z.is_finite() {
        return err("the material top must be a finite number");
    }
    if post.plunge_z.is_some_and(|z| !z.is_finite()) {
        return err("the plunge height (Z2) must be a finite number");
    }
    if post.home.is_some_and(|h| !(h.x.is_finite() && h.y.is_finite() && h.z.is_finite())) {
        return err("the home position must be finite numbers");
    }
    if post.change_spot.is_some_and(|at| !(at.x.is_finite() && at.y.is_finite())) {
        return err("the tool change spot must be finite numbers");
    }
    if !post.spindle_delay_s.is_finite() {
        return err("the spindle wait must be a finite number of seconds");
    }
    let mut out = Out { g: String::new(), syntax: &post.syntax, n: 0 };
    if post.syntax.percent {
        out.g.push_str("%\n");
    }
    for n in notes {
        out.comment(n);
    }
    out.comment(title);
    // The product's name; the golden test pins the line.
    out.comment(&format!("generated by SolidCraft; {}; Z0 = {zero}", if inch { "inches" } else { "mm" }));
    // The time estimate goes here once the program is written.
    let estimate_at = out.g.len();
    for (o, all) in once_each(&ops) {
        let lowest = all.iter().flat_map(|o| &o.toolpath.passes).flat_map(|p| p.moves.iter()).map(|m| m.to.z).fold(post.surface_z, f64::min);
        // In the program's units.
        let deepest = post.surface_z - lowest;
        let depth = if inch { format!("{:.4} in", deepest / 25.4) } else { format!("{deepest:.3} mm") };
        out.comment(&format!("{} - {}, deepest {depth}", o.name, o.tool.name()));
    }
    let units = if inch { "G20" } else { "G21" };
    if post.syntax.one_code_per_line {
        out.line(units);
        out.line("G90");
    } else {
        out.line(&format!("{units} G90 G17"));
    }
    out.line(&format!("G0 Z{safe}"));
    if let Some(h) = post.home {
        out.line(&format!("G0 X{:.4} Y{:.4}", u(h.x), u(h.y)));
    }
    let mut current: Option<&crate::Tool> = None;
    let mut tool_no = 0;
    // The speed last set, in whole rpm as written.
    let mut speed = f64::NAN;
    for o in &ops {
        let name = o.tool.name();
        let rpm = o.tool.rpm.round();
        let loaded = current.is_some_and(|t| t.same_cutter(&o.tool));
        if loaded && rpm != speed {
            // The same tool at another speed: out of the material, then the new speed.
            out.line(&format!("G0 Z{safe}"));
            spindle_on(&mut out, rpm, post);
            speed = rpm;
        }
        if !loaded {
            tool_no += 1;
            if current.is_some() {
                out.line(&format!("G0 Z{safe}"));
                out.line("M5");
            }
            // To the spot on uncut material (`Post::change_spot`): where the head stopped is over
            // what was just cut, with nothing true to zero the new tool on. Every M6 goes there,
            // the first too: the controller's own routine, a Z probe say, runs at it.
            if (current.is_some() || post.tool_change == ToolChange::M6)
                && let Some(at) = post.change_spot
            {
                out.comment("to the tool change spot");
                out.line(&format!("G0 X{:.4} Y{:.4}", u(at.x), u(at.y)));
            }
            if current.is_some() && post.tool_change == ToolChange::Pause {
                let under = if post.change_spot.is_some() && post.z_zero == ZZero::Surface { " under the head" } else { "" };
                let msg = format!("change to the {name}, re-zero Z on the {rezero}{under}, then resume");
                match post.syntax.pause {
                    // The comment, as GRBL programs have always had it.
                    Pause::MsgM0 => {
                        out.comment(&format!("==== {msg} ===="));
                        out.line("M0");
                    }
                    // Shown on the screen, where a comment wouldn't be.
                    Pause::M117M0 => out.pause(&msg),
                }
            }
            // The machine's tool number from the library. A tool not in the library has none: a
            // made-up number could be another tool's in the machine's table, so it is loaded by
            // hand at a pause, even with M6 tool changes.
            match o.tool.number {
                Some(number) => {
                    out.comment(&format!("==== tool {number}: {name} ===="));
                    if post.tool_change == ToolChange::M6 {
                        if post.syntax.one_code_per_line {
                            out.line(&format!("T{number}"));
                            out.line("M6");
                        } else {
                            out.line(&format!("T{number} M6"));
                        }
                        if post.syntax.tool_offset {
                            out.line(&format!("G43 H{number}"));
                        }
                    }
                }
                None => {
                    out.comment(&format!("==== tool {tool_no} of this program: {name}, not in the tool database ===="));
                    if post.tool_change == ToolChange::M6 {
                        out.pause(&format!("Load the {name} by hand: it has no tool number"));
                    }
                }
            }
            spindle_on(&mut out, rpm, post);
            speed = rpm;
            current = Some(&o.tool);
        }
        out.comment(&format!("-- {} --", o.name));
        let dwell = if o.toolpath.dwell_s > 0.0 { Some(o.toolpath.dwell_s) } else { None };
        for (i, pass) in o.toolpath.passes.iter().enumerate() {
            let Some(first) = pass.start() else { continue };
            out.line(&format!("G0 Z{safe}"));
            out.line(&format!("G0 X{:.4} Y{:.4}", u(first.x), u(first.y)));
            let mut at = Vec3::new(first.x, first.y, post.safe_z);
            out.comment(&format!("pass {}", i + 1));
            if let Some(turning) = &o.toolpath.turning {
                // From a flat face up, and back to it after whole turns: called 0 again, so no
                // angle grows from pass to pass and nothing is wound back.
                let a = post.rotary.word.letter();
                out.line(&format!("G0 {a}0"));
                for line in crate::rounding::turned_pass(turning, i, pass, &o.tool, post.rotary, u) {
                    out.line(&line);
                }
                out.line(&format!("G0 Z{safe}"));
                out.line(&format!("G92 {a}0"));
                continue;
            }
            let mut k = 0;
            while k < pass.moves.len() {
                let m = &pass.moves[k];
                let q = m.to;
                k += 1;
                if k == 1 {
                    if m.rapid {
                        out.line(&format!("G0 Z{:.4}", u(q.z)));
                    } else {
                        // Rapid down to the plunge gap (Z2), then feed in.
                        if let Some(z2) = post.plunge_z.filter(|z2| q.z < *z2 && *z2 < post.safe_z) {
                            out.line(&format!("G0 Z{:.4}", u(z2)));
                        }
                        out.line(&format!("G1 Z{:.4} F{}", u(q.z), feed(o.tool.plunge_feed)));
                    }
                    at = q;
                    continue;
                }
                let vertical_down = straight_down(at, q);
                // A run of cutting moves on one circle at one depth is one arc (G2/G3).
                if !m.rapid && post.arcs {
                    let run: Vec<Vec3> =
                        std::iter::once(at).chain(pass.moves[k - 1..].iter().take_while(|m| !m.rapid).take(ARC_MAX_POINTS).map(|m| m.to)).collect();
                    // One whose numbers, rounded as written, no longer make an arc goes on as a line, and the
                    // rest of the run is tried again from there.
                    if let Some((e, c, ccw)) = fit_arc(&run, ARC_TOLERANCE_MM, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM)
                        && arc_writes_whole(at, run[e], c, written)
                    {
                        let end = run[e];
                        let (i, j) = arc_offsets(at, c);
                        out.line(&format!(
                            "{} X{:.4} Y{:.4} Z{:.4} I{:.4} J{:.4} F{}",
                            if ccw { "G3" } else { "G2" },
                            u(end.x),
                            u(end.y),
                            u(end.z),
                            u(i),
                            u(j),
                            feed(o.tool.feed)
                        ));
                        k += e - 1;
                        at = end;
                        continue;
                    }
                }
                if m.rapid {
                    out.line(&format!("G0 X{:.4} Y{:.4} Z{:.4}", u(q.x), u(q.y), u(q.z)));
                } else {
                    let f = if vertical_down { o.tool.plunge_feed } else { o.tool.feed };
                    out.line(&format!("G1 X{:.4} Y{:.4} Z{:.4} F{}", u(q.x), u(q.y), u(q.z), feed(f)));
                    if let (Some(s), true) = (dwell, vertical_down) {
                        // At the bottom of the hole, or after every peck when asked.
                        let deepest_of_pass = pass.moves.iter().map(|m| m.to.z).fold(f64::MAX, f64::min);
                        if o.toolpath.dwell_each_peck || (q.z - deepest_of_pass).abs() < 1e-9 {
                            out.dwell(s, 2);
                        }
                    }
                }
                at = q;
            }
        }
    }
    out.line(&format!("G0 Z{safe}"));
    out.line("M5");
    if let (Some(h), true) = (post.home, post.return_home) {
        out.line(&format!("G0 Z{:.4}", u(h.z.max(post.safe_z))));
        out.line(&format!("G0 X{:.4} Y{:.4}", u(h.x), u(h.y)));
    }
    if let Some(end) = post.syntax.end {
        out.line(end);
    }
    if post.syntax.percent {
        out.g.push_str("%\n");
    }
    // `RAPID` is the crate's own constant and valid, so the refusal is unreachable; a default
    // estimate keeps the writer total rather than panicking (the module header).
    let e = estimate(&out.g, post.syntax.dwell, RAPID).unwrap_or_default();
    let mut note = Out { g: String::new(), syntax: &post.syntax, n: 0 };
    note.comment(&e.text());
    out.g.insert_str(estimate_at, &note.g);
    Ok(out.g)
}

/// A number as the laser's program writes it: four decimals, the trailing zeros and the point
/// dropped, so 20.05 reads "20.05" and 1000 reads "1000".
fn n4(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Laser operations (in machine coordinates, see `setup::place`) as one program: mm, absolute, no
/// Z, no pauses. `notes` go first as comments. Operations that aren't the laser's are left out; the
/// exporter never sends them here.
///
/// Z is never moved — the focus is set by hand — and the power is S, a fraction of the laser
/// setup's full-power `s_max`. Experimental, as the operation is: not yet tried on a real laser.
///
/// The file's head carries the preflight: the GRBL-family scope, laser mode `$32=1`, the `$30` the
/// setup's `s_max` demands and M4 where the program uses it. The scope decision is
/// `docs/design/routing-laser-scope.md`.
pub fn laser_gcode(ops: &[Op], title: &str, ls: &LaserSetup, notes: &[String]) -> Result<String, RoutingError> {
    let syntax = crate::setup::Syntax::GRBL;
    let ops: Vec<&Op> = ops.iter().filter(|o| o.tool.is_laser()).collect();
    // Every number the program would contain, as [`job_gcode_notes`] checks its own: the laser's
    // program carries no Z, no dwell and no spindle speed, so these are the values it does.
    if !ls.s_max.is_finite() {
        return err("the laser's full-power S must be a finite number");
    }
    for o in &ops {
        if !(o.tool.feed > 0.0 && o.tool.feed.is_finite()) {
            return err(format!("{}: the tool's feeds must be positive numbers", o.name));
        }
        if !o.tool.power_pct.is_finite() {
            return err(format!("{}: the laser's power must be a finite number", o.name));
        }
        for p in &o.toolpath.passes {
            for mv in &p.moves {
                if !(mv.to.x.is_finite() && mv.to.y.is_finite()) {
                    return err(format!("{}: a move's coordinates must be finite numbers", o.name));
                }
            }
        }
    }
    let mut out = Out { g: String::new(), syntax: &syntax, n: 0 };
    for n in notes {
        out.comment(n);
    }
    out.comment(title);
    out.comment("LASER program: Z is never moved, so set the focus by hand. Not for a router.");
    out.comment(&format!("generated by SolidCraft; mm; full power S{}", n4(ls.s_max)));
    // The preflight: what must be true of the machine for this file to cut as written, in lines of
    // 80 or less - GRBL's serial receive buffer is 128 bytes, and a sender that streams whole lines
    // can stall on a longer one. The line above already says the file moves no Z and is not for a
    // router.
    out.comment("PREFLIGHT - what must be true of the machine before this file cuts:");
    out.comment("a GRBL-family controller - GRBL, grblHAL, FluidNC - in laser mode, $32=1");
    out.comment(&format!("$30, the machine's max spindle speed, must be S{} - this file's full power", n4(ls.s_max)));
    out.comment("GRBL clamps S at $30, so a different $30 rescales every power percent");
    if ls.dynamic_power {
        out.comment("M4, power following speed, must be supported - this file uses M4");
    }
    // The time estimate goes here once the program is written.
    let estimate_at = out.g.len();
    for (o, _) in once_each(&ops) {
        let t = &o.tool;
        out.comment(&format!(
            "{} - {}, {} pass{}, {}% at {} mm/min",
            o.name,
            t.name(),
            t.laser_passes(),
            if t.laser_passes() == 1 { "" } else { "es" },
            n4(t.power_pct),
            n4(t.feed)
        ));
    }
    out.line("G21 G90 G17");
    if ls.enable_steppers {
        out.line("M17");
    }
    let on = if ls.dynamic_power { "M4" } else { "M3" };
    out.line(&format!("{on} S0"));
    let mut air = false;
    for o in &ops {
        let t = &o.tool;
        out.comment(&format!("-- {} --", o.name));
        let want_air = ls.air_assist_codes && t.air_assist;
        if want_air != air {
            out.line(if want_air { "M8" } else { "M9" });
            air = want_air;
        }
        let s = (t.power_pct.clamp(0.0, 100.0) / 100.0 * ls.s_max).round();
        for (i, pass) in o.toolpath.passes.iter().enumerate() {
            let Some(first) = pass.start() else { continue };
            out.line(&format!("G0 X{} Y{}", n4(first.x), n4(first.y)));
            if let Some(powers) = o.toolpath.powers.get(i) {
                shaded_pass(&mut out, pass, powers, s, t.feed);
                continue;
            }
            let mut at = Vec3 { x: first.x, y: first.y, z: 0.0 };
            let mut set = false;
            // Whether the power was last set to 0 for an overscan's run: the next burning move sets
            // it again.
            let mut dark = false;
            let mut k = 1;
            while k < pass.moves.len() {
                // An overscan's run: the head on at the cut's speed, the laser at no power.
                if solidcore_toolpath::laser_dark(&pass.moves[k]) {
                    let q = pass.moves[k].to;
                    let f = if set { String::new() } else { format!(" F{}", n4(t.feed)) };
                    out.line(&format!("G1 X{} Y{} S0{f}", n4(q.x), n4(q.y)));
                    (set, dark) = (true, true);
                    at = Vec3 { x: q.x, y: q.y, z: 0.0 };
                    k += 1;
                    continue;
                }
                // Power and speed on the first cut of each pass: G0 between passes leaves them
                // as they were, but a reader starting mid-file sees them. The power again after
                // an overscan's run.
                let sf = match (set, dark) {
                    (false, _) => format!(" S{s:.0} F{}", n4(t.feed)),
                    (true, true) => format!(" S{s:.0}"),
                    (true, false) => String::new(),
                };
                // A run of cutting moves on one circle is one arc (G2/G3), the run capped as
                // [`job_gcode_notes`]'s is (the module header); Z is dropped whole, the laser
                // never moves it. An overscan's move ends the run.
                let run: Vec<Vec3> = std::iter::once(at)
                    .chain(pass.moves[k..].iter().take_while(|m| !m.rapid && !solidcore_toolpath::laser_dark(m)).take(ARC_MAX_POINTS).map(|m| Vec3 {
                        x: m.to.x,
                        y: m.to.y,
                        z: 0.0,
                    }))
                    .collect();
                if let Some((e, c, ccw)) = fit_arc(&run, ARC_TOLERANCE_MM, ARC_MIN_STEPS, ARC_MAX_RADIUS_MM) {
                    let end = run[e];
                    let (i, j) = arc_offsets(at, c);
                    out.line(&format!("{} X{} Y{} I{} J{}{sf}", if ccw { "G3" } else { "G2" }, n4(end.x), n4(end.y), n4(i), n4(j)));
                    k += e;
                    at = end;
                } else {
                    let q = pass.moves[k].to;
                    let g = if pass.moves[k].rapid { "G0" } else { "G1" };
                    let sf = if g == "G1" { sf } else { String::new() };
                    out.line(&format!("{g} X{} Y{}{sf}", n4(q.x), n4(q.y)));
                    k += 1;
                    at = Vec3 { x: q.x, y: q.y, z: 0.0 };
                    if g == "G0" {
                        continue;
                    }
                }
                (set, dark) = (true, false);
            }
        }
    }
    if air {
        out.line("M9");
    }
    out.line("M5 S0");
    if ls.return_home {
        out.line("G0 X0 Y0");
    }
    out.line("M2");
    // The estimate reads the program in GRBL's spelling, the laser's own.
    let e = estimate(&out.g, DwellWord::PSeconds, RAPID).unwrap_or_default();
    let mut note = Out { g: String::new(), syntax: &syntax, n: 0 };
    note.comment(&e.text());
    out.g.insert_str(estimate_at, &note.g);
    Ok(out.g)
}

/// A laser's pass whose moves have powers of their own ([`Toolpath::powers`]), after the travel to its
/// start: straight moves, the power written where it changes. `full` is the tool's own S.
fn shaded_pass(out: &mut Out, pass: &solidcore_toolpath::Pass, powers: &[u8], full: f64, feed: f64) {
    let mut last = None;
    for (m, power) in pass.moves.iter().zip(powers).skip(1) {
        let mut line = format!("G1 X{} Y{}", n4(m.to.x), n4(m.to.y));
        if last != Some(power) {
            line.push_str(&format!(" S{:.0}", full * f64::from(*power) / 255.0));
        }
        if last.is_none() {
            line.push_str(&format!(" F{}", n4(feed)));
        }
        out.line(&line);
        last = Some(power);
    }
}

/// A laser picture's operation with each pass, one straight run at one feed, as its ends alone: it
/// takes the same time, and the window reads that of a million moves at once. Any other as it is.
fn ends_only(op: &Op) -> Op {
    if op.toolpath.powers.is_empty() {
        return op.clone();
    }
    let ends = |p: &solidcore_toolpath::Pass| p.moves.first().into_iter().chain(p.moves.last()).copied().collect();
    let passes = op.toolpath.passes.iter().map(|p| solidcore_toolpath::Pass { moves: ends(p) }).collect();
    Op { name: op.name.clone(), tool: op.tool.clone(), toolpath: Toolpath { passes, ..Toolpath::default() } }
}

/// How long `ops` take as a G-code program of their own, as the exporter writes it with this setup.
/// No placement first (the module header says why); the writer's refusal of a feed makes this a
/// `Result`.
pub fn estimate_ops(ops: &[Op], setup: &crate::Setup) -> Result<Estimate, RoutingError> {
    // A job of nothing but lasers is estimated from the laser program, in GRBL's spelling.
    if !ops.is_empty() && ops.iter().all(|o| o.tool.is_laser()) {
        let ops: Vec<Op> = ops.iter().map(ends_only).collect();
        let program = laser_gcode(&ops, "", &setup.laser_or_default(), &[])?;
        return Ok(estimate(&program, DwellWord::PSeconds, RAPID).unwrap_or_default());
    }
    let mut post = Post::from_setup(setup, crate::setup::MachineSetup::default().safe_z);
    // The operations are not placed, so the tool change spot goes back where they are: in the
    // design, X0 Y0 put back. Work that turns changes tools where the cut ended, as the export
    // writes it.
    let origin = setup.job.map_or(cad_values::Vec2::new(0.0, 0.0), |j| j.origin());
    let turns = ops.iter().any(|o| o.toolpath.turning.is_some());
    post.change_spot = post.change_spot.filter(|_| !turns).map(|at| at + origin);
    let program = job_gcode_notes(ops, "", &post, None, &[])?;
    Ok(estimate(&program, post.syntax.dwell, RAPID).unwrap_or_default())
}

/// Warnings about the job against its material: cuts through the bottom, or outside it. The
/// operations are read in machine coordinates.
pub fn check_against(ops: &[Op], job: &JobSetup) -> Vec<Check> {
    let mut notes = Vec::new();
    for o in ops {
        let deepest = o.toolpath.deepest();
        if deepest > job.thickness + 1e-6 {
            let past = deepest - job.thickness;
            let text = format!("{} cuts {past:.2} mm into the bed (the material is {:.2} mm thick)", o.name, job.thickness);
            notes.push(Check { serious: past > THROUGH_CUT + 1e-6, text });
        }
        let cut = o.cut_bounds();
        // With no size set there is no edge to pass: an outside cut runs round the part's box.
        if !cut.is_empty() && job.fit_to_part != Some(true) {
            let allowed = job.rectangle().inflated(1e-3);
            if !(allowed.contains(cut.min) && allowed.contains(cut.max)) {
                notes.push(Check::serious(format!(
                    "{} goes outside the material (it spans X {:.1} to {:.1}, Y {:.1} to {:.1} in the design): turn on Size to part in Job Setup, or correct the size and position",
                    o.name, cut.min.x, cut.max.x, cut.min.y, cut.max.y
                )));
            }
        }
    }
    notes
}

/// Warnings about the tools themselves: a cut deeper than the tool can reach (its flute length, or
/// for a V-bit the depth at which it is full width). Then what each operation couldn't do as asked
/// (a shape too short for its tabs).
pub fn check_tools(ops: &[Op]) -> Vec<Check> {
    ops.iter()
        .flat_map(|o| {
            let too_deep = o.tool.max_cut_depth().and_then(|max| {
                // Beside work that turns, from its corners.
                let deepest = o.toolpath.deepest() + crate::rounding::above(o);
                (deepest > max + 1e-6)
                    .then(|| Check::serious(format!("{} cuts {:.2} mm deep; the {} only reaches {:.2} mm", o.name, deepest, o.tool.name(), max)))
            });
            let named = |w: &String| format!("{}: {w}", o.name);
            let warnings = o.toolpath.warnings.iter().map(move |w| Check::serious(named(w)));
            let notes = o.toolpath.notes.iter().map(move |w| Check::note(named(w)));
            too_deep.into_iter().chain(warnings).chain(notes)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;
    use crate::setup::{Dialect, Syntax};
    use crate::{JobSetup, Setup, ToolKind};
    use cad_values::Vec3;
    use solidcore_toolpath::{Move, Pass};

    fn op(name: &str, tool: Tool, moves: Vec<Move>) -> Op {
        Op { name: name.into(), tool, toolpath: Toolpath { passes: vec![Pass { moves }], ..Toolpath::default() } }
    }

    fn m(x: f64, y: f64, z: f64, rapid: bool) -> Move {
        Move { to: Vec3::new(x, y, z), rapid }
    }

    /// Two cutters that have had one name are two cutters, and a toolpath that still has its tool's
    /// old name needs no tool change.
    #[test]
    fn a_tool_change_goes_by_the_tool_not_its_name() {
        let tool =
            |id: &str, name: &str, diameter: f64| Tool { tool_id: Some(id.into()), library_name: Some(name.into()), diameter, ..Tool::default() };
        let cut = |x: f64| vec![m(x, 0.0, 5.0, true), m(x, 0.0, -1.0, false), m(x + 10.0, 0.0, -1.0, false)];
        let stops = |a: Tool, b: Tool| {
            let g = job_gcode(&[op("A", a, cut(0.0)), op("B", b, cut(20.0))], "Job", 5.0, None).unwrap();
            g.lines().filter(|l| l.trim() == "M0").count()
        };
        let one = tool("a", "Bit", 6.0);
        // The same tool, then one that was renamed between the two toolpaths: no stop.
        let same = stops(one.clone(), one.clone());
        assert_eq!(stops(one.clone(), tool("a", "Spiral", 6.0)), same);
        // Another tool under the first one's old name, and the same tool with another shape.
        assert_eq!(stops(one.clone(), tool("b", "Bit", 3.0)), same + 1);
        assert_eq!(stops(one.clone(), tool("b", "Bit", 6.0)), same + 1);
        assert_eq!(stops(one, tool("a", "Bit", 3.0)), same + 1);
        // Older toolpaths have no id: the name and the shape tell them apart.
        let old = |name: &str, diameter: f64| Tool { tool_id: None, ..tool("", name, diameter) };
        assert_eq!(stops(old("Bit", 6.0), old("Bit", 6.0)), same);
        assert_eq!(stops(old("Bit", 6.0), old("Bit", 3.0)), same + 1);
    }

    #[test]
    fn a_non_finite_feed_is_refused_naming_the_operation() {
        // The operations' `> 0` checks let `+inf` through, and the writer must not put `Finf` in the
        // program.
        let bad = Tool { feed: f64::INFINITY, ..Tool::default() };
        let ops = vec![op("Profile 1", bad, vec![m(0.0, 0.0, 0.0, false)])];
        let e = job_gcode(&ops, "t", 5.0, None).unwrap_err();
        assert!(e.0.contains("Profile 1"), "{}", e.0);
        // A finite feed writes; the plunge feed is checked the same way.
        let ops = vec![op("Profile 1", Tool::default(), vec![m(0.0, 0.0, 0.0, false)])];
        assert!(job_gcode(&ops, "t", 5.0, None).is_ok());
        let bad = Tool { plunge_feed: f64::NAN, ..Tool::default() };
        let ops = vec![op("Pocket 2", bad, vec![m(0.0, 0.0, 0.0, false)])];
        assert!(job_gcode(&ops, "t", 5.0, None).unwrap_err().0.contains("Pocket 2"));
    }

    #[test]
    fn a_non_finite_speed_is_refused_naming_the_operation() {
        // `M3 SNaN` and `M3 Sinf`.
        for rpm in [f64::NAN, f64::INFINITY] {
            let bad = Tool { rpm, ..Tool::default() };
            let ops = vec![op("Profile 1", bad, vec![m(0.0, 0.0, 0.0, false)])];
            let e = job_gcode(&ops, "t", 5.0, None).unwrap_err();
            assert!(e.0.contains("Profile 1"), "{}", e.0);
        }
    }

    #[test]
    fn a_non_finite_safe_height_is_refused() {
        // `G0 Zinf`, through `job_gcode`'s argument and through a post.
        let ops = vec![op("Profile 1", Tool::default(), vec![m(0.0, 0.0, 0.0, false)])];
        let e = job_gcode(&ops, "t", f64::INFINITY, None).unwrap_err();
        assert!(e.0.contains("safe height"), "{}", e.0);
        let post = Post { safe_z: f64::NAN, ..Post::plain(5.0) };
        assert!(job_gcode_post(&ops, "t", &post, None).is_err());
    }

    #[test]
    fn a_non_finite_move_coordinate_is_refused_naming_the_operation() {
        // `G1 ZNaN F300`; X and Y the same.
        let ops = vec![op("Profile 1", Tool::default(), vec![m(0.0, 0.0, f64::NAN, false)])];
        assert!(job_gcode(&ops, "t", 5.0, None).unwrap_err().0.contains("Profile 1"));
        let ops = vec![op("Pocket 2", Tool::default(), vec![m(f64::NAN, 0.0, -1.0, false)])];
        assert!(job_gcode(&ops, "t", 5.0, None).unwrap_err().0.contains("Pocket 2"));
    }

    #[test]
    fn a_non_finite_dwell_is_refused_naming_the_operation() {
        // The drill dwell: a `G4 PNaN` at the bottom of a hole.
        let mut ops = vec![op("Drill 1", Tool::default(), vec![m(0.0, 0.0, -1.0, false)])];
        ops[0].toolpath.dwell_s = f64::NAN;
        let e = job_gcode(&ops, "t", 5.0, None).unwrap_err();
        assert!(e.0.contains("Drill 1"), "{}", e.0);
    }

    #[test]
    fn a_non_finite_home_is_refused() {
        // `G0 XNaN Y0.0000`.
        let post = Post { home: Some(Vec3::new(f64::NAN, 0.0, 0.0)), ..Post::plain(5.0) };
        let ops = vec![op("Profile 1", Tool::default(), vec![m(0.0, 0.0, 0.0, false)])];
        let e = job_gcode_post(&ops, "t", &post, None).unwrap_err();
        assert!(e.0.contains("home"), "{}", e.0);
    }

    #[test]
    fn a_non_finite_spindle_wait_is_refused() {
        // `G4 Pinf`.
        let post = Post { spindle_delay_s: f64::INFINITY, ..Post::plain(5.0) };
        let ops = vec![op("Profile 1", Tool::default(), vec![m(0.0, 0.0, 0.0, false)])];
        let e = job_gcode_post(&ops, "t", &post, None).unwrap_err();
        assert!(e.0.contains("spindle wait"), "{}", e.0);
    }

    #[test]
    fn the_m6_flag_has_one_source() {
        // The carry-note: `Dialect::has_m6` (what `MachineSetup::check` reads) and
        // `Dialect::syntax().m6` (what the post reads) cannot disagree.
        for d in Dialect::ALL {
            assert_eq!(d.syntax().m6, d.has_m6(), "{}", d.name());
        }
        assert!(Dialect::Grbl.has_m6() && !Dialect::Marlin.has_m6());
    }

    /// A drill dwells at the bottom of each hole, and after every peck when asked; the time the
    /// program takes counts each dwell.
    #[test]
    fn a_drill_dwells_after_every_peck_when_asked() {
        let drill = Tool { kind: ToolKind::Drill, diameter: 3.0, ..Tool::default() };
        let pecks =
            vec![m(5.0, 5.0, 1.0, true), m(5.0, 5.0, -1.0, false), m(5.0, 5.0, -0.5, true), m(5.0, 5.0, -0.5, true), m(5.0, 5.0, -2.0, false)];
        let mut ops = vec![op("Drill 1", drill, pecks)];
        ops[0].toolpath.dwell_s = 0.5;
        let dwells = |ops: &[Op]| job_gcode(ops, "t", 5.0, None).unwrap().matches("G4 ").count();
        assert_eq!(dwells(&ops), 1, "at the bottom alone");
        ops[0].toolpath.dwell_each_peck = true;
        assert_eq!(dwells(&ops), 2, "after each of the two pecks");
        // An end mill drills the same holes, and dwells the same.
        ops[0].tool.kind = ToolKind::EndMill;
        assert_eq!(dwells(&ops), 2);
        // No dwell time, no dwell, whichever way.
        ops[0].toolpath.dwell_s = 0.0;
        assert_eq!(dwells(&ops), 0);
    }

    #[test]
    fn dwells_are_spelt_by_the_syntax() {
        let grbl = Syntax::GRBL;
        assert_eq!(grbl.dwell_code(0.5, 2), "G4 P0.50");
        let ms = Syntax { dwell: solidcore_toolpath::DwellWord::PMillis, ..Syntax::GRBL };
        assert_eq!(ms.dwell_code(0.5, 2), "G4 P500");
        let s = Syntax { dwell: solidcore_toolpath::DwellWord::SSeconds, ..Syntax::GRBL };
        assert_eq!(s.dwell_code(0.5, 2), "G4 S0.50");
    }

    #[test]
    fn comments_lose_their_brackets_and_line_breaks() {
        assert_eq!(comment_text("a (b) c\nd"), "a b c d");
    }

    #[test]
    fn a_cut_past_the_bed_or_off_the_material_is_warned_about() {
        // check_against. Material 300x200x18 at the design origin; a cut to -20 mm is 2 mm into the
        // bed; a cut at X 350 is outside.
        let job = JobSetup::default();
        let deep = op("Profile 1", Tool::default(), vec![m(10.0, 10.0, -20.0, false)]);
        let notes = check_against(&[deep], &job);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].text.contains("2.00 mm into the bed"), "{:?}", notes[0]);
        let outside = op("Pocket 1", Tool::default(), vec![m(350.0, 10.0, -1.0, false)]);
        let notes = check_against(&[outside], &job);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].text.contains("goes outside the material"), "{:?}", notes[0]);
        // Inside, and not deeper than the material: no warnings. Rapids do not count.
        let ok = op("Engrave 1", Tool::default(), vec![m(299.0, 199.0, -1.0, false), m(350.0, 350.0, 5.0, true)]);
        assert!(check_against(&[ok], &job).is_empty());
        assert!(check_against(&[], &job).is_empty());
    }

    #[test]
    fn a_cut_deeper_than_the_tool_is_warned_about_with_its_warnings() {
        // check_tools: a 10 mm flute length cut to 12 mm; then the toolpath's own warnings, with
        // the operation's name in front.
        let tool = Tool { flute_length: 10.0, ..Tool::default() };
        let mut deep = op("Profile 1", tool, vec![m(0.0, 0.0, -12.0, false)]);
        deep.toolpath.warnings = vec!["the tabs were skipped".into()];
        deep.toolpath.notes = vec!["the lead is shorter".into()];
        let notes = check_tools(&[deep]);
        assert_eq!(notes.len(), 3);
        assert!(notes[0].text.contains("cuts 12.00 mm deep") && notes[0].text.contains("only reaches 10.00 mm"), "{:?}", notes[0]);
        assert_eq!(notes[1], Check::serious("Profile 1: the tabs were skipped"));
        assert_eq!(notes[2], Check::note("Profile 1: the lead is shorter"));
        // Shallow enough: only the operation's warnings.
        let shallow = op("Profile 1", Tool { flute_length: 20.0, ..Tool::default() }, vec![m(0.0, 0.0, -12.0, false)]);
        assert!(check_tools(&[shallow]).is_empty());
    }

    #[test]
    fn the_estimate_covers_the_cut_and_counts_the_stops() {
        // estimate_ops, hand-checked: a 60 mm feed move at 600 mm/min is 6 s; the M0 pauses for the
        // two tool changes are stops, not time. The port writes without placement (the module
        // header), so this is the side-1 reading of the defaults.
        let setup = Setup::default();
        let ops = vec![
            op(
                "Profile 1",
                Tool { feed: 600.0, plunge_feed: 300.0, rpm: 18000.0, number: Some(1), ..Tool::default() },
                vec![m(0.0, 0.0, 0.0, false), m(60.0, 0.0, 0.0, false)],
            ),
            op(
                "Pocket 1",
                Tool { feed: 600.0, plunge_feed: 300.0, rpm: 18000.0, number: Some(2), ..Tool::default() },
                vec![m(10.0, 10.0, -1.0, false), m(70.0, 10.0, -1.0, false)],
            ),
        ];
        let e = estimate_ops(&ops, &setup).unwrap();
        // Two 60 mm cuts at 600 mm/min: 12 s of cutting, plus the plunges and the rapids between
        // (short); the estimate is at least the cutting, and no machine could take twice it.
        assert!(e.seconds > 12.0 && e.seconds < 30.0, "{}", e.seconds);
        assert_eq!(e.stops, 1, "one M0 between the two tools");
        // A non-finite feed refuses here too, with the same message.
        let bad = vec![op("Profile 1", Tool { feed: f64::INFINITY, ..Tool::default() }, vec![m(0.0, 0.0, 0.0, false)])];
        assert!(estimate_ops(&bad, &setup).is_err());
    }

    #[test]
    fn the_panel_estimate_and_the_file_agree_without_a_machine_setup() {
        // The panel's times come from `estimate_ops`, built on `Post::from_setup`; the file's head
        // estimate from the writer's program, built on `Post::for_side`. A design with no Machine
        // Setup must read the same either way: the default home is in `from_setup` now, so both
        // count the start and return moves.
        let job = JobSetup { width: 100.0, height: 50.0, thickness: 18.0, ..JobSetup::default() };
        let setup = Setup { job: Some(job), ..Setup::default() };
        let ops = vec![op("Profile 1", Tool { feed: 600.0, ..Tool::default() }, vec![m(0.0, 0.0, 0.0, false), m(60.0, 0.0, 0.0, false)])];
        let without = estimate_ops(&ops, &setup).unwrap();
        let with = estimate_ops(&ops, &Setup { machine: Some(setup.machine_or_default()), ..setup }).unwrap();
        assert_eq!(without.seconds, with.seconds, "the panel and the file read the same program");
        assert_eq!(without.stops, with.stops);
        // Both count the home moves: a program with none is the shorter reading.
        let plain = estimate_ops(&ops, &Setup::default()).unwrap();
        assert!(without.seconds > plain.seconds, "the home moves are counted: {} vs {}", without.seconds, plain.seconds);
    }

    // The laser writer's tests: the program's shape (no Z, power scaled off the setup's S), circles
    // as arcs, and the air-assist codes. The geometry's own tests run in solidcore's `laser.rs`;
    // the router-tool refusal runs in `compute`'s check.

    fn laser_square(w: f64) -> solidcore_toolpath::Region {
        use cad_geom::ring::Ring;
        use cad_values::Vec2;
        let v = |x: f64, y: f64| Vec2::new(x, y);
        solidcore_toolpath::Region { outer: Ring::new(vec![v(0.0, 0.0), v(w, 0.0), v(w, w), v(0.0, w)]), holes: vec![] }
    }

    fn laser(passes: u32) -> Tool {
        Tool { kind: ToolKind::Laser, diameter: 0.2, feed: 600.0, power_pct: 80.0, passes, ..Tool::default() }
    }

    fn laser_params(passes: u32) -> crate::LaserParams {
        crate::LaserParams { tool: laser(passes), ..crate::LaserParams::default() }
    }

    /// The ops `compute` makes of one region and laser parameters, as the app makes them.
    fn laser_ops(region: solidcore_toolpath::Region, params: &crate::LaserParams) -> Vec<Op> {
        use crate::compute::{Geometry, compute};
        compute(&crate::Kind::LaserProfile(params.clone()), "Laser Profile 1", &Geometry::Regions(&[region])).unwrap()
    }

    #[test]
    fn the_program_never_moves_z_and_scales_power() {
        let ops = laser_ops(laser_square(20.0), &laser_params(2));
        let g = laser_gcode(&ops, "test", &LaserSetup::default(), &[]).unwrap();
        assert!(g.contains("LASER program"));
        assert!(g.contains("M17\nM4 S0\n"));
        // 80% of 1000.
        assert!(g.contains(" S800 F600"));
        let code: Vec<&str> = g.lines().filter(|l| !l.starts_with('(')).collect();
        assert!(!code.iter().any(|l| l.contains('Z')), "{g}");
        assert!(!code.iter().any(|l| l.starts_with("M3 ") || l.contains("M0") || l.contains("M6")));
        assert!(g.trim_end().ends_with("M5 S0\nG0 X0 Y0\nM2"));
        assert!(g.contains("Estimated"), "{g}");
    }

    #[test]
    fn circles_become_arcs() {
        use cad_geom::ring::Ring;
        let n = 400;
        // The 400-point circle (std trig, the scoped allow as the golden builder's disc).
        #[allow(clippy::disallowed_methods)]
        let circle: Vec<cad_values::Vec2> = (0..n)
            .map(|k| {
                let t = k as f64 / n as f64 * std::f64::consts::TAU;
                cad_values::Vec2::new(30.0 + 10.0 * t.cos(), 30.0 + 10.0 * t.sin())
            })
            .collect();
        let region = solidcore_toolpath::Region { outer: Ring::new(circle), holes: vec![] };
        let params = crate::LaserParams { side: crate::Side::On, ..laser_params(1) };
        let ops = laser_ops(region, &params);
        let g = laser_gcode(&ops, "c", &LaserSetup::default(), &[]).unwrap();
        let arcs = g.lines().filter(|l| l.starts_with("G2 ") || l.starts_with("G3 ")).count();
        let lines = g.lines().filter(|l| l.starts_with("G1 ")).count();
        assert!((1..=4).contains(&arcs) && lines < 10, "arcs {arcs}, lines {lines}\n{g}");
    }

    /// Small arcs of 150 degrees in an inch program, 3,000 of them at places that round every way: each one written
    /// has its two radii within the 0.004 mm the writer keeps to (some would be further apart without
    /// it), and all but a few are still arcs.
    #[test]
    fn small_inch_arcs_are_written_whole_or_as_lines() {
        for (units, mm) in [(crate::setup::Units::Inch, 25.4), (crate::setup::Units::Mm, 1.0)] {
            let post = Post { units, arcs: true, ..Post::from_setup(&crate::setup::Setup::default(), 5.0) };
            let (mut arcs, mut worst) = (0, 0.0f64);
            for k in 0..3000u32 {
                let (cx, cy) = (f64::from(k) * 0.01371, f64::from(k) * 0.00733);
                let moves = (0..=30)
                    .map(|s| {
                        let (sin, cos) = cad_geom::det::sin_cos((f64::from(k) * 0.37 + f64::from(s) * 5.0).to_radians());
                        m(cx + 0.5 * cos, cy + 0.5 * sin, -0.3, s == 0)
                    })
                    .collect();
                let g = job_gcode_post(&[op("Arc", Tool::default(), moves)], "arcs", &post, None).unwrap();
                let (mut x, mut y) = (0.0, 0.0);
                for l in g.lines().filter(|l| l.starts_with('G')) {
                    let word = |c: char| l.split_whitespace().find_map(|t| t.strip_prefix(c)).and_then(|t| t.parse::<f64>().ok());
                    let (nx, ny) = (word('X').unwrap_or(x), word('Y').unwrap_or(y));
                    if let (Some(i), Some(j)) = (word('I'), word('J')) {
                        arcs += 1;
                        let (ex, ey) = (nx - x - i, ny - y - j);
                        let (at_start, at_end) = ((i * i + j * j).sqrt(), (ex * ex + ey * ey).sqrt());
                        worst = worst.max((at_start - at_end).abs() * mm);
                    }
                    (x, y) = (nx, ny);
                }
            }
            assert!(worst < 0.00401, "{units:?}: {worst} mm apart");
            assert!(arcs >= 2900, "{units:?}: {arcs} arcs");
        }
    }

    #[test]
    fn air_assist_codes_only_when_set() {
        let params = crate::LaserParams { tool: Tool { air_assist: true, ..laser(1) }, ..crate::LaserParams::default() };
        let ops = laser_ops(laser_square(10.0), &params);
        assert!(!laser_gcode(&ops, "t", &LaserSetup::default(), &[]).unwrap().contains("M8"));
        let g = laser_gcode(
            &ops,
            "t",
            &LaserSetup { air_assist_codes: true, enable_steppers: false, dynamic_power: false, ..LaserSetup::default() },
            &[],
        )
        .unwrap();
        assert!(g.contains("M8") && g.contains("M9") && g.contains("M3 S0") && !g.contains("M17"));
    }

    #[test]
    fn the_preflight_header_names_the_machines_assumptions() {
        // The file's machine assumptions are stated in the file, with the design's own S.
        let ops = laser_ops(laser_square(20.0), &laser_params(1));
        let g = laser_gcode(&ops, "test", &LaserSetup::default(), &[]).unwrap();
        assert!(g.contains("PREFLIGHT - what must be true of the machine"), "{g}");
        assert!(g.contains("in laser mode, $32=1"), "{g}");
        assert!(g.contains("must be S1000 - this file's full power"), "{g}");
        assert!(g.contains("M4, power following speed, must be supported"), "{g}");
        // A static-power setup states its own S and asks for no M4.
        let ls = LaserSetup { s_max: 255.0, dynamic_power: false, ..LaserSetup::default() };
        let g = laser_gcode(&ops, "test", &ls, &[]).unwrap();
        assert!(g.contains("must be S255 - this file's full power"), "{g}");
        assert!(!g.contains("M4"), "{g}");
        // The header is comments only: the program's own lines start where they did.
        let code: Vec<&str> = g.lines().filter(|l| !l.starts_with('(')).collect();
        assert_eq!(code.first(), Some(&"G21 G90 G17"), "{g}");
        // No comment line runs past 80 columns: GRBL's serial receive buffer is 128 bytes and a
        // sender streaming whole lines can stall on a longer one.
        assert!(g.lines().all(|l| !l.starts_with('(') || l.len() <= 80), "{g}");
    }
}
