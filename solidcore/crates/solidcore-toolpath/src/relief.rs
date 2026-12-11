//! 3D machining of a model from its [`Heightmap`]: 3D roughing (Z-level clearing that leaves an
//! allowance) and 3D finishing (raster passes that follow the surface), as common in sign and
//! relief CAM.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/relief.rs` (`RasterDir`, `FinishParams`,
//! `raster`, `finishing`, `RoughParams`, `contours`, `simplify_loop`, `level_regions`,
//! `link_clear`, `start_near`, `roughing`).
//!
//! | Rust               | Upstream          |
//! |--------------------|-------------------|
//! | [`RasterDir`]      | `RasterDir`       |
//! | [`FinishSpec`]     | `FinishParams`    |
//! | [`finishing`]      | `finishing`       |
//! | [`RoughSpec`]      | `RoughParams`     |
//! | [`roughing`]       | `roughing`        |
//! | [`contours`]       | `contours`        |
//! | [`level_regions`]  | `level_regions`   |
//! | [`ReliefOpError`]  | the `Error`       |
//!
//! Deviations: the result is this crate's [`Toolpath`](crate::Toolpath); upstream's `Operation`
//! also carries the name and the tool (the feature crate's, P2). Upstream's params also carried
//! the model's placement (`ReliefSource`) and an optional image: those choose the map, which
//! the caller builds ([`ReliefSource::heightmap`](crate::ReliefSource::heightmap),
//! [`ImageRelief::heightmap`](crate::ImageRelief::heightmap)) and grows with
//! [`Heightmap::bordered_for`] before calling, as upstream's `compute_relief` did. The tool is a
//! [`Cutter`] with the step-over as a fraction (upstream's `tool.stepover`) and, for roughing,
//! the step-down (upstream's `tool.pass_depth`) on the spec. Loops are [`Ring`]s and regions
//! [`Region`]s; `point_in_loop` is [`Ring::contains`]. Guards the crate adds (each refuses
//! where upstream cut wrongly, hung or produced non-finite moves): the map must pass
//! [`Heightmap::check`]; the cutter must pass [`Cutter::validate`] (upstream checked only the
//! diameter, so a NaN corner radius made every compensated height NaN); the allowance, the
//! step-down and the ramp angle must be finite (an infinite allowance compensated the whole
//! map to +∞); finishing's tolerance must be finite (an infinite one left each raster its two
//! ends, the straight line between them cutting through the surface — P1.3's `simplify_tol`
//! finding); and a roughing ring whose ramp refuses (an angle too shallow to reach depth within
//! the ramp's cap) is an error, as in `profile` and `pocket`, where upstream's ramps could not
//! refuse. Upstream's messages are kept for its own checks; the cutter's, from [`Cutter::validate`],
//! are prefixed with the operation's name ("3D roughing: tool diameter must be above 0"), as
//! upstream's `Tool::validate` prefixed them and as every other operation here does. The formulas, the marching-squares
//! cases, the saddle rule, the 0.005 mm loop tolerance, the 0.1 mm ring step, the link test and
//! the raster's zig-zag are upstream's otherwise.

use std::collections::{HashMap, HashSet};

use cad_geom::det;
use cad_geom::ring::Ring;
use cad_values::{Vec2, Vec3};

use super::curve::simplify;
use super::cutter::{Cutter, CutterError};
use super::depth::pass_depths;
use super::heightmap::{Heightmap, MapError};
use super::offset::concentric_loops;
use super::ramp::ramp_closed;
use super::region::{signed_area, Region};
use super::{Move, Pass, Toolpath};

/// Which way finishing's raster lines run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RasterDir {
    /// Lines along X.
    #[default]
    X,
    /// Lines along Y.
    Y,
    /// Along X, then again along Y.
    Xy,
}

/// The 3D finishing operation's parameters: upstream's `FinishParams` without the model's
/// placement. The defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct FinishSpec {
    /// Usually a ball nose.
    pub tool: Cutter,
    /// The line spacing as a fraction of the cutter's diameter (a tapered ball nose: of its ball
    /// tip's), above 0 and at most 1.
    pub stepover: f64,
    /// Which way the lines run.
    pub direction: RasterDir,
    /// Material left on the surface, mm.
    pub allowance: f64,
    /// How far the path may stray from the sampled surface when points are merged, mm.
    pub tolerance: f64,
}

impl Default for FinishSpec {
    fn default() -> Self {
        FinishSpec {
            tool: Cutter {
                diameter: 3.175,
                shape: super::cutter::CutterShape::Ball,
            },
            stepover: 0.1,
            direction: RasterDir::X,
            allowance: 0.0,
            tolerance: 0.005,
        }
    }
}

/// The 3D roughing operation's parameters: upstream's `RoughParams` without the model's
/// placement. The defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct RoughSpec {
    /// Usually an end mill.
    pub tool: Cutter,
    /// The step-over as a fraction of the cutter's diameter, above 0 and at most 1.
    pub stepover: f64,
    /// The step-down between levels, mm (upstream's `tool.pass_depth`).
    pub stepdown: f64,
    /// Material left over the surface for finishing, mm.
    pub allowance: f64,
    /// The ramp's angle into each level, degrees from horizontal (0: plunge).
    pub ramp_angle_deg: f64,
}

