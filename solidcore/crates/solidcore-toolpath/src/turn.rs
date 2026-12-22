//! Turning the material over for its second side (double-sided jobs): the mirror across the
//! material's middle that takes a point drawn as seen from above, side 1 up, to where the machine
//! sees it once the material is turned over.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/setup.rs` (`JobSetup::flipped`).
//!
//! | Rust              | Upstream             |
//! |-------------------|----------------------|
//! | [`TurnOver::point`] | `JobSetup::flipped` |
//!
//! Deviations: upstream mirrored the finished operation's points, after reading a down-facing
//! sketch in world coordinates, which had already mirrored it once, so the two mirrors left every
//! cut's hand as drawn. Here the side-2 geometry is drawn as seen from above and mirrored once,
//! before the operation runs (the Routing decision of 2026-12-13): the operation cuts what the
//! machine sees, so climb stays climb, pocket clearing stays climb and a thread stays
//! right-handed. The mirror is applied to each input the operations read — loops, regions, open
//! paths, circles, a body's sample points, a picture — and, for showing side 2 on the design, to
//! a finished toolpath. A mirrored ring keeps its winding (its order is reversed), so a loop
//! turned over is wound as it was drawn.

use cad_geom::ring::Ring;
use cad_values::{Vec2, Vec3};

use super::curve::Path;
use super::image::{Gray, ImagePlace};
use super::region::Region;
use super::toolpath::Toolpath;

/// How the material turns over, and about which line: end over end about the line `y = mid`
/// (Y mirrors), or side over side about `x = mid` (X mirrors). `mid` is the material's middle:
/// its lower-left corner plus half its size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TurnOver {
    /// About the material's middle along X: Y mirrors.
    EndOverEnd {
        /// The material's middle in Y, mm.
        mid: f64,
    },
    /// About the material's middle along Y: X mirrors.
    SideOverSide {
        /// The material's middle in X, mm.
        mid: f64,
    },
}

impl TurnOver {
    /// A point as the machine sees it once the material is turned over (upstream's `flipped`).
    pub fn point(self, p: Vec2) -> Vec2 {
        match self {
            TurnOver::EndOverEnd { mid } => Vec2::new(p.x, 2.0 * mid - p.y),
            TurnOver::SideOverSide { mid } => Vec2::new(2.0 * mid - p.x, p.y),
        }
    }

    /// A 3D point turned over, its height kept: Z is measured from the face being cut, on either
    /// side.
    pub fn point3(self, p: Vec3) -> Vec3 {
        let q = self.point(Vec2::new(p.x, p.y));
        Vec3::new(q.x, q.y, p.z)
    }

    /// A box (lowest and highest corners) turned over: the box the turned shape fills, heights
    /// kept.
    pub fn bounds(self, min: [f64; 3], max: [f64; 3]) -> ([f64; 3], [f64; 3]) {
        let a = self.point(Vec2::new(min[0], min[1]));
        let b = self.point(Vec2::new(max[0], max[1]));
        (
            [a.x.min(b.x), a.y.min(b.y), min[2]],
            [a.x.max(b.x), a.y.max(b.y), max[2]],
        )
    }

    /// A closed loop turned over, wound as it was: the mirror reverses a loop's winding, so its
    /// order is reversed too.
    pub fn ring(self, r: &Ring<Vec2>) -> Ring<Vec2> {
        Ring::new(r.iter().rev().map(|p| self.point(*p)).collect())
    }

    /// A region turned over: its outer loop and each hole, each wound as it was.
    pub fn region(self, r: &Region) -> Region {
        Region {
            outer: self.ring(&r.outer),
            holes: r.holes.iter().map(|h| self.ring(h)).collect(),
        }
    }

    /// A path turned over, its points in the same order (an open path's start stays its start).
    pub fn path(self, p: &Path) -> Path {
        Path {
            points: p.points.iter().map(|q| self.point(*q)).collect(),
            closed: p.closed,
        }
    }

    /// A circle turned over: its centre moves, its radius stays.
    pub fn circle(self, (c, r): (Vec2, f64)) -> (Vec2, f64) {
        (self.point(c), r)
    }

    /// A finished toolpath's points turned over, heights kept: for showing a side-2 toolpath,
    /// computed as the machine sees it, back on the design as drawn. Not for cutting: the mirror
    /// changes a cut's hand, which is why side 2 mirrors its inputs instead.
    pub fn toolpath(self, t: &Toolpath) -> Toolpath {
        let mut out = t.clone();
        for pass in &mut out.passes {
            for m in &mut pass.moves {
                m.to = self.point3(m.to);
            }
        }
        out
    }

    /// A direction's angle from X, degrees, as turning over mirrors it (CAMCarve/routing#79):
    /// side over side `180 - a`, end over end `-a`.
    pub fn angle_deg(self, a: f64) -> f64 {
        match self {
            TurnOver::SideOverSide { .. } => 180.0 - a,
            TurnOver::EndOverEnd { .. } => -a,
        }
    }

