//! The 2D toolpath dialogs: Profile, Pocket, Drill, Chamfer, Quick Engrave, Fluting, Thread Mill,
//! Prism and Laser Profile — one form, the kind as data. Each opens on the engine's own defaults
//! for a fresh toolpath, or on a toolpath's held definition when editing it; OK sends the kind's
//! command with every row the form shows, so the toolpath is exactly what the form says, plus
//! `routing.toolpath.paths` for the same toolpath, so the live preview draws it (the overlay
//! highlights the previewed lines and leaves the edited toolpath out).
//!
//! The form follows `dialogs_routing_setup.rs`'s pattern: a table of rows per kind (engine key,
//! label key, input, when shown, section), grouped in the kit's collapsible sections whose fold
//! the kit remembers. Lengths are held in mm and shown in the Job Setup's units, fractions and
//! inch expressions included (the kit's length field parses them); the commands take mm. The
//! sources are the picks in the view: a profile pick becomes the curve ids bounding its outer
//! loop, a curve pick its curve id, grouped per sketch the way `SourceRef` holds them. The tool
//! picker offers the design's tools the kind cuts with (`Kind::accepts`): a kind with none shows
//! the line saying so, and the engine refuses a create without a tool, with the form kept open.
//!
//! The form and its state ([`RoutingToolpath`]) are shared with the V-carve family
//! (`dialogs_routing_vcarve`), whose kinds add a second picker — the clearing tool — and whose
//! engine kinds hold their rows nested (`params`, `pocket`, `inlay`), which [`flatten_held`] lifts, and with
//! the 3D and picture kinds (`dialogs_routing_3d`), whose sources are one body or one canvas (a
//! picture's drop-down, never a view pick for the canvas), whose picture rows nest under the
//! engine's `image` object (`flatten_held` lifts it, [`insert_at`] writes it back), and whose slow
//! computes wait on a Preview toggle the form opens off.

use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::routing_follow::{profile_sources, profiles_of_loops};
use solidcraft_engine::feature_routing::compute::MAX_MORE_TOOLS;
use solidcraft_engine::feature_routing::{
    BANK_SPINDLES, CanvasId, InlayPart, JobType, Kind, LaserParams, MAX_CURVES_PER_LOOP, ProfileParams, SourceRef, ToolKind,
};
use solidcraft_ui_text::tr;

use crate::SolveApp;
use crate::dialogs::Kind as DialogKind;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs_routing_3d::canvas_options;
use crate::routing_places::{Ask, Places, Which};
use crate::selection::{self, SelInput};
use crate::tool_form::{Control, Field, Numeric};

pub const PROFILE: &str = "routing.toolpath.profile";
pub const POCKET: &str = "routing.toolpath.pocket";
pub const STRAIGHT_INLAY: &str = "routing.toolpath.straight_inlay";
pub const DRILL: &str = "routing.toolpath.drill";
pub const DRILL_BANK: &str = "routing.toolpath.drill_bank";
pub const ROUNDING: &str = "routing.toolpath.rounding";
pub const KEYHOLE: &str = "routing.toolpath.keyhole";
pub const DRAG_KNIFE: &str = "routing.toolpath.drag_knife";
pub const CHAMFER: &str = "routing.toolpath.chamfer";
pub const QUICK_ENGRAVE: &str = "routing.toolpath.quick_engrave";
pub const FLUTING: &str = "routing.toolpath.fluting";
pub const THREAD_MILL: &str = "routing.toolpath.thread_mill";
pub const PRISM: &str = "routing.toolpath.prism";
pub const LASER_PROFILE: &str = "routing.toolpath.laser_profile";
pub const TEXTURE: &str = "routing.toolpath.texture";
pub const MOULDING: &str = "routing.toolpath.moulding";
pub const SKETCH_CARVE: &str = "routing.toolpath.sketch_carve";

/// The command that computes a toolpath's moves for the preview (its result lands in the
/// session's shared cache, which the preview reads back).
pub const PATHS: &str = "routing.toolpath.paths";

/// What a row edits, and how the engine takes it. The lengths' ranges are the form's own:
/// physical enough to drag, the engine's own checks still the last word.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Input {
    /// A length, more than zero (mm), shown in the job's units.
    Length(f64, f64),
    /// A length or a position, any sign (mm).
    Signed(f64, f64),
    /// An angle, degrees.
    Angle(f64, f64),
    /// Seconds, 0 to 600.
    Seconds,
    /// A percentage, 0 to 100 (a laser toolpath's power over its tool's).
    Percent,
    /// A feed, in the job's units (a laser toolpath's over its tool's; the design holds mm/min).
    Feed,
    /// A whole count.
    Count(u32, u32),
    /// A fraction of the cut's width.
    Ratio(f64, f64),
    /// One of the engine's values, each with its label key.
    Choice(&'static [(&'static str, &'static str)]),
    /// The face of the material the toolpath cuts: 1, or 2 on a double-sided job.
    Side,
    Toggle,
    /// Lengths, typed in the job's units and separated by `;` or `,` (a Profile's or a Pocket's
    /// pass depths).
    Lengths,
    /// A Thread Mill's thread series, from the app's thread catalogue, or Custom. The form's own:
    /// picking a series and a size fills the pitch and major diameter, and neither is sent.
    ThreadSeries,
    /// The size in the series [`Input::ThreadSeries`] picks.
    ThreadSize,
}

impl Input {
    /// Whether the row only helps fill the form's other rows: the toolpath holds no value for it.
    pub(crate) fn form_only(self) -> bool {
        matches!(self, Input::ThreadSeries | Input::ThreadSize)
    }
}

/// When a row is shown: always, only on a double-sided job, only with another row's value, or —
/// for the 3D kinds — only while their source is a body or a canvas (the Model and Picture
/// sections, never both).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Shown {
    Always,
    DoubleSided,
    WhenIs(&'static str, &'static str),
    WhenIsNot(&'static str, &'static str),
    /// Only while another row is one of these.
    WhenIsOneOf(&'static str, &'static [&'static str]),
    /// Only while another row, a toggle, is on.
    WhenIsOn(&'static str),
    BodySource,
    CanvasSource,
    /// Only while another row is above zero.
    WhenAbove(&'static str),
    /// Only while another row, a count, is more than one.
    WhenMany(&'static str),
    /// Only with a V-bit chosen.
    VBit,
    /// Only with a ball nose chosen.
    BallNose,
    /// Only with another tool after the first.
    MoreTools,
}

/// One row: the engine's key, its label key, its input, and a help line's locale key (shown under
/// the field, for the rows whose meaning needs a word or two — the V-carve family's flat floor).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) input: Input,
    pub(crate) shown: Shown,
    pub(crate) help: Option<&'static str>,
}

pub(crate) const fn row(key: &'static str, label: &'static str, input: Input) -> Row {
    Row { key, label, input, shown: Shown::Always, help: None }
}

/// A group of rows under one heading. The id is stable across the kinds that share a section, so
/// a fold the user makes is remembered for that section wherever it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Section {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) rows: &'static [Row],
}

pub(crate) const fn section(id: &'static str, label: &'static str, rows: &'static [Row]) -> Section {
    Section { id, label, rows }
}

/// What the kind's sources pick in the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Source {
    /// Closed profiles, and lines (Profile, Laser Profile).
    Outlines,
    /// Closed profiles (Pocket, Chamfer, Prism).
    Profiles,
    /// Specific curves (Quick Engrave, Fluting).
    Curves,
    /// Circles, picked as profiles or as curves (Drill, Thread Mill).
    Circles,
    /// One body, picked in the view (3D Roughing, 3D Finishing); the picture picker can take
    /// precedence over the pick, the way a 3D kind cuts either a body or a canvas.
    Body,
    /// A canvas (a picture in the design), chosen from a drop-down — there is no view pick for a
    /// canvas (Photo V-Carve).
    Canvas,
    /// The job's material: nothing is picked (Rounding).
    Blank,
}

impl Source {
    /// Whether the kind's source is a canvas now: Photo V-Carve's always is (its picture picker is
    /// the only source), and a 3D kind's is when its picture picker holds a picture (which takes
    /// precedence over the body pick, the engine refusing an `image` given for a body).
    pub(crate) fn is_canvas(&self, canvas: usize) -> bool {
        match self {
            Source::Canvas => true,
            Source::Body => canvas > 0,
            _ => false,
        }
    }
}

/// One dialog kind: its command, title, sections, the tool kinds it cuts with, what its sources
/// pick, and the engine's default kind (the form opens on it, and the engine's own list of the
/// tool kinds it accepts comes from it). No `PartialEq`: the `default` function pointer has no
/// meaningful equality, and nothing compares two kind definitions.
#[derive(Clone, Copy, Debug)]
pub(crate) struct KindDef {
    pub(crate) command: &'static str,
    pub(crate) title: &'static str,
    pub(crate) sections: &'static [Section],
    pub(crate) source: Source,
    /// The V-carve family's second picker: a clearing tool — "none", or the flat end mill (or bull
    /// nose) that clears the floor where the carve is capped. The engine's own rule
    /// (`clear_tool_given`).
    pub(crate) clear: bool,
    /// The 3D kinds' Preview toggle: their computes are slow (body sampling can take a minute or
    /// more on a curved body), so the form opens without previewing and computes nothing until the
    /// toggle is on. The 2D kinds preview as the form opens, with no toggle.
    pub(crate) preview_toggle: bool,
    /// The tools that run beside the first, when the kind takes any.
    pub(crate) more: Option<MoreTools>,
    /// Whether the kind's cuts can start at places picked in the view, with its `start_at` row.
    pub(crate) starts: bool,
    /// Whether the kind holds the part with tabs placed in the view.
    pub(crate) tabs: bool,
    pub(crate) default: fn() -> Kind,
}

/// A kind's further tools: the engine's key, the pickers' label, and whether they clear a flat
/// floor (else they are the kind's own).
#[derive(Clone, Copy, Debug)]
pub(crate) struct MoreTools {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) clears: bool,
}

impl KindDef {
    /// The tool types the kind cuts with: the engine's own list, so the picker never offers a
    /// tool the engine would refuse.
    pub fn accepts(&self) -> &'static [ToolKind] {
        (self.default)().accepts()
    }
}

/// The kind's rows, flattened in the form's order.
pub(crate) fn flat_rows(def: &KindDef) -> impl Iterator<Item = &'static Row> {
    def.sections.iter().flat_map(|s| s.rows.iter())
}

const CUT: &str = "routing_2d:cut";
const ENTRY: &str = "routing_2d:entry";
const TABS: &str = "routing_2d:tabs";
const START: &str = "routing_2d:start";
const LEAD: &str = "routing_2d:lead";
const CORNERS: &str = "routing_2d:corners";
/// The sections that open folded, so the form's everyday rows stay in reach, each with the id it
/// has when it holds a choice of its own: it is then unfolded, whatever was folded before.
const FOLDED: &[(&str, &str)] = &[
    (START, "routing_2d:start_in_use"),
    (LEAD, "routing_2d:lead_in_use"),
    (CORNERS, "routing_2d:corners_in_use"),
    (COPIES, "routing_2d:copies_in_use"),
];
const HOLES: &str = "routing_2d:holes";
const HEAD: &str = "routing_2d:head";
/// The spindles a drill head may have.
const FEWEST_SPINDLES: u32 = *BANK_SPINDLES.start();
const MOST_SPINDLES: u32 = *BANK_SPINDLES.end();
const SIDE: &str = "routing_2d:side";
const COPIES: &str = "routing_2d:copies";

/// The side rows' section, shown only on a double-sided job. Saved as `material_side`: the
/// kind's fields are flattened beside it.
const SIDE_ROW: Row = Row { key: "material_side", label: "routing.2d.material_side", input: Input::Side, shown: Shown::DoubleSided, help: None };

pub(crate) const fn side_section() -> Section {
    section(SIDE, "routing.2d.side", &[SIDE_ROW])
}

/// The copies' section, every kind's. Saved as `copies` on the toolpath's definition, beside its
/// kind; a new toolpath opens on [`fresh_copies`].
pub(crate) const fn copies_section() -> Section {
    section(COPIES, "routing.2d.copies", COPIES_ROWS)
}

const COPIES_ROWS: &[Row] = &[
    row("copies.columns", "routing.2d.copies_columns", Input::Count(1, MOST_COPIES)),
    Row {
        shown: Shown::WhenMany("copies.columns"),
        help: Some("routing.2d.copies_spacing_help"),
        ..row("copies.spacing_x", "routing.2d.copies_spacing_x", Input::Signed(-MOST, MOST))
    },
    row("copies.rows", "routing.2d.copies_rows", Input::Count(1, MOST_COPIES)),
    Row {
        shown: Shown::WhenMany("copies.rows"),
        help: Some("routing.2d.copies_spacing_help"),
        ..row("copies.spacing_y", "routing.2d.copies_spacing_y", Input::Signed(-MOST, MOST))
    },
];
/// The most columns or rows the form takes: the engine's most copies.
const MOST_COPIES: u32 = solidcraft_engine::feature_routing::MAX_COPIES as u32;

/// What the copies' rows show when the toolpath holds nothing for them: one copy, and a spacing to
/// start from.
fn fresh_copies(key: &str) -> Option<Value> {
    match key {
        "copies.columns" | "copies.rows" => Some(json!(1)),
        "copies.spacing_x" | "copies.spacing_y" => Some(json!(100.0)),
        _ => None,
    }
}

/// Profile's and Pocket's cutting sides.
const SIDES_3: &[(&str, &str)] = &[("outside", "routing.2d.outside"), ("inside", "routing.2d.inside"), ("on", "routing.2d.on")];
/// Chamfer's: no "on" — a chamfer is always off an edge.
const SIDES_2: &[(&str, &str)] = &[("outside", "routing.2d.outside"), ("inside", "routing.2d.inside")];
pub(crate) const DIRECTIONS: &[(&str, &str)] = &[("climb", "routing.2d.climb"), ("conventional", "routing.2d.conventional")];
pub(crate) const POCKET_STYLES: &[(&str, &str)] = &[("offset", "routing.2d.offset"), ("raster", "routing.2d.raster")];
const FILLS: &[(&str, &str)] = &[
    ("none", "routing.2d.no_fill"),
    ("offset", "routing.2d.offset_fill"),
    ("raster", "routing.2d.raster_fill"),
    ("cross_hatch", "routing.2d.cross_hatch_fill"),
];
const TAB_SHAPES: &[(&str, &str)] = &[("flat", "routing.2d.flat"), ("ramped", "routing.2d.ramped")];
/// How fluting's ramps are sized, the engine's `RampBy`.
const RAMP_BY: &[(&str, &str)] = &[("length", "routing.2d.ramp_by_length"), ("percent", "routing.2d.ramp_by_percent")];
/// Fluting's ramp ends, the engine's `FluteRamp`.
const RAMP_ENDS: &[(&str, &str)] =
    &[("full", "routing.2d.ramp_full"), ("start", "routing.2d.ramp_start"), ("end", "routing.2d.ramp_end"), ("both", "routing.2d.ramp_both")];
/// The Laser Profile's pass orders, the engine's `PassOrder`: every shape one pass at a time, or
/// every pass on one shape before the next.
const LASER_ORDERS: &[(&str, &str)] = &[("each_pass", "routing.laser.each_pass"), ("each_shape", "routing.laser.each_shape")];

/// The order shapes are cut in, the engine's `CutOrder`.
pub(crate) const ORDERS: &[(&str, &str)] = &[
    ("as_selected", "routing.2d.order_as_selected"),
    ("optimized", "routing.2d.order_optimized"),
    ("left_to_right", "routing.2d.order_left_to_right"),
    ("bottom_to_top", "routing.2d.order_bottom_to_top"),
    ("grid", "routing.2d.order_grid"),
];
/// Where a cut starts on an outline, the engine's `StartAt`.
const STARTS: &[(&str, &str)] = &[
    ("outline", "routing.2d.start_outline"),
    ("nearest", "routing.2d.start_nearest"),
    ("bottom_left", "routing.2d.start_bottom_left"),
    ("bottom", "routing.2d.start_bottom"),
    ("bottom_right", "routing.2d.start_bottom_right"),
    ("left", "routing.2d.start_left"),
    ("right", "routing.2d.start_right"),
    ("top_left", "routing.2d.start_top_left"),
    ("top", "routing.2d.start_top"),
    ("top_right", "routing.2d.start_top_right"),
    ("picked", "routing.2d.start_picked"),
];
/// Where a laser cut starts: Profile's starts without nearest the tool and places picked.
const LASER_STARTS: &[(&str, &str)] = &[
    ("outline", "routing.2d.start_outline"),
    ("bottom_left", "routing.2d.start_bottom_left"),
    ("bottom", "routing.2d.start_bottom"),
    ("bottom_right", "routing.2d.start_bottom_right"),
    ("left", "routing.2d.start_left"),
    ("right", "routing.2d.start_right"),
    ("top_left", "routing.2d.start_top_left"),
    ("top", "routing.2d.start_top"),
    ("top_right", "routing.2d.start_top_right"),
];
const LEADS: &[(&str, &str)] = &[("none", "routing.2d.lead_none"), ("straight", "routing.2d.lead_straight"), ("arc", "routing.2d.lead_arc")];
const RAMP_STYLES: &[(&str, &str)] =
    &[("smooth", "routing.2d.ramp_smooth"), ("zigzag", "routing.2d.ramp_zigzag"), ("spiral", "routing.2d.ramp_spiral")];
const OPEN_SIDES: &[(&str, &str)] = &[("on", "routing.2d.open_on"), ("left", "routing.2d.open_left"), ("right", "routing.2d.open_right")];
pub(crate) const EDGE_PASSES: &[(&str, &str)] =
    &[("first", "routing.2d.edge_first"), ("last", "routing.2d.edge_last"), ("none", "routing.2d.edge_none")];

/// The longest length and the largest allowance a form takes, mm: the most the commands do
/// (`MAX_DISTANCE_MM` and `MAX_ALLOWANCE_MM` in the model).
pub(crate) const MOST: f64 = 10_000.0;
pub(crate) const MOST_ALLOWANCE: f64 = 1_000.0;

pub(crate) const START_DEPTH_ROW: Row = row("start_depth", "routing.2d.start_depth", Input::Length(0.0, MOST));
/// How a Profile's or a Pocket's depth is split into passes, and each choice's own value.
const PASSES: &[(&str, &str)] = &[
    ("tool", "routing.2d.passes_tool"),
    ("count", "routing.2d.passes_count"),
    ("last", "routing.2d.passes_last"),
    ("each", "routing.2d.passes_each"),
];
const PASSES_ROW: Row = row("passes", "routing.2d.passes", Input::Choice(PASSES));
const PASS_COUNT_ROW: Row = Row { shown: Shown::WhenIs("passes", "count"), ..row("pass_count", "routing.2d.pass_count", Input::Count(1, 1000)) };
const LAST_PASS_ROW: Row = Row { shown: Shown::WhenIs("passes", "last"), ..row("last_pass", "routing.2d.last_pass", Input::Length(0.0, MOST)) };
const PASS_DEPTHS_ROW: Row = Row { shown: Shown::WhenIs("passes", "each"), ..row("pass_depths", "routing.2d.pass_depths", Input::Lengths) };
pub(crate) const ORDER_ROW: Row = row("order", "routing.2d.order", Input::Choice(ORDERS));
pub(crate) const RAMP_DISTANCE_ROW: Row =
    Row { help: Some("routing.2d.ramp_distance_help"), ..row("ramp_distance", "routing.2d.ramp_distance", Input::Length(0.0, MOST)) };

/// Where the cuts start: the places picked in the view have their buttons under the choice.
pub(crate) const fn start_section() -> Section {
    const ROWS: &[Row] = &[row("start_at", "routing.2d.start_at", Input::Choice(STARTS))];
    section(START, "routing.2d.start", ROWS)
}

/// The pick boxes the form's controls show under themselves.
pub(crate) const OUTLINES: &str = "routing.2d.outlines";
pub(crate) const CROSSING_LINES: &str = "routing.2d.crossing_lines";
pub(crate) const BOUNDARY_SHAPES: &str = "routing.3d.boundary_shapes";
/// The pick box of the line a Photo V-carve's grooves follow.
pub(crate) const FOLLOW_LINES: &str = "routing.3d.follow_lines";
/// The pick box of the body a 2D or V-carve cut is laid onto: one body, or none to cut flat.
pub(crate) const LAY_ONTO: &str = "routing.2d.lay_onto";

/// Whether the kind's cut can be laid onto a body's surface: the engine's rule.
fn lays_onto(def: &KindDef) -> bool {
    solidcraft_engine::feature_routing::compute::projects(&(def.default)())
}

pub(crate) const fn cut(rows: &'static [Row]) -> Section {
    section(CUT, "routing.2d.cut", rows)
}

const fn entry(rows: &'static [Row]) -> Section {
    section(ENTRY, "routing.2d.entry", rows)
}

const PROFILE_SECTIONS: &[Section] = &[
    cut(&[
        row("depth", "ui.depth", Input::Length(0.0, MOST)),
        START_DEPTH_ROW,
        row("side", "routing.2d.cut_side", Input::Choice(SIDES_3)),
        row("open_side", "routing.2d.open_side", Input::Choice(OPEN_SIDES)),
        row("direction", "ui.direction", Input::Choice(DIRECTIONS)),
        row("allowance", "routing.2d.allowance", Input::Signed(-MOST_ALLOWANCE, MOST_ALLOWANCE)),
        row("final_pass", "routing.2d.final_pass", Input::Length(0.0, MOST)),
        Row { shown: Shown::WhenAbove("final_pass"), ..row("final_pass_reversed", "routing.2d.final_pass_reversed", Input::Toggle) },
        PASSES_ROW,
        PASS_COUNT_ROW,
        LAST_PASS_ROW,
        PASS_DEPTHS_ROW,
        ORDER_ROW,
    ]),
    section(
        TABS,
        "routing.2d.tabs",
        &[
            row("tabs", "routing.2d.tabs", Input::Count(0, 10_000)),
            row("tab_spacing", "routing.2d.tab_spacing", Input::Length(0.0, MOST)),
            row("tab_length", "routing.2d.tab_length", Input::Length(0.0, MOST)),
            row("tab_thickness", "routing.2d.tab_thickness", Input::Length(0.0, MOST)),
            row("tab_shape", "routing.2d.tab_shape", Input::Choice(TAB_SHAPES)),
            row("tab_avoid_corners", "routing.2d.tab_avoid_corners", Input::Toggle),
        ],
    ),
    entry(&[
        row("ramp", "routing.2d.ramp", Input::Choice(RAMP_STYLES)),
        row("ramp_angle_deg", "routing.2d.ramp_angle", Input::Angle(0.0, 90.0)),
        RAMP_DISTANCE_ROW,
    ]),
    start_section(),
    section(
        LEAD,
        "routing.2d.lead_section",
        &[
            row("lead", "routing.2d.lead", Input::Choice(LEADS)),
            Row { shown: Shown::WhenIs("lead", "straight"), ..row("lead_length", "routing.2d.lead_length", Input::Length(0.0, MOST)) },
            Row { shown: Shown::WhenIs("lead", "straight"), ..row("lead_angle_deg", "routing.2d.lead_angle", Input::Angle(0.0, 90.0)) },
            Row { shown: Shown::WhenIs("lead", "arc"), ..row("lead_radius", "routing.2d.lead_radius", Input::Length(0.0, MOST)) },
            Row { shown: Shown::WhenIsNot("lead", "none"), ..row("lead_out", "routing.2d.lead_out", Input::Toggle) },
            Row { shown: Shown::WhenIsNot("lead", "none"), ..row("ramp_on_lead", "routing.2d.ramp_on_lead", Input::Toggle) },
            row("overcut", "routing.2d.overcut", Input::Length(0.0, MOST)),
        ],
    ),
    section(
        CORNERS,
        "routing.2d.corners",
        &[
            row("sharp_outside_corners", "routing.2d.sharp_outside", Input::Toggle),
            Row { shown: Shown::VBit, ..row("sharp_inside_corners", "routing.2d.sharp_inside", Input::Toggle) },
        ],
    ),
    side_section(),
    copies_section(),
];

