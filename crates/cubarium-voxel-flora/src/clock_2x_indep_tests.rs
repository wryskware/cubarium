//! CLOCK-2X-INDEP (independent test pass, 2026-12-13): **the 2x plant period's default moves,
//! and a saved world holding a retired 2x period takes the current one.**
//!
//! Requirements (CLOCK-2X brief): a save in the old format holding a retired 2x period loads
//! at today's default and no other setting moves; a value that was never a default is kept;
//! a save written by today's writer, and a flora table that names a retired value, keep it.
//! A 2x world saved partway through a traversal and loaded under another 2x period gives
//! every stand exactly the ticks it has lived, settles on the new period, and visits no stand
//! later than the old period plus the new one; a traversal begun before the save finishes on
//! its own period. At 1x and 3x the move changes nothing until the speed is 2x.
//!
//! Nothing here names the tuned default or the retired value: the real row's retired values
//! are found through `Registry::was_default`, and the clock cases use small explicit periods
//! under a one-row registry (`save_defaults_indep_tests`' pattern). The clock oracle is that
//! file's: a dry bloomcrown's curing clock `dry_s` adds each step's `dt` and nothing else, so
//! a stand planted before tick 1 has, at a visit on world tick `t`, been given `t` ticks.

use std::collections::BTreeMap;

use cubarium_voxel::registry::{KnobNumber, Range, Registry, Row};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};

use crate::snapshot::{decode, decode_over, encode, encode_before_explicit_settings};
use crate::{Command, Flora, FloraConfig, Species};

const PATH_2X: &str = "flora.step_every_2x";

/// The real plant row's retired 2x periods, read off the registry (1 to 10 000 ticks).
fn retired_2x_periods() -> Vec<u32> {
    (1..=10_000u32)
        .filter(|&v| crate::registry::registry().was_default(PATH_2X, KnobNumber::Integer(v.into())))
        .collect()
}

fn is_retired(path: &str, v: u32) -> bool {
    crate::registry::registry().was_default(path, KnobNumber::Integer(v.into()))
}

/// Today's defaults with the 1x and 3x periods moved off theirs, to values no row retires,
/// so a load that moved another setting would show.
fn other_knobs_set() -> FloraConfig {
    let d = FloraConfig::default();
    let c = FloraConfig { step_every: d.step_every + 3, step_every_3x: d.step_every_3x + 7, ..d };
    assert!(!is_retired("flora.step_every", c.step_every) && !is_retired("flora.step_every_3x", c.step_every_3x), "fixture");
    c
}

/// **R1, the real registry and the real load (`snapshot::decode`)**: a save from before the
/// writers marked explicit settings, holding any retired 2x period, loads at today's 2x
/// default with every other setting as saved; a 2x period that was never a default is kept.
/// Catches: the retirement missing from the 2x row or declared on another row; a load that
/// moves a value that was never a default, or moves a neighbouring period.
#[test]
fn an_old_save_at_a_retired_2x_period_loads_at_todays_and_any_other_period_is_kept() {
    let retired = retired_2x_periods();
    assert!(!retired.is_empty(), "the 2x row declares at least one retired default");
    let base = other_knobs_set();
    let now = FloraConfig::default().step_every_2x;
    for &old in retired.iter().filter(|&&v| v != now) {
        let saved = FloraConfig { step_every_2x: old, ..base.clone() };
        let back = decode(&encode_before_explicit_settings(&Flora::new(saved))).expect("the layer loads");
        assert_eq!(back.config(), &FloraConfig { step_every_2x: now, ..base.clone() }, "saved at the retired {old}");
    }
    let kept: Vec<u32> = [1, now + 1, now.saturating_sub(1)].into_iter().filter(|&v| v >= 1 && v != now && !retired.contains(&v)).collect();
    assert!(!kept.is_empty());
    for v in kept {
        let saved = FloraConfig { step_every_2x: v, ..base.clone() };
        let back = decode(&encode_before_explicit_settings(&Flora::new(saved.clone()))).expect("the layer loads");
        assert_eq!(back.config(), &saved, "saved at {v}, never a default");
    }
}

/// **R1/R4, a value set on purpose**: a flora table naming a retired 2x period builds a layer
/// at that period (a config never takes new defaults), and today's writer marks it, so its
/// save loads with it still. A save written before the marking (the case above) moves.
/// Catches: today's save losing the mark, or a load that ignores it.
#[test]
fn a_table_naming_a_retired_2x_period_keeps_it_through_a_save_in_todays_format() {
    let now = FloraConfig::default().step_every_2x;
    let retired: Vec<u32> = retired_2x_periods().into_iter().filter(|&v| v != now).collect();
    assert!(!retired.is_empty(), "the 2x row declares a retired default other than today's");
    for old in retired {
        let config: FloraConfig = toml::from_str(&format!("step_every_2x = {old}\n")).expect("a flora table");
        // (An empty table is not quite `FloraConfig::default()`: some film knobs' table
        // defaults differ. That is outside this change, so compare with the empty table.)
        let empty: FloraConfig = toml::from_str("").expect("an empty flora table");
        assert_eq!(config, FloraConfig { step_every_2x: old, ..empty }, "the table sets the 2x period");
        let flora = Flora::new(config.clone());
        let back = decode(&encode(&flora)).expect("the layer loads");
        assert_eq!(back.config(), &config, "today's save of a named {old}");
        assert_eq!(encode(&back), encode(&flora), "and it reads back as the same save");
    }
}

