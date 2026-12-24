# Copies of a part

To cut several of the same part from one sheet, draw it once and let its toolpaths make the copies.

1. Open the toolpath, or start a new one, and unfold **Copies**.
2. Set the **Columns** and **Rows**. The original counts as the first of each.
3. Set the **Column spacing** and **Row spacing**: from one copy to the same point of the next. For
   parts cut out side by side, that is the part's width plus the tool's diameter plus a little. A
   negative spacing puts the copies to the left, or below.

The copies are part of the toolpath, so they follow it: change the depth, the tool or the drawing,
and every copy changes. Each tool cuts all the copies before the next tool is fitted.

If a part needs more than one toolpath, give each of them the same copies.

The toolpath says so when the copies may cut into each other or run past the edge of the material.
The check uses the box round each part, so parts drawn to nest inside one another are mentioned too;
look at the preview.

A toolpath that follows the surface of a model cuts every copy at the original's heights. It fits
copies only where the material under them has the same shape.

A plug that clears its background to the sheet's edge can't be copied, as nothing else fits on its
sheet. To take the copies away, set both numbers back to 1.
