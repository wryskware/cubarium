//! FOOD-STAPLE-TESTS: the independent test pass on the colony food staple (Wrysk, 2026-10-22:
//! colonists keep their real body and upkeep; meat is the staple, fruit a side food).
//! Expectations come from the stated rules and hand-worked numbers, never from the code's output:
//! - **the gather gate is unit-free**: `yield × take ≥ margin × (maintenance + motor) × body ×
//!   (round trip / cruise + work)`, with `take` summed over the sites one load reaches; changing
//!   the display units (`settlement.units`) changes no gate answer, load, work time or store room;
//! - **a load is `carry_body_fraction` of the carrier's body**, so a smaller carrier carries
//!   proportionally less (a gather load, a butcher's cut, and the butcher's store gate);
//! - **a wood haul takes whole stump lots up to that share, at least one**, and the fell's store
//!   gate asks room for one load capped at the stand's wood;
//! - **work is paced per organic unit** (`fruit_s_per_org`), store room in organic units;
//! - **scavenging** designates a carcass pool (any death) within the radius of a store on its own
//!   ground, never a second one while one is open, and only when one cut pays the walk there and
//!   back.
//!
//! Tiny flat dry worlds, the day clock off, real spawned colonists, every knob that matters set
//! here; tolerances are stated where they are not exact.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, jobs, place_store, state, BioFood, Blocked, DesignationKind, JobKind, LotKey, Phase, Status};
use cubarium_voxel_fauna::{BodySpec, FaunaConfig, Fauna, Food, Founder, ItemUnits, Placed, TICK_HZ};
use cubarium_voxel_flora::{Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, PlantPlaced, PlantStage, Site, Species, SpurPhase, VineSeed};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const TOP: u32 = 2;
const V: f64 = 0.25;
const W: u32 = 32;
const D: u32 = 12;

fn world(walls: &[u32]) -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 12,
        depth: D,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    // Full-depth rock walls a metre tall: they cut the colonist's walking ground.
    for &x in walls {
        for z in 0..D {
            for y in TOP + 1..=TOP + 4 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
    }
    world
}

/// Settlement knobs every test fixes: no sleep hour, so only the job under test runs.
fn base() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.settlement.sleep.go_below = 0.0;
    c.settlement.wood_meat.scavenge_radius_m = 0.0;
    c
}

fn sim(world: World, flora: Flora, config: FaunaConfig) -> Sim {
    Sim::new(world, flora, Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

fn body_of(sim: &Sim, id: u64) -> f64 {
    sim.fauna().view().animal(id).expect("the body").body
}

fn job(sim: &Sim, id: u64) -> colony::Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

fn held(sim: &Sim, id: u64, food: BioFood) -> f64 {
    colony::colonist(sim.fauna(), id).and_then(|c| c.2.load).filter(|h| h.stock.key() == LotKey::Bio(food)).map_or(0.0, |h| h.stock.qty())
}

fn stored(sim: &Sim, store: u64, food: BioFood) -> f64 {
    state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Bio(food))).map_or(0.0, |h| h.stock.qty())
}

fn from_flora(sim: &Sim) -> f64 {
    colony::ledger(sim.fauna()).from_flora.organic
}

fn rel_eq(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * a.abs().max(b.abs()).max(1e-12)
}

/// The colonist lineage's trip cost at body `body`: (upkeep + motor) organic units per second,
/// and its cruise, m/s (the rule's own terms, from the config's physiology).
fn trip_terms(config: &FaunaConfig, body: f64) -> (f64, f64) {
    let phys = config.founder(Founder::Colonist);
    let cost = (phys.core.maintenance_per_s + phys.motor_respiration_per_s) * body;
    let cruise = phys.cruise_body_lengths_per_s * phys.body_at(body).length_m;
    (cost, cruise)
}

/// The margin at which `take` of a food worth `worth` per unit just pays `walk_m` and `work_s`.
fn break_even(config: &FaunaConfig, body: f64, worth: f64, take: f64, walk_m: f64, work_s: f64) -> f64 {
    let (cost, cruise) = trip_terms(config, body);
    worth * take / (cost * (walk_m / cruise + work_s))
}

