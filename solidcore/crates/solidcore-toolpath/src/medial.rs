//! The medial axis of a region: the skeleton a V-carve's depth follows, from a constrained
//! Delaunay triangulation of the region's boundary.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/lib.rs` (`Axis`, `circumcenter`,
//! `medial_axis`, `prune`, `chains`, `max_inscribed_radius`).
//!
//! | Rust                     | Upstream                     |
//! |--------------------------|------------------------------|
//! | [`Axis`]                 | `Axis`                       |
//! | [`medial_axis`]          | `medial_axis`                |
//! | [`prune`]                | `prune`                      |
//! | [`chains`]               | `chains`                     |
//! | [`max_inscribed_radius`] | `max_inscribed_radius`       |
//! | [`TriangulationError`]   | the triangulation's own `Error` |
//!
//! Method (upstream's): sample each region's boundary densely (the caller has already done it —
//! the loops arrive as polylines), build a constrained Delaunay triangulation (`spade`,
//! routing#5, the version Carvepath uses), and join the circumcentres of adjacent interior
//! triangles. A V-bit with included angle θ centred on a point at distance r from the nearest
//! edge cuts exactly to that edge at depth r / tan(θ/2).
//!
//! Deviations: upstream's `[f64; 2]` points are [`Vec2`]s. Upstream's spade insertion errors
//! went out as `format!("triangulation: {e:?}")`; they are [`TriangulationError`] here, the same
//! three cases typed, with the same message. Upstream indexed its adjacency and liveness arrays
//! directly; every such read goes through `.get(...)` with the default standing in for an
//! out-of-range index (the indices are node numbers of the same axis, so none can be), and a
//! triangle's three vertices come by destructuring spade's `[VertexHandle; 3]` instead of
//! `v[0..2]`.

use std::collections::{HashMap, HashSet};

use cad_geom::vec_geom::Vec2Geom;
use cad_values::Vec2;
use spade::{ConstrainedDelaunayTriangulation, InsertionError, Point2, Triangulation};

use super::region::Region;

/// Why a triangulation refused a point: spade's insertion errors, typed (upstream's
/// `format!("triangulation: {e:?}")`). A coordinate must be zero, or at least 2⁻¹⁴² in absolute
/// value and at most spade's `MAX_ALLOWED_VALUE`, and must not be NaN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriangulationError {
    /// A coordinate's absolute value was neither zero nor at least the smallest allowed.
    TooSmall,
    /// A coordinate's absolute value was above the largest allowed.
    TooLarge,
    /// A coordinate was NaN.
    NaN,
}

impl std::fmt::Display for TriangulationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let m = match self {
            TriangulationError::TooSmall => "TooSmall",
            TriangulationError::TooLarge => "TooLarge",
            TriangulationError::NaN => "NAN",
        };
        write!(f, "triangulation: {m}")
    }
}

impl std::error::Error for TriangulationError {}

fn map_insertion(e: InsertionError) -> TriangulationError {
    match e {
        InsertionError::TooSmall => TriangulationError::TooSmall,
        InsertionError::TooLarge => TriangulationError::TooLarge,
        InsertionError::NAN => TriangulationError::NaN,
    }
}

/// The medial-axis graph of one region: node positions and their radii (the distance to the
/// nearest boundary), and the edges between adjacent nodes.
pub(crate) struct Axis {
    pub(crate) pos: Vec<Vec2>,
    pub(crate) radius: Vec<f64>,
    pub(crate) adj: Vec<Vec<usize>>,
}

