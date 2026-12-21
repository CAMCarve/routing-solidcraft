//! A Laser Profile toolpath saves how the laser comes onto its cuts and off again, and this
//! toolpath's power and feed over the tool's (CAMCarve/routing#69): `"lead": "none" |
//! "straight" | "arc"`, `"lead_length"` (mm), `"lead_angle_deg"`, `"lead_radius"` (mm),
//! `"lead_out"`, `"overcut"` (mm), `"power_pct"` and `"feed"` beside its other parameters. A
//! design without them is cut as every one was before: no lead, no overcut, and the tool's own
//! power and feed — a release that does not know `power_pct` and `feed` cuts at the tool's own
//! power and speed however the file says. No step is needed: the fields' defaults are the old
//! behaviour, and a toolpath saved before they existed stays up to date. The last release opens
//! a design that has them with the newer-file warning; the fields are left out of what it reads
//! and go back into the file as they came, and such a toolpath is cut with no lead and the
//! tool's own power and speed there.