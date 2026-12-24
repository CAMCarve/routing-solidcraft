//! A toolpath can save the copies it cuts of itself: `"copies": {"columns", "rows", "spacing_x",
//! "spacing_y"}` on a toolpath definition, the original counted among them. The field is skipped
//! when there is only the original, so a design without copies saves the same bytes and needs no
//! step, and a fingerprint taken before copies existed still matches. The last release opens a
//! design with one with the newer-file warning; the field is left out of what it reads, goes back
//! into the file as it came when the design is saved, and one copy is cut there.
