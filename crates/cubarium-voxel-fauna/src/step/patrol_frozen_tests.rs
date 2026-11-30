//! **PATROL-FROZEN: the lanternjaw's patrol decides on the frozen view** (SIM-SCOPE A-3).
//!
//! The law: a patrol decided on a frozen base (`Own::frozen`, the controller stage's parallel
//! pass, its caches warmed as `step::controllers::warm` warms them) does not bail, answers as
//! the patrol run on the live layer (`hunt::steer` on a lane, the serial lane's old rule), and
//! once its writes are applied leaves the same body, percept record, ledger and route-field
//! statistics. Checked through each branch the patrol takes (fed, a carcass at its mouth or in
//! reach, a prey in sight, a prey's tremor, a wait on its patch, the choice of the next patch
//! and the walk to it), on the route rule and off it.
//!
//! Where a cache can go stale: a route graph warmed before a terrain edit, or carcass faces
//! listed on an earlier tick, bail the frozen decision (it is then decided on the live layer)
//! rather than answer from the stale cache; the terrain sky of the lure's face is read fresh on
//! a cache miss or a stale version and cached by a claim, as the live read caches it.
//! A real tick at one thread and at four gives the same bodies and ledger.

use crate::step::predation_fixture::*;
use crate::{Actions, Activity, Fauna, FaunaConfig, Founder, HuntConfig, HuntMemory, HuntMode, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{Carcass, Deposit, DepositKind, Flora, FloraConfig, Site};

const LJ: Founder = Founder::Lanternjaw;

fn config(hunt: HuntConfig) -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.hunt = hunt;
    c
}

/// Every patrol knob at its default but the draw to explore (so a choice is the best patch).
fn hunt(reachable_only: bool) -> HuntConfig {
    HuntConfig { patrol: true, patrol_explore: 0.0, reachable_only, attack_explore: 1.0, attack_prior_s: 1e9, ..HuntConfig::default() }
}

fn patroller(fauna: &mut Fauna, world: &World, x: f64, z: f64, heading: f64, stores: StartingStores) -> u64 {
    let id = introduce(fauna, world, LJ, stores);
    place(fauna, id, x, z, heading);
    let teachers = fauna.config.teachers;
    fauna.controllers.set(id, crate::controller::heuristic(LJ, teachers));
    id
}

fn litter_at(flora: &mut Flora, x_m: f64, z_m: f64) {
    let (cx, cz) = ((x_m / VOXEL_M).round() as u32, (z_m / VOXEL_M).round() as u32);
    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert!(flora.deposit(
            Site { x: cx + dx - 1, y: SURFACE_Y, z: cz + dz - 1 },
            Deposit { kind: DepositKind::Litter, organic: 1.0, mineral: 0.02, energy: 2.0 },
        ));
    }
}

/// A kill's carcass on the face under `(x_m, z_m)`, as `kill` lays it.
fn carcass_at(flora: &mut Flora, x_m: f64, z_m: f64) {
    let site = Site { x: (x_m / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z_m / VOXEL_M).floor() as u32 };
    assert!(flora.deposit(site, Deposit { kind: DepositKind::Carrion, organic: 0.5, mineral: 0.025, energy: 1.0 }));
    assert!(flora.lay_carcass(site, Carcass { lineage: Founder::Blind.index() as u8, heading_rad: 0.0, organic: 0.5 }));
}

/// The branches of the patrol, each a scene: the hunter's id.
#[derive(Clone, Copy, Debug)]
enum Case {
    Fed,
    CarcassAtMouth,
    CarcassInReach,
    PreyInSight,
    Tremor,
    Waiting,
    Choosing,
    Walking,
}

const CASES: [Case; 8] = [Case::Fed, Case::CarcassAtMouth, Case::CarcassInReach, Case::PreyInSight, Case::Tremor, Case::Waiting, Case::Choosing, Case::Walking];

