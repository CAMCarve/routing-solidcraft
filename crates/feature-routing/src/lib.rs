//! The Routing job model: what a design carries about a CNC routing job, as data.
//!
//! The setups (material, datum, machine, controller), the tools with their cutting data, the tool
//! library and the design's snapshot of it, every operation's parameters with their defaults and
//! limits, and the toolpath list in cutting order. This crate keeps the choices; the toolpath maths
//! is `solidcore-toolpath`'s, the commands that run them are `engine-routing`'s, and the document
//! that stores them is `doc`'s (layer rule: `solidcore/docs/layers.md`).
//!
//! The crate holds two `Side` types: [`setup::Side`], which face of the material a toolpath cuts,
//! and [`ops::Side`], which side of a region a cut runs on. Both are used qualified; their modules
//! are public for that, the rest re-export flat.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod checks;
pub mod compute;
mod copies;
pub mod display;
mod drill_bank;
mod export;
mod fingerprint;
mod gcode;
mod image;
mod job;
mod laser;
mod library;
mod machine;
mod material;
mod merge;
mod moulding;
pub mod ops;
pub mod paths;
mod relief;
mod rounding;
pub mod setup;
mod source;
pub mod starter_ids;
mod tool;

pub use checks::{Check, toolpath_checks, what_changed};
pub use copies::{Copies, MAX_COPIES};
pub use drill_bank::{DrillBankParams, DrillHead, HeadDirection, MachineHead};
pub use export::{ExportFile, Split, export_files, export_merged, file_plan, place, require_job};
pub use fingerprint::{FINGERPRINT_HEX_LEN, Fingerprint, is_fingerprint};
pub use gcode::{Op, check_against, check_tools, estimate_ops, job_gcode, job_gcode_notes, job_gcode_post, laser_gcode};
pub use image::{ImagePlace, ImageRelief, LineDir, PhotoParams};
pub use job::{InlayPart, Job, Kind, ToolpathDef, ToolpathId, job_tools, moved_before};
pub use laser::{LaserFill, LaserParams, LaserPictureParams, LaserSetup, PassOrder, PictureShading, laser_tool};
pub use library::{
    CutMaterial, Cutting, CuttingFit, Geometry, Group, LibTool, Library, MachineKey, Number, NumberClash, ToolSnapshot, VERSION, check_tool,
    feeds_for_job, job_context, number_clash, starter,
};
pub use machine::{MACHINES_FILE, MACHINES_VERSION, MAX_MACHINES, Machine, Machines, starter_machines};
pub use material::{
    JobMaterial, LaserUse, MATERIALS_FILE, MATERIALS_VERSION, MAX_MATERIALS, Material, MaterialCategory, Materials, MaterialsMerged,
    starter_materials,
};
pub use merge::{Merge, MergeOrder, Run, cannot_merge};
pub use moulding::{MouldingParams, MouldingSide};
pub use ops::{
    After, ChamferLine, ChamferParams, ChamferSize, CutOrder, Direction, DragKnifeParams, DrillParams, EdgePass, EngraveParams, Fill, FluteParams,
    FluteRamp, INLAY_PLUG_GAP, InlayParams, KeyholeParams, Lead, OpenSide, PassesBy, PocketParams, PocketStyle, PrismParams, ProfileParams, RampBy,
    RampStyle, Side, SketchHatch, SketchParams, StartAt, StraightInlayParams, TabShape, TextureParams, ThreadParams, VCarveParams,
};
pub use paths::{KEPT_PER_TOOLPATH, Regenerated, Regeneration, RoutingPaths};
pub use relief::{Boundary, DepthOrder, FinishParams, FinishPattern, RasterDir, ReliefSource, RoughParams, RoughPattern};
pub use rounding::{MachineRotary, RotaryWord, RoundingParams};
pub use setup::{
    Comment, Datum, Dialect, Flip, JobSetup, JobType, JobUnits, MachineSetup, ModelPosition, Pause, Post, Resolution, Setup, SpindleStart, Syntax,
    ToolChange, Units, ZZero,
};
pub use source::{CanvasId, CurvePoint, MAX_CURVES_PER_LOOP, MAX_LOOPS, MAX_POINTS, PickedSide, SidedPick, SourceRef};
pub use tool::{MAX_STEPOVER, MIN_STEPOVER, Tool, ToolKind};
// The toolpath types the writer's API is made of (Op carries a Toolpath, Syntax a DwellWord,
// estimate_ops an Estimate) and the duration's wording, for a caller that shows an estimate's time
// without naming solidcore; the side-2 turn-over, for a caller that keeps what it drew by it.
pub use solidcore_toolpath::{
    BANK_SPINDLES, DwellWord, Estimate, Move, OnTop, Pass, Segment, Stroke, Tick, Toolpath, TurnOver, boxes_overlap, duration_text, nearest_place,
    place_at, polyline, ticks_along,
};

/// Why the model refused a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingError(pub String);

impl std::fmt::Display for RoutingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RoutingError {}

pub(crate) fn err<T>(m: impl Into<String>) -> Result<T, RoutingError> {
    Err(RoutingError(m.into()))
}