const POCKET_SECTIONS: &[Section] = &[
    cut(&[
        row("depth", "ui.depth", Input::Length(0.0, MOST)),
        START_DEPTH_ROW,
        row("style", "routing.2d.style", Input::Choice(POCKET_STYLES)),
        row("direction", "ui.direction", Input::Choice(DIRECTIONS)),
        Row { shown: Shown::WhenIs("style", "raster"), ..row("raster_angle_deg", "routing.2d.raster_angle", Input::Angle(0.0, 360.0)) },
        Row { shown: Shown::WhenIs("style", "raster"), ..row("edge_pass", "routing.2d.edge_pass", Input::Choice(EDGE_PASSES)) },
        row("allowance", "routing.2d.allowance", Input::Signed(-MOST_ALLOWANCE, MOST_ALLOWANCE)),
        row("final_pass", "routing.2d.final_pass", Input::Length(0.0, MOST)),
        PASSES_ROW,
        PASS_COUNT_ROW,
        LAST_PASS_ROW,
        PASS_DEPTHS_ROW,
        ORDER_ROW,
    ]),
    entry(&[row("ramp_angle_deg", "routing.2d.ramp_angle", Input::Angle(0.0, 90.0)), RAMP_DISTANCE_ROW]),
    side_section(),
    copies_section(),
];

/// A straight inlay: its parts and their fit, then a pocket's rows without the allowance, which
/// would spoil the fit.
const STRAIGHT_INLAY_SECTIONS: &[Section] = &[
    cut(&[
        row("part", "routing.vcarve.part", Input::Choice(crate::dialogs_routing_vcarve::PARTS)),
        row("depth", "routing.vcarve.pocket_depth", Input::Length(0.0, MOST)),
        START_DEPTH_ROW,
        Row {
            help: Some("routing.straight_inlay.plug_height_help"),
            ..row("plug_height", "routing.straight_inlay.plug_height", Input::Length(0.0, MOST))
        },
        Row { help: Some("routing.straight_inlay.clearance_help"), ..row("clearance", "routing.straight_inlay.clearance", Input::Length(0.0, 10.0)) },
        row("margin", "routing.vcarve.margin", Input::Length(0.0, MOST)),
        Row { shown: Shown::WhenIs("part", "male"), ..row("plug_to_edge", "routing.vcarve.plug_to_edge", Input::Toggle) },
        row("style", "routing.2d.style", Input::Choice(POCKET_STYLES)),
        row("direction", "ui.direction", Input::Choice(DIRECTIONS)),
        Row { shown: Shown::WhenIs("style", "raster"), ..row("raster_angle_deg", "routing.2d.raster_angle", Input::Angle(0.0, 360.0)) },
        Row { shown: Shown::WhenIs("style", "raster"), ..row("edge_pass", "routing.2d.edge_pass", Input::Choice(EDGE_PASSES)) },
        row("final_pass", "routing.2d.final_pass", Input::Length(0.0, MOST)),
        PASSES_ROW,
        PASS_COUNT_ROW,
        LAST_PASS_ROW,
        PASS_DEPTHS_ROW,
        ORDER_ROW,
    ]),
    entry(&[row("ramp_angle_deg", "routing.2d.ramp_angle", Input::Angle(0.0, 90.0)), RAMP_DISTANCE_ROW]),
    side_section(),
    copies_section(),
];

/// How a hole is drilled, by one spindle or by a head of several.
const DRILL_CUT: Section = cut(&[
    row("depth", "ui.depth", Input::Length(0.0, MOST)),
    START_DEPTH_ROW,
    row("peck", "routing.2d.peck", Input::Length(0.0, MOST)),
    row("full_retract", "routing.2d.full_retract", Input::Toggle),
    // The short retract's lift and the re-entry gap: only pecks have them.
    Row { shown: Shown::WhenAbove("peck"), ..row("retract_gap", "routing.2d.retract_gap", Input::Length(0.01, 10.0)) },
    row("dwell_s", "routing.2d.dwell", Input::Seconds),
    Row { shown: Shown::WhenAbove("dwell_s"), ..row("dwell_each_peck", "routing.2d.dwell_each_peck", Input::Toggle) },
    ORDER_ROW,
]);

/// A keyhole slot: how deep, how long and which way, from each circle's centre.
const DRAG_KNIFE_SECTIONS: &[Section] = &[
    cut(&[
        Row { help: Some("routing.drag_knife.depth_help"), ..row("depth", "ui.depth", Input::Length(0.0, MOST)) },
        START_DEPTH_ROW,
        Row { help: Some("routing.drag_knife.swivel_help"), ..row("swivel_angle_deg", "routing.drag_knife.swivel", Input::Angle(0.0, 179.0)) },
        Row { help: Some("routing.drag_knife.overcut_help"), ..row("overcut", "routing.drag_knife.overcut", Input::Length(0.0, MOST)) },
        Row { help: Some("routing.drag_knife.passes_help"), ..row("passes", "routing.drag_knife.passes", Input::Count(1, 10)) },
        ORDER_ROW,
    ]),
    side_section(),
    copies_section(),
];

const KEYHOLE_SECTIONS: &[Section] = &[
    cut(&[
        Row { help: Some("routing.keyhole.depth_help"), ..row("depth", "ui.depth", Input::Length(0.0, MOST)) },
        START_DEPTH_ROW,
        row("length", "routing.keyhole.length", Input::Length(0.0, 1000.0)),
        Row { help: Some("routing.keyhole.angle_help"), ..row("angle_deg", "routing.keyhole.angle", Input::Angle(-360.0, 360.0)) },
        ORDER_ROW,
    ]),
    side_section(),
    copies_section(),
];

const DRILL_SECTIONS: &[Section] = &[
    DRILL_CUT,
    section(
        HOLES,
        "routing.2d.holes",
        &[
            row("min_diameter", "routing.2d.min_diameter", Input::Length(0.0, MOST)),
            row("max_diameter", "routing.2d.max_diameter", Input::Length(0.0, MOST)),
        ],
    ),
    side_section(),
    copies_section(),
];

/// Which way a drill head's other spindles stand from its first, the engine's `HeadDirection`.
pub(crate) const HEAD_DIRECTIONS: &[(&str, &str)] =
    &[("x_plus", "routing.head.x_plus"), ("x_minus", "routing.head.x_minus"), ("y_plus", "routing.head.y_plus"), ("y_minus", "routing.head.y_minus")];

const DRILL_BANK_SECTIONS: &[Section] = &[
    DRILL_CUT,
    section(
        HEAD,
        "routing.head.section",
        &[
            row("spindles", "routing.head.spindles", Input::Count(FEWEST_SPINDLES, MOST_SPINDLES)),
            row("spacing", "routing.head.spacing", Input::Length(0.01, 1000.0)),
            Row { help: Some("routing.head.direction_help"), ..row("direction", "routing.head.direction", Input::Choice(HEAD_DIRECTIONS)) },
        ],
    ),
    side_section(),
    copies_section(),
];

/// Rounding's rows: no side or copies, since it turns the whole blank.
const ROUNDING_SECTIONS: &[Section] = &[cut(&[
    Row { help: Some("routing.rounding.zero_help"), ..row("diameter", "routing.rounding.diameter", Input::Length(0.01, MOST)) },
    row("start_x", "routing.rounding.start", Input::Length(0.0, MOST)),
    row("length", "routing.rounding.length", Input::Length(0.01, MOST)),
    row("allowance", "routing.2d.allowance", Input::Length(0.0, 100.0)),
])];

/// What sizes a chamfer, the engine's `ChamferSize`.
const CHAMFER_SIZES: &[(&str, &str)] = &[("width", "ui.width"), ("depth", "ui.depth")];
/// Which end of the bevel the line is at, the engine's `ChamferLine`.
const CHAMFER_LINES: &[(&str, &str)] = &[("bottom", "routing.2d.chamfer_line_bottom"), ("top", "routing.2d.chamfer_line_top")];

const CHAMFER_SECTIONS: &[Section] = &[
    cut(&[
        row("size_by", "routing.2d.chamfer_size_by", Input::Choice(CHAMFER_SIZES)),
        Row { shown: Shown::WhenIs("size_by", "width"), ..row("width", "ui.width", Input::Length(0.0, MOST)) },
        Row { shown: Shown::WhenIs("size_by", "depth"), ..row("depth", "ui.depth", Input::Length(0.0, MOST)) },
        row("line_at", "routing.2d.chamfer_line_at", Input::Choice(CHAMFER_LINES)),
        Row { shown: Shown::WhenIs("line_at", "bottom"), ..row("overcut", "routing.2d.chamfer_overcut", Input::Length(0.0, 50.0)) },
        Row { shown: Shown::BallNose, ..row("angle_deg", "routing.2d.chamfer_angle", Input::Angle(1.0, 89.0)) },
        START_DEPTH_ROW,
        row("side", "routing.2d.cut_side", Input::Choice(SIDES_2)),
        row("direction", "ui.direction", Input::Choice(DIRECTIONS)),
        ORDER_ROW,
    ]),
    side_section(),
    copies_section(),
];

const QUICK_ENGRAVE_SECTIONS: &[Section] = &[
    cut(&[
        row("depth", "ui.depth", Input::Length(0.0, MOST)),
        START_DEPTH_ROW,
        row("fill", "routing.2d.fill", Input::Choice(FILLS)),
        Row { shown: Shown::WhenIsNot("fill", "none"), ..row("fill_stepover", "routing.vcarve.stepover", Input::Ratio(0.05, 1.0)) },
        Row {
            shown: Shown::WhenIsOneOf("fill", &["raster", "cross_hatch"]),
            ..row("raster_angle_deg", "routing.2d.raster_angle", Input::Angle(0.0, 360.0))
        },
        row("pass_count", "routing.2d.engrave_passes", Input::Count(1, 50)),
        row("nose_cone", "routing.2d.nose_cone", Input::Toggle),
        row("diamond_drag", "routing.2d.diamond_drag", Input::Toggle),
        Row { shown: Shown::WhenIsOn("diamond_drag"), ..row("drag_pressure", "routing.2d.drag_pressure", Input::Length(0.05, 5.0)) },
        ORDER_ROW,
    ]),
    side_section(),
    copies_section(),
];

const FLUTING_SECTIONS: &[Section] = &[
    cut(&[
        row("depth", "ui.depth", Input::Length(0.0, MOST)),
        START_DEPTH_ROW,
        row("ramp", "routing.2d.ramp", Input::Choice(RAMP_ENDS)),
        Row { shown: Shown::WhenIsNot("ramp", "full"), ..row("ramp_by", "routing.2d.ramp_by", Input::Choice(RAMP_BY)) },
        Row { shown: Shown::WhenIs("ramp_by", "length"), ..row("ramp_length", "routing.2d.ramp_length", Input::Length(0.0, MOST)) },
        Row { shown: Shown::WhenIs("ramp_by", "percent"), ..row("ramp_pct", "routing.2d.ramp_pct", Input::Percent) },
        row("smooth", "ui.smooth", Input::Toggle),
        ORDER_ROW,
    ]),
    side_section(),
    copies_section(),
];

const TEXTURE_SECTIONS: &[Section] = &[
    cut(&[
        Row { help: Some("routing.texture.depth_help"), ..row("depth", "ui.depth", Input::Length(0.0, MOST)) },
        START_DEPTH_ROW,
        row("length", "routing.texture.length", Input::Length(0.0, MOST)),
        Row { help: Some("routing.texture.spacing_help"), ..row("spacing", "routing.texture.spacing", Input::Length(0.0, MOST)) },
        Row { help: Some("routing.texture.spread_help"), ..row("spread", "routing.texture.spread", Input::Ratio(0.0, 1.0)) },
        row("angle_deg", "routing.texture.angle", Input::Angle(-360.0, 360.0)),
        Row { help: Some("routing.texture.seed_help"), ..row("seed", "routing.texture.seed", Input::Count(0, 999_999)) },
    ]),
    side_section(),
    copies_section(),
];

/// Which side of the rail a moulding's section runs to, the engine's `MouldingSide`.
const MOULDING_SIDES: &[(&str, &str)] = &[("outside", "routing.moulding.outside"), ("inside", "routing.moulding.inside")];

const MOULDING_SECTIONS: &[Section] = &[cut(&[
    Row { help: Some("routing.moulding.side_help"), ..row("side", "routing.moulding.side", Input::Choice(MOULDING_SIDES)) },
    Row { help: Some("routing.moulding.stepover_help"), ..row("stepover", "routing.moulding.stepover", Input::Ratio(0.01, 1.0)) },
    Row { help: Some("routing.moulding.allowance_help"), ..row("allowance", "routing.moulding.allowance", Input::Length(0.0, MOST)) },
    START_DEPTH_ROW,
])];

const SKETCH_HATCHES: &[(&str, &str)] = &[("none", "routing.sketch.hatch_none"), ("across", "routing.sketch.hatch_across")];

const SKETCH_CARVE_SECTIONS: &[Section] = &[
    cut(&[
        Row { help: Some("routing.sketch.depth_help"), ..row("depth", "ui.depth", Input::Length(0.0, MOST)) },
        START_DEPTH_ROW,
        row("length", "routing.sketch.length", Input::Length(0.0, MOST)),
        Row { help: Some("routing.sketch.spacing_help"), ..row("spacing", "routing.sketch.spacing", Input::Length(0.0, MOST)) },
        Row { help: Some("routing.sketch.wander_help"), ..row("wander", "routing.sketch.wander", Input::Length(0.0, MOST)) },
        Row { help: Some("routing.sketch.layers_help"), ..row("layers", "routing.sketch.layers", Input::Count(1, 5)) },
        row("hatch", "routing.sketch.hatch", Input::Choice(SKETCH_HATCHES)),
        Row { shown: Shown::WhenIs("hatch", "across"), ..row("hatch_length", "routing.sketch.hatch_length", Input::Length(0.0, MOST)) },
        Row { shown: Shown::WhenIs("hatch", "across"), ..row("hatch_spacing", "routing.sketch.hatch_spacing", Input::Length(0.0, MOST)) },
        Row { shown: Shown::WhenIs("hatch", "across"), ..row("hatch_angle_deg", "routing.sketch.hatch_angle", Input::Angle(1.0, 179.0)) },
        Row { help: Some("routing.sketch.spread_help"), ..row("spread", "routing.texture.spread", Input::Ratio(0.0, 1.0)) },
        Row { help: Some("routing.texture.seed_help"), ..row("seed", "routing.texture.seed", Input::Count(0, 999_999)) },
        ORDER_ROW,
    ]),
    side_section(),
    copies_section(),
];

const THREAD_MILL_SECTIONS: &[Section] = &[
    cut(&[
        row("thread_series", "routing.2d.thread_series", Input::ThreadSeries),
        Row { shown: Shown::WhenIsNot("thread_series", THREAD_CUSTOM), ..row("thread_size", "routing.2d.thread_size", Input::ThreadSize) },
        row("pitch", "ui.pitch", Input::Length(0.0, MOST)),
        row("length", "routing.2d.thread_length", Input::Length(0.0, MOST)),
        START_DEPTH_ROW,
        row("internal", "routing.2d.internal", Input::Toggle),
        row("right_hand", "routing.2d.right_hand", Input::Toggle),
        row("major_diameter", "routing.2d.major_diameter", Input::Length(0.0, MOST)),
        row("thread_depth", "routing.2d.thread_depth", Input::Length(0.0, MOST)),
        row("radial_passes", "routing.2d.radial_passes", Input::Count(1, 100)),
        row("fit_allowance", "routing.2d.fit_allowance", Input::Length(0.0, MOST_ALLOWANCE)),
        row("direction", "ui.direction", Input::Choice(DIRECTIONS)),
        row("tool_points", "routing.2d.tool_points", Input::Count(1, 100)),
        Row { shown: Shown::WhenIsOn("internal"), ..row("clear_first", "routing.2d.clear_first", Input::Toggle) },
        ORDER_ROW,
    ]),
    section(
        HOLES,
        "routing.2d.holes",
        &[
            row("min_diameter", "routing.2d.min_diameter", Input::Length(0.0, MOST)),
            row("max_diameter", "routing.2d.max_diameter", Input::Length(0.0, MOST)),
        ],
    ),
    side_section(),
    copies_section(),
];

const PRISM_SECTIONS: &[Section] = &[
    cut(&[
        row("height", "ui.height", Input::Length(0.0, MOST)),
        START_DEPTH_ROW,
        row("direction", "ui.direction", Input::Choice(DIRECTIONS)),
        ORDER_ROW,
    ]),
    side_section(),
    copies_section(),
];

/// The Laser Profile's tabs, which the command calls bridges. Its `step` (the offset's flattening
/// step) has no row.
const BRIDGES: &str = "routing_laser:bridges";
pub(crate) const POWER: &str = "routing_laser:power";
const LASER_FILL: &str = "routing_laser:fill";
/// A Laser Profile's fills.
const LASER_FILLS: &[(&str, &str)] =
    &[("none", "routing.2d.no_fill"), ("hatch", "routing.laser.fill_hatch"), ("cross_hatch", "routing.2d.cross_hatch_fill")];

const LASER_SECTIONS: &[Section] = &[
    cut(&[
        row("side", "routing.2d.cut_side", Input::Choice(SIDES_3)),
        row("allowance", "routing.2d.allowance", Input::Signed(-MOST_ALLOWANCE, MOST_ALLOWANCE)),
        row("order", "routing.laser.order", Input::Choice(LASER_ORDERS)),
    ]),
    section(
        BRIDGES,
        "routing.2d.tabs",
        &[
            row("bridges", "routing.laser.bridge_count", Input::Count(0, 10_000)),
            Row { help: Some("routing.laser.bridge_spacing_help"), ..row("bridge_spacing", "routing.2d.tab_spacing", Input::Length(0.0, MOST)) },
            row("bridge_length", "routing.2d.tab_length", Input::Length(0.0, MOST)),
            row("bridge_avoid_corners", "routing.2d.tab_avoid_corners", Input::Toggle),
        ],
    ),
    section(
        LEAD,
        "routing.2d.lead_section",
        &[
            row("start_at", "routing.2d.start_at", Input::Choice(LASER_STARTS)),
            row("lead", "routing.2d.lead", Input::Choice(LEADS)),
            Row { shown: Shown::WhenIs("lead", "straight"), ..row("lead_length", "routing.2d.lead_length", Input::Length(0.0, MOST)) },
            Row { shown: Shown::WhenIs("lead", "straight"), ..row("lead_angle_deg", "routing.2d.lead_angle", Input::Angle(0.0, 90.0)) },
            Row { shown: Shown::WhenIs("lead", "arc"), ..row("lead_radius", "routing.2d.lead_radius", Input::Length(0.0, MOST)) },
            Row { shown: Shown::WhenIsNot("lead", "none"), ..row("lead_out", "routing.2d.lead_out", Input::Toggle) },
            row("overcut", "routing.2d.overcut", Input::Length(0.0, MOST)),
        ],
    ),
    section(
        LASER_FILL,
        "routing.laser.fill_section",
        &[
            row("fill", "routing.2d.fill", Input::Choice(LASER_FILLS)),
            Row { shown: Shown::WhenIsNot("fill", "none"), ..row("fill_spacing", "routing.laser.fill_spacing", Input::Length(0.0, MOST)) },
            Row { shown: Shown::WhenIsNot("fill", "none"), ..row("fill_angle_deg", "routing.2d.raster_angle", Input::Angle(0.0, 180.0)) },
            Row { shown: Shown::WhenIsNot("fill", "none"), ..row("overscan", "routing.laser.overscan", Input::Length(0.0, MOST)) },
            Row { shown: Shown::WhenIsNot("fill", "none"), ..row("fill_only", "routing.laser.fill_only", Input::Toggle) },
        ],
    ),
    section(
        POWER,
        "routing.laser.power_section",
        &[
            Row { help: Some("routing.laser.power_help"), ..row("power_pct", "routing.laser.power", Input::Percent) },
            Row { help: Some("routing.laser.feed_help"), ..row("feed", "routing.laser.feed", Input::Feed) },
            row("repeats", "routing.laser.repeats", Input::Count(1, 100)),
        ],
    ),
    side_section(),
    copies_section(),
];

/// The kinds this file's dialogs make, in the ribbon's order.
const KINDS: &[KindDef] = &[
    KindDef {
        command: PROFILE,
        title: "cmd.routing.toolpath.profile",
        sections: PROFILE_SECTIONS,
        source: Source::Outlines,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: true,
        tabs: true,
        default: || Kind::Profile(ProfileParams::fresh()),
    },
    KindDef {
        command: POCKET,
        title: "cmd.routing.toolpath.pocket",
        sections: POCKET_SECTIONS,
        source: Source::Profiles,
        clear: false,
        preview_toggle: false,
        more: Some(MoreTools { key: "more_tools", label: "routing.2d.more_clearing_tool", clears: true }),
        starts: false,
        tabs: false,
        default: || Kind::Pocket(Default::default()),
    },
    KindDef {
        command: STRAIGHT_INLAY,
        title: "cmd.routing.toolpath.straight_inlay",
        sections: STRAIGHT_INLAY_SECTIONS,
        source: Source::Profiles,
        clear: false,
        preview_toggle: false,
        more: Some(MoreTools { key: "more_tools", label: "routing.2d.more_clearing_tool", clears: true }),
        starts: false,
        tabs: false,
        default: || Kind::StraightInlay { inlay: Default::default(), pocket: Default::default(), part: InlayPart::default() },
    },
    KindDef {
        command: DRILL,
        title: "cmd.routing.toolpath.drill",
        sections: DRILL_SECTIONS,
        source: Source::Circles,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::Drill(Default::default()),
    },
    KindDef {
        command: DRILL_BANK,
        title: "cmd.routing.toolpath.drill_bank",
        sections: DRILL_BANK_SECTIONS,
        source: Source::Circles,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::DrillBank(Default::default()),
    },
    KindDef {
        command: ROUNDING,
        title: "cmd.routing.toolpath.rounding",
        sections: ROUNDING_SECTIONS,
        source: Source::Blank,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::Rounding(Default::default()),
    },
    KindDef {
        command: KEYHOLE,
        title: "cmd.routing.toolpath.keyhole",
        sections: KEYHOLE_SECTIONS,
        source: Source::Circles,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::KeyholeSlot(Default::default()),
    },
    KindDef {
        command: DRAG_KNIFE,
        title: "cmd.routing.toolpath.drag_knife",
        sections: DRAG_KNIFE_SECTIONS,
        source: Source::Curves,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::DragKnife(Default::default()),
    },
    KindDef {
        command: CHAMFER,
        title: "cmd.routing.toolpath.chamfer",
        sections: CHAMFER_SECTIONS,
        source: Source::Profiles,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::Chamfer(Default::default()),
    },
    KindDef {
        command: QUICK_ENGRAVE,
        title: "cmd.routing.toolpath.quick_engrave",
        sections: QUICK_ENGRAVE_SECTIONS,
        source: Source::Curves,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::QuickEngrave(Default::default()),
    },
    KindDef {
        command: FLUTING,
        title: "cmd.routing.toolpath.fluting",
        sections: FLUTING_SECTIONS,
        source: Source::Curves,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::Fluting(Default::default()),
    },
    KindDef {
        command: THREAD_MILL,
        title: "cmd.routing.toolpath.thread_mill",
        sections: THREAD_MILL_SECTIONS,
        source: Source::Circles,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::ThreadMill(Default::default()),
    },
    KindDef {
        command: PRISM,
        title: "cmd.routing.toolpath.prism",
        sections: PRISM_SECTIONS,
        source: Source::Profiles,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::Prism(Default::default()),
    },
    KindDef {
        command: LASER_PROFILE,
        title: "cmd.routing.toolpath.laser_profile",
        sections: LASER_SECTIONS,
        source: Source::Outlines,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::LaserProfile(LaserParams::default()),
    },
    KindDef {
        command: TEXTURE,
        title: "cmd.routing.toolpath.texture",
        sections: TEXTURE_SECTIONS,
        source: Source::Profiles,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::Texture(Default::default()),
    },
    KindDef {
        command: MOULDING,
        title: "cmd.routing.toolpath.moulding",
        sections: MOULDING_SECTIONS,
        source: Source::Outlines,
        clear: true,
        preview_toggle: true,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::Moulding(Default::default()),
    },
    KindDef {
        command: SKETCH_CARVE,
        title: "cmd.routing.toolpath.sketch_carve",
        sections: SKETCH_CARVE_SECTIONS,
        source: Source::Curves,
        clear: false,
        preview_toggle: false,
        more: None,
        starts: false,
        tabs: false,
        default: || Kind::SketchCarve(Default::default()),
    },
];

/// The kind's definition for its command: this file's kinds, the V-carve family's
/// (`dialogs_routing_vcarve`) and the 3D and picture kinds' (`dialogs_routing_3d`), which share
/// the form.
pub(crate) fn def_of_command(command: &str) -> Option<&'static KindDef> {
    KINDS.iter().chain(crate::dialogs_routing_vcarve::KINDS.iter()).chain(crate::dialogs_routing_3d::KINDS.iter()).find(|k| k.command == command)
}

