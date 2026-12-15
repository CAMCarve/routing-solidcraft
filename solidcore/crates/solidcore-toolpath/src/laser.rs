//! Laser cutting: the laser profile operation — cut round the regions with a laser, on the line
//! or outside or inside offset by half the kerf, inner loops (holes, and parts inside them) cut
//! before the loops round them, and the holding tabs becoming bridges where the laser is off.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/laser.rs` (`PassOrder`, `LaserParams`,
//! `depth_of`, `outside_bridges`, `profile`), Apache-2.0.
//!
//! | Rust              | Upstream              |
//! |-------------------|-----------------------|
//! | [`PassOrder`]     | `PassOrder`           |
//! | [`LaserSpec`]     | `LaserParams`         |
//! | [`laser_profile`] | `profile`             |
//!
//! Deviations: upstream's `LaserParams` carries the feature crate's whole `Tool`; the spec here
//! carries what the maths reads — [`ToolSpec`] (the kerf is its diameter) and the passes
//! (upstream's `Tool::laser_passes`, the feature crate's). Upstream's tool-kind check ("the tool
//! must be a laser") is the feature crate's: a [`ToolSpec`] carries no kind (P2.1). The result is
//! a [`Toolpath`] — upstream's `Operation` without the name, tool and dwell, which are the
//! feature crate's (P2), as for [`profile`](super::profile::profile). The geometry is the
//! profile's: the same offsets (by half the kerf), loop direction and tab placement, the tabs
//! becoming bridges where the laser is off; upstream's validation order and the warning strings
//! are upstream's, and the two checks upstream had none of (the finite allowance, the positive
//! step — the same two [`ProfileSpec::validate`] gained, for the same reason) are here.
//!
//! Experimental: not yet tried on a real laser.

use cad_geom::ring::Ring;
use cad_values::{Vec2, Vec3};

use super::offset::{side_loops, Side, ToolError, ToolSpec};
use super::profile::{orient, Direction};
use super::ramp::ramp_closed;
use super::region::Region;
use super::tabs::{apply_tabs, ring_length, tab_centres, tab_intervals};
use super::{Pass, Toolpath};

/// The order passes go in when a shape is cut more than once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PassOrder {
    /// Each pass round every shape, then the next: shapes cool between passes.
    #[default]
    EachPass,
    /// Every pass on one shape, then the next shape.
    EachShape,
}

/// The laser profile operation's parameters: upstream's `LaserParams` with the tool reduced to
/// what the maths reads ([`ToolSpec`], the kerf its diameter) and the passes beside it. The
/// defaults are upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct LaserSpec {
    /// The tool the cut reads off (the kerf is its diameter).
    pub tool: ToolSpec,
    /// How many times round each shape (upstream's `Tool::passes`, 0 reading as 1).
    pub passes: u32,
    /// Which side of the region the cut is on.
    pub side: Side,
    /// Material left on the part, mm (negative cuts into it).
    pub allowance: f64,
    /// The order passes go in.
    pub order: PassOrder,
    /// Bridges per closed shape (0: none), when `bridge_spacing` is 0.
    pub bridges: usize,
    /// One bridge every this far along each shape, mm (0: `bridges` per shape instead).
    pub bridge_spacing: f64,
    /// Uncut length of each bridge, mm.
    pub bridge_length: f64,
    /// Move bridges onto straight stretches, off corners and curves.
    pub bridge_avoid_corners: bool,
    /// The offset's flattening step, mm.
    pub step: f64,
}

impl Default for LaserSpec {
    /// Upstream's `LaserParams::default()`.
    fn default() -> Self {
        LaserSpec {
            tool: ToolSpec::default(),
            passes: 2,
            side: Side::Outside,
            allowance: 0.0,
            order: PassOrder::EachPass,
            bridges: 0,
            bridge_spacing: 0.0,
            bridge_length: 0.5,
            bridge_avoid_corners: true,
            step: 0.15,
        }
    }
}

