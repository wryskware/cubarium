//! BUILD-QUICK-TESTS: `Registry::get_in` / `apply_in` (the halves the spec now calls on a
//! config serialized once) answer exactly as `get` / `apply` do on the struct, errors
//! included, for a real table. Included by path from each table-owning crate's registry
//! tests.
#![allow(dead_code)]

use cubarium_voxel::registry::{Registry, from_value, to_value};
use serde::Serialize;
use serde::de::DeserializeOwned;
use toml::Value;

/// `apply`'s answer read the slow way and the split way must match: the error strings, or
/// the resulting config (compared serialized).
fn same_apply<T: Serialize + DeserializeOwned + Clone>(reg: &Registry, cfg: &T, sets: &[(String, Value)]) -> Result<(), String> {
    let mut whole = cfg.clone();
    let slow = reg.apply(&mut whole, sets).map(|()| to_value(&whole).expect("toml"));
    let mut tree = to_value(cfg).expect("toml");
    let split = reg
        .apply_in(&mut tree, sets)
        .and_then(|()| from_value::<T>(tree))
        .map(|c| to_value(&c).expect("toml"));
    if slow == split {
        Ok(())
    } else {
        Err(format!("{sets:?}: apply gave {slow:?}, apply_in then from_value gave {split:?}"))
    }
}

/// For a spread of the table's numbers (about `samples` leaves evenly spaced, the first and the last,
/// and every row written without a `*`) and for paths that do not exist: `get_in` on the
/// serialized config equals `get` on the struct, and a set of another valid value, of a
/// value below the row's range, of NaN, of a string (the struct refuses it, the range
/// check cannot), and of two leaves at once with the second out of range, answers the same
/// through `apply_in` as through `apply`. Returns how many paths were checked.
pub fn get_in_and_apply_in_agree<T: Serialize + DeserializeOwned + Clone>(reg: &Registry, cfg: &T, samples: usize) -> usize {
    let tree = to_value(cfg).expect("toml");
    let leaves = reg.typed_leaves(&tree);
    let stride = (leaves.len() / samples.max(1)).max(1);
    let root = reg.root();
    let mut failures = Vec::new();
    let mut checked = 0;

    let mut paths: Vec<String> = leaves
        .iter()
        .enumerate()
        .filter(|(i, _)| i % stride == 0 || *i + 1 == leaves.len())
        .map(|(_, (p, _, _))| p.clone())
        .collect();
    paths.extend(reg.rows().iter().filter(|r| !r.path.contains('*')).map(|r| r.path.clone()));
    paths.extend([
        format!("{root}.no_such_field"),
        format!("{root}.no.such.path"),
        "not_this_root.x".to_string(),
        root.to_string(),
    ]);
    for p in &paths {
        checked += 1;
        let slow = reg.get(cfg, p);
        let split = reg.get_in(&tree, p);
        if slow != split {
            failures.push(format!("get `{p}`: {slow:?} against get_in {split:?}"));
        }
    }

    let picked: Vec<&(String, f64, bool)> = leaves
        .iter()
        .enumerate()
        .filter(|(i, _)| i % stride == 0 || *i + 1 == leaves.len())
        .map(|(_, l)| l)
        .collect();
    let number = |x: f64, whole: bool| if whole { Value::Integer(x as i64) } else { Value::Float(x) };
    for (k, (path, v, whole)) in picked.iter().enumerate() {
        let Some(row) = reg.row_for(path) else {
            failures.push(format!("no row for `{path}`"));
            continue;
        };
        let mut sets: Vec<Vec<(String, Value)>> = Vec::new();
        for x in [v + 1.0, v - 1.0, v * 0.5] {
            let x = if *whole { x.round() } else { x };
            if x != *v && row.range.contains(x) {
                sets.push(vec![(path.clone(), number(x, *whole))]);
                break;
            }
        }
        if row.range.lo.is_finite() {
            sets.push(vec![(path.clone(), number(row.range.lo - 1.0, *whole))]);
        }
        if !whole {
            sets.push(vec![(path.clone(), Value::Float(f64::NAN))]);
        }
        sets.push(vec![(path.clone(), Value::String("not a number".to_string()))]);
        if let Some((other, ov, ow)) = picked.get(k + 1) {
            if let Some(orow) = reg.row_for(other).filter(|r| r.range.lo.is_finite()) {
                let _ = ov;
                sets.push(vec![
                    (path.clone(), number(*v, *whole)),
                    (other.clone(), number(orow.range.lo - 1.0, *ow)),
                ]);
            }
        }
        for s in &sets {
            checked += 1;
            if let Err(e) = same_apply(reg, cfg, s) {
                failures.push(e);
            }
        }
    }
    for p in [format!("{root}.no_such_field"), "not_this_root.x".to_string()] {
        checked += 1;
        if let Err(e) = same_apply(reg, cfg, &[(p, Value::Float(1.0))]) {
            failures.push(e);
        }
    }
    assert!(failures.is_empty(), "{} disagreements:\n{}", failures.len(), failures.join("\n"));
    checked
}
