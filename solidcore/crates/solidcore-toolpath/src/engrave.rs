//! Quick engrave: the tool follows every sketch line at a fixed depth (one pass, plunging in,
//! as engraving machines do); closed shapes can be filled — with concentric loops following the
//! outline, or with back-and-forth raster lines.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`Fill`, `EngraveParams`,
//! `quick_engrave`, `cut_width`).
//!
//! | Rust              | Upstream         |
//! |-------------------|------------------|
//! | [`Fill`]          | `Fill`           |
//! | [`EngraveSpec`]   | `EngraveParams`  |
//! | [`cut_width`]     | `cut_width`      |
//! | [`quick_engrave`] | `quick_engrave`  |
//! | [`EngraveError`]  | the `Error`      |
//!
//! Deviations: the result is this crate's [`Toolpath`](crate::Toolpath) (passes, dwell,
//! warnings); upstream's `Operation` also carries the name and the tool (the feature crate's,
//! P2). Upstream's `Tool` is one type; here the cutting data is [`ToolSpec`] and the V-bit's
//! quantities are an optional [`VBitSpec`] (`Some` is a V-bit, as upstream's `ToolKind::VBit`
//! branch), so [`cut_width`] takes both. Upstream's `[f64; 2]`/`[f64; 3]` points are
//! [`Vec2`]/[`Vec3`]s, its regions are this crate's [`Region`]s. Upstream's `quick_engrave`
//! checked no tool (it never called `validate`), and neither does this: the checks are its own,
//! whose messages are upstream's (in [`EngraveError`]'s `Display`), and the depth and the cut
//! width also carry `is_finite` (the review's finding: `+∞` depth cut at z = −∞, an infinite
//! width filled nothing), the step must be positive and finite whenever a fill is set (the
//! review's finding: a step of 0 or NaN turns each fill arc into a chord, cutting past the
//! outline), and a V-bit's tip diameter must be the finite, non-negative one
//! [`VBitSpec::validate`] asks for (the review's finding); the V-bit angle's range is
//! upstream's half-open `1.0..179.0` (1 degree cuts, 179 does not), kept as the parity quirk it
//! is. Guards where upstream panicked: a closed path's closing point is pushed only when the
//! path has one (upstream indexed `pts[0]` and panicked on an empty closed path). The fill's
//! loops and lines, the 0.002 mm simplification and the tolerances are upstream's otherwise.

use cad_values::Vec3;

use super::chamfer::VBitSpec;
use super::curve::{simplify, Path};
use super::offset::{concentric_loops, inset, ToolSpec};
use super::pocket::raster_paths;
use super::region::Region;
use super::{Pass, Toolpath};

/// How a closed shape is filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fill {
    /// Along the lines only.
    #[default]
    None,
    /// Closed shapes filled with loops following the outline.
    Offset,
    /// Closed shapes filled with back-and-forth lines.
    Raster,
    /// Closed shapes filled with back-and-forth lines, then a second set at 90° to them
    /// (CAMCarve/routing#76).
    CrossHatch,
}

/// The most times one engraving may go over its pattern ([`EngraveSpec::pass_count`]).
pub const MAX_ENGRAVE_PASSES: u32 = 50;

/// The engraving operation's parameters: upstream's `EngraveParams` with the V-bit spec split
/// out of the tool (`None`: an end mill or other cutter). The defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct EngraveSpec {
    /// The cutting data (or an end mill).
    pub tool: ToolSpec,
    /// The V-bit's quantities, when the tool is a V-bit (upstream's `ToolKind::VBit`).
    pub v: Option<VBitSpec>,
    /// Depth below the stock's top, mm.
    pub depth: f64,
    /// How closed shapes are filled.
    pub fill: Fill,
    /// Fill line spacing as a fraction of the cut's width at depth.
    pub fill_stepover: f64,
    /// Raster lines' angle, degrees.
    pub raster_angle_deg: f64,
    /// The offset's flattening step, mm.
    pub step: f64,
    /// How many times the tool goes over the whole pattern, each time at the same depth
    /// (CAMCarve/routing#76; 1: once, upstream's).
    pub pass_count: u32,
}

