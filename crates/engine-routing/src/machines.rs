//! `routing.machine.*`: the machine library, one file in SolidCraft's per-user data folder
//! (`machines.json`, beside `materials.json` and `tool-libraries`), in the format
//! `solidcraft_feature_routing::Machines` reads and writes.
//!
//! The first command to run makes the file with the starter machines. A file that is there is
//! never made again, so a starter machine the user deletes stays deleted until
//! `routing.machine.restore_starters`; one that can't be read, or that is newer than this build
//! reads, is reported and never written over.
//!
//! The commands change the user's library, and an edit's rename the names the design shows (#93):
//! they keep no undo step. A machine is
//! found by its id or its name in any case. Each command is also given the folder (`*_in`), so a
//! test runs it on a temporary one.

use std::path::{Path, PathBuf};

use serde_json::Value;

use solidcraft_engine::io::vfs;
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{
    MachineDiffers, MachineListed, MachineResult, MachineSkipped, MachineState, MachinesExported, MachinesImported, MachinesRestored,
};
use solidcraft_engine::{EngineError, Result, Session};
use solidcraft_feature_routing::{Dialect, LaserSetup, MACHINES_FILE, Machine, Machines, SpindleStart, ToolChange, Units, starter_machines};

use crate::unknown::{Held, kept};
use crate::{clearable_enum, clearable_num, opt_bool, opt_enum, opt_num, opt_str, reject_unknown_fields, value_of};

pub(crate) const LIST: &str = "routing.machine.list";
pub(crate) const ADD: &str = "routing.machine.add";
pub(crate) const EDIT: &str = "routing.machine.edit";
pub(crate) const COPY: &str = "routing.machine.copy";
pub(crate) const DELETE: &str = "routing.machine.delete";
pub(crate) const RESTORE: &str = "routing.machine.restore_starters";
pub(crate) const IMPORT: &str = "routing.machine.import";
pub(crate) const EXPORT: &str = "routing.machine.export";

/// The largest library file read: the starter set is a couple of KB.
const MAX_BYTES: usize = 8 << 20;

/// Every key `routing.machine.add` and `.edit` knows besides the machine itself.
const FIELD_KEYS: &[&str] = &[
    "name",
    "notes",
    "spindle",
    "laser",
    "dialect",
    "units",
    "tool_change",
    "spindle_start",
    "spindle_delay_s",
    "safe_z",
    "plunge_gap",
    "home_x",
    "home_y",
    "home_z",
    "return_home",
    "laser_setup",
    "travel_x",
    "travel_y",
    "travel_z",
    "max_rpm",
    "max_feed",
    "library",
];

/// The folder the library is kept in, or `None` where the system has no per-user data folder.
pub(crate) fn folder() -> Option<PathBuf> {
    solidcraft_engine::recovery::data_dir()
}

fn folder_or_refuse(cmd: &str) -> Result<PathBuf> {
    folder().ok_or_else(|| bad(cmd, "this system has no per-user data folder to keep machines in"))
}

fn file_in(dir: &Path) -> String {
    dir.join(MACHINES_FILE).to_string_lossy().into_owned()
}

/// The library in `dir`; the starter machines when there is no file yet.
pub(crate) fn read(dir: &Path, cmd: &str) -> Result<Machines> {
    let file = file_in(dir);
    if !vfs::exists(&file) {
        return Ok(starter_machines());
    }
    let bytes = vfs::read(&file, MAX_BYTES).map_err(|e| bad(cmd, format!("{file} can't be read: {e}")))?;
    parse(&bytes, &file, cmd)
}

/// The library in the file `file`, whose content is `bytes`.
fn parse(bytes: &[u8], file: &str, cmd: &str) -> Result<Machines> {
    let text = std::str::from_utf8(bytes).map_err(|_| bad(cmd, format!("{file} isn't UTF-8 text")))?;
    Machines::parse(text).map_err(|e| bad(cmd, format!("{file}: {}", e.0)))
}

/// Check `db` and write it whole or not at all, as the material database is.
fn write(dir: &Path, db: &Machines, cmd: &str) -> Result<()> {
    write_from(dir, db, None, cmd)
}

