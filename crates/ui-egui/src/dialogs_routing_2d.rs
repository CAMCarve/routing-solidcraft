//! The 2D toolpath dialogs (Routing plan §5.4, P5.3a; the Laser Profile joined after P8.1, which
//! shipped the laser command with no dialog): Profile, Pocket, Drill, Chamfer, Quick Engrave,
//! Fluting, Thread Mill, Prism and Laser Profile — one form, the kind as data. Each opens on the
//! engine's own defaults for a fresh toolpath, or on a toolpath's held definition when editing
//! it; OK sends the kind's command with every row the form shows, so the toolpath is exactly what
//! the form says, plus `routing.toolpath.paths` for the same toolpath, so the live preview draws
//! it (P6.1's overlay highlights the previewed lines and leaves the edited toolpath out).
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
//! (`dialogs_routing_vcarve`, P5.3b), whose kinds add a second picker — the clearing tool — and
//! whose engine kinds hold their rows nested (`params`, `inlay`), which [`flatten_held`] lifts,
//! and with the 3D and picture kinds (`dialogs_routing_3d`, P5.3c), whose sources are one body or
//! one canvas (a picture's drop-down, never a view pick for the canvas), whose picture rows nest
//! under the engine's `image` object (`flatten_held` lifts it, [`insert_at`] writes it back), and
//! whose slow computes wait on a Preview toggle the form opens off.

use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::feature_routing::{CanvasId, JobType, Kind, LaserParams, SourceRef, ToolKind};
use solidcraft_ui_text::tr;

use crate::SolveApp;
use crate::dialogs::Kind as DialogKind;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs_routing_3d::canvas_options;
use crate::selection::{self, SelInput};
use crate::tool_form::{Field, Numeric};

