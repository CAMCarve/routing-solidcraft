//! Fields a library file holds that this SolidCraft does not know, kept when the file is written
//! again: another program, or a later SolidCraft of the same format, wrote them, and they are its
//! to lose.
//!
//! A field is unknown when the file has it and the file as this SolidCraft reads it does not. What
//! has a hidden id (a tool, a machine, a material) is matched by it wherever it stands; a row
//! without one (cutting data, tool numbers) by its content, else by what it is for.
//!
//! A file that keeps such fields is written with the keys of every object in alphabetical order; one
//! with none keeps SolidCraft's own order. Neither changes what the file says.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::{Map, Value};

/// How deep a file's values are followed: far past any library's own.
const DEEPEST: usize = 32;

/// What names a row that has no id of its own.
const ROW_KEYS: [&str; 4] = ["material_id", "material", "machine_id", "machine"];

/// A file as it stands beside the same file as this SolidCraft reads it.
pub(crate) struct Held {
    file: Value,
    read: Value,
}

impl Held {
    /// The file `bytes`, which was read as `read`. `None` for one that is no JSON.
    pub(crate) fn of(bytes: &[u8], read: &impl Serialize) -> Option<Self> {
        Some(Self { file: serde_json::from_slice(bytes).ok()?, read: serde_json::to_value(read).ok()? })
    }
}

/// One object of a file: as the file has it, and as it was read.
type Pair<'a> = (&'a Map<String, Value>, &'a Map<String, Value>);

/// The file `text` with the unknown fields of `held` put back where they were, the first of the
/// files to have a thing answering for it. `text` as it is when there are none.
pub(crate) fn kept(text: String, held: &[Held]) -> String {
    let Ok(mut new) = serde_json::from_str::<Value>(&text) else { return text };
    let mut by_id: HashMap<&str, Vec<Pair>> = HashMap::new();
    for h in held {
        index(&h.file, &h.read, &mut by_id, 0);
    }
    let mut found = false;
    for h in held {
        found |= put_back(&mut new, &h.file, &h.read, &by_id, 0);
    }
    if found { serde_json::to_string_pretty(&new).unwrap_or(text) } else { text }
}

fn id_of(map: &Map<String, Value>) -> Option<&str> {
    map.get("id").and_then(Value::as_str).filter(|id| !id.is_empty())
}

fn index<'a>(file: &'a Value, read: &'a Value, by_id: &mut HashMap<&'a str, Vec<Pair<'a>>>, depth: usize) {
    if depth > DEEPEST {
        return;
    }
    match (file, read) {
        (Value::Object(f), Value::Object(r)) => {
            if let Some(id) = id_of(r) {
                by_id.entry(id).or_default().push((f, r));
            }
            for (key, value) in f {
                if let Some(known) = r.get(key) {
                    index(value, known, by_id, depth + 1);
                }
            }
        }
        (Value::Array(f), Value::Array(r)) if f.len() == r.len() => f.iter().zip(r).for_each(|(f, r)| index(f, r, by_id, depth + 1)),
        _ => {}
    }
}

/// Puts what `file` has and `read` lacks into `new`. Whether anything was.
fn put_back(new: &mut Value, file: &Value, read: &Value, by_id: &HashMap<&str, Vec<Pair>>, depth: usize) -> bool {
    if depth > DEEPEST {
        return false;
    }
    match (new, file, read) {
        (Value::Object(new), Value::Object(file), Value::Object(read)) => put_fields(new, (file, read), by_id, depth),
        (Value::Array(new), Value::Array(file), Value::Array(read)) => {
            // The rows as the file has them, where it was read row for row.
            let rows: Vec<Pair> = if file.len() == read.len() {
                file.iter().zip(read).filter_map(|(f, r)| Some((f.as_object()?, r.as_object()?))).collect()
            } else {
                Vec::new()
            };
            let mut found = false;
            for item in new.iter_mut() {
                let Some(item) = item.as_object_mut() else { continue };
                let same = match id_of(item).map(str::to_string) {
                    Some(id) => by_id.get(id.as_str()).and_then(|all| all.iter().find(|(_, r)| *r == &*item).or_else(|| all.first())).copied(),
                    None => row_of(item, &rows),
                };
                if let Some(pair) = same {
                    found |= put_fields(item, pair, by_id, depth + 1);
                }
            }
            found
        }
        _ => false,
    }
}

