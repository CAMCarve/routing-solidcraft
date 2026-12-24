//! `routing.export_gcode`: the design's toolpaths as G-code files for the job's machine.
//!
//! The command reads the toolpaths, computes each from its sources as they are now (the same
//! computation `routing.toolpath.paths` reports; a result the session keeps for those very inputs
//! answers without computing), gives each Tool Library tool the job material's feeds (a tool with
//! none for it is refused), and hands the operations to the model's export (`export_merged`: checks,
//! placement on the machine, files and programs). It writes the files into a folder or a `.zip`,
//! or returns their text when no path is given. It never changes the design.

use serde_json::Value;
use solidcraft_doc::routing::RoutingJob;
use solidcraft_doc::routing_fingerprint::fingerprint;
use solidcraft_doc::routing_place::placed_setup;
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{GcodeExport, GcodeFile, RoutingExportSplit};
use solidcraft_engine::{EngineError, Result, Session};
use solidcraft_feature_routing::compute::renamed;
use solidcraft_feature_routing::{
    Check, CuttingFit, ExportFile, JobSetup, MergeOrder, Op, Split, ToolpathDef, cannot_merge, export_merged, require_job,
};

use crate::toolpaths::{check_found, computed, find_toolpath, like_note};
use crate::tools::NAMED_IN_ERRORS;
use crate::{opt_bool, opt_enum, opt_str, reject_unknown_fields};

pub(crate) const EXPORT_GCODE: &str = "routing.export_gcode";
/// The most toolpaths one call may name.
pub(crate) const MAX_NAMED: usize = 1_000;
/// The most copies of one export a folder takes.
const MAX_COPIES: u32 = 10_000;
/// The job's name when neither the call nor the design gives one.
const DEFAULT_JOB_NAME: &str = "Routing job";

pub(crate) fn run_export_gcode(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = EXPORT_GCODE;
    reject_unknown_fields(p, cmd)?;
    let path = opt_str(p, "path", cmd)?.filter(|x| !x.trim().is_empty());
    let split = match opt_enum::<RoutingExportSplit>(p, "files", cmd)? {
        None | Some(RoutingExportSplit::Toolpath) => Split::Toolpath,
        Some(RoutingExportSplit::Tool) => Split::Tool,
        Some(RoutingExportSplit::Job) => Split::Job,
    };
    let numbered = opt_bool(p, "numbered", cmd)?.unwrap_or(true);
    let job_name = match opt_str(p, "name", cmd)? {
        Some(n) if !n.trim().is_empty() => n.trim().to_string(),
        Some(_) => return Err(bad(cmd, "`name` must not be empty: leave it out to name the job after the design")),
        None if !s.doc.name.trim().is_empty() => s.doc.name.trim().to_string(),
        None => DEFAULT_JOB_NAME.to_string(),
    };
    let mut routing = s.doc.routing.clone().unwrap_or_default();
    // The Job Setup first: without one nothing is computed for an export that cannot be written.
    require_job(&routing.setup).map_err(|e| bad(cmd, e.0))?;
    let chosen = chosen(&routing.job.toolpaths, p, cmd)?;
    let hold = opt_bool(p, "hold_serious", cmd)?.unwrap_or(false);
    let mut ops: Vec<(String, Op, solidcraft_feature_routing::setup::Side)> = Vec::new();
    let model = s.model.state();
    // Saved before the part's box could be the material, and read as that now: its zero moved.
    let moved = routing.setup.job.is_some_and(|j| j.fit_to_part.is_none() && j.fitted());
    // The material's box, for everything below.
    routing.setup = placed_setup(&model, &s.doc.canvases, &routing.setup, &routing.job, &s.hidden_body_names()).map_err(|e| bad(cmd, e))?;
    // Before anything is computed: a tool with no cutting data for the job's material would cut at
    // another's feeds, so nothing is written.
    check_cutting_data(&routing, &chosen, cmd)?;
    let mut changed: Vec<Check> = Vec::new();
    // Where each merge cut by the shortest travel lies among the operations.
    let mut shortest = Vec::new();
    for run in routing.job.runs(&chosen) {
        // A toolpath can have changed since it was merged.
        if let Some(m) = run.merge
            && let Some(why) = cannot_merge(&run.toolpaths)
        {
            return Err(bad(cmd, format!("{} can't be cut in one go: {why}. Put that right, or take it apart (routing.toolpath.unmerge)", m.name)));
        }
        let first = ops.len();
        for def in &run.toolpaths {
            if let Some(how) = routing.tools.changed_tool(def, &routing.setup) {
                changed.push(Check::serious(format!(
                    "{}: {how}, and the toolpath still cuts with the old shape: update it (Update Tools on the toolpath, or routing.toolpath.update_tools)",
                    def.name
                )));
            }
            let def = &routing.tools.for_job(def, &routing.setup);
            check_found(s, &def.sources, cmd)?;
            for mut op in kept_or_computed(s, &model, &routing, def, cmd)? {
                routing.tools.name_and_number(&mut op.tool, &routing.setup);
                if let CuttingFit::Like(like) = routing.tools.feeds_for_job(&mut op.tool, &routing.setup) {
                    let material = routing.setup.material_name.as_deref().unwrap_or_default();
                    op.toolpath.notes.push(like_note(&op.tool.name(), material, &like));
                }
                ops.push((run.merge.map_or(&def.name, |m| &m.name).clone(), op, def.side));
            }
        }
        if run.merge.is_some_and(|m| m.order == MergeOrder::Shortest) {
            shortest.push(first..ops.len());
        }
    }
    let (mut files, mut warnings) = export_merged(ops, &shortest, &routing.setup, split, &job_name, numbered).map_err(|e| bad(cmd, e.0))?;
    warnings.splice(0..0, changed);
    if moved && let Some(j) = &routing.setup.job {
        warnings.push(Check::serious(format!(
            "X0 Y0 is now on the part's own box, {:.2} x {:.2} mm: this design had no material size set, and was cut as a {:.0} x {:.0} mm sheet with its lower-left corner at 0, 0. Files written then have another zero. To set a size and position, turn off Size to part in Job Setup",
            j.width,
            j.height,
            JobSetup::default().width,
            JobSetup::default().height
        )));
    }
    let serious: Vec<String> = warnings.iter().filter(|w| w.serious).map(|w| w.text.clone()).collect();
    let held = hold && !serious.is_empty();
    let in_reply = path.is_none() && !held;
    let (path, copy) = match path.filter(|_| !held) {
        Some(path) => {
            let (path, copy) = write_out(&path, &mut files)?;
            (Some(path), copy)
        }
        None => (None, None),
    };
    let reply = GcodeExport {
        path,
        copy,
        files: files
            .into_iter()
            .map(|f| GcodeFile { bytes: f.gcode.len(), gcode: in_reply.then(|| f.gcode.clone()), name: f.name, holds: f.holds })
            .collect(),
        warnings: warnings.into_iter().map(|w| w.text).collect(),
        serious,
        held,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(cmd.to_string(), e.to_string()))
}

