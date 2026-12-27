# Toolpath templates

A template keeps a set of toolpaths, with their tools and settings, for use on other shapes: a
pocket and a profile you set up the same way for every cabinet part, for example.

**To save one:** select the toolpaths to keep in the Browser (none selected keeps them all), then
right-click the Toolpaths folder and choose **Save as Template…**. The Routing tab's Toolpaths menu
has it too. It is a file you can keep anywhere or send to someone.

**To use one:** pick the shapes in the view, then right-click the Toolpaths folder and choose
**Load Template…**. Every toolpath in the template is made for those shapes. One undo takes them all back.

What to know:

- A template holds no shapes, and no start points or tabs you placed by hand: those belong to the
  design it came from. Evenly spaced tabs are kept.
- The design must have the template's tools. If one is missing nothing is made, and the message
  names the tools to add.
- If the design's tool has another shape than the template's, the toolpath is made with the
  design's tool, and you are told which.
- The speeds and feeds are the design's tool's, for the material of the job you load it into.
- Depths come as they were saved. **Check them** if the new sheet has another thickness.
