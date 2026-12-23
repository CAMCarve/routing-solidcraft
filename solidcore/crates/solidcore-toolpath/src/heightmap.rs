//! Height maps: a model sampled from above on a regular grid, and the maps the 3D operations
//! derive from it — grown by a border past the body, compensated for the cutter's shape, and
//! made safe between samples.
//!
//! The model is sampled from above, so anything a 3-axis tool can't reach (undercuts) is simply
//! bridged over. Places where the model has no surface count as its lowest point: the
//! background a relief sits on. Toolpath coordinates: machine XY in mm, Z0 = top of the stock,
//! cutting down into negative Z. The model's top sits at Z0 (less `top_offset`).
//!
//! How a body is sampled is decision #2 (`docs/DECISIONS.md` in CAMCarve/routing): the kernel's
//! exact ray fire (`solidcore-ops` `Body::fire_rays`), not the display mesh. This crate sits
//! below the kernel, so it takes the samples as numbers: [`ReliefSource::grid`] says where to
//! sample, the caller fires a ray straight down at each [`GridSpec::point`], and
//! [`ReliefSource::heightmap`] places what came back.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/relief.rs` (`ReliefSource`, `GridSpec`,
//! `MAX_SAMPLES`, `Heightmap`) and `crates/engine/src/setup.rs` (`model_depth`, `lower_model`),
//! and the border margin of `crates/engine/src/job.rs` (`compute_relief`).
//!
//! | Rust                         | Upstream                                  |
//! |------------------------------|-------------------------------------------|
//! | [`ReliefSource`]             | `ReliefSource` (`check`, `grid`, `heightmap`) |
//! | [`GridSpec`]                 | `GridSpec`                                |
//! | [`MAX_SAMPLES`]              | `MAX_SAMPLES`                             |
//! | [`Heightmap`]                | `Heightmap`                               |
//! | [`Heightmap::bordered_for`]  | `compute_relief`'s `border`               |
//! | [`Heightmap::model_depth`]   | `setup::model_depth`                      |
//! | [`Heightmap::lower`]         | `setup::lower_model`                      |
//!
//! Deviations: upstream's `[f64; 2]`/`[f64; 3]` points are [`Vec2`]/`[f64; 3]` boxes, and its
//! `Tool` is a [`Cutter`]. The grid is read through `.get()` (the crate denies direct
//! indexing); a point off the grid is the floor, as upstream's `at` made it. Guards where
//! upstream overflowed, hung or produced non-finite moves: [`ReliefSource::check`] and
//! [`ReliefSource::grid`] refuse values that are not finite (an infinite scale or box passed
//! `> 0` and sized the grid from infinities); [`Heightmap::with_border`] gives `None` for a
//! margin that is not finite or a grid whose size overflows (upstream's `ceil() as usize`
//! turned an infinite margin into `usize::MAX` and overflowed `nx + 2k`);
//! [`ReliefSource::grid`] refuses a resolution too small to coarsen to [`MAX_SAMPLES`] (a
//! subnormal one, which `res * 1.1` leaves unchanged, so the loop would never end; upstream's
//! `inf as usize + 1` overflowed there); and
//! [`Heightmap::check`] is the shape the operations require of a map built by hand (its fields
//! are public, as upstream's were). Upstream's `compute_relief` grew the map inline before each
//! 3D operation; [`Heightmap::bordered_for`] is that margin, so the feature crate (P2) applies
//! v0.1.5's fix by calling it. Upstream's `gap_for_map` reads the Job Setup's model position
//! (P2.1's) and is not ported here; [`Heightmap::model_depth`] and [`Heightmap::lower`] are the
//! maths it uses. The formulas, the tiling, the kernel's sort and early exit, and the
//! tolerances are upstream's otherwise.

use cad_geom::det;
use cad_values::{Vec2, Vec3};

use super::cutter::{Cutter, CutterShape};
use super::turn::TurnOver;
use super::{Move, Pass, Toolpath};

/// The most samples a model is read at.
pub const MAX_SAMPLES: usize = 1_500_000;

/// How the model is placed in the stock.
#[derive(Debug, Clone, PartialEq)]
pub struct ReliefSource {
    /// Scale applied to the model in X, Y and Z, about its lowest XY corner.
    pub scale: f64,
    /// Extra scale on Z only (a flatter or deeper relief).
    pub z_scale: f64,
    /// How far below the stock top the model's highest point sits, mm.
    pub top_offset: f64,
    /// Height-map spacing in toolpath mm (0: chosen from the size and tool: about 600 samples
    /// across, no finer than a 24th of the tool).
    pub resolution: f64,
    /// With an automatic resolution: samples across, relative to the standard 600 (the job's
    /// modelling resolution).
    pub detail: f64,
}

impl Default for ReliefSource {
    /// Upstream's `ReliefSource::default()`.
    fn default() -> Self {
        ReliefSource {
            scale: 1.0,
            z_scale: 1.0,
            top_offset: 0.0,
            resolution: 0.0,
            detail: 1.0,
        }
    }
}

