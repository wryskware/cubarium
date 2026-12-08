//! HUNT-PARTY, the independent test pass (`crates/cubarium-voxel-colony/src/stations.rs`,
//! `jobs/muster.rs`). Expectations come from the brief (Wrysk 2026-10-25, option A: "The rack
//! offers a hunt, and colonists sign up for it. It starts once the party is big enough that each
//! member, weighing their own odds, is willing, and then they set off together") and from the
//! fight estimate in `design/hunt-odds-2026-10-25.md` (main's formulas), never from the code's
//! output. The implementer's own checks (`colony_hunt_party.rs`) already cover a harmless quarry
//! hunted alone, the party sizes 3 / 2 / none for one lone hound, an unfilled muster giving up,
//! one butcher order and every member's practice, and a member leaving mid-hunt; these cover
//! what they leave open.
//!
//! **The hand-worked estimate** for this fixture's explicit inputs (none are shipped values):
//! - each colonist's strike is far over any room (one landed hit kills), nobody dodges, the
//!   hounds have no shield, counter, kick or armour, and the hunt's give-up is far off: the kill
//!   is certain (odds 1) and the fight lasts `T = CYCLE_C / n` for a party of `n`;
//! - every hound in the fight (the quarry and each pack-mate the colonists sense within the kin
//!   radius) strikes once every `CYCLE_H`, its blow over a colonist's room (each counts 1), its
//!   strikes shared over the party: the risk per colonist is `k · T / (CYCLE_H · n)`, capped at
//!   1, with `k` hounds; with the kill certain the danger is that risk;
//! - at normal dots a colonist of bold 0 accepts a danger up to `danger_allow` (checked through
//!   the public offer rule, not assumed).
//!
//! So `danger(n, k) = min(1, k · CYCLE_C / (CYCLE_H · n²))`. The hounds sleep (noon, nocturnal,
//! no active window), so nothing attacks during a muster.

use ciborium::Value;
use colony::jobs::Phase;
use colony::{BuildingKind, DesignationKind, JobKind, Station, Status, Target, SAVE_NAME};
use cubarium_voxel::statecodec::{decode_prefix, encode};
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
const CYCLE_C: f64 = 2.0;
const CYCLE_H: f64 = 1.0;
/// Facing +x (the hounds' side).
const EAST: f64 = std::f64::consts::FRAC_PI_2;
/// The first rack's origin column.
const RACK_X: u32 = 5;
/// A bound on every wait here (ticks): far past a walk across this 12 m ring and a muster.
const RUN: u32 = 3000;

/// The hand-worked danger of a party of `n` against `k` hounds (module note).
fn danger(n: u32, k: u32) -> f64 {
    (f64::from(k) * CYCLE_C / (CYCLE_H * f64::from(n * n))).min(1.0)
}

/// The smallest party of at most `cap` a bold-0 colonist takes against `k` hounds at `allow`.
fn smallest_party(allow: f64, k: u32, cap: u32) -> Option<u32> {
    (1..=cap).find(|&n| danger(n, k) <= allow)
}

struct Knobs {
    allow: f64,
    party_max: u32,
    muster_s: f64,
    kin_radius_m: f64,
}

impl Knobs {
    fn new(allow: f64) -> Knobs {
        Knobs { allow, party_max: 3, muster_s: 600.0, kin_radius_m: 10.0 }
    }
}

fn settlement(k: &Knobs) -> SettlementConfig {
    let mut s = SettlementConfig::default();
    s.trip_margin = 0.0;
    s.sleep.go_below = 0.0;
    let o = &mut s.orders;
    o.levels = 5;
    o.normal = 3;
    o.allow_per_dot = 0.5;
    o.danger_allow = k.allow;
    o.hunger_allow = 1.0;
    o.tired_allow = 1.0;
    o.danger_radius_m = 0.0;
    let wm = &mut s.wood_meat;
    (wm.strike.windup_s, wm.strike.lunge_s, wm.strike.recovery_s) = (CYCLE_C / 3.0, CYCLE_C / 3.0, CYCLE_C / 3.0);
    wm.strike.power = 1e3;
    wm.hunt_give_up_s = 300.0;
    wm.hunt_kin_radius_m = k.kin_radius_m;
    s.stations.rack_keep_days = 1.0;
    s.stations.posts_per_level = 1;
    s.stations.party_max = k.party_max;
    s.stations.muster_s = k.muster_s;
    s
}

