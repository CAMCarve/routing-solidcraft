//! Which way round a profile the tool travels: climb or conventional, and the loop orientation
//! each cutting direction wants — and the profile operation itself.
//!
//! Upstream: `CAMCarve/carvepath` `crates/engine/src/ops.rs` (`Direction`, `orient`, `Side`,
//! `side_loops`, `profile`, `ProfileParams`).
//!
//! | Rust          | Upstream                          |
//! |---------------|-----------------------------------|
//! | [`Direction`] | `Direction`                       |
//! | [`orient`]    | `orient`                          |
//! | [`Side`]      | `Side` (offset module)            |
//! | [`side_loops`]| `side_loops` (offset module)      |
//! | [`ProfileSpec`]| `ProfileParams`                  |
//! | [`profile`]   | `profile`                         |
//! | [`ProfileError`] | `Error` (the messages are upstream's) |
//!
//! Deviations: upstream's `[f64; 2]`/`[f64; 3]` points are [`Vec2`]/[`Vec3`]s, and its loops are
//! [`Ring`]s (`Ring` derefs to the slice, so the tab and ramp functions take them directly;
//! [`orient`] takes owned points, reversing them in place). [`Direction`], [`Side`] and
//! [`ProfileSpec`] carry no serde derive until the parameter types do (P2.1): this crate depends
//! on no serializer. Upstream's `p.tool.validate(..)` runs as [`ToolSpec::validate`] (its
//! tool-kind checks stay with the feature crate's tool, P2.1); the maths keeps its own
//! parameter checks, whose messages are upstream's (in [`ProfileError`]'s `Display`), plus two
//! upstream had none of — a non-finite allowance, or a step that is not positive and finite, is
//! refused, where upstream passed them to the offset unchecked. The result is a [`Toolpath`] — upstream's `Operation` without the
//! name, tool and dwell time, which are the feature crate's (P2). A ring whose ramp refuses (an
//! angle too shallow for the point cap) is an error ([`ProfileError::RampTooShallow`]), where
//! upstream's ramps could not refuse: [`ramp_closed`] caps, and a skipped pass would leave the
//! final pass cutting full depth beside a slot that was never cut. The rest — the validation
//! order, the tab fit counts, the final-pass geometry, the warning strings — is upstream's.

use cad_geom::ring::Ring;
use cad_geom::vec_geom::Vec2Geom;
use cad_values::{Vec2, Vec3};

use super::chamfer::{VBitError, VBitSpec};
use super::corners::{climbs, right_of, sharp_outside, with_climbs, Climb};
use super::curve::simplify;
use super::depth::{depths_of, Passes, PassesError};
use super::lead::{fitted, Fitted, Keep, LeadShape, LeadSpec};
use super::offset::{open_offset, side_loops, Side, ToolError, ToolSpec};
use super::order::{cutting_order, cutting_order_by, CutOrder, Stop};
use super::pocket::start_nearest;
use super::ramp::{back_and_forth, ramp_angle, ramp_closed, spiral, RampShape};
use super::region::{distance_to_loops, narrowest_gap, seg_dist, signed_area, Region};
use super::rest::strays;
use super::tabs::{
    apply_ramped_tabs, apply_tabs, ring_length, tab_centres, tab_intervals, tab_slope, TabShape,
};
use super::tabs::{open_tab_centres, open_tab_intervals};
use super::{Pass, Toolpath};

/// Which way round the cut the tool travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Climb milling: with a clockwise spindle the material stays on the tool's right.
    Climb,
    /// Conventional milling: the material on the tool's left.
    Conventional,
}

/// Orient a loop for the cutting direction. With a clockwise spindle, climb milling keeps the
/// material on the tool's right. `material_inside` says whether the material is inside this loop
/// (to its left when the loop runs counter-clockwise).
pub fn orient(mut ring: Vec<Vec2>, material_inside: bool, dir: Direction) -> Vec<Vec2> {
    let ccw = signed_area(&ring) > 0.0;
    // Material on the right when the material is inside a clockwise loop, or outside a
    // counter-clockwise one.
    let material_right = material_inside != ccw;
    let want_right = dir == Direction::Climb;
    if material_right != want_right {
        ring.reverse();
    }
    ring
}

/// Why [`profile`] refused its parameters. Each variant's message is upstream's, verbatim,
/// except the refusals Carvepath had none of: its ramps could not refuse, it checked no
/// allowance or step, and its tool check ran on the feature crate's tool type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileError {
    /// The cut depth is not positive.
    DepthNotPositive,
    /// The tab spacing is negative.
    TabSpacingNegative,
    /// Tabs were asked for, but their length or thickness does not fit under the cut depth.
    TabsDoNotFit,
    /// The final pass is negative.
    FinalPassNegative,
    /// A final pass was asked for with the tool centre on the line, where there is nothing to
    /// take off.
    FinalPassOnTheLine,
    /// The final pass is not less than the tool's radius.
    FinalPassTooWide,
    /// A ramp was too shallow for the point cap: it would lap without end. Skipping its passes
    /// would leave the final pass cutting full depth beside a slot that was never cut.
    RampTooShallow,
    /// The allowance is not a finite number.
    AllowanceNotFinite,
    /// The offset's flattening step is not positive and finite.
    StepNotPositive,
    /// The run onto the cut has a length, an angle or a radius that makes none.
    LeadInvalid,
    /// The stretch the cut goes on past its start is negative or not finite.
    OvercutInvalid,
    /// The ramp's distance is negative or not finite.
    RampDistanceInvalid,
    /// Inside corners were asked for sharp with a tool that has no point.
    SharpInsideNeedsVBit,
    /// The tool failed [`ToolSpec::validate`]; the message is the tool's own, already prefixed
    /// with the operation's name.
    Tool(ToolError),
    /// The V-bit failed [`VBitSpec::validate`].
    VBit(VBitError),
    /// The passes can't cut the depth.
    Passes(PassesError),
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProfileError::DepthNotPositive => f.write_str("profile: depth must be positive"),
            ProfileError::TabSpacingNegative => {
                f.write_str("profile: the tab spacing can't be negative")
            }
            ProfileError::TabsDoNotFit => f.write_str(
                "profile: tabs need a length and a thickness less than the cut depth",
            ),
            ProfileError::FinalPassNegative => {
                f.write_str("profile: the final pass can't be negative")
            }
            ProfileError::FinalPassOnTheLine => f.write_str(
                "profile: a final pass needs Side inside or outside (on the line leaves nothing to take off)",
            ),
            ProfileError::FinalPassTooWide => {
                f.write_str("profile: the final pass must be less than the tool's radius")
            }
            ProfileError::RampTooShallow => {
                f.write_str("profile: the ramp angle is too shallow to reach depth")
            }
            ProfileError::AllowanceNotFinite => f.write_str("profile: the allowance must be finite"),
            ProfileError::StepNotPositive => {
                f.write_str("profile: the step must be positive and finite")
            }
            ProfileError::LeadInvalid => f.write_str(
                "profile: the lead needs a length above 0, and an angle above 0 and at most 90 degrees or a radius above 0",
            ),
            ProfileError::OvercutInvalid => f.write_str("profile: the overcut can't be negative"),
            ProfileError::RampDistanceInvalid => {
                f.write_str("profile: the ramp distance can't be negative")
            }
            ProfileError::SharpInsideNeedsVBit => {
                f.write_str("profile: sharp inside corners need a V-bit")
            }
            ProfileError::Tool(e) => write!(f, "{e}"),
            ProfileError::VBit(e) => write!(f, "{e}"),
            ProfileError::Passes(e) => write!(f, "profile: {e}"),
        }
    }
}

impl std::error::Error for ProfileError {}

/// The profile operation's parameters: upstream's `ProfileParams` with the tool's own type for
/// the [`ToolSpec`] the maths reads (the feature crate's tool computes those five, P2.1). The
/// defaults are upstream's.
// Each is a setting of its own, as the toolpath saves it.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileSpec {
    /// The tool the cut reads off.
    pub tool: ToolSpec,
    /// Cut depth, mm (to the bottom of the material for a cut-out).
    pub depth: f64,
    /// Which side of the region the cut is on.
    pub side: Side,
    /// Climb or conventional.
    pub direction: Direction,
    /// Material left on the part, mm (negative cuts into it).
    pub allowance: f64,
    /// Ramp-in angle along the path, degrees (0: plunge).
    pub ramp_angle_deg: f64,
    /// Holding tabs per closed loop (0: none), when `tab_spacing` is 0.
    pub tabs: usize,
    /// One tab every this far along each loop, mm (0: `tabs` per loop instead).
    pub tab_spacing: f64,
    /// Flat or ramped tabs.
    pub tab_shape: TabShape,
    /// Move each tab, where there is room, onto a straight stretch of the cut, off corners and
    /// curves, where it is easier to clean up.
    pub tab_avoid_corners: bool,
    /// Tab length along the cut (the material left), mm.
    pub tab_length: f64,
    /// Tab thickness (height left above the bottom of the cut), mm.
    pub tab_thickness: f64,
    /// Material left on the wall by the passes down, then cut away by one last pass at full
    /// depth, mm (0: none). Inside and outside only.
    pub final_pass: f64,
    /// How the depth is split into passes (CAMCarve/routing#71).
    pub passes: Passes,
    /// The offset's flattening step, mm.
    pub step: f64,
    /// The V-bit the cut is made with, if it is one: it cuts as wide as its cone is at the depth.
    pub v: Option<VBitSpec>,
    /// The order the shapes are cut in, an inner one always before the one round it. `None`: the
    /// regions as they come, each one's outer loop before its holes (upstream's way).
    pub order: Option<CutOrder>,
    /// Where each outline's cut starts.
    pub start: StartAt,
    /// [`StartAt::Picked`]'s places, each for the cut nearest it.
    /// `None`: what it was picked on is gone.
    pub start_points: Vec<Option<Vec2>>,
    /// How the tool comes onto the cut and leaves it.
    pub lead: LeadSpec,
    /// How far each pass goes on past where it started, mm.
    pub overcut: f64,
    /// The final pass goes the other way round.
    pub final_pass_reversed: bool,
    /// Round outside corners the tool runs past and back, so they stay sharp.
    pub sharp_outside: bool,
    /// The V-bit climbs into inside corners, so they come out sharp.
    pub sharp_inside: bool,
    /// How the tool goes down.
    pub ramp: RampShape,
    /// How far along the cut the tool goes down in each pass, mm (0: at `ramp_angle_deg`).
    pub ramp_distance: f64,
    /// Go down on the lead, not on the cut.
    pub ramp_on_lead: bool,
    /// Holding tabs at these places too, each on the cut nearest it. `None`: what it was placed
    /// on is gone.
    pub placed_tabs: Vec<Option<Vec2>>,
    /// An open line's cut: on it, or on which side of it as it was drawn.
    pub open_side: OpenSide,
}

/// Which side of an open line the cut is on, seen along the line from where it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenSide {
    /// Tool centre on the line.
    #[default]
    On,
    /// To its left.
    Left,
    /// To its right.
    Right,
}

/// Where the cut round an outline starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartAt {
    /// Where the outline does.
    #[default]
    Outline,
    /// Nearest to where the tool comes from.
    Nearest,
    /// Nearest a place on the outline's box: its corners and the middles of its sides.
    BottomLeft,
    /// The middle of the box's bottom.
    Bottom,
    /// The box's bottom right corner.
    BottomRight,
    /// The middle of the box's left side.
    Left,
    /// The middle of the box's right side.
    Right,
    /// The box's top left corner.
    TopLeft,
    /// The middle of the box's top.
    Top,
    /// The box's top right corner.
    TopRight,
    /// At the places picked, the outlines none was picked on as [`StartAt::Outline`].
    Picked,
}

impl StartAt {
    /// The place on the box from `lo` to `hi` this names, for those that name one.
    pub fn on_box(self, lo: Vec2, hi: Vec2) -> Option<Vec2> {
        let mid = Vec2::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
        Some(match self {
            StartAt::Outline | StartAt::Nearest | StartAt::Picked => return None,
            StartAt::BottomLeft => lo,
            StartAt::Bottom => Vec2::new(mid.x, lo.y),
            StartAt::BottomRight => Vec2::new(hi.x, lo.y),
            StartAt::Left => Vec2::new(lo.x, mid.y),
            StartAt::Right => Vec2::new(hi.x, mid.y),
            StartAt::TopLeft => Vec2::new(lo.x, hi.y),
            StartAt::Top => Vec2::new(mid.x, hi.y),
            StartAt::TopRight => hi,
        })
    }
}

