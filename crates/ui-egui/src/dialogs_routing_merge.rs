//! Merge Toolpaths (`routing.toolpath.merge`): which of the toolpaths one tool cuts are cut in one
//! go, under what name and in which order. A toolpath's menu opens it, on the merge the toolpath is
//! in or on a new one; the rows are the toolpaths that can be cut with it.

use serde_json::{Value, json};
use solidcraft_engine::feature_routing::{Job, MergeOrder, ToolpathDef, cannot_merge};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs_routing_export::Row;
use crate::tool_form::Field;

/// The engine's `order` values, in the choice's order.
const ORDERS: [&str; 2] = ["listed", "shortest"];

/// The form: the toolpaths that can be merged, each ticked or not, and how they are cut.
#[derive(Clone, Debug)]
pub struct MergeForm {
    /// The merge it changes; `None`: a new one.
    id: Option<u64>,
    rows: Vec<Row>,
    name: String,
    /// `ORDERS`' place.
    order: usize,
}

/// The toolpaths that can be cut in one go with `tp`, itself among them, in cutting order: of its
/// tool and side, and in no other merge. Those already merged with it stay, whatever they have
/// become, so that they can be taken out.
fn partners<'a>(job: &'a Job, tp: &ToolpathDef) -> Vec<&'a ToolpathDef> {
    let merge = job.merge_of(tp.id).map(|m| m.id);
    job.toolpaths
        .iter()
        .filter(|t| match job.merge_of(t.id) {
            Some(m) => Some(m.id) == merge,
            None => t.id == tp.id || cannot_merge(&[tp, t]).is_none(),
        })
        .collect()
}

/// Why the toolpath's menu cannot open the form: nothing can be cut in one go with it.
pub(crate) fn off_because(job: &Job, tp: &ToolpathDef) -> Option<String> {
    (partners(job, tp).len() < 2).then(|| tr!("routing_merge.none_to_merge").to_string())
}

/// Opens the form on the merge the toolpath is in, or on a new one with the toolpath ticked.
pub(crate) fn open(app: &mut SolveApp, toolpath: u64) -> bool {
    let Some(job) = app.session.doc.routing.as_ref().map(|r| &r.job) else { return false };
    let Some(tp) = job.toolpaths.iter().find(|t| t.id.0 == toolpath) else { return false };
    let merge = job.merge_of(tp.id);
    let rows: Vec<Row> = partners(job, tp)
        .iter()
        .map(|t| Row {
            id: t.id.0,
            label: format!("{} ({})", t.name, t.kind.tool().name()),
            checked: merge.map_or(t.id == tp.id, |m| m.toolpaths.contains(&t.id)),
            seconds: None,
        })
        .collect();
    if rows.len() < 2 {
        return false;
    }
    let form = MergeForm {
        id: merge.map(|m| m.id),
        rows,
        name: merge.map_or_else(|| job.fresh_name(tr!("routing_merge.new_name")), |m| m.name.clone()),
        order: usize::from(merge.is_some_and(|m| m.order == MergeOrder::Shortest)),
    };
    app.dialog = Some(crate::dialogs::Dialog::new(Kind::RoutingMerge(form), Vec::new()));
    true
}

pub fn command_id(_: &MergeForm) -> &'static str {
    "routing.toolpath.merge"
}

pub fn title(_: &MergeForm) -> &'static str {
    "cmd.routing.toolpath.merge"
}

/// The form's rows: the toolpaths, then the merge's name and order.
pub fn rows(host: &mut impl ToolBody, s: &mut MergeForm) {
    host.show([Field::hint("dialog:routing_merge:about", tr!("routing_merge.about")).target("dialog:routing_merge:about")]);
    for row in &mut s.rows {
        let id = format!("dialog:routing_merge:toolpath:{}", row.id);
        host.show([Field::toggle(&id, &row.label, &mut row.checked).target(&id)]);
    }
    host.show([Field::text("name", tr!("routing.2d.name"), &mut s.name, "").target("dialog:routing_merge:name")]);
    let options = [tr!("routing_merge.order_listed"), tr!("routing_merge.order_shortest")];
    host.show([Field::choice("dialog:routing_merge:order", tr!("routing_merge.order"), &mut s.order, &options)]);
    if s.order == 1 {
        let note = "dialog:routing_merge:shortest";
        host.show([Field::hint(note, tr!("routing_merge.shortest_help")).target(note)]);
    }
}

