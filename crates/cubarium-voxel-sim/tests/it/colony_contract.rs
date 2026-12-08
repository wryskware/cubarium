//! CONTRACT-TESTS: the independent test pass on colony P1's CONTRACT slice
//! (`design/colony-p1-plan-2026-10-21.md` §3.1 "Tests", from §2.1.3–4, §2.2, §2.3, §2.5,
//! §2.7.5, §2.10). Expectations come from the plan's rules and hand-worked cases, not from what
//! the code prints:
//! - **commit point**: a request made at a tick's boundary lands in that tick's Commit, once,
//!   and the tick's `Sample` observers see it, on every schedule and through `step_static`;
//! - **equality** (1 vs 12 threads) on the static and frozen-water schedules; conservation on
//!   the live ones;
//! - **the transaction rule**: `CellBusy`, cancel, material mismatch, occupancy, one receipt;
//! - **the flush**: caps on cells and chunks, op-id order, a visible backlog, the tick clock;
//! - **stocks**: split and merge conserve every component; store room with inbound reservations;
//! - **reload** at the committed boundary continues as the run that was never saved;
//! - **route epoch** moves with the solid version only; **assignment** is serial, nearest by
//!   route, ties to the lower id; **audit** equalities; **marks** versions; **feeding** bounds.
//!
//! The standing-body dig repro remains ignored for the dig/build implementation slice.
//!
//! Tiny flat dry worlds, no plants, controller-less bodies (they stand still unless a job holds
//! an action), explicit settlement knobs where a timing matters.

use bevy_ecs::prelude::{Query, Res, ResMut, Resource};
use bevy_ecs::schedule::IntoScheduleConfigs;
use colony::stock::Lot;
use colony::{BioFood, BuildingKind, Carry, ColonyRequests, ColonyState, Dest, Held, Job, JobKind, LotKey, Op, OpId, Outcome, Phase, Reject, Request, SiteCell, Stock, Target};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::{DugParcel, Flora, FloraConfig, Taken};
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{FrozenWaterTick, ScheduleMode, Sim, SimConfig, TickPhase, VoxelWorld};

const VOXEL_M: f64 = 0.25;
const DEPTH: u32 = 12;
/// The ground's top cell: soil fills y = 1..=TOP, bodies stand on TOP's face.
const TOP: u32 = 2;

fn flat_world(width: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width,
        height: 6,
        depth: DEPTH,
        voxel_m: VOXEL_M,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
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

/// The knobs a timing test names: a flush every `period` ticks, `retry` ticks of occupancy.
fn knobs(period: u64, retry: u64) -> SettlementConfig {
    SettlementConfig {
        edit_period_s: period as f64 / f64::from(TICK_HZ),
        occupied_retry_s: retry as f64 / f64::from(TICK_HZ),
        ..SettlementConfig::default()
    }
}

/// Browser founder bodies at columns `at`, through the layer's document, so they come back
/// **without controllers** (they hold rest unless a job holds an action).
fn layers(width: u32, at: &[(i64, u32)], settlement: SettlementConfig) -> (World, Fauna, Vec<u64>) {
    // Assignment fixtures need workers free of hunger; J-GATHER gives needs priority.
    layers_with_fullness(width, at, settlement, 1.0)
}

fn layers_with_fullness(width: u32, at: &[(i64, u32)], settlement: SettlementConfig, fullness: f64) -> (World, Fauna, Vec<u64>) {
    let world = flat_world(width);
    let mut fauna = Fauna::new(FaunaConfig { settlement, ..FaunaConfig::default() });
    let mut ids = Vec::new();
    for &(x, z) in at {
        use cubarium_voxel_fauna::{BodySpec, Placed, Spot};
        let spec = BodySpec { fullness: Some(fullness), ..BodySpec::default() };
        match fauna.place_body(&world, &Flora::new(FloraConfig::default()), Founder::Browser,
            Spot::Face(cubarium_voxel_flora::Site { x: x as u32, y: TOP, z }), spec) {
            Ok(Placed::Body { id, .. }) => ids.push(id),
            other => panic!("fixture: a body with explicit fullness: {other:?}"),
        }
    }
    let doc = serde_json::to_value(&fauna).expect("the layer as a document");
    let mut fauna: Fauna = serde_json::from_value(doc).expect("the document reads");
    // The document carries no config (it is the core's state only): the knobs go back on.
    fauna.config_mut().settlement = settlement;
    (world, fauna, ids)
}

fn sim_of(world: World, fauna: Fauna, threads: usize, overlap: bool, mode: ScheduleMode) -> Sim {
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads, overlap, water_every: 1 }, None);
    sim.set_mode(mode);
    sim
}

/// A sim of controller-less colonists at `at`.
fn colony_sim(width: u32, at: &[(i64, u32)], settlement: SettlementConfig, mode: ScheduleMode) -> (Sim, Vec<u64>) {
    let (w, f, ids) = layers(width, at, settlement);
    let mut sim = sim_of(w, f, 1, false, mode);
    for &id in &ids {
        sim.make_colonist(id).unwrap();
    }
    (sim, ids)
}

fn bio(food: BioFood, organic: f64, mineral: f64, energy: f64) -> Stock {
    Stock::bio(food, Taken { organic, mineral, energy })
}

fn pose(sim: &Sim, id: u64) -> [f64; 3] {
    let a = sim.fauna().view().animal(id).copied().expect("the body stands");
    [a.pose.x, a.pose.y_m, a.pose.z]
}

/// Column `(x, z)`'s centre on the ground's top face, metres.
fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * VOXEL_M, f64::from(TOP + 1) * VOXEL_M, (f64::from(z) + 0.5) * VOXEL_M]
}

fn state(sim: &Sim) -> ColonyState {
    colony::state(sim.fauna())
}

fn state_mut(sim: &mut Sim) -> bevy_ecs::world::Mut<'_, ColonyState> {
    sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>()
}

fn material(sim: &Sim, c: [u32; 3]) -> Material {
    sim.world().view().material_at(i64::from(c[0]), c[1], c[2])
}

fn stored(sim: &Sim) -> f64 {
    state(sim).stores.0.iter().flat_map(|s| s.lots.iter()).map(|h| h.stock.qty()).sum()
}

fn carry(sim: &Sim, id: u64) -> Option<Held> {
    colony::colonist(sim.fauna(), id).and_then(|c| c.2.load)
}

fn job(sim: &Sim, id: u64) -> Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

/// Colonist `id` standing at a store at its feet with `stock` in hand, its haul already in
/// `Deliver`: its first boundary asks for `StoreIn`. The store's id.
fn deliver_to_store_at_feet(sim: &mut Sim, id: u64, stock: Stock, capacity: f64) -> u64 {
    let at = pose(sim, id);
    let store = colony::place_store(sim.fauna_mut(), at, VOXEL_M, capacity).unwrap();
    let sid = colony::give_carry(sim.fauna_mut(), id, stock).unwrap();
    sim.set_colonist_job(id, Job::haul(sid, Dest::Store(store)).at(Phase::Deliver, 0)).unwrap();
    store
}

/// An op made the way the boundary makes one (a test seam for the stub jobs' requests): its id
/// from the colony's counter, colonist `by` at its current job generation, at its pose; a
/// terrain op into the queue, any other into this tick's requests.
fn inject(sim: &mut Sim, by: u64, request: Request, stock: Option<Held>) -> OpId {
    let generation = job(sim, by).generation;
    let at = pose(sim, by);
    let tick = sim.world().tick();
    let terrain = request.cell().filter(|_| request.is_terrain());
    let ecs = sim.fauna_mut().ecs_mut();
    let id = {
        let mut s = ecs.resource_mut::<ColonyState>();
        let id = s.ids.take();
        s.ops.0.insert(id, Op { id, colonist: Some(by), generation, request, at, stock, tick, deferred_since: None });
        if let Some(cell) = terrain {
            s.pending.queue.push(id);
            s.pending.by_cell.insert(cell, id);
        }
        id
    };
    if terrain.is_none() {
        ecs.resource_mut::<ColonyRequests>().0.push(id);
    }
    id
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(p, q)| (p - q).abs() <= 1e-9)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn tri(t: Taken) -> [f64; 3] {
    [t.organic, t.mineral, t.energy]
}

/// A rock wall three cells high round the 7 × 7 columns centred on `(cx, cz)`: no walker gets
/// in, and from outside the centre is more than a reach away (a 4-column gap).
fn walled_box(sim: &mut Sim, cx: u32, cz: u32) {
    for dx in -3i64..=3 {
        for dz in -3i64..=3 {
            if dx.abs() != 3 && dz.abs() != 3 {
                continue;
            }
            for y in TOP + 1..=TOP + 3 {
                sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(cx) + dx, y, z: (i64::from(cz) + dz) as u32, material: Material::Rock });
            }
        }
    }
}