/// The kind's definition for a held kind, if a toolpath dialog of this family makes it.
pub(crate) fn def_of_kind(kind: &Kind) -> Option<&'static KindDef> {
    let command = match kind {
        Kind::Profile(_) => PROFILE,
        Kind::Pocket(_) => POCKET,
        Kind::StraightInlay { .. } => STRAIGHT_INLAY,
        Kind::Drill(_) => DRILL,
        Kind::DrillBank(_) => DRILL_BANK,
        Kind::Rounding(_) => ROUNDING,
        Kind::KeyholeSlot(_) => KEYHOLE,
        Kind::DragKnife(_) => DRAG_KNIFE,
        Kind::Chamfer(_) => CHAMFER,
        Kind::QuickEngrave(_) => QUICK_ENGRAVE,
        Kind::Fluting(_) => FLUTING,
        Kind::ThreadMill(_) => THREAD_MILL,
        Kind::Prism(_) => PRISM,
        Kind::Vcarve { .. } => crate::dialogs_routing_vcarve::VCARVE,
        Kind::Inlay { .. } => crate::dialogs_routing_vcarve::INLAY,
        Kind::Roughing3d(_) => crate::dialogs_routing_3d::ROUGHING_3D,
        Kind::Finishing3d(_) => crate::dialogs_routing_3d::FINISHING_3D,
        Kind::PhotoVcarve(_) => crate::dialogs_routing_3d::PHOTO_VCARVE,
        Kind::LaserProfile(_) => LASER_PROFILE,
        Kind::LaserPicture(_) => crate::dialogs_routing_3d::LASER_PICTURE,
        Kind::Texture(_) => TEXTURE,
        Kind::Moulding(_) => MOULDING,
        Kind::SketchCarve(_) => SKETCH_CARVE,
    };
    def_of_command(command)
}

/// A row's slot: the form's value for a row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Slot {
    Number(f64),
    Count(u32),
    Choice(usize),
    Toggle(bool),
    /// Lengths, mm, as the design holds them, and the text the field shows: none until it is
    /// first drawn, which writes them in the job's units. OK reads the text when there is one.
    Lengths(Vec<f64>, Option<String>),
}

/// The form: which kind, whether editing, the name, the tool's place in the picker, a slot for
/// each of the kind's rows. No `PartialEq`: it holds the kind's definition, whose default kind
/// function pointer has no meaningful equality.
#[derive(Clone, Debug)]
pub struct RoutingToolpath {
    def: &'static KindDef,
    /// `Some` when editing a toolpath this one is: OK sends `id`, and the toolpath's order,
    /// enabled state and side are kept unless the form changes them.
    pub id: Option<u64>,
    /// Empty: the engine's next free name.
    pub name: String,
    /// The picker's selection: the place of the tool in [`tool_options`].
    pub tool: usize,
    /// The clearing picker's selection: 0 is "none" (the V-bit alone), otherwise the place in
    /// [`clear_tool_options`] plus one. A kind without a clearing picker holds 0, unused.
    pub clear: usize,
    /// The picture picker's selection: 0 is "none" (a 3D kind cuts its body pick), otherwise the
    /// place in [`crate::dialogs_routing_3d::canvas_options`] plus one. A 2D kind holds 0, unused.
    pub canvas: usize,
    /// A moulding's section picker: 0 is "none", otherwise the place in [`section_options`] plus
    /// one. The other kinds hold 0, unused.
    pub section: usize,
    /// The 3D kinds' Preview toggle: off when the dialog opens, and their computes wait on it (3D
    /// computes are slow). A 2D kind previews regardless, and holds this unused.
    pub preview: bool,
    /// When editing a toolpath whose own tool the design no longer holds (deleted or renamed in
    /// the Tool Library; the toolpath keeps its copy): that tool's name. The picker then leads
    /// with it, chosen, and OK sends no `tool`, so the toolpath keeps cutting with its own tool
    /// rather than whichever of the design's tools happens to come first.
    pub kept_tool: Option<String>,
    /// The same for the V-carve family's clearing tool: its picker offers "none", this kept tool
    /// (chosen), then the design's; kept, OK sends no `clear_tool`.
    pub kept_clear: Option<String>,
    /// When editing, the toolpath's own sources as picks in the view, which the pick box opens
    /// on: while the picks are still exactly these, OK sends no `sources` and the toolpath keeps
    /// its own (a "whole sketch" source stays one, taking in profiles drawn later).
    held_picks: Vec<Sel>,
    /// When editing, the picture picker's selection as it opened.
    held_canvas: usize,
    /// The further tools' pickers: 0 is "none", else the place among the kept ones, then the
    /// design's, plus one. The last is "none" while there is room for more: choosing a tool there
    /// adds another picker ([`more_pickers`]).
    pub more: Vec<usize>,
    /// The toolpath's own further tools the design no longer holds, by name.
    pub kept_more: Vec<String>,
    /// The further tools' pickers as the form opened: while they are still these, OK sends none
    /// and the toolpath keeps its own.
    held_more: Vec<usize>,
    /// The start points and tabs placed in the view.
    pub(crate) places: Places,
    /// The choices a toolpath from before them holds none for: left alone, OK sends none.
    unset: Vec<&'static str>,
    /// What a button asked for when the design has no suitable tool.
    pub(crate) tool_ask: Option<crate::routing_form_tools::Ask>,
    /// What OK would have sent as the form opened: while it still is that, nothing was changed.
    opened: Option<Value>,
    /// The folded sections ([`FOLDED`]) that held a choice of their own as the form opened: they
    /// open unfolded, so an edit never hides one.
    used: Vec<&'static str>,
    slots: Vec<Slot>,
    /// When editing, each slot as the toolpath holds it (none where it holds no value): while a
    /// slot is still that, OK sends nothing for it and the toolpath keeps its own.
    held: Vec<Option<Slot>>,
    /// The Thread Mill's preset rows: what they last filled in.
    thread: ThreadPick,
    /// Select by filter, under the source picks.
    pub(crate) filter: SourceFilter,
}

/// The source picker's filter: the shapes `routing.toolpath.select` finds by
/// kind and size, in every sketch on the material's top or only those picked already. Select puts
/// them in the pick boxes; nothing of it is the toolpath's.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SourceFilter {
    /// [`FILTER_SHAPES`]: closed, open or any.
    pub(crate) shapes: usize,
    /// The longer side of each shape's box seen from above, in the job's units: 0 is no limit.
    pub(crate) min: f64,
    pub(crate) max: f64,
    /// Only in the sketches of the shapes picked already.
    pub(crate) in_picked: bool,
    /// Select was pressed: answered after the frame, with the session ([`answer_filter`]).
    pub(crate) ask: bool,
    /// What the last Select found, or why it found nothing.
    pub(crate) said: Option<String>,
}

/// The filter's shape kinds: the engine's value, and its label key.
const FILTER_SHAPES: &[(&str, &str)] =
    &[("closed", "routing.2d.filter_closed"), ("open", "routing.2d.filter_open"), ("any", "routing.2d.filter_any")];

impl RoutingToolpath {
    /// The form a ribbon click opens, on the engine's defaults, in the job's units.
    pub(crate) fn fresh(def: &'static KindDef, units: solidcraft_engine::feature_routing::JobUnits) -> Self {
        // The V-carve family's engine kinds hold their carve rows under `params` (an inlay's own
        // under `inlay`): flattened, the rows read their keys wherever the design holds them.
        let held = serde_json::to_value((def.default)()).ok().map(flatten_held);
        let slots: Vec<Slot> =
            flat_rows(def).map(|r| slot(r, held.as_ref().and_then(|v| v.get(r.key)).or(fresh_copies(r.key).as_ref()), units)).collect();
        Self {
            def,
            id: None,
            name: String::new(),
            tool: 0,
            clear: 0,
            canvas: 0,
            section: 0,
            preview: false,
            kept_tool: None,
            kept_clear: None,
            held_picks: Vec::new(),
            held_canvas: 0,
            more: vec![0],
            kept_more: Vec::new(),
            held_more: vec![0],
            places: Places::default(),
            unset: Vec::new(),
            tool_ask: None,
            opened: None,
            used: Vec::new(),
            held: vec![None; slots.len()],
            thread: ThreadPick::default(),
            filter: SourceFilter::default(),
            slots,
        }
    }

    /// Whether a new toolpath has what it cuts: a pick, unless its source is the job's material
    /// or a picture. While it has none, OK, Done and Apply are off, as Extrude's are, so neither
    /// runs a command the engine would refuse; after an Apply, Cancel ends the run and keeps what
    /// was applied. A toolpath being edited is never held back here: its own sources may no longer
    /// show as picks.
    pub(crate) fn has_sources(&self, inputs: &[SelInput]) -> bool {
        self.id.is_some()
            || matches!(self.def.source, Source::Blank)
            || self.def.source.is_canvas(self.canvas)
            || inputs.first().is_some_and(|input| !input.items.is_empty())
    }

    /// After Apply, ready for the next toolpath of the kind: the settings stay, and what belonged
    /// to the one just made goes (its name, the start points and tabs placed on its shapes, what
    /// the filter last found, and its "only in the shapes picked"). The picks are cleared with the dialog's.
    pub(crate) fn applied_again(&mut self) {
        self.name.clear();
        self.places = Places::default();
        self.filter.ask = false;
        self.filter.said = None;
        // Nothing is picked now: "only in the shapes picked" would find nothing.
        self.filter.in_picked = false;
        self.tool_ask = None;
    }

    /// The form an existing toolpath opens on: its definition's keys are the commands' keys.
    fn from_def(def: &'static KindDef, held: &Value, id: u64, name: &str, units: solidcraft_engine::feature_routing::JobUnits) -> Self {
        let held = flatten_held(held.clone());
        let slots: Vec<Slot> = flat_rows(def).map(|r| slot(r, held.get(r.key).or(fresh_copies(r.key).as_ref()), units)).collect();
        let fresh = Self::fresh(def, units);
        let changed = |sec: &Section| {
            sec.rows.iter().any(|row| flat_rows(def).zip(slots.iter().zip(&fresh.slots)).any(|(r, (held, fresh))| r.key == row.key && held != fresh))
        };
        let used = def.sections.iter().filter(|sec| FOLDED.iter().any(|(id, _)| *id == sec.id) && changed(sec)).map(|sec| sec.id).collect();
        let unset = flat_rows(def).filter(|r| matches!(r.input, Input::Choice(_)) && held.get(r.key).is_some_and(Value::is_null)).map(|r| r.key);
        let unset = unset.collect();
        let own = flat_rows(def).zip(&slots).map(|(r, s)| held.get(r.key).filter(|v| !v.is_null()).map(|_| s.clone())).collect();
        Self {
            def,
            id: Some(id),
            name: name.to_string(),
            tool: 0,
            clear: 0,
            canvas: 0,
            section: 0,
            preview: false,
            kept_tool: None,
            kept_clear: None,
            held_picks: Vec::new(),
            held_canvas: 0,
            more: vec![0],
            kept_more: Vec::new(),
            held_more: vec![0],
            places: Places::held(&held),
            unset,
            tool_ask: None,
            opened: None,
            used,
            held: own,
            thread: ThreadPick::default(),
            filter: SourceFilter::default(),
            slots,
        }
    }

    /// What OK would send for the form's own fields, and for an edited toolpath its picks too.
    /// Picks alone in a new toolpath's form are not a change: they are in the view already.
    fn sends(&self, app: &SolveApp, inputs: &[SelInput]) -> Option<Value> {
        let mut p = self.params(app).ok()?;
        if self.id.is_some() && cut_picks(self, inputs) != self.held_picks {
            p.insert("sources".into(), Value::Array(sources_now(app, self, inputs)));
        }
        Some(Value::Object(p))
    }

    /// Whether the form holds changes that closing it would drop.
    pub(crate) fn changed(&self, app: &SolveApp, inputs: &[SelInput]) -> bool {
        self.sends(app, inputs) != self.opened
    }

    /// The kind of tool New Tool opens on for this form: the first the toolpath cuts with.
    pub(crate) fn makes(&self) -> Option<ToolKind> {
        self.def.accepts().first().copied()
    }

    /// Whether this dialog previews live: the 2D kinds and the V-carve family always do; the 3D
    /// kinds only with their Preview toggle on, so nothing computes until the user asks (their
    /// computes are slow — a body's sampling can take a minute or more on a curved body).
    pub fn previews(&self) -> bool {
        !self.def.preview_toggle || self.preview
    }

    /// The command that makes or changes this kind of toolpath.
    pub(crate) fn command(&self) -> &'static str {
        self.def.command
    }

    fn slot_at(&self, key: &str) -> Option<&Slot> {
        let i = flat_rows(self.def).position(|r| r.key == key)?;
        self.slots.get(i)
    }

    pub(crate) fn value_of(&self, key: &str) -> Option<Value> {
        let r = flat_rows(self.def).find(|r| r.key == key)?;
        // Millimetres: every row but the feed's reads its slot as the design holds it, and the
        // feed's slot holds the job's units — what the field shows — which is what this answers.
        self.slot_at(key).map(|s| slot_value(r, s, solidcraft_engine::feature_routing::JobUnits::Mm))
    }

    /// Set a row's slot, for the tests that drive the form without its widgets.
    #[cfg(test)]
    pub(crate) fn set_slot(&mut self, key: &str, slot: Slot) {
        if let Some(i) = flat_rows(self.def).position(|r| r.key == key)
            && let Some(at) = self.slots.get_mut(i)
        {
            *at = slot;
        }
    }

    /// Whether another row shows: what it holds says nothing while it does not.
    fn row_shown(&self, app: &SolveApp, key: &str) -> bool {
        flat_rows(self.def).find(|r| r.key == key).is_none_or(|r| self.shown(app, r))
    }

    fn shown(&self, app: &SolveApp, r: &Row) -> bool {
        match r.shown {
            Shown::Always => true,
            Shown::DoubleSided => double_sided(app),
            Shown::WhenIs(key, value) => self.row_shown(app, key) && self.value_of(key).as_ref().and_then(Value::as_str) == Some(value),
            Shown::WhenIsNot(key, value) => self.value_of(key).as_ref().and_then(Value::as_str) != Some(value),
            Shown::WhenIsOn(key) => self.row_shown(app, key) && self.value_of(key).as_ref().and_then(Value::as_bool) == Some(true),
            Shown::WhenIsOneOf(key, values) => {
                self.row_shown(app, key) && self.value_of(key).as_ref().and_then(Value::as_str).is_some_and(|v| values.contains(&v))
            }
            // The 3D kinds' Model and Picture sections: the source is one body or one canvas, so
            // the two sections never show together.
            Shown::BodySource => !self.def.source.is_canvas(self.canvas),
            Shown::CanvasSource => self.def.source.is_canvas(self.canvas),
            Shown::WhenAbove(key) => self.value_of(key).as_ref().and_then(Value::as_f64).is_some_and(|v| v > 0.0),
            Shown::WhenMany(key) => self.value_of(key).as_ref().and_then(Value::as_u64).is_some_and(|n| n > 1),
            Shown::VBit => self.tool_kind(app) == Some(ToolKind::VBit),
            Shown::BallNose => self.tool_kind(app) == Some(ToolKind::BallNose),
            Shown::MoreTools => self.more.iter().any(|m| *m > 0),
        }
    }

    /// The chosen tool's kind: the design's, or the toolpath's own when the design lost it.
    fn tool_kind(&self, app: &SolveApp) -> Option<ToolKind> {
        let routing = app.session.doc.routing.as_ref()?;
        match self.tool.checked_sub(usize::from(self.kept_tool.is_some())) {
            Some(i) => {
                let name = tool_options(app, self.def).into_iter().nth(i)?.name;
                routing.tools.tools.iter().find(|t| t.name == name).map(|t| t.geometry.kind)
            }
            None => routing.job.toolpaths.iter().find(|t| Some(t.id.0) == self.id).map(|t| t.kind.tool().kind),
        }
    }

    /// Whether the cuts start at places picked in the view.
    pub(crate) fn picks_starts(&self) -> bool {
        self.def.starts && self.value_of("start_at").as_ref().and_then(Value::as_str) == Some("picked")
    }

    /// Whether a Photo V-carve's grooves follow a line picked in the view.
    fn follows_line(&self) -> bool {
        self.def.source == Source::Canvas && self.value_of("direction").as_ref().and_then(Value::as_str) == Some("follow")
    }

    /// Whether a 3D toolpath's boundary is a picked shape.
    fn follows_shape(&self) -> bool {
        self.value_of("boundary").as_ref().and_then(Value::as_str) == Some("shape")
    }

    /// The even tabs the form asks for: so many, or one about every so many mm.
    pub(crate) fn even_tabs(&self) -> Option<Value> {
        let spacing = self.value_of("tab_spacing").as_ref().and_then(Value::as_f64).filter(|d| *d > 0.0);
        let count = self.value_of("tabs").as_ref().and_then(Value::as_u64).filter(|n| *n > 0);
        spacing.map(|d| json!({"spacing": d})).or_else(|| count.map(|n| json!({"count": n})))
    }

    /// The kind's parameters OK sends: every row shown (when editing, those changed), and the name
    /// when it has one. A tool the
    /// picker holds is the picker's selection's name; with no suitable tool there is none, and
    /// the engine refuses the create, "`tool` is required", with the form kept open.
    pub fn params(&self, app: &SolveApp) -> Result<Map<String, Value>, String> {
        let units = job_units(app);
        let mut p = Map::new();
        for ((r, s), held) in flat_rows(self.def).zip(&self.slots).zip(&self.held) {
            if r.input.form_only() || !self.shown(app, r) || held.as_ref().is_some_and(|h| untouched(h, s, units)) {
                continue;
            }
            if let Slot::Number(v) = s
                && !v.is_finite()
            {
                return Err(tr!("routing.2d.not_a_number", field = tr(r.label)));
            }
            if let Slot::Lengths(_, Some(text)) = s {
                let typed = typed_lengths(text, units).ok_or_else(|| tr!("routing.2d.not_lengths", field = tr(r.label)))?;
                insert_at(&mut p, r.key, json!(typed));
                continue;
            }
            // A choice the toolpath was made without, left at what the form shows for none.
            if self.unset.contains(&r.key) && *s == Slot::Choice(0) {
                continue;
            }
            insert_at(&mut p, r.key, slot_value(r, s, units));
        }
        if !self.name.trim().is_empty() {
            p.insert("name".into(), json!(self.name.trim()));
        }
        // "None" sends nothing: the engine says the section is missing when it computes.
        if self.def.command == MOULDING
            && let Some((id, _)) = section_options(app).get(self.section.wrapping_sub(1))
        {
            p.insert("section_sketch".into(), json!(id));
        }
        // A kept tool leads the picker: chosen, it sends nothing, and the toolpath keeps its own.
        let kept = usize::from(self.kept_tool.is_some());
        if let Some(t) = self.tool.checked_sub(kept).and_then(|i| tool_options(app, self.def).into_iter().nth(i)) {
            // By its id: another tool may take the name before the command runs.
            p.insert("tool".into(), json!(t.id));
        }
        if self.def.clear {
            // "None" sends null rather than nothing: on an update, leaving the key out would keep
            // the toolpath's own clearing tool (the engine's three-valued `clear_tool`: absent
            // keeps, null cuts with the V-bit alone, a name picks that tool). A kept clearing tool
            // stands second, after "none": chosen, it sends nothing, so the toolpath keeps it.
            let kept = usize::from(self.kept_clear.is_some());
            if !(kept == 1 && self.clear == 1) {
                let (key, ..) = second_tool(self.def);
                match self.clear.checked_sub(1 + kept).and_then(|i| second_options(app, self.def).into_iter().nth(i)) {
                    Some(t) => {
                        p.insert(key.into(), json!(t.id));
                    }
                    None => {
                        p.insert(key.into(), Value::Null);
                    }
                }
            }
        }
        if let Some(more) = self.def.more
            && self.more != self.held_more
        {
            let options = more_options(app, self.def);
            let mut ids = Vec::new();
            for m in self.more.iter().filter(|m| **m > 0) {
                match m.checked_sub(1 + self.kept_more.len()).and_then(|i| options.get(i)) {
                    Some(t) => ids.push(t.id.clone()),
                    // The command takes the design's tools: one it no longer has cannot go in a
                    // changed list, and is said, never dropped.
                    None => {
                        let gone = self.kept_more.get(m - 1).map(String::as_str).unwrap_or_default();
                        return Err(tr!("routing.2d.kept_more_gone", name = gone));
                    }
                }
            }
            p.insert(more.key.into(), json!(ids));
        }
        if self.picks_starts() {
            p.insert("start_points".into(), self.places.json(Which::Start));
        }
        if self.def.tabs {
            p.insert("tab_points".into(), self.places.json(Which::Tab));
        }
        if let Some(id) = self.id {
            p.insert("id".into(), json!(id));
        }
        Ok(p)
    }
}

/// Whether the job is double-sided: the face row only means something then.
fn double_sided(app: &SolveApp) -> bool {
    app.session.doc.routing.as_ref().is_some_and(|r| matches!(r.setup.job, Some(ref j) if matches!(j.job_type, JobType::DoubleSided)))
}

/// A held kind's rows at the top level: the 2D kinds serialize flat, the V-carve family's hold
/// the carve's rows under `params`, a straight inlay its pocket's under `pocket`, and an inlay's
/// own under `inlay` (the engine's `Kind`'s shape).
/// The 3D kinds' picture rides as an `image` object, lifted into `image.`-prefixed keys the way
/// [`insert_at`] writes them back. The other keys (`type`, the tools, `part`, `clear_tool`) are
/// already where they belong.
fn flatten_held(mut held: Value) -> Value {
    let Some(obj) = held.as_object_mut() else { return held };
    // The inlay's own come last: its plug's start depth has the name a V-carve has for its own.
    for key in ["params", "pocket", "inlay"] {
        if let Some(Value::Object(nested)) = obj.get(key).cloned() {
            obj.extend(nested);
        }
    }
    if let Some(Value::Object(image)) = obj.get("image").cloned() {
        for (key, value) in image {
            obj.insert(format!("image.{key}"), value);
        }
    }
    held
}

/// Insert a row's value at its key: a key holding a `.` names a field of a nested object (the 3D
/// kinds' picture rows are the engine's `image` object — `image.width` writes over `image`'s
/// `width`, and [`flatten_held`] lifts it back for the form to read).
fn insert_at(p: &mut Map<String, Value>, key: &str, value: Value) {
    let Some((head, rest)) = key.split_once('.') else {
        p.insert(key.into(), value);
        return;
    };
    let entry = p.entry(head).or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(obj) = entry {
        insert_at(obj, rest, value);
    }
}

/// A row's slot from a held value, or the row's first place when the design holds nothing. The
/// feed's held value is mm/min; the slot takes it in the job's units, the units the field shows.
fn slot(r: &Row, value: Option<&Value>, units: solidcraft_engine::feature_routing::JobUnits) -> Slot {
    match r.input {
        Input::Length(..) | Input::Signed(..) | Input::Angle(..) | Input::Seconds | Input::Ratio(..) | Input::Percent => {
            Slot::Number(value.and_then(Value::as_f64).unwrap_or(0.0))
        }
        // A feed reads in the job's units, as the tool form's does, and the design holds mm/min.
        Input::Feed => Slot::Number(value.and_then(Value::as_f64).unwrap_or(0.0) * units_per_mm(units)),
        Input::Count(..) => Slot::Count(value.and_then(Value::as_u64).unwrap_or(0) as u32),
        Input::Toggle => Slot::Toggle(value.and_then(Value::as_bool).unwrap_or(false)),
        Input::Lengths => {
            Slot::Lengths(value.and_then(Value::as_array).map_or_else(Vec::new, |a| a.iter().filter_map(Value::as_f64).collect()), None)
        }
        Input::Choice(options) => Slot::Choice(options.iter().position(|(v, _)| value.and_then(Value::as_str) == Some(v)).unwrap_or(0)),
        // Custom: a form opens on the numbers it holds, and finds their thread when it draws.
        Input::ThreadSeries | Input::ThreadSize => Slot::Choice(0),
        Input::Side => Slot::Choice(match value.and_then(Value::as_u64) {
            Some(2) => 1,
            _ => 0,
        }),
    }
}