fn config(k: &Knobs) -> FaunaConfig {
    let mut config = FaunaConfig { settlement: settlement(k), ..FaunaConfig::default() };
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
    config
}

/// A flat dry 12 m ring held at noon, a store at column 3 and a built rack at `RACK_X`, plus a
/// rack at each of `more_racks`.
fn scene(k: &Knobs, more_racks: &[u32]) -> Sim {
    let mut sim = scene_without_rack(k);
    for x in std::iter::once(RACK_X).chain(more_racks.iter().copied()) {
        place_rack(&mut sim, x);
    }
    sim
}

fn place_rack(sim: &mut Sim, x: u32) {
    colony::place_building(sim.fauna_mut(), BuildingKind::HuntersRack, [x, TOP, Z], Vec::new(), 0.0).expect("a rack");
}

/// [`scene`] before any rack.
fn scene_without_rack(k: &Knobs) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Cycle, length_min: 1e6, start_hour: 12.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config(k)), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    colony::place_store(sim.fauna_mut(), [3.5 * V, f64::from(TOP + 1) * V, (f64::from(Z) + 0.5) * V], V, 1e6).expect("a store");
    sim
}

fn colonist(sim: &mut Sim, x: u32, bold: f64) -> u64 {
    colonist_facing(sim, x, bold, 0.0)
}

fn colonist_facing(sim: &mut Sim, x: u32, bold: f64, heading: f64) -> u64 {
    let id = sim.spawn_colonist(At::Face { x, y: TOP, z: Z }, heading).expect("a colonist");
    sim.fauna_mut().body_mut(id).temperament = Temperament { bold, ..Temperament::NEUTRAL };
    id
}

