//! `routing.import_carvepath`: convert a design's Carvepath plugin metadata into the design's
//! routing job, once, on request (plan §10, P10.1). The plugin kept its job, its setups and its
//! copy of its tool library in the design's metadata under `org.carvepath.job` (or the older
//! `org.vcarve-plugin.job`), `org.carvepath.setup` and `org.carvepath.tools`; the design's own
//! routing model is the plugin's engine ported, so the kind parameters, the tools and the setups
//! are the same shapes, and the import is a mapping rather than a translation: the plugin's
//! toolpath object minus the picks deserialises as the design's [`Kind`], its library tools are
//! [`LibTool`]s already, and its setup is a [`Setup`] already.
//!
//! What is not the same shape is mapped by hand, and anything that cannot be mapped is reported,
//! never guessed:
//!
//! - The plugin's picks are `sketch.inspect` profile indices and curve ids in a sketch named by
//!   name; the design's sources are persistent references by feature id and curve ids (D2). A
//!   picked profile index becomes the curve ids bounding its outer loop in the design as it stands
//!   — the native form of the same pick, which survives later edits the index would not. A sketch
//!   gone from the design, a picked profile or curve gone, or a picture that lives in the plugin's
//!   folder rather than the design, leaves the toolpath without the source it needs: the toolpath
//!   is imported and said to need a source again, never retargeted onto something else.
//! - A laser toolpath has no native kind yet (phase 8, decision D4) and is skipped, said.
//! - The plugin's metadata is left in place, so the plugin still opens the design. The toolpath
//!   drawings the plugin made (`"<name> toolpath"` sketches) are offered, not deleted: the reply
//!   lists them, and `delete_drawings` deletes them in the same undo step.
//!
//! Everything is parsed and checked before anything is saved, so a refusal leaves the design
//! byte-identical; the import is one undo step, the session's like every other design edit.

use serde::Deserialize;
use serde_json::{Map, Value, json};

use solidcraft_doc::routing::{MAX_TOOLPATHS, RoutingJob};
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{ImportCarvepathAttention, ImportCarvepathDrawing, ImportCarvepathResult, ImportCarvepathSkipped};
use solidcraft_engine::{Result, Session, find_command};
use solidcraft_feature_routing::compute::check;
use solidcraft_feature_routing::setup::Setup;
use solidcraft_feature_routing::{Kind, LibTool, SourceRef, ToolSnapshot, ToolpathDef, ToolpathId};

use crate::toolpaths::checked_name;
use crate::{IMPORT_CARVEPATH, opt_bool, reject_unknown_fields, value_of};

/// Every key `routing.import_carvepath` knows.
const IMPORT_KEYS: &[&str] = &["delete_drawings"];

/// Where the plugin keeps its job (its `job.rs`: the current key, then the one from before the
/// rename, which the importer reads the same way — its toolpath entries deserialize as they were).
const JOB_KEY: &str = "org.carvepath.job";
const LEGACY_JOB_KEY: &str = "org.vcarve-plugin.job";
/// Where it keeps its Job and Machine Setup (`setup.rs`).
const SETUP_KEY: &str = "org.carvepath.setup";
/// Where it keeps its copy of its tool library (`library.rs`' `DESIGN_KEY`).
const TOOLS_KEY: &str = "org.carvepath.tools";

/// The plugin's job, as its metadata holds it. The job's own `version`, `seconds` and `sources`,
/// and a toolpath's `drawn` and `form`, are the plugin's: nothing here reads them (the design
/// computes its own fingerprints and draws its own toolpaths).
#[derive(Deserialize)]
struct PluginJob {
    #[serde(default)]
    toolpaths: Vec<PluginToolpath>,
}

