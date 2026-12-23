//! `routing.material.*`: the material database, one file in SolidCraft's per-user data folder
//! (`materials.json`, beside `tool-libraries`), in the format `solidcraft_feature_routing::Materials`
//! reads and writes.
//!
//! The first command to run makes the file with the starter materials. A file that is there is
//! never made again, so a starter material the user deletes stays deleted until
//! `routing.material.restore_starters`; one that can't be read is reported and never written over.
//!
//! The commands change the user's database, and an edit that drops a name links the design's
//! cutting rows by the material's id (#96): they keep no undo step. The design has
//! its own copy of the material its job was given ([`for_job`]). Each command is also given the
//! folder (`*_in`), so a test runs it on a temporary one.

use std::path::{Path, PathBuf};

use serde_json::Value;

use solidcraft_engine::io::vfs;
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{MaterialListed, MaterialResult, MaterialSkipped, MaterialState, MaterialsImported, MaterialsRestored};
use solidcraft_engine::{EngineError, Result, Session};
use solidcraft_feature_routing::{JobMaterial, LaserUse, MATERIALS_FILE, Material, MaterialCategory, Materials, starter_materials};

use crate::unknown::{Held, kept};
use crate::{opt_enum, opt_str, reject_unknown_fields, value_of};

pub(crate) const LIST: &str = "routing.material.list";
pub(crate) const ADD: &str = "routing.material.add";
pub(crate) const EDIT: &str = "routing.material.edit";
pub(crate) const COPY: &str = "routing.material.copy";
pub(crate) const DELETE: &str = "routing.material.delete";
pub(crate) const IMPORT: &str = "routing.material.import";
pub(crate) const RESTORE: &str = "routing.material.restore_starters";

/// The largest database file read: the starter set is about 6 KB.
const MAX_BYTES: usize = 8 << 20;

const FIELD_KEYS: &[&str] = &["name", "category", "other_names", "thicknesses", "notes", "warning", "laser", "cuts_like"];

/// The folder the database is kept in, or `None` where the system has no per-user data folder.
fn folder() -> Option<PathBuf> {
    solidcraft_engine::recovery::data_dir()
}

fn folder_or_refuse(cmd: &str) -> Result<PathBuf> {
    folder().ok_or_else(|| bad(cmd, "this system has no per-user data folder to keep materials in"))
}

fn file_in(dir: &Path) -> String {
    dir.join(MATERIALS_FILE).to_string_lossy().into_owned()
}

/// The database in `dir`; the starter materials when there is no file yet.
fn read(dir: &Path, cmd: &str) -> Result<Materials> {
    let file = file_in(dir);
    if !vfs::exists(&file) {
        return Ok(starter_materials());
    }
    let bytes = vfs::read(&file, MAX_BYTES).map_err(|e| bad(cmd, format!("{file} can't be read: {e}")))?;
    parse(&bytes, &file, cmd)
}

/// The database in the file `file`, whose content is `bytes`.
fn parse(bytes: &[u8], file: &str, cmd: &str) -> Result<Materials> {
    let text = std::str::from_utf8(bytes).map_err(|_| bad(cmd, format!("{file} isn't UTF-8 text")))?;
    Materials::parse(text).map_err(|e| bad(cmd, format!("{file}: {}", e.0)))
}

/// Check `db` and write it whole or not at all, as the tool libraries are.
fn write(dir: &Path, db: &Materials, cmd: &str) -> Result<()> {
    write_from(dir, db, None, cmd)
}

/// [`write`] with materials read from the file `from`. What another program keeps in the files stays
/// with the materials it was on.
fn write_from(dir: &Path, db: &Materials, from: Option<Held>, cmd: &str) -> Result<()> {
    db.check().map_err(|e| bad(cmd, e.0))?;
    vfs::create_dir_all(&dir.to_string_lossy()).map_err(|e| bad(cmd, format!("the material database's folder can't be made: {e}")))?;
    let file = file_in(dir);
    let before = vfs::exists(&file).then(|| vfs::read(&file, MAX_BYTES).ok()).flatten();
    let before = before.and_then(|bytes| Held::of(&bytes, &parse(&bytes, &file, cmd).ok()?));
    let held: Vec<Held> = from.into_iter().chain(before).collect();
    solidcraft_engine::io::safe_write::write_atomic(Path::new(&file), kept(db.to_text(), &held).as_bytes(), false)
        .map_err(|e| bad(cmd, format!("the material database can't be written: {e}")))
}

