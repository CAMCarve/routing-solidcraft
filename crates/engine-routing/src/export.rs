//! `routing.export_gcode`: the design's toolpaths as G-code files for the job's machine.
//!
//! The command reads the toolpaths, computes each from its sources as they are now (the same
//! computation `routing.toolpath.paths` reports; a result the session keeps for those very inputs
//! answers without computing), gives each Tool Database tool the job
//! material's feeds, and hands the operations to the model's export (`export_files`: checks,
//! placement on the machine, files and programs). It writes the files into a folder or a `.zip`,
//! or returns their text when no path is given. It never changes the design.

use serde_json::Value;
use solidcraft_doc::routing::RoutingJob;
use solidcraft_doc::routing_fingerprint::fingerprint;
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{GcodeExport, GcodeFile, RoutingExportSplit};
use solidcraft_engine::{EngineError, Result, Session};
use solidcraft_feature_routing::{ExportFile, Op, Split, ToolpathDef, export_files, require_job};

use crate::toolpaths::{check_found, computed, find_toolpath};
use crate::{opt_bool, opt_enum, opt_str, reject_unknown_fields};

pub(crate) const EXPORT_GCODE: &str = "routing.export_gcode";
/// Every key `routing.export_gcode` knows.
const KEYS: &[&str] = &["path", "toolpaths", "files", "numbered", "name"];
/// The most toolpaths one call may name.
const MAX_NAMED: usize = 1_000;
/// The job's name when neither the call nor the design gives one.
const DEFAULT_JOB_NAME: &str = "Routing job";

pub(crate) fn run_export_gcode(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = EXPORT_GCODE;
    reject_unknown_fields(p, cmd, KEYS)?;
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
    let routing = s.doc.routing.clone().unwrap_or_default();
    // The Job Setup first: without one nothing is computed for an export that cannot be written.
    require_job(&routing.setup).map_err(|e| bad(cmd, e.0))?;
    let chosen = chosen(&routing.job.toolpaths, p, cmd)?;
    let mut ops: Vec<(String, Op, solidcraft_feature_routing::setup::Side)> = Vec::new();
    let model = s.model.state();
    for def in chosen {
        check_found(s, &def.sources, cmd)?;
        let mut fed = def.clone();
        routing.tools.feeds_for_job(fed.kind.tool_mut(), &routing.setup);
        for op in kept_or_computed(s, &model, &routing, def, &fed, cmd)? {
            ops.push((fed.name.clone(), op, fed.side));
        }
    }
    let (files, warnings) = export_files(ops, &routing.setup, split, &job_name, numbered).map_err(|e| bad(cmd, e.0))?;
    if let Some(path) = &path {
        write_out(path, &files)?;
    }
    let reply = GcodeExport {
        path: path.clone(),
        files: files
            .into_iter()
            .map(|f| GcodeFile { bytes: f.gcode.len(), gcode: path.is_none().then(|| f.gcode.clone()), name: f.name, holds: f.holds })
            .collect(),
        warnings,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(cmd.to_string(), e.to_string()))
}

/// `def`'s operations for the export: the result the session keeps for `def`'s inputs as they are
/// now, when it keeps one — the very computation, so a regeneration that ran beside the window
/// spares the export computing again — with the job material's feeds given to the toolpath's own
/// tool, as `fed` has them; otherwise computed now from `fed`. The feeds move no point of the cut
/// (`feeds_for_job` writes the feed, plunge feed, speed and power alone), so both ways write the
/// same program.
fn kept_or_computed(
    s: &Session,
    model: &solidcraft_doc::ModelState,
    routing: &RoutingJob,
    def: &ToolpathDef,
    fed: &ToolpathDef,
    cmd: &str,
) -> Result<Vec<Op>> {
    let kept = fingerprint(model, &s.doc.canvases, &routing.setup, def).ok().and_then(|inputs| s.routing_paths.get(def.id, &inputs));
    let Some(kept) = kept else {
        s.routing_paths.counted();
        return computed(s, fed, cmd);
    };
    let held = def.kind.tool();
    Ok(kept
        .iter()
        .map(|op| {
            let mut op = op.clone();
            if op.tool == *held {
                op.tool = fed.kind.tool().clone();
            }
            op
        })
        .collect())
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
/// when missing). Every path is checked before the first file is written.
fn write_out(path: &str, files: &[ExportFile]) -> Result<()> {
    let failed = |at: &str, e: std::io::Error| EngineError::Other(format!("{at}: {e}"));
    if solidcraft_io::is_zip_path(path) {
        solidcraft_io::vfs::check(path).map_err(|e| failed(path, e))?;
        let entries: Vec<(&str, &[u8])> = files.iter().map(|f| (f.name.as_str(), f.gcode.as_bytes())).collect();
        let zip = solidcraft_io::safe_zip::write(&entries).map_err(|e| failed(path, e))?;
        return solidcraft_io::vfs::write(path, &zip).map_err(|e| failed(path, e));
    }
    let targets: Vec<String> = files.iter().map(|f| std::path::Path::new(path).join(&f.name).to_string_lossy().into_owned()).collect();
    for target in &targets {
        solidcraft_io::vfs::check(target).map_err(|e| failed(target, e))?;
    }
    solidcraft_io::vfs::create_dir_all(path).map_err(|e| failed(path, e))?;
    for (target, file) in targets.iter().zip(files) {
        solidcraft_io::vfs::write(target, file.gcode.as_bytes()).map_err(|e| failed(target, e))?;
    }
    Ok(())
}
