//! GPU-WATER-FIX / GPU-WATER-RAIN, the second independent test pass: the cell log, the snaps'
//! booking, the local rule's shared room, the rain's carry and share, and the u64 helpers, each
//! against a conservation law or a hand-worked case.
//!
//! The GPU halves need a GPU with SHADER_INT64 and run only with `CUBARIUM_WATER_GPU_TESTS=1`
//! (labd's 5090 lane); without it they skip. Each fixture is checked on the CPU first (that
//! half always runs), so a skipped GPU half still says the fixture means what the test needs.
//!
//! What each guards:
//! - `the_cpu_writes_reach_a_model_device_exactly_once` (CPU only): `water::gpu::writes` and
//!   `key` against a model of the device's cells: a cell-log round, a changed-and-reverted cell,
//!   many cells at once, a round the cell log cannot serve (the fall phase's `split_mut`) with
//!   log writes before and after it, the log round right after that fallback, and a quiet round.
//!   Any write missed, sent twice, sent as another value, or a log left spoilt or stale.
//! - `closed_budget_snaps_go_through_the_sky` (CPU only): the uploads' rounding to whole units
//!   (`fills`, the log's `writes`, the bricks' `writes`) moves water between the ground and the
//!   sky only, by the hand-worked rounding, with the residual unchanged.
//! - `gpu_writes_past_the_write_region_still_arrive` (GPU): the same rounds through the leg with
//!   a write region too small for the big round (the whole-state upload), the device equal to
//!   the world cell for cell and the units conserved every tick.
//! - `open_rain_below_a_unit_a_tick_adds_up` (GPU): the open budget's carried fraction: at 0.013,
//!   0.37 and 2.6 units a sky cell a tick, the rain so far is the requested rain so far to
//!   within one unit a sky cell, every tick, and the CPU's to the same.
//! - `closed_rain_places_the_reservations_share` (GPU): the closed budget's rain kernel given a
//!   reservation that does not divide evenly, one under a unit a sky cell, and one past 2^32:
//!   each sky cell gets the share (floor or ceil of R / n), nothing lands off the sky cells, a
//!   brim-full column's rain lands on the cell above it, a packed column gets none, and the
//!   refused rest is under one unit a sky cell. Then a sky cell with one unit of room ends full,
//!   never past it.
//! - `a_pocket_asked_more_than_its_room_ends_exactly_full` (GPU): the local rule alone, four
//!   equal proposals into a confined pocket short of full by 1, 5 and 1,003 units: the pocket
//!   ends at exactly one cell, each giver gives a quarter of the room (floor or ceil), and no
//!   unit is made or lost.
//! - `the_u64_helpers_hold_at_their_edges` (GPU): `div64`, `min64`, `max64` at the u32 fast
//!   path's edge (2^32 - 1, 2^32, 2^32 + 1), divisor 1, divisor past the dividend, quotients
//!   past 2^32, and u64::MAX; the naga validation runs without a device.

use cubarium_voxel::water::gpu as bridge;
use cubarium_voxel::water_journal::BRICK;
use cubarium_voxel::{Command, Config, DT, Material, Pipes, Topology, World, water};
use cubarium_water_gpu::leg::GpuLeg;
use cubarium_water_gpu::{Gpu, GpuWater, Infil, Options, Phases, Rules, Terrain, TickIn, ONE};

fn gpu_tests() -> bool {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return false;
    }
    true
}

