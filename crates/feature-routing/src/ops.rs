//! Every 2D operation's parameters, as the design keeps them: the defaults and the enums the forms
//! offer. The checks the operations run on them are `solidcore-toolpath`'s, after the tool's own
//! [`Tool::validate`](crate::Tool::validate).

use serde::{Deserialize, Serialize};

use crate::source::CurvePoint;
use crate::tool::{Tool, ToolKind};

/// Which way round the cut the tool travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Climb,
    Conventional,
}

/// Which side of the region the cut is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Cut outside the region (the region is the part).
    Outside,
    /// Cut inside the region (the region is a hole or opening).
    Inside,
    /// Tool centre on the outline.
    On,
}

/// How a Profile's or a Pocket's depth is split into passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PassesBy {
    /// Equal passes, each at most the tool's pass depth: how every one was cut before.
    #[default]
    Tool,
    /// A number of equal passes.
    Count,
    /// Equal passes by the tool's pass depth, then a last pass of a set thickness.
    Last,
    /// Each pass's depth.
    Each,
}

impl PassesBy {
    /// The passes as the maths reads them, from the setting and its value.
    pub fn spec(self, count: u32, last: f64, each: &[f64]) -> solidcore_toolpath::Passes {
        match self {
            PassesBy::Tool => solidcore_toolpath::Passes::Tool,
            PassesBy::Count => solidcore_toolpath::Passes::Count(count as usize),
            PassesBy::Last => solidcore_toolpath::Passes::Last(last),
            PassesBy::Each => solidcore_toolpath::Passes::Each(each.to_vec()),
        }
    }
}

/// The order a toolpath's shapes or holes are cut in. A shape inside another is always cut
/// before the one round it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CutOrder {
    /// As they were picked.
    #[default]
    AsSelected,
    /// Each next one the nearest left, for the least travel.
    Optimized,
    LeftToRight,
    BottomToTop,
    /// Row by row from the bottom, the rows run in turn to the right and to the left.
    Grid,
}

/// Where a cut starts on each shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StartAt {
    /// Where the shape's outline does (a V-carve: where the machine's X0 Y0 is nearest).
    #[default]
    Outline,
    /// Nearest to where the tool comes from.
    Nearest,
    BottomLeft,
    Bottom,
    BottomRight,
    Left,
    Right,
    TopLeft,
    Top,
    TopRight,
    /// At the places picked.
    Picked,
}

/// How the tool comes onto a cut from the waste beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Lead {
    /// It goes in on the cut.
    #[default]
    None,
    /// Along a straight line at an angle to the cut.
    Straight,
    /// Along an arc that runs into the cut.
    Arc,
}

/// How the tool goes down into each pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RampStyle {
    /// Down along the cut, which then goes once round at depth.
    #[default]
    Smooth,
    /// Out along the cut and back while going down.
    Zigzag,
    /// Down all the way round, never lifting.
    Spiral,
}

/// Which side of an open line the cut is on, seen along it from its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenSide {
    #[default]
    On,
    Left,
    Right,
}

/// When a raster clearing goes round the edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgePass {
    First,
    #[default]
    Last,
    None,
}

/// The shape of a holding tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabShape {
    /// The tool stops, lifts straight up, crosses the tab and plunges again.
    #[default]
    Flat,
    /// The tool ramps up onto the tab and down the far side without stopping.
    Ramped,
}

/// Cutting a closed profile.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ProfileParams {
    pub tool: Tool,
    /// Cut depth, mm (to the bottom of the material for a cut-out).
    pub depth: f64,
    pub side: Side,
    pub direction: Direction,
    /// Material left on the part, mm (negative cuts into it).
    pub allowance: f64,
    /// Ramp-in angle along the path, degrees (0: plunge).
    pub ramp_angle_deg: f64,
    /// Holding tabs per closed loop (0: none), when `tab_spacing` is 0.
    pub tabs: usize,
    /// One tab every this far along each loop, mm (0: `tabs` per loop instead).
    pub tab_spacing: f64,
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
    /// How the depth is split into passes: by the tool's pass depth unless set. `pass_count`,
    /// `last_pass` and `pass_depths` are read only by their own choice.
    pub passes: PassesBy,
    /// [`PassesBy::Count`]: how many equal passes.
    pub pass_count: u32,
    /// [`PassesBy::Last`]: the last pass's thickness, mm.
    pub last_pass: f64,
    /// [`PassesBy::Each`]: each pass's depth from the start depth, mm, deepest last.
    pub pass_depths: Vec<f64>,
    pub step: f64,
    /// How far below the material's top the cut starts, mm; `depth` is measured from there.
    pub start_depth: f64,
    /// The order the shapes are cut in. None: each region's outline before its holes, the way
    /// profiles saved before there was a choice were cut.
    pub order: Option<CutOrder>,
    pub start_at: StartAt,
    /// [`StartAt::Picked`]'s places.
    pub start_points: Vec<CurvePoint>,
    pub lead: Lead,
    /// How far the tool runs before it is on the cut, mm.
    pub lead_length: f64,
    /// A straight lead's angle to the cut, degrees.
    pub lead_angle_deg: f64,
    /// An arc lead's radius, mm.
    pub lead_radius: f64,
    /// Leave the cut the same way.
    pub lead_out: bool,
    /// How far each pass goes on past where it started, mm.
    pub overcut: f64,
    /// The last pass goes the other way round.
    pub final_pass_reversed: bool,
    pub sharp_outside_corners: bool,
    /// A V-bit climbs into the inside corners.
    pub sharp_inside_corners: bool,
    pub ramp: RampStyle,
    /// How far along the cut the tool goes down in each pass, mm (0: at `ramp_angle_deg`).
    pub ramp_distance: f64,
    /// Go down on the lead instead of on the cut.
    pub ramp_on_lead: bool,
    /// Tabs placed by hand: with any, they take the place of the counted ones.
    pub tab_points: Vec<CurvePoint>,
    /// The side open lines are cut on.
    pub open_side: OpenSide,
}

