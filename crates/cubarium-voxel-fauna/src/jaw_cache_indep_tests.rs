//! **JAW-CACHE, independent tests**: the lanternjaw's memory of the flowers its ambush proved
//! out of reach ([`AmbushMemo`], the session side kind `ambush_memo`). Mounted in `hunt`.
//!
//! The law (the package brief): the ambush decides as a whole-field proof would, every time;
//! a remembered "out of reach" is used only while the route graph, the start node, the step
//! budget, the candidate rule and the flower are unchanged; the memory is session state, so a
//! save and load (which drops it) changes nothing; it leaves with its body; and it does not
//! make the world depend on the lane a decision ran on, a bail, or the thread count.
//!
//! Expectations are hand-worked on a plain with one flower (how many steps the walk to it
//! takes, with and without a wall across the plain), or the reference path's: the patrol
//! forced through the live layer (`patrol_switch::LIVE`), the world never saved. Never the
//! code's own output. `patrol_switch` and its counters are process-global: run under nextest
//! (one test per process), as `step::patrol_frozen_indep_tests` does.

use super::*;
use crate::light::{Beacon, BeaconKind};
use crate::step::patrol_switch::{FROZEN_KEPT, LIVE};
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig};
use std::sync::atomic::Ordering;

const LJ: Founder = Founder::Lanternjaw;

// ------------------------------------------------------------------ the plain with one flower

/// A soil plain 48 columns around the ring (12 m) and 12 deep at 0.25 m, its support faces at
/// `y = 2`. The lanternjaw stands on column 8 of row 6, the flower over column 24 of the same
/// row: 16 columns east, 32 west round the ring. With the ambush radius two columns
/// (0.5 m), its nearest candidate node is about 14 steps east and about 30 west.
const V: f64 = 0.25;
const W: u32 = 48;
const D: u32 = 12;
const H: u32 = 8;
const SURFACE_Y: u32 = 2;
const ROW: u32 = 6;
const JAW_COL: u32 = 8;
const FLOWER_COL: u32 = 24;
const RADIUS_M: f64 = 0.5;
/// A rock wall two columns thick across the whole plain, floor to ceiling, between the two.
const WALL_COLS: [i64; 2] = [15, 16];
/// Out of reach east and west: under 14.
const FEW: u32 = 6;
/// Reaches it east (about 14) but not west round the wall (about 30).
const SOME: u32 = 22;

fn col_m(c: u32) -> f64 {
    (f64::from(c) + 0.5) * V
}

fn wall(w: &mut World, material: Material) {
    for z in 0..D {
        for y in SURFACE_Y + 1..H {
            for x in WALL_COLS {
                w.apply(WorldCommand::SetMaterial { x, y, z, material });
            }
        }
    }
}

struct Plain {
    world: World,
    flora: Flora,
    fauna: Fauna,
    id: u64,
    flower: Beacon,
}

/// The step budget set to exactly `steps` (`reach_steps`: cruise speed × give-up time, in
/// voxels, floored).
fn set_steps(f: &mut Fauna, steps: u32) {
    let cruise = f.config.manifest(LJ).cruise_m_per_s;
    f.config_mut().hunt.patrol_give_up_s = (f64::from(steps) + 0.5) * V / cruise;
    assert_eq!(f.lane(|cx| reach_steps(&*cx, LJ, V)), steps, "fixture: the step budget");
}

/// The lanternjaw stood on column `col` of [`ROW`].
fn stand(f: &mut Fauna, id: u64, col: u32) {
    let mut a = f.body_mut(id);
    a.pose.x = col_m(col);
    a.pose.z = col_m(ROW);
    a.site.x = col;
    a.site.z = ROW;
}

