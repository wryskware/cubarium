//! **FIRST-TICK-TESTS (independent pass): the first tick's shortcuts answer what the slow
//! paths answered.**
//!
//! FIRST-TICK made two first-tick-after-a-load paths cheaper: a full beacon build reads its
//! stands and blooms in ranges on the compute pool, folded back in order
//! ([`Beacons::build_split`]), and an unindexed cover's face lookups read a face map
//! (`cubarium_voxel_flora::Cover`). The oracles here are the serial build (one thread, one
//! range: the old loop) and the old scan (the flora's `FORCE_FACE_SCAN` test switch), never a
//! number this code printed:
//! - the split build is the serial build, bit for bit, at every thread count and at range
//!   sizes that put the stand and bloom counts below, at and just over one range and its
//!   multiples, cold and warm, and after a partial and a whole clear of the world's sky memo;
//! - a small world with flowers, bellwings and seedporters, saved, loaded and stepped, saves the
//!   same bytes at one thread and at eight, with ranges of one (every build split), and the
//!   same bytes on the old paths (the scan, no split).
//! A characterisation, ignored because it fails: a world saved and loaded mid-run against the
//! same world never saved.

use super::beacon_live_tests::scene;
use super::*;
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{Face, Flora};
use std::sync::atomic::Ordering;

type Built = (Vec<Beacon>, Vec<f64>, Vec<Source>, Vec<(u32, Face)>);

/// A build with every float as its bits, so that equality is bit for bit.
fn bits(b: &Built) -> (Vec<Beacon>, Vec<[u64; 5]>, Vec<u64>, Vec<Source>, Vec<(u32, Face)>) {
    let floats = b.0.iter().map(|x| [x.x, x.y_m, x.z, x.sky, x.power].map(f64::to_bits)).collect();
    (b.0.clone(), floats, b.1.iter().map(|x| x.to_bits()).collect(), b.2.clone(), b.3.clone())
}

fn build(world: &World, flora: &Flora, split: (usize, usize)) -> Built {
    let (view, fv) = (world.view(), flora.view());
    let full = FaunaConfig::default().scent.nectar_full;
    Beacons::build_split(&view, &fv, full, fv.cover.flower_phase_in_slots(), split)
}

/// The serial build on a fresh copy of `world` (an empty sky memo: every sky marched anew).
fn serial(world: &World, flora: &Flora) -> Built {
    build(&world.clone(), flora, (1, usize::MAX))
}

/// The blooms a full build reads: the distinct blooms of the faces in their flower phase.
fn bloom_count(flora: &Flora) -> usize {
    let cover = flora.view().cover;
    let names: std::collections::BTreeSet<Face> = cover.flower_phase_in_slots().map(|(_, f)| cover.bloom_of(f.face)).collect();
    names.len()
}

/// The compute pool at eight workers (the first call in a process makes it).
fn pool_of_eight() -> usize {
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(8).build());
    crate::par::pool_threads()
}

/// The stepped plant layer (blooms indexed) and the same layer decoded (each flower face its
/// own bloom until the plants step).
fn layers(seed: u64) -> (World, Flora, Flora) {
    let (world, flora, ..) = scene(seed);
    let decoded = cubarium_voxel_flora::snapshot::decode(&cubarium_voxel_flora::snapshot::encode(&flora)).expect("decodes");
    (world, flora, decoded)
}

