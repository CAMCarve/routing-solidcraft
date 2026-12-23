//! Fluting: the tool runs along each open line, its depth following the ramp profile — full
//! depth along the whole line, ramping down from the start, up to the end, or both (a flute
//! that tapers in and out) — in passes no deeper than the pass depth.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`FluteRamp`, `FluteParams`,
//! `flute`, `flute_factor`).
//!
//! | Rust            | Upstream         |
//! |-----------------|------------------|
//! | [`FluteRamp`]   | `FluteRamp`      |
//! | [`FluteSpec`]   | `FluteParams`    |
//! | [`flute`]       | `flute`          |
//! | [`FluteError`]  | the `Error`      |
//!
//! Deviations: the result is this crate's [`Toolpath`](crate::Toolpath) (passes, dwell,
//! warnings); upstream's `Operation` also carries the name and the tool (the feature crate's,
//! P2). Upstream's `[f64; 2]`/`[f64; 3]` points are [`Vec2`]/[`Vec3`]s and its `len2` is
//! [`Vec2Geom::dist`] (the pinned `det::hypot`, the same bits). [`FluteSpec::step`] is carried
//! for the feature crate's parameter parity but the operation never reads it: upstream's flute
//! samples its lines at a fixed 0.5 mm so the ramps keep their shape, and so does this. Guards
//! where upstream panicked or hung: an empty path is skipped (upstream indexed `points[0]`),
//! and a segment's sample count is capped ([`MAX_SAMPLES`], where upstream's
//! `(len / 0.5).ceil() as usize` turned an infinite length into `usize::MAX` points). The
//! sampling, the cumulative arc lengths, the ramp shapes and the 0.002 mm simplification are
//! upstream's otherwise; [`flute`] runs [`ToolSpec::validate`] as upstream's did, and the depth
//! also carries `is_finite` (the review's finding: `+∞` passed and `pass_depths` gave nothing,
//! so the flute returned `Ok` with no passes, saying nothing).

use cad_geom::det;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};

use super::curve::{simplify, Path};
use super::depth::pass_depths;
use super::offset::{ToolError, ToolSpec};
use super::{Pass, Toolpath};

/// Samples per input segment, so an infinite length samples at the cap instead of
/// `usize::MAX` points (curve.rs's `MAX_CHORDS`, for the same reason).
const MAX_SAMPLES: usize = 1 << 16;

/// How a flute's depth ramps along its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FluteRamp {
    /// Full depth along the whole line.
    Full,
    /// Ramp down from the start.
    Start,
    /// Ramp up to the end.
    End,
    /// Both ends ramp: a flute that tapers in and out.
    #[default]
    Both,
}

/// The fluting operation's parameters: upstream's `FluteParams`. The defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct FluteSpec {
    /// Usually a ball nose or a V-bit.
    pub tool: ToolSpec,
    /// Depth below the stock's top, mm.
    pub depth: f64,
    /// How the depth ramps along the line.
    pub ramp: FluteRamp,
    /// Length of each ramp, mm (0: half the line, a full taper).
    pub ramp_length: f64,
    /// Each ramp as this percentage of its line's length, in place of `ramp_length`
    /// (CAMCarve/routing#77; `None`: by `ramp_length`). More than 0, at most 100.
    pub ramp_pct: Option<f64>,
    /// Smooth (eased) ramps instead of straight ones.
    pub smooth: bool,
    /// The offset's flattening step, mm. Carried for parameter parity; the operation samples
    /// its lines at 0.5 mm regardless (upstream's flute never read this).
    pub step: f64,
}

impl Default for FluteSpec {
    fn default() -> Self {
        FluteSpec {
            tool: ToolSpec {
                diameter: 6.35,
                pass_depth: 3.0,
                ..ToolSpec::default()
            },
            depth: 3.0,
            ramp: FluteRamp::Both,
            ramp_length: 0.0,
            ramp_pct: None,
            smooth: true,
            step: 0.15,
        }
    }
}