// ------------------------------------------------------------------ 1. the commit point

#[derive(Resource, Default)]
struct Seen(Vec<(u64, f64, bool, Vec<(OpId, u64)>)>);

/// What a `Sample` observer sees: the clock, what the stores hold, whether any colonist carries,
/// and the unread receipts `(op, tick)`.
fn observe(w: Res<VoxelWorld>, s: Res<ColonyState>, carries: Query<&Carry>, mut seen: ResMut<Seen>) {
    let stored = s.stores.0.iter().flat_map(|s| s.lots.iter()).map(|h| h.stock.qty()).sum();
    let carrying = carries.iter().any(|c| c.load.is_some());
    seen.0.push((w.0.tick(), stored, carrying, s.receipts.0.values().map(|r| (r.op, r.tick)).collect()));
}

/// **A request made at tick t's boundary commits exactly once, in tick t's Commit, before
/// `Sample`** (§2.1.3, Astra 1), on the chained, overlapped (1 and 4 threads) and frozen-water
/// schedules through `step()`, and through `step_static()`. The colonist stands at the store with
/// its load and its haul in `Deliver`: tick 1's boundary asks for `StoreIn`. The tick's sampler
/// must already see the load in the store and the hands empty, with one receipt stamped with the
/// tick the step started from; later ticks never add it again.
#[test]
fn a_boundary_request_commits_once_in_its_own_tick_before_the_samplers_on_every_schedule() {
    #[derive(Clone, Copy, Debug)]
    enum Drive {
        Step(usize, bool, ScheduleMode),
        StepStatic,
    }
    let drives = [
        Drive::Step(1, false, ScheduleMode::Live),
        Drive::Step(1, true, ScheduleMode::Live),
        Drive::Step(4, true, ScheduleMode::Live),
        Drive::Step(1, false, ScheduleMode::FrozenWater),
        Drive::StepStatic,
    ];
    for drive in drives {
        let (w, f, ids) = layers(32, &[(6, 6)], SettlementConfig::default());
        let (threads, overlap, mode) = match drive {
            Drive::Step(t, o, m) => (t, o, m),
            Drive::StepStatic => (1, false, ScheduleMode::Live),
        };
        let mut sim = sim_of(w, f, threads, overlap, mode);
        sim.make_colonist(ids[0]).unwrap();
        deliver_to_store_at_feet(&mut sim, ids[0], bio(BioFood::Wood, 2.0, 0.0, 0.0), 1000.0);
        sim.ecs().insert_resource(Seen::default());
        match drive {
            Drive::Step(_, _, ScheduleMode::FrozenWater) => {
                sim.ecs().schedule_scope(FrozenWaterTick, |_, s| {
                    s.add_systems(observe.in_set(TickPhase::Sample));
                });
            }
            Drive::Step(..) => sim.add_samplers(observe),
            Drive::StepStatic => sim.add_static_samplers(observe),
        }
        let t0 = sim.world().tick();
        for _ in 0..6 {
            match drive {
                Drive::Step(..) => sim.step(),
                Drive::StepStatic => sim.step_static(),
            }
        }
        let seen = sim.ecs().resource::<Seen>().0.clone();
        let label = format!("{drive:?}");
        assert_eq!(seen.len(), 6, "{label}: the sampler ran once a tick");
        let (_, first_stored, first_carrying, receipts) = &seen[0];
        assert!(close(*first_stored, 2.0), "{label}: tick 1's sampler sees the load stored (stored {first_stored})");
        assert!(!first_carrying, "{label}: and the hands empty");
        assert_eq!(receipts.len(), 1, "{label}: one receipt at tick 1: {receipts:?}");
        assert_eq!(receipts[0].1, t0, "{label}: committed in the Commit of the tick the step started from");
        for (k, (_, s, c, _)) in seen.iter().enumerate() {
            assert!(close(*s, 2.0) && !c, "{label}: sample {k}: stored once, never twice and never back in hand (stored {s})");
        }
    }
}

// ------------------------------------------------------------------ 2. equality and conservation

/// A colony at work: three idle colonists, two loose items and a store (the assignment pass
/// hands out hauls), a dig and a supplied fill queued, the flush every 10 ticks.
fn busy(threads: usize, overlap: bool, mode: ScheduleMode) -> Sim {
    let (w, f, ids) = layers(32, &[(4, 6), (8, 3), (14, 8)], knobs(10, 20));
    let mut sim = sim_of(w, f, threads, overlap, mode);
    for &id in &ids {
        sim.make_colonist(id).unwrap();
    }
    colony::place_store(sim.fauna_mut(), ground(10, 10), VOXEL_M, 1000.0).unwrap();
    colony::place_item(sim.fauna_mut(), bio(BioFood::Wood, 2.0, 0.1, 30.0), ground(6, 5)).unwrap();
    colony::place_item(sim.fauna_mut(), bio(BioFood::Fruit, 0.5, 0.01, 8.0), ground(12, 7)).unwrap();
    colony::request_cell(sim.fauna_mut(), [20, TOP, 2], Material::Soil, Material::Air, None).unwrap();
    let supply = colony::place_item(sim.fauna_mut(), Stock::cells(Material::Rock, 1), ground(22, 2)).unwrap();
    colony::request_cell(sim.fauna_mut(), [22, TOP + 1, 2], Material::Air, Material::Rock, Some(supply)).unwrap();
    sim
}

/// **1 vs 12 threads on the static and frozen-water schedules: equal colony state every tick
/// and equal fauna save bytes** (§2.1.5, §3.1 test 2), with hauls under way and cell ops flushed.
#[test]
fn a_working_colony_is_byte_equal_at_one_thread_and_twelve_on_static_and_frozen_water() {
    for mode in [ScheduleMode::Static, ScheduleMode::FrozenWater] {
        let run = |threads: usize| {
            let mut sim = busy(threads, false, mode);
            let mut trace = Vec::new();
            for _ in 0..240 {
                sim.step();
                trace.push(state(&sim));
            }
            (trace, sim.fauna().save(), colony::pass(sim.fauna()))
        };
        let (one, twelve) = (run(1), run(12));
        for (t, (a, b)) in one.0.iter().zip(&twelve.0).enumerate() {
            assert!(a == b, "{mode:?} tick {}: the colony state differs at 1 and 12 threads", t + 1);
        }
        assert!(one.1 == twelve.1, "{mode:?}: the fauna saves differ at 1 and 12 threads");
        let last = one.0.last().unwrap();
        assert!(last.ledger.cells_from_world.iter().sum::<u64>() >= 1 && last.ledger.cells_to_world.iter().sum::<u64>() >= 1, "{mode:?}: fixture: both cell ops flushed");
        assert!(stored_in(last) > 0.0, "{mode:?}: fixture: a haul reached the store");
    }
}

fn stored_in(s: &ColonyState) -> f64 {
    s.stores.0.iter().flat_map(|s| s.lots.iter()).map(|h| h.stock.qty()).sum()
}

/// **The live schedules conserve** (§2.1.5, §2.2.8): the colony's own books, the cross-layer
/// equalities and the cells close on the chained and overlapped ticks.
#[test]
fn a_working_colony_conserves_on_the_live_schedules() {
    for (threads, overlap) in [(1, false), (4, true)] {
        let mut sim = busy(threads, overlap, ScheduleMode::Live);
        for _ in 0..240 {
            sim.step();
        }
        let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
        assert_eq!(r.out_of(1e-9), None, "threads {threads} overlap {overlap}: {r:?}");
        let l = colony::ledger(sim.fauna());
        assert!(l.cells_from_world.iter().sum::<u64>() >= 1 && l.cells_to_world.iter().sum::<u64>() >= 1, "fixture: both cell ops flushed");
    }
}

// ------------------------------------------------------------------ 3. the transaction rule

