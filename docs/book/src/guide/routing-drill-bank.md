# Rows of holes with a drill head

Some machines carry a head of several drills beside the router's spindle. They stand in a line, evenly
spaced, and go down together, so a row of shelf-pin holes takes a few plunges in place of dozens.
**Drill Bank** cuts such rows.

## Tell the machine about its head

In the **Machines** panel, edit the machine and turn on **Has a head of several drills**. Then set:

- how many drills there are, and the spacing between them (32 mm for most shelf-pin heads);
- which way the others stand from the first: X+, X−, Y+ or Y−;
- where the first drill is from the router's spindle. If your controller keeps the head's place as a
  tool offset of its own, leave both at 0.

```text
routing.machine.edit {"machine": "Shop router", "drill_bank": {"spindles": 5, "spacing": 32, "direction": "x_plus", "offset_x": -120, "offset_y": 0}}
```

Pick the machine in **Machine Setup**, or press **Update** there if the job is on it already.

## Drill the rows

1. Sketch the holes as circles of the drills' size, in rows at the head's spacing.
2. Give the head's drills a tool of their own in the Tool Library.
3. Choose **Drill Bank**, pick the circles, and set the depth.

Every drill goes down each time, so each plunge needs a hole under every one of them. A row that isn't
a whole number of heads long is finished by going back into some of its holes. These circles are left
out, and a warning counts them: drill them with **Drilling** and another tool.

- circles in a row with fewer holes than the head has drills;
- circles more than 0.25 mm larger or smaller than the drills.

## Before you cut

- The start of the file says whether its X and Y are the router spindle's or the first drill's. Check
  it against how your controller handles the head.
- Set Z zero with the head's drills, not with the router's cutter.
- The whole head travels at the clearance height: keep clamps clear of every drill, not only the first.
- The G-code isn't written for a machine without a head, or with another head than the toolpath is for.
- Try the program in the air first.
