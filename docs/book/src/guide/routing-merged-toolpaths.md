# Merged toolpaths

Toolpaths that use the same tool can be cut in one go: one file, with no tool change and no stop
between them.

1. In the Toolpaths panel or the Browser, right-click one of the toolpaths and choose **Merge…**.
2. Tick the others to cut with it. Only toolpaths that use the same tool on the same side are
   listed.
3. Give the merge a name, pick the order, and press OK.

The merged toolpaths move together in the list, to the place of the first, so a toolpath that was
between them is now cut after them. Each row says what it is merged in. They stay separate
toolpaths: change, turn off or delete any of them as before. To undo the merge, choose
**Take Apart** from the same menu.

**The order:**

- **One after another** cuts each toolpath whole, as the list has them.
- **Shortest travel** always goes on to the nearest cut, so one part can be finished before the
  next. A cut still waits for those listed before it in the same place, so put a pocket above the
  outline that cuts its part free. A small area can be cut to its full depth before the next one is
  started.

If you later give one of them another tool or move it to the other side, its row says so, and the
G-code isn't written until you put that right or take the merge apart.

Toolpaths can use the same tool at different speeds: the speed changes between them. A toolpath that
cuts with two tools, such as a pocket with a larger clearing tool, can't be merged.
