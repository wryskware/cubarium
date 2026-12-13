//! **ANIMAL-WARM, independent tests.** Before the animals observe, the controller stage brings
//! its shared caches up side by side on the compute pool (`controllers::warm_beside`): the
//! beacons; the flowers' heads ("blooms"); the sight grid ("live grid"); the walking
//! lineages' route graphs and then the ripple-snail's water map. The requirements:
//!
//! - R1: nothing any animal does depends on the thread count (WORKING_POLICY.md, "Write
//!   discipline"): a small living world stepped at one thread and at several ends every tick
//!   with the same animal layer (its save: the whole roster and the ledger), the same plant
//!   layer and the same world.
//! - R2: a terrain edit between ticks is taken up by every cache: R1 still holds after it,
//!   and what the animals read of the caches is what a fresh build on the edited world gives
//!   (the route graphs, the water map's graph, a roofed flower's sky).
//! - R3: the caches the stage leaves are those a fresh build gives: the beacons are read at
//!   this tick whenever a lineage that reads them is due, and (with the `profile` feature)
//!   the crate's patch-versus-rebuild oracles book no mismatch.
//!
//! The expectations come from those rules and from what the edit means (a wall cuts the
//! step across it; a roof darkens the sky over a flower), never from today's output.
//!
//! **The worker pool is process-global**: the first stage stepped with more than one thread
//! sizes it, and a one-thread stage builds none and runs every job on the calling thread, so
//! the one-thread twin beside a several-thread twin in one test is an independent reference.
//! The project runs tests under nextest, one process per test, so each test here sizes its
//! own pool (two threads in one test, four in another). Under a plain `cargo test` the first
//! test to run sizes the pool for all of them; the comparisons still hold, but the two-worker
//! case is then not what it says.
//!
//! Every stepping loop runs under a watchdog thread, so a pool that deadlocks (a job waiting
//! on a nested scope no worker is free to run) fails with a message instead of hanging.

use std::sync::mpsc;
use std::time::Duration;

use super::predation_fixture::{animal_mut, at_hour, SURFACE_M, SURFACE_Y};
use crate::{Command, Fauna, FaunaConfig, Founder, Pose, StartingStores, State};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species as Plant};

/// The wall the edit raises: column `x = WALL_X` across the whole depth, rock from just above
/// the soil to three voxels up (no lineage here steps up three voxels).
const WALL_X: u32 = 16;
const WALL_TOP: u32 = SURFACE_Y + 3;
/// The bloomcrown the edit roofs over, and the roof: the plain's top row over a 5 × 5 patch
/// centred on it.
const ROOFED: (i64, u32) = (9, 2);
const ROOF_Y: u32 = 7;
/// The pond the ripple-snail lives beside: the surface soil dug out and filled with water.
const POND_X: std::ops::RangeInclusive<u32> = 30..=33;
const POND_Z: std::ops::RangeInclusive<u32> = 3..=7;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Clock {
    /// The plant layer stepped in slices (the game's way: `plant_slices` > 1).
    Spread,
    /// The plant layer stepped whole.
    Whole,
}

