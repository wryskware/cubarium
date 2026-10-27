//! SUMMON-AGES-TESTS: the independent pass over the landing party's ages (Wrysk 2026-10-25:
//! "on an easy start theyre all young adults, but on a different start youd have a mix").
//! Written from the requirements, not the implementation's output:
//! - `Sim::summon()` lands **young adults**: every colonist's whole life is a newborn draw
//!   `L` in `[lifespan_draw_min, lifespan_draw_max]` medians and its age exactly
//!   `m = arriving_age_min` medians, so its remaining life is `(L − m)` medians;
//! - `summon_with(Mixed)`, `land` and `spawn_colonist` keep the steady-population ages, whose
//!   remaining life `(L − m)·U` falls below the young floor `lo − m` for most bodies;
//! - a young adult's `L` is the **newborn** law (not the length-biased arrival law): a
//!   juvenile twin (same id, site and tick, so the same draw) lives `L`, the young adult
//!   `L − m`.
//!
//! Every knob the rule reads is set here. The law is tight (`[0.9, 1.1]` medians, `m = 0.1`):
//! a young adult has `0.8..=1.0` medians left, while a mixed arrival has under 0.8 with
//! probability `≈ 0.8 / (L − m) ≈ 0.89`, so a party of `PARTY` mixed arrivals all above the
//! young floor (a false pass of "mixed is young") has odds near `0.11^PARTY`.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{ArrivalAge, BodySpec, BodyStage, Fauna, FaunaConfig, Founder, Placed};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const TOP: u32 = 2;
const W: u32 = 32;
const D: u32 = 16;
const PARTY: u32 = 5;
const LO: f64 = 0.9;
const HI: f64 = 1.1;
const M: f64 = 0.1;
const MEDIAN_S: f64 = 3600.0;

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.life.lifespan_shape = 6.0;
    c.life.lifespan_draw_min = LO;
    c.life.lifespan_draw_max = HI;
    c.life.arriving_age_min = M;
    for f in [Founder::Colonist, Founder::Browser] {
        c.founders[f.index()].core.lifespan_median_s = MEDIAN_S;
    }
    let k = &mut c.settlement.landing;
    k.party = PARTY;
    k.provisions_days = 0.5;
    k.ready.days = 0.0; // nothing asked of the reach: a bare world is ready
    k.ready.born_share = 0.0;
    c.settlement.store_organic = 1e9;
    c
}

fn sim() -> Sim {
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: D, voxel_m: V, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut s = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config()), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    s.set_mode(ScheduleMode::Static);
    s
}

fn median_ticks() -> f64 {
    MEDIAN_S * f64::from(cubarium_voxel::TICK_HZ)
}

/// Each colonist's remaining life at arrival, in medians (`lifespan − age`; age starts at 0).
fn remaining(s: &Sim) -> Vec<f64> {
    s.fauna()
        .view()
        .animals
        .iter()
        .filter(|a| a.founder == Some(Founder::Colonist))
        .map(|a| a.lifespan_ticks.saturating_sub(a.age_ticks) as f64 / median_ticks())
        .collect()
}

/// One tick, in medians: the draw rounds to whole ticks.
fn tick() -> f64 {
    1.0 / median_ticks()
}

fn assert_young(left: &[f64], what: &str) {
    assert!(!left.is_empty(), "{what}: nobody landed");
    for r in left {
        assert!(
            *r >= LO - M - tick() && *r <= HI - M + tick(),
            "{what}: a colonist has {r} medians left, outside a young adult's {}..={}",
            LO - M,
            HI - M
        );
    }
}

fn below_young_floor(left: &[f64]) -> usize {
    left.iter().filter(|r| **r < LO - M - tick()).count()
}

