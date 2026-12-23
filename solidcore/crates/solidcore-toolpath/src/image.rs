//! Grayscale images as machining input: an image read as a relief (white at the stock top, black
//! a depth below it) for the 3D operations, and Photo V-carve, raster grooves cut with a V-bit,
//! deeper (so wider and darker) where the image is dark.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/image.rs` (`Gray::at`, `Gray::shrink_to`,
//! `Gray::shrink_max`, `ImagePlace`, `ImageRelief`, `LineDir`, `PhotoParams`, `photo_vcarve`).
//!
//! | Rust                          | Upstream                                  |
//! |-------------------------------|-------------------------------------------|
//! | [`Gray`]                      | `Gray` (without its decoding and keeping) |
//! | [`ImagePlace`]                | `ImagePlace`                              |
//! | [`ImageRelief`]               | `ImageRelief`                             |
//! | [`ImageRelief::heightmap`]    | `ImageRelief::heightmap_detail`           |
//! | [`LineDir`]                   | `LineDir`                                 |
//! | [`PhotoSpec`]                 | `PhotoParams`                             |
//! | [`photo_vcarve`]              | `photo_vcarve`                            |
//!
//! Deviations: decoding PNG and JPEG files and keeping images in a design (upstream's `decode`,
//! `encode`, `decode_kept`, the keep budget) are the app's (P2), so [`Gray`] has no `deep` flag,
//! which only those read. [`ImagePlace`] has no image name: the caller hands over the pixels,
//! so upstream's "no image named" check goes with the file lookup. Upstream set the placed
//! height by the image's own proportions; [`ImagePlace::height`] gives one of its own when the
//! picture is shown at other than its proportions (a canvas stretched apart from its picture's
//! shape is cut as it shows, #45), and refuses a height not above 0. Upstream's two
//! `ImageRelief::heightmap` entry points are one, with `detail` an argument (1 is upstream's
//! `heightmap`). [`PhotoSpec`] carries the V-bit's angle, the only tool quantity the maths
//! reads; upstream set the operation's tool pass depth to the black depth so its writer fed
//! straight to depth, which the feature crate does from [`PhotoSpec::black_depth`] (P2.3).
//! Guards the crate adds, each where upstream cut wrongly, hung or produced non-finite moves:
//! an image whose pixels don't match its size is refused (upstream indexed past the end);
//! every placement and depth must be finite (an infinite `max_depth` made ±∞ moves, a NaN
//! `min_depth` passed upstream's range check and made NaN ones, an infinite width sized the
//! grid from infinities); a top offset can't be negative, as [`ReliefSource`] already requires;
//! and Photo V-carve refuses more than [`MAX_PHOTO_POINTS`] points (upstream's line count and
//! samples per line were unbounded, so a hair-thin line spacing or a kilometre-wide image
//! allocated without end). Upstream's messages for its own checks; the formulas, the sample
//! step, the white-run lift and the hop height are upstream's otherwise.
//!
//! [`ReliefSource`]: crate::ReliefSource

use cad_geom::det;
use cad_values::{Vec2, Vec3};

use super::curve::simplify;
use super::heightmap::{Heightmap, MAX_SAMPLES};
use super::{Move, Pass, Toolpath};

/// A gray image, rows from the top, values 0 (black) to 65535 (white).
#[derive(Debug, Clone, PartialEq)]
pub struct Gray {
    /// Width, pixels.
    pub w: usize,
    /// Height, pixels.
    pub h: usize,
    /// The pixels, row-major from the top row; `w * h` of them.
    pub px: Vec<u16>,
}

impl Gray {
    /// Whether the image has at least one pixel and as many pixels as its size says.
    pub fn is_valid(&self) -> bool {
        self.w >= 1 && self.h >= 1 && self.w.checked_mul(self.h) == Some(self.px.len())
    }

    fn px_at(&self, i: usize, j: usize) -> f64 {
        f64::from(self.px.get(j * self.w + i).copied().unwrap_or(0)) / 65535.0
    }

    /// Value 0..1 at a point in pixel coordinates (x right, y down; pixel centres at whole
    /// numbers), bilinear, clamped at the edges.
    pub fn at(&self, x: f64, y: f64) -> f64 {
        let (wm, hm) = (self.w.saturating_sub(1), self.h.saturating_sub(1));
        let x = x.clamp(0.0, wm as f64);
        let y = y.clamp(0.0, hm as f64);
        let (i, j) = (x.floor() as usize, y.floor() as usize);
        let (i1, j1) = ((i + 1).min(wm), (j + 1).min(hm));
        let (tx, ty) = (x - i as f64, y - j as f64);
        let a = self.px_at(i, j) * (1.0 - tx) + self.px_at(i1, j) * tx;
        let b = self.px_at(i, j1) * (1.0 - tx) + self.px_at(i1, j1) * tx;
        a * (1.0 - ty) + b * ty
    }

    /// Shrunk (box-averaged) so the long side is at most `max` pixels.
    #[must_use]
    pub fn shrink_to(&self, max: usize) -> Gray {
        self.shrink(max, false)
    }

    /// Shrunk keeping each block's brightest pixel: for reliefs, where a thin ridge must not be
    /// averaged away (the tool would cut through it).
    #[must_use]
    pub fn shrink_max(&self, max: usize) -> Gray {
        self.shrink(max, true)
    }

    fn shrink(&self, max: usize, brightest: bool) -> Gray {
        let long = self.w.max(self.h);
        if long <= max || !self.is_valid() {
            return self.clone();
        }
        let f = long as f64 / max.max(1) as f64;
        let (w, h) = (
            ((self.w as f64 / f).round() as usize).max(1),
            ((self.h as f64 / f).round() as usize).max(1),
        );
        let mut px = Vec::with_capacity(w * h);
        for j in 0..h {
            let (y0, y1) = (
                j * self.h / h,
                ((j + 1) * self.h / h).max(j * self.h / h + 1),
            );
            for i in 0..w {
                let (x0, x1) = (
                    i * self.w / w,
                    ((i + 1) * self.w / w).max(i * self.w / w + 1),
                );
                let mut s = 0u64;
                let mut m = 0u16;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let v = self.px.get(y * self.w + x).copied().unwrap_or(0);
                        s += u64::from(v);
                        m = m.max(v);
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u64;
                px.push(if brightest {
                    m
                } else {
                    u16::try_from(s / n.max(1)).unwrap_or(u16::MAX)
                });
            }
        }
        Gray { w, h, px }
    }
}

/// Where an image lies on the stock.
#[derive(Debug, Clone, PartialEq)]
pub struct ImagePlace {
    /// Width on the stock, mm.
    pub width: f64,
    /// Height on the stock, mm; `None`: the image's own proportions set it, as upstream did
    /// (the width times the image's height over its width). A canvas shown stretched apart from
    /// its picture's shape is cut as it shows (#45), so its place carries the canvas's shown
    /// height; [`Gray::at`] then blends between the picture's rows, and a thin ridge is not lost.
    pub height: Option<f64>,
    /// The lower-left corner's X on the stock, mm.
    pub x: f64,
    /// The lower-left corner's Y on the stock, mm.
    pub y: f64,
    /// Swap black and white.
    pub invert: bool,
}

impl Default for ImagePlace {
    /// Upstream's `ImagePlace::default()`, without the image name.
    fn default() -> Self {
        ImagePlace {
            width: 100.0,
            height: None,
            x: 0.0,
            y: 0.0,
            invert: false,
        }
    }
}

