//! A Profile or a Pocket saves how its depth is split into passes (CAMCarve/routing#71):
//! `"passes": "tool" | "count" | "last" | "each"` beside its other parameters, with `pass_count`,
//! `last_pass` (mm) and `pass_depths` (mm, a list) for the choice that reads them. A design
//! without them is cut by the tool's pass depth, as every one was before, and a toolpath computed
//! then is still up to date. No step is needed. The last release opens a design that has them with
//! the newer-file warning; the fields are left out of what it reads and go back into the file as
//! they came, and such a toolpath is cut by the tool's pass depth there.
