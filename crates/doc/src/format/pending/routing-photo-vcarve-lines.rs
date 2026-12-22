//! A Photo V-carve toolpath's `"direction"` gains `"angle"` and `"follow"`, beside two new
//! fields, `"line_angle_deg"` (degrees from X) and `"cross_hatch"` (bool) (CAMCarve/routing#79).
//! Grooves that follow a line take the line's `curves` as sources beside the canvas. Every older
//! design reads 0 and off, and cuts as before; while they are those values they are left out of
//! the toolpath's inputs, so older toolpaths stay up to date. The last release refuses a design
//! that uses `"angle"` or `"follow"`, as it refuses any direction it does not know.
