# Machines

SolidCraft keeps a library of the machines you cut on, in your data folder and not in a design. It
starts with a generic GRBL router and an xTool D1 Pro laser. A job picks one of them, and the
machine's settings, its tool library and its cutting data come with it.

## The machine library

The **Machines** panel (the ROUTING tab's Machines button, `routing.machine.list`) lists the
machines. Add, edit, copy or delete one there, or with `routing.machine.add`, `.edit`, `.copy` and
`.delete`. `routing.machine.restore_starters` adds back the starter machines you deleted and
changes none you have.

A machine has:

- a name and notes;
- its kind: a spindle (a router), a laser, or both;
- the G-code settings a job takes from it: the controller's dialect, the program's units (or none,
  so that it follows the job's), the tool change and
  [where tools are changed](routing.md#where-tools-are-changed), the spindle start and wait, the
  clearance (Z1) and plunge (Z2) heights, home and return-home;
- the laser's settings: the S value for full power (GRBL's `$30`), M4, steppers, air assist;
- its limits, each one optional: the X, Y and Z travel, the fastest spindle speed and the fastest
  feed;
- its [drill head](routing-drill-bank.md), if it has one: several drills that go down together;
- its [rotary axis](routing-rounding.md), if it has one;
- its default tool library: one from the tool library folder, which several machines
  may share.

Each machine has a hidden id, which designs and cutting data link to. Rename a machine as often as
you like: nothing that uses it needs linking again.

## A job picks a machine

**CNC Setup** (`routing.machine_setup`) starts with the machine. Pick one, and the form fills
with its settings:

```text
routing.machine.add {"name": "Shop router", "spindle": true, "max_rpm": 24000, "travel_x": 600, "travel_y": 400, "travel_z": 100}
routing.machine_setup {"machine": "Shop router"}
```

The design keeps its own copy of the machine as it was picked, so it opens and exports the same on
another computer. A setting changed in the form is the job's own: it is marked *(this job's own)*,
and the row's reset puts the machine's value back. **Reset all** puts every setting back.

When the machine is edited later, CNC Setup says so. **Update** takes the machine's new
settings and keeps the job's own:

```text
routing.machine.edit {"machine": "Shop router", "safe_z": 8}
routing.machine_setup {"update": true}
```

**Save to machine** writes the job's settings into the machine, after asking, so every job that
picks it later starts from them. A job's settings never go back to the machine any other way.
**New** makes a machine from the form, and **Delete** takes the picked machine out of the library:
designs that use it keep their copy.

## What follows the machine

- **The tool library.** A pick gives the job the machine's tool library, unless the design already
  has one, which it keeps. A machine whose tool library is not in the folder is refused, and
  nothing changes.
- **Cutting data and tool numbers.** A tool keeps its speeds, feeds and number for each machine.
  Change the job's machine and the toolpaths are marked out of date, then cut with the new
  machine's data. A tool with no data of the new machine's own uses its data for the job's material
  from another machine; one with none for the material at all stops the export.

## The export checks

The G-code export checks the job against its machine:

- A router toolpath on a machine with no spindle, or a laser toolpath on a machine with no laser,
  stops the export. The message names the toolpath and the machine.
- A laser job whose full power is not the machine's `$30` is warned of, with both numbers. The
  laser file's head names the machine and its `$30`.
- The material, or the toolpaths' reach, larger than the machine's travel; a spindle speed above
  its fastest; a feed above its fastest feed: each is a warning, never a refusal. A limit that is
  not set is never checked.

A design with no machine from the library exports as before.

## Moving machines to another computer

**Export…** in the Machines panel (`routing.machine.export`) writes your machines to a file. Give
`machines` to write only some of them. **Import…** (`routing.machine.import`) reads such a file:

```text
routing.machine.export {"path": "machines.json"}
routing.machine.import {"path": "machines.json"}
```

A machine you already have, with the same id but other settings, stays as you have it, and the panel
asks which to replace with the file's (`replace` lists their ids). One whose name another of
your machines has is left out, and the panel says which. A file from a newer SolidCraft, or one that
can't be read, is refused, and nothing is written.

## Plugins

A plugin reads the job's machine through `routing.list`: its `machine` field gives the design's
copy, with its kind and its settings and limits. It reads your machines through
`routing.machine.list`. Neither needs the file grant. Every command that changes the library, and
import and export, need it.
