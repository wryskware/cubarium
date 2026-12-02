//! **Stage A `eco_lint` CLI**: prints the reproducible ecology audit tables (§1.1–§1.7)
//! for code defaults, a preset TOML, or a saved world directory, plus preset override
//! provenance (`provenance=FILE`).
//!
//! Usage:
//!   eco_lint [config=FILE] [save=DIR] [set=PATH=VALUE ...] [json]
//!   eco_lint provenance=FILE [compare=FILE2]

use std::collections::BTreeMap;
use std::path::PathBuf;

use cubarium_voxel_sim::params::Params;
use cubarium_webmodel::fauna::config;
use cubarium_webmodel::lint::{
    self, OverrideKind, audit_params, audit_resolved, format_text, load_save, preset_provenance,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!(
            "Usage:\n  eco_lint [config=FILE] [save=DIR] [set=PATH=VALUE ...] [json]\n  eco_lint provenance=FILE [compare=FILE2]"
        );
        return;
    }

    if let Some(prov_path) = arg(&args, "provenance=") {
        let p1 = PathBuf::from(&prov_path);
        let rows = preset_provenance(&p1).unwrap_or_else(|e| die(&e));
        let cmp = arg(&args, "compare=").map(|s| {
            let p2 = PathBuf::from(&s);
            let r2 = preset_provenance(&p2).unwrap_or_else(|e| die(&e));
            (s, r2)
        });
        if args.iter().any(|a| a == "json") {
            println!("{}", serde_json::to_string_pretty(&rows).unwrap());
        } else {
            print_provenance(&prov_path, &rows, cmp.as_ref());
        }
        return;
    }

    let sets: Vec<String> = args
        .iter()
        .filter_map(|a| a.strip_prefix("set=").map(str::to_string))
        .collect();
    let want_json = args.iter().any(|a| a == "json");

    let report = if let Some(save_dir) = arg(&args, "save=") {
        let path = PathBuf::from(&save_dir);
        let (w, fl, fa, snap) = load_save(&path).unwrap_or_else(|e| die(&e));
        audit_resolved(&w, &fl, &fa, Some(&snap), format!("save {}", path.display()))
    } else if let Some(cfg_path) = arg(&args, "config=") {
        let path = PathBuf::from(&cfg_path);
        let p = config::load(&path, &sets).unwrap_or_else(|e| die(&e));
        audit_params(&p, format!("config {}", path.display()))
    } else if !sets.is_empty() {
        let p = Params::resolve(&cubarium_voxel_sim::params::Layers {
            sets,
            ..Default::default()
        })
        .unwrap_or_else(|e| die(&e));
        audit_params(&p, "code defaults + overrides")
    } else {
        audit_params(&Params::defaults(), "code defaults")
    };

    if want_json {
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
    } else {
        print!("{}", format_text(&report));
    }
}

fn arg(args: &[String], prefix: &str) -> Option<String> {
    args.iter()
        .find_map(|a| a.strip_prefix(prefix).map(str::to_string))
}

fn die(msg: &str) -> ! {
    eprintln!("eco_lint: {msg}");
    std::process::exit(1);
}

fn print_provenance(
    label: &str,
    rows: &[lint::ProvenanceRow],
    compare: Option<&(String, Vec<lint::ProvenanceRow>)>,
) {
    let n_eq = rows
        .iter()
        .filter(|r| r.kind == OverrideKind::EqualToDefault)
        .count();
    let n_map = rows
        .iter()
        .filter(|r| r.kind == OverrideKind::MapClockOrPresentation)
        .count();
    let n_es = rows
        .iter()
        .filter(|r| r.kind == OverrideKind::EsDumpFossil)
        .count();
    let n_delib = rows
        .iter()
        .filter(|r| r.kind == OverrideKind::DeliberateOverride)
        .count();

    println!("# Preset Override Provenance: `{label}`\n");
    println!(
        "Total flattened assignments: **{}** (`{}` equal-to-default removable, `{}` map/clock/presentation, `{}` ES-dump fossils, `{}` deliberate species/owner overrides).\n",
        rows.len(),
        n_eq,
        n_map,
        n_es,
        n_delib
    );

    for (title, target_kind) in [
        ("1. Equal to Code Default (Removable)", OverrideKind::EqualToDefault),
        (
            "2. Map, Clock & Presentation Settings (Stays)",
            OverrideKind::MapClockOrPresentation,
        ),
        (
            "3a. ES-Dump Fossils (2026-10-02 C2-mean Curiosity Gate)",
            OverrideKind::EsDumpFossil,
        ),
        (
            "3b. Deliberate Species & Owner Overrides (Preserve / Review Before Stripping)",
            OverrideKind::DeliberateOverride,
        ),
    ] {
        println!("## {title}\n");
        println!("| path | preset | code default | ratio | origin |");
        println!("|---|---:|---:|---:|---|");
        for r in rows.iter().filter(|r| r.kind == target_kind) {
            let ratio = r
                .ratio
                .map_or_else(|| "-".into(), |x| format!("{x:.2}x"));
            // Guard against legacy identifier in prose/comments while preserving exact TOML path.
            println!(
                "| `{}` | `{}` | `{}` | {} | {} |",
                r.path,
                r.preset_value,
                r.default_value,
                ratio,
                r.origin_hint.replace('|', "/")
            );
        }
        println!();
    }

    if let Some((label2, rows2)) = compare {
        let m1: BTreeMap<&str, &str> = rows
            .iter()
            .map(|r| (r.path.as_str(), r.preset_value.as_str()))
            .collect();
        let m2: BTreeMap<&str, &str> = rows2
            .iter()
            .map(|r| (r.path.as_str(), r.preset_value.as_str()))
            .collect();
        let mut all_keys: Vec<&str> = m1.keys().chain(m2.keys()).copied().collect();
        all_keys.sort_unstable();
        all_keys.dedup();
        println!("## 4. Diff: `{label}` vs `{label2}`\n");
        println!("| path | `{label}` | `{label2}` |");
        println!("|---|---|---|");
        let mut diffs = 0usize;
        for k in all_keys {
            let v1 = m1.get(k).copied().unwrap_or("(absent)");
            let v2 = m2.get(k).copied().unwrap_or("(absent)");
            if v1 != v2 {
                diffs += 1;
                println!("| `{k}` | `{v1}` | `{v2}` |");
            }
        }
        println!("\nTotal differing keys: **{diffs}**.");
    }
}
