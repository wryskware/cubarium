//! **Stage A `eco_lint` CLI**: prints the reproducible ecology audit tables (§1.1–§1.7)
//! for code defaults, a preset TOML, or a saved world directory, plus preset override
//! provenance (`provenance=FILE`).
//!
//! Usage:
//!   eco_lint [config=FILE] [save=DIR] [set=PATH=VALUE ...] [json]
//!   eco_lint provenance=FILE [compare=FILE2]
//!   eco_lint blueprint [baseline=FILE] [p1=F] [p2=F] [p3=F] [out=DIR]
//!   eco_lint pacing [baseline=FILE] [out=DIR]

use std::collections::BTreeMap;
use std::path::PathBuf;

use cubarium_voxel_sim::params::Params;
use cubarium_webmodel::blueprint::{self, BlueprintSetting, PacingSetting};
use cubarium_webmodel::fauna::config;
use cubarium_webmodel::lint::{
    self, OverrideKind, audit_params, audit_resolved, display_founder, format_text, load_save,
    preset_provenance,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!(
            "Usage:\n  eco_lint [config=FILE] [save=DIR] [set=PATH=VALUE ...] [json]\n  eco_lint provenance=FILE [compare=FILE2]\n  eco_lint blueprint [baseline=FILE] [p1=F] [p2=F] [p3=F] [out=DIR]\n  eco_lint pacing [baseline=FILE] [out=DIR]"
        );
        return;
    }

    if args.iter().any(|a| a == "blueprint") {
        run_blueprint(&args);
        return;
    }
    if args.iter().any(|a| a == "pacing") {
        run_pacing(&args);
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

fn load_baseline_512(args: &[String]) -> (Params, cubarium_webmodel::lint::AuditReport, Vec<(String, f64)>) {
    let (base_params, base_label) = if let Some(path) = arg(args, "baseline=") {
        (
            config::load(&PathBuf::from(&path), &[]).unwrap_or_else(|e| die(&e)),
            format!("{path} (512x512)"),
        )
    } else {
        (Params::defaults(), "code defaults (512x512)".to_string())
    };
    let mut base_512 = base_params.clone();
    base_512.world.width = 512;
    base_512.world.height = 256;
    base_512.world.depth = 512;
    base_512.world.voxel_m = 0.125;
    let today = audit_params(&base_512, base_label);
    let today_bites: Vec<(String, f64)> = lint::body_founders()
        .into_iter()
        .map(|f| {
            (
                display_founder(f).to_string(),
                base_params.fauna.founder(f).gut.bite_per_body_s,
            )
        })
        .collect();
    (base_params, today, today_bites)
}

fn run_blueprint(args: &[String]) {
    let (_base_params, today, today_bites) = load_baseline_512(args);

    let parse_p = |prefix: &str, s: BlueprintSetting| {
        arg(args, prefix)
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or_else(|| s.default_p_world())
    };
    let p1 = parse_p("p1=", BlueprintSetting::FixedStatusQuo);
    let p2 = parse_p("p2=", BlueprintSetting::Unified365x);
    let p3 = parse_p("p3=", BlueprintSetting::Unified876x);

    let r1 = blueprint::audit_setting(BlueprintSetting::FixedStatusQuo, p1);
    let r2 = blueprint::audit_setting(BlueprintSetting::Unified365x, p2);
    let r3 = blueprint::audit_setting(BlueprintSetting::Unified876x, p3);
    let r2_earth1x = blueprint::audit_setting(BlueprintSetting::Unified365x, 1.0);

    let cmp = blueprint::render_comparison(&today, &r1, &r2, &r3, &r2_earth1x, &today_bites);
    print!("{cmp}");

    if let Some(out_dir) = arg(args, "out=") {
        let dir = PathBuf::from(&out_dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| die(&format!("mkdir {}: {e}", dir.display())));
        let write = |name: &str, content: &str| {
            let p = dir.join(name);
            std::fs::write(&p, content).unwrap_or_else(|e| die(&format!("write {}: {e}", p.display())));
        };
        write("comparison.txt", &cmp);
        write("s1-fixed-status-quo.txt", &format_text(&r1));
        write("s2-unified-365x.txt", &format_text(&r2));
        write("s3-unified-876x.txt", &format_text(&r3));
        eprintln!("Wrote Stage B lint reports to {}", dir.display());
    } else {
        println!("\n{}", format_text(&r1));
        println!("\n{}", format_text(&r2));
        println!("\n{}", format_text(&r3));
    }
}

fn run_pacing(args: &[String]) {
    let (_base_params, today, today_bites) = load_baseline_512(args);
    let r2 = blueprint::audit_pacing(
        PacingSetting::Pure120x,
        PacingSetting::Pure120x.default_p_world(),
    );
    let r1 = blueprint::audit_pacing(
        PacingSetting::Balanced360x,
        PacingSetting::Balanced360x.default_p_world(),
    );
    let r3 = blueprint::audit_pacing(
        PacingSetting::FastSitting720x,
        PacingSetting::FastSitting720x.default_p_world(),
    );
    let r4 = blueprint::audit_pacing(
        PacingSetting::BioYear8h,
        PacingSetting::BioYear8h.default_p_world(),
    );
    let r5 = blueprint::audit_pacing(
        PacingSetting::BioYear6h,
        PacingSetting::BioYear6h.default_p_world(),
    );
    let cmp = blueprint::render_pacing_comparison(&today, &r2, &r1, &r3, &r4, &r5, &today_bites);
    print!("{cmp}");

    if let Some(out_dir) = arg(args, "out=") {
        let dir = PathBuf::from(&out_dir);
        std::fs::create_dir_all(&dir)
            .unwrap_or_else(|e| die(&format!("mkdir {}: {e}", dir.display())));
        let write = |name: &str, content: &str| {
            let p = dir.join(name);
            std::fs::write(&p, content)
                .unwrap_or_else(|e| die(&format!("write {}: {e}", p.display())));
        };
        write("pacing-comparison.txt", &cmp);
        write("p2-pure-120x.txt", &format_text(&r2));
        write("p1-balanced-360x.txt", &format_text(&r1));
        write("p3-fast-sitting-720x.txt", &format_text(&r3));
        write("p4-bio-year-8h.txt", &format_text(&r4));
        write("p5-bio-year-6h.txt", &format_text(&r5));
        eprintln!("Wrote 12-minute pacing reports to {}", dir.display());
    } else {
        println!("\n{}", format_text(&r2));
        println!("\n{}", format_text(&r1));
        println!("\n{}", format_text(&r3));
        println!("\n{}", format_text(&r4));
        println!("\n{}", format_text(&r5));
    }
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
