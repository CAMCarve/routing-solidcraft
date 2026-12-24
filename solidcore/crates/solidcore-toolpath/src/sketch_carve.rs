//! Sketch carving: the look of a pencil sketch along drawn lines. A V-bit cuts many short strokes
//! along each line, each a little off the line and askew, dipping in and out so it swells and
//! tapers; short hatch strokes may cross the line for shading. The same settings and seed give the
//! same strokes.

use cad_geom::det;
use cad_geom::prelude::*;
use cad_values::{Vec2, Vec3};

use super::curve::Path;
use super::cutter::{Cutter, CutterShape};
use super::strokes::{dip, stroke_points, Random};
use super::texture::MAX_STROKE_LENGTH;
use super::{Pass, Toolpath};

/// The most strokes one toolpath may cut.
pub const MAX_SKETCH_STROKES: usize = 20_000;
/// The most moves one toolpath may cut, worked out before any is made.
pub const MAX_SKETCH_MOVES: usize = 250_000;
/// The most layers of strokes over a line.
pub const MAX_SKETCH_LAYERS: u32 = 5;
/// A stroke's points are at most this far apart along it, mm.
const SAMPLE_STEP: f64 = 0.5;
/// A line turning more than this many degrees at a point has a corner there: strokes end at it and
/// new ones start, as a hand draws.
const SHARP_DEG: f64 = 35.0;
/// Shorter than this, a step has no direction.
const TINY: f64 = 1e-9;

/// Sketch carving's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct SketchSpec {
    /// The V-bit.
    pub tool: Cutter,
    /// The deepest a stroke goes, mm; the spread only makes strokes shallower.
    pub depth: f64,
    /// A stroke's length, mm.
    pub length: f64,
    /// How far along the line each stroke starts from the last, mm: at most the length.
    pub spacing: f64,
    /// How far a stroke may stray either side of the line, mm.
    pub wander: f64,
    /// How many layers of strokes are laid over each line, each with its own randomness.
    pub layers: u32,
    /// Short strokes across the line, for shading: their length, spacing and angle to the line.
    pub hatch: Option<Hatch>,
    /// 0 to 1: how much a stroke's length, place and depth vary (its depth only shallower).
    pub spread: f64,
    /// Another number, another pattern from the same settings.
    pub seed: u32,
}

/// Hatching across a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hatch {
    /// A hatch stroke's length, mm.
    pub length: f64,
    /// How far apart the hatch strokes are along the line, mm.
    pub spacing: f64,
    /// Their angle to the line, degrees: above 0, below 180.
    pub angle_deg: f64,
}

/// Why sketch carving cannot be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SketchError {
    /// The depth, length or spacing is not above 0, or the length is past [`MAX_STROKE_LENGTH`].
    Invalid,
    /// The spacing is more than the length: the line would read as dashes.
    Gaps,
    /// The wander is below 0.
    Wander,
    /// The layers are not 1 to [`MAX_SKETCH_LAYERS`].
    Layers,
    /// The spread is not 0 to 1.
    Spread,
    /// A hatch length or spacing is not above 0, or its angle is not above 0 and below 180.
    Hatch,
    /// The tool is not a V-bit.
    NotVBit,
    /// More strokes or moves than a toolpath may cut.
    TooMany,
}

impl std::fmt::Display for SketchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SketchError::Invalid => write!(
                f,
                "sketch carving: the depth, the stroke length and the spacing must be above 0, the length at most {MAX_STROKE_LENGTH} mm"
            ),
            SketchError::Gaps => write!(f, "sketch carving: the spacing must be at most the stroke length, or the line reads as dashes"),
            SketchError::Wander => write!(f, "sketch carving: the wander must be 0 or more"),
            SketchError::Layers => write!(f, "sketch carving: the layers must be from 1 to {MAX_SKETCH_LAYERS}"),
            SketchError::Spread => write!(f, "sketch carving: the spread must be from 0 to 1"),
            SketchError::Hatch => write!(
                f,
                "sketch carving: the hatching's length and spacing must be above 0, its angle above 0 and below 180 degrees"
            ),
            SketchError::NotVBit => write!(f, "sketch carving is cut with a V-bit, whose strokes taper to a point"),
            SketchError::TooMany => write!(
                f,
                "sketch carving: more than {MAX_SKETCH_STROKES} strokes or {MAX_SKETCH_MOVES} moves: widen the spacing, or carve fewer lines"
            ),
        }
    }
}

