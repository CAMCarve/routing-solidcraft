# Drag knife

A drag knife cuts card, vinyl, thin foam and leather with a blade that swivels freely in its
holder, like a vinyl cutter's. The blade's tip trails the holder's axis by a small distance, its
**offset**, so the blade turns to follow the way it is dragged. **Drag Knife** works that offset
out for you.

## Setting up the knife

1. In the Tool Library, add a **Drag knife** (or take the starter one) and set its **blade offset**:
   how far the tip trails the axis. 45° blades are usually 0.25 mm, 60° blades about 0.5 mm. The
   holder's maker gives it.
2. Add cutting data for the material you cut. A drag knife runs with the spindle off, so its speed
   is 0. The feed is how fast it drags; the pass depth isn't used.
3. Before a job, turn the blade by hand so it points along +X. The first cut takes the blade as
   pointing that way, and the toolpath turns it back to +X at its end.

## Making one

Pick what to cut, and the drag knife. Picked shapes are cut out along their outline, their holes
included. Shapes that touch are cut along the outline they make together, so the line between them
isn't cut. Picked curves, open or closed, are cut as drawn, so pick the curves to cut every line.

| Setting | What it does | New toolpath |
|---|---|---|
| Depth | how far the blade goes in: just through the sheet, into a backing board | 0.3 mm |
| Swivel angle | a turn sharper than this turns the blade in place at the corner | 30° |
| Overcut | how far a closed shape is cut past its start, at least the blade offset | 1 mm |
| Passes | each curve cut again at the same depth, lifting between, for thick card | 1 |

The holder runs ahead of the cut by the offset. At a sharp corner it runs on past the corner until
the blade reaches it, then swings round the corner so the blade turns where it stands. A closed
shape starts in the middle of its longest side and runs on past its start by the overcut, so the
part comes free. Each cut plunges where the blade, as the last cut left it, lands on the start, then
turns the blade to the new direction before cutting.

## Test cuts

Cut a 20 mm square and look at its corners. Rounded corners mean the offset is set too small;
corners with a hook or a notch mean it is too large. Change the tool's offset and cut again.
