//! **Configs as named-field documents in saves** (SAVE-EXTENSIBLE, Wrysk 2026-10-08: "we need
//! to do a better job about changing save formats, or making them extensible").
//!
//! A saved layer has versioned state (named MessagePack via [`crate::statecodec`] for the
//! world, plants and animals) and, beside it, its config as a
//! self-describing document with every field named. The config is
//! read back over the code defaults, the way the TOML loader reads a config file over them
//! ([`crate::registry::Registry::apply_table`]):
//!
//! - a knob the save lacks takes its default: the base's value at that path, so a lineage's
//!   or a species' own default, not a generic one;
//! - a knob the save has and this build does not know is dropped, and named once on stderr
//!   ([`note_ignored`]);
//! - so **adding a knob needs no schema bump**. Changing what a knob *means* still does;
//! - **renaming a knob** needs none either: the layer lists the old name beside the new
//!   ([`from_doc_renamed`]), and a saved value under the old name lands in the new field.
//!
//! The overlay walks the two trees together: maps (structs) merge key by key, arrays of the
//! same length element by element, and anything else (a number, a string, an array of another
//! length, a `null`, an enum switched to another variant) is the saved value whole. A subtree
//! taken whole has no base to fill a missing field from; the struct's own `#[serde(default)]`
//! does it there.
//!
//! **Existing saves take new defaults** (SAVE-DEFAULTS, Wrysk 2026-11-30: "yes existing saves
//! take new defaults"): a save stores its whole config, so a knob the save never touched holds
//! the default it had when the save was written. A knob whose default changed lists the old
//! value on its registry row ([`crate::registry::Row::retired`]); a layer's decode then reads
//! a saved value equal to a retired default as the knob's current default
//! ([`take_new_defaults`], one log line per knob moved, [`note_moved`]). Any other saved value
//! is kept. A value someone set to exactly a retired default cannot be told from an untouched
//! one: it moves too. Map files and config TOMLs never come through here: what they name is
//! their author's choice and is kept.
//!
//! The document is CBOR (`ciborium`): self-describing like JSON, but it holds what a config
//! holds and JSON and TOML do not — an infinite float (a plant layer's open-ended
//! `height_m_max`), a `None` (TOML has no null, so it would come back as its default) and a
//! `u64` above `i64::MAX` (a drawn seed). It costs a few tens of kilobytes per save.

use anyhow::{Context, Result};
use ciborium::Value;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// `cfg` as a named-field CBOR document.
pub fn to_doc<T: Serialize>(cfg: &T) -> Vec<u8> {
    let mut out = Vec::new();
    ciborium::into_writer(cfg, &mut out).expect("a config always serializes to CBOR");
    out
}

/// A config read from a saved document over `base` (the code defaults), and the paths of the
/// saved knobs this build does not know (dropped).
pub fn from_doc<T: Serialize + DeserializeOwned>(doc: &[u8], base: &T) -> Result<(T, Vec<String>)> {
    from_doc_renamed(doc, base, &[])
}

/// [`from_doc`] for a layer whose knobs were renamed: `renames` lists `(old, new)` field
/// names. A saved field under `old` reads as `new` in any struct of the tree that has a `new`
/// field and was not saved with one too (a save that has both keeps `new`). Keep a rename
/// listed for as long as saves made before it should load.
pub fn from_doc_renamed<T: Serialize + DeserializeOwned>(
    doc: &[u8],
    base: &T,
    renames: &[(&str, &str)],
) -> Result<(T, Vec<String>)> {
    from_doc_full(doc, base, renames, &[])
}

/// [`from_doc`] for a config with **skipped fields**: a field written only when it is not
/// its default (`#[serde(skip_serializing_if = ...)]`, the world's `topology`, WRAP-CORE)
/// is missing from the base's own document, so the overlay would take a saved value of it
/// for a knob this build does not know. A saved field named in `skipped` is kept, at any
/// depth, as if the base had it.
pub fn from_doc_skipping<T: Serialize + DeserializeOwned>(
    doc: &[u8],
    base: &T,
    skipped: &[&str],
) -> Result<(T, Vec<String>)> {
    from_doc_full(doc, base, &[], skipped)
}

