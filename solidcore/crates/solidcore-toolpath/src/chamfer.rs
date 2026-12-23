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
    /// How much deeper than the chamfer the cut goes along the same face, so the bit's tip
    /// ends off the edge, mm (CAMCarve/routing#73; 0: the tip ends on it). Only with the line at
    /// the chamfer's bottom.
    pub overcut: f64,
    /// Which end of the bevel the drawn line is at (CAMCarve/routing#73).
    pub line_at: LineAt,
}

/// Which end of the bevel the drawn line is at (CAMCarve/routing#73).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineAt {
    /// The bevel runs down to the line: the edge of a part or hole, broken (upstream's chamfer).
    #[default]
    Bottom,
    /// The bevel starts at the line on the top face and runs down away from it, on the chamfer's
    /// side.
    Top,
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
            overcut: 0.0,
            line_at: LineAt::Bottom,
        }
    }
}

/// The most an overcut may be, mm: the bit's flank must reach that far below the chamfer.
pub const MAX_OVERCUT: f64 = 50.0;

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
    /// The overcut is negative, not finite or past [`MAX_OVERCUT`] (CAMCarve/routing#73).
    OvercutInvalid,
    /// An overcut was asked with the line at the bevel's top, where there is no edge for the tip
    /// to stay off (CAMCarve/routing#73).
    OvercutAtTop,
    /// A ball-nose chamfer's radius, angle or stepover is out of range (CAMCarve/routing#73).
    BallInvalid,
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
            ChamferError::OvercutInvalid => write!(
                f,
                "chamfer: the overcut must be 0 to {MAX_OVERCUT} mm"
            ),
            ChamferError::OvercutAtTop => f.write_str(
                "chamfer: an overcut keeps the tip off the edge at the chamfer's bottom; with the line at the top there is none"
            ),
            ChamferError::BallInvalid => f.write_str(
                "chamfer: a ball-nose chamfer needs a positive radius and stepover and an angle between 1 and 89 degrees"
            ),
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
        overcut_ok(self.overcut, self.line_at)
    }
}

/// The overcut's checks, the V-bit's and the ball's (CAMCarve/routing#73).
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn overcut_ok(overcut: f64, line_at: LineAt) -> Result<(), ChamferError> {
    if !(0.0..=MAX_OVERCUT).contains(&overcut) {
        return Err(ChamferError::OvercutInvalid);
    }
    if overcut > 0.0 && line_at == LineAt::Top {
        return Err(ChamferError::OvercutAtTop);
    }
    Ok(())
}

/// Chamfer the regions: each edge cut from the top down, the tool centre out from the edge
/// on the air side at depth `d` by `(depth - d) * tan(θ/2) + tip radius`, so the cone's flank
/// lies on the chamfer face.
pub fn chamfer(regions: &[Region], p: &ChamferSpec) -> Result<Toolpath, ChamferError> {
    p.validate()?;
    let t = p.tool.tan_half();
    let depth = chamfer_depth(p);
    let tip_r = p.tool.tip_diameter / 2.0;
    // The overcut carries the cut on down the same face (#73): the last pass's tip is `overcut`
    // deeper and `overcut·tan` further out, off the edge.
    let o = p.overcut;
    let deepest = depth + o;
    let mut passes = Vec::new();
    for region in regions {
        for d in pass_depths(deepest, p.tool.pass_depth) {
            // The cone's flank lies on the chamfer face at the last pass, and behind it, in the
            // air, before: the tool centre sits out from the edge on the air side by
            // (deepest - d)·tan(θ/2) + overcut·tan(θ/2) + tip radius with the line at the
            // bevel's bottom (upstream's, with no overcut), and by (2·depth - d)·tan(θ/2) + tip
            // radius with the line at its top, where the flank meets the line on the top face.
            let off = match p.line_at {
                LineAt::Bottom => (deepest - d) * t + o * t + tip_r,
                LineAt::Top => (2.0 * depth - d) * t + tip_r,
            };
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
        notes: Vec::new(),
    })
}

/// A chamfer cut with a ball-nose tool (CAMCarve/routing#73): the face at `angle_deg` from
/// vertical, which no cone sets, cut in passes the ball's `stepover` apart along the face, each
/// with the ball tangent to it.
#[derive(Debug, Clone, PartialEq)]
pub struct BallChamferSpec {
    /// The ball's radius, mm.
    pub radius: f64,
    /// The face's angle from vertical, degrees (45: the face a 90° V-bit cuts).
    pub angle_deg: f64,
    /// How far apart the passes touch the face, mm.
    pub stepover: f64,
    /// Width of the chamfer across the top face, mm.
    pub width: f64,
    /// Outside or inside, as [`ChamferSpec`]'s.
    pub side: Side,
    /// Climb or conventional.
    pub direction: Direction,
    /// The offset's flattening step, mm.
    pub step: f64,
    /// How much further down the face the passes go, past the line, mm (only with the line at
    /// the bottom).
    pub overcut: f64,
    /// Which end of the bevel the drawn line is at.
    pub line_at: LineAt,
}

