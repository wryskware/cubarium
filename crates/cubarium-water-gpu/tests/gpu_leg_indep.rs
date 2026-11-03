//! GPU-WATER-D, the independent test pass: the GPU leg against laws and hand-worked fixtures.
//!
//! The GPU halves need a GPU with SHADER_INT64 and run only with `CUBARIUM_WATER_GPU_TESTS=1`
//! (labd's 5090 lane); without it they skip. Every test first runs its fixture on the CPU and
//! checks the fixture means what the test needs (that half always runs, no device needed), so
//! a skipped GPU half still says the fixture is sound.
//!
//! What each guards:
//! - `a_closed_torus_keeps_every_unit_across_workgroups_and_seams`: water lost or doubled at a
//!   64-column workgroup edge, a partial last workgroup, or the torus's x and z seams; a fill
//!   past a cell or water in a solid; and that it still spreads to the level.
//! - `cpu_writes_between_ticks_arrive_exactly_once`: a CPU delta (add, a capped drink, two adds
//!   to one cell, a displacing solid edit, writes in two bricks) dropped or applied twice.
//! - `infiltration_a_tick_holds_at_every_substep_count`: the GPU running the wrong number of
//!   substeps, or each substep's flux for the wrong substep length.
//! - `a_confined_passage_levels_both_sides`: the local rule's confined head pass (water under
//!   a ceiling pushed up the far side), against the communicating-vessels level.
//! - `closed_budget_rain_on_a_brim_full_world_refunds_once`: the rain's reservation refunded
//!   twice or not at all when the ground refuses it (the sky pays exactly what fell).
//! - `a_gpu_run_saves_as_plain_cpu_state`: a GPU run's save loads as the same water, names the
//!   backend only when it is gpu, and steps on the CPU from there.
//! - `the_kill_switch_opens_no_device`: `CUBARIUM_WATER_GPU=off` (run with that variable).

use cubarium_voxel::weather::{Climate, DayClock, DayMode, WeatherSpeed};
use cubarium_voxel::{Command, Config, DT, Material, Pipes, Topology, WaterBackend, World, water};
use cubarium_water_gpu::ONE;
use cubarium_water_gpu::leg::GpuLeg;

fn device() -> Option<GpuLeg> {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return None;
    }
    Some(GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device"))
}

/// The CPU's tick of water in the sim's chained order.
fn cpu_tick(w: &mut World) {
    water::begin(w);
    let due = w.water_due();
    water::rain(w);
    water::evaporate(w);
    let substeps = w.config().water_substeps.max(1);
    let sub_dt = DT / f64::from(substeps);
    for _ in 0..substeps {
        water::infiltrate(w, sub_dt, 1);
        water::fall(w, 1);
        if due {
            water::exchange(w, 1);
        }
    }
    if due {
        water::slow_phases(w, 1);
    }
    w.advance_tick();
}

/// The GPU's tick in the same place; returns the device's cells right after the readback,
/// having checked they are whole (no cell past full, nothing in a solid) and are the mirror.
fn gpu_tick(leg: &mut GpuLeg, w: &mut World) -> Vec<u32> {
    water::begin(w);
    let due = w.water_due();
    let t = leg.step(w).expect("the GPU leg steps");
    assert_eq!(t.short, 0, "tick {}: units a take or commit could not find", w.tick());
    let dev = leg.water().expect("a device state").read_free(leg.gpu()).expect("read back");
    let v = w.view();
    assert_eq!(dev.len(), v.free.len());
    for (i, (&d, &f)) in dev.iter().zip(v.free.iter()).enumerate() {
        assert!(d <= ONE, "tick {}: cell {i} holds {d} units, past a full cell", w.tick());
        if v.material[i].is_solid() {
            assert_eq!(d, 0, "tick {}: cell {i} is solid and holds {d} units", w.tick());
        }
        assert_eq!(d, units(f), "tick {}: cell {i}: device {d}, mirror {f}", w.tick());
    }
    if due {
        water::slow_phases(w, 1);
    }
    w.advance_tick();
    dev
}

/// A fill as units, as the bridge sends it (nearest unit, clamped to a cell).
fn units(f: f64) -> u32 {
    (f.clamp(0.0, 1.0) * f64::from(ONE)).round() as u32
}

