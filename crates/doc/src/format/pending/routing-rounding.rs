//! A routing toolpath's `"kind"` may be a new one, `"rounding"`: the job's square blank turned round on
//! a rotary axis, with its `"tool"`, `"diameter"`, `"start_x"`, `"length"` and `"allowance"`, and no
//! sources. The design's copy of its machine may hold the machine's axis, `"rotary"`: its `"word"`
//! (`"a"` or `"b"`) and, when known, `"max_speed"` in degrees a minute. No older design has either, and
//! every older design loads and saves as before. The last release refuses a design with such a
//! toolpath, as it refuses any kind of toolpath it does not know, and drops a machine's axis.