/// Where to sample the model: points (x0 + i d, y0 + j d), model coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridSpec {
    /// Samples along X.
    pub nx: usize,
    /// Samples along Y.
    pub ny: usize,
    /// The first sample's X.
    pub x0: f64,
    /// The first sample's Y.
    pub y0: f64,
    /// The spacing.
    pub d: f64,
}

impl GridSpec {
    /// How many samples.
    pub fn count(&self) -> usize {
        self.nx.saturating_mul(self.ny)
    }

    /// Sample point `k` (row-major from the bottom row), model coordinates.
    pub fn point(&self, k: usize) -> Vec2 {
        let nx = self.nx.max(1);
        Vec2::new(
            self.x0 + (k % nx) as f64 * self.d,
            self.y0 + (k / nx) as f64 * self.d,
        )
    }
}

/// Why a model could not be placed or sampled. Each message is upstream's, verbatim, except
/// where noted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReliefError {
    /// The scale or the Z scale is not above 0.
    ScaleNotPositive,
    /// The top offset is negative.
    TopOffsetNegative,
    /// The resolution is negative.
    ResolutionNegative,
    /// The model's box has no extent in X or Y.
    NoExtent,
    /// A quantity is not a finite number (the crate's own: upstream let infinities through).
    NotFinite,
    /// The samples do not match the grid: how many came, and the grid's size.
    SampleCount {
        /// Samples given.
        got: usize,
        /// The grid's columns.
        nx: usize,
        /// The grid's rows.
        ny: usize,
    },
    /// No sample met the model.
    NoHits,
    /// The resolution is too fine to coarsen to the sample cap: a subnormal number (the crate's
    /// own: upstream overflowed).
    ResolutionTooFine,
}

impl std::fmt::Display for ReliefError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReliefError::ScaleNotPositive => f.write_str("scale and z_scale must be above 0"),
            ReliefError::TopOffsetNegative => f.write_str("top_offset can't be negative"),
            ReliefError::ResolutionNegative => f.write_str("resolution can't be negative"),
            ReliefError::NoExtent => f.write_str("the model has no extent in X or Y"),
            ReliefError::NotFinite => {
                f.write_str("the model's box, placement and tool must be finite numbers")
            }
            ReliefError::SampleCount { got, nx, ny } => {
                write!(f, "{got} samples for a {nx}x{ny} grid")
            }
            ReliefError::NoHits => f.write_str("no ray from above met the model"),
            ReliefError::ResolutionTooFine => {
                f.write_str("the resolution is too fine to sample at")
            }
        }
    }
}

impl std::error::Error for ReliefError {}

impl ReliefSource {
    /// Upstream's `check`, plus the finiteness of every quantity.
    // The checks below are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
    // would not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn check(&self) -> Result<(), ReliefError> {
        if !(self.scale > 0.0) || !(self.z_scale > 0.0) {
            return Err(ReliefError::ScaleNotPositive);
        }
        if self.top_offset < 0.0 {
            return Err(ReliefError::TopOffsetNegative);
        }
        if self.resolution < 0.0 {
            return Err(ReliefError::ResolutionNegative);
        }
        if ![
            self.scale,
            self.z_scale,
            self.top_offset,
            self.resolution,
            self.detail,
        ]
        .iter()
        .all(|v| v.is_finite())
        {
            return Err(ReliefError::NotFinite);
        }
        Ok(())
    }

    /// The box the cut model fills, from the model's own: scaled about its lower-left corner as it
    /// lies for the cut, which for a model turned over by `turn` is another corner of it as drawn.
    /// Where [`ReliefSource::heightmap`] puts it.
    pub fn footprint(
        &self,
        min: [f64; 3],
        max: [f64; 3],
        turn: Option<TurnOver>,
    ) -> ([f64; 3], [f64; 3]) {
        let turned = |(min, max)| turn.map_or((min, max), |t| t.bounds(min, max));
        let (lo, hi): ([f64; 3], [f64; 3]) = turned((min, max));
        let wide = |lo: f64, hi: f64| lo + (hi - lo) * self.scale;
        turned((lo, [wide(lo[0], hi[0]), wide(lo[1], hi[1]), hi[2]]))
    }

    /// The sampling grid over the model's box (model coordinates), fine enough for
    /// `tool_diameter` (toolpath mm).
    pub fn grid(
        &self,
        min: [f64; 3],
        max: [f64; 3],
        tool_diameter: f64,
    ) -> Result<GridSpec, ReliefError> {
        self.check()?;
        if !(min.iter().chain(&max).all(|v| v.is_finite()) && tool_diameter.is_finite()) {
            return Err(ReliefError::NotFinite);
        }
        let (w, h) = (max[0] - min[0], max[1] - min[1]);
        if !(w > 0.0 && h > 0.0) {
            return Err(ReliefError::NoExtent);
        }
        let extent = w.max(h) * self.scale;
        if !extent.is_finite() {
            return Err(ReliefError::NotFinite);
        }
        let mut res = if self.resolution > 0.0 {
            self.resolution
        } else {
            // About 600 samples across the model, but no finer than a 24th of the tool: detail
            // smaller than that is beyond the tool, and the tool's reach in samples sets the
            // cost.
            let k = if self.detail > 0.0 { self.detail } else { 1.0 };
            (extent / (600.0 * k))
                .max(tool_diameter / (24.0 * k))
                .max(0.02)
        };
        // Keep the sample count bounded.
        let count = |res: f64| {
            ((w * self.scale / res).floor() + 1.0) * ((h * self.scale / res).floor() + 1.0)
        };
        while count(res) > MAX_SAMPLES as f64 {
            // A subnormal resolution doesn't grow when multiplied by 1.1 (5e-324 * 1.1 is
            // 5e-324): refuse rather than loop for ever.
            let next = res * 1.1;
            if next <= res {
                return Err(ReliefError::ResolutionTooFine);
            }
            res = next;
        }
        let d = res / self.scale;
        let nx = (w / d).floor() as usize + 1;
        let ny = (h / d).floor() as usize + 1;
        // Centre the grid on the box.
        let x0 = min[0] + (w - (nx - 1) as f64 * d) / 2.0;
        let y0 = min[1] + (h - (ny - 1) as f64 * d) / 2.0;
        Ok(GridSpec { nx, ny, x0, y0, d })
    }

    /// Turn samples (model Z of the top surface, `None` where there is none) into a height map
    /// in toolpath coordinates. A sample that is not finite counts as the top (it leaves
    /// material rather than cutting where nothing is known), or the floor for −∞.
    pub fn heightmap(
        &self,
        g: &GridSpec,
        min: [f64; 3],
        max: [f64; 3],
        samples: &[Option<f64>],
    ) -> Result<Heightmap, ReliefError> {
        self.check()?;
        if !min.iter().chain(&max).all(|v| v.is_finite()) {
            return Err(ReliefError::NotFinite);
        }
        if samples.len() != g.count() {
            return Err(ReliefError::SampleCount {
                got: samples.len(),
                nx: g.nx,
                ny: g.ny,
            });
        }
        let top = max[2];
        let zs = self.scale * self.z_scale;
        // `f64::min` returns the other operand for a NaN, so a NaN sample is the top.
        let map = |mz: f64| (mz.min(top) - top) * zs - self.top_offset;
        let floor = map(min[2]);
        let z: Vec<f64> = samples
            .iter()
            .map(|s| s.map_or(floor, |mz| map(mz).max(floor)))
            .collect();
        let hits = samples.iter().filter(|s| s.is_some()).count();
        if hits == 0 {
            return Err(ReliefError::NoHits);
        }
        Ok(Heightmap {
            nx: g.nx,
            ny: g.ny,
            x0: min[0] + (g.x0 - min[0]) * self.scale,
            y0: min[1] + (g.y0 - min[1]) * self.scale,
            d: g.d * self.scale,
            floor,
            z,
        })
    }
}

