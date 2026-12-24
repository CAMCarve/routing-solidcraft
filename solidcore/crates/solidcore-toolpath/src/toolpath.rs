//! The result of one CAM operation: the passes the machine cuts, in order, and the warnings
//! about what the parameters could not give.

use cad_geom::Aabb2;
use cad_values::{Vec2, Vec3};

/// One move of the tool: where it goes, and whether the machine runs it as a rapid or as a cut at
/// the feed rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move {
    /// Where the tool goes, mm.
    pub to: Vec3,
    /// True for a rapid: the writer's G0, not a cut.
    pub rapid: bool,
}

/// A run of moves: one pass of a toolpath.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pass {
    /// The moves, in order.
    pub moves: Vec<Move>,
}

impl Pass {
    /// A pass where every move cuts: the tool feeds through every point.
    pub fn cut(points: impl IntoIterator<Item = Vec3>) -> Pass {
        Pass {
            moves: points
                .into_iter()
                .map(|to| Move { to, rapid: false })
                .collect(),
        }
    }

    /// The pass's first point, where the tool enters it.
    pub fn start(&self) -> Option<Vec3> {
        self.moves.first().map(|m| m.to)
    }

    /// The pass's points, in order.
    pub fn points(&self) -> impl Iterator<Item = &Vec3> + '_ {
        self.moves.iter().map(|m| &m.to)
    }
}

/// The result of one CAM operation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Toolpath {
    /// The passes, in cutting order.
    pub passes: Vec<Pass>,
    /// Pause at the bottom of each drilled hole, seconds: the writer's dwell line and the time
    /// estimate's dwell integration read it. Every operation but drilling leaves it at 0.
    pub dwell_s: f64,
    /// Pause after every peck of a drilled hole, not only at its bottom: the writer's dwell line
    /// follows each peck's feed down. Every operation but drilling leaves it off.
    pub dwell_each_peck: bool,
    /// What makes the cut something other than what was asked for, as the caller's messages: a tab
    /// that holds nothing, a shape cut into its neighbour. Someone should read these before cutting.
    pub warnings: Vec<String>,
    /// What is worth knowing about a cut that is still the one asked for: a shorter lead, a tool
    /// with nothing left to cut, how to set the machine up.
    pub notes: Vec<String>,
    /// For a laser whose power varies along the cut, the power of each move of each pass, of 255
    /// for the tool's own (0: the laser is off). Empty for every other toolpath, whose moves have
    /// one power.
    pub powers: Vec<Vec<u8>>,
    /// For a head with several spindles that go down together, where the others are from the one the
    /// moves are for. Empty for every other toolpath.
    pub also_at: Vec<Vec2>,
    /// For work that turns under the tool, how far round it is at each move. None for every other
    /// toolpath, whose work lies still.
    pub turning: Option<crate::Turning>,
}

impl Toolpath {
    /// Moves every point of every pass by `by`, rapids included: a job's operations placed in the
    /// machine's coordinates, X0 Y0 at the Job Setup's datum and Z0 on its chosen face.
    pub fn shift(&mut self, by: Vec3) {
        for pass in &mut self.passes {
            for m in &mut pass.moves {
                m.to = Vec3::new(m.to.x + by.x, m.to.y + by.y, m.to.z + by.z);
            }
        }
        if let Some(t) = &mut self.turning {
            t.shift(by);
        }
    }

    /// Starts the cut `depth` below the top: every point that much lower, except the moves
    /// between cuts that run above the material, which stay above it.
    pub fn start_at(&mut self, depth: f64) {
        for m in self.passes.iter_mut().flat_map(|p| &mut p.moves) {
            if !(m.rapid && m.to.z > 0.0) {
                m.to.z -= depth;
            }
        }
    }

    /// The deepest point of any pass, mm below the top.
    pub fn deepest(&self) -> f64 {
        self.passes
            .iter()
            .flat_map(Pass::points)
            .map(|q| -q.z)
            .fold(0.0, f64::max)
    }

