//! **SAVE-LAW-2: nothing a world rebuilds or a clone resets carries a tick into the next.**
//!
//! The law (a world saved at any completed tick, loaded and stepped on is byte-equal, tick for
//! tick, to the world never saved) holds only if every field the loader builds fresh, and every
//! field `World::clone()` resets, is read only after it is written in the same tick. The oracle
//! here is the straight run's own saved bytes at every tick: a clone taken at a tick, and the
//! same world with ONE loader-built field reset at that tick, must save the same bytes at every
//! later tick. Nothing is taken from the code's output.
//!
//! The worlds: standing pools that fall asleep within a tick or two, walls splitting them,
//! pours and draws landing on sleepers, digs that merge pools, rain pulses; one narrow world
//! that the exchange runs on its calling thread, and one of 512 columns, which the pooled
//! driver takes at 2 and 8 threads.

use crate::{Command, Config, KeyedRng, Material, WaterSleep, World};

/// The run's length past the start.
const TICKS: u64 = 16;

/// A world of `width` x `depth` columns from `seed`: floors of soil or rock one to three cells
/// high, a rock wall now and then, water standing on most columns.
fn world(seed: u64, width: u32, depth: u32) -> World {
    let mut r = KeyedRng::keyed(0x5a7e_2a77, seed, 0, 0);
    let config = Config {
        width,
        depth,
        height: 8 + r.below(3) as u32,
        voxel_m: 0.25 + 0.75 * r.unit(),
        seed,
        rain_m_per_s: if r.below(3) == 0 { 2e-4 * r.unit() } else { 0.0 },
        evaporation_m_per_s: if r.below(3) == 0 { 1e-5 * r.unit() } else { 0.0 },
        slow_water_every: 1 + r.below(3) as u32,
        water_substeps: 1 + r.below(3) as u32,
        water_backend: crate::WaterBackend::Cpu,
        water_sleep: WaterSleep { rest_substeps: 1 + r.below(3) as u32, ..WaterSleep::default() },
        ..Config::default()
    };
    let mut w = World::empty(config.clone());
    for z in 0..depth {
        for x in 0..width {
            let ground = 1 + r.below(3) as u32;
            let material = if r.below(3) == 0 { Material::Rock } else { Material::Soil };
            for y in 1..=ground {
                w.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
            }
            if r.below(6) == 0 {
                for y in ground + 1..=ground + 2 {
                    w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
                }
            } else if r.below(4) != 0 {
                let v = config.voxel_volume() * (0.3 + 2.0 * r.unit());
                w.apply(Command::AddWater { x: i64::from(x), y: ground + 1, z, volume_m3: v });
            }
        }
    }
    w.set_water_every(1 + r.below(2) as u32);
    w
}

/// The air cell over column (x, z)'s top solid, or none.
fn over(w: &World, x: u32, z: u32) -> Option<u32> {
    let c = w.config();
    (1..c.height).rev().find(|&y| w.view().is_solid(i64::from(x), y, z)).map(|y| y + 1).filter(|&y| y < c.height)
}

/// The inputs after the step that reached `k`: a few per tick, more on a wider world.
fn inputs(w: &mut World, seed: u64, k: u64) {
    let c = w.config().clone();
    let mut r = KeyedRng::keyed(0x2a97, seed, k, 0);
    for _ in 0..1 + (c.width * c.depth) as usize / 128 {
        let (x, z) = (r.below(c.width as usize) as u32, r.below(c.depth as usize) as u32);
        let Some(y) = over(w, x, z) else { continue };
        match r.below(8) {
            0 | 1 => { w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: c.voxel_volume() * r.unit() }); }
            2 => { w.apply(Command::RemoveWater { x: i64::from(x), y, z, volume_m3: c.voxel_volume() * r.unit() }); }
            3 => { w.apply(Command::SetMaterial { x: i64::from(x), y: y - 1, z, material: Material::Air }); }
            4 => { w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Rock }); }
            5 => { w.apply(Command::RainPulse { volume_m3: c.voxel_volume() * r.unit() }); }
            _ => {}
        }
    }
}