impl ProfileParams {
    /// A new toolpath's: the defaults, its shapes cut in the order they were picked. One saved
    /// before there was a choice holds no order, and is cut as it was.
    pub fn fresh() -> Self {
        Self { order: Some(CutOrder::AsSelected), ..Self::default() }
    }
}

impl Default for ProfileParams {
    fn default() -> Self {
        ProfileParams {
            tool: Tool::default(),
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
            passes: PassesBy::Tool,
            pass_count: 2,
            last_pass: 0.5,
            pass_depths: Vec::new(),
            step: 0.15,
            start_depth: 0.0,
            order: None,
            start_at: StartAt::Outline,
            start_points: Vec::new(),
            lead: Lead::None,
            lead_length: 5.0,
            lead_angle_deg: 45.0,
            lead_radius: 3.0,
            lead_out: false,
            overcut: 0.0,
            final_pass_reversed: false,
            sharp_outside_corners: false,
            sharp_inside_corners: false,
            ramp: RampStyle::Smooth,
            ramp_distance: 0.0,
            ramp_on_lead: false,
            tab_points: Vec::new(),
            open_side: OpenSide::On,
        }
    }
}

/// How a pocket's floor is cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PocketStyle {
    /// Concentric loops following the outline.
    Offset,
    /// Back-and-forth lines at `raster_angle_deg`, then a pass around the edge.
    Raster,
}

/// Clearing a region down to a depth.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PocketParams {
    pub tool: Tool,
    pub depth: f64,
    pub style: PocketStyle,
    /// Which way round its loops and walls the tool travels (a raster's lines run both ways).
    /// A design from before pockets had the choice was cut climb.
    pub direction: Direction,
    pub raster_angle_deg: f64,
    /// Material left on the walls, mm.
    pub allowance: f64,
    pub ramp_angle_deg: f64,
    /// Material left on the walls by the clearing, then cut away by one last lap of each wall
    /// at full depth, mm (0: none). The floor is cleared as before.
    pub final_pass: f64,
    /// How the depth is split into passes: by the tool's pass depth unless set. `pass_count`,
    /// `last_pass` and `pass_depths` are read only by their own choice.
    pub passes: PassesBy,
    /// [`PassesBy::Count`]: how many equal passes.
    pub pass_count: u32,
    /// [`PassesBy::Last`]: the last pass's thickness, mm.
    pub last_pass: f64,
    /// [`PassesBy::Each`]: each pass's depth from the start depth, mm, deepest last.
    pub pass_depths: Vec<f64>,
    pub step: f64,
    /// How far below the material's top the pocket starts, mm; `depth` is measured from there.
    pub start_depth: f64,
    /// The tools that run after `tool`, in order: each cuts what those before it could not reach.
    pub more_tools: Vec<Tool>,
    /// When a raster goes round the edge.
    pub edge_pass: EdgePass,
    /// How far along the cut the tool goes down in each pass, mm (0: at `ramp_angle_deg`).
    pub ramp_distance: f64,
    pub order: CutOrder,
    /// A finishing pocket: the earlier pocket of the job whose cut it finishes, by id. It cuts that
    /// pocket's shapes to its depth, and only what its tool could not reach (corners and narrow
    /// places) and the material it left on the walls; not the floor. Its own depth and start depth
    /// are not read. None: an ordinary pocket. Saved only when set, so other pockets save the same
    /// bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rest_from: Option<crate::job::ToolpathId>,
    /// What the job holds for `rest_from`, read by [`crate::Job::resolved`] before computing: never
    /// saved or read from a file or a command, and written into the inputs' fingerprint, so a
    /// change to the earlier pocket makes this one out of date.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub after: Option<After>,
}

/// What a finishing pocket cuts after, as its job holds it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum After {
    /// The pockets it finishes, in the order they run, the first the one the others finish.
    Pockets(Vec<PocketParams>),
    /// Why it cannot be cut: the earlier pocket is gone, or is not ahead of it.
    Refused(String),
}

impl Default for PocketParams {
    fn default() -> Self {
        PocketParams {
            tool: Tool::default(),
            depth: 3.0,
            style: PocketStyle::Offset,
            direction: Direction::Climb,
            raster_angle_deg: 0.0,
            allowance: 0.0,
            ramp_angle_deg: 3.0,
            final_pass: 0.0,
            passes: PassesBy::Tool,
            pass_count: 2,
            last_pass: 0.5,
            pass_depths: Vec::new(),
            step: 0.15,
            start_depth: 0.0,
            more_tools: Vec::new(),
            edge_pass: EdgePass::Last,
            ramp_distance: 0.0,
            order: CutOrder::AsSelected,
            rest_from: None,
            after: None,
        }
    }
}

