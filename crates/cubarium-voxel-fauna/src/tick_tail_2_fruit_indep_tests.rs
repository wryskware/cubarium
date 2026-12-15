//! **TICK-TAIL-2, independent pass: the seedporter's fruit offers off the pool are main's**
//! (mounted in `glider`).
//!
//! The face tests, the line tests and the bead-patch sums now run on the compute pool in
//! contiguous chunks once a list is at least two jobs long (256 items a job), at the thread
//! count the core holds. The oracle is main's `fruit_offers_from` kept verbatim by the round-1
//! pass (`tick_tail_fruit_indep_tests::main_fruit_offers_from`, d24fd30e2's text, which that
//! pass held equal to b1c49ba61's on its fixture): every offer (distance, key, site, point,
//! fare) compared through `{:?}` (each f64's shortest round-trip form, so any bit differs).
//!
//! The fixture: a vine wall 128 rows long and 12 rows high on the −x side of a rock wall, every
//! face in fruit with stocks that vary, larvae on the vine (merged into offers), and a rock
//! pillar that hides part of the wall from some bodies (offers dropped by the line). The wall
//! holds 1,536 fruit faces (six pool jobs at 8 threads); a short vine elsewhere gives lists of
//! just under and just over two jobs' least (511 and 513 faces), where the split starts.
//! Each pool size is its own test (the pool is global, built once per nextest process).

use super::tick_tail_fruit_indep_tests::{Stats, main_fruit_offers_from};
use super::*;
use crate::larva::{Cohort, LarvaHost};
use crate::{Command, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, SpurPhase, VineSeed};

const V: f64 = 0.25;
const WALL: u32 = 30;
const DEPTH: u32 = 128;
const TOP: u32 = 14;

