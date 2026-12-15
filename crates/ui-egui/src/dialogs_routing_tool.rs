//! Edit Tool (`routing.tool.edit`, Routing plan §8.4, P6.4, redesigned) and the two tool-library
//! name forms (`routing.library.open`, `routing.library.new`). Edit Tool is a grouped form in the
//! [`crate::dialogs_routing_setup`] style: the live 2-D profile of the tool on top, then its fields
//! in three blocks — Tool, Geometry and Cutting data, the last labelled with the material and
//! machine its numbers apply to — and OK sends the fields the engine takes. The same form opens in
//! create mode from the Tool Database panel's New Tool: the fields start from the engine's own
//! defaults and OK runs `routing.tool.add`. The library forms name the library a library action
//! works on: Open picks from the folder's libraries as [`crate::routing_tools_panel`] read them,
//! New types a new name.
//!
//! Nothing is computed here: the rows are the tool's own values, read through the design, and OK
//! runs the engine's command, which refuses a shape it cannot cut and keeps the form open with its
//! reason.

use serde_json::{Map, Value, json};
use solidcraft_engine::feature_routing::{JobUnits, LibTool, ToolKind, ToolSnapshot};
use solidcraft_ui_text::tr;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Content, Field, Numeric};

/// The tool number ceiling the engine keeps (1 to 9999).
const MAX_NUMBER: u32 = 9999;

/// The Edit Tool form: one design tool's geometry and the cutting data for the job's material and
/// machine, or — in create mode — the engine's defaults for a new one. Every row is shown; the
/// engine refuses a shape it cannot cut and the form stays open. Lengths are held in mm and shown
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
    /// Create mode: OK runs `routing.tool.add` and the form starts from the engine's defaults.
    pub creating: bool,
    /// The cutting-data block's heading, built when the form opens: the material and machine the
    /// numbers apply to.
    pub cutting_label: String,
}

impl EditTool {
    /// The form on a design tool: its geometry, its notes, and the cutting data for the job's
    /// material and machine (the tool's own entry for them, fed through its fallbacks). A tool with
    /// no number on the job's machine opens on the next free one.
    fn from_tool(tool: &LibTool, tools: &ToolSnapshot, material: &str, machine: &str, decimals: u8) -> Self {
        let cutting = tool.cutting_for(material, machine);
        let units = tool.units();
        Self {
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
            number: tool.number_on(machine).unwrap_or_else(|| next_free_number(tools, machine)),
            notes: tool.notes.clone(),
            units,
            decimals,
            feed: cutting.feed / units.mm(),
            plunge_feed: cutting.plunge_feed / units.mm(),
            rpm: cutting.rpm,
            pass_depth: cutting.pass_depth,
            stepover: cutting.stepover,
            creating: false,
            cutting_label: cutting_heading(material, machine),
        }
    }

    /// The parameters OK sends: the tool and every field the form shows. The units are left out —
    /// the engine keeps them — so the write is exactly the geometry and cutting data the form says.
    /// In create mode there is no tool yet: the kind is named instead, and the engine gives the new
    /// tool its id, its number's place and the design's own defaults for anything left out.
    pub fn params(&self) -> Result<Value, String> {
        let mut p = Map::new();
        if self.creating {
            p.insert("kind".into(), json!(crate::routing_tools_panel::kind_id(self.kind)));
        } else {
            p.insert("tool".into(), json!(self.id));
        }
        p.insert("name".into(), json!(self.name.trim()));
        p.insert("notes".into(), json!(self.notes));
        p.insert("diameter".into(), json!(self.diameter));
        p.insert("angle_deg".into(), json!(self.angle_deg));
        p.insert("tip_diameter".into(), json!(self.tip_diameter));
        p.insert("flutes".into(), json!(self.flutes));
        p.insert("flute_length".into(), json!(self.flute_length));
        p.insert("corner_radius".into(), json!(self.corner_radius));
        p.insert("tip_radius".into(), json!(self.tip_radius));
        p.insert("number".into(), json!(self.number));
        p.insert("feed".into(), json!(self.feed * self.units.mm()));
        p.insert("plunge_feed".into(), json!(self.plunge_feed * self.units.mm()));
        p.insert("rpm".into(), json!(self.rpm));
        p.insert("pass_depth".into(), json!(self.pass_depth));
        p.insert("stepover".into(), json!(self.stepover));
        for (key, value) in &p {
            if value.as_f64().is_some_and(|v| !v.is_finite()) {
                return Err(tr!("routing.setup.not_a_number", field = solidcraft_ui_text::tr_by_id(key_label(key))));
            }
        }
        Ok(Value::Object(p))
    }
}