/// [`from_doc_renamed`] for a config with **grown lists**: a list indexed by a set that has
/// grown since the save (the animals' per-lineage tables, SAVE-103: a save from before a
/// lineage existed holds one entry fewer per lineage added). A saved list under a field named
/// in `grown`, at any depth, that is shorter than the base's reads its saved entries over the
/// base's and keeps the base's entries past them, so the added members take today's defaults.
/// Lists not named keep the saved length (a species' profile bands).
pub fn from_doc_grown<T: Serialize + DeserializeOwned>(
    doc: &[u8],
    base: &T,
    renames: &[(&str, &str)],
    grown: &[&str],
) -> Result<(T, Vec<String>)> {
    from_doc_keys(doc, base, Keys { renames, skipped: &[], grown })
}

fn from_doc_full<T: Serialize + DeserializeOwned>(
    doc: &[u8],
    base: &T,
    renames: &[(&str, &str)],
    skipped: &[&str],
) -> Result<(T, Vec<String>)> {
    from_doc_keys(doc, base, Keys { renames, skipped, grown: &[] })
}

fn from_doc_keys<T: Serialize + DeserializeOwned>(doc: &[u8], base: &T, keys: Keys<'_>) -> Result<(T, Vec<String>)> {
    let saved: Value = ciborium::from_reader(doc).context("the saved config is not a CBOR document")?;
    let base = Value::serialized(base).context("serializing the default config")?;
    let mut ignored = Vec::new();
    let merged = overlay_in(base, saved, String::new(), &[], &keys, &mut ignored);
    let cfg = merged
        .deserialized::<T>()
        .map_err(|e| anyhow::anyhow!("the saved config does not read as this build's: {e}"))?;
    Ok((cfg, ignored))
}

/// One field of a saved document read alone, when it is there: a number a layer needs to
/// choose its base by (a plant layer's cell size).
pub fn field_f64(doc: &[u8], key: &str) -> Option<f64> {
    let saved: Value = ciborium::from_reader(doc).ok()?;
    let Value::Map(m) = saved else { return None };
    m.into_iter().find_map(|(k, v)| match (k, v) {
        (Value::Text(k), Value::Float(x)) if k == key => Some(x),
        (Value::Text(k), Value::Integer(i)) if k == key => Some(i128::from(i) as f64),
        _ => None,
    })
}

/// One line on stderr naming the saved knobs this build dropped, if any.
pub fn note_ignored(layer: &str, ignored: &[String]) {
    if ignored.is_empty() {
        return;
    }
    const SHOWN: usize = 8;
    let mut names = ignored.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(", ");
    if ignored.len() > SHOWN {
        names.push_str(&format!(", … ({} in all)", ignored.len()));
    }
    eprintln!("{layer} save: ignoring knob(s) this build does not know: {names}");
}

/// A knob a load moved from a retired default to its current one ([`take_new_defaults`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Moved {
    /// Its path, root first, elements by name where they have one.
    pub path: String,
    /// The value the save held (a retired default).
    pub old: crate::registry::KnobNumber,
    /// The current default it loads with.
    pub new: crate::registry::KnobNumber,
}

/// **A save's config with its retired defaults replaced by the current ones** (SAVE-DEFAULTS):
/// every numeric or Boolean knob of `cfg` whose value is one of its row's
/// [`retired`](crate::registry::Row::retired) defaults, and differs from `base`'s value at the
/// same path, takes `base`'s value; the knobs moved are returned in tree order.
///
/// - `cfg` is the config a layer's decode read from its save ([`from_doc`] and kin); `base`
///   the defaults it read it over (the code defaults at the save's cell size, a lineage's own
///   default per element), so "current default" means the same base a missing knob takes.
/// - **Saves and maps come through here; config TOMLs do not.** A save's config is the CBOR
///   document inside a layer's snapshot; a map's (`map.json`'s `resolved_config`) comes
///   through [`crate::map::MapMeta::take_new_defaults`] (the owner, 2026-11-30: "yes editor
///   maps take new defaults too"); a scenario TOML and a `--set` keep what they name. A save
///   or map written by this build holds no retired value that differs from its default, so
///   it reads back unchanged.
/// - **A knob set to exactly a retired default is indistinguishable from an untouched one**
///   and moves too: the owner accepted that ("yes existing saves take new defaults").
/// - A retired value equal to the current default, a path `base` lacks (an array of another
///   length, an enum in another variant, a `None`), and a knob with no row are left alone.
/// - The caller applies a non-empty result the way a live change of the knob is applied
///   (the flora's and fauna's `replace_config`; a world's knobs are restricted to the ones a
///   loaded world takes, [`crate::World::loaded_knob_admitted`]).
pub fn take_new_defaults<T: Serialize + DeserializeOwned>(
    cfg: T,
    base: &T,
    registry: &crate::registry::Registry,
) -> Result<(T, Vec<Moved>)> {
    take_snapshot_defaults(cfg, base, registry, &[])
}

