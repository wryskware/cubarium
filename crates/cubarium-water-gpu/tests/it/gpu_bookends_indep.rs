//! GPU-BOOKENDS, the independent test pass: the GPU water leg's rooms refresh, uploads,
//! encoding, submission and map requests run on a `water-submit` thread beside the biology's
//! reads of the frozen world, and the rooms are refreshed after the weather.
//!
//! What each guards:
//! - `a_failed_or_dead_device_side_still_gives_the_reader_its_one_frozen_turn` (CPU): through
//!   `BeforeWater::read_beside`, a device side that returns an error or panics: the reader still
//!   runs exactly once on the frozen world (in the panic case, after the side has died), the
//!   error or panic reaches the caller, and the live world is swapped back first (a panic raised
//!   before the swap would leave the biology's frozen copy in the world). Bounded: a deadlock
//!   fails the test instead of hanging it.
//! - `rooms_refreshed_beside_the_reader_after_the_weather_are_a_full_refresh` (CPU): the leg's
//!   order through the bridge (table, weather, then the room cache refreshed on the frozen world
//!   on the side thread) gives, every tick, exactly the rooms a full calculation gives on the
//!   same world, through a tick the shower starts, a plant withdrawal (the cache's partial
//!   path), a dig under the water (a new table) and the tick the shower stops.
//! - `bookends_keep_the_books_through_rain_and_digs_at_any_thread_count` (GPU; its fixture is
//!   checked on the CPU first): a stepped run with a reader every tick: one frozen turn a tick;
//!   the water conserved across each step; the readback is this tick's (a pour falls the tick
//!   it is poured, a withdrawal under standing water is refilled the tick it is made, so the
//!   rooms the device used saw it); 1 and 4 threads (4 pools the rooms) end in one world.
//!
//! Oracles: the save taken at the tick's start; the bridge's full room calculation
//! (`rooms_on`); conservation of a closed budget; the same run at another thread count; and
//! hand-worked consequences of a saturated soil island. No tuned number is pinned.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::time::Duration;

use cubarium_voxel::water::gpu as bridge;
use cubarium_voxel::weather::{Climate, DayClock, DayMode, RainMode, WeatherSpeed};
use cubarium_voxel::{Command, Config, DT, Material, MaterialProps, Materials, Pipes, Topology, World, water};
use cubarium_water_gpu::leg::GpuLeg;

/// Run `f` on its own thread and fail if it has not finished in `secs` (a deadlock in the code
/// under test fails the test with a message instead of hanging the run). A panic in `f` is
/// raised here.
fn bounded<T: Send + 'static>(what: &str, secs: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    let h = std::thread::Builder::new()
        .name(format!("bounded {what}"))
        .spawn(move || {
            let out = f();
            let _ = tx.send(());
            out
        })
        .expect("spawn the bounded test body");
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => match h.join() {
            Ok(out) => out,
            Err(panic) => std::panic::resume_unwind(panic),
        },
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("{what}: did not finish within {secs} s (a deadlock?)"),
    }
}

fn device() -> Option<GpuLeg> {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return None;
    }
    Some(GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device"))
}

// --- The frozen reader beside a failing device side -------------------------------------------

/// A world with one fill no whole number of units can hold (a third of a cell), prepared as the
/// leg prepares it: the fills snapped for the upload (the frozen copy keeps the third) and the
/// weather begun. Returns the world, its frozen state, the cell, the third's exact fill and the
/// weather as prepared (the live world's).
fn prepared() -> (World, bridge::BeforeWater, (i64, u32, u32), f64, cubarium_voxel::weather::Weather) {
    let mut w = World::empty(Config { width: 8, depth: 4, height: 8, ..Config::default() });
    let cell = (1i64, 2u32, 1u32);
    let third = w.config().voxel_volume() / 3.0;
    let got = w.apply(Command::AddWater { x: cell.0, y: cell.1, z: cell.2, volume_m3: third });
    assert!(got > 0.0, "fixture: the world took the water");
    let exact = w.view().free_at(cell.0, cell.1, cell.2);
    let mut before = bridge::BeforeWater::new(&w);
    bridge::fills_for_upload(&mut w, Some(&mut before));
    let _ = bridge::begin(&mut w);
    let live = w.view().free_at(cell.0, cell.1, cell.2);
    assert_ne!(live.to_bits(), exact.to_bits(), "fixture: the upload snapped the third (frozen and live differ)");
    let weather = w.weather().clone();
    (w, before, cell, exact, weather)
}

