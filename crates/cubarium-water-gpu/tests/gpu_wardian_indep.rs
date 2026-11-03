//! WARDIAN-FLOOD, independent test pass: the floored u64 subtraction (`sub_floor64`, u32 halves)
//! the fix put at every site where the RTX 3070 (NVIDIA 615.78.08) miscompiled `a - min(a, b)`.
//! Each claim is a law, checked against Rust's `u64` or a conservation rule, never a run's
//! output:
//!
//! - `sub_floor64_is_saturating_sub_on_every_edge_class` (GPU): `sub_floor64(a, b) ==
//!   a.saturating_sub(b)`, exactly, over every ordered pair of 17 boundary values (0, 2^32 - 1,
//!   2^32, 2^63, u64::MAX, wardian's reservation, ...) and, from a seeded generator, families
//!   built to hit each edge class: equal, `b` one past `a`, high halves equal with either low
//!   half bigger, a borrow across the 32-bit boundary, and low halves equal with the high halves
//!   apart (the borrow taken on `bl >= al` instead of `bl > al` is wrong only there, and
//!   `tests/gpu_int64.rs`'s operands hold no such pair). The CPU half checks every class is in
//!   the set.
//! - `refused_rain_past_2_32_is_offered_again_and_never_over_credited` (GPU): the closed
//!   budget's rain kernel alone, a reservation past 2^32 units over 16 sky cells, half of them
//!   one unit short of full. Every round books its take as `sub_floor64(left, taken)`, here with
//!   a borrow across the 32-bit boundary: the tick credits exactly what the cells gained and
//!   never more than it reserved (a dropped borrow or a half swapped credits past the
//!   reservation, the wardian flood), the short cells end exactly full, the open cells gain
//!   alike, and more than the first round's share (the leftover is offered again: the
//!   arguments swapped would zero it after one round).
//! - `a_pool_past_2_32_units_a_column_breaks_and_keeps_its_units` (GPU, real-boundary check): a
//!   dam of 10-cell columns (depth past 2^33 units, so the pipes limiter's `avail_u` and the
//!   trim compare u64s with both halves in use) breaks along a walled channel. Every tick the
//!   device holds exactly its starting units, nothing is short, no cell is past full, and the
//!   pool levels as on the CPU. On a device that still miscompiled the limiter's floored
//!   subtraction, a garbage excess either stops the flow or overdraws a column.
//!
//! The GPU halves need SHADER_INT64 and run only with `CUBARIUM_WATER_GPU_TESTS=1`; without it
//! they skip. Each fixture is checked on the CPU first (that half always runs).

use std::time::Duration;

use cubarium_voxel::water::gpu as bridge;
use cubarium_voxel::{Command, Config, DT, Material, Pipes, Topology, World, water};
use cubarium_water_gpu::leg::GpuLeg;
use cubarium_water_gpu::{Gpu, GpuWater, Infil, ONE, Options, Phases, Rules, Terrain, TickIn};
use wgpu::util::DeviceExt;

fn gpu_tests() -> bool {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return false;
    }
    true
}

// ------------------------------------------------------------------ sub_floor64's law

const PROBE: &str = r#"
@group(0) @binding(0) var<storage, read> cases: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read_write> out: array<vec2<u32>>;

@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) gid: vec3<u32>) {
    let k = gid.x;
    if k >= arrayLength(&cases) {
        return;
    }
    let e = cases[k];
    let a = u64(e.x) | (u64(e.y) << 32u);
    let b = u64(e.z) | (u64(e.w) << 32u);
    let d = sub_floor64(a, b);
    out[k] = vec2<u32>(u32(d & 0xfffffffflu), u32(d >> 32u));
}
"#;

const LO: u64 = 0xffff_ffff;

/// The edge classes a u32-halves subtraction can get wrong, by the halves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Equal,
    /// `b > a`, high halves equal.
    UnderSameHigh,
    /// `b > a`, `b`'s high half bigger.
    UnderHighOnly,
    /// `a > b`, high halves equal.
    OverSameHigh,
    /// `a > b`, high halves apart, `b`'s low half bigger: a borrow.
    Borrow,
    /// `a > b`, high halves apart, low halves equal: no borrow.
    SameLow,
    /// `a > b`, high halves apart, `a`'s low half bigger.
    NoBorrow,
}