/// **A second op on a cell with a pending op is refused at once, `CellBusy`** (§2.10.3): two
/// digs of one cell can't make two loads. The first digs; the world loses one cell; the colony
/// gains one cells stock.
#[test]
fn a_second_op_on_a_pending_cell_is_cell_busy_and_only_the_first_digs() {
    let (mut sim, _) = colony_sim(32, &[], knobs(10, 20), ScheduleMode::Static);
    sim.step(); // a first flush tick passes with nothing queued
    let cell = [9, TOP, 4];
    let first = colony::request_cell(sim.fauna_mut(), cell, Material::Soil, Material::Air, None).unwrap();
    let second = colony::request_cell(sim.fauna_mut(), cell, Material::Soil, Material::Air, None).unwrap();
    assert_ne!(first, second);
    let r = colony::take_receipt(sim.fauna_mut(), second).expect("refused at once, before any tick");
    assert_eq!(r.outcome, Outcome::Rejected(Reject::CellBusy));
    assert!(colony::take_receipt(sim.fauna_mut(), second).is_none(), "a receipt is read once");
    for _ in 0..25 {
        sim.step();
    }
    assert_eq!(material(&sim, cell), Material::Air, "the first dug it");
    let got = colony::take_receipt(sim.fauna_mut(), first).expect("the first op's receipt");
    let Outcome::Committed(a) = got.outcome else { panic!("the first committed: {got:?}") };
    assert_eq!(a.cells, 1, "one cell out of the world");
    let cells: u32 = state(&sim).items.0.iter().filter_map(|i| i.stock.stock.cell_count()).map(|(_, n)| n).sum();
    assert_eq!(cells, 1, "one load, not two");
    assert_eq!(colony::ledger(sim.fauna()).cells_from_world[Material::Soil as usize], 1);
}

/// **A cancel before the flush returns the reserved stock and the op never places** (§2.10.2,
/// §3.1 test 3): a dev fill op from a loose supply, cancelled before its flush. The supply comes
/// back whole (its stock id kept), one `Cancelled`
/// receipt, and the cell stays air through the flush.
#[test]
fn a_cancelled_fill_returns_its_supply_to_its_site_and_never_places() {
    let (mut sim, _) = colony_sim(32, &[], knobs(10, 20), ScheduleMode::Static);
    sim.step(); // the flush clock now waits 10 ticks
    let lay = ground(5, 5);
    let supply = colony::place_item(sim.fauna_mut(), Stock::cells(Material::Rock, 1), lay).unwrap();
    let cell = [5, TOP + 1, 5];
    let op = colony::request_cell(sim.fauna_mut(), cell, Material::Air, Material::Rock, Some(supply)).unwrap();
    assert!(state(&sim).items.get(supply).is_none(), "fixture: the op owns the supply while pending");
    colony::cancel(sim.fauna_mut(), op).unwrap();
    let s = state(&sim);
    let back = s.items.get(supply).expect("the supply is loose again, under its own id");
    assert_eq!(back.stock.stock, Stock::cells(Material::Rock, 1));
    assert_eq!(state(&sim).items.get(supply).unwrap().at, lay);
    assert_eq!(colony::take_receipt(sim.fauna_mut(), op).map(|r| r.outcome), Some(Outcome::Rejected(Reject::Cancelled)));
    for _ in 0..25 {
        sim.step();
    }
    assert_eq!(material(&sim, cell), Material::Air, "a cancelled op never places");
    assert_eq!(colony::ledger(sim.fauna()).cells_to_world.iter().sum::<u64>(), 0);
}

/// **A gone carrier's pending op is cancelled and its stock lies loose at the op's site**
/// (§2.10.2, CONTRACT's "ops of gone colonists cancelled"): a colonist's fill op, its colonist
/// removed before the flush. The cell stays air, the supply is loose at the op's site, the op's
/// one receipt is a refusal.
#[test]
fn a_removed_colonists_pending_fill_is_cancelled_and_its_stock_lies_at_the_op_site() {
    let (mut sim, ids) = colony_sim(32, &[(8, 6)], knobs(10, 20), ScheduleMode::Static);
    sim.step();
    let at = pose(&sim, ids[0]);
    let held = Held { id: state_mut(&mut sim).ids.take(), stock: Stock::cells(Material::Rock, 1) };
    state_mut(&mut sim).ledger.cells_granted_in[Material::Rock as usize] += 1;
    let cell = [8, TOP + 1, 9];
    let op = inject(&mut sim, ids[0], Request::Cell { cell, expect: Material::Air, to: Material::Rock }, Some(held.clone()));
    sim.edit(|e| e.remove_animal(ids[0])).unwrap();
    for _ in 0..25 {
        sim.step();
    }
    assert_eq!(material(&sim, cell), Material::Air, "the op never placed");
    let s = state(&sim);
    assert!(s.ops.0.is_empty() && s.pending.queue.is_empty(), "nothing pending");
    let item = s.items.get(held.id).expect("the stock lies loose");
    assert!(near(item.at, at), "at the op's site {at:?}, not {:?}", item.at);
    let r = s.receipts.0.get(&op).expect("one receipt");
    assert!(matches!(r.outcome, Outcome::Rejected(_)), "{r:?}");
}

/// **An expected-material mismatch is rejected and its stock returns** (§2.10.4): a fill
/// expecting air on a soil cell. Refused `MaterialChanged`, the supply loose again, the world
/// unchanged; a dig expecting rock on soil is refused the same way.
#[test]
fn a_material_mismatch_is_refused_and_its_stock_returns() {
    let (mut sim, _) = colony_sim(32, &[], knobs(10, 20), ScheduleMode::Static);
    let supply = colony::place_item(sim.fauna_mut(), Stock::cells(Material::Rock, 1), ground(3, 3)).unwrap();
    let soil = [3, TOP, 3];
    let fill = colony::request_cell(sim.fauna_mut(), soil, Material::Air, Material::Rock, Some(supply)).unwrap();
    let dig = colony::request_cell(sim.fauna_mut(), [4, TOP, 3], Material::Rock, Material::Air, None).unwrap();
    // One period of steps holds exactly one flush, wherever the flush's phase puts it.
    for _ in 0..10 {
        sim.step();
    }
    assert_eq!(colony::take_receipt(sim.fauna_mut(), fill).map(|r| r.outcome), Some(Outcome::Rejected(Reject::MaterialChanged)));
    assert_eq!(colony::take_receipt(sim.fauna_mut(), dig).map(|r| r.outcome), Some(Outcome::Rejected(Reject::MaterialChanged)));
    assert_eq!((material(&sim, soil), material(&sim, [4, TOP, 3])), (Material::Soil, Material::Soil), "the world unchanged");
    assert_eq!(state(&sim).items.get(supply).map(|i| i.stock.stock.clone()), Some(Stock::cells(Material::Rock, 1)), "the supply returned whole");
}

/// **An animal standing in a cell turning solid defers the op, then it is refused**
/// (§2.6.2, §2.10.4): a fill of the cell a body stands in waits at every flush until
/// `occupied_retry_s` has passed since it was first deferred, then is refused `Occupied`, its
/// supply loose again, the cell still air. The control, the same fill one cell aside, commits at
/// the first flush.
#[test]
fn a_fill_into_a_standing_body_waits_then_is_refused_and_an_empty_cell_fills() {
    let (period, retry) = (10, 20);
    let (w, f, ids) = layers(32, &[(8, 6)], knobs(period, retry));
    let mut sim = sim_of(w, f, 1, false, ScheduleMode::Static);
    let body = sim.fauna().view().animal(ids[0]).copied().unwrap();
    let col = ((body.pose.x / VOXEL_M).floor() as u32, (body.pose.z / VOXEL_M).floor() as u32);
    let held_cell = [col.0, TOP + 1, col.1];
    let free_cell = [col.0, TOP + 1, col.1 + 4];
    let s1 = colony::place_item(sim.fauna_mut(), Stock::cells(Material::Soil, 1), ground(col.0 + 2, col.1)).unwrap();
    let s2 = colony::place_item(sim.fauna_mut(), Stock::cells(Material::Soil, 1), ground(col.0 + 2, col.1 + 4)).unwrap();
    let held_op = colony::request_cell(sim.fauna_mut(), held_cell, Material::Air, Material::Soil, Some(s1)).unwrap();
    let free_op = colony::request_cell(sim.fauna_mut(), free_cell, Material::Air, Material::Soil, Some(s2)).unwrap();
    let t0 = sim.world().tick();
    let mut refused_at = None;
    for _ in 0..(retry + 2 * period + 2) {
        let t = sim.world().tick();
        sim.step();
        if refused_at.is_none() && state(&sim).receipts.0.contains_key(&held_op) {
            refused_at = Some(t);
        }
        assert_eq!(material(&sim, held_cell), Material::Air, "tick {t}: never sealed over the body");
    }
    assert_eq!(material(&sim, free_cell), Material::Soil, "the empty cell filled");
    assert!(matches!(state(&sim).receipts.0.get(&free_op).map(|r| r.outcome), Some(Outcome::Committed(_))));
    let at = refused_at.expect("the held fill was refused in the end");
    assert!(at - t0 >= retry, "it waited at least occupied_retry_s ({retry} ticks) before refusing (refused {} ticks in)", at - t0);
    assert!(at - t0 < retry + 2 * period, "and was refused at a flush soon after (refused {} ticks in)", at - t0);
    assert_eq!(state(&sim).receipts.0.get(&held_op).map(|r| r.outcome), Some(Outcome::Rejected(Reject::Occupied)));
    assert_eq!(state(&sim).items.get(s1).map(|i| i.stock.stock.clone()), Some(Stock::cells(Material::Soil, 1)), "its supply returned");
    assert!(sim.fauna().view().animal(ids[0]).is_some(), "the body still stands");
}

