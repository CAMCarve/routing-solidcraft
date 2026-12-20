//! A toolpath's canvas source can hold a canvas's random id: `"canvas"` on a `{"type": "canvas"}`
//! source is the number it has always been, or the 26 characters a random id writes as (#1017's
//! stage 4 makes canvas ids random, and a picture picked by one would have nothing for the source
//! to hold). An older design saves the number and reads unchanged — the new reader takes the two
//! spellings apart by their shape, so such a design saves the same bytes and needs no step. The
//! last release reads a canvas source's id as a number only: a design holding characters fails to
//! read there, and a top-level section it can't read is left out whole, so the newer-file warning
//! names all of `routing` — every toolpath, the setups and the tools are out of the design while
//! it is open. They go back into the file as they came when the design is saved, so nothing is
//! lost there; a release from before routing doesn't know the section at all, and does the same.
