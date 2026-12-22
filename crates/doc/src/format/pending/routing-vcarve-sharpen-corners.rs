//! A V-carve or inlay toolpath's `"params"` gain `"sharpen_corners"` (bool) (CAMCarve/routing#74):
//! on, the carve is carried on into each outside corner, rising to the top at its point, so the
//! corner comes out sharp. Every older design reads it as off and carves as before; while it is
//! off it is left out of the toolpath's inputs, so older toolpaths stay up to date. The last
//! release ignores it and carves without sharpening.
