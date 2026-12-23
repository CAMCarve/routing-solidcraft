//! `routing.library.*`: tool libraries, kept as JSON files in the tool library folder in
//! SolidCraft's per-user data folder (`tool-libraries` beside `plugins` and `generators`), in the
//! format P2.2 reads and writes (`solidcraft_feature_routing::Library`).
//!
//! A library reaches a design by `open` (or `new` and `import`, which open what they make): its
//! tools are copied into the design's own tools, so the design stays complete on its own and the
//! toolpath and tool commands read no file. `save` writes the design's tools back. Files are read
//! through SolidCraft's file layer (`io::vfs`) and written whole or not at all
//! (`io::safe_write::write_atomic`), as the app's other files are. Where the system has no
//! per-user data folder (the browser today) the commands refuse, and the design's tools still
//! work. The first command to run makes the folder with the starter set in it ([`STARTER`]).
//!
//! The commands that take a folder are also given one (`*_in`), so a test runs them on a
//! temporary folder rather than the user's (the engine's tests reach them through engine-app's
//! `routing_libraries`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use solidcraft_doc::routing::RoutingJob;
use solidcraft_engine::io::vfs;
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{LibraryListed, LibraryOpened, LibrarySaved, ListedToolLibrary, RoutingToolPart, ToolDiffers};
use solidcraft_engine::{EngineError, Result, Session};
use solidcraft_feature_routing::{LibTool, Library, NumberClash, number_clash, starter};

use crate::tools::MAX_TOOLS;
use crate::unknown::{Held, kept};
use crate::{opt_bool, opt_str, reject_unknown_fields, value_of};

pub(crate) const OPEN: &str = "routing.library.open";
pub(crate) const SAVE: &str = "routing.library.save";
pub(crate) const NEW: &str = "routing.library.new";
pub(crate) const IMPORT: &str = "routing.library.import";
pub(crate) const LIST: &str = "routing.library.list";

/// The largest library file read: the starter set is about 20 KB.
const MAX_BYTES: usize = 8 << 20;
/// The most libraries listed from the folder.
const MAX_LISTED: usize = 256;
/// The most files of any kind the folder is read for: well past [`MAX_LISTED`], so a few stray
/// files (a temporary file of an interrupted write, a note) never stop the libraries being listed.
const MAX_FILES: usize = 4_096;
/// The longest library name, in characters.
const MAX_NAME: usize = 64;
/// The group new tools are saved to in a library, made when it has none of that name.
const HOME_GROUP: &str = "My tools";
/// The library the tool library folder is made with: the starter set, so a new user has tools to
/// start from.
pub const STARTER: &str = "Starter tools";
/// The file that says the starter library has the cutting data the set gained after it first
/// shipped, so it is added once and an entry the user deletes stays deleted. The next data to be
/// added takes the next number.
const STARTER_DATA_ADDED: &str = ".starter-data-1";

/// The tool library folder: `tool-libraries` in SolidCraft's per-user data folder, or `None`
/// where the system has none.
pub fn folder() -> Option<PathBuf> {
    solidcraft_engine::recovery::data_dir().map(|d| d.join("tool-libraries"))
}

fn folder_or_refuse(cmd: &str) -> Result<PathBuf> {
    folder().ok_or_else(|| bad(cmd, "this system has no per-user data folder to keep tool libraries in"))
}

/// A library name as given: trimmed, 1 to 64 letters, digits, spaces, `-`, `_` or `.`, not
/// starting with `.`, and not a name Windows keeps for a device. It is the file's name without
/// `.json`, so it can never name a path outside the folder.
fn checked_name(name: &str, cmd: &str) -> Result<String> {
    let name = name.trim();
    let named = name.strip_suffix(".json").unwrap_or(name).trim_end();
    if named.is_empty() {
        return Err(bad(cmd, "`name` must not be empty"));
    }
    if named.chars().count() > MAX_NAME {
        return Err(bad(cmd, format!("`name` is longer than {MAX_NAME} characters")));
    }
    if !named.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.')) || named.starts_with('.') || named.ends_with('.') {
        return Err(bad(cmd, format!("`{named}` can't be a tool library's name: use letters, digits, spaces, `-`, `_` and `.`")));
    }
    if vfs::is_windows_device_name(named) {
        return Err(bad(cmd, format!("`{named}` is a name Windows keeps for a device")));
    }
    Ok(named.to_string())
}

