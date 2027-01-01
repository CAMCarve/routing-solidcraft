//! What a design saves about its routing job — the setups, the tools it uses and its toolpath
//! definitions, in cutting order (`Document.routing`). The model is `solidcraft-feature-routing`'s
//! and its types are what a design saves; this module is the document's part: the toolpath ids
//! join the design's shared id space, and a loaded file's duplicate toolpath ids are repaired as
//! the design opens.
//!
//! Computed paths are a derived cache and are never saved — a design saves definitions only, and
//! they are recomputed when a design opens or a toolpath goes stale. Each toolpath's sources are
//! persistent references to what it cuts (D2, `solidcraft-feature-routing`'s `SourceRef`); finding
//! what a reference names now is [`crate::routing_follow`]'s. Each toolpath also saves the
//! fingerprint of everything it was last computed from (`inputs`): [`crate::routing_fingerprint`]
//! takes it from the design as it stands, and compares the two to say whether the toolpath is up to
//! date, stale, or in need of attention.

use serde::{Deserialize, Serialize};
use solidcraft_feature_routing::{Job, Setup, ToolSnapshot, ToolpathDef};

use crate::{DocError, Document, Result};

/// A design's routing job may not hold more toolpaths than this: past it the file is damaged or
/// hostile, and the load refuses it the way a feature list past [`crate::document::MAX_FEATURES`]
/// is refused.
pub const MAX_TOOLPATHS: usize = 10_000;

/// What a design saves about its routing job: the Job Setup and CNC Setup, a snapshot of the
/// library tools its toolpaths use, and the toolpath definitions, in cutting order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RoutingJob {
    /// The Job Setup and CNC Setup halves, and the material, machine and library names.
    pub setup: Setup,
    /// The library tools the design's toolpaths use, copied in when a toolpath picked one, so
    /// the design stays complete without the library file.
    pub tools: ToolSnapshot,
    /// The toolpath definitions, in cutting order, each under its stable id.
    pub job: Job,
}

impl RoutingJob {
    /// `toolpath` as the job cuts it with `setup`: its tools with the cutting data for the job's
    /// material and machine ([`ToolSnapshot::for_job`]), and a finishing pocket with the pockets it
    /// finishes read in ([`Job::resolved`]). What computing, fingerprinting and exporting read.
    pub fn cut_of(&self, toolpath: &ToolpathDef, setup: &Setup) -> ToolpathDef {
        let prepare = |d: &ToolpathDef| self.tools.for_job(d, setup);
        self.job.resolved(prepare(toolpath), prepare)
    }
}