/// Why [`laser_profile`] refused its parameters. Each variant's message is upstream's, verbatim,
/// except the two refusals Carvepath had none of (the allowance and the step, as
/// [`ProfileSpec::validate`](super::profile::ProfileSpec::validate) gained them).
#[derive(Debug, Clone, PartialEq)]
pub enum LaserError {
    /// The tool failed [`ToolSpec::validate`]; the message is the tool's own, already prefixed
    /// with the operation's name.
    Tool(ToolError),
    /// The bridge spacing is negative.
    BridgeSpacingNegative,
    /// Bridges were asked for, but their length is not positive.
    BridgesNeedLength,
    /// The allowance is not a finite number.
    AllowanceNotFinite,
    /// The offset's flattening step is not positive and finite.
    StepNotPositive,
    /// Nothing to cut: every shape came out smaller than the kerf.
    NothingToCut,
}

impl std::fmt::Display for LaserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LaserError::Tool(e) => write!(f, "{e}"),
            LaserError::BridgeSpacingNegative => {
                f.write_str("laser profile: the bridge spacing can't be negative")
            }
            LaserError::BridgesNeedLength => f.write_str("laser profile: bridges need a length"),
            LaserError::AllowanceNotFinite => {
                f.write_str("laser profile: the allowance must be finite")
            }
            LaserError::StepNotPositive => {
                f.write_str("laser profile: the step must be positive and finite")
            }
            LaserError::NothingToCut => {
                f.write_str("laser profile: nothing to cut (the shapes are smaller than the kerf)")
            }
        }
    }
}

impl std::error::Error for LaserError {}

impl LaserSpec {
    /// The spec's checks, apart from the operation (P4.3): a command validates before it saves,
    /// the operation validates again on every call. Upstream's checks, in upstream's order; the
    /// negated comparisons are upstream's, because `!(x > tol)` refuses NaN too (`x <= tol` would
    /// not), as in [`ProfileSpec::validate`](super::profile::ProfileSpec::validate).
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), LaserError> {
        self.tool
            .validate("laser profile")
            .map_err(LaserError::Tool)?;
        if !(self.bridge_spacing >= 0.0) {
            return Err(LaserError::BridgeSpacingNegative);
        }
        let bridges_on = self.bridges > 0 || self.bridge_spacing > 0.0;
        if bridges_on && !(self.bridge_length > 0.0) {
            return Err(LaserError::BridgesNeedLength);
        }
        // The two checks upstream had none of, as the profile spec's (the re-review's reason): a
        // non-finite distance has no offset, and a step of 0 or less leaves every offset arc a
        // single chord inside it, so the cut goes into the part at every corner.
        if !self.allowance.is_finite() {
            return Err(LaserError::AllowanceNotFinite);
        }
        if !(self.step > 0.0 && self.step.is_finite()) {
            return Err(LaserError::StepNotPositive);
        }
        Ok(())
    }
}

/// How deep a loop sits: the number of other loops around it.
fn depth_of(l: &Ring<Vec2>, loops: &[Ring<Vec2>]) -> usize {
    let Some(&p) = l.first() else { return 0 };
    loops
        .iter()
        .filter(|o| !std::ptr::eq(*o, l) && o.len() > 2 && o.contains(p))
        .count()
}