/// The most moves a projected toolpath may have ([`Heightmap::project`]).
pub const MAX_PROJECTED_MOVES: usize = 1 << 24;

/// Heights on a regular grid: `z[j * nx + i]` at `(x0 + i d, y0 + j d)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Heightmap {
    /// Columns.
    pub nx: usize,
    /// Rows.
    pub ny: usize,
    /// The first column's X.
    pub x0: f64,
    /// The first row's Y.
    pub y0: f64,
    /// The spacing.
    pub d: f64,
    /// The background height, also used outside the grid.
    pub floor: f64,
    /// The heights, row-major from the bottom row.
    pub z: Vec<f64>,
}

/// Why a [`Heightmap`] is not one the operations can use (the crate's own: upstream's maps
/// were only ever built by its own code).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapError;

impl std::fmt::Display for MapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "the height map needs at least one sample, a positive spacing, as many heights as \
             samples, and finite numbers throughout",
        )
    }
}

impl std::error::Error for MapError {}

impl Heightmap {
    /// A map of `f(x, y)` at every grid point; the floor is its lowest value.
    pub fn from_fn(
        nx: usize,
        ny: usize,
        x0: f64,
        y0: f64,
        d: f64,
        f: impl Fn(f64, f64) -> f64,
    ) -> Heightmap {
        let mut z = Vec::with_capacity(nx.saturating_mul(ny));
        for j in 0..ny {
            for i in 0..nx {
                z.push(f(x0 + i as f64 * d, y0 + j as f64 * d));
            }
        }
        let floor = z.iter().copied().fold(f64::MAX, f64::min);
        Heightmap {
            nx,
            ny,
            x0,
            y0,
            d,
            floor,
            z,
        }
    }

    /// Whether the operations can use this map: at least one sample, a positive finite
    /// spacing, one height per sample, and finite numbers throughout.
    pub fn check(&self) -> Result<(), MapError> {
        let ok = self.nx >= 1
            && self.ny >= 1
            && self.nx.checked_mul(self.ny) == Some(self.z.len())
            && self.d > 0.0
            && [self.d, self.x0, self.y0, self.floor]
                .iter()
                .all(|v| v.is_finite())
            && self.x_max().is_finite()
            && self.y_max().is_finite()
            && self.z.iter().all(|v| v.is_finite());
        if ok {
            Ok(())
        } else {
            Err(MapError)
        }
    }

    /// Column `i`'s X.
    pub fn x(&self, i: usize) -> f64 {
        self.x0 + i as f64 * self.d
    }

