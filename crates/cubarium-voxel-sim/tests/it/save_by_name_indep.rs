//! SAVE-FORMAT-TESTS: independent tests for saves written by field name (Wrysk 2026-10-22:
//! "k we can switch ... dont worry about migrating any saves from before we make this
//! change"), beside the implementer's `save_by_name.rs`.
//!
//! What is protected, on the real layers (animal + colony trailer, plant, world):
//! - the entity state is maps keyed by field name and enum variants are their names, so a
//!   reader matches by name (not by position or variant index);
//! - every per-key array (per founder, food, departure, plant species, death cause) is a map
//!   by name: no numeric list as long as a key is left in the state; key order in a save does
//!   not matter and a missing key is the same as that key at its default;
//! - a field a newer build added with a default loads an older save at the default; one
//!   without a default is refused, not invented;
//! - the per-cell plant records stay compact: their save grows per cell by well under what a
//!   named record would cost;
//! - a positional colony payload and a colony payload of another schema are refused with
//!   words saying why; a truncated save is an `Err`, never a panic or a load;
//! - the colony extension (items, stores, buildings, claims, ids, each colonist's job, carry
//!   and needs) comes back whole, save → load → save is stable for each layer, and a loaded
//!   world steps on as the unsaved one does.
//!
//! Oracles come from the stated rules: no size, hash or tuned number is pinned. Bounds are
//! relations measured on the fixture itself (named vs compact cost of the same records).

use std::panic::{AssertUnwindSafe, catch_unwind};

use ciborium::Value;
use cubarium_voxel::statecodec::{compact, decode_prefix, encode, retag};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{BioFood, Carry, Dest, Job, Needs, SAVE_NAME, Stock, Target};
use cubarium_voxel_fauna::ecs::IdIndex;
use cubarium_voxel_fauna::{Command as FaunaCommand, Departure, Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, DeathCause, Flora, FloraConfig, Provision, Species, snapshot as flora_snapshot};
use cubarium_voxel_sim::{Sim, SimConfig, saved};

// ------------------------------------------------------------------ fixtures

fn plain(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig { width: w, height: 6, depth: d, voxel_m: 0.25, seed: 11, ..VoxelConfig::default() });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn sim_cfg() -> SimConfig {
    SimConfig { threads: 1, overlap: false, water_every: 1 }
}

/// A plain (`w`×`d`) with four springturf stands and four founder bodies; with `every_face`,
/// the plant layer holds a ground record on every support face from the start.
fn living(w: u32, d: u32, every_face: bool) -> Sim {
    let world = plain(w, d);
    let provision = if every_face { Provision::AtCreation } else { Provision::Lazy };
    let mut flora = Flora::in_world(&world, FloraConfig { step_every: 1, provision, ..FloraConfig::default() });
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
    Sim::new(world, flora, fauna, sim_cfg(), None)
}

/// [`living`] stepped `ticks`, so the ledgers hold more than zeros.
fn stepped(ticks: usize) -> Sim {
    let mut sim = living(24, 8, false);
    for _ in 0..ticks {
        sim.step();
    }
    sim
}

/// What the colony layer holds in [`with_colony`], read back through its public reads: its
/// whole saved state (ids, loose items, stores and their lots, buildings, claims, …) and each
/// colonist's components.
#[derive(Debug, PartialEq)]
struct ColonyState {
    state: cubarium_voxel_colony::ColonyState,
    colonists: Vec<(u64, cubarium_voxel_colony::Colonist, Job, Carry, Needs)>,
}

fn colony_state(fauna: &Fauna) -> ColonyState {
    ColonyState {
        state: cubarium_voxel_colony::state(fauna),
        colonists: cubarium_voxel_colony::colonists(fauna)
            .into_iter()
            .map(|(id, _)| {
                let (c, j, carry, n) = cubarium_voxel_colony::colonist(fauna, id).expect("a colonist's components");
                (id, c, j, carry, n)
            })
            .collect(),
    }
}

/// `organic` of `food`, nothing else.
fn bio(food: BioFood, organic: f64) -> Stock {
    Stock::bio(food, cubarium_voxel_flora::Taken { organic, mineral: 0.0, energy: 0.0 })
}

