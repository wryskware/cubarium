//! SAVE-FORMAT (Wrysk 2026-10-22): the plant and animal layers' state is saved by field name,
//! so a routine change to a saved struct no longer breaks saves. Checked here on the real
//! types, by editing a real save as a value tree (what a newer or older build would have
//! written) and loading it:
//!
//! - a key this build does not know (a field a newer build added) on an animal's record, the
//!   animal ledger and the plant ledger is ignored, and the rest loads exactly;
//! - an entry missing from a per-founder or per-species map (a founder or species an older
//!   build did not have) loads at zero, the others exactly;
//! - a positional save from before this codec is refused by name, never misread;
//! - a world saved and loaded steps on exactly as the one that was not saved.
//!
//! Oracles are the stated rules, not today's output: no hash or size is pinned.

use ciborium::Value;
use cubarium_voxel::statecodec::{decode_prefix, encode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species, snapshot as flora_snapshot};
use cubarium_voxel_sim::{Sim, SimConfig, saved};

fn plain(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig { width: w, height: 6, depth: d, voxel_m: 0.25, seed: 5, ..VoxelConfig::default() });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A plain with turf and four founder bodies, stepped a while so the ledgers are not zeros.
fn stepped(ticks: usize) -> Sim {
    let world = plain(24, 8);
    let mut flora = Flora::new(FloraConfig { step_every: 1, ..FloraConfig::default() });
    for (x, z) in [(2, 2), (7, 5), (12, 3), (18, 6)] {
        let wood = flora.config().species(Species::Springturf).wood_max * 0.5;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Springturf, wood }), "fixture: seeded");
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    for (k, founder) in [Founder::Blind, Founder::Browser, Founder::Blind, Founder::Browser].into_iter().enumerate() {
        let x = 3 + 5 * k as i64;
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z: 4, founder, stores: StartingStores::FULL, heading_rad: 0.0 }));
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    let mut sim = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    for _ in 0..ticks {
        sim.step();
    }
    sim
}

/// A named envelope as a value tree, and the bytes after it (the animal layer's trailer).
fn tree(bytes: &[u8]) -> (Value, Vec<u8>) {
    let (v, rest): (Value, &[u8]) = decode_prefix(bytes).expect("a named envelope reads as a tree");
    (v, rest.to_vec())
}

fn untree(v: &Value, rest: &[u8]) -> Vec<u8> {
    let mut out = encode(v);
    out.extend_from_slice(rest);
    out
}

fn entries(v: &mut Value) -> &mut Vec<(Value, Value)> {
    match v {
        Value::Map(m) => m,
        other => panic!("fixture: not a map: {other:?}"),
    }
}

fn get<'a>(v: &'a mut Value, key: &str) -> &'a mut Value {
    entries(v).iter_mut().find(|(k, _)| k.as_text() == Some(key)).map(|(_, v)| v).unwrap_or_else(|| panic!("fixture: no key {key}"))
}

/// The first map anywhere in `v` (depth first) holding `key`.
fn find_map<'a>(v: &'a mut Value, key: &str) -> Option<&'a mut Value> {
    let here = matches!(v, Value::Map(m) if m.iter().any(|(k, _)| k.as_text() == Some(key)));
    if here {
        return Some(v);
    }
    match v {
        Value::Map(m) => m.iter_mut().find_map(|(_, v)| find_map(v, key)),
        Value::Array(a) => a.iter_mut().find_map(|v| find_map(v, key)),
        _ => None,
    }
}

fn add_unknown(map: &mut Value) {
    entries(map).push((Value::Text("a_field_from_a_newer_build".into()), Value::Array(vec![Value::Integer(7.into()), Value::Float(0.5)])));
}

/// **A key this build does not know is ignored**: one added to the first animal's record, to
/// the animal ledger and inside a per-founder map, the layer loads and saves back exactly
/// what it saved before the keys were added.
#[test]
fn unknown_keys_on_an_animal_and_its_ledger_are_ignored() {
    let sim = stepped(40);
    let saved = sim.fauna().save();
    let (mut v, rest) = tree(&saved);
    let body = &mut get(&mut v, "bodies").as_array_mut().expect("fixture: bodies")[0];
    add_unknown(&mut body.as_array_mut().expect("fixture: (animal, side state)")[0]);
    add_unknown(find_map(&mut v, "founder_ticks_by_founder").expect("fixture: the ledger"));
    let per_founder = get(find_map(&mut v, "founder_ticks_by_founder").unwrap(), "founder_ticks_by_founder");
    entries(per_founder).push((Value::Text("a_founder_from_a_newer_build".into()), Value::Integer(99.into())));
    let edited = untree(&v, &rest);
    assert_ne!(edited, saved, "fixture: the keys were added");

    let loaded = saved::decode_fauna(&edited).expect("unknown keys do not stop a load");
    assert!(loaded.save() == saved, "the layer loads as saved, the unknown keys ignored");
}

