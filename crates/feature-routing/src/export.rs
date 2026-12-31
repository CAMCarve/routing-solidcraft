//! Export planning: which G-code files a job's toolpaths become, and what each is named.
//!
//! [`file_plan`] splits a job's operations into runs — a file per toolpath, per run of one tool, or
//! one for the whole job — and names each file (numbering, a side's prefix, repeat marks, the
//! controller's extension); [`require_job`] is the export's Job Setup gate; [`Split`] is the
//! choice's spelling. Writing the files (a folder or a .zip) is the export command's I/O, through
//! `crates/io`: the planner returns (name, text) pairs, not bytes.
//!
//! [`export_files`] takes both sides. A side-2 toolpath arrives already turned over (its sources
//! are mirrored before it is computed), so [`place_side`] only moves it. A file of nothing but
//! lasers is written by [`laser_gcode`], with [`material_comment`], and [`lasers_within`] refuses a
//! laser's cut that runs past the material, where a router's is only warned about.

use std::collections::BTreeMap;
use std::ops::Range;

use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};
use solidcore_toolpath::{Toolpath, merged_order};

use crate::checks::{Check, check_lasers};

use crate::drill_bank::DrillHead;
use crate::gcode::{Op, check_against, check_tools, job_gcode_notes, laser_gcode};
use crate::rounding::{check_rotary, rotary_can_turn};
use crate::setup::{JobSetup, MachineSetup, Post, Setup, Side, ToolChange};
use crate::{RoutingError, err};

/// A laser program's file extension.
const LASER_EXTENSION: &str = "gcode";

/// How an export splits the toolpaths into files.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Split {
    /// A file for each toolpath, named after it.
    Toolpath,
    /// A file for each run of one tool in cutting order, named after the toolpaths in it.
    Tool,
    /// One file for the whole job (pausing at each tool change), named as the export says.
    Job,
}

impl Split {
    /// From the export's "files" choice (the command's schema); `""` and whitespace are the
    /// default, Toolpath.
    pub fn parse(s: &str) -> Result<Split, RoutingError> {
        match s.trim() {
            "toolpath" | "" => Ok(Split::Toolpath),
            "tool" => Ok(Split::Tool),
            "job" => Ok(Split::Job),
            other => err(format!("unknown choice {other}: toolpath, tool or job")),
        }
    }
}

/// A Job Setup, set and sound: without one there is no X0 Y0 on the material, and the program
/// would run in the design's own coordinates (a part drawn round the origin goes off the bed).
pub fn require_job(setup: &Setup) -> Result<(), RoutingError> {
    let Some(job) = &setup.job else {
        return err("this design has no Job Setup: set the material's size and where X0 Y0 is (Job Setup), then export");
    };
    job.check().map_err(|e| RoutingError(format!("the Job Setup isn't valid ({e}): fix it in Job Setup, then export")))
}

/// One side's files: each file's name, what it holds (its toolpaths' names, or the job's) and the
/// operations in it, by index. `ops` holds each operation's toolpath name, a key equal for the
/// operations one cutter does, and its laser-ness, in cutting order. A toolpath or tool file is
/// named "<job> - <number> <toolpaths>": the job's name first, so two designs' files (a plugin
/// names its toolpaths alike in each) never share a name in one folder. The number sorts them in
/// running order when `numbered` (and a side has more than one file); a double-sided job's files
/// say their side after the job's name ("<job> - side 2 - 1 Profile 1"). Names repeat only with
/// " (2)" after them (a toolpath can use two tools). They end in `.extension`, the controller's,
/// or [`LASER_EXTENSION`] for a laser's. Laser operations (the third of each op) never share a
/// file with router ones, whatever the split: the whole job becomes a file for each run of one
/// machine, the laser's named "<job> laser".
pub fn file_plan<T: PartialEq>(
    ops: &[(&str, T, bool)],
    split: Split,
    job_name: &str,
    numbered: bool,
    side: Option<Side>,
    extension: &str,
) -> Vec<(String, String, Vec<usize>)> {
    // Runs of operations that share a file, in cutting order.
    let mut runs: Vec<Vec<usize>> = Vec::new();
    for (i, (toolpath, tool, laser)) in ops.iter().enumerate() {
        let same = |j: usize| {
            ops.get(j).is_some_and(|o| o.2 == *laser)
                && match split {
                    Split::Toolpath => ops.get(j).is_some_and(|o| o.0 == *toolpath),
                    Split::Tool => ops.get(j).is_some_and(|o| o.1 == *tool),
                    Split::Job => true,
                }
        };
        match runs.last_mut() {
            Some(r) if r.last().is_some_and(|&j| same(j)) => r.push(i),
            _ => runs.push(vec![i]),
        }
    }
    let width = runs.len().to_string().len();
    let numbered = numbered && runs.len() > 1;
    let prefix = match side {
        Some(Side::Two) => "side 2 - ",
        Some(Side::One) => "side 1 - ",
        None => "",
    };
    let mut taken: Vec<String> = Vec::new();
    let mut files = Vec::new();
    for (k, run) in runs.into_iter().enumerate() {
        let laser = run.first().and_then(|&i| ops.get(i)).is_some_and(|o| o.2);
        let base = match split {
            Split::Job if laser => format!("{job_name} laser"),
            Split::Job => job_name.to_string(),
            _ => {
                let mut names: Vec<&str> = Vec::new();
                for &i in &run {
                    if let Some((n, _, _)) = ops.get(i)
                        && !names.contains(n)
                    {
                        names.push(n);
                    }
                }
                names.join(" + ")
            }
        };
        let number = if numbered { format!("{:0width$} ", k + 1) } else { String::new() };
        let stem = match split {
            Split::Job => format!("{prefix}{}", file_safe(&base)),
            _ => {
                let job: String = file_safe(job_name).chars().take(JOB_IN_NAME).collect();
                format!("{} - {prefix}{number}{}", job.trim_end(), file_safe(&base))
            }
        };
        let stem = within_bytes(&stem, STEM_BYTES);
        let extension = if laser { LASER_EXTENSION } else { extension };
        let mut name = format!("{stem}.{extension}");
        let mut again = 2;
        while taken.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
            name = format!("{stem} ({again}).{extension}");
            again += 1;
        }
        taken.push(name.clone());
        files.push((name, base, run));
    }
    files
}

/// Each operation's toolpath name (`names`), with its role after it where its toolpath cuts with
/// more than one cutter (`cutters`, one key per cutter), for files written one per tool: an
/// operation `compute` named as clearing or roughing is "<name> (Rough)", the rest "<name>
/// (Finish)", numbered where a toolpath has several cutters in one role ("(Rough 1)", "(Rough 2)").
/// A toolpath cut by one cutter keeps its name.
fn with_roles(names: &[String], ops: &[Op], cutters: &[Option<usize>]) -> Vec<String> {
    let rough: Vec<bool> = names.iter().zip(ops).map(|(n, o)| roughs(n, &o.name)).collect();
    // Each toolpath's distinct cutters in cutting order: all of them, its finishes and its roughs.
    // A toolpath has a handful, so a list each is enough.
    let mut found: BTreeMap<&str, [Vec<Option<usize>>; 3]> = BTreeMap::new();
    for ((n, c), r) in names.iter().zip(cutters).zip(&rough) {
        let lists = found.entry(n.as_str()).or_default();
        for k in [0, 1 + usize::from(*r)] {
            if let Some(list) = lists.get_mut(k)
                && !list.contains(c)
            {
                list.push(*c);
            }
        }
    }
    names
        .iter()
        .zip(cutters)
        .zip(&rough)
        .map(|((name, cutter), r)| {
            let Some([all, finishes, roughs]) = found.get(name.as_str()) else { return name.clone() };
            if all.len() < 2 {
                return name.clone();
            }
            let (role, alike) = if *r { ("Rough", roughs) } else { ("Finish", finishes) };
            match alike.iter().position(|c| c == cutter) {
                Some(k) if alike.len() > 1 => format!("{name} ({role} {})", k + 1),
                _ => format!("{name} ({role})"),
            }
        })
        .collect()
}

/// Whether `compute` named operation `op` of toolpath `toolpath` as clearing or roughing for it:
/// read after the toolpath's own name (and an inlay's part), so a toolpath the user named
/// "Panel (roughing)" doesn't make its finish a rough.
fn roughs(toolpath: &str, op: &str) -> bool {
    let rest = op.strip_prefix(toolpath).unwrap_or(op);
    let rest = rest.strip_prefix(" - pocket").or_else(|| rest.strip_prefix(" - plug")).unwrap_or(rest);
    rest.starts_with(" (clearing") || rest == " (roughing)"
}

/// The most characters of the job's name a toolpath or tool file's name starts with.
const JOB_IN_NAME: usize = 60;
/// The most bytes of a file's name before its " (2)", " copy N" and extension: file systems take
/// 255, and those add at most about 30.
const STEM_BYTES: usize = 200;

/// `s` cut to at most `max` bytes, on a character's end, without a space or dot left at its end.
fn within_bytes(s: &str, max: usize) -> String {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end_matches([' ', '.']).to_string()
}

/// A file name part: letters, digits, spaces and a few marks; anything else (such as the / in
/// "1/4 in") becomes a dash.
fn file_safe(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || " .,_-+()".contains(c) { c } else { '-' }).collect();
    let t = t.trim().trim_matches('.').trim().to_string();
    if t.is_empty() { "toolpath".into() } else { t.chars().take(120).collect() }
}

/// Moves side-1 operations from design coordinates to the machine's.
pub fn place(ops: &mut [Op], job: &JobSetup) {
    place_side(ops, job, Side::One);
}

/// Moves one side's operations from design coordinates to the machine's: X0 Y0 at the Job Setup's
/// datum, Z0 on the face it names for that side. Side 2's operations were computed turned over, so
/// they are moved here, not mirrored. The shift is solidcore's. A laser's file never moves Z: its
/// heights say where the laser is off ([`solidcore_toolpath::laser_dark`]), so they stay as they are.
pub fn place_side(ops: &mut [Op], job: &JobSetup, side: Side) {
    let origin = job.origin();
    let up = job.z_shift_for(side);
    for op in ops {
        let up = if op.tool.is_laser() { 0.0 } else { up };
        op.toolpath.shift(Vec3::new(-origin.x, -origin.y, up));
    }
}

/// One G-code file of an export: its name, what it holds (its toolpaths' names, or the job's)
/// and the program.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportFile {
    /// The file's name, with the controller's extension.
    pub name: String,
    /// What it holds, as its title says.
    pub holds: String,
    /// The program.
    pub gcode: String,
}

/// A job's G-code files: `ops` (each with its toolpath's name and side, in cutting order, in design
/// coordinates, side 2's turned over) checked against the tools and the material, placed on the
/// machine, split into files as `split` says and written for the CNC Setup's controller, side
/// 1's files then side 2's on a double-sided job. Returns the files and the warnings, each side's
/// also opening its first file as comments; a laser file's machine assumptions are named in the
/// warnings once per export, as they are in the file's own head. A side-2 toolpath in a
/// single-sided job is refused: it would be cut on the wrong face.
pub fn export_files(
    ops: Vec<(String, Op, Side)>,
    setup: &Setup,
    split: Split,
    job_name: &str,
    numbered: bool,
) -> Result<(Vec<ExportFile>, Vec<Check>), RoutingError> {
    export_merged(ops, &[], setup, split, job_name, numbered)
}