/// **Each accepted op has one receipt, read once, and a replayed receipt changes nothing**
/// (§2.10.5): a store haul's `StoreIn` leaves one receipt, the haul consumes it at its next
/// boundary and ends; putting the consumed receipt back (a replay) and stepping on moves no
/// stock and wakes no job.
#[test]
fn a_committed_op_has_one_receipt_read_once_and_a_replay_changes_nothing() {
    let (mut sim, ids) = colony_sim(32, &[(6, 6)], SettlementConfig::default(), ScheduleMode::Static);
    deliver_to_store_at_feet(&mut sim, ids[0], bio(BioFood::Wood, 2.0, 0.0, 0.0), 1000.0);
    sim.step();
    let s = state(&sim);
    assert_eq!(s.receipts.0.len(), 1, "one receipt for the one op");
    let (&op, receipt) = s.receipts.0.iter().next().unwrap();
    let receipt = *receipt;
    assert!(matches!(receipt.outcome, Outcome::Committed(_)));
    sim.step();
    assert!(state(&sim).receipts.0.is_empty(), "the job read it");
    assert_eq!(job(&sim, ids[0]).kind, JobKind::Idle, "and is done");
    let before = (stored(&sim), carry(&sim, ids[0]), job(&sim, ids[0]), state(&sim).items.clone());
    state_mut(&mut sim).receipts.0.insert(op, receipt);
    for _ in 0..3 {
        sim.step();
    }
    let after = (stored(&sim), carry(&sim, ids[0]), job(&sim, ids[0]), state(&sim).items.clone());
    assert_eq!(after, before, "a replayed receipt moves nothing");
}

// ------------------------------------------------------------------ the flush

/// **The flush: at most `flush_max_cells` cells in at most `flush_max_chunks` chunks, op-id
/// order, the rest waiting visibly, one flush a period on the tick clock** (§2.1.4). Five digs
/// on a 64-wide world, ops in the order a0 (chunk 0), b0 (chunk 1), a1, b1, a2; caps 2 cells and
/// 1 chunk. Hand-worked: flush 1 writes a0, a1 (b0 is the second chunk); flush 2 b0, b1; flush 3
/// a2; each a period after the last, the backlog 3, 1, 0.
#[test]
fn the_flush_writes_capped_batches_in_op_order_a_period_apart() {
    let period = 10;
    let settlement = SettlementConfig { flush_max_cells: 2, flush_max_chunks: 1, ..knobs(period, 20) };
    let (mut sim, _) = colony_sim(64, &[], settlement, ScheduleMode::Static);
    let cells = [[2, TOP, 4], [40, TOP, 4], [3, TOP, 4], [41, TOP, 4], [4, TOP, 4]];
    for c in cells {
        colony::request_cell(sim.fauna_mut(), c, Material::Soil, Material::Air, None).unwrap();
    }
    let mut dug_at = [None; 5];
    let mut backlog = Vec::new();
    for _ in 0..(4 * period) {
        let t = sim.world().tick();
        sim.step();
        let p = colony::commit_pass(sim.fauna());
        if p.flushed {
            assert!(cubarium_voxel::cadence::on_phase(t, period, cubarium_voxel::cadence::COLONY_FLUSH), "tick {t}");
            backlog.push(p.backlog);
        }
        for (k, c) in cells.iter().enumerate() {
            if dug_at[k].is_none() && material(&sim, *c) == Material::Air {
                dug_at[k] = Some(t);
            }
        }
    }
    let at: Vec<u64> = dug_at.iter().map(|t| t.expect("every dig flushed")).collect();
    let (f1, f2, f3) = (at[0], at[1], at[4]);
    assert_eq!((at[2], at[3]), (f1, f2), "flush 1 = a0 + a1, flush 2 = b0 + b1: {at:?}");
    assert!(f1 < f2 && f2 < f3, "three flushes in order: {at:?}");
    assert_eq!((f2 - f1, f3 - f2), (period, period), "a period apart on the tick clock: {at:?}");
    assert_eq!(&backlog[..3], &[3, 1, 0], "the backlog after each flush");
}

// ------------------------------------------------------------------ 4. stocks

/// splitmix64: a small, seeded, reproducible stream.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Every component of `pieces`, summed: organic, mineral, energy, cells, parcels, m³.
fn components(pieces: &[Stock], flora: &FloraConfig) -> [f64; 6] {
    let mut c = [0.0; 6];
    for p in pieces {
        let t = p.taken(flora);
        c[0] += t.organic;
        c[1] += t.mineral;
        c[2] += t.energy;
        if let Stock::Cells { count, parcels, .. } = p {
            c[3] += f64::from(*count);
            c[4] += parcels.len() as f64;
        }
        c[5] += p.m3();
    }
    c
}

/// **Split and merge conserve every component** (§2.2.1; §3.1 test 4, a property over random
/// sequences). For each stock kind, 64 seeded sequences of 40 random splits (wants from zero to
/// past the whole, and NaN) and merges: the pieces' components always sum to the start's
/// (relative 1e-12: a few ulps of float addition; counts exactly), every piece keeps its key,
/// none goes negative or empty, a split of nothing is `None`, a merge across keys is refused
/// unchanged. A failure names its kind, seed and step.
#[test]
fn split_and_merge_conserve_every_component_over_random_sequences() {
    let flora = FloraConfig::default();
    let parcel = |o: f64| DugParcel { litter: Taken { organic: o, mineral: 0.1 * o, energy: 15.0 * o }, ..DugParcel::default() };
    let starts = [
        bio(BioFood::Fruit, 3.7, 0.023, 61.0),
        Stock::Meal { parts: vec![Lot { food: BioFood::Fruit, amount: Taken { organic: 1.3, mineral: 0.01, energy: 20.0 } }, Lot { food: BioFood::Meat, amount: Taken { organic: 0.9, mineral: 0.07, energy: 18.5 } }], cooked: true },
        Stock::Cells { material: Material::Soil, count: 9, parcels: vec![parcel(0.3), parcel(0.0), parcel(1.1), parcel(0.05)] },
        Stock::Water { m3: 0.0731 },
    ];
    for start in starts {
        let key = start.key();
        let want = components(std::slice::from_ref(&start), &flora);
        for seed in 0..64u64 {
            let mut rng = Rng(seed * 7919 + 1);
            let mut pieces = vec![start.clone()];
            for step in 0..40 {
                let label = format!("{key:?} seed {seed} step {step}");
                let k = (rng.next() % pieces.len() as u64) as usize;
                if pieces.len() > 1 && rng.next() % 3 == 0 {
                    let j = (k + 1 + (rng.next() % (pieces.len() as u64 - 1)) as usize) % pieces.len();
                    let (keep, gone) = (k.min(j), k.max(j));
                    let other = pieces.remove(gone);
                    pieces[keep].merge(other).unwrap_or_else(|_| panic!("{label}: one key merges"));
                } else {
                    let qty = pieces[k].qty();
                    let w = match rng.next() % 6 {
                        0 => 0.0,
                        1 => f64::NAN,
                        2 => qty * 1.5 + 1.0,
                        _ => qty * rng.unit() + if matches!(key, LotKey::Cells(_)) { 1.0 } else { 0.0 },
                    };
                    let before = pieces[k].clone();
                    match pieces[k].split(w) {
                        Some(part) => {
                            assert_eq!(part.key(), key, "{label}");
                            assert!(!part.is_empty(), "{label}: a split never hands out an empty stock");
                            pieces.push(part);
                        }
                        None => assert_eq!(pieces[k], before, "{label}: a split of nothing ({w}) leaves it whole"),
                    }
                }
                pieces.retain(|p| !p.is_empty());
                if pieces.is_empty() {
                    pieces.push(match &start {
                        Stock::Water { .. } => Stock::Water { m3: 0.0 },
                        _ => start.clone(),
                    });
                    break;
                }
                let got = components(&pieces, &flora);
                for (i, (g, w)) in got.iter().zip(want).enumerate() {
                    let tol = if i == 3 || i == 4 { 0.0 } else { 1e-12 * w.abs().max(1e-300) };
                    assert!((g - w).abs() <= tol, "{label}: component {i} is {g}, started {w}");
                }
                for p in &pieces {
                    assert!(p.validate().is_ok(), "{label}: {p:?}");
                    assert_eq!(p.key(), key, "{label}");
                }
            }
        }
        let mut a = start.clone();
        let other = if matches!(key, LotKey::Water) { bio(BioFood::Wood, 1.0, 0.0, 0.0) } else { Stock::Water { m3: 1.0 } };
        assert_eq!(a.merge(other.clone()), Err(other), "{key:?}: a merge across keys hands it back");
        assert_eq!(a, start, "{key:?}: and leaves the stock as it was");
    }
}