/// The mixed world: watered soil, a pond, bloomcrowns and lanternberries in flower; grazers, a
/// seedporter, a capgnawer and a lanternjaw (a hunter) on foot and ripple-snails at the pond
/// (the bellwings come aloft over the first five ticks, [`add_bellwing`]). Every lineage awake
/// at every hour, remote senses every tick, a heuristic controller on every body. Built afresh
/// for each twin.
fn mixed(clock: Clock) -> (World, Flora, Fauna) {
    let mut world = at_hour(12.0, 4242);
    let c = world.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * c.voxel_volume();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
            }
        }
    }
    for x in POND_X {
        for z in POND_Z {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: SURFACE_Y, z, material: Material::Air });
            world.apply(WorldCommand::AddWater { x: i64::from(x), y: SURFACE_Y, z, volume_m3: c.voxel_volume() });
        }
    }
    let mut fcfg = match clock {
        Clock::Spread => FloraConfig { step_every: 7, plant_slices: 7, plant_slice_tile: 4, ..FloraConfig::default() },
        Clock::Whole => FloraConfig { step_every: 2, plant_slices: 1, ..FloraConfig::default() },
    };
    fcfg.lanternberry.fruit_per_s = 1e-3;
    fcfg.lanternberry.fruit_cap = 2e-3;
    fcfg.lanternberry.fruit_drop_s = 1e9;
    fcfg.lanternberry.flower_s = 0.0;
    fcfg.lanternberry.fruit_rest_s = 0.0;
    let mut flora = Flora::new(fcfg);
    for (x, z, species) in [
        (ROOFED.0, ROOFED.1, Plant::Bloomcrown),
        (27, 9, Plant::Bloomcrown),
        (44, 3, Plant::Bloomcrown),
        (0, 6, Plant::Lanternberry),
        (22, 6, Plant::Lanternberry),
    ] {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species, wood }), "fixture: {species:?} at {x}");
    }
    let mut config: FaunaConfig = crate::rhythm::fixed_config();
    for f in Founder::ALL {
        config.founders[f.index()].active = crate::Activity::Always;
    }
    config.perception.remote_hz = f64::from(crate::TICK_HZ);
    config.maps.water_fields = true;
    config.maps.plant_clock = true;
    if let Some(am) = config.founders[Founder::RippleSnail.index()].amphibious.as_mut() {
        am.on_land = true;
    }
    let mut fauna = Fauna::new(config);
    let hungry = StartingStores { body: 1.0, reserve: 0.4 };
    // A body is due when its age is a multiple of its lineage's cadence (five ticks on foot,
    // one aloft). Each walker's age is put forward by its phase (`age += phase`, a few ticks
    // at most) so that some walker is due on every tick; the first three lineages share phase
    // 0, so a terrain edit reaches at least two lineages' graphs in one warm. Five snails, one
    // per phase, keep the water map due on every tick.
    for (founder, x, z, phase) in [
        (Founder::Browser, 13, 2, 0u64),
        (Founder::Seedporter, 14, 6, 0),
        (Founder::Capgnawer, 6, 9, 0),
        (Founder::Lanternjaw, 24, 5, 1),
        (Founder::Browser, 19, 8, 2),
        (Founder::RippleSnail, 29, 3, 0),
        (Founder::RippleSnail, 29, 5, 1),
        (Founder::RippleSnail, 29, 7, 2),
        (Founder::RippleSnail, 34, 4, 3),
        (Founder::RippleSnail, 34, 6, 4),
    ] {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder, stores: hungry, heading_rad: 0.0 }), "fixture: {founder:?}");
        let id = fauna.animals().last().expect("just introduced").id;
        animal_mut(&mut fauna, id).age_ticks += phase;
    }
    let ids: Vec<(u64, Founder)> = fauna.animals().iter().map(|a| (a.id, a.founder.expect("a founder"))).collect();
    let teachers = fauna.config().teachers;
    for (id, founder) in ids {
        assert!(fauna.set_controller(id, crate::controller::heuristic(founder, teachers)));
        let mut a = animal_mut(&mut fauna, id);
        a.state = State::Walking;
        a.rest = None;
    }
    (world, flora, fauna)
}

/// Bellwing `k` of five, put aloft with its heuristic. A bellwing's heuristic reads its full
/// observation (the fan over the flower heads) once in five samples (`HOVER_SIP_REPLAN`),
/// counted from its first; the twins introduce bellwing `k` before tick `k`, so that across
/// the five some bellwing reads the blooms on every tick.
fn add_bellwing(world: &World, fauna: &mut Fauna, k: usize) {
    let (x, z) = [(2.0, 1.0), (4.0, 2.0), (7.0, 1.5), (6.5, 0.4), (11.0, 2.4)][k];
    assert!(fauna.apply(world, Command::IntroduceAloft {
        pose: Pose { x, z, heading_rad: 0.0, y_m: SURFACE_M + 0.3 },
        founder: Founder::Bellwing,
        stores: StartingStores { body: 1.0, reserve: 0.4 },
    }));
    let id = fauna.animals().last().expect("just introduced").id;
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::controller::heuristic(Founder::Bellwing, teachers)));
    let mut a = animal_mut(fauna, id);
    a.state = State::Walking;
    a.rest = None;
}

