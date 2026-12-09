//! SAVE-103-TESTS (independent pass): admitting lineages added since a fauna schema-103 save
//! (`arrival::admit_added` and `saved::decode_fauna_in_world`).
//!
//! Every expected count, group, ceiling and body equivalent is worked by hand from explicit
//! test settings (`reference_land_m2 = 0.0` for land scale 1, or `reference_land_m2 = 2.0` on an
//! 8 × 8 plain at 0.25 m = 4.0 m² dry land for land scale 2, with explicit `founding_count`,
//! `arrival_group` and `founding_per_world` values).

use cubarium_voxel::statecodec;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::arrival::{ArrivalRecord, ArrivalState};
use cubarium_voxel_fauna::{ArrivalMode, Fauna, FaunaConfig, Founder, Founding};
use cubarium_voxel_flora::Flora;

use crate::{arrival, habitat, saved};

/// An 8 × 12 × 8 dry soil plain at 0.25 m: 64 dry support faces × 0.0625 m² = 4.0 m² of land.
fn dry_plain_4m2() -> (World, Flora) {
    let mut world = World::empty(VoxelConfig {
        width: 8,
        height: 12,
        depth: 8,
        voxel_m: 0.25,
        ..VoxelConfig::default()
    });
    for z in 0..8 {
        for x in 0..8 {
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let land = habitat::land_m2(&world, &habitat::support_sites(&world));
    assert_eq!(land, 4.0, "fixture: 8 × 8 dry cells at 0.25 m is 4.0 m²");
    (world, Flora::new(Default::default()))
}

/// Base config with arrival by capacity on, unscaled land (`reference_land_m2 = 0.0`), and both
/// new lineages explicitly zeroed until a test sets its own numbers.
fn base_config() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.founding.reference_land_m2 = 0.0;
    cfg.founding.arrival.mode = ArrivalMode::ByCapacity;
    cfg.founding.arrival.check_days = 2.5;
    for f in [Founder::Rimling, Founder::Skewgaze] {
        cfg.founders[f.index()].founding_count = 0;
        cfg.founders[f.index()].arrival_group = 0;
        cfg.founders[f.index()].founding_per_world = false;
    }
    cfg.founders[Founder::Rimling.index()].founding = Founding::Pods;
    cfg.founders[Founder::Skewgaze.index()].founding = Founding::Bodies;
    cfg
}

/// Opens a pre-104 roster holding `Browser` so `Arrivals::on()` is true while `Rimling` and
/// `Skewgaze` remain `Off`.
fn open_pre_104_roster(world: &World, flora: &Flora, fauna: &mut Fauna) {
    let mut groups = [(ArrivalState::Off, 0usize); Founder::COUNT];
    let mut ceilings = [0usize; Founder::COUNT];
    groups[Founder::Browser.index()] = (ArrivalState::Pending, 3);
    ceilings[Founder::Browser.index()] = 9;
    arrival::open(world, flora, fauna, groups, ceilings);
    assert_eq!(fauna.arrivals().of(Founder::Rimling).state, ArrivalState::Off);
    assert_eq!(fauna.arrivals().of(Founder::Skewgaze).state, ArrivalState::Off);
}

/// Encodes `fauna`, retags the envelope to schema 103, and loads it back through `Fauna::load`.
fn loaded_as_103(fauna: &Fauna) -> Fauna {
    let bytes_103 = statecodec::retag(&fauna.save(), 103).expect("named envelope");
    let loaded = Fauna::load(&bytes_103).expect("retagged 103 loads");
    assert_eq!(loaded.added_since_save(), &[Founder::Rimling, Founder::Skewgaze]);
    loaded
}

/// Both added lineages are admitted as `Pending` with hand-worked `group`, `ceiling` and
/// `group_bodies` (including Rimling's `group.min(wanted)` clamp, Skewgaze's fixed pair group of
/// 2, land scaling vs `founding_per_world`, scheduling `next_check_s` when absent, a second call
/// doing nothing, and `saved::decode_fauna_in_world` running admission on load).
#[test]
fn admit_added_puts_rimling_and_skewgaze_pending_with_hand_worked_groups_ceilings_and_second_call_idempotence() {
    let (world, flora) = dry_plain_4m2();
    let clocks = world.config().ecology_clocks();

    // Case 1: reference_land_m2 = 0 -> scale 1. Rimling count 12, arrival_group 5 -> group 5,
    // ceiling 12, group_bodies 5.0. Skewgaze count 6, arrival_group 9 -> pair group 2, ceiling 6,
    // group_bodies 2.0. Clearing next_check_s beforehand checks that admission schedules a check.
    let mut cfg = base_config();
    cfg.founders[Founder::Rimling.index()].founding_count = 12;
    cfg.founders[Founder::Rimling.index()].arrival_group = 5;
    cfg.founders[Founder::Skewgaze.index()].founding_count = 6;
    cfg.founders[Founder::Skewgaze.index()].arrival_group = 9;
    let mut saved_layer = Fauna::new(cfg);
    open_pre_104_roster(&world, &flora, &mut saved_layer);
    saved_layer.arrivals_mut().next_check_s = None;
    let browser_before = *saved_layer.arrivals().of(Founder::Browser);

    let mut fauna = loaded_as_103(&saved_layer);
    let admitted = arrival::admit_added(&world, &mut fauna).expect("roster by capacity admits");
    assert_eq!(admitted, vec![Founder::Rimling, Founder::Skewgaze]);
    assert!(fauna.added_since_save().is_empty(), "admit_added drains added_since_save");
    assert_eq!(fauna.arrivals().of(Founder::Browser), &browser_before, "existing lineage untouched");

    let rim = *fauna.arrivals().of(Founder::Rimling);
    assert_eq!(
        (rim.state, rim.group, rim.ceiling, rim.group_bodies),
        (ArrivalState::Pending, 5, 12, 5.0),
        "rimling: {rim:?}",
    );
    let sk = *fauna.arrivals().of(Founder::Skewgaze);
    assert_eq!(
        (sk.state, sk.group, sk.ceiling, sk.group_bodies),
        (ArrivalState::Pending, 2, 6, 2.0),
        "skewgaze: {sk:?}",
    );
    assert_eq!(
        fauna.arrivals().next_check_s,
        Some(arrival::now_s(&world) + 2.5 * clocks.day_s),
        "next_check_s scheduled when none was pending",
    );

    // A second call admits nothing and does not overwrite subsequent state changes.
    fauna.arrivals_mut().lineages[Founder::Rimling.index()].state = ArrivalState::Arrived;
    assert_eq!(arrival::admit_added(&world, &mut fauna), Ok(Vec::new()), "second call admits nothing");
    assert_eq!(fauna.arrivals().of(Founder::Rimling).state, ArrivalState::Arrived);

    // Case 2: reference_land_m2 = 2.0 on 4.0 m² dry land -> land scale = 2.0.
    // Rimling: founding_per_world = false, founding_count = 3 -> wanted = 6; arrival_group = 10
    // clamps to min(10, 6) = 6. Skewgaze: founding_per_world = true, founding_count = 2 ->
    // unscaled wanted = 2, group = 2. Checked through the game's load path decode_fauna_in_world.
    let mut cfg = base_config();
    cfg.founding.reference_land_m2 = 2.0;
    cfg.founders[Founder::Rimling.index()].founding_count = 3;
    cfg.founders[Founder::Rimling.index()].arrival_group = 10;
    cfg.founders[Founder::Skewgaze.index()].founding_count = 2;
    cfg.founders[Founder::Skewgaze.index()].founding_per_world = true;
    let mut saved_layer = Fauna::new(cfg);
    open_pre_104_roster(&world, &flora, &mut saved_layer);

    let bytes_104 = saved_layer.save();
    let bytes_103 = statecodec::retag(&bytes_104, 103).expect("named envelope");
    let via_game_load = saved::decode_fauna_in_world(&bytes_103, &world).expect("103 loads in world");
    assert!(via_game_load.added_since_save().is_empty());
    let rim = *via_game_load.arrivals().of(Founder::Rimling);
    assert_eq!(
        (rim.state, rim.group, rim.ceiling, rim.group_bodies),
        (ArrivalState::Pending, 6, 6, 6.0),
        "scaled rimling clamped to wanted: {rim:?}",
    );
    let sk = *via_game_load.arrivals().of(Founder::Skewgaze);
    assert_eq!(
        (sk.state, sk.group, sk.ceiling, sk.group_bodies),
        (ArrivalState::Pending, 2, 2, 2.0),
        "per-world skewgaze unscaled: {sk:?}",
    );

    // A 104 save with Rimling and Skewgaze Off is left Off by decode_fauna_in_world.
    let via_104 = saved::decode_fauna_in_world(&bytes_104, &world).expect("104 loads in world");
    assert_eq!(via_104.arrivals().of(Founder::Rimling).state, ArrivalState::Off);
    assert_eq!(via_104.arrivals().of(Founder::Skewgaze).state, ArrivalState::Off);
}

/// A world whose arrival roster is wholly off (`Arrivals::on()` false: founded with everything at
/// once), or whose config mode is `AtFounding`, admits nothing on a 103 load.
#[test]
fn admit_added_admits_nothing_when_roster_is_wholly_off_or_mode_is_at_founding() {
    let (world, flora) = dry_plain_4m2();

    // Roster wholly off (`Arrivals::on() == false`), even with `ByCapacity` and positive counts.
    let mut cfg = base_config();
    cfg.founders[Founder::Rimling.index()].founding_count = 10;
    cfg.founders[Founder::Rimling.index()].arrival_group = 4;
    cfg.founders[Founder::Skewgaze.index()].founding_count = 4;
    let saved_off = Fauna::new(cfg);
    assert!(!saved_off.arrivals().on(), "fixture: roster wholly off");

    let mut loaded = loaded_as_103(&saved_off);
    assert!(arrival::admit_added(&world, &mut loaded).is_err(), "empty roster refuses admission");
    assert!(!loaded.arrivals().on());
    assert_eq!(loaded.arrivals().of(Founder::Rimling).state, ArrivalState::Off);
    assert_eq!(loaded.arrivals().of(Founder::Skewgaze).state, ArrivalState::Off);
    assert_eq!(loaded.arrivals().next_check_s, None);
    assert!(loaded.added_since_save().is_empty(), "added list still consumed");

    // And the game's load path still loads an all-at-once 103 save without failing.
    let bytes_off_103 = statecodec::retag(&saved_off.save(), 103).expect("named envelope");
    let game_loaded = saved::decode_fauna_in_world(&bytes_off_103, &world).expect("all-at-once 103 save loads");
    assert!(!game_loaded.arrivals().on());

    // Roster has entries, but arrival mode is AtFounding (`!by_capacity()`).
    let mut cfg = base_config();
    cfg.founding.arrival.mode = ArrivalMode::AtFounding;
    cfg.founders[Founder::Rimling.index()].founding_count = 10;
    cfg.founders[Founder::Skewgaze.index()].founding_count = 4;
    let mut saved_at_founding = Fauna::new(cfg);
    open_pre_104_roster(&world, &flora, &mut saved_at_founding);

    let mut loaded = loaded_as_103(&saved_at_founding);
    assert!(arrival::admit_added(&world, &mut loaded).is_err(), "AtFounding mode refuses admission");
    assert_eq!(loaded.arrivals().of(Founder::Rimling).state, ArrivalState::Off);
    assert_eq!(loaded.arrivals().of(Founder::Skewgaze).state, ArrivalState::Off);
}

/// A lineage record already not `Off` (`Pending` or `Arrived`) is left untouched; a skewgaze
/// count under 2 (`0` or `1`) or a founding count of `0` is not admitted; an `arrival_group` of
/// `0` on a positive non-skewgaze count defaults `group` to `wanted`.
#[test]
fn admit_added_preserves_non_off_records_and_skips_zero_or_singleton_skewgaze_counts() {
    let (world, flora) = dry_plain_4m2();

    // Subcase 1: Rimling already Arrived, Skewgaze Off -> only Skewgaze admitted; Rimling kept.
    let mut cfg = base_config();
    cfg.founders[Founder::Rimling.index()].founding_count = 20;
    cfg.founders[Founder::Rimling.index()].arrival_group = 5;
    cfg.founders[Founder::Skewgaze.index()].founding_count = 4;
    let mut saved_layer = Fauna::new(cfg);
    open_pre_104_roster(&world, &flora, &mut saved_layer);
    let kept_rimling = ArrivalRecord {
        state: ArrivalState::Arrived,
        group: 3,
        ceiling: 7,
        group_bodies: 3.0,
        arrived_s: Some(45.0),
        arrived_bodies: 7,
        arrived_units: 7,
        ..ArrivalRecord::default()
    };
    saved_layer.arrivals_mut().lineages[Founder::Rimling.index()] = kept_rimling;

    let mut loaded = loaded_as_103(&saved_layer);
    assert_eq!(arrival::admit_added(&world, &mut loaded), Ok(vec![Founder::Skewgaze]));
    assert_eq!(loaded.arrivals().of(Founder::Rimling), &kept_rimling, "existing Arrived record untouched");
    assert_eq!(
        (loaded.arrivals().of(Founder::Skewgaze).state, loaded.arrivals().of(Founder::Skewgaze).group, loaded.arrivals().of(Founder::Skewgaze).ceiling),
        (ArrivalState::Pending, 2, 4),
    );

    // Subcase 2: Skewgaze already Pending with check history, Rimling Off with arrival_group = 0
    // and founding_count = 8 -> only Rimling admitted with group = wanted = 8; Skewgaze kept.
    let mut cfg = base_config();
    cfg.founders[Founder::Rimling.index()].founding_count = 8;
    cfg.founders[Founder::Rimling.index()].arrival_group = 0;
    cfg.founders[Founder::Skewgaze.index()].founding_count = 6;
    let mut saved_layer = Fauna::new(cfg);
    open_pre_104_roster(&world, &flora, &mut saved_layer);
    let kept_skewgaze = ArrivalRecord {
        state: ArrivalState::Pending,
        group: 2,
        ceiling: 10,
        group_bodies: 2.0,
        checks: 3,
        ready_checks: 2,
        ..ArrivalRecord::default()
    };
    saved_layer.arrivals_mut().lineages[Founder::Skewgaze.index()] = kept_skewgaze;

    let mut loaded = loaded_as_103(&saved_layer);
    assert_eq!(arrival::admit_added(&world, &mut loaded), Ok(vec![Founder::Rimling]));
    assert_eq!(loaded.arrivals().of(Founder::Skewgaze), &kept_skewgaze, "existing Pending record untouched");
    assert_eq!(
        (loaded.arrivals().of(Founder::Rimling).state, loaded.arrivals().of(Founder::Rimling).group, loaded.arrivals().of(Founder::Rimling).ceiling),
        (ArrivalState::Pending, 8, 8),
    );

    // Subcase 3: Rimling founding_count = 0 and Skewgaze founding_count = 1 (< 2) -> neither
    // admitted, both stay Off.
    let mut cfg = base_config();
    cfg.founders[Founder::Rimling.index()].founding_count = 0;
    cfg.founders[Founder::Rimling.index()].arrival_group = 4;
    cfg.founders[Founder::Skewgaze.index()].founding_count = 1;
    let mut saved_layer = Fauna::new(cfg);
    open_pre_104_roster(&world, &flora, &mut saved_layer);

    let mut loaded = loaded_as_103(&saved_layer);
    assert_eq!(arrival::admit_added(&world, &mut loaded), Ok(Vec::new()));
    assert_eq!(loaded.arrivals().of(Founder::Rimling).state, ArrivalState::Off);
    assert_eq!(loaded.arrivals().of(Founder::Skewgaze).state, ArrivalState::Off);
}