/// Drilling the sketch's circles.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct DrillParams {
    pub tool: Tool,
    pub depth: f64,
    /// Depth of each peck, mm (0: drill in one go).
    pub peck: f64,
    /// After each peck: true lifts clear of the hole, false lifts `retract_gap` to break the chip.
    pub full_retract: bool,
    /// The short retract's lift, and the gap above the last peck the tool comes back down to
    /// quickly, mm (it was a fixed 0.5).
    pub retract_gap: f64,
    /// Pause at the bottom, seconds.
    pub dwell_s: f64,
    /// Pause after every peck as well, not only at the bottom.
    pub dwell_each_peck: bool,
    /// Only circles with a diameter in this range, mm (0: no limit).
    pub min_diameter: f64,
    pub max_diameter: f64,
    /// How far below the material's top the cut starts, mm; its depth is measured from there.
    pub start_depth: f64,
    /// The order the holes are drilled in.
    pub order: CutOrder,
}

impl Default for DrillParams {
    fn default() -> Self {
        DrillParams {
            tool: Tool { kind: ToolKind::Drill, diameter: 3.0, feed: 300.0, plunge_feed: 300.0, ..Tool::default() },
            depth: 6.0,
            peck: 2.0,
            full_retract: true,
            retract_gap: solidcore_toolpath::RETRACT_GAP,
            dwell_s: 0.0,
            dwell_each_peck: false,
            min_diameter: 0.0,
            max_diameter: 0.0,
            start_depth: 0.0,
            order: CutOrder::Optimized,
        }
    }
}

/// Keyhole slots for hanging, one from each picked circle's centre.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct KeyholeParams {
    /// The keyhole bit.
    pub tool: Tool,
    /// The depth of the slot's floor, mm: at least the bit's head height.
    pub depth: f64,
    /// The slot's length, from the circle's centre to the far end's, mm.
    pub length: f64,
    /// The slot's direction, degrees anticlockwise from +X: 90 runs it up, for hanging.
    pub angle_deg: f64,
    /// How far below the material's top the cut starts, mm; its depth is measured from there.
    pub start_depth: f64,
    /// The order the slots are cut in.
    pub order: CutOrder,
}

impl Default for KeyholeParams {
    fn default() -> Self {
        KeyholeParams {
            tool: Tool {
                kind: ToolKind::Keyhole,
                diameter: 9.525,
                neck_diameter: 4.7625,
                flute_length: 3.175,
                feed: 600.0,
                plunge_feed: 250.0,
                rpm: 16000.0,
                ..Tool::default()
            },
            depth: 8.0,
            length: 12.0,
            angle_deg: 90.0,
            start_depth: 0.0,
            order: CutOrder::Optimized,
        }
    }
}

/// A chamfer along a region's edges, with a V-bit.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ChamferParams {
    /// A V-bit, or a ball nose cutting the face at `angle_deg`.
    pub tool: Tool,
    /// Width of the chamfer across the top face, mm (when sized by its width).
    pub width: f64,
    /// Sized by its width across the top or by its depth.
    pub size_by: ChamferSize,
    /// Depth of the chamfer, mm (when sized by its depth).
    pub depth: f64,
    /// How much deeper the cut goes along the same face, so the tip ends off the edge, mm (only
    /// with the line at the bevel's bottom).
    pub overcut: f64,
    /// Which end of the bevel the drawn line is at.
    pub line_at: ChamferLine,
    /// A ball nose's face angle from vertical, degrees (a V-bit's is half its own angle).
    pub angle_deg: f64,
    /// Outside: chamfer the edges of a part (air outside the region).
    /// Inside: chamfer the edges of a hole or pocket (air inside the region).
    pub side: Side,
    pub direction: Direction,
    pub step: f64,
    /// How far below the material's top the cut starts, mm; its depth is measured from there.
    pub start_depth: f64,
    /// The order the shapes are cut in.
    pub order: CutOrder,
}

impl Default for ChamferParams {
    fn default() -> Self {
        ChamferParams {
            tool: Tool { kind: ToolKind::VBit, angle_deg: 90.0, diameter: 12.7, pass_depth: 3.0, ..Tool::default() },
            width: 1.0,
            size_by: ChamferSize::Width,
            depth: 1.0,
            overcut: 0.0,
            line_at: ChamferLine::Bottom,
            angle_deg: 45.0,
            side: Side::Outside,
            direction: Direction::Climb,
            step: 0.15,
            start_depth: 0.0,
            order: CutOrder::AsSelected,
        }
    }
}

/// What sizes a chamfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChamferSize {
    /// Its width across the top face.
    #[default]
    Width,
    /// Its depth.
    Depth,
}

/// Which end of a chamfer's bevel the drawn line is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChamferLine {
    /// The bevel runs down to the line: an edge broken (the chamfer as it always was).
    #[default]
    Bottom,
    /// The bevel starts at the line on the top face and runs down away from it.
    Top,
}

