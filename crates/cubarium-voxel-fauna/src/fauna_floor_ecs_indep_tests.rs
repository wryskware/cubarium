//! FAUNA-FLOOR, independent pass: the balanced per-body pass and the spared gather.
//!
//! The balanced pass's law, from [`Bodies::each_body`]'s contract: every listed body is visited
//! once, an unlisted body (removed or set aside earlier in the tick) and a pending spawn never;
//! the emits come back as `(body id, sequence)` in id order; so the result is the plain pass's
//! whatever the roster size, the batch boundaries and the thread count. Hand-worked here on
//! rosters of 0 to 65 bodies split over two archetype tables, at 1, 2 and 8 threads (one test a
//! thread count: the compute pool takes its size from the first parallel pass of a process),
//! and on whole ticks of a busy world with the balanced split switched off and on.
//!
//! The spared gather's law: after a lane, the frozen roster is the rows a real gather of the
//! components gives, in id order, bit for bit. The real gather is made by hand here: a pass
//! that writes nothing leaves the components ahead and the next frozen point gathers them.

use super::*;
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};

/// Moves a body's entity to an archetype of its own: the pass then runs over two tables, each
/// with its own last batch.
#[derive(Component)]
struct Split;

fn plain(w: u32, d: u32, wet: bool, start_hour: f64) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 10,
        depth: d,
        voxel_m: 0.25,
        seed: 31,
        day: DayClock { start_hour, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..d {
        for x in 0..i64::from(w) {
            for y in 1..=3 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                if wet {
                    world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
                }
            }
        }
    }
    world
}

/// `n` bodies on the plain, ids rising; every third id's entity split off.
fn bodies(world: &World, n: usize) -> Fauna {
    let mut fauna = Fauna::new(FaunaConfig::default());
    for k in 0..n {
        let founder = [Founder::Browser, Founder::Blind][k % 2];
        let (x, z) = (2 * (k % 16) as i64, 1 + 2 * (k / 16) as u32);
        let stores = StartingStores { body: 0.8, reserve: 0.3 };
        assert!(fauna.apply(world, Command::IntroduceFounder { x, z, founder, stores, heading_rad: 0.4 * k as f64 }), "fixture: body {k}");
    }
    assert_eq!(fauna.animals().len(), n, "fixture: the bodies");
    fauna.reconcile();
    let ids: Vec<u64> = fauna.animals().iter().map(|a| a.id).collect();
    for id in ids.into_iter().filter(|id| id % 3 == 1) {
        let e = fauna.ecs().resource::<IdIndex>().get(id).expect("fixture: an entity");
        fauna.ecs_mut().entity_mut(e).insert(Split);
    }
    fauna
}

/// One body's pass: its age moved by its own step (`id % 7 + 1`), `id % 3` emits.
fn visit(_: &See<'_>, a: &mut Animal, out: &mut Emit<'_, (u64, u32)>) {
    a.age_ticks = a.age_ticks.wrapping_add(a.id % 7 + 1);
    for s in 0..(a.id % 3) as u32 {
        out.push((a.id, s));
    }
}

struct Pass {
    emits: Vec<(u64, (u64, u32))>,
    /// The components after (id order, with whether listed).
    comps: Vec<(u64, Animal, bool)>,
    /// The frozen roster after (the spawn at its tail).
    roster: Vec<Animal>,
    before: Vec<Animal>,
    removed: Option<u64>,
    aside: Option<u64>,
    spawn: Option<u64>,
}

