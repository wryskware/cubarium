//! **GPU-WATER-SPIKE bench** (scoping note §8.2): fall + pipes on the GPU against the CPU
//! rules from the same start, and the GPU's cost a tick. Development measurement only.
//!
//! ```text
//! gpu_water_spike selftest OUT
//! gpu_water_spike agree WORLD.voxel OUT [ticks=1200] [every=200] [threads=10] [list=0]
//! gpu_water_spike time  WORLD.voxel OUT [ticks=400] [warm=40] [threads=10]
//! ```
//!
//! A tick on both sides is `water_substeps` × (fall, pipes), nothing else (no infiltration, no
//! local exchange, no spring, no sleep). The CPU side is `cubarium_rules`' own drivers
//! (`host::fall_free`, `pipes::step`) on f64 fills, sleep off, on `threads`. The GPU side keeps
//! its fills in u32 fixed point and reads back only the cells each tick wrote.
//!
//! Writes `OUT/selftest.txt`, `OUT/agree.txt`, `OUT/time.txt` (one table each).
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::needless_range_loop)]

use std::fmt::Write as _;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium_rules::water::column::Ground;
use cubarium_rules::water::host::{self, Exec};
use cubarium_rules::water::pipes::{self, PipeParams, PipeScratch, Surface};
use cubarium_rules::water::{Grid, MASK_ROWS, Marks};
use cubarium_water_gpu::{GpuWater, Gpu, ONE, Options, Terrain, from_units, to_units};

/// A world's water as both drivers start from it.
struct Start {
    terrain: Terrain,
    fills: Vec<f64>,
    qx: Vec<f64>,
    qz: Vec<f64>,
    params: PipeParams,
    /// The pipes' hydraulic substep, s.
    dt: f64,
    substeps: u32,
    voxel_m3: f64,
    /// Columns of the world's lake surface (its level is their mean stack surface).
    lake: Vec<usize>,
}

fn pipe_params(c: &cubarium_voxel::Config) -> PipeParams {
    // `cubarium_voxel::water::pipe_params`, which is crate-private.
    PipeParams {
        voxel_m: c.voxel_m,
        manning: [c.pipes.manning_rock, c.pipes.manning_soil],
        retain: [c.film_retention_rock_m / c.voxel_m, c.film_retention_soil_m / c.voxel_m],
        cfl: c.pipes.cfl,
        max_steps: c.pipes.max_steps,
        theta: c.pipes.theta,
        froude_max: c.pipes.froude_max,
        damping: c.pipes.damping_per_s,
        damping_depth: c.pipes.damping_depth_m,
        deadband: c.free_flow_deadband,
        hold: c.film_hold_m / c.voxel_m,
        q_stop: c.pipes.stop_m2_per_s,
        still_head: c.water_sleep.still_head_cells,
        still_speed: c.water_sleep.still_speed_m_per_s,
        still_wake: c.water_sleep.wake_factor,
    }
}

fn load_world(path: &str) -> Result<Start> {
    let t = Instant::now();
    let bytes = std::fs::read(path).with_context(|| path.to_string())?;
    let world = cubarium_voxel::World::load(&bytes).with_context(|| format!("load {path}"))?;
    let c = world.config();
    let grid = c.water_grid();
    let v = world.view();
    let terrain = Terrain::new(grid, |i| v.material[i].is_solid(), |i| v.material[i] == cubarium_voxel::Material::Soil);
    let (qx, qz, _) = world.pipe_faces();
    let plane = grid.plane();
    let (qx, qz) = if qx.len() == plane { (qx.to_vec(), qz.to_vec()) } else { (vec![0.0; plane], vec![0.0; plane]) };
    let lake = cubarium_voxel::hydrate::lake(&world);
    let mut lake_cols: Vec<usize> = lake.surface_cells.iter().map(|&i| i % plane).collect();
    lake_cols.sort_unstable();
    lake_cols.dedup();
    let substeps = c.water_substeps.max(1);
    let s = Start {
        terrain,
        fills: v.free.to_vec(),
        qx,
        qz,
        params: pipe_params(c),
        dt: world.water_dt() / f64::from(substeps),
        substeps,
        voxel_m3: c.voxel_volume(),
        lake: lake_cols,
    };
    eprintln!(
        "loaded {path}: {}x{}x{} wrap_z={} in {:.1} s; {} lake columns",
        grid.width,
        grid.height,
        grid.depth,
        grid.wrap_z,
        t.elapsed().as_secs_f64(),
        s.lake.len()
    );
    Ok(s)
}

