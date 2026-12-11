//! A cutter's shape: how high its surface stands above its tip at each distance from its axis.
//! The 3D operations (P1.6) compensate a height map with it, so the tip goes where the cutter
//! touches the surface and no lower.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`Tool::radius`,
//! `Tool::stepover_base`, `Tool::profile_height`, and the kind checks of `Tool::validate`).
//!
//! | Rust                       | Upstream                       |
//! |----------------------------|--------------------------------|
//! | [`Cutter`]                 | `Tool` (its kind and shape)    |
//! | [`CutterShape`]            | `ToolKind` (the cutting ones)  |
//! | [`Cutter::profile_height`] | `Tool::profile_height`         |
//! | [`Cutter::stepover_base`]  | `Tool::stepover_base`          |
//! | [`Cutter::validate`]       | `Tool::validate` (shape checks)|
//!
//! Deviations: upstream's `Tool` is the feature crate's parameter type (P2.1), carrying every
//! kind (laser, drill, thread mill) and its cutting data; a [`Cutter`] carries only the diameter
//! and the shape the 3D maths reads. Upstream's end mill, drill and thread mill all fall to the
//! flat branch of `profile_height`; here they are [`CutterShape::Flat`]. The shape checks are
//! `Tool::validate`'s, with its messages; the diameter's message is the 3D operations' own
//! ("tool diameter must be above 0", upstream `relief.rs`'s `finishing` and `roughing`), as a
//! [`Cutter`] is only theirs. The crate adds what the checks lacked: an infinite diameter or
//! tapered tip radius is refused (upstream's `> 0` let infinity through; the corner radius needs
//! nothing more, its `<= radius` refuses infinity already); a V-bit's diameter must be above 0
//! too (upstream's `validate` exempted V-bits, whose profile then fell back to a 1e-9 mm radius);
//! and a V-bit's tip diameter must not be negative, as
//! [`VBitSpec::validate`](crate::VBitSpec::validate) requires since P1.3.

use cad_geom::det;

/// The cutting shape of a [`Cutter`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CutterShape {
    /// A flat end mill (also a drill or anything else with a flat bottom).
    Flat,
    /// A ball nose: a hemisphere of the cutter's radius.
    Ball,
    /// A bull nose: a flat bottom with rounded corners.
    Bull {
        /// The corner radius, mm, between 0 and the cutter's radius.
        corner_radius: f64,
    },
    /// A tapered ball nose: a ball tip, then a cone tangent to it.
    TaperedBall {
        /// The ball tip's radius, mm.
        tip_radius: f64,
        /// The taper's included angle, degrees.
        angle_deg: f64,
    },
    /// A V-bit: a cone from a flat tip.
    VBit {
        /// The included angle, degrees.
        angle_deg: f64,
        /// The flat at the point, mm (0: a true point).
        tip_diameter: f64,
    },
}

/// A cutter as the 3D maths reads it: its cutting diameter and its shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cutter {
    /// The cutting diameter, mm.
    pub diameter: f64,
    /// The shape.
    pub shape: CutterShape,
}

/// Why a [`Cutter`] failed [`Cutter::validate`]: upstream's `Tool::validate` messages, prefixed
/// with the operation's name, as upstream's did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CutterError {
    /// The operation's name, the message's prefix.
    what: &'static str,
    /// Which check refused.
    check: CutterCheck,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CutterCheck {
    DiameterNotPositive,
    CornerRadius,
    TaperedBall,
    VBitAngle,
    VBitTip,
}

impl std::fmt::Display for CutterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let m = match self.check {
            CutterCheck::DiameterNotPositive => "tool diameter must be above 0",
            CutterCheck::CornerRadius => "the corner radius must be between 0 and the tool's radius",
            CutterCheck::TaperedBall => {
                "a tapered ball nose needs a tip radius above 0 and a taper angle between 0.1 and 90 degrees"
            }
            CutterCheck::VBitAngle => "V-bit angle must be between 1 and 179 degrees",
            CutterCheck::VBitTip => "the V-bit's flat tip diameter must not be negative",
        };
        write!(f, "{}: {m}", self.what)
    }
}

impl std::error::Error for CutterError {}

impl Cutter {
    /// The cutting radius, mm.
    pub fn radius(&self) -> f64 {
        self.diameter / 2.0
    }