/// [`stepped`] with a colony in it: two colonists, one carrying 3 cells of rock with needs
/// set, one on a haul job for a loose item (which claims it); a store holding two lots, and a
/// loose item nobody claims. Stepped a few ticks with the colony pass running.
fn with_colony() -> (Sim, [u64; 2]) {
    let mut sim = stepped(20);
    let ids: Vec<u64> = sim.fauna().view().animals.iter().map(|a| a.id).collect();
    let (carrier, taker) = (ids[0], ids[1]);
    sim.make_colonist(carrier).expect("a colonist");
    sim.make_colonist(taker).expect("a colonist");
    let fauna = sim.fauna_mut();
    let store = cubarium_voxel_colony::place_store(fauna, [2.0, 0.75, 1.0], 0.25, 1000.0).expect("a store");
    for lot in [bio(BioFood::Wood, 4.5), bio(BioFood::Meat, 0.25)] {
        let id = cubarium_voxel_colony::place_item(fauna, lot, [2.0, 0.75, 1.0]).expect("an item");
        let mut state = fauna.ecs_mut().resource_mut::<cubarium_voxel_colony::ColonyState>();
        let held = state.items.0.iter().position(|i| i.stock.id == id).map(|k| state.items.0.remove(k)).expect("the item");
        let lots = &mut state.stores.get_mut(store).expect("the store").lots;
        lots.push(held.stock);
        // A store's lots are each once in key order (the codec's rule).
        lots.sort_by_key(|h| h.stock.key());
    }
    let wanted = cubarium_voxel_colony::place_item(fauna, bio(BioFood::Wood, 1.25), [5.0, 0.75, 1.0]).expect("an item");
    cubarium_voxel_colony::place_item(fauna, bio(BioFood::Fruit, 0.5), [1.0, 0.75, 1.5]).expect("an item");
    cubarium_voxel_colony::set_job(fauna, taker, Job::haul(wanted, Dest::Store(store))).expect("a job");
    cubarium_voxel_colony::give_carry(fauna, carrier, Stock::cells(Material::Rock, 3)).expect("a carry");
    let e = fauna.ecs().resource::<IdIndex>().get(carrier).expect("its entity");
    *fauna.ecs_mut().get_mut::<Needs>(e).expect("its needs") = Needs { hunger: 0.25, rest: 0.5, fear: 0.125 };
    for _ in 0..3 {
        sim.step();
    }
    let state = colony_state(sim.fauna());
    assert_eq!(state.colonists.len(), 2, "fixture: both colonists stand");
    assert!(state.colonists.iter().any(|c| c.3.load.is_some()), "fixture: a colonist carries something");
    let st = &state.state;
    assert!(st.stores.0.iter().any(|s| !s.lots.is_empty()) && !st.buildings.0.is_empty() && !st.items.0.is_empty(), "fixture: {state:?}");
    (sim, [carrier, taker])
}

// ------------------------------------------------------------------ value trees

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

fn get<'a>(v: &'a Value, key: &str) -> &'a Value {
    match v {
        Value::Map(m) => m.iter().find(|(k, _)| k.as_text() == Some(key)).map(|(_, v)| v).unwrap_or_else(|| panic!("no key {key:?}")),
        other => panic!("not a map (looking for {key:?}): {other:?}"),
    }
}

fn get_mut<'a>(v: &'a mut Value, key: &str) -> &'a mut Value {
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

/// Every key type whose per-key arrays the state must save as maps by name, with its names.
fn key_sets() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        ("founder", Founder::ALL.iter().map(|f| f.name()).collect()),
        ("food", Food::ALL.iter().map(|f| f.name()).collect()),
        ("departure", Departure::ALL.iter().map(|d| d.name()).collect()),
        ("plant species", Species::ALL.iter().map(|s| s.name()).collect()),
        ("death cause", DeathCause::ALL.iter().map(|c| c.name()).collect()),
    ]
}

/// Whether `m`'s keys are all names of one key type (and there are at least two).
fn is_per_key_map(m: &[(Value, Value)], sets: &[(&str, Vec<&str>)]) -> bool {
    m.len() >= 2 && sets.iter().any(|(_, names)| m.iter().all(|(k, _)| k.as_text().is_some_and(|t| names.contains(&t))))
}