fn scene(case: Case, reachable_only: bool) -> (World, Flora, Fauna, u64) {
    let world = clock_off(53);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config(hunt(reachable_only)));
    // Litter on both sides, so a choice has patches to weigh.
    litter_at(&mut flora, 1.5, LANE_Z);
    litter_at(&mut flora, 9.5, LANE_Z);
    let young = StartingStores { body: 0.6, reserve: 0.6 };
    let lj = patroller(&mut fauna, &world, 5.0, LANE_Z, EAST, if matches!(case, Case::PreyInSight | Case::Tremor) { young } else { HUNTING });
    // Hungry: its eating latch on (the stage sets it from its stores before it decides).
    fauna.body_mut(lj).eating = true;
    match case {
        Case::Fed => fauna.body_mut(lj).eating = false,
        Case::CarcassAtMouth => {
            // On a column its mouth covers, standing as it is.
            let a = animal(&fauna, lj);
            let body = fauna.config.founder(LJ).body_at(a.body);
            let (x, z) = crate::body::mouth_columns(&world.view(), &a.pose, &body)[0];
            carcass_at(&mut flora, (x as f64 + 0.5) * VOXEL_M, (f64::from(z) + 0.5) * VOXEL_M);
        }
        Case::CarcassInReach => carcass_at(&mut flora, 7.0, LANE_Z),
        Case::PreyInSight | Case::Tremor => {
            // A small juvenile grazer (inside a young hunter's window): ahead and left, in
            // sight; or behind and left, out of sight, walking.
            let prey = introduce(&mut fauna, &world, Founder::Browser, StartingStores { body: 0.2, reserve: 1.0 });
            let (x, heading) = if matches!(case, Case::PreyInSight) { (6.3, WEST) } else { (4.4, WEST) };
            place(&mut fauna, prey, x, LANE_Z + 0.6, heading);
            drive(&mut fauna, prey, 0.0, false);
            if matches!(case, Case::Tremor) {
                let mut p = fauna.body_mut(prey);
                p.speed_m_s = 0.4;
                p.still_ticks = 0;
            }
        }
        Case::Waiting => fauna.body_mut(lj).hunt = HuntMemory { mode: HuntMode::Wait, patch: (5.0, LANE_Z), samples: 1, ..HuntMemory::default() },
        Case::Choosing => fauna.body_mut(lj).hunt = HuntMemory { mode: HuntMode::Idle, ..HuntMemory::default() },
        Case::Walking => fauna.body_mut(lj).hunt = HuntMemory { mode: HuntMode::Travel, patch: (9.5, LANE_Z), samples: 1, ..HuntMemory::default() },
    }
    (world, flora, fauna, lj)
}

/// The stage's warm-up for a due lanternjaw (`step::controllers::warm`): its lineage's route
/// graph and this tick's carcass faces.
fn warm(fauna: &mut Fauna, world: &World, flora: &Flora) {
    let (view, fv) = (world.view(), flora.view());
    fauna.core_mut().warm_routes(&view, &[LJ]);
    let _ = fauna.core_mut().carcass_sites(&fv);
}

/// The patrol of body `lj` decided on the frozen view: its answer, whether it bailed, and its
/// writes (when it did not).
fn frozen(fauna: &Fauna, world: &World, flora: &Flora, lj: u64) -> (Option<(Actions, f64)>, Option<crate::own::Writes>) {
    let (view, fv) = (world.view(), flora.view());
    let i = fauna.animals().iter().position(|a| a.id == lj).expect("alive");
    let mut o = crate::own::Own::frozen(fauna.see(), i);
    let go = crate::hunt::steer(&mut o, i, &view, &fv, None);
    let bailed = o.bailed();
    (go, if bailed { None } else { o.into_writes().ok() })
}

