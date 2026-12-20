//! Which shape is cut next, where a toolpath has several. No upstream counterpart: Carvepath cut
//! its shapes as they were picked (and its holes nearest first), which stays the answer for a
//! toolpath saved before there was a choice.

use cad_geom::vec_geom::Vec2Geom;
use cad_values::Vec2;

use super::curve::Path;
use super::region::Region;

/// The order a toolpath's shapes are cut in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CutOrder {
    /// As they were picked.
    #[default]
    AsSelected,
    /// Each next shape the nearest one left, for the least travel between them.
    Optimized,
    /// From the left to the right, by each shape's left edge.
    LeftToRight,
    /// From the bottom to the top, by each shape's bottom edge.
    BottomToTop,
    /// Row by row from the bottom, the rows run in turn to the right and to the left.
    Grid,
}

/// One shape as the order sees it: its box, and where the tool starts and ends on it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stop {
    /// The box's lowest corner.
    pub lo: Vec2,
    /// The box's highest corner.
    pub hi: Vec2,
    /// Where the tool comes to it.
    pub start: Vec2,
    /// Where the tool leaves it.
    pub end: Vec2,
}

impl Stop {
    /// The box of `points`, the tool coming to its middle and leaving from there. `None` for no
    /// points.
    pub fn around<'a>(points: impl IntoIterator<Item = &'a Vec2>) -> Option<Stop> {
        let mut points = points.into_iter();
        let first = *points.next()?;
        let (mut lo, mut hi) = (first, first);
        for q in points {
            lo = Vec2::new(lo.x.min(q.x), lo.y.min(q.y));
            hi = Vec2::new(hi.x.max(q.x), hi.y.max(q.y));
        }
        let mid = Vec2::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
        Some(Stop {
            lo,
            hi,
            start: mid,
            end: mid,
        })
    }

    /// Whether its box lies in `other`'s.
    pub(crate) fn within(&self, other: &Stop) -> bool {
        self.lo.x >= other.lo.x
            && self.lo.y >= other.lo.y
            && self.hi.x <= other.hi.x
            && self.hi.y <= other.hi.y
    }

    /// The same shape, entered and left at these points.
    #[must_use]
    pub fn through(self, start: Vec2, end: Vec2) -> Stop {
        Stop { start, end, ..self }
    }
}

/// The places of `stops` in the order `order` cuts them. `first` says which must come before
/// which: `first(a, b)` is true when `a` has to be cut before `b` (an inner shape before the one
/// round it); a pair that each wants the other first is left as it falls.
pub fn cutting_order(
    stops: &[Stop],
    order: CutOrder,
    first: impl Fn(usize, usize) -> bool,
) -> Vec<usize> {
    cutting_order_by(stops, order, first, |i, at| {
        stops.get(i).map_or((at, at), |s| (s.start, s.end))
    })
}

/// [`cutting_order`] where the tool comes to a shape, and leaves it, at places that follow from
/// where it is: `go` gives both for a shape, the tool coming from a point.
pub(crate) fn cutting_order_by(
    stops: &[Stop],
    order: CutOrder,
    first: impl Fn(usize, usize) -> bool,
    go: impl Fn(usize, Vec2) -> (Vec2, Vec2),
) -> Vec<usize> {
    let n = stops.len();
    let mut rank: Vec<usize> = (0..n).collect();
    let key = |i: usize, f: fn(&Stop) -> (f64, f64)| stops.get(i).map_or((0.0, 0.0), f);
    let by = |a: (f64, f64), b: (f64, f64)| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1));
    match order {
        CutOrder::AsSelected | CutOrder::Optimized => {}
        CutOrder::LeftToRight => {
            rank.sort_by(|&a, &b| by(key(a, |s| (s.lo.x, s.lo.y)), key(b, |s| (s.lo.x, s.lo.y))));
        }
        CutOrder::BottomToTop => {
            rank.sort_by(|&a, &b| by(key(a, |s| (s.lo.y, s.lo.x)), key(b, |s| (s.lo.y, s.lo.x))));
        }
        CutOrder::Grid => {
            let rows = rows(stops);
            rank.sort_by(|&a, &b| {
                let (ra, rb) = (
                    rows.get(a).copied().unwrap_or(0),
                    rows.get(b).copied().unwrap_or(0),
                );
                let mid = |i: usize| key(i, |s| ((s.lo.x + s.hi.x) / 2.0, s.lo.y)).0;
                let across = mid(a).total_cmp(&mid(b));
                ra.cmp(&rb).then(if ra % 2 == 0 {
                    across
                } else {
                    across.reverse()
                })
            });
        }
    }
    // What still has to be cut before each one.
    let mut before: Vec<Vec<usize>> = (0..n)
        .map(|b| {
            (0..n)
                .filter(|&a| a != b && first(a, b) && !first(b, a))
                .collect()
        })
        .collect();
    let mut out = Vec::with_capacity(n);
    let mut at = Vec2::ZERO;
    while !rank.is_empty() {
        let ready = |i: usize| before.get(i).is_none_or(Vec::is_empty);
        let next = if order == CutOrder::Optimized {
            rank.iter()
                .enumerate()
                .filter(|(_, &i)| ready(i))
                .map(|(k, &i)| (k, at.dist(go(i, at).0)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(k, _)| k)
        } else {
            rank.iter().position(|&i| ready(i))
        };
        // Shapes that all wait on each other cannot be put right: the first left goes next.
        let i = rank.remove(next.unwrap_or(0));
        at = go(i, at).1;
        for waits in &mut before {
            waits.retain(|&a| a != i);
        }
        out.push(i);
    }
    out
}

