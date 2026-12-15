//! **FAUNA-PAR, independent tests.** The controller stage's write side decides every due body
//! on a frozen view ([`crate::own::Own`]): its own body, its own side-map entries and claims.
//! The writes are applied in body order, every own record before any claim; a decision that
//! needs the live layer bails and is decided again, serially, after. Births ask their site
//! queries on the pool before any parent lays. The world must not depend on the thread count.
//!
//! The oracles are those rules and small hand-built cases, never today's output. The fixtures
//! use explicit settings for what they rely on (call ranges and cooldowns, a zero surplus
//! hold), never tuned defaults.

use std::sync::{Arc, Mutex};

use crate::calls::emit_own;
use crate::own::{apply_all, side, side_get, Own, Rules};
use crate::testpass3_support::{introduce, plain};
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, VineSeed};

/// A config whose loftstriders call: both kinds ranged, neither sensed, a cooldown of many
/// ticks (so only the per-decision bit can refuse a repeat inside one tick).
fn calling_config() -> FaunaConfig {
    let mut c = crate::larva::insect_config();
    let t = &mut c.founders[Founder::Loftstrider.index()].calls;
    t.range_m = 20.0;
    t.cooldown_s[0] = 30.0;
    t.cooldown_s[1] = 30.0;
    c
}

/// Three loftstriders on a plain: the Own-level cases' layer.
fn three() -> (World, Fauna) {
    let w = plain(16, 8, 8);
    let mut f = Fauna::new(calling_config());
    for x in [2, 6, 10] {
        introduce(&mut f, &w, Founder::Loftstrider, x, 3);
    }
    assert!(!crate::calls::kinds_of(Founder::Loftstrider)[..2].is_empty());
    assert!(!f.config.founder(Founder::Loftstrider).calls.sensed_kind(0));
    assert!(!f.config.founder(Founder::Loftstrider).calls.sensed_kind(1));
    (w, f)
}

/// **A frozen decision reads its own earlier writes, and nothing it writes reaches the layer
/// before it is applied** (pressed, the percept record, the excursion, its own body, the
/// call bits). Catches a handle that reads the base after a write, and `emit_own` letting a
/// second call of one kind through within one decision (the frozen cooldown cannot refuse it:
/// the first call's cooldown is only a claim).
#[test]
fn a_frozen_decision_reads_its_own_writes_and_the_layer_sees_them_only_when_applied() {
    let (_w, mut fauna) = three();
    let id = fauna.animals()[1].id;
    let reserve0 = fauna.animals()[1].reserve;
    let writes = {
        let fz = fauna.see();
        let mut o = Own::frozen(fz, 1);
        // Pressed.
        assert_eq!(o.pressed_now(), 0);
        side!(o, pressed).insert(7);
        assert_eq!(o.pressed_now(), 7);
        assert_eq!(side_get!(o, pressed), Some(&7));
        // The percept record, written through the rules' entry, read back through the layer.
        o.percept_mut(id).tick = 4242;
        assert_eq!(o.percept(id).map(|p| p.tick), Some(4242));
        assert_eq!(crate::own::Layer::percept_now(&o, id).map(|p| p.tick), Some(4242));
        // The excursion: written, then read and updated in place.
        let ex = crate::roam::Excursion { goal: crate::roam::Goal::Place, track: 0, x: 1.0, z: 2.0, y_m: 0.0, since: 3, kin_tick: 3 };
        side!(o, excursions).insert(ex);
        side!(o, excursions).get_mut().expect("its excursion").since = 9;
        assert_eq!(side!(o, excursions).get().map(|e| e.since), Some(9));
        // Its own body.
        o.me.reserve = reserve0 + 0.125;
        assert_eq!(crate::own::Layer::animal(&o, 1).reserve, reserve0 + 0.125);
        // The calls: each kind once per decision; another kind still goes.
        assert!(emit_own(&mut o, 0), "the first alarm goes");
        assert!(!emit_own(&mut o, 0), "a second alarm in the same decision is refused");
        assert!(emit_own(&mut o, 1), "the other kind is not refused by the first");
        assert!(!emit_own(&mut o, 1));
        // Nothing reached the frozen layer.
        assert!(fz.side.pressed().get(&id).is_none());
        assert!(fz.side.percepts().get(&id).is_none_or(|p| p.tick != 4242));
        assert!(fz.side.excursions().get(&id).is_none());
        assert_eq!(fz.animals[1].reserve, reserve0);
        assert!(fz.calls.is_empty());
        assert!(fz.last_call.is_empty());
        o.into_writes().expect("nothing bailed")
    };
    fauna.lane(|cx| apply_all(cx, vec![writes]));
    assert_eq!(fauna.side().pressed.get(&id), Some(&7));
    assert_eq!(fauna.side().percepts.get(&id).map(|p| p.tick), Some(4242));
    assert_eq!(fauna.side().excursions.get(&id).map(|e| e.since), Some(9));
    assert_eq!(fauna.animals()[1].reserve, reserve0 + 0.125);
    let kinds: Vec<(u64, u8)> = fauna.calls.iter().map(|c| (c.caller, c.kind)).collect();
    assert_eq!(kinds, vec![(id, 0), (id, 1)], "one event per kind, in the order made");
    assert_eq!(fauna.last_call.get(&(id, 0)), Some(&fauna.tick));
    assert_eq!(fauna.last_call.get(&(id, 1)), Some(&fauna.tick));
    // The cooldown now stands on the layer: a later decision in the same tick is refused.
    let fz = fauna.see();
    let mut later = Own::frozen(fz, 1);
    assert!(!emit_own(&mut later, 0), "the applied cooldown refuses it");
}

