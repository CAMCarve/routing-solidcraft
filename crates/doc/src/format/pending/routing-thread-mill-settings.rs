//! A Thread Mill toolpath gains `"fit_allowance"` (mm: the thread cut that much looser),
//! `"direction"` (`"climb"` or `"conventional"`), `"tool_points"` (a multi-point tool's thread
//! points) and `"clear_first"` (bool: a hole bored to the thread's minor diameter first)
//! (CAMCarve/routing#78). Every older design reads them as 0, climb, 1 and off, and mills as
//! before; while they are those values they are left out of the toolpath's inputs, so older
//! toolpaths stay up to date. The last release ignores the new fields.
