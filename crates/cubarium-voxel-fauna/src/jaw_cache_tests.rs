//! **JAW-CACHE: a hunter remembers the flowers its ambush proved out of reach** (mounted in
//! `hunt`, beside [`AmbushMemo`]). The laws (the package brief): the remembered answer is a
//! fresh proof's; the memory is dropped when the graph, the start node, the steps or the
//! flower change; a flower the walk reaches is never remembered as out of reach; the world
//! does not depend on the thread count. The fresh proof is the whole field's pick off
//! [`RouteGraph::distances_oracle`] (the plain search kept from before PATH-S7), or the
//! decision with every memory dropped, not the code under test.

use super::lazy_route_tests::{Rng, scene, state};
use super::*;
use crate::own::Rules as _;
use crate::{FaunaConfig, Founder};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const W: u32 = 40;
const D: u32 = 16;
const H: u32 = 10;
const V: f64 = 0.25;
const SURFACE_Y: u32 = 2;
const RADIUS: f64 = 0.6;

/// A soil plain with rock posts to the ceiling at random (about one column in four), so
/// routes bend and some ground is cut off.
fn posts(seed: u64) -> World {
    let mut rng = Rng(seed);
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            let top = if rng.below(4) == 0 { H - 1 } else { SURFACE_Y };
            for y in 1..=top {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: if y > SURFACE_Y { Material::Rock } else { Material::Soil } });
            }
        }
    }
    w
}

/// A flower's candidate nodes: within [`RADIUS`] of it (round the ring), each with its distance.
fn cands(g: &RouteGraph, at: (f64, f64)) -> Vec<(f64, usize)> {
    let ring = f64::from(W) * V;
    g.nodes_around(at, RADIUS)
        .filter_map(|j| {
            let (x, z) = g.centre(j);
            let dx = (x - at.0 + ring / 2.0).rem_euclid(ring) - ring / 2.0;
            let d = dx.hypot(z - at.1);
            (d <= RADIUS).then_some((d, j))
        })
        .collect()
}

/// The whole field's pick over `cands` from `from` out to `steps`.
fn fresh(g: &RouteGraph, from: usize, steps: u32, cands: &[(f64, usize)]) -> Option<usize> {
    let whole = g.distances_oracle(from, steps);
    cands
        .iter()
        .filter_map(|&(d, j)| whole.get(&j).map(|&fd| (d, fd, g.node_key(j), j)))
        .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)))
        .map(|c| c.3)
}

fn at_bits(at: (f64, f64)) -> FlowerAt {
    [at.0.to_bits(), at.1.to_bits(), 0f64.to_bits()]
}