/// A new library's hidden id (#98): a GUID, never shown.
fn new_id(cmd: &str) -> Result<String> {
    Ok(solidcraft_doc::ids::new_object_id().map_err(|e| EngineError::Internal(cmd.to_string(), e.to_string()))?.encode())
}

/// The library a design or a machine links to (#98): the one in `dir` with the id `id` whatever
/// its file is called now, else the one named `name`, as the folder spells it. A library that
/// can't be read is no library the id could find.
pub(crate) fn locate(dir: &Path, id: Option<&str>, name: &str, cmd: &str) -> Result<String> {
    let named = spelled(dir, name, cmd)?;
    if let Some(id) = id.filter(|i| !i.is_empty()) {
        // The file of that name first, which holds it unless the file was renamed: one read.
        if read_named(dir, &named, cmd).ok().flatten().is_some_and(|lib| lib.id == id) {
            return Ok(named);
        }
        for have in names_in(dir, cmd)? {
            if read_named(dir, &have, cmd).ok().flatten().is_some_and(|lib| lib.id == id) {
                return Ok(have);
            }
        }
    }
    Ok(named)
}

/// The hidden id of the library `name` in `dir`, when the folder has it and it has one (#98).
pub(crate) fn id_of(dir: &Path, name: &str, cmd: &str) -> Option<String> {
    let name = spelled(dir, name, cmd).ok()?;
    read_named(dir, &name, cmd).ok().flatten().map(|lib| lib.id).filter(|i| !i.is_empty())
}

/// The name as the folder spells it, when it has a library of that name in any case: names are
/// matched without case, so `shop` and `Shop` are one library on every system, whether its disk
/// tells them apart or not. `name` itself when the folder has none.
fn spelled(dir: &Path, name: &str, cmd: &str) -> Result<String> {
    Ok(names_in(dir, cmd)?.into_iter().find(|n| n.to_lowercase() == name.to_lowercase()).unwrap_or_else(|| name.to_string()))
}

fn file_in(dir: &Path, name: &str) -> String {
    dir.join(format!("{name}.json")).to_string_lossy().into_owned()
}

/// The library `name` in `dir`, or `None` when the folder has none of that name.
fn read_named(dir: &Path, name: &str, cmd: &str) -> Result<Option<Library>> {
    let file = file_in(dir, name);
    if !vfs::exists(&file) {
        return Ok(None);
    }
    let bytes = vfs::read(&file, MAX_BYTES).map_err(|e| bad(cmd, format!("the tool library {name} can't be read: {e}")))?;
    parse(&bytes, name, cmd).map(Some)
}

/// A library file's bytes, read and checked as a library file is held to: the format P2.2 reads,
/// every tool's checks, and no more tools than a design keeps.
fn parse(bytes: &[u8], name: &str, cmd: &str) -> Result<Library> {
    let text = std::str::from_utf8(bytes).map_err(|_| bad(cmd, format!("{name} isn't UTF-8 text")))?;
    let lib = Library::parse(text).map_err(|e| bad(cmd, format!("{name}: {}", e.0)))?;
    lib.check().map_err(|e| bad(cmd, format!("{name}: {}", e.0)))?;
    let count = lib.tools().count();
    if count > MAX_TOOLS {
        return Err(bad(cmd, format!("{name} has {count} tools, more than the {MAX_TOOLS} a design keeps")));
    }
    Ok(lib)
}

/// Write `lib` as the library `name` in `dir`, giving it a hidden id first when it has none (#98):
/// every library SolidCraft writes carries one, which designs and machines link to it by.
fn write_named(dir: &Path, name: &str, lib: &mut Library, cmd: &str) -> Result<String> {
    write_from(dir, name, lib, None, cmd)
}

