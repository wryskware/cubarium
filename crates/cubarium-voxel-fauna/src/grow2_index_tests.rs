//! **FAUNA-GROW-2, independent: the local body and stand queries answer as the scans they
//! replaced.** A child of `step`, sharing the predation fixture (a 48 × 12 soil plain at
//! 0.25 m: a 12 m ring, 3 m deep).
//!
//! The body window ([`crate::near::BodyWindow`]) only answers while it is open (the controller
//! stage); closed, every query reads the whole roster — the old scan. So the oracle for the
//! loom, the lures and the grazer's mates is the same call with the window closed, on the same
//! state, plus a hand-derived expectation where the geometry fixes one (the seam, the edge of
//! the grazer's square, a tie the roster order breaks). The fruit query's oracle is the old
//! loop over every stand ([`crate::flight::fruit_in_reach_among`] over `fv.stands`, the
//! diff's literal old body) plus a hand-derived tie. The whole-sim case runs the oracles the
//! branch ships (`profile`, `cubarium_voxel::profile::oracle`) over a small mixed world and
//! asks for zero disagreements. No tuned number is asserted: the loom's closing test is
//! switched off (`loom_tau_s = 0`, a test setting) so the geometry alone decides.

use super::predation_fixture::*;
use crate::light;
use crate::perception::LightReading;
use crate::{Animal, Bloom, Command, Fauna, FaunaConfig, Founder, Pose, StartingStores, State};
use cubarium_voxel::{Command as WorldCommand, Material, VoxelView, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species as Plant};

const BW: Founder = Founder::Bellwing;
const RING_M: f64 = 48.0 * VOXEL_M;
/// Hungry enough to forage rather than lie down sated (a fixture value).
#[cfg(feature = "profile")]
const HUNGRY: StartingStores = StartingStores { body: 1.0, reserve: 0.4 };

fn loom_config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.light.loom_tau_s = 0.0;
    c
}

fn bellwing_at(fauna: &mut Fauna, world: &World, x: f64, z: f64) -> u64 {
    assert!(fauna.apply(
        world,
        Command::IntroduceAloft { pose: Pose { x, z, heading_rad: 0.0, y_m: SURFACE_M + 0.3 }, founder: BW, stores: StartingStores::FULL },
    ));
    fauna.view().ledger.births - 1
}

/// A frondgrazer (another lineage) at `(x, z)` that has just moved: a loomer.
fn mover_at(fauna: &mut Fauna, world: &World, x: f64, z: f64) -> u64 {
    let id = introduce(fauna, world, Founder::Browser, StartingStores::FULL);
    place(fauna, id, x, z, 0.0);
    animal_mut(fauna, id).still_ticks = 0;
    id
}

/// The bellwing's light reading with the body window open or closed (the old scan).
fn reading(fauna: &mut Fauna, view: &VoxelView<'_>, bw: u64, open: bool) -> LightReading {
    if open {
        fauna.near_bodies.open();
    }
    let a = animal(fauna, bw);
    let r = light::light_reading_of(&*fauna, fauna.percept(bw), &a, view, 1.0).expect("a bellwing has a light sense");
    fauna.near_bodies.close();
    r
}

fn fresh(world: &World, flora: &Flora) -> Fauna {
    let mut fauna = Fauna::new(loom_config());
    fauna.beacons.fixed(&world.view(), &flora.view(), Vec::new());
    fauna
}