/// **Apply order: every body's own record first, then every claim, in body order and in the
/// order each body made them, each once.** Body 0 claims a write on body 1's record and
/// reads body 2's record from inside a claim; bodies 1 and 2 write their own records. Applied
/// body by body (own record, then that body's claims), body 1's write-back would undo body
/// 0's claim and the claim would read body 2 before its write landed.
#[test]
fn own_records_land_before_any_claim_and_claims_land_once_in_body_order() {
    let (_w, mut fauna) = three();
    let ids: Vec<u64> = fauna.animals().iter().map(|a| a.id).collect();
    let reserve1 = fauna.animals()[1].reserve;
    let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let writes = {
        let fz = fauna.see();
        let mut out = Vec::new();
        // Body 0: two claims, the first on body 1's record, the second reading body 2's.
        let mut o = Own::frozen(fz, 0);
        let (l, b1) = (Arc::clone(&log), ids[1]);
        o.claim(move |f| {
            let j = f.animals.iter().position(|a| a.id == b1).expect("body 1");
            f.animals[j].reserve += 0.25;
            l.lock().unwrap().push("0a".into());
        });
        let (l, b2) = (Arc::clone(&log), ids[2]);
        o.claim(move |f| {
            let j = f.animals.iter().position(|a| a.id == b2).expect("body 2");
            l.lock().unwrap().push(format!("0b saw {}", f.animals[j].pose.heading_rad));
        });
        out.push(o.into_writes().expect("body 0"));
        // Body 1: its own record and a claim.
        let mut o = Own::frozen(fz, 1);
        o.me.pose.heading_rad = 1.0;
        side!(o, pressed).insert(3);
        let l = Arc::clone(&log);
        o.claim(move |_| l.lock().unwrap().push("1a".into()));
        out.push(o.into_writes().expect("body 1"));
        // Body 2: its own record only, and a claim.
        let mut o = Own::frozen(fz, 2);
        o.me.pose.heading_rad = 2.5;
        let l = Arc::clone(&log);
        o.claim(move |_| l.lock().unwrap().push("2a".into()));
        out.push(o.into_writes().expect("body 2"));
        out
    };
    fauna.lane(|cx| apply_all(cx, writes));
    assert_eq!(fauna.animals()[1].reserve, reserve1 + 0.25, "body 0's claim on body 1 survives body 1's write-back, applied once");
    assert_eq!(fauna.animals()[1].pose.heading_rad, 1.0, "body 1's own write lands");
    assert_eq!(fauna.side().pressed.get(&ids[1]), Some(&3));
    assert_eq!(fauna.animals()[2].pose.heading_rad, 2.5);
    assert_eq!(*log.lock().unwrap(), vec!["0a".to_string(), "0b saw 2.5".into(), "1a".into(), "2a".into()]);
}

