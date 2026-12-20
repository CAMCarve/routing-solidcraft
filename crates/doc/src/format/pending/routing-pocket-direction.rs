//! A pocket saves which way it is cut: `"direction": "climb"` or `"conventional"` beside its other
//! parameters (CAMCarve/routing#51). A design without it is cut climb, as every pocket was before,
//! and a toolpath computed then is still up to date. No step is needed. The last release opens a
//! design that has it with the newer-file warning; the field is left out of what it reads and goes
//! back into the file as it came, and a conventional pocket is cut climb there.