fn class(a: u64, b: u64) -> Class {
    let (ah, al, bh, bl) = (a >> 32, a & LO, b >> 32, b & LO);
    if a == b {
        Class::Equal
    } else if b > a {
        if ah == bh { Class::UnderSameHigh } else { Class::UnderHighOnly }
    } else if ah == bh {
        Class::OverSameHigh
    } else if bl > al {
        Class::Borrow
    } else if bl == al {
        Class::SameLow
    } else {
        Class::NoBorrow
    }
}

fn law_cases() -> Vec<(u64, u64)> {
    let edges: [u64; 17] = [
        0,
        1,
        2,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_fffe,
        0xffff_ffff,
        1 << 32,
        (1 << 32) + 1,
        (1 << 33) - 1,
        1 << 33,
        923_589_767,
        0x7087_4214_370c_dc87,
        (1 << 63) - 1,
        1 << 63,
        u64::MAX - 1,
        u64::MAX,
    ];
    let mut v: Vec<(u64, u64)> = edges.iter().flat_map(|&a| edges.iter().map(move |&b| (a, b))).collect();
    // A fixed generator (splitmix64), so a failure names the same operands every run.
    let mut s = 0x5eed_0f_f100_d064u64;
    let mut next = || {
        s = s.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    for k in 0..512u32 {
        let a = next() >> (k % 33);
        let (r1, r2) = (next(), next());
        let (ah, al) = (a >> 32, a & LO);
        let rh = r1 >> 32;
        v.extend([
            (a, a),
            (a, a.wrapping_add(1)),
            (a.wrapping_add(1), a),
            // High halves equal, the low halves random either way.
            (a, (ah << 32) | (r1 & LO)),
            ((ah << 32) | (r1 & LO), a),
            // Low halves equal, high halves apart.
            (a, (rh << 32) | al),
            ((rh << 32) | al, a),
            // Independent.
            (a, r2 >> (k % 61)),
        ]);
    }
    v
}

fn run_probe(gpu: &Gpu, src: &str, cases: &[(u64, u64)]) -> Vec<u64> {
    let (device, queue) = (&gpu.device, &gpu.queue);
    let words: Vec<u32> = cases.iter().flat_map(|&(a, b)| [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32]).collect();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sub_floor64 probe"),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("sub_floor64 probe"),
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
    let out_bytes = (cases.len() * 8) as u64;
    let outb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("out"),
        size: out_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read"),
        size: out_bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sub_floor64 probe"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: inb.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: outb.as_entire_binding() },
        ],
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("sub_floor64 probe") });
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sub_floor64 probe"), timestamp_writes: None });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups((cases.len() as u32).div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&outb, 0, &read, 0, out_bytes);
    let sub = queue.submit([enc.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::Wait { submission_index: Some(sub), timeout: Some(Duration::from_secs(60)) })
        .expect("the probe finishes");
    gpu.check().expect("no device errors");
    let view = read.slice(..).get_mapped_range().expect("mapped");
    let w: &[u32] = bytemuck::cast_slice(&view);
    w.chunks_exact(2).map(|p| u64::from(p[0]) | (u64::from(p[1]) << 32)).collect()
}

#[test]
fn sub_floor64_is_saturating_sub_on_every_edge_class() {
    let cases = law_cases();
    // The fixture: every edge class is in the set, many times over.
    use Class::*;
    for want in [Equal, UnderSameHigh, UnderHighOnly, OverSameHigh, Borrow, SameLow, NoBorrow] {
        let n = cases.iter().filter(|&&(a, b)| class(a, b) == want).count();
        assert!(n >= 20, "fixture: only {n} cases of {want:?}");
    }
    // High halves nonzero in the same-high classes (a hi half of 0 is the u32 case).
    let n = cases.iter().filter(|&&(a, b)| matches!(class(a, b), UnderSameHigh | OverSameHigh) && a >> 32 > 0).count();
    assert!(n >= 20, "fixture: only {n} same-high cases past 2^32");

    let src = format!("{}\n{PROBE}", cubarium_water_gpu::int64_source());
    let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::SHADER_INT64)
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    if !gpu_tests() {
        return;
    }
    let gpu = Gpu::open(false).expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device");
    let got = run_probe(&gpu, &src, &cases);
    let bad: Vec<String> = cases
        .iter()
        .zip(&got)
        .filter(|&(&(a, b), &g)| g != a.saturating_sub(b))
        .take(16)
        .map(|(&(a, b), &g)| format!("a = {a:#018x}, b = {b:#018x} ({:?}): device {g:#018x}, CPU {:#018x}", class(a, b), a.saturating_sub(b)))
        .collect();
    assert!(bad.is_empty(), "sub_floor64 differs from saturating_sub on {} ({}):\n{}", gpu.name, gpu.driver, bad.join("\n"));
}