/// Why [`flute`] refused its parameters or found nothing to flute. Each message is upstream's,
/// verbatim; [`FluteError::Tool`] is the tool's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FluteError {
    /// The depth is not positive and finite (the review's finding: `+∞` passed and fluted
    /// nothing), or the ramp length is negative.
    DepthOrRampLengthInvalid,
    /// No open line to flute along.
    NoOpenLines,
    /// The ramp's percentage is not more than 0 and at most 100 (CAMCarve/routing#77).
    RampPercentInvalid,
    /// The tool failed [`ToolSpec::validate`]; the message is the tool's own, already prefixed
    /// with the operation's name.
    Tool(ToolError),
}

impl std::fmt::Display for FluteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FluteError::DepthOrRampLengthInvalid => {
                f.write_str("fluting: depth must be positive and ramp length not negative")
            }
            FluteError::RampPercentInvalid => f.write_str(
                "fluting: the ramp's percentage of the line must be more than 0 and at most 100",
            ),
            FluteError::NoOpenLines => {
                f.write_str("fluting: the sketch has no open lines to flute along")
            }
            FluteError::Tool(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for FluteError {}

/// Depth factor (0..1) at arc length `s` of a flute of length `total` (upstream's
/// `flute_factor`): 1 where the cut is full depth, easing toward 0 at the ramped ends.
fn flute_factor(s: f64, total: f64, p: &FluteSpec) -> f64 {
    let both = p.ramp == FluteRamp::Both;
    let l = if let Some(pct) = p.ramp_pct {
        total * pct / 100.0
    } else if p.ramp_length > 0.0 {
        p.ramp_length
    } else if both {
        total / 2.0
    } else {
        total
    };
    let l = if both {
        l.min(total / 2.0)
    } else {
        l.min(total)
    };
    let shape = |u: f64| {
        let u = u.clamp(0.0, 1.0);
        if p.smooth {
            (1.0 - det::cos(std::f64::consts::PI * u)) / 2.0
        } else {
            u
        }
    };
    let start = if matches!(p.ramp, FluteRamp::Start | FluteRamp::Both) && l > 0.0 {
        shape(s / l)
    } else {
        1.0
    };
    let end = if matches!(p.ramp, FluteRamp::End | FluteRamp::Both) && l > 0.0 {
        shape((total - s) / l)
    } else {
        1.0
    };
    start.min(end)
}

impl FluteSpec {
    /// The spec's checks, apart from the operation (P4.3): a command validates before it saves,
    /// the operation validates again on every call. Upstream's checks, in upstream's order; the
    /// negated comparisons are upstream's, because `!(x > tol)` refuses NaN too (`x <= tol` would
    /// not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), FluteError> {
        self.tool.validate("fluting").map_err(FluteError::Tool)?;
        // The finiteness check is the crate's addition (the review's finding).
        if !(self.depth > 0.0 && self.depth.is_finite()) || self.ramp_length < 0.0 {
            return Err(FluteError::DepthOrRampLengthInvalid);
        }
        if self
            .ramp_pct
            .is_some_and(|pct| !(pct > 0.0 && pct <= 100.0))
        {
            return Err(FluteError::RampPercentInvalid);
        }
        Ok(())
    }
}