impl ChamferParams {
    /// The chamfer's width across the top face: the one given, or the one its depth makes with
    /// the tool's face (a V-bit's half angle and flat tip, a ball nose's `angle_deg`).
    pub fn chamfer_width(&self) -> f64 {
        match self.size_by {
            ChamferSize::Width => self.width,
            ChamferSize::Depth if self.tool.kind == ToolKind::BallNose => self.depth * cad_geom::det::tan(self.angle_deg.to_radians()),
            ChamferSize::Depth => self.depth * self.tool.tan_half() + self.tool.tip_diameter / 2.0,
        }
    }
}

/// How an engraving's shapes are filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// Along the lines only.
    #[default]
    None,
    /// Closed shapes filled with loops following the outline.
    Offset,
    /// Closed shapes filled with back-and-forth lines.
    Raster,
    /// Closed shapes filled with back-and-forth lines and a second set at 90° to them.
    CrossHatch,
}

/// Quick engrave: the sketch's lines and filled shapes, carved at a depth.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct EngraveParams {
    /// A V-bit (or engraving cutter) or an end mill.
    pub tool: Tool,
    pub depth: f64,
    /// How many times the tool goes over the whole pattern, each time at the same depth.
    pub pass_count: u32,
    /// The cutter runs in a spring-loaded nose cone riding the top, standing `depth` out of it: the
    /// depth is set on the cutter, and the toolpath says so.
    pub nose_cone: bool,
    /// A diamond drag: a spring-loaded diamond V-bit scratching the lines with the spindle off,
    /// pressed `drag_pressure` into its spring instead of cutting to `depth`. The V-bit's tip
    /// diameter is the line's width.
    pub diamond_drag: bool,
    /// How far the diamond drag's tip goes below the top, mm: the spring's pre-load.
    pub drag_pressure: f64,
    pub fill: Fill,
    /// Fill line spacing as a fraction of the cut's width at depth.
    pub fill_stepover: f64,
    pub raster_angle_deg: f64,
    pub step: f64,
    /// How far below the material's top the cut starts, mm; its depth is measured from there.
    pub start_depth: f64,
    /// The order the shapes are cut in.
    pub order: CutOrder,
}

impl Default for EngraveParams {
    fn default() -> Self {
        EngraveParams {
            tool: Tool { kind: ToolKind::VBit, angle_deg: 30.0, tip_diameter: 0.2, pass_depth: 1.0, ..Tool::default() },
            depth: 0.3,
            pass_count: 1,
            nose_cone: false,
            diamond_drag: false,
            drag_pressure: 0.5,
            fill: Fill::None,
            fill_stepover: 0.5,
            raster_angle_deg: 0.0,
            step: 0.15,
            start_depth: 0.0,
            order: CutOrder::AsSelected,
        }
    }
}

/// Which ends of a fluted line ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FluteRamp {
    /// Full depth along the whole line.
    Full,
    /// Ramp down from the start.
    Start,
    /// Ramp up to the end.
    End,
    /// Both ends ramp: a flute that tapers in and out.
    #[default]
    Both,
}

/// Fluting: the tool runs along each open line, its depth following the ramp profile.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct FluteParams {
    /// Usually a ball nose or a V-bit.
    pub tool: Tool,
    pub depth: f64,
    pub ramp: FluteRamp,
    /// Length of each ramp, mm (0: half the line, a full taper).
    pub ramp_length: f64,
    /// Whether each ramp is given by its length or as a percentage of its line's length.
    pub ramp_by: RampBy,
    /// Each ramp as this percentage of its line's length, when `ramp_by` is percent.
    pub ramp_pct: f64,
    /// Smooth (eased) ramps instead of straight ones.
    pub smooth: bool,
    pub step: f64,
    /// How far below the material's top the cut starts, mm; its depth is measured from there.
    pub start_depth: f64,
    /// The order the shapes are cut in.
    pub order: CutOrder,
}

/// How a flute's ramps are sized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RampBy {
    /// By `ramp_length`, the same for every line.
    #[default]
    Length,
    /// By `ramp_pct` of each line's own length.
    Percent,
}

impl Default for FluteParams {
    fn default() -> Self {
        FluteParams {
            tool: Tool { kind: ToolKind::BallNose, diameter: 6.35, pass_depth: 3.0, ..Tool::default() },
            depth: 3.0,
            ramp: FluteRamp::Both,
            ramp_length: 0.0,
            ramp_by: RampBy::Length,
            ramp_pct: 25.0,
            smooth: true,
            step: 0.15,
            start_depth: 0.0,
            order: CutOrder::AsSelected,
        }
    }
}

/// Prism carving: each shape becomes a raised bevelled prism.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PrismParams {
    /// A V-bit: its angle sets the bevel.
    pub tool: Tool,
    /// Depth of the bevel at the shape's edge, mm. 0: deep enough that the
    /// widest part of each shape peaks exactly at the surface.
    pub height: f64,
    pub direction: Direction,
    pub step: f64,
    /// How far below the material's top the cut starts, mm; its depth is measured from there.
    pub start_depth: f64,
    /// The order the shapes are cut in.
    pub order: CutOrder,
}

impl Default for PrismParams {
    fn default() -> Self {
        PrismParams {
            tool: Tool { kind: ToolKind::VBit, angle_deg: 90.0, diameter: 25.4, pass_depth: 3.0, ..Tool::default() },
            height: 0.0,
            direction: Direction::Climb,
            step: 0.15,
            start_depth: 0.0,
            order: CutOrder::AsSelected,
        }
    }
}

