//! **SLEEPING-WATER's probe and cost readout** (`design/7_Research/fidelity-map-2026-10-18.md`
//! §1 (a)): on a generated world, after it settles, how much of the wet water is at rest
//! each substep, and how the water tick's time splits between its phases.
//!
//! The world is built, settled (`World::settle`, capped at `settle=` ticks), then stepped
//! `ticks=` ticks of water alone, phase by phase with a timer on each. Every `sample=`th tick
//! each substep's free water is compared before and after: a wet column is **quiet** when no
//! cell of it moved more than `eps=` cells' worth, and **at rest** when it and its four
//! neighbour columns are quiet. With `sleep=on|off` the run uses that `water.sleep` setting
//! (the default is the config's), and the solver's own asleep/awake counts are printed.
//!
//! `water_sleep_probe [config=FILE.toml] [set=KEY=VALUE ...] [seed=1] [settle=3000]
//! [warm=0] [every=0] [ticks=1200] [sample=10] [threads=8] [eps=1e-9] [sleep=on|off]`
//!
//! `warm=` ticks are stepped after the settle and before anything is timed.
use cubarium_voxel::{World, water};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let file = get("config=").unwrap_or("config/desktop/terrarium-wide.toml");
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers {
        file: Some(doc),
        genome: None,
        sets,
    })?;
    let mut config = p.world;
    config.seed = num("seed=", 1)?;
    match get("sleep=") {
        Some("on") => config.water_sleep.enabled = true,
        Some("off") => config.water_sleep.enabled = false,
        Some(v) => return Err(format!("sleep={v}: on or off")),
        None => {}
    }
    let threads = num("threads=", 8)? as usize;
    let sample = num("sample=", 10)?.max(1);
    let eps: f64 = get("eps=").map_or(Ok(1e-9), |v| v.parse::<f64>().map_err(|e| format!("eps={e}")))?;
    let t0 = std::time::Instant::now();
    let mut world = World::new(config);
    let built = t0.elapsed().as_secs_f64();
    let s = world.settle(num("settle=", 3000)? as u32);
    let c = world.config().clone();
    println!(
        "== {file} seed {}: {}x{}x{} (W x H x D), built {built:.1} s, settle {} ticks converged={} in {:.1} s; sleep={}",
        c.seed,
        c.width,
        c.height,
        c.depth,
        s.ticks,
        s.converged,
        t0.elapsed().as_secs_f64() - built,
        c.water_sleep.enabled
    );
    let warm = num("warm=", 0)?;
    let tw = std::time::Instant::now();
    let every = num("every=", 0)?;
    for k in 0..warm {
        world.step_with(threads);
        if every > 0 && (k + 1) % every == 0 {
            let st = world.water_sleep_stats();
            let v = world.view();
            println!(
                "  t+{:>6}: free {:.4} m3, wet cells {}, aquifer {:.4}, atmosphere {:.4}, rain_in {:.4}, asleep {:.1} % (cum), wakes {} sleeps {}",
                k + 1,
                world.pooled_m3(),
                world.wet_cells(),
                v.aquifer_m3,
                v.atmosphere_m3,
                v.ledger.rain_in,
                100.0 * st.asleep as f64 / st.wet.max(1) as f64,
                st.wakes,
                st.sleeps
            );
        }
    }
    if warm > 0 {
        println!("warmed {warm} more ticks in {:.1} s", tw.elapsed().as_secs_f64());
    }
    let (width, depth) = (c.width as usize, c.depth as usize);
    let plane = width * depth;
    let substeps = c.water_substeps.max(1);
    let sub_dt = cubarium_voxel::DT / substeps as f64;
    let names = ["rain", "evaporate", "infiltrate", "fall", "exchange", "drain", "water_table", "spring", "outlet"];
    let mut ns = [0u128; 9];
    let (mut wet_cols, mut quiet_cols, mut rest_cols, mut samples) = (0u64, 0u64, 0u64, 0u64);
    let mut prev = vec![0.0f64; c.cells()];
    let mut moved = vec![false; plane];
    let ticks = num("ticks=", 1200)?;
    // Per phase (infiltrate, fall, exchange): cells whose change in that phase fell in each
    // decade of size, 1e-12 .. 1 cells.
    let mut phase_moved = [[0u64; 13]; 3];
    // Per class (film: no full cell, pool: a full cell): columns, wet cells, and columns whose
    // largest per-cell change in the substep was within 1e-7, 1e-6, 1e-5, 1e-4, 1e-3 cells.
    let mut class = [[0u64; 7]; 2];
    // Per class: columns whose net change of Σ free in the substep was within each of those.
    let mut csum = [[0u64; 5]; 2];
    // Per column: sampled substeps it was wet, and of those the ones its Σ free moved by more
    // than 1e-4 cells.
    let mut col_wet = vec![0u32; plane];
    let mut col_act = vec![0u32; plane];
    let mut phase_mid = vec![0.0f64; c.cells()];
    let by_phase = |before: &[f64], after: &[f64], hist: &mut [u64; 13], mid: &mut Vec<f64>| {
        for (&a, &b) in before.iter().zip(after) {
            let d = (a - b).abs();
            if d > 0.0 {
                let k = (-d.log10()).floor().clamp(0.0, 12.0) as usize;
                hist[k] += 1;
            }
        }
        mid.copy_from_slice(after);
    };
    let start_residual = world.view().water_residual();
    let t1 = std::time::Instant::now();
    let time = |ns: &mut u128, f: &mut dyn FnMut()| {
        let t = std::time::Instant::now();
        f();
        *ns += t.elapsed().as_nanos();
    };
    for tick in 0..ticks {
        let due = world.water_due();
        water::begin(&mut world);
        time(&mut ns[0], &mut || water::rain(&mut world));
        time(&mut ns[1], &mut || water::evaporate(&mut world));
        let measure = tick % sample == 0;
        for _ in 0..substeps {
            if measure {
                prev.copy_from_slice(world.view().free);
            }
            time(&mut ns[2], &mut || water::infiltrate(&mut world, sub_dt, threads));
            if measure {
                by_phase(&prev, world.view().free, &mut phase_moved[0], &mut phase_mid);
            }
            time(&mut ns[3], &mut || water::fall(&mut world, threads));
            if measure {
                by_phase(&phase_mid.clone(), world.view().free, &mut phase_moved[1], &mut phase_mid);
            }
            if due {
                time(&mut ns[4], &mut || water::exchange(&mut world, threads));
            }
            if measure {
                by_phase(&phase_mid.clone(), world.view().free, &mut phase_moved[2], &mut phase_mid);
            }
            if measure {
                let v = world.view();
                moved.fill(false);
                let mut wet = vec![false; plane];
                let mut pool = vec![false; plane];
                let mut cells = vec![0u32; plane];
                let mut worst = vec![0.0f64; plane];
                let mut dsum = vec![0.0f64; plane];
                for (i, (&a, &b)) in prev.iter().zip(v.free).enumerate() {
                    let col = i % plane;
                    if a > 0.0 || b > 0.0 {
                        wet[col] = true;
                        cells[col] += 1;
                    }
                    if b >= 0.99 {
                        pool[col] = true;
                    }
                    worst[col] = worst[col].max((a - b).abs());
                    dsum[col] += b - a;
                    if (a - b).abs() > eps {
                        moved[col] = true;
                    }
                }
                for col in 0..plane {
                    if wet[col] {
                        col_wet[col] += 1;
                        col_act[col] += u32::from(dsum[col].abs() > 1e-4);
                        let k = usize::from(pool[col]);
                        class[k][0] += 1;
                        class[k][1] += u64::from(cells[col]);
                        for (j, e) in [1e-7, 1e-6, 1e-5, 1e-4, 1e-3].iter().enumerate() {
                            if worst[col] <= *e {
                                class[k][2 + j] += 1;
                            }
                            if dsum[col].abs() <= *e {
                                csum[k][j] += 1;
                            }
                        }
                    }
                }
                for col in 0..plane {
                    if !wet[col] {
                        continue;
                    }
                    wet_cols += 1;
                    if moved[col] {
                        continue;
                    }
                    quiet_cols += 1;
                    let (x, z) = (col % width, col / width);
                    let mut nb = vec![z * width + (x + width - 1) % width, z * width + (x + 1) % width];
                    if z > 0 {
                        nb.push(col - width);
                    }
                    if z + 1 < depth {
                        nb.push(col + width);
                    }
                    if nb.iter().all(|&n| !moved[n]) {
                        rest_cols += 1;
                    }
                }
                samples += 1;
            }
        }
        if due {
            time(&mut ns[5], &mut || water::drain(&mut world, threads));
            time(&mut ns[6], &mut || water::water_table(&mut world, threads));
            time(&mut ns[7], &mut || water::spring(&mut world));
            time(&mut ns[8], &mut || water::outlet(&mut world));
        }
        world.advance_tick();
    }
    let wall = t1.elapsed().as_secs_f64();
    let total: u128 = ns.iter().sum();
    println!(
        "{ticks} ticks in {wall:.1} s wall (incl. sampling); water {:.3} ms/tick",
        total as f64 / 1e6 / ticks as f64
    );
    for (k, n) in names.iter().enumerate() {
        println!(
            "  {n:<12} {:>8.3} ms/tick  {:>5.1} %",
            ns[k] as f64 / 1e6 / ticks as f64,
            100.0 * ns[k] as f64 / total.max(1) as f64
        );
    }
    println!(
        "sampled {samples} substeps: wet columns {:.0}/substep, quiet {:.1} %, at rest (with neighbours) {:.1} % (eps {eps:e} cells)",
        wet_cols as f64 / samples.max(1) as f64,
        100.0 * quiet_cols as f64 / wet_cols.max(1) as f64,
        100.0 * rest_cols as f64 / wet_cols.max(1) as f64
    );
    let st = world.water_sleep_stats();
    println!(
        "solver sleep: asleep {:.1} % of wet-column substeps, wakes {} sleeps {}",
        100.0 * st.asleep as f64 / st.wet.max(1) as f64,
        st.wakes,
        st.sleeps
    );
    println!(
        "solver sleep: looked at {:.1} % of asleep substeps; skipped cells {:.1} % of wet cells",
        100.0 * st.looked as f64 / st.asleep.max(1) as f64,
        100.0 * st.skipped_cells as f64 / st.wet_cells.max(1) as f64
    );
    for (k, name) in ["film columns", "pool columns"].iter().enumerate() {
        let c = class[k];
        let n = c[0].max(1) as f64;
        println!(
            "  {name}: {:.0}/substep, {:.1} wet cells each; per-substep change within 1e-7 {:.1} %, 1e-6 {:.1} %, 1e-5 {:.1} %, 1e-4 {:.1} %, 1e-3 {:.1} %",
            c[0] as f64 / samples.max(1) as f64,
            c[1] as f64 / n,
            100.0 * c[2] as f64 / n,
            100.0 * c[3] as f64 / n,
            100.0 * c[4] as f64 / n,
            100.0 * c[5] as f64 / n,
            100.0 * c[6] as f64 / n
        );
        let d = csum[k];
        println!(
            "      net column change within 1e-7 {:.1} %, 1e-6 {:.1} %, 1e-5 {:.1} %, 1e-4 {:.1} %, 1e-3 {:.1} %",
            100.0 * d[0] as f64 / n,
            100.0 * d[1] as f64 / n,
            100.0 * d[2] as f64 / n,
            100.0 * d[3] as f64 / n,
            100.0 * d[4] as f64 / n
        );
    }
    {
        let mut h = [0u64; 6];
        let mut by_row = vec![[0u64; 2]; depth];
        for col in 0..plane {
            if col_wet[col] * 2 < samples as u32 {
                continue;
            }
            let f = col_act[col] as f64 / col_wet[col] as f64;
            let k = if f == 0.0 { 0 } else if f < 0.01 { 1 } else if f < 0.05 { 2 } else if f < 0.2 { 3 } else if f < 0.5 { 4 } else { 5 };
            h[k] += 1;
            by_row[col / width][0] += 1;
            by_row[col / width][1] += u64::from(f >= 0.05);
        }
        println!("  columns wet most of the run, by share of substeps their water moved > 1e-4: 0: {} | <1%: {} | 1-5%: {} | 5-20%: {} | 20-50%: {} | >50%: {}", h[0], h[1], h[2], h[3], h[4], h[5]);
        let mut by_x = vec![[0u64; 2]; width / 32];
        for col in 0..plane {
            if col_wet[col] * 2 < samples as u32 {
                continue;
            }
            let f = col_act[col] as f64 / col_wet[col] as f64;
            by_x[(col % width) / 32][0] += 1;
            by_x[(col % width) / 32][1] += u64::from(f >= 0.05);
        }
        println!("  by x (32-column bands): {}", by_x.iter().enumerate().filter(|(_, b)| b[0] > 0).map(|(i, b)| format!("{}:{}/{}", i * 32, b[1], b[0])).collect::<Vec<_>>().join(" "));
        let _ = by_row;
    }
    for (k, name) in ["infiltrate", "fall", "exchange"].iter().enumerate() {
        let h = phase_moved[k];
        let line: Vec<String> = (0..13).map(|d| format!("1e-{}:{:.0}", d + 1, h[d] as f64 / samples.max(1) as f64)).collect();
        println!("  {name:<10} cells changed per substep by size (<=1e-0 .. ): {}", line.join(" "));
    }
    let v = world.view();
    println!(
        "residual {:.3e} m3 (start {start_residual:.3e}); free {:.4} m3, wet cells {}, aquifer {:.4}, atmosphere {:.4}",
        v.water_residual(),
        world.pooled_m3(),
        world.wet_cells(),
        v.aquifer_m3,
        v.atmosphere_m3
    );
    Ok(())
}
