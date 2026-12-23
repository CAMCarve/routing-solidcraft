//! Thread milling: helical passes round each circle, climb milling. A right-hand helix turns
//! counter-clockwise as it rises, so internal threads climb from the bottom up and external ones
//! from the top down. Radial passes step out (internal) or in (external) to full thread depth.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`ThreadParams`, `thread_mill`).
//!
//! | Rust             | Upstream         |
//! |------------------|------------------|
//! | [`ThreadSpec`]   | `ThreadParams`   |
//! | [`thread_mill`]  | `thread_mill`    |
//! | [`ThreadError`]  | the `Error`      |
//!
//! Deviations: the result is this crate's [`Toolpath`](crate::Toolpath) (passes, dwell,
//! warnings); upstream's `Operation` also carries the name and the tool (the feature crate's,
//! P2). Upstream's `[f64; 2]`/`[f64; 3]` points are [`Vec2`]/[`Vec3`]s. Upstream's `thread_mill`
//! checked no tool (it never called `validate`), and neither does this: the checks are its own,
//! whose messages are upstream's (in [`ThreadError`]'s `Display`, the too-big one's numbers
//! included), except the two the crate adds: the pitch, length and tool-diameter checks also
//! carry `is_finite`, and the thread depth and major diameter are refused when they are not
//! finite (the review's finding: `+∞` passed and made every move non-finite; 0 still means the
//! default). The helix's sample count is capped ([`MAX_HELIX_SEGS`]): a thread past the cap is
//! refused instead of coarsened (the review's finding: upstream drew 72 segments per turn at any
//! length, and capping the count spread the helix out — 0.031 mm of chord sag at 2 000 turns;
//! upstream's own count saturated to `usize::MAX` moves on an infinite turn count). The
//! radii, the 0.6134 pitch fraction, the 72 samples per turn, the approach moves and the climb
//! directions are upstream's otherwise; the approach heights use
//! [`DRILL_CLEARANCE`](crate::drill::DRILL_CLEARANCE), as upstream's shared it.

use cad_geom::det;
use cad_values::{Vec2, Vec3};

use super::drill::DRILL_CLEARANCE;
use super::offset::ToolSpec;
use super::profile::Direction;
use super::{Move, Pass, Toolpath};

/// Helix samples per pass, the cap at which [`thread_mill`] refuses instead of coarsening:
/// past it the helix would spread below upstream's 72 samples per turn (the review's finding),
/// and upstream's own count saturated to `usize::MAX` moves on an infinite turn count
/// (curve.rs's `MAX_CHORDS`, the same shape of guard).
const MAX_HELIX_SEGS: usize = 1 << 16;

/// The thread milling operation's parameters: upstream's `ThreadParams`. The defaults are
/// upstream's.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadSpec {
    /// A single-form thread mill: its cutting diameter.
    pub tool: ToolSpec,
    /// Thread pitch, mm.
    pub pitch: f64,
    /// Length of thread down from the top, mm.
    pub length: f64,
    /// Internal (a threaded hole; the circle is the hole) or external (a threaded boss; the
    /// circle is the boss).
    pub internal: bool,
    /// Right-hand or left-hand thread.
    pub right_hand: bool,
    /// Major diameter, mm (0: the circle's diameter).
    pub major_diameter: f64,
    /// Radial thread depth, mm (0: 0.6134 × pitch, ISO metric).
    pub thread_depth: f64,
    /// Radial passes to reach full thread depth.
    pub radial_passes: usize,
    /// Only circles with a diameter in this range, mm (0: no limit).
    pub min_diameter: f64,
    /// Only circles with a diameter in this range, mm (0: no limit).
    pub max_diameter: f64,
    /// How much looser the thread is cut, radially, mm (CAMCarve/routing#78): a hole's thread
    /// that much further out, a boss's that much further in. 0: the thread as drawn.
    pub fit_allowance: f64,
    /// Climb milling (upstream's, the default) or conventional: the helix's travel reversed, the
    /// thread's hand kept (#78).
    pub direction: Direction,
    /// How many thread points the tool has, one pitch apart (#78): each band of that many pitches
    /// is cut in one turn. 1: a single-form tool, one helix the thread's length.
    pub tool_points: usize,
    /// A hole's thread only: bore the hole out to the thread's minor diameter first, in helical
    /// turns of the tool's pass depth (#78).
    pub clear_first: bool,
}

/// The most thread points a tool may have ([`ThreadSpec::tool_points`]).
pub const MAX_TOOL_POINTS: usize = 100;

