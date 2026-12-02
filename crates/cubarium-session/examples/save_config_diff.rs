//! **What a save's configs hold that differs from today's defaults** (SAVE-CFG, 2026-12-01).
//! Read-only: it opens the three layer files of a save directory and writes nothing there.
//!
//! ```text
//! cargo run -p cubarium-session --example save_config_diff -- "SAVE_DIR" \
//!     [--config config/desktop/terrarium-512.toml --size 512,256,512 --terrain terrain-stack \
//!      --topology torus] [--layers] [--show SUBSTR]... [--out FILE]
//! ```
//!
//! For each layer (world, flora, fauna) it reads the saved config document and replays the
//! config half of that layer's load (`cubarium_voxel::snapshot::decode`,
//! `cubarium_voxel_flora::snapshot::decode_with`, `cubarium_voxel_fauna::snapshot::decode_over`):
//! the document over the code defaults (the flora's at the save's cell size, the fauna's renames
//! applied), then the retired defaults taken (`savedoc::take_snapshot_defaults` with the save's
//! `explicit_retired`). Every knob whose value after that load differs from the code default,
//! or from what the app's new-world picker would make today for the `--config`/`--size`/
//! `--terrain` spec, is printed as a Markdown row: the saved value (`absent` when the document
//! lacks it), the code default, the picker's value, whether a retired row moves it, and the
//! value in effect. A summary counts the knobs the save lacks.
//!
//! `--layers` also decodes the flora and fauna layers whole (not the world) and checks that
//! their loaded configs equal the replay, and prints the vine count. `--show SUBSTR` prints
//! every knob whose key contains `SUBSTR` (saved, code default, in effect), differing or not.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ciborium::Value;
use cubarium_session::WorldSpec;
use cubarium_voxel::savedoc;
use cubarium_voxel_fauna::FaunaConfig;
use cubarium_voxel_flora::FloraConfig;
use serde::Deserialize;

/// The fauna layer's renamed knobs, as `cubarium_voxel_fauna::snapshot::RENAMED_KNOBS`.
const FAUNA_RENAMED: &[(&str, &str)] = &[("uv", "nir"), ("lure_uv", "lure_nir"), ("uv_innate", "nir_innate")];

/// The head of every layer's named envelope: its config document and its explicit retired
/// paths. The layer's state is skipped unread.
#[derive(Deserialize)]
struct Head {
    #[serde(with = "cubarium_voxel::statecodec::bytes")]
    config: Vec<u8>,
    #[serde(default)]
    explicit_retired: Vec<String>,
}