/// The lowest number on `machine` no design tool holds, past the highest; 1 when none is free.
fn next_free_number(tools: &ToolSnapshot, machine: &str) -> u32 {
    let taken: Vec<u32> = tools.tools.iter().filter_map(|t| t.number_on(machine)).collect();
    let after = taken.iter().max().copied().unwrap_or(0).saturating_add(1);
    if after <= MAX_NUMBER { after } else { (1..=MAX_NUMBER).find(|n| !taken.contains(n)).unwrap_or(1) }
}

/// The first name past `base` that no design tool holds, the engine's own: `base`, else `base 2`,
/// `base 3`, ...
fn free_name(tools: &ToolSnapshot, base: &str) -> String {
    let taken = |n: &str| tools.tools.iter().any(|t| t.name.trim().eq_ignore_ascii_case(n));
    if !taken(base) {
        return base.to_string();
    }
    (2..).map(|k| format!("{base} {k}")).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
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
        "number" => "routing_tool.number",
        "feed" => "routing_tool.feed",
        "plunge_feed" => "routing_tool.plunge_feed",
        "rpm" => "routing_tool.rpm",
        "pass_depth" => "routing_tool.pass_depth",
        "stepover" => "routing_tool.stepover",
        _ => "routing_tool.name",
    }
}

/// Open Edit Tool on the design tool `id`. False when the design has no such tool.
pub fn open_edit(app: &mut SolveApp, id: &str) -> bool {
    let Some(routing) = app.session.doc.routing.as_ref() else {
        return false;
    };
    let Some(tool) = routing.tools.tools.iter().find(|t| t.id == id) else {
        return false;
    };
    let material = routing.setup.material_name.clone().unwrap_or_default();
    let machine = routing.setup.machine_name.clone().unwrap_or_default();
    let form = EditTool::from_tool(tool, &routing.tools, &material, &machine, app.preferences.length_decimals);
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingToolEdit(form), Vec::new()));
    true
}

