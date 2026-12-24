//! Edit Tool (`routing.tool.edit`, redesigned) and the New Library name form
//! (`routing.library.new`). Edit Tool is a grouped form in the [`crate::dialogs_routing_setup`]
//! style: the live 2-D profile of the tool on top, then its fields in three blocks — Tool, Geometry
//! and Cutting data, the last labelled with the material and machine its numbers apply to — and OK
//! sends the fields the engine takes. The same form opens in create mode from the Tool Library
//! panel's New Tool: the fields start from the engine's own defaults and OK runs
//! `routing.tool.add`. The New Library form names the library New makes (Open is the panel's file
//! picker, [`crate::routing_tools_panel`]).
//!
//! Nothing is computed here: the rows are the tool's own values, read through the design, and OK
//! runs the engine's command, which refuses a shape it cannot cut and keeps the form open with its
//! reason.

use serde_json::{Map, Value, json};
use solidcraft_engine::doc::routing::RoutingJob;
use solidcraft_engine::feature_routing::{
    CutMaterial, Cutting, CuttingFit, Geometry, JobUnits, LibTool, MAX_STEPOVER, MIN_STEPOVER, MachineKey, ToolKind, ToolSnapshot,
};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Content, Field, Numeric};

/// The tool number ceiling the engine keeps (1 to 9999).
const MAX_NUMBER: u32 = 9999;

/// One material's cutting data as the form holds it: the rates in the tool's units a minute, the
/// pass depth in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Numbers {
    feed: f64,
    plunge_feed: f64,
    rpm: f64,
    pass_depth: f64,
    stepover: f64,
    power_pct: f64,
    passes: u32,
    air_assist: bool,
}

impl Numbers {
    /// `c` as the fields can show it: a value an earlier version saved out of a field's range opens
    /// at the limit. A power never set stays 0, which the engine refuses: the form never guesses one.
    fn of(c: &Cutting, units: JobUnits) -> Self {
        Self {
            feed: c.feed / units.mm(),
            plunge_feed: c.plunge_feed / units.mm(),
            rpm: c.rpm,
            pass_depth: c.pass_depth,
            stepover: c.stepover.clamp(MIN_STEPOVER, MAX_STEPOVER),
            power_pct: c.power_pct,
            passes: c.passes.max(1),
            air_assist: c.air_assist,
        }
    }

    /// Add the ones a tool of `kind` cuts with to a call.
    fn send(&self, p: &mut Map<String, Value>, kind: ToolKind, units: JobUnits) {
        p.insert("feed".into(), json!(self.feed * units.mm()));
        if kind == ToolKind::Laser {
            p.insert("power_pct".into(), json!(self.power_pct));
            p.insert("passes".into(), json!(self.passes));
            p.insert("air_assist".into(), json!(self.air_assist));
        } else if kind == ToolKind::DragKnife {
            // The spindle is off and the blade goes in once: no speed, pass depth or stepover.
            p.insert("plunge_feed".into(), json!(self.plunge_feed * units.mm()));
        } else {
            p.insert("plunge_feed".into(), json!(self.plunge_feed * units.mm()));
            p.insert("rpm".into(), json!(self.rpm));
            p.insert("pass_depth".into(), json!(self.pass_depth));
            p.insert("stepover".into(), json!(self.stepover));
        }
    }
}

/// The Edit Tool form: one design tool's geometry and the cutting data for the job's material and
/// machine, or — in create mode — the engine's defaults for a new one. The rows are the ones its kind
/// has; the engine refuses a shape it cannot cut and the form stays open. Lengths are held in mm and shown
/// in the tool's own units (an inch tool in inches, fractions typed in); the feeds are held in the
/// tool's units a minute, as shown, and sent in mm a minute.
#[derive(Clone, Debug)]
pub struct EditTool {
    /// The tool being edited; OK names it. Empty in create mode.
    pub id: String,
    pub name: String,
    /// Read-only here: the engine keeps a tool's kind, and changing it is out of scope.
    pub kind: ToolKind,
    pub diameter: f64,
    pub angle_deg: f64,
    pub tip_diameter: f64,
    pub flutes: u32,
    pub flute_length: f64,
    pub corner_radius: f64,
    pub tip_radius: f64,
    /// A keyhole bit's neck, mm.
    pub neck_diameter: f64,
    /// A drag knife's blade offset, mm.
    pub blade_offset: f64,
    /// The tool's number on the job's machine.
    pub number: u32,
    pub notes: String,
    /// The units the tool's sizes and feeds are shown and typed in: its own (`LibTool::units`).
    pub units: JobUnits,
    /// The places a length shows, the app's preference.
    pub decimals: u8,
    /// The feed, in the tool's units a minute.
    pub feed: f64,
    /// The plunge feed, in the tool's units a minute.
    pub plunge_feed: f64,
    pub rpm: f64,
    pub pass_depth: f64,
    pub stepover: f64,
    /// A laser's power, % of full, its passes round each shape, and its air assist.
    pub power_pct: f64,
    pub passes: u32,
    pub air_assist: bool,
    /// The material the cutting data is for; the form opens on the job's. Empty when it names none.
    pub material: String,
    /// The job's material: [`rows`] offers "no material" only when it names none.
    pub job_material: String,
    pub machine: String,
    /// The job machine's hidden id, when it was picked from the machine library.
    pub machine_id: Option<String>,
    /// The tool as the form opened on it, for the data of another material; `None` in create mode.
    pub tool: Option<LibTool>,
    /// What the fields held when the material shown was loaded.
    pub loaded: Option<Numbers>,
    /// The numbers changed for other materials since the form opened: OK writes them too.
    pub others: Vec<(String, Numbers)>,
    /// Manage Materials was pressed: [`crate::routing_material_pick::tick`] opens the panel.
    pub(crate) manage: bool,
    /// Create mode: OK runs `routing.tool.add` and the form starts from the engine's defaults.
    pub creating: bool,
    /// The cutting-data block's heading, built when the form opens: the material and machine the
    /// numbers apply to.
    pub cutting_label: String,
    /// The cutting numbers the form opened with, when they are not the job material's own: OK
    /// leaves them out until one changes, so saving another field never makes them the material's.
    pub borrowed: Option<Numbers>,
}

