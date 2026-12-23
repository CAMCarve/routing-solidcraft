# The CAMCarve Vault

The [CAMCarve Vault](https://github.com/CAMCarve/camcarve-vault) is a separate, free program for
managing tools, machines and materials outside SolidCraft, in a web browser or from a terminal. You
don't need it: the ROUTING tab's panels edit the same things. It is useful for a workshop with
several computers, or for editing many tools at once.

It uses the same files, and starts from the same tools, machines and materials:

| In the Vault | In SolidCraft |
|---|---|
| Tools | Tool Library panel: tool libraries, one file each |
| Machines | Machines panel, **Import…** and **Export…** (`machines.json`) |
| Materials | Materials panel, **Import…** (`materials.json`) |

## Moving things between them

- **From the Vault to SolidCraft**: **Import** the file in the matching panel. Nothing you have is
  changed by itself: what differs stays as you have it, and the panel says which.
- **From SolidCraft to the Vault**: export the machines from the Machines panel, or open a tool
  library's file in the Vault.

Each tool, machine and material has a hidden id that both programs keep, so renaming one in either
place breaks no link.

The Vault can also open SolidCraft's own data folder. Close SolidCraft's panels first, and keep a
copy of the folder: the last program to save wins.

A design keeps its own copy of the tools, machine and material it uses. After a change in the
library, pick them again in the design to take it.
