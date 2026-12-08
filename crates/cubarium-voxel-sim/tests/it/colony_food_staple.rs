//! FOOD-STAPLE (the implementer's focused checks; an independent test pass follows): meat is the
//! colony's staple.
//! - **Scavenging**: a carcass pool near a store gets a butcher designation without the player,
//!   and its meat reaches the store; one beyond `scavenge_radius_m` gets none.
//! - **Eating stored meat**: a hungry colonist eats a meat lot from the store into its gut's
//!   carrion pool.
//! - **The food order**: of a fruit lot and a meat lot it eats the one its gut gains most from
//!   per organic unit (set explicitly here), ties in key order (fruit first).
//!
//! Tiny flat dry worlds, the day clock off, real colonists (`Sim::spawn_colonist`).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, place_store, state, BioFood, DesignationKind, Dest, Job, JobKind, LotKey, Phase, Status, Stock};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Food, Founder, Placed};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{Sim, SimConfig};

const SUPPORT_Y: u32 = 2;
const V: f64 = 0.25;
const W: u32 = 64;
const D: u32 = 12;

fn flat_world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 12,
        depth: D,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=SUPPORT_Y {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn sim_with(config: FaunaConfig) -> Sim {
    let mut flora = FloraConfig::default();
    flora.carrion_decomposition = 0.0;
    Sim::new(flat_world(), Flora::new(flora), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(SUPPORT_Y + 1) * V, (f64::from(z) + 0.5) * V]
}

/// A grown frondgrazer killed at column `(x, 6)`: its dead body's id (REMAINS: its record, by
/// the dead animal's id).
fn carcass(sim: &mut Sim, x: u32) -> u64 {
    let id = match sim.edit(|e| e.place_animal(Founder::Browser, At::Face { x, y: SUPPORT_Y, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("a grazer: {other:?}"),
    };
    sim.edit(|e| cubarium_voxel_fauna::apply_hit(e.fauna, e.flora, id, 1.0, Founder::Colonist));
    assert!(pool(sim, id) > 0.0, "fixture: the dead body holds its matter");
    id
}

/// The organic matter dead body `id` still holds.
fn pool(sim: &Sim, id: u64) -> f64 {
    sim.fauna().view().remains.iter().find(|r| r.id == id).map_or(0.0, |r| r.held.organic)
}

fn lot(sim: &Sim, store: u64, food: BioFood) -> f64 {
    state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Bio(food))).map_or(0.0, |h| h.stock.qty())
}

fn butchers_at(sim: &Sim, id: u64) -> Vec<Status> {
    state(sim.fauna()).designations.list.iter().filter(|d| matches!(d.kind, DesignationKind::Butcher { remains, .. } if remains == id)).map(|d| d.status).collect()
}

/// **A carcass pool near a store is butchered without the player; one beyond the radius is
/// not.** The store at x 6, a grazer killed 1 m east of it (x 10) and one 4 m east (x 22), the
/// radius 2 m. No designation is made by hand. The near pool gets one butcher designation (never
/// two at once), meat reaches the store, and the far pool gets none and keeps its carrion.
#[test]
fn a_carcass_near_a_store_is_butchered_without_the_player() {
    let mut config = FaunaConfig::default();
    config.settlement.wood_meat.scavenge_radius_m = 2.0;
    let mut sim = sim_with(config);
    let near = carcass(&mut sim, 10);
    let far = carcass(&mut sim, 22);
    let far0 = pool(&sim, far);
    let colonist = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 8 }, 0.0).expect("a colonist");
    // FOOD-STAPLE-3: work is paced per unit of the cut; one second for the first cut here.
    let body = sim.fauna().view().animal(colonist).expect("the colonist").body;
    let cut = pool(&sim, near).min(sim.fauna().config().settlement.carry_load(body));
    sim.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 1.0 / cut;
    let store = place_store(sim.fauna_mut(), ground(6, 6), V, 1e6).expect("a store");
    let mut stored_at = None;
    for t in 0..2400 {
        sim.step();
        let live = butchers_at(&sim, near).into_iter().filter(|s| *s != Status::Done).count();
        assert!(live <= 1, "tick {t}: at most one butcher designation open at the near pool ({live})");
        assert!(butchers_at(&sim, far).is_empty(), "tick {t}: no designation beyond the radius");
        if lot(&sim, store, BioFood::Meat) > 0.0 {
            stored_at = Some(t);
            break;
        }
    }
    assert!(!butchers_at(&sim, near).is_empty(), "the near pool got a butcher designation");
    assert!(stored_at.is_some(), "its meat reached the store: job {:?}", colony::colonist(sim.fauna(), colonist).map(|c| c.1));
    assert_eq!(colony::ledger(sim.fauna()).granted_in.organic, 0.0, "nothing granted");
    assert_eq!(pool(&sim, far), far0, "the far pool is untouched");
}