/// A slot as the engine takes it. The feed's slot holds the job's units; the engine reads mm/min.
fn slot_value(r: &Row, s: &Slot, units: solidcraft_engine::feature_routing::JobUnits) -> Value {
    match (r.input, s) {
        (Input::Choice(options), Slot::Choice(i)) => options.get(*i).map_or(Value::Null, |(v, _)| Value::String((*v).into())),
        (Input::Side, Slot::Choice(i)) => json!(if *i == 1 { 2u64 } else { 1u64 }),
        // Read by the rows it shows: the series' key, or Custom's. Never sent.
        (Input::ThreadSeries, Slot::Choice(i)) => {
            i.checked_sub(1).and_then(|i| mill_series().get(i).map(|(_, key, _)| json!(key))).unwrap_or_else(|| json!(THREAD_CUSTOM))
        }
        (Input::Feed, Slot::Number(v)) => json!(v / units_per_mm(units)),
        (_, Slot::Number(v)) => json!(v),
        (_, Slot::Count(n)) => json!(n),
        (_, Slot::Toggle(b)) => Value::Bool(*b),
        (_, Slot::Lengths(mm, _)) => json!(mm),
        (_, Slot::Choice(_)) => Value::Null,
    }
}

/// The Thread Mill series' value for Custom: the pitch and diameter as typed.
const THREAD_CUSTOM: &str = "custom";

/// The series a Thread Mill's presets offer: the app's thread catalogue's parallel threads of the
/// 60° form, as each one's item, key and name. The toolpath's depth is the 60° form's
/// (`thread_depth` 0 is 0.6134 × pitch), so a taper thread (NPT, R), whose diameter changes down
/// the hole, and the other forms (Acme, trapezoidal, BSPP's 55°) are not offered: the form's
/// numbers would cut them wrong.
fn mill_series() -> std::rc::Rc<[(solidcraft_kernel::threads::ThreadItem, String, String)]> {
    thread_local! {
        static SERIES: std::cell::OnceCell<std::rc::Rc<[(solidcraft_kernel::threads::ThreadItem, String, String)]>> = const { std::cell::OnceCell::new() };
    }
    SERIES.with(|kept| {
        kept.get_or_init(|| {
            let sixty = |t: &solidcraft_engine::doc::thread_forms::ScrewThread| {
                t.taper.is_none() && t.included_angle.is_some_and(|a| (a - 60.0).abs() < 1e-6)
            };
            crate::dialogs_thread::catalogue()
                .iter()
                .filter(|c| !solidcraft_engine::doc::thread_forms::is_custom(c.item))
                .filter(|c| {
                    [true, false]
                        .iter()
                        .flat_map(|&side| crate::dialogs_thread::numbers(c.item, side).first().cloned())
                        .any(|n| solidcraft_engine::doc::thread_forms::read_thread(&n.designation).is_ok_and(|t| sixty(&t)))
                })
                .map(|c| (c.item, solidcraft_engine::doc::thread_forms::series_key(c.item), c.name.clone()))
                .collect()
        })
        .clone()
    })
}

/// What a Thread Mill's preset rows last did: the series and size picked (0: Custom), on which
/// side, and the major diameter and pitch they filled in, while those are still the numbers.
#[derive(Clone, Debug, Default)]
struct ThreadPick {
    /// Whether the form has looked for the thread of the numbers it opened on.
    looked: bool,
    picked: (usize, usize, bool),
    filled: Option<(f64, f64)>,
}

impl RoutingToolpath {
    fn row_at(&self, key: &str) -> Option<usize> {
        flat_rows(self.def).position(|r| r.key == key)
    }

    fn number_at(&self, i: usize) -> Option<f64> {
        match self.slots.get(i) {
            Some(Slot::Number(v)) => Some(*v),
            _ => None,
        }
    }

    fn choice_at(&self, i: usize) -> usize {
        match self.slots.get(i) {
            Some(Slot::Choice(c)) => *c,
            _ => 0,
        }
    }

    /// Whether the thread is cut in a hole (the Thread Mill's `internal`, on by default).
    fn thread_internal(&self) -> bool {
        self.value_of("internal").as_ref().and_then(Value::as_bool).unwrap_or(true)
    }

    /// The sizes of the series the Thread Mill's preset row picks, on the side the thread is cut:
    /// none for Custom, or for a kind without the row.
    fn thread_sizes(&self) -> std::rc::Rc<[crate::dialogs_thread::Numbers]> {
        let series = self.row_at("thread_series").map_or(0, |i| self.choice_at(i));
        match series.checked_sub(1).and_then(|i| mill_series().get(i).map(|(item, ..)| *item)) {
            Some(item) => crate::dialogs_thread::numbers(item, self.thread_internal()),
            None => std::rc::Rc::from([]),
        }
    }

    /// Keeps the Thread Mill's preset rows and its numbers together, after the form is drawn: a
    /// thread picked (a series, then a size) fills the pitch and the major diameter, which the user
    /// sees and can change; either changed, the rows read Custom again, so a preset never stands
    /// beside numbers it did not give. The form opens on the thread its numbers are, if any. Only
    /// the numbers are sent. Whether anything changed.
    fn sync_thread(&mut self) -> bool {
        let (Some(si), Some(zi), Some(pi), Some(mi)) =
            (self.row_at("thread_series"), self.row_at("thread_size"), self.row_at("pitch"), self.row_at("major_diameter"))
        else {
            return false;
        };
        let internal = self.thread_internal();
        let numbers = (self.number_at(mi).unwrap_or(0.0), self.number_at(pi).unwrap_or(0.0));
        let set = |s: &mut Self, series: usize, size: usize| {
            s.slots[si] = Slot::Choice(series);
            s.slots[zi] = Slot::Choice(size);
        };
        if !self.thread.looked {
            self.thread.looked = true;
            let found = mill_series().iter().enumerate().find_map(|(k, (item, ..))| {
                let sizes = crate::dialogs_thread::numbers(*item, internal);
                sizes.iter().position(|n| (n.major, n.pitch) == numbers).map(|z| (k + 1, z))
            });
            if let Some((series, size)) = found {
                set(self, series, size);
                self.thread = ThreadPick { looked: true, picked: (series, size, internal), filled: Some(numbers) };
                return true;
            }
            self.thread.picked = (0, 0, internal);
            return false;
        }
        let (series, mut size) = (self.choice_at(si), self.choice_at(zi));
        let (was_series, was_size, was_internal) = self.thread.picked;
        if (series, size, internal) == self.thread.picked {
            // The numbers changed by hand: they are the user's now.
            if self.thread.filled.is_some_and(|f| f != numbers) {
                set(self, 0, 0);
                self.thread = ThreadPick { looked: true, picked: (0, 0, internal), filled: None };
                return true;
            }
            return false;
        }
        if series != was_series {
            // Another series starts at its first size.
            size = 0;
        } else if internal != was_internal && size == was_size {
            // The other side lists its own sizes: the same thread, where it has it.
            let name = self.thread.filled.and_then(|_| {
                let item = series.checked_sub(1).and_then(|i| mill_series().get(i).map(|(item, ..)| *item))?;
                crate::dialogs_thread::numbers(item, was_internal).get(was_size).map(|n| n.designation.clone())
            });
            match name.and_then(|name| self.thread_sizes().iter().position(|n| n.designation == name)) {
                Some(z) => size = z,
                None => {
                    set(self, 0, 0);
                    self.thread = ThreadPick { looked: true, picked: (0, 0, internal), filled: None };
                    return true;
                }
            }
        }
        let picked = self.thread_sizes().get(size).cloned().filter(|_| series > 0);
        match picked {
            Some(n) => {
                set(self, series, size);
                self.slots[mi] = Slot::Number(n.major);
                self.slots[pi] = Slot::Number(n.pitch);
                self.thread = ThreadPick { looked: true, picked: (series, size, internal), filled: Some((n.major, n.pitch)) };
            }
            // Custom, or a series with no size on this side: the numbers stay as they are.
            None => {
                set(self, 0, 0);
                self.thread = ThreadPick { looked: true, picked: (0, 0, internal), filled: None };
            }
        }
        true
    }
}

/// Whether a slot still holds what the toolpath does. A list of lengths does while its text reads
/// as the list was written.
fn untouched(held: &Slot, now: &Slot, units: solidcraft_engine::feature_routing::JobUnits) -> bool {
    match (held, now) {
        (Slot::Lengths(was, _), Slot::Lengths(mm, text)) => was == mm && text.as_ref().is_none_or(|t| *t == lengths_text(was, units)),
        _ => held == now,
    }
}

/// A field's limits, let out to the value the toolpath holds: a field drawn on a value outside its
/// limits would change it.
fn limits(least: f64, most: f64, held: Option<&Slot>) -> std::ops::RangeInclusive<f64> {
    match held {
        Some(Slot::Number(v)) if v.is_finite() => least.min(*v)..=most.max(*v),
        _ => least..=most,
    }
}

/// [`limits`] for a count.
fn count_limits(least: u32, most: u32, held: Option<&Slot>) -> std::ops::RangeInclusive<u32> {
    match held {
        Some(Slot::Count(n)) => least.min(*n)..=most.max(*n),
        _ => least..=most,
    }
}

/// Lengths as the field shows them: in the job's units, separated by `; `.
fn lengths_text(mm: &[f64], units: solidcraft_engine::feature_routing::JobUnits) -> String {
    let per_mm = units_per_mm(units);
    mm.iter().map(|v| number(v * per_mm)).collect::<Vec<_>>().join("; ")
}

/// The lengths typed into a field, mm: each item, between `;` or `,`, a length in the job's units
/// (or with its own unit, or a fraction). None when an item is not a length.
fn typed_lengths(text: &str, units: solidcraft_engine::feature_routing::JobUnits) -> Option<Vec<f64>> {
    text.split([';', ',']).map(str::trim).filter(|t| !t.is_empty()).map(|t| crate::prefs::parse_length_mm(t, units_per_mm(units))).collect()
}

/// How many of the job's units make a millimetre.
fn units_per_mm(units: solidcraft_engine::feature_routing::JobUnits) -> f64 {
    match units {
        solidcraft_engine::feature_routing::JobUnits::Mm => 1.0,
        solidcraft_engine::feature_routing::JobUnits::In => 1.0 / 25.4,
    }
}

/// One tool of the picker: the design's tool, as the dropdown shows it.
pub(crate) struct ToolOpt {
    /// The design tool's hidden id, which a toolpath holds it by.
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) label: String,
}

/// Whether the picker's option `t` is the tool a toolpath holds: by the design tool's id when the
/// toolpath has one, else by its library name, in any case.
fn holds(t: &ToolOpt, id: Option<&str>, name: Option<&str>) -> bool {
    match id {
        Some(id) => t.id == id,
        None => name.is_some_and(|n| t.name.eq_ignore_ascii_case(n)),
    }
}

/// The design's tools that suit the kind, in the job's order. The kinds come from the engine's
/// own list, so the picker never offers a tool it would refuse.
pub(crate) fn tool_options(app: &SolveApp, def: &KindDef) -> Vec<ToolOpt> {
    tools_where(app, def.accepts())
}

/// The design's tools that clear a V-carve's capped floor: a flat end mill or bull nose, the
/// engine's own rule for the family's clearing tool (`clear_tool_given`).
pub(crate) fn clear_tool_options(app: &SolveApp) -> Vec<ToolOpt> {
    tools_where(app, &[ToolKind::EndMill, ToolKind::BullNose])
}

/// The sketches a moulding's section may be drawn in, by feature id and name, in the design's order.
pub(crate) fn section_options(app: &SolveApp) -> Vec<(u64, String)> {
    app.session.model.state().sketches.iter().map(|ss| (ss.feature, ss.name.clone())).collect()
}

/// The second picker's key, label and handle: a moulding's roughing tool, else a V-carve's
/// clearing tool.
fn second_tool(def: &KindDef) -> (&'static str, &'static str, &'static str) {
    if def.command == MOULDING {
        ("rough_tool", "routing.moulding.rough_tool", "dialog:routing_2d:rough_tool")
    } else {
        ("clear_tool", "routing.vcarve.clear_tool", "dialog:routing_2d:clear_tool")
    }
}

/// The design's tools the second picker offers: a moulding roughs with an end mill or a ball nose.
fn second_options(app: &SolveApp, def: &KindDef) -> Vec<ToolOpt> {
    if def.command == MOULDING { tools_where(app, &[ToolKind::EndMill, ToolKind::BallNose]) } else { clear_tool_options(app) }
}

/// The further tools' pickers: the tools chosen, then one on "none" while there is room for more.
fn more_pickers(chosen: &[usize]) -> Vec<usize> {
    chosen.iter().copied().filter(|m| *m > 0).chain([0]).take(MAX_MORE_TOOLS).collect()
}

/// The design's tools a kind's further pickers offer.
fn more_options(app: &SolveApp, def: &KindDef) -> Vec<ToolOpt> {
    match def.more {
        Some(m) if m.clears => clear_tool_options(app),
        Some(_) => tool_options(app, def),
        None => Vec::new(),
    }
}

/// The design's tools of the given kinds, in the job's order: the name, the diameter in the
/// job's units, and the cutting data's feed for the job's material when the tool has one.
fn tools_where(app: &SolveApp, accepts: &[ToolKind]) -> Vec<ToolOpt> {
    let Some(routing) = app.session.doc.routing.as_ref() else { return Vec::new() };
    let units = routing.setup.job.as_ref().map_or_default(|j| j.units);
    let material = routing.setup.material_name.as_deref().unwrap_or_default();
    routing
        .tools
        .tools
        .iter()
        .filter(|t| accepts.contains(&t.geometry.kind))
        .map(|t| {
            let mut label = format!("{} — Ø{} {}", t.name, number(t.geometry.diameter / units.mm()), unit_name(units));
            // The feed in the job's units a minute, as the diameter is in the job's units.
            if !material.is_empty()
                && let Some(c) = t.cutting.iter().find(|c| c.material == material)
                && c.feed > 0.0
            {
                label.push_str(&format!(" — F{} {}/min", number(c.feed / units.mm()), unit_name(units)));
            }
            ToolOpt { id: t.id.clone(), name: t.name.clone(), label }
        })
        .collect()
}

/// The job's units as the length field names them.
fn unit_name(units: solidcraft_engine::feature_routing::JobUnits) -> &'static str {
    match units {
        solidcraft_engine::feature_routing::JobUnits::Mm => "mm",
        solidcraft_engine::feature_routing::JobUnits::In => "in",
    }
}

/// The job's units: the design's routing job's, millimetres when the design has none.
pub(crate) fn job_units(app: &SolveApp) -> solidcraft_engine::feature_routing::JobUnits {
    app.session.doc.routing.as_ref().map_or_default(|r| r.setup.job.as_ref().map_or_default(|j| j.units))
}

/// A number as shown: up to four places, trailing zeros dropped.
fn number(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    let text = format!("{v:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-" { "0".into() } else { text.to_string() }
}

/// The tool kinds as a person reads them, for the no-suitable-tool line: each kind's name from
/// the catalogs, the Tool Library's own words.
fn tool_kind_names(kinds: &[ToolKind]) -> String {
    let names: Vec<&str> = kinds.iter().map(|k| solidcraft_ui_text::tr_by_id(crate::routing_tools_panel::kind_key(*k))).collect();
    names.join(", ")
}

/// The form a ribbon click opens, on the engine's defaults.
pub fn start(app: &SolveApp, id: &str) -> Option<(DialogKind, Vec<SelInput>)> {
    let def = def_of_command(id)?;
    let (mut s, inputs) = (RoutingToolpath::fresh(def, job_units(app)), inputs_for(def));
    // An inlay's plug can't be cut without a clearing tool: it opens on the design's first.
    if matches!((def.default)(), solidcraft_engine::feature_routing::Kind::Inlay { .. }) && !clear_tool_options(app).is_empty() {
        s.clear = 1;
    }
    // A drill bank is for the head of the job's machine, and a rounding for the job's blank, as the
    // engine makes them.
    let setup = app.session.doc.routing.as_ref().map(|r| &r.setup);
    let own = match def.command {
        DRILL_BANK => setup.and_then(|s| s.machine_entry.as_ref()?.drill_bank).and_then(|b| serde_json::to_value(b.head).ok()),
        ROUNDING => serde_json::to_value(solidcraft_engine::feature_routing::RoundingParams::for_blank(setup.and_then(|s| s.job.as_ref()))).ok(),
        _ => None,
    };
    if let Some(head) = own {
        for (r, at) in flat_rows(def).zip(&mut s.slots) {
            if let Some(v) = head.get(r.key) {
                *at = slot(r, Some(v), job_units(app));
            }
        }
    }
    s.opened = s.sends(app, &inputs);
    Some((DialogKind::RoutingToolpath(s), inputs))
}

/// The form editing a toolpath opens on: its definition's keys are the commands' keys. `None` when
/// the design holds no such toolpath, or it is not one the toolpath dialogs make. This is the entry
/// point the Toolpaths folder and panel open Edit with.
pub fn edit(app: &SolveApp, toolpath_id: u64) -> Option<(DialogKind, Vec<SelInput>)> {
    let routing = app.session.doc.routing.as_ref()?;
    let tp = routing.job.toolpaths.iter().find(|t| t.id.0 == toolpath_id)?;
    let def = def_of_kind(&tp.kind)?;
    let mut held = serde_json::to_value(&tp.kind).ok()?;
    // `material_side` and the copies ride on the toolpath's definition, not among the kind's serialized fields:
    // the form opens on what the toolpath holds. A direction with one copy has no spacing to show.
    if let Some(obj) = held.as_object_mut() {
        obj.insert("material_side".into(), json!(if tp.side.is_one() { 1u64 } else { 2u64 }));
        let copies = tp.copies.unwrap_or(solidcraft_engine::feature_routing::Copies::ONE);
        for (key, n, spacing) in [("columns", copies.columns, copies.spacing_x), ("rows", copies.rows, copies.spacing_y)] {
            obj.insert(format!("copies.{key}"), json!(n));
            if n > 1 {
                obj.insert(format!("copies.spacing_{}", if key == "columns" { "x" } else { "y" }), json!(spacing));
            }
        }
    }
    let mut s = RoutingToolpath::from_def(def, &held, tp.id.0, &tp.name, job_units(app));
    // The toolpath holds the tool it cut with by the design tool's id (an older one by the library
    // name it came from): the picker opens on that tool when the design still has it. When it does
    // not (the tool was deleted), the picker leads with the toolpath's own tool, chosen, and OK
    // keeps it — it never falls back on another tool.
    let own = tp.kind.tool();
    let held_name = own.library_name.as_deref();
    let held_id = own.tool_id.as_deref();
    match tool_options(app, def).iter().position(|t| holds(t, held_id, held_name)) {
        Some(i) => s.tool = i,
        None => {
            s.kept_tool = Some(held_name.map_or_else(|| own.name(), str::to_string));
            s.tool = 0;
        }
    }
    // The clearing picker opens the same way: the held `clear_tool`'s name when the design still
    // has it, "none" when it is null or absent (the V-bit alone), and the held tool kept when the
    // design no longer has it.
    if def.clear {
        let held_clear = held.get(second_tool(def).0).filter(|c| c.is_object());
        let held_clear_name =
            held_clear.and_then(|c| c.get("library_name").and_then(Value::as_str).or_else(|| c.get("name").and_then(Value::as_str)));
        let held_clear_id = held_clear.and_then(|c| c.get("tool_id").and_then(Value::as_str));
        match (held_clear, second_options(app, def).iter().position(|t| holds(t, held_clear_id, held_clear_name))) {
            (None, _) => s.clear = 0,
            (Some(_), Some(i)) => s.clear = i + 1,
            (Some(_), None) => {
                s.kept_clear = Some(held_clear_name.unwrap_or_default().to_string());
                s.clear = 1;
            }
        }
    }
    // The picture picker opens the same way: the toolpath's canvas source's id when the design
    // still has the canvas, and "none" when the toolpath cuts a body.
    if matches!(def.source, Source::Body | Source::Canvas) {
        let held_canvas = tp.sources.iter().find_map(|s| match s {
            SourceRef::Canvas { canvas } => Some(canvas.clone()),
            _ => None,
        });
        s.canvas = canvas_options(app).iter().position(|(id, _)| held_canvas.as_ref().is_some_and(|h| h == id)).map_or(0, |i| i + 1);
    }
    s.held_canvas = s.canvas;
    // A moulding's section picker opens on its sketch while the design has it.
    if def.command == MOULDING {
        let held_section = held.get("section_sketch").and_then(Value::as_u64);
        s.section = section_options(app).iter().position(|(id, _)| Some(*id) == held_section).map_or(0, |i| i + 1);
    }
    // The further tools open the same way, each kept when the design no longer has it.
    if let Some(m) = def.more {
        let list = held
            .get(m.key)
            .or_else(|| ["params", "pocket"].iter().find_map(|k| held.get(*k)?.get(m.key)))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        // Each further tool by its id when it has one, else its name.
        let held: Vec<(Option<String>, String)> = list
            .iter()
            .filter_map(|t| {
                let name = t.get("library_name").and_then(Value::as_str).or_else(|| t.get("name").and_then(Value::as_str))?;
                Some((t.get("tool_id").and_then(Value::as_str).map(str::to_string), name.to_string()))
            })
            .collect();
        let names: Vec<String> = held.iter().map(|(_, n)| n.clone()).collect();
        let options = more_options(app, def);
        let place = |n: &String| {
            let id = held.iter().find(|(_, h)| h == n).and_then(|(id, _)| id.as_deref());
            options.iter().position(|t| holds(t, id, Some(n)))
        };
        s.kept_more = names.iter().filter(|n| place(n).is_none()).cloned().collect();
        let kept = s.kept_more.len();
        let mut gone = 0;
        s.more = names
            .iter()
            .map(|n| match place(n) {
                Some(i) => 1 + kept + i,
                None => {
                    gone += 1;
                    gone
                }
            })
            .collect();
        s.more = more_pickers(&s.more);
        s.held_more = s.more.clone();
    }
    // The pick boxes open on the toolpath's own sources, so the form shows what it cuts: the
    // first on what the kind cuts, a second on its open lines or its boundary's shapes.
    let picks = held_picks(app, &tp.sources);
    let mut inputs = inputs_for(def);
    let second = |sel: &Sel| match def.source {
        Source::Body => matches!(sel, Sel::Profile { .. }),
        _ => false,
    };
    // The body a 2D or V-carve cut is laid onto has its own box.
    let (onto, picks): (Vec<Sel>, Vec<Sel>) = picks.into_iter().partition(|sel| lays_onto(def) && matches!(sel, Sel::Body { .. }));
    let (beside, first): (Vec<Sel>, Vec<Sel>) = picks.into_iter().partition(second);
    s.held_picks = first.iter().chain(&beside).chain(&onto).cloned().collect();
    for (input, items) in inputs.iter_mut().filter(|i| i.label != LAY_ONTO).zip([first, beside]) {
        input.items = items;
    }
    if let Some(input) = inputs.iter_mut().find(|i| i.label == LAY_ONTO) {
        input.items = onto;
    }
    s.opened = s.sends(app, &inputs);
    Some((DialogKind::RoutingToolpath(s), inputs))
}

/// A toolpath's sources as the picks in the view that make them: a profile source's loops as
/// their profiles (every profile of the sketch for a "whole sketch" source), a curve source's
/// curves, a body. Empty when any source cannot be shown as a pick — a lost sketch, a loop the
/// sketch no longer bounds — so the pick box opens empty and OK keeps the sources as they are.
/// A canvas is the picture drop-down's, not a pick.
fn held_picks(app: &SolveApp, sources: &[SourceRef]) -> Vec<Sel> {
    let model = app.session.model.state();
    let mut out = Vec::new();
    for source in sources {
        match source {
            SourceRef::Profiles { sketch, loops, sides } => {
                let Some(ss) = model.sketch(*sketch) else { return Vec::new() };
                if loops.is_empty() {
                    out.extend((0..ss.profiles.len()).map(|index| Sel::Profile { sketch: *sketch, index }));
                    continue;
                }
                let Ok(picked) = profiles_of_loops(ss, loops, sides) else { return Vec::new() };
                out.extend(picked.into_iter().map(|index| Sel::Profile { sketch: *sketch, index }));
            }
            SourceRef::Curves { sketch, curves } => {
                out.extend(curves.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: Some(*sketch) }));
            }
            SourceRef::Body { name, .. } => out.push(Sel::Body { name: name.clone() }),
            SourceRef::Canvas { .. } => {}
        }
    }
    out
}

/// The shapes picked in the view as toolpath `sources`: a profile pick its outer loop's curves, a
/// curve pick its curve, grouped per sketch as `SourceRef` holds them. Picks of anything else, and
/// picks the design can no longer resolve, are left out.
pub(crate) fn view_sources(app: &SolveApp, picks: &[Sel]) -> Vec<Value> {
    let mut sketch_picks = SketchPicks::default();
    let mut bodies: Vec<String> = Vec::new();
    for sel in picks {
        match sel {
            // A 3D toolpath's model, for a template that holds one.
            Sel::Body { name } => bodies.push(name.clone()),
            _ => sketch_picks.add(app, sel, true, true),
        }
    }
    let bodies = bodies.into_iter().map(|name| json!({"type": "body", "name": name}));
    sketch_picks.sources(app).into_iter().chain(bodies).collect()
}

