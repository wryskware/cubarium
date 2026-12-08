//! STATIONS-A, the independent test pass (RACK-TESTS). Written from Wrysk's decisions (memory
//! colony-stations-direction; the STATIONS-A brief), not from the implementation's output:
//! - an unbuilt rack opens no post; a built one is open below its dial and closed at it, the
//!   dial counted per standing colonist;
//! - posts per level is a knob: two posts go to the two best-suited free colonists;
//! - the holder returns the kit when its post closes; a holder that leaves to eat releases the
//!   post (and, Wrysk: "put back when the need is met or the holder is tired or hungry", the kit)
//!   so another free colonist can take it;
//! - the quarry goes through the offer rule's own threat relation, not a hard-coded lineage;
//! - a rack hunt saved mid-way loads and finishes as meat in the store, with practice grown.
//!
//! Every knob a check reads is set here (no tuned default is pinned).

use colony::{BuildingKind, DesignationKind, JobKind, Kit, LotKey, Practice, Station};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{Activity, ActiveWindow, BodySpec, Fauna, FaunaConfig, Founder, Placed, SettlementConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const W: u32 = 40;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
/// The day clock's day, minutes: held at noon (it never turns within a test).
const DAY_MIN: f64 = 1e6;
/// The pack predator, by its code identifier.
const HOUND: Founder = Founder::Chorister;
const GRAZER: Founder = Founder::Browser;

fn knobs(keep_days: f64, posts_per_level: u32) -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.stations.rack_keep_days = keep_days;
    k.stations.posts_per_level = posts_per_level;
    k.stations.rack_cells = 1;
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

/// A flat dry soil ring under a day clock held at noon; every placed lineage sleeps (nocturnal,
/// no window) and only the hound hunts colonists, unless `edit` says otherwise.
fn sim_with(settlement: SettlementConfig, edit: impl FnOnce(&mut FaunaConfig)) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Cycle, length_min: DAY_MIN, start_hour: 12.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut config = FaunaConfig { settlement, ..FaunaConfig::default() };
    for f in [HOUND, GRAZER, Founder::Blind] {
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

fn store(sim: &mut Sim) -> u64 {
    colony::place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).expect("a store")
}

/// A complete rack at column 5 (dev placement: no cells to build).
fn built_rack(sim: &mut Sim) {
    colony::place_building(sim.fauna_mut(), BuildingKind::HuntersRack, [5, TOP, 6], Vec::new(), 0.0).expect("a rack");
}

fn rack(sim: &Sim) -> Station {
    colony::state(sim.fauna()).stations.0.first().cloned().expect("the rack's station")
}

/// Put `days` world days of meat for each of `party` colonists in `store`.
fn add_meat(sim: &mut Sim, store: u64, party: u32, days: f64) {
    sim.fauna_mut().config_mut().settlement.landing.provisions_days = days;
    colony::provision(sim.fauna_mut(), store, party, DAY_MIN * 60.0).expect("meat in the store");
}

fn stored_meat(sim: &Sim, store: u64) -> f64 {
    colony::state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Bio(colony::BioFood::Meat))).map_or(0.0, |h| h.stock.qty())
}

fn job(sim: &Sim, id: u64) -> colony::Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

fn steps(sim: &mut Sim, n: u32) {
    for _ in 0..n {
        sim.step();
    }
}

/// Step until `done` holds, at most `max` ticks; whether it did.
fn step_until(sim: &mut Sim, max: u32, mut done: impl FnMut(&Sim) -> bool) -> bool {
    for _ in 0..max {
        if done(sim) {
            return true;
        }
        sim.step();
    }
    done(sim)
}

fn station_hunts_on(sim: &Sim, animal: u64) -> usize {
    colony::state(sim.fauna()).designations.list.iter().filter(|d| d.kind == DesignationKind::Hunt { animal }).count()
}

