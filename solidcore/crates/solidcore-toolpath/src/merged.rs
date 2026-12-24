//! Several toolpaths cut in one go by one tool: the order of the pieces they cut apart from each
//! other, by the shortest travel that still cuts first what has to come first.

use std::ops::Range;

use cad_geom::vec_geom::Vec2Geom;
use cad_geom::Aabb2;
use cad_values::Vec2;

use crate::{boxes_overlap, Pass, Toolpath};

/// The most pieces put in order: past it the toolpaths are cut as listed. Each piece is compared
/// with every one before it, so the work grows with the square of their number.
pub const MAX_ORDERED_PIECES: usize = 5_000;

/// Passes of one toolpath that are cut one after another, in the same place.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedPiece {
    /// Which toolpath, by its place in the list.
    pub toolpath: usize,
    /// Which of its passes.
    pub passes: Range<usize>,
}

/// A piece with what its place in the order depends on.
struct Placed {
    piece: MergedPiece,
    /// What it cuts seen from above, the tool's width included.
    cut: Aabb2,
    start: Vec2,
    end: Vec2,
}

/// The order to cut `toolpaths` in, each with half the width its tool cuts: from `from`, always on
/// to the nearest piece that is free to go. A piece waits for every piece listed before it, of any
/// toolpath, that cuts in the same place: a pocket is cut before the outline round it frees its
/// part, and a layer before the one below. Pieces that follow each other in one toolpath come as
/// one. `None` with more pieces than [`MAX_ORDERED_PIECES`].
pub fn merged_order(toolpaths: &[(&Toolpath, f64)], from: Vec2) -> Option<Vec<MergedPiece>> {
    let mut placed: Vec<Placed> = Vec::new();
    for (i, (toolpath, half_width)) in toolpaths.iter().enumerate() {
        pieces(i, toolpath, *half_width, &mut placed);
        if placed.len() > MAX_ORDERED_PIECES {
            return None;
        }
    }
    // For each piece, the later ones waiting for it, and how many earlier ones it waits for.
    let mut waiting: Vec<Vec<usize>> = vec![Vec::new(); placed.len()];
    let mut blocked: Vec<usize> = vec![0; placed.len()];
    for (j, later) in placed.iter().enumerate() {
        for (i, earlier) in placed.iter().enumerate().take(j) {
            if boxes_overlap(&earlier.cut, &later.cut) {
                if let (Some(w), Some(b)) = (waiting.get_mut(i), blocked.get_mut(j)) {
                    w.push(j);
                    *b += 1;
                }
            }
        }
    }
    let mut free: Vec<usize> = blocked
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == 0)
        .map(|(i, _)| i)
        .collect();
    let mut at = from;
    let mut order: Vec<MergedPiece> = Vec::new();
    // The nearest; the first listed of two as near. The earliest piece left waits for nothing, so
    // one is always free until all are cut.
    while let Some((k, next)) = free
        .iter()
        .enumerate()
        .filter_map(|(k, &i)| placed.get(i).map(|p| (k, i, p.start.dist(at))))
        .min_by(|a, b| a.2.total_cmp(&b.2).then(a.1.cmp(&b.1)))
        .map(|(k, i, _)| (k, i))
    {
        free.swap_remove(k);
        if let Some(p) = placed.get(next) {
            at = p.end;
            match order.last_mut() {
                Some(last)
                    if last.toolpath == p.piece.toolpath
                        && last.passes.end == p.piece.passes.start =>
                {
                    last.passes.end = p.piece.passes.end;
                }
                _ => order.push(p.piece.clone()),
            }
        }
        for &j in waiting.get(next).into_iter().flatten() {
            if let Some(b) = blocked.get_mut(j) {
                *b -= 1;
                if *b == 0 {
                    free.push(j);
                }
            }
        }
    }
    Some(order)
}

/// A toolpath's pieces: its passes in order, each with the one before while they cut in the same
/// place. A pass that cuts nothing goes with the one before it.
fn pieces(toolpath: usize, path: &Toolpath, half_width: f64, all: &mut Vec<Placed>) {
    let grown = Vec2::new(half_width.max(0.0), half_width.max(0.0));
    let first = all.len();
    for (i, pass) in path.passes.iter().enumerate() {
        let cut = pass_bounds(pass);
        let ends = pass.start().zip(pass.moves.last().map(|m| m.to));
        let cut = if cut.is_empty() {
            cut
        } else {
            Aabb2 {
                min: cut.min - grown,
                max: cut.max + grown,
            }
        };
        let joins = all.len() > first;
        if let Some(last) = all
            .last_mut()
            .filter(|p| joins && (cut.is_empty() || boxes_overlap(&p.cut, &cut)))
        {
            last.piece.passes.end = i + 1;
            last.cut = last.cut.union(&cut);
            if let Some((_, end)) = ends {
                last.end = Vec2::new(end.x, end.y);
            }
        } else if let Some((start, end)) = ends {
            all.push(Placed {
                piece: MergedPiece {
                    toolpath,
                    passes: i..i + 1,
                },
                cut,
                start: Vec2::new(start.x, start.y),
                end: Vec2::new(end.x, end.y),
            });
        }
    }
}

