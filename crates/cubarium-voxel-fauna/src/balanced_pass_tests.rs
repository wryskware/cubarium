//! FAUNA-FLOOR: a balanced per-body pass ([`Bodies::each_body_balanced`]) is the plain one
//! ([`Bodies::each_body`]) but for how the bodies are split over the workers. The law, from the
//! pass's contract: every listed body is visited once, on the same frozen view; what each body
//! writes to itself and what it emits are the same; the emits come back sorted by
//! `(body id, sequence)`. Bodies here cost very unevenly (a few hundred times more work for one
//! body in sixteen), at 1, 2 and 8 threads; the expectation is the plain pass's result, and the
//! hand-worked count of emits per body.

use super::*;
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

fn scene() -> (World, Fauna) {
    let mut world = World::empty(VoxelConfig { width: 48, height: 8, depth: 48, voxel_m: 0.25, ..VoxelConfig::default() });
    for z in 0..48 {
        for x in 0..48 {
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut k = 0u32;
    for z in (0..48u32).step_by(3) {
        for x in (0..48i64).step_by(4) {
            let founder = [Founder::Blind, Founder::Browser, Founder::Capgnawer][k as usize % 3];
            let stores = StartingStores { body: 0.8, reserve: 0.3 };
            assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder, stores, heading_rad: 0.3 * f64::from(k) }), "fixture: a body");
            k += 1;
        }
    }
    assert!(fauna.animals().len() >= 150, "fixture: enough bodies to split");
    (world, fauna)
}

/// One body's pass: uneven work reading the frozen roster, a write to its own body, and
/// `id % 3` emits (none for a third of them).
fn each(fz: &See<'_>, a: &mut Animal, out: &mut Emit<'_, (u64, u32, f64)>) {
    let rounds = if a.id % 16 == 0 { 400 } else { 1 };
    let mut near = 0.0f64;
    for _ in 0..rounds {
        near = fz.animals.iter().filter(|o| o.id != a.id).map(|o| (o.pose.x - a.pose.x).abs() + (o.pose.z - a.pose.z).abs()).fold(near * 0.5, f64::max);
    }
    a.age_ticks = a.age_ticks.wrapping_add(a.id % 7 + 1);
    a.wound += near * 1e-6;
    for s in 0..(a.id % 3) as u32 {
        out.push((a.id, s, near));
    }
}

fn pass(threads: usize, balanced: bool) -> (Vec<(u64, (u64, u32, f64))>, Vec<(u64, Animal, bool)>) {
    let (_world, mut fauna) = scene();
    let got = fauna.with_bodies(|core, bodies| {
        if balanced { bodies.each_body_balanced(core, threads, each) } else { bodies.each_body(core, threads, each) }
    });
    (got, bodies_of(fauna.ecs_mut()))
}

#[test]
fn a_balanced_pass_is_the_plain_pass_at_every_thread_count() {
    let (want, want_bodies) = pass(1, false);
    let ids: Vec<u64> = want_bodies.iter().filter(|b| b.2).map(|b| b.0).collect();
    // Hand-worked: body `id` emits `id % 3` outputs, sequences 0.., in id order.
    let emits: Vec<(u64, u32)> = ids.iter().flat_map(|&id| (0..(id % 3) as u32).map(move |s| (id, s))).collect();
    assert_eq!(want.iter().map(|(id, (_, s, _))| (*id, *s)).collect::<Vec<_>>(), emits, "the plain pass's emits");
    for threads in [1usize, 2, 8] {
        for balanced in [false, true] {
            let (got, bodies) = pass(threads, balanced);
            assert_eq!(got.len(), want.len(), "{threads} threads, balanced {balanced}: emit count");
            for (g, w) in got.iter().zip(&want) {
                assert!(g.0 == w.0 && g.1.0 == w.1.0 && g.1.1 == w.1.1 && g.1.2.to_bits() == w.1.2.to_bits(), "{threads} threads, balanced {balanced}: {g:?} against {w:?}");
            }
            assert_eq!(bodies.len(), want_bodies.len());
            for (b, w) in bodies.iter().zip(&want_bodies) {
                assert!(b.0 == w.0 && b.2 == w.2 && same(&b.1, &w.1), "{threads} threads, balanced {balanced}: body {} differs", b.0);
            }
            // Every body was visited once: its age moved by exactly its own step.
            let (_, fresh) = scene();
            for (b, a) in bodies.iter().zip(fresh.animals()) {
                assert_eq!(b.1.age_ticks, a.age_ticks.wrapping_add(a.id % 7 + 1), "{threads} threads, balanced {balanced}: body {} visited once", a.id);
            }
        }
    }
}

/// **A lane that only sets bodies aside needs no gather** (FAUNA-FLOOR, [`Bodies::lane`]): on a
/// current roster, the set-aside bodies' rows leave it and it stays current; the rows are the
/// ones a gather gives (the bodies left, id order, as they were). A lane that also writes a body
/// leaves the components ahead, and the next frozen point gathers. Putting the bodies back
/// brings their rows back.
#[test]
fn a_set_aside_lane_drops_rows_without_a_gather() {
    let (_world, mut fauna) = scene();
    let all: Vec<Animal> = fauna.animals().to_vec();
    let picked = |a: &Animal| a.id % 5 == 2;
    let want: Vec<u64> = all.iter().filter(|a| !picked(a)).map(|a| a.id).collect();
    fauna.with_bodies(|core, bodies| {
        bodies.to_frozen(core);
        assert_eq!(bodies.sync(), RosterSync::Fresh, "fixture: a current roster");
        let aside = bodies.lane(core, |cx| cx.animals.set_aside(&picked));
        assert!(!aside.is_empty(), "fixture: some bodies set aside");
        assert_eq!(bodies.sync(), RosterSync::Fresh, "only set aside: the roster stays current");
        let ids: Vec<u64> = bodies.roster().iter().map(|a| a.id).collect();
        assert_eq!(ids, want, "the rows less the set-aside bodies, id order");
        for a in bodies.roster().iter() {
            let b = all.iter().find(|b| b.id == a.id).expect("a fixture body");
            assert!(same(a, b), "body {} as it was", a.id);
        }
        // Setting aside and writing a body in one lane: the components are ahead.
        let more = bodies.lane(core, |cx| {
            let got = cx.animals.set_aside(&|a: &Animal| a.id % 5 == 3);
            cx.animals[0].wound += 0.5;
            got
        });
        assert!(!more.is_empty());
        assert_eq!(bodies.sync(), RosterSync::ComponentsAhead, "a written body: a gather follows");
        bodies.to_frozen(core);
        assert!(bodies.roster().iter().all(|a| a.id % 5 != 2 && a.id % 5 != 3), "both sets left");
        // A lane finds the bodies held aside through the core's list (as the colony phase does).
        let mut back = aside;
        back.extend(more);
        back.sort_by_key(|a| a.id);
        core.anchored_aside = back.clone();
        bodies.lane(core, |cx| cx.animals.put_back(back));
        core.anchored_aside.clear();
        assert_eq!(bodies.sync(), RosterSync::ComponentsAhead, "bodies put back: a gather follows");
        bodies.to_frozen(core);
        assert_eq!(bodies.roster().len(), all.len(), "every body back");
    });
}
