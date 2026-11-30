//! The registry's generic spec (package R1, `design/ecology-parameter-registry-2026-09-28.md`),
//! shared by every crate that owns a table: each crate's `tests/registry.rs` includes this
//! file by path and runs it over its own default config.
//!
//! The struct's own values are read through **serde_json**, not through the registry's
//! TOML path, so "get equals the struct value" is checked against an independent
//! serialization.
#![allow(dead_code)]

use std::collections::HashMap;

use cubarium_voxel::registry::{Range, Registry, to_value};
use serde::Serialize;
use serde::de::DeserializeOwned;
use toml::Value;

/// Every numeric leaf of `cfg` as serde_json writes it: `root.a.0.b` (indices, not names).
pub fn json_leaves<T: Serialize>(root: &str, cfg: &T) -> Vec<(String, f64)> {
    fn walk(path: String, v: &serde_json::Value, out: &mut Vec<(String, f64)>) {
        match v {
            serde_json::Value::Number(n) => out.push((path, n.as_f64().expect("a number"))),
            serde_json::Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    walk(format!("{path}.{i}"), x, out);
                }
            }
            serde_json::Value::Object(o) => {
                for (k, x) in o {
                    walk(format!("{path}.{k}"), x, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(root.to_string(), &serde_json::to_value(cfg).expect("json"), &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The numeric leaves outside the registry's opaque subtrees.
fn registered_leaves<T: Serialize>(reg: &Registry, cfg: &T) -> Vec<(String, f64)> {
    json_leaves(reg.root(), cfg)
        .into_iter()
        .filter(|(p, _)| !reg.is_opaque(p))
        .collect()
}

/// **Test 1, coverage**: every numeric leaf of every config in `cfgs` (recursively, into
/// the per-lineage and per-species tables) has a row, and every row that is not marked
/// optional matches a leaf of at least one of them.
///
/// Each config is serialized once, and a leaf is matched only against the rows that could
/// match it (the same number of segments and the same last one, or a last `*`): asking
/// every row of every leaf was rows x leaves (6,212 x 7,956 in the fauna's table).
pub fn coverage<T: Serialize>(reg: &Registry, cfgs: &[&T]) {
    let mut failures = Vec::new();
    let mut leaves = Vec::new();
    let mut trees = Vec::new();
    for cfg in cfgs {
        leaves.extend(registered_leaves(reg, *cfg));
        // serde_json writes an infinity as null, so the TOML walk's leaves are added: a
        // stage threshold of `inf` is still a number that needs a row.
        let tree = to_value(*cfg).expect("toml");
        leaves.extend(reg.numeric_leaves(&tree));
        trees.push(tree);
    }
    // A row matches a path segment by segment (`Row::matches`), so only rows of its length
    // whose last segment is its own or `*` can.
    let mut by_last: HashMap<(usize, &str), Vec<usize>> = HashMap::new();
    let mut by_star: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, row) in reg.rows().iter().enumerate() {
        let n = row.path.split('.').count();
        match row.path.rsplit('.').next() {
            Some("*") => by_star.entry(n).or_default().push(i),
            Some(last) => by_last.entry((n, last)).or_default().push(i),
            None => {}
        }
    }
    let mut hit = vec![false; reg.rows().len()];
    for (path, _) in &leaves {
        if reg.row_for(path).is_none() {
            failures.push(format!("no row for `{}`", reg.display(path)));
        }
        for p in [path.clone(), reg.display(path)] {
            let n = p.split('.').count();
            let last = p.rsplit('.').next().unwrap_or("");
            let candidates = by_last.get(&(n, last)).into_iter().chain(by_star.get(&n)).flatten();
            for &i in candidates {
                if !hit[i] && reg.rows()[i].matches(&p) {
                    hit[i] = true;
                }
            }
        }
    }
    for (row, &hit) in reg.rows().iter().zip(&hit) {
        // A mode row names a string leaf (`world.founding.water_preroll`), not a number.
        let named = || !row.path.contains('*') && trees.iter().any(|t| reg.get_in(t, &row.path).is_ok());
        if !hit && !row.optional && !named() {
            failures.push(format!("row `{}` matches no field", row.path));
        }
        assert!(
            row.path.starts_with(&format!("{}.", reg.root())),
            "row `{}` is not under `{}`",
            row.path,
            reg.root()
        );
    }
    failures.sort();
    failures.dedup();
    assert!(
        failures.is_empty(),
        "{} coverage failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A value inside `range`, different from `v`, whole if `whole`.
fn another_inside(range: &Range, v: f64, whole: bool) -> Option<f64> {
    let mut tries = vec![v + 1.0, v - 1.0, v * 0.5, v * 1.5, v * 0.99, v * 1.01];
    if range.lo.is_finite() && range.hi.is_finite() {
        tries.push((range.lo + range.hi) / 2.0);
        tries.push(range.lo + (range.hi - range.lo) * 0.25);
    }
    if range.lo.is_finite() {
        tries.push(range.lo + 1.0);
        tries.push(range.lo + 1e-3);
    }
    tries
        .into_iter()
        .map(|x| if whole { x.round() } else { x })
        .find(|x| *x != v && range.contains(*x))
}

/// One leaf's set in [`round_trip`]: its place in the leaf list, its path as shown, and
/// the other value it is set to.
struct Move {
    at: usize,
    shown: String,
    value: Value,
    next: f64,
}

/// **Test 2, round trip**: for every leaf, `get` on the defaults equals the struct's value
/// (read through serde_json); `set` to another valid value, then `get`, returns it, and
/// no other leaf moved.
///
/// A set per leaf, each followed by a read of every leaf, was quadratic in the leaves
/// (3,978 in the fauna's table). The sets are made in batches instead, two for each bit of
/// a leaf's place in the list (the leaves whose bit is 1, then those whose bit is 0): for
/// any two leaves some batch sets the first and not the second, so a set that moves
/// another leaf is still seen, in 2 log2(n) batches. A batch that fails is retried one set
/// at a time, to name the leaf.
pub fn round_trip<T: Serialize + DeserializeOwned + Clone>(reg: &Registry, cfg: &T) {
    let before = registered_leaves(reg, cfg);
    let tree = to_value(cfg).expect("toml");
    let mut failures = Vec::new();
    let mut moves = Vec::new();
    for (at, (path, v)) in before.iter().enumerate() {
        let shown = reg.display(path);
        let got = match reg.get_in(&tree, &shown) {
            Ok(got) => got,
            Err(e) => {
                failures.push(format!("get `{shown}`: {e}"));
                continue;
            }
        };
        let whole = matches!(got, Value::Integer(_));
        let got = got.as_float().or(got.as_integer().map(|i| i as f64));
        if got != Some(*v) {
            failures.push(format!("get `{shown}` = {got:?}, the struct holds {v}"));
        }
        let Some(row) = reg.row_for(path) else {
            failures.push(format!("no row for `{shown}`"));
            continue;
        };
        let Some(next) = another_inside(&row.range, *v, whole) else {
            failures.push(format!("`{shown}`: no other value inside {}", row.range));
            continue;
        };
        let value = if whole {
            Value::Integer(next as i64)
        } else {
            Value::Float(next)
        };
        moves.push(Move { at, shown, value, next });
    }
    let bits = usize::BITS - (moves.len().max(2) - 1).leading_zeros();
    for bit in 0..bits {
        for side in [1, 0] {
            let batch: Vec<&Move> = moves.iter().enumerate().filter(|(j, _)| (j >> bit) & 1 == side).map(|(_, m)| m).collect();
            if batch.is_empty() {
                continue;
            }
            let found = set_batch(reg, cfg, &before, &batch);
            if found.is_empty() {
                continue;
            }
            // Name the leaf: each set alone, as the batch's sets would be.
            let mut alone: Vec<String> = batch.iter().flat_map(|m| set_batch(reg, cfg, &before, &[m])).collect();
            if alone.is_empty() {
                alone = found;
            }
            failures.extend(alone);
        }
    }
    failures.sort();
    failures.dedup();
    assert!(
        failures.is_empty(),
        "{} round-trip failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// `batch`'s sets applied to `cfg` at once: what failed (each set's `get` must return its
/// value, and exactly the batch's leaves must have moved).
fn set_batch<T: Serialize + DeserializeOwned + Clone>(
    reg: &Registry,
    cfg: &T,
    before: &[(String, f64)],
    batch: &[&Move],
) -> Vec<String> {
    let name = || match batch {
        [m] => format!("set `{}` = {}", m.shown, m.next),
        _ => format!("a batch of {} sets from `{}`", batch.len(), batch[0].shown),
    };
    let sets: Vec<(String, Value)> = batch.iter().map(|m| (m.shown.clone(), m.value.clone())).collect();
    let mut moved = cfg.clone();
    if let Err(e) = reg.apply(&mut moved, &sets) {
        return vec![format!("{}: {e}", name())];
    }
    let mut failures = Vec::new();
    let tree = to_value(&moved).expect("toml");
    for m in batch {
        let got = reg.get_in(&tree, &m.shown).expect("a path just set");
        let got = got.as_float().or(got.as_integer().map(|i| i as f64));
        if got != Some(m.next) {
            failures.push(format!("set `{}` = {}, then get = {got:?}", m.shown, m.next));
        }
    }
    let after = registered_leaves(reg, &moved);
    let changed: Vec<usize> = (0..before.len().min(after.len()))
        .filter(|&i| before[i] != after[i])
        .collect();
    let set: Vec<usize> = batch.iter().map(|m| m.at).collect();
    if before.len() != after.len() || changed != set {
        let changed: Vec<&String> = changed.iter().map(|&i| &before[i].0).collect();
        failures.push(format!("{} changed {changed:?}", name()));
    }
    failures
}

/// A value just outside `range` on each finite side, NaN, and infinity unless the range
/// closes on it.
fn outside(range: &Range, whole: bool) -> Vec<f64> {
    let mut out = Vec::new();
    if range.lo.is_finite() {
        out.push(if range.lo_open {
            range.lo
        } else if whole {
            range.lo - 1.0
        } else {
            range.lo - range.lo.abs().max(1.0) * 1e-3
        });
    }
    if range.hi.is_finite() {
        out.push(if range.hi_open {
            range.hi
        } else if whole {
            range.hi + 1.0
        } else {
            range.hi + range.hi.abs().max(1.0) * 1e-3
        });
    }
    if !whole {
        out.push(f64::NAN);
        if !range.contains(f64::INFINITY) {
            out.push(f64::INFINITY);
        }
    }
    out
}

/// **Test 5, range**: for every leaf, a value outside its row's range is refused by
/// `set`, and the message names the path and the range.
///
/// The refusal comes before the struct sees the value ([`Registry::apply_in`]), so the
/// values are tried in one serialized copy of `cfg`, each put back after, rather than in
/// a fresh serialization of the whole config per value (quadratic in the leaves).
pub fn range_refusals<T: Serialize + DeserializeOwned + Clone>(reg: &Registry, cfg: &T) {
    let mut failures = Vec::new();
    let mut tree = to_value(cfg).expect("toml");
    let pristine = tree.clone();
    for (path, _) in registered_leaves(reg, cfg) {
        let shown = reg.display(&path);
        let Some(row) = reg.row_for(&path) else {
            failures.push(format!("no row for `{shown}`"));
            continue;
        };
        let old = match reg.get_in(&tree, &shown) {
            Ok(old) => old,
            Err(e) => {
                failures.push(format!("get `{shown}`: {e}"));
                continue;
            }
        };
        let whole = matches!(old, Value::Integer(_));
        for bad in outside(&row.range, whole) {
            let value = if whole {
                Value::Integer(bad as i64)
            } else {
                Value::Float(bad)
            };
            let refused = match reg.apply_in(&mut tree, &[(shown.clone(), value.clone())]) {
                Err(e) => Err(e),
                // Past the range check: what the struct makes of it is `set`'s answer.
                Ok(()) => reg.set(&mut cfg.clone(), &shown, value),
            };
            *leaf_mut(reg, &mut tree, &shown) = old.clone();
            match refused {
                Ok(()) => failures.push(format!("`{shown}` = {bad} accepted outside {}", row.range)),
                Err(e) => {
                    let range = row.range.to_string();
                    if !(e.contains(&shown) && e.contains(&range)) {
                        failures.push(format!(
                            "`{shown}` = {bad}: the refusal does not name the path and {range}: {e}"
                        ));
                    }
                }
            }
        }
    }
    assert!(tree == pristine, "every refused value was put back");
    assert!(
        failures.is_empty(),
        "{} range failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The leaf at `path` in a serialized config.
fn leaf_mut<'a>(reg: &Registry, tree: &'a mut Value, path: &str) -> &'a mut Value {
    let canon = reg.canonical(path);
    let mut node = tree;
    for seg in canon.split('.').skip(1) {
        node = match node {
            Value::Table(t) => t.get_mut(seg),
            Value::Array(a) => seg.parse::<usize>().ok().and_then(|i| a.get_mut(i)),
            _ => None,
        }
        .unwrap_or_else(|| panic!("`{path}` is in the config"));
    }
    node
}

/// An unknown path is refused by `set`, and the message names it.
pub fn unknown_paths_refused<T: Serialize + DeserializeOwned + Clone>(reg: &Registry, cfg: &T) {
    let root = reg.root();
    for path in [format!("{root}.no_such_field"), format!("{root}.no.such.path")] {
        let mut moved = cfg.clone();
        let e = reg
            .set(&mut moved, &path, toml::Value::Float(1.0))
            .expect_err("an unknown path was accepted");
        assert!(e.contains(&path), "{e}");
    }
}