    /// A picture placed on the stock, turned over: the picture mirrored (its columns or its rows
    /// reversed) and its place moved so it covers the turned-over rectangle.
    pub fn picture(self, g: &Gray, place: &ImagePlace) -> (Gray, ImagePlace) {
        let (w, h) = (g.w, g.h);
        let at = |i: usize, j: usize| g.px.get(j * w + i).copied().unwrap_or(0);
        let mut px = Vec::with_capacity(g.px.len());
        for j in 0..h {
            for i in 0..w {
                px.push(match self {
                    TurnOver::SideOverSide { .. } => at(w - 1 - i, j),
                    TurnOver::EndOverEnd { .. } => at(i, h - 1 - j),
                });
            }
        }
        let (width, height) = (place.width, place.height(g));
        let corner = match self {
            TurnOver::SideOverSide { mid } => Vec2::new(2.0 * mid - place.x - width, place.y),
            TurnOver::EndOverEnd { mid } => Vec2::new(place.x, 2.0 * mid - place.y - height),
        };
        let turned = ImagePlace {
            x: corner.x,
            y: corner.y,
            ..place.clone()
        };
        (Gray { w, h, px }, turned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{signed_area, Move, Pass};

    /// A 100 × 50 sheet at (10, 20): end over end mirrors Y about 45, side over side X about 60;
    /// turning over twice is no turn.
    #[test]
    fn a_point_turns_over_about_the_materials_middle() {
        let end = TurnOver::EndOverEnd { mid: 20.0 + 25.0 };
        let side = TurnOver::SideOverSide { mid: 10.0 + 50.0 };
        let p = Vec2::new(15.0, 30.0);
        assert_eq!(end.point(p), Vec2::new(15.0, 60.0));
        assert_eq!(side.point(p), Vec2::new(105.0, 30.0));
        assert_eq!(end.point(end.point(p)), p);
        // The sheet's corners trade places.
        assert_eq!(side.point(Vec2::new(10.0, 20.0)), Vec2::new(110.0, 20.0));
        assert_eq!(
            end.point3(Vec3::new(15.0, 30.0, -4.0)),
            Vec3::new(15.0, 60.0, -4.0)
        );
    }

    /// A box at a 100 mm sheet's left end lands at its right end, the same size and height.
    #[test]
    fn a_box_turns_over_to_the_box_the_turned_shape_fills() {
        let side = TurnOver::SideOverSide { mid: 60.0 };
        assert_eq!(
            side.bounds([10.0, 20.0, 0.0], [30.0, 25.0, 5.0]),
            ([90.0, 20.0, 0.0], [110.0, 25.0, 5.0])
        );
    }

    /// A counter-clockwise square stays counter-clockwise turned over, and a region's hole with it.
    #[test]
    fn a_loop_turned_over_keeps_its_winding() {
        let square = |x: f64, y: f64, s: f64| {
            Ring::new(vec![
                Vec2::new(x, y),
                Vec2::new(x + s, y),
                Vec2::new(x + s, y + s),
                Vec2::new(x, y + s),
            ])
        };
        let side = TurnOver::SideOverSide { mid: 50.0 };
        let r = Region {
            outer: square(0.0, 0.0, 20.0),
            holes: vec![square(5.0, 5.0, 4.0)],
        };
        let t = side.region(&r);
        assert!((signed_area(&t.outer) - signed_area(&r.outer)).abs() < 1e-12);
        assert!((signed_area(&t.holes[0]) - signed_area(&r.holes[0])).abs() < 1e-12);
        assert!(t.contains(Vec2::new(90.0, 2.0)) && !t.contains(Vec2::new(93.0, 7.0)));
        assert_eq!(
            side.circle((Vec2::new(10.0, 3.0), 2.5)),
            (Vec2::new(90.0, 3.0), 2.5)
        );
        let path = Path {
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)],
            closed: false,
        };
        assert_eq!(side.path(&path).points[0], Vec2::new(100.0, 0.0));
    }

    /// A 2 × 1 picture's columns swap side over side and its place moves to the mirrored
    /// rectangle; end over end its single row stays and the place moves in Y.
    #[test]
    fn a_picture_turns_over_with_its_place() {
        let g = Gray {
            w: 2,
            h: 1,
            px: vec![0, 65535],
        };
        let place = ImagePlace {
            width: 20.0,
            height: None,
            x: 10.0,
            y: 0.0,
            invert: false,
        };
        let (t, at) = TurnOver::SideOverSide { mid: 50.0 }.picture(&g, &place);
        assert_eq!(t.px, vec![65535, 0]);
        assert_eq!((at.x, at.y, at.width), (70.0, 0.0, 20.0));
        let (t, at) = TurnOver::EndOverEnd { mid: 30.0 }.picture(&g, &place);
        assert_eq!(t.px, vec![0, 65535]);
        assert_eq!((at.x, at.y), (10.0, 50.0));
        // The same spot of the picture lands on the mirrored spot of the stock.
        let side = TurnOver::SideOverSide { mid: 50.0 };
        let (t, at) = side.picture(&g, &place);
        for x in [11.0, 14.0, 26.0, 29.0] {
            let p = side.point(Vec2::new(x, 5.0));
            assert_eq!(at.value(&t, p.x, p.y), place.value(&g, x, 5.0));
        }
    }

    #[test]
    fn a_toolpath_shown_back_keeps_its_heights_and_rapids() {
        let tp = Toolpath {
            passes: vec![Pass {
                moves: vec![
                    Move {
                        to: Vec3::new(1.0, 2.0, 5.0),
                        rapid: true,
                    },
                    Move {
                        to: Vec3::new(1.0, 2.0, -3.0),
                        rapid: false,
                    },
                ],
            }],
            ..Toolpath::default()
        };
        let back = TurnOver::EndOverEnd { mid: 10.0 }.toolpath(&tp);
        assert_eq!(back.passes[0].moves[0].to, Vec3::new(1.0, 18.0, 5.0));
        assert!(back.passes[0].moves[0].rapid && !back.passes[0].moves[1].rapid);
        assert_eq!(back.passes[0].moves[1].to.z, -3.0);
    }
}
