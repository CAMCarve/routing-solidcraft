//! `routing.tool.*`: the design's tools — added, changed, copied and deleted in the design alone.
//! The design keeps the tools it uses (`RoutingJob.tools`), so these commands read and write no
//! file: a tool library reaches the design only through `routing.library.*`.
//!
//! Every value is checked, and then the library's own [`check_tool`], before anything is saved,
//! so a refusal leaves the design byte-identical; a change is one undo step, the session's. The
//! cutting data a call writes is the job's material and machine's (the setup's names), the entry
//! the toolpaths read; a tool's number is its number on the job's machine. Toolpaths keep their
//! own copy of the tool they cut with, so no command here changes a toolpath.

use std::sync::Arc;

use serde_json::Value;

use solidcraft_doc::routing::RoutingJob;
use solidcraft_engine::params::bad;
use solidcraft_engine::schema::routing::{RoutingToolKind, ToolCuttingState, ToolNumberState, ToolResult, ToolState};
use solidcraft_engine::{EngineError, Result, Session};
use solidcraft_feature_routing::{
    CutMaterial, Cutting, CuttingFit, LibTool, MAX_STEPOVER, MIN_STEPOVER, MachineKey, Number, ToolKind, ToolSnapshot, check_tool,
};

use crate::{opt_bool, opt_count, opt_enum, opt_num, opt_str, reject_unknown_fields, value_of};

pub(crate) const ADD: &str = "routing.tool.add";
pub(crate) const EDIT: &str = "routing.tool.edit";
pub(crate) const COPY: &str = "routing.tool.copy";
pub(crate) const DELETE: &str = "routing.tool.delete";

/// The most tools a design keeps: far past any real library (the starter set has 17), and a bound
/// on what a script can grow the design to.
pub(crate) const MAX_TOOLS: usize = 10_000;
/// The most tool names a refusal lists.
pub(crate) const NAMED_IN_ERRORS: usize = 20;
/// The highest tool number.
const MAX_NUMBER: u32 = 9_999;
/// The longest tool name, in characters.
const MAX_NAME: usize = 100;
/// The longest notes, in characters.
const MAX_NOTES: usize = 4_000;

/// The cutting data among a tool's fields: one material's on one machine.
const CUTTING_KEYS: &[&str] = &["pass_depth", "stepover", "rpm", "feed", "plunge_feed", "power_pct", "passes", "air_assist"];

/// The job's material and machine names, as the setup holds them.
pub(crate) struct JobPair {
    pub(crate) material: Option<String>,
    pub(crate) machine: Option<String>,
    /// The hidden id of the job's machine, when it was picked from the machine library.
    pub(crate) machine_id: Option<String>,
    /// The material as cutting data is looked up for it.
    pub(crate) cut: CutMaterial,
}

impl JobPair {
    pub(crate) fn of(s: &Session) -> Self {
        let setup = s.doc.routing.as_ref().map(|r| &r.setup);
        JobPair {
            material: setup.and_then(|s| s.material_name.clone()),
            machine: setup.and_then(|s| s.machine_name.clone()),
            machine_id: setup.and_then(|s| s.machine_key().id_owned()),
            cut: setup.map(|s| s.cut_material()).unwrap_or_default(),
        }
    }
    /// The pair whose cutting data the call `p` writes: the job's, with the material the call names
    /// in place of the job's when it names one.
    fn for_call(s: &Session, p: &Value, cmd: &str) -> Result<Self> {
        let mut pair = Self::of(s);
        let Some(name) = opt_str(p, "material", cmd)? else { return Ok(pair) };
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME {
            return Err(bad(cmd, format!("`material` must be a material's name, at most {MAX_NAME} characters")));
        }
        if !pair.cut.is_named(name) {
            pair.cut = crate::materials::for_job(name).map_or_else(|| CutMaterial::named(name), |m| CutMaterial::of(name, &m));
        }
        pair.material = Some(name.to_string());
        Ok(pair)
    }
    /// The machine a tool number belongs to: the job's, else none named.
    pub(crate) fn machine(&self) -> &str {
        self.machine.as_deref().unwrap_or_default()
    }
    /// The job's machine as data is looked up for it: by id when it has one, else by name.
    pub(crate) fn key(&self) -> MachineKey<'_> {
        MachineKey { id: self.machine_id.as_deref(), name: self.machine() }
    }
    /// A tool number on the job's machine, with its id.
    fn number(&self, number: u32) -> Number {
        Number { machine: self.machine().to_string(), machine_id: self.machine_id.clone(), number }
    }
}

