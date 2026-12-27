# Your first laser job

**Laser Profile is experimental**: it has not been tried on every laser. Check the file, frame it,
and watch the first cut. It writes G-code for GRBL-family controllers only (GRBL, grblHAL, FluidNC).

This page cuts a 60 mm disc out of 3 mm plywood.

1. **Draw it.** Sketch a 60 mm circle on the XY plane, its centre at X 50, Y 50. Finish the sketch.
2. **Job Setup.** Set the material, and the sheet's size and thickness. The Materials panel says
   which materials a laser may cut. Never cut PVC or vinyl: it gives off chlorine.
3. **Machine Setup.** Pick your laser. The *xTool D1 Pro* is in the starter machines. For another
   one, make a machine that **has a laser** and set **S at full power** to its `$30` setting: when
   the two differ, every power comes out wrong.
4. **Tool Library.** A laser is a tool too: its **diameter** is the width it burns away, its
   **feed** the speed, with a power and a number of passes for each material. The starter tools have
   the *xTool D1 Pro 10 W laser*.
5. **Laser Profile.** Click inside the circle and pick the laser. With the **Cut side** *Outside*
   the disc comes out at its full 60 mm. Add **Tabs** if the part could tip up and be hit by the
   head. Press OK.
6. Right-click the Browser's Toolpaths folder and choose **Export G-code…**. The start of the file says what it assumes of your machine.

Find the power, speed and passes with a small test first: cut a few 10 mm squares from the same
sheet, and put what worked in the tool, so that every later job has it.

Before you start: focus by hand, since the file never moves Z. Switch the air assist and extraction
on, wear glasses made for your laser's wavelength, and never leave it running alone.