/// The law on one scene: the frozen patrol does not bail and equals the live one, answer and
/// every write. The answer.
fn frozen_equals_live(world: &World, flora: &Flora, mut fauna: Fauna, lj: u64, what: &str) -> (Option<(Actions, f64)>, Fauna) {
    warm(&mut fauna, world, flora);
    let mut live = fauna.clone();
    let (go, writes) = frozen(&fauna, world, flora, lj);
    let writes = writes.unwrap_or_else(|| panic!("{what}: a warm frozen patrol bailed"));
    let i = fauna.animals().iter().position(|a| a.id == lj).expect("alive");
    let (view, fv) = (world.view(), flora.view());
    let lane = live.lane(|cx| crate::hunt::steer(cx, i, &view, &fv, None));
    assert_eq!(format!("{go:?}"), format!("{lane:?}"), "{what}: the frozen and live answers differ");
    fauna.lane(|cx| crate::own::apply_all(cx, vec![writes]));
    assert_eq!(fauna.animals(), live.animals(), "{what}: the bodies differ");
    assert_eq!(fauna.side().percepts.get(&lj), live.side().percepts.get(&lj), "{what}: the record differs");
    assert_eq!(format!("{:?}", fauna.side().hunt_paths.get(&lj)), format!("{:?}", live.side().hunt_paths.get(&lj)), "{what}: the hunter's route field differs");
    assert_eq!(fauna.ledger, live.ledger, "{what}: the ledger differs");
    assert_eq!(fauna.route_stats.hunt_fields, live.route_stats.hunt_fields, "{what}: the route-field statistics differ");
    (go, fauna)
}

/// Every branch, on the route rule and off it: the frozen patrol equals the live one. Each
/// scene is checked to be the branch it names, by the answer and the books it leaves.
#[test]
fn the_frozen_patrol_answers_and_writes_as_the_live_one_in_every_branch() {
    for reachable_only in [true, false] {
        for case in CASES {
            let what = format!("{case:?}, reachable_only {reachable_only}");
            let (world, flora, fauna, lj) = scene(case, reachable_only);
            let before = fauna.ledger;
            let (go, after) = frozen_equals_live(&world, &flora, fauna, lj, &what);
            let (act, _) = go.unwrap_or_else(|| panic!("{what}: the patrol answers"));
            let m = animal(&after, lj).hunt;
            let l = after.ledger;
            match case {
                Case::Fed => assert_eq!((act, m.mode), (Actions { forward: 0.0, turn: 0.0, feed: 0.0 }, HuntMode::Idle), "{what}: fed, it stands"),
                Case::CarcassAtMouth => {
                    assert_eq!(l.hunt_meal_eat_samples, before.hunt_meal_eat_samples + 1, "{what}: it eats at its mouth");
                    assert_eq!(act.feed, 1.0, "{what}");
                }
                Case::CarcassInReach => {
                    assert_eq!(l.hunt_meal_walk_samples, before.hunt_meal_walk_samples + 1, "{what}: it walks to the carcass");
                    assert_eq!(m.mode, HuntMode::Meal, "{what}");
                }
                Case::PreyInSight => {
                    assert_eq!(l.hunt_engaged_samples, before.hunt_engaged_samples + 1, "{what}: it engages the prey it sees");
                    assert!(act.turn < 0.0 && act.feed == 1.0, "{what}: faced left, jaw ready ({act:?})");
                    assert_ne!(l.funnel, before.funnel, "{what}: the approach is counted");
                }
                Case::Tremor => {
                    assert_eq!(l.hunt_engaged_samples, before.hunt_engaged_samples + 1, "{what}: it turns to the tremor");
                    assert_eq!((act.forward, act.turn), (0.0, -1.0), "{what}: toward its left ({act:?})");
                }
                Case::Waiting => {
                    assert_eq!(l.hunt_wait_samples, before.hunt_wait_samples + 1, "{what}: it waits on its patch");
                    assert_eq!((m.mode, m.samples), (HuntMode::Wait, 2), "{what}");
                }
                Case::Choosing => {
                    assert_eq!(l.hunt_chosen, before.hunt_chosen + 1, "{what}: it chooses a patch");
                    assert_eq!(m.mode, HuntMode::Travel, "{what}");
                    assert_eq!(m.patch_face.is_some(), reachable_only, "{what}: the face it walks to, on the route rule");
                }
                Case::Walking => {
                    assert_eq!(l.hunt_travel_samples, before.hunt_travel_samples + 1, "{what}: it walks on");
                    assert_eq!((m.mode, m.samples), (HuntMode::Travel, 2), "{what}");
                }
            }
        }
    }
}

