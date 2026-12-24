//! The copies a toolpath cuts of itself: how many, how far apart, and what is refused or said
//! about them. Where they go and the repeated passes are solidcore's ([`CopyGrid`]).

use cad_geom::Aabb2;
use cad_values::Vec2;
use serde::{Deserialize, Serialize};
use solidcore_toolpath::{CopyGrid, MAX_PICTURE_MOVES, cut_width};

use crate::compute::{MAX_MOVES, tool_spec, vbit_spec};
use crate::{Kind, Op, RoutingError, Setup, ToolKind, TurnOver, err};

/// The most copies one toolpath cuts.
pub const MAX_COPIES: usize = 1_000;
/// The farthest apart two copies may be, mm: past it the number is a mistake.
const MAX_SPACING_MM: f64 = 10_000.0;

/// Copies of a toolpath in columns along X and rows along Y, as seen from above with side 1 up.
/// The original is the first of them.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct Copies {
    /// How many along X, the original counted.
    pub columns: u32,
    /// How many along Y, the original counted.
    pub rows: u32,
    /// From one copy to the same point of the next along X, mm; negative goes left.
    #[serde(default)]
    pub spacing_x: f64,
    /// From one copy to the same point of the next along Y, mm; negative goes down.
    #[serde(default)]
    pub spacing_y: f64,
}

impl Copies {
    /// One: the toolpath as it is.
    pub const ONE: Copies = Copies { columns: 1, rows: 1, spacing_x: 0.0, spacing_y: 0.0 };

    /// The copies, or none when there is only the original.
    pub fn some(self) -> Option<Copies> {
        (self.columns != 1 || self.rows != 1).then_some(self)
    }

    /// The copies as solidcore repeats them. A direction with one copy has no spacing.
    pub fn grid(&self) -> CopyGrid {
        let along = |n: u32, spacing: f64| if n > 1 { spacing } else { 0.0 };
        CopyGrid { columns: self.columns, rows: self.rows, spacing: Vec2::new(along(self.columns, self.spacing_x), along(self.rows, self.spacing_y)) }
    }

    /// The numbers' own bounds, and that `kind` can be copied.
    pub fn check(&self, kind: &Kind) -> Result<(), RoutingError> {
        if self.columns == 0 || self.rows == 0 {
            return err("the copies need at least 1 column and 1 row");
        }
        let count = self.grid().count();
        if count > MAX_COPIES {
            return err(format!("that is {count} copies, more than the {MAX_COPIES} a toolpath may cut; cut fewer columns or rows"));
        }
        for (n, spacing, what) in [(self.columns, self.spacing_x, "column"), (self.rows, self.spacing_y, "row")] {
            if n < 2 {
                continue;
            }
            if spacing == 0.0 {
                return err(format!("the {what} spacing is 0: the copies would be cut in the same place"));
            }
            if !(spacing.abs() <= MAX_SPACING_MM) {
                return err(format!("the {what} spacing must be between -{MAX_SPACING_MM} and {MAX_SPACING_MM} mm"));
            }
        }
        if count > 1 && matches!(kind, Kind::Rounding(_)) {
            return err("rounding turns the whole blank, so it can't be copied");
        }
        // Its background is cleared to the edges of the sheet, so there is no room for another.
        let to_edge = match kind {
            Kind::Inlay { inlay, .. } => inlay.plug_to_edge,
            Kind::StraightInlay { inlay, .. } => inlay.plug_to_edge,
            _ => false,
        };
        if count > 1 && to_edge {
            return err("a plug whose background runs to the sheet's edges can't be copied: turn off clearing to the sheet's edge, or cut one copy");
        }
        Ok(())
    }