/// Thread milling: helical passes round each circle.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct ThreadParams {
    /// A single-form thread mill: its cutting diameter.
    pub tool: Tool,
    /// Thread pitch, mm.
    pub pitch: f64,
    /// Length of thread down from the top, mm.
    pub length: f64,
    /// Internal (a threaded hole; the circle is the hole) or external (a
    /// threaded boss; the circle is the boss).
    pub internal: bool,
    pub right_hand: bool,
    /// Major diameter, mm (0: the circle's diameter).
    pub major_diameter: f64,
    /// Radial thread depth, mm (0: 0.6134 × pitch, ISO metric).
    pub thread_depth: f64,
    /// Radial passes to reach full thread depth.
    pub radial_passes: usize,
    pub min_diameter: f64,
    pub max_diameter: f64,
    /// How far below the material's top the cut starts, mm; its depth is measured from there.
    pub start_depth: f64,
    /// The order the shapes are cut in.
    pub order: CutOrder,
    /// How much looser the thread is cut, radially, mm: a hole's further out, a boss's further in.
    pub fit_allowance: f64,
    /// Climb (the default) or conventional; the thread's hand is kept either way.
    pub direction: Direction,
    /// The tool's thread points, one pitch apart: a turn cuts a band of that many.
    pub tool_points: u32,
    /// A hole's thread: bore the hole to the thread's minor diameter first.
    pub clear_first: bool,
}

impl Default for ThreadParams {
    fn default() -> Self {
        ThreadParams {
            tool: Tool { kind: ToolKind::ThreadMill, diameter: 4.0, feed: 300.0, plunge_feed: 200.0, ..Tool::default() },
            pitch: 1.0,
            length: 8.0,
            internal: true,
            right_hand: true,
            major_diameter: 0.0,
            thread_depth: 0.0,
            radial_passes: 2,
            min_diameter: 0.0,
            max_diameter: 0.0,
            start_depth: 0.0,
            order: CutOrder::AsSelected,
            fit_allowance: 0.0,
            direction: Direction::Climb,
            tool_points: 1,
            clear_first: false,
        }
    }
}

/// A V-carve inlay: the female pocket and the male plug carved as one job.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct InlayParams {
    /// Female pocket depth (flat depth of its V-carve), mm.
    pub pocket_depth: f64,
    /// Male start depth, mm: the male V-carve starts this far below the
    /// surface. The plug seats when its face is this deep in the pocket, so
    /// the gap under it is pocket_depth - start_depth.
    pub start_depth: f64,
    /// How far the male carve goes below its start depth, mm.
    pub male_depth: f64,
    /// Background around the male plug, mm.
    pub margin: f64,
    /// How far below the material's top the pocket starts, mm; `pocket_depth` is measured from
    /// there. The plug's carve has its own `start_depth`, which is something else.
    pub pocket_start_depth: f64,
    /// The plug's background runs out to the edges of the job's material, in place of the margin:
    /// the plug is then cut on its own sheet.
    pub plug_to_edge: bool,
}

/// The margin leaves room for a 1/4 in end mill between the slopes a 90 degree bit cuts 5 mm deep
/// (10 mm of slopes and 6.35 mm of tool): narrower, the plug's background is not cleared.
impl Default for InlayParams {
    fn default() -> Self {
        InlayParams { pocket_depth: 5.0, start_depth: 2.5, male_depth: 5.0, margin: 20.0, pocket_start_depth: 0.0, plug_to_edge: false }
    }
}

/// Room between the pocket and the plug when one toolpath cuts both, mm.
pub const INLAY_PLUG_GAP: f64 = 10.0;

/// A straight-sided inlay: a pocket and a plug, both cut with the pocket's end mill. Both are cut
/// from one shape whose every corner is rounded to the tool's radius, the plug shrunk by the
/// clearance, so the plug seats in the pocket with that gap all round.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct StraightInlayParams {
    /// The gap between the plug and the pocket's walls, on each side, mm.
    pub clearance: f64,
    /// How tall the plug stands: how deep its background is cleared, mm. At least the pocket's
    /// depth, so the plug reaches the pocket's floor.
    pub plug_height: f64,
    /// Background cleared around the plug, mm.
    pub margin: f64,
    /// The plug's background runs out to the edges of the job's material, in place of the margin:
    /// the plug is then cut on its own sheet.
    pub plug_to_edge: bool,
}

/// A tenth of a millimetre all round, the plug 1 mm taller than a pocket's default 3 mm depth to
/// plane off, and room round the plug for a 1/4 in end mill to clear it.
impl Default for StraightInlayParams {
    fn default() -> Self {
        StraightInlayParams { clearance: 0.1, plug_height: 4.0, margin: 10.0, plug_to_edge: false }
    }
}

