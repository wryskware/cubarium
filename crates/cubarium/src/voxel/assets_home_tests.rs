//! ASSETS-HOME (Wrysk 2026-12-07: "make a rule that game is not allowed to import anything from
//! art/"): no path the game loads by default points into the workshop folder `art/`, and every
//! default asset folder is in the checkout and loads, so a missing tracked file fails here
//! instead of the app falling back to a cruder picture.
use std::path::{Path, PathBuf};

use super::buildings::BuildingsConfig;
use super::{FineConfig, FineRig, VoxelConfig};

fn root() -> PathBuf {
    crate::manifest_dir().join("../..")
}

/// Every string under `v` that reads as a path with an `art` component, by its key.
fn art_paths(v: &serde_json::Value, key: &str, out: &mut Vec<String>) {
    match v {
        serde_json::Value::String(s) => {
            if Path::new(s).components().any(|c| c.as_os_str() == "art") {
                out.push(format!("{key} = {s:?}"));
            }
        }
        serde_json::Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| art_paths(x, &format!("{key}[{i}]"), out)),
        serde_json::Value::Object(m) => m.iter().for_each(|(k, x)| art_paths(x, &if key.is_empty() { k.clone() } else { format!("{key}.{k}") }, out)),
        _ => {}
    }
}

fn offenders(what: &str, v: &impl serde::Serialize) -> Vec<String> {
    let mut out = Vec::new();
    art_paths(&serde_json::to_value(v).unwrap_or_else(|e| panic!("{what} serialises: {e}")), "", &mut out);
    out.into_iter().map(|o| format!("{what}: {o}")).collect()
}

/// The walk finds a path into art/ where one is, by its key (so the next test is not vacuous).
#[test]
fn the_walk_names_a_key_that_points_into_art() {
    let mut cfg = VoxelConfig::default();
    cfg.render.fine.models_dir = "x/art/gen/runs/m".into();
    cfg.render.buildings.models_dir = "assets/building-models".into();
    let found = offenders("fixture", &cfg);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("render.fine.models_dir"), "{found:?}");
}

/// The app's defaults (the voxel config's, the fine pass's with every rig entry, the buildings')
/// and every shipped `config/desktop/*.toml` read through the normal loader: no path into art/.
#[test]
fn no_default_or_shipped_config_path_points_into_art() {
    let mut bad = offenders("VoxelConfig::default()", &VoxelConfig::default());
    bad.extend(offenders("FineConfig::default()", &FineConfig::default()));
    bad.extend(offenders("FineConfig::default().rig_entries()", &FineConfig::default().rig_entries()));
    bad.extend(offenders("the rig entries with the colonists' bodies", &FineConfig { colonist_bodies: true, ..FineConfig::default() }.rig_entries()));
    bad.extend(offenders("BuildingsConfig::default()", &BuildingsConfig::default()));
    let mut shipped: Vec<PathBuf> = std::fs::read_dir(root().join("config/desktop")).expect("config/desktop")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    shipped.sort();
    assert!(!shipped.is_empty(), "no shipped desktop configs found");
    for path in &shipped {
        let cfg = super::load_config(path).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
        let name = path.strip_prefix(root()).unwrap_or(path).display().to_string();
        bad.extend(offenders(&name, &cfg));
        bad.extend(offenders(&format!("{name} rig entries"), &cfg.render.fine.rig_entries()));
    }
    assert!(bad.is_empty(), "paths the game would load from art/:\n{}", bad.join("\n"));
}

fn non_empty(dir: &Path) {
    let n = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).count();
    assert!(n > 0, "{} is empty", dir.display());
}