#[test]
fn a_failed_or_dead_device_side_still_gives_the_reader_its_one_frozen_turn() {
    // An error from the device side: passed through, the reader having had its turn.
    bounded("device side errs", 60, || {
        let (mut w, mut before, (x, y, z), exact, weather) = prepared();
        let live = w.view().free_at(x, y, z);
        let mut reads = 0;
        let mut seen = f64::NAN;
        let out: Result<(), String> = before.read_beside(
            &mut w,
            |r| {
                reads += 1;
                seen = r.view().free_at(x, y, z);
            },
            |_| Err("the submission was refused".to_string()),
        );
        assert_eq!(out, Err("the submission was refused".to_string()), "the device side's error was not passed back");
        assert_eq!(reads, 1, "the reader ran {reads} times");
        assert_eq!(seen.to_bits(), exact.to_bits(), "the reader did not see the frozen fill");
        assert_eq!(w.view().free_at(x, y, z).to_bits(), live.to_bits(), "the live fill was not swapped back");
        assert!(*w.weather() == weather, "the live weather was not swapped back");
    });

    // A panic on the device side, before the reader has looked: the reader waits until the side
    // has died (its sender dropped by the unwind), then still gets its whole turn on the frozen
    // world; the panic reaches the caller, and the world is live again.
    bounded("device side panics", 60, || {
        let (mut w, mut before, (x, y, z), exact, weather) = prepared();
        let live = w.view().free_at(x, y, z);
        let mut reads = 0;
        let mut seen = f64::NAN;
        let (tx, rx) = mpsc::channel::<()>();
        let caught = catch_unwind(AssertUnwindSafe(|| {
            before.read_beside(
                &mut w,
                |r| {
                    let side = rx.recv_timeout(Duration::from_secs(30));
                    assert_eq!(side, Err(mpsc::RecvTimeoutError::Disconnected), "the device side did not die first");
                    reads += 1;
                    seen = r.view().free_at(x, y, z);
                },
                move |_| -> () {
                    let _keep = tx;
                    panic!("the device side failed");
                },
            )
        }));
        let panic = caught.expect_err("the device side's panic was swallowed");
        let msg = panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned());
        assert_eq!(msg.as_deref(), Some("the device side failed"), "another panic reached the caller");
        assert_eq!(reads, 1, "the reader ran {reads} times");
        assert_eq!(seen.to_bits(), exact.to_bits(), "the reader did not see the frozen fill");
        assert_eq!(w.view().free_at(x, y, z).to_bits(), live.to_bits(), "a device-side panic left the frozen fill in the live world");
        assert!(*w.weather() == weather, "a device-side panic left the frozen weather in the live world");
    });
}

// --- The rooms, after the weather -----------------------------------------------------------

const W: u32 = 64;
const D: u32 = 16;
const H: u32 = 10;
/// The basin: bedrock walls at x and z = 0 and 7 (one 8 × 8 brick tile), soil one cell deep
/// under 3 m of water inside.
const WALL: u32 = 7;
/// Soil passes 2.5 pore capacities a tick (200/s × 0.05 s × 0.35 × 0.25 m reference = 0.875 m³
/// into a 0.35 m³ cell): the basin's soil saturates in its first tick, so its rooms bind (zero)
/// from then on, and a withdrawal of a tenth of a cell is refilled within one tick. The script
/// runs no slow phases (they are the CPU's, after the leg, and their drain would empty the soil
/// to its field capacity between ticks).
const FAST_SOIL: f64 = 200.0;
const WITHDRAWN: f64 = 0.1;
const POUR: (i64, u32, u32) = (40, H - 2, 8);
const DUG: (i64, u32, u32) = (3, 1, 3);
const TICKS: u32 = 11;

