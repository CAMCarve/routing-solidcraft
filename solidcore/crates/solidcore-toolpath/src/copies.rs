//! A toolpath repeated in a grid: where each copy goes, in which order, and the passes there.

use cad_geom::Aabb2;
use cad_values::{Vec2, Vec3};

use crate::Toolpath;

/// Copies in columns along X and rows along Y, the original the first of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CopyGrid {
    /// How many along X, the original's column counted. None at 0.
    pub columns: u32,
    /// How many along Y, the original's row counted. None at 0.
    pub rows: u32,
    /// From one copy to the same point of the next along X and along Y, mm; negative to the left
    /// or down.
    pub spacing: Vec2,
}

impl CopyGrid {
    /// How many copies there are, the original counted.
    pub fn count(&self) -> usize {
        (self.columns as usize).saturating_mul(self.rows as usize)
    }

    /// How far each copy is from the original, in cutting order: along the first row, back along
    /// the next, so the travel between two copies is never longer than one spacing.
    pub fn offsets(&self) -> impl Iterator<Item = Vec2> + '_ {
        (0..self.rows).flat_map(move |row| {
            (0..self.columns).map(move |i| {
                let column = if row % 2 == 0 {
                    i
                } else {
                    self.columns - 1 - i
                };
                Vec2::new(
                    f64::from(column) * self.spacing.x,
                    f64::from(row) * self.spacing.y,
                )
            })
        })
    }

    /// The box all the copies of what is in `b` fill; an empty box stays empty.
    pub fn bounds(&self, b: Aabb2) -> Aabb2 {
        if b.is_empty() || self.count() == 0 {
            return Aabb2::EMPTY;
        }
        let far = Vec2::new(
            f64::from(self.columns - 1) * self.spacing.x,
            f64::from(self.rows - 1) * self.spacing.y,
        );
        [b.min, b.max, b.min + far, b.max + far]
            .into_iter()
            .collect()
    }

    /// Whether the copies of the box `b` overlap. Boxes that only touch do not.
    pub fn overlaps(&self, b: Aabb2) -> bool {
        const TOUCH: f64 = 1e-6;
        if b.is_empty() {
            return false;
        }
        let size = b.size();
        (self.columns > 1 && self.spacing.x.abs() < size.x - TOUCH)
            || (self.rows > 1 && self.spacing.y.abs() < size.y - TOUCH)
    }

    /// How far the copies of what is in `b` run past the edges of `sheet`, mm: the most of the
    /// edges they pass by more than the original alone does; 0 when they pass none.
    pub fn past_edge(&self, b: Aabb2, sheet: Aabb2) -> f64 {
        if b.is_empty() {
            return 0.0;
        }
        let past = |b: &Aabb2| {
            let (low, high) = (sheet.min - b.min, b.max - sheet.max);
            [low.x, low.y, high.x, high.y].map(|d| d.max(0.0))
        };
        past(&b)
            .into_iter()
            .zip(past(&self.bounds(b)))
            .filter(|(one, all)| *all > one + 1e-3)
            .fold(0.0, |most, (_, all)| all.max(most))
    }

    /// The toolpath with every pass cut at each place of the grid, all of one copy's before the
    /// next one's. Its dwell, warnings and notes are said once.
    pub fn repeat(&self, toolpath: &Toolpath) -> Toolpath {
        let mut all = Toolpath {
            passes: Vec::with_capacity(toolpath.passes.len().saturating_mul(self.count())),
            powers: Vec::new(),
            ..toolpath.clone()
        };
        for by in self.offsets() {
            let mut copy = Toolpath {
                passes: toolpath.passes.clone(),
                ..Toolpath::default()
            };
            copy.shift(Vec3::new(by.x, by.y, 0.0));
            all.passes.append(&mut copy.passes);
            all.powers.extend_from_slice(&toolpath.powers);
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pass;

    fn grid(columns: u32, rows: u32, x: f64, y: f64) -> CopyGrid {
        CopyGrid {
            columns,
            rows,
            spacing: Vec2::new(x, y),
        }
    }

    #[test]
    fn a_grid_goes_along_one_row_and_back_along_the_next() {
        let at: Vec<Vec2> = grid(3, 2, 10.0, -20.0).offsets().collect();
        let want = [
            (0.0, 0.0),
            (10.0, 0.0),
            (20.0, 0.0),
            (20.0, -20.0),
            (10.0, -20.0),
            (0.0, -20.0),
        ];
        assert_eq!(at, want.map(|(x, y)| Vec2::new(x, y)));
    }

    #[test]
    fn every_pass_is_cut_at_each_place_and_its_depth_kept() {
        let one = Toolpath {
            passes: vec![
                Pass::cut([Vec3::new(0.0, 0.0, -1.0), Vec3::new(5.0, 0.0, -1.0)]),
                Pass::cut([Vec3::new(0.0, 0.0, -2.0), Vec3::new(5.0, 0.0, -2.0)]),
            ],
            dwell_s: 0.5,
            warnings: vec!["said once".into()],
            ..Toolpath::default()
        };
        let all = grid(2, 1, 30.0, 0.0).repeat(&one);
        let starts: Vec<Vec3> = all.passes.iter().filter_map(Pass::start).collect();
        let want = [(0.0, -1.0), (0.0, -2.0), (30.0, -1.0), (30.0, -2.0)];
        assert_eq!(starts, want.map(|(x, z)| Vec3::new(x, 0.0, z)));
        assert_eq!((all.dwell_s, all.warnings.len()), (0.5, 1));
        assert!((all.cut_length() - 20.0).abs() < 1e-12);
    }

    #[test]
    fn the_box_of_the_copies_and_whether_they_overlap() {
        let part = Aabb2 {
            min: Vec2::new(1.0, 2.0),
            max: Vec2::new(11.0, 7.0),
        };
        let all = grid(3, 2, -20.0, 6.0).bounds(part);
        assert_eq!(
            (all.min, all.max),
            (Vec2::new(-39.0, 2.0), Vec2::new(11.0, 13.0))
        );
        assert!(grid(3, 2, 20.0, 6.0).bounds(Aabb2::EMPTY).is_empty());
        // 10 wide and 5 high: touching is no overlap, and a line has no second row to overlap.
        assert!(!grid(2, 2, 10.0, -5.0).overlaps(part));
        assert!(grid(2, 1, 9.9, 0.0).overlaps(part));
        assert!(grid(1, 2, 0.0, -4.9).overlaps(part));
        assert!(!grid(2, 1, 10.0, 0.0).overlaps(part));
    }

    /// The part is 10 by 5 on a sheet of 40 by 20 it already passes the left edge of, by 1 mm.
    #[test]
    fn how_far_the_copies_run_past_the_sheet() {
        let part = Aabb2 {
            min: Vec2::new(-1.0, 2.0),
            max: Vec2::new(9.0, 7.0),
        };
        let sheet = Aabb2 {
            min: Vec2::new(0.0, 0.0),
            max: Vec2::new(40.0, 20.0),
        };
        for (g, want) in [
            // The original alone passing an edge is not the copies' doing.
            (grid(1, 1, 0.0, 0.0), 0.0),
            (grid(3, 2, 15.0, 6.0), 0.0),
            // 9 + 2 x 17 = 43, then 7 + 3 x 6 = 25 up.
            (grid(3, 1, 17.0, 0.0), 3.0),
            (grid(3, 4, 17.0, 6.0), 5.0),
            (grid(2, 1, -12.0, 0.0), 13.0),
        ] {
            assert!((g.past_edge(part, sheet) - want).abs() < 1e-9, "{g:?}");
        }
        assert_eq!(
            grid(9, 9, 99.0, 99.0)
                .past_edge(Aabb2::EMPTY, sheet)
                .to_bits(),
            0.0_f64.to_bits()
        );
    }
}
