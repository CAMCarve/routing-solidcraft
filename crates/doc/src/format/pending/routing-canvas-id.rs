//! A toolpath's canvas source can hold a canvas's random id: `"canvas"` on a `{"type": "canvas"}`
//! source is the number it has always been, or the 26 characters a random id writes as (#1017's
//! stage 4 makes canvas ids random, and a picture picked by one would have nothing for the source
//! to hold). An older design saves the number and reads unchanged — the new reader takes the two
//! spellings apart by their shape, so such a design saves the same bytes and needs no step. The
//! last release opens a design with one with the newer-file warning; it reads a canvas source's id
//! as a number only, so a source holding characters is refused where it stands and the rest of the
//! design builds, and the source goes back into the file as it came when the design is saved.