/// **A store never passes its capacity with inbound room reserved** (§2.2.3, §2.3.2): a store
/// with room for one and a half loads (organic units, FOOD-STAPLE), two loose loads of 2.0 each, two idle colonists.
/// The assignment pass hands one haul out (its room reserved) and not the second; over the whole
/// run, held + reserved never passes the capacity and the second item is never stored.
#[test]
fn reserved_inbound_room_keeps_a_store_within_its_capacity() {
    let (mut sim, ids) = colony_sim(32, &[(6, 6), (6, 8)], SettlementConfig::default(), ScheduleMode::Static);
    let m = colony::stock::Measure::Organic;
    let one = bio(BioFood::Wood, 2.0, 0.0, 0.0);
    let item = one.qty();
    let capacity = 1.5 * item;
    let store = colony::place_store(sim.fauna_mut(), ground(14, 7), VOXEL_M, capacity).unwrap();
    colony::place_item(sim.fauna_mut(), one.clone(), ground(8, 6)).unwrap();
    colony::place_item(sim.fauna_mut(), one.clone(), ground(8, 8)).unwrap();
    sim.step();
    let hauling = ids.iter().filter(|&&id| job(&sim, id).kind == JobKind::Haul).count();
    assert_eq!(hauling, 1, "one haul handed out; the second item has no room");
    for t in 0..400 {
        let s = state(&sim);
        let st = s.stores.get(store).unwrap();
        let committed = st.held(m) + s.reservations.inbound(store, None, m);
        assert!(committed <= capacity + 1e-9, "tick {t}: held + reserved {committed} > capacity {capacity}");
        sim.step();
    }
    let st = state(&sim).stores.get(store).cloned().unwrap();
    assert!(close(st.held(m), item), "exactly the first item was stored ({} organic units)", st.held(m));
}

// ------------------------------------------------------------------ 5. reload

/// **Save at the committed boundary with a carry in transit, a pending op, a supplied blueprint
/// and a reservation; load; continue on the static schedule: it equals the run that was never
/// saved** (§2.8, §3.1 test 5). The pending dig flushes after the load, on the saved flush
/// clock. (Orphan carries, missing cross-references and other schemas are refused or set down
/// by the ported `colony_load_validation.rs` and `colony_c_tests.rs` cases.)
#[test]
fn a_save_mid_haul_with_a_pending_op_and_a_supplied_blueprint_continues_as_if_never_saved() {
    let period = 40;
    let (mut sim, ids) = colony_sim(32, &[(4, 6), (12, 3)], knobs(period, 20), ScheduleMode::Static);
    let (hauler, builder) = (ids[0], ids[1]);
    colony::place_store(sim.fauna_mut(), ground(26, 10), VOXEL_M, 1000.0).unwrap();
    colony::place_item(sim.fauna_mut(), bio(BioFood::Wood, 2.0, 0.05, 30.0), ground(5, 6)).unwrap();
    // A blueprint cell at the builder's feet, supplied by its first boundary.
    let b = pose(&sim, builder);
    let cell = [(b[0] / VOXEL_M).floor() as u32, TOP + 1, (b[2] / VOXEL_M).floor() as u32];
    let need = Some((LotKey::Cells(Material::Soil as u8), 1.0));
    let building = colony::place_building(sim.fauna_mut(), BuildingKind::Shelter, cell, vec![SiteCell { cell, material: Material::Soil, need, stock: None, built: false, wear: 0.0, worn: false }], 0.0).unwrap();
    let sid = colony::give_carry(sim.fauna_mut(), builder, Stock::cells(Material::Soil, 1)).unwrap();
    sim.set_colonist_job(builder, Job::haul(sid, Dest::Blueprint { building, cell }).at(Phase::Deliver, 0)).unwrap();
    // Tick zero is a flush boundary; the second dig waits for the next divisible tick.
    colony::request_cell(sim.fauna_mut(), [20, TOP, 1], Material::Soil, Material::Air, None).unwrap();
    for _ in 0..4 {
        sim.step();
    }
    let pending = colony::request_cell(sim.fauna_mut(), [21, TOP, 1], Material::Soil, Material::Air, None).unwrap();
    for _ in 0..4 {
        sim.step();
    }
    let s = state(&sim);
    assert!(carry(&sim, hauler).is_some(), "fixture: a carry in transit");
    assert!(s.reservations.0.contains_key(&hauler), "fixture: its store room reserved");
    assert!(s.ops.0.contains_key(&pending), "fixture: an op pending");
    assert!(s.buildings.get(building).unwrap().cells[0].stock.is_some(), "fixture: the blueprint supplied");
    let world = World::load(&sim.world().save()).expect("the world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).expect("the plants load");
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&sim.fauna().save()).expect("the animals load");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    loaded.set_mode(ScheduleMode::Static);
    assert_eq!(state(&loaded), state(&sim), "the colony state loads back");
    for t in 0..(2 * period) {
        sim.step();
        loaded.step();
        assert!(state(&sim) == state(&loaded), "tick {t}: the colony state differs after the load");
        assert!(sim.fauna().save() == loaded.fauna().save(), "tick {t}: the animals differ after the load");
        assert!(sim.world().save() == loaded.world().save(), "tick {t}: the world differs after the load");
    }
    assert_eq!(material(&loaded, [21, TOP, 1]), Material::Air, "fixture: the pending dig flushed after the load");
}

// ------------------------------------------------------------------ 6. route epoch

/// **The colony's prepared graph and its caches are invalidated when the solid version moves,
/// and not otherwise** (§2.4.1–2, §3.1 test 6): a walking colonist keeps its approach face and
/// field across ticks with no edit and across a solid→solid retype far away; a dig far away moves
/// the solid version and drops them (one invalidation, the field rebuilt).
#[test]
fn the_route_epoch_moves_with_the_solid_version_only() {
    let (mut sim, ids) = colony_sim(32, &[(4, 6)], SettlementConfig::default(), ScheduleMode::Static);
    sim.set_colonist_job(ids[0], Job::walk_to(20, 6)).unwrap();
    let counters = |sim: &Sim| colony::route_counters(sim.fauna());
    for _ in 0..3 {
        sim.step();
    }
    let c0 = counters(&sim);
    assert!(c0.field_builds >= 1 && c0.fields >= 1, "fixture: a field is held: {c0:?}");
    for _ in 0..3 {
        sim.step();
    }
    let c1 = counters(&sim);
    assert_eq!((c1.invalidations, c1.field_builds), (c0.invalidations, c0.field_builds), "no edit: kept");
    sim.world_mut().apply(WorldCommand::SetMaterial { x: 28, y: 1, z: 11, material: Material::Rock });
    sim.step();
    let c2 = counters(&sim);
    assert_eq!((c2.invalidations, c2.field_builds), (c1.invalidations, c1.field_builds), "a solid-to-solid retype: kept");
    sim.world_mut().apply(WorldCommand::SetMaterial { x: 28, y: TOP, z: 11, material: Material::Air });
    sim.step();
    let c3 = counters(&sim);
    assert_eq!(c3.invalidations, c2.invalidations + 1, "a dig moves the solid version: one invalidation");
    assert!(c3.field_builds > c2.field_builds, "the walk's field is rebuilt on the new epoch");
    assert_eq!(job(&sim, ids[0]).blocked, None, "and the walk goes on");
}

/// **"Unreachable" is not "route not ready"** (§2.3.6, §2.4.1): with a prepared graph, an
/// item the colonist cannot reach counts `Unreachable` on the open designations, never
/// `RouteNotReady`. (A missing graph is not reachable from outside: the boundary prepares every
/// lineage it needs each tick.)
#[test]
fn an_unreachable_target_with_a_prepared_graph_is_unreachable_not_route_not_ready() {
    let (mut sim, _) = colony_sim(32, &[(4, 6)], SettlementConfig::default(), ScheduleMode::Static);
    // The item inside a walled box no walker gets into.
    walled_box(&mut sim, 18, 6);
    colony::place_store(sim.fauna_mut(), ground(4, 9), VOXEL_M, 1000.0).unwrap();
    colony::place_item(sim.fauna_mut(), bio(BioFood::Wood, 2.0, 0.0, 0.0), ground(18, 6)).unwrap();
    {
        let mut s = state_mut(&mut sim);
        let id = s.ids.take();
        // J-DIG-BUILD: dig is a ready job now, so the open designation's cell is inside the
        // box too (a reachable one would be taken, and nothing would be noted).
        s.designations.push(colony::Designation::new(id, colony::DesignationKind::Dig { cells: vec![[18, TOP, 6]] }, 0, 3, colony::Delivery::Instant));
    }
    for _ in 0..3 {
        sim.step();
    }
    let d = state(&sim).designations.list[0].clone();
    let ix = |b: colony::Blocked| colony::Blocked::ALL.iter().position(|x| *x == b).unwrap();
    assert!(d.reasons[ix(colony::Blocked::Unreachable)] > 0, "counted unreachable: {:?}", d.reasons);
    assert_eq!(d.reasons[ix(colony::Blocked::RouteNotReady)], 0, "never route-not-ready with a graph");
}