/// The pieces of a closed ring outside the bridges (arc-length intervals from its first point).
fn outside_bridges(ring: &[Vec2], intervals: &[(f64, f64)]) -> Vec<Vec<Vec3>> {
    // A flat ring (angle 0) always closes: the refusal `ramp_closed` can give is a ramp's, for a
    // depth it must reach, not this one's.
    let Some(closed) = ramp_closed(ring, 0.0, 0.0, 0.0) else {
        return vec![Vec::new()];
    };
    if intervals.is_empty() {
        return vec![closed];
    }
    // Profile's tabs, lifted to Z 1 over each bridge: what stays at Z 0 is cut. (A laser never
    // lifts; the Z only marks the bridges for the split below, and the writer drops Z whole.)
    let lifted = apply_tabs(&closed, ring_length(ring), intervals, 1.0);
    let mut pieces: Vec<Vec<Vec3>> = Vec::new();
    let mut cur: Vec<Vec3> = Vec::new();
    for (a, b) in lifted.iter().zip(lifted.iter().skip(1)) {
        let on = a.z.abs() < 1e-9 && b.z.abs() < 1e-9;
        if on {
            if cur.is_empty() {
                cur.push(*a);
            }
            cur.push(*b);
        } else if cur.len() > 1 {
            pieces.push(std::mem::take(&mut cur));
        } else {
            cur.clear();
        }
    }
    if cur.len() > 1 {
        pieces.push(cur);
    }
    // A piece running over the ring's start continues the first one: join them.
    if pieces.len() > 1 {
        let meets = pieces
            .last()
            .zip(pieces.first())
            .and_then(|(last, first)| last.last().zip(first.first()))
            .is_some_and(|(a, b)| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
        if meets {
            if let Some(mut tail) = pieces.pop() {
                if let Some(first) = pieces.first_mut() {
                    tail.extend(first.iter().copied().skip(1));
                    *first = tail;
                } else {
                    pieces.push(tail);
                }
            }
        }
    }
    pieces
}

/// Cut round the regions with a laser: on the line, or outside or inside offset by half the kerf.
/// Inner loops (holes, and parts inside them) are cut before the loops round them, so a part never
/// comes loose before its holes are cut.
pub fn laser_profile(regions: &[Region], p: &LaserSpec) -> Result<Toolpath, LaserError> {
    p.validate()?;
    let d = if p.side == Side::On {
        0.0
    } else {
        p.tool.radius() + p.allowance
    };
    // Every loop, oriented (the cut direction matters little to a laser; the same rule as
    // Profile's keeps drawings alike).
    let mut loops: Vec<Ring<Vec2>> = Vec::new();
    for region in regions {
        for (ring, material_inside) in side_loops(region, p.side, d, p.step) {
            if ring.len() > 2 {
                loops.push(Ring::new(orient(
                    ring.to_vec(),
                    material_inside,
                    Direction::Climb,
                )));
            }
        }
    }
    if loops.is_empty() {
        return Err(LaserError::NothingToCut);
    }
    // Inner loops first; otherwise in the order found: a stable sort on depth descending keeps the
    // found order among equal depths.
    let depths: Vec<usize> = loops.iter().map(|l| depth_of(l, &loops)).collect();
    let mut ranked: Vec<(std::cmp::Reverse<usize>, Ring<Vec2>)> = loops
        .into_iter()
        .zip(depths)
        .map(|(l, d)| (std::cmp::Reverse(d), l))
        .collect();
    ranked.sort_by_key(|(d, _)| *d);

    // A bridge spans its length plus the kerf.
    let bridges_on = p.bridges > 0 || p.bridge_spacing > 0.0;
    let span = p.bridge_length + p.tool.diameter;
    let wanted = |perimeter: f64| {
        if p.bridge_spacing > 0.0 {
            ((perimeter / p.bridge_spacing).round() as usize).max(1)
        } else {
            p.bridges
        }
    };
    let mut bare = 0;
    let shapes: Vec<Vec<Vec<Vec3>>> = ranked
        .iter()
        .map(|(_, ring)| {
            let perimeter = ring_length(ring);
            let n = if bridges_on {
                wanted(perimeter).min((perimeter / (2.0 * span)).floor() as usize)
            } else {
                0
            };
            if bridges_on && n == 0 {
                bare += 1;
            }
            let centres = tab_centres(ring, n, span, p.bridge_avoid_corners);
            let intervals = tab_intervals(ring, &centres, 1e-6, span);
            outside_bridges(ring, &intervals)
        })
        .collect();

    let n = p.passes.max(1) as usize;
    let mut passes = Vec::new();
    match p.order {
        PassOrder::EachPass => {
            for _ in 0..n {
                for pieces in &shapes {
                    passes.extend(pieces.iter().map(|pc| Pass::cut(pc.iter().copied())));
                }
            }
        }
        PassOrder::EachShape => {
            for pieces in &shapes {
                for _ in 0..n {
                    passes.extend(pieces.iter().map(|pc| Pass::cut(pc.iter().copied())));
                }
            }
        }
    }
    let mut warnings = Vec::new();
    if bare > 0 {
        let what = if bare == 1 {
            "1 shape is".to_string()
        } else {
            format!("{bare} shapes are")
        };
        warnings.push(format!("{what} too short for a bridge and will cut free"));
    }
    Ok(Toolpath {
        passes,
        dwell_s: 0.0,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use cad_geom::ring::Ring;
    use cad_values::Vec2;

    use super::{laser_profile, LaserError, LaserSpec, PassOrder, Side, ToolSpec};
    use crate::region::Region;

    fn square(x: f64, y: f64, w: f64) -> Ring<Vec2> {
        let v = |x, y| Vec2::new(x, y);
        Ring::new(vec![v(x, y), v(x + w, y), v(x + w, y + w), v(x, y + w)])
    }

    fn params(passes: u32) -> LaserSpec {
        LaserSpec {
            tool: ToolSpec {
                diameter: 0.2,
                feed: 600.0,
                stepover_width: 0.08,
                ..ToolSpec::default()
            },
            passes,
            ..LaserSpec::default()
        }
    }

    fn bbox(o: &crate::Toolpath) -> (f64, f64, f64, f64) {
        let pts = o.passes.iter().flat_map(|p| p.moves.iter().map(|m| m.to));
        pts.fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, p| {
            (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y))
        })
    }

    #[test]
    fn outside_is_offset_by_half_the_kerf_and_stays_at_z0() {
        let r = Region {
            outer: square(0.0, 0.0, 20.0),
            holes: vec![],
        };
        let o = laser_profile(&[r], &params(1)).unwrap();
        let (x0, y0, x1, y1) = bbox(&o);
        assert!(
            (x0 + 0.1).abs() < 1e-3
                && (y0 + 0.1).abs() < 1e-3
                && (x1 - 20.1).abs() < 1e-3
                && (y1 - 20.1).abs() < 1e-3,
            "{x0} {y0} {x1} {y1}"
        );
        assert!(o
            .passes
            .iter()
            .flat_map(|p| &p.moves)
            .all(|m| m.to.z == 0.0));
    }

    #[test]
    fn holes_are_cut_before_their_outline_and_passes_repeat() {
        let r = Region {
            outer: square(0.0, 0.0, 40.0),
            holes: vec![square(10.0, 10.0, 10.0)],
        };
        let o = laser_profile(&[r], &params(3)).unwrap();
        // Two loops, three passes each.
        assert_eq!(o.passes.len(), 6);
        // Each pass: the hole (inside 10..20) first, then the outline.
        for (k, pass) in o.passes.iter().enumerate() {
            let x = pass.moves[0].to.x;
            let inner = x > 5.0 && x < 25.0;
            assert_eq!(inner, k % 2 == 0, "pass {k} starts at x {x}");
        }
        let by_shape = laser_profile(
            &[Region {
                outer: square(0.0, 0.0, 40.0),
                holes: vec![square(10.0, 10.0, 10.0)],
            }],
            &LaserSpec {
                order: PassOrder::EachShape,
                ..params(3)
            },
        )
        .unwrap();
        let inner: Vec<bool> = by_shape
            .passes
            .iter()
            .map(|p| p.moves[0].to.x > 5.0 && p.moves[0].to.x < 25.0)
            .collect();
        assert_eq!(inner, vec![true, true, true, false, false, false]);
    }

    #[test]
    fn bridges_leave_gaps_of_their_length() {
        let r = Region {
            outer: square(0.0, 0.0, 40.0),
            holes: vec![],
        };
        let p = LaserSpec {
            bridges: 4,
            bridge_length: 2.0,
            side: Side::On,
            ..params(1)
        };
        let o = laser_profile(&[r], &p).unwrap();
        assert_eq!(o.passes.len(), 4, "four bridges split the loop in four");
        let cut: f64 = o.cut_length();
        // 160 mm round, less four bridges of 2 mm plus the kerf.
        assert!((cut - (160.0 - 4.0 * 2.2)).abs() < 0.05, "{cut}");
    }

    #[test]
    fn a_shape_smaller_than_the_kerf_is_refused() {
        // Upstream's `a_router_tool_is_refused` guards the tool kind, which lives with the
        // feature crate's tool (P2.1); what is left here is the operation's own refusal: an
        // inside cut's shape eroded away by the kerf leaves nothing to cut.
        let r = Region {
            outer: square(0.0, 0.0, 0.05),
            holes: vec![],
        };
        let p = LaserSpec {
            side: Side::Inside,
            ..params(1)
        };
        let e = laser_profile(&[r], &p).unwrap_err();
        assert_eq!(e, LaserError::NothingToCut);
    }
}
