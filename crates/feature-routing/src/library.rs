//! The tool library: cutters with their exact geometry, organised in groups, with cutting data
//! (pass depth, stepover, speeds and feeds) per material and machine, and tool numbers per machine.
//! Kept as one JSON file shared by every design, in a format other programs read and write too, and
//! a design keeps a [`ToolSnapshot`] of the tools its toolpaths use, so it stays complete on its
//! own.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::tool::{Tool, ToolKind};
use crate::{RoutingError, err};

/// The format version written; older files are read and upgraded.
pub const VERSION: u32 = 1;

/// Pass depth, stepover, speeds and feeds for one material on one machine.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Cutting {
    /// The material's name: a label for people and for other programs that read the file.
    pub material: String,
    /// The material's hidden id in the material database: when the row and the job's material both
    /// have one, the row is that material's whatever either is named; a row without one (older
    /// files) goes by the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_id: Option<String>,
    /// The machine's name: a label for people and for other programs that read the file.
    pub machine: String,
    /// The machine's hidden id: when the row and the job both have one, the row is that machine's
    /// whatever either is named; a row without one (older files) goes by the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    /// Deepest cut per pass, mm.
    pub pass_depth: f64,
    /// Stepover, a fraction of the diameter.
    pub stepover: f64,
    pub rpm: f64,
    /// Feed and plunge rates, mm/min.
    pub feed: f64,
    pub plunge_feed: f64,
    /// Laser: power, % of full (`feed` is its speed).
    #[serde(skip_serializing_if = "is_zero")]
    pub power_pct: f64,
    /// Laser: passes round each shape.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub passes: u32,
    /// Laser: air assist on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub air_assist: bool,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}
fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

impl Default for Cutting {
    fn default() -> Self {
        Cutting {
            material: String::new(),
            material_id: None,
            machine: String::new(),
            machine_id: None,
            pass_depth: 1.5,
            stepover: 0.4,
            rpm: 18000.0,
            feed: 1000.0,
            plunge_feed: 300.0,
            power_pct: 0.0,
            passes: 0,
            air_assist: false,
        }
    }
}

/// A tool number on one machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Number {
    /// The machine's name, a label, as [`Cutting::machine`].
    pub machine: String,
    /// The machine's hidden id, as [`Cutting::machine_id`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    pub number: u32,
}

/// The machine cutting data and tool numbers are looked up for: its hidden id when known, and its
/// name. A row and a key that both carry an id match by id alone, so renaming a machine changes
/// nothing they find; otherwise the names match, in any case (older files, and a job with no
/// machine from the library).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MachineKey<'a> {
    pub id: Option<&'a str>,
    pub name: &'a str,
}

impl<'a> MachineKey<'a> {
    /// Whether a row with the machine id `id` and the name `name` is this machine's.
    pub fn matches(&self, id: Option<&str>, name: &str) -> bool {
        match (self.id.filter(|i| !i.is_empty()), id.filter(|i| !i.is_empty())) {
            (Some(a), Some(b)) => a == b,
            _ => same_name(self.name, name),
        }
    }
    /// The id to write on a new row: the key's, when it has one.
    pub fn id_owned(&self) -> Option<String> {
        self.id.filter(|i| !i.is_empty()).map(str::to_string)
    }
}

impl<'a> From<&'a str> for MachineKey<'a> {
    fn from(name: &'a str) -> Self {
        MachineKey { id: None, name }
    }
}

impl<'a> From<&'a String> for MachineKey<'a> {
    fn from(name: &'a String) -> Self {
        MachineKey { id: None, name }
    }
}

/// What a cutter is: its type and exact shape.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Geometry {
    pub kind: ToolKind,
    /// Cutting diameter, mm (V-bit: its widest; tapered ball nose: where the taper ends).
    pub diameter: f64,
    /// V-bit or tapered ball nose: included angle, degrees.
    pub angle_deg: f64,
    /// V-bit flat tip diameter, mm.
    pub tip_diameter: f64,
    /// Tapered ball nose tip radius, mm.
    pub tip_radius: f64,
    /// Bull nose corner radius, mm.
    pub corner_radius: f64,
    /// Keyhole bit: the neck's diameter above the head, mm.
    #[serde(skip_serializing_if = "is_zero")]
    pub neck_diameter: f64,
    /// Drag knife: how far the blade's tip trails the holder's axis, mm.
    #[serde(skip_serializing_if = "is_zero")]
    pub blade_offset: f64,
    pub flutes: u32,
    /// Cutting length, mm (0: not known).
    pub flute_length: f64,
}

impl Default for Geometry {
    fn default() -> Self {
        Geometry {
            kind: ToolKind::EndMill,
            diameter: 6.35,
            angle_deg: 90.0,
            tip_diameter: 0.0,
            tip_radius: 0.0,
            corner_radius: 0.0,
            neck_diameter: 0.0,
            blade_offset: 0.0,
            flutes: 2,
            flute_length: 0.0,
        }
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// A material as cutting data is looked up for it: every name it goes by, the job's first, and
/// every name of the material it cuts like.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CutMaterial {
    names: Vec<String>,
    like: Vec<String>,
    /// The material database's id for it, when the job's material is one of its entries.
    id: Option<String>,
    /// The id of the material it cuts like, when known.
    like_id: Option<String>,
}

/// Whether a row with the material id `row` may be the material with the id `key`: both known and
/// the same, or either unknown, so the names decide.
fn ids_allow(key: Option<&str>, row: Option<&str>) -> bool {
    match (key.filter(|k| !k.is_empty()), row.filter(|r| !r.is_empty())) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

/// Whether both ids are known and the same.
fn ids_match(key: Option<&str>, row: Option<&str>) -> bool {
    matches!((key.filter(|k| !k.is_empty()), row.filter(|r| !r.is_empty())), (Some(a), Some(b)) if a == b)
}

impl CutMaterial {
    /// A material known only by its name; an empty one is a job that names none.
    pub fn named(name: &str) -> Self {
        let name = name.trim();
        CutMaterial { names: if name.is_empty() { Vec::new() } else { vec![name.to_string()] }, like: Vec::new(), id: None, like_id: None }
    }
    /// The database's material `m`, which the job calls `name`.
    pub fn of(name: &str, m: &crate::JobMaterial) -> Self {
        let all = |m: &crate::Material| std::iter::once(m.name.clone()).chain(m.other_names.iter().cloned()).collect::<Vec<_>>();
        let mut names = CutMaterial::named(name).names;
        names.extend(all(&m.material));
        CutMaterial {
            names,
            like: m.cuts_like.as_ref().map(all).unwrap_or_default(),
            id: Some(m.material.id.clone()).filter(|i| !i.is_empty()),
            like_id: m.cuts_like.as_ref().map(|l| l.id.clone()).filter(|i| !i.is_empty()),
        }
    }
    /// The material database's id for it, when known.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }
    /// Whether the cutting row `c` is this material's own: by id when both have one, else by any of
    /// its names.
    pub fn owns(&self, c: &Cutting) -> bool {
        if ids_match(self.id(), c.material_id.as_deref()) {
            return true;
        }
        ids_allow(self.id(), c.material_id.as_deref()) && self.is_named(&c.material)
    }
    /// The name the job gives it; empty when it names none.
    pub fn name(&self) -> &str {
        self.names.first().map_or("", String::as_str)
    }
    /// Every name it goes by, in the order the lookup tries them.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(String::as_str)
    }
    pub fn is_unnamed(&self) -> bool {
        self.names.is_empty()
    }
    /// Whether `name` is one of its names (any case).
    pub fn is_named(&self, name: &str) -> bool {
        self.names.iter().any(|n| same_name(n, name))
    }
}

/// How a tool's cutting data fits the job's material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CuttingFit {
    /// The material's own, or data that names no material.
    Own,
    /// The data of the material it cuts like, named here.
    Like(String),
    /// None for this material: a G-code export refuses the tool.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
#[derive(Default)]
pub struct LibTool {
    /// Stable id: toolpaths refer to it.
    pub id: String,
    pub name: String,
    pub notes: String,
    pub geometry: Geometry,
    pub cutting: Vec<Cutting>,
    pub numbers: Vec<Number>,
    /// The units its sizes and feeds are shown and typed in (the library keeps mm). Absent: worked
    /// out from its name, so a "1/4 in" tool is in inches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units: Option<crate::setup::JobUnits>,
}

impl LibTool {
    /// The tool's cutting data and tool numbers for the machine `id` (by id, or by the name `old`
    /// where a row has no id) labelled `new` and given the id, so they stay that machine's under
    /// any later name. Whether any changed.
    pub fn rename_machine(&mut self, id: &str, old: &str, new: &str) -> bool {
        let key = MachineKey { id: Some(id), name: old };
        let mut moved = false;
        for c in self.cutting.iter_mut().filter(|c| key.matches(c.machine_id.as_deref(), &c.machine)) {
            moved |= c.machine != new || c.machine_id.as_deref() != Some(id);
            c.machine = new.to_string();
            c.machine_id = Some(id.to_string());
        }
        for n in self.numbers.iter_mut().filter(|n| key.matches(n.machine_id.as_deref(), &n.machine)) {
            moved |= n.machine != new || n.machine_id.as_deref() != Some(id);
            n.machine = new.to_string();
            n.machine_id = Some(id.to_string());
        }
        moved
    }

    /// The tool's cutting rows for the material `id` — by id, or, where a row has none, by one of
    /// `names` — given the id and labelled `label`: a material renamed in the database keeps its
    /// data. Whether any changed.
    pub fn link_material(&mut self, id: &str, names: &[String], label: &str) -> bool {
        let mut changed = false;
        for c in &mut self.cutting {
            let ours = c.material_id.as_deref() == Some(id) || (c.material_id.is_none() && names.iter().any(|n| same_name(n, &c.material)));
            if ours && (c.material_id.as_deref() != Some(id) || c.material != label) {
                c.material_id = Some(id.to_string());
                c.material = label.to_string();
                changed = true;
            }
        }
        changed
    }