/// One toolpath of the plugin's job: the picks beside the kind's own fields, which the plugin
/// flattens into the toolpath's object exactly as the design flattens its [`Kind`].
#[derive(Deserialize)]
struct PluginToolpath {
    name: String,
    /// The sketch the toolpath cuts, by name; for the 3D kinds, the body's name.
    #[serde(default)]
    sketch: String,
    /// The `sketch.inspect` profile indices picked; none is every closed profile of the sketch.
    #[serde(default)]
    profiles: Vec<usize>,
    /// The sketch curves picked, by id (open lines for Fluting and Quick Engrave).
    #[serde(default)]
    curves: Vec<String>,
    /// The kind's own fields, flattened beside the ones above. The plugin's `drawn` and `form`
    /// land here too and are ignored: the design's [`Kind`] takes no unknown fields' refusals.
    #[serde(flatten)]
    kind: Map<String, Value>,
}

/// The plugin's copy of its tool library (`library.rs`' `copy_value`): the library's name and the
/// database as its file holds it. The database's `materials` and `machines` lists have no home in
/// the design (its setup keeps the names the job is cut in and on), so only the tools are taken.
#[derive(Deserialize)]
struct PluginTools {
    #[serde(default)]
    library: Option<String>,
    #[serde(default)]
    database: PluginDatabase,
}

#[derive(Deserialize, Default)]
struct PluginDatabase {
    #[serde(default)]
    groups: Vec<PluginGroup>,
}

#[derive(Deserialize)]
struct PluginGroup {
    #[serde(default)]
    tools: Vec<LibTool>,
}

/// A toolpath the import took, as the design holds it.
struct Imported {
    /// The toolpath definition, as it goes into the job.
    def: ToolpathDef,
    /// The toolpath's name as the plugin's job spells it: its drawing is named after that.
    plugin_name: String,
    /// The design's toolpath of that name, when the job already had one: its id, enabled state and
    /// material side are kept, and the import counts the toolpath as updated rather than added.
    existing: Option<ToolpathDef>,
}