// ---- The plant clock across the move (small explicit periods, one-row registry) ----

/// The 1x period, with one slice a tick at every speed (`plant_slices` = the 1x period, so a
/// speed's slices are its own period).
const E1: u32 = 5;
const E3: u32 = 15;
const W: u32 = 16;
const D: u32 = 4;

fn plot() -> World {
    let config = VoxelConfig { width: W, height: 8, depth: D, voxel_m: 1.0, seed: 7, rain_m_per_s: 0.0, ..VoxelConfig::default() };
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

fn config(e2: u32, tile: u32) -> FloraConfig {
    let mut c = FloraConfig {
        step_every: E1,
        step_every_2x: e2,
        step_every_3x: E3,
        plant_slices: E1,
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

/// A dry bloomcrown on every column of every even row: every band and 2 x 2 tile holds stands.
fn planted(e2: u32, tile: u32) -> (Flora, World) {
    let world = plot();
    let mut flora = Flora::new(config(e2, tile));
    for x in 0..i64::from(W) {
        for z in (0..D).step_by(2) {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Bloomcrown, wood: 0.4 }));
        }
    }
    (flora, world)
}

/// A registry whose only row is the 2x period, retiring `old`.
fn retiring_2x(old: u32) -> Registry {
    Registry::new("flora", vec![Row::new(PATH_2X, "ticks", Range::at_least(1.0), "test row").retired(&[old])], Vec::new(), Vec::new())
}

/// Save in the old format and load beside the world under defaults whose 2x period is `to`,
/// with `from` retired; only the 2x period moves.
fn load_moved(flora: &Flora, world: &World, from: u32, to: u32) -> Flora {
    let saved = flora.config().clone();
    assert_eq!(saved.step_every_2x, from, "fixture");
    let defaults = FloraConfig { step_every_2x: to, ..FloraConfig::default() };
    let back = decode_over(&encode_before_explicit_settings(flora), Some(world), &defaults, &retiring_2x(from)).expect("the layer loads");
    assert_eq!(back.config(), &FloraConfig { step_every_2x: to, ..saved }, "only the 2x period moves");
    back
}

/// Each stand's visit ticks, every visit checked against the oracle: at a visit on world tick
/// `t` the stand has been given exactly `t` ticks.
struct Census {
    dry0: BTreeMap<u64, f64>,
    seen: BTreeMap<u64, f64>,
    visits: BTreeMap<u64, Vec<u64>>,
}

impl Census {
    fn new(flora: &Flora) -> Census {
        let dry0: BTreeMap<u64, f64> = flora.view().stands.iter().map(|s| (s.id, s.dry_s)).collect();
        assert_eq!(dry0.len(), (W * D / 2) as usize);
        Census { seen: dry0.clone(), dry0, visits: BTreeMap::new() }
    }

    /// Step the world and the layer on to world tick `end`, calling `after(t, ..)` after each
    /// tick's step (a speed change or a load goes there).
    fn run(&mut self, flora: &mut Flora, world: &mut World, end: u64, what: &str, mut after: impl FnMut(u64, &mut Flora, &World)) {
        for t in world.tick() + 1..=end {
            world.step();
            assert_eq!(world.tick(), t);
            flora.step_clocked(world, 1);
            for s in flora.view().stands.iter() {
                let d0 = self.dry0[&s.id];
                let was = self.seen.insert(s.id, s.dry_s).expect("no stand is born on a dry plot");
                if s.dry_s == was {
                    continue;
                }
                let ticks = (s.dry_s - d0) / DT;
                assert!((ticks - ticks.round()).abs() < 1e-6, "{what}: stand {} was given {} s, not whole ticks", s.id, s.dry_s - d0);
                assert_eq!(ticks.round() as u64, t, "{what}: stand {} visited on tick {t} has been given {} ticks", s.id, ticks.round());
                self.visits.entry(s.id).or_default().push(t);
            }
            after(t, flora, world);
        }
        assert_eq!(flora.view().stands.iter().filter(|s| self.dry0.contains_key(&s.id)).count(), self.dry0.len(), "{what}: every stand lives");
    }

    /// Every stand's visits in `(after, ..]`: at least `min` of them, each `period` from the last.
    fn spaced(&self, after: u64, period: u32, min: usize, what: &str) {
        assert_eq!(self.visits.len(), self.dry0.len(), "{what}: every stand was visited");
        for (id, ticks) in &self.visits {
            let late: Vec<u64> = ticks.iter().copied().filter(|&t| t > after).collect();
            assert!(late.len() >= min, "{what}: stand {id} visited on {ticks:?}");
            assert!(late.windows(2).all(|w| w[1] - w[0] == u64::from(period)), "{what}: stand {id} after tick {after} visited on {late:?}, not every {period}");
        }
    }
}