/// Open Edit Tool in create mode: the fields start from the engine's own defaults for a new tool —
/// an end mill, Ø 6.35 mm, two flutes, the default cutting data — the name from the first free
/// one, the number from the next free one, and OK runs `routing.tool.add`. False when the design
/// has no routing yet.
pub fn open_create(app: &mut SolveApp) -> bool {
    let Some(routing) = app.session.doc.routing.as_ref() else {
        return false;
    };
    let material = routing.setup.material_name.clone().unwrap_or_default();
    let machine = routing.setup.machine_name.clone().unwrap_or_default();
    let units = JobUnits::Mm;
    let form = EditTool {
        id: String::new(),
        name: free_name(&routing.tools, "New tool"),
        kind: ToolKind::EndMill,
        diameter: 6.35,
        angle_deg: 90.0,
        tip_diameter: 0.0,
        flutes: 2,
        flute_length: 0.0,
        corner_radius: 0.0,
        tip_radius: 0.0,
        number: next_free_number(&routing.tools, &machine),
        notes: String::new(),
        units,
        decimals: app.preferences.length_decimals,
        feed: 1000.0 / units.mm(),
        plunge_feed: 300.0 / units.mm(),
        rpm: 18000.0,
        pass_depth: 1.5,
        stepover: 0.4,
        creating: true,
        cutting_label: cutting_heading(&material, &machine),
    };
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingToolEdit(form), Vec::new()));
    true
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
pub fn rows(host: &mut impl ToolBody, s: &mut EditTool) {
    let prefix = "dialog:routing_tool:";
    let kind_label = solidcraft_ui_text::tr_by_id(crate::routing_tools_panel::kind_key(s.kind));
    // The live profile first: it draws from the fields below as they stand, and redraws every
    // frame, so typing a sharper angle or a longer flute is seen at once.
    host.tool_figure(&crate::tool_figure::Spec {
        kind: s.kind,
        diameter: s.diameter,
        angle_deg: s.angle_deg,
        tip_diameter: s.tip_diameter,
        tip_radius: s.tip_radius,
        corner_radius: s.corner_radius,
        flute_length: s.flute_length,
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
    ];
    let targets: Vec<String> = keys.iter().map(|k| format!("{prefix}{k}")).collect();
    // One vector of fields, each borrowing its own row of the form: a `Vec::new` followed by the
    // pushes is the `vec_init_then_push` lint, and every row borrows a disjoint field of `s`.
    let (unit, decimals) = (unit_name(s.units), s.decimals);
    let per_minute = format!(" {unit}/min");
    // The heading is a local clone: the fields borrow `s` mutably beside it.
    let cutting_label = s.cutting_label.clone();
    let fields = vec![
        Field::content("figure_caption", Content::Caption(tr("routing_tools_panel.live_profile"))),
        Field::content("heading_tool", Content::Heading(tr("routing_tool.section_tool"))),
        Field::text(keys[0], tr("routing_tool.name"), &mut s.name, "").target(&targets[0]),
        Field::value(keys[1], tr("routing_tool.kind"), kind_label).target(&targets[1]),
        Field::numeric(keys[9], Numeric::Unsigned(tr("routing_tool.number"), &mut s.number, 1..=MAX_NUMBER, 1.0, "")).target(&targets[9]),
        Field::content("heading_geometry", Content::Heading(tr("routing_tool.section_geometry"))),
        Field::numeric(keys[2], Numeric::BoundedLength(tr("routing_tool.diameter"), &mut s.diameter, unit, decimals, 0.001..=1e6, 0.5))
            .target(&targets[2]),
        Field::numeric(keys[3], Numeric::Number(tr("routing_tool.angle"), &mut s.angle_deg, 0.1..=179.9, 1.0, "°")).target(&targets[3]),
        Field::numeric(keys[4], Numeric::BoundedLength(tr("routing_tool.tip_diameter"), &mut s.tip_diameter, unit, decimals, 0.0..=1e6, 0.1))
            .target(&targets[4]),
        Field::numeric(keys[5], Numeric::Unsigned(tr("routing_tool.flutes"), &mut s.flutes, 1..=64, 1.0, "")).target(&targets[5]),
        Field::numeric(keys[6], Numeric::BoundedLength(tr("routing_tool.flute_length"), &mut s.flute_length, unit, decimals, 0.0..=1e6, 0.5))
            .target(&targets[6]),
        Field::numeric(keys[7], Numeric::BoundedLength(tr("routing_tool.corner_radius"), &mut s.corner_radius, unit, decimals, 0.0..=1e6, 0.1))
            .target(&targets[7]),
        Field::numeric(keys[8], Numeric::BoundedLength(tr("routing_tool.tip_radius"), &mut s.tip_radius, unit, decimals, 0.0..=1e6, 0.1))
            .target(&targets[8]),
        Field::text(keys[10], tr("routing_tool.notes"), &mut s.notes, "").target(&targets[10]),
        Field::content("heading_cutting", Content::Heading(cutting_label.as_str())),
        Field::numeric(keys[11], Numeric::Number(tr("routing_tool.feed"), &mut s.feed, 0.001..=1e6, 10.0, &per_minute)).target(&targets[11]),
        Field::numeric(keys[12], Numeric::Number(tr("routing_tool.plunge_feed"), &mut s.plunge_feed, 0.001..=1e6, 10.0, &per_minute))
            .target(&targets[12]),
        Field::numeric(keys[13], Numeric::Number(tr("routing_tool.rpm"), &mut s.rpm, 1.0..=1e7, 100.0, " rpm")).target(&targets[13]),
        Field::numeric(keys[14], Numeric::BoundedLength(tr("routing_tool.pass_depth"), &mut s.pass_depth, unit, decimals, 0.001..=1e6, 0.5))
            .target(&targets[14]),
        Field::numeric(keys[15], Numeric::Number(tr("routing_tool.stepover"), &mut s.stepover, 0.001..=1.0, 0.05, "")).target(&targets[15]),
    ];
    host.show(fields);
}

/// A unit as the length field names it.
fn unit_name(units: JobUnits) -> &'static str {
    match units {
        JobUnits::Mm => "mm",
        JobUnits::In => "in",
    }
}

/// The command OK runs.
pub fn commands(s: &EditTool) -> Result<Vec<(String, Value)>, String> {
    Ok(vec![(command_id(s).to_string(), s.params()?)])
}

/// Which library form is open: Open picks among the folder's libraries, New names a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibMode {
    Open,
    New,
}

/// The library name form: Open lists the folder's libraries as a choice, New types a name.
#[derive(Clone, Debug)]
pub struct Library {
    pub mode: LibMode,
    /// The typed name (New, or Open with no libraries to pick).
    name: String,
    /// The folder's library names (Open), as `routing.library.list` read them.
    libs: Vec<String>,
    /// The picked library (Open).
    pick: usize,
}

impl Library {
    /// The name the form names: the picked library when Open has choices to pick, else the typed one.
    fn chosen(&self) -> String {
        match self.mode {
            LibMode::Open if !self.libs.is_empty() => self.libs.get(self.pick).cloned().unwrap_or_default(),
            _ => self.name.trim().to_string(),
        }
    }

