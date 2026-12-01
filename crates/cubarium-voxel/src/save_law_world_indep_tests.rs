//! **SAVE-LAW-TESTS (independent pass), the world layer.** A world saved at ANY completed tick,
//! loaded, and stepped on with the same later inputs saves the same bytes, tick for tick, as the
//! same world never saved (the owner's law; at 1, 2 and 8 threads).
//!
//! The oracle is the law itself: a straight run records its saved bytes at every tick; a control
//! run that is never saved must end on the same bytes; then the straight run is loaded from its
//! save at EVERY tick and stepped to the end with the same inputs, compared at every tick; and one
//! line is saved and loaded at every tick of its life. No expectation is taken from the code.
//!
//! The worlds are small and generated from a seed (terrain columns of soil and rock, standing
//! water, sometimes groundwater, a spring, rain, a short day), with generated inputs that land on
//! the save ticks: water poured on still pools (woken on the save tick), water taken (a flood
//! draining), a wall dug between two pools (merging them) and filled again, a dig and its
//! reversal in one tick, rain pulses and a forced storm. The sleep knobs are set so that pools
//! fall asleep within a tick or two, and the cadences (`water_every`, `slow_water_every`) are
//! drawn so that saves land at every phase of them.

use crate::weather::{DayClock, DayMode, RainMode};
use crate::{Command, Config, KeyedRng, Material, Topology, WaterSleep, World};

/// The run's length past the start; every tick of it is a save tick.
const TICKS: u64 = 30;

/// The world for `seed`: its config drawn, its terrain and water laid.
/// `off`: features switched to neutral for the minimiser ([`Off`]); the draws are kept, so the
/// rest of the world is the same.
fn world(seed: u64, off: u32) -> World {
    let o = |b: u32| off & (1 << b) != 0;
    let mut r = KeyedRng::keyed(0x5a7e_1a77, seed, 0, 0);
    let width = 6 + r.below(9) as u32;
    let depth = 1 + r.below(5) as u32;
    let height = 7 + r.below(4) as u32;
    let day = if r.below(2) == 0 && !o(0) {
        DayClock { mode: DayMode::Cycle, length_min: 0.02 + 0.03 * r.unit(), ..DayClock::default() }
    } else {
        DayClock { mode: DayMode::Off, ..DayClock::default() }
    };
    let config = Config {
        width,
        depth,
        height,
        topology: if r.below(2) == 0 && !o(10) { Topology::Ring } else { Topology::default() },
        voxel_m: 0.25 + 0.75 * r.unit(),
        seed,
        rain_m_per_s: if r.below(3) == 0 && !o(1) { 2e-4 * r.unit() } else { 0.0 },
        evaporation_m_per_s: if r.below(3) == 0 && !o(2) { 1e-5 * r.unit() } else { 0.0 },
        closed_water_budget: r.below(2) == 0 && !o(3),
        initial_aquifer_head_m: if r.below(3) == 0 && !o(4) { 0.5 + r.unit() } else { 0.0 },
        slow_water_every: if o(5) { r.below(4); 1 } else { 1 + r.below(4) as u32 },
        water_substeps: if o(6) { r.below(3); 1 } else { 1 + r.below(3) as u32 },
        water_backend: crate::WaterBackend::Cpu,
        water_sleep: WaterSleep { rest_substeps: 1 + r.below(3) as u32, ..WaterSleep::default() },
        day,
        ..Config::default()
    };
    let mut w = World::empty(config.clone());
    // Seeds from 24 on are still pools: a level rock floor and water standing on it, tilted by
    // less than the sleep's still-head tolerance, so that sleeping columns keep a head difference
    // the awake pipes would act on (the shape of main's fault).
    let still = seed >= 24;
    for z in 0..depth {
        for x in 0..width {
            let drawn = 1 + r.below(3) as u32;
            let ground = if still { 1 } else { drawn };
            let material = if r.below(3) == 0 || still { Material::Rock } else { Material::Soil };
            for y in 1..=ground {
                w.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
            }
            // Walls: a rock column now and then splits the water into pools.
            if r.below(5) == 0 && !o(12) {
                for y in ground + 1..=ground + 2 {
                    w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
                }
            } else if still {
                let tilt = 0.3 * config.water_sleep.still_head_cells * f64::from(x + z);
                w.apply(Command::AddWater { x: i64::from(x), y: 2, z, volume_m3: config.voxel_volume() * 0.6 });
                w.apply(Command::AddWater { x: i64::from(x), y: 2, z, volume_m3: config.voxel_volume() * tilt });
            } else if r.below(3) != 0 {
                let v = config.voxel_volume() * (0.3 + 2.0 * r.unit());
                w.apply(Command::AddWater { x: i64::from(x), y: ground + 1, z, volume_m3: v });
            }
        }
    }
    if r.below(2) == 0 && !o(7) {
        let (x, z) = (r.below(width as usize) as u32, r.below(depth as usize) as u32);
        w.set_spring_cell(Some((x, 5, z)));
    }
    let every = 1 + r.below(3) as u32;
    w.set_water_every(if o(8) { 1 } else { every });
    if r.below(3) == 0 && !o(9) {
        w.set_wall_clock(Some(1_730_000_000.0 + 1e5 * r.unit()));
    }
    w
}