/// The closed shapes and the curves picked, grouped per sketch in the order first picked: the
/// one way a pick becomes a sketch source, from the view or from a form's pick boxes.
#[derive(Default)]
struct SketchPicks {
    shapes: Vec<(u64, Vec<usize>)>,
    curves: Vec<(u64, Vec<String>)>,
}

impl SketchPicks {
    /// Take `sel` if it is a profile pick and `profiles`, or a curve pick and `curves`. A curve
    /// picked with no sketch named is the open sketch's; with none open it is left out.
    fn add(&mut self, app: &SolveApp, sel: &Sel, profiles: bool, curves: bool) {
        match sel {
            Sel::Profile { sketch, index } if profiles => match self.shapes.iter_mut().find(|(s, _)| s == sketch) {
                Some((_, of)) => of.push(*index),
                None => self.shapes.push((*sketch, vec![*index])),
            },
            Sel::SketchCurve { id, sketch } if curves => {
                let Some(sketch) = sketch.or(app.session.active_sketch) else { return };
                match self.curves.iter_mut().find(|(s, _)| *s == sketch) {
                    Some((_, cs)) => cs.push(id.clone()),
                    None => self.curves.push((sketch, vec![id.clone()])),
                }
            }
            _ => {}
        }
    }

    /// The sources for the closed shapes and the curves picked in each sketch: as many as it
    /// takes, as one source picks at most so many.
    fn sources(&self, app: &SolveApp) -> Vec<Value> {
        let model = app.session.model.state();
        let mut out = Vec::new();
        for (sketch, picked) in &self.shapes {
            let Some(ss) = model.sketch(*sketch) else { continue };
            out.extend(profile_sources(ss, picked).into_iter().map(|source| json!(source)));
        }
        for (sketch, curves) in &self.curves {
            out.extend(curves.chunks(MAX_CURVES_PER_LOOP).map(|lot| json!({"type": "curves", "sketch": sketch, "curves": lot})));
        }
        out
    }
}

/// Answers the form's Select by filter ([`SourceFilter`]): `routing.toolpath.select` with the
/// filter's numbers, and the shapes it finds put in the pick boxes that take them, in place of
/// what they held. The form says how many it took, or the engine's refusal as it is.
pub(crate) fn answer_filter(app: &mut SolveApp) {
    let Some(dialog) = app.dialog.as_ref() else { return };
    let crate::dialogs::Kind::RoutingToolpath(form) = &dialog.kind else { return };
    if !form.filter.ask {
        return;
    }
    let f = form.filter.clone();
    let mm = job_units(app).mm();
    let mut p = json!({"shapes": FILTER_SHAPES[f.shapes.min(FILTER_SHAPES.len() - 1)].0, "min_size": f.min * mm, "max_size": f.max * mm});
    if f.in_picked {
        let mut sketches: Vec<u64> = dialog.inputs.iter().flat_map(|i| &i.items).filter_map(sketch_of).collect();
        sketches.sort_unstable();
        sketches.dedup();
        p["sketches"] = json!(sketches);
    }
    let reply = app.session.execute("routing.toolpath.select", &p);
    let found: Result<Vec<Sel>, String> = reply.map_err(|e| e.to_string()).and_then(|r| {
        let sources: Vec<SourceRef> = serde_json::from_value(r["sources"].clone()).map_err(|e| e.to_string())?;
        Ok(held_picks(app, &sources))
    });
    let Some(dialog) = app.dialog.as_mut() else { return };
    let said = match found {
        Ok(found) => {
            // Each box takes what it accepts; the first that does, as a click would put it there.
            let mut taken = 0usize;
            let mut filled: Vec<usize> = Vec::new();
            for sel in &found {
                let Some(at) = dialog.inputs.iter().position(|i| i.label != LAY_ONTO && crate::dialogs::fits(i.accept, sel)) else { continue };
                let input = &mut dialog.inputs[at];
                if !filled.contains(&at) {
                    input.items.clear();
                    filled.push(at);
                }
                if input.multi || input.items.is_empty() {
                    input.items.push(sel.clone());
                    taken += 1;
                }
            }
            if taken == 0 {
                tr!("routing.2d.filter_none").to_string()
            } else {
                tr!("routing.2d.filter_took", count = taken.to_string().as_str()).to_string()
            }
        }
        Err(why) => why,
    };
    if let crate::dialogs::Kind::RoutingToolpath(form) = &mut dialog.kind {
        form.filter.ask = false;
        form.filter.said = Some(said);
    }
}

/// The sketch a pick in a source box belongs to.
fn sketch_of(sel: &Sel) -> Option<u64> {
    match sel {
        Sel::Profile { sketch, .. } => Some(*sketch),
        Sel::SketchCurve { sketch, .. } => *sketch,
        _ => None,
    }
}

/// Opens the Edit form for a toolpath — the Toolpaths folder's double-click and row menu: the
/// toolpath's kind's form on its own parameters. False when the design holds no such toolpath, or
/// it is not one the toolpath dialogs make.
///
/// Over another toolpath's form with changes it asks first; over this one's own it leaves that as
/// it is.
pub fn open_edit(app: &mut SolveApp, toolpath_id: u64) -> bool {
    if let Some(d) = &app.dialog
        && let DialogKind::RoutingToolpath(s) = &d.kind
        && s.changed(app, &d.inputs)
    {
        if s.id == Some(toolpath_id) {
            return true;
        }
        let Some(name) = crate::routing_confirm::toolpath_name(app, toolpath_id) else { return false };
        crate::routing_confirm::ask(app, crate::routing_confirm::Ask::OpenToolpath(toolpath_id), &name, tr!("routing_confirm.open").to_string());
        return true;
    }
    let Some((kind, inputs)) = edit(app, toolpath_id) else {
        return false;
    };
    app.dialog = Some(crate::dialogs::Dialog::new(kind, inputs));
    true
}

/// For tests: makes a toolpath with `params`, opens its form, draws it and presses OK with nothing
/// changed. The form shows each value as the toolpath holds it, and the toolpath is left as it was.
#[cfg(test)]
pub(crate) fn reopens_unchanged(h: &mut crate::scenario::Harness, command: &str, params: &Value) {
    let made = h.app.session.execute(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
    let id = made["toolpath"]["id"].as_u64().unwrap();
    let kind = |h: &mut crate::scenario::Harness| {
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        list["toolpaths"].as_array().unwrap().iter().find(|t| t["id"] == json!(id)).unwrap()["kind"].clone()
    };
    let before = kind(h);
    assert!(open_edit(&mut h.app, id), "{command}: its form opens");
    h.frames(3);
    let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("{command}: no form") };
    for ((r, now), held) in flat_rows(s.def).zip(&s.slots).zip(&s.held) {
        if let Some(held) = held {
            assert!(untouched(held, now, job_units(&h.app)), "{command}: drawing the form changed `{}` from {held:?} to {now:?}", r.key);
        }
    }
    let sent = s.params(&h.app).unwrap();
    let extra: Vec<&String> = sent.keys().filter(|k| flat_rows(s.def).any(|r| r.key == k.as_str() && !s.unset.contains(&r.key))).collect();
    assert!(extra.is_empty(), "{command}: untouched, yet sent: {extra:?}");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(kind(h), before, "{command}: OK with nothing changed");
}

/// The sources' pick box: many picks, the kind's own geometry.
fn inputs_for(def: &KindDef) -> Vec<SelInput> {
    let (label, accept) = match def.source {
        Source::Outlines => (OUTLINES, selection::PROFILES | selection::CURVES),
        Source::Profiles => ("ui.profiles", selection::PROFILES),
        Source::Curves => ("ui.curves", selection::CURVES),
        Source::Circles => ("ui.profiles", selection::PROFILES | selection::CURVES),
        // One body — a 3D kind cuts one model.
        Source::Body => {
            return vec![
                SelInput::new("ui.bodies", selection::BODIES, false),
                SelInput::new(BOUNDARY_SHAPES, selection::PROFILES, true).follows_control(),
            ];
        }
        Source::Blank => return Vec::new(),
        // A canvas has no view pick: the picture's drop-down is the source. The line its grooves
        // follow is picked in the view, under the direction row.
        Source::Canvas => return vec![SelInput::new(FOLLOW_LINES, selection::CURVES, true).follows_control()],
    };
    let mut inputs = vec![SelInput::new(label, accept, true)];
    if def.tabs {
        inputs.push(SelInput::new(CROSSING_LINES, selection::CURVES, true).follows_control());
    }
    // Last: the body the cut is laid onto, optional.
    if lays_onto(def) {
        inputs.push(SelInput::new(LAY_ONTO, selection::BODIES, false));
    }
    inputs
}

pub fn command_id(s: &RoutingToolpath) -> &'static str {
    s.def.command
}

pub fn title(s: &RoutingToolpath) -> &'static str {
    s.def.title
}

/// The form's rows: the name, the tool picker and the kind's sections. Labels, choices and
/// targets are translated and built once per frame, before the rows borrow the values they
/// edit, so each slot is borrowed once and the fields hold nothing that dies with the loop.
pub fn rows(app: &SolveApp, host: &mut impl ToolBody, s: &mut RoutingToolpath) {
    let def = s.def;
    let units = job_units(app);
    let decimals = app.preferences.length_decimals;
    // The feed's suffix: the job's units a minute, as the tool form's speed row has it.
    let feed_suffix = format!(" {}/min", unit_name(units));
    let options = tool_options(app, def);
    // A kept tool (the toolpath's own, which the design no longer holds) leads the picker.
    let kept_label = s.kept_tool.as_ref().map(|name| tr!("routing.2d.kept_tool", name = name.as_str()));
    let labels: Vec<&str> = kept_label.iter().map(String::as_str).chain(options.iter().map(|o| o.label.as_str())).collect();
    // The clearing picker's options, when the kind has one: "none" (the V-bit alone) leads, then
    // the design's flat end mills (or bull noses). With none in the design, only "none" shows —
    // which is a cutting choice (the V-bit alone), not a missing tool.
    let clear_opts = def.clear.then(|| second_options(app, def));
    let kept_clear_label = s.kept_clear.as_ref().map(|name| tr!("routing.2d.kept_tool", name = name.as_str()));
    let clear_labels: Vec<&str> = clear_opts
        .as_ref()
        .map(|opts| {
            std::iter::once(tr!("routing.vcarve.none"))
                .chain(kept_clear_label.iter().map(String::as_str))
                .chain(opts.iter().map(|o| o.label.as_str()))
                .collect()
        })
        .unwrap_or_default();
    // The 3D kinds' picture picker: "none" (the kind cuts its body pick, or has no source yet)
    // leads, then the design's pictures by name. A canvas has no view pick, so for Photo V-Carve
    // this drop-down is the source; for the two 3D kinds it takes precedence over the body pick.
    let canvas_opts = matches!(def.source, Source::Body | Source::Canvas).then(|| canvas_options(app));
    let section_opts = if def.command == MOULDING { section_options(app) } else { Vec::new() };
    let section_labels: Vec<&str> = std::iter::once(tr!("routing.vcarve.none")).chain(section_opts.iter().map(|(_, name)| name.as_str())).collect();
    let canvas_labels: Vec<&str> = canvas_opts
        .as_ref()
        .map(|opts| std::iter::once(tr!("routing.vcarve.none")).chain(opts.iter().map(|(_, name)| name.as_str())).collect())
        .unwrap_or_default();
    // Which rows show, and each row's choice labels and target, worked out before the loop:
    // `shown` reads the slots the loop borrows, and a field's labels and target must outlive it.
    let shown: Vec<bool> = flat_rows(def).map(|r| s.shown(app, r)).collect();
    let previews = s.previews();
    // The further tools' pickers, each on the kept ones and the design's; the last, on "none",
    // is where another is added.
    let more_opts = more_options(app, def);
    let kept_more: Vec<String> = s.kept_more.iter().map(|name| tr!("routing.2d.kept_tool", name = name.as_str())).collect();
    let more_labels: Vec<&str> = std::iter::once(tr!("routing.vcarve.none"))
        .chain(kept_more.iter().map(String::as_str))
        .chain(more_opts.iter().map(|o| o.label.as_str()))
        .collect();
    // A V-carve's further tools clear after its first.
    let shows_more = def.more.is_some() && (!def.clear || s.clear > 0) && more_labels.len() > 1;
    let more_ids: Vec<(String, String)> = (0..s.more.len()).map(|i| (format!("more_tool_{i}"), format!("dialog:routing_2d:more_tool_{i}"))).collect();
    let picks_starts = s.picks_starts();
    let even = s.even_tabs().is_some();
    let follows_shape = s.follows_shape();
    let follows_line = s.follows_line();
    let placing = s.places.mode;
    let counted = |which: Which| tr!("routing.2d.places_count", count = s.places.of(which).len().to_string().as_str());
    let (starts_count, tabs_count) = (counted(Which::Start), counted(Which::Tab));
    let (any_starts, any_tabs) = (!s.places.starts.is_empty(), !s.places.tabs.is_empty());
    let mut pressed = [false; 6];
    // The Thread Mill's series, and the sizes of the one picked, on the side the thread is cut.
    let series_names: Vec<String> = mill_series().iter().map(|(_, _, name)| name.clone()).collect();
    let size_names: Vec<String> = s.thread_sizes().iter().map(|n| n.designation.clone()).collect();
    let row_choices: Vec<Vec<&str>> = flat_rows(def)
        .map(|r| match r.input {
            Input::Choice(o) => o.iter().map(|(_, key)| tr(*key)).collect(),
            Input::Side => vec![tr!("routing.2d.side_one"), tr!("routing.2d.side_two")],
            Input::ThreadSeries => std::iter::once(tr!("routing.2d.thread_custom")).chain(series_names.iter().map(String::as_str)).collect(),
            Input::ThreadSize => size_names.iter().map(String::as_str).collect(),
            _ => Vec::new(),
        })
        .collect();
    let targets: Vec<String> = flat_rows(def).map(|r| format!("dialog:routing_2d:{}", r.key)).collect();
    // Each row's help line, as its field's id and target, worked out before the loop the same way.
    let helps: Vec<Option<(String, String)>> =
        flat_rows(def).map(|r| r.help.map(|_| (format!("routing_2d_{}_help", r.key), format!("dialog:routing_2d:{}__help", r.key)))).collect();
    let sec_of: Vec<usize> = def.sections.iter().enumerate().flat_map(|(si, sec)| sec.rows.iter().map(move |_| si)).collect();
    let mut buckets: Vec<Vec<Field>> = def.sections.iter().map(|_| Vec::new()).collect();
    for (i, (r, slot)) in flat_rows(def).zip(s.slots.iter_mut()).enumerate() {
        if !shown.get(i).copied().unwrap_or(false) {
            continue;
        }
        let (Some(choices), Some(target)) = (row_choices.get(i), targets.get(i)) else { continue };
        let label = tr(r.label);
        let held = s.held.get(i).and_then(Option::as_ref);
        let field = match (r.input, slot) {
            (Input::Length(a, b), Slot::Number(v)) => {
                Field::numeric(r.key, Numeric::BoundedLength(label, v, unit_name(units), decimals, limits(a, b, held), 0.5))
            }
            (Input::Signed(a, b), Slot::Number(v)) => {
                Field::numeric(r.key, Numeric::BoundedLength(label, v, unit_name(units), decimals, limits(a, b, held), 0.5))
            }
            (Input::Angle(a, b), Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, limits(a, b, held), 0.5, "°")),
            (Input::Seconds, Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, limits(0.0, 600.0, held), 0.5, " s")),
            (Input::Percent, Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, limits(0.0, 100.0, held), 1.0, "%")),
            (Input::Feed, Slot::Number(v)) => {
                Field::numeric(r.key, Numeric::Number(label, v, limits(0.0, 100_000.0 * units_per_mm(units), held), 10.0, &feed_suffix))
            }
            (Input::Count(a, b), Slot::Count(n)) => Field::numeric(r.key, Numeric::Unsigned(label, n, count_limits(a, b, held), 1.0, "")),
            (Input::Ratio(a, b), Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, limits(a, b, held), 0.05, "")),
            (Input::Toggle, Slot::Toggle(b)) => Field::toggle(r.key, label, b),
            (Input::Lengths, Slot::Lengths(mm, text)) => {
                let text = text.get_or_insert_with(|| lengths_text(mm, units));
                Field::text(r.key, label, text, tr!("routing.2d.pass_depths_hint"))
            }
            (Input::Choice(_), Slot::Choice(c)) => Field::choice(r.key, label, c, choices),
            (Input::Side, Slot::Choice(c)) => Field::choice(r.key, label, c, choices),
            (Input::ThreadSeries | Input::ThreadSize, Slot::Choice(c)) => Field::choice(r.key, label, c, choices),
            _ => continue,
        };
        if let Some(bucket) = sec_of.get(i).and_then(|si| buckets.get_mut(*si)) {
            // The pick boxes a control shows stand right under it.
            let field = match r.key {
                "boundary" if follows_shape => field.reveals(&[BOUNDARY_SHAPES]),
                "direction" if follows_line => field.reveals(&[FOLLOW_LINES]),
                _ => field,
            };
            bucket.push(field.target(target));
            // A row's help line stands under its field, in the same section.
            if let (Some(help), Some((id, target))) = (r.help, helps.get(i).and_then(|h| h.as_ref())) {
                bucket.push(Field::hint(id, tr(help)).target(target));
            }
        }
    }
    let [place_starts, clear_starts, place_tabs, even_tabs, cross_tabs, clear_tabs] = &mut pressed;
    let in_view = |on: bool| if on { tr!("routing.2d.places_done") } else { tr!("routing.2d.places_pick") };
    if let Some(at) = def.sections.iter().position(|sec| sec.id == START).filter(|_| picks_starts)
        && let Some(bucket) = buckets.get_mut(at)
    {
        bucket.push(Field::hint("routing_2d_starts_count", &starts_count).target("dialog:routing_2d:starts_count"));
        let buttons = vec![
            ("dialog:routing_2d:place_starts", in_view(placing == Some(Which::Start)), true, place_starts),
            ("dialog:routing_2d:clear_starts", tr!("routing.2d.places_clear"), any_starts, clear_starts),
        ];
        bucket.push(Field::control("routing_2d_start_buttons", Control::Actions { buttons }));
        if placing == Some(Which::Start) {
            bucket.push(Field::hint("routing_2d_starts_help", tr!("routing.2d.places_help")).target("dialog:routing_2d:starts_help"));
        }
    }
    if let Some(at) = def.sections.iter().position(|sec| sec.id == TABS).filter(|_| def.tabs)
        && let Some(bucket) = buckets.get_mut(at)
    {
        if any_tabs {
            bucket.push(Field::hint("routing_2d_tabs_count", &tabs_count).target("dialog:routing_2d:tabs_count"));
            if even {
                bucket.push(Field::hint("routing_2d_tabs_placed_win", tr!("routing.2d.tabs_placed_win")).target("dialog:routing_2d:tabs_placed_win"));
            }
        }
        let buttons = vec![
            ("dialog:routing_2d:place_tabs", in_view(placing == Some(Which::Tab)), true, place_tabs),
            ("dialog:routing_2d:clear_tabs", tr!("routing.2d.places_clear"), any_tabs, clear_tabs),
        ];
        bucket.push(Field::control("routing_2d_tab_buttons", Control::Actions { buttons }));
        if placing == Some(Which::Tab) {
            bucket.push(Field::hint("routing_2d_tabs_help", tr!("routing.2d.places_help")).target("dialog:routing_2d:tabs_help"));
        }
        // Three buttons in one row are wider than the card, which would grow off the window.
        if even {
            let buttons = vec![("dialog:routing_2d:even_tabs", tr!("routing.2d.tabs_from_even"), true, even_tabs)];
            bucket.push(Field::control("routing_2d_even_buttons", Control::Actions { buttons }));
        }
        let buttons = vec![("dialog:routing_2d:cross_tabs", tr!("routing.2d.tabs_at_crossings"), true, cross_tabs)];
        bucket.push(Field::control("routing_2d_cross_buttons", Control::Actions { buttons }).reveals(&[CROSSING_LINES]));
    }
    // The name leads the form, then the picker, then the sections. The picker's `&mut s.tool` and the
    // name's `&mut s.name` are taken once every read of the form is done, so no borrow overlaps.
    let mut fields = vec![Field::text("name", tr!("routing.2d.name"), &mut s.name, "").target("dialog:routing_2d:name")];
    let no_tool;
    let (mut starters, mut new_tool) = (false, false);
    if labels.is_empty() {
        no_tool = tr!("routing.2d.no_tool", kinds = tool_kind_names(def.accepts()).as_str());
        fields.push(Field::hint("routing_2d_no_tool", &no_tool).target("dialog:routing_2d:tool"));
        let mut buttons = vec![("dialog:routing_2d:new_tool", tr!("cmd.routing.tool.add"), true, &mut new_tool)];
        if crate::routing_form_tools::offers_starters(app) {
            buttons.insert(0, ("dialog:routing_2d:starters", tr!("routing_tools_panel.open_starters"), true, &mut starters));
        }
        fields.push(Field::control("routing_2d_tool_buttons", Control::Actions { buttons }));
    } else {
        fields.push(Field::choice("tool", tr!("routing.2d.tool"), &mut s.tool, &labels).target("dialog:routing_2d:tool"));
    }
    if def.clear {
        let (key, label, target) = second_tool(def);
        fields.push(Field::choice(key, tr(label), &mut s.clear, &clear_labels).target(target));
    }
    if let Some(more) = def.more.filter(|_| shows_more) {
        for (m, (id, target)) in s.more.iter_mut().zip(&more_ids) {
            fields.push(Field::choice(id, tr(more.label), m, &more_labels).target(target));
        }
    }
    if def.command == MOULDING {
        fields.push(
            Field::choice("section_sketch", tr!("routing.moulding.section"), &mut s.section, &section_labels)
                .target("dialog:routing_2d:section_sketch"),
        );
        fields.push(Field::hint("routing_2d_section_help", tr!("routing.moulding.section_help")).target("dialog:routing_2d:section_help"));
    }
    if canvas_opts.is_some() {
        fields.push(Field::choice("canvas", tr!("routing.3d.picture"), &mut s.canvas, &canvas_labels).target("dialog:routing_2d:canvas"));
    }
    if def.preview_toggle {
        // The 3D kinds compute nothing until this is on: their computes are slow, and the dialog
        // opens without previewing.
        fields.push(Field::toggle("preview", tr!("routing.3d.preview"), &mut s.preview).target("dialog:routing_2d:preview"));
    }
    // Above the sections, where it shows without scrolling.
    if let Some(warning) = app.preview.warning.as_deref().filter(|_| previews) {
        fields.push(Field::warning("routing_2d_warning", warning).target("dialog:routing_2d:warning"));
    }
    for (sec, children) in def.sections.iter().zip(buckets) {
        if !children.is_empty() {
            let (id, open) = match FOLDED.iter().find(|(id, _)| *id == sec.id) {
                Some((_, in_use)) if s.used.contains(&sec.id) => (*in_use, true),
                Some((id, _)) => (*id, false),
                None => (sec.id, true),
            };
            fields.push(Field::section(id, tr(sec.label), open, children));
        }
    }
    // Select by filter, folded and last, below the kind's own rows: the kinds that cut a sketch's
    // shapes.
    let filtered = !matches!(def.source, Source::Body | Source::Canvas | Source::Blank);
    let shape_labels: Vec<&str> = FILTER_SHAPES.iter().map(|(_, key)| tr(*key)).collect();
    let mut select = false;
    if filtered {
        let f = &mut s.filter;
        let mut children = vec![
            Field::choice("filter_shapes", tr!("routing.2d.filter_shapes"), &mut f.shapes, &shape_labels).target("dialog:routing_2d:filter_shapes"),
            Field::numeric(
                "filter_min",
                Numeric::BoundedLength(tr!("routing.2d.filter_min"), &mut f.min, unit_name(units), decimals, 0.0..=MOST, 0.5),
            )
            .target("dialog:routing_2d:filter_min"),
            Field::numeric(
                "filter_max",
                Numeric::BoundedLength(tr!("routing.2d.filter_max"), &mut f.max, unit_name(units), decimals, 0.0..=MOST, 0.5),
            )
            .with_help(tr!("routing.2d.filter_size_help"))
            .target("dialog:routing_2d:filter_max"),
            Field::toggle("filter_in_picked", tr!("routing.2d.filter_in_picked"), &mut f.in_picked).target("dialog:routing_2d:filter_in_picked"),
            Field::action("filter_select", tr!("routing.2d.filter_select"), true, &mut select).target("dialog:routing_2d:filter_select"),
        ];
        if let Some(said) = &f.said {
            children.push(Field::hint("filter_said", said).target("dialog:routing_2d:filter_said"));
        }
        fields.push(Field::section("source_filter", tr!("routing.2d.filter"), false, children));
    }
    host.show(fields);
    if select {
        s.filter.ask = true;
        host.request_repaint();
    }
    // A thread picked fills the pitch and diameter, shown at once; one edited is Custom again.
    if s.sync_thread() {
        host.request_repaint();
    }
    // One "none" is kept at the end: a tool chosen there adds the next picker, and one set back
    // to "none" goes.
    let pickers = more_pickers(&s.more);
    if shows_more && pickers != s.more {
        s.more = pickers;
        host.request_repaint();
    }
    let [place_starts, clear_starts, place_tabs, even_tabs, cross_tabs, clear_tabs] = pressed;
    if place_starts {
        s.places.toggle(Which::Start);
    }
    if place_tabs {
        s.places.toggle(Which::Tab);
    }
    if clear_starts {
        s.places.clear(Which::Start);
    }
    if clear_tabs {
        s.places.clear(Which::Tab);
    }
    if even_tabs {
        s.places.ask = Some(Ask::Even);
    }
    if cross_tabs {
        s.places.ask = Some(Ask::Crossing);
    }
    if starters {
        s.tool_ask = Some(crate::routing_form_tools::Ask::Starters);
    }
    if new_tool {
        s.tool_ask = Some(crate::routing_form_tools::Ask::New);
    }
    // Leaving the picked starts leaves placing them.
    if s.places.mode == Some(Which::Start) && !s.picks_starts() {
        s.places.mode = None;
    }
}