fn plain(with_wall: bool, steps: u32) -> Plain {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed: 3,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    if with_wall {
        wall(&mut world, Material::Rock);
    }
    let flora = Flora::new(FloraConfig::default());
    let mut c = FaunaConfig::default();
    c.hunt.reachable_only = true;
    c.hunt.cue_scan_m = 8.0;
    c.founders[LJ.index()].flower_ambush_m = RADIUS_M;
    c.founders[Founder::Bellwing.index()].senses.light_m = 1.0;
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    set_steps(&mut fauna, steps);
    assert!(fauna.apply(&world, Command::IntroduceFounder { x: i64::from(JAW_COL), z: ROW, founder: LJ, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let id = fauna.animals().last().expect("introduced").id;
    stand(&mut fauna, id, JAW_COL);
    // The flower at the nodes' standing height, so every node within the radius is a candidate.
    let flower = Beacon { kind: BeaconKind::Flower, x: col_m(FLOWER_COL), z: col_m(ROW), y_m: crate::surface_m(SURFACE_Y, V), sky: 1.0, power: 1.0, moving: false, body: 0 };
    fauna.beacons.fixed(&world.view(), &flora.view(), vec![flower]);
    Plain { world, flora, fauna, id, flower }
}

/// The lanternjaw's flower ambush, decided in the serial lane (`Own::run`), as the step's
/// serial redo decides it.
fn decide(p: &mut Plain) -> Option<Actions> {
    let view = p.world.view();
    let id = p.id;
    p.fauna.lane(|cx| {
        let i = cx.animals.iter().position(|a| a.id == id).expect("the lanternjaw");
        crate::own::Own::run(cx, i, |o| flower_ambush(o, i, &view))
    })
}

fn memo(f: &Fauna, id: u64) -> Option<AmbushMemo> {
    f.side().ambush_memo.get(&id).cloned()
}

fn holds(f: &Fauna, id: u64, flower: &Beacon) -> bool {
    memo(f, id).is_some_and(|m| m.dead.contains(&flower_at(flower)))
}

/// Two decisions before the change: neither goes anywhere (the one flower is out of reach),
/// the first remembers it, and the second decides under the same key (so off the memory).
fn out_of_reach_and_remembered(p: &mut Plain, what: &str) {
    assert!(decide(p).is_none(), "{what}: before the change the flower is out of reach");
    let first = memo(&p.fauna, p.id).expect("the proof of none is remembered");
    assert!(first.dead.contains(&flower_at(&p.flower)), "{what}: the flower is the one remembered");
    assert!(decide(p).is_none(), "{what}: still out of reach");
    let second = memo(&p.fauna, p.id).expect("still remembered");
    assert!(second.key.same(&first.key), "{what}: fixture: the second decision ran under the same key (the graph cached, the body still), so off the memory");
    assert!(p.fauna.sides_agree(), "{what}: the components hold the table's entries");
}

/// The decision after the change goes to the flower: a travel to a node within the ambush
/// radius of it. And it is the decision of the same layer with every memory dropped.
fn goes_to_the_flower(p: &mut Plain, what: &str) {
    let id = p.id;
    let mut fresh = p.fauna.clone();
    fresh.side_mut(|t| {
        t.ambush_memo.remove(&id);
    });
    let mut fresh = Plain { world: p.world.clone(), flora: p.flora.clone(), fauna: fresh, id: p.id, flower: p.flower };
    let got = decide(p);
    let want = decide(&mut fresh);
    assert!(got.is_some(), "{what}: the flower is in reach now: the ambush acts");
    let a = *p.fauna.view().animal(p.id).expect("alive");
    assert_eq!(a.hunt.mode, HuntMode::Travel, "{what}: it travels");
    let d = (a.hunt.patch.0 - p.flower.x).hypot(a.hunt.patch.1 - p.flower.z);
    assert!(d <= RADIUS_M + 1e-9, "{what}: to a node within the radius of the flower ({d} m from it)");
    assert_eq!(format!("{got:?}"), format!("{want:?}"), "{what}: the decision with no memory");
    assert_eq!(format!("{:?}", a.hunt), format!("{:?}", fresh.fauna.view().animal(p.id).unwrap().hunt), "{what}: the hunt record with no memory");
    assert!(p.fauna.sides_agree(), "{what}: the components hold the table's entries");
}

/// **A terrain edit that opens the way is seen**: a wall across the plain keeps the flower out
/// of a 22-step walk (east is walled, west is 30 steps); the wall taken down, the route graph
/// is rebuilt and the next decision walks to the flower. A memory keyed without the graph
/// would hold the old "out of reach".
#[test]
fn a_terrain_edit_that_opens_the_way_is_seen_by_the_next_decision() {
    let mut p = plain(true, SOME);
    out_of_reach_and_remembered(&mut p, "walled");
    wall(&mut p.world, Material::Air);
    p.world.step();
    goes_to_the_flower(&mut p, "the wall down");
}

/// **A larger step budget is seen**: out of a 6-step walk, then the budget raised to 22 (the
/// give-up time, a config knob) and the next decision walks to the flower.
#[test]
fn a_larger_step_budget_is_seen_by_the_next_decision() {
    let mut p = plain(false, FEW);
    out_of_reach_and_remembered(&mut p, "6 steps");
    set_steps(&mut p.fauna, SOME);
    goes_to_the_flower(&mut p, "22 steps");
}

/// **A body that moves within reach is seen**: out of a 6-step walk from column 8, then the
/// body stood on column 19 (five columns from the flower, three from its nearest candidate,
/// outside the radius so it does not simply wait) and the next decision walks to it.
#[test]
fn a_body_moved_within_reach_is_seen_by_the_next_decision() {
    let mut p = plain(false, FEW);
    out_of_reach_and_remembered(&mut p, "from column 8");
    stand(&mut p.fauna, p.id, FLOWER_COL - 5);
    goes_to_the_flower(&mut p, "from column 19");
}

/// **A bailed frozen decision's memory write is marked for the rollback**: the wall taken down
/// and the route graph not warmed, the lanternjaw's decision on its own component
/// (`Own::over`, the parallel pass's) finds the graph cold and bails, but runs on with the
/// stale walled graph and remembers the flower as out of reach under it. That write sits in
/// the component itself; the stage puts the component back as the table has it for the kinds
/// the decision marked touched (`controllers.rs`, `sides.refresh(.., touched)`), so the memory
/// kind must be among them, or the abandoned attempt's stale memory would outlive the bail.
/// The serial redo then walks to the flower.
#[test]
fn a_bailed_frozen_decision_marks_its_memory_write_for_the_rollback() {
    let mut p = plain(true, SOME);
    p.fauna.warm_routes(&p.world.view(), &[LJ]);
    assert!(memo(&p.fauna, p.id).is_none(), "fixture: no memory yet");
    wall(&mut p.world, Material::Air);
    p.world.step();
    let view = p.world.view();
    let ids = [p.id];
    let got = p.fauna.with_bodies(|core, bodies| {
        bodies.each_lent(core, 1, &ids, |fz, id, me, sides, out| {
            let i = fz.animals.iter().position(|a| a.id == id).expect("the lanternjaw");
            let mut o = crate::own::Own::over(*fz, i, me, sides);
            let _ = flower_ambush(&mut o, i, &view);
            let (bailed, touched) = (o.bailed(), o.touched);
            drop(o);
            out.push((bailed, touched, sides.ambush_memo.clone()));
        })
    });
    let (_, (bailed, touched, written)) = got.into_iter().next().expect("one decision");
    assert!(bailed, "fixture: the graph is cold after the edit, so the frozen decision bails");
    let written = written.expect("fixture: the abandoned attempt remembered the flower under the stale graph");
    assert!(written.dead.contains(&flower_at(&p.flower)));
    assert_ne!(touched & crate::side::bit(crate::side::Ix::ambush_memo), 0, "the memory write is among the kinds the rollback restores");
}

// ------------------------------------------------------------------ leaving the world

/// **The memory leaves with its body** (death in the step, removal, lift): each path, then
/// the same body put back at its own id, holds no memory, and the components agree with the
/// table.
#[test]
fn a_body_that_dies_is_removed_or_lifted_leaves_no_memory_for_its_id() {
    for how in ["dies in the step", "removed", "lifted and restored", "lifted and set down"] {
        let mut p = plain(false, FEW);
        out_of_reach_and_remembered(&mut p, how);
        let copy = *p.fauna.view().animal(p.id).expect("alive");
        match how {
            "dies in the step" => {
                // Past its lifespan: a death the step's departures take (`Departure::Aged`).
                {
                    let mut a = p.fauna.body_mut(p.id);
                    a.lifespan_ticks = 1;
                    a.age_ticks = 10;
                }
                p.fauna.step_with(&p.world, &mut p.flora, 1);
                assert!(p.fauna.view().animal(p.id).is_none(), "fixture: the body died");
                p.fauna.insert_body(copy);
            }
            "removed" => {
                p.fauna.remove_body(p.id).expect("removed");
                p.fauna.insert_body(copy);
            }
            "lifted and restored" => {
                let lifted = p.fauna.lift_body(p.id).expect("lifted");
                assert_eq!(p.fauna.restore(lifted), p.id);
            }
            _ => {
                let lifted = p.fauna.lift_body(p.id).expect("lifted");
                let spot = crate::Spot::Face(cubarium_voxel_flora::Site { x: JAW_COL + 1, y: SURFACE_Y, z: ROW });
                assert_eq!(p.fauna.set_down_body(&p.world, lifted, spot).map_err(|e| e.1).expect("set down"), p.id);
            }
        }
        assert!(p.fauna.view().animal(p.id).is_some(), "{how}: the body is back at its id");
        assert!(memo(&p.fauna, p.id).is_none(), "{how}: no memory for the id");
        assert!(!holds(&p.fauna, p.id, &p.flower), "{how}");
        assert!(p.fauna.sides_agree(), "{how}: the components hold the table's entries");
    }
}

// ------------------------------------------------------------------ the running world

/// **The running scene**: the plain with no wall, by day (11 h, the clock running), the step
/// budget 6 (1.5 m), four hungry lanternjaws awake at every hour on their heuristics, and five
/// flowers fixed along the plain (no plant layer, so nothing rebuilds the list). Every node of
/// the plain is on one walkable ground, so a flower inside the cue scan (8 m) and more than
/// about 1.5 m + the radius from a lanternjaw's node is on its ground but beyond its budget:
/// the whole-field proof of none, remembered. A lanternjaw waiting on its patrol stands
/// still, so its next decision is under the same key. `seed` moves the flowers and the
/// bodies.
fn running(seed: u64) -> (World, Flora, Fauna, Vec<Beacon>) {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let flora = Flora::new(FloraConfig::default());
    let mut c = FaunaConfig::default();
    c.hunt.patrol = true;
    c.hunt.reachable_only = true;
    c.hunt.cue_scan_m = 8.0;
    c.founders[LJ.index()].flower_ambush_m = RADIUS_M;
    c.founders[LJ.index()].active = crate::Activity::Always;
    c.founders[Founder::Bellwing.index()].senses.light_m = 1.0;
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    set_steps(&mut fauna, FEW);
    let teachers = fauna.config.teachers;
    let shift = (seed as u32 * 5) % W;
    for (k, (x, z)) in [(4u32, 3u32), (16, 6), (28, 9), (40, 4)].into_iter().enumerate() {
        let x = (x + shift) % W;
        assert!(fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder: LJ, stores: StartingStores::HUNGRY, heading_rad: k as f64 }));
        let id = fauna.animals().last().expect("introduced").id;
        assert!(fauna.set_controller(id, crate::heuristic(LJ, teachers)));
    }
    let flowers: Vec<Beacon> = [(10u32, 6u32), (22, 2), (31, 9), (44, 5), (2, 10)]
        .into_iter()
        .map(|(x, z)| Beacon { kind: BeaconKind::Flower, x: col_m((x + 2 * shift) % W), z: col_m(z), y_m: crate::surface_m(SURFACE_Y, V), sky: 1.0, power: 1.0, moving: false, body: 0 })
        .collect();
    fauna.beacons.fixed(&world.view(), &flora.view(), flowers.clone());
    (world, flora, fauna, flowers)
}

fn tick(world: &mut World, flora: &mut Flora, fauna: &mut Fauna, threads: usize, live: bool) {
    world.step();
    LIVE.store(live, Ordering::SeqCst);
    fauna.step_with(world, flora, threads);
    LIVE.store(false, Ordering::SeqCst);
    let flowers = fauna.beacons.list().iter().filter(|b| b.kind == BeaconKind::Flower).count();
    assert_eq!(flowers, 5, "fixture: the fixed flowers are still the list");
}

/// Every body's memory, by id, as text (the graph by version and size, the start node, the
/// steps, the rule, the flowers).
fn memories(f: &Fauna) -> Vec<(u64, String)> {
    let mut v: Vec<(u64, String)> = f.animals().iter().filter_map(|a| f.side().ambush_memo.get(&a.id).map(|m| (a.id, format!("{m:?}")))).collect();
    v.sort();
    v
}

fn pool_of_eight() {
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(8).build());
}