/// Every cell's water in units: what the device must hold after the next tick in a closed
/// world (the bridge snaps each written cell to its nearest unit before sending it).
fn world_units(w: &World) -> u64 {
    w.view().free.iter().map(|&f| u64::from(units(f))).sum()
}

fn books(w: &World, what: &str) {
    let v = w.view();
    let r = v.total_residual();
    assert!(r.abs() <= 1e-9 * v.total_water_m3().max(1.0), "{what}: residual {r} m³ of {} m³", v.total_water_m3());
}

/// A closed fixture: 1 m cells, no weather, no groundwater, no film, the pipes on.
fn still(width: u32, height: u32, depth: u32) -> Config {
    Config {
        width,
        depth,
        height,
        voxel_m: 1.0,
        seed: 13,
        topology: if depth == 1 { Topology::Ring } else { Topology::Torus },
        film_retention_rock_m: 0.0,
        film_retention_soil_m: 0.0,
        film_hold_m: 0.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        pipes: Pipes { enabled: true, ..Pipes::default() },
        ..Config::default()
    }
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x, y, z, material });
}

fn add(w: &mut World, x: i64, y: u32, z: u32, m3: f64) {
    let got = w.apply(Command::AddWater { x, y, z, volume_m3: m3 });
    assert!((got - m3).abs() < 1e-12, "fixture refused water at {x},{y},{z}");
}

fn column(w: &World, x: i64, z: u32) -> f64 {
    (0..w.config().height).map(|y| w.view().free_at(x, y, z)).sum()
}

// ------------------------------------------------------------------ workgroups and seams

/// 20 × 8 = 160 columns: two whole 64-column workgroups and a partial third. A bedrock floor,
/// two rock pillars (to y = 4, open above), a rock roof at y = 3 over x 8..=10, z 0..=2, and 24
/// cells of water (plus 0.37, not a dyadic fraction) piled on the corner where both seams
/// meet (x 19 | 0 | 1, z 7 | 0).
fn torus() -> (World, f64, Vec<(i64, u32)>) {
    let (wd, h, d) = (20u32, 6u32, 8u32);
    let mut w = World::empty(still(wd, h, d));
    let mut pillars = Vec::new();
    for z in 0..d {
        for x in 0..i64::from(wd) {
            set(&mut w, x, 0, z, Material::Bedrock);
            if ((x == 5 || x == 6) && z == 3) || (x == 13 && z == 5) {
                for y in 1..=4 {
                    set(&mut w, x, y, z, Material::Rock);
                }
                pillars.push((x, z));
            }
            if (8..=10).contains(&x) && z <= 2 {
                set(&mut w, x, 3, z, Material::Rock);
            }
        }
    }
    for x in [19i64, 0, 1] {
        for z in [7u32, 0] {
            for y in 1..=4 {
                add(&mut w, x, y, z, 1.0);
            }
        }
    }
    add(&mut w, 0, 5, 0, 0.37);
    (w, 24.37, pillars)
}

#[test]
fn a_closed_torus_keeps_every_unit_across_workgroups_and_seams() {
    const TICKS: u32 = 1500;
    let (mut cpu, total, pillars) = torus();
    let open = 160 - pillars.len();
    let level = total / open as f64;
    // The fixture: on the CPU it levels in the run, to the hand-worked depth over the floor.
    let mut gpu = cpu.clone();
    for _ in 0..TICKS {
        cpu_tick(&mut cpu);
    }
    for z in 0..8 {
        for x in 0..20 {
            let want = if pillars.contains(&(x, z)) { 0.0 } else { level };
            let got = column(&cpu, x, z);
            assert!((got - want).abs() <= 0.02, "fixture: CPU column {x},{z} holds {got}, level {want}");
        }
    }

    let Some(mut leg) = device() else { return };
    let start = world_units(&gpu);
    for t in 0..TICKS {
        let dev = gpu_tick(&mut leg, &mut gpu);
        let sum: u64 = dev.iter().map(|&u| u64::from(u)).sum();
        assert_eq!(sum, start, "tick {t}: the device holds {sum} units, the world began with {start}");
    }
    for z in 0..8 {
        for x in 0..20 {
            let want = if pillars.contains(&(x, z)) { 0.0 } else { level };
            let got = column(&gpu, x, z);
            assert!((got - want).abs() <= 0.02, "GPU column {x},{z} holds {got}, level {want}");
        }
    }
    books(&gpu, "torus");
}

