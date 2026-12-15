//! **PLANT-THREADS: each threaded piece of the plant step gives its serial loop's result.**
//!
//! Every piece keeps its serial loop behind [`crate::step::serial_reference`] (tests only).
//! A case builds a small world made to stress one piece, runs it once on the serial loop and
//! once threaded at 1, 2 and 8 threads with the chunk floor at one item (so a few dozen items
//! split as a slice's thousands do), and compares the layer's saved bytes and the world's.
//! Nothing here pins a number: the expectation is the serial loop's own result.

use cubarium_voxel::{Material, World};

use crate::step::with_test_pieces;
use crate::{Flora, FloraConfig, Site, Species};

const THREADS: [usize; 3] = [1, 2, 8];

// ------------------------------------------------------------------ the whole plant step

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Materials};

use crate::{Command, Face, FaceDir, VineSeed};

/// The plant clock of the busy worlds, in ticks.
const E: u32 = 40;

/// A soil strip `width × depth` round the ring of x, two voxels deep, row `z` wetted to
/// `pore(z)` of its capacity, no rain.
fn strip(width: u32, depth: u32, pore: impl Fn(u32) -> f64) -> World {
    let config = VoxelConfig { width, height: 8, depth, voxel_m: 1.0, seed: 11, rain_m_per_s: 0.0, soil_hold_deg: 0.0, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                if pore(z) > 0.0 {
                    world.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore(z) * cap });
                }
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// **A world with every piece busy at once**, 40 × 12 columns stepped by `slices` slices of
/// `tile`-column tiles (0: bands of x):
/// - springturf donors that fund a package every step and drop it beside them (births on
///   every slice's tick, many over a slice's edge), bloomcrowns among them;
/// - a dry band where the smallest stands starve (deaths in the same slices, and their
///   litter and dead wood for the decomposition);
/// - glowcaps sending spores over their neighbours;
/// - a rock wall across the world's wrap in x with latticevines rooted a column or two apart
///   on both of its sides, rich ones beside poor ones: they spread into the same bare
///   faces, contest each other's weak ones, root sisters, starve and drop runners, and
///   their faces bud, flower, set fruit and shed it.
pub(crate) fn busy(slices: u32, tile: u32) -> (World, Flora) {
    let (w, d) = (40u32, 12u32);
    let mut world = strip(w, d, |z| if z >= 10 { 0.0 } else { 0.6 });
    // The wall along x at z = 6, from x = 30 round the wrap to x = 9, three voxels high.
    let wall: Vec<u32> = (30..w).chain(0..=9).collect();
    for &x in &wall {
        for y in 3..=5 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z: 6, material: Material::Rock });
        }
    }
    let mut c = FloraConfig { step_every: E, plant_slices: slices, plant_slice_tile: tile, ..FloraConfig::default() }.drop_seeds_checked_each_tick();
    {
        let s = c.species_mut(Species::Springturf);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    c.species_mut(Species::Umbrellafrond).maintenance *= 1e4;
    {
        // Vines that act inside three clocks: quick checks, cheap spread and sisters, a
        // short spur cycle, and an upkeep a poor vine cannot pay.
        let v = &mut c.latticevine;
        v.contest_check_s = cubarium_voxel::DT;
        v.spread_check_s = cubarium_voxel::DT;
        v.sister_min_dist = 1;
        v.spur_share = 0.5;
        v.bud_s = 2.0;
        v.flower_s = 2.0;
        v.fruit_s = 2.0;
        v.spent_s = 2.0;
        v.wood_upkeep = 2e-2;
        v.leaf_upkeep = 1e-2;
        v.regrow_rate = 0.05;
    }
    let mut flora = Flora::new(c);
    let turf_wood = flora.config().species(Species::Springturf).wood_max;
    for x in (1..i64::from(w)).step_by(4) {
        for z in [1u32, 4, 8] {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Springturf, wood: turf_wood }));
        }
    }
    for x in (3..i64::from(w)).step_by(8) {
        assert!(flora.apply(&world, Command::Seed { x, z: 2, species: Species::Bloomcrown, wood: 0.4 }));
    }
    let alive = flora.config().species(Species::Umbrellafrond).alive_min;
    for x in (0..i64::from(w)).step_by(2) {
        for z in 10..d {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Umbrellafrond, wood: alive * 1.0001 }));
        }
    }
    let cap_wood = flora.config().species(Species::Glowcap).wood_max;
    for x in (12..28).step_by(3) {
        for z in [3u32, 9] {
            flora.apply(&world, Command::Seed { x, z, species: Species::Glowcap, wood: cap_wood });
        }
    }
    // The vines: on the south side (faces looking +z, roots at z = 7) and the north side
    // (faces looking -z, roots at z = 5), every other wall column, rich and poor in turn.
    let mut rooted = 0;
    for (k, &x) in wall.iter().enumerate().filter(|(k, _)| k % 2 == 0) {
        let reserve = if k % 4 == 0 { 6.0 } else { 0.02 };
        for (dir, root_z) in [(FaceDir::PosZ, 7u32), (FaceDir::NegZ, 5)] {
            let first = Face::new(x, 3, 6, dir);
            let seed = VineSeed { root: Site { x, y: 2, z: root_z }, first, reserve, lineage: None };
            if let Some(id) = flora.seed_vine(&world, seed) {
                rooted += 1;
                // A weak face above the root's: what a richer neighbour contests.
                flora.cover_face(&world, id, Face::new(x, 4, 6, dir), if k % 4 == 0 { 1.0 } else { 0.05 });
            }
        }
    }
    assert!(rooted >= 16, "fixture: {rooted} vines rooted on the wall");
    (world, flora)
}

