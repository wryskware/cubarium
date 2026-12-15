//! J-GATHER-TESTS: the independent test pass on colony P1's J-GATHER slice
//! (`design/colony-p1-plan-2026-10-21.md` §3 wave 2 row; §2.2, §2.3.4, §2.5.2–5, §2.10).
//! Expectations come from the plan's rules and hand-worked numbers, not from what the code
//! prints:
//! - **taken = carried = stored** for each component, through the hands' room (a log larger
//!   than one load goes in two trips), and the cross-layer equalities hold every tick;
//! - **vine beads** (the reserved `gather::VINE` source) are gathered as fruit;
//! - **a bite between the plan and the Commit** (where wildlife eats, §2.3.4): the take books
//!   only what is left, a partial receipt; **a stand gone** between them: refused, nothing
//!   moves, and the emptied designation is never handed out again;
//! - **eating from a store**: only with the body's latch on, bounded by the stomach's room,
//!   the rest stays stored; a hungry colonist with no store food takes no work;
//! - **sleep**: only with a complete shelter it can reach; awake while the hour holds, back to
//!   it; the hour past, done;
//! - **a flight** whose hold ran out (claims released) resumes with its load and stores it;
//!   a failed resume re-claim and a dev-dropped job both deliver their orphaned loads.
//!
//! Tiny flat dry worlds on the static schedule (no plant step, so a pool holds still between
//! ticks), controller-less bodies (they stand still unless a job holds an action), explicit
//! settlement knobs and item units so every amount is a hand-worked number.

use bevy_ecs::prelude::{Res, ResMut, Resource};
use bevy_ecs::schedule::IntoScheduleConfigs;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::jobs::{gather, Yield};
use colony::{BioFood, BuildingKind, ColonyRequests, ColonyState, Dest, Job, JobKind, LotKey, OpId, Outcome, Phase, Reject, Request, SiteCell, Status, Stock, Target};
use cubarium_voxel_fauna::{BodySpec, Command as FaunaCommand, Fauna, FaunaConfig, Founder, Placed, SettlementConfig, Spot, StartingStores};
use cubarium_voxel_flora::{Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, Site, Species, SpurPhase, Taken, VineSeed};
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{FloraLayer, ScheduleMode, Sim, SimConfig, StaticTick, TickPhase, VoxelWorld};

const V: f64 = 0.25;
const DEPTH: u32 = 12;
/// The ground's top cell: soil fills y = 1..=TOP, bodies stand on TOP's face.
const TOP: u32 = 2;