    /// The lowest and highest X, Y and Z the tool goes to, each as an array, when what moves it is
    /// `by` from the tool. None when it goes nowhere.
    pub fn reach(&self, by: Vec2) -> Option<[[f64; 3]; 2]> {
        let mut out: Option<[[f64; 3]; 2]> = None;
        for m in self.passes.iter().flat_map(|p| &p.moves) {
            let at = [m.to.x - by.x, m.to.y - by.y, m.to.z];
            if !at.iter().all(|v| v.is_finite()) {
                continue;
            }
            let [lo, hi] = out.get_or_insert([at, at]);
            for ((lo, hi), v) in lo.iter_mut().zip(hi).zip(at) {
                *lo = lo.min(v);
                *hi = hi.max(v);
            }
        }
        out
    }

    /// The box the tool's centre cuts in, seen from above: every feed move's end, rapids left out,
    /// for each spindle of the head. Empty when nothing is cut.
    pub fn cut_bounds(&self) -> Aabb2 {
        let cuts = self
            .passes
            .iter()
            .flat_map(|p| &p.moves)
            .filter(|m| !m.rapid);
        let first: Aabb2 = cuts.map(|m| Vec2::new(m.to.x, m.to.y)).collect();
        if first.is_empty() {
            return first;
        }
        self.also_at.iter().fold(first, |all, by| {
            all.union(&Aabb2 {
                min: first.min + *by,
                max: first.max + *by,
            })
        })
    }

    /// The passes in `range` as a toolpath of their own, with all that belongs to each pass and to the
    /// cut (its dwell); its warnings and notes stay with the whole. Empty when there are none.
    #[must_use]
    pub fn passes_in(&self, range: std::ops::Range<usize>) -> Toolpath {
        Toolpath {
            passes: self.passes.get(range.clone()).unwrap_or_default().to_vec(),
            turning: self.turning.as_ref().map(|t| t.passes_in(range.clone())),
            powers: self.powers.get(range).unwrap_or_default().to_vec(),
            dwell_s: self.dwell_s,
            dwell_each_peck: self.dwell_each_peck,
            also_at: self.also_at.clone(),
            ..Toolpath::default()
        }
    }

    /// The box a laser burns, seen from above: both ends of every move with the laser on, without the
    /// runs beside them with it off. Empty when nothing is burned.
    pub fn burn_bounds(&self) -> Aabb2 {
        let pairs = self.passes.iter().flat_map(|p| p.moves.windows(2));
        let burned = pairs.filter_map(|w| match w {
            [a, b] if !b.rapid && !crate::laser_dark(b) => Some([a.to, b.to]),
            _ => None,
        });
        burned.flatten().map(|q| Vec2::new(q.x, q.y)).collect()
    }

    /// How far the tool runs past the edges of the sheet from `min` to `max`, mm, seen from above:
    /// the most any move, cutting or not, is outside it.
    pub fn runs_past(&self, min: Vec2, max: Vec2) -> f64 {
        let past = |q: &Vec3| {
            let across = (min.x - q.x).max(q.x - max.x);
            across.max(min.y - q.y).max(q.y - max.y)
        };
        let points = self.passes.iter().flat_map(Pass::points);
        points.map(past).fold(0.0, f64::max)
    }

    /// The length the tool cuts, mm: every feed move within a pass, rapids excluded.
    pub fn cut_length(&self) -> f64 {
        self.passes
            .iter()
            .flat_map(|p| p.moves.windows(2))
            .filter_map(|w| match w {
                [a, b] if !b.rapid => {
                    let d = b.to - a.to;
                    Some((d.x * d.x + d.y * d.y + d.z * d.z).sqrt())
                }
                _ => None,
            })
            .sum()
    }
}

