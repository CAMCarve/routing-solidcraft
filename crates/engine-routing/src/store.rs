//! The files a user's machines, materials and tool libraries are kept in: how each is read, written
//! and shown to a caller kept to some folders. What a file holds, and the words a refusal names it
//! by, are its own module's.
//!
//! A file is written whole or not at all, as the app writes its designs, and with what another
//! program keeps in it still there.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use solidcraft_engine::io::{safe_write, vfs};
use solidcraft_engine::params::bad;
use solidcraft_engine::{EngineError, Result};

use crate::opt_str;
use crate::unknown::{Held, kept};

/// The largest file read: the starter sets are some kilobytes.
pub(crate) const MAX_BYTES: usize = 8 << 20;

/// SolidCraft's per-user data folder, or a refusal naming `what` was to be kept there.
pub(crate) fn folder(what: &str, cmd: &str) -> Result<PathBuf> {
    solidcraft_engine::recovery::data_dir().ok_or_else(|| bad(cmd, format!("this system has no per-user data folder to keep {what} in")))
}

/// The bytes of `file`, which a refusal calls `what`.
pub(crate) fn read(file: &str, what: &str, cmd: &str) -> Result<Vec<u8>> {
    vfs::read(file, MAX_BYTES).map_err(|e| bad(cmd, format!("{what} can't be read: {e}")))
}

/// The text of a file's `bytes`, which a refusal calls `what`.
pub(crate) fn text<'a>(bytes: &'a [u8], what: &str, cmd: &str) -> Result<&'a str> {
    std::str::from_utf8(bytes).map_err(|_| bad(cmd, format!("{what} isn't UTF-8 text")))
}

/// `file` as it stands, for what in it SolidCraft does not know. `None` when there is none, or it
/// can't be read.
pub(crate) fn held<T: Serialize>(file: &str, parse: impl FnOnce(&[u8]) -> Result<T>) -> Option<Held> {
    let bytes = vfs::exists(file).then(|| vfs::read(file, MAX_BYTES).ok()).flatten()?;
    Held::of(&bytes, &parse(&bytes).ok()?)
}

/// Write `text` to `file`, whole or not at all, keeping what `held` has that SolidCraft does not
/// know. A refusal calls the file `what`.
pub(crate) fn write(file: &str, text: String, held: &[Held], what: &str, cmd: &str) -> Result<()> {
    safe_write::write_atomic(Path::new(file), kept(text, held).as_bytes(), false).map_err(|e| bad(cmd, format!("{what} can't be written: {e}")))
}

/// Make the folder `dir`, which a refusal calls `what`, where it is not there yet.
pub(crate) fn make_folder(dir: &Path, what: &str, cmd: &str) -> Result<()> {
    vfs::create_dir_all(&dir.to_string_lossy()).map_err(|e| bad(cmd, format!("{what} can't be made: {e}")))
}

/// A hidden id nothing `taken` names has. `what` is the thing it is for.
pub(crate) fn new_id(what: &str, cmd: &str, taken: impl Fn(&str) -> bool) -> Result<String> {
    for _ in 0..4 {
        let id = solidcraft_doc::ids::new_object_id().map_err(|e| EngineError::Internal(cmd.to_string(), e.to_string()))?.encode();
        if !taken(&id) {
            return Ok(id);
        }
    }
    Err(EngineError::Internal(cmd.to_string(), format!("no {what} id free")))
}

/// The call's `path`, a .json file. `what` says what file it is to be, and `not` how one that is no
/// .json file is refused.
pub(crate) fn json_path(p: &Value, what: &str, not: &str, cmd: &str) -> Result<String> {
    let path = opt_str(p, "path", cmd)?.filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(cmd, format!("`path` is required: {what}")))?;
    let ext = Path::new(&path).extension().and_then(|e| e.to_str()).unwrap_or_default();
    if ext.eq_ignore_ascii_case("json") { Ok(path) } else { Err(bad(cmd, format!("{path} {not}"))) }
}

/// Run `f`, which lists what the app keeps in its own folder `dir`, for a caller kept to some
/// folders too (a plugin, or an agent): `f` takes no path from the caller. Such a caller is not
/// told where the folder is, and is told why when `f` refuses.
pub fn app_files(dir: &Path, cmd: &str, f: impl FnOnce() -> Result<Value>) -> Result<Value> {
    if vfs::current_scope().is_none() {
        return f();
    }
    let mut reply = vfs::scoped(None, f).map_err(|e| {
        let why = match e {
            EngineError::BadParams { msg, .. } => msg,
            other => other.to_string(),
        };
        bad(cmd, why.replace(&*dir.to_string_lossy(), "SolidCraft"))
    })?;
    hide_folder(&mut reply, &dir.to_string_lossy());
    Ok(reply)
}

fn hide_folder(v: &mut Value, dir: &str) {
    match v {
        Value::String(s) if s.contains(dir) => *s = s.replace(dir, "SolidCraft"),
        Value::Array(items) => items.iter_mut().for_each(|i| hide_folder(i, dir)),
        Value::Object(fields) => fields.values_mut().for_each(|i| hide_folder(i, dir)),
        _ => {}
    }
}