/// Every per-key map in `v` with its entries reversed.
fn reverse_per_key_maps(v: &mut Value, sets: &[(&str, Vec<&str>)]) -> usize {
    match v {
        Value::Map(m) => {
            let mut n = 0;
            if is_per_key_map(m, sets) {
                m.reverse();
                n += 1;
            }
            n + m.iter_mut().map(|(_, v)| reverse_per_key_maps(v, sets)).sum::<usize>()
        }
        Value::Array(a) => a.iter_mut().map(|v| reverse_per_key_maps(v, sets)).sum(),
        _ => 0,
    }
}

fn scalar(v: &Value) -> bool {
    matches!(v, Value::Integer(_) | Value::Float(_) | Value::Bool(_) | Value::Null)
}

/// Lists in `v` that look like a per-key array saved positionally: a list as long as one of
/// the key types, of scalars or of lists of scalars. Returned with their paths.
fn positional_per_key_lists(v: &Value, path: &str, lens: &[(usize, &str)], out: &mut Vec<String>) {
    match v {
        Value::Map(m) => {
            for (k, v) in m {
                let k = k.as_text().map(str::to_string).unwrap_or_else(|| format!("{k:?}"));
                positional_per_key_lists(v, &format!("{path}.{k}"), lens, out);
            }
        }
        Value::Array(a) => {
            let flat = a.iter().all(scalar) || a.iter().all(|x| matches!(x, Value::Array(i) if i.iter().all(scalar)));
            if let Some((_, what)) = lens.iter().find(|(n, _)| *n == a.len()).filter(|_| flat && !a.is_empty()) {
                out.push(format!("{path} ({} entries, as many as {what})", a.len()));
            }
            for (i, v) in a.iter().enumerate() {
                positional_per_key_lists(v, &format!("{path}[{i}]"), lens, out);
            }
        }
        _ => {}
    }
}

/// A leaf of the same kind at zero (what a per-key entry a save lacks loads as).
fn zero_like(v: &Value) -> Value {
    match v {
        Value::Integer(_) => Value::Integer(0.into()),
        Value::Float(_) => Value::Float(0.0),
        Value::Bool(_) => Value::Bool(false),
        Value::Array(a) => Value::Array(a.iter().map(zero_like).collect()),
        Value::Map(m) => Value::Map(m.iter().map(|(k, v)| (k.clone(), zero_like(v))).collect()),
        other => panic!("fixture: no zero for {other:?}"),
    }
}

fn nonzero(v: &Value) -> bool {
    match v {
        Value::Integer(i) => i128::from(*i) != 0,
        Value::Float(f) => *f != 0.0,
        Value::Bool(b) => *b,
        Value::Array(a) => a.iter().any(nonzero),
        Value::Map(m) => m.iter().any(|(_, v)| nonzero(v)),
        _ => false,
    }
}

/// A per-founder map whose values are per-key maps (a nested per-key array), with a founder
/// and an inner key whose entry is not zero: `(outer map's field, founder, inner key)`.
fn nested_nonzero_entry(v: &Value, sets: &[(&str, Vec<&str>)]) -> Option<(String, String, String)> {
    let Value::Map(m) = v else {
        return match v {
            Value::Array(a) => a.iter().find_map(|v| nested_nonzero_entry(v, sets)),
            _ => None,
        };
    };
    for (k, field) in m {
        if let Value::Map(outer) = field
            && is_per_key_map(outer, sets)
        {
            for (fk, inner) in outer {
                if let Value::Map(inner) = inner
                    && is_per_key_map(inner, sets)
                    && let Some((ik, _)) = inner.iter().find(|(_, x)| scalar(x) && nonzero(x))
                {
                    return Some((k.as_text()?.to_string(), fk.as_text()?.to_string(), ik.as_text()?.to_string()));
                }
            }
        }
    }
    m.iter().find_map(|(_, v)| nested_nonzero_entry(v, sets))
}

// ------------------------------------------------------------------ 1–4: by name

