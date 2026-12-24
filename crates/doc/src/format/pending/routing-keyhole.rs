//! A tool can be a keyhole bit, `"kind": "keyhole"`, with its neck's diameter in
//! `"neck_diameter"`, saved only when it isn't 0. A toolpath can be keyhole slots,
//! `{"type": "keyhole_slot"}`, with `"depth"`, `"length"`, `"angle_deg"`, `"start_depth"` and
//! `"order"`. No older design has either, so none needs a step, and every other tool saves the
//! bytes it did. The last release doesn't know the kinds: a design with one fails to read its
//! routing section there, and a top-level section it can't read is left out whole, so the
//! newer-file warning names all of `routing`. Every toolpath, the setups and the tools are out of
//! the design while it is open, and go back into the file as they came when it is saved, so
//! nothing is lost.