pub(crate) fn snapshot(s: &Session) -> ToolSnapshot {
    s.doc.routing.as_ref().map(|r| r.tools.clone()).unwrap_or_default()
}

/// The design's tool `key` names: by id, by name (any case), or by its number on the job's machine.
pub(crate) fn index_of(tools: &ToolSnapshot, key: &str, pair: &JobPair, cmd: &str) -> Result<usize> {
    let found = tools.find(key, pair.key()).map(|t| t.id.clone());
    found.and_then(|id| tools.tools.iter().position(|t| t.id == id)).ok_or_else(|| {
        let names: Vec<&str> = tools.tools.iter().map(|t| t.name.as_str()).collect();
        if names.is_empty() {
            bad(cmd, format!("no tool `{key}`: the design has no tools yet (routing.tool.add, or routing.library.open)"))
        } else {
            // At most the first few names: a design may hold thousands.
            let more = names.len().saturating_sub(NAMED_IN_ERRORS);
            let shown = names.iter().take(NAMED_IN_ERRORS).copied().collect::<Vec<_>>().join(", ");
            let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
            bad(cmd, format!("no tool `{key}` in the design; its tools: {shown}{tail}"))
        }
    })
}

/// The tool `tool` names, read from the call.
pub(crate) fn tool_key(p: &Value, cmd: &str) -> Result<String> {
    opt_str(p, "tool", cmd)?.filter(|k| !k.trim().is_empty()).ok_or_else(|| bad(cmd, "`tool` is required: a tool's id, name or number"))
}

/// A name as given: trimmed, not empty, not too long, and no other tool's (any case).
fn checked_name(name: &str, tools: &ToolSnapshot, except: Option<&str>, cmd: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(bad(cmd, "`name` must not be empty"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(bad(cmd, format!("`name` is longer than {MAX_NAME} characters")));
    }
    if tools.tools.iter().any(|t| Some(t.id.as_str()) != except && t.name.trim().eq_ignore_ascii_case(name)) {
        return Err(bad(cmd, format!("the design already has a tool named `{name}`")));
    }
    Ok(name.to_string())
}

/// A new design tool's hidden id: a GUID, never shown, which toolpaths follow the tool by, so a
/// tool is renamed freely. (Tools from a tool library keep the ids they came with.)
fn new_id(tools: &ToolSnapshot, cmd: &str) -> Result<String> {
    for _ in 0..4 {
        let id = solidcraft_doc::ids::new_object_id().map_err(|e| EngineError::Internal(cmd.to_string(), e.to_string()))?.encode();
        if !tools.tools.iter().any(|t| t.id == id) {
            return Ok(id);
        }
    }
    Err(EngineError::Internal(cmd.to_string(), "no tool id free".into()))
}

/// The number after the highest any design tool has on `machine`, else the lowest free one, within
/// the range `number` takes (1 to 9999); refused when every one is taken.
fn next_number(tools: &ToolSnapshot, machine: MachineKey<'_>, cmd: &str) -> Result<u32> {
    let taken = |n: u32| tools.tools.iter().any(|t| t.number_on(machine) == Some(n));
    let after = tools.tools.iter().filter_map(|t| t.number_on(machine)).max().unwrap_or(0).saturating_add(1);
    if after <= MAX_NUMBER {
        return Ok(after);
    }
    (1..=MAX_NUMBER)
        .find(|n| !taken(*n))
        .ok_or_else(|| bad(cmd, format!("every tool number from 1 to {MAX_NUMBER}{} is taken", on_machine(machine.name))))
}

/// The cutting entry a call writes: the pair's material and machine's. With neither named it is the
/// tool's first entry. When the tool has no entry for them, one is made from the values it reads
/// for them now ([`LibTool::cutting_for`]), so writing one field changes only that field of what
/// the toolpaths read. When it reads none, the call must give the whole set (`given`): the rest
/// would be another material's.
fn cutting_entry<'a>(t: &'a mut LibTool, pair: &JobPair, given: &[(&str, bool)], cmd: &str) -> Result<&'a mut Cutting> {
    let key = pair.key();
    let on = |c: &Cutting| pair.machine.is_none() || key.matches(c.machine_id.as_deref(), &c.machine);
    let at = if pair.material.is_none() && pair.machine.is_none() {
        (!t.cutting.is_empty()).then_some(0)
    } else if pair.cut.is_unnamed() {
        t.cutting.iter().position(on)
    } else {
        // By the material's id, then in the lookup's own order of names, so the entry written is
        // the one the toolpaths read.
        let by_id = pair.cut.id().and_then(|id| t.cutting.iter().position(|c| c.material_id.as_deref() == Some(id) && on(c)));
        by_id.or_else(|| {
            pair.cut.names().find_map(|n| {
                let named = CutMaterial::named(n);
                t.cutting.iter().position(|c| pair.cut.owns(c) && named.is_named(&c.material) && on(c))
            })
        })
    };
    let at = match at {
        Some(i) => i,
        None => {
            let material = pair.material.clone().unwrap_or_default();
            let machine = pair.machine.clone().unwrap_or_default();
            let (from, fit) = t.cutting_for(&pair.cut, key);
            let lacking: Vec<&str> = given.iter().filter(|(_, given)| !given).map(|(key, _)| *key).collect();
            if fit == CuttingFit::Missing && !lacking.is_empty() {
                return Err(bad(cmd, format!("{} has no cutting data for {material} yet: give `{}` too", t.name, lacking.join("`, `"))));
            }
            let material_id = pair.cut.id().map(str::to_string);
            t.cutting.push(Cutting { material, material_id, machine, machine_id: pair.machine_id.clone(), ..from });
            t.cutting.len() - 1
        }
    };
    let row = t.cutting.get_mut(at).ok_or_else(|| EngineError::Internal(cmd.to_string(), "the cutting entry just made is missing".into()))?;
    // A row that went by names alone gains the ids it was found for, on this write.
    if pair.material.is_some() && row.material_id.is_none() {
        row.material_id = pair.cut.id().map(str::to_string);
    }
    if pair.machine.is_some() && row.machine_id.is_none() {
        row.machine_id = pair.machine_id.clone();
    }
    Ok(row)
}