    /// Whether the tool has cutting data that goes by one of `names` alone (no material id).
    pub fn names_material(&self, names: &[String]) -> bool {
        self.cutting.iter().any(|c| c.material_id.is_none() && names.iter().any(|n| same_name(n, &c.material)))
    }

    /// Whether the tool has cutting data or a tool number that goes by the machine name `name`
    /// alone (no machine id), in any case: rows a rename of that machine would cut off.
    pub fn names_machine(&self, name: &str) -> bool {
        self.cutting.iter().any(|c| c.machine_id.is_none() && same_name(&c.machine, name))
            || self.numbers.iter().any(|n| n.machine_id.is_none() && same_name(&n.machine, name))
    }

    /// The units its sizes and feeds are shown in: its own, else inches when its name says so.
    pub fn units(&self) -> crate::setup::JobUnits {
        self.units.unwrap_or_else(|| {
            let n = format!(" {} ", self.name.to_lowercase());
            if n.contains(" in ") || n.contains('"') || n.contains("inch") { crate::setup::JobUnits::In } else { crate::setup::JobUnits::Mm }
        })
    }

    /// The cutting data for a material on a machine, and how it fits. The material's own entry
    /// first (that machine's, else any machine's), then the one it cuts like, then an entry that
    /// names no material. With none of them the fit is [`CuttingFit::Missing`] and the data is only
    /// a starting point, another material's: never to be cut with. A job that names no material
    /// takes the tool's first entry.
    pub fn cutting_for<'m>(&self, material: &CutMaterial, machine: impl Into<MachineKey<'m>>) -> (Cutting, CuttingFit) {
        let machine = machine.into();
        let pick = |fits: &dyn Fn(&Cutting) -> bool| {
            let on = |c: &&Cutting| machine.matches(c.machine_id.as_deref(), &c.machine);
            self.cutting.iter().filter(|c| fits(c)).find(on).or_else(|| self.cutting.iter().find(|c| fits(c))).cloned()
        };
        let first = || self.cutting.first().cloned().unwrap_or_default();
        if material.is_unnamed() {
            return (pick(&|c| c.material.trim().is_empty()).unwrap_or_else(first), CuttingFit::Own);
        }
        // By the material's id first, then by its names in their order (a row of another material
        // that shares a name is not this one's); then the same for the one it cuts like.
        let (id, like_id) = (material.id.as_deref(), material.like_id.as_deref());
        if id.is_some()
            && let Some(c) = pick(&|c| ids_match(id, c.material_id.as_deref()))
        {
            return (c, CuttingFit::Own);
        }
        for name in &material.names {
            if let Some(c) = pick(&|c| ids_allow(id, c.material_id.as_deref()) && same_name(&c.material, name)) {
                return (c, CuttingFit::Own);
            }
        }
        if like_id.is_some()
            && let Some(c) = pick(&|c| ids_match(like_id, c.material_id.as_deref()))
        {
            let like = c.material.clone();
            return (c, CuttingFit::Like(like));
        }
        for name in &material.like {
            if let Some(c) = pick(&|c| ids_allow(like_id, c.material_id.as_deref()) && same_name(&c.material, name)) {
                let like = c.material.clone();
                return (c, CuttingFit::Like(like));
            }
        }
        match pick(&|c| c.material.trim().is_empty()) {
            Some(c) => (c, CuttingFit::Own),
            None => (first(), CuttingFit::Missing),
        }
    }
    pub fn number_on<'m>(&self, machine: impl Into<MachineKey<'m>>) -> Option<u32> {
        let machine = machine.into();
        self.numbers.iter().find(|n| machine.matches(n.machine_id.as_deref(), &n.machine)).map(|n| n.number)
    }
    /// The engine's tool: this geometry with the cutting data for a material and machine. It
    /// records the material the data is for, so data that is not the job's own says whose it is.
    pub fn tool_for<'m>(&self, material: &CutMaterial, machine: impl Into<MachineKey<'m>>) -> Tool {
        let machine = machine.into();
        let g = &self.geometry;
        let (c, fit) = self.cutting_for(material, machine);
        let made_for = if fit == CuttingFit::Own { material.name().to_string() } else { c.material.clone() };
        Tool {
            kind: g.kind,
            diameter: g.diameter,
            angle_deg: g.angle_deg,
            tip_diameter: g.tip_diameter,
            tip_radius: g.tip_radius,
            corner_radius: g.corner_radius,
            neck_diameter: g.neck_diameter,
            blade_offset: g.blade_offset,
            flutes: g.flutes,
            flute_length: g.flute_length,
            feed: c.feed,
            plunge_feed: c.plunge_feed,
            rpm: c.rpm,
            pass_depth: c.pass_depth,
            stepover: c.stepover,
            number: self.number_on(machine),
            library_name: Some(self.name.clone()),
            tool_id: Some(self.id.clone()).filter(|i| !i.is_empty()),
            material: Some(made_for),
            material_id: if fit == CuttingFit::Own { material.id().map(str::to_string) } else { c.material_id.clone() },
            machine: Some(machine.name.to_string()).filter(|n| !n.trim().is_empty()),
            machine_id: machine.id_owned(),
            power_pct: c.power_pct,
            passes: c.passes,
            air_assist: c.air_assist,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
#[derive(Default)]
pub struct Group {
    pub name: String,
    pub tools: Vec<LibTool>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Library {
    /// The library's hidden id: what a design and a machine link to it by, so its file can be
    /// renamed. Written by SolidCraft; empty in an older file until SolidCraft next writes it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub version: u32,
    pub materials: Vec<String>,
    pub machines: Vec<String>,
    pub groups: Vec<Group>,
}

impl Default for Library {
    fn default() -> Self {
        Library { id: String::new(), version: VERSION, materials: Vec::new(), machines: Vec::new(), groups: Vec::new() }
    }
}

/// The lookup [`Library::find`] and [`ToolSnapshot::find`] both run, in one implementation so the
/// two callers cannot drift: a tool by id, then by name (any case), then by its number on `machine`
/// — an earlier rule wins over a later one. The rules run in order, so the tools are materialised
/// once; a library holds dozens of tools, not thousands.
fn find_tool<'a>(tools: impl Iterator<Item = &'a LibTool>, key: &str, machine: MachineKey<'_>) -> Option<&'a LibTool> {
    let key = key.trim();
    let tools: Vec<&LibTool> = tools.collect();
    let by = |f: &dyn Fn(&LibTool) -> bool| tools.iter().copied().find(|t| f(t));
    by(&|t| t.id == key)
        .or_else(|| by(&|t| t.name.eq_ignore_ascii_case(key)))
        .or_else(|| key.trim_start_matches(['T', 't', '#']).parse::<u32>().ok().and_then(|n| by(&|t| t.number_on(machine) == Some(n))))
}

impl Library {
    /// Every tool's data for the machine `id` labelled `new` and given the id
    /// ([`LibTool::rename_machine`]), and the library's machine list renamed. Whether anything
    /// changed.
    pub fn rename_machine(&mut self, id: &str, old: &str, new: &str) -> bool {
        let mut moved = false;
        for t in self.groups.iter_mut().flat_map(|g| g.tools.iter_mut()) {
            moved |= t.rename_machine(id, old, new);
        }
        let folded = old.trim().to_lowercase();
        for m in self.machines.iter_mut().filter(|m| m.trim().to_lowercase() == folded) {
            *m = new.to_string();
            moved = true;
        }
        moved
    }

    /// Whether any tool has cutting data that goes by one of `names` alone (no material id).
    pub fn names_material(&self, names: &[String]) -> bool {
        self.tools().any(|(_, t)| t.names_material(names))
    }

    /// Whether any tool has data or a number that goes by the machine name `name` alone.
    pub fn names_machine(&self, name: &str) -> bool {
        self.tools().any(|(_, t)| t.names_machine(name))
    }

    pub fn tools(&self) -> impl Iterator<Item = (&Group, &LibTool)> {
        self.groups.iter().flat_map(|g| g.tools.iter().map(move |t| (g, t)))
    }
    /// A tool by id, by name (any case), or by its number on `machine`.
    pub fn find<'m>(&self, key: &str, machine: impl Into<MachineKey<'m>>) -> Option<&LibTool> {
        find_tool(self.tools().map(|(_, t)| t), key, machine.into())
    }
    pub fn find_mut(&mut self, id: &str) -> Option<&mut LibTool> {
        self.groups.iter_mut().flat_map(|g| g.tools.iter_mut()).find(|t| t.id == id)
    }
    /// Read a library file; an empty or missing file is an empty library.
    pub fn parse(text: &str) -> Result<Library, RoutingError> {
        if text.trim().is_empty() {
            return Ok(Library::default());
        }
        let mut lib: Library = serde_json::from_str(text).map_err(|e| RoutingError(format!("the tool library can't be read: {e}")))?;
        if lib.version > VERSION {
            return err(format!("the tool library is format {}, newer than this SolidCraft reads ({VERSION})", lib.version));
        }
        lib.version = VERSION;
        Ok(lib)
    }
    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
    pub fn check(&self) -> Result<(), RoutingError> {
        check_library_tools(self.tools().map(|(_, t)| t))
    }
    /// Gives the library's starter tools the cutting data the set has gained since it first shipped,
    /// and says how many entries it added. Only a tool that is still the starter's (its id, kind,
    /// diameter and flutes) and has nothing for the material gets one; nothing it holds changes.
    pub fn add_starter_data(&mut self) -> usize {
        let first = first_starter();
        let materials = crate::starter_materials();
        let mut added = 0;
        for &(id, material, (pass_depth, stepover, rpm, feed, plunge_feed)) in LATER_ROWS {
            let Some(was) = first.tools().map(|(_, t)| t).find(|t| t.id == id) else { continue };
            let Some(tool) = self.find_mut(id) else { continue };
            let (g, w) = (&tool.geometry, &was.geometry);
            if (g.kind, g.flutes) != (w.kind, w.flutes) || (g.diameter - w.diameter).abs() > 1e-6 {
                continue;
            }
            let names = materials.for_job(material).map_or_else(|| CutMaterial::named(material), |m| CutMaterial::of(material, &m));
            if tool.cutting.iter().any(|c| names.is_named(&c.material)) {
                continue;
            }
            // On the machine the tool's other data is for, so a renamed one isn't split in two.
            let on = tool.cutting.iter().find(|c| [ROUTER, FIRST_ROUTER].contains(&c.machine.as_str())).or(tool.cutting.first());
            let (machine, machine_id) = on.map_or_else(|| (ROUTER.to_string(), None), |c| (c.machine.clone(), c.machine_id.clone()));
            tool.cutting.push(Cutting {
                material: material.to_string(),
                machine,
                machine_id,
                pass_depth,
                stepover,
                rpm,
                feed,
                plunge_feed,
                ..Cutting::default()
            });
            if !self.materials.iter().any(|m| names.is_named(m)) {
                self.materials.push(material.to_string());
            }
            added += 1;
        }
        added
    }
    /// Write `tools` into the library: a tool whose id the library holds is replaced where it
    /// stands (its group kept), and any other is added to the group `home`, made first in the
    /// list when the library has none of that name. The library's other tools, its materials and
    /// its machines stay as they are.
    pub fn merge_tools(&mut self, tools: &[LibTool], home: &str) {
        for t in tools {
            if let Some(held) = self.find_mut(&t.id) {
                *held = t.clone();
                continue;
            }
            match self.groups.iter_mut().find(|g| g.name == home) {
                Some(g) => g.tools.push(t.clone()),
                None => self.groups.insert(0, Group { name: home.to_string(), tools: vec![t.clone()] }),
            }
        }
    }
}

/// The checks every tool must pass, wherever it is kept: a name, a diameter above 0, and the
/// cutting data its kind runs with. The library's [`Library::check`] and the design's
/// [`ToolSnapshot::check`] both run it.
pub fn check_tool(t: &LibTool) -> Result<(), RoutingError> {
    if t.name.trim().is_empty() {
        return err("every tool needs a name");
    }
    let g = &t.geometry;
    if !(g.diameter > 0.0) {
        return err(format!("{}: the diameter must be above 0", t.name));
    }
    if g.kind == ToolKind::Laser {
        for c in &t.cutting {
            if !(c.feed > 0.0 && c.power_pct > 0.0 && c.power_pct <= 100.0) {
                return err(format!(
                    "{} ({}, {}): a laser needs a speed above 0 and a power above 0 and at most 100%",
                    t.name, c.material, c.machine
                ));
            }
        }
        return Ok(());
    }
    if g.kind == ToolKind::DragKnife {
        // The spindle is off and the blade goes in once: only the feeds count.
        for c in &t.cutting {
            if !(c.feed > 0.0 && c.plunge_feed > 0.0 && c.rpm == 0.0) {
                return err(format!("{} ({}, {}): a drag knife needs feeds above 0 and a spindle speed of 0", t.name, c.material, c.machine));
            }
        }
        return Ok(());
    }
    if g.flutes == 0 {
        return err(format!("{}: it needs at least one flute", t.name));
    }
    for c in &t.cutting {
        if !(c.feed > 0.0 && c.plunge_feed > 0.0 && c.rpm > 0.0 && c.pass_depth > 0.0) {
            return err(format!("{} ({}, {}): feeds, speed and pass depth must be above 0", t.name, c.material, c.machine));
        }
    }
    Ok(())
}

/// Two tools sharing a tool number on one machine (machines matched in any case, as
/// [`LibTool::number_on`] matches them): to the machine they would be one tool, so a program
/// would cut with the wrong one. The first clash found, in the tools' order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberClash {
    pub number: u32,
    /// The machine, as the first tool spells it (empty: none named).
    pub machine: String,
    pub first: String,
    pub second: String,
}

/// The first [`NumberClash`] among `tools`, or `None` when every number is one tool's.
pub fn number_clash<'a>(tools: impl Iterator<Item = &'a LibTool>) -> Option<NumberClash> {
    // Each pair by `MachineKey::matches`: an older row that names the machine alone and a row with
    // its id are on one machine when the names agree, so keying by the id or the name would let the
    // two share a number unseen. A design holds dozens of numbers, not thousands.
    let mut held: Vec<(&Number, &str)> = Vec::new();
    for t in tools {
        for n in &t.numbers {
            let key = MachineKey { id: n.machine_id.as_deref(), name: &n.machine };
            // The machine as the first tool spells it, as the clash has always been named.
            if let Some((h, first)) = held.iter().find(|(h, _)| h.number == n.number && key.matches(h.machine_id.as_deref(), &h.machine)) {
                return Some(NumberClash { number: n.number, machine: h.machine.clone(), first: (*first).to_string(), second: t.name.clone() });
            }
            held.push((n, t.name.as_str()));
        }
    }
    None
}

