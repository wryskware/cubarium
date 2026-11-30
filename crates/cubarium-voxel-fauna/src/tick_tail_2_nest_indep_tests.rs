//! **TICK-TAIL-2, independent pass: a per-body pass whose rules wait on the compute pool**
//! (mounted in `glider`, beside [`pool_map`]).
//!
//! The change lets a body's rule hand work to the pool ([`pool_map`]) from inside a parallel
//! body pass; while it waits, the pool may run OTHER bodies' whole rules on the same thread.
//! The law (the pass's contract, `Bodies::each_body`): every listed body is visited once, on
//! the same frozen view, and what each emits comes back sorted by `(body id, sequence)`, each
//! body's emissions in the order it pushed them, whatever the thread count. The expectation
//! is worked out here serially, without the pool: body `id` pushes `1 + id % 4` values, the
//! first an order-sensitive fold of a map over a list of `600 + 97 * (id % 5)` items (above
//! two pool jobs' least, so it splits at 2 threads and more), the rest items of a second map.
//!
//! Each pool size is its own test: the compute pool is global and built once per process
//! (nextest runs each test in its own process). One test builds the pool with 2 workers and
//! asks `pool_map` for 8 (a pool smaller than the thread count asked).
//!
//! The rules also record how deep bodies nest on one thread (a body's rule running inside
//! another's wait). This pass first measured 3 to 15 deep, growing with the body count; since
//! then a `pool_map` reached while its thread already waits in one runs on that thread, so a
//! rule nests at most one deep (depth 2), which `check` asserts.

use super::pool_map;
use crate::ecs::Emit;
use crate::live::See;
use crate::{Animal, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

thread_local! {
    /// Bodies' rules open on this thread now.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}
static MAX_DEPTH: AtomicUsize = AtomicUsize::new(0);
static NESTED: AtomicUsize = AtomicUsize::new(0);

/// fixture: a soil plain with `n` bodies of three kinds on a grid.
fn scene(n: usize) -> (World, Fauna) {
    let mut world = World::empty(VoxelConfig { width: 64, height: 8, depth: 64, voxel_m: 0.25, ..VoxelConfig::default() });
    for z in 0..64 {
        for x in 0..64 {
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut k = 0usize;
    'grid: for z in (0..64u32).step_by(2) {
        for x in (0..64i64).step_by(2) {
            if k == n {
                break 'grid;
            }
            let founder = [Founder::Blind, Founder::Browser, Founder::Capgnawer][k % 3];
            let stores = StartingStores { body: 0.8, reserve: 0.3 };
            assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder, stores, heading_rad: 0.1 * k as f64 }), "fixture: a body");
            k += 1;
        }
    }
    assert_eq!(fauna.animals().len(), n, "fixture: {n} bodies");
    (world, fauna)
}

fn items(id: u64) -> Vec<u64> {
    let n = 600 + 97 * (id % 5) as usize;
    (0..n as u64).map(|k| k.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ id.wrapping_mul(0xD1B5_4A32_D192_ED03)).collect()
}

fn mix(x: u64, seen: usize) -> u64 {
    (x ^ seen as u64).rotate_left(13).wrapping_mul(0xBF58_476D_1CE4_E5B9)
}

fn fold(xs: &[u64]) -> u64 {
    xs.iter().fold(0u64, |h, x| h.rotate_left(5) ^ x)
}

/// Body `id`'s pushes, worked out serially (no pool).
fn want_of(id: u64, seen: usize) -> Vec<u64> {
    let it = items(id);
    let first: Vec<u64> = it.iter().map(|&x| mix(x, seen)).collect();
    let second: Vec<u64> = it.iter().map(|&x| mix(x.rotate_left(1), seen + 1)).collect();
    let mut out = vec![fold(&first)];
    for s in 1..=(id % 4) as usize {
        out.push(second[s * 7]);
    }
    out
}

