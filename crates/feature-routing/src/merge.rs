//! Merged toolpaths: several of a job's toolpaths that one tool cuts in one go. Each keeps its own
//! place in the list, its sources and its settings; the merge only says that the export cuts them
//! together, at the place of the first, and in which order.

use serde::{Deserialize, Serialize};

use crate::job::{Job, ToolpathDef, ToolpathId};

/// The order a merge's toolpaths are cut in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeOrder {
    /// One toolpath after another, as the job lists them.
    #[default]
    Listed,
    /// The nearest piece next, whichever toolpath it is of (`solidcore_toolpath::merged_order`).
    Shortest,
}

/// Toolpaths cut together.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Merge {
    /// Its stable id, from the document's id source.
    pub id: u64,
    /// The name of its file, no toolpath's.
    pub name: String,
    /// Its toolpaths. The job's list says which goes first.
    pub toolpaths: Vec<ToolpathId>,
    #[serde(default)]
    pub order: MergeOrder,
}

/// Toolpaths the export cuts one after another: a merge's, or one on its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Run<'a> {
    /// The merge, when at least two of its toolpaths are cut.
    pub merge: Option<&'a Merge>,
    pub toolpaths: Vec<&'a ToolpathDef>,
}

impl Job {
    /// The merge a toolpath is in.
    pub fn merge_of(&self, id: ToolpathId) -> Option<&Merge> {
        self.merges.iter().find(|m| m.toolpaths.contains(&id))
    }

    /// Takes `gone` out of the merges, and with them the merges left with fewer than two.
    pub(crate) fn leave_merges(&mut self, gone: impl Fn(ToolpathId) -> bool) {
        for m in &mut self.merges {
            m.toolpaths.retain(|id| !gone(*id));
        }
        self.merges.retain(|m| m.toolpaths.len() > 1);
    }

    /// What a file's merges need put right: toolpaths the job lacks or that another merge has are
    /// taken out, and a merge under another's id goes. True when something was.
    pub fn repair_merges(&mut self) -> bool {
        let before = self.merges.clone();
        let mut free: std::collections::BTreeSet<ToolpathId> = self.toolpaths.iter().map(|t| t.id).collect();
        let mut seen = std::collections::BTreeSet::new();
        self.merges.retain(|m| seen.insert(m.id));
        for m in &mut self.merges {
            m.toolpaths.retain(|id| free.remove(id));
        }
        self.leave_merges(|_| false);
        self.merges != before
    }