/// **Equal loomers: the first in the roster wins, as in the scan.** Two movers exactly half
/// a metre east and west of the bellwing (the west one across the seam, in a lower bin
/// column of the query's walk), the east one introduced first: the loom is the east one's,
/// on the right.
#[test]
fn equal_loomers_resolve_in_roster_order_through_the_window() {
    let world = clock_off(602);
    let flora = Flora::new(FloraConfig::default());
    let mut fauna = fresh(&world, &flora);
    let bw = bellwing_at(&mut fauna, &world, 0.25, LANE_Z);
    let east = mover_at(&mut fauna, &world, 0.75, LANE_Z);
    let west = mover_at(&mut fauna, &world, RING_M - 0.25, LANE_Z);
    assert!(east < west, "fixture: the east mover first in the roster");
    let view = world.view();
    let scan = reading(&mut fauna, &view, bw, false);
    let got = reading(&mut fauna, &view, bw, true);
    assert!(scan.looming > 0.0 && scan.loom_bearing > 0.0, "fixture: the scan's tie goes to the east mover: {scan:?}");
    assert_eq!(got, scan, "the window breaks the tie as the scan does");
}

/// **A bounded sweep of placements** (bins wrap at the seam, clamp at the z edges): the bellwing on the seam, mid-ring and the far edge of
/// the ring, at both z edges and the middle; one mover at each offset in reach and out of it
/// (a decoy far off besides). The window's reading equals the scan's every time.
#[test]
fn the_loom_through_the_window_equals_the_scan_over_a_sweep_of_placements() {
    let world = clock_off(603);
    let flora = Flora::new(FloraConfig::default());
    let view = world.view();
    let mut seen = 0;
    for &bx in &[0.1, 6.0, RING_M - 0.1] {
        for &bz in &[0.5, 1.5, 2.5] {
            for &dx in &[-1.3, -0.6, -0.2, 0.3, 0.7, 1.2] {
                for &dz in &[-0.7, 0.0, 0.5] {
                    let z = bz + dz;
                    if !(0.0..3.0).contains(&z) {
                        continue;
                    }
                    let mut fauna = fresh(&world, &flora);
                    let bw = bellwing_at(&mut fauna, &world, bx, bz);
                    mover_at(&mut fauna, &world, (bx + dx).rem_euclid(RING_M), z);
                    mover_at(&mut fauna, &world, (bx + 6.0).rem_euclid(RING_M), 1.5);
                    let scan = reading(&mut fauna, &view, bw, false);
                    let got = reading(&mut fauna, &view, bw, true);
                    seen += usize::from(scan.looming > 0.0);
                    if bx < 1.0 && dx == -0.2 && dz == 0.0 {
                        // Across the seam, 0.2 m west: unwrapped it would be 11.6 m off.
                        assert!(scan.looming > 0.0 && scan.loom_bearing < 0.0, "fixture: the seam loomer, on the left: {scan:?}");
                    }
                    assert_eq!(got, scan, "bellwing ({bx}, {bz}), mover offset ({dx}, {dz})");
                }
            }
        }
    }
    assert!(seen >= 10, "fixture: many placements loom ({seen})");
}

/// **The grazer's mates through the window: across the seam, to the edge of its square,
/// attached riders kept, other lineages left out, in roster order.** Reach 1 m at 0.25 m
/// voxels scores a square of 4 columns each way; the mates query keeps one column more (5,
/// 1.25 m centre to centre): columns 43 and 5 are in, 42 is out; row 11 (the last) is in.
#[test]
fn graze_mates_through_the_window_equal_the_scan_and_the_square() {
    let world = clock_off(604);
    let view = world.view();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let at = |fauna: &mut Fauna, f: Founder, col: u32, row: u32| {
        let id = introduce(fauna, &world, f, StartingStores::FULL);
        place(fauna, id, (f64::from(col) + 0.5) * VOXEL_M, (f64::from(row) + 0.5) * VOXEL_M, 0.0);
        id
    };
    let me = at(&mut fauna, Founder::Browser, 0, 6);
    let seam = at(&mut fauna, Founder::Browser, 47, 6);
    let east_edge = at(&mut fauna, Founder::Browser, 5, 6);
    let _out = at(&mut fauna, Founder::Browser, 42, 6);
    let west_edge = at(&mut fauna, Founder::Browser, 43, 7);
    let _other = at(&mut fauna, Founder::Blind, 1, 6);
    let far_row = at(&mut fauna, Founder::Browser, 1, 11);
    let rider = at(&mut fauna, Founder::Browser, 2, 5);
    animal_mut(&mut fauna, rider).attached = Some(crate::Attachment { host: me });
    let site = |fauna: &Fauna, id: u64| animal(fauna, id).site;
    let want: Vec<Site> = [seam, east_edge, west_edge, far_row, rider].iter().map(|&id| site(&fauna, id)).collect();
    let a: Animal = animal(&fauna, me);
    let scan = crate::near::graze_mates(&fauna, &view, &a, 1.0);
    fauna.near_bodies.open();
    let got = crate::near::graze_mates(&fauna, &view, &a, 1.0);
    fauna.near_bodies.close();
    assert_eq!(scan, want, "the scan: the mates in the square and one column, in roster order");
    assert_eq!(got, want, "through the window: the same");
}