fn device() -> Option<GpuLeg> {
    gpu_tests().then(|| GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device"))
}

/// A fill as units, nearest (the bridge's rule, written out here: `round(f * 2^30)`).
fn units(f: f64) -> u32 {
    (f.clamp(0.0, 1.0) * f64::from(ONE)).round() as u32
}

fn world_units(w: &World) -> u64 {
    w.view().free.iter().map(|&f| u64::from(units(f))).sum()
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
    assert!((got - m3).abs() < 1e-12, "fixture refused water at {x},{y},{z}: {got} of {m3}");
}

fn take(w: &mut World, x: i64, y: u32, z: u32, m3: f64) {
    w.apply(Command::RemoveWater { x, y, z, volume_m3: m3 });
}

fn index(w: &World, x: u32, y: u32, z: u32) -> usize {
    let c = w.config();
    (y as usize * c.depth as usize + z as usize) * c.width as usize + x as usize
}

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

/// The GPU's tick in the sim's place; returns the device's cells after the readback, having
/// checked they are whole, nothing in a solid, and the world's mirror unit for unit.
fn gpu_tick(leg: &mut GpuLeg, w: &mut World) -> (cubarium_water_gpu::Tick, Vec<u32>) {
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
    (t, dev)
}

// ------------------------------------------------------------------ the CPU's writes

/// 24 × 16 × 16 (3 × 2 × 2 bricks of 8) on a bedrock floor, a half-full pond on y = 1.
fn basin() -> World {
    let mut w = World::empty(still(24, 16, 16));
    for z in 0..16 {
        for x in 0..24i64 {
            set(&mut w, x, 0, z, Material::Bedrock);
            add(&mut w, x, 1, z, 0.5);
        }
    }
    w
}

/// Round `r`'s CPU writes; returns the distinct cells it wrote (for the exactness check of the
/// rounds the cell log serves), or `None` for the round the log cannot serve.
fn round(w: &mut World, r: u32) -> Option<usize> {
    match r {
        // Three writes in three bricks, none dyadic, one in the air (it falls in round 3).
        0 => {
            add(w, 2, 10, 3, 0.123_456_789);
            add(w, 20, 1, 12, 0.111_111_111);
            take(w, 9, 1, 9, 0.2);
            Some(3)
        }
        // A cell changed and changed back (dyadic: the same bits), and one changed and changed
        // back by a non-dyadic amount (maybe a bit off), and one written twice.
        1 => {
            add(w, 5, 1, 5, 0.25);
            take(w, 5, 1, 5, 0.25);
            add(w, 6, 1, 5, 0.3);
            take(w, 6, 1, 5, 0.3);
            add(w, 7, 2, 5, 0.1);
            add(w, 7, 2, 5, 0.1);
            Some(3)
        }
        // Many cells: a strip across every brick column.
        2 => {
            for z in 0..16u32 {
                for x in 0..24i64 {
                    if (x + i64::from(z)) % 3 == 0 {
                        add(w, x, 1, z, 0.000_123 * (1.0 + x as f64));
                    }
                }
            }
            Some((0..16).map(|z| (0..24).filter(|x| (x + z) % 3 == 0).count()).sum())
        }
        // The cell log cannot serve this round: the fall phase writes past `set`. Log writes
        // before and after it, and a cell changed and reverted, must still all arrive.
        3 => {
            add(w, 1, 1, 1, 0.017);
            add(w, 12, 1, 7, 0.25);
            water::fall(w, 1);
            take(w, 12, 1, 7, 0.25);
            add(w, 22, 1, 14, 0.333);
            None
        }
        // Straight after the fallback, the log again: a write in a brick no other round touched.
        4 => {
            add(w, 17, 1, 4, 0.0625);
            Some(1)
        }
        // Nothing written.
        5 => Some(0),
        _ => Some(0),
    }
}

/// What a device that applies the writes as the leg sends them holds: every cell's units.
fn apply(dev: &mut Vec<u32>, w: &mut World, sent: bridge::Writes, r: u32) -> usize {
    let plane = (w.config().width * w.config().depth) as usize;
    match sent {
        bridge::Writes::All => {
            *dev = bridge::fills(w);
            usize::MAX
        }
        bridge::Writes::Cells { groups, pairs } => {
            let mut seen = std::collections::HashSet::new();
            let mut n = 0;
            for [col, first, count] in groups {
                for &[y, u] in &pairs[first as usize..(first + count) as usize] {
                    assert!(seen.insert((col, y)), "round {r}: cell (col {col}, y {y}) sent twice");
                    dev[y as usize * plane + col as usize] = u;
                    n += 1;
                }
            }
            assert_eq!(n, pairs.len(), "round {r}: pairs no group points at");
            n
        }
    }
}

#[test]
fn the_cpu_writes_reach_a_model_device_exactly_once() {
    let mut w = basin();
    let brick = (BRICK * BRICK * BRICK) as usize;
    // The device's first state: the full upload, then the key.
    let mut dev = bridge::fills(&mut w);
    let mut key = bridge::key(&mut w);
    for r in 0..6 {
        let before = w.view().free.to_vec();
        let wrote = round(&mut w, r);
        if r < 5 {
            assert!(w.view().free.iter().zip(&before).any(|(a, b)| a.to_bits() != b.to_bits()), "fixture: round {r} writes");
        }
        let sent = bridge::writes(&mut w, Some(key));
        let n = apply(&mut dev, &mut w, sent, r);
        key = bridge::key(&mut w);
        // The device holds the world, cell for cell; the world holds whole units.
        let v = w.view();
        for (i, (&d, &f)) in dev.iter().zip(v.free.iter()).enumerate() {
            assert_eq!(d, units(f), "round {r}: cell {i}: the device {d} units, the world {f}");
            if !v.material[i].is_solid() {
                assert_eq!(f, f64::from(d) / f64::from(ONE), "round {r}: cell {i} was not snapped to what was sent");
            }
        }
        match wrote {
            // The rounds the cell log serves send the cells written, not their bricks.
            Some(k) => assert!(n <= k.max(1) * 2 && n < brick, "round {r}: {n} cells sent for {k} written (the bricks, not the log?)"),
            // The fallback round: at least the bricks it touched (the fixture really fell back).
            None => assert!(n >= brick, "fixture: round {r} sent {n} cells, not bricks"),
        }
    }
}

// ------------------------------------------------------------------ the snaps' books

/// A closed 48 × 8 × 48 world (36 bricks, so a few written are not "most of the world"), 1 m
/// cells, with vapour in the sky (no rain, no clock stepped).
fn closed() -> World {
    let mut w = World::empty(Config { closed_water_budget: true, initial_atmosphere_m3: 2.0, ..still(48, 8, 48) });
    for z in 0..48 {
        for x in 0..48i64 {
            set(&mut w, x, 0, z, Material::Bedrock);
        }
    }
    w
}

/// Each store, the residual, and the sky's two books.
fn stores(w: &World) -> (f64, f64, f64, f64, f64) {
    let v = w.view();
    (v.stored_m3(), w.atmosphere_m3() + w.cloud_m3(), v.total_residual(), v.ledger.rain_in, v.ledger.evaporation_out)
}

/// What snapping every non-solid cell to its nearest unit changes, m³ (1 m cells).
fn snap_gain(w: &World) -> f64 {
    let v = w.view();
    v.free
        .iter()
        .zip(v.material.iter())
        .filter(|(_, m)| !m.is_solid())
        .map(|(&f, _)| f64::from(units(f)) / f64::from(ONE) - f)
        .sum()
}

fn snapped_through_the_sky(w: &World, before: (f64, f64, f64, f64, f64), gain: f64, what: &str) {
    let now = stores(w);
    let tol = 1e-14;
    assert!(gain.abs() > 1e-11, "fixture: {what} snaps {gain} m³");
    assert!((now.0 - before.0 - gain).abs() <= tol, "{what}: the ground moved {} m³, the snap {gain}", now.0 - before.0);
    assert!((now.1 - before.1 + gain).abs() <= tol, "{what}: the sky moved {} m³, the snap {gain}", now.1 - before.1);
    assert!((now.2 - before.2).abs() <= tol, "{what}: the residual moved {} -> {}", before.2, now.2);
    let booked = (now.3 - before.3) - (now.4 - before.4);
    assert!((booked - gain).abs() <= tol, "{what}: rain less evaporation booked {booked} m³, the snap {gain}");
}

#[test]
fn closed_budget_snaps_go_through_the_sky() {
    let mut w = closed();
    // Hand-worked: 0.1 · 2^30 = 107374182.4 rounds down 0.4 units, 0.3 · 2^30 = 322122547.2 down
    // 0.2, 0.7 · 2^30 = 751619276.8 up 0.2: the full upload loses 0.4 units net, as evaporation.
    add(&mut w, 1, 1, 1, 0.1);
    add(&mut w, 2, 1, 2, 0.3);
    add(&mut w, 3, 1, 3, 0.7);
    let gain = snap_gain(&w);
    assert!((gain + 0.4 / f64::from(ONE)).abs() < 1e-15, "fixture: the hand-worked snap, got {gain}");
    let before = stores(&w);
    bridge::fills(&mut w);
    snapped_through_the_sky(&w, before, gain, "the full upload");
    let mut key = bridge::key(&mut w);

    // The cell log's writes: 0.7 more on an empty cell rounds up 0.2 units (a gain, as rain).
    add(&mut w, 5, 1, 5, 0.7);
    let gain = snap_gain(&w);
    assert!((gain - 0.2 / f64::from(ONE)).abs() < 1e-15, "fixture: the hand-worked snap, got {gain}");
    let before = stores(&w);
    let sent = bridge::writes(&mut w, Some(key));
    assert!(matches!(sent, bridge::Writes::Cells { .. }), "fixture: the cell writes, not a full upload");
    snapped_through_the_sky(&w, before, gain, "the log's writes");
    key = bridge::key(&mut w);

    // The bricks' writes: water in the air falls (past the log), then a log write after it.
    add(&mut w, 6, 5, 6, 0.3);
    bridge::writes(&mut w, Some(key));
    key = bridge::key(&mut w);
    water::fall(&mut w, 1);
    add(&mut w, 0, 1, 7, 0.1);
    let gain = snap_gain(&w);
    let before = stores(&w);
    let sent = bridge::writes(&mut w, Some(key));
    assert!(matches!(sent, bridge::Writes::Cells { .. }), "fixture: the brick writes, not a full upload");
    snapped_through_the_sky(&w, before, gain, "the bricks' writes");
}

// ------------------------------------------------------------------ writes through the leg

#[test]
fn gpu_writes_past_the_write_region_still_arrive() {
    // The fixture: the rounds' writes all change the water (checked in the model test); here
    // only that round 2 alone outgrows the small write region set below.
    let mut probe = basin();
    let k = round(&mut probe, 2).expect("a log round");
    let wcap = 64u32;
    assert!(2 * k as u32 > wcap, "fixture: round 2 writes {k} cells, fits {wcap} words");

    let Some(mut leg) = device() else { return };
    let mut w = basin();
    let c = w.config();
    let mut o = Options::for_world((c.width * c.depth) as usize, c.height as usize, c.pipes.max_steps);
    o.wcap = wcap;
    leg.set_options(Some(o));
    for t in 0..14u32 {
        // Writes on every other tick, the GPU moving the water in between.
        if t % 2 == 1 {
            round(&mut w, t / 2);
        }
        let want = world_units(&w);
        let (_, dev) = gpu_tick(&mut leg, &mut w);
        let sum: u64 = dev.iter().map(|&u| u64::from(u)).sum();
        assert_eq!(sum, want, "tick {t}: the device holds {sum} units, the world after its writes {want}");
    }
    assert!(leg.uploads >= 2, "fixture: the big round never outgrew the write region ({} uploads)", leg.uploads);
}

// ------------------------------------------------------------------ the open budget's carry

/// A flat bedrock floor under an open sky, open budget, rain `x` units a sky cell a tick.
fn showered(x: f64) -> World {
    let mut c = still(8, 6, 4);
    // Per sky cell a tick: rate · DT · area m³; a unit is voxel / 2^30 m³ (1 m cells).
    c.rain_m_per_s = x / (f64::from(ONE) * DT * c.cell_area());
    let mut w = World::empty(c);
    for z in 0..4 {
        for x in 0..8i64 {
            set(&mut w, x, 0, z, Material::Bedrock);
        }
    }
    w
}

#[test]
fn open_rain_below_a_unit_a_tick_adds_up() {
    const TICKS: u32 = 150;
    let n_sky = 32.0;
    let unit = 1.0 / f64::from(ONE);
    let mut leg = device();
    for x in [0.013, 0.37, 2.6] {
        // The fixture, on the CPU: x units on each of the 32 sky cells every tick, all taken.
        let mut cpu = showered(x);
        let mut gpu = cpu.clone();
        for _ in 0..TICKS {
            cpu_tick(&mut cpu);
        }
        let cpu_rain = cpu.view().ledger.rain_in;
        let want = f64::from(TICKS) * x * n_sky * unit;
        assert!((cpu_rain - want).abs() <= 1e-9 * want, "fixture: x {x}: the CPU rained {cpu_rain} m³, want {want}");

        let Some(leg) = leg.as_mut() else { continue };
        let mut rained = 0u64;
        for t in 1..=TICKS {
            let (tick, _) = gpu_tick(leg, &mut gpu);
            rained += tick.rain_units;
            let want = f64::from(t) * x * n_sky;
            assert!(
                (rained as f64 - want).abs() <= n_sky,
                "x {x}, tick {t}: {rained} units rained so far, {want} asked (one unit a sky cell allowed)"
            );
        }
        let got = gpu.view().ledger.rain_in;
        assert!((got - cpu_rain).abs() <= n_sky * unit, "x {x}: the GPU's ledger rained {got} m³, the CPU's {cpu_rain}");
    }
}

// ------------------------------------------------------------------ the closed budget's share

/// A device state of the world with only the CPU's writes and the sky running.
fn sky_only(gpu: &Gpu, w: &mut World) -> (GpuWater, Vec<u32>) {
    let p = bridge::params(w);
    let rules = Rules {
        pipes: p.pipes,
        dt: p.dt,
        substeps: p.substeps,
        min_spread_units: p.min_spread_units,
        transfer_cap: p.transfer_cap,
        pool_cap: p.pool_cap,
    };
    let geo = bridge::geometry(w);
    let terrain = Terrain::from_masks(geo.grid, geo.void, geo.soil, geo.sky);
    let infil = bridge::infiltration(w);
    let fills = bridge::fills(w);
    let (q, speed) = bridge::pipe_state(w);
    let c = w.config();
    let mut o = Options::for_world((c.width * c.depth) as usize, c.height as usize, c.pipes.max_steps);
    o.phases = Phases { sky: true, ..Phases::NONE };
    let table = Infil { offsets: &infil.offsets, rows: &infil.rows, flux: &infil.flux };
    let water = GpuWater::new(gpu, &terrain, rules, &fills, &q, speed, table, o).expect("a device state");
    let mut rooms = Vec::new();
    bridge::rooms(w, &infil, &mut rooms);
    (water, rooms)
}

/// 8 × 6 × 6 on bedrock: column (0, 0) brim full at y = 1 (its rain lands on y = 2), column
/// (7, 5) full to the ceiling (no sky cell), column (3, 2) at y = 1 short of full by `room`
/// units, every other column dry (its rain lands on y = 1). 47 sky cells.
fn sky_fixture(room: u32) -> World {
    let mut w = World::empty(still(8, 6, 6));
    for z in 0..6 {
        for x in 0..8i64 {
            set(&mut w, x, 0, z, Material::Bedrock);
        }
    }
    add(&mut w, 0, 1, 0, 1.0);
    for y in 1..6 {
        add(&mut w, 7, y, 5, 1.0);
    }
    if room < ONE {
        add(&mut w, 3, 1, 2, f64::from(ONE - room) / f64::from(ONE));
    }
    w
}

/// The cell each column's rain lands on, by hand.
fn sky_cell(w: &World, x: u32, z: u32) -> Option<usize> {
    match (x, z) {
        (0, 0) => Some(index(w, 0, 2, 0)),
        (7, 5) => None,
        _ => Some(index(w, x, 1, z)),
    }
}

#[test]
fn closed_rain_places_the_reservations_share() {
    const N: u64 = 47;
    let probe = sky_fixture(ONE);
    let mut skies = Vec::new();
    for z in 0..6 {
        for x in 0..8 {
            if let Some(i) = sky_cell(&probe, x, z) {
                skies.push(i);
            }
        }
    }
    assert_eq!(skies.len() as u64, N, "fixture: 47 sky cells");
    if !gpu_tests() {
        return;
    }
    let gpu = Gpu::open(false).expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device");
    let tick = |w: &mut World, rain: u64| -> (Vec<u32>, Vec<u32>, u64) {
        let (mut water, rooms) = sky_only(&gpu, w);
        let before = water.read_free(&gpu).expect("read back");
        let input = TickIn { rain_units: rain, rooms: &rooms, ..TickIn::default() };
        let t = water.tick(&gpu, &input, |_, _| {}).expect("a tick");
        assert_eq!(t.short, 0, "units a take or commit could not find");
        (before, water.read_free(&gpu).expect("read back"), t.rain_units)
    };

    // Room everywhere: an uneven reservation, one under a unit a sky cell, one past 2^32.
    for rain in [3 * N + 5, N / 3, 5 * (1u64 << 32) + 3] {
        let mut w = sky_fixture(ONE);
        let (before, after, placed) = tick(&mut w, rain);
        let gained: u64 = after.iter().zip(&before).map(|(&a, &b)| u64::from(a) - u64::from(b)).sum();
        assert_eq!(gained, placed, "R {rain}: the cells gained {gained} units, the tick credits {placed}");
        assert!(placed <= rain, "R {rain}: placed {placed}, more than reserved");
        assert!(rain - placed < N, "R {rain}: {} units refused with room in every sky cell", rain - placed);
        let (lo, hi) = (rain / N, rain.div_ceil(N));
        for (i, (&a, &b)) in after.iter().zip(&before).enumerate() {
            let g = u64::from(a) - u64::from(b);
            if skies.contains(&i) {
                assert!((lo..=hi).contains(&g), "R {rain}: sky cell {i} gained {g} units, the share is {lo}..={hi}");
            } else {
                assert_eq!(a, b, "R {rain}: cell {i} is no sky cell and went {b} -> {a}");
            }
        }
    }

    // A sky cell with one unit of room: it ends full, not past; the others share alike.
    let rain = 10 * N;
    let mut w = sky_fixture(1);
    let tight = index(&w, 3, 1, 2);
    let (before, after, placed) = tick(&mut w, rain);
    assert_eq!(before[tight], ONE - 1, "fixture: the tight cell's room");
    assert_eq!(after[tight], ONE, "the tight cell holds {} units", after[tight]);
    let gained: u64 = after.iter().zip(&before).map(|(&a, &b)| u64::from(a) - u64::from(b)).sum();
    assert_eq!(gained, placed);
    assert!(placed <= rain && after.iter().all(|&u| u <= ONE));
    let others: Vec<u64> = skies.iter().filter(|&&i| i != tight).map(|&i| u64::from(after[i] - before[i])).collect();
    let (lo, hi) = (others.iter().min().unwrap(), others.iter().max().unwrap());
    assert!(*lo >= 10 && hi - lo <= 1, "the open sky cells gained {lo}..={hi} units of a 10-unit share");
}

// ------------------------------------------------------------------ the local rule's room

/// A confined pocket at (2, 1, 2) under a rock roof, its four face neighbours open columns
/// full to y = 3, everything else bedrock: the only way water can move is into the pocket,
/// from four equal givers. The pocket is short of full by `room` units. One substep a tick:
/// with fall off, a later substep's head model would read an arm one unit short under its
/// full stack as a low level and push the confined pocket into it (the CPU rule does the
/// same from that state), which is not what this test is about.
fn pocket(room: u32) -> World {
    let mut w = World::empty(Config { water_substeps: 1, ..still(5, 6, 5) });
    let arms = [(1i64, 2u32), (3, 2), (2, 1), (2, 3)];
    for z in 0..5u32 {
        for x in 0..5i64 {
            let open = arms.contains(&(x, z)) || (x, z) == (2, 2);
            for y in 0..6 {
                let solid = y == 0 || !open || ((x, z) == (2, 2) && y >= 2);
                if solid {
                    set(&mut w, x, y, z, Material::Bedrock);
                }
            }
        }
    }
    for (x, z) in arms {
        for y in 1..=3 {
            add(&mut w, x, y, z, 1.0);
        }
    }
    add(&mut w, 2, 1, 2, f64::from(ONE - room) / f64::from(ONE));
    w
}

fn arm_units(dev: &[u32], w: &World) -> Vec<u64> {
    [(1u32, 2u32), (3, 2), (2, 1), (2, 3)]
        .iter()
        .map(|&(x, z)| (0..6).map(|y| u64::from(dev[index(w, x, y, z)])).sum())
        .collect()
}

#[test]
fn a_pocket_asked_more_than_its_room_ends_exactly_full() {
    let mut leg = device();
    for room in [1u32, 5, 1003] {
        // The fixture, on the CPU: one tick fills the pocket, a quarter of its room from each arm.
        let mut cpu = pocket(room);
        let gpu0 = cpu.clone();
        let p = index(&cpu, 2, 1, 2);
        cpu_tick(&mut cpu);
        let f = cpu.view().free[p];
        assert!((1.0 - f).abs() < 1e-12, "fixture: room {room}: the CPU's pocket holds {f}");

        let Some(leg) = leg.as_mut() else { continue };
        let mut w = gpu0;
        let c = w.config();
        let mut o = Options::for_world((c.width * c.depth) as usize, c.height as usize, c.pipes.max_steps);
        o.phases = Phases { local: true, ..Phases::NONE };
        leg.set_options(Some(o));
        let start = w.view().free.iter().map(|&f| units(f)).collect::<Vec<_>>();
        assert_eq!(start[p], ONE - room, "fixture: the pocket's room");
        let (_, dev) = gpu_tick(leg, &mut w);
        let total = |v: &[u32]| v.iter().map(|&u| u64::from(u)).sum::<u64>();
        assert_eq!(total(&dev), total(&start), "room {room}: units made or lost");
        assert_eq!(dev[p], ONE, "room {room}: the pocket holds {} units, {} short", dev[p], ONE - dev[p]);
        let gave: Vec<u64> = arm_units(&start, &w).iter().zip(arm_units(&dev, &w)).map(|(a, b)| a - b).collect();
        let (lo, hi) = (u64::from(room) / 4, u64::from(room).div_ceil(4));
        assert!(gave.iter().all(|g| (lo..=hi).contains(g)), "room {room}: the arms gave {gave:?}, a quarter each is {lo}..={hi}");
    }
}

// ------------------------------------------------------------------ the u64 helpers

const PROBE: &str = r#"
@group(0) @binding(0) var<storage, read> cases: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read_write> out: array<vec2<u32>>;

fn split(v: u64) -> vec2<u32> {
    return vec2<u32>(u32(v & 0xfffffffflu), u32(v >> 32u));
}

@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) gid: vec3<u32>) {
    let k = gid.x;
    if k >= arrayLength(&cases) {
        return;
    }
    let e = cases[k];
    let a = u64(e.x) | (u64(e.y) << 32u);
    let b = u64(e.z) | (u64(e.w) << 32u);
    out[k * 3u] = split(div64(a, b));
    out[k * 3u + 1u] = split(min64(a, b));
    out[k * 3u + 2u] = split(max64(a, b));
}
"#;

