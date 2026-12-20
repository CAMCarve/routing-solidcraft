//! What an earlier, larger tool left for the next one: the stretches of the smaller tool's paths
//! where it still takes something off. No upstream counterpart: Carvepath cut a pocket with one
//! tool.

use std::collections::HashMap;

use cad_geom::det;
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
        Near::to_sides(
            loops.into_iter().flat_map(cad_geom::ring::Chain::edges),
            reach,
        )
    }

    /// [`Near::new`] for open runs.
    fn to_runs(runs: &[Vec<Vec2>], reach: f64) -> Near {
        Near::to_sides(
            runs.iter().flat_map(|r| r.iter().zip(r.iter().skip(1))),
            reach,
        )
    }

    fn to_sides<'a>(sides: impl Iterator<Item = (&'a Vec2, &'a Vec2)>, reach: f64) -> Near {
        let reach = reach.max(0.0);
        let cell = reach.max(1.0);
        let mut cells: HashMap<(i64, i64), Vec<(Vec2, Vec2)>> = HashMap::new();
        for (a, b) in sides {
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

/// Whether some of a line, closed or open, runs further than `reach` from every line of `cut`:
/// there the tool meets what those never took off.
pub(crate) fn strays<'a>(
    line: &[Vec2],
    closed: bool,
    cut: impl IntoIterator<Item = (&'a [Vec2], bool)>,
    reach: f64,
) -> bool {
    fn sides(pts: &[Vec2], closed: bool) -> impl Iterator<Item = (&Vec2, &Vec2)> {
        let close = pts.last().zip(pts.first()).filter(|_| closed);
        pts.iter().zip(pts.iter().skip(1)).chain(close)
    }
    let near = Near::to_sides(
        cut.into_iter().flat_map(|(pts, closed)| sides(pts, closed)),
        reach,
    );
    let look = LOOK.max(near.reach / 4.0);
    sides(line, closed).any(|(a, b)| {
        let n = (a.dist(*b) / look).ceil().clamp(1.0, MAX_LOOKS as f64) as usize;
        (0..=n).any(|k| {
            let t = k as f64 / n as f64;
            !near.hit(Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t))
        })
    })
}

/// Where one earlier tool leaves nothing for a smaller one.
pub(crate) enum Cleared {
    /// It cleared all its centre could reach, and went round the edge of that.
    Round {
        /// The region's outlines nearer than the earlier tool's centre came to them.
        edge: Near,
        /// Its outermost way round, as near as the smaller tool is inside its cut.
        way: Near,
    },
    /// It ran in lines and never round the edge: between their ends it left scallops.
    Lines {
        /// Its lines, as near as the smaller tool is inside their cut.
        inside: Near,
        /// Its lines, as far as they cut.
        cut: Near,
        /// The smaller tool's radius.
        small: f64,
    },
}

/// The places round the smaller tool that are looked at between two lines.
const ROUND: usize = 32;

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
        Cleared::Round {
            edge: Near::new(outlines, large + left - SLACK),
            way: Near::new(way, large - small + SLACK),
        }
    }

    /// An earlier tool of radius `large` that cut along `lines` and not round their ends, for a
    /// later one of radius `small`.
    pub(crate) fn by_lines(lines: &[Vec<Vec2>], large: f64, small: f64) -> Cleared {
        Cleared::Lines {
            inside: Near::to_runs(lines, large - small),
            cut: Near::to_runs(lines, large + SLACK),
            small,
        }
    }

    /// Whether the smaller tool at `q`, inside the region, cuts only air.
    fn holds(&self, q: Vec2) -> bool {
        match self {
            Cleared::Round { edge, way } => !edge.hit(q) || way.hit(q),
            // Inside one line's cut, or all the tool covers inside several's.
            Cleared::Lines { inside, cut, small } => {
                inside.hit(q)
                    || (cut.hit(q)
                        && [1.0, 0.5].iter().all(|part| {
                            (0..ROUND).all(|k| {
                                let (s, c) =
                                    det::sin_cos(std::f64::consts::TAU * k as f64 / ROUND as f64);
                                let r = small * part;
                                cut.hit(Vec2::new(q.x + r * c, q.y + r * s))
                            })
                        }))
            }
        }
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