/// Run `f`, which lists what the app keeps in its own folder `dir`, for a caller kept to some
/// folders too (a plugin, or an agent): `f` takes no path from the caller. Such a caller is not
/// told where the folder is.
pub fn app_files(dir: &Path, cmd: &str, f: impl FnOnce() -> Result<Value>) -> Result<Value> {
    if vfs::current_scope().is_none() {
        return f();
    }
    let mut reply = vfs::scoped(None, f).map_err(|_| bad(cmd, "SolidCraft's own file for it can't be read"))?;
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

/// The design's copy of the material a job names, or `None` when the database has none of that
/// name or can't be read: the name alone is then kept, and nothing is guessed for it. Only reads.
pub(crate) fn for_job(name: &str) -> Option<JobMaterial> {
    match folder() {
        Some(dir) => for_job_in(&dir, name),
        None => starter_materials().for_job(name),
    }
}

/// [`for_job`] from the database in `dir`, whichever folders the caller is kept to: a plugin that
/// sets the job's material gives it the same data as the user does.
pub fn for_job_in(dir: &Path, name: &str) -> Option<JobMaterial> {
    vfs::scoped(None, || read(dir, LIST)).ok()?.for_job(name)
}

/// The material `material` names, read from the call: its place in `db`.
fn index_of(db: &Materials, p: &Value, cmd: &str) -> Result<usize> {
    let key = opt_str(p, "material", cmd)?
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| bad(cmd, "`material` is required: a material's id or one of its names"))?;
    let id = db.find(&key).map(|m| m.id.clone());
    id.and_then(|id| db.materials.iter().position(|m| m.id == id))
        .ok_or_else(|| bad(cmd, format!("the material database has no `{key}` (routing.material.list lists it)")))
}

/// An array parameter's items, each read by `item`; absent and null read as "not given".
fn opt_list<T>(p: &Value, key: &str, cmd: &str, what: &str, item: impl Fn(&Value) -> Option<T>) -> Result<Option<Vec<T>>> {
    let refuse = || bad(cmd, format!("`{key}` must be a list of {what}"));
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_array().ok_or_else(refuse)?.iter().map(|v| item(v).ok_or_else(refuse)).collect::<Result<Vec<T>>>().map(Some),
    }
}

/// Write the fields the call gives into `m`; the database's checks run on the whole after.
fn apply_fields(m: &mut Material, db: &Materials, p: &Value, cmd: &str) -> Result<()> {
    if let Some(name) = opt_str(p, "name", cmd)? {
        m.name = name.trim().to_string();
    }
    if let Some(v) = opt_enum::<MaterialCategory>(p, "category", cmd)? {
        m.category = v;
    }
    if let Some(v) = opt_list(p, "other_names", cmd, "names", |v| v.as_str().map(|n| n.trim().to_string()))? {
        m.other_names = v;
    }
    if let Some(v) = opt_list(p, "thicknesses", cmd, "numbers (mm)", Value::as_f64)? {
        m.thicknesses = v;
    }
    if let Some(v) = opt_str(p, "notes", cmd)? {
        m.notes = v;
    }
    if let Some(v) = opt_str(p, "warning", cmd)? {
        m.warning = v;
    }
    if let Some(v) = opt_enum::<LaserUse>(p, "laser", cmd)? {
        m.laser = v;
    }
    if let Some(key) = opt_str(p, "cuts_like", cmd)? {
        m.cuts_like = if key.trim().is_empty() {
            None
        } else {
            Some(db.find(&key).map(|l| l.id.clone()).ok_or_else(|| bad(cmd, format!("`cuts_like`: the material database has no `{key}`")))?)
        };
    }
    Ok(())
}

pub(crate) fn run_list(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(LIST)?;
    app_files(&dir, LIST, || list_in(s, p, &dir))
}

/// `routing.material.list` of the database in `dir`, made with the starter materials when there is
/// none yet.
pub fn list_in(s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, LIST, &[])?;
    let db = read(dir, LIST)?;
    // A folder that can't be written still lists the starter materials, with the reason.
    let starter_error = if vfs::exists(&file_in(dir)) { None } else { write(dir, &db, LIST).err().map(|e| e.to_string()) };
    let design_material = s.doc.routing.as_ref().and_then(|r| r.setup.material_name.clone());
    value_of(&MaterialListed { file: file_in(dir), materials: states(&db), design_material, starter_error }, LIST)
}

pub(crate) fn run_add(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(ADD)?;
    add_in(s, p, &dir)
}

/// `routing.material.add` to the database in `dir`.
pub fn add_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, ADD, FIELD_KEYS)?;
    let mut db = read(dir, ADD)?;
    // The name is required; `apply_fields` writes it.
    opt_str(p, "name", ADD)?.filter(|n| !n.trim().is_empty()).ok_or_else(|| bad(ADD, "`name` is required: the new material's name"))?;
    let mut m = Material { id: new_id(&db, ADD)?, ..Material::default() };
    apply_fields(&mut m, &db, p, ADD)?;
    let id = m.id.clone();
    db.materials.push(m);
    write(dir, &db, ADD)?;
    result(&db, Some(id), Vec::new(), ADD)
}