/// The terrain edit (R2): the wall across the plain at `WALL_X` and the roof over the
/// roofed bloomcrown.
fn edit(world: &mut World) {
    for z in 0..world.config().depth {
        for y in SURFACE_Y + 1..=WALL_TOP {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
    }
    for dx in -2..=2i64 {
        for dz in -2..=2i64 {
            let z = (i64::from(ROOFED.1) + dz).rem_euclid(i64::from(world.config().depth)) as u32;
            world.apply(WorldCommand::SetMaterial { x: ROOFED.0 + dx, y: ROOF_Y, z, material: Material::Rock });
        }
    }
}

/// One tick of one twin, in the host's order: the world, the plants, the animals.
fn tick(world: &mut World, flora: &mut Flora, fauna: &mut Fauna, threads: usize) {
    world.step();
    flora.step_clocked(world, 1);
    fauna.step_with(world, flora, threads);
}

/// Run `f` on its own thread and fail if it does not finish within `secs` (a deadlocked pool
/// would otherwise hang the test). A panic inside `f` is passed on as it was.
fn bounded(what: &str, secs: u64, f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    let h = std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(()) => h.join().expect("finished"),
        Err(mpsc::RecvTimeoutError::Disconnected) => std::panic::resume_unwind(h.join().expect_err("it panicked")),
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("{what}: no result within {secs} s (a deadlocked pool?)"),
    }
}

/// A stable digest of anything with a `Debug` form (to see a cache change across ticks
/// without holding its text).
fn digest(x: &impl std::fmt::Debug) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{x:?}").hash(&mut h);
    h.finish()
}

/// The beacons' read count ([`crate::light::Beacons`]' statistics): it moves on every
/// refresh that reads anything.
fn beacon_reads(b: &crate::light::Beacons) -> u64 {
    b.listed + b.whole + b.full
}

/// **Whether the beacons the stage left are read at this tick** (R3): a refresh now, on a
/// copy, reads nothing. The stage's readers read them before the animals acted; what the act
/// changes (nectar taken) is not part of the beacons' stamp (plant tick, terrain, crowns), so
/// a stage that brought them up leaves them current, and one that skipped them does not.
fn beacons_current(fauna: &Fauna, world: &World, flora: &Flora) -> bool {
    let mut copy = fauna.beacons.clone();
    let before = beacon_reads(&copy);
    copy.refresh_clocked(&world.view(), &flora.view(), fauna.config.scent.nectar_full, fauna.config.maps.plant_clock);
    beacon_reads(&copy) == before
}

/// The walking lineages present in `fauna`.
fn walkers(fauna: &Fauna) -> Vec<Founder> {
    let mut out: Vec<Founder> = fauna
        .animals()
        .iter()
        .filter_map(|a| a.founder)
        .filter(|f| fauna.config.founder(*f).flight.is_none())
        .collect();
    out.sort_by_key(|f| f.index());
    out.dedup();
    out
}

/// A fresh walking graph for `f` on `world` as it stands.
fn fresh_graph(fauna: &Fauna, world: &World, f: Founder) -> crate::encounter::RouteGraph {
    let view = world.view();
    fauna.config.walking_graph(&crate::passage_view(&view, f.passes_doors()), fauna.config.founder(f))
}

/// The beacon of the flower at column `(x, z)`, if one is listed there.
fn flower_at(list: &[crate::light::Beacon], (x, z): (i64, u32)) -> Option<crate::light::Beacon> {
    let v = super::predation_fixture::VOXEL_M;
    let (cx, cz) = ((x as f64 + 0.5) * v, (f64::from(z) + 0.5) * v);
    list.iter()
        .copied()
        .filter(|b| b.kind == crate::light::BeaconKind::Flower)
        .find(|b| (b.x - cx).abs() < v && (b.z - cz).abs() < v)
}

/// How many ticks each shared cache did work on, read off the one-thread twin (the blooms:
/// ticks a flyer's fan read them or the kept list moved with the plants).
#[derive(Debug, Default)]
struct Work {
    ticks: usize,
    beacons: usize,
    blooms: usize,
    live: usize,
    routes: usize,
    water: usize,
    /// Route graphs carried across the edit by splicing (PATH-EXPORT), at the several-thread
    /// twin: two or more is the pool path inside the route job.
    spliced_n: u64,
}