/// **The remembered answer is a fresh proof's**: random asks (start node, steps, flower, and
/// one of two graph `Arc`s holding the same graph) through one memory, as decisions make them
/// (a field shared by consecutive asks under one key), each answered as the whole field
/// answers; and whatever the memory holds is out of reach under its key.
#[test]
fn the_remembered_answer_is_a_fresh_proofs_on_random_graphs() {
    let config = FaunaConfig::default();
    let (mut hits, mut misses, mut dropped) = (0, 0, 0);
    for seed in [1_u64, 7, 23, 101, 4096] {
        let world = posts(seed);
        let view = world.view();
        let one = Arc::new(RouteGraph::for_founder(&view, config.founder(Founder::Seedporter), 0.0));
        let two = Arc::new((*one).clone());
        let nodes: Vec<usize> = (0..one.faces.len()).filter(|&j| one.is_node(j)).collect();
        assert!(nodes.len() > 100, "fixture: a walkable plain ({} nodes)", nodes.len());
        let mut rng = Rng(seed ^ 0x5EED);
        let froms: Vec<usize> = (0..3).map(|_| nodes[rng.below(nodes.len() as u64) as usize]).collect();
        let flowers: Vec<(f64, f64)> = (0..6).map(|_| (rng.unit() * f64::from(W) * V, rng.unit() * f64::from(D) * V)).collect();
        let steps = [0_u32, 2, 5, 12, 40];
        let mut memo: Option<AmbushMemo> = None;
        let mut field: Option<Breadth> = None;
        let mut last: Option<AmbushKey> = None;
        for ask in 0..400 {
            // Mostly the same key as the ask before (a body standing still), now and then another.
            let key = match &last {
                Some(k) if rng.below(4) != 0 => k.clone(),
                _ => {
                    let g = if rng.below(5) == 0 { &two } else { &one };
                    AmbushKey::new(g, froms[rng.below(3) as usize], steps[rng.below(steps.len() as u64) as usize], RADIUS, 1.0)
                }
            };
            if !last.as_ref().is_some_and(|l| l.same(&key)) || rng.below(3) == 0 {
                field = None;
            }
            let at = flowers[rng.below(flowers.len() as u64) as usize];
            let cs = cands(&key.graph, at);
            let known = memo.as_ref().is_some_and(|m| m.knows(&key, at_bits(at)));
            let (got, write) = ambush_pick(memo.as_ref(), &key, at_bits(at), &mut field, &cs);
            let want = fresh(&key.graph, key.from, key.steps, &cs);
            assert_eq!(got, want, "seed {seed} ask {ask}: from {} steps {} flower {at:?} (remembered: {known})", key.from, key.steps);
            if known {
                hits += 1;
                assert!(write.is_none(), "seed {seed} ask {ask}: a remembered flower writes nothing");
            } else if got.is_none() {
                misses += 1;
            }
            if let Some(w) = write {
                if w.is_none() {
                    dropped += 1;
                }
                memo = w;
            }
            if let Some(m) = &memo {
                assert!(m.dead.len() <= AMBUSH_MEMO_SLOTS);
                for &f in &m.dead {
                    let fat = (f64::from_bits(f[0]), f64::from_bits(f[1]));
                    assert_eq!(fresh(&m.key.graph, m.key.from, m.key.steps, &cands(&m.key.graph, fat)), None, "seed {seed} ask {ask}: remembered {fat:?} is out of reach");
                }
            }
            last = Some(key);
        }
    }
    // The asks reached every path: answers off the memory, fresh proofs of none, and drops.
    assert!(hits > 50 && misses > 20 && dropped > 0, "hits {hits}, proofs of none {misses}, drops {dropped}");
}

/// The graph of the walled fixture and a start node in its middle part, with a flower whose
/// candidates are all beyond 3 steps but within 30, and one beside the start.
fn walled() -> (Arc<RouteGraph>, usize, (f64, f64), (f64, f64)) {
    let world = super::tick_tail_2_breadth_indep_tests::world();
    let view = world.view();
    let g = Arc::new(RouteGraph::for_founder(&view, FaunaConfig::default().founder(Founder::Seedporter), 0.0));
    let from = g.face(cubarium_voxel_flora::Site { x: 14, y: SURFACE_Y, z: 7 }).expect("fixture: a node at (14, 7)");
    let wv = view.config.voxel_m;
    let far = ((26.5) * wv, 7.5 * wv);
    let near = ((14.5) * wv, 7.5 * wv);
    (g, from, far, near)
}