impl std::error::Error for SketchError {}

impl SketchSpec {
    /// The spec's checks. The comparisons are negated, so NaN is refused too.
    ///
    /// # Errors
    ///
    /// A value out of its bounds ([`SketchError`]).
    pub fn validate(&self) -> Result<(), SketchError> {
        if !matches!(self.tool.shape, CutterShape::VBit { .. }) {
            return Err(SketchError::NotVBit);
        }
        let positive = |v: f64| v > 0.0 && v.is_finite();
        if !(positive(self.depth)
            && positive(self.length)
            && positive(self.spacing)
            && self.length <= MAX_STROKE_LENGTH)
        {
            return Err(SketchError::Invalid);
        }
        if self.spacing > self.length {
            return Err(SketchError::Gaps);
        }
        if !(self.wander >= 0.0 && self.wander.is_finite()) {
            return Err(SketchError::Wander);
        }
        if !(1..=MAX_SKETCH_LAYERS).contains(&self.layers) {
            return Err(SketchError::Layers);
        }
        if !(0.0..=1.0).contains(&self.spread) {
            return Err(SketchError::Spread);
        }
        if let Some(h) = self.hatch {
            if !(positive(h.length)
                && positive(h.spacing)
                && h.length <= MAX_STROKE_LENGTH
                && h.angle_deg > 0.0
                && h.angle_deg < 180.0)
            {
                return Err(SketchError::Hatch);
            }
        }
        Ok(())
    }
}

/// A run of a line between sharp corners, walked by its length.
struct Run {
    points: Vec<Vec2>,
    /// The length along the run to each point.
    at: Vec<f64>,
    /// At each point, the side the strokes lean to: the line's left, blended at a gentle bend.
    normals: Vec<Vec2>,
    closed: bool,
}

impl Run {
    fn new(mut pts: Vec<Vec2>, closed: bool) -> Option<Run> {
        if closed {
            if let Some(&first) = pts.first() {
                pts.push(first);
            }
        }
        let dirs: Vec<Vec2> = pts
            .windows(2)
            .filter_map(|w| {
                if let [a, b] = w {
                    (*b - *a).normalized()
                } else {
                    None
                }
            })
            .collect();
        if dirs.is_empty() {
            return None;
        }
        let mut at = Vec::with_capacity(pts.len());
        let mut total = 0.0;
        let mut last: Option<Vec2> = None;
        for &point in &pts {
            total += last.map_or(0.0, |l| l.dist(point));
            at.push(total);
            last = Some(point);
        }
        let left = |d: Vec2| Vec2::new(-d.y, d.x);
        let segs = dirs.len();
        let normals = (0..=segs)
            .map(|i| {
                let before = if i > 0 {
                    dirs.get(i - 1)
                } else if closed {
                    dirs.last()
                } else {
                    None
                };
                let after = if i < segs {
                    dirs.get(i)
                } else if closed {
                    dirs.first()
                } else {
                    None
                };
                match (before, after) {
                    (Some(&a), Some(&b)) => {
                        (left(a) + left(b)).normalized().unwrap_or_else(|| left(b))
                    }
                    (Some(&a), None) => left(a),
                    (None, Some(&b)) => left(b),
                    (None, None) => Vec2::new(0.0, 1.0),
                }
            })
            .collect();
        Some(Run {
            points: pts,
            at,
            normals,
            closed,
        })
    }

    fn length(&self) -> f64 {
        self.at.last().copied().unwrap_or(0.0)
    }

