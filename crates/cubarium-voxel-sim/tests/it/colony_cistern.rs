//! CISTERN, the implementer's checks (Wrysk, 2026-12-07: the water store is "a big cistern", its
//! own building, of stone, "A is fine": filled first by colonists hauling water). Every
//! expectation comes from the knobs each case sets, never from a shipped default:
//! - the blueprint is a ring of stone wall cells round an open inside, `depth` high, and its store
//!   holds the inside's volume of water and nothing else;
//! - a fetch moves water out of the world's pond into the cistern, conserved: the world's loss is
//!   the colony's `water_from_world_m3`, which is what the cistern holds, every layer's books
//!   closing every tick;
//! - a cistern stops taking fetches when it has no room for one more load, and never passes its
//!   capacity;
//! - an unbuilt cistern takes no water;
//! - a save keeps the cistern and its water.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{BuildingKind, JobKind};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, SettlementConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig, saved};

const V: f64 = 0.25;
const W: u32 = 48;
const DEPTH: u32 = 16;
const TOP: u32 = 2;
const Z: u32 = 8;
/// The pond: columns `POND_X` across `POND_Z`, the top soil cell dug out and filled with water.
const POND_X: std::ops::Range<u32> = 30..34;
const POND_Z: std::ops::Range<u32> = 6..11;

/// The cistern's knobs a case sets.
#[derive(Clone, Copy)]
struct Tank {
    inner: (u32, u32),
    depth: u32,
    load_m3: f64,
}

impl Default for Tank {
    fn default() -> Tank {
        Tank { inner: (2, 2), depth: 2, load_m3: 0.004 }
    }
}

fn sim_with(t: Tank) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, length_min: 1e6 / 60.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 10, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let cell = V * V * V;
    for z in POND_Z {
        for x in POND_X {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: TOP, z, material: Material::Air });
            let got = world.apply(WorldCommand::AddWater { x: i64::from(x), y: TOP, z, volume_m3: cell });
            assert!((got - cell).abs() < 1e-12, "fixture: a full pond cell ({got})");
        }
    }
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.latrine.max_hold_days = 1e9;
    k.latrine.urgent_after_s = 1e9;
    k.cistern.inner_x = t.inner.0;
    k.cistern.inner_z = t.inner.1;
    k.cistern.depth = t.depth;
    k.cistern.load_m3 = t.load_m3;
    k.cistern.fill_s = 1.0;
    let mut config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    config.founders[Founder::Colonist.index()].bowel.threshold_body = 1e6;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn colonist(sim: &mut Sim, x: u32) -> u64 {
    sim.spawn_colonist_arriving(At::Face { x, y: TOP, z: Z }, 0.0, 1.0, 1.0).expect("a colonist")
}

fn closes(sim: &Sim, when: &str) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "{when}");
}

/// The one cistern's water.
fn tank(sim: &Sim) -> colony::CisternWater {
    let all = colony::cisterns(sim.fauna());
    assert_eq!(all.len(), 1, "one cistern: {all:?}");
    all[0]
}

/// The colony's water: the cistern's, the hands', loose and pending (the ledger's own sum).
fn colony_m3(sim: &Sim) -> f64 {
    colony::holdings(sim.fauna(), sim.flora().config()).m3
}

/// A built cistern on the floor face at column `x`.
fn built_cistern(sim: &mut Sim, x: u32) -> u64 {
    colony::place_building(sim.fauna_mut(), BuildingKind::Cistern, [x, TOP, Z - 1], Vec::new(), 0.0).expect("a cistern")
}

/// **The blueprint** is a ring of stone wall cells one cell thick round an `inner` inside,
/// `depth` cells high above the floor face, nothing inside and no roof, each cell costing stone;
/// its store holds `inner × depth` cells of water, no organic stock and no cells.
#[test]
fn the_blueprint_is_an_open_stone_ring_and_holds_its_inside_of_water() {
    let t = Tank { inner: (3, 2), depth: 3, ..Tank::default() };
    let mut sim = sim_with(t);
    let origin = [4, TOP, 3];
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin, &sim.world().view());
    let (ox, oz) = (t.inner.0 + 2, t.inner.1 + 2);
    assert_eq!(bp.cells.len() as u32, (ox * oz - t.inner.0 * t.inner.1) * t.depth, "the ring's cells, every course");
    for c in &bp.cells {
        let (dx, dy, dz) = (c.cell[0] - origin[0], c.cell[1] - origin[1], c.cell[2] - origin[2]);
        assert!(dx < ox && dz < oz && (1..=t.depth).contains(&dy), "inside the footprint, above the floor: {:?}", c.cell);
        assert!(dx == 0 || dz == 0 || dx == ox - 1 || dz == oz - 1, "on the ring, never inside: {:?}", c.cell);
        assert_eq!(c.material, Material::StoneWall);
        assert!(matches!(c.need, Some((colony::LotKey::Cells(m), q)) if m == Material::Rock as u8 && q > 0.0), "it costs stone: {:?}", c.need);
    }
    let id = colony::blueprints::place(sim.fauna_mut(), bp).expect("placed");
    let w = tank(&sim);
    assert_eq!(w.building, id);
    assert!(!w.complete, "not built yet");
    let want = f64::from(t.inner.0 * t.inner.1 * t.depth) * V * V * V;
    assert!((w.capacity_m3 - want).abs() < 1e-12, "capacity {} against the inside's {want}", w.capacity_m3);
    let state = colony::state(sim.fauna());
    let s = state.stores.get(w.store).expect("its store");
    assert_eq!((s.capacity, s.capacity_cells), (0.0, 0.0), "it holds water only");
}