/// **A bailed decision leaves nothing behind, and its rerun on the live layer is the live
/// decision**: what the rule writes before reaching the live-only part, the live-only part
/// itself (which sees those writes and the other bodies' applied writes, the serial lane's
/// view), and what it writes after. Done the stage's way (frozen pass, apply, rerun the
/// bailed body live) and directly live on a twin, the layers save the same bytes, and each
/// write is there once. Catches a bail that is dropped (the partial writes would apply and
/// the live part never run) and a bailed body's claims applied as well as its rerun's.
#[test]
fn a_bailed_decision_is_dropped_whole_and_its_rerun_equals_the_live_decision() {
    let (_w, staged) = three();
    let (_w2, direct) = three();
    let ids: Vec<u64> = staged.animals().iter().map(|a| a.id).collect();
    let r1 = staged.animals()[1].reserve;
    let log: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    // Body 0's decision converts fully: its own heading.
    let body0 = |o: &mut Own<'_>| {
        o.me.pose.heading_rad = 0.75;
    };
    // Body 1's decision: own writes and a claim, then a rule still on `&mut Fauna`, then more.
    let body1 = {
        let log = Arc::clone(&log);
        let (b0, b2) = (ids[0], ids[2]);
        move |o: &mut Own<'_>| {
            o.me.reserve = r1 + 0.5;
            side!(o, pressed).insert(4);
            let l = Arc::clone(&log);
            o.claim(move |_| l.lock().unwrap().push("claim".into()));
            let me = o.id;
            let l = Arc::clone(&log);
            o.with_live(move |f| {
                let i = f.animals.iter().position(|a| a.id == me).unwrap();
                let j0 = f.animals.iter().position(|a| a.id == b0).unwrap();
                let j2 = f.animals.iter().position(|a| a.id == b2).unwrap();
                l.lock().unwrap().push(format!(
                    "live saw reserve {} pressed {:?} body0 heading {}",
                    f.animals[i].reserve - r1,
                    f.side.pressed.get(&me),
                    f.animals[j0].pose.heading_rad
                ));
                f.animals[j2].pose.heading_rad = 2.0;
            });
            o.me.pose.heading_rad = -0.5;
        }
    };
    // The stage's way.
    let mut staged = staged;
    let (w0, d1) = {
        let fz = staged.see();
        let mut o = Own::frozen(fz, 0);
        body0(&mut o);
        let w0 = o.into_writes();
        let mut o = Own::frozen(fz, 1);
        (body1.clone())(&mut o);
        (w0, o.into_writes())
    };
    assert!(d1.is_err(), "a decision that reached the live layer on a frozen base bails");
    assert!(log.lock().unwrap().is_empty(), "the live-only part did not run on the frozen base");
    staged.lane(|cx| apply_all(cx, vec![w0.expect("body 0 does not bail")]));
    assert_eq!(staged.animals()[1].reserve, r1, "nothing of the bailed decision landed");
    assert!(staged.side().pressed.get(&ids[1]).is_none());
    staged.lane(|cx| Own::run(cx, 1, body1.clone()));
    let staged_log = std::mem::take(&mut *log.lock().unwrap());
    // Directly live, in body order.
    let mut direct = direct;
    direct.lane(|cx| Own::run(cx, 0, body0));
    direct.lane(|cx| Own::run(cx, 1, body1));
    let direct_log = std::mem::take(&mut *log.lock().unwrap());
    // On a live base the writes made before the live part are applied first (own::Own::with_live),
    // the claim among them.
    let want = vec!["claim".to_string(), "live saw reserve 0.5 pressed Some(4) body0 heading 0.75".into()];
    assert_eq!(staged_log, want, "the rerun's live part sees its own writes and body 0's applied ones; its claim lands once");
    assert_eq!(direct_log, want);
    for f in [&staged, &direct] {
        assert_eq!(f.animals()[1].reserve, r1 + 0.5);
        assert_eq!(f.animals()[1].pose.heading_rad, -0.5, "the write after the live part lands");
        assert_eq!(f.animals()[2].pose.heading_rad, 2.0, "the live part's write lands");
        assert_eq!(f.side().pressed.get(&ids[1]), Some(&4));
    }
    assert!(staged.save() == direct.save(), "the staged and the live decisions leave the same layer");
}

