//! SUMMON-AGES-TESTS (independent of the implementer's session test): the summon edit's ages on
//! the app's path (`colony_edit_value`, the loop's own edit handling). Requirements:
//! - `{"op": "summon"}` without `ages` lands **young adults**, exactly as `"ages": "young"`;
//!   `"mixed"` lands a steady population's ages;
//! - an unknown value (`"old"`, or `"Young"` in the wrong case) is refused with a plain reason,
//!   lands nobody and places no store, and does not use up the world's one summon;
//! - after a landing, a second summon (either age) is refused and lands nobody.
//!
//! The life law is set here and tight (`[0.9, 1.1]` medians, `m = 0.1`): a young adult has
//! `0.8..=1.0` medians left, a mixed arrival under 0.8 with odds ≈ 0.89 each.

use cubarium_session::colony_edit_value;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::colony;
use cubarium_voxel_sim::colony::query::EditReply;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};
use serde_json::{Value, json};

const PARTY: u32 = 4;
const LO: f64 = 0.9;
const HI: f64 = 1.1;
const M: f64 = 0.1;
const MEDIAN_S: f64 = 3600.0;

fn sim() -> Sim {
    let (w, d) = (32u32, 12u32);
    let mut world = World::empty(VoxelConfig { width: w, height: 8, depth: d, voxel_m: 0.25, ..VoxelConfig::default() });
    for z in 0..d {
        for x in 0..w {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: 1, z, material: Material::Soil });
        }
    }
    let mut c = FaunaConfig::default();
    c.life.lifespan_shape = 6.0;
    c.life.lifespan_draw_min = LO;
    c.life.lifespan_draw_max = HI;
    c.life.arriving_age_min = M;
    c.founders[Founder::Colonist.index()].core.lifespan_median_s = MEDIAN_S;
    let k = &mut c.settlement.landing;
    k.party = PARTY;
    k.provisions_days = 0.5;
    k.ready.days = 0.0;
    k.ready.born_share = 0.0;
    c.settlement.store_organic = 1e9;
    let mut s = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(c), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    s.set_mode(ScheduleMode::Static);
    s
}

fn summon(s: &mut Sim, ages: Option<Value>) -> EditReply {
    let mut op = json!({"op": "summon"});
    if let Some(a) = ages {
        op["ages"] = a;
    }
    serde_json::from_value(colony_edit_value(s, &json!({ "colony": op }))).expect("an edit reply")
}

/// The colonists' (id, lifespan, age) and their remaining lives in medians.
fn colonists(s: &Sim) -> Vec<(u64, u64, u64)> {
    s.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).map(|a| (a.id, a.lifespan_ticks, a.age_ticks)).collect()
}

fn remaining(s: &Sim) -> Vec<f64> {
    let median = MEDIAN_S * f64::from(cubarium_voxel::TICK_HZ);
    colonists(s).iter().map(|(_, l, a)| l.saturating_sub(*a) as f64 / median).collect()
}

fn tick() -> f64 {
    1.0 / (MEDIAN_S * f64::from(cubarium_voxel::TICK_HZ))
}

#[test]
fn a_summon_without_ages_lands_young_adults_and_mixed_lands_mixed() {
    let mut plain = sim();
    let r = summon(&mut plain, None);
    assert!(r.ok && r.count == PARTY, "fixture: the ready world summons: {r:?}");
    let mut young = sim();
    assert!(summon(&mut young, Some(json!("young"))).ok);
    let mut mixed = sim();
    assert!(summon(&mut mixed, Some(json!("mixed"))).ok);

    assert_eq!(colonists(&plain), colonists(&young), "a summon without ages is a young summon, body for body");
    for r in remaining(&plain) {
        assert!(r >= LO - M - tick() && r <= HI - M + tick(), "a default summon's colonist has {r} medians left, outside {}..={}", LO - M, HI - M);
    }
    let left = remaining(&mixed);
    assert_eq!(left.len(), PARTY as usize);
    assert!(left.iter().any(|r| *r < LO - M - tick()), "\"mixed\" landed {PARTY} young adults: {left:?}");
}

#[test]
fn an_unknown_age_is_refused_lands_nobody_and_leaves_the_one_summon() {
    let mut s = sim();
    for bad in [json!("old"), json!("Young"), json!(3)] {
        let r = summon(&mut s, Some(bad.clone()));
        assert!(!r.ok && r.count == 0 && r.id.is_none(), "{bad}: {r:?}");
        let why = r.error.unwrap_or_default();
        assert!(!why.trim().is_empty(), "{bad}: refused without a reason");
        assert!(colonists(&s).is_empty(), "{bad}: a refused summon landed someone");
        assert!(colony::state(s.fauna()).stores.0.is_empty(), "{bad}: a refused summon placed a store");
    }
    // The refusals did not use up the world's one summon; a valid one still lands the party.
    let r = summon(&mut s, Some(json!("mixed")));
    assert!(r.ok && r.count == PARTY, "a valid summon after refusals: {r:?}");
    let before = colonists(&s);
    // One party a world, whatever the ages asked.
    for again in [None, Some(json!("young")), Some(json!("mixed"))] {
        let r = summon(&mut s, again.clone());
        assert!(!r.ok && r.count == 0, "a second summon ({again:?}) was not refused: {r:?}");
        assert_eq!(colonists(&s), before, "a second summon ({again:?}) changed the colonists");
    }
}