/// Why an image could not be used. Upstream's messages for its own checks, verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageError {
    /// The image's pixels don't match its size (the crate's own).
    BadImage,
    /// The image's width on the stock is not above 0.
    WidthNotPositive,
    /// The image's height on the stock is not above 0 (the crate's own).
    HeightNotPositive,
    /// A placement, depth, resolution or spacing is not finite (the crate's own).
    NotFinite,
    /// The relief's depth is not above 0.
    DepthNotPositive,
    /// The top offset is negative (as `ReliefSource` requires).
    TopOffsetNegative,
    /// Photo V-carve without a V-bit angle in range.
    NotAVBit,
    /// The line spacing is not above 0.
    SpacingNotPositive,
    /// The white depth is outside 0 to the black depth.
    MinDepthOutOfRange,
    /// The image is narrower than one line spacing.
    TooNarrow,
    /// More points than [`MAX_PHOTO_POINTS`] (the crate's own).
    TooManyPoints,
    /// The resolution is too fine to coarsen to the sample cap: a subnormal number (the crate's
    /// own: upstream overflowed).
    ResolutionTooFine,
    /// Nothing to carve: white throughout.
    AllWhite,
    /// Grooves to follow a line, and no line of two points or more to follow (#79).
    NoGuide,
    /// Grooves that follow a line cross-hatched: a curve has no one line at 90 degrees (#79).
    FollowCrossHatch,
}

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ImageError::BadImage => "the image has no pixels, or not as many as its size says",
            ImageError::WidthNotPositive => "image width must be above 0",
            ImageError::HeightNotPositive => "image height must be above 0",
            ImageError::NotFinite => {
                "the image's placement, depths, resolution and spacing must be finite numbers"
            }
            ImageError::DepthNotPositive => "relief depth must be above 0",
            ImageError::TopOffsetNegative => "top_offset can't be negative",
            ImageError::NotAVBit => "Photo V-carve needs a V-bit (angle between 0 and 180 degrees)",
            ImageError::SpacingNotPositive => "line spacing must be above 0",
            ImageError::MinDepthOutOfRange => "min_depth must be between 0 and the black depth",
            ImageError::TooNarrow => "the image is narrower than one line spacing",
            ImageError::ResolutionTooFine => "the resolution is too fine to sample at",
            ImageError::TooManyPoints => {
                "the image needs too many points at this line spacing: widen the spacing or shrink the image"
            }
            ImageError::AllWhite => "the image is white throughout: nothing to carve",
            ImageError::NoGuide => "grooves that follow a line need the line: pick one drawn curve",
            ImageError::FollowCrossHatch => {
                "grooves that follow a line can't be cross-hatched: pick a direction or an angle to cross-hatch"
            }
        })
    }
}

impl std::error::Error for ImageError {}

impl ImagePlace {
    /// Upstream's `check` (without the image name), plus a valid image and finite numbers.
    // The checks below are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
    // would not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn check(&self, g: &Gray) -> Result<(), ImageError> {
        if !g.is_valid() {
            return Err(ImageError::BadImage);
        }
        if !(self.width > 0.0) {
            return Err(ImageError::WidthNotPositive);
        }
        if ![
            self.width,
            self.x,
            self.y,
            self.height.unwrap_or_else(|| self.height(g)),
        ]
        .iter()
        .all(|v| v.is_finite())
        {
            return Err(ImageError::NotFinite);
        }
        // A height given but not above 0 (the picture's own proportions, the `None` case, are
        // above 0 once the width is): it would sample the picture through no rows at all. NaN
        // never reaches here: the finiteness check above refuses it first.
        if let Some(h) = self.height {
            if !(h > 0.0) {
                return Err(ImageError::HeightNotPositive);
            }
        }
        Ok(())
    }

    /// The image's height on the stock, mm: the given height, or the image's own proportions.
    pub fn height(&self, g: &Gray) -> f64 {
        self.height
            .unwrap_or_else(|| self.width * g.h as f64 / g.w.max(1) as f64)
    }

    /// mm per pixel across.
    pub fn pixel(&self, g: &Gray) -> f64 {
        self.width / g.w.max(1) as f64
    }

    /// mm per pixel down: a stretched picture's rows are further apart than its columns (#45).
    pub fn pixel_y(&self, g: &Gray) -> f64 {
        self.height(g) / g.h.max(1) as f64
    }

    /// Value 0..1 (inverted if asked) at a stock point; `None` outside the image.
    pub fn value(&self, g: &Gray, x: f64, y: f64) -> Option<f64> {
        let (p, q) = (self.pixel(g), self.pixel_y(g));
        let (u, v) = (
            (x - self.x) / p - 0.5,
            (self.y + self.height(g) - y) / q - 0.5,
        );
        if !(u >= -0.5 && v >= -0.5 && u <= g.w as f64 - 0.5 && v <= g.h as f64 - 0.5) {
            return None;
        }
        let a = g.at(u, v);
        Some(if self.invert { 1.0 - a } else { a })
    }
}

/// A grayscale image as a relief: white at the stock top (less the top offset), black `depth`
/// below it.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRelief {
    /// Where the image lies.
    pub place: ImagePlace,
    /// Height from black to white, mm.
    pub depth: f64,
}

impl Default for ImageRelief {
    /// Upstream's `ImageRelief::default()`.
    fn default() -> Self {
        ImageRelief {
            place: ImagePlace::default(),
            depth: 3.0,
        }
    }
}

impl ImageRelief {
    /// The relief as a height map, sampled every `resolution` mm (0: from the image's pixels,
    /// about 600 times `detail` across, no finer than a 24th of the tool over `detail`, and at
    /// most one sample per pixel). Each sample takes the highest pixel within its cell, so
    /// ridges thinner than the spacing (a whisker, a hairline) still stop the tool rather than
    /// falling between samples.
    // The checks below are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
    // would not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn heightmap(
        &self,
        g: &Gray,
        resolution: f64,
        detail: f64,
        top_offset: f64,
        tool_diameter: f64,
    ) -> Result<Heightmap, ImageError> {
        self.place.check(g)?;
        if !(self.depth > 0.0) {
            return Err(ImageError::DepthNotPositive);
        }
        if ![self.depth, resolution, detail, top_offset, tool_diameter]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(ImageError::NotFinite);
        }
        if top_offset < 0.0 {
            return Err(ImageError::TopOffsetNegative);
        }
        let (w, h) = (self.place.width, self.place.height(g));
        let mut res = if resolution > 0.0 {
            resolution
        } else {
            let k = if detail > 0.0 { detail } else { 1.0 };
            (w.max(h) / (600.0 * k))
                .max(tool_diameter / (24.0 * k))
                // The finer of the two pixel sizes (#45's review): a squashed picture's rows are
                // closer together than its columns, and a grid coarser than either would step
                // over the relief in that direction.
                .max(self.place.pixel(g).min(self.place.pixel_y(g)))
                .max(0.02)
        };
        while ((w / res).floor() + 1.0) * ((h / res).floor() + 1.0) > MAX_SAMPLES as f64 {
            // A subnormal resolution doesn't grow when multiplied by 1.1 (5e-324 * 1.1 is
            // 5e-324): refuse rather than loop for ever.
            let next = res * 1.1;
            if next <= res {
                return Err(ImageError::ResolutionTooFine);
            }
            res = next;
        }
        let nx = (w / res).floor() as usize + 1;
        let ny = (h / res).floor() as usize + 1;
        let (x0, y0) = (
            self.place.x + (w - (nx - 1) as f64 * res) / 2.0,
            self.place.y + (h - (ny - 1) as f64 * res) / 2.0,
        );
        let floor = -self.depth - top_offset;
        let (px, py) = (self.place.pixel(g), self.place.pixel_y(g));
        // Pixels whose squares overlap the sample's cell, per axis: a stretched picture's rows
        // are further apart than its columns (#45), so its cell reaches further down.
        let reach_x = (res / (2.0 * px) + 0.5).ceil() as i64;
        let reach_y = (res / (2.0 * py) + 0.5).ceil() as i64;
        let (gw, gh) = (g.w as i64, g.h as i64);
        Ok(Heightmap::from_fn(nx, ny, x0, y0, res, |x, y| {
            let Some(mut v) = self.place.value(g, x, y) else {
                return floor;
            };
            if reach_x > 0 || reach_y > 0 {
                let (u, wv) = (
                    (x - self.place.x) / px - 0.5,
                    (self.place.y + h - y) / py - 0.5,
                );
                let (ci, cj) = (u.round() as i64, wv.round() as i64);
                for j in (cj - reach_y).max(0)..=(cj + reach_y).min(gh - 1) {
                    for i in (ci - reach_x).max(0)..=(ci + reach_x).min(gw - 1) {
                        let p = g.px_at(i as usize, j as usize);
                        v = v.max(if self.place.invert { 1.0 - p } else { p });
                    }
                }
            }
            (v - 1.0) * self.depth - top_offset
        }))
    }
}

