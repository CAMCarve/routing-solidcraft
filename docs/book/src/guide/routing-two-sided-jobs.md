# Two-sided jobs

A two-sided job cuts the top of the material, then turns it over and cuts the bottom. Both sides are
drawn in one design.

## Set it up

In **Job Setup**, set the **Job type** to *Double-sided*, then:

- **Turn over**: how you will turn the sheet.
  - *End over end*: the far edge comes to the front, and left stays left.
  - *Side over side*: the right edge goes to the left, and the front stays at the front.
- **Z zero on one face**: off, each side's Z zero is on whichever face Job Setup names, as the
  material lies for that side. On, it stays on side 1's face for both sides, so an uneven thickness
  doesn't change where the two cuts meet.

**The sheet's size must be the real one.** It is turned over about its own middle, so a width or
height that is 1 mm out puts side 2 out by as much.

## Draw and cut

Draw everything as seen **from above with side 1 up**, side 2's shapes too: a hole drawn at the left
of a part comes out at the left of the part, whichever side it is cut from.

Every toolpath form has a **Side**: *Side 1* or *Side 2*. The export writes separate files, named
for the design and then the side: `Sign - side 1 - Profile 1.nc` and `Sign - side 2 - Pocket 1.nc`
(numbered `Sign - side 1 - 1 Profile 1.nc`… when a side has more than one file).
One file for the job is `side 1 - Sign.nc` and `side 2 - Sign.nc`.

## Keep the two sides lined up

The sheet must go back in the same place. A simple way uses two dowels:

1. Draw two holes the size of your dowels on the line the sheet turns about: halfway up its height
   for *End over end*, halfway along its width for *Side over side*. Put one near each end of that
   line, clear of the parts.
2. Drill them first, on side 1, through the sheet and into the board under it.
3. Cut side 1. Turn the sheet over, and put the dowels through the sheet into the board.
4. Leave X and Y as they are. Set Z zero again if it is on the face that is up.
5. Cut side 2.

Try it on scrap, with one hole cut half way from each side: how far the two halves are apart is your
error.