impl Default for ProfileSpec {
    /// Upstream's `ProfileParams::default()`.
    fn default() -> Self {
        ProfileSpec {
            tool: ToolSpec::default(),
            depth: 6.0,
            side: Side::Outside,
            direction: Direction::Climb,
            allowance: 0.0,
            ramp_angle_deg: 3.0,
            tabs: 0,
            tab_spacing: 0.0,
            tab_shape: TabShape::Flat,
            tab_avoid_corners: false,
            tab_length: 6.0,
            tab_thickness: 1.5,
            final_pass: 0.0,
            passes: Passes::Tool,
            step: 0.15,
            v: None,
            order: None,
            start: StartAt::Outline,
            start_points: Vec::new(),
            lead: LeadSpec::default(),
            overcut: 0.0,
            final_pass_reversed: false,
            sharp_outside: false,
            sharp_inside: false,
            ramp: RampShape::Along,
            ramp_distance: 0.0,
            ramp_on_lead: false,
            placed_tabs: Vec::new(),
            open_side: OpenSide::On,
        }
    }
}

impl ProfileSpec {
    /// How wide the tool cuts at the surface, mm: its diameter, or a V-bit's cone at the depth.
    pub fn cut_diameter(&self) -> f64 {
        match &self.v {
            Some(v) => (v.tip_diameter + 2.0 * self.depth * v.tan_half()).min(self.tool.diameter),
            None => self.tool.diameter,
        }
    }

    /// The spec's checks, apart from the operation (P4.3): a command validates before it saves,
    /// the operation validates again on every call. Upstream's checks, in upstream's order; the
    /// negated comparisons are upstream's, because `!(x > tol)` refuses NaN too (`x <= tol` would
    /// not), as in solidcore-kernel's sheet.rs.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn validate(&self) -> Result<(), ProfileError> {
        // Upstream called `p.tool.validate("profile")` first, and so does this; the tool-kind
        // checks stay with the feature crate's tool (P2.1).
        self.tool.validate("profile").map_err(ProfileError::Tool)?;
        if !(self.depth > 0.0) {
            return Err(ProfileError::DepthNotPositive);
        }
        if !(self.tab_spacing >= 0.0) {
            return Err(ProfileError::TabSpacingNegative);
        }
        let tabs_on = self.tabs > 0 || self.tab_spacing > 0.0 || !self.placed_tabs.is_empty();
        if tabs_on
            && !(self.tab_thickness > 0.0
                && self.tab_thickness < self.depth
                && self.tab_length > 0.0)
        {
            return Err(ProfileError::TabsDoNotFit);
        }
        if !(self.final_pass >= 0.0) {
            return Err(ProfileError::FinalPassNegative);
        }
        self.passes
            .check(self.depth)
            .map_err(ProfileError::Passes)?;
        let last = if self.side == Side::On {
            0.0
        } else {
            self.final_pass
        };
        if self.side == Side::On && self.final_pass > 0.0 {
            return Err(ProfileError::FinalPassOnTheLine);
        }
        if last > 0.0 && last >= self.cut_diameter() / 2.0 {
            return Err(ProfileError::FinalPassTooWide);
        }
        // The two checks upstream had none of: the allowance and the step feed the offset. A
        // non-finite distance has no offset (`inset` gives no loops for a non-finite distance, where
        // cavalier's index panicked in a dev build and cut nothing in a release one), and a step of 0
        // or less leaves every offset arc a single chord inside it, so the cut goes into the part at
        // every corner (the re-review's probe, a 40 mm square with the default tool: the closest tool
        // centre 1.1225 mm from the part instead of 1.5875); upstream divided by the step and hung.
        if !self.allowance.is_finite() {
            return Err(ProfileError::AllowanceNotFinite);
        }
        if !(self.step > 0.0 && self.step.is_finite()) {
            return Err(ProfileError::StepNotPositive);
        }
        if let Some(v) = &self.v {
            v.validate("profile").map_err(ProfileError::VBit)?;
        } else if self.sharp_inside {
            return Err(ProfileError::SharpInsideNeedsVBit);
        }
        if !self.lead.sound() {
            return Err(ProfileError::LeadInvalid);
        }
        if !(self.overcut >= 0.0 && self.overcut.is_finite()) {
            return Err(ProfileError::OvercutInvalid);
        }
        if !(self.ramp_distance >= 0.0 && self.ramp_distance.is_finite()) {
            return Err(ProfileError::RampDistanceInvalid);
        }
        Ok(())
    }
}

/// One line the tool's centre follows: a closed outline, or an open line.
#[derive(Debug, Clone)]
struct Track {
    pts: Vec<Vec2>,
    closed: bool,
    /// Closed: whether the part is inside the loop. Open: whether it is on the line's left.
    material: bool,
}

impl Track {
    /// The track run the way `dir` cuts: the material on the tool's right for a climb cut.
    fn run(&self, dir: Direction) -> Vec<Vec2> {
        if self.closed {
            return orient(self.pts.clone(), self.material, dir);
        }
        let mut pts = self.pts.clone();
        if self.material == (dir == Direction::Climb) {
            pts.reverse();
        }
        pts
    }

    /// How far `q` is from the track.
    fn distance(&self, q: Vec2) -> f64 {
        let close = self
            .pts
            .last()
            .zip(self.pts.first())
            .filter(|_| self.closed);
        self.pts
            .iter()
            .zip(self.pts.iter().skip(1))
            .chain(close)
            .map(|(a, b)| seg_dist(q, *a, *b))
            .fold(f64::MAX, f64::min)
    }
}

/// What is cut to full depth before the next: an outline (or all of a region's, as upstream cut
/// them), the passes down and, with a final pass, the last lap of each.
#[derive(Debug, Clone, Default)]
struct Shape {
    down: Vec<Track>,
    last: Vec<Track>,
    /// The region it bounds, for its inside corners and the area a cut inside it stays in.
    region: Option<usize>,
    /// The start places and the tabs picked on it.
    starts: Vec<Vec2>,
    tabs: Vec<Vec2>,
}

impl Shape {
    /// The lines the part is left at: the final pass's, or the only ones.
    fn edges(&self) -> &[Track] {
        if self.last.is_empty() {
            &self.down
        } else {
            &self.last
        }
    }

    /// The lines it is cut along first: the passes down, or the final pass's alone where only
    /// that fits.
    fn first_cut(&self) -> &[Track] {
        if self.down.is_empty() {
            &self.last
        } else {
            &self.down
        }
    }

    fn stop(&self) -> Option<Stop> {
        Stop::around(self.first_cut().iter().flat_map(|t| t.pts.iter()))
    }

    /// Whether this one lies inside `other`.
    fn inside(&self, other: &Shape) -> bool {
        let (Some(a), Some(b)) = (self.first_cut().first(), other.first_cut().first()) else {
            return false;
        };
        let (Some(sa), Some(sb)) = (self.stop(), other.stop()) else {
            return false;
        };
        b.closed
            && sa.within(&sb)
            && a.pts
                .first()
                .is_some_and(|&q| Ring::new(b.pts.clone()).contains(q))
    }
}

/// What the parameters could not give, counted over the shapes.
#[derive(Default)]
struct Missed {
    /// Shapes with fewer tabs than asked, the fewest any got, and shapes with none.
    fewer: usize,
    fewest: usize,
    bare: usize,
    /// Leads made shorter, and left out.
    shorter: usize,
    no_lead: usize,
    /// Open cuts on their line, which have no side to come from.
    lead_on_line: usize,
    /// Tabs and start places picked where nothing is cut.
    lost_tabs: usize,
    lost_starts: usize,
    /// Inside corners deeper than the V-bit's cone.
    too_deep: bool,
}

impl Missed {
    /// What the cut could not give: what holds the part, and what is left uncut.
    fn warnings(&self, span: f64) -> Vec<String> {
        let mut out = Vec::new();
        if self.bare > 0 {
            out.push(format!(
                "{} too short for a tab and will cut free: each tab takes {span:.1} mm of the cut",
                shapes(self.bare)
            ));
        }
        if self.fewer > 0 {
            let had = if self.fewer == 1 {
                "1 shape has".to_string()
            } else {
                format!("{} shapes have", self.fewer)
            };
            out.push(format!(
                "{had} room for fewer tabs than asked, as few as {}",
                self.fewest
            ));
        }
        if self.lost_tabs > 0 {
            out.push(format!(
                "{} placed where nothing is cut any more, so nothing is held there: place {} again",
                if self.lost_tabs == 1 {
                    "1 tab is".to_string()
                } else {
                    format!("{} tabs are", self.lost_tabs)
                },
                if self.lost_tabs == 1 { "it" } else { "them" }
            ));
        }
        if self.too_deep {
            out.push(
                "the cut is deeper than the V-bit's cone, so its inside corners are left round"
                    .to_string(),
            );
        }
        out
    }

    /// Where the tool goes in, when it is not where or how it was asked.
    fn notes(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.lost_starts > 0 {
            out.push(format!(
                "{} picked where nothing is cut any more: the cut starts where its outline does",
                if self.lost_starts == 1 {
                    "1 start point is".to_string()
                } else {
                    format!("{} start points are", self.lost_starts)
                }
            ));
        }
        if self.shorter > 0 {
            out.push(format!(
                "the lead is shorter than asked on {}, to stay clear of the parts",
                on(self.shorter)
            ));
        }
        if self.no_lead > 0 {
            out.push(format!(
                "there is no room for a lead on {}: the tool goes in on the cut there",
                on(self.no_lead)
            ));
        }
        if self.lead_on_line > 0 {
            out.push(format!(
                "{} cut on the line, which has no waste side for a lead: the tool goes in on the cut there",
                shapes(self.lead_on_line)
            ));
        }
        out
    }
}

/// "1 shape is", "3 shapes are". No brackets in any of these: G-code comments can't hold them.
fn shapes(n: usize) -> String {
    if n == 1 {
        "1 shape is".to_string()
    } else {
        format!("{n} shapes are")
    }
}

/// "1 shape", "3 shapes".
fn on(n: usize) -> String {
    if n == 1 {
        "1 shape".to_string()
    } else {
        format!("{n} shapes")
    }
}

/// Profile the regions: each outline cut to full depth before the next, depth by depth, with
/// tabs holding the part where asked and an optional final pass taking off the last skin. The
/// result is the passes' points and the warnings about what did not fit.
pub fn profile(regions: &[Region], p: &ProfileSpec) -> Result<Toolpath, ProfileError> {
    profile_lines(regions, &[], p)
}

/// [`profile`], with open lines cut beside (or on) as well: each from one end to the other, on
/// [`ProfileSpec::open_side`].
pub fn profile_lines(
    regions: &[Region],
    lines: &[Vec<Vec2>],
    p: &ProfileSpec,
) -> Result<Toolpath, ProfileError> {
    p.validate()?;
    let mut job = Job::new(regions, lines, p);
    let mut shapes = job.shapes();
    job.place_picks(&mut shapes);
    let order = job.order(&shapes);
    let mut at = Vec2::ZERO;
    let mut passes = Vec::new();
    for shape in order.iter().filter_map(|&i| shapes.get(i)) {
        job.cut(shape, &mut at, &mut passes)?;
    }
    let mut warnings = job.missed.warnings(job.span);
    let notes = job.missed.notes();
    warnings.extend(into_the_next(regions, p));
    Ok(Toolpath {
        passes: passes
            .iter()
            .map(|pts| Pass::cut(simplify(pts, 0.002)))
            .collect(),
        dwell_s: 0.0,
        dwell_each_peck: false,
        warnings,
        notes,
    })
}

/// Says when a cut round the outside of one shape is wider than the gap to the next, so it cuts
/// into that one (CAMCarve/routing#114). Each shape is cut round on its own.
fn into_the_next(regions: &[Region], p: &ProfileSpec) -> Option<String> {
    if p.side != Side::Outside {
        return None;
    }
    let wide = p.cut_diameter() + p.allowance + p.final_pass;
    let gap = narrowest_gap(regions, wide - 1e-3)?;
    Some(format!(
        "two shapes are {gap:.2} mm apart and the cut round each takes {wide:.2} mm, so it cuts into the next shape: move them apart, or use a thinner tool"
    ))
}

/// One profile operation's numbers, and what it could not do so far.
struct Job<'a> {
    p: &'a ProfileSpec,
    regions: &'a [Region],
    lines: &'a [Vec<Vec2>],
    /// The tool's centre from an outline: the final pass, and what the passes down leave more.
    d: f64,
    open_d: f64,
    skin: f64,
    depths: Vec<f64>,
    tab_top: f64,
    /// The stretch lifted for a tab, a ramped one's slope, and all a tab takes of the cut.
    lift: f64,
    slope: f64,
    span: f64,
    missed: Missed,
}

impl<'a> Job<'a> {
    fn new(regions: &'a [Region], lines: &'a [Vec<Vec2>], p: &'a ProfileSpec) -> Self {
        let cut = p.cut_diameter();
        let off = |on: bool| if on { 0.0 } else { cut / 2.0 + p.allowance };
        let lift = p.tab_length + cut;
        let slope = tab_slope(p.tool.plunge_feed, p.tool.feed);
        let ramps = if p.tab_shape == TabShape::Ramped {
            2.0 * p.tab_thickness / slope
        } else {
            0.0
        };
        Job {
            p,
            regions,
            lines,
            d: off(p.side == Side::On),
            open_d: off(p.open_side == OpenSide::On),
            skin: p.final_pass,
            depths: depths_of(p.depth, p.tool.pass_depth, &p.passes),
            tab_top: -(p.depth - p.tab_thickness),
            lift,
            slope,
            span: lift + ramps,
            missed: Missed {
                fewest: usize::MAX,
                ..Missed::default()
            },
        }
    }

