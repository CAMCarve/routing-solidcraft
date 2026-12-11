//! The CAM toolpath maths (docs/layers.md §1, "Open maths"): maths on plain 2D loops, segments
//! and depths that the kernel and any application may call directly, with no body, no topology
//! and no kernel error. Ported from Carvepath (`CAMCarve/carvepath`, `crates/engine`), whose
//! tests are the oracle; each module's header names the upstream items it came from and what
//! changed.
//!
//! The pieces: [`signed_area`] and [`Region`] (filled areas on closed polylines), [`ramp_closed`],
//! [`ramp_open`] and [`ramp_loop`] (entering a cut at depth), [`layer_step`] and [`pass_depths`]
//! (splitting a depth into passes), and [`flatten`] with [`chain_paths`] and [`chain_loop`]
//! (segments to polylines, polylines to paths).
#![forbid(unsafe_code)]

mod curve;
mod depth;
mod ramp;
mod region;

pub use curve::{chain_loop, chain_paths, flatten, ChainError, Path};
pub use depth::pass_depths;
pub use ramp::{layer_step, ramp_closed, ramp_loop, ramp_open};
pub use region::{signed_area, Region};