fn flat_world(width: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width,
        height: 8,
        depth: DEPTH,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..width {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Knobs every test names: a load of `load` organic units (FOOD-STAPLE: the fixtures' amounts
/// are round in organic units of 1e-3 for fruit and 1.0 for wood; [`colony_sim`] turns `load`
/// into the share of the first body it is, `gather.carry_body_fraction`), a tenth of a second of
/// work per 1e-3 of fruit and per 1.0 of wood, and no trip margin (every take worth the walk:
/// these tests are not about the gate).
fn knobs(load: f64) -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.units.fruit = 1e-3;
    k.units.wood = 1.0;
    k.gather.carry_body_fraction = load;
    k.trip_margin = 0.0;
    k.gather.fruit_s_per_org = 100.0;
    k.gather.wood_s_per_org = 0.1;
    k.sleep.go_below = 0.0;
    k
}

/// Browser bodies at columns `(x, z, full)` on `world`, through the layer's document, so they
/// come back **without controllers**. A `full` body is placed with its reserve and stomach
/// full (sated: its eating latch stays off); any other is introduced with an empty stomach
/// (hungry: the body's own rule latches it on).
fn bodies(world: &World, flora: &Flora, at: &[(i64, u32, bool)], config: FaunaConfig) -> (Fauna, Vec<u64>) {
    let mut fauna = Fauna::new(config.clone());
    let mut ids = Vec::new();
    for &(x, z, full) in at {
        if full {
            let spec = BodySpec { fullness: Some(1.0), ..BodySpec::default() };
            match fauna.place_body(world, flora, Founder::Browser, Spot::Face(Site { x: x as u32, y: TOP, z }), spec) {
                Ok(Placed::Body { id, .. }) => ids.push(id),
                other => panic!("fixture: a sated body: {other:?}"),
            }
        } else {
            assert!(fauna.apply(world, FaunaCommand::IntroduceFounder { x, z, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
            ids.push(fauna.view().animals.iter().map(|a| a.id).max().unwrap());
        }
    }
    let doc = serde_json::to_value(&fauna).expect("the layer as a document");
    let mut back: Fauna = serde_json::from_value(doc).expect("the document reads");
    *back.config_mut() = config;
    (back, ids)
}

/// A static-schedule sim of controller-less colonists at `(x, z, full)`.
fn colony_sim(world: World, flora: Flora, at: &[(i64, u32, bool)], config: FaunaConfig) -> (Sim, Vec<u64>) {
    let (fauna, ids) = bodies(&world, &flora, at, config);
    let mut sim = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    for &id in &ids {
        sim.make_colonist(id).unwrap();
    }
    // `knobs`' load, organic units, as the first body's share.
    if let Some(&first) = ids.first() {
        let body = sim.fauna().view().animal(first).unwrap().body;
        let g = &mut sim.fauna_mut().config_mut().settlement.gather;
        g.carry_body_fraction /= body;
    }
    for (&id, &(.., full)) in ids.iter().zip(at) {
        if full {
            assert!(!sim.fauna().view().animal(id).unwrap().eating, "fixture: a sated body's latch is off");
        }
    }
    (sim, ids)
}

fn config(k: SettlementConfig) -> FaunaConfig {
    FaunaConfig { settlement: k, ..FaunaConfig::default() }
}

/// Column `(x, z)`'s centre on the ground's top face, metres.
fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

fn state(sim: &Sim) -> ColonyState {
    colony::state(sim.fauna())
}

fn state_mut(sim: &mut Sim) -> bevy_ecs::world::Mut<'_, ColonyState> {
    sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>()
}

fn job(sim: &Sim, id: u64) -> Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

fn carry(sim: &Sim, id: u64) -> Option<Stock> {
    colony::colonist(sim.fauna(), id).and_then(|c| c.2.load).map(|h| h.stock)
}

fn tri(t: Taken) -> [f64; 3] {
    [t.organic, t.mineral, t.energy]
}

fn close3(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(p, q)| (p - q).abs() <= 1e-9 * p.abs().max(q.abs()).max(1.0))
}

/// What store `store`'s lot of `food` holds, organic, mineral and energy (zeros: none).
fn lot(sim: &Sim, store: u64, food: BioFood) -> [f64; 3] {
    state(sim).stores.get(store).and_then(|s| s.lot(LotKey::Bio(food))).map_or([0.0; 3], |h| tri(h.stock.taken(&FloraConfig::default())))
}

fn flora_to_colony(sim: &Sim) -> [f64; 3] {
    let l = sim.flora().view().ledger;
    [l.colony_organic_out, l.colony_mineral_out, l.colony_energy_out]
}

fn closes(sim: &Sim, when: &str) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "{when}");
}

fn dead_wood(sim: &Sim, s: Site) -> [f64; 3] {
    sim.flora().view().ground_at(s).map_or([0.0; 3], |g| [g.dead_wood, g.dead_wood_mineral, g.dead_wood_energy])
}

fn holds_designation(sim: &Sim, d: u64) -> Option<u64> {
    state(sim).claims.holder(Target::Designation(d))
}

// ------------------------------------------------------------------ 1. taken = carried = stored

/// **A log of three loads' worth half again is gathered in two trips, and every component is
/// taken = carried = stored** (the row's first test; §2.2.8). Wood is 1.0 a unit and a load
/// two items, so a log of (3.0, 0.03, 40) goes as a first load of exactly (2.0, 0.02, 80/3) —
/// the hands' room, pro rata — then the rest (1.0, 0.01, 40/3). After the first delivery the
/// store holds the first load and the ground the rest; at the end the store holds the whole
/// log, the ground none, the plants' `colony_*_out` equals the colony's `from_flora` equals
/// what is stored, the books close every tick, and the colonist is idle with empty hands (an
/// emptied designation is not handed out again).
#[test]
fn a_log_two_loads_deep_is_taken_carried_and_stored_equal_per_component() {
    let (mut sim, ids) = colony_sim(flat_world(32), Flora::new(FloraConfig::default()), &[(6, 6, true)], config(knobs(2.0)));
    let me = ids[0];
    let log = Site { x: 10, y: TOP, z: 6 };
    let whole = [3.0, 0.03, 40.0];
    assert!(sim.flora_mut().deposit_recycled(log, Deposit { kind: DepositKind::DeadWood, organic: whole[0], mineral: whole[1], energy: whole[2] }));
    let store = colony::place_store(sim.fauna_mut(), ground(14, 6), V, 100.0).unwrap();
    let d = gather::designate(sim.fauna_mut(), vec![log]).unwrap();
    let first = [2.0, 0.02, 80.0 / 3.0];
    let rest = [1.0, 0.01, 40.0 / 3.0];
    let (mut saw_first_carry, mut saw_first_store) = (false, false);
    let mut done_at = None;
    for t in 0..1200 {
        sim.step();
        closes(&sim, &format!("tick {t}"));
        if let Some(c) = carry(&sim, me) {
            let held = tri(c.taken(&FloraConfig::default()));
            if !saw_first_carry {
                saw_first_carry = true;
                assert!(close3(held, first), "tick {t}: the first load is the hands' room, pro rata: {held:?} vs {first:?}");
                assert!(close3(dead_wood(&sim, log), rest), "tick {t}: the ground keeps the rest: {:?}", dead_wood(&sim, log));
                assert!(close3(flora_to_colony(&sim), first), "tick {t}: taken = carried: {:?}", flora_to_colony(&sim));
            }
        }
        let stored = lot(&sim, store, BioFood::Wood);
        if !saw_first_store && stored[0] > 0.0 {
            saw_first_store = true;
            assert!(close3(stored, first), "tick {t}: the first delivery stores the first load exactly: {stored:?}");
        }
        if close3(stored, whole) && carry(&sim, me).is_none() && job(&sim, me).kind == JobKind::Idle {
            done_at = Some(t);
            break;
        }
    }
    assert!(saw_first_carry && saw_first_store, "the colonist gathered and stored (carried {saw_first_carry}, stored {saw_first_store})");
    assert!(done_at.is_some(), "the whole log reached the store in two trips: stored {:?}, carry {:?}, job {:?}", lot(&sim, store, BioFood::Wood), carry(&sim, me), job(&sim, me));
    assert!(dead_wood(&sim, log)[0] <= 1e-12, "the ground is bare: {:?}", dead_wood(&sim, log));
    assert!(close3(flora_to_colony(&sim), whole) && close3(tri(colony::ledger(sim.fauna()).from_flora), whole), "taken = stored = the log");
    for _ in 0..40 {
        sim.step();
        assert_eq!(job(&sim, me).kind, JobKind::Idle, "an emptied designation is not handed out again");
        assert_eq!(holds_designation(&sim, d), None);
    }
}

// ------------------------------------------------------------------ 2. vine beads

/// A rock block on the ground at `(bx, TOP + 1, z)` with a latticevine rooted west of it on
/// its west face, that face in fruit holding `beads`.
fn vine_block(beads: f64, bx: u32, z: u32) -> (World, Flora, Site, Face) {
    let mut world = flat_world(32);
    world.apply(WorldCommand::SetMaterial { x: i64::from(bx), y: TOP + 1, z, material: Material::Rock });
    let mut c = FloraConfig::default();
    c.latticevine.spread_cost = 1e12;
    c.latticevine.sister_cost = 1e12;
    c.latticevine.transpiration_m3_per_s = 0.0;
    let mut flora = Flora::new(c);
    let face = Face::new(bx, TOP + 1, z, FaceDir::NegX);
    flora.seed_vine(&world, VineSeed { root: Site { x: bx - 1, y: TOP, z }, first: face, reserve: 1e4, lineage: None }).expect("fixture: the vine roots");
    assert!(flora.set_spur(face, SpurPhase::Fruit, beads), "fixture: the face in fruit");
    (world, flora, Site { x: bx, y: TOP + 1, z }, face)
}

/// **Vine beads on a designated site's faces are gathered as fruit** under the reserved
/// `VINE` source: three items of beads on the block's west face (within one load of four) go
/// whole from the face to the store's fruit lot, and the plants' `colony_*_out`, the colony's
/// `from_flora` and the lot are one triple.
#[test]
fn vine_beads_on_a_designated_faces_go_whole_to_the_stores_fruit_lot() {
    let beads = 3e-3;
    let (world, flora, site, face) = vine_block(beads, 12, 6);
    let (mut sim, ids) = colony_sim(world, flora, &[(6, 6, true)], config(knobs(4e-3)));
    let store = colony::place_store(sim.fauna_mut(), ground(16, 6), V, 100.0).unwrap();
    gather::designate(sim.fauna_mut(), vec![site]).unwrap();
    let mut took = false;
    for t in 0..800 {
        sim.step();
        closes(&sim, &format!("tick {t}"));
        took |= state(&sim).receipts.0.values().any(|r| matches!(r.outcome, Outcome::Committed(_)));
        if lot(&sim, store, BioFood::Fruit)[0] > 0.0 && carry(&sim, ids[0]).is_none() {
            break;
        }
    }
    let stored = lot(&sim, store, BioFood::Fruit);
    assert!((stored[0] - beads).abs() <= 1e-12, "the beads, whole, in the fruit lot: {stored:?} (receipts seen: {took})");
    assert!(sim.flora().spur_stock(face, SpurPhase::Fruit) <= 1e-15, "the face is picked bare");
    assert!(close3(flora_to_colony(&sim), stored) && close3(tri(colony::ledger(sim.fauna()).from_flora), stored), "taken = stored: {:?} {stored:?}", flora_to_colony(&sim));
}

// ------------------------------------------------------------------ 3. between the plan and the Commit

/// What happens on the plants the tick a `Take` is asked for, between the boundary that asked
/// and the Commit (in `Settle`, where wildlife has already eaten): a bite of `want` of the
/// stand's fruit the way any consumer takes it (`take_stand_fruit`, booked `consumed_*_out`), or
/// the stand removed. Fires once.
#[derive(Resource, Clone, Copy, Debug)]
struct Between {
    site: Site,
    bite: Option<f64>,
    fired: Option<OpId>,
}

fn between(mut flora: ResMut<FloraLayer>, world: Res<VoxelWorld>, requests: Res<ColonyRequests>, state: Res<ColonyState>, mut b: ResMut<Between>) {
    if b.fired.is_some() {
        return;
    }
    let Some(&op) = requests.0.iter().find(|id| state.ops.0.get(id).is_some_and(|o| matches!(o.request, Request::Take { .. }))) else { return };
    let site = b.site;
    match b.bite {
        Some(want) => {
            assert!(flora.0.take_stand_fruit(site, want).is_some(), "fixture: the bite");
        }
        None => {
            let id = flora.0.view().stand_at(site).expect("fixture: the stand").id;
            flora.0.remove_stand(&world.0, id).expect("fixture: the stand goes");
        }
    }
    b.fired = Some(op);
}

/// A full-grown lanternberry on `(10, 6)` hanging a full crop (`fruit_cap` 2e-3, two items),
/// grown on the plant clock before the sim starts (the static schedule never steps plants).
fn fruiting() -> (World, Flora, Site, f64) {
    let mut world = World::empty(VoxelConfig {
        width: 32,
        height: 8,
        depth: DEPTH,
        voxel_m: V,
        seed: 5,
        day: cubarium_voxel::weather::DayClock { start_hour: 12.0, ..Default::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..DEPTH {
        for x in 0..32 {
            for y in 1..=TOP {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut c = FloraConfig::default();
    c.step_every = 1;
    let l = &mut c.lanternberry;
    l.flower_s = 0.0;
    l.fruit_per_s = 1e-3;
    l.fruit_cap = 2e-3;
    l.fruit_drop_s = 1e9;
    l.fruit_rest_s = 0.0;
    l.fruit_mineral_fraction = 0.01;
    l.propagule_rate = 0.0;
    l.transpiration_m_per_s = 0.0;
    let mut flora = Flora::new(c);
    let wood = flora.config().lanternberry.wood_max;
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: 10, z: 6, species: Species::Lanternberry, wood }));
    let site = Site { x: 10, y: TOP, z: 6 };
    for _ in 0..2000 {
        if flora.view().stand_at(site).is_some_and(|s| s.fruit >= 2e-3 - 1e-12) {
            break;
        }
        flora.step(&mut world);
    }
    let fruit = flora.view().stand_at(site).expect("fixture: the bush lives").fruit;
    assert!(fruit >= 1.5e-3, "fixture: a crop hangs ({fruit})");
    (world, flora, site, fruit)
}

/// The fruiting stand, a colonist, a store and a gather designation over the stand, with the
/// `Between` hook in the static tick's `Settle`.
fn stand_case(bite: Option<f64>) -> (Sim, u64, u64, Site, f64, u64) {
    let (world, flora, site, fruit) = fruiting();
    let (mut sim, ids) = colony_sim(world, flora, &[(6, 6, true)], config(knobs(4e-3)));
    let store = colony::place_store(sim.fauna_mut(), ground(14, 6), V, 100.0).unwrap();
    let d = gather::designate(sim.fauna_mut(), vec![site]).unwrap();
    sim.ecs().insert_resource(Between { site, bite, fired: None });
    sim.ecs().schedule_scope(StaticTick, |_, s| {
        s.add_systems(between.in_set(TickPhase::Settle));
    });
    (sim, ids[0], store, site, fruit, d)
}

/// Real spawned colonists, with controllers: reachable sources above the configured
/// minimum are assigned and stored on a small world without grants or forced jobs.
#[test]
fn spawned_colonists_assign_gathers_and_store_fruit_and_wood() {
    let (world, mut flora, fruit_site, _) = fruiting();
    let wood_site = Site { x: 12, y: TOP, z: 6 };
    assert!(flora.deposit_recycled(wood_site, Deposit {
        kind: DepositKind::DeadWood, organic: 2.0, mineral: 0.02, energy: 20.0,
    }));
    let mut k = knobs(4e-3);
    k.gather.carry_body_fraction = SettlementConfig::default().gather.carry_body_fraction;
    let fauna = Fauna::new(config(k));
    let mut sim = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    let ids: Vec<_> = [5, 15].into_iter().map(|x| {
        sim.spawn_colonist(cubarium_voxel_sim::edit::At::Face { x, y: TOP, z: 6 }, 0.0).unwrap()
    }).collect();
    let store = colony::place_store(sim.fauna_mut(), ground(10, 6), V, 100.0).unwrap();
    for site in [fruit_site, wood_site] {
        gather::designate(sim.fauna_mut(), vec![site]).unwrap();
    }
    let mut assigned = 0;
    for t in 0..240 {
        sim.step();
        assigned += colony::pass(sim.fauna()).assigned;
        if t == 0 || t == 239 {
            eprintln!("tick {t}: pass={:?} designations={:?}", colony::pass(sim.fauna()), state(&sim).designations.list);
            for &id in &ids {
                let a = sim.fauna().view().animal(id).copied().unwrap();
                eprintln!("seat {id}: job={:?} state={:?} eating={} needs={:?}",
                    job(&sim, id), a.state, a.eating, colony::colonist(sim.fauna(), id).unwrap().3);
            }
        }
        closes(&sim, &format!("tick {t}"));
        if lot(&sim, store, BioFood::Fruit)[0] > 0.0 && lot(&sim, store, BioFood::Wood)[0] > 0.0 {
            break;
        }
    }
    assert!(assigned > 0, "idle colonists must accept reachable gathers");
    assert!(lot(&sim, store, BioFood::Fruit)[0] > 0.0, "fruit reached the store");
    assert!(lot(&sim, store, BioFood::Wood)[0] > 0.0, "wood reached the store");
}

/// **A bite and a take on one stand in one tick: the bite first, the take books only what is
/// left** (§2.3.4, the row's second test). The colonist plans a take of the whole crop (F, two
/// items; its hands hold four); a consumer eats 1.5e-3 of it before the Commit. The take's
/// receipt is committed with exactly F − 1.5e-3 organic (a partial receipt), its hands hold
/// that, the plants' `colony_*_out` is that, and after its delivery the store holds that; the
/// books close every tick.
#[test]
fn a_bite_before_the_commit_leaves_the_take_a_partial_receipt_of_what_is_left() {
    let bite = 1.5e-3;
    let (mut sim, me, store, site, fruit, _) = stand_case(Some(bite));
    let left = fruit - bite;
    let mut receipt = None;
    for t in 0..800 {
        sim.step();
        closes(&sim, &format!("tick {t}"));
        if receipt.is_none()
            && let Some(op) = sim.ecs().resource::<Between>().fired
        {
            receipt = Some(state(&sim).receipts.0.get(&op).map(|r| r.outcome).expect("the take's receipt, the tick it was asked"));
            let Some(Outcome::Committed(a)) = receipt else { panic!("a take of what is left commits: {receipt:?}") };
            assert!((a.taken.organic - left).abs() <= 1e-12, "the receipt books only what was left: {} vs {left}", a.taken.organic);
            let held = carry(&sim, me).map(|c| tri(c.taken(&FloraConfig::default()))).expect("in its hands");
            assert!(close3(held, tri(a.taken)) && close3(flora_to_colony(&sim), tri(a.taken)), "receipt = carried = taken: {held:?} {:?}", flora_to_colony(&sim));
            assert!(sim.flora().view().stand_at(site).is_some_and(|s| s.fruit <= 1e-15), "nothing left on the stand");
        }
        if lot(&sim, store, BioFood::Fruit)[0] > 0.0 && carry(&sim, me).is_none() {
            break;
        }
    }
    assert!(receipt.is_some(), "a take was asked");
    let stored = lot(&sim, store, BioFood::Fruit);
    assert!((stored[0] - left).abs() <= 1e-12, "the partial load is stored: {stored:?} vs {left}");
}

/// **A stand gone between the plan and the Commit: the take is refused, nothing moves, and the
/// emptied designation is never handed out again** (§2.3.4: "the designated stand id still
/// occupies the site"). The receipt is `TargetGone`; no stock reached the hands or the
/// colony's books; the colonist goes idle and stays idle with nothing claimed.
#[test]
fn a_stand_gone_before_the_commit_refuses_the_take_and_the_site_is_not_reissued() {
    let (mut sim, me, _, _, _, d) = stand_case(None);
    let mut receipt = None;
    for t in 0..400 {
        sim.step();
        closes(&sim, &format!("tick {t}"));
        if let Some(op) = sim.ecs().resource::<Between>().fired {
            receipt = state(&sim).receipts.0.get(&op).map(|r| r.outcome);
            break;
        }
    }
    assert_eq!(receipt, Some(Outcome::Rejected(Reject::TargetGone)), "the take is refused for the stand gone");
    assert!(carry(&sim, me).is_none(), "nothing in its hands");
    assert!(close3(tri(colony::ledger(sim.fauna()).from_flora), [0.0; 3]) && close3(flora_to_colony(&sim), [0.0; 3]), "nothing booked");
    for t in 0..60 {
        sim.step();
        if t >= 5 {
            assert_eq!(job(&sim, me).kind, JobKind::Idle, "tick {t}: idle, not working an empty site");
            assert_eq!(holds_designation(&sim, d), None, "tick {t}: nothing claimed");
        }
    }
}

/// **A designation over a site with nothing worth the walk is not handed out; once the site
/// holds enough it is — and the display unit changes neither answer** (FOOD-STAPLE, budget §5).
/// The trip margin is set so the break-even take is 0.5 organic units of dead wood for this
/// colonist, this walk (1 m to the site, 1 m on to the store) and this work pace, by the rule
/// `wood_yield × take = margin × (maintenance + motor) × body × (walk / cruise + work)`. A site
/// holding 0.1 is left alone; 1.0 laid on it (1.1 in all) makes it work. The old gate's answer
/// for 0.1 flipped with `units.wood` (a quarter item: 0.25 at 1.0, 0.0025 at 0.01); this one does
/// not.
#[test]
fn a_designation_over_an_emptied_site_waits_until_the_site_holds_enough() {
    for unit in [1.0, 0.01] {
        let mut k = knobs(2.0);
        k.units.wood = unit;
        let (mut sim, ids) = colony_sim(flat_world(32), Flora::new(FloraConfig::default()), &[(6, 6, true)], config(k));
        let me = ids[0];
        let a = sim.fauna().view().animal(me).copied().unwrap();
        let phys = *sim.fauna().config().founder(Founder::Browser);
        let rate = (phys.core.maintenance_per_s + phys.motor_respiration_per_s) * a.body;
        let cruise = phys.cruise_body_lengths_per_s * phys.body_at(a.body).length_m;
        let g = sim.fauna().config().settlement.gather;
        let (walk, even) = (2.0 * 4.0 * V, 0.5);
        let margin = g.wood_yield * even / (rate * (walk / cruise + g.wood_s_per_org * even));
        sim.fauna_mut().config_mut().settlement.trip_margin = margin;
        let site = Site { x: 10, y: TOP, z: 6 };
        assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 0.1, mineral: 0.001, energy: 1.0 }));
        colony::place_store(sim.fauna_mut(), ground(14, 6), V, 100.0).unwrap();
        let d = gather::designate(sim.fauna_mut(), vec![site]).unwrap();
        for t in 0..40 {
            sim.step();
            assert_eq!(job(&sim, me).kind, JobKind::Idle, "unit {unit}, tick {t}: 0.1 of wood does not pay a 2 m walk (break-even 0.5)");
            assert_eq!(holds_designation(&sim, d), None);
        }
        assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 10.0 }));
        let mut gathering = false;
        for _ in 0..10 {
            sim.step();
            gathering |= job(&sim, me).kind == JobKind::Gather && holds_designation(&sim, d) == Some(me);
        }
        assert!(gathering, "unit {unit}: a site worth it is handed out: {:?}", job(&sim, me));
    }
}