    /// Row `j`'s Y.
    pub fn y(&self, j: usize) -> f64 {
        self.y0 + j as f64 * self.d
    }

    /// The last column's X.
    pub fn x_max(&self) -> f64 {
        self.x(self.nx.saturating_sub(1))
    }

    /// The last row's Y.
    pub fn y_max(&self) -> f64 {
        self.y(self.ny.saturating_sub(1))
    }

    /// The height at grid point `(i, j)`; the floor off the grid.
    pub(crate) fn at(&self, i: i64, j: i64) -> f64 {
        if i < 0 || j < 0 || i >= self.nx as i64 || j >= self.ny as i64 {
            return self.floor;
        }
        self.z
            .get(j as usize * self.nx + i as usize)
            .copied()
            .unwrap_or(self.floor)
    }

    /// The lowest height on the grid.
    pub fn lowest(&self) -> f64 {
        self.z.iter().copied().fold(f64::MAX, f64::min)
    }

    /// How deep the model goes below the material top (its deepest point, the floor included),
    /// mm (upstream's `setup::model_depth`).
    pub fn model_depth(&self) -> f64 {
        self.z
            .iter()
            .copied()
            .chain(std::iter::once(self.floor))
            .map(|z| -z)
            .fold(0.0, f64::max)
    }

    /// Lower the model by `dz`, mm (upstream's `setup::lower_model`).
    pub fn lower(&mut self, dz: f64) {
        for z in &mut self.z {
            *z -= dz;
        }
        self.floor -= dz;
    }

    /// The map grown by a border at least `margin` mm wide on every side, at the floor height.
    /// A body's map ends at the body's box, so without one the tool's centre never leaves the
    /// box and its far side can't come down beside the body: a band as wide as the tool's
    /// radius is left standing round the body's sides (v0.1.5's fix). `None` for a margin that
    /// is not finite or a grid whose size would overflow.
    pub fn with_border(&self, margin: f64) -> Option<Heightmap> {
        if !(margin.is_finite() && self.d > 0.0) {
            return None;
        }
        let kf = (margin.max(0.0) / self.d).ceil();
        if kf >= MAX_SAMPLES as f64 {
            return None;
        }
        let k = kf as usize;
        if k == 0 {
            return Some(self.clone());
        }
        let nx = self.nx.checked_add(k.checked_mul(2)?)?;
        let ny = self.ny.checked_add(k.checked_mul(2)?)?;
        let mut z = vec![self.floor; nx.checked_mul(ny)?];
        if self.nx > 0 {
            for (j, row) in self.z.chunks(self.nx).enumerate() {
                let at = (j + k) * nx + k;
                if let Some(dst) = z.get_mut(at..at + row.len()) {
                    dst.copy_from_slice(row);
                }
            }
        }
        let shift = k as f64 * self.d;
        Some(Heightmap {
            nx,
            ny,
            x0: self.x0 - shift,
            y0: self.y0 - shift,
            d: self.d,
            floor: self.floor,
            z,
        })
    }

    /// The map grown for a 3D operation with `cutter` leaving `allowance`: the tool runs past
    /// the body's box, so its edge comes down beside the body and cuts the body's sides to the
    /// floor. Its reach (radius and allowance) only touches the body's edge; another radius
    /// gives roughing a band of floor wide enough to clear round it (upstream's
    /// `compute_relief` border: the diameter, the allowance and two samples).
    pub fn bordered_for(&self, cutter: &Cutter, allowance: f64) -> Option<Heightmap> {
        self.with_border(cutter.diameter + allowance.max(0.0) + 2.0 * self.d)
    }

    /// Where the tool's tip may go: at each grid point, the lowest tip height at which the tool
    /// (grown by `allowance`) doesn't cut into the surface.
    #[must_use]
    pub fn compensate(&self, tool: &Cutter, allowance: f64) -> Heightmap {
        // Never told to stop, so there always is one.
        self.compensate_until(tool, allowance, &|| false)
            .unwrap_or_else(|| self.clone())
    }