pub(crate) fn run_import_carvepath(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, IMPORT_CARVEPATH, IMPORT_KEYS)?;
    let delete_drawings = opt_bool(p, "delete_drawings", IMPORT_CARVEPATH)?.unwrap_or(false);

    // The plugin's data, read from the design's metadata. Nothing is written until all of it is
    // parsed and checked, so a refusal leaves the design byte-identical.
    let job_value = {
        let meta = &s.doc.metadata.0;
        match meta.get(JOB_KEY).filter(|v| !v.is_null()) {
            Some(v) => v.clone(),
            None => match meta.get(LEGACY_JOB_KEY).filter(|v| !v.is_null()) {
                Some(v) => v.clone(),
                None => {
                    return Err(bad(
                        IMPORT_CARVEPATH,
                        format!("this design has no Carvepath data: no `{JOB_KEY}` (or `{LEGACY_JOB_KEY}`) in the design's metadata"),
                    ));
                }
            },
        }
    };
    let plugin_job: PluginJob = serde_json::from_value(job_value).map_err(|e| bad(IMPORT_CARVEPATH, format!("`{JOB_KEY}`: {e}")))?;
    if plugin_job.toolpaths.is_empty() {
        return Err(bad(IMPORT_CARVEPATH, format!("`{JOB_KEY}` holds no toolpaths: there is nothing to import")));
    }

    // The setup and the tool copy, when the design has them: each replaces its half of the design's
    // routing, and each must parse as the design's own shape (the design's `Setup` takes the
    // plugin's unknown keys, the laser's among them, as ignored).
    let setup: Option<Setup> = match s.doc.metadata.0.get(SETUP_KEY).filter(|v| !v.is_null()) {
        Some(v) => Some(serde_json::from_value(v.clone()).map_err(|e| bad(IMPORT_CARVEPATH, format!("`{SETUP_KEY}`: {e}")))?),
        None => None,
    };
    let tools: Option<ToolSnapshot> = match s.doc.metadata.0.get(TOOLS_KEY).filter(|v| !v.is_null()) {
        Some(v) => {
            let plugin: PluginTools = serde_json::from_value(v.clone()).map_err(|e| bad(IMPORT_CARVEPATH, format!("`{TOOLS_KEY}`: {e}")))?;
            let taken: Vec<LibTool> = plugin.database.groups.iter().flat_map(|g| g.tools.clone()).collect();
            if taken.len() > crate::tools::MAX_TOOLS {
                return Err(bad(
                    IMPORT_CARVEPATH,
                    format!("the plugin's library holds {} tools, the most a design keeps is {}", taken.len(), crate::tools::MAX_TOOLS),
                ));
            }
            let snapshot = ToolSnapshot { library: plugin.library, tools: taken };
            snapshot.check().map_err(|e| bad(IMPORT_CARVEPATH, format!("`{TOOLS_KEY}`: {}", e.0)))?;
            Some(snapshot)
        }
        None => None,
    };

    // The toolpaths, one by one: the kind, the name, the model's checks and the source, each said
    // when it cannot be made. `building` is the job as it stands plus what the import takes, so
    // names are checked against both; `next_new_id` walks the design's shared id counter.
    let routing = s.doc.routing.clone().unwrap_or_default();
    let held = &routing.job;
    let mut building = solidcraft_feature_routing::Job::default();
    let mut imported: Vec<Imported> = Vec::new();
    let mut skipped: Vec<ImportCarvepathSkipped> = Vec::new();
    let mut needs_a_source: Vec<ImportCarvepathAttention> = Vec::new();
    let mut next_new_id = s.doc.next_id;
    for tp in &plugin_job.toolpaths {
        let name = tp.name.trim().to_string();
        // The kind: the plugin's object minus the picks, as the design's kind. A laser toolpath is
        // said rather than taken (phase 8, decision D4); anything else that does not parse is said
        // with the parser's reason.
        let kind: Kind = match tp.kind.get("type").and_then(Value::as_str) {
            Some("laser_profile") => {
                skipped.push(ImportCarvepathSkipped { name: name.clone(), why: "laser toolpaths have no native kind yet (phase 8)".into() });
                continue;
            }
            _ => match serde_json::from_value(Value::Object(tp.kind.clone())) {
                Ok(k) => k,
                Err(e) => {
                    skipped.push(ImportCarvepathSkipped { name: name.clone(), why: format!("the design does not take this toolpath: {e}") });
                    continue;
                }
            },
        };
        // The name: the design's own shape (not empty, not too long), checked against the job as it
        // is being built. A toolpath of the same name the design already holds is the update below,
        // not a clash. The plugin's own list keeps one toolpath per name, so a second of the same
        // name in the metadata is said and left out: the first is the one kept.
        if building.toolpaths.iter().any(|t| t.name.eq_ignore_ascii_case(&name)) {
            skipped.push(ImportCarvepathSkipped {
                name: name.clone(),
                why: "the plugin's job holds another toolpath of the same name: the plugin's list keeps one per name, and the first is kept".into(),
            });
            continue;
        }
        let name = match checked_name(&name, &building, None, IMPORT_CARVEPATH) {
            Ok(n) => n,
            Err(e) => {
                skipped.push(ImportCarvepathSkipped { name: tp.name.clone(), why: e.to_string() });
                continue;
            }
        };
        // The model's own checks on the parameters and the tool, before anything is saved.
        if let Err(e) = check(&kind) {
            skipped.push(ImportCarvepathSkipped { name: name.clone(), why: e.0 });
            continue;
        }
        // The source: the plugin's picks in the sketch it named, resolved against the design as it
        // stands. A source that cannot be made leaves the toolpath without one and is said.
        let (sources, attention) = sources_for(s, &kind, &tp.sketch, &tp.profiles, &tp.curves);
        if let Some(e) = sources.iter().find_map(|source| source.validate().err()) {
            skipped.push(ImportCarvepathSkipped { name: name.clone(), why: format!("the toolpath's source: {}", e.0) });
            continue;
        }
        // The toolpath the design holds of that name, if any: the same kind is updated in place,
        // another kind is said rather than overwritten.
        let existing = held.toolpaths.iter().find(|t| t.name.eq_ignore_ascii_case(&name)).cloned();
        if let Some(t) = &existing
            && std::mem::discriminant(&t.kind) != std::mem::discriminant(&kind)
        {
            skipped.push(ImportCarvepathSkipped {
                name,
                why: format!("the design's job already has a {} called `{}`: delete one of them, or rename the other", t.kind.label(), t.name),
            });
            continue;
        }
        let id = match &existing {
            Some(t) => t.id,
            None => {
                if held.toolpaths.len() + imported.iter().filter(|it| it.existing.is_none()).count() + 1 > MAX_TOOLPATHS {
                    return Err(bad(IMPORT_CARVEPATH, format!("the job would hold more than {MAX_TOOLPATHS} toolpaths, the most it keeps")));
                }
                let fresh = ToolpathId(next_new_id);
                next_new_id = next_new_id.checked_add(1).ok_or_else(|| bad(IMPORT_CARVEPATH, "the design's identifier space is exhausted"))?;
                fresh
            }
        };
        let def = ToolpathDef {
            id,
            name: name.clone(),
            sources,
            // No fingerprint: the toolpath has never been computed, and the design recomputes it in
            // the background like any new toolpath (P3.3, P4.4).
            inputs: None,
            enabled: existing.as_ref().is_none_or(|t| t.enabled),
            side: existing.as_ref().map(|t| t.side).unwrap_or_default(),
            kind: kind.clone(),
        };
        building.toolpaths.push(def.clone());
        if let Some(why) = attention {
            needs_a_source.push(ImportCarvepathAttention { name: name.clone(), why });
        }
        imported.push(Imported { def, plugin_name: tp.name.clone(), existing });
    }

    if imported.is_empty() {
        let why = skipped.iter().map(|s| format!("`{}`: {}", s.name, s.why)).collect::<Vec<_>>().join("; ");
        return Err(bad(IMPORT_CARVEPATH, format!("no toolpath of the plugin's job could be imported: {why}")));
    }

    // The plugin's drawing sketches for the toolpaths taken: the offer to delete them. Found in
    // the design as it stands, before the write.
    let model = s.model.state();
    let mut drawings: Vec<ImportCarvepathDrawing> = Vec::new();
    for it in &imported {
        let drawing_name = format!("{} toolpath", it.plugin_name);
        if let Some(ss) = model.sketches.iter().find(|ss| ss.name == drawing_name) {
            drawings.push(ImportCarvepathDrawing { id: ss.feature, name: ss.name.clone() });
        }
    }

    // The write: one undo step. The setup and the tool copy go with the toolpaths when the design
    // had them; the plugin's metadata is left in place, so the plugin still opens the design.
    let doc = std::sync::Arc::make_mut(&mut s.doc);
    let routing = doc.routing.get_or_insert_with(RoutingJob::default);
    if let Some(setup) = setup {
        routing.setup = setup;
    }
    if let Some(tools) = tools {
        routing.tools = tools;
    }
    for it in &imported {
        routing.job.upsert(it.def.clone());
    }
    doc.next_id = next_new_id;

    // The drawings, when asked for: `timeline.delete` runs inside this command, so the deletion is
    // part of the same undo step (the caller's command owns it, as `library.apply` does).
    let mut drawings_deleted: Vec<String> = Vec::new();
    if delete_drawings && !drawings.is_empty() {
        let names: Vec<&str> = drawings.iter().map(|d| d.name.as_str()).collect();
        let spec = find_command("timeline.delete").ok_or_else(|| bad(IMPORT_CARVEPATH, "timeline.delete is not available"))?;
        let reply = spec.run_nested(s, &json!({"features": names}))?;
        let deleted: Vec<u64> = reply["deleted"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
        drawings_deleted = drawings.iter().filter(|d| deleted.contains(&d.id)).map(|d| d.name.clone()).collect();
    }

    value_of(
        &ImportCarvepathResult {
            imported: imported.iter().filter(|it| it.existing.is_none()).count(),
            updated: imported.iter().filter(|it| it.existing.is_some()).count(),
            skipped,
            needs_a_source,
            drawings,
            drawings_deleted,
        },
        IMPORT_CARVEPATH,
    )
}