/// Paths intentionally set to a value already retired when this save was written.
/// A future retirement, and a save from before this field, still migrate.
pub fn explicit_retired<T: Serialize + DeserializeOwned + Clone>(cfg: &T, base: &T, registry: &crate::registry::Registry) -> Vec<String> {
    take_new_defaults(cfg.clone(), base, registry).expect("serializable snapshot config").1
        .into_iter().map(|m| m.path).collect()
}

pub fn take_snapshot_defaults<T: Serialize + DeserializeOwned>(
    cfg: T, base: &T, registry: &crate::registry::Registry, explicit: &[String],
) -> Result<(T, Vec<Moved>)> {
    if !registry.rows().iter().any(|r| r.has_retired_defaults()) {
        return Ok((cfg, Vec::new()));
    }
    let mut tree = Value::serialized(&cfg).context("serializing the saved config")?;
    let base = Value::serialized(base).context("serializing the default config")?;
    let mut moved = Vec::new();
    retire_in(&mut tree, Some(&base), registry.root().to_string(), registry, explicit, &mut moved);
    if moved.is_empty() {
        return Ok((cfg, moved));
    }
    let cfg = tree
        .deserialized::<T>()
        .map_err(|e| anyhow::anyhow!("the saved config with its new defaults does not read: {e}"))?;
    Ok((cfg, moved))
}

fn retire_in(
    v: &mut Value,
    base: Option<&Value>,
    path: String,
    registry: &crate::registry::Registry,
    explicit: &[String],
    moved: &mut Vec<Moved>,
) {
    if registry.is_opaque(&path) {
        return;
    }
    use crate::registry::KnobNumber;
    match v {
        Value::Map(m) => {
            for (k, child) in m.iter_mut() {
                let b = match base {
                    Some(Value::Map(bm)) => bm.iter().find(|(bk, _)| bk == k).map(|(_, bv)| bv),
                    _ => None,
                };
                retire_in(child, b, format!("{path}.{}", key_name(k)), registry, explicit, moved);
            }
        }
        Value::Array(a) => {
            for (i, child) in a.iter_mut().enumerate() {
                let b = match base {
                    Some(Value::Array(ba)) => ba.get(i),
                    _ => None,
                };
                retire_in(child, b, format!("{path}.{i}"), registry, explicit, moved);
            }
        }
        _ => {
            let (Some(old), Some(b)) = (KnobNumber::from_cbor(v), base) else { return };
            let Some(new) = KnobNumber::from_cbor(b) else { return };
            if old.matches(new) {
                return;
            }
            if registry.was_default(&path, old) && !explicit.contains(&registry.display(&path)) {
                *v = b.clone();
                moved.push(Moved { path: registry.display(&path), old, new });
            }
        }
    }
}

/// One line per knob [`take_new_defaults`] moved: its path, the saved value and the default
/// it loads with.
pub fn moved_lines(layer: &str, moved: &[Moved]) -> Vec<String> {
    moved
        .iter()
        .map(|m| format!("{layer} save: {} {} -> {} (a retired default takes the current one)", m.path, m.old, m.new))
        .collect()
}

/// [`moved_lines`] on stderr: once per load, beside [`note_ignored`].
pub fn note_moved(layer: &str, moved: &[Moved]) {
    for line in moved_lines(layer, moved) {
        eprintln!("{line}");
    }
}

