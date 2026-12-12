//! Toolpaths can save the fingerprint of what they were last computed from: `"inputs"` on each
//! toolpath definition, a 64-digit lowercase hex SHA-256 digest of the toolpath's sources' exact
//! solved geometry, its parameters and tool, and the Job and Machine Setups
//! (`crate::routing_fingerprint` takes it; P3.3). The digest is cache state, not identity: a
//! design compares it with the inputs as they are now and marks the toolpath stale when they
//! differ, and it rides on the toolpath itself, so a toolpath renumbered by the duplicate-id
//! repair keeps its own. A toolpath never computed has no `"inputs"`, and the field is skipped
//! when absent, so an older design saves the same bytes and needs no step. The last release opens
//! a design with one with the newer-file warning and builds what it can read; the field is left
//! out whole and goes back into the file as it came when the design is saved, and a field inside
//! it the last release doesn't know is noticed by comparing the file with what was read, and kept
//! the same way.