/// Whether the tool goes straight down from `from` to `to`: the same X and Y, within a nanometre,
/// and a lower Z. The writer's plunge — it feeds down at the plunge feed and dwells at the bottom
/// of a drilled hole.
pub fn straight_down(from: Vec3, to: Vec3) -> bool {
    (to.x - from.x).abs() < 1e-9 && (to.y - from.y).abs() < 1e-9 && to.z < from.z
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cut_length_counts_feed_moves_within_passes() {
        // Hand-checked: a 3-4-5 feed move (5), a rapid of 10 (not counted), a 12 mm plunge (12);
        // the second pass's 1 mm, but not the travel between the passes: 18 mm.
        let m = |x: f64, y: f64, z: f64, rapid: bool| Move {
            to: Vec3::new(x, y, z),
            rapid,
        };
        let tp = Toolpath {
            passes: vec![
                Pass {
                    moves: vec![
                        m(0.0, 0.0, 0.0, false),
                        m(3.0, 4.0, 0.0, false),
                        m(13.0, 4.0, 0.0, true),
                        m(13.0, 4.0, -12.0, false),
                    ],
                },
                Pass::cut([Vec3::new(50.0, 0.0, -1.0), Vec3::new(51.0, 0.0, -1.0)]),
            ],
            ..Toolpath::default()
        };
        assert_eq!(tp.cut_length(), 18.0);
        // The box of what is cut: the rapid's end is where the next cut goes down, so it is in.
        let b = tp.cut_bounds();
        assert_eq!((b.min, b.max), (Vec2::new(0.0, 0.0), Vec2::new(51.0, 4.0)));
        let mut away = tp.clone();
        away.passes[0].moves.push(m(-90.0, 90.0, 5.0, true));
        assert_eq!(away.cut_bounds(), b, "a rapid cuts nothing");
        assert!(Toolpath::default().cut_bounds().is_empty());
        assert_eq!(Toolpath::default().cut_length(), 0.0);
    }

    #[test]
    fn a_cut_pass_feeds_through_every_point_and_a_rapid_is_flagged() {
        let pts = [Vec3::new(0.0, 0.0, -1.0), Vec3::new(1.0, 0.0, -1.0)];
        let pass = Pass::cut(pts.iter().copied());
        assert_eq!(pass.moves.len(), 2);
        assert!(
            pass.moves.iter().all(|m| !m.rapid),
            "a cut pass feeds every move"
        );
        assert_eq!(pass.start(), Some(pts[0]));
        assert_eq!(pass.points().count(), 2);

        let rapid = Pass {
            moves: vec![
                Move {
                    to: pts[0],
                    rapid: true,
                },
                Move {
                    to: pts[1],
                    rapid: false,
                },
            ],
        };
        assert!(rapid.moves[0].rapid);
        assert!(!rapid.moves[1].rapid);
        assert_eq!(rapid.start(), Some(pts[0]));
        assert_eq!(Pass::default().start(), None, "an empty pass has no start");
    }

    #[test]
    fn deepest_counts_every_move_of_every_pass() {
        let tp = Toolpath {
            passes: vec![
                Pass::cut([Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, -2.5)]),
                Pass {
                    moves: vec![Move {
                        to: Vec3::new(5.0, 5.0, -4.0),
                        rapid: false,
                    }],
                },
            ],
            dwell_s: 0.0,
            dwell_each_peck: false,
            warnings: Vec::new(),
            notes: Vec::new(),
            powers: Vec::new(),
            also_at: Vec::new(),
            turning: None,
        };
        assert!((tp.deepest() - 4.0).abs() < 1e-12);
        assert_eq!(Toolpath::default().deepest(), 0.0);
    }

    #[test]
    fn straight_down_is_the_same_xy_and_a_lower_z() {
        // The writer's plunge. Within a nanometre counts as the same XY, as the writer's was.
        let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        assert!(straight_down(v(1.0, 2.0, -1.0), v(1.0, 2.0, -3.0)));
        assert!(straight_down(v(1.0, 2.0, 0.0), v(1.0 + 5e-10, 2.0, -1.0)));
        assert!(
            !straight_down(v(1.0, 2.0, -1.0), v(1.0 + 2e-9, 2.0, -3.0)),
            "past the nanometre"
        );
        assert!(
            !straight_down(v(1.0, 2.0, -1.0), v(1.5, 2.0, -3.0)),
            "sideways is not down"
        );
        assert!(
            !straight_down(v(1.0, 2.0, -1.0), v(1.0, 2.5, -3.0)),
            "sideways is not down"
        );
        assert!(
            !straight_down(v(1.0, 2.0, -1.0), v(1.0, 2.0, -1.0)),
            "level is not down"
        );
        assert!(
            !straight_down(v(1.0, 2.0, -3.0), v(1.0, 2.0, -1.0)),
            "up is not down"
        );
    }

    /// A piece of a toolpath, copies of one and one turned over keep each move's power with it.
    #[test]
    fn powers_go_with_their_passes() {
        let pass = |x: f64| Pass::cut([Vec3::new(x, 0.0, 0.0), Vec3::new(x, 5.0, 0.0)]);
        let tp = Toolpath {
            passes: vec![pass(0.0), pass(1.0), pass(2.0)],
            powers: vec![vec![0, 10], vec![0, 20], vec![0, 30]],
            dwell_s: 0.5,
            ..Toolpath::default()
        };
        let piece = tp.passes_in(1..3);
        assert_eq!(piece.passes, tp.passes[1..3]);
        assert_eq!(piece.powers, tp.powers[1..3]);
        assert_eq!(piece.dwell_s.to_bits(), 0.5_f64.to_bits());
        assert!(tp.passes_in(2..9).passes.is_empty());
        let grid = crate::CopyGrid {
            columns: 2,
            rows: 1,
            spacing: Vec2::new(9.0, 0.0),
        };
        assert_eq!(
            grid.repeat(&tp).powers,
            [tp.powers.clone(), tp.powers.clone()].concat()
        );
        let turned = crate::TurnOver::SideOverSide { mid: 5.0 }.toolpath(&tp);
        assert_eq!(turned.powers, tp.powers);
        let mut lower = tp.clone();
        lower.start_at(3.0);
        lower.shift(Vec3::new(1.0, 2.0, 18.0));
        assert_eq!(lower.powers, tp.powers);
    }

    /// 2 mm of overscan either side of a cut from 5 to 9 mm is not burned; the cut's start is, though
    /// the move that ends there is off.
    #[test]
    fn a_laser_burns_only_between_its_overscans() {
        let at = |x: f64, z: f64| Vec3::new(x, 1.0, z);
        let off = crate::LASER_DARK_Z;
        let tp = Toolpath {
            passes: vec![Pass::cut([
                at(3.0, off),
                at(5.0, off),
                at(9.0, 0.0),
                at(11.0, off),
            ])],
            ..Toolpath::default()
        };
        let b = tp.burn_bounds();
        assert_eq!([b.min.x, b.min.y, b.max.x, b.max.y], [5.0, 1.0, 9.0, 1.0]);
        assert!(Toolpath::default().burn_bounds().is_empty());
    }

    /// A head's other spindles are in its box, its picture, a piece of it and its copies, and turn
    /// over with it.
    #[test]
    fn a_heads_other_spindles_go_with_it() {
        let tp = Toolpath {
            passes: vec![Pass::cut([
                Vec3::new(1.0, 2.0, 0.0),
                Vec3::new(1.0, 2.0, -5.0),
            ])],
            also_at: vec![Vec2::new(32.0, 0.0), Vec2::new(64.0, 0.0)],
            ..Toolpath::default()
        };
        let b = tp.cut_bounds();
        assert_eq!([b.min.x, b.min.y, b.max.x, b.max.y], [1.0, 2.0, 65.0, 2.0]);
        let shown = crate::display_segments(&tp, 0.02, 1000);
        let x: Vec<f64> = shown.iter().map(|s| s.b.x).collect();
        assert_eq!(x, [1.0, 33.0, 65.0]);
        assert_eq!(tp.passes_in(0..1).also_at, tp.also_at);
        let grid = crate::CopyGrid {
            columns: 1,
            rows: 2,
            spacing: Vec2::new(0.0, 9.0),
        };
        assert_eq!(grid.repeat(&tp).also_at, tp.also_at);
        let turned = crate::TurnOver::SideOverSide { mid: 50.0 }.toolpath(&tp);
        assert_eq!(
            turned.also_at,
            [Vec2::new(-32.0, 0.0), Vec2::new(-64.0, 0.0)]
        );
        let b = turned.cut_bounds();
        assert_eq!([b.min.x, b.max.x], [35.0, 99.0]);
    }

    #[test]
    fn a_run_past_the_sheet_is_the_farthest_move_outside_it() {
        let to = |x: f64, y: f64| Toolpath {
            passes: vec![Pass::cut([Vec3::new(5.0, 5.0, 0.0), Vec3::new(x, y, 1.0)])],
            ..Toolpath::default()
        };
        let past = |x, y| to(x, y).runs_past(Vec2::new(0.0, 0.0), Vec2::new(10.0, 20.0));
        assert!(past(10.0, 20.0).abs() < 1e-12);
        assert!((past(12.0, 3.0) - 2.0).abs() < 1e-12);
        assert!((past(-1.0, 24.0) - 4.0).abs() < 1e-12);
    }
}