/// [`check_tool`] on each tool, and no two tools sharing an id.
fn check_library_tools<'a>(tools: impl Iterator<Item = &'a LibTool>) -> Result<(), RoutingError> {
    let mut ids = BTreeSet::new();
    for t in tools {
        if t.name.trim().is_empty() {
            return err("every tool needs a name");
        }
        if !ids.insert(t.id.as_str()) {
            return err(format!("two tools share the id '{}'", t.id));
        }
        check_tool(t)?;
    }
    Ok(())
}

/// Starting values: a common set of router bits, with cutting data for a few materials on one
/// machine: a hobby router with a 1.5 kW, 24,000 rpm spindle, such as a Onefinity.
///
/// Feed = rpm x flutes x chip load, with chip loads at or below the low end of the bit makers'
/// charts (Amana's, Freud's and SpeTool's, for industrial routers cutting 1 x the diameter deep), since a
/// hobby gantry flexes more: passes about half the diameter deep in wood, 0.1-0.5 mm in aluminium.
/// Speeds drop for 1/4 in bits, acrylic and aluminium so the bit cuts chips instead of rubbing
/// (which melts acrylic and welds aluminium to the flutes); drills run at 8,000 rpm, about the
/// lowest such a spindle turns. Plunge is about 30% of the feed. They are starting points: check
/// them against the bit maker's figures and a cut in scrap.
pub fn starter() -> Library {
    let mut lib = first_starter();
    lib.add_starter_data();
    link_to_starters(&mut lib);
    lib
}

/// The starter machine the bits' cutting data and tool numbers are for.
const ROUTER: &str = "Generic GRBL router";
/// The starter machine the laser's are for.
const LASER: &str = "xTool D1 Pro";
/// What the starter set called its one machine before SolidCraft had a machine library: the
/// libraries made then still do.
const FIRST_ROUTER: &str = "My router";

/// Gives the starter set's rows and numbers the hidden ids of the starter materials and machines
/// they name, so what a new user has belongs together from the start.
fn link_to_starters(lib: &mut Library) {
    let (materials, machines) = (crate::starter_materials(), crate::starter_machines());
    let machine_id = |name: &str| machines.find(name).map(|m| m.id.clone());
    for t in lib.groups.iter_mut().flat_map(|g| &mut g.tools) {
        for c in &mut t.cutting {
            c.material_id = materials.find(&c.material).map(|m| m.id.clone());
            c.machine_id = machine_id(&c.machine);
        }
        for n in &mut t.numbers {
            n.machine_id = machine_id(&n.machine);
        }
    }
}

/// Cutting data the starter tools gained with the material database: the tool's id, the material,
/// then pass depth mm, stepover, rpm, feed and plunge feed mm/min.
///
/// Only where a maker publishes a figure for the cutter and the material, and no material the
/// charts group it with lends its own (`cuts_like`). The figures are for 2-flute carbide bits at
/// 18,000 rpm and one diameter deep; these pass at half that depth or less.
type StarterRow = (&'static str, &'static str, (f64, f64, f64, f64, f64));
const LATER_ROWS: &[StarterRow] = &[
    // Amana Tool, "2 Flute Solid Carbide Foam Cutting Spiral Router Bits" (Foam-Cutting-Speed-Chart-v7),
    // square and ball ends: 1/8 in 100-140 in/min, 1/4 in and 6 mm 140-210. The low end, half as deep.
    (crate::starter_ids::tool::END_MILL_1_8_IN, "XPS foam", (1.6, 0.4, 18000.0, 2540.0, 800.0)),
    (crate::starter_ids::tool::END_MILL_1_4_IN, "XPS foam", (3.2, 0.4, 18000.0, 3550.0, 1000.0)),
    (crate::starter_ids::tool::END_MILL_6_MM, "XPS foam", (3.0, 0.4, 18000.0, 3550.0, 1000.0)),
    (crate::starter_ids::tool::BALL_NOSE_1_8_IN, "XPS foam", (1.6, 0.1, 18000.0, 2540.0, 800.0)),
    (crate::starter_ids::tool::BALL_NOSE_1_4_IN, "XPS foam", (3.2, 0.1, 18000.0, 3550.0, 1000.0)),
    // Amana Tool, "2 & 3 Flute Composite, Fiberglass & Phenolic Cutting ZrN Coated Router Bits"
    // (Composite-Fiberglass-Phenolic-Cutting-Speed-Chart-v5), fiberglass, 2 flutes: 1/8 in and
    // 1/4 in 110-180 in/min. Half the low end, a quarter as deep; 6 mm takes the 1/4 in's.
    (crate::starter_ids::tool::END_MILL_1_8_IN, "G10 / FR4", (0.8, 0.4, 18000.0, 1400.0, 350.0)),
    (crate::starter_ids::tool::END_MILL_1_4_IN, "G10 / FR4", (1.5, 0.4, 18000.0, 1400.0, 350.0)),
    (crate::starter_ids::tool::END_MILL_6_MM, "G10 / FR4", (1.5, 0.4, 18000.0, 1400.0, 350.0)),
];