/// Which way Photo V-carve's grooves run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineDir {
    /// Along X.
    #[default]
    X,
    /// Along Y.
    Y,
    /// At [`PhotoSpec::line_angle_deg`] from X, counter-clockwise (CAMCarve/routing#79).
    Angle,
    /// Alongside [`PhotoSpec::guide`], a drawn line: each groove that line moved sideways a
    /// spacing further (#79).
    Follow,
}

/// Photo V-carve's parameters: upstream's `PhotoParams`, its tool reduced to the V-bit's
/// angle. The defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct PhotoSpec {
    /// The V-bit's included angle, degrees.
    pub angle_deg: f64,
    /// Where the image lies.
    pub place: ImagePlace,
    /// Distance between grooves, mm.
    pub line_spacing: f64,
    /// Depth for black, mm (0: grooves just touch at black).
    pub max_depth: f64,
    /// Depth for white, mm (0: no cut at white).
    pub min_depth: f64,
    /// Which way the grooves run.
    pub direction: LineDir,
    /// Lift over white runs at least this long, mm.
    pub lift_length: f64,
    /// The grooves' angle from X, degrees, with [`LineDir::Angle`] (#79).
    pub line_angle_deg: f64,
    /// A second set of grooves at 90 degrees to the first (#79).
    pub cross_hatch: bool,
    /// The line the grooves follow with [`LineDir::Follow`], in order along it (#79).
    pub guide: Vec<Vec2>,
}

impl Default for PhotoSpec {
    fn default() -> Self {
        PhotoSpec {
            angle_deg: 60.0,
            place: ImagePlace::default(),
            line_spacing: 1.0,
            max_depth: 0.0,
            min_depth: 0.0,
            direction: LineDir::X,
            lift_length: 2.0,
            line_angle_deg: 0.0,
            cross_hatch: false,
            guide: Vec::new(),
        }
    }
}

impl PhotoSpec {
    /// The depth for black: as given, or where neighbouring grooves meet.
    pub fn black_depth(&self) -> f64 {
        if self.max_depth > 0.0 {
            self.max_depth
        } else {
            self.line_spacing / (2.0 * det::tan(self.angle_deg.to_radians() / 2.0))
        }
    }
}

/// Clearance over the stock for hops between grooves, mm.
const HOP: f64 = 0.5;

/// The most points Photo V-carve samples (lines times samples per line): 64 Mi, far past any
/// photo a router carves (a 600 mm photo at 1 mm spacing samples about a million).
pub const MAX_PHOTO_POINTS: usize = 1 << 26;

/// Photo V-carve: one pass of raster grooves, each as deep as the image is dark there, hopping
/// at clearance between grooves and over white stretches at least `lift_length` long.
// The checks below are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
// would not), as in solidcore-kernel's sheet.rs.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn photo_vcarve(g: &Gray, p: &PhotoSpec) -> Result<Toolpath, ImageError> {
    p.place.check(g)?;
    if !(p.angle_deg > 0.0 && p.angle_deg < 180.0) {
        return Err(ImageError::NotAVBit);
    }
    if !(p.line_spacing > 0.0) {
        return Err(ImageError::SpacingNotPositive);
    }
    if ![p.line_spacing, p.max_depth, p.min_depth, p.lift_length]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err(ImageError::NotFinite);
    }
    let deep = p.black_depth();
    if !deep.is_finite() {
        return Err(ImageError::NotFinite);
    }
    if p.min_depth < 0.0 || p.min_depth > deep {
        return Err(ImageError::MinDepthOutOfRange);
    }
    // The groove sets: one, or with a cross-hatch two at 90 degrees (#79). Each is its lines'
    // sample points, in cutting order.
    let sets: Vec<Grooves> = match (p.direction, p.cross_hatch) {
        (LineDir::X, false) => vec![Grooves::Axis(false)],
        (LineDir::Y, false) => vec![Grooves::Axis(true)],
        (LineDir::X, true) => vec![Grooves::Axis(false), Grooves::Axis(true)],
        (LineDir::Y, true) => vec![Grooves::Axis(true), Grooves::Axis(false)],
        (LineDir::Angle, false) => vec![Grooves::Turned(p.line_angle_deg)],
        (LineDir::Angle, true) => vec![
            Grooves::Turned(p.line_angle_deg),
            Grooves::Turned(p.line_angle_deg + 90.0),
        ],
        (LineDir::Follow, false) => vec![Grooves::Follow],
        // A curve has no one line at 90 degrees to it.
        (LineDir::Follow, true) => return Err(ImageError::FollowCrossHatch),
    };
    if !p.line_angle_deg.is_finite() {
        return Err(ImageError::NotFinite);
    }
    // Each line with its samples' step, which the lift rule measures white stretches by.
    let mut lines: Vec<(f64, Vec<Vec2>)> = Vec::new();
    for set in sets {
        let more = match set {
            Grooves::Axis(along_y) => axis_lines(g, p, along_y)?,
            Grooves::Turned(deg) => turned_lines(g, p, deg)?,
            Grooves::Follow => follow_lines(g, p)?,
        };
        if lines.len().saturating_add(more.len()) > MAX_PHOTO_POINTS {
            return Err(ImageError::TooManyPoints);
        }
        lines.extend(more);
    }
    if lines.iter().map(|(_, l)| l.len()).sum::<usize>() > MAX_PHOTO_POINTS {
        return Err(ImageError::TooManyPoints);
    }
    let tol = 0.005;
    let mut moves: Vec<Move> = Vec::new();
    for (step, line) in lines {
        // Depths along the line.
        let pts = line.into_iter().map(|q| {
            let (x, y) = (q.x, q.y);
            let val = p.place.value(g, x, y).unwrap_or(1.0);
            let dark = 1.0 - val;
            let d = if dark <= 1e-3 && p.min_depth <= 0.0 {
                0.0
            } else {
                p.min_depth + dark * (deep - p.min_depth)
            };
            Vec3::new(x, y, -d)
        });
        // Runs that cut, split at white stretches longer than lift_length.
        let mut runs: Vec<Vec<Vec3>> = Vec::new();
        let mut cur: Vec<Vec3> = Vec::new();
        let mut white: Vec<Vec3> = Vec::new();
        for q in pts {
            if q.z < -1e-4 {
                if !white.is_empty() {
                    let len = white.len() as f64 * step;
                    if len >= p.lift_length && !cur.is_empty() {
                        runs.push(std::mem::take(&mut cur));
                    } else if !cur.is_empty() {
                        cur.extend(white.iter().copied());
                    }
                    white.clear();
                }
                cur.push(q);
            } else {
                white.push(q);
            }
        }
        if !cur.is_empty() {
            runs.push(cur);
        }
        for run in runs {
            let run = simplify(&run, tol);
            let Some(&s) = run.first() else {
                continue;
            };
            // Hop over to the run's start at clearance, then down into it.
            match moves.last().map(|m| m.to) {
                None => moves.push(Move {
                    to: Vec3::new(s.x, s.y, HOP),
                    rapid: true,
                }),
                Some(last) => {
                    moves.push(Move {
                        to: Vec3::new(last.x, last.y, HOP),
                        rapid: true,
                    });
                    moves.push(Move {
                        to: Vec3::new(s.x, s.y, HOP),
                        rapid: true,
                    });
                }
            }
            moves.extend(run.into_iter().map(|to| Move { to, rapid: false }));
        }
    }
    if moves.is_empty() {
        return Err(ImageError::AllWhite);
    }
    Ok(Toolpath {
        passes: vec![Pass { moves }],
        dwell_s: 0.0,
        dwell_each_peck: false,
        warnings: Vec::new(),
        notes: Vec::new(),
    })
}