    /// [`Heightmap::compensate`], asking `stop` before each row whether to go on: `None` once it
    /// says so. A fine map under a wide tool takes seconds.
    #[must_use]
    pub fn compensate_until(
        &self,
        tool: &Cutter,
        allowance: f64,
        stop: &dyn Fn() -> bool,
    ) -> Option<Heightmap> {
        const T: usize = 8;
        let r = tool.radius();
        let a = allowance.max(0.0);
        let reach = r + a;
        let k = (reach / self.d).ceil() as i64;
        // The tool's offsets: (di, dj, lift), the tip's height above a surface point at that
        // offset when the tool touches it.
        let mut kernel: Vec<(i64, i64, f64)> = Vec::new();
        for dj in -k..=k {
            for di in -k..=k {
                let dist = self.d * ((di * di + dj * dj) as f64).sqrt();
                if dist > reach + 1e-9 {
                    continue;
                }
                let lift = match tool.shape {
                    CutterShape::Ball => (reach * reach - dist * dist).max(0.0).sqrt() - r,
                    // Any other profile: the exact shape, grown by the allowance (sampled).
                    CutterShape::Bull { .. }
                    | CutterShape::TaperedBall { .. }
                    | CutterShape::VBit { .. } => {
                        if a <= 1e-9 {
                            -tool.profile_height(dist)
                        } else {
                            let (lo, hi) = ((dist - a).max(0.0), (dist + a).min(r));
                            let n = 24;
                            (0..=n)
                                .map(|k| lo + (hi - lo) * f64::from(k) / f64::from(n))
                                .map(|q| {
                                    let u = dist - q;
                                    -tool.profile_height(q) + (a * a - u * u).max(0.0).sqrt()
                                })
                                .fold(f64::MIN, f64::max)
                        }
                    }
                    CutterShape::Flat => {
                        if dist <= r {
                            a
                        } else {
                            let u = dist - r;
                            (a * a - u * u).max(0.0).sqrt()
                        }
                    }
                };
                kernel.push((di, dj, lift));
            }
        }
        kernel.sort_by(|p, q| q.2.total_cmp(&p.2));
        // Highest point per T x T tile, to stop early where nothing nearby is high.
        let (tx, ty) = (self.nx.div_ceil(T), self.ny.div_ceil(T));
        let mut tile = vec![f64::MIN; tx * ty];
        for (n, &zv) in self.z.iter().enumerate() {
            let (i, j) = (n % self.nx.max(1), n / self.nx.max(1));
            if let Some(t) = tile.get_mut((j / T) * tx + i / T) {
                *t = t.max(zv);
            }
        }
        let kt = (k.max(0) as usize).div_ceil(T) + 1;
        let mut out = vec![0.0; self.z.len()];
        for (n, slot) in out.iter_mut().enumerate() {
            let (i, j) = (n % self.nx.max(1), n / self.nx.max(1));
            if i == 0 && stop() {
                return None;
            }
            let (ti, tj) = (i / T, j / T);
            let mut near = self.floor;
            for b in tj.saturating_sub(kt)..(tj + kt + 1).min(ty) {
                for c in ti.saturating_sub(kt)..(ti + kt + 1).min(tx) {
                    if let Some(&t) = tile.get(b * tx + c) {
                        near = near.max(t);
                    }
                }
            }
            let mut best = f64::MIN;
            for &(di, dj, lift) in &kernel {
                if near + lift <= best {
                    break;
                }
                best = best.max(self.at(i as i64 + di, j as i64 + dj) + lift);
            }
            *slot = best;
        }
        Some(Heightmap {
            z: out,
            floor: self.floor + a,
            ..self.clone()
        })
    }

    /// Each point raised to the highest of its 3x3 neighbourhood. Paths built on this stay clear
    /// of the surface between samples too (on a steep wall, a cell's width of material is left
    /// rather than cut).
    #[must_use]
    pub fn dilated(&self) -> Heightmap {
        let mut out = self.z.clone();
        for (n, slot) in out.iter_mut().enumerate() {
            let (i, j) = ((n % self.nx.max(1)) as i64, (n / self.nx.max(1)) as i64);
            let mut m = f64::MIN;
            for dj in -1..=1 {
                for di in -1..=1 {
                    m = m.max(self.at(i + di, j + dj));
                }
            }
            *slot = m;
        }
        Heightmap {
            z: out,
            ..self.clone()
        }
    }

    /// Raised where the surface bends down between samples (a ridge, a wall's top edge): each
    /// point is lifted to where the slopes of its neighbours on either side, carried on, would
    /// put it, but never above its 3x3 neighbourhood. Straight slopes and hollows are unchanged,
    /// so interpolating between points doesn't cut under the true surface's crests.
    #[must_use]
    pub fn crest_safe(&self) -> Heightmap {
        let (nx, ny) = (self.nx as i64, self.ny as i64);
        let mut out = self.z.clone();
        for (n, slot) in out.iter_mut().enumerate() {
            let (i, j) = ((n % self.nx.max(1)) as i64, (n / self.nx.max(1)) as i64);
            let here = self.at(i, j);
            let mut z = here;
            let mut cap = f64::MIN;
            for dj in -1..=1 {
                for di in -1..=1 {
                    cap = cap.max(self.at(i + di, j + dj));
                }
            }
            for (di, dj) in [
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (-1, -1),
                (1, -1),
                (-1, 1),
            ] {
                let (i2, j2) = (i + 2 * di, j + 2 * dj);
                if i2 < 0 || j2 < 0 || i2 >= nx || j2 >= ny {
                    continue;
                }
                z = z.max(2.0 * self.at(i + di, j + dj) - self.at(i2, j2));
            }
            *slot = z.min(cap).max(here);
        }
        Heightmap {
            z: out,
            ..self.clone()
        }
    }

