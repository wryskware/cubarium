//! STATIONS-A, the implementer's checks (an independent test pass follows): the hunter's rack's
//! post opens while the stores hold less meat than its dial and closes at it; the best-suited
//! free colonist takes it (practice, then fighting) and keeps it; a hungry holder eats first; the
//! holder never hunts a quarry the offer rule refuses (a sleeping Veilhound) and takes the next
//! it accepts; a kill reaches the store as meat. Every knob a check reads is set here.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{BuildingKind, DesignationKind, JobKind, Kit, LotKey, Practice, Refuse, Station};
use cubarium_voxel_fauna::{Activity, ActiveWindow, BodySpec, Fauna, FaunaConfig, Founder, Placed, SettlementConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const W: u32 = 40;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
/// The day clock's day, minutes (held at noon: it never turns).
const DAY_MIN: f64 = 1e6;

/// The pack predator, by its code identifier.
const HOUND: Founder = Founder::Chorister;
const GRAZER: Founder = Founder::Browser;

fn knobs() -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.stations.rack_keep_days = 1.0;
    k.stations.posts_per_level = 1;
    k.landing.provisions_days = 0.5;
    let o = &mut k.orders;
    o.levels = 5;
    o.normal = 3;
    o.allow_per_dot = 0.5;
    o.danger_allow = 0.25;
    o.hunger_allow = 1.0;
    o.tired_allow = 1.0;
    o.danger_radius_m = 0.0;
    k
}

/// A flat dry ring `W` columns round under a day clock held at noon; the hound and grazer
/// lineages sleep (no active window), the hound's hunting colonists.
fn sim_with(edit: impl FnOnce(&mut FaunaConfig)) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Cycle, length_min: DAY_MIN, start_hour: 12.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut config = FaunaConfig { settlement: knobs(), ..FaunaConfig::default() };
    for f in [HOUND, GRAZER] {
        let p = &mut config.founders[f.index()];
        p.active = Activity::Nocturnal;
        p.active_window = ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
        p.opportunist = false;
    }
    config.founders[HOUND.index()].hunter.as_mut().expect("fixture: the hound hunts").prey[Founder::Colonist.index()] = true;
    config.founders[GRAZER.index()].hunter = None;
    edit(&mut config);
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

fn colonist(sim: &mut Sim, x: u32) -> u64 {
    sim.spawn_colonist(At::Face { x, y: TOP, z: 6 }, 0.0).expect("a colonist")
}

fn animal(sim: &mut Sim, founder: Founder, x: u32) -> u64 {
    match sim.edit(|e| e.place_animal(founder, At::Face { x, y: TOP, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: {founder:?}: {other:?}"),
    }
}

/// A store at column 3 and a complete rack at column 5 (dev placement); the store's id.
fn store_and_rack(sim: &mut Sim) -> u64 {
    let store = colony::place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).unwrap();
    colony::place_building(sim.fauna_mut(), BuildingKind::HuntersRack, [5, TOP, 6], Vec::new(), 0.0).unwrap();
    store
}

fn rack(sim: &Sim) -> Station {
    colony::state(sim.fauna()).stations.0.first().cloned().expect("the rack's station")
}

fn holder(sim: &Sim) -> Option<u64> {
    rack(sim).posts[0].holder
}

fn stored_meat(sim: &Sim, store: u64) -> f64 {
    colony::state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Bio(colony::BioFood::Meat))).map_or(0.0, |h| h.stock.qty())
}

/// One colonist's meat for a world day (the dial's unit).
fn day_of_meat(sim: &Sim) -> f64 {
    colony::provisions_per_colonist(sim.fauna().config(), DAY_MIN * 60.0)
}

fn steps(sim: &mut Sim, n: u32) {
    for _ in 0..n {
        sim.step();
    }
}

fn job(sim: &Sim, id: u64) -> colony::Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