impl Default for EngraveSpec {
    fn default() -> Self {
        EngraveSpec {
            tool: ToolSpec::default(),
            v: Some(VBitSpec {
                angle_deg: 30.0,
                tip_diameter: 0.2,
                pass_depth: 1.0,
            }),
            depth: 0.3,
            fill: Fill::None,
            fill_stepover: 0.5,
            raster_angle_deg: 0.0,
            step: 0.15,
            pass_count: 1,
        }
    }
}

/// Why [`quick_engrave`] refused its parameters or found nothing to engrave. Each message is
/// upstream's, verbatim, except the two the crate adds: `StepNotPositive` and
/// `VBitTipDiameterNegative` (the review's findings — a bad step gouged the fill's corners, a
/// bad tip sized the fill for a cut no real bit makes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngraveError {
    /// The depth is not positive and finite (the review's finding: `+∞` passed and cut at
    /// z = −∞).
    DepthNotPositive,
    /// The feeds are not positive.
    FeedsNotPositive,
    /// The V-bit's angle is outside the range it cuts with.
    VBitAngleOutOfRange,
    /// The V-bit's flat tip diameter is negative or not finite (the review's finding: a
    /// negative tip sized the fill for a cut narrower than any real bit makes, an infinite one
    /// gave a fill of nothing). [`VBitSpec::validate`]'s check, with its message.
    VBitTipDiameterNegative,
    /// The fill step-over is outside the range a fill can use.
    FillStepoverOutOfRange,
    /// The offset's flattening step is not positive and finite (the review's finding: a step of
    /// 0 or NaN turns each fill arc into a single chord, cutting past the outline at the
    /// reflex corners).
    StepNotPositive,
    /// The tool cuts no width at that depth — zero, negative, or infinite (the review's finding:
    /// an infinite width passed and the fill came out empty).
    NoCutWidth,
    /// The sketch has no lines to engrave.
    NoLines,
    /// The number of passes is not 1 to [`MAX_ENGRAVE_PASSES`] (CAMCarve/routing#76).
    PassCountOutOfRange,
}

impl std::fmt::Display for EngraveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngraveError::DepthNotPositive => f.write_str("quick engrave: depth must be positive"),
            EngraveError::FeedsNotPositive => f.write_str("quick engrave: feeds must be positive"),
            EngraveError::VBitAngleOutOfRange => {
                f.write_str("quick engrave: V-bit angle must be between 1 and 179 degrees")
            }
            EngraveError::VBitTipDiameterNegative => {
                f.write_str("quick engrave: the V-bit's flat tip diameter must not be negative")
            }
            EngraveError::FillStepoverOutOfRange => f.write_str(
                "quick engrave: fill step-over must be between 0.05 and 1 of the cut width",
            ),
            EngraveError::StepNotPositive => {
                f.write_str("quick engrave: the step must be positive and finite")
            }
            EngraveError::NoCutWidth => {
                f.write_str("quick engrave: the tool cuts no width at that depth")
            }
            EngraveError::NoLines => {
                f.write_str("quick engrave: the sketch has no lines to engrave")
            }
            EngraveError::PassCountOutOfRange => write!(
                f,
                "quick engrave: the number of passes must be 1 to {MAX_ENGRAVE_PASSES}"
            ),
        }
    }
}

impl std::error::Error for EngraveError {}

/// Width of the cut a tool makes at a depth (upstream's `cut_width`): a V-bit opens from its
/// tip at its angle, any other cutter keeps its diameter.
pub fn cut_width(tool: &ToolSpec, v: Option<&VBitSpec>, depth: f64) -> f64 {
    match v {
        Some(v) => v.tip_diameter + 2.0 * depth * v.tan_half(),
        None => tool.diameter,
    }
}