/// The starter set as it first shipped.
fn first_starter() -> Library {
    const MATERIALS: [&str; 5] = ["Softwood", "Hardwood", "MDF", "Acrylic", "Aluminium"];
    // Per material, in MATERIALS' order: (pass depth mm, stepover, rpm, feed, plunge feed mm/min).
    type Rows = [(f64, f64, f64, f64, f64); 5];
    let end_mill_18: Rows = [
        (1.6, 0.4, 18000.0, 2740.0, 800.0),
        (1.2, 0.4, 18000.0, 2290.0, 640.0),
        (1.6, 0.4, 18000.0, 3200.0, 960.0),
        (1.0, 0.4, 16000.0, 2030.0, 500.0),
        (0.5, 0.3, 12000.0, 610.0, 150.0),
    ];
    let end_mill_14: Rows = [
        (3.2, 0.4, 16000.0, 3660.0, 1000.0),
        (2.5, 0.4, 16000.0, 3250.0, 900.0),
        (3.2, 0.4, 16000.0, 4060.0, 1000.0),
        (2.0, 0.4, 14000.0, 2840.0, 700.0),
        (0.5, 0.25, 12000.0, 1100.0, 200.0),
    ];
    let end_mill_6mm: Rows = [
        (3.0, 0.4, 16000.0, 3500.0, 1000.0),
        (2.4, 0.4, 16000.0, 3100.0, 900.0),
        (3.0, 0.4, 16000.0, 3900.0, 1000.0),
        (1.9, 0.4, 14000.0, 2700.0, 700.0),
        (0.5, 0.25, 12000.0, 1050.0, 200.0),
    ];
    let ball_18: Rows = [
        (1.6, 0.1, 18000.0, 3200.0, 1000.0),
        (1.2, 0.1, 18000.0, 2740.0, 800.0),
        (1.6, 0.1, 18000.0, 3200.0, 1000.0),
        (0.8, 0.1, 16000.0, 2030.0, 600.0),
        (0.3, 0.1, 14000.0, 710.0, 200.0),
    ];
    let ball_14: Rows = [
        (3.2, 0.1, 16000.0, 4060.0, 1000.0),
        (2.5, 0.1, 16000.0, 3250.0, 900.0),
        (3.2, 0.1, 16000.0, 4060.0, 1000.0),
        (1.6, 0.1, 14000.0, 2840.0, 700.0),
        (0.4, 0.1, 12000.0, 910.0, 200.0),
    ];
    let bull_14: Rows = end_mill_14.map(|(d, _, rpm, f, p)| (d, 0.2, rpm, f, p));
    let tapered: Rows = [
        (1.5, 0.12, 18000.0, 1370.0, 450.0),
        (1.0, 0.12, 18000.0, 1200.0, 400.0),
        (1.5, 0.12, 18000.0, 1370.0, 450.0),
        (0.5, 0.12, 18000.0, 1000.0, 300.0),
        (0.2, 0.12, 18000.0, 730.0, 200.0),
    ];
    let v_bit: Rows = [
        (3.0, 0.2, 18000.0, 1830.0, 600.0),
        (2.0, 0.2, 18000.0, 1650.0, 550.0),
        (3.0, 0.2, 18000.0, 3000.0, 1000.0),
        (1.0, 0.2, 16000.0, 1630.0, 500.0),
        (0.2, 0.2, 12000.0, 610.0, 150.0),
    ];
    let engraver: Rows = [
        (0.5, 0.2, 18000.0, 910.0, 300.0),
        (0.4, 0.2, 18000.0, 690.0, 230.0),
        (0.5, 0.2, 18000.0, 910.0, 300.0),
        (0.3, 0.2, 16000.0, 610.0, 200.0),
        (0.1, 0.2, 12000.0, 400.0, 100.0),
    ];
    // A drill only plunges; its pass depth is a peck: twice the diameter in wood, once in the rest.
    let drill_3: Rows = [
        (6.0, 0.4, 8000.0, 810.0, 810.0),
        (6.0, 0.4, 8000.0, 610.0, 610.0),
        (6.0, 0.4, 8000.0, 810.0, 810.0),
        (3.0, 0.4, 8000.0, 610.0, 610.0),
        (3.0, 0.4, 8000.0, 410.0, 410.0),
    ];
    let drill_6: Rows = [
        (12.0, 0.4, 8000.0, 1220.0, 1220.0),
        (12.0, 0.4, 8000.0, 1020.0, 1020.0),
        (12.0, 0.4, 8000.0, 1220.0, 1220.0),
        (6.0, 0.4, 8000.0, 810.0, 810.0),
        (6.0, 0.4, 8000.0, 410.0, 410.0),
    ];
    // A single-form thread mill cuts one tooth's profile on a helix, so it is fed far slower than
    // an end mill of its size: about a fifth of the 1/8 in end mill's feeds, with the spindle
    // lower in the harder materials. Conservative starting points; check on scrap.
    let thread_mill: Rows = [
        (1.0, 0.4, 16000.0, 600.0, 300.0),
        (0.8, 0.4, 16000.0, 500.0, 250.0),
        (1.0, 0.4, 16000.0, 600.0, 300.0),
        (0.6, 0.4, 14000.0, 400.0, 200.0),
        (0.3, 0.4, 10000.0, 150.0, 100.0),
    ];
    let cutting = |rows: Rows| -> Vec<Cutting> {
        MATERIALS
            .iter()
            .zip(rows)
            .map(|(m, (pass_depth, stepover, rpm, feed, plunge_feed))| Cutting {
                material: m.to_string(),
                machine: ROUTER.to_string(),
                pass_depth,
                stepover,
                rpm,
                feed,
                plunge_feed,
                ..Cutting::default()
            })
            .collect()
    };
    let mut lib = Library {
        id: String::new(),
        version: VERSION,
        materials: MATERIALS.iter().map(|m| m.to_string()).collect(),
        machines: vec![ROUTER.to_string(), LASER.to_string()],
        groups: Vec::new(),
    };
    use crate::starter_ids::tool as starter_tool;
    let mut number = 0;
    let mut tool = |id: &str, name: &str, g: Geometry, rows: Rows, notes: &str| {
        number += 1;
        LibTool {
            id: id.to_string(),
            name: name.to_string(),
            notes: notes.to_string(),
            cutting: cutting(rows),
            geometry: g,
            numbers: vec![Number { machine: ROUTER.to_string(), number, ..Number::default() }],
            units: None,
        }
    };
    let em = |d: f64, fl: f64| Geometry { kind: ToolKind::EndMill, diameter: d, flutes: 2, flute_length: fl, ..Geometry::default() };
    let groups = vec![
        (
            "End Mills",
            vec![
                tool(starter_tool::END_MILL_1_8_IN, "1/8 in end mill", em(3.175, 12.7), end_mill_18, "2-flute upcut"),
                tool(starter_tool::END_MILL_1_4_IN, "1/4 in end mill", em(6.35, 25.4), end_mill_14, "2-flute upcut"),
                tool(starter_tool::END_MILL_6_MM, "6 mm end mill", em(6.0, 22.0), end_mill_6mm, "2-flute upcut"),
            ],
        ),
        (
            "Ball Nose",
            vec![
                tool(
                    starter_tool::BALL_NOSE_1_8_IN,
                    "1/8 in ball nose",
                    Geometry { kind: ToolKind::BallNose, diameter: 3.175, flutes: 2, flute_length: 12.7, ..Geometry::default() },
                    ball_18,
                    "",
                ),
                tool(
                    starter_tool::BALL_NOSE_1_4_IN,
                    "1/4 in ball nose",
                    Geometry { kind: ToolKind::BallNose, diameter: 6.35, flutes: 2, flute_length: 25.4, ..Geometry::default() },
                    ball_14,
                    "",
                ),
                tool(
                    starter_tool::BULL_NOSE_1_4_IN_R1,
                    "1/4 in bull nose r1",
                    Geometry { kind: ToolKind::BullNose, diameter: 6.35, corner_radius: 1.0, flutes: 2, flute_length: 19.0, ..Geometry::default() },
                    bull_14,
                    "corner radius 1 mm",
                ),
            ],
        ),
        (
            "Tapered Ball Nose",
            vec![tool(
                starter_tool::TAPERED_BALL_NOSE_1_16_IN,
                "1/16 in tapered ball nose",
                Geometry {
                    kind: ToolKind::TaperedBallNose,
                    diameter: 6.35,
                    angle_deg: 7.2,
                    tip_radius: 0.79375,
                    flutes: 2,
                    flute_length: 25.4,
                    ..Geometry::default()
                },
                tapered,
                "1/32 in tip radius, 3.6 degrees per side, 1/4 in shank",
            )],
        ),
        (
            "V-Bits",
            vec![
                tool(
                    starter_tool::V_BIT_60_DEG,
                    "60 deg V-bit",
                    Geometry { kind: ToolKind::VBit, diameter: 12.7, angle_deg: 60.0, flutes: 2, flute_length: 11.0, ..Geometry::default() },
                    v_bit,
                    "1/2 in",
                ),
                tool(
                    starter_tool::V_BIT_90_DEG,
                    "90 deg V-bit",
                    Geometry { kind: ToolKind::VBit, diameter: 12.7, angle_deg: 90.0, flutes: 2, flute_length: 6.35, ..Geometry::default() },
                    v_bit,
                    "1/2 in",
                ),
            ],
        ),
        (
            "Engraving",
            vec![tool(
                starter_tool::ENGRAVER_30_DEG_0_2_MM,
                "30 deg engraver 0.2 mm tip",
                Geometry {
                    kind: ToolKind::VBit,
                    diameter: 3.175,
                    angle_deg: 30.0,
                    tip_diameter: 0.2,
                    flutes: 1,
                    flute_length: 5.5,
                    ..Geometry::default()
                },
                engraver,
                "",
            )],
        ),
        (
            "Drills",
            vec![
                tool(
                    starter_tool::DRILL_3_MM,
                    "3 mm drill",
                    Geometry { kind: ToolKind::Drill, diameter: 3.0, angle_deg: 118.0, flutes: 2, flute_length: 30.0, ..Geometry::default() },
                    drill_3,
                    "",
                ),
                tool(
                    starter_tool::DRILL_6_MM,
                    "6 mm drill",
                    Geometry { kind: ToolKind::Drill, diameter: 6.0, angle_deg: 118.0, flutes: 2, flute_length: 50.0, ..Geometry::default() },
                    drill_6,
                    "",
                ),
            ],
        ),
        (
            "Thread Mills",
            vec![tool(
                starter_tool::THREAD_MILL_4_MM,
                "4 mm thread mill",
                Geometry { kind: ToolKind::ThreadMill, diameter: 4.0, flutes: 3, flute_length: 10.0, ..Geometry::default() },
                thread_mill,
                "60 degree single-form, 6 mm shank: internal threads from M6 and 1/4-20 up",
            )],
        ),
    ];
    lib.groups = groups.into_iter().map(|(name, tools)| Group { name: name.to_string(), tools }).collect();
    // A keyhole bit for hanging slots, in wood only: it plunges to full depth and runs the slot
    // in one pass, on a neck half its head's width, so it is fed gently. Starting points; check
    // on scrap.
    let keyhole_rows = [("Softwood", 600.0, 250.0), ("Hardwood", 450.0, 200.0), ("MDF", 600.0, 250.0)];
    let keyhole = LibTool {
        id: starter_tool::KEYHOLE_3_8_IN.into(),
        name: "3/8 in keyhole bit".into(),
        notes: "3/8 in head 1/8 in tall on a 3/16 in neck: check these against your own bit. Wood only; feeds are starting points, check on scrap"
            .into(),
        geometry: Geometry { kind: ToolKind::Keyhole, diameter: 9.525, neck_diameter: 4.7625, flutes: 2, flute_length: 3.175, ..Geometry::default() },
        cutting: keyhole_rows
            .iter()
            .map(|&(m, feed, plunge_feed)| Cutting {
                material: m.into(),
                machine: ROUTER.into(),
                pass_depth: 12.0,
                stepover: 0.4,
                rpm: 16000.0,
                feed,
                plunge_feed,
                ..Cutting::default()
            })
            .collect(),
        // The next router number after the tools above.
        numbers: vec![Number { machine: ROUTER.to_string(), number: number + 1, ..Number::default() }],
        units: Some(crate::setup::JobUnits::In),
    };
    lib.groups.push(Group { name: "Keyhole Bits".into(), tools: vec![keyhole] });
    // A drag knife for card, vinyl and thin foam, which no starter material is: it has no cutting
    // data, so a job asks for the user's own before it cuts.
    let drag_knife = LibTool {
        id: starter_tool::DRAG_KNIFE_0_25_MM.into(),
        name: "Drag knife, 0.25 mm offset".into(),
        notes: "A 45 degree blade trailing 0.25 mm in a 1/4 in holder: check the offset against your own. Add cutting data for the card, \
                vinyl or foam you cut; it cuts with the spindle off"
            .into(),
        geometry: Geometry { kind: ToolKind::DragKnife, diameter: 6.35, blade_offset: 0.25, flutes: 1, ..Geometry::default() },
        cutting: Vec::new(),
        numbers: vec![Number { machine: ROUTER.to_string(), number: number + 2, ..Number::default() }],
        units: None,
    };
    lib.groups.push(Group { name: "Drag Knives".into(), tools: vec![drag_knife] });
    // A diode laser, for Laser Profile: an xTool D1 Pro's 10 W module cutting 3 mm sheet. Starting
    // points well short of the maker's figures; a diode doesn't cut clear acrylic or metal.
    let laser_rows = [("Softwood", 300.0, 2), ("Hardwood", 200.0, 3), ("MDF", 240.0, 3)];
    let laser = LibTool {
        id: starter_tool::XTOOL_D1_PRO_10_W_LASER.into(),
        name: "xTool D1 Pro 10 W laser".into(),
        notes: "Kerf about 0.1 mm. Speeds for 3 mm sheet at full power: check on scrap. Diode lasers don't cut clear acrylic or metal".into(),
        geometry: Geometry { kind: ToolKind::Laser, diameter: 0.1, flutes: 1, ..Geometry::default() },
        cutting: laser_rows
            .iter()
            .map(|&(m, feed, passes)| Cutting {
                material: m.into(),
                machine: LASER.into(),
                feed,
                power_pct: 100.0,
                passes,
                air_assist: true,
                ..Cutting::default()
            })
            .collect(),
        numbers: vec![Number { machine: LASER.to_string(), number: 90, ..Number::default() }],
        units: Some(crate::setup::JobUnits::Mm),
    };
    lib.groups.push(Group { name: "Lasers".into(), tools: vec![laser] });
    lib
}