// ------------------------------------------------------------------ the CPU's deltas

/// A walled 24-long channel (three bricks of 8 along x), 8 tall, a floor at y = 0, 4 deep
/// on a torus in z; a low pond along it.
fn channel() -> World {
    let mut w = World::empty(still(24, 8, 4));
    for z in 0..4 {
        for x in 0..24i64 {
            set(&mut w, x, 0, z, Material::Bedrock);
            if x == 0 || x == 23 {
                for y in 1..8 {
                    set(&mut w, x, y, z, Material::Bedrock);
                }
            }
        }
    }
    for z in 0..4 {
        for x in 1..23i64 {
            add(&mut w, x, 1, z, 0.5);
        }
    }
    for y in 1..6 {
        add(&mut w, 3, y, 1, 1.0 - if y == 1 { 0.5 } else { 0.0 });
    }
    w
}

/// The CPU's writes on tick `t` (none on most ticks).
fn writes(w: &mut World, t: u32) {
    let cell = w.config().voxel_volume();
    match t {
        // Two adds to one cell, in the air above the pond.
        3 => {
            w.apply(Command::AddWater { x: 10, y: 5, z: 2, volume_m3: 0.3 * cell });
            w.apply(Command::AddWater { x: 10, y: 5, z: 2, volume_m3: 0.3 * cell });
        }
        // A drink from the pond, and one asking more than its cell holds (capped).
        6 => {
            let took = w.apply(Command::RemoveWater { x: 15, y: 1, z: 0, volume_m3: 0.2 * cell });
            assert!(took < 0.0, "fixture: the drink found water");
            w.apply(Command::RemoveWater { x: 4, y: 1, z: 3, volume_m3: 5.0 * cell });
        }
        // A solid edit on a wet cell: its water displaced, not lost.
        9 => {
            assert!(w.view().free_at(12, 1, 1) > 0.0, "fixture: the cell is wet");
            set(w, 12, 1, 1, Material::Bedrock);
        }
        // Writes in two far bricks at once, not dyadic.
        12 => {
            w.apply(Command::AddWater { x: 2, y: 6, z: 0, volume_m3: 0.123_456_789 * cell });
            w.apply(Command::AddWater { x: 20, y: 2, z: 3, volume_m3: 0.987_654_321 * cell });
        }
        // The solid dug out again, and a drink beside it.
        15 => {
            set(w, 12, 1, 1, Material::Air);
            w.apply(Command::RemoveWater { x: 13, y: 1, z: 1, volume_m3: 0.05 * cell });
        }
        _ => {}
    }
}

#[test]
fn cpu_writes_between_ticks_arrive_exactly_once() {
    // The fixture: every write tick changes the world's water.
    let mut probe = channel();
    for t in 0..40 {
        let before = world_units(&probe);
        writes(&mut probe, t);
        if [3, 6, 12, 15].contains(&t) {
            assert_ne!(world_units(&probe), before, "fixture: tick {t}'s writes change the water");
        }
        cpu_tick(&mut probe);
    }
    books(&probe, "CPU channel");

    let Some(mut leg) = device() else { return };
    let mut w = channel();
    for t in 0..40 {
        writes(&mut w, t);
        // What the device must hold after this tick: the world as written, in units.
        let want = world_units(&w);
        let dev = gpu_tick(&mut leg, &mut w);
        let sum: u64 = dev.iter().map(|&u| u64::from(u)).sum();
        assert_eq!(sum, want, "tick {t}: the device holds {sum} units, the world after its writes {want}");
        books(&w, &format!("tick {t}"));
    }
}

// ------------------------------------------------------------------ the substep count

/// One column of soil (y 0..=5) on a 1 × 1 ring with a cell of water on it.
fn soaked(substeps: u32) -> World {
    let mut w = World::empty(Config { water_substeps: substeps, ..still(1, 12, 1) });
    for y in 0..=5 {
        set(&mut w, 0, y, 0, Material::Soil);
    }
    let cell = w.config().voxel_volume();
    add(&mut w, 0, 6, 0, cell);
    w
}

