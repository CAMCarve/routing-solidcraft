//! Corners cut sharp: round the outside of a corner the tool runs past it and back, so it leaves
//! the corner's edge instead of rolling over it; inside one, a V-bit climbs into the corner its
//! round edge could not reach. No upstream counterpart.

use cad_geom::vec_geom::Vec2Geom;
use cad_geom::{det, ring::Ring};
use cad_values::{Vec2, Vec3};

use super::offset::Side;
use super::region::{signed_area, Region};

/// The least turn that counts as a corner, degrees: more than a flattened curve bends at a point.
const CORNER_DEG: f64 = 15.0;
/// How near the points of an offset lie to where its corners' arcs start and end, mm.
const MATCH: f64 = 1e-3;

/// A corner of an outline as the cut beside it sees it.
#[derive(Debug, Clone, Copy)]
struct Corner {
    /// The corner itself.
    at: Vec2,
    /// The way along the edge into it, and out of it, the outline run so that the tool is on the
    /// right.
    into: Vec2,
    out: Vec2,
}

fn unit(a: Vec2, b: Vec2) -> Option<Vec2> {
    let l = a.dist(b);
    (l > 1e-9).then(|| Vec2::new((b.x - a.x) / l, (b.y - a.y) / l))
}

/// The right-hand normal of a direction.
pub(crate) fn right_of(d: Vec2) -> Vec2 {
    Vec2::new(d.y, -d.x)
}

/// The corners of `ring` run as it is.
fn corners(ring: &[Vec2]) -> Vec<Corner> {
    let n = ring.len();
    let least = det::sin(CORNER_DEG.to_radians());
    let mut out = Vec::new();
    for i in 0..n {
        let at = |k: usize| ring.get(k % n).copied().unwrap_or_default();
        let (a, b, c) = (at(i + n - 1), at(i), at(i + 1));
        let (Some(into), Some(away)) = (unit(a, b), unit(b, c)) else {
            continue;
        };
        if into.cross(away).abs() >= least || into.dot(away) < 0.0 {
            out.push(Corner {
                at: b,
                into,
                out: away,
            });
        }
    }
    out
}

/// The outlines of `region` run so that a cut on `side` has the tool on the right.
fn tool_on_the_right(region: &Region, side: Side) -> Vec<Vec<Vec2>> {
    let turned = |l: &Ring<Vec2>, hole: bool| {
        let mut pts = l.to_vec();
        // Anticlockwise, the filled area is on an outer loop's left and on a hole's right.
        let filled_left = (signed_area(&pts) > 0.0) != hole;
        if filled_left != (side == Side::Outside) {
            pts.reverse();
        }
        pts
    };
    std::iter::once(turned(&region.outer, false))
        .chain(region.holes.iter().map(|h| turned(h, true)))
        .collect()
}

/// Where two edges' lines moved `d` to the tool's side meet, for a corner whose tool is on the
/// right. `None` when they run back on themselves.
fn meet(c: &Corner, d: f64) -> Option<Vec2> {
    let (m, n) = (right_of(c.into), right_of(c.out));
    let k = 1.0 + m.dot(n);
    (k > 1e-6).then(|| Vec2::new(c.at.x + (m.x + n.x) * d / k, c.at.y + (m.y + n.y) * d / k))
}