/// Write the fields the call gives into `t`. Every value is range-checked first; the checks that
/// join several fields run after, in [`check_shape`].
fn apply_fields(t: &mut LibTool, p: &Value, tools: &ToolSnapshot, pair: &JobPair, cmd: &str) -> Result<()> {
    if let Some(name) = opt_str(p, "name", cmd)? {
        t.name = checked_name(&name, tools, Some(&t.id), cmd)?;
    }
    if let Some(notes) = opt_str(p, "notes", cmd)? {
        if notes.chars().count() > MAX_NOTES {
            return Err(bad(cmd, format!("`notes` is longer than {MAX_NOTES} characters")));
        }
        t.notes = notes;
    }
    if let Some(kind) = opt_enum::<RoutingToolKind>(p, "kind", cmd)? {
        t.geometry.kind = crate::tool_kind(kind);
    }
    if let Some(units) = opt_enum(p, "units", cmd)? {
        t.units = Some(crate::job_units(units));
    }
    let positive = |key: &str| -> Result<Option<f64>> {
        match opt_num(p, key, cmd)? {
            Some(v) if v <= 0.0 => Err(bad(cmd, format!("`{key}` must be more than 0"))),
            v => Ok(v),
        }
    };
    let nonnegative = |key: &str| -> Result<Option<f64>> {
        match opt_num(p, key, cmd)? {
            Some(v) if v < 0.0 => Err(bad(cmd, format!("`{key}` must be 0 or more"))),
            v => Ok(v),
        }
    };
    if let Some(v) = positive("diameter")? {
        t.geometry.diameter = v;
    }
    if let Some(v) = opt_num(p, "angle_deg", cmd)? {
        if !(v > 0.0 && v < 180.0) {
            return Err(bad(cmd, "`angle_deg` must be more than 0 and less than 180"));
        }
        t.geometry.angle_deg = v;
    }
    if let Some(v) = nonnegative("tip_diameter")? {
        t.geometry.tip_diameter = v;
    }
    if let Some(v) = nonnegative("tip_radius")? {
        t.geometry.tip_radius = v;
    }
    if let Some(v) = nonnegative("neck_diameter")? {
        t.geometry.neck_diameter = v;
    }
    if let Some(v) = nonnegative("blade_offset")? {
        t.geometry.blade_offset = v;
    }
    if let Some(v) = nonnegative("corner_radius")? {
        t.geometry.corner_radius = v;
    }
    if let Some(v) = opt_count(p, "flutes", cmd, 1, 64)? {
        t.geometry.flutes = v;
    }
    if let Some(v) = nonnegative("flute_length")? {
        t.geometry.flute_length = v;
    }
    if let Some(n) = opt_count(p, "number", cmd, 1, MAX_NUMBER)? {
        let machine = pair.key();
        if let Some(other) = tools.tools.iter().find(|o| o.id != t.id && o.number_on(machine) == Some(n)) {
            return Err(bad(cmd, format!("T{n} is already {}'s number{}", other.name, on_machine(machine.name))));
        }
        match t.numbers.iter_mut().find(|x| machine.matches(x.machine_id.as_deref(), &x.machine)) {
            Some(x) => {
                x.number = n;
                x.machine_id = x.machine_id.take().or_else(|| pair.machine_id.clone());
            }
            None => t.numbers.push(pair.number(n)),
        }
    }
    let pass_depth = positive("pass_depth")?;
    let stepover = match opt_num(p, "stepover", cmd)? {
        Some(v) if !(MIN_STEPOVER..=MAX_STEPOVER).contains(&v) => {
            return Err(bad(cmd, format!("`stepover` must be {MIN_STEPOVER} to {MAX_STEPOVER} (a fraction of the diameter)")));
        }
        v => v,
    };
    // A drag knife runs with the spindle off: its speed is 0, or left out.
    let drag = t.geometry.kind == ToolKind::DragKnife;
    let rpm = if drag {
        match opt_num(p, "rpm", cmd)? {
            Some(v) if v != 0.0 => return Err(bad(cmd, "a drag knife cuts with the spindle off: its `rpm` is 0")),
            v => v,
        }
    } else {
        positive("rpm")?
    };
    let feed = positive("feed")?;
    let plunge_feed = positive("plunge_feed")?;
    let power_pct = match opt_num(p, "power_pct", cmd)? {
        Some(v) if !(v > 0.0 && v <= 100.0) => return Err(bad(cmd, "`power_pct` must be more than 0 and at most 100")),
        v => v,
    };
    let passes = opt_count(p, "passes", cmd, 1, 100)?;
    let air_assist = opt_bool(p, "air_assist", cmd)?;
    let cutting_given =
        [pass_depth, stepover, rpm, feed, plunge_feed, power_pct].iter().any(Option::is_some) || passes.is_some() || air_assist.is_some();
    if cutting_given {
        // What a material's first data must hold: what the cut's load and heat depend on.
        let whole: &[(&str, bool)] = if t.geometry.kind == ToolKind::Laser {
            &[("feed", feed.is_some()), ("power_pct", power_pct.is_some()), ("passes", passes.is_some())]
        } else if drag {
            // No speed, and no pass depth: the blade goes in once, to the toolpath's depth.
            &[("feed", feed.is_some()), ("plunge_feed", plunge_feed.is_some())]
        } else {
            &[("pass_depth", pass_depth.is_some()), ("rpm", rpm.is_some()), ("feed", feed.is_some()), ("plunge_feed", plunge_feed.is_some())]
        };
        let c = cutting_entry(t, pair, whole, cmd)?;
        let set = |slot: &mut f64, v: Option<f64>| {
            if let Some(v) = v {
                *slot = v;
            }
        };
        set(&mut c.pass_depth, pass_depth);
        set(&mut c.stepover, stepover);
        set(&mut c.rpm, rpm);
        if drag {
            c.rpm = 0.0;
        }
        set(&mut c.feed, feed);
        set(&mut c.plunge_feed, plunge_feed);
        set(&mut c.power_pct, power_pct);
        if let Some(v) = passes {
            c.passes = v;
        }
        if let Some(v) = air_assist {
            c.air_assist = v;
        }
    }
    Ok(())
}

