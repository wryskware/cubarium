//! HUNT-PARTY, the implementer's checks (an independent test pass follows): the hunter's rack's
//! holder musters a party when it will not hunt alone, free colonists sign up by weighing their
//! own odds, the party sets off together, a muster nobody fills gives up, and a member leaving
//! mid-hunt leaves the others hunting (`crates/cubarium-voxel-colony/src/stations.rs`).
//!
//! The expectations are hand-worked from the estimate's inputs, which this fixture sets:
//! - the colonists strike with power far over any quarry's room, so one landed hit kills; neither
//!   side dodges, the hound has no shield, counter or kick, and no armour;
//! - the party throws its strikes together: the fight lasts `CYCLE_C / n`;
//! - the hound strikes the colonists once every `CYCLE_H`, its strikes shared among the party,
//!   each a blow far over a colonist's room (it counts 1): the risk per colonist is
//!   `min(1, CYCLE_C / (CYCLE_H · n²))`, and with the kill certain the danger is that risk;
//! - at normal dots a colonist of bold 0 accepts a danger up to `danger_allow`.
//!
//! The quarries sleep (noon, nocturnal, no window).

use colony::{BuildingKind, DesignationKind, JobKind, Kit, Station, Status};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{Activity, ActiveWindow, BodySpec, Fauna, FaunaConfig, Founder, Placed, SettlementConfig, Temperament};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const W: u32 = 48;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
const Z: u32 = 6;
/// The pack predator, by its code identifier.
const HOUND: Founder = Founder::Chorister;
const GRAZER: Founder = Founder::Browser;
/// The colonists' strike cycle and the hound's, seconds.
const CYCLE_C: f64 = 2.0;
const CYCLE_H: f64 = 1.0;
const PARTY_MAX: u32 = 3;

/// The hand-worked danger of a party of `n` (module note).
fn danger(n: u32) -> f64 {
    (CYCLE_C / (CYCLE_H * f64::from(n * n))).min(1.0)
}

/// The smallest party of at most `present` colonists (and `PARTY_MAX`) a colonist of bold 0
/// accepts at `allow`.
fn expected_party(allow: f64, present: u32) -> Option<u32> {
    (1..=present.min(PARTY_MAX)).find(|&n| danger(n) <= allow)
}

fn settlement(allow: f64, muster_s: f64) -> SettlementConfig {
    let mut s = SettlementConfig::default();
    s.trip_margin = 0.0;
    s.sleep.go_below = 0.0;
    let o = &mut s.orders;
    o.levels = 5;
    o.normal = 3;
    o.allow_per_dot = 0.5;
    o.danger_allow = allow;
    o.hunger_allow = 1.0;
    o.tired_allow = 1.0;
    o.danger_radius_m = 0.0;
    let wm = &mut s.wood_meat;
    (wm.strike.windup_s, wm.strike.lunge_s, wm.strike.recovery_s) = (CYCLE_C / 3.0, CYCLE_C / 3.0, CYCLE_C / 3.0);
    wm.strike.power = 1e3;
    wm.hunt_give_up_s = 300.0;
    wm.hunt_kin_radius_m = 10.0;
    s.stations.rack_keep_days = 1.0;
    s.stations.posts_per_level = 1;
    s.stations.party_max = PARTY_MAX;
    s.stations.muster_s = muster_s;
    s
}

/// A flat dry ring held at noon, a store at column 3 and a built rack at column 5.
fn scene(allow: f64, muster_s: f64) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Cycle, length_min: 1e6, start_hour: 12.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut config = FaunaConfig { settlement: settlement(allow, muster_s), ..FaunaConfig::default() };
    {
        let c = &mut config.founders[Founder::Colonist.index()];
        c.agility = 0.0;
        c.armour = 0.0;
        c.temperament.amplitude.bold = 0.5;
    }
    for f in [HOUND, GRAZER] {
        let p = &mut config.founders[f.index()];
        p.active = Activity::Nocturnal;
        p.active_window = ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
        p.opportunist = false;
        p.agility = 0.0;
        p.armour = 0.0;
        p.hunker.enabled = false;
        p.counter = None;
        p.kick = None;
    }
    {
        let h = config.founders[HOUND.index()].hunter.as_mut().expect("fixture: the hound hunts");
        h.prey[Founder::Colonist.index()] = true;
        h.strike_power = 100.0;
        (h.windup_s, h.lunge_s, h.recovery_s) = (CYCLE_H / 3.0, CYCLE_H / 3.0, CYCLE_H / 3.0);
    }
    config.founders[GRAZER.index()].hunter = None;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    colony::place_store(sim.fauna_mut(), [3.5 * V, f64::from(TOP + 1) * V, (f64::from(Z) + 0.5) * V], V, 1e6).expect("a store");
    colony::place_building(sim.fauna_mut(), BuildingKind::HuntersRack, [5, TOP, Z], Vec::new(), 0.0).expect("a rack");
    sim
}

