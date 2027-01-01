//! Clearing a pocket: the pocket operation itself, and the pieces it is built from — raster
//! lines joined into zig-zags over an offset shape's area, concentric loops following the
//! outline, and the pieces of a depth joined into passes that stay down between them.

use cad_geom::det;
use cad_geom::ring::Ring;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};

use super::curve::simplify;
use super::depth::{depths_of, Passes, PassesError};
use super::offset::{concentric_loops, inset, ToolError, ToolSpec};
use super::order::{region_order, CutOrder};
use super::profile::{orient, Direction};
use super::ramp::{can_ramp_on, ramp_angle, ramp_closed, ramp_open};
use super::region::{seg_dist, signed_area, Region};
use super::rest::{left_over, strays, Cleared};
use super::{Pass, Toolpath};

/// How a pocket's floor is cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PocketStyle {
    /// Concentric loops following the outline.
    Offset,
    /// Back-and-forth lines at `raster_angle_deg`, then a pass around the edge.
    Raster,
}

/// When a raster clearing goes round the edge, to clean off what its lines leave there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EdgePass {
    /// Before the lines.
    First,
    /// After them.
    #[default]
    Last,
    /// Not at all: the lines' ends stay on the wall.
    None,
}

/// Why [`pocket`] refused its parameters, or found nothing to cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PocketError {
    /// The cut depth is not positive.
    DepthNotPositive,
    /// The final pass is negative.
    FinalPassNegative,
    /// The final pass is not less than the tool's radius.
    FinalPassTooWide,
    /// A ramp was too shallow for the point cap: it would lap without end. Skipping the piece
    /// would leave the final pass cutting full depth beside a slot that was never cut.
    RampTooShallow,
    /// The allowance is not a finite number.
    AllowanceNotFinite,
    /// The offset's flattening step is not positive and finite.
    StepNotPositive,
    /// The ramp's distance is negative or not finite.
    RampDistanceInvalid,
    /// The tool does not fit in any of the selected areas.
    ToolTooLarge,
    /// The tool failed [`ToolSpec::validate`]; the message is the tool's own, already prefixed
    /// with the operation's name.
    Tool(ToolError),
    /// The passes can't cut the depth.
    Passes(PassesError),
}

impl std::fmt::Display for PocketError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PocketError::DepthNotPositive => f.write_str("pocket: depth must be positive"),
            PocketError::FinalPassNegative => {
                f.write_str("pocket: the final pass can't be negative")
            }
            PocketError::FinalPassTooWide => {
                f.write_str("pocket: the final pass must be less than the tool's radius")
            }
            PocketError::RampTooShallow => {
                f.write_str("pocket: the ramp angle is too shallow to reach depth")
            }
            PocketError::AllowanceNotFinite => f.write_str("pocket: the allowance must be finite"),
            PocketError::StepNotPositive => {
                f.write_str("pocket: the step must be positive and finite")
            }
            PocketError::RampDistanceInvalid => {
                f.write_str("pocket: the ramp distance can't be negative")
            }
            PocketError::ToolTooLarge => {
                f.write_str("pocket: the tool is too large for every selected area")
            }
            PocketError::Tool(e) => write!(f, "{e}"),
            PocketError::Passes(e) => write!(f, "pocket: {e}"),
        }
    }
}

impl std::error::Error for PocketError {}

/// The pocket operation's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct PocketSpec {
    /// The tool the cut reads off.
    pub tool: ToolSpec,
    /// Cut depth, mm.
    pub depth: f64,
    /// Concentric loops or raster.
    pub style: PocketStyle,
    /// Which way round its loops, its walls and its final pass the tool travels. A raster's lines
    /// run both ways; its lap of the edge follows this.
    pub direction: Direction,
    /// The raster's angle, degrees.
    pub raster_angle_deg: f64,
    /// Material left on the walls, mm.
    pub allowance: f64,
    /// Ramp-in angle along the path, degrees (0: plunge).
    pub ramp_angle_deg: f64,
    /// Material left on the walls by the clearing, then cut away by one last lap of each wall
    /// at full depth, mm (0: none). The floor is cleared as before.
    pub final_pass: f64,
    /// How the depth is split into passes, by every tool.
    pub passes: Passes,
    /// The offset's flattening step, mm.
    pub step: f64,
    /// A raster's lap of the edge: after its lines, before them or left out.
    pub edge_pass: EdgePass,
    /// How far along the cut the tool goes down in each pass, mm (0: at `ramp_angle_deg`).
    pub ramp_distance: f64,
    /// The order the areas are cleared in.
    pub order: CutOrder,
}

impl Default for PocketSpec {
    /// The defaults.
    fn default() -> Self {
        PocketSpec {
            tool: ToolSpec::default(),
            depth: 3.0,
            style: PocketStyle::Offset,
            direction: Direction::Climb,
            raster_angle_deg: 0.0,
            allowance: 0.0,
            ramp_angle_deg: 3.0,
            final_pass: 0.0,
            passes: Passes::Tool,
            step: 0.15,
            edge_pass: EdgePass::Last,
            ramp_distance: 0.0,
            order: CutOrder::AsSelected,
        }
    }
}

impl PocketSpec {
    /// The spec's checks, apart from the operation: a command validates before it saves, the
    /// operation validates again on every call. The comparisons are negated, because `!(x > tol)`
    /// refuses NaN too (`x <= tol` would not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), PocketError> {
        self.tool.validate("pocket").map_err(PocketError::Tool)?;
        if !(self.depth > 0.0) {
            return Err(PocketError::DepthNotPositive);
        }
        if !(self.final_pass >= 0.0) {
            return Err(PocketError::FinalPassNegative);
        }
        if self.final_pass > 0.0 && self.final_pass >= self.tool.radius() {
            return Err(PocketError::FinalPassTooWide);
        }
        self.passes.check(self.depth).map_err(PocketError::Passes)?;
        // The allowance and the step feed the offset. A non-finite distance has no offset (`inset`
        // gives no loops for a non-finite distance, where cavalier's index panicked in a dev build
        // and cut nothing in a release one), and a step of 0 or less leaves every offset arc a
        // single chord inside it, so the cut goes into the part at every corner (a 40 mm square
        // with the default tool: the closest tool centre 1.1225 mm from the part instead of
        // 1.5875).
        if !self.allowance.is_finite() {
            return Err(PocketError::AllowanceNotFinite);
        }
        if !(self.step > 0.0 && self.step.is_finite()) {
            return Err(PocketError::StepNotPositive);
        }
        if !(self.ramp_distance >= 0.0 && self.ramp_distance.is_finite()) {
            return Err(PocketError::RampDistanceInvalid);
        }
        Ok(())
    }
}

/// Pocket the regions: each is cleared to full depth before the next; within one, depth by depth.
/// The floor is cleared concentrically or by raster, then the walls lapped at full depth when a
/// final pass was asked for. The result is the passes' points; a pocket never warns.
pub fn pocket(regions: &[Region], p: &PocketSpec) -> Result<Toolpath, PocketError> {
    let mut all = pocket_tools(regions, &[], p)?;
    Ok(all.swap_remove(0))
}

/// [`pocket`] with more tools after its first, in the order they run: each clears what those
/// before it could not reach, and the last that does goes round the walls when a final pass was
/// asked for. One result for each tool, the first first; a tool with nothing left to cut has no
/// passes and says so.
pub fn pocket_tools(
    regions: &[Region],
    more: &[ToolSpec],
    p: &PocketSpec,
) -> Result<Vec<Toolpath>, PocketError> {
    p.validate()?;
    for t in more {
        PocketSpec {
            tool: t.clone(),
            ..p.clone()
        }
        .validate()?;
    }
    let order = cut_order(regions, p.order);
    let tools: Vec<&ToolSpec> = std::iter::once(&p.tool).chain(more).collect();
    // A tool as wide as one before it reaches nothing that one did not.
    let reaches: Vec<bool> = tools
        .iter()
        .enumerate()
        .map(|(k, t)| tools.iter().take(k).all(|b| t.diameter < b.diameter - 1e-6))
        .collect();
    let mut out: Vec<Toolpath> = Vec::new();
    for (k, t) in tools.iter().enumerate() {
        if !reaches.get(k).copied().unwrap_or(false) {
            out.push(Toolpath {
                notes: vec![format!(
                    "the {} mm tool is not smaller than one that runs before it, so it has nothing to cut",
                    t.diameter
                )],
                ..Toolpath::default()
            });
            continue;
        }
        // The tools before it cleared as this pocket does, short of the walls by its allowance
        // and final pass: only the last goes round them.
        let before: Vec<Earlier> = tools
            .iter()
            .zip(&reaches)
            .take(k)
            .filter(|(_, r)| **r)
            .map(|(b, _)| Earlier::of(b, p, p.allowance + p.final_pass))
            .collect();
        let last = !reaches.iter().skip(k + 1).any(|r| *r);
        let mut passes = Vec::new();
        for region in order.iter().filter_map(|&i| regions.get(i)) {
            clear_region(region, t, &before, last, p, &mut passes)?;
        }
        out.push(tool_result(passes, t, !before.is_empty()));
    }
    if out.iter().all(|t| t.passes.is_empty()) {
        return Err(PocketError::ToolTooLarge);
    }
    Ok(out)
}

/// A pocket cut after other pockets of the same regions, each with its own tool and settings, in
/// the order they ran (`earlier`): it cuts only what they could not reach, in the corners and
/// narrow places and on the walls they left material on, and takes the walls to its own
/// allowance. It does not go over the floor they cleared. Its depth is its own; give it theirs.
///
/// A pocket that has nothing left to cut is no error: it has no passes and says so.
pub fn pocket_after(
    regions: &[Region],
    earlier: &[PocketSpec],
    p: &PocketSpec,
) -> Result<Toolpath, PocketError> {
    p.validate()?;
    for e in earlier {
        e.validate()?;
    }
    let order = cut_order(regions, p.order);
    // Each went round its walls at its allowance, with its final pass or as its clearing's
    // outermost way round, but only in a region its clearing fitted, short of the walls by its
    // final pass too: where that did not fit it cut nothing, final pass included.
    let before: Vec<Earlier> = earlier
        .iter()
        .map(|e| Earlier {
            fits: e.allowance + e.final_pass,
            ..Earlier::of(&e.tool, e, e.allowance)
        })
        .collect();
    let mut passes = Vec::new();
    for region in order.iter().filter_map(|&i| regions.get(i)) {
        clear_region(region, &p.tool, &before, true, p, &mut passes)?;
    }
    Ok(tool_result(passes, &p.tool, !before.is_empty()))
}

/// The regions' indices in the order they are cleared.
fn cut_order(regions: &[Region], order: CutOrder) -> Vec<usize> {
    match order {
        CutOrder::AsSelected => (0..regions.len()).collect(),
        other => region_order(regions, other),
    }
}