/// One set of Photo V-carve grooves: along X or Y (upstream's), or turned (#79).
#[derive(Clone, Copy)]
enum Grooves {
    /// Along X, or along Y when `true`.
    Axis(bool),
    /// At this angle from X, degrees.
    Turned(f64),
    /// Alongside the guide line.
    Follow,
}

/// The most points a guide line may have ([`PhotoSpec::guide`]).
pub const MAX_GUIDE_POINTS: usize = 100_000;

/// The nearest distance from points to a polyline's segments, through a grid of buckets so a
/// long guide is not searched whole for every point.
struct Nearness {
    segs: Vec<(Vec2, Vec2)>,
    origin: Vec2,
    cell: f64,
    cols: usize,
    rows: usize,
    buckets: Vec<Vec<usize>>,
}

impl Nearness {
    fn new(line: &[Vec2], lo: Vec2, hi: Vec2, cell: f64) -> Nearness {
        let cols = (((hi.x - lo.x) / cell).ceil() as usize).clamp(1, 512);
        let rows = (((hi.y - lo.y) / cell).ceil() as usize).clamp(1, 512);
        let cell = ((hi.x - lo.x) / cols as f64)
            .max((hi.y - lo.y) / rows as f64)
            .max(1e-9);
        let mut n = Nearness {
            segs: line
                .windows(2)
                .filter_map(|w| Some((*w.first()?, *w.get(1)?)))
                .collect(),
            origin: lo,
            cell,
            cols,
            rows,
            buckets: vec![Vec::new(); cols * rows],
        };
        for (k, &(a, b)) in n.segs.iter().enumerate() {
            let (i0, j0) = n.cell_of(Vec2::new(a.x.min(b.x), a.y.min(b.y)));
            let (i1, j1) = n.cell_of(Vec2::new(a.x.max(b.x), a.y.max(b.y)));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    if let Some(bucket) = n.buckets.get_mut(j * cols + i) {
                        bucket.push(k);
                    }
                }
            }
        }
        n
    }
    fn cell_of(&self, q: Vec2) -> (usize, usize) {
        let i = ((q.x - self.origin.x) / self.cell)
            .floor()
            .clamp(0.0, (self.cols - 1) as f64);
        let j = ((q.y - self.origin.y) / self.cell)
            .floor()
            .clamp(0.0, (self.rows - 1) as f64);
        (i as usize, j as usize)
    }
    /// The nearest distance from `q`, searched out ring by ring until no nearer ring is left.
    fn distance(&self, q: Vec2) -> f64 {
        let (ci, cj) = self.cell_of(q);
        let mut best = f64::MAX;
        for ring in 0..self.cols.max(self.rows) {
            // Every cell of this ring is at least (ring - 1) cells from q.
            if ring > 1 && (ring - 1) as f64 * self.cell > best {
                break;
            }
            let (i0, i1) = (ci.saturating_sub(ring), (ci + ring).min(self.cols - 1));
            let (j0, j1) = (cj.saturating_sub(ring), (cj + ring).min(self.rows - 1));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let on_ring = i == i0 || i == i1 || j == j0 || j == j1;
                    if !on_ring {
                        continue;
                    }
                    for &k in self.buckets.get(j * self.cols + i).into_iter().flatten() {
                        if let Some(&(a, b)) = self.segs.get(k) {
                            best = best.min(seg_distance(q, a, b));
                        }
                    }
                }
            }
        }
        best
    }
}

