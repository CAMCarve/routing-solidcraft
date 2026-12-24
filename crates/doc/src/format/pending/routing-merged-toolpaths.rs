//! A routing job can save which of its toolpaths are cut together: `"merges": [{"id", "name",
//! "toolpaths", "order"}]` beside its `"toolpaths"`, each by its id. The field is skipped when
//! nothing is merged, so a design without a merge saves the same bytes and needs no step. The last
//! release opens a design with one with the newer-file warning; the field is left out of what it
//! reads, goes back into the file as it came when the design is saved, and its toolpaths are cut
//! there one by one.