/// **Structs are maps by field name and variants are their names** (rules 1–4 rest on it): the
/// animal envelope opens with `schema`, an animal's record is a map naming its fields with its
/// lineage written as the variant's name; in the colony payload a carried load reads
/// `{id, stock: {cells: {material: "Rock", count, ..}}}`, a job `{kind: "haul", target:
/// {Item: id}, ..}` and a building's kind `"store"`. Catches a struct written as a list and
/// an enum written by index (both of which a positional reader would accept silently).
#[test]
fn entity_state_is_maps_by_field_name_with_variants_by_name() {
    let (sim, [carrier, taker]) = with_colony();
    let saved = sim.fauna().save();
    let (v, rest) = tree(&saved);
    let Value::Map(env) = &v else { panic!("the animal envelope is a map: {v:?}") };
    assert_eq!(env[0].0.as_text(), Some("schema"), "the envelope's first entry is its schema");

    let first = &sim.fauna().view().animals[0];
    let bodies = get(&v, "bodies").as_array().expect("bodies is a list of records");
    let record = &bodies[0].as_array().expect("a body is (animal, side state)")[0];
    assert!(matches!(record, Value::Map(_)), "an animal's record is a map by field name: {record:?}");
    assert_eq!(get(record, "id").as_integer().map(i128::from), Some(i128::from(first.id)));
    let lineage = first.founder.expect("fixture: a founder body");
    assert_eq!(get(record, "founder").as_text(), Some(format!("{lineage:?}").as_str()), "a lineage is saved as its variant's name");

    let mut exts = cubarium_voxel_fauna::read_trailer(&rest).expect("the trailer reads");
    let blob = exts.iter_mut().find(|(n, _)| n == SAVE_NAME).map(|(_, b)| std::mem::take(b)).expect("the colony's extension");
    let (colony, after) = tree(&blob);
    assert!(after.is_empty(), "the colony payload is one value");
    let Value::Map(c) = &colony else { panic!("the colony payload is a map: {colony:?}") };
    assert_eq!(c[0].0.as_text(), Some("schema"), "the colony payload's first entry is its schema");
    let records = get(&colony, "bodies").as_array().expect("the colonists' records");
    let record_of = |id: u64| records.iter().find(|r| get(r, "id").as_integer().map(i128::from) == Some(i128::from(id))).expect("a record");
    let load = get(get(record_of(carrier), "carry"), "load");
    let cells = get(get(load, "stock"), "cells");
    assert_eq!(get(cells, "material").as_text(), Some(format!("{:?}", Material::Rock).as_str()), "a material is saved by its variant's name: {load:?}");
    assert_eq!(get(cells, "count").as_integer().map(i128::from), Some(3));
    let job = get(record_of(taker), "job");
    let st = colony_state(sim.fauna());
    let (_, _, live_job, ..) = st.colonists.iter().find(|c| c.0 == taker).expect("the taker");
    assert_eq!(get(job, "kind").as_text(), Some(format!("{:?}", live_job.kind).to_lowercase().as_str()), "a unit variant is its name: {job:?}");
    if let Some(Target::Item(item)) = live_job.target {
        assert_eq!(get(get(job, "target"), "item").as_integer().map(i128::from), Some(i128::from(item)), "a newtype variant is {{name: value}}: {job:?}");
    }
    let building = &get(&colony, "buildings").as_array().expect("the buildings")[0];
    assert_eq!(get(building, "kind").as_text(), Some("store"), "a building's kind is its variant's name: {building:?}");
}

/// **Rule 1 on the real plant ledger**: two ledger fields a newer build added with a default
/// (`night_spend`, `fruit_fell`) missing from a save load at zero, and the layer is otherwise
/// what was saved (it saves as the save would with those fields at zero). Its converse: a
/// field without a default (`propagule_requested`) missing is refused, not invented.
#[test]
fn a_defaulted_field_missing_from_a_save_loads_at_its_default_and_a_required_one_is_refused() {
    let sim = stepped(30);
    let saved = flora_snapshot::encode(sim.flora());
    let (v, rest) = tree(&saved);
    assert!(rest.is_empty());
    let defaulted = ["night_spend", "fruit_fell"];

    let mut lacking = v.clone();
    let ledger = find_map(&mut lacking, "propagule_requested").expect("fixture: the plant ledger");
    let n = entries(ledger).len();
    entries(ledger).retain(|(k, _)| !defaulted.contains(&k.as_text().unwrap_or("")));
    assert_eq!(entries(ledger).len() + defaulted.len(), n, "fixture: both fields were saved");
    let lacking = flora_snapshot::decode(&encode(&lacking)).expect("a save without a defaulted field loads");

    let mut zeroed = v.clone();
    let ledger = find_map(&mut zeroed, "propagule_requested").unwrap();
    for f in defaulted {
        let x = get_mut(ledger, f);
        *x = zero_like(x);
    }
    let zeroed = flora_snapshot::decode(&encode(&zeroed)).expect("the same save with the fields at zero");
    assert!(flora_snapshot::encode(&lacking) == flora_snapshot::encode(&zeroed), "a missing defaulted field reads as its default");
    assert_eq!(lacking.view().ledger.night_spend, [[0.0; 3]; Species::COUNT]);
    assert_eq!(lacking.view().ledger.fruit_fell, [0.0; Species::COUNT]);
    assert_eq!(lacking.view().stands.len(), sim.flora().view().stands.len());

    let mut required = v.clone();
    let ledger = find_map(&mut required, "propagule_requested").unwrap();
    entries(ledger).retain(|(k, _)| k.as_text() != Some("propagule_requested"));
    let err = flora_snapshot::decode(&encode(&required)).map(|_| ()).expect_err("a field without a default is refused");
    assert!(format!("{err:#}").contains("propagule_requested"), "the refusal names the field: {err:#}");
}

