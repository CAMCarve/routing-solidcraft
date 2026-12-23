//! A Fluting toolpath gains `"ramp_by"` (`"length"` or `"percent"`) and `"ramp_pct"` (each ramp
//! as that percentage of its line's own length) (CAMCarve/routing#77). Every older design reads
//! `"ramp_by"` as `"length"` and cuts as before; while it is, it is left out of the toolpath's
//! inputs, and `"ramp_pct"` too, so older toolpaths stay up to date. The last release ignores the
//! new fields and ramps by the length.
