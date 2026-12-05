//! **BONDS-EAT** (Wrysk 2026-12-05): "eat at the kill like wolves do" and "pups can come out of
//! the den to eat at the kill". A pup at least `pup_travel_age_fraction` of its independence age
//! old goes, hungry, to a kill within `pup_kill_m` of its den: one a grown packmate it sees feeds
//! at, or where a regroup howl of its pack came from. A younger pup keeps to `pup_feast_m`.
//! Every radius, age and howl is set by the test; the pup's sense of the adult is injected.

use super::{body, config, found_in, plain, put, site, whelp, C, V};
use crate::controller::Actions;
use crate::perception::{class, Percept, Track, SIGHT};
use crate::{Fauna, Founder};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

/// The regroup howl's call kind (the Veilhound's call table, kind 1).
const REGROUP_HOWL: u8 = 1;
const DEN_X: u32 = 4;
/// 4 m east of the den (0.5 m voxels): past `pup_feast_m` (2 m), inside `pup_kill_m` (5 m).
/// The test world is a 20 m ring in x, so no point is more than 10 m from the den.
const KILL_X: u32 = 12;

struct Scene {
    world: World,
    flora: Flora,
    fauna: Fauna,
    adult: u64,
    pup: u64,
    den: Site,
}

impl Scene {
    /// A pack of one adult and one hungry pup at the den; the adult feeds at a kill on
    /// `KILL_X`; the pup `age_share` of the independence age old.
    fn new(age_share: f64) -> Self {
        let world = plain();
        let mut cfg = config();
        cfg.hunt.carcass_scan_m = 0.0;
        let phys = &mut cfg.founders[C.index()];
        phys.senses.live = true;
        phys.intent.subject_lost_s = 0.5;
        phys.core.growth_max_per_s = 0.0;
        let pk = phys.pack.as_mut().unwrap();
        pk.den_radius_m = 0.5;
        pk.pup_feast_m = 2.0;
        pk.pup_kill_m = 5.0;
        pk.pup_travel_age_fraction = 0.5;
        pk.provision_rate_per_s = 0.0;
        pk.tactics.heed_howl = true;
        pk.tactics.howl_keep_s = 10.0;
        pk.tactics.follow_m = 0.2;
        let independence_s = pk.independence_age_s;
        let mut fauna = Fauna::new(cfg);
        fauna.set_births_enabled(false);
        let (den, kill) = (site(DEN_X, 6), site(KILL_X, 6));
        let pack = found_in(&mut fauna, &world, den);
        let adult = crate::test_social::carrier(&fauna).expect("a carrier");
        let pup = whelp(&mut fauna, &world, pack, 1).unwrap()[0];
        put(&mut fauna, adult, kill);
        put(&mut fauna, pup, den);
        fauna.tick = 1000;
        fauna.body_mut(pup).age_ticks = (age_share * independence_s * f64::from(crate::TICK_HZ)) as u64;
        fauna.body_mut(adult).founder_state.held.feed = 1.0;
        fauna.body_mut(adult).eating = true;
        fauna.body_mut(pup).eating = true;
        fauna.lay_remains(kill, Founder::Browser, 10.0, 0.0, world.config().voxel_m).expect("a body is laid");
        let flora = Flora::new(FloraConfig::default());
        Self { world, flora, fauna, adult, pup, den }
    }

    /// The pup sees body `id` (or nothing) now.
    fn sees(&mut self, id: Option<u64>) {
        let mut percept = Percept { tick: self.fauna.tick, ..Default::default() };
        if let Some(id) = id {
            let a = body(&self.fauna, id);
            percept.n = 1;
            percept.tracks[0] = Track {
                known: true,
                id,
                modes: SIGHT,
                class: class::KIN,
                lineage: C.index() as u8,
                x: a.pose.x,
                z: a.pose.z,
                y_m: a.pose.y_m,
                site: (a.site.x, a.site.y, a.site.z),
                tick: self.fauna.tick,
                grounded: true,
                ..Default::default()
            };
        }
        let pup = self.pup;
        self.fauna.side_mut(|s| {
            s.percepts.insert(pup, percept);
        });
    }

    /// The pup heard its pack's regroup howl from `metres` east of the den centre now.
    fn hears_howl(&mut self, metres: f64) {
        let (cx, cz) = crate::pack::centre(self.den, V);
        let (pup, tick) = (self.pup, self.fauna.tick);
        self.fauna.side_mut(|s| {
            s.heard.insert(
                pup,
                crate::calls::Heard {
                    records: vec![crate::calls::CallRecord {
                        kind: REGROUP_HOWL,
                        relation: crate::calls::PACKMATE,
                        x: cx + metres,
                        z: cz,
                        tick,
                        loudness: 1.0,
                        proximity: 0.5,
                        ..Default::default()
                    }],
                },
            );
        });
    }

    fn act(&mut self) -> Actions {
        let (view, fv, pup) = (self.world.view(), self.flora.view(), self.pup);
        self.fauna.lane(|cx| {
            let i = cx.animals.index_of(pup).unwrap();
            crate::pack::steer(cx, i, &view, &fv, false, 1.0, Actions::default(), None).unwrap()
        })
    }

    /// The pup's step leaves the den (it walks).
    fn heads_out(&mut self) -> Actions {
        let act = self.act();
        assert!(act.forward > 0.0, "it walks: {act:?}");
        act
    }
}

#[test]
fn a_pup_old_enough_goes_to_a_feeding_packmate_past_the_young_pups_reach() {
    let mut s = Scene::new(0.6);
    s.sees(Some(s.adult));
    let act = s.heads_out();
    assert!(act.feed > 0.0, "it goes to feed: {act:?}");
}

#[test]
fn a_pup_too_young_stays_at_the_den_while_the_kill_is_past_the_feast_reach() {
    let mut s = Scene::new(0.2);
    s.sees(Some(s.adult));
    let act = s.act();
    assert_eq!((act.forward, act.feed), (0.0, 0.0), "it stays: {act:?}");
}

#[test]
fn a_pup_old_enough_walks_to_its_packs_howl_within_its_reach_and_no_farther() {
    // Within `pup_kill_m` (4 m out), no adult in sight: it walks out, not to feed yet.
    let mut s = Scene::new(0.6);
    s.sees(None);
    s.hears_howl(4.0);
    let act = s.heads_out();
    assert_eq!(act.feed, 0.0, "walking, not feeding: {act:?}");
    // Past `pup_kill_m`: 8 m east (12 m west round the 20 m ring).
    let mut far = Scene::new(0.6);
    far.sees(None);
    far.hears_howl(8.0);
    let act = far.act();
    assert_eq!((act.forward, act.feed), (0.0, 0.0), "a howl past its reach is not followed: {act:?}");
    // Too young: the same near howl is not followed.
    let mut young = Scene::new(0.2);
    young.sees(None);
    young.hears_howl(4.0);
    let act = young.act();
    assert_eq!((act.forward, act.feed), (0.0, 0.0), "a young pup stays: {act:?}");
}