// ------------------------------------------------------------------ 5: per-key maps

/// **No per-key array is left a list** in the animal (with its colony) or plant state: no list
/// as long as a founder, food, departure, plant-species or death-cause key holds scalars (or
/// lists of scalars). Catches a per-key field that missed its keyed codec, which would load a
/// save made before a key was added into the wrong entries.
#[test]
fn no_per_key_array_is_saved_as_a_list() {
    let (sim, _) = with_colony();
    let sets = key_sets();
    let mut lens: Vec<(usize, &str)> = sets.iter().map(|(what, names)| (names.len(), *what)).collect();
    // A length shared with a small fixed array (a position, an RGB) would be ambiguous.
    lens.retain(|(n, _)| *n > 4);
    assert!(lens.iter().any(|(_, w)| *w == "founder") && lens.iter().any(|(_, w)| *w == "plant species"), "fixture: {lens:?}");
    let mut found = Vec::new();
    let (fauna, _) = tree(&sim.fauna().save());
    positional_per_key_lists(&fauna, "fauna", &lens, &mut found);
    // Not per-key: a percept record's carcasses are a fixed-capacity list of voxel positions
    // (`perception::MAX_CARCASSES`, `[(u32, u32, u32); 8]`), as long as the food key by chance.
    found.retain(|p| !p.contains(".percepts.carcass_ids "));
    let (flora, _) = tree(&flora_snapshot::encode(sim.flora()));
    positional_per_key_lists(&flora, "flora", &lens, &mut found);
    assert!(found.is_empty(), "per-key arrays saved as lists:\n{}", found.join("\n"));
}

/// **Per-key maps load by name, whatever their order, and a missing key is that key at its
/// default**: every per-key map in a real animal and plant save is written in reverse order;
/// each layer loads and saves back exactly what it saved. Then one nested entry (a founder's
/// entry for an inner key, not zero) is removed: the layer loads as the same save with that
/// entry at zero, not as anything else.
#[test]
fn per_key_maps_load_by_name_in_any_order_and_a_missing_key_is_its_default() {
    let (sim, _) = with_colony();
    let sets = key_sets();

    let saved = sim.fauna().save();
    let (v, rest) = tree(&saved);
    let mut reversed = v.clone();
    assert!(reverse_per_key_maps(&mut reversed, &sets) >= 3, "fixture: the animal save has per-key maps");
    let back = saved::decode_fauna(&untree(&reversed, &rest)).expect("reordered keys load");
    assert!(back.save() == saved, "the animal layer reads per-key maps by name, not position");

    let (field, founder, inner) = nested_nonzero_entry(&v, &sets).expect("fixture: a nested per-key entry that is not zero");
    let mut lacking = reversed.clone();
    let outer = get_mut(find_map(&mut lacking, &field).unwrap(), &field);
    let m = entries(get_mut(outer, &founder));
    m.retain(|(k, _)| k.as_text() != Some(inner.as_str()));
    let mut zeroed = v.clone();
    let outer = get_mut(find_map(&mut zeroed, &field).unwrap(), &field);
    let x = get_mut(get_mut(outer, &founder), &inner);
    *x = zero_like(x);
    let lacking = saved::decode_fauna(&untree(&lacking, &rest)).expect("a save lacking a key loads");
    let zeroed = saved::decode_fauna(&untree(&zeroed, &rest)).expect("the same save with that entry at zero");
    assert!(lacking.save() == zeroed.save(), "{field}[{founder}][{inner}] missing loads at zero, the rest by name");
    assert!(lacking.save() != saved, "fixture: the removed entry was not zero");

    let saved = flora_snapshot::encode(sim.flora());
    let (mut v, _) = tree(&saved);
    assert!(reverse_per_key_maps(&mut v, &sets) >= 3, "fixture: the plant save has per-key maps");
    let back = flora_snapshot::decode(&encode(&v)).expect("reordered keys load");
    assert!(flora_snapshot::encode(&back) == saved, "the plant layer reads per-key maps by name, not position");
}