/// Whether a tool of `kind` has the shape `key`: a field that does not apply is not shown, and what
/// it held is neither sent nor changed.
fn has_shape(kind: ToolKind, key: &str) -> bool {
    match key {
        "angle_deg" => matches!(kind, ToolKind::VBit | ToolKind::TaperedBallNose),
        "tip_diameter" => kind == ToolKind::VBit,
        "tip_radius" => kind == ToolKind::TaperedBallNose,
        "corner_radius" => kind == ToolKind::BullNose,
        "neck_diameter" => kind == ToolKind::Keyhole,
        "blade_offset" => kind == ToolKind::DragKnife,
        "flutes" | "flute_length" => !matches!(kind, ToolKind::Laser | ToolKind::DragKnife),
        _ => true,
    }
}

impl EditTool {
    /// Show and type a new tool in `units`: the lengths are held in mm, and the feeds, held in the
    /// tool's units a minute, stay the same speed.
    fn show_in(&mut self, units: JobUnits) {
        let scale = self.units.mm() / units.mm();
        self.feed *= scale;
        self.plunge_feed *= scale;
        self.units = units;
    }

    /// The form on a design tool: its geometry, its notes, and the cutting data for the job's
    /// material and machine (the tool's own entry for them, fed through its fallbacks). A tool with
    /// no number on the job's machine opens on the next free one.
    /// The job's machine as cutting data and numbers are looked up for it.
    fn machine_key(&self) -> MachineKey<'_> {
        MachineKey { id: self.machine_id.as_deref(), name: &self.machine }
    }

    fn from_tool(tool: &LibTool, tools: &ToolSnapshot, material: &CutMaterial, machine: MachineKey<'_>, decimals: u8) -> Self {
        let units = tool.units();
        let n = Numbers::of(&Cutting::default(), units);
        // The length fields hold millimetres and show the tool's own units (`BoundedLength`
        // converts for display, and `params` sends the millimetres on); the feeds are rates, so
        // they are held in the tool's own units and shown as typed. The figure's spec takes the
        // tool's units too — `rows` brings the lengths through the scale for it.
        let mut form = Self {
            id: tool.id.clone(),
            name: tool.name.clone(),
            kind: tool.geometry.kind,
            diameter: tool.geometry.diameter,
            angle_deg: tool.geometry.angle_deg,
            tip_diameter: tool.geometry.tip_diameter,
            flutes: tool.geometry.flutes,
            flute_length: tool.geometry.flute_length,
            corner_radius: tool.geometry.corner_radius,
            tip_radius: tool.geometry.tip_radius,
            neck_diameter: tool.geometry.neck_diameter,
            blade_offset: tool.geometry.blade_offset,
            number: tool.number_on(machine).unwrap_or_else(|| next_free_number(tools, machine)),
            notes: tool.notes.clone(),
            units,
            decimals,
            feed: n.feed,
            plunge_feed: n.plunge_feed,
            rpm: n.rpm,
            pass_depth: n.pass_depth,
            stepover: n.stepover,
            power_pct: n.power_pct,
            passes: n.passes,
            air_assist: n.air_assist,
            material: String::new(),
            job_material: material.name().to_string(),
            machine: machine.name.to_string(),
            machine_id: machine.id_owned(),
            tool: Some(tool.clone()),
            loaded: None,
            others: Vec::new(),
            manage: false,
            creating: false,
            cutting_label: String::new(),
            borrowed: None,
        };
        form.show_material(material);
        form
    }

    fn cutting_numbers(&self) -> Numbers {
        Numbers {
            feed: self.feed,
            plunge_feed: self.plunge_feed,
            rpm: self.rpm,
            pass_depth: self.pass_depth,
            stepover: self.stepover,
            power_pct: self.power_pct,
            passes: self.passes,
            air_assist: self.air_assist,
        }
    }

    /// Show the cutting data for `material`: the tool's, or what was typed for it before. Numbers
    /// changed for the material shown until now are kept for OK. A new tool has no data yet: the
    /// numbers typed are then given to `material` instead.
    fn show_material(&mut self, material: &CutMaterial) {
        let Some(tool) = &self.tool else {
            self.material = material.name().to_string();
            self.cutting_label = cutting_heading(&self.material, &self.machine);
            return;
        };
        let (cutting, fit) = tool.cutting_for(material, self.machine_key());
        let held = Numbers::of(&cutting, self.units);
        self.cutting_label = match &fit {
            CuttingFit::Own => cutting_heading(material.name(), &self.machine),
            CuttingFit::Like(like) => tr!("routing_tool.section_cutting_like", material = material.name(), like = like),
            CuttingFit::Missing if cutting.material.is_empty() => tr!("routing_tool.section_cutting_none", material = material.name()),
            CuttingFit::Missing => tr!("routing_tool.section_cutting_other", material = material.name(), other = &cutting.material),
        };
        let now = self.cutting_numbers();
        if self.loaded.is_some_and(|loaded| loaded != now) {
            self.others.push((std::mem::take(&mut self.material), now));
        }
        self.material = material.name().to_string();
        let typed = self.others.iter().position(|(name, _)| material.is_named(name)).map(|at| self.others.remove(at).1);
        let n = typed.unwrap_or(held);
        (self.feed, self.plunge_feed, self.rpm, self.pass_depth) = (n.feed, n.plunge_feed, n.rpm, n.pass_depth);
        (self.stepover, self.power_pct, self.passes, self.air_assist) = (n.stepover, n.power_pct, n.passes, n.air_assist);
        self.loaded = Some(held);
        self.borrowed = (fit != CuttingFit::Own).then_some(held);
    }

    /// The parameters OK sends: the tool and every field the form shows. A tool's units are left
    /// out — the engine keeps them — so the write is exactly the geometry and cutting data the form
    /// says; a new one's are named.
    /// In create mode there is no tool yet: the kind is named instead, and the engine gives the new
    /// tool its id, its number's place and the design's own defaults for anything left out.
    pub fn params(&self) -> Result<Value, String> {
        let mut p = Map::new();
        if self.creating {
            p.insert("kind".into(), json!(crate::routing_tools_panel::kind_id(self.kind)));
            p.insert("units".into(), json!(unit_name(self.units)));
        } else {
            p.insert("tool".into(), json!(self.id));
        }
        p.insert("name".into(), json!(self.name.trim()));
        p.insert("notes".into(), json!(self.notes));
        // The lengths are the design's millimetres, as the fields hold them; the feeds are rates in
        // the tool's own units and go back through the scale.
        p.insert("diameter".into(), json!(self.diameter));
        for (key, value) in [
            ("angle_deg", json!(self.angle_deg)),
            ("tip_diameter", json!(self.tip_diameter)),
            ("flutes", json!(self.flutes)),
            ("flute_length", json!(self.flute_length)),
            ("corner_radius", json!(self.corner_radius)),
            ("tip_radius", json!(self.tip_radius)),
            ("neck_diameter", json!(self.neck_diameter)),
            ("blade_offset", json!(self.blade_offset)),
        ] {
            if has_shape(self.kind, key) {
                p.insert(key.into(), value);
            }
        }
        p.insert("number".into(), json!(self.number));
        if self.borrowed != Some(self.cutting_numbers()) {
            if !self.material.is_empty() {
                p.insert("material".into(), json!(self.material));
            }
            self.cutting_numbers().send(&mut p, self.kind, self.units);
        }
        for (key, value) in &p {
            if value.as_f64().is_some_and(|v| !v.is_finite()) {
                return Err(tr!("routing.setup.not_a_number", field = solidcraft_ui_text::tr_by_id(key_label(key))));
            }
        }
        Ok(Value::Object(p))
    }
}

