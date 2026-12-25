//! Places on a drawn curve, as a share of its length: how a start point or a tab picked in the
//! view stays where it was picked when the curve is moved, turned or stretched.

use cad_geom::ring::Ring;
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

/// The pieces of `line` that lie on none of `rings`: `line` split wherever it meets a ring, the
/// parts within `tol` of one left out, the rest in order. Each ring is a closed loop, its first
/// point not repeated. What a cut along every drawn line still has to cut once the shapes those
/// lines bound are cut along their outlines.
pub fn off_rings(line: &[Vec2], rings: &[Vec<Vec2>], tol: f64) -> Vec<Vec<Vec2>> {
    let edges: Vec<(Vec2, Vec2)> = rings
        .iter()
        .flat_map(|r| {
            r.iter()
                .zip(r.iter().cycle().skip(1))
                .map(|(p, q)| (*p, *q))
        })
        .collect();
    let grid = EdgeGrid::new(&edges, tol);
    let mut out: Vec<Vec<Vec2>> = Vec::new();
    let mut piece: Vec<Vec2> = Vec::new();
    let mut near: Vec<usize> = Vec::new();
    for (a, b) in line.iter().zip(line.iter().skip(1)) {
        let (a, b) = (*a, *b);
        let r = b - a;
        let d2 = r.dot(r);
        if d2 <= 0.0 {
            continue;
        }
        // Where the segment meets the rings: each crossing, and each ring corner on it.
        grid.near(a, b, &mut near);
        let mut ts = vec![0.0, 1.0];
        for &i in &near {
            let Some((p, q)) = edges.get(i) else { continue };
            let s = *q - *p;
            let turn = r.x * s.y - r.y * s.x;
            if turn.abs() > 1e-12 * d2.sqrt() * p.dist(*q) {
                let ap = *p - a;
                let t = (ap.x * s.y - ap.y * s.x) / turn;
                let u = (ap.x * r.y - ap.y * r.x) / turn;
                if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                    ts.push(t);
                }
            }
            for c in [*p, *q] {
                let t = ((c - a).dot(r) / d2).clamp(0.0, 1.0);
                if (a + r * t).dist(c) <= tol {
                    ts.push(t);
                }
            }
        }
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|x, y| (*x - *y).abs() * d2.sqrt() <= 1e-9);
        for (t0, t1) in ts.iter().zip(ts.iter().skip(1)) {
            let (from, to) = (a + r * *t0, a + r * *t1);
            let m = a + r * ((t0 + t1) / 2.0);
            let on = near
                .iter()
                .filter_map(|i| edges.get(*i))
                .any(|(p, q)| seg_dist(m, *p, *q) <= tol);
            if on {
                if piece.len() >= 2 {
                    out.push(std::mem::take(&mut piece));
                }
                piece.clear();
                continue;
            }
            if piece.last().is_none_or(|l| l.dist(from) > 1e-9) {
                if piece.len() >= 2 {
                    out.push(std::mem::take(&mut piece));
                }
                piece = vec![from];
            }
            piece.push(to);
        }
    }
    if piece.len() >= 2 {
        out.push(piece);
    }
    out
}

/// [`off_rings`] for a path: the pieces of it that lie on none of `rings`, each an open path. A
/// closed path nothing is taken from stays as it is, closed; one that is split has its pieces
/// either side of its start joined into one, so it is cut without a lift there.
pub fn path_off_rings(path: &Path, rings: &[Vec<Vec2>], tol: f64) -> Vec<Path> {
    let mut points = path.points.clone();
    if path.closed {
        points.extend(points.first().copied());
    }
    let mut pieces = off_rings(&points, rings, tol);
    let same =
        |p: Option<&Vec2>, q: Option<&Vec2>| p.zip(q).is_some_and(|(p, q)| p.dist(*q) <= 1e-9);
    let starts = pieces
        .first()
        .is_some_and(|p| same(p.first(), points.first()));
    let ends = pieces.last().is_some_and(|p| same(p.last(), points.last()));
    if path.closed && starts && ends {
        if pieces.len() == 1 {
            return vec![path.clone()];
        }
        if pieces.len() >= 2 {
            let first = pieces.remove(0);
            if let Some(last) = pieces.last_mut() {
                last.extend(first.into_iter().skip(1));
            }
        }
    }
    pieces
        .into_iter()
        .map(|points| Path {
            points,
            closed: false,
        })
        .collect()
}

/// How long the parts of `line` within `tol` of any of `rings` are, mm: [`off_rings`]' complement.
pub fn length_on_rings(line: &[Vec2], rings: &[Vec<Vec2>], tol: f64) -> f64 {
    let long = |pts: &[Vec2]| {
        pts.iter()
            .zip(pts.iter().skip(1))
            .map(|(a, b)| a.dist(*b))
            .sum::<f64>()
    };
    let off: f64 = off_rings(line, rings, tol).iter().map(|p| long(p)).sum();
    (long(line) - off).max(0.0)
}