/// Flute every open line: the tool runs along it, its depth following the ramp profile.
pub fn flute(paths: &[Path], p: &FluteSpec) -> Result<Toolpath, FluteError> {
    p.validate()?;
    let open: Vec<&Path> = paths.iter().filter(|q| !q.closed).collect();
    if open.is_empty() {
        return Err(FluteError::NoOpenLines);
    }
    let mut passes = Vec::new();
    for path in open {
        // Fine points so ramps keep their shape.
        let Some(&first) = path.points.first() else {
            // Upstream indexed `points[0]` and panicked on an empty path; an empty path flutes
            // nothing.
            continue;
        };
        let mut pts: Vec<Vec2> = vec![first];
        for (&a, &b) in path.points.iter().zip(path.points.iter().skip(1)) {
            let n = (a.dist(b) / 0.5).ceil().max(1.0).min(MAX_SAMPLES as f64) as usize;
            for k in 1..=n {
                let t = k as f64 / n as f64;
                pts.push(Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
            }
        }
        let mut s = vec![0.0];
        let mut acc = 0.0;
        for (&a, &b) in pts.iter().zip(pts.iter().skip(1)) {
            acc += a.dist(b);
            s.push(acc);
        }
        let total = acc;
        for d in pass_depths(p.depth, p.tool.pass_depth) {
            let pass: Vec<Vec3> = pts
                .iter()
                .zip(&s)
                .map(|(q, &si)| Vec3::new(q.x, q.y, -d * flute_factor(si, total, p)))
                .collect();
            passes.push(Pass::cut(simplify(&pass, 0.002)));
        }
    }
    Ok(Toolpath {
        passes,
        dwell_s: 0.0,
        dwell_each_peck: false,
        warnings: Vec::new(),
        notes: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use cad_values::Vec2;

    use super::{flute, FluteError, FluteRamp, FluteSpec};
    use crate::curve::Path;
    use crate::offset::ToolSpec;
    use crate::Toolpath;

    /// The deepest pass's z at x along a flute that runs along the x axis.
    fn depth_at(op: &Toolpath, x: f64) -> f64 {
        let last = op.passes.last().unwrap();
        last.moves
            .windows(2)
            .find(|w| w[0].to.x <= x + 1e-9 && w[1].to.x >= x - 1e-9)
            .map(|w| {
                let t = if w[1].to.x > w[0].to.x {
                    (x - w[0].to.x) / (w[1].to.x - w[0].to.x)
                } else {
                    0.0
                };
                w[0].to.z + (w[1].to.z - w[0].to.z) * t
            })
            .unwrap()
    }

    #[test]
    fn fluting_ramps_in_and_out() {
        // Ported from Carvepath's `fluting_ramps_in_and_out`.
        let line = vec![Path {
            points: vec![Vec2::ZERO, Vec2::new(100.0, 0.0)],
            closed: false,
        }];
        let tool = ToolSpec {
            diameter: 6.0,
            pass_depth: 2.0,
            ..ToolSpec::default()
        };
        let p = FluteSpec {
            tool: tool.clone(),
            depth: 4.0,
            ramp: FluteRamp::Both,
            ramp_length: 20.0,
            smooth: false,
            ..FluteSpec::default()
        };
        let op = flute(&line, &p).unwrap();
        assert_eq!(op.passes.len(), 2, "4 mm in 2 mm passes");
        assert!(depth_at(&op, 0.0).abs() < 1e-9);
        assert!(
            (depth_at(&op, 10.0) + 2.0).abs() < 0.02,
            "half way down the linear ramp"
        );
        assert!((depth_at(&op, 50.0) + 4.0).abs() < 1e-9);
        assert!((depth_at(&op, 90.0) + 2.0).abs() < 0.02);
        assert!(depth_at(&op, 100.0).abs() < 1e-9);
        // The first pass is the same shape at half the depth.
        assert!(op.passes[0].moves.iter().all(|m| m.to.z >= -2.0 - 1e-9));
        // Smooth ramps ease in: shallower than linear near the ends, same at the middle of the
        // ramp.
        let sm = flute(
            &line,
            &FluteSpec {
                smooth: true,
                ..p.clone()
            },
        )
        .unwrap();
        assert!(depth_at(&sm, 4.0) > depth_at(&op, 4.0));
        assert!((depth_at(&sm, 10.0) + 2.0).abs() < 0.05);
        // Start-only ramp stays full depth to the end.
        let st = flute(
            &line,
            &FluteSpec {
                ramp: FluteRamp::Start,
                ..p.clone()
            },
        )
        .unwrap();
        assert!((depth_at(&st, 100.0) + 4.0).abs() < 1e-9 && depth_at(&st, 0.0).abs() < 1e-9);
        // Closed paths are not fluted.
        let closed = vec![Path {
            points: vec![
                Vec2::ZERO,
                Vec2::new(5.0, 0.0),
                Vec2::new(5.0, 5.0),
                Vec2::new(0.0, 5.0),
            ],
            closed: true,
        }];
        assert!(flute(&closed, &p).is_err());
    }

    #[test]
    fn fluting_refuses_bad_parameters_with_upstreams_messages() {
        // The refusals Carvepath never tested, its messages verbatim.
        let line = vec![Path {
            points: vec![Vec2::ZERO, Vec2::new(10.0, 0.0)],
            closed: false,
        }];
        for depth in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let p = FluteSpec {
                depth,
                ..FluteSpec::default()
            };
            assert_eq!(
                flute(&line, &p).unwrap_err().to_string(),
                "fluting: depth must be positive and ramp length not negative"
            );
        }
        let p = FluteSpec {
            ramp_length: -1.0,
            ..FluteSpec::default()
        };
        assert_eq!(
            flute(&line, &p).unwrap_err().to_string(),
            "fluting: depth must be positive and ramp length not negative"
        );
        let closed = vec![Path {
            points: vec![Vec2::ZERO, Vec2::new(5.0, 0.0), Vec2::new(5.0, 5.0)],
            closed: true,
        }];
        assert_eq!(
            flute(&closed, &FluteSpec::default())
                .unwrap_err()
                .to_string(),
            "fluting: the sketch has no open lines to flute along"
        );
        assert_eq!(
            flute(&[], &FluteSpec::default()).unwrap_err().to_string(),
            "fluting: the sketch has no open lines to flute along"
        );
        // The tool's own check, as upstream's ran it.
        let p = FluteSpec {
            tool: ToolSpec {
                diameter: 0.0,
                ..ToolSpec::default()
            },
            ..FluteSpec::default()
        };
        assert_eq!(
            flute(&line, &p).unwrap_err().to_string(),
            "fluting: tool diameter must be positive"
        );
    }

    #[test]
    fn an_empty_path_flutes_nothing_instead_of_panicking() {
        // Upstream indexed `points[0]` and panicked; the guard skips the path.
        let empty = vec![Path {
            points: vec![],
            closed: false,
        }];
        let op = flute(&empty, &FluteSpec::default()).unwrap();
        assert!(op.passes.is_empty());
    }

    /// CAMCarve/routing#77: a ramp given as a percentage of its line is that share of each
    /// line's own length, so a long and a short line ramp alike; out of range it is refused.
    #[test]
    fn a_ramp_as_a_percentage_of_each_line() {
        let line = |len: f64| Path {
            points: vec![Vec2::ZERO, Vec2::new(len, 0.0)],
            closed: false,
        };
        let p = FluteSpec {
            depth: 2.0,
            ramp: FluteRamp::Start,
            ramp_pct: Some(25.0),
            smooth: false,
            ..FluteSpec::default()
        };
        for len in [20.0, 80.0] {
            let op = flute(&[line(len)], &p).unwrap();
            let pts: Vec<_> = op.passes.iter().flat_map(crate::Pass::points).collect();
            // Full depth from a quarter of the way along, shallower before it.
            for q in &pts {
                if q.x >= len * 0.25 + 1e-9 {
                    assert!(
                        (q.z + 2.0).abs() < 1e-9,
                        "{len}: full depth at {}: {}",
                        q.x,
                        q.z
                    );
                } else if q.x > 1e-9 {
                    let want = -2.0 * q.x / (len * 0.25);
                    assert!(
                        (q.z - want).abs() < 1e-9,
                        "{len}: on the ramp at {}: {} not {want}",
                        q.x,
                        q.z
                    );
                }
            }
        }
        for bad in [0.0, -5.0, 100.5, f64::NAN] {
            assert_eq!(
                flute(
                    &[line(10.0)],
                    &FluteSpec {
                        ramp_pct: Some(bad),
                        ..p.clone()
                    }
                )
                .err(),
                Some(FluteError::RampPercentInvalid)
            );
        }
    }
}
