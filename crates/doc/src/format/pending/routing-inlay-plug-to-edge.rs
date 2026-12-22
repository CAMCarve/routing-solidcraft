//! An inlay toolpath's `"inlay"` gains `"plug_to_edge"` (bool) (CAMCarve/routing#75): on, the
//! plug's background runs out to the edges of the job's material in place of the margin. Every
//! older design reads it as off and cuts as before; while it is off it is left out of the
//! toolpath's inputs, so older toolpaths stay up to date. The last release ignores it and clears
//! the margin's block.