/// [`write_named`] for a library read from the file `from`.
fn write_from(dir: &Path, name: &str, lib: &mut Library, from: Option<Held>, cmd: &str) -> Result<String> {
    if lib.id.is_empty() {
        lib.id = new_id(cmd)?;
    }
    let file = file_in(dir, name);
    // What another program keeps in the file stays in it, whichever file the tools came from.
    let before = vfs::exists(&file).then(|| vfs::read(&file, MAX_BYTES).ok()).flatten();
    let before = before.and_then(|bytes| Held::of(&bytes, &parse(&bytes, name, cmd).ok()?));
    let held: Vec<Held> = from.into_iter().chain(before).collect();
    let text = kept(lib.to_text(), &held);
    vfs::create_dir_all(&dir.to_string_lossy()).map_err(|e| bad(cmd, format!("the tool library folder can't be made: {e}")))?;
    // Written whole or not at all, as the app writes its other files (designs, autosave): a crash
    // mid-write leaves the library as it was, never torn.
    solidcraft_engine::io::safe_write::write_atomic(Path::new(&file), text.as_bytes(), false)
        .map_err(|e| bad(cmd, format!("the tool library {name} can't be written: {e}")))?;
    Ok(file)
}

/// Make the tool library folder with the starter set in it, as [`STARTER`], when the folder is not
/// there yet: the first time any library command runs. In a folder that is there, the starter
/// library gets the data the set has gained since ([`add_starter_data`]) and nothing else is
/// touched, so a user who deletes the starter library keeps it deleted.
/// `Err` says why it could not be written; the command goes on without it.
fn seed(dir: &Path, cmd: &str) -> Result<()> {
    if vfs::exists(&dir.to_string_lossy()) {
        return add_starter_data(dir, cmd);
    }
    write_named(dir, STARTER, &mut starter(), cmd)?;
    mark_starter_data(dir, cmd)
}

/// Add to the starter library the cutting data its tools lack ([`Library::add_starter_data`]),
/// once, after a copy of the file as it was. A library that can't be read is left alone, and a
/// folder without one gets nothing.
fn add_starter_data(dir: &Path, cmd: &str) -> Result<()> {
    if vfs::exists(&dir.join(STARTER_DATA_ADDED).to_string_lossy()) {
        return Ok(());
    }
    let name = spelled(dir, STARTER, cmd)?;
    let Some(mut lib) = read_named(dir, &name, cmd)? else { return Ok(()) };
    if lib.add_starter_data() > 0 {
        back_up(dir, &name, cmd)?;
        write_named(dir, &name, &mut lib, cmd)?;
    }
    mark_starter_data(dir, cmd)
}

fn mark_starter_data(dir: &Path, cmd: &str) -> Result<()> {
    solidcraft_engine::io::safe_write::write_atomic(&dir.join(STARTER_DATA_ADDED), b"", false)
        .map_err(|e| bad(cmd, format!("the tool library folder can't be written: {e}")))
}

/// Copy the library's file beside it, as `name.json.bak` (`.bak2`, ... when that is taken): not a
/// library the folder lists.
fn back_up(dir: &Path, name: &str, cmd: &str) -> Result<()> {
    let file = file_in(dir, name);
    let failed = |e: std::io::Error| bad(cmd, format!("the tool library {name} can't be backed up, so it was not updated: {e}"));
    let bytes = vfs::read(&file, MAX_BYTES).map_err(failed)?;
    let copy = std::iter::once(format!("{file}.bak")).chain((2..).map(|k| format!("{file}.bak{k}"))).find(|f| !vfs::exists(f)).unwrap_or_default();
    solidcraft_engine::io::safe_write::write_atomic(Path::new(&copy), &bytes, false).map_err(failed)
}

/// [`seed`] for a command that reports its own failure: one that writes into the folder refuses
/// when it can't make the folder, and Open names what the folder holds.
fn seed_quietly(dir: &Path, cmd: &str) {
    if let Err(e) = seed(dir, cmd) {
        solidcraft_engine::note!("SolidCraft: the starter tool library could not be written: {e}");
    }
}

/// The names of the libraries in `dir`, sorted; none when the folder is not there yet.
fn names_in(dir: &Path, cmd: &str) -> Result<Vec<String>> {
    let dir = dir.to_string_lossy();
    if !vfs::exists(&dir) {
        return Ok(Vec::new());
    }
    let files = files_in(&dir).map_err(|e| bad(cmd, format!("the tool library folder can't be listed: {e}")))?;
    let mut names: Vec<String> = files
        .iter()
        .filter_map(|f| Path::new(f).file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".json")).map(str::to_string))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.truncate(MAX_LISTED);
    Ok(names)
}