// ------------------------------------------------------------------ 4. eating from a store

/// A colonist at a store at its feet holding a fruit lot ten stomachs deep, the lot hauled
/// there by the colonist itself (a granted load), with its eating latch `hungry`.
fn store_with_food(hungry: bool) -> (Sim, u64, u64, [f64; 3], f64) {
    let (mut sim, ids) = colony_sim(flat_world(32), Flora::new(FloraConfig::default()), &[(6, 6, !hungry)], config(knobs(4e-3)));
    let me = ids[0];
    let a = sim.fauna().view().animal(me).copied().unwrap();
    let capacity = sim.fauna().config().founder(Founder::Browser).gut.capacity(a.body);
    assert!(!hungry || a.stomach.total().organic < 0.5 * capacity, "fixture: room in a hungry stomach");
    let whole = [10.0 * capacity, 0.02 * capacity, 150.0 * capacity];
    let at = [a.pose.x, a.pose.y_m, a.pose.z];
    let store = colony::place_store(sim.fauna_mut(), at, V, 1e9).unwrap();
    let sid = colony::give_carry(sim.fauna_mut(), me, Stock::bio(BioFood::Fruit, Taken { organic: whole[0], mineral: whole[1], energy: whole[2] })).unwrap();
    sim.set_colonist_job(me, Job::haul(sid, Dest::Store(store)).at(Phase::Deliver, 0)).unwrap();
    sim.step();
    sim.step();
    assert!(close3(lot(&sim, store, BioFood::Fruit), whole) && job(&sim, me).kind == JobKind::Idle, "fixture: the lot is stored, the haul done");
    if hungry {
        sim.fauna_mut().body_mut(me).eating = true;
    }
    (sim, me, store, whole, capacity)
}