/// The design's copy of the library tools its toolpaths use, kept as the library holds them —
/// geometry plus cutting data per material and machine, and tool numbers per machine — so the
/// design stays complete without the library file. A snapshot is stored in `Document.routing`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct ToolSnapshot {
    /// The library the tools were copied from (`Setup.library`), when they came from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    pub tools: Vec<LibTool>,
}

impl ToolSnapshot {
    /// [`feeds_for_job`] from the design's copy of its tools: the job's material and machine are
    /// the Setup's names (the design carries no library's lists to default them from), so a
    /// toolpath made before the material changed cuts with the new material's data.
    pub fn feeds_for_job(&self, tool: &mut Tool, setup: &crate::setup::Setup) -> CuttingFit {
        let machine = setup.machine_key();
        feeds_from(tool, &setup.cut_material(), machine, |k| self.find(k, machine))
    }
    /// Gives `tool`, a toolpath's own copy, the name and the number its design tool has now on the
    /// job's machine, so a program names and loads the right one. They change nothing that is cut,
    /// so they are read when a program is written, and never make a toolpath out of date. An older
    /// toolpath's tool, with no hidden id, goes by its name and gains the id, when the tool of that
    /// name still cuts the same shape: another shape is another tool that took the name since. A
    /// tool the design no longer has loses its number, which can be another tool's by now or on
    /// this machine: one without a number is loaded by hand. It keeps its name, unless a design
    /// tool has that name now: then it is named by its size, so the wrong one is not loaded.
    pub fn name_and_number(&self, tool: &mut Tool, setup: &crate::setup::Setup) {
        let machine = setup.machine_key();
        let found = match (&tool.tool_id, &tool.library_name) {
            (Some(id), _) => self.tools.iter().find(|t| t.id == *id),
            (None, Some(name)) => {
                let same = |t: &&LibTool| t.name.eq_ignore_ascii_case(name) && t.tool_for(&setup.cut_material(), machine).same_shape(tool);
                self.tools.iter().find(same)
            }
            // Neither says which tool it was: it stays as it is.
            (None, None) => return,
        };
        match found {
            Some(t) => {
                tool.tool_id = Some(t.id.clone()).filter(|id| !id.is_empty());
                tool.library_name = Some(t.name.clone());
                tool.number = t.number_on(machine);
            }
            None => {
                tool.number = None;
                let taken = |name: &String| self.tools.iter().any(|t| t.name.eq_ignore_ascii_case(name));
                tool.library_name = tool.library_name.take().filter(|name| !taken(name));
            }
        }
    }
    /// The toolpath as the job cuts it: each of its tools with the job material's cutting data
    /// ([`ToolSnapshot::feeds_for_job`]). Its passes depend on them, so this, and not the toolpath
    /// as it was made, is what is computed and fingerprinted.
    pub fn for_job(&self, toolpath: &crate::ToolpathDef, setup: &crate::setup::Setup) -> crate::ToolpathDef {
        let mut cut = toolpath.clone();
        for tool in cut.kind.tools_mut() {
            self.feeds_for_job(tool, setup);
        }
        cut
    }
    /// A tool by id, by name (any case), or by its number on `machine`: the same lookup as
    /// [`Library::find`], so code that reads either finds a tool the same way.
    pub fn find<'m>(&self, key: &str, machine: impl Into<MachineKey<'m>>) -> Option<&LibTool> {
        find_tool(self.tools.iter(), key, machine.into())
    }
    /// The first name `base` gives that no design tool has: `base`, else `base 2`, `base 3`, ...
    /// The one naming rule for a new tool: the engine mints a name with it when a call gives none,
    /// and the Edit Tool form shows the name a new tool would take before it exists.
    pub fn fresh_name(&self, base: &str) -> String {
        let taken = |n: &str| self.tools.iter().any(|t| t.name.trim().eq_ignore_ascii_case(n));
        if !taken(base) {
            return base.to_string();
        }
        (2..).map(|k| format!("{base} {k}")).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
    }
    /// The library's checks, on the design's tools.
    pub fn check(&self) -> Result<(), RoutingError> {
        check_library_tools(self.tools.iter())
    }
}

