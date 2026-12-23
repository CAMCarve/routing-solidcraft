//! Peck drilling: the drill runs hole by hole, nearest neighbour from the origin, feeding each
//! hole in pecks and retracting between them — clear of the hole, or 0.5 mm up to break the
//! chip.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`DrillParams`, `drill`,
//! `DRILL_CLEARANCE`).
//!
//! | Rust           | Upstream          |
//! |----------------|-------------------|
//! | [`DrillSpec`]  | `DrillParams`     |
//! | [`drill`]      | `drill`           |
//! | [`DrillError`] | the `Error`       |
//!
//! Deviations: the result is this crate's [`Toolpath`](crate::Toolpath) (passes, dwell,
//! warnings); upstream's `Operation` also carries the name and the tool (the feature crate's,
//! P2). The dwell time rides on the result, as upstream's rode on the operation: the writer's
//! dwell line (P2.3) and the time estimate's dwell integration (P1.7) read it. Upstream's
//! `[f64; 2]`/`[f64; 3]` points are [`Vec2`]/[`Vec3`]s and its `len2` is [`Vec2Geom::dist`]
//! (the pinned `det::hypot`, the same bits). The holes are the (centre, radius) pairs
//! [`crate::sketch_circles`] gives. Upstream's `drill` checked no tool (it never called
//! `validate`), and neither does this: the checks are the depth/peck/dwell and plunge-feed ones,
//! whose messages are upstream's (in [`DrillError`]'s `Display`); the depth, peck and dwell also
//! carry `is_finite` (the review's finding: upstream's negated comparisons refuse NaN but `+∞`
//! passed and fed to z = −∞, or with a peck drilled nothing). The peck depths come from
//! [`pass_depths`], which gives nothing for a non-finite depth or a non-positive pass depth, so
//! such a hole gets its single rapid and no feed — upstream's `pass_depths` had no such guard
//! (it turned an infinite depth into `usize::MAX` passes and hung).

use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};

use super::depth::pass_depths;
use super::offset::ToolSpec;
use super::order::{cutting_order, CutOrder, Stop};
use super::{Move, Pass, Toolpath};

/// Above the stock before feeding into a hole, mm (upstream's `DRILL_CLEARANCE`; thread
/// milling's approach moves use it too).
pub(crate) const DRILL_CLEARANCE: f64 = 1.0;

/// The short retract's lift and the re-entry gap above the last peck, mm, unless set
/// (upstream's fixed 0.5).
pub const RETRACT_GAP: f64 = 0.5;

/// The most the retract gap may be, mm: a lift that breaks the chip stays near the hole.
pub const MAX_RETRACT_GAP: f64 = 10.0;

/// The drilling operation's parameters: upstream's `DrillParams`. The defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct DrillSpec {
    /// The drill.
    pub tool: ToolSpec,
    /// Depth of the hole below the stock's top, mm.
    pub depth: f64,
    /// Depth of each peck, mm (0: drill in one go).
    pub peck: f64,
    /// After each peck: true lifts clear of the hole, false lifts `retract_gap` to break the chip.
    pub full_retract: bool,
    /// How far the short retract lifts to break the chip, and how far above the last peck's
    /// end the tool comes back down quickly before feeding on, mm (upstream's fixed 0.5).
    pub retract_gap: f64,
    /// Pause at the bottom of each hole, seconds.
    pub dwell_s: f64,
    /// Pause after every peck as well, not only at the bottom (the same `dwell_s`).
    pub dwell_each_peck: bool,
    /// Only circles with a diameter in this range, mm (0: no limit).
    pub min_diameter: f64,
    /// Only circles with a diameter in this range, mm (0: no limit).
    pub max_diameter: f64,
    /// The order the holes are drilled in.
    pub order: CutOrder,
}

impl Default for DrillSpec {
    fn default() -> Self {
        DrillSpec {
            tool: ToolSpec {
                diameter: 3.0,
                feed: 300.0,
                plunge_feed: 300.0,
                ..ToolSpec::default()
            },
            depth: 6.0,
            peck: 2.0,
            full_retract: true,
            retract_gap: RETRACT_GAP,
            dwell_s: 0.0,
            dwell_each_peck: false,
            min_diameter: 0.0,
            max_diameter: 0.0,
            order: CutOrder::Optimized,
        }
    }
}

/// Why [`drill`] refused its parameters or found nothing to drill. Each message is upstream's,
/// verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrillError {
    /// The depth is not positive, or the peck or the dwell is negative — and each is refused
    /// when it is not finite either (the review's finding).
    DepthPeckDwellInvalid,
    /// The tool's plunge feed is not positive.
    PlungeFeedNotPositive,
    /// The retract gap is not above 0 and at most [`MAX_RETRACT_GAP`] (CAMCarve/routing#72).
    RetractGapInvalid,
    /// No circle passed the diameter limits.
    NoCircles,
}

