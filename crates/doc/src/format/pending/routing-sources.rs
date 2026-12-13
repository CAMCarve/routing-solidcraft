//! Toolpaths can save the sources they cut: `"sources"` on each toolpath definition, persistent
//! references to what the toolpath cuts (decision D2) — a sketch's feature id with the curve ids of
//! each picked profile, picked curves themselves by id, or a body by its name, with `"seen_pieces"`
//! naming the split pieces a body source has already answered for (skipped when empty, and read
//! only by this release), or a canvas by its id (`{"type": "canvas", "canvas": <id>}`, the
//! picture an image toolpath cuts). References are
//! identity data only: what they name now is worked out when the design is evaluated
//! (`crate::routing_follow`), and never saved. An older toolpath has no `"sources"` and needs no
//! step: the field is skipped when empty, so such a design saves the same bytes. The last release
//! opens a design with one with the newer-file warning and builds what it can read; the field is
//! left out whole and goes back into the file as it came when the design is saved, and a field
//! inside it the last release doesn't know is noticed by comparing the file with what was read,
//! and kept the same way.