/// **An unbuilt rack opens nothing.** A rack placed as a blueprint (one timber cell to build, no
/// wood anywhere), an empty store, a free colonist and a sleeping grazer in reach: over 60 ticks
/// the rack's post never opens, nobody holds it, its kit stays on the rack and no hunt is made.
/// Catches: the open test reading the meat alone and not whether the building stands.
#[test]
fn an_unbuilt_rack_opens_no_post() {
    let mut sim = sim_with(knobs(1.0, 1), |_| {});
    let me = colonist(&mut sim, 8);
    store(&mut sim);
    let grazer = animal(&mut sim, GRAZER, 14);
    let config = sim.fauna().config().clone();
    let bp = colony::blueprints::plan(&config, BuildingKind::HuntersRack, [5, TOP, 6], &sim.world().view());
    let building = colony::blueprints::place(sim.fauna_mut(), bp).expect("the rack's blueprint goes down");
    let b = colony::state(sim.fauna()).buildings.get(building).cloned().expect("the blueprint's building");
    assert!(!b.complete, "fixture: the blueprint has a cell to build ({:?})", b.cells);
    assert_eq!(rack(&sim).building, building, "fixture: the blueprint has its station");
    for t in 0..60 {
        sim.step();
        let r = rack(&sim);
        assert!(!r.open, "tick {t}: an unbuilt rack's post is closed");
        assert_eq!(r.posts[0].holder, None, "tick {t}: nobody holds an unbuilt rack's post");
        assert_eq!(r.posts[0].kit, Kit::Rack, "tick {t}: its kit stays on the rack");
        assert_eq!(station_hunts_on(&sim, grazer), 0, "tick {t}: no hunt");
    }
    assert!(colony::state(sim.fauna()).buildings.get(building).is_some_and(|b| !b.complete), "fixture: still unbuilt (no wood)");
    assert_ne!(job(&sim, me).kind, JobKind::Kit, "the colonist has no kit errand");
}

/// **The dial is per standing colonist, and the post closes at it.** Two colonists and a dial of
/// 0.75 day each (1.5 colonist-days in all): 1 colonist-day of meat leaves the post open (a dial
/// that ignored the head count, 0.75, would read it full); 0.5 more puts the stores exactly at the
/// dial (sums of binary fractions of the same unit: exact) and the post closes.
#[test]
fn the_dial_counts_each_standing_colonist_and_the_post_closes_exactly_at_it() {
    let mut sim = sim_with(knobs(0.75, 1), |_| {});
    colonist(&mut sim, 8);
    colonist(&mut sim, 10);
    let store = store(&mut sim);
    built_rack(&mut sim);
    add_meat(&mut sim, store, 2, 0.5);
    let day = colony::provisions_per_colonist(sim.fauna().config(), DAY_MIN * 60.0);
    assert_eq!(stored_meat(&sim, store), day, "fixture: one colonist-day of meat");
    steps(&mut sim, 2);
    assert!(rack(&sim).open, "1 of 1.5 colonist-days: open");
    add_meat(&mut sim, store, 2, 0.25);
    assert_eq!(stored_meat(&sim, store), 1.5 * day, "fixture: exactly the dial");
    steps(&mut sim, 1);
    let r = rack(&sim);
    assert!(!r.open, "at the dial the post is closed");
    assert_eq!(r.posts[0].holder, None, "nobody holds a closed post");
}

/// **Posts per level is a knob.** With two posts a level, a level-1 rack has two posts; three
/// free colonists with 5, 0 and 3 kills of practice: the two most practised hold them, one each,
/// and each fetches its own post's kit. Catches: one post hard-coded, one colonist on two posts,
/// the second post given by id order instead of practice, one kit shared by two posts.
#[test]
fn two_posts_a_level_go_to_the_two_most_practised_and_each_fetches_its_own_kit() {
    let mut sim = sim_with(knobs(1.0, 2), |_| {});
    let ids = [colonist(&mut sim, 8), colonist(&mut sim, 10), colonist(&mut sim, 12)];
    for (&id, hunt) in ids.iter().zip([5, 0, 3]) {
        colony::set_practice(sim.fauna_mut(), id, Practice { hunt, butcher: 0 }).unwrap();
    }
    store(&mut sim);
    built_rack(&mut sim);
    steps(&mut sim, 2);
    let r = rack(&sim);
    assert_eq!(r.posts.len(), 2, "a level-1 rack with two posts a level");
    let mut holders: Vec<u64> = r.posts.iter().filter_map(|p| p.holder).collect();
    holders.sort_unstable();
    assert_eq!(holders, vec![ids[0], ids[2]], "the two most practised hold the two posts");
    let fetched = step_until(&mut sim, 400, |s| rack(s).posts.iter().all(|p| p.holder.is_some() && p.kit == Kit::Held(p.holder.unwrap())));
    let r = rack(&sim);
    assert!(fetched, "each holder holds its own post's kit: {:?}", r.posts);
    assert_ne!(r.posts[0].kit, r.posts[1].kit, "two kits, in two hands");
}

