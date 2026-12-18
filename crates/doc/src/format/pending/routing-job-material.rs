//! A routing job keeps its material's entry from the material database beside the material's name:
//! `"material": {"material": {...}, "cuts_like": {...}}` in the routing setup. It is saved only
//! when the job was given a material the database has, so every older design (and a job naming any
//! other material) saves the same bytes and needs no step: it keeps the name alone. The last
//! release opens a design with the entry with the newer-file warning, reads the name as before,
//! keeps the entry as it came, and writes it back when the design is saved.