/// The box a pass's cuts fill, seen from above, its first point included.
fn pass_bounds(pass: &Pass) -> Aabb2 {
    pass.moves
        .iter()
        .filter(|m| !m.rapid)
        .map(|m| Vec2::new(m.to.x, m.to.y))
        .chain(pass.start().map(|p| Vec2::new(p.x, p.y)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    /// A pass round the square `x`..`x + size`, `y`..`y + size` at `z`, from its lower-left corner
    /// and back to it.
    fn square(x: f64, y: f64, size: f64, z: f64) -> Pass {
        let at = |dx: f64, dy: f64| Vec3::new(x + dx * size, y + dy * size, z);
        Pass::cut([
            at(0.0, 0.0),
            at(1.0, 0.0),
            at(1.0, 1.0),
            at(0.0, 1.0),
            at(0.0, 0.0),
        ])
    }

    fn path(passes: Vec<Pass>) -> Toolpath {
        Toolpath {
            passes,
            ..Toolpath::default()
        }
    }

    fn order(toolpaths: &[&Toolpath], from: Vec2) -> Vec<(usize, Range<usize>)> {
        let all: Vec<(&Toolpath, f64)> = toolpaths.iter().map(|t| (*t, 1.0)).collect();
        merged_order(&all, from)
            .unwrap()
            .into_iter()
            .map(|p| (p.toolpath, p.passes))
            .collect()
    }

    /// Two parts far apart, each a pocket and the outline round it. Toolpath by toolpath the tool
    /// goes there and back twice; together, a part is finished before the next.
    #[test]
    fn each_part_is_finished_before_the_next() {
        let pockets = path(vec![
            square(10.0, 10.0, 5.0, -1.0),
            square(210.0, 10.0, 5.0, -1.0),
        ]);
        let outlines = path(vec![
            square(0.0, 0.0, 30.0, -3.0),
            square(200.0, 0.0, 30.0, -3.0),
        ]);
        let want = [(0, 0..1), (1, 0..1), (0, 1..2), (1, 1..2)];
        assert_eq!(order(&[&pockets, &outlines], Vec2::new(0.0, 0.0)), want);
    }

    /// The outline starts nearer than the pocket in the middle of its part, whose cut is nowhere
    /// near the outline's: the pocket still goes first, or the part would come loose under it.
    #[test]
    fn an_outline_waits_for_the_pocket_inside_it() {
        let pocket = path(vec![square(50.0, 50.0, 10.0, -1.0)]);
        let outline = path(vec![square(0.0, 0.0, 110.0, -3.0)]);
        let want = [(0, 0..1), (1, 0..1)];
        assert_eq!(order(&[&pocket, &outline], Vec2::new(0.0, 0.0)), want);
    }

    /// The passes down one shape stay together and in order; one that is nearer but listed after
    /// what it overlaps waits.
    #[test]
    fn layers_stay_in_order() {
        let deep = path(vec![
            square(100.0, 0.0, 10.0, -1.0),
            square(100.0, 0.0, 10.0, -2.0),
            square(0.0, 0.0, 10.0, -1.0),
            square(0.0, 0.0, 10.0, -2.0),
        ]);
        assert_eq!(order(&[&deep], Vec2::new(0.0, 0.0)), [(0, 2..4), (0, 0..2)]);
        // Level by level over both squares, each level is a piece of its own and waits its turn.
        let levels = path(vec![
            square(100.0, 0.0, 10.0, -1.0),
            square(0.0, 0.0, 10.0, -1.0),
            square(100.0, 0.0, 10.0, -2.0),
            square(0.0, 0.0, 10.0, -2.0),
        ]);
        let got = order(&[&levels], Vec2::new(0.0, 0.0));
        assert_eq!(got, [(0, 1..2), (0, 3..4), (0, 0..1), (0, 2..3)]);
    }

    /// The tool's width counts: squares 1.5 mm apart are cut into by a tool 2 mm wide.
    #[test]
    fn cuts_that_meet_by_the_tools_width_keep_their_order() {
        let first = path(vec![square(11.5, 0.0, 10.0, -1.0)]);
        let second = path(vec![square(0.0, 0.0, 10.0, -1.0)]);
        let from = Vec2::new(0.0, 0.0);
        assert_eq!(order(&[&first, &second], from), [(0, 0..1), (1, 0..1)]);
        let apart = path(vec![square(12.5, 0.0, 10.0, -1.0)]);
        assert_eq!(order(&[&apart, &second], from), [(1, 0..1), (0, 0..1)]);
    }

    #[test]
    fn too_many_pieces_have_no_order_and_nothing_is_nothing() {
        let holes = |n: usize| {
            path(
                (0..n)
                    .map(|i| square(i as f64 * 10.0, 0.0, 1.0, -1.0))
                    .collect(),
            )
        };
        assert!(merged_order(
            &[(&holes(MAX_ORDERED_PIECES + 1), 1.0)],
            Vec2::new(0.0, 0.0)
        )
        .is_none());
        assert!(order(&[&path(Vec::new())], Vec2::new(0.0, 0.0)).is_empty());
        assert_eq!(
            order(&[&holes(MAX_ORDERED_PIECES)], Vec2::new(0.0, 0.0)),
            [(0, 0..MAX_ORDERED_PIECES)]
        );
    }
}