fn head(file: &Path) -> Head {
    let raw = std::fs::read(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let bytes = cubarium_voxel::savefile::decompress(&raw).expect("the layer decompresses");
    let (h, _rest): (Head, &[u8]) =
        cubarium_voxel::statecodec::decode_prefix(&bytes).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    h
}

/// A CBOR tree flattened to `path -> leaf`, map keys by name and array elements by index,
/// with any key listed in `renames` read under its new name.
fn flatten(v: &Value, renames: &[(&str, &str)]) -> BTreeMap<String, Value> {
    fn walk(v: &Value, path: String, renames: &[(&str, &str)], out: &mut BTreeMap<String, Value>) {
        let join = |k: &str| if path.is_empty() { k.to_string() } else { format!("{path}.{k}") };
        match v {
            Value::Map(m) if !m.is_empty() => {
                for (k, child) in m {
                    let name = match k {
                        Value::Text(t) => renames.iter().find(|(old, _)| old == t).map_or(t.clone(), |(_, new)| new.to_string()),
                        Value::Integer(i) => i128::from(*i).to_string(),
                        other => format!("{other:?}"),
                    };
                    walk(child, join(&name), renames, out);
                }
            }
            Value::Array(a) if !a.is_empty() => {
                for (i, child) in a.iter().enumerate() {
                    walk(child, join(&i.to_string()), renames, out);
                }
            }
            leaf => {
                out.insert(path, leaf.clone());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(v, String::new(), renames, &mut out);
    out
}

fn tree<T: serde::Serialize>(cfg: &T) -> BTreeMap<String, Value> {
    let doc = savedoc::to_doc(cfg);
    flatten(&ciborium::from_reader(&doc[..]).expect("a config document reads"), &[])
}

/// Two leaves equal, floats to a relative 1e-9 (a cell-size rescale may round differently).
fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    let num = |v: &Value| match v {
        Value::Float(f) => Some(*f),
        Value::Integer(i) => Some(i128::from(*i) as f64),
        _ => None,
    };
    match (a, b) {
        (Some(a), Some(b)) => match (num(a), num(b)) {
            (Some(x), Some(y)) => x == y || (x - y).abs() <= 1e-9 * x.abs().max(y.abs()),
            _ => a == b,
        },
        (None, None) => true,
        _ => false,
    }
}

fn show(v: Option<&Value>) -> String {
    match v {
        None => "-".into(),
        Some(Value::Float(f)) => format!("{f}"),
        Some(Value::Integer(i)) => i128::from(*i).to_string(),
        Some(Value::Text(t)) => t.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Null) => "none".into(),
        Some(Value::Map(_)) => "{}".into(),
        Some(Value::Array(_)) => "[]".into(),
        Some(other) => format!("{other:?}"),
    }
}

/// One knob's row.
#[derive(Debug, PartialEq)]
struct Row {
    key: String,
    saved: Option<Value>,
    default: Option<Value>,
    picker: Option<Value>,
    moved: bool,
    effect: Option<Value>,
}

/// The diff of one layer: every knob whose loaded value differs from the code default or
/// from the picker's, and the paths the saved document lacks (with the code default they
/// loaded at).
struct LayerDiff {
    rows: Vec<Row>,
    lacking: Vec<String>,
}

fn diff_layer(
    prefix: &str,
    saved: &BTreeMap<String, Value>,
    loaded: &BTreeMap<String, Value>,
    default: &BTreeMap<String, Value>,
    picker: &BTreeMap<String, Value>,
    moved: &[String],
) -> LayerDiff {
    let mut keys: Vec<&String> = loaded.keys().chain(default.keys()).chain(picker.keys()).collect();
    keys.sort();
    keys.dedup();
    let mut rows = Vec::new();
    let mut lacking = Vec::new();
    for k in keys {
        let full = format!("{prefix}.{k}");
        if loaded.contains_key(k) && !saved.contains_key(k) {
            lacking.push(full.clone());
        }
        let effect = loaded.get(k);
        if same(effect, default.get(k)) && same(effect, picker.get(k)) {
            continue;
        }
        rows.push(Row {
            key: full.clone(),
            saved: saved.get(k).cloned(),
            default: default.get(k).cloned(),
            picker: picker.get(k).cloned(),
            moved: moved.iter().any(|m| m.trim_matches('`') == full || m.trim_matches('`') == *k),
            effect: effect.cloned(),
        });
    }
    LayerDiff { rows, lacking }
}

struct Args {
    dir: PathBuf,
    spec: WorldSpec,
    layers: bool,
    show: Vec<String>,
    out: Option<PathBuf>,
}

fn args() -> Args {
    let mut it = std::env::args().skip(1);
    let mut dir = None;
    let mut spec = WorldSpec::default();
    let mut layers = false;
    let mut out = None;
    let mut show = Vec::new();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => spec.config = Some(it.next().expect("--config FILE").into()),
            "--size" => {
                let v: Vec<u32> = it.next().expect("--size W,H,D").split(',').map(|s| s.parse().expect("a size")).collect();
                spec.size = Some([v[0], v[1], v[2]]);
            }
            "--terrain" => spec.terrain = Some(it.next().expect("--terrain NAME")),
            "--climate" => spec.climate = Some(it.next().expect("--climate NAME")),
            "--topology" => {
                spec.topology = Some(match it.next().expect("--topology ring|torus").as_str() {
                    "torus" => cubarium_voxel::Topology::Torus,
                    _ => cubarium_voxel::Topology::Ring,
                })
            }
            "--seed" => spec.seed = Some(it.next().expect("--seed N").parse().expect("a seed")),
            "--layers" => layers = true,
            "--show" => show.push(it.next().expect("--show SUBSTR")),
            "--out" => out = Some(it.next().expect("--out FILE").into()),
            other if dir.is_none() => dir = Some(PathBuf::from(other)),
            other => panic!("unknown argument {other}"),
        }
    }
    Args { dir: dir.expect("a save directory"), spec, layers, show, out }
}

/// The newest `world-N.voxel` in `dir` and its tick.
fn newest(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .expect("the save directory reads")
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            name.strip_prefix("world-")?.strip_suffix(".voxel")?.parse::<u64>().ok()
        })
        .max()
        .expect("a world-N.voxel")
}