/// **The memory is dropped when its key changes**: a flower proved out of reach under one key
/// is not known under another start node, other steps, another graph `Arc` (the same graph
/// rebuilt), another candidate rule, nor is another flower; a proof under a new key keeps
/// none of the old flowers, and a reachable flower under a new key drops the memory.
#[test]
fn the_memory_is_dropped_when_the_graph_start_steps_rule_or_flower_change() {
    let (g, from, far, near) = walled();
    let ring = f64::from(48_u32) * 0.25;
    let cs = |at: (f64, f64)| -> Vec<(f64, usize)> {
        g.nodes_around(at, RADIUS)
            .filter_map(|j| {
                let (x, z) = g.centre(j);
                let dx = (x - at.0 + ring / 2.0).rem_euclid(ring) - ring / 2.0;
                let d = dx.hypot(z - at.1);
                (d <= RADIUS).then_some((d, j))
            })
            .collect()
    };
    let key = AmbushKey::new(&g, from, 3, RADIUS, 1.0);
    assert_eq!(fresh(&g, from, 3, &cs(far)), None, "fixture: the far flower is out of 3 steps");
    assert!(fresh(&g, from, 30, &cs(far)).is_some(), "fixture: the far flower is within 30 steps");
    assert!(fresh(&g, from, 3, &cs(near)).is_some(), "fixture: the near flower is within 3 steps");
    let (got, write) = ambush_pick(None, &key, at_bits(far), &mut None, &cs(far));
    assert_eq!(got, None);
    let memo = write.flatten().expect("the proof of none is remembered");
    assert!(memo.knows(&key, at_bits(far)));
    let other_from = g.row(from).next().expect("fixture: a neighbour");
    let rebuilt = Arc::new((*g).clone());
    for (what, k) in [
        ("another start node", AmbushKey::new(&g, other_from, 3, RADIUS, 1.0)),
        ("other steps", AmbushKey::new(&g, from, 30, RADIUS, 1.0)),
        ("another graph Arc", AmbushKey::new(&rebuilt, from, 3, RADIUS, 1.0)),
        ("another radius", AmbushKey::new(&g, from, 3, RADIUS * 2.0, 1.0)),
        ("another light reach", AmbushKey::new(&g, from, 3, RADIUS, 2.0)),
    ] {
        assert!(!memo.knows(&k, at_bits(far)), "{what}: not known");
        // Asked under it, the field answers (here: the far flower is reachable in 30 steps).
        let (got, write) = ambush_pick(Some(&memo), &k, at_bits(far), &mut None, &cs(far));
        assert_eq!(got, fresh(&k.graph, k.from, k.steps, &cs(far)), "{what}: the field's answer");
        match write {
            Some(Some(m)) => assert_eq!((m.dead.len(), m.key.same(&k)), (1, true), "{what}: a new memory of this flower alone"),
            Some(None) => assert!(got.is_some(), "{what}: dropped on a reachable flower"),
            None => panic!("{what}: the old memory must not stay"),
        }
    }
    assert!(!memo.knows(&key, at_bits(near)), "another flower: not known");
    let (got, write) = ambush_pick(Some(&memo), &AmbushKey::new(&g, other_from, 3, RADIUS, 1.0), at_bits(near), &mut None, &cs(near));
    assert!(got.is_some());
    assert!(matches!(write, Some(None)), "a reachable flower under a new key drops the memory");
}

/// **A flower the walk reaches is never remembered**: under the memory's own key it writes
/// nothing (the memory stays as it was), with no memory it writes none.
#[test]
fn a_reachable_flower_is_never_remembered() {
    let (g, from, far, near) = walled();
    let ring = 48.0 * 0.25;
    let cs = |at: (f64, f64)| -> Vec<(f64, usize)> {
        g.nodes_around(at, RADIUS)
            .filter_map(|j| {
                let (x, z) = g.centre(j);
                let dx: f64 = (x - at.0 + ring / 2.0).rem_euclid(ring) - ring / 2.0;
                ((dx.hypot(z - at.1)) <= RADIUS).then_some((dx.hypot(z - at.1), j))
            })
            .collect()
    };
    let key = AmbushKey::new(&g, from, 3, RADIUS, 1.0);
    let (got, write) = ambush_pick(None, &key, at_bits(near), &mut None, &cs(near));
    assert!(got.is_some() && write.is_none());
    let memo = AmbushMemo::with(None, &key, at_bits(far));
    let (got, write) = ambush_pick(Some(&memo), &key, at_bits(near), &mut None, &cs(near));
    assert!(got.is_some() && write.is_none(), "the memory of the far flower stays, the near one is not added");
}