/// **The split build is the serial build at every range boundary.** For a layer with `n`
/// stands and `b` blooms, ranges of `c + 1`, `c`, `c - 1`, `c / 2`, `(c - 1) / 2`, `c / 3`
/// (`c` each of `n` and `b`), 1, 2 and 3 put each count below, at and just over one range and
/// its multiples; 1, 2, 3, 8 and 64 threads (64: more than any split has ranges). Each split
/// build runs on a fresh copy of the world (a cold sky memo, every sky marched inside the
/// split) and again on the memo it filled (warm).
#[test]
fn the_split_beacon_build_is_the_serial_build_at_every_range_boundary() {
    let pool = pool_of_eight();
    assert!(pool >= 2, "the compute pool has workers ({pool})");
    let mut split_cases = 0;
    for seed in [5u64, 41] {
        let (world, stepped, decoded) = layers(seed);
        for (what, layer) in [("stepped", &stepped), ("decoded", &decoded)] {
            let n = layer.view().stands.len();
            let b = bloom_count(layer);
            assert!(n >= 6, "fixture {seed} {what}: stands ({n})");
            let want = serial(&world, layer);
            assert!(want.0.iter().any(|x| x.kind == BeaconKind::Flower) && want.2.iter().any(|s| matches!(s, Source::Bloom { .. })), "fixture {seed} {what}: stand and bloom beacons");
            let mut mins: Vec<usize> = vec![1, 2, 3];
            for c in [n, b] {
                mins.extend([c + 1, c, c.saturating_sub(1), c / 2, c.saturating_sub(1) / 2, c / 3]);
            }
            mins.retain(|&m| m > 0);
            mins.sort_unstable();
            mins.dedup();
            for threads in [1usize, 2, 3, 8, 64] {
                for &min in &mins {
                    if crate::par::ranges(n, threads, min).len() > 1 || crate::par::ranges(b, threads, min).len() > 1 {
                        split_cases += 1;
                    }
                    let fresh = world.clone();
                    let cold = build(&fresh, layer, (threads, min));
                    assert_eq!(bits(&cold), bits(&want), "seed {seed} {what} ({n} stands, {b} blooms): {threads} threads, ranges of {min}, cold sky");
                    let warm = build(&fresh, layer, (threads, min));
                    assert_eq!(bits(&warm), bits(&want), "seed {seed} {what}: {threads} threads, ranges of {min}, warm sky");
                }
            }
        }
    }
    assert!(split_cases > 20, "the cases split into several ranges ({split_cases})");
}

/// **After a partial and a whole clear of the sky memo, the split build reads the new skies.**
/// The memo is warmed by a split build; a rock set one cell above a flowering stand (a small
/// sky cone: the memo empties that cone only) changes that stand's sky; then a roof over the
/// whole world (a cone over all of it: the memo empties whole, lazily, on the next read, which
/// here is eight workers at once). After each edit the split build on the warm, cleared memo
/// equals the serial build on a fresh copy of the edited world, and differs from the build
/// before the edit (so a stale memo would show).
#[test]
fn after_a_partial_and_a_whole_sky_memo_clear_the_split_build_reads_the_new_skies() {
    let pool = pool_of_eight();
    assert!(pool >= 2, "the compute pool has workers ({pool})");
    let split = (8, 1);
    for seed in [5u64, 41] {
        let (world, stepped, decoded) = layers(seed);
        for (what, layer) in [("stepped", &stepped), ("decoded", &decoded)] {
            let mut world = world.clone();
            let c = world.config().clone();
            let before = build(&world, layer, split);
            assert_eq!(bits(&before), bits(&serial(&world, layer)), "seed {seed} {what}: before the edits");

            // Partial: one rock a few cells over the first flowering stand.
            let st = *layer.view().stands.iter().find(|s| s.nectar > 0.0).expect("fixture: a stand in flower");
            let top = (st.site.y + 6).min(c.height - 2);
            world.apply(WorldCommand::SetMaterial { x: i64::from(st.site.x), y: top, z: st.site.z, material: Material::Rock });
            let got = build(&world, layer, split);
            let truth = serial(&world, layer);
            assert_eq!(bits(&got), bits(&truth), "seed {seed} {what}: after a partial clear");
            assert_ne!(bits(&truth), bits(&before), "fixture {seed} {what}: the rock changes a sky");

            // Whole: a roof over every column, two rows under the top.
            for z in 0..c.depth {
                for x in 0..i64::from(c.width) {
                    world.apply(WorldCommand::SetMaterial { x, y: c.height - 2, z, material: Material::Rock });
                }
            }
            let got_whole = build(&world, layer, split);
            let truth_whole = serial(&world, layer);
            assert_eq!(bits(&got_whole), bits(&truth_whole), "seed {seed} {what}: after a whole clear");
            assert_ne!(bits(&truth_whole), bits(&truth), "fixture {seed} {what}: the roof changes the skies");
        }
    }
}