/// **The frozen lane, the live lane and the thread count give one world and one memory**:
/// the same scene three times: its patrols decided on the frozen view at eight threads, on
/// the frozen view at one, and through the live layer in the serial lane at one (the
/// reference: each due lanternjaw's frozen decision bails at once and the serial lane decides
/// it after every other body's writes). After every tick the three saved worlds are the same
/// bytes and every body holds the same memory (or none), its components agreeing with the
/// table. The scene must form memories, keep some across ticks, and decide patrols frozen.
#[test]
fn frozen_live_and_eight_threads_give_one_world_and_one_memory() {
    pool_of_eight();
    for seed in [2_u64, 31] {
        let (mut wa, mut pa, mut a, _) = running(seed);
        let (mut wb, mut pb, mut b, _) = running(seed);
        let (mut wc, mut pc, mut c, _) = running(seed);
        let (mut held, mut kept_across) = (0usize, 0usize);
        let mut frozen = 0;
        let mut was = Vec::new();
        for t in 0..80 {
            let before = FROZEN_KEPT.load(Ordering::SeqCst);
            tick(&mut wa, &mut pa, &mut a, 8, false);
            frozen += FROZEN_KEPT.load(Ordering::SeqCst) - before;
            tick(&mut wb, &mut pb, &mut b, 1, true);
            tick(&mut wc, &mut pc, &mut c, 1, false);
            let (ma, mb, mc) = (memories(&a), memories(&b), memories(&c));
            assert_eq!(ma, mb, "seed {seed} tick {t}: frozen at 8 threads and live: the memories");
            assert_eq!(mc, mb, "seed {seed} tick {t}: frozen at 1 thread and live: the memories");
            assert!(a.save() == b.save(), "seed {seed} tick {t}: frozen at 8 threads and live: the saved world differs");
            assert!(c.save() == b.save(), "seed {seed} tick {t}: frozen at 1 thread and live: the saved world differs");
            for (f, what) in [(&mut a, "frozen 8"), (&mut b, "live"), (&mut c, "frozen 1")] {
                assert!(f.sides_agree(), "seed {seed} tick {t} {what}: a component differs from the table");
            }
            held = held.max(ma.len());
            kept_across += ma.iter().filter(|m| was.contains(*m)).count();
            was = ma;
        }
        assert!(held > 0, "fixture {seed}: no lanternjaw remembered a flower");
        assert!(kept_across > 0, "fixture {seed}: no memory stood from one tick to the next");
        assert!(frozen > 0, "fixture {seed}: no patrol was decided on the frozen view");
    }
}