/// **The memory holds at most its slots**, the oldest going first, and a flower added twice
/// is held once.
#[test]
fn the_memory_holds_at_most_its_slots_oldest_first() {
    let (g, from, _, _) = walled();
    let key = AmbushKey::new(&g, from, 3, RADIUS, 1.0);
    let mut memo: Option<AmbushMemo> = None;
    let n = AMBUSH_MEMO_SLOTS + 3;
    for k in 0..n {
        memo = Some(AmbushMemo::with(memo.as_ref(), &key, at_bits((k as f64, 0.0))));
    }
    memo = Some(AmbushMemo::with(memo.as_ref(), &key, at_bits(((n - 1) as f64, 0.0))));
    let m = memo.unwrap();
    let want: Vec<FlowerAt> = (n - AMBUSH_MEMO_SLOTS..n).map(|k| at_bits((k as f64, 0.0))).collect();
    assert_eq!(m.dead, want);
}

/// **The decision off the memory is the decision with none**, and **the world does not depend
/// on the thread count**: lanternjaws among flowers, some up a shelf off their ground and some
/// beyond a short walk (the walk's give-up time cut so it reaches about 12 voxels), stepped at
/// one thread and at four; each tick the two worlds are the same, and each lanternjaw's flower
/// ambush on its memory as it stands decides as it does with every memory dropped.
#[test]
fn the_memory_changes_no_decision_and_no_thread_count_changes_the_world() {
    for seed in [2_u64, 31] {
        // The same scene twice (it is made from its seed alone), one for each thread count.
        let (mut world, mut flora, mut one) = scene(seed);
        let (mut world4, mut flora4, mut four) = scene(seed);
        let cruise = one.config.manifest(Founder::Lanternjaw).cruise_m_per_s;
        for f in [&mut one, &mut four] {
            f.config_mut().hunt.patrol_give_up_s = 12.0 * 0.25 / cruise;
        }
        let mut remembered = 0;
        for tick in 0..60 {
            world.step();
            flora.step(&mut world);
            world4.step();
            flora4.step(&mut world4);
            {
                let full = one.config.scent.nectar_full;
                one.beacons.refresh(&world.view(), &flora.view(), full);
                four.beacons.refresh(&world4.view(), &flora4.view(), full);
            }
            let view = world.view();
            for i in 0..one.animals().len() {
                let (mut kept, mut none) = (one.clone(), one.clone());
                let ids: Vec<u64> = none.animals().iter().map(|a| a.id).collect();
                none.lane(|cx| {
                    for &id in &ids {
                        cx.set_ambush_memo(id, None);
                    }
                });
                let got = kept.lane(|cx| flower_ambush(cx, i, &view));
                let want = none.lane(|cx| flower_ambush(cx, i, &view));
                assert_eq!(got, want, "seed {seed} tick {tick}: body {} actions", one.animals()[i].id);
                assert_eq!(state(&kept), state(&none), "seed {seed} tick {tick}: body {} state", one.animals()[i].id);
            }
            one.step_with(&world, &mut flora, 1);
            four.step_with(&world4, &mut flora4, 4);
            assert_eq!(state(&one), state(&four), "seed {seed} tick {tick}: one thread and four");
            assert_eq!(format!("{:?}", sorted(&one)), format!("{:?}", sorted(&four)), "seed {seed} tick {tick}: the memories");
            remembered = remembered.max(one.side().ambush_memo.len());
        }
        assert!(remembered > 0, "seed {seed}: no lanternjaw remembered a flower (the fixture must exercise the memory)");
    }
}

/// Every body's memory, by id.
fn sorted(f: &crate::Fauna) -> Vec<(u64, String)> {
    let mut v: Vec<(u64, String)> = f.animals().iter().filter_map(|a| f.side().ambush_memo.get(&a.id).map(|m| (a.id, format!("{:?}", m.dead)))).collect();
    v.sort();
    v
}