#[cfg(not(target_arch = "wasm32"))]
fn files_in(dir: &str) -> std::io::Result<Vec<String>> {
    vfs::files_in(dir, MAX_FILES)
}

/// The browser has no tool library folder ([`folder`] is `None` there), so nothing is listed; the
/// file layer has no folder listing to call (review P4.2, nit 3).
#[cfg(target_arch = "wasm32")]
fn files_in(_dir: &str) -> std::io::Result<Vec<String>> {
    Ok(Vec::new())
}

/// Copy `lib`'s tools into the design, and make it the design's library: a design tool with the
/// same id is replaced where it stands, the library's others are added after, and the design's
/// own tools the library does not hold stay. One write: one undo step.
fn take_into_design(s: &mut Session, name: &str, file: String, lib: &Library, cmd: &str) -> Result<Value> {
    let (tools, kept) = merged(s, lib, cmd)?;
    let doc = Arc::make_mut(&mut s.doc);
    let job = doc.routing.get_or_insert_with(RoutingJob::default);
    job.tools.tools = tools;
    job.tools.library = Some(name.to_string());
    job.setup.library = Some(name.to_string());
    job.setup.library_id = Some(lib.id.clone()).filter(|i| !i.is_empty());
    value_of(
        &LibraryOpened {
            library: name.to_string(),
            file,
            tools: lib.tools().count(),
            kept,
            materials: lib.materials.clone(),
            machines: lib.machines.clone(),
        },
        cmd,
    )
}

/// The design's tools once it takes `lib`'s, and how many of its own stay beside them: a design
/// tool with the same id is replaced where it stands, the library's others are added after.
/// Refused when the two together pass what a design keeps, or when two of them would share a tool
/// number on one machine: the machine would take them for one tool (review P4.2, finding 1). No
/// tool is renumbered to make room, since a number names a tool in the machine's own table. Run
/// before any file is written, so a refusal changes nothing anywhere.
fn merged(s: &Session, lib: &Library, cmd: &str) -> Result<(Vec<LibTool>, usize)> {
    let mut tools: Vec<LibTool> = s.doc.routing.as_ref().map(|r| r.tools.tools.clone()).unwrap_or_default();
    let kept = tools.iter().filter(|t| !lib.tools().any(|(_, f)| f.id == t.id)).count();
    let total = kept + lib.tools().count();
    if total > MAX_TOOLS {
        return Err(bad(cmd, format!("the design would have {total} tools, more than the {MAX_TOOLS} it keeps")));
    }
    for (_, t) in lib.tools() {
        match tools.iter_mut().find(|d| d.id == t.id) {
            Some(d) => *d = t.clone(),
            None => tools.push(t.clone()),
        }
    }
    if let Some(c) = number_clash(tools.iter()) {
        return Err(bad(cmd, clash_message(&c, "give one of them another number (routing.tool.edit), then try again")));
    }
    Ok((tools, kept))
}

fn clash_message(c: &NumberClash, then: &str) -> String {
    let on = if c.machine.is_empty() { String::new() } else { format!(" on {}", c.machine) };
    format!("T{}{on} would be both {} and {}: {then}", c.number, c.first, c.second)
}

/// The machine's default tool database for a job that picks it (#93): the library `name` in
/// `dir`, spelled as the folder has it, and the design's tools once it takes the library's — the
/// same merge Open makes. Refused, changing nothing, when the folder lacks it or the tools would
/// clash.
pub(crate) fn for_machine(
    s: &Session,
    machine: &str,
    (id, name): (Option<&str>, &str),
    dir: &Path,
    cmd: &str,
) -> Result<(String, Option<String>, Vec<LibTool>)> {
    seed_quietly(dir, cmd);
    let name = locate(dir, id, name, cmd)?;
    let Some(lib) = read_named(dir, &name, cmd)? else {
        return Err(bad(
            cmd,
            format!(
                "{machine}'s tool library {name} isn't in the tool library folder: pick the machine again once it is there, or give the machine another library (routing.machine.edit)"
            ),
        ));
    };
    let (tools, _) = merged(s, &lib, cmd)?;
    Ok((name, Some(lib.id).filter(|i| !i.is_empty()), tools))
}