// ------------------------------------------------------------------ fixtures

/// A closed fixture: 1 m cells, no weather, no groundwater, no film, the pipes on.
fn still(width: u32, height: u32, depth: u32) -> Config {
    Config {
        width,
        depth,
        height,
        voxel_m: 1.0,
        seed: 17,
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

fn index(w: &World, x: u32, y: u32, z: u32) -> usize {
    let c = w.config();
    (y as usize * c.depth as usize + z as usize) * c.width as usize + x as usize
}

// ------------------------------------------------------------------ the rain's rounds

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

/// 4 × 4 × 4 on bedrock, 16 sky cells on y = 1: the columns with `(x + z)` odd hold a cell one
/// unit short of full there (room 1), the rest are dry (room a whole cell).
fn short_sky() -> World {
    let mut w = World::empty(still(4, 4, 4));
    for z in 0..4 {
        for x in 0..4i64 {
            set(&mut w, x, 0, z, Material::Bedrock);
            if (x + i64::from(z)) % 2 == 1 {
                add(&mut w, x, 1, z, f64::from(ONE - 1) / f64::from(ONE));
            }
        }
    }
    w
}

#[test]
fn refused_rain_past_2_32_is_offered_again_and_never_over_credited() {
    const N: u64 = 16;
    let one = u64::from(ONE);
    // 6 cells and 7 units: past 2^32, under the sky's room (8 cells and 8 units). The first
    // round's share is R / 16 (3/8 of a cell): the short cells refuse all but a unit of it, so
    // the first round's take (3 cells and 8 units, under 2^32) is booked out of R with a
    // borrow across the 32-bit boundary (R's low half 2^31 + 7 is under the take's).
    let rain = 6 * one + 7;
    let share1 = rain / N;
    let take1 = 8 * share1 + 8;
    assert!(share1 > 1 && share1 < one, "fixture: the first share {share1} more than the short cells' room, under a cell");
    assert!(rain > 1 << 32 && take1 < 1 << 32 && (rain & LO) < take1, "fixture: R past 2^32, its low half under the first take {take1}");
    let w0 = short_sky();
    let (mut short, mut open) = (Vec::new(), Vec::new());
    for z in 0..4u32 {
        for x in 0..4u32 {
            let i = index(&w0, x, 1, z);
            if (x + z) % 2 == 1 { short.push(i) } else { open.push(i) }
        }
    }
    for &i in &short {
        assert!((w0.view().free[i] * f64::from(ONE)).round() as u32 == ONE - 1, "fixture: cell {i} one unit short of full");
    }
    if !gpu_tests() {
        return;
    }
    let gpu = Gpu::open(false).expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device");
    let mut w = w0.clone();
    let (mut water, rooms) = sky_only(&gpu, &mut w);
    let before = water.read_free(&gpu).expect("read back");
    let input = TickIn { rain_units: rain, rooms: &rooms, ..TickIn::default() };
    let t = water.tick(&gpu, &input, |_, _| {}).expect("a tick");
    let after = water.read_free(&gpu).expect("read back");
    assert_eq!(t.short, 0, "units a take or commit could not find");
    let placed = t.rain_units;
    let gain = |i: usize| u64::from(after[i]) - u64::from(before[i]);

    assert!(placed <= rain, "credited {placed} units of rain, {} more than the {rain} reserved", placed - rain);
    let gained: u64 = (0..after.len()).map(|i| u64::from(after[i]).wrapping_sub(u64::from(before[i]))).sum();
    assert_eq!(gained, placed, "the cells gained {gained} units, the tick credits {placed}");
    for (i, &u) in after.iter().enumerate() {
        assert!(u <= ONE, "cell {i} holds {u} units, past a full cell");
        if !short.contains(&i) && !open.contains(&i) {
            assert_eq!(u, before[i], "cell {i} is no sky cell and went {} -> {u}", before[i]);
        }
    }
    for &i in &short {
        assert_eq!(after[i], ONE, "the short cell {i} ends at {} units, not exactly full", after[i]);
    }
    let gains: Vec<u64> = open.iter().map(|&i| gain(i)).collect();
    let (lo, hi) = (*gains.iter().min().unwrap(), *gains.iter().max().unwrap());
    assert!(hi - lo <= 1, "the open cells gained {lo}..={hi} units: not alike");
    assert!(lo > share1, "the open cells gained {lo} units, no more than the first round's share {share1}: the refused rain was not offered again");
}

// ------------------------------------------------------------------ a deep pool breaks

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

const DAM_W: u32 = 16;
const DAM_H: u32 = 16;
/// Columns 1..=3 full to y = 10: 30 cells over the 14 open columns.
const DAM_COLS: i64 = 3;
const DAM_DEEP: u32 = 10;
const DAM_TICKS: u32 = 1200;

/// A walled channel `DAM_W` long, bedrock floor, the dam's columns full.
fn dam() -> World {
    let mut w = World::empty(still(DAM_W, DAM_H, 1));
    for x in 0..i64::from(DAM_W) {
        set(&mut w, x, 0, 0, Material::Bedrock);
        if x == 0 || x == i64::from(DAM_W) - 1 {
            for y in 1..DAM_H {
                set(&mut w, x, y, 0, Material::Bedrock);
            }
        }
    }
    for x in 1..=DAM_COLS {
        for y in 1..=DAM_DEEP {
            add(&mut w, x, y, 0, 1.0);
        }
    }
    w
}

fn column(w: &World, x: i64) -> f64 {
    (0..w.config().height).map(|y| w.view().free_at(x, y, 0)).sum()
}

#[test]
fn a_pool_past_2_32_units_a_column_breaks_and_keeps_its_units() {
    let level = (DAM_COLS as f64 * f64::from(DAM_DEEP)) / f64::from(DAM_W - 2);
    // The fixture, on the CPU: the dam's columns hold past 2^32 units (4 cells), and the pool
    // levels in the ticks given.
    assert!(u64::from(DAM_DEEP) * u64::from(ONE) > 2 << 32, "fixture: a dam column past 2^33 units");
    let mut cpu = dam();
    let gpu0 = cpu.clone();
    for _ in 0..DAM_TICKS {
        cpu_tick(&mut cpu);
    }
    for x in 1..i64::from(DAM_W) - 1 {
        let a = column(&cpu, x);
        assert!((a - level).abs() <= 0.05, "fixture: CPU column {x} holds {a} cells after {DAM_TICKS} ticks, level {level}");
    }
    if !gpu_tests() {
        return;
    }
    let mut leg = GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device");
    let mut w = gpu0;
    let start = DAM_COLS as u64 * u64::from(DAM_DEEP) * u64::from(ONE);
    for t in 0..DAM_TICKS {
        water::begin(&mut w);
        let due = w.water_due();
        let tick = leg.step(&mut w).expect("the GPU leg steps");
        assert_eq!(tick.short, 0, "tick {t}: units a take or commit could not find");
        let dev = leg.water().expect("a device state").read_free(leg.gpu()).expect("read back");
        if let Some(i) = dev.iter().position(|&u| u > ONE) {
            panic!("tick {t}: cell {i} holds {} units, past a full cell", dev[i]);
        }
        let units: u64 = dev.iter().map(|&u| u64::from(u)).sum();
        assert_eq!(
            units,
            start,
            "tick {t}: the device holds {units} units, {:+} on the dam's (unplaced this tick: {:?}, rest {})",
            units as i64 - start as i64,
            tick.unplaced,
            tick.unplaced_rest
        );
        if due {
            water::slow_phases(&mut w, 1);
        }
        w.advance_tick();
    }
    for x in 1..i64::from(DAM_W) - 1 {
        let (a, b) = (column(&cpu, x), column(&w, x));
        assert!((b - level).abs() <= 0.05, "GPU column {x} holds {b} cells, level {level}");
        assert!((a - b).abs() <= 0.05, "column {x}: CPU {a}, GPU {b}");
    }
}
