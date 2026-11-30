//! SAVE-DEFAULTS-INDEP (independent test pass, 2026-11-30): **the plant clock across a change
//! of `plant_slices` on a load.** Requirement (SAVE-DEFAULTS brief): a world saved with 20
//! slices that loads at 40 skips no stand and steps none twice.
//!
//! The oracle is each stand's **total time given**: a stand planted before world tick 1 has,
//! at a step on world tick `t`, been given `t` ticks in all, whatever slice it is in and
//! however the slices changed (every step covers the ticks since that stand's own last step).
//! Given less, some of its time was skipped; given more, some was stepped twice. The time
//! given is read off a dry bloomcrown's curing clock `dry_s`, which adds the step's `dt` and
//! nothing else while the stand stays green and dry; the census checks that clock against
//! the rule before the change too, so a plot that is not dry fails as an oracle fault, not as
//! a clock fault.
//!
//! The load path is the real one (`decode_over` with the world, as the session's
//! `decode_in_world` calls it), under defaults and a one-row registry made here, so that a
//! retired value and a current default can be any pair; a live change is
//! `Flora::replace_config`, the function the load applies its moved config through.

use std::collections::BTreeMap;

use cubarium_voxel::registry::{Range, Registry, Row};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};

use crate::snapshot::{decode_over, encode};
use crate::{Command, Flora, FloraConfig, Species};

/// The plant clock of every case, named here (not the code default).
const EVERY: u64 = 40;
const W: u32 = 40;
const D: u32 = 8;

fn plot() -> World {
    let config = VoxelConfig { width: W, height: 8, depth: D, voxel_m: 1.0, seed: 5, rain_m_per_s: 0.0, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn config(slices: u32, tile: u32) -> FloraConfig {
    let mut c = FloraConfig {
        step_every: EVERY as u32,
        plant_slices: slices,
        plant_slice_tile: tile,
        groundcover_field: false,
        ..FloraConfig::default()
    };
    let b = c.species_mut(Species::Bloomcrown);
    b.cure_after_s = 1e9;
    b.cure_water = 0.5;
    b.cure_resume_water = 0.9;
    b.cure_max_s = 0.0;
    c
}

/// A dry bloomcrown on every column of every even row: every band and every 2 x 2 tile holds
/// stands, and every column of `x` does.
fn planted(slices: u32, tile: u32) -> (Flora, World) {
    let world = plot();
    assert_eq!(world.tick(), 0);
    let mut flora = Flora::new(config(slices, tile));
    for x in 0..i64::from(W) {
        for z in (0..D).step_by(2) {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Bloomcrown, wood: 0.4 }));
        }
    }
    (flora, world)
}

/// A registry whose only row is `flora.plant_slices`, retiring `old`.
fn retiring(old: u32) -> Registry {
    let retired: &'static [f64] = Box::leak(vec![f64::from(old)].into_boxed_slice());
    Registry::new(
        "flora",
        vec![Row::new("flora.plant_slices", "slices", Range::at_least(1.0), "test row").retired(retired)],
        Vec::new(),
        Vec::new(),
    )
}

#[derive(Clone, Copy, Debug)]
enum Change {
    /// Saved at the first count, loaded beside the world under defaults at the second.
    Load,
    /// The same with no world (`decode()`).
    LoadNoWorld,
    /// `replace_config` on the running layer.
    Live,
}

#[derive(Debug, Default)]
struct Census {
    /// The largest number of ticks a stand had been given beyond the ticks elapsed (0 when
    /// no time was given twice), and the largest it had been given short (0 when none skipped).
    over: u64,
    short: u64,
    /// Stands seen stepping after the change.
    stepped_after: usize,
}

struct Case {
    from: (u32, u32),
    to: (u32, u32),
    change: Change,
    /// World tick of the change (after that tick's step).
    at: u64,
    threads: usize,
    /// Continue on a clone of the changed layer.
    clone: bool,
}