/// **Opens below the dial, closes at it.** One colonist, a dial of one day each: half a day of
/// meat in the store opens the post (and the colonist takes it); a further 0.6 day (1.1 in all)
/// closes it, and the holder leaves for that reason.
#[test]
fn the_post_opens_below_the_dial_and_closes_at_it() {
    let mut sim = sim_with(|_| {});
    let me = colonist(&mut sim, 8);
    let store = store_and_rack(&mut sim);
    colony::provision(sim.fauna_mut(), store, 1, DAY_MIN * 60.0).unwrap();
    let meat = stored_meat(&sim, store);
    assert!((meat - 0.5 * day_of_meat(&sim)).abs() < 1e-9 * meat.max(1.0), "fixture: half a day of meat ({meat})");
    steps(&mut sim, 2);
    assert!(rack(&sim).open, "below the dial the post is open");
    assert_eq!(holder(&sim), Some(me), "and the free colonist takes it");
    sim.fauna_mut().config_mut().settlement.landing.provisions_days = 0.6;
    colony::provision(sim.fauna_mut(), store, 1, DAY_MIN * 60.0).unwrap();
    steps(&mut sim, 1);
    let r = rack(&sim);
    assert!(!r.open, "at the dial ({} of {}) the post is closed", stored_meat(&sim, store), day_of_meat(&sim));
    assert_eq!(r.posts[0].holder, None, "nobody holds a closed post");
    assert_eq!(r.posts[0].left.map(|l| (l.by, l.why)), Some((me, colony::stations::LeftWhy::Closed)));
}

/// **The best-suited takes it, and keeps it.** Three free colonists with 1, 4 and 2 kills of
/// practice: the one with 4 takes the post, for its practice; when another gains more practice
/// it keeps the post.
#[test]
fn the_most_practised_free_colonist_takes_the_post_and_keeps_it() {
    let mut sim = sim_with(|_| {});
    let ids = [colonist(&mut sim, 8), colonist(&mut sim, 10), colonist(&mut sim, 12)];
    for (&id, hunt) in ids.iter().zip([1, 4, 2]) {
        colony::set_practice(sim.fauna_mut(), id, Practice { hunt, butcher: 0 }).unwrap();
    }
    store_and_rack(&mut sim);
    steps(&mut sim, 2);
    let pick = rack(&sim).posts[0].pick.expect("a pick");
    assert_eq!((pick.by, pick.why), (ids[1], colony::stations::PickWhy::Practice));
    colony::set_practice(sim.fauna_mut(), ids[2], Practice { hunt: 50, butcher: 0 }).unwrap();
    steps(&mut sim, 20);
    assert_eq!(holder(&sim), Some(ids[1]), "the holder keeps its post");
}

/// **Equal practice: the stronger body.** Two free colonists with no practice; the one whose
/// body has more structure takes the post, for its fighting.
#[test]
fn with_equal_practice_the_stronger_body_takes_the_post() {
    let mut sim = sim_with(|_| {});
    let (a, b) = (colonist(&mut sim, 8), colonist(&mut sim, 10));
    let body = sim.fauna().view().animal(a).expect("a").body;
    sim.fauna_mut().body_mut(a).body = 0.8 * body;
    store_and_rack(&mut sim);
    steps(&mut sim, 2);
    let pick = rack(&sim).posts[0].pick.expect("a pick");
    assert_eq!((pick.by, pick.why), (b, colony::stations::PickWhy::Fighting));
}

/// **A hungry holder eats first.** The holder, made hungry while free with food in the store,
/// takes an eat job before any post work, and leaves the post to eat.
#[test]
fn a_hungry_holder_eats_before_its_post() {
    let mut sim = sim_with(|_| {});
    let me = colonist(&mut sim, 8);
    let store = store_and_rack(&mut sim);
    colony::provision(sim.fauna_mut(), store, 1, DAY_MIN * 60.0).unwrap();
    steps(&mut sim, 2);
    assert_eq!(holder(&sim), Some(me), "fixture: it holds the post");
    assert!(sim.fauna_mut().set_arrival_stomach(me, 0.0));
    {
        let mut b = sim.fauna_mut().body_mut(me);
        b.reserve = 0.0;
        b.eating = true;
    }
    colony::set_job(sim.fauna_mut(), me, colony::Job::idle()).unwrap();
    steps(&mut sim, 1);
    assert_eq!(job(&sim, me).kind, JobKind::Eat, "its first job is to eat");
    steps(&mut sim, 1);
    let left = rack(&sim).posts[0].left.expect("it left");
    assert_eq!((left.by, left.why), (me, colony::stations::LeftWhy::Ate));
}