/// A tick's start on `n` bodies: a lane removes the second body (a death), sets the last
/// aside and adds a newborn copied from the first (a pending spawn); then the pass.
fn pass(n: usize, threads: usize, balanced: bool) -> Pass {
    let world = plain(32, 16, false, 10.0);
    let mut fauna = bodies(&world, n);
    let before = fauna.animals().to_vec();
    let ids: Vec<u64> = before.iter().map(|a| a.id).collect();
    let removed = (n >= 3).then(|| ids[1]);
    let aside = (n >= 2).then(|| ids[n - 1]);
    let (emits, spawn) = fauna.with_bodies(|core, b| {
        let spawn = b.lane(core, |cx| {
            if let Some(id) = removed {
                let k = cx.animals.index_of(id).expect("the second body");
                cx.animals.remove(k);
            }
            if let Some(id) = aside {
                assert_eq!(cx.animals.set_aside(&|a: &Animal| a.id == id).len(), 1);
            }
            let mut born = *cx.animals.get(0)?;
            born.id = cx.ledger.births;
            cx.ledger_mut().births += 1;
            cx.insert(born);
            Some(born.id)
        });
        let emits = if balanced { b.each_body_balanced(core, threads, visit) } else { b.each_body(core, threads, visit) };
        (emits, spawn)
    });
    #[cfg(feature = "parallel")]
    if threads > 1 {
        assert_eq!(bevy_tasks::ComputeTaskPool::get().thread_num(), threads, "fixture: the compute pool has {threads} threads");
    }
    // Read before any structural sync: the removed and set-aside bodies keep their entities.
    let comps = bodies_of(fauna.ecs_mut());
    let roster = fauna.ecs().resource::<Roster>().to_vec();
    Pass { emits, comps, roster, before, removed, aside, spawn }
}

/// **A balanced pass visits every listed body once, and no other, whatever the roster**: the
/// hand-worked emits and bodies, and the plain pass's result to the bit.
fn small_rosters(threads: usize) {
    for n in [0usize, 1, 2, 3, 5, 8, 9, 16, 17, 31, 32, 33, 64, 65] {
        let plain = pass(n, threads, false);
        let got = pass(n, threads, true);
        let what = format!("{n} bodies, {threads} threads");
        let visited: Vec<u64> =
            got.before.iter().map(|a| a.id).filter(|&id| Some(id) != got.removed && Some(id) != got.aside).collect();
        let emits: Vec<(u64, (u64, u32))> = visited.iter().flat_map(|&id| (0..(id % 3) as u32).map(move |s| (id, (id, s)))).collect();
        assert_eq!(got.emits, emits, "{what}: the emits, in (id, sequence) order");
        assert_eq!(plain.emits, got.emits, "{what}: the plain pass's emits");
        assert_eq!(got.comps.len(), n, "{what}: every body keeps its entity");
        for (c, a) in got.comps.iter().zip(&got.before) {
            let seen = visited.contains(&a.id);
            let age = if seen { a.age_ticks.wrapping_add(a.id % 7 + 1) } else { a.age_ticks };
            assert_eq!((c.0, c.1.age_ticks, c.2), (a.id, age, seen), "{what}: body {} visited {}", a.id, if seen { "once" } else { "never" });
        }
        for (g, p) in got.comps.iter().zip(&plain.comps) {
            assert!(g.0 == p.0 && g.2 == p.2 && same(&g.1, &p.1), "{what}: body {} differs from the plain pass's", g.0);
        }
        // The newborn has no entity yet: never visited, still the first body as it was copied.
        if let Some(spawn) = got.spawn {
            let row = got.roster.last().expect("the spawn's row");
            assert_eq!((row.id, row.age_ticks), (spawn, got.before[0].age_ticks), "{what}: the pending spawn is not visited");
        }
        assert_eq!(got.roster.len(), plain.roster.len(), "{what}: the roster");
        assert!(got.roster.iter().zip(&plain.roster).all(|(a, b)| same(a, b)), "{what}: the roster differs from the plain pass's");
    }
}

#[test]
fn a_balanced_pass_on_small_rosters_one_thread() {
    small_rosters(1);
}

#[test]
fn a_balanced_pass_on_small_rosters_two_threads() {
    small_rosters(2);
}

#[test]
fn a_balanced_pass_on_small_rosters_eight_threads() {
    small_rosters(8);
}