/// `Sim::summon()` (the game's default) lands young adults; `summon_with(Young)` is the same
/// landing body for body.
#[test]
fn summon_lands_young_adults_every_one_with_its_adult_life_ahead() {
    let mut s = sim();
    assert!(s.readiness().ready, "fixture: a bare world asking no days of food is ready: {}", s.readiness().why());
    let (_, _, count) = s.summon().expect("a ready world summons");
    assert_eq!(count, PARTY, "fixture: the whole party lands");
    let left = remaining(&s);
    assert_eq!(left.len(), PARTY as usize);
    assert_young(&left, "summon()");

    let mut t = sim();
    t.summon_with(ArrivalAge::Young).expect("a ready world summons");
    let ids = |s: &Sim| s.fauna().view().animals.iter().map(|a| (a.id, a.lifespan_ticks, a.age_ticks)).collect::<Vec<_>>();
    assert_eq!(ids(&s), ids(&t), "summon() is summon_with(Young)");
}

/// Mixed ages stay a steady population's: `summon_with(Mixed)`, and the dev/quick paths `land`
/// and `spawn_colonist` (which keep mixed), each put someone below a young adult's floor.
#[test]
fn mixed_summon_land_and_spawn_colonist_keep_a_steady_populations_ages() {
    let mut s = sim();
    s.summon_with(ArrivalAge::Mixed).expect("a ready world summons");
    let left = remaining(&s);
    assert_eq!(left.len(), PARTY as usize);
    assert!(below_young_floor(&left) > 0, "summon_with(Mixed): all {PARTY} have a young adult's life left: {left:?}");
    // A steady population's remaining life is a share of `L − m`: never above the young roof.
    assert!(left.iter().all(|r| *r <= HI - M + tick()), "summon_with(Mixed): {left:?}");

    let mut s = sim();
    let at = [f64::from(W) * V / 2.0, f64::from(TOP + 1) * V, f64::from(D) * V / 2.0];
    s.land(at, Some(PARTY)).expect("a landing");
    let left = remaining(&s);
    assert!(left.len() >= 2, "fixture: the landing put down a party ({left:?})");
    assert!(below_young_floor(&left) > 0, "land(): all have a young adult's life left (land must stay mixed): {left:?}");

    let mut s = sim();
    for i in 0..PARTY {
        s.spawn_colonist(At::Face { x: 4 + 4 * i, y: TOP, z: 8 }, 0.0).expect("a colonist");
    }
    let left = remaining(&s);
    assert!(below_young_floor(&left) > 0, "spawn_colonist: all have a young adult's life left (it must stay mixed): {left:?}");
}

/// A young adult's whole life is the **newborn** draw: its juvenile twin (the same lineage,
/// the first body of an identical world, at the same face on the same tick: the same id and
/// salt) lives `L`; the young adult has `L − m` left. A length-biased or randomly aged draw
/// would not track the twin. The mixed adult of the same twin set does not (it is the arrival
/// law), which shows the twin is a real reference and not just any value.
#[test]
fn a_young_adult_lives_its_newborn_twins_life_less_its_age_at_maturity() {
    let place = |stage, age| {
        let mut s = sim();
        let spec = BodySpec { stage, age, fullness: Some(1.0), ..BodySpec::default() };
        let id = match s.edit(|e| e.place_animal(Founder::Browser, At::Face { x: 8, y: TOP, z: 8 }, spec)) {
            Ok(Placed::Body { id, .. }) => id,
            other => panic!("fixture: a browser body: {other:?}"),
        };
        let view = s.fauna().view();
        let a = view.animal(id).expect("placed");
        (id, a.site, a.lifespan_ticks - a.age_ticks)
    };
    let (jid, jsite, newborn) = place(BodyStage::Juvenile, ArrivalAge::Mixed);
    let (yid, ysite, young) = place(BodyStage::Adult, ArrivalAge::Young);
    assert_eq!((jid, jsite), (yid, ysite), "fixture: the twins share id and site");
    let l = newborn as f64 / median_ticks();
    assert!((LO - tick()..=HI + tick()).contains(&l), "fixture: the juvenile draws a newborn's life ({l} medians)");
    let want = newborn as f64 - M * median_ticks();
    assert!(
        (young as f64 - want).abs() <= 1.0,
        "a young adult has {young} ticks left; its newborn twin lives {newborn}, less m = {M} medians is {want}"
    );
    let (_, _, mixed) = place(BodyStage::Adult, ArrivalAge::Mixed);
    assert!((mixed as f64 - want).abs() > 1.0, "fixture: the mixed adult happens to match the twin ({mixed}); pick another face");
}