/// `ring`, an offset of `region` at `d` on `side`, with the arcs round its outside corners
/// replaced by the edges' lines run on until they meet (cut off square where that is far out).
/// A corner whose sharp run `clear` refuses keeps its arc.
pub(crate) fn sharp_outside(
    ring: &Ring<Vec2>,
    region: &Region,
    side: Side,
    d: f64,
    clear: impl Fn(&[Vec2]) -> bool,
) -> Ring<Vec2> {
    let mut pts = ring.to_vec();
    if d <= MATCH || side == Side::On {
        return Ring::new(pts);
    }
    for c in tool_on_the_right(region, side)
        .iter()
        .flat_map(|l| corners(l))
    {
        // The tool rolls round a corner that turns away from it.
        if c.into.cross(c.out) <= 0.0 {
            continue;
        }
        let (m, n) = (right_of(c.into), right_of(c.out));
        let from = Vec2::new(c.at.x + m.x * d, c.at.y + m.y * d);
        let to = Vec2::new(c.at.x + n.x * d, c.at.y + n.y * d);
        let find = |q: Vec2| pts.iter().position(|p| p.dist(q) <= MATCH);
        let (Some(mut i), Some(mut j)) = (find(from), find(to)) else {
            continue;
        };
        let count = pts.len();
        let at = |k: usize| pts.get(k % count).copied().unwrap_or_default();
        // The arc runs from one to the other through points all `d` from the corner, whichever
        // way round the ring goes.
        let round = |i: usize, j: usize| {
            let steps = (j + count - i) % count;
            (0..=steps).all(|k| (at(i + k).dist(c.at) - d).abs() <= MATCH)
        };
        let forward = round(i, j);
        if !forward {
            if !round(j, i) {
                continue;
            }
            std::mem::swap(&mut i, &mut j);
        }
        let sharp: Vec<Vec2> = if m.dot(n) >= -0.3 {
            meet(&c, d).into_iter().collect()
        } else {
            vec![
                Vec2::new(from.x + c.into.x * d, from.y + c.into.y * d),
                Vec2::new(to.x - c.out.x * d, to.y - c.out.y * d),
            ]
        };
        let sharp: Vec<Vec2> = if forward {
            sharp
        } else {
            sharp.into_iter().rev().collect()
        };
        let run: Vec<Vec2> = std::iter::once(at(i))
            .chain(sharp)
            .chain(std::iter::once(at(j)))
            .collect();
        if !clear(&run) {
            continue;
        }
        let steps = (i + count - j) % count;
        let rest: Vec<Vec2> = (1..steps).map(|k| at(j + k)).collect();
        pts = run.into_iter().chain(rest).collect();
    }
    Ring::new(pts)
}

/// Where a V-bit climbs into an inside corner: from the cut's corner at full depth to the place
/// its point reaches the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Climb {
    from: Vec2,
    to: Vec2,
}

/// The climbs of a cut on `side` of `region` at `d`, its V-bit leaving `tip` (its flat tip's
/// radius and the allowance) from the edges at the surface.
pub(crate) fn climbs(region: &Region, side: Side, d: f64, tip: f64) -> Vec<Climb> {
    if side == Side::On || d <= tip + MATCH {
        return Vec::new();
    }
    tool_on_the_right(region, side)
        .iter()
        .flat_map(|l| corners(l))
        .filter(|c| c.into.cross(c.out) < 0.0)
        .filter_map(|c| {
            Some(Climb {
                from: meet(&c, d)?,
                to: meet(&c, tip)?,
            })
        })
        .collect()
}

/// A pass at most `depth` deep with the climbs at its corners, each the last time the pass comes
/// to it: out at the pass's own depth to where the climb is that deep, up it, and back.
pub(crate) fn with_climbs(pass: &[Vec3], climbs: &[Climb], depth: f64) -> Vec<Vec3> {
    let mut done = vec![false; climbs.len()];
    let mut back: Vec<Vec3> = Vec::with_capacity(pass.len());
    for q in pass.iter().rev() {
        back.push(*q);
        let here = Vec2::new(q.x, q.y);
        for (c, done) in climbs.iter().zip(&mut done) {
            if *done || c.from.dist(here) > MATCH || q.z > -1e-9 {
                continue;
            }
            *done = true;
            let t = (1.0 + q.z / depth).clamp(0.0, 1.0);
            let out = Vec3::new(
                c.from.x + (c.to.x - c.from.x) * t,
                c.from.y + (c.to.y - c.from.y) * t,
                q.z,
            );
            let top = Vec3::new(c.to.x, c.to.y, 0.0);
            back.extend([out, top, out, *q]);
        }
    }
    back.reverse();
    back.dedup();
    back
}
