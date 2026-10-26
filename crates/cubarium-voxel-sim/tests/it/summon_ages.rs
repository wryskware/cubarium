//! SUMMON-AGES (implementer's checks; an independent test-author pass follows): a landing's
//! ages. Young adults arrive at the start of their adult life, so none can age out before
//! `lifespan_draw_min − arriving_age_min` medians; mixed ages are today's arrival, unchanged.
//! Every bound comes from the config the test reads, not a shipped number.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{ArrivalAge, BodySpec, Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const TOP: u32 = 2;
const W: u32 = 32;
const D: u32 = 16;
const N: u32 = 24;

fn sim() -> Sim {
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: D, voxel_m: V, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut c = FaunaConfig::default();
    c.settlement.store_organic = 1e9;
    let mut s = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(c), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    s.set_mode(ScheduleMode::Static);
    s
}

fn at() -> [f64; 3] {
    [f64::from(W) * V / 2.0, f64::from(TOP + 1) * V, f64::from(D) * V / 2.0]
}

/// Each colonist's remaining life, in medians of the colonist's lifespan.
fn remaining(s: &Sim) -> Vec<f64> {
    let median_ticks = s.fauna().config().founder(Founder::Colonist).core.lifespan_median_s * f64::from(cubarium_voxel::TICK_HZ);
    assert!(median_ticks > 0.0, "fixture: colonists have a lifespan");
    s.fauna()
        .view()
        .animals
        .iter()
        .filter(|a| a.founder == Some(Founder::Colonist))
        .map(|a| (a.lifespan_ticks - a.age_ticks.min(a.lifespan_ticks)) as f64 / median_ticks)
        .collect()
}

fn lifespans(s: &Sim) -> Vec<(u64, u64)> {
    s.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).map(|a| (a.id, a.lifespan_ticks)).collect()
}

#[test]
fn a_young_landing_all_start_their_adult_life() {
    let mut s = sim();
    let (_, count) = s.land_with(at(), Some(N), ArrivalAge::Young).expect("the landing");
    assert!(count >= N / 2, "fixture: most of the party lands ({count})");
    let life = s.fauna().config().life;
    let (lo, hi) = cubarium_voxel_fauna::lifespan_bounds(&life);
    let m = life.arriving_age_min;
    let tick = 1.0 / (s.fauna().config().founder(Founder::Colonist).core.lifespan_median_s * f64::from(cubarium_voxel::TICK_HZ));
    let left = remaining(&s);
    assert_eq!(left.len(), count as usize);
    for r in &left {
        assert!(*r >= (lo - m) - tick && *r <= (hi - m) + tick, "remaining {r} medians outside {}..={}", lo - m, hi - m);
    }
}

#[test]
fn a_mixed_landing_is_todays_arrival_and_some_arrive_older_than_any_young_adult() {
    let mut plain = sim();
    let mut mixed = sim();
    let mut young = sim();
    plain.land(at(), Some(N)).expect("the landing");
    mixed.land_with(at(), Some(N), ArrivalAge::Mixed).expect("the landing");
    young.land_with(at(), Some(N), ArrivalAge::Young).expect("the landing");
    assert_eq!(lifespans(&plain), lifespans(&mixed), "land() is a mixed landing");
    assert_ne!(lifespans(&young), lifespans(&mixed), "the ages change the draw");
    let life = mixed.fauna().config().life;
    let floor = cubarium_voxel_fauna::lifespan_bounds(&life).0 - life.arriving_age_min;
    let short = remaining(&mixed).into_iter().filter(|r| *r < floor).count();
    assert!(short > 0, "a mixed party of {N} has someone with under {floor} medians left");
    assert!(remaining(&young).iter().all(|r| *r >= floor - 1e-6));
}

#[test]
fn a_youngster_ignores_the_age() {
    // A juvenile already draws a newborn's whole life: young or mixed, the same.
    let place = |age| {
        let mut s = sim();
        let spec = BodySpec { stage: cubarium_voxel_fauna::BodyStage::Juvenile, age, ..BodySpec::default() };
        s.edit(|e| e.place_animal(Founder::Browser, cubarium_voxel_sim::edit::At::Face { x: 4, y: TOP, z: 4 }, spec)).expect("a juvenile");
        s.fauna().view().animals.iter().map(|a| a.lifespan_ticks).collect::<Vec<_>>()
    };
    assert_eq!(place(ArrivalAge::Young), place(ArrivalAge::Mixed));
}

#[test]
fn a_body_spec_without_an_age_reads_mixed_and_writes_without_one() {
    let json = serde_json::to_value(BodySpec::default()).unwrap();
    assert!(json.get("age").is_none(), "{json}");
    let back: BodySpec = serde_json::from_value(json).unwrap();
    assert_eq!(back.age, ArrivalAge::Mixed);
    let young: BodySpec = serde_json::from_value(serde_json::json!({"stage": "adult", "fullness": null, "group": "auto", "heading_rad": 0.0, "age": "young"})).unwrap();
    assert_eq!(young.age, ArrivalAge::Young);
    assert_eq!(serde_json::to_value(ArrivalAge::Mixed).unwrap(), serde_json::json!("mixed"));
}