    /// The point `s` along the run (wrapped round a closed one), the side there, and the way the
    /// line runs.
    fn place(&self, s: f64) -> (Vec2, Vec2, Vec2) {
        let total = self.length();
        let s = if self.closed && total > 0.0 {
            s.rem_euclid(total)
        } else {
            s.clamp(0.0, total)
        };
        let i = self
            .at
            .partition_point(|&a| a <= s)
            .clamp(1, self.at.len().max(2) - 1);
        let get = |v: &Vec<f64>, k: usize| v.get(k).copied().unwrap_or(0.0);
        let (a0, a1) = (get(&self.at, i - 1), get(&self.at, i));
        let t = if a1 - a0 > TINY {
            (s - a0) / (a1 - a0)
        } else {
            0.0
        };
        let (p0, p1) = (
            self.points.get(i - 1).copied().unwrap_or_default(),
            self.points.get(i).copied().unwrap_or_default(),
        );
        let (n0, n1) = (
            self.normals.get(i - 1).copied().unwrap_or_default(),
            self.normals.get(i).copied().unwrap_or_default(),
        );
        let along = (p1 - p0).normalized().unwrap_or(Vec2::new(1.0, 0.0));
        (
            p0.lerp(p1, t),
            n0.lerp(n1, t)
                .normalized()
                .unwrap_or_else(|| Vec2::new(-along.y, along.x)),
            along,
        )
    }
}

/// A line split at its sharp corners. A closed line with none stays one closed run; one with
/// corners is opened at one and split at every one.
fn runs(path: &Path) -> Vec<Run> {
    let mut pts: Vec<Vec2> = Vec::with_capacity(path.points.len());
    for &point in &path.points {
        if pts.last().is_none_or(|l: &Vec2| l.dist(point) > TINY) {
            pts.push(point);
        }
    }
    if path.closed
        && pts.len() > 2
        && pts
            .first()
            .zip(pts.last())
            .is_some_and(|(a, b)| a.dist(*b) <= TINY)
    {
        pts.pop();
    }
    let count = pts.len();
    if count < 2 {
        return Vec::new();
    }
    let sharp = SHARP_DEG.to_radians();
    let turn_at = |i: usize| -> bool {
        let (Some(prev), Some(here), Some(next)) = (
            if i == 0 {
                if path.closed {
                    pts.last()
                } else {
                    None
                }
            } else {
                pts.get(i - 1)
            },
            pts.get(i),
            if i + 1 == count {
                if path.closed {
                    pts.first()
                } else {
                    None
                }
            } else {
                pts.get(i + 1)
            },
        ) else {
            return false;
        };
        let (into, out_of) = (*here - *prev, *next - *here);
        det::atan2(into.cross(out_of), into.dot(out_of)).abs() > sharp
    };
    let corners: Vec<usize> = (0..count).filter(|&i| turn_at(i)).collect();
    if path.closed && corners.is_empty() {
        return Run::new(pts, true).into_iter().collect();
    }
    // Open: from each corner (and the ends) to the next. Closed: round from the first corner.
    let (start, total) = if path.closed {
        (corners.first().copied().unwrap_or(0), count + 1)
    } else {
        (0, count)
    };
    let mut out = Vec::new();
    let mut current: Vec<Vec2> = Vec::new();
    for step in 0..total {
        let index = (start + step) % count;
        let Some(&point) = pts.get(index) else {
            continue;
        };
        current.push(point);
        if step > 0 && corners.contains(&index) {
            out.extend(Run::new(std::mem::take(&mut current), false));
            current.push(point);
        }
    }
    out.extend(Run::new(current, false));
    out
}