    /// `ops` with every operation cut at each copy's place, so each tool cuts all the copies before
    /// the next one. `turn`: the ops are a side 2's, turned over, and the copies go where they are
    /// seen from above. What is worth a look before cutting is added to the first operation.
    pub fn repeat(&self, ops: Vec<Op>, turn: Option<TurnOver>, setup: &Setup) -> Result<Vec<Op>, RoutingError> {
        let mut grid = self.grid();
        if let Some(t) = turn {
            grid.spacing = t.point(grid.spacing) - t.point(Vec2::new(0.0, 0.0));
        }
        let count = grid.count();
        let moves: usize = ops.iter().flat_map(|o| &o.toolpath.passes).map(|p| p.moves.len()).sum();
        let total = moves.saturating_mul(count);
        // A laser's picture takes far more moves than a cut.
        let most = if ops.iter().any(|o| !o.toolpath.powers.is_empty()) { MAX_PICTURE_MOVES } else { MAX_MOVES };
        if total > most {
            return err(format!(
                "one copy is {moves} moves and there are {count} copies, {total} in all, more than the {most} a toolpath may ask for; cut fewer copies"
            ));
        }
        let cut = ops.iter().map(cut_box).fold(Aabb2::EMPTY, |all, b| all.union(&b));
        let mut warnings = Vec::new();
        if grid.overlaps(cut) {
            let size = cut.size();
            warnings.push(format!("the copies may cut into each other: one is {:.2} x {:.2} mm with the tool's width", size.x, size.y));
        }
        if let Some((min, max)) = setup.job.as_ref().and_then(|j| j.sheet()) {
            // Only what the copies add: the original may be meant to run off the edge.
            let most = grid.past_edge(cut, Aabb2 { min, max });
            if most > 0.0 {
                warnings.push(format!("the copies run {most:.2} mm past the edge of the material"));
            }
        }
        let mut ops: Vec<Op> = ops.into_iter().map(|op| Op { toolpath: grid.repeat(&op.toolpath), ..op }).collect();
        if let Some(first) = ops.first_mut() {
            first.toolpath.warnings.extend(warnings);
        }
        Ok(ops)
    }
}