/// The faces four columns either side of the wall, on row `z = 5`: eight steps apart on the
/// open plain, and a body that cannot climb walls nor step up three voxels has no way between
/// them under twelve steps once the wall stands (the way round the ring is forty).
const WEST: Site = Site { x: WALL_X - 4, y: SURFACE_Y, z: 5 };
const EAST: Site = Site { x: WALL_X + 4, y: SURFACE_Y, z: 5 };
const UNDER_WALL: Site = Site { x: WALL_X, y: SURFACE_Y, z: 5 };

/// Steps from `WEST` to `EAST` on `g` within twelve, `None` when there is no such walk.
fn across(g: &crate::encounter::RouteGraph) -> Option<usize> {
    let (w, e) = (g.face(WEST)?, g.face(EAST)?);
    g.path(w, e, 12).map(|p| p.len() - 1)
}

/// **Step a one-thread twin and a `threads` twin of `clock`'s world for `ticks` ticks, the edit
/// applied to both before tick `edit_at`**, asserting R1 every tick, R3's beacon currency every
/// tick, and R2's fresh-build checks on the edit tick (the beacons) and on the first tick after
/// it at which each walker's graph and the snail's water map are brought up (a lineage's caches
/// are warmed on the ticks it has a body due).
fn twins(clock: Clock, threads: usize, ticks: usize, edit_at: usize) -> Work {
    let (mut w1, mut f1, mut a1) = mixed(clock);
    let (mut wn, mut fln, mut an) = mixed(clock);
    assert!(a1.save() == an.save(), "fixture: twins");
    // Fixture: the lineages the requirement needs are here and read what it says they read.
    let cfg = a1.config.clone();
    assert!(Founder::Lanternjaw.manifest().cone_range_m > 0.0, "fixture: the lanternjaw is a hunter");
    let mut bw = [false; Founder::COUNT];
    bw[Founder::Bellwing.index()] = true;
    assert!(crate::light::beacons_read(&cfg, &bw), "fixture: the bellwing's write side reads the beacons");
    assert!(cfg.founder(Founder::Bellwing).flight.is_some(), "fixture: the bellwing is a flyer (it reads the blooms)");
    assert_eq!(Founder::Bellwing.manifest().cadence_ticks(), 1, "fixture: a bellwing is due every tick");
    let grounded: Vec<Founder> = walkers(&a1).into_iter().filter(|f| !cfg.founder(*f).climbs_walls).collect();
    assert!(!grounded.is_empty(), "fixture: a walker that cannot climb the wall");
    for &f in &grounded {
        assert_eq!(across(&fresh_graph(&a1, &w1, f)), Some(8), "fixture: {f:?} walks across the wall's column in eight steps before the edit");
    }
    let mut work = Work::default();
    let (mut beacons_was, mut blooms_was, mut water_was) = (beacon_reads(&a1.beacons), digest(&a1.blooms), digest(&a1.maps.water));
    let (mut live_was, mut checks_was) = (a1.grid_scratch.rebuilds + a1.grid_scratch.patches, a1.route_stats().checks);
    let mut roofed_sky_before = None;
    // R2: the caches still to be seen brought up to the edit, per twin: walkers' graphs and
    // the water map (`None` for the map).
    let mut owed: [Vec<Option<Founder>>; 2] = [Vec::new(), Vec::new()];
    for t in 0..ticks {
        if t == edit_at {
            roofed_sky_before = flower_at(a1.beacons.list(), ROOFED).map(|b| b.sky);
            assert!(roofed_sky_before.is_some(), "fixture: the bloomcrown to be roofed is a beacon before the edit");
            edit(&mut w1);
            edit(&mut wn);
            for o in &mut owed {
                *o = walkers(&a1).into_iter().map(Some).chain([None]).collect();
            }
        }
        if t < 5 {
            add_bellwing(&w1, &mut a1, t);
            add_bellwing(&wn, &mut an, t);
        }
        crate::body::fan_casts::take();
        tick(&mut w1, &mut f1, &mut a1, 1);
        // The one-thread stage observes on this thread: the fans cast are the flyers that read
        // the blooms this tick.
        let fans = crate::body::fan_casts::take();
        tick(&mut wn, &mut fln, &mut an, threads);
        // R1.
        assert!(a1.save() == an.save(), "tick {t}: the animal layers (roster, ledger) differ at 1 and {threads} threads");
        assert!(
            cubarium_voxel_flora::snapshot::encode(&f1) == cubarium_voxel_flora::snapshot::encode(&fln),
            "tick {t}: the plant layers differ at 1 and {threads} threads"
        );
        assert!(w1.save() == wn.save(), "tick {t}: the worlds differ at 1 and {threads} threads");
        for (k, (who, a, w, fl)) in [("1 thread", &a1, &w1, &f1), ("several threads", &an, &wn, &fln)].into_iter().enumerate() {
            let view = w.view();
            // R3: a bellwing is due every tick while one lives, and its write side reads the
            // beacons.
            if a.animals().iter().any(|b| b.founder == Some(Founder::Bellwing) && b.state != State::Asleep) {
                assert!(beacons_current(a, w, fl), "tick {t}, {who}: the stage left beacons not read at this tick");
            }
            // R2, the beacons: the roof is read on the edit tick itself.
            if t == edit_at {
                let fresh = crate::light::Beacons::build(&view, &fl.view(), a.config.scent.nectar_full).0;
                let held = flower_at(a.beacons.list(), ROOFED).unwrap_or_else(|| panic!("{who}: the roofed bloomcrown left the beacons"));
                let built = flower_at(&fresh, ROOFED).expect("the roofed bloomcrown in a fresh build");
                let before = roofed_sky_before.expect("read before the edit");
                assert!(held.sky < before, "{who}: the roof did not darken the bloomcrown's sky: {before} then {}", held.sky);
                assert_eq!(held.sky.to_bits(), built.sky.to_bits(), "{who}: the roofed bloomcrown's sky is not a fresh build's");
            }
            // R2, the walkers' graphs and the water map: each the first time it is brought up.
            owed[k].retain(|&cache| match cache {
                Some(f) => {
                    let Some(g) = a.routes_current(&view, f) else { return true };
                    assert_eq!(g.differs_from(&fresh_graph(a, w, f)), None, "tick {t}, {who}: {f:?}'s graph is not a fresh build's on the edited terrain");
                    assert!(g.face(UNDER_WALL).is_none(), "tick {t}, {who}: {f:?} still stands on the walled-over face");
                    if grounded.contains(&f) {
                        assert_eq!(across(&g), None, "tick {t}, {who}: {f:?} still walks across the wall");
                    }
                    false
                }
                None => {
                    let Some(field) = a.maps.water.0.as_ref().filter(|m| m.current(&view)) else { return true };
                    assert_eq!(
                        field.graph.differs_from(&fresh_graph(a, w, Founder::RippleSnail)),
                        None,
                        "tick {t}, {who}: the water map reads a graph that is not the snail's fresh one"
                    );
                    false
                }
            });
        }
        // Evidence that each group did work this tick (one-thread twin).
        work.ticks += 1;
        let b = beacon_reads(&a1.beacons);
        work.beacons += usize::from(b != beacons_was);
        beacons_was = b;
        let bl = digest(&a1.blooms);
        work.blooms += usize::from(fans > 0 || bl != blooms_was);
        blooms_was = bl;
        let l = a1.grid_scratch.rebuilds + a1.grid_scratch.patches;
        work.live += usize::from(l != live_was);
        live_was = l;
        let c = a1.route_stats().checks;
        work.routes += usize::from(c != checks_was);
        checks_was = c;
        let wd = digest(&a1.maps.water);
        work.water += usize::from(wd != water_was);
        water_was = wd;
    }
    work.spliced_n = an.route_stats().terrain_spliced;
    assert!(owed.iter().all(Vec::is_empty), "R2: caches never brought up to the edit (None: the water map): {owed:?}");
    // Not vacuous: the bodies the groups serve are still here, and each group worked on most
    // ticks.
    for f in [Founder::Bellwing, Founder::Lanternjaw, Founder::RippleSnail, Founder::Browser] {
        assert!(a1.animals().iter().any(|a| a.founder == Some(f)), "fixture: a {f:?} lived through the run");
    }
    assert!(
        a1.blooms.held().is_some_and(|b| !format!("{b:?}").starts_with("Blooms([]")),
        "fixture: the flyers had flower heads to read"
    );
    assert!(!a1.beacons.list().is_empty(), "fixture: there were beacons to read");
    let most = work.ticks / 2;
    for (name, n) in [("beacons", work.beacons), ("blooms", work.blooms), ("live grid", work.live), ("routes", work.routes), ("water map", work.water)] {
        assert!(n > most, "fixture: the {name} did work on only {n} of {} ticks: {work:?}", work.ticks);
    }
    eprintln!("ANIMAL-WARM work over the run ({clock:?}, {threads} threads): {work:?}");
    work
}