/// The carving's strokes along `paths`, each stroke one pass that starts and ends at the surface.
///
/// # Errors
///
/// A spec out of its bounds, or more strokes or moves than a toolpath may cut ([`SketchError`]).
pub fn sketch_carve(paths: &[Path], p: &SketchSpec) -> Result<Toolpath, SketchError> {
    p.validate()?;
    let runs: Vec<Run> = paths.iter().flat_map(runs).collect();
    // The work, counted before any of it is made: each stroke at its longest.
    // At least the eight steps every stroke is cut in, and its two ends.
    let points_in =
        |length: f64| ((length / SAMPLE_STEP).ceil().max(8.0) as usize).saturating_add(2);
    let longest = p.length * (1.0 + p.spread);
    let (mut strokes, mut moves) = (0usize, 0usize);
    for run in &runs {
        let along = ((run.length() / p.spacing).ceil() as usize).saturating_add(1);
        let n = along.saturating_mul(p.layers as usize);
        strokes = strokes.saturating_add(n);
        moves = moves.saturating_add(n.saturating_mul(points_in(longest)));
        if let Some(h) = p.hatch {
            let across = (run.length() / h.spacing).ceil() as usize;
            strokes = strokes.saturating_add(across);
            moves =
                moves.saturating_add(across.saturating_mul(points_in(h.length * (1.0 + p.spread))));
        }
    }
    if strokes > MAX_SKETCH_STROKES || moves > MAX_SKETCH_MOVES {
        return Err(SketchError::TooMany);
    }
    let mut random = Random::new(p.seed);
    let mut passes: Vec<Pass> = Vec::new();
    for run in &runs {
        let total = run.length();
        for layer in 0..p.layers {
            // Each layer starts a share of the spacing on, so its strokes fall between the last one's.
            let phase = p.spacing * f64::from(layer) / f64::from(p.layers);
            let mut layer_cuts: Vec<Pass> = Vec::new();
            let count = if run.closed {
                (total / p.spacing).ceil().max(1.0) as usize
            } else {
                ((total - phase) / p.spacing).ceil().max(1.0) as usize
            };
            for index in 0..count {
                // Five draws a stroke, whatever becomes of it, so a stroke's numbers don't hang on
                // its neighbours.
                let (u_len, u_depth, u_at, u_lean0, u_lean1) = (
                    random.unit(),
                    random.unit(),
                    random.unit(),
                    random.unit(),
                    random.unit(),
                );
                let length =
                    (p.length * (1.0 + p.spread * (2.0 * u_len - 1.0))).max(p.length * 0.1);
                let depth = p.depth * (1.0 - p.spread * u_depth);
                let mut from =
                    phase + p.spacing * index as f64 + p.spread * p.spacing * (u_at - 0.5);
                let mut to = from + length;
                if !run.closed {
                    // Shortened at the line's ends, its whole dip kept; one too short to read is
                    // moved back to end at the line's end.
                    from = from.max(0.0);
                    to = to.min(total);
                    let least = (p.length * 0.25).min(total);
                    if to - from < least {
                        from = (to - least).max(0.0);
                    }
                }
                let leans = (
                    p.wander * (2.0 * u_lean0 - 1.0),
                    p.wander * (2.0 * u_lean1 - 1.0),
                );
                layer_cuts.push(stroke(run, from, to, depth, leans));
            }
            // Every other layer of an open line runs back, so there's no long travel to its start.
            if !run.closed && layer % 2 == 1 {
                layer_cuts.reverse();
                for cut in &mut layer_cuts {
                    cut.moves.reverse();
                }
            }
            passes.extend(layer_cuts);
        }
        if let Some(h) = p.hatch {
            let hatches = (total / h.spacing).ceil() as usize;
            let (sin, cos) = det::sin_cos(h.angle_deg.to_radians());
            // After an odd number of layers an open line's last stroke is at its end: the
            // hatching starts there.
            let back = !run.closed && p.layers % 2 == 1;
            for index in 0..hatches {
                let index = if back { hatches - 1 - index } else { index };
                let (u_len, u_depth) = (random.unit(), random.unit());
                let length =
                    (h.length * (1.0 + p.spread * (2.0 * u_len - 1.0))).max(h.length * 0.1);
                let depth = p.depth * (1.0 - p.spread * u_depth);
                let (mid, _, along) = run.place(h.spacing * (index as f64 + 0.5));
                let across =
                    Vec2::new(along.x * cos - along.y * sin, along.x * sin + along.y * cos);
                let points = stroke_points(0.0, length, [0.0, length], SAMPLE_STEP)
                    .into_iter()
                    .map(|x| {
                        let t = x / length;
                        let point = mid + across * (length * (t - 0.5));
                        Vec3::new(point.x, point.y, dip(depth, t))
                    });
                passes.push(Pass::cut(points));
            }
        }
    }
    Ok(Toolpath {
        passes,
        ..Toolpath::default()
    })
}

