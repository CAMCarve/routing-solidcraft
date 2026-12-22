//! A tool's cutting data and tool numbers link to their machine by its hidden id (#93):
//! `"machine_id": "..."` beside `"machine"` in each `cutting` row and each `numbers` entry of the
//! routing tools, and in the tool library files the same way. `machine` stays the machine's name,
//! as a label and for Carvepath and tooldb, which read it. A row is written with an id only when
//! the job's machine was picked from the machine library, so every older design saves the same
//! bytes and needs no step: its rows go by the machine's name, in any case, as before, and gain
//! the id when a write names the machine (a rename gives it to them). New machines get a GUID for
//! their id, not one made from their name; the starter machines keep theirs. The last release
//! opens a design with ids with the newer-file warning and matches its rows by name as before; it
//! does not keep the ids when it saves, so the rows go by the name again until the next write
//! names the machine.
//! A toolpath's tool also keeps `"machine"` and `"machine_id"`, the machine its feeds were for,
//! beside `"material"`, so a job moved to another machine takes that machine's feeds. A tool
//! without them (every older design) is any machine's, as before.