/// **A lure lit inside the controller window is a lure to a later reader in that window.**
/// The window's lure rows are cut when it is first read; the controller stage then applies
/// each decision's held lure (`step/controllers.rs`, `a.founder_state.lure = …` in the
/// apply), and a decision that bailed is decided again after those applies on the live layer
/// (`observe_and_decide`'s serial lane), where the old scan read the lure as it now stands.
/// Here: an awake lanternjaw, unlit; the window read once; then its lure lit (the apply's
/// write) with the tick and roster size unchanged; the lures read again in the same window
/// must equal the scan of that state.
#[test]
fn a_lure_lit_inside_the_window_is_read_by_a_later_reader() {
    let world = clock_off(605);
    let view = world.view();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let lj = introduce(&mut fauna, &world, Founder::Lanternjaw, StartingStores::FULL);
    place(&mut fauna, lj, 4.0, LANE_Z, 0.0);
    {
        let mut a = animal_mut(&mut fauna, lj);
        a.state = State::Resting;
        a.rest = None;
        a.founder_state.lure = 0.0;
    }
    fauna.near_bodies.open();
    assert!(light::lures(&fauna, &view).is_empty(), "fixture: unlit, no lure");
    animal_mut(&mut fauna, lj).founder_state.lure = 1.0;
    let got = light::lures(&fauna, &view);
    fauna.near_bodies.close();
    let scan = light::lures(&fauna, &view);
    assert_eq!(scan.len(), 1, "fixture: the scan sees the lit lure");
    assert_eq!(got, scan, "the window's lures after the in-window write");
}

/// The apply and all serial decisions share one live lane. A second serial decision
/// must see the first one's lure write even after an intervening light read.
#[test]
fn grow2_live_lane_lures_follow_each_serial_write() {
    let world = clock_off(605);
    let view = world.view();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let lj = introduce(&mut fauna, &world, Founder::Lanternjaw, StartingStores::FULL);
    {
        let mut a = animal_mut(&mut fauna, lj);
        a.state = State::Resting;
        a.rest = None;
        a.founder_state.lure = 0.0;
    }
    fauna.near_bodies.open();
    assert!(light::lures(&fauna, &view).is_empty());
    let (lit, dark, relit) = fauna.lane(|cx| {
        let i = cx.animals.index_of(lj).unwrap();
        cx.animals[i].founder_state.lure = 1.0;
        let lit = light::lures(cx, &view);
        cx.animals[i].founder_state.lure = 0.0;
        let dark = light::lures(cx, &view);
        cx.animals[i].founder_state.lure = 1.0;
        (lit, dark, light::lures(cx, &view))
    });
    let scan = light::lures(&fauna, &view);
    assert_eq!(scan.len(), 1, "fixture: the scan sees the lit lure");
    assert_eq!(lit, scan, "the apply's lure write");
    assert!(dark.is_empty(), "an earlier serial decision extinguished the lure");
    assert_eq!(relit, scan, "a later serial decision lit it again");
}