/// A busy world: wet ground, plants on a spread clock, about seventy bodies of most lineages
/// (the Veilhound among them) under their heuristics, the clock near dusk.
fn busy() -> (World, Flora, Fauna) {
    let world = plain(32, 24, true, 17.5);
    let mut config = FloraConfig { step_every: 4, plant_slices: 2, plant_slice_tile: 4, ..FloraConfig::default() };
    config.bloomcrown.nectar_per_s = 0.04;
    config.bloomcrown.nectar_cap = 3e-4;
    let mut flora = Flora::new(config);
    for (k, species) in [Species::Bloomcrown, Species::Springturf, Species::Glowcap, Species::Lanternberry].into_iter().enumerate() {
        for j in 0..5u32 {
            let (x, z) = (i64::from((7 * j + 3 * k as u32) % 32), (5 * j + 2 * k as u32 + 1) % 24);
            let wood = flora.config().species(species).wood_max * 0.8;
            let _ = flora.apply(&world, FloraCommand::Seed { x, z, species, wood });
        }
    }
    let mut fc = FaunaConfig::default();
    for f in Founder::ALL {
        fc.founders[f.index()].active = crate::Activity::Always;
    }
    let mut fauna = Fauna::new(fc);
    let lineages = [
        Founder::Browser,
        Founder::Blind,
        Founder::Capgnawer,
        Founder::Loftstrider,
        Founder::Seedporter,
        Founder::Bellwing,
        Founder::Lanternjaw,
        Founder::Chorister,
    ];
    for k in 0..72u32 {
        let founder = lineages[k as usize % lineages.len()];
        let (x, z) = (i64::from((k * 5) % 32), (k * 7 + k / 9) % 24);
        let stores = StartingStores { body: 0.6 + 0.05 * f64::from(k % 7), reserve: 0.1 + 0.1 * f64::from(k % 5) };
        let _ = fauna.apply(&world, Command::IntroduceFounder { x, z, founder, stores, heading_rad: 0.37 * f64::from(k) });
    }
    assert!(fauna.animals().len() >= 64, "fixture: enough bodies for several batches a worker ({})", fauna.animals().len());
    let teachers = fauna.config.teachers;
    let ids: Vec<(u64, Founder)> = fauna.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    for (id, f) in ids {
        assert!(fauna.set_controller(id, crate::heuristic(f, teachers)));
    }
    (world, flora, fauna)
}

fn busy_run(threads: usize, balanced: bool) -> Vec<[Vec<u8>; 3]> {
    let (mut world, mut flora, mut fauna) = busy();
    BALANCED_OFF.with(|c| c.set(!balanced));
    let mut out = Vec::new();
    for _ in 0..30 {
        world.step();
        flora.step_clocked(&mut world, threads);
        fauna.step_with(&world, &mut flora, threads);
        out.push([fauna.save(), cubarium_voxel_flora::snapshot::encode(&flora), cubarium_voxel::snapshot::encode(&world)]);
    }
    BALANCED_OFF.with(|c| c.set(false));
    out
}

/// **A tick with the balanced passes steps to the world the plain passes give**, tick by tick,
/// all three layers.
fn busy_world(threads: usize) {
    let plain = busy_run(threads, false);
    #[cfg(feature = "parallel")]
    assert_eq!(bevy_tasks::ComputeTaskPool::get().thread_num(), threads, "fixture: the compute pool has {threads} threads");
    let balanced = busy_run(threads, true);
    for (t, (a, b)) in plain.iter().zip(&balanced).enumerate() {
        for (k, layer) in ["animals", "plants", "world"].iter().enumerate() {
            assert!(a[k] == b[k], "{threads} threads, tick {t}: the {layer} differ with the balanced passes");
        }
    }
}

#[test]
fn a_busy_world_steps_alike_with_balanced_passes_two_threads() {
    busy_world(2);
}

#[test]
fn a_busy_world_steps_alike_with_balanced_passes_eight_threads() {
    busy_world(8);
}

// ------------------------------------------------------------------ the spared gather

