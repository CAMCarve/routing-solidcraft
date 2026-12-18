# Routing

The ROUTING tab turns a design into a CNC routing job: the stock, the machine's settings, the
design's tools and the toolpaths over the design's sketches — and the G-code out. A job lives on
the design (there is no separate routing document), and every step is a command, so an agent or a
script can drive the same flow the tabs do.

- [**Job Setup**](../reference/commands.md#command-routing.job_setup): the stock's width, height
  and thickness, the datum (a corner or the centre), Z zero (the surface or the bed), flip,
  resolution, and the model's position and gap above or below the stock. Calling the command with
  no parameters reads the job; any parameter writes the fields given and leaves the rest, and a
  refusal leaves the design unchanged.
- [**Machine Setup**](../reference/commands.md#command-routing.machine_setup): safe Z, plunge gap,
  home and return-home, tool change (pause or M6), spindle start and delay, and the controller's
  dialect — `grbl`, `mach`, `masso`, `linux_cnc` or `marlin`.
- **Tools**: the Tool Database panel lists the design's tools and edits them (`routing.tool.add`,
  `.edit`, `.copy`, `.delete`); tool libraries keep sets of tools in your data folder
  (`routing.library.new`, `.open`, `.save`, `.import`) and copy them into the design.
- **Toolpaths**: the Browser's Toolpaths folder and the Toolpaths panel list the rows in cutting
  order, each with the state its sources leave it in. [**Profile**](../reference/commands.md#command-routing.toolpath.profile)
  cuts a closed sketch's outline, **Pocket** empties a region, **V-carve** engraves lettering and
  panels, **Drill** makes holes, and 3D roughing and finishing cut the model's surfaces. A row can
  be enabled, moved, duplicated, renamed or deleted, and selected both ways with the view.
- [**Regenerate**](../reference/commands.md#command-routing.toolpath.regenerate) recomputes the
  rows whose sketches or setups changed; `routing.list` reports every row's state —
  `up_to_date`, `stale`, `never_computed` or `needs_attention`, and why.
- [**Export G-code…**](../reference/commands.md#command-routing.export_gcode) (File › Export ›
  Export G-code…, or the Toolpaths panel's Export button) writes the ticked rows to a folder you
  pick: one file per toolpath, one per tool, or one for the whole job, each numbered after what it
  holds. A tool with no cutting data for the job's material stops the export; one that uses the
  data of a material it cuts like is named in the warnings.

The scenario `crates/ui-egui/tests/scenarios/routing_profile_and_export.json` drives the whole
loop headless — job, tool, sketch, profile, regenerate, export — and the routing skill
(`skills/solidcraft-routing/SKILL.md`) teaches an agent the same flow with its checks.