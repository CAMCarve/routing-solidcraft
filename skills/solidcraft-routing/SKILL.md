---
name: solidcraft-routing
description: Use when cutting a design on a CNC router — the job's stock and setups, the design's tools and libraries, toolpaths over the design's sketches, and the G-code export.
---

# Route a design on a CNC router

Routing is a job on the design, not a separate document: the ROUTING tab's Job Setup and Machine
Setup, the design's tools, and toolpaths over the design's sketches. Every `routing.*` command
reads and writes with the same call: no parameters read the design, any given are written and the
rest stay; a refusal leaves the design unchanged, and a write is one undo step. `engine.describe`
carries every field.

## The flow

`crates/ui-egui/tests/scenarios/routing_profile_and_export.json` drives the whole loop headless:

1. **Job Setup** (`routing.job_setup`): the stock (`width`, `height`, `thickness`, in mm), the
   datum (a corner or the centre), Z zero (the surface or the bed), flip, resolution and the
   model's gap above or below the stock.
2. **Machine Setup** (`routing.machine_setup`): safe Z, plunge gap, home and return-home, tool
   change (`pause` or `m6`), spindle start and delay, and the controller's `dialect` (grbl, mach,
   masso, linux_cnc, marlin).
3. **Tools**: `routing.tool.add` with `name`, `kind` (end_mill, ball_nose, bull_nose,
   tapered_ball_nose, v_bit, drill, thread_mill) and its diameters. Tool libraries keep sets of
   tools in the per-user data folder: `routing.library.new`, `.open`, `.save` and `.import` bring
   them into the design. `routing.library.open {"name": "Starter tools"}` gives common tools of
   every kind with cutting data.
4. **Sketch** the regions to cut (the modeling skill), on the stock's plane.
5. **Toolpaths**, one command per row: `routing.toolpath.profile` cuts a closed sketch's outline,
   `.pocket` empties a region, `.vcarve` engraves, `.drill` makes holes, `.drill_bank`
   drills rows of them with a machine's head of several drills (`drill_bank` in `routing.machine.edit`), `.prism` and `.chamfer`
   cut prismatic features, `.roughing_3d` and `.finishing_3d` cut the model's surfaces,
   `.rounding` turns the job's square blank round on a rotary axis (no `sources`; `rotary` in `routing.machine.edit`),
   `.laser_picture` burns one `canvas`'s picture with a laser. Rows are
   managed with `.enable`, `.move`, `.duplicate`, `.rename` and `.delete`, in cutting order.
   Several of one part: draw it once and give each of its toolpaths `copies`
   (`{"columns": 3, "rows": 2, "spacing_x": 120, "spacing_y": 80}`, the original counted).
   Several with one tool: `routing.toolpath.merge` cuts them in one go, in one file.
6. **Check** with `routing.list` (read-only): every row in cutting order with its state —
   `up_to_date`, `stale`, `never_computed` or `needs_attention` — and the why of the last.
   `routing.toolpath.regenerate` with `wait` recomputes the job.
7. **Export** with `routing.export_gcode`: `path` is the folder, `toolpaths` the rows to write
   (ids or names; omitted means every enabled row), `files` one per `toolpath`, per `tool`, or one
   for the whole `job`, and `numbered` numbers each file after what it holds. It refuses a tool
   with no cutting data for the job's material (`cutting_data: "missing"` in `routing.list`): add
   it with `routing.tool.edit` (`feed`, `plunge_feed`, `rpm` and `pass_depth` together), never a
   guess. Materials: `routing.material.list`.

## Checks before the G-code goes out

- `routing.list`: read the states — a `needs_attention` row carries its why, and a `stale` row's
  sources have moved since it was computed.
- Open the `.nc` it writes and read the G-code before the spindle turns.

## Traps

- Export computes each toolpath from its sources as they are now; a row that cannot be computed
  fails the export — fix its `why` first.
- Edit a sketch and the rows over it go `stale`: regenerate before you trust the states and the
  estimate the panel shows.
- Export needs a job with toolpaths.
- A 2D or V-carve toolpath (profile, pocket, V-carve, drill, chamfer, quick engrave, fluting) with
  one `body` source beside its sketch sources is laid onto that body's surface (the form's *Lay
  onto body*): each move goes as far below the surface as it was below the stock's top. The
  surface is read under the tool's centre only, so on a steep or curved surface the side of the
  tool can cut deeper or shallower than asked. Keep it for gentle surfaces, and check the cut.
- Depths are always measured down from the stock's top. Z zero (surface or bed) only moves the
  program's Z0: never add the thickness to a depth.