    /// `chosen` (in the job's order) as the export cuts them: a merge's together, where the first
    /// of them is.
    pub fn runs<'a>(&'a self, chosen: &[&'a ToolpathDef]) -> Vec<Run<'a>> {
        let mut runs: Vec<Run<'a>> = Vec::new();
        for &tp in chosen {
            let merge = self.merge_of(tp.id);
            match runs.iter_mut().find(|r| merge.is_some() && r.merge.map(|m| m.id) == merge.map(|m| m.id)) {
                Some(run) => run.toolpaths.push(tp),
                None => runs.push(Run { merge, toolpaths: vec![tp] }),
            }
        }
        for run in &mut runs {
            if run.toolpaths.len() < 2 {
                run.merge = None;
            }
        }
        runs
    }
}

/// Why `toolpaths` cannot be cut in one go: each has one tool, the same one, and they are on one
/// side. Names the toolpath at fault.
pub fn cannot_merge(toolpaths: &[&ToolpathDef]) -> Option<String> {
    let (first, rest) = toolpaths.split_first()?;
    // A merge is cut where its first toolpath is, which could be ahead of the pocket a finishing
    // pocket finishes, and a shortest-travel merge mixes its pieces with the others'.
    if let Some(tp) = toolpaths.iter().find(|tp| tp.kind.rest_from().is_some()) {
        return Some(format!("{} finishes another pocket, and is cut on its own, after it", tp.name));
    }
    if let Some(tp) = toolpaths.iter().find(|tp| tp.kind.tools().len() > 1) {
        return Some(format!("{} cuts with more than one tool, and merged toolpaths share one", tp.name));
    }
    if let Some(tp) = toolpaths.iter().find(|tp| matches!(tp.kind, crate::job::Kind::Rounding(_))) {
        return Some(format!("{} turns the blank round, and is cut on its own", tp.name));
    }
    let head = |tp: &ToolpathDef| matches!(tp.kind, crate::job::Kind::DrillBank(_));
    rest.iter().find_map(|tp| {
        if head(tp) != head(first) {
            return Some(format!("{} and {} are not both drilled by the machine's drill head", first.name, tp.name));
        }
        if tp.side != first.side {
            return Some(format!("{} and {} are on different sides of the material", first.name, tp.name));
        }
        let (a, b) = (first.kind.tool(), tp.kind.tool());
        (!a.same_cutter(b)).then(|| format!("{} cuts with {} and {} with {}", first.name, a.name(), tp.name, b.name()))
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::job::Kind;
    use crate::ops::ProfileParams;
    use crate::setup::Side;

    fn profile(id: u64, name: &str) -> ToolpathDef {
        ToolpathDef {
            copies: None,
            enabled: true,
            side: Side::One,
            id: ToolpathId(id),
            name: name.into(),
            sources: vec![],
            inputs: None,
            kind: Kind::Profile(ProfileParams::default()),
        }
    }

    fn job() -> Job {
        Job {
            toolpaths: vec![profile(1, "A"), profile(2, "B"), profile(3, "C"), profile(4, "D")],
            merges: vec![Merge { id: 9, name: "Both".into(), toolpaths: vec![ToolpathId(3), ToolpathId(1)], order: MergeOrder::Listed }],
        }
    }

    fn names(job: &Job, chosen: &[usize]) -> Vec<(bool, String)> {
        let chosen: Vec<&ToolpathDef> = chosen.iter().map(|&i| &job.toolpaths[i]).collect();
        job.runs(&chosen).iter().map(|r| (r.merge.is_some(), r.toolpaths.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(""))).collect()
    }

    #[test]
    fn a_merge_is_cut_where_its_first_toolpath_is() {
        let run = |merged: bool, names: &str| (merged, names.to_string());
        assert_eq!(names(&job(), &[0, 1, 2, 3]), [run(true, "AC"), run(false, "B"), run(false, "D")]);
        // One of them alone is a toolpath like any other.
        assert_eq!(names(&job(), &[1, 2]), [run(false, "B"), run(false, "C")]);
    }

    #[test]
    fn a_merge_left_with_one_toolpath_goes_away() {
        let mut j = job();
        assert!(j.remove(ToolpathId(2)));
        assert_eq!(j.merges.len(), 1);
        assert!(j.remove(ToolpathId(1)));
        assert!(j.merges.is_empty());
    }

    #[test]
    fn a_files_wrong_merges_are_put_right() {
        let mut j = job();
        assert!(!j.repair_merges(), "nothing wrong");
        let more = |id, ids: &[u64]| Merge {
            id,
            name: format!("M{id}"),
            toolpaths: ids.iter().map(|i| ToolpathId(*i)).collect(),
            order: MergeOrder::Shortest,
        };
        // One already taken, one twice, and one that is not in the job.
        j.merges.extend([more(10, &[3, 2, 4]), more(11, &[2, 77]), more(12, &[]), more(9, &[2, 4])]);
        assert!(j.repair_merges());
        let left: Vec<(u64, Vec<u64>)> = j.merges.iter().map(|m| (m.id, m.toolpaths.iter().map(|t| t.0).collect())).collect();
        assert_eq!(left, [(9, vec![3, 1]), (10, vec![2, 4])]);
    }

    #[test]
    fn only_toolpaths_of_one_tool_and_side_merge() {
        let (mut a, mut b) = (profile(1, "A"), profile(2, "B"));
        assert_eq!(cannot_merge(&[&a, &b]), None);
        // Another speed is the same tool: the program changes the speed between them.
        b.kind.tool_mut().rpm += 1000.0;
        assert_eq!(cannot_merge(&[&a, &b]), None);
        b.side = Side::Two;
        assert!(cannot_merge(&[&a, &b]).unwrap().contains("different sides"));
        b.side = Side::One;
        b.kind.tool_mut().diameter += 1.0;
        assert!(cannot_merge(&[&a, &b]).unwrap().starts_with("A cuts with"));
        // The same drill, one in the router's spindle and one in the drill head.
        a.kind = Kind::Drill(crate::DrillParams::default());
        b.kind = Kind::DrillBank(crate::DrillBankParams { tool: a.kind.tool().clone(), ..Default::default() });
        assert!(cannot_merge(&[&a, &b]).unwrap().contains("not both drilled"));
        a.kind = b.kind.clone();
        assert_eq!(cannot_merge(&[&a, &b]), None);
    }
}