fn seg_distance(q: Vec2, a: Vec2, b: Vec2) -> f64 {
    let d = b - a;
    let len2 = d.x * d.x + d.y * d.y;
    let t = if len2 > 0.0 {
        (((q.x - a.x) * d.x + (q.y - a.y) * d.y) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    det::hypot(q.x - a.x - t * d.x, q.y - a.y - t * d.y)
}

/// Grooves alongside the guide line (#79): the line (an open one with its ends run on straight
/// past the picture; a closed one, its last point its first, followed round),
/// moved sideways by whole spacings to either side until the picture is covered. Each groove's
/// points step half a pixel along it; those off the picture, and those nearer another part of
/// the line than the groove's own spacing (the loops an offset makes inside a tight bend), are
/// left out, splitting the groove there. Alternate grooves run back the other way.
// `!(x <= max)` refuses NaN too, as photo_vcarve's checks do.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn follow_lines(g: &Gray, p: &PhotoSpec) -> Result<Vec<(f64, Vec<Vec2>)>, ImageError> {
    let mut line: Vec<Vec2> = Vec::new();
    for &q in &p.guide {
        if !(q.x.is_finite() && q.y.is_finite()) {
            return Err(ImageError::NotFinite);
        }
        if line
            .last()
            .is_none_or(|&l| det::hypot(q.x - l.x, q.y - l.y) > 1e-9)
        {
            line.push(q);
        }
    }
    if line.len() < 2 {
        return Err(ImageError::NoGuide);
    }
    if line.len() > MAX_GUIDE_POINTS {
        return Err(ImageError::TooManyPoints);
    }
    let (w, h) = (p.place.width, p.place.height(g));
    let (lo, hi) = (
        Vec2::new(p.place.x, p.place.y),
        Vec2::new(p.place.x + w, p.place.y + h),
    );
    let diag = det::hypot(w, h);
    // Run the ends on past the picture, so the grooves reach across it.
    let unit = |a: Vec2, b: Vec2| {
        let d = b - a;
        let l = det::hypot(d.x, d.y);
        Vec2::new(d.x / l, d.y / l)
    };
    let (Some(&first), Some(&second)) = (line.first(), line.get(1)) else {
        return Err(ImageError::NoGuide);
    };
    let (Some(&last), Some(&before)) = (line.last(), line.iter().rev().nth(1)) else {
        return Err(ImageError::NoGuide);
    };
    // A closed line (a ring) is followed round; an open one has its ends run on.
    let closed = line.len() > 3 && det::hypot(last.x - first.x, last.y - first.y) < 1e-6;
    if !closed {
        line.insert(0, first - unit(first, second) * diag);
        line.push(last + unit(before, last) * diag);
    }
    // The guide's box and the picture's together: where every groove's points lie.
    let (mut blo, mut bhi) = (lo, hi);
    for q in &line {
        blo = Vec2::new(blo.x.min(q.x), blo.y.min(q.y));
        bhi = Vec2::new(bhi.x.max(q.x), bhi.y.max(q.y));
    }
    let near = Nearness::new(&line, blo, bhi, p.line_spacing.max(diag / 256.0));
    // Far enough to either side that the picture's far corner is covered.
    let reach = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]
        .iter()
        .map(|&q| near.distance(q))
        .fold(0.0, f64::max);
    let k_max_f = (reach / p.line_spacing).ceil();
    let step = (p.place.pixel(g).min(p.place.pixel_y(g)) / 2.0).max(0.02);
    let length: f64 = line
        .iter()
        .zip(line.iter().skip(1))
        .map(|(a, b)| det::hypot(b.x - a.x, b.y - a.y))
        .sum();
    // Every groove is stepped along its whole length, the guide's ends run on included.
    let per_line = (length / step).ceil() + 1.0;
    if !((2.0 * k_max_f + 1.0) * per_line <= MAX_PHOTO_POINTS as f64) {
        return Err(ImageError::TooManyPoints);
    }
    let k_max = k_max_f as i64;
    // The left-hand normal at each of the line's points: the mean of its segments' normals,
    // lengthened as a mitre would be (at most four times) so straight stretches stay a spacing off.
    let normal = |a: Vec2, b: Vec2| {
        let u = unit(a, b);
        Vec2::new(-u.y, u.x)
    };
    let segs: Vec<Vec2> = line
        .iter()
        .zip(line.iter().skip(1))
        .map(|(&a, &b)| normal(a, b))
        .collect();
    let (Some(&seg_first), Some(&seg_last)) = (segs.first(), segs.last()) else {
        return Err(ImageError::NoGuide);
    };
    // Each point's segment before and after it; an open line's ends have one, taken as both,
    // and a closed line's ends meet.
    let (end_before, end_after) = if closed {
        (seg_last, seg_first)
    } else {
        (seg_first, seg_last)
    };
    let befores = std::iter::once(end_before).chain(segs.iter().copied());
    let afters = segs.iter().copied().chain(std::iter::once(end_after));
    let normals: Vec<Vec2> = befores
        .zip(afters)
        .map(|(a, b)| {
            let m = a + b;
            let ml = det::hypot(m.x, m.y);
            if ml < 1e-9 {
                return b;
            }
            let m = Vec2::new(m.x / ml, m.y / ml);
            let c = (m.x * b.x + m.y * b.y).max(0.25);
            m * (1.0 / c)
        })
        .collect();
    let inside = |q: Vec2| q.x >= lo.x && q.x <= hi.x && q.y >= lo.y && q.y <= hi.y;
    let tol = (p.line_spacing / 4.0).max(step);
    let mut out = Vec::new();
    for (n, k) in (-k_max..=k_max).enumerate() {
        let v = k as f64 * p.line_spacing;
        let moved: Vec<Vec2> = line
            .iter()
            .zip(&normals)
            .map(|(&q, &m)| q + m * v)
            .collect();
        // Step along the moved line, half a pixel at a time, keeping the points that belong.
        let mut pieces: Vec<Vec<Vec2>> = vec![Vec::new()];
        for (&a, &b) in moved.iter().zip(moved.iter().skip(1)) {
            let l = det::hypot(b.x - a.x, b.y - a.y);
            let steps = (l / step).ceil().max(1.0) as usize;
            for i in 0..steps {
                let q = a + (b - a) * (i as f64 / steps as f64);
                let keep = inside(q) && (near.distance(q) - v.abs()).abs() <= tol;
                match (keep, pieces.last_mut()) {
                    (true, Some(cur)) => cur.push(q),
                    (false, Some(cur)) if !cur.is_empty() => pieces.push(Vec::new()),
                    _ => {}
                }
            }
        }
        pieces.retain(|piece| piece.len() > 1);
        if n % 2 == 1 {
            pieces.reverse();
            for piece in &mut pieces {
                piece.reverse();
            }
        }
        out.extend(pieces.into_iter().map(|piece| (step, piece)));
    }
    if out.is_empty() {
        return Err(ImageError::TooNarrow);
    }
    Ok(out)
}

/// Upstream's grooves along X or Y, each line's sample points in cutting order (back and forth):
/// half a pixel apart along the groove, the lines centred across the picture.
// `!(x <= max)` refuses NaN too, as photo_vcarve's checks do.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn axis_lines(g: &Gray, p: &PhotoSpec, along_y: bool) -> Result<Vec<(f64, Vec<Vec2>)>, ImageError> {
    let (w, h) = (p.place.width, p.place.height(g));
    let (span_u, span_v) = if along_y { (h, w) } else { (w, h) };
    // The samples step along the groove: half a pixel across it, so a stretched picture's rows
    // (further apart down than across, #45) are not stepped over by grooves running along Y.
    let step = (if along_y {
        p.place.pixel_y(g)
    } else {
        p.place.pixel(g)
    } / 2.0)
        .max(0.02);
    let lines_f = (span_v / p.line_spacing).floor();
    if lines_f < 1.0 {
        return Err(ImageError::TooNarrow);
    }
    let nu_f = (span_u / step).ceil() + 1.0;
    if !(lines_f * nu_f <= MAX_PHOTO_POINTS as f64) {
        return Err(ImageError::TooManyPoints);
    }
    let (lines, nu) = (lines_f as usize, nu_f as usize);
    Ok((0..lines)
        .map(|k| {
            let v =
                (k as f64 + 0.5) * p.line_spacing + (span_v - lines as f64 * p.line_spacing) / 2.0;
            let forward = k % 2 == 0;
            let line = (0..nu)
                .map(|i| {
                    let i = if forward { i } else { nu - 1 - i };
                    let u = (i as f64 * step).min(span_u);
                    if along_y {
                        Vec2::new(p.place.x + v, p.place.y + u)
                    } else {
                        Vec2::new(p.place.x + u, p.place.y + v)
                    }
                })
                .collect();
            (step, line)
        })
        .collect())
}