// ------------------------------------------------------------ a loaded world, stepped

/// The three layers' saved bytes.
type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

fn save(world: &World, flora: &Flora, fauna: &Fauna) -> Bytes {
    (world.save(), cubarium_voxel_flora::snapshot::encode(flora), fauna.save())
}

/// Read the layers back and give every founder body its heuristic again (the one safe load's
/// work, done here as the fixture did it at introduction).
fn load(b: &Bytes) -> (World, Flora, Fauna) {
    let world = World::load(&b.0).expect("world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&b.1, &world).expect("flora loads");
    let mut fauna = Fauna::load(&b.2).expect("fauna loads");
    drive(&mut fauna);
    (world, flora, fauna)
}

fn drive(fauna: &mut Fauna) {
    let teachers = fauna.config.teachers;
    let bodies: Vec<(u64, Founder)> = fauna.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    for (id, f) in bodies {
        fauna.set_controller(id, crate::heuristic(f, teachers));
    }
}

/// One tick in the schedule's order: water, the plant clock, the animals.
fn tick(world: &mut World, flora: &mut Flora, fauna: &mut Fauna, threads: usize) {
    world.step();
    flora.step_clocked(world, threads);
    fauna.step_with(world, flora, threads);
}

/// The beacon scene with bellwings (flower beacons, vine perches) and seedporters (vine
/// climbers, gliders) at work, run `ticks` on one thread from their introduction.
fn running(seed: u64, ticks: u32) -> (World, Flora, Fauna) {
    let (mut world, mut flora, ..) = scene(seed);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let teachers = fauna.config.teachers;
    let d = world.config().depth;
    for k in 0..10u32 {
        let founder = if k % 2 == 0 { Founder::Bellwing } else { Founder::Seedporter };
        let (x, z) = (4 + 3 * k, (k * 5) % d);
        if fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder, stores: StartingStores::FULL, heading_rad: 0.0 }) {
            let id = fauna.animals().last().expect("introduced").id;
            fauna.set_controller(id, crate::heuristic(founder, teachers));
        }
    }
    let count = |f: Founder| fauna.animals().iter().filter(|a| a.founder == Some(f)).count();
    assert!(count(Founder::Bellwing) >= 3 && count(Founder::Seedporter) >= 3, "fixture: bellwings and seedporters");
    for _ in 0..ticks {
        tick(&mut world, &mut flora, &mut fauna, 1);
    }
    (world, flora, fauna)
}

/// Whether the plant layer reads every flower face as its own bloom (as an unindexed layer
/// does).
fn blooms_unindexed(flora: &Flora) -> bool {
    let cover = flora.view().cover;
    cover.flower_phase_in_slots().all(|(_, f)| cover.bloom_of(f.face) == f.face)
}

/// Ticks run before the save: the animals are out at work, and the first tick after the load
/// is not a plant step (checked), so the animals read the unindexed layer first.
const BEFORE: u32 = 41;
/// Ticks stepped after the load: past several plant steps (the layer indexed on the first).
const AFTER: u32 = 40;

