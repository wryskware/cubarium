//! FLEE-SITE: a colonist's danger remembers the places it fled from
//! (`crates/cubarium-voxel-colony/src/offer.rs`, module note). Every knob is set here.
//!
//! Each scene makes a **real flight**: an awake hound (the pack predator, whose prey list holds
//! colonists) is placed 2 m from a colonist, within the flight's contact distance
//! (`still_threat_near_m`, set to 3 m); the colonist flees it by its own rule. The
//! hound is then taken off the world, so nothing the colonist senses is a threat any more and
//! only its memory can weigh. The colonist's calm is short (`calm_s`, `lost_calm_s` ½ s) so the
//! flight ends within a few seconds.
//!
//! Danger at a place it fled = freshness × nearness, freshness 1 at the flight's end falling to
//! 0 `fled_memory_s` later, nearness `1 − d / danger_radius_m`. With `danger_allow` ½, a radius of
//! 8 m and an order within a metre of the fled point (nearness ≥ 7/8), a normal order there is
//! refused while freshness > 4/7, so at a fifth of the memory after the flight ends, and is
//! free once the memory is over; with `allow_per_dot` ½ the top dots (normal + 2) allow 1.5,
//! which no danger reaches.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{DesignationKind, Refuse, Status};
use cubarium_voxel_fauna::{Activity, ActiveWindow, BodySpec, Fauna, FaunaConfig, Founder, Placed, SettlementConfig, Temperament, TICK_HZ};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const WIDTH: u32 = 320;
const DEPTH: u32 = 16;
const TOP: u32 = 2;
const Z: u32 = 8;
const NORMAL: u8 = 3;
const LEVELS: u8 = 5;
const RADIUS_M: f64 = 8.0;
const MEMORY_S: f64 = 4.0;
/// The colonist's column and the hound's (2 m on).
const ME_X: u32 = 60;
const HOUND_X: u32 = 68;

/// The pack predator, by its code identifier.
const HOUND: Founder = Founder::Chorister;
/// The far, sleeping hunter that keeps the flight rules running ([`scene`]).
const ANCHOR: Founder = Founder::Lanternjaw;

fn knobs() -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.gather.wood_s_per_org = 0.1;
    k.sleep.go_below = 0.0;
    let o = &mut k.orders;
    o.levels = LEVELS;
    o.normal = NORMAL;
    o.allow_per_dot = 0.5;
    o.danger_allow = 0.5;
    o.hunger_allow = 1.0;
    o.tired_allow = 1.0;
    o.danger_radius_m = RADIUS_M;
    o.fled_memory_s = MEMORY_S;
    o.drone_speed_mps = 0.0;
    k
}

/// A flat dry ring under a day clock held at noon, a store at (`ME_X` − 12, `Z`), a neutral
/// colonist at (`ME_X`, `Z`) facing the hound, and the hound at (`HOUND_X`, `Z`) ([`hound`]).
fn build(memory_s: f64) -> (Sim, u64, u64) {
    let (mut sim, me) = scene(memory_s);
    let hound = hound(&mut sim);
    (sim, me, hound)
}