/// **R2: a 2x world saved partway through a traversal and loaded at another 2x period, both
/// ways (4 -> 8 and 8 -> 4), in bands and 2 x 2 tiles, at ticks inside the first 2x traversal
/// (while its hold is in force), on a traversal's first tick, its second, its last and its
/// middle.** Every visit gives the stand exactly the ticks it has lived; once the new period is
/// in force (by one old period after the load) every stand is visited once a new period; and
/// no stand waits longer than the old period plus the new one across the load.
/// Catches: time skipped or given twice by the reslice; a load that keeps the old period, or
/// reads another speed's; a stand stranded across the change.
#[test]
fn a_2x_world_loaded_at_another_2x_period_gives_every_stand_its_time_and_settles_on_it() {
    for (from, to) in [(4u32, 8u32), (8, 4)] {
        let f = u64::from(from);
        for tile in [0, 2] {
            for at in [3, 2 * f, 2 * f + 1, 3 * f - 1, 3 * f + f / 2] {
                let what = format!("{from} -> {to}, tile {tile}, saved after tick {at}");
                let (mut flora, mut world) = planted(from, tile);
                flora.apply_play_speed(2.0);
                let mut census = Census::new(&flora);
                let end = at + f + 4 * u64::from(to);
                census.run(&mut flora, &mut world, end, &what, |t, flora, world| {
                    if t == at {
                        *flora = load_moved(flora, world, from, to);
                        flora.apply_play_speed(2.0);
                    }
                });
                census.spaced(at + f, to, 3, &what);
                for (id, ticks) in &census.visits {
                    let before = ticks.iter().copied().filter(|&t| t <= at).max().unwrap_or(0);
                    let first = ticks.iter().copied().find(|&t| t > at).expect("visited after the load");
                    assert!(first - before <= f + u64::from(to), "{what}: stand {id} waited from {before} to {first}");
                }
            }
        }
    }
}

/// **R2, the traversal in progress**: the session goes from 1x to 2x on tick `x`, and the world
/// is saved and loaded at a longer 2x period before one old 2x period has passed. The 2x
/// traversal begun at the speed change finishes on its own period, so every stand is visited
/// in the old period's ticks after the change, and then settles on the new period.
/// Catches: a load's change installed at once over a traversal still in progress (a stand of
/// a slice not yet reached waits for its slot on the new map).
#[test]
fn a_2x_traversal_begun_before_the_save_finishes_on_its_own_period_after_the_load() {
    let (from, to) = (4u32, 8u32);
    let f = u64::from(from);
    let x = 3 * u64::from(E1);
    for tile in [0, 2] {
        for delta in 1..f {
            let what = format!("2x from tick {x}, saved {delta} ticks on, tile {tile}");
            let (mut flora, mut world) = planted(from, tile);
            flora.apply_play_speed(1.0);
            let mut census = Census::new(&flora);
            census.run(&mut flora, &mut world, x + f + 4 * u64::from(to), &what, |t, flora, world| {
                if t == x {
                    flora.apply_play_speed(2.0);
                }
                if t == x + delta {
                    *flora = load_moved(flora, world, from, to);
                    flora.apply_play_speed(2.0);
                }
            });
            for (id, ticks) in &census.visits {
                assert!(ticks.iter().any(|&t| t > x && t <= x + f), "{what}: stand {id} was not visited in ticks {}..={} (visits {ticks:?})", x + 1, x + f);
            }
            census.spaced(x + 2 * f, to, 3, &what);
        }
    }
}

/// **R3: the same load at 1x and at 3x leaves the plants on that speed's period**: every stand
/// is visited exactly once a 1x (or 3x) period from its first visit, straight through the load;
/// the moved 2x period shows only once the speed is 2x, and then it is the new one.
/// Catches: a load that installs the 2x period whatever the speed; a 2x tier that reads the
/// 1x period or keeps the saved one.
#[test]
fn at_1x_and_3x_a_load_that_moves_the_2x_period_changes_nothing_until_the_speed_is_2x() {
    let (from, to) = (4u32, 8u32);
    for (speed, period) in [(1.0, E1), (3.0, E3)] {
        for tile in [0, 2] {
            let p = u64::from(period);
            let what = format!("at {speed}x, tile {tile}");
            let (mut flora, mut world) = planted(from, tile);
            flora.apply_play_speed(speed);
            let mut census = Census::new(&flora);
            let at = 2 * p + 2;
            let switch = at + 2 * p;
            census.run(&mut flora, &mut world, switch, &what, |t, flora, world| {
                if t == at {
                    *flora = load_moved(flora, world, from, to);
                    flora.apply_play_speed(speed);
                }
            });
            census.spaced(0, period, 4, &what);
            flora.apply_play_speed(2.0);
            census.run(&mut flora, &mut world, switch + p + 4 * u64::from(to), &what, |_, _, _| {});
            census.spaced(switch + p, to, 3, &format!("{what}, then 2x"));
        }
    }
}