/// The air cell over column (x, z)'s top solid, or none.
fn over(w: &World, x: u32, z: u32) -> Option<u32> {
    let c = w.config();
    (1..c.height).rev().find(|&y| w.view().is_solid(i64::from(x), y, z)).map(|y| y + 1).filter(|&y| y < c.height)
}

/// The inputs after the step that reached `k`, before that tick's save.
fn inputs(w: &mut World, seed: u64, k: u64, off: u32) {
    let mut r = KeyedRng::keyed(0x1a97, seed, k, 0);
    let c = w.config().clone();
    let (x, z) = (r.below(c.width as usize) as u32, r.below(c.depth as usize) as u32);
    let kind = r.below(10);
    if off & (1 << 11) != 0 || off & (1 << (13 + kind.min(7))) != 0 {
        return;
    }
    match kind {
        // Water poured onto whatever stands there (a sleeping pool wakes on the save tick).
        0 | 1 => {
            if let Some(y) = over(w, x, z) {
                w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: c.voxel_volume() * r.unit() });
            }
        }
        // Water taken: a flood draining.
        2 => {
            if let Some(y) = over(w, x, z) {
                w.apply(Command::RemoveWater { x: i64::from(x), y, z, volume_m3: c.voxel_volume() * r.unit() });
            }
        }
        // A wall or ground cell dug (two pools merge), or a cell filled.
        3 => {
            if let Some(y) = over(w, x, z) {
                w.apply(Command::SetMaterial { x: i64::from(x), y: y - 1, z, material: Material::Air });
            }
        }
        4 => {
            if let Some(y) = over(w, x, z) {
                w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
        // A dig and its reversal in the same tick.
        5 => {
            if let Some(y) = over(w, x, z) {
                let i = c.index(i64::from(x), y - 1, z);
                let was = w.view().material[i];
                w.apply(Command::SetMaterial { x: i64::from(x), y: y - 1, z, material: Material::Air });
                w.apply(Command::SetMaterial { x: i64::from(x), y: y - 1, z, material: was });
            }
        }
        6 => {
            w.apply(Command::RainPulse { volume_m3: c.voxel_volume() * c.width as f64 * r.unit() });
        }
        7 if k % 7 == 3 => {
            w.force_rain(if r.below(2) == 0 { RainMode::Downpour } else { RainMode::Clear });
        }
        _ => {}
    }
}

/// What the straight run reached on its save ticks (fixture guards across the seeds).
#[derive(Debug, Default)]
struct Reached {
    fell_asleep: u64,
    woke: u64,
    asleep_at_save: u64,
    worlds: u64,
}

fn asleep(w: &World) -> usize {
    (0..w.config().water_grid().plane()).filter(|&c| w.water_column_asleep(c)).count()
}