/// Closing at the live boundary also protects both spatial bins if a lane changes them.
#[test]
fn grow2_live_lane_pose_and_site_reads_follow_writes() {
    let world = clock_off(605);
    let view = world.view();
    let flora = Flora::new(FloraConfig::default());
    let mut fauna = fresh(&world, &flora);
    let bw = bellwing_at(&mut fauna, &world, 0.25, LANE_Z);
    let mate = mover_at(&mut fauna, &world, 6.0, LANE_Z);
    let me = mover_at(&mut fauna, &world, 0.25, LANE_Z);
    let a = animal(&fauna, me);
    fauna.near_bodies.open();
    assert!(crate::near::graze_mates(&fauna, &view, &a, 0.5).is_empty());
    let (loom, mates) = fauna.lane(|cx| {
        let i = cx.animals.index_of(mate).unwrap();
        cx.animals[i].pose.x = 0.75;
        cx.animals[i].site.x = 3;
        let observer = cx.animals[cx.animals.index_of(bw).unwrap()];
        (
            light::light_reading_of(cx, cx.percept(bw), &observer, &view, 1.0).unwrap(),
            crate::near::graze_mates(cx, &view, &a, 0.5),
        )
    });
    let scan = reading(&mut fauna, &view, bw, false);
    assert!(scan.looming > 0.0, "fixture: the relocated mover looms");
    assert_eq!(loom, scan, "the live pose bins answer as the scan");
    assert_eq!(mates, vec![animal(&fauna, mate).site], "the live site bins see the relocated mate");
}

/// A soil plain at noon, watered to field capacity (lanternberries hang fruit).
fn fruit_world() -> World {
    watered(at_hour(12.0, 606))
}

/// `w`'s soil watered to field capacity.
fn watered(mut w: World) -> World {
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc = m.field_capacity(Material::Soil);
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
            }
        }
    }
    w
}

fn fruit_flora() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.lanternberry.fruit_per_s = 1e-3;
    c.lanternberry.fruit_cap = 2e-3;
    c.lanternberry.fruit_drop_s = 1e9;
    c.lanternberry.propagule_rate = 0.0;
    c.lanternberry.flower_s = 0.0;
    c.lanternberry.fruit_rest_s = 0.0;
    c
}

/// **The fruit query equals the scan of every stand: across the seam, along band edges and
/// for each stand restriction; equal stands go to the first in site order.** Full-grown
/// lanternberries on columns 0 and 47 (either side of the seam, mirror images about
/// `x = 0`), 12 and 30 (mid-ring), all hanging fruit. A point at `x = 0` between the seam
/// pair is equally near both: the old scan's first, column 0, wins.
#[test]
fn fruit_in_reach_equals_the_scan_across_the_seam_and_breaks_ties_in_site_order() {
    let mut world = fruit_world();
    let mut flora = Flora::new(fruit_flora());
    let z = 6u32;
    let mut sites = Vec::new();
    for x in [0i64, 47, 12, 30] {
        let wood = flora.config().species(Plant::Lanternberry).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Plant::Lanternberry, wood }));
        sites.push(flora.view().stands.iter().find(|s| i64::from(s.site.x) == x && s.site.z == z).expect("the stand").site);
    }
    for _ in 0..60 {
        flora.step(&mut world);
    }
    let view = world.view();
    let fv = flora.view();
    for &s in &sites {
        assert!(fv.stand_at(s).is_some_and(|st| st.fruit > 0.0), "fixture: {s:?} hangs fruit");
    }
    let crown_mid = {
        let l: Vec<i64> = fv.layers_at(sites[0]).filter(|l| l.foliage_index.is_some()).map(|l| l.cell).collect();
        let (lo, hi) = (*l.iter().min().expect("a crown"), *l.iter().max().expect("a crown"));
        0.5 * (lo + hi + 1) as f64 * VOXEL_M
    };
    let zc = (f64::from(z) + 0.5) * VOXEL_M;

    // The tie at the seam.
    let p = (0.0, crown_mid, zc);
    let scan = crate::flight::fruit_in_reach_among(&view, &fv, p, 1.0, Some(None), fv.stands.iter());
    let got = crate::flight::fruit_in_reach(&view, &fv, p, 1.0, Some(None));
    assert!(matches!(scan, Some((Bloom::Stand(s), _)) if s == sites[0]), "fixture: the scan's tie goes to column 0: {scan:?}");
    assert_eq!(got, scan, "the seam tie");

    // A sweep along the ring and across z, every restriction, two reaches.
    let mut found = 0;
    let mut k = 0.0;
    while k < RING_M {
        for &pz in &[0.2, zc, 2.8] {
            for &reach in &[0.3, 1.2] {
                let p = (k, crown_mid, pz);
                for only in [None, Some(None), Some(Some(sites[1])), Some(Some(sites[2]))] {
                    let scan = crate::flight::fruit_in_reach_among(&view, &fv, p, reach, only, fv.stands.iter());
                    let got = crate::flight::fruit_in_reach(&view, &fv, p, reach, only);
                    found += usize::from(scan.is_some());
                    assert_eq!(got, scan, "p {p:?}, reach {reach}, stands {only:?}");
                }
            }
        }
        k += 0.37;
    }
    assert!(found >= 20, "fixture: the sweep finds fruit often ({found})");
}

