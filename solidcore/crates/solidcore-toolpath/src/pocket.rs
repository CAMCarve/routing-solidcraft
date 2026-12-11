//! Clearing a pocket: raster lines joined into zig-zags over an offset shape's area, and the
//! pieces of a depth joined into passes that stay down between them.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`Piece`, `raster_paths`,
//! `region_loops_contain`, `stay_down`, `start_nearest`, `link_stays_in`).
//!
//! | Rust                     | Upstream                |
//! |--------------------------|-------------------------|
//! | [`Piece`]                | `Piece`                 |
//! | [`region_loops_contain`] | `region_loops_contain`  |
//! | [`raster_paths`]         | `raster_paths`          |
//! | [`stay_down`]            | `stay_down`             |
//! | [`start_nearest`]        | `start_nearest`         |
//! | [`link_stays_in`]        | `link_stays_in`         |
//!
//! Deviations: upstream's `[f64; 2]`/`[f64; 3]` points are [`Vec2`]/[`Vec3`]s, its loops are
//! [`Ring`]s (`Ring::contains` is upstream's `point_in_loop`, an equivalent even-odd ray test;
//! `seg_dist` is crate-private and shared with `region.rs`), and its `len2` is [`Vec2Geom::dist`]
//! (the pinned `det::hypot`, the same bits). [`Piece`] is public here where upstream's was
//! private: [`stay_down`] takes it. [`stay_down`] returns each pass's points (simplified at
//! 0.002 mm, which upstream fed to `Pass::cut` as feed moves) where upstream returned passes:
//! this crate models no pass or move types yet. Guards where upstream hung or panicked: a raster
//! spacing that is not positive or not finite gives no lines (upstream divided by it and looped
//! `usize::MAX` times on a zero spacing), the line count is capped (`MAX_RASTER_LINES`), an area
//! thinner than the scanlines' 1 nm edge margin clamps to its top edge instead of `f64::clamp`
//! panicking on the inverted range, a link's check points are capped (`MAX_LINK_STEPS`, where
//! upstream's `(len / 0.25).ceil() as usize` turned an infinite length into `usize::MAX` steps),
//! and a piece whose own ramp refuses (an angle too shallow for the point cap) is skipped and
//! ends the pass (upstream's ramps could not refuse). The scanline crossing, the greedy zig-zag,
//! the even-odd containment with its 1 µm on-loop band, the 0.25 mm link checks and the
//! tolerances are upstream's otherwise. The pocket operation itself (`PocketParams`, `pocket`) is
//! ported with the offset decision (routing issue #4).

use cad_geom::det;
use cad_geom::ring::Ring;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};

use super::curve::simplify;
use super::ramp::{ramp_closed, ramp_open};
use super::region::seg_dist;

/// One piece of a pocket's cut at one depth: an open run or a closed loop.
#[derive(Debug, Clone)]
pub enum Piece {
    /// An open run of points, cut from its first to its last.
    Open(Vec<Vec2>),
    /// A closed loop, its first point not repeated at the end.
    Closed(Vec<Vec2>),
}

/// The most raster lines: a spacing finer than the area's extent over this many lines samples at
/// the cap rather than allocating a row per line without bound (upstream divided the extent by
/// the spacing and looped that many times). A 0.15 mm step over 9.8 m.
const MAX_RASTER_LINES: usize = 1 << 16;

/// The most check points a link samples: a 0.25 mm step over 16 km. A link longer than that, or
/// of non-finite length, samples at the cap rather than looping `usize::MAX` times, as upstream's
/// `(len / 0.25).ceil() as usize` did on an infinite length.
const MAX_LINK_STEPS: usize = 1 << 16;

/// Whether the tool centre is in `area` (loops, even-odd: an outline and its islands): inside an
/// odd number of them, or within 1 µm of one of their edges — a point on a loop counts as in, so
/// a move along the edge of the area, as a raster's join between rows is, stays in.
pub fn region_loops_contain(loops: &[Ring<Vec2>], q: Vec2) -> bool {
    // Even-odd over all loops of an offset shape.
    loops.iter().filter(|l| l.contains(q)).count() % 2 == 1
        || loops
            .iter()
            .any(|l| l.edges().any(|(a, b)| seg_dist(q, *a, *b) <= 1e-3))
}