impl Default for RoughSpec {
    fn default() -> Self {
        RoughSpec {
            tool: Cutter {
                diameter: 3.175,
                shape: super::cutter::CutterShape::Flat,
            },
            stepover: 0.4,
            stepdown: 1.0,
            allowance: 0.3,
            ramp_angle_deg: 3.0,
        }
    }
}

/// Why [`roughing`] or [`finishing`] refused. Upstream's messages for its own checks, verbatim;
/// the crate's for the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReliefOpError {
    /// The cutter failed [`Cutter::validate`].
    Tool(CutterError),
    /// The step-over is not a fraction above 0 and at most 1.
    StepoverOutOfRange,
    /// The step-down is not above 0.
    StepdownNotPositive,
    /// The allowance is negative.
    AllowanceNegative,
    /// The allowance, the step-down, the ramp angle or the tolerance is not finite.
    NotFinite,
    /// The height map is malformed.
    Map(MapError),
    /// Nothing reaches below the stock top with this allowance.
    NothingBelowTop,
    /// The tool fits nowhere below the stock top.
    NothingFits,
    /// A ring's ramp refused: the angle is too shallow to reach depth.
    RampTooShallow,
}

impl std::fmt::Display for ReliefOpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReliefOpError::Tool(e) => write!(f, "{e}"),
            ReliefOpError::StepoverOutOfRange => {
                f.write_str("stepover must be a fraction of the diameter, above 0 and at most 1")
            }
            ReliefOpError::StepdownNotPositive => {
                f.write_str("stepdown (pass depth) must be above 0")
            }
            ReliefOpError::AllowanceNegative => f.write_str("allowance can't be negative"),
            ReliefOpError::NotFinite => f.write_str(
                "the allowance, step-down, ramp angle and tolerance must be finite numbers",
            ),
            ReliefOpError::Map(e) => write!(f, "{e}"),
            ReliefOpError::NothingBelowTop => f.write_str(
                "nothing to rough: with this allowance the model doesn't reach below the stock top",
            ),
            ReliefOpError::NothingFits => {
                f.write_str("nothing to rough: the tool fits nowhere below the stock top")
            }
            ReliefOpError::RampTooShallow => {
                f.write_str("3D roughing: the ramp angle is too shallow to reach depth")
            }
        }
    }
}

impl std::error::Error for ReliefOpError {}

/// Raster lines over the whole map at spacing `s`, joined end to end into one zig-zag that
/// follows the compensated surface `zc`, also along the links.
fn raster(zc: &Heightmap, s: f64, along_y: bool) -> Vec<Vec3> {
    // Work in (u, v): u along the lines, v across them.
    let (nu, nv) = if along_y {
        (zc.ny, zc.nx)
    } else {
        (zc.nx, zc.ny)
    };
    let pt = |u: usize, v: f64| -> Vec3 {
        let (x, y) = if along_y {
            (zc.x0 + v, zc.y(u))
        } else {
            (zc.x(u), zc.y0 + v)
        };
        Vec3::new(x, y, zc.sample(x, y))
    };
    let span = nv.saturating_sub(1) as f64 * zc.d;
    let lines = (span / s).ceil().max(0.0) as usize + 1;
    let step = if lines > 1 {
        span / (lines - 1) as f64
    } else {
        0.0
    };
    let mut out: Vec<Vec3> = Vec::new();
    for k in 0..lines {
        let v = k as f64 * step;
        let forward = k % 2 == 0;
        if k > 0 {
            // Link from the previous line along the edge, over every grid row between.
            let u = if forward { 0 } else { nu.saturating_sub(1) };
            let v_prev = (k - 1) as f64 * step;
            let first = (v_prev / zc.d).floor() as usize + 1;
            let mut r = first;
            while (r as f64) * zc.d < v - 1e-9 {
                out.push(pt(u, r as f64 * zc.d));
                r += 1;
            }
        }
        if forward {
            out.extend((0..nu).map(|u| pt(u, v)));
        } else {
            out.extend((0..nu).rev().map(|u| pt(u, v)));
        }
    }
    out
}

/// 3D finishing: raster lines over the map, the tool's tip on the compensated surface.
// The checks below are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
// would not), as in solidcore-kernel's sheet.rs.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn finishing(hm: &Heightmap, p: &FinishSpec) -> Result<Toolpath, ReliefOpError> {
    p.tool
        .validate("3D finishing")
        .map_err(ReliefOpError::Tool)?;
    if !(p.stepover > 0.0 && p.stepover <= 1.0) {
        return Err(ReliefOpError::StepoverOutOfRange);
    }
    if p.allowance < 0.0 {
        return Err(ReliefOpError::AllowanceNegative);
    }
    if !(p.allowance.is_finite() && p.tolerance.is_finite()) {
        return Err(ReliefOpError::NotFinite);
    }
    hm.check().map_err(ReliefOpError::Map)?;
    // Safe between samples: crests kept (crest_safe), and on slopes steeper than 45 degrees,
    // kept within one sample's height of the neighbourhood's highest point (a wall's top edge
    // can fall anywhere between samples).
    let raw = hm.compensate(&p.tool, p.allowance);
    let crest = raw.crest_safe();
    let dil = raw.dilated();
    let zc = Heightmap {
        z: crest
            .z
            .iter()
            .zip(&dil.z)
            .map(|(c, m)| c.max(m - raw.d))
            .collect(),
        ..raw
    };
    let s = p.stepover * p.tool.stepover_base();
    let tol = p.tolerance.max(1e-4);
    let dirs: &[bool] = match p.direction {
        RasterDir::X => &[false],
        RasterDir::Y => &[true],
        RasterDir::Xy => &[false, true],
    };
    let passes = dirs
        .iter()
        .map(|&along_y| Pass::cut(simplify(&raster(&zc, s, along_y), tol)))
        .collect();
    Ok(Toolpath {
        passes,
        dwell_s: 0.0,
        warnings: Vec::new(),
    })
}

