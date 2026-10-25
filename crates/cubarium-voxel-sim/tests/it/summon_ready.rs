//! SUMMON-READY (implementer's checks; the independent pass is a test-author's): the readiness
//! report on hand-built worlds, and the summon it unlocks.
//!
//! Every knob the rule reads is set here, so no shipped default is pinned: a reach that covers
//! the whole small world, a 10-minute day, the colonist's upkeep and its meat and fruit yields
//! (equal, so a unit of fruit is a unit of meat), and a vine's fruit phase longer than the
//! horizon (its standing beads count once). The need is the party's meat over `DAYS` days from
//! the provision sizing the landing uses (`colony::provisions_per_colonist`).

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::readiness::{self, Part};
use cubarium_voxel_colony::{self as colony, BioFood, LotKey};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Food, Founder, Placed};
use cubarium_voxel_flora::{Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const TOP: u32 = 2;
const W: u32 = 32;
const D: u32 = 12;
const DAYS: f64 = 2.0;
const PREY_TAKE: f64 = 0.5;
const PREY_SHARE: f64 = 0.5;
const FRUIT_SHARE: f64 = 0.1;
const PARTY: u32 = 3;

fn world() -> World {
    let day = DayClock { mode: DayMode::Off, length_min: 10.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: D, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    // The vine's rock.
    world.apply(WorldCommand::SetMaterial { x: 20, y: TOP + 1, z: 6, material: Material::Rock });
    world
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let l = &mut c.settlement.landing;
    l.party = PARTY;
    l.provisions_days = 1.5;
    l.ready.reach_m = 100.0;
    l.ready.days = DAYS;
    l.ready.prey_take = PREY_TAKE;
    l.ready.prey_share = PREY_SHARE;
    l.ready.fruit_share = FRUIT_SHARE;
    l.ready.site_step_m = 1.0;
    c.settlement.store_organic = 1e9;
    let p = &mut c.founders[Founder::Colonist.index()];
    // Upkeep high enough that one grazer's meat is a small part of the need.
    p.core.maintenance_per_s = 1e-3;
    p.yield_by_food[Food::Carrion.index()] = 0.5;
    p.yield_by_food[Food::Fruit.index()] = 0.5;
    c
}

/// A sim on the flat world with a latticevine on the rock's west face holding `beads` of fruit.
fn sim(beads: f64) -> Sim {
    let world = world();
    let mut fc = FloraConfig::default();
    fc.carrion_decomposition = 0.0;
    fc.latticevine.spread_cost = 1e12;
    fc.latticevine.sister_cost = 1e12;
    fc.latticevine.transpiration_m3_per_s = 0.0;
    fc.latticevine.fruit_s = 1e12;
    let mut flora = Flora::new(fc);
    let face = Face::new(20, TOP + 1, 6, FaceDir::NegX);
    flora.seed_vine(&world, VineSeed { root: Site { x: 19, y: TOP, z: 6 }, first: face, reserve: 1e4, lineage: None }).expect("fixture: the vine roots");
    if beads > 0.0 {
        assert!(flora.set_spur(face, SpurPhase::Fruit, beads), "fixture: the face in fruit");
    }
    let mut sim = Sim::new(world, flora, Fauna::new(config()), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

/// The party's meat over `DAYS` days, from the landing's own sizing.
fn need(sim: &Sim) -> f64 {
    colony::provisions_per_colonist(sim.fauna().config(), sim.world().config().day.day_s()) * f64::from(PARTY) * DAYS
}

fn place(sim: &mut Sim, f: Founder, x: u32, z: u32) -> u64 {
    match sim.edit(|e| e.place_animal(f, At::Face { x, y: TOP, z }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: a {f:?} body: {other:?}"),
    }
}

/// Grazers placed until `PREY_TAKE` of their meat is at least `want`; their count.
fn graze_until(sim: &mut Sim, want: f64) -> usize {
    let mut n = 0;
    let mut meat = 0.0;
    while PREY_TAKE * meat < want {
        let id = place(sim, Founder::Browser, 2 + (n as u32 % 28), 2 + (n as u32 / 28) % 8);
        meat += sim.fauna().view().animal(id).unwrap().organic();
        n += 1;
        assert!(n < 200, "fixture: grazers enough");
    }
    n
}

fn parts(r: &readiness::Readiness) -> Vec<Part> {
    r.short.iter().map(|s| s.part).collect()
}

#[test]
fn no_prey_is_not_ready_and_says_prey() {
    let mut s = sim(0.0);
    let fruit = need(&s); // fruit for the whole need: only prey can fall short
    s = sim(fruit);
    let r = s.readiness();
    assert!(!r.ready, "{r:?}");
    assert_eq!(parts(&r), vec![Part::Prey], "{r:?}");
    assert!(r.why().contains("prey"), "{}", r.why());
    assert!((r.fruit - fruit).abs() < 1e-9 * fruit, "fruit counted {} of {fruit}", r.fruit);
}

#[test]
fn prey_without_fruit_says_fruit() {
    let mut s = sim(0.0);
    let n = need(&s);
    graze_until(&mut s, n);
    let r = s.readiness();
    assert!(!r.ready);
    assert_eq!(parts(&r), vec![Part::Fruit], "{r:?}");
    assert!(r.why().contains("fruit"), "{}", r.why());
}

#[test]
fn enough_of_both_is_ready_and_too_little_food_overall_is_not() {
    // Prey for just its share and fruit for just its share: each part passes, the total fails.
    let probe = sim(0.0);
    let n = need(&probe);
    let mut s = sim(FRUIT_SHARE * n * 1.01);
    graze_until(&mut s, PREY_SHARE * n * 1.01);
    let r = s.readiness();
    assert!(r.prey + r.fruit < n, "fixture: one grazer's meat is small against the need ({r:?})");
    assert_eq!(parts(&r), vec![Part::Food], "{r:?}");
    assert!(!r.ready && r.why().contains("food"), "{}", r.why());
    // Enough of both.
    let mut s = sim(FRUIT_SHARE * n * 1.01);
    graze_until(&mut s, n);
    let r = s.readiness();
    assert!(r.ready, "{r:?}: {}", r.why());
    assert!(r.short.is_empty() && r.why().is_empty());
    assert!(r.prey >= PREY_SHARE * n && r.fruit >= FRUIT_SHARE * n && r.prey + r.fruit >= n, "{r:?}");
    assert!(r.site.is_some());
}

#[test]
fn carcasses_and_colonist_hunters_do_not_count_as_prey() {
    let probe = sim(0.0);
    let n = need(&probe);
    let mut s = sim(n);
    let before = s.readiness();
    // A carcass pool with many times the need.
    assert!(s.flora_mut().deposit_recycled(Site { x: 10, y: TOP, z: 6 }, Deposit { kind: DepositKind::Carrion, organic: 100.0 * n, mineral: 1.0, energy: 100.0 }));
    // A lineage that hunts colonists, if the roster has one.
    let threat = Founder::ALL.into_iter().find(|&f| f != Founder::Colonist && s.fauna().config().founder(f).active_hunter().is_some_and(|h| h.hunts(Founder::Colonist)));
    if let Some(f) = threat {
        let id = place(&mut s, f, 12, 6);
        assert!(!readiness::huntable(s.fauna().config(), s.fauna().view().animal(id).unwrap()));
    }
    let after = s.readiness();
    assert_eq!(after.prey, 0.0, "{after:?}");
    assert_eq!(after.prey_animals, 0);
    assert_eq!(parts(&after), parts(&before));
    assert!(!after.ready);
}

#[test]
fn summon_lands_the_party_with_provisions_and_refuses_while_not_ready() {
    let probe = sim(0.0);
    let n = need(&probe);
    // Not ready: refused in the check's words, nothing lands.
    let mut s = sim(n);
    let err = s.summon().unwrap_err();
    assert!(err.contains("prey"), "{err}");
    assert_eq!(colonists(&s), 0);
    // Ready: the party, its store and its provisions.
    graze_until(&mut s, n);
    let (r, first, count) = s.summon().expect("a ready world summons");
    assert!(r.ready && first.is_some());
    assert_eq!(count, PARTY);
    assert_eq!(colonists(&s), PARTY as usize);
    let st = colony::state(s.fauna());
    assert_eq!(st.stores.0.len(), 1, "the landing's store");
    let meat = st.stores.0[0].lot(LotKey::Bio(BioFood::Meat)).map_or(0.0, |h| h.stock.qty());
    let want = colony::provisions_per_colonist(s.fauna().config(), s.world().config().day.day_s()) * 1.5 * f64::from(PARTY);
    assert!((meat - want).abs() < 1e-9 * want, "provisions {meat} of {want}");
    // Landed near the judged site.
    let site = r.site.unwrap();
    let a = s.fauna().view().animal(first.unwrap()).unwrap().pose;
    let (dx, dz) = s.world().config().wrap_m().delta((site[0], site[2]), (a.x, a.z));
    assert!(dx.hypot(dz) < 2.0, "landed {:?} for the site {site:?}", (a.x, a.z));
}

fn colonists(s: &Sim) -> usize {
    s.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).count()
}