// ------------------------------------------------------------------ 7. assignment

/// **Assignment: three idle colonists and two equidistant jobs** (§2.3.2, §3.1 test 7). The
/// colonists stand on column x = 16; the items lie at x = 20 (placed first: the lower id) and
/// x = 12, mirror images about the colonists' line, so every colonist is the same route distance
/// from both. The lowest colonist takes the lower id (the one to its east), the next the other,
/// the third stays idle; no claim is lost. Then the first item goes away: the first colonist's
/// haul ends, and the second keeps its job and claim.
#[test]
fn three_idle_colonists_two_equidistant_hauls_distinct_targets_ties_to_the_lower_id() {
    let (mut sim, ids) = colony_sim(32, &[(16, 4), (16, 6), (16, 8)], SettlementConfig::default(), ScheduleMode::Static);
    colony::place_store(sim.fauna_mut(), ground(16, 11), VOXEL_M, 1000.0).unwrap();
    let east = colony::place_item(sim.fauna_mut(), bio(BioFood::Wood, 2.0, 0.0, 0.0), ground(20, 6)).unwrap();
    let west = colony::place_item(sim.fauna_mut(), bio(BioFood::Wood, 2.0, 0.0, 0.0), ground(12, 6)).unwrap();
    assert!(east < west, "fixture: the east item has the lower id");
    sim.step();
    let targets: Vec<Option<Target>> = ids.iter().map(|&id| job(&sim, id).target).collect();
    assert_eq!(targets, vec![Some(Target::Item(east)), Some(Target::Item(west)), None], "lowest colonist → lowest id; next → the other; third idle");
    assert_eq!(colony::pass(sim.fauna()).lost, 0, "no claim lost");
    // The first colonist's item is taken away under it.
    state_mut(&mut sim).items.take(east).unwrap();
    sim.step();
    sim.step();
    assert_ne!(job(&sim, ids[0]).target, Some(Target::Item(east)), "its haul ended");
    assert_eq!(job(&sim, ids[1]).target, Some(Target::Item(west)), "the other haul goes on");
    assert!(colony::claims(sim.fauna()).contains(&(Target::Item(west), ids[1])) || carry(&sim, ids[1]).is_some(), "with its claim (or the item in hand)");
}

// ------------------------------------------------------------------ 8 + 10. feeding and the audit

/// A colonist at a store holding a large fruit lot (hauled there on tick 1), then fed from it by
/// two `Feed` ops in one Commit. `(sim, colonist, store, the two ops, the lot before)`.
fn fed() -> (Sim, u64, u64, [OpId; 2], Taken) {
    let (world, fauna, ids) = layers_with_fullness(32, &[(6, 6)], SettlementConfig::default(), 0.0);
    let mut sim = sim_of(world, fauna, 1, false, ScheduleMode::Static);
    let me = ids[0];
    sim.make_colonist(me).unwrap();
    let a = sim.fauna().view().animal(me).copied().unwrap();
    let capacity = sim.fauna().config().founder(Founder::Browser).gut.capacity(a.body);
    assert!(a.stomach.total().organic < 0.5 * capacity, "fixture: room in the stomach");
    let lot = Taken { organic: 10.0 * capacity, mineral: 0.02 * capacity, energy: 150.0 * capacity };
    let store = deliver_to_store_at_feet(&mut sim, me, Stock::bio(BioFood::Fruit, lot), 1e9);
    sim.step();
    sim.step();
    assert!(close(stored(&sim), lot.organic) && job(&sim, me).kind == JobKind::Idle, "fixture: the lot is stored and the haul done");
    // The injected ops belong to a stable generation; automatic eating must not replace it.
    sim.set_colonist_job(me, Job { kind: JobKind::Haul, phase: Phase::Drinking, ..Job::default() }).unwrap();
    let feed = Request::Feed { store, key: LotKey::Bio(BioFood::Fruit) };
    let ops = [inject(&mut sim, me, feed.clone(), None), inject(&mut sim, me, feed, None)];
    (sim, me, store, ops, lot)
}

/// **What `feed` accepts is at most the stomach's room; it books `swallowed` and
/// `swallowed_colony` equally; a refusal leaves the lot with its owner** (§2.5.3, §3.1 test 10).
/// The lot is ten stomachs: the first feed fills the stomach to its capacity and no more, the
/// lot loses exactly what the receipt says went in, the animals book that as both `swallowed`
/// and `swallowed_colony` and the colony as `eaten_out`; the second feed in the same Commit finds
/// no room and is refused `NoRoom`, the lot untouched by it.
#[test]
fn a_feed_takes_at_most_the_stomachs_room_books_both_sides_and_a_refusal_keeps_the_lot() {
    let (mut sim, me, store, [first, second], lot) = fed();
    let (sw0, swc0) = (sim.fauna().view().ledger.swallowed, sim.fauna().view().ledger.swallowed_colony);
    let eaten0 = colony::ledger(sim.fauna()).eaten_out;
    sim.step();
    let s = state(&sim);
    let Some(Outcome::Committed(a)) = s.receipts.0.get(&first).map(|r| r.outcome) else { panic!("the first feed commits: {:?}", s.receipts.0.get(&first)) };
    let took = a.taken;
    assert_eq!(s.receipts.0.get(&second).map(|r| r.outcome), Some(Outcome::Rejected(Reject::NoRoom)), "the second finds the stomach full");
    let after = sim.fauna().view().animal(me).copied().unwrap();
    // Maintenance precedes Commit and can change body size: use the gut capacity at
    // the transfer, not the preceding tick's capacity.
    let capacity = sim.fauna().config().founder(Founder::Browser).gut.capacity(after.body);
    let stomach = after.stomach.total().organic;
    assert!(stomach <= capacity * (1.0 + 1e-12), "never past the stomach's capacity ({stomach} > {capacity})");
    assert!(close(stomach, capacity), "a lot ten stomachs deep fills it to the brim ({stomach} vs {capacity})");
    assert!(took.organic > 0.0 && took.organic < lot.organic, "a partial amount: {took:?}");
    let left = s.stores.get(store).unwrap().lot(LotKey::Bio(BioFood::Fruit)).expect("the rest stays in the store").stock.taken(&FloraConfig::default());
    for (i, (l, (t, w))) in tri(left).iter().zip(tri(took).iter().zip(tri(lot))).enumerate() {
        assert!(close(l + t, w), "component {i}: the lot lost exactly what went in ({l} + {t} vs {w})");
    }
    let l = sim.fauna().view().ledger;
    let d = |a: Taken, b: Taken| [a.organic - b.organic, a.mineral - b.mineral, a.energy - b.energy];
    let (dsw, dswc, deaten) = (d(l.swallowed, sw0), d(l.swallowed_colony, swc0), d(colony::ledger(sim.fauna()).eaten_out, eaten0));
    for i in 0..3 {
        assert!(close(dsw[i], tri(took)[i]) && close(dswc[i], tri(took)[i]) && close(deaten[i], tri(took)[i]), "component {i}: swallowed {dsw:?}, swallowed_colony {dswc:?}, eaten_out {deaten:?}, took {took:?}");
    }
}

/// **A colony → fauna feed books both sides of its equality, and an injected mismatch is
/// reported by `out_of`** (§2.2.8, §3.1 test 8); likewise a dig's cells.
#[test]
fn the_audit_closes_on_a_feed_and_a_dig_and_names_an_injected_mismatch() {
    let (mut sim, ..) = fed();
    colony::request_cell(sim.fauna_mut(), [20, TOP, 2], Material::Soil, Material::Air, None).unwrap();
    for _ in 0..30 {
        sim.step();
    }
    assert!(colony::ledger(sim.fauna()).eaten_out.organic > 0.0 && colony::ledger(sim.fauna()).cells_from_world[Material::Soil as usize] == 1, "fixture: fed and dug");
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "{r:?}");
    state_mut(&mut sim).ledger.eaten_out.organic += 0.01;
    let why = Residuals::of(sim.world(), sim.flora(), sim.fauna()).out_of(1e-9).expect("the mismatch is reported");
    assert!(why.contains("eaten_out vs fauna swallowed_colony organic"), "{why}");
    state_mut(&mut sim).ledger.eaten_out.organic -= 0.01;
    state_mut(&mut sim).ledger.cells_from_world[Material::Soil as usize] += 1;
    let why = Residuals::of(sim.world(), sim.flora(), sim.fauna()).out_of(1e-9).expect("a cell off is reported");
    assert!(why.contains("colony cells"), "{why}");
}