/// A route graph warmed before the terrain changed is stale: the frozen patrol that needs it
/// bails (the serial lane then decides it on the live layer) instead of reading it; warmed
/// again on the new terrain, it decides and equals the live one.
#[test]
fn a_route_graph_stale_after_a_terrain_edit_bails_and_a_fresh_one_does_not() {
    let (mut world, flora, mut fauna, lj) = scene(Case::Choosing, true);
    assert!(world.view().solid_cache_key().is_some(), "fixture: the route graph is cached by terrain");
    warm(&mut fauna, &world, &flora);
    assert!(frozen(&fauna, &world, &flora, lj).1.is_some(), "fixture: warm, it decides");
    // A rock on the far patch's column.
    let (x, z) = ((9.5 / VOXEL_M) as i64, (LANE_Z / VOXEL_M) as u32);
    world.apply(WorldCommand::SetMaterial { x, y: SURFACE_Y + 1, z, material: Material::Rock });
    let (_, writes) = frozen(&fauna, &world, &flora, lj);
    assert!(writes.is_none(), "a route graph of the old terrain bails the frozen patrol");
    frozen_equals_live(&world, &flora, fauna, lj, "warmed on the new terrain");
}

/// The carcass faces are listed for one tick: on the next tick, not yet listed, the frozen
/// meal step bails rather than read the old list.
#[test]
fn carcass_faces_of_an_earlier_tick_bail_the_frozen_meal_step() {
    let (world, flora, mut fauna, lj) = scene(Case::CarcassInReach, true);
    warm(&mut fauna, &world, &flora);
    assert!(frozen(&fauna, &world, &flora, lj).1.is_some(), "fixture: warm, it decides");
    fauna.tick += 1;
    // The route graph brought up for the new tick; the carcass faces not.
    fauna.core_mut().warm_routes(&world.view(), &[LJ]);
    assert!(frozen(&fauna, &world, &flora, lj).1.is_none(), "an earlier tick's carcass faces bail it");
    warm(&mut fauna, &world, &flora);
    assert!(frozen(&fauna, &world, &flora, lj).1.is_some(), "listed for this tick, it decides");
}

/// The lure's terrain sky (`face_sky_own`): on a frozen base the cached value under this terrain
/// version, else a fresh read, which a claim caches under the version (dropping the faces of an
/// older one); the live base's own read gives the same.
#[test]
fn the_lure_face_sky_on_the_frozen_view_reads_fresh_and_caches_by_claim() {
    let (world, _flora, mut fauna, lj) = scene(Case::Waiting, true);
    let view = world.view();
    let i = fauna.animals().iter().position(|a| a.id == lj).expect("alive");
    let (x, y, z) = (20, SURFACE_Y + 1, 6);
    let sky = view.sky_visibility(x, y, z);
    let version = view.terrain_version;
    // A stale cache: an older version holding a wrong value for this face and another face.
    let stale = version.wrapping_add(1);
    fauna.core_mut().face_sky = (Some(stale), [((x, y, z), sky + 0.5), ((1, y, 1), 0.25)].into_iter().collect());
    let (got, writes) = {
        let mut o = crate::own::Own::frozen(fauna.see(), i);
        let got = super::face_sky_own(&mut o, &view, x, y, z);
        (got, o.into_writes().expect("no bail"))
    };
    assert_eq!(got, sky, "a stale version is not read");
    fauna.lane(|cx| crate::own::apply_all(cx, vec![writes]));
    let expect: rustc_hash::FxHashMap<(i64, u32, u32), f64> = [((x, y, z), sky)].into_iter().collect();
    assert_eq!(fauna.face_sky, (Some(version), expect.clone()), "the claim caches it under this version alone");
    // Cached now: a frozen read takes the cache (a planted value shows it), and claims nothing.
    fauna.core_mut().face_sky.1.insert((x, y, z), 0.125);
    let mut o = crate::own::Own::frozen(fauna.see(), i);
    assert_eq!(super::face_sky_own(&mut o, &view, x, y, z), 0.125, "a current cache is read");
    assert!(o.claims.is_empty(), "and nothing is claimed");
    drop(o);
    // The live base reads through the layer's own cache.
    fauna.core_mut().face_sky.1.insert((x, y, z), sky);
    let live = fauna.lane(|cx| crate::own::Own::run(cx, i, |o| super::face_sky_own(o, &view, x, y, z)));
    assert_eq!(live, sky);
}