/// What one tick takes into the soil, by the rule's own formula: `K · DT · pore · A · 0.25`
/// (`water::pore_flux_m3` summed over the substeps, so the same at every count), in cells.
fn flux_a_tick(w: &World) -> f64 {
    let c = w.config();
    let m = &c.materials;
    m.permeability_per_s(Material::Soil)
        * DT
        * m.pore_capacity(Material::Soil)
        * c.cell_area()
        * cubarium_voxel::material::REFERENCE_VOXEL_M
        / c.voxel_volume()
}

#[test]
fn infiltration_a_tick_holds_at_every_substep_count() {
    let mut leg = device();
    for substeps in [1u32, 3, 8] {
        let mut cpu = soaked(substeps);
        let want = flux_a_tick(&cpu);
        let mut gpu = cpu.clone();
        cpu_tick(&mut cpu);
        let took = 1.0 - column(&cpu, 0, 0);
        // The fixture: the flux, not the water or the soil's room, sets what went in.
        assert!(want > 1e-6 && want < 0.5, "fixture: {want} cells a tick");
        assert!((took - want).abs() <= 1e-9 * want, "fixture: the CPU took {took}, the rule says {want} ({substeps} substeps)");
        let Some(leg) = leg.as_mut() else { continue };
        leg.reset();
        gpu_tick(leg, &mut gpu);
        let got = 1.0 - column(&gpu, 0, 0);
        // Each substep's flux is floored to a unit on the GPU.
        let tol = f64::from(substeps + 1) / f64::from(ONE);
        assert!((got - want).abs() <= tol, "{substeps} substeps: the GPU took {got} cells, the rule {want}");
        books(&gpu, "soaked");
    }
}

// ------------------------------------------------------------------ the confined pass

/// A U-tube: a 9-long walled channel, a divider at x = 4 from y = 2 up (open at y = 1 under
/// it), 9 cells of water poured on the left. The bottom row holds 7 cells (x 1..=7); the 2.0
/// left over spreads over the 6 open columns above it, 1/3 each, the right side's third
/// pushed up through the full passage: every column 1 + 1/3, the passage 1.
fn utube() -> World {
    let mut w = World::empty(still(9, 8, 1));
    for x in 0..9i64 {
        set(&mut w, x, 0, 0, Material::Bedrock);
        if x == 0 || x == 8 {
            for y in 1..8 {
                set(&mut w, x, y, 0, Material::Bedrock);
            }
        }
    }
    for y in 2..8 {
        set(&mut w, 4, y, 0, Material::Bedrock);
    }
    for x in 1..=3 {
        for y in 1..=3 {
            add(&mut w, x, y, 0, 1.0);
        }
    }
    w
}

#[test]
fn a_confined_passage_levels_both_sides() {
    const TICKS: u32 = 800;
    let want = |x: i64| if x == 4 { 1.0 } else { 1.0 + 1.0 / 3.0 };
    let mut cpu = utube();
    let mut gpu = cpu.clone();
    for _ in 0..TICKS {
        cpu_tick(&mut cpu);
    }
    for x in 1..=7 {
        let got = column(&cpu, x, 0);
        assert!((got - want(x)).abs() <= 0.02, "fixture: CPU column {x} holds {got}, want {}", want(x));
    }
    let Some(mut leg) = device() else { return };
    let start = world_units(&gpu);
    for t in 0..TICKS {
        let dev = gpu_tick(&mut leg, &mut gpu);
        assert_eq!(dev.iter().map(|&u| u64::from(u)).sum::<u64>(), start, "tick {t}: units changed");
    }
    for x in 1..=7 {
        let got = column(&gpu, x, 0);
        assert!((got - want(x)).abs() <= 0.02, "GPU column {x} holds {got}, want {}", want(x));
    }
}

// ------------------------------------------------------------------ the closed budget's refund

