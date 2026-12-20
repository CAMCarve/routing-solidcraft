//! What an earlier, larger tool left for the next one: the stretches of the smaller tool's paths
//! where it still takes something off. No upstream counterpart: Carvepath cut a pocket with one
//! tool.

use std::collections::HashMap;

use cad_geom::ring::Ring;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};

use super::curve::simplify;
use super::pocket::Piece;
use super::region::seg_dist;

/// How far apart a path is looked at, mm, and the most looks along one side of it.
const LOOK: f64 = 0.25;
const MAX_LOOKS: usize = 1 << 16;
/// How much nearer than it needs to be a place must be to count as cleared, mm: more than a
/// flattened arc is off its curve.
const SLACK: f64 = 0.01;

/// Line segments in squares, to ask whether one is within a fixed reach of a place.
pub(crate) struct Near {
    reach: f64,
    cell: f64,
    cells: HashMap<(i64, i64), Vec<(Vec2, Vec2)>>,
}

impl Near {
    pub(crate) fn new<'a>(loops: impl IntoIterator<Item = &'a Ring<Vec2>>, reach: f64) -> Near {
        let reach = reach.max(0.0);
        let cell = reach.max(1.0);
        let mut cells: HashMap<(i64, i64), Vec<(Vec2, Vec2)>> = HashMap::new();
        for (a, b) in loops.into_iter().flat_map(cad_geom::ring::Chain::edges) {
            let n = (a.dist(*b) / cell).ceil().clamp(1.0, MAX_LOOKS as f64) as usize;
            let at = |k: usize| {
                let t = k as f64 / n as f64;
                Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
            };
            for k in 0..n {
                let (p, q) = (at(k), at(k + 1));
                let low = |u: f64, v: f64| ((u.min(v) - reach) / cell).floor() as i64;
                let high = |u: f64, v: f64| ((u.max(v) + reach) / cell).floor() as i64;
                for x in low(p.x, q.x)..=high(p.x, q.x) {
                    for y in low(p.y, q.y)..=high(p.y, q.y) {
                        cells.entry((x, y)).or_default().push((p, q));
                    }
                }
            }
        }
        Near { reach, cell, cells }
    }

    fn round(&self, q: Vec2) -> impl Iterator<Item = &(Vec2, Vec2)> {
        let key = (
            (q.x / self.cell).floor() as i64,
            (q.y / self.cell).floor() as i64,
        );
        self.cells.get(&key).into_iter().flatten()
    }

    /// Whether a segment is within the reach of `q`.
    pub(crate) fn hit(&self, q: Vec2) -> bool {
        self.round(q)
            .any(|(a, b)| seg_dist(q, *a, *b) <= self.reach)
    }

    /// How far the nearest segment within the reach of `q` is.
    pub(crate) fn distance(&self, q: Vec2) -> Option<f64> {
        self.round(q)
            .map(|(a, b)| seg_dist(q, *a, *b))
            .filter(|d| *d <= self.reach)
            .min_by(f64::total_cmp)
    }
}

/// Where one earlier tool leaves nothing for a smaller one.
pub(crate) struct Cleared {
    /// The region's outlines nearer than the earlier tool's centre came to them.
    edge: Near,
    /// The earlier tool's outermost way round, as near as the smaller tool is inside its cut.
    way: Near,
}

impl Cleared {
    /// An earlier tool of radius `large` whose centre stayed `large + left` from `outlines`,
    /// going round `way` there, for a later one of radius `small`.
    pub(crate) fn by(
        outlines: &[Ring<Vec2>],
        way: &[Ring<Vec2>],
        large: f64,
        left: f64,
        small: f64,
    ) -> Cleared {
        Cleared {
            edge: Near::new(outlines, large + left - SLACK),
            way: Near::new(way, large - small + SLACK),
        }
    }

    /// Whether the smaller tool at `q`, inside the region, cuts only air.
    fn holds(&self, q: Vec2) -> bool {
        !self.edge.hit(q) || self.way.hit(q)
    }
}

/// The stretches of `pieces` where the tool still cuts after the ones before it, each begun and
/// ended in what they cleared, so it goes down in air.
pub(crate) fn left_over(pieces: Vec<Piece>, before: &[Cleared]) -> Vec<Piece> {
    if before.is_empty() {
        return pieces;
    }
    let cuts = |q: Vec2| !before.iter().any(|c| c.holds(q));
    let mut out = Vec::new();
    for piece in pieces {
        let (path, closed) = match &piece {
            Piece::Open(run) => (run, false),
            Piece::Closed(ring) => (ring, true),
        };
        let places = looked_at(path, closed);
        let mut on: Vec<bool> = places.iter().map(|q| cuts(*q)).collect();
        if on.iter().all(|v| *v) {
            out.push(piece);
            continue;
        }
        let mut places = places;
        if closed {
            // From a place that is cleared, so no stretch runs over the start.
            if let Some(k) = on.iter().position(|v| !v) {
                places.rotate_left(k);
                on.rotate_left(k);
            }
            if let (Some(&q), Some(&v)) = (places.first(), on.first()) {
                places.push(q);
                on.push(v);
            }
        }
        let mut run: Vec<Vec2> = Vec::new();
        let mut last = None;
        for (q, v) in places.iter().zip(&on) {
            if *v {
                if run.is_empty() {
                    run.extend(last);
                }
                run.push(*q);
            } else if !run.is_empty() {
                run.push(*q);
                out.push(Piece::Open(simplify_xy(&run, 0.001)));
                run.clear();
            }
            last = Some(*q);
        }
        if run.len() >= 2 {
            out.push(Piece::Open(simplify_xy(&run, 0.001)));
        }
    }
    out
}

/// A path's points with more between them, none further than [`LOOK`] from the next.
fn looked_at(path: &[Vec2], closed: bool) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = path.first().copied().into_iter().collect();
    let close = path.last().zip(path.first()).filter(|_| closed);
    for (a, b) in path.iter().zip(path.iter().skip(1)).chain(close) {
        let n = (a.dist(*b) / LOOK).ceil().clamp(1.0, MAX_LOOKS as f64) as usize;
        out.extend((1..=n).map(|k| {
            let t = k as f64 / n as f64;
            Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
        }));
    }
    if closed {
        out.pop();
    }
    out
}

/// [`simplify`] in the plane.
fn simplify_xy(pts: &[Vec2], tol: f64) -> Vec<Vec2> {
    let flat: Vec<Vec3> = pts.iter().map(|q| Vec3::new(q.x, q.y, 0.0)).collect();
    simplify(&flat, tol)
        .into_iter()
        .map(|q| Vec2::new(q.x, q.y))
        .collect()
}
