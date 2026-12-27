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

1. **Job Setup** (`routing.job_setup`): the stock, its datum and Z zero.
2. **CNC Setup** (`routing.machine_setup`): safe Z, tool change and the controller's `dialect`.
3. **Tools**: `routing.tool.add`, or a library: `routing.library.open {"name": "Starter tools"}`
   gives common tools of every kind with cutting data.
4. **Sketch** the regions to cut (the modeling skill), on the stock's plane.
5. **Toolpaths**, one command per row: `routing.toolpath.profile` cuts a closed sketch's outline,
   `.pocket` empties a region, `.vcarve` engraves, `.drill` makes holes. Rows are managed with
   `.enable`, `.move`, `.reorder`, `.duplicate`, `.rename` and `.delete`, in cutting order.
6. **Check** with `routing.list` (read-only): every row in cutting order with its state —
   `up_to_date`, `stale`, `never_computed` or `needs_attention` — and the why of the last.
   `routing.toolpath.regenerate` with `wait` recomputes the job.
7. **Export** with `routing.export_gcode`. It refuses a tool with no cutting data for the job's
   material: add it with `routing.tool.edit`, never a guess.

`reference.md` beside this file has each step's fields, every toolpath kind, the copies, the
merging and the export's options.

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
- Depths are always measured down from the stock's top. Z zero (surface or bed) only moves the
  program's Z0: never add the thickness to a depth.