impl Default for ThreadSpec {
    fn default() -> Self {
        ThreadSpec {
            tool: ToolSpec {
                diameter: 4.0,
                feed: 300.0,
                plunge_feed: 200.0,
                ..ToolSpec::default()
            },
            pitch: 1.0,
            length: 8.0,
            internal: true,
            right_hand: true,
            major_diameter: 0.0,
            thread_depth: 0.0,
            radial_passes: 2,
            min_diameter: 0.0,
            max_diameter: 0.0,
            fit_allowance: 0.0,
            direction: Direction::Climb,
            tool_points: 1,
            clear_first: false,
        }
    }
}

/// Why [`thread_mill`] refused its parameters or found nothing to thread. Each message is
/// upstream's, verbatim, except the two the crate adds: `ThreadDepthOrMajorDiameterNotFinite`
/// and `ThreadTooLong` (the review's findings); [`ThreadError::ToolTooBig`]'s numbers are the
/// tool's and the thread's. No `Eq`: its too-big variant carries f64s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ThreadError {
    /// The pitch, length, tool diameter or radial passes are not positive.
    BadParams,
    /// The feeds are not positive.
    FeedsNotPositive,
    /// No circle passed the diameter limits.
    NoCircles,
    /// The thread mill is too big for the thread it should cut.
    ToolTooBig {
        /// The tool's cutting diameter, mm.
        tool_diameter: f64,
        /// The thread's major diameter, mm.
        thread_diameter: f64,
    },
    /// The thread mill goes down the middle of the hole before it cuts, and is wider than the hole
    /// is there: the thread's minor diameter (CAMCarve/routing#114).
    ToolWiderThanHole {
        /// The tool's cutting diameter, mm.
        tool_diameter: f64,
        /// The thread's minor diameter, mm.
        hole_diameter: f64,
    },
    /// The thread depth or the major diameter is not a finite number (the review's finding:
    /// `+∞` passed and made every move non-finite; 0 still means the default).
    ThreadDepthOrMajorDiameterNotFinite,
    /// The thread is too long for the helix's segment cap: at 72 samples per turn, past the
    /// cap the helix would be coarsened below upstream's resolution (the review's finding).
    ThreadTooLong,
    /// The fit allowance is negative or not finite (#78).
    AllowanceInvalid,
    /// The tool's thread points are not 1 to [`MAX_TOOL_POINTS`] (#78).
    ToolPointsInvalid,
    /// Clearing first was asked of a boss's thread, which has no hole to clear (#78).
    ClearNotInternal,
    /// The tool is too wide to bore the hole to the thread's minor diameter, or its pass depth is
    /// not positive and finite (#78).
    ClearImpossible,
}

impl std::fmt::Display for ThreadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ThreadError::BadParams => f.write_str(
                "thread milling: pitch, length, tool diameter and radial passes must be positive",
            ),
            ThreadError::FeedsNotPositive => f.write_str("thread milling: feeds must be positive"),
            ThreadError::NoCircles => {
                f.write_str("thread milling: no circles to thread (check the diameter limits)")
            }
            ThreadError::ToolTooBig {
                tool_diameter,
                thread_diameter,
            } => write!(
                f,
                "thread milling: a {tool_diameter:.2} mm thread mill is too big for a \
                 {thread_diameter:.2} mm thread"
            ),
            ThreadError::ToolWiderThanHole {
                tool_diameter,
                hole_diameter,
            } => write!(
                f,
                "thread milling: a {tool_diameter:.2} mm thread mill does not go down the \
                 {hole_diameter:.2} mm hole the thread is cut in: use a smaller one"
            ),
            ThreadError::ThreadDepthOrMajorDiameterNotFinite => {
                f.write_str("thread milling: the thread depth and major diameter must be finite")
            }
            ThreadError::AllowanceInvalid => {
                f.write_str("thread milling: the fit allowance must be a finite number, 0 or more")
            }
            ThreadError::ToolPointsInvalid => write!(
                f,
                "thread milling: the tool's thread points must be 1 to {MAX_TOOL_POINTS}"
            ),
            ThreadError::ClearNotInternal => f.write_str(
                "thread milling: only a threaded hole can be cleared first; a boss has no hole",
            ),
            ThreadError::ClearImpossible => f.write_str(
                "thread milling: to clear the hole first the thread mill must be narrower than the thread's minor diameter and have a pass depth",
            ),
            ThreadError::ThreadTooLong => f.write_str(
                "thread milling: the thread is too long to cut at full helix resolution",
            ),
        }
    }
}

