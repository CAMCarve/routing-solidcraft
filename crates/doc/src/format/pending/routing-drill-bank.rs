//! A routing toolpath's `"kind"` may be a new one, `"drill_bank"`: rows of circles drilled by a head of
//! several drills, with Drilling's settings and the head's `"spindles"`, `"spacing"` and `"direction"`
//! (`"x_plus"`, `"x_minus"`, `"y_plus"` or `"y_minus"`). The design's copy of its machine may hold the
//! machine's head, `"drill_bank"`: those three, and `"offset_x"` and `"offset_y"` from the spindle. No
//! older design has either, and every older design loads and saves as before. The last release refuses
//! a design with such a toolpath, as it refuses any kind of toolpath it does not know, and drops a
//! machine's head.