// ------------------------------------------------------------------ compact grids

/// **The per-cell plant records stay compact**: the plant save's `ground` and `sky` are single
/// binary entries, and between a plain and one with four times the cells (same stands) the
/// save grows per support face by less than halfway from a compact record to a named one
/// (both measured on the large plain's own records). Catches a per-cell field written by name.
#[test]
fn the_per_cell_plant_records_stay_compact() {
    let mut small = living(24, 8, true);
    let mut large = living(48, 16, true);
    small.step();
    large.step();
    let (ns, nl) = (small.flora().view().ground.len(), large.flora().view().ground.len());
    assert!(ns > 0 && nl >= 3 * ns, "fixture: ground records scale with the plain ({ns} → {nl})");

    let (v, _) = tree(&flora_snapshot::encode(large.flora()));
    let flora = get(&v, "flora");
    for grid in ["ground", "sky"] {
        assert!(matches!(get(flora, grid), Value::Bytes(_)), "{grid} is one compact binary entry, not {:.80?}", get(flora, grid));
    }

    let ground = large.flora().view().ground;
    let named = encode(&ground.to_vec()).len() as f64 / nl as f64;
    let packed = compact::encode(&ground.to_vec()).len() as f64 / nl as f64;
    assert!(named > 1.5 * packed, "fixture: a named record costs clearly more ({named:.1} vs {packed:.1} bytes)");
    let (ss, sl) = (flora_snapshot::encode(small.flora()).len(), flora_snapshot::encode(large.flora()).len());
    let per_face = (sl as f64 - ss as f64) / (nl - ns) as f64;
    let bound = packed + 0.5 * (named - packed);
    assert!(per_face < bound, "the plant save grows {per_face:.1} bytes per support face; compact {packed:.1}, named {named:.1}");
}

// ------------------------------------------------------------------ 6: refusals

/// The animal file `core` with one extension, the colony's, holding `blob`.
fn with_colony_blob(core: &[u8], blob: &[u8]) -> Vec<u8> {
    let mut out = core.to_vec();
    out.extend(cubarium_voxel_fauna::trailer(&[(SAVE_NAME.to_string(), blob.to_vec())]));
    out
}

/// **A colony payload from before the named codec, or of another schema, is refused by the
/// sim's loader with words saying why**: a positional schema-1 payload (postcard: its tag a
/// leading varint) names the change to field names; a named payload retagged to another
/// schema names that schema. Both are `Err`s, never panics.
#[test]
fn a_positional_or_other_schema_colony_payload_is_refused_by_name() {
    let (sim, _) = with_colony();
    let core = sim.fauna().save_core_only();
    let full = sim.fauna().save();
    let exts = cubarium_voxel_fauna::read_trailer(&full[core.len()..]).expect("fixture: the trailer");
    let blob = exts.into_iter().find(|(n, _)| n == SAVE_NAME).expect("fixture: the colony's").1;

    let positional = postcard::to_stdvec(&(1u32, Vec::<u64>::new(), 0u64)).unwrap();
    let err = format!("{:#}", saved::decode_fauna(&with_colony_blob(&core, &positional)).map(|_| ()).expect_err("a positional colony"));
    assert!(err.contains("before saves were written by field name"), "{err}");

    let other = cubarium_voxel_colony::COLONY_SCHEMA + 1;
    let err = format!("{:#}", saved::decode_fauna(&with_colony_blob(&core, &retag(&blob, other).unwrap())).map(|_| ()).expect_err("another schema"));
    assert!(err.contains(&format!("schema {other}")), "{err}");
    // The untouched payload loads, so the refusals above are the schema's.
    saved::decode_fauna(&with_colony_blob(&core, &blob)).expect("its own payload");
}

