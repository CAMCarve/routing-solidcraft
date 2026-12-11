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
//! with one refusal Carvepath had none of: a non-finite tip diameter (its message is the crate's;
//! upstream passed an infinity on to the pass depths, which hung or overflowed, and to the
//! offset, which panicked on a debug assertion). A negative tip diameter is accepted, as
//! upstream's was.
//!
//! The checks are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
//! would not).

use cad_geom::det;

use super::curve::simplify;
use super::depth::pass_depths;
use super::offset::{side_loops, Side};
use super::profile::{orient, Direction};
use super::ramp::ramp_closed;
use super::region::Region;
use super::Toolpath;

/// The V-bit quantities the chamfer and prism read. Upstream's `Tool` is the feature crate's
/// parameter type (P2.1), with cutting data per material and machine; the operations read only
/// these three, and the feature crate's tool computes them.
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
    /// and the positive pass depth, in upstream's order, plus the tip diameter's finiteness (a
    /// refusal Carvepath had none of — see the module header). `what` names the operation, for
    /// the message's prefix, as upstream's does (`format!("{what}: {m}")`).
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
        if !self.tip_diameter.is_finite() {
            return Err(bad(VBitCheck::TipDiameterNotFinite));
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
    TipDiameterNotFinite,
}

impl std::fmt::Display for VBitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let m = match self.check {
            VBitCheck::AngleOutOfRange => "V-bit angle must be between 1 and 179 degrees",
            VBitCheck::PassDepthNotPositive => "pass depth must be positive",
            VBitCheck::TipDiameterNotFinite => "the V-bit's flat tip diameter must be finite",
        };
        write!(f, "{}: {m}", self.what)
    }
}

impl std::error::Error for VBitError {}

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
/// verbatim, except the ramp's refusal: Carvepath's ramps could not refuse, and at the plunge
/// angle the chamfer cuts with (`0`, a vertical entry) the cap cannot be reached either; the
/// variant is here for uniformity, as in [`ProfileError`](super::ProfileError).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChamferError {
    /// The side was `On`: a chamfer is cut with the air on one side of the edge.
    SideOn,
    /// The width is not more than the V-bit's flat tip radius: the bit could not reach across
    /// the chamfer.
    WidthNotAboveTip,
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
            ChamferError::RampTooShallow => {
                f.write_str("chamfer: the ramp angle is too shallow to reach depth")
            }
            ChamferError::Tool(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ChamferError {}

/// Chamfer the regions: each edge cut from the top down, the tool centre out from the edge
/// on the air side at depth `d` by `(depth - d) * tan(θ/2) + tip radius`, so the cone's flank
/// lies on the chamfer face.
// The check below is upstream's negated comparison: `!(x > tol)` refuses NaN too (`x <= tol`
// would not), as in solidcore-kernel's sheet.rs.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn chamfer(regions: &[Region], p: &ChamferSpec) -> Result<Toolpath, ChamferError> {
    p.tool.validate("chamfer").map_err(ChamferError::Tool)?;
    if p.side == Side::On {
        return Err(ChamferError::SideOn);
    }
    if !(p.width > p.tool.tip_diameter / 2.0) {
        return Err(ChamferError::WidthNotAboveTip);
    }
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
                passes.push(simplify(&pts, 0.002));
            }
        }
    }
    Ok(Toolpath {
        passes,
        warnings: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use cad_geom::det;
    use cad_geom::ring::Ring;
    use cad_values::Vec2;

    use super::{chamfer, chamfer_depth, ChamferSpec, Side, VBitSpec};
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
        for q in op.passes.iter().flatten() {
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
        for q in &op2.passes[0] {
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
        for q in op.passes.iter().flatten() {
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
        // and the tip diameter's finiteness the crate adds (upstream passed an
        // infinity on to the pass depths, which hung, and to the offset, which
        // panicked on a debug assertion).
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
        let e = VBitSpec {
            tip_diameter: f64::INFINITY,
            ..VBitSpec::default()
        }
        .validate("chamfer")
        .expect_err("refused");
        assert_eq!(
            e.to_string(),
            "chamfer: the V-bit's flat tip diameter must be finite"
        );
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
}
