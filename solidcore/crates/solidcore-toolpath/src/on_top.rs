//! A sketch's own coordinates seen from above: where its points lie on the material's top, for a
//! sketch drawn on any plane parallel to it — raised, moved, turned about Z, or facing down.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/job.rs` (`to_machine`).
//!
//! | Rust              | Upstream     |
//! |-------------------|--------------|
//! | [`OnTop::of`]     | `to_machine`'s plane check |
//! | [`OnTop::point`]  | `to_machine` |
//!
//! Deviations: upstream moved the finished operation's points. Here the sketch's geometry is
//! placed before the operation runs, as a side-2 toolpath's is turned over
//! ([`crate::TurnOver`]): a sketch facing down (drawn on a bottom face) is a mirror image of its
//! own coordinates, and moving the output would have cut it with the mirror's hand. A placed loop
//! keeps its winding (a mirrored one is reversed), so climb stays climb. The plane's height is
//! not used, as upstream's was not: depths are measured from the material's top.

use cad_geom::profile::Seg2Geom;
use cad_geom::ring::Ring;
use cad_geom::Aabb2;
use cad_values::{Plane, Seg2, Vec2};

use super::curve::Path;
use super::region::Region;

/// How far a sketch's axes may lean out of the horizontal and still count as parallel to the
/// material's top: a unit vector's Z, so about 1 nm over a metre. Stricter than Carvepath's 1e-6
/// (DECISIONS, 2026-12-13): a refusal is the safe failure, and a sketch on the top face or a
/// plane parallel to it has an exact zero.
const FLAT: f64 = 1e-9;

/// The map from a sketch's own 2D coordinates to the machine's XY: its origin and its axes, seen
/// from above.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OnTop {
    origin: Vec2,
    x: Vec2,
    y: Vec2,
}

impl OnTop {
    /// The map for a sketch on `plane`, or `None` when the plane is not parallel to the XY plane
    /// (a sketch on a side cannot be cut from above).
    pub fn of(plane: &Plane) -> Option<OnTop> {
        let finite = [
            plane.origin.x,
            plane.origin.y,
            plane.x.x,
            plane.x.y,
            plane.y.x,
            plane.y.y,
        ]
        .iter()
        .all(|v| v.is_finite());
        // Written so a NaN height fails the test too.
        let flat = |z: f64| z.abs() <= FLAT;
        if !finite || !flat(plane.x.z) || !flat(plane.y.z) {
            return None;
        }
        Some(OnTop {
            origin: Vec2::new(plane.origin.x, plane.origin.y),
            x: Vec2::new(plane.x.x, plane.x.y),
            y: Vec2::new(plane.y.x, plane.y.y),
        })
    }

    /// Whether the sketch faces down (its axes, seen from above, are a mirror image).
    pub fn mirrored(self) -> bool {
        self.x.x * self.y.y - self.x.y * self.y.x < 0.0
    }

    /// A point of the sketch where it lies seen from above.
    pub fn point(self, p: Vec2) -> Vec2 {
        Vec2::new(
            self.origin.x + p.x * self.x.x + p.y * self.y.x,
            self.origin.y + p.x * self.x.y + p.y * self.y.y,
        )
    }

    /// A closed loop placed, wound as it was: a mirrored sketch's loops are reversed.
    pub fn ring(self, r: &Ring<Vec2>) -> Ring<Vec2> {
        let points: Vec<Vec2> = r.iter().map(|p| self.point(*p)).collect();
        Ring::new(if self.mirrored() {
            points.into_iter().rev().collect()
        } else {
            points
        })
    }

    /// A region placed: its outer loop and each hole, each wound as it was.
    pub fn region(self, r: &Region) -> Region {
        Region {
            outer: self.ring(&r.outer),
            holes: r.holes.iter().map(|h| self.ring(h)).collect(),
        }
    }

    /// A path placed, its points in the same order (an open path's start stays its start).
    pub fn path(self, p: &Path) -> Path {
        Path {
            points: p.points.iter().map(|q| self.point(*q)).collect(),
            closed: p.closed,
        }
    }