/// `load` on every cut in `cuts` of `bytes` is an `Err`: never a panic, never a load.
fn every_cut_refused(what: &str, bytes: &[u8], cuts: impl IntoIterator<Item = usize>, load: impl Fn(&[u8]) -> bool) {
    let mut bad = Vec::new();
    for cut in cuts {
        match catch_unwind(AssertUnwindSafe(|| load(&bytes[..cut]))) {
            Ok(false) => {}
            Ok(true) => bad.push(format!("{cut}: loaded")),
            Err(_) => bad.push(format!("{cut}: panicked")),
        }
    }
    assert!(bad.is_empty(), "{what} ({} bytes) cut short is not refused at: {bad:?}", bytes.len());
}

/// Every cut in the first 96 bytes, every cut in `[from, to)`, and ~200 spread over the rest.
fn cuts(len: usize, from: usize, to: usize) -> Vec<usize> {
    let mut c: Vec<usize> = (0..len.min(96)).chain(from..to.min(len)).chain((0..200).map(|k| k * len / 200)).collect();
    c.sort_unstable();
    c.dedup();
    c
}

/// **A truncated save is refused, never misread and never a panic**: the animal file (with
/// its colony trailer) and the plant file cut short at many points, every cut inside the
/// trailer included, each read through the loader a tool uses. (A cut exactly at the end of
/// the animal envelope is a well-formed file with no extensions and loads; it is left out.)
#[test]
fn a_truncated_save_is_refused_never_a_panic_or_a_load() {
    let (sim, _) = with_colony();
    let core = sim.fauna().save_core_only();
    let full = sim.fauna().save();
    assert!(full.len() > core.len() + 8, "fixture: a trailer");
    let fauna_cuts = cuts(full.len(), core.len().saturating_sub(16), full.len()).into_iter().filter(|&c| c != core.len());
    every_cut_refused("the animal file", &full, fauna_cuts, |b| saved::decode_fauna(b).is_ok());
    let flora = flora_snapshot::encode(sim.flora());
    every_cut_refused("the plant file", &flora, cuts(flora.len(), 0, 0), |b| flora_snapshot::decode(b).is_ok());
}

// ------------------------------------------------------------------ 7–8: round trips

/// **The colony comes back whole and every layer's save is stable**: the world, plant and
/// animal layers (the colony's items, stores with their masses by item, buildings, claims,
/// ids, and each colonist's job, carry and needs) saved and read back through the sim's
/// loader hold what was saved, and saving the loaded layers writes the same bytes again.
#[test]
fn the_colony_round_trips_whole_and_each_layer_saves_back_the_same() {
    let (sim, _) = with_colony();
    let (world_b, flora_b, fauna_b) = (sim.world().save(), flora_snapshot::encode(sim.flora()), sim.fauna().save());
    let (world, flora, fauna) = saved::decode(&world_b, &flora_b, &fauna_b, &[]).expect("its own save");
    assert_eq!(colony_state(&fauna), colony_state(sim.fauna()), "the colony state is what was saved");
    assert!(world.save() == world_b, "the world saves back the same");
    assert!(flora_snapshot::encode(&flora) == flora_b, "the plant layer saves back the same");
    assert!(fauna.save() == fauna_b, "the animal layer (with its colony) saves back the same");
}

/// **A loaded world steps on as the unsaved one does, colony included**: saved after the
/// colony's first ticks, read back, both step 60 more ticks (the unsaved one given fresh
/// drivers at the same tick, as the loader gives the loaded one); their colony states and
/// every layer's save agree.
#[test]
fn a_loaded_colony_world_continues_as_the_unsaved_one() {
    let (mut kept, _) = with_colony();
    let (world, flora, fauna) =
        saved::decode(&kept.world().save(), &flora_snapshot::encode(kept.flora()), &kept.fauna().save(), &[]).expect("its own save");
    let mut loaded = Sim::new(world, flora, fauna, sim_cfg(), None);
    kept.with_layers_mut(|_, _, fauna| saved::restore(fauna, &[])).expect("fresh drivers");
    for _ in 0..60 {
        kept.step();
        loaded.step();
    }
    assert_eq!(colony_state(loaded.fauna()), colony_state(kept.fauna()), "the colony continued identically");
    assert!(loaded.fauna().save() == kept.fauna().save(), "the animal layer continued identically");
    assert!(flora_snapshot::encode(loaded.flora()) == flora_snapshot::encode(kept.flora()), "the plant layer continued identically");
    assert!(loaded.world().save() == kept.world().save(), "the world continued identically");
}
