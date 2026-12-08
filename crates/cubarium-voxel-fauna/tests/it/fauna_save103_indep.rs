//! SAVE-103-TESTS (independent pass): loading fauna schema-103 snapshots in the fauna layer.
//!
//! Expectations come from the SAVE-103 requirement (Wrysk 2026-12-08):
//! - `READS` / `reads` accept schemas 103 and 104, and refuse 102 and older (or 105 and newer).
//! - A schema-103 animal layer loads with its saved animals and existing roster entries intact,
//!   104-added state defaulted (empty egg bank, empty pods, zero body dose), and
//!   `Fauna::added_since_save()` naming `[Founder::Rimling, Founder::Skewgaze]`;
//!   `take_added_since_save()` drains it once.
//! - A schema-104 layer (or a freshly built layer, or a loaded 103 layer re-saved at 104) names
//!   none.
//! - An actual pre-104 schema-103 save (written before `Founder::Rimling` and `Founder::Skewgaze`
//!   existed, when `Founder::COUNT` was 11) carries 11-entry `founders` and `hunter.prey*` arrays
//!   in its CBOR config document and no `rimling` / `skewgaze` keys or `eggs` / `pods` in its
//!   state, and must also load.

use ciborium::Value;
use cubarium_voxel::statecodec::{self, Head, head};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::arrival::{ArrivalRecord, ArrivalState};
use cubarium_voxel_fauna::{Command, Fauna, FaunaConfig, Founder, READS, SCHEMA, StartingStores, reads};