/// [`export_files`] with merged toolpaths among `ops`, each under its merge's name: every range in
/// `shortest` is a merge's operations, all of one tool and side, cut by the shortest travel.
pub fn export_merged(
    ops: Vec<(String, Op, Side)>,
    shortest: &[Range<usize>],
    setup: &Setup,
    split: Split,
    job_name: &str,
    numbered: bool,
) -> Result<(Vec<ExportFile>, Vec<Check>), RoutingError> {
    require_job(setup)?;
    let Some(job) = &setup.job else {
        return err("this design has no Job Setup: set the material's size and where X0 Y0 is (Job Setup), then export");
    };
    if ops.is_empty() {
        return err("nothing to write: no toolpaths to export");
    }
    // Laser toolpaths must stay on the material, in the design's coordinates, before any of them is
    // placed.
    lasers_within(ops.iter().map(|(n, o, _)| (o, n.as_str())), job)?;
    // The job's machine: what it cannot cut is refused; what passes its declared limits is a
    // warning, and a limit not set is never checked.
    let machine = setup.machine_entry.as_ref();
    if let Some(m) = machine {
        machine_can_cut(ops.iter().map(|(n, o, _)| (o, n.as_str())), m, machine_name(setup, m))?;
    }
    let head = head_can_drill(&ops, setup)?;
    rotary_can_turn(ops.iter().map(|(n, o, _)| (o, n.as_str())), setup)?;
    if setup.machine_or_default().tool_change == ToolChange::M6 {
        one_tool_a_number(ops.iter().map(|(n, o, _)| (o, n.as_str())))?;
    }
    let double = job.double_sided();
    if !double && let Some((name, ..)) = ops.iter().find(|(_, _, side)| *side == Side::Two) {
        return err(format!(
            "{name} cuts side 2, but the job is single sided: make the Job Setup's job type double sided, or put the toolpath on side 1"
        ));
    }
    let sides: &[Side] = if double { &[Side::One, Side::Two] } else { &[Side::One] };
    let extension = setup.machine_or_default().dialect.syntax().extension;
    let mut files = Vec::new();
    let mut warnings = Vec::new();
    // The laser preflight is named once in the result however many laser files are written; each
    // laser file also carries it in its own head.
    let mut laser_preflight = false;
    if let Some(m) = machine {
        let all: Vec<&Op> = ops.iter().map(|(_, o, _)| o).collect();
        warnings.extend(machine_travel(&all, job, setup.machine_or_default().safe_z, m, machine_name(setup, m)));
        warnings.extend(machine_speeds(&all, m, machine_name(setup, m)));
    }
    for &side in sides {
        let on_side = || ops.iter().enumerate().filter(|(_, (_, _, s))| *s == side);
        let places: Vec<usize> = on_side().map(|(i, _)| i).collect();
        let (mut names, mut mine): (Vec<String>, Vec<Op>) = on_side().map(|(_, (n, o, _))| (n.clone(), o.clone())).unzip();
        let mut these = check_tools(&mine);
        these.extend(check_against(&mine, job));
        these.extend(check_lasers(&mine, setup));
        these.extend(check_rotary(&mine, setup));
        place_side(&mut mine, job, side);
        // The program moves the router's spindle: to where the head's first drill is on its hole.
        if let Some(h) = head {
            for o in mine.iter_mut().filter(|o| o.by_head()) {
                o.toolpath.shift(Vec3::new(-h.offset_x, -h.offset_y, 0.0));
            }
        }
        // After the checks, which look at whole operations.
        if !shortest.is_empty() {
            (names, mine) = by_shortest_travel(names, mine, &places, shortest, &mut these);
        }
        // The post carries the home itself: a design with no CNC Setup saved still gets the
        // default machine's home and return (`Post::from_setup`, owner 2026-12-16), the same post
        // the panel's estimate is built from, so the file's head estimate and the panel agree.
        let post = Post::for_side(setup, MachineSetup::default().safe_z, side);
        // Side 2's top is side 1's underside: what side 1 cut through to it is gone there too.
        let through: Vec<&(String, Op, Side)> =
            if side == Side::Two { ops.iter().filter(|(_, o, s)| *s == Side::One && !o.tool.is_laser()).collect() } else { Vec::new() };
        // Each operation's cutter is the first operation with the same one: a name can be shared.
        let cutter = |o: &Op| mine.iter().position(|first| first.tool.same_cutter(&o.tool));
        let cutters: Vec<Option<usize>> = mine.iter().map(cutter).collect();
        // A file for each tool says which of a toolpath's tools it holds: its rough and its finish.
        let in_files = if split == Split::Tool { with_roles(&names, &mine, &cutters) } else { names.clone() };
        let keyed: Vec<(&str, Option<usize>, bool)> =
            mine.iter().zip(&in_files).zip(&cutters).map(|((o, n), c)| (n.as_str(), *c, o.tool.is_laser())).collect();
        let plan = file_plan(&keyed, split, job_name, numbered && split != Split::Job, double.then_some(side), extension);
        let count = plan.len();
        let notes: Vec<String> = these.iter().map(|w| format!("{}: {}", if w.serious { "WARNING" } else { "NOTE" }, w.text)).collect();
        // What the side's files cut before this one, in the order they are cut: the material a
        // tool change in a later file finds gone.
        let mut cut_before: Vec<Op> = Vec::new();
        for (k, (name, holds, run)) in plan.into_iter().enumerate() {
            let part: Vec<Op> = run.iter().filter_map(|&i| mine.get(i).cloned()).collect();
            let mut title = holds.clone();
            if double {
                title.push_str(if side == Side::Two { ", side 2 (turned over)" } else { ", side 1" });
            }
            if count > 1 {
                title.push_str(&format!(", file {} of {count}", k + 1));
            }
            // The side's warnings go in its first file.
            let mut notes: Vec<String> = if k == 0 { notes.clone() } else { Vec::new() };
            if let Some(h) = head.filter(|_| part.iter().any(Op::by_head)) {
                notes.push(format!("NOTE: {}", h.said()));
            }
            notes.extend(crate::rounding::said(&part, post.rotary.word).map(|s| format!("NOTE: {s}")));
            let notes = &notes;
            // A file holds one machine's operations (`file_plan` keeps them apart): a laser's go to
            // the laser writer, with the material's position as a note.
            let gcode = if !part.is_empty() && part.iter().all(|o| o.tool.is_laser()) {
                let ls = setup.laser_or_default();
                // The file's head carries the preflight; the result names it once too, so a panel
                // or sender reading only the warnings cannot miss the machine's settings. With the
                // machine known, its declared `$30` is what the job's full power must match: a
                // mismatch is named with both numbers and the machine.
                let declared = machine.filter(|m| m.laser).map(|m| (machine_name(setup, m), m.laser_setup.s_max));
                if !laser_preflight {
                    laser_preflight = true;
                    warnings.push(match declared {
                        Some((name, s30)) if (s30 - ls.s_max).abs() > 1e-9 => Check::serious(format!(
                            "the job's full-power S ({}) disagrees with the `$30` ({}) of machine {name}: GRBL clamps S at $30, so every power percent would come out wrong. Set the job's full power to the machine's (CNC Setup), or correct the machine's $30",
                            ls.s_max, s30
                        )),
                        _ => Check::note(format!(
                            "the laser file assumes a GRBL-family controller in laser mode, $32=1, with $30 set to S{} - its full power; GRBL clamps S at $30, so a different $30 makes every power percent come out wrong",
                            ls.s_max
                        )),
                    });
                }
                let mut laser_notes: Vec<String> = notes.to_vec();
                if let Some((name, s30)) = declared {
                    laser_notes.push(format!("machine: {name}, declared $30 = S{s30}"));
                }
                laser_notes.push(material_comment(job));
                laser_gcode(&part, &title, &ls, &laser_notes)?
            } else {
                let at = change_spot_for(&part, &cut_before, &post, job, head.map(|h| Vec2::new(h.offset_x, h.offset_y)), &through)?;
                job_gcode_notes(&part, &title, &Post { change_spot: at, ..post.clone() }, None, notes)?
            };
            cut_before.extend(part.into_iter().filter(|o| !o.tool.is_laser()));
            files.push(ExportFile { name, holds, gcode });
        }
        warnings.extend(these);
    }
    Ok((files, warnings))
}

/// Where a file's tool changes happen: the CNC Setup's spot (`Post::change_spot`) when nothing cut
/// before the change has cut it, so the new tool is zeroed on the material's own top. A spot off
/// the material, or one that a cut before the file's last change passes over (the cutter's whole
/// width) — in this file or one cut before it on the side (`cut_before`) — refuses the export,
/// naming the toolpath. What a tool cuts after its change is no matter: it was zeroed first. A
/// file of one tool changes none by a pause; with M6 every tool, the first too, is loaded at the
/// spot. Work that turns has no fixed place on its top, so the change stays where the cut ended.
/// `part` and `cut_before` are placed (machine X and Y); a drill head's operations move its
/// spindle, `head` from the first drill. `through`: on side 2, side 1's operations (in the
/// design), whose cuts through the material leave a hole in side 2's top.
fn change_spot_for(
    part: &[Op],
    cut_before: &[Op],
    post: &Post,
    job: &JobSetup,
    head: Option<Vec2>,
    through: &[&(String, Op, Side)],
) -> Result<Option<Vec2>, RoutingError> {
    let Some(spot) = post.change_spot else { return Ok(None) };
    let spindle: Vec<&Op> = part.iter().filter(|o| !o.tool.is_laser()).collect();
    // The file's last change: its first tool with M6, else each new cutter.
    let last = (0..spindle.len()).rfind(|&k| match k.checked_sub(1).and_then(|j| spindle.get(j)) {
        Some(prev) => !prev.tool.same_cutter(&spindle[k].tool),
        None => post.tool_change == ToolChange::M6,
    });
    let Some(last) = last else { return Ok(Some(spot)) };
    if spindle.iter().any(|o| o.toolpath.turning.is_some()) {
        return Ok(None);
    }
    let origin = job.origin();
    let corner = job.rectangle().min - origin;
    let (lo, hi) = (corner, job.rectangle().max - origin);
    let (inx, iny) = (spot.x - corner.x, spot.y - corner.y);
    let said = format!("the tool change spot ({inx:.1} mm, {iny:.1} mm in from the material's front-left corner)");
    if !(spot.x >= lo.x - 1e-6 && spot.x <= hi.x + 1e-6 && spot.y >= lo.y - 1e-6 && spot.y <= hi.y + 1e-6) {
        return err(format!(
            "{said} is off the material ({:.1} x {:.1} mm): move it onto the material in CNC Setup, or turn the tool change spot off",
            hi.x - lo.x,
            hi.y - lo.y
        ));
    }
    for o in cut_before.iter().chain(spindle[..last].iter().copied()) {
        let shift = if o.by_head() { head.unwrap_or(Vec2::new(0.0, 0.0)) } else { Vec2::new(0.0, 0.0) };
        let near = std::iter::once(Vec2::new(0.0, 0.0))
            .chain(o.toolpath.also_at.iter().copied())
            .any(|by| cuts_within(&o.toolpath, spot - shift - by, o.tool.radius(), post.surface_z));
        if near {
            return err(format!(
                "{} cuts over {said}, so the new tool would be zeroed on material already cut away: move the spot in CNC Setup to a place no toolpath cuts, or turn the tool change spot off",
                o.name
            ));
        }
    }
    // Side 1's cuts in the design, the spot turned over onto side 1's frame: a cut through the
    // whole thickness under it is a hole in side 2's top.
    if let Some(turn) = job.turn_for(Side::Two).filter(|_| !through.is_empty()) {
        let at = turn.point(spot + origin);
        let bottom = -job.thickness + 2e-6;
        for (name, o, _) in through {
            let near = std::iter::once(Vec2::new(0.0, 0.0))
                .chain(o.toolpath.also_at.iter().copied())
                .any(|by| cuts_within(&o.toolpath, at - by, o.tool.radius(), bottom));
            if near {
                return err(format!(
                    "{name} cuts through on side 1 under {said} of side 2, so the new tool would be zeroed over a hole: move the spot in CNC Setup to a place no toolpath cuts, or turn the tool change spot off"
                ));
            }
        }
    }
    Ok(Some(spot))
}

