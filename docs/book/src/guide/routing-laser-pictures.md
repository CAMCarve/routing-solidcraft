# Pictures with a laser

**Laser Picture is experimental**: it has not been tried on a real laser yet. Read [your first laser
job](routing-first-laser-job.md) first, and burn a small piece of scrap before the real one.

Laser Picture burns a picture into the material line by line, darker where the picture is darker.

1. Insert the picture as a canvas. If it looks flat, raise its contrast in a picture editor first:
   it burns as it is.
2. On the ROUTING tab choose **Laser Picture**, then the picture and a laser from the design's tools.
3. Set the picture's **Width** and its lower-left corner. Turn on **Invert** for a material that gets
   lighter when burned.
4. Pick the **Shading**, and press OK.

**The shading:**

- **Power follows the shade** suits a laser whose power can be varied, such as most diode lasers. Use
  M4 in Machine Setup if the laser takes it: with M3 the ends of lines burn darker.
- **Scattered dots** and **Pattern of dots** burn dots at one power, closer together where the
  picture is darker. They suit a material that either burns or doesn't.

**The lines:**

- **Line spacing** is the distance between lines and the size of a dot. Use about the width of the
  laser's spot, 0.1 mm for many diode lasers. Half the spacing takes four times the moves.
- **Overscan** runs the head on with the laser off, so that it burns at an even speed right to the
  picture's edge. Leave that much room round the picture on the machine.
- **Burn both ways** is quicker. If upright edges come out jagged or doubled, turn it off.
- **Cross white at full speed** skips long white parts.

The picture is burned once, however many passes the laser is set to cut with. A picture can take a
million moves: if it needs more, widen the line spacing or make the picture smaller.
