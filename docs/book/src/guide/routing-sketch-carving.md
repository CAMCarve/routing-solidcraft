# Sketch carving

**Sketch Carving** carves drawn lines so they look like a pencil sketch. A V-bit cuts many short
strokes along each line. Each stroke strays a little off the line and is slightly askew, and it
dips in and out, so it swells in the middle and tapers to a point at both ends. Short hatch strokes
can cross the lines for shading. The same settings and seed always give the same strokes; change
the seed for another pattern.

Pick the curves, open or closed, and a V-bit.

| Setting | What it does | New toolpath |
|---|---|---|
| Depth | the deepest a stroke goes; the spread only makes strokes shallower | 0.8 mm |
| Stroke length | how long each stroke is | 12 mm |
| Stroke spacing | how far along the line each stroke starts from the last; at most the length, so strokes overlap | 8 mm |
| Wander | how far a stroke may stray either side of the line | 0.6 mm |
| Layers | how many times strokes are laid over each line, 1 to 5 | 2 |
| Hatching | none, or short strokes across the lines | none |
| Hatch length, spacing, angle | the hatch strokes, how far apart they are, and their angle to the line (above 0°, below 180°) | 4 mm, 1.5 mm, 60° |
| Spread | 0: every stroke the same; 1: lengths, places and depths vary the most | 0.3 |
| Seed | another number, another pattern | 1 |

How the strokes fall:

- Strokes end at sharp corners and new ones start there, as a hand draws them.
- At the end of an open line a stroke is shortened, but still dips all the way in and out.
- On a closed line with no corners, the strokes run on across its start, so no seam shows.
- A wider V-bit angle gives wider, bolder strokes at the same depth.

Too many strokes are refused: widen the spacing or carve fewer lines.