/// Several lanternjaws patrolling at night (lures lit, so the lure's face sky is read) among
/// prey, litter and a carcass: stepped at one thread and at four, the same bodies, records and
/// ledger, tick by tick.
#[test]
fn a_patrolling_world_steps_the_same_at_one_thread_and_at_four() {
    let build = || {
        let world = at_hour(0.0, 61);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(config(hunt(true)));
        litter_at(&mut flora, 1.5, LANE_Z);
        litter_at(&mut flora, 9.5, LANE_Z);
        carcass_at(&mut flora, 3.0, 2.5);
        for (k, x) in [2.0, 5.0, 7.5, 10.0].into_iter().enumerate() {
            let lj = patroller(&mut fauna, &world, x, LANE_Z + 0.2 * k as f64, if k % 2 == 0 { EAST } else { WEST }, HUNTING);
            if k == 3 {
                fauna.body_mut(lj).eating = false;
            }
        }
        for x in [4.0, 8.5] {
            let prey = introduce(&mut fauna, &world, Founder::Blind, StartingStores { body: 0.3, reserve: 1.0 });
            place(&mut fauna, prey, x, LANE_Z + 0.5, WEST);
            drive(&mut fauna, prey, 0.5, false);
        }
        (world, flora, fauna)
    };
    let (world, mut flora1, mut one) = build();
    let (_, mut flora4, mut four) = build();
    for t in 0..60 {
        one.step_with(&world, &mut flora1, 1);
        four.step_with(&world, &mut flora4, 4);
        assert_eq!(one.animals(), four.animals(), "tick {t}: the bodies differ");
        assert_eq!(one.ledger, four.ledger, "tick {t}: the ledger differs");
    }
    assert!(one.ledger.hunt_wait_samples + one.ledger.hunt_travel_samples + one.ledger.hunt_engaged_samples > 0, "fixture: they patrolled");
    assert_eq!(one.side().percepts, four.side().percepts, "the records differ");
}

/// A due lanternjaw on patrol is decided in the parallel pass: the serial lane decides no one
/// (run alone with `--features profile`: the counters are process-global).
#[cfg(feature = "profile")]
#[test]
fn a_due_patrolling_lanternjaw_is_not_decided_again_serially() {
    use cubarium_voxel::profile::rules::{Rule, read};
    let (world, mut flora, mut fauna, _) = scene(Case::Choosing, true);
    let (patrol, serial) = (read(Rule::Patrol)[1], read(Rule::Serial)[1]);
    for _ in 0..20 {
        fauna.step_with(&world, &mut flora, 2);
    }
    assert!(read(Rule::Patrol)[1] > patrol, "fixture: the patrol ran");
    assert_eq!(read(Rule::Serial)[1], serial, "a due lanternjaw was decided again in the serial lane");
}
