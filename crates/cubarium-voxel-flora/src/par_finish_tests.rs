//! **PAR-FINISH: the plant step's finish on the workers gives the one-thread finish.**
//!
//! Every pass moved onto the workers keeps its one-thread path behind
//! [`crate::step::serial_reference`] or a fan-out floor. A case runs a small world once on that
//! path and once threaded at 1, 2 and 8 threads with the floor at one item (so a few dozen
//! items split as a slice's thousands do), and compares the saved layer and world after every
//! tick; it also checks that the fixture made each threaded path run. Nothing here pins a
//! number: the expectation is the one-thread path's own result.

use cubarium_voxel::{Material, Topology, World, fixture};

use crate::plant_threads_tests::{busy, run};
use crate::seeds::{landing, spore_pick_for_tests, spore_tries_for_tests};
use crate::step::{FinishCount, finish_counts, sorted_unique, with_test_pieces};
use crate::{Dispersal, FloraConfig, Site, Species};

const THREADS: [usize; 3] = [1, 2, 8];

/// The plant clock of the busy world, in ticks.
const E: u32 = 40;

/// **The whole finish, threaded, is the one-thread finish, and every moved pass ran**: three
/// clocks of the busy world (sliced in tiles, and whole), chained and overlapped, the saved
/// layer and world equal after every tick at 1, 2 and 8 threads.
#[test]
fn the_threaded_finish_is_the_one_thread_finish_and_each_moved_pass_runs() {
    let mut seen = [0u64; FinishCount::N];
    for (slices, tile) in [(20, 4), (1, 0)] {
        for planned in [false, true] {
            let label = format!("{slices} slices, tile {tile}, {}", if planned { "overlapped" } else { "chained" });
            let (_, want) = run(busy(slices, tile), planned, 1, true, 3 * E);
            for threads in THREADS {
                let before = finish_counts();
                let (_, got) = run(busy(slices, tile), planned, threads, false, 3 * E);
                let after = finish_counts();
                for k in 0..FinishCount::N {
                    seen[k] += after[k] - before[k];
                }
                for (t, (a, b)) in want.iter().zip(&got).enumerate() {
                    assert!(a.0 == b.0, "{label}, {threads} threads: the plants differ from the one-thread finish's after tick {}", t + 1);
                    assert!(a.1 == b.1, "{label}, {threads} threads: the world differs from the one-thread finish's after tick {}", t + 1);
                }
            }
        }
    }
    // MYC-SWITCH: no saprotroph stand casts spores any more, so `SporeFaces` has no witness
    // here (the spore path goes in MYC-CLEAN).
    for k in [FinishCount::AheadUsed, FinishCount::AheadStale, FinishCount::GrowChunksOverGaps, FinishCount::SortedInPieces] {
        assert!(seen[k as usize] > 0, "fixture: the threaded path {k:?} never ran ({seen:?})");
    }
}

/// `sorted_unique` in pieces is one sort and dedup, whatever the pieces.
#[test]
fn ground_sites_sorted_in_pieces_are_one_sort_and_dedup() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        state = cubarium_voxel::mix(state);
        state
    };
    for n in [0usize, 1, 2, 7, 100, 1000] {
        let sites: Vec<Site> = (0..n)
            .map(|_| {
                let r = next();
                // Few distinct values: many repeats, as the step's marks are.
                Site { x: (r % 5) as u32, y: ((r >> 8) % 3) as u32, z: ((r >> 16) % 7) as u32 }
            })
            .collect();
        let mut want = sites.clone();
        want.sort_unstable();
        want.dedup();
        for threads in THREADS {
            let got = with_test_pieces(false, 1, || sorted_unique(sites.clone(), threads));
            assert_eq!(got, want, "{n} sites on {threads} threads");
        }
    }
}

/// Soil faces at `y = 1` round a torus, and a rock roof at `y = 4` over every column whose
/// `x` is below `roofed`: those columns' floors lie under a roof, in the dark.
fn roofed_floor(width: u32, depth: u32, roofed: u32) -> World {
    let mut c = fixture::config(width, 8, depth, Topology::Torus);
    c.soil_hold_deg = 0.0;
    c.seed = 31;
    fixture::shaped(c, |x, y, _| match y {
        1 => Material::Soil,
        4 if (x as u32) < roofed => Material::Rock,
        _ => Material::Air,
    })
}

