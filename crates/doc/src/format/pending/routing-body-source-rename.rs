//! A toolpath's `{"type": "body"}` source may gain `"picked_as"` (string): the name the body was
//! picked by, written when the body is renamed (CAMCarve/routing#99). Renaming a body now renames
//! the toolpath sources that name it, as SolidCraft's other records that name a body are renamed,
//! and the toolpath's fingerprint reads `picked_as`, so a rename alone leaves it up to date. The
//! field is left out while the body has the name it was picked by, so every older design reads
//! and writes as before. The last release ignores the field: there a renamed body's source names
//! the new name, which it finds, and the toolpath shows as out of date until it is computed again.