/// A small mixed world — grazers, lanternjaws, seedporters, a capgnawer, a shredder and
/// bellwings on the plain (some across the seam), lanternberries hanging fruit — stepped 150
/// ticks with the branch's oracles on, under `config` changed by `tweak`; per check, `(name,
/// calls, disagreements)` over the run. Each oracle compares the index with the old scan on
/// the reader's own state at that call, so zero disagreements means every read was the scan's.
#[cfg(feature = "profile")]
fn oracle_run(mut world: World, stands: &[i64], tweak: impl Fn(&mut FaunaConfig)) -> Vec<(&'static str, u64, u64)> {
    use cubarium_voxel::profile::oracle::{self, Check};
    let mut flora = Flora::new(fruit_flora());
    for &x in stands {
        let wood = flora.config().species(Plant::Lanternberry).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z: 6, species: Plant::Lanternberry, wood }));
    }
    // Everyone awake at every hour (the on/off rhythms, all on) and the remote senses read
    // every tick, so the window's readers run often in a short run.
    let mut config = crate::rhythm::fixed_config();
    for f in Founder::ALL {
        config.founders[f.index()].active = crate::Activity::Always;
    }
    config.perception.remote_hz = f64::from(crate::TICK_HZ);
    tweak(&mut config);
    let mut fauna = Fauna::new(config);
    // The lanternjaws before the seedporters in body order.
    let ground = [
        (Founder::Browser, 1, 2),
        (Founder::Browser, 46, 3),
        (Founder::Browser, 24, 9),
        (Founder::Lanternjaw, 4, 5),
        (Founder::Lanternjaw, 40, 8),
        (Founder::Seedporter, 2, 6),
        (Founder::Seedporter, 33, 4),
        (Founder::Seedporter, 6, 5),
        (Founder::Capgnawer, 12, 2),
        (Founder::Blind, 47, 10),
    ];
    for (founder, x, z) in ground {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder, stores: HUNGRY, heading_rad: 0.0 }), "{founder:?}");
    }
    for (x, z) in [(0.3, LANE_Z), (5.0, LANE_Z), (RING_M - 0.4, LANE_Z), (1.2, 1.0), (10.0, 2.0)] {
        assert!(fauna.apply(
            &world,
            Command::IntroduceAloft { pose: Pose { x, z, heading_rad: 0.0, y_m: SURFACE_M + 0.3 }, founder: BW, stores: HUNGRY },
        ));
    }
    // Each on its lineage's heuristic, out of the introduction's rest, foraging.
    let ids: Vec<(u64, Founder)> = fauna.animals().iter().map(|a| (a.id, a.founder.expect("a founder"))).collect();
    let teachers = fauna.config().teachers;
    for (id, founder) in ids {
        assert!(fauna.set_controller(id, crate::controller::heuristic(founder, teachers)));
        let mut a = animal_mut(&mut fauna, id);
        a.state = State::Walking;
        a.rest = None;
        a.eating = true;
        a.still_ticks = 0;
    }
    let before: Vec<[u64; 2]> = Check::ALL.iter().map(|&c| oracle::read(c)).collect();
    oracle::set(true);
    for _ in 0..150 {
        flora.step(&mut world);
        fauna.step(&world, &mut flora);
    }
    oracle::set(false);
    Check::ALL
        .iter()
        .zip(&before)
        .map(|(&c, b)| {
            let [n, d] = oracle::read(c);
            (c.name(), n - b[0], d - b[1])
        })
        .collect()
}