/// The roster a real gather of the components gives now.
fn gathered(core: &mut FaunaCore, b: &mut Bodies<'_, '_>) -> Vec<Animal> {
    let _ = b.each_body(core, 1, |_, _, _: &mut Emit<'_, ()>| {});
    assert_eq!(b.sync(), RosterSync::ComponentsAhead, "a pass leaves the components ahead");
    b.to_frozen(core);
    b.roster().to_vec()
}

fn ids_of(rows: &[Animal]) -> Vec<u64> {
    rows.iter().map(|a| a.id).collect()
}

/// After a lane: the frozen point's roster against a real gather's, bit for bit. Whether the
/// lane left the roster current (the gather spared).
fn check(core: &mut FaunaCore, b: &mut Bodies<'_, '_>, what: &str) -> (Vec<Animal>, bool) {
    let spared = b.sync() == RosterSync::Fresh;
    b.to_frozen(core);
    let rows = b.roster().to_vec();
    let real = gathered(core, b);
    assert_eq!(ids_of(&rows), ids_of(&real), "{what}: the roster's ids are not a gather's");
    for (a, g) in rows.iter().zip(&real) {
        assert!(same(a, g), "{what}: body {} is not as a gather has it", a.id);
    }
    (rows, spared)
}

/// Ten bodies, the roster current; `f` on the core, the bodies and their ids.
fn ten(f: impl FnOnce(&mut FaunaCore, &mut Bodies<'_, '_>, &[Animal])) {
    let world = plain(32, 8, false, 10.0);
    let mut fauna = bodies(&world, 10);
    let all = fauna.animals().to_vec();
    fauna.with_bodies(|core, b| {
        b.to_frozen(core);
        assert_eq!(b.sync(), RosterSync::Fresh, "fixture: a current roster");
        f(core, b, &all);
    });
}

fn without(all: &[Animal], gone: &[u64]) -> Vec<u64> {
    all.iter().map(|a| a.id).filter(|id| !gone.contains(id)).collect()
}

/// **A lane that only sets bodies aside leaves the rows a gather gives**: the first row, the
/// last, every row, rows apart; two such lanes in a tick.
#[test]
fn a_set_aside_lane_leaves_a_gathers_rows() {
    let pick = |all: &[Animal]| -> Vec<(&'static str, Vec<u64>)> {
        let id = |k: usize| all[k].id;
        vec![
            ("the first", vec![id(0)]),
            ("the last", vec![id(9)]),
            ("every one", all.iter().map(|a| a.id).collect()),
            ("rows apart", vec![id(1), id(4), id(5), id(8)]),
        ]
    };
    let cases = {
        let world = plain(32, 8, false, 10.0);
        pick(bodies(&world, 10).animals()).len()
    };
    for case in 0..cases {
        ten(|core, b, all| {
            let (name, gone) = pick(all).swap_remove(case);
            let picked = gone.clone();
            let out = b.lane(core, |cx| cx.animals.set_aside(&|a: &Animal| picked.contains(&a.id)));
            assert_eq!(ids_of(&out), gone, "{name}: the bodies set aside, id order");
            let (rows, spared) = check(core, b, name);
            assert!(spared, "{name}: fixture: the lane only set bodies aside, so the gather was spared");
            assert_eq!(ids_of(&rows), without(all, &gone), "{name}: the rows less theirs");
            assert!(rows.iter().all(|a| all.iter().any(|o| o.id == a.id && same(a, o))), "{name}: the rest as they were");
        });
    }
    // Two lanes in one tick, each setting one body aside.
    ten(|core, b, all| {
        for (k, id) in [all[0].id, all[9].id].into_iter().enumerate() {
            b.lane(core, |cx| cx.animals.set_aside(&|a: &Animal| a.id == id));
            let (rows, spared) = check(core, b, &format!("lane {k}"));
            assert!(spared, "lane {k}: fixture: the gather was spared");
            assert!(!ids_of(&rows).contains(&id), "lane {k}: its body left");
        }
        assert_eq!(ids_of(b.roster()), without(all, &[all[0].id, all[9].id]), "both lanes' bodies left");
    });
}

/// **A lane that writes a body as well as setting bodies aside leaves the rows a gather
/// gives**: the written body as written, whichever came first and whether it is the body set
/// aside; a body put back the same tick as it was; a newborn's row kept at the tail; a body
/// removed by an earlier lane; components left ahead by a pass.
#[test]
fn a_set_aside_lane_with_other_writes_leaves_a_gathers_rows() {
    // Written, then set aside itself: its copy carries the write; the rest unchanged.
    ten(|core, b, all| {
        let id = all[4].id;
        let out = b.lane(core, |cx| {
            let k = cx.animals.index_of(id).expect("the body");
            cx.animals[k].wound += 0.25;
            cx.animals.set_aside(&|a: &Animal| a.id == id)
        });
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].wound, all[4].wound + 0.25, "the copy set aside carries the write");
        let (rows, _) = check(core, b, "written then set aside");
        assert_eq!(ids_of(&rows), without(all, &[id]));
    });
    // Another body written, before and after the set-aside.
    for write_first in [true, false] {
        ten(|core, b, all| {
            let (w, s) = (all[2].id, all[7].id);
            b.lane(core, |cx| {
                let write = |cx: &mut crate::live::Cx<'_>| {
                    let k = cx.animals.index_of(w).expect("the written body");
                    cx.animals[k].wound += 0.25;
                };
                if write_first {
                    write(cx);
                }
                cx.animals.set_aside(&|a: &Animal| a.id == s);
                if !write_first {
                    write(cx);
                }
            });
            let what = format!("a write {} the set-aside", if write_first { "before" } else { "after" });
            let (rows, _) = check(core, b, &what);
            assert_eq!(ids_of(&rows), without(all, &[s]), "{what}");
            let row = rows.iter().find(|a| a.id == w).expect("the written body");
            assert_eq!(row.wound, all[2].wound + 0.25, "{what}: the written body as written");
        });
    }
    // Set aside, then put back in a later lane of the same tick: every body as it was.
    ten(|core, b, all| {
        let gone = [all[3].id, all[6].id];
        let out = b.lane(core, |cx| cx.animals.set_aside(&|a: &Animal| gone.contains(&a.id)));
        let (rows, _) = check(core, b, "set aside");
        assert_eq!(ids_of(&rows), without(all, &gone));
        core.anchored_aside = out.clone();
        b.lane(core, |cx| cx.animals.put_back(out));
        core.anchored_aside.clear();
        let (rows, _) = check(core, b, "put back");
        assert_eq!(rows.len(), all.len(), "every body back");
        assert!(rows.iter().zip(all).all(|(a, o)| same(a, o)), "every body as it was");
    });
    // A newborn at the tail (a gather made it a row), then the first and last bodies set aside.
    ten(|core, b, all| {
        let born = b.lane(core, |cx| {
            let mut n = cx.animals[0];
            n.id = cx.ledger.births;
            cx.ledger_mut().births += 1;
            cx.insert(n);
            n.id
        });
        let (rows, _) = check(core, b, "a newborn");
        assert_eq!(rows.last().map(|a| a.id), Some(born), "fixture: the newborn's row at the tail");
        let gone = [all[0].id, all[9].id];
        b.lane(core, |cx| cx.animals.set_aside(&|a: &Animal| gone.contains(&a.id)));
        let (rows, _) = check(core, b, "set aside beside a newborn");
        let mut want = without(all, &gone);
        want.push(born);
        assert_eq!(ids_of(&rows), want, "the newborn's row kept at the tail");
    });
    // A body removed by an earlier lane, then its neighbour set aside.
    ten(|core, b, all| {
        let (dead, gone) = (all[5].id, all[6].id);
        b.lane(core, |cx| {
            let k = cx.animals.index_of(dead).expect("the body");
            cx.animals.remove(k);
        });
        check(core, b, "a removal");
        b.lane(core, |cx| cx.animals.set_aside(&|a: &Animal| a.id == gone));
        let (rows, _) = check(core, b, "set aside after a removal");
        assert_eq!(ids_of(&rows), without(all, &[dead, gone]));
    });
    // A pass left the components ahead; then a lane only sets a body aside.
    ten(|core, b, all| {
        let _ = b.each_body(core, 1, |_, a, _: &mut Emit<'_, ()>| a.wound += 0.125);
        let gone = all[3].id;
        b.lane(core, |cx| cx.animals.set_aside(&|a: &Animal| a.id == gone));
        let (rows, _) = check(core, b, "set aside after a pass");
        assert_eq!(ids_of(&rows), without(all, &[gone]));
        for a in &rows {
            let o = all.iter().find(|o| o.id == a.id).expect("a body");
            assert_eq!(a.wound, o.wound + 0.125, "body {}: the pass's write is in the roster", a.id);
        }
    });
}
