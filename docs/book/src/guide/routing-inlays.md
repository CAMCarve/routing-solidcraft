# V-carved inlays

**V-Carve Inlay** cuts a pocket in one piece and a matching plug in another. Both have the sloped
walls a V-bit leaves, so the plug wedges into the pocket, down to the sharp corners.

You need a V-bit and a flat end mill, the **Clearing tool**: the plug's background must be cleared
flat, or the plug cannot go in.

## The depths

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

## Making one

1. Draw the shape, or a text, in a sketch.
2. Start **V-Carve Inlay** and pick it. Pick the V-bit and the clearing tool.
3. Choose the **Part**. *Both* puts the plug beside the pocket, to be cut from one sheet. For two
   woods, make one toolpath with *Pocket (female)* and another with *Plug (male)*, and export each
   to its own file. **Clear the plug to the sheet edge** clears the whole of the plug's own sheet.
4. The plug is drawn mirrored. That is right: it is turned over to go in.

If the clearing tool doesn't fit round the plug, the toolpath says so. Give it a wider margin or use
a smaller tool.

## Gluing

Try the fit dry. Put glue in the pocket, press the plug in evenly with a flat board and clamps, and
let it dry. Then saw or plane the waste off, down to the surface.

Cut a small letter in scrap of the same woods first: a V-bit whose tip or angle isn't what the Tool
Library says shows up here before anywhere else.