/// The job's material and machine: the setup's (spelled as the database spells them), else the
/// database's first.
pub fn job_context(lib: &Library, setup: &crate::setup::Setup) -> (String, String) {
    let pick = |chosen: &Option<String>, names: &[String]| match chosen {
        Some(c) => names.iter().find(|n| n.eq_ignore_ascii_case(c)).cloned().unwrap_or_else(|| c.clone()),
        None => names.first().cloned().unwrap_or_default(),
    };
    (pick(&setup.material_name, &lib.materials), pick(&setup.machine_name, &lib.machines))
}

/// Gives `tool` the cutting data of the job's material, its pass depth and stepover with its feeds
/// and speed, when it came from the Tool Library for another material: a toolpath made for MDF,
/// cut in a job in hardwood, takes the hardwood data. A tool whose data is already the job
/// material's keeps its own (an edit made in the toolpath's form stays). Returns how the data fits;
/// a tool with none for the material is left as it is and reported [`CuttingFit::Missing`].
pub fn feeds_for_job(tool: &mut Tool, lib: &Library, setup: &crate::setup::Setup) -> CuttingFit {
    let (material, name) = job_context(lib, setup);
    let material = if setup.material_name.is_some() { setup.cut_material() } else { CutMaterial::named(&material) };
    let machine = MachineKey { id: setup.machine_key().id, name: &name };
    feeds_from(tool, &material, machine, |k| lib.find(k, machine))
}

