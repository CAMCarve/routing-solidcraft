//! Chamfering with a V-bit: the bevel a cone bit of `width` across the top cuts along a
//! region's edges, pass by pass down.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`ChamferParams`, `chamfer_depth`,
//! `chamfer`, and the V-bit's parts of `Tool`/`Tool::validate`).
//!
//! | Rust              | Upstream                                |
//! |-------------------|-----------------------------------------|
//! | [`VBitSpec`]      | the V-bit quantities the ops read off `Tool` |
//! | [`VBitError`]     | `Tool::validate`'s refusal of a V-bit   |
//! | [`ChamferSpec`]   | `ChamferParams`                         |
//! | [`chamfer_depth`] | `chamfer_depth`                         |
//! | [`chamfer`]       | `chamfer`                               |
//! | [`ChamferError`]  | the operation's `Error`                 |
//!
//! Deviations: upstream's `[f64; 2]`/`[f64; 3]` points are [`Vec2`]s/`Vec3`s and its loops are
//! [`Ring`]s. The result is this crate's [`Toolpath`](crate::Toolpath) (passes and warnings);
//! upstream's `Operation` also carries the name, the tool and the dwell (the feature crate's,
//! P2). [`VBitSpec`] carries no tool kind — it is the V-bit — and no feeds or step-over: the
//! chamfer reads none of them (the feature crate's tool validates those, P2.1).
//! [`VBitSpec::validate`] runs upstream's `Tool::validate` for the quantities the spec carries,
//! with refusals Carvepath had none of: a tip diameter that is negative or non-finite (its
//! message is the crate's; upstream passed a negative one to the offset, moving the tool centre
//! into the part, and an infinity on to the pass depths, which hung or overflowed, and to the
//! offset, which panicked on a debug assertion). A non-positive or non-finite `step` is refused
//! too (P1.2's form, as in `profile` and `pocket`): it turns each offset arc into a single
//! chord, so the tool centre runs inside the round it should follow and gouges the part at
//! every convex corner. A non-finite `width` is refused too: an infinity passed the width
//! check, and `pass_depths` gives nothing for an infinite depth, so the chamfer returned `Ok`
//! with no passes, saying nothing.
//!
//! The checks are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
//! would not).

use cad_geom::det;

use super::curve::simplify;
use super::depth::pass_depths;
use super::offset::{side_loops, Side, ToolSpec};
use super::profile::{orient, Direction};
use super::ramp::ramp_closed;
use super::region::Region;
use super::{Pass, Toolpath};

/// The V-bit quantities the chamfer, prism and engrave read. Upstream's `Tool` is the feature
/// crate's parameter type (P2.1), with cutting data per material and machine; the operations
/// read only these three, and the feature crate's tool computes them.
#[derive(Debug, Clone, PartialEq)]
pub struct VBitSpec {
    /// Included angle of the V-bit, degrees (60, 90, …).
    pub angle_deg: f64,
    /// The flat at the bit's point, mm (0: a true point).
    pub tip_diameter: f64,
    /// Deepest cut per pass, mm.
    pub pass_depth: f64,
}

impl Default for VBitSpec {
    /// Upstream's `ChamferParams::default()` tool and `PrismParams::default()` tool, which agree
    /// on these three (their differing diameters are not quantities the maths reads).
    fn default() -> Self {
        VBitSpec {
            angle_deg: 90.0,
            tip_diameter: 0.0,
            pass_depth: 3.0,
        }
    }
}

impl VBitSpec {
    /// The tangent of half the included angle (upstream's `Tool::tan_half`).
    pub fn tan_half(&self) -> f64 {
        det::tan(self.angle_deg.to_radians() / 2.0)
    }