    /// A flat toolpath laid onto this surface (CAMCarve/routing#81): every cutting move as far
    /// below the surface under it as it was below the material's top, its depths measured from
    /// the surface. A cutting move is split at the map's spacing, so it follows the surface
    /// between its ends; one that follows a rapid (a plunge) is shifted at its end alone. Rapids
    /// are left as they were: they are above the material's top, and the surface is not above it.
    /// `None` when the split moves would be more than [`MAX_PROJECTED_MOVES`].
    pub fn project(&self, t: &Toolpath) -> Option<Toolpath> {
        let step = self.d.max(1e-3);
        let mut count = 0usize;
        let mut passes = Vec::with_capacity(t.passes.len());
        for pass in &t.passes {
            let mut moves = Vec::with_capacity(pass.moves.len());
            // The previous move as it was, and whether it was a rapid.
            let mut prev: Option<(Vec3, bool)> = None;
            for m in &pass.moves {
                let on = |q: Vec3| Vec3::new(q.x, q.y, q.z + self.sample(q.x, q.y));
                match (m.rapid, prev) {
                    (true, _) => moves.push(*m),
                    (false, Some((a, false))) => {
                        let b = m.to;
                        let len = det::hypot(b.x - a.x, b.y - a.y);
                        let n = ((len / step).ceil() as usize).max(1);
                        count = count.saturating_add(n);
                        if count > MAX_PROJECTED_MOVES {
                            return None;
                        }
                        for i in 1..=n {
                            let f = i as f64 / n as f64;
                            moves.push(Move {
                                to: on(Vec3::new(
                                    a.x + (b.x - a.x) * f,
                                    a.y + (b.y - a.y) * f,
                                    a.z + (b.z - a.z) * f,
                                )),
                                rapid: false,
                            });
                        }
                    }
                    (false, _) => moves.push(Move {
                        to: on(m.to),
                        rapid: false,
                    }),
                }
                prev = Some((m.to, m.rapid));
            }
            passes.push(Pass { moves });
        }
        Some(Toolpath {
            passes,
            ..t.clone()
        })
    }

    /// Height at any point, interpolated (the floor outside the grid).
    pub fn sample(&self, x: f64, y: f64) -> f64 {
        let fx = (x - self.x0) / self.d;
        let fy = (y - self.y0) / self.d;
        let (i, j) = (fx.floor() as i64, fy.floor() as i64);
        let (tx, ty) = (fx - i as f64, fy - j as f64);
        let a = self.at(i, j) * (1.0 - tx) + self.at(i + 1, j) * tx;
        let b = self.at(i, j + 1) * (1.0 - tx) + self.at(i + 1, j + 1) * tx;
        a * (1.0 - ty) + b * ty
    }

    /// The highest of the four grid points around (x, y).
    pub(crate) fn sample_max(&self, x: f64, y: f64) -> f64 {
        let i = ((x - self.x0) / self.d).floor() as i64;
        let j = ((y - self.y0) / self.d).floor() as i64;
        self.at(i, j)
            .max(self.at(i + 1, j))
            .max(self.at(i, j + 1))
            .max(self.at(i + 1, j + 1))
    }
}

#[cfg(test)]
mod tests {
    use super::{Heightmap, ReliefError, ReliefSource, MAX_SAMPLES};
    use crate::cutter::{Cutter, CutterShape};
    use crate::TurnOver;

    /// The box grows from the corner the cut grows from: the lower-left one, or where that corner
    /// of the turned-over model lies as drawn, wherever the material's middle is.
    #[test]
    fn a_scaled_models_box_grows_from_the_corner_the_cut_does() {
        let source = ReliefSource {
            scale: 2.0,
            ..ReliefSource::default()
        };
        let of = |turn| {
            let (lo, hi) = source.footprint([10.0, 20.0, -5.0], [40.0, 30.0, 0.0], turn);
            [lo[0], lo[1], hi[0], hi[1]]
        };
        assert_eq!(of(None), [10.0, 20.0, 70.0, 40.0]);
        for mid in [0.0, 25.0, -8.0] {
            let end = of(Some(TurnOver::EndOverEnd { mid }));
            assert_eq!(end, [10.0, 10.0, 70.0, 30.0]);
            let side = of(Some(TurnOver::SideOverSide { mid }));
            assert_eq!(side, [-20.0, 20.0, 40.0, 40.0]);
        }
    }

    #[test]
    fn heightmap_from_samples_places_the_model() {
        // Ported from Carvepath's `heightmap_from_samples_places_the_model` (tests/relief.rs).
        let src = ReliefSource {
            scale: 2.0,
            top_offset: 0.5,
            ..Default::default()
        };
        let (min, max) = ([10.0, 20.0, 1.0], [20.0, 25.0, 3.0]);
        let g = src.grid(min, max, 3.0).unwrap();
        assert!(g.d > 0.0 && g.nx >= 2 && g.ny >= 2);
        // Model top 3 -> Z -0.5; bottom 1 -> -(2 * 2) - 0.5; no hit -> the floor.
        let samples: Vec<Option<f64>> = (0..g.count())
            .map(|k| match k % 3 {
                0 => Some(3.0),
                1 => Some(2.0),
                _ => None,
            })
            .collect();
        let hm = src.heightmap(&g, min, max, &samples).unwrap();
        assert!((hm.z[0] + 0.5).abs() < 1e-9);
        assert!((hm.z[1] + 2.5).abs() < 1e-9);
        assert!((hm.z[2] + 4.5).abs() < 1e-9 && (hm.floor + 4.5).abs() < 1e-9);
        // Scaled about the box's lowest corner.
        assert!((hm.x0 - (10.0 + (g.x0 - 10.0) * 2.0)).abs() < 1e-9);
        assert!((hm.d - g.d * 2.0).abs() < 1e-12);
        assert_eq!(
            src.heightmap(&g, min, max, &vec![None; g.count()]),
            Err(ReliefError::NoHits)
        );
    }