/// The V-carve itself: the bit's angle and how deep it may go, the boundary sampling, and the flat
/// end mill that clears the floor where `max_depth` caps the bit.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct VCarveParams {
    /// Included angle of the V-bit, degrees (60, 90, …).
    pub bit_angle_deg: f64,
    /// Deepest the bit may go, mm (positive). Wider areas are left flat-capped.
    pub max_depth: f64,
    /// Boundary sampling step, mm. Smaller = more accurate, slower.
    pub step: f64,
    /// Leaf branches shorter than this are pruned as sampling noise, mm.
    pub spur_len: f64,
    /// Polyline simplification tolerance, mm.
    pub simplify_tol: f64,
    pub safe_z: f64,
    pub feed: f64,
    pub plunge_feed: f64,
    /// Flat end mill diameter for clearing the floor where `max_depth` caps the
    /// V-bit, mm. 0 = no clearing (the V-bit alone, flat-capped).
    pub flat_tool_diameter: f64,
    /// Clearing step-over as a fraction of the flat tool's diameter.
    pub stepover: f64,
    /// Clearing depth per layer, mm. 0 = the full depth in one layer.
    pub stepdown: f64,
    /// Highest ridge the V-bit may leave on a floor the end mill can't reach
    /// (narrower than the end mill), mm. Sets the spacing of extra V-bit floor
    /// passes. 0 = no extra passes.
    pub floor_ridge: f64,
    /// Carry the carve on into each outside corner so it comes out sharp.
    pub sharpen_corners: bool,
    /// End mill entry: ramp down along each clearing loop at this angle,
    /// degrees from horizontal. 0 = plunge straight down.
    pub ramp_angle_deg: f64,
    /// Spindle speed, rpm (M3 S...).
    pub rpm: f64,
    /// How far below the material's top a V-carve starts, mm (an inlay: its pocket's is
    /// [`InlayParams::pocket_start_depth`]).
    pub start_depth: f64,
    /// The clearing tools that run after the first, in order: each cuts what those before it
    /// could not reach.
    pub more_clear_tools: Vec<Tool>,
    /// How the floor is cleared, and the lines' angle.
    pub clear_style: PocketStyle,
    pub clear_angle_deg: f64,
    pub clear_direction: Direction,
    /// How far along the cut a clearing tool goes down in each layer, mm (0: at
    /// `ramp_angle_deg`).
    pub ramp_distance: f64,
    /// The order the shapes are carved in.
    pub order: CutOrder,
    /// Where the carving starts.
    pub start_at: StartAt,
    /// [`StartAt::Picked`]'s places.
    pub start_points: Vec<CurvePoint>,
}

impl Default for VCarveParams {
    fn default() -> Self {
        VCarveParams {
            bit_angle_deg: 60.0,
            max_depth: 3.0,
            step: 0.15,
            spur_len: 0.45,
            simplify_tol: 0.005,
            safe_z: 5.0,
            feed: 1000.0,
            plunge_feed: 300.0,
            flat_tool_diameter: 0.0,
            stepover: 0.4,
            stepdown: 0.0,
            floor_ridge: 0.1,
            sharpen_corners: false,
            ramp_angle_deg: 3.0,
            rpm: 18000.0,
            start_depth: 0.0,
            more_clear_tools: Vec::new(),
            clear_style: PocketStyle::Offset,
            clear_angle_deg: 0.0,
            clear_direction: Direction::Climb,
            ramp_distance: 0.0,
            order: CutOrder::Optimized,
            start_at: StartAt::Outline,
            start_points: Vec::new(),
        }
    }
}

impl VCarveParams {
    /// The spindle speed's limit — the one check solidcore's `VCarveSpec::validate` does not carry,
    /// because no spec holds it and it reaches the program's `S` word. The parameters' limits are
    /// not repeated here: `VCarveSpec::validate` runs them, more strictly (finiteness included, and
    /// `simplify_tol` besides), when the spec is built, and two validators of one value drift.
    pub fn validate(&self) -> Result<(), crate::RoutingError> {
        // The same rule as `Tool::validate`'s: 0 stays allowed, NaN and the infinities are out.
        if !(self.rpm >= 0.0 && self.rpm.is_finite()) {
            return crate::err("the spindle speed must be 0 or above");
        }
        Ok(())
    }
}

/// A texture: short scoops of a round-nosed bit in rows across the picked shapes, for a
/// hand-tooled look.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct TextureParams {
    /// A ball nose, bull nose or tapered ball nose.
    pub tool: Tool,
    /// The deepest any scoop goes, mm.
    pub depth: f64,
    /// A scoop's length, mm.
    pub length: f64,
    /// Between the rows, mm.
    pub spacing: f64,
    /// How much each scoop varies, 0 to 1: its length, its place, and its depth only shallower.
    pub spread: f64,
    /// The strokes' direction, degrees anticlockwise from +X.
    pub angle_deg: f64,
    /// Another seed, another pattern from the same settings.
    pub seed: u32,
    /// The shapes' flattening step, mm.
    pub step: f64,
    /// How far below the material's top the cut starts, mm; its depth is measured from there.
    pub start_depth: f64,
}

impl Default for TextureParams {
    fn default() -> Self {
        TextureParams {
            tool: Tool { kind: ToolKind::BallNose, diameter: 6.35, pass_depth: 3.0, ..Tool::default() },
            depth: 1.5,
            length: 25.0,
            spacing: 6.0,
            spread: 0.3,
            angle_deg: 0.0,
            seed: 1,
            step: 0.15,
            start_depth: 0.0,
        }
    }
}

/// Whether short strokes cross a sketch carving's lines, for shading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SketchHatch {
    /// The strokes along the lines only.
    #[default]
    None,
    /// Short strokes across the lines too.
    Across,
}