// ------------------------------------------------------------------ needs

/// **Needs from the body** (§2.5.1): each in `[0, 1]`; a body with less in its reserve and
/// stomach is hungrier; a fleeing body fears more than a calm one.
#[test]
fn needs_read_hunger_from_the_stores_and_fear_from_flight() {
    let (sim, ids) = colony_sim(32, &[(6, 6)], SettlementConfig::default(), ScheduleMode::Static);
    let config = sim.fauna().config().clone();
    let full = sim.fauna().view().animal(ids[0]).copied().unwrap();
    let mut lean = full;
    lean.reserve *= 0.25;
    let (n_full, n_lean) = (colony::needs::of(&full, &config, false), colony::needs::of(&lean, &config, false));
    for n in [n_full, n_lean, colony::needs::of(&full, &config, true)] {
        assert!([n.hunger, n.rest, n.fear].iter().all(|v| (0.0..=1.0).contains(v)), "{n:?}");
    }
    assert!(n_lean.hunger > n_full.hunger, "less reserve, more hunger: {n_lean:?} vs {n_full:?}");
    assert!(colony::needs::of(&full, &config, true).fear > n_full.fear, "flight raises fear");
}

// ------------------------------------------------------------------ 9. marks

/// **The marks' version moves only on a committed change, and a flushed cell leaves the pending
/// marks in the same commit that writes it** (§2.7.5, §3.1 test 9). A first dig starts the flush
/// clock; quiet ticks keep the version; a second dig shows as pending (a new version) while the
/// cell is still soil; the tick its cell turns to air, its pending mark is gone and its spoil
/// shows as an item. Supplying a blueprint cell flips its ghost to supplied in that tick's marks.
#[test]
fn marks_version_moves_only_on_committed_change_and_a_flushed_cell_leaves_pending_at_once() {
    let period = 10;
    let (mut sim, ids) = colony_sim(32, &[(12, 6)], knobs(period, 20), ScheduleMode::Static);
    sim.step();
    assert_eq!(sim.colony_marks().version, 0, "nothing to draw: no version");
    colony::request_cell(sim.fauna_mut(), [2, TOP, 2], Material::Soil, Material::Air, None).unwrap();
    sim.step();
    let v1 = sim.colony_marks().version;
    assert!(v1 > 0, "the first dig's pending mark is drawn");
    for _ in 0..2 {
        sim.step();
    }
    assert_eq!(sim.colony_marks().version, v1, "quiet ticks keep the version");
    let cell = [3, TOP, 2];
    let op = colony::request_cell(sim.fauna_mut(), cell, Material::Soil, Material::Air, None).unwrap();
    sim.step();
    let m = sim.colony_marks();
    assert!(m.version > v1 && m.pending.iter().any(|p| p.op == op && p.cell == cell), "the pending dig is drawn: {:?}", m.pending);
    assert_eq!(material(&sim, cell), Material::Soil, "fixture: not flushed yet");
    let v2 = m.version;
    let mut flushed = false;
    for _ in 0..period {
        sim.step();
        let m = sim.colony_marks();
        if material(&sim, cell) == Material::Air {
            assert!(m.version > v2, "a new version with the write");
            assert!(m.pending.iter().all(|p| p.op != op), "its pending mark goes in the same commit");
            assert!(m.items.len() >= 2, "its spoil is drawn: {:?}", m.items);
            flushed = true;
            break;
        }
        assert_eq!(m.version, v2, "no commit changed the marks yet");
        assert!(m.pending.iter().any(|p| p.op == op), "still pending");
    }
    assert!(flushed, "fixture: the dig flushed within a period");
    // A ghost supplied in the commit that supplies it.
    let b = pose(&sim, ids[0]);
    let gcell = [(b[0] / VOXEL_M).floor() as u32, TOP + 1, (b[2] / VOXEL_M).floor() as u32];
    let need = Some((LotKey::Cells(Material::Soil as u8), 1.0));
    let building = colony::place_building(sim.fauna_mut(), BuildingKind::Shelter, gcell, vec![SiteCell { cell: gcell, material: Material::Soil, need, stock: None, built: false, wear: 0.0, worn: false }], 0.0).unwrap();
    let sid = colony::give_carry(sim.fauna_mut(), ids[0], Stock::cells(Material::Soil, 1)).unwrap();
    sim.set_colonist_job(ids[0], Job::haul(sid, Dest::Blueprint { building, cell: gcell }).at(Phase::Deliver, 0)).unwrap();
    sim.step();
    let ghost = sim.colony_marks().ghosts.iter().find(|g| g.building == building).cloned().expect("its ghost is drawn");
    assert!(ghost.supplied, "supplied in the marks of the commit that supplied it");
}

// ------------------------------------------------------------------ regression repros

#[test]
fn a_wrapped_alias_of_a_pending_cell_is_cell_busy() {
    let (mut sim, _) = colony_sim(32, &[], knobs(10, 20), ScheduleMode::Static);
    sim.step();
    colony::request_cell(sim.fauna_mut(), [9, TOP, 4], Material::Soil, Material::Air, None).unwrap();
    let alias = colony::request_cell(sim.fauna_mut(), [9 + 32, TOP, 4], Material::Soil, Material::Air, None).unwrap();
    assert_eq!(colony::take_receipt(sim.fauna_mut(), alias).map(|r| r.outcome), Some(Outcome::Rejected(Reject::CellBusy)), "the same cell, x wrapped");
}

#[test]
fn cancel_sets_the_supply_down_at_the_ops_site_not_the_origin() {
    let (mut sim, _) = colony_sim(32, &[], knobs(10, 20), ScheduleMode::Static);
    sim.step();
    let lay = ground(5, 5);
    let supply = colony::place_item(sim.fauna_mut(), Stock::cells(Material::Rock, 1), lay).unwrap();
    let op = colony::request_cell(sim.fauna_mut(), [5, TOP + 1, 5], Material::Air, Material::Rock, Some(supply)).unwrap();
    colony::cancel(sim.fauna_mut(), op).unwrap();
    let at = state(&sim).items.get(supply).map(|i| i.at);
    assert_eq!(at, Some(lay), "set down where the op's stock came from");
}

/// DEFECT / SPEC GAP (CONTRACT-TESTS; the smoke quick's colonist 53, "removed" at the first
/// flush): **a dig of the face a body stands on removes the body** — no corpse, departure cause
/// `Removed`, its whole mass booked `removed_*_out` — because the fauna drops any body whose
/// support face stopped being one, and the flush's occupancy check (§2.6.2, §2.10.4) guards only
/// cells turning solid. A colony edit should not delete an animal; whether the dig waits like
/// `Occupied` or the body drops to the new floor is a design call. This asserts only that the
/// body still stands after the dig's flush.
#[test]
fn defect_a_dig_under_a_standing_colonist_does_not_remove_it() {
    let (mut sim, ids) = colony_sim(32, &[(8, 6)], knobs(10, 20), ScheduleMode::Static);
    let a = sim.fauna().view().animal(ids[0]).copied().unwrap();
    let under = [a.site.x, a.site.y, a.site.z];
    assert_eq!(material(&sim, under), Material::Soil, "fixture: it stands on soil");
    colony::request_cell(sim.fauna_mut(), under, Material::Soil, Material::Air, None).unwrap();
    for _ in 0..10 {
        sim.step();
    }
    assert_eq!(material(&sim, under), Material::Air, "fixture: the dig flushed");
    let removed = sim.fauna().view().ledger.deaths_by_cause[3];
    assert!(sim.fauna().view().animal(ids[0]).is_some(), "the colonist still stands (removed count {removed})");
}