// ------------------------------------------------------------------------------------------
// The fruit trip: a vine face in fruit on a rock block at x 12, a colonist and its store at x 6.
// ------------------------------------------------------------------------------------------

const BLOCK_X: u32 = 12;
const HOME_X: u32 = 6;

#[derive(Debug, PartialEq)]
struct FruitTrip {
    /// The tick it took the gather (None: never in the run).
    assigned: Option<u64>,
    /// Ticks of `Work` before its first load was in hand.
    work_ticks: u64,
    /// Its first load, and its body that tick.
    first_load: f64,
    body: f64,
    /// The store's fruit lot and the colony's take off the plants at the end.
    stored: f64,
    taken: f64,
    /// The planned load (`carry_body_fraction` × the body at the start).
    load: f64,
}

/// **One fruit run**: a colonist of `body_scale` × its spawned body; a load of `FRACTION` of it,
/// `L`; beads `2 L` on the face; work paced so a load is `WORK_S` seconds; the store at its feet
/// holding `capacity_loads × L` organic units; the margin `margin_factor` × the break-even
/// margin for one load over the round trip (2 × 1.5 m) and its work. Display units `units`.
const FRACTION: f64 = 0.01;
const WORK_S: f64 = 2.0;

fn fruit_trip(units: ItemUnits, body_scale: f64, margin_factor: f64, capacity_loads: f64, ticks: u64) -> FruitTrip {
    let mut w = world(&[]);
    w.apply(WorldCommand::SetMaterial { x: i64::from(BLOCK_X), y: TOP + 1, z: 6, material: Material::Rock });
    let mut fc = FloraConfig::default();
    fc.latticevine.spread_cost = 1e12;
    fc.latticevine.sister_cost = 1e12;
    fc.latticevine.transpiration_m3_per_s = 0.0;
    let mut flora = Flora::new(fc);
    let face = Face::new(BLOCK_X, TOP + 1, 6, FaceDir::NegX);
    flora.seed_vine(&w, VineSeed { root: Site { x: BLOCK_X - 1, y: TOP, z: 6 }, first: face, reserve: 1e4, lineage: None }).expect("fixture: the vine roots");
    let mut config = base();
    config.settlement.units = units;
    config.settlement.gather.carry_body_fraction = FRACTION;
    let mut s = sim(w, flora, config);
    s.set_mode(ScheduleMode::Static);
    let me = s.spawn_colonist(At::Face { x: HOME_X, y: TOP, z: 6 }, 0.0).expect("a colonist");
    if body_scale != 1.0 {
        let b = body_of(&s, me) * body_scale;
        s.fauna_mut().body_mut(me).body = b;
    }
    let body = body_of(&s, me);
    let load = FRACTION * body;
    let per = WORK_S / load;
    let worth = s.fauna().config().founder(Founder::Colonist).yield_by_food[Food::Fruit.index()];
    let walk = 2.0 * f64::from(BLOCK_X - HOME_X) * V;
    let margin = margin_factor * break_even(s.fauna().config(), body, worth, load, walk, per * load);
    {
        let k = &mut s.fauna_mut().config_mut().settlement;
        k.gather.fruit_s_per_org = per;
        k.trip_margin = margin;
    }
    assert!(s.flora_mut().set_spur(face, SpurPhase::Fruit, 2.0 * load), "fixture: the face in fruit");
    let store = place_store(s.fauna_mut(), ground(HOME_X, 6), V, capacity_loads * load).expect("a store");
    jobs::gather::designate(s.fauna_mut(), vec![Site { x: BLOCK_X, y: TOP + 1, z: 6 }]).expect("a gather designation");
    let mut out = FruitTrip { assigned: None, work_ticks: 0, first_load: 0.0, body: 0.0, stored: 0.0, taken: 0.0, load };
    for t in 0..ticks {
        s.step();
        let j = job(&s, me);
        if j.kind == JobKind::Gather && out.assigned.is_none() {
            out.assigned = Some(t);
        }
        if out.first_load == 0.0 {
            let h = held(&s, me, BioFood::Fruit);
            if h > 0.0 {
                out.first_load = h;
                out.body = body_of(&s, me);
            } else if j.kind == JobKind::Gather && j.phase == Phase::Work {
                out.work_ticks += 1;
            }
        }
    }
    out.stored = stored(&s, store, BioFood::Fruit);
    out.taken = from_flora(&s);
    out
}

