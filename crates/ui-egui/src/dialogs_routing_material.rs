//! New Material and Edit Material (`routing.material.add`, `routing.material.edit`): the form the
//! Materials panel ([`crate::routing_materials_panel`]) opens. OK runs the engine's command, which
//! refuses what the database can't hold and keeps the form open with its reason. Edit sends only
//! the fields changed, so a thickness the form shows rounded is never written back rounded.

use serde_json::{Map, Value, json};
use solidcraft_engine::feature_routing::{JobUnits, LaserUse, Material};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::routing_materials_panel::{CATEGORIES, category_id, category_key, job_units, thickness_list, unit_name};
use crate::tool_form::Field;

const LASER: [(LaserUse, &str); 3] = [(LaserUse::Unknown, "unknown"), (LaserUse::Yes, "yes"), (LaserUse::No, "no")];

#[derive(Clone, Debug, Default, PartialEq)]
struct Fields {
    name: String,
    /// The place in [`CATEGORIES`].
    category: usize,
    /// Separated by commas, as the thicknesses are.
    other_names: String,
    thicknesses: String,
    /// The place in [`MaterialForm::others`], after "None".
    cuts_like: usize,
    /// The place in [`LASER`].
    laser: usize,
    warning: String,
    notes: String,
}

#[derive(Clone, Debug)]
pub struct MaterialForm {
    /// The material edited; `None` makes a new one.
    id: Option<String>,
    fields: Fields,
    /// The fields as the form opened.
    opened: Fields,
    /// The database's other materials, id and name: what it can cut like.
    others: Vec<(String, String)>,
    units: JobUnits,
}

/// Open the form on `material`, or on a new one. `all` is the database.
pub(crate) fn open(app: &mut SolveApp, material: Option<&Material>, all: &[Material]) {
    let units = job_units(app);
    let blank = Material::default();
    let m = material.unwrap_or(&blank);
    let mut others: Vec<(String, String)> = all.iter().filter(|o| o.id != m.id).map(|o| (o.id.clone(), o.name.clone())).collect();
    others.sort_by_key(|(_, name)| name.to_lowercase());
    let fields = Fields {
        name: m.name.clone(),
        category: CATEGORIES.iter().position(|c| *c == m.category).unwrap_or(0),
        other_names: m.other_names.join(", "),
        thicknesses: thickness_list(&m.thicknesses, units),
        cuts_like: m.cuts_like.as_ref().and_then(|id| others.iter().position(|(o, _)| o == id)).map_or(0, |at| at + 1),
        laser: LASER.iter().position(|(l, _)| *l == m.laser).unwrap_or(0),
        warning: m.warning.clone(),
        notes: m.notes.clone(),
    };
    let form = MaterialForm { id: material.map(|m| m.id.clone()), opened: fields.clone(), fields, others, units };
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingMaterial(form), Vec::new()));
}

impl MaterialForm {
    fn params(&self) -> Result<Value, String> {
        let (f, was) = (&self.fields, &self.opened);
        let mut p = Map::new();
        if let Some(id) = &self.id {
            p.insert("material".into(), json!(id));
        }
        if f.name.trim().is_empty() {
            return Err(tr!("routing_material.name_required").to_string());
        }
        let new = self.id.is_none();
        let mut send = |key: &str, changed: bool, value: Value| {
            if new || changed {
                p.insert(key.into(), value);
            }
        };
        send("name", f.name != was.name, json!(f.name.trim()));
        send("category", f.category != was.category, json!(CATEGORIES.get(f.category).map(|c| category_id(*c))));
        let names: Vec<&str> = listed(&f.other_names).collect();
        send("other_names", f.other_names != was.other_names, json!(names));
        if new || f.thicknesses != was.thicknesses {
            send("thicknesses", true, json!(thicknesses(&f.thicknesses, self.units)?));
        }
        let like = f.cuts_like.checked_sub(1).and_then(|at| self.others.get(at)).map_or("", |(id, _)| id);
        send("cuts_like", f.cuts_like != was.cuts_like, json!(like));
        send("laser", f.laser != was.laser, json!(LASER.get(f.laser).map(|(_, id)| id)));
        send("warning", f.warning != was.warning, json!(f.warning.trim()));
        send("notes", f.notes != was.notes, json!(f.notes.trim()));
        Ok(Value::Object(p))
    }
}

