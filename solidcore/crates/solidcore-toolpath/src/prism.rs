//! Prism carving: each shape becomes a raised bevelled prism, the V-bit's flank cutting faces
//! that rise at the bit's angle from the shape's edge to a ridge along its centre line.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`PrismParams`, `prism`).
//!
//! | Rust           | Upstream       |
//! |----------------|----------------|
//! | [`PrismSpec`]  | `PrismParams`  |
//! | [`prism`]      | `prism`        |
//! | [`PrismError`] | the `Error`    |
//!
//! Deviations: the result is this crate's [`Toolpath`](crate::Toolpath) (passes and warnings);
//! upstream's `Operation` also carries the name, the tool and the dwell (the feature crate's,
//! P2). [`PrismError`] carries the V-bit tool's and the chamfer's own refusals, which upstream's
//! one `Error(String)` passed through as text.
//!
//! One refusal Carvepath had none of: a height that is not finite. Upstream passed an infinity
//! on to the chamfer's offset (which panicked on a debug assertion and gave nothing in a release
//! one) and let a NaN height fall through to the automatic depth; here both are refused, with
//! the crate's message. A negative height is refused with upstream's message, as upstream's was.

use super::chamfer::{chamfer, ChamferError, ChamferSpec, VBitError, VBitSpec};
use super::medial::{max_inscribed_radius, TriangulationError};
use super::offset::Side;
use super::profile::Direction;
use super::region::Region;
use super::Toolpath;

/// The prism operation's parameters: upstream's `PrismParams` with the V-bit spec for the tool.
/// The defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct PrismSpec {
    /// A V-bit: its angle sets the bevel.
    pub tool: VBitSpec,
    /// Depth of the bevel at the shape's edge, mm. 0: deep enough that the widest part of each
    /// shape peaks exactly at the surface.
    pub height: f64,
    /// Climb or conventional.
    pub direction: Direction,
    /// The offset's flattening step, mm.
    pub step: f64,
}

impl Default for PrismSpec {
    /// Upstream's `PrismParams::default()`.
    fn default() -> Self {
        PrismSpec {
            tool: VBitSpec::default(),
            height: 0.0,
            direction: Direction::Climb,
            step: 0.15,
        }
    }
}

/// Why [`prism`] refused its parameters or its work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrismError {
    /// The height is negative.
    HeightNegative,
    /// The height is not a finite number.
    HeightNotFinite,
    /// The tool failed [`VBitSpec::validate`]; the message is the tool's own, already prefixed
    /// with the operation's name.
    Tool(VBitError),
    /// A region's boundary refused the triangulation.
    Triangulation(TriangulationError),
    /// The chamfer under a shape refused; the message is the chamfer's own.
    Chamfer(ChamferError),
}

impl std::fmt::Display for PrismError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PrismError::HeightNegative => f.write_str("prism: height must not be negative"),
            PrismError::HeightNotFinite => f.write_str("prism: the height must be finite"),
            PrismError::Tool(e) => write!(f, "{e}"),
            PrismError::Triangulation(e) => write!(f, "{e}"),
            PrismError::Chamfer(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PrismError {}

impl PrismSpec {
    /// The spec's checks, apart from the operation (P4.3): a command validates before it saves,
    /// the operation validates again on every call. Upstream's checks, in upstream's order; the
    /// negated comparisons are upstream's, because `!(x > tol)` refuses NaN too (`x <= tol` would
    /// not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), PrismError> {
        self.tool.validate("prism").map_err(PrismError::Tool)?;
        if self.height < 0.0 {
            return Err(PrismError::HeightNegative);
        }
        if !self.height.is_finite() {
            return Err(PrismError::HeightNotFinite);
        }
        Ok(())
    }
}