/// **A hungry colonist eats from the store until its stomach is full, and the rest stays
/// stored** (§2.5.3, the row's third test). With its latch on it takes an eat job; afterwards
/// its stomach holds at most its capacity, the lot lost exactly what the colony booked as
/// eaten (each component), the colony's `eaten_out` equals the animals' `swallowed_colony`,
/// and once the latch is off it eats no more: the lot holds still and no eat job is taken.
#[test]
fn a_hungry_colonist_eats_from_the_store_up_to_its_stomachs_room_and_the_rest_stays() {
    let (mut sim, me, store, whole, capacity) = store_with_food(true);
    let mut ate = false;
    for t in 0..60 {
        sim.step();
        closes(&sim, &format!("tick {t}"));
        ate |= job(&sim, me).kind == JobKind::Eat;
        let stomach = sim.fauna().view().animal(me).unwrap().stomach.total().organic;
        assert!(stomach <= capacity * (1.0 + 1e-12), "tick {t}: never past the stomach's room ({stomach} > {capacity})");
    }
    assert!(ate, "the latch on and food in a store: an eat job");
    let eaten = tri(colony::ledger(sim.fauna()).eaten_out);
    assert!(eaten[0] > 0.0, "it ate");
    let left = lot(&sim, store, BioFood::Fruit);
    let want = [whole[0] - eaten[0], whole[1] - eaten[1], whole[2] - eaten[2]];
    assert!(close3(left, want), "the lot less exactly what was eaten: {left:?} vs {want:?}");
    assert!(left[0] >= 8.0 * capacity, "most of a lot ten stomachs deep stays stored: {left:?}");
    let a = sim.fauna().view().animal(me).copied().unwrap();
    assert!(!a.eating, "fed full, the latch is off");
    for t in 0..40 {
        sim.step();
        let a = sim.fauna().view().animal(me).copied().unwrap();
        if a.eating {
            break;
        }
        assert_ne!(job(&sim, me).kind, JobKind::Eat, "tick {t}: no eat job with the latch off");
        assert!(close3(lot(&sim, store, BioFood::Fruit), left), "tick {t}: the lot holds still");
    }
}