/// A closed 8 × 6 × 4 world on a bedrock floor, every open cell brim full but the top row,
/// which has 0.002 m³ of room in all; the sky's water condensing to cloud and drizzling out
/// of it (the weather's random events off, no evaporation, no clock). Asked far more than the
/// room, the ground takes the room and refuses the rest.
fn brim() -> World {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.dry_season = false;
    c.dry_season_warm_c = 0.0;
    c.rh_max = 1e9;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
        m.g_aft = 0.0;
        m.g_cool = 0.0;
        m.g_front = 0.0;
        m.cool_c = 0.0;
    }
    c.cloud_stage = true;
    // What the air holds is `capacity_share` of the world's 161 m³ of water: 0.48 m³, under
    // the 1 m³ of vapour, so half of it condenses to cloud within a minute.
    c.capacity_share = 0.003;
    c.cloud_condense_min = 0.1;
    c.cloud_evaporate_min = f64::INFINITY;
    c.cloud_rain_min = 1.0;
    c.cloud_rain_threshold = 0.01;
    c.cloud_drizzle_r0 = 1e-9;
    c.cloud_shower_r0 = 1e9;
    c.cloud_downpour_r0 = 1e9;
    let mut w = World::empty(Config {
        closed_water_budget: true,
        initial_atmosphere_m3: 1.0,
        evaporation_m_per_s: 0.0,
        rain_m_per_s: 1e-2,
        day: DayClock { mode: DayMode::Off, length_min: 120.0, ..DayClock::default() },
        climate: c,
        ..still(8, 6, 4)
    });
    for z in 0..4 {
        for x in 0..8i64 {
            set(&mut w, x, 0, z, Material::Bedrock);
        }
    }
    let cell = w.config().voxel_volume();
    for z in 0..4 {
        for x in 0..8i64 {
            for y in 1..6 {
                add(&mut w, x, y, z, if y == 5 { cell - 0.002 / 32.0 } else { cell });
            }
        }
    }
    w
}

/// Every store's water: the ground's and the sky's (a closed world with no way out).
fn all_water(w: &World) -> f64 {
    w.view().total_water_m3()
}

fn sky(w: &World) -> f64 {
    w.atmosphere_m3() + w.cloud_m3()
}

/// A drink from the top row each tick: room the rain refills, less than it asks, so the ground
/// refuses part of every tick's rain. The volume taken, m³.
fn sip(w: &mut World, t: u32) -> f64 {
    -w.apply(Command::RemoveWater { x: i64::from(t % 8), y: 5, z: t % 4, volume_m3: 1e-4 })
}

#[test]
fn closed_budget_rain_on_a_brim_full_world_refunds_once() {
    const TICKS: u32 = 600;
    // Each tick: the world's water is what it began with less what was drunk, and the sky paid
    // exactly what the ground gained plus what was drunk from it.
    let run = |w: &mut World, step: &mut dyn FnMut(&mut World), what: &str| -> f64 {
        let (all0, sky0, ground0) = (all_water(w), sky(w), w.view().stored_m3());
        let mut drunk = 0.0;
        for t in 0..TICKS {
            drunk += sip(w, t);
            step(w);
            let what = format!("{what} tick {t}");
            assert!((all_water(w) - (all0 - drunk)).abs() <= 1e-9, "{what}: the world's water {} m³, want {}", all_water(w), all0 - drunk);
            let paid = sky0 - sky(w);
            let got = w.view().stored_m3() - ground0 + drunk;
            assert!((paid - got).abs() <= 1e-9, "{what}: the sky paid {paid} m³, the ground got {got} m³");
            assert!(w.atmosphere_m3() >= 0.0 && w.cloud_m3() >= 0.0, "{what}: a sky store went negative");
            books(w, &what);
        }
        drunk
    };
    let mut cpu = brim();
    let mut gpu = cpu.clone();
    let drunk = run(&mut cpu, &mut |w| cpu_tick(w), "CPU");
    // The fixture: the cloud held far more than the room and kept raining; the ground took
    // its 0.002 m³ of room and refilled every drink (to within the last tick's), refusing the rest.
    let fell = cpu.view().ledger.rain_in;
    assert!(drunk > 0.05, "fixture: {drunk} m³ drunk");
    assert!((fell - (0.002 + drunk)).abs() <= 1e-4, "fixture: {fell} m³ fell, the room and the drinks {}", 0.002 + drunk);
    assert!(cpu.cloud_m3() > 0.1, "fixture: the cloud holds {} m³", cpu.cloud_m3());
    assert!(cpu.weather().cloud_mode() != cubarium_voxel::weather::RainMode::Clear, "fixture: the cloud still rains");

    let Some(mut leg) = device() else { return };
    let drunk = run(&mut gpu, &mut |w| {
        gpu_tick(&mut leg, w);
    }, "GPU");
    let got = gpu.view().ledger.rain_in;
    assert!((got - (0.002 + drunk)).abs() <= 1e-4, "the GPU's ground took {got} m³, the room and the drinks {}", 0.002 + drunk);
}