/// The edges: the u32 fast path's (a or b at 2^32 - 1, 2^32, 2^32 + 1), divisor 1, divisor past
/// the dividend, a quotient past 2^32, a divisor past 2^63, and u64::MAX on each side. Each
/// with the quotient worked by hand.
fn edge_cases() -> Vec<(u64, u64, u64)> {
    let t = 1u64 << 32;
    vec![
        (t - 1, 1, t - 1),
        (t, 1, t),
        (t + 1, 1, t + 1),
        (u64::MAX, 1, u64::MAX),
        (t, 2, 1 << 31),
        (t + 1, 2, 1 << 31),
        (t + 3, 2, (1 << 31) + 1),
        (t - 1, t, 0),
        (t, t + 1, 0),
        (t + 1, t, 1),
        (2 * t - 1, t, 1),
        (2 * t, t, 2),
        (t - 1, t - 1, 1),
        (t, t - 1, 1),
        (u64::MAX, t, t - 1),
        (u64::MAX, t - 1, t + 1),
        (u64::MAX, 2, (1 << 63) - 1),
        (u64::MAX, 1 << 63, 1),
        (u64::MAX, (1 << 63) + 1, 1),
        ((1 << 63) - 1, 1 << 63, 0),
        (u64::MAX, u64::MAX - 1, 1),
        (u64::MAX - 1, u64::MAX, 0),
        (5, 7, 0),
        (0, 1, 0),
        (6 * t + 5, 3, 2 * t + 1),
    ]
}

