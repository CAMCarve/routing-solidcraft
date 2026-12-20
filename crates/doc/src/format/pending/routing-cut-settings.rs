//! A toolpath saves more of how it is cut: its start depth, the order its shapes are cut in,
//! where each cut starts, leads, ramps by distance, tabs placed on a curve, further tools, and a
//! 3D cut's boundary and pattern. A design without them gets the value each cut had before they
//! existed, so its toolpaths cut as they did, and those values add nothing to a toolpath's
//! inputs: its fingerprint still matches and it stays up to date. No step is needed. The last
//! release opens a design that has them with the newer-file warning, leaves them out of what it
//! reads and keeps them in the file as they came; there the toolpath is cut without them.
