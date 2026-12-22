//! A tool's cutting data links to its material by the material database's hidden id (#96):
//! `"material_id": "..."` beside `"material"` in each `cutting` row of the routing tools, and in
//! the tool library files the same way; and a toolpath's tool keeps `"material_id"` beside the
//! `"material"` its feeds were for. `material` stays the material's name, as a label and for
//! Carvepath and tooldb, which read it. A row is written with an id only when the job's material
//! came from the database, so every older design saves the same bytes and needs no step: its rows
//! go by the material's names, in any case, as before, and gain the id when a write names the
//! material or a rename in the database gives it to them. New materials get a GUID for their id,
//! not one made from their name; the starter materials keep theirs. The last release opens a
//! design with ids with the newer-file warning and matches its rows by name as before; it does
//! not keep the ids when it saves, so the rows go by the name again until the next write.