    /// Upstream's `Tool::validate`, for the quantities a V-bit's spec carries: the angle range
    /// and the positive pass depth, in upstream's order, plus the tip diameter's non-negativity
    /// and finiteness (a refusal Carvepath had none of — see the module header). `what` names
    /// the operation, for the message's prefix, as upstream's does (`format!("{what}: {m}")`).
    // The checks below are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
    // would not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self, what: &'static str) -> Result<(), VBitError> {
        let bad = |check| VBitError { what, check };
        if !(1.0..179.0).contains(&self.angle_deg) {
            return Err(bad(VBitCheck::AngleOutOfRange));
        }
        if !(self.pass_depth > 0.0 && self.pass_depth.is_finite()) {
            return Err(bad(VBitCheck::PassDepthNotPositive));
        }
        // One check for the tip diameter: `>= 0.0` refuses a negative one and NaN, `is_finite`
        // the infinities (the review's finding: a negative tip put the tool centre inside the
        // part, and upstream's checks let it through).
        if !(self.tip_diameter >= 0.0 && self.tip_diameter.is_finite()) {
            return Err(bad(VBitCheck::TipDiameterNegative));
        }
        Ok(())
    }
}

/// Why a [`VBitSpec`] failed [`VBitSpec::validate`]: upstream's `Tool::validate` messages,
/// prefixed with the operation's name, as upstream's did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VBitError {
    /// The operation's name, the message's prefix.
    what: &'static str,
    /// Which check refused.
    check: VBitCheck,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VBitCheck {
    AngleOutOfRange,
    PassDepthNotPositive,
    TipDiameterNegative,
}

impl std::fmt::Display for VBitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let m = match self.check {
            VBitCheck::AngleOutOfRange => "V-bit angle must be between 1 and 179 degrees",
            VBitCheck::PassDepthNotPositive => "pass depth must be positive",
            VBitCheck::TipDiameterNegative => "the V-bit's flat tip diameter must not be negative",
        };
        write!(f, "{}: {m}", self.what)
    }
}

impl std::error::Error for VBitError {}

impl ToolSpec {
    /// The deepest cut the tool can make: its flute length, and for a V-bit with a known
    /// diameter the depth at which it is full width. `None` when neither is known (upstream's
    /// `Tool::max_cut_depth`). The flute length and the V-bit's quantities are not on
    /// [`ToolSpec`] — upstream's `Tool` carries them, and here the feature crate's tool (P2.1)
    /// will — so they come in as arguments: `flute_length` when the tool has one, the
    /// [`VBitSpec`] when the tool is a V-bit.
    pub fn max_cut_depth(&self, flute_length: Option<f64>, v: Option<&VBitSpec>) -> Option<f64> {
        let mut m = flute_length.filter(|&fl| fl > 0.0);
        if let Some(v) = v {
            if self.diameter > v.tip_diameter && v.tan_half() > 0.0 {
                let full = (self.diameter - v.tip_diameter) / (2.0 * v.tan_half());
                m = Some(m.map_or(full, |x: f64| x.min(full)));
            }
        }
        m
    }
}

/// The chamfer operation's parameters: upstream's `ChamferParams` with the V-bit spec for the
/// tool. The defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct ChamferSpec {
    /// The V-bit.
    pub tool: VBitSpec,
    /// Width of the chamfer across the top face, mm.
    pub width: f64,
    /// Outside: chamfer the edges of a part (air outside the region). Inside: chamfer the edges
    /// of a hole or pocket (air inside the region).
    pub side: Side,
    /// Climb or conventional.
    pub direction: Direction,
    /// The offset's flattening step, mm.
    pub step: f64,
}

impl Default for ChamferSpec {
    /// Upstream's `ChamferParams::default()`.
    fn default() -> Self {
        ChamferSpec {
            tool: VBitSpec::default(),
            width: 1.0,
            side: Side::Outside,
            direction: Direction::Climb,
            step: 0.15,
        }
    }
}

/// Depth of a chamfer of `width` across the top with this V-bit.
pub fn chamfer_depth(p: &ChamferSpec) -> f64 {
    (p.width - p.tool.tip_diameter / 2.0).max(0.0) / p.tool.tan_half()
}