/// A machine renamed from `old` to `new` (#93): its default tool database `own` (when it has one
/// the folder holds) has its data moved to the new name and is written; the names of the folder's
/// other libraries that still hold data under the old name come back, for the rename to warn of —
/// they are not changed. Nothing is written when nothing in `own` moves. `commit` writes the machine
/// itself: when it is refused the library is put back as it was, so a refused rename changes nothing
/// (CAMCarve/routing#119).
pub(crate) fn rename_machine(
    dir: &Path,
    own: Option<(Option<&str>, &str)>,
    (id, old, new): (&str, &str, &str),
    cmd: &str,
    commit: impl FnOnce() -> Result<()>,
) -> Result<Vec<String>> {
    let own = match own {
        Some((library_id, name)) => Some(locate(dir, library_id, name, cmd)?),
        None => None,
    };
    let mut before = None;
    if let Some(name) = &own
        && let Some(mut lib) = read_named(dir, name, cmd)?
        && lib.rename_machine(id, old, new)
    {
        let file = file_in(dir, name);
        let bytes = vfs::read(&file, MAX_BYTES).map_err(|e| bad(cmd, format!("the tool library {name} can't be read: {e}")))?;
        write_named(dir, name, &mut lib, cmd)?;
        before = Some((file, bytes));
    }
    if let Err(e) = commit() {
        if let Some((file, bytes)) = before {
            solidcraft_engine::io::safe_write::write_atomic(Path::new(&file), &bytes, false)
                .map_err(|w| bad(cmd, format!("{e}; and the machine's tool library could not be put back as it was: {w}")))?;
        }
        return Err(e);
    }
    let mut others = Vec::new();
    for name in names_in(dir, cmd)? {
        if own.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(&name)) {
            continue;
        }
        // A library that can't be read is no library this rename could have changed.
        if read_named(dir, &name, cmd).ok().flatten().is_some_and(|lib| lib.names_machine(old)) {
            others.push(name);
        }
    }
    Ok(others)
}

/// The names of the folder's tool libraries with cutting data that goes by one of `names` alone
/// (#96), for a material edit to warn of; none is changed.
pub(crate) fn names_material_in(dir: &Path, names: &[String], cmd: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for name in names_in(dir, cmd)? {
        if read_named(dir, &name, cmd).ok().flatten().is_some_and(|lib| lib.names_material(names)) {
            out.push(name);
        }
    }
    Ok(out)
}

fn design_library(s: &Session) -> Option<String> {
    s.doc.routing.as_ref().and_then(|r| r.setup.library.clone())
}

/// The hidden id of the design's library, when it links to one by id (#98).
fn design_library_id(s: &Session) -> Option<String> {
    s.doc.routing.as_ref().and_then(|r| r.setup.library_id.clone())
}

pub(crate) fn run_open(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(OPEN)?;
    open_in(s, p, &dir)
}

/// `routing.library.open` on the libraries in `dir`.
pub fn open_in(s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, OPEN, &["name"])?;
    seed_quietly(dir, OPEN);
    let name = match opt_str(p, "name", OPEN)? {
        Some(n) => spelled(dir, &checked_name(&n, OPEN)?, OPEN)?,
        None => {
            let held = design_library(s).ok_or_else(|| bad(OPEN, "name the tool library to open: the design uses none yet"))?;
            locate(dir, design_library_id(s).as_deref(), &held, OPEN)?
        }
    };
    let Some(mut lib) = read_named(dir, &name, OPEN)? else {
        let names = names_in(dir, OPEN)?;
        let have =
            if names.is_empty() { "the folder has none yet (routing.library.new)".to_string() } else { format!("it has {}", names.join(", ")) };
        return Err(bad(OPEN, format!("the tool library folder has no {name}: {have}")));
    };
    // An older library, or one another program wrote, gets its id now, so the design links to it
    // by id from here on (#98). Its tools and the rest are written as they were read.
    // Only once the design would take it: a refused open writes nothing.
    if lib.id.is_empty() {
        merged(s, &lib, OPEN)?;
        write_named(dir, &name, &mut lib, OPEN)?;
    }
    take_into_design(s, &name, file_in(dir, &name), &lib, OPEN)
}

