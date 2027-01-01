//! A pocket can finish an earlier pocket of the job (CAMCarve/routing#205): `"rest_from"` beside its
//! other parameters, the earlier pocket's toolpath id. It cuts that pocket's shapes to its depth with
//! its own tool, only where that pocket's tools could not reach and on the walls they left material
//! on, and saves no `sources` of its own. It is saved only when set, so a design without it, and
//! every pocket that is not a finishing one, saves the same bytes; its toolpaths computed then are
//! still up to date, and a pocket saved with `more_tools` cuts as it did. No step is needed. The last
//! release opens a design that has one with the newer-file warning: the field is left out of what it
//! reads and goes back into the file as it came, and there the finishing pocket is a pocket with no
//! shapes, which it reports as needing its sources picked and does not cut.