/// fixture: soil rows 1–2, a rock wall at x 30 (rows 3–14) over every row of z, and a rock
/// pillar at x 24–25, z 60–67 (rows 3–15) in front of it.
fn world() -> World {
    let mut w = World::empty(VoxelConfig { width: 48, height: 16, depth: DEPTH, voxel_m: V, seed: 5, day: DayClock { start_hour: 10.0, ..DayClock::default() }, soil_hold_deg: 0.0, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..48_i64 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 3..=TOP {
            w.apply(WorldCommand::SetMaterial { x: i64::from(WALL), y, z, material: Material::Rock });
        }
        if (60..68).contains(&z) {
            for x in 24..=25 {
                for y in 3..=15 {
                    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
    }
    w
}

/// A vine on the wall's −x side over rows `3..=top` of z `zs`, every face in fruit at a stock
/// that varies (so a patch sum depends on which faces it holds): its id and face count.
fn vine(flora: &mut Flora, world: &World, zs: std::ops::Range<u32>, top: u32, extra: usize) -> (u64, usize) {
    let first = Face::new(WALL, 3, zs.start, FaceDir::NegX);
    let id = flora.seed_vine(world, VineSeed { root: Site { x: WALL - 1, y: 2, z: zs.start }, first, reserve: 100.0, lineage: None }).expect("fixture: a vine");
    let mut faces = vec![first];
    for z in zs.clone() {
        for y in 3..=top {
            let f = Face::new(WALL, y, z, FaceDir::NegX);
            if f != first && flora.cover_face(world, id, f, 0.7) {
                faces.push(f);
            }
        }
    }
    // `extra` faces of the next row up, to land the count where it is wanted.
    for z in zs.take(extra) {
        let f = Face::new(WALL, top + 1, z, FaceDir::NegX);
        assert!(flora.cover_face(world, id, f, 0.7), "fixture: an extra face");
        faces.push(f);
    }
    for (k, &f) in faces.iter().enumerate() {
        assert!(flora.set_spur(f, SpurPhase::Fruit, 1e-3 * (1.0 + 0.37 * (k % 5) as f64 + 0.011 * (k % 13) as f64)), "fixture: fruit");
    }
    (id, faces.len())
}

fn larvae(fauna: &mut Fauna, host: LarvaHost, site: Site) {
    let sc = fauna.config().founder(Founder::Bellwing).core;
    let (count, organic) = (400.0, 400.0 * 2e-4);
    let c = Cohort { count, organic, mineral: sc.n_tissue * organic, energy: sc.energy_density * organic, age_s: sc.reproduction.incubation_s + 100.0, unfed_s: 0.0, mother: None, dose: 0.0 };
    fauna.introduce_larvae(Founder::Bellwing, host, site, None, c);
}

/// Every body's offers at several ranges, both with and without patches, new against main's,
/// at `threads` in the core; returns main's counts over the run and its longest offer list
/// (the list the patch sums run over; the line tests ran over one at least as long).
fn compare(world: &World, flora: &Flora, fauna: &mut Fauna, threads: usize, what: &str) -> (Stats, usize) {
    fauna.set_pool_threads(threads);
    let view = world.view();
    let fv = flora.view();
    let mut stats = Stats::default();
    let mut longest = 0;
    for i in 0..fauna.animals().len() {
        for range in [50.0, 6.0, 3.0] {
            for patches in [true, false] {
                let want = main_fruit_offers_from(&fauna.see(), i, &view, &fv, range, patches, None, &mut stats);
                longest = longest.max(want.as_ref().map_or(0, Vec::len));
                let got = fruit_offers_from(&fauna.see(), i, &view, &fv, range, patches, None);
                assert_eq!(format!("{got:?}"), format!("{want:?}"), "{what}: body {i}, range {range}, patches {patches}, {threads} threads");
                let via = fruit_offers(&*fauna, i, &view, &fv, range, patches);
                assert_eq!(format!("{via:?}"), format!("{want:?}"), "{what}: body {i} through the index, range {range}, patches {patches}, {threads} threads");
            }
        }
    }
    (stats, longest)
}

/// The long wall: seedporters back from it facing it, some behind the pillar, one facing away.
fn long_wall(threads: usize) {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    let (wall, n) = vine(&mut flora, &world, 0..DEPTH, 14, 0);
    assert!(n >= 6 * 256, "fixture: {n} fruit faces, six pool jobs at 8 threads");
    let mut fauna = Fauna::new(crate::larva::insect_config());
    larvae(&mut fauna, LarvaHost::Vine(wall), Site { x: WALL - 1, y: 2, z: 0 });
    let half_pi = std::f64::consts::FRAC_PI_2;
    for (x, z, h) in [(10_u32, 64_u32, half_pi), (20, 64, half_pi), (16, 40, half_pi + 0.2), (22, 90, half_pi - 0.3), (27, 64, half_pi), (12, 20, -half_pi)] {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder: Founder::Seedporter, stores: StartingStores::HUNGRY, heading_rad: h }), "fixture: a seedporter at ({x}, {z})");
    }
    let (stats, longest) = compare(&world, &flora, &mut fauna, threads, "the long wall");
    assert!(longest >= 2 * 256, "fixture: one body's clear offers split into pool jobs ({longest})");
    // From main's own run: lists long enough to split, lines blocked, larvae merged.
    assert!(stats.seen >= 2 * 512, "fixture: many offers seen ({stats:?})");
    assert!(stats.clear >= 512 && stats.seen > stats.clear && stats.blocked_vine > 0, "fixture: offers kept and dropped by the line ({stats:?})");
    assert!(stats.merged_clear > 0, "fixture: larvae merged into a clear offer ({stats:?})");
}

/// A short vine of exactly `n` fruit faces, a seedporter facing it close up.
fn short_vine(n: usize, threads: usize) {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    // 46 rows of z × 11 rows = 506 faces, plus `n - 506` more on row 14.
    let (id, got) = vine(&mut flora, &world, 0..46, 13, n - 506);
    assert_eq!(got, n, "fixture: {n} faces");
    let mut fauna = Fauna::new(crate::larva::insect_config());
    larvae(&mut fauna, LarvaHost::Vine(id), Site { x: WALL - 1, y: 2, z: 0 });
    for (x, z) in [(14_u32, 23_u32), (22, 10)] {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder: Founder::Seedporter, stores: StartingStores::HUNGRY, heading_rad: std::f64::consts::FRAC_PI_2 }), "fixture: a seedporter");
    }
    let (stats, _) = compare(&world, &flora, &mut fauna, threads, &format!("{n} faces"));
    assert!(stats.seen > 0, "fixture: offers seen ({stats:?})");
}

fn pool(n: usize) {
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(n).build());
    assert_eq!(crate::par::pool_threads(), n, "the pool was built with {n} workers (run under nextest: one process per test)");
}

#[test]
fn fruit_offers_off_a_pool_of_2_are_mains() {
    pool(2);
    long_wall(1);
    long_wall(2);
    short_vine(511, 2);
    short_vine(513, 2);
}

#[test]
fn fruit_offers_off_a_pool_of_8_are_mains() {
    pool(8);
    long_wall(8);
    long_wall(3);
    short_vine(511, 8);
    short_vine(513, 8);
}
