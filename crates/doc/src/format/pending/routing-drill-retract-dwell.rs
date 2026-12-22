//! A drilling toolpath gains `"retract_gap"` (mm, the short retract's lift and the gap above the
//! last peck the tool comes back down to, upstream's fixed 0.5 until now) and `"dwell_each_peck"`
//! (bool, the dwell after every peck as well as at the bottom) (CAMCarve/routing#72). Every older
//! design reads both as before (0.5 and false) and its toolpaths keep the inputs they had, so they
//! stay up to date; both are left out of the toolpath's inputs while they are those values. The
//! last release ignores the two fields and drills as before.