/// **Eating only with the body's latch on** (§2.5.5): the same store and food, the latch off,
/// and the colonist takes no eat job and the lot is untouched.
#[test]
fn a_sated_colonist_leaves_the_store_alone() {
    let (mut sim, me, store, whole, _) = store_with_food(false);
    for t in 0..40 {
        sim.step();
        if sim.fauna().view().animal(me).unwrap().eating {
            // The body's own rule latched it on: the rest of the test says nothing.
            assert!(t > 0, "fixture: the latch held off at least one tick");
            return;
        }
        assert_ne!(job(&sim, me).kind, JobKind::Eat, "tick {t}");
        assert!(close3(lot(&sim, store, BioFood::Fruit), whole), "tick {t}: the lot untouched");
    }
}

/// **A hungry colonist with no store food takes no work** (the eat need comes first; with no
/// food to eat from a store it stays idle so its own rules forage). A gather designation over
/// a load of dead wood and a store with room but no food: with the latch on it stays idle and
/// claims nothing; a second, sated colonist beside it takes the work.
#[test]
fn a_hungry_colonist_with_no_store_food_takes_no_work() {
    let (mut sim, ids) = colony_sim(flat_world(32), Flora::new(FloraConfig::default()), &[(6, 5, false), (6, 7, true)], config(knobs(2.0)));
    let (hungry, sated) = (ids[0], ids[1]);
    let site = Site { x: 10, y: TOP, z: 6 };
    assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 2.0, mineral: 0.02, energy: 20.0 }));
    colony::place_store(sim.fauna_mut(), ground(14, 6), V, 100.0).unwrap();
    let d = gather::designate(sim.fauna_mut(), vec![site]).unwrap();
    sim.fauna_mut().body_mut(hungry).eating = true;
    let mut sated_worked = false;
    for t in 0..30 {
        sim.step();
        assert!(sim.fauna().view().animal(hungry).unwrap().eating, "fixture: the latch stays on (an empty stomach)");
        assert_eq!(job(&sim, hungry).kind, JobKind::Idle, "tick {t}: hungry with no store food, no work");
        assert_ne!(holds_designation(&sim, d), Some(hungry));
        sated_worked |= holds_designation(&sim, d) == Some(sated);
        if sim.fauna().view().animal(sated).unwrap().eating {
            break;
        }
    }
    assert!(sated_worked, "the work was there to take: the sated colonist took it");
}

