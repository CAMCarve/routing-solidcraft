//! The material database: the materials a job can be cut from, kept per user (one file,
//! [`MATERIALS_FILE`]) and picked by name. A material is found by its name or any of its other
//! names, in any case, so a design naming "Acrylic" or "Aluminum" finds the database's own.
//!
//! The cutting data stays with the tools ([`crate::Cutting`]), by material name. A material says
//! which other one it cuts like, for a tool that has data for that one only.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{RoutingError, err};

/// The database's file name in SolidCraft's per-user data folder.
pub const MATERIALS_FILE: &str = "materials.json";
/// The format version written.
pub const MATERIALS_VERSION: u32 = 1;
/// The most materials the database keeps.
pub const MAX_MATERIALS: usize = 1_000;

const MAX_NAME: usize = 64;
const MAX_OTHER_NAMES: usize = 32;
const MAX_THICKNESSES: usize = 64;
/// The thickest sheet, mm.
const MAX_THICKNESS: f64 = 1_000.0;
const MAX_NOTES: usize = 4_000;

/// What a material is made of, for the list's groups.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialCategory {
    Wood,
    Plastic,
    Metal,
    Foam,
    Composite,
    #[default]
    Other,
}

/// Whether a laser may cut it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaserUse {
    /// Not known: check with its maker first.
    #[default]
    Unknown,
    Yes,
    No,
}

/// One material.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Material {
    /// Stable id: `cuts_like` refers to it.
    pub id: String,
    pub name: String,
    pub category: MaterialCategory,
    /// Other names that find it ("Plexiglass" for cast acrylic).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub other_names: Vec<String>,
    /// Common sheet thicknesses, mm.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub thicknesses: Vec<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// A hazard to show when it is picked.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub warning: String,
    pub laser: LaserUse,
    /// The id of the material whose cutting data serves when a tool has none for this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cuts_like: Option<String>,
}

impl Material {
    /// Its name, then its other names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.other_names.iter().map(String::as_str))
    }
    /// Whether `name` is its name or one of its other names, in any case.
    pub fn is_named(&self, name: &str) -> bool {
        let name = folded(name);
        self.names().any(|n| folded(n) == name)
    }
}

fn folded(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The job's material as the design keeps it: the database's entry when it was picked, and the
/// one it cuts like, so the design reads the same on a computer whose database has neither.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct JobMaterial {
    pub material: Material,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cuts_like: Option<Material>,
}

/// The database.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Materials {
    pub version: u32,
    pub materials: Vec<Material>,
}

/// What [`Materials::merge`] did, each material by its name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaterialsMerged {
    pub added: Vec<String>,
    /// The ones left out, and the material that has one of their names.
    pub skipped: Vec<(String, String)>,
    /// The ones already here that the other database has differently: they stay as they are here.
    pub kept: Vec<String>,
    /// The ones that cut like a material left out, and now like none.
    pub unlinked: Vec<String>,
}

impl Default for Materials {
    fn default() -> Self {
        Materials { version: MATERIALS_VERSION, materials: Vec::new() }
    }
}