impl EngraveSpec {
    /// The spec's checks, apart from the operation (P4.3): a command validates before it saves,
    /// the operation validates again on every call. Upstream's checks, in upstream's order; the
    /// negated comparisons are upstream's, because `!(x > tol)` refuses NaN too (`x <= tol` would
    /// not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), EngraveError> {
        // The finiteness checks are the crate's addition (the review's finding).
        if !(self.depth > 0.0 && self.depth.is_finite()) {
            return Err(EngraveError::DepthNotPositive);
        }
        if !(self.tool.feed > 0.0 && self.tool.plunge_feed > 0.0) {
            return Err(EngraveError::FeedsNotPositive);
        }
        if let Some(v) = &self.v {
            if !(1.0..179.0).contains(&v.angle_deg) {
                return Err(EngraveError::VBitAngleOutOfRange);
            }
            // The tip check P1.3 added to `VBitSpec::validate`, with its message (the review's
            // finding: a negative tip put the fill's sizing for a cut narrower than any real bit
            // makes; an infinite one made the width infinite and the fill nothing). Upstream checked
            // only the angle here.
            if !(v.tip_diameter >= 0.0 && v.tip_diameter.is_finite()) {
                return Err(EngraveError::VBitTipDiameterNegative);
            }
        }
        if self.fill != Fill::None && !(0.05..=1.0).contains(&self.fill_stepover) {
            return Err(EngraveError::FillStepoverOutOfRange);
        }
        // The step check profile and pocket use for their offsets (the review's finding: a step of
        // 0 or NaN turns each fill arc into a single chord, cutting 0.29 mm past the outline at an
        // L-shape's reflex corner); it is read only when a fill is set.
        if self.fill != Fill::None && !(self.step > 0.0 && self.step.is_finite()) {
            return Err(EngraveError::StepNotPositive);
        }
        if !(1..=MAX_ENGRAVE_PASSES).contains(&self.pass_count) {
            return Err(EngraveError::PassCountOutOfRange);
        }
        Ok(())
    }
}

