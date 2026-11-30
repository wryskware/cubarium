//! SCHEDULE-TESTS: the independent tests of PLANT-EVERY-TICK (Wrysk, 2026-11-30: "half-size
//! plant slices every tick (40 slices per 2 s instead of 20 on alternating ticks, same 2 s
//! period)").
//!
//! The law: every stand steps once a plant clock with exactly one clock's time, so at each of
//! its steps the time a stand has been given equals the ticks since the layer began (none
//! lost, none doubled), from any starting tick, across a save and load on any tick, at any
//! thread count. A live change of `plant_slices` is the old code's (the per-slice counts are
//! re-seeded from the stalest): its tests bound what that gains and assert that it loses
//! nothing and settles within a clock.
//!
//! The census reads the step's `dt` off a dry bloomcrown's curing clock `dry_s`, which adds
//! each plant step's `dt` and nothing else (the fixture of `plant_spread_indep`; checked
//! here by the whole-step case, where the identity is the clock's own arithmetic).

use std::collections::BTreeMap;

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, Species};

const E: u64 = 40;

fn plot(width: u32, depth: u32) -> World {
    let config = VoxelConfig { width, height: 8, depth, voxel_m: 1.0, seed: 5, rain_m_per_s: 0.0, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// The default clock with `slices`, tiles of two columns; a dry bloomcrown never cures.
fn layer(slices: u32) -> FloraConfig {
    let mut c = FloraConfig { plant_slice_tile: 2, plant_slices: slices, ..FloraConfig::default() };
    assert_eq!(u64::from(c.step_every), E, "setup: the default plant clock is 40 ticks (2 s)");
    let b = c.species_mut(Species::Bloomcrown);
    b.cure_after_s = 1e9;
    b.cure_water = 0.5;
    b.cure_resume_water = 0.9;
    b.cure_max_s = 0.0;
    c
}

/// A bloomcrown on one column of every 2 x 2 tile of a 40 x 8 plot, after the world has run
/// `start` ticks alone (the layer begins on world tick `start`).
fn planted(slices: u32, start: u64, period: u64) -> (Flora, World) {
    let mut world = plot(40, 8);
    for _ in 0..start {
        world.step();
    }
    let mut config = layer(slices);
    config.step_every = period as u32;
    let mut flora = Flora::new(config);
    for x in (0..40).step_by(2) {
        for z in (0..8).step_by(2) {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Bloomcrown, wood: 0.4 }), "seed at ({x}, {z})");
        }
    }
    (flora, world)
}

/// One tick: per stand that stepped, the step's seconds; and the world tick it ran on.
type Tick = (u64, BTreeMap<u64, f64>);

fn run(flora: &mut Flora, world: &mut World, ticks: u64, threads: usize, mut between: impl FnMut(u64, &mut Flora)) -> Vec<Tick> {
    let mut last: BTreeMap<u64, f64> = flora.view().stands.iter().map(|s| (s.id, s.dry_s)).collect();
    let mut out = Vec::new();
    for call in 1..=ticks {
        world.step();
        flora.step_clocked(world, threads);
        let mut moved = BTreeMap::new();
        for s in flora.view().stands.iter() {
            let was = last.insert(s.id, s.dry_s).expect("no stand is born on a dry plot");
            if s.dry_s != was {
                moved.insert(s.id, s.dry_s - was);
            }
        }
        out.push((world.tick(), moved));
        between(call, flora);
    }
    out
}

fn reload(flora: &mut Flora) {
    let bytes = cubarium_voxel_flora::snapshot::encode(flora);
    *flora = cubarium_voxel_flora::snapshot::decode(&bytes).expect("the layer loads");
}

