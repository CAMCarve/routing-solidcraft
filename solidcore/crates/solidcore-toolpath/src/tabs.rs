//! Holding tabs on a cut: where they go on a closed loop, and how the cut is held up at them,
//! flat or ramped.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`TabShape`, `tab_slope`,
//! `apply_tabs`, `apply_ramped_tabs`, `STRAIGHT_TOL`, `straight_stretches`, `tab_centres`,
//! `ring_length`, `point_at`, `nearest_along`, `tab_intervals`).
//!
//! | Rust                  | Upstream              |
//! |-----------------------|-----------------------|
//! | [`TabShape`]          | `TabShape`            |
//! | [`tab_slope`]         | `tab_slope`           |
//! | [`ring_length`]       | `ring_length`         |
//! | [`tab_centres`]       | `tab_centres`         |
//! | [`tab_intervals`]     | `tab_intervals`       |
//! | [`apply_tabs`]        | `apply_tabs`          |
//! | [`apply_ramped_tabs`] | `apply_ramped_tabs`   |
//!
//! Deviations: upstream's `[f64; 2]`/`[f64; 3]` points are [`Vec2`]/[`Vec3`]s, and its `len2` is
//! [`Vec2Geom::dist`] (the pinned `det::hypot`, the same bits). [`tab_slope`] takes the two feeds
//! as arguments: upstream's `Tool` is the feature crate's parameter type (P2.1) and this crate
//! models no tools. [`TabShape`] carries no serde derive until the parameter types do (P2.1):
//! this crate depends on no serializer. Segments of non-finite length are skipped, and a pass
//! segment's lap count is capped (`MAX_LAPS`), where upstream's `as i64 + 1` overflowed to a
//! panic on a non-finite path length and looped without bound on a finite one (as `curve.rs`
//! caps its chord count). The formulas, the tolerances
//! (`STRAIGHT_TOL`, the 1e-9 point deduplication, the 1e-12 cut spacing) and the tie-breaking (a
//! last of equal turns wins `max_by`, a first of equal distances wins `min_by` — Rust's iterator
//! rules, as upstream's calls have) are upstream's otherwise.

use cad_geom::det;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};

/// The shape of a tab along the cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabShape {
    /// The tool stops, lifts straight up, crosses the tab and plunges again.
    #[default]
    Flat,
    /// The tool ramps up onto the tab and down the far side without stopping.
    Ramped,
}

/// The slope of a ramped tab's sides (rise over run): the steepest at which the tool, at its
/// feed rate, goes down no faster than its plunge rate, and never steeper than 45°. Upstream's
/// `tab_slope` took the `Tool`; its two feeds arrive as arguments (see the module deviations).
pub fn tab_slope(plunge_feed: f64, feed: f64) -> f64 {
    let r = (plunge_feed / feed).clamp(0.01, 1.0);
    det::tan(det::asin(r).min(std::f64::consts::FRAC_PI_4))
}

/// The perimeter of a closed ring: the sum of its edges, the last with the first. An empty ring
/// has no perimeter; a lone point none either.
pub fn ring_length(ring: &[Vec2]) -> f64 {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(a, b)| a.dist(*b))
        .sum()
}

/// The point `s` along a closed ring from its first point. Past the ring's end it wraps; a point
/// no edge holds (an empty ring, or `s` past every edge) is the ring's first point.
pub(crate) fn point_at(ring: &[Vec2], s: f64) -> Vec2 {
    let mut left = s;
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let l = a.dist(*b);
        if left <= l && l > 0.0 {
            let t = left / l;
            return Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        }
        left -= l;
    }
    ring.first().copied().unwrap_or_default()
}