pub(crate) fn run_new(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(NEW)?;
    new_in(s, p, &dir)
}

/// `routing.library.new` in `dir`.
pub fn new_in(s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, NEW, &["name", "starter"])?;
    seed_quietly(dir, NEW);
    let name = opt_str(p, "name", NEW)?.ok_or_else(|| bad(NEW, "`name` is required: the new tool library's name"))?;
    let name = checked_name(&name, NEW)?;
    let mut lib = if opt_bool(p, "starter", NEW)?.unwrap_or(true) { starter() } else { Library::default() };
    if let Some(have) = names_in(dir, NEW)?.into_iter().find(|n| n.to_lowercase() == name.to_lowercase()) {
        return Err(bad(NEW, format!("the tool library folder already has {have}: open it, or give the new one another name")));
    }
    merged(s, &lib, NEW)?;
    let file = write_named(dir, &name, &mut lib, NEW)?;
    take_into_design(s, &name, file, &lib, NEW)
}

pub(crate) fn run_import(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(IMPORT)?;
    import_in(s, p, &dir)
}

/// `routing.library.import` into `dir`.
pub fn import_in(s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, IMPORT, &["path", "name"])?;
    seed_quietly(dir, IMPORT);
    let path = opt_str(p, "path", IMPORT)?
        .filter(|x| !x.trim().is_empty())
        .ok_or_else(|| bad(IMPORT, "`path` is required: the tool library file to import"))?;
    let ext = Path::new(&path).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if ext != "json" {
        return Err(bad(IMPORT, format!("{path} isn't a tool library: import a .json tool library file")));
    }
    let name = match opt_str(p, "name", IMPORT)? {
        Some(n) => n,
        None => Path::new(&path).file_stem().and_then(|n| n.to_str()).unwrap_or_default().to_string(),
    };
    let name = checked_name(&name, IMPORT)?;
    let name = spelled(dir, &name, IMPORT)?;
    let bytes = vfs::read(&path, MAX_BYTES).map_err(|e| bad(IMPORT, format!("{path} can't be read: {e}")))?;
    let mut lib = parse(&bytes, &path, IMPORT)?;
    merged(s, &lib, IMPORT)?;
    // A file already in the folder under that name is used when it holds the same library, and
    // never overwritten when it holds another.
    let file = match read_named(dir, &name, IMPORT) {
        // The same library whatever ids the two carry; the folder's keeps its own.
        Ok(Some(have)) if Library { id: String::new(), ..have.clone() } == Library { id: String::new(), ..lib.clone() } => {
            lib.id = have.id;
            file_in(dir, &name)
        }
        Ok(None) => {
            let from = Held::of(&bytes, &lib);
            write_from(dir, &name, &mut lib, from, IMPORT)?
        }
        Ok(Some(_)) => {
            return Err(bad(IMPORT, format!("the tool library folder already has a different {name}: import it under another `name`")));
        }
        // Never overwritten either: it may be the user's only copy.
        Err(e) => return Err(bad(IMPORT, format!("the folder's {name} can't be read ({e}): import it under another `name`"))),
    };
    take_into_design(s, &name, file, &lib, IMPORT)
}

pub(crate) fn run_save(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(SAVE)?;
    save_in(s, p, &dir)
}

/// What of the library's tool `held` the design's tool `t` has another of.
fn parts_that_differ(held: &LibTool, t: &LibTool) -> Vec<RoutingToolPart> {
    [
        (RoutingToolPart::Name, held.name != t.name),
        (RoutingToolPart::Shape, held.geometry != t.geometry || held.units != t.units),
        (RoutingToolPart::Cutting, held.cutting != t.cutting),
        (RoutingToolPart::Numbers, held.numbers != t.numbers),
        (RoutingToolPart::Notes, held.notes != t.notes),
    ]
    .into_iter()
    .filter_map(|(part, differs)| differs.then_some(part))
    .collect()
}

