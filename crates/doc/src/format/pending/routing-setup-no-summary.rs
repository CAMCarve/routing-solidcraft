//! The routing job's CNC Setup no longer saves `summary`, a toggle meant to list the material and
//! setup above the toolpaths that nothing ever read. A design saved with it opens as before: the
//! field is read past and left out when the design is saved again. The last release opens a design
//! saved without it with the newer-file warning and reads the toggle as off, its default. Nothing
//! read the toggle, so nothing changes.
