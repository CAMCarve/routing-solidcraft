//! Places on a drawn curve, as a share of its length: how a start point or a tab picked in the
//! view stays where it was picked when the curve is moved, turned or stretched.

use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Seg2, Vec2};

use crate::curve::{flatten, Path};
use crate::tabs::{open_tab_centres, ring_length, tab_centres};

/// The nearest place on a curve to a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// How far along the curve, as a share of its length: 0 its start, 1 its end.
    pub at: f64,
    /// The place itself.
    pub point: Vec2,
    /// Its distance from the point asked about, mm.
    pub distance: f64,
}

/// One curve's segments, in order, as a polyline within `step`.
pub fn polyline(segs: &[Seg2], step: f64) -> Vec<Vec2> {
    let mut out: Vec<Vec2> = Vec::new();
    for s in segs {
        for p in flatten(s, step) {
            if out.last().is_none_or(|q| q.dist(p) > 0.0) {
                out.push(p);
            }
        }
    }
    out
}

/// One piece of a polyline: its ends, the length before it and its own.
type Piece = (Vec2, Vec2, f64, f64);

/// The pieces of a polyline, and the whole length; `None` for one with no length.
fn pieces(line: &[Vec2]) -> Option<(Vec<Piece>, f64)> {
    let mut run = 0.0_f64;
    let mut out = Vec::with_capacity(line.len());
    for (a, b) in line.iter().zip(line.iter().skip(1)) {
        let d = a.dist(*b);
        out.push((*a, *b, run, d));
        run += d;
    }
    (run > 0.0 && run.is_finite()).then_some((out, run))
}

/// The place a share `at` of the way along `line`, its ends for one outside 0 to 1.
pub fn place_at(line: &[Vec2], at: f64) -> Option<Vec2> {
    let (all, whole) = pieces(line)?;
    let want = at.clamp(0.0, 1.0) * whole;
    let (a, b, before, d) = all
        .iter()
        .find(|(_, _, before, d)| want <= before + d)
        .or_else(|| all.last())?;
    let t = if *d > 0.0 {
        ((want - before) / d).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Some(*a + (*b - *a) * t)
}

/// The place on `line` nearest to `q`.
pub fn nearest_place(line: &[Vec2], q: Vec2) -> Option<Place> {
    let (all, whole) = pieces(line)?;
    let mut best: Option<Place> = None;
    for (a, b, before, d) in all {
        if d <= 0.0 {
            continue;
        }
        let t = ((q - a).dot(b - a) / (d * d)).clamp(0.0, 1.0);
        let point = a + (b - a) * t;
        let distance = point.dist(q);
        if best.is_none_or(|w| distance < w.distance) {
            best = Some(Place {
                at: (before + t * d) / whole,
                point,
                distance,
            });
        }
    }
    best
}

/// Where `other` crosses `line`, as places on `line` in its order.
pub fn crossings(line: &[Vec2], other: &[Vec2]) -> Vec<Place> {
    let Some((all, whole)) = pieces(line) else {
        return Vec::new();
    };
    let mut out: Vec<Place> = Vec::new();
    for (a, b, before, d) in all {
        for (p, q) in other.iter().zip(other.iter().skip(1)) {
            let (r, s) = (b - a, *q - *p);
            let turn = r.x * s.y - r.y * s.x;
            if turn.abs() <= 1e-12 * d * p.dist(*q) {
                continue;
            }
            let ap = *p - a;
            let t = (ap.x * s.y - ap.y * s.x) / turn;
            let u = (ap.x * r.y - ap.y * r.x) / turn;
            if !(0.0..=1.0).contains(&t) || !(0.0..=1.0).contains(&u) {
                continue;
            }
            let place = Place {
                at: (before + t * d) / whole,
                point: a + r * t,
                distance: 0.0,
            };
            // A crossing at a joint is met by both pieces that share it.
            if out.iter().all(|w| w.point.dist(place.point) > 1e-6) {
                out.push(place);
            }
        }
    }
    out
}

/// Places evenly along a path, `count` of them, or one about every `spacing` mm when that is more
/// than 0; at most `most`.
pub fn evenly_placed(path: &Path, count: usize, spacing: f64, most: usize) -> Vec<Vec2> {
    let long = if path.closed {
        ring_length(&path.points)
    } else {
        pieces(&path.points).map_or(0.0, |(_, d)| d)
    };
    let n = if spacing > 0.0 {
        (long / spacing).round().clamp(1.0, 1e6) as usize
    } else {
        count
    };
    let n = n.min(most);
    if path.closed {
        tab_centres(&path.points, n, 0.0, false)
    } else {
        open_tab_centres(&path.points, n, 0.0, false)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn corner() -> Vec<Vec2> {
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 30.0),
        ]
    }

    #[test]
    fn a_place_is_a_share_of_the_length_and_back() {
        let line = corner();
        let p = place_at(&line, 0.5).unwrap();
        assert!(p.dist(Vec2::new(10.0, 10.0)) < 1e-9, "{p:?}");
        let back = nearest_place(&line, Vec2::new(12.0, 10.0)).unwrap();
        assert!(
            (back.at - 0.5).abs() < 1e-9 && (back.distance - 2.0).abs() < 1e-9,
            "{back:?}"
        );
        assert_eq!(place_at(&line, 7.0), Some(Vec2::new(10.0, 30.0)));
        assert_eq!(place_at(&line[..1], 0.5), None);
    }

    #[test]
    fn a_line_crosses_once_even_at_a_joint() {
        let line = corner();
        let found = crossings(&line, &[Vec2::new(5.0, -5.0), Vec2::new(15.0, 5.0)]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].point.dist(Vec2::new(10.0, 0.0)) < 1e-9);
        assert!(crossings(&line, &[Vec2::new(0.0, 5.0), Vec2::new(5.0, 5.0)]).is_empty());
    }
}