/// Quick engrave: follow every sketch line at a fixed depth, filling the closed shapes as asked.
pub fn quick_engrave(
    paths: &[Path],
    regions: &[Region],
    p: &EngraveSpec,
) -> Result<Toolpath, EngraveError> {
    p.validate()?;
    let z = -p.depth;
    let mut passes = Vec::new();
    for path in paths {
        let mut pts: Vec<Vec3> = path.points.iter().map(|q| Vec3::new(q.x, q.y, z)).collect();
        if path.closed {
            // Upstream indexed `pts[0]` and panicked on an empty closed path; skip the closing
            // point there (the path below is skipped anyway).
            if let Some(&first) = pts.first() {
                pts.push(first);
            }
        }
        if pts.len() >= 2 {
            passes.push(Pass::cut(simplify(&pts, 0.002)));
        }
    }
    if p.fill != Fill::None {
        let w = cut_width(&p.tool, p.v.as_ref(), p.depth);
        if !(w > 0.0 && w.is_finite()) {
            return Err(EngraveError::NoCutWidth);
        }
        let spacing = w * p.fill_stepover;
        for region in regions {
            match p.fill {
                Fill::Offset => {
                    for ring in concentric_loops(
                        &region.outer,
                        &region.holes,
                        0.0,
                        w / 2.0,
                        spacing,
                        p.step,
                    ) {
                        let mut pts: Vec<Vec3> =
                            ring.iter().map(|q| Vec3::new(q.x, q.y, z)).collect();
                        if let Some(&first) = pts.first() {
                            pts.push(first);
                        }
                        passes.push(Pass::cut(simplify(&pts, 0.002)));
                    }
                }
                Fill::Raster | Fill::CrossHatch => {
                    let edge = inset(&region.outer, &region.holes, w / 2.0, p.step);
                    // Cross-hatch: the same lines again, turned a quarter turn (#76).
                    let angles: &[f64] = if p.fill == Fill::CrossHatch {
                        &[p.raster_angle_deg, p.raster_angle_deg + 90.0]
                    } else {
                        &[p.raster_angle_deg]
                    };
                    for &angle in angles {
                        for path in raster_paths(&edge, angle, spacing) {
                            passes.push(Pass::cut(path.iter().map(|q| Vec3::new(q.x, q.y, z))));
                        }
                    }
                }
                Fill::None => {}
            }
        }
    }
    if passes.is_empty() {
        return Err(EngraveError::NoLines);
    }
    // Over the whole pattern again, as many times as asked, at the same depth (#76).
    let once = passes.len();
    for _ in 1..p.pass_count {
        passes.extend_from_within(..once);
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
    use cad_geom::det;
    use cad_geom::ring::Ring;
    use cad_values::Vec2;

    use super::{cut_width, quick_engrave, EngraveSpec, Fill};
    use crate::chamfer::VBitSpec;
    use crate::curve::Path;
    use crate::offset::ToolSpec;
    use crate::region::{seg_dist, Region};

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring<Vec2> {
        Ring::new(vec![
            Vec2::new(x0, y0),
            Vec2::new(x1, y0),
            Vec2::new(x1, y1),
            Vec2::new(x0, y1),
        ])
    }

    #[test]
    fn quick_engrave_follows_lines_at_depth() {
        // Ported from Carvepath's `quick_engrave_follows_lines_at_depth`.
        let paths = vec![
            Path {
                points: vec![Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 5.0)],
                closed: false,
            },
            Path {
                points: rect(20.0, 0.0, 30.0, 6.0).to_vec(),
                closed: true,
            },
        ];
        let p = EngraveSpec {
            depth: 0.4,
            ..EngraveSpec::default()
        };
        let op = quick_engrave(&paths, &[], &p).unwrap();
        assert_eq!(op.passes.len(), 2);
        assert!(op
            .passes
            .iter()
            .flat_map(|ps| ps.moves.iter())
            .all(|m| (m.to.z + 0.4).abs() < 1e-12));
        // The closed one returns to its start.
        let closed = &op.passes[1].moves;
        assert_eq!(closed.first().unwrap().to, closed.last().unwrap().to);
    }

    #[test]
    fn quick_engrave_fill_covers_the_shape() {
        // Ported from Carvepath's `quick_engrave_fill_covers_the_shape`.
        // 90° V-bit 0.5 deep: 1 mm wide cut; fill lines half a width apart.
        for fill in [Fill::Offset, Fill::Raster] {
            let p = EngraveSpec {
                v: Some(VBitSpec {
                    angle_deg: 90.0,
                    tip_diameter: 0.0,
                    pass_depth: 3.0,
                }),
                depth: 0.5,
                fill,
                fill_stepover: 0.5,
                ..EngraveSpec::default()
            };
            assert!((cut_width(&p.tool, p.v.as_ref(), 0.5) - 1.0).abs() < 1e-12);
            let regions = vec![Region {
                outer: rect(0.0, 0.0, 12.0, 6.0),
                holes: vec![],
            }];
            let paths = vec![Path {
                points: rect(0.0, 0.0, 12.0, 6.0).to_vec(),
                closed: true,
            }];
            let op = quick_engrave(&paths, &regions, &p).unwrap();
            let mut x = 0.05;
            while x < 12.0 {
                let mut y = 0.05;
                while y < 6.0 {
                    let near = op
                        .passes
                        .iter()
                        .flat_map(|ps| ps.moves.windows(2))
                        .map(|w| {
                            seg_dist(
                                Vec2::new(x, y),
                                Vec2::new(w[0].to.x, w[0].to.y),
                                Vec2::new(w[1].to.x, w[1].to.y),
                            )
                        })
                        .fold(f64::MAX, f64::min);
                    // Inside corners stay rounded by the cut's half width.
                    let corner = [[0.0, 0.0], [12.0, 0.0], [12.0, 6.0], [0.0, 6.0]]
                        .iter()
                        .any(|c: &[f64; 2]| det::hypot(x - c[0], y - c[1]) < 0.75);
                    assert!(
                        near <= 0.5 + 1e-6 || corner,
                        "{fill:?}: ({x:.2}, {y:.2}) not engraved ({near:.3})"
                    );
                    y += 0.1;
                }
                x += 0.1;
            }
        }
    }

    #[test]
    fn quick_engrave_refuses_bad_parameters_with_upstreams_messages() {
        // The refusals Carvepath never tested, its messages verbatim.
        let paths = vec![Path {
            points: vec![Vec2::ZERO, Vec2::new(5.0, 0.0)],
            closed: false,
        }];
        for depth in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let p = EngraveSpec {
                depth,
                ..EngraveSpec::default()
            };
            assert_eq!(
                quick_engrave(&paths, &[], &p).unwrap_err().to_string(),
                "quick engrave: depth must be positive"
            );
        }
        let p = EngraveSpec {
            tool: ToolSpec {
                feed: 0.0,
                ..ToolSpec::default()
            },
            ..EngraveSpec::default()
        };
        assert_eq!(
            quick_engrave(&paths, &[], &p).unwrap_err().to_string(),
            "quick engrave: feeds must be positive"
        );
        for angle in [0.5, 179.0, f64::NAN] {
            let p = EngraveSpec {
                v: Some(VBitSpec {
                    angle_deg: angle,
                    ..VBitSpec::default()
                }),
                ..EngraveSpec::default()
            };
            assert_eq!(
                quick_engrave(&paths, &[], &p).unwrap_err().to_string(),
                "quick engrave: V-bit angle must be between 1 and 179 degrees"
            );
        }
        // The half-open range: 1 degree cuts, 179 does not (upstream's quirk).
        let p = EngraveSpec {
            v: Some(VBitSpec {
                angle_deg: 1.0,
                ..VBitSpec::default()
            }),
            ..EngraveSpec::default()
        };
        assert!(quick_engrave(&paths, &[], &p).is_ok());
        // The V-bit's tip (the review's finding): a negative tip sized the fill for a cut
        // narrower than any real bit makes, an infinite one made the width infinite and the
        // fill nothing. `VBitSpec::validate`'s check, with its message.
        for tip in [-0.1, f64::INFINITY] {
            let p = EngraveSpec {
                v: Some(VBitSpec {
                    tip_diameter: tip,
                    ..VBitSpec::default()
                }),
                ..EngraveSpec::default()
            };
            assert_eq!(
                quick_engrave(&paths, &[], &p).unwrap_err().to_string(),
                "quick engrave: the V-bit's flat tip diameter must not be negative"
            );
        }
        for stepover in [0.04, 1.5] {
            let p = EngraveSpec {
                fill: Fill::Offset,
                fill_stepover: stepover,
                ..EngraveSpec::default()
            };
            assert_eq!(
                quick_engrave(&paths, &[], &p).unwrap_err().to_string(),
                "quick engrave: fill step-over must be between 0.05 and 1 of the cut width"
            );
        }
        // The step feeds the fill's offset (the review's finding: 0 or NaN turned each fill
        // arc into a chord, cutting past the outline at the reflex corners); it is read only
        // when a fill is set.
        for step in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let p = EngraveSpec {
                fill: Fill::Offset,
                step,
                ..EngraveSpec::default()
            };
            assert_eq!(
                quick_engrave(&paths, &[], &p).unwrap_err().to_string(),
                "quick engrave: the step must be positive and finite"
            );
        }
        let p = EngraveSpec {
            fill: Fill::None,
            step: 0.0,
            ..EngraveSpec::default()
        };
        assert!(quick_engrave(&paths, &[], &p).is_ok());
        // A cutter with no diameter cuts no width (the width check only runs inside a fill).
        let p = EngraveSpec {
            v: None,
            tool: ToolSpec {
                diameter: 0.0,
                ..ToolSpec::default()
            },
            fill: Fill::Offset,
            ..EngraveSpec::default()
        };
        assert_eq!(
            quick_engrave(&paths, &[], &p).unwrap_err().to_string(),
            "quick engrave: the tool cuts no width at that depth"
        );
        // An infinite diameter passes `> 0` too, and the inset of ∞ gives no fill (the review's
        // finding): the width check refuses it as well.
        let p = EngraveSpec {
            v: None,
            tool: ToolSpec {
                diameter: f64::INFINITY,
                ..ToolSpec::default()
            },
            fill: Fill::Offset,
            ..EngraveSpec::default()
        };
        assert_eq!(
            quick_engrave(&paths, &[], &p).unwrap_err().to_string(),
            "quick engrave: the tool cuts no width at that depth"
        );
        assert_eq!(
            quick_engrave(&[], &[], &EngraveSpec::default())
                .unwrap_err()
                .to_string(),
            "quick engrave: the sketch has no lines to engrave"
        );
        // An empty closed path is skipped, not a panic (upstream indexed `pts[0]`).
        let empty = vec![Path {
            points: vec![],
            closed: true,
        }];
        assert_eq!(
            quick_engrave(&empty, &[], &EngraveSpec::default())
                .unwrap_err()
                .to_string(),
            "quick engrave: the sketch has no lines to engrave"
        );
    }

    /// CAMCarve/routing#76: a cross-hatch is the raster's lines and the same again a quarter
    /// turn round; a number of passes goes over the whole pattern that many times, each at the
    /// same depth; out of range it is refused.
    #[test]
    fn cross_hatch_and_a_number_of_passes() {
        let region = Region {
            outer: rect(0.0, 0.0, 20.0, 10.0),
            holes: vec![],
        };
        let line = vec![Path {
            points: vec![Vec2::ZERO, Vec2::new(5.0, 0.0)],
            closed: false,
        }];
        let base = EngraveSpec {
            v: Some(VBitSpec {
                angle_deg: 90.0,
                tip_diameter: 0.0,
                pass_depth: 3.0,
            }),
            depth: 0.5,
            ..EngraveSpec::default()
        };
        let raster = quick_engrave(
            &[],
            std::slice::from_ref(&region),
            &EngraveSpec {
                fill: Fill::Raster,
                ..base.clone()
            },
        )
        .unwrap();
        let hatch = quick_engrave(
            &[],
            std::slice::from_ref(&region),
            &EngraveSpec {
                fill: Fill::CrossHatch,
                ..base.clone()
            },
        )
        .unwrap();
        // The raster's lines run along X (angle 0); the cross-hatch adds lines along Y.
        let along = |op: &crate::Toolpath, x: bool| {
            op.passes
                .iter()
                .flat_map(|p| p.moves.windows(2))
                .filter(|w| {
                    let (dx, dy) = ((w[1].to.x - w[0].to.x).abs(), (w[1].to.y - w[0].to.y).abs());
                    if x {
                        dx > 1.0 && dy < 1e-9
                    } else {
                        dy > 1.0 && dx < 1e-9
                    }
                })
                .count()
        };
        assert!(along(&raster, true) > 0 && along(&raster, false) == 0);
        assert_eq!(along(&hatch, true), along(&raster, true));
        assert!(
            along(&hatch, false) > 0,
            "the second set, a quarter turn round"
        );
        // Three passes: the pattern three times over, in order, at the one depth.
        let once = quick_engrave(&line, &[], &base).unwrap();
        let thrice = quick_engrave(
            &line,
            &[],
            &EngraveSpec {
                pass_count: 3,
                ..base.clone()
            },
        )
        .unwrap();
        assert_eq!(thrice.passes.len(), 3 * once.passes.len());
        for k in 0..3 {
            assert_eq!(
                thrice.passes[k * once.passes.len()..(k + 1) * once.passes.len()],
                once.passes[..]
            );
        }
        for pass_count in [0, 51] {
            assert_eq!(
                quick_engrave(
                    &line,
                    &[],
                    &EngraveSpec {
                        pass_count,
                        ..base.clone()
                    }
                )
                .err(),
                Some(super::EngraveError::PassCountOutOfRange)
            );
        }
    }
}
