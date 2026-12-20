//! `cargo xtask cache-key`: the model cache's key names every crate the model is computed from.
//! The digest `crates/io/build.rs` computes (#7168) keys the cache by the source of the crates a
//! design's model is computed from, so every workspace crate `doc` is built from must be in
//! `crates/io/evaluation-crates.txt` — the file that build script reads — or an update that
//! changed one would open designs with the model the code before it computed. The file may name
//! none else: a listed crate no manifest reaches (or a line listed twice) is a crate the cache
//! keys for nothing.
//!
//! The walk is the one the list was written against: from `doc` through every `[dependencies]`
//! edge to a workspace crate (a path dependency named `solidcraft-`), the display crates aside
//! (the note in the file says why they compute no model). A dependency edge added in any app
//! manifest can break it; check.sh runs this on every check.

use std::collections::BTreeSet;
use std::path::Path;

/// The display crates are deliberately not keyed (the note in [`LIST`]): the cache holds the
/// kernel-encoded bodies and the placement shares, never a display plan.
const DISPLAY: [&str; 2] = ["viewport", "render"];

/// The list the build script keys, relative to the workspace root.
const LIST: &str = "crates/io/evaluation-crates.txt";

pub fn run(root: &Path) -> Result<(), String> {
    let read = |path: std::path::PathBuf| std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()));
    let text = read(root.join(LIST))?;
    let keyed: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).collect();
    let workspace = read(root.join("Cargo.toml"))?;
    // `solidcraft-geom = { path = "crates/geom" }`: a workspace crate's folder.
    let folder = |name: &str| {
        let prefix = format!("{name} = {{ path = \"crates/");
        workspace.lines().find_map(|l| l.strip_prefix(prefix.as_str())?.split('"').next().map(str::to_string))
    };
    let (mut todo, mut seen) = (vec!["doc".to_string()], BTreeSet::new());
    while let Some(krate) = todo.pop() {
        if DISPLAY.contains(&krate.as_str()) {
            continue;
        }
        if !seen.insert(krate.clone()) {
            continue;
        }
        if !keyed.contains(&krate.as_str()) {
            return Err(format!("crates/{krate} computes models: add it to {LIST}"));
        }
        let mut built_with = false;
        for line in read(root.join("crates").join(&krate).join("Cargo.toml"))?.lines() {
            if line.starts_with('[') {
                built_with = line.ends_with("dependencies]") && !line.contains("dev-dependencies");
            } else if built_with && let Some(dir) = line.split(" = ").next().filter(|n| n.starts_with("solidcraft-")).and_then(folder) {
                todo.push(dir);
            }
        }
    }
    if keyed.len() != seen.len() {
        return Err(format!("{LIST} keys {:?}, {:?} compute models: a listed crate nothing is built from has to go", keyed, seen));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::run;
    use std::fs;
    use std::path::PathBuf;

    /// A stand-in workspace under the system's temporary folder: `doc`, built with `geom` or not,
    /// and the list as given. Each test takes its own folder, removed once the check is read; the
    /// process's own id keeps two concurrent test runs from sharing folders.
    fn workspace(name: &str, list: &str, geom: bool) -> PathBuf {
        let root = std::env::temp_dir().join(format!("xtask-cache-key-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root); // A failed run's leftovers, cleaned before the check.
        fs::create_dir_all(root.join("crates").join("io")).unwrap();
        fs::create_dir_all(root.join("crates").join("doc")).unwrap();
        fs::write(root.join("Cargo.toml"), "[workspace]\nsolidcraft-doc = { path = \"crates/doc\" }\nsolidcraft-geom = { path = \"crates/geom\" }\n")
            .unwrap();
        fs::write(root.join("crates").join("io").join("evaluation-crates.txt"), list).unwrap();
        let deps = if geom { "solidcraft-geom = { path = \"../geom\" }\n" } else { "" };
        fs::write(root.join("crates").join("doc").join("Cargo.toml"), format!("[package]\nname = \"solidcraft-doc\"\n\n[dependencies]\n{deps}"))
            .unwrap();
        if geom {
            fs::create_dir_all(root.join("crates").join("geom")).unwrap();
            fs::write(root.join("crates").join("geom").join("Cargo.toml"), "[package]\nname = \"solidcraft-geom\"\n").unwrap();
        }
        root
    }

    /// The list matching the workspace passes: comment lines and a blank one aside, `doc` and the
    /// crate it is built with, and nothing else.
    #[test]
    fn the_list_matching_the_workspace_passes() {
        let root = workspace("passes", "# why each crate is here\n\ndoc\ngeom\n", true);
        run(&root).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    /// A dependency edge the list does not name: the error says which crate to add, and to which
    /// file — the walk reaches `geom` through doc's manifest, and the list holds neither.
    #[test]
    fn a_crate_the_walk_reaches_but_the_list_omits_is_refused() {
        let root = workspace("missing", "doc\n", true);
        assert_eq!(run(&root).unwrap_err(), "crates/geom computes models: add it to crates/io/evaluation-crates.txt");
        fs::remove_dir_all(&root).unwrap();
    }

    /// A listed crate nothing is built from, and the same line twice: both leave the counts
    /// disagreeing, and the error names both sets.
    #[test]
    fn a_crate_listed_with_nothing_to_reach_it_or_twice_is_refused() {
        let root = workspace("extra", "doc\ngeom\nviewport\n", true);
        let why = run(&root).unwrap_err();
        assert!(why.contains("a listed crate nothing is built from has to go"), "{why}");
        fs::remove_dir_all(&root).unwrap();
        let root = workspace("twice", "doc\ndoc\ngeom\n", true);
        let why = run(&root).unwrap_err();
        assert!(why.contains("compute models"), "{why}");
        fs::remove_dir_all(&root).unwrap();
    }
}