/// Refuses a job in which a tool has no cutting data for the material, naming each such tool once
/// and the first toolpath that cuts with it.
fn check_cutting_data(routing: &RoutingJob, chosen: &[&ToolpathDef], cmd: &str) -> Result<()> {
    let mut missing: Vec<(String, &str)> = Vec::new();
    for def in chosen {
        for tool in def.kind.tools() {
            let name = tool.name();
            if routing.tools.feeds_for_job(&mut tool.clone(), &routing.setup) == CuttingFit::Missing && missing.iter().all(|(n, _)| *n != name) {
                missing.push((name, &def.name));
            }
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let more = missing.len().saturating_sub(NAMED_IN_ERRORS);
    let mut named = missing.iter().take(NAMED_IN_ERRORS).map(|(tool, tp)| format!("{tool} (toolpath {tp})")).collect::<Vec<_>>().join(", ");
    if more > 0 {
        named.push_str(&format!(" and {more} more"));
    }
    let material = routing.setup.material_name.as_deref().unwrap_or_default();
    Err(bad(
        cmd,
        format!(
            "no cutting data for {material}: {named}. Add it to the tool (Edit Tool, or routing.tool.edit), or pick another tool or material, then export"
        ),
    ))
}

/// `def`'s operations for the export: the result the session keeps for `def`'s inputs as they are
/// now, when it keeps one — the very computation, so a regeneration that ran beside the window
/// spares the export computing again — otherwise computed now. `def` is the toolpath as the job
/// cuts it, so both ways write the same program.
fn kept_or_computed(s: &Session, model: &solidcraft_doc::ModelState, routing: &RoutingJob, def: &ToolpathDef, cmd: &str) -> Result<Vec<Op>> {
    let kept = fingerprint(model, &s.doc.canvases, &routing.setup, def).ok().and_then(|inputs| s.routing_paths.get(def.id, &inputs));
    match kept {
        // Kept under the name the toolpath had when it was computed: a rename computes nothing.
        Some(kept) => Ok(renamed(&def.kind, &kept, &def.name)),
        None => {
            s.routing_paths.counted();
            computed(s, def, cmd)
        }
    }
}

/// The toolpaths a call names (`toolpaths`: ids or names, as `routing.toolpath.paths` finds
/// them), in cutting order; every toolpath when it names none. A name the design lacks is
/// refused with the names it has.
fn chosen<'a>(all: &'a [ToolpathDef], p: &Value, cmd: &str) -> Result<Vec<&'a ToolpathDef>> {
    let keys = match p.get("toolpaths") {
        // Every toolpath that is on; an off one stays in the design but out of the export.
        None | Some(Value::Null) => {
            let on: Vec<&ToolpathDef> = all.iter().filter(|t| t.enabled).collect();
            if on.is_empty() && !all.is_empty() {
                return Err(bad(cmd, "nothing to write: every toolpath is off: turn one on (routing.toolpath.enable) to export it"));
            }
            return Ok(on);
        }
        Some(Value::Array(keys)) => keys,
        Some(_) => return Err(bad(cmd, "`toolpaths` must be a list of toolpath ids or names")),
    };
    if keys.is_empty() {
        return Err(bad(cmd, "`toolpaths` is empty: leave it out to export every toolpath"));
    }
    if keys.len() > MAX_NAMED {
        return Err(bad(cmd, format!("`toolpaths` names {} toolpaths; at most {MAX_NAMED}", keys.len())));
    }
    let mut ids = Vec::with_capacity(keys.len());
    for key in keys {
        let tp = find_toolpath(all, key, cmd)?;
        if !tp.enabled {
            return Err(bad(cmd, format!("toolpath `{}` is off: turn it on (routing.toolpath.enable) to export it", tp.name)));
        }
        ids.push(tp.id);
    }
    Ok(all.iter().filter(|t| ids.contains(&t.id)).collect())
}