/// [`write`] with machines read from the file `from`. What another program keeps in the files stays
/// with the machines it was on.
fn write_from(dir: &Path, db: &Machines, from: Option<Held>, cmd: &str) -> Result<()> {
    db.check().map_err(|e| bad(cmd, e.0))?;
    vfs::create_dir_all(&dir.to_string_lossy()).map_err(|e| bad(cmd, format!("the machine library's folder can't be made: {e}")))?;
    let held: Vec<Held> = from.into_iter().chain(held_in(&file_in(dir), cmd)).collect();
    solidcraft_engine::io::safe_write::write_atomic(Path::new(&file_in(dir)), kept(db.to_text(), &held).as_bytes(), false)
        .map_err(|e| bad(cmd, format!("the machine library can't be written: {e}")))
}

/// The machines file `file` as it stands, for what in it SolidCraft does not know; `None` when there
/// is none, or it can't be read.
fn held_in(file: &str, cmd: &str) -> Option<Held> {
    let bytes = vfs::exists(file).then(|| vfs::read(file, MAX_BYTES).ok()).flatten()?;
    Held::of(&bytes, &parse(&bytes, file, cmd).ok()?)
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

/// The machine `machine` names, read from the call: its place in `db`.
fn index_of(db: &Machines, p: &Value, cmd: &str) -> Result<usize> {
    let key =
        opt_str(p, "machine", cmd)?.filter(|k| !k.trim().is_empty()).ok_or_else(|| bad(cmd, "`machine` is required: a machine's id or its name"))?;
    let id = db.find(&key).map(|m| m.id.clone());
    id.and_then(|id| db.machines.iter().position(|m| m.id == id))
        .ok_or_else(|| bad(cmd, format!("the machine library has no `{key}` (routing.machine.list lists it)")))
}

/// Write the fields the call gives into `m`; the library's checks run on the whole after.
fn apply_fields(m: &mut Machine, p: &Value, cmd: &str) -> Result<()> {
    if let Some(name) = opt_str(p, "name", cmd)? {
        m.name = name.trim().to_string();
    }
    if let Some(v) = opt_str(p, "notes", cmd)? {
        m.notes = v;
    }
    if let Some(v) = opt_bool(p, "spindle", cmd)? {
        m.spindle = v;
    }
    if let Some(v) = opt_bool(p, "laser", cmd)? {
        m.laser = v;
    }
    if let Some(v) = opt_enum::<Dialect>(p, "dialect", cmd)? {
        m.dialect = v;
    }
    // The fields that may be unset read their `null` as "clear it" (review of #107, finding 2):
    // the units follow the job again, the spindle start follows the wait again, the plunge starts
    // from the clearance height again, and the limits go back to unset, so #94 checks none of
    // them. The rest keep `null` as "not given".
    if let Some(v) = clearable_enum::<Units>(p, "units", cmd)? {
        m.units = v;
    }
    if let Some(v) = opt_enum::<ToolChange>(p, "tool_change", cmd)? {
        m.tool_change = v;
    }
    if let Some(v) = clearable_enum::<SpindleStart>(p, "spindle_start", cmd)? {
        m.spindle_start = v;
    }
    if let Some(v) = opt_num(p, "spindle_delay_s", cmd)? {
        m.spindle_delay_s = v;
    }
    if let Some(v) = opt_num(p, "safe_z", cmd)? {
        m.safe_z = v;
    }
    if let Some(v) = clearable_num(p, "plunge_gap", cmd)? {
        m.plunge_gap = v;
    }
    if let Some(v) = opt_num(p, "home_x", cmd)? {
        m.home_x = v;
    }
    if let Some(v) = opt_num(p, "home_y", cmd)? {
        m.home_y = v;
    }
    if let Some(v) = opt_num(p, "home_z", cmd)? {
        m.home_z = v;
    }
    if let Some(v) = opt_bool(p, "return_home", cmd)? {
        m.return_home = v;
    }
    // The laser's settings: `null` puts the defaults back, the fields given go over what the
    // machine holds, as `routing.machine_setup` writes its laser.
    match p.get("laser_setup") {
        None => {}
        Some(Value::Null) => m.laser_setup = LaserSetup::default(),
        Some(v) => {
            let given = serde_json::from_value::<solidcraft_engine::schema::routing::RoutingLaserSetupParams>(v.clone())
                .map_err(|e| bad(cmd, format!("`laser_setup`: {e}")))?;
            if let Some(x) = given.s_max {
                m.laser_setup.s_max = x;
            }
            if let Some(x) = given.dynamic_power {
                m.laser_setup.dynamic_power = x;
            }
            if let Some(x) = given.enable_steppers {
                m.laser_setup.enable_steppers = x;
            }
            if let Some(x) = given.air_assist_codes {
                m.laser_setup.air_assist_codes = x;
            }
            if let Some(x) = given.return_home {
                m.laser_setup.return_home = x;
            }
        }
    }
    if let Some(v) = clearable_num(p, "travel_x", cmd)? {
        m.travel_x = v;
    }
    if let Some(v) = clearable_num(p, "travel_y", cmd)? {
        m.travel_y = v;
    }
    if let Some(v) = clearable_num(p, "travel_z", cmd)? {
        m.travel_z = v;
    }
    if let Some(v) = clearable_num(p, "max_rpm", cmd)? {
        m.max_rpm = v;
    }
    if let Some(v) = clearable_num(p, "max_feed", cmd)? {
        m.max_feed = v;
    }
    if let Some(key) = opt_str(p, "library", cmd)? {
        m.library = if key.trim().is_empty() { None } else { Some(key.trim().to_string()) };
    }
    Ok(())
}

pub(crate) fn run_list(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(LIST)?;
    app_files(&dir, LIST, || list_in(s, p, &dir))
}

/// `routing.machine.list` of the library in `dir`, made with the starter machines when there is
/// none yet.
pub fn list_in(s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, LIST, &[])?;
    let db = read(dir, LIST)?;
    // A folder that can't be written still lists the starter machines, with the reason.
    let starter_error = if vfs::exists(&file_in(dir)) { None } else { write(dir, &db, LIST).err().map(|e| e.to_string()) };
    let design_machine = s.doc.routing.as_ref().and_then(|r| r.setup.machine_name.clone());
    value_of(&MachineListed { file: file_in(dir), machines: states(&db), design_machine, starter_error }, LIST)
}