fn units_scaled(k: f64) -> ItemUnits {
    let u = ItemUnits::default();
    ItemUnits { fruit: u.fruit * k, wood: u.wood / k, stone: u.stone * k, meat: u.meat * k, meal: u.meal / k, spoil: u.spoil * k, water: u.water / k }
}

/// **Display units change no gather answer, load, work time or store room** (requirements 1, 3,
/// 4). The same fruit run under the default units and under units a thousand times larger and
/// smaller: identical traces, and each one matches the hand-worked numbers — taken within the
/// first ticks at 0.8 × the break-even margin, a first load of exactly `FRACTION` × its body,
/// `WORK_S` seconds of work for it (± 2 ticks: the tick the work starts and the one it ends),
/// and of the two loads gathered only one stored, the store holding 1.5 loads of organic room.
/// At 1.25 × the break-even margin the trip is never taken, in either units. Rejects a gate, a
/// load, a pace or a store room still read through `units.fruit` (any of them moves with it).
#[test]
fn display_units_change_no_gather_answer_load_work_time_or_store_room() {
    let mut traces = Vec::new();
    for units in [ItemUnits::default(), units_scaled(1e3), units_scaled(1e-3)] {
        let r = fruit_trip(units, 1.0, 0.8, 1.5, 600);
        let at = r.assigned.unwrap_or_else(|| panic!("{units:?}: a trip at 0.8 × break-even is taken: {r:?}"));
        assert!(at < 10, "{units:?}: taken at once (tick {at})");
        assert!(rel_eq(r.first_load, FRACTION * r.body, 1e-9), "{units:?}: a load is {FRACTION} of the body: {r:?}");
        let want = WORK_S * f64::from(TICK_HZ);
        assert!((r.work_ticks as f64 - want).abs() <= 2.0, "{units:?}: {} work ticks for one load, want {want}", r.work_ticks);
        assert!(rel_eq(r.taken, 2.0 * r.load, 1e-9), "{units:?}: both loads gathered: {r:?}");
        assert!(rel_eq(r.stored, r.load, 1e-9), "{units:?}: room for 1.5 loads stores one: {r:?}");
        eprintln!("{units:?}: {r:?}");
        traces.push(r);
        let never = fruit_trip(units, 1.0, 1.25, 1.5, 60);
        assert_eq!(never.assigned, None, "{units:?}: a trip at 1.25 × break-even is never taken");
        assert_eq!(never.taken, 0.0);
    }
    assert_eq!(traces[0], traces[1], "units × 1000 change nothing");
    assert_eq!(traces[0], traces[2], "units / 1000 change nothing");
}

/// **A load is a share of the carrier's own body** (requirement 2): a colonist of half the
/// spawned body carries half the load — each first load is `FRACTION` × that body, so the ratio
/// of the two loads is the ratio of the bodies. Rejects a load fixed at one body's share.
#[test]
fn a_smaller_gatherer_carries_proportionally_less() {
    let big = fruit_trip(ItemUnits::default(), 1.0, 0.0, 10.0, 300);
    let small = fruit_trip(ItemUnits::default(), 0.5, 0.0, 10.0, 300);
    for r in [&big, &small] {
        assert!(rel_eq(r.first_load, FRACTION * r.body, 1e-9), "a load is {FRACTION} of the body: {r:?}");
    }
    assert!(rel_eq(small.first_load / big.first_load, small.body / big.body, 1e-9), "loads scale with bodies: {small:?} vs {big:?}");
    assert!(small.first_load < 0.6 * big.first_load, "half a body, about half the load");
}