/// Step a load of `saved` `AFTER` ticks at `threads`, with ranges of `min` for the beacon
/// builds and the face scan forced or not; the saved bytes, and whether the plants' layer was
/// still unindexed when the animals read it on the first tick.
fn stepped_load(saved: &Bytes, threads: usize, min: usize, scan: bool) -> (Bytes, bool) {
    /// Both switches back at their defaults when dropped, a panic included (REVIEW-SIM-FIX:
    /// they are process globals; nextest runs each test in its own process, `cargo test` not).
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            BEACON_RANGE_MIN_TEST.store(0, Ordering::Relaxed);
            cubarium_voxel_flora::cover::FORCE_FACE_SCAN.store(false, Ordering::Relaxed);
        }
    }
    let _restore = Restore;
    BEACON_RANGE_MIN_TEST.store(min, Ordering::Relaxed);
    cubarium_voxel_flora::cover::FORCE_FACE_SCAN.store(scan, Ordering::Relaxed);
    let (mut world, mut flora, mut fauna) = load(saved);
    world.step();
    flora.step_clocked(&mut world, threads);
    let unindexed = blooms_unindexed(&flora);
    fauna.step_with(&world, &mut flora, threads);
    for _ in 1..AFTER {
        tick(&mut world, &mut flora, &mut fauna, threads);
    }
    (save(&world, &flora, &fauna), unindexed)
}

/// **A loaded world steps to the same bytes at one thread and at eight, and on the old
/// paths.** The scene with bellwings and seedporters, run, saved, loaded and stepped through
/// the first tick (the animals reading the unindexed layer: its face map, every flower face
/// its own bloom, a full beacon build) and on past several plant steps. Three runs from the
/// same bytes: the old paths (the scan forced, every build one range, one thread); one thread
/// with ranges of one; eight threads with ranges of one (every full build split over the pool).
/// All three save the same bytes.
#[test]
fn a_loaded_world_steps_to_the_same_bytes_at_one_and_eight_threads_and_on_the_old_paths() {
    for seed in [5u64, 41] {
        let (world, flora, fauna) = running(seed, BEFORE);
        assert!(!blooms_unindexed(&flora), "fixture {seed}: the running layer's blooms span several faces");
        let saved = save(&world, &flora, &fauna);
        // The old paths first, before any pool exists in this process.
        let (old, unindexed) = stepped_load(&saved, 1, usize::MAX, true);
        assert!(unindexed, "fixture {seed}: the first tick after the load is not a plant step");
        let (one, _) = stepped_load(&saved, 1, 1, false);
        let pool = pool_of_eight();
        assert!(pool >= 2, "the compute pool has workers ({pool})");
        let (eight, _) = stepped_load(&saved, 8, 1, false);
        assert_ne!(old, saved, "fixture {seed}: the world moved");
        for (what, got) in [("one thread", &one), ("eight threads", &eight)] {
            assert!(got.0 == old.0, "seed {seed}, {what}: the world's bytes differ from the old paths'");
            assert!(got.1 == old.1, "seed {seed}, {what}: the plants' bytes differ from the old paths'");
            assert!(got.2 == old.2, "seed {seed}, {what}: the animals' bytes differ from the old paths'");
        }
    }
}