/// **A closed post's holder puts the kit back.** One colonist, half a day of meat (dial one day),
/// no quarry: it takes the post and fetches the kit. The stores then fill past the dial: the post
/// closes and within 400 ticks the kit is back on the rack, the colonist on no post and on no kit
/// errand. Catches: a kit kept for ever by a colonist with no post (the next holder could never
/// work), or put back without the post closing.
#[test]
fn when_the_post_closes_the_holder_returns_the_kit_to_the_rack() {
    let mut sim = sim_with(knobs(1.0, 1), |_| {});
    let me = colonist(&mut sim, 8);
    let store = store(&mut sim);
    built_rack(&mut sim);
    add_meat(&mut sim, store, 1, 0.5);
    assert!(step_until(&mut sim, 400, |s| rack(s).posts[0].kit == Kit::Held(me)), "fixture: the holder fetched the kit: {:?}", rack(&sim).posts);
    steps(&mut sim, 5);
    assert_eq!(rack(&sim).posts[0].holder, Some(me), "fixture: still open, still its post (no quarry to hunt)");
    assert_eq!(rack(&sim).posts[0].kit, Kit::Held(me), "fixture: kit still in hand while the post is open");
    add_meat(&mut sim, store, 1, 1.0);
    let back = step_until(&mut sim, 400, |s| rack(s).posts[0].kit == Kit::Rack);
    let r = rack(&sim);
    assert!(back, "the kit went back to the rack: {:?}, job {:?}", r.posts, job(&sim, me));
    assert!(!r.open && r.posts[0].holder.is_none(), "closed, held by nobody");
    steps(&mut sim, 3);
    assert_eq!(rack(&sim).posts[0].kit, Kit::Rack, "and it stays there");
    assert_ne!(job(&sim, me).kind, JobKind::Kit, "no kit errand left");
}

/// **A holder that must eat releases the post to another free colonist.** A (more practised)
/// holds the post and its kit, B is free and fed. A is made hungry and goes to eat: within 5 ticks
/// of its eat job, B holds the post, and within 400 B holds the post's kit (Wrysk: the kit is "put
/// back when the need is met or the holder is tired or hungry"). Catches: a post that waits on the
/// kit in a fed-or-sleeping former holder's hands while a free colonist could hunt.
#[test]
fn a_holder_gone_to_eat_frees_the_post_and_kit_for_another_free_colonist() {
    let mut sim = sim_with(knobs(1.0, 1), |_| {});
    let a = colonist(&mut sim, 8);
    let b = colonist(&mut sim, 10);
    colony::set_practice(sim.fauna_mut(), a, Practice { hunt: 3, butcher: 0 }).unwrap();
    let store = store(&mut sim);
    built_rack(&mut sim);
    add_meat(&mut sim, store, 2, 0.5);
    assert!(step_until(&mut sim, 400, |s| rack(s).posts[0].kit == Kit::Held(a)), "fixture: A holds the post's kit: {:?}", rack(&sim).posts);
    assert_eq!(rack(&sim).posts[0].holder, Some(a), "fixture: A holds the post");
    assert!(sim.fauna_mut().set_arrival_stomach(a, 0.0));
    {
        let mut body = sim.fauna_mut().body_mut(a);
        body.reserve = 0.0;
        body.eating = true;
    }
    colony::set_job(sim.fauna_mut(), a, colony::Job::idle()).unwrap();
    assert!(step_until(&mut sim, 5, |s| job(s, a).kind == JobKind::Eat), "fixture: A goes to eat (job {:?})", job(&sim, a));
    let released = step_until(&mut sim, 5, |s| rack(s).posts[0].holder == Some(b));
    let r = rack(&sim);
    assert!(released, "B takes the post A left to eat: post {:?}; A's job {:?}; B's job {:?}", r.posts[0], job(&sim, a), job(&sim, b));
    let kit = step_until(&mut sim, 400, |s| rack(s).posts[0].kit == Kit::Held(b));
    assert!(kit, "B gets the post's kit: {:?}", rack(&sim).posts[0]);
}