impl Default for BallChamferSpec {
    fn default() -> Self {
        BallChamferSpec {
            radius: 3.0,
            angle_deg: 45.0,
            stepover: 0.3,
            width: 1.0,
            side: Side::Outside,
            direction: Direction::Climb,
            step: 0.15,
            overcut: 0.0,
            line_at: LineAt::Bottom,
        }
    }
}

/// The most passes one ball-nose chamfer takes down its face: the stepover sets them.
pub const MAX_BALL_PASSES: usize = 2_000;

impl BallChamferSpec {
    /// The chamfer's depth: its width over the face's slope.
    pub fn depth(&self) -> f64 {
        self.width / det::tan(self.angle_deg.to_radians())
    }

    /// The spec's checks, as [`ChamferSpec::validate`]'s.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), ChamferError> {
        if self.side == Side::On {
            return Err(ChamferError::SideOn);
        }
        if !(self.radius > 0.0
            && self.radius.is_finite()
            && self.stepover > 0.0
            && self.stepover.is_finite()
            && (1.0..=89.0).contains(&self.angle_deg))
        {
            return Err(ChamferError::BallInvalid);
        }
        if !(self.width > 0.0 && self.width.is_finite()) {
            return Err(ChamferError::WidthNotFinite);
        }
        if !(self.step > 0.0 && self.step.is_finite()) {
            return Err(ChamferError::StepNotPositive);
        }
        overcut_ok(self.overcut, self.line_at)?;
        let face = (self.depth() + self.overcut) / det::cos(self.angle_deg.to_radians());
        if face / self.stepover > MAX_BALL_PASSES as f64 {
            return Err(ChamferError::BallInvalid);
        }
        Ok(())
    }
}