pub(crate) fn on_machine(machine: &str) -> String {
    if machine.is_empty() { String::new() } else { format!(" on {machine}") }
}

/// The checks that join several fields: a V-bit's tip narrower than the bit, and a corner or tip
/// radius no more than half the diameter; then the library's own checks, the ones a library file
/// is held to.
fn check_shape(t: &LibTool, cmd: &str) -> Result<()> {
    let g = &t.geometry;
    if g.kind == ToolKind::VBit && g.tip_diameter >= g.diameter {
        return Err(bad(cmd, format!("{}: the tip diameter must be less than the diameter ({} mm)", t.name, g.diameter)));
    }
    if g.kind == ToolKind::BullNose && g.corner_radius > g.diameter / 2.0 {
        return Err(bad(cmd, format!("{}: the corner radius must be at most half the diameter ({} mm)", t.name, g.diameter / 2.0)));
    }
    if g.kind == ToolKind::TaperedBallNose && g.tip_radius > g.diameter / 2.0 {
        return Err(bad(cmd, format!("{}: the tip radius must be at most half the diameter ({} mm)", t.name, g.diameter / 2.0)));
    }
    if g.kind == ToolKind::Keyhole && !(g.neck_diameter > 0.0 && g.neck_diameter < g.diameter && g.flute_length > 0.0) {
        return Err(bad(
            cmd,
            format!("{}: a keyhole bit needs a neck narrower than its {} mm head, and the head's height as its flute length", t.name, g.diameter),
        ));
    }
    if g.kind == ToolKind::DragKnife && !(g.blade_offset > 0.0) {
        return Err(bad(cmd, format!("{}: a drag knife needs its blade offset, how far the blade's tip trails the holder's axis", t.name)));
    }
    if g.kind == ToolKind::DragKnife && t.cutting.iter().any(|c| c.rpm != 0.0) {
        return Err(bad(cmd, format!("{}: a drag knife cuts with the spindle off: set its spindle speed to 0", t.name)));
    }
    check_tool(t).map_err(|e| bad(cmd, e.0))
}

