//! The starter materials, machines and tools, as the files a new user gets. CAMCarve Vault keeps
//! copies of the same three files and checks its own starters against them, so a change here is a
//! change there too: run with `WRITE_STARTERS=1` to write them again, and copy them over.
#![allow(clippy::unwrap_used)]

use solidcraft_feature_routing::{ToolKind, starter, starter_machines, starter_materials};

fn same_as_file(name: &str, text: &str) {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name);
    if std::env::var_os("WRITE_STARTERS").is_some() {
        std::fs::write(&file, text).unwrap();
    }
    assert!(std::fs::read_to_string(&file).unwrap() == text, "{name} is no longer what the starter set writes");
}

#[test]
fn the_starters_are_the_files_the_vault_shares() {
    same_as_file("starter-materials.json", &starter_materials().to_text());
    same_as_file("starter-machines.json", &starter_machines().to_text());
    same_as_file("starter-tools.json", &starter().to_text());
}

/// A new user's tools belong to machines and materials they have: every row and number names a
/// starter and carries its id, the bits on the router and the laser on the laser.
#[test]
fn the_starter_tools_are_on_the_starter_machines_and_materials() {
    let (lib, machines, materials) = (starter(), starter_machines(), starter_materials());
    for name in &lib.machines {
        assert!(machines.machines.iter().any(|m| m.name == *name), "{name}");
    }
    for name in &lib.materials {
        assert!(materials.find(name).is_some(), "{name}");
    }
    for (_, t) in lib.tools() {
        let laser = t.geometry.kind == ToolKind::Laser;
        let on = |name: &str, id: Option<&str>| {
            let m = machines.machines.iter().find(|m| Some(m.id.as_str()) == id).unwrap_or_else(|| panic!("{}: {name} has no id", t.name));
            assert_eq!(m.name, name, "{}", t.name);
            assert_eq!((m.laser, m.spindle), (laser, !laser), "{} on {name}", t.name);
        };
        // The drag knife has no starter material to cut: card, vinyl and foam aren't starters.
        let no_material = t.geometry.kind == ToolKind::DragKnife;
        assert!((no_material || !t.cutting.is_empty()) && !t.numbers.is_empty(), "{}", t.name);
        for c in &t.cutting {
            on(&c.machine, c.machine_id.as_deref());
            assert_eq!(c.material_id.as_deref(), materials.find(&c.material).map(|m| m.id.as_str()), "{}: {}", t.name, c.material);
            assert!(c.material_id.is_some(), "{}: {}", t.name, c.material);
        }
        for n in &t.numbers {
            on(&n.machine, n.machine_id.as_deref());
        }
    }
}