/// **A spore's landing read in parts is its landing**: its tries' faces drawn first, their
/// gates read apart, and the pick made from them, for a spore species that favours the dark
/// and for one that does not, from every face of a world half under a roof.
#[test]
fn a_spore_landing_read_in_parts_is_the_landing() {
    let w = roofed_floor(16, 6, 8);
    let view = w.view();
    for dark in [false, true] {
        let mut c = FloraConfig::for_voxel_size(w.config().voxel_m);
        c.groundcover_field = false;
        let s = c.species_mut(Species::Glowcap);
        s.dispersal = Dispersal::Spores;
        s.hop = 3;
        s.spore_tries = 6;
        // Its only closed gate the substrate (as the spore cases of `plant_threads_tests`).
        s.rooting_depth = 1;
        s.rooting_radius = 1;
        s.substrate_reach_up_down = 0;
        s.substrate_required = true;
        s.establish_substrate_min = 0.125;
        s.establish_water_min = 0.0;
        s.establish_saturated_max = 1.0;
        s.establish_light_min = 0.0;
        s.establish_light_margin = 0.0;
        s.dark_sky_full = 0.0;
        s.dark_establish_min = 0.0;
        s.drown_depth_m = 1.0;
        s.water_depth_min_m = 0.0;
        if dark {
            s.dark_spore_bias = 4.0;
            s.dark_sky_max = 0.9;
        } else {
            s.dark_spore_bias = 0.0;
            s.dark_sky_max = 0.0;
        }
        let sc = c.species(Species::Glowcap).clone();
        // Litter on the floor of two columns in three: some tried faces pass, some do not.
        let mut ground: Vec<crate::Ground> = Vec::new();
        for x in 0..16u32 {
            for z in 0..6u32 {
                if x % 3 != 0 {
                    let mut g = crate::Ground::new(Site { x, y: 1, z }, 0.0);
                    g.litter = 0.25;
                    ground.push(g);
                }
            }
        }
        ground.sort_by_key(|g| g.site);
        let (mut banked, mut under) = (0, 0);
        for tick in 1..=4u64 {
            for x in 0..16u32 {
                for z in 0..6u32 {
                    for y in [1u32, 4] {
                        let home = Site { x, y, z };
                        if !view.is_support(i64::from(x), y, z) {
                            continue;
                        }
                        let want = landing(&view, &ground, &c, &sc, home, 1.0, w.config().seed, tick);
                        let tries = spore_tries_for_tests(&view, &sc, home, w.config().seed, tick);
                        under += tries.0.iter().filter(|f| !f.1).count();
                        let got = spore_pick_for_tests(&view, &ground, &sc, tries);
                        assert_eq!(got, want, "dark {dark}: the landing from {home:?} on tick {tick}");
                        banked += usize::from(matches!(want, crate::seeds::Landing::Bank(_)));
                    }
                }
            }
        }
        assert!(banked > 0, "fixture (dark {dark}): no spore landed in a bank");
        assert!(!dark || under > 0, "fixture: no dark spore tried a face under a roof");
    }
}

/// A shallow pool `width × depth` over a bedrock floor (one cell of water on every column with
/// `x` below `wet`, the rest dry), the day clock off: film grows and spreads on the wet part.
fn pool(width: u32, depth: u32, wet: u32) -> World {
    use cubarium_voxel::weather::{DayClock, DayMode};
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig};
    let mut w = World::empty(VoxelConfig {
        width,
        height: 6,
        depth,
        voxel_m: 0.25,
        seed: 23,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        rain_m_per_s: 0.0,
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let cell = w.config().voxel_volume();
    for z in 0..depth {
        for x in 0..wet {
            w.apply(WorldCommand::AddWater { x: i64::from(x), y: 1, z, volume_m3: cell });
        }
    }
    w
}

/// **The film's spread, planned on the workers, is the one-thread spread**: film on every
/// fourth face of a pool, most of its neighbours with no ground entry yet (so the moves'
/// carried searches meet the entries the spread itself inserts), stepped 200 ticks at 1, 2
/// and 8 threads against the one-thread path, the saved layer and world equal after each.
#[test]
fn the_film_spread_planned_on_the_workers_is_the_one_thread_spread() {
    let start_world = pool(24, 10, 18);
    let mut start = crate::Flora::in_world(&start_world, FloraConfig::default());
    let organic = 0.01;
    for z in 0..10u32 {
        for x in (0..18u32).step_by(4) {
            let site = Site { x, y: 0, z };
            let i = crate::step::provisioned_slot(&start.config, &mut start.ground, site, &mut start.ledger);
            let g = &mut start.ground[i];
            g.film += organic;
            g.film_mineral += 0.02 * organic;
            g.film_energy += 2.0 * organic;
            start.ledger.seeded_organic_in += organic;
            start.ledger.seeded_mineral_in += 0.02 * organic;
            start.ledger.seeded_energy_in += 2.0 * organic;
            start.ledger.film_seeded += organic;
        }
    }
    let entries = start.ground.len();
    let go = |threads: usize, serial: bool| {
        let (mut world, mut flora) = (start_world.clone(), start.clone());
        let mut after = Vec::new();
        with_test_pieces(serial, 1, || {
            for _ in 0..200 {
                world.step();
                flora.step_with(&mut world, threads);
                after.push((crate::snapshot::encode(&flora), cubarium_voxel::snapshot::encode(&world)));
            }
        });
        (flora, after)
    };
    let (reference, want) = go(1, true);
    assert!(reference.ground.len() > entries, "fixture: the spread gave no new face a ground entry");
    for threads in THREADS {
        let before = finish_counts()[FinishCount::FilmMoves as usize];
        let (_, got) = go(threads, false);
        assert!(finish_counts()[FinishCount::FilmMoves as usize] > before, "fixture: no film move was planned on {threads} threads");
        for (t, (a, b)) in want.iter().zip(&got).enumerate() {
            assert!(a.0 == b.0, "{threads} threads: the plants differ from the one-thread spread's after tick {}", t + 1);
            assert!(a.1 == b.1, "{threads} threads: the world differs after tick {}", t + 1);
        }
    }
}