/// Each stop's row for [`CutOrder::Grid`]: from the bottom, a new row where a shape's bottom is
/// above the middle of the row's first one.
fn rows(stops: &[Stop]) -> Vec<usize> {
    let mut up: Vec<usize> = (0..stops.len()).collect();
    let low = |i: usize| stops.get(i).map_or(0.0, |s| s.lo.y);
    up.sort_by(|&a, &b| low(a).total_cmp(&low(b)));
    let mut out = vec![0; stops.len()];
    let (mut row, mut limit) = (0, None);
    for i in up {
        let Some(s) = stops.get(i) else { continue };
        let middle = (s.lo.y + s.hi.y) / 2.0;
        match limit {
            Some(l) if s.lo.y > l => {
                row += 1;
                limit = Some(middle);
            }
            None => limit = Some(middle),
            _ => {}
        }
        if let Some(r) = out.get_mut(i) {
            *r = row;
        }
    }
    out
}

/// The order areas are cut in, one inside a hole of another before it.
pub(crate) fn region_order(regions: &[Region], order: CutOrder) -> Vec<usize> {
    let stops: Vec<Stop> = regions
        .iter()
        .map(|r| Stop::around(r.outer.iter()).unwrap_or_default())
        .collect();
    let inside = |a: usize, b: usize| {
        let (Some(sa), Some(sb)) = (stops.get(a), stops.get(b)) else {
            return false;
        };
        let (Some(ra), Some(rb)) = (regions.get(a), regions.get(b)) else {
            return false;
        };
        sa.within(sb) && ra.outer.first().is_some_and(|&q| rb.outer.contains(q))
    };
    cutting_order(&stops, order, inside)
}

fn put<T: Clone>(all: &[T], order: Vec<usize>) -> Vec<T> {
    order
        .into_iter()
        .filter_map(|i| all.get(i).cloned())
        .collect()
}

/// Areas in the order they are cut.
pub fn order_regions(regions: &[Region], order: CutOrder) -> Vec<Region> {
    put(regions, region_order(regions, order))
}

/// Lines in the order they are cut, each from its start to its end.
pub fn order_paths(paths: &[Path], order: CutOrder) -> Vec<Path> {
    let stops: Vec<Stop> = paths
        .iter()
        .map(|p| {
            let s = Stop::around(&p.points).unwrap_or_default();
            match (p.points.first(), p.points.last()) {
                (Some(&a), Some(&b)) => s.through(a, if p.closed { a } else { b }),
                _ => s,
            }
        })
        .collect();
    put(paths, cutting_order(&stops, order, |_, _| false))
}

/// Circles, as (centre, radius), in the order they are cut.
pub fn order_circles(circles: &[(Vec2, f64)], order: CutOrder) -> Vec<(Vec2, f64)> {
    let stops: Vec<Stop> = circles
        .iter()
        .map(|(c, r)| Stop {
            lo: Vec2::new(c.x - r, c.y - r),
            hi: Vec2::new(c.x + r, c.y + r),
            start: *c,
            end: *c,
        })
        .collect();
    put(circles, cutting_order(&stops, order, |_, _| false))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// A 10 mm square with its lowest corner at (x, y).
    fn square(x: f64, y: f64) -> Stop {
        Stop::around(&[Vec2::new(x, y), Vec2::new(x + 10.0, y + 10.0)]).unwrap()
    }

    #[test]
    fn each_order_puts_the_shapes_as_it_says() {
        // Two rows of two, picked out of order: 0 top right, 1 bottom left, 2 top left, 3 bottom
        // right.
        let stops = [
            square(20.0, 20.0),
            square(0.0, 0.0),
            square(0.0, 20.0),
            square(20.0, 0.0),
        ];
        let go = |o| cutting_order(&stops, o, |_, _| false);
        assert_eq!(go(CutOrder::AsSelected), vec![0, 1, 2, 3]);
        assert_eq!(go(CutOrder::LeftToRight), vec![1, 2, 3, 0]);
        assert_eq!(go(CutOrder::BottomToTop), vec![1, 3, 2, 0]);
        // The second row runs back.
        assert_eq!(go(CutOrder::Grid), vec![1, 3, 0, 2]);
        let near = go(CutOrder::Optimized);
        assert_eq!(near.first(), Some(&1), "nearest the corner it starts from");
    }

    #[test]
    fn an_inner_shape_is_cut_before_the_one_round_it() {
        // 0 is round 1, which is round 2.
        let stops = [square(0.0, 0.0), square(1.0, 1.0), square(2.0, 2.0)];
        for order in [
            CutOrder::AsSelected,
            CutOrder::Optimized,
            CutOrder::LeftToRight,
            CutOrder::BottomToTop,
            CutOrder::Grid,
        ] {
            assert_eq!(
                cutting_order(&stops, order, |a, b| a > b),
                vec![2, 1, 0],
                "{order:?}"
            );
        }
        // Two that each want the other first still both get cut.
        assert_eq!(
            cutting_order(&stops[..2], CutOrder::AsSelected, |_, _| true).len(),
            2
        );
    }
}