/// Writes the files: into a `.zip` when the path names one, else into the folder it names (made
/// when missing). Every path is checked before the first file is written. A file already there is
/// never replaced: when any of the names is taken, the whole export goes out as "<name> copy 1"
/// (the first number free for all of them), so its files stay together. Answers where it wrote and
/// that number; `files` carry the names written.
fn write_out(path: &str, files: &mut [ExportFile]) -> Result<(String, Option<u32>)> {
    let failed = |at: &str, e: std::io::Error| EngineError::Other(format!("{at}: {e}"));
    if solidcraft_io::is_zip_path(path) {
        let (targets, copy) = free_targets(&[path.to_string()])?;
        let path = targets.first().map_or(path, String::as_str);
        solidcraft_io::vfs::check(path).map_err(|e| failed(path, e))?;
        let entries: Vec<(&str, &[u8])> = files.iter().map(|f| (f.name.as_str(), f.gcode.as_bytes())).collect();
        let zip = solidcraft_io::safe_zip::write(&entries).map_err(|e| failed(path, e))?;
        solidcraft_io::vfs::write(path, &zip).map_err(|e| failed(path, e))?;
        return Ok((path.to_string(), copy));
    }
    let wanted: Vec<String> = files.iter().map(|f| std::path::Path::new(path).join(&f.name).to_string_lossy().into_owned()).collect();
    let (targets, copy) = free_targets(&wanted)?;
    for target in &targets {
        solidcraft_io::vfs::check(target).map_err(|e| failed(target, e))?;
    }
    solidcraft_io::vfs::create_dir_all(path).map_err(|e| failed(path, e))?;
    for (target, file) in targets.iter().zip(files) {
        solidcraft_io::vfs::write(target, file.gcode.as_bytes()).map_err(|e| failed(target, e))?;
        if let Some(n) = copy {
            file.name = copy_name(&file.name, n);
        }
    }
    Ok((path.to_string(), copy))
}

/// `wanted` when none of them is there, else each as the first copy that is free for all.
fn free_targets(wanted: &[String]) -> Result<(Vec<String>, Option<u32>)> {
    let free = |targets: &[String]| !targets.iter().any(|t| solidcraft_io::vfs::exists(t));
    if free(wanted) {
        return Ok((wanted.to_vec(), None));
    }
    for n in 1..=MAX_COPIES {
        let targets: Vec<String> = wanted.iter().map(|t| copy_name(t, n)).collect();
        if free(&targets) {
            return Ok((targets, Some(n)));
        }
    }
    Err(EngineError::Other(format!("there are already {MAX_COPIES} copies of this export there: clear some out, or pick another folder")))
}

/// "Pocket 1.nc" as its `n`th copy: "Pocket 1 copy 2.nc". The extension is the last one, as the
/// controller reads it.
fn copy_name(file: &str, n: u32) -> String {
    let p = std::path::Path::new(file);
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    p.with_file_name(format!("{stem} copy {n}{ext}")).to_string_lossy().into_owned()
}