/// Why [`chamfer`] refused its parameters or its work. Each variant's message is upstream's,
/// verbatim, except the three the crate adds: `WidthNotFinite` and `StepNotPositive` (the
/// review's findings — a non-finite width silently cut nothing, a bad step gouged the part's
/// corners), and the ramp's refusal, which Carvepath's ramps could not give (at the plunge angle
/// the chamfer cuts with, `0`, a vertical entry, the cap cannot be reached either; the variant is
/// here for uniformity, as in [`ProfileError`](super::ProfileError)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChamferError {
    /// The side was `On`: a chamfer is cut with the air on one side of the edge.
    SideOn,
    /// The width is not more than the V-bit's flat tip radius: the bit could not reach across
    /// the chamfer.
    WidthNotAboveTip,
    /// The width is not a finite number (the review's finding: an infinite width passed the
    /// check above, and `pass_depths` gives nothing for an infinite depth, so the chamfer
    /// returned `Ok` with no passes, saying nothing).
    WidthNotFinite,
    /// The offset's flattening step is not positive and finite (the review's finding: a bad
    /// step turns each offset arc into a single chord, gouging the part's corners).
    StepNotPositive,
    /// The ramp is too shallow for the point cap: it would lap without end (unreachable at the
    /// plunge angle; see the enum's docs).
    RampTooShallow,
    /// The tool failed [`VBitSpec::validate`]; the message is the tool's own, already prefixed
    /// with the operation's name.
    Tool(VBitError),
}

impl std::fmt::Display for ChamferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChamferError::SideOn => f.write_str("chamfer: side must be outside or inside"),
            ChamferError::WidthNotAboveTip => {
                f.write_str("chamfer: width must be more than the V-bit's flat tip radius")
            }
            ChamferError::WidthNotFinite => f.write_str("chamfer: the width must be finite"),
            ChamferError::StepNotPositive => {
                f.write_str("chamfer: the step must be positive and finite")
            }
            ChamferError::RampTooShallow => {
                f.write_str("chamfer: the ramp angle is too shallow to reach depth")
            }
            ChamferError::Tool(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ChamferError {}

impl ChamferSpec {
    /// The spec's checks, apart from the operation (P4.3): a command validates before it saves,
    /// the operation validates again on every call. Upstream's checks, in upstream's order; the
    /// negated comparisons are upstream's, because `!(x > tol)` refuses NaN too (`x <= tol` would
    /// not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), ChamferError> {
        self.tool.validate("chamfer").map_err(ChamferError::Tool)?;
        if self.side == Side::On {
            return Err(ChamferError::SideOn);
        }
        if !self.width.is_finite() {
            return Err(ChamferError::WidthNotFinite);
        }
        if !(self.width > self.tool.tip_diameter / 2.0) {
            return Err(ChamferError::WidthNotAboveTip);
        }
        // The review's probe: a 10 x 10 square, 90° bit, 1 mm tip, 2 mm wide — with step 0, -1, NaN
        // or infinity the final pass's centre came 0.3536 mm from each corner instead of the 0.5 mm
        // tip radius, cutting 0.146 mm into the wall at full depth (each offset arc a single chord).
        if !(self.step > 0.0 && self.step.is_finite()) {
            return Err(ChamferError::StepNotPositive);
        }
        Ok(())
    }
}

