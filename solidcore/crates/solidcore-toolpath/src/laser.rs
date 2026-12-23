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
//! The leads and the overcut are ours, not upstream's: Profile's machinery — the [`LeadSpec`] of
//! [`lead`](super::lead), its fitting to the room and its warnings, the profile's overcut — for
//! the laser to come onto and off the cut from the waste beside it.
//!
//! Experimental: not yet tried on a real laser.

use cad_geom::ring::Ring;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};

use super::corners::right_of;
use super::lead::{fitted, Fitted, Keep, LeadShape, LeadSpec};
use super::offset::{side_loops, Side, ToolError, ToolSpec};
use super::profile::{orient, stretch, Direction};
use super::ramp::ramp_closed;
use super::region::Region;
use super::tabs::{apply_tabs, point_at, ring_length, tab_centres, tab_intervals};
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
    /// How the laser comes onto the cut, and whether it leaves the same way.
    pub lead: LeadSpec,
    /// How far the cut runs on past where it started, mm (0: no overcut).
    pub overcut: f64,
}

impl Default for LaserSpec {
    /// Upstream's `LaserParams::default()`, with the leads and the overcut off.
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
            lead: LeadSpec::default(),
            overcut: 0.0,
        }
    }
}

/// Why [`laser_profile`] refused its parameters. Each variant's message is upstream's, verbatim,
/// except the refusals Carvepath had none of: the allowance and the step, as
/// [`ProfileSpec::validate`](super::profile::ProfileSpec::validate) gained them, and the lead and
/// the overcut, which are ours (Profile's checks, in Profile's words).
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
    /// The lead is not a run the shape reads can make.
    LeadInvalid,
    /// The overcut is negative or not finite.
    OvercutInvalid,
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
            LaserError::LeadInvalid => f.write_str(
                "laser profile: the lead needs a length above 0, and an angle above 0 and at most 90 degrees or a radius above 0",
            ),
            LaserError::OvercutInvalid => f.write_str("laser profile: the overcut can't be negative"),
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
        if !self.lead.sound() {
            return Err(LaserError::LeadInvalid);
        }
        if !(self.overcut >= 0.0 && self.overcut.is_finite()) {
            return Err(LaserError::OvercutInvalid);
        }
        Ok(())
    }
}

/// How deep a loop sits: the number of other loops around it.
fn depth_of(l: &Ring<Vec2>, loops: &[&Ring<Vec2>]) -> usize {
    let Some(&p) = l.first() else { return 0 };
    loops
        .iter()
        .filter(|o| !std::ptr::eq(**o, l) && o.len() > 2 && o.contains(p))
        .count()
}