/// Whether a toolpath's cutter, `radius` wide round its centre, reaches `at` (seen from above)
/// anywhere below `surface` (machine Z of the material's top).
fn cuts_within(toolpath: &Toolpath, at: Vec2, radius: f64, surface: f64) -> bool {
    let below = |p: Vec3| p.z < surface - 1e-6;
    let reach = radius + 1e-6;
    let flat = |p: Vec3| Vec2::new(p.x, p.y);
    toolpath.passes.iter().any(|pass| {
        let mut prev: Option<Vec3> = None;
        pass.moves.iter().any(|m| {
            let q = m.to;
            let hit = match prev {
                Some(p) => (below(p) || below(q)) && segment_distance(at, flat(p), flat(q)) <= reach,
                None => below(q) && flat(q).distance(at) <= reach,
            };
            prev = Some(q);
            hit
        })
    })
}

/// How far `p` is from the segment `a`–`b`.
fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let len2 = ab.x * ab.x + ab.y * ab.y;
    let t = if len2 > 0.0 { (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len2).clamp(0.0, 1.0) } else { 0.0 };
    Vec2::new(a.x + ab.x * t, a.y + ab.y * t).distance(p)
}

/// Each of the `shortest` runs of `ops` (named by `places`, their places in the whole export) in the
/// order of the shortest travel: an operation for each stretch of one toolpath, under its name. A
/// run of too many pieces stays as listed, and `said` says so.
fn by_shortest_travel(
    names: Vec<String>,
    ops: Vec<Op>,
    places: &[usize],
    shortest: &[Range<usize>],
    said: &mut Vec<Check>,
) -> (Vec<String>, Vec<Op>) {
    let run_of = |i: usize| places.get(i).and_then(|p| shortest.iter().position(|r| r.contains(p)));
    let (mut out_names, mut out): (Vec<String>, Vec<Op>) = (Vec::new(), Vec::new());
    let mut i = 0;
    while let (Some(op), Some(name)) = (ops.get(i), names.get(i)) {
        let run = run_of(i);
        let end = (i + 1..ops.len()).find(|&j| run.is_none() || run_of(j) != run).unwrap_or(ops.len());
        let group = ops.get(i..end).unwrap_or_default();
        i = end;
        // From where the tool is by then; the first cut of all starts at X0 Y0.
        let last = out.last().and_then(|o: &Op| o.toolpath.passes.last()).and_then(|p| p.moves.last());
        let from = last.map_or(Vec2::new(0.0, 0.0), |m| Vec2::new(m.to.x, m.to.y));
        let paths: Vec<(&Toolpath, f64)> = group.iter().map(|o| (&o.toolpath, o.tool.diameter / 2.0)).collect();
        let order = if group.len() > 1 { merged_order(&paths, from) } else { None };
        if group.len() > 1 && order.is_none() {
            said.push(Check::note(format!(
                "{name} has too many separate cuts to order by the shortest travel: its toolpaths are cut one after another"
            )));
        }
        match order {
            Some(order) => {
                for piece in order {
                    let Some(whole) = group.get(piece.toolpath) else { continue };
                    let toolpath = whole.toolpath.passes_in(piece.passes);
                    out_names.push(name.clone());
                    out.push(Op { name: whole.name.clone(), tool: whole.tool.clone(), toolpath });
                }
            }
            None if group.len() > 1 => {
                out_names.extend(std::iter::repeat_n(name.clone(), group.len()));
                out.extend(group.iter().cloned());
            }
            None => {
                out_names.push(name.clone());
                out.push(op.clone());
            }
        }
    }
    (out_names, out)
}

/// With M6 tool changes a tool number picks the tool in the machine's changer, so two tools under
/// one number are refused: the changer would load the first for both.
fn one_tool_a_number<'a>(ops: impl IntoIterator<Item = (&'a Op, &'a str)>) -> Result<(), RoutingError> {
    let mut seen: Vec<(u32, &Op, &str)> = Vec::new();
    for (o, toolpath) in ops {
        let Some(number) = o.tool.number.filter(|_| !o.tool.is_laser()) else { continue };
        match seen.iter().find(|(n, ..)| *n == number) {
            Some((_, first, before)) if !first.tool.same_cutter(&o.tool) => {
                return err(format!(
                    "{before} cuts with {} and {toolpath} with {}, but both are tool {number}, and the machine changes tools by number (M6): give one of them another number, or pick the tool again in the toolpath",
                    first.tool.name(),
                    o.tool.name()
                ));
            }
            Some(_) => {}
            None => seen.push((number, o, toolpath)),
        }
    }
    Ok(())
}

/// The job's machine as the export names it: the name the job holds, else the machine's own.
pub(crate) fn machine_name<'a>(setup: &'a Setup, m: &'a crate::Machine) -> &'a str {
    setup.machine_name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&m.name)
}

/// The drill head of the job's machine, when a toolpath of `ops` is drilled by one. Refused without
/// one, or with another than the toolpath is for: its drills would go down beside the holes. So is
/// a tool both the head and the router's spindle would cut with, which no tool change would part.
fn head_can_drill(ops: &[(String, Op, Side)], setup: &Setup) -> Result<Option<crate::MachineHead>, RoutingError> {
    let mut found = None;
    for (toolpath, o, _) in ops.iter().filter(|(_, o, _)| o.by_head()) {
        let Some(m) = &setup.machine_entry else {
            return err(format!("{toolpath} is drilled by a drill head: pick the machine that has it (CNC Setup), then export"));
        };
        let name = machine_name(setup, m);
        let Some(h) = &m.drill_bank else {
            return err(format!("{toolpath} is drilled by a drill head, but the machine {name} has none: set it in the machine, or use Drilling"));
        };
        if let Some(why) = DrillHead::of(&o.toolpath).and_then(|head| h.cannot_drill(&head)) {
            return err(format!("{toolpath} can't be drilled by the machine {name}: {why}. Set the toolpath's head to the machine's"));
        }
        if let Some((other, ..)) = ops.iter().find(|(_, x, _)| !x.by_head() && x.tool.same_cutter(&o.tool)) {
            return err(format!(
                "{toolpath} is drilled by the drill head and {other} by the router's spindle, but both use the tool {}: give the head's drills a tool of their own",
                o.tool.name()
            ));
        }
        found = Some(*h);
    }
    Ok(found)
}

/// Refuses a router toolpath on a machine with no spindle and a laser toolpath on one with no
/// laser, naming the toolpath and the machine.
fn machine_can_cut<'a>(ops: impl IntoIterator<Item = (&'a Op, &'a str)>, m: &crate::Machine, name: &str) -> Result<(), RoutingError> {
    for (o, toolpath) in ops {
        if o.tool.is_laser() && !m.laser {
            return err(format!(
                "{toolpath} is a laser toolpath, but the machine {name} has no laser: pick a machine with one (CNC Setup), or leave the toolpath out of the export"
            ));
        }
        if !o.tool.is_laser() && !m.spindle {
            return err(format!(
                "{toolpath} is a router toolpath, but the machine {name} has no spindle: pick a machine with one (CNC Setup), or leave the toolpath out of the export"
            ));
        }
    }
    Ok(())
}

/// Warnings for what goes past the machine's declared limits: the material or the toolpaths' reach
/// larger than its travel. A limit the machine does not declare is never checked; each warning
/// names the machine.
pub(crate) fn machine_travel(ops: &[&Op], job: &JobSetup, clearance: f64, m: &crate::Machine, name: &str) -> Vec<Check> {
    let mut out = Vec::new();
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for o in ops {
        // Where the router's spindle is while the head drills.
        let by = m.drill_bank.filter(|_| o.by_head()).map_or(Vec2::new(0.0, 0.0), |h| h.offset());
        if let Some([low, high]) = o.toolpath.reach(by) {
            for i in 0..3 {
                lo[i] = lo[i].min(low[i]);
                hi[i] = hi[i].max(high[i]);
            }
        }
    }
    let reach = |i: usize| if lo[i] <= hi[i] { hi[i] - lo[i] } else { 0.0 };
    let deepest = ops.iter().map(|o| o.toolpath.deepest()).fold(0.0_f64, f64::max);
    let sized = job.fit_to_part != Some(true);
    let axes = [
        ("X", m.travel_x, if sized { job.width } else { 0.0 }, reach(0)),
        ("Y", m.travel_y, if sized { job.height } else { 0.0 }, reach(1)),
        ("Z", m.travel_z, job.thickness, reach(2).max(deepest + clearance)),
    ];
    for (axis, travel, material, toolpaths) in axes {
        let Some(travel) = travel.filter(|t| *t > 0.0) else { continue };
        if material > travel + 1e-6 {
            out.push(Check::serious(format!("the material is {material:.1} mm in {axis}, more than the {travel:.1} mm travel of machine {name}")));
        } else if toolpaths > travel + 1e-6 {
            out.push(Check::serious(format!(
                "the toolpaths reach {toolpaths:.1} mm in {axis}, more than the {travel:.1} mm travel of machine {name}"
            )));
        }
    }
    out
}