pub(crate) fn run_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(EDIT)?;
    edit_in(s, p, &dir)
}

/// `routing.material.edit` in the database in `dir`.
pub fn edit_in(s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    edit_at(s, p, dir, crate::libraries::folder().as_deref())
}

/// `routing.material.edit` in the database in `dir`, with the tool library folder `tools` (#96).
/// Cutting data links to a material by its hidden id, so renaming one needs no relinking. A name
/// the material no longer goes by is given, as its id, to the design's cutting rows that went by
/// that name alone; tool libraries holding such rows are left alone and named in a warning.
pub fn edit_at(s: &mut Session, p: &Value, dir: &Path, tools: Option<&Path>) -> Result<Value> {
    let keys: Vec<&str> = std::iter::once("material").chain(FIELD_KEYS.iter().copied()).collect();
    reject_unknown_fields(p, EDIT, &keys)?;
    let held = read(dir, EDIT)?;
    let at = index_of(&held, p, EDIT)?;
    let mut db = held.clone();
    let Some(m) = db.materials.get_mut(at) else { return Err(missing(EDIT)) };
    let before: Vec<String> = m.names().map(str::to_string).collect();
    apply_fields(m, &held, p, EDIT)?;
    let (id, label) = (m.id.clone(), m.name.clone());
    let lost: Vec<String> = before.into_iter().filter(|n| !m.is_named(n)).collect();
    if db != held {
        write(dir, &db, EDIT)?;
    }
    let mut warnings = Vec::new();
    if !lost.is_empty() {
        link_in_design(s, &id, &lost, &label);
        let others = match tools {
            Some(folder) => crate::libraries::names_material_in(folder, &lost, EDIT)?,
            None => Vec::new(),
        };
        if !others.is_empty() {
            warnings.push(format!(
                "the tool libraries {} hold cutting data under {}, which {label} no longer goes by; they were not changed: open each and give its tools {label}'s data",
                others.join(", "),
                lost.join(", ")
            ));
        }
    }
    value_of(&MaterialResult { material: Some(id), unlinked: Vec::new(), materials: states(&db), warnings }, EDIT)
}

/// The design's cutting rows for the material `id`, or going by one of `lost` alone, given the id
/// and labelled `label`: one write, only when something changes.
fn link_in_design(s: &mut Session, id: &str, lost: &[String], label: &str) {
    let Some(routing) = s.doc.routing.as_ref() else { return };
    if !routing.tools.tools.iter().any(|t| t.clone().link_material(id, lost, label)) {
        return;
    }
    let doc = std::sync::Arc::make_mut(&mut s.doc);
    let Some(routing) = doc.routing.as_mut() else { return };
    for t in &mut routing.tools.tools {
        t.link_material(id, lost, label);
    }
}

/// A new material's hidden id (#96): a GUID, never shown, which cutting data links to, so a
/// material is renamed freely. (The starter materials keep the fixed ids they ship with.)
fn new_id(db: &Materials, cmd: &str) -> Result<String> {
    for _ in 0..4 {
        let id = solidcraft_doc::ids::new_object_id().map_err(|e| EngineError::Internal(cmd.to_string(), e.to_string()))?.encode();
        if !db.materials.iter().any(|m| m.id == id) {
            return Ok(id);
        }
    }
    Err(EngineError::Internal(cmd.to_string(), "no material id free".into()))
}

pub(crate) fn run_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(COPY)?;
    copy_in(s, p, &dir)
}

/// `routing.material.copy` in the database in `dir`. The copy has none of the original's other
/// names: a name finds one material.
pub fn copy_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, COPY, &["material", "name"])?;
    let mut db = read(dir, COPY)?;
    let at = index_of(&db, p, COPY)?;
    let Some(from) = db.materials.get(at) else { return Err(missing(COPY)) };
    let name = match opt_str(p, "name", COPY)? {
        Some(n) => n.trim().to_string(),
        None => {
            let base = format!("{} copy", from.name.trim());
            let taken = |n: &str| db.materials.iter().any(|m| m.is_named(n));
            if taken(&base) { (2..).map(|k| format!("{base} {k}")).find(|n| !taken(n)).unwrap_or(base) } else { base }
        }
    };
    let copy = Material { id: new_id(&db, COPY)?, name, other_names: Vec::new(), ..from.clone() };
    let id = copy.id.clone();
    db.materials.insert(at + 1, copy);
    write(dir, &db, COPY)?;
    result(&db, Some(id), Vec::new(), COPY)
}

