//! The result of one CAM operation: the passes the machine cuts, in order, and the warnings
//! about what the parameters could not give.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`Operation`, `Pass`, `Move`).
//!
//! | Rust       | Upstream    |
//! |------------|-------------|
//! | [`Toolpath`] | `Operation` |
//! | [`Pass`]   | `Pass`      |
//! | [`Move`]   | `Move`      |
//!
//! Deviations: upstream's `Operation` also carries the operation's name and the tool it was cut
//! with; those are the feature crate's (P2), which owns the tool library and the machine's post.
//! A pass is its moves in order, each a point and a flag for rapid or feed
//! (upstream's `Pass`/`Move`); [`Pass::cut`] is upstream's, every move a cut, and the joining
//! moves between passes are [`joined_by_travel`]'s, as the G-code writer's are.
//! [`Toolpath::cut_length`] is upstream's `Operation::cut_length` (P1.7): within each pass only,
//! as upstream's, so the travel between passes the writer adds is not counted.

use cad_geom::Aabb2;
use cad_values::{Vec2, Vec3};

/// One move of the tool: where it goes, and whether the machine runs it as a rapid or as a cut
/// at the feed rate (upstream's `Move`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move {
    /// Where the tool goes, mm.
    pub to: Vec3,
    /// True for a rapid: the writer's G0, not a cut (upstream's `Move::rapid`).
    pub rapid: bool,
}

/// A run of moves: one pass of a toolpath (upstream's `Pass`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pass {
    /// The moves, in order.
    pub moves: Vec<Move>,
}

impl Pass {
    /// A pass where every move cuts: the tool feeds through every point (upstream's
    /// `Pass::cut`).
    pub fn cut(points: impl IntoIterator<Item = Vec3>) -> Pass {
        Pass {
            moves: points
                .into_iter()
                .map(|to| Move { to, rapid: false })
                .collect(),
        }
    }

    /// The pass's first point, where the tool enters it (upstream's `Pass::start`).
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
    /// Pause at the bottom of each drilled hole, seconds (upstream's `Operation::dwell_s`): the
    /// writer's dwell line (P2.3) and the time estimate's dwell integration (P1.7) read it. Every
    /// operation but drilling leaves it at 0.
    pub dwell_s: f64,
    /// Pause after every peck of a drilled hole, not only at its bottom (CAMCarve/routing#72):
    /// the writer's dwell line follows each peck's feed down. Every operation but drilling
    /// leaves it off.
    pub dwell_each_peck: bool,
    /// What makes the cut something other than what was asked for, as the caller's messages: a tab
    /// that holds nothing, a shape cut into its neighbour. Someone should read these before cutting.
    pub warnings: Vec<String>,
    /// What is worth knowing about a cut that is still the one asked for: a shorter lead, a tool
    /// with nothing left to cut, how to set the machine up.
    pub notes: Vec<String>,
}

impl Toolpath {
    /// Moves every point of every pass by `by`, rapids included: a job's operations placed in
    /// the machine's coordinates, X0 Y0 at the Job Setup's datum and Z0 on its chosen face
    /// (upstream's `place_side`, for the side facing up).
    pub fn shift(&mut self, by: Vec3) {
        for pass in &mut self.passes {
            for m in &mut pass.moves {
                m.to = Vec3::new(m.to.x + by.x, m.to.y + by.y, m.to.z + by.z);
            }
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

    /// The deepest point of any pass, mm below the top (upstream's `Operation::deepest`; it
    /// counts every move, rapids included, as upstream's does).
    pub fn deepest(&self) -> f64 {
        self.passes
            .iter()
            .flat_map(Pass::points)
            .map(|q| -q.z)
            .fold(0.0, f64::max)
    }

    /// The box the tool's centre cuts in, seen from above: every feed move's end, rapids left out.
    /// Empty when nothing is cut.
    pub fn cut_bounds(&self) -> Aabb2 {
        let cuts = self
            .passes
            .iter()
            .flat_map(|p| &p.moves)
            .filter(|m| !m.rapid);
        cuts.map(|m| Vec2::new(m.to.x, m.to.y)).collect()
    }

    /// The length the tool cuts, mm: every feed move within a pass, rapids excluded (upstream's
    /// `Operation::cut_length`).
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
/// of a drilled hole (upstream's `vertical_down`, ops.rs l.1655).
pub fn straight_down(from: Vec3, to: Vec3) -> bool {
    (to.x - from.x).abs() < 1e-9 && (to.y - from.y).abs() < 1e-9 && to.z < from.z
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cut_length_counts_feed_moves_within_passes() {
        // Not ported: Carvepath never tested `cut_length`. Hand-checked: a 3-4-5 feed move (5),
        // a rapid of 10 (not counted), a 12 mm plunge (12); the second pass's 1 mm, but not the
        // travel between the passes: 18 mm.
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
}