impl Materials {
    /// Read and check a database file.
    pub fn parse(text: &str) -> Result<Materials, RoutingError> {
        let db: Materials = serde_json::from_str(text).map_err(|e| RoutingError(format!("the material database can't be read: {e}")))?;
        if db.version > MATERIALS_VERSION {
            return err(format!("the material database is format {}, newer than this SolidCraft reads ({MATERIALS_VERSION})", db.version));
        }
        db.check()?;
        Ok(Materials { version: MATERIALS_VERSION, ..db })
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// A material by id, else by its name, else by one of its other names (any case).
    pub fn find(&self, key: &str) -> Option<&Material> {
        let key = key.trim();
        self.materials
            .iter()
            .find(|m| m.id == key)
            .or_else(|| self.materials.iter().find(|m| folded(&m.name) == folded(key)))
            .or_else(|| self.materials.iter().find(|m| m.is_named(key)))
    }

    /// The design's copy of the material named `name`, or `None` when the database has none.
    pub fn for_job(&self, name: &str) -> Option<JobMaterial> {
        // By name only: a job names a material as people write it, never by id.
        let material = self.materials.iter().find(|m| m.is_named(name))?.clone();
        let cuts_like = material.cuts_like.as_deref().and_then(|id| self.materials.iter().find(|m| m.id == id)).cloned();
        Some(JobMaterial { material, cuts_like })
    }

    /// An id no material has, from a name: "baltic-birch-plywood", then "-2", ...
    pub fn fresh_id(&self, name: &str) -> String {
        let ids: BTreeSet<&str> = self.materials.iter().map(|m| m.id.as_str()).collect();
        let base: String = name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let base = base.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
        let base = if base.is_empty() { "material".to_string() } else { base };
        if !ids.contains(base.as_str()) {
            return base;
        }
        (2..).map(|k| format!("{base}-{k}")).find(|id| !ids.contains(id.as_str())).unwrap_or(base)
    }

    /// Take out the material `id`. The materials that cut like it no longer name one: their names.
    pub fn remove(&mut self, id: &str) -> Vec<String> {
        self.materials.retain(|m| m.id != id);
        let mut unlinked = Vec::new();
        for m in &mut self.materials {
            if m.cuts_like.as_deref() == Some(id) {
                m.cuts_like = None;
                unlinked.push(m.name.clone());
            }
        }
        unlinked
    }

    /// Add the starter materials the database lacks, leaving every material it has as it is. A
    /// starter one of whose names is another material's is left out. Returns the names added, and
    /// for each left out its name and the material in its place.
    pub fn restore_starters(&mut self) -> (Vec<String>, Vec<(String, String)>) {
        let merged = self.merge(starter_materials());
        (merged.added, merged.skipped)
    }

    /// Add the materials of `other` the database lacks, leaving every material it has as it is. One
    /// whose id is here is the same material, and stays as it is here; one of whose names is another
    /// material's is left out.
    pub fn merge(&mut self, other: Materials) -> MaterialsMerged {
        let mut merged = MaterialsMerged::default();
        let mut ids: BTreeMap<String, usize> = self.materials.iter().enumerate().map(|(at, m)| (m.id.clone(), at)).collect();
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        for (at, m) in self.materials.iter().enumerate() {
            names.extend(m.names().map(|n| (folded(n), at)));
        }
        for m in other.materials {
            if let Some(held) = ids.get(&m.id).and_then(|at| self.materials.get(*at)) {
                if *held != m {
                    merged.kept.push(held.name.clone());
                }
                continue;
            }
            let held_by = m.names().filter_map(|n| names.get(&folded(n))).min().and_then(|at| self.materials.get(*at));
            if let Some(held) = held_by {
                merged.skipped.push((m.name, held.name.clone()));
                continue;
            }
            let at = self.materials.len();
            ids.insert(m.id.clone(), at);
            names.extend(m.names().map(|n| (folded(n), at)));
            merged.added.push(m.name.clone());
            self.materials.push(m);
        }
        // One that cut like a material left out names none.
        for m in &mut self.materials {
            if m.cuts_like.as_ref().is_some_and(|id| !ids.contains_key(id)) {
                m.cuts_like = None;
                merged.unlinked.push(m.name.clone());
            }
        }
        merged
    }

    /// What every database holds to, read or written: names and ids of one material each, sizes
    /// in range, and each `cuts_like` another material in it.
    pub fn check(&self) -> Result<(), RoutingError> {
        if self.materials.len() > MAX_MATERIALS {
            return err(format!("the database keeps at most {MAX_MATERIALS} materials"));
        }
        let mut ids = BTreeSet::new();
        let mut names: BTreeMap<String, &str> = BTreeMap::new();
        for m in &self.materials {
            check_material(m)?;
            if !ids.insert(m.id.as_str()) {
                return err(format!("two materials share the id '{}'", m.id));
            }
            for n in m.names() {
                if let Some(first) = names.insert(folded(n), &m.name) {
                    return err(format!("the name '{}' is used twice: by {first} and {}", n.trim(), m.name));
                }
            }
        }
        for m in &self.materials {
            if let Some(like) = &m.cuts_like {
                if *like == m.id {
                    return err(format!("{} can't cut like itself", m.name));
                }
                if !ids.contains(like.as_str()) {
                    return err(format!("{} cuts like '{like}', which the database doesn't have", m.name));
                }
            }
        }
        Ok(())
    }
}

fn check_material(m: &Material) -> Result<(), RoutingError> {
    if m.id.trim().is_empty() {
        return err("every material needs an id");
    }
    if m.name.trim().is_empty() {
        return err("every material needs a name");
    }
    if m.other_names.len() > MAX_OTHER_NAMES {
        return err(format!("{}: at most {MAX_OTHER_NAMES} other names", m.name));
    }
    for n in m.names() {
        if n.trim().is_empty() {
            return err(format!("{}: another name is empty", m.name));
        }
        if n.chars().count() > MAX_NAME {
            return err(format!("a material's name is at most {MAX_NAME} characters"));
        }
    }
    if m.thicknesses.len() > MAX_THICKNESSES {
        return err(format!("{}: at most {MAX_THICKNESSES} thicknesses", m.name));
    }
    if !m.thicknesses.iter().all(|t| *t > 0.0 && *t <= MAX_THICKNESS) {
        return err(format!("{}: a thickness must be above 0 and at most {MAX_THICKNESS} mm", m.name));
    }
    if m.notes.chars().count() > MAX_NOTES || m.warning.chars().count() > MAX_NOTES {
        return err(format!("{}: the notes and the warning are at most {MAX_NOTES} characters each", m.name));
    }
    Ok(())
}

/// The materials the database is made with: the ones hobby and sign-shop routers cut most. The
/// names the starter tools' cutting data uses ("Acrylic", "Aluminium") all find one.
///
/// `cuts_like` is set only between materials the bit makers' and workshops' charts put together,
/// the tougher of the two lending its data: plywood with softwood, hard Baltic birch with
/// hardwood, particleboard with MDF, HDPE and polycarbonate with acrylic. Amana Tool's 2D/3D
/// carving chart (ZrN-3D-Profiling-Feed-Chip-Load-Chart-v9) puts sign foam with MDF, and brass
/// with aluminium; the Techno CNC chart in use at university shops puts solid surface with cast
/// acrylic, and Sintra with polycarbonate and extruded acrylic, which lend from cast acrylic here, so
/// PVC foam board does too. The rest name none, so nothing is guessed for them.
///
/// The laser's No is for what university laser shops prohibit, and for metals, which a diode laser
/// doesn't cut. Thicknesses are ones suppliers list.
pub fn starter_materials() -> Materials {
    use LaserUse::{No, Unknown, Yes};
    use MaterialCategory::{Composite, Foam, Metal, Plastic, Wood};
    let m = |id: &str, name: &str, category, other: &[&str], laser, like: Option<&str>| Material {
        id: id.into(),
        name: name.into(),
        category,
        other_names: other.iter().map(|n| n.to_string()).collect(),
        laser,
        cuts_like: like.map(Into::into),
        ..Material::default()
    };
    let sheet = |material: Material, inches: &[f64]| Material { thicknesses: inches.iter().map(|t| t * 25.4).collect(), ..material };
    let warn = |material: Material, warning: &str| Material { warning: warning.into(), ..material };
    let note = |material: Material, notes: &str| Material { notes: notes.into(), ..material };
    const NO_LASER_FUMES: &str = "Never cut it with a laser: it gives off toxic fumes.";
    const FINE_DUST: &str = "Its dust is harmful to breathe: use extraction and a respirator, and never clear it with compressed air.";
    let materials = vec![
        m("softwood", "Softwood", Wood, &["Pine", "Spruce", "Fir", "Cedar"], Yes, None),
        m("hardwood", "Hardwood", Wood, &["Oak", "Maple", "Walnut", "Cherry", "Beech"], Yes, None),
        sheet(m("softwood-plywood", "Softwood plywood", Wood, &["Plywood"], Yes, Some("softwood")), &[0.25, 0.75]),
        note(
            sheet(m("baltic-birch-plywood", "Baltic birch plywood", Wood, &["Birch plywood", "Baltic birch"], Yes, Some("hardwood")), &[0.25, 0.75]),
            "Harder than construction plywood.",
        ),
        sheet(m("mdf", "MDF", Wood, &["Medium-density fibreboard", "Medium-density fiberboard"], Yes, None), &[0.25, 0.5, 0.625, 0.75]),
        m("particleboard", "Particleboard", Wood, &["Chipboard", "Melamine"], Unknown, Some("mdf")),
        sheet(m("cast-acrylic", "Cast acrylic", Plastic, &["Acrylic", "Plexiglass", "Perspex", "PMMA"], Yes, None), &[0.0625, 0.125]),
        note(
            m("extruded-acrylic", "Extruded acrylic", Plastic, &[], Yes, Some("cast-acrylic")),
            "Melts onto the bit more easily than cast acrylic: keep the feed up and the chips clear.",
        ),
        warn(
            note(
                sheet(m("hdpe", "HDPE", Plastic, &["High-density polyethylene"], No, Some("cast-acrylic")), &[0.1875]),
                "Soft: too light a chip melts it.",
            ),
            "Never cut it with a laser: it melts and can catch fire.",
        ),
        warn(
            sheet(m("polycarbonate", "Polycarbonate", Plastic, &["Lexan"], No, Some("cast-acrylic")), &[0.375]),
            "Never cut it with a laser: it melts and can catch fire.",
        ),
        warn(
            m("pvc-foam-board", "PVC foam board", Plastic, &["Expanded PVC", "Sintra", "PVC"], No, Some("cast-acrylic")),
            "Never cut it with a laser: it gives off chlorine gas.",
        ),
        warn(m("abs", "ABS", Plastic, &[], No, None), NO_LASER_FUMES),
        m("aluminium", "Aluminium", Metal, &["Aluminum"], No, None),
        m("brass", "Brass", Metal, &[], No, Some("aluminium")),
        m("solid-surface", "Solid surface", Composite, &["Corian"], Unknown, Some("cast-acrylic")),
        m("hdu-foam", "HDU sign foam", Foam, &["HDU", "High-density urethane", "Precision Board"], Unknown, Some("mdf")),
        warn(m("xps-foam", "XPS foam", Foam, &["Extruded polystyrene"], No, None), "Never cut it with a laser: it catches fire."),
        warn(m("g10-fr4", "G10 / FR4", Composite, &["G10", "FR4", "Garolite", "Fibreglass", "Fiberglass"], No, None), FINE_DUST),
        warn(
            m("carbon-fibre", "Carbon fibre", Composite, &["Carbon fiber", "CFRP"], No, None),
            "Its dust is harmful to breathe and conducts electricity: use extraction and a respirator, keep it out of the machine's electronics, and \
             never clear it with compressed air.",
        ),
    ];
    Materials { version: MATERIALS_VERSION, materials }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn the_starter_set_passes_its_own_checks_and_reads_back() {
        let db = starter_materials();
        db.check().unwrap();
        assert_eq!(db.materials.len(), 19);
        assert_eq!(Materials::parse(&db.to_text()).unwrap(), db);
    }

    /// Designs made before the database name the starter tools' materials.
    #[test]
    fn every_material_the_starter_tools_cut_is_in_the_database() {
        let db = starter_materials();
        for name in crate::starter().materials {
            assert!(db.for_job(&name).is_some(), "{name}");
        }
    }

    #[test]
    fn a_material_is_found_by_any_of_its_names_in_any_case() {
        let db = starter_materials();
        for (key, id) in [("acrylic", "cast-acrylic"), (" PLEXIGLASS ", "cast-acrylic"), ("Aluminum", "aluminium"), ("mdf", "mdf")] {
            assert_eq!(db.find(key).map(|m| m.id.as_str()), Some(id), "{key}");
        }
        assert!(db.find("Unobtainium").is_none());
        let job = db.for_job("Baltic birch").unwrap();
        assert_eq!((job.material.name.as_str(), job.cuts_like.unwrap().name.as_str()), ("Baltic birch plywood", "Hardwood"));
    }

    #[test]
    fn a_broken_database_is_refused_with_the_reason() {
        let refused = |change: &dyn Fn(&mut Materials)| {
            let mut db = starter_materials();
            change(&mut db);
            Materials::parse(&db.to_text()).unwrap_err().to_string()
        };
        assert!(refused(&|d| d.materials[0].name = "plexiglass".into()).contains("used twice"));
        assert!(refused(&|d| d.materials[1].id = "softwood".into()).contains("share the id"));
        assert!(refused(&|d| d.materials[0].cuts_like = Some("softwood".into())).contains("like itself"));
        assert!(refused(&|d| d.materials[0].cuts_like = Some("gone".into())).contains("doesn't have"));
        assert!(refused(&|d| d.materials[0].thicknesses = vec![0.0]).contains("thickness"));
        assert!(refused(&|d| d.materials[0].name = " ".into()).contains("needs a name"));
        assert!(refused(&|d| d.version = 2).contains("newer"));
        assert!(Materials::parse("").is_err(), "an empty file is a broken one, not an empty database");
    }

    #[test]
    fn removing_a_material_unlinks_the_ones_that_cut_like_it() {
        let mut db = starter_materials();
        assert_eq!(db.remove("cast-acrylic"), ["Extruded acrylic", "HDPE", "Polycarbonate", "PVC foam board", "Solid surface"]);
        db.check().unwrap();
    }

    #[test]
    fn restoring_adds_only_what_is_missing_and_changes_nothing_else() {
        let mut db = starter_materials();
        db.remove("brass");
        db.remove("mdf");
        db.materials[0].notes = "mine".into();
        db.materials.push(Material { id: "shop-mdf".into(), name: "mdf".into(), ..Material::default() });
        let (added, skipped) = db.restore_starters();
        assert_eq!(added, ["Brass"]);
        assert_eq!(skipped, [("MDF".to_string(), "mdf".to_string())], "its name is the user's material's");
        assert_eq!(db.materials[0].notes, "mine");
        db.check().unwrap();
        assert_eq!(db.restore_starters().0, Vec::<String>::new());
    }

    #[test]
    fn a_merge_adds_what_is_missing_and_says_what_it_left() {
        let m = |id: &str, name: &str, other: &[&str], like: Option<&str>| Material {
            id: id.into(),
            name: name.into(),
            other_names: other.iter().map(|n| n.to_string()).collect(),
            cuts_like: like.map(Into::into),
            ..Material::default()
        };
        let of = |materials| Materials { materials, ..Materials::default() };
        let mut db = of(vec![m("mine", "Shop MDF", &["MDF"], None), m("oak", "Oak", &[], None), m("pine", "Pine", &[], None)]);
        let before = db.clone();
        let merged = db.merge(of(vec![
            m("pine", "Pine", &[], None),
            m("oak", "White oak", &["Shop MDF"], None),
            m("mdf", "Fibreboard", &["mdf "], None),
            m("bamboo", "Bamboo", &[], Some("oak")),
            m("ply", "Bamboo ply", &[], Some("bamboo")),
            m("hdf", "HDF", &[], Some("mdf")),
        ]));
        assert_eq!(
            merged,
            MaterialsMerged {
                added: vec!["Bamboo".into(), "Bamboo ply".into(), "HDF".into()],
                skipped: vec![("Fibreboard".into(), "Shop MDF".into())],
                kept: vec!["Oak".into()],
                unlinked: vec!["HDF".into()],
            }
        );
        assert_eq!(db.materials[..3], before.materials[..], "every material it had is as it was");
        let links: Vec<_> = db.materials[3..].iter().map(|m| m.cuts_like.as_deref()).collect();
        assert_eq!(links, [Some("oak"), Some("bamboo"), None]);
        db.check().unwrap();
        let again = db.clone();
        assert_eq!(db.merge(again.clone()), MaterialsMerged::default(), "its own copy has nothing new");
        assert_eq!(db, again);
    }
}