    /// The width a step-over is a fraction of, mm: a tapered ball nose's ball tip (its cutting
    /// diameter is the far wider taper end), otherwise the diameter.
    pub fn stepover_base(&self) -> f64 {
        match self.shape {
            CutterShape::TaperedBall { tip_radius, .. } if tip_radius > 0.0 => 2.0 * tip_radius,
            _ => self.diameter,
        }
    }

    /// Height of the cutter's surface above its tip at `r` from its axis, mm: its exact profile.
    /// Beyond the cutting diameter (or a V-bit's width) it is the height at the edge.
    pub fn profile_height(&self, r: f64) -> f64 {
        let big = self.radius().max(1e-9);
        let r = r.abs().min(big);
        match self.shape {
            CutterShape::Ball => big - (big * big - r * r).max(0.0).sqrt(),
            CutterShape::Bull { corner_radius } => {
                let rc = corner_radius.clamp(0.0, big);
                let flat = big - rc;
                if r <= flat {
                    0.0
                } else {
                    let u = r - flat;
                    rc - (rc * rc - u * u).max(0.0).sqrt()
                }
            }
            CutterShape::TaperedBall {
                tip_radius,
                angle_deg,
            } => {
                // A ball of radius rt, then a cone tangent to it at its half angle.
                let rt = tip_radius.max(1e-6);
                let half = (angle_deg / 2.0).to_radians().clamp(1e-4, 1.5);
                let r0 = rt * det::cos(half);
                if r <= r0 {
                    rt - (rt * rt - r * r).max(0.0).sqrt()
                } else {
                    rt - rt * det::sin(half) + (r - r0) / det::tan(half)
                }
            }
            CutterShape::VBit {
                angle_deg,
                tip_diameter,
            } => {
                let t = tip_diameter / 2.0;
                if r <= t {
                    0.0
                } else {
                    (r - t) / det::tan(angle_deg.to_radians() / 2.0).max(1e-9)
                }
            }
            CutterShape::Flat => 0.0,
        }
    }