/// [`build`] without the hound.
fn scene(memory_s: f64) -> (Sim, u64) {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Cycle, length_min: 1e6, start_hour: 12.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: WIDTH, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..WIDTH {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut config = FaunaConfig { settlement: knobs(), ..FaunaConfig::default() };
    config.settlement.orders.fled_memory_s = memory_s;
    // An awake hunter still within this of a colonist is a threat whichever way it faces (the
    // flight's contact rule): the hound, 2 m off, is one.
    config.predation.still_threat_near_m = 3.0;
    {
        let v = &mut config.founders[Founder::Colonist.index()].vigilance;
        v.calm_s = 0.5;
        v.lost_calm_s = 0.5;
    }
    {
        let p = &mut config.founders[HOUND.index()];
        p.active = Activity::Always;
        // An active hunter (not an opportunist), so its prey run from it.
        p.opportunist = false;
        p.hunter.as_mut().expect("fixture: the hound lineage has a hunter table").prey[Founder::Colonist.index()] = true;
    }
    {
        // A hunter far off, asleep, that does not hunt colonists: the animals' flight rules run
        // only while some active hunter is in the world, so it keeps them running once the hound
        // is gone.
        let p = &mut config.founders[ANCHOR.index()];
        p.active = Activity::Nocturnal;
        p.active_window = ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
        p.opportunist = false;
        p.hunter.as_mut().expect("fixture: the anchor lineage has a hunter table").prey[Founder::Colonist.index()] = false;
    }
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    let me = sim.spawn_colonist(At::Face { x: ME_X, y: TOP, z: Z }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    sim.fauna_mut().body_mut(me).temperament = Temperament::NEUTRAL;
    colony::place_store(sim.fauna_mut(), centre(ME_X - 12, Z), V, 1e6).unwrap();
    match sim.edit(|e| e.place_animal(ANCHOR, At::Face { x: ME_X + WIDTH / 2, y: TOP, z: Z }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { .. }) => {}
        other => panic!("fixture: the anchor: {other:?}"),
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(sim.fauna_mut());
    (sim, me)
}

/// The hound at (`HOUND_X`, `Z`), facing the colonist, awake at all hours and hungry.
fn hound(sim: &mut Sim) -> u64 {
    let id = match sim.edit(|e| e.place_animal(HOUND, At::Face { x: HOUND_X, y: TOP, z: Z }, BodySpec { fullness: Some(0.3), heading_rad: -std::f64::consts::FRAC_PI_2, ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: the hound: {other:?}"),
    };
    // Every body driven by its lineage's rules (the colonist's flight is one).
    cubarium_voxel_sim::habitat::reinstall_heuristics(sim.fauna_mut());
    id
}

fn centre(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

fn fleeing(sim: &Sim, id: u64) -> bool {
    sim.fauna().percept(id).is_some_and(|p| p.vigil.fleeing)
}

/// Step until `done` (at most `max` ticks); whether it came.
fn until(sim: &mut Sim, max: u32, done: impl Fn(&Sim) -> bool) -> bool {
    for _ in 0..max {
        if done(sim) {
            return true;
        }
        sim.step();
    }
    done(sim)
}

/// The colonist flees the hound; the hound is taken off; the flight ends. The place it fled
/// (metres) and the tick its flight ended.
fn fled(sim: &mut Sim, me: u64, hound: u64) -> ([f64; 2], u64) {
    assert!(until(sim, 200, |s| fleeing(s, me)), "fixture: the colonist flees the hound");
    sim.edit(|e| e.remove_animal(hound)).expect("fixture: the hound is taken off");
    assert!(until(sim, 400, |s| !fleeing(s, me)), "fixture: the flight ends once the hound is gone");
    sim.step();
    let w = colony::wary(sim.fauna(), me).expect("a colonist");
    let f = *w.fled.last().expect("the flight is remembered");
    ([f.x, f.z], f.last)
}

/// A gather order of dead wood on the column under `at` (metres), at `dots`.
fn gather(sim: &mut Sim, at: [f64; 2], dots: u8) -> u64 {
    gather_on(sim, Site { x: (at[0] / V) as u32, y: TOP, z: (at[1] / V) as u32 }, dots)
}

fn gather_on(sim: &mut Sim, site: Site, dots: u8) -> u64 {
    assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 10.0 }));
    colony::offer(sim.fauna_mut(), DesignationKind::Gather { sites: vec![site] }, Some(dots), true).unwrap()
}

fn works(sim: &Sim, me: u64) -> Option<u64> {
    colony::colonist(sim.fauna(), me).and_then(|c| c.1.designation)
}

fn designation(sim: &Sim, id: u64) -> colony::Designation {
    colony::state(sim.fauna()).designations.get(id).cloned().expect("the order")
}

fn refusals(sim: &Sim, id: u64) -> Vec<(u64, Refuse)> {
    designation(sim, id).refusals.iter().map(|r| (r.by, r.why)).collect()
}

fn ticks(s: f64) -> u64 {
    (s * f64::from(TICK_HZ)).round() as u64
}

/// **Within the memory, refused; as it fades, taken.** A normal order on the place it fled is
/// refused for danger a fifth into the memory (nothing it senses is a threat), and the same
/// colonist takes it before the memory is over; the place is forgotten after it.
#[test]
fn a_fled_place_is_refused_while_remembered_and_taken_as_it_fades() {
    let (mut sim, me, hound) = build(MEMORY_S);
    let (place, end) = fled(&mut sim, me, hound);
    let g = gather(&mut sim, place, NORMAL);
    let early = end + ticks(MEMORY_S / 5.0);
    assert!(sim.fauna().tick() < early, "fixture: the order is offered early in the memory");
    while sim.fauna().tick() < early {
        sim.step();
    }
    assert_eq!(refusals(&sim, g), vec![(me, Refuse::Danger)], "the fled place is refused for danger while remembered");
    assert_eq!(designation(&sim, g).status, Status::Open);
    assert_eq!(works(&sim, me), None);
    let late = end + ticks(MEMORY_S) + 4;
    let left = (late - sim.fauna().tick()) as u32;
    assert!(until(&mut sim, left, |s| works(s, me) == Some(g)), "taken before the memory is over");
    while sim.fauna().tick() < late {
        sim.step();
    }
    assert!(colony::wary(sim.fauna(), me).unwrap().fled.is_empty(), "the place is forgotten after the memory");
}

/// **Other work meanwhile.** While the fled place is refused, an order beyond the danger radius
/// of it is taken.
#[test]
fn work_away_from_the_fled_place_is_taken_meanwhile() {
    let (mut sim, me, hound) = build(MEMORY_S);
    let (place, _) = fled(&mut sim, me, hound);
    let near = gather(&mut sim, place, NORMAL);
    let far_x = (place[0] / V) as u32 - (RADIUS_M / V) as u32 - 4;
    let far = gather_on(&mut sim, Site { x: far_x, y: TOP, z: Z }, NORMAL);
    sim.step();
    sim.step();
    assert_eq!(works(&sim, me), Some(far), "the colonist takes the order away from where it fled");
    assert!(refusals(&sim, near).contains(&(me, Refuse::Danger)), "the near one is refused for danger");
    assert!(refusals(&sim, far).is_empty());
}

/// **Dots still buy the allowance.** At the top dots, the same order on the fled place is taken
/// at once, within the memory.
#[test]
fn top_dots_buy_the_fled_place() {
    let (mut sim, me, hound) = build(MEMORY_S);
    let (place, _) = fled(&mut sim, me, hound);
    let g = gather(&mut sim, place, LEVELS);
    sim.step();
    sim.step();
    assert_eq!(works(&sim, me), Some(g));
    assert!(refusals(&sim, g).is_empty());
}

/// **No memory, no danger.** With `fled_memory_s` 0 the same order is taken at normal dots right
/// after the flight: only the memory made it danger.
#[test]
fn without_memory_the_fled_place_is_taken() {
    let (mut sim, me, hound) = build(0.0);
    assert!(until(&mut sim, 200, |s| fleeing(s, me)), "fixture: the colonist flees the hound");
    let at = sim.fauna().percept(me).map(|p| [p.vigil.from_x, p.vigil.from_z]).unwrap();
    sim.edit(|e| e.remove_animal(hound)).expect("fixture: the hound is taken off");
    assert!(until(&mut sim, 400, |s| !fleeing(s, me)), "fixture: the flight ends");
    let g = gather(&mut sim, at, NORMAL);
    sim.step();
    sim.step();
    assert_eq!(works(&sim, me), Some(g));
}

/// **The order a flight interrupted is weighed again when the flight ends.** A colonist on an
/// order flees a hound that comes to the work; once the flight is over, it lets the order go,
/// refused for danger and open for others, rather than walking back.
#[test]
fn an_order_held_through_a_flight_is_declined_when_the_flight_ends() {
    let (mut sim, me) = scene(MEMORY_S);
    // The order is at the hound's column, taken before the hound comes.
    let g = gather_on(&mut sim, Site { x: HOUND_X, y: TOP, z: Z }, NORMAL);
    assert!(until(&mut sim, 10, |s| works(s, me) == Some(g)), "fixture: the colonist takes the order first");
    let hound = hound(&mut sim);
    let _ = fled(&mut sim, me, hound);
    sim.step();
    assert_eq!(works(&sim, me), None, "it does not resume the order");
    assert_eq!(designation(&sim, g).status, Status::Open, "the order is open again");
    assert!(refusals(&sim, g).contains(&(me, Refuse::Danger)), "refused for danger");
}

/// **Saved with the colonist.** A save and load keeps the memory; a colonist record written
/// without the field (an older save) loads with none.
#[test]
fn the_memory_is_saved_and_an_older_record_loads_without_it() {
    let (mut sim, me, hound) = build(MEMORY_S);
    let _ = fled(&mut sim, me, hound);
    let before = colony::wary(sim.fauna(), me).unwrap();
    assert!(!before.fled.is_empty());
    let loaded = cubarium_voxel_sim::saved::decode_fauna(&sim.fauna().save()).expect("the save loads");
    assert_eq!(colony::wary(&loaded, me), Some(before.clone()), "the memory comes back as it was");

    #[derive(serde::Serialize)]
    struct OlderRecord {
        id: u64,
        colonist: colony::Colonist,
        job: colony::Job,
        carry: colony::Carry,
        needs: colony::Needs,
        at: [f64; 3],
    }
    let (colonist, job, carry, needs) = colony::colonist(sim.fauna(), me).unwrap();
    let bytes = cubarium_voxel::statecodec::encode(&OlderRecord { id: me, colonist, job, carry, needs, at: [1.0, 1.0, 1.0] });
    let r: colony::codec::BodyRecord = cubarium_voxel::statecodec::decode(&bytes).expect("an older record reads");
    assert!(r.wary.fled.is_empty(), "with no memory");
}