// ---------------------------------------------------------------- the CPU reference

struct Cpu {
    grid: Grid,
    free: Vec<f64>,
    wet: Vec<u128>,
    soil: Vec<u128>,
    sky: Vec<u32>,
    solid: Vec<bool>,
    qx: Vec<f64>,
    qz: Vec<f64>,
    scratch: PipeScratch,
    params: PipeParams,
    dt: f64,
    substeps: u32,
    speed: f64,
    /// Cells a column full to the ceiling could not take.
    unplaced: f64,
}

impl Cpu {
    fn new(s: &Start, soil_of: impl Fn(usize) -> bool) -> Cpu {
        let grid = s.terrain.grid;
        let (plane, height) = (grid.plane(), grid.height);
        let words = grid.mask_words();
        let mut wet = vec![0u128; plane * words];
        let mut soil = vec![0u128; plane * words];
        let mut solid = vec![false; grid.cells()];
        for i in 0..grid.cells() {
            let (y, col) = (i / plane, i % plane);
            solid[i] = s.terrain.is_solid(col, y);
            if s.fills[i] > 0.0 {
                wet[col * words + y / MASK_ROWS] |= 1u128 << (y % MASK_ROWS);
            }
            if soil_of(i) {
                soil[col * words + y / MASK_ROWS] |= 1u128 << (y % MASK_ROWS);
            }
        }
        let _ = height;
        Cpu {
            grid,
            free: s.fills.clone(),
            wet,
            soil,
            sky: (0..plane).map(|c| s.terrain.sky(c) as u32).collect(),
            solid,
            qx: s.qx.clone(),
            qz: s.qz.clone(),
            scratch: PipeScratch::default(),
            params: s.params,
            dt: s.dt,
            substeps: s.substeps,
            speed: 0.0,
            unplaced: 0.0,
        }
    }

    fn tick(&mut self, exec: Exec<'_>, voxel: f64) {
        let Cpu {
            grid,
            free,
            wet,
            soil,
            sky,
            solid,
            qx,
            qz,
            scratch,
            params,
            dt,
            substeps,
            speed,
            unplaced,
        } = self;
        let ground = |i: usize| Ground {
            solid: solid[i],
            ..Ground::default()
        };
        for _ in 0..*substeps {
            host::fall_free(exec, *grid, voxel, free, wet, &ground, None, Marks::none());
            let surface = Surface {
                grid: *grid,
                free,
                wet,
                soil,
                sky,
                qx,
                qz,
                marks: Marks::none(),
            };
            let rep = pipes::step(&exec, surface, scratch, params, *dt, *speed, None);
            *speed = rep.speed;
            *unplaced += rep.unplaced.iter().map(|&(_, c)| c).sum::<f64>();
        }
    }
}

// ---------------------------------------------------------------- what the parity compares

#[derive(Clone, Debug, Default)]
struct Stats {
    /// Free water, cells (and m³ below).
    water: f64,
    standing_m3: f64,
    /// Cells holding any water, and over 1e-9 of a cell.
    wet_any: usize,
    wet: usize,
    /// At least half full on rock or on full water.
    pooled: usize,
    /// Over 1e-9, above a void cell with room: water in transit.
    falling: usize,
    /// Mean stack surface over the lake's columns, cells above y = 0.
    lake_level: f64,
    /// Per column, the sky stack's surface (NaN: no sky run).
    eta: Vec<f64>,
}

