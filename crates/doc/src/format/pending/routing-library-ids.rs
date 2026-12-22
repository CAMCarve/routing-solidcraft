//! Tool libraries link by a hidden id (#98). A tool library file SolidCraft writes gains
//! `"id": "..."` (a GUID), given when it is made, saved, imported or first opened; the job setup
//! gains `"library_id"` beside `"library"`, and a machine in the machine library gains
//! `"library_id"` beside its `"library"`. A design or machine with the id finds its library by it,
//! whatever the file is called now, and by the name when the folder holds no library with the id.
//! Every older design and machine library saves the same bytes and needs no step: without the id
//! the library is found by its name, as before. The last release opens a design or library with
//! the ids as before, by the name; it does not keep the ids when it saves.
