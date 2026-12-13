//! A toolpath can be turned off: `"enabled": false` on its toolpath definition. An off toolpath
//! stays in the design and computes as before, but the G-code export leaves it out. The field is
//! saved only when false, so a design whose toolpaths are all on (every older design) saves the
//! same bytes and needs no step. The last release opens a design with an off toolpath with the
//! newer-file warning; it reads the toolpath as on (it does not know the field), keeps the field
//! as it came, and writes it back when the design is saved.
