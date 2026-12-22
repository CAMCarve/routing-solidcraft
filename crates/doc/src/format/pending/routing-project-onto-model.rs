//! A Profile, Pocket, V-carve, Drilling, Chamfer, Quick Engrave or Fluting toolpath may now
//! have one `{"type": "body"}` source beside its sketch sources (CAMCarve/routing#81): the cut
//! is laid onto that body's surface, its depths measured from it. No field is added, and a design
//! without such a source cuts as before. The last release refuses a 2D toolpath with a body
//! source, as it refused one before.