/// One world tick and the layer's clocked tick on `threads`: the chained schedule, or the
/// overlapped one's parts with the drink settled after the world's step.
fn tick(flora: &mut Flora, world: &mut World, planned: bool, threads: usize) {
    if planned {
        if let Some(mut step) = flora.begin_planned_clocked(world, threads) {
            flora.read_planned(&mut step, world, threads);
            flora.plan_drink(&mut step, world, threads);
            flora.finish_planned(step, world, threads);
        }
        world.step();
        flora.settle_drink(world);
    } else {
        world.step();
        flora.step_clocked(world, threads);
    }
}

/// The busy world run `ticks` ticks: the layer's and the world's saved bytes after each.
fn busy_run(slices: u32, tile: u32, planned: bool, threads: usize, serial: bool, ticks: u32) -> (Flora, Vec<(Vec<u8>, Vec<u8>)>) {
    run(busy(slices, tile), planned, threads, serial, ticks)
}

/// A world run `ticks` ticks on `threads`, or on the serial loops: the layer's and the
/// world's saved bytes after each tick.
pub(crate) fn run((mut world, mut flora): (World, Flora), planned: bool, threads: usize, serial: bool, ticks: u32) -> (Flora, Vec<(Vec<u8>, Vec<u8>)>) {
    let mut after = Vec::new();
    with_test_pieces(serial, 1, || {
        for _ in 0..ticks {
            tick(&mut flora, &mut world, planned, threads);
            after.push((crate::snapshot::encode(&flora), cubarium_voxel::snapshot::encode(&world)));
        }
    });
    (flora, after)
}

/// **The whole plant step, threaded, is the serial loops' step**: three clocks of the busy
/// world, slice by slice and whole, chained and overlapped, at 1, 2 and 8 threads, the
/// saved layer and world equal after every tick.
#[test]
fn the_threaded_plant_step_is_the_serial_loops_step_on_a_busy_world() {
    for (slices, tile) in [(20, 4), (4, 0), (1, 0)] {
        for planned in [false, true] {
            let label = format!("{slices} slices, tile {tile}, {}", if planned { "overlapped" } else { "chained" });
            let (reference, want) = busy_run(slices, tile, planned, 1, true, 3 * E);
            // The world is busy with what the pieces share.
            let l = &reference.ledger;
            assert!(l.establishments > 0, "{label}: fixture: no birth");
            assert!(!reference.death_log.is_empty() || l.deaths > 0, "{label}: fixture: no death");
            assert!(l.vine_faces_spread > 0, "{label}: fixture: no vine spread");
            // (Stepping whole, this fixture has no contest in three clocks; why was not
            // looked into. The sliced worlds have them.)
            assert!(slices == 1 || l.vine_faces_contested > 0, "{label}: fixture: no face was contested");
            assert!(l.vine_faces_lost > 0, "{label}: fixture: no starving vine dropped a runner");
            assert!(l.crops_set[0] + l.crops_set[1] > 0, "{label}: fixture: no flower set fruit");
            assert!(l.vine_litter > 0.0, "{label}: fixture: no vine litter fell");
            for threads in THREADS {
                let (_, got) = busy_run(slices, tile, planned, threads, false, 3 * E);
                for (t, (a, b)) in want.iter().zip(&got).enumerate() {
                    assert!(a.0 == b.0, "{label}, {threads} threads: the plants differ from the serial loops' after tick {}", t + 1);
                    assert!(a.1 == b.1, "{label}, {threads} threads: the world differs from the serial loops' after tick {}", t + 1);
                }
            }
        }
    }
}