#[cfg(feature = "profile")]
fn checked(delta: &[(&str, u64, u64)], name: &str) -> u64 {
    delta.iter().find(|r| r.0 == name).map_or(0, |r| r.1)
}

/// **The mixed world under its default senses: every indexed answer equals its scan** (the
/// whole-sim check: zero disagreements over the run is the same decisions as the scan path).
#[cfg(feature = "profile")]
#[test]
fn a_small_world_stepped_with_the_oracles_on_disagrees_nowhere() {
    let delta = oracle_run(fruit_world(), &[0, 20, 35], |_| {});
    eprintln!("oracle checks over the run: {delta:?}");
    assert!(checked(&delta, "loom") > 0 && checked(&delta, "lures") > 0, "fixture: the controller window read the loom and lures: {delta:?}");
    assert!(delta.iter().all(|r| r.2 == 0), "an index disagreed with its scan: {delta:?}");
}

/// **The same world with a light-sighted seedporter** (its sense table set to the
/// bellwing's, a knob setting), clock off, no stands: a seedporter's catch reaches the live
/// layer, so its decision is made again in the serial lane, after the applies and after the
/// lanternjaws' own serial patrols (earlier in body order) have set their lures; its light
/// sense then reads the loom and the lures there. Zero disagreements is required; the run is
/// where the stale-lure defect above would show in a stepped world (it needs a lure that
/// changed earlier in that same stage).
#[cfg(feature = "profile")]
#[test]
fn a_light_sighted_seedporter_reads_the_lures_as_the_scan_does() {
    // The clock off: a lanternjaw's patrol lights its lure wherever it waits (with the
    // clock on, only in the dark), and a seedporter catches at every hour. No stands: a
    // seedporter climbing to fruit does not look for light.
    let delta = oracle_run(watered(clock_off(607)), &[], |c| {
        c.founders[Founder::Seedporter.index()].senses = c.founders[BW.index()].senses;
    });
    eprintln!("oracle checks over the run: {delta:?}");
    assert!(checked(&delta, "lures") > 0, "fixture: lures read: {delta:?}");
    assert!(delta.iter().all(|r| r.2 == 0), "an index disagreed with its scan: {delta:?}");
}