/// **The quarry is weighed by the offer rule's own threat relation, not by lineage.** The grazer
/// made a hunter of colonists (asleep), placed nearest; a littershredder further off. The rack
/// never hunts the grazer (refused for danger, as the offer rule refuses any quarry whose lineage
/// hunts the colonist's) and hunts the littershredder. Catches: a hard-coded Veilhound exclusion
/// standing in for the rule; a refusal that ends the search.
#[test]
fn a_quarry_that_hunts_colonists_is_refused_whatever_its_lineage_and_the_next_is_hunted() {
    let mut sim = sim_with(knobs(1.0, 1), |c| {
        let h = c.founders[HOUND.index()].hunter.expect("the hound hunts");
        c.founders[GRAZER.index()].hunter = Some(h);
        // HUNT-ODDS: the rack ranks only what a colonist can hunt; a body share of 0 lets the
        // small littershredder stand in as the next quarry.
        c.settlement.landing.ready.prey_min_body_share = 0.0;
    });
    let me = colonist(&mut sim, 8);
    store(&mut sim);
    built_rack(&mut sim);
    let threat = animal(&mut sim, GRAZER, 11);
    let shredder = animal(&mut sim, Founder::Blind, 20);
    let hunted = step_until(&mut sim, 400, |s| {
        assert_eq!(station_hunts_on(s, threat), 0, "no hunt on the colonist-hunting grazer");
        station_hunts_on(s, shredder) > 0
    });
    let s = colony::state(sim.fauna());
    assert!(hunted, "the shredder is hunted; post {:?}, tally {:?}", rack(&sim).posts[0], rack(&sim).tally);
    let d = s.designations.list.iter().find(|d| d.kind == DesignationKind::Hunt { animal: shredder }).unwrap();
    assert_eq!(d.station, Some(rack(&sim).id), "made by the rack");
    assert_eq!(job(&sim, me).designation, Some(d.id), "its holder works it");
    assert!(rack(&sim).tally.refused_danger >= 1, "the grazer was weighed and refused for danger: {:?}", rack(&sim).tally);
}

/// **A rack hunt saved mid-way loads and finishes as meat.** One colonist, the rack, an empty
/// store and a grazer: once the holder (kit in hand) works the rack's hunt, the world is saved and
/// loaded through the save codecs. The loaded colony state equals the saved one (stations, posts,
/// kit, the order's station); stepping the loaded world, meat reaches the store, the loaded rack
/// books the kill and the colonist's practice has grown in both trades (one kill, at least one
/// cut). Catches: a post, kit or the hunt's station lost or reset on load; practice not grown by a
/// cut.
#[test]
fn a_rack_hunt_saved_mid_way_loads_and_ends_as_meat_with_practice_grown() {
    let mut sim = sim_with(knobs(1.0, 1), |c| {
        let wm = &mut c.settlement.wood_meat;
        wm.strike.power = 1e3;
        wm.strike.windup_s = 0.1;
        wm.strike.recovery_s = 0.2;
        c.settlement.gather.carry_body_fraction = 1e3;
    });
    let me = colonist(&mut sim, 8);
    let store = store(&mut sim);
    built_rack(&mut sim);
    let grazer = animal(&mut sim, GRAZER, 14);
    let body = sim.fauna().view().animal(grazer).expect("the grazer").body;
    sim.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 0.2 / body;
    let station_hunt = |s: &Sim| {
        let st = colony::state(s.fauna());
        let j = job(s, me);
        j.kind == JobKind::Hunt && j.designation.and_then(|d| st.designations.get(d)).is_some_and(|d| d.station.is_some())
    };
    assert!(step_until(&mut sim, 600, station_hunt), "fixture: the holder works the rack's hunt: {:?}", rack(&sim));
    assert_eq!(rack(&sim).posts[0].kit, Kit::Held(me), "fixture: kit in hand");
    assert_eq!(stored_meat(&sim, store), 0.0, "fixture: no meat yet");
    let world = World::load(&sim.world().save()).expect("the world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).expect("the plants load");
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&sim.fauna().save()).expect("the animals load");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    loaded.set_mode(ScheduleMode::Static);
    let (was, now) = (colony::state(sim.fauna()), colony::state(loaded.fauna()));
    assert_eq!(now.stations, was.stations, "stations, posts and kit load as saved");
    assert_eq!(now.designations.list, was.designations.list, "the rack's hunt loads with its station");
    assert_eq!(job(&loaded, me), job(&sim, me), "the holder's job loads");
    drop(sim);
    let meat = step_until(&mut loaded, 1500, |s| stored_meat(s, store) > 0.0);
    assert!(meat, "meat reached the store after the load: {:?}", rack(&loaded));
    assert_eq!(rack(&loaded).tally.kills, 1, "the loaded rack booked the kill");
    let p = colony::practice(loaded.fauna(), me).expect("practice");
    assert_eq!(p.hunt, 1, "one kill of hunting practice");
    assert!(p.butcher >= 1, "a cut taken is butchering practice: {p:?}");
}
