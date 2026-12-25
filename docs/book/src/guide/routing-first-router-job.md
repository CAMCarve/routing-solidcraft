# Your first router job

This page cuts a 100 × 60 mm plate with a 20 mm hole out of a sheet of MDF, from an empty design to
a G-code file. It takes about ten minutes. Do the first real cut on scrap.

## 1. Draw it

Start a sketch on the XY plane. Draw a 100 × 60 mm rectangle with its lower left corner at
X 30, Y 30, and a 20 mm circle in the middle of it. Finish the sketch.

The 30 mm on each side leaves room for the tool to run round the outside, and for clamps.

## 2. Say what you are cutting

Open **Job Setup** on the ROUTING tab:

| Setting | Here |
|---|---|
| Material | MDF |
| Width, height, thickness | the sheet you will clamp down, for example 300 × 200 × 12 mm |
| Position X, Y | 0, 0: the sheet's lower left corner is at the design's origin |
| XY zero | Lower left |
| Z zero | Material top |

**Measure the thickness** of your sheet: 12 mm MDF is often a little over or under. XY zero and Z
zero are where you will zero the machine, so choose places you can reach with it.

## 3. Pick the machine

Open **Machine Setup** and pick your machine. If it isn't in the list, pick *Generic GRBL router*
or make your own ([Machines](routing-machines.md)). Check these two:

- **Clearance (Z1)** is how high the tool lifts to travel. It must clear every clamp.
- **Controller** is what your machine reads.

## 4. Get a tool

Open the **Tool Library**. If the design has no tools yet, **Open starter tools** fills it. This job
uses the *1/4 in end mill*. Its row shows the cutting data for the job's material: compare it with
what your bit's maker says, and change it if it is wrong for your machine.

## 5. Cut it out

1. Start **Profile**. Click the plate, outside the circle, and pick the tool.
2. Set the **Depth** to the sheet's thickness, 12 mm here, and the **Cut side** to *Outside*.
3. In **Tabs**, ask for 4, so nothing comes loose while the tool is beside it
   ([Tabs](routing-tabs.md)).
4. Press OK.

One toolpath does both: *Outside* keeps the tool off the plate, so it runs round the plate's outer
edge and inside the hole. The hole is cut first, while the sheet still holds the plate.

You can click a shape's edges in place of its area. Edges that join end to end are one closed shape.
Areas that touch are cut as one, round the outside of them all, whichever side you choose, so the
lines between them aren't cut. To cut a line between two areas too, add a second Profile that picks
only that line, with **Open lines** left at *On the line*. Picked edges are cut as you pick them and
never joined to the areas. Where they don't join end to end, as where two rectangles drawn side by
side share a corner, the shapes they close are still found, and each is cut on its own. A picked
line that closes no shape is cut as **Open lines** says, and the form warns when you asked for
*Outside* or *Inside*.

The view draws the toolpath over the sketch. Look at it before going on: it must run beside the
plate's edges, never across it. If something about the cut looks wrong, such as a depth past the sheet,
the form says so above its settings.

## 6. Export

Open the **Toolpaths** panel. The row should say *Up to date*. If it doesn't, press
**Regenerate**. Then press **Export…**, choose *One file for the job* and pick a folder.

If something needs your attention, SolidCraft lists it before it writes anything. Read it: **Export
Anyway** writes the files as they are.

## 7. Before you press start

- Zero X and Y at the sheet's lower left corner, and Z on its top, as Job Setup says.
- Put something under the sheet that may be cut into, and check no clamp is in the tool's way.
- Run the file once with Z zeroed well above the sheet, and watch where the tool goes.
- Stay by the machine, with a hand near its stop button.