/// Run `case` for three clocks past the change; check the total time given before the change
/// (the oracle itself), and return what it was after.
fn census(case: &Case) -> Census {
    let (mut flora, mut world) = planted(case.from.0, case.from.1);
    let dry0: BTreeMap<u64, f64> = flora.view().stands.iter().map(|s| (s.id, s.dry_s)).collect();
    assert_eq!(dry0.len(), (W * D / 2) as usize);
    let mut seen: BTreeMap<u64, f64> = dry0.clone();
    let mut last: BTreeMap<u64, u64> = BTreeMap::new();
    let mut out = Census::default();
    let end = case.at + 3 * EVERY;
    for t in 1..=end {
        world.step();
        assert_eq!(world.tick(), t);
        flora.step_clocked(&mut world, case.threads);
        for s in flora.view().stands.iter() {
            let Some(&d0) = dry0.get(&s.id) else { continue };
            let was = seen.insert(s.id, s.dry_s).unwrap();
            if s.dry_s == was {
                continue;
            }
            last.insert(s.id, t);
            let given = ((s.dry_s - d0) / DT).round();
            assert!(((s.dry_s - d0) / DT - given).abs() < 1e-6, "stand {}: {} s is not whole ticks", s.id, s.dry_s - d0);
            let given = given as i64;
            let err = given - t as i64;
            if t <= case.at {
                assert_eq!(err, 0, "the oracle before the change: stand {} at tick {t} was given {given} ticks", s.id);
            } else {
                out.over = out.over.max(err.max(0) as u64);
                out.short = out.short.max((-err).max(0) as u64);
            }
        }
        if t == case.at {
            let (slices, tile) = case.to;
            flora = match case.change {
                Change::Load | Change::LoadNoWorld => {
                    assert_eq!(case.from.1, tile, "a load moves only the slice count");
                    let defaults = FloraConfig { plant_slices: slices, ..FloraConfig::default() };
                    let w = matches!(case.change, Change::Load).then_some(&world);
                    let loaded = decode_over(&encode(&flora), w, &defaults, &retiring(case.from.0)).expect("loads");
                    assert_eq!(loaded.config().plant_slices, slices, "the retired count loads at the current one");
                    assert_eq!(loaded.config().step_every, EVERY as u32, "the rest is as saved");
                    loaded
                }
                Change::Live => {
                    let mut c = flora.config().clone();
                    (c.plant_slices, c.plant_slice_tile) = (slices, tile);
                    flora.replace_config(c).expect("a valid config");
                    flora
                }
            };
            if case.clone {
                flora = flora.clone();
            }
        }
    }
    let alive: Vec<u64> = flora.view().stands.iter().map(|s| s.id).filter(|id| dry0.contains_key(id)).collect();
    assert_eq!(alive.len(), dry0.len(), "every stand lives through the run (the oracle needs them)");
    for id in &alive {
        let l = last.get(id).copied().unwrap_or(0);
        assert!(l + EVERY > end, "stand {id} last stepped on tick {l}, more than a clock before the end {end}");
    }
    out.stepped_after = last.values().filter(|&&l| l > case.at).count();
    out
}

fn offsets() -> [u64; 6] {
    // First clock (slices still on their first, uniform count), a clock's start and its
    // second tick, inside it, and its last two ticks.
    [5, 2 * EVERY, 2 * EVERY + 1, 2 * EVERY + 17, 3 * EVERY - 2, 3 * EVERY - 1]
}

/// **20 -> 40 on a load, in bands and in 2 x 2 tiles, at several offsets in the clock: every
/// stand has been given exactly the ticks elapsed at each of its steps.** No time skipped,
/// none given twice.
#[test]
fn a_20_slice_save_loading_at_40_gives_every_stand_exactly_its_time() {
    for tile in [0, 2] {
        for at in offsets() {
            let c = census(&Case { from: (20, tile), to: (40, tile), change: Change::Load, at, threads: 1, clone: false });
            assert_eq!((c.short, c.over), (0, 0), "tile {tile}, loaded after tick {at}: ticks short / over");
            assert_eq!(c.stepped_after, (W * D / 2) as usize);
        }
    }
}