    /// What a cut at `distance` from the outlines keeps clear of. The open lines count only
    /// where the cut runs beside them.
    fn keep(&self, region: Option<usize>, distance: f64) -> Keep<'a> {
        let inside = region.is_some() && self.p.side == Side::Inside;
        Keep {
            parts: if inside || self.p.side == Side::Inside {
                &[]
            } else {
                self.regions
            },
            lines: if self.p.open_side == OpenSide::On {
                &[]
            } else {
                self.lines
            },
            // Profile's tabs lift in place and never split the cut, so no lead runs beside one.
            bridges: &[],
            bridge_distance: 0.0,
            within: region.filter(|_| inside).and_then(|i| self.regions.get(i)),
            distance,
            // The profile's cuts stand off their parts (or refuse leads on the line), so a
            // boundary point stays blocked.
            boundary_is_clear: false,
        }
    }

    /// A region's loops at `d` from it, its outside corners sharp where asked.
    fn loops(&self, i: usize, region: &Region, d: f64) -> Vec<Track> {
        let keep = self.keep(Some(i), d);
        side_loops(region, self.p.side, d, self.p.step)
            .into_iter()
            .map(|(ring, material)| {
                let ring = if self.p.sharp_outside {
                    sharp_outside(&ring, region, self.p.side, d, |run| keep.runs_clear(run))
                } else {
                    ring
                };
                Track {
                    pts: ring.to_vec(),
                    closed: true,
                    material,
                }
            })
            .collect()
    }

    /// An open line's cuts at `d` beside it.
    fn beside(&self, line: &[Vec2], d: f64) -> Vec<Track> {
        let (signed, material) = match self.p.open_side {
            OpenSide::On => (0.0, false),
            OpenSide::Left => (d, false),
            OpenSide::Right => (-d, true),
        };
        open_offset(line, signed, self.p.step)
            .into_iter()
            .map(|pts| Track {
                pts,
                closed: false,
                material,
            })
            .collect()
    }

    /// What is cut to full depth before the next, in the order it was picked.
    fn shapes(&self) -> Vec<Shape> {
        let mut out = Vec::new();
        for (i, region) in self.regions.iter().enumerate() {
            let skin = if self.p.side == Side::On {
                0.0
            } else {
                self.skin
            };
            let edge = self.loops(i, region, self.d);
            let whole = if skin > 0.0 {
                Shape {
                    down: self.loops(i, region, self.d + skin),
                    last: edge,
                    region: Some(i),
                    ..Shape::default()
                }
            } else {
                Shape {
                    down: edge,
                    region: Some(i),
                    ..Shape::default()
                }
            };
            match self.p.order {
                None => out.push(whole),
                Some(_) => out.extend(apart(whole)),
            }
        }
        for line in self.lines {
            let skin = if self.p.open_side == OpenSide::On {
                0.0
            } else {
                self.skin
            };
            let edge = self.beside(line, self.open_d);
            let down = if skin > 0.0 {
                self.beside(line, self.open_d + skin)
            } else {
                Vec::new()
            };
            let whole = if down.is_empty() {
                Shape {
                    down: edge,
                    ..Shape::default()
                }
            } else {
                Shape {
                    down,
                    last: edge,
                    ..Shape::default()
                }
            };
            out.extend(apart(whole));
        }
        out.retain(|s| !s.down.is_empty() || !s.last.is_empty());
        out
    }

    /// Gives each picked tab and start place to the cut nearest it; one with no cut in reach is
    /// counted lost. A tab goes to every cut as near as the nearest: a line two parts share holds
    /// both.
    fn place_picks(&mut self, shapes: &mut [Shape]) {
        let reach = 2.0 * self.d.max(self.open_d).max(0.0) + self.skin + 0.5;
        let near = |shapes: &[Shape], q: Vec2| -> Vec<(usize, f64)> {
            shapes
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let d = s
                        .edges()
                        .iter()
                        .map(|t| t.distance(q))
                        .fold(f64::MAX, f64::min);
                    (i, d)
                })
                .filter(|(_, d)| *d <= reach)
                .collect()
        };
        for &q in &self.p.placed_tabs {
            let all = q.map(|q| near(shapes, q)).unwrap_or_default();
            let nearest = all.iter().map(|(_, d)| *d).fold(f64::MAX, f64::min);
            if all.is_empty() {
                self.missed.lost_tabs += 1;
            }
            for (i, _) in all.iter().filter(|(_, d)| *d <= nearest + 0.1) {
                if let Some(s) = shapes.get_mut(*i) {
                    s.tabs.extend(q);
                }
            }
        }
        if self.p.start != StartAt::Picked {
            return;
        }
        for &q in &self.p.start_points {
            let all = q.map(|q| near(shapes, q)).unwrap_or_default();
            match all.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)) {
                Some((i, _)) => {
                    if let Some(s) = shapes.get_mut(i) {
                        s.starts.extend(q);
                    }
                }
                None => self.missed.lost_starts += 1,
            }
        }
    }

    fn order(&self, shapes: &[Shape]) -> Vec<usize> {
        let Some(order) = self.p.order else {
            return (0..shapes.len()).collect();
        };
        // Each with its place among the shapes: one with no stop has nothing to cut.
        let (known, stops): (Vec<usize>, Vec<Stop>) = shapes
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let stop = s.stop()?;
                let first = s.first_cut().first()?;
                let pts = self.begun(first.run(self.p.direction), first.closed, s, None);
                let start = pts.first().copied()?;
                let end = if first.closed {
                    start
                } else {
                    pts.last().copied()?
                };
                Some((i, stop.through(start, end)))
            })
            .unzip();
        let shape = |k: usize| known.get(k).and_then(|&i| shapes.get(i));
        let back = |order: Vec<usize>| -> Vec<usize> {
            order
                .into_iter()
                .filter_map(|k| known.get(k).copied())
                .collect()
        };
        let first = |a: usize, b: usize| match (shape(a), shape(b)) {
            (Some(a), Some(b)) => a.inside(b),
            _ => false,
        };
        if self.p.start != StartAt::Nearest {
            return back(cutting_order(&stops, order, first));
        }
        // The tool comes to each outline's nearest point, and leaves from there.
        back(cutting_order_by(&stops, order, first, |i, at| {
            let t = shape(i).and_then(|s| s.first_cut().first());
            let pts = t
                .zip(shape(i))
                .map(|(t, shape)| self.begun(t.run(self.p.direction), t.closed, shape, Some(at)));
            let closed = t.is_some_and(|t| t.closed);
            let start = pts.as_ref().and_then(|p| p.first().copied()).unwrap_or(at);
            let end = if closed {
                start
            } else {
                pts.as_ref().and_then(|p| p.last().copied()).unwrap_or(at)
            };
            (start, end)
        }))
    }

    /// An outline turned to start where the parameters say; `from` is where the tool comes from.
    fn begun(&self, pts: Vec<Vec2>, closed: bool, shape: &Shape, from: Option<Vec2>) -> Vec<Vec2> {
        if !closed {
            return pts;
        }
        let place = match self.p.start {
            StartAt::Outline => None,
            StartAt::Nearest => from,
            StartAt::Picked => shape
                .starts
                .iter()
                .min_by(|a, b| {
                    let d = |q: &Vec2| distance_to_loops(*q, &[Ring::new(pts.clone())]);
                    d(a).total_cmp(&d(b))
                })
                .copied(),
            on_box => Stop::around(&pts).and_then(|s| on_box.on_box(s.lo, s.hi)),
        };
        match place {
            Some(q) => start_nearest(&pts, q),
            None => pts,
        }
    }

    /// Cuts one shape to full depth, adding its passes.
    fn cut(
        &mut self,
        shape: &Shape,
        at: &mut Vec2,
        passes: &mut Vec<Vec<Vec3>>,
    ) -> Result<(), ProfileError> {
        let p = self.p;
        let two = !shape.last.is_empty();
        let base = if shape.region.is_some() {
            self.d
        } else {
            self.open_d
        };
        // Tabs are placed on the final outline, and the passes down lift beside them.
        let mut tabs: Vec<Vec2> = Vec::new();
        for t in shape.edges() {
            if two {
                tabs.extend(self.even_tabs(&t.pts, t.closed));
            }
            let length = length(&t.pts, t.closed);
            match (self.wanted(length), self.fit(length)) {
                (w, 0) if w > 0 => self.missed.bare += 1,
                (w, n) if n < w => {
                    self.missed.fewer += 1;
                    self.missed.fewest = self.missed.fewest.min(n);
                }
                _ => {}
            }
        }
        // Beside: near enough for the tool to cut into the tab. In a corner the passes down turn
        // further from the final one than the skin between them.
        let near = p.cut_diameter().max(self.skin + p.step) + 1e-3;
        for track in &shape.down {
            let pts = self.begun(track.run(p.direction), track.closed, shape, Some(*at));
            let mut held = if two {
                intervals(&pts, track.closed, &tabs, near, self.lift)
            } else {
                let even = self.even_tabs(&pts, track.closed);
                intervals(&pts, track.closed, &even, 1e-6, self.lift)
            };
            held.extend(self.placed(&pts, track.closed, shape));
            let off = if two { base + self.skin } else { base };
            let line = Line {
                pts: &pts,
                closed: track.closed,
                held: &held,
                climbs: self.climbs(shape, off),
                dir: p.direction,
                keep: self.keep(shape.region, off),
                centred: self.on_line(shape),
                counted: std::cell::Cell::new(false),
            };
            self.down(&line, passes)?;
        }
        for track in &shape.last {
            let dir = match (p.direction, p.final_pass_reversed) {
                (d, false) => d,
                (Direction::Climb, true) => Direction::Conventional,
                (Direction::Conventional, true) => Direction::Climb,
            };
            let pts = self.begun(track.run(dir), track.closed, shape, Some(*at));
            let mut held = intervals(&pts, track.closed, &tabs, 1e-3, self.lift);
            held.extend(self.placed(&pts, track.closed, shape));
            let line = Line {
                pts: &pts,
                closed: track.closed,
                held: &held,
                climbs: self.climbs(shape, base),
                dir,
                keep: self.keep(shape.region, base),
                centred: self.on_line(shape),
                counted: std::cell::Cell::new(false),
            };
            // Where the passes down were kept out (a slot or a neck the final pass alone fits in),
            // the line is cut level by level too: at full depth in one go it would be a slot as
            // deep as the part.
            let beside = shape.down.iter().map(|t| (t.pts.as_slice(), t.closed));
            let reach = self.skin + p.cut_diameter() / 4.0 + p.step;
            if strays(&track.pts, track.closed, beside, reach) {
                self.down(&line, passes)?;
            }
            // Down the cleared slot beside the wall, then once round at full depth.
            let cut = self.pass(&line, -p.depth, -p.depth, true)?;
            // A spiral comes in along its lead above the material, and cuts none of it.
            let uncut = match p.ramp {
                RampShape::Along => self.ramps(),
                RampShape::Spiral => track.closed,
                RampShape::BackAndForth => false,
            };
            if p.final_pass_reversed || uncut {
                self.clear_leads(&cut, passes);
            }
            passes.push(cut.pts);
        }
        if let Some(q) = passes.last().and_then(|pts| pts.last()) {
            *at = Vec2::new(q.x, q.y);
        }
        Ok(())
    }

    fn on_line(&self, shape: &Shape) -> bool {
        match shape.region {
            Some(_) => self.p.side == Side::On,
            None => self.p.open_side == OpenSide::On,
        }
    }

    fn ramps(&self) -> bool {
        self.p.ramp_angle_deg > 0.0 || self.p.ramp_distance > 0.0
    }

    /// The passes down one line.
    fn down(&mut self, line: &Line, passes: &mut Vec<Vec<Vec3>>) -> Result<(), ProfileError> {
        let depths = self.depths.clone();
        if self.p.ramp == RampShape::Spiral && line.closed {
            let full = -self.p.depth;
            let base = spiral(line.pts, &depths);
            let cut = self.finish(line, base, Vec::new(), full, false);
            self.clear_out(&cut, passes);
            passes.push(cut.pts);
            return Ok(());
        }
        let mut prev = 0.0;
        for depth in depths {
            let cut = self.pass(line, -depth, -prev, false)?;
            passes.push(cut.pts);
            prev = depth;
        }
        Ok(())
    }

    /// One pass along `line` at `z`, the material cut down to `start_z` before.
    fn pass(&mut self, line: &Line, z: f64, start_z: f64, last: bool) -> Result<Cut, ProfileError> {
        let p = self.p;
        let angle = if last {
            0.0
        } else {
            ramp_angle(start_z - z, p.ramp_angle_deg, p.ramp_distance)
        };
        let shallow = ProfileError::RampTooShallow;
        let lead = self.lead(line, line.pts, true);
        let level = |pts: &[Vec2]| -> Vec<Vec3> {
            let close = pts.first().filter(|_| line.closed);
            pts.iter()
                .chain(close)
                .map(|q| Vec3::new(q.x, q.y, z))
                .collect()
        };
        // Down on the lead, out along the cut and back, or along the cut itself.
        if let (true, Some(l)) = (p.ramp_on_lead, &lead) {
            let legs = back_and_forth(&l.path, false, z, start_z, angle).ok_or(shallow)?;
            return Ok(self.finish(line, level(line.pts), legs, z, true));
        }
        if !line.closed || p.ramp == RampShape::BackAndForth {
            let legs = back_and_forth(line.pts, line.closed, z, start_z, angle).ok_or(shallow)?;
            return Ok(self.finish(line, level(line.pts), legs, z, false));
        }
        let pts = ramp_closed(line.pts, z, start_z, angle).ok_or(shallow)?;
        Ok(self.finish(line, pts, Vec::new(), z, false))
    }

    /// A pass made whole: `base` along the line, `legs` the way down to it (on the lead with
    /// `on_lead`), then its overcut, its tabs, its corners and its leads.
    fn finish(
        &mut self,
        line: &Line,
        mut base: Vec<Vec3>,
        legs: Vec<Vec<Vec3>>,
        z: f64,
        on_lead: bool,
    ) -> Cut {
        let p = self.p;
        if line.closed && p.overcut > 0.0 {
            let on = length_xy(&base);
            base.extend(
                stretch(line.pts, on, p.overcut)
                    .into_iter()
                    .map(|q| Vec3::new(q.x, q.y, z)),
            );
        }
        let round = length(line.pts, line.closed) * if line.closed { 1.0 } else { 2.0 };
        let hold = |pts: Vec<Vec3>| {
            let deepest = pts.iter().map(|q| q.z).fold(0.0, f64::min);
            if line.held.is_empty() || deepest >= self.tab_top {
                return pts;
            }
            match p.tab_shape {
                TabShape::Flat => apply_tabs(&pts, round, line.held, self.tab_top),
                TabShape::Ramped => {
                    apply_ramped_tabs(&pts, round, line.held, self.tab_top, self.slope)
                }
            }
        };
        let mut base = hold(base);
        // The tabs are measured along the line: a leg back over it is held running out.
        let legs: Vec<Vec3> = legs
            .into_iter()
            .enumerate()
            .flat_map(|(k, mut leg)| {
                if on_lead {
                    return leg;
                }
                if k % 2 == 1 {
                    leg.reverse();
                    leg = hold(leg);
                    leg.reverse();
                    leg
                } else {
                    hold(leg)
                }
            })
            .collect();
        if !line.climbs.is_empty() {
            base = with_climbs(&base, &line.climbs, p.depth);
        }
        let lead_in = self.lead(line, line.pts, true);
        let ended: Vec<Vec2> = base.iter().map(|q| Vec2::new(q.x, q.y)).collect();
        let lead_out = if p.lead.out {
            self.lead(line, &ended, false)
        } else {
            None
        };
        self.count_leads(line, lead_in.as_ref(), lead_out.as_ref());
        let first_z = legs.first().or_else(|| base.first()).map_or(z, |q| q.z);
        let last_z = base.last().map_or(z, |q| q.z);
        let path = |l: &Option<Fitted>| l.as_ref().map(|l| l.path.clone()).unwrap_or_default();
        let (way_in, way_out) = (path(&lead_in), path(&lead_out));
        let flat = |pts: &[Vec2], z: f64| -> Vec<Vec3> {
            pts.iter().map(|q| Vec3::new(q.x, q.y, z)).collect()
        };
        let mut pts = Vec::new();
        if on_lead {
            pts.extend(legs);
            pts.extend(flat(&way_in, base.first().map_or(z, |q| q.z)));
        } else {
            pts.extend(flat(&way_in, first_z));
            pts.extend(legs);
        }
        pts.extend(base);
        pts.extend(way_out.iter().rev().map(|q| Vec3::new(q.x, q.y, last_z)));
        pts.dedup_by(|b, a| {
            (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9 && (a.z - b.z).abs() < 1e-9
        });
        Cut {
            pts,
            way_in,
            way_out,
        }
    }

    /// The run onto the start of `along`, or off its end: from its outer end to the cut.
    fn lead(&self, line: &Line, along: &[Vec2], onto: bool) -> Option<Fitted> {
        if self.p.lead.shape == LeadShape::None || line.centred {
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
        // `away` is the way the tool goes onto the cut, and the way it came off it: the waste is
        // on the left of a climb cut going on, on its right looking back.
        let left = (line.dir == Direction::Climb) == onto;
        let side = right_of(away);
        let waste = if left {
            Vec2::new(-side.x, -side.y)
        } else {
            side
        };
        fitted(first, away, waste, &self.p.lead, &line.keep)
    }

    /// Counts a line's leads that are short or missing, once for the line.
    fn count_leads(&mut self, line: &Line, way_in: Option<&Fitted>, way_out: Option<&Fitted>) {
        if self.p.lead.shape == LeadShape::None || line.counted.replace(true) {
            return;
        }
        if line.centred {
            self.missed.lead_on_line += 1;
        } else if way_in.is_none() || (self.p.lead.out && way_out.is_none()) {
            self.missed.no_lead += 1;
        } else if way_in.into_iter().chain(way_out).any(|l| !l.whole) {
            self.missed.shorter += 1;
        }
    }

    /// The final pass's leads cut down pass by pass first, where the passes down left them
    /// uncut: at full depth in one go they would be a slot as deep as the part.
    fn clear_leads(&self, cut: &Cut, passes: &mut Vec<Vec<Vec3>>) {
        self.clear_in_steps(&cut.way_in, passes);
        self.clear_out(cut, passes);
    }

    fn clear_out(&self, cut: &Cut, passes: &mut Vec<Vec<Vec3>>) {
        self.clear_in_steps(&cut.way_out, passes);
    }

    fn clear_in_steps(&self, way: &[Vec2], passes: &mut Vec<Vec<Vec3>>) {
        if way.len() < 2 {
            return;
        }
        for depth in &self.depths {
            passes.push(way.iter().map(|q| Vec3::new(q.x, q.y, -depth)).collect());
        }
    }

    fn climbs(&mut self, shape: &Shape, d: f64) -> Vec<Climb> {
        let (true, Some(v)) = (self.p.sharp_inside, &self.p.v) else {
            return Vec::new();
        };
        let Some(region) = shape.region.and_then(|i| self.regions.get(i)) else {
            return Vec::new();
        };
        let found = climbs(
            region,
            self.p.side,
            d,
            v.tip_diameter / 2.0 + d - self.p.cut_diameter() / 2.0,
        );
        let cone = (self.p.tool.diameter - v.tip_diameter) / 2.0 / v.tan_half();
        if !found.is_empty() && self.p.depth > cone + 1e-6 {
            self.missed.too_deep = true;
            return Vec::new();
        }
        found
    }

    fn wanted(&self, length: f64) -> usize {
        if self.p.tab_spacing > 0.0 {
            ((length / self.p.tab_spacing).round() as usize).max(1)
        } else {
            self.p.tabs
        }
    }

    /// As many tabs as fit with some cut between them: a line too short for all of them gets
    /// fewer.
    fn fit(&self, length: f64) -> usize {
        self.wanted(length)
            .min(((length / self.span).ceil() as usize).saturating_sub(1))
    }

    fn even_tabs(&self, pts: &[Vec2], closed: bool) -> Vec<Vec2> {
        let n = self.fit(length(pts, closed));
        if closed {
            return tab_centres(pts, n, self.span, self.p.tab_avoid_corners);
        }
        open_tab_centres(pts, n, self.span, self.p.tab_avoid_corners)
    }

    /// The stretches held for the tabs placed on this line, where it is long enough for one.
    fn placed(&mut self, pts: &[Vec2], closed: bool, shape: &Shape) -> Vec<(f64, f64)> {
        if shape.tabs.is_empty() {
            return Vec::new();
        }
        let reach = 2.0 * self.d.max(self.open_d).max(0.0) + 2.0 * self.skin + 0.5;
        let found = intervals(pts, closed, &shape.tabs, reach, self.lift);
        if !found.is_empty() && length(pts, closed) <= self.lift {
            self.missed.bare += 1;
            return Vec::new();
        }
        found
    }
}

/// One line as it is cut: run the way the tool goes, from where it starts.
struct Line<'a> {
    pts: &'a [Vec2],
    closed: bool,
    /// The stretches held up for tabs, along the line from its start.
    held: &'a [(f64, f64)],
    climbs: Vec<Climb>,
    dir: Direction,
    keep: Keep<'a>,
    /// Cut on the line itself.
    centred: bool,
    /// Whether its leads were counted.
    counted: std::cell::Cell<bool>,
}