    /// Upstream's `Tool::validate` for the quantities a cutter carries: a positive diameter, then
    /// the shape's own checks, each also refusing a value that is not finite. `what` names the
    /// operation, for the message's prefix.
    // The checks below are upstream's negated comparisons: `!(x > tol)` refuses NaN too (`x <= tol`
    // would not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self, what: &'static str) -> Result<(), CutterError> {
        let bad = |check| Err(CutterError { what, check });
        if !(self.diameter > 0.0 && self.diameter.is_finite()) {
            return bad(CutterCheck::DiameterNotPositive);
        }
        match self.shape {
            CutterShape::Flat | CutterShape::Ball => {}
            CutterShape::Bull { corner_radius } => {
                if !(corner_radius >= 0.0 && corner_radius <= self.radius()) {
                    return bad(CutterCheck::CornerRadius);
                }
            }
            CutterShape::TaperedBall {
                tip_radius,
                angle_deg,
            } => {
                if !(tip_radius > 0.0 && tip_radius.is_finite() && (0.1..90.0).contains(&angle_deg))
                {
                    return bad(CutterCheck::TaperedBall);
                }
            }
            CutterShape::VBit {
                angle_deg,
                tip_diameter,
            } => {
                if !(1.0..179.0).contains(&angle_deg) {
                    return bad(CutterCheck::VBitAngle);
                }
                if !(tip_diameter >= 0.0 && tip_diameter.is_finite()) {
                    return bad(CutterCheck::VBitTip);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use cad_geom::det;

    use super::{Cutter, CutterShape};

    #[test]
    fn exact_profiles() {
        // Ported from Carvepath's `exact_profiles` (tests/library.rs; the `max_cut_depth`
        // assertions went with P1.4).
        let ball = Cutter {
            diameter: 6.0,
            shape: CutterShape::Ball,
        };
        assert!((ball.profile_height(3.0) - 3.0).abs() < 1e-9);
        let bull = Cutter {
            diameter: 6.0,
            shape: CutterShape::Bull { corner_radius: 1.0 },
        };
        assert_eq!(bull.profile_height(1.9), 0.0);
        assert!((bull.profile_height(3.0) - 1.0).abs() < 1e-9);
        let v = Cutter {
            diameter: 12.0,
            shape: CutterShape::VBit {
                angle_deg: 90.0,
                tip_diameter: 1.0,
            },
        };
        assert_eq!(v.profile_height(0.4), 0.0);
        assert!((v.profile_height(2.5) - 2.0).abs() < 1e-9);
        // Tapered ball nose: a ball to the tangent point, then the cone, continuous there.
        let t = Cutter {
            diameter: 6.35,
            shape: CutterShape::TaperedBall {
                tip_radius: 0.8,
                angle_deg: 7.2,
            },
        };
        let half = 3.6f64.to_radians();
        let r0 = 0.8 * det::cos(half);
        let (a, b) = (t.profile_height(r0 - 1e-7), t.profile_height(r0 + 1e-7));
        assert!((a - b).abs() < 1e-5, "{a} {b}");
        assert!((t.profile_height(0.3) - (0.8 - (0.64f64 - 0.09).sqrt())).abs() < 1e-9);
        let far = t.profile_height(2.0);
        assert!((far - (0.8 - 0.8 * det::sin(half) + (2.0 - r0) / det::tan(half))).abs() < 1e-9);
    }

    #[test]
    fn a_tapered_ball_noses_step_over_is_off_its_tip() {
        // Upstream's `stepover_base` (tests/library.rs's `stepover_width` row): a tapered ball
        // nose steps over by a fraction of its ball tip, anything else of its diameter.
        let t = Cutter {
            diameter: 6.35,
            shape: CutterShape::TaperedBall {
                tip_radius: 0.25,
                angle_deg: 10.0,
            },
        };
        assert_eq!(t.stepover_base(), 0.5);
        let e = Cutter {
            diameter: 6.35,
            shape: CutterShape::Flat,
        };
        assert_eq!(e.stepover_base(), 6.35);
    }

    #[test]
    fn bad_cutters_are_refused_with_upstreams_messages() {
        // Not ported: Carvepath never tested `Tool::validate`'s shape checks. Each message is
        // upstream's, prefixed with the operation; the finiteness, and the V-bit's diameter, are
        // the crate's.
        let check = |diameter: f64, shape: CutterShape| {
            Cutter { diameter, shape }
                .validate("3D roughing")
                .map_err(|e| e.to_string())
        };
        let v60 = CutterShape::VBit {
            angle_deg: 60.0,
            tip_diameter: 0.0,
        };
        for d in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            for shape in [CutterShape::Flat, v60] {
                assert_eq!(
                    check(d, shape).unwrap_err(),
                    "3D roughing: tool diameter must be above 0"
                );
            }
        }
        for rc in [-0.1, 3.1, f64::NAN, f64::INFINITY] {
            assert_eq!(
                check(6.0, CutterShape::Bull { corner_radius: rc }).unwrap_err(),
                "3D roughing: the corner radius must be between 0 and the tool's radius"
            );
        }
        for (tip_radius, angle_deg) in
            [(0.0, 10.0), (f64::INFINITY, 10.0), (0.2, 0.05), (0.2, 90.0)]
        {
            assert_eq!(
                check(
                    6.0,
                    CutterShape::TaperedBall {
                        tip_radius,
                        angle_deg
                    }
                )
                .unwrap_err(),
                "3D roughing: a tapered ball nose needs a tip radius above 0 and a taper angle between 0.1 and 90 degrees"
            );
        }
        assert_eq!(
            check(
                6.0,
                CutterShape::VBit {
                    angle_deg: 179.0,
                    tip_diameter: 0.0
                }
            )
            .unwrap_err(),
            "3D roughing: V-bit angle must be between 1 and 179 degrees"
        );
        for tip in [-0.1, f64::NAN, f64::INFINITY] {
            assert_eq!(
                check(
                    6.0,
                    CutterShape::VBit {
                        angle_deg: 60.0,
                        tip_diameter: tip
                    }
                )
                .unwrap_err(),
                "3D roughing: the V-bit's flat tip diameter must not be negative"
            );
        }
        assert!(check(6.0, CutterShape::Bull { corner_radius: 3.0 }).is_ok());
        assert!(check(6.0, CutterShape::Ball).is_ok());
    }
}