/// Save `tools` as the design's, in one write: one undo step.
fn store(s: &mut Session, tools: Vec<LibTool>) {
    let doc = Arc::make_mut(&mut s.doc);
    doc.routing.get_or_insert_with(RoutingJob::default).tools.tools = tools;
}

/// Refuses a `material` given with no cutting data to write for it, which would do nothing.
fn material_needs_data(p: &Value, cmd: &str) -> Result<()> {
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    if given("material") && !CUTTING_KEYS.iter().any(|k| given(k)) {
        return Err(bad(cmd, "`material` says whose cutting data the call writes: give some of it too"));
    }
    Ok(())
}

pub(crate) fn run_add(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, ADD)?;
    let tools = snapshot(s);
    if tools.tools.len() >= MAX_TOOLS {
        return Err(bad(ADD, format!("the design already has {MAX_TOOLS} tools, the most it keeps")));
    }
    let pair = JobPair::for_call(s, p, ADD)?;
    material_needs_data(p, ADD)?;
    let name = match opt_str(p, "name", ADD)? {
        Some(n) => checked_name(&n, &tools, None, ADD)?,
        None => tools.fresh_name("New tool"),
    };
    let mut t = LibTool {
        id: new_id(&tools, ADD)?,
        name,
        // None until the call gives some: defaults here would read as the material's own data, and
        // an export would cut with them.
        cutting: Vec::new(),
        numbers: vec![pair.number(next_number(&tools, pair.key(), ADD)?)],
        ..LibTool::default()
    };
    apply_fields(&mut t, p, &tools, &pair, ADD)?;
    // A laser cuts with power: data given for a new laser without its power or passes is full
    // power in one pass.
    if t.geometry.kind == ToolKind::Laser {
        for c in &mut t.cutting {
            if c.power_pct == 0.0 {
                c.power_pct = 100.0;
            }
            if c.passes == 0 {
                c.passes = 1;
            }
        }
    }
    check_shape(&t, ADD)?;
    let id = t.id.clone();
    let mut all = tools.tools;
    all.push(t);
    store(s, all);
    result(s, Some(id), ADD)
}