// ------------------------------------------------------------------ 5. sleep in a shelter

/// A sim whose browser lineage's waking chance is 0.1 at every hour and which never rests on
/// its own (`rest_mean_h` 0), so only the colony's preference moves it, with `go_below`.
fn sleepy(go_below: f64) -> (Sim, u64) {
    let mut k = knobs(2.0);
    k.sleep.go_below = go_below;
    let mut c = config(k);
    let r = &mut c.founders[Founder::Browser.index()].rhythm;
    r.day = 0.1;
    r.night = 0.1;
    r.twilight = 0.1;
    r.rest_mean_h = 0.0;
    r.rest_min_h = 0.0;
    let (sim, ids) = colony_sim(flat_world(32), Flora::new(FloraConfig::default()), &[(6, 6, true)], c);
    (sim, ids[0])
}

fn shelter(sim: &mut Sim, x: u32, complete: bool) -> u64 {
    let cells = if complete {
        Vec::new()
    } else {
        vec![SiteCell { cell: [x + 1, TOP + 1, 6], material: Material::Rock, need: None, stock: None, built: false, wear: 0.0, worn: false }]
    };
    colony::place_building(sim.fauna_mut(), BuildingKind::Shelter, [x, TOP, 6], cells, 0.0).unwrap()
}

fn dist_to(sim: &Sim, id: u64, at: [f64; 3]) -> f64 {
    let a = sim.fauna().view().animal(id).copied().unwrap();
    (a.pose.x - at[0]).hypot(a.pose.z - at[2])
}

/// **Its hour near and a complete shelter in reach, an idle colonist walks there and stays**
/// (§2.5.4): a sleep job to that shelter; the colonist ends within reach of it and holds
/// there while the hour holds. The hour past (`go_below` to 0) the job is done.
#[test]
fn an_idle_colonist_whose_hour_is_near_walks_to_a_complete_shelter_and_stays() {
    let (mut sim, me) = sleepy(0.6);
    let b = shelter(&mut sim, 20, true);
    let at = ground(20, 6);
    let reach = sim.fauna().config().settlement.reach_m;
    let start = dist_to(&sim, me, at);
    let mut arrived = None;
    for t in 0..600 {
        sim.step();
        let j = job(&sim, me);
        if t > 2 {
            assert_eq!((j.kind, j.dest), (JobKind::Sleep, Some(Dest::Shelter(b))), "tick {t}: to the shelter");
        }
        if dist_to(&sim, me, at) <= 1.5 * reach {
            arrived = Some(t);
            break;
        }
    }
    assert!(arrived.is_some(), "it reached the shelter (from {start:.2} m, now {:.2} m)", dist_to(&sim, me, at));
    for t in 0..40 {
        sim.step();
        assert_eq!(job(&sim, me).kind, JobKind::Sleep, "tick {t}: it stays while the hour holds");
        assert!(dist_to(&sim, me, at) <= 1.5 * reach, "tick {t}: in the shelter");
    }
    sim.fauna_mut().config_mut().settlement.sleep.go_below = 0.0;
    for _ in 0..3 {
        sim.step();
    }
    assert_eq!(job(&sim, me).kind, JobKind::Idle, "the hour past, done");
}

/// **No complete shelter, no sleep job** (§2.5.4–5): a shelter still a blueprint (an unbuilt
/// cell) never draws it, its hour near or not; with `go_below` 0 a complete one never does.
#[test]
fn an_unfinished_shelter_or_no_hour_draws_no_sleep_job() {
    let (mut sim, me) = sleepy(0.6);
    shelter(&mut sim, 20, false);
    for t in 0..40 {
        sim.step();
        assert_eq!(job(&sim, me).kind, JobKind::Idle, "tick {t}: an unfinished shelter");
    }
    let (mut sim, me) = sleepy(0.0);
    shelter(&mut sim, 20, true);
    for t in 0..40 {
        sim.step();
        assert_eq!(job(&sim, me).kind, JobKind::Idle, "tick {t}: go_below 0 never");
    }
}

