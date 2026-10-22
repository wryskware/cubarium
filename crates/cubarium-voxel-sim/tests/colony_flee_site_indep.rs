//! FLEE-SITE-TESTS: independent tests of the danger a colonist remembers from a place it fled
//! (`crates/cubarium-voxel-colony/src/offer.rs`, module note; `orders.fled_memory_s`).
//!
//! Expectations come from the requirements, not from the implementation's output:
//! - a fled place weighs as danger near it, fading to none over `fled_memory_s` **from the
//!   flight's end**; work beyond `danger_radius_m` of it is unaffected;
//! - the memory is the colonist's own;
//! - dots and bold buy the danger allowance (more dots or more bold accept at least as much);
//!   the refusal is `Danger` and a refused order stays open;
//! - when a flight ends, the order it interrupted is weighed again (refused: open, refusal
//!   kept, the colonist idle), but a colonist with a load in hands finishes its delivery;
//! - a save keeps the memory, and the loaded colonist still acts on it.
//!
//! Every knob these cases rely on is set here. The danger arithmetic used to choose distances
//! is only the module note's rule: danger = freshness × nearness, nearness `1 − d / radius`,
//! allowance `danger_allow + allow_per_dot × (dots − normal)`, times `1 + amp × bold`.
//!
//! Each scene makes a real flight: a hungry, awake hound (the pack predator, which hunts
//! colonists here) stands 2 m from a colonist, inside the flight's contact distance; the
//! colonist flees by its own rule; the hound is taken off the world, so nothing it senses is a
//! threat any more and only its memory can weigh; the flight ends after the colonist's calm.

use colony::{DesignationKind, FledFrom, Refuse, Status};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{Activity, ActiveWindow, BodySpec, Fauna, FaunaConfig, Founder, Placed, SettlementConfig, Temperament, TICK_HZ};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
/// An 80 m ring: room for a second colonist far beyond every sense of the first's hound.
const WIDTH: u32 = 320;
const DEPTH: u32 = 16;
const TOP: u32 = 2;
const Z: u32 = 8;
const LEVELS: u8 = 5;
const NORMAL: u8 = 3;
const RADIUS_M: f64 = 8.0;
const DANGER_ALLOW: f64 = 0.5;
const PER_DOT: f64 = 0.5;
const BOLD_AMP: f64 = 0.5;
const ME_X: u32 = 60;
/// The pack predator, by its code identifier.
const HOUND: Founder = Founder::Chorister;
/// A far, asleep hunter that does not hunt colonists: the flight rules run only while some
/// hunter is in the world, so it keeps them running once the hound is gone.
const ANCHOR: Founder = Founder::Lanternjaw;

fn ticks(s: f64) -> u64 {
    (s * f64::from(TICK_HZ)).round() as u64
}

