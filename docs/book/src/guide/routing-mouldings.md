# Mouldings

**Moulding** runs a cross-section you draw along lines and shapes you pick: an ogee round a
raised panel, a cove along a shelf's front edge, a bead round a frame. It roughs the surface the
section makes, if you give it a roughing tool, then finishes it with a ball nose.

## Making one

1. Draw the rails: the closed shapes the moulding runs round, or the open lines it runs along.
2. In a sketch of its own, draw the section as one joined open line. Its x runs away from the
   rail, its y up, and its highest point is the material's top. The sketch can be on any plane.
3. Start **Moulding**, pick the rails, pick the section's sketch, and pick a ball nose or tapered
   ball nose to finish with.
4. Turn on **Preview** to see the cut. A moulding is computed as a surface, so it takes longer than
   a 2D toolpath.

| Setting | What it does | New moulding |
|---|---|---|
| Section sketch | the sketch the section is drawn in | none |
| Roughing tool | an end mill or ball nose that takes off most of the wood first | none |
| Side | outside or inside a closed shape; for an open line, outside is its right as drawn | outside |
| Finish stepover | the finishing passes' spacing, a share of the finishing tool's diameter | 0.1 |
| Allowance | left on the surface by the roughing, for the finish | 0.3 mm |

## What it cuts

The finish runs passes parallel to the rail, out across the section's width. Past the section's
foot, the cut goes on at the foot's depth for the finishing tool's diameter and a little more, so
the tool can finish the foot cleanly. An open line's moulding stops square, the tool's radius and
a little more past each end. The toolpath's note gives both distances. The material's box must
leave room for them, and the material fit counts them.

A moulding is cut on side 1. A section with a deep undercut, where it goes back under itself, is
refused: a router bit can't reach under it from above.

If the section's sketch is deleted, the toolpath asks for it again. A template keeps the moulding's
settings but not its section, which belongs to the design: pick the section when you load one.