impl std::error::Error for ThreadError {}

impl ThreadSpec {
    /// The spec's checks, apart from the operation (P4.3): a command validates before it saves,
    /// the operation validates again on every call. Upstream's checks, in upstream's order; the
    /// negated comparisons are upstream's, because `!(x > tol)` refuses NaN too (`x <= tol` would
    /// not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), ThreadError> {
        // The finiteness checks are the crate's addition (the review's finding: `+∞` passed and
        // made every move non-finite).
        if !(self.pitch > 0.0
            && self.pitch.is_finite()
            && self.length > 0.0
            && self.length.is_finite()
            && self.tool.diameter > 0.0
            && self.tool.diameter.is_finite()
            && self.radial_passes >= 1)
        {
            return Err(ThreadError::BadParams);
        }
        if !(self.tool.feed > 0.0 && self.tool.plunge_feed > 0.0) {
            return Err(ThreadError::FeedsNotPositive);
        }
        // 0 still means the default (0.6134 × pitch; the circle's radius), and a finite negative
        // falls to the default as upstream's did.
        if !(self.thread_depth.is_finite() && self.major_diameter.is_finite()) {
            return Err(ThreadError::ThreadDepthOrMajorDiameterNotFinite);
        }
        if !(self.fit_allowance >= 0.0 && self.fit_allowance.is_finite()) {
            return Err(ThreadError::AllowanceInvalid);
        }
        if !(1..=MAX_TOOL_POINTS).contains(&self.tool_points) {
            return Err(ThreadError::ToolPointsInvalid);
        }
        if self.clear_first && !self.internal {
            return Err(ThreadError::ClearNotInternal);
        }
        if self.clear_first && !(self.tool.pass_depth > 0.0 && self.tool.pass_depth.is_finite()) {
            return Err(ThreadError::ClearImpossible);
        }
        Ok(())
    }
}