fn stats(t: &Terrain, lake: &[usize], voxel_m3: f64, fill: impl Fn(usize) -> f64) -> Stats {
    let grid = t.grid;
    let (plane, height) = (grid.plane(), grid.height);
    let mut s = Stats::default();
    for i in 0..grid.cells() {
        let f = fill(i);
        if !(f > 0.0) {
            continue;
        }
        s.water += f;
        s.wet_any += 1;
        if !(f > 1e-9) {
            continue;
        }
        s.wet += 1;
        if i < plane {
            continue;
        }
        let (y, col) = (i / plane, i % plane);
        let below_solid = t.is_solid(col, y - 1);
        let fb = fill(i - plane);
        if f >= 0.5 && (below_solid || fb >= 1.0 - 1e-9) {
            s.pooled += 1;
        }
        if !below_solid && fb < 1.0 - 1e-9 {
            s.falling += 1;
        }
    }
    s.standing_m3 = s.water * voxel_m3;
    s.eta = (0..plane)
        .map(|col| {
            let b = t.sky(col);
            if b >= height {
                return f64::NAN;
            }
            if !(fill(b * plane + col) > 0.0) {
                return b as f64;
            }
            let mut y = b;
            while y < height && fill(y * plane + col) >= 1.0 - 1e-12 {
                y += 1;
            }
            if y == height { height as f64 } else { y as f64 + fill(y * plane + col) }
        })
        .collect();
    if !lake.is_empty() {
        s.lake_level = lake.iter().map(|&c| s.eta[c]).filter(|e| e.is_finite()).sum::<f64>() / lake.len() as f64;
    }
    s
}

/// Per column, the GPU's stack surface against the CPU's, over columns where either holds sky
/// water: (columns, max |Δ|, RMS Δ, columns off by over 0.01 cell, by over 0.1 cell).
fn head_error(t: &Terrain, a: &Stats, b: &Stats) -> (usize, f64, f64, usize, usize) {
    let (mut n, mut max, mut sq, mut c1, mut c2) = (0usize, 0.0f64, 0.0f64, 0usize, 0usize);
    for col in 0..a.eta.len() {
        let (ea, eb) = (a.eta[col], b.eta[col]);
        if !ea.is_finite() || !eb.is_finite() {
            continue;
        }
        let bed = t.sky(col) as f64;
        if ea <= bed && eb <= bed {
            continue;
        }
        let d = (ea - eb).abs();
        n += 1;
        max = max.max(d);
        sq += d * d;
        c1 += usize::from(d > 0.01);
        c2 += usize::from(d > 0.1);
    }
    (n, max, if n > 0 { (sq / n as f64).sqrt() } else { 0.0 }, c1, c2)
}

fn arg(args: &[String], name: &str, default: u64) -> u64 {
    args.iter()
        .find_map(|a| a.strip_prefix(&format!("{name}=")).and_then(|v| v.parse().ok()))
        .unwrap_or(default)
}

fn units_total(v: &[u32]) -> u64 {
    v.iter().map(|&u| u64::from(u)).sum()
}

fn stats_header() -> &'static str {
    "tick\tside\twater_cells\tstanding_m3\twet_any\twet\tpooled\tfalling\tlake_level\tledger_residual"
}

fn stats_row(tick: u64, side: &str, s: &Stats, residual: &str) -> String {
    format!(
        "{tick}\t{side}\t{:.6}\t{:.6}\t{}\t{}\t{}\t{}\t{:.5}\t{residual}",
        s.water, s.standing_m3, s.wet_any, s.wet, s.pooled, s.falling, s.lake_level
    )
}

// ---------------------------------------------------------------- agree

