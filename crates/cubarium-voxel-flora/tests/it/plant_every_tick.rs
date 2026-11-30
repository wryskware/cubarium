//! **PLANT-EVERY-TICK** (Wrysk, 2026-11-30: "half-size plant slices every tick (40 slices per
//! 2 s instead of 20 on alternating ticks, same 2 s period)"). The default config's plant
//! clock steps one slice on every tick of the clock, and every stand still steps exactly once
//! a clock with the clock's whole time step, across a save and load in the middle of a clock.
//!
//! The census reads which stands stepped on which tick off a clock that adds the step's `dt`
//! and nothing else: a dry bloomcrown's curing clock `dry_s` (the fixture sets `cure_after_s`
//! beyond the run so it never cures), as `plant_spread_indep` does.

use std::collections::{BTreeMap, BTreeSet};

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, Species};

/// A dry soil strip `width × depth`, two voxels deep, no rain.
fn plot(width: u32, depth: u32) -> World {
    let config = VoxelConfig { width, height: 8, depth, voxel_m: 1.0, seed: 11, rain_m_per_s: 0.0, ..VoxelConfig::default() };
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

/// The default clock and slices; tiles of two columns, so a small plot has more tiles than
/// slices; a dry bloomcrown's curing clock runs and never cures inside a test.
fn layer() -> FloraConfig {
    let mut c = FloraConfig { plant_slice_tile: 2, ..FloraConfig::default() };
    let b = c.species_mut(Species::Bloomcrown);
    b.cure_after_s = 1e9;
    b.cure_water = 0.5;
    b.cure_resume_water = 0.9;
    b.cure_max_s = 0.0;
    c
}

/// A bloomcrown on one column of every 2 × 2 tile of a 40 × 8 plot: every slice holds stands.
fn planted() -> (Flora, World) {
    let world = plot(40, 8);
    let mut flora = Flora::new(layer());
    for x in (0..40).step_by(2) {
        for z in (0..8).step_by(2) {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Bloomcrown, wood: 0.4 }), "seed at ({x}, {z})");
        }
    }
    (flora, world)
}

/// One world tick and the layer's clocked tick (the chained schedule).
fn tick(flora: &mut Flora, world: &mut World) {
    world.step();
    flora.step_clocked(world, 1);
}

/// Per tick of the run, the stand ids whose curing clock moved and by how much.
type Census = Vec<BTreeMap<u64, f64>>;

fn census(flora: &mut Flora, world: &mut World, ticks: u64, reload_after: Option<u64>) -> Census {
    let mut last: BTreeMap<u64, f64> = flora.view().stands.iter().map(|s| (s.id, s.dry_s)).collect();
    let mut out = Vec::new();
    for call in 1..=ticks {
        tick(flora, world);
        let mut moved = BTreeMap::new();
        for s in flora.view().stands.iter() {
            let was = last.insert(s.id, s.dry_s).expect("no stand is born on a dry plot");
            if s.dry_s != was {
                moved.insert(s.id, s.dry_s - was);
            }
        }
        out.push(moved);
        if reload_after == Some(call) {
            let bytes = cubarium_voxel_flora::snapshot::encode(flora);
            *flora = cubarium_voxel_flora::snapshot::decode(&bytes).expect("the layer loads");
        }
    }
    out
}

/// **One slice on every tick of the clock, every stand once a clock.** Over three clocks of
/// the default config: no tick steps no stand; within each clock the ticks' stand sets are
/// disjoint and together every stand; a stand steps on one residue of the clock, and each of
/// its steps after the first covers exactly one clock of time.
#[test]
fn the_default_clock_steps_a_slice_on_every_tick_and_every_stand_once_a_clock() {
    let c = layer();
    let every = u64::from(c.step_every);
    assert_eq!(u64::from(c.spread_slices()), every, "the default clock: one slice a tick (the approved schedule)");
    let (mut flora, mut world) = planted();
    let ids: BTreeSet<u64> = flora.view().stands.iter().map(|s| s.id).collect();
    assert_eq!(ids.len(), 80);
    let run = census(&mut flora, &mut world, 3 * every, None);
    for (t, moved) in run.iter().enumerate() {
        assert!(!moved.is_empty(), "tick {} of the run stepped no stand", t + 1);
    }
    for clock in run.chunks(every as usize) {
        let mut seen = BTreeSet::new();
        for moved in clock {
            for id in moved.keys() {
                assert!(seen.insert(*id), "stand {id} stepped twice in one clock");
            }
        }
        assert_eq!(seen, ids, "every stand steps once a clock");
    }
    let mut ticks_of: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (t, moved) in run.iter().enumerate() {
        for (&id, &dt) in moved {
            ticks_of.entry(id).or_default().push(t);
            if t as u64 >= every {
                let want = every as f64 * DT;
                assert!((dt - want).abs() <= 1e-9 * want, "stand {id} at run tick {}: a step of {dt} s, not one clock's {want} s", t + 1);
            }
        }
    }
    for (id, t) in &ticks_of {
        assert_eq!(t.len(), 3, "stand {id}: {t:?}");
        assert!(t.windows(2).all(|w| (w[1] - w[0]) as u64 == every), "stand {id} stepped on run ticks {t:?}, not a clock apart");
    }
    // A slice is about a fortieth of the plot: no tick carries much more than its share.
    let most = run.iter().map(BTreeMap::len).max().unwrap();
    assert!(most <= 2 * ids.len().div_ceil(every as usize), "a tick stepped {most} of {} stands", ids.len());
}

/// **A save and load in the middle of the clock skips no slice and runs none twice.** The
/// phase comes from the world's tick (which slice is due) and the layer's saved per-slice
/// counts (each step's span): a run saved and loaded on tick 57 (17 ticks into its second
/// clock) steps the same stands on the same ticks by the same time as one that was not.
#[test]
fn a_load_mid_clock_keeps_every_slice_on_its_tick() {
    let every = u64::from(layer().step_every);
    let (mut a, mut world_a) = planted();
    let (mut b, mut world_b) = planted();
    let whole = census(&mut a, &mut world_a, 3 * every, None);
    let loaded = census(&mut b, &mut world_b, 3 * every, Some(every + 17));
    assert_eq!(whole, loaded, "the census across the load");
    let dry = |f: &Flora| f.view().stands.iter().map(|s| (s.id, s.dry_s.to_bits())).collect::<Vec<_>>();
    assert_eq!(dry(&a), dry(&b));
}