/// **R1 + R2 + R3 at four threads, on the game's sliced plant clock**: one thread and four give
/// the same animals, plants and world every tick, before and after a wall and a roof go up;
/// after the edit every walker's graph, the snail's water map and the roofed flower's sky are a
/// fresh build's; the beacons are current every tick. Catches a cache job that reads what
/// another writes, a job lost or skipped on the pool path only, a thread-local switch not
/// carried onto a worker, a nested pool scope that changes or stalls a result, beacons left
/// stale at the end of the tick, and a cache that misses the edit. (A stage that skips the
/// write side's beacon refresh outright changes no result: a frozen decision that finds them
/// cold bails and the serial lane brings them up, so only the cost shows.)
#[test]
fn one_thread_and_four_agree_every_tick_and_every_cache_takes_up_an_edit() {
    bounded("four threads, sliced plant clock", 150, || {
        let work = twins(Clock::Spread, 4, 36, 18);
        assert!(work.spliced_n >= 2, "fixture: the edit carried two or more walkers' graphs by splicing (the route job's own pool work): {work:?}");
    });
}

/// **R1 + R2 + R3 at two threads, on a whole plant clock**: as above with a two-worker pool
/// (four cache jobs, two workers: a nested scope must still finish) and the plant layer stepped
/// whole (the beacons and blooms read whole after each plant step and patched between).
#[test]
fn one_thread_and_two_agree_every_tick_on_a_whole_plant_clock() {
    bounded("two threads, whole plant clock", 150, || {
        twins(Clock::Whole, 2, 36, 18);
    });
}