pub(crate) fn run_add(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(ADD)?;
    add_in(s, p, &dir)
}

/// `routing.machine.add` to the library in `dir`.
pub fn add_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    let keys: Vec<&str> = std::iter::once("id").chain(FIELD_KEYS.iter().copied()).collect();
    reject_unknown_fields(p, ADD, &keys)?;
    let mut db = read(dir, ADD)?;
    // The name is required; `apply_fields` writes it.
    opt_str(p, "name", ADD)?.filter(|n| !n.trim().is_empty()).ok_or_else(|| bad(ADD, "`name` is required: the new machine's name"))?;
    let id = match opt_str(p, "id", ADD)?.map(|i| i.trim().to_string()).filter(|i| !i.is_empty()) {
        Some(id) if id.chars().count() > 64 || id.chars().any(char::is_control) => {
            return Err(bad(ADD, "`id` must be a machine's id: at most 64 characters, none of them control characters"));
        }
        Some(id) => match db.machines.iter().find(|m| m.id == id) {
            Some(other) => return Err(bad(ADD, format!("the machine library already has {} under that id", other.name))),
            None => id,
        },
        None => new_id(&db, ADD)?,
    };
    let mut m = Machine { id, ..Machine::default() };
    apply_fields(&mut m, p, ADD)?;
    link_library(&mut m, p, crate::libraries::folder().as_deref(), ADD)?;
    let id = m.id.clone();
    db.machines.push(m);
    write(dir, &db, ADD)?;
    result(&db, Some(id), ADD)
}

/// A machine given a tool library links to it by the library's hidden id too (#98), so renaming the
/// library's file keeps the link; one the folder lacks, or an older file without an id, is linked
/// by its name alone until it has one. Cleared with the library.
fn link_library(m: &mut Machine, p: &Value, tools: Option<&Path>, cmd: &str) -> Result<()> {
    if opt_str(p, "library", cmd)?.is_some() {
        m.library_id = match (&m.library, tools) {
            (Some(name), Some(folder)) => crate::libraries::id_of(folder, name, cmd),
            _ => None,
        };
    }
    Ok(())
}

pub(crate) fn run_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(EDIT)?;
    edit_in(s, p, &dir)
}

/// `routing.machine.edit` in the library in `dir`.
pub fn edit_in(s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    edit_at(s, p, dir, crate::libraries::folder().as_deref())
}

