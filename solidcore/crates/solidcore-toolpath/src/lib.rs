//! The CAM toolpath maths (docs/layers.md §1, "Open maths"): maths on plain 2D loops, segments and
//! depths that the kernel and any application may call directly, with no body, no topology and no
//! kernel error.
//!
//! The pieces: [`signed_area`] and [`Region`] (filled areas on closed polylines), [`inked_regions`]
//! with [`SketchProfile`] (the sketch's profiles to the regions they ink), [`inset`] and
//! [`side_loops`] (the 2D offset and the side of a region a cut is on), [`ramp_closed`],
//! [`ramp_open`] and [`ramp_loop`] (entering a cut at depth), [`layer_step`] and [`pass_depths`]
//! (splitting a depth into passes), [`flatten`] with [`chain_paths`] and [`chain_loop`]
//! (segments to polylines, polylines to paths), [`simplify`] (dropping the points a chord
//! covers), [`Direction`] and [`orient`] (which way round a cut), [`TabShape`] with
//! [`tab_centres`], [`tab_intervals`] and [`apply_tabs`] / [`apply_ramped_tabs`] (holding tabs
//! on a closed loop), [`Piece`] with [`raster_paths`], [`stay_down`], [`start_nearest`] and
//! [`link_stays_in`] (clearing a pocket), [`profile`] and [`pocket`] (the two operations, each
//! returning a [`Toolpath`] of [`Pass`]es of [`Move`]s), [`laser_profile`] with [`LaserSpec`]
//! (the laser: the same geometry, tabs becoming bridges), [`drill`] with [`DrillSpec`] (peck
//! drilling), [`quick_engrave`] with [`Fill`] and [`cut_width`] (engraving and fill), [`flute`]
//! with [`FluteRamp`] (fluting ramps), [`thread_mill`] with [`ThreadSpec`] (helical thread
//! paths), [`sketch_circles`] (the sketch's circles), [`vcarve_regions`] with [`VCarveSpec`] and [`VCarveResult`] (the
//! V-carve, its depth from the medial axis — [`max_inscribed_radius`] is the one radius the
//! axis gives), [`chamfer`] with [`chamfer_depth`], [`ChamferSpec`] and [`VBitSpec`], [`prism`]
//! with [`PrismSpec`], [`inlay`] with [`InlaySpec`] and [`inlay_male_regions`] (the pocket and
//! the plug), [`joined_by_travel`] (passes to the one line the machine draws),
//! [`with_direction_ticks`] (direction ticks to draw into a pass), [`fit_arc`] (the longest arc
//! on a run of points, its G2/G3 way from the turning sense) with [`arc_offsets`] (the arc's I
//! and J, the centre from the start) and [`straight_down`] (whether a move goes straight down,
//! the writer's plunge), [`simplify_indices`] with
//! [`dist_to_segment`] (the indices a chord covers, and the point-to-segment distance),
//! [`distance_to_loops`], and the 3D pieces: [`Cutter`] with [`CutterShape`] (a cutter's exact
//! profile), [`Heightmap`] with [`ReliefSource`] and [`GridSpec`] (a model sampled from above,
//! its border and its compensation for the cutter), [`roughing`] and [`finishing`] (3D roughing
//! and finishing on a height map, [`contours`] and [`level_regions`] its levels), [`ImageRelief`]
//! with [`Gray`] and [`ImagePlace`] (an image as a relief), and [`photo_vcarve`] with
//! [`PhotoSpec`] (Photo V-carve); and [`estimate`] with [`Estimate`], [`DwellWord`] and
//! [`duration_text`] (how long a G-code program runs), with [`Toolpath::cut_length`].
#![forbid(unsafe_code)]

// The OB lettering fixture: the crate's own tests use it, and the applications' tests reach it
// through the `test-support` feature (never a release build), so the V-carve programs they write
// are checked on the same lettering as the maths.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod ob;

mod arcs;
mod chamfer;
mod copies;
mod corners;
mod curve;
mod cutter;
mod depth;
mod display;
mod drag_knife;
mod drill;
mod drill_bank;
mod engrave;
mod estimate;
mod flute;
mod heightmap;
mod image;
mod inlay;
mod keyhole;
mod laser;
mod laser_picture;
mod lead;
mod medial;
mod merged;
mod moulding;
mod offset;
mod on_curve;
mod on_top;
mod order;
mod passes;
mod pocket;
mod prism;
mod profile;
mod ramp;
mod region;
mod relief;
mod rest;
mod rounding;
mod sketch_carve;
mod straight_inlay;
mod strokes;
mod tabs;
mod texture;
mod thread;
mod toolpath;
mod turn;
mod vcarve;

