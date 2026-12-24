//! A toolpath's `{"type": "profiles"}` source may gain `"sides"`: for each of its `"loops"`, in the
//! same order, `[{"curve": id, "side": "inside" | "outside" | "left" | "right" | "both"}]`, the side
//! of every curve round the picked profile that the profile lies on. It is written where the curves
//! alone name several profiles (the three areas of two overlapping circles), so that one of them can
//! be picked; a loop that needs none has an empty list, and a source where none does leaves the field
//! out, so every older design reads and writes as before. The last release ignores the field: there a
//! source with some of such profiles needs picking again, and one with all of them is as it was.
