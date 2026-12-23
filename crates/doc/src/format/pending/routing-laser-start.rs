//! A Laser Profile toolpath gains `"start_at"` (CAMCarve/routing#87): where each closed cut
//! starts, `"outline"` (where its outline does, as every laser cut has) or nearest a corner or
//! the middle of a side of its box (`"bottom"`, `"left"`, `"top_right"`, …), so a square
//! cut-out's lead starts along an edge, where it has room. Every older design reads it as
//! `"outline"` and cuts as before; while it is that value it is left out of the toolpath's
//! inputs, so older toolpaths stay up to date. The last release ignores it and starts each cut
//! where its outline does.