/// Warnings for the spindle speeds and feeds past the machine's declared limits, for every
/// operation: two toolpaths can cut with one tool at different feeds.
pub(crate) fn machine_speeds(ops: &[&Op], m: &crate::Machine, name: &str) -> Vec<Check> {
    let mut out = Vec::new();
    for o in ops {
        let t = &o.tool;
        let tool = format!("{}: {}", o.name, t.name());
        if let Some(max) = m.max_rpm.filter(|r| *r > 0.0)
            && !t.is_laser()
            && t.rpm > max + 1e-6
        {
            out.push(Check::serious(format!("{tool} turns at {:.0} rpm, faster than machine {name}'s spindle goes ({max:.0} rpm)", t.rpm)));
        }
        if let Some(max) = m.max_feed.filter(|f| *f > 0.0) {
            let fastest = t.feed.max(t.plunge_feed);
            if fastest > max + 1e-6 {
                // Whole millimetres a minute: a feed converted from an inch job has a long tail.
                out.push(Check::serious(format!("{tool} feeds at {fastest:.0} mm/min, faster than machine {name} moves ({max:.0} mm/min)")));
            }
        }
    }
    out
}

/// Where the material lies in the program's coordinates, for a sender to show the job on it.
/// Turning the material over mirrors it across its own middle, so side 2's is the same.
fn material_comment(job: &JobSetup) -> String {
    let (material, origin) = (job.rectangle(), job.origin());
    let (lo, hi) = (material.min - origin, material.max - origin);
    format!("Material: X {:.3} to {:.3}, Y {:.3} to {:.3} mm", lo.x, hi.x, lo.y, hi.y)
}