/// `routing.machine.edit` in the library in `dir`, with the tool library folder `tools` (#93).
/// Designs and tool data link to a machine by its hidden id, so a rename needs no relinking; it
/// only refreshes the name shown, and gives the id to older rows that went by the name alone, in
/// the design's tools and the machine's own tool library. The folder's other libraries are left
/// alone; those still holding rows by the old name alone are named in a warning. The command keeps
/// no undo step (the library file can't be undone): an undo of an earlier step takes the design
/// back whole, its machine's name and the rows with it, which still agree.
pub fn edit_at(s: &mut Session, p: &Value, dir: &Path, tools: Option<&Path>) -> Result<Value> {
    let keys: Vec<&str> = std::iter::once("machine").chain(FIELD_KEYS.iter().copied()).collect();
    reject_unknown_fields(p, EDIT, &keys)?;
    let held = read(dir, EDIT)?;
    let at = index_of(&held, p, EDIT)?;
    let mut db = held.clone();
    let Some(m) = db.machines.get_mut(at) else { return Err(missing(EDIT)) };
    let old = m.name.clone();
    apply_fields(m, p, EDIT)?;
    link_library(m, p, tools, EDIT)?;
    let (id, new, library, library_id) = (m.id.clone(), m.name.clone(), m.library.clone(), m.library_id.clone());
    let renamed = !folded_eq(&old, &new);
    // The tool libraries first: a library that can't be written leaves the machine's name too, and a
    // machine that can't be written leaves the library.
    db.check().map_err(|e| bad(EDIT, e.0))?;
    let commit = || if db != held { write(dir, &db, EDIT) } else { Ok(()) };
    let others = match (renamed, tools) {
        (true, Some(folder)) => {
            let own = library.as_deref().map(|l| (library_id.as_deref(), l));
            crate::libraries::rename_machine(folder, own, (&id, &old, &new), EDIT, commit)?
        }
        _ => {
            commit()?;
            Vec::new()
        }
    };
    if renamed {
        rename_in_design(s, &id, &old, &new);
    }
    let warnings = if others.is_empty() {
        Vec::new()
    } else {
        vec![format!(
            "{old} is now {new} in this design and in its own tool library; the tool libraries {} still hold data under {old}, and were not changed: open each and give its tools {new}'s data, or keep them for {old}",
            others.join(", ")
        )]
    };
    value_of(&MachineResult { machine: Some(id), machines: states(&db), warnings }, EDIT)
}

/// The design's tools' rows for the machine `id` (or, without an id, named `old`) labelled `new`
/// and given the id, and the job's machine name shown when the job is on it: one write, only when
/// something changes.
fn rename_in_design(s: &mut Session, id: &str, old: &str, new: &str) {
    let Some(routing) = s.doc.routing.as_ref() else { return };
    // By the design's copy's id when it has one: a copy of another machine of the same name (from
    // another computer) is not this one. A job with no copy goes by the name.
    let job_on_it = match routing.setup.machine_entry.as_ref() {
        Some(m) => m.id == id,
        None => routing.setup.machine_name.as_deref().is_some_and(|n| folded_eq(n, old)),
    };
    let tools_on_it = routing.tools.tools.iter().any(|t| t.clone().rename_machine(id, old, new));
    if !job_on_it && !tools_on_it {
        return;
    }
    let doc = std::sync::Arc::make_mut(&mut s.doc);
    let Some(routing) = doc.routing.as_mut() else { return };
    for t in &mut routing.tools.tools {
        t.rename_machine(id, old, new);
    }
    if job_on_it {
        routing.setup.machine_name = Some(new.to_string());
        if let Some(copy) = routing.setup.machine_entry.as_mut() {
            copy.name = new.to_string();
        }
    }
}

pub(crate) fn run_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(COPY)?;
    copy_in(s, p, &dir)
}

/// `routing.machine.copy` in the library in `dir`. The copy keeps the tool library it points at:
/// several machines may share one.
pub fn copy_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, COPY, &["machine", "name"])?;
    let mut db = read(dir, COPY)?;
    let at = index_of(&db, p, COPY)?;
    let Some(from) = db.machines.get(at) else { return Err(missing(COPY)) };
    let name = match opt_str(p, "name", COPY)? {
        Some(n) => n.trim().to_string(),
        None => {
            let base = format!("{} copy", from.name.trim());
            let taken = |n: &str| db.machines.iter().any(|m| folded_eq(&m.name, n));
            if taken(&base) { (2..).map(|k| format!("{base} {k}")).find(|n| !taken(n)).unwrap_or(base) } else { base }
        }
    };
    let copy = Machine { id: new_id(&db, COPY)?, name, ..from.clone() };
    let id = copy.id.clone();
    db.machines.insert(at + 1, copy);
    write(dir, &db, COPY)?;
    result(&db, Some(id), COPY)
}