    #[test]
    fn a_grid_is_centred_on_the_box_and_bounded() {
        // Hand-checked: a 10 x 5 box at an explicit 0.5 mm resolution is 21 x 11 samples, the
        // grid exactly on the box; at an automatic resolution a 3 mm tool sets the spacing
        // (3/24 = 0.125 beats 10/600), so 81 x 41. A 10 km box at 0.02 mm would be far past
        // the cap, so the spacing grows until the count is under it.
        let src = ReliefSource {
            resolution: 0.5,
            ..Default::default()
        };
        let g = src.grid([0.0, 0.0, 0.0], [10.0, 5.0, 1.0], 3.0).unwrap();
        assert_eq!((g.nx, g.ny), (21, 11));
        assert!(g.x0.abs() < 1e-12 && g.y0.abs() < 1e-12);
        let g = ReliefSource::default()
            .grid([0.0, 0.0, 0.0], [10.0, 5.0, 1.0], 3.0)
            .unwrap();
        assert_eq!((g.nx, g.ny), (81, 41));
        let big = ReliefSource {
            resolution: 0.02,
            ..Default::default()
        }
        .grid([0.0, 0.0, 0.0], [1e7, 1e7, 1.0], 3.0)
        .unwrap();
        assert!(big.count() <= MAX_SAMPLES, "{}", big.count());
        let p = big.point(big.nx + 1);
        assert!((p.x - (big.x0 + big.d)).abs() < 1e-6 && (p.y - (big.y0 + big.d)).abs() < 1e-6);
    }

    #[test]
    fn bad_placements_are_refused() {
        // Upstream's messages for its checks; the finiteness is the crate's (an infinite scale
        // or box passed upstream's `> 0` and sized the grid from infinities).
        let bx = ([0.0, 0.0, 0.0], [10.0, 10.0, 1.0]);
        let refused = |src: ReliefSource| src.grid(bx.0, bx.1, 3.0).unwrap_err().to_string();
        for scale in [0.0, f64::NAN] {
            assert_eq!(
                refused(ReliefSource {
                    scale,
                    ..Default::default()
                }),
                "scale and z_scale must be above 0"
            );
        }
        assert_eq!(
            refused(ReliefSource {
                top_offset: -1.0,
                ..Default::default()
            }),
            "top_offset can't be negative"
        );
        assert_eq!(
            refused(ReliefSource {
                resolution: -1.0,
                ..Default::default()
            }),
            "resolution can't be negative"
        );
        for src in [
            ReliefSource {
                scale: f64::INFINITY,
                ..Default::default()
            },
            ReliefSource {
                resolution: f64::INFINITY,
                ..Default::default()
            },
            ReliefSource {
                scale: 1e308,
                ..Default::default()
            },
        ] {
            assert_eq!(
                refused(src),
                "the model's box, placement and tool must be finite numbers"
            );
        }
        let src = ReliefSource::default();
        assert_eq!(
            src.grid([0.0, 0.0, 0.0], [f64::INFINITY, 1.0, 1.0], 3.0),
            Err(ReliefError::NotFinite)
        );
        assert_eq!(
            src.grid([0.0, 0.0, 0.0], [10.0, 10.0, 1.0], f64::NAN),
            Err(ReliefError::NotFinite)
        );
        assert_eq!(
            src.grid([0.0, 0.0, 0.0], [0.0, 10.0, 1.0], 3.0),
            Err(ReliefError::NoExtent)
        );
        // A subnormal resolution can't be coarsened (5e-324 * 1.1 is 5e-324): refused, not a
        // hang; a tiny normal one is coarsened to the cap.
        for resolution in [5e-324, 4.0 * 5e-324] {
            assert_eq!(
                ReliefSource {
                    resolution,
                    ..Default::default()
                }
                .grid(bx.0, bx.1, 3.0),
                Err(ReliefError::ResolutionTooFine)
            );
        }
        let fine = ReliefSource {
            resolution: 1e-6,
            ..Default::default()
        }
        .grid(bx.0, bx.1, 3.0)
        .unwrap();
        assert!(
            fine.count() <= MAX_SAMPLES && fine.count() > MAX_SAMPLES / 2,
            "{}",
            fine.count()
        );
        let g = src.grid(bx.0, bx.1, 3.0).unwrap();
        assert_eq!(
            src.heightmap(&g, bx.0, bx.1, &[Some(1.0)])
                .unwrap_err()
                .to_string(),
            format!("1 samples for a {}x{} grid", g.nx, g.ny)
        );
    }