/// **A fetch moves water from the pond into the cistern, conserved.** A colonist with nothing else
/// to do walks to the pond, fills, carries and pours; the world's water falls by exactly what the
/// colony drew (`water_from_world_m3`, the world's signed `user_in`), the colony holds it all,
/// each trip at most one load, and every layer's books close every tick.
#[test]
fn a_fetch_moves_water_from_the_pond_into_the_cistern_conserved() {
    let t = Tank::default();
    let mut sim = sim_with(t);
    let me = colonist(&mut sim, 12);
    built_cistern(&mut sim, 8);
    let world_before = sim.world().view().total_water_m3();
    let user_before = sim.world().view().ledger.user_in;
    let mut fetched = false;
    for _ in 0..6000 {
        sim.step();
        closes(&sim, "every tick");
        let (_, job, carry, _) = colony::colonist(sim.fauna(), me).expect("the colonist");
        fetched |= job.kind == JobKind::Fetch;
        if let Some(h) = carry.load.as_ref() {
            assert!(h.stock.m3() <= t.load_m3 + 1e-12, "one load at most in hand: {:?}", h.stock);
        }
        if tank(&sim).m3 >= 2.0 * t.load_m3 - 1e-12 {
            break;
        }
    }
    assert!(fetched, "it took the fetch");
    let w = tank(&sim);
    assert!(w.m3 >= 2.0 * t.load_m3 - 1e-12, "two loads poured: {w:?}");
    let drawn = colony::ledger(sim.fauna()).water_from_world_m3;
    let world_after = sim.world().view().total_water_m3();
    assert!(((world_before - world_after) - drawn).abs() < 1e-12, "the world lost {} and the colony drew {drawn}", world_before - world_after);
    assert!(((user_before - sim.world().view().ledger.user_in) - drawn).abs() < 1e-12, "booked the world's user_in");
    assert!((colony_m3(&sim) - drawn).abs() < 1e-12, "the colony holds all it drew");
    assert!(w.m3 <= drawn + 1e-12);
}

/// **A full cistern stops the fetches.** A one-cell tank takes loads while it has room for one
/// more, then no colonist fetches again; it holds `floor(capacity / load)` loads and never more
/// than its capacity.
#[test]
fn a_cistern_with_no_room_for_a_load_takes_no_more_fetches() {
    let t = Tank { inner: (1, 1), depth: 1, load_m3: 0.004 };
    let cap = V * V * V;
    let loads = (cap / t.load_m3).floor();
    let mut sim = sim_with(t);
    let ids = [colonist(&mut sim, 12), colonist(&mut sim, 14)];
    built_cistern(&mut sim, 8);
    let mut full_at = None;
    for tick in 0..12_000u32 {
        sim.step();
        let w = tank(&sim);
        assert!(w.m3 <= cap + 1e-12, "never past its capacity: {w:?}");
        let fetching = ids.iter().any(|&id| colony::colonist(sim.fauna(), id).is_some_and(|c| c.1.kind == JobKind::Fetch));
        match full_at {
            None if w.m3 >= loads * t.load_m3 - 1e-12 && !fetching => full_at = Some(tick),
            Some(_) => assert!(!fetching, "no fetch once it has no room for a load (tick {tick})"),
            None => {}
        }
        if full_at.is_some_and(|f| tick > f + 2000) {
            break;
        }
    }
    assert!(full_at.is_some(), "it filled: {:?}", tank(&sim));
    let w = tank(&sim);
    assert!((w.m3 - loads * t.load_m3).abs() < 1e-12, "{loads} loads: {w:?}");
    assert!(cap - w.m3 < t.load_m3, "no room left for a load");
    closes(&sim, "full");
}

/// **An unbuilt cistern takes no water**: a placed blueprint with its walls still to build offers
/// no fetch, and nothing leaves the pond for it.
#[test]
fn an_unbuilt_cistern_takes_no_water() {
    let mut sim = sim_with(Tank::default());
    let me = colonist(&mut sim, 12);
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, [6, TOP, Z - 1], &sim.world().view());
    assert!(!bp.cells.is_empty());
    colony::blueprints::place(sim.fauna_mut(), bp).expect("placed");
    for _ in 0..600 {
        sim.step();
        let job = colony::colonist(sim.fauna(), me).expect("the colonist").1;
        assert_ne!(job.kind, JobKind::Fetch, "no fetch for an unbuilt cistern");
    }
    assert_eq!(colony::ledger(sim.fauna()).water_from_world_m3, 0.0);
}

/// **A save keeps the cistern and its water**: after a pour, the colony's own save loads back
/// with the same cistern, the same water and the same capacity.
#[test]
fn a_save_round_trip_keeps_the_cistern_and_its_water() {
    let t = Tank::default();
    let mut sim = sim_with(t);
    colonist(&mut sim, 12);
    built_cistern(&mut sim, 8);
    for _ in 0..6000 {
        sim.step();
        if tank(&sim).m3 > 0.0 {
            break;
        }
    }
    let w = tank(&sim);
    assert!(w.m3 > 0.0, "fixture: water poured");
    let back = saved::decode_fauna(&sim.fauna().save()).expect("its own save loads");
    assert_eq!(colony::cisterns(&back), vec![w]);
    assert_eq!(colony::state(&back), colony::state(sim.fauna()));
}

/// **The goal's arithmetic**: a party's water need a day is `drink_m3_per_day` each.
#[test]
fn a_partys_water_need_is_each_colonists_daily_drink() {
    let mut config = FaunaConfig::default();
    config.settlement.cistern.drink_m3_per_day = 0.002;
    assert!((colony::water_need_m3_per_day(&config, 3) - 0.006).abs() < 1e-15);
    assert_eq!(colony::water_need_m3_per_day(&config, 0), 0.0);
}