/// Laser toolpaths must stay on the material: refuse any whose cut runs past the Job Setup's edges
/// (in the design's coordinates). The beam's centre may sit half a kerf outside, as an outside cut
/// along the very edge does.
fn lasers_within<'a>(ops: impl IntoIterator<Item = (&'a Op, &'a str)>, job: &JobSetup) -> Result<(), RoutingError> {
    let mut out = Vec::new();
    // With no size set there is no edge to run past.
    if job.fit_to_part == Some(true) {
        return Ok(());
    }
    let material = job.rectangle();
    for (o, name) in ops {
        if !o.tool.is_laser() {
            continue;
        }
        let tol = o.tool.diameter / 2.0 + 1e-3;
        let cut = o.cut_bounds();
        let allowed = material.inflated(tol);
        if !cut.is_empty() && !(allowed.contains(cut.min) && allowed.contains(cut.max)) {
            out.push(format!(
                "{name} runs X {:.1} to {:.1}, Y {:.1} to {:.1}; the material is X {:.1} to {:.1}, Y {:.1} to {:.1}",
                cut.min.x, cut.max.x, cut.min.y, cut.max.y, material.min.x, material.max.x, material.min.y, material.max.y
            ));
        }
    }
    if out.is_empty() {
        return Ok(());
    }
    err(format!("a laser toolpath runs off the material ({}). Move the material or make it bigger in Setup › Job Setup, then export", out.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::{Datum, JobType, ZZero};
    use crate::{LaserSetup, Move, Pass, Tool, ToolKind, Toolpath};

    /// One cutting move at `at`, as an operation of `name`.
    fn op_at(name: &str, at: Vec3) -> Op {
        Op {
            name: name.into(),
            tool: Tool::default(),
            toolpath: Toolpath { passes: vec![Pass { moves: vec![Move { to: at, rapid: false }] }], ..Toolpath::default() },
        }
    }

    #[test]
    fn placing_moves_the_job_to_its_datum_and_z_zero() {
        // 100 × 50 × 18 material from (10, 20): its centre is (60, 45); Z0 on the bed is 18 below
        // the top.
        let job = JobSetup {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 50.0,
            thickness: 18.0,
            datum: Datum::Center,
            z_zero: ZZero::Bed,
            ..JobSetup::default()
        };
        let mut ops = vec![op_at("A", Vec3::new(60.0, 45.0, -6.0))];
        place(&mut ops, &job);
        assert_eq!(ops[0].toolpath.passes[0].moves[0].to, Vec3::new(0.0, 0.0, 12.0));
        // Lower left, Z0 on top: only the material's corner moves it.
        let job = JobSetup { datum: Datum::LowerLeft, z_zero: ZZero::Surface, ..job };
        let mut ops = vec![op_at("A", Vec3::new(60.0, 45.0, -6.0))];
        place(&mut ops, &job);
        assert_eq!(ops[0].toolpath.passes[0].moves[0].to, Vec3::new(50.0, 25.0, -6.0));
    }

    /// Two toolpaths over the same two places, 50 mm apart: by the shortest travel both are cut at
    /// the first place before the second, one tool loaded once, each at its own speed, and the head
    /// lists each once with its deepest cut.
    #[test]
    fn a_merge_by_shortest_travel_finishes_a_place_before_the_next() {
        let path = |name: &str, rpm: f64, z: f64| {
            let line = |x: f64| Pass { moves: [x, x + 2.0].map(|x| Move { to: Vec3::new(x, 10.0, z), rapid: false }).to_vec() };
            let toolpath = Toolpath { passes: vec![line(10.0), line(60.0)], ..Toolpath::default() };
            ("Both".to_string(), Op { name: name.into(), tool: Tool { rpm, ..Tool::default() }, toolpath }, Side::One)
        };
        let ops = || vec![path("Pocket", 10_000.0, -1.0), path("Outline", 12_000.0, -3.0)];
        let job = JobSetup { width: 100.0, height: 50.0, thickness: 18.0, ..JobSetup::default() };
        let setup = Setup { job: Some(job), ..Setup::default() };
        let program = |shortest: &[Range<usize>]| {
            let (files, _) = export_merged(ops(), shortest, &setup, Split::Toolpath, "Job", true).unwrap();
            assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Job - Both.nc"]);
            files[0].gcode.clone()
        };
        let cut = |g: &str| -> Vec<String> {
            g.lines().filter_map(|l| l.split("--").nth(1).filter(|n| n.starts_with(' ')).map(str::trim)).map(str::to_string).collect()
        };
        let listed = program(&[]);
        assert_eq!(cut(&listed), ["Pocket", "Outline"]);
        let shortest = program(std::slice::from_ref(&(0..2)));
        assert_eq!(cut(&shortest), ["Pocket", "Outline", "Pocket", "Outline"], "{shortest}");
        assert_eq!(shortest.matches("==== tool").count(), 1);
        assert_eq!((shortest.matches("S10000").count(), shortest.matches("S12000").count()), (2, 2), "{shortest}");
        for head in ["Pocket - ", "Outline - "] {
            assert_eq!(shortest.matches(head).count(), 1, "{shortest}");
        }
        assert!(shortest.contains("deepest 1.000 mm") && shortest.contains("deepest 3.000 mm"), "{shortest}");
    }

    #[test]
    fn a_file_for_each_tool_says_which_of_a_toolpath_s_tools_it_holds() {
        let job = JobSetup { width: 300.0, height: 200.0, thickness: 18.0, ..JobSetup::default() };
        let setup = Setup { job: Some(job), ..Setup::default() };
        let end_mill = |d: f64| Tool { diameter: d, ..Tool::default() };
        let v_bit = Tool { kind: ToolKind::VBit, angle_deg: 60.0, diameter: 12.0, ..Tool::default() };
        // (toolpath, operation as compute names it, tool)
        let ops = |cuts: &[(&str, &str, &Tool)]| -> Vec<(String, Op, Side)> {
            cuts.iter()
                .map(|(toolpath, op, tool)| {
                    let mut o = op_at(op, Vec3::new(10.0, 10.0, -1.0));
                    o.tool = (*tool).clone();
                    (toolpath.to_string(), o, Side::One)
                })
                .collect()
        };
        let names = |files: &[ExportFile]| files.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        let (wide, narrow) = (end_mill(6.35), end_mill(3.175));

        // A pocket cleared by one end mill and finished by a smaller one, then a profile with the first.
        let door = ops(&[
            ("Door Panel Pocket", "Door Panel Pocket (clearing)", &wide),
            ("Door Panel Pocket", "Door Panel Pocket", &narrow),
            ("Profile", "Profile", &wide),
        ]);
        let (files, _) = export_files(door.clone(), &setup, Split::Tool, "Door", true).unwrap();
        assert_eq!(names(&files), ["Door - 1 Door Panel Pocket (Rough).nc", "Door - 2 Door Panel Pocket (Finish).nc", "Door - 3 Profile.nc"]);
        assert_eq!(files[0].holds, "Door Panel Pocket (Rough)", "the file's title says it too");
        // A file for each toolpath keeps the pocket's two tools in one file, under its own name.
        let (files, _) = export_files(door, &setup, Split::Toolpath, "Door", true).unwrap();
        assert_eq!(names(&files), ["Door - 1 Door Panel Pocket.nc", "Door - 2 Profile.nc"]);

        // A V-carve with two clearing tools, the first shared with a profile cut just before it:
        // the roughs are numbered, and the shared file names both toolpaths.
        let sign = ops(&[
            ("Profile 1", "Profile 1", &wide),
            ("Sign", "Sign (clearing 1)", &wide),
            ("Sign", "Sign (clearing 2)", &narrow),
            ("Sign", "Sign", &v_bit),
        ]);
        let (files, _) = export_files(sign, &setup, Split::Tool, "Job", true).unwrap();
        assert_eq!(names(&files), ["Job - 1 Profile 1 + Sign (Rough 1).nc", "Job - 2 Sign (Rough 2).nc", "Job - 3 Sign (Finish).nc"]);

        // A molding roughed and finished by one tool: one cutter, so one file under its plain name.
        let one = ops(&[("Edge", "Edge (roughing)", &wide), ("Edge", "Edge (finishing)", &wide)]);
        let (files, _) = export_files(one, &setup, Split::Tool, "Job", true).unwrap();
        assert_eq!(names(&files), ["Job - Edge.nc"]);

        // A 3D finish with three tools: every one finishes, the bigger ones first.
        let relief = ops(&[("Relief", "Relief (finishing 1)", &wide), ("Relief", "Relief (finishing 2)", &narrow), ("Relief", "Relief", &v_bit)]);
        let (files, _) = export_files(relief, &setup, Split::Tool, "Job", true).unwrap();
        assert_eq!(names(&files), ["Job - 1 Relief (Finish 1).nc", "Job - 2 Relief (Finish 2).nc", "Job - 3 Relief (Finish 3).nc"]);

        // The role is read after the toolpath's own name: a user's "(roughing)" in it is no role.
        let named = ops(&[("Panel (roughing)", "Panel (roughing) (clearing)", &wide), ("Panel (roughing)", "Panel (roughing)", &narrow)]);
        let (files, _) = export_files(named, &setup, Split::Tool, "Job", true).unwrap();
        assert_eq!(names(&files), ["Job - 1 Panel (roughing) (Rough).nc", "Job - 2 Panel (roughing) (Finish).nc"]);

        // An inlay's pocket and plug, each cleared by the wide end mill and finished by the narrow.
        let inlay = ops(&[
            ("Both", "Both - pocket (clearing)", &wide),
            ("Both", "Both - pocket", &narrow),
            ("Both", "Both - plug (clearing)", &wide),
            ("Both", "Both - plug", &narrow),
        ]);
        let (files, _) = export_files(inlay, &setup, Split::Tool, "Job", true).unwrap();
        assert_eq!(names(&files), ["Job - 1 Both (Rough).nc", "Job - 2 Both (Finish).nc", "Job - 3 Both (Rough).nc", "Job - 4 Both (Finish).nc"]);

        // A double-sided job: each side's files are named on their own, by that side's cutters.
        let two_sided = Setup {
            job: Some(JobSetup {
                job_type: JobType::DoubleSided,
                width: 300.0,
                height: 200.0,
                thickness: 18.0,
                zero_same_side: true,
                ..JobSetup::default()
            }),
            ..Setup::default()
        };
        let mut both = ops(&[("Top", "Top (clearing)", &wide), ("Top", "Top", &narrow), ("Bottom", "Bottom", &wide)]);
        if let Some(last) = both.last_mut() {
            last.2 = Side::Two;
        }
        let (files, _) = export_files(both, &two_sided, Split::Tool, "Job", true).unwrap();
        assert_eq!(names(&files), ["Job - side 1 - 1 Top (Rough).nc", "Job - side 1 - 2 Top (Finish).nc", "Job - side 2 - Bottom.nc"]);
    }

    #[test]
    fn export_files_needs_a_job_and_something_to_cut() {
        let job = JobSetup { width: 100.0, height: 50.0, thickness: 18.0, ..JobSetup::default() };
        let setup = Setup { job: Some(job), ..Setup::default() };
        let one = || vec![("A".to_string(), op_at("A", Vec3::new(5.0, 5.0, -1.0)), Side::One)];
        let (files, warnings) = export_files(one(), &setup, Split::Toolpath, "Job", true).unwrap();
        assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Job - A.nc"]);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(export_files(Vec::new(), &setup, Split::Toolpath, "Job", true).is_err());
        assert!(export_files(one(), &Setup::default(), Split::Toolpath, "Job", true).is_err());
        // A side-2 toolpath in a single-sided job would be cut on the wrong face: refused by name.
        let two = vec![("B".to_string(), op_at("B", Vec3::new(5.0, 5.0, -1.0)), Side::Two)];
        let why = export_files(two, &setup, Split::Toolpath, "Job", true).unwrap_err().0;
        assert!(why.contains("B cuts side 2"), "{why}");
    }

    /// A laser export names the machine settings its file assumes — in the result's warnings and in
    /// the file's own head — with the design's saved S; a router export names no such thing.
    #[test]
    fn a_laser_export_names_the_machines_assumptions() {
        let op = Op {
            name: "Laser Profile 1".into(),
            tool: Tool { kind: ToolKind::Laser, diameter: 0.2, feed: 600.0, power_pct: 80.0, ..Tool::default() },
            toolpath: Toolpath { passes: vec![Pass { moves: vec![Move { to: Vec3::new(5.0, 5.0, 0.0), rapid: false }] }], ..Toolpath::default() },
        };
        let one = || vec![("Laser Profile 1".to_string(), op.clone(), Side::One)];
        let setup = || Setup { job: Some(JobSetup { width: 100.0, height: 50.0, thickness: 18.0, ..JobSetup::default() }), ..Setup::default() };
        let (files, warnings) = export_files(one(), &setup(), Split::Toolpath, "Job", true).unwrap();
        assert!(warnings.iter().any(|w| w.text.contains("$30 set to S1000")), "{warnings:?}");
        assert!(files[0].gcode.contains("PREFLIGHT - what must be true of the machine"), "{}", files[0].gcode);
        // The design's saved setup is what both name, not the defaults'.
        let saved = Setup { laser: Some(LaserSetup { s_max: 255.0, ..LaserSetup::default() }), ..setup() };
        let (files, warnings) = export_files(one(), &saved, Split::Toolpath, "Job", true).unwrap();
        assert!(warnings.iter().any(|w| w.text.contains("$30 set to S255")), "{warnings:?}");
        assert!(files[0].gcode.contains("must be S255 - this file's full power"), "{}", files[0].gcode);
        // A router export names no laser assumption.
        let router = op_at("Profile 1", Vec3::new(5.0, 5.0, -1.0));
        let (files, warnings) = export_files(vec![("Profile 1".to_string(), router, Side::One)], &setup(), Split::Toolpath, "Job", true).unwrap();
        assert!(!warnings.iter().any(|w| w.text.contains("$30")), "{warnings:?}");
        assert!(!files[0].gcode.contains("PREFLIGHT"), "{}", files[0].gcode);
    }

    /// A job on a machine from the machine library, as `routing.machine_setup` leaves it.
    fn on_machine(m: crate::Machine) -> Setup {
        Setup {
            job: Some(JobSetup { width: 100.0, height: 50.0, thickness: 18.0, ..JobSetup::default() }),
            machine_name: Some(m.name.clone()),
            machine_entry: Some(m),
            ..Setup::default()
        }
    }

    fn laser_op() -> Op {
        Op {
            name: "Laser Profile 1".into(),
            tool: Tool { kind: ToolKind::Laser, diameter: 0.2, feed: 600.0, power_pct: 80.0, ..Tool::default() },
            toolpath: Toolpath { passes: vec![Pass { moves: vec![Move { to: Vec3::new(5.0, 5.0, 0.0), rapid: false }] }], ..Toolpath::default() },
        }
    }

    /// Z zero on the bed lifts a router's heights by the material's thickness. A laser's say where it
    /// is off, so its program is the same with either zero: the cut at power, the overscan at none.
    #[test]
    fn a_laser_keeps_its_power_with_z_zero_on_the_bed() {
        let mut op = laser_op();
        let at = |x: f64, z: f64| Move { to: Vec3::new(x, 5.0, z), rapid: false };
        let off = solidcore_toolpath::LASER_DARK_Z;
        op.toolpath.passes = vec![Pass { moves: vec![at(5.0, off), at(10.0, off), at(20.0, 0.0), at(25.0, off)] }];
        let written = |z_zero: ZZero| {
            let job = JobSetup { width: 100.0, height: 50.0, thickness: 18.0, z_zero, ..JobSetup::default() };
            let setup = Setup { job: Some(job), ..Setup::default() };
            let (files, _) = export_files(vec![("L".to_string(), op.clone(), Side::One)], &setup, Split::Toolpath, "Job", true).unwrap();
            files[0].gcode.lines().filter(|l| l.starts_with("G1")).map(str::to_string).collect::<Vec<_>>()
        };
        let surface = written(ZZero::Surface);
        assert_eq!(surface.len(), 3, "{surface:?}");
        assert!(surface[0].contains(" S0") && surface[1].contains(" S800") && surface[2].contains(" S0"), "{surface:?}");
        assert_eq!(written(ZZero::Bed), surface);
    }

    /// A job whose full-power S is not the machine's `$30` is warned of with both numbers and the
    /// machine; the file's head names the machine and its `$30`. On the same S, the warning is the
    /// general one.
    #[test]
    fn a_laser_job_names_the_machines_dollar_30() {
        let laser = crate::Machine { name: "Shop laser".into(), spindle: false, laser: true, ..crate::Machine::default() };
        let mut setup = on_machine(crate::Machine { laser_setup: LaserSetup { s_max: 1000.0, ..LaserSetup::default() }, ..laser });
        setup.laser = Some(LaserSetup { s_max: 800.0, ..LaserSetup::default() });
        let one = || vec![("Laser Profile 1".to_string(), laser_op(), Side::One)];
        let (files, warnings) = export_files(one(), &setup, Split::Toolpath, "Job", true).unwrap();
        assert!(warnings.iter().any(|w| w.text.contains("full-power S (800) disagrees with the `$30` (1000) of machine Shop laser")), "{warnings:?}");
        assert!(files[0].gcode.contains("machine: Shop laser, declared $30 = S1000"), "{}", files[0].gcode);
        setup.laser = Some(LaserSetup { s_max: 1000.0, ..LaserSetup::default() });
        let (_, warnings) = export_files(one(), &setup, Split::Toolpath, "Job", true).unwrap();
        assert!(
            warnings.iter().any(|w| w.text.contains("$30 set to S1000")) && !warnings.iter().any(|w| w.text.contains("disagrees")),
            "{warnings:?}"
        );
    }

    /// Each declared limit warns, never refuses; a limit not set is never checked.
    #[test]
    fn the_machines_limits_warn_only_when_set() {
        let tool = Tool { feed: 2000.0, plunge_feed: 500.0, rpm: 24000.0, ..Tool::default() };
        let far = Op { tool, ..op_at("Wide", Vec3::new(5.0, 5.0, -1.0)) };
        let mut far = far;
        far.toolpath.passes[0].moves.push(Move { to: Vec3::new(95.0, 45.0, -1.0), rapid: false });
        let one = || vec![("Wide".to_string(), far.clone(), Side::One)];
        let router = crate::Machine { name: "Small router".into(), spindle: true, laser: false, ..crate::Machine::default() };
        let (_, none) = export_files(one(), &on_machine(router.clone()), Split::Toolpath, "Job", true).unwrap();
        assert!(!none.iter().any(|w| w.text.contains("Small router")), "no limit set, nothing checked: {none:?}");
        let limited = crate::Machine {
            travel_x: Some(80.0),
            travel_y: Some(200.0),
            travel_z: Some(100.0),
            max_rpm: Some(18000.0),
            max_feed: Some(1500.0),
            ..router
        };
        let (_, warnings) = export_files(one(), &on_machine(limited), Split::Toolpath, "Job", true).unwrap();
        let has = |part: &str| warnings.iter().any(|w| w.text.contains(part) && w.text.contains("Small router"));
        assert!(has("100.0 mm in X, more than the 80.0 mm travel"), "{warnings:?}");
        assert!(!warnings.iter().any(|w| w.text.contains(" in Y,") || w.text.contains(" in Z,")), "{warnings:?}");
        assert!(has("24000 rpm") && has("2000 mm/min"), "{warnings:?}");
    }

    /// A router toolpath on a machine with no spindle, or a laser toolpath on one with no laser, is
    /// refused, naming both.
    #[test]
    fn a_machine_refuses_what_it_cannot_cut() {
        let laser = crate::Machine { name: "Shop laser".into(), spindle: false, laser: true, ..crate::Machine::default() };
        let router = crate::Machine { name: "Shop router".into(), spindle: true, laser: false, ..crate::Machine::default() };
        let cut = vec![("Profile 1".to_string(), op_at("Profile 1", Vec3::new(5.0, 5.0, -1.0)), Side::One)];
        let why = export_files(cut, &on_machine(laser), Split::Toolpath, "Job", true).unwrap_err().0;
        assert!(why.contains("Profile 1") && why.contains("Shop laser") && why.contains("no spindle"), "{why}");
        let burn = vec![("Laser Profile 1".to_string(), laser_op(), Side::One)];
        let why = export_files(burn, &on_machine(router), Split::Toolpath, "Job", true).unwrap_err().0;
        assert!(why.contains("Laser Profile 1") && why.contains("Shop router") && why.contains("no laser"), "{why}");
    }

    /// A double-sided job writes side 1's files, then side 2's, each named and titled for its
    /// side. With Z0 kept on side 1's face (on the surface), side 2's Z is measured from the face
    /// now underneath: 18 mm up. Its XY are only moved, never mirrored again: the sources were
    /// turned over before it was computed.
    #[test]
    fn a_double_sided_job_writes_each_side_in_turn() {
        let job =
            JobSetup { job_type: JobType::DoubleSided, width: 100.0, height: 50.0, thickness: 18.0, zero_same_side: true, ..JobSetup::default() };
        let setup = Setup { job: Some(job), ..Setup::default() };
        let ops = vec![
            ("Top".to_string(), op_at("Top", Vec3::new(5.0, 5.0, -1.0)), Side::One),
            ("Bottom".to_string(), op_at("Bottom", Vec3::new(5.0, 45.0, -2.0)), Side::Two),
        ];
        let (files, _) = export_files(ops, &setup, Split::Toolpath, "Job", true).unwrap();
        assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Job - side 1 - Top.nc", "Job - side 2 - Bottom.nc"]);
        // Comments lose their brackets: "side 2 (turned over)" reads "side 2 turned over".
        assert!(files[0].gcode.contains("Top, side 1") && files[1].gcode.contains("Bottom, side 2 turned over"), "{files:?}");
        assert!(files[0].gcode.contains("X5") && files[0].gcode.contains("Z-1"), "{}", files[0].gcode);
        assert!(files[1].gcode.contains("Y45") && files[1].gcode.contains("Z16"), "{}", files[1].gcode);
        // Only side 2 has toolpaths: only its file.
        let ops = vec![("Bottom".to_string(), op_at("Bottom", Vec3::new(5.0, 45.0, -2.0)), Side::Two)];
        let (files, _) = export_files(ops, &setup, Split::Toolpath, "Job", true).unwrap();
        assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Job - side 2 - Bottom.nc"]);
    }

    /// Two tools cutting away from the material's front-left corner, then `extra`. The material is
    /// 100 x 50 from (10, 20), X0 Y0 at its centre (60, 45), so the default spot, 25.4 mm in from
    /// the corner, is (35.4, 45.4) in the design and X-24.6 Y0.4 on the machine.
    fn two_tools(extra: Vec<(String, Op, Side)>) -> Vec<(String, Op, Side)> {
        let small = Tool { diameter: 3.0, ..Tool::default() };
        let mut ops = vec![
            ("Big".to_string(), op_at("Big", Vec3::new(90.0, 60.0, -1.0)), Side::One),
            ("Small".to_string(), Op { tool: small, ..op_at("Small", Vec3::new(80.0, 60.0, -1.0)) }, Side::One),
        ];
        ops.extend(extra);
        ops
    }

    fn spot_setup(machine: MachineSetup) -> Setup {
        let job = JobSetup { x: 10.0, y: 20.0, width: 100.0, height: 50.0, thickness: 18.0, datum: Datum::Center, ..JobSetup::default() };
        Setup { job: Some(job), machine: Some(machine), ..Setup::default() }
    }

    /// CAMCarve/routing#201: where the last cut ended there is no stock left to zero the new tool on,
    /// so the head goes to the spot first, once the spindle is off; a file of one tool has no change.
    #[test]
    fn a_tool_change_happens_over_the_uncut_spot() {
        let (files, _) = export_files(two_tools(vec![]), &spot_setup(MachineSetup::default()), Split::Job, "Job", true).unwrap();
        let g: Vec<&str> = files[0].gcode.lines().collect();
        let at = g.iter().position(|l| *l == "G0 X-24.6000 Y0.4000").unwrap_or_else(|| panic!("no move to the spot: {}", files[0].gcode));
        assert_eq!(g[at - 1..at + 3].first(), Some(&"( to the tool change spot )"), "{}", files[0].gcode);
        assert!(g[..at].contains(&"M5"), "the spindle stops before the head moves");
        assert!(g[at + 1].contains("re-zero Z on the stock top under the head") && g[at + 2] == "M0", "{}", files[0].gcode);
        // One file per tool: no change, no move.
        let (files, _) = export_files(two_tools(vec![]), &spot_setup(MachineSetup::default()), Split::Tool, "Job", true).unwrap();
        assert!(files.iter().all(|f| !f.gcode.contains("tool change spot")), "{files:?}");
        // A spot of the user's, and the spot off: the change where the cut ended, as before.
        let moved = MachineSetup { change_spot_x: 5.0, change_spot_y: 10.0, ..MachineSetup::default() };
        let (files, _) = export_files(two_tools(vec![]), &spot_setup(moved), Split::Job, "Job", true).unwrap();
        assert!(files[0].gcode.contains("G0 X-45.0000 Y-15.0000"), "{}", files[0].gcode);
        let off = MachineSetup { change_spot: false, ..MachineSetup::default() };
        let (files, _) = export_files(two_tools(vec![]), &spot_setup(off), Split::Job, "Job", true).unwrap();
        assert!(!files[0].gcode.contains("tool change spot") && files[0].gcode.contains("re-zero Z on the stock top, then resume"));
    }

    /// A cut over the spot before a change, or a spot off the material, refuses the export and says
    /// how to put it right. A cut after the last change is no matter (the tool was zeroed first), a
    /// run above the material over it is no cut, and a job of one tool is never refused.
    #[test]
    fn a_spot_a_cut_reaches_is_refused() {
        // A 6 mm cutter's line 2.9 mm from the spot reaches it; 3.1 mm away it does not.
        let line = |y: f64| Op {
            tool: Tool { diameter: 6.0, ..Tool::default() },
            toolpath: Toolpath {
                passes: vec![Pass {
                    moves: vec![
                        Move { to: Vec3::new(20.0, 45.4 + y, -1.0), rapid: false },
                        Move { to: Vec3::new(50.0, 45.4 + y, -1.0), rapid: false },
                    ],
                }],
                ..Toolpath::default()
            },
            name: "Groove".into(),
        };
        // The groove first: the changes to Big and then Small come after it.
        let groove = |y: f64| vec![("Groove".to_string(), line(y), Side::One)];
        let first = |y: f64| -> Vec<(String, Op, Side)> { groove(y).into_iter().chain(two_tools(vec![])).collect() };
        let setup = spot_setup(MachineSetup::default());
        let e = export_files(first(2.9), &setup, Split::Job, "Job", true).unwrap_err();
        assert!(e.0.starts_with("Groove cuts over the tool change spot (25.4 mm, 25.4 mm in from the material's front-left corner)"), "{}", e.0);
        assert!(e.0.contains("move the spot in CNC Setup") && e.0.contains("turn the tool change spot off"), "{}", e.0);
        assert!(export_files(first(3.1), &setup, Split::Job, "Job", true).is_ok());
        // Cut last, after the last change: the tools were zeroed before it.
        assert!(export_files(two_tools(groove(0.0)), &setup, Split::Job, "Job", true).is_ok());
        // Above the material it is a move, not a cut.
        let mut over = line(0.0);
        for m in &mut over.toolpath.passes[0].moves {
            m.to.z = 1.0;
        }
        let over = vec![("Over".to_string(), over, Side::One)].into_iter().chain(two_tools(vec![])).collect();
        assert!(export_files(over, &setup, Split::Job, "Job", true).is_ok());
        // A file for each tool: none has a change for a pause, so the spot is not in their way.
        assert!(export_files(first(0.0), &setup, Split::Tool, "Job", true).is_ok());
        let off = MachineSetup { change_spot: false, ..MachineSetup::default() };
        assert!(export_files(first(0.0), &spot_setup(off), Split::Job, "Job", true).is_ok());
        // Off the material: 100 mm in, on 50 mm stock.
        let far = MachineSetup { change_spot_y: 100.0, ..MachineSetup::default() };
        let e = export_files(two_tools(vec![]), &spot_setup(far), Split::Job, "Job", true).unwrap_err();
        assert!(e.0.contains("is off the material (100.0 x 50.0 mm)"), "{}", e.0);
    }

    /// With M6 the controller's own routine (a Buildbotics Z probe) runs at each `M6`, the first
    /// too and in a file of one tool: each goes to the spot first, and is checked against it.
    #[test]
    fn every_m6_loads_its_tool_at_the_spot() {
        let numbered = |ops: Vec<(String, Op, Side)>| -> Vec<(String, Op, Side)> {
            ops.into_iter().enumerate().map(|(i, (n, o, side))| (n, Op { tool: Tool { number: Some(i as u32 + 1), ..o.tool }, ..o }, side)).collect()
        };
        let m6 = MachineSetup { tool_change: ToolChange::M6, ..MachineSetup::default() };
        let (files, _) = export_files(numbered(two_tools(vec![])), &spot_setup(m6), Split::Tool, "Job", true).unwrap();
        assert_eq!(files.len(), 2);
        for f in &files {
            let g: Vec<&str> = f.gcode.lines().collect();
            let load = g.iter().position(|l| l.ends_with(" M6")).unwrap_or_else(|| panic!("{}", f.gcode));
            assert_eq!(g[load - 2..load], ["G0 X-24.6000 Y0.4000", g[load - 1]], "{}", f.gcode);
            assert!(g[..load].contains(&"G0 X-24.6000 Y0.4000"), "the tool is loaded at the spot: {}", f.gcode);
        }
        // Each load is checked against what was cut before it, in the files before too: a first
        // file's cut over the spot refuses the second's M6; its own load, before anything was cut,
        // is fine.
        let groove = Op { tool: Tool { diameter: 6.0, ..Tool::default() }, ..op_at("Groove", Vec3::new(35.4, 45.4, -1.0)) };
        let alone = numbered(vec![("Groove".to_string(), groove.clone(), Side::One)]);
        assert!(export_files(alone, &spot_setup(m6), Split::Tool, "Job", true).is_ok());
        let ops = numbered(vec![("Groove".to_string(), groove, Side::One)].into_iter().chain(two_tools(vec![])).collect());
        let e = export_files(ops, &spot_setup(m6), Split::Tool, "Job", true).unwrap_err();
        assert!(e.0.starts_with("Groove cuts over the tool change spot"), "{}", e.0);
    }

    /// Side 2's top is side 1's underside: a side-1 cut through the material under where the spot
    /// lies once the stock is turned over leaves a hole there, and refuses side 2's changes; one
    /// that stops short of the bottom does not.
    #[test]
    fn side_one_s_holes_are_under_side_two_s_spot() {
        // 100 x 50 from (10, 20), 18 thick, turned end over end about Y 45: side 2's spot at the
        // design's (35.4, 45.4) is side 1's (35.4, 44.6).
        let job = JobSetup {
            job_type: JobType::DoubleSided,
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 50.0,
            thickness: 18.0,
            datum: Datum::Center,
            ..JobSetup::default()
        };
        let setup = Setup { job: Some(job), machine: Some(MachineSetup::default()), ..Setup::default() };
        let hole = |depth: f64| Op { tool: Tool { diameter: 6.0, ..Tool::default() }, ..op_at("Hole", Vec3::new(35.4, 44.6, -depth)) };
        let ops = |depth: f64| {
            let mut ops: Vec<(String, Op, Side)> = two_tools(vec![]).into_iter().map(|(n, o, _)| (n, o, Side::Two)).collect();
            ops.push(("Hole".to_string(), hole(depth), Side::One));
            ops
        };
        let e = export_files(ops(18.5), &setup, Split::Job, "Job", true).unwrap_err();
        assert!(e.0.starts_with("Hole cuts through on side 1 under the tool change spot"), "{}", e.0);
        assert!(export_files(ops(10.0), &setup, Split::Job, "Job", true).is_ok(), "not through: side 2's top is whole");
    }

    /// Every generated file ends with a return to the origin: a design with no CNC Setup saved
    /// still writes the default machine's home move; a design with one keeps its own home and its
    /// own "End at home".
    #[test]
    fn every_exported_file_ends_with_a_return_to_the_origin() {
        let job = JobSetup { width: 100.0, height: 50.0, thickness: 18.0, ..JobSetup::default() };
        let one = || vec![("A".to_string(), op_at("A", Vec3::new(5.0, 5.0, -1.0)), Side::One)];
        let no_machine = Setup { job: Some(job), ..Setup::default() };
        let (files, _) = export_files(one(), &no_machine, Split::Toolpath, "Job", true).unwrap();
        let rev: Vec<&str> = files[0].gcode.lines().rev().collect();
        assert!(rev.iter().take(4).any(|l| *l == "G0 Z20.0000"), "the return's Z: {}", files[0].gcode);
        assert!(rev.iter().take(4).any(|l| *l == "G0 X0.0000 Y0.0000"), "the return's XY: {}", files[0].gcode);
        // A saved CNC Setup keeps its own home and its own choice: the program still starts
        // at the machine's home, but with End at home off it does not end there.
        let saved = Setup {
            machine: Some(MachineSetup { home_x: 10.0, home_y: 5.0, home_z: 30.0, return_home: false, ..MachineSetup::default() }),
            ..no_machine
        };
        let (files, _) = export_files(one(), &saved, Split::Toolpath, "Job", true).unwrap();
        let rev: Vec<&str> = files[0].gcode.lines().rev().collect();
        assert!(!rev.iter().take(4).any(|l| *l == "G0 X10.0000 Y5.0000"), "an explicit End at home off stays off");
        assert!(files[0].gcode.contains("G0 X10.0000 Y5.0000"), "the program still starts at the machine's home");
    }

    /// The return's Z is the whole shift, not the side's remainder: the cases the earlier draft got
    /// wrong — Z0 on the bed, and side 2 of a double-sided job with `zero_same_side`, where the
    /// remainder alone puts the tool at the wrong height.
    #[test]
    fn the_return_lands_on_the_machine_z_the_setup_puts_it() {
        let ret = |gcode: &str, z: &str| {
            let rev: Vec<&str> = gcode.lines().rev().collect();
            assert!(rev.iter().take(4).any(|l| *l == z), "no {z} at the end of the file");
        };
        // Z0 on the bed, 18 mm thick: the home sits 18 mm above the surface-Z0 home.
        let bed = JobSetup { thickness: 18.0, z_zero: ZZero::Bed, ..JobSetup::default() };
        let setup = Setup { job: Some(bed), ..Setup::default() };
        let (files, _) =
            export_files(vec![("A".to_string(), op_at("A", Vec3::new(5.0, 5.0, -1.0)), Side::One)], &setup, Split::Toolpath, "Job", true).unwrap();
        ret(&files[0].gcode, "G0 Z38.0000");
        // Side 2 of a double-sided job, Z0 staying on its face: side 2's face is 18 mm down,
        // and the whole shift — not the side's remainder — goes on the home.
        let same = JobSetup { thickness: 18.0, job_type: JobType::DoubleSided, zero_same_side: true, ..JobSetup::default() };
        let setup = Setup { job: Some(same), ..Setup::default() };
        let (files, _) =
            export_files(vec![("B".to_string(), op_at("B", Vec3::new(5.0, 5.0, -1.0)), Side::Two)], &setup, Split::Toolpath, "Job", true).unwrap();
        ret(&files[0].gcode, "G0 Z38.0000");
        // …with Z0 on the bed, side 2's face is the bed itself: the return is back at Z20.
        let bed_same = JobSetup { thickness: 18.0, z_zero: ZZero::Bed, job_type: JobType::DoubleSided, zero_same_side: true, ..JobSetup::default() };
        let setup = Setup { job: Some(bed_same), ..Setup::default() };
        let (files, _) =
            export_files(vec![("C".to_string(), op_at("C", Vec3::new(5.0, 5.0, -1.0)), Side::Two)], &setup, Split::Toolpath, "Job", true).unwrap();
        ret(&files[0].gcode, "G0 Z20.0000");
    }

    /// Every exported file's head carries the estimated cut time: the writer inserts the estimate
    /// under the title for every program it writes — every dialect's golden pins it, and the laser
    /// post has its own test — and this pins the product's path, that every file export_files plans
    /// carries it in its head comment, whatever the split.
    #[test]
    fn every_exported_file_heads_with_the_estimated_cut_time() {
        let job = JobSetup { width: 100.0, height: 50.0, thickness: 18.0, ..JobSetup::default() };
        let setup = Setup { job: Some(job), ..Setup::default() };
        let ops = || {
            vec![
                ("A".to_string(), op_at("A", Vec3::new(5.0, 5.0, -1.0)), Side::One),
                ("B".to_string(), op_at("B", Vec3::new(15.0, 5.0, -2.0)), Side::One),
            ]
        };
        for split in [Split::Toolpath, Split::Tool, Split::Job] {
            let (files, _) = export_files(ops(), &setup, split, "Job", true).unwrap();
            assert!(!files.is_empty());
            for f in &files {
                let head: Vec<&str> = f.gcode.lines().take(5).collect();
                assert!(head.iter().any(|l| l.contains("Estimated")), "{}: the head carries no cut time: {head:?}", f.name);
            }
        }
    }

    #[test]
    fn export_needs_a_valid_job_setup() {
        assert!(require_job(&Setup::default()).is_err(), "no Job Setup");
        let job = JobSetup::default();
        assert!(require_job(&Setup { job: Some(job), ..Setup::default() }).is_ok());
        let flat = JobSetup { thickness: 0.0, ..job };
        assert!(require_job(&Setup { job: Some(flat), ..Setup::default() }).is_err(), "no thickness");
    }

    #[test]
    fn names_are_safe_for_files() {
        assert_eq!(file_safe("T2 1/4 in end mill"), "T2 1-4 in end mill");
        assert_eq!(file_safe("../.."), "-");
        assert_eq!(file_safe("  "), "toolpath");
        // The plan's acceptance: a name over the cap truncates to it.
        let long = "x".repeat(200);
        assert_eq!(file_safe(&long).chars().count(), 120);
    }

    fn plan(ops: &[(&str, &str)], split: Split, numbered: bool, side: Option<Side>) -> Vec<(String, String, Vec<usize>)> {
        let keyed: Vec<(&str, String, bool)> = ops.iter().map(|(n, t)| (*n, t.to_string(), t.starts_with('L'))).collect();
        file_plan(&keyed, split, "Sign", numbered, side, "nc")
    }
    fn names(p: &[(String, String, Vec<usize>)]) -> Vec<&str> {
        p.iter().map(|(n, _, _)| n.as_str()).collect()
    }
    // Profile 1 and Pocket 1 with the end mill, then V-carve 1 with a clearance end mill and a V-bit.
    const JOB: &[(&str, &str)] = &[("Profile 1", "T2"), ("Pocket 1", "T2"), ("V-carve 1", "T2"), ("V-carve 1", "T5")];

    #[test]
    fn a_file_for_each_toolpath_is_named_after_it() {
        let p = plan(JOB, Split::Toolpath, true, None);
        assert_eq!(names(&p), ["Sign - 1 Profile 1.nc", "Sign - 2 Pocket 1.nc", "Sign - 3 V-carve 1.nc"]);
        assert_eq!(p[2].2, [2, 3], "a toolpath's two tools stay in its file");
        assert_eq!(names(&plan(JOB, Split::Toolpath, false, None)), ["Sign - Profile 1.nc", "Sign - Pocket 1.nc", "Sign - V-carve 1.nc"]);
        assert_eq!(names(&plan(&JOB[..1], Split::Toolpath, true, None)), ["Sign - Profile 1.nc"], "one file: no number");
    }

    #[test]
    fn two_designs_toolpaths_named_alike_get_their_own_files() {
        // A plugin names its toolpaths the same in every design: the job's name keeps them apart.
        let keyed: Vec<(&str, String, bool)> = JOB.iter().map(|(n, t)| (*n, t.to_string(), false)).collect();
        let a = file_plan(&keyed, Split::Toolpath, "Kitchen door", true, None, "nc");
        let b = file_plan(&keyed, Split::Toolpath, "Bath door", true, None, "nc");
        assert_eq!(names(&a)[0], "Kitchen door - 1 Profile 1.nc");
        assert!(names(&a).iter().all(|n| !names(&b).contains(n)));
        // A name with marks a file can't hold is made safe, as a toolpath's is.
        assert_eq!(names(&file_plan(&keyed[..1], Split::Toolpath, "Door 1/2", true, None, "nc")), ["Door 1-2 - Profile 1.nc"]);
    }

    #[test]
    fn a_long_name_still_fits_a_file_system() {
        // The longest parts: a 120-character design name, a side, a four-digit number, 120
        // characters of toolpaths, in letters of two and three bytes.
        // A four-byte letter reaches the 200-byte cut inside the design's name: the files then
        // differ only by their " (2)" marks, and still fit.
        for letter in ["x", "é", "木", "𠀀"] {
            let long = letter.repeat(200);
            let ops: Vec<(&str, String, bool)> = (0..1000).map(|i| (long.as_str(), i.to_string(), i == 0)).collect();
            for split in [Split::Toolpath, Split::Tool] {
                let p = file_plan(&ops, split, &long, true, Some(Side::Two), "gcode");
                for (name, _, _) in &p {
                    let copy = format!("{name} copy 10000");
                    assert!(copy.len() <= 255, "{} bytes: {name}", copy.len());
                }
                let mut all: Vec<&str> = names(&p);
                all.sort_unstable();
                all.dedup();
                assert_eq!(all.len(), p.len(), "every file keeps a name of its own");
            }
        }
        // A short name is whole; the job's name is cut to its share first.
        let keyed: Vec<(&str, String, bool)> = JOB.iter().map(|(n, t)| (*n, t.to_string(), false)).collect();
        let job = "j".repeat(100);
        let p = file_plan(&keyed[..1], Split::Toolpath, &job, true, None, "nc");
        assert_eq!(names(&p), [format!("{} - Profile 1.nc", "j".repeat(60))]);
    }

    #[test]
    fn a_file_for_each_tool_is_named_after_its_toolpaths() {
        let p = plan(JOB, Split::Tool, true, None);
        assert_eq!(names(&p), ["Sign - 1 Profile 1 + Pocket 1 + V-carve 1.nc", "Sign - 2 V-carve 1.nc"]);
        assert_eq!(p[0].1, "Profile 1 + Pocket 1 + V-carve 1", "the file's title names its toolpaths, unnumbered");
        assert_eq!(p[0].2, [0, 1, 2]);
        // Unnumbered, the repeated name gets a mark.
        assert_eq!(names(&plan(&JOB[2..], Split::Tool, false, None)), ["Sign - V-carve 1.nc", "Sign - V-carve 1 (2).nc"]);
    }

    #[test]
    fn one_file_for_the_job_and_a_set_per_side() {
        let p = plan(JOB, Split::Job, true, None);
        assert_eq!(names(&p), ["Sign.nc"]);
        assert_eq!(p[0].2, [0, 1, 2, 3]);
        assert_eq!(names(&plan(JOB, Split::Toolpath, true, Some(Side::Two)))[0], "Sign - side 2 - 1 Profile 1.nc");
        // One file for the job on a double-sided job: the side first, as before.
        assert_eq!(names(&plan(JOB, Split::Job, true, Some(Side::Two))), ["side 2 - Sign.nc"]);
        assert!(plan(&[], Split::Toolpath, true, None).is_empty());
    }

    #[test]
    fn files_take_the_controller_s_extension() {
        let keyed: Vec<(&str, String, bool)> = JOB.iter().map(|(n, t)| (*n, t.to_string(), false)).collect();
        let p = file_plan(&keyed[..2], Split::Toolpath, "Sign", true, None, "tap");
        assert_eq!(names(&p), ["Sign - 1 Profile 1.tap", "Sign - 2 Pocket 1.tap"]);
        let again = file_plan(&keyed[2..], Split::Tool, "Sign", false, None, "gcode");
        assert_eq!(names(&again), ["Sign - V-carve 1.gcode", "Sign - V-carve 1 (2).gcode"]);
    }

    // A routed pocket, a laser outline, then a routed profile. "L.." tools are lasers here.
    const MIXED: &[(&str, &str)] = &[("Pocket 1", "T2"), ("Laser Profile 1", "L90"), ("Profile 1", "T2")];

    #[test]
    fn laser_and_router_never_share_a_file() {
        let p = plan(MIXED, Split::Job, false, None);
        assert_eq!(names(&p), ["Sign.nc", "Sign laser.gcode", "Sign (2).nc"]);
        assert_eq!(p[1].2, [1]);
        // One tool run each, though the router's tool is the same either side of the laser.
        assert_eq!(names(&plan(MIXED, Split::Tool, true, None)), ["Sign - 1 Pocket 1.nc", "Sign - 2 Laser Profile 1.gcode", "Sign - 3 Profile 1.nc"]);
        assert_eq!(names(&plan(MIXED, Split::Toolpath, false, None))[1], "Sign - Laser Profile 1.gcode");
    }

    #[test]
    fn the_split_choice_parses() {
        assert_eq!(Split::parse("toolpath"), Ok(Split::Toolpath));
        assert_eq!(Split::parse(""), Ok(Split::Toolpath));
        assert_eq!(Split::parse("  toolpath  "), Ok(Split::Toolpath));
        assert_eq!(Split::parse("tool"), Ok(Split::Tool));
        assert_eq!(Split::parse("job"), Ok(Split::Job));
        // Wrong case and unknown choices are refused, naming the choice.
        let e = Split::parse("Tool").unwrap_err();
        assert!(e.0.contains("Tool"), "{}", e.0);
        let e = Split::parse("x").unwrap_err();
        assert!(e.0.contains("x"), "{}", e.0);
    }

    #[test]
    fn a_laser_file_says_where_the_material_is() {
        use crate::ToolKind;
        // Drawn round the design's origin, X0 Y0 at the material's lower left: 0 to 100.
        let job = JobSetup { x: -50.0, y: -50.0, width: 100.0, height: 80.0, thickness: 3.0, ..JobSetup::default() };
        assert_eq!(material_comment(&job), "Material: X 0.000 to 100.000, Y 0.000 to 80.000 mm");
        // X0 Y0 in the middle: the material is round it.
        let centred = JobSetup { datum: Datum::Center, ..job };
        assert_eq!(material_comment(&centred), "Material: X -50.000 to 50.000, Y -40.000 to 40.000 mm");

        let laser = Op {
            name: "t".into(),
            tool: Tool { kind: ToolKind::Laser, diameter: 0.1, ..Tool::default() },
            toolpath: Toolpath {
                passes: vec![Pass {
                    moves: vec![Move { to: Vec3::new(0.0, 0.0, 0.0), rapid: false }, Move { to: Vec3::new(10.0, 0.0, 0.0), rapid: false }],
                }],
                ..Toolpath::default()
            },
        };
        let setup = Setup { job: Some(job), ..Setup::default() };
        let (files, _) = export_files(vec![("t".into(), laser, Side::One)], &setup, Split::Job, "Job", false).unwrap();
        assert!(files[0].gcode.contains("( Material: X 0.000 to 100.000, Y 0.000 to 80.000 mm )"), "{}", files[0].gcode);
    }

    #[test]
    fn laser_cuts_must_stay_on_the_material() {
        use crate::ToolKind;
        let job = JobSetup { x: -50.0, y: -50.0, width: 100.0, height: 100.0, thickness: 3.0, ..JobSetup::default() };
        let op = |kind: ToolKind, edge: f64| Op {
            name: "t".into(),
            tool: Tool { kind, diameter: 0.1, ..Tool::default() },
            toolpath: Toolpath {
                passes: vec![Pass {
                    moves: vec![
                        Move { to: Vec3::new(-edge, 0.0, 0.0), rapid: false },
                        Move { to: Vec3::new(edge, 0.0, 0.0), rapid: false },
                        Move { to: Vec3::new(80.0, 80.0, 1.0), rapid: true },
                    ],
                }],
                ..Toolpath::default()
            },
        };
        // An outside cut along the edge: half a kerf over.
        assert!(lasers_within([(&op(ToolKind::Laser, 50.05), "a")], &job).is_ok(), "rapids don't count");
        let e = lasers_within([(&op(ToolKind::Laser, 51.0), "Laser Profile 1")], &job).unwrap_err();
        assert!(e.0.contains("Laser Profile 1"), "{}", e.0);
        // A router's cut past the edge is still only a warning.
        assert!(lasers_within([(&op(ToolKind::EndMill, 60.0), "b")], &job).is_ok());
    }

    /// Ten holes 32 mm apart, drilled by a head of five, on a machine with that head 100 mm to the
    /// left of its spindle and 20 behind it.
    fn drilled_by_a_head() -> (Vec<(String, Op, Side)>, Setup) {
        use crate::{DrillBankParams, Kind, MachineHead};
        let holes: Vec<(cad_values::Vec2, f64)> = (0..10).map(|k| (Vec2::new(20.0 + 32.0 * f64::from(k), 40.0), 2.5)).collect();
        let kind = Kind::DrillBank(DrillBankParams { peck: 0.0, ..DrillBankParams::default() });
        let ops = crate::compute::compute(&kind, "Pins", &crate::compute::Geometry::Circles(&holes)).unwrap();
        let job = JobSetup { width: 400.0, height: 100.0, thickness: 18.0, ..JobSetup::default() };
        let machine = crate::Machine {
            spindle: true,
            drill_bank: Some(MachineHead { offset_x: -100.0, offset_y: -20.0, ..MachineHead::default() }),
            ..crate::Machine::default()
        };
        let setup = Setup { job: Some(job), machine_name: Some("Shop".into()), machine_entry: Some(machine), ..Setup::default() };
        (ops.into_iter().map(|o| ("Pins".to_string(), o, Side::One)).collect(), setup)
    }

    /// Two plunges for ten holes. The program moves the router's spindle, so it is the head's
    /// offset away from the first drill, and the file says so.
    #[test]
    fn a_drill_head_is_moved_by_its_offset() {
        let (ops, setup) = drilled_by_a_head();
        let origin = setup.job.as_ref().unwrap().origin();
        let (files, _) = export_files(ops.clone(), &setup, Split::Job, "Job", false).unwrap();
        let program = &files[0].gcode;
        assert_eq!(program.matches(" Z-6").count(), 2, "{program}");
        for x in [20.0, 180.0] {
            let at = format!("G0 X{:.4} Y{:.4}", x - origin.x + 100.0, 40.0 - origin.y + 20.0);
            assert!(program.contains(&at), "{at}: {program}");
        }
        assert!(
            program.contains("5 spindles 32 mm apart toward X+: X and Y are the router spindle's, with the first drill X-100 Y-20 from it"),
            "{program}"
        );
        // A head at the spindle's own place, or given its own tool offset, moves nothing.
        let mut there = setup;
        there.machine_entry.as_mut().unwrap().drill_bank = Some(crate::MachineHead::default());
        let (files, _) = export_files(ops, &there, Split::Job, "Job", false).unwrap();
        assert!(files[0].gcode.contains("X and Y are the first drill's"), "{}", files[0].gcode);
    }

    /// Drills that would go down beside their holes are refused, with what to change; and all the
    /// head's holes are looked at against the material, not only the first drill's.
    #[test]
    fn a_drill_head_the_machine_lacks_is_refused() {
        use crate::{HeadDirection, MachineHead};
        let (ops, setup) = drilled_by_a_head();
        let refused = |ops: Vec<(String, Op, Side)>, f: &dyn Fn(&mut Setup)| {
            let mut s = setup.clone();
            f(&mut s);
            export_files(ops, &s, Split::Job, "Job", false).unwrap_err().0
        };
        assert!(refused(ops.clone(), &|s| s.machine_entry = None).contains("pick the machine that has it"));
        assert!(refused(ops.clone(), &|s| s.machine_entry.as_mut().unwrap().drill_bank = None).contains("Shop has none"));
        let other: [fn(&mut MachineHead); 3] = [|h| h.head.spindles = 4, |h| h.head.spacing = 25.0, |h| h.head.direction = HeadDirection::XMinus];
        for change in other {
            let why = refused(ops.clone(), &|s| change(s.machine_entry.as_mut().unwrap().drill_bank.as_mut().unwrap()));
            assert!(why.contains("it is for a head of 5 spindles 32 mm apart toward X+"), "{why}");
        }
        // The router's spindle with the head's tool: nothing would change between them.
        let mut both = ops.clone();
        let mut one = ops[0].clone();
        one.0 = "Hole".into();
        one.1.toolpath.also_at.clear();
        both.push(one);
        assert!(refused(both, &|_| ()).contains("a tool of their own"));

        let narrow = JobSetup { width: 200.0, ..setup.job.unwrap() };
        let checks = check_against(&[ops[0].1.clone()], &narrow);
        assert!(!checks.is_empty(), "the last holes are at 308 mm");
        assert!(check_against(&[ops[0].1.clone()], setup.job.as_ref().unwrap()).is_empty());
    }
}