/// The lowest number on `machine` no design tool holds, past the highest; 1 when none is free.
fn next_free_number(tools: &ToolSnapshot, machine: MachineKey<'_>) -> u32 {
    let taken: Vec<u32> = tools.tools.iter().filter_map(|t| t.number_on(machine)).collect();
    let after = taken.iter().max().copied().unwrap_or(0).saturating_add(1);
    if after <= MAX_NUMBER { after } else { (1..=MAX_NUMBER).find(|n| !taken.contains(n)).unwrap_or(1) }
}

/// The cutting-data block's heading: the material and machine its numbers apply to, or the plain
/// heading when the job has set neither.
fn cutting_heading(material: &str, machine: &str) -> String {
    if material.is_empty() || machine.is_empty() {
        tr!("routing_tool.section_cutting").to_string()
    } else {
        tr!("routing_tool.section_cutting_on", material = material, machine = machine)
    }
}

/// A field key's label, for a refusal that names the field.
fn key_label(key: &str) -> &'static str {
    match key {
        "diameter" => "routing_tool.diameter",
        "angle_deg" => "routing_tool.angle",
        "tip_diameter" => "routing_tool.tip_diameter",
        "flutes" => "routing_tool.flutes",
        "flute_length" => "routing_tool.flute_length",
        "corner_radius" => "routing_tool.corner_radius",
        "tip_radius" => "routing_tool.tip_radius",
        "neck_diameter" => "routing_tool.neck_diameter",
        "blade_offset" => "routing_tool.blade_offset",
        "number" => "routing_tool.number",
        "feed" => "routing_tool.feed",
        "plunge_feed" => "routing_tool.plunge_feed",
        "rpm" => "routing_tool.rpm",
        "pass_depth" => "routing_tool.pass_depth",
        "stepover" => "routing_tool.stepover",
        "power_pct" => "routing_tool.power",
        _ => "routing_tool.name",
    }
}

/// Open Edit Tool on the design tool `id`. False when the design has no such tool.
pub fn open_edit(app: &mut SolveApp, id: &str) -> bool {
    crate::routing_material_pick::refresh(app);
    let Some(routing) = app.session.doc.routing.as_ref() else {
        return false;
    };
    let Some(tool) = routing.tools.tools.iter().find(|t| t.id == id) else {
        return false;
    };
    let form = EditTool::from_tool(tool, &routing.tools, &routing.setup.cut_material(), routing.setup.machine_key(), app.preferences.length_decimals);
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingToolEdit(form), Vec::new()));
    true
}

/// Open Edit Tool in create mode: the fields start from the engine's own defaults for a new tool —
/// [`Geometry::default`] and [`Cutting::default`], the very values `routing.tool.add` gives a tool
/// whose call leaves them out — the name from the design's own free-name rule, the number from the
/// next free one, and OK runs `routing.tool.add`. It opens
/// on `kind` when the asker needs one.
pub fn open_create(app: &mut SolveApp, kind: Option<ToolKind>) {
    crate::routing_material_pick::refresh(app);
    // A design with no Routing yet starts it with its first tool.
    let unset = RoutingJob::default();
    let routing = app.session.doc.routing.as_ref().unwrap_or(&unset);
    let material = routing.setup.material_name.clone().unwrap_or_default();
    let machine = routing.setup.machine_name.clone().unwrap_or_default();
    let units = routing.setup.job.as_ref().map_or(JobUnits::Mm, |j| j.units);
    let usual = Geometry::default();
    let geometry = Geometry { kind: kind.unwrap_or(usual.kind), ..usual };
    // A new laser starts at the power the engine gives one.
    let n = Numbers::of(&Cutting { power_pct: 100.0, ..Cutting::default() }, units);
    let form = EditTool {
        id: String::new(),
        name: routing.tools.fresh_name("New tool"),
        kind: geometry.kind,
        diameter: geometry.diameter,
        angle_deg: geometry.angle_deg,
        tip_diameter: geometry.tip_diameter,
        flutes: geometry.flutes,
        flute_length: geometry.flute_length,
        corner_radius: geometry.corner_radius,
        tip_radius: geometry.tip_radius,
        neck_diameter: geometry.neck_diameter,
        blade_offset: geometry.blade_offset,
        number: next_free_number(&routing.tools, routing.setup.machine_key()),
        notes: String::new(),
        units,
        decimals: app.preferences.length_decimals,
        feed: n.feed,
        plunge_feed: n.plunge_feed,
        rpm: n.rpm,
        pass_depth: n.pass_depth,
        stepover: n.stepover,
        power_pct: n.power_pct,
        passes: n.passes,
        air_assist: n.air_assist,
        material: material.clone(),
        job_material: material.clone(),
        machine: machine.clone(),
        machine_id: routing.setup.machine_key().id_owned(),
        tool: None,
        loaded: None,
        others: Vec::new(),
        manage: false,
        creating: true,
        cutting_label: cutting_heading(&material, &machine),
        borrowed: None,
    };
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingToolEdit(form), Vec::new()));
}