/// One body's rule: two waits on the pool, a push between them and pushes after.
fn rule(threads: usize, fz: &See<'_>, a: &mut Animal, out: &mut Emit<'_, u64>) {
    let depth = DEPTH.with(|d| {
        d.set(d.get() + 1);
        d.get()
    });
    MAX_DEPTH.fetch_max(depth, Ordering::Relaxed);
    if depth > 1 {
        NESTED.fetch_add(1, Ordering::Relaxed);
    }
    let seen = fz.animals.len();
    let it = items(a.id);
    let first = pool_map(threads, &it, |&x| mix(x, seen));
    out.push(fold(&first));
    let second = pool_map(threads, &it, |&x| mix(x.rotate_left(1), seen + 1));
    for s in 1..=(a.id % 4) as usize {
        out.push(second[s * 7]);
    }
    a.age_ticks = a.age_ticks.wrapping_add(1);
    DEPTH.with(|d| d.set(d.get() - 1));
}

fn want(fauna: &Fauna) -> Vec<(u64, u64)> {
    let seen = fauna.animals().len();
    fauna.animals().iter().flat_map(|a| want_of(a.id, seen).into_iter().map(move |v| (a.id, v))).collect()
}

/// Every pass that hands its rules an `Emit` on the pool: the plain and balanced body passes and
/// the lent pass over every second body. `threads` is both the pass's and `pool_map`'s.
fn check(n: usize, threads: usize) {
    let (_world, fresh) = scene(n);
    let all = want(&fresh);
    let ages: Vec<u64> = fresh.animals().iter().map(|a| a.age_ticks).collect();
    for kind in ["plain", "balanced", "lent"] {
        let (_world, mut fauna) = scene(n);
        let lent: Vec<u64> = fauna.animals().iter().map(|a| a.id).filter(|id| id % 2 == 0).collect();
        let got: Vec<(u64, u64)> = fauna.with_bodies(|core, bodies| match kind {
            "plain" => bodies.each_body(core, threads, |fz, a, out| rule(threads, fz, a, out)),
            "balanced" => bodies.each_body_balanced(core, threads, |fz, a, out| rule(threads, fz, a, out)),
            _ => bodies.each_lent(core, threads, &lent, |fz, _, a, _, out| rule(threads, fz, a, out)),
        });
        let want: Vec<(u64, u64)> = if kind == "lent" { all.iter().copied().filter(|(id, _)| lent.contains(id)).collect() } else { all.clone() };
        assert_eq!(got.len(), want.len(), "{kind} pass at {threads} threads: emission count");
        for (k, (g, w)) in got.iter().zip(&want).enumerate() {
            assert_eq!(g, w, "{kind} pass at {threads} threads: emission {k}");
        }
        // Every body visited once (lent: only its bodies).
        let fauna_ages: Vec<(u64, u64)> = {
            let mut f = fauna;
            crate::ecs::bodies_of(f.ecs_mut()).into_iter().map(|(id, a, _)| (id, a.age_ticks)).collect()
        };
        for ((id, age), before) in fauna_ages.iter().zip(&ages) {
            let step = u64::from(kind != "lent" || lent.contains(id));
            assert_eq!(*age, before.wrapping_add(step), "{kind} pass at {threads} threads: body {id} visited once");
        }
    }
    assert!(MAX_DEPTH.load(Ordering::Relaxed) <= 2, "a rule nested {} deep on one thread: a wait inside a wait", MAX_DEPTH.load(Ordering::Relaxed));
    eprintln!("TICK-TAIL-2 nest: {n} bodies, {threads} threads, pool {}: deepest nesting {} rules on one thread, {} rules ran nested", crate::par::pool_threads(), MAX_DEPTH.load(Ordering::Relaxed), NESTED.load(Ordering::Relaxed));
}

fn pool(n: usize) {
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(n).build());
    assert_eq!(crate::par::pool_threads(), n, "the pool was built with {n} workers (run under nextest: one process per test)");
}

#[test]
fn the_serial_pass_is_the_hand_worked_order() {
    check(64, 1);
}

#[test]
fn a_pass_whose_rules_wait_on_a_pool_of_2_emits_as_the_serial_one() {
    pool(2);
    check(400, 2);
}

#[test]
fn a_pass_whose_rules_wait_on_a_pool_of_3_emits_as_the_serial_one() {
    pool(3);
    check(400, 3);
}

#[test]
fn a_pass_whose_rules_wait_on_a_pool_of_8_emits_as_the_serial_one() {
    pool(8);
    check(1024, 8);
}

/// The pool built with 2 workers; the pass and `pool_map` asked for 8.
#[test]
fn a_pass_asking_8_threads_of_a_pool_of_2_emits_as_the_serial_one() {
    pool(2);
    check(400, 8);
}