/// A colonist standing at a store at its feet that holds `lots`, stored by the colonist's own
/// hauls (granted loads), then its eating latch on.
fn hungry_at_store(config: FaunaConfig, lots: &[(BioFood, f64)]) -> (Sim, u64, u64) {
    let mut sim = sim_with(config);
    let me = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist");
    let a = sim.fauna().view().animal(me).copied().unwrap();
    let store = place_store(sim.fauna_mut(), [a.pose.x, a.pose.y_m, a.pose.z], V, 1e9).expect("a store");
    for &(food, organic) in lots {
        let sid = colony::give_carry(sim.fauna_mut(), me, Stock::bio(food, Taken { organic, mineral: 0.01 * organic, energy: 10.0 * organic })).unwrap();
        sim.set_colonist_job(me, Job::haul(sid, Dest::Store(store)).at(Phase::Deliver, 0)).unwrap();
        for _ in 0..4 {
            sim.step();
        }
        assert!(lot(&sim, store, food) >= organic * (1.0 - 1e-12), "fixture: the {food:?} lot is stored");
    }
    assert!(sim.fauna_mut().set_arrival_stomach(me, 0.0));
    sim.fauna_mut().body_mut(me).eating = true;
    (sim, me, store)
}

fn carrion_pool(sim: &Sim, id: u64) -> f64 {
    sim.fauna().view().animal(id).unwrap().stomach.pools[Food::Carrion.index()].organic
}

/// **A hungry colonist eats stored meat**: with only a meat lot in the store, it takes an eat job
/// and the meat goes into its gut's carrion pool; the lot shrinks by what the colony booked eaten.
#[test]
fn a_hungry_colonist_eats_meat_from_the_store() {
    let mut config = FaunaConfig::default();
    let phys = &mut config.founders[Founder::Colonist.index()];
    // Ground scavenging is off, while stored meat remains a food for this gut.
    phys.scavenge_carrion = false;
    phys.diet = cubarium_voxel_fauna::Diet::of(&[Food::Fruit, Food::Carrion]);
    let (mut sim, me, store) = hungry_at_store(config, &[(BioFood::Meat, 50.0)]);
    let before = carrion_pool(&sim, me);
    let mut ate = false;
    for _ in 0..40 {
        sim.step();
        ate |= colony::colonist(sim.fauna(), me).is_some_and(|c| c.1.kind == JobKind::Eat);
        if colony::ledger(sim.fauna()).eaten_out.organic > 0.0 {
            break;
        }
    }
    let eaten = colony::ledger(sim.fauna()).eaten_out.organic;
    assert!(ate && eaten > 0.0, "it ate from the store (eat job {ate}, eaten {eaten})");
    assert!(carrion_pool(&sim, me) > before, "into its carrion pool");
    assert!((lot(&sim, store, BioFood::Meat) - (50.0 - eaten)).abs() <= 1e-9, "the lot lost what was eaten");
}