/// **Every knob a save could lack** (the test of "a knob the save lacks takes its default"):
/// for every struct in `cfg`'s tree, one of each shape, each field removed in turn from a
/// document of `cfg` and read back over `cfg`. A path listed did not come back as `cfg`'s value.
pub fn knobs_a_save_cannot_lack<T: Serialize + DeserializeOwned>(cfg: &T) -> Vec<String> {
    let tree = Value::serialized(cfg).expect("a config always serializes to CBOR");
    let mut nodes = Vec::new();
    collect_maps(&tree, &mut Vec::new(), String::new(), &mut nodes);
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (steps, path, keys) in nodes {
        if !seen.insert(keys.clone()) {
            continue;
        }
        for k in &keys {
            let mut t = tree.clone();
            let Some(Value::Map(m)) = at_mut(&mut t, &steps) else { continue };
            m.retain(|(mk, _)| key_name(mk) != *k);
            let mut doc = Vec::new();
            ciborium::into_writer(&t, &mut doc).expect("a CBOR value always writes");
            let same = from_doc::<T>(&doc, cfg)
                .ok()
                .and_then(|(back, _)| Value::serialized(&back).ok())
                .is_some_and(|back| back == tree);
            if !same {
                out.push(if path.is_empty() { k.clone() } else { format!("{path}.{k}") });
            }
        }
    }
    out
}

/// A step into a tree: a map's key or an array's index.
#[derive(Clone)]
enum Step {
    Key(String),
    Index(usize),
}

fn collect_maps(v: &Value, steps: &mut Vec<Step>, path: String, out: &mut Vec<(Vec<Step>, String, Vec<String>)>) {
    match v {
        Value::Map(m) => {
            let keys: Vec<String> = m.iter().map(|(k, _)| key_name(k)).collect();
            out.push((steps.clone(), path.clone(), keys));
            for (k, v) in m {
                let name = key_name(k);
                steps.push(Step::Key(name.clone()));
                let at = if path.is_empty() { name } else { format!("{path}.{name}") };
                collect_maps(v, steps, at, out);
                steps.pop();
            }
        }
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                steps.push(Step::Index(i));
                collect_maps(v, steps, format!("{path}[{i}]"), out);
                steps.pop();
            }
        }
        _ => {}
    }
}

fn at_mut<'a>(v: &'a mut Value, steps: &[Step]) -> Option<&'a mut Value> {
    let mut node = v;
    for s in steps {
        node = match (node, s) {
            (Value::Map(m), Step::Key(k)) => &mut m.iter_mut().find(|(mk, _)| key_name(mk) == *k)?.1,
            (Value::Array(a), Step::Index(i)) => a.get_mut(*i)?,
            _ => return None,
        };
    }
    Some(node)
}

fn key_name(k: &Value) -> String {
    match k {
        Value::Text(s) => s.clone(),
        other => format!("{other:?}"),
    }
}

/// The overlay of `saved` on `base`, with the elements of the array `base` sits in
/// (`siblings`, empty outside an array): a field whose base is `None` and whose saved value is
/// a struct takes a sibling's struct as its base (one lineage's `hunter` over another's), so
/// its missing knobs get a real default of the same type rather than none. `keys`: the
/// renames of [`from_doc_renamed`] and the skipped fields of [`from_doc_skipping`].
fn overlay_in(
    base: Value,
    saved: Value,
    path: String,
    siblings: &[Value],
    keys: &Keys<'_>,
    ignored: &mut Vec<String>,
) -> Value {
    let renames = keys.renames;
    match (base, saved) {
        (Value::Map(mut b), Value::Map(s)) => {
            // An externally tagged enum switched to another variant: `{"A": ..}` over
            // `{"B": ..}` is the saved variant whole, not a merge of two variants.
            if b.len() == 1 && s.len() == 1 && b[0].0 != s[0].0 {
                return Value::Map(s);
            }
            let saved_keys: Vec<Value> = s.iter().map(|(k, _)| k.clone()).collect();
            for (mut k, sv) in s {
                // A renamed knob: the old name reads as the new where this struct has it.
                if let Value::Text(name) = &k {
                    if let Some((_, new)) = renames.iter().find(|(old, _)| name == old) {
                        let current = Value::Text((*new).into());
                        if b.iter().any(|(bk, _)| *bk == current) {
                            if saved_keys.contains(&current) {
                                continue;
                            }
                            k = current;
                        }
                    }
                }
                let at = if path.is_empty() {
                    key_name(&k)
                } else {
                    format!("{path}.{}", key_name(&k))
                };
                match b.iter_mut().find(|(bk, _)| *bk == k) {
                    Some((_, bv)) => {
                        let mut old = std::mem::replace(bv, Value::Null);
                        if old.is_null() && matches!(sv, Value::Map(_)) {
                            if let Some(borrowed) = sibling_field(siblings, &k) {
                                old = borrowed;
                            }
                        }
                        *bv = overlay_in(old, sv, at, &[], keys, ignored);
                    }
                    None if matches!(&k, Value::Text(name) if keys.skipped.contains(&name.as_str())) => {
                        b.push((k, sv));
                    }
                    None => ignored.push(at),
                }
            }
            Value::Map(b)
        }
        // Element by element; an array of another length (a species' profile bands) reads
        // each saved element over the base element at its index, or the last one.
        (Value::Array(b), Value::Array(s)) if !b.is_empty() => {
            let last = b.len() - 1;
            let saved_len = s.len();
            let mut out: Vec<Value> = s
                .into_iter()
                .enumerate()
                .map(|(i, sv)| overlay_in(b[i.min(last)].clone(), sv, format!("{path}[{i}]"), &b, keys, ignored))
                .collect();
            // A grown list saved short: the members added since take the base's entries.
            let field = path.rsplit('.').next().unwrap_or("");
            if saved_len < b.len() && keys.grown.contains(&field) {
                out.extend(b[saved_len..].iter().cloned());
            }
            Value::Array(out)
        }
        (_, saved) => saved,
    }
}

