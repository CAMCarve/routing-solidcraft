# The routing laser's controller scope

**Decision (2026-12-20, CAMCarve/routing#68 — project 2 of 8 in the December 2026 laser plan):**
the laser G-code export is written for the GRBL family only — GRBL and its kin, grblHAL and
FluidNC. Ruida DSP, Trocen, galvo scanners and vendor protocols are out of scope. Nothing later in
the laser track plans for them; reaching one is a new decision recorded here, not a setting.

## Why the family, and only the family

- The laser writer is GRBL's spelling by construction: `G21 G90 G17`, `M3`/`M4`, `M17`, `M8`/`M9`,
  `M5`, `M2`, S-scaled power, no Z ever. `MachineSetup.dialect` never reaches it — #68 makes the
  one dialect honest; it does not add dialects.
- Every laser default in the model targets the xTool D1 Pro, a GRBL laser: `LaserSetup` starts at
  S1000 full power, M4, M17 — the D1 Pro's own numbers.
- A DSP or galvo controller does not read GRBL G-code at all. Writing for one means a new writer,
  a new dialect and machine knowledge the design does not hold — a project of its own.

## What the file and the export say

The exported laser file carries its assumptions in its head (#68):

- a GRBL-family controller — GRBL, grblHAL, FluidNC — in laser mode, `$32=1`;
- `$30`, the machine's maximum spindle speed, set to the design's `s_max`, the file's full-power
  S. GRBL clamps S at `$30`, so a machine whose `$30` differs makes every power percent come out
  wrong;
- M4, where the setup uses dynamic power;
- focus set by hand: Z is never emitted, and the file is not for a router.

The export's warnings name the same settings once per export, so a panel or sender that reads only
the warnings cannot miss them. What is compared is the design's own declaration: SolidCraft never
reads the machine's actual `$30` — there is no connection, and no machine library to look it up
in. A registry of machines with their declared settings would upgrade the warning from "what the
file assumes" to "what your machine declares"; that is a feature of its own, not part of #68.

## What a non-GRBL user gets

Explicit, not silent: the file says in its head what it was written for, the export warns, and a
Ruida, Trocen or galvo controller will not run it — no setting here changes that. Such a machine
needs its own post-processor, or software that speaks its protocol.

## What stays out of scope

- Per-dialect laser writers (Ruida DSP, Trocen, galvo, vendor protocols).
- `MachineSetup.dialect` reaching the laser writer — deliberately ignored (#68's acceptance).
- Reading or setting the machine's settings (`$30`, `$32`) over a connection: the file states what
  must be true instead.
- Emitting Z or focus moves — the laser's focus is set by hand, always.