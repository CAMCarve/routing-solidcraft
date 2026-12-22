//! A routing job keeps the machine library's entry for its machine beside the machine's name:
//! `"machine_entry": {...}` in the routing setup — the entry as it was when the job picked the
//! machine, the way the `material` field keeps the material database's. It is saved only when the
//! job picked a machine (`routing.machine_setup`'s `machine`), or when a write pins a link a name
//! alone made, so every older design saves the same bytes and needs no step: it keeps the name
//! alone, and links to the machine in the list by its name, in any case, where the list has one.
//! The last release opens a design with the entry with the newer-file warning, reads the name as
//! before, keeps the entry as it came, and writes it back when the design is saved.