/// A new machine's hidden id (#93): a GUID, never shown, which designs and tool data link to, so
/// a machine is renamed freely. (The starter machines keep the fixed ids they ship with.) Drawn
/// again in the unlikely case that the library holds it already.
fn new_id(db: &Machines, cmd: &str) -> Result<String> {
    for _ in 0..4 {
        let id = solidcraft_doc::ids::new_object_id().map_err(|e| EngineError::Internal(cmd.to_string(), e.to_string()))?.encode();
        if !db.machines.iter().any(|m| m.id == id) {
            return Ok(id);
        }
    }
    Err(EngineError::Internal(cmd.to_string(), "no machine id free".into()))
}

pub(crate) fn run_import(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(IMPORT)?;
    import_in(s, p, &dir)
}

/// The `.json` file `key` names in the call, required.
fn json_path(p: &Value, cmd: &str, what: &str) -> Result<String> {
    let path = opt_str(p, "path", cmd)?.filter(|x| !x.trim().is_empty()).ok_or_else(|| bad(cmd, format!("`path` is required: {what}")))?;
    let ext = Path::new(&path).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if ext != "json" {
        return Err(bad(cmd, format!("{path} isn't a machines file: give a .json file")));
    }
    Ok(path)
}

/// `routing.machine.import` into the library in `dir` (#95): the file's machines are added. One
/// the library has by the same id, set otherwise, stays as the library has it and is reported,
/// unless the call's `replace` lists it (CAMCarve/routing#119); one whose name another machine has
/// is left out and reported. A newer or broken file is refused, and so is an import that would leave the
/// library failing its checks: nothing is written.
pub fn import_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, IMPORT, &["path", "replace"])?;
    let replace = crate::ids_to_replace(p, IMPORT)?;
    let path = json_path(p, IMPORT, "the machines file to import")?;
    let bytes = vfs::read(&path, MAX_BYTES).map_err(|e| bad(IMPORT, format!("{path} can't be read: {e}")))?;
    let from = parse(&bytes, &path, IMPORT)?;
    if from.machines.is_empty() {
        return Err(bad(IMPORT, format!("{path} holds no machines")));
    }
    let source = Held::of(&bytes, &from);
    if let Some(id) = replace.iter().find(|id| !from.machines.iter().any(|m| m.id == **id)) {
        return Err(bad(IMPORT, format!("`replace` names {id}, which is no machine of {path}")));
    }
    let mut db = read(dir, IMPORT)?;
    let (mut added, mut updated, mut differ, mut skipped) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for m in from.machines {
        if let Some(held) = db.machines.iter_mut().find(|h| h.id == m.id) {
            if *held == m {
                continue;
            }
            if replace.contains(&m.id) {
                updated.push(m.name.clone());
                *held = m;
            } else {
                differ.push(MachineDiffers { id: m.id, name: m.name, held_name: held.name.clone() });
            }
        } else if let Some(held) = db.machines.iter().find(|h| folded_eq(&h.name, &m.name)) {
            skipped.push(MachineSkipped { name: m.name.clone(), held_by: held.name.clone() });
        } else {
            added.push(m.name.clone());
            db.machines.push(m);
        }
    }
    if !added.is_empty() || !updated.is_empty() || !vfs::exists(&file_in(dir)) {
        write_from(dir, &db, source, IMPORT)?;
    }
    value_of(&MachinesImported { added, updated, differ, skipped, machines: states(&db) }, IMPORT)
}

pub(crate) fn run_export(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(EXPORT)?;
    export_in(s, p, &dir)
}