/// **Awake while the hour holds, back to the shelter** (§2.5.4: "lie in until the rhythm sleeps
/// it ... awake: back while the hour holds"): a colonist woken in its `Sleeping` phase away
/// from the shelter turns back to `TravelToRest` and walks there.
#[test]
fn woken_while_the_hour_holds_it_goes_back_to_the_shelter() {
    let (mut sim, me) = sleepy(0.6);
    let b = shelter(&mut sim, 20, true);
    sim.set_colonist_job(me, Job { kind: JobKind::Sleep, phase: Phase::Sleeping, dest: Some(Dest::Shelter(b)), ..Job::default() }).unwrap();
    sim.step();
    sim.step();
    assert_eq!(job(&sim, me).phase, Phase::TravelToRest, "awake in its sleeping phase: back to the shelter");
    let at = ground(20, 6);
    let before = dist_to(&sim, me, at);
    for _ in 0..40 {
        sim.step();
    }
    assert!(dist_to(&sim, me, at) < before - 2.0 * V, "it walks back: {before:.2} m to {:.2} m", dist_to(&sim, me, at));
}

// ------------------------------------------------------------------ 6. flight

/// **A flight that outlasted its hold resumes with its load and stores it** (§2.5.2: "The job
/// keeps its carry. It keeps its reservations for `yield_hold_s`, then releases them, and it
/// resumes from its saved phase."). The state a flight leaves after its hold ran out, set by a
/// dev op (no fixture makes a body flee on cue): colonist A gathering, a wood load in its hands
/// (one item; its hands hold two), the designation still marked claimed by it but its claims
/// released. Colonist B stands idle and free beside it. The flight over, A resumes: it holds
/// the designation again (B never does), and its load reaches the store with what it went on
/// to gather. No other colonist can take a designation marked claimed, so a lone flight never
/// loses its claim; the repro at the end shows the path where a resume does lose one.
#[test]
fn a_flight_whose_hold_ran_out_resumes_with_its_load_and_stores_it() {
    let (mut sim, ids) = colony_sim(flat_world(32), Flora::new(FloraConfig::default()), &[(6, 5, true), (6, 7, true)], config(knobs(2.0)));
    let (a, b) = (ids[0], ids[1]);
    let site = Site { x: 10, y: TOP, z: 6 };
    assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 10.0 }));
    let store = colony::place_store(sim.fauna_mut(), ground(14, 6), V, 100.0).unwrap();
    let d = gather::designate(sim.fauna_mut(), vec![site]).unwrap();
    colony::give_carry(sim.fauna_mut(), a, Stock::bio(BioFood::Wood, Taken { organic: 1.0, mineral: 0.01, energy: 10.0 })).unwrap();
    let fled = Job { kind: JobKind::Gather, phase: Phase::Travel, designation: Some(d), target: Some(Target::Site([site.x, site.y, site.z])), yielded: Some(Yield { since: 0, released: true }), ..Job::default() };
    sim.set_colonist_job(a, fled).unwrap();
    state_mut(&mut sim).designations.get_mut(d).unwrap().status = Status::Claimed(a);
    assert_eq!(holds_designation(&sim, d), None, "fixture: the claims released");
    let mut stored_at = None;
    for t in 0..800 {
        sim.step();
        closes(&sim, &format!("tick {t}"));
        assert_ne!(holds_designation(&sim, d), Some(b), "tick {t}: B never takes the designation A works");
        if t < 3 {
            assert!(carry(&sim, a).is_some(), "tick {t}: A keeps its load");
        }
        if lot(&sim, store, BioFood::Wood)[0] >= 2.0 - 1e-9 && carry(&sim, a).is_none() {
            stored_at = Some(t);
            break;
        }
    }
    assert!(stored_at.is_some(), "A's load and the log reached the store: stored {:?}, A carries {:?}, A's job {:?}", lot(&sim, store, BioFood::Wood), carry(&sim, a), job(&sim, a));
}

// ------------------------------------------------------------------ idle carriers

/// Two gathers share a site and resume after releasing their claims. The loser of the
/// site re-claim still takes its own load home through the general idle-carrier path.
#[test]
fn a_failed_resume_reclaim_still_takes_the_carriers_load_home() {
    let (mut sim, ids) = colony_sim(flat_world(32), Flora::new(FloraConfig::default()), &[(6, 5, true), (6, 7, true)], config(knobs(2.0)));
    let (a, b) = (ids[0], ids[1]);
    let site = Site { x: 10, y: TOP, z: 6 };
    assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 2.0, mineral: 0.02, energy: 20.0 }));
    let store = colony::place_store(sim.fauna_mut(), ground(14, 6), V, 100.0).unwrap();
    let ds = [gather::designate(sim.fauna_mut(), vec![site]).unwrap(), gather::designate(sim.fauna_mut(), vec![site]).unwrap()];
    for (&who, &d) in [a, b].iter().zip(&ds) {
        colony::give_carry(sim.fauna_mut(), who, Stock::bio(BioFood::Wood, Taken { organic: 1.0, mineral: 0.01, energy: 10.0 })).unwrap();
        let fled = Job { kind: JobKind::Gather, phase: Phase::Travel, designation: Some(d), target: Some(Target::Site([site.x, site.y, site.z])), yielded: Some(Yield { since: 0, released: true }), ..Job::default() };
        sim.set_colonist_job(who, fled).unwrap();
        state_mut(&mut sim).designations.get_mut(d).unwrap().status = Status::Claimed(who);
    }
    for _ in 0..800 {
        sim.step();
        closes(&sim, "failed resume re-claim");
        if carry(&sim, a).is_none() && carry(&sim, b).is_none() {
            break;
        }
    }
    assert!(
        carry(&sim, b).is_none(),
        "B's load is stored, not held forever: B carries {:?} with job {:?}; the store holds {:?}",
        carry(&sim, b),
        job(&sim, b),
        lot(&sim, store, BioFood::Wood)
    );
    assert!(carry(&sim, a).is_none());
    assert!(state(&sim).items.0.is_empty(), "the loads reached the store, not the ground");
    let gathered = flora_to_colony(&sim);
    assert!(close3(lot(&sim, store, BioFood::Wood), [gathered[0] + 2.0, gathered[1] + 0.02, gathered[2] + 20.0]));
}