/// The law for one world at `threads`: the first violation found, named, or none.
fn law(seed: u64, threads: usize, reached: &mut Reached, off: u32) -> Option<String> {
    let mut straight = world(seed, off);
    let mut want = vec![straight.save()];
    let mut stats = straight.water_sleep_stats();
    for k in 1..=TICKS {
        straight.step_with(threads);
        inputs(&mut straight, seed, k, off);
        want.push(straight.save());
        let now = straight.water_sleep_stats();
        reached.fell_asleep += u64::from(now.sleeps > stats.sleeps);
        reached.woke += u64::from(now.wakes > stats.wakes);
        reached.asleep_at_save += u64::from(asleep(&straight) > 0);
        stats = now;
    }
    reached.worlds += 1;
    let mut control = world(seed, off);
    for k in 1..=TICKS {
        control.step_with(threads);
        inputs(&mut control, seed, k, off);
    }
    if !same(&control.save(), &want[TICKS as usize]) {
        return Some(format!("seed {seed}: saving every tick moved the straight run"));
    }
    // A resume supplies the run's inputs again: the thread count (passed to every step) and the
    // water cadence, which is a run input and not saved state (every world decodes at 1).
    let every = straight.water_every();
    let resume = |w: World| -> World {
        let mut w = w;
        w.set_water_every(every);
        w
    };
    // Loaded from every tick's save and stepped to the end.
    for s in 0..TICKS {
        let mut resumed = resume(World::load(&want[s as usize]).unwrap_or_else(|e| panic!("seed {seed}: the save at +{s} loads: {e:#}")));
        if !same(&resumed.save(), &want[s as usize]) {
            return Some(format!("seed {seed}: the save at +{s} does not round-trip"));
        }
        for k in s + 1..=TICKS {
            resumed.step_with(threads);
            inputs(&mut resumed, seed, k, off);
            if !same(&resumed.save(), &want[k as usize]) {
                return Some(format!("seed {seed}: saved at +{s}, differs at +{k}: {}", first_field(&want[k as usize], &resumed.save())));
            }
        }
    }
    // One line saved and loaded at every tick of its life (and twice with no step at +0).
    let mut line = resume(World::load(&World::load(&want[0]).unwrap().save()).unwrap());
    for k in 1..=TICKS {
        line.step_with(threads);
        inputs(&mut line, seed, k, off);
        line = resume(World::load(&line.save()).unwrap());
        if !same(&line.save(), &want[k as usize]) {
            return Some(format!("seed {seed}: the line saved every tick differs at +{k}: {}", first_field(&want[k as usize], &line.save())));
        }
    }
    None
}

/// A saved value as one canonical string (only to name the first differing field).
#[derive(PartialEq)]
struct Canon(String);

impl<'de> serde::Deserialize<'de> for Canon {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Canon, D::Error> {
        use serde::de::{MapAccess, SeqAccess, Visitor};
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Canon;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("any value")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Canon, E> { Ok(Canon(v.to_string())) }
            fn visit_i64<E>(self, v: i64) -> Result<Canon, E> { Ok(Canon(v.to_string())) }
            fn visit_u64<E>(self, v: u64) -> Result<Canon, E> { Ok(Canon(v.to_string())) }
            fn visit_f32<E>(self, v: f32) -> Result<Canon, E> { Ok(Canon(format!("{:x}f", v.to_bits()))) }
            fn visit_f64<E>(self, v: f64) -> Result<Canon, E> { Ok(Canon(format!("{:x}d", v.to_bits()))) }
            fn visit_str<E>(self, v: &str) -> Result<Canon, E> { Ok(Canon(format!("{v:?}"))) }
            fn visit_bytes<E>(self, v: &[u8]) -> Result<Canon, E> { Ok(Canon(format!("{v:?}"))) }
            fn visit_none<E>(self) -> Result<Canon, E> { Ok(Canon("none".into())) }
            fn visit_unit<E>(self) -> Result<Canon, E> { Ok(Canon("unit".into())) }
            fn visit_some<D: serde::Deserializer<'de>>(self, d: D) -> Result<Canon, D::Error> { <Canon as serde::Deserialize>::deserialize(d) }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Canon, A::Error> {
                let mut s = String::from("[");
                while let Some(Canon(v)) = a.next_element()? {
                    s += &v;
                    s.push(',');
                }
                Ok(Canon(s + "]"))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Canon, A::Error> {
                let mut s = String::from("{");
                while let Some((Canon(k), Canon(v))) = a.next_entry()? {
                    s += &format!("{k}:{v},");
                }
                Ok(Canon(s + "}"))
            }
        }
        d.deserialize_any(V)
    }
}