/// The commands OK runs, and the live preview runs on a scratch copy: the kind's command, and
/// `paths` for the same toolpath — its id when editing, and the id the create will take (the
/// design's next one, which the scratch copy gives it) when making a new one. The result lands in
/// the session's shared cache, which [`crate::routing_overlay`] reads back to draw the preview.
/// Missing tool or sources are left out, not made up: the engine refuses the create with its own
/// reason, and OK stays enabled.
pub fn commands(app: &SolveApp, s: &RoutingToolpath, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let mut p = s.params(app)?;
    let picks = &cut_picks(s, inputs);
    // An edit whose picks are still the toolpath's own sends none: the toolpath keeps them as
    // they are held (a whole-sketch source stays one).
    let kept = s.id.is_some() && *picks == s.held_picks && s.canvas == s.held_canvas;
    let sources = if kept { Vec::new() } else { sources_json(app, s, picks) };
    if !sources.is_empty() {
        p.insert("sources".into(), Value::Array(sources));
    }
    // The toolpath the create makes takes the design's next id on the scratch copy; `paths` runs
    // after the kind command, so the id is already its toolpath's.
    let key = s.id.unwrap_or(app.session.doc.next_id);
    Ok(vec![(s.def.command.to_string(), Value::Object(p)), (PATHS.to_string(), json!({"toolpath": key}))])
}

/// The step OK adds after [`commands`]: the toolpath's moves, which `paths` has just kept, written
/// into the design as computed (`routing.toolpath.regenerate` for that toolpath, in place). It
/// computes nothing more, so it costs OK nothing. None when the commands name no toolpath.
pub(crate) fn adopt_command(cmds: &[(String, Value)]) -> Option<(String, Value)> {
    let (_, paths) = cmds.iter().find(|(c, _)| c == PATHS)?;
    let toolpath = paths.get("toolpath")?.clone();
    Some(("routing.toolpath.regenerate".to_string(), json!({ "toolpath": toolpath, "wait": true })))
}

/// What the toolpath's sources are made of: the first pick box, then the second's open lines, or
/// its shapes while the boundary is one.
fn cut_picks(s: &RoutingToolpath, inputs: &[SelInput]) -> Vec<Sel> {
    // A Photo V-carve's one pick box is the line its grooves follow, while they do.
    if s.def.source == Source::Canvas {
        return if s.follows_line() { selection::items(inputs, 0).to_vec() } else { Vec::new() };
    }
    let beside = s.def.source == Source::Body && s.follows_shape();
    let onto = inputs.iter().find(|i| i.label == LAY_ONTO).map_or(&[][..], |i| i.items.as_slice());
    selection::items(inputs, 0).iter().chain(if beside { selection::items(inputs, 1) } else { &[] }).chain(onto).cloned().collect()
}

/// The sources the form's picks make now.
pub(crate) fn sources_now(app: &SolveApp, s: &RoutingToolpath, inputs: &[SelInput]) -> Vec<Value> {
    sources_json(app, s, &cut_picks(s, inputs))
}