/// Runs `ticks` on both sides from `s`, checkpointing every `every`. Returns the table and
/// whether the GPU's ledger closed exactly and its mirror matched its state at every check.
#[allow(clippy::too_many_arguments)]
fn agree(
    gpu: &Gpu,
    s: &Start,
    soil_of: &dyn Fn(usize) -> bool,
    ticks: u64,
    every: u64,
    threads: usize,
    list: bool,
    log: &mut String,
) -> Result<bool> {
    let pool = host::pool(threads);
    let exec = if threads > 1 { Exec::on(&pool) } else { Exec::serial() };
    let units: Vec<u32> = s.fills.iter().map(|&f| to_units(f)).collect();
    let q: Vec<[f32; 2]> = s.qx.iter().zip(&s.qz).map(|(&x, &z)| [x as f32, z as f32]).collect();
    let opts = Options {
        list,
        profile: false,
        recorded: s.params.max_steps.max(1),
        cap: 1 << 22,
    };
    let mut g = GpuWater::new(gpu, &s.terrain, &units, &q, &s.params, s.dt, s.substeps, 0.0, opts)?;
    let mut cpu = Cpu::new(s, soil_of);
    let start_units = units_total(&units);
    let start_cpu: f64 = s.fills.iter().sum();
    let _ = writeln!(
        log,
        "# start: {} wet cells; f64 water {:.9} cells; fixed point {:.9} cells (quantisation {:+.3e} cells, {:+.3e} m3); list={list}",
        units.iter().filter(|&&u| u > 0).count(),
        start_cpu,
        start_units as f64 / f64::from(ONE),
        start_units as f64 / f64::from(ONE) - start_cpu,
        (start_units as f64 / f64::from(ONE) - start_cpu) * s.voxel_m3,
    );
    let _ = writeln!(log, "{}\thead_cols\thead_max\thead_rms\tcols_gt_0.01\tcols_gt_0.1\tmirror_mismatch", stats_header());
    let mut mirror = units.clone();
    let mut unplaced_units = 0u64;
    let mut short_units = 0u64;
    let mut ok = true;
    let (mut gpu_wall, mut cpu_wall) = (0.0f64, 0.0f64);
    let mut overflow = 0u32;
    let check = |tick: u64, g: &GpuWater, cpu: &Cpu, mirror: &[u32], unplaced_units: u64, log: &mut String, ok: &mut bool| -> Result<()> {
        let state = g.read_free(gpu)?;
        let mismatch = state.iter().zip(mirror).filter(|(a, b)| a != b).count();
        let total = units_total(&state) + unplaced_units;
        let residual = total as i128 - start_units as i128;
        let gs = stats(&s.terrain, &s.lake, s.voxel_m3, |i| from_units(state[i]));
        let cs = stats(&s.terrain, &s.lake, s.voxel_m3, |i| cpu.free[i]);
        let cpu_res = cs.water + cpu.unplaced - start_cpu;
        let (n, max, rms, c1, c2) = head_error(&s.terrain, &gs, &cs);
        let _ = writeln!(log, "{}", stats_row(tick, "cpu", &cs, &format!("{:+.3e} m3", cpu_res * s.voxel_m3)));
        let _ = writeln!(
            log,
            "{}\t{n}\t{max:.6}\t{rms:.6}\t{c1}\t{c2}\t{mismatch}",
            stats_row(tick, "gpu", &gs, &format!("{residual} units"))
        );
        *ok &= residual == 0 && mismatch == 0;
        eprintln!("tick {tick}: gpu water {:.4} cpu {:.4}; head max {max:.4} rms {rms:.5}; residual {residual}; mismatch {mismatch}", gs.water, cs.water);
        Ok(())
    };
    check(0, &g, &cpu, &mirror, 0, log, &mut ok)?;
    for t in 1..=ticks {
        let a = Instant::now();
        let r = g.tick(gpu, Some(&mut mirror))?;
        gpu_wall += a.elapsed().as_secs_f64();
        unplaced_units += r.unplaced;
        short_units += r.short;
        overflow += r.overflow;
        let a = Instant::now();
        cpu.tick(exec, s.voxel_m3);
        cpu_wall += a.elapsed().as_secs_f64();
        if t % every == 0 || t == ticks {
            check(t, &g, &cpu, &mirror, unplaced_units, log, &mut ok)?;
        }
    }
    ok &= short_units == 0;
    let _ = writeln!(
        log,
        "# {ticks} ticks: gpu wall {:.3} ms/tick (with readback and scatter), cpu fall+pipes {:.3} ms/tick on {threads} threads; \
         unplaced {unplaced_units} units (cpu {:.3e} cells); short takes {short_units} units; plan overflows {overflow}",
        gpu_wall * 1e3 / ticks as f64,
        cpu_wall * 1e3 / ticks as f64,
        cpu.unplaced
    );
    Ok(ok)
}

