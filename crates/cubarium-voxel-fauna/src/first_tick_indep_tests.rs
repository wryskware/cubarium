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
//! LOAD-EQUAL: a world saved and loaded mid-run steps as the same world never saved (every
//! kind the scene holds, a save at every tick of a plant clock, one thread and eight).

use super::beacon_live_tests::scene;
use super::*;
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{Face, Flora, Site};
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
    let decoded = cubarium_voxel_flora::snapshot::decode_unindexed(&cubarium_voxel_flora::snapshot::encode(&flora)).expect("decodes");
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

/// Read the layers back, prepare the animals on the loaded world as `Sim::new` does (their
/// routes, and since LOAD-EQUAL their scent field on the loaded terrain) and give every
/// founder body its heuristic again (the one safe load's work, done here as the fixture did
/// it at introduction).
fn load(b: &Bytes) -> (World, Flora, Fauna) {
    let world = World::load(&b.0).expect("world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&b.1, &world).expect("flora loads");
    let mut fauna = Fauna::load(&b.2).expect("fauna loads");
    fauna.prepare_routes(&world.view(), 1);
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
    BEACON_RANGE_MIN_TEST.store(0, Ordering::Relaxed);
    cubarium_voxel_flora::cover::FORCE_FACE_SCAN.store(false, Ordering::Relaxed);
    (save(&world, &flora, &fauna), unindexed)
}

/// **A loaded world steps to the same bytes at one thread and at eight, and on the old
/// paths.** The scene with bellwings and seedporters, run, saved, loaded and stepped through
/// the first tick (a full beacon build; since LOAD-EQUAL on the layer the load indexed) and on
/// past several plant steps. Three runs from the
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
        // LOAD-EQUAL: the load indexes the cover, so the first tick reads the blooms of the
        // world never saved (FIRST-TICK's unindexed face map is no longer a load's path).
        assert!(!unindexed, "seed {seed}: the load indexed the plants' layer");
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

// ------------------------------------------------------------ LOAD-EQUAL

/// The beacon scene with every kind it can hold at work: bellwings and seedporters (flyers at
/// flowers, gliders roosting on the vine), lanternjaws, frondgrazers, littershredders,
/// capgnawers and ripple-snails, a Veilhound pack on a den, bellwing larvae on the vine and
/// buried lanternjaw and bellwing clutches, each body on its heuristic; on one thread from its
/// introduction for `ticks`. The kinds that took, by name.
fn rich(seed: u64, ticks: u32) -> (World, Flora, Fauna, Vec<&'static str>) {
    let (mut world, mut flora, faces, ..) = scene(seed);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let d = world.config().depth;
    let kinds = [
        Founder::Bellwing,
        Founder::Seedporter,
        Founder::Lanternjaw,
        Founder::Browser,
        Founder::Blind,
        Founder::Capgnawer,
        Founder::RippleSnail,
    ];
    for k in 0..21u32 {
        let founder = kinds[k as usize % kinds.len()];
        let (x, z) = (2 + (k * 7) % 26, (k * 5) % d);
        fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder, stores: StartingStores::FULL, heading_rad: 0.3 * f64::from(k) });
    }
    let den = Site { x: 14, y: 3, z: 6 };
    let pack = fauna.apply(&world, Command::FoundPack { den, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: 0.0 });
    for (lineage, x) in [(Founder::Lanternjaw, 6u32), (Founder::Bellwing, 20)] {
        fauna.apply(&world, Command::BuryClutch { site: Site { x, y: 3, z: 3 }, lineage, eggs: 4 });
    }
    let vine = flora.view().cover.vines()[0].id;
    let sc = fauna.config().founder(Founder::Bellwing).core;
    let organic = 20.0 * 2.0 * sc.reproduction.egg_organic;
    let cohort = crate::larva::Cohort {
        count: 20.0,
        organic,
        mineral: sc.n_tissue * organic,
        energy: sc.energy_density * organic,
        age_s: sc.reproduction.incubation_s + 1.0,
        unfed_s: 0.0,
        mother: None,
    };
    let root = Site { x: faces[0].x - 1, y: faces[0].y - 1, z: faces[0].z };
    fauna.introduce_larvae_on(&flora, Founder::Bellwing, crate::larva::LarvaHost::Vine(vine), root, Some(faces[0]), cohort);
    drive(&mut fauna);
    let mut took = Vec::new();
    for f in kinds.iter().chain([&Founder::Chorister]) {
        if fauna.animals().iter().any(|a| a.founder == Some(*f)) {
            took.push(if *f == Founder::Chorister { "Veilhound" } else { f.name() });
        }
    }
    if pack {
        took.push("a pack");
    }
    if !fauna.view().clutches.is_empty() {
        took.push("clutches");
    }
    for _ in 0..ticks {
        tick(&mut world, &mut flora, &mut fauna, 1);
    }
    (world, flora, fauna, took)
}