/// Closed loops (first point not repeated) around where `f <= 0` on the grid, inside on the
/// left: outer boundaries counter-clockwise, holes clockwise. Points off the grid count as
/// outside.
pub fn contours(g: &Heightmap, f: impl Fn(usize, usize) -> f64) -> Vec<Ring<Vec2>> {
    // An edge: (i, j, horizontal) from corner (i, j) to (i+1, j) or (i, j+1).
    type E = (i64, i64, bool);
    let (nx, ny) = (g.nx as i64, g.ny as i64);
    // Corner values on the grid padded by one point all round (outside: big).
    let val = |i: i64, j: i64| -> f64 {
        if i < 0 || j < 0 || i >= nx || j >= ny {
            1e6
        } else {
            let v = f(i as usize, j as usize);
            // Exactly zero counts as inside; keep crossings off the corners.
            if v <= 0.0 {
                v.min(-1e-9)
            } else {
                v
            }
        }
    };
    let pos = |i: i64, j: i64| Vec2::new(g.x0 + i as f64 * g.d, g.y0 + j as f64 * g.d);
    let cross = |e: E| -> Vec2 {
        let (i, j, hz) = e;
        let (i2, j2) = if hz { (i + 1, j) } else { (i, j + 1) };
        let (a, b) = (val(i, j), val(i2, j2));
        let t = a / (a - b);
        let (p, q) = (pos(i, j), pos(i2, j2));
        Vec2::new(p.x + (q.x - p.x) * t, p.y + (q.y - p.y) * t)
    };
    let mut next: HashMap<E, E> = HashMap::new();
    for j in -1..ny {
        for i in -1..nx {
            let c = [val(i, j), val(i + 1, j), val(i + 1, j + 1), val(i, j + 1)];
            let inside = c.map(|v| v < 0.0);
            let n_in = inside.iter().filter(|&&b| b).count();
            if n_in == 0 || n_in == 4 {
                continue;
            }
            // Edges counter-clockwise: bottom, right, top, left; edge k runs from corner k to
            // corner k+1.
            let edges: [E; 4] = [
                (i, j, true),
                (i + 1, j, false),
                (i, j + 1, true),
                (i, j, false),
            ];
            let is_in = |k: usize| inside.get(k % 4).copied().unwrap_or(false);
            let exits: Vec<usize> = (0..4).filter(|&k| is_in(k) && !is_in(k + 1)).collect();
            let entries: Vec<usize> = (0..4).filter(|&k| !is_in(k) && is_in(k + 1)).collect();
            let saddle_joined = exits.len() == 2 && (c.iter().sum::<f64>() / 4.0) < 0.0;
            for &x in &exits {
                // Pair with the entry before it (corner cut off), or after it when a saddle's
                // middle is inside (the two corners joined).
                let pick = (1..4)
                    .map(|s| {
                        if saddle_joined {
                            (x + s) % 4
                        } else {
                            (x + 4 - s) % 4
                        }
                    })
                    .find(|k| entries.contains(k));
                // A cell always has as many entries as exits; skip rather than crash if not.
                let (Some(pick), Some(&from)) = (pick, edges.get(x)) else {
                    continue;
                };
                if let Some(&to) = edges.get(pick) {
                    next.insert(from, to);
                }
            }
        }
    }
    let mut loops = Vec::new();
    let mut keys: Vec<E> = next.keys().copied().collect();
    keys.sort_unstable();
    let mut used = HashSet::new();
    for start in keys {
        if used.contains(&start) {
            continue;
        }
        let mut pts: Vec<Vec2> = Vec::new();
        let mut e = start;
        loop {
            used.insert(e);
            pts.push(cross(e));
            match next.get(&e) {
                Some(&n) if n != start && !used.contains(&n) => e = n,
                _ => break,
            }
        }
        pts.dedup_by(|a, b| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
        if pts.len() >= 3 {
            loops.push(Ring::new(pts));
        }
    }
    loops
}

/// Simplify a closed loop, keeping it within `tol`.
fn simplify_loop(l: &[Vec2], tol: f64) -> Vec<Vec2> {
    let Some(&first) = l.first() else {
        return Vec::new();
    };
    if l.len() < 8 {
        return l.to_vec();
    }
    // Split at the point farthest from the first so both halves are open runs.
    let far = (0..l.len())
        .max_by(|&a, &b| {
            let d = |k: usize| {
                l.get(k)
                    .map_or(0.0, |q| det::hypot(q.x - first.x, q.y - first.y))
            };
            d(a).total_cmp(&d(b))
        })
        .unwrap_or(0);
    let as3 = |s: &[Vec2]| {
        s.iter()
            .map(|p| Vec3::new(p.x, p.y, 0.0))
            .collect::<Vec<_>>()
    };
    let as2 = |s: Vec<Vec3>| {
        s.into_iter()
            .map(|p| Vec2::new(p.x, p.y))
            .collect::<Vec<_>>()
    };
    let (Some(head), Some(tail)) = (l.get(..=far), l.get(far..)) else {
        return l.to_vec();
    };
    let mut second: Vec<Vec2> = tail.to_vec();
    second.push(first);
    let mut a = as2(simplify(&as3(head), tol));
    let mut b = as2(simplify(&as3(&second), tol));
    a.pop();
    b.pop();
    a.extend(b);
    a
}

/// Regions (outer, holes) where the compensated map is at or below `level`.
pub fn level_regions(zc: &Heightmap, level: f64, tol: f64) -> Vec<Region> {
    let loops: Vec<Ring<Vec2>> = contours(zc, |i, j| zc.at(i as i64, j as i64) - level)
        .into_iter()
        .map(|l| Ring::new(simplify_loop(&l, tol)))
        .filter(|l| l.len() >= 3 && signed_area(l).abs() > 1e-9)
        .collect();
    let (outers, holes): (Vec<Ring<Vec2>>, Vec<Ring<Vec2>>) =
        loops.into_iter().partition(|l| signed_area(l) > 0.0);
    let mut regions: Vec<Region> = outers
        .into_iter()
        .map(|o| Region {
            outer: o,
            holes: Vec::new(),
        })
        .collect();
    for h in holes {
        let Some(&probe) = h.first() else {
            continue;
        };
        let owner = regions
            .iter()
            .enumerate()
            .filter(|(_, r)| r.outer.contains(probe))
            .min_by(|a, b| signed_area(&a.1.outer).total_cmp(&signed_area(&b.1.outer)))
            .map(|(k, _)| k);
        if let Some(r) = owner.and_then(|k| regions.get_mut(k)) {
            r.holes.push(h);
        }
    }
    regions
}

/// Can the tool feed straight from a to b at `level` without cutting below the compensated
/// surface?
fn link_clear(zc: &Heightmap, a: Vec2, b: Vec2, level: f64) -> bool {
    let len = det::hypot(b.x - a.x, b.y - a.y);
    let n = (len / (zc.d * 0.5)).ceil().max(1.0) as usize;
    (0..=n).all(|k| {
        let t = k as f64 / n as f64;
        let (x, y) = (a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        x >= zc.x0 - 1e-9
            && y >= zc.y0 - 1e-9
            && x <= zc.x_max() + 1e-9
            && y <= zc.y_max() + 1e-9
            && zc.sample_max(x, y) <= level + 1e-6
    })
}

/// Rotate a ring so it starts at the point nearest `p`.
fn start_near(ring: &[Vec2], p: Vec2) -> Vec<Vec2> {
    let d = |k: usize| {
        ring.get(k)
            .map_or(f64::MAX, |q| det::hypot(q.x - p.x, q.y - p.y))
    };
    let k = (0..ring.len())
        .min_by(|&a, &b| d(a).total_cmp(&d(b)))
        .unwrap_or(0);
    ring.iter()
        .skip(k)
        .chain(ring.iter().take(k))
        .copied()
        .collect()
}

/// 3D roughing: at each level from the stock top down to the model's lowest point, the regions
/// the tool fits in are cleared with concentric rings, linked at depth where the link stays
/// clear of the compensated surface and ramped into otherwise.
// The checks below are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
// would not), as in solidcore-kernel's sheet.rs.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn roughing(hm: &Heightmap, p: &RoughSpec) -> Result<Toolpath, ReliefOpError> {
    p.tool
        .validate("3D roughing")
        .map_err(ReliefOpError::Tool)?;
    if !(p.stepover > 0.0 && p.stepover <= 1.0) {
        return Err(ReliefOpError::StepoverOutOfRange);
    }
    if !(p.stepdown > 0.0) {
        return Err(ReliefOpError::StepdownNotPositive);
    }
    if p.allowance < 0.0 {
        return Err(ReliefOpError::AllowanceNegative);
    }
    if !(p.allowance.is_finite() && p.stepdown.is_finite() && p.ramp_angle_deg.is_finite()) {
        return Err(ReliefOpError::NotFinite);
    }
    hm.check().map_err(ReliefOpError::Map)?;
    let zc = hm.compensate(&p.tool, p.allowance).dilated();
    let lowest = zc.lowest();
    if lowest > -1e-6 {
        return Err(ReliefOpError::NothingBelowTop);
    }
    let r = p.tool.radius();
    let so = p.stepover * p.tool.stepover_base();
    let tol = 0.005;
    let mut passes: Vec<Pass> = Vec::new();
    let mut prev = 0.0;
    for depth in pass_depths(-lowest, p.stepdown) {
        let level = -depth;
        for region in level_regions(&zc, level, tol) {
            let rings = concentric_loops(&region.outer, &region.holes, -r, r, so, 0.1);
            let mut current: Option<Pass> = None;
            for ring in rings {
                let at: Option<Vec2> = current
                    .as_ref()
                    .and_then(|c| c.moves.last())
                    .map(|m| Vec2::new(m.to.x, m.to.y));
                let ring = match at {
                    Some(q) => start_near(&ring, q),
                    None => ring.to_vec(),
                };
                let Some(&r0) = ring.first() else {
                    continue;
                };
                match (&mut current, at) {
                    (Some(c), Some(q)) if link_clear(&zc, q, r0, level) => {
                        for &pt in ring.iter().chain(std::iter::once(&r0)) {
                            c.moves.push(Move {
                                to: Vec3::new(pt.x, pt.y, level),
                                rapid: false,
                            });
                        }
                    }
                    _ => {
                        if let Some(c) = current.take() {
                            passes.push(c);
                        }
                        let Some(pts) = ramp_closed(&ring, level, prev, p.ramp_angle_deg) else {
                            return Err(ReliefOpError::RampTooShallow);
                        };
                        current = Some(Pass::cut(pts));
                    }
                }
            }
            if let Some(c) = current.take() {
                passes.push(c);
            }
        }
        prev = level;
    }
    if passes.is_empty() {
        return Err(ReliefOpError::NothingFits);
    }
    Ok(Toolpath {
        passes,
        dwell_s: 0.0,
        warnings: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use cad_geom::det;

    use super::{contours, finishing, roughing, FinishSpec, RasterDir, ReliefOpError, RoughSpec};
    use crate::cutter::{Cutter, CutterShape};
    use crate::heightmap::Heightmap;
    use crate::region::signed_area;
    use crate::Toolpath;

    fn flat(d: f64) -> Cutter {
        Cutter {
            diameter: d,
            shape: CutterShape::Flat,
        }
    }

    fn ball(d: f64) -> Cutter {
        Cutter {
            diameter: d,
            shape: CutterShape::Ball,
        }
    }

    /// A dome of radius 10 rising 4 mm from a floor at -5, centred at (15, 15), on a 30 x 30 map.
    fn dome() -> Heightmap {
        Heightmap::from_fn(301, 301, 0.0, 0.0, 0.1, |x, y| {
            let r2 = (x - 15.0) * (x - 15.0) + (y - 15.0) * (y - 15.0);
            if r2 < 100.0 {
                -5.0 + 4.0 * (1.0 - r2 / 100.0)
            } else {
                -5.0
            }
        })
    }

    /// The lowest tip height a tool may reach at (x, y), worked out directly from the analytic
    /// surface by brute force (fine sampling).
    fn true_tip(hm: &Heightmap, tool: &Cutter, allowance: f64, x: f64, y: f64) -> f64 {
        let r = tool.radius();
        let reach = r + allowance;
        let mut best = f64::MIN;
        let n = 40;
        for a in 0..=n {
            for b in 0..=n {
                let (dx, dy) = (
                    -reach + 2.0 * reach * f64::from(a) / f64::from(n),
                    -reach + 2.0 * reach * f64::from(b) / f64::from(n),
                );
                let dist = det::hypot(dx, dy);
                if dist > reach {
                    continue;
                }
                let lift = match tool.shape {
                    CutterShape::Ball => (reach * reach - dist * dist).sqrt() - r,
                    _ => {
                        if dist <= r {
                            allowance
                        } else {
                            let u = dist - r;
                            (allowance * allowance - u * u).max(0.0).sqrt()
                        }
                    }
                };
                best = best.max(hm.sample(x + dx, y + dy) + lift);
            }
        }
        best
    }

    fn points(op: &Toolpath) -> impl Iterator<Item = (cad_values::Vec3, cad_values::Vec3)> + '_ {
        op.passes
            .iter()
            .flat_map(|p| p.moves.windows(2).map(|w| (w[0].to, w[1].to)))
    }

    #[test]
    fn contours_of_a_disc() {
        // Ported from Carvepath's `contours_of_a_disc` (tests/relief.rs).
        let hm = dome();
        // Where the dome is above -3: a disc of radius sqrt(50).
        let loops = contours(&hm, |i, j| -3.0 - hm.z[j * hm.nx + i]);
        assert_eq!(loops.len(), 1);
        let a = signed_area(&loops[0]);
        assert!((a - std::f64::consts::PI * 50.0).abs() < 0.5, "area {a}");
        // And its complement: the map minus the disc, as an outer box and a hole.
        let rest = contours(&hm, |i, j| hm.z[j * hm.nx + i] + 3.0);
        assert_eq!(rest.len(), 2);
        let areas: Vec<f64> = rest.iter().map(|l| signed_area(l)).collect();
        assert!(
            areas.iter().any(|&a| a > 890.0) && areas.iter().any(|&a| a < -150.0),
            "{areas:?}"
        );
    }

    #[test]
    fn compensation_matches_brute_force() {
        // Ported from Carvepath's `compensation_matches_brute_force` (tests/relief.rs).
        let hm = dome();
        for (tool, allowance) in [
            (ball(3.0), 0.0),
            (flat(3.0), 0.0),
            (flat(3.0), 0.5),
            (ball(3.0), 0.3),
        ] {
            let zc = hm.compensate(&tool, allowance);
            for &(x, y) in &[
                (15.0, 15.0),
                (6.0, 15.0),
                (4.5, 15.0),
                (15.0, 23.3),
                (2.0, 2.0),
            ] {
                let got = zc.sample(x, y);
                let want = true_tip(&hm, &tool, allowance, x, y);
                assert!(
                    (got - want).abs() < 0.03,
                    "{:?} +{allowance} at ({x},{y}): {got} vs {want}",
                    tool.shape
                );
            }
        }
    }

    #[test]
    fn a_tapered_ball_nose_leaves_less_in_a_narrow_valley_than_a_wide_ball() {
        // Ported from Carvepath's test of the same name (tests/library.rs).
        // A V-shaped valley 1 mm wide at the top, 2 mm deep.
        let hm = Heightmap::from_fn(61, 61, -3.0, -3.0, 0.1, |x, _| {
            (x.abs() * 4.0 - 2.0).min(0.0)
        });
        let at_bottom = |t: &Cutter| {
            let c = hm.compensate(t, 0.0);
            c.z[30 * 61 + 30]
        };
        let tapered = Cutter {
            diameter: 3.175,
            shape: CutterShape::TaperedBall {
                tip_radius: 0.2,
                angle_deg: 7.2,
            },
        };
        let (b, t) = (at_bottom(&ball(3.175)), at_bottom(&tapered));
        assert!(
            t < b - 0.5,
            "tapered {t} should reach deeper than the ball {b}"
        );
        assert!(t >= -2.0 - 1e-6, "{t}");
    }

    #[test]
    fn a_tapered_ball_nose_steps_over_a_fraction_of_its_tip() {
        // Ported from Carvepath's test of the same name (tests/library.rs; its
        // `stepover_width` rows are `stepover_base` times the fraction).
        let tapered = Cutter {
            diameter: 6.35,
            shape: CutterShape::TaperedBall {
                tip_radius: 0.8,
                angle_deg: 7.2,
            },
        };
        assert!((0.1 * tapered.stepover_base() - 0.16).abs() < 1e-12);
        assert!((0.1 * ball(6.35).stepover_base() - 0.635).abs() < 1e-12);
        // Raster lines on a dished surface come 0.16 mm apart, not 0.635.
        let hm = Heightmap::from_fn(41, 41, -2.0, -2.0, 0.1, |x, y| {
            -(4.0 - x * x - y * y).max(0.0) * 0.1
        });
        let op = finishing(
            &hm,
            &FinishSpec {
                tool: tapered,
                stepover: 0.1,
                ..FinishSpec::default()
            },
        )
        .unwrap();
        let mut ys: Vec<f64> = op
            .passes
            .iter()
            .flat_map(|p| p.moves.iter().filter(|m| !m.rapid).map(|m| m.to.y))
            .collect();
        ys.sort_by(f64::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        let gaps: Vec<f64> = ys.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.len() > 10, "{} lines", ys.len());
        assert!(gaps.iter().all(|g| *g <= 0.16 + 1e-6), "{gaps:?}");
    }

    #[test]
    fn roughing_stays_above_allowance_and_reaches_the_floor() {
        // Ported from Carvepath's test of the same name (tests/relief.rs).
        let hm = dome();
        let p = RoughSpec {
            tool: flat(3.0),
            stepdown: 1.5,
            stepover: 0.4,
            allowance: 0.3,
            ..Default::default()
        };
        let op = roughing(&hm, &p).unwrap();
        let zc = hm.compensate(&p.tool, p.allowance);
        let mut deepest: f64 = 0.0;
        for (a, b) in points(&op) {
            for k in 0..=10 {
                let t = f64::from(k) / 10.0;
                let q = [
                    a.x + (b.x - a.x) * t,
                    a.y + (b.y - a.y) * t,
                    a.z + (b.z - a.z) * t,
                ];
                assert!(
                    q[2] >= zc.sample(q[0], q[1]) - 1e-6,
                    "below the allowance at {q:?}"
                );
                deepest = deepest.min(q[2]);
            }
        }
        // Floor -5 plus the allowance.
        assert!((deepest + 4.7).abs() < 1e-6, "deepest {deepest}");
        // Levels: pass depth 1.5 over 4.7 mm, four equal steps.
        let mut levels: Vec<i64> = op
            .passes
            .iter()
            .flat_map(crate::Pass::points)
            .map(|q| (q.z * 1000.0).round() as i64)
            .collect();
        levels.sort_unstable();
        levels.dedup();
        let flat_levels: Vec<i64> = levels
            .iter()
            .copied()
            .filter(|&z| {
                points(&op).any(|(a, b)| {
                    (a.z * 1000.0).round() as i64 == z
                        && (b.z * 1000.0).round() as i64 == z
                        && det::hypot(a.x - b.x, a.y - b.y) > 0.05
                        && (a.z - b.z).abs() < 1e-9
                })
            })
            .collect();
        assert_eq!(flat_levels, vec![-4700, -3525, -2350, -1175]);
    }

    #[test]
    fn roughing_clears_the_background() {
        // Ported from Carvepath's test of the same name (tests/relief.rs): simulate an end mill
        // over the background; everything outside the dome's footprint (grown by the tool and
        // allowance) must come down to the floor.
        let hm = dome();
        let p = RoughSpec {
            tool: flat(3.0),
            stepdown: 2.0,
            stepover: 0.4,
            allowance: 0.3,
            ..Default::default()
        };
        let op = roughing(&hm, &p).unwrap();
        let r = p.tool.radius();
        let mut stock = vec![0.0f64; hm.z.len()];
        for (a, b) in points(&op) {
            let len = det::hypot(b.x - a.x, b.y - a.y);
            let n = (len / 0.05).ceil().max(1.0) as usize;
            for k in 0..=n {
                let t = k as f64 / n as f64;
                let q = [
                    a.x + (b.x - a.x) * t,
                    a.y + (b.y - a.y) * t,
                    a.z + (b.z - a.z) * t,
                ];
                let (ci, cj) = (
                    ((q[0] - hm.x0) / hm.d).round() as i64,
                    ((q[1] - hm.y0) / hm.d).round() as i64,
                );
                let k = (r / hm.d).ceil() as i64;
                for dj in -k..=k {
                    for di in -k..=k {
                        let (i, j) = (ci + di, cj + dj);
                        if i < 0
                            || j < 0
                            || i >= hm.nx as i64
                            || j >= hm.ny as i64
                            || hm.d * ((di * di + dj * dj) as f64).sqrt() > r
                        {
                            continue;
                        }
                        let s = &mut stock[j as usize * hm.nx + i as usize];
                        *s = s.min(q[2]);
                    }
                }
            }
        }
        let mut worst: f64 = 0.0;
        for j in 0..hm.ny {
            for i in 0..hm.nx {
                let (x, y) = (hm.x(i), hm.y(j));
                let from_centre = det::hypot(x - 15.0, y - 15.0);
                if from_centre > 10.0 + 0.3 + 1.0 && x > 1.0 && y > 1.0 && x < 29.0 && y < 29.0 {
                    worst = worst.max(stock[j * hm.nx + i] - (-5.0 + 0.3));
                }
            }
        }
        assert!(
            worst < 0.01,
            "background left {worst} mm above floor + allowance"
        );
    }

    #[test]
    fn finishing_follows_the_surface() {
        // Ported from Carvepath's test of the same name (tests/relief.rs).
        let hm = dome();
        let p = FinishSpec {
            tool: ball(3.0),
            stepover: 0.1,
            ..Default::default()
        };
        let op = finishing(&hm, &p).unwrap();
        assert_eq!(op.passes.len(), 1);
        let mut worst_low: f64 = 0.0;
        let mut worst_high: f64 = 0.0;
        for (a, b) in points(&op) {
            for k in 0..=4 {
                let t = f64::from(k) / 4.0;
                let q = [
                    a.x + (b.x - a.x) * t,
                    a.y + (b.y - a.y) * t,
                    a.z + (b.z - a.z) * t,
                ];
                let want = true_tip(&hm, &p.tool, 0.0, q[0], q[1]);
                worst_low = worst_low.max(want - q[2]);
                worst_high = worst_high.max(q[2] - want);
            }
        }
        assert!(worst_low < 0.01, "cuts {worst_low} mm into the surface");
        assert!(worst_high < 0.1, "stays {worst_high} mm above the surface");
        // Lines 0.3 mm apart over 30 mm: 101 of them.
        let ys: BTreeSet<i64> = op.passes[0]
            .points()
            .map(|q| (q.y * 1000.0).round() as i64)
            .filter(|y| y % 300 == 0)
            .collect();
        assert!(ys.len() >= 101, "{} lines", ys.len());
        let xy = finishing(
            &hm,
            &FinishSpec {
                direction: RasterDir::Xy,
                ..p.clone()
            },
        )
        .unwrap();
        assert_eq!(xy.passes.len(), 2);
    }

    /// A block that fills its map, as a body's map does (the map ends at the body's box): top at
    /// -2 over 20 x 20 mm, sides dropping to the floor at -8 just outside the map.
    fn block_filling_its_map() -> Heightmap {
        Heightmap {
            nx: 201,
            ny: 201,
            x0: 0.0,
            y0: 0.0,
            d: 0.1,
            floor: -8.0,
            z: vec![-2.0; 201 * 201],
        }
    }

    /// Where the tool's centre goes while cutting, and the deepest cut with the centre just
    /// past `band` mm (the tool's reach) outside the map, where the tool no longer touches the
    /// block.
    fn reach(op: &Toolpath, band: f64) -> ([f64; 4], f64) {
        let mut b = [f64::MAX, f64::MIN, f64::MAX, f64::MIN];
        let mut outside = 0.0_f64;
        for m in op
            .passes
            .iter()
            .flat_map(|p| p.moves.iter())
            .filter(|m| !m.rapid && m.to.z < 0.0)
        {
            let (x, y, z) = (m.to.x, m.to.y, m.to.z);
            b = [b[0].min(x), b[1].max(x), b[2].min(y), b[3].max(y)];
            if (-(band + 1.0)..-(band + 1e-6)).contains(&x) && (0.0..=20.0).contains(&y) {
                outside = outside.min(z);
            }
        }
        (b, outside)
    }

    #[test]
    fn a_bodys_sides_are_cut_down_to_the_floor_all_round() {
        // Ported from Carvepath's test of the same name (tests/relief.rs, v0.1.5's border fix).
        // Upstream went through its job's `compute_relief`, which grew the map; here the map is
        // grown with `bordered_for`, the same margin, as the feature crate will.
        let hm = block_filling_its_map();
        let finish = FinishSpec {
            tool: ball(3.175),
            stepover: 0.1,
            ..Default::default()
        };
        let rough = RoughSpec {
            tool: flat(6.35),
            stepdown: 3.0,
            stepover: 0.4,
            allowance: 0.3,
            ..Default::default()
        };
        let ops = [
            (
                "finishing",
                finishing(
                    &hm.bordered_for(&finish.tool, finish.allowance).unwrap(),
                    &finish,
                )
                .unwrap(),
                1.5875,
                -8.0,
            ),
            (
                "roughing",
                roughing(
                    &hm.bordered_for(&rough.tool, rough.allowance).unwrap(),
                    &rough,
                )
                .unwrap(),
                3.175 + 0.3,
                -7.7,
            ),
        ];
        for (name, op, r, depth) in ops {
            let ([x0, x1, y0, y1], outside) = reach(&op, r);
            // The centre goes at least a tool radius (and the allowance) past the box on every
            // side.
            for (got, want) in [(x0, -r), (-x1, -20.0 - r), (y0, -r), (-y1, -20.0 - r)] {
                assert!(got <= want + 1e-9, "{name}: reaches {got}, needs {want}");
            }
            // Beside the block the tool comes down to the floor (plus the allowance), so its
            // side is cut.
            assert!(
                (outside - depth).abs() < 1e-6,
                "{name}: deepest beside the block {outside}"
            );
            // And it never cuts into the block: over the block's middle it stays on the top
            // (plus the allowance).
            let top = depth + 6.0;
            for q in op
                .passes
                .iter()
                .flat_map(crate::Pass::points)
                .filter(|q| (5.0..=15.0).contains(&q.x) && (5.0..=15.0).contains(&q.y))
            {
                assert!(q.z >= top - 1e-6, "{name}: into the block at {q:?}");
            }
        }
    }

    #[test]
    fn hostile_parameters_and_maps_are_refused() {
        // Not ported: Carvepath never tested its 3D refusals. Upstream's messages for its own
        // checks; the crate's for the finiteness, the cutter's shape and the map.
        let hm = dome();
        let rough = |p: RoughSpec| roughing(&hm, &p).map(|_| ()).unwrap_err().to_string();
        let finish = |p: FinishSpec| finishing(&hm, &p).map(|_| ()).unwrap_err().to_string();
        for d in [0.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                rough(RoughSpec {
                    tool: flat(d),
                    ..Default::default()
                }),
                "3D roughing: tool diameter must be above 0"
            );
            assert_eq!(
                finish(FinishSpec {
                    tool: ball(d),
                    ..Default::default()
                }),
                "3D finishing: tool diameter must be above 0"
            );
        }
        let bad_bull = Cutter {
            diameter: 3.0,
            shape: CutterShape::Bull {
                corner_radius: f64::NAN,
            },
        };
        assert_eq!(
            finish(FinishSpec {
                tool: bad_bull,
                ..Default::default()
            }),
            "3D finishing: the corner radius must be between 0 and the tool's radius"
        );
        for so in [0.0, 1.5, f64::NAN] {
            assert_eq!(
                rough(RoughSpec {
                    stepover: so,
                    ..Default::default()
                }),
                "stepover must be a fraction of the diameter, above 0 and at most 1"
            );
            assert_eq!(
                finish(FinishSpec {
                    stepover: so,
                    ..Default::default()
                }),
                "stepover must be a fraction of the diameter, above 0 and at most 1"
            );
        }
        for sd in [0.0, -1.0, f64::NAN] {
            assert_eq!(
                rough(RoughSpec {
                    stepdown: sd,
                    ..Default::default()
                }),
                "stepdown (pass depth) must be above 0"
            );
        }
        assert_eq!(
            rough(RoughSpec {
                allowance: -0.1,
                ..Default::default()
            }),
            "allowance can't be negative"
        );
        let not_finite =
            "the allowance, step-down, ramp angle and tolerance must be finite numbers";
        for p in [
            RoughSpec {
                allowance: f64::INFINITY,
                ..Default::default()
            },
            RoughSpec {
                stepdown: f64::INFINITY,
                ..Default::default()
            },
            RoughSpec {
                ramp_angle_deg: f64::NAN,
                ..Default::default()
            },
        ] {
            assert_eq!(rough(p), not_finite);
        }
        for p in [
            FinishSpec {
                allowance: f64::INFINITY,
                ..Default::default()
            },
            FinishSpec {
                tolerance: f64::INFINITY,
                ..Default::default()
            },
            FinishSpec {
                tolerance: f64::NAN,
                ..Default::default()
            },
        ] {
            assert_eq!(finish(p), not_finite);
        }
        let broken = Heightmap { d: 0.0, ..dome() };
        assert!(matches!(
            roughing(&broken, &RoughSpec::default()),
            Err(ReliefOpError::Map(_))
        ));
        assert!(matches!(
            finishing(&broken, &FinishSpec::default()),
            Err(ReliefOpError::Map(_))
        ));
        // Nothing below the top: a map at the stock top with any allowance.
        let level = Heightmap::from_fn(11, 11, 0.0, 0.0, 1.0, |_, _| 0.0);
        assert_eq!(
            roughing(&level, &RoughSpec::default()),
            Err(ReliefOpError::NothingBelowTop)
        );
    }
}