    fn params(&self) -> Result<Value, String> {
        let name = self.chosen();
        if name.is_empty() {
            return Err(tr!("routing_tool.lib_name_required").to_string());
        }
        let mut p = Map::new();
        p.insert("name".into(), json!(name));
        if self.mode == LibMode::New {
            p.insert("starter".into(), json!(true));
        }
        Ok(Value::Object(p))
    }
}

/// Open the library form. `libs` are the folder's libraries for Open, as the panel read them; empty
/// for New.
pub fn open_library(app: &mut SolveApp, mode: LibMode, libs: Vec<String>) {
    let form = Library { mode, name: String::new(), libs, pick: 0 };
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingToolLibrary(form), Vec::new()));
}

pub fn command_id_lib(s: &Library) -> &'static str {
    match s.mode {
        LibMode::Open => "routing.library.open",
        LibMode::New => "routing.library.new",
    }
}

pub fn title_lib(s: &Library) -> &'static str {
    match s.mode {
        LibMode::Open => "cmd.routing.library.open",
        LibMode::New => "cmd.routing.library.new",
    }
}

/// The form's rows: a choice among the folder's libraries for Open (or a name when the folder has
/// none yet), a name for New.
pub fn rows_lib(host: &mut impl ToolBody, s: &mut Library) {
    let target = "dialog:routing_tool_library:name";
    // The choices are the folder's own library names — the user's file names, shown as they are in
    // every language. They are cloned out so the choice's options outlive the borrow of `pick`.
    let libs = s.libs.clone();
    let options: Vec<&str> = libs.iter().map(String::as_str).collect();
    let choose = s.mode == LibMode::Open && !libs.is_empty();
    let field = if choose {
        Field::choice("name", tr("routing_tool.lib_name"), &mut s.pick, &options)
    } else {
        Field::text("name", tr("routing_tool.lib_name"), &mut s.name, "")
    };
    host.show([field.target(target)]);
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
        h.app.session.execute("routing.tool.add", &json!({"name": "Flat", "kind": "end_mill", "diameter": 6.35})).unwrap();
        h
    }

    fn form(h: &Harness) -> EditTool {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::RoutingToolEdit(s)) => s.clone(),
            _ => panic!("no Edit Tool form: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone())),
        }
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

    /// Create mode: New Tool opens the form on the engine's defaults, OK runs `routing.tool.add`,
    /// and the tool joins the design — no blank tool is left behind on Cancel.
    #[test]
    fn create_mode_starts_from_the_defaults_and_ok_adds() {
        let mut h = tooled();
        assert!(open_create(&mut h.app));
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
        open_create(&mut h.app);
        h.frames(2);
        assert_eq!(form(&h).name, "New tool 2", "the engine's free-name rule");
    }

    /// Review fix (P6.4): an inch tool's form shows its sizes in inches and its feeds in inches a
    /// minute, and OK sends millimetres: a 1/4 in end mill at 1000 mm/min opens as 0.250 in and
    /// 39.37 in/min, and 50 in/min typed in writes 1270 mm/min.
    #[test]
    fn an_inch_tool_shows_inches_and_writes_millimetres() {
        let mut h = tooled();
        h.app.session.execute("routing.tool.add", &json!({"name": "Quarter inch", "kind": "end_mill", "diameter": 6.35})).unwrap();
        let id = tool_by_name(&mut h, "Quarter inch")["id"].as_str().unwrap().to_string();
        assert!(open_edit(&mut h.app, &id));
        h.frames(3);
        let opened = form(&h);
        assert_eq!(opened.units, JobUnits::In, "the tool's own units");
        assert!((opened.feed - 1000.0 / 25.4).abs() < 1e-9, "the feed in inches a minute: {}", opened.feed);
        assert!(!h.widgets("0.250 in").is_empty(), "the diameter shows as 0.250 in");
        assert!(!h.widgets("39.37 in/min").is_empty(), "the feed shows in inches a minute");
        if let Some(Kind::RoutingToolEdit(s)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            s.feed = 50.0;
        }
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let tool = tool_by_name(&mut h, "Quarter inch");
        let feed = tool["cutting"].as_array().unwrap().iter().find_map(|c| c["feed"].as_f64()).unwrap();
        assert!((feed - 1270.0).abs() < 1e-9, "sent in mm a minute: {tool}");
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
        assert_eq!(cutting_heading("MDF", "Shop"), "Cutting data — MDF on Shop");
        assert_eq!(cutting_heading("", "Shop"), "Cutting data");
        assert_eq!(cutting_heading("MDF", ""), "Cutting data");
        assert_eq!(cutting_heading("", ""), "Cutting data");
    }

    fn tools_len(h: &mut Harness) -> usize {
        h.app.session.execute("routing.list", &json!({})).unwrap()["tools"].as_array().unwrap().len()
    }
}