#[test]
fn the_u64_helpers_hold_at_their_edges() {
    let cases = edge_cases();
    for &(a, b, q) in &cases {
        assert_eq!(a / b, q, "the hand-worked quotient of {a} / {b}");
    }
    let src = format!("{}\n{PROBE}", cubarium_water_gpu::int64_source());
    let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::SHADER_INT64)
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    if !gpu_tests() {
        return;
    }
    use wgpu::util::DeviceExt;
    let gpu = Gpu::open(false).expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device");
    let (device, queue) = (&gpu.device, &gpu.queue);
    let words: Vec<u32> = cases.iter().flat_map(|&(a, b, _)| [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32]).collect();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("int64 edges"), source: wgpu::ShaderSource::Wgsl(src.into()) });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("int64 edges"),
        layout: None,
        module: &module,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let inb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("cases"),
        contents: bytemuck::cast_slice(&words),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let bytes = (cases.len() * 3 * 8) as u64;
    let outb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("out"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read"),
        size: bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("int64 edges"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: inb.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: outb.as_entire_binding() },
        ],
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("int64 edges") });
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("int64 edges"), timestamp_writes: None });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups((cases.len() as u32).div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&outb, 0, &read, 0, bytes);
    let sub = queue.submit([enc.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::Wait { submission_index: Some(sub), timeout: Some(std::time::Duration::from_secs(60)) })
        .expect("the probe finishes");
    gpu.check().expect("no device errors");
    let got: Vec<u64> = {
        let view = read.slice(..).get_mapped_range().expect("mapped");
        let w: &[u32] = bytemuck::cast_slice(&view);
        w.chunks_exact(2).map(|p| u64::from(p[0]) | (u64::from(p[1]) << 32)).collect()
    };
    let mut bad = Vec::new();
    for (k, &(a, b, q)) in cases.iter().enumerate() {
        for (j, (op, want)) in [("div64", q), ("min64", a.min(b)), ("max64", a.max(b))].into_iter().enumerate() {
            let g = got[k * 3 + j];
            if g != want {
                bad.push(format!("{op}({a}, {b}): device {g}, want {want}"));
            }
        }
    }
    assert!(bad.is_empty(), "the helpers miss at their edges:\n{}", bad.join("\n"));
}