/// A closed world with a manual weather (no random events, no cloud stage, no clock), 2,000 m³
/// in the air, no evaporation or groundwater; bedrock floor, a soil layer at y = 1 everywhere
/// but under the basin's walls, and the basin full of water to y = 4.
fn basin() -> World {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.dry_season = false;
    c.dry_season_warm_c = 0.0;
    c.rh_max = 1e9;
    c.capacity_share = 0.003;
    c.cloud_stage = false;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
        m.g_aft = 0.0;
        m.g_cool = 0.0;
        m.g_front = 0.0;
        m.cool_c = 0.0;
    }
    let mut w = World::empty(Config {
        width: W,
        depth: D,
        height: H,
        voxel_m: 1.0,
        seed: 29,
        topology: Topology::Torus,
        film_retention_rock_m: 0.0,
        film_retention_soil_m: 0.0,
        film_hold_m: 0.0,
        rain_m_per_s: 2e-3,
        evaporation_m_per_s: 0.0,
        closed_water_budget: true,
        initial_atmosphere_m3: 2000.0,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        pipes: Pipes { enabled: true, ..Pipes::default() },
        materials: Materials { soil: MaterialProps { permeability_per_s: FAST_SOIL, ..MaterialProps::SOIL }, ..Materials::DEFAULT },
        day: DayClock { mode: DayMode::Off, length_min: 120.0, ..DayClock::default() },
        climate: c,
        ..Config::default()
    });
    let set = |w: &mut World, x: u32, y: u32, z: u32, material: Material| {
        w.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
    };
    for z in 0..D {
        for x in 0..W {
            set(&mut w, x, 0, z, Material::Bedrock);
            set(&mut w, x, 1, z, Material::Soil);
        }
    }
    for i in 0..=WALL {
        for y in 1..7 {
            for (x, z) in [(i, 0), (i, WALL), (0, i), (WALL, i)] {
                set(&mut w, x, y, z, Material::Bedrock);
            }
        }
    }
    for z in 1..WALL {
        for x in 1..WALL {
            for y in 2..5 {
                let got = w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: 1.0 });
                assert!((got - 1.0).abs() < 1e-12, "fixture refused water at {x},{y},{z}");
            }
        }
    }
    w
}

fn index(x: i64, y: u32, z: u32) -> usize {
    (y * W * D + z * W) as usize + x as usize
}

/// The scripted edits before tick `t`: the shower forced on at 2, two plant withdrawals from the
/// basin's saturated soil at 4, a pour high over the dry ground at 5, a dig of the basin's soil
/// under the water at 6, the shower ended at 8.
fn edits(w: &mut World, t: u32) {
    match t {
        2 => assert!(w.force_rain(RainMode::Shower), "fixture: the shower starts"),
        4 => {
            let mut gave = Vec::new();
            w.withdraw_pores(&[(index(2, 1, 2), WITHDRAWN), (index(5, 1, 5), WITHDRAWN)], &mut gave);
            assert!(gave.iter().all(|&g| (g - WITHDRAWN).abs() < 1e-12), "fixture: the plants drank {gave:?}");
        }
        5 => {
            let got = w.apply(Command::AddWater { x: POUR.0, y: POUR.1, z: POUR.2, volume_m3: 0.5 });
            assert!((got - 0.5).abs() < 1e-12, "fixture: the pour was refused");
        }
        6 => {
            w.apply(Command::SetMaterial { x: DUG.0, y: DUG.1, z: DUG.2, material: Material::Air });
        }
        8 => assert!(w.force_rain(RainMode::Clear), "fixture: the shower was still falling to end"),
        _ => {}
    }
}

/// The basin's soil rooms, units, as a full calculation from the world gives them (on a copy:
/// the table's construction touches the world's caches).
fn basin_rooms(w: &World) -> Vec<u32> {
    let mut copy = World::load(&w.save()).expect("the world reloads");
    let table = bridge::infiltration(&mut copy);
    let mut rooms = Vec::new();
    bridge::rooms_on(&copy, &table, &mut rooms, 1);
    let mut out = Vec::new();
    for z in 1..WALL {
        for x in 1..WALL {
            let col = (z * W + x) as usize;
            out.extend_from_slice(&rooms[table.offsets[col] as usize..table.offsets[col + 1] as usize]);
        }
    }
    out
}