/// Every default asset folder exists under `assets/` and loads: each rig entry through the
/// normal loader with the clips its entry names (the bellwing's landing clips too), the fine
/// plant model, and the building models with every candidate.
#[test]
fn every_default_asset_folder_is_tracked_and_loads() {
    // BODY-DRAW: the colonists' bodies too, whose switch is off by default.
    let fine = FineConfig { colonist_bodies: true, ..FineConfig::default() };
    let entries = fine.rig_entries();
    assert!(!entries.is_empty(), "the defaults name rigs");
    assert!(entries.contains_key("colonist"), "the colonists' bodies have an entry");
    let mut rooted = FineConfig { enabled: true, ..fine.clone() };
    rooted.rig_dir = None;
    rooted.rigs = entries.iter().map(|(k, e)| {
        for d in std::iter::once(&e.dir).chain(e.age_stages.iter().map(|s| &s.dir)).chain(&e.bodies).filter(|d| !d.as_os_str().is_empty()) {
            assert!(d.starts_with("assets"), "rigs.{k}: {} is not under assets/", d.display());
            non_empty(&root().join(d));
        }
        let age_stages = e.age_stages.iter().map(|s| cubarium_voxel::registry::FineAgeStage { dir: root().join(&s.dir), from: s.from }).collect();
        let bodies = e.bodies.iter().map(|d| root().join(d)).collect();
        (k.clone(), FineRig { dir: root().join(&e.dir), age_stages, bodies, ..e.clone() })
    }).collect();
    for (name, loaded) in super::fine::load_rigs(&rooted, 0.125) {
        let l = loaded.unwrap_or_else(|e| panic!("rigs.{name} does not load: {e:#}"));
        let e = &entries[&name];
        for clip in [&e.walk_clip, &e.eat_clip, &e.rest_clip, &e.run_clip, &e.asleep_clip, &e.upright_clip] {
            assert!(clip.is_empty() || l.rig.clip(clip).is_some(), "rigs.{name}: no {clip:?} clip");
        }
        assert!(l.stages.len() == e.age_stages.len() && l.stage_errors.is_empty(), "rigs.{name}: the age-stage rigs: {:?}", l.stage_errors);
    }

    assert!(fine.models_dir.starts_with("assets"), "{}", fine.models_dir.display());
    non_empty(&root().join(&fine.models_dir));
    let plant = FineConfig { enabled: true, models_dir: root().join(&fine.models_dir), ..fine.clone() };
    assert!(super::fine::load_plant(&plant, false, 0.125).expect("the fine plant model loads").is_some());

    let b = BuildingsConfig::default();
    assert!(b.models_dir.starts_with("assets"), "{}", b.models_dir.display());
    let lib = super::buildings::load(&root().join(&b.models_dir), 0.125).expect("the building models load");
    assert!(lib.failed.is_empty(), "building candidates that did not load: {:?}", lib.failed);
    assert!(!lib.models.is_empty());
}

/// A quoted path into art/ on a line that is not a comment: a quote, then anything but a quote,
/// then `art/` at its start or after a `/` (`"art/..."`, `"../art/..."`, `"/home/.../art/..."`).
/// The Godot project's own `res://ui/neon/art/` is inside `game/` and fine.
fn quoted_art_path(line: &str) -> bool {
    let t = line.trim_start();
    if t.starts_with("//") || t.starts_with('#') {
        return false;
    }
    line.split('"').skip(1).any(|s| (s.starts_with("art/") || s.contains("/art/")) && !s.contains("res://ui/neon/art/"))
}

fn scan(dir: &Path, exts: &[&str], skip: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if skip.iter().any(|s| name == *s) || name.starts_with('.') || name.contains("test") {
            continue;
        }
        if p.is_dir() {
            scan(&p, exts, skip, out);
        } else if p.extension().is_some_and(|x| exts.iter().any(|e| x == *e)) {
            out.push(p);
        }
    }
}

/// The merge checks' grep, in the suite: no file the game or its launch is built from (the
/// crates' sources outside tests, `scripts/run-game.sh`, `scripts/build-godot-ext.sh`, the
/// Godot project) names a path into art/ as a string. A `.rs` file is read up to its
/// `#[cfg(test)] mod`.
#[test]
fn no_game_source_or_launch_script_names_a_path_into_art() {
    assert!(quoted_art_path(r#"    models_dir: "art/gen/runs/m".into(),"#) && quoted_art_path(r#"join("../../art/gen")"#));
    assert!(!quoted_art_path(r#"    // "art/gen/runs/m""#) && !quoted_art_path(r#"load("res://ui/neon/art/x.png")"#) && !quoted_art_path(r#""open {} (bake art/project.godot first)""#));
    let r = root();
    let mut files = Vec::new();
    for c in std::fs::read_dir(r.join("crates")).expect("crates").flatten() {
        scan(&c.path().join("src"), &["rs"], &["tests"], &mut files);
    }
    scan(&r.join("game"), &["gd", "tscn", "tres", "godot"], &["bin", "fonts", "tests"], &mut files);
    files.extend(["scripts/run-game.sh", "scripts/build-godot-ext.sh"].map(|f| r.join(f)));
    assert!(files.len() > 100, "the scan found only {} files", files.len());
    let mut bad = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if line.trim() == "#[cfg(test)]" && lines.get(i + 1).is_some_and(|n| n.trim_start().starts_with("mod ") && n.trim_end().ends_with('{')) {
                break;
            }
            if quoted_art_path(line) {
                bad.push(format!("{}:{}: {}", f.strip_prefix(&r).unwrap_or(f).display(), i + 1, line.trim()));
            }
        }
    }
    assert!(bad.is_empty(), "the game loads nothing from art/ (AGENTS.md); these name a path into it:\n{}", bad.join("\n"));
}