/// **R3: the patch-versus-rebuild oracles book no mismatch** over both mixed worlds at four
/// threads, edit included, and each oracle of the four groups was consulted: the beacons
/// (`beacons_patch` on a whole clock, `beacons_splice` on the sliced one), the blooms
/// (`blooms_patch`, and `bloom_hit` where a fan reads them), the live grid (`grid_patch`) and
/// the water map as the snail reads it (`water_walk`).
#[cfg(feature = "profile")]
#[test]
fn the_oracles_find_every_cache_the_stage_leaves_equal_to_a_fresh_build() {
    use cubarium_voxel::profile::oracle::{self, Check};
    bounded("oracles", 200, || {
        let before: Vec<[u64; 2]> = Check::ALL.iter().map(|&c| oracle::read(c)).collect();
        oracle::set(true);
        for clock in [Clock::Spread, Clock::Whole] {
            let (mut w, mut fl, mut a) = mixed(clock);
            for t in 0..36 {
                if t < 5 {
                    add_bellwing(&w, &mut a, t);
                }
                if t == 18 {
                    edit(&mut w);
                }
                tick(&mut w, &mut fl, &mut a, 4);
            }
        }
        oracle::set(false);
        let delta: Vec<(&str, u64, u64)> = Check::ALL
            .iter()
            .zip(&before)
            .map(|(&c, b)| {
                let [n, d] = oracle::read(c);
                (c.name(), n - b[0], d - b[1])
            })
            .collect();
        eprintln!("ANIMAL-WARM oracle checks: {delta:?}");
        let ran = |name: &str| delta.iter().find(|r| r.0 == name).map_or(0, |r| r.1);
        for name in ["beacons_patch", "beacons_splice", "blooms_patch", "bloom_hit", "grid_patch", "water_walk"] {
            assert!(ran(name) > 0, "fixture: the {name} oracle was consulted: {delta:?}");
        }
        // Two rows measure a difference that is allowed by design, not a law: `wade_mask_age`
        // (a lineage's wade mask may lag the water by its read period, FAUNA-MAPS-3) and
        // `water_choice` (M5's walk against the straight-line rule it replaced). Every other
        // row is an equality.
        let approximate = ["wade_mask_age", "water_choice"];
        assert!(
            delta.iter().filter(|r| !approximate.contains(&r.0)).all(|r| r.2 == 0),
            "a cache the stage left disagreed with its fresh build: {delta:?}"
        );
    });
}
