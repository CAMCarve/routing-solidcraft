//! What the viewport draws for a toolpath: its operations as the design shows them, as segments
//! classed cut, plunge or rapid, thinned for display only.
//!
//! The choices are this crate's — how much thinning a drawing takes — and the maths is
//! solidcore's ([`display_segments`], [`TurnOver`]).

use solidcore_toolpath::{Segment, TurnOver, display_segments};

use crate::Op;
use crate::job::ToolpathDef;
use crate::setup::Setup;

/// How far a drawn cut may stray from the computed one, mm: well under a pixel at any zoom a
/// whole job fits the view at.
pub const DISPLAY_TOLERANCE: f64 = 0.02;

/// About how many segments one toolpath draws at most: past it, dense cuts are drawn every few
/// points (a 3D finish can hold millions of moves; the export still writes every one).
pub const DISPLAY_MOST: usize = 50_000;

/// How `tp` is turned over before it is computed: side 2 of a double-sided job, by the Job
/// Setup's flip; anything else is not.
pub fn turn_of(setup: &Setup, tp: &ToolpathDef) -> Option<TurnOver> {
    setup.job.as_ref().and_then(|j| j.turn_for(tp.side))
}

/// `tp`'s operations as the design shows them: a side-2 toolpath, computed turned over, turned
/// back onto where it was drawn (the machine's view is the one whose hand must be right);
/// anything else as it was computed.
pub fn shown(setup: &Setup, tp: &ToolpathDef, ops: &[Op]) -> Vec<Op> {
    match turn_of(setup, tp) {
        None => ops.to_vec(),
        Some(t) => ops.iter().map(|o| Op { toolpath: t.toolpath(&o.toolpath), ..o.clone() }).collect(),
    }
}

/// `tp`'s operations as lines to draw: shown where the design has them ([`shown`]), every
/// operation's segments in cutting order, thinned to [`DISPLAY_TOLERANCE`] and about
/// [`DISPLAY_MOST`] segments.
pub fn display_lines(setup: &Setup, tp: &ToolpathDef, ops: &[Op]) -> Vec<Segment> {
    let ops = shown(setup, tp, ops);
    let most = DISPLAY_MOST / ops.len().max(1);
    ops.iter().flat_map(|o| display_segments(&o.toolpath, DISPLAY_TOLERANCE, most)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{Kind, ToolpathId};
    use crate::setup::{Flip, JobSetup, JobType, Side};
    use crate::{ProfileParams, Tool};
    use cad_values::Vec3;
    use solidcore_toolpath::{Pass, Stroke, Toolpath};

    fn op() -> Op {
        let moves = [Vec3::new(10.0, 5.0, -3.0), Vec3::new(40.0, 5.0, -3.0)];
        Op { name: "P".into(), tool: Tool::default(), toolpath: Toolpath { passes: vec![Pass::cut(moves)], ..Toolpath::default() } }
    }

    fn def(side: Side) -> ToolpathDef {
        ToolpathDef {
            copies: None,
            id: ToolpathId(1),
            name: "P".into(),
            sources: vec![],
            inputs: None,
            enabled: true,
            side,
            kind: Kind::Profile(ProfileParams::default()),
        }
    }

    /// A 100 × 50 sheet turned end over end: side 2's cut, computed at y 45 (turned over), is
    /// drawn back at y 5 where it was drawn; side 1's is drawn as computed. Each draws a plunge
    /// from the top, then the cut.
    #[test]
    fn side_2_is_drawn_back_where_it_was_drawn() {
        let job = JobSetup { job_type: JobType::DoubleSided, width: 100.0, height: 50.0, flip: Flip::EndOverEnd, ..JobSetup::default() };
        let setup = Setup { job: Some(job), ..Setup::default() };
        let one = display_lines(&setup, &def(Side::One), &[op()]);
        assert_eq!(one.iter().map(|s| s.stroke).collect::<Vec<_>>(), [Stroke::Plunge, Stroke::Cut]);
        assert_eq!(one[1].b, Vec3::new(40.0, 5.0, -3.0));
        let mut turned = op();
        turned.toolpath = TurnOver::EndOverEnd { mid: 25.0 }.toolpath(&turned.toolpath);
        let two = display_lines(&setup, &def(Side::Two), &[turned]);
        assert_eq!(two[1].b, Vec3::new(40.0, 5.0, -3.0), "back at y 5");
    }
}
