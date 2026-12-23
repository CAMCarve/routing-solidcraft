//! A drilling toolpath gains `"retract_gap"` and `"dwell_each_peck"` (bool, the dwell after every
//! peck as well as at the bottom). Every older design reads both as before (0.5 and false) and its
//! toolpaths keep the inputs they had, so they stay up to date; both are left out of the toolpath's
//! inputs while they are those values. The last release ignores the two fields and drills as
//! before.
