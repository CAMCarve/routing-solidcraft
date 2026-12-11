//! The CAM toolpath maths (docs/layers.md §1, "Open maths"): maths on plain 2D loops, segments
//! and depths that the kernel and any application may call directly, with no body, no topology
//! and no kernel error. Ported from Carvepath (`CAMCarve/carvepath`, `crates/engine`), whose
//! tests are the oracle; each module's header names the upstream items it came from and what
//! changed.
//!
//! The pieces: [`signed_area`] and [`Region`] (filled areas on closed polylines), [`ramp_closed`],
//! [`ramp_open`] and [`ramp_loop`] (entering a cut at depth), [`layer_step`] and [`pass_depths`]
//! (splitting a depth into passes), [`flatten`] with [`chain_paths`] and [`chain_loop`]
//! (segments to polylines, polylines to paths), [`simplify`] (dropping the points a chord
//! covers), [`Direction`] and [`orient`] (which way round a cut), [`TabShape`] with
//! [`tab_centres`], [`tab_intervals`] and [`apply_tabs`] / [`apply_ramped_tabs`] (holding tabs
//! on a closed loop), [`Piece`] with [`raster_paths`], [`stay_down`], [`start_nearest`] and
//! [`link_stays_in`] (clearing a pocket), and [`joined_by_travel`] (passes to the one line the
//! machine draws).
#![forbid(unsafe_code)]

mod curve;
mod depth;
mod passes;
mod pocket;
mod profile;
mod ramp;
mod region;
mod tabs;

pub use curve::{chain_loop, chain_paths, flatten, simplify, ChainError, Path};
pub use depth::pass_depths;
pub use passes::joined_by_travel;
pub use pocket::{
    link_stays_in, raster_paths, region_loops_contain, start_nearest, stay_down, Piece,
};
pub use profile::{orient, Direction};
pub use ramp::{layer_step, ramp_closed, ramp_loop, ramp_open};
pub use region::{signed_area, Region};
pub use tabs::{
    apply_ramped_tabs, apply_tabs, ring_length, tab_centres, tab_intervals, tab_slope, TabShape,
};