/// What its first feed from a store of fruit and meat takes: the lots' losses.
fn first_feed(config: FaunaConfig) -> (f64, f64) {
    let (mut sim, _, store) = hungry_at_store(config, &[(BioFood::Fruit, 50.0), (BioFood::Meat, 50.0)]);
    for _ in 0..40 {
        sim.step();
        if colony::ledger(sim.fauna()).eaten_out.organic > 0.0 {
            break;
        }
    }
    (50.0 - lot(&sim, store, BioFood::Fruit), 50.0 - lot(&sim, store, BioFood::Meat))
}

/// **The food order**: of fruit and meat it eats first the one its gut gains more from per
/// organic unit; on a tie, fruit (key order).
#[test]
fn it_eats_first_the_food_its_gut_gains_most_from() {
    let mut meaty = FaunaConfig::default();
    meaty.settlement.wood_meat.raw_share = 0.5;
    let y = &mut meaty.founders[Founder::Colonist.index()].yield_by_food;
    y[Food::Fruit.index()] = 0.2;
    y[Food::Carrion.index()] = 0.6;
    let (fruit, meat) = first_feed(meaty);
    assert!(meat > 0.0 && fruit == 0.0, "meat yields more: meat first (fruit {fruit}, meat {meat})");
    let mut tie = FaunaConfig::default();
    tie.settlement.wood_meat.raw_share = 0.5;
    let y = &mut tie.founders[Founder::Colonist.index()].yield_by_food;
    y[Food::Fruit.index()] = 0.3;
    y[Food::Carrion.index()] = 0.6;
    let (fruit, meat) = first_feed(tie);
    assert!(fruit > 0.0 && meat == 0.0, "a tie: fruit first (fruit {fruit}, meat {meat})");
}

/// **A butcher's cut is one carried load** (FOOD-STAPLE-2): `carry_body_fraction` of the
/// cutter's own body, like every other load, never a fixed amount. The fraction is set
/// explicitly (0.1) and the carcass holds more than a cut; the first cut in the colonist's hands
/// is a tenth of its body, and the pool loses exactly that.
#[test]
fn a_butchers_cut_is_a_share_of_the_cutters_body() {
    let fraction = 0.1;
    let mut config = FaunaConfig::default();
    config.settlement.wood_meat.scavenge_radius_m = 0.0;
    config.settlement.gather.carry_body_fraction = fraction;
    let mut sim = sim_with(config);
    let site = carcass(&mut sim, 10);
    let pool0 = pool(&sim, site);
    let colonist = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 8 }, 0.0).expect("a colonist");
    let body = sim.fauna().view().animals.iter().find(|a| a.id == colonist).expect("the colonist").body;
    let load = fraction * body;
    assert!(load > 0.0 && load < pool0, "fixture: a cut ({load}) is less than the carcass ({pool0})");
    // FOOD-STAPLE-3: work is paced per unit of the cut; one second for this one.
    sim.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 1.0 / load;
    place_store(sim.fauna_mut(), ground(6, 6), V, 1e6).expect("a store");
    colony::jobs::butcher::designate(sim.fauna_mut(), site).expect("a butcher designation");
    let mut cut = None;
    for _ in 0..1200 {
        sim.step();
        let held = colony::colonist(sim.fauna(), colonist).and_then(|(_, _, carry, _)| carry.load.as_ref().map(|h| h.stock.qty()));
        if let Some(q) = held.filter(|q| *q > 0.0) {
            cut = Some(q);
            break;
        }
    }
    let cut = cut.expect("the colonist cut meat");
    assert!((cut - load).abs() <= 1e-9 * load, "the cut is {fraction} of the body {body}: {cut} vs {load}");
    assert!((pool0 - pool(&sim, site) - cut).abs() <= 1e-9 * pool0, "the pool lost the cut");
}