fn put_fields(new: &mut Map<String, Value>, (file, read): Pair, by_id: &HashMap<&str, Vec<Pair>>, depth: usize) -> bool {
    let mut found = false;
    for (key, value) in file {
        match (new.get_mut(key), read.get(key)) {
            (Some(new), Some(known)) => found |= put_back(new, value, known, by_id, depth + 1),
            (None, None) => {
                new.insert(key.clone(), value.clone());
                found = true;
            }
            // Known, and taken away or given since: as it is now.
            _ => {}
        }
    }
    found
}

/// The row `item` was: the same content, else the one row for the same material and machine, or of
/// the same name.
fn row_of<'a>(item: &Map<String, Value>, rows: &[Pair<'a>]) -> Option<Pair<'a>> {
    if let Some(same) = rows.iter().find(|(_, r)| *r == item) {
        return Some(*same);
    }
    let keys: &[&str] = if ROW_KEYS.iter().any(|k| item.contains_key(*k)) { &ROW_KEYS } else { &["name"] };
    let mut alike = rows.iter().filter(|(_, r)| keys.iter().any(|k| r.contains_key(*k)) && keys.iter().all(|k| r.get(*k) == item.get(*k)));
    alike.next().filter(|_| alike.next().is_none()).copied()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    fn held(file: Value, read: Value) -> Held {
        Held { file, read }
    }

    #[test]
    fn unknown_fields_go_back_where_they_were() {
        let file = json!({"maker": "Shop", "groups": [
            {"name": "A", "tools": [{"id": "1", "name": "Flat", "coating": "TiN", "gone": null, "cutting": [{"material": "MDF", "feed": 1.0, "chip": 0.1}]}]},
            {"name": "B", "tools": [], "colour": "red"},
        ]});
        let read = json!({"groups": [
            {"name": "A", "tools": [{"id": "1", "name": "Flat", "cutting": [{"material": "MDF", "feed": 1.0}]}]},
            {"name": "B", "tools": []},
        ]});
        // The tool moved to the other group, and its row has another feed; a new tool has nothing.
        let new = json!({"groups": [
            {"name": "A", "tools": [{"id": "2", "name": "Ball", "cutting": []}]},
            {"name": "B", "tools": [{"id": "1", "name": "Flat bit", "cutting": [{"material": "MDF", "feed": 2.0}]}]},
        ]});
        let out: Value = serde_json::from_str(&kept(new.to_string(), &[held(file, read)])).unwrap();
        assert_eq!(out["maker"], "Shop");
        assert_eq!(out["groups"][1]["colour"], "red");
        let tool = &out["groups"][1]["tools"][0];
        assert_eq!((&tool["coating"], &tool["name"]), (&json!("TiN"), &json!("Flat bit")));
        assert_eq!(tool["cutting"][0], json!({"material": "MDF", "feed": 2.0, "chip": 0.1}));
        assert_eq!(out["groups"][0]["tools"][0], json!({"id": "2", "name": "Ball", "cutting": []}));
    }

    /// A field SolidCraft knows and has taken away stays away, and a file with nothing unknown is
    /// written as it is, to the byte.
    #[test]
    fn known_fields_are_as_they_are_now() {
        let text = "{\"id\":  \"1\"}".to_string();
        let had = held(json!({"id": "1", "units": "mm"}), json!({"id": "1", "units": "mm"}));
        assert_eq!(kept(text.clone(), &[had]), text);
    }

    /// Two files hold the machine: the one it was taken from answers for it.
    #[test]
    fn the_file_a_thing_came_from_answers_for_it() {
        let file =
            |feed: f64, by: &str| held(json!({"machines": [{"id": "1", "feed": feed, "by": by}]}), json!({"machines": [{"id": "1", "feed": feed}]}));
        let new = |feed: f64| json!({"machines": [{"id": "1", "feed": feed}]}).to_string();
        let by = |feed: f64| {
            serde_json::from_str::<Value>(&kept(new(feed), &[file(1.0, "mine"), file(2.0, "theirs")])).unwrap()["machines"][0]["by"].clone()
        };
        assert_eq!((by(1.0), by(2.0)), (json!("mine"), json!("theirs")));
    }
}