/// Chamfer the regions with a ball-nose tool: passes down the face from its top, each touching
/// it at one more stepover, the ball's centre one radius off the face on the air side, so the
/// ball never crosses it. Measured from the line, out on the air side: with the line at the
/// bevel's bottom the face runs from `width` in on the top face down to the line at the
/// chamfer's depth (and on, by the overcut); with the line at its top, from the line down to
/// `width` out.
pub fn ball_chamfer(regions: &[Region], p: &BallChamferSpec) -> Result<Toolpath, ChamferError> {
    p.validate()?;
    let a = p.angle_deg.to_radians();
    let (sin, cos) = (det::sin(a), det::cos(a));
    let depth = p.depth();
    let deepest = depth + p.overcut;
    let face = deepest / cos;
    let n = ((face / p.stepover).ceil() as usize).max(1);
    let r = p.radius;
    // Each contact, `s` down the face from its top: its offset out from the line on the air side
    // and its height (`u`, `z`), then the ball's centre one radius off the face, toward the air.
    let contacts: Vec<(f64, f64)> = (0..=n)
        .map(|k| {
            let s = face * k as f64 / n as f64;
            let z = -s * cos;
            match p.line_at {
                // The face falls outward to the line: at the top `width` in (`u` = -width).
                LineAt::Bottom => (-(depth + z) * det::tan(a) + r * cos, z + r * sin - r),
                // The face falls outward from the line.
                LineAt::Top => (-z * det::tan(a) + r * cos, z + r * sin - r),
            }
        })
        .collect();
    let mut passes = Vec::new();
    for region in regions {
        for &(off, tip) in &contacts {
            for (ring, material_inside) in side_loops(region, p.side, off, p.step) {
                let ring = orient(ring.to_vec(), material_inside, p.direction);
                let Some(pts) = ramp_closed(&ring, tip, tip, 0.0) else {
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
        notes: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use cad_geom::det;
    use cad_geom::ring::Ring;
    use cad_values::Vec2;

    use super::{
        ball_chamfer, chamfer, chamfer_depth, BallChamferSpec, ChamferError, ChamferSpec, LineAt,
        Pass, Side, ToolSpec, VBitSpec,
    };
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

    /// Every point of `pass` at `z`, `off` out from the rectangle on the air side (0.01 mm for
    /// the offset's flattening at the corners).
    fn pass_at(pass: &Pass, z: f64, off: f64) {
        for q in pass.points() {
            assert!((q.z - z).abs() < 1e-9, "z {} for {z}", q.z);
            let outside = !(q.x > 0.0 && q.x < 40.0 && q.y > 0.0 && q.y < 20.0);
            let d = distance_to_loops(Vec2::new(q.x, q.y), &[rect(0.0, 0.0, 40.0, 20.0)]);
            let signed = if outside { d } else { -d };
            assert!(
                (signed - off).abs() < 0.01,
                "{q:?}: {signed} out, not {off}"
            );
        }
    }

    /// CAMCarve/routing#73: an overcut carries a V-bit's chamfer on down the same face, so the
    /// last pass's tip is off the edge; with the line at the bevel's top the flank meets the line
    /// on the top face and the bevel runs out from it; an overcut there is refused.
    #[test]
    fn an_overcut_and_the_line_at_the_top() {
        let base = ChamferSpec {
            width: 1.0,
            ..ChamferSpec::default()
        };
        // 90°, 1 mm wide: 1 deep. 0.5 more: one pass at -1.5, its tip 0.5 out from the edge.
        let op = chamfer(
            &rect_region(),
            &ChamferSpec {
                overcut: 0.5,
                ..base.clone()
            },
        )
        .unwrap();
        assert_eq!(op.passes.len(), 1);
        pass_at(&op.passes[0], -1.5, 0.5);
        // The line at the top: at -1 the tip is 1 out, the flank on the line at the top face.
        let top = ChamferSpec {
            line_at: LineAt::Top,
            ..base.clone()
        };
        let op = chamfer(&rect_region(), &top).unwrap();
        pass_at(&op.passes[0], -1.0, 1.0);
        // In 0.5 mm passes the first sits behind the face, in the air: 1.5 out at -0.5.
        let shallow = ChamferSpec {
            tool: VBitSpec {
                pass_depth: 0.5,
                ..VBitSpec::default()
            },
            ..top.clone()
        };
        let op = chamfer(&rect_region(), &shallow).unwrap();
        pass_at(&op.passes[0], -0.5, 1.5);
        pass_at(&op.passes[1], -1.0, 1.0);
        assert_eq!(
            chamfer(
                &rect_region(),
                &ChamferSpec {
                    overcut: 0.5,
                    ..top
                }
            )
            .err(),
            Some(ChamferError::OvercutAtTop)
        );
        for overcut in [-0.1, f64::NAN, 51.0] {
            assert_eq!(
                chamfer(
                    &rect_region(),
                    &ChamferSpec {
                        overcut,
                        ..base.clone()
                    }
                )
                .err(),
                Some(ChamferError::OvercutInvalid)
            );
        }
    }

    /// CAMCarve/routing#73: a ball-nose chamfer's passes keep the ball tangent to the face, from
    /// its top down to the line (and on by the overcut), a stepover apart along it.
    #[test]
    fn a_ball_nose_chamfer_keeps_the_ball_on_the_face() {
        let (r, a) = (3.0_f64, 45.0_f64.to_radians());
        let (sin, cos, tan) = (det::sin(a), det::cos(a), det::tan(a));
        for (line_at, overcut) in [
            (LineAt::Bottom, 0.0),
            (LineAt::Bottom, 0.5),
            (LineAt::Top, 0.0),
        ] {
            let p = BallChamferSpec {
                radius: r,
                angle_deg: 45.0,
                stepover: 0.25,
                width: 2.0,
                overcut,
                line_at,
                ..BallChamferSpec::default()
            };
            let op = ball_chamfer(&rect_region(), &p).unwrap();
            let face = (2.0 + overcut) / cos;
            assert_eq!(
                op.passes.len(),
                (face / 0.25).ceil() as usize + 1,
                "{line_at:?}"
            );
            for (k, pass) in op.passes.iter().enumerate() {
                let q = pass.points().next().unwrap();
                let d = distance_to_loops(Vec2::new(q.x, q.y), &[rect(0.0, 0.0, 40.0, 20.0)]);
                let (u, zc) = (d, q.z + r);
                // The ball's centre one radius off the face, on the air side: the face through
                // (-2, 0) and (0, -2) with the line at the bottom, (0, 0) and (2, -2) at the top.
                let off_face = match line_at {
                    LineAt::Bottom => (u + tan * zc + tan * 2.0) * cos,
                    LineAt::Top => (u + tan * zc) * cos,
                };
                assert!(
                    (off_face - r).abs() < 0.01,
                    "{line_at:?} pass {k}: {off_face}"
                );
            }
            // The last pass touches the face's lowest point: at the line, or the overcut on.
            let last = op.passes.last().unwrap().points().next().unwrap();
            let low = -(2.0 + overcut);
            assert!(
                (last.z - (low + r * sin - r)).abs() < 1e-9,
                "{line_at:?}: {}",
                last.z
            );
        }
        let bad = |p: BallChamferSpec| ball_chamfer(&rect_region(), &p).err();
        for p in [
            BallChamferSpec {
                radius: 0.0,
                ..BallChamferSpec::default()
            },
            BallChamferSpec {
                angle_deg: 90.0,
                ..BallChamferSpec::default()
            },
            BallChamferSpec {
                stepover: 0.0,
                ..BallChamferSpec::default()
            },
            BallChamferSpec {
                stepover: 1e-6,
                ..BallChamferSpec::default()
            },
        ] {
            assert_eq!(bad(p), Some(ChamferError::BallInvalid));
        }
    }
}