fn colonist(sim: &mut Sim, x: u32, bold: f64) -> u64 {
    let id = sim.spawn_colonist(At::Face { x, y: TOP, z: Z }, 0.0).expect("a colonist");
    sim.fauna_mut().body_mut(id).temperament = Temperament { bold, ..Temperament::NEUTRAL };
    id
}

fn animal(sim: &mut Sim, founder: Founder, x: u32) -> u64 {
    match sim.edit(|e| e.place_animal(founder, At::Face { x, y: TOP, z: Z }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: {founder:?}: {other:?}"),
    }
}

fn rack(sim: &Sim) -> Station {
    colony::state(sim.fauna()).stations.0.first().cloned().expect("the rack's station")
}

fn job(sim: &Sim, id: u64) -> colony::Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

/// The hunt orders on `animal` not done, `(id, status)`.
fn hunts_on(sim: &Sim, animal: u64) -> Vec<(u64, Status)> {
    colony::state(sim.fauna()).designations.list.iter().filter(|d| d.kind == DesignationKind::Hunt { animal } && d.status != Status::Done).map(|d| (d.id, d.status)).collect()
}

fn seat_claims(sim: &Sim) -> usize {
    colony::claims(sim.fauna()).iter().filter(|(t, _)| matches!(t, colony::Target::Seat { .. })).count()
}

fn step_until(sim: &mut Sim, max: u32, mut done: impl FnMut(&Sim) -> bool) -> bool {
    for _ in 0..max {
        if done(sim) {
            return true;
        }
        sim.step();
    }
    done(sim)
}

/// Whether a colonist of bold `bold` (the fixture's amplitude) accepts danger `d` at normal dots.
fn accepts(sim: &Sim, bold: f64, d: f64) -> bool {
    let config = sim.fauna().config().clone();
    let mut body = *sim.fauna().view().animals.iter().find(|a| a.founder == Some(Founder::Colonist)).expect("a colonist");
    body.temperament = Temperament { bold, ..Temperament::NEUTRAL };
    let orders = &config.settlement.orders;
    colony::offer::weigh(orders, &config, &body, orders.normal_dots(), colony::offer::Burdens { danger: d, hunger: 0.0, tired: 0.0 }).is_none()
}

/// **A safe quarry stays a lone hunt.** Three free colonists and a grazer with no strike, counter
/// or kick (risk 0, so danger 0 alone): the holder hunts it alone; no party musters.
#[test]
fn a_harmless_quarry_is_hunted_alone_with_others_free() {
    let mut sim = scene(0.35, 60.0);
    let ids = [colonist(&mut sim, 8, 0.0), colonist(&mut sim, 10, 0.0), colonist(&mut sim, 12, 0.0)];
    let grazer = animal(&mut sim, GRAZER, 24);
    let hunted = step_until(&mut sim, 600, |s| {
        assert!(rack(s).posts[0].muster.is_none(), "no muster for a harmless quarry");
        !hunts_on(s, grazer).is_empty()
    });
    assert!(hunted, "the rack hunts the grazer: {:?}", rack(&sim));
    let hunts = hunts_on(&sim, grazer);
    let holder = rack(&sim).posts[0].holder.expect("a holder");
    assert_eq!(hunts.len(), 1, "one hunt order: {hunts:?}");
    assert_eq!(hunts[0].1, Status::Claimed(holder), "its holder works it alone");
    assert_eq!(rack(&sim).tally.musters, 0);
    for id in ids.into_iter().filter(|&id| id != holder) {
        assert_ne!(job(&sim, id).kind, JobKind::Muster, "colonist {id} is not called to a party");
    }
}

/// **A lone hound gets the party its estimate allows for the colonists present.** At an
/// allowance that takes a party of three (and not two), three colonists muster three and set off
/// together, each on its own hunt order of the hound; at one that takes two, two set off and the
/// third stays free; with only two colonists present and three needed, nobody hunts it.
#[test]
fn a_lone_hound_is_hunted_by_the_smallest_party_its_members_accept() {
    for (allow, present) in [(0.35, 3u32), (0.6, 3), (0.35, 2)] {
        let mut sim = scene(allow, 600.0);
        let ids: Vec<u64> = (0..present).map(|k| colonist(&mut sim, 8 + 2 * k, 0.0)).collect();
        let hound = animal(&mut sim, HOUND, 26);
        assert!(accepts(&sim, 0.0, danger(3)) == (danger(3) <= allow), "fixture: the rule's allowance is danger_allow");
        let want = expected_party(allow, present);
        assert_ne!(want, Some(1), "fixture: the hound is refused alone");
        let Some(n) = want else {
            for _ in 0..400 {
                sim.step();
                assert!(hunts_on(&sim, hound).is_empty(), "allow {allow}, {present} present: no hunt of the hound");
                assert!(rack(&sim).posts[0].muster.is_none(), "and no muster it could not fill");
            }
            assert!(rack(&sim).posts[0].refused.iter().any(|r| r.0 == hound), "it was weighed and refused");
            continue;
        };
        let off = step_until(&mut sim, 2000, |s| !hunts_on(s, hound).is_empty());
        assert!(off, "allow {allow}: the party set off; rack {:?}", rack(&sim));
        let hunts = hunts_on(&sim, hound);
        let mut by: Vec<u64> = hunts.iter().map(|h| match h.1 {
            Status::Claimed(c) => c,
            other => panic!("each order is a member's: {other:?}"),
        }).collect();
        by.sort_unstable();
        by.dedup();
        assert_eq!((hunts.len(), by.len()), (n as usize, n as usize), "allow {allow}: {n} members on {n} orders: {hunts:?}");
        let r = rack(&sim);
        let party = r.posts[0].party.clone().expect("the party's record");
        assert_eq!((party.seats, party.end), (n, colony::stations::PartyEnd::SetOff));
        assert_eq!(party.members[0], r.posts[0].holder.expect("a holder"), "the holder leads it");
        assert_eq!(seat_claims(&sim), 0, "no seat is held once it set off");
        for &c in &by {
            assert_eq!(job(&sim, c).kind, JobKind::Hunt, "member {c} hunts");
        }
        for &c in ids.iter().filter(|c| !by.contains(c)) {
            assert_ne!(job(&sim, c).kind, JobKind::Hunt, "colonist {c} was not needed");
        }
        // One kill, handed on once: every member's practice, one butcher order.
        let killed = step_until(&mut sim, 3000, |s| s.fauna().view().animal(hound).is_none() && by.iter().all(|&c| colony::practice(s.fauna(), c).is_some_and(|p| p.hunt == 1)));
        assert!(killed, "allow {allow}: the party killed the hound and each member's practice grew; rack {:?}", rack(&sim));
        let butchers = colony::state(sim.fauna()).designations.list.iter().filter(|d| matches!(d.kind, DesignationKind::Butcher { .. })).count();
        assert_eq!(butchers, 1, "one carcass, one butcher order");
        assert_eq!(rack(&sim).tally.kills, 1, "the rack books the one kill once");
    }
}

/// **A muster nobody fills gives up cleanly.** Three colonists, the third shy enough to refuse a
/// party of three (the rule says so at its bold): the holder musters three (it counts the shy one
/// free), one joins, the shy one won't; after `muster_s` the muster closes, its joiner is free
/// again, no seat stays claimed, no hunt is made, and the hound is set aside, not mustered again.
#[test]
fn a_muster_left_unfilled_gives_up_and_sets_the_quarry_aside() {
    let allow = 0.35;
    let mut sim = scene(allow, 5.0);
    let a = colonist(&mut sim, 8, 0.0);
    let b = colonist(&mut sim, 10, 0.0);
    let shy = colonist(&mut sim, 12, -1.0);
    assert_eq!(expected_party(allow, 3), Some(3), "fixture: three are needed");
    assert!(accepts(&sim, 0.0, danger(3)) && !accepts(&sim, -1.0, danger(3)), "fixture: the shy one refuses a party of three");
    let hound = animal(&mut sim, HOUND, 26);
    let full = step_until(&mut sim, 2000, |s| rack(s).posts[0].muster.is_some() && seat_claims(s) == 2);
    assert!(full, "a muster of three with two seats held; rack {:?}", rack(&sim));
    let m = rack(&sim).posts[0].muster.expect("the muster");
    assert_eq!((m.seats, m.leader), (3, a), "the best-suited free colonist leads three seats");
    assert_eq!(job(&sim, b).kind, JobKind::Muster, "the other bold-0 colonist joined");
    assert_ne!(job(&sim, shy).kind, JobKind::Muster, "the shy one did not");
    let gave = step_until(&mut sim, 2000, |s| rack(s).posts[0].muster.is_none());
    assert!(gave, "the muster closed");
    let r = rack(&sim);
    let party = r.posts[0].party.clone().expect("its record");
    assert_eq!(party.end, colony::stations::PartyEnd::GaveUp);
    assert!(r.posts[0].gave_up.contains(&hound), "the hound is set aside: {:?}", r.posts[0]);
    assert_eq!(r.tally.musters_gave_up, 1);
    assert_eq!(seat_claims(&sim), 0, "no seat stays claimed");
    for _ in 0..200 {
        sim.step();
        assert_ne!(job(&sim, b).kind, JobKind::Muster, "the joiner is free again");
        assert!(hunts_on(&sim, hound).is_empty(), "no hunt of the hound");
        assert_eq!(rack(&sim).tally.musters, 1, "and no new muster for it");
    }
    assert_eq!(rack(&sim).posts[0].holder, Some(a), "the leader keeps its post");
    assert_eq!(rack(&sim).posts[0].kit, Kit::Held(a), "and its kit");
}

/// **A member leaving mid-hunt leaves the others hunting.** A party of three sets off; one member
/// leaves the world before the kill: the two others keep their own orders and jobs, the gone
/// member's order goes, and the two kill the hound with their practice grown.
#[test]
fn a_member_leaving_mid_hunt_leaves_the_others_hunting() {
    let mut sim = scene(0.35, 600.0);
    for k in 0..3 {
        colonist(&mut sim, 8 + 2 * k, 0.0);
    }
    let hound = animal(&mut sim, HOUND, 30);
    assert!(step_until(&mut sim, 2000, |s| hunts_on(s, hound).len() == 3), "a party of three set off; rack {:?}", rack(&sim));
    let members: Vec<u64> = hunts_on(&sim, hound).iter().filter_map(|h| match h.1 {
        Status::Claimed(c) => Some(c),
        _ => None,
    }).collect();
    let gone = members[2];
    sim.edit(|e| e.remove_animal(gone)).expect("the member leaves the world");
    sim.step();
    let left: Vec<u64> = hunts_on(&sim, hound).iter().filter_map(|h| match h.1 {
        Status::Claimed(c) => Some(c),
        _ => None,
    }).collect();
    assert_eq!(left, members[..2].to_vec(), "the others keep their orders, the gone one's is not worked");
    for &c in &members[..2] {
        assert_eq!(job(&sim, c).kind, JobKind::Hunt, "member {c} still hunts");
    }
    let killed = step_until(&mut sim, 3000, |s| s.fauna().view().animal(hound).is_none() && members[..2].iter().all(|&c| colony::practice(s.fauna(), c).is_some_and(|p| p.hunt == 1)));
    assert!(killed, "the two killed the hound; rack {:?}", rack(&sim));
    // The party's record and the stations save by name and load as they were.
    let mut back = Fauna::load(&sim.fauna().save()).expect("the save loads");
    colony::install(&mut back).expect("the colony layer reads it");
    assert_eq!(colony::state(&back).stations, colony::state(sim.fauna()).stations);
}