/// Per stand: (the run's tick index of each step, 1-based from the layer's start; the time
/// it had been given in all, after that step).
fn steps_of(census: &[Tick]) -> BTreeMap<u64, Vec<(u64, f64)>> {
    let mut out: BTreeMap<u64, Vec<(u64, f64)>> = BTreeMap::new();
    let mut given: BTreeMap<u64, f64> = BTreeMap::new();
    for (k, (_, moved)) in census.iter().enumerate() {
        for (&id, &dt) in moved {
            let g = given.entry(id).or_default();
            *g += dt;
            out.entry(id).or_default().push((k as u64 + 1, *g));
        }
    }
    out
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// **Every stand once a clock with exactly the ticks since its last step, from any starting
/// tick, at alternating-tick and every-tick cadences; the same census after a save and load on
/// every tick, and at 2 and 8 threads.** The layer begins on world ticks 0, 1, 17 and 39 (any
/// phase of the clock). For each stand: its steps are a clock apart, its first comes within
/// the first clock, and after each the time it was given equals the ticks since the layer
/// began. At 40 slices every tick steps some stand; at 19 slices on a 38-tick clock, only the even world ticks do,
/// every one of them. Both named counts survive a save.
#[test]
fn every_stand_steps_once_a_clock_with_its_exact_time_across_loads_and_threads() {
    for (slices, period) in [(40u32, E), (19, 38)] {
        for start in [0u64, 1, 17, 39] {
            let label = format!("{slices} slices, layer begun on world tick {start}");
            let ticks = 3 * period + 7;
            let (mut a, mut wa) = planted(slices, start, period);
            let ids: Vec<u64> = a.view().stands.iter().map(|s| s.id).collect();
            let whole = run(&mut a, &mut wa, ticks, 1, |_, _| {});
            for (k, (world_tick, moved)) in whole.iter().enumerate() {
                let even = world_tick % 2 == 0;
                if slices == 40 || even {
                    assert!(!moved.is_empty(), "{label}: run tick {} (world tick {world_tick}) stepped no stand", k + 1);
                } else {
                    assert!(moved.is_empty(), "{label}: odd world tick {world_tick} stepped stands with {slices} slices");
                }
            }
            let per = steps_of(&whole);
            assert_eq!(per.len(), ids.len(), "{label}: every stand stepped");
            for (id, s) in &per {
                assert!(s[0].0 <= period, "{label}: stand {id} first stepped on run tick {}, past the first clock", s[0].0);
                assert!(s.windows(2).all(|w| w[1].0 - w[0].0 == period), "{label}: stand {id} stepped on run ticks {:?}, not a clock apart", s.iter().map(|x| x.0).collect::<Vec<_>>());
                for &(k, given) in s {
                    assert!(close(given, k as f64 * DT), "{label}: stand {id} after its step on run tick {k} was given {given} s, not the {} s since the layer began", k as f64 * DT);
                }
            }
            // A save and load after every tick; 2 and 8 threads.
            let (mut b, mut wb) = planted(slices, start, period);
            let loaded = run(&mut b, &mut wb, ticks, 1, |_, f| reload(f));
            assert!(loaded == whole, "{label}: the census with a load after every tick differs");
            for threads in [2usize, 8] {
                let (mut c, mut wc) = planted(slices, start, period);
                let other = run(&mut c, &mut wc, ticks, threads, |_, _| {});
                assert!(other == whole, "{label}: the census at {threads} threads differs");
                let bits = |f: &Flora| f.view().stands.iter().map(|s| (s.id, s.dry_s.to_bits(), s.wood.to_bits())).collect::<Vec<_>>();
                assert_eq!(bits(&c), bits(&a), "{label}: the stands at {threads} threads");
            }
        }
    }
}

/// **A live change of `plant_slices` (20 -> 40, 40 -> 20, 40 -> 1, 1 -> 40, 40 -> 7, 7 -> 40,
/// 40 -> 55) on any tick of the clock loses no stand's time, gains at most one clock less a
/// tick, and settles within two clocks.** The old code's rule (unchanged by the package):
/// a changed count re-seeds every slice's count from the stalest, so a stand that stepped
/// recently is given the stalest slice's time on its next step. Per stand, after each step:
/// the time given minus the ticks since the layer began is never negative and at most
/// `E - 1` ticks; two clocks after the change, steps are a clock apart with a clock's time
/// and the surplus stays fixed. Changes whose new slices know every stand's age exactly
/// (1 -> 40: one count for the whole layer; 40 -> 55: clamped to 40, no change) give nothing.
#[test]
fn a_live_change_of_plant_slices_loses_no_time_and_settles_within_two_clocks() {
    let mut report = Vec::new();
    for (from, to) in [(20u32, 40u32), (40, 20), (40, 1), (1, 40), (40, 7), (7, 40), (40, 55)] {
        for at in [E, E + 1, E + 13, 2 * E - 1] {
            let label = format!("{from} -> {to} slices after run tick {at}");
            let (mut f, mut w) = planted(from, 0, E);
            let census = run(&mut f, &mut w, at + 4 * E, 1, |call, flora| {
                if call == at {
                    let mut c = flora.config().clone();
                    c.plant_slices = to;
                    flora.replace_config(c).expect("a valid config");
                }
            });
            let per = steps_of(&census);
            assert_eq!(per.len(), 80, "{label}: every stand stepped");
            let (mut most, mut longest) = (0.0f64, 0u64);
            for (id, s) in &per {
                for &(k, given) in s {
                    let surplus = given - k as f64 * DT;
                    assert!(surplus >= -1e-9, "{label}: stand {id} after its step on run tick {k} lost {} s", -surplus);
                    assert!(surplus <= (E - 1) as f64 * DT + 1e-9, "{label}: stand {id} after its step on run tick {k} was given {surplus} s more than the ticks since the layer began");
                    if from == 1 && to == 40 || to == 55 {
                        assert!(close(given, k as f64 * DT), "{label}: stand {id} gained {surplus} s on a change that knows every stand's age");
                    }
                    most = most.max(surplus);
                }
                longest = longest.max(s.windows(2).map(|w| w[1].0 - w[0].0).max().unwrap_or(0));
                let settled: Vec<&(u64, f64)> = s.iter().filter(|x| x.0 > at + 2 * E).collect();
                assert!(settled.len() >= 2, "{label}: stand {id} steps after the change");
                for w in settled.windows(2) {
                    assert_eq!(w[1].0 - w[0].0, E, "{label}: stand {id} two clocks after the change steps on run ticks {} and {}", w[0].0, w[1].0);
                    assert!(close(w[1].1 - w[0].1, E as f64 * DT), "{label}: stand {id} two clocks after the change steps {} s, not a clock", w[1].1 - w[0].1);
                }
                // None skipped: no stand waits more than two clocks less a tick for a step.
                assert!(s[0].0 <= E && longest < 2 * E, "{label}: stand {id} went {longest} ticks without a step");
            }
            report.push(format!("{from}->{to}@{}: surplus<={:.0} ticks, longest gap {longest}", at % E, most / DT));
        }
    }
    eprintln!("live plant_slices changes: {}", report.join("; "));
}