/// A tiny 8 × 8 × 8 soil plain at 0.25 m (2 m square) for placing test founders.
fn tiny_plain() -> World {
    let mut world = World::empty(VoxelConfig {
        width: 8,
        height: 8,
        depth: 8,
        voxel_m: 0.25,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..8 {
        for x in 0..8 {
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    world
}

/// A small populated layer with two founder bodies and an existing pre-104 roster entry.
fn sample_layer(config: FaunaConfig) -> Fauna {
    let world = tiny_plain();
    let mut fauna = Fauna::new(config);
    assert!(fauna.apply(
        &world,
        Command::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Browser,
            stores: StartingStores::HUNGRY,
            heading_rad: 0.5,
        },
    ));
    assert!(fauna.apply(
        &world,
        Command::IntroduceFounder {
            x: 5,
            z: 5,
            founder: Founder::Blind,
            stores: StartingStores::HUNGRY,
            heading_rad: 1.25,
        },
    ));
    assert_eq!(fauna.view().animals.len(), 2, "fixture: two founder bodies placed");
    fauna.arrivals_mut().lineages[Founder::Browser.index()] = ArrivalRecord {
        state: ArrivalState::Arrived,
        group: 4,
        ceiling: 8,
        group_bodies: 4.0,
        arrived_s: Some(0.0),
        arrived_bodies: 4,
        arrived_units: 4,
        ..ArrivalRecord::default()
    };
    fauna.arrivals_mut().next_check_s = Some(720.0);
    fauna
}

/// Schema 103 retagged loads the same animals, defaults 104-only state, and reports `[Rimling,
/// Skewgaze]` once via `added_since_save` / `take_added_since_save`; schema 104 reports none;
/// schema 102 (and 105) is refused.
#[test]
fn schema_103_retagged_loads_animals_and_names_added_lineages_while_104_names_none_and_102_is_refused() {
    assert_eq!(SCHEMA, 104);
    assert_eq!(READS, [103, 104]);
    assert!(reads(103) && reads(104));
    assert!(!reads(102) && !reads(101) && !reads(105));

    let fauna = sample_layer(FaunaConfig::default());
    assert!(fauna.added_since_save().is_empty(), "a fresh layer predates nothing");

    let bytes_104 = fauna.save();
    assert_eq!(head(&bytes_104), Some(Head::Named(104)));

    // Current schema 104 loads unchanged and names no added lineages.
    let mut at_104 = Fauna::load(&bytes_104).expect("schema 104 loads");
    assert_eq!(at_104.view().animals, fauna.view().animals);
    assert_eq!(at_104.arrivals(), fauna.arrivals());
    assert!(at_104.added_since_save().is_empty());
    assert!(at_104.take_added_since_save().is_empty());

    // Retagged to 103: animals and existing roster records come back intact, 104-added state is
    // defaulted, and Rimling and Skewgaze are named once.
    let bytes_103 = statecodec::retag(&bytes_104, 103).expect("named envelope");
    assert_eq!(head(&bytes_103), Some(Head::Named(103)));
    let mut at_103 = Fauna::load(&bytes_103).expect("schema 103 loads");
    assert_eq!(at_103.view().animals, fauna.view().animals);
    assert_eq!(at_103.view().ledger, fauna.view().ledger);
    assert_eq!(at_103.arrivals().of(Founder::Browser), fauna.arrivals().of(Founder::Browser));
    assert_eq!(at_103.view().rimling_stocks(), Default::default(), "no egg bank or pods");
    assert!(at_103.view().animals.iter().all(|a| a.dose == 0.0), "zero pesticide dose");
    assert_eq!(at_103.added_since_save(), &[Founder::Rimling, Founder::Skewgaze]);
    assert_eq!(at_103.take_added_since_save(), vec![Founder::Rimling, Founder::Skewgaze]);
    assert!(at_103.added_since_save().is_empty(), "take empties the added list");
    assert!(at_103.take_added_since_save().is_empty(), "a second take is empty");

    // Re-saving a loaded 103 layer writes current schema 104 and no longer flags added lineages.
    let resaved = at_103.save();
    assert_eq!(head(&resaved), Some(Head::Named(104)));
    let reloaded = Fauna::load(&resaved).expect("re-saved 104 loads");
    assert!(reloaded.added_since_save().is_empty());

    // Schema 102 and older (and unknown newer 105) remain refused.
    for refused in [102u32, 101, 105] {
        let tagged = statecodec::retag(&bytes_104, refused).expect("named envelope");
        let err = match Fauna::load(&tagged) {
            Ok(_) => panic!("schema {refused} must be refused"),
            Err(e) => format!("{e:#}"),
        };
        assert!(err.contains(&format!("schema {refused} is not {SCHEMA}")), "schema {refused}: {err}");
    }
}

fn map_field<'a>(v: &'a mut Value, key: &str) -> &'a mut Value {
    let Value::Map(m) = v else { panic!("expected map for {key}") };
    &mut m.iter_mut().find(|(k, _)| k.as_text() == Some(key)).unwrap_or_else(|| panic!("missing {key}")).1
}

fn strip_104_state_keys(v: &mut Value, fauna_root: bool) {
    match v {
        Value::Map(entries) => {
            entries.retain(|(k, _)| match k.as_text() {
                Some("eggs" | "pods") if fauna_root => false,
                Some("rimling" | "skewgaze" | "dose") => false,
                _ => true,
            });
            for (_, child) in entries {
                strip_104_state_keys(child, false);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_104_state_keys(item, false);
            }
        }
        _ => {}
    }
}

fn truncate_founder_lists(v: &mut Value, keep: usize) {
    match v {
        Value::Map(entries) => {
            for (_, child) in entries {
                truncate_founder_lists(child, keep);
            }
        }
        Value::Array(items) => {
            if items.len() == Founder::COUNT {
                items.truncate(keep);
            }
            for item in items {
                truncate_founder_lists(item, keep);
            }
        }
        _ => {}
    }
}

/// An actual schema-103 save written before RS-SEAMS added `Founder::Rimling` (index 11) and
/// `Founder::Skewgaze` (index 12) had 11 lineages (`Blind`..`Colonist`), not 13: its MessagePack
/// state had no `eggs`, `pods`, `dose`, `rimling` or `skewgaze` entries, and its CBOR config
/// document had 11-entry per-lineage arrays (`founders` and `hunter.{prey, prey_weight,
/// prey_juveniles_only, prey_ashore_only}`) and no top-level `rimling` or `skewgaze` blocks.
/// Loading that true schema-103 layout must preserve the saved animals and authored knobs, take
/// defaults for the two added lineages, and report `[Rimling, Skewgaze]` as added.
#[test]
fn a_true_pre_104_schema_103_envelope_with_eleven_lineages_in_config_and_state_loads() {
    const PRE_104_LINEAGES: usize = 11;
    assert_eq!(Founder::Rimling.index(), 11);
    assert_eq!(Founder::Skewgaze.index(), 12);

    let mut cfg = FaunaConfig::default();
    cfg.predation.hatch_suppress_m = 4.25;
    cfg.founders[Founder::Lanternjaw.index()]
        .hunter
        .as_mut()
        .expect("lanternjaw hunter")
        .prey_weight[Founder::Bellwing.index()] = 0.125;
    let fauna = sample_layer(cfg);

    let mut env: Value = statecodec::decode(&fauna.save()).expect("fauna save decodes as map");
    let control = Fauna::load(&statecodec::encode(&env)).expect("fixture: Value round-trip loads at 104");
    assert_eq!(control.view().animals, fauna.view().animals);

    // Strip 104-added state keys (`eggs`, `pods`, `dose`, `rimling`, `skewgaze`).
    strip_104_state_keys(map_field(&mut env, "fauna"), true);
    strip_104_state_keys(map_field(&mut env, "bodies"), false);

    // Strip 104-added config entries so the CBOR config matches a pre-104 schema-103 writer
    // (11 founders in every per-lineage array, no top-level `rimling`/`skewgaze`).
    let Value::Bytes(doc_bytes) = map_field(&mut env, "config") else {
        panic!("envelope config is raw CBOR bytes");
    };
    let mut cbor: Value = ciborium::from_reader(doc_bytes.as_slice()).expect("CBOR config");
    if let Value::Map(top) = &mut cbor {
        top.retain(|(k, _)| !matches!(k.as_text(), Some("rimling" | "skewgaze")));
    }
    truncate_founder_lists(&mut cbor, PRE_104_LINEAGES);
    doc_bytes.clear();
    ciborium::into_writer(&cbor, doc_bytes).unwrap();

    let bytes_103 = statecodec::retag(&statecodec::encode(&env), 103).expect("named envelope");
    assert_eq!(head(&bytes_103), Some(Head::Named(103)));

    let loaded = Fauna::load(&bytes_103).expect("a real pre-104 schema-103 save (11 lineages in config) loads");
    assert_eq!(loaded.view().animals, fauna.view().animals);
    assert_eq!(loaded.config().predation.hatch_suppress_m, 4.25, "saved pre-104 knob kept");
    let lj_hunter = loaded.config().founder(Founder::Lanternjaw).hunter.expect("lanternjaw hunter");
    assert_eq!(lj_hunter.prey_weight[Founder::Bellwing.index()], 0.125, "saved hunter prey_weight kept");
    assert!(!lj_hunter.prey[Founder::Rimling.index()] && !lj_hunter.prey[Founder::Skewgaze.index()]);
    assert_eq!(
        loaded.config().founder(Founder::Rimling),
        FaunaConfig::default().founder(Founder::Rimling),
        "added rimling physiology defaults to current",
    );
    assert_eq!(
        loaded.config().founder(Founder::Skewgaze),
        FaunaConfig::default().founder(Founder::Skewgaze),
        "added skewgaze physiology defaults to current",
    );
    assert_eq!(loaded.added_since_save(), &[Founder::Rimling, Founder::Skewgaze]);
}