/// **Characterisation (older than FIRST-TICK): a world saved and loaded mid-run against the
/// same world never saved.** Until the plants' first step after a load, `bloom_of` names every
/// flower face its own bloom, so the first beacon build after a load lists more flower beacons
/// than the running world's. Does the loaded world then step to other bytes, and is that list
/// the cause? From one running world, every mix of each layer carried on in memory (a clone)
/// or read back from its bytes, every body given a fresh heuristic as a load does; each is
/// stepped beside the all-in-memory run, and the first tick whose saved bytes differ is
/// named per layer. The full load is asserted equal to the run never saved.
///
/// Found 2026-11-30 (seed 5, 41 ticks run, 40 stepped): it is not. Loading the world alone
/// changes nothing. Loading the plants alone gives 35 flower beacons on the first tick against
/// 14 and differs from tick 1; the same with the plants indexed before that tick gives 14 and
/// never differs, so the unindexed blooms are the plants' whole share. Loading the animals
/// alone also differs from tick 1 (their bytes read back and saved again are the same, and
/// preparing their routes as `Sim::new` does changes nothing): a second cause in the animals'
/// unsaved state. Run with `--run-ignored only --no-capture` for the table.
#[test]
#[ignore = "characterisation: a world saved and loaded mid-run diverges from tick 1 (the plants' unindexed blooms, and unsaved animal state); see the doc"]
fn a_world_saved_and_loaded_mid_run_steps_as_the_world_never_saved() {
    let (world, flora, fauna) = running(5, BEFORE);
    let saved = save(&world, &flora, &fauna);
    let (lw, _, la) = load(&saved);
    // `(world, plants, animals)` read back from bytes, or carried on in memory.
    let arm = |w: bool, f: bool, a: bool| -> (World, Flora, Fauna) {
        let mut fauna = if a { la.clone() } else { fauna.clone() };
        drive(&mut fauna);
        (
            if w { lw.clone() } else { world.clone() },
            if f { cubarium_voxel_flora::snapshot::decode_in_world(&saved.1, &lw).expect("flora loads") } else { flora.clone() },
            fauna,
        )
    };
    let run = |(mut w, mut f, mut a): (World, Flora, Fauna)| -> (usize, Vec<Bytes>) {
        tick(&mut w, &mut f, &mut a, 1);
        let flowers = a.beacons.list.iter().filter(|b| b.kind == BeaconKind::Flower).count();
        let mut out = vec![save(&w, &f, &a)];
        for _ in 1..AFTER {
            tick(&mut w, &mut f, &mut a, 1);
            out.push(save(&w, &f, &a));
        }
        (flowers, out)
    };
    let (ref_flowers, reference) = run(arm(false, false, false));
    let first_diff = |got: &[Bytes]| -> String {
        let at = |k: usize| got.iter().zip(&reference).position(|(g, r)| [g.0 != r.0, g.1 != r.1, g.2 != r.2][k]);
        let name = |o: Option<usize>| o.map_or("never".to_string(), |t| format!("tick {}", t + 1));
        format!("world {}, plants {}, animals {}", name(at(0)), name(at(1)), name(at(2)))
    };
    let mut report = format!("in memory: {ref_flowers} flower beacons on the first tick");
    let mut full_equal = true;
    // `(world, plants, animals)` loaded; then the plants indexed before the first tick (a crop
    // of a face no vine covers: the index built, nothing else changed), and the animals' routes
    // prepared as `Sim::new` prepares a loaded layer's.
    let arms = [
        (true, false, false, false, false),
        (false, true, false, false, false),
        (false, true, false, true, false),
        (false, false, true, false, false),
        (false, false, true, false, true),
        (true, true, true, false, false),
        (true, true, true, true, true),
    ];
    for (w, f, a, index, routes) in arms {
        let (lw, mut lf, mut la) = arm(w, f, a);
        if index {
            assert!(lf.crop(Face::new(0, 0, 0, cubarium_voxel_flora::FaceDir::NegX), 1.0).is_none(), "fixture: an uncovered face");
            assert!(!blooms_unindexed(&lf), "the crop indexed the plants' layer");
        }
        if routes {
            la.prepare_routes(&lw.view(), 1);
        }
        let (flowers, got) = run((lw, lf, la));
        let mut read = [("world", w), ("plants", f), ("animals", a)].iter().filter(|x| x.1).map(|x| x.0).collect::<Vec<_>>().join("+");
        if index {
            read += ", plants indexed";
        }
        if routes {
            read += ", routes prepared";
        }
        report += &format!("\n  {read} loaded: {flowers} flower beacons on the first tick; first difference: {}", first_diff(&got));
        if w && f && a && !index && !routes {
            full_equal = got == reference;
        }
    }
    report += &format!("\n  the animals' bytes read back and saved again are the same: {}", la.save() == saved.2);
    eprintln!("{report}");
    assert!(full_equal, "the loaded world diverged from the running one:\n{report}");
}
