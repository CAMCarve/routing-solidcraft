//! Export planning: which G-code files a job's toolpaths become, and what each is named.
//!
//! The planner's half of the export: [`file_plan`] splits a job's operations into runs — a file
//! per toolpath, per run of one tool, or one for the whole job — and names each file (numbering,
//! a side's prefix, repeat marks, the controller's extension); [`require_job`] is the export's
//! Job Setup gate; [`Split`] is the choice's spelling. Writing the files (a folder or a .zip) is
//! the export command's I/O (P4.5), through `crates/io` (D3): the planner returns (name, text)
//! pairs, not bytes.
//!
//! Ported from Carvepath (CAMCarve's own plugin engine, Apache-2.0) at `78e6a0c` (v0.4.1):
//! `crates/exporter/src/lib.rs` (`Split`, `split_of`, `file_plan`, `file_safe`, `require_job`,
//! and their tests, under upstream's names and numbers). The deviations are listed here and in
//! the PR:
//! - [`Split::parse`] takes the choice as a string: upstream's `split_of` read it from the
//!   command's JSON `Value`, which is the command schema's (P4.5), not the planner's. The
//!   refusal message is upstream's, verbatim.
//! - [`require_job`]'s messages name "(Job Setup)", not upstream's Carvepath menu path
//!   "(Setup › Job Setup)": no ported message references a UI path yet, and the path is
//!   Carvepath's. User-visible text, flagged for the owner. Upstream's field-tagged `PluginError`
//!   collapses to the message, as every earlier port's did.
//! - The hand-written stored-only zip encoder is not ported: writing files and zips lives in
//!   `crates/io` (D3) and lands with P4.5's command.
//! - `export_files`, `job_ops`, `stored_job`, `side_ops` and the file titles stay for P4.5
//!   (plugin metadata reads and host recompute); `program`'s laser branch, `material_note` and
//!   `lasers_within` stay for P8 (the laser writer).

use crate::setup::{Setup, Side};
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
    /// From the export's "files" choice (the command's schema, P4.5); `""` and whitespace are the
    /// default, Toolpath. Upstream's `split_of` read the same choice out of the command's JSON;
    /// the refusal message is upstream's, verbatim.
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
/// operations in it, by index. `ops` holds each operation's toolpath name, tool name and
/// laser-ness, in cutting order. Names sort in running order when `numbered` (and a side has more
/// than one file), start "side 2 - " on a double-sided job's second side, and repeat only with
/// " (2)" after them (a toolpath can use two tools). They end in `.extension`, the controller's,
/// or [`LASER_EXTENSION`] for a laser's. Laser operations (the third of each op) never share a
/// file with router ones, whatever the split: the whole job becomes a file for each run of one
/// machine, the laser's named "<job> laser".
pub fn file_plan(
    ops: &[(&str, String, bool)],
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
        let stem = format!("{prefix}{number}{}", file_safe(&base));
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

/// A file name part: letters, digits, spaces and a few marks; anything else (such as the / in
/// "1/4 in") becomes a dash.
fn file_safe(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || " .,_-+()".contains(c) { c } else { '-' }).collect();
    let t = t.trim().trim_matches('.').trim().to_string();
    if t.is_empty() { "toolpath".into() } else { t.chars().take(120).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::JobSetup;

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
        assert_eq!(names(&p), ["1 Profile 1.nc", "2 Pocket 1.nc", "3 V-carve 1.nc"]);
        assert_eq!(p[2].2, [2, 3], "a toolpath's two tools stay in its file");
        assert_eq!(names(&plan(JOB, Split::Toolpath, false, None)), ["Profile 1.nc", "Pocket 1.nc", "V-carve 1.nc"]);
        assert_eq!(names(&plan(&JOB[..1], Split::Toolpath, true, None)), ["Profile 1.nc"], "one file: no number");
    }

    #[test]
    fn a_file_for_each_tool_is_named_after_its_toolpaths() {
        let p = plan(JOB, Split::Tool, true, None);
        assert_eq!(names(&p), ["1 Profile 1 + Pocket 1 + V-carve 1.nc", "2 V-carve 1.nc"]);
        assert_eq!(p[0].1, "Profile 1 + Pocket 1 + V-carve 1", "the file's title names its toolpaths, unnumbered");
        assert_eq!(p[0].2, [0, 1, 2]);
        // Unnumbered, the repeated name gets a mark.
        assert_eq!(names(&plan(&JOB[2..], Split::Tool, false, None)), ["V-carve 1.nc", "V-carve 1 (2).nc"]);
    }

    #[test]
    fn one_file_for_the_job_and_a_set_per_side() {
        let p = plan(JOB, Split::Job, true, None);
        assert_eq!(names(&p), ["Sign.nc"]);
        assert_eq!(p[0].2, [0, 1, 2, 3]);
        assert_eq!(names(&plan(JOB, Split::Toolpath, true, Some(Side::Two)))[0], "side 2 - 1 Profile 1.nc");
        assert!(plan(&[], Split::Toolpath, true, None).is_empty());
    }

    #[test]
    fn files_take_the_controller_s_extension() {
        let keyed: Vec<(&str, String, bool)> = JOB.iter().map(|(n, t)| (*n, t.to_string(), false)).collect();
        let p = file_plan(&keyed[..2], Split::Toolpath, "Sign", true, None, "tap");
        assert_eq!(names(&p), ["1 Profile 1.tap", "2 Pocket 1.tap"]);
        let again = file_plan(&keyed[2..], Split::Tool, "Sign", false, None, "gcode");
        assert_eq!(names(&again), ["V-carve 1.gcode", "V-carve 1 (2).gcode"]);
    }

    // A routed pocket, a laser outline, then a routed profile. "L.." tools are lasers here.
    const MIXED: &[(&str, &str)] = &[("Pocket 1", "T2"), ("Laser Profile 1", "L90"), ("Profile 1", "T2")];

    #[test]
    fn laser_and_router_never_share_a_file() {
        let p = plan(MIXED, Split::Job, false, None);
        assert_eq!(names(&p), ["Sign.nc", "Sign laser.gcode", "Sign (2).nc"]);
        assert_eq!(p[1].2, [1]);
        // One tool run each, though the router's tool is the same either side of the laser.
        assert_eq!(names(&plan(MIXED, Split::Tool, true, None)), ["1 Pocket 1.nc", "2 Laser Profile 1.gcode", "3 Profile 1.nc"]);
        assert_eq!(names(&plan(MIXED, Split::Toolpath, false, None))[1], "Laser Profile 1.gcode");
    }

    #[test]
    fn the_split_choice_parses() {
        assert_eq!(Split::parse("toolpath"), Ok(Split::Toolpath));
        assert_eq!(Split::parse(""), Ok(Split::Toolpath));
        assert_eq!(Split::parse("  toolpath  "), Ok(Split::Toolpath));
        assert_eq!(Split::parse("tool"), Ok(Split::Tool));
        assert_eq!(Split::parse("job"), Ok(Split::Job));
        // Wrong case and unknown choices are refused, naming the choice (upstream's message).
        let e = Split::parse("Tool").unwrap_err();
        assert!(e.0.contains("Tool"), "{}", e.0);
        let e = Split::parse("x").unwrap_err();
        assert!(e.0.contains("x"), "{}", e.0);
    }
}