/// **REMAINS: a dead body is butchered whatever it died of.** The same grown frondgrazer, once
/// killed by a colonist's blow and once dead of old age (its lifespan run out), lies as its
/// remains record; a colonist designated to butcher it cuts one carried load off the record:
/// the body lost exactly the cut, the colony booked it `from_fauna` and the animals
/// `butchered_out`, to the bit, and every ledger closes each tick. The kill and the old age leave
/// the colony the same cut. Rejects a butcher that only finds kills (the old carcass tag), a cut
/// off the ground instead of the body, and a transfer one side books and the other does not.
#[test]
fn a_dead_body_is_butchered_after_a_kill_and_after_old_age() {
    let run = |aged: bool| -> f64 {
        let fraction = 0.1;
        let mut config = FaunaConfig::default();
        config.settlement.wood_meat.scavenge_radius_m = 0.0;
        config.settlement.gather.carry_body_fraction = fraction;
        let mut sim = sim_with(config);
        let id = match sim.edit(|e| e.place_animal(Founder::Browser, At::Face { x: 10, y: SUPPORT_Y, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
            Ok(Placed::Body { id, .. }) => id,
            other => panic!("a grazer: {other:?}"),
        };
        if aged {
            sim.fauna_mut().body_mut(id).lifespan_ticks = 1;
            sim.step();
        } else {
            sim.edit(|e| cubarium_voxel_fauna::apply_hit(e.fauna, e.flora, id, 1.0, Founder::Colonist));
        }
        let r = sim.fauna().view().remains.iter().find(|r| r.id == id).cloned().expect("its remains");
        let want = if aged { cubarium_voxel_fauna::Departure::Aged } else { cubarium_voxel_fauna::Departure::Killed { by: Founder::Colonist } };
        assert_eq!(r.cause, want, "fixture: the cause");
        let pool0 = pool(&sim, id);
        let colonist = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 8 }, 0.0).expect("a colonist");
        let body = sim.fauna().view().animal(colonist).expect("the colonist").body;
        let load = fraction * body;
        assert!(load > 0.0 && load < pool0, "fixture: a cut ({load}) is less than the body ({pool0})");
        sim.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 1.0 / load;
        place_store(sim.fauna_mut(), ground(6, 6), V, 1e6).expect("a store");
        colony::jobs::butcher::designate(sim.fauna_mut(), id).expect("a butcher designation");
        let mut cut = None;
        for t in 0..1200 {
            sim.step();
            let res = cubarium_voxel_sim::staged::Residuals::of(sim.world(), sim.flora(), sim.fauna());
            assert!(res.out_of(1e-9).is_none(), "aged={aged}, tick {t}: {:?}", res.out_of(1e-9));
            let held = colony::colonist(sim.fauna(), colonist).and_then(|(_, _, carry, _)| carry.load.as_ref().map(|h| h.stock.qty()));
            if let Some(q) = held.filter(|q| *q > 0.0) {
                cut = Some(q);
                break;
            }
        }
        let cut = cut.unwrap_or_else(|| panic!("aged={aged}: the colonist cut meat"));
        assert!((cut - load).abs() <= 1e-9 * load, "aged={aged}: one load: {cut} vs {load}");
        assert!((pool0 - pool(&sim, id) - cut).abs() <= 1e-9 * pool0, "aged={aged}: the body lost the cut");
        let (from_fauna, butchered) = (colony::ledger(sim.fauna()).from_fauna, sim.fauna().view().ledger.butchered_out);
        assert_eq!(from_fauna, butchered, "aged={aged}: both sides book the cut");
        assert!((from_fauna.organic - cut).abs() <= 1e-12 * cut, "aged={aged}: the colony booked the cut");
        assert_eq!(colony::ledger(sim.fauna()).from_flora.organic, 0.0, "aged={aged}: nothing off the plants");
        cut
    };
    let (killed, aged) = (run(false), run(true));
    assert_eq!(killed, aged, "a kill and an old age leave the colony the same cut");
}
