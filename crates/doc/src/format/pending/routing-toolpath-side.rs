//! A toolpath can save the face of the material it cuts: `"material_side": "two"` on a toolpath
//! definition of a double-sided job (plan §5.1; the decision of 2026-12-13) — not `"side"`,
//! which a profile's or chamfer's flattened parameters already save (inside, outside or on). Side 2 is drawn as
//! seen from above with side 1 up and turned over before it is computed. The field is skipped for
//! side 1, so a design with every toolpath on side 1 saves the same bytes and needs no step, and
//! a fingerprint taken before sides existed still matches. The last release opens a design with
//! one with the newer-file warning; the field is left out of what it reads, goes back into the
//! file as it came when the design is saved, and the toolpath is cut on side 1 there.