// ------------------------------------------------------------------------------------------
// The gate over several sites.
// ------------------------------------------------------------------------------------------

/// **The take is summed over the sites one load reaches** (requirement 1). Dead wood, half a
/// load on each of x 10 and x 11, a colonist and its store at x 6, so the near site alone is a
/// 2 m round trip for half a load and the pair a 2.5 m round trip for a whole one. Work is
/// negligible. The margin is set 1.25 × under the pair's break-even, which is above the near
/// site's alone (the pair pays 2 × 2 / 2.5 = 1.6 × as much per metre). One designation over both
/// is taken; one over the near site alone is not. Rejects a gate that counts only one site.
#[test]
fn a_gather_designation_pays_by_what_one_load_takes_over_its_sites() {
    let run = |sites: &[u32]| -> bool {
        let mut config = base();
        config.settlement.gather.carry_body_fraction = FRACTION;
        config.settlement.gather.wood_s_per_org = 1e-6;
        config.settlement.gather.wood_yield = 1.0;
        let mut s = sim(world(&[]), Flora::new(FloraConfig::default()), config);
        s.set_mode(ScheduleMode::Static);
        let me = s.spawn_colonist(At::Face { x: HOME_X, y: TOP, z: 6 }, 0.0).expect("a colonist");
        let body = body_of(&s, me);
        let load = FRACTION * body;
        let pair = break_even(s.fauna().config(), body, 1.0, load, 2.0 * 5.0 * V, 1e-6 * load);
        let near = break_even(s.fauna().config(), body, 1.0, load / 2.0, 2.0 * 4.0 * V, 1e-6 * load / 2.0);
        let margin = pair / 1.25;
        assert!(margin > near * 1.2, "fixture: the near site alone is under the margin ({near} vs {margin})");
        s.fauna_mut().config_mut().settlement.trip_margin = margin;
        for x in [10, 11] {
            assert!(s.flora_mut().deposit_recycled(Site { x, y: TOP, z: 6 }, Deposit { kind: DepositKind::DeadWood, organic: load / 2.0, mineral: 0.0, energy: 0.0 }));
        }
        place_store(s.fauna_mut(), ground(HOME_X, 6), V, 1e6).expect("a store");
        jobs::gather::designate(s.fauna_mut(), sites.iter().map(|&x| Site { x, y: TOP, z: 6 }).collect()).expect("a designation");
        (0..30).any(|_| {
            s.step();
            job(&s, me).kind == JobKind::Gather
        })
    };
    assert!(run(&[10, 11]), "both sites, one load's take: worth the walk");
    assert!(!run(&[10]), "the near site alone, half a load: not worth it");
}

// ------------------------------------------------------------------------------------------
// Carcasses.
// ------------------------------------------------------------------------------------------