/// The picks as the command's `sources`: profile picks become the curve ids bounding each one's
/// outer loop, curve picks their curve ids, grouped per sketch the way `SourceRef` holds them. A
/// pick the design can no longer resolve is left out; the engine's own `check_found` refuses a
/// source that is lost. A 3D kind's source is one body or one canvas: the picture's drop-down
/// takes precedence over the body pick (a canvas source is the picture as a relief), and a body
/// pick becomes `{"type": "body", "name": …}`.
fn sources_json(app: &SolveApp, s: &RoutingToolpath, picks: &[Sel]) -> Vec<Value> {
    let def = s.def;
    let mut out = Vec::new();
    if matches!(def.source, Source::Body | Source::Canvas) {
        if let Some((id, _)) = crate::dialogs_routing_3d::canvas_options(app).get(s.canvas.wrapping_sub(1)) {
            // The id as the command takes it: a number a plain number, a random id's characters
            // a string — the two spellings `SourceRef`'s canvas source holds.
            let canvas = match id {
                CanvasId::Numbered(number) => json!(number),
                CanvasId::Text(text) => json!(text),
            };
            out.push(json!({"type": "canvas", "canvas": canvas}));
        } else if def.source == Source::Body {
            for sel in picks {
                if let Sel::Body { name } = sel {
                    out.push(json!({"type": "body", "name": name}));
                }
            }
        }
        // With no model picked the shapes alone are no source: the engine asks for the model.
        if out.is_empty() {
            return out;
        }
    }
    let profiles = matches!(def.source, Source::Outlines | Source::Profiles | Source::Circles | Source::Body);
    let curves = matches!(def.source, Source::Outlines | Source::Curves | Source::Circles | Source::Canvas);
    let mut sketch_picks = SketchPicks::default();
    // The body the cut is laid onto, after the sketch sources.
    let mut onto: Option<Value> = None;
    for sel in picks {
        match sel {
            Sel::Body { name } if lays_onto(def) && !matches!(def.source, Source::Body | Source::Canvas) => {
                onto = Some(json!({"type": "body", "name": name}));
            }
            _ => sketch_picks.add(app, sel, profiles, curves),
        }
    }
    out.extend(sketch_picks.sources(app));
    out.extend(onto);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{Harness, handle_at, rect_of};

    fn form(h: &Harness) -> RoutingToolpath {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(DialogKind::RoutingToolpath(s)) => s.clone(),
            _ => panic!("no toolpath form: {:?}", h.app.status),
        }
    }

    /// Waits for the open form's preview to be worked out: it runs off the window thread, so a
    /// busy machine may not have it after a settle.
    fn previewed(h: &mut Harness) {
        h.settle();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while std::time::Instant::now() < deadline {
            if !h.app.preview.busy && (h.app.preview.active || h.app.preview.error.is_some()) {
                break;
            }
            h.frames(2);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!h.app.preview.busy, "the preview is worked out in time");
        h.frames(2);
    }

    /// A job with tools of each kind and a sketch holding one rectangle at (10, 10) to (50, 20),
    /// and the sketch's id.
    fn routed() -> (Harness, u64) {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Bit", "kind": "end_mill", "diameter": 6.35})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "V", "kind": "v_bit", "diameter": 6.35, "angle_deg": 60.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Drill", "kind": "drill", "diameter": 3.175})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "TM", "kind": "thread_mill", "diameter": 6.35})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Ball", "kind": "ball_nose", "diameter": 6.35})).unwrap();
        h.app
            .session
            .execute("routing.tool.add", &json!({"name": "KH", "kind": "keyhole", "diameter": 9.525, "neck_diameter": 4.7625, "flute_length": 3.175}))
            .unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Knife", "kind": "drag_knife", "diameter": 6.35, "blade_offset": 0.25})).unwrap();
        h.app
            .session
            .execute("routing.tool.add", &json!({"name": "Laser", "kind": "laser", "diameter": 0.1, "feed": 600.0, "power_pct": 100.0, "passes": 1}))
            .unwrap();
        let sketch = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Part"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.rectangle.two_point", &json!({"p0": [10, 10], "p1": [50, 20]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        (h, sketch)
    }

    /// Select by filter puts the shapes `routing.toolpath.select` finds in the
    /// pick box, by kind, by size and in the sketches picked; a kind the box does not take leaves
    /// it as it was and says so.
    #[test]
    fn select_by_filter_fills_the_pick_box() {
        let (mut h, part) = routed();
        let small = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Small"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.rectangle.two_point", &json!({"p0": [60, 30], "p1": [65, 35]})).unwrap();
        h.app.session.execute("sketch.line", &json!({"points": [[70, 10], [90, 10]]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        h.app.start(POCKET);
        h.frames(3);
        let select = |h: &mut Harness, filter: SourceFilter| {
            if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
                s.filter = SourceFilter { ask: true, ..filter };
            }
            h.frames(3);
            let d = h.app.dialog.as_ref().unwrap();
            let DialogKind::RoutingToolpath(s) = &d.kind else { panic!("the form") };
            assert!(!s.filter.ask, "answered");
            (d.inputs[0].items.clone(), s.filter.said.clone().unwrap_or_default())
        };
        let big = Sel::Profile { sketch: part, index: 0 };
        let little = Sel::Profile { sketch: small, index: 0 };
        // Closed, at least 20 mm: the 40 mm part, not the 5 mm square.
        let (items, said) = select(&mut h, SourceFilter { shapes: 0, min: 20.0, ..SourceFilter::default() });
        assert_eq!(items, vec![big.clone()], "{said}");
        assert!(said.contains('1'), "{said}");
        // Any size: both. At most 10 mm: the square alone.
        let (items, _) = select(&mut h, SourceFilter::default());
        assert_eq!(items.len(), 2, "{items:?}");
        assert!(items.contains(&big) && items.contains(&little));
        let (items, _) = select(&mut h, SourceFilter { max: 10.0, ..SourceFilter::default() });
        assert_eq!(items, vec![little.clone()]);
        // Only in the sketches picked: the square's sketch, so the part stays out.
        let (items, _) = select(&mut h, SourceFilter { in_picked: true, ..SourceFilter::default() });
        assert_eq!(items, vec![little.clone()], "in the Small sketch only");
        // Open curves: a pocket's box takes none, and keeps what it had.
        let (items, said) = select(&mut h, SourceFilter { shapes: 1, ..SourceFilter::default() });
        assert_eq!(items, vec![little]);
        assert_eq!(said, solidcraft_ui_text::tr_by_id("routing.2d.filter_none"));
        // A size the engine refuses is said as it words it.
        let (_, said) = select(&mut h, SourceFilter { min: -1.0, ..SourceFilter::default() });
        assert!(said.contains("min_size"), "{said}");
    }

    /// A design tool's name that suits the kind, the first of the design's the engine accepts.
    fn tool_for(def: &KindDef) -> &'static str {
        let accepts = def.accepts();
        for name in ["Bit", "V", "Drill", "TM", "Laser", "KH", "Ball", "Knife"] {
            let kind = match name {
                "Bit" => ToolKind::EndMill,
                "V" => ToolKind::VBit,
                "Drill" => ToolKind::Drill,
                "Laser" => ToolKind::Laser,
                "Ball" => ToolKind::BallNose,
                "KH" => ToolKind::Keyhole,
                "Knife" => ToolKind::DragKnife,
                _ => ToolKind::ThreadMill,
            };
            if accepts.contains(&kind) {
                return name;
            }
        }
        "Bit"
    }

    fn set(h: &mut Harness, key: &str, slot: Slot) {
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind)
            && let Some(i) = flat_rows(s.def).position(|r| r.key == key)
            && let Some(at) = s.slots.get_mut(i)
        {
            *at = slot;
        }
    }

    /// Every kind opens from the ribbon on the engine's own defaults: the values OK would send
    /// are the ones the engine holds for a toolpath made with the required fields only.
    #[test]
    fn every_kind_opens_on_the_engines_defaults() {
        for def in KINDS {
            let (mut h, sketch) = routed();
            let tool = tool_for(def);
            // A kind that cuts the job's blank picks nothing, and refuses sources.
            let mut params = match def.source {
                Source::Blank => json!({"tool": tool}),
                _ => json!({"tool": tool, "sources": [{"type": "profiles", "sketch": sketch, "loops": []}]}),
            };
            // A moulding needs its section: any sketch will do to make one.
            if def.command == MOULDING {
                params["section_sketch"] = json!(sketch);
            }
            let made = h.app.session.execute(def.command, &params).unwrap_or_else(|e| panic!("{}: {e}", def.command));
            // A straight inlay holds its pocket's rows nested, as its form reads them.
            let held = flatten_held(made["toolpath"]["kind"].clone());
            // As the ribbon opens it: a kind made for the job's machine or blank takes their sizes.
            let Some((DialogKind::RoutingToolpath(form), _)) = start(&h.app, def.command) else { panic!("{}", def.command) };
            let opened = form.params(&h.app).unwrap();
            for (key, value) in &opened {
                // The toolpath's own, not its kind's: held as none, shown as one by one.
                if key == "copies" {
                    assert_eq!((&made["toolpath"][key], value), (&Value::Null, &json!({"columns": 1, "rows": 1})), "{}", def.command);
                    continue;
                }
                if matches!(key.as_str(), "tool" | "name" | "id" | "type" | "material_side" | "section_sketch") {
                    continue;
                }
                let engine = held.get(key).cloned().unwrap_or(Value::Null);
                assert_eq!(&engine, value, "{}: {key} opens as {value}, the engine holds {engine}", def.command);
            }
        }
    }

    /// The form the ribbon opens shows the fields the kind has, on the engine's defaults, and OK
    /// writes the toolpath the form shows in one undo step.
    #[test]
    fn the_profile_form_writes_the_toolpath_it_shows() {
        let (mut h, sketch) = routed();
        h.app.start(PROFILE);
        h.frames(3);
        assert_eq!(form(&h).value_of("depth"), Some(json!(6.0)), "the engine's default depth");
        assert!(handle_at("dialog:routing_2d:depth").is_some(), "the fields are drawn");
        assert!(handle_at("dialog:routing_2d:tabs").is_some());
        set(&mut h, "depth", Slot::Number(3.0));
        set(&mut h, "side", Slot::Choice(1));
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.name = " Outline ".into();
            s.tool = 0;
        }
        h.frames(2);
        // The pick: the rectangle's profile.
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Profile { sketch, index: 0 });
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        assert_eq!((tp["name"].as_str(), tp["kind"]["depth"].as_f64(), tp["kind"]["side"].as_str()), (Some("Outline"), Some(3.0), Some("inside")));
        // What the form previewed is drawn on, up to date, with nothing more to press.
        let id = tp["id"].as_u64().unwrap();
        let drawn = crate::routing_overlay::drawn_for(&h.app, &std::collections::HashSet::new());
        assert!(drawn.iter().any(|d| d.id == id && d.up_to_date && !d.lines.is_empty()), "the toolpath is drawn: {drawn:?}");
        assert!(h.app.session.routing_paths.running().is_none(), "nothing was left to compute");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        h.app.session.execute("edit.undo", &json!({})).unwrap();
        assert!(
            h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"].as_array().unwrap().is_empty(),
            "one undo step takes the toolpath away"
        );
    }

    /// The Laser Profile form writes the bridges and pass order it shows: the laser toolpath the
    /// design holds is the one the form said, the power and the passes staying the tool's.
    #[test]
    fn the_laser_form_writes_the_toolpath_it_shows() {
        let (mut h, sketch) = routed();
        h.app.start(LASER_PROFILE);
        h.frames(3);
        assert_eq!(form(&h).value_of("side"), Some(json!("outside")), "the engine's default side");
        assert_eq!(form(&h).value_of("order"), Some(json!("each_pass")), "the engine's default pass order");
        assert_eq!(form(&h).value_of("bridges"), Some(json!(0)), "no bridges by default");
        assert!(handle_at("dialog:routing_2d:bridges").is_some(), "the fields are drawn");
        assert!(handle_at("dialog:routing_2d:order").is_some());
        set(&mut h, "bridges", Slot::Count(4));
        set(&mut h, "order", Slot::Choice(1));
        set(&mut h, "bridge_length", Slot::Number(0.8));
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.name = " Cover ".into();
            s.tool = 0;
        }
        h.frames(2);
        // The pick: the rectangle's profile.
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Profile { sketch, index: 0 });
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        assert_eq!(
            (
                tp["name"].as_str(),
                tp["kind"]["bridges"].as_u64(),
                tp["kind"]["order"].as_str(),
                tp["kind"]["bridge_length"].as_f64(),
                tp["kind"]["bridge_avoid_corners"].as_bool(),
            ),
            (Some("Cover"), Some(4), Some("each_shape"), Some(0.8), Some(true)),
            "the form's bridges and order are what the design holds"
        );
    }

    /// A laser toolpath's Edit opens the laser form filled in from the toolpath: the bridges, order
    /// and length it holds are the form's, and the picker opens on the tool it cut with.
    #[test]
    fn a_laser_toolpaths_edit_opens_filled_from_it() {
        let (mut h, sketch) = routed();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h
            .app
            .session
            .execute(LASER_PROFILE, &json!({"tool": "Laser", "sources": sources, "bridges": 3, "order": "each_shape", "bridge_length": 1.2}))
            .unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        let Some((kind, _inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        let s = match &kind {
            DialogKind::RoutingToolpath(s) => s.clone(),
            _ => panic!("the toolpath opens on its own kind"),
        };
        assert_eq!((s.id, s.name.as_str()), (Some(id), "Laser Profile 1"));
        assert_eq!(
            (s.value_of("bridges"), s.value_of("order"), s.value_of("bridge_length")),
            (Some(json!(3)), Some(json!("each_shape")), Some(json!(1.2))),
            "the form opens on the toolpath's held values"
        );
        assert_eq!(s.tool, 0, "the picker opens on the tool it cut with");
    }

    /// The Speed row reads and writes in the job's units, as the tool form's feed row does: an
    /// inch job opens on in/min, and what OK sends is still the mm/min the design holds.
    #[test]
    fn the_laser_speed_row_follows_the_jobs_units() {
        let (mut h, sketch) = routed();
        h.app.session.execute("routing.job_setup", &json!({"units": "in"})).unwrap();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h.app.session.execute(LASER_PROFILE, &json!({"tool": "Laser", "sources": sources, "feed": 600.0})).unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        let Some((kind, _inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        let mut s = match kind {
            DialogKind::RoutingToolpath(s) => s,
            _ => panic!("the toolpath opens on its own kind"),
        };
        let read = s.value_of("feed").as_ref().and_then(Value::as_f64).unwrap();
        assert!((read - 600.0 / 25.4).abs() < 1e-9, "the form opens on the feed in the job's units: {read}");
        s.set_slot("feed", Slot::Number(30.0));
        let sent = s.params(&h.app).unwrap();
        let fed = sent["feed"].as_f64().unwrap();
        assert!((fed - 30.0 * 25.4).abs() < 1e-9, "30 in/min goes as the mm/min the design holds: {fed}");
    }

    /// An edit reopens the form filled in from the toolpath, and OK changes only what the form
    /// changed: the toolpath's order, enabled state and side are kept.
    #[test]
    fn an_edit_reopens_filled_and_keeps_what_it_does_not_show() {
        let (mut h, sketch) = routed();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "job_type": "double_sided"})).unwrap();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h.app.session.execute(PROFILE, &json!({"tool": "Bit", "sources": sources, "depth": 4.0, "material_side": 2})).unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        // Turn it off and put it second: an edit keeps both.
        h.app.session.execute("routing.toolpath.enable", &json!({"toolpath": id, "enabled": false})).unwrap();
        let Some((kind, inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        let s = match &kind {
            DialogKind::RoutingToolpath(s) => s.clone(),
            _ => panic!("the toolpath opens on its own kind"),
        };
        assert_eq!((s.id, s.name.as_str(), s.value_of("depth")), (Some(id), "Profile 1", Some(json!(4.0))), "the form opens on the toolpath");
        assert_eq!(s.value_of("material_side"), Some(json!(2)), "the side it holds");
        assert_eq!(s.tool, 0, "the picker opens on the tool it cut with");
        // The form opens in the app, as the folder's Edit does, and only the depth changes.
        h.app.dialog = Some(crate::dialogs::Dialog::new(kind, inputs));
        h.frames(2);
        set(&mut h, "depth", Slot::Number(7.5));
        h.frames(2);
        // The pick box opens on the toolpath's own source (the whole sketch: its one profile).
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Profile { sketch, index: 0 }], "the form shows what it cuts");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        assert_eq!(
            (tp["id"].as_u64(), tp["kind"]["depth"].as_f64(), tp["enabled"].as_bool(), tp["material_side"].as_u64()),
            (Some(id), Some(7.5), Some(false), Some(2)),
            "the edit keeps what the form does not show"
        );
        // The changed toolpath is up to date on OK, and one Undo takes the change back.
        let statuses = crate::routing_overlay::statuses(&h.app);
        assert!(statuses.iter().any(|s| s.id == id && !s.missing), "{statuses:?}");
        let state = h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"][0]["state"].clone();
        assert_eq!(state, json!("up_to_date"));
        h.app.session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"][0]["kind"]["depth"].as_f64(), Some(4.0));
    }

    /// An edit of a toolpath whose tool the design no longer holds (deleted in the Tool Library;
    /// the toolpath keeps its copy) keeps that tool. The picker leads with it, chosen, and OK sends
    /// no `tool`: the toolpath cuts on with its own Ø6.35 end mill, never the first of the design's
    /// tools (the Ø12 one). Picking a design tool swaps it, by choice.
    #[test]
    fn an_edit_keeps_a_tool_the_design_no_longer_holds() {
        let (mut h, sketch) = routed();
        h.app.session.execute("routing.tool.add", &json!({"name": "Wide", "kind": "end_mill", "diameter": 12.0})).unwrap();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h.app.session.execute(PROFILE, &json!({"tool": "Bit", "sources": sources, "depth": 4.0})).unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        h.app.session.execute("routing.tool.delete", &json!({"tool": "Bit"})).unwrap();
        let Some((kind, inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        let s = match &kind {
            DialogKind::RoutingToolpath(s) => s.clone(),
            _ => panic!("the toolpath opens on its own kind"),
        };
        assert_eq!((s.kept_tool.as_deref(), s.tool), (Some("Bit"), 0), "the picker leads with the toolpath's own tool, chosen");
        assert!(s.params(&h.app).unwrap().get("tool").is_none(), "kept: no tool is sent");
        h.app.dialog = Some(crate::dialogs::Dialog::new(kind, inputs));
        h.frames(2);
        assert!(handle_at("dialog:routing_2d:tool").is_some(), "the picker shows, with the kept tool");
        set(&mut h, "depth", Slot::Number(5.0));
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        assert_eq!((tp["kind"]["depth"].as_f64(), tp["kind"]["tool"]["diameter"].as_f64()), (Some(5.0), Some(6.35)), "{tp}");
        let Some((DialogKind::RoutingToolpath(mut s), _)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        s.tool = 2;
        let wide = h.app.session.doc.routing.as_ref().unwrap().tools.find("Wide", "").unwrap().id.clone();
        assert_eq!(s.params(&h.app).unwrap().get("tool"), Some(&json!(wide)), "the design's tool by its id, when picked");
    }

    /// An edit's pick box opens on the toolpath's own sources, and OK with them untouched sends no
    /// `sources`: a whole-sketch source stays one. A changed pick sends the picks.
    #[test]
    fn an_edit_shows_its_sources_and_keeps_them_untouched() {
        let (mut h, sketch) = routed();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h.app.session.execute(PROFILE, &json!({"tool": "Bit", "sources": sources, "depth": 4.0})).unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        let Some((DialogKind::RoutingToolpath(s), inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        let held = inputs[0].items.clone();
        assert_eq!(held, [Sel::Profile { sketch, index: 0 }]);
        let cmds = commands(&h.app, &s, &inputs).unwrap();
        assert!(cmds[0].1.get("sources").is_none(), "untouched: the held sources are kept: {:?}", cmds[0].1);
        let cmds = commands(&h.app, &s, &[]).unwrap();
        assert!(cmds[0].1.get("sources").is_none(), "nothing picked sends nothing either: {:?}", cmds[0].1);
        let made = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Other"})).unwrap();
        let second = made["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.rectangle.two_point", &json!({"p0": [60, 10], "p1": [80, 20]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        let mut inputs = inputs;
        inputs[0].items = vec![Sel::Profile { sketch: second, index: 0 }];
        let cmds = commands(&h.app, &s, &inputs).unwrap();
        assert_eq!(cmds[0].1["sources"][0]["sketch"], json!(second), "a changed pick sends the picks");
    }

    /// A new toolpath's form offers Apply, then Done: each Apply makes a toolpath in one undo step
    /// and leaves the form open with its settings, its picks and name cleared. With nothing picked
    /// Apply and Done are off, Cancel keeps what was applied, and editing a toolpath keeps OK.
    /// Rounding cuts the job's material, picking nothing: its Apply is on from the start.
    #[test]
    fn apply_makes_a_toolpath_and_keeps_the_form_for_the_next() {
        let (mut h, sketch) = routed();
        h.app.start(PROFILE);
        h.frames(3);
        assert!(h.widget("Done").is_some() && h.widget("OK").is_none(), "a new toolpath's form ends with Done");
        set(&mut h, "depth", Slot::Number(3.0));
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.name = "First".into();
        }
        let count = |h: &mut Harness| h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"].as_array().map_or(0, Vec::len);
        for made in 1..=2 {
            h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Profile { sketch, index: 0 });
            h.frames(2);
            h.step(&json!({"click": {"handle": "dialog:apply"}})).unwrap();
            h.settle();
            let error = h.app.dialog.as_ref().expect("Apply keeps the form open").error.clone();
            assert_eq!(count(&mut h), made, "{error:?}");
            assert!(h.app.dialog.as_ref().is_some_and(|d| d.inputs[0].items.is_empty()), "the next toolpath starts with nothing picked");
            assert_eq!(form(&h).value_of("depth"), Some(json!(3.0)), "the settings stay");
            assert!(form(&h).name.is_empty(), "the name went to the toolpath just made");
        }
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        assert_eq!(list["toolpaths"][0]["name"], json!("First"));
        assert_ne!(list["toolpaths"][1]["name"], json!("First"), "the second gets a name of its own");
        // Nothing picked: Apply and Done are off, and a click on Apply makes nothing and says nothing.
        h.frames(2);
        assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(0.0), "Done is off with nothing picked");
        assert_eq!(crate::scenario::count_of("dialog:apply:enabled"), Some(0.0), "and so is Apply");
        let _ = h.step(&json!({"click": {"handle": "dialog:apply"}}));
        h.settle();
        assert_eq!(count(&mut h), 2, "nothing picked makes nothing");
        assert_eq!(h.app.dialog.as_ref().and_then(|d| d.error.clone()), None, "and asks for nothing");
        // Enter runs OK even while it is off: the engine refuses, and the form shows its refusal
        // in the user's words, not the command's.
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!(count(&mut h), 2, "Enter with nothing picked makes nothing");
        let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone()).unwrap_or_default();
        assert_eq!(crate::dialogs::shown_error(&refused), tr!("routing.2d.pick_sources"), "{refused}");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none());
        assert_eq!(count(&mut h), 2, "closing keeps what was applied");
        h.app.session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(count(&mut h), 1, "each Apply is one undo step");
        let id = h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"][0]["id"].as_u64().unwrap();
        assert!(open_edit(&mut h.app, id));
        h.frames(3);
        assert!(h.widget("OK").is_some() && h.widget("Done").is_none(), "editing a toolpath keeps OK");
        crate::dialogs::cancel(&mut h.app);
        h.app.start(ROUNDING);
        h.frames(3);
        assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(1.0), "Rounding picks nothing: Done is on");
        assert_eq!(crate::scenario::count_of("dialog:apply:enabled"), Some(1.0), "and so is Apply");
    }

    /// A Profile's passes: the count, the last pass and the depths show only for their own choice,
    /// and the depths are typed in the job's units, fractions too, and sent in mm. Text that is not
    /// lengths is refused by name.
    #[test]
    fn the_pass_depths_are_typed_in_the_jobs_units() {
        let (mut h, sketch) = routed();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "units": "in"})).unwrap();
        h.app.start(PROFILE);
        h.frames(3);
        assert!(handle_at("dialog:routing_2d:passes").is_some(), "the choice is drawn");
        assert!(handle_at("dialog:routing_2d:pass_depths").is_none(), "by the tool, no depths are asked for");
        set(&mut h, "passes", Slot::Choice(3));
        h.frames(2);
        assert!(handle_at("dialog:routing_2d:pass_depths").is_some(), "each pass's depth is asked for");
        assert!(handle_at("dialog:routing_2d:pass_count").is_none());
        set(&mut h, "pass_depths", Slot::Lengths(Vec::new(), Some("1/16; 1/8, 0.2".into())));
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Profile { sketch, index: 0 });
        let params = form(&h).params(&h.app).unwrap();
        let sent: Vec<f64> = params["pass_depths"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let want = [1.5875, 3.175, 5.08];
        assert!(sent.len() == 3 && sent.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{sent:?}");
        assert_eq!(params["passes"], json!("each"));
        set(&mut h, "pass_depths", Slot::Lengths(Vec::new(), Some("2; deep".into())));
        let e = form(&h).params(&h.app).unwrap_err();
        assert!(e.contains(tr!("routing.2d.pass_depths")), "{e}");
        // Held depths show in the job's units when the form opens on them.
        set(&mut h, "pass_depths", Slot::Lengths(vec![2.54, 6.35], None));
        h.frames(2);
        assert!(
            matches!(form(&h).slot_at("pass_depths"), Some(Slot::Lengths(_, Some(t))) if t == "0.1; 0.25"),
            "{:?}",
            form(&h).slot_at("pass_depths")
        );
    }

    /// An inch job shows the lengths in inches (6 mm as 0.2362 in, the kit's fourth digit for
    /// inches), and typing a fraction into a length field sends millimetres.
    #[test]
    fn an_inch_job_shows_inches_and_takes_fractions() {
        let (mut h, _sketch) = routed();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "units": "in"})).unwrap();
        h.app.start(PROFILE);
        h.frames(3);
        assert!(!h.widgets("0.2362 in").is_empty(), "6 mm shows as 0.2362 in, in the job's units");
        // The form's own operation check finishes a few frames after it opens and its line moves
        // the rows: wait for the field to stop moving before aiming a click at it.
        let mut last = None;
        let mut still = 0;
        for _ in 0..60 {
            h.frames(1);
            let at = crate::scenario::rect_of("dialog:length:Depth");
            still = if at == last && at.is_some() { still + 1 } else { 0 };
            last = at;
            if still >= 2 {
                break;
            }
        }
        // The kit publishes the length field's own input under its label; the row's handle covers
        // the label too, whose centre is not the input. Queued input is taken one pointer event a
        // frame, so a click needs a few frames before the field holds the keyboard.
        h.step(&json!({"click": {"handle": "dialog:length:Depth"}})).unwrap();
        h.frames(4);
        assert!(h.ctx.memory(|m| m.focused()).is_some(), "the click puts the keyboard in the field");
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "1/4"})).unwrap();
        // Tab leaves the field, which takes what was typed (Enter would be the dialog's OK).
        h.step(&json!({"key": "Tab"})).unwrap();
        h.frames(2);
        assert_eq!(form(&h).value_of("depth"), Some(json!(6.35)), "typing 1/4 sends 6.35 mm");
    }

    /// The name is the first field of every toolpath's form, and a pocket's cut direction is
    /// written as chosen.
    #[test]
    fn the_name_comes_first_and_a_pocket_has_a_direction() {
        for def in KINDS {
            let (mut h, _) = routed();
            h.app.start(def.command);
            h.frames(3);
            let top = |key: &str| rect_of(&format!("dialog:routing_2d:{key}")).unwrap_or_else(|| panic!("{}: {key}", def.command)).top();
            assert!(top("name") < top("tool"), "{}", def.command);
        }
        let (mut h, sketch) = routed();
        h.app.start(POCKET);
        h.frames(3);
        assert!(handle_at("dialog:routing_2d:direction").is_some(), "the field is drawn");
        let mut s = form(&h);
        assert_eq!(s.value_of("direction"), Some(json!("climb")));
        let at = flat_rows(s.def).position(|r| r.key == "direction").unwrap();
        s.slots[at] = Slot::Choice(1);
        let mut p = s.params(&h.app).unwrap();
        p.insert("sources".into(), json!([{"type": "profiles", "sketch": sketch, "loops": []}]));
        let made = h.app.session.execute(POCKET, &Value::Object(p)).unwrap();
        assert_eq!(made["toolpath"]["kind"]["direction"], "conventional");
    }

    /// A straight inlay's form has the fit's rows and a pocket's without the allowance; OK makes
    /// it, and its form opens again on every value it holds, its pocket's nested ones too.
    #[test]
    fn a_straight_inlay_form_makes_the_inlay_and_opens_on_it() {
        let (mut h, sketch) = routed();
        h.app.start(STRAIGHT_INLAY);
        h.frames(3);
        let s = form(&h);
        assert_eq!(
            (s.value_of("plug_height"), s.value_of("clearance"), s.value_of("part")),
            (Some(json!(4.0)), Some(json!(0.1)), Some(json!("both")))
        );
        assert!(
            handle_at("dialog:routing_2d:plug_height").is_some() && handle_at("dialog:routing_2d:clearance").is_some(),
            "the fit's rows are drawn"
        );
        assert!(flat_rows(s.def).all(|r| r.key != "allowance"), "no allowance: it would spoil the fit");
        h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Profile { sketch, index: 0 });
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let kind = h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"][0]["kind"].clone();
        assert_eq!((kind["type"].clone(), kind["pocket"]["depth"].clone()), (json!("straight_inlay"), json!(3.0)), "{kind}");
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let params = json!({"tool": "Bit", "sources": sources, "name": "Star", "part": "male", "depth": 2.5, "start_depth": 0.5,
            "plug_height": 5.0, "clearance": 0.2, "margin": 12.0, "style": "raster", "raster_angle_deg": 30.0, "final_pass": 0.3});
        crate::dialogs_routing_2d::reopens_unchanged(&mut h, STRAIGHT_INLAY, &params);
    }

    /// A texture's form has its own rows, offers only round-nosed bits, and opens again on every
    /// value its toolpath holds.
    #[test]
    fn a_texture_form_makes_scoops_and_opens_on_them() {
        let (mut h, part) = routed();
        h.app.start(TEXTURE);
        h.frames(3);
        let s = form(&h);
        assert_eq!((s.value_of("length"), s.value_of("spread"), s.value_of("seed")), (Some(json!(25.0)), Some(json!(0.3)), Some(json!(1))));
        assert!(handle_at("dialog:routing_2d:spacing").is_some() && handle_at("dialog:routing_2d:angle_deg").is_some());
        let offered: Vec<String> = tool_options(&h.app, s.def).into_iter().map(|t| t.name).collect();
        assert_eq!(offered, ["Ball"], "only the round-nosed bit");
        let sources = json!([{"type": "profiles", "sketch": part, "loops": []}]);
        let params = json!({"tool": "Ball", "sources": sources, "name": "Panel", "depth": 1.2, "length": 20.0, "spacing": 5.0, "spread": 0.5,
            "angle_deg": 30.0, "seed": 7, "start_depth": 0.5});
        crate::dialogs_routing_2d::reopens_unchanged(&mut h, TEXTURE, &params);
    }

    /// A sketch carving's form has its own rows, shows the hatching's only with hatching on, offers
    /// only the V-bit, and opens again on every value its toolpath holds.
    #[test]
    fn a_sketch_carving_form_strokes_curves_and_opens_on_them() {
        let (mut h, part) = routed();
        h.app.start(SKETCH_CARVE);
        h.frames(3);
        let s = form(&h);
        assert_eq!((s.value_of("length"), s.value_of("layers"), s.value_of("hatch")), (Some(json!(12.0)), Some(json!(2)), Some(json!("none"))));
        assert!(handle_at("dialog:routing_2d:wander").is_some() && handle_at("dialog:routing_2d:hatch_spacing").is_none());
        let offered: Vec<String> = tool_options(&h.app, s.def).into_iter().map(|t| t.name).collect();
        assert_eq!(offered, ["V"], "only the V-bit");
        let sources = json!([{"type": "profiles", "sketch": part, "loops": []}]);
        let params = json!({"tool": "V", "sources": sources, "name": "Sketch", "depth": 0.6, "length": 10.0, "spacing": 6.0, "wander": 0.4,
            "layers": 3, "hatch": "across", "hatch_length": 3.0, "hatch_spacing": 1.2, "hatch_angle_deg": 45.0, "spread": 0.5, "seed": 7,
            "start_depth": 0.5, "order": "left_to_right"});
        crate::dialogs_routing_2d::reopens_unchanged(&mut h, SKETCH_CARVE, &params);
    }

    /// A keyhole slot's form has its own rows, offers only keyhole bits, and opens again on every
    /// value its toolpath holds.
    #[test]
    fn a_keyhole_form_makes_slots_and_opens_on_them() {
        let (mut h, _) = routed();
        let holes = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Hangers"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.circle.center", &json!({"center": [20, 30], "radius": 2})).unwrap();
        h.app.session.execute("sketch.circle.center", &json!({"center": [80, 30], "radius": 2})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        h.app.start(KEYHOLE);
        h.frames(3);
        let s = form(&h);
        assert_eq!((s.value_of("length"), s.value_of("angle_deg")), (Some(json!(12.0)), Some(json!(90.0))));
        assert!(handle_at("dialog:routing_2d:length").is_some() && handle_at("dialog:routing_2d:angle_deg").is_some());
        let offered: Vec<String> = tool_options(&h.app, s.def).into_iter().map(|t| t.name).collect();
        assert_eq!(offered, ["KH"], "only the keyhole bit");
        let sources = json!([{"type": "profiles", "sketch": holes, "loops": []}]);
        let params = json!({"tool": "KH", "sources": sources, "name": "Hangers", "depth": 6.0, "length": 15.0, "angle_deg": 45.0, "start_depth": 0.5,
            "order": "left_to_right"});
        crate::dialogs_routing_2d::reopens_unchanged(&mut h, KEYHOLE, &params);
    }

    /// A drag knife's form has its own rows, offers only drag knives, and opens again on every value
    /// its toolpath holds.
    #[test]
    fn a_drag_knife_form_cuts_curves_and_opens_on_them() {
        let (mut h, part) = routed();
        h.app.start(DRAG_KNIFE);
        h.frames(3);
        let s = form(&h);
        assert_eq!(
            (s.value_of("swivel_angle_deg"), s.value_of("overcut"), s.value_of("passes")),
            (Some(json!(30.0)), Some(json!(1.0)), Some(json!(1)))
        );
        assert!(handle_at("dialog:routing_2d:swivel_angle_deg").is_some() && handle_at("dialog:routing_2d:overcut").is_some());
        let offered: Vec<String> = tool_options(&h.app, s.def).into_iter().map(|t| t.name).collect();
        assert_eq!(offered, ["Knife"], "only the drag knife");
        let sources = json!([{"type": "profiles", "sketch": part, "loops": []}]);
        let params = json!({"tool": "Knife", "sources": sources, "name": "Card", "depth": 0.4, "swivel_angle_deg": 20.0, "overcut": 2.0,
            "passes": 2, "start_depth": 0.5, "order": "left_to_right"});
        crate::dialogs_routing_2d::reopens_unchanged(&mut h, DRAG_KNIFE, &params);
    }

    /// More shapes than one source may pick (64) make a toolpath all the same, and its form opens
    /// on every one of them.
    #[test]
    fn seventy_holes_are_drilled_by_one_toolpath() {
        let (mut h, _) = routed();
        let sketch = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Holes"})).unwrap()["sketch"].as_u64().unwrap();
        for i in 0..70 {
            h.app.session.execute("sketch.circle.center", &json!({"center": [10 * (i % 10), 100 + 10 * (i / 10)], "radius": 2})).unwrap();
        }
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        h.app.start(DRILL);
        h.frames(3);
        let picks = (0..70).map(|index| Sel::Profile { sketch, index });
        h.app.dialog.as_mut().unwrap().inputs[0].items.extend(picks);
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let id = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0].id.0;
        let Some((_, inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        assert_eq!(inputs[0].items.len(), 70);
    }

    /// Opening a form and pressing OK changes no value, however large (or, for an angle, below 0):
    /// the limits are the commands', and an untouched field is not sent.
    #[test]
    fn a_form_opened_and_closed_changes_no_large_value() {
        let (mut h, sketch) = routed();
        let hole = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Hole"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.circle.center", &json!({"center": [70, 30], "radius": 6})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        let line = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Line"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.line", &json!({"points": [[0, 80], [60, 80]]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        let of = |id: u64| json!([{"type": "profiles", "sketch": id, "loops": []}]);
        for (command, tool, sketch, more) in [
            (
                PROFILE,
                "Bit",
                sketch,
                json!({"depth": 4.0, "allowance": 150.0, "start_depth": 600.0, "ramp_distance": 1500.0, "tab_spacing": 1500.0, "lead": "straight", "lead_length": 600.0}),
            ),
            (
                POCKET,
                "Bit",
                sketch,
                json!({"depth": 4.0, "start_depth": 600.0, "ramp_distance": 1500.0, "style": "raster", "raster_angle_deg": -30.0}),
            ),
            (DRILL, "Drill", hole, json!({"depth": 600.0, "start_depth": 600.0, "max_diameter": 700.0, "dwell_s": 700.0})),
            (CHAMFER, "V", sketch, json!({"width": 2.0, "start_depth": 600.0})),
            (QUICK_ENGRAVE, "V", sketch, json!({"start_depth": 600.0})),
            (FLUTING, "V", line, json!({"start_depth": 600.0, "ramp_length": 600.0})),
            (THREAD_MILL, "TM", hole, json!({"start_depth": 600.0, "max_diameter": 700.0})),
            (PRISM, "V", sketch, json!({"start_depth": 600.0})),
            (
                LASER_PROFILE,
                "Laser",
                sketch,
                json!({"bridge_spacing": 1500.0, "overcut": 600.0, "fill": "hatch", "fill_spacing": 60.0, "overscan": 150.0, "feed": 200000.0}),
            ),
        ] {
            let mut params = json!({"tool": tool, "sources": of(sketch)});
            params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            reopens_unchanged(&mut h, command, &params);
        }
    }

    /// A design with no suitable tool shows the line saying so, and OK's refusal is the engine's.
    #[test]
    fn a_kind_with_no_tool_says_so() {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Bit", "kind": "end_mill", "diameter": 6.35})).unwrap();
        h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Part"})).unwrap();
        h.app.start(THREAD_MILL);
        h.frames(3);
        assert!(handle_at("dialog:routing_2d:pitch").is_some(), "the form is drawn");
        assert_eq!(tool_options(&h.app, def_of_command(THREAD_MILL).unwrap()).len(), 0, "no thread mill in the design");
        // The line stands where the picker would be; the engine refuses the create without a tool.
        let cmds = commands(&h.app, &form(&h), &[]).unwrap();
        assert!(cmds[0].1.get("tool").is_none(), "no tool is invented");
        let err = h.app.session.execute(&cmds[0].0, &cmds[0].1).unwrap_err();
        assert!(err.to_string().contains("tool"), "the engine says why: {err}");
    }

    /// Rounding cuts the job's blank: its form opens on the blank's sizes, has nothing to pick, and
    /// makes a toolpath that opens again as it was.
    #[test]
    fn a_rounding_form_opens_on_the_jobs_blank() {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 120.0, "height": 50.0, "thickness": 50.0})).unwrap();
        let mill = json!({"name": "Mill", "kind": "end_mill", "diameter": 10.0, "pass_depth": 5.0});
        h.app.session.execute("routing.tool.add", &mill).unwrap();
        h.app.start(ROUNDING);
        h.frames(3);
        assert!(handle_at("dialog:routing_2d:diameter").is_some(), "the form is drawn");
        assert!(handle_at("dialog:routing_2d:filter_shapes").is_none(), "nothing to select");
        let s = form(&h);
        let sizes = |s: &RoutingToolpath| ["diameter", "start_x", "length", "allowance"].map(|k| s.value_of(k).unwrap());
        assert_eq!(sizes(&s), [json!(50.0), json!(10.0), json!(100.0), json!(0.0)]);
        assert!(h.app.dialog.as_ref().unwrap().inputs.is_empty());
        let (command, params) = commands(&h.app, &s, &[]).unwrap().remove(0);
        assert!(params.get("sources").is_none() && params.get("copies").is_none(), "{params}");
        let made = h.app.session.execute(&command, &params).unwrap();
        let (kind, inputs) = edit(&h.app, made["toolpath"]["id"].as_u64().unwrap()).unwrap();
        let DialogKind::RoutingToolpath(again) = kind else { panic!("the toolpath's own form") };
        assert_eq!(sizes(&again), sizes(&s));
        assert!(!again.changed(&h.app, &inputs));
    }

    /// The words a form shows for what it still needs name no command and no parameter.
    #[test]
    fn a_form_says_what_to_pick_in_plain_words() {
        let mut h = Harness::new();
        h.app.start(PROFILE);
        h.frames(3);
        for (sent, want) in [(json!({}), "Pick a tool"), (json!({"tool": "Bit"}), "Pick what to cut")] {
            h.app.session.execute("routing.tool.add", &json!({"name": "Bit", "kind": "end_mill", "diameter": 6.0})).ok();
            let refused = h.app.session.execute(PROFILE, &sent).unwrap_err().to_string();
            assert_eq!(crate::dialogs::shown_error(&refused), want, "{refused}");
        }
    }

    /// With no suitable tool the form offers one: New Tool opens on a kind the toolpath cuts with,
    /// and the form is back with what was typed once it closes, made or cancelled.
    #[test]
    fn a_form_waits_with_what_was_typed_while_its_tool_is_made() {
        let (mut h, sketch) = routed();
        h.app.session.execute("routing.tool.delete", &json!({"tool": "TM"})).unwrap();
        h.app.start(THREAD_MILL);
        h.frames(3);
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.name = "M8".into();
            s.set_slot("pitch", Slot::Number(1.75));
        }
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
        for (key, made) in [("Escape", 0), ("Enter", 1)] {
            h.step(&json!({"click": {"handle": "dialog:routing_2d:new_tool"}})).unwrap();
            h.frames(3);
            let Some(DialogKind::RoutingToolEdit(t)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("New Tool is open") };
            assert!(t.creating && t.kind == ToolKind::ThreadMill, "{:?}", t.kind);
            h.step(&json!({"key": key})).unwrap();
            h.settle();
            h.frames(3);
            let s = form(&h);
            assert_eq!((s.name.as_str(), s.value_of("pitch")), ("M8", Some(json!(1.75))), "{key}");
            assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Profile { sketch, index: 0 }], "{key}: what was picked");
            assert_eq!(tool_options(&h.app, s.def).len(), made, "{key}");
        }
        let new = h.app.session.doc.routing.as_ref().unwrap().tools.find("New tool", "").unwrap().id.clone();
        assert_eq!(form(&h).params(&h.app).unwrap()["tool"], json!(new), "the tool made is the one picked");
    }

    /// Opening another toolpath over a form with changes asks: Cancel keeps the form, Discard opens
    /// the other. With nothing changed it opens at once.
    #[test]
    fn opening_another_toolpath_asks_before_dropping_changes() {
        let (mut h, sketch) = routed();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let mut make = |name: &str| {
            let p = json!({"tool": "Bit", "name": name, "sources": sources, "depth": 4.0});
            h.app.session.execute(PROFILE, &p).unwrap()["toolpath"]["id"].as_u64().unwrap()
        };
        let (first, second) = (make("First"), make("Second"));
        assert!(open_edit(&mut h.app, first));
        h.frames(3);
        assert!(open_edit(&mut h.app, second));
        assert!(h.app.routing_confirm.is_none(), "nothing changed, nothing asked");
        h.frames(3);
        assert_eq!(form(&h).id, Some(second));
        // By key and label: the form under the question has an OK and a Cancel too.
        let (stay, leave) = (json!({"key": "Escape"}), json!({"click": {"handle": "dialog:Discard changes"}}));
        for (answer, open, depth) in [(stay, second, 7.0), (leave, first, 4.0)] {
            if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
                s.set_slot("depth", Slot::Number(7.0));
            }
            assert!(open_edit(&mut h.app, first));
            h.frames(3);
            assert!(h.app.routing_confirm.is_some() && form(&h).id == Some(second), "it asks first");
            h.step(&answer).unwrap();
            h.frames(3);
            assert!(h.app.routing_confirm.is_none());
            assert_eq!((form(&h).id, form(&h).value_of("depth")), (Some(open), Some(json!(depth))), "{answer}");
        }
    }

    /// The starter tools open beside the form, into a design with no tool library.
    #[test]
    fn a_form_opens_the_starter_tools_and_keeps_what_was_typed() {
        if solidcraft_engine::recovery::data_dir().is_none() {
            return;
        }
        let mut h = Harness::new();
        h.app.start(PROFILE);
        h.frames(3);
        if let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.name = "Outline".into();
        }
        h.step(&json!({"click": {"handle": "dialog:routing_2d:starters"}})).unwrap();
        h.frames(3);
        let s = form(&h);
        assert_eq!(s.name, "Outline");
        assert!(!tool_options(&h.app, s.def).is_empty(), "{:?}", h.app.status);
        assert!(!crate::routing_form_tools::offers_starters(&h.app), "the design has its library now");
    }

    /// A form taller than the window opens at its top: the check's missing-sources refusal is
    /// guidance under the fields — the design has not failed, so nothing is to report — and it does
    /// not scroll the form away from its first rows. The scroll of a refusal into view is for
    /// refusals that arrive while the form is in use, including one on OK.
    #[test]
    fn a_tall_form_opens_unscrolled_with_its_hint_not_an_issue() {
        let (mut h, _sketch) = routed();
        // A window the Thread Mill form does not fit, so its refusal sits under the fold.
        h.call("ui.resize", json!({"width": 1280, "height": 620}));
        h.app.start(THREAD_MILL);
        h.frames(3);
        h.frames_after_preview(3);
        // The refusal-into-view scroll is animated: let it finish, so a form that scrolls does so
        // all the way and the assertion below sees it.
        h.frames(30);
        let refused = h.app.preview.error.clone().unwrap_or_default();
        assert!(refused.contains("sources"), "the check refuses the missing sources: {refused:?}");
        assert!(handle_at("dialog:create_issue").is_none(), "missing sources is guidance: nothing to report");
        let viewport = rect_of("dialog:body:viewport").expect("the dialog's fields");
        // Its first row: the thread presets, above the pitch.
        let first = rect_of("dialog:routing_2d:thread_series").expect("the form's first row");
        assert!(viewport.contains_rect(first), "the form opens at its top: {first:?} in {viewport:?}");
    }

    /// A thread picked on the Thread Mill form fills its pitch and major diameter, which stay
    /// editable. An edit is kept and makes the rows Custom again; only the numbers are sent, and a
    /// toolpath opened again finds the thread its numbers are.
    #[test]
    fn a_thread_preset_fills_the_pitch_and_diameter() {
        use solidcraft_kernel::threads::ThreadItem;
        let series = mill_series();
        let at = |item: ThreadItem| series.iter().position(|(i, ..)| *i == item);
        for offered in [ThreadItem::IsoMetricCoarse, ThreadItem::IsoMetricFine, ThreadItem::Unc, ThreadItem::Unf] {
            assert!(at(offered).is_some(), "{offered:?} is offered");
        }
        for not in [ThreadItem::Npt, ThreadItem::BsptR, ThreadItem::BsppG, ThreadItem::Acme, ThreadItem::Trapezoidal, ThreadItem::Custom] {
            assert!(at(not).is_none(), "{not:?}: a taper, another form, or no sizes");
        }
        let (mut h, _sketch) = routed();
        h.app.start(THREAD_MILL);
        h.frames(3);
        let form = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(DialogKind::RoutingToolpath(s)) => s.clone(),
            _ => panic!("no Thread Mill form"),
        };
        assert_eq!(form(&h).value_of("thread_series"), Some(json!(THREAD_CUSTOM)), "it opens on its numbers: Custom");
        set(&mut h, "thread_series", Slot::Choice(at(ThreadItem::IsoMetricCoarse).unwrap() + 1));
        h.frames(2);
        let m6 = form(&h).thread_sizes().iter().position(|n| (n.major, n.pitch) == (6.0, 1.0)).expect("M6 in the coarse series");
        set(&mut h, "thread_size", Slot::Choice(m6));
        h.frames(2);
        let s = form(&h);
        assert_eq!((s.value_of("major_diameter"), s.value_of("pitch")), (Some(json!(6.0)), Some(json!(1.0))), "the thread's numbers, shown");
        let sent = s.params(&h.app).unwrap();
        assert!(!sent.contains_key("thread_series") && !sent.contains_key("thread_size"), "the rows are the form's: {sent:?}");
        assert_eq!((&sent["major_diameter"], &sent["pitch"]), (&json!(6.0), &json!(1.0)));
        // Changed by hand: the user's number is kept, and the rows say Custom.
        set(&mut h, "pitch", Slot::Number(0.75));
        h.frames(2);
        let s = form(&h);
        assert_eq!((s.value_of("major_diameter"), s.value_of("pitch")), (Some(json!(6.0)), Some(json!(0.75))), "the edit is kept");
        assert_eq!(s.value_of("thread_series"), Some(json!(THREAD_CUSTOM)));
        assert_eq!(s.params(&h.app).unwrap()["pitch"], json!(0.75));
        h.step(&json!({"key": "Escape"})).ok();
        h.settle();
        // A toolpath cut to a thread's numbers opens on that thread, and OK changes nothing.
        let hole = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Hole"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.circle.center", &json!({"center": [70, 30], "radius": 9})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        // M20: room in the hole for the 6.35 mm thread mill.
        let params = json!({"tool": "TM", "sources": [{"type": "profiles", "sketch": hole, "loops": []}], "pitch": 2.5, "major_diameter": 20.0});
        reopens_unchanged(&mut h, THREAD_MILL, &params);
        let id = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths.last().unwrap().id.0;
        assert!(open_edit(&mut h.app, id));
        h.frames(3);
        let s = form(&h);
        let coarse = solidcraft_engine::doc::thread_forms::series_key(ThreadItem::IsoMetricCoarse);
        assert_eq!(s.value_of("thread_series"), Some(json!(coarse)), "the thread its numbers are");
        assert_eq!((s.value_of("major_diameter"), s.value_of("pitch")), (Some(json!(20.0)), Some(json!(2.5))));
    }

    /// The picker lists only the tools the kind cuts with.
    #[test]
    fn the_picker_lists_only_suitable_tools() {
        let (h, _sketch) = routed();
        let profile = tool_options(&h.app, def_of_command(PROFILE).unwrap());
        assert_eq!(
            profile.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["Bit", "V"],
            "the end mill, and the V-bit, which cuts beside the line"
        );
        let chamfer = tool_options(&h.app, def_of_command(CHAMFER).unwrap());
        assert_eq!(chamfer.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["V", "Ball"], "the V-bit, and the ball nose, which rounds the edge");
        let thread = tool_options(&h.app, def_of_command(THREAD_MILL).unwrap());
        assert_eq!(thread.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["TM"], "only the thread mill");
        let laser = tool_options(&h.app, def_of_command(LASER_PROFILE).unwrap());
        assert_eq!(laser.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Laser"], "only the laser");
    }

    /// A value the form cannot hold is refused before the command runs; hostile values never
    /// panic, in the form or in the engine.
    #[test]
    fn hostile_values_never_panic() {
        let (mut h, sketch) = routed();
        let mut s = RoutingToolpath::fresh(def_of_command(PROFILE).unwrap(), job_units(&h.app));
        if let Some(Slot::Number(v)) = s.slots.get_mut(0) {
            *v = f64::NAN;
        }
        assert!(s.params(&h.app).is_err(), "NaN is refused before the command runs");
        for bad in [f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
            let mut s = RoutingToolpath::fresh(def_of_command(PROFILE).unwrap(), job_units(&h.app));
            if let Some(Slot::Number(v)) = s.slots.get_mut(0) {
                *v = bad;
            }
            let _ = s.params(&h.app);
            // The engine takes what the form sends and never panics on it.
            let _ = h.app.session.execute(PROFILE, &json!({"tool": "Bit", "sources": [{"type": "profiles", "sketch": sketch, "loops": []}], "depth": if bad.is_finite() { bad } else { 1.0 } }));
        }
    }

    /// The choice of a row, by the engine's word for it.
    fn choose(h: &mut Harness, key: &str, word: &str) {
        let Some(DialogKind::RoutingToolpath(s)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("a toolpath form is open") };
        let Some(Input::Choice(options)) = flat_rows(s.def).find(|r| r.key == key).map(|r| r.input) else { panic!("{key} is a choice") };
        let at = options.iter().position(|(w, _)| *w == word).unwrap();
        set(h, key, Slot::Choice(at));
    }

    fn open_form(h: &mut Harness) -> &mut RoutingToolpath {
        match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(DialogKind::RoutingToolpath(s)) => s,
            _ => panic!("a toolpath form is open"),
        }
    }

    /// A tool picked in the last "none" adds another picker; what is sent lists them in order, an
    /// edit opens on them, and left alone it sends none.
    #[test]
    fn a_pocket_s_further_tools_are_picked_kept_and_taken_out() {
        let (mut h, sketch) = routed();
        h.app.session.execute("routing.tool.add", &json!({"name": "Fine", "kind": "end_mill", "diameter": 1.5})).unwrap();
        h.app.start(POCKET);
        h.frames(3);
        let def = open_form(&mut h).def;
        let options = tool_options(&h.app, def).len();
        assert_eq!(options, 2, "the two end mills");
        assert_eq!(open_form(&mut h).more, [0]);
        open_form(&mut h).more[0] = 2;
        h.frames(3);
        assert_eq!(open_form(&mut h).more, [2, 0], "one more \"none\" to pick from");
        assert!(handle_at("dialog:routing_2d:more_tool_1").is_some());
        let Some(dialog) = h.app.dialog.as_mut() else { panic!("open") };
        dialog.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        assert_eq!(list["toolpaths"][0]["kind"]["more_tools"][0]["diameter"], 1.5);
        let id = list["toolpaths"][0]["id"].as_u64().unwrap();
        let Some((DialogKind::RoutingToolpath(mut s), _)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        assert_eq!(s.more, [2, 0]);
        assert!(s.params(&h.app).unwrap().get("more_tools").is_none(), "left alone: the toolpath keeps its own");
        s.more = vec![0];
        assert_eq!(s.params(&h.app).unwrap()["more_tools"], json!([]));
    }

    /// One picker stands on "none" while there is room for another tool, and the pickers then rest:
    /// made again they are the same, so the form asks for no more frames.
    #[test]
    fn the_further_tools_pickers_rest() {
        for (chosen, want) in [(vec![0], vec![0]), (vec![2], vec![2, 0]), (vec![2, 0, 1, 0], vec![2, 1, 0]), (vec![0, 0], vec![0])] {
            assert_eq!(more_pickers(&chosen), want);
            assert_eq!(more_pickers(&want), want);
        }
        let full = vec![1; MAX_MORE_TOOLS];
        assert_eq!(more_pickers(&full), full, "no room for one more");
    }

    /// The edges of a sketch go in a Profile's and a Laser Profile's first pick box, as its
    /// regions do; a cut outside goes once round regions that touch, twins with the same curves
    /// round them included, and the form opens on them again.
    #[test]
    fn edges_and_touching_regions_are_picked_in_the_first_box() {
        let (mut h, _) = routed();
        let sketch = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Circles"})).unwrap()["sketch"].as_u64().unwrap();
        for x in [200, 212] {
            h.app.session.execute("sketch.circle.center", &json!({"center": [x, 0], "radius": 10})).unwrap();
        }
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        let edge = crate::viewport::Hit::SketchCurve { sketch, id: "c1".into(), straight: false, point: Default::default(), ink_frame: None };
        for command in [PROFILE, LASER_PROFILE] {
            let def = def_of_command(command).unwrap();
            assert!(inputs_for(def)[0].accepts(&edge, None, |_, _| false).is_some(), "{command} takes an edge");
        }
        h.app.start(PROFILE);
        h.frames(3);
        let picks: Vec<Sel> = (0..3).map(|index| Sel::Profile { sketch, index }).collect();
        h.app.dialog.as_mut().unwrap().inputs[0].items = picks.clone();
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let id = h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"][0]["id"].as_u64().unwrap();
        let paths = h.app.session.execute("routing.toolpath.paths", &json!({"toolpath": id})).unwrap();
        let least = paths["ops"][0]["passes"].as_array().unwrap().iter().flat_map(|p| p["moves"].as_array().unwrap()).map(|m| {
            let at = |k: usize| m["to"][k].as_f64().unwrap();
            [200.0, 212.0].into_iter().map(|x| ((at(0) - x) * (at(0) - x) + at(1) * at(1)).sqrt()).fold(f64::INFINITY, f64::min)
        });
        assert!(least.fold(f64::INFINITY, f64::min) > 10.0, "no cut inside either circle");
        let Some((_, inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        assert_eq!(inputs[0].items, picks);
        // One of the three alone, though the same two curves are round each.
        for (index, pick) in picks.iter().enumerate() {
            h.app.start(PROFILE);
            h.frames(3);
            h.app.dialog.as_mut().unwrap().inputs[0].items = vec![pick.clone()];
            h.frames(2);
            h.step(&json!({"key": "Enter"})).unwrap();
            h.settle();
            assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
            let id = h.app.session.execute("routing.list", &json!({})).unwrap()["toolpaths"][index + 1]["id"].as_u64().unwrap();
            let Some((_, inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
            assert_eq!(inputs[0].items, std::slice::from_ref(pick));
        }
    }

    /// A form says what the export would ask about, while it is still open: a cut deeper than the
    /// material by more than a through cut goes past it. A cut within the material says nothing.
    #[test]
    fn a_form_warns_of_what_the_export_asks_about() {
        let (mut h, sketch) = routed();
        for (depth, warns) in [(10.0, false), (25.0, true)] {
            let p = json!({"tool": "Bit", "sources": [{"type": "profiles", "sketch": sketch, "loops": []}], "depth": depth});
            let made = h.app.session.execute(PROFILE, &p).unwrap();
            assert!(open_edit(&mut h.app, made["toolpath"]["id"].as_u64().unwrap()));
            previewed(&mut h);
            assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
            let said = h.app.preview.warning.clone();
            assert_eq!(said.is_some(), warns, "{depth} mm: {said:?}");
            assert_eq!(crate::scenario::handle_at("dialog:routing_2d:warning").is_some(), warns, "{depth} mm");
            if let Some(said) = said {
                assert!(said.contains("7.00 mm into the bed"), "{said}");
            }
            h.app.dialog = None;
            h.frames(2);
        }
    }

    /// Lines are picked in the same box as closed shapes, and an open one is cut on the side
    /// chosen.
    #[test]
    fn a_profile_s_open_lines_are_sent_with_their_side() {
        let (mut h, _) = routed();
        let line = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Line"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.line", &json!({"points": [[10, 30], [50, 30]]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        let curve = h.app.session.execute("sketch.inspect", &json!({"sketch": line})).unwrap()["curves"][0]["id"].as_str().unwrap().to_string();
        h.app.start(PROFILE);
        h.frames(3);
        choose(&mut h, "open_side", "left");
        let input = h.app.dialog.as_mut().unwrap().inputs.iter_mut().find(|i| i.label == OUTLINES).unwrap();
        input.items = vec![Sel::SketchCurve { id: curve.clone(), sketch: Some(line) }];
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let list = h.app.session.execute("routing.list", &json!({})).unwrap();
        let tp = &list["toolpaths"][0];
        assert_eq!(tp["kind"]["open_side"], "left");
        let id = tp["id"].as_u64().unwrap();
        let Some((DialogKind::RoutingToolpath(s), inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        assert!(inputs.iter().any(|i| i.label == OUTLINES && i.items.len() == 1), "an edit opens on its line");
        assert!(commands(&h.app, &s, &inputs).unwrap()[0].1.get("sources").is_none());
    }

    /// A body, or a face of one, selected before the form opens never fills Lay onto body by
    /// itself, so selecting the part and pressing Profile cuts flat.
    #[test]
    fn a_body_selected_before_the_form_is_not_laid_onto() {
        let (mut h, _sketch) = routed();
        h.app
            .session
            .execute("solid.box", &json!({"length": 60.0, "width": 30.0, "height": 10.0, "corner": [0, 0, 0], "body_name": "Block"}))
            .unwrap();
        for before in [
            vec![Sel::Body { name: "Block".into() }],
            vec![Sel::Face { body: "Block".into(), index: 0, point: cad_values::Vec3::new(30.0, 15.0, 10.0) }],
        ] {
            h.app.session.selection = before.clone();
            h.app.start(PROFILE);
            h.frames(3);
            let dialog = h.app.dialog.as_ref().expect("the Profile form");
            let onto = dialog.inputs.iter().find(|i| i.label == LAY_ONTO).expect("the Lay onto body box");
            assert!(onto.items.is_empty(), "{before:?} was not picked for it: {:?}", onto.items);
            h.app.dialog = None;
            h.frames(1);
        }
    }

    /// A 2D or V-carve cut laid onto a body. The forms of the kinds the engine lays onto one have
    /// the optional box, and no other; the body picked is sent beside the sketch, an edit opens on
    /// it and keeps it, and the box cleared cuts flat again.
    #[test]
    fn a_cut_is_laid_onto_the_body_picked() {
        for def in KINDS.iter().chain(crate::dialogs_routing_vcarve::KINDS.iter()).chain(crate::dialogs_routing_3d::KINDS.iter()) {
            let has = inputs_for(def).iter().any(|i| i.label == LAY_ONTO);
            assert_eq!(has, lays_onto(def), "{}", def.command);
        }
        for command in [PROFILE, POCKET, DRILL, CHAMFER, QUICK_ENGRAVE, FLUTING, crate::dialogs_routing_vcarve::VCARVE] {
            assert!(lays_onto(def_of_command(command).unwrap()), "{command}");
        }
        let (mut h, sketch) = routed();
        h.app
            .session
            .execute("solid.box", &json!({"length": 60.0, "width": 30.0, "height": 10.0, "corner": [0, 0, 0], "body_name": "Block"}))
            .unwrap();
        h.app.start(POCKET);
        h.frames(3);
        let dialog = h.app.dialog.as_mut().unwrap();
        dialog.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
        dialog.inputs.iter_mut().find(|i| i.label == LAY_ONTO).unwrap().items = vec![Sel::Body { name: "Block".into() }];
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let tp = &h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0];
        let held = serde_json::to_value(&tp.sources).unwrap();
        assert_eq!(held.as_array().map(Vec::len), Some(2), "the sketch, and the body beside it: {held}");
        assert_eq!((&held[1]["type"], &held[1]["name"]), (&json!("body"), &json!("Block")), "{held}");
        let id = tp.id.0;
        let Some((DialogKind::RoutingToolpath(s), mut inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        let onto = inputs.iter().position(|i| i.label == LAY_ONTO).unwrap();
        assert_eq!(inputs[onto].items, [Sel::Body { name: "Block".into() }], "an edit opens on its body");
        assert_eq!(inputs[0].items.len(), 1, "and on its shape");
        assert!(commands(&h.app, &s, &inputs).unwrap()[0].1.get("sources").is_none(), "kept, so not sent again");
        // Cleared: the shape alone, cut flat.
        inputs[onto].items.clear();
        let sent = commands(&h.app, &s, &inputs).unwrap()[0].1["sources"].clone();
        assert!(sent.as_array().is_some_and(|a| a.len() == 1 && a[0]["type"] == "profiles"), "{sent}");
    }

    /// The even tabs become placed ones, one for each.
    #[test]
    fn even_tabs_become_placed_ones() {
        let (mut h, sketch) = routed();
        h.app.start(PROFILE);
        h.frames(3);
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
        set(&mut h, "tabs", Slot::Count(3));
        open_form(&mut h).places.ask = Some(Ask::Even);
        h.frames(3);
        assert_eq!(open_form(&mut h).places.tabs.len(), 3, "{:?}", h.app.status);
        assert_eq!(open_form(&mut h).places.ask, None);
        let p = match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(DialogKind::RoutingToolpath(s)) => s.params(&h.app).unwrap(),
            _ => panic!("open"),
        };
        assert_eq!(p["tab_points"].as_array().unwrap().len(), 3);
    }

    /// Every kind's form keeps inside the window with every section open: a row wider than the
    /// card makes the card grow off the edge, its OK with it.
    #[test]
    fn every_form_keeps_inside_the_window() {
        for def in KINDS {
            let (mut h, sketch) = routed();
            h.app.start(def.command);
            h.frames(3);
            if def.command == PROFILE {
                h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
                set(&mut h, "tabs", Slot::Count(3));
                h.frames(2);
            }
            let window = h.ctx.content_rect();
            let card = solidcraft_ui_registry::rect_of("dialog:card").unwrap();
            assert!(card.left() >= window.left() && card.right() <= window.right(), "{}: {card:?} in {window:?}", def.command);
            for (id, _) in FOLDED {
                let Some(sec) = def.sections.iter().find(|sec| sec.id == *id) else { continue };
                h.step(&json!({"click": {"handle": format!("dialog:section:{}", tr(sec.label))}})).unwrap();
                h.frames(3);
                let card = solidcraft_ui_registry::rect_of("dialog:card").unwrap();
                assert!(card.right() <= window.right(), "{} with {id} open: {card:?} in {window:?}", def.command);
            }
        }
    }

    /// A toolpath from before the cutting order holds none, and an edit that leaves it alone
    /// sends none: its shapes are cut in the order they were.
    #[test]
    fn an_older_profile_keeps_its_own_order() {
        let (mut h, sketch) = routed();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h.app.session.execute(PROFILE, &json!({"tool": "Bit", "sources": sources, "depth": 4.0})).unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        let mut doc: Value = serde_json::from_str(&h.app.session.doc.to_json()).unwrap();
        doc["routing"]["job"]["toolpaths"][0].as_object_mut().unwrap().remove("order");
        h.app.session.doc = std::sync::Arc::new(solidcraft_engine::doc::Document::from_json(&doc.to_string()).unwrap());
        let Some((DialogKind::RoutingToolpath(s), _)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        assert!(s.params(&h.app).unwrap().get("order").is_none());
    }

    /// A toolpath's copies are typed in its form: a spacing shows once there is something to space,
    /// an edit opens on what the toolpath holds with the section unfolded, and left alone it sends
    /// nothing.
    #[test]
    fn copies_are_made_and_edited_in_the_form() {
        let (mut h, sketch) = routed();
        h.app.start(PROFILE);
        h.frames(3);
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
        let sent = |h: &mut Harness| {
            let app = &h.app;
            let Some(DialogKind::RoutingToolpath(s)) = app.dialog.as_ref().map(|d| &d.kind) else { panic!("open") };
            s.params(app).unwrap()["copies"].clone()
        };
        assert_eq!(sent(&mut h), json!({"columns": 1, "rows": 1}));
        set(&mut h, "copies.columns", Slot::Count(3));
        assert_eq!(sent(&mut h), json!({"columns": 3, "rows": 1, "spacing_x": 100.0}));
        set(&mut h, "copies.spacing_x", Slot::Number(-60.0));
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let tp = h.app.session.doc.routing.as_ref().unwrap().job.toolpaths[0].clone();
        let copies = tp.copies.unwrap();
        assert_eq!((copies.columns, copies.rows, copies.spacing_x), (3, 1, -60.0));

        let Some((DialogKind::RoutingToolpath(mut s), _)) = edit(&h.app, tp.id.0) else { panic!("the toolpath opens") };
        assert_eq!(s.used, [COPIES]);
        assert_eq!((s.value_of("copies.columns"), s.value_of("copies.spacing_x")), (Some(json!(3)), Some(json!(-60.0))));
        assert_eq!(s.params(&h.app).unwrap().get("copies"), None, "left alone, it sends none");
        s.set_slot("copies.rows", Slot::Count(2));
        assert_eq!(s.params(&h.app).unwrap()["copies"], json!({"rows": 2, "spacing_y": 100.0}), "a new row starts from a spacing it can be cut at");
    }

    /// Start, Lead and Corners open folded, and unfolded on a toolpath that uses them.
    #[test]
    fn a_folded_section_in_use_opens_unfolded() {
        let (mut h, sketch) = routed();
        h.app.start(PROFILE);
        h.frames(3);
        assert!(handle_at("dialog:routing_2d:lead").is_none() && handle_at("dialog:routing_2d:start_at").is_none());
        h.step(&json!({"key": "Escape"})).unwrap();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h.app.session.execute(PROFILE, &json!({"tool": "Bit", "sources": sources, "lead": "arc"})).unwrap();
        let Some((DialogKind::RoutingToolpath(s), _)) = edit(&h.app, made["toolpath"]["id"].as_u64().unwrap()) else { panic!("the toolpath opens") };
        assert_eq!(s.used, [LEAD]);
    }
}
