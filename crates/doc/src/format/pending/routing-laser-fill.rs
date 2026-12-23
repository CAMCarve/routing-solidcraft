//! A Laser Profile toolpath gains `"fill"` (`"none"`, `"hatch"` or `"cross_hatch"`),
//! `"fill_spacing"` and `"fill_angle_deg"`, `"fill_only"` (bool), `"overscan"` (mm) and
//! `"repeats"` (CAMCarve/routing#80). Every older design reads none, off, 0 and 1, and cuts as
//! before; while they are those values they are left out of the toolpath's inputs (the fill's
//! spacing and angle too while there is no fill), so older toolpaths stay up to date. The last
//! release ignores the new fields.