impl std::fmt::Display for DrillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DrillError::DepthPeckDwellInvalid => {
                f.write_str("drilling: depth must be positive, peck and dwell not negative")
            }
            DrillError::PlungeFeedNotPositive => {
                f.write_str("drilling: plunge feed must be positive")
            }
            DrillError::RetractGapInvalid => write!(
                f,
                "drilling: the retract gap must be above 0 mm and at most {MAX_RETRACT_GAP} mm"
            ),
            DrillError::NoCircles => {
                f.write_str("drilling: no circles to drill (check the diameter limits)")
            }
        }
    }
}

impl std::error::Error for DrillError {}

impl DrillSpec {
    /// The spec's checks, apart from the operation (P4.3): a command validates before it saves,
    /// the operation validates again on every call. Upstream's checks, in upstream's order; the
    /// negated comparisons are upstream's, because `!(x > tol)` refuses NaN too (`x <= tol` would
    /// not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), DrillError> {
        // The finiteness checks are the crate's addition (the review's finding: `+∞` passed and
        // fed to z = −∞, or drilled nothing at all).
        if !(self.depth > 0.0
            && self.depth.is_finite()
            && self.peck >= 0.0
            && self.peck.is_finite()
            && self.dwell_s >= 0.0
            && self.dwell_s.is_finite())
        {
            return Err(DrillError::DepthPeckDwellInvalid);
        }
        if !(self.retract_gap > 0.0 && self.retract_gap <= MAX_RETRACT_GAP) {
            return Err(DrillError::RetractGapInvalid);
        }
        if !(self.tool.plunge_feed > 0.0) {
            return Err(DrillError::PlungeFeedNotPositive);
        }
        Ok(())
    }
}