/// Chamfer the regions: each edge cut from the top down, the tool centre out from the edge
/// on the air side at depth `d` by `(depth - d) * tan(θ/2) + tip radius`, so the cone's flank
/// lies on the chamfer face.
pub fn chamfer(regions: &[Region], p: &ChamferSpec) -> Result<Toolpath, ChamferError> {
    p.validate()?;
    let t = p.tool.tan_half();
    let depth = chamfer_depth(p);
    let tip_r = p.tool.tip_diameter / 2.0;
    let mut passes = Vec::new();
    for region in regions {
        for d in pass_depths(depth, p.tool.pass_depth) {
            // The cone's flank lies on the chamfer face: the tool centre sits
            // (depth - d)·tan(θ/2) + tip radius out from the edge, on the air side.
            let off = (depth - d) * t + tip_r;
            for (ring, material_inside) in side_loops(region, p.side, off, p.step) {
                let ring = orient(ring.to_vec(), material_inside, p.direction);
                // The entry is a plunge (angle 0), which cannot refuse; the error is for
                // uniformity, as in `profile`.
                let Some(pts) = ramp_closed(&ring, -d, -d, 0.0) else {
                    return Err(ChamferError::RampTooShallow);
                };
                passes.push(Pass::cut(simplify(&pts, 0.002)));
            }
        }
    }
    Ok(Toolpath {
        passes,
        dwell_s: 0.0,
        dwell_each_peck: false,
        warnings: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use cad_geom::det;
    use cad_geom::ring::Ring;
    use cad_values::Vec2;

    use super::{chamfer, chamfer_depth, ChamferSpec, Pass, Side, ToolSpec, VBitSpec};
    use crate::region::{distance_to_loops, Region};

    /// A rectangle's loop, anticlockwise (upstream's `rect`).
    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring<Vec2> {
        Ring::new(vec![
            Vec2::new(x0, y0),
            Vec2::new(x1, y0),
            Vec2::new(x1, y1),
            Vec2::new(x0, y1),
        ])
    }
    fn rect_region() -> Vec<Region> {
        vec![Region {
            outer: rect(0.0, 0.0, 40.0, 20.0),
            holes: vec![],
        }]
    }

    #[test]
    fn chamfer_depth_and_offsets() {
        // Ported from Carvepath's `chamfer_depth_and_offsets`.
        // 90° bit, 1 mm chamfer: 1 mm deep, tool tip on the edge.
        let p = ChamferSpec {
            width: 1.0,
            ..ChamferSpec::default()
        };
        assert!((chamfer_depth(&p) - 1.0).abs() < 1e-9);
        let op = chamfer(&rect_region(), &p).unwrap();
        assert_eq!(op.passes.len(), 1);
        for q in op.passes.iter().flat_map(Pass::points) {
            assert!((q.z + 1.0).abs() < 1e-9);
            let d = distance_to_loops(Vec2::new(q.x, q.y), &[rect(0.0, 0.0, 40.0, 20.0)]);
            assert!(d < 1e-6, "tip on the edge: {d}");
        }
        // In 0.5 mm passes: the first pass sits 0.5 mm out (on the air side), at -0.5.
        let p2 = ChamferSpec {
            tool: VBitSpec {
                angle_deg: 90.0,
                pass_depth: 0.5,
                ..VBitSpec::default()
            },
            width: 1.0,
            ..ChamferSpec::default()
        };
        let op2 = chamfer(&rect_region(), &p2).unwrap();
        assert_eq!(op2.passes.len(), 2);
        for q in op2.passes[0].points() {
            assert!((q.z + 0.5).abs() < 1e-9);
            let outside = !(q.x > 0.0 && q.x < 40.0 && q.y > 0.0 && q.y < 20.0);
            let d = distance_to_loops(Vec2::new(q.x, q.y), &[rect(0.0, 0.0, 40.0, 20.0)]);
            assert!(
                outside && (d - 0.5).abs() < 0.01,
                "first pass 0.5 mm outside: {q:?} {d}"
            );
        }
    }

    #[test]
    fn chamfer_inside_a_hole_goes_into_the_hole() {
        // Ported from Carvepath's `chamfer_inside_a_hole_goes_into_the_hole`.
        let p = ChamferSpec {
            width: 1.0,
            side: Side::Inside,
            tool: VBitSpec {
                angle_deg: 60.0,
                pass_depth: 0.6,
                ..VBitSpec::default()
            },
            ..ChamferSpec::default()
        };
        let hole = vec![Region {
            outer: rect(10.0, 10.0, 20.0, 16.0),
            holes: vec![],
        }];
        let op = chamfer(&hole, &p).unwrap();
        let depth = 1.0 / det::tan(30f64.to_radians());
        assert!(
            (op.deepest() - depth).abs() < 1e-9,
            "60° bit, 1 mm wide: {depth:.4} deep"
        );
        for q in op.passes.iter().flat_map(Pass::points) {
            assert!(
                q.x >= 10.0 - 1e-9
                    && q.x <= 20.0 + 1e-9
                    && q.y >= 10.0 - 1e-9
                    && q.y <= 16.0 + 1e-9,
                "inside the hole: {q:?}"
            );
        }
    }

    #[test]
    fn vbit_and_chamfer_refusals_carry_their_messages() {
        // Not ported from upstream: Carvepath had no tests for these refusals. Pins
        // the tool's messages with the operation's prefix, the operation's own two,
        // and the tip diameter's refusal the crate adds (upstream passed a negative
        // tip to the offset, moving the tool centre inside the part, and an infinity
        // on to the pass depths, which hung, and to the offset, which panicked on a
        // debug assertion).
        let e = VBitSpec {
            angle_deg: 180.0,
            ..VBitSpec::default()
        }
        .validate("chamfer")
        .expect_err("refused");
        assert_eq!(
            e.to_string(),
            "chamfer: V-bit angle must be between 1 and 179 degrees"
        );
        let e = VBitSpec {
            pass_depth: 0.0,
            ..VBitSpec::default()
        }
        .validate("prism")
        .expect_err("refused");
        assert_eq!(e.to_string(), "prism: pass depth must be positive");
        // One check covers the negative, the NaN and the infinite tip diameters (the
        // review's finding: a negative tip made the final pass's offset negative, so
        // `side_loops` moved the tool centre into the part — the review's probe, a
        // 10 mm square with a 1 mm tip and 1 mm width, left the final pass with a
        // clearance of -0.5 mm: the centre 0.5 mm inside the edge).
        for tip in [-1.0, -4.0, f64::NAN, f64::INFINITY] {
            let e = VBitSpec {
                tip_diameter: tip,
                ..VBitSpec::default()
            }
            .validate("chamfer")
            .expect_err("refused");
            assert_eq!(
                e.to_string(),
                "chamfer: the V-bit's flat tip diameter must not be negative"
            );
        }
        let e = chamfer(
            &rect_region(),
            &ChamferSpec {
                side: Side::On,
                ..ChamferSpec::default()
            },
        )
        .expect_err("refused");
        assert_eq!(e.to_string(), "chamfer: side must be outside or inside");
        let e = chamfer(
            &rect_region(),
            &ChamferSpec {
                tool: VBitSpec {
                    tip_diameter: 2.0,
                    ..VBitSpec::default()
                },
                width: 1.0,
                ..ChamferSpec::default()
            },
        )
        .expect_err("refused");
        assert_eq!(
            e.to_string(),
            "chamfer: width must be more than the V-bit's flat tip radius"
        );
    }

    #[test]
    fn a_bad_step_or_a_non_finite_width_is_refused() {
        // Not ported from upstream: Carvepath checked neither. A step of 0, less, NaN or
        // infinity turns each offset arc into a single chord, so the tool centre runs inside
        // the round it should follow at a convex corner (the review's probe: a 10 x 10 square,
        // 90° bit, 1 mm tip, 2 mm width — the final pass's centre came 0.3536 mm from each
        // corner instead of the 0.5 mm tip radius, cutting 0.146 mm into the wall at full
        // depth). An infinite width passed `width > tip/2` with the depth infinite, and
        // `pass_depths` gave nothing for it: `Ok` with no passes, saying nothing.
        let square = vec![Region {
            outer: rect(0.0, 0.0, 10.0, 10.0),
            holes: vec![],
        }];
        for step in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let e = chamfer(
                &square,
                &ChamferSpec {
                    tool: VBitSpec {
                        tip_diameter: 1.0,
                        ..VBitSpec::default()
                    },
                    width: 2.0,
                    step,
                    ..ChamferSpec::default()
                },
            )
            .unwrap_err();
            assert_eq!(
                e.to_string(),
                "chamfer: the step must be positive and finite"
            );
        }
        for width in [f64::INFINITY, f64::NAN] {
            let e = chamfer(
                &square,
                &ChamferSpec {
                    tool: VBitSpec {
                        tip_diameter: 1.0,
                        ..VBitSpec::default()
                    },
                    width,
                    ..ChamferSpec::default()
                },
            )
            .unwrap_err();
            assert_eq!(e.to_string(), "chamfer: the width must be finite");
        }
    }

    #[test]
    fn a_v_bit_is_full_width_at_its_depth_and_the_flute_length_caps_it() {
        // Ported from Carvepath's `exact_profiles` (the `max_cut_depth` assertions).
        let v = ToolSpec {
            diameter: 12.0,
            ..ToolSpec::default()
        };
        let vbit = VBitSpec {
            angle_deg: 90.0,
            tip_diameter: 1.0,
            pass_depth: 3.0,
        };
        // A V-bit is full width at (D - tip) / (2 tan(a/2)); the flute length can be shorter.
        assert!((v.max_cut_depth(None, Some(&vbit)).unwrap() - 5.5).abs() < 1e-9);
        assert_eq!(v.max_cut_depth(Some(4.0), Some(&vbit)), Some(4.0));
        // Neither the flute length nor a V-bit known: nothing to say.
        assert_eq!(v.max_cut_depth(None, None), None);
    }
}