// ---------------------------------------------------------------- selftest fixtures

/// A small world: a basin with a sill, a ledge, a roofed passage, soil floors and a
/// stack of water to fall and level. `wrap_z` picks torus or ring.
fn fixture(wrap_z: bool, kind: u32) -> (Start, Vec<bool>) {
    let grid = Grid {
        width: 24,
        depth: 16,
        height: 48,
        wrap_z,
    };
    let (plane, w) = (grid.plane(), grid.width);
    let mut solid = vec![false; grid.cells()];
    let mut soil = vec![false; grid.cells()];
    let mut fills = vec![0.0; grid.cells()];
    let at = |x: usize, y: usize, z: usize| y * plane + z * w + x;
    for z in 0..grid.depth {
        for x in 0..w {
            // Floor: bedrock rows 0..2, then terrain to `ground`.
            let ground = match x {
                0..=5 => 6,
                6..=7 => 12, // the sill
                8..=15 => 4,
                16..=18 => 9, // a ledge
                _ => 3,
            } + (z % 3);
            for y in 0..ground {
                solid[at(x, y, z)] = true;
                soil[at(x, y, z)] = y + 1 == ground && x >= 16;
            }
            // A roof over x 8..10 at rows 20..22 (a cave under it).
            if (8..=10).contains(&x) && z < 6 {
                for y in 20..23 {
                    solid[at(x, y, z)] = true;
                }
            }
        }
    }
    let mut put = |x: usize, y: usize, z: usize, f: f64| {
        if !solid[at(x, y, z)] {
            fills[at(x, y, z)] = f;
        }
    };
    match kind {
        // Fall only: droplets and partly full cells in the air, no pipes faces moving.
        0 => {
            for z in 0..grid.depth {
                for x in 0..w {
                    for y in 25..40 {
                        if (x * 7 + y * 3 + z * 5) % 4 == 0 {
                            put(x, y, z, 0.1 + 0.8 * (((x + y + z) % 7) as f64 / 7.0));
                        }
                    }
                }
            }
        }
        // A dam break: a tall block of water behind the sill, a film on the ledge, rain.
        _ => {
            for z in 0..grid.depth {
                for x in 0..6 {
                    for y in 6..30 {
                        put(x, y, z, 1.0);
                    }
                    put(x, 30, z, 0.37);
                }
                for x in 16..19 {
                    put(x, 9 + (z % 3), z, 0.02);
                }
                put((z * 5) % w, 44, z, 0.6);
                put(9, 19, z, 0.9); // under the roof
            }
        }
    }
    let solid2 = solid.clone();
    let soil2 = soil.clone();
    let terrain = Terrain::new(grid, |i| solid2[i], |i| soil2[i]);
    let c = cubarium_voxel::Config::default();
    let mut params = pipe_params(&c);
    params.voxel_m = 0.125;
    let substeps = c.water_substeps.max(1);
    (
        Start {
            terrain,
            fills,
            qx: vec![0.0; plane],
            qz: vec![0.0; plane],
            params,
            dt: cubarium_voxel::DT / f64::from(substeps),
            substeps,
            voxel_m3: 0.125f64.powi(3),
            lake: (0..plane).filter(|c| c % w < 6).collect(),
        },
        soil,
    )
}

fn selftest(gpu: &Gpu, out: &std::path::Path) -> Result<bool> {
    let mut log = String::new();
    let mut ok = true;
    for (name, wrap, kind, ticks) in [("fall-ring", false, 0, 30), ("dam-ring", false, 1, 300), ("dam-torus", true, 1, 300)] {
        let (s, soil) = fixture(wrap, kind);
        let _ = writeln!(log, "## {name}: {ticks} ticks");
        let mut part = String::new();
        let soil_of = |i: usize| soil[i];
        let pass = agree(gpu, &s, &soil_of, ticks, ticks / 3, 1, false, &mut part)?;
        let pass_list = {
            let mut l = String::new();
            let p = agree(gpu, &s, &soil_of, ticks, ticks, 1, true, &mut l)?;
            let _ = writeln!(part, "## {name} list mode\n{l}");
            p
        };
        log.push_str(&part);
        let _ = writeln!(log, "## {name}: ledger and mirror {}", if pass && pass_list { "ok" } else { "FAILED" });
        ok &= pass && pass_list;
    }
    std::fs::write(out.join("selftest.txt"), &log)?;
    eprint!("{log}");
    Ok(ok)
}