/// **A world saved and loaded mid-run steps as the world never saved** (LOAD-EQUAL). From one
/// running world (`rich`), the world never saved is stepped on and its three layers' bytes
/// kept after every tick; a save taken at each tick of one plant clock (the plants step every
/// fifth tick: a save just before, on and after a plant step) is loaded as a load does it (the
/// layers read back, every body given its heuristic) and stepped beside it. World, plant and
/// animal bytes are equal after every tick, at one thread and at eight, on three seeds.
///
/// Before LOAD-EQUAL (2026-11-30, seed 5 of the bellwing and seedporter scene) a load
/// differed from tick 1: the plants' cover read every flower face as its own bloom until the
/// plants stepped (35 flower beacons against 14), the bodies lost what they were in the middle
/// of (a flyer's flush, a seedporter's check walk, among the side state a save dropped), and
/// every heuristic started its memory afresh (a re-driven run that never saved differs from
/// tick 1 too: `heuristic_memory_carries_the_world_not_a_fresh_heuristic`).
#[test]
fn a_world_saved_and_loaded_mid_run_steps_as_the_world_never_saved() {
    const BEFORE: u32 = 36;
    const AFTER: u32 = 30;
    let clock = 5u32;
    let pool = pool_of_eight();
    assert!(pool >= 2, "the compute pool has workers ({pool})");
    let mut cases = 0;
    for seed in [5u64, 41, 23] {
        for threads in [1usize, 8] {
            let (mut world, mut flora, mut fauna, took) = rich(seed, BEFORE);
            for want in ["bellwing", "seedporter", "lanternjaw"] {
                assert!(took.iter().any(|t| t.contains(want)), "fixture {seed}: {want} in the scene ({took:?})");
            }
            let mut kept = vec![save(&world, &flora, &fauna)];
            for _ in 0..clock + AFTER {
                tick(&mut world, &mut flora, &mut fauna, threads);
                kept.push(save(&world, &flora, &fauna));
            }
            assert_ne!(kept[0], kept[kept.len() - 1], "fixture {seed}: the world moved");
            for at in 0..clock as usize {
                let (mut w, mut f, mut a) = load(&kept[at]);
                for t in 1..=AFTER as usize {
                    tick(&mut w, &mut f, &mut a, threads);
                    let got = save(&w, &f, &a);
                    let want = &kept[at + t];
                    let what = format!("seed {seed}, {threads} threads, saved {at} ticks into the plant clock, {t} ticks after the load ({took:?})");
                    assert!(got.0 == want.0, "{what}: the world's bytes differ");
                    assert!(got.1 == want.1, "{what}: the plants' bytes differ");
                    assert!(got.2 == want.2, "{what}: the animals' bytes differ");
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 30);
}

/// **The heuristics' memory is part of the world** (LOAD-EQUAL): the same running world with
/// every body handed a fresh heuristic steps otherwise than the world itself (the oracle that
/// the memory is load-bearing, so the equality above is not vacuous), and a save and load
/// carries it: the loaded world steps as the world itself.
#[test]
fn heuristic_memory_carries_the_world_not_a_fresh_heuristic() {
    let (world, flora, fauna, _) = rich(5, 36);
    let saved = save(&world, &flora, &fauna);
    let run = |(mut w, mut f, mut a): (World, Flora, Fauna)| -> Vec<u8> {
        for _ in 0..20 {
            tick(&mut w, &mut f, &mut a, 1);
        }
        a.save()
    };
    let mut fresh = fauna.clone();
    drive(&mut fresh);
    let fresh = run((world.clone(), flora.clone(), fresh));
    let loaded = run(load(&saved));
    let itself = run((world, flora, fauna));
    assert!(fresh != itself, "fixture: a fresh heuristic steps otherwise");
    assert!(loaded == itself, "the loaded world steps as the world never saved");
}

// LOAD-EQUAL bisect (temporary).
#[test]
#[ignore = "bisect"]
fn load_equal_bisect_animals() {
    std::thread::Builder::new().stack_size(1 << 30).spawn(bisect_body).expect("thread").join().expect("bisect");
}

fn bisect_body() {
    let (world, flora, fauna, _) = rich(5, 36);
    let saved = save(&world, &flora, &fauna);
    let run = |(mut w, mut f, mut a): (World, Flora, Fauna)| -> Vec<Vec<u8>> {
        let mut out = vec![];
        for _ in 0..20 {
            tick(&mut w, &mut f, &mut a, 1);
            out.push(a.save());
        }
        out
    };
    let mut arms: Vec<(String, Vec<Vec<u8>>)> = Vec::new();
    arms.push(("as loaded".into(), run(load(&saved))));
    macro_rules! core { ($($f:ident),*) => {$(
        let (w, f, mut a) = load(&saved);
        a.core_mut().$f = fauna.core().$f.clone();
        arms.push((format!("core {}", stringify!($f)), run((w, f, a))));
    )*}; }
    macro_rules! side { ($($f:ident),*) => {$(
        let (w, f, a) = load(&saved);
        let mut r = a.roster().clone();
        r.side_sync().0.$f = fauna.roster().side().$f.clone();
        let mut b = Fauna::from_parts(a.core().clone(), r);
        drive(&mut b);
        arms.push((format!("side {} ({} held)", stringify!($f), fauna.roster().side().$f.len()), run((w, f, b))));
    )*}; }
    core!(world_geometry, world_wrap, anchored_aside, colony_events, strike_intents, born_by_founder, lay_refusals_by_founder, census_readout, larva_laying, grid_scratch, night, horizon, day_phase, tap, seed_voids, pack_events, open_air, pack_routes, route_l0, route_water, route_resolved, route_stats, route_versions, route_field_check, route_export, place_queries, scent, beacons, light_bodies, carcass_sites, face_sky, calls, last_call, check_tally, check_pruned, roam_tally, harm_tally, pool_threads, forage_tally, lead_give_ups, herd_tally, ledges, maps, wade_outs, nest, nest_seek_tally, host_switch, hatch_quest_tally, pack_paths, den_paths, pup_den_paths);
    side!(ls_teach, place_cache, pack_hint, hound_teach, hunt_paths);
    let reference = run((world, flora, fauna));
    for (name, got) in arms {
        eprintln!("{name}: {:?}", got.iter().zip(&reference).position(|(g, r)| g != r));
    }
}