/// Drill every circle: rapid to above the stock, then feed each peck, retracting between them.
pub fn drill(circles: &[(Vec2, f64)], p: &DrillSpec) -> Result<Toolpath, DrillError> {
    p.validate()?;
    let picked: Vec<Vec2> = circles
        .iter()
        .filter(|(_, rad)| {
            let d = rad * 2.0;
            (p.min_diameter <= 0.0 || d >= p.min_diameter - 1e-9)
                && (p.max_diameter <= 0.0 || d <= p.max_diameter + 1e-9)
        })
        .map(|(c, _)| *c)
        .collect();
    if picked.is_empty() {
        return Err(DrillError::NoCircles);
    }
    // Nearest-neighbour order from the origin.
    let mut left = picked;
    let mut order = Vec::new();
    let mut at = Vec2::ZERO;
    if p.order != CutOrder::Optimized {
        let stops: Vec<Stop> = left.iter().filter_map(|q| Stop::around([q])).collect();
        order = cutting_order(&stops, p.order, |_, _| false)
            .into_iter()
            .filter_map(|i| left.get(i).copied())
            .collect();
        left.clear();
    }
    while !left.is_empty() {
        let (i, _) = left.iter().enumerate().fold((0, f64::MAX), |b, (i, q)| {
            let d = at.dist(*q);
            if d < b.1 {
                (i, d)
            } else {
                b
            }
        });
        at = left.swap_remove(i);
        order.push(at);
    }
    let depths = if p.peck > 0.0 {
        pass_depths(p.depth, p.peck)
    } else {
        vec![p.depth]
    };
    let mut passes = Vec::new();
    for c in order {
        let mut moves = vec![Move {
            to: Vec3::new(c.x, c.y, DRILL_CLEARANCE),
            rapid: true,
        }];
        let mut prev = 0.0;
        for (k, &d) in depths.iter().enumerate() {
            if k > 0 {
                // Back down quickly to the gap above where the last peck ended.
                moves.push(Move {
                    // Never above the clearance a full retract rises to.
                    to: Vec3::new(c.x, c.y, (p.retract_gap - prev).min(DRILL_CLEARANCE)),
                    rapid: true,
                });
            }
            moves.push(Move {
                to: Vec3::new(c.x, c.y, -d),
                rapid: false,
            });
            if k + 1 < depths.len() {
                let up = if p.full_retract {
                    DRILL_CLEARANCE
                } else {
                    // Never above the clearance a full retract rises to.
                    (p.retract_gap - d).min(DRILL_CLEARANCE)
                };
                moves.push(Move {
                    to: Vec3::new(c.x, c.y, up),
                    rapid: true,
                });
            }
            prev = d;
        }
        passes.push(Pass { moves });
    }
    Ok(Toolpath {
        passes,
        dwell_s: p.dwell_s,
        dwell_each_peck: p.dwell_each_peck,
        warnings: Vec::new(),
        notes: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use cad_values::{Seg2, Vec2};

    use super::{drill, DrillError, DrillSpec, DRILL_CLEARANCE, MAX_RETRACT_GAP};
    use crate::offset::ToolSpec;
    use crate::region::sketch_circles;

    /// The circles a drilling sketch gives, through [`sketch_circles`]: three full-circle arcs
    /// and a line, where upstream's `circles_sketch` fixture parsed a sketch whose circles were
    /// the three arcs plus a construction circle (the feature crate leaves construction curves
    /// out before they reach the maths, P2.1).
    fn circles_sketch() -> Vec<(Vec2, f64)> {
        let segs = [
            Seg2::Arc {
                center: Vec2::new(10.0, 10.0),
                radius: 2.5,
                start: 0.0,
                sweep: std::f64::consts::TAU,
            },
            Seg2::Arc {
                center: Vec2::new(30.0, 10.0),
                radius: 1.5,
                start: 0.0,
                sweep: std::f64::consts::TAU,
            },
            Seg2::Arc {
                center: Vec2::new(20.0, 25.0),
                radius: 4.0,
                start: 0.0,
                sweep: std::f64::consts::TAU,
            },
            Seg2::Line {
                a: Vec2::ZERO,
                b: Vec2::new(5.0, 0.0),
            },
        ];
        sketch_circles(&segs)
    }

    #[test]
    fn drilling_pecks_every_circle_to_depth() {
        // Ported from Carvepath's `drilling_pecks_every_circle_to_depth`.
        let circles = circles_sketch();
        assert_eq!(circles.len(), 3, "the line is not a circle");
        let p = DrillSpec {
            depth: 5.0,
            peck: 2.0,
            ..DrillSpec::default()
        };
        let op = drill(&circles, &p).unwrap();
        assert_eq!(op.passes.len(), 3);
        for ps in &op.passes {
            let c = ps.moves[0].to;
            assert!(
                ps.moves.iter().all(|m| m.to.x == c.x && m.to.y == c.y),
                "stays over its hole"
            );
            assert!(
                (ps.moves.iter().map(|m| m.to.z).fold(f64::MAX, f64::min) + 5.0).abs() < 1e-9,
                "reaches -5"
            );
            // Each feed move goes down at most one peck (5/3 mm) plus the 0.5 mm re-entry gap.
            let mut z = ps.moves[0].to.z;
            for m in &ps.moves[1..] {
                if m.rapid {
                    assert!(
                        m.to.z > -5.0 + 1e-9 || m.to.z >= z,
                        "no rapid into uncut material"
                    );
                } else {
                    // Depth fed into material (the part below the stock top).
                    assert!(
                        z.min(0.0) - m.to.z <= 5.0 / 3.0 + 0.5 + 1e-9,
                        "peck too deep: {z} -> {}",
                        m.to.z
                    );
                    assert!(m.to.z < z, "feeds only go down");
                }
                z = m.to.z;
            }
        }
    }

    /// CAMCarve/routing#72: the retract gap sets how far the short retract lifts and how far
    /// above the last peck the tool comes back down quickly; a gap that is not above 0 or past
    /// the most is refused; the dwell after every peck rides on the result.
    #[test]
    fn the_retract_gap_sets_the_chip_break_and_the_re_entry() {
        let p = DrillSpec {
            depth: 4.0,
            peck: 1.0,
            full_retract: false,
            retract_gap: 0.25,
            dwell_s: 0.5,
            dwell_each_peck: true,
            min_diameter: 4.0,
            max_diameter: 6.0,
            ..DrillSpec::default()
        };
        let op = drill(&circles_sketch(), &p).unwrap();
        assert!(op.dwell_each_peck && op.dwell_s == 0.5);
        let zs: Vec<(bool, f64)> = op.passes[0]
            .moves
            .iter()
            .map(|m| (m.rapid, m.to.z))
            .collect();
        // After the first peck to -1: lift to -0.75, back down to -0.75, feed to -2, …
        let expected = [
            (true, 1.0),
            (false, -1.0),
            (true, -0.75),
            (true, -0.75),
            (false, -2.0),
            (true, -1.75),
            (true, -1.75),
            (false, -3.0),
            (true, -2.75),
            (true, -2.75),
            (false, -4.0),
        ];
        assert_eq!(zs.len(), expected.len(), "{zs:?}");
        for ((r, z), (er, ez)) in zs.iter().zip(expected) {
            assert!(*r == er && (z - ez).abs() < 1e-9, "{zs:?}");
        }
        // A gap larger than a peck never lifts above the full retract's clearance.
        let tall = drill(
            &circles_sketch(),
            &DrillSpec {
                retract_gap: 5.0,
                ..p.clone()
            },
        )
        .unwrap();
        assert!(tall.passes[0]
            .moves
            .iter()
            .all(|m| m.to.z <= DRILL_CLEARANCE + 1e-9));
        for gap in [0.0, -1.0, MAX_RETRACT_GAP + 0.1, f64::NAN, f64::INFINITY] {
            assert_eq!(
                drill(
                    &circles_sketch(),
                    &DrillSpec {
                        retract_gap: gap,
                        ..p.clone()
                    }
                )
                .err(),
                Some(DrillError::RetractGapInvalid),
                "{gap}"
            );
        }
        // Upstream's own: the default gap is 0.5, and nothing dwells after each peck.
        let d = DrillSpec::default();
        assert!(d.retract_gap == 0.5 && !d.dwell_each_peck);
    }

    #[test]
    fn drilling_filters_by_diameter_and_chip_breaks() {
        // Ported from Carvepath's `drilling_filters_by_diameter_and_chip_breaks`.
        let p = DrillSpec {
            depth: 4.0,
            peck: 1.0,
            full_retract: false,
            min_diameter: 4.0,
            max_diameter: 6.0,
            ..DrillSpec::default()
        };
        let op = drill(&circles_sketch(), &p).unwrap();
        assert_eq!(op.passes.len(), 1, "only the 5 mm circle");
        let ups: Vec<f64> = op.passes[0]
            .moves
            .iter()
            .filter(|m| m.rapid)
            .map(|m| m.to.z)
            .collect();
        // Chip-break retracts lift 0.5 mm, staying in the hole.
        assert!(ups[1..].iter().all(|&z| z <= 0.0), "{ups:?}");
    }

    #[test]
    fn drilling_carries_its_dwell_time() {
        // The maths side of Carvepath's `drilling_dwell_is_written`: the dwell rides on the
        // result for the writer's G4 line (P2.3) and the time estimate (P1.7); the line itself
        // is the writer's.
        let p = DrillSpec {
            depth: 3.0,
            peck: 0.0,
            dwell_s: 0.5,
            ..DrillSpec::default()
        };
        let op = drill(&circles_sketch(), &p).unwrap();
        assert_eq!(op.passes.len(), 3, "one pass per hole");
        assert_eq!(op.dwell_s, 0.5);
    }

    #[test]
    fn drilling_refuses_bad_parameters_with_upstreams_messages() {
        // The refusals Carvepath never tested, its messages verbatim; the non-finite rows are
        // the review's finding (`+∞` passed the comparisons and reached the moves, or drilled
        // nothing).
        let circles = circles_sketch();
        for p in [
            DrillSpec {
                depth: 0.0,
                ..DrillSpec::default()
            },
            DrillSpec {
                depth: f64::NAN,
                ..DrillSpec::default()
            },
            DrillSpec {
                depth: f64::INFINITY,
                peck: 0.0,
                ..DrillSpec::default()
            },
            DrillSpec {
                depth: f64::INFINITY,
                ..DrillSpec::default()
            },
            DrillSpec {
                peck: -1.0,
                ..DrillSpec::default()
            },
            DrillSpec {
                peck: f64::INFINITY,
                ..DrillSpec::default()
            },
            DrillSpec {
                dwell_s: -0.5,
                ..DrillSpec::default()
            },
            DrillSpec {
                dwell_s: f64::INFINITY,
                ..DrillSpec::default()
            },
            DrillSpec {
                dwell_s: f64::NAN,
                ..DrillSpec::default()
            },
        ] {
            assert_eq!(
                drill(&circles, &p).unwrap_err().to_string(),
                "drilling: depth must be positive, peck and dwell not negative"
            );
        }
        let p = DrillSpec {
            tool: ToolSpec {
                plunge_feed: 0.0,
                ..DrillSpec::default().tool
            },
            ..DrillSpec::default()
        };
        assert_eq!(
            drill(&circles, &p).unwrap_err().to_string(),
            "drilling: plunge feed must be positive"
        );
        let p = DrillSpec {
            min_diameter: 100.0,
            ..DrillSpec::default()
        };
        assert_eq!(
            drill(&circles, &p).unwrap_err().to_string(),
            "drilling: no circles to drill (check the diameter limits)"
        );
        assert_eq!(
            drill(&[], &DrillSpec::default()).unwrap_err().to_string(),
            "drilling: no circles to drill (check the diameter limits)"
        );
    }
}