/// The toolpath's sources, from the plugin's picks in the sketch it named, and why its source needs
/// picking again when one cannot be made. The 3D kinds cut a body or a picture: the body maps to a
/// [`SourceRef::Body`] by its name, and a picture (a 3D toolpath made from an image, or a Photo
/// V-carve) lives in the plugin's folder rather than the design, so it maps to nothing and is said.
/// The sketch kinds' picks become the design's persistent references: each picked profile index,
/// the curve ids bounding its outer loop in the design as it stands; each picked curve, its id.
/// Nothing picked is every closed profile of the sketch, as the plugin's was.
fn sources_for(s: &Session, kind: &Kind, sketch_name: &str, profiles: &[usize], curves: &[String]) -> (Vec<SourceRef>, Option<String>) {
    let picture = "the picture is the plugin's, not the design's: pick a canvas for it".to_string();
    match kind {
        Kind::PhotoVcarve(_) => (vec![], Some(picture)),
        Kind::Roughing3d(p) if p.image.is_some() => (vec![], Some(picture)),
        Kind::Finishing3d(p) if p.image.is_some() => (vec![], Some(picture)),
        // The other 3D kinds' sketch field names the body they cut.
        Kind::Roughing3d(_) | Kind::Finishing3d(_) => (vec![SourceRef::Body { name: sketch_name.to_string(), seen_pieces: Vec::new() }], None),
        _ => sketch_sources(s, sketch_name, profiles, curves),
    }
}