pub fn command_id(s: &EditTool) -> &'static str {
    if s.creating { "routing.tool.add" } else { "routing.tool.edit" }
}

pub fn title(s: &EditTool) -> &'static str {
    if s.creating { "cmd.routing.tool.add" } else { "cmd.routing.tool.edit" }
}

/// The form's rows: the live profile on top, then name, kind (read-only) and the number under
/// "Tool", the geometry and the notes under "Geometry", and the cutting data for the job's material
/// and machine under their own heading.
pub fn rows(app: &SolveApp, host: &mut impl ToolBody, s: &mut EditTool) {
    let prefix = "dialog:routing_tool:";
    // The live profile first: it draws from the fields below as they stand, and redraws every
    // frame, so typing a sharper angle or a longer flute is seen at once. The fields hold
    // millimetres; the figure's spec takes the tool's own units (its callouts read under the form's
    // unit label), so the lengths come through the tool's scale here — a ¼ in end mill's callout
    // reads "Ø 0.250 in", not "Ø 6.35 in".
    let mm = s.units.mm();
    host.tool_figure(&crate::tool_figure::Spec {
        kind: s.kind,
        diameter: s.diameter / mm,
        angle_deg: s.angle_deg,
        tip_diameter: s.tip_diameter / mm,
        tip_radius: s.tip_radius / mm,
        neck_diameter: s.neck_diameter / mm,
        blade_offset: s.blade_offset / mm,
        corner_radius: s.corner_radius / mm,
        flute_length: s.flute_length / mm,
        unit: unit_name(s.units),
        decimals: s.decimals,
    });
    // The targets live in a vector that outlives the fields, as the setup form's do.
    let keys = [
        "name",
        "kind",
        "diameter",
        "angle_deg",
        "tip_diameter",
        "flutes",
        "flute_length",
        "corner_radius",
        "tip_radius",
        "number",
        "notes",
        "feed",
        "plunge_feed",
        "rpm",
        "pass_depth",
        "stepover",
        "material",
        "power_pct",
        "passes",
        "air_assist",
        "manage",
        "units",
        "neck_diameter",
        "blade_offset",
    ];
    let targets: Vec<String> = keys.iter().map(|k| format!("{prefix}{k}")).collect();
    // One vector of fields, each borrowing its own row of the form: a `Vec::new` followed by the
    // pushes is the `vec_init_then_push` lint, and every row borrows a disjoint field of `s`.
    let (unit, decimals) = (unit_name(s.units), s.decimals);
    let per_minute = format!(" {unit}/min");
    // The heading is a local clone: the fields borrow `s` mutably beside it.
    let cutting_label = s.cutting_label.clone();
    // The Kind row: in create mode a picker over the engine's kinds, so New Tool is not only an
    // end mill; in edit mode the tool's own kind, shown read-only — the figure above draws from
    // `s.kind`, which the pick below updates for the next frame.
    let kinds = crate::routing_tools_panel::KINDS;
    let labels: Vec<String> = kinds.iter().map(|k| solidcraft_ui_text::tr_by_id(crate::routing_tools_panel::kind_key(*k)).to_string()).collect();
    let options: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut pick = kinds.iter().position(|k| *k == s.kind).unwrap_or(0);
    let kind_field = if s.creating {
        Field::choice(keys[1], tr!("routing_tool.kind"), &mut pick, &options)
    } else {
        let kind_label = solidcraft_ui_text::tr_by_id(crate::routing_tools_panel::kind_key(s.kind));
        Field::value(keys[1], tr!("routing_tool.kind"), kind_label)
    };
    // A new tool's units are a choice; a tool in the design keeps its own.
    let kind = s.kind;
    let unit_shown = UNITS.iter().position(|u| *u == s.units).unwrap_or(0);
    let mut unit_pick = unit_shown;
    let unit_names = UNITS.map(unit_name);
    let unit_field = if s.creating {
        Field::choice(keys[21], tr!("ui.units"), &mut unit_pick, &unit_names)
    } else {
        Field::value(keys[21], tr!("ui.units"), unit)
    };
    // The materials the cutting data can be shown for: the database's, and any other the tool has
    // data for.
    let mut held = vec![s.material.as_str(), s.job_material.as_str()];
    held.extend(s.tool.iter().flat_map(|t| t.cutting.iter().map(|c| c.material.as_str())));
    let none = s.material.is_empty() || s.job_material.is_empty();
    let choices = crate::routing_material_pick::Choices::new(&app.routing_materials, &held, none);
    let names: Vec<&str> = choices.labels.iter().map(String::as_str).collect();
    let headings: Vec<(usize, &str)> = choices.headings.iter().map(|(at, heading)| (*at, heading.as_str())).collect();
    let shown = choices.place(&s.material).unwrap_or(0);
    let mut material = shown;
    let laser = s.kind == ToolKind::Laser;
    // A keyhole bit's cutting length is its head's height.
    let flute_label = if s.kind == ToolKind::Keyhole { tr!("routing_tool.head_height") } else { tr!("routing_tool.flute_length") };
    let mut fields = vec![
        Field::content("figure_caption", Content::Caption(tr!("routing_tools_panel.live_profile"))),
        Field::content("heading_tool", Content::Heading(tr!("routing_tool.section_tool"))),
        Field::text(keys[0], tr!("routing_tool.name"), &mut s.name, "").target(&targets[0]),
        kind_field.target(&targets[1]),
        unit_field.target(&targets[21]),
        Field::numeric(keys[9], Numeric::Unsigned(tr!("routing_tool.number"), &mut s.number, 1..=MAX_NUMBER, 1.0, "")).target(&targets[9]),
        Field::content("heading_geometry", Content::Heading(tr!("routing_tool.section_geometry"))),
        Field::numeric(keys[2], Numeric::BoundedLength(tr!("routing_tool.diameter"), &mut s.diameter, unit, decimals, 0.001..=1e6, 0.5))
            .target(&targets[2]),
        Field::numeric(keys[3], Numeric::Number(tr!("routing_tool.angle"), &mut s.angle_deg, 0.1..=179.9, 1.0, "°")).target(&targets[3]),
        Field::numeric(keys[4], Numeric::BoundedLength(tr!("routing_tool.tip_diameter"), &mut s.tip_diameter, unit, decimals, 0.0..=1e6, 0.1))
            .target(&targets[4]),
        Field::numeric(keys[5], Numeric::Unsigned(tr!("routing_tool.flutes"), &mut s.flutes, 1..=64, 1.0, "")).target(&targets[5]),
        Field::numeric(keys[6], Numeric::BoundedLength(flute_label, &mut s.flute_length, unit, decimals, 0.0..=1e6, 0.5)).target(&targets[6]),
        Field::numeric(keys[7], Numeric::BoundedLength(tr!("routing_tool.corner_radius"), &mut s.corner_radius, unit, decimals, 0.0..=1e6, 0.1))
            .target(&targets[7]),
        Field::numeric(keys[8], Numeric::BoundedLength(tr!("routing_tool.tip_radius"), &mut s.tip_radius, unit, decimals, 0.0..=1e6, 0.1))
            .target(&targets[8]),
        Field::numeric(keys[22], Numeric::BoundedLength(tr!("routing_tool.neck_diameter"), &mut s.neck_diameter, unit, decimals, 0.0..=1e6, 0.1))
            .target(&targets[22]),
        Field::numeric(keys[23], Numeric::BoundedLength(tr!("routing_tool.blade_offset"), &mut s.blade_offset, unit, decimals, 0.0..=1e6, 0.05))
            .target(&targets[23]),
        Field::text(keys[10], tr!("routing_tool.notes"), &mut s.notes, "").target(&targets[10]),
        Field::content("heading_cutting", Content::Heading(cutting_label.as_str())),
        Field::content(
            keys[16],
            Content::GroupedChoice { label: tr!("routing.setup.material_name"), selected: &mut material, options: &names, headings: &headings },
        )
        .target(&targets[16]),
        Field::action(keys[20], tr!("routing_material_pick.manage"), true, &mut s.manage).target(&targets[20]),
        Field::numeric(keys[11], Numeric::Number(tr!("routing_tool.feed"), &mut s.feed, 0.001..=1e6, 10.0, &per_minute)).target(&targets[11]),
    ];
    if laser {
        fields.extend([
            Field::numeric(keys[17], Numeric::Number(tr!("routing_tool.power"), &mut s.power_pct, 0.0..=100.0, 5.0, " %")).target(&targets[17]),
            Field::numeric(keys[18], Numeric::Unsigned(tr!("routing_tool.passes"), &mut s.passes, 1..=100, 1.0, "")).target(&targets[18]),
            Field::toggle(keys[19], tr!("routing_tool.air_assist"), &mut s.air_assist).target(&targets[19]),
        ]);
    } else if s.kind == ToolKind::DragKnife {
        fields.push(
            Field::numeric(keys[12], Numeric::Number(tr!("routing_tool.plunge_feed"), &mut s.plunge_feed, 0.001..=1e6, 10.0, &per_minute))
                .target(&targets[12]),
        );
    } else {
        fields.extend([
            Field::numeric(keys[12], Numeric::Number(tr!("routing_tool.plunge_feed"), &mut s.plunge_feed, 0.001..=1e6, 10.0, &per_minute))
                .target(&targets[12]),
            Field::numeric(keys[13], Numeric::Number(tr!("routing_tool.rpm"), &mut s.rpm, 1.0..=1e7, 100.0, " rpm")).target(&targets[13]),
            Field::numeric(keys[14], Numeric::BoundedLength(tr!("routing_tool.pass_depth"), &mut s.pass_depth, unit, decimals, 0.001..=1e6, 0.5))
                .target(&targets[14]),
            Field::numeric(keys[15], Numeric::Number(tr!("routing_tool.stepover"), &mut s.stepover, MIN_STEPOVER..=MAX_STEPOVER, 0.05, " × Ø"))
                .target(&targets[15]),
        ]);
    }
    // The shapes other kinds have are not this one's.
    let hidden: Vec<&str> = SHAPES.into_iter().filter(|key| !has_shape(kind, key)).collect();
    fields.retain(|f| !hidden.contains(&f.id));
    host.show(fields);
    if unit_pick != unit_shown {
        s.show_in(UNITS[unit_pick.min(1)]);
    }
    if material != shown
        && let Some(name) = choices.names.get(material)
    {
        s.show_material(&crate::routing_material_pick::cut_material(app, name));
    }
    // The create mode's pick is the kind OK sends: the panel's list holds it, so the choice's
    // place reads back as the kind itself.
    if s.creating {
        s.kind = kinds[pick];
    }
}