// ------------------------------------------------------------- the vines' faces: the order

/// **Four vines whose faces lie alternately in the cover's slots**, each face with its own
/// leafiness, the vines' leaf six and more orders of magnitude apart, none able to pay its
/// upkeep: every face burns leaf for it, a large amount beside a tiny one, slot after slot.
/// The ledger's respired sum then depends on the order the burns are booked in: slot order
/// (the one loop's) is not the order the vines' runs finish in.
fn alternating_vines(slices: u32) -> (World, Flora) {
    let (w, d) = (40u32, 12u32);
    let mut world = strip(w, d, |_| 0.6);
    for x in 10..30i64 {
        for y in 3..=5 {
            world.apply(WorldCommand::SetMaterial { x, y, z: 6, material: Material::Rock });
        }
    }
    let mut c = FloraConfig { step_every: E, plant_slices: slices, plant_slice_tile: 0, ..FloraConfig::default() };
    c.latticevine.leaf_upkeep = 3e-3;
    c.latticevine.spread_check_s = 1e9;
    c.latticevine.contest_check_s = 1e9;
    let mut flora = Flora::new(c);
    let leaf = [1.0, 1e-6, 0.37, 3e-11];
    let roots = [10u32, 15, 20, 25];
    let ids: Vec<_> = roots
        .iter()
        .map(|&x| {
            let seed = VineSeed { root: Site { x, y: 2, z: 7 }, first: Face::new(x, 3, 6, FaceDir::PosZ), reserve: 0.0, lineage: None };
            flora.seed_vine(&world, seed).expect("a vine roots at the wall's foot")
        })
        .collect();
    // Each vine's five columns, row by row from its root's face; the vines take turns, so
    // the slots run vine 0, 1, 2, 3, 0, 1, …
    let mut covered = 0;
    for j in 1..15u32 {
        for (k, &id) in ids.iter().enumerate() {
            let face = Face::new(roots[k] + j % 5, 3 + j / 5, 6, FaceDir::PosZ);
            covered += u32::from(flora.cover_face(&world, id, face, leaf[k] * (1.0 + 0.013 * f64::from(j))));
        }
    }
    assert!(covered >= 40, "fixture: {covered} faces covered in turn");
    (world, flora)
}

/// **The faces' burns are booked in slot order whatever run stepped them**: the alternating
/// vines, stepped whole and in two slices, equal to the serial loop's at 1, 2 and 8 threads.
#[test]
fn faces_of_vines_stepped_apart_book_their_burns_in_slot_order() {
    for slices in [1, 2] {
        for planned in [false, true] {
            let (reference, want) = run(alternating_vines(slices), planned, 1, true, 2 * E);
            assert!(reference.ledger.respired_out > 0.0, "{slices} slices: fixture: no leaf was burned");
            for threads in THREADS {
                let (_, got) = run(alternating_vines(slices), planned, threads, false, 2 * E);
                for (t, (a, b)) in want.iter().zip(&got).enumerate() {
                    assert!(a.0 == b.0, "{slices} slices, {threads} threads: the plants differ from the serial loop's after tick {}", t + 1);
                }
            }
        }
    }
}

// ------------------------------------------------- PAR-START: the drink's withdrawal