/// One stroke along a run from `from` to `to`, leaning from `leans.0` at its start to `leans.1` at
/// its end, dipping to `depth`.
fn stroke(run: &Run, from: f64, to: f64, depth: f64, leans: (f64, f64)) -> Pass {
    let length = to - from;
    Pass::cut(
        stroke_points(from, length, [from, to], SAMPLE_STEP)
            .into_iter()
            .map(|x| {
                let t = if length > 0.0 {
                    (x - from) / length
                } else {
                    0.0
                };
                let (on, side, _) = run.place(from + (to - from) * t);
                let point = on + side * (leans.0 * (1.0 - t) + leans.1 * t);
                Vec3::new(point.x, point.y, dip(depth, t))
            }),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn spec() -> SketchSpec {
        SketchSpec {
            tool: Cutter {
                diameter: 6.35,
                shape: CutterShape::VBit {
                    angle_deg: 60.0,
                    tip_diameter: 0.0,
                },
            },
            depth: 0.8,
            length: 12.0,
            spacing: 8.0,
            wander: 0.6,
            layers: 2,
            hatch: None,
            spread: 0.3,
            seed: 1,
        }
    }

    fn line(points: &[(f64, f64)], closed: bool) -> Path {
        Path {
            points: points.iter().map(|&(x, y)| Vec2::new(x, y)).collect(),
            closed,
        }
    }

    fn square() -> Path {
        line(&[(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)], true)
    }

    /// How far `q` is from the square's sides.
    fn off_square(q: Vec2) -> f64 {
        let inside =
            q.x.abs()
                .min((q.x - 40.0).abs())
                .min(q.y.abs())
                .min((q.y - 40.0).abs());
        let past = (-q.x).max(q.x - 40.0).max(-q.y).max(q.y - 40.0).max(0.0);
        inside.max(past)
    }

    #[test]
    fn a_seed_gives_the_same_strokes_and_another_seed_others() {
        let a = sketch_carve(&[square()], &spec()).unwrap();
        let b = sketch_carve(&[square()], &spec()).unwrap();
        let c = sketch_carve(&[square()], &SketchSpec { seed: 2, ..spec() }).unwrap();
        assert_eq!(a.passes, b.passes);
        assert_ne!(a.passes, c.passes);
    }

    /// No stroke goes deeper than the depth, even at the most spread; each starts and ends at the
    /// surface and strays no farther than the wander from the line.
    #[test]
    fn strokes_stay_near_the_line_and_within_the_depth() {
        for spread in [0.0, 1.0] {
            let tp = sketch_carve(&[square()], &SketchSpec { spread, ..spec() }).unwrap();
            assert!(!tp.passes.is_empty());
            for pass in &tp.passes {
                let (first, last) = (pass.moves[0].to, pass.moves.last().unwrap().to);
                assert!(first.z.abs() < 1e-9 && last.z.abs() < 1e-9);
                for m in &pass.moves {
                    assert!(m.to.z >= -0.8 - 1e-9, "{:?}", m.to);
                    assert!(
                        off_square(Vec2::new(m.to.x, m.to.y)) <= 0.6 + 1e-6,
                        "{:?}",
                        m.to
                    );
                }
            }
        }
    }

    /// Strokes end at a square's corners: no step within a stroke is longer than the sampling
    /// allows, and none turns a corner.
    #[test]
    fn strokes_end_at_sharp_corners() {
        let tp = sketch_carve(
            &[square()],
            &SketchSpec {
                spread: 1.0,
                wander: 0.0,
                ..spec()
            },
        )
        .unwrap();
        for pass in &tp.passes {
            for w in pass.moves.windows(2) {
                let (a, b) = (w[0].to, w[1].to);
                assert!(Vec2::new(a.x, a.y).dist(Vec2::new(b.x, b.y)) <= SAMPLE_STEP + 1e-9);
            }
            let (a, b) = (pass.moves[0].to, pass.moves.last().unwrap().to);
            assert!(
                (a.x - b.x).abs() < 1e-6 || (a.y - b.y).abs() < 1e-6,
                "a stroke along one side: {a:?} to {b:?}"
            );
        }
    }

    /// A circle has no corners: its strokes run on across its first point, with no seam.
    #[test]
    fn a_closed_curve_has_no_seam() {
        let circle: Vec<(f64, f64)> = (0..90)
            .map(|i| {
                let (s, c) = det::sin_cos(f64::from(i) * 4.0_f64.to_radians());
                (20.0 * c, 20.0 * s)
            })
            .collect();
        let tp = sketch_carve(
            &[line(&circle, true)],
            &SketchSpec {
                spread: 0.0,
                wander: 0.0,
                layers: 1,
                ..spec()
            },
        )
        .unwrap();
        // The last stroke starts short of the first point and ends past it.
        let last = tp.passes.last().unwrap();
        let (a, b) = (last.moves[0].to, last.moves.last().unwrap().to);
        assert!(a.y < -1.0 && b.y > 1.0, "{a:?} to {b:?}");
    }

    /// An open line's last stroke is shortened at its end, its dip whole.
    #[test]
    fn an_open_line_ends_with_a_whole_dip() {
        let tp = sketch_carve(
            &[line(&[(0.0, 0.0), (30.0, 0.0)], false)],
            &SketchSpec {
                spread: 0.0,
                wander: 0.0,
                layers: 1,
                ..spec()
            },
        )
        .unwrap();
        let last = tp.passes.last().unwrap();
        let end = last.moves.last().unwrap().to;
        assert!((end.x - 30.0).abs() < 1e-9 && end.z.abs() < 1e-9, "{end:?}");
        let deepest = last.moves.iter().map(|m| m.to.z).fold(0.0, f64::min);
        assert!((deepest + 0.8).abs() < 0.01, "{deepest}");
    }

    /// Hatch strokes cross the line at their angle, centred on it.
    #[test]
    fn hatch_strokes_cross_at_their_angle() {
        let hatch = Hatch {
            length: 4.0,
            spacing: 1.5,
            angle_deg: 60.0,
        };
        let tp = sketch_carve(
            &[line(&[(0.0, 0.0), (30.0, 0.0)], false)],
            &SketchSpec {
                hatch: Some(hatch),
                spread: 0.0,
                wander: 0.0,
                layers: 1,
                ..spec()
            },
        )
        .unwrap();
        let crossing: Vec<&Pass> = tp
            .passes
            .iter()
            .filter(|q| (q.moves[0].to.y - q.moves.last().unwrap().to.y).abs() > 1.0)
            .collect();
        assert_eq!(crossing.len(), 20);
        for q in crossing {
            let (a, b) = (q.moves[0].to, q.moves.last().unwrap().to);
            let angle = det::atan2(b.y - a.y, b.x - a.x).to_degrees();
            assert!((angle - 60.0).abs() < 1e-6, "{angle}");
            assert!(((a.y + b.y) / 2.0).abs() < 1e-9);
        }
    }

    #[test]
    fn what_cannot_be_carved_is_refused() {
        let paths = [square()];
        let refused = |s: SketchSpec| sketch_carve(&paths, &s).unwrap_err();
        assert_eq!(
            refused(SketchSpec {
                depth: 0.0,
                ..spec()
            }),
            SketchError::Invalid
        );
        assert_eq!(
            refused(SketchSpec {
                spacing: 13.0,
                ..spec()
            }),
            SketchError::Gaps
        );
        assert_eq!(
            refused(SketchSpec {
                wander: -0.1,
                ..spec()
            }),
            SketchError::Wander
        );
        assert_eq!(
            refused(SketchSpec {
                layers: 6,
                ..spec()
            }),
            SketchError::Layers
        );
        assert_eq!(
            refused(SketchSpec {
                spread: 1.5,
                ..spec()
            }),
            SketchError::Spread
        );
        for angle_deg in [0.0, 180.0] {
            let hatch = Some(Hatch {
                length: 4.0,
                spacing: 1.5,
                angle_deg,
            });
            assert_eq!(refused(SketchSpec { hatch, ..spec() }), SketchError::Hatch);
        }
        assert_eq!(
            refused(SketchSpec {
                tool: Cutter {
                    diameter: 6.0,
                    shape: CutterShape::Flat
                },
                ..spec()
            }),
            SketchError::NotVBit
        );
        let long = line(&[(0.0, 0.0), (20_000.0, 0.0)], false);
        assert_eq!(
            sketch_carve(
                &[long],
                &SketchSpec {
                    spacing: 1.0,
                    ..spec()
                }
            )
            .unwrap_err(),
            SketchError::TooMany
        );
    }

    /// Strokes on a zigzag of 0.42 mm sides, each stopped at a corner, still reach their depth,
    /// and so do short hatch strokes.
    #[test]
    fn short_strokes_reach_their_depth() {
        let zig: Vec<(f64, f64)> = (0..40)
            .map(|k| (0.3 * f64::from(k), if k % 2 == 0 { 0.0 } else { 0.3 }))
            .collect();
        let even = SketchSpec {
            spread: 0.0,
            ..spec()
        };
        let t = sketch_carve(&[line(&zig, false)], &even).unwrap();
        assert!(t.passes.len() > 30, "{}", t.passes.len());
        for pass in &t.passes {
            let deepest = pass.moves.iter().map(|m| m.to.z).fold(0.0, f64::min);
            assert!((deepest + 0.8).abs() < 1e-9, "{deepest}");
        }
        let hatched = SketchSpec {
            hatch: Some(Hatch {
                spacing: 4.0,
                length: 0.4,
                angle_deg: 60.0,
            }),
            layers: 1,
            ..even
        };
        let t = sketch_carve(&[line(&[(0.0, 0.0), (40.0, 0.0)], false)], &hatched).unwrap();
        let short: Vec<&Pass> = t.passes.iter().filter(|p| p.moves.len() == 9).collect();
        assert!(short.len() >= 10, "{}", short.len());
        for pass in short {
            let deepest = pass.moves.iter().map(|m| m.to.z).fold(0.0, f64::min);
            assert!((deepest + 0.8).abs() < 1e-9, "{deepest}");
        }
    }

    /// A tiny spacing is refused as too much work, never an overflow.
    #[test]
    fn a_tiny_spacing_is_too_many() {
        let p = SketchSpec {
            spacing: 1e-300,
            ..spec()
        };
        assert_eq!(sketch_carve(&[square()], &p), Err(SketchError::TooMany));
    }

    /// On an open line every other layer runs back: the second layer starts near the end the
    /// first finished at.
    #[test]
    fn the_layers_of_an_open_line_run_back_and_forth() {
        let p = SketchSpec {
            spread: 0.0,
            wander: 0.0,
            ..spec()
        };
        let t = sketch_carve(&[line(&[(0.0, 0.0), (100.0, 0.0)], false)], &p).unwrap();
        let per_layer = t.passes.len() / 2;
        let first_end = t.passes[per_layer - 1].moves.last().unwrap().to.x;
        let second_start = t.passes[per_layer].moves[0].to.x;
        assert!(
            first_end > 90.0 && second_start > 85.0,
            "{first_end} {second_start}"
        );
    }
}