#[test]
fn a_haul_to_an_unreachable_store_is_not_picked_up_over_and_over() {
    let blocked = 20u64;
    let settlement = SettlementConfig { blocked_after_s: blocked as f64 / f64::from(TICK_HZ), ..SettlementConfig::default() };
    let (mut sim, _) = colony_sim(32, &[(6, 6)], settlement, ScheduleMode::Static);
    walled_box(&mut sim, 18, 6);
    let store = colony::place_store(sim.fauna_mut(), ground(18, 6), VOXEL_M, 1000.0).unwrap();
    colony::place_item(sim.fauna_mut(), bio(BioFood::Wood, 2.0, 0.0, 0.0), ground(8, 6)).unwrap();
    let (mut picked, mut assigned) = (0u32, 0u32);
    for _ in 0..(5 * blocked + 40) {
        sim.step();
        let p = colony::pass(sim.fauna());
        picked += p.taken;
        assigned += p.assigned;
    }
    assert_eq!(stored(&sim), 0.0, "fixture: the store {store} is never reached");
    assert!(picked <= 1 && assigned <= 1, "picked up {picked} times, assigned {assigned} times");
}

#[test]
fn a_first_flush_after_idle_waits_for_a_divisible_tick() {
    let period = 7;
    let (mut sim, _) = colony_sim(32, &[], knobs(period, 20), ScheduleMode::Static);
    // TICK-TAILS: the flush's tick is the edit period's phase (`cadence::COLONY_FLUSH`), no
    // longer a multiple of it; the request is made off that tick.
    use cubarium_voxel::cadence::{COLONY_FLUSH, next_on_phase, on_phase};
    for _ in 0..3 {
        sim.step();
    }
    while on_phase(sim.world().tick(), period, COLONY_FLUSH) {
        sim.step();
    }
    let due = next_on_phase(sim.world().tick(), period, COLONY_FLUSH);
    let cell = [9, TOP, 4];
    let op = colony::request_cell(sim.fauna_mut(), [cell[0] + 64, cell[1], cell[2]], Material::Soil, Material::Air, None).unwrap();
    while sim.world().tick() < due {
        sim.step();
        assert!(!colony::commit_pass(sim.fauna()).flushed);
        assert_eq!(material(&sim, cell), Material::Soil);
    }
    sim.step();
    let receipt = colony::take_receipt(sim.fauna_mut(), op).unwrap();
    assert_eq!(receipt.tick, due);
    assert!(matches!(receipt.outcome, Outcome::Committed(_)));
    assert_eq!(material(&sim, cell), Material::Air);
    let bad = colony::request_cell(sim.fauna_mut(), [41, 6, 4], Material::Air, Material::Air, None).unwrap();
    for _ in 0..period {
        sim.step();
    }
    assert_eq!(colony::take_receipt(sim.fauna_mut(), bad).unwrap().outcome, Outcome::Rejected(Reject::OutOfRange));
}

#[test]
fn haul_destination_uses_route_distance_instead_of_straight_distance() {
    let (mut sim, ids) = colony_sim(64, &[(8, 2)], knobs(10, 20), ScheduleMode::Static);
    for z in 0..10 {
        for y in TOP + 1..=TOP + 3 {
            sim.world_mut().apply(WorldCommand::SetMaterial { x: 12, y, z, material: Material::Rock });
        }
    }
    let detour = colony::place_store(sim.fauna_mut(), ground(14, 2), VOXEL_M, 1000.0).unwrap();
    let direct = colony::place_store(sim.fauna_mut(), ground(4, 8), VOXEL_M, 1000.0).unwrap();
    colony::place_item(sim.fauna_mut(), bio(BioFood::Wood, 2.0, 0.0, 0.0), ground(8, 2)).unwrap();
    sim.step();
    assert_eq!(job(&sim, ids[0]).dest, Some(Dest::Store(direct)), "the nearer store {detour} needs a longer route round the wall");
}

#[test]
fn a_failed_haul_destination_retries_when_stores_or_the_route_epoch_change() {
    for new_store in [false, true] {
        let (mut sim, ids) = colony_sim(32, &[(6, 6)], knobs(10, 20), ScheduleMode::Static);
        walled_box(&mut sim, 18, 6);
        let closed = colony::place_store(sim.fauna_mut(), ground(18, 6), VOXEL_M, 1000.0).unwrap();
        let item = colony::place_item(sim.fauna_mut(), bio(BioFood::Wood, 2.0, 0.0, 0.0), ground(8, 6)).unwrap();
        sim.step();
        assert_eq!(job(&sim, ids[0]).kind, JobKind::Idle);
        assert_eq!(state(&sim).haul_blocked.get(&item), Some(&colony::designate::Blocked::NoReachableStore));
        assert!(sim.colony_marks().designations.iter().any(|d| d.id == item && d.blocked.as_deref() == Some("no_reachable_store")));
        let builds = colony::route_counters(sim.fauna()).field_builds;
        sim.step();
        assert_eq!(colony::route_counters(sim.fauna()).field_builds, builds, "a failed destination stays cached");
        let dest = if new_store {
            colony::place_store(sim.fauna_mut(), ground(4, 6), VOXEL_M, 1000.0).unwrap()
        } else {
            for z in 3..=9 {
                for y in TOP + 1..=TOP + 3 {
                    sim.world_mut().apply(WorldCommand::SetMaterial { x: 15, y, z, material: Material::Air });
                }
            }
            closed
        };
        sim.step();
        assert_eq!(job(&sim, ids[0]).dest, Some(Dest::Store(dest)));
        assert!(!state(&sim).haul_blocked.contains_key(&item));
    }
}

#[test]
fn a_brief_block_on_an_old_haul_keeps_the_load_and_unblocking_resets_the_timer() {
    let blocked = 4;
    let settlement = SettlementConfig { blocked_after_s: blocked as f64 / f64::from(TICK_HZ), ..knobs(10, 20) };
    let (mut sim, ids) = colony_sim(32, &[(6, 6)], settlement, ScheduleMode::Static);
    walled_box(&mut sim, 18, 6);
    let store = colony::place_store(sim.fauna_mut(), ground(18, 6), VOXEL_M, 1000.0).unwrap();
    for _ in 0..12 {
        sim.step();
    }
    let item = colony::give_carry(sim.fauna_mut(), ids[0], bio(BioFood::Wood, 2.0, 0.0, 0.0)).unwrap();
    sim.set_colonist_job(ids[0], Job::haul(item, Dest::Store(store)).at(Phase::Deliver, 0)).unwrap();
    {
        let ecs = sim.fauna_mut().ecs_mut();
        for mut job in ecs.query::<&mut Job>().iter_mut(ecs) {
            job.since = 0;
        }
    }
    let start = sim.world().tick();
    sim.step();
    assert_eq!(job(&sim, ids[0]).blocked_since, Some(start));
    assert!(job(&sim, ids[0]).op.is_none());
    assert!(carry(&sim, ids[0]).is_some(), "phase age must not trigger a set-down");
    state_mut(&mut sim).stores.get_mut(store).unwrap().at = ground(2, 6);
    sim.step();
    assert_eq!(job(&sim, ids[0]).blocked_since, None);
    assert_eq!(job(&sim, ids[0]).blocked, None);
    state_mut(&mut sim).stores.get_mut(store).unwrap().at = ground(18, 6);
    let restart = sim.world().tick();
    sim.step();
    assert_eq!(job(&sim, ids[0]).blocked_since, Some(restart));
    assert!(carry(&sim, ids[0]).is_some());
    for _ in 0..blocked + 2 {
        sim.step();
    }
    assert!(carry(&sim, ids[0]).is_none(), "a continuous long block eventually sets down");
}

#[test]
fn building_and_job_cells_wrap_before_indexing_or_lookup() {
    let (mut sim, ids) = colony_sim(32, &[(8, 6)], knobs(10, 20), ScheduleMode::Static);
    let cell = [8, TOP + 1, 6];
    let alias = [cell[0] + 32, cell[1], cell[2]];
    let make_cell = |cell| SiteCell { cell, material: Material::Rock, need: Some((LotKey::Cells(Material::Rock as u8), 1.0)), stock: None, built: false, wear: 0.0, worn: false };
    assert!(colony::place_building(sim.fauna_mut(), BuildingKind::Shelter, alias, vec![make_cell(cell), make_cell(alias)], 0.0).is_err());
    let building = colony::place_building(sim.fauna_mut(), BuildingKind::Shelter, alias, vec![make_cell(alias)], 0.0).unwrap();
    let b = state(&sim).buildings.get(building).unwrap().clone();
    assert_eq!(b.origin, cell);
    assert_eq!(b.cells[0].cell, cell);
    let item = colony::give_carry(sim.fauna_mut(), ids[0], Stock::cells(Material::Rock, 1)).unwrap();
    sim.set_colonist_job(ids[0], Job::haul(item, Dest::Blueprint { building, cell: alias }).at(Phase::Deliver, 0)).unwrap();
    sim.step();
    assert!(state(&sim).buildings.get(building).unwrap().cells[0].stock.is_some());
    assert!(colony::place_building(sim.fauna_mut(), BuildingKind::Shelter, [8, 6, 6], Vec::new(), 0.0).is_err());
}