/// [`feeds_for_job`]'s rule with the tool looked up by `find` (a library's tools or the
/// design's copy of them, [`ToolSnapshot::feeds_for_job`]).
fn feeds_from<'a>(tool: &mut Tool, material: &CutMaterial, machine: MachineKey<'_>, find: impl Fn(&str) -> Option<&'a LibTool>) -> CuttingFit {
    let Some(made_for) = tool.material.clone() else { return CuttingFit::Own };
    if material.is_unnamed() {
        return CuttingFit::Own;
    }
    // By the design tool's id when the toolpath has it: a renamed tool is still its tool, and
    // another tool given the old name is not. Older toolpaths go by the name, else the number.
    let found = match &tool.tool_id {
        Some(id) => find(id).filter(|lt| lt.id == *id),
        None => tool.library_name.clone().or_else(|| tool.number.map(|n| format!("T{n}"))).and_then(|k| find(&k)),
    };
    let Some(lt) = found else {
        // The tool is gone: the toolpath's own copy is all there is, for the material it names.
        return if made_for.trim().is_empty() || material.is_named(&made_for) {
            CuttingFit::Own
        } else if material.like.iter().any(|n| same_name(n, &made_for)) {
            CuttingFit::Like(made_for)
        } else {
            CuttingFit::Missing
        };
    };
    let (c, fit) = lt.cutting_for(material, machine);
    // The tool's feeds are already for the material when it was fed for that id, or, without ids,
    // for that name.
    let made_id = tool.material_id.as_deref();
    let (same_material, now, now_id) = match &fit {
        CuttingFit::Missing => return fit,
        CuttingFit::Own => {
            (ids_match(material.id(), made_id) || (ids_allow(material.id(), made_id) && material.is_named(&made_for)), material.name(), material.id())
        }
        CuttingFit::Like(like) => (
            ids_match(c.material_id.as_deref(), made_id) || (ids_allow(c.material_id.as_deref(), made_id) && same_name(like, &made_for)),
            like.as_str(),
            c.material_id.as_deref(),
        ),
    };
    // Fed for this machine too: a tool fed for another takes this one's data. One that says no
    // machine (an older toolpath, or a job with none) is any machine's, as before.
    let same_machine = match (&tool.machine, &tool.machine_id) {
        (None, None) => true,
        (name, id) => machine.matches(id.as_deref(), name.as_deref().unwrap_or_default()),
    };
    let already = same_material && same_machine;
    if !already {
        tool.feed = c.feed;
        tool.plunge_feed = c.plunge_feed;
        tool.rpm = c.rpm;
        tool.pass_depth = c.pass_depth;
        tool.stepover = c.stepover;
        if tool.kind == ToolKind::Laser {
            tool.power_pct = c.power_pct;
            tool.passes = c.passes;
            tool.air_assist = c.air_assist;
        }
        tool.material = Some(now.to_string());
        tool.material_id = now_id.map(str::to_string);
        tool.machine = Some(machine.name.to_string()).filter(|n| !n.trim().is_empty());
        tool.machine_id = machine.id_owned();
    }
    fit
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]

    use super::*;
    use crate::setup::{JobUnits, Setup};

    /// The starter set holds at least one tool of every kind, so a new user can start any toolpath
    /// from it, and both of the most common end mills. A row by the machine's id and an older row
    /// by its name alone are on one machine: the two sharing a number is a clash.
    #[test]
    fn a_number_clash_is_seen_between_an_id_row_and_a_name_row() {
        let tool = |name: &str, n: Number| LibTool { id: name.to_lowercase(), name: name.into(), numbers: vec![n], ..LibTool::default() };
        let by_name = tool("Old", Number { machine: "Router".into(), number: 1, ..Number::default() });
        let by_id = tool("New", Number { machine: "router".into(), number: 1, machine_id: Some("m1".into()) });
        let c = number_clash([&by_name, &by_id].into_iter());
        assert!(c.is_some_and(|c| c.first == "Old" && c.second == "New"));
        // Two machines' ids keep apart, even under one name.
        let other = tool("Other", Number { machine: "Router".into(), number: 1, machine_id: Some("m2".into()) });
        assert!(number_clash([&by_id, &other].into_iter()).is_none());
    }

    #[test]
    fn the_starter_set_has_a_tool_of_every_kind() {
        let every = [
            ToolKind::EndMill,
            ToolKind::BallNose,
            ToolKind::BullNose,
            ToolKind::TaperedBallNose,
            ToolKind::VBit,
            ToolKind::Drill,
            ToolKind::ThreadMill,
            ToolKind::Laser,
            ToolKind::Keyhole,
            ToolKind::DragKnife,
        ];
        // A match with no catch-all: a new kind stops this compiling until it is listed in
        // `every`, and then fails the test until the starter set has a tool of it.
        for kind in every {
            match kind {
                ToolKind::EndMill
                | ToolKind::BallNose
                | ToolKind::BullNose
                | ToolKind::TaperedBallNose
                | ToolKind::VBit
                | ToolKind::Drill
                | ToolKind::ThreadMill
                | ToolKind::Laser
                | ToolKind::Keyhole
                | ToolKind::DragKnife => {}
            }
        }
        let lib = starter();
        for kind in every {
            assert!(lib.tools().any(|(_, t)| t.geometry.kind == kind), "the starter set has no {kind:?}");
        }
        for (name, diameter) in [("1/8 in end mill", 3.175), ("1/4 in end mill", 6.35)] {
            let t = lib.find(name, ROUTER).unwrap_or_else(|| panic!("no {name}"));
            assert_eq!((t.geometry.kind, t.geometry.diameter), (ToolKind::EndMill, diameter), "{name}");
        }
        // The thread mill is fed at under a third of the 1/8 in end mill's feed in every material it
        // has data for.
        let thread = lib.find("4 mm thread mill", ROUTER).unwrap();
        let eighth = lib.find("1/8 in end mill", ROUTER).unwrap();
        assert_eq!(thread.cutting.len(), 5);
        for c in &thread.cutting {
            let m = &c.material;
            assert!(c.feed < eighth.cutting_for(&CutMaterial::named(m), ROUTER).0.feed / 3.0, "{m}");
        }
    }

    /// The later data reaches a starter library made before it, and only the tools still the
    /// starter's that lack it; a second run adds nothing.
    #[test]
    fn starter_data_is_added_only_where_it_is_missing() {
        let mut lib = first_starter();
        assert!(LATER_ROWS.iter().all(|(id, ..)| lib.tools().any(|(_, t)| t.id == *id)), "every row names a starter tool");
        let mine = Cutting { material: "Styrofoam".into(), feed: 1.0, ..Cutting::default() };
        lib.find_mut(crate::starter_ids::tool::END_MILL_1_8_IN).unwrap().cutting.push(Cutting { material: "fr4".into(), ..mine.clone() });
        lib.find_mut(crate::starter_ids::tool::END_MILL_6_MM).unwrap().geometry.diameter = 5.0;
        for c in &mut lib.find_mut(crate::starter_ids::tool::BALL_NOSE_1_4_IN).unwrap().cutting {
            c.machine = "Shop".into();
        }
        let before = lib.clone();
        assert_eq!(lib.add_starter_data(), LATER_ROWS.len() - 3);
        for ((_, was), (_, now)) in before.tools().zip(lib.tools()) {
            assert_eq!(now.cutting[..was.cutting.len()], was.cutting[..], "{}: nothing it held changed", was.name);
        }
        let tool = |id: &str| lib.tools().map(|(_, t)| t).find(|t| t.id == id).unwrap();
        assert_eq!(
            tool(crate::starter_ids::tool::END_MILL_1_8_IN).cutting.iter().filter(|c| c.material == "G10 / FR4").count(),
            0,
            "FR4 is the user's own data for it"
        );
        assert_eq!(tool(crate::starter_ids::tool::END_MILL_6_MM).cutting.len(), 5, "another bit under the same id");
        assert_eq!(tool(crate::starter_ids::tool::BALL_NOSE_1_4_IN).cutting.last().unwrap().machine, "Shop");
        lib.check().unwrap();
        assert_eq!(lib.add_starter_data(), 0);
        assert_eq!(starter().clone().add_starter_data(), 0);
    }

    /// Every starter material the charts cover has data for the plain end mills, its own or that of
    /// the one it cuts like; the two no chart names for these bits have none, and say so.
    #[test]
    fn the_starter_end_mills_cut_every_charted_material() {
        let lib = starter();
        let db = crate::starter_materials();
        let mut without = std::collections::BTreeSet::new();
        for m in &db.materials {
            let job = CutMaterial::of(&m.name, &db.for_job(&m.name).unwrap());
            for id in [crate::starter_ids::tool::END_MILL_1_8_IN, crate::starter_ids::tool::END_MILL_1_4_IN, crate::starter_ids::tool::END_MILL_6_MM]
            {
                let t = lib.tools().map(|(_, t)| t).find(|t| t.id == id).unwrap();
                if t.cutting_for(&job, ROUTER).1 == CuttingFit::Missing {
                    without.insert(m.name.as_str());
                }
            }
        }
        assert_eq!(without.into_iter().collect::<Vec<_>>(), ["ABS", "Carbon fibre"]);
    }

    #[test]
    fn starter_library_is_valid_and_round_trips() {
        let lib = starter();
        lib.check().unwrap();
        assert!(lib.tools().count() >= 10);
        let again = Library::parse(&lib.to_text()).unwrap();
        assert_eq!(again, lib);
        assert_eq!(Library::parse("").unwrap(), Library::default());
        assert!(Library::parse(r#"{"version": 99}"#).is_err());
    }

    /// The one naming rule for a new tool, on the design's tools: the first free name, then
    /// `base 2`, `base 3`, ... in any case — the name the Edit Tool form shows before the tool
    /// exists, and the one the engine mints when a call gives no name.
    #[test]
    fn fresh_names_walk_past_the_designs_tools() {
        let snap = ToolSnapshot {
            library: None,
            tools: vec![LibTool { name: "New tool".into(), ..LibTool::default() }, LibTool { name: "new tool 2".into(), ..LibTool::default() }],
        };
        assert_eq!(snap.fresh_name("New tool"), "New tool 3", "any case, past both taken names");
        assert_eq!(snap.fresh_name("V bit"), "V bit", "a name the design does not hold");
    }

    #[test]
    fn tools_are_found_by_id_name_or_number() {
        let lib = starter();
        let t = lib.find("1/4 in end mill", ROUTER).unwrap();
        assert_eq!(lib.find(&t.id, "x").unwrap().name, t.name);
        let n = t.number_on(ROUTER).unwrap();
        assert_eq!(lib.find(&format!("T{n}"), ROUTER).unwrap().id, t.id);
        assert!(lib.find("T999", ROUTER).is_none());
        // Cutting data follows the material, falling back to the first.
        let hard = t.tool_for(&CutMaterial::named("Hardwood"), ROUTER);
        let soft = t.tool_for(&CutMaterial::named("softwood"), "Other machine");
        assert!(hard.feed < soft.feed, "{} {}", hard.feed, soft.feed);
        assert_eq!(hard.number, Some(n));
        assert_eq!(hard.name(), "1/4 in end mill");
        // Chip load: feed / (rpm x flutes).
        let cl = hard.chip_load().unwrap();
        assert!((cl - hard.feed / (hard.rpm * 2.0)).abs() < 1e-12);
    }

    /// `merge_tools` replaces a tool with the same id where it stands, in its group, and adds the
    /// others to the home group, made first when the library has none; nothing else changes.
    #[test]
    fn merged_tools_replace_by_id_and_new_ones_go_home() {
        let mut lib = starter();
        let (group, first) = lib.tools().next().map(|(g, t)| (g.name.clone(), t.clone())).unwrap();
        let count = lib.tools().count();
        let edited = LibTool { notes: "resharpened".into(), ..first.clone() };
        let new = LibTool { id: "mine".into(), name: "Mine".into(), ..LibTool::default() };
        lib.merge_tools(&[edited, new.clone()], "My tools");
        assert_eq!(lib.tools().count(), count + 1);
        let (g, t) = lib.tools().find(|(_, t)| t.id == first.id).unwrap();
        assert_eq!((g.name.as_str(), t.notes.as_str()), (group.as_str(), "resharpened"));
        assert_eq!(lib.groups[0].name, "My tools");
        assert_eq!(lib.groups[0].tools, vec![new.clone()]);
        // A second merge into the home group adds to it rather than making another.
        let again = LibTool { id: "mine-2".into(), name: "Mine 2".into(), ..LibTool::default() };
        lib.merge_tools(&[again], "My tools");
        assert_eq!(lib.groups.iter().filter(|g| g.name == "My tools").count(), 1);
        assert_eq!(lib.groups[0].tools.len(), 2);
        assert_eq!(lib.materials, starter().materials);
        lib.check().unwrap();
    }

    /// A number two tools share on one machine is found, machines matched in any case; the same
    /// number on two machines, or one tool's several numbers, is no clash.
    #[test]
    fn number_clashes_are_found_per_machine() {
        let tool = |name: &str, numbers: &[(&str, u32)]| LibTool {
            id: name.to_lowercase(),
            name: name.into(),
            numbers: numbers.iter().map(|(m, n)| Number { machine: (*m).into(), number: *n, ..Number::default() }).collect(),
            ..LibTool::default()
        };
        let a = tool("A", &[("Router", 1), ("Laser", 2)]);
        let b = tool("B", &[("Laser", 1), ("Router", 2)]);
        assert_eq!(number_clash([&a, &b].into_iter()), None);
        let c = tool("C", &[("router", 1)]);
        assert_eq!(
            number_clash([&a, &b, &c].into_iter()),
            Some(NumberClash { number: 1, machine: "Router".into(), first: "A".into(), second: "C".into() })
        );
        assert!(number_clash(starter().tools().map(|(_, t)| t)).is_none(), "the starter set numbers each tool once");
    }

    /// The design's tools pass checks the way the library's do: one implementation.
    #[test]
    fn a_snapshot_checks_like_a_library() {
        let lib = starter();
        let snap = ToolSnapshot { library: None, tools: lib.tools().map(|(_, t)| t.clone()).collect() };
        snap.check().unwrap();
        let mut twice = snap.clone();
        twice.tools.push(snap.tools[0].clone());
        assert!(twice.check().unwrap_err().0.contains("share the id"));
        let nameless = LibTool { name: " ".into(), ..LibTool::default() };
        assert_eq!(check_tool(&nameless).unwrap_err().0, "every tool needs a name");
        let flat = LibTool { name: "Flat".into(), geometry: Geometry { diameter: 0.0, ..Geometry::default() }, ..LibTool::default() };
        assert_eq!(check_tool(&flat).unwrap_err().0, "Flat: the diameter must be above 0");
    }

    #[test]
    fn a_tool_shows_its_own_units() {
        let lib = starter();
        let quarter = lib.tools().find(|(_, t)| t.name == "1/4 in end mill").map(|(_, t)| t.clone()).unwrap();
        assert_eq!(quarter.units(), JobUnits::In);
        let six = lib.tools().find(|(_, t)| t.name == "6 mm end mill").map(|(_, t)| t.clone()).unwrap();
        assert_eq!(six.units(), JobUnits::Mm);
        let set = LibTool { units: Some(JobUnits::Mm), ..quarter };
        assert_eq!(set.units(), JobUnits::Mm);
    }

    #[test]
    fn the_starter_set_has_its_own_speeds_per_tool_and_material() {
        let lib = starter();
        let row = |tool: &str, material: &str| lib.find(tool, ROUTER).unwrap().cutting_for(&CutMaterial::named(material), ROUTER).0;
        // Drills run at a spindle's lowest speed, not a router's 18,000 rpm.
        assert_eq!(row("3 mm drill", "Hardwood").rpm, 8000.0);
        assert_eq!(row("6 mm drill", "MDF").plunge_feed, 1220.0);
        // A keyhole bit is for wood alone, and has no metal or plastic rows.
        for (_, t) in lib.tools().filter(|(_, t)| !matches!(t.geometry.kind, ToolKind::Laser | ToolKind::Keyhole | ToolKind::DragKnife)) {
            let soft = row(&t.name, "Softwood");
            let al = row(&t.name, "Aluminium");
            assert!(al.feed < soft.feed && al.pass_depth < soft.pass_depth, "{}: aluminium is cut gently", t.name);
            assert!(row(&t.name, "Acrylic").rpm <= soft.rpm, "{}", t.name);
        }
        // Speeds differ: the old formula ran everything at 18,000 rpm.
        let speeds: BTreeSet<u64> = lib.tools().flat_map(|(_, t)| t.cutting.iter().map(|c| c.rpm as u64)).collect();
        assert!(speeds.len() >= 4, "{speeds:?}");
    }

    #[test]
    fn an_export_for_another_material_takes_its_feeds_and_speed() {
        let lib = starter();
        let machine = lib.machines[0].clone();
        let lt = lib
            .tools()
            .map(|(_, t)| t)
            .find(|t| t.cutting.iter().any(|c| c.material == "MDF") && t.cutting.iter().any(|c| c.material == "Hardwood"))
            .unwrap();
        let made = lt.tool_for(&CutMaterial::named("MDF"), &machine);
        assert_eq!(made.material.as_deref(), Some("MDF"));
        let hard = lt.cutting_for(&CutMaterial::named("Hardwood"), &machine).0;
        let setup = |m: &str| Setup { material_name: Some(m.into()), library: Some("shop".into()), ..Setup::default() };

        // Another material: its whole cutting data; the shape stays.
        let mut t = made.clone();
        assert_eq!(feeds_for_job(&mut t, &lib, &setup("hardwood")), CuttingFit::Own);
        assert_eq!((t.feed, t.plunge_feed, t.rpm), (hard.feed, hard.plunge_feed, hard.rpm));
        assert_eq!((t.pass_depth, t.stepover, t.diameter), (hard.pass_depth, hard.stepover, made.diameter));
        assert_ne!(t.pass_depth, made.pass_depth, "the starter data steps shallower in hardwood");
        assert_eq!(t.material.as_deref(), Some("hardwood"));

        // The same material: the toolpath's own values, edits and all.
        let mut edited = made.clone();
        edited.feed = 1234.0;
        assert_eq!(feeds_for_job(&mut edited, &lib, &setup("mdf")), CuttingFit::Own);
        assert_eq!(edited.feed, 1234.0);

        // A tool not from the database, or from before tools recorded their material, is left alone.
        let mut own = made.clone();
        own.material = None;
        assert_eq!(feeds_for_job(&mut own, &lib, &setup("Hardwood")), CuttingFit::Own);
        assert_eq!(own.feed, made.feed);

        // The same rule from the design's copy of its tools (the export's, which has no library
        // file to read): the copied tool's Hardwood feeds.
        let snapshot = ToolSnapshot { library: Some("shop".into()), tools: vec![lt.clone()] };
        let machine_setup = |m: &str| Setup { machine_name: Some(machine.clone()), ..setup(m) };
        let mut t = made.clone();
        assert_eq!(snapshot.feeds_for_job(&mut t, &machine_setup("Hardwood")), CuttingFit::Own);
        assert_eq!((t.feed, t.plunge_feed, t.rpm), (hard.feed, hard.plunge_feed, hard.rpm));
        let mut same = made.clone();
        assert_eq!(snapshot.feeds_for_job(&mut same, &machine_setup("MDF")), CuttingFit::Own);
        assert_eq!(same, made);
    }

    /// The lookup never lands on an unrelated material: the material's own data under any of its
    /// names, then the one it cuts like, then data that names none, then missing.
    #[test]
    fn cutting_data_is_never_an_unrelated_materials() {
        let entry = |material: &str, feed: f64| Cutting { material: material.into(), machine: "M".into(), feed, ..Cutting::default() };
        let tool = |cutting: Vec<Cutting>| LibTool { id: "t".into(), name: "Bit".into(), cutting, ..LibTool::default() };
        let setup = |name: &str| Setup {
            material_name: Some(name.into()),
            machine_name: Some("M".into()),
            material: crate::starter_materials().for_job(name),
            ..Setup::default()
        };
        let feed_of = |t: &LibTool, m: &str| {
            let (c, fit) = t.cutting_for(&setup(m).cut_material(), "M");
            (c.feed, fit)
        };
        let like = CuttingFit::Like("Hardwood".into());

        let t = tool(vec![entry("Softwood", 3000.0), entry("Hardwood", 2000.0), entry("Cast acrylic", 1500.0)]);
        assert_eq!(feed_of(&t, "Plexiglass"), (1500.0, CuttingFit::Own), "another of its names");
        assert_eq!(feed_of(&t, "Baltic birch plywood"), (2000.0, like.clone()));
        assert_eq!(feed_of(&t, "Unobtainium").1, CuttingFit::Missing);
        assert_eq!(feed_of(&t, "").0, 3000.0, "a job that names no material takes the first");
        assert_eq!(tool(Vec::new()).cutting_for(&CutMaterial::named("MDF"), "M").1, CuttingFit::Missing);
        assert_eq!(feed_of(&tool(vec![entry("", 900.0)]), "Unobtainium"), (900.0, CuttingFit::Own), "data that names no material");

        // A toolpath's tool says whose data it carries, and the export reads the same fits.
        let snap = ToolSnapshot { library: None, tools: vec![t.clone()] };
        let mut made = t.tool_for(&setup("Unobtainium").cut_material(), "M");
        assert_eq!(made.material.as_deref(), Some("Softwood"));
        let before = made.clone();
        assert_eq!(snap.feeds_for_job(&mut made, &setup("Unobtainium")), CuttingFit::Missing);
        assert_eq!(made, before, "a refused tool is left as it is");
        assert_eq!(snap.feeds_for_job(&mut made, &setup("Baltic birch plywood")), like);
        assert_eq!((made.feed, made.material.as_deref()), (2000.0, Some("Hardwood")));
        // Files from before recorded the job's material beside the first entry's feeds.
        let mut old = Tool { material: Some("Unobtainium".into()), ..before.clone() };
        assert_eq!(snap.feeds_for_job(&mut old, &setup("Unobtainium")), CuttingFit::Missing);

        // The tool gone from the design: its copy is only good for the material it names.
        let gone = ToolSnapshot::default();
        assert_eq!(gone.feeds_for_job(&mut made, &setup("Hardwood")), CuttingFit::Own);
        assert_eq!(gone.feeds_for_job(&mut made, &setup("Baltic birch plywood")), like);
        assert_eq!(gone.feeds_for_job(&mut made, &setup("Aluminium")), CuttingFit::Missing);
    }

    /// The design's copy of its tools round-trips through the document data, and finds a tool the
    /// way the library does.
    #[test]
    fn a_design_keeps_the_tools_its_toolpaths_use() {
        let lib = starter();
        let lt = lib.find("1/4 in end mill", ROUTER).unwrap().clone();
        let snap = ToolSnapshot { library: Some("shop".into()), tools: vec![lt.clone()] };
        // Found by id, by name in any case, or by its number on the machine.
        assert_eq!(snap.find(&lt.id, ROUTER).unwrap(), &lt);
        assert_eq!(snap.find("1/4 IN END MILL", ROUTER).unwrap().id, lt.id);
        assert_eq!(snap.find(&format!("T{}", lt.number_on(ROUTER).unwrap()), ROUTER).unwrap().id, lt.id);
        assert!(snap.find("T999", ROUTER).is_none());
        // Through the document, and back.
        let text = serde_json::to_string(&snap).unwrap();
        assert_eq!(serde_json::from_str::<ToolSnapshot>(&text).unwrap(), snap);
        // A design with no routing tools reads an empty snapshot (additive fields default).
        assert_eq!(serde_json::from_str::<ToolSnapshot>("{}").unwrap(), ToolSnapshot::default());
    }

    #[test]
    fn a_laser_entry_reads() {
        let text = r#"{
            "version": 1,
            "materials": ["MDF"],
            "machines": ["My router"],
            "groups": [{
                "name": "Lasers",
                "tools": [{
                    "id": "diode",
                    "name": "diode laser",
                    "geometry": { "kind": "laser", "diameter": 0.1, "flutes": 1 },
                    "cutting": [{ "material": "MDF", "machine": "My router", "feed": 240.0, "power_pct": 100.0, "passes": 3 }]
                }]
            }]
        }"#;
        let lib = Library::parse(text).unwrap();
        lib.check().unwrap();
        let t = lib.find("diode", "My router").unwrap();
        assert_eq!(t.geometry.kind, ToolKind::Laser);
        let tool = t.tool_for(&CutMaterial::named("MDF"), "My router");
        assert!(tool.is_laser());
        assert_eq!((tool.feed, tool.power_pct, tool.passes), (240.0, 100.0, 3));
    }

    /// `find_mut` reaches a tool by id; the starter tools' ids are the fixed GUIDs.
    #[test]
    fn find_mut_reaches_a_tool_by_id() {
        let mut lib = starter();
        assert_eq!(lib.find_mut(crate::starter_ids::tool::END_MILL_6_MM).unwrap().name, "6 mm end mill");
        assert_eq!(lib.find_mut(crate::starter_ids::tool::XTOOL_D1_PRO_10_W_LASER).unwrap().name, "xTool D1 Pro 10 W laser");
        assert!(lib.find_mut("6-mm-end-mill").is_none(), "no id is made from a name");
    }

    /// `check` refuses what a machine cannot run.
    #[test]
    fn check_refuses_what_it_cannot_cut() {
        let tool = |g: Geometry| LibTool { id: "t".into(), name: "T".into(), geometry: g, ..LibTool::default() };
        let cut = |feed: f64| Cutting { feed, ..Cutting::default() };
        let lib = |tools: Vec<LibTool>| Library { groups: vec![Group { name: "G".into(), tools }], ..Library::default() };

        assert!(lib(vec![tool(Geometry::default())]).check().is_ok());
        assert_eq!(lib(vec![LibTool { name: "  ".into(), ..tool(Geometry::default()) }]).check().unwrap_err().0, "every tool needs a name");
        assert_eq!(lib(vec![tool(Geometry::default()), tool(Geometry::default())]).check().unwrap_err().0, "two tools share the id 't'");
        assert_eq!(lib(vec![tool(Geometry { diameter: 0.0, ..Geometry::default() })]).check().unwrap_err().0, "T: the diameter must be above 0");
        assert_eq!(lib(vec![tool(Geometry { flutes: 0, ..Geometry::default() })]).check().unwrap_err().0, "T: it needs at least one flute");
        assert_eq!(
            lib(vec![LibTool { cutting: vec![cut(0.0)], ..tool(Geometry::default()) }]).check().unwrap_err().0,
            "T (, ): feeds, speed and pass depth must be above 0"
        );
        // A laser: no flute count, but a speed and a power.
        let laser = tool(Geometry { kind: ToolKind::Laser, diameter: 0.1, flutes: 0, ..Geometry::default() });
        let powered = |feed: f64, power: f64| Cutting { feed, power_pct: power, ..Cutting::default() };
        assert!(lib(vec![LibTool { cutting: vec![powered(240.0, 80.0)], ..laser.clone() }]).check().is_ok());
        assert_eq!(
            lib(vec![LibTool { cutting: vec![cut(240.0)], ..laser.clone() }]).check().unwrap_err().0,
            "T (, ): a laser needs a speed above 0 and a power above 0 and at most 100%"
        );
        assert_eq!(
            lib(vec![LibTool { cutting: vec![powered(0.0, 80.0)], ..laser }]).check().unwrap_err().0,
            "T (, ): a laser needs a speed above 0 and a power above 0 and at most 100%"
        );
    }
}