/// **Same-tick calls from several bodies land in body order, each body's cooldown its own**:
/// two bodies both call in one frozen pass (neither sees the other's call or cooldown), the
/// buffer holds their events in body order, and each body's cooldown is set.
#[test]
fn same_tick_calls_of_several_bodies_land_in_body_order() {
    let (_w, mut fauna) = three();
    let ids: Vec<u64> = fauna.animals().iter().map(|a| a.id).collect();
    let writes: Vec<_> = {
        let fz = fauna.see();
        // Decided in reverse (as threads may finish), collected in body order as the stage does.
        let mut got: Vec<(usize, crate::own::Writes)> = [2usize, 0, 1]
            .into_iter()
            .map(|i| {
                let mut o = Own::frozen(fz, i);
                assert!(emit_own(&mut o, 0), "body {i}: another body's same-tick call does not cool this one");
                (i, o.into_writes().expect("no bail"))
            })
            .collect();
        got.sort_by_key(|g| g.0);
        got.into_iter().map(|g| g.1).collect()
    };
    fauna.lane(|cx| apply_all(cx, writes));
    let callers: Vec<u64> = fauna.calls.iter().map(|c| c.caller).collect();
    assert_eq!(callers, ids, "one event per body, in body order");
    for id in &ids {
        assert_eq!(fauna.last_call.get(&(*id, 0)), Some(&fauna.tick));
    }
}

// ---- The real stage: thread count, births' site queries ----

const SV: f64 = 0.25;
const SW: u32 = 40;
const SH: u32 = 16;
const SD: u32 = 12;
const SURFACE: u32 = 2;
const WALL_X: u32 = 30;