/// Where on `ring` (arc length from its first point) the point nearest `q` lies, and how far
/// from it.
fn nearest_along(ring: &[Vec2], q: Vec2) -> (f64, f64) {
    let (mut best, mut at, mut s) = (f64::MAX, 0.0, 0.0);
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let l = a.dist(*b);
        let t = if l > 0.0 {
            (((q.x - a.x) * (b.x - a.x) + (q.y - a.y) * (b.y - a.y)) / (l * l)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let foot = Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        let dist = q.dist(foot);
        if dist < best {
            (best, at) = (dist, s + l * t);
        }
        s += l;
    }
    (at, best)
}

/// Within this of a straight line, a stretch of a loop counts as straight, mm. Sketch lines stay
/// exactly straight; an arc's first sample is further off than this even on a 25 mm radius
/// (0.15 mm steps put it 0.00045 mm off), so a tab doesn't creep onto it.
const STRAIGHT_TOL: f64 = 1e-4;

/// The straight stretches of a closed ring, as arc-length intervals from its first point (the
/// end may pass the perimeter when a stretch runs over the first point).
fn straight_stretches(ring: &[Vec2]) -> Vec<(f64, f64)> {
    let n = ring.len();
    if n < 3 {
        return Vec::new();
    }
    let at = |i: usize| ring.get(i % n).copied().unwrap_or_default();
    let mut cum = vec![0.0; n + 1];
    let mut prev = 0.0;
    for (c, (a, b)) in cum
        .iter_mut()
        .skip(1)
        .zip(ring.iter().zip(ring.iter().cycle().skip(1)))
    {
        prev += a.dist(*b);
        *c = prev;
    }
    // Start at the sharpest turn, so that no straight stretch is split by the starting point.
    let turn = |i: usize| {
        let (a, b, c) = (at(i + n - 1), at(i), at(i + 1));
        let (u, v) = (
            Vec2::new(b.x - a.x, b.y - a.y),
            Vec2::new(c.x - b.x, c.y - b.y),
        );
        det::atan2(u.cross(v), u.dot(v)).abs()
    };
    let start = (0..n)
        .max_by(|&a, &b| turn(a).total_cmp(&turn(b)))
        .unwrap_or(0);
    // Arc length of the k-th point from `start`, measured from ring[0].
    let s_of = |k: usize| {
        let i = start + k;
        if i <= n {
            cum.get(i).copied().unwrap_or(0.0)
        } else {
            cum.get(n).copied().unwrap_or(0.0) + cum.get(i - n).copied().unwrap_or(0.0)
        }
    };
    let off_line = |a: Vec2, b: Vec2, q: Vec2| {
        let l = a.dist(b);
        if l == 0.0 {
            a.dist(q)
        } else {
            ((b.x - a.x) * (q.y - a.y) - (b.y - a.y) * (q.x - a.x)).abs() / l
        }
    };
    let mut out = Vec::new();
    let mut k0 = 0;
    while k0 < n {
        // Grow the stretch from point k0 while every point between stays on the line.
        let mut k1 = k0 + 1;
        while k1 < n
            && (k0 + 1..=k1).all(|k| {
                off_line(at(start + k0), at(start + k1 + 1), at(start + k)) <= STRAIGHT_TOL
            })
        {
            k1 += 1;
        }
        out.push((s_of(k0), s_of(k1)));
        k0 = k1;
    }
    out
}

/// Where `n` tabs go on a closed ring: evenly spaced, and with `avoid_corners` each moved onto
/// the nearest straight stretch that holds its whole `span`. A tab moves at most half the room
/// its neighbours leave it, so tabs never meet; one with no such stretch in reach stays put.
pub fn tab_centres(ring: &[Vec2], n: usize, span: f64, avoid_corners: bool) -> Vec<Vec2> {
    let perimeter = ring_length(ring);
    if n == 0 || perimeter <= 0.0 {
        return Vec::new();
    }
    let even = (0..n).map(|k| perimeter * (k as f64 + 0.5) / n as f64);
    if !avoid_corners {
        return even.map(|s| point_at(ring, s)).collect();
    }
    let room: Vec<(f64, f64)> = straight_stretches(ring)
        .into_iter()
        .filter(|&(a, b)| b - a >= span)
        .map(|(a, b)| (a + span / 2.0, b - span / 2.0))
        .collect();
    let reach = ((perimeter / n as f64 - span) / 2.0).max(0.0);
    even.map(|s| {
        let moved = room
            .iter()
            .flat_map(|&(a, b)| [-perimeter, 0.0, perimeter].map(|k| s.clamp(a + k, b + k)))
            .min_by(|x, y| (x - s).abs().total_cmp(&(y - s).abs()))
            .filter(|c| (c - s).abs() <= reach + 1e-9);
        point_at(ring, moved.unwrap_or(s).rem_euclid(perimeter))
    })
    .collect()
}

/// The stretches of `ring` (arc length) lifted for the tabs centred at `centres`, `lift` long:
/// those of the centres within `within` of the ring.
pub fn tab_intervals(ring: &[Vec2], centres: &[Vec2], within: f64, lift: f64) -> Vec<(f64, f64)> {
    centres
        .iter()
        .map(|&c| nearest_along(ring, c))
        .filter(|&(_, dist)| dist <= within)
        .map(|(at, _)| (at - lift / 2.0, at + lift / 2.0))
        .collect()
}

/// The points of an open line as a ring that runs out along it and back: what the ring functions
/// measure on it, measured from its start, lies on the way out.
fn there_and_back(line: &[Vec2]) -> Vec<Vec2> {
    let back = line.iter().rev().skip(1).take(line.len().saturating_sub(2));
    line.iter().chain(back).copied().collect()
}

/// [`tab_centres`] on an open line from its start to its end.
pub(crate) fn open_tab_centres(
    line: &[Vec2],
    n: usize,
    span: f64,
    avoid_corners: bool,
) -> Vec<Vec2> {
    let ring = there_and_back(line);
    let long = ring_length(&ring) / 2.0;
    if n == 0 || long <= 0.0 {
        return Vec::new();
    }
    let reach = ((long / n as f64 - span) / 2.0).max(0.0);
    // The straight stretches on the way out, each with room for a whole tab.
    let room: Vec<(f64, f64)> = if avoid_corners {
        straight_stretches(&ring)
            .into_iter()
            .map(|(a, b)| (a.max(0.0), b.min(long)))
            .filter(|&(a, b)| b - a >= span)
            .map(|(a, b)| (a + span / 2.0, b - span / 2.0))
            .collect()
    } else {
        Vec::new()
    };
    (0..n)
        .map(|k| {
            let s = long * (k as f64 + 0.5) / n as f64;
            let moved = room
                .iter()
                .map(|&(a, b)| s.clamp(a, b))
                .min_by(|x, y| (x - s).abs().total_cmp(&(y - s).abs()))
                .filter(|c| (c - s).abs() <= reach + 1e-9);
            point_at(&ring, moved.unwrap_or(s))
        })
        .collect()
}

/// [`tab_intervals`] on an open line from its start.
pub(crate) fn open_tab_intervals(
    line: &[Vec2],
    centres: &[Vec2],
    within: f64,
    lift: f64,
) -> Vec<(f64, f64)> {
    let ring = there_and_back(line);
    let long = ring_length(&ring) / 2.0;
    centres
        .iter()
        .map(|&c| nearest_along(&ring, c))
        .filter(|&(_, dist)| dist <= within)
        .map(|(at, _)| if at > long { 2.0 * long - at } else { at })
        .map(|at| ((at - lift / 2.0).max(0.0), (at + lift / 2.0).min(long)))
        .collect()
}

/// The most laps one pass segment may run around the ring: a real pass runs a lap or two, and
/// the cap bounds the interval-edge search where a too-small perimeter would otherwise turn
/// upstream's `as i64 + 1` into an overflow panic and a loop without bound (as `curve.rs`'s
/// `MAX_CHORDS` caps the chord count). Segments of non-finite length are skipped before this:
/// a NaN pass point would otherwise run the cap for every later segment.
const MAX_LAPS: i64 = 1 << 16;

/// Holding tabs on a closed-loop pass: within each interval of arc length (measured along the
/// ring from its first point, modulo the perimeter) the cut is held up at `tab_top`. Pass points
/// must follow the ring from ring[0].
pub fn apply_tabs(
    pass: &[Vec3],
    perimeter: f64,
    intervals: &[(f64, f64)],
    tab_top: f64,
) -> Vec<Vec3> {
    if intervals.is_empty() || pass.len() < 2 || perimeter <= 0.0 {
        return pass.to_vec();
    }
    let in_tab = |s: f64| {
        let m = s.rem_euclid(perimeter);
        intervals.iter().any(|&(a, b)| {
            [m - perimeter, m, m + perimeter]
                .iter()
                .any(|&m| m > a && m < b)
        })
    };
    let mut out: Vec<Vec3> = Vec::new();
    let mut s = 0.0;
    for w in pass.windows(2) {
        let (Some(&p0), Some(&p1)) = (w.first(), w.get(1)) else {
            continue;
        };
        let l = Vec2::new(p0.x, p0.y).dist(Vec2::new(p1.x, p1.y));
        // Skip a segment of non-finite length (a NaN pass point) without advancing the arc
        // length: its lerp points would be NaN, and the lap searches below would run their
        // capped MAX_LAPS laps for every later segment.
        if !l.is_finite() {
            continue;
        }
        // Interval edges crossed on this segment.
        let mut cuts = vec![0.0, 1.0];
        if l > 0.0 {
            let laps = (((s + l) / perimeter).floor().min(MAX_LAPS as f64)) as i64 + 1;
            // From the lap before: a tab may run past the ring's end, onto its start.
            for k in -1..=laps {
                for &(a, b) in intervals {
                    for e in [a, b] {
                        let se = e + k as f64 * perimeter;
                        if se > s && se < s + l {
                            cuts.push((se - s) / l);
                        }
                    }
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        for c in cuts.windows(2) {
            let (Some(&t0), Some(&t1)) = (c.first(), c.get(1)) else {
                continue;
            };
            if t1 - t0 < 1e-12 {
                continue;
            }
            let lerp = |t: f64| {
                Vec3::new(
                    p0.x + (p1.x - p0.x) * t,
                    p0.y + (p1.y - p0.y) * t,
                    p0.z + (p1.z - p0.z) * t,
                )
            };
            let (mut q0, mut q1) = (lerp(t0), lerp(t1));
            if in_tab(s + l * (t0 + t1) / 2.0) {
                q0.z = q0.z.max(tab_top);
                q1.z = q1.z.max(tab_top);
            }
            if out.last().is_none_or(|&last| {
                (last.x - q0.x).abs() > 1e-9
                    || (last.y - q0.y).abs() > 1e-9
                    || (last.z - q0.z).abs() > 1e-9
            }) {
                out.push(q0);
            }
            out.push(q1);
        }
        s += l;
    }
    out
}

/// Ramped tabs on a closed-loop pass: the cut is held up at `tab_top` within each interval (as
/// [`apply_tabs`]), and on either side rises to it at `slope`, so the tool never stops.
pub fn apply_ramped_tabs(
    pass: &[Vec3],
    perimeter: f64,
    intervals: &[(f64, f64)],
    tab_top: f64,
    slope: f64,
) -> Vec<Vec3> {
    if intervals.is_empty() || pass.len() < 2 || perimeter <= 0.0 || slope <= 0.0 {
        return pass.to_vec();
    }
    let deepest = pass.iter().map(|q| q.z).fold(f64::MAX, f64::min);
    // Beyond this far from a tab its ramp is below the whole pass.
    let reach = ((tab_top - deepest) / slope).max(0.0);
    let mut out: Vec<Vec3> = Vec::new();
    let mut s = 0.0;
    for w in pass.windows(2) {
        let (Some(&p0), Some(&p1)) = (w.first(), w.get(1)) else {
            continue;
        };
        let l = Vec2::new(p0.x, p0.y).dist(Vec2::new(p1.x, p1.y));
        // Skip a segment of non-finite length (a NaN pass point) without advancing the arc
        // length: its lerp points would be NaN, and the lap searches below would run their
        // capped MAX_LAPS laps for every later segment.
        if !l.is_finite() {
            continue;
        }
        // The tabs (as arc-length intervals on this lap or a neighbouring one) near this move.
        let laps = (((s + l) / perimeter).floor().min(MAX_LAPS as f64)) as i64 + 1;
        let mut near: Vec<(f64, f64)> = Vec::new();
        let mut cuts = vec![0.0, 1.0];
        for k in -1..=laps {
            for &(a, b) in intervals {
                let (a, b) = (a + k as f64 * perimeter, b + k as f64 * perimeter);
                if b + reach < s || a - reach > s + l {
                    continue;
                }
                near.push((a, b));
                if l > 0.0 {
                    cuts.extend(
                        [a - reach, a, b, b + reach]
                            .into_iter()
                            .filter(|&e| e > s && e < s + l)
                            .map(|e| (e - s) / l),
                    );
                }
            }
        }
        if near.is_empty() {
            for q in [p0, p1] {
                if out.last() != Some(&q) {
                    out.push(q);
                }
            }
            s += l;
            continue;
        }
        // The height along the move: the pass's, or a tab's where that is higher. Each is linear
        // between the cuts, so the highest bends only where two of them cross.
        let pass_z = |t: f64| p0.z + (p1.z - p0.z) * t;
        let tab_z = |(a, b): (f64, f64), t: f64| {
            let x = s + l * t;
            tab_top - slope * (a - x).max(x - b).max(0.0)
        };
        cuts.sort_by(f64::total_cmp);
        let mut ts = cuts.clone();
        for c in cuts.windows(2) {
            let (Some(&t0), Some(&t1)) = (c.first(), c.get(1)) else {
                continue;
            };
            if t1 - t0 < 1e-12 {
                continue;
            }
            let lines: Vec<(f64, f64)> = std::iter::once((pass_z(t0), pass_z(t1)))
                .chain(near.iter().map(|&iv| (tab_z(iv, t0), tab_z(iv, t1))))
                .collect();
            for (li, &line) in lines.iter().enumerate() {
                for other in lines.iter().skip(li + 1) {
                    let (d0, d1) = (line.0 - other.0, line.1 - other.1);
                    if d0 * d1 < 0.0 {
                        ts.push(t0 + (t1 - t0) * d0 / (d0 - d1));
                    }
                }
            }
        }
        ts.sort_by(f64::total_cmp);
        for t in ts {
            let z = near
                .iter()
                .map(|&iv| tab_z(iv, t))
                .fold(pass_z(t), f64::max);
            let q = Vec3::new(p0.x + (p1.x - p0.x) * t, p0.y + (p1.y - p0.y) * t, z);
            if out.last().is_none_or(|&last| {
                (last.x - q.x).abs() > 1e-9
                    || (last.y - q.y).abs() > 1e-9
                    || (last.z - q.z).abs() > 1e-9
            }) {
                out.push(q);
            }
        }
        s += l;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        apply_ramped_tabs, apply_tabs, ring_length, tab_centres, tab_intervals, tab_slope, TabShape,
    };
    use cad_geom::det;
    use cad_values::{Vec2, Vec3};

    fn v2(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }
    fn v3(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }
    fn ring(pts: &[[f64; 2]]) -> Vec<Vec2> {
        pts.iter().map(|&[x, y]| v2(x, y)).collect()
    }
    /// A 4x4 square ring, anticlockwise from (0, 0): perimeter 16.
    fn square() -> Vec<Vec2> {
        ring(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]])
    }
    /// The square's ring as a closed-loop pass at depth -1, starting and ending at ring[0].
    fn square_pass() -> Vec<Vec3> {
        let mut pts: Vec<Vec3> = square().iter().map(|&q| v3(q.x, q.y, -1.0)).collect();
        pts.push(v3(0.0, 0.0, -1.0));
        pts
    }

    #[test]
    fn ring_length_runs_the_whole_ring_including_the_closing_edge() {
        // Hand-checked: the 4x4 square's four edges sum to 16; the 3-4-5 triangle's to 12.
        assert_eq!(ring_length(&square()), 16.0);
        assert_eq!(
            ring_length(&ring(&[[0.0, 0.0], [3.0, 0.0], [0.0, 4.0]])),
            12.0
        );
        assert_eq!(ring_length(&[]), 0.0);
        assert_eq!(
            ring_length(&[v2(1.0, 2.0)]),
            0.0,
            "a lone point has no perimeter"
        );
    }

    #[test]
    fn tabs_sit_evenly_spaced_along_the_ring() {
        // Hand-checked: the 4x4 square's perimeter is 16, so four tabs sit at arc lengths
        // 2, 6, 10, 14 — the middle of each edge.
        let centres = tab_centres(&square(), 4, 2.0, false);
        assert_eq!(
            centres,
            vec![v2(2.0, 0.0), v2(4.0, 2.0), v2(2.0, 4.0), v2(0.0, 2.0)]
        );
        // No tabs on request, none on an empty ring.
        assert_eq!(tab_centres(&square(), 0, 2.0, false), Vec::<Vec2>::new());
        assert_eq!(tab_centres(&[], 4, 2.0, false), Vec::<Vec2>::new());
    }

    #[test]
    fn tabs_move_onto_the_straight_stretches_when_asked() {
        // The 10x4 rectangle (perimeter 28) with four tabs of span 2: evenly they sit at arc
        // lengths 3.5, 10.5, 17.5, 24.5 — two of them half a millimetre from a corner, where a
        // whole tab (1 mm each side) would cross it. Kept off the corners, each moves onto the
        // nearest straight stretch that holds it whole: 10.5 to 11 (the right edge), 24.5 to 25
        // (the left), the other two are already on one.
        let rect = ring(&[[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [0.0, 4.0]]);
        let even = tab_centres(&rect, 4, 2.0, false);
        assert_eq!(
            even,
            vec![v2(3.5, 0.0), v2(10.0, 0.5), v2(6.5, 4.0), v2(0.0, 3.5)]
        );
        let moved = tab_centres(&rect, 4, 2.0, true);
        assert_eq!(
            moved,
            vec![v2(3.5, 0.0), v2(10.0, 1.0), v2(6.5, 4.0), v2(0.0, 3.0)]
        );
        // Every moved tab holds its whole span on a straight stretch: at least span/2 from each
        // corner, and on one of the four sides.
        for &c in &moved {
            let on_a_side = ((c.x == 0.0 || c.x == 10.0) && (0.0..=4.0).contains(&c.y))
                || ((c.y == 0.0 || c.y == 4.0) && (0.0..=10.0).contains(&c.x));
            assert!(on_a_side, "tab {c:?} is off the rectangle");
        }
    }

    #[test]
    fn tabs_stay_put_where_the_ring_is_curved_all_round() {
        // A 360-sided circle of radius 25 (the oracle's `profile_tabs_stay_put_where_there_is_no_
        // straight_stretch` shape): no stretch of it is straight within 1e-4 mm, so avoiding
        // corners moves nothing and the tabs stay evenly spaced.
        let circle: Vec<Vec2> = (0..360)
            .map(|k| {
                let a = (f64::from(k)).to_radians();
                v2(25.0 * det::cos(a), 25.0 * det::sin(a))
            })
            .collect();
        let even = tab_centres(&circle, 4, 5.0, false);
        let avoided = tab_centres(&circle, 4, 5.0, true);
        assert_eq!(even.len(), 4);
        assert_eq!(even, avoided);
    }

    #[test]
    fn tab_intervals_lift_only_the_centres_on_the_ring() {
        // The 4x4 square: a centre on the bottom edge (arc length 2) and one on the right edge
        // (arc length 6) are within 1.5 of the ring; one far away is not.
        let centres = tab_intervals(
            &square(),
            &[v2(2.0, 0.0), v2(4.0, 2.0), v2(50.0, 50.0)],
            1.5,
            3.0,
        );
        assert_eq!(centres, vec![(0.5, 3.5), (4.5, 7.5)]);
    }

    #[test]
    fn tab_slope_caps_at_forty_five_and_at_the_plunge_ratio() {
        // A plunge no faster than the feed: the ratio 1 caps the slope at 45 degrees.
        assert!((tab_slope(100.0, 100.0) - 1.0).abs() < 1e-9);
        // Ratio 1/2: asin(1/2) = 30 degrees, tan = 1/sqrt(3).
        assert!((tab_slope(50.0, 100.0) - 0.577_350_269_189_625_7).abs() < 1e-12);
        // The ratio clamps into [0.01, 1]: a hundredth of the plunge rate behaves like exactly
        // one hundredth, and above the feed like exactly the feed.
        assert_eq!(tab_slope(1.0, 1000.0), tab_slope(1.0, 100.0));
        assert_eq!(tab_slope(100.0, 10.0), tab_slope(100.0, 100.0));
    }

    #[test]
    fn flat_tabs_hold_the_cut_up_across_their_whole_length() {
        // The square pass at depth -1 with one tab (arc length 2 to 6, held up at 0.5): the cut
        // steps up at s=2, runs at 0.5 across the tab, and steps back down at s=6. Hand-checked
        // along the four edges (the interval's edges fall at t=0.5 of the first and second).
        let pass = square_pass();
        let out = apply_tabs(&pass, 16.0, &[(2.0, 6.0)], 0.5);
        assert_eq!(
            out,
            vec![
                v3(0.0, 0.0, -1.0),
                v3(2.0, 0.0, -1.0),
                v3(2.0, 0.0, 0.5),
                v3(4.0, 0.0, 0.5),
                v3(4.0, 2.0, 0.5),
                v3(4.0, 2.0, -1.0),
                v3(4.0, 4.0, -1.0),
                v3(0.0, 4.0, -1.0),
                v3(0.0, 0.0, -1.0),
            ]
        );
        // No intervals, or a degenerate ring: the pass unchanged.
        assert_eq!(apply_tabs(&pass, 16.0, &[], 0.5), pass);
    }

    #[test]
    fn a_tab_over_the_start_is_held_on_both_sides_of_it() {
        // A 4 mm tab centred on the ring's first point, and one centred 1 mm before and 1 mm
        // after it, each given as it falls from the first point: past the end, or before 0.
        for (a, b) in [
            (-2.0, 2.0),
            (14.0, 18.0),
            (-1.0, 3.0),
            (15.0, 19.0),
            (-3.0, 1.0),
        ] {
            let out = apply_tabs(&square_pass(), 16.0, &[(a, b)], 0.5);
            let held: f64 = out
                .windows(2)
                .filter(|w| w[0].z == 0.5 && w[1].z == 0.5)
                .map(|w| det::hypot(w[1].x - w[0].x, w[1].y - w[0].y))
                .sum();
            assert!((held - 4.0).abs() < 1e-9, "{a} to {b}: {held} in {out:?}");
            let end = out.last().unwrap();
            assert_eq!((out[0].z, end.z), (0.5, 0.5), "{a} to {b}: {out:?}");
        }
    }

    #[test]
    fn ramped_tabs_ride_over_without_stopping() {
        // The same tab at slope 1/4: reach = (0.5 - (-1)) / 0.25 = 6, so each ramp starts 6 mm
        // before its tab. The pass begins (s=0) already 2 mm out from the tab's start, at
        // z = 0.5 - 0.25*2 = 0; it holds 0.5 across the tab (s=2..6), is back at the pass depth
        // by s=12, and at the closing point (s=16) the next lap's ramp — the same tab 16 mm on,
        // its reach starting at s=12 — has lifted it to z = 0 again: the tool rides over the
        // seam without stopping. Hand-checked segment by segment; the points fall where the
        // interval edges and the ramp lines meet.
        let pass = square_pass();
        let out = apply_ramped_tabs(&pass, 16.0, &[(2.0, 6.0)], 0.5, 0.25);
        assert_eq!(
            out,
            vec![
                v3(0.0, 0.0, 0.0),
                v3(2.0, 0.0, 0.5),
                v3(4.0, 0.0, 0.5),
                v3(4.0, 2.0, 0.5),
                v3(4.0, 4.0, 0.0),
                v3(0.0, 4.0, -1.0),
                v3(0.0, 0.0, 0.0),
            ]
        );
        // A non-positive slope or no intervals: the pass unchanged.
        assert_eq!(
            apply_ramped_tabs(&pass, 16.0, &[(2.0, 6.0)], 0.5, 0.0),
            pass
        );
        assert_eq!(apply_ramped_tabs(&pass, 16.0, &[], 0.5, 0.25), pass);
    }

    #[test]
    fn tab_shape_defaults_to_flat() {
        // The feature crate's default (P2.1) is upstream's: flat tabs.
        assert_eq!(TabShape::default(), TabShape::Flat);
    }

    #[test]
    fn a_nan_pass_point_skips_its_segments_and_tabs_the_rest() {
        // A NaN point makes both segments touching it non-finite in length: they are skipped
        // without advancing the arc length, and the rest is tabbed as usual. Hand-checked: the
        // (6, 0)..(10, 0) segment runs from s 0 with the (1, 2) interval on it, so the cut is
        // held up at z 0 across x 7..8. Without the skip, the NaN segments would run their
        // capped MAX_LAPS laps and emit NaN points.
        let pass = [
            v3(0.0, 0.0, -1.0),
            v3(f64::NAN, 0.0, -1.0),
            v3(6.0, 0.0, -1.0),
            v3(10.0, 0.0, -1.0),
        ];
        assert_eq!(
            apply_tabs(&pass, 10.0, &[(1.0, 2.0)], 0.0),
            vec![
                v3(6.0, 0.0, -1.0),
                v3(7.0, 0.0, -1.0),
                v3(7.0, 0.0, 0.0),
                v3(8.0, 0.0, 0.0),
                v3(8.0, 0.0, -1.0),
                v3(10.0, 0.0, -1.0),
            ]
        );
    }

    #[test]
    fn ramped_tabs_skip_the_segments_of_a_nan_pass_point() {
        // The same skip in the ramped form. Hand-checked: with the arc length kept at 0, the
        // (7, 8) tab and its 1 mm ramp reach (slope 1) fall beyond the (6, 0)..(10, 0)
        // segment — the tab's near end is 6 mm, past the segment's 4 mm end — so no tab is
        // near and the segment is emitted as it is.
        let pass = [
            v3(0.0, 0.0, -1.0),
            v3(f64::NAN, 0.0, -1.0),
            v3(6.0, 0.0, -1.0),
            v3(10.0, 0.0, -1.0),
        ];
        assert_eq!(
            apply_ramped_tabs(&pass, 10.0, &[(7.0, 8.0)], 0.0, 1.0),
            vec![v3(6.0, 0.0, -1.0), v3(10.0, 0.0, -1.0)]
        );
    }
}