const UNITS: [JobUnits; 2] = [JobUnits::Mm, JobUnits::In];

/// The sizes only some kinds have.
const SHAPES: [&str; 8] = ["angle_deg", "tip_diameter", "flutes", "flute_length", "corner_radius", "tip_radius", "neck_diameter", "blade_offset"];

/// A unit as the length field names it.
fn unit_name(units: JobUnits) -> &'static str {
    match units {
        JobUnits::Mm => "mm",
        JobUnits::In => "in",
    }
}

/// The commands OK runs: the tool with the material shown, then each other material whose numbers
/// were changed.
pub fn commands(s: &EditTool) -> Result<Vec<(String, Value)>, String> {
    let mut commands = vec![(command_id(s).to_string(), s.params()?)];
    for (material, numbers) in &s.others {
        let mut p = Map::new();
        p.insert("tool".into(), json!(s.id));
        if !material.is_empty() {
            p.insert("material".into(), json!(material));
        }
        numbers.send(&mut p, s.kind, s.units);
        commands.push((command_id(s).to_string(), Value::Object(p)));
    }
    Ok(commands)
}

/// The New Library form: the name of the library New makes, from the starter set.
#[derive(Clone, Debug, Default)]
pub struct Library {
    name: String,
}

impl Library {
    fn params(&self) -> Result<Value, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(tr!("routing_tool.lib_name_required").to_string());
        }
        let mut p = Map::new();
        p.insert("name".into(), json!(name));
        p.insert("starter".into(), json!(true));
        Ok(Value::Object(p))
    }
}

/// Open the New Library form.
pub fn open_new_library(app: &mut SolveApp) {
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingToolLibrary(Library::default()), Vec::new()));
}

pub fn command_id_lib(_: &Library) -> &'static str {
    "routing.library.new"
}

pub fn title_lib(_: &Library) -> &'static str {
    "cmd.routing.library.new"
}