/// A grown frondgrazer killed by `by` at column `(x, 6)`: its dead body's id (REMAINS: its
/// record, by the dead animal's id).
fn carcass(s: &mut Sim, x: u32, by: Founder) -> u64 {
    let id = match s.edit(|e| e.place_animal(Founder::Browser, At::Face { x, y: TOP, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("a grazer: {other:?}"),
    };
    s.edit(|e| cubarium_voxel_fauna::apply_hit(e.fauna, e.flora, id, 1.0, by));
    assert!(pool(s, id) > 0.0, "fixture: the dead body holds its matter");
    id
}

/// The organic matter dead body `id` still holds.
fn pool(s: &Sim, id: u64) -> f64 {
    s.fauna().view().remains.iter().find(|r| r.id == id).map_or(0.0, |r| r.held.organic)
}

fn no_decay() -> FloraConfig {
    let mut f = FloraConfig::default();
    f.carrion_decomposition = 0.0;
    f
}

fn butchers(s: &Sim, id: u64) -> Vec<Status> {
    state(s.fauna()).designations.list.iter().filter(|d| matches!(d.kind, DesignationKind::Butcher { remains, .. } if remains == id)).map(|d| d.status).collect()
}

fn no_store_count(s: &Sim, d: u64) -> u32 {
    let ix = Blocked::ALL.iter().position(|b| *b == Blocked::NoReachableStore).unwrap();
    state(s.fauna()).designations.get(d).map_or(0, |d| d.reasons[ix])
}

/// **A butcher's cut and its store gate scale with the cutter's body** (requirements 2, 4). A
/// colonist of half its spawned body cuts `fraction` × that body off a carcass larger than a cut.
/// With a store holding 0.7 × the full body's load of organic room, the half-body colonist takes
/// the butcher job (its load, 0.5, fits) and the full-body one never does (it is counted
/// `NoReachableStore`). Rejects a cut or a gate fixed at one body's share, or a gate in items.
#[test]
fn a_butchers_cut_and_its_store_gate_scale_with_the_cutters_body() {
    let fraction = 0.1;
    let run = |scale: f64, room_of_full: f64| -> (Sim, u64, u64, u64, f64) {
        let mut config = base();
        config.settlement.gather.carry_body_fraction = fraction;
        config.settlement.units = units_scaled(1e3);
        let mut s = sim(world(&[]), Flora::new(no_decay()), config);
        let site = carcass(&mut s, 10, Founder::Colonist);
        let me = s.spawn_colonist(At::Face { x: HOME_X, y: TOP, z: 8 }, 0.0).expect("a colonist");
        let full = body_of(&s, me);
        if scale != 1.0 {
            s.fauna_mut().body_mut(me).body = full * scale;
        }
        let cut = fraction * full * scale;
        assert!(cut < pool(&s, site), "fixture: the carcass holds more than a cut");
        s.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 1.0 / cut;
        place_store(s.fauna_mut(), ground(HOME_X, 6), V, room_of_full * fraction * full).expect("a store");
        let d = jobs::butcher::designate(s.fauna_mut(), site).expect("a butcher designation");
        (s, me, d, site, full)
    };
    // The cut, half a body.
    let (mut s, me, _, site, _) = run(0.5, 1e6);
    let pool0 = pool(&s, site);
    let mut cut = None;
    for _ in 0..1200 {
        s.step();
        let h = held(&s, me, BioFood::Meat);
        if h > 0.0 {
            cut = Some((h, body_of(&s, me)));
            break;
        }
    }
    let (cut, body) = cut.expect("the half-body colonist cut meat");
    assert!(rel_eq(cut, fraction * body, 1e-9), "the cut is {fraction} of its own body {body}: {cut}");
    assert!(rel_eq(pool0 - pool(&s, site), cut, 1e-9), "the pool lost the cut");
    // The gate: room for 0.7 of the full body's load.
    let (mut s, me, _, _, _) = run(0.5, 0.7);
    assert!((0..100).any(|_| {
        s.step();
        job(&s, me).kind == JobKind::Butcher
    }), "half a body: its load fits the store, the butcher is taken");
    let (mut s, me, d, _, _) = run(1.0, 0.7);
    for t in 0..200 {
        s.step();
        assert_ne!(job(&s, me).kind, JobKind::Butcher, "tick {t}: the full body's load does not fit");
    }
    assert!(no_store_count(&s, d) > 0, "counted NoReachableStore");
}

/// **Scavenging stays on the colony's ground and opens one designation at a time**
/// (requirement 6). Walls at x 12 and 24; a store at x 8 on the west ground; a carcass at x 5
/// (killed by a lanternjaw: any death counts) and one at x 16 across the wall, both within the
/// 2.5 m radius of the store (0.75 m and 2 m). Every cut pays (margin 0); the colonist works a
/// cut for 100 s, so its designation stays claimed through many scavenge looks (every 0.25 s).
/// Every tick: at most one butcher designation not done at the near pool, none across the wall;
/// the near pool got one; the far pool is untouched. Rejects a pass that ignores the ground,
/// counts only open (not claimed) designations as busy, or scavenges only colonists' kills.
#[test]
fn scavenging_designates_only_pools_on_the_colonys_ground_one_at_a_time() {
    let mut config = base();
    config.settlement.trip_margin = 0.0;
    config.settlement.wood_meat.scavenge_radius_m = 2.5;
    config.settlement.wood_meat.scavenge_period_s = 0.25;
    let mut s = sim(world(&[12, 24]), Flora::new(no_decay()), config);
    let near = carcass(&mut s, 5, Founder::Lanternjaw);
    let far = carcass(&mut s, 16, Founder::Lanternjaw);
    let far0 = pool(&s, far);
    let me = s.spawn_colonist(At::Face { x: 3, y: TOP, z: 8 }, 0.0).expect("a colonist");
    let cut = s.fauna().config().settlement.carry_load(body_of(&s, me)).min(pool(&s, near));
    s.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 100.0 / cut;
    place_store(s.fauna_mut(), ground(8, 6), V, 1e6).expect("a store");
    let mut claimed = false;
    for t in 0..600 {
        s.step();
        let live = butchers(&s, near).into_iter().filter(|st| *st != Status::Done).count();
        assert!(live <= 1, "tick {t}: one butcher designation open at a pool, not {live}");
        assert!(butchers(&s, far).is_empty(), "tick {t}: no designation for a pool off the colony's ground");
        claimed |= butchers(&s, near).iter().any(|st| matches!(st, Status::Claimed(_)));
    }
    assert!(!butchers(&s, near).is_empty(), "a pool near a store on its ground is designated");
    eprintln!("near {:?}, pool {} -> {}", butchers(&s, near), far0, pool(&s, near));
    assert!(claimed, "fixture: the designation was claimed during the run (so 'busy' covered a claim)");
    assert_eq!(pool(&s, far), far0, "the far pool is untouched");
}

/// **The scavenge gate: one cut must pay the walk there and back** (requirement 6). A store at
/// x 6, a carcass 4 m east (x 22), the radius 8 m; the cut `min(pool, carry_load)` of the grown
/// colonist (`core.body_max`) set to a quarter of the pool; work negligible beside the 8 m round
/// trip. At 0.8 × the break-even margin a designation appears within two looks; at 1.25 × none
/// in ten. ±20 % covers the store-to-site geometry (centre to centre here, so the true walk is
/// within a voxel of 8 m). Rejects no gate, a one-way walk (half the cost: it would pass at 1.25 ×)
/// and a gate on the whole pool instead of one cut (four times the take).
#[test]
fn a_carcass_is_scavenged_only_when_one_cut_pays_the_round_trip() {
    let run = |factor: f64| -> bool {
        let mut config = base();
        config.settlement.wood_meat.scavenge_radius_m = 8.0;
        config.settlement.wood_meat.scavenge_period_s = 0.5;
        config.settlement.wood_meat.meat_s_per_org = 1e-6;
        let mut s = sim(world(&[]), Flora::new(no_decay()), config);
        let site = carcass(&mut s, 22, Founder::Lanternjaw);
        let me = s.spawn_colonist(At::Face { x: 4, y: TOP, z: 6 }, 0.0).expect("a colonist");
        let _ = me;
        let adult = s.fauna().config().founder(Founder::Colonist).core.body_max;
        let cut = pool(&s, site) / 4.0;
        let worth = s.fauna().config().founder(Founder::Colonist).yield_by_food[Food::Carrion.index()];
        let even = break_even(s.fauna().config(), adult, worth, cut, 2.0 * 16.0 * V, 1e-6 * cut);
        {
            let k = &mut s.fauna_mut().config_mut().settlement;
            k.gather.carry_body_fraction = cut / adult;
            k.trip_margin = factor * even;
        }
        place_store(s.fauna_mut(), ground(6, 6), V, 1e6).expect("a store");
        let ticks = (10.0 * 0.5 * f64::from(TICK_HZ)) as u32;
        (0..ticks).any(|_| {
            s.step();
            !butchers(&s, site).is_empty()
        })
    };
    assert!(run(0.8), "one cut pays the round trip: designated");
    assert!(!run(1.25), "one cut does not pay: never designated");
}

// ------------------------------------------------------------------------------------------
// Wood.
// ------------------------------------------------------------------------------------------

fn bloomcrown(s: &mut Sim, site: Site) -> u64 {
    match s.edit(|e| e.place_plant(Species::Bloomcrown, At::Face { x: site.x, y: site.y, z: site.z }, PlantStage::Mature)) {
        Ok(PlantPlaced::Stand { id }) => id,
        other => panic!("a stand: {other:?}"),
    }
}

/// **A haul carries at least one whole stump lot** (requirement 2): with the body share half a
/// lot, every trip carries exactly one lot (never a part of one, never two), and all the felled
/// wood reaches the store. Rejects a haul that splits a lot to the body share or refuses a lot
/// larger than it.
#[test]
fn a_haul_with_a_share_under_one_lot_carries_one_whole_lot() {
    let mut config = base();
    config.settlement.wood_meat.fell_s = 0.2;
    let mut s = sim(world(&[]), Flora::new(FloraConfig::default()), config);
    let site = Site { x: 12, y: TOP, z: 6 };
    let stand = bloomcrown(&mut s, site);
    let wood = s.flora().view().stand_at(site).expect("standing").wood;
    let lot = wood / 4.0;
    let me = s.spawn_colonist(At::Face { x: 8, y: TOP, z: 6 }, 0.0).expect("a colonist");
    let body = body_of(&s, me);
    {
        let k = &mut s.fauna_mut().config_mut().settlement;
        k.wood_meat.wood_load = lot;
        k.gather.carry_body_fraction = 0.5 * lot / body;
    }
    let store = place_store(s.fauna_mut(), ground(3, 6), V, 1e6).expect("a store");
    jobs::fell::designate(s.fauna_mut(), stand, site).expect("a fell designation");
    let (mut trips, mut prev) = (Vec::new(), 0.0);
    for t in 0..20_000 {
        s.step();
        let h = held(&s, me, BioFood::Wood);
        assert!(h <= lot * (1.0 + 1e-9), "tick {t}: {h} is more than one lot ({lot})");
        if h > 0.0 && prev == 0.0 {
            trips.push(h);
        }
        prev = h;
        let booked = from_flora(&s);
        if booked > 0.0 && h == 0.0 && state(s.fauna()).items.0.is_empty() && rel_eq(stored(&s, store, BioFood::Wood), booked, 1e-9) {
            break;
        }
    }
    let booked = from_flora(&s);
    eprintln!("wood {wood}, lot {lot}, booked {booked}, trips {trips:?}");
    assert!(booked > 0.0 && booked <= wood * (1.0 + 1e-9), "felled, never more than the stand: {booked} of {wood}");
    assert!(rel_eq(stored(&s, store, BioFood::Wood), booked, 1e-9), "all the felled wood is stored");
    assert!(trips.len() >= 3, "trips {trips:?}");
    for q in &trips[..trips.len() - 1] {
        assert!(rel_eq(*q, lot, 1e-9), "each trip one whole lot: {trips:?} (lot {lot})");
    }
}

/// **The fell's store gate asks room for one load capped at the stand's wood** (requirement 4).
/// The body share is twice the stand's wood `w` (lots of `w / 3`), so one load is the whole
/// stand. A store of 0.7 `w` organic room never opens the fell (counted `NoReachableStore`); one
/// of 1.1 `w` does, and all the felled wood is stored. (A felled stand yields less than its
/// `wood` — about 0.8 of it here — so 0.7 is under the yield too: the case holds whether the cap
/// reads the stand's wood or what the fell yields.) Rejects a gate without the cap (it would
/// ask 2 `w` and never open) and one that ignores the room.
#[test]
fn a_fell_needs_room_for_one_load_capped_at_the_stands_wood() {
    let run = |room: f64| -> (Sim, u64, u64, u64, f64) {
        let mut config = base();
        config.settlement.wood_meat.fell_s = 0.2;
        config.settlement.units = units_scaled(1e-3);
        let mut s = sim(world(&[]), Flora::new(FloraConfig::default()), config);
        let site = Site { x: 12, y: TOP, z: 6 };
        let stand = bloomcrown(&mut s, site);
        let wood = s.flora().view().stand_at(site).expect("standing").wood;
        let me = s.spawn_colonist(At::Face { x: 8, y: TOP, z: 6 }, 0.0).expect("a colonist");
        let body = body_of(&s, me);
        {
            let k = &mut s.fauna_mut().config_mut().settlement;
            k.wood_meat.wood_load = wood / 3.0;
            k.gather.carry_body_fraction = 2.0 * wood / body;
        }
        let store = place_store(s.fauna_mut(), ground(3, 6), V, room * wood).expect("a store");
        let d = jobs::fell::designate(s.fauna_mut(), stand, site).expect("a fell designation");
        (s, me, d, store, wood)
    };
    let (mut s, me, d, _, _) = run(0.7);
    for t in 0..200 {
        s.step();
        assert_ne!(job(&s, me).kind, JobKind::Fell, "tick {t}: no room for the stand's wood");
    }
    assert_eq!(state(s.fauna()).designations.get(d).map(|d| d.status), Some(Status::Open));
    assert!(no_store_count(&s, d) > 0, "counted NoReachableStore");
    let (mut s, me, _, store, wood) = run(1.1);
    let mut fell = false;
    for _ in 0..20_000 {
        s.step();
        fell |= job(&s, me).kind == JobKind::Fell;
        if fell && from_flora(&s) > 0.0 && held(&s, me, BioFood::Wood) == 0.0 && state(s.fauna()).items.0.is_empty() {
            break;
        }
    }
    assert!(fell, "room for the stand's wood opens the fell");
    let booked = from_flora(&s);
    eprintln!("wood {wood}, booked {booked}, stored {}", stored(&s, store, BioFood::Wood));
    assert!(booked > 0.0 && booked <= wood * (1.0 + 1e-9), "never more than the stand: {booked} of {wood}");
    assert!(rel_eq(stored(&s, store, BioFood::Wood), booked, 1e-9), "the stand's wood is stored: {} of {booked}", stored(&s, store, BioFood::Wood));
}

#[test]
fn colony_fell_gate_uses_the_wood_the_fell_produces() {
    let mut flora = FloraConfig::default();
    flora.fell_wood_fraction = 0.25;
    flora.fell_dead_wood_fraction = 0.25;
    let mut s = sim(world(&[]), Flora::new(flora), base());
    let site = Site { x: 12, y: TOP, z: 6 };
    let stand = bloomcrown(&mut s, site);
    let wood = s.flora().view().stand_at(site).unwrap().wood;
    let produced = wood * s.flora().config().fell_wood_fraction;
    let me = s.spawn_colonist(At::Face { x: 8, y: TOP, z: 6 }, 0.0).unwrap();
    let body = body_of(&s, me);
    {
        let k = &mut s.fauna_mut().config_mut().settlement;
        k.gather.carry_body_fraction = 2.0 * wood / body;
        k.wood_meat.wood_load = wood;
    }
    place_store(s.fauna_mut(), ground(3, 6), V, produced).unwrap();
    let available = s.with_layers_mut(|w, f, a| jobs::fell::available(w, f, a, &[(stand, site)]));
    assert_eq!(available, vec![stand], "room for the actual fell output opens the gate");
    let op = jobs::dig::request_op(s.fauna_mut(), colony::Request::Fell { stand }, None, ground(site.x, site.z)).unwrap();
    s.with_layers_mut(|w, f, a| colony::commit::commit(a.ecs_mut(), w, f));
    let state = state(s.fauna());
    let receipt = &state.receipts.0[&op];
    let colony::Outcome::Committed(amount) = receipt.outcome else { panic!("fell: {receipt:?}") };
    assert!(rel_eq(amount.taken.organic, produced, 1e-9), "the gate and the fell agree");
}