/// Dropping a job through the dev API must not strand its stock, even with no designation
/// or loose item left to make the assignment pass run.
#[test]
fn a_dev_dropped_job_takes_its_carried_load_home() {
    let (mut sim, ids) = colony_sim(flat_world(32), Flora::new(FloraConfig::default()), &[(6, 6, true)], config(knobs(2.0)));
    let me = ids[0];
    let store = colony::place_store(sim.fauna_mut(), ground(10, 6), V, 2.0).unwrap();
    let parcel = Taken { organic: 1.0, mineral: 0.01, energy: 10.0 };
    colony::give_carry(sim.fauna_mut(), me, Stock::bio(BioFood::Wood, parcel)).unwrap();
    sim.set_colonist_job(me, Job::walk_to(20, 6)).unwrap();
    sim.set_colonist_job(me, Job::idle()).unwrap();
    sim.step();
    assert_eq!(job(&sim, me).kind, JobKind::Haul);
    assert_eq!(job(&sim, me).dest, Some(Dest::Store(store)));
    for _ in 0..200 {
        sim.step();
        closes(&sim, "dev-dropped carry");
        if job(&sim, me).kind == JobKind::Idle && carry(&sim, me).is_none() { break; }
    }
    assert!(carry(&sim, me).is_none());
    assert!(close3(lot(&sim, store, BioFood::Wood), tri(parcel)));
    assert!(state(&sim).items.0.is_empty());
    assert!(state(&sim).reservations.0.is_empty());
}

/// No store (or no room) means the load becomes a loose item at the carrier's position;
/// adding room later lets the ordinary loose-item haul finish it without losing stock.
#[test]
fn an_idle_carrier_without_store_room_sets_down_then_hauls_when_room_appears() {
    for capacity in [None, Some(0.5)] {
        let (mut sim, ids) = colony_sim(flat_world(32), Flora::new(FloraConfig::default()), &[(6, 6, true)], config(knobs(2.0)));
        let me = ids[0];
        if let Some(capacity) = capacity {
            colony::place_store(sim.fauna_mut(), ground(10, 6), V, capacity).unwrap();
        }
        let parcel = Taken { organic: 1.0, mineral: 0.01, energy: 10.0 };
        colony::give_carry(sim.fauna_mut(), me, Stock::bio(BioFood::Wood, parcel)).unwrap();
        let body = *sim.fauna().view().animal(me).unwrap();
        sim.step();
        closes(&sim, "set down");
        assert!(carry(&sim, me).is_none());
        assert_eq!(job(&sim, me).blocked, Some(colony::Blocked::NoStoreRoom));
        let loose = state(&sim).items.0;
        assert_eq!(loose.len(), 1);
        assert_eq!(loose[0].at, [body.pose.x, body.pose.y_m, body.pose.z]);
        assert!(close3(tri(loose[0].stock.stock.taken(&FloraConfig::default())), tri(parcel)));
        sim.step();
        assert_eq!(job(&sim, me).kind, JobKind::Idle);
        assert_eq!(job(&sim, me).blocked, Some(colony::Blocked::NoStoreRoom));
        let store = colony::place_store(sim.fauna_mut(), ground(10, 6), V, 2.0).unwrap();
        for _ in 0..200 {
            sim.step();
            closes(&sim, "haul set-down load");
            if close3(lot(&sim, store, BioFood::Wood), tri(parcel)) { break; }
        }
        assert!(close3(lot(&sim, store, BioFood::Wood), tri(parcel)));
        assert!(state(&sim).items.0.is_empty());
    }
}

/// The direct route wins over a closer store across a wall. Its last room goes to the
/// lower id; the second carrier reserves the detour store instead of overbooking it.
#[test]
fn idle_carriers_rank_stores_by_route_and_reserve_room_before_other_work() {
    let (mut sim, ids) = colony_sim(flat_world(64), Flora::new(FloraConfig::default()), &[(8, 2, true), (8, 2, true)], config(knobs(2.0)));
    for z in 0..10 {
        for y in TOP + 1..=TOP + 3 {
            sim.world_mut().apply(WorldCommand::SetMaterial { x: 12, y, z, material: Material::Rock });
        }
    }
    let detour = colony::place_store(sim.fauna_mut(), ground(14, 2), V, 1.0).unwrap();
    let direct = colony::place_store(sim.fauna_mut(), ground(4, 8), V, 1.0).unwrap();
    let site = Site { x: 8, y: TOP, z: 2 };
    sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 10.0 });
    let designation = gather::designate(sim.fauna_mut(), vec![site]).unwrap();
    for &id in &ids {
        colony::give_carry(sim.fauna_mut(), id, Stock::bio(BioFood::Wood, Taken { organic: 1.0, mineral: 0.01, energy: 10.0 })).unwrap();
    }
    sim.step();
    assert_eq!(job(&sim, ids[0]).dest, Some(Dest::Store(direct)));
    assert_eq!(job(&sim, ids[1]).dest, Some(Dest::Store(detour)));
    for &id in &ids { assert_eq!(job(&sim, id).kind, JobKind::Haul); }
    assert_eq!(holds_designation(&sim, designation), None, "carried loads precede gathering");
    let s = state(&sim);
    assert_eq!(s.reservations.inbound(direct, None, colony::stock::Measure::Organic), 1.0);
    assert_eq!(s.reservations.inbound(detour, None, colony::stock::Measure::Organic), 1.0);
    closes(&sim, "carrier reservations");
}

#[test]
fn an_idle_carrier_sets_down_when_the_only_store_is_unreachable() {
    let (mut sim, ids) = colony_sim(flat_world(32), Flora::new(FloraConfig::default()), &[(6, 6, true)], config(knobs(2.0)));
    let me = ids[0];
    // Two full-depth walls partition the wrapped strip into disconnected regions.
    for x in [12, 24] {
        for z in 0..DEPTH {
            for y in TOP + 1..8 {
                sim.world_mut().apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
            }
        }
    }
    let store = colony::place_store(sim.fauna_mut(), ground(18, 6), V, 10.0).unwrap();
    colony::give_carry(sim.fauna_mut(), me, Stock::bio(BioFood::Wood, Taken { organic: 1.0, mineral: 0.01, energy: 10.0 })).unwrap();
    sim.step();
    assert!(carry(&sim, me).is_none());
    assert_eq!(job(&sim, me).blocked, Some(colony::Blocked::NoReachableStore));
    assert_eq!(state(&sim).items.0.len(), 1);
    assert_eq!(lot(&sim, store, BioFood::Wood), [0.0; 3]);
    closes(&sim, "unreachable store");
}