/// Whether `line` lies within `ring`, a closed loop, its first point not repeated: each of its
/// points inside it or within `tol` of its edge.
pub fn within_ring(line: &[Vec2], ring: &[Vec2], tol: f64) -> bool {
    let bounds = |pts: &[Vec2]| {
        pts.iter().fold(
            (
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ),
            |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)),
        )
    };
    let (a, b) = (bounds(line), bounds(ring));
    if a.0 < b.0 - tol || a.1 < b.1 - tol || a.2 > b.2 + tol || a.3 > b.3 + tol {
        return false;
    }
    let edge = Ring::new(ring.to_vec());
    line.iter().all(|p| {
        edge.contains(*p)
            || ring
                .iter()
                .zip(ring.iter().cycle().skip(1))
                .any(|(q, r)| seg_dist(*p, *q, *r) <= tol)
    })
}

/// The ring edges, sorted into square cells, so a segment is tested only against the edges near it.
struct EdgeGrid {
    cell: f64,
    cells: std::collections::HashMap<(i64, i64), Vec<usize>>,
    /// The edges too large to sort into cells, tested against every segment.
    wide: Vec<usize>,
    /// How many edges there are.
    count: usize,
    tol: f64,
}

impl EdgeGrid {
    /// The cells are about as wide as an edge is long on average, and no narrower than `tol`.
    fn new(edges: &[(Vec2, Vec2)], tol: f64) -> Self {
        let total: f64 = edges.iter().map(|(p, q)| p.dist(*q)).sum();
        let mean = if edges.is_empty() {
            1.0
        } else {
            total / edges.len() as f64
        };
        let cell = mean.max(tol * 4.0).max(1e-6);
        let mut grid = EdgeGrid {
            cell,
            cells: std::collections::HashMap::new(),
            wide: Vec::new(),
            count: edges.len(),
            tol,
        };
        for (i, (p, q)) in edges.iter().enumerate() {
            match grid.keys(*p, *q) {
                Some(keys) => {
                    for key in keys {
                        grid.cells.entry(key).or_default().push(i);
                    }
                }
                None => grid.wide.push(i),
            }
        }
        grid
    }

    /// The cells the box round `p`–`q`, widened by the tolerance, covers; `None` for a box too
    /// large or not finite to sort, which [`EdgeGrid::near`] answers with every edge.
    fn keys(&self, p: Vec2, q: Vec2) -> Option<Vec<(i64, i64)>> {
        let at = |v: f64| (v / self.cell).floor();
        let (x0, x1) = (at(p.x.min(q.x) - self.tol), at(p.x.max(q.x) + self.tol));
        let (y0, y1) = (at(p.y.min(q.y) - self.tol), at(p.y.max(q.y) + self.tol));
        if !(x0.is_finite() && x1.is_finite() && y0.is_finite() && y1.is_finite())
            || (x1 - x0 + 1.0) * (y1 - y0 + 1.0) > 1e6
        {
            return None;
        }
        let mut out = Vec::new();
        for x in x0 as i64..=x1 as i64 {
            for y in y0 as i64..=y1 as i64 {
                out.push((x, y));
            }
        }
        Some(out)
    }

    /// The edges in the cells round `a`–`b`, each once, into `out`.
    fn near(&self, a: Vec2, b: Vec2, out: &mut Vec<usize>) {
        out.clear();
        match self.keys(a, b) {
            Some(keys) => {
                for key in keys {
                    if let Some(found) = self.cells.get(&key) {
                        out.extend(found);
                    }
                }
                out.extend(&self.wide);
            }
            None => out.extend(0..self.count),
        }
        out.sort_unstable();
        out.dedup();
    }
}