pub const PROFILE: &str = "routing.toolpath.profile";
pub const POCKET: &str = "routing.toolpath.pocket";
pub const DRILL: &str = "routing.toolpath.drill";
pub const CHAMFER: &str = "routing.toolpath.chamfer";
pub const QUICK_ENGRAVE: &str = "routing.toolpath.quick_engrave";
pub const FLUTING: &str = "routing.toolpath.fluting";
pub const THREAD_MILL: &str = "routing.toolpath.thread_mill";
pub const PRISM: &str = "routing.toolpath.prism";
pub const LASER_PROFILE: &str = "routing.toolpath.laser_profile";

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
    /// A whole count.
    Count(u32, u32),
    /// A fraction of the cut's width.
    Ratio(f64, f64),
    /// One of the engine's values, each with its label key.
    Choice(&'static [(&'static str, &'static str)]),
    /// The face of the material the toolpath cuts: 1, or 2 on a double-sided job.
    Side,
    Toggle,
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
    BodySource,
    CanvasSource,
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
    /// Closed profiles (Profile, Pocket, Chamfer, Prism).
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
    pub(crate) default: fn() -> Kind,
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
const HOLES: &str = "routing_2d:holes";
const SIDE: &str = "routing_2d:side";

/// The side rows' section, shown only on a double-sided job. Saved as `material_side`: the
/// kind's fields are flattened beside it.
const SIDE_ROW: Row = Row { key: "material_side", label: "routing.2d.material_side", input: Input::Side, shown: Shown::DoubleSided, help: None };

pub(crate) const fn side_section() -> Section {
    section(SIDE, "routing.2d.side", &[SIDE_ROW])
}

/// Profile's and Pocket's cutting sides.
const SIDES_3: &[(&str, &str)] = &[("outside", "routing.2d.outside"), ("inside", "routing.2d.inside"), ("on", "routing.2d.on")];
/// Chamfer's: no "on" — a chamfer is always off an edge.
const SIDES_2: &[(&str, &str)] = &[("outside", "routing.2d.outside"), ("inside", "routing.2d.inside")];
const DIRECTIONS: &[(&str, &str)] = &[("climb", "routing.2d.climb"), ("conventional", "routing.2d.conventional")];
const POCKET_STYLES: &[(&str, &str)] = &[("offset", "routing.2d.offset"), ("raster", "routing.2d.raster")];
const FILLS: &[(&str, &str)] = &[("none", "routing.2d.no_fill"), ("offset", "routing.2d.offset_fill"), ("raster", "routing.2d.raster_fill")];
const TAB_SHAPES: &[(&str, &str)] = &[("flat", "routing.2d.flat"), ("ramped", "routing.2d.ramped")];
/// Fluting's ramp ends, the engine's `FluteRamp`.
const RAMP_ENDS: &[(&str, &str)] =
    &[("full", "routing.2d.ramp_full"), ("start", "routing.2d.ramp_start"), ("end", "routing.2d.ramp_end"), ("both", "routing.2d.ramp_both")];
/// The Laser Profile's pass orders, the engine's `PassOrder`: every shape one pass at a time, or
/// every pass on one shape before the next.
const LASER_ORDERS: &[(&str, &str)] = &[("each_pass", "routing.laser.each_pass"), ("each_shape", "routing.laser.each_shape")];

pub(crate) const fn cut(rows: &'static [Row]) -> Section {
    section(CUT, "routing.2d.cut", rows)
}

const fn entry(rows: &'static [Row]) -> Section {
    section(ENTRY, "routing.2d.entry", rows)
}

const PROFILE_SECTIONS: &[Section] = &[
    cut(&[
        row("depth", "ui.depth", Input::Length(0.0, 500.0)),
        row("side", "routing.2d.cut_side", Input::Choice(SIDES_3)),
        row("direction", "ui.direction", Input::Choice(DIRECTIONS)),
        row("allowance", "routing.2d.allowance", Input::Signed(-100.0, 100.0)),
    ]),
    entry(&[
        row("ramp_angle_deg", "routing.2d.ramp_angle", Input::Angle(0.0, 89.0)),
        row("final_pass", "routing.2d.final_pass", Input::Length(0.0, 50.0)),
    ]),
    section(
        TABS,
        "routing.2d.tabs",
        &[
            row("tabs", "routing.2d.tabs", Input::Count(0, 10_000)),
            row("tab_spacing", "routing.2d.tab_spacing", Input::Length(0.0, 1000.0)),
            row("tab_shape", "routing.2d.tab_shape", Input::Choice(TAB_SHAPES)),
            row("tab_avoid_corners", "routing.2d.tab_avoid_corners", Input::Toggle),
            row("tab_length", "routing.2d.tab_length", Input::Length(0.0, 500.0)),
            row("tab_thickness", "routing.2d.tab_thickness", Input::Length(0.0, 100.0)),
        ],
    ),
    side_section(),
];

const POCKET_SECTIONS: &[Section] = &[
    cut(&[
        row("depth", "ui.depth", Input::Length(0.0, 500.0)),
        row("style", "routing.2d.style", Input::Choice(POCKET_STYLES)),
        row("direction", "ui.direction", Input::Choice(DIRECTIONS)),
        Row { shown: Shown::WhenIs("style", "raster"), ..row("raster_angle_deg", "routing.2d.raster_angle", Input::Angle(0.0, 360.0)) },
        row("allowance", "routing.2d.allowance", Input::Signed(-100.0, 100.0)),
    ]),
    entry(&[
        row("ramp_angle_deg", "routing.2d.ramp_angle", Input::Angle(0.0, 89.0)),
        row("final_pass", "routing.2d.final_pass", Input::Length(0.0, 50.0)),
    ]),
    side_section(),
];

const DRILL_SECTIONS: &[Section] = &[
    cut(&[
        row("depth", "ui.depth", Input::Length(0.0, 500.0)),
        row("peck", "routing.2d.peck", Input::Length(0.0, 500.0)),
        row("full_retract", "routing.2d.full_retract", Input::Toggle),
        row("dwell_s", "routing.2d.dwell", Input::Seconds),
    ]),
    section(
        HOLES,
        "routing.2d.holes",
        &[
            row("min_diameter", "routing.2d.min_diameter", Input::Length(0.0, 500.0)),
            row("max_diameter", "routing.2d.max_diameter", Input::Length(0.0, 500.0)),
        ],
    ),
    side_section(),
];

const CHAMFER_SECTIONS: &[Section] = &[
    cut(&[
        row("width", "ui.width", Input::Length(0.0, 500.0)),
        row("side", "routing.2d.cut_side", Input::Choice(SIDES_2)),
        row("direction", "ui.direction", Input::Choice(DIRECTIONS)),
    ]),
    side_section(),
];

const QUICK_ENGRAVE_SECTIONS: &[Section] = &[
    cut(&[
        row("depth", "ui.depth", Input::Length(0.0, 500.0)),
        row("fill", "routing.2d.fill", Input::Choice(FILLS)),
        Row { shown: Shown::WhenIsNot("fill", "none"), ..row("fill_stepover", "routing.2d.fill_stepover", Input::Ratio(0.05, 1.0)) },
        Row { shown: Shown::WhenIs("fill", "raster"), ..row("raster_angle_deg", "routing.2d.raster_angle", Input::Angle(0.0, 360.0)) },
    ]),
    side_section(),
];

const FLUTING_SECTIONS: &[Section] = &[
    cut(&[
        row("depth", "ui.depth", Input::Length(0.0, 500.0)),
        row("ramp", "routing.2d.ramp", Input::Choice(RAMP_ENDS)),
        Row { shown: Shown::WhenIsNot("ramp", "full"), ..row("ramp_length", "routing.2d.ramp_length", Input::Length(0.0, 500.0)) },
        row("smooth", "ui.smooth", Input::Toggle),
    ]),
    side_section(),
];

const THREAD_MILL_SECTIONS: &[Section] = &[
    cut(&[
        row("pitch", "ui.pitch", Input::Length(0.0, 100.0)),
        row("length", "routing.2d.thread_length", Input::Length(0.0, 500.0)),
        row("internal", "routing.2d.internal", Input::Toggle),
        row("right_hand", "routing.2d.right_hand", Input::Toggle),
        row("major_diameter", "routing.2d.major_diameter", Input::Length(0.0, 500.0)),
        row("thread_depth", "routing.2d.thread_depth", Input::Length(0.0, 500.0)),
        row("radial_passes", "routing.2d.radial_passes", Input::Count(1, 100)),
    ]),
    section(
        HOLES,
        "routing.2d.holes",
        &[
            row("min_diameter", "routing.2d.min_diameter", Input::Length(0.0, 500.0)),
            row("max_diameter", "routing.2d.max_diameter", Input::Length(0.0, 500.0)),
        ],
    ),
    side_section(),
];

const PRISM_SECTIONS: &[Section] =
    &[cut(&[row("height", "ui.height", Input::Length(0.0, 500.0)), row("direction", "ui.direction", Input::Choice(DIRECTIONS))]), side_section()];

/// The Laser Profile's bridges: the tabs that hold a cut part in the sheet, as the laser calls
/// them. Its `step` (the offset's flattening step) has no row, as upstream's form has none: it is
/// the maths' own, and the command still takes it.
const BRIDGES: &str = "routing_laser:bridges";

const LASER_SECTIONS: &[Section] = &[
    cut(&[
        row("side", "routing.2d.cut_side", Input::Choice(SIDES_3)),
        row("allowance", "routing.2d.allowance", Input::Signed(-100.0, 100.0)),
        row("order", "routing.laser.order", Input::Choice(LASER_ORDERS)),
    ]),
    section(
        BRIDGES,
        "routing.laser.bridges",
        &[
            row("bridges", "routing.laser.bridge_count", Input::Count(0, 10_000)),
            Row {
                help: Some("routing.laser.bridge_spacing_help"),
                ..row("bridge_spacing", "routing.laser.bridge_spacing", Input::Length(0.0, 1000.0))
            },
            row("bridge_length", "routing.laser.bridge_length", Input::Length(0.0, 500.0)),
            row("bridge_avoid_corners", "routing.laser.bridge_avoid_corners", Input::Toggle),
        ],
    ),
    side_section(),
];

/// The kinds this file's dialogs make, in the ribbon's order.
const KINDS: &[KindDef] = &[
    KindDef {
        command: PROFILE,
        title: "cmd.routing.toolpath.profile",
        sections: PROFILE_SECTIONS,
        source: Source::Profiles,
        clear: false,
        preview_toggle: false,
        default: || Kind::Profile(Default::default()),
    },
    KindDef {
        command: POCKET,
        title: "cmd.routing.toolpath.pocket",
        sections: POCKET_SECTIONS,
        source: Source::Profiles,
        clear: false,
        preview_toggle: false,
        default: || Kind::Pocket(Default::default()),
    },
    KindDef {
        command: DRILL,
        title: "cmd.routing.toolpath.drill",
        sections: DRILL_SECTIONS,
        source: Source::Circles,
        clear: false,
        preview_toggle: false,
        default: || Kind::Drill(Default::default()),
    },
    KindDef {
        command: CHAMFER,
        title: "cmd.routing.toolpath.chamfer",
        sections: CHAMFER_SECTIONS,
        source: Source::Profiles,
        clear: false,
        preview_toggle: false,
        default: || Kind::Chamfer(Default::default()),
    },
    KindDef {
        command: QUICK_ENGRAVE,
        title: "cmd.routing.toolpath.quick_engrave",
        sections: QUICK_ENGRAVE_SECTIONS,
        source: Source::Curves,
        clear: false,
        preview_toggle: false,
        default: || Kind::QuickEngrave(Default::default()),
    },
    KindDef {
        command: FLUTING,
        title: "cmd.routing.toolpath.fluting",
        sections: FLUTING_SECTIONS,
        source: Source::Curves,
        clear: false,
        preview_toggle: false,
        default: || Kind::Fluting(Default::default()),
    },
    KindDef {
        command: THREAD_MILL,
        title: "cmd.routing.toolpath.thread_mill",
        sections: THREAD_MILL_SECTIONS,
        source: Source::Circles,
        clear: false,
        preview_toggle: false,
        default: || Kind::ThreadMill(Default::default()),
    },
    KindDef {
        command: PRISM,
        title: "cmd.routing.toolpath.prism",
        sections: PRISM_SECTIONS,
        source: Source::Profiles,
        clear: false,
        preview_toggle: false,
        default: || Kind::Prism(Default::default()),
    },
    KindDef {
        command: LASER_PROFILE,
        title: "cmd.routing.toolpath.laser_profile",
        sections: LASER_SECTIONS,
        source: Source::Profiles,
        clear: false,
        preview_toggle: false,
        default: || Kind::LaserProfile(LaserParams::default()),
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
        Kind::Drill(_) => DRILL,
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
    /// The 3D kinds' Preview toggle: off when the dialog opens, and their computes wait on it (3D
    /// computes are slow). A 2D kind previews regardless, and holds this unused.
    pub preview: bool,
    /// When editing a toolpath whose own tool the design no longer holds (deleted or renamed in
    /// the Tool Database; the toolpath keeps its copy): that tool's name. The picker then leads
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
    slots: Vec<Slot>,
}

impl RoutingToolpath {
    /// The form a ribbon click opens, on the engine's defaults.
    pub(crate) fn fresh(def: &'static KindDef) -> Self {
        // The V-carve family's engine kinds hold their carve rows under `params` (an inlay's own
        // under `inlay`): flattened, the rows read their keys wherever the design holds them.
        let held = serde_json::to_value((def.default)()).ok().map(flatten_held);
        let slots = flat_rows(def).map(|r| slot(r, held.as_ref().and_then(|v| v.get(r.key)))).collect();
        Self {
            def,
            id: None,
            name: String::new(),
            tool: 0,
            clear: 0,
            canvas: 0,
            preview: false,
            kept_tool: None,
            kept_clear: None,
            held_picks: Vec::new(),
            slots,
        }
    }

    /// The form an existing toolpath opens on: its definition's keys are the commands' keys.
    fn from_def(def: &'static KindDef, held: &Value, id: u64, name: &str) -> Self {
        let held = flatten_held(held.clone());
        let slots = flat_rows(def).map(|r| slot(r, held.get(r.key))).collect();
        Self {
            def,
            id: Some(id),
            name: name.to_string(),
            tool: 0,
            clear: 0,
            canvas: 0,
            preview: false,
            kept_tool: None,
            kept_clear: None,
            held_picks: Vec::new(),
            slots,
        }
    }

    /// Whether this dialog previews live: the 2D kinds and the V-carve family always do; the 3D
    /// kinds only with their Preview toggle on, so nothing computes until the user asks (their
    /// computes are slow — a body's sampling can take a minute or more on a curved body).
    pub fn previews(&self) -> bool {
        !self.def.preview_toggle || self.preview
    }

    fn slot_at(&self, key: &str) -> Option<&Slot> {
        let i = flat_rows(self.def).position(|r| r.key == key)?;
        self.slots.get(i)
    }

    pub(crate) fn value_of(&self, key: &str) -> Option<Value> {
        let r = flat_rows(self.def).find(|r| r.key == key)?;
        self.slot_at(key).map(|s| slot_value(r, s))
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

    fn shown(&self, app: &SolveApp, r: &Row) -> bool {
        match r.shown {
            Shown::Always => true,
            Shown::DoubleSided => double_sided(app),
            Shown::WhenIs(key, value) => self.value_of(key).as_ref().and_then(Value::as_str) == Some(value),
            Shown::WhenIsNot(key, value) => self.value_of(key).as_ref().and_then(Value::as_str) != Some(value),
            // The 3D kinds' Model and Picture sections: the source is one body or one canvas, so
            // the two sections never show together.
            Shown::BodySource => !self.def.source.is_canvas(self.canvas),
            Shown::CanvasSource => self.def.source.is_canvas(self.canvas),
        }
    }

    /// The kind's parameters OK sends: every row shown, and the name when it has one. A tool the
    /// picker holds is the picker's selection's name; with no suitable tool there is none, and
    /// the engine refuses the create, "`tool` is required", with the form kept open.
    pub fn params(&self, app: &SolveApp) -> Result<Map<String, Value>, String> {
        let mut p = Map::new();
        for (r, s) in flat_rows(self.def).zip(&self.slots) {
            if !self.shown(app, r) {
                continue;
            }
            if let Slot::Number(v) = s
                && !v.is_finite()
            {
                return Err(tr!("routing.2d.not_a_number", field = tr(r.label)));
            }
            insert_at(&mut p, r.key, slot_value(r, s));
        }
        if !self.name.trim().is_empty() {
            p.insert("name".into(), json!(self.name.trim()));
        }
        // A kept tool leads the picker: chosen, it sends nothing, and the toolpath keeps its own.
        let kept = usize::from(self.kept_tool.is_some());
        if let Some(t) = self.tool.checked_sub(kept).and_then(|i| tool_options(app, self.def).into_iter().nth(i)) {
            p.insert("tool".into(), json!(t.name));
        }
        if self.def.clear {
            // "None" sends null rather than nothing: on an update, leaving the key out would keep
            // the toolpath's own clearing tool (the engine's three-valued `clear_tool`: absent
            // keeps, null cuts with the V-bit alone, a name picks that tool). A kept clearing tool
            // stands second, after "none": chosen, it sends nothing, so the toolpath keeps it.
            let kept = usize::from(self.kept_clear.is_some());
            if !(kept == 1 && self.clear == 1) {
                match self.clear.checked_sub(1 + kept).and_then(|i| clear_tool_options(app).into_iter().nth(i)) {
                    Some(t) => {
                        p.insert("clear_tool".into(), json!(t.name));
                    }
                    None => {
                        p.insert("clear_tool".into(), Value::Null);
                    }
                }
            }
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
/// the carve's rows under `params` and an inlay's own under `inlay` (the engine's `Kind`'s shape).
/// The 3D kinds' picture rides as an `image` object, lifted into `image.`-prefixed keys the way
/// [`insert_at`] writes them back. The other keys (`type`, the tools, `part`, `clear_tool`) are
/// already where they belong.
fn flatten_held(mut held: Value) -> Value {
    let Some(obj) = held.as_object_mut() else { return held };
    for key in ["params", "inlay"] {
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

/// A row's slot from a held value, or the row's first place when the design holds nothing.
fn slot(r: &Row, value: Option<&Value>) -> Slot {
    match r.input {
        Input::Length(..) | Input::Signed(..) | Input::Angle(..) | Input::Seconds | Input::Ratio(..) => {
            Slot::Number(value.and_then(Value::as_f64).unwrap_or(0.0))
        }
        Input::Count(..) => Slot::Count(value.and_then(Value::as_u64).unwrap_or(0) as u32),
        Input::Toggle => Slot::Toggle(value.and_then(Value::as_bool).unwrap_or(false)),
        Input::Choice(options) => Slot::Choice(options.iter().position(|(v, _)| value.and_then(Value::as_str) == Some(v)).unwrap_or(0)),
        Input::Side => Slot::Choice(match value.and_then(Value::as_u64) {
            Some(2) => 1,
            _ => 0,
        }),
    }
}

/// A slot as the engine takes it.
fn slot_value(r: &Row, s: &Slot) -> Value {
    match (r.input, s) {
        (Input::Choice(options), Slot::Choice(i)) => options.get(*i).map_or(Value::Null, |(v, _)| Value::String((*v).into())),
        (Input::Side, Slot::Choice(i)) => json!(if *i == 1 { 2u64 } else { 1u64 }),
        (_, Slot::Number(v)) => json!(v),
        (_, Slot::Count(n)) => json!(n),
        (_, Slot::Toggle(b)) => Value::Bool(*b),
        (_, Slot::Choice(_)) => Value::Null,
    }
}

/// One tool of the picker: the design's tool, as the dropdown shows it.
pub(crate) struct ToolOpt {
    pub(crate) name: String,
    pub(crate) label: String,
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
            ToolOpt { name: t.name.clone(), label }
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
/// the catalogs, the Tool Database's own words.
fn tool_kind_names(kinds: &[ToolKind]) -> String {
    let names: Vec<&str> = kinds.iter().map(|k| solidcraft_ui_text::tr_by_id(crate::routing_tools_panel::kind_key(*k))).collect();
    names.join(", ")
}

/// The form a ribbon click opens, on the engine's defaults.
pub fn start(_app: &SolveApp, id: &str) -> Option<(DialogKind, Vec<SelInput>)> {
    let def = def_of_command(id)?;
    Some((DialogKind::RoutingToolpath(RoutingToolpath::fresh(def)), inputs_for(def)))
}

/// The form editing a toolpath opens on: its definition's keys are the commands' keys. `None`
/// when the design holds no such toolpath, or it is not one the toolpath dialogs make. This is the
/// entry point the Toolpaths folder (P6.2) and panel (P6.3) open Edit with.
pub fn edit(app: &SolveApp, toolpath_id: u64) -> Option<(DialogKind, Vec<SelInput>)> {
    let routing = app.session.doc.routing.as_ref()?;
    let tp = routing.job.toolpaths.iter().find(|t| t.id.0 == toolpath_id)?;
    let def = def_of_kind(&tp.kind)?;
    let mut held = serde_json::to_value(&tp.kind).ok()?;
    // `material_side` rides on the toolpath's definition, not among the kind's serialized fields:
    // the form opens on the side the toolpath holds.
    if let Some(obj) = held.as_object_mut() {
        obj.insert("material_side".into(), json!(if tp.side.is_one() { 1u64 } else { 2u64 }));
    }
    let mut s = RoutingToolpath::from_def(def, &held, tp.id.0, &tp.name);
    // The toolpath holds the tool it cut with, by the library name it came from: the picker
    // opens on that tool when the design still has it. When it does not (the tool was deleted or
    // renamed), the picker leads with the toolpath's own tool, chosen, and OK keeps it — it never
    // falls back on another tool.
    let own = tp.kind.tool();
    let held_name = own.library_name.as_deref();
    match tool_options(app, def).iter().position(|t| held_name.is_some_and(|n| t.name.eq_ignore_ascii_case(n))) {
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
        let held_clear = held.get("clear_tool").filter(|c| c.is_object());
        let held_clear_name =
            held_clear.and_then(|c| c.get("library_name").and_then(Value::as_str).or_else(|| c.get("name").and_then(Value::as_str)));
        match (held_clear, clear_tool_options(app).iter().position(|t| held_clear_name.is_some_and(|n| t.name.eq_ignore_ascii_case(n)))) {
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
    // The pick box opens on the toolpath's own sources, so the form shows what it cuts.
    s.held_picks = held_picks(app, &tp.sources);
    let mut inputs = inputs_for(def);
    if let Some(input) = inputs.first_mut() {
        input.items = s.held_picks.clone();
    }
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
            SourceRef::Profiles { sketch, loops } => {
                let Some(ss) = model.sketch(*sketch) else { return Vec::new() };
                if loops.is_empty() {
                    out.extend((0..ss.profiles.len()).map(|index| Sel::Profile { sketch: *sketch, index }));
                    continue;
                }
                for curves in loops {
                    let Some(index) = ss.profiles.iter().position(|p| &p.outer_curves == curves) else { return Vec::new() };
                    out.push(Sel::Profile { sketch: *sketch, index });
                }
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

/// Opens the Edit form for a toolpath — the Toolpaths folder's double-click and row menu (P6.2):
/// the toolpath's kind's form on its own parameters. False when the design holds no such
/// toolpath, or it is not one the toolpath dialogs make.
pub fn open_edit(app: &mut SolveApp, toolpath_id: u64) -> bool {
    let Some((kind, inputs)) = edit(app, toolpath_id) else {
        return false;
    };
    app.dialog = Some(crate::dialogs::Dialog::new(kind, inputs));
    true
}

/// The sources' pick box: many picks, the kind's own geometry.
fn inputs_for(def: &KindDef) -> Vec<SelInput> {
    let (label, accept) = match def.source {
        Source::Profiles => ("ui.profiles", selection::PROFILES),
        Source::Curves => ("ui.curves", selection::CURVES),
        Source::Circles => ("ui.profiles", selection::PROFILES | selection::CURVES),
        // One body — a 3D kind cuts one model.
        Source::Body => return vec![SelInput::new("ui.bodies", selection::BODIES, false)],
        // A canvas has no view pick: the picture's drop-down is the source.
        Source::Canvas => return Vec::new(),
    };
    vec![SelInput::new(label, accept, true)]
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
    let units = app.session.doc.routing.as_ref().map_or_default(|r| r.setup.job.as_ref().map_or_default(|j| j.units));
    let decimals = app.preferences.length_decimals;
    let options = tool_options(app, def);
    // A kept tool (the toolpath's own, which the design no longer holds) leads the picker.
    let kept_label = s.kept_tool.as_ref().map(|name| tr!("routing.2d.kept_tool", name = name.as_str()));
    let labels: Vec<&str> = kept_label.iter().map(String::as_str).chain(options.iter().map(|o| o.label.as_str())).collect();
    // The clearing picker's options, when the kind has one: "none" (the V-bit alone) leads, then
    // the design's flat end mills (or bull noses). With none in the design, only "none" shows —
    // which is a cutting choice (the V-bit alone), not a missing tool.
    let clear_opts = def.clear.then(|| clear_tool_options(app));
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
    let canvas_labels: Vec<&str> = canvas_opts
        .as_ref()
        .map(|opts| std::iter::once(tr!("routing.vcarve.none")).chain(opts.iter().map(|(_, name)| name.as_str())).collect())
        .unwrap_or_default();
    // Which rows show, and each row's choice labels and target, worked out before the loop:
    // `shown` reads the slots the loop borrows, and a field's labels and target must outlive it.
    let shown: Vec<bool> = flat_rows(def).map(|r| s.shown(app, r)).collect();
    let row_choices: Vec<Vec<&str>> = flat_rows(def)
        .map(|r| match r.input {
            Input::Choice(o) => o.iter().map(|(_, key)| tr(*key)).collect(),
            Input::Side => vec![tr!("routing.2d.side_one"), tr!("routing.2d.side_two")],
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
        let field = match (r.input, slot) {
            (Input::Length(a, b), Slot::Number(v)) => Field::numeric(r.key, Numeric::BoundedLength(label, v, unit_name(units), decimals, a..=b, 0.5)),
            (Input::Signed(a, b), Slot::Number(v)) => Field::numeric(r.key, Numeric::BoundedLength(label, v, unit_name(units), decimals, a..=b, 0.5)),
            (Input::Angle(a, b), Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, a..=b, 0.5, "°")),
            (Input::Seconds, Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, 0.0..=600.0, 0.5, " s")),
            (Input::Count(a, b), Slot::Count(n)) => Field::numeric(r.key, Numeric::Unsigned(label, n, a..=b, 1.0, "")),
            (Input::Ratio(a, b), Slot::Number(v)) => Field::numeric(r.key, Numeric::Number(label, v, a..=b, 0.05, "")),
            (Input::Toggle, Slot::Toggle(b)) => Field::toggle(r.key, label, b),
            (Input::Choice(_), Slot::Choice(c)) => Field::choice(r.key, label, c, choices),
            (Input::Side, Slot::Choice(c)) => Field::choice(r.key, label, c, choices),
            _ => continue,
        };
        if let Some(bucket) = sec_of.get(i).and_then(|si| buckets.get_mut(*si)) {
            bucket.push(field.target(target));
            // A row's help line stands under its field, in the same section.
            if let (Some(help), Some((id, target))) = (r.help, helps.get(i).and_then(|h| h.as_ref())) {
                bucket.push(Field::hint(id, tr(help)).target(target));
            }
        }
    }
    // The name leads the form, then the picker, then the sections. The picker's `&mut s.tool` and the
    // name's `&mut s.name` are taken once every read of the form is done, so no borrow overlaps.
    let mut fields = vec![Field::text("name", tr!("routing.2d.name"), &mut s.name, "").target("dialog:routing_2d:name")];
    let no_tool;
    if labels.is_empty() {
        no_tool = tr!("routing.2d.no_tool", kinds = tool_kind_names(def.accepts()).as_str());
        fields.push(Field::hint("routing_2d_no_tool", &no_tool).target("dialog:routing_2d:tool"));
    } else {
        fields.push(Field::choice("tool", tr!("routing.2d.tool"), &mut s.tool, &labels).target("dialog:routing_2d:tool"));
    }
    if def.clear {
        fields
            .push(Field::choice("clear_tool", tr!("routing.vcarve.clear_tool"), &mut s.clear, &clear_labels).target("dialog:routing_2d:clear_tool"));
    }
    if canvas_opts.is_some() {
        fields.push(Field::choice("canvas", tr!("routing.3d.picture"), &mut s.canvas, &canvas_labels).target("dialog:routing_2d:canvas"));
    }
    if def.preview_toggle {
        // The 3D kinds compute nothing until this is on: their computes are slow, and the dialog
        // opens without previewing.
        fields.push(Field::toggle("preview", tr!("routing.3d.preview"), &mut s.preview).target("dialog:routing_2d:preview"));
    }
    for (sec, children) in def.sections.iter().zip(buckets) {
        if !children.is_empty() {
            fields.push(Field::section(sec.id, tr(sec.label), true, children));
        }
    }
    host.show(fields);
}

/// The commands OK runs, and the live preview runs on a scratch copy: the kind's command, and
/// `paths` for the same toolpath — its id when editing, and the id the create will take (the
/// design's next one, which the scratch copy gives it) when making a new one. The result lands
/// in the session's shared cache, which [`crate::routing_overlay`] reads back to draw the
/// preview. Missing tool or sources are left out, not made up: the engine refuses the create
/// with its own reason, and OK stays enabled (plan §5.4, 3.6).
pub fn commands(app: &SolveApp, s: &RoutingToolpath, picks: &[Sel]) -> Result<Vec<(String, Value)>, String> {
    let mut p = s.params(app)?;
    // An edit whose picks are still the toolpath's own sends none: the toolpath keeps them as
    // they are held (a whole-sketch source stays one).
    let sources = if s.id.is_some() && picks == s.held_picks.as_slice() { Vec::new() } else { sources_json(app, s, picks) };
    if !sources.is_empty() {
        p.insert("sources".into(), Value::Array(sources));
    }
    // The toolpath the create makes takes the design's next id on the scratch copy; `paths` runs
    // after the kind command, so the id is already its toolpath's.
    let key = s.id.unwrap_or(app.session.doc.next_id);
    Ok(vec![(s.def.command.to_string(), Value::Object(p)), (PATHS.to_string(), json!({"toolpath": key}))])
}

/// The picks as the command's `sources`: profile picks become the curve ids bounding each one's
/// outer loop, curve picks their curve ids, grouped per sketch the way `SourceRef` holds them. A
/// pick the design can no longer resolve is left out; the engine's own `check_found` refuses a
/// source that is lost. A 3D kind's source is one body or one canvas: the picture's drop-down
/// takes precedence over the body pick (a canvas source is the picture as a relief), and a body
/// pick becomes `{"type": "body", "name": …}`.
fn sources_json(app: &SolveApp, s: &RoutingToolpath, picks: &[Sel]) -> Vec<Value> {
    let def = s.def;
    if matches!(def.source, Source::Body | Source::Canvas) {
        let mut out = Vec::new();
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
        return out;
    }
    let mut loops: Vec<(u64, Vec<Vec<String>>)> = Vec::new();
    let mut curves: Vec<(u64, Vec<String>)> = Vec::new();
    let add_loop =
        |by_sketch: &mut Vec<(u64, Vec<Vec<String>>)>, sketch: u64, ids: Vec<String>| match by_sketch.iter_mut().find(|(s, _)| *s == sketch) {
            Some((_, ls)) => ls.push(ids),
            None => by_sketch.push((sketch, vec![ids])),
        };
    let add_curve = |by_sketch: &mut Vec<(u64, Vec<String>)>, sketch: u64, id: String| match by_sketch.iter_mut().find(|(s, _)| *s == sketch) {
        Some((_, cs)) => cs.push(id),
        None => by_sketch.push((sketch, vec![id])),
    };
    for sel in picks {
        match sel {
            Sel::Profile { sketch, index } if matches!(def.source, Source::Profiles | Source::Circles) => {
                let ids = app.session.model.state().sketch(*sketch).and_then(|ss| ss.profiles.get(*index)).map(|pr| pr.outer_curves.clone());
                if let Some(ids) = ids
                    && !ids.is_empty()
                {
                    add_loop(&mut loops, *sketch, ids);
                }
            }
            Sel::SketchCurve { id, sketch } if matches!(def.source, Source::Curves | Source::Circles) => {
                let Some(sketch) = sketch.or(app.session.active_sketch) else { continue };
                add_curve(&mut curves, sketch, id.clone());
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for (sketch, loops) in loops {
        out.push(json!({"type": "profiles", "sketch": sketch, "loops": loops}));
    }
    for (sketch, curves) in curves {
        out.push(json!({"type": "curves", "sketch": sketch, "curves": curves}));
    }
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

    /// A job with tools of each kind and a sketch holding one rectangle at (10, 10) to (50, 20),
    /// and the sketch's id.
    fn routed() -> (Harness, u64) {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Bit", "kind": "end_mill", "diameter": 6.35})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "V", "kind": "v_bit", "diameter": 6.35, "angle_deg": 60.0})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Drill", "kind": "drill", "diameter": 3.175})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "TM", "kind": "thread_mill", "diameter": 6.35})).unwrap();
        h.app
            .session
            .execute("routing.tool.add", &json!({"name": "Laser", "kind": "laser", "diameter": 0.1, "feed": 600.0, "power_pct": 100.0, "passes": 1}))
            .unwrap();
        let sketch = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Part"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.rectangle.two_point", &json!({"p0": [10, 10], "p1": [50, 20]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        (h, sketch)
    }

    /// A design tool's name that suits the kind, the first of the design's the engine accepts.
    fn tool_for(def: &KindDef) -> &'static str {
        let accepts = def.accepts();
        for name in ["Bit", "V", "Drill", "TM", "Laser"] {
            let kind = match name {
                "Bit" => ToolKind::EndMill,
                "V" => ToolKind::VBit,
                "Drill" => ToolKind::Drill,
                "Laser" => ToolKind::Laser,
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
            let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
            let made =
                h.app.session.execute(def.command, &json!({"tool": tool, "sources": sources})).unwrap_or_else(|e| panic!("{}: {e}", def.command));
            let held = made["toolpath"]["kind"].clone();
            let opened = RoutingToolpath::fresh(def).params(&h.app).unwrap();
            for (key, value) in &opened {
                if matches!(key.as_str(), "tool" | "name" | "id" | "type" | "material_side") {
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

    /// A laser toolpath's Edit opens the laser form filled in from the toolpath — P8.1 left it
    /// opening nothing: the bridges, order and length it holds are the form's, and the picker
    /// opens on the tool it cut with.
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
        // The form opens in the app, as the folder's Edit does (P6.2), and only the depth changes.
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
    }

    /// Review fix (P5.3a): an edit of a toolpath whose tool the design no longer holds (deleted in
    /// the Tool Database; the toolpath keeps its copy) keeps that tool. The picker leads with it,
    /// chosen, and OK sends no `tool`: the toolpath cuts on with its own Ø6.35 end mill, never
    /// the first of the design's tools (the Ø12 one). Picking a design tool swaps it, by choice.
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
        s.tool = 1;
        assert_eq!(s.params(&h.app).unwrap().get("tool"), Some(&json!("Wide")), "the design's tool, when picked");
    }

    /// Review fix (P5.3a): an edit's pick box opens on the toolpath's own sources, and OK with
    /// them untouched sends no `sources`: a whole-sketch source stays one. A changed pick sends
    /// the picks.
    #[test]
    fn an_edit_shows_its_sources_and_keeps_them_untouched() {
        let (mut h, sketch) = routed();
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let made = h.app.session.execute(PROFILE, &json!({"tool": "Bit", "sources": sources, "depth": 4.0})).unwrap();
        let id = made["toolpath"]["id"].as_u64().unwrap();
        let Some((DialogKind::RoutingToolpath(s), inputs)) = edit(&h.app, id) else { panic!("the toolpath opens") };
        let held = inputs[0].items.clone();
        assert_eq!(held, [Sel::Profile { sketch, index: 0 }]);
        let cmds = commands(&h.app, &s, &held).unwrap();
        assert!(cmds[0].1.get("sources").is_none(), "untouched: the held sources are kept: {:?}", cmds[0].1);
        let cmds = commands(&h.app, &s, &[]).unwrap();
        assert!(cmds[0].1.get("sources").is_none(), "nothing picked sends nothing either: {:?}", cmds[0].1);
        let made = h.app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Other"})).unwrap();
        let second = made["sketch"].as_u64().unwrap();
        h.app.session.execute("sketch.rectangle.two_point", &json!({"p0": [60, 10], "p1": [80, 20]})).unwrap();
        h.app.session.execute("sketch.finish", &json!({})).unwrap();
        let cmds = commands(&h.app, &s, &[Sel::Profile { sketch: second, index: 0 }]).unwrap();
        assert_eq!(cmds[0].1["sources"][0]["sketch"], json!(second), "a changed pick sends the picks");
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

    /// A form taller than the window opens at its top: the check's missing-sources refusal is
    /// guidance under the fields — the design has not failed, so nothing is to report — and it
    /// does not scroll the form away from its first rows. The scroll of a refusal into view
    /// (#8454) is for refusals that arrive while the form is in use, including one on OK.
    #[test]
    fn a_tall_form_opens_unscrolled_with_its_hint_not_an_issue() {
        let (mut h, _sketch) = routed();
        // A window the Thread Mill form does not fit, so its refusal sits under the fold.
        h.call("ui.resize", json!({"width": 1280, "height": 620}));
        h.app.start(THREAD_MILL);
        h.frames(3);
        h.frames_after_preview(3);
        // The refusal-into-view scroll is animated (#8454): let it finish, so a form that scrolls
        // does so all the way and the assertion below sees it.
        h.frames(30);
        let refused = h.app.preview.error.clone().unwrap_or_default();
        assert!(refused.contains("sources"), "the check refuses the missing sources: {refused:?}");
        assert!(handle_at("dialog:create_issue").is_none(), "missing sources is guidance: nothing to report");
        let viewport = rect_of("dialog:body:viewport").expect("the dialog's fields");
        let pitch = rect_of("dialog:routing_2d:pitch").expect("the form's first row");
        assert!(viewport.contains_rect(pitch), "the form opens at its top: {pitch:?} in {viewport:?}");
    }

    /// The picker lists only the tools the kind cuts with.
    #[test]
    fn the_picker_lists_only_suitable_tools() {
        let (h, _sketch) = routed();
        let profile = tool_options(&h.app, def_of_command(PROFILE).unwrap());
        assert_eq!(profile.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Bit"], "only the end mill");
        let chamfer = tool_options(&h.app, def_of_command(CHAMFER).unwrap());
        assert_eq!(chamfer.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["V"], "only the V-bit");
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
        let mut s = RoutingToolpath::fresh(def_of_command(PROFILE).unwrap());
        if let Some(Slot::Number(v)) = s.slots.get_mut(0) {
            *v = f64::NAN;
        }
        assert!(s.params(&h.app).is_err(), "NaN is refused before the command runs");
        for bad in [f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
            let mut s = RoutingToolpath::fresh(def_of_command(PROFILE).unwrap());
            if let Some(Slot::Number(v)) = s.slots.get_mut(0) {
                *v = bad;
            }
            let _ = s.params(&h.app);
            // The engine takes what the form sends and never panics on it.
            let _ = h.app.session.execute(PROFILE, &json!({"tool": "Bit", "sources": [{"type": "profiles", "sketch": sketch, "loops": []}], "depth": if bad.is_finite() { bad } else { 1.0 } }));
        }
    }
}