/// The first named field of the world's state that differs (the save is named MessagePack).
fn first_field(want: &[u8], got: &[u8]) -> String {
    #[derive(serde::Deserialize)]
    struct Env {
        world: std::collections::BTreeMap<String, Canon>,
    }
    let read = |b: &[u8]| rmp_serde::from_slice::<Env>(b).ok().map(|e| e.world);
    match (read(want), read(got)) {
        (Some(a), Some(b)) => a
            .iter()
            .find(|(k, v)| b.get(*k) != Some(v))
            .map_or("no named field differs".into(), |(k, _)| format!("world.{k}")),
        _ => "undecodable".into(),
    }
}

/// Whether two saves are the same world. **Diagnostic** `CUBARIUM_SAVE_LAW_PROJECT=1` (for the
/// mutation checks): compare only main's state fields, without the histories this change added,
/// so a dropped history counts only where it moves the water itself.
fn same(a: &[u8], b: &[u8]) -> bool {
    if a == b {
        return true;
    }
    if std::env::var_os("CUBARIUM_SAVE_LAW_PROJECT").is_none() {
        return false;
    }
    #[derive(serde::Deserialize)]
    struct Env {
        world: std::collections::BTreeMap<String, Canon>,
    }
    let read = |b: &[u8]| {
        let mut m = rmp_serde::from_slice::<Env>(b).expect("a world save decodes").world;
        for k in ["sleep", "terrain_log", "water_every", "wall_clock_s"] {
            m.remove(k);
        }
        m
    };
    read(a) == read(b)
}

fn all(threads: usize) {
    let mut reached = Reached::default();
    let mut found = Vec::new();
    for seed in 0..48 {
        if let Some(v) = law(seed, threads, &mut reached, 0) {
            found.push(v);
        }
    }
    eprintln!("{threads} threads: the save ticks reached {reached:?}");
    assert!(reached.fell_asleep > 0 && reached.woke > 0 && reached.asleep_at_save > 0, "fixture: pools fell asleep, woke and slept on save ticks ({reached:?})");
    assert!(found.is_empty(), "{} of 48 generated worlds broke the save law at {threads} threads:\n{}", found.len(), found.join("\n"));
}

#[test]
fn save_law_generated_worlds_saved_at_every_tick_at_1_thread() {
    all(1);
}

#[test]
fn save_law_generated_worlds_saved_at_every_tick_at_2_threads() {
    all(2);
}

#[test]
fn save_law_generated_worlds_saved_at_every_tick_at_8_threads() {
    all(8);
}

/// **Diagnostic** (not a law test): for each failing seed, switch off features one at a time,
/// keeping each switch that leaves the world failing; prints the smallest failing case.
#[test]
#[ignore = "diagnostic: run by hand to shrink a failing seed"]
fn minimise_failing_seeds() {
    let names = ["day", "rain", "evaporation", "closed budget", "aquifer", "slow every", "substeps", "spring", "water every", "wall clock", "ring", "all inputs", "walls", "pour", "pour", "take", "dig", "fill", "dig+undo", "rain pulse", "storm"];
    for seed in 0..24 {
        let mut r = Reached::default();
        if law(seed, 1, &mut r, 0).is_none() {
            continue;
        }
        let mut off = 0u32;
        for b in 0..21 {
            if law(seed, 1, &mut Reached::default(), off | (1 << b)).is_some() {
                off |= 1 << b;
            }
        }
        let on: Vec<&str> = (0..21).filter(|b| off & (1 << b) == 0).map(|b| names[b as usize]).collect();
        let w = world(seed, off);
        let c = w.config();
        eprintln!(
            "MIN seed {seed}: needs {on:?}; {}x{}x{} voxel {:.3} substeps {} slow {} every {} rest {}: {}",
            c.width, c.height, c.depth, c.voxel_m, c.water_substeps, c.slow_water_every, w.water_every(), c.water_sleep.rest_substeps,
            law(seed, 1, &mut Reached::default(), off).unwrap()
        );
    }
}