pub(crate) fn run_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(DELETE)?;
    delete_in(s, p, &dir)
}

/// `routing.material.delete` from the database in `dir`.
pub fn delete_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, DELETE, &["material"])?;
    let mut db = read(dir, DELETE)?;
    let at = index_of(&db, p, DELETE)?;
    let Some(id) = db.materials.get(at).map(|m| m.id.clone()) else { return Err(missing(DELETE)) };
    let unlinked = db.remove(&id);
    write(dir, &db, DELETE)?;
    result(&db, None, unlinked, DELETE)
}

pub(crate) fn run_restore(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(RESTORE)?;
    restore_in(s, p, &dir)
}

/// `routing.material.restore_starters` in the database in `dir`.
pub fn restore_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, RESTORE, &[])?;
    let mut db = read(dir, RESTORE)?;
    let (added, skipped) = db.restore_starters();
    if !added.is_empty() || !vfs::exists(&file_in(dir)) {
        write(dir, &db, RESTORE)?;
    }
    value_of(&MaterialsRestored { added, skipped: left_out(skipped), materials: states(&db) }, RESTORE)
}

fn left_out(skipped: Vec<(String, String)>) -> Vec<MaterialSkipped> {
    skipped.into_iter().map(|(name, held_by)| MaterialSkipped { name, held_by }).collect()
}

pub(crate) fn run_import(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = folder_or_refuse(IMPORT)?;
    import_in(s, p, &dir)
}

/// `routing.material.import` into the database in `dir`. There is one database per user, so the
/// file's materials are merged into it, and the file is neither kept nor changed.
pub fn import_in(_s: &mut Session, p: &Value, dir: &Path) -> Result<Value> {
    reject_unknown_fields(p, IMPORT, &["path"])?;
    let path = opt_str(p, "path", IMPORT)?
        .filter(|x| !x.trim().is_empty())
        .ok_or_else(|| bad(IMPORT, "`path` is required: the material database file to import"))?;
    let ext = Path::new(&path).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if ext != "json" {
        return Err(bad(IMPORT, format!("{path} isn't a material database: import a .json material database file")));
    }
    let bytes = vfs::read(&path, MAX_BYTES).map_err(|e| bad(IMPORT, format!("{path} can't be read: {e}")))?;
    let from = parse(&bytes, &path, IMPORT)?;
    if from.materials.is_empty() {
        // Another program's JSON file reads as a database with nothing in it.
        return Err(bad(IMPORT, format!("{path} holds no materials")));
    }
    let source = Held::of(&bytes, &from);
    let mut db = read(dir, IMPORT)?;
    let merged = db.merge(from);
    if !merged.added.is_empty() || !vfs::exists(&file_in(dir)) {
        write_from(dir, &db, source, IMPORT)?;
    }
    let (added, skipped, kept, unlinked) = (merged.added, left_out(merged.skipped), merged.kept, merged.unlinked);
    value_of(&MaterialsImported { added, skipped, kept, unlinked, materials: states(&db) }, IMPORT)
}

fn missing(cmd: &str) -> EngineError {
    EngineError::Internal(cmd.to_string(), "the material found is missing".into())
}

fn result(db: &Materials, material: Option<String>, unlinked: Vec<String>, cmd: &str) -> Result<Value> {
    value_of(&MaterialResult { material, unlinked, materials: states(db), warnings: Vec::new() }, cmd)
}

fn states(db: &Materials) -> Vec<MaterialState> {
    db.materials.iter().map(state).collect()
}

pub(crate) fn state(m: &Material) -> MaterialState {
    use solidcraft_engine::schema::routing::{RoutingLaserUse, RoutingMaterialCategory};
    MaterialState {
        id: m.id.clone(),
        name: m.name.clone(),
        category: match m.category {
            MaterialCategory::Wood => RoutingMaterialCategory::Wood,
            MaterialCategory::Plastic => RoutingMaterialCategory::Plastic,
            MaterialCategory::Metal => RoutingMaterialCategory::Metal,
            MaterialCategory::Foam => RoutingMaterialCategory::Foam,
            MaterialCategory::Composite => RoutingMaterialCategory::Composite,
            MaterialCategory::Other => RoutingMaterialCategory::Other,
        },
        other_names: m.other_names.clone(),
        thicknesses: m.thicknesses.clone(),
        notes: m.notes.clone(),
        warning: m.warning.clone(),
        laser: match m.laser {
            LaserUse::Unknown => RoutingLaserUse::Unknown,
            LaserUse::Yes => RoutingLaserUse::Yes,
            LaserUse::No => RoutingLaserUse::No,
        },
        cuts_like: m.cuts_like.clone(),
    }
}
