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

use cad_geom::ring::Ring;
use cad_values::{Plane, Vec2};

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

    /// A circle placed: its centre moves, its radius stays.
    pub fn circle(self, (c, r): (Vec2, f64)) -> (Vec2, f64) {
        (self.point(c), r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