#[test]
fn rooms_refreshed_beside_the_reader_after_the_weather_are_a_full_refresh() {
    bounded("rooms after the weather", 120, || {
        let mut w = basin();
        let mut cache = bridge::RoomCache::default();
        let mut table = bridge::Infiltration::default();
        let substeps = w.config().water_substeps.max(1);
        let sub_dt = DT / f64::from(substeps);
        let mut previous: Option<Vec<u32>> = None;
        let mut partial_change = false;
        let mut rebuilt = Vec::new();
        for t in 0..TICKS {
            edits(&mut w, t);
            water::begin(&mut w);
            // The leg's order: the table follows the terrain, the weather begins, then the rooms
            // are refreshed on the side thread while a reader holds the frozen world.
            if !table.is_for(&w) {
                table = bridge::infiltration(&mut w);
                rebuilt.push(t);
            }
            let mut before = bridge::BeforeWater::new(&w);
            let (_plan, pending) = bridge::begin(&mut w);
            let (cache_ref, table_ref) = (&mut cache, &table);
            let entries = before.read_beside(&mut w, |_| {}, move |fw| cache_ref.refresh(fw, table_ref, 4));
            let mut full = Vec::new();
            bridge::rooms_on(&w, &table, &mut full, 1);
            assert!(cache.values() == &full[..], "tick {t}: the cached rooms are not a full refresh of the same world");
            if previous.as_ref().is_some_and(|p| p != &full) && entries > 0 && entries < table.len() {
                partial_change = true;
            }
            previous = Some(full);
            // Nothing placed: the reservations go back; the CPU's substeps then move the basin's
            // water into its soil (the soil changes the cache must follow).
            bridge::finish(&mut w, pending, &table, bridge::Outcome::default());
            for _ in 0..substeps {
                water::infiltrate(&mut w, sub_dt, 1);
                water::fall(&mut w, 1);
            }
            w.advance_tick();
        }
        assert!(partial_change, "fixture: no tick changed the rooms through the cache's partial refresh");
        assert!(rebuilt.contains(&6), "fixture: the dig did not make a new infiltration table (rebuilt at {rebuilt:?})");
        assert!(w.weather().mode() == RainMode::Clear, "fixture: the shower ended");
    });
}

// --- A stepped run on the device --------------------------------------------------------------

fn total(w: &World) -> f64 {
    w.view().total_water_m3()
}

fn rain_in(w: &World) -> f64 {
    w.view().ledger.rain_in
}

/// What one tick of the script must show, CPU or GPU: rain only while the shower falls; the
/// pour has fallen out of its cell by the end of its own tick; the basin's soil, saturated
/// before the withdrawals, is saturated again at the end of the tick they are made (the water
/// standing over it refills a tenth of a cell in one tick, under a ninth of its flux) and stays
/// so through the dig.
fn check_tick(w: &World, t: u32, rained: f64, what: &str) {
    if (2..8).contains(&t) {
        assert!(rained > 0.0, "{what}, tick {t}: no rain while the shower falls");
    } else {
        assert!(rained == 0.0, "{what}, tick {t}: {rained} m³ of rain with the sky clear");
    }
    if t == 5 {
        let left = w.view().free_at(POUR.0, POUR.1, POUR.2);
        assert!(left < 0.25, "{what}: the pour still holds {left} of a cell where it was poured");
    }
    if (3..TICKS).contains(&t) {
        let rooms = basin_rooms(w);
        assert!(rooms.iter().all(|&r| r == 0), "{what}, tick {t}: the basin's soil has room {rooms:?}");
    }
}

