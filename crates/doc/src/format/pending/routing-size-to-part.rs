//! The Job Setup saves whether the material is the part's own size: `"fit_to_part": true` or
//! `false` beside `width`, `height`, `x` and `y` (CAMCarve/routing#49). A design without it still
//! at the size and place every new job opened with (300 x 200 mm at 0, 0) is read as having no
//! size set; any other size or place is kept. No step is needed: the field is written once the Job
//! Setup is. The last release opens a design that has it with the newer-file warning, leaves it out
//! of what it reads and keeps it in the file as it came; there the material is the saved width,
//! height and position, so a program written there can have another zero.
