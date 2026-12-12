//! A design can save its routing job: `"routing"`, the Job Setup and Machine Setup halves, a
//! snapshot of the library tools its toolpaths use, and the toolpath definitions in cutting
//! order. Only definitions are saved; computed paths are a cache, recomputed, never saved. An
//! older design has no `"routing"` section and needs no step: the field is saved as absent, so
//! such a design saves the same bytes. The last release opens a design with one with the
//! newer-file warning and builds what it can read; the section is left out whole and goes back
//! into the file as it came when the design is saved, and a field inside it the last release
//! doesn't know is noticed by comparing the file with what was read, and kept the same way.