/// The entries of a list typed with commas or semicolons; an empty one is left out.
fn listed(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', ';']).map(str::trim).filter(|s| !s.is_empty())
}

/// The typed thicknesses in mm: each a length in `units`, or in the unit it names ("3/4 in").
fn thicknesses(text: &str, units: JobUnits) -> Result<Vec<f64>, String> {
    listed(text)
        .map(|entry| crate::prefs::parse_length_mm(entry, 1.0 / units.mm()).ok_or_else(|| tr!("routing_material.bad_thickness", entry = entry)))
        .collect()
}

pub fn command_id(s: &MaterialForm) -> &'static str {
    if s.id.is_none() { "routing.material.add" } else { "routing.material.edit" }
}

pub fn title(s: &MaterialForm) -> &'static str {
    if s.id.is_none() { "cmd.routing.material.add" } else { "cmd.routing.material.edit" }
}

pub fn commands(s: &MaterialForm) -> Result<Vec<(String, Value)>, String> {
    Ok(vec![(command_id(s).to_string(), s.params()?)])
}

pub fn rows(host: &mut impl ToolBody, s: &mut MaterialForm) {
    let categories: Vec<&str> = CATEGORIES.iter().map(|c| solidcraft_ui_text::tr_by_id(category_key(*c))).collect();
    let laser = [tr!("routing_material.laser.unknown"), tr!("routing_material.laser.yes"), tr!("routing_material.laser.no")];
    let others: Vec<&str> = std::iter::once(tr!("routing_material.cuts_like_none")).chain(s.others.iter().map(|(_, name)| name.as_str())).collect();
    let thickness_label = tr!("routing_material.thicknesses", unit = unit_name(s.units));
    let f = &mut s.fields;
    host.show([
        Field::text("name", tr!("routing_tool.name"), &mut f.name, "").target("dialog:routing_material:name"),
        Field::choice("category", tr!("routing_material.category"), &mut f.category, &categories).target("dialog:routing_material:category"),
        Field::text("other_names", tr!("routing_material.other_names"), &mut f.other_names, "").target("dialog:routing_material:other_names"),
        Field::text("thicknesses", &thickness_label, &mut f.thicknesses, "").target("dialog:routing_material:thicknesses"),
        Field::hint("lists", tr!("routing_material.list_hint")),
        Field::choice("cuts_like", tr!("routing_material.cuts_like"), &mut f.cuts_like, &others).target("dialog:routing_material:cuts_like"),
        Field::choice("laser", tr!("routing_material.laser"), &mut f.laser, &laser).target("dialog:routing_material:laser"),
        Field::text("warning", tr!("routing_material.warning"), &mut f.warning, "").target("dialog:routing_material:warning"),
        Field::text("notes", tr!("routing_tool.notes"), &mut f.notes, "").target("dialog:routing_material:notes"),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edited(change: impl FnOnce(&mut Fields)) -> Result<Value, String> {
        let opened = Fields { name: "MDF".into(), thicknesses: "0.25, 0.625".into(), ..Fields::default() };
        let mut form = MaterialForm {
            id: Some("mdf".into()),
            fields: opened.clone(),
            opened,
            others: vec![("hardwood".into(), "Hardwood".into())],
            units: JobUnits::In,
        };
        change(&mut form.fields);
        form.params()
    }

    #[test]
    fn edit_sends_only_what_changed() {
        assert_eq!(edited(|_| {}), Ok(json!({"material": "mdf"})));
        assert_eq!(edited(|f| f.cuts_like = 1), Ok(json!({"material": "mdf", "cuts_like": "hardwood"})));
        assert_eq!(edited(|f| f.other_names = "Fibreboard; , HDF".into()), Ok(json!({"material": "mdf", "other_names": ["Fibreboard", "HDF"]})));
        assert!(edited(|f| f.name = "  ".into()).is_err());
    }

    #[test]
    fn thicknesses_are_typed_in_the_jobs_units_or_their_own() {
        let sent = edited(|f| f.thicknesses = "3/4, 18 mm".into()).unwrap();
        let mm: Vec<f64> = sent["thicknesses"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        assert!(mm.len() == 2 && (mm[0] - 19.05).abs() < 1e-9 && (mm[1] - 18.0).abs() < 1e-9, "{mm:?}");
        assert!(edited(|f| f.thicknesses = "thick".into()).unwrap_err().contains("thick"));
    }
}