/// One tool's result: its passes, and a note when the tools before it left it nothing.
fn tool_result(passes: Vec<Pass>, tool: &ToolSpec, after_others: bool) -> Toolpath {
    let notes = if passes.is_empty() && after_others {
        vec![format!(
            "the {} mm tool has nothing to cut: the tools before it reach everywhere it does",
            tool.diameter
        )]
    } else {
        Vec::new()
    };
    Toolpath {
        passes,
        dwell_s: 0.0,
        dwell_each_peck: false,
        warnings: Vec::new(),
        notes,
        powers: Vec::new(),
        also_at: Vec::new(),
        turning: None,
    }
}

/// A tool that cleared a region before: how near the walls its centre came, and how it went.
struct Earlier<'a> {
    tool: &'a ToolSpec,
    /// What it left on the walls, mm.
    left: f64,
    /// How far short of the walls its clearing stayed, mm: a region it did not fit at this
    /// distance it did not cut at all.
    fits: f64,
    /// Its raster's angle when it ran in lines and never round their ends.
    lines_at: Option<f64>,
    /// Its offset's flattening step, mm.
    step: f64,
}

impl<'a> Earlier<'a> {
    /// `tool`, cutting as `p` says, `left` short of the walls.
    fn of(tool: &'a ToolSpec, p: &PocketSpec, left: f64) -> Earlier<'a> {
        let lines = p.style == PocketStyle::Raster && p.edge_pass == EdgePass::None;
        Earlier {
            tool,
            left,
            fits: left,
            lines_at: lines.then_some(p.raster_angle_deg),
            step: p.step,
        }
    }
}

/// Clears one region with `tool` after the tools `before` it, going round the walls with
/// `last`, and adds the passes.
fn clear_region(
    region: &Region,
    tool: &ToolSpec,
    before: &[Earlier],
    last: bool,
    p: &PocketSpec,
    passes: &mut Vec<Pass>,
) -> Result<(), PocketError> {
    let r = tool.radius();
    // With a final pass the clearing stops that much short of the walls.
    let clear = p.allowance + p.final_pass;
    let spacing = tool.stepover_width;
    let edge = inset(&region.outer, &region.holes, r + clear, p.step);
    if edge.is_empty() {
        return Ok(()); // the tool does not fit
    }
    // What one depth cuts, in order: loops (innermost first, out to the edge) or raster runs
    // with a lap of the edge to clean the scallops off. The material is on the right for a climb
    // cut and on the left for a conventional one.
    let mut pieces: Vec<Piece> = Vec::new();
    let lap = |ring: Ring<Vec2>| {
        let island = signed_area(&ring) < 0.0;
        Piece::Closed(orient(ring.to_vec(), island, p.direction))
    };
    match p.style {
        PocketStyle::Offset => {
            pieces.extend(
                concentric_loops(&region.outer, &region.holes, clear, r, spacing, p.step)
                    .into_iter()
                    .map(lap),
            );
        }
        PocketStyle::Raster => {
            let round = || edge.iter().cloned().map(lap);
            if p.edge_pass == EdgePass::First {
                pieces.extend(round());
            }
            pieces.extend(
                raster_paths(&edge, p.raster_angle_deg, spacing)
                    .into_iter()
                    // The lap cuts a sliver at the rim, which is too short to go down along.
                    .filter(|run| p.edge_pass == EdgePass::None || can_ramp_on(run))
                    .map(Piece::Open),
            );
            if p.edge_pass == EdgePass::Last {
                pieces.extend(round());
            }
        }
    }
    if !before.is_empty() {
        let outlines: Vec<Ring<Vec2>> = region.loops().cloned().collect();
        let cleared: Vec<Cleared> = before
            .iter()
            .filter_map(|b| {
                let big = b.tool.radius();
                if b.fits > b.left
                    && inset(&region.outer, &region.holes, big + b.fits, b.step).is_empty()
                {
                    return None;
                }
                let way = inset(&region.outer, &region.holes, big + b.left, b.step);
                if way.is_empty() {
                    return None;
                }
                // A raster that never went round its ends is read as its lines alone; with a
                // final pass it also lapped the walls, which this leaves for the later tool to
                // go over again: more cutting, never less.
                if let Some(angle) = b.lines_at {
                    let lines = raster_paths(&way, angle, b.tool.stepover_width);
                    return Some(Cleared::by_lines(&lines, big, r));
                }
                Some(Cleared::by(&outlines, &way, big, b.left, r))
            })
            .collect();
        pieces = left_over(pieces, &cleared);
    }
    let mut prev = 0.0;
    for depth in depths_of(p.depth, tool.pass_depth, &p.passes) {
        // A piece whose ramp refuses (an angle too shallow for the point cap) is an error:
        // skipping it would cut the next depths and the final pass beside a slot that was
        // never ramped.
        let cut = stay_down(
            &pieces,
            -depth,
            -prev,
            ramp_angle(depth - prev, p.ramp_angle_deg, p.ramp_distance),
            &edge,
            1.5 * spacing,
        )
        .ok_or(PocketError::RampTooShallow)?;
        passes.extend(cut);
        prev = depth;
    }
    if p.final_pass > 0.0 && last {
        // Each wall once at full depth, in the cleared pocket beside it, starting where the
        // clearing ended: the tool goes straight there when it can, else down the cleared
        // part beside the wall.
        let walls = inset(&region.outer, &region.holes, r + p.allowance, p.step);
        let from = passes
            .last()
            .and_then(|ps| ps.moves.last())
            .map(|m| Vec2::new(m.to.x, m.to.y));
        // Where the clearing was kept out (a neck the final pass alone fits in), the wall is
        // lapped level by level first: at full depth in one go it would be a slot as deep as
        // the pocket.
        let reach = p.final_pass + r / 2.0 + p.step;
        let narrow: Vec<Piece> = walls
            .iter()
            .filter(|w| strays(w, true, edge.iter().map(|e| (&e[..], true)), reach))
            .cloned()
            .map(lap)
            .collect();
        if !narrow.is_empty() {
            let mut prev = 0.0;
            for depth in depths_of(p.depth, tool.pass_depth, &p.passes) {
                let angle = ramp_angle(depth - prev, p.ramp_angle_deg, p.ramp_distance);
                let cut = stay_down(&narrow, -depth, -prev, angle, &walls, 1.5 * spacing)
                    .ok_or(PocketError::RampTooShallow)?;
                passes.extend(cut);
                prev = depth;
            }
        }
        let mut laps: Vec<Piece> = walls.iter().cloned().map(lap).collect();
        if let (Some(from), Some(Piece::Closed(first))) = (from, laps.first_mut()) {
            *first = start_nearest(first, from);
        }
        // The laps' ramps are plunges (angle 0), which cannot refuse; the error is for
        // uniformity.
        let cut = stay_down(&laps, -p.depth, -p.depth, 0.0, &walls, 1.5 * spacing)
            .ok_or(PocketError::RampTooShallow)?;
        passes.extend(cut);
    }
    Ok(())
}

/// One piece of a pocket's cut at one depth: an open run or a closed loop.
#[derive(Debug, Clone)]
pub enum Piece {
    /// An open run of points, cut from its first to its last.
    Open(Vec<Vec2>),
    /// A closed loop, its first point not repeated at the end.
    Closed(Vec<Vec2>),
}

/// The most raster lines: a spacing finer than the area's extent over this many lines samples at
/// the cap rather than allocating a row per line without bound. A 0.15 mm step over 9.8 m.
const MAX_RASTER_LINES: usize = 1 << 16;

/// The most check points a link samples: a 0.25 mm step over 16 km. A link longer than that, or of
/// non-finite length, samples at the cap rather than looping `usize::MAX` times.
const MAX_LINK_STEPS: usize = 1 << 16;

/// Whether the tool centre is in `area` (loops, even-odd: an outline and its islands): inside an
/// odd number of them, or within 1 µm of one of their edges — a point on a loop counts as in, so
/// a move along the edge of the area, as a raster's join between rows is, stays in.
pub fn region_loops_contain(loops: &[Ring<Vec2>], q: Vec2) -> bool {
    // Even-odd over all loops of an offset shape.
    loops.iter().filter(|l| l.contains(q)).count() % 2 == 1
        || loops
            .iter()
            .any(|l| l.edges().any(|(a, b)| seg_dist(q, *a, *b) <= 1e-3))
}

/// Where the horizontal line at `y` is inside the area of `loops` (even-odd): its spans, from left
/// to right, each longer than 1e-6 mm.
pub(crate) fn scan_spans(loops: &[Ring<Vec2>], y: f64) -> Vec<(f64, f64)> {
    let mut xs = Vec::new();
    for l in loops {
        for (a, b) in l.edges() {
            if (a.y > y) != (b.y > y) {
                xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
            }
        }
    }
    xs.sort_by(f64::total_cmp);
    xs.chunks(2)
        .filter_map(|c| {
            let [x0, x1] = c else { return None };
            (x1 - x0 > 1e-6).then_some((*x0, *x1))
        })
        .collect()
}

/// Raster lines over the area inside `loops` (an offset shape's loops), at `angle_deg`,
/// `spacing` apart, joined into zig-zags where the link between line ends stays inside the area.
/// A spacing that is not positive or not finite gives no lines.
pub fn raster_paths(loops: &[Ring<Vec2>], angle_deg: f64, spacing: f64) -> Vec<Vec<Vec2>> {
    if spacing <= 0.0 || !spacing.is_finite() {
        return Vec::new();
    }
    let (c, s) = (
        det::cos(angle_deg.to_radians()),
        det::sin(angle_deg.to_radians()),
    );
    let rot = |q: Vec2| Vec2::new(q.x * c + q.y * s, -q.x * s + q.y * c); // into the raster frame
    let unrot = |q: Vec2| Vec2::new(q.x * c - q.y * s, q.x * s + q.y * c);
    let rl: Vec<Ring<Vec2>> = loops
        .iter()
        .map(|l| Ring::new(l.iter().map(|&q| rot(q)).collect()))
        .collect();
    let (ymin, ymax) = rl
        .iter()
        .flatten()
        .fold((f64::MAX, f64::MIN), |(a, b), q| (a.min(q.y), b.max(q.y)));
    if ymin >= ymax {
        return Vec::new();
    }
    let lines = ((((ymax - ymin) / spacing).ceil().max(1.0)).min(MAX_RASTER_LINES as f64)) as usize;
    let step = (ymax - ymin) / lines as f64;
    // The scanlines' heights, kept 1e-6 mm (1 nm) off the area's edges. An area thinner than that
    // inverts the range, which clamps to the top edge (`f64::clamp` panics on a min above its max).
    let ys: Vec<f64> = (0..=lines)
        .map(|k| (ymin + step * k as f64).max(ymin + 1e-6).min(ymax - 1e-6))
        .collect();
    // Segments per scanline (sorted by x), paired into the segments of the area.
    let mut rows: Vec<Vec<(f64, f64)>> = Vec::new();
    for &y in &ys {
        rows.push(scan_spans(&rl, y));
    }
    // Greedy zig-zag: start a path at the first unused segment of the lowest row; extend to an
    // overlapping segment on the next row if the link is inside.
    let mut used: Vec<Vec<bool>> = rows.iter().map(|r| vec![false; r.len()]).collect();
    // Looked at all along, not at a few places: a long link passes an island's corner between two
    // of them.
    let inside = |a: Vec2, b: Vec2| link_stays_in(&rl, a, b);
    let mut paths = Vec::new();
    for r0 in 0..rows.len() {
        for s0 in 0..rows.get(r0).map_or(0, Vec::len) {
            if used.get(r0).and_then(|u| u.get(s0)).is_some_and(|&v| v) {
                continue;
            }
            let mut path: Vec<Vec2> = Vec::new();
            let (mut r, mut si, mut left_to_right) = (r0, s0, true);
            while let Some(&(x0, x1)) = rows.get(r).and_then(|row| row.get(si)) {
                let Some(y) = ys.get(r).copied() else {
                    break;
                };
                if let Some(u) = used.get_mut(r).and_then(|u| u.get_mut(si)) {
                    *u = true;
                }
                let (a, b) = if left_to_right {
                    (Vec2::new(x0, y), Vec2::new(x1, y))
                } else {
                    (Vec2::new(x1, y), Vec2::new(x0, y))
                };
                path.push(a);
                path.push(b);
                let end = b;
                if r + 1 >= rows.len() {
                    break;
                }
                // The next row: an unused segment whose span covers the end we are at, and whose
                // link from our end stays inside the area along its whole length.
                let next_y = ys.get(r + 1).copied().unwrap_or_default();
                let next = (0..rows.get(r + 1).map_or(0, Vec::len)).find(|&j| {
                    let Some(&(u0, u1)) = rows.get(r + 1).and_then(|row| row.get(j)) else {
                        return false;
                    };
                    let unused = used.get(r + 1).and_then(|u| u.get(j)).is_none_or(|&v| !v);
                    let start_next = if left_to_right {
                        Vec2::new(u1, next_y)
                    } else {
                        Vec2::new(u0, next_y)
                    };
                    unused && end.x >= u0 - 1e-9 && end.x <= u1 + 1e-9 && inside(end, start_next)
                });
                match next {
                    Some(j) => {
                        r += 1;
                        si = j;
                        left_to_right = !left_to_right;
                    }
                    None => break,
                }
            }
            paths.push(path.into_iter().map(&unrot).collect());
        }
    }
    paths
}

/// One depth of a pocket: the first piece ramps in from `start_z`; each next piece is joined at
/// depth by a straight feed move when that move is at most `max_link` long and keeps the tool
/// centre in `area`, so the tool stays down. Otherwise the pass ends (the tool lifts) and the piece
/// starts a new pass with its own ramp. A loop is entered at its point nearest the tool; a run from
/// its nearer end. Each pass comes back simplified at 0.002 mm and built with [`Pass::cut`]. `None`
/// when a piece's own ramp refuses (an angle too shallow for the point cap): the caller treats that
/// as an error: a piece skipped here would leave the later depths and the final pass cutting beside
/// a slot that was never ramped.
pub fn stay_down(
    pieces: &[Piece],
    z: f64,
    start_z: f64,
    ramp_deg: f64,
    area: &[Ring<Vec2>],
    max_link: f64,
) -> Option<Vec<Pass>> {
    let mut passes: Vec<Pass> = Vec::new();
    let mut current: Vec<Vec3> = Vec::new();
    for piece in pieces {
        if let Some(&end) = current.last() {
            let from = Vec2::new(end.x, end.y);
            // The piece joined at depth: a loop entered at its point nearest the tool, a run
            // from its nearer end, its moves at `z`.
            let joined = match piece {
                Piece::Closed(ring) => {
                    let ring = start_nearest(ring, from);
                    ring.first()
                        .zip(ramp_closed(&ring, z, z, 0.0))
                        .map(|(&start, pts)| (pts, start))
                }
                Piece::Open(run) => {
                    let run: Vec<Vec2> = match (run.first(), run.last()) {
                        (Some(&a), Some(&b)) if b.dist(from) < a.dist(from) => {
                            run.iter().rev().copied().collect()
                        }
                        _ => run.clone(),
                    };
                    let start = run.first().copied().unwrap_or(from);
                    ramp_open(&run, z, z, 0.0).map(|pts| (pts, start))
                }
            };
            if let Some((pts, start)) = joined {
                if from.dist(start) <= max_link && link_stays_in(area, from, start) {
                    current.extend(pts);
                    continue;
                }
            }
            passes.push(Pass::cut(simplify(&current, 0.002)));
        }
        current = match piece {
            Piece::Closed(ring) => ramp_closed(ring, z, start_z, ramp_deg)?,
            Piece::Open(run) => ramp_open(run, z, start_z, ramp_deg)?,
        };
    }
    if !current.is_empty() {
        passes.push(Pass::cut(simplify(&current, 0.002)));
    }
    Some(passes)
}

/// `ring` turned to start at its point nearest `p`: anywhere along it, a new corner if need be. A
/// ring of fewer than two points is returned as it is; of two equally near points the first found
/// wins.
pub fn start_nearest(ring: &[Vec2], p: Vec2) -> Vec<Vec2> {
    let n = ring.len();
    if n < 2 {
        return ring.to_vec();
    }
    let first = ring.first().copied().unwrap_or_default();
    let mut best = (f64::MAX, 0usize, first);
    for (i, (a, b)) in ring.iter().zip(ring.iter().cycle().skip(1)).enumerate() {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 {
            (((p.x - a.x) * dx + (p.y - a.y) * dy) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = Vec2::new(a.x + dx * t, a.y + dy * t);
        let d = q.dist(p);
        if d < best.0 {
            best = (d, i, q);
        }
    }
    let (_, i, q) = best;
    // q, then round the ring from the corner after it back to the corner before it.
    let mut out = vec![q];
    for v in ring.iter().cycle().skip(i + 1).take(n) {
        if v.dist(q) > 1e-9 {
            out.push(*v);
        }
    }
    out
}

/// Whether the tool centre stays in `area` (loops, even-odd: an outline and its islands) along
/// the straight move from `a` to `b`, checked every 0.25 mm between the ends (the ends
/// themselves are not checked).
pub fn link_stays_in(area: &[Ring<Vec2>], a: Vec2, b: Vec2) -> bool {
    let steps = ((a.dist(b) / 0.25).ceil().min(MAX_LINK_STEPS as f64)).max(2.0) as usize;
    (1..steps).all(|i| {
        let t = i as f64 / steps as f64;
        let q = Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        region_loops_contain(area, q)
    })
}

#[cfg(test)]
mod tests {
    use cad_geom::det;
    use cad_geom::ring::Ring;
    use cad_values::{Vec2, Vec3};

    use super::{
        link_stays_in, pocket, pocket_after, pocket_tools, raster_paths, region_loops_contain,
        simplify, start_nearest, stay_down, CutOrder, Direction, EdgePass, Pass, Piece,
        PocketError, PocketSpec, PocketStyle, ToolSpec, Toolpath,
    };
    use crate::region::seg_dist;
    use crate::region::{distance_to_loops, Region};

    fn v2(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }
    fn v3(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }
    fn ring(pts: &[[f64; 2]]) -> Ring<Vec2> {
        Ring::new(pts.iter().map(|&[x, y]| v2(x, y)).collect())
    }

    /// A rectangle's loop, anticlockwise.
    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring<Vec2> {
        ring(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
    }
    fn rect_region() -> Vec<Region> {
        vec![Region {
            outer: rect(0.0, 0.0, 40.0, 20.0),
            holes: vec![],
        }]
    }
    /// A 40 x 20 plate with a 10 x 6 hole in it.
    fn plate_with_hole() -> Vec<Region> {
        vec![Region {
            outer: rect(0.0, 0.0, 40.0, 20.0),
            holes: vec![rect(15.0, 7.0, 25.0, 13.0)],
        }]
    }
    /// An end mill of diameter `d`: 2 mm a pass, the rest the default — its step-over, the
    /// default's 0.4 of its own diameter, is `d`'s.
    fn end_mill(d: f64) -> ToolSpec {
        ToolSpec {
            diameter: d,
            pass_depth: 2.0,
            stepover_width: 0.4 * d,
            ..ToolSpec::default()
        }
    }

    /// Whether a tool of radius `r` at height `z` covers `q`: some pass's move at `z` runs within
    /// `r` of it.
    fn covered(op: &Toolpath, q: Vec2, r: f64, z: f64) -> bool {
        op.passes.iter().any(|pass| {
            pass.moves.windows(2).any(|w| {
                (w[0].to.z - z).abs() < 1e-6 && (w[1].to.z - z).abs() < 1e-6 && {
                    let (a, b) = (&w[0].to, &w[1].to);
                    let (dx, dy) = (b.x - a.x, b.y - a.y);
                    let l2 = dx * dx + dy * dy;
                    let t = if l2 == 0.0 {
                        0.0
                    } else {
                        (((q.x - a.x) * dx + (q.y - a.y) * dy) / l2).clamp(0.0, 1.0)
                    };
                    let (ex, ey) = (q.x - a.x - t * dx, q.y - a.y - t * dy);
                    (ex * ex + ey * ey).sqrt() <= r + 1e-6
                }
            })
        })
    }

    fn check_pocket(style: PocketStyle) {
        let p = PocketSpec {
            tool: end_mill(6.0),
            depth: 3.0,
            style,
            ramp_angle_deg: 3.0,
            ..PocketSpec::default()
        };
        let op = pocket(&plate_with_hole(), &p).unwrap();
        let r = 3.0;
        let outer = rect(0.0, 0.0, 40.0, 20.0);
        let hole = rect(15.0, 7.0, 25.0, 13.0);
        let corners: Vec<Vec2> = outer.iter().chain(hole.iter()).copied().collect();
        let mut x = 0.25;
        while x < 40.0 {
            let mut y = 0.25;
            while y < 20.0 {
                let in_island = x > 15.0 && x < 25.0 && y > 7.0 && y < 13.0;
                // Inside corners of the walls stay rounded to the tool radius.
                let corner = corners
                    .iter()
                    .any(|c| det::hypot(x - c.x, y - c.y) < r * 1.0);
                if !in_island && !corner {
                    assert!(
                        covered(&op, v2(x, y), r, -3.0),
                        "{style:?}: floor point ({x}, {y}) left uncut"
                    );
                }
                y += 0.5;
            }
            x += 0.5;
        }
        // Never into the island or past the walls, anywhere along the moves
        // (checked every 0.05 mm, not just at the vertices).
        for pass in &op.passes {
            for w in pass.moves.windows(2) {
                let (a, b) = (&w[0].to, &w[1].to);
                let n = (det::hypot(b.x - a.x, b.y - a.y) / 0.05).ceil().max(1.0) as usize;
                for k in 0..=n {
                    let t = k as f64 / n as f64;
                    let q = v2(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
                    let d = distance_to_loops(q, &[outer.clone(), hole.clone()]);
                    assert!(
                        d >= r - 0.01,
                        "{style:?}: tool centre {d:.3} mm from a wall at {q:?}"
                    );
                    assert!(
                        !(q.x > 15.0 && q.x < 25.0 && q.y > 7.0 && q.y < 13.0),
                        "{style:?}: in the island at {q:?}"
                    );
                }
            }
        }
    }

    /// Two 30x30 squares, 40 mm apart.
    fn two_squares() -> Vec<Region> {
        vec![
            Region {
                outer: rect(0.0, 0.0, 30.0, 30.0),
                holes: vec![],
            },
            Region {
                outer: rect(70.0, 0.0, 100.0, 30.0),
                holes: vec![],
            },
        ]
    }

    /// Each pass's depth and which square it is in.
    fn levels_and_shapes(op: &Toolpath) -> Vec<(f64, bool)> {
        op.passes
            .iter()
            .map(|pass| {
                let deepest = pass.points().map(|q| -q.z).fold(0.0, f64::max);
                let right = pass.points().all(|q| q.x > 50.0);
                ((deepest * 1000.0).round() / 1000.0, right)
            })
            .collect()
    }

    fn assert_shape_by_shape(op: &Toolpath, levels: &[f64]) {
        let seen = levels_and_shapes(op);
        let first_right = seen.iter().position(|(_, r)| *r).unwrap();
        assert!(seen[first_right..].iter().all(|(_, r)| *r), "{seen:?}");
        for side in [false, true] {
            let depths: Vec<f64> = seen
                .iter()
                .filter(|(_, r)| *r == side)
                .map(|(d, _)| *d)
                .collect();
            assert!(depths.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
            for &level in levels {
                assert!(
                    depths.iter().any(|d| (d - level).abs() < 1e-6),
                    "level {level}: {seen:?}"
                );
            }
        }
    }

    /// Every pass stays at one depth once its ramp is done: the tool never lifts within a pass.
    fn stays_down(pass: &Pass) -> bool {
        let zs: Vec<f64> = pass.points().map(|q| q.z).collect();
        let z = zs.iter().copied().fold(f64::MAX, f64::min);
        let down = zs.iter().position(|&q| (q - z).abs() < 1e-9).unwrap();
        zs[down..].iter().all(|&q| (q - z).abs() < 1e-9)
    }

    /// The distance from `p` to the segment `a`..=`b`, clamped to the segment's ends (the same
    /// helper `curve.rs`'s tests carry).
    fn dist_to_segment(p: Vec3, a: Vec3, b: Vec3) -> f64 {
        let (dx, dy, dz) = (b.x - a.x, b.y - a.y, b.z - a.z);
        let l2 = dx * dx + dy * dy + dz * dz;
        let t = if l2 == 0.0 {
            0.0
        } else {
            (((p.x - a.x) * dx + (p.y - a.y) * dy + (p.z - a.z) * dz) / l2).clamp(0.0, 1.0)
        };
        let (ex, ey, ez) = (p.x - a.x - t * dx, p.y - a.y - t * dy, p.z - a.z - t * dz);
        (ex * ex + ey * ey + ez * ez).sqrt()
    }

    /// A circle as a polygon sampled every 0.15 mm, as sketch regions are.
    fn circle_region(c: Vec2, r: f64) -> Region {
        let n = ((2.0 * std::f64::consts::PI * r) / 0.15).ceil() as usize;
        let outer = (0..n)
            .map(|i| {
                let a = i as f64 / n as f64 * 2.0 * std::f64::consts::PI;
                v2(c.x + r * det::cos(a), c.y + r * det::sin(a))
            })
            .collect();
        Region {
            outer: Ring::new(outer),
            holes: vec![],
        }
    }

    /// Two Euro hinge cups (Ø35, 13 deep) pocketed with a 1/4 in end mill.
    fn two_cups() -> Toolpath {
        let tool = ToolSpec {
            diameter: 6.35,
            pass_depth: 1.5,
            stepover_width: 0.4 * 6.35,
            ..ToolSpec::default()
        };
        let p = PocketSpec {
            tool,
            depth: 13.0,
            ..PocketSpec::default()
        };
        pocket(
            &[
                circle_region(v2(39.85, 88.9), 17.5),
                circle_region(v2(39.85, 643.1), 17.5),
            ],
            &p,
        )
        .unwrap()
    }

    #[test]
    fn region_loops_contain_counts_islands_even_odd_and_the_one_micrometre_band() {
        // Hand-checked: the 4x4 square with a 2x2 island inside it. Inside the square and
        // outside the island: in. Inside both (the island): out — two loops, even. Within 1 µm
        // of an edge: in whatever the ray test says, so a move along the edge stays in; further
        // off, out.
        let area = vec![
            ring(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
            ring(&[[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]]),
        ];
        assert!(
            region_loops_contain(&area, v2(2.0, 2.0)),
            "inside the square, off the island"
        );
        assert!(
            !region_loops_contain(&area, v2(5.0, 5.0)),
            "inside the island: even-odd says out"
        );
        assert!(
            !region_loops_contain(&area, v2(12.0, 5.0)),
            "outside the square"
        );
        assert!(
            region_loops_contain(&area, v2(5.0, 0.0)),
            "on the bottom edge"
        );
        assert!(
            region_loops_contain(&area, v2(5.0, -0.0005)),
            "half a micrometre off the edge: in"
        );
        assert!(
            !region_loops_contain(&area, v2(5.0, -0.002)),
            "two micrometres off the edge: out"
        );
    }

    #[test]
    fn raster_zigzags_a_square_into_one_path() {
        // Hand-checked: the 4x4 square at spacing 2 takes three scanlines (y at 1 nm, 2 and
        // 4−1 nm), each one segment (0..4); the links between the rows run along the square's
        // own edges, which the 1 µm band keeps inside, so all three join into one zig-zag of
        // six points.
        let area = vec![ring(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]])];
        let paths = raster_paths(&area, 0.0, 2.0);
        assert_eq!(paths.len(), 1, "three rows, one segment each, one zig-zag");
        assert_eq!(
            paths[0],
            vec![
                v2(0.0, 1e-6),
                v2(4.0, 1e-6),
                v2(4.0, 2.0),
                v2(0.0, 2.0),
                v2(0.0, 4.0 - 1e-6),
                v2(4.0, 4.0 - 1e-6),
            ]
        );
    }

    #[test]
    fn raster_breaks_its_zigzag_at_an_island() {
        // Hand-checked: the 10x10 square with a 2x2 hole (4..6 by 4..6) at spacing 2.5 takes
        // five scanlines; the middle one (y=5) cuts the hole in two, (0..4) and (6..10). The
        // first zig-zag joins the lowest two rows and the hole's left segment, then cannot link
        // over the hole to the right-hand segments (the link's sample points fall inside the
        // hole), so it ends at (4, 5). The hole's right segment starts a second zig-zag that
        // joins the top two rows.
        let area = vec![
            ring(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
            ring(&[[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]]),
        ];
        let paths = raster_paths(&area, 0.0, 2.5);
        assert_eq!(
            paths.len(),
            2,
            "the hole breaks the raster into two zig-zags"
        );
        assert_eq!(
            paths[0],
            vec![
                v2(0.0, 1e-6),
                v2(10.0, 1e-6),
                v2(10.0, 2.5),
                v2(0.0, 2.5),
                v2(0.0, 5.0),
                v2(4.0, 5.0),
            ]
        );
        assert_eq!(
            paths[1],
            vec![
                v2(6.0, 5.0),
                v2(10.0, 5.0),
                v2(10.0, 7.5),
                v2(0.0, 7.5),
                v2(0.0, 10.0 - 1e-6),
                v2(10.0, 10.0 - 1e-6),
            ]
        );
    }

    #[test]
    fn raster_refuses_a_spacing_it_cannot_use() {
        // New: a spacing that is not positive or not finite gives no lines; so does an area with no
        // extent.
        let area = vec![ring(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]])];
        assert!(raster_paths(&area, 0.0, 0.0).is_empty());
        assert!(raster_paths(&area, 0.0, -1.0).is_empty());
        assert!(raster_paths(&area, 0.0, f64::NAN).is_empty());
        assert!(raster_paths(&area, 0.0, f64::INFINITY).is_empty());
        assert!(raster_paths(&[], 0.0, 1.0).is_empty());
    }

    #[test]
    fn start_nearest_turns_a_ring_to_its_point_near_the_tool() {
        // Hand-checked: on the 4x4 square, the point nearest (5, 2) is (4, 2) on the right
        // edge; the ring turns to start there, the new corner kept and the corners after it
        // following round.
        let square = [v2(0.0, 0.0), v2(4.0, 0.0), v2(4.0, 4.0), v2(0.0, 4.0)];
        assert_eq!(
            start_nearest(&square, v2(5.0, 2.0)),
            vec![
                v2(4.0, 2.0),
                v2(4.0, 4.0),
                v2(0.0, 4.0),
                v2(0.0, 0.0),
                v2(4.0, 0.0)
            ]
        );
        // Of two equally near points the first found wins: on this square listed from (4, 0),
        // (0.5, 0.5) is 0.5 from both the left edge's foot (0, 0.5) and the bottom edge's foot
        // (0.5, 0); the left edge comes first.
        let turned = [v2(4.0, 0.0), v2(4.0, 4.0), v2(0.0, 4.0), v2(0.0, 0.0)];
        assert_eq!(
            start_nearest(&turned, v2(0.5, 0.5)),
            vec![
                v2(0.0, 0.5),
                v2(0.0, 0.0),
                v2(4.0, 0.0),
                v2(4.0, 4.0),
                v2(0.0, 4.0)
            ]
        );
        // A ring of fewer than two points is returned as it is.
        assert_eq!(
            start_nearest(&[v2(1.0, 2.0)], v2(0.0, 0.0)),
            vec![v2(1.0, 2.0)]
        );
        assert!(start_nearest(&[], v2(0.0, 0.0)).is_empty());
    }

    #[test]
    fn link_stays_in_checks_the_whole_move_and_the_one_micrometre_band() {
        // Hand-checked: the 10x10 square with a 2x2 island (4..6 by 4..6).
        let area = vec![
            ring(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
            ring(&[[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]]),
        ];
        assert!(
            link_stays_in(&area, v2(1.0, 1.0), v2(3.0, 3.0)),
            "a short diagonal stays in"
        );
        assert!(
            link_stays_in(&area, v2(1.0, 3.0), v2(9.0, 3.0)),
            "below the island"
        );
        assert!(
            !link_stays_in(&area, v2(1.0, 5.0), v2(9.0, 5.0)),
            "through the island"
        );
        assert!(
            !link_stays_in(&area, v2(1.0, 1.0), v2(11.0, 1.0)),
            "out of the square"
        );
        assert!(
            link_stays_in(&area, v2(0.0, 1.0), v2(0.0, 9.0)),
            "along the left edge: the band keeps it in"
        );
        // A link of non-finite length samples at the cap and fails rather than looping `usize::MAX`
        // times.
        assert!(!link_stays_in(&area, v2(0.0, 0.0), v2(f64::INFINITY, 0.0)));
    }

    #[test]
    fn stay_down_joins_two_loops_at_depth_when_the_link_is_allowed() {
        // Two 4x4 loops, 10 mm apart, in a 20x10 area, at depth -2 with no ramp: the link from
        // the first loop's end (0, 0) to the second's nearest point (10, 0) is 10 mm, within
        // max_link and inside the area, so both loops come back as one pass, every point at
        // depth.
        let a = Piece::Closed(vec![v2(0.0, 0.0), v2(4.0, 0.0), v2(4.0, 4.0), v2(0.0, 4.0)]);
        let b = Piece::Closed(vec![
            v2(10.0, 0.0),
            v2(14.0, 0.0),
            v2(14.0, 4.0),
            v2(10.0, 4.0),
        ]);
        let area = vec![ring(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]])];
        let passes = stay_down(&[a, b], -2.0, 0.0, 0.0, &area, 10.0)
            .expect("a zero angle is a plunge, which never refuses");
        assert_eq!(passes.len(), 1, "the link stays down: one pass");
        assert_eq!(passes[0].start(), Some(v3(0.0, 0.0, -2.0)));
        assert!(
            passes[0].points().all(|q| (q.z + 2.0).abs() < 1e-12),
            "every point of the joined pass is at depth: {:?}",
            passes[0]
        );
        assert!(
            passes[0]
                .points()
                .any(|q| (q.x - 10.0).abs() < 1e-9 && (q.y).abs() < 1e-9),
            "the second loop's entered point (10, 0) is in the pass: {:?}",
            passes[0]
        );
    }

    #[test]
    fn stay_down_lifts_when_the_link_is_too_long() {
        // The same two loops with max_link 5: the 10 mm link is refused, so the first loop is
        // one pass and the second starts its own pass at its own first point.
        let a = Piece::Closed(vec![v2(0.0, 0.0), v2(4.0, 0.0), v2(4.0, 4.0), v2(0.0, 4.0)]);
        let b = Piece::Closed(vec![
            v2(10.0, 0.0),
            v2(14.0, 0.0),
            v2(14.0, 4.0),
            v2(10.0, 4.0),
        ]);
        let area = vec![ring(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]])];
        let passes = stay_down(&[a, b], -2.0, 0.0, 0.0, &area, 5.0)
            .expect("a zero angle is a plunge, which never refuses");
        assert_eq!(
            passes.len(),
            2,
            "the link is too long: the tool lifts between the loops"
        );
        assert_eq!(passes[0].start(), Some(v3(0.0, 0.0, -2.0)));
        assert_eq!(passes[1].start(), Some(v3(10.0, 0.0, -2.0)));
    }

    #[test]
    fn stay_down_never_links_across_an_island() {
        // A closed loop's ramp returns the tool to the ring's first point, so the first loop [(0,
        // 3) .. (0, 4)] ends at (0, 3) — not at its last listed point. The second loop's nearest
        // point to (0, 3) is its vertex (16, 3), 16 mm away, within max_link; but the link (0,
        // 3)..(16, 3) runs through the island at (7..9, 2..4) — 1 mm clear of its top and bottom
        // edges, so the points inside the island are held by two loops and the even-odd count
        // refuses the link (a point within 1 µm of an edge would count as in, so the island must
        // not be grazed). The two loops are separate passes: the second restarts at its own
        // ring[0], (16, 3).
        let a = Piece::Closed(vec![v2(0.0, 3.0), v2(4.0, 3.0), v2(4.0, 4.0), v2(0.0, 4.0)]);
        let b = Piece::Closed(vec![
            v2(16.0, 3.0),
            v2(20.0, 3.0),
            v2(20.0, 5.0),
            v2(16.0, 5.0),
        ]);
        let area = vec![
            ring(&[[0.0, 0.0], [24.0, 0.0], [24.0, 12.0], [0.0, 12.0]]),
            ring(&[[7.0, 2.0], [9.0, 2.0], [9.0, 4.0], [7.0, 4.0]]),
        ];
        let passes = stay_down(&[a, b], -2.0, 0.0, 0.0, &area, 20.0)
            .expect("a zero angle is a plunge, which never refuses");
        assert_eq!(passes.len(), 2, "the island refuses the link");
        assert_eq!(passes[0].start(), Some(v3(0.0, 3.0, -2.0)));
        assert_eq!(passes[1].start(), Some(v3(16.0, 3.0, -2.0)));
    }

    #[test]
    fn stay_down_joins_open_runs_from_their_nearer_end() {
        // Two open runs at depth, no ramp. Hand-checked: the first run (0, 0)..(4, 0) plunges
        // to depth; the second run (8, 0)..(8, 4) is entered at its nearer end (8, 0) — 4 mm
        // from the previous end (4, 0), against 5.66 mm to (8, 4) — so it keeps its own order.
        // The link is 4 mm, within max_link, and runs along the area's bottom edge, which the
        // 1 µm band keeps in. The whole pass is asserted: simplify drops the collinear (4, 0),
        // and the sequence proves the entry end, which either end's presence alone cannot.
        let a = Piece::Open(vec![v2(0.0, 0.0), v2(4.0, 0.0)]);
        let b = Piece::Open(vec![v2(8.0, 0.0), v2(8.0, 4.0)]);
        let area = vec![ring(&[[0.0, 0.0], [12.0, 0.0], [12.0, 8.0], [0.0, 8.0]])];
        let passes = stay_down(&[a, b], -2.0, 0.0, 0.0, &area, 5.0)
            .expect("a zero angle is a plunge, which never refuses");
        assert_eq!(passes.len(), 1, "the link stays down");
        assert_eq!(
            passes[0],
            Pass::cut(vec![
                v3(0.0, 0.0, -2.0),
                v3(8.0, 0.0, -2.0),
                v3(8.0, 4.0, -2.0)
            ]),
            "the run is entered at its nearer end (8, 0), in its own order: {:?}",
            passes[0]
        );
        // The nearer end wins: the previous pass ends at (8, 3.9), 0.1 mm from the run's end
        // (8, 4) and 3.9 mm from (8, 0), so the run is reversed and entered at (8, 4): after
        // (8, 3.9) comes (8, 4), then (8, 0).
        let prev = Piece::Open(vec![v2(0.0, 4.0), v2(8.0, 3.9)]);
        let run = Piece::Open(vec![v2(8.0, 0.0), v2(8.0, 4.0)]);
        let passes = stay_down(&[prev, run], -2.0, 0.0, 0.0, &area, 5.0)
            .expect("a zero angle is a plunge, which never refuses");
        assert_eq!(passes.len(), 1);
        assert_eq!(
            passes[0],
            Pass::cut(vec![
                v3(0.0, 4.0, -2.0),
                v3(8.0, 3.9, -2.0),
                v3(8.0, 4.0, -2.0),
                v3(8.0, 0.0, -2.0),
            ]),
            "the run is reversed and entered at its nearer end (8, 4): {:?}",
            passes[0]
        );
    }

    // The tests below hold the points, the counts and the covered areas of cuts proved on a real
    // machine: the offsets, raster, stay-down links and simplify must reproduce them.

    #[test]
    fn pocket_offset_clears_around_an_island() {
        check_pocket(PocketStyle::Offset);
    }

    #[test]
    fn pocket_raster_clears_around_an_island() {
        check_pocket(PocketStyle::Raster);
    }

    #[test]
    fn pocket_raster_at_an_angle_also_clears() {
        let p = PocketSpec {
            tool: end_mill(4.0),
            depth: 1.0,
            style: PocketStyle::Raster,
            raster_angle_deg: 30.0,
            ..PocketSpec::default()
        };
        let op = pocket(&rect_region(), &p).unwrap();
        let mut x = 2.0;
        while x <= 38.0 {
            let mut y = 2.0;
            while y <= 18.0 {
                assert!(covered(&op, v2(x, y), 2.0, -1.0), "({x}, {y}) uncut");
                y += 0.5;
            }
            x += 0.5;
        }
    }

    #[test]
    fn pocket_final_pass_clears_short_of_the_walls_then_laps_them_at_full_depth() {
        for style in [PocketStyle::Offset, PocketStyle::Raster] {
            let p = PocketSpec {
                tool: end_mill(4.0),
                depth: 4.0,
                style,
                ramp_angle_deg: 0.0,
                final_pass: 0.3,
                ..PocketSpec::default()
            };
            let op = pocket(&plate_with_hole(), &p).unwrap();
            let walls = vec![rect(0.0, 0.0, 40.0, 20.0), rect(15.0, 7.0, 25.0, 13.0)];
            let nearest = |pass: &Pass| {
                pass.points()
                    .map(|q| distance_to_loops(v2(q.x, q.y), &walls))
                    .fold(f64::MAX, f64::min)
            };
            // The laps of the walls come last: the outside and the island, each once.
            let finals: Vec<&Pass> = op
                .passes
                .iter()
                .rev()
                .take_while(|pass| (nearest(pass) - 2.0).abs() < 0.01)
                .collect();
            assert!(
                !finals.is_empty(),
                "{style:?}: the walls are lapped at the tool's radius"
            );
            let lapped: usize = finals
                .iter()
                .map(|pass| {
                    pass.moves
                        .windows(2)
                        .filter(|w| det::hypot(w[0].to.x - w[1].to.x, w[0].to.y - w[1].to.y) > 1e-6)
                        .count()
                })
                .sum();
            assert!(lapped > 0);
            for pass in &finals {
                assert!(
                    pass.points().all(|q| (q.z + 4.0).abs() < 1e-9),
                    "{style:?}: the final laps are at full depth"
                );
            }
            // Both walls are in the final laps.
            let pts: Vec<Vec3> = finals
                .iter()
                .flat_map(|pass| pass.points().copied())
                .collect();
            assert!(
                pts.iter().any(|q| q.x < 5.0)
                    && pts
                        .iter()
                        .any(|q| q.x > 12.0 && q.x < 28.0 && q.y > 4.0 && q.y < 16.0),
                "{style:?}"
            );
            // Everything before them stays 0.3 mm further off.
            for pass in &op.passes[..op.passes.len() - finals.len()] {
                assert!(
                    nearest(pass) > 2.3 - 0.01,
                    "{style:?}: the clearing came {:.3} mm from a wall",
                    nearest(pass)
                );
            }
        }
    }

    /// Where the clearing can't go (a narrow neck between two wide places), the walls' lap is cut
    /// level by level first; a pocket cleared all the way round gets the one lap.
    #[test]
    fn pocket_final_pass_cuts_a_narrow_neck_level_by_level() {
        let outline = |half: f64| Region {
            outer: Ring::new(vec![
                v2(0.0, 0.0),
                v2(40.0, 0.0),
                v2(40.0, 20.0 - half),
                v2(70.0, 20.0 - half),
                v2(70.0, 0.0),
                v2(110.0, 0.0),
                v2(110.0, 40.0),
                v2(70.0, 40.0),
                v2(70.0, 20.0 + half),
                v2(40.0, 20.0 + half),
                v2(40.0, 40.0),
                v2(0.0, 40.0),
            ]),
            holes: Vec::new(),
        };
        let middle = v2(55.0, 20.0);
        for style in [PocketStyle::Offset, PocketStyle::Raster] {
            for ramp_angle_deg in [0.0, 3.0] {
                for (half, narrow) in [(3.25, true), (8.0, false)] {
                    let p = PocketSpec {
                        tool: end_mill(6.0),
                        depth: 18.0,
                        style,
                        ramp_angle_deg,
                        final_pass: 0.5,
                        ..PocketSpec::default()
                    };
                    let op = pocket(&[outline(half)], &p).unwrap();
                    let mut at = 0.0_f64;
                    for pass in &op.passes {
                        let pts: Vec<Vec3> = pass.points().copied().collect();
                        let here = pts
                            .iter()
                            .zip(pts.iter().skip(1))
                            .filter(|(a, b)| {
                                seg_dist(middle, v2(a.x, a.y), v2(b.x, b.y)) < half - 2.9
                            })
                            .map(|(a, b)| a.z.min(b.z))
                            .fold(0.0, f64::min);
                        assert!(
                            here >= at - p.tool.pass_depth - 1e-6,
                            "{style:?} {half} {ramp_angle_deg}: from {at} to {here}"
                        );
                        at = at.min(here);
                    }
                    assert!((at + 18.0).abs() < 1e-6, "{style:?} {half}: cut to {at}");
                    // The walls' own line is gone round at full depth only, unless it is narrow.
                    let high = op.passes.iter().flat_map(Pass::points).any(|q| {
                        q.z > -17.0
                            && q.z < -1.0
                            && (q.y - (20.0 - half + 3.0)).abs() < 0.01
                            && (q.x - 55.0).abs() < 15.5
                    });
                    assert_eq!(high, narrow, "{style:?} {half} {ramp_angle_deg}");
                }
            }
        }
    }

    #[test]
    fn pocket_final_pass_must_be_less_than_the_radius() {
        let base = PocketSpec {
            tool: end_mill(4.0),
            depth: 2.0,
            final_pass: 0.3,
            ..PocketSpec::default()
        };
        assert!(pocket(&rect_region(), &base).is_ok());
        let too_wide = pocket(
            &rect_region(),
            &PocketSpec {
                final_pass: 2.0,
                ..base.clone()
            },
        )
        .unwrap_err();
        assert_eq!(too_wide, PocketError::FinalPassTooWide);
        assert_eq!(
            too_wide.to_string(),
            "pocket: the final pass must be less than the tool's radius"
        );
        let negative = pocket(
            &rect_region(),
            &PocketSpec {
                final_pass: -0.1,
                ..base
            },
        )
        .unwrap_err();
        assert_eq!(negative, PocketError::FinalPassNegative);
        assert_eq!(
            negative.to_string(),
            "pocket: the final pass can't be negative"
        );
    }

    /// Every lap, the final pass and the one round an island included, turns the other way for a
    /// conventional cut: climb runs counter-clockwise in a pocket and clockwise round an island.
    #[test]
    fn a_conventional_pocket_runs_every_lap_the_other_way() {
        let region = vec![Region {
            outer: rect(0.0, 0.0, 60.0, 60.0),
            holes: vec![rect(25.0, 25.0, 35.0, 35.0)],
        }];
        // The turn of each wall's final lap, which is a pass of its own or the end of one: the
        // area its moves at full depth sweep about the pocket's middle.
        // With a final pass the laps before it stop short of the walls: it alone is measured.
        let sweep = |style, direction, final_pass| {
            let p = PocketSpec {
                tool: end_mill(6.0),
                style,
                direction,
                final_pass,
                ramp_angle_deg: 0.0,
                ..PocketSpec::default()
            };
            let t = pocket(&region, &p).unwrap();
            // Along the outer wall (the tool centre 3 mm in) and along the island (3 mm out).
            let along = |near: &dyn Fn(Vec2) -> bool| -> f64 {
                t.passes
                    .iter()
                    .flat_map(|ps| ps.moves.windows(2))
                    .map(|w| {
                        (
                            Vec2::new(w[0].to.x, w[0].to.y),
                            Vec2::new(w[1].to.x, w[1].to.y),
                        )
                    })
                    .filter(|(a, b)| near(*a) && near(*b))
                    .map(|(a, b)| (a.x - 30.0) * (b.y - 30.0) - (b.x - 30.0) * (a.y - 30.0))
                    .sum()
            };
            let off = |q: Vec2| (q.x - 30.0).abs().max((q.y - 30.0).abs());
            (
                along(&|q| (off(q) - 27.0).abs() < 1e-3),
                along(&|q| (off(q) - 8.0).abs() < 1e-3),
            )
        };
        for style in [PocketStyle::Offset, PocketStyle::Raster] {
            for last in [0.0, 0.5] {
                let (wall, island) = sweep(style, Direction::Climb, last);
                assert!(
                    wall > 0.0 && island < 0.0,
                    "{style:?} {last}: {wall} {island}"
                );
                let (wall, island) = sweep(style, Direction::Conventional, last);
                assert!(
                    wall < 0.0 && island > 0.0,
                    "{style:?} {last}: {wall} {island}"
                );
            }
        }
    }

    #[test]
    fn pocket_too_small_for_the_tool_is_an_error() {
        let tiny = vec![Region {
            outer: rect(0.0, 0.0, 4.0, 4.0),
            holes: vec![],
        }];
        let p = PocketSpec {
            tool: end_mill(6.0),
            ..PocketSpec::default()
        };
        let err = pocket(&tiny, &p).unwrap_err();
        assert_eq!(err, PocketError::ToolTooLarge);
        assert_eq!(
            err.to_string(),
            "pocket: the tool is too large for every selected area"
        );
    }

    #[test]
    fn a_ramp_too_shallow_to_reach_depth_is_an_error() {
        // A 50 mm square, the default 3.175 mm tool, a 1e-9° ramp with a 0.5 mm final pass. Before
        // this the clearing's ramps were refused and dropped, and the operation returned one
        // 5-point lap at z = -3 beside a slot that was never cut — and with no final pass it read
        // as the tool not fitting.
        let region = vec![Region {
            outer: rect(0.0, 0.0, 50.0, 50.0),
            holes: vec![],
        }];
        let err = pocket(
            &region,
            &PocketSpec {
                ramp_angle_deg: 1e-9,
                final_pass: 0.5,
                ..PocketSpec::default()
            },
        )
        .unwrap_err();
        assert_eq!(err, PocketError::RampTooShallow);
        assert_eq!(
            err.to_string(),
            "pocket: the ramp angle is too shallow to reach depth"
        );
        // Without the final pass the same refusal, where the old skip read as the tool not
        // fitting.
        let err = pocket(
            &region,
            &PocketSpec {
                ramp_angle_deg: 1e-9,
                ..PocketSpec::default()
            },
        )
        .unwrap_err();
        assert_eq!(err, PocketError::RampTooShallow);
    }

    #[test]
    fn a_bad_allowance_or_step_is_refused() {
        let err = pocket(
            &rect_region(),
            &PocketSpec {
                allowance: f64::NAN,
                ..PocketSpec::default()
            },
        )
        .unwrap_err();
        assert_eq!(err, PocketError::AllowanceNotFinite);
        assert_eq!(err.to_string(), "pocket: the allowance must be finite");
        for step in [f64::INFINITY, 0.0, -1.0] {
            let err = pocket(
                &rect_region(),
                &PocketSpec {
                    step,
                    ..PocketSpec::default()
                },
            )
            .unwrap_err();
            assert_eq!(err, PocketError::StepNotPositive);
            assert_eq!(
                err.to_string(),
                "pocket: the step must be positive and finite"
            );
        }
    }

    #[test]
    fn a_tool_the_operation_cannot_cut_with_is_refused() {
        // The checks are negated comparisons, so a NaN is refused too, and each carries
        // `is_finite`, so an infinity is refused too (`> 0.0` alone let an infinite diameter or
        // pass depth through, and `profile()` returned `Ok` with no passes and `pocket()` said "the
        // tool is too large"). (The 0.05–0.95 step-over fraction is a tool-kind check the feature
        // crate's tool makes; here the step-over is a width.)
        let cases: Vec<(ToolSpec, &str)> = vec![
            (
                ToolSpec {
                    diameter: 0.0,
                    ..ToolSpec::default()
                },
                "pocket: tool diameter must be positive",
            ),
            (
                ToolSpec {
                    diameter: f64::INFINITY,
                    ..ToolSpec::default()
                },
                "pocket: tool diameter must be positive",
            ),
            (
                ToolSpec {
                    feed: f64::NAN,
                    ..ToolSpec::default()
                },
                "pocket: feeds must be positive",
            ),
            (
                ToolSpec {
                    plunge_feed: -1.0,
                    ..ToolSpec::default()
                },
                "pocket: feeds must be positive",
            ),
            (
                ToolSpec {
                    feed: f64::INFINITY,
                    ..ToolSpec::default()
                },
                "pocket: feeds must be positive",
            ),
            (
                ToolSpec {
                    plunge_feed: f64::INFINITY,
                    ..ToolSpec::default()
                },
                "pocket: feeds must be positive",
            ),
            (
                ToolSpec {
                    pass_depth: 0.0,
                    ..ToolSpec::default()
                },
                "pocket: pass depth must be positive",
            ),
            (
                ToolSpec {
                    pass_depth: f64::INFINITY,
                    ..ToolSpec::default()
                },
                "pocket: pass depth must be positive",
            ),
            (
                ToolSpec {
                    stepover_width: 0.0,
                    ..ToolSpec::default()
                },
                "pocket: step-over width must be positive, finite and no more than the tool's diameter",
            ),
            (
                ToolSpec {
                    stepover_width: 10.0,
                    ..ToolSpec::default()
                },
                "pocket: step-over width must be positive, finite and no more than the tool's diameter",
            ),
            (
                ToolSpec {
                    stepover_width: f64::INFINITY,
                    ..ToolSpec::default()
                },
                "pocket: step-over width must be positive, finite and no more than the tool's diameter",
            ),
        ];
        for (tool, message) in cases {
            let err = pocket(
                &rect_region(),
                &PocketSpec {
                    tool: tool.clone(),
                    ..PocketSpec::default()
                },
            )
            .unwrap_err();
            assert!(
                matches!(err, PocketError::Tool(_)),
                "tool {tool:?} is a tool refusal"
            );
            assert_eq!(err.to_string(), message, "tool {tool:?}");
        }
    }

    #[test]
    fn a_pocket_of_several_shapes_finishes_each_before_the_next() {
        for style in [PocketStyle::Offset, PocketStyle::Raster] {
            let p = PocketSpec {
                tool: end_mill(6.0),
                depth: 6.0,
                style,
                ramp_angle_deg: 0.0,
                ..PocketSpec::default()
            };
            assert_shape_by_shape(&pocket(&two_squares(), &p).unwrap(), &[2.0, 4.0, 6.0]);
        }
    }

    #[test]
    fn a_raster_pocket_zigzags_and_laps_its_edge_without_lifting() {
        let p = PocketSpec {
            tool: end_mill(6.0),
            depth: 6.0,
            style: PocketStyle::Raster,
            ramp_angle_deg: 3.0,
            ..PocketSpec::default()
        };
        let op = pocket(&rect_region(), &p).unwrap();
        assert_eq!(
            op.passes.len(),
            3,
            "one pass a depth: the raster, then the edge lap, joined"
        );
        assert!(op.passes.iter().all(stays_down));
        // The pass ends with the edge lap: back where the lap began, on the tool-radius inset
        // (3 mm).
        let last = *op.passes[0].points().last().unwrap();
        assert!(
            last.x < 3.0 + 1e-6
                || last.x > 37.0 - 1e-6
                || last.y < 3.0 + 1e-6
                || last.y > 17.0 - 1e-6,
            "{last:?}"
        );
    }

    /// A raster's first line in a round pocket is a sliver at the rim, too short to ramp on. The
    /// tool still goes into the material no steeper than asked, at every angle of the lines.
    #[test]
    fn a_round_raster_pocket_never_goes_in_steeper_than_its_ramp() {
        let steepest = det::tan(3f64.to_radians());
        // Where the first line falls against the rim goes by the pocket's size.
        for (size, angle) in (0..12).flat_map(|k| [(k, 0.0), (k, 17.0)]) {
            let radius = 18.0 + 0.2 * f64::from(size);
            let outer = (0..120)
                .map(|k| det::sin_cos((f64::from(k) * 3.0).to_radians()))
                .map(|(s, c)| [30.0 + radius * c, 30.0 + radius * s])
                .collect::<Vec<_>>();
            let region = Region {
                outer: ring(&outer),
                holes: vec![],
            };
            let p = PocketSpec {
                tool: end_mill(6.0),
                depth: 2.0,
                style: PocketStyle::Raster,
                raster_angle_deg: angle,
                ramp_angle_deg: 3.0,
                ..PocketSpec::default()
            };
            let op = pocket(std::slice::from_ref(&region), &p).unwrap();
            // The tool comes down to the first point of each pass: at the top, or at a depth cut.
            let starts = op.passes.iter().filter_map(|q| q.moves.first());
            assert!(
                starts.clone().all(|m| m.to.z >= -1e-9),
                "{radius} {angle}: {:?}",
                starts.map(|m| m.to).collect::<Vec<_>>()
            );
            for w in op.passes.iter().flat_map(|q| q.moves.windows(2)) {
                let (a, b) = (w[0].to, w[1].to);
                let run = det::hypot(b.x - a.x, b.y - a.y);
                assert!(
                    a.z - b.z <= run * steepest * 1.01 + 0.002,
                    "{radius} {angle}: {a:?} to {b:?}"
                );
            }
        }
    }

    #[test]
    fn an_offset_pocket_steps_out_loop_to_loop_at_depth_without_lifting() {
        let p = PocketSpec {
            tool: end_mill(6.0),
            depth: 2.0,
            ramp_angle_deg: 3.0,
            ..PocketSpec::default()
        };
        let op = pocket(&rect_region(), &p).unwrap();
        assert_eq!(
            op.passes.len(),
            1,
            "one depth, one continuous pass: no lift between loops"
        );
        // Once the ramp reaches depth it stays there to the end of the pass.
        let zs: Vec<f64> = op.passes[0].points().map(|q| q.z).collect();
        let down = zs.iter().position(|z| (*z + 2.0).abs() < 1e-9).unwrap();
        assert!(zs[down..].iter().all(|z| (*z + 2.0).abs() < 1e-9), "{zs:?}");
        assert!(down < zs.len() / 2, "only the first loop ramps");
        // Deeper pockets: one pass a depth, each ramping down from the one before.
        let deep = pocket(&rect_region(), &PocketSpec { depth: 6.0, ..p }).unwrap();
        assert_eq!(deep.passes.len(), 3);
        for (pass, top) in deep.passes.iter().zip([0.0, -2.0, -4.0]) {
            assert!(
                (pass.moves[0].to.z - top).abs() < 1e-9,
                "starts at the depth before: {:?}",
                pass.moves[0].to
            );
        }
    }

    #[test]
    fn a_pocket_never_links_across_an_island() {
        let tool = end_mill(3.0);
        for style in [PocketStyle::Offset, PocketStyle::Raster] {
            let p = PocketSpec {
                tool: tool.clone(),
                depth: 2.0,
                style,
                ramp_angle_deg: 0.0,
                ..PocketSpec::default()
            };
            let op = pocket(&plate_with_hole(), &p).unwrap();
            // The tool centre keeps its radius clear of the hole (15..25 x 7..13) along every
            // move, but for the 0.01 mm that straight chords round a curve may cut in; a link
            // across the island would cut millimetres in.
            let r = tool.diameter / 2.0 - 0.01;
            for pass in &op.passes {
                for w in pass.moves.windows(2) {
                    for i in 0..=20 {
                        let t = f64::from(i) / 20.0;
                        let x = w[0].to.x + (w[1].to.x - w[0].to.x) * t;
                        let y = w[0].to.y + (w[1].to.y - w[0].to.y) * t;
                        let inside_grown =
                            x > 15.0 - r && x < 25.0 + r && y > 7.0 - r && y < 13.0 + r;
                        let near_corner = (x < 15.0 || x > 25.0) && (y < 7.0 || y > 13.0);
                        let dx = if x < 15.0 {
                            15.0 - x
                        } else if x > 25.0 {
                            x - 25.0
                        } else {
                            0.0
                        };
                        let dy = if y < 7.0 {
                            7.0 - y
                        } else if y > 13.0 {
                            y - 13.0
                        } else {
                            0.0
                        };
                        assert!(
                            !inside_grown || (near_corner && det::hypot(dx, dy) >= r),
                            "{style:?}: ({x:.3}, {y:.3}) cuts into the island"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn simplifying_a_dense_pocket_keeps_every_point_within_the_tolerance() {
        let op = two_cups();
        let tol = 0.02;
        for pass in op.passes.iter().take(20) {
            let pts: Vec<Vec3> = pass.points().copied().collect();
            let keep = simplify(&pts, tol);
            assert_eq!(keep.first(), Some(&pts[0]), "the first point stays");
            assert_eq!(
                keep.last(),
                Some(&pts[pts.len() - 1]),
                "the last point stays"
            );
            assert!(
                keep.len() < pts.len() / 3 || pts.len() < 10,
                "arcs sampled at 0.15 mm thin well: {} of {}",
                keep.len(),
                pts.len()
            );
            let mut i = 0;
            for w in keep.windows(2) {
                while pts.get(i).is_some_and(|&q| q != w[1]) {
                    let d = dist_to_segment(pts[i], w[0], w[1]);
                    assert!(d <= tol + 1e-12, "point {i} is {d} from the chord");
                    i += 1;
                }
                i += 1;
            }
            assert_eq!(i, pts.len(), "every point is bracketed by a kept chord");
        }
    }

    /// A wide area with an island, a 4 mm channel off it, and a separate small area.
    fn channelled() -> Vec<Region> {
        vec![
            Region {
                outer: ring(&[
                    [0.0, 0.0],
                    [50.0, 0.0],
                    [50.0, 13.0],
                    [75.0, 13.0],
                    [75.0, 17.0],
                    [50.0, 17.0],
                    [50.0, 30.0],
                    [0.0, 30.0],
                ]),
                holes: vec![rect(18.0, 12.0, 28.0, 19.0)],
            },
            Region {
                outer: rect(80.0, 5.0, 92.0, 12.0),
                holes: vec![],
            },
        ]
    }

    #[test]
    fn several_tools_clear_a_pocket_between_them_and_never_its_walls() {
        let regions = channelled();
        let more = [end_mill(3.0), end_mill(1.5)];
        let radii = [4.0, 1.5, 0.75];
        for style in [PocketStyle::Offset, PocketStyle::Raster] {
            for edge_pass in [EdgePass::First, EdgePass::Last, EdgePass::None] {
                for direction in [Direction::Climb, Direction::Conventional] {
                    for (ramp_distance, order, final_pass) in [
                        (0.0, CutOrder::AsSelected, 0.0),
                        (12.0, CutOrder::Optimized, 0.0),
                        (0.0, CutOrder::Grid, 0.3),
                    ] {
                        let p = PocketSpec {
                            tool: end_mill(8.0),
                            depth: 3.0,
                            style,
                            edge_pass,
                            direction,
                            raster_angle_deg: 30.0,
                            ramp_distance,
                            order,
                            final_pass,
                            ..PocketSpec::default()
                        };
                        let what = format!("{style:?} {edge_pass:?} {direction:?} {ramp_distance} {order:?} {final_pass}");
                        let ops = pocket_tools(&regions, &more, &p).unwrap();
                        assert_eq!(ops.len(), 3);
                        for (op, r) in ops.iter().zip(radii) {
                            for w in op.passes.iter().flat_map(|q| q.moves.windows(2)) {
                                let (a, b) = (w[0].to, w[1].to);
                                let n = (det::hypot(b.x - a.x, b.y - a.y) / 0.25).ceil().max(1.0)
                                    as usize;
                                for k in 0..=n {
                                    let q = a + (b - a) * (k as f64 / n as f64);
                                    if q.z >= 0.0 {
                                        continue;
                                    }
                                    let at = v2(q.x, q.y);
                                    let ok = regions
                                        .iter()
                                        .any(|g| g.contains(at) && g.edge_distance(at) > r - 0.03);
                                    assert!(ok && q.z >= -3.0 - 1e-9, "{what}: tool {r} at {q:?}");
                                }
                            }
                        }
                        // Every place the last tool fits is cleared by one of them. A raster with no
                        // lap of the edge leaves its lines' scallops there.
                        let short = if style == PocketStyle::Raster && edge_pass == EdgePass::None {
                            0.25
                        } else {
                            0.05
                        };
                        for i in 0..190 {
                            for j in 0..62 {
                                let q = v2(f64::from(i) * 0.49 + 0.1, f64::from(j) * 0.49 + 0.1);
                                if !regions
                                    .iter()
                                    .any(|g| g.contains(q) && g.edge_distance(q) > 0.75 + short)
                                {
                                    continue;
                                }
                                let ok = ops
                                    .iter()
                                    .zip(radii)
                                    .any(|(op, r)| covered(op, q, r + 0.02, -3.0));
                                assert!(ok, "{what}: {q:?} is left");
                            }
                        }
                        // The small ones go only where the big one could not.
                        let length = |op: &Toolpath| op.cut_length();
                        let alone = pocket(
                            &regions,
                            &PocketSpec {
                                tool: end_mill(1.5),
                                ..p.clone()
                            },
                        )
                        .unwrap();
                        assert!(
                            length(&ops[2]) < 0.6 * length(&alone),
                            "{what}: {} of {}",
                            length(&ops[2]),
                            length(&alone)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_tool_with_nothing_left_to_clear_has_no_passes_and_says_so() {
        let p = PocketSpec {
            tool: end_mill(3.0),
            ..PocketSpec::default()
        };
        let ops = pocket_tools(&rect_region(), &[end_mill(6.0)], &p).unwrap();
        assert!(!ops[0].passes.is_empty());
        assert!(
            ops[1].passes.is_empty() && !ops[1].notes.is_empty(),
            "{:?}",
            ops[1].notes
        );
    }

    /// Every cutting point of `op`, 0.25 mm apart along its moves.
    fn cutting_points(op: &Toolpath) -> Vec<Vec3> {
        let mut out = Vec::new();
        for w in op.passes.iter().flat_map(|q| q.moves.windows(2)) {
            let (a, b) = (w[0].to, w[1].to);
            let n = (det::hypot(b.x - a.x, b.y - a.y) / 0.25).ceil().max(1.0) as usize;
            out.extend(
                (0..=n)
                    .map(|k| a + (b - a) * (k as f64 / n as f64))
                    .filter(|q| q.z < 0.0),
            );
        }
        out
    }

    #[test]
    fn a_pocket_after_another_cuts_only_its_corners_narrow_places_and_walls() {
        let regions = channelled();
        for style in [PocketStyle::Offset, PocketStyle::Raster] {
            for edge_pass in [EdgePass::Last, EdgePass::None] {
                for (allowance, final_pass) in [(0.5, 0.0), (0.0, 0.0), (0.3, 0.4)] {
                    let rough = PocketSpec {
                        tool: end_mill(8.0),
                        depth: 3.0,
                        style,
                        edge_pass,
                        raster_angle_deg: 30.0,
                        allowance,
                        final_pass,
                        ..PocketSpec::default()
                    };
                    let finish = PocketSpec {
                        tool: end_mill(3.0),
                        depth: 3.0,
                        ..PocketSpec::default()
                    };
                    let what = format!("{style:?} {edge_pass:?} {allowance} {final_pass}");
                    let roughed = pocket(&regions, &rough).unwrap();
                    let done =
                        pocket_after(&regions, std::slice::from_ref(&rough), &finish).unwrap();
                    let edge = |q: Vec3| {
                        let at = v2(q.x, q.y);
                        regions
                            .iter()
                            .find(|g| g.contains(at))
                            .map(|g| g.edge_distance(at))
                    };
                    let mut deepest = 0.0_f64;
                    for q in cutting_points(&done) {
                        let d = edge(q).unwrap_or_else(|| panic!("{what}: {q:?} is outside"));
                        // Never into the part, and never over the floor the rough tool cleared: only
                        // as far in as the material it left beside the walls.
                        assert!(d > 1.5 - 0.03, "{what}: {q:?} is {d} from a wall");
                        assert!(
                            d < 4.0 + allowance + 1.5 + 0.1,
                            "{what}: {q:?} is {d} from a wall, on the cleared floor"
                        );
                        assert!(q.z >= -3.0 - 1e-9, "{what}: {q:?}");
                        deepest = deepest.min(q.z);
                    }
                    assert!(
                        (deepest + 3.0).abs() < 1e-9,
                        "{what}: the finish goes down to {deepest}"
                    );
                    // Everywhere the finishing tool fits, to the walls' drawn size, is cut by one of
                    // them: the corners and the channel, and the walls. A raster with no lap of the
                    // edge leaves scallops between its lines.
                    let short = if style == PocketStyle::Raster && edge_pass == EdgePass::None {
                        0.25
                    } else {
                        0.05
                    };
                    let mut walls = 0;
                    for i in 0..190 {
                        for j in 0..62 {
                            let q = v2(f64::from(i) * 0.49 + 0.1, f64::from(j) * 0.49 + 0.1);
                            let Some(d) = regions
                                .iter()
                                .find(|g| g.contains(q))
                                .map(|g| g.edge_distance(q))
                            else {
                                continue;
                            };
                            if d <= 1.5 + short {
                                continue;
                            }
                            let by_rough = covered(&roughed, q, 4.02, -3.0);
                            let by_finish = covered(&done, q, 1.52, -3.0);
                            assert!(by_rough || by_finish, "{what}: {q:?} is left");
                            if d < 1.5 + 0.3 && !by_rough {
                                walls += 1;
                            }
                        }
                    }
                    assert!(
                        walls > 0 || allowance == 0.0,
                        "{what}: the walls are the finish's"
                    );
                    // Much less than pocketing the whole again.
                    let alone = pocket(&regions, &finish).unwrap();
                    assert!(
                        done.cut_length() < 0.6 * alone.cut_length(),
                        "{what}: {} of {}",
                        done.cut_length(),
                        alone.cut_length()
                    );
                }
            }
        }
    }

    #[test]
    fn a_finish_cuts_all_of_a_region_the_rough_pocket_did_not_fit_with_its_final_pass() {
        // A 13.5 mm strip: a 12 mm tool's centre fits 6 + 0.5 from both walls (13 < 13.5) but
        // not 6 + 0.5 + 0.5 (14 > 13.5), so the rough pocket cuts nothing there, final pass
        // included, and the finish has it all to cut.
        let regions = vec![Region {
            outer: rect(0.0, 0.0, 13.5, 40.0),
            holes: vec![],
        }];
        for style in [PocketStyle::Offset, PocketStyle::Raster] {
            let rough = PocketSpec {
                tool: end_mill(12.0),
                allowance: 0.5,
                final_pass: 0.5,
                style,
                ..PocketSpec::default()
            };
            assert!(
                matches!(pocket(&regions, &rough), Err(PocketError::ToolTooLarge)),
                "the rough tool cuts nothing"
            );
            let finish = PocketSpec {
                tool: end_mill(3.0),
                style,
                ..PocketSpec::default()
            };
            let done = pocket_after(&regions, std::slice::from_ref(&rough), &finish).unwrap();
            for i in 0..27 {
                for j in 0..80 {
                    let q = v2(f64::from(i) * 0.5 + 0.1, f64::from(j) * 0.5 + 0.1);
                    if regions[0].edge_distance(q) <= 1.5 + 0.25 {
                        continue;
                    }
                    assert!(covered(&done, q, 1.52, -3.0), "{style:?}: {q:?} is left");
                }
            }
        }
    }

    #[test]
    fn a_second_finishing_pocket_cuts_what_the_first_two_left() {
        let regions = channelled();
        let rough = PocketSpec {
            tool: end_mill(8.0),
            allowance: 0.5,
            ..PocketSpec::default()
        };
        let first = PocketSpec {
            tool: end_mill(3.0),
            allowance: 0.2,
            ..PocketSpec::default()
        };
        let last = PocketSpec {
            tool: end_mill(1.5),
            ..PocketSpec::default()
        };
        let after_rough = pocket_after(&regions, std::slice::from_ref(&rough), &last).unwrap();
        let after_both = pocket_after(&regions, &[rough.clone(), first.clone()], &last).unwrap();
        assert!(
            after_both.cut_length() < after_rough.cut_length(),
            "{} of {}",
            after_both.cut_length(),
            after_rough.cut_length()
        );
        let cuts = [
            pocket(&regions, &rough).unwrap(),
            pocket_after(&regions, std::slice::from_ref(&rough), &first).unwrap(),
            after_both,
        ];
        for i in 0..190 {
            for j in 0..62 {
                let q = v2(f64::from(i) * 0.49 + 0.1, f64::from(j) * 0.49 + 0.1);
                if !regions
                    .iter()
                    .any(|g| g.contains(q) && g.edge_distance(q) > 0.75 + 0.05)
                {
                    continue;
                }
                let ok = cuts
                    .iter()
                    .zip([4.02, 1.52, 0.77])
                    .any(|(op, r)| covered(op, q, r, -3.0));
                assert!(ok, "{q:?} is left");
            }
        }
    }

    #[test]
    fn a_finish_as_big_as_the_rough_tool_takes_only_the_walls_and_one_with_nothing_left_says_so() {
        let rough = PocketSpec {
            tool: end_mill(6.0),
            allowance: 0.5,
            ..PocketSpec::default()
        };
        let walls = pocket_after(
            &rect_region(),
            std::slice::from_ref(&rough),
            &PocketSpec {
                tool: end_mill(6.0),
                ..PocketSpec::default()
            },
        )
        .unwrap();
        assert!(!walls.passes.is_empty());
        for q in cutting_points(&walls) {
            let d = rect_region()[0].edge_distance(v2(q.x, q.y));
            assert!(
                (3.0 - 0.03..3.5 + 0.05).contains(&d),
                "{q:?} is {d} from a wall"
            );
        }
        let nothing = pocket_after(
            &rect_region(),
            &[PocketSpec {
                tool: end_mill(6.0),
                ..PocketSpec::default()
            }],
            &PocketSpec {
                tool: end_mill(6.0),
                ..PocketSpec::default()
            },
        )
        .unwrap();
        assert!(
            nothing.passes.is_empty() && !nothing.notes.is_empty(),
            "{:?}",
            nothing.notes
        );
    }
}
