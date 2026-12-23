//! A Quick Engrave toolpath gains `"pass_count"` (whole number, 1 to 50: how many times the tool
//! goes over the whole pattern, each time at the same depth) and `"nose_cone"` (bool: the cutter
//! runs in a spring-loaded nose cone, standing the depth out of it), `"diamond_drag"` (bool: a
//! spring-loaded diamond V-bit scratches the lines with the spindle off) with `"drag_pressure"`
//! (mm, the spring's pre-load: how far the tip goes below the top), and its `"fill"` may be
//! `"cross_hatch"` (the raster's lines and a second set at 90 degrees) (CAMCarve/routing#76).
//! Every older design reads them as 1 pass, no nose cone, no diamond drag and its own fill, and
//! cuts as before;
//! while they are those values they are left out of the toolpath's inputs, so older toolpaths stay
//! up to date. The last release ignores the new fields; a design whose fill is `"cross_hatch"`
//! does not open in it.