fn centre(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

/// A flat dry ring, noon held, a store 3 m west of `ME_X`; the colonist's flight ends `calm_s`
/// after it last senses the hound.
fn scene(memory_s: f64, calm_s: f64) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Cycle, length_min: 1e6, start_hour: 12.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: WIDTH, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..WIDTH {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.gather.wood_s_per_org = 0.1;
    k.sleep.go_below = 0.0;
    k.orders.levels = LEVELS;
    k.orders.normal = NORMAL;
    k.orders.allow_per_dot = PER_DOT;
    k.orders.danger_allow = DANGER_ALLOW;
    k.orders.hunger_allow = 1.0;
    k.orders.tired_allow = 1.0;
    k.orders.danger_radius_m = RADIUS_M;
    k.orders.fled_memory_s = memory_s;
    k.orders.drone_speed_mps = 0.0;
    let mut config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    config.predation.still_threat_near_m = 3.0;
    {
        let c = &mut config.founders[Founder::Colonist.index()];
        c.vigilance.calm_s = calm_s;
        c.vigilance.lost_calm_s = calm_s;
        c.temperament.amplitude.bold = BOLD_AMP;
    }
    {
        let p = &mut config.founders[HOUND.index()];
        p.active = Activity::Always;
        p.opportunist = false;
        p.hunter.as_mut().expect("fixture: the hound hunts").prey[Founder::Colonist.index()] = true;
    }
    {
        let p = &mut config.founders[ANCHOR.index()];
        p.active = Activity::Nocturnal;
        p.active_window = ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
        p.opportunist = false;
        p.hunter.as_mut().expect("fixture: the anchor hunts").prey[Founder::Colonist.index()] = false;
    }
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    colony::place_store(sim.fauna_mut(), centre(ME_X - 12, Z), V, 1e6).unwrap();
    // A quarter ring off: far from the colonist at `ME_X` and from one at `ME_X + WIDTH / 2`.
    match sim.edit(|e| e.place_animal(ANCHOR, At::Face { x: ME_X + WIDTH / 4, y: TOP, z: Z }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { .. }) => {}
        other => panic!("fixture: the anchor: {other:?}"),
    }
    sim
}

/// A colonist at column `x` facing east, of boldness `bold` (the other traits neutral).
fn colonist(sim: &mut Sim, x: u32, bold: f64) -> u64 {
    let id = sim.spawn_colonist(At::Face { x, y: TOP, z: Z }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    sim.fauna_mut().body_mut(id).temperament = Temperament { bold, ..Temperament::NEUTRAL };
    cubarium_voxel_sim::habitat::reinstall_heuristics(sim.fauna_mut());
    id
}

/// A hungry hound at column `x`, facing west (at a colonist east-facing to its west).
fn hound(sim: &mut Sim, x: u32) -> u64 {
    let id = match sim.edit(|e| e.place_animal(HOUND, At::Face { x, y: TOP, z: Z }, BodySpec { fullness: Some(0.3), heading_rad: -std::f64::consts::FRAC_PI_2, ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: the hound: {other:?}"),
    };
    cubarium_voxel_sim::habitat::reinstall_heuristics(sim.fauna_mut());
    id
}

fn fleeing(sim: &Sim, id: u64) -> bool {
    sim.fauna().percept(id).is_some_and(|p| p.vigil.fleeing)
}

fn until(sim: &mut Sim, max: u64, done: impl Fn(&Sim) -> bool) -> bool {
    for _ in 0..max {
        if done(sim) {
            return true;
        }
        sim.step();
    }
    done(sim)
}

fn step_to(sim: &mut Sim, tick: u64) {
    while sim.fauna().tick() < tick {
        sim.step();
    }
}

fn wary(sim: &Sim, id: u64) -> Vec<FledFrom> {
    colony::wary(sim.fauna(), id).expect("a colonist").fled
}

/// Colonist `me` flees a hound placed 2 m east of where it stands; the hound is removed; the
/// flight ends. The remembered place.
fn flee(sim: &mut Sim, me: u64) -> FledFrom {
    let x = (sim.fauna().view().animal(me).expect("the colonist").pose.x / V) as u32;
    flee_from(sim, me, x + 8)
}

/// [`flee`] from a hound placed at column `hound_x`.
fn flee_from(sim: &mut Sim, me: u64, hound_x: u32) -> FledFrom {
    let h = hound(sim, hound_x);
    let pos = |s: &Sim, id: u64| s.fauna().view().animal(id).map(|a| (a.pose.x, a.pose.z, a.pose.heading_rad));
    let seen = format!("colonist {:?}, hound {:?}", pos(sim, me), pos(sim, h));
    assert!(until(sim, 200, |s| fleeing(s, me)), "fixture: the colonist flees the hound ({seen})");
    sim.edit(|e| e.remove_animal(h)).expect("fixture: the hound is taken off");
    assert!(until(sim, 1200, |s| !fleeing(s, me)), "fixture: the flight ends once the hound is gone");
    sim.step();
    *wary(sim, me).last().expect("the flight is remembered")
}

fn gather_at(sim: &mut Sim, x_m: f64, z_m: f64, dots: u8) -> u64 {
    let site = Site { x: (x_m / V).floor() as u32, y: TOP, z: (z_m / V).floor() as u32 };
    assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 10.0 }));
    colony::offer(sim.fauna_mut(), DesignationKind::Gather { sites: vec![site] }, Some(dots), true).unwrap()
}

fn works(sim: &Sim, me: u64) -> Option<u64> {
    colony::colonist(sim.fauna(), me).and_then(|c| c.1.designation)
}

fn order(sim: &Sim, id: u64) -> colony::Designation {
    colony::state(sim.fauna()).designations.get(id).cloned().expect("the order")
}

fn refused_by(sim: &Sim, id: u64, by: u64) -> Option<Refuse> {
    order(sim, id).refusals.iter().find(|r| r.by == by).map(|r| r.why)
}

/// **The memory fades from the flight's end, and is gone after `fled_memory_s`.** The flight
/// lasts longer than the memory, so a memory counted from the flight's start would already be
/// over when it ends. A normal order on the fled place, offered as the flight ends, is still
/// refused for danger a tenth into the memory (from the end), and taken by the time the memory
/// is over; the place is then forgotten.
#[test]
fn a_fled_place_fades_from_the_flights_end_and_is_free_after_the_memory() {
    let memory_s = 2.0;
    let mut sim = scene(memory_s, 3.0);
    let me = colonist(&mut sim, ME_X, 0.0);
    let f = flee(&mut sim, me);
    assert!(f.last - f.since > ticks(memory_s), "fixture: the flight ({} ticks) outlasts the memory", f.last - f.since);
    let g = gather_at(&mut sim, f.x, f.z, NORMAL);
    step_to(&mut sim, f.last + ticks(0.1 * memory_s));
    assert_eq!(refused_by(&sim, g, me), Some(Refuse::Danger), "a tenth into the memory (from the flight's end) the place is still danger");
    assert_eq!(order(&sim, g).status, Status::Open, "the refused order stays open");
    assert_eq!(works(&sim, me), None);
    let over = f.last + ticks(memory_s) + 2;
    let left = over - sim.fauna().tick();
    assert!(until(&mut sim, left, |s| works(s, me) == Some(g)), "the order is taken by the time the memory is over");
    step_to(&mut sim, over + 1);
    assert!(wary(&sim, me).iter().all(|p| p.since != f.since), "the place is forgotten after the memory");
}

/// **Only near the place.** With the fled place fresh, an order on it is refused for danger and
/// an order just beyond `danger_radius_m` of it is taken.
#[test]
fn only_work_within_the_danger_radius_of_the_fled_place_weighs_it() {
    let mut sim = scene(30.0, 0.5);
    let me = colonist(&mut sim, ME_X, 0.0);
    let f = flee(&mut sim, me);
    let near = gather_at(&mut sim, f.x, f.z, NORMAL);
    let far = gather_at(&mut sim, f.x - RADIUS_M - 1.0, f.z, NORMAL);
    sim.step();
    sim.step();
    assert_eq!(works(&sim, me), Some(far), "work beyond the radius of the fled place is taken");
    assert_eq!(refused_by(&sim, near, me), Some(Refuse::Danger));
    assert_eq!(refused_by(&sim, far, me), None);
}

/// **The memory is the colonist's own.** Colonist A flees; colonist B, half the ring away,
/// never senses the hound. An order on A's fled place is refused by A for danger and taken by
/// B, which remembers nothing.
#[test]
fn another_colonist_that_never_fled_takes_work_at_the_fled_place() {
    let mut sim = scene(30.0, 0.5);
    let a = colonist(&mut sim, ME_X, 0.0);
    let b = colonist(&mut sim, ME_X + WIDTH / 2, 0.0);
    let f = flee(&mut sim, a);
    assert!(!fleeing(&sim, b), "fixture: B is not fleeing");
    let g = gather_at(&mut sim, f.x, f.z, NORMAL);
    assert!(until(&mut sim, 4, |s| works(s, b) == Some(g)), "B, which never fled, takes the order");
    assert_eq!(refused_by(&sim, g, a), Some(Refuse::Danger), "A refuses it for danger");
    assert!(!fleeing(&sim, b) && wary(&sim, b).is_empty(), "B remembers nothing");
}

/// **Dots and bold buy the allowance.** An order 3.2 m from a fresh fled place weighs about
/// 0.6 danger (nearness 0.6). With allowance `0.5 + 0.5 × (dots − 3)` times `1 ± 0.5` for bold
/// ±1: a shy colonist refuses it at normal dots (0.25) and takes it at the top dots (0.75); a
/// bold one takes it at normal dots (0.75), where the shy one refused.
#[test]
fn dots_and_bold_each_buy_the_danger_allowance() {
    let d = 3.2;
    // Shy: normal dots refused, top dots taken, both orders the same distance from the place.
    let mut sim = scene(30.0, 0.5);
    let shy = colonist(&mut sim, ME_X, -1.0);
    let f = flee(&mut sim, shy);
    // (Offered one after the other: a colonist that finds an order it takes weighs no other.)
    let normal = gather_at(&mut sim, f.x + d, f.z, NORMAL);
    sim.step();
    sim.step();
    assert_eq!(refused_by(&sim, normal, shy), Some(Refuse::Danger), "at normal dots the shy colonist refuses for danger");
    assert_eq!(order(&sim, normal).status, Status::Open);
    let top = gather_at(&mut sim, f.x - d, f.z, LEVELS);
    sim.step();
    sim.step();
    assert_eq!(works(&sim, shy), Some(top), "top dots buy the shy colonist's allowance");

    // Bold: the same normal order, same distance, taken.
    let mut sim = scene(30.0, 0.5);
    let bold = colonist(&mut sim, ME_X, 1.0);
    let f = flee(&mut sim, bold);
    let normal = gather_at(&mut sim, f.x + d, f.z, NORMAL);
    sim.step();
    sim.step();
    assert_eq!(works(&sim, bold), Some(normal), "a bold colonist accepts at normal dots what a shy one refused");
    assert_eq!(refused_by(&sim, normal, bold), None);
}

/// **A flight's end weighs the yielded order again.** A colonist walking to an order flees a
/// hound that comes from beyond the work; when the flight ends it does not go back: the order is
/// open, the refusal (danger) kept, the colonist idle. (The hound starts 5 m off and walks in:
/// a hound that stands still in contact reads as resting to a colonist that reads the hunt.)
#[test]
fn a_flight_end_reopens_the_order_it_interrupted_when_refused() {
    let mut sim = scene(30.0, 0.5);
    let me = colonist(&mut sim, ME_X, 0.0);
    // The order 2 m east, at the column the hound will come to.
    let at = centre(ME_X + 8, Z);
    let g = gather_at(&mut sim, at[0], at[2], NORMAL);
    assert!(until(&mut sim, 10, |s| works(s, me) == Some(g)), "fixture: the colonist takes the order first");
    let f = flee_from(&mut sim, me, ME_X + 20);
    let (dx, dz) = (f.x - at[0], f.z - at[2]);
    assert!(dx.hypot(dz) < 0.5 * RADIUS_M, "fixture: the work is near the fled place ({dx:.2}, {dz:.2})");
    sim.step();
    assert_eq!(works(&sim, me), None, "it does not go back to the order");
    assert_eq!(order(&sim, g).status, Status::Open, "the order is open again");
    assert_eq!(refused_by(&sim, g, me), Some(Refuse::Danger), "the refusal is kept");
}

/// **A load in hands is delivered.** A colonist that has picked up the order's wood flees a
/// hound 2 m off (so the work place is fresh danger); when the flight ends it still holds the
/// order and the load, carries it to the store, and is never refused for the order meanwhile.
#[test]
fn a_colonist_carrying_a_load_finishes_its_delivery_after_a_flight() {
    let mut sim = scene(30.0, 0.5);
    let me = colonist(&mut sim, ME_X, 0.0);
    let at = centre(ME_X + 2, Z);
    let g = gather_at(&mut sim, at[0], at[2], NORMAL);
    let loaded = |s: &Sim| colony::colonist(s.fauna(), me).is_some_and(|c| c.2.load.is_some());
    assert!(until(&mut sim, 400, loaded), "fixture: the colonist picks the wood up");
    let f = flee(&mut sim, me);
    let (dx, dz) = (f.x - at[0], f.z - at[2]);
    assert!(dx.hypot(dz) < 0.5 * RADIUS_M, "fixture: the work is near the fled place ({dx:.2}, {dz:.2})");
    assert!(loaded(&sim), "fixture: still loaded when the flight ends");
    sim.step();
    assert_eq!(works(&sim, me), Some(g), "it keeps the order with the load in hands");
    let stored = |s: &Sim| colony::state(s.fauna()).stores.0.iter().any(|st| !st.lots.is_empty());
    assert!(!stored(&sim), "fixture: nothing in the store yet");
    let mut delivered = false;
    for _ in 0..ticks(60.0) {
        assert_eq!(refused_by(&sim, g, me), None, "never refused while delivering");
        if stored(&sim) {
            delivered = true;
            break;
        }
        sim.step();
    }
    assert!(delivered, "the load reaches the store");
}

/// **A save keeps the memory, and the loaded colonist acts on it.** Saved right after the
/// flight and loaded into a new sim, the colonist still remembers the place, and an order on it
/// is refused for danger there.
#[test]
fn a_saved_and_loaded_colonist_still_refuses_the_fled_place() {
    let mut sim = scene(30.0, 0.5);
    let me = colonist(&mut sim, ME_X, 0.0);
    let f = flee(&mut sim, me);
    let (world, flora, fauna) = cubarium_voxel_sim::saved::decode(
        &sim.world().save(),
        &cubarium_voxel_flora::snapshot::encode(sim.flora()),
        &sim.fauna().save(),
        &[],
    )
    .expect("the save loads");
    drop(sim);
    let mut sim = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    assert!(wary(&sim, me).iter().any(|p| p.since == f.since && p.x == f.x && p.z == f.z), "the place is remembered after the load");
    let g = gather_at(&mut sim, f.x, f.z, NORMAL);
    sim.step();
    sim.step();
    assert_eq!(works(&sim, me), None);
    assert_eq!(refused_by(&sim, g, me), Some(Refuse::Danger), "the loaded memory still weighs");
}