/// Sketch carving: the look of a pencil sketch along the picked lines, many short V-bit strokes
/// that wander a little and dip in and out, with hatching across them if asked for.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct SketchParams {
    /// A V-bit.
    pub tool: Tool,
    /// The deepest a stroke goes, mm.
    pub depth: f64,
    /// A stroke's length, mm.
    pub length: f64,
    /// How far along the line each stroke starts from the last, mm: at most the length.
    pub spacing: f64,
    /// How far a stroke may stray either side of the line, mm.
    pub wander: f64,
    /// Layers of strokes over each line, 1 to 5.
    pub layers: u32,
    /// Short strokes across the lines, or none.
    pub hatch: SketchHatch,
    /// A hatch stroke's length, mm.
    pub hatch_length: f64,
    /// How far apart the hatch strokes are along the line, mm.
    pub hatch_spacing: f64,
    /// The hatch strokes' angle to the line, degrees: above 0, below 180.
    pub hatch_angle_deg: f64,
    /// How much each stroke varies, 0 to 1: its length, its place, and its depth only shallower.
    pub spread: f64,
    /// Another seed, another pattern from the same settings.
    pub seed: u32,
    /// How far below the material's top the cut starts, mm; its depth is measured from there.
    pub start_depth: f64,
    /// The order the lines are carved in.
    pub order: CutOrder,
}