pub(crate) fn run_edit(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, EDIT)?;
    let key = tool_key(p, EDIT)?;
    let tools = snapshot(s);
    let pair = JobPair::for_call(s, p, EDIT)?;
    material_needs_data(p, EDIT)?;
    let at = index_of(&tools, &key, &pair, EDIT)?;
    let mut all = tools.tools.clone();
    let Some(t) = all.get_mut(at) else {
        return Err(EngineError::Internal(EDIT.to_string(), "the tool found is missing".into()));
    };
    apply_fields(t, p, &tools, &pair, EDIT)?;
    check_shape(t, EDIT)?;
    let id = t.id.clone();
    if all != tools.tools {
        store(s, all);
    }
    result(s, Some(id), EDIT)
}

pub(crate) fn run_copy(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, COPY)?;
    let key = tool_key(p, COPY)?;
    let tools = snapshot(s);
    if tools.tools.len() >= MAX_TOOLS {
        return Err(bad(COPY, format!("the design already has {MAX_TOOLS} tools, the most it keeps")));
    }
    let pair = JobPair::of(s);
    let at = index_of(&tools, &key, &pair, COPY)?;
    let Some(from) = tools.tools.get(at) else {
        return Err(EngineError::Internal(COPY.to_string(), "the tool found is missing".into()));
    };
    let name = match opt_str(p, "name", COPY)? {
        Some(n) => checked_name(&n, &tools, None, COPY)?,
        None => tools.fresh_name(&format!("{} copy", from.name.trim())),
    };
    if name.chars().count() > MAX_NAME {
        return Err(bad(COPY, format!("the copy's name would be longer than {MAX_NAME} characters: give it one with `name`")));
    }
    // The copy is the same cutter with its own id, name and number on the job's machine. Its
    // numbers on other machines are the original's, so they are not copied: two tools sharing a
    // number would be one tool to the machine.
    let copy = LibTool { id: new_id(&tools, COPY)?, name, numbers: vec![pair.number(next_number(&tools, pair.key(), COPY)?)], ..from.clone() };
    let id = copy.id.clone();
    let mut all = tools.tools;
    all.insert(at + 1, copy);
    store(s, all);
    result(s, Some(id), COPY)
}

pub(crate) fn run_delete(s: &mut Session, p: &Value) -> Result<Value> {
    reject_unknown_fields(p, DELETE)?;
    let key = tool_key(p, DELETE)?;
    let tools = snapshot(s);
    let pair = JobPair::of(s);
    let at = index_of(&tools, &key, &pair, DELETE)?;
    let mut all = tools.tools;
    all.remove(at);
    store(s, all);
    result(s, None, DELETE)
}

fn result(s: &Session, tool: Option<String>, cmd: &str) -> Result<Value> {
    value_of(&ToolResult { tool, tools: tool_states(s) }, cmd)
}

/// The design's tools, for a result.
pub(crate) fn tool_states(s: &Session) -> Vec<ToolState> {
    s.doc.routing.as_ref().map(|r| r.tools.tools.iter().map(tool_state).collect()).unwrap_or_default()
}

pub(crate) fn tool_state(t: &LibTool) -> ToolState {
    let g = &t.geometry;
    ToolState {
        id: t.id.clone(),
        name: t.name.clone(),
        notes: t.notes.clone(),
        kind: crate::tool_kind_out(g.kind),
        units: crate::job_units_out(t.units()),
        diameter: g.diameter,
        angle_deg: g.angle_deg,
        tip_diameter: g.tip_diameter,
        tip_radius: g.tip_radius,
        neck_diameter: g.neck_diameter,
        blade_offset: g.blade_offset,
        corner_radius: g.corner_radius,
        flutes: g.flutes,
        flute_length: g.flute_length,
        numbers: t
            .numbers
            .iter()
            .map(|n| ToolNumberState { machine: n.machine.clone(), machine_id: n.machine_id.clone(), number: n.number })
            .collect(),
        cutting: t
            .cutting
            .iter()
            .map(|c| ToolCuttingState {
                material: c.material.clone(),
                material_id: c.material_id.clone(),
                machine: c.machine.clone(),
                machine_id: c.machine_id.clone(),
                pass_depth: c.pass_depth,
                stepover: c.stepover,
                rpm: c.rpm,
                feed: c.feed,
                plunge_feed: c.plunge_feed,
                power_pct: c.power_pct,
                passes: c.passes,
                air_assist: c.air_assist,
            })
            .collect(),
    }
}