/// The sketch kinds' sources: the picks resolved against the design's sketch of that name.
fn sketch_sources(s: &Session, sketch_name: &str, profiles: &[usize], curves: &[String]) -> (Vec<SourceRef>, Option<String>) {
    let model = s.model.state();
    let Some(ss) = model.sketches.iter().find(|ss| ss.name == sketch_name) else {
        return (vec![], Some(format!("sketch '{sketch_name}' is not in the design: pick what the toolpath cuts")));
    };
    let mut sources = Vec::new();
    let mut lost: Vec<String> = Vec::new();
    if !profiles.is_empty() {
        let mut loops = Vec::new();
        for &index in profiles {
            match ss.profiles.get(index) {
                Some(p) => loops.push(solidcraft_sketch::distinct_curves(&p.outer_curves)),
                None => lost.push(format!("picked profile {index}")),
            }
        }
        if !loops.is_empty() {
            sources.push(SourceRef::Profiles { sketch: ss.feature, loops });
        }
    }
    if !curves.is_empty() {
        let held: Vec<&str> = ss.sketch.curves.iter().map(|c| c.id.as_str()).collect();
        for id in curves.iter().filter(|id| !held.contains(&id.as_str())) {
            lost.push(format!("picked curve '{id}'"));
        }
        sources.push(SourceRef::Curves { sketch: ss.feature, curves: curves.to_vec() });
    }
    if profiles.is_empty() && curves.is_empty() {
        // Nothing picked: every closed profile of the sketch, as the plugin's was.
        sources.push(SourceRef::Profiles { sketch: ss.feature, loops: Vec::new() });
    }
    let attention = match (lost.is_empty(), sources.is_empty()) {
        (true, _) => None,
        (false, true) => Some(format!("{} gone from sketch '{sketch_name}': pick what the toolpath cuts", lost.join(", "))),
        (false, false) => Some(format!("{} gone from sketch '{sketch_name}': the toolpath cuts what is left, or pick again", lost.join(", "))),
    };
    (sources, attention)
}
