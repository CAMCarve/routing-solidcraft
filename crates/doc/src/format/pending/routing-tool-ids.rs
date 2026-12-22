//! A toolpath's tool keeps the design tool's hidden id (#97): `"tool_id": "..."` beside
//! `"library_name"` in each tool a toolpath holds, so a renamed tool keeps its toolpaths, and
//! another tool given the old name is not theirs. New design tools get a GUID for their id, not
//! one made from their name; tools from a tool library keep the ids they came with. Every older
//! design saves the same bytes and needs no step: a tool without `tool_id` is found by its library
//! name, else its number, as before, and gains the id when the toolpath next takes its tool. The
//! last release opens a design with ids with the newer-file warning and finds the tools by name
//! as before; it does not keep the ids when it saves.
