# Routing: the toolpaths

One command per toolpath, all under `routing.toolpath.`; `engine.describe` carries every field.

## Job, CNC Setup and tools

- `routing.job_setup`: the stock (`width`, `height`, `thickness`, in mm), the datum (a corner or
  the centre), Z zero (the surface or the bed), flip, resolution and the model's gap above or
  below the stock.
- `routing.machine_setup`: safe Z, plunge gap, home and return-home, tool change (`pause` or
  `m6`), spindle start and delay, and the controller's `dialect` (grbl, mach, masso, linux_cnc,
  marlin).
- `routing.tool.add`: `name`, `kind` (end_mill, ball_nose, bull_nose, tapered_ball_nose, v_bit,
  drill, thread_mill) and its diameters. Tool libraries keep sets of tools in the per-user data
  folder: `routing.library.new`, `.open`, `.save` and `.import` bring them into the design.
- `routing.toolpath.reorder` moves several rows together before another (`before`) or to the end,
  keeping their order.

## The kinds

- `.profile` cuts a closed sketch's outline; `.pocket` empties a region; `.vcarve` engraves.
- `.drill` makes holes. `.drill_bank` drills rows of them with a machine's head of several drills
  (`drill_bank` in `routing.machine.edit`).
- `.prism` and `.chamfer` cut prismatic features.
- `.roughing_3d` and `.finishing_3d` cut the model's surfaces.
- `.rounding` turns the job's square blank round on a rotary axis (no `sources`; `rotary` in
  `routing.machine.edit`).
- `.laser_picture` burns one `canvas`'s picture with a laser.
- `.keyhole` cuts a hanging slot from each circle's centre with a keyhole bit (`kind: keyhole`,
  its `neck_diameter` set): `depth` more than the head's height, `length` and `angle_deg`.
- `.texture` scoops a hand-tooled surface over closed shapes with a round-nosed bit: rows of
  short strokes (`depth`, `length`, `spacing`, `angle_deg`), `spread` (0 to 1) to vary them and
  `seed` to repeat them.
- `.moulding` sweeps a cross-section, one open line in a sketch of its own (`section_sketch`),
  along rails (`profiles` or `curves` sources), finished with a ball nose and roughed with
  `rough_tool` if given. Side 1 only.
- `.drag_knife` cuts sheet along `curves` or `profiles` sources with a drag knife (`kind:
  drag_knife`, its `blade_offset` set, no speed): `overcut` at least the offset closes a shape.
- `.sketch_carve` gives lines the look of a pencil sketch with a V-bit: short wandering strokes
  (`length`, `spacing`, `wander`, `layers` up to 5), `hatch: across` for hatching, `seed`.

## Several parts, or several toolpaths at once

- Several of one part: draw it once and give each of its toolpaths `copies`
  (`{"columns": 3, "rows": 2, "spacing_x": 120, "spacing_y": 80}`, the original counted).
- Several with one tool: `routing.toolpath.merge` cuts them in one go, in one file.

## Laid onto a surface

A 2D or V-carve toolpath (profile, pocket, V-carve, drill, chamfer, quick engrave, fluting) with
one `body` source beside its sketch sources is laid onto that body's surface (the form's *Lay
onto body*): each move goes as far below the surface as it was below the stock's top. The
surface is read under the tool's centre only, so on a steep or curved surface the side of the
tool can cut deeper or shallower than asked. Keep it for gentle surfaces, and check the cut.

## Export

`routing.export_gcode`: `path` is the folder, `toolpaths` the rows to write (ids or names;
omitted means every enabled row), `files` one per `toolpath`, per `tool`, or one for the whole
`job`, and `numbered` numbers each file after what it holds. A tool with no cutting data for the
job's material (`cutting_data: "missing"` in `routing.list`) is refused: set `feed`,
`plunge_feed`, `rpm` and `pass_depth` together with `routing.tool.edit`. Materials:
`routing.material.list`.