// ---------------------------------------------------------------- time

#[derive(Default)]
struct Acc {
    v: Vec<f64>,
}

impl Acc {
    fn push(&mut self, x: f64) {
        self.v.push(x);
    }
    fn mean(&self) -> f64 {
        self.v.iter().sum::<f64>() / self.v.len().max(1) as f64
    }
    fn median(&self) -> f64 {
        let mut v = self.v.clone();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    }
}

fn time(s: &Start, soil_of: &dyn Fn(usize) -> bool, out: &std::path::Path, ticks: u64, warm: u64, threads: usize) -> Result<()> {
    let mut log = String::new();
    let units: Vec<u32> = s.fills.iter().map(|&f| to_units(f)).collect();
    let q: Vec<[f32; 2]> = s.qx.iter().zip(&s.qz).map(|(&x, &z)| [x as f32, z as f32]).collect();
    let max = s.params.max_steps.max(1);
    let _ = writeln!(
        log,
        "config\tgpu_ms_mean\tgpu_ms_median\twall_ms_mean\twait_ms_mean\tscatter_ms_mean\tcopy_ms_mean\tdeltas_mean\treadback_kb_mean\tresyncs\tsteps_per_tick\tdispatches\tlive_dispatches_mean\toverflows\tlisted_per_step"
    );
    let mut kernel_log = String::new();
    let configs: [(&str, bool, bool, u32, bool); 6] = [
        ("dense", false, false, max, false),
        ("dense-profile", false, true, max, false),
        ("list", true, false, max, false),
        ("list-profile", true, true, max, false),
        ("dense-rec4", false, false, 4.min(max), false),
        ("dense-indirect-validation", false, false, max, true),
    ];
    for (name, list, profile, recorded, validation) in configs {
        let gpu = Gpu::open(validation)?;
        let mut g = GpuWater::new(
            &gpu,
            &s.terrain,
            &units,
            &q,
            &s.params,
            s.dt,
            s.substeps,
            0.0,
            Options {
                list,
                profile,
                recorded,
                cap: 1 << 22,
            },
        )?;
        let mut mirror = units.clone();
        for _ in 0..warm {
            g.tick(&gpu, Some(&mut mirror))?;
        }
        let (mut gm, mut wall, mut wait, mut sc, mut cp, mut dl, mut kb, mut live) =
            (Acc::default(), Acc::default(), Acc::default(), Acc::default(), Acc::default(), Acc::default(), Acc::default(), Acc::default());
        let (mut resyncs, mut steps, mut overflows, mut listed) = (0u64, 0u64, 0u64, 0u64);
        let mut kernels = vec![0.0; GpuWater::kernel_names().len()];
        let mut dispatches = 0;
        for _ in 0..ticks {
            let r = g.tick(&gpu, Some(&mut mirror))?;
            gm.push(r.gpu_ms);
            wall.push(r.wall_ms);
            wait.push(r.wait_ms);
            sc.push(r.scatter_ms);
            cp.push(r.copy_ms);
            dl.push(f64::from(r.deltas));
            kb.push(r.bytes as f64 / 1024.0);
            live.push(f64::from(r.live_dispatches));
            resyncs += u64::from(r.resyncs) + u64::from(r.full_refresh);
            steps += u64::from(r.steps);
            overflows += u64::from(r.overflow);
            listed += u64::from(r.listed);
            dispatches = r.dispatches;
            for (k, v) in kernels.iter_mut().zip(&r.kernels) {
                *k += v;
            }
        }
        let n = ticks as f64;
        let _ = writeln!(
            log,
            "{name}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{:.4}\t{:.0}\t{:.0}\t{resyncs}\t{:.2}\t{dispatches}\t{:.1}\t{overflows}\t{:.0}",
            gm.mean(),
            gm.median(),
            wall.mean(),
            wait.mean(),
            sc.mean(),
            cp.mean(),
            dl.mean(),
            kb.mean(),
            steps as f64 / n,
            live.mean(),
            if steps > 0 { listed as f64 / steps as f64 } else { 0.0 },
        );
        if profile {
            let _ = writeln!(kernel_log, "## {name}: ms a tick by kernel (sum of its passes' own timestamps)");
            for (k, v) in GpuWater::kernel_names().iter().zip(&kernels) {
                let _ = writeln!(kernel_log, "{k}\t{:.4}", v / n);
            }
        }
        eprintln!("{name}: gpu {:.3} ms/tick (median {:.3}), wall {:.3}", gm.mean(), gm.median(), wall.mean());
        let _ = writeln!(log, "# {name}: device {} ({})", gpu.name, gpu.driver);
    }
    // The CPU's fall + pipes on the same start, for scale.
    let pool = host::pool(threads);
    let exec = if threads > 1 { Exec::on(&pool) } else { Exec::serial() };
    let mut cpu = Cpu::new(s, soil_of);
    for _ in 0..warm {
        cpu.tick(exec, s.voxel_m3);
    }
    let mut ms = Acc::default();
    for _ in 0..ticks {
        let a = Instant::now();
        cpu.tick(exec, s.voxel_m3);
        ms.push(a.elapsed().as_secs_f64() * 1e3);
    }
    let _ = writeln!(log, "cpu-fall-pipes-t{threads}\t{:.4}\t{:.4}", ms.mean(), ms.median());
    log.push_str(&kernel_log);
    std::fs::write(out.join("time.txt"), &log)?;
    eprint!("{log}");
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "gpu_water_spike selftest OUT | agree WORLD OUT [ticks=] [every=] [threads=] [list=] | time WORLD OUT [ticks=] [warm=] [threads=]";
    let Some(mode) = args.first() else { bail!(usage) };
    match mode.as_str() {
        "selftest" => {
            let out = std::path::PathBuf::from(args.get(1).context(usage)?);
            std::fs::create_dir_all(&out)?;
            let gpu = Gpu::open(false)?;
            eprintln!("device: {} ({})", gpu.name, gpu.driver);
            let ok = selftest(&gpu, &out)?;
            println!("selftest {}", if ok { "ok" } else { "FAILED" });
        }
        "agree" | "time" => {
            let world = args.get(1).context(usage)?;
            let out = std::path::PathBuf::from(args.get(2).context(usage)?);
            std::fs::create_dir_all(&out)?;
            let s = load_world(world)?;
            // The soil floors' masks, read back from the terrain's floor bits only where the
            // pipes look (the floor row below each sky run): enough for the CPU's `floor_mat`.
            let plane = s.terrain.grid.plane();
            let soil_of = |i: usize| {
                let (y, col) = (i / plane, i % plane);
                s.terrain.soil_floor(col) && y + 1 == s.terrain.sky(col)
            };
            let threads = arg(&args, "threads", 10) as usize;
            if mode == "agree" {
                let gpu = Gpu::open(false)?;
                eprintln!("device: {} ({})", gpu.name, gpu.driver);
                let mut log = String::new();
                let ok = agree(
                    &gpu,
                    &s,
                    &soil_of,
                    arg(&args, "ticks", 1200),
                    arg(&args, "every", 200).max(1),
                    threads,
                    arg(&args, "list", 0) != 0,
                    &mut log,
                )?;
                let _ = writeln!(log, "# ledger exact and mirror whole: {}", if ok { "yes" } else { "NO" });
                let name = if arg(&args, "list", 0) != 0 { "agree-list.txt" } else { "agree.txt" };
                std::fs::write(out.join(name), &log)?;
                eprint!("{log}");
            } else {
                time(&s, &soil_of, &out, arg(&args, "ticks", 400), arg(&args, "warm", 40), threads)?;
            }
        }
        _ => bail!(usage),
    }
    Ok(())
}
