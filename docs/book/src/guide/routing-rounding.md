# A square blank turned round

On a machine with a rotary axis, **Rounding** makes round stock out of a square blank. The blank turns
under a flat end mill, which moves along it and takes it down level by level.

## Tell the machine about its axis

In the **Machines** panel, edit the machine and turn on **Has a rotary axis**. The axis lies along X.
Then set:

- the letter your controller turns it by, A or B;
- its fastest speed in degrees a minute, or 0 if you don't know it. The program never asks for more.

```text
routing.machine.edit {"machine": "Shop router", "rotary": {"word": "a", "max_speed": 3600}}
```

Pick the machine in **Machine Setup**, or press **Update** there if the job is on it already.

## Set up the job

1. In **Job Setup**, set the material to the blank: its length in X, and its square in Y and in
   thickness. The two may differ by 0.5 mm at most. The job is single sided, with Z zero on the top
   of the material.
2. In **Machine Setup**, raise the clearance height (Z1). The blank's corners stand about a fifth of
   its side above its top as it turns, and the tool must travel 2 mm above them. SolidCraft says how
   much a blank needs if the height is too low, and writes no file until it is enough.
3. Choose **Rounding** and an end mill. There is nothing to pick in the view: set the finished
   diameter, and the stretch to round. Keep the chuck and the tailstock outside that stretch, with
   room for the tool.

The tool's pass depth is how much each level takes off, and its step-over is how far it moves along the
blank in one turn.

## Before you cut

- **Try it in the air first**, well above the blank. The program times its turning moves in inverse
  time (`G93`), and not every controller reads that. LinuxCNC and MASSO document it. Plain GRBL has no
  rotary axis at all; grblHAL and FluidNC can have one, but check that yours takes `G93`. If the
  blank turns far too fast or too slowly, stop: your controller doesn't.
- Put the blank in with a flat face up, set the axis to 0 there, and set Z zero on that face.
- The square ends are what the chuck and the tailstock hold. Centre the blank in them: whatever it is off
  centre, the round is too, and the corners swing higher on one side.
- Set Y zero so that the tool stands exactly over the axis. The path runs along the blank's middle.
- Check that the end mill reaches from the corners down to the finished round. SolidCraft warns when its
  flute length is too short.
- After each level the program calls the axis's place 0 again (`G92`), after whole turns, so the same
  face is up. The axis never winds back. That offset can stay in the controller after the program: it is
  always whole turns, so it moves nothing. The program doesn't clear it, because clearing `G92` would
  also clear an X, Y or Z zero set that way.

## Limits

- The axis lies along X, and the blank is square.
- No G-code is written for Marlin, for a machine whose programs are in inches, or with Z zero on the
  bed.
- Rounding can't be copied, or merged with other toolpaths.
