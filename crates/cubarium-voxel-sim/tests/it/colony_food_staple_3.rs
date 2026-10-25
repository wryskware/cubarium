//! FOOD-STAPLE-3: butchering is paced per organic unit of the cut (`wood_meat.meat_s_per_org`),
//! and a wood haul fills its hands from the stump's loose lots up to its carried load
//! (`carry_load`), taking each lot whole. Expectations from the knob docs: a cut of `q` units
//! takes `meat_s_per_org * q` seconds of work; a hauler with room for 2.5 lots carries two whole
//! lots; every parcel of wood reaches the store.
//!
//! Tiny flat dry worlds, the day clock off, every number that matters set here.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{jobs, place_store, state, BioFood, JobKind, LotKey, Phase};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Founder, Placed, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig, PlantPlaced, PlantStage, Site, Species};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const SUPPORT_Y: u32 = 2;
const V: f64 = 0.25;

fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 12,
        depth: d,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=SUPPORT_Y {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn sim_with(flora: FloraConfig, config: FaunaConfig) -> Sim {
    Sim::new(flat_world(32, 12), Flora::new(flora), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn closes(sim: &Sim, t: u64) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert!(r.out_of(1e-9).is_none(), "tick {t}: {:?}", r.out_of(1e-9));
}

fn set_carry_load(sim: &mut Sim, colonist: u64, load: f64) {
    let body = sim.fauna().view().animals.iter().find(|a| a.id == colonist).expect("the colonist").body;
    sim.fauna_mut().config_mut().settlement.gather.carry_body_fraction = load / body;
}

/// Work ticks before the first cut of a carcass, and the cut's size, with the carried load a
/// `share` of the pool (decay off, no scavengers: the cut is exactly the load).
fn first_cut(share: f64, per_org: f64) -> (u64, f64, f64) {
    let mut flora = FloraConfig::default();
    flora.carrion_decomposition = 0.0;
    let mut config = FaunaConfig::default();
    config.settlement.wood_meat.meat_s_per_org = per_org;
    let mut sim = sim_with(flora, config);
    let grazer = match sim.edit(|e| e.place_animal(Founder::Browser, At::Face { x: 12, y: SUPPORT_Y, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("{other:?}"),
    };
    let site = sim.fauna().view().animals.iter().find(|a| a.id == grazer).unwrap().site;
    sim.edit(|e| cubarium_voxel_fauna::apply_hit(e.fauna, e.flora, grazer, 1.0, Founder::Colonist));
    let pool0 = sim.flora().view().ground_at(site).map_or(0.0, |g| g.carrion);
    assert!(pool0 > 0.0, "a carcass pool");
    let colonist = sim.spawn_colonist(At::Face { x: 4, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    let load = pool0 * share;
    set_carry_load(&mut sim, colonist, load);
    place_store(sim.fauna_mut(), [2.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 1e6).expect("a store");
    jobs::butcher::designate(sim.fauna_mut(), site).expect("a butcher designation");
    let mut work = 0;
    for t in 0..20_000 {
        sim.step();
        closes(&sim, t);
        let (_, job, carry, _) = cubarium_voxel_colony::colonist(sim.fauna(), colonist).expect("a colonist");
        if let Some(h) = carry.load.as_ref().filter(|h| h.stock.key() == LotKey::Bio(BioFood::Meat)) {
            return (work, h.stock.qty(), load);
        }
        if job.kind == JobKind::Butcher && job.phase == Phase::Work {
            work += 1;
        }
    }
    panic!("no cut in 20000 ticks");
}

/// **A cut's work scales with its size.** Twice the carried load, twice the work before the cut;
/// each `meat_s_per_org` seconds per unit cut (within a tick).
#[test]
fn a_cuts_work_time_is_paced_per_unit_of_meat() {
    let per = 0.5;
    let (small_ticks, small_cut, small_load) = first_cut(0.1, per);
    let (big_ticks, big_cut, big_load) = first_cut(0.2, per);
    eprintln!("small: {small_ticks} ticks for {small_cut}; big: {big_ticks} ticks for {big_cut}");
    assert!((small_cut - small_load).abs() < 1e-9 && (big_cut - big_load).abs() < 1e-9, "each cut is one carried load");
    for (ticks, cut) in [(small_ticks, small_cut), (big_ticks, big_cut)] {
        let want = per * cut * f64::from(TICK_HZ);
        assert!((ticks as f64 - want).abs() <= 2.0, "{ticks} work ticks for a cut of {cut}: want {want}");
    }
    assert!(big_ticks > small_ticks + (small_ticks / 2), "a bigger cut takes longer: {small_ticks} vs {big_ticks}");
}

/// **A hauler fills its hands from the stump.** A stand felled into six lots; the colonist's
/// carried load is 2.5 lots, so each trip takes two whole lots (never a part of one, never more
/// than its load), and all the felled wood reaches the store, every tick closing.
#[test]
fn a_hauler_takes_several_stump_lots_whole_up_to_its_share() {
    let mut config = FaunaConfig::default();
    config.settlement.wood_meat.fell_s = 0.2;
    let mut sim = sim_with(FloraConfig::default(), config);
    let site = Site { x: 12, y: SUPPORT_Y, z: 6 };
    let stand = match sim.edit(|e| e.place_plant(Species::Bloomcrown, At::Face { x: site.x, y: site.y, z: site.z }, PlantStage::Mature)) {
        Ok(PlantPlaced::Stand { id }) => id,
        other => panic!("a stand: {other:?}"),
    };
    let wood = sim.flora().view().stand_at(site).expect("standing").wood;
    let lot = wood / 6.0;
    sim.fauna_mut().config_mut().settlement.wood_meat.wood_load = lot;
    let colonist = sim.spawn_colonist(At::Face { x: 8, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    set_carry_load(&mut sim, colonist, 2.5 * lot);
    let store = place_store(sim.fauna_mut(), [2.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 1e6).expect("a store");
    jobs::fell::designate(sim.fauna_mut(), stand, site).expect("a fell designation");
    let stored = |sim: &Sim| state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Bio(BioFood::Wood))).map_or(0.0, |h| h.stock.qty());
    let mut loads: Vec<f64> = Vec::new();
    let mut prev = 0.0;
    for t in 0..20_000 {
        sim.step();
        closes(&sim, t);
        let (_, _, carry, _) = cubarium_voxel_colony::colonist(sim.fauna(), colonist).expect("a colonist");
        let held = carry.load.as_ref().filter(|h| h.stock.key() == LotKey::Bio(BioFood::Wood)).map_or(0.0, |h| h.stock.qty());
        assert!(held <= 2.5 * lot + 1e-9, "tick {t}: {held} over the load");
        if held > 0.0 && prev == 0.0 {
            loads.push(held);
        }
        prev = held;
        let booked = cubarium_voxel_colony::ledger(sim.fauna()).from_flora.organic;
        if booked > 0.0 && state(sim.fauna()).items.0.is_empty() && held == 0.0 && (stored(&sim) - booked).abs() < 1e-9 {
            break;
        }
    }
    let booked = cubarium_voxel_colony::ledger(sim.fauna()).from_flora.organic;
    eprintln!("wood {wood}, booked {booked}, lot {lot}, trips {loads:?}, stored {}", stored(&sim));
    assert!(booked > 0.0, "the stand was felled");
    assert!((stored(&sim) - booked).abs() < 1e-9, "all the felled wood is in the store");
    assert!(loads.len() >= 3, "trips: {loads:?}");
    for q in &loads[..loads.len() - 1] {
        assert!((q - 2.0 * lot).abs() < 1e-9, "a trip carries two whole lots: {loads:?}");
    }
}

#[test]
fn colony_carried_items_have_no_item_claim() {
    for orphaned in [false, true] {
        let mut config = FaunaConfig::default();
        config.settlement.sleep.go_below = 0.0;
        let mut sim = sim_with(FloraConfig::default(), config);
        let me = sim.spawn_colonist(At::Face { x: 8, y: SUPPORT_Y, z: 6 }, 0.0).unwrap();
        let stock = cubarium_voxel_colony::Stock::bio(BioFood::Wood, cubarium_voxel_flora::Taken { organic: 1.0, mineral: 0.0, energy: 0.0 });
        let store = place_store(sim.fauna_mut(), [2.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 2.0).unwrap();
        let item = if orphaned {
            cubarium_voxel_colony::give_carry(sim.fauna_mut(), me, stock).unwrap()
        } else {
            let a = *sim.fauna().view().animal(me).unwrap();
            let item = cubarium_voxel_colony::place_item(sim.fauna_mut(), stock, [a.pose.x, a.pose.y_m, a.pose.z]).unwrap();
            sim.set_colonist_job(me, cubarium_voxel_colony::Job::haul(item, cubarium_voxel_colony::Dest::Store(store))).unwrap();
            item
        };
        sim.step();
        let (_, job, carry, _) = cubarium_voxel_colony::colonist(sim.fauna(), me).unwrap();
        assert_eq!(job.kind, JobKind::Haul);
        assert_eq!(carry.load.as_ref().map(|h| h.id), Some(item));
        assert_eq!(state(sim.fauna()).claims.holder(cubarium_voxel_colony::Target::Item(item)), None, "orphaned {orphaned}: the load belongs to its carrier");
        closes(&sim, 0);
    }
}
