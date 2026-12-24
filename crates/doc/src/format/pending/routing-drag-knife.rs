//! A tool can be a drag knife, `"kind": "drag_knife"`, with its blade's offset in
//! `"blade_offset"`, saved only when it isn't 0, so other tools keep their bytes. A toolpath can be a
//! drag knife's cut, `{"type": "drag_knife"}`, with `"depth"`, `"swivel_angle_deg"`, `"overcut"`,
//! `"passes"`, `"start_depth"` and `"order"`. No older design has either, so none needs a step. The
//! last release doesn't know them: a design with one fails to read its routing section there, and a
//! top-level section it can't read is left out whole, so the newer-file warning names all of
//! `routing`. Everything in it goes back into the file as it came when the design is saved.
