//! A toolpath can be sketch carving, `{"type": "sketch_carve"}`, with `"depth"`, `"length"`,
//! `"spacing"`, `"wander"`, `"layers"`, `"hatch"` (`"none"` or `"across"`), `"hatch_length"`,
//! `"hatch_spacing"`, `"hatch_angle_deg"`, `"spread"`, `"seed"` (a whole number), `"start_depth"` and
//! `"order"`. No older design has one, so none needs a step. The last release doesn't know the
//! kind: a design with one fails to read its routing section there, and a top-level section it
//! can't read is left out whole, so the newer-file warning names all of `routing`. Every toolpath,
//! the setups and the tools are out of the design while it is open, and go back into the file as
//! they came when it is saved, so nothing is lost.