/// The same through a clone of the loaded layer stepping on 8 threads, and on 2 threads all
/// through.
#[test]
fn the_carried_clock_survives_a_clone_and_threads() {
    for (threads, clone) in [(8, true), (2, false)] {
        for tile in [0, 2] {
            let at = 2 * EVERY + 17;
            let c = census(&Case { from: (20, tile), to: (40, tile), change: Change::Load, at, threads, clone });
            assert_eq!((c.short, c.over), (0, 0), "tile {tile}, {threads} threads, clone {clone}");
        }
    }
}

/// **Coarser maps cannot be exact** (two old slices on different counts become one): the
/// package claims a merged slice takes the largest count, so no stand's time is skipped and a
/// fresher stand is given at most one clock again. Measured: printed for the report.
#[test]
fn a_coarser_or_reshaped_map_skips_no_time_and_gives_at_most_a_clock_again() {
    let cases = [
        ("40 -> 20 bands", (40, 0), (20, 0)),
        ("20 -> 7 bands", (20, 0), (7, 0)),
        ("20 slices, tile 2 -> 4", (20, 2), (20, 4)),
        ("20 tile 2 -> 40 bands", (20, 2), (40, 0)),
    ];
    for (name, from, to) in cases {
        let mut worst = 0;
        for at in offsets() {
            let c = census(&Case { from, to, change: Change::Live, at, threads: 1, clone: false });
            assert_eq!(c.short, 0, "{name}, changed after tick {at}: time skipped");
            assert!(c.over < EVERY, "{name}, changed after tick {at}: {} ticks given twice", c.over);
            worst = worst.max(c.over);
        }
        eprintln!("SAVE-DEFAULTS-INDEP {name}: worst time given twice {worst} ticks of a {EVERY}-tick clock");
    }
}

/// `decode()` with no world: the world's size is unknown, so the package leaves the clock to
/// reseed every slice from the stalest. No time may be skipped; what is given twice is
/// measured and printed.
#[test]
fn a_load_without_a_world_skips_no_time() {
    let mut worst = 0;
    for at in offsets() {
        let c = census(&Case { from: (20, 0), to: (40, 0), change: Change::LoadNoWorld, at, threads: 1, clone: false });
        assert_eq!(c.short, 0, "loaded without a world after tick {at}: time skipped");
        worst = worst.max(c.over);
    }
    eprintln!("SAVE-DEFAULTS-INDEP decode() without a world, 20 -> 40: worst time given twice {worst} ticks");
}

/// A plant save holding no retired value is the same bytes after a load (the load with the
/// world, under defaults whose slice count moved off a retired 20): nothing moved, nothing
/// rewritten. And one that did move reads back as the save its own load writes.
#[test]
fn a_plant_save_without_a_retired_value_is_unchanged_by_a_load() {
    let (mut flora, mut world) = planted(10, 0);
    for _ in 0..(EVERY + 3) {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    let defaults = FloraConfig { plant_slices: 40, ..FloraConfig::default() };
    let saved = encode(&flora);
    let loaded = decode_over(&saved, Some(&world), &defaults, &retiring(20)).expect("loads");
    assert_eq!(loaded.config(), flora.config());
    assert_eq!(encode(&loaded), saved, "the load wrote nothing new");

    let (mut flora, mut world) = planted(20, 0);
    for _ in 0..(EVERY + 3) {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    let once = decode_over(&encode(&flora), Some(&world), &defaults, &retiring(20)).expect("loads");
    assert_eq!(once.config().plant_slices, 40);
    let resaved = encode(&once);
    let twice = decode_over(&resaved, Some(&world), &defaults, &retiring(20)).expect("loads again");
    assert_eq!(encode(&twice), resaved, "a load of a load moves nothing more");
}