/// A plain with a rock wall at `WALL_X` covered by a latticevine on its west faces; a mixed
/// roster of 34 heuristic bodies, among them the lineages whose rules bail to the serial lane
/// (Veilhound pack, lanternjaw patrol, seedporter catch) and bellwings at the vine with a
/// zero surplus hold, so births' site queries run for many parents (more than one job's worth
/// at four threads).
fn stage_scene() -> (World, Flora, Fauna) {
    let mut world = World::empty(VoxelConfig {
        width: SW,
        height: SH,
        depth: SD,
        voxel_m: SV,
        seed: 11,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..SD {
        for x in 0..i64::from(SW) {
            for y in 1..=SURFACE {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in SURFACE + 1..=SURFACE + 8 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let first = Face::new(WALL_X, SURFACE + 1, 0, FaceDir::NegX);
    let vine = flora
        .seed_vine(&world, VineSeed { root: Site { x: WALL_X - 1, y: SURFACE, z: 0 }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine");
    for z in 0..SD {
        for y in SURFACE + 1..=SURFACE + 8 {
            let f = Face::new(WALL_X, y, z, FaceDir::NegX);
            if f != first {
                flora.cover_face(&world, vine, f, 1.0);
            }
        }
    }
    let mut config = crate::larva::insect_config();
    for f in Founder::ALL {
        config.founders[f.index()].active = crate::Activity::Always;
    }
    config.founders[Founder::Bellwing.index()].core.reproduction.surplus_share = 0.0;
    // The vine is the site query under test: the shipped share lays on crowns only (BW-CROWNS).
    if let Some(t) = config.founders[Founder::Bellwing.index()].larva.as_mut() {
        t.vaulttree_share = 0.0;
    }
    let mut fauna = Fauna::new(config);
    let mut put = |f: Founder, x: i64, z: u32, full: bool| {
        let stores = if full { StartingStores { body: 1.0, reserve: 1.0 } } else { StartingStores { body: 0.8, reserve: 0.6 } };
        assert!(
            fauna.apply(&world, Command::IntroduceFounder { x, z, founder: f, stores, heading_rad: 0.4 * x as f64 }),
            "fixture: introduce {}",
            f.name()
        );
    };
    for k in 0..6u32 {
        put(Founder::Browser, 3 + 3 * i64::from(k), 2 + k, false);
    }
    for k in 0..3u32 {
        put(Founder::Chorister, 6 + 4 * i64::from(k), 8 + k % 2, false);
    }
    put(Founder::Lanternjaw, 12, 5, false);
    put(Founder::Lanternjaw, 20, 6, false);
    for k in 0..3u32 {
        put(Founder::Seedporter, 10 + 5 * i64::from(k), 1 + 3 * k, false);
    }
    put(Founder::Loftstrider, 4, 9, false);
    for k in 0..19u32 {
        put(Founder::Bellwing, i64::from(WALL_X) - 4 - i64::from(k % 3), 2 + k % (SD - 4), true);
    }
    // Two in three bellwings perched on the ground face against the vine wall (their discs
    // may touch it), within a mouth's reach of its faces.
    let bw: Vec<usize> = (0..fauna.animals().len()).filter(|&i| fauna.animals()[i].founder == Some(Founder::Bellwing)).collect();
    for (k, &i) in bw.iter().enumerate() {
        if k % 3 != 0 {
            to_wall(&mut fauna, i);
        }
    }
    let teachers = fauna.config.teachers;
    let ids: Vec<(u64, Founder)> = fauna.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    assert!(ids.len() >= 34, "fixture: {} bodies", ids.len());
    for (id, f) in ids {
        assert!(fauna.set_controller(id, crate::heuristic(f, teachers)));
    }
    (world, flora, fauna)
}

/// Body `i` perched on the ground face of the column before the vine wall, its middle at
/// that column's centre.
fn to_wall(fauna: &mut Fauna, i: usize) {
    let mut a = fauna.body_mut(fauna.animals()[i].id);
    a.site.x = WALL_X - 1;
    a.pose.x = (f64::from(WALL_X) - 0.5) * SV;
    let site = a.site;
    crate::flight::perch_on_face(&mut a, site);
}

/// **One thread and four give the same world** through the controller stage (the parallel
/// write side, its serial lane) and births (site queries on the pool): the animal layer's
/// save and the plant layer's state are equal after every tick. At both counts the write side
/// splits into several jobs, and the Veilhound, lanternjaw and seedporter decisions bail to
/// the serial lane on their due ticks (seen with a probe while writing this), so a thread-count
/// dependence in job order, rerun indexing or site-query alignment shows here.
#[test]
fn one_thread_and_four_step_to_the_same_bytes() {
    let (world, mut flora_1, mut fauna_1) = stage_scene();
    let (_, mut flora_4, mut fauna_4) = stage_scene();
    assert!(fauna_1.save() == fauna_4.save(), "fixture: twins");
    for tick in 0..24 {
        fauna_1.step_with(&world, &mut flora_1, 1);
        fauna_4.step_with(&world, &mut flora_4, 4);
        assert!(fauna_1.save() == fauna_4.save(), "tick {tick}: the animal layers differ at 1 and 4 threads");
        assert_eq!(
            format!("{:?} {:?}", flora_1.view().cover.faces(), flora_1.view().stands),
            format!("{:?} {:?}", flora_4.view().cover.faces(), flora_4.view().stands),
            "tick {tick}: the plant layers differ"
        );
    }
    // Not vacuous: two query jobs' worth of parents, and the queries found vine sites.
    assert!(fauna_1.animals().len() >= 32, "fewer than two query jobs' parents remain");
    assert!(
        fauna_1.animals().iter().any(|a| a.founder == Some(Founder::Bellwing) && a.reproduction.given > 0.0),
        "no bellwing laid on the vine"
    );
}

/// **A births site query on the frozen layer answers as the inline query does** on the same
/// layer: a vine nester's egg site and a larva layer's host, for bellwings at the vine and
/// away from it. The open air is warmed first (the births pass does that), so no frozen query
/// bails; with it warm, a frozen query that bails or answers differently is a defect.
#[test]
fn a_births_site_query_on_the_frozen_layer_matches_the_inline_query() {
    let (world, flora, mut fauna) = stage_scene();
    let view = world.view();
    // Two in three bellwings are at the vine wall (`stage_scene`), the rest a few columns off.
    let bw: Vec<usize> = (0..fauna.animals().len()).filter(|&i| fauna.animals()[i].founder == Some(Founder::Bellwing)).collect();
    let phys = *fauna.config.founder(Founder::Bellwing);
    let flight = phys.flight.expect("a bellwing flies");
    let _ = fauna.open_air(&view, &flight);
    let body_min = crate::body::effective_config(&fauna.config, &fauna.animals()[bw[0]]).body_min;
    let inline: Vec<_> = bw
        .iter()
        .map(|&i| (crate::step::vine_egg_site(&mut fauna, i, &view, &flora, body_min), crate::step::larva_goal(&mut fauna, i, &view, &flora)))
        .collect();
    let fz = fauna.see();
    for (k, &i) in bw.iter().enumerate() {
        let mut o = Own::frozen(fz, i);
        let site = crate::step::vine_egg_site(&mut o, i, &view, &flora, body_min);
        let goal = crate::step::larva_goal(&mut o, i, &view, &flora);
        assert!(!o.bailed(), "bellwing {i}: a warm frozen query does not bail");
        assert_eq!((site, goal), inline[k], "bellwing {i}: frozen and inline queries differ");
    }
    assert!(inline.iter().any(|q| q.0.is_some()), "fixture: some bellwing has a vine egg site");
    assert!(inline.iter().any(|q| q.0.is_none()), "fixture: some bellwing has none");
}