/// Raster lines over the area inside `loops` (an offset shape's loops), at `angle_deg`,
/// `spacing` apart, joined into zig-zags where the link between line ends stays inside the area.
/// A spacing that is not positive or not finite gives no lines.
pub fn raster_paths(loops: &[Ring<Vec2>], angle_deg: f64, spacing: f64) -> Vec<Vec<Vec2>> {
    if spacing <= 0.0 || !spacing.is_finite() {
        return Vec::new();
    }
    let (c, s) = (
        det::cos(angle_deg.to_radians()),
        det::sin(angle_deg.to_radians()),
    );
    let rot = |q: Vec2| Vec2::new(q.x * c + q.y * s, -q.x * s + q.y * c); // into the raster frame
    let unrot = |q: Vec2| Vec2::new(q.x * c - q.y * s, q.x * s + q.y * c);
    let rl: Vec<Ring<Vec2>> = loops
        .iter()
        .map(|l| Ring::new(l.iter().map(|&q| rot(q)).collect()))
        .collect();
    let (ymin, ymax) = rl
        .iter()
        .flatten()
        .fold((f64::MAX, f64::MIN), |(a, b), q| (a.min(q.y), b.max(q.y)));
    if ymin >= ymax {
        return Vec::new();
    }
    let lines = ((((ymax - ymin) / spacing).ceil().max(1.0)).min(MAX_RASTER_LINES as f64)) as usize;
    let step = (ymax - ymin) / lines as f64;
    // The scanlines' heights, kept 1e-6 mm (1 nm) off the area's edges. An area thinner than
    // that inverts the range, which clamps to the top edge instead of panicking as upstream's
    // `f64::clamp` did (min above max).
    let ys: Vec<f64> = (0..=lines)
        .map(|k| (ymin + step * k as f64).max(ymin + 1e-6).min(ymax - 1e-6))
        .collect();
    // Segments per scanline (sorted by x), paired into the segments of the area.
    let mut rows: Vec<Vec<(f64, f64)>> = Vec::new();
    for &y in &ys {
        let mut xs = Vec::new();
        for l in &rl {
            for (a, b) in l.edges() {
                if (a.y > y) != (b.y > y) {
                    xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        rows.push(
            xs.chunks(2)
                .filter_map(|c| {
                    let [x0, x1] = c else { return None };
                    (x1 - x0 > 1e-6).then_some((*x0, *x1))
                })
                .collect(),
        );
    }
    // Greedy zig-zag: start a path at the first unused segment of the lowest row; extend to an
    // overlapping segment on the next row if the link is inside.
    let mut used: Vec<Vec<bool>> = rows.iter().map(|r| vec![false; r.len()]).collect();
    let inside = |a: Vec2, b: Vec2| {
        (1..8).all(|k| {
            let t = f64::from(k) / 8.0;
            region_loops_contain(&rl, Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t))
        })
    };
    let mut paths = Vec::new();
    for r0 in 0..rows.len() {
        for s0 in 0..rows.get(r0).map_or(0, Vec::len) {
            if used.get(r0).and_then(|u| u.get(s0)).is_some_and(|&v| v) {
                continue;
            }
            let mut path: Vec<Vec2> = Vec::new();
            let (mut r, mut si, mut left_to_right) = (r0, s0, true);
            while let Some(&(x0, x1)) = rows.get(r).and_then(|row| row.get(si)) {
                let Some(y) = ys.get(r).copied() else {
                    break;
                };
                if let Some(u) = used.get_mut(r).and_then(|u| u.get_mut(si)) {
                    *u = true;
                }
                let (a, b) = if left_to_right {
                    (Vec2::new(x0, y), Vec2::new(x1, y))
                } else {
                    (Vec2::new(x1, y), Vec2::new(x0, y))
                };
                path.push(a);
                path.push(b);
                let end = b;
                if r + 1 >= rows.len() {
                    break;
                }
                // The next row: an unused segment whose span covers the end we are at, and whose
                // link from our end stays inside the area along its whole length.
                let next_y = ys.get(r + 1).copied().unwrap_or_default();
                let next = (0..rows.get(r + 1).map_or(0, Vec::len)).find(|&j| {
                    let Some(&(u0, u1)) = rows.get(r + 1).and_then(|row| row.get(j)) else {
                        return false;
                    };
                    let unused = used.get(r + 1).and_then(|u| u.get(j)).is_none_or(|&v| !v);
                    let start_next = if left_to_right {
                        Vec2::new(u1, next_y)
                    } else {
                        Vec2::new(u0, next_y)
                    };
                    unused && end.x >= u0 - 1e-9 && end.x <= u1 + 1e-9 && inside(end, start_next)
                });
                match next {
                    Some(j) => {
                        r += 1;
                        si = j;
                        left_to_right = !left_to_right;
                    }
                    None => break,
                }
            }
            paths.push(path.into_iter().map(&unrot).collect());
        }
    }
    paths
}

/// One depth of a pocket: the first piece ramps in from `start_z`; each next piece is joined at
/// depth by a straight feed move when that move is at most `max_link` long and keeps the tool
/// centre in `area`, so the tool stays down. Otherwise the pass ends (the tool lifts) and the
/// piece starts a new pass with its own ramp. A loop is entered at its point nearest the tool; a
/// run from its nearer end. Each pass comes back simplified at 0.002 mm, as upstream's
/// `stay_down` did before feeding the points to `Pass::cut` (which marks every point a feed
/// move); a piece whose own ramp refuses is skipped and ends the pass.
pub fn stay_down(
    pieces: &[Piece],
    z: f64,
    start_z: f64,
    ramp_deg: f64,
    area: &[Ring<Vec2>],
    max_link: f64,
) -> Vec<Vec<Vec3>> {
    let mut passes: Vec<Vec<Vec3>> = Vec::new();
    let mut current: Vec<Vec3> = Vec::new();
    for piece in pieces {
        if let Some(&end) = current.last() {
            let from = Vec2::new(end.x, end.y);
            // The piece joined at depth: a loop entered at its point nearest the tool, a run
            // from its nearer end, its moves at `z`.
            let joined = match piece {
                Piece::Closed(ring) => {
                    let ring = start_nearest(ring, from);
                    ring.first()
                        .zip(ramp_closed(&ring, z, z, 0.0))
                        .map(|(&start, pts)| (pts, start))
                }
                Piece::Open(run) => {
                    let run: Vec<Vec2> = match (run.first(), run.last()) {
                        (Some(&a), Some(&b)) if b.dist(from) < a.dist(from) => {
                            run.iter().rev().copied().collect()
                        }
                        _ => run.clone(),
                    };
                    let start = run.first().copied().unwrap_or(from);
                    ramp_open(&run, z, z, 0.0).map(|pts| (pts, start))
                }
            };
            if let Some((pts, start)) = joined {
                if from.dist(start) <= max_link && link_stays_in(area, from, start) {
                    current.extend(pts);
                    continue;
                }
            }
            passes.push(simplify(&current, 0.002));
        }
        current = match piece {
            Piece::Closed(ring) => ramp_closed(ring, z, start_z, ramp_deg).unwrap_or_default(),
            Piece::Open(run) => ramp_open(run, z, start_z, ramp_deg).unwrap_or_default(),
        };
    }
    if !current.is_empty() {
        passes.push(simplify(&current, 0.002));
    }
    passes
}

/// `ring` turned to start at its point nearest `p`: anywhere along it, a new corner if need be.
/// A ring of fewer than two points is returned as it is; of two equally near points the first
/// found wins (upstream's strict `d < best`).
pub fn start_nearest(ring: &[Vec2], p: Vec2) -> Vec<Vec2> {
    let n = ring.len();
    if n < 2 {
        return ring.to_vec();
    }
    let first = ring.first().copied().unwrap_or_default();
    let mut best = (f64::MAX, 0usize, first);
    for (i, (a, b)) in ring.iter().zip(ring.iter().cycle().skip(1)).enumerate() {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 {
            (((p.x - a.x) * dx + (p.y - a.y) * dy) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = Vec2::new(a.x + dx * t, a.y + dy * t);
        let d = q.dist(p);
        if d < best.0 {
            best = (d, i, q);
        }
    }
    let (_, i, q) = best;
    // q, then round the ring from the corner after it back to the corner before it.
    let mut out = vec![q];
    for v in ring.iter().cycle().skip(i + 1).take(n) {
        if v.dist(q) > 1e-9 {
            out.push(*v);
        }
    }
    out
}

/// Whether the tool centre stays in `area` (loops, even-odd: an outline and its islands) along
/// the straight move from `a` to `b`, checked every 0.25 mm between the ends (the ends
/// themselves are not checked).
pub fn link_stays_in(area: &[Ring<Vec2>], a: Vec2, b: Vec2) -> bool {
    let steps = ((a.dist(b) / 0.25).ceil().min(MAX_LINK_STEPS as f64)).max(2.0) as usize;
    (1..steps).all(|i| {
        let t = i as f64 / steps as f64;
        let q = Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        region_loops_contain(area, q)
    })
}

#[cfg(test)]
mod tests {
    use cad_geom::ring::Ring;
    use cad_values::{Vec2, Vec3};

    use super::{
        link_stays_in, raster_paths, region_loops_contain, start_nearest, stay_down, Piece,
    };

    fn v2(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }
    fn v3(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }
    fn ring(pts: &[[f64; 2]]) -> Ring<Vec2> {
        Ring::new(pts.iter().map(|&[x, y]| v2(x, y)).collect())
    }

    #[test]
    fn region_loops_contain_counts_islands_even_odd_and_the_one_micrometre_band() {
        // Hand-checked: the 4x4 square with a 2x2 island inside it. Inside the square and
        // outside the island: in. Inside both (the island): out — two loops, even. Within 1 µm
        // of an edge: in whatever the ray test says, so a move along the edge stays in; further
        // off, out.
        let area = vec![
            ring(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
            ring(&[[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]]),
        ];
        assert!(
            region_loops_contain(&area, v2(2.0, 2.0)),
            "inside the square, off the island"
        );
        assert!(
            !region_loops_contain(&area, v2(5.0, 5.0)),
            "inside the island: even-odd says out"
        );
        assert!(
            !region_loops_contain(&area, v2(12.0, 5.0)),
            "outside the square"
        );
        assert!(
            region_loops_contain(&area, v2(5.0, 0.0)),
            "on the bottom edge"
        );
        assert!(
            region_loops_contain(&area, v2(5.0, -0.0005)),
            "half a micrometre off the edge: in"
        );
        assert!(
            !region_loops_contain(&area, v2(5.0, -0.002)),
            "two micrometres off the edge: out"
        );
    }

    #[test]
    fn raster_zigzags_a_square_into_one_path() {
        // Hand-checked: the 4x4 square at spacing 2 takes three scanlines (y at 1 nm, 2 and
        // 4−1 nm), each one segment (0..4); the links between the rows run along the square's
        // own edges, which the 1 µm band keeps inside, so all three join into one zig-zag of
        // six points.
        let area = vec![ring(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]])];
        let paths = raster_paths(&area, 0.0, 2.0);
        assert_eq!(paths.len(), 1, "three rows, one segment each, one zig-zag");
        assert_eq!(
            paths[0],
            vec![
                v2(0.0, 1e-6),
                v2(4.0, 1e-6),
                v2(4.0, 2.0),
                v2(0.0, 2.0),
                v2(0.0, 4.0 - 1e-6),
                v2(4.0, 4.0 - 1e-6),
            ]
        );
    }

    #[test]
    fn raster_breaks_its_zigzag_at_an_island() {
        // Hand-checked: the 10x10 square with a 2x2 hole (4..6 by 4..6) at spacing 2.5 takes
        // five scanlines; the middle one (y=5) cuts the hole in two, (0..4) and (6..10). The
        // first zig-zag joins the lowest two rows and the hole's left segment, then cannot link
        // over the hole to the right-hand segments (the link's sample points fall inside the
        // hole), so it ends at (4, 5). The hole's right segment starts a second zig-zag that
        // joins the top two rows.
        let area = vec![
            ring(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
            ring(&[[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]]),
        ];
        let paths = raster_paths(&area, 0.0, 2.5);
        assert_eq!(
            paths.len(),
            2,
            "the hole breaks the raster into two zig-zags"
        );
        assert_eq!(
            paths[0],
            vec![
                v2(0.0, 1e-6),
                v2(10.0, 1e-6),
                v2(10.0, 2.5),
                v2(0.0, 2.5),
                v2(0.0, 5.0),
                v2(4.0, 5.0),
            ]
        );
        assert_eq!(
            paths[1],
            vec![
                v2(6.0, 5.0),
                v2(10.0, 5.0),
                v2(10.0, 7.5),
                v2(0.0, 7.5),
                v2(0.0, 10.0 - 1e-6),
                v2(10.0, 10.0 - 1e-6),
            ]
        );
    }

    #[test]
    fn raster_refuses_a_spacing_it_cannot_use() {
        // New (upstream divided by the spacing and looped `usize::MAX` times on a zero one): a
        // spacing that is not positive or not finite gives no lines; so does an area with no
        // extent.
        let area = vec![ring(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]])];
        assert!(raster_paths(&area, 0.0, 0.0).is_empty());
        assert!(raster_paths(&area, 0.0, -1.0).is_empty());
        assert!(raster_paths(&area, 0.0, f64::NAN).is_empty());
        assert!(raster_paths(&area, 0.0, f64::INFINITY).is_empty());
        assert!(raster_paths(&[], 0.0, 1.0).is_empty());
    }

    #[test]
    fn start_nearest_turns_a_ring_to_its_point_near_the_tool() {
        // Hand-checked: on the 4x4 square, the point nearest (5, 2) is (4, 2) on the right
        // edge; the ring turns to start there, the new corner kept and the corners after it
        // following round.
        let square = [v2(0.0, 0.0), v2(4.0, 0.0), v2(4.0, 4.0), v2(0.0, 4.0)];
        assert_eq!(
            start_nearest(&square, v2(5.0, 2.0)),
            vec![
                v2(4.0, 2.0),
                v2(4.0, 4.0),
                v2(0.0, 4.0),
                v2(0.0, 0.0),
                v2(4.0, 0.0)
            ]
        );
        // Of two equally near points the first found wins: on this square listed from (4, 0),
        // (0.5, 0.5) is 0.5 from both the left edge's foot (0, 0.5) and the bottom edge's foot
        // (0.5, 0); the left edge comes first.
        let turned = [v2(4.0, 0.0), v2(4.0, 4.0), v2(0.0, 4.0), v2(0.0, 0.0)];
        assert_eq!(
            start_nearest(&turned, v2(0.5, 0.5)),
            vec![
                v2(0.0, 0.5),
                v2(0.0, 0.0),
                v2(4.0, 0.0),
                v2(4.0, 4.0),
                v2(0.0, 4.0)
            ]
        );
        // A ring of fewer than two points is returned as it is.
        assert_eq!(
            start_nearest(&[v2(1.0, 2.0)], v2(0.0, 0.0)),
            vec![v2(1.0, 2.0)]
        );
        assert!(start_nearest(&[], v2(0.0, 0.0)).is_empty());
    }

    #[test]
    fn link_stays_in_checks_the_whole_move_and_the_one_micrometre_band() {
        // Hand-checked: the 10x10 square with a 2x2 island (4..6 by 4..6).
        let area = vec![
            ring(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
            ring(&[[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]]),
        ];
        assert!(
            link_stays_in(&area, v2(1.0, 1.0), v2(3.0, 3.0)),
            "a short diagonal stays in"
        );
        assert!(
            link_stays_in(&area, v2(1.0, 3.0), v2(9.0, 3.0)),
            "below the island"
        );
        assert!(
            !link_stays_in(&area, v2(1.0, 5.0), v2(9.0, 5.0)),
            "through the island"
        );
        assert!(
            !link_stays_in(&area, v2(1.0, 1.0), v2(11.0, 1.0)),
            "out of the square"
        );
        assert!(
            link_stays_in(&area, v2(0.0, 1.0), v2(0.0, 9.0)),
            "along the left edge: the band keeps it in"
        );
        // A link of non-finite length samples at the cap and fails rather than looping
        // `usize::MAX` times (upstream hung here).
        assert!(!link_stays_in(&area, v2(0.0, 0.0), v2(f64::INFINITY, 0.0)));
    }

    #[test]
    fn stay_down_joins_two_loops_at_depth_when_the_link_is_allowed() {
        // Two 4x4 loops, 10 mm apart, in a 20x10 area, at depth -2 with no ramp: the link from
        // the first loop's end (0, 0) to the second's nearest point (10, 0) is 10 mm, within
        // max_link and inside the area, so both loops come back as one pass, every point at
        // depth.
        let a = Piece::Closed(vec![v2(0.0, 0.0), v2(4.0, 0.0), v2(4.0, 4.0), v2(0.0, 4.0)]);
        let b = Piece::Closed(vec![
            v2(10.0, 0.0),
            v2(14.0, 0.0),
            v2(14.0, 4.0),
            v2(10.0, 4.0),
        ]);
        let area = vec![ring(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]])];
        let passes = stay_down(&[a, b], -2.0, 0.0, 0.0, &area, 10.0);
        assert_eq!(passes.len(), 1, "the link stays down: one pass");
        assert_eq!(passes[0].first(), Some(&v3(0.0, 0.0, -2.0)));
        assert!(
            passes[0].iter().all(|q| (q.z + 2.0).abs() < 1e-12),
            "every point of the joined pass is at depth: {:?}",
            passes[0]
        );
        assert!(
            passes[0]
                .iter()
                .any(|q| (q.x - 10.0).abs() < 1e-9 && (q.y).abs() < 1e-9),
            "the second loop's entered point (10, 0) is in the pass: {:?}",
            passes[0]
        );
    }

    #[test]
    fn stay_down_lifts_when_the_link_is_too_long() {
        // The same two loops with max_link 5: the 10 mm link is refused, so the first loop is
        // one pass and the second starts its own pass at its own first point.
        let a = Piece::Closed(vec![v2(0.0, 0.0), v2(4.0, 0.0), v2(4.0, 4.0), v2(0.0, 4.0)]);
        let b = Piece::Closed(vec![
            v2(10.0, 0.0),
            v2(14.0, 0.0),
            v2(14.0, 4.0),
            v2(10.0, 4.0),
        ]);
        let area = vec![ring(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]])];
        let passes = stay_down(&[a, b], -2.0, 0.0, 0.0, &area, 5.0);
        assert_eq!(
            passes.len(),
            2,
            "the link is too long: the tool lifts between the loops"
        );
        assert_eq!(passes[0].first(), Some(&v3(0.0, 0.0, -2.0)));
        assert_eq!(passes[1].first(), Some(&v3(10.0, 0.0, -2.0)));
    }

    #[test]
    fn stay_down_never_links_across_an_island() {
        // A closed loop's ramp returns the tool to the ring's first point, so the first loop
        // [(0, 3) .. (0, 4)] ends at (0, 3) — not at its last listed point. The second loop's
        // nearest point to (0, 3) is its vertex (16, 3), 16 mm away, within max_link; but the
        // link (0, 3)..(16, 3) runs through the island at (7..9, 2..4) — 1 mm clear of its top
        // and bottom edges, so the points inside the island are held by two loops and the
        // even-odd count refuses the link (a point within 1 µm of an edge would count as in, so
        // the island must not be grazed). The two loops are separate passes: the second
        // restarts at its own ring[0], (16, 3). Upstream's
        // `a_pocket_never_links_across_an_island` checks the same refusal end to end on a
        // pocket op; this is the piece-level version.
        let a = Piece::Closed(vec![v2(0.0, 3.0), v2(4.0, 3.0), v2(4.0, 4.0), v2(0.0, 4.0)]);
        let b = Piece::Closed(vec![
            v2(16.0, 3.0),
            v2(20.0, 3.0),
            v2(20.0, 5.0),
            v2(16.0, 5.0),
        ]);
        let area = vec![
            ring(&[[0.0, 0.0], [24.0, 0.0], [24.0, 12.0], [0.0, 12.0]]),
            ring(&[[7.0, 2.0], [9.0, 2.0], [9.0, 4.0], [7.0, 4.0]]),
        ];
        let passes = stay_down(&[a, b], -2.0, 0.0, 0.0, &area, 20.0);
        assert_eq!(passes.len(), 2, "the island refuses the link");
        assert_eq!(passes[0].first(), Some(&v3(0.0, 3.0, -2.0)));
        assert_eq!(passes[1].first(), Some(&v3(16.0, 3.0, -2.0)));
    }

    #[test]
    fn stay_down_joins_open_runs_from_their_nearer_end() {
        // Two open runs at depth, no ramp. Hand-checked: the first run (0, 0)..(4, 0) plunges
        // to depth; the second run (8, 0)..(8, 4) is entered at its nearer end (8, 0) — 4 mm
        // from the previous end (4, 0), against 5.66 mm to (8, 4) — so it keeps its own order.
        // The link is 4 mm, within max_link, and runs along the area's bottom edge, which the
        // 1 µm band keeps in. The whole pass is asserted: simplify drops the collinear (4, 0),
        // and the sequence proves the entry end, which either end's presence alone cannot.
        let a = Piece::Open(vec![v2(0.0, 0.0), v2(4.0, 0.0)]);
        let b = Piece::Open(vec![v2(8.0, 0.0), v2(8.0, 4.0)]);
        let area = vec![ring(&[[0.0, 0.0], [12.0, 0.0], [12.0, 8.0], [0.0, 8.0]])];
        let passes = stay_down(&[a, b], -2.0, 0.0, 0.0, &area, 5.0);
        assert_eq!(passes.len(), 1, "the link stays down");
        assert_eq!(
            passes[0],
            vec![v3(0.0, 0.0, -2.0), v3(8.0, 0.0, -2.0), v3(8.0, 4.0, -2.0)],
            "the run is entered at its nearer end (8, 0), in its own order: {:?}",
            passes[0]
        );
        // The nearer end wins: the previous pass ends at (8, 3.9), 0.1 mm from the run's end
        // (8, 4) and 3.9 mm from (8, 0), so the run is reversed and entered at (8, 4): after
        // (8, 3.9) comes (8, 4), then (8, 0).
        let prev = Piece::Open(vec![v2(0.0, 4.0), v2(8.0, 3.9)]);
        let run = Piece::Open(vec![v2(8.0, 0.0), v2(8.0, 4.0)]);
        let passes = stay_down(&[prev, run], -2.0, 0.0, 0.0, &area, 5.0);
        assert_eq!(passes.len(), 1);
        assert_eq!(
            passes[0],
            vec![
                v3(0.0, 4.0, -2.0),
                v3(8.0, 3.9, -2.0),
                v3(8.0, 4.0, -2.0),
                v3(8.0, 0.0, -2.0),
            ],
            "the run is reversed and entered at its nearer end (8, 4): {:?}",
            passes[0]
        );
    }
}