/// **Never a quarry the offer rule refuses.** The holder (kit in hand) has a sleeping Veilhound
/// beside it as the only quarry: refused for danger (the quarry is a threat: danger 1 over the
/// 0.25 allowance), so no hunt is made for it. A grazer placed further off is then hunted.
#[test]
fn the_holder_never_hunts_a_refused_quarry_and_takes_the_next() {
    let mut sim = sim_with(|c| c.settlement.wood_meat.strike.power = 0.5);
    let me = colonist(&mut sim, 8);
    store_and_rack(&mut sim);
    let hound = animal(&mut sim, HOUND, 11);
    let hunts_of = |sim: &Sim, a: u64| colony::state(sim.fauna()).designations.list.iter().filter(|d| d.kind == DesignationKind::Hunt { animal: a }).count();
    for _ in 0..200 {
        sim.step();
        assert_eq!(hunts_of(&sim, hound), 0, "no hunt on the hound");
        if rack(&sim).posts[0].kit == Kit::Held(me) && rack(&sim).tally.refused_danger > 0 {
            break;
        }
    }
    let r = rack(&sim);
    assert_eq!(r.posts[0].kit, Kit::Held(me), "the holder took the kit");
    assert!(r.posts[0].refused.contains(&(hound, Refuse::Danger)), "it refused the hound for danger: {:?}", r.posts[0].refused);
    let grazer = animal(&mut sim, GRAZER, 20);
    steps(&mut sim, 3);
    let s = colony::state(sim.fauna());
    let d = s.designations.list.iter().find(|d| d.kind == DesignationKind::Hunt { animal: grazer }).expect("a hunt on the grazer");
    assert_eq!(d.station, Some(rack(&sim).id), "made by the rack");
    assert_eq!(job(&sim, me).designation, Some(d.id), "its holder works it");
    assert_eq!(hunts_of(&sim, hound), 0, "still none on the hound");
}

/// **A kill reaches the store as meat.** One colonist, the rack, an empty store and a grazer:
/// the holder takes the kit, hunts, the kill goes through the butcher chain, and meat lands in
/// the store; the rack books the kill and the colonist's hunting practice grows.
#[test]
fn a_rack_hunt_ends_as_meat_in_the_store() {
    let mut sim = sim_with(|c| {
        let wm = &mut c.settlement.wood_meat;
        wm.strike.power = 1e3;
        wm.strike.windup_s = 0.1;
        wm.strike.recovery_s = 0.2;
        c.settlement.gather.carry_body_fraction = 1e3;
    });
    let me = colonist(&mut sim, 8);
    let store = store_and_rack(&mut sim);
    let grazer = animal(&mut sim, GRAZER, 14);
    let grazer_body = sim.fauna().view().animal(grazer).expect("the grazer").body;
    sim.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 0.2 / grazer_body;
    for _ in 0..1500 {
        sim.step();
        if stored_meat(&sim, store) > 0.0 {
            break;
        }
    }
    assert!(stored_meat(&sim, store) > 0.0, "meat reached the store; rack {:?}", rack(&sim));
    assert_eq!(rack(&sim).tally.kills, 1, "the rack booked the kill");
    assert_eq!(colony::practice(sim.fauna(), me).map(|p| p.hunt), Some(1), "one kill of practice");
    // Its stations and practice are saved by name and load as they were.
    let mut back = Fauna::load(&sim.fauna().save()).expect("the save loads");
    colony::install(&mut back).expect("the colony layer reads it");
    assert_eq!(colony::state(&back).stations, colony::state(sim.fauna()).stations);
    assert_eq!(colony::practice(&back, me), colony::practice(sim.fauna(), me));
}