/// **An entry a save lacks loads at zero**: a founder's entry removed from two per-founder
/// maps (a founder the older build did not have), the layer loads; that founder's entries
/// read zero and every other founder's what was saved.
#[test]
fn a_founder_missing_from_a_per_founder_map_loads_at_zero() {
    let sim = stepped(40);
    let before = sim.fauna().view().ledger.clone();
    let (b, w) = (Founder::Browser.index(), Founder::Blind.index());
    assert!(before.founder_ticks_by_founder[b] > 0 && before.founder_ticks_by_founder[w] > 0, "fixture: both lineages ticked");
    let (mut v, rest) = tree(&sim.fauna().save());
    let ledger = find_map(&mut v, "founder_ticks_by_founder").expect("fixture: the ledger");
    for field in ["founder_ticks_by_founder", "assimilated_by_founder"] {
        let m = entries(get(ledger, field));
        let n = m.len();
        m.retain(|(k, _)| k.as_text() != Some(Founder::Browser.name()));
        assert_eq!(m.len() + 1, n, "fixture: {field} had one entry per founder");
    }
    let loaded = saved::decode_fauna(&untree(&v, &rest)).expect("a save without a founder's entry loads");
    let after = &loaded.view().ledger;
    assert_eq!(after.founder_ticks_by_founder[b], 0);
    assert_eq!(after.assimilated_by_founder[b], 0.0);
    for f in Founder::ALL.map(|f| f.index()).into_iter().filter(|&i| i != b) {
        assert_eq!(after.founder_ticks_by_founder[f], before.founder_ticks_by_founder[f]);
        assert_eq!(after.assimilated_by_founder[f].to_bits(), before.assimilated_by_founder[f].to_bits());
    }
}

/// The same two rules on the plant layer: an unknown key in its ledger is ignored; a species
/// missing from a per-species map loads at zero, the others exactly.
#[test]
fn the_plant_layer_ignores_unknown_keys_and_loads_a_missing_species_at_zero() {
    let sim = stepped(40);
    let saved = flora_snapshot::encode(sim.flora());
    let (mut v, rest) = tree(&saved);
    assert!(rest.is_empty());
    add_unknown(find_map(&mut v, "propagule_requested").expect("fixture: the plant ledger"));
    let edited = encode(&v);
    let back = flora_snapshot::decode(&edited).expect("an unknown key does not stop a load");
    assert!(flora_snapshot::encode(&back) == saved, "the plant layer loads as saved");

    let s = Species::Springturf.index();
    let before = sim.flora().view().ledger.clone();
    let (mut v, _) = tree(&saved);
    let m = entries(get(find_map(&mut v, "propagule_requested").unwrap(), "propagule_requested"));
    m.retain(|(k, _)| k.as_text() != Some(Species::Springturf.name()));
    let back = flora_snapshot::decode(&encode(&v)).expect("a save without a species' entry loads");
    let after = &back.view().ledger;
    assert_eq!(after.propagule_requested[s], 0.0);
    for i in (0..Species::COUNT).filter(|&i| i != s) {
        assert_eq!(after.propagule_requested[i].to_bits(), before.propagule_requested[i].to_bits());
    }
}

/// **A save from before this codec is refused by name**: a positional layer (its schema tag a
/// leading varint) is refused with words saying so, for the animal and the plant layer; never
/// read as something else.
#[test]
fn a_positional_save_from_before_the_codec_is_refused_by_name() {
    let positional = |tag: u8| {
        let mut b = vec![tag];
        b.extend_from_slice(&[0u8; 32]);
        b
    };
    let fauna = format!("{:#}", Fauna::load(&positional(97)).expect_err("a positional animal save"));
    assert!(fauna.contains("from before saves were written by field name"), "{fauna}");
    let flora = format!("{:#}", flora_snapshot::decode(&positional(45)).expect_err("a positional plant save"));
    assert!(flora.contains("from before saves were written by field name"), "{flora}");
}

/// **A world saved and loaded steps on exactly as the one that was not saved**: three layers
/// saved after 40 ticks and read back through the sim's loader; both worlds step 120 more
/// ticks and their layers' saves and populations agree. A loaded layer's founders get fresh
/// heuristic drivers (a mind is session state, not saved), so the unsaved world's drivers are
/// reinstalled at the same tick: what is compared is the saved state alone.
#[test]
fn a_saved_and_loaded_world_continues_as_the_unsaved_one() {
    let mut kept = stepped(40);
    let (world, flora, fauna) =
        saved::decode(&kept.world().save(), &flora_snapshot::encode(kept.flora()), &kept.fauna().save(), &[]).expect("its own save");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    kept.with_layers_mut(|_, _, fauna| saved::restore(fauna, &[])).expect("fresh drivers");
    for _ in 0..120 {
        kept.step();
        loaded.step();
    }
    assert!(!kept.fauna().view().animals.is_empty() && !kept.flora().view().stands.is_empty(), "fixture: a living world");
    assert_eq!(loaded.world().tick(), kept.world().tick());
    assert_eq!(loaded.fauna().view().animals.len(), kept.fauna().view().animals.len());
    assert_eq!(loaded.flora().view().stands.len(), kept.flora().view().stands.len());
    assert!(loaded.fauna().save() == kept.fauna().save(), "the animal layer continued identically");
    assert!(flora_snapshot::encode(loaded.flora()) == flora_snapshot::encode(kept.flora()), "the plant layer continued identically");
    assert!(loaded.world().save() == kept.world().save(), "the world continued identically");
}