/// The form's one row: the new library's name.
pub fn rows_lib(host: &mut impl ToolBody, s: &mut Library) {
    host.show([Field::text("name", tr!("routing_tool.lib_name"), &mut s.name, "").target("dialog:routing_tool_library:name")]);
}

/// The command OK runs.
pub fn commands_lib(s: &Library) -> Result<Vec<(String, Value)>, String> {
    Ok(vec![(command_id_lib(s).to_string(), s.params()?)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    fn tooled() -> Harness {
        let mut h = Harness::new();
        h.app.session.execute("routing.job_setup", &json!({"width": 100.0, "height": 50.0, "thickness": 18.0, "material_name": "MDF"})).unwrap();
        h.app.session.execute("routing.machine_setup", &json!({"machine_name": "Shop"})).unwrap();
        h.app.session.execute("routing.tool.add", &json!({"name": "Flat", "kind": "end_mill", "diameter": 6.35, "feed": 1000.0, "plunge_feed": 300.0, "rpm": 18000.0, "pass_depth": 1.5})).unwrap();
        h
    }

    fn form(h: &Harness) -> EditTool {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::RoutingToolEdit(s)) => s.clone(),
            _ => panic!("no Edit Tool form: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone())),
        }
    }

    /// A tool with no data for the job's material opens on another's numbers and says so; OK leaves
    /// them out until one changes, so a rename never makes them the material's.
    #[test]
    fn another_materials_numbers_are_not_saved_as_the_jobs() {
        let mut h = tooled();
        h.app.session.execute("routing.job_setup", &json!({"material_name": "Unobtainium"})).unwrap();
        let id = h.app.session.doc.routing.as_ref().unwrap().tools.tools[0].id.clone();
        assert!(open_edit(&mut h.app, &id));
        let mut s = form(&h);
        assert_eq!(s.cutting_label, "Cutting data — none for Unobtainium yet; these are MDF's");
        s.name = "Renamed".into();
        let p = s.params().unwrap();
        assert!(p.get("feed").is_none() && p.get("stepover").is_none(), "{p}");
        h.app.session.execute("routing.tool.edit", &p).unwrap();
        assert_eq!(tool_by_name(&mut h, "Renamed")["cutting"].as_array().unwrap().len(), 1);
        s.feed += 1.0;
        h.app.session.execute("routing.tool.edit", &s.params().unwrap()).unwrap();
        assert_eq!(tool_by_name(&mut h, "Renamed")["cutting"][1]["material"], "Unobtainium");
    }

    fn tool_by_name(h: &mut Harness, name: &str) -> Value {
        h.app.session.execute("routing.list", &json!({})).unwrap()["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"].as_str() == Some(name))
            .cloned()
            .unwrap()
    }

    /// Edit Tool opens on the tool's own values and OK writes what the form says.
    #[test]
    fn edit_tool_opens_on_the_tool_and_ok_writes_it() {
        let mut h = tooled();
        let id = h.app.session.execute("routing.list", &json!({})).unwrap()["tools"][0]["id"].as_str().unwrap().to_string();
        assert!(open_edit(&mut h.app, &id));
        h.frames(3);
        let opened = form(&h);
        assert_eq!((opened.id.as_str(), opened.name.as_str(), opened.kind, opened.diameter), (id.as_str(), "Flat", ToolKind::EndMill, 6.35));
        assert_eq!(opened.number, 1, "the tool's number on the job's machine");
        assert_eq!(opened.feed, 1000.0, "the default cutting feed for the job's material");
        assert!(!opened.creating, "edit mode");
        assert_eq!(opened.cutting_label, "Cutting data — MDF on Shop", "the block's heading names the material and machine");
        // Change the diameter and the feed, then OK.
        if let Some(Kind::RoutingToolEdit(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.diameter = 9.525;
            s.feed = 1400.0;
        }
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let tool = tool_by_name(&mut h, "Flat");
        assert_eq!(tool["diameter"].as_f64(), Some(9.525), "{tool}");
        let feed = tool["cutting"].as_array().unwrap().iter().find_map(|c| c["feed"].as_f64());
        assert_eq!(feed, Some(1400.0), "the feed the form wrote: {tool}");
    }

    /// The Stepover field stops where the toolpaths do: a tool an earlier version saved with the
    /// full diameter, or too fine a step, opens at the limit, and OK writes a value a pocket takes.
    #[test]
    fn the_stepover_stops_at_what_a_toolpath_takes() {
        let mut h = tooled();
        let id = h.app.session.execute("routing.list", &json!({})).unwrap()["tools"][0]["id"].as_str().unwrap().to_string();
        assert!(open_edit(&mut h.app, &id));
        for (held, shown) in [(0.01, MIN_STEPOVER), (1.0, MAX_STEPOVER)] {
            if let Some(Kind::RoutingToolEdit(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
                s.stepover = held;
            }
            h.frames(3);
            assert_eq!(form(&h).stepover, shown);
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let tool = tool_by_name(&mut h, "Flat");
        assert!(tool["cutting"].as_array().unwrap().iter().any(|c| c["stepover"].as_f64() == Some(MAX_STEPOVER)), "{tool}");
    }

    /// Create mode: New Tool opens the form on the engine's defaults, OK runs `routing.tool.add`,
    /// and the tool joins the design — no blank tool is left behind on Cancel.
    #[test]
    fn create_mode_starts_from_the_defaults_and_ok_adds() {
        let mut h = tooled();
        open_create(&mut h.app, None);
        h.frames(3);
        let opened = form(&h);
        assert!(opened.creating, "create mode");
        assert!(opened.id.is_empty(), "no tool yet");
        assert_eq!((opened.kind, opened.diameter, opened.flutes), (ToolKind::EndMill, 6.35, 2), "the engine's own defaults");
        assert_eq!(opened.name, "New tool", "the first free name");
        assert_eq!(opened.number, 2, "the next free number on the job's machine");
        assert_eq!(tools_len(&mut h), 1, "nothing is created until OK");
        if let Some(Kind::RoutingToolEdit(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.diameter = 9.525;
        }
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert_eq!(tools_len(&mut h), 2, "OK created the tool");
        let tool = tool_by_name(&mut h, "New tool");
        assert_eq!(tool["diameter"].as_f64(), Some(9.525), "{tool}");
        assert_eq!(tool["kind"].as_str(), Some("end_mill"), "{tool}");
    }

    /// A second create takes the next free name: the engine's own, `base 2`, `base 3`, ...
    #[test]
    fn a_second_create_takes_the_next_free_name() {
        let mut h = tooled();
        h.app.session.execute("routing.tool.add", &json!({"name": "New tool", "kind": "end_mill", "diameter": 6.35})).unwrap();
        open_create(&mut h.app, None);
        h.frames(2);
        assert_eq!(form(&h).name, "New tool 2", "the engine's free-name rule");
    }

    /// A new tool starts in the job's units. Another choice shows the same speed, and the tool
    /// keeps the units chosen.
    #[test]
    fn a_new_tool_starts_in_the_jobs_units_with_a_choice() {
        let mut h = tooled();
        h.app.session.execute("routing.job_setup", &json!({"units": "in"})).unwrap();
        open_create(&mut h.app, None);
        h.frames(3);
        let opened = form(&h);
        assert_eq!(opened.units, JobUnits::In);
        h.step(&json!({"click": {"handle": "dialog:routing_tool:units"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:Units:mm"}})).unwrap();
        h.frames(2);
        let mm = form(&h);
        assert_eq!((mm.units, mm.diameter), (JobUnits::Mm, opened.diameter), "the size is the same tool");
        assert!((mm.feed - opened.feed * 25.4).abs() < 1e-9, "{} in/min is {} mm/min", opened.feed, mm.feed);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert_eq!(tool_by_name(&mut h, "New tool")["units"], "mm");
    }

    /// Each kind shows its own sizes, and OK leaves the others out.
    #[test]
    fn the_form_shows_only_the_sizes_the_kind_has() {
        let mut h = tooled();
        for (kind, own) in [
            (ToolKind::EndMill, &["flutes", "flute_length"][..]),
            (ToolKind::BullNose, &["flutes", "flute_length", "corner_radius"]),
            (ToolKind::VBit, &["angle_deg", "tip_diameter", "flutes", "flute_length"]),
            (ToolKind::TaperedBallNose, &["angle_deg", "flutes", "flute_length", "tip_radius"]),
            (ToolKind::Laser, &[]),
            (ToolKind::Keyhole, &["flutes", "flute_length", "neck_diameter"]),
            (ToolKind::DragKnife, &["blade_offset"]),
        ] {
            open_create(&mut h.app, Some(kind));
            h.frames(3);
            let sent = form(&h).params().unwrap();
            for key in SHAPES {
                let shown = crate::scenario::handle_at(&format!("dialog:routing_tool:{key}")).is_some();
                assert_eq!((shown, sent.get(key).is_some()), (own.contains(&key), own.contains(&key)), "{kind:?}: {key}");
            }
        }
    }

    /// A drag knife's form asks for its feeds alone, and OK adds it with them and the spindle off.
    #[test]
    fn a_drag_knife_takes_its_feeds_without_a_speed() {
        let mut h = tooled();
        // Tall enough that the form's last rows are drawn: a row out of view has no handle.
        h.call("ui.resize", json!({"width": 1600, "height": 3000}));
        let shown = |key: &str| crate::scenario::handle_at(&format!("dialog:routing_tool:{key}")).is_some();
        // The control: an end mill's form draws the speed, pass depth and stepover rows.
        open_create(&mut h.app, Some(ToolKind::EndMill));
        h.frames(3);
        for key in ["rpm", "pass_depth", "stepover", "plunge_feed"] {
            assert!(shown(key), "an end mill's {key} is shown");
        }
        h.app.dialog = None;
        h.frames(2);
        open_create(&mut h.app, Some(ToolKind::DragKnife));
        h.frames(3);
        assert!(shown("plunge_feed"), "the form's end is in view");
        for key in ["rpm", "pass_depth", "stepover"] {
            assert!(!shown(key), "{key} is shown");
        }
        let sent = form(&h).params().unwrap();
        assert!(sent.get("rpm").is_none() && sent.get("pass_depth").is_none(), "{sent:?}");
        // The blade's offset opens at 0, which a drag knife may not have: OK is refused, saying so.
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let why = h.app.dialog.as_ref().and_then(|d| d.error.clone()).unwrap_or_default();
        assert!(why.contains("offset"), "{why}");
        if let Some(Kind::RoutingToolEdit(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.blade_offset = 0.25;
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let tool = tool_by_name(&mut h, "New tool");
        assert_eq!(tool["kind"], "drag_knife", "{tool}");
        assert!(tool["cutting"].as_array().unwrap().iter().all(|c| c["rpm"] == 0.0), "{tool}");
    }

    /// Create mode's Kind row is a picker over the engine's kinds (New Tool could only make an end
    /// mill): the pick reads back as the kind, and OK adds that kind.
    #[test]
    fn create_mode_picks_the_kind_and_ok_adds_it() {
        let mut h = tooled();
        open_create(&mut h.app, None);
        h.frames(3);
        assert_eq!(form(&h).kind, ToolKind::EndMill, "the picker opens on the engine's default kind");
        // The Kind row opens its dropdown, and V-bit's option is the pick.
        h.step(&json!({"click": {"handle": "dialog:routing_tool:kind"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:Kind:V-bit"}})).unwrap();
        h.frames(2);
        assert_eq!(form(&h).kind, ToolKind::VBit, "the pick reads back as the kind");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let tool = tool_by_name(&mut h, "New tool");
        assert_eq!(tool["kind"].as_str(), Some("v_bit"), "{tool}");
        assert_eq!(tool["diameter"].as_f64(), Some(6.35), "the geometry stays the engine's defaults");
    }

    /// An inch tool's form shows its sizes in inches and its feeds in inches a minute, and OK sends
    /// millimetres: a 1/4 in end mill (held in the design's millimetres, as the length fields'
    /// display conversion expects) at 1000 mm/min opens showing 0.250 in and 39.37 in/min, 1.5 mm
    /// per pass shows as 0.0591 in, 50 in/min set in writes 1270 mm/min, and the pass depth goes on
    /// in millimetres.
    #[test]
    fn an_inch_tool_shows_inches_and_writes_millimetres() {
        let mut h = tooled();
        h.app.session.execute("routing.tool.add", &json!({"name": "Quarter inch", "kind": "end_mill", "diameter": 6.35})).unwrap();
        let id = tool_by_name(&mut h, "Quarter inch")["id"].as_str().unwrap().to_string();
        assert!(open_edit(&mut h.app, &id));
        h.frames(3);
        let opened = form(&h);
        assert_eq!(opened.units, JobUnits::In, "the tool's own units");
        assert_eq!(opened.diameter, 6.35, "the length fields hold the design's millimetres");
        assert_eq!(opened.pass_depth, 1.5, "the pass depth likewise, in millimetres");
        assert!((opened.feed - 1000.0 / 25.4).abs() < 1e-9, "the feed is a rate, in inches a minute: {}", opened.feed);
        assert!(!h.widgets("0.250 in").is_empty(), "the diameter shows as 0.250 in");
        assert!(!h.widgets("39.37 in/min").is_empty(), "the feed shows in inches a minute");
        assert!(!h.widgets("0.0591 in").is_empty(), "the pass depth shows in inches, not millimetres");
        if let Some(Kind::RoutingToolEdit(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.feed = 50.0;
            s.pass_depth = 1.27;
        }
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let tool = tool_by_name(&mut h, "Quarter inch");
        let feed = tool["cutting"].as_array().unwrap().iter().find_map(|c| c["feed"].as_f64()).unwrap();
        assert!((feed - 1270.0).abs() < 1e-9, "the feed sent in mm a minute: {tool}");
        let pass = tool["cutting"].as_array().unwrap().iter().find_map(|c| c["pass_depth"].as_f64()).unwrap();
        assert!((pass - 1.27).abs() < 1e-9, "the pass depth sent in mm: {tool}");
        assert_eq!(tool["diameter"].as_f64(), Some(6.35), "the diameter unchanged, in mm");
    }

    /// A shape the engine cannot cut — a V-bit whose flat tip is as wide as the bit — is refused,
    /// and the form stays open with the engine's reason.
    #[test]
    fn a_v_bit_with_a_too_wide_tip_is_refused() {
        let mut h = tooled();
        h.app.session.execute("routing.tool.add", &json!({"name": "V", "kind": "v_bit", "diameter": 6.0, "angle_deg": 60.0})).unwrap();
        let id = h.app.session.execute("routing.list", &json!({})).unwrap()["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"].as_str() == Some("V"))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        open_edit(&mut h.app, &id);
        h.frames(2);
        if let Some(Kind::RoutingToolEdit(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.tip_diameter = 7.0; // wider than the 6 mm diameter: the engine refuses it.
        }
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let dialog = h.app.dialog.as_ref().expect("the refused form stays open");
        assert!(dialog.error.as_deref().is_some_and(|e| e.contains("tip diameter")), "the engine's reason: {:?}", dialog.error);
        assert_eq!(tool_by_name(&mut h, "V")["tip_diameter"].as_f64(), Some(0.0), "nothing written");
    }

    /// The cutting block's heading names the material and machine its numbers apply to, or stays
    /// plain when the job has set either one out.
    #[test]
    fn the_cutting_heading_names_the_material_and_machine() {
        crate::i18n::install();
        assert_eq!(cutting_heading("MDF", "Shop"), "Cutting data — MDF on Shop");
        assert_eq!(cutting_heading("", "Shop"), "Cutting data");
        assert_eq!(cutting_heading("MDF", ""), "Cutting data");
        assert_eq!(cutting_heading("", ""), "Cutting data");
    }

    fn tools_len(h: &mut Harness) -> usize {
        h.app.session.execute("routing.list", &json!({})).unwrap()["tools"].as_array().unwrap().len()
    }

    /// A host that keeps the figure's spec instead of drawing it, so the spec's units can be read
    /// back. The fields it is handed go nowhere: the test reads the figure only.
    #[derive(Default)]
    struct FigureCatcher {
        spec: Option<crate::tool_figure::Spec>,
    }

    impl ToolBody for FigureCatcher {
        fn picks(&mut self, _picks: crate::dialogs::tool_body::Picks<'_>) {}
        fn fields(&mut self, _fields: Vec<Field<'_>>) {}
        fn tool_figure(&mut self, spec: &crate::tool_figure::Spec) {
            self.spec = Some(*spec);
        }
    }

    /// The figure's spec takes the tool's own units, not the design's millimetres — a ¼ in end mill
    /// with a 1 in flute is called out "Ø 0.25 in", not "Ø 6.35 in". The form's fields hold the
    /// millimetres (the test above pins their display); the conversion happens here, where the spec
    /// is built.
    #[test]
    fn the_figures_spec_takes_the_tools_own_units() {
        let mut s = EditTool {
            id: String::new(),
            name: "Quarter inch".to_string(),
            kind: ToolKind::EndMill,
            diameter: 6.35,
            angle_deg: 90.0,
            tip_diameter: 0.0,
            flutes: 2,
            flute_length: 25.4,
            corner_radius: 0.0,
            tip_radius: 0.0,
            neck_diameter: 0.0,
            blade_offset: 0.0,
            number: 1,
            notes: String::new(),
            units: JobUnits::In,
            decimals: 2,
            feed: 1000.0 / 25.4,
            plunge_feed: 300.0 / 25.4,
            rpm: 18000.0,
            pass_depth: 1.5,
            stepover: 0.4,
            power_pct: 100.0,
            passes: 1,
            air_assist: false,
            material: String::new(),
            job_material: String::new(),
            machine: String::new(),
            machine_id: None,
            tool: None,
            loaded: None,
            others: Vec::new(),
            manage: false,
            creating: false,
            cutting_label: String::new(),
            borrowed: None,
        };
        let h = Harness::new();
        let mut host = FigureCatcher::default();
        rows(&h.app, &mut host, &mut s);
        let spec = host.spec.expect("the form presents the figure");
        assert!((spec.diameter - 0.25).abs() < 1e-9, "the diameter in the tool's units: {}", spec.diameter);
        assert!((spec.flute_length - 1.0).abs() < 1e-9, "the flute length likewise: {}", spec.flute_length);
        assert_eq!(spec.unit, "in");
        // The millimetre tool's spec is unchanged: its scale is 1.
        s.units = JobUnits::Mm;
        let mut host = FigureCatcher::default();
        rows(&h.app, &mut host, &mut s);
        let spec = host.spec.expect("the form presents the figure");
        assert_eq!(spec.diameter, 6.35, "a mm tool's lengths go through unscaled");
        assert_eq!(spec.unit, "mm");
    }
}