/// Mill a thread in every circle: one helical pass per radial pass, climbing (or conventional);
/// with a multi-point tool, one turn per band of its points; a hole bored out first when asked.
pub fn thread_mill(circles: &[(Vec2, f64)], p: &ThreadSpec) -> Result<Toolpath, ThreadError> {
    p.validate()?;
    let r_tool = p.tool.radius();
    let depth = if p.thread_depth > 0.0 {
        p.thread_depth
    } else {
        0.6134 * p.pitch
    };
    let picked: Vec<(Vec2, f64)> = circles
        .iter()
        .copied()
        .filter(|(_, r)| {
            let d = r * 2.0;
            (p.min_diameter <= 0.0 || d >= p.min_diameter - 1e-9)
                && (p.max_diameter <= 0.0 || d <= p.max_diameter + 1e-9)
        })
        .collect();
    if picked.is_empty() {
        return Err(ThreadError::NoCircles);
    }
    let turns = p.length / p.pitch;
    // The review's finding: capping the segments instead of refusing would coarsen the helix
    // below upstream's 72 samples per turn, so a thread past the cap is refused.
    if turns * 72.0 > MAX_HELIX_SEGS as f64 {
        return Err(ThreadError::ThreadTooLong);
    }
    // Rising helix turns CCW for a right-hand thread.
    let ccw_rising = p.right_hand;
    // Climb milling (CW spindle): internal bottom-up, external top-down; conventional the other
    // way (#78), the hand kept, since the turning sense follows the rise.
    let climb = p.direction == Direction::Climb;
    let rising = p.internal == climb;
    let dir = if ccw_rising == rising { 1.0 } else { -1.0 };
    // Along the helix's travel: `t` mm from where it starts (the bottom rising, the top falling),
    // the height and the angle there. One angle for every pass and band keeps them in phase.
    let z_of = |t: f64| if rising { -p.length + t } else { -t };
    let a_of = |t: f64| dir * std::f64::consts::TAU * t / p.pitch;
    // The stretches of `t` each helix covers, and its segment count: a single-form tool's one
    // helix the thread's length; a multi-point tool's one turn per band (#78), its lowest point
    // never below the thread's length.
    let n = p.tool_points;
    let stretches: Vec<(f64, f64, usize)> = if n == 1 {
        vec![(0.0, p.length, (turns * 72.0).ceil().max(8.0) as usize)]
    } else {
        let band = n as f64 * p.pitch;
        let bands = (turns / n as f64).ceil().max(1.0) as usize;
        (0..bands)
            .map(|b| {
                let t0 = if rising {
                    b as f64 * band
                } else {
                    // Falling, the tip leads: its first turn puts the top point at the top.
                    ((n - 1) as f64 * p.pitch + b as f64 * band)
                        .min(p.length - p.pitch)
                        .max(0.0)
                };
                (t0, t0 + p.pitch, 72)
            })
            .collect()
    };
    let mut passes = Vec::new();
    for (c, r) in picked {
        let drawn_r = if p.major_diameter > 0.0 {
            p.major_diameter / 2.0
        } else {
            r
        };
        // The fit allowance moves the thread's full depth out of a hole, into a boss (#78).
        let major_r = if p.internal {
            drawn_r + p.fit_allowance
        } else {
            drawn_r - p.fit_allowance
        };
        // Tool-centre radius at full depth, and where the first pass starts.
        let (final_rc, first_rc) = if p.internal {
            (major_r - r_tool, major_r - depth - r_tool)
        } else {
            (major_r - depth + r_tool, major_r + r_tool)
        };
        if p.internal && final_rc <= 0.0 {
            return Err(ThreadError::ToolTooBig {
                tool_diameter: p.tool.diameter,
                thread_diameter: major_r * 2.0,
            });
        }
        let at = |a: f64, rad: f64, z: f64| {
            Vec3::new(c.x + rad * det::cos(a), c.y + rad * det::sin(a), z)
        };
        if p.clear_first {
            passes.push(bore(c, first_rc, p)?);
        }
        let minor_r = drawn_r - depth;
        if p.internal && r_tool > minor_r + 1e-9 {
            return Err(ThreadError::ToolWiderThanHole {
                tool_diameter: p.tool.diameter,
                hole_diameter: (minor_r * 2.0).max(0.0),
            });
        }
        let out = major_r + r_tool + 1.0;
        for k in 1..=p.radial_passes {
            let rc = first_rc + (final_rc - first_rc) * k as f64 / p.radial_passes as f64;
            for &(t0, t1, segs) in &stretches {
                let (z0, z1, a0) = (z_of(t0), z_of(t1), a_of(t0));
                let mut moves = Vec::new();
                if p.internal {
                    // Down the middle of the hole, out to the helix, round, back to the middle.
                    moves.push(Move {
                        to: Vec3::new(c.x, c.y, DRILL_CLEARANCE),
                        rapid: true,
                    });
                    moves.push(Move {
                        to: Vec3::new(c.x, c.y, z0),
                        rapid: false,
                    });
                    moves.push(Move {
                        to: at(a0, rc, z0),
                        rapid: false,
                    });
                } else {
                    // Down beside the boss, clear of it, then in to the helix.
                    moves.push(Move {
                        to: at(a0, out, DRILL_CLEARANCE),
                        rapid: true,
                    });
                    moves.push(Move {
                        to: at(a0, out, z0),
                        rapid: false,
                    });
                    moves.push(Move {
                        to: at(a0, rc, z0),
                        rapid: false,
                    });
                }
                for i in 1..=segs {
                    let t = t0 + (t1 - t0) * i as f64 / segs as f64;
                    moves.push(Move {
                        to: at(a_of(t), rc, z_of(t)),
                        rapid: false,
                    });
                }
                if p.internal {
                    moves.push(Move {
                        to: Vec3::new(c.x, c.y, z1),
                        rapid: false,
                    });
                } else {
                    moves.push(Move {
                        to: at(a_of(t1), out, z1),
                        rapid: false,
                    });
                }
                passes.push(Pass { moves });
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

/// Bores a hole out to the thread's minor diameter before it is threaded (#78): the tool centre
/// `rc` from the hole's centre `c`, down in helical turns of the tool's pass depth to the
/// thread's length, a full circle there to flatten the bottom, then back to the middle. Climbing
/// turns counter-clockwise inside a hole; conventional, clockwise.
fn bore(c: Vec2, rc: f64, p: &ThreadSpec) -> Result<Pass, ThreadError> {
    if rc <= 1e-6 || !rc.is_finite() {
        return Err(ThreadError::ClearImpossible);
    }
    let turns = p.length / p.tool.pass_depth;
    if (turns + 1.0) * 72.0 > MAX_HELIX_SEGS as f64 {
        return Err(ThreadError::ThreadTooLong);
    }
    let dir = if p.direction == Direction::Climb {
        1.0
    } else {
        -1.0
    };
    let at = |a: f64, z: f64| Vec3::new(c.x + rc * det::cos(a), c.y + rc * det::sin(a), z);
    let mut moves = vec![
        Move {
            to: Vec3::new(c.x, c.y, DRILL_CLEARANCE),
            rapid: true,
        },
        Move {
            to: at(0.0, DRILL_CLEARANCE),
            rapid: true,
        },
        Move {
            to: at(0.0, 0.0),
            rapid: false,
        },
    ];
    let segs = (turns * 72.0).ceil().max(8.0) as usize;
    for i in 1..=segs {
        let f = i as f64 / segs as f64;
        moves.push(Move {
            to: at(dir * std::f64::consts::TAU * turns * f, -p.length * f),
            rapid: false,
        });
    }
    let a_end = dir * std::f64::consts::TAU * turns;
    for i in 1..=72 {
        moves.push(Move {
            to: at(
                a_end + dir * std::f64::consts::TAU * f64::from(i) / 72.0,
                -p.length,
            ),
            rapid: false,
        });
    }
    moves.push(Move {
        to: Vec3::new(c.x, c.y, -p.length),
        rapid: false,
    });
    Ok(Pass { moves })
}

#[cfg(test)]
mod tests {
    use cad_geom::det;
    use cad_values::Vec2;

    use super::{thread_mill, Direction, Pass, ThreadError, ThreadSpec};
    use crate::offset::ToolSpec;
    use crate::Move;

    /// Total signed angle swept (radians), z at start and end of the helix part.
    fn helix_turns_and_dir(moves: &[Move], c: Vec2) -> (f64, f64, f64) {
        let mut total = 0.0;
        let mut prev: Option<f64> = None;
        let (mut z0, mut z1) = (f64::NAN, f64::NAN);
        for m in moves {
            let (dx, dy) = (m.to.x - c.x, m.to.y - c.y);
            if det::hypot(dx, dy) < 1e-6 {
                continue;
            }
            let a = det::atan2(dy, dx);
            if let Some(pa) = prev {
                let mut d = a - pa;
                while d > std::f64::consts::PI {
                    d -= std::f64::consts::TAU;
                }
                while d < -std::f64::consts::PI {
                    d += std::f64::consts::TAU;
                }
                if d.abs() > 1e-9 {
                    if z0.is_nan() {
                        z0 = m.to.z;
                    }
                    z1 = m.to.z;
                }
                total += d;
            }
            prev = Some(a);
        }
        (total, z0, z1)
    }

    #[test]
    fn internal_right_hand_thread_climbs_counter_clockwise() {
        // Ported from Carvepath's
        // `internal_right_hand_thread_climbs_counter_clockwise`.
        // M6 x 1 in a 6 mm hole with a 3 mm thread mill.
        let p = ThreadSpec {
            tool: ToolSpec {
                diameter: 3.0,
                ..ToolSpec::default()
            },
            pitch: 1.0,
            length: 10.0,
            radial_passes: 2,
            ..ThreadSpec::default()
        };
        let op = thread_mill(&[(Vec2::new(20.0, 10.0), 3.0)], &p).unwrap();
        assert_eq!(op.passes.len(), 2);
        let last = &op.passes[1].moves;
        // Full depth: tool centre on radius 3 - 1.5 = 1.5.
        let radii: Vec<f64> = last
            .iter()
            .map(|m| det::hypot(m.to.x - 20.0, m.to.y - 10.0))
            .filter(|r| *r > 0.1)
            .collect();
        assert!(radii.iter().all(|r| (r - 1.5).abs() < 1e-9), "{radii:?}");
        let (sweep, z0, z1) = helix_turns_and_dir(last, Vec2::new(20.0, 10.0));
        assert!(
            (sweep / std::f64::consts::TAU - 10.0).abs() < 1e-6,
            "10 turns CCW, got {}",
            sweep / std::f64::consts::TAU
        );
        assert!(
            z0 < z1 && z1 > -0.2 && z0 < -9.8,
            "rising from the bottom: {z0} -> {z1}"
        );
        // First pass at the minor-diameter side: 3 - 0.6134 - 1.5 + half the depth.
        let r0: Vec<f64> = op.passes[0]
            .moves
            .iter()
            .map(|m| det::hypot(m.to.x - 20.0, m.to.y - 10.0))
            .filter(|r| *r > 0.1)
            .collect();
        assert!((r0[0] - (1.5 - 0.6134 / 2.0)).abs() < 1e-9, "{}", r0[0]);
        // Never outside the major diameter less the tool radius.
        assert!(op
            .passes
            .iter()
            .flat_map(|ps| ps.moves.iter())
            .all(|m| det::hypot(m.to.x - 20.0, m.to.y - 10.0) <= 1.5 + 1e-9));
    }

    #[test]
    fn external_and_left_hand_threads() {
        // Ported from Carvepath's `external_and_left_hand_threads`.
        let tool = ToolSpec {
            diameter: 3.0,
            ..ToolSpec::default()
        };
        // External RH on a 10 mm boss: top-down, clockwise, ending at 5 - 0.6134 + 1.5.
        let ext = thread_mill(
            &[(Vec2::ZERO, 5.0)],
            &ThreadSpec {
                tool: tool.clone(),
                internal: false,
                pitch: 1.5,
                length: 6.0,
                radial_passes: 1,
                ..ThreadSpec::default()
            },
        )
        .unwrap();
        let (sweep, z0, z1) = helix_turns_and_dir(&ext.passes[0].moves, Vec2::ZERO);
        assert!(
            (sweep / std::f64::consts::TAU + 4.0).abs() < 1e-6,
            "4 turns CW, got {}",
            sweep / std::f64::consts::TAU
        );
        assert!(z0 > z1, "top down");
        let helix_r: Vec<f64> = ext.passes[0]
            .moves
            .iter()
            .filter(|m| m.to.z < -0.01 && m.to.z > -5.99)
            .map(|m| det::hypot(m.to.x, m.to.y))
            .collect();
        assert!(helix_r
            .iter()
            .all(|r| (r - (5.0 - 0.6134 * 1.5 + 1.5)).abs() < 1e-9));
        // Internal LH: rising, clockwise.
        let lh = thread_mill(
            &[(Vec2::ZERO, 4.0)],
            &ThreadSpec {
                tool: tool.clone(),
                right_hand: false,
                length: 5.0,
                radial_passes: 1,
                ..ThreadSpec::default()
            },
        )
        .unwrap();
        let (sweep, z0, z1) = helix_turns_and_dir(&lh.passes[0].moves, Vec2::ZERO);
        assert!(sweep < 0.0 && z0 < z1);
        // A thread mill that doesn't fit is refused.
        assert!(thread_mill(
            &[(Vec2::ZERO, 1.0)],
            &ThreadSpec {
                tool,
                ..ThreadSpec::default()
            }
        )
        .is_err());
    }

    #[test]
    fn thread_milling_refuses_bad_parameters_with_upstreams_messages() {
        // The refusals Carvepath never tested, its messages verbatim; the non-finite rows are
        // the review's finding (`+∞` passed and made every move non-finite).
        let circles = [(Vec2::ZERO, 3.0)];
        for p in [
            ThreadSpec {
                pitch: 0.0,
                ..ThreadSpec::default()
            },
            ThreadSpec {
                pitch: f64::INFINITY,
                ..ThreadSpec::default()
            },
            ThreadSpec {
                length: -1.0,
                ..ThreadSpec::default()
            },
            ThreadSpec {
                length: f64::INFINITY,
                ..ThreadSpec::default()
            },
            ThreadSpec {
                tool: ToolSpec {
                    diameter: 0.0,
                    ..ToolSpec::default()
                },
                ..ThreadSpec::default()
            },
            ThreadSpec {
                tool: ToolSpec {
                    diameter: f64::INFINITY,
                    ..ToolSpec::default()
                },
                ..ThreadSpec::default()
            },
            ThreadSpec {
                radial_passes: 0,
                ..ThreadSpec::default()
            },
        ] {
            assert_eq!(
                thread_mill(&circles, &p).unwrap_err().to_string(),
                "thread milling: pitch, length, tool diameter and radial passes must be positive"
            );
        }
        for bad in [f64::INFINITY, f64::NAN] {
            let p = ThreadSpec {
                thread_depth: bad,
                ..ThreadSpec::default()
            };
            assert_eq!(
                thread_mill(&circles, &p).unwrap_err().to_string(),
                "thread milling: the thread depth and major diameter must be finite"
            );
            let p = ThreadSpec {
                major_diameter: bad,
                ..ThreadSpec::default()
            };
            assert_eq!(
                thread_mill(&circles, &p).unwrap_err().to_string(),
                "thread milling: the thread depth and major diameter must be finite"
            );
        }
        let p = ThreadSpec {
            tool: ToolSpec {
                feed: 0.0,
                ..ToolSpec::default()
            },
            ..ThreadSpec::default()
        };
        assert_eq!(
            thread_mill(&circles, &p).unwrap_err().to_string(),
            "thread milling: feeds must be positive"
        );
        let p = ThreadSpec {
            min_diameter: 100.0,
            ..ThreadSpec::default()
        };
        assert_eq!(
            thread_mill(&circles, &p).unwrap_err().to_string(),
            "thread milling: no circles to thread (check the diameter limits)"
        );
        assert_eq!(
            thread_mill(&[], &ThreadSpec::default())
                .unwrap_err()
                .to_string(),
            "thread milling: no circles to thread (check the diameter limits)"
        );
        // The too-big refusal carries its numbers, as upstream's formatted them (default 4 mm
        // mill in a 2 mm hole).
        assert_eq!(
            thread_mill(&[(Vec2::ZERO, 1.0)], &ThreadSpec::default())
                .unwrap_err()
                .to_string(),
            "thread milling: a 4.00 mm thread mill is too big for a 2.00 mm thread"
        );
        // It fits inside a 5 mm thread but not down its 3.77 mm hole (5 - 2 x 0.6134), where it
        // would be plunged into solid material; a boss has no hole to go down.
        let hole = [(Vec2::ZERO, 2.5)];
        assert_eq!(
            thread_mill(&hole, &ThreadSpec::default())
                .unwrap_err()
                .to_string(),
            "thread milling: a 4.00 mm thread mill does not go down the 3.77 mm hole the thread is cut in: use a smaller one"
        );
        let mut small = ThreadSpec::default();
        small.tool.diameter = 3.7;
        assert!(thread_mill(&hole, &small).is_ok());
        let boss = ThreadSpec {
            internal: false,
            ..ThreadSpec::default()
        };
        assert!(thread_mill(&hole, &boss).is_ok());
    }

    #[test]
    fn a_thread_past_the_helix_cap_is_refused_not_coarsened() {
        // The review's finding: capping the segments would spread the helix out below
        // upstream's 72 samples per turn, so the cap refuses instead. 910 turns fit the
        // 65 536-segment cap (910 × 72 = 65 520); 911 do not (65 592).
        let circles = [(Vec2::ZERO, 3.0)];
        let p = ThreadSpec {
            pitch: 1.0,
            length: 910.0,
            radial_passes: 1,
            ..ThreadSpec::default()
        };
        let op = thread_mill(&circles, &p).unwrap();
        // The approach's 3 moves, the helix's 65 520, the exit.
        assert_eq!(op.passes[0].moves.len(), 65_524);
        let p = ThreadSpec { length: 911.0, ..p };
        assert_eq!(
            thread_mill(&circles, &p).unwrap_err().to_string(),
            "thread milling: the thread is too long to cut at full helix resolution"
        );
    }

    /// The helix's moves of a pass: those past the approach (three moves in) and before the exit.
    fn helix(pass: &Pass) -> &[Move] {
        &pass.moves[3..pass.moves.len() - 1]
    }

    /// CAMCarve/routing#78: a fit allowance moves a hole's thread out; conventional milling
    /// reverses the helix's travel and keeps its hand; a multi-point tool cuts a turn per band of
    /// its points, every turn in phase with the thread and none below its length; a hole is bored
    /// to the minor diameter first when asked.
    #[test]
    fn allowance_direction_points_and_clearing_first() {
        let c = Vec2::new(10.0, 10.0);
        let hole = [(c, 5.0)];
        let base = ThreadSpec {
            tool: ToolSpec {
                diameter: 4.0,
                feed: 300.0,
                plunge_feed: 200.0,
                pass_depth: 2.0,
                ..ToolSpec::default()
            },
            pitch: 1.0,
            length: 8.0,
            radial_passes: 1,
            ..ThreadSpec::default()
        };
        let radius = |q: cad_values::Vec3| det::hypot(q.x - c.x, q.y - c.y);
        // Fit allowance 0.1: the full-depth helix 0.1 further out.
        let plain = thread_mill(&hole, &base).unwrap();
        let loose = thread_mill(
            &hole,
            &ThreadSpec {
                fit_allowance: 0.1,
                ..base.clone()
            },
        )
        .unwrap();
        let r0 = radius(helix(&plain.passes[0])[0].to);
        let r1 = radius(helix(&loose.passes[0])[0].to);
        assert!(
            (r0 - (5.0 - 2.0)).abs() < 1e-9 && (r1 - r0 - 0.1).abs() < 1e-9,
            "{r0} {r1}"
        );
        // The hand: a right-hand thread rises as it turns counter-clockwise, climb or not; climb
        // in a hole goes up, conventional down.
        for climb in [true, false] {
            let op = thread_mill(
                &hole,
                &ThreadSpec {
                    direction: if climb {
                        Direction::Climb
                    } else {
                        Direction::Conventional
                    },
                    ..base.clone()
                },
            )
            .unwrap();
            let h = helix(&op.passes[0]);
            let rises = h.last().unwrap().to.z > h[0].to.z;
            assert_eq!(rises, climb);
            for w in h.windows(2) {
                let (a, b) = (w[0].to, w[1].to);
                let turn = (a.x - c.x) * (b.y - c.y) - (a.y - c.y) * (b.x - c.x);
                assert!(
                    turn * (b.z - a.z) > 0.0,
                    "climb {climb}: a right-hand helix"
                );
            }
        }
        // Three points, 8 mm of 1 mm pitch: three bands, a turn each, in phase, never below -8.
        for (internal, climb) in [(true, true), (true, false), (false, true)] {
            let circles = if internal {
                hole.to_vec()
            } else {
                vec![(c, 5.0)]
            };
            let p = ThreadSpec {
                tool_points: 3,
                internal,
                direction: if climb {
                    Direction::Climb
                } else {
                    Direction::Conventional
                },
                ..base.clone()
            };
            let op = thread_mill(&circles, &p).unwrap();
            assert_eq!(op.passes.len(), 3, "internal {internal} climb {climb}");
            for pass in &op.passes {
                let h = helix(pass);
                assert_eq!(h.len(), 72);
                // From stepping onto the helix to its end: one pitch.
                assert!(((pass.moves[2].to.z - h.last().unwrap().to.z).abs() - 1.0).abs() < 1e-9);
                for m in h {
                    assert!(m.to.z >= -8.0 - 1e-9, "never below the thread");
                    // In phase: a right-hand thread's angle less 2π·z/pitch is the same everywhere.
                    let a = det::atan2(m.to.y - c.y, m.to.x - c.x);
                    let phase =
                        (a - std::f64::consts::TAU * m.to.z).rem_euclid(std::f64::consts::TAU);
                    let first = h[0].to;
                    let a0 = det::atan2(first.y - c.y, first.x - c.x);
                    let phase0 =
                        (a0 - std::f64::consts::TAU * first.z).rem_euclid(std::f64::consts::TAU);
                    let d = (phase - phase0).abs();
                    assert!(d.min(std::f64::consts::TAU - d) < 1e-6, "in phase");
                }
            }
            // The bands' phase agrees with the single-form tool's helix too.
            let single = thread_mill(
                &circles,
                &ThreadSpec {
                    internal,
                    direction: if climb {
                        Direction::Climb
                    } else {
                        Direction::Conventional
                    },
                    ..base.clone()
                },
            )
            .unwrap();
            let s0 = helix(&single.passes[0])[0].to;
            let b0 = helix(&op.passes[0])[0].to;
            let ph = |q: cad_values::Vec3| {
                (det::atan2(q.y - c.y, q.x - c.x) - std::f64::consts::TAU * q.z)
                    .rem_euclid(std::f64::consts::TAU)
            };
            let d = (ph(s0) - ph(b0)).abs();
            assert!(
                d.min(std::f64::consts::TAU - d) < 1e-6,
                "the bands in the single helix's phase"
            );
        }
        // Cleared first: a bore at the minor diameter to the thread's length, then the thread.
        let op = thread_mill(
            &hole,
            &ThreadSpec {
                clear_first: true,
                ..base.clone()
            },
        )
        .unwrap();
        assert_eq!(op.passes.len(), 2);
        let bore = &op.passes[0];
        let deepest = bore.moves.iter().map(|m| m.to.z).fold(f64::MAX, f64::min);
        assert!((deepest + 8.0).abs() < 1e-9);
        let minor_rc = 5.0 - 0.6134 - 2.0;
        assert!(bore.moves[3..bore.moves.len() - 1]
            .iter()
            .all(|m| (radius(m.to) - minor_rc).abs() < 1e-9));
        assert_eq!(
            thread_mill(
                &hole,
                &ThreadSpec {
                    clear_first: true,
                    internal: false,
                    ..base.clone()
                }
            )
            .err(),
            Some(ThreadError::ClearNotInternal)
        );
        for bad in [
            ThreadSpec {
                fit_allowance: -0.1,
                ..base.clone()
            },
            ThreadSpec {
                tool_points: 0,
                ..base.clone()
            },
        ] {
            assert!(thread_mill(&hole, &bad).is_err());
        }
    }
}