    /// The box `segs` fill seen from above: exact where the sketch's axes lie along the machine's
    /// (turned by quarters, or facing down), else within a thousandth of a millimetre, read off
    /// the turned curves.
    pub fn bounds(self, segs: &[Seg2]) -> Aabb2 {
        let square = (self.x.x == 0.0 && self.y.y == 0.0) || (self.x.y == 0.0 && self.y.x == 0.0);
        if square {
            let own = segs.iter().fold(Aabb2::EMPTY, |b, s| b.union(&s.bounds()));
            if own.is_empty() {
                return own;
            }
            return [own.min, own.max]
                .into_iter()
                .map(|p| self.point(p))
                .collect();
        }
        segs.iter()
            .flat_map(|s| s.polyline(1e-3))
            .map(|p| self.point(p))
            .collect()
    }

    /// A circle placed: its centre moves, its radius stays.
    pub fn circle(self, (c, r): (Vec2, f64)) -> (Vec2, f64) {
        (self.point(c), r)
    }
}

/// A box no wider than this, mm, has no width: a straight line along an axis, rounding included.
const NO_WIDTH: f64 = 1e-6;

/// Whether two boxes share any area: one that only touches the other's edge does not. A box with
/// no width (a straight line's) has no area to share: across itself it overlaps what it touches,
/// so a line along the other's edge does.
pub fn boxes_overlap(a: &Aabb2, b: &Aabb2) -> bool {
    let meet = |(a0, a1): (f64, f64), (b0, b1): (f64, f64)| {
        if a1 - a0 <= NO_WIDTH || b1 - b0 <= NO_WIDTH {
            a0 <= b1 + NO_WIDTH && b0 <= a1 + NO_WIDTH
        } else {
            a0 < b1 && b0 < a1
        }
    };
    meet((a.min.x, a.max.x), (b.min.x, b.max.x)) && meet((a.min.y, a.max.y), (b.min.y, b.max.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::vec_geom::Vec2Geom;
    use cad_values::Vec3;

    /// A square, anticlockwise.
    fn square() -> Ring<Vec2> {
        Ring::new(vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
        ])
    }

    /// The XY plane leaves every point where it is.
    #[test]
    fn the_top_plane_places_nothing() {
        let t = OnTop::of(&Plane::XY).unwrap();
        assert!(!t.mirrored());
        assert_eq!(t.point(Vec2::new(3.5, -2.0)), Vec2::new(3.5, -2.0));
    }

    /// A plane raised 18 mm, moved to (100, 50) and turned a quarter about Z: sketch (10, 0)
    /// lies at (100, 60), its height not used.
    #[test]
    fn a_raised_moved_turned_plane_places_its_points() {
        let plane = Plane {
            origin: Vec3::new(100.0, 50.0, 18.0),
            x: Vec3::Y,
            y: Vec3::new(-1.0, 0.0, 0.0),
        };
        let t = OnTop::of(&plane).unwrap();
        assert!(!t.mirrored());
        assert_eq!(t.point(Vec2::new(10.0, 0.0)), Vec2::new(100.0, 60.0));
        assert_eq!(t.point(Vec2::new(0.0, 10.0)), Vec2::new(90.0, 50.0));
        assert_eq!(
            t.circle((Vec2::new(10.0, 0.0), 3.0)),
            (Vec2::new(100.0, 60.0), 3.0)
        );
    }

    /// A sketch facing down (x along +X, y along −Y) is a mirror image seen from above: its
    /// points mirror in Y, and its loops keep the winding they were drawn with.
    #[test]
    fn a_face_down_sketch_mirrors_and_keeps_its_winding() {
        let plane = Plane {
            origin: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::new(0.0, -1.0, 0.0),
        };
        let t = OnTop::of(&plane).unwrap();
        assert!(t.mirrored());
        assert_eq!(t.point(Vec2::new(4.0, 6.0)), Vec2::new(4.0, -6.0));
        let placed = t.ring(&square());
        assert!(
            square().signed_area() > 0.0 && placed.signed_area() > 0.0,
            "anticlockwise both"
        );
        assert!(placed.iter().any(|p| *p == Vec2::new(10.0, -10.0)));
    }

    /// The box of a circle and a line, on the top plane, on one turned a quarter and moved, and on
    /// one turned an eighth.
    #[test]
    fn the_box_seen_from_above_follows_the_plane() {
        let circle = Seg2::Arc {
            center: Vec2::new(10.0, 0.0),
            radius: 2.0,
            start: 0.3,
            sweep: std::f64::consts::TAU,
        };
        let line = Seg2::Line {
            a: Vec2::new(0.0, 0.0),
            b: Vec2::new(5.0, 1.0),
        };
        let top = OnTop::of(&Plane::XY).unwrap().bounds(&[circle, line]);
        assert_eq!(
            (top.min, top.max),
            (Vec2::new(0.0, -2.0), Vec2::new(12.0, 2.0))
        );
        let turned = Plane {
            origin: Vec3::new(100.0, 50.0, 18.0),
            x: Vec3::Y,
            y: Vec3::new(-1.0, 0.0, 0.0),
        };
        let b = OnTop::of(&turned).unwrap().bounds(&[circle, line]);
        assert_eq!(
            (b.min, b.max),
            (Vec2::new(98.0, 50.0), Vec2::new(102.0, 62.0))
        );
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let eighth = Plane {
            origin: Vec3::ZERO,
            x: Vec3::new(h, h, 0.0),
            y: Vec3::new(-h, h, 0.0),
        };
        let b = OnTop::of(&eighth).unwrap().bounds(&[circle]);
        assert!(
            (b.center() - Vec2::new(10.0 * h, 10.0 * h)).len() < 2e-3,
            "{b:?}"
        );
        assert!(OnTop::of(&Plane::XY).unwrap().bounds(&[]).is_empty());
    }

    /// Boxes side by side share no area; one in the other does.
    #[test]
    fn boxes_that_only_touch_do_not_overlap() {
        let b = |x0: f64, x1: f64| Aabb2 {
            min: Vec2::new(x0, 0.0),
            max: Vec2::new(x1, 10.0),
        };
        assert!(!boxes_overlap(&b(0.0, 10.0), &b(10.0, 20.0)));
        assert!(boxes_overlap(&b(0.0, 10.0), &b(9.0, 20.0)));
        assert!(boxes_overlap(&b(0.0, 10.0), &b(2.0, 3.0)));
    }

    /// A straight line has no width: along the other box's edge it overlaps, rounding included;
    /// beside it, past the edge's end or only ending on it, it does not.
    #[test]
    fn a_line_along_a_boxs_edge_overlaps_it() {
        let b = |x: [f64; 2], y: [f64; 2]| Aabb2 {
            min: Vec2::new(x[0], y[0]),
            max: Vec2::new(x[1], y[1]),
        };
        let plate = b([0.0, 200.0], [0.0, 100.0]);
        for on in [
            b([0.0, 0.0], [20.0, 60.0]),
            b([-1e-12, -1e-12], [20.0, 60.0]),
            b([200.0, 200.0], [20.0, 60.0]),
            b([20.0, 60.0], [0.0, 0.0]),
            b([20.0, 60.0], [100.0, 100.0]),
            b([50.0, 50.0], [20.0, 60.0]),
        ] {
            assert!(boxes_overlap(&on, &plate), "{on:?}");
            assert!(boxes_overlap(&plate, &on), "{on:?}");
        }
        for off in [
            b([-0.01, -0.01], [20.0, 60.0]),
            b([0.0, 0.0], [120.0, 160.0]),
            b([0.0, 0.0], [100.0, 160.0]),
            b([-50.0, 0.0], [50.0, 50.0]),
        ] {
            assert!(!boxes_overlap(&off, &plate), "{off:?}");
            assert!(!boxes_overlap(&plate, &off), "{off:?}");
        }
    }

    /// A plane on a side, or one leaning, or one with no numbers, has no view from above.
    #[test]
    fn a_plane_not_parallel_to_the_top_has_no_place() {
        assert!(OnTop::of(&Plane::XZ).is_none());
        assert!(OnTop::of(&Plane::YZ).is_none());
        let leaning = Plane {
            origin: Vec3::ZERO,
            x: Vec3::new(0.8, 0.0, 0.6),
            y: Vec3::Y,
        };
        assert!(OnTop::of(&leaning).is_none());
        let nan = Plane {
            origin: Vec3::new(f64::NAN, 0.0, 0.0),
            ..Plane::XY
        };
        assert!(OnTop::of(&nan).is_none());
    }
}