/// One pass, and the leads it has, each from its outer end to the cut.
struct Cut {
    pts: Vec<Vec3>,
    way_in: Vec<Vec2>,
    way_out: Vec<Vec2>,
}

/// A region's outlines each on its own, an outline's final pass with its passes down. Where the
/// two do not pair up (one closed up between them) the region stays whole.
fn apart(shape: Shape) -> Vec<Shape> {
    let one = |down: Track, last: Option<Track>| Shape {
        down: vec![down],
        last: last.into_iter().collect(),
        region: shape.region,
        ..Shape::default()
    };
    if shape.last.is_empty() {
        return shape.down.iter().map(|t| one(t.clone(), None)).collect();
    }
    let turns = |t: &Track| signed_area(&t.pts) > 0.0;
    let pairs = shape.down.len() == shape.last.len()
        && shape.down.iter().zip(&shape.last).all(|(a, b)| {
            let boxes = Stop::around(&a.pts).zip(Stop::around(&b.pts));
            (!a.closed || turns(a) == turns(b))
                && boxes.is_some_and(|(a, b)| a.start.dist(b.start) <= a.lo.dist(a.hi))
        });
    if pairs {
        return shape
            .down
            .iter()
            .zip(&shape.last)
            .map(|(a, b)| one(a.clone(), Some(b.clone())))
            .collect();
    }
    vec![shape]
}

/// A line's length, a closed one's with the side back to its start.
fn length(pts: &[Vec2], closed: bool) -> f64 {
    if closed {
        return ring_length(pts);
    }
    pts.iter()
        .zip(pts.iter().skip(1))
        .map(|(a, b)| a.dist(*b))
        .sum()
}

fn length_xy(pts: &[Vec3]) -> f64 {
    pts.iter()
        .zip(pts.iter().skip(1))
        .map(|(a, b)| Vec2::new(a.x, a.y).dist(Vec2::new(b.x, b.y)))
        .sum()
}

/// The stretches of a line held for the tabs at `centres`, those within `within` of it.
fn intervals(
    pts: &[Vec2],
    closed: bool,
    centres: &[Vec2],
    within: f64,
    lift: f64,
) -> Vec<(f64, f64)> {
    if closed {
        return tab_intervals(pts, centres, within, lift);
    }
    open_tab_intervals(pts, centres, within, lift)
}