/// `routing.machine.export` from the library in `dir` (#95): the machines named (all, when none
/// are) written to `path` as a machines file `routing.machine.import` reads back.
pub fn export_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, EXPORT, &["path", "machines"])?;
    let path = json_path(p, EXPORT, "the .json file to write the machines to")?;
    // The writer below serves the app's own folders too: a caller's path is judged here.
    vfs::check(&path).map_err(|e| bad(EXPORT, format!("{path} can't be written: {e}")))?;
    let db = read(dir, EXPORT)?;
    let wanted: Option<Vec<String>> = match p.get("machines") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => Some(
            items
                .iter()
                .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(EXPORT, "`machines` lists machines by id or name: strings")))
                .collect::<Result<_>>()?,
        ),
        Some(_) => return Err(bad(EXPORT, "`machines` lists machines by id or name")),
    };
    let chosen: Vec<Machine> = match &wanted {
        None => db.machines.clone(),
        Some(keys) => {
            let mut ids = Vec::new();
            for key in keys {
                let m = db.find(key).ok_or_else(|| bad(EXPORT, format!("the machine library has no `{key}` (routing.machine.list lists it)")))?;
                if !ids.contains(&m.id) {
                    ids.push(m.id.clone());
                }
            }
            db.machines.iter().filter(|m| ids.contains(&m.id)).cloned().collect()
        }
    };
    if chosen.is_empty() {
        return Err(bad(EXPORT, "no machines to write: the machine library is empty"));
    }
    let out = Machines { machines: chosen, ..db };
    out.check().map_err(|e| bad(EXPORT, e.0))?;
    let held: Vec<Held> = held_in(&file_in(dir), EXPORT).into_iter().collect();
    solidcraft_engine::io::safe_write::write_atomic(Path::new(&path), kept(out.to_text(), &held).as_bytes(), false)
        .map_err(|e| bad(EXPORT, format!("{path} can't be written: {e}")))?;
    value_of(&MachinesExported { path, machines: out.machines.iter().map(|m| m.name.clone()).collect() }, EXPORT)
}

/// Whether two machine names are the same, in any case (the library's rule).
fn folded_eq(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

pub(crate) fn run_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(DELETE)?;
    delete_in(s, p, &dir)
}

/// `routing.machine.delete` from the library in `dir`.
pub fn delete_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, DELETE, &["machine"])?;
    let mut db = read(dir, DELETE)?;
    let at = index_of(&db, p, DELETE)?;
    let Some(id) = db.machines.get(at).map(|m| m.id.clone()) else { return Err(missing(DELETE)) };
    db.remove(&id);
    write(dir, &db, DELETE)?;
    result(&db, None, DELETE)
}

pub(crate) fn run_restore(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(RESTORE)?;
    restore_in(s, p, &dir)
}

/// `routing.machine.restore_starters` in the library in `dir`.
pub fn restore_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, RESTORE, &[])?;
    let mut db = read(dir, RESTORE)?;
    let (added, skipped) = db.restore_starters();
    if !added.is_empty() || !vfs::exists(&file_in(dir)) {
        write(dir, &db, RESTORE)?;
    }
    value_of(&MachinesRestored { added, skipped: left_out(skipped), machines: states(&db) }, RESTORE)
}

fn left_out(skipped: Vec<(String, String)>) -> Vec<MachineSkipped> {
    skipped.into_iter().map(|(name, held_by)| MachineSkipped { name, held_by }).collect()
}

fn missing(cmd: &str) -> EngineError {
    EngineError::Internal(cmd.to_string(), "the machine found is missing".into())
}

fn result(db: &Machines, machine: Option<String>, cmd: &str) -> Result<Value> {
    value_of(&MachineResult { machine, machines: states(db), warnings: Vec::new() }, cmd)
}

fn states(db: &Machines) -> Vec<MachineState> {
    db.machines.iter().map(state).collect()
}

pub(crate) fn state(m: &Machine) -> MachineState {
    use solidcraft_engine::schema::routing::RoutingLaserSetupState;
    MachineState {
        id: m.id.clone(),
        name: m.name.clone(),
        notes: m.notes.clone(),
        spindle: m.spindle,
        laser: m.laser,
        dialect: crate::dialect_out(m.dialect),
        units: m.units.map(crate::gcode_units_out),
        tool_change: crate::tool_change_out(m.tool_change),
        spindle_start: m.spindle_start.map(crate::spindle_start_out),
        spindle_delay_s: m.spindle_delay_s,
        safe_z: m.safe_z,
        plunge_gap: m.plunge_gap,
        home_x: m.home_x,
        home_y: m.home_y,
        home_z: m.home_z,
        return_home: m.return_home,
        laser_setup: RoutingLaserSetupState {
            s_max: m.laser_setup.s_max,
            dynamic_power: m.laser_setup.dynamic_power,
            enable_steppers: m.laser_setup.enable_steppers,
            air_assist_codes: m.laser_setup.air_assist_codes,
            return_home: m.laser_setup.return_home,
        },
        travel_x: m.travel_x,
        travel_y: m.travel_y,
        travel_z: m.travel_z,
        max_rpm: m.max_rpm,
        max_feed: m.max_feed,
        library: m.library.clone(),
    }
}