/// The command OK runs.
pub fn commands(s: &MergeForm) -> Result<Vec<(String, Value)>, String> {
    let ticked: Vec<u64> = s.rows.iter().filter(|r| r.checked).map(|r| r.id).collect();
    if ticked.len() < 2 {
        return Err(tr!("routing_merge.two_needed").to_string());
    }
    let order = ORDERS.get(s.order).copied().unwrap_or("listed");
    let mut params = json!({"toolpaths": ticked, "name": s.name.trim(), "order": order});
    if let Some(id) = s.id {
        params["id"] = json!(id);
    }
    Ok(vec![(command_id(s).to_string(), params)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    /// Three toolpaths: two of one tool, one of another.
    fn routed() -> (Harness, [u64; 3]) {
        let mut h = Harness::new();
        let mut run = |id: &str, p: Value| h.app.session.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        run("routing.job_setup", json!({"width": 100.0, "height": 50.0, "thickness": 18.0}));
        run("routing.tool.add", json!({"name": "Bit", "kind": "end_mill", "diameter": 6.35}));
        run("routing.tool.add", json!({"name": "Small", "kind": "end_mill", "diameter": 3.0}));
        let sketch = run("sketch.create", json!({"plane": "XY", "name": "Part"}))["sketch"].as_u64().unwrap();
        run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 20]}));
        run("sketch.finish", json!({}));
        let sources = json!([{"type": "profiles", "sketch": sketch, "loops": []}]);
        let ids = [("Cut", "Bit"), ("Other", "Small"), ("Clear", "Bit")].map(|(name, tool)| {
            run("routing.toolpath.profile", json!({"tool": tool, "name": name, "sources": sources, "depth": 3.0}))["toolpath"]["id"].as_u64().unwrap()
        });
        (h, ids)
    }

    fn form(h: &Harness) -> MergeForm {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::RoutingMerge(s)) => s.clone(),
            _ => panic!("no merge form"),
        }
    }

    /// The form offers the toolpaths of the same tool, refuses one alone, merges two, and opens on
    /// the merge again to change it.
    #[test]
    fn the_form_merges_the_toolpaths_of_one_tool() {
        let (mut h, [cut, other, clear]) = routed();
        assert!(!open(&mut h.app, other), "nothing else cuts with its tool");
        assert!(open(&mut h.app, cut));
        h.frames(2);
        let rows: Vec<(u64, bool)> = form(&h).rows.iter().map(|r| (r.id, r.checked)).collect();
        assert_eq!(rows, [(cut, true), (clear, false)]);
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_some(), "one toolpath is no merge");
        h.step(&json!({"click": {"handle": format!("dialog:routing_merge:toolpath:{clear}")}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let job = h.app.session.doc.routing.as_ref().unwrap().job.clone();
        let order: Vec<u64> = job.toolpaths.iter().map(|t| t.id.0).collect();
        assert_eq!(order, [cut, clear, other], "the merged ones are together");
        assert_eq!((job.merges.len(), job.merges[0].order), (1, MergeOrder::Listed));

        assert!(open(&mut h.app, clear));
        let mut s = form(&h);
        assert_eq!((s.id, s.name.as_str(), s.rows.iter().all(|r| r.checked)), (Some(job.merges[0].id), job.merges[0].name.as_str(), true));
        s.order = 1;
        for (id, p) in commands(&s).unwrap() {
            h.app.session.execute(&id, &p).unwrap();
        }
        let merges = h.app.session.doc.routing.as_ref().unwrap().job.merges.clone();
        assert_eq!((merges.len(), merges[0].order), (1, MergeOrder::Shortest));
    }
}
