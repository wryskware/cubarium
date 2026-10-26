//! NO-WILD-CARRION (independent tests; Wrysk 2026-10-24: colonists "shouldnt be eating rotting
//! food", their meat comes from hunts through the colony's stores). The mouth rule, below any
//! behaviour: a body whose controller always says `feed` stands on ground carpeted with carrion.
//!
//! - The shipped colonist's mouth never takes it.
//! - Every other lineage whose diet holds carrion still does, under the shipped config and
//!   under a config written before the switch existed (the field absent from every founder).
//! - Under that old config the colonist bites too: a document without the field reads as it
//!   did before the field.
//!
//! The lineage list is read from the config (every diet with carrion), not written out.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};

use cubarium_voxel_fauna::{
    Actions, Activity, BodySpec, Fauna, FaunaConfig, Food, Founder, Placed, Scripted, Spot,
};

const W: u32 = 24;
const D: u32 = 12;
const TOP: u32 = 2;

fn flat_world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 10,
        depth: D,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A frondgrazer carcass (its pool and its record) on every ground face, nothing rotting it
/// away: wherever a mouth lands, a carcass is under it, and the pools change only by what is
/// eaten.
fn carpeted() -> Flora {
    let mut fc = FloraConfig::default();
    fc.carrion_decomposition = 0.0;
    let mut flora = Flora::new(fc);
    for z in 0..D {
        for x in 0..W {
            let deposit = Deposit { kind: DepositKind::Carrion, organic: 1.0, mineral: 0.05, energy: 2.0 };
            assert!(flora.deposit(Site { x, y: TOP, z }, deposit));
            let carcass = cubarium_voxel_flora::Carcass { lineage: Founder::Browser.index() as u8, heading_rad: 0.0, organic: 1.0 };
            assert!(flora.lay_carcass(Site { x, y: TOP, z }, carcass));
        }
    }
    flora
}

fn ground_carrion(flora: &Flora) -> f64 {
    let fv = flora.view();
    (0..D).flat_map(|z| (0..W).map(move |x| Site { x, y: TOP, z })).filter_map(|s| fv.ground_at(s)).map(|g| g.carrion).sum()
}

/// One hungry, awake `founder` mid-world whose controller always feeds, 40 ticks: (carrion bites
/// booked, ground carrion lost).
fn feeding_on_carrion(mut config: FaunaConfig, founder: Founder) -> (u64, f64) {
    // Awake whatever the hour: a resting body does not feed, and rhythm is not under test.
    config.founders[founder.index()].active = Activity::Always;
    let world = flat_world();
    let mut flora = carpeted();
    let mut fauna = Fauna::new(config);
    fauna.set_births_enabled(false);
    // A grown body with its stomach empty (room for a bite) and its reserve low.
    let spec = BodySpec { fullness: Some(0.3), stomach: Some(0.0), ..BodySpec::default() };
    let id = match fauna.place_body(&world, &flora, founder, Spot::Face(Site { x: W / 2, y: TOP, z: D / 2 }), spec) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: a {founder:?} is placed: {other:?}"),
    };
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]))));
    fauna.body_mut(id).eating = true;
    let before = ground_carrion(&flora);
    for _ in 0..40 {
        fauna.step(&world, &mut flora);
        fauna.body_mut(id).eating = true;
    }
    assert!(fauna.view().animal(id).is_some(), "fixture: the {founder:?} lives through the window");
    (fauna.view().ledger.bites_by_food[Food::Carrion.index()], before - ground_carrion(&flora))
}

/// The shipped config as a document from before the switch: `scavenge_carrion` removed from
/// every founder's physiology, then read back.
fn config_without_the_switch() -> FaunaConfig {
    let mut doc = serde_json::to_value(FaunaConfig::default()).expect("the config serializes");
    let founders = doc["founders"].as_array_mut().expect("founders are a list");
    assert_eq!(founders.len(), Founder::COUNT);
    for f in founders {
        let removed = f.as_object_mut().expect("a founder is a map").remove("scavenge_carrion");
        assert!(removed.is_some(), "fixture: the field was there to remove");
    }
    serde_json::from_value(doc).expect("a config without the switch reads")
}

#[test]
fn only_the_colonists_mouth_refuses_ground_carrion_and_old_configs_read_as_before() {
    let shipped = FaunaConfig::default();
    // Every lineage whose diet holds carrion, and the colonist whatever its diet says.
    let eaters: Vec<Founder> = Founder::ALL
        .into_iter()
        .filter(|&f| f == Founder::Colonist || shipped.founder(f).diet.eats(Food::Carrion))
        .collect();
    // Founder::Chorister is the Veilhound.
    for f in [Founder::Seedporter, Founder::Chorister, Founder::Lanternjaw] {
        assert!(eaters.contains(&f), "fixture: the {f:?} eats carrion ({eaters:?})");
    }
    let old = config_without_the_switch();
    for &f in &eaters {
        let (bites, lost) = feeding_on_carrion(shipped, f);
        if f == Founder::Colonist {
            assert_eq!(bites, 0, "the shipped colonist's mouth bites no ground carrion");
            assert_eq!(lost, 0.0, "the carcass pools under the colonist are untouched");
        } else {
            assert!(bites > 0 && lost > 0.0, "a {f:?} still eats ground carrion (bites {bites}, lost {lost})");
        }
        let (bites, lost) = feeding_on_carrion(old, f);
        assert!(bites > 0 && lost > 0.0, "a config without the switch: a {f:?} eats ground carrion as before (bites {bites}, lost {lost})");
    }
}