/// Grooves at `deg` from X (#79): lines across the picture's box turned to that angle, centred
/// on the picture, half the finer pixel apart along each, and only their points on the picture.
// `!(x <= max)` refuses NaN too, as photo_vcarve's checks do.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn turned_lines(g: &Gray, p: &PhotoSpec, deg: f64) -> Result<Vec<(f64, Vec<Vec2>)>, ImageError> {
    let (w, h) = (p.place.width, p.place.height(g));
    let a = deg.to_radians();
    let along = Vec2::new(det::cos(a), det::sin(a));
    let across = Vec2::new(-along.y, along.x);
    let centre = Vec2::new(p.place.x + w / 2.0, p.place.y + h / 2.0);
    let corners = [(-w, -h), (w, -h), (w, h), (-w, h)].map(|(x, y)| Vec2::new(x / 2.0, y / 2.0));
    let dot = |q: Vec2, d: Vec2| q.x * d.x + q.y * d.y;
    let (u0, u1) = corners
        .iter()
        .map(|&q| dot(q, along))
        .fold((f64::MAX, f64::MIN), |(lo, hi), u| (lo.min(u), hi.max(u)));
    let (v0, v1) = corners
        .iter()
        .map(|&q| dot(q, across))
        .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let (span_u, span_v) = (u1 - u0, v1 - v0);
    let step = (p.place.pixel(g).min(p.place.pixel_y(g)) / 2.0).max(0.02);
    let lines_f = (span_v / p.line_spacing).floor();
    if lines_f < 1.0 {
        return Err(ImageError::TooNarrow);
    }
    let nu_f = (span_u / step).ceil() + 1.0;
    if !(lines_f * nu_f <= MAX_PHOTO_POINTS as f64) {
        return Err(ImageError::TooManyPoints);
    }
    let (lines, nu) = (lines_f as usize, nu_f as usize);
    Ok((0..lines)
        .map(|k| {
            let v = v0
                + (k as f64 + 0.5) * p.line_spacing
                + (span_v - lines as f64 * p.line_spacing) / 2.0;
            let forward = k % 2 == 0;
            let line = (0..nu)
                .map(|i| {
                    let i = if forward { i } else { nu - 1 - i };
                    let u = u0 + (i as f64 * step).min(span_u);
                    centre + along * u + across * v
                })
                // A straight line crosses the picture once: its points on it are one stretch.
                .filter(|q| {
                    q.x >= p.place.x - 1e-9
                        && q.x <= p.place.x + w + 1e-9
                        && q.y >= p.place.y - 1e-9
                        && q.y <= p.place.y + h + 1e-9
                })
                .collect();
            (step, line)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use cad_geom::det;
    use cad_values::Vec2;

    use super::{photo_vcarve, Gray, ImageError, ImagePlace, ImageRelief, LineDir, PhotoSpec};

    #[test]
    fn shrinking_a_relief_keeps_thin_ridges() {
        // Ported from Carvepath's test of the same name (tests/image.rs).
        // A one-pixel white line on black, 2000 pixels wide, shrunk to 1024.
        let g = Gray {
            w: 2000,
            h: 10,
            px: (0..20000)
                .map(|k| if k % 2000 == 1001 { 65535 } else { 0 })
                .collect(),
        };
        let max = g.shrink_max(1024);
        let avg = g.shrink_to(1024);
        assert_eq!(max.px.iter().copied().max(), Some(65535));
        assert!(avg.px.iter().copied().max().unwrap() < 65535);
        // Hand-checked: 2000 x 10 over 1024 is a factor 1.953..., so 1024 x 5.
        assert_eq!((max.w, max.h, max.px.len()), (1024, 5, 1024 * 5));
    }

    fn halves() -> Gray {
        // Left half white, right half black.
        Gray {
            w: 200,
            h: 100,
            px: (0..20000)
                .map(|k| if k % 200 < 100 { 65535 } else { 0 })
                .collect(),
        }
    }

    #[test]
    fn image_reliefs_map_white_to_the_top() {
        // Ported from Carvepath's test of the same name (tests/image.rs): 40 x 20 mm, 3 mm deep.
        let g = halves();
        let r = ImageRelief {
            place: ImagePlace {
                width: 40.0,
                height: None,
                x: 10.0,
                y: 5.0,
                invert: false,
            },
            depth: 3.0,
        };
        let hm = r.heightmap(&g, 0.5, 1.0, 0.0, 3.0).unwrap();
        assert!((hm.sample(15.0, 15.0) - 0.0).abs() < 1e-9);
        assert!((hm.sample(45.0, 15.0) + 3.0).abs() < 1e-9);
        assert!((hm.floor + 3.0).abs() < 1e-9);
        // Inverted: the other way round.
        let inv = ImageRelief {
            place: ImagePlace {
                invert: true,
                ..r.place.clone()
            },
            ..r.clone()
        };
        let hi = inv.heightmap(&g, 0.5, 1.0, 0.0, 3.0).unwrap();
        assert!((hi.sample(15.0, 15.0) + 3.0).abs() < 1e-9 && hi.sample(45.0, 15.0).abs() < 1e-9);
        // Hand-checked size: 40 x 20 mm at 0.5 mm is 81 x 41 samples.
        assert_eq!((hm.nx, hm.ny), (81, 41));
    }

    #[test]
    fn a_squashed_picture_keeps_its_thin_ridges() {
        // Not ported (#45): a one-row white ridge on black, the place squashed to a quarter of
        // the picture's own height. The ridge still stands at the top, not averaged into the
        // black — as `shrink_max` and the heightmap's highest-pixel-in-cell keep it, the row
        // resampling this replaces did not (it cut the ridge to a quarter of its height).
        let g = Gray {
            w: 100,
            h: 10,
            px: (0..1000)
                .map(|k| if k / 100 == 5 { 65535 } else { 0 })
                .collect(),
        };
        let r = ImageRelief {
            place: ImagePlace {
                width: 40.0,
                // The picture's own proportions would stand it 4 mm; the canvas shows it 1 mm.
                height: Some(1.0),
                ..Default::default()
            },
            depth: 2.0,
        };
        let hm = r.heightmap(&g, 0.2, 1.0, 0.0, 3.0).unwrap();
        // Hand-checked: the map is the squashed picture's shape, 40 x 1 mm at 0.2 is 201 x 6
        // samples; the ridge row covers y 0.45 to 0.55 mm, and the sample rows at 0.4 and 0.6
        // reach it (two rows down, their cells overlapping it), so both stand at the top.
        assert_eq!((hm.nx, hm.ny), (201, 6));
        assert_eq!(
            hm.z.iter().filter(|&&z| z == 0.0).count(),
            2 * 201,
            "{:?}",
            hm.z
        );
    }

    #[test]
    fn a_stretched_slope_has_no_flat_steps() {
        // Not ported (#45): a slope down the picture's rows, the place stretched to four times
        // the picture's own height. The place's height samples the picture through `Gray::at`,
        // which blends between the rows, so the values step smoothly down the slope — the row
        // resampling this replaces repeated each row four times, and 3D finishing would have cut
        // those repeats as terraces.
        let g = Gray {
            w: 4,
            h: 10,
            // Row by row, black at the top to white at the bottom: row r's value is r / 9, each
            // row a step above the last, so the blend between any two rises. (Row-major, four
            // columns a row: k / 4 is the row, the same value across it.)
            px: (0..40)
                .map(|k| (f64::from(k / 4) / 9.0 * 65535.0) as u16)
                .collect(),
        };
        let place = ImagePlace {
            width: 4.0,
            // The picture's own proportions would stand it 10 mm; the canvas shows it 40 mm.
            height: Some(40.0),
            ..Default::default()
        };
        // Down the picture's middle column, 100 samples from its top row to its bottom: every
        // sample a hair further down the slope, none level with the last.
        let mut last = -1.0;
        for k in 0..100 {
            let v = f64::from(k) * 9.0 / 99.0;
            let y = 40.0 - (v + 0.5) * 4.0;
            let value = place.value(&g, 2.0, y).unwrap();
            assert!(
                value > last,
                "no step down at sample {k}: {value} after {last}"
            );
            last = value;
        }
    }

    #[test]
    fn a_hairline_is_not_lost_between_samples() {
        // Not ported (upstream's comment, untested): a one-pixel white line on black, 0.1 mm
        // wide, sampled every 1 mm, still stands at the top at the nearest sample.
        let g = Gray {
            w: 400,
            h: 10,
            px: (0..4000)
                .map(|k| if k % 400 == 203 { 65535 } else { 0 })
                .collect(),
        };
        let r = ImageRelief {
            place: ImagePlace {
                width: 40.0,
                ..Default::default()
            },
            depth: 2.0,
        };
        let hm = r.heightmap(&g, 1.0, 1.0, 0.0, 3.0).unwrap();
        // The line is at x = 20.35 mm; the nearest sample column is at 20 mm.
        let row = &hm.z[0..hm.nx];
        assert_eq!(row.iter().filter(|&&z| z == 0.0).count(), 1, "{row:?}");
        assert!(row
            .iter()
            .filter(|&&z| z != 0.0)
            .all(|&z| (z + 2.0).abs() < 1e-12));
    }

    fn ramp() -> Gray {
        // A ramp from black (left) to white (right).
        Gray {
            w: 100,
            h: 50,
            px: (0..5000)
                .map(|k| (f64::from(k % 100) / 99.0 * 65535.0) as u16)
                .collect(),
        }
    }

    fn photo() -> PhotoSpec {
        PhotoSpec {
            angle_deg: 90.0,
            place: ImagePlace {
                width: 50.0,
                ..Default::default()
            },
            line_spacing: 1.0,
            ..Default::default()
        }
    }

    #[test]
    fn photo_grooves_follow_darkness() {
        // Ported from Carvepath's test of the same name (tests/image.rs).
        let g = ramp();
        let p = photo();
        // Black depth: grooves 1 mm apart just meet, 0.5 mm deep with a 90 degree bit.
        assert!((p.black_depth() - 0.5).abs() < 1e-9);
        let op = photo_vcarve(&g, &p).unwrap();
        let cuts: Vec<_> = op.passes[0]
            .moves
            .iter()
            .filter(|m| !m.rapid && m.to.z < 0.0)
            .map(|m| m.to)
            .collect();
        assert!(cuts.iter().all(|q| q.z >= -0.5 - 1e-9));
        // Deeper on the left (dark) than on the right.
        let depth_at = |x: f64| {
            cuts.iter()
                .filter(|q| (q.x - x).abs() < 1.0)
                .map(|q| -q.z)
                .fold(0.0, f64::max)
        };
        assert!(
            depth_at(0.5) > 0.45 && depth_at(48.0) < 0.05,
            "{} {}",
            depth_at(0.5),
            depth_at(48.0)
        );
        // 25 lines across 25 mm; rapids stay above the stock.
        assert!(op.passes[0]
            .moves
            .iter()
            .filter(|m| m.rapid)
            .all(|m| m.to.z > 0.0));
        let ys: BTreeSet<i64> = cuts.iter().map(|q| (q.y * 100.0).round() as i64).collect();
        assert_eq!(ys.len(), 25);
    }

    #[test]
    fn photo_grooves_lift_over_long_white_runs() {
        // Not ported: Carvepath never tested the lift. The halves image along X: black on the
        // right only, so each groove has one cutting run; along Y the grooves cross the black
        // half only, so the lines on the white half cut nothing. With white stripes 5 mm wide,
        // a 2 mm lift splits each line and a 10 mm one does not.
        let g = halves();
        let place = ImagePlace {
            width: 40.0,
            ..Default::default()
        };
        let rapids = |p: &PhotoSpec| {
            photo_vcarve(&g, p).unwrap().passes[0]
                .moves
                .iter()
                .filter(|m| m.rapid)
                .count()
        };
        let p = PhotoSpec {
            place: place.clone(),
            angle_deg: 90.0,
            ..Default::default()
        };
        // 20 lines, one run each: one rapid to the first, two (up, over) for each next.
        assert_eq!(rapids(&p), 1 + 2 * 19);
        let along_y = PhotoSpec {
            direction: LineDir::Y,
            ..p.clone()
        };
        // 40 lines across 40 mm; those on the black right half cut (x 20 to 40: 20 lines).
        assert_eq!(rapids(&along_y), 1 + 2 * 19);
        // Stripes: 8 bands 25 pixels (5 mm) wide, black and white in turn.
        let stripes = Gray {
            w: 200,
            h: 20,
            px: (0..4000)
                .map(|k| if (k % 200) / 25 % 2 == 0 { 0 } else { 65535 })
                .collect(),
        };
        let lifts = |lift: f64| {
            photo_vcarve(
                &stripes,
                &PhotoSpec {
                    lift_length: lift,
                    ..p.clone()
                },
            )
            .unwrap()
            .passes[0]
                .moves
                .iter()
                .filter(|m| m.rapid)
                .count()
        };
        // 4 lines (4 mm high image), 4 black bands each.
        assert_eq!(lifts(2.0), 1 + 2 * (4 * 4 - 1));
        assert_eq!(lifts(10.0), 1 + 2 * 3);
    }

    #[test]
    fn hostile_images_and_parameters_are_refused() {
        // Not ported: Carvepath never tested these refusals. Upstream's messages for its own
        // checks; the crate's for the image's shape, the finiteness and the point cap.
        let g = ramp();
        let err = |p: PhotoSpec| photo_vcarve(&g, &p).unwrap_err();
        let msg = |p: PhotoSpec| err(p).to_string();
        assert_eq!(
            photo_vcarve(
                &Gray {
                    w: 10,
                    h: 10,
                    px: vec![0; 99]
                },
                &photo()
            ),
            Err(ImageError::BadImage)
        );
        for width in [0.0, f64::NAN] {
            assert_eq!(
                msg(PhotoSpec {
                    place: ImagePlace {
                        width,
                        ..Default::default()
                    },
                    ..photo()
                }),
                "image width must be above 0"
            );
        }
        // A height given but not above 0; a NaN one is refused as not finite first.
        for height in [0.0, -1.0] {
            assert_eq!(
                msg(PhotoSpec {
                    place: ImagePlace {
                        height: Some(height),
                        ..Default::default()
                    },
                    ..photo()
                }),
                "image height must be above 0"
            );
        }
        assert_eq!(
            err(PhotoSpec {
                place: ImagePlace {
                    height: Some(f64::NAN),
                    ..Default::default()
                },
                ..photo()
            }),
            ImageError::NotFinite
        );
        for angle in [0.0, 180.0, f64::NAN] {
            assert_eq!(
                msg(PhotoSpec {
                    angle_deg: angle,
                    ..photo()
                }),
                "Photo V-carve needs a V-bit (angle between 0 and 180 degrees)"
            );
        }
        for s in [0.0, -1.0, f64::NAN] {
            assert_eq!(
                msg(PhotoSpec {
                    line_spacing: s,
                    ..photo()
                }),
                "line spacing must be above 0"
            );
        }
        assert_eq!(
            msg(PhotoSpec {
                min_depth: 0.6,
                ..photo()
            }),
            "min_depth must be between 0 and the black depth"
        );
        for p in [
            PhotoSpec {
                max_depth: f64::INFINITY,
                ..photo()
            },
            PhotoSpec {
                min_depth: f64::NAN,
                ..photo()
            },
            PhotoSpec {
                line_spacing: f64::INFINITY,
                ..photo()
            },
            PhotoSpec {
                place: ImagePlace {
                    width: f64::INFINITY,
                    ..Default::default()
                },
                ..photo()
            },
            PhotoSpec {
                place: ImagePlace {
                    x: f64::NAN,
                    width: 50.0,
                    ..Default::default()
                },
                ..photo()
            },
        ] {
            assert_eq!(err(p), ImageError::NotFinite);
        }
        assert_eq!(
            msg(PhotoSpec {
                line_spacing: 30.0,
                ..photo()
            }),
            "the image is narrower than one line spacing"
        );
        // A hair-thin spacing on a metre-wide image: the 2:1 image is 500 mm high, so 5e8 lines.
        assert_eq!(
            err(PhotoSpec {
                line_spacing: 1e-6,
                place: ImagePlace {
                    width: 1000.0,
                    ..Default::default()
                },
                ..photo()
            }),
            ImageError::TooManyPoints
        );
        let white = Gray {
            w: 10,
            h: 10,
            px: vec![65535; 100],
        };
        assert_eq!(
            photo_vcarve(&white, &photo()).unwrap_err().to_string(),
            "the image is white throughout: nothing to carve"
        );
        // Reliefs.
        let r = ImageRelief {
            place: ImagePlace {
                width: 50.0,
                ..Default::default()
            },
            depth: 3.0,
        };
        let rel =
            |r: &ImageRelief, res: f64, top: f64| r.heightmap(&g, res, 1.0, top, 3.0).unwrap_err();
        for depth in [0.0, f64::NAN] {
            assert_eq!(
                rel(&ImageRelief { depth, ..r.clone() }, 0.0, 0.0).to_string(),
                "relief depth must be above 0"
            );
        }
        assert_eq!(
            rel(
                &ImageRelief {
                    depth: f64::INFINITY,
                    ..r.clone()
                },
                0.0,
                0.0
            ),
            ImageError::NotFinite
        );
        assert_eq!(rel(&r, f64::INFINITY, 0.0), ImageError::NotFinite);
        assert_eq!(rel(&r, 0.0, f64::NAN), ImageError::NotFinite);
        assert_eq!(rel(&r, 0.0, -1.0), ImageError::TopOffsetNegative);
        // A tiny explicit resolution is coarsened to the sample cap.
        let hm = r.heightmap(&g, 1e-6, 1.0, 0.0, 3.0).unwrap();
        assert!(hm.nx * hm.ny <= crate::heightmap::MAX_SAMPLES);
        // A subnormal one can't be coarsened (5e-324 * 1.1 is 5e-324): refused, not a hang.
        for res in [5e-324, 4.0 * 5e-324] {
            assert_eq!(rel(&r, res, 0.0), ImageError::ResolutionTooFine);
        }
    }

    /// The cutting runs of a photo toolpath: the moves between its rapids.
    fn runs(op: &crate::Toolpath) -> Vec<Vec<cad_values::Vec3>> {
        let mut out: Vec<Vec<cad_values::Vec3>> = vec![Vec::new()];
        for m in &op.passes[0].moves {
            match (m.rapid, out.last_mut()) {
                (true, Some(cur)) if !cur.is_empty() => out.push(Vec::new()),
                (false, Some(cur)) => cur.push(m.to),
                _ => {}
            }
        }
        out.retain(|r| r.len() > 1);
        out
    }

    /// CAMCarve/routing#79: grooves at an angle, cross-hatched, and alongside a drawn line, over
    /// a black picture 50 by 25 mm.
    #[test]
    fn grooves_at_an_angle_cross_hatched_and_following_a_line() {
        let g = Gray {
            w: 100,
            h: 50,
            px: vec![0; 5000],
        };
        let base = PhotoSpec {
            min_depth: 0.1,
            lift_length: 0.0,
            ..photo()
        };
        let inside = |q: &cad_values::Vec3| {
            (-1e-9..=50.0 + 1e-9).contains(&q.x) && (-1e-9..=25.0 + 1e-9).contains(&q.y)
        };
        // At 30 degrees: every run is straight along 30 degrees, and on the picture.
        let p = PhotoSpec {
            direction: LineDir::Angle,
            line_angle_deg: 30.0,
            ..base.clone()
        };
        let angled = runs(&photo_vcarve(&g, &p).unwrap());
        assert!(angled.len() > 20);
        for run in &angled {
            assert!(run.iter().all(inside));
            let (a, b) = (run[0], run[run.len() - 1]);
            let along = det::atan2(b.y - a.y, b.x - a.x)
                .to_degrees()
                .rem_euclid(180.0);
            assert!((along - 30.0).abs() < 1e-6, "{along}");
        }
        // Cross-hatched along X: the 25 grooves along X, then the 50 along Y.
        let p = PhotoSpec {
            cross_hatch: true,
            ..base.clone()
        };
        let hatched = runs(&photo_vcarve(&g, &p).unwrap());
        let along_x = hatched
            .iter()
            .filter(|r| (r[0].y - r[r.len() - 1].y).abs() < 1e-9)
            .count();
        assert_eq!((along_x, hatched.len()), (25, 75));
        // Alongside a straight line through the middle: grooves along X a spacing apart, the
        // picture's 25 and one more on its edge.
        let p = PhotoSpec {
            direction: LineDir::Follow,
            guide: vec![Vec2::new(10.0, 12.5), Vec2::new(40.0, 12.5)],
            ..base.clone()
        };
        let straight = runs(&photo_vcarve(&g, &p).unwrap());
        for run in &straight {
            assert!(run.iter().all(inside));
            let off = run[0].y - 12.5;
            assert!(run.iter().all(|q| (q.y - run[0].y).abs() < 1e-9));
            assert!(
                (off - off.round()).abs() < 1e-9,
                "a whole spacing off: {off}"
            );
        }
        assert!(straight.len() >= 25, "{}", straight.len());
        // Alongside a quarter circle of radius 20 about (0, 0): every point a whole spacing
        // from the circle, as near as the half-pixel step allows, none looping back nearer.
        let arc: Vec<Vec2> = (0..=90)
            .map(|i| {
                let a = f64::from(i).to_radians();
                Vec2::new(20.0 * det::cos(a), 20.0 * det::sin(a))
            })
            .collect();
        let p = PhotoSpec {
            direction: LineDir::Follow,
            guide: arc,
            ..base.clone()
        };
        let curved = runs(&photo_vcarve(&g, &p).unwrap());
        assert!(curved.len() > 20);
        for q in curved.iter().flatten() {
            assert!(inside(q));
            // The quarter circle's own points; past its ends the line runs on straight.
            if q.x > 0.0 && q.y > 0.0 {
                let off = det::hypot(q.x, q.y) - 20.0;
                assert!((off - off.round()).abs() < 0.3, "{off} at {q:?}");
            }
        }
        // Round a closed ring of radius 8 about the picture's middle: rings a spacing apart.
        let ring: Vec<Vec2> = (0..=72)
            .map(|i| {
                let a = f64::from(i * 5).to_radians();
                Vec2::new(25.0 + 8.0 * det::cos(a), 12.5 + 8.0 * det::sin(a))
            })
            .collect();
        let p = PhotoSpec {
            direction: LineDir::Follow,
            guide: ring,
            ..base.clone()
        };
        let rings = runs(&photo_vcarve(&g, &p).unwrap());
        for q in rings.iter().flatten() {
            let off = det::hypot(q.x - 25.0, q.y - 12.5) - 8.0;
            assert!((off - off.round()).abs() < 0.3, "{off} at {q:?}");
        }
        // The innermost ring is about the middle, a spacing or less from it.
        let nearest = rings
            .iter()
            .flatten()
            .map(|q| det::hypot(q.x - 25.0, q.y - 12.5))
            .fold(f64::MAX, f64::min);
        assert!(nearest < 1.3, "{nearest}");
        // Refusals: nothing to follow, and following cross-hatched.
        let none = PhotoSpec {
            direction: LineDir::Follow,
            ..base.clone()
        };
        assert_eq!(photo_vcarve(&g, &none).err(), Some(ImageError::NoGuide));
        let both = PhotoSpec {
            cross_hatch: true,
            guide: vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)],
            ..none
        };
        assert_eq!(
            photo_vcarve(&g, &both).err(),
            Some(ImageError::FollowCrossHatch)
        );
    }
}