impl Default for SketchParams {
    fn default() -> Self {
        SketchParams {
            tool: Tool { kind: ToolKind::VBit, angle_deg: 60.0, diameter: 6.35, pass_depth: 1.0, ..Tool::default() },
            depth: 0.8,
            length: 12.0,
            spacing: 8.0,
            wander: 0.6,
            layers: 2,
            hatch: SketchHatch::None,
            hatch_length: 4.0,
            hatch_spacing: 1.5,
            hatch_angle_deg: 60.0,
            spread: 0.3,
            seed: 1,
            start_depth: 0.0,
            order: CutOrder::Optimized,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]
    use super::*;

    #[test]
    fn param_defaults_are_upstreams() {
        let p = ProfileParams::default();
        assert_eq!((p.depth, p.side, p.direction), (6.0, Side::Outside, Direction::Climb));
        assert_eq!((p.allowance, p.ramp_angle_deg, p.tabs, p.tab_spacing), (0.0, 3.0, 0, 0.0));
        assert_eq!((p.tab_shape, p.tab_avoid_corners, p.tab_length, p.tab_thickness), (TabShape::Flat, false, 6.0, 1.5));
        assert_eq!((p.final_pass, p.step), (0.0, 0.15));
        assert_eq!(p.tool, Tool::default());

        let p = PocketParams::default();
        assert_eq!((p.depth, p.style, p.raster_angle_deg), (3.0, PocketStyle::Offset, 0.0));
        assert_eq!((p.allowance, p.ramp_angle_deg, p.final_pass, p.step), (0.0, 3.0, 0.0, 0.15));

        let p = DrillParams::default();
        assert_eq!(p.tool.kind, ToolKind::Drill);
        assert_eq!((p.tool.diameter, p.tool.feed, p.tool.plunge_feed), (3.0, 300.0, 300.0));
        assert_eq!((p.depth, p.peck, p.full_retract, p.dwell_s), (6.0, 2.0, true, 0.0));
        assert_eq!((p.min_diameter, p.max_diameter), (0.0, 0.0));

        let p = ChamferParams::default();
        assert_eq!((p.tool.kind, p.tool.angle_deg, p.tool.diameter, p.tool.pass_depth), (ToolKind::VBit, 90.0, 12.7, 3.0));
        assert_eq!((p.width, p.side, p.direction, p.step), (1.0, Side::Outside, Direction::Climb, 0.15));

        let p = EngraveParams::default();
        assert_eq!((p.tool.kind, p.tool.angle_deg, p.tool.tip_diameter, p.tool.pass_depth), (ToolKind::VBit, 30.0, 0.2, 1.0));
        assert_eq!((p.depth, p.fill, p.fill_stepover, p.raster_angle_deg, p.step), (0.3, Fill::None, 0.5, 0.0, 0.15));

        let p = FluteParams::default();
        assert_eq!((p.tool.kind, p.tool.diameter, p.tool.pass_depth), (ToolKind::BallNose, 6.35, 3.0));
        assert_eq!((p.depth, p.ramp, p.ramp_length, p.smooth, p.step), (3.0, FluteRamp::Both, 0.0, true, 0.15));

        let p = PrismParams::default();
        assert_eq!((p.tool.kind, p.tool.angle_deg, p.tool.diameter, p.tool.pass_depth), (ToolKind::VBit, 90.0, 25.4, 3.0));
        assert_eq!((p.height, p.direction, p.step), (0.0, Direction::Climb, 0.15));

        let p = ThreadParams::default();
        assert_eq!((p.tool.kind, p.tool.diameter, p.tool.feed, p.tool.plunge_feed), (ToolKind::ThreadMill, 4.0, 300.0, 200.0));
        assert_eq!((p.pitch, p.length, p.internal, p.right_hand), (1.0, 8.0, true, true));
        assert_eq!((p.major_diameter, p.thread_depth, p.radial_passes), (0.0, 0.0, 2));
        assert_eq!((p.min_diameter, p.max_diameter), (0.0, 0.0));

        let p = InlayParams::default();
        assert_eq!((p.pocket_depth, p.start_depth, p.male_depth, p.margin), (5.0, 2.5, 5.0, 20.0));
        assert_eq!(INLAY_PLUG_GAP, 10.0);

        let p = VCarveParams::default();
        assert_eq!(
            (p.bit_angle_deg, p.max_depth, p.step, p.spur_len, p.simplify_tol, p.safe_z, p.feed, p.plunge_feed, p.flat_tool_diameter),
            (60.0, 3.0, 0.15, 0.45, 0.005, 5.0, 1000.0, 300.0, 0.0)
        );
        assert_eq!((p.stepover, p.stepdown, p.floor_ridge, p.ramp_angle_deg, p.rpm), (0.4, 0.0, 0.1, 3.0, 18000.0));
    }

    #[test]
    fn enums_carry_their_default() {
        assert_eq!(TabShape::default(), TabShape::Flat);
        assert_eq!(Fill::default(), Fill::None);
        assert_eq!(FluteRamp::default(), FluteRamp::Both);
        // The serde spellings are snake_case.
        let json = serde_json::to_string(&Side::Inside).unwrap();
        assert_eq!(json, "\"inside\"");
        assert_eq!(serde_json::from_str::<Direction>("\"conventional\"").unwrap(), Direction::Conventional);
        assert_eq!(serde_json::from_str::<PocketStyle>("\"raster\"").unwrap(), PocketStyle::Raster);
        assert_eq!(serde_json::from_str::<FluteRamp>("\"full\"").unwrap(), FluteRamp::Full);
    }

    #[test]
    fn vcarve_params_validate() {
        assert!(VCarveParams::default().validate().is_ok());
        // The geometry limits are solidcore's `VCarveSpec::validate`'s now: one validator of one
        // value, run where the spec is built. The model no longer refuses these, and a re-added
        // duplicate fails here.
        assert!(VCarveParams { bit_angle_deg: 0.5, ..VCarveParams::default() }.validate().is_ok());
        assert!(VCarveParams { max_depth: f64::INFINITY, ..VCarveParams::default() }.validate().is_ok());
        assert!(VCarveParams { simplify_tol: f64::NAN, ..VCarveParams::default() }.validate().is_ok());
        // The spindle speed is checked here: no solidcore spec carries it, and it reaches the
        // program's S word. The same rule as `Tool::validate`'s, 0 allowed.
        let e = |p: VCarveParams| p.validate().unwrap_err().to_string();
        assert_eq!(e(VCarveParams { rpm: -1.0, ..VCarveParams::default() }), "the spindle speed must be 0 or above");
        assert_eq!(e(VCarveParams { rpm: f64::NAN, ..VCarveParams::default() }), "the spindle speed must be 0 or above");
        assert_eq!(e(VCarveParams { rpm: f64::INFINITY, ..VCarveParams::default() }), "the spindle speed must be 0 or above");
        assert!(VCarveParams { rpm: 0.0, ..VCarveParams::default() }.validate().is_ok());
    }

    #[test]
    fn partial_params_fill_from_defaults() {
        // What a form sends: only some fields.
        let p: ProfileParams = serde_json::from_str(r#"{"depth":4.0,"side":"inside","tool":{"diameter":6}}"#).unwrap();
        assert_eq!(p.depth, 4.0);
        assert_eq!(p.side, Side::Inside);
        assert_eq!(p.tool.diameter, 6.0);
        assert_eq!(p.tool.kind, ToolKind::EndMill);
        assert_eq!(p.direction, Direction::Climb);
        assert_eq!(p.tab_thickness, 1.5);

        let d: DrillParams = serde_json::from_str(r#"{"tool":{"kind":"drill","diameter":3.0}}"#).unwrap();
        assert_eq!(d.depth, 6.0);
        assert_eq!(d.peck, 2.0);

        let v: VCarveParams = serde_json::from_str(r#"{"max_depth":1.0}"#).unwrap();
        assert_eq!(v.max_depth, 1.0);
        assert_eq!(v.bit_angle_deg, 60.0);
    }
}

/// A drag knife's cut along the picked curves, open and closed.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct DragKnifeParams {
    /// The drag knife.
    pub tool: Tool,
    /// How far the blade goes in, mm.
    pub depth: f64,
    /// A turn sharper than this many degrees is made with a swivel: the blade turns in place.
    pub swivel_angle_deg: f64,
    /// How far a closed curve is cut past its start, so its start is cut through, mm.
    pub overcut: f64,
    /// How many times each curve is cut, at the same depth.
    pub passes: u32,
    /// How far below the material's top the cut starts, mm; its depth is measured from there.
    pub start_depth: f64,
    /// The order the curves are cut in.
    pub order: CutOrder,
}

impl Default for DragKnifeParams {
    fn default() -> Self {
        DragKnifeParams {
            tool: Tool { kind: ToolKind::DragKnife, diameter: 6.35, blade_offset: 0.25, rpm: 0.0, ..Tool::default() },
            depth: 0.3,
            swivel_angle_deg: 30.0,
            overcut: 1.0,
            passes: 1,
            start_depth: 0.0,
            order: CutOrder::Optimized,
        }
    }
}