/// The box an operation cuts, seen from above, with the width its tool cuts at its depth.
fn cut_box(op: &Op) -> Aabb2 {
    let b = op.cut_bounds();
    if b.is_empty() {
        return b;
    }
    let spec = tool_spec(&op.tool);
    let v = (op.tool.kind == ToolKind::VBit).then(|| vbit_spec(&op.tool));
    let half = cut_width(&spec, v.as_ref(), op.toolpath.deepest()) / 2.0;
    let by = Vec2::new(half, half);
    Aabb2 { min: b.min - by, max: b.max + by }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use cad_values::Vec3;

    use super::*;
    use crate::{InlayParams, InlayPart, JobSetup, Move, Pass, StraightInlayParams, Tool, Toolpath, VCarveParams};

    fn copies(columns: u32, rows: u32, spacing_x: f64, spacing_y: f64) -> Copies {
        Copies { columns, rows, spacing_x, spacing_y }
    }

    /// A 10 mm line at 3 mm deep with a 6 mm end mill, from (10, 10): it cuts 16 by 6 mm.
    fn line() -> Op {
        let at = |x: f64, z: f64, rapid: bool| Move { to: Vec3::new(x, 10.0, z), rapid };
        let moves = vec![at(10.0, 5.0, true), at(10.0, -3.0, false), at(20.0, -3.0, false)];
        let tool = Tool { diameter: 6.0, ..Tool::default() };
        Op { name: "Line".into(), tool, toolpath: Toolpath { passes: vec![Pass { moves }], ..Toolpath::default() } }
    }

    fn sheet(width: f64, height: f64) -> Setup {
        Setup { job: Some(JobSetup { width, height, x: 0.0, y: 0.0, fit_to_part: Some(false), ..JobSetup::default() }), ..Setup::default() }
    }

    #[test]
    fn numbers_no_grid_can_have_are_refused() {
        let kind = Kind::Profile(crate::ProfileParams::default());
        for (c, why) in [
            (copies(0, 1, 5.0, 5.0), "at least 1"),
            (copies(u32::MAX, u32::MAX, 5.0, 5.0), "copies, more than"),
            (copies(1001, 1, 5.0, 0.0), "1001 copies"),
            (copies(2, 1, 0.0, 5.0), "column spacing is 0"),
            (copies(1, 2, 5.0, 0.0), "row spacing is 0"),
            (copies(2, 1, f64::NAN, 0.0), "column spacing must be"),
            (copies(1, 2, 0.0, 10_001.0), "row spacing must be"),
        ] {
            let said = c.check(&kind).unwrap_err().0;
            assert!(said.contains(why), "{c:?}: {said}");
        }
        copies(1000, 1, -5.0, 0.0).check(&kind).unwrap();
        assert_eq!((Copies::ONE.some(), copies(2, 1, 5.0, 0.0).some()), (None, Some(copies(2, 1, 5.0, 0.0))));
    }

    #[test]
    fn a_plug_cleared_to_the_sheets_edge_has_no_copies() {
        let inlay = InlayParams { plug_to_edge: true, ..InlayParams::default() };
        let vee = Kind::Inlay { params: VCarveParams::default(), v_tool: Tool::default(), clear_tool: None, part: InlayPart::Male, inlay };
        let straight = StraightInlayParams { plug_to_edge: true, ..StraightInlayParams::default() };
        let straight = Kind::StraightInlay { part: InlayPart::Male, inlay: straight, pocket: Default::default() };
        for kind in [vee, straight] {
            assert!(copies(2, 1, 50.0, 0.0).check(&kind).unwrap_err().0.contains("sheet's edges can't be copied"));
        }
    }

    #[test]
    fn each_tool_cuts_every_copy_before_the_next() {
        let clear = Op { name: "Clear".into(), ..line() };
        let ops = copies(2, 2, 30.0, 40.0).repeat(vec![clear, line()], None, &Setup::default()).unwrap();
        assert_eq!(ops.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Clear", "Line"]);
        for op in &ops {
            let starts: Vec<(f64, f64)> = op.toolpath.passes.iter().filter_map(Pass::start).map(|p| (p.x, p.y)).collect();
            assert_eq!(starts, [(10.0, 10.0), (40.0, 10.0), (40.0, 50.0), (10.0, 50.0)]);
            assert!(op.toolpath.warnings.is_empty(), "{:?}", op.toolpath.warnings);
        }
    }

    #[test]
    fn a_side_2_grid_is_turned_over_with_the_material() {
        let turn = TurnOver::EndOverEnd { mid: 50.0 };
        let ops = copies(2, 2, 30.0, 40.0).repeat(vec![line()], Some(turn), &Setup::default()).unwrap();
        let ys: Vec<f64> = ops[0].toolpath.passes.iter().filter_map(Pass::start).map(|p| turn.point(Vec2::new(p.x, p.y)).y).collect();
        // Seen from above again, the second row is 40 mm up from the first.
        assert_eq!(ys, [90.0, 90.0, 130.0, 130.0]);
    }

    #[test]
    fn copies_that_overlap_or_leave_the_material_are_said() {
        let said = |c: Copies, setup: &Setup| c.repeat(vec![line()], None, setup).unwrap()[0].toolpath.warnings.clone();
        // One is 16 mm wide with the tool.
        assert!(said(copies(2, 1, 16.0, 0.0), &sheet(100.0, 50.0)).is_empty());
        assert!(said(copies(2, 1, 15.0, 0.0), &sheet(100.0, 50.0))[0].contains("16.00 x 6.00 mm"));
        // The first ends at x = 23, so the fourth copy at 25 mm apart ends at 98 and the fifth at 123.
        assert!(said(copies(4, 1, 25.0, 0.0), &sheet(100.0, 50.0)).is_empty());
        assert_eq!(said(copies(5, 1, 25.0, 0.0), &sheet(100.0, 50.0)), ["the copies run 23.00 mm past the edge of the material"]);
        // An original past the top edge says nothing new when its copies go along X.
        assert!(said(copies(2, 1, 25.0, 0.0), &sheet(100.0, 11.0)).is_empty());
    }

    #[test]
    fn more_moves_than_a_toolpath_may_have_are_refused_before_they_are_made() {
        let mut op = line();
        op.toolpath.passes[0].moves.resize(1_000, Move { to: Vec3::new(0.0, 0.0, -1.0), rapid: false });
        let said = copies(251, 1, 30.0, 0.0).repeat(vec![op], None, &Setup::default()).unwrap_err().0;
        assert!(said.contains("251000 in all"), "{said}");
    }
}
