//! A toolpath can be a straight-sided inlay, `{"type": "straight_inlay"}`: `"inlay"` holds its
//! `"clearance"`, `"plug_height"`, `"margin"` and `"plug_to_edge"`, `"pocket"` a pocket's own
//! settings, and `"part"` which parts it cuts, as a V-carve inlay's does. No older design has one,
//! so none needs a step. The last release doesn't know the kind: a design with one fails to read
//! its routing section there, and a top-level section it can't read is left out whole, so the
//! newer-file warning names all of `routing`. Every toolpath, the setups and the tools are out of
//! the design while it is open, and go back into the file as they came when it is saved, so
//! nothing is lost.