/// What opening a design does for its routing section: refuse a toolpath list past its ceiling,
/// and renumber duplicate toolpath ids. Called from the load path after the id floor has run
/// (`crate::format`), the way plate keys are minted there.
///
/// A loaded file is hostile input: two toolpaths under one id make the list's editing act on the
/// first one and a removal drop both. The first occurrence keeps its id, the file's own reference
/// point; each later one gets a fresh id from the design's shared counter — past every id the file
/// holds, so nothing collides and the counter stays past everything after this — the toolpath
/// keeps its place in the list, and the repair is said in the document's load warnings. Nothing
/// is lost, and the next save writes the consistent list.
pub(crate) fn on_load(d: &mut Document) -> Result<()> {
    if let Some(job) = d.routing.as_ref()
        && job.job.toolpaths.len() > MAX_TOOLPATHS
    {
        return Err(DocError::Invalid(format!(
            "damaged design: a routing job has too many toolpaths: {} (the most is {MAX_TOOLPATHS})",
            job.job.toolpaths.len()
        )));
    }
    let Some(job) = d.routing.as_mut() else { return Ok(()) };
    // A toolpath's sources are pick lists read straight from the file: past their bounds the
    // file is damaged or hostile, and the load refuses it the way the toolpath ceiling is. Its
    // fingerprint is cache state in the same position: anything but 64 hex digits is refused.
    for toolpath in &job.job.toolpaths {
        for source in &toolpath.sources {
            source.validate().map_err(|e| DocError::Invalid(format!("damaged design: routing source: {}", e.0)))?;
        }
        if let Some(inputs) = &toolpath.inputs
            && !solidcraft_feature_routing::is_fingerprint(inputs.as_str())
        {
            return Err(DocError::Invalid("damaged design: a toolpath's fingerprint is not 64 hex digits".into()));
        }
    }
    if job.job.merges.len() > MAX_TOOLPATHS {
        return Err(DocError::Invalid(format!(
            "damaged design: a routing job has too many merges: {} (the most is {MAX_TOOLPATHS})",
            job.job.merges.len()
        )));
    }
    if job.job.repair_merges() {
        d.load_warnings.push("routing: merged toolpaths named a toolpath the job lacks or one twice; it was taken out of the merge".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for toolpath in &mut job.job.toolpaths {
        if seen.insert(toolpath.id.0) {
            continue;
        }
        let fresh = d.next_id;
        d.next_id = fresh.checked_add(1).ok_or_else(|| DocError::Invalid("damaged design: the id space is exhausted".into()))?;
        toolpath.id = solidcraft_feature_routing::ToolpathId(fresh);
        d.load_warnings.push(format!(
            "routing: toolpath `{}` repeated a toolpath id already used in this job; it was given a new one so the list stays consistent",
            toolpath.name
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::collections::BTreeSet;

    use serde_json::{Value, json};
    use solidcraft_feature_routing::{
        CanvasId, ChamferParams, DrillParams, EngraveParams, FINGERPRINT_HEX_LEN, Fingerprint, FinishParams, FluteParams, InlayParams, InlayPart,
        JobSetup, Kind, LaserParams, LibTool, MAX_CURVES_PER_LOOP, MAX_LOOPS, MachineSetup, Merge, MergeOrder, PhotoParams, PocketParams,
        PrismParams, ProfileParams, RoughParams, SourceRef, ThreadParams, Tool, ToolpathDef, ToolpathId, VCarveParams,
    };

    use super::*;

    /// One toolpath of every kind, ids distinct, a few non-default values so a field the round
    /// trip drops shows up as a difference.
    fn every_kind() -> Vec<ToolpathDef> {
        vec![
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(1),
                name: "Profile 1".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::Profile(ProfileParams { depth: 6.0, ..Default::default() }),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(2),
                name: "Pocket 2".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::Pocket(PocketParams { depth: 4.0, ..Default::default() }),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(3),
                name: "Drill 3".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::Drill(DrillParams { depth: 8.0, ..Default::default() }),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(4),
                name: "Chamfer 4".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::Chamfer(ChamferParams { width: 2.0, ..Default::default() }),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(5),
                name: "Inlay 5".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::Inlay {
                    inlay: InlayParams::default(),
                    params: VCarveParams::default(),
                    v_tool: Tool { diameter: 6.0, ..Default::default() },
                    clear_tool: Some(Tool { diameter: 3.0, ..Default::default() }),
                    part: InlayPart::Male,
                },
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(6),
                name: "Quick engrave 6".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::QuickEngrave(EngraveParams { depth: 0.2, ..Default::default() }),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(7),
                name: "Fluting 7".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::Fluting(FluteParams { depth: 1.5, ..Default::default() }),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(8),
                name: "Prism 8".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::Prism(PrismParams { height: 3.0, ..Default::default() }),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(9),
                name: "Thread mill 9".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::ThreadMill(ThreadParams::default()),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(10),
                name: "V-carve 10".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::Vcarve { params: VCarveParams::default(), v_tool: Tool { diameter: 9.525, ..Default::default() }, clear_tool: None },
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(11),
                name: "Roughing 11".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::Roughing3d(RoughParams { allowance: 0.5, ..Default::default() }),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(12),
                name: "Finishing 12".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::Finishing3d(FinishParams::default()),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(13),
                name: "PhotoV-carve 13".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::PhotoVcarve(PhotoParams::default()),
            },
            ToolpathDef {
                copies: None,
                enabled: true,
                side: Default::default(),
                id: ToolpathId(14),
                name: "Laser Profile 14".into(),
                sources: vec![],
                inputs: None,
                kind: Kind::LaserProfile(LaserParams { bridges: 3, ..Default::default() }),
            },
        ]
    }

    /// A design with a routing job: both setup halves, a two-tool snapshot, and the toolpath of
    /// every kind. `next_id` past every id in it, so a load does not have to raise it.
    fn routed(next_id: u64) -> Document {
        let mut doc = Document::new("Routed");
        doc.next_id = next_id;
        doc.routing = Some(RoutingJob {
            setup: Setup {
                job: Some(JobSetup { width: 300.0, height: 200.0, thickness: 18.0, ..Default::default() }),
                machine: Some(MachineSetup { safe_z: 5.0, ..Default::default() }),
                material_name: Some("MDF".into()),
                machine_name: Some("Router 1".into()),
                library: Some("shop-tools".into()),
                ..Default::default()
            },
            tools: ToolSnapshot {
                library: Some("shop-tools".into()),
                tools: vec![
                    LibTool { id: "t1".into(), name: "6 mm end mill".into(), ..Default::default() },
                    LibTool { id: "t2".into(), name: "60 degree v-bit".into(), ..Default::default() },
                ],
            },
            job: Job { toolpaths: every_kind(), ..Job::default() },
        });
        doc
    }

    #[test]
    fn routing_round_trips_through_a_design() {
        let doc = routed(1000);
        let text = doc.to_json();
        // The section is saved under "routing", with the job's toolpaths nested under it.
        let file: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(file["routing"]["job"]["toolpaths"].as_array().unwrap().len(), 14);
        let back = Document::from_json(&text).unwrap();
        assert_eq!(back, doc);
    }

    #[test]
    fn a_design_without_routing_saves_no_routing_field() {
        let doc = Document::new("Old");
        let text = doc.to_json();
        let file: Value = serde_json::from_str(&text).unwrap();
        // (The text does name "routing-job" in `format_pending`, as every design does while the
        // change is pending; what matters is that the section itself is not saved.)
        assert!(file.get("routing").is_none(), "a design without a routing job saves no section");
        let back = Document::from_json(&text).unwrap();
        assert_eq!(back, doc);
        assert!(back.routing.is_none());
    }

    #[test]
    fn duplicate_toolpath_ids_are_renumbered_on_load() {
        let mut doc = Document::new("Routed");
        doc.routing = Some(RoutingJob {
            job: Job {
                toolpaths: vec![
                    ToolpathDef {
                        copies: None,
                        enabled: true,
                        side: Default::default(),
                        id: ToolpathId(7),
                        name: "First".into(),
                        sources: vec![],
                        inputs: None,
                        kind: Kind::Profile(ProfileParams::default()),
                    },
                    ToolpathDef {
                        copies: None,
                        enabled: true,
                        side: Default::default(),
                        id: ToolpathId(3),
                        name: "Second".into(),
                        sources: vec![],
                        inputs: None,
                        kind: Kind::Pocket(PocketParams::default()),
                    },
                    ToolpathDef {
                        copies: None,
                        enabled: true,
                        side: Default::default(),
                        id: ToolpathId(7),
                        name: "Third".into(),
                        sources: vec![],
                        inputs: None,
                        kind: Kind::Drill(DrillParams::default()),
                    },
                ],
                ..Job::default()
            },
            ..Default::default()
        });
        let back = Document::from_json(&doc.to_json()).unwrap();
        let job = back.routing.clone().unwrap().job;
        let ids: Vec<u64> = job.toolpaths.iter().map(|t| t.id.0).collect();
        // Both repeats are kept, in their places: the first keeps its id, the repeat gets a
        // fresh one past every id the file held.
        assert_eq!(ids.len(), 3);
        assert_eq!(ids[0], 7);
        assert_eq!(ids[1], 3);
        assert!(ids[2] > 7, "the fresh id is past everything the file held, got {ids:?}");
        let unique: BTreeSet<u64> = ids.iter().copied().collect();
        assert_eq!(unique.len(), 3);
        // The repair is said in the load warnings, naming the toolpath.
        assert_eq!(back.load_warnings.len(), 1);
        assert!(back.load_warnings[0].contains("Third"), "{}", back.load_warnings[0]);
        // The counter is past everything after the repair.
        assert!(back.next_id > ids[2]);
        // The repaired list edits by id the way it should: a removal drops exactly one...
        let mut job = job;
        assert!(job.remove(ToolpathId(7)));
        assert_eq!(job.toolpaths.len(), 2);
        assert!(job.toolpaths.iter().any(|t| t.name == "Third"));
        // ...and a move finds the renumbered one.
        assert!(job.move_to(ToolpathId(ids[2]), 0));
        assert_eq!(job.toolpaths[0].name, "Third");
        // Saving again writes the consistent list, and it loads without further repair.
        let again = Document::from_json(&back.to_json()).unwrap();
        assert!(again.load_warnings.is_empty());
        assert_eq!(again.routing, back.routing);
    }

    #[test]
    fn a_routing_job_past_its_ceiling_is_refused() {
        let mut doc = Document::new("Huge");
        doc.routing = Some(RoutingJob {
            job: Job {
                toolpaths: (0..=MAX_TOOLPATHS)
                    .map(|i| ToolpathDef {
                        copies: None,
                        enabled: true,
                        side: Default::default(),
                        id: ToolpathId(i as u64 + 1),
                        name: format!("Toolpath {}", i + 1),
                        sources: vec![],
                        inputs: None,
                        kind: Kind::Profile(ProfileParams::default()),
                    })
                    .collect(),
                ..Job::default()
            },
            ..Default::default()
        });
        assert_eq!(doc.routing.as_ref().unwrap().job.toolpaths.len(), MAX_TOOLPATHS + 1);
        let err = Document::from_json(&doc.to_json()).unwrap_err();
        assert!(err.to_string().contains("too many toolpaths"), "{err}");
        // At the ceiling it loads.
        doc.routing.as_mut().unwrap().job.toolpaths.pop();
        let back = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(back.routing.unwrap().job.toolpaths.len(), MAX_TOOLPATHS);
    }

    #[test]
    fn hostile_routing_shapes_are_refused() {
        let text = routed(1000).to_json();
        let shapes = [
            ("the section a number", json!(5)),
            ("the toolpaths not a list", json!({"setup": {}, "tools": {}, "job": {"toolpaths": "nope"}})),
            ("a toolpath without an id", json!({"job": {"toolpaths": [{"name": "x", "type": "profile"}]}})),
            ("a toolpath of an unknown kind", json!({"job": {"toolpaths": [{"id": 1, "name": "x", "type": "nonsense"}]}})),
            ("the setup an unknown unit", json!({"setup": {"job": {"units": "parsecs"}}})),
            (
                "a source of an unknown type",
                json!({"job": {"toolpaths": [{"id": 1, "name": "x", "type": "profile", "sources": [{"type": "nonsense"}]}]}}),
            ),
        ];
        for (what, routing) in shapes {
            let mut file: Value = serde_json::from_str(&text).unwrap();
            file["routing"] = routing;
            let err = Document::from_json(&file.to_string()).unwrap_err();
            assert!(!err.to_string().is_empty(), "{what} should be refused with a reason");
        }
    }

    #[test]
    fn a_newer_file_with_routing_keeps_it() {
        let doc = routed(1000);
        let mut file: Value = serde_json::from_str(&doc.to_json()).unwrap();
        file["format"] = json!(crate::format::format_string(crate::format::FORMAT + 1));
        file["format_pending"] = json!(["a-later-change"]);
        let opened = Document::from_json(&file.to_string()).unwrap();
        // The newer-file warning, and the section parses: this build knows it.
        let report = opened.newer_file.as_ref().unwrap();
        assert_eq!(report.unknown_changes, ["a-later-change"]);
        assert!(report.notice().starts_with("Saved by a newer SolidCraft"), "{}", report.notice());
        assert_eq!(opened.routing, doc.routing);
        // Saving keeps the file's own number and change list, and the routing section.
        let again: Value = serde_json::from_str(&opened.to_json()).unwrap();
        assert_eq!(again["format"], file["format"]);
        assert_eq!(again["routing"], file["routing"]);
        assert!(again["format_pending"].as_array().unwrap().contains(&json!("a-later-change")));
        assert_eq!(Document::from_json(&opened.to_json()).unwrap(), opened);
    }

    #[test]
    fn sources_round_trip_through_a_design() {
        let mut doc = routed(1000);
        let sources = vec![
            SourceRef::Profiles { sketch: 1, loops: vec![vec!["c1".to_string(), "c2".into()], vec![]], sides: vec![] },
            SourceRef::Curves { sketch: 1, curves: vec!["l1".into()] },
            SourceRef::Body { name: "Body1".into(), seen_pieces: vec![], picked_as: None },
            SourceRef::Body { name: "Body2".into(), seen_pieces: vec!["Body2 (2)".into()], picked_as: None },
            SourceRef::Canvas { canvas: CanvasId::Numbered(7) },
            SourceRef::Canvas { canvas: CanvasId::Text("4f7a2c9e01b3d5687901234567".into()) },
        ];
        doc.routing.as_mut().unwrap().job.toolpaths[0].sources = sources.clone();
        let back = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(back.routing.unwrap().job.toolpaths[0].sources, sources);
        // The file names each reference's type, and the ids and names ride as they are. An empty
        // seen_pieces saves no field, the way an empty sources list does. A canvas's id rides as
        // the number an older design saved it as, or as the characters a random id writes.
        let file: Value = serde_json::from_str(&doc.to_json()).unwrap();
        let first = &file["routing"]["job"]["toolpaths"][0];
        assert_eq!(first["sources"][0]["type"], json!("profiles"));
        assert_eq!(first["sources"][0]["sketch"], json!(1));
        assert_eq!(first["sources"][0]["loops"][0], json!(["c1", "c2"]));
        assert_eq!(first["sources"][1]["type"], json!("curves"));
        assert_eq!(first["sources"][1]["curves"], json!(["l1"]));
        assert_eq!(first["sources"][2]["type"], json!("body"));
        assert_eq!(first["sources"][2]["name"], json!("Body1"));
        assert!(first["sources"][2].get("seen_pieces").is_none());
        assert_eq!(first["sources"][3]["seen_pieces"], json!(["Body2 (2)"]));
        assert_eq!(first["sources"][4], json!({"type": "canvas", "canvas": 7}));
        assert_eq!(first["sources"][5], json!({"type": "canvas", "canvas": "4f7a2c9e01b3d5687901234567"}));
    }

    #[test]
    fn a_toolpath_without_sources_saves_no_sources_field() {
        let doc = routed(1000);
        let file: Value = serde_json::from_str(&doc.to_json()).unwrap();
        for toolpath in file["routing"]["job"]["toolpaths"].as_array().unwrap() {
            assert!(toolpath.get("sources").is_none(), "a toolpath with no sources saves no field");
        }
        let back = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(back, doc);
    }

    #[test]
    fn a_source_past_its_bounds_is_refused_on_load() {
        let mut doc = Document::new("Routed");
        doc.routing = Some(RoutingJob {
            job: Job {
                toolpaths: vec![ToolpathDef {
                    copies: None,
                    enabled: true,
                    side: Default::default(),
                    id: ToolpathId(1),
                    name: "Profile 1".into(),
                    sources: vec![SourceRef::Profiles { sketch: 1, loops: vec![vec!["c1".into(); MAX_CURVES_PER_LOOP + 1]], sides: vec![] }],
                    inputs: None,
                    kind: Kind::Profile(ProfileParams::default()),
                }],
                ..Job::default()
            },
            ..Default::default()
        });
        let err = Document::from_json(&doc.to_json()).unwrap_err();
        assert!(err.to_string().contains("damaged design"), "{err}");
        assert!(err.to_string().contains("curves"), "{err}");
        // Within the bounds it loads, every variant.
        doc.routing.as_mut().unwrap().job.toolpaths[0].sources = vec![
            SourceRef::Profiles { sketch: 1, loops: vec![vec!["c1".into(); MAX_CURVES_PER_LOOP]; MAX_LOOPS], sides: vec![] },
            SourceRef::Curves { sketch: 1, curves: vec!["l1".into(); MAX_CURVES_PER_LOOP] },
            SourceRef::Body { name: "Body1".into(), seen_pieces: vec![], picked_as: None },
        ];
        assert!(Document::from_json(&doc.to_json()).is_ok());
    }

    #[test]
    fn inputs_round_trip_through_a_design() {
        let mut doc = routed(1000);
        let hex = "a1b2c3d4e5f60718".repeat(4);
        let fingerprint = Fingerprint::parse(&hex).unwrap();
        doc.routing.as_mut().unwrap().job.toolpaths[0].inputs = Some(fingerprint.clone());
        // The digest saves under the toolpath that computed it; the others save no field, the way
        // a toolpath with no sources saves none.
        let file: Value = serde_json::from_str(&doc.to_json()).unwrap();
        assert_eq!(file["routing"]["job"]["toolpaths"][0]["inputs"], json!(hex));
        assert!(file["routing"]["job"]["toolpaths"][1].get("inputs").is_none());
        let back = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(back.routing.unwrap().job.toolpaths[0].inputs, Some(fingerprint));
    }

    #[test]
    fn a_fingerprint_that_is_not_hex_is_refused_on_load() {
        let text = routed(1000).to_json();
        let shapes = [
            ("a short digest", json!("abc")),
            ("a long digest", json!("a".repeat(FINGERPRINT_HEX_LEN + 1))),
            ("an uppercase digit", json!("A".repeat(FINGERPRINT_HEX_LEN))),
            ("a non-hex digit", json!(format!("{}g", "a".repeat(FINGERPRINT_HEX_LEN - 1)))),
            // (A number where the digest is never reaches the load rule: serde refuses it as a
            // wrong type first, the way it refuses every other field of the wrong type.)
        ];
        for (what, inputs) in shapes {
            let mut file: Value = serde_json::from_str(&text).unwrap();
            file["routing"]["job"]["toolpaths"][0]["inputs"] = inputs;
            let err = Document::from_json(&file.to_string()).unwrap_err();
            assert!(err.to_string().contains("fingerprint"), "{what} should be refused as a fingerprint, got: {err}");
        }
        // The right shape loads.
        let mut file: Value = serde_json::from_str(&text).unwrap();
        file["routing"]["job"]["toolpaths"][0]["inputs"] = json!("a".repeat(FINGERPRINT_HEX_LEN));
        assert!(Document::from_json(&file.to_string()).is_ok());
    }

    #[test]
    fn duplicate_id_repair_keeps_each_toolpaths_own_fingerprint() {
        // A fingerprint keyed by id would have to be remapped when the repair renumbers a toolpath.
        // Riding on the toolpath itself, there is nothing to remap — the renumbered toolpath keeps
        // its own digest, and the file's other toolpaths keep theirs.
        let first = Fingerprint::parse(&"a1b2c3d4e5f60718".repeat(4)).unwrap();
        let third = Fingerprint::parse(&"9876543210fedcba".repeat(4)).unwrap();
        let mut doc = Document::new("Routed");
        doc.routing = Some(RoutingJob {
            job: Job {
                toolpaths: vec![
                    ToolpathDef {
                        copies: None,
                        enabled: true,
                        side: Default::default(),
                        id: ToolpathId(7),
                        name: "First".into(),
                        sources: vec![],
                        inputs: Some(first.clone()),
                        kind: Kind::Profile(ProfileParams::default()),
                    },
                    ToolpathDef {
                        copies: None,
                        enabled: true,
                        side: Default::default(),
                        id: ToolpathId(3),
                        name: "Second".into(),
                        sources: vec![],
                        inputs: None,
                        kind: Kind::Pocket(PocketParams::default()),
                    },
                    ToolpathDef {
                        copies: None,
                        enabled: true,
                        side: Default::default(),
                        id: ToolpathId(7),
                        name: "Third".into(),
                        sources: vec![],
                        inputs: Some(third.clone()),
                        kind: Kind::Drill(DrillParams::default()),
                    },
                ],
                ..Job::default()
            },
            ..Default::default()
        });
        let back = Document::from_json(&doc.to_json()).unwrap();
        let job = back.routing.unwrap().job;
        assert_eq!(job.toolpaths[0].id, ToolpathId(7));
        assert_eq!(job.toolpaths[0].inputs, Some(first));
        assert_eq!(job.toolpaths[1].inputs, None);
        let renumbered = &job.toolpaths[2];
        assert_ne!(renumbered.id, ToolpathId(7), "the repeat is renumbered");
        assert_eq!(renumbered.name, "Third");
        assert_eq!(renumbered.inputs, Some(third), "the renumbered toolpath keeps its own fingerprint");
    }

    /// A design keeps its merges; a file's merge that names a toolpath the job lacks loses it, and
    /// says so. The merge's id is one of the design's: the next new thing gets another.
    #[test]
    fn merged_toolpaths_come_back_and_a_wrong_one_is_put_right() {
        let mut doc = Document::new("Routed");
        let merge =
            |ids: &[u64]| Merge { id: 90, name: "Both".into(), toolpaths: ids.iter().map(|i| ToolpathId(*i)).collect(), order: MergeOrder::Shortest };
        doc.routing = Some(RoutingJob { job: Job { toolpaths: every_kind(), merges: vec![merge(&[2, 1])] }, ..Default::default() });
        let mut back = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(back.routing.as_ref().unwrap().job.merges, [merge(&[2, 1])]);
        assert!(back.load_warnings.is_empty(), "{:?}", back.load_warnings);
        assert_eq!(back.allocate_id().unwrap(), 91);

        doc.routing.as_mut().unwrap().job.merges = vec![merge(&[2, 1, 5_000])];
        let back = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(back.routing.unwrap().job.merges, [merge(&[2, 1])]);
        assert!(back.load_warnings.iter().any(|w| w.contains("merge")), "{:?}", back.load_warnings);
    }
}