pub use arcs::{
    arc_offsets, arc_writes_whole, fit_arc, ARC_MAX_RADIUS_MM, ARC_MIN_STEPS, ARC_RADII_AGREE_MM,
    ARC_TOLERANCE_MM,
};
pub use chamfer::{
    ball_chamfer, chamfer, chamfer_depth, BallChamferSpec, ChamferError, ChamferSpec, LineAt,
    VBitError, VBitSpec, MAX_BALL_PASSES, MAX_OVERCUT,
};
pub use copies::CopyGrid;
pub use curve::{
    chain_loop, chain_paths, dist_to_segment, flatten, simplify, simplify_indices, ChainError, Path,
};
pub use cutter::{Cutter, CutterError, CutterShape};
pub use depth::{depths_of, pass_depths, Passes, PassesError};
pub use display::{display_segments, Segment, Stroke};
pub use drag_knife::{drag_knife, DragKnifeError, DragKnifeSpec, MAX_DRAG_PASSES};
pub use drill::{drill, DrillError, DrillSpec, MAX_RETRACT_GAP, RETRACT_GAP};
pub use drill_bank::{
    bank_plan, drill_bank, BankDir, BankPlan, DrillBankError, DrillBankSpec, BANK_SPINDLES,
    MAX_BANK_SPACING,
};
pub use engrave::{cut_width, quick_engrave, EngraveError, EngraveSpec, Fill, MAX_ENGRAVE_PASSES};
pub use estimate::{duration_text, estimate, DwellWord, Estimate, EstimateError, RAPID};
pub use flute::{flute, FluteError, FluteRamp, FluteSpec};
pub use heightmap::{
    GridSpec, Heightmap, MapError, ReliefError, ReliefSource, MAX_PROJECTED_MOVES, MAX_SAMPLES,
};
pub use image::{
    photo_vcarve, Gray, ImageError, ImagePlace, ImageRelief, LineDir, PhotoSpec, MAX_PHOTO_POINTS,
};
pub use inlay::{
    inlay, inlay_male_regions, inlay_male_regions_to, inlay_plug_shift, inlay_sheet_gap,
    InlayError, InlaySpec, INLAY_PLUG_GAP,
};
pub use keyhole::{keyhole, KeyholeError, KeyholeSpec, MAX_SLOT_LENGTH};
pub use laser::{
    laser_dark, laser_profile, LaserError, LaserFill, LaserSpec, PassOrder, LASER_DARK_Z,
    MAX_REPEATS,
};
pub use laser_picture::{
    laser_picture, LaserPictureError, LaserPictureSpec, Shading, MAX_PICTURE_DOTS,
    MAX_PICTURE_MOVES, MAX_PICTURE_OVERSCAN, MIN_PICTURE_SPACING,
};
pub use lead::{LeadShape, LeadSpec};
pub use medial::{max_inscribed_radius, TriangulationError};
pub use merged::{merged_order, MergedPiece, MAX_ORDERED_PIECES};
pub use moulding::{
    moulding_finish, moulding_map, moulding_section, past_foot, MouldingError, MouldingSide,
    MouldingSpec, Rail, Section, MAX_MOULDING_PASSES,
};
pub use offset::{concentric_loops, inset, side_loops, Side, ToolSpec};
pub use on_curve::{
    crossings, evenly_placed, length_on_rings, nearest_place, off_rings, path_off_rings, place_at,
    polyline, within_ring, Place,
};
pub use on_top::{boxes_overlap, OnTop};
pub use order::{cutting_order, order_circles, order_paths, order_regions, CutOrder, Stop};
pub use passes::{joined_by_travel, ticks_along, with_direction_ticks, Tick};
pub use pocket::{
    link_stays_in, pocket, pocket_after, pocket_tools, raster_paths, region_loops_contain,
    start_nearest, stay_down, EdgePass, Piece, PocketError, PocketSpec, PocketStyle,
};
pub use prism::{prism, PrismError, PrismSpec};
pub use profile::{
    orient, profile, profile_lines, Direction, OpenSide, ProfileError, ProfileSpec, StartAt,
};
pub use ramp::{
    back_and_forth, layer_step, ramp_angle, ramp_closed, ramp_loop, ramp_open, spiral, RampShape,
};
pub use region::{
    distance_to_loops, inked_profiles, inked_regions, narrowest_gap, signed_area, sketch_circles,
    Region, SketchProfile,
};
pub use relief::{
    contours, finishing, finishing_tools, finishing_tools_until, level_regions, outline_of,
    roughing, roughing_until, Bounds, FinishPattern, FinishSpec, RasterDir, ReliefOpError,
    RoughPattern, RoughSpec,
};
pub use rounding::{rounding, RoundingError, RoundingSpec, Turning, MAX_TURNS};
pub use sketch_carve::{
    sketch_carve, Hatch, SketchError, SketchSpec, MAX_SKETCH_LAYERS, MAX_SKETCH_MOVES,
    MAX_SKETCH_STROKES,
};
pub use straight_inlay::{straight_inlay, StraightInlay, StraightInlayError, StraightInlaySpec};
pub use tabs::{
    apply_ramped_tabs, apply_tabs, ring_length, tab_centres, tab_intervals, tab_slope, TabShape,
};
pub use texture::{
    cut_half_width, texture, TextureError, TextureSpec, MAX_STROKE_LENGTH, MAX_TEXTURE_MOVES,
    MAX_TEXTURE_STROKES,
};
pub use thread::{thread_mill, ThreadError, ThreadSpec, MAX_TOOL_POINTS};
pub use toolpath::{straight_down, Move, Pass, Toolpath};
pub use turn::TurnOver;
pub use vcarve::{vcarve_regions, Clearing, VCarveError, VCarveResult, VCarveSpec, VCarveStats};