    #[test]
    fn samples_that_are_not_numbers_leave_material() {
        // The crate's own: a NaN or infinite sample is read as the model's top (it leaves
        // material rather than cutting where nothing is known), −∞ as the floor; the map never
        // holds a non-finite height.
        let src = ReliefSource::default();
        let (min, max) = ([0.0, 0.0, -4.0], [1.0, 1.0, 0.0]);
        let g = super::GridSpec {
            nx: 4,
            ny: 1,
            x0: 0.0,
            y0: 0.0,
            d: 0.25,
        };
        let s = [
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::NEG_INFINITY),
            Some(-1.0),
        ];
        let hm = src.heightmap(&g, min, max, &s).unwrap();
        assert_eq!(hm.z, vec![0.0, 0.0, -4.0, -1.0]);
        assert!(hm.check().is_ok());
    }

    #[test]
    fn a_border_grows_the_map_at_the_floor() {
        // Hand-checked: a 3 x 2 map at 0.5 mm grown by 0.8 mm gets ceil(0.8/0.5) = 2 samples
        // each side: 7 x 6, its corner shifted by 1 mm, the old heights in the middle, the
        // floor round them. A margin that is not finite gives none.
        let hm = Heightmap {
            nx: 3,
            ny: 2,
            x0: 0.0,
            y0: 0.0,
            d: 0.5,
            floor: -5.0,
            z: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
        };
        let b = hm.with_border(0.8).unwrap();
        assert_eq!((b.nx, b.ny), (7, 6));
        assert_eq!((b.x0, b.y0), (-1.0, -1.0));
        assert_eq!(b.z[2 * 7 + 2..2 * 7 + 5], [1.0, 2.0, 3.0]);
        assert_eq!(b.z[3 * 7 + 2..3 * 7 + 5], [4.0, 5.0, 6.0]);
        assert_eq!(b.z.iter().filter(|&&z| z == -5.0).count(), 42 - 6);
        assert_eq!(hm.with_border(0.0).unwrap(), hm);
        assert_eq!(hm.with_border(f64::INFINITY), None);
        assert_eq!(hm.with_border(f64::NAN), None);
        assert_eq!(hm.with_border(1e300), None);
        // The 3D operations' border: the diameter, the allowance and two samples.
        let c = Cutter {
            diameter: 3.0,
            shape: CutterShape::Ball,
        };
        let b = hm.bordered_for(&c, 0.3).unwrap();
        assert_eq!(b.nx, 3 + 2 * 9, "ceil((3 + 0.3 + 1) / 0.5) = 9 each side");
    }

    #[test]
    fn model_depth_and_lowering() {
        // Upstream's `model_depth`/`lower_model` (setup.rs): the deepest point, the floor
        // included, and the whole model moved down.
        let mut hm = Heightmap {
            nx: 2,
            ny: 1,
            x0: 0.0,
            y0: 0.0,
            d: 1.0,
            floor: -3.0,
            z: vec![-1.0, -2.0],
        };
        assert_eq!(hm.model_depth(), 3.0);
        hm.lower(0.5);
        assert_eq!((hm.z.clone(), hm.floor), (vec![-1.5, -2.5], -3.5));
        assert_eq!(hm.model_depth(), 3.5);
    }

    #[test]
    fn a_malformed_map_is_refused() {
        let good = Heightmap::from_fn(3, 3, 0.0, 0.0, 1.0, |x, y| -x - y);
        assert!(good.check().is_ok());
        for bad in [
            Heightmap {
                d: 0.0,
                ..good.clone()
            },
            Heightmap {
                d: f64::NAN,
                ..good.clone()
            },
            Heightmap {
                nx: 4,
                ..good.clone()
            },
            Heightmap {
                nx: 0,
                ny: 0,
                z: vec![],
                ..good.clone()
            },
            Heightmap {
                floor: f64::NEG_INFINITY,
                ..good.clone()
            },
            Heightmap {
                z: vec![0.0, 0.0, 0.0, 0.0, f64::NAN, 0.0, 0.0, 0.0, 0.0],
                ..good.clone()
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    /// CAMCarve/routing#81: a flat cut laid onto a surface sloping down 1 mm in every 10 along
    /// X keeps its depth below the surface all along, the cut split to follow it; the rapids
    /// stay where they were.
    #[test]
    fn a_flat_toolpath_projected_onto_a_slope_keeps_its_depth_below_it() {
        use crate::{Move, Pass, Toolpath};
        use cad_values::Vec3;
        let map = Heightmap::from_fn(21, 3, 0.0, 0.0, 1.0, |x, _| -x / 10.0);
        let mv = |x: f64, z: f64, rapid: bool| Move {
            to: Vec3::new(x, 1.0, z),
            rapid,
        };
        let flat = Toolpath {
            passes: vec![Pass {
                moves: vec![
                    mv(0.0, 5.0, true),
                    mv(0.0, -2.0, false),
                    mv(20.0, -2.0, false),
                    mv(20.0, 5.0, true),
                ],
            }],
            dwell_s: 0.0,
            dwell_each_peck: false,
            warnings: Vec::new(),
            notes: Vec::new(),
        };
        let laid = map.project(&flat).unwrap();
        let moves = &laid.passes[0].moves;
        // The rapid, the plunge, the cut split at the 1 mm spacing, the rapid.
        assert_eq!(moves.len(), 1 + 1 + 20 + 1);
        assert_eq!(moves[0], flat.passes[0].moves[0]);
        assert_eq!(moves[22], flat.passes[0].moves[3]);
        for m in &moves[1..22] {
            assert!((m.to.z - (-2.0 - m.to.x / 10.0)).abs() < 1e-9, "{:?}", m.to);
        }
    }
}