/// Prism carve the regions: each shape becomes a raised bevelled prism. The V-bit's tip runs
/// along the shape's edge at the bevel depth (stepping in from outside for shallower passes),
/// so its flank cuts faces rising at the bit's angle from the edge to a ridge along the shape's
/// centre line.
// The negated comparison below refuses NaN too (`x <= tol` would not), as in solidcore-kernel's
// sheet.rs.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn prism(regions: &[Region], p: &PrismSpec) -> Result<Toolpath, PrismError> {
    p.validate()?;
    let t = p.tool.tan_half();
    let mut passes = Vec::new();
    for region in regions {
        let h = if p.height > 0.0 {
            p.height
        } else {
            max_inscribed_radius(region).map_err(PrismError::Triangulation)? / t
        };
        if !(h > 0.0) {
            continue;
        }
        let c = ChamferSpec {
            tool: p.tool.clone(),
            width: h * t + p.tool.tip_diameter / 2.0,
            side: Side::Outside,
            direction: p.direction,
            step: p.step,
            ..ChamferSpec::default()
        };
        passes.extend(
            chamfer(std::slice::from_ref(region), &c)
                .map_err(PrismError::Chamfer)?
                .passes,
        );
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
    use cad_geom::ring::Ring;
    use cad_values::Vec2;

    use super::{prism, PrismSpec, VBitSpec};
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

    #[test]
    fn prism_peaks_at_the_surface_by_default() {
        // Ported from Carvepath's `prism_peaks_at_the_surface_by_default`.
        // A 20 x 4 bar, 90° bit: its widest inscribed circle has radius 2, so the
        // bevel is 2 deep and the faces meet at the surface along the centre line.
        let regions = vec![Region {
            outer: rect(0.0, 0.0, 20.0, 4.0),
            holes: vec![],
        }];
        let tool = VBitSpec {
            angle_deg: 90.0,
            pass_depth: 5.0,
            ..VBitSpec::default()
        };
        let op = prism(
            &regions,
            &PrismSpec {
                tool: tool.clone(),
                ..PrismSpec::default()
            },
        )
        .unwrap();
        assert!(
            (op.deepest() - 2.0).abs() < 0.01,
            "deepest {}",
            op.deepest()
        );
        // The final pass runs with its tip on the outline at full depth.
        for q in op.passes.last().unwrap().points() {
            let d = distance_to_loops(Vec2::new(q.x, q.y), &[rect(0.0, 0.0, 20.0, 4.0)]);
            assert!(d < 1e-6 && (q.z + op.deepest()).abs() < 1e-9);
        }
        // A fixed height: tip at -1 on the outline.
        let op1 = prism(
            &regions,
            &PrismSpec {
                tool,
                height: 1.0,
                ..PrismSpec::default()
            },
        )
        .unwrap();
        assert!((op1.deepest() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn prism_refuses_a_height_that_does_not_fit() {
        // Not ported from upstream: Carvepath had no tests for these refusals. Pins
        // the negative height's message and the finiteness the crate adds (upstream
        // passed an infinity on to the chamfer's offset, which panicked on a debug
        // assertion, and let a NaN height fall through to the automatic depth).
        let regions = vec![Region {
            outer: rect(0.0, 0.0, 20.0, 4.0),
            holes: vec![],
        }];
        let bad = |p: PrismSpec, want: &str| {
            assert_eq!(prism(&regions, &p).unwrap_err().to_string(), want);
        };
        bad(
            PrismSpec {
                height: -1.0,
                ..PrismSpec::default()
            },
            "prism: height must not be negative",
        );
        bad(
            PrismSpec {
                height: f64::NAN,
                ..PrismSpec::default()
            },
            "prism: the height must be finite",
        );
        bad(
            PrismSpec {
                height: f64::INFINITY,
                ..PrismSpec::default()
            },
            "prism: the height must be finite",
        );
        // The tool is validated first, with its own prefix.
        bad(
            PrismSpec {
                tool: VBitSpec {
                    angle_deg: 0.5,
                    ..VBitSpec::default()
                },
                height: -1.0,
                ..PrismSpec::default()
            },
            "prism: V-bit angle must be between 1 and 179 degrees",
        );
    }

    #[test]
    fn prism_refuses_a_bad_step() {
        // Not ported from upstream: the step refusal is the chamfer's (the review's
        // finding: a bad step turns each offset arc into a single chord, gouging the
        // part's corners), and the prism inherits it through `PrismError::Chamfer`,
        // with the chamfer's own message.
        let regions = vec![Region {
            outer: rect(0.0, 0.0, 10.0, 10.0),
            holes: vec![],
        }];
        for step in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let e = prism(
                &regions,
                &PrismSpec {
                    step,
                    ..PrismSpec::default()
                },
            )
            .unwrap_err();
            assert_eq!(
                e.to_string(),
                "chamfer: the step must be positive and finite"
            );
        }
    }
}
