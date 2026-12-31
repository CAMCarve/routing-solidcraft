# Routing

The ROUTING tab turns a design into a CNC routing job: the stock, the machine's settings, the
design's tools and the toolpaths over the design's sketches — and the G-code out. A job lives on
the design (there is no separate routing document), and every step is a command, so an agent or a
script can drive the same flow the tabs do.

New to it? Start with [your first router job](routing-first-router-job.md) or [your first laser
job](routing-first-laser-job.md). Then see [pictures with a laser](routing-laser-pictures.md), [rows of holes with a drill head](routing-drill-bank.md),
[a square blank turned round](routing-rounding.md), [tabs](routing-tabs.md),
[templates](routing-templates.md), [copies of a part](routing-copies.md),
[merged toolpaths](routing-merged-toolpaths.md), [inlays](routing-inlays.md), [keyhole slots](routing-keyhole-slots.md), [textures](routing-textures.md), [moldings](routing-mouldings.md), [the drag knife](routing-drag-knife.md), [sketch carving](routing-sketch-carving.md), [two-sided jobs](routing-two-sided-jobs.md) and [the CAMCarve Vault](routing-vault.md).

What the tab has:

- [**Job Setup**](../reference/commands.md#command-routing.job_setup): the stock's width, height
  and thickness, the datum (a corner or the centre), Z zero (the surface or the bed), flip,
  resolution, and the model's position and gap above or below the stock. Calling the command with
  no parameters reads the job; any parameter writes the fields given and leaves the rest, and a
  refusal leaves the design unchanged.
- [**CNC Setup**](../reference/commands.md#command-routing.machine_setup): safe Z, plunge gap,
  home and return-home, tool change (pause or M6), spindle start and delay, and the controller's
  dialect — `grbl`, `mach`, `masso`, `linux_cnc` or `marlin`. A job can pick one of your machines and take its
  settings: see [Machines](routing-machines.md). See also
  [where tools are changed](#where-tools-are-changed) below.
- **Tools**: the Tools panel lists the design's tools and edits them (`routing.tool.add`,
  `.edit`, `.copy`, `.delete`); tool libraries keep sets of tools in your data folder
  (`routing.library.new`, `.open`, `.save`, `.import`) and copy them into the design.
- **Materials**: see [the material database](#the-material-database) below.
- **Toolpaths**: the Browser's Toolpaths folder lists the rows in cutting order, each with its
  state: Up to date, Needs update, or Needs attention. Hover a row for its tool, the time it takes
  to cut and why it needs attention; the folder row adds up the time of the toolpaths written to
  the G-code, and its ⚠ button selects the toolpaths that need attention. Right-click the folder
  for Regenerate All, Export G-code…, and Save as Template… and Load Template…. [**Profile**](../reference/commands.md#command-routing.toolpath.profile)
  cuts a closed sketch's outline, **Pocket** empties a region, **V-carve** engraves lettering and
  panels, **Drill** makes holes, and 3D roughing and finishing cut the model's surfaces. A row can
  be enabled, moved up and down, duplicated, renamed or deleted from its right-click menu, and
  selected both ways with the view. Drag a row onto another to cut it before that one, or just below
  the last row (or onto the Toolpaths folder row) to cut it last. Cmd/Ctrl-click picks several
  rows, and dragging one of them moves them all, in their order. Each drop is one undo step, and
  Esc cancels the drag.
- [**Regenerate**](../reference/commands.md#command-routing.toolpath.regenerate) recomputes the
  rows whose sketches or setups changed; `routing.list` reports every row's state —
  `up_to_date`, `stale`, `never_computed` or `needs_attention`, and why.
- [**Export G-code…**](../reference/commands.md#command-routing.export_gcode) (File › Export ›
  Export G-code…, or the Toolpaths folder's right-click menu) writes the ticked rows to a folder you
  pick: one file per toolpath, one per tool, or one for the whole job. A toolpath or tool file is
  named for the design, then its number in cutting order and what it holds:
  `Kitchen door - 1 Door Panel Pocket.nc`. The design's name keeps two designs' files apart in one
  folder, even when a plugin gives their toolpaths the same names, once the design is named:
  a new one is *Untitled* until it is saved. One file for the job is named
  for the design alone: `Kitchen door.nc`. A tool with no cutting data for the job's material stops the export; one that uses the
  data of a material it cuts like is named in the warnings.

## Where tools are changed

Where the last cut ends there is no material left to zero the next tool on. So before each tool
change the program lifts to the clearance height, stops the spindle and moves the head to the
**tool change spot**: a place on the material that nothing before the change has cut. The spot is 1 in
(25.4 mm) in from the material's front-left corner (its lowest X and Y), whichever corner is X0
Y0. You can move it, or turn **Change tools over uncut material** off, in the CNC Setup or a
machine. Then the program pauses (`M0`, "re-zero Z on the stock top under the head") or writes the
machine's `T.. M6`. With M6, every tool is loaded at the spot, the first one too, so a
controller's own tool change routine, such as a Buildbotics controller's Z probe, runs with the
head over the spot. With Z0 on the bed, the message says to re-zero on the bed, as before.

The export checks the spot first. Each tool change is checked against everything cut before it on
that side, in the files before it too, counting the cutter's whole width. If one of those cuts
passes over the spot, or the spot is off the material, nothing is written. The error names the
toolpath, so you can move the spot or turn it off. What a tool cuts after its change doesn't matter,
because the tool was zeroed first. On side 2 of a two-sided job, a side 1 cut that goes all the way
through under the spot counts too. With pauses, a file with one tool has no change, so exporting one
file per tool works as before. With M6, each file's tool is loaded at the spot, so it is checked
against the files cut before it. A toolpath that turns the work on a rotary axis has no fixed place
on top, so its changes happen where the cut ended.

## The material database

SolidCraft keeps a database of the materials you cut, in your data folder and not in the design. It
starts with common CNC materials: woods and wood sheets, plastics (cast and extruded acrylic among
them), metals, foams and composites. The job's **Material** field and a tool's cutting data both
pick from it, and so do the Material fields of the routing plugins.

The **Materials** panel (the ROUTING tab's Materials button) lists them by category. Add, edit, copy
or delete one there, or with `routing.material.add`, `.edit`, `.copy` and `.delete`;
`routing.material.restore_starters` adds back the starter materials you deleted and changes none you
have.

**Import…** (`routing.material.import`) adds the materials of another `materials.json` file: one from
another computer, or one kept with the [CAMCarve Vault](https://github.com/CAMCarve/camcarve-vault). It changes no
material you have. A material you already have stays as it is here, one whose name another of yours
has is left out, and the panel says which. The file itself is not changed.

A material has:

- a name, and **other names** it also goes by, so Plexiglass finds Cast acrylic;
- its usual thicknesses, notes, a warning, and whether a laser may cut it;
- the material it **cuts like**: when a tool has no cutting data for this one, it uses that one's.

A tool keeps its cutting data for each material, and a toolpath uses the job's material's: its own,
else that of the material it cuts like. With neither, the G-code export refuses the toolpath until
the tool has some in the Tools panel; another material's numbers are never put in their place. The *Starter
tools* library has data for most of the starter materials, but none for ABS or carbon fibre, and for
XPS foam and G10 / FR4 on some tools only. Treat it as a starting point: try it on a piece of scrap
first.

The design keeps its own copy of the job's material, so it opens the same on another computer. Edit
the material in the database and the design has the old one until you pick it for the job again.

The scenario `crates/ui-egui/tests/scenarios/routing_profile_and_export.json` drives the whole
loop headless — job, tool, sketch, profile, regenerate, export — and the routing skill
(`skills/solidcraft-routing/SKILL.md`) teaches an agent the same flow with its checks.
