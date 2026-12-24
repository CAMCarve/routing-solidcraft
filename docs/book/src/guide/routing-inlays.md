# Inlays

Routing cuts two kinds of inlay: **V-Carve Inlay**, whose walls slope, and **Straight Inlay**,
whose walls are straight.

## V-carved inlays

**V-Carve Inlay** cuts a pocket in one piece and a matching plug in another. Both have the sloped
walls a V-bit leaves, so the plug wedges into the pocket, down to the sharp corners.

You need a V-bit and a flat end mill, the **Clearing tool**: the plug's background must be cleared
flat, or the plug cannot go in.

### The depths

| Setting | What it does | New inlay |
|---|---|---|
| Pocket depth | how deep the pocket is | 5 mm |
| Start depth | how deep the plug's face goes into the pocket | 2.5 mm |
| Plug depth | how far the plug's carving goes on below its start depth | 5 mm |
| Pocket start depth | how far below the top the pocket starts: leave it at 0 unless the surface there is cut away first | 0 mm |
| Margin | the background cleared round the plug | 20 mm |

The gap left for glue under the plug's face is the pocket depth less the start depth: 2.5 mm for a
new inlay. With the plug pushed home, the board it stands on is the plug depth above the surface,
which leaves room for a saw.

### Making one

1. Draw the shape, or a text, in a sketch.
2. Start **V-Carve Inlay** and pick it. Pick the V-bit and the clearing tool.
3. Choose the **Part**. *Both* puts the plug beside the pocket, to be cut from one sheet. For two
   woods, make one toolpath with *Pocket (female)* and another with *Plug (male)*, and export each
   to its own file. **Clear the plug to the sheet edge** clears the whole of the plug's own sheet.
4. The plug is drawn mirrored. That is right: it is turned over to go in.

If the clearing tool doesn't fit round the plug, the toolpath says so. Give it a wider margin or use
a smaller tool.

## Straight-sided inlays

**Straight Inlay** cuts a pocket and a matching plug with one flat end mill. Their walls are
straight, so the plug drops into the pocket and the joint shows the same line all the way down.

An end mill can't cut a sharp inside corner, so the shape is rounded first: every corner, inside
and out, gets a radius a hair larger than the tool's. The pocket is that rounded shape, and the
plug is the same shape shrunk by the **Clearance**, so the two match exactly, with the gap you
chose all round. Small details narrower than the tool are rounded away. Large, simple shapes suit
it best; for fine lettering use a V-carved inlay.

| Setting | What it does | New inlay |
|---|---|---|
| Pocket depth | how deep the pocket is | 3 mm |
| Plug height | how tall the plug stands: at least the pocket depth | 4 mm |
| Clearance | the gap round the plug in the pocket, for glue | 0.1 mm |
| Margin | the background cleared round the plug | 10 mm |

The other settings are a pocket's: style, direction, passes and the rest. There is no allowance:
the clearance does its work.

Make it as you would a V-carved one: pick the shape and an end mill, and choose the **Part**. The
plug is drawn mirrored, to be turned over to go in. If two parts of the plug stand closer together
than the tool is wide, the toolpath says so: the wood between them can't be cleared, so move them
apart or use a smaller tool.

Start with a clearance of 0.1 mm and cut a test piece: a tight fit wants a little more, a loose one
less.

## Gluing

Try the fit dry. Put glue in the pocket, press the plug in evenly with a flat board and clamps, and
let it dry. Then saw or plane the waste off, down to the surface.

Cut a small letter in scrap of the same woods first: a V-bit whose tip or angle isn't what the Tool
Library says shows up here before anywhere else.