/// What may be reset on a live world at a tick boundary: what `World::clone()` resets, and
/// each field the loader builds fresh, one at a time.
#[derive(Clone, Copy, Debug)]
enum Reset {
    Clone,
    Scratch,
    SeepSites,
    RaisedSeal,
    SkyMemo,
    ActiveSets,
}

fn reset(w: World, how: Reset) -> World {
    let mut w = w;
    match how {
        Reset::Clone => return w.clone(),
        Reset::Scratch => w.water_scratch = Default::default(),
        Reset::SeepSites => w.seep_sites = Default::default(),
        Reset::RaisedSeal => w.raised_seal = Default::default(),
        Reset::SkyMemo => w.sky_memo = w.sky_memo.clone(),
        // As the loader: the sets rebuilt from the arrays (which wakes every column), then the
        // water's sleep history put back.
        Reset::ActiveSets => {
            let sleep = std::mem::take(&mut w.water_sleep);
            w.wet = Default::default();
            w.void_runs = Default::default();
            w.solid = Default::default();
            w.rebuild_active_sets();
            w.water_sleep = sleep;
        }
    }
    w
}

/// The first tick at which a world reset `how` at some tick steps differently from the one
/// never reset, or none.
fn first_break(seed: u64, width: u32, depth: u32, threads: usize, how: Reset) -> Option<String> {
    let mut straight = world(seed, width, depth);
    let mut want = vec![straight.save()];
    for k in 1..=TICKS {
        straight.step_with(threads);
        inputs(&mut straight, seed, k);
        want.push(straight.save());
    }
    for s in 0..TICKS {
        let mut w = world(seed, width, depth);
        for k in 1..=s {
            w.step_with(threads);
            inputs(&mut w, seed, k);
        }
        let mut w = reset(w, how);
        for k in s + 1..=TICKS {
            w.step_with(threads);
            inputs(&mut w, seed, k);
            if w.save() != want[k as usize] {
                return Some(format!("seed {seed} {width}x{depth} at {threads} threads: {how:?} at +{s} differs at +{k}"));
            }
        }
    }
    None
}

fn check(width: u32, depth: u32, seeds: std::ops::Range<u64>, threads: usize, hows: &[Reset]) {
    let mut found = Vec::new();
    let mut slept = 0;
    for seed in seeds {
        let mut w = world(seed, width, depth);
        for k in 1..=TICKS {
            w.step_with(threads);
            inputs(&mut w, seed, k);
        }
        slept += u64::from(w.water_sleep_stats().sleeps > 0);
        for &how in hows {
            found.extend(first_break(seed, width, depth, threads, how));
        }
    }
    assert!(slept > 0, "fixture: some pool fell asleep");
    assert!(found.is_empty(), "{} breaks of the law:\n{}", found.len(), found.join("\n"));
}

const ALL: [Reset; 6] = [Reset::Clone, Reset::Scratch, Reset::SeepSites, Reset::RaisedSeal, Reset::SkyMemo, Reset::ActiveSets];

#[test]
fn save_law_a_clone_or_a_rebuilt_field_steps_as_never_reset_on_one_thread() {
    check(9, 4, 0..12, 1, &ALL);
}

#[test]
fn save_law_a_clone_or_a_rebuilt_field_steps_as_never_reset_at_2_and_8_threads() {
    for threads in [2, 8] {
        check(9, 4, 0..12, threads, &ALL);
    }
}

/// 512 columns: the pooled exchange (`water::pooled`) at 2 and 8 threads, the calling thread at 1.
#[test]
fn save_law_a_wide_world_cloned_or_its_scratch_dropped_steps_as_never_reset() {
    for threads in [1, 2, 8] {
        check(32, 16, 0..6, threads, &[Reset::Clone, Reset::Scratch]);
    }
}