/// **The smallest failing case found** (seed 7 with every feature off: a 13 x 7 x 3 world of
/// soil and rock columns and standing water, no inputs, sleep knobs as drawn): saved after one
/// tick and loaded, its next tick is not the never-saved world's. Same at 1, 2 and 8 threads, and
/// on the implementation's base 21141e52c (where a clone of the world fails the same way).
#[test]
fn save_law_a_plain_pool_saved_after_its_first_tick_steps_as_never_saved() {
    let all = (1u32 << 21) - 1;
    for threads in [1, 2, 8] {
        let mut straight = world(7, all);
        straight.step_with(threads);
        let saved = straight.save();
        let mut resumed = World::load(&saved).unwrap();
        assert!(resumed.save() == saved, "the checkpoint round-trips");
        for k in 2..=6 {
            straight.step_with(threads);
            resumed.step_with(threads);
            assert!(resumed.save() == straight.save(), "{threads} threads: saved at +1, differs at +{k}: {}", first_field(&straight.save(), &resumed.save()));
        }
    }
}

/// Diagnostic: is the exchange scratch the whole difference between an original and its load?
#[test]
#[ignore = "diagnostic"]
fn probe_scratch_explains() {
    for (seed, s, end) in [(7u64, 4u64, 12u64), (14, 16, 24), (17, 1, 10)] {
        let run = |drop_at: Option<u64>| {
            let mut w = world(seed, 0);
            let mut out = vec![w.save()];
            for k in 1..=end {
                w.step_with(1);
                inputs(&mut w, seed, k, 0);
                if drop_at == Some(k) {
                    w.water_scratch = Default::default();
                }
                out.push(w.save());
            }
            out
        };
        let a = run(None);
        let b = run(Some(s));
        let mut c = World::load(&a[s as usize]).unwrap();
        let mut cv = vec![];
        for k in s + 1..=end {
            c.step_with(1);
            inputs(&mut c, seed, k, 0);
            cv.push(c.save());
        }
        let load_vs_dropped = (s + 1..=end).find(|&k| cv[(k - s - 1) as usize] != b[k as usize]);
        let dropped_vs_original = (s + 1..=end).find(|&k| a[k as usize] != b[k as usize]);
        eprintln!("SCRATCH seed {seed} saved +{s}: load vs scratch-dropped original first differ {load_vs_dropped:?}; scratch-dropped vs original first differ {dropped_vs_original:?}");
    }
}

/// **Cross-version probe** (run by hand in the base and branch trees, compared outside): the
/// repo's oldest world fixture (`testdata/world-schema29.voxel`, the positional schema-29 writer)
/// loaded and stepped 30 ticks at `CUBARIUM_SAVE_LAW_THREADS`; its saves at +1, +10 and +30 are
/// written to `CUBARIUM_SAVE_LAW_OUT/<tree>-<threads>/fixture29-<k>/world.msgpack`.
#[test]
#[ignore = "cross-version probe, run by hand"]
fn cross_version_fixture_probe() {
    let out = std::path::PathBuf::from(std::env::var("CUBARIUM_SAVE_LAW_OUT").expect("CUBARIUM_SAVE_LAW_OUT"));
    let tree = std::env::var("CUBARIUM_SAVE_LAW_TREE").expect("CUBARIUM_SAVE_LAW_TREE");
    let threads: usize = std::env::var("CUBARIUM_SAVE_LAW_THREADS").map_or(1, |t| t.parse().unwrap());
    let bytes = crate::savefile::decompress(include_bytes!("testdata/world-schema29.voxel")).unwrap().into_owned();
    let mut w = World::load(&bytes).expect("the schema-29 fixture loads");
    for k in 1..=30 {
        w.step_with(threads);
        if [1, 10, 30].contains(&k) {
            let dir = out.join(format!("{tree}-{threads}")).join(format!("fixture29-{k}"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("world.msgpack"), w.save()).unwrap();
        }
    }
}