/// The pieces of a closed ring outside the bridges (arc-length intervals from its first point),
/// with the overcut's tail on: the cut runs `overcut` on past where it started, round the ring
/// from its first point. `join` merges the piece ending at the ring's start back onto the first,
/// as one run through the seam; a lead asked for keeps it off, for the joined piece would start
/// at a bridge's end instead of at the cut's own start.
fn bridge_pieces(
    ring: &[Vec2],
    intervals: &[(f64, f64)],
    overcut: f64,
    join: bool,
) -> Vec<Vec<Vec3>> {
    let closed: Vec<Vec3> = if overcut > 0.0 {
        // The ring closed, then the overcut's tail on round from its first point (Profile's
        // `finish`, the stretch measured on the ring the tabs were measured on, so a bridge at
        // the seam lifts the tail's start too). Built by hand, not through `ramp_closed`, which
        // would close the tail back onto the ring's first point with a chord.
        let Some(first) = ring.first() else {
            return vec![Vec::new()];
        };
        let round = ring_length(ring);
        let mut pts: Vec<Vec3> = ring.iter().map(|q| Vec3::new(q.x, q.y, 0.0)).collect();
        pts.push(Vec3::new(first.x, first.y, 0.0));
        pts.extend(
            stretch(ring, round, overcut)
                .into_iter()
                .map(|q| Vec3::new(q.x, q.y, 0.0)),
        );
        pts
    } else {
        // A flat ring (angle 0) always closes: the refusal `ramp_closed` can give is a ramp's,
        // for a depth it must reach, not this one's.
        match ramp_closed(ring, 0.0, 0.0, 0.0) {
            Some(c) => c,
            None => return vec![Vec::new()],
        }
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
    // A piece running over the ring's start continues the first one: join them. Only with no
    // overcut: its tail ends past the start, and a tail longer than the ring would come back
    // onto it, so the join would tuck the tail inside the piece instead of ending the cut on it.
    // A lead asked for keeps the join off, for the joined piece would start at a bridge's end
    // instead of at the cut's own start.
    if join && overcut <= 0.0 && pieces.len() > 1 {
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

/// The stretches of the ring the bridges leave: the ring's own points over each interval, from
/// its start to its end, so a lead can keep clear of them and never cut the material a bridge
/// leaves holding the part. An interval running past the ring's end wraps round to its start.
fn bridge_runs(ring: &[Vec2], intervals: &[(f64, f64)]) -> Vec<Vec<Vec2>> {
    let perimeter = ring_length(ring);
    if perimeter <= 0.0 {
        return Vec::new();
    }
    // Every vertex's arc length from the ring's start, the close's after them all.
    let mut at = 0.0;
    let mut s: Vec<f64> = Vec::with_capacity(ring.len() + 1);
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        s.push(at);
        at += a.dist(*b);
    }
    s.push(at);
    let collect = |lo: f64, hi: f64, pts: &mut Vec<Vec2>| {
        pts.push(point_at(ring, lo));
        // Each vertex after the ring's first, with its arc length from the start.
        for (at, pt) in s.iter().zip(ring).skip(1) {
            if *at > lo && *at < hi {
                pts.push(*pt);
            }
        }
        pts.push(point_at(ring, hi));
    };
    intervals
        .iter()
        .map(|&(lo, hi)| {
            let mut pts: Vec<Vec2> = Vec::new();
            if lo >= 0.0 && hi <= perimeter {
                collect(lo, hi, &mut pts);
            } else if lo >= 0.0 {
                // Past the ring's end: the rest wraps round to its start.
                collect(lo, perimeter, &mut pts);
                collect(0.0, hi - perimeter, &mut pts);
            } else if hi <= 0.0 {
                // Before the ring's start: the whole stretch wrapped one lap on.
                collect(lo + perimeter, hi + perimeter, &mut pts);
            } else {
                // Round the start: the lap before it, then the start to the end.
                collect(lo + perimeter, perimeter, &mut pts);
                collect(0.0, hi, &mut pts);
            }
            pts
        })
        .collect()
}

/// The run onto a piece's start, or off its end: Profile's [`lead`](super::profile), the
/// direction fixed to Climb — the waste on the left of the travel, the side the material is not
/// on. `None` when no shape was asked, or the room has none: the tool goes in on the cut.
fn lead_run(along: &[Vec2], onto: bool, p: &LeadSpec, keep: &Keep) -> Option<Fitted> {
    if p.shape == LeadShape::None {
        return None;
    }
    let first = *(if onto { along.first() } else { along.last() })?;
    let far = |q: &&Vec2| q.dist(first) > 1e-6;
    let next = *(if onto {
        along.iter().find(far)
    } else {
        along.iter().rev().find(far)
    })?;
    let l = first.dist(next);
    let away = Vec2::new((next.x - first.x) / l, (next.y - first.y) / l);
    // `away` is the way the tool goes onto the cut, and the way it came off it: the waste is on
    // the left of a climb cut going on, on its right looking back (Profile's rule with the
    // direction fixed — both are the waste side of the cut).
    let side = right_of(away);
    let waste = if onto {
        Vec2::new(-side.x, -side.y)
    } else {
        side
    };
    fitted(first, away, waste, p, keep)
}

/// A piece with its leads on: the run in before it at `at_start`, the run out after it at
/// `at_end` (when asked), both kept clear of the parts and the bridges' stretches, the piece's
/// own points between them. A piece in the middle of a cut carries no leads: Profile gives a
/// line one run in and one out, at its own ends, and a bridge does not split the line. Also
/// what each lead came to, for the warnings: a missing run, or one shorter than asked.
fn with_leads(
    piece: &[Vec3],
    p: &LeadSpec,
    keep: &Keep,
    at_start: bool,
    at_end: bool,
) -> (Vec<Vec3>, Option<Fitted>, Option<Fitted>) {
    let pts: Vec<Vec2> = piece.iter().map(|q| Vec2::new(q.x, q.y)).collect();
    let way_in = if at_start {
        lead_run(&pts, true, p, keep)
    } else {
        None
    };
    let way_out = if at_end && p.out {
        lead_run(&pts, false, p, keep)
    } else {
        None
    };
    let mut out: Vec<Vec2> = Vec::new();
    out.extend(way_in.iter().flat_map(|l| l.path.iter().copied()));
    out.extend(pts);
    if let Some(l) = &way_out {
        out.extend(l.path.iter().rev().copied());
    }
    out.dedup_by(|b, a| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
    (
        out.iter().map(|q| Vec3::new(q.x, q.y, 0.0)).collect(),
        way_in,
        way_out,
    )
}

/// The last piece of an overcut cut with its tail ended up to a few kerfs sooner, for a lead out a
/// bridge kept out (#88), and what `lead` makes of it: `None` when no shorter tail fits one, or
/// the tail would no longer reach a kerf past the seam `seam` (the ring's first point), or the
/// piece does not run through the seam at all (it would then not be the tail's to shorten).
fn tail_ended_sooner(
    piece: &[Vec3],
    seam: Option<Vec2>,
    overcut: f64,
    kerf: f64,
    lead: impl Fn(&[Vec3]) -> (Vec<Vec3>, Option<Fitted>, Option<Fitted>),
) -> Option<(Vec<Vec3>, Option<Fitted>, Fitted)> {
    if overcut <= 0.0 || kerf <= 0.0 {
        return None;
    }
    let seam = seam?;
    let at_seam = piece
        .iter()
        .rposition(|q| (q.x - seam.x).abs() < 1e-9 && (q.y - seam.y).abs() < 1e-9)?;
    let flat = |q: &Vec3| Vec2::new(q.x, q.y);
    let after = piece.iter().skip(at_seam);
    let tail: f64 = after
        .clone()
        .zip(after.skip(1))
        .map(|(a, b)| flat(a).dist(flat(b)))
        .sum();
    [1.5, 3.0, 6.0].iter().find_map(|&k| {
        let by = k * kerf;
        if tail - by < kerf {
            return None;
        }
        let shorter = trim_end(piece, by)?;
        let (pts, way_in, way_out) = lead(&shorter);
        way_out.map(|o| (pts, way_in, o))
    })
}

/// `piece` with `by` mm taken off its end, the last point moved back along it. `None` when the
/// piece is not that long.
fn trim_end(piece: &[Vec3], by: f64) -> Option<Vec<Vec3>> {
    let mut left = by;
    let mut pts = piece.to_vec();
    while let [.., a, b] = pts.as_slice() {
        let (a, b) = (*a, *b);
        let l = Vec2::new(a.x, a.y).dist(Vec2::new(b.x, b.y));
        if l > left + 1e-9 {
            let t = (l - left) / l;
            let q = Vec3::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, b.z);
            if let Some(end) = pts.last_mut() {
                *end = q;
            }
            return Some(pts);
        }
        left -= l;
        pts.pop();
    }
    None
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
    // Profile's keeps drawings alike), with the region it came from beside it: a lead inside a
    // region keeps to that region, and every lead keeps clear of every part.
    let mut loops: Vec<(Ring<Vec2>, usize)> = Vec::new();
    for (ri, region) in regions.iter().enumerate() {
        for (ring, material_inside) in side_loops(region, p.side, d, p.step) {
            if ring.len() > 2 {
                loops.push((
                    Ring::new(orient(ring.to_vec(), material_inside, Direction::Climb)),
                    ri,
                ));
            }
        }
    }
    if loops.is_empty() {
        return Err(LaserError::NothingToCut);
    }
    // Inner loops first; otherwise in the order found: a stable sort on depth descending keeps the
    // found order among equal depths.
    let all: Vec<&Ring<Vec2>> = loops.iter().map(|(l, _)| l).collect();
    let depths: Vec<usize> = loops.iter().map(|(l, _)| depth_of(l, &all)).collect();
    let mut ranked: Vec<(std::cmp::Reverse<usize>, Ring<Vec2>, usize)> = loops
        .into_iter()
        .zip(depths)
        .map(|((l, ri), d)| (std::cmp::Reverse(d), l, ri))
        .collect();
    ranked.sort_by_key(|(d, _, _)| *d);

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
    let mut shorter = 0;
    let mut no_lead = 0;
    let mut bridge_blocked = 0;
    let mut shapes: Vec<Vec<Vec<Vec3>>> = Vec::new();
    for (_, ring, ri) in ranked {
        let perimeter = ring_length(&ring);
        let n = if bridges_on {
            wanted(perimeter).min((perimeter / (2.0 * span)).floor() as usize)
        } else {
            0
        };
        if bridges_on && n == 0 {
            bare += 1;
        }
        let centres = tab_centres(&ring, n, span, p.bridge_avoid_corners);
        let intervals = tab_intervals(&ring, &centres, 1e-6, span);
        // What the leads keep clear of, Profile's `keep`: every part for a cut outside or on the
        // line, the region itself to stay within for a cut inside it. The laser has no open
        // lines, and the bridges' stretches block a lead within the kerf's own width, so a lead
        // never cuts the material a bridge leaves holding the part.
        let inside = p.side == Side::Inside;
        let runs: Vec<Vec<Vec2>> = if bridges_on {
            bridge_runs(&ring, &intervals)
        } else {
            Vec::new()
        };
        let keep = Keep {
            parts: if inside { &[] } else { regions },
            lines: &[],
            bridges: &runs,
            bridge_distance: p.tool.diameter,
            within: if inside { regions.get(ri) } else { None },
            distance: d,
            // A cut on the line attaches its lead right on the boundary; the stand-off cuts do
            // not, and keep their boundary points blocked.
            boundary_is_clear: p.side == Side::On,
        };
        // A lead asked for keeps the seam join off, so the first piece starts and the last ends
        // where the cut itself does; the leads go on those two ends alone.
        let pieces = bridge_pieces(
            &ring,
            &intervals,
            p.overcut,
            p.lead.shape == LeadShape::None,
        );
        // `bridge_pieces` always gives one piece at least; a ring with none has nothing to cut
        // and no lead to place (#88: never `len() - 1` on an empty list).
        let Some(last) = pieces.len().checked_sub(1) else {
            continue;
        };
        // The same room with no bridges in it: a lead it fits where the real room has none was
        // kept out by a bridge, which the warning then names (#88).
        let open = Keep {
            bridges: &[],
            ..keep
        };
        // The leads count once per ring, as Profile's count once per line: a run left out
        // anywhere on the ring outweighs a run made shorter.
        let mut missing = false;
        let mut by_bridge = false;
        let mut cut_short = false;
        let mut cut = Vec::new();
        for (pi, piece) in pieces.iter().enumerate() {
            let (start, end) = (pi == 0, pi == last);
            let (mut pts, mut way_in, mut way_out) = with_leads(piece, &p.lead, &keep, start, end);
            // An overcut whose tail stops at a bridge leaves no room for the lead out right
            // there: the tail ends a little sooner instead, still past the seam, and the lead
            // goes on clear of the bridge (#88). The tail only cuts again what the ring's first
            // lap cut, so nothing is left uncut.
            if end && p.lead.out && way_out.is_none() && p.lead.shape != LeadShape::None {
                if let Some((t_pts, t_in, t_out)) = tail_ended_sooner(
                    piece,
                    ring.first().copied(),
                    p.overcut,
                    p.tool.diameter,
                    |q| with_leads(q, &p.lead, &keep, start, end),
                ) {
                    if t_in.is_some() || way_in.is_none() {
                        (pts, way_in, way_out) = (t_pts, t_in, Some(t_out));
                    }
                }
            }
            if p.lead.shape != LeadShape::None {
                let want_in = start;
                let want_out = end && p.lead.out;
                let lost_in = want_in && way_in.is_none();
                let lost_out = want_out && way_out.is_none();
                if lost_in || lost_out {
                    missing = true;
                    let pts2: Vec<Vec2> = piece.iter().map(|q| Vec2::new(q.x, q.y)).collect();
                    let fits_open = (!lost_in || lead_run(&pts2, true, &p.lead, &open).is_some())
                        && (!lost_out || lead_run(&pts2, false, &p.lead, &open).is_some());
                    by_bridge |= bridges_on && fits_open;
                } else if way_in.iter().chain(way_out.iter()).any(|l| !l.whole) {
                    cut_short = true;
                }
            }
            cut.push(pts);
        }
        if missing && by_bridge {
            bridge_blocked += 1;
        } else if missing {
            no_lead += 1;
        } else if cut_short {
            shorter += 1;
        }
        shapes.push(cut);
    }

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
    if shorter > 0 {
        let on = if shorter == 1 {
            "1 shape".to_string()
        } else {
            format!("{shorter} shapes")
        };
        warnings.push(format!(
            "the lead is shorter than asked on {on}, to stay clear of the parts"
        ));
    }
    if no_lead > 0 {
        let on = if no_lead == 1 {
            "1 shape".to_string()
        } else {
            format!("{no_lead} shapes")
        };
        warnings.push(format!(
            "there is no room for a lead on {on}: the tool goes in on the cut there"
        ));
    }
    if bridge_blocked > 0 {
        let on = if bridge_blocked == 1 {
            "1 shape".to_string()
        } else {
            format!("{bridge_blocked} shapes")
        };
        warnings.push(format!(
            "a bridge is in the way of the lead on {on}: the tool goes in on the cut there; \
             move the bridges or the cut's start to make room"
        ));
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

    use super::{
        laser_profile, LaserError, LaserSpec, LeadShape, LeadSpec, PassOrder, Side, ToolSpec,
    };
    use crate::region::{seg_dist, Region};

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

    #[test]
    fn a_lead_comes_on_from_the_waste_side_and_out_again() {
        // A 20 mm square cut on the line, run on from the waste side (the square is 0..20, the
        // cut runs clockwise round it, the waste left of the travel): the 5 mm lead at 45 degrees
        // starts 3.54 out above the start. The ring is closed, so the lead out leaves the closing
        // point the same way — both runs end at the same point above the start.
        let r = Region {
            outer: square(0.0, 0.0, 20.0),
            holes: vec![],
        };
        let p = LaserSpec {
            side: Side::On,
            lead: LeadSpec {
                shape: LeadShape::Straight,
                length: 5.0,
                angle_deg: 45.0,
                out: true,
                ..LeadSpec::default()
            },
            ..params(1)
        };
        let o = laser_profile(&[r], &p).unwrap();
        assert_eq!(o.passes.len(), 1);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
        let (x0, y0, x1, y1) = bbox(&o);
        let off = 5.0 / 2.0f64.sqrt();
        assert!(
            (x0 + off).abs() < 1e-6
                && y0.abs() < 1e-6
                && (x1 - 20.0).abs() < 1e-6
                && (y1 - 20.0 - off).abs() < 1e-6,
            "{x0} {y0} {x1} {y1}"
        );
        // The run starts and ends off the cut, on the lead's outer ends.
        let first = o.passes[0].moves.first().unwrap().to;
        let last = o.passes[0].moves.last().unwrap().to;
        assert!(
            (first.x + off).abs() < 1e-6 && (first.y - 20.0 - off).abs() < 1e-6,
            "{first:?}"
        );
        assert!(
            (last.x + off).abs() < 1e-6 && (last.y - 20.0 - off).abs() < 1e-6,
            "{last:?}"
        );
    }

    #[test]
    fn an_overcut_runs_on_past_the_start() {
        let r = Region {
            outer: square(0.0, 0.0, 20.0),
            holes: vec![],
        };
        let p = LaserSpec {
            side: Side::On,
            overcut: 10.0,
            ..params(1)
        };
        let o = laser_profile(&[r], &p).unwrap();
        assert_eq!(o.passes.len(), 1);
        // 80 mm round, then 10 on past the start: the tail ends 10 mm along the first edge.
        let cut: f64 = o.cut_length();
        assert!((cut - 90.0).abs() < 1e-6, "{cut}");
        let last = o.passes[0].moves.last().unwrap().to;
        assert!(
            (last.x - 10.0).abs() < 1e-6 && (last.y - 20.0).abs() < 1e-6,
            "{last:?}"
        );
    }

    /// A 40 mm square, four bridges of `length` mm, a 0.1 mm kerf and a 5 mm lead of `shape`
    /// (the lead out on or off): the material left at each bridge, measured against the
    /// toolpath — the length of each bridge's stretch no pass's kerf reaches — the cut's
    /// length, and the pass count.
    fn material_left_at_bridges(
        length: f64,
        shape: LeadShape,
        out: bool,
    ) -> (Vec<f64>, f64, usize) {
        let r = Region {
            outer: square(0.0, 0.0, 40.0),
            holes: vec![],
        };
        let p = LaserSpec {
            tool: ToolSpec {
                diameter: 0.1,
                feed: 600.0,
                stepover_width: 0.08,
                ..ToolSpec::default()
            },
            passes: 1,
            side: Side::On,
            bridges: 4,
            bridge_length: length,
            lead: LeadSpec {
                shape,
                length: 5.0,
                out,
                ..LeadSpec::default()
            },
            ..LaserSpec::default()
        };
        let o = laser_profile(&[r], &p).unwrap();
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
        let kerf = p.tool.diameter / 2.0;
        // The pass edges every sample is measured against.
        let edges: Vec<(Vec2, Vec2)> = o
            .passes
            .iter()
            .flat_map(|pass| {
                let pts: Vec<Vec2> = pass
                    .moves
                    .iter()
                    .map(|m| Vec2::new(m.to.x, m.to.y))
                    .collect();
                pts.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()
            })
            .collect();
        // The bridges sit at the edge midpoints, evenly spaced round a square whose edges are
        // straight: each its `length` of material centred on the midpoint.
        let centres = [
            (Vec2::new(20.0, 0.0), Vec2::new(1.0, 0.0)),
            (Vec2::new(40.0, 20.0), Vec2::new(0.0, 1.0)),
            (Vec2::new(20.0, 40.0), Vec2::new(-1.0, 0.0)),
            (Vec2::new(0.0, 20.0), Vec2::new(0.0, -1.0)),
        ];
        let step = 0.01;
        let left = centres
            .iter()
            .map(|&(c, dir)| {
                let mut left = 0.0;
                let mut s = -length / 2.0;
                while s <= length / 2.0 + 1e-9 {
                    let q = Vec2::new(c.x + dir.x * s, c.y + dir.y * s);
                    let nearest = edges
                        .iter()
                        .map(|&(a, b)| seg_dist(q, a, b))
                        .fold(f64::MAX, f64::min);
                    if nearest >= kerf - 1e-9 {
                        left += step;
                    }
                    s += step;
                }
                left
            })
            .collect();
        (left, o.cut_length(), o.passes.len())
    }

    #[test]
    fn a_lead_leaves_every_bridge_its_whole_length() {
        // The review's blocker, measured: a 40 mm square, four bridges, a 0.1 mm kerf and
        // 5 mm leads — the material each bridge is left with, for both lead shapes and the
        // lead out on and off. The leads run only at the cut's own start and end, and the
        // bridges' stretches block them within the kerf's width, so every bridge keeps its
        // whole length; the cut carries the leads too, and the seam stays split so the first
        // piece starts and the last ends where the cut itself does.
        for &length in &[0.5, 2.0, 5.0] {
            for shape in [LeadShape::Straight, LeadShape::Arc] {
                for out in [false, true] {
                    let (left, cut, passes) = material_left_at_bridges(length, shape, out);
                    for (k, l) in left.iter().enumerate() {
                        assert!(
                            (*l - length).abs() < 0.03,
                            "bridge {k} of {length} mm with a {shape:?} lead, out {out}: \
                             {l} mm left"
                        );
                    }
                    assert_eq!(passes, 5, "four bridges split the loop, the seam unjoined");
                    let span = length + 0.1;
                    let leads = if out { 10.0 } else { 5.0 };
                    assert!(
                        (cut - (160.0 - 4.0 * span + leads)).abs() < 0.05,
                        "{shape:?} lead, out {out}: cut {cut}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_lead_that_would_cross_the_next_part_is_made_shorter_with_a_warning() {
        // A's cut starts at (20, 20) with its waste side running into B, 2 mm off: the asked
        // 5 mm lead at 45 degrees would reach 3.54 mm across, into B; the 2.5 mm one stays
        // 1.77 mm across, clear of it. B's own lead runs off into empty space.
        let a = Region {
            outer: Ring::new(vec![
                Vec2::new(0.0, 20.0),
                Vec2::new(0.0, 0.0),
                Vec2::new(20.0, 0.0),
                Vec2::new(20.0, 20.0),
            ]),
            holes: vec![],
        };
        let b = Region {
            outer: Ring::new(vec![
                Vec2::new(22.0, 10.0),
                Vec2::new(42.0, 10.0),
                Vec2::new(42.0, 30.0),
                Vec2::new(22.0, 30.0),
            ]),
            holes: vec![],
        };
        let p = LaserSpec {
            side: Side::On,
            lead: LeadSpec {
                shape: LeadShape::Straight,
                length: 5.0,
                angle_deg: 45.0,
                ..LeadSpec::default()
            },
            ..params(1)
        };
        let o = laser_profile(&[a, b], &p).unwrap();
        assert_eq!(o.warnings.len(), 1, "{:?}", o.warnings);
        assert!(
            o.warnings[0].contains("the lead is shorter than asked on 1 shape"),
            "{}",
            o.warnings[0]
        );
    }

    #[test]
    fn a_lead_with_no_room_goes_without_one_and_warns() {
        // B's cut sits inside A, so every run onto B's cut would land in A: the lead is left
        // out and the tool goes in on the cut, with a warning. A's own lead runs clear.
        let a = Region {
            outer: square(0.0, 0.0, 20.0),
            holes: vec![],
        };
        let b = Region {
            outer: square(5.0, 5.0, 10.0),
            holes: vec![],
        };
        let p = LaserSpec {
            side: Side::Outside,
            lead: LeadSpec {
                shape: LeadShape::Straight,
                length: 5.0,
                ..LeadSpec::default()
            },
            ..params(1)
        };
        let o = laser_profile(&[a, b], &p).unwrap();
        assert_eq!(o.warnings.len(), 1, "{:?}", o.warnings);
        assert!(
            o.warnings[0].contains("there is no room for a lead on 1 shape"),
            "{}",
            o.warnings[0]
        );
    }

    /// #88, measured: a 40 mm square, four 2 mm bridges, a 20 mm overcut and a straight lead
    /// out. The tail stops where the first bridge starts, so the lead out has no room right
    /// there: the tail ends a little sooner, still past the seam, the lead goes on, and the
    /// bridge keeps its whole length. No warning: the room was there.
    #[test]
    fn an_overcut_ending_at_a_bridge_ends_sooner_for_its_lead_out() {
        let r = Region {
            outer: square(0.0, 0.0, 40.0),
            holes: vec![],
        };
        let p = LaserSpec {
            tool: ToolSpec {
                diameter: 0.1,
                feed: 600.0,
                stepover_width: 0.08,
                ..ToolSpec::default()
            },
            side: Side::On,
            bridges: 4,
            bridge_length: 2.0,
            overcut: 20.0,
            lead: LeadSpec {
                shape: LeadShape::Straight,
                length: 5.0,
                out: true,
                ..LeadSpec::default()
            },
            ..params(1)
        };
        let o = laser_profile(&[r], &p).unwrap();
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
        // The last pass ends off the square: its lead out ran.
        let end = o.passes.last().unwrap().moves.last().unwrap().to;
        let on_square = |x: f64, y: f64| {
            (x.abs() < 1e-6 || (x - 40.0).abs() < 1e-6 || y.abs() < 1e-6 || (y - 40.0).abs() < 1e-6)
                && (-1e-6..=40.0 + 1e-6).contains(&x)
                && (-1e-6..=40.0 + 1e-6).contains(&y)
        };
        assert!(
            !on_square(end.x, end.y),
            "the cut ends on the square: {end:?}"
        );
        // Every bridge keeps its 2 mm: no pass's kerf reaches its stretch.
        let edges: Vec<(Vec2, Vec2)> = o
            .passes
            .iter()
            .flat_map(|pass| {
                let pts: Vec<Vec2> = pass
                    .moves
                    .iter()
                    .map(|m| Vec2::new(m.to.x, m.to.y))
                    .collect();
                pts.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()
            })
            .collect();
        for (c, dir) in [
            (Vec2::new(20.0, 0.0), Vec2::new(1.0, 0.0)),
            (Vec2::new(40.0, 20.0), Vec2::new(0.0, 1.0)),
            (Vec2::new(20.0, 40.0), Vec2::new(-1.0, 0.0)),
            (Vec2::new(0.0, 20.0), Vec2::new(0.0, -1.0)),
        ] {
            for k in 0..=19 {
                let t = -0.95 + 0.1 * f64::from(k);
                let q = Vec2::new(c.x + dir.x * t, c.y + dir.y * t);
                let near = edges
                    .iter()
                    .map(|&(a, b)| seg_dist(q, a, b))
                    .fold(f64::MAX, f64::min);
                assert!(
                    near >= 0.05 - 1e-9,
                    "the bridge at {c:?} is cut at {q:?}: {near}"
                );
            }
        }
    }

    /// #88: bridges shorter than the kerf put the first one within the kerf's width of the
    /// seam, so no lead in fits there. The lead is left out, and the warning says a bridge is
    /// in the way, not that there is no room.
    #[test]
    fn a_lead_a_bridge_keeps_out_says_so() {
        let r = Region {
            outer: square(0.0, 0.0, 40.0),
            holes: vec![],
        };
        let p = LaserSpec {
            side: Side::On,
            bridges: 266,
            bridge_length: 0.1,
            lead: LeadSpec {
                shape: LeadShape::Straight,
                length: 5.0,
                ..LeadSpec::default()
            },
            ..params(1)
        };
        let o = laser_profile(&[r], &p).unwrap();
        assert!(
            o.warnings
                .iter()
                .any(|w| w.contains("a bridge is in the way of the lead on 1 shape")),
            "{:?}",
            o.warnings
        );
        assert!(
            !o.warnings.iter().any(|w| w.contains("no room for a lead")),
            "{:?}",
            o.warnings
        );
    }

    #[test]
    fn a_bad_lead_or_overcut_is_refused() {
        let e = laser_profile(
            &[Region {
                outer: square(0.0, 0.0, 20.0),
                holes: vec![],
            }],
            &LaserSpec {
                lead: LeadSpec {
                    shape: LeadShape::Straight,
                    angle_deg: 0.0,
                    ..LeadSpec::default()
                },
                ..params(1)
            },
        )
        .unwrap_err();
        assert_eq!(e, LaserError::LeadInvalid);
        let e = laser_profile(
            &[Region {
                outer: square(0.0, 0.0, 20.0),
                holes: vec![],
            }],
            &LaserSpec {
                overcut: -1.0,
                ..params(1)
            },
        )
        .unwrap_err();
        assert_eq!(e, LaserError::OvercutInvalid);
    }
}