/// The field names an overlay treats specially.
struct Keys<'a> {
    renames: &'a [(&'a str, &'a str)],
    skipped: &'a [&'a str],
    grown: &'a [&'a str],
}

/// The first non-null value of field `key` among the struct elements `siblings`.
fn sibling_field(siblings: &[Value], key: &Value) -> Option<Value> {
    siblings.iter().find_map(|e| match e {
        Value::Map(m) => m.iter().find(|(k, v)| k == key && !v.is_null()).map(|(_, v)| v.clone()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    /// A config as it stood when a save was written: no `added`, a `dropped` knob since
    /// removed, an enum, a `None`, an infinity and a seed above `i64::MAX`.
    #[derive(Serialize)]
    struct Old {
        rate: f64,
        dropped: u32,
        inner: OldInner,
        lineages: [OldInner; 2],
        mode: Mode,
        maybe: Option<f64>,
        cap: f64,
        seed: u64,
    }

    #[derive(Serialize)]
    struct OldInner {
        a: f64,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct New {
        rate: f64,
        added: f64,
        inner: Inner,
        lineages: [Inner; 2],
        mode: Mode,
        maybe: Option<f64>,
        cap: f64,
        seed: u64,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct Inner {
        a: f64,
        b: f64,
    }

    impl Default for Inner {
        fn default() -> Inner {
            Inner { a: 1.0, b: 2.0 }
        }
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    enum Mode {
        Off,
        Ring { width: f64 },
    }

    impl Default for New {
        fn default() -> New {
            New {
                rate: 0.5,
                added: 7.0,
                inner: Inner::default(),
                // Each element's own default differs from `Inner::default()`.
                lineages: [Inner { a: 10.0, b: 20.0 }, Inner { a: 30.0, b: 40.0 }],
                mode: Mode::Off,
                maybe: Some(3.0),
                cap: 1.0,
                seed: 1,
            }
        }
    }

    fn old() -> Old {
        Old {
            rate: 0.25,
            dropped: 9,
            inner: OldInner { a: -1.0 },
            lineages: [OldInner { a: 11.0 }, OldInner { a: 31.0 }],
            mode: Mode::Ring { width: 2.5 },
            maybe: None,
            cap: f64::INFINITY,
            seed: u64::MAX - 3,
        }
    }

    #[test]
    fn a_knob_the_save_lacks_takes_the_base_value_at_its_path() {
        let base = New::default();
        let (cfg, _) = from_doc::<New>(&to_doc(&old()), &base).expect("an older config reads");
        assert_eq!(cfg.added, base.added);
        assert_eq!(cfg.inner.b, base.inner.b);
        // Per element: each lineage's own default, not the struct's generic one.
        assert_eq!(cfg.lineages[0].b, base.lineages[0].b);
        assert_eq!(cfg.lineages[1].b, base.lineages[1].b);
        // And every knob the save has is the save's.
        assert_eq!(cfg.rate, 0.25);
        assert_eq!(cfg.inner.a, -1.0);
        assert_eq!(cfg.lineages[1].a, 31.0);
        assert_eq!(cfg.mode, Mode::Ring { width: 2.5 });
        assert_eq!(cfg.maybe, None, "a saved None stays None over a Some default");
        assert_eq!(cfg.cap, f64::INFINITY);
        assert_eq!(cfg.seed, u64::MAX - 3);
    }

    #[test]
    fn a_knob_this_build_does_not_know_is_dropped_and_named() {
        let (_, ignored) = from_doc::<New>(&to_doc(&old()), &New::default()).expect("reads");
        assert_eq!(ignored, vec!["dropped".to_string()]);
    }

    /// A lineage's `None` struct saved as `Some` borrows a sibling lineage's struct as its
    /// base, and an array of another length reads each element over the nearest base element:
    /// neither needs a `Default` on the struct.
    #[test]
    fn a_struct_the_defaults_lack_borrows_a_sibling_as_its_base() {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        struct Hunt {
            x: f64,
            y: f64,
        }
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        struct Lineage {
            hunt: Option<Hunt>,
            bands: Vec<Hunt>,
        }
        #[derive(Serialize)]
        struct OldHunt {
            x: f64,
        }
        #[derive(Serialize)]
        struct OldLineage {
            hunt: Option<OldHunt>,
            bands: Vec<OldHunt>,
        }
        let base = vec![
            Lineage { hunt: Some(Hunt { x: 1.0, y: 2.0 }), bands: vec![Hunt { x: 0.0, y: 9.0 }] },
            Lineage { hunt: None, bands: vec![Hunt { x: 0.0, y: 8.0 }] },
        ];
        let saved = vec![
            OldLineage { hunt: None, bands: vec![] },
            OldLineage {
                hunt: Some(OldHunt { x: 5.0 }),
                bands: vec![OldHunt { x: 1.0 }, OldHunt { x: 2.0 }],
            },
        ];
        let (back, ignored) = from_doc::<Vec<Lineage>>(&to_doc(&saved), &base).expect("reads");
        assert!(ignored.is_empty());
        assert_eq!(back[0].hunt, None);
        assert_eq!(back[1].hunt, Some(Hunt { x: 5.0, y: 2.0 }));
        assert_eq!(back[1].bands, vec![Hunt { x: 1.0, y: 8.0 }, Hunt { x: 2.0, y: 8.0 }]);
    }

    #[test]
    fn every_knob_of_a_test_config_can_be_missing() {
        assert!(knobs_a_save_cannot_lack(&New::default()).is_empty());
    }

    /// SAVE-DEFAULTS, from the rule: "a save whose value for a knob is a default that knob
    /// used to have loads with the knob's current default; a value that was never a default
    /// is kept." A toy layer whose `rate` default moved 0.25 -> 0.5 (retired 0.25), whose
    /// `inner.a` lists a retired value equal to its current default 1.0, and whose
    /// `lineages.*.a` retired 11.0 (lineage 0's old default; lineage 1's default is 30).
    mod retired {
        use super::*;
        use crate::registry::{Range, Registry, Row};

        use crate::registry::KnobNumber::{Float, Integer};

        fn table() -> Registry {
            let row = |p: &str| Row::new(p.to_string(), "-", Range::any(), "a toy knob");
            Registry::new(
                "toy",
                vec![
                    row("toy.rate").retired(&[0.25]),
                    row("toy.inner.a").retired(&[1.0]),
                    row("toy.lineages.*.a").retired_at(&["0"], &[11.0]),
                    row("toy.seed").retired(&[7.0]),
                    row("toy.added"),
                    row("toy.inner.b"),
                    row("toy.lineages.*.b"),
                    row("toy.maybe"),
                    row("toy.cap"),
                    row("toy.mode.Ring.width"),
                ],
                Vec::new(),
                Vec::new(),
            )
        }

        #[test]
        fn wildcard_retirements_follow_registry_names_and_fixed_indices() {
            let rows = vec![
                Row::new("toy.lineages.*.a", "-", Range::any(), "").retired_at(&["second"], &[11.0]),
                Row::new("toy.lineages.0.*", "-", Range::any(), "").retired_at(&["b"], &[12.0]),
            ];
            let alias = crate::registry::Alias { pattern: "toy.lineages".into(), names: vec!["first", "second"] };
            let table = Registry::new("toy", rows, vec![alias], vec![]);
            let base = New::default();
            let mut saved = base.clone();
            saved.lineages[0] = Inner { a: 11.0, b: 12.0 };
            saved.lineages[1].a = 11.0;
            let (loaded, _) = take_new_defaults(saved, &base, &table).unwrap();
            assert_eq!(loaded.lineages[0].a, 11.0);
            assert_eq!(loaded.lineages[0].b, base.lineages[0].b);
            assert_eq!(loaded.lineages[1].a, base.lineages[1].a);
        }

        #[test]
        #[should_panic(expected = "one retired-default key per wildcard")]
        fn an_unattributed_wildcard_default_is_refused_at_registration() {
            let row = Row::new("rate", "-", Range::any(), "").retired(&[1]).under("toy.*");
            Registry::new("toy", vec![row], vec![], vec![]);
        }

        #[test]
        #[should_panic(expected = "a loaded world cannot take a retired default for world.width")]
        fn a_structural_world_retirement_is_refused_at_registration() {
            let row = Row::new("world.width", "cells", Range::any(), "").retired(&[12]);
            Registry::new("world", vec![row], vec![], vec![]);
        }

        #[test]
        fn the_guard_sees_the_last_value_of_a_long_row() {
            let row = Row::new("toy.*", "-", Range::any(), "");
            let table = Registry::new("toy", vec![row], vec![], vec![]);
            let mut values = [0; 7];
            let lines = table.dump(&values).unwrap();
            let cell = crate::registry::dump_cell(&lines, &table.rows()[0]);
            let record = format!("toy.*\t{cell}");
            assert!(table.defaults_moved_since(&values, &record).unwrap().is_empty());
            values[6] = 1;
            assert_eq!(table.defaults_moved_since(&values, &record).unwrap().len(), 1);
        }

        #[test]
        fn an_odd_retired_integer_above_float_precision_is_logged_exactly() {
            let row = Row::new("toy.seed", "-", Range::any(), "").retired(&[9_007_199_254_740_993u64]);
            let table = Registry::new("toy", vec![row], vec![], vec![]);
            let saved = New { seed: 9_007_199_254_740_993, ..New::default() };
            let base = New { seed: saved.seed + 1, ..New::default() };
            let (cfg, moves) = take_new_defaults(saved, &base, &table).unwrap();
            assert_eq!(cfg.seed, base.seed);
            assert!(moved_lines("toy", &moves)[0].contains("9007199254740993 -> 9007199254740994"));
        }

        fn load(saved: &New) -> (New, Vec<Moved>) {
            let base = New::default();
            let (cfg, _) = from_doc::<New>(&to_doc(saved), &base).expect("reads");
            take_new_defaults(cfg, &base, &table()).expect("retires")
        }

        #[test]
        fn a_retired_default_loads_as_the_current_one_and_another_value_is_kept() {
            let saved = New { rate: 0.25, cap: 0.25, ..New::default() };
            let (cfg, moved) = load(&saved);
            assert_eq!(cfg.rate, 0.5, "the retired 0.25 takes the current default");
            assert_eq!(cfg.cap, 0.25, "a knob with no retired value keeps 0.25");
            assert_eq!(moved, vec![Moved { path: "toy.rate".into(), old: Float(0.25), new: Float(0.5) }]);

            let (cfg, moved) = load(&New { rate: 0.3, ..New::default() });
            assert_eq!(cfg.rate, 0.3, "a value that was never a default is kept");
            assert!(moved.is_empty());
        }

        /// Per element, against that element's own default: lineage 0 at its retired 11 moves
        /// to 10; lineage 1 at 31 (never a default) is kept.
        #[test]
        fn each_element_takes_its_own_current_default() {
            let mut saved = New::default();
            saved.lineages[0].a = 11.0;
            saved.lineages[1].a = 31.0;
            let (cfg, moved) = load(&saved);
            assert_eq!(cfg.lineages[0].a, 10.0);
            assert_eq!(cfg.lineages[1].a, 31.0, "31 was never retired: kept");
            assert_eq!(moved, vec![Moved { path: "toy.lineages.0.a".into(), old: Float(11.0), new: Float(10.0) }]);
        }

        #[test]
        fn a_retired_value_equal_to_the_current_default_changes_nothing() {
            let saved = New { inner: Inner { a: 1.0, b: 5.0 }, ..New::default() };
            let (cfg, moved) = load(&saved);
            assert_eq!(cfg, saved);
            assert!(moved.is_empty());
        }

        /// An integer knob compares by value: a saved seed 7 (retired) takes the default 1.
        #[test]
        fn an_integer_knob_moves_too() {
            let (cfg, moved) = load(&New { seed: 7, ..New::default() });
            assert_eq!(cfg.seed, 1);
            assert_eq!(moved, vec![Moved { path: "toy.seed".into(), old: Integer(7), new: Integer(1) }]);
        }

        #[test]
        fn a_missing_knob_takes_the_default() {
            // `Old` has no `added` or `inner.b`; its `rate` 0.25 and lineage 0's 11 are retired.
            let base = New::default();
            let (cfg, _) = from_doc::<New>(&to_doc(&old()), &base).expect("reads");
            let (cfg, moved) = take_new_defaults(cfg, &base, &table()).expect("retires");
            assert_eq!((cfg.added, cfg.inner.b), (base.added, base.inner.b));
            assert_eq!((cfg.rate, cfg.lineages[0].a), (0.5, 10.0));
            let paths: Vec<&str> = moved.iter().map(|m| m.path.as_str()).collect();
            assert_eq!(paths, ["toy.rate", "toy.lineages.0.a"]);
        }

        /// A save written by this build holds the current defaults: it reads back unchanged,
        /// and so does one after a load moved a knob.
        #[test]
        fn a_round_trip_is_unchanged() {
            let (once, moved) = load(&New { rate: 0.25, ..New::default() });
            assert_eq!(moved.len(), 1);
            let (twice, moved) = load(&once);
            assert_eq!(twice, once);
            assert!(moved.is_empty());
            let (fresh, moved) = load(&New::default());
            assert_eq!(fresh, New::default());
            assert!(moved.is_empty());
        }

        /// The guard: a dump whose `toy.rate` shows the old 0.25 names it, says saves follow
        /// (0.25 is retired); one whose `toy.cap` shows 2 asks for `.retired(&[2])`; a dump
        /// showing today's values names nothing, and one with no `toy.*` row is an error.
        #[test]
        fn the_guard_names_a_default_that_moved_since_the_dump() {
            let row = |path: &str, v: &str| format!("{path}\t{v}\n");
            let table = table();
            let now = table.dump(&New::default()).unwrap();
            let shown = |path: &str| now.iter().find(|l| l.path == path).unwrap().value.clone();
            let current: String = ["toy.rate", "toy.cap", "toy.seed"].iter().map(|p| row(p, &shown(p))).collect();
            assert_eq!(table.defaults_moved_since(&New::default(), &current).unwrap(), Vec::<String>::new());
            let old = format!("{}{}{}", row("toy.rate", "0.25"), row("toy.cap", "2.0"), row("toy.seed", &shown("toy.seed")));
            let moved = table.defaults_moved_since(&New::default(), &old).unwrap();
            assert_eq!(moved.len(), 2, "{moved:?}");
            assert!(moved[0].starts_with("`toy.rate`") && moved[0].contains("retired default"), "{}", moved[0]);
            assert!(moved[1].starts_with("`toy.cap`") && moved[1].contains(".retired(&[2.0])"), "{}", moved[1]);
            assert!(table.defaults_moved_since(&New::default(), "other.x\t1").is_err());
        }

        #[test]
        fn the_log_names_each_knob_with_old_and_new() {
            let (_, moved) = load(&New { rate: 0.25, seed: 7, ..New::default() });
            let lines = moved_lines("toy", &moved);
            assert_eq!(lines.len(), 2, "{lines:?}");
            assert!(lines[0].starts_with("toy save: toy.rate 0.25 -> 0.5"), "{}", lines[0]);
            assert!(lines[1].starts_with("toy save: toy.seed 7 -> 1"), "{}", lines[1]);
        }
    }

    #[test]
    fn a_round_trip_keeps_every_value() {
        let cfg = New {
            rate: 0.1 + 0.2,
            added: -0.0,
            inner: Inner { a: 1e-300, b: f64::NEG_INFINITY },
            lineages: [Inner { a: 5.0, b: 6.0 }, Inner { a: 7.0, b: 8.0 }],
            mode: Mode::Ring { width: std::f64::consts::PI },
            maybe: None,
            cap: f64::INFINITY,
            seed: u64::MAX,
        };
        let (back, ignored) = from_doc::<New>(&to_doc(&cfg), &New::default()).expect("reads");
        assert!(ignored.is_empty());
        assert_eq!(back, cfg);
        assert!(back.added.is_sign_negative());
    }
}