fn animal(sim: &mut Sim, founder: Founder, x: u32) -> u64 {
    match sim.edit(|e| e.place_animal(founder, At::Face { x, y: TOP, z: Z }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: {founder:?}: {other:?}"),
    }
}

fn racks(sim: &Sim) -> Vec<Station> {
    colony::state(sim.fauna()).stations.0.clone()
}

fn rack(sim: &Sim) -> Station {
    racks(sim).first().cloned().expect("the rack's station")
}

fn job(sim: &Sim, id: u64) -> colony::Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

/// The open hunt orders on `animal`, `(id, status)`.
fn hunts_on(sim: &Sim, animal: u64) -> Vec<(u64, Status)> {
    colony::state(sim.fauna()).designations.list.iter().filter(|d| d.kind == DesignationKind::Hunt { animal } && d.status != Status::Done).map(|d| (d.id, d.status)).collect()
}

/// The claimants of the open hunt orders on `animal`, sorted (duplicates kept).
fn hunters_of(sim: &Sim, animal: u64) -> Vec<u64> {
    let mut by: Vec<u64> = hunts_on(sim, animal)
        .iter()
        .map(|h| match h.1 {
            Status::Claimed(c) => c,
            other => panic!("a party's hunt order is its member's: {other:?}"),
        })
        .collect();
    by.sort_unstable();
    by
}

/// The seat claims: `(party, seat, colonist)`.
fn seat_claims(sim: &Sim) -> Vec<(u64, u32, u64)> {
    colony::claims(sim.fauna())
        .into_iter()
        .filter_map(|(t, by)| match t {
            Target::Seat { party, seat } => Some((party, seat, by)),
            _ => None,
        })
        .collect()
}

/// Whether colonist `me` holds a known track of body `id` now.
fn senses(sim: &Sim, me: u64, id: u64) -> bool {
    sim.fauna().percept(me).is_some_and(|p| p.tracks().iter().any(|t| t.known && t.id == id))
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

/// Whether a colonist of bold `bold` accepts danger `d` at normal dots, by the public offer rule.
fn accepts(sim: &Sim, bold: f64, d: f64) -> bool {
    let config = sim.fauna().config().clone();
    let mut body = *sim.fauna().view().animals.iter().find(|a| a.founder == Some(Founder::Colonist)).expect("a colonist");
    body.temperament = Temperament { bold, ..Temperament::NEUTRAL };
    let orders = &config.settlement.orders;
    colony::offer::weigh(orders, &config, &body, orders.normal_dots(), colony::offer::Burdens { danger: d, hunger: 0.0, tired: 0.0 }).is_none()
}

/// Ground distance (metres, the ring wrapping in x) from body `id` to the first rack.
fn from_rack(sim: &Sim, id: u64) -> f64 {
    let s = colony::state(sim.fauna());
    let at = s.buildings.get(rack(sim).building).expect("the rack's building").at(V);
    let a = sim.fauna().view().animal(id).expect("the body");
    let ring = f64::from(W) * V;
    let dx = (a.pose.x - at[0]).rem_euclid(ring);
    dx.min(ring - dx).hypot(a.pose.z - at[2])
}

/// **A lone hunt the holder takes anywhere comes before a nearer party hunt.** A hound sits
/// nearer the rack than a harmless grazer; at this allowance the hound needs a party of two
/// (danger(1) over it, danger(2) within) and the grazer is safe alone. The holder hunts the
/// grazer alone, as before parties, and no muster opens first — a weighing that tried each
/// quarry at every size nearest first would muster for the hound.
#[test]
fn a_lone_hunt_accepted_anywhere_comes_before_a_nearer_party_hunt() {
    let k = Knobs::new(0.6);
    let mut sim = scene(&k, &[]);
    for x in [8, 10, 12] {
        colonist(&mut sim, x, 0.0);
    }
    assert_eq!(smallest_party(k.allow, 1, 3), Some(2), "fixture: the hound takes a party of two");
    assert!(accepts(&sim, 0.0, danger(2, 1)) && !accepts(&sim, 0.0, danger(1, 1)), "fixture: the rule agrees");
    let hound = animal(&mut sim, HOUND, 14);
    let grazer = animal(&mut sim, GRAZER, 34);
    let hunted = step_until(&mut sim, RUN, |s| {
        assert!(rack(s).posts[0].muster.is_none() && rack(s).tally.musters == 0, "no muster while a lone hunt is on offer: {:?}", rack(s));
        assert!(hunts_on(s, hound).is_empty(), "the hound is not hunted first");
        !hunts_on(s, grazer).is_empty()
    });
    assert!(hunted, "the grazer is hunted: {:?}", rack(&sim));
    let holder = rack(&sim).posts[0].holder.expect("a holder");
    assert_eq!(hunters_of(&sim, grazer), vec![holder], "by its holder alone");
}

/// **A party never has more seats than `party_max`.** One hound needs three at this allowance;
/// with three free colonists but `party_max` 2 (and then 1), no muster opens, nobody hunts it, and
/// the holder records it refused.
#[test]
fn no_muster_has_more_seats_than_party_max() {
    for party_max in [2u32, 1] {
        let k = Knobs { party_max, ..Knobs::new(0.35) };
        let mut sim = scene(&k, &[]);
        for x in [8, 10, 12] {
            colonist(&mut sim, x, 0.0);
        }
        assert_eq!(smallest_party(k.allow, 1, 3), Some(3), "fixture: the hound needs three");
        assert_eq!(smallest_party(k.allow, 1, party_max), None, "fixture: not within party_max {party_max}");
        let hound = animal(&mut sim, HOUND, 26);
        let weighed = step_until(&mut sim, RUN, |s| {
            assert!(rack(s).posts[0].muster.is_none(), "party_max {party_max}: no muster: {:?}", rack(s));
            assert!(hunts_on(s, hound).is_empty(), "party_max {party_max}: no hunt of the hound");
            rack(s).posts[0].refused.iter().any(|r| r.0 == hound)
        });
        assert!(weighed, "party_max {party_max}: the holder weighed the hound and refused it: {:?}", rack(&sim));
        assert_eq!(rack(&sim).tally.musters, 0);
    }
}

/// **Pack-mates the colonists sense raise the party, and a big pack is never mustered.** At this
/// allowance a lone hound takes two; a hound with one pack-mate beside it (two strikers) takes
/// three, by danger(2, 2) = 1 and danger(3, 2) = 4/9; with three pack-mates (four strikers)
/// danger(3, 4) = 8/9 is over the allowance at every size up to `party_max`: no muster ever.
/// The colonists face the hounds and sense them all before the rack goes up (kin come from the
/// colonist's own percept tracks, by the estimate's design).
#[test]
fn pack_mates_raise_the_party_and_a_big_pack_is_never_mustered() {
    let allow = 0.6;
    for (hounds, want) in [(2u32, Some(3u32)), (4, None)] {
        let k = Knobs::new(allow);
        let mut sim = scene_without_rack(&k);
        let ids: Vec<u64> = [1, 2, 3].into_iter().map(|x| colonist_facing(&mut sim, x, 0.0, EAST)).collect();
        assert_eq!(smallest_party(allow, 1, 3), Some(2), "fixture: alone, a hound would take two");
        assert_eq!(smallest_party(allow, hounds, 3), want, "fixture: the hand-worked size with {hounds} hounds");
        let pack: Vec<u64> = (0..hounds).map(|i| animal(&mut sim, HOUND, 12 + i)).collect();
        let sensed = step_until(&mut sim, 60, |s| ids.iter().all(|&c| pack.iter().all(|&h| senses(s, c, h))));
        assert!(sensed, "fixture: every colonist senses every hound");
        place_rack(&mut sim, RACK_X);
        match want {
            Some(n) => {
                let opened = step_until(&mut sim, RUN, |s| rack(s).posts[0].muster.is_some());
                assert!(opened, "{hounds} hounds: a muster opened: {:?}", rack(&sim));
                let m = rack(&sim).posts[0].muster.expect("the muster");
                assert!(pack.contains(&m.quarry), "{hounds} hounds: for one of them");
                assert!(pack.iter().all(|&h| senses(&sim, m.leader, h)), "fixture: its leader still senses the pack");
                assert_eq!(m.seats, n, "{hounds} hounds: the pack-mate is counted in the fight");
            }
            None => {
                let refused = step_until(&mut sim, RUN, |s| {
                    assert!(rack(s).posts[0].muster.is_none(), "{hounds} hounds: never mustered: {:?}", rack(s));
                    assert!(pack.iter().all(|&h| hunts_on(s, h).is_empty()), "{hounds} hounds: never hunted");
                    pack.iter().all(|&h| rack(s).posts[0].refused.iter().any(|r| r.0 == h))
                });
                assert!(refused, "{hounds} hounds: each weighed and refused: {:?}", rack(&sim));
            }
        }
    }
}

/// **A party sets off together, only once every seat waits at the rack.** A party of two: the
/// leader stands by the rack, the only other colonist starts across the ring (about 5.75 m off).
/// The leader waits while the joiner walks; when the hunt orders appear, both members are at
/// the rack (within reach plus a tick's walk), each with its own order, and no seat is left.
#[test]
fn a_party_sets_off_only_once_every_seat_waits_at_the_rack() {
    let k = Knobs::new(0.6);
    let mut sim = scene(&k, &[]);
    let leader = colonist(&mut sim, 7, 0.0);
    let joiner = colonist(&mut sim, 30, 0.0);
    assert_eq!(smallest_party(k.allow, 1, 2), Some(2), "fixture: a party of two");
    let hound = animal(&mut sim, HOUND, 16);
    let reach = sim.fauna().config().settlement.reach_m;
    let slack = reach + 1.0;
    assert!(from_rack(&sim, joiner) > 2.0 * slack, "fixture: the joiner starts well away");
    let mut waited = 0u32;
    let off = step_until(&mut sim, RUN, |s| {
        if rack(s).posts[0].muster.is_some() && job(s, leader).phase == Phase::Await && job(s, joiner).kind == JobKind::Muster && job(s, joiner).phase == Phase::Travel {
            waited += 1;
        }
        !hunts_on(s, hound).is_empty()
    });
    assert!(off, "the party set off: {:?}", rack(&sim));
    assert!(rack(&sim).posts[0].muster.is_none(), "the muster closed on setting off");
    assert_eq!(rack(&sim).posts[0].holder, Some(leader), "fixture: the first colonist holds the post and leads");
    assert!(waited > 0, "the leader waited at the rack while its joiner walked there");
    assert_eq!(hunters_of(&sim, hound), vec![leader, joiner], "each member on its own order");
    for id in [leader, joiner] {
        let d = from_rack(&sim, id);
        assert!(d <= slack, "member {id} set off from the rack ({d:.2} m from it, reach {reach} m)");
    }
    assert!(seat_claims(&sim).is_empty(), "no seat claim is left once it set off");
}

/// **Two parties never share a colonist.** Two racks, a hound by each (beyond each other's kin
/// radius, so each takes a party of two), four colonists: two hold the posts and the two others
/// are the only joiners both musters can draw on. At every tick no colonist holds two seats,
/// every seat names a live muster, and no colonist is on hunts of both hounds; both parties set
/// off, each with two members, four distinct colonists in all.
#[test]
fn two_parties_never_share_a_colonist() {
    let k = Knobs { kin_radius_m: 2.0, ..Knobs::new(0.6) };
    let mut sim = scene(&k, &[29]);
    for x in [8, 10, 32, 34] {
        colonist(&mut sim, x, 0.0);
    }
    assert_eq!(smallest_party(k.allow, 1, 3), Some(2), "fixture: each hound takes two");
    let hounds = [animal(&mut sim, HOUND, 14), animal(&mut sim, HOUND, 38)];
    let both = step_until(&mut sim, RUN, |s| {
        let seats = seat_claims(s);
        let mut by: Vec<u64> = seats.iter().map(|c| c.2).collect();
        by.sort_unstable();
        let n = by.len();
        by.dedup();
        assert_eq!(by.len(), n, "a colonist holds two seats: {seats:?}");
        let live: Vec<u64> = racks(s).iter().flat_map(|r| r.posts.iter().filter_map(|p| p.muster.map(|m| m.id))).collect();
        assert!(seats.iter().all(|c| live.contains(&c.0)), "a seat of no live muster: {seats:?} live {live:?}");
        let on: Vec<Vec<u64>> = hounds.iter().map(|&h| hunters_of(s, h)).collect();
        assert!(!on[0].iter().any(|c| on[1].contains(c)), "a colonist on hunts of both hounds: {on:?}");
        racks(s).iter().all(|r| r.posts[0].party.as_ref().is_some_and(|p| p.end == colony::stations::PartyEnd::SetOff))
    });
    assert!(both, "both parties set off: {:?}", racks(&sim));
    let mut members: Vec<u64> = racks(&sim).iter().flat_map(|r| r.posts[0].party.clone().expect("a party").members).collect();
    assert!(racks(&sim).iter().all(|r| r.posts[0].party.as_ref().is_some_and(|p| p.members.len() == 2)), "two members each: {:?}", racks(&sim));
    members.sort_unstable();
    members.dedup();
    assert_eq!(members.len(), 4, "four distinct members: {:?}", racks(&sim));
}

fn reload(sim: &Sim) -> Sim {
    let world = World::load(&sim.world().save()).expect("the world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).expect("the plants load");
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&sim.fauna().save()).expect("the animals load");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    loaded.set_mode(ScheduleMode::Static);
    loaded
}

/// **A save mid-muster loads as it was and the party still sets off.** Saved while the leader
/// waits and its joiner walks: the loaded colony has the same stations (the muster in them) and
/// seat claims, both still on their seats, and the party then sets off with both members.
#[test]
fn a_save_mid_muster_loads_and_the_party_still_sets_off() {
    let k = Knobs::new(0.6);
    let mut sim = scene(&k, &[]);
    let leader = colonist(&mut sim, 7, 0.0);
    let joiner = colonist(&mut sim, 30, 0.0);
    let hound = animal(&mut sim, HOUND, 16);
    let mid = step_until(&mut sim, RUN, |s| rack(s).posts[0].muster.is_some() && seat_claims(s).len() == 2 && job(s, joiner).phase == Phase::Travel && from_rack(s, joiner) > 2.0);
    assert!(mid, "fixture: mid-muster, the joiner on its way: {:?}", rack(&sim));
    let mut loaded = reload(&sim);
    assert_eq!(colony::state(loaded.fauna()).stations, colony::state(sim.fauna()).stations, "the stations load as saved");
    assert_eq!(seat_claims(&loaded), seat_claims(&sim), "the seat claims load as saved");
    for id in [leader, joiner] {
        assert_eq!(job(&loaded, id).kind, JobKind::Muster, "colonist {id} still holds its seat");
    }
    let off = step_until(&mut loaded, RUN, |s| !hunts_on(s, hound).is_empty());
    assert!(off, "the loaded party set off: {:?}", rack(&loaded));
    assert_eq!(hunters_of(&loaded, hound), vec![leader, joiner]);
}

/// Remove every key named in `keys` from every map in `v`; how many it removed.
fn strip(v: &mut Value, keys: &[&str]) -> usize {
    let mut n = 0;
    match v {
        Value::Map(m) => {
            let before = m.len();
            m.retain(|(k, _)| !k.as_text().is_some_and(|t| keys.contains(&t)));
            n += before - m.len();
            for (_, x) in m.iter_mut() {
                n += strip(x, keys);
            }
        }
        Value::Array(a) => {
            for x in a.iter_mut() {
                n += strip(x, keys);
            }
        }
        _ => {}
    }
    n
}

/// **A save from before parties loads with none, and parties then muster.** A colony whose rack
/// has a holder is saved; the keys this change added (the post's `muster`, `gave_up` and `party`,
/// the tally's `musters`, `parties`, `musters_gave_up` and `last_kill`) are taken out of its
/// payload, as a build before HUNT-PARTY wrote it. It loads with no parties; a hound placed then
/// gets the party of three the estimate allows, which sets off.
#[test]
fn a_save_from_before_parties_loads_with_none_and_then_musters() {
    let k = Knobs::new(0.35);
    let mut sim = scene(&k, &[]);
    let ids: Vec<u64> = [8, 10, 12].into_iter().map(|x| colonist(&mut sim, x, 0.0)).collect();
    assert!(step_until(&mut sim, RUN, |s| rack(s).posts[0].holder.is_some()), "fixture: the rack has a holder");
    let core = sim.fauna().save_core_only();
    let saved = sim.fauna().save();
    let (_, rest): (Value, &[u8]) = decode_prefix(&saved).expect("an envelope");
    let exts = cubarium_voxel_fauna::read_trailer(rest).expect("the trailer");
    let blob = exts.into_iter().find(|(n, _)| n == SAVE_NAME).expect("the colony's").1;
    let (mut colony_v, after): (Value, &[u8]) = decode_prefix(&blob).expect("the colony payload");
    assert!(after.is_empty());
    let n = strip(&mut colony_v, &["muster", "gave_up", "party", "musters", "parties", "musters_gave_up", "last_kill"]);
    assert!(n >= 3, "fixture: the save wrote the post's new keys ({n} removed)");
    let mut bytes = core.to_vec();
    bytes.extend(cubarium_voxel_fauna::trailer(&[(SAVE_NAME.to_string(), encode(&colony_v))]));
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&bytes).expect("a save without parties loads");
    let s = colony::state(&fauna);
    let post = &s.stations.0.first().expect("the station").posts[0];
    assert!(post.muster.is_none() && post.party.is_none() && post.gave_up.is_empty(), "no parties: {post:?}");
    assert!(post.holder.is_some(), "the holder kept");
    let world = World::load(&sim.world().save()).expect("the world");
    let mut loaded = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    loaded.set_mode(ScheduleMode::Static);
    let want = smallest_party(k.allow, 1, 3).expect("fixture: a party can take the hound");
    let hound = animal(&mut loaded, HOUND, 26);
    let off = step_until(&mut loaded, RUN, |s| !hunts_on(s, hound).is_empty());
    assert!(off, "the loaded colony musters and sets off: {:?}", rack(&loaded));
    let by = hunters_of(&loaded, hound);
    assert_eq!(by.len(), want as usize, "a party of {want}: {by:?}");
    assert!(by.iter().all(|c| ids.contains(c)));
}