fn main() {
    let a = args();
    let tick = newest(&a.dir);
    let file = |layer: &str, ext: &str| a.dir.join(format!("{layer}-{tick}.{ext}"));
    let picker = a.spec.sim_params().expect("the world spec resolves");
    let picker = picker.resolve_sets(&[]).expect("the spec's parameter set resolves");

    let mut report = String::new();
    let mut summary = String::new();
    let show_keys = |prefix: &str, saved: &BTreeMap<String, Value>, loaded: &BTreeMap<String, Value>, default: &BTreeMap<String, Value>| {
        for (k, v) in loaded {
            let full = format!("{prefix}.{k}");
            if a.show.iter().any(|s| full.contains(s.as_str())) {
                println!("show {full}: saved {} default {} in effect {}", show(saved.get(k)), show(default.get(k)), show(Some(v)));
            }
        }
    };
    let mut emit = |name: &str, d: LayerDiff, moved: &[savedoc::Moved], ignored: &[String]| {
        report.push_str(&format!(
            "\n## {name}\n\n| key | saved | code default | picker today | retired row moves it | in effect |\n|---|---|---|---|---|---|\n"
        ));
        for r in &d.rows {
            report.push_str(&format!(
                "| `{}` | {} | {} | {} | {} | {} |\n",
                r.key,
                r.saved.as_ref().map_or("absent".into(), |v| show(Some(v))),
                show(r.default.as_ref()),
                show(r.picker.as_ref()),
                if r.moved { "yes" } else { "no" },
                show(r.effect.as_ref()),
            ));
        }
        report.push_str(&format!("\nKnobs the save lacks ({}), loaded at the code default:\n", d.lacking.len()));
        for k in &d.lacking {
            report.push_str(&format!("- `{k}`\n"));
        }
        summary.push_str(&format!(
            "{name}: {} rows differ, {} knobs absent from the save, {} moved by retired rows, {} saved knobs this build ignores\n",
            d.rows.len(),
            d.lacking.len(),
            moved.len(),
            ignored.len()
        ));
        for m in moved {
            summary.push_str(&format!("  moved {} {} -> {}\n", m.path, m.old, m.new));
        }
        for i in ignored {
            summary.push_str(&format!("  ignored {i}\n"));
        }
    };

    // The world: the document over `Config::default()` with its skipped fields, then the
    // retired defaults (`cubarium_voxel::snapshot::decode`).
    let w = head(&file("world", "voxel"));
    let defaults = cubarium_voxel::Config::default();
    let (cfg, ignored) = savedoc::from_doc_skipping(&w.config, &defaults, cubarium_voxel::config::SKIPPED_FIELDS).unwrap();
    let (world_cfg, moved) =
        savedoc::take_snapshot_defaults(cfg, &defaults, cubarium_voxel::registry::world(), &w.explicit_retired).unwrap();
    let saved = flatten(&ciborium::from_reader(&w.config[..]).unwrap(), &[]);
    let names: Vec<String> = moved.iter().map(|m| m.path.clone()).collect();
    show_keys("world", &saved, &tree(&world_cfg), &tree(&defaults));
    let d = diff_layer("world", &saved, &tree(&world_cfg), &tree(&defaults), &tree(&picker.world), &names);
    emit("world", d, &moved, &ignored);

    // The flora: over the defaults at the save's cell size.
    let f = head(&file("flora", "bin"));
    let voxel_m = savedoc::field_f64(&f.config, "voxel_m").unwrap_or(FloraConfig::default().voxel_m);
    let base = FloraConfig::default().rescaled_to(voxel_m);
    let (cfg, ignored) = savedoc::from_doc(&f.config, &base).unwrap();
    let (flora_cfg, moved) =
        savedoc::take_snapshot_defaults(cfg, &base, cubarium_voxel_flora::registry(), &f.explicit_retired).unwrap();
    let saved = flatten(&ciborium::from_reader(&f.config[..]).unwrap(), &[]);
    let names: Vec<String> = moved.iter().map(|m| m.path.clone()).collect();
    show_keys("flora", &saved, &tree(&flora_cfg), &tree(&base));
    let d = diff_layer("flora", &saved, &tree(&flora_cfg), &tree(&base), &tree(&picker.flora_for_world()), &names);
    emit("flora", d, &moved, &ignored);

    // The fauna: over the defaults with the renames.
    let n = head(&file("fauna", "bin"));
    let base = FaunaConfig::default();
    let (cfg, ignored) = savedoc::from_doc_renamed(&n.config, &base, FAUNA_RENAMED).unwrap();
    let (fauna_cfg, moved) =
        savedoc::take_snapshot_defaults(cfg, &base, cubarium_voxel_fauna::registry(), &n.explicit_retired).unwrap();
    let saved = flatten(&ciborium::from_reader(&n.config[..]).unwrap(), FAUNA_RENAMED);
    let names: Vec<String> = moved.iter().map(|m| m.path.clone()).collect();
    show_keys("fauna", &saved, &tree(&fauna_cfg), &tree(&base));
    let d = diff_layer("fauna", &saved, &tree(&fauna_cfg), &tree(&base), &tree(&picker.fauna), &names);
    emit("fauna", d, &moved, &ignored);

    if a.layers {
        let flora = cubarium_voxel_flora::snapshot::decode(&std::fs::read(file("flora", "bin")).unwrap()).expect("flora loads");
        let same_flora = savedoc::to_doc(flora.config()) == savedoc::to_doc(&flora_cfg);
        let view = flora.view();
        summary.push_str(&format!(
            "layers: flora config after a real load equals the replay: {same_flora}; vines {}, vine faces {}\n",
            view.cover.vines().len(),
            view.cover.face_count()
        ));
        drop(flora);
        let fauna = cubarium_voxel_sim::saved::decode_fauna(&std::fs::read(file("fauna", "bin")).unwrap()).expect("fauna loads");
        let same_fauna = savedoc::to_doc(fauna.config()) == savedoc::to_doc(&fauna_cfg);
        summary.push_str(&format!("layers: fauna config after a real load equals the replay: {same_fauna}\n"));
    }

    print!("{summary}");
    let text = format!("# Save config diff: {}\n\n```\n{summary}```\n{report}", a.dir.display());
    match a.out {
        Some(p) => std::fs::write(&p, text).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
        None => print!("{report}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, Value)]) -> Value {
        Value::Map(pairs.iter().map(|(k, v)| (Value::Text((*k).into()), v.clone())).collect())
    }

    /// A hand-worked toy: the save holds `rate` 0.25 (default 0.5), lacks `cap`, holds `seed`
    /// 7 where the picker makes 7 and the code default is 1, and an old name `uv` for `nir`.
    #[test]
    fn the_diff_lists_held_old_values_and_lacking_knobs() {
        let saved = flatten(
            &map(&[("rate", Value::Float(0.25)), ("seed", Value::Integer(7.into())), ("uv", Value::Bool(true))]),
            &[("uv", "nir")],
        );
        assert!(saved.contains_key("nir") && !saved.contains_key("uv"), "the old name reads as the new");
        let loaded = flatten(
            &map(&[
                ("rate", Value::Float(0.25)),
                ("cap", Value::Float(2.0)),
                ("seed", Value::Integer(7.into())),
                ("nir", Value::Bool(true)),
            ]),
            &[],
        );
        let default = flatten(
            &map(&[
                ("rate", Value::Float(0.5)),
                ("cap", Value::Float(2.0)),
                ("seed", Value::Integer(1.into())),
                ("nir", Value::Bool(true)),
            ]),
            &[],
        );
        let mut picker = default.clone();
        picker.insert("seed".into(), Value::Integer(7.into()));
        let d = diff_layer("toy", &saved, &loaded, &default, &picker, &[]);
        assert_eq!(d.lacking, vec!["toy.cap".to_string()]);
        let keys: Vec<&str> = d.rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, vec!["toy.rate", "toy.seed"], "cap and nir equal both baselines");
        assert_eq!(d.rows[0].saved, Some(Value::Float(0.25)));
        assert_eq!(d.rows[0].default, Some(Value::Float(0.5)));
        assert!(!d.rows[0].moved);
    }

    /// A knob a retired row moved is marked, and its effect equal to both baselines drops it.
    #[test]
    fn a_moved_knob_at_the_new_default_is_not_a_row() {
        let saved = flatten(&map(&[("rate", Value::Float(0.25))]), &[]);
        let now = flatten(&map(&[("rate", Value::Float(0.5))]), &[]);
        let d = diff_layer("toy", &saved, &now, &now, &now, &["toy.rate".into()]);
        assert!(d.rows.is_empty() && d.lacking.is_empty());
        let picker = flatten(&map(&[("rate", Value::Float(0.75))]), &[]);
        let d = diff_layer("toy", &saved, &now, &now, &picker, &["toy.rate".into()]);
        assert_eq!(d.rows.len(), 1);
        assert!(d.rows[0].moved);
    }

    #[test]
    fn floats_compare_to_a_relative_tolerance() {
        assert!(same(Some(&Value::Float(0.1 + 0.2)), Some(&Value::Float(0.3))));
        assert!(!same(Some(&Value::Float(0.3)), Some(&Value::Float(0.31))));
        assert!(same(Some(&Value::Integer(2.into())), Some(&Value::Float(2.0))));
        assert!(!same(None, Some(&Value::Float(0.0))));
    }
}