/// The points `length` on round a closed ring from `from` along it. The laser's overcut reads
/// them too (`laser.rs`), as Profile's `finish` does.
pub(crate) fn stretch(ring: &[Vec2], from: f64, length: f64) -> Vec<Vec2> {
    let round = ring_length(ring);
    if round <= 1e-9 || !round.is_finite() {
        return Vec::new();
    }
    let mut skip = from.rem_euclid(round);
    if round - skip < 1e-6 {
        skip = 0.0;
    }
    let mut left = length.min(round);
    let mut out = Vec::new();
    for (a, b) in ring
        .iter()
        .cycle()
        .zip(ring.iter().cycle().skip(1))
        .take(2 * ring.len() + 1)
    {
        let l = a.dist(*b);
        if skip >= l {
            skip -= l;
            continue;
        }
        let here = l - skip;
        let end = skip + here.min(left);
        let t = end / l;
        out.push(Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
        left -= here.min(left);
        skip = 0.0;
        if left <= 1e-12 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::region::seg_dist;
    use cad_geom::det;
    use cad_geom::ring::Ring;
    use cad_geom::vec_geom::Vec2Geom;
    use cad_values::{Vec2, Vec3};

    use super::{
        orient, profile, profile_lines, Direction, OpenSide, Pass, ProfileError, ProfileSpec, Side,
        StartAt, TabShape, ToolSpec, Toolpath,
    };
    use crate::lead::{LeadShape, LeadSpec};
    use crate::order::CutOrder;
    use crate::ramp::RampShape;
    use crate::region::{distance_to_loops, Region};

    fn v2(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// A rectangle's loop, anticlockwise (upstream's `rect`).
    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Ring<Vec2> {
        Ring::new(vec![v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)])
    }
    fn rect_region() -> Vec<Region> {
        vec![Region {
            outer: rect(0.0, 0.0, 40.0, 20.0),
            holes: vec![],
        }]
    }
    /// A 40 x 20 plate with a 10 x 6 hole in it (upstream's `plate_with_hole`).
    fn plate_with_hole() -> Vec<Region> {
        vec![Region {
            outer: rect(0.0, 0.0, 40.0, 20.0),
            holes: vec![rect(15.0, 7.0, 25.0, 13.0)],
        }]
    }
    /// An end mill of diameter `d` (upstream's `end_mill`): 2 mm a pass, the rest upstream's
    /// default — its step-over, the default's 0.4 of its own diameter, is `d`'s.
    fn end_mill(d: f64) -> ToolSpec {
        ToolSpec {
            diameter: d,
            pass_depth: 2.0,
            stepover_width: 0.4 * d,
            ..ToolSpec::default()
        }
    }

    /// A toolpath's points, every pass's once each (upstream's `pts`).
    fn pts(op: &Toolpath) -> Vec<Vec3> {
        op.passes.iter().flat_map(Pass::points).copied().collect()
    }

    /// The shoelace area of points in the XY plane (upstream's 3D `signed_area`).
    fn area_xy(l: &[Vec3]) -> f64 {
        let n = l.len();
        (0..n)
            .map(|i| l[i].x * l[(i + 1) % n].y - l[(i + 1) % n].x * l[i].y)
            .sum::<f64>()
            / 2.0
    }

    /// Length of a pass's points that stay at height `z` (upstream's `length_at`).
    fn length_at(pass: &Pass, z: f64) -> f64 {
        pass.moves
            .windows(2)
            .filter(|w| (w[0].to.z - z).abs() < 1e-9 && (w[1].to.z - z).abs() < 1e-9)
            .map(|w| det::hypot(w[1].to.x - w[0].to.x, w[1].to.y - w[0].to.y))
            .sum()
    }

    /// The stretches of a pass held up over tabs (above `floor`), each as its points (upstream's
    /// `tab_runs`).
    fn tab_runs(pass: &Pass, floor: f64) -> Vec<Vec<Vec3>> {
        let mut runs: Vec<Vec<Vec3>> = Vec::new();
        let mut run: Vec<Vec3> = Vec::new();
        for m in &pass.moves {
            if m.to.z > floor + 1e-6 {
                run.push(m.to);
            } else if !run.is_empty() {
                runs.push(std::mem::take(&mut run));
            }
        }
        if !run.is_empty() {
            runs.push(run);
        }
        runs
    }

    /// Two 30x30 squares, 40 mm apart (upstream's `two_squares`).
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

    /// Each pass's depth and which square it is in (upstream's `levels_and_shapes`).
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

    /// Upstream's `assert_shape_by_shape`: the left square is finished, every depth, before the
    /// right one starts, and each square goes down depth by depth.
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

    /// A 4x4 square running anticlockwise: signed area +16.
    fn ccw_square() -> Vec<Vec2> {
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(0.0, 4.0),
        ]
    }

    #[test]
    fn orient_keeps_the_material_on_the_tool_right_for_climb() {
        // Hand-checked against the rule: material inside a clockwise loop, or outside a
        // counter-clockwise one, is on the right; climb wants it there, conventional the other
        // side. The four combinations of (material inside, loop anticlockwise) decide whether
        // the anticlockwise square is reversed.
        // Material inside, loop anticlockwise: material on the left, so climb reverses it to
        // clockwise and conventional keeps it.
        let climb = orient(ccw_square(), true, Direction::Climb);
        assert_eq!(
            climb,
            vec![
                Vec2::new(0.0, 4.0),
                Vec2::new(4.0, 4.0),
                Vec2::new(4.0, 0.0),
                Vec2::new(0.0, 0.0),
            ],
            "climb reverses the anticlockwise loop when the material is inside"
        );
        assert_eq!(
            orient(ccw_square(), true, Direction::Conventional),
            ccw_square()
        );
        // Material outside, loop anticlockwise: material already on the right, so climb keeps
        // it and conventional reverses it.
        assert_eq!(orient(ccw_square(), false, Direction::Climb), ccw_square());
        let conv = orient(ccw_square(), false, Direction::Conventional);
        assert_eq!(
            conv,
            vec![
                Vec2::new(0.0, 4.0),
                Vec2::new(4.0, 4.0),
                Vec2::new(4.0, 0.0),
                Vec2::new(0.0, 0.0),
            ]
        );
    }

    #[test]
    fn orient_takes_the_clockwise_loop_the_other_way_round() {
        // The same square clockwise: the material side of each direction flips with the loop's
        // own winding, so the reversals above flip with it.
        let cw = vec![
            Vec2::new(0.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(0.0, 0.0),
        ];
        assert_eq!(
            orient(cw.clone(), true, Direction::Climb),
            cw,
            "material inside a clockwise loop is already on the right"
        );
        assert_eq!(
            orient(cw.clone(), true, Direction::Conventional),
            ccw_square(),
            "conventional reverses it"
        );
        assert_eq!(orient(cw.clone(), false, Direction::Conventional), cw);
        assert_eq!(orient(cw, false, Direction::Climb), ccw_square());
    }

    #[test]
    fn orient_treats_a_degenerate_loop_as_clockwise() {
        // A two-point "loop" has no area: not counter-clockwise, so it orients as a clockwise
        // one (upstream's `signed_area > 0` test does the same): material inside is already on
        // the right for climb, and conventional reverses it.
        let sliver = vec![Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0)];
        assert_eq!(orient(sliver.clone(), true, Direction::Climb), sliver);
        assert_eq!(
            orient(sliver, true, Direction::Conventional),
            vec![Vec2::new(4.0, 0.0), Vec2::new(0.0, 0.0)]
        );
    }

    // The tests below are upstream's `profile_*` and shape-order tests (crates/engine/tests/
    // ops.rs), ported with their numbers: the points, the counts and the warning strings are
    // upstream's, and the ported offsets (the same `cavalier_contours` version), tabs, ramps and
    // simplify must reproduce them.

    #[test]
    fn profile_outside_keeps_the_tool_radius_off_the_part() {
        let p = ProfileSpec {
            tool: end_mill(3.0),
            depth: 6.0,
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        let op = profile(&rect_region(), &p).unwrap();
        assert_eq!(op.passes.len(), 3, "6 mm in 2 mm passes");
        let loops = vec![rect(0.0, 0.0, 40.0, 20.0)];
        for q in pts(&op) {
            let inside = q.x > 0.0 && q.x < 40.0 && q.y > 0.0 && q.y < 20.0;
            assert!(!inside, "tool centre inside the part at {q:?}");
            let d = distance_to_loops(v2(q.x, q.y), &loops);
            assert!(
                (d - 1.5).abs() < 0.01,
                "tool centre {d:.4} mm from the edge, want 1.5"
            );
        }
        assert!((op.deepest() - 6.0).abs() < 1e-9);
    }

    #[test]
    fn profile_climb_and_conventional_run_opposite_ways() {
        let base = ProfileSpec {
            tool: end_mill(3.0),
            depth: 2.0,
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        let climb = profile(&rect_region(), &base).unwrap();
        let conv = profile(
            &rect_region(),
            &ProfileSpec {
                direction: Direction::Conventional,
                ..base.clone()
            },
        )
        .unwrap();
        // Outside cut, CW spindle: climb keeps the part on the right, so the tool runs clockwise.
        assert!(area_xy(&pts(&climb)) < 0.0, "climb outside = clockwise");
        assert!(
            area_xy(&pts(&conv)) > 0.0,
            "conventional outside = counter-clockwise"
        );
        // Inside cut: climb runs counter-clockwise.
        let inside = profile(
            &rect_region(),
            &ProfileSpec {
                side: Side::Inside,
                ..base
            },
        )
        .unwrap();
        assert!(
            area_xy(&pts(&inside)) > 0.0,
            "climb inside = counter-clockwise"
        );
    }

    #[test]
    fn profile_outside_of_a_plate_with_a_hole_cuts_into_the_hole() {
        let p = ProfileSpec {
            tool: end_mill(3.0),
            depth: 2.0,
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        let op = profile(&plate_with_hole(), &p).unwrap();
        assert_eq!(op.passes.len(), 2, "around the outside and around the hole");
        let hole_pass = op
            .passes
            .iter()
            .find(|pass| pass.points().all(|q| q.x > 10.0 && q.x < 30.0))
            .expect("a pass in the hole");
        for q in hole_pass.points() {
            let d = distance_to_loops(v2(q.x, q.y), &[rect(15.0, 7.0, 25.0, 13.0)]);
            assert!(
                q.x > 15.0 && q.x < 25.0 && q.y > 7.0 && q.y < 13.0 && (d - 1.5).abs() < 0.01,
                "{q:?}"
            );
        }
    }

    #[test]
    fn profile_tabs_hold_the_part() {
        let p = ProfileSpec {
            tool: end_mill(3.0),
            depth: 6.0,
            tabs: 4,
            tab_length: 5.0,
            tab_thickness: 2.0,
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        let op = profile(&rect_region(), &p).unwrap();
        let last = &op.passes[2];
        let low: Vec<_> = last.points().filter(|q| (q.z + 6.0).abs() < 1e-9).collect();
        let tab: Vec<_> = last.points().filter(|q| (q.z + 4.0).abs() < 1e-9).collect();
        assert!(
            !low.is_empty() && !tab.is_empty(),
            "final pass dips to -6 and lifts to -4 over tabs"
        );
        // Total lifted length = 4 tabs x (5 mm tab + 3 mm tool).
        let lifted: f64 = last
            .moves
            .windows(2)
            .filter(|w| (w[0].to.z + 4.0).abs() < 1e-9 && (w[1].to.z + 4.0).abs() < 1e-9)
            .map(|w| det::hypot(w[1].to.x - w[0].to.x, w[1].to.y - w[0].to.y))
            .sum();
        assert!(
            (lifted - 32.0).abs() < 0.05,
            "lifted {lifted:.3} mm, want 32"
        );
        // Earlier passes (above the tab top) are not touched.
        assert!(op.passes[0].points().all(|q| (q.z + 2.0).abs() < 1e-9));
    }

    #[test]
    fn profile_shapes_too_short_for_their_tabs_get_as_many_as_fit_and_a_warning() {
        // Outside a 3 mm tool, each tab lifts the cut 12 + 3 = 15 mm. The 40 x 20 plate's cut is
        // 129.4 mm round (room for 8), the 10 x 10 square's 49.4 (room for 3), the 1 x 1 square's
        // 13.4 (none).
        let regions = vec![
            Region {
                outer: rect(0.0, 0.0, 40.0, 20.0),
                holes: vec![],
            },
            Region {
                outer: rect(60.0, 0.0, 70.0, 10.0),
                holes: vec![],
            },
            Region {
                outer: rect(80.0, 0.0, 81.0, 1.0),
                holes: vec![],
            },
        ];
        let p = ProfileSpec {
            tool: end_mill(3.0),
            depth: 6.0,
            tabs: 4,
            tab_length: 12.0,
            tab_thickness: 2.0,
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        let op = profile(&regions, &p).unwrap();
        let lifted = |i: usize| length_at(&op.passes[i], -4.0);
        assert!(
            (lifted(2) - 4.0 * 15.0).abs() < 0.05,
            "the plate keeps its 4: {:.2}",
            lifted(2)
        );
        assert!(
            (lifted(5) - 3.0 * 15.0).abs() < 0.05,
            "the square gets 3: {:.2}",
            lifted(5)
        );
        assert!(lifted(8) < 1e-9, "the small square gets none");
        assert_eq!(op.warnings.len(), 2, "{:?}", op.warnings);
        assert_eq!(
            op.warnings[0],
            "1 shape is too short for a tab and will cut free: each tab takes 15.0 mm of the cut"
        );
        assert_eq!(
            op.warnings[1],
            "1 shape has room for fewer tabs than asked, as few as 3"
        );
        // (Upstream also asserts the G-code writer names these warnings after the operation;
        // that is the feature crate's, P2.)
        // Shapes with room for all their tabs give no warning.
        let p = ProfileSpec { tabs: 3, ..p };
        assert!(profile(&regions[..2], &p).unwrap().warnings.is_empty());
    }

    #[test]
    fn profile_tabs_by_spacing_follow_each_shapes_size() {
        // The plate's cut is 129.4 mm round: a tab every 30 mm gives 4 (129.4 / 30 = 4.3).
        let tabs = |spacing: f64| {
            let p = ProfileSpec {
                tool: end_mill(3.0),
                depth: 6.0,
                tab_spacing: spacing,
                tab_length: 5.0,
                tab_thickness: 2.0,
                ramp_angle_deg: 0.0,
                ..ProfileSpec::default()
            };
            let op = profile(&rect_region(), &p).unwrap();
            assert!(op.warnings.is_empty(), "{:?}", op.warnings);
            length_at(&op.passes[2], -4.0) / 8.0
        };
        assert!((tabs(30.0) - 4.0).abs() < 0.01);
        assert!((tabs(15.0) - 9.0).abs() < 0.01);
        // However far apart, every shape gets one.
        assert!((tabs(1000.0) - 1.0).abs() < 0.01);
        // The count is ignored when spaced.
        let p = ProfileSpec {
            tool: end_mill(3.0),
            tabs: 7,
            tab_spacing: 30.0,
            tab_length: 5.0,
            tab_thickness: 2.0,
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        assert!(
            (length_at(&profile(&rect_region(), &p).unwrap().passes[2], -4.0) - 32.0).abs() < 0.05
        );
    }

    #[test]
    fn profile_ramped_tabs_ride_over_without_stopping() {
        let tool = end_mill(3.0);
        let flat = ProfileSpec {
            tool: tool.clone(),
            depth: 6.0,
            tabs: 4,
            tab_length: 5.0,
            tab_thickness: 2.0,
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        let ramped = ProfileSpec {
            tab_shape: TabShape::Ramped,
            ..flat.clone()
        };
        let (f, r) = (
            profile(&rect_region(), &flat).unwrap(),
            profile(&rect_region(), &ramped).unwrap(),
        );
        let vertical = |pass: &Pass| {
            pass.moves
                .windows(2)
                .filter(|w| {
                    det::hypot(w[0].to.x - w[1].to.x, w[0].to.y - w[1].to.y) < 1e-9
                        && (w[0].to.z - w[1].to.z).abs() > 1e-9
                })
                .count()
        };
        assert_eq!(
            vertical(&f.passes[2]),
            8,
            "flat tabs: up and down at each of 4 tabs"
        );
        assert_eq!(
            vertical(&r.passes[2]),
            0,
            "ramped tabs: no stop to move in Z"
        );
        // The tab's full height is as long as a flat tab's.
        assert!(
            (length_at(&r.passes[2], -4.0) - 32.0).abs() < 0.05,
            "{:.3}",
            length_at(&r.passes[2], -4.0)
        );
        // The ramps go down no faster than the plunge rate (feed 1000, plunge 300 mm/min), and
        // they are there: the steepest move is that steep.
        let mut steepest: f64 = 0.0;
        for w in r.passes[2].moves.windows(2) {
            let (a, b) = (&w[0].to, &w[1].to);
            let len = det::hypot(det::hypot(b.x - a.x, b.y - a.y), b.z - a.z);
            if len > 1e-9 {
                steepest = steepest.max((a.z - b.z) / len * tool.feed);
            }
            assert!(b.z >= -6.0 - 1e-9 && b.z <= -4.0 + 1e-9, "{b:?}");
        }
        assert!(
            (steepest - tool.plunge_feed).abs() < 1.0,
            "steepest descent {steepest:.1} mm/min"
        );
        assert!(
            r.passes[..2]
                .iter()
                .zip(&f.passes[..2])
                .all(|(a, b)| a.moves.len() == b.moves.len()),
            "passes above the tab top are untouched"
        );
        // The ramps take room: 5 + 3 mm on top plus 2 / 0.31 mm each side, 20.7 mm in all. A
        // shape with too little room for 4 of those gets fewer.
        let r = profile(
            &[Region {
                outer: rect(0.0, 0.0, 15.0, 15.0),
                holes: vec![],
            }],
            &ramped,
        )
        .unwrap();
        assert!(
            r.warnings.iter().any(|w| w.contains("as few as 3")),
            "{:?}",
            r.warnings
        );
    }

    #[test]
    fn profile_ramped_tabs_with_a_ramped_entry_and_a_final_pass() {
        let p = ProfileSpec {
            tool: end_mill(3.0),
            depth: 6.0,
            tabs: 3,
            tab_shape: TabShape::Ramped,
            tab_length: 5.0,
            tab_thickness: 2.0,
            ramp_angle_deg: 3.0,
            final_pass: 0.3,
            ..ProfileSpec::default()
        };
        let op = profile(&rect_region(), &p).unwrap();
        assert!(op.warnings.is_empty(), "{:?}", op.warnings);
        for pass in &op.passes[2..] {
            // Below the tab top only between tabs, and the tabs' full height is there on every pass.
            assert!(pass.points().all(|q| q.z >= -6.0 - 1e-9 && q.z <= 0.0));
            assert!(
                length_at(pass, -4.0) > 3.0 * 8.0 - 0.1,
                "{:.3}",
                length_at(pass, -4.0)
            );
        }
        let last = op.passes.last().unwrap();
        assert!(
            last.moves
                .windows(2)
                .all(
                    |w| det::hypot(w[0].to.x - w[1].to.x, w[0].to.y - w[1].to.y) > 1e-9
                        || (w[0].to.z - w[1].to.z).abs() < 1e-9
                        || w[0].to.z > -4.0 - 1e-9
                ),
            "the final pass only moves straight down on its way in"
        );
    }

    #[test]
    fn profile_tabs_keep_off_corners_when_asked() {
        // Outside the 40 x 20 plate with a 3 mm tool, the cut runs straight 1.5 mm out from each
        // side and round an arc at each corner. Five tabs, evenly spaced, land two on the arcs.
        let on_a_side = |q: Vec3| {
            let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
            ((near(q.x, -1.5) || near(q.x, 41.5)) && (-1e-3..=20.001).contains(&q.y))
                || ((near(q.y, -1.5) || near(q.y, 21.5)) && (-1e-3..=40.001).contains(&q.x))
        };
        for shape in [TabShape::Flat, TabShape::Ramped] {
            let p = ProfileSpec {
                tool: end_mill(3.0),
                depth: 6.0,
                tabs: 5,
                tab_length: 3.0,
                tab_thickness: 1.0,
                tab_shape: shape,
                ramp_angle_deg: 0.0,
                ..ProfileSpec::default()
            };
            let last = |avoid: bool| {
                profile(
                    &rect_region(),
                    &ProfileSpec {
                        tab_avoid_corners: avoid,
                        ..p.clone()
                    },
                )
                .unwrap()
                .passes
                .last()
                .unwrap()
                .clone()
            };
            let (before, after) = (tab_runs(&last(false), -6.0), tab_runs(&last(true), -6.0));
            assert_eq!(before.len(), 5, "{shape:?}");
            assert_eq!(after.len(), 5, "{shape:?}: every tab is kept");
            assert!(
                before.iter().any(|r| !r.iter().all(|&q| on_a_side(q))),
                "{shape:?}: evenly spaced, some tab is on a corner"
            );
            for r in &after {
                assert!(
                    r.iter().all(|&q| on_a_side(q)),
                    "{shape:?}: a tab (ramps and all) is on a corner: {r:?}"
                );
            }
        }
    }

    #[test]
    fn profile_tabs_stay_put_where_there_is_no_straight_stretch() {
        // A circle is curved all round: its tabs stay evenly spaced.
        let circle: Vec<Vec2> = (0..360)
            .map(|k| {
                let a = f64::from(k).to_radians();
                v2(25.0 * det::cos(a), 25.0 * det::sin(a))
            })
            .collect();
        let p = ProfileSpec {
            tool: end_mill(3.0),
            depth: 6.0,
            tabs: 4,
            tab_length: 5.0,
            tab_thickness: 2.0,
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        let region = vec![Region {
            outer: Ring::new(circle),
            holes: vec![],
        }];
        let a = profile(&region, &p).unwrap();
        let b = profile(
            &region,
            &ProfileSpec {
                tab_avoid_corners: true,
                ..p
            },
        )
        .unwrap();
        assert_eq!(pts(&a), pts(&b));
    }

    #[test]
    fn profile_tabs_off_corners_on_a_big_sheet_part() {
        // A 1200 x 600 mm part with tabs every 150 mm: placing them stays quick, and they all fit.
        let regions = vec![Region {
            outer: rect(0.0, 0.0, 1200.0, 600.0),
            holes: vec![],
        }];
        let p = ProfileSpec {
            tool: end_mill(6.35),
            depth: 18.0,
            tab_spacing: 150.0,
            tab_avoid_corners: true,
            tab_shape: TabShape::Ramped,
            tab_length: 8.0,
            tab_thickness: 3.0,
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        let started = std::time::Instant::now();
        let op = profile(&regions, &p).unwrap();
        assert!(
            started.elapsed().as_secs_f64() < 2.0,
            "{:?}",
            started.elapsed()
        );
        assert!(op.warnings.is_empty(), "{:?}", op.warnings);
        assert_eq!(tab_runs(op.passes.last().unwrap(), -18.0).len(), 24);
    }

    #[test]
    fn profile_final_pass_leaves_a_skin_then_takes_it_off_at_full_depth() {
        let p = ProfileSpec {
            tool: end_mill(3.0),
            depth: 6.0,
            ramp_angle_deg: 0.0,
            final_pass: 0.25,
            ..ProfileSpec::default()
        };
        let op = profile(&rect_region(), &p).unwrap();
        assert_eq!(op.passes.len(), 4, "three passes down, then the final pass");
        let edge = vec![rect(0.0, 0.0, 40.0, 20.0)];
        let off = |pass: &Pass| {
            pass.points()
                .map(|q| distance_to_loops(v2(q.x, q.y), &edge))
                .fold(0.0_f64, f64::max)
        };
        for pass in &op.passes[..3] {
            assert!(
                (off(pass) - 1.75).abs() < 0.01,
                "a pass down leaves 0.25 mm: {:.4}",
                off(pass)
            );
        }
        let last = &op.passes[3];
        assert!(
            (off(last) - 1.5).abs() < 0.01,
            "the final pass is on the part's size"
        );
        assert!(
            last.points().all(|q| (q.z + 6.0).abs() < 1e-9),
            "the final pass is all at full depth"
        );
        // Same direction as the rest: climb, outside, clockwise.
        assert!(area_xy(&last.points().copied().collect::<Vec<Vec3>>()) < 0.0);
    }

    #[test]
    fn profile_final_pass_keeps_the_tabs_in_line() {
        let p = ProfileSpec {
            tool: end_mill(3.0),
            depth: 6.0,
            tabs: 4,
            tab_length: 5.0,
            tab_thickness: 2.0,
            ramp_angle_deg: 0.0,
            final_pass: 0.3,
            ..ProfileSpec::default()
        };
        let op = profile(&rect_region(), &p).unwrap();
        assert_eq!(op.passes.len(), 4);
        // The tabs' centres, from the deepest pass down and from the final pass, lie side by side.
        let centres = |pass: &Pass| -> Vec<Vec2> {
            let mut out = Vec::new();
            let mut run: Vec<Vec3> = Vec::new();
            for m in &pass.moves {
                let q = m.to;
                if (q.z + 4.0).abs() < 1e-9 {
                    run.push(q);
                } else if !run.is_empty() {
                    let (a, b) = (run[0], run[run.len() - 1]);
                    out.push(v2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0));
                    run.clear();
                }
            }
            out
        };
        let (down, fin) = (centres(&op.passes[2]), centres(&op.passes[3]));
        assert_eq!(down.len(), 4, "{down:?}");
        assert_eq!(fin.len(), 4, "{fin:?}");
        for c in &fin {
            let near = down
                .iter()
                .map(|d| det::hypot(d.x - c.x, d.y - c.y))
                .fold(f64::MAX, f64::min);
            assert!(
                near < 0.5,
                "a final-pass tab at {c:?} has no tab beside it in the passes down"
            );
        }
    }

    /// The bottom of the material a tool of radius `r` leaves at (x, y): the lowest it goes there.
    fn left_at(op: &Toolpath, r: f64, x: f64, y: f64) -> f64 {
        let at = v2(x, y);
        op.passes
            .iter()
            .flat_map(|p| p.moves.windows(2))
            .filter(|w| seg_dist(at, v2(w[0].to.x, w[0].to.y), v2(w[1].to.x, w[1].to.y)) < r)
            .map(|w| w[0].to.z.min(w[1].to.z))
            .fold(0.0, f64::min)
    }

    #[test]
    fn a_tab_at_the_start_or_in_a_corner_is_left_whole() {
        // A 40 mm square cut out from inside, 6 mm deep, with 2 mm thick, 5 mm long tabs. The
        // cut's corner is the ring's first point: a tab is placed on it, 1 mm to each side of it
        // and in the middle of an edge. What is left there is measured from every pass.
        let part = vec![Region {
            outer: rect(0.0, 0.0, 40.0, 40.0),
            holes: vec![],
        }];
        let r = 1.5;
        for final_pass in [0.0, 1.0] {
            for ramp_angle_deg in [0.0, 5.0] {
                for tab_shape in [TabShape::Flat, TabShape::Ramped] {
                    for (x, y) in [(0.0, 0.0), (2.5, 0.0), (0.0, 2.5), (20.0, 0.0)] {
                        let p = ProfileSpec {
                            tool: end_mill(2.0 * r),
                            depth: 6.0,
                            side: Side::Inside,
                            tab_length: 5.0,
                            tab_thickness: 2.0,
                            tab_shape,
                            ramp_angle_deg,
                            final_pass,
                            placed_tabs: vec![Some(v2(x, y))],
                            order: Some(CutOrder::AsSelected),
                            ..ProfileSpec::default()
                        };
                        let op = profile(&part, &p).unwrap();
                        let what = format!(
                            "({x}, {y}) final {final_pass} ramp {ramp_angle_deg} {tab_shape:?}"
                        );
                        // On the cut's own line, a tool's radius inside the edge.
                        let (cx, cy) = (x.max(r), y.max(r));
                        let up = left_at(&op, r, cx, cy);
                        assert!((up + 4.0).abs() < 1e-6, "{what}: cut to {up}");
                        // Its length, along the edge it is on: 5 mm, less where the corner is.
                        if x == 20.0 {
                            for dx in [-2.4, 2.4] {
                                let up = left_at(&op, r, cx + dx, cy);
                                assert!((up + 4.0).abs() < 1e-6, "{what} at {dx}: cut to {up}");
                            }
                        }
                        assert!(op.warnings.is_empty(), "{what}: {:?}", op.warnings);
                    }
                }
            }
        }
    }

    #[test]
    fn even_tabs_in_the_corners_are_held_on_every_pass() {
        // Two even tabs on a square's inside cut fall in opposite corners. With a 1 mm final pass
        // the passes down turn 1.41 mm from the final one's corners.
        let part = vec![Region {
            outer: rect(0.0, 0.0, 40.0, 40.0),
            holes: vec![],
        }];
        let tabs_on = |final_pass: f64| {
            let p = ProfileSpec {
                tool: end_mill(3.0),
                depth: 6.0,
                side: Side::Inside,
                tabs: 2,
                tab_length: 5.0,
                tab_thickness: 2.0,
                ramp_angle_deg: 0.0,
                final_pass,
                ..ProfileSpec::default()
            };
            let op = profile(&part, &p).unwrap();
            let deep = |pass: &&Pass| pass.moves.iter().any(|m| m.to.z < -6.0 + 1e-6);
            op.passes
                .iter()
                .filter(deep)
                .map(|pass| length_at(pass, -4.0))
                .collect::<Vec<f64>>()
        };
        for final_pass in [0.0, 1.0] {
            let held = tabs_on(final_pass);
            assert_eq!(held.len(), if final_pass > 0.0 { 2 } else { 1 });
            // Each tab: 5 mm and the tool's 3 mm.
            assert!(
                held.iter().all(|l| (l - 16.0).abs() < 1e-6),
                "final {final_pass}: {held:?}"
            );
        }
    }

    #[test]
    fn profile_final_pass_needs_a_side_and_less_than_the_radius() {
        let base = ProfileSpec {
            tool: end_mill(3.0),
            depth: 2.0,
            final_pass: 0.25,
            ..ProfileSpec::default()
        };
        // The messages are the crate's contract: upstream's, verbatim (the Display of each).
        let on_the_line = profile(
            &rect_region(),
            &ProfileSpec {
                side: Side::On,
                ..base.clone()
            },
        )
        .unwrap_err();
        assert_eq!(on_the_line, ProfileError::FinalPassOnTheLine);
        assert_eq!(
            on_the_line.to_string(),
            "profile: a final pass needs Side inside or outside (on the line leaves nothing to take off)"
        );
        let too_wide = profile(
            &rect_region(),
            &ProfileSpec {
                final_pass: 1.5,
                ..base.clone()
            },
        )
        .unwrap_err();
        assert_eq!(too_wide, ProfileError::FinalPassTooWide);
        assert_eq!(
            too_wide.to_string(),
            "profile: the final pass must be less than the tool's radius"
        );
        let negative = profile(
            &rect_region(),
            &ProfileSpec {
                final_pass: -0.1,
                ..base.clone()
            },
        )
        .unwrap_err();
        assert_eq!(negative, ProfileError::FinalPassNegative);
        assert_eq!(
            negative.to_string(),
            "profile: the final pass can't be negative"
        );
        assert!(profile(
            &rect_region(),
            &ProfileSpec {
                side: Side::Inside,
                ..base
            }
        )
        .is_ok());
    }

    #[test]
    fn a_ramp_too_shallow_to_reach_depth_is_an_error() {
        // The review's probe: a 50 mm square, the default 3.175 mm tool, a 1e-9° ramp. The ramp
        // would travel some 3e11 mm to reach a pass's depth, far past the point cap, so
        // `ramp_closed` refuses it. The operation must error, not skip the depth: before this
        // the passes down were dropped and the final pass plunged to full depth beside a slot
        // that was never cut — and with no final pass the operation read as no passes at all.
        let region = vec![Region {
            outer: rect(0.0, 0.0, 50.0, 50.0),
            holes: vec![],
        }];
        let err = profile(
            &region,
            &ProfileSpec {
                ramp_angle_deg: 1e-9,
                final_pass: 0.5,
                ..ProfileSpec::default()
            },
        )
        .unwrap_err();
        assert_eq!(err, ProfileError::RampTooShallow);
        assert_eq!(
            err.to_string(),
            "profile: the ramp angle is too shallow to reach depth"
        );
        // Without the final pass the same refusal, where the old skip read as no passes at all.
        let err = profile(
            &region,
            &ProfileSpec {
                ramp_angle_deg: 1e-9,
                ..ProfileSpec::default()
            },
        )
        .unwrap_err();
        assert_eq!(err, ProfileError::RampTooShallow);
    }

    #[test]
    fn a_bad_allowance_or_step_is_refused() {
        // Carvepath had no such checks: it passed both to the offset, where a non-finite distance
        // made cavalier's spatial index panic in a dev build and cut nothing in a release one, and
        // a step of 0 or less left every offset arc a single chord, gouging the part's corners
        // (the re-review's probe). Upstream divided by the step and hung.
        let err = profile(
            &rect_region(),
            &ProfileSpec {
                allowance: f64::NAN,
                ..ProfileSpec::default()
            },
        )
        .unwrap_err();
        assert_eq!(err, ProfileError::AllowanceNotFinite);
        assert_eq!(err.to_string(), "profile: the allowance must be finite");
        for step in [f64::INFINITY, 0.0, -1.0] {
            let err = profile(
                &rect_region(),
                &ProfileSpec {
                    step,
                    ..ProfileSpec::default()
                },
            )
            .unwrap_err();
            assert_eq!(err, ProfileError::StepNotPositive);
            assert_eq!(
                err.to_string(),
                "profile: the step must be positive and finite"
            );
        }
    }

    #[test]
    fn a_tool_the_operation_cannot_cut_with_is_refused() {
        // Upstream's `Tool::validate` ran here in Carvepath, and its messages are the crate's
        // contract, prefixed with the operation's name. The checks are negated comparisons, so a
        // NaN is refused too, and each carries `is_finite`, so an infinity is refused too (the
        // re-review's probe: `> 0.0` alone let an infinite diameter or pass depth through, and
        // `profile()` returned `Ok` with no passes and `pocket()` said "the tool is too large").
        // (The 0.05–0.95 step-over fraction is a tool-kind check the feature crate's tool makes,
        // P2.1; here the step-over is a width.)
        let cases: Vec<(ToolSpec, &str)> = vec![
            (
                ToolSpec {
                    diameter: 0.0,
                    ..ToolSpec::default()
                },
                "profile: tool diameter must be positive",
            ),
            (
                ToolSpec {
                    diameter: f64::INFINITY,
                    ..ToolSpec::default()
                },
                "profile: tool diameter must be positive",
            ),
            (
                ToolSpec {
                    feed: f64::NAN,
                    ..ToolSpec::default()
                },
                "profile: feeds must be positive",
            ),
            (
                ToolSpec {
                    plunge_feed: -1.0,
                    ..ToolSpec::default()
                },
                "profile: feeds must be positive",
            ),
            (
                ToolSpec {
                    feed: f64::INFINITY,
                    ..ToolSpec::default()
                },
                "profile: feeds must be positive",
            ),
            (
                ToolSpec {
                    plunge_feed: f64::INFINITY,
                    ..ToolSpec::default()
                },
                "profile: feeds must be positive",
            ),
            (
                ToolSpec {
                    pass_depth: 0.0,
                    ..ToolSpec::default()
                },
                "profile: pass depth must be positive",
            ),
            (
                ToolSpec {
                    pass_depth: f64::INFINITY,
                    ..ToolSpec::default()
                },
                "profile: pass depth must be positive",
            ),
            (
                ToolSpec {
                    stepover_width: 0.0,
                    ..ToolSpec::default()
                },
                "profile: step-over width must be positive, finite and no more than the tool's diameter",
            ),
            (
                ToolSpec {
                    stepover_width: 10.0,
                    ..ToolSpec::default()
                },
                "profile: step-over width must be positive, finite and no more than the tool's diameter",
            ),
            (
                ToolSpec {
                    stepover_width: f64::INFINITY,
                    ..ToolSpec::default()
                },
                "profile: step-over width must be positive, finite and no more than the tool's diameter",
            ),
        ];
        for (tool, message) in cases {
            let err = profile(
                &rect_region(),
                &ProfileSpec {
                    tool: tool.clone(),
                    ..ProfileSpec::default()
                },
            )
            .unwrap_err();
            assert!(
                matches!(err, ProfileError::Tool(_)),
                "tool {tool:?} is a tool refusal"
            );
            assert_eq!(err.to_string(), message, "tool {tool:?}");
        }
    }

    #[test]
    fn profile_ramps_in_at_the_angle() {
        let p = ProfileSpec {
            tool: end_mill(3.0),
            depth: 4.0,
            ramp_angle_deg: 5.0,
            ..ProfileSpec::default()
        };
        let op = profile(&rect_region(), &p).unwrap();
        let slope = det::tan(5f64.to_radians());
        for pass in &op.passes {
            for w in pass.moves.windows(2) {
                let (a, b) = (&w[0].to, &w[1].to);
                let h = det::hypot(b.x - a.x, b.y - a.y);
                assert!(
                    a.z - b.z <= h * slope + 1e-6,
                    "descends too steeply {a:?} -> {b:?}"
                );
            }
        }
        assert_eq!(
            op.passes[1].moves[0].to.z, -2.0,
            "second pass starts where the first left off"
        );
    }

    #[test]
    fn a_profile_of_several_shapes_finishes_each_before_the_next() {
        let p = ProfileSpec {
            tool: end_mill(6.0),
            depth: 6.0,
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        let op = profile(&two_squares(), &p).unwrap();
        assert_eq!(op.passes.len(), 6, "two shapes, three depths");
        assert_shape_by_shape(&op, &[2.0, 4.0, 6.0]);
    }

    /// An L-shaped part with a hole, and a small square close beside it.
    fn close_parts() -> Vec<Region> {
        let l = [
            [0.0, 0.0],
            [60.0, 0.0],
            [60.0, 20.0],
            [25.0, 20.0],
            [25.0, 50.0],
            [0.0, 50.0],
        ];
        vec![
            Region {
                outer: Ring::new(l.iter().map(|&[x, y]| v2(x, y)).collect()),
                holes: vec![rect(6.0, 6.0, 18.0, 18.0)],
            },
            Region {
                outer: rect(34.0, 29.0, 50.0, 45.0),
                holes: vec![],
            },
        ]
    }

    /// Points every 0.2 mm along a toolpath's feed moves below the surface.
    fn walked(op: &Toolpath) -> Vec<Vec3> {
        let mut out = Vec::new();
        for pass in &op.passes {
            for w in pass.moves.windows(2) {
                let (a, b) = (w[0].to, w[1].to);
                if w[1].rapid {
                    assert!(
                        a.z.min(b.z) > 0.0 || a.x == b.x && a.y == b.y,
                        "a rapid across {a:?} {b:?}"
                    );
                    continue;
                }
                let n = (det::hypot(b.x - a.x, b.y - a.y) / 0.2).ceil().max(1.0) as usize;
                out.extend(
                    (0..=n)
                        .map(|k| a + (b - a) * (k as f64 / n as f64))
                        .filter(|q| q.z < -1e-9),
                );
            }
        }
        out
    }

    #[test]
    fn no_way_of_cutting_enters_a_part_or_misses_its_outline() {
        let parts = close_parts();
        let r = 3.0;
        let leads = [LeadShape::None, LeadShape::Straight, LeadShape::Arc];
        let ramps = [RampShape::Along, RampShape::BackAndForth, RampShape::Spiral];
        let starts = [
            StartAt::Outline,
            StartAt::Nearest,
            StartAt::TopRight,
            StartAt::Picked,
        ];
        let mut tried = 0;
        for direction in [Direction::Climb, Direction::Conventional] {
            for shape in leads {
                for ramp in ramps {
                    for start in starts {
                        for extra in 0..4 {
                            let p = ProfileSpec {
                                tool: end_mill(2.0 * r),
                                depth: 5.0,
                                direction,
                                order: Some(CutOrder::Optimized),
                                start,
                                start_points: vec![Some(v2(60.0, 10.0)), Some(v2(12.0, 6.0))],
                                lead: LeadSpec {
                                    shape,
                                    length: 5.0,
                                    angle_deg: 45.0,
                                    radius: 3.0,
                                    out: extra % 2 == 0,
                                },
                                overcut: if extra == 1 { 4.0 } else { 0.0 },
                                final_pass: if extra >= 2 { 0.5 } else { 0.0 },
                                final_pass_reversed: extra == 3,
                                sharp_outside: extra == 3,
                                ramp,
                                ramp_distance: if extra == 2 { 15.0 } else { 0.0 },
                                ramp_on_lead: extra == 1,
                                ramp_angle_deg: 10.0,
                                ..ProfileSpec::default()
                            };
                            let op = profile(&parts, &p).unwrap();
                            let what =
                                format!("{direction:?} {shape:?} {ramp:?} {start:?} {extra}");
                            let all = walked(&op);
                            for q in &all {
                                assert!(q.z >= -5.0 - 1e-9, "{what}: {q:?} is too deep");
                                for part in &parts {
                                    let at = v2(q.x, q.y);
                                    let d = part.edge_distance(at);
                                    assert!(
                                        !part.contains(at) && d > r - 0.03,
                                        "{what}: {q:?} is {d} from a part"
                                    );
                                }
                            }
                            // The bottom is reached all the way round every outline.
                            let bottom: Vec<Vec3> =
                                all.iter().filter(|q| q.z < -5.0 + 1e-6).copied().collect();
                            for l in parts.iter().flat_map(Region::loops) {
                                for (a, b) in l.edges() {
                                    for k in 0..=10 {
                                        let q = *a + (*b - *a) * (f64::from(k) / 10.0);
                                        let d = bottom
                                            .iter()
                                            .map(|m| det::hypot(m.x - q.x, m.y - q.y))
                                            .fold(f64::MAX, f64::min);
                                        // An inside corner is as near as a round tool comes.
                                        assert!(
                                            d < r * std::f64::consts::SQRT_2 + 0.1,
                                            "{what}: {q:?} is left uncut by {d}"
                                        );
                                    }
                                }
                            }
                            tried += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(tried, 2 * 3 * 3 * 4 * 4);
    }

    #[test]
    fn a_lead_with_no_room_is_shortened_or_left_out_and_says_so() {
        // A 14 mm hole round a 6 mm tool: an 11 mm lead cannot fit inside.
        let part = vec![Region {
            outer: rect(0.0, 0.0, 60.0, 60.0),
            holes: vec![rect(23.0, 23.0, 37.0, 37.0)],
        }];
        let p = ProfileSpec {
            tool: end_mill(6.0),
            order: Some(CutOrder::AsSelected),
            lead: LeadSpec {
                shape: LeadShape::Straight,
                length: 40.0,
                angle_deg: 60.0,
                radius: 3.0,
                out: true,
            },
            ramp_angle_deg: 0.0,
            ..ProfileSpec::default()
        };
        let op = profile(&part, &p).unwrap();
        assert!(
            op.notes.iter().any(|w| w.contains("lead")),
            "{:?}",
            op.notes
        );
        for q in walked(&op) {
            let at = v2(q.x, q.y);
            assert!(
                !part[0].contains(at) && part[0].edge_distance(at) > 3.0 - 0.03,
                "{q:?}"
            );
        }
    }

    #[test]
    fn open_lines_are_cut_on_them_or_beside_them() {
        let line = vec![v2(0.0, 0.0), v2(40.0, 0.0), v2(40.0, 30.0)];
        for (open_side, at) in [
            (OpenSide::On, 0.0),
            (OpenSide::Left, 3.0),
            (OpenSide::Right, -3.0),
        ] {
            for direction in [Direction::Climb, Direction::Conventional] {
                let p = ProfileSpec {
                    tool: end_mill(6.0),
                    depth: 3.0,
                    direction,
                    open_side,
                    order: Some(CutOrder::AsSelected),
                    ..ProfileSpec::default()
                };
                let op = profile_lines(&[], std::slice::from_ref(&line), &p).unwrap();
                let ys: Vec<f64> = walked(&op)
                    .iter()
                    .filter(|q| q.z < -3.0 + 1e-6 && q.x > 5.0 && q.x < 30.0)
                    .map(|q| q.y)
                    .collect();
                assert!(
                    !ys.is_empty() && ys.iter().all(|y| (y - at).abs() < 1e-6),
                    "{open_side:?} {direction:?}: {ys:?}"
                );
            }
        }
    }

    #[test]
    fn placed_tabs_hold_where_they_are_and_lost_ones_are_counted() {
        let p = ProfileSpec {
            tool: end_mill(6.0),
            depth: 4.0,
            order: Some(CutOrder::AsSelected),
            placed_tabs: vec![
                Some(v2(10.0, 0.0)),
                Some(v2(40.0, 12.0)),
                None,
                Some(v2(500.0, 0.0)),
            ],
            ..ProfileSpec::default()
        };
        let op = profile(&rect_region(), &p).unwrap();
        assert!(
            op.warnings
                .iter()
                .any(|w| w.contains('2') && w.contains("tab")),
            "{:?}",
            op.warnings
        );
        let last = op.passes.last().unwrap();
        let runs = tab_runs(last, -4.0);
        let held = |x: f64, y: f64| {
            let at = v2(x, y);
            let flat = |a: &Vec3, b: &Vec3| seg_dist(at, v2(a.x, a.y), v2(b.x, b.y)) < 1e-6;
            runs.iter().any(|run| {
                run.windows(2)
                    .any(|w| (w[0].z + 2.5).abs() < 1e-9 && flat(&w[0], &w[1]))
            })
        };
        assert!(held(10.0, -3.0) && held(43.0, 12.0), "{runs:?}");
    }

    #[test]
    fn a_v_bit_cuts_beside_the_line_as_wide_as_its_cone() {
        let v = crate::chamfer::VBitSpec {
            angle_deg: 90.0,
            tip_diameter: 0.0,
            ..Default::default()
        };
        let p = ProfileSpec {
            tool: end_mill(12.0),
            v: Some(v),
            depth: 2.0,
            order: Some(CutOrder::AsSelected),
            ..ProfileSpec::default()
        };
        // At 2 mm a 90 degree cone is 4 mm wide: its side runs 2 mm from the outline.
        let op = profile(&rect_region(), &p).unwrap();
        let bottom: Vec<Vec3> = walked(&op)
            .into_iter()
            .filter(|q| q.z < -2.0 + 1e-6 && q.x > 5.0 && q.x < 35.0)
            .collect();
        assert!(
            !bottom.is_empty()
                && bottom
                    .iter()
                    .all(|q| (q.y + 2.0).abs() < 1e-6 || (q.y - 22.0).abs() < 1e-6),
            "{bottom:?}"
        );
    }

    /// A slot only the final pass fits in is cut, and so is every shape beside it, whatever the
    /// order.
    #[test]
    fn a_shape_only_the_final_pass_fits_in_keeps_its_place_in_the_order() {
        let shapes = [
            rect(0.0, 0.0, 6.5, 40.0),
            rect(100.0, 0.0, 160.0, 40.0),
            rect(200.0, 0.0, 206.5, 40.0),
        ];
        let regions: Vec<Region> = shapes
            .iter()
            .map(|r| Region {
                outer: r.clone(),
                holes: Vec::new(),
            })
            .collect();
        for count in 1..=regions.len() {
            for start in [StartAt::Outline, StartAt::Nearest] {
                for order in [
                    None,
                    Some(CutOrder::AsSelected),
                    Some(CutOrder::Optimized),
                    Some(CutOrder::LeftToRight),
                ] {
                    let p = ProfileSpec {
                        tool: end_mill(6.0),
                        side: Side::Inside,
                        final_pass: 0.5,
                        start,
                        order,
                        ..ProfileSpec::default()
                    };
                    let op = profile(&regions[..count], &p).unwrap();
                    let cut: Vec<f64> = [3.0, 103.0, 203.0]
                        .into_iter()
                        .filter(|x| {
                            op.passes.iter().any(|ps| {
                                ps.points()
                                    .any(|q| (q.x - x).abs() < 0.01 && q.z < -p.depth + 1e-6)
                            })
                        })
                        .collect();
                    assert_eq!(cut.len(), count, "{order:?} {start:?}: {cut:?}");
                }
            }
        }
    }

    /// Where the passes down can't go, the line the part is left at is cut level by level before
    /// the final pass: a slot too narrow for them, one inside a wider shape, a hole, a narrow neck
    /// between two wide places. Nowhere is cut more than a pass deeper than it was.
    #[test]
    fn a_place_only_the_final_pass_fits_in_is_cut_level_by_level() {
        let alone = |outer: Ring<Vec2>| Region {
            outer,
            holes: Vec::new(),
        };
        let neck: Ring<Vec2> = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 16.75),
            (70.0, 16.75),
            (70.0, 0.0),
            (110.0, 0.0),
            (110.0, 40.0),
            (70.0, 40.0),
            (70.0, 23.25),
            (40.0, 23.25),
            (40.0, 40.0),
            (0.0, 40.0),
        ]
        .into_iter()
        .map(|(x, y)| v2(x, y))
        .collect::<Vec<Vec2>>()
        .into();
        let holed = Region {
            outer: rect(0.0, 0.0, 100.0, 100.0),
            holes: vec![rect(40.0, 30.0, 46.5, 70.0)],
        };
        // Each with the middle of its narrow place, where only the final pass goes.
        let cases = [
            (
                alone(rect(0.0, 0.0, 6.5, 40.0)),
                Side::Inside,
                v2(3.25, 20.0),
            ),
            (alone(neck), Side::Inside, v2(55.0, 20.0)),
            (holed, Side::Outside, v2(43.25, 50.0)),
        ];
        for (k, (region, side, middle)) in cases.into_iter().enumerate() {
            for ramp in [RampShape::Along, RampShape::BackAndForth, RampShape::Spiral] {
                for order in [None, Some(CutOrder::Optimized)] {
                    for reversed in [false, true] {
                        let p = ProfileSpec {
                            tool: end_mill(6.0),
                            side,
                            depth: 18.0,
                            final_pass: 0.5,
                            final_pass_reversed: reversed,
                            ramp,
                            order,
                            ..ProfileSpec::default()
                        };
                        let step = p.tool.pass_depth;
                        let op = profile(std::slice::from_ref(&region), &p).unwrap();
                        let mut at = 0.0_f64;
                        for pass in &op.passes {
                            let pts: Vec<Vec3> = pass.points().copied().collect();
                            let here = pts
                                .iter()
                                .zip(pts.iter().skip(1))
                                .filter(|(a, b)| {
                                    let (a, b) = (v2(a.x, a.y), v2(b.x, b.y));
                                    seg_dist(middle, a, b) < 1.0
                                })
                                .map(|(a, b)| a.z.min(b.z))
                                .fold(0.0, f64::min);
                            // A spiral goes down once round each level in one pass.
                            if ramp != RampShape::Spiral {
                                assert!(
                                    here >= at - step - 1e-6,
                                    "{k} {ramp:?} {order:?}: from {at} to {here}"
                                );
                            }
                            at = at.min(here);
                        }
                        assert!(
                            (at + 18.0).abs() < 1e-6,
                            "{k} {ramp:?}: it is cut through: {at}"
                        );
                        if ramp == RampShape::Spiral {
                            let first = op
                                .passes
                                .iter()
                                .flat_map(Pass::points)
                                .find(|q| v2(q.x, q.y).dist(middle) < 25.0)
                                .unwrap();
                            assert!(first.z >= -step - 1e-6, "{k} {order:?}: in at {}", first.z);
                        }
                    }
                }
            }
        }
    }

    /// A shape the passes down go all the way round is cut as it was: each level, then one lap.
    #[test]
    fn a_final_pass_beside_the_passes_down_stays_one_lap() {
        for side in [Side::Inside, Side::Outside] {
            let region = Region {
                outer: rect(0.0, 0.0, 60.0, 40.0),
                holes: Vec::new(),
            };
            let p = ProfileSpec {
                tool: end_mill(6.0),
                side,
                depth: 18.0,
                final_pass: 0.5,
                ..ProfileSpec::default()
            };
            let levels = (p.depth / p.tool.pass_depth).ceil() as usize;
            let op = profile(&[region], &p).unwrap();
            assert_eq!(op.passes.len(), levels + 1, "{side:?}");
        }
    }

    /// The final pass's lead goes down no further than a pass at a time, whatever the ramp.
    #[test]
    fn the_final_pass_s_lead_is_cut_level_by_level() {
        for ramp in [RampShape::Along, RampShape::BackAndForth, RampShape::Spiral] {
            for out in [false, true] {
                let p = ProfileSpec {
                    tool: end_mill(6.0),
                    depth: 18.0,
                    final_pass: 0.5,
                    ramp,
                    lead: LeadSpec {
                        shape: LeadShape::Straight,
                        length: 12.0,
                        out,
                        ..LeadSpec::default()
                    },
                    ..ProfileSpec::default()
                };
                let op = profile(&rect_region(), &p).unwrap();
                let (last, before) = op.passes.split_last().unwrap();
                for at in [last.points().next(), last.points().last()] {
                    let at = at.unwrap();
                    let here = Vec2::new(at.x, at.y);
                    let cut = before
                        .iter()
                        .flat_map(|ps| ps.moves.windows(2))
                        .map(|w| (w[0].to, w[1].to))
                        .filter(|(a, b)| {
                            seg_dist(here, Vec2::new(a.x, a.y), Vec2::new(b.x, b.y)) < 1.0
                        })
                        .map(|(a, b)| a.z.max(b.z))
                        .fold(0.0, f64::min);
                    assert!(
                        cut - at.z <= p.tool.pass_depth + 1e-6,
                        "{ramp:?} {out}: {} over {cut}",
                        at.z
                    );
                }
            }
        }
    }
}