/// How far `m` is from the segment `p`–`q`.
fn seg_dist(m: Vec2, p: Vec2, q: Vec2) -> f64 {
    let s = q - p;
    let l2 = s.dot(s);
    let t = if l2 > 0.0 {
        ((m - p).dot(s) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p + s * t).dist(m)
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
    use cad_geom::det;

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
    fn a_line_across_a_square_keeps_only_its_ends() {
        let square = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        let line = [Vec2::new(-5.0, 5.0), Vec2::new(25.0, 5.0)];
        // The square alone: the line crosses it, and all of it lies off the square's sides.
        let found = off_rings(&line, std::slice::from_ref(&square), 0.01);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].first().unwrap().dist(line[0]) < 1e-9
                && found[0].last().unwrap().dist(line[1]) < 1e-9
        );
        // The two halves the line splits it into: the middle lies on their sides, its ends don't.
        let half = |y0: f64, y1: f64| {
            vec![
                Vec2::new(0.0, y0),
                Vec2::new(20.0, y0),
                Vec2::new(20.0, y1),
                Vec2::new(0.0, y1),
            ]
        };
        let found = off_rings(&line, &[half(0.0, 5.0), half(5.0, 10.0)], 0.01);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            found[0][0].dist(Vec2::new(-5.0, 5.0)) < 1e-9
                && found[0][1].dist(Vec2::new(0.0, 5.0)) < 1e-9
        );
        assert!(
            found[1][0].dist(Vec2::new(20.0, 5.0)) < 1e-9
                && found[1][1].dist(Vec2::new(25.0, 5.0)) < 1e-9
        );
        // A line along a side and past its corner keeps only the part past it.
        let along = [Vec2::new(5.0, 0.0), Vec2::new(30.0, 0.0)];
        let found = off_rings(&along, std::slice::from_ref(&square), 0.01);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0][0].dist(Vec2::new(20.0, 0.0)) < 1e-9
                && found[0][1].dist(Vec2::new(30.0, 0.0)) < 1e-9
        );
        // Through a corner, and a zero-length segment along the way.
        let corner = [
            Vec2::new(-5.0, -5.0),
            Vec2::new(-5.0, -5.0),
            Vec2::new(5.0, 5.0),
        ];
        let found = off_rings(&corner, std::slice::from_ref(&square), 0.01);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].last().unwrap().dist(Vec2::new(5.0, 5.0)) < 1e-9);
        // An arc flattened its own way, along a circle flattened another: it lies on it.
        let circle: Vec<Vec2> = (0..360)
            .map(|i| {
                Vec2::new(
                    10.0 * det::cos(f64::from(i) * 0.0174533),
                    10.0 * det::sin(f64::from(i) * 0.0174533),
                )
            })
            .collect();
        let arc: Vec<Vec2> = (0..=45)
            .map(|i| {
                Vec2::new(
                    10.0 * det::cos(f64::from(i) * 0.0349066),
                    10.0 * det::sin(f64::from(i) * 0.0349066),
                )
            })
            .collect();
        assert!(off_rings(&arc, &[circle], 0.15).is_empty());
        // A side itself, and a line with no rings at all.
        assert!(off_rings(&square[..2], std::slice::from_ref(&square), 0.01).is_empty());
        assert_eq!(off_rings(&line, &[], 0.01), vec![line.to_vec()]);
    }

    #[test]
    fn a_closed_path_split_at_its_start_is_cut_in_one_piece() {
        let square = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        let away = Path {
            points: square.iter().map(|p| Vec2::new(p.x + 50.0, p.y)).collect(),
            closed: true,
        };
        assert_eq!(
            path_off_rings(&away, std::slice::from_ref(&square), 0.01),
            vec![away.clone()]
        );
        // A square sharing the middle of its left side with a bar: one open piece, from the
        // shared part's lower end through the start at (0, 0) and round to its upper end.
        let bar = vec![
            Vec2::new(-5.0, 3.0),
            Vec2::new(0.0, 3.0),
            Vec2::new(0.0, 7.0),
            Vec2::new(-5.0, 7.0),
        ];
        let square_path = Path {
            points: square.clone(),
            closed: true,
        };
        let found = path_off_rings(&square_path, &[bar], 0.01);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(!found[0].closed);
        assert!(found[0].points.first().unwrap().dist(Vec2::new(0.0, 3.0)) < 1e-9);
        assert!(found[0].points.last().unwrap().dist(Vec2::new(0.0, 7.0)) < 1e-9);
    }

    #[test]
    fn the_length_on_rings_is_what_off_rings_leaves() {
        let square = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        let along = [Vec2::new(5.0, 0.0), Vec2::new(30.0, 0.0)];
        assert!((length_on_rings(&along, std::slice::from_ref(&square), 0.01) - 15.0).abs() < 1e-9);
        let across = [Vec2::new(-5.0, 5.0), Vec2::new(25.0, 5.0)];
        assert!(length_on_rings(&across, &[square], 0.01).abs() < 1e-9);
    }

    #[test]
    fn a_line_within_a_ring_may_run_along_it() {
        let square = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        let half = [
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 5.0),
            Vec2::new(0.0, 5.0),
            Vec2::new(0.0, 0.0),
        ];
        assert!(within_ring(&half, &square, 0.01));
        let past = [Vec2::new(5.0, 5.0), Vec2::new(25.0, 5.0)];
        assert!(!within_ring(&past, &square, 0.01));
        let beside = [
            Vec2::new(20.0, 0.0),
            Vec2::new(30.0, 0.0),
            Vec2::new(30.0, 10.0),
        ];
        assert!(!within_ring(&beside, &square, 0.01));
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