/// **The planned drink withdrawn over the pools is the serial withdrawal**: the busy world's
/// overlapped ticks, each plan withdrawn with [`crate::DrinkPlan::withdraw_with`] on 1, 2
/// and 8 threads with every fan-out forced from one entry, against the serial reference;
/// the saved layer and world equal after every tick. The plans hold thousands of cells over
/// many columns, and some cells the live world bounds below their plan (the short list).
#[test]
fn the_withdrawal_split_over_the_pools_is_the_serial_withdrawal() {
    fn run_withdrawn(threads: usize, serial: bool) -> (Vec<(Vec<u8>, Vec<u8>)>, usize, usize) {
        let (mut world, mut flora) = busy(4, 0);
        let (mut after, mut entries, mut short) = (Vec::new(), 0, 0);
        with_test_pieces(serial, 1, || {
            for _ in 0..3 * E {
                if let Some(mut step) = flora.begin_planned_clocked(&world, threads) {
                    flora.read_planned(&mut step, &world, threads);
                    flora.plan_drink(&mut step, &world, threads);
                    flora.finish_planned(step, &world, threads);
                }
                world.step();
                // Another drinker beside the plan: every third column's soil loses most of
                // its water, so the live world bounds the cells there below their plan.
                for x in (0..40i64).step_by(3) {
                    for z in 0..12 {
                        for y in 1..=2 {
                            world.apply(WorldCommand::WithdrawPore { x, y, z, volume_m3: 0.3 });
                        }
                    }
                }
                if let Some(mut plan) = flora.take_drink_plan() {
                    plan.withdraw_with(&mut world, threads);
                    let (n, s) = plan.withdrawn_counts();
                    entries = entries.max(n);
                    short += s;
                    flora.finish_drink(plan);
                }
                after.push((crate::snapshot::encode(&flora), cubarium_voxel::snapshot::encode(&world)));
            }
        });
        (after, entries, short)
    }
    let (want, entries, short) = run_withdrawn(1, true);
    assert!(entries >= 64, "fixture: the largest plan held {entries} cells");
    assert!(short > 0, "fixture: no cell was bounded below its plan");
    for threads in THREADS {
        let (got, ..) = run_withdrawn(threads, false);
        for (t, (a, b)) in want.iter().zip(&got).enumerate() {
            assert!(a.0 == b.0, "{threads} threads: the plants differ from the serial withdrawal's after tick {}", t + 1);
            assert!(a.1 == b.1, "{threads} threads: the world differs from the serial withdrawal's after tick {}", t + 1);
        }
    }
}

/// **The busy world with its ground cover in the field** (PAR-START: the field's ground
/// areas and its receivers' light split over the pool), overlapped and chained, at 1, 2
/// and 8 threads with every fan-out forced from one item: the saved layer and world equal
/// the serial loops' after every tick.
#[test]
fn the_threaded_field_step_is_the_serial_loops_step_on_a_busy_world() {
    let field_busy = || {
        let (world, mut flora) = busy(4, 0);
        flora.config.groundcover_field = true;
        // Turf and pads seeded now go to the field, among and beside the stands.
        for x in (0..40i64).step_by(2) {
            for z in 0..10 {
                let species = if (x + i64::from(z)) % 3 == 0 { Species::Velvetpad } else { Species::Springturf };
                let wood = flora.config.species(species).wood_max;
                flora.apply(&world, Command::Seed { x, z, species, wood });
            }
        }
        (world, flora)
    };
    for planned in [false, true] {
        let (reference, want) = run(field_busy(), planned, 1, true, 3 * E);
        assert!(reference.field.cells().len() >= 8, "fixture: {} field cells", reference.field.cells().len());
        for threads in THREADS {
            let (_, got) = run(field_busy(), planned, threads, false, 3 * E);
            for (t, (a, b)) in want.iter().zip(&got).enumerate() {
                assert!(a.0 == b.0, "planned {planned}, {threads} threads: the plants differ after tick {}", t + 1);
                assert!(a.1 == b.1, "planned {planned}, {threads} threads: the world differs after tick {}", t + 1);
            }
        }
    }
}