/// **A world saved and loaded mid-run steps as the world never saved**: the memory is session
/// state (a load starts with none) and exact, so losing it changes nothing. One run never
/// saved; beside it the same run saved and loaded (the layer read back, its routes prepared,
/// every body given its heuristic again, as a load does) at the first tick from 20 on where
/// its lanternjaws hold memories; then 40 ticks on, the saved bytes equal after every one.
#[test]
fn a_world_saved_and_loaded_mid_run_steps_as_the_world_never_saved() {
    for seed in [2_u64, 31] {
        let (mut w1, mut p1, mut never, _) = running(seed);
        let (mut w2, mut p2, mut saved, flowers) = running(seed);
        let mut at = None;
        let mut reformed = 0;
        for t in 0..120 {
            tick(&mut w1, &mut p1, &mut never, 1, false);
            tick(&mut w2, &mut p2, &mut saved, 1, false);
            if at.is_none() && t >= 20 && !memories(&saved).is_empty() {
                let mut back = Fauna::load(&saved.save()).expect("the save loads");
                back.prepare_routes(&w2.view(), 1);
                let teachers = back.config.teachers;
                let bodies: Vec<(u64, Founder)> = back.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
                for (id, f) in bodies {
                    back.set_controller(id, crate::heuristic(f, teachers));
                }
                assert!(memories(&back).is_empty(), "seed {seed}: the memory is not saved");
                // The hand-placed flowers are a test's list (no plant layer to read them from):
                // put back as they stood.
                back.beacons.fixed(&w2.view(), &p2.view(), flowers.clone());
                saved = back;
                at = Some(t);
                continue;
            }
            let Some(from) = at else { continue };
            assert!(never.save() == saved.save(), "seed {seed}: saved at tick {from}, {} ticks after the load: the saved world differs", t - from);
            reformed = reformed.max(memories(&saved).len());
            if t >= from + 40 {
                break;
            }
        }
        let from = at.unwrap_or_else(|| panic!("fixture {seed}: no memory formed by tick 120"));
        assert!(reformed > 0, "fixture {seed}: after the load (tick {from}) the lanternjaws remembered again");
    }
}