/// FAUNA-GROW-3: a 48 × 48 soil plain at 0.25 m on a **torus** (a 12 m square wrapping both
/// ways), the day clock off: the twin of the ring fixture for the z seam.
fn torus_clock_off(seed: u64) -> World {
    use cubarium_voxel::weather::{DayClock, DayMode};
    let (width, depth) = (48u32, 48u32);
    let mut w = World::empty(cubarium_voxel::Config {
        width,
        height: 8,
        depth,
        voxel_m: VOXEL_M,
        seed,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        topology: cubarium_voxel::Topology::Torus,
        ..cubarium_voxel::Config::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

const TORUS_Z_M: f64 = 48.0 * VOXEL_M;

/// **The loom through the window equals the scan on a torus, across both seams.** The
/// bellwing at the front, middle and back rows and at the x seam and mid-ring; one mover at
/// each offset in `z` (wrapped round the square) and `x`, a decoy far off besides. A mover
/// 0.2 m behind a bellwing on row 0's edge lies across the z seam: on a ring it would be
/// off the world, on the torus it is 0.2 m away and looms.
#[test]
fn the_loom_through_the_window_equals_the_scan_across_the_torus_seams() {
    let world = torus_clock_off(606);
    let flora = Flora::new(FloraConfig::default());
    let view = world.view();
    let mut seen = 0;
    for &bx in &[0.1, 6.0, RING_M - 0.1] {
        for &bz in &[0.1, 6.0, TORUS_Z_M - 0.1] {
            for &dz in &[-1.3, -0.6, -0.2, 0.3, 0.7, 1.2] {
                for &dx in &[-0.7, 0.0, 0.5] {
                    let mut fauna = fresh(&world, &flora);
                    let bw = bellwing_at(&mut fauna, &world, bx, bz);
                    mover_at(&mut fauna, &world, (bx + dx).rem_euclid(RING_M), (bz + dz).rem_euclid(TORUS_Z_M));
                    mover_at(&mut fauna, &world, (bx + 6.0).rem_euclid(RING_M), (bz + 6.0).rem_euclid(TORUS_Z_M));
                    let scan = reading(&mut fauna, &view, bw, false);
                    let got = reading(&mut fauna, &view, bw, true);
                    seen += usize::from(scan.looming > 0.0);
                    if bz < 1.0 && dz == -0.2 && dx == 0.0 {
                        assert!(scan.looming > 0.0, "fixture: the z-seam loomer looms on a torus: {scan:?}");
                    }
                    assert_eq!(got, scan, "torus: bellwing ({bx}, {bz}), mover offset ({dx}, {dz})");
                }
            }
        }
    }
    assert!(seen >= 10, "fixture: many placements loom ({seen})");
}

/// **The grazer's mates on a torus, across the z seam, to the edge of its square.** The
/// ring case's geometry turned onto `z`: reach 1 m keeps 5 rows each way (1.25 m centre to
/// centre), so rows 47, 43 and 5 are in, row 42 out; a mate across both seams at once
/// (column 47, row 47) is in.
#[test]
fn graze_mates_through_the_window_wrap_the_torus_z_seam() {
    let world = torus_clock_off(607);
    let view = world.view();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let at = |fauna: &mut Fauna, f: Founder, col: u32, row: u32| {
        let id = introduce(fauna, &world, f, StartingStores::FULL);
        place(fauna, id, (f64::from(col) + 0.5) * VOXEL_M, (f64::from(row) + 0.5) * VOXEL_M, 0.0);
        id
    };
    let me = at(&mut fauna, Founder::Browser, 0, 0);
    let seam = at(&mut fauna, Founder::Browser, 0, 47);
    let south_edge = at(&mut fauna, Founder::Browser, 1, 5);
    let _out = at(&mut fauna, Founder::Browser, 0, 42);
    let north_edge = at(&mut fauna, Founder::Browser, 2, 43);
    let corner = at(&mut fauna, Founder::Browser, 47, 47);
    let _other = at(&mut fauna, Founder::Blind, 0, 1);
    let _far = at(&mut fauna, Founder::Browser, 24, 24);
    let site = |fauna: &Fauna, id: u64| animal(fauna, id).site;
    let want: Vec<Site> = [seam, south_edge, north_edge, corner].iter().map(|&id| site(&fauna, id)).collect();
    let a: Animal = animal(&fauna, me);
    let scan = crate::near::graze_mates(&fauna, &view, &a, 1.0);
    fauna.near_bodies.open();
    let got = crate::near::graze_mates(&fauna, &view, &a, 1.0);
    fauna.near_bodies.close();
    assert_eq!(scan, want, "the scan on a torus: the mates in the square and one row, in roster order");
    assert_eq!(got, want, "through the window: the same");
}