/// The bridge's own books, no device needed: with the cloud raining on the full world, the
/// tick's start reserves rain out of the sky, and a GPU that placed none of it gets all of it
/// back to the sky, once: the sky, the ground and every book as they were.
#[test]
fn rain_the_gpu_did_not_place_goes_back_to_the_sky_once() {
    use cubarium_voxel::water::gpu as bridge;
    let mut w = brim();
    for t in 0..300 {
        sip(&mut w, t);
        cpu_tick(&mut w);
    }
    sip(&mut w, 300);
    let infil = bridge::infiltration(&mut w);
    water::begin(&mut w);
    let before = (sky(&w), all_water(&w), w.view().ledger.rain_in, w.view().stored_m3());
    let (plan, pending) = bridge::begin(&mut w);
    assert!(plan.rain_units > 0, "fixture: the tick's start reserved rain");
    assert!(sky(&w) < before.0, "fixture: the reservation left the sky");
    bridge::finish(&mut w, pending, &infil, bridge::Outcome::default());
    assert!((sky(&w) - before.0).abs() <= 1e-12, "the sky went {} -> {}", before.0, sky(&w));
    assert!((all_water(&w) - before.1).abs() <= 1e-12, "the world's water went {} -> {}", before.1, all_water(&w));
    assert_eq!(w.view().ledger.rain_in, before.2, "rain booked that never fell");
    assert_eq!(w.view().stored_m3(), before.3, "the ground's water moved");
    books(&w, "refunded");
}

// ------------------------------------------------------------------ saves

/// A small generated world under rain, with soil, a table and an open outlet.
fn generated() -> World {
    let mut w = World::new(Config {
        width: 40,
        height: 24,
        depth: 4,
        seed: 11,
        initial_aquifer_head_m: 1.0,
        rain_m_per_s: 2e-5,
        evaporation_m_per_s: 1e-6,
        ..Config::default()
    });
    if !w.outlet_open() {
        w.apply(Command::SetOutlet { open: true });
    }
    w
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn a_gpu_run_saves_as_plain_cpu_state() {
    let Some(mut leg) = device() else { return };
    let mut w = generated();
    w.set_water_backend(WaterBackend::Gpu);
    for _ in 0..60 {
        gpu_tick(&mut leg, &mut w);
    }
    let named = w.save();
    assert!(contains(&named, b"water_backend"), "a gpu world's save names its backend");
    let back = World::load(&named).expect("loads");
    assert_eq!(back.config().water_backend, WaterBackend::Gpu);
    w.set_water_backend(WaterBackend::Cpu);
    let plain = w.save();
    assert!(contains(&plain, b"water_backend") && contains(&plain, b"cpu"), "a cpu world's save names its backend");
    let mut back = World::load(&plain).expect("loads");
    assert_eq!(back.config().water_backend, WaterBackend::Cpu);
    // The same water, bit for bit, and the same books.
    let (a, b) = (w.view(), back.view());
    assert!(a.free.iter().zip(b.free.iter()).all(|(x, y)| x.to_bits() == y.to_bits()), "free water changed through the save");
    assert_eq!(a.ledger, b.ledger, "the ledger changed through the save");
    assert_eq!(w.pore_m3().to_bits(), back.pore_m3().to_bits(), "pore water changed through the save");
    // And it steps on the CPU from there as the world it came from does.
    for t in 0..30 {
        cpu_tick(&mut w);
        cpu_tick(&mut back);
        assert!(w.view().free == back.view().free, "tick {t}: the loaded world steps differently");
        books(&back, &format!("loaded, tick {t}"));
    }
}

// ------------------------------------------------------------------ the kill switch

/// Run with `CUBARIUM_WATER_GPU=off` (labd runs it so, on a host with a device): no device
/// opens. Skips under any other value.
#[test]
fn the_kill_switch_opens_no_device() {
    if std::env::var("CUBARIUM_WATER_GPU").ok().as_deref() != Some("off") {
        eprintln!("skipped: run with CUBARIUM_WATER_GPU=off");
        return;
    }
    assert!(GpuLeg::open().is_err(), "CUBARIUM_WATER_GPU=off, yet a GPU water device opened");
}