#[test]
fn bookends_keep_the_books_through_rain_and_digs_at_any_thread_count() {
    // The fixture on the CPU: the script means what the device half asserts.
    bounded("the fixture on the CPU", 120, || {
        let mut w = basin();
        let substeps = w.config().water_substeps.max(1);
        let sub_dt = DT / f64::from(substeps);
        for t in 0..TICKS {
            edits(&mut w, t);
            water::begin(&mut w);
            let (rain0, total0) = (rain_in(&w), total(&w));
            let due = w.water_due();
            water::rain(&mut w);
            water::evaporate(&mut w);
            for _ in 0..substeps {
                water::infiltrate(&mut w, sub_dt, 1);
                water::fall(&mut w, 1);
                if due {
                    water::exchange(&mut w, 1);
                }
            }
            w.advance_tick();
            assert!((total(&w) - total0).abs() <= 1e-8, "cpu, tick {t}: the water changed");
            check_tick(&w, t, rain_in(&w) - rain0, "cpu");
        }
    });
    if device().is_none() {
        return;
    }
    let one = bounded("the device at 1 thread", 120, || run_on_device(1));
    let four = bounded("the device at 4 threads", 120, || run_on_device(4));
    // Threads change only the CPU's split of the rooms and the scatter, never a unit: each cell
    // within one unit (2^-30 of a cell), the stores to the conservation tolerance.
    let unit = 1.0 / f64::from(cubarium_water_gpu::ONE);
    for (i, (a, b)) in one.view().free.iter().zip(four.view().free.iter()).enumerate() {
        assert!((a - b).abs() <= unit, "cell {i}: {a} at 1 thread, {b} at 4");
    }
    for (what, a, b) in [
        ("pore water", one.pore_m3(), four.pore_m3()),
        ("sky", one.atmosphere_m3() + one.cloud_m3(), four.atmosphere_m3() + four.cloud_m3()),
        ("rain", rain_in(&one), rain_in(&four)),
    ] {
        assert!((a - b).abs() <= 1e-8, "{what}: {a} m³ at 1 thread, {b} m³ at 4");
    }
}

/// The script stepped by the GPU leg at `threads`, a reader every tick; returns the world.
/// Conservation is checked across each step (the edits between steps are the script's own):
/// the leg moves whole units and books every snap to the sky, so the only error left is the
/// f64 sums' (about 1e-12 m³ here), and 1e-8 m³ (about ten units) is far above that and far
/// below any lost cell.
fn run_on_device(threads: usize) -> World {
    let mut leg = device().expect("checked by the caller");
    let mut w = basin();
    for t in 0..TICKS {
        edits(&mut w, t);
        water::begin(&mut w);
        let start = w.save();
        let start_free: Vec<u64> = w.view().free.iter().map(|f| f.to_bits()).collect();
        let (start_ledger, start_sky) = (w.view().ledger.clone(), w.atmosphere_m3() + w.cloud_m3());
        let (rain0, total0) = (rain_in(&w), total(&w));
        let mut reads = 0;
        let mut read = |r: &World| {
            reads += 1;
            if t == 0 {
                // Before the first exchange the discharge field is unsized and the upload sizes
                // it to zeros (the same state, other bytes); the water and the books must match.
                assert!(r.view().free.iter().map(|f| f.to_bits()).eq(start_free.iter().copied()), "tick 0: the reader's fills");
                assert!(*r.view().ledger == start_ledger, "tick 0: the reader's books");
                assert_eq!(r.atmosphere_m3() + r.cloud_m3(), start_sky, "tick 0: the reader's sky");
            } else {
                assert!(r.save() == start, "{threads} threads, tick {t}: the reader's world is not the tick's start");
            }
        };
        let tick = leg.step_with(&mut w, threads, Some(&mut read)).expect("the GPU leg steps");
        assert_eq!(reads, 1, "{threads} threads, tick {t}: the reader ran {reads} times");
        assert!(tick.overlapped_read, "{threads} threads, tick {t}: the reader did not overlap the device");
        assert_eq!(tick.short, 0, "{threads} threads, tick {t}: units a take or commit could not find");
        w.advance_tick();
        let after = total(&w);
        assert!((after - total0).abs() <= 1e-8, "{threads} threads, tick {t}: {total0} m³ became {after} m³");
        check_tick(&w, t, rain_in(&w) - rain0, &format!("gpu, {threads} threads"));
    }
    w
}