/// `routing.library.save` into `dir`. The design is not changed. A tool the library has otherwise is
/// left as the library has it and named in the reply, unless the call's `replace` lists it
/// (CAMCarve/routing#119).
pub fn save_in(s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, SAVE, &["name", "replace"])?;
    let replace = crate::ids_to_replace(p, SAVE)?;
    seed_quietly(dir, SAVE);
    let name = match opt_str(p, "name", SAVE)? {
        Some(n) => spelled(dir, &checked_name(&n, SAVE)?, SAVE)?,
        None => {
            let held = design_library(s).ok_or_else(|| bad(SAVE, "name the tool library to save to: the design uses none yet"))?;
            locate(dir, design_library_id(s).as_deref(), &held, SAVE)?
        }
    };
    let tools: Vec<LibTool> = s.doc.routing.as_ref().map(|r| r.tools.tools.clone()).unwrap_or_default();
    if tools.is_empty() {
        return Err(bad(SAVE, "the design has no tools to save"));
    }
    let mut lib = read_named(dir, &name, SAVE)?.unwrap_or_default();
    if let Some(id) = replace.iter().find(|id| !tools.iter().any(|t| t.id == **id)) {
        return Err(bad(SAVE, format!("`replace` names {id}, which is no tool of the design")));
    }
    let (mut write, mut differ, mut added, mut updated) = (Vec::new(), Vec::new(), 0, 0);
    for t in tools {
        match lib.tools().map(|(_, l)| l).find(|l| l.id == t.id) {
            None => added += 1,
            Some(held) if *held == t => continue,
            Some(_) if replace.contains(&t.id) => updated += 1,
            Some(held) => {
                differ.push(ToolDiffers { id: t.id.clone(), name: t.name.clone(), held_name: held.name.clone(), parts: parts_that_differ(held, &t) });
                continue;
            }
        }
        write.push(t);
    }
    lib.merge_tools(&write, HOME_GROUP);
    // The design's tools passed these checks when they were made; a library file's tools passed
    // them when it was read. The merge is checked again before it is written: a design tool and a
    // library tool of different ids can share a number on one machine, and a library holding
    // that would hand the clash to every design that opens it (review P4.2, finding 1).
    lib.check().map_err(|e| bad(SAVE, format!("{name}: {}", e.0)))?;
    if let Some(c) = number_clash(lib.tools().map(|(_, t)| t)) {
        return Err(bad(SAVE, clash_message(&c, &format!("in {name}; give one of them another number, then save again"))));
    }
    let file = write_named(dir, &name, &mut lib, SAVE)?;
    value_of(&LibrarySaved { library: name, file, added, updated, differ, tools: lib.tools().count() }, SAVE)
}

pub(crate) fn run_list(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(LIST)?;
    crate::materials::app_files(&dir, LIST, || list_in(s, p, &dir))
}

/// `routing.library.list` of the libraries in `dir`: each with its tool count, or why it can't be
/// read.
pub fn list_in(s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, LIST, &["library"])?;
    let wanted = opt_str(p, "library", LIST)?;
    let starter_error = seed(dir, LIST).err().map(|e| e.to_string());
    let names = names_in(dir, LIST)?;
    // A name is only ever one the folder listed, so it can't reach a file outside it. One that is
    // missing or can't be read gives none rather than a refusal, which would end a plugin's run.
    let library_tools = wanted
        .and_then(|w| names.iter().find(|n| n.eq_ignore_ascii_case(w.trim())))
        .and_then(|name| read_named(dir, name, LIST).ok().flatten())
        .map(|lib| lib.tools().map(|(_, t)| crate::tools::tool_state(t)).collect());
    let libraries = names
        .into_iter()
        .map(|name| match read_named(dir, &name, LIST) {
            Ok(lib) => ListedToolLibrary { tools: lib.map(|l| l.tools().count()), name, error: None },
            Err(e) => ListedToolLibrary { error: Some(e.to_string()), tools: None, name },
        })
        .collect();
    value_of(
        &LibraryListed { folder: dir.to_string_lossy().into_owned(), libraries, library_tools, design_library: design_library(s), starter_error },
        LIST,
    )
}
