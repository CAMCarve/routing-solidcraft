//! A chamfer toolpath gains `"size_by"` (`"width"` or `"depth"`), `"depth"` (mm), `"overcut"`
//! (mm, deeper along the same face so the tip ends off the edge), `"line_at"` (`"bottom"`, the
//! chamfer as it always was, or `"top"`: the bevel starts at the line and runs down away from it)
//! and `"angle_deg"` (a ball nose's face angle from vertical) (CAMCarve/routing#73), and may hold
//! a ball-nose tool. Every older design reads them as before (width, no overcut, the line at the
//! bottom, a V-bit) and its toolpaths keep the inputs they had, so they stay up to date: the
//! settings are left out of the inputs while they are those values, and the depth and angle while
//! the chamfer does not read them. The last release ignores the new fields and cuts a chamfer
//! sized by its width with the line at the bottom; a ball-nose chamfer it refuses for its tool.