/// The centre of the circle through `a`, `b`, `c`: `None` when the three are collinear (the
/// determinant vanishes), as next to a straight boundary the circumcentre runs off to infinity.
fn circumcenter(a: Vec2, b: Vec2, c: Vec2) -> Option<Vec2> {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, b2, c2) = (
        a.x * a.x + a.y * a.y,
        b.x * b.x + b.y * b.y,
        c.x * c.x + c.y * c.y,
    );
    Some(Vec2::new(
        (a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d,
        (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d,
    ))
}

/// The region's medial axis: one node per interior triangle, placed at its circumcentre (or
/// centroid when the circumcentre falls outside the region, as it can next to the boundary),
/// joined to the nodes of the triangles it shares a non-constrained edge with.
pub(crate) fn medial_axis(region: &Region) -> Result<Axis, TriangulationError> {
    let mut cdt: ConstrainedDelaunayTriangulation<Point2<f64>> =
        ConstrainedDelaunayTriangulation::new();
    for l in region.loops() {
        let mut handles = Vec::with_capacity(l.len());
        for p in l {
            handles.push(cdt.insert(Point2::new(p.x, p.y)).map_err(map_insertion)?);
        }
        let n = handles.len();
        // Each vertex with the next (the last with the first): a repeated handle is the loop's
        // own, not a constraint.
        for (a, b) in handles.iter().zip(handles.iter().cycle().skip(1)).take(n) {
            if a != b && cdt.can_add_constraint(*a, *b) {
                cdt.add_constraint(*a, *b);
            }
        }
    }

    // One node per interior triangle, placed at its circumcentre (or centroid when the
    // circumcentre falls outside the region, as it can next to the boundary).
    let mut node_of_face: HashMap<usize, usize> = HashMap::new();
    let mut pos = Vec::new();
    for f in cdt.inner_faces() {
        // spade's inner faces are triangles: three vertices, always.
        let tri = f.vertices().map(|v| {
            let p = v.position();
            Vec2::new(p.x, p.y)
        });
        let [a, b, c] = tri;
        let centroid = Vec2::new((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
        if !region.contains(centroid) {
            continue;
        }
        let p = match circumcenter(a, b, c) {
            Some(center) if region.contains(center) => center,
            _ => centroid,
        };
        node_of_face.insert(f.fix().index(), pos.len());
        pos.push(p);
    }
    let mut adj = vec![Vec::new(); pos.len()];
    for e in cdt.undirected_edges() {
        if cdt.is_constraint_edge(e.fix()) {
            continue;
        }
        let d = e.as_directed();
        let (Some(f1), Some(f2)) = (d.face().as_inner(), d.rev().face().as_inner()) else {
            continue;
        };
        if let (Some(&a), Some(&b)) = (
            node_of_face.get(&f1.fix().index()),
            node_of_face.get(&f2.fix().index()),
        ) {
            if let Some(av) = adj.get_mut(a) {
                av.push(b);
            }
            if let Some(bv) = adj.get_mut(b) {
                bv.push(a);
            }
        }
    }
    let radius = pos.iter().map(|&p| region.edge_distance(p)).collect();
    Ok(Axis { pos, radius, adj })
}

/// Remove short leaf branches (sampling noise on smooth curves). A branch is the run of nodes
/// from a leaf to the first junction, and is pruned only when it really ends at a junction of
/// three or more branches.
pub(crate) fn prune(axis: &mut Axis, spur_len: f64) {
    let mut alive = vec![true; axis.pos.len()];
    for _round in 0..3 {
        let mut changed = false;
        let degree = |n: usize, alive: &[bool], adj: &[Vec<usize>]| {
            adj.get(n).map_or(0, |a| {
                a.iter()
                    .filter(|&&m| alive.get(m).copied().unwrap_or(false))
                    .count()
            })
        };
        for leaf in 0..axis.pos.len() {
            if !alive.get(leaf).copied().unwrap_or(false) || degree(leaf, &alive, &axis.adj) != 1 {
                continue;
            }
            let mut branch = vec![leaf];
            let mut len = 0.0;
            let (mut prev, mut cur) = (usize::MAX, leaf);
            loop {
                let next = axis.adj.get(cur).and_then(|a| {
                    a.iter()
                        .copied()
                        .find(|&m| alive.get(m).copied().unwrap_or(false) && m != prev)
                });
                let Some(next) = next else { break };
                let (Some(&pc), Some(&pn)) = (axis.pos.get(cur), axis.pos.get(next)) else {
                    break;
                };
                len += pc.dist(pn);
                if degree(next, &alive, &axis.adj) != 2 || len > spur_len {
                    break;
                }
                branch.push(next);
                prev = cur;
                cur = next;
            }
            // `branch` is built non-empty; its last node, as upstream's `end` of a run.
            let branch_end = branch.last().copied().unwrap_or_default();
            if len <= spur_len && degree(branch_end, &alive, &axis.adj) <= 2 {
                // Only prune when the branch really ends at a junction.
                let beyond = axis.adj.get(branch_end).and_then(|a| {
                    a.iter()
                        .copied()
                        .find(|&m| alive.get(m).copied().unwrap_or(false) && !branch.contains(&m))
                });
                if beyond.is_some_and(|b| degree(b, &alive, &axis.adj) >= 3) {
                    for n in branch {
                        if let Some(slot) = alive.get_mut(n) {
                            *slot = false;
                        }
                    }
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    for n in 0..axis.pos.len() {
        let keep = alive.get(n).copied().unwrap_or(false);
        if let Some(a) = axis.adj.get_mut(n) {
            if keep {
                a.retain(|&m| alive.get(m).copied().unwrap_or(false));
            } else {
                a.clear();
            }
        }
    }
}

/// Split the graph into polylines between junctions and leaves (and closed rings).
pub(crate) fn chains(axis: &Axis) -> Vec<Vec<usize>> {
    let mut used: HashSet<(usize, usize)> = HashSet::new();
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    let mut out = Vec::new();
    let walk = |start: usize, first: usize, used: &mut HashSet<(usize, usize)>| {
        let mut chain = vec![start, first];
        used.insert(key(start, first));
        let (mut prev, mut cur) = (start, first);
        while axis.adj.get(cur).is_some_and(|a| a.len() == 2) {
            let Some(adj_cur) = axis.adj.get(cur) else {
                break;
            };
            let next = match adj_cur.as_slice() {
                [a, b] if *a == prev => *b,
                [a, _] => *a,
                _ => break,
            };
            if used.contains(&key(cur, next)) {
                break;
            }
            used.insert(key(cur, next));
            chain.push(next);
            prev = cur;
            cur = next;
        }
        chain
    };
    for (n, adj) in axis.adj.iter().enumerate().take(axis.pos.len()) {
        if adj.len() != 2 && !adj.is_empty() {
            for &m in adj {
                if !used.contains(&key(n, m)) {
                    out.push(walk(n, m, &mut used));
                }
            }
        }
    }
    // Rings with no junction (e.g. the centre line of an "O").
    for (n, adj) in axis.adj.iter().enumerate().take(axis.pos.len()) {
        for &m in adj {
            if !used.contains(&key(n, m)) {
                out.push(walk(n, m, &mut used));
            }
        }
    }
    out
}

/// The largest circle that fits in a region (its radius), from the medial axis.
pub fn max_inscribed_radius(region: &Region) -> Result<f64, TriangulationError> {
    let axis = medial_axis(region)?;
    Ok(axis.radius.iter().copied().fold(0.0, f64::max))
}

#[cfg(test)]
mod tests {
    use cad_geom::ring::Ring;
    use cad_values::Vec2;

    use super::{max_inscribed_radius, TriangulationError};
    use crate::region::Region;

    #[test]
    fn the_largest_inscribed_circle_of_a_rectangle_is_its_half_width() {
        // Hand-checked: the widest circle inside the 20 x 4 rectangle (0,0)-(20,4)
        // has radius 2, touching both long edges. Upstream measured it only through
        // the prism operation; this measures it directly.
        let region = Region {
            outer: Ring::new(vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(20.0, 0.0),
                Vec2::new(20.0, 4.0),
                Vec2::new(0.0, 4.0),
            ]),
            holes: vec![],
        };
        let r = max_inscribed_radius(&region).unwrap();
        assert!((r - 2.0).abs() < 1e-9, "radius {r}");
    }

    #[test]
    fn a_boundary_point_the_triangulation_refuses_is_typed() {
        // Not ported from upstream: Carvepath passed the triangulation's refusal
        // through as text. A coordinate must be zero, or at least 2^-142 in absolute
        // value; 1e-300 is below it, so the insertion is refused.
        let region = Region {
            outer: Ring::new(vec![
                Vec2::new(1e-300, 0.0),
                Vec2::new(20.0, 0.0),
                Vec2::new(20.0, 4.0),
                Vec2::new(0.0, 4.0),
            ]),
            holes: vec![],
        };
        let e = max_inscribed_radius(&region).expect_err("refused");
        assert_eq!(e, TriangulationError::TooSmall);
        assert_eq!(e.to_string(), "triangulation: TooSmall");
    }
}
