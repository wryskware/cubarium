//! **LAKE-SLEEP's probe**: which water terms keep a lake's columns awake.
//!
//! The world is built and warmed (`warm=` ticks) or loaded (`load=FILE`, written by an earlier
//! `save=FILE`), stepped `pre=` ticks so the sleep cache (never saved) comes back, then stepped
//! `ticks=` ticks phase by phase. Every phase's change to each column's water is taken apart
//! over the **pool columns** (a column holding a full cell): how many it changed by more than
//! `eps=` cells, and how unevenly — over every face between two pool columns, the difference of
//! the two columns' changes, which is the head difference that phase alone puts across the face
//! (a drive above `Config::free_flow_deadband`, `1e-4` cells by default, drives the pipes). Then the lake faces' surface
//! differences after the tick, the solver's sleep counts, and the water step's time.
//!
//! `lake_sleep_probe [config=FILE.toml] [set=KEY=VALUE ...] [seed=1] [warm=18000] [save=FILE]
//! [load=FILE] [pre=400] [ticks=400] [threads=8] [eps=1e-6] [sleep=on|off]`
use cubarium_voxel::{World, water};

fn c_voxel(w: &World) -> f64 {
    w.config().voxel_m
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let threads = num("threads=", 8)? as usize;
    let eps: f64 = get("eps=").map_or(Ok(1e-6), |v| v.parse::<f64>().map_err(|e| format!("eps={e}")))?;
    let t0 = std::time::Instant::now();
    let mut world = if let Some(path) = get("load=") {
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        World::load(&bytes).map_err(|e| format!("{path}: {e}"))?
    } else {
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
        let mut w = World::new(config);
        for _ in 0..num("warm=", 18000)? {
            w.step_with(threads);
        }
        if let Some(path) = get("save=") {
            std::fs::write(path, cubarium_voxel::savefile::compress(&w.save())).map_err(|e| format!("{path}: {e}"))?;
            println!("saved {path} at tick {}", w.view().tick);
        }
        w
    };
    let mut sleep = world.config().water_sleep;
    match get("sleep=") {
        Some("on") => sleep.enabled = true,
        Some("off") => sleep.enabled = false,
        Some(v) => return Err(format!("sleep={v}: on or off")),
        None => {}
    }
    let float = |key: &str, d: f64| get(key).map_or(Ok(d), |v| v.parse::<f64>().map_err(|e| format!("{key}{e}")));
    sleep.still_head_cells = float("still_head=", sleep.still_head_cells)?;
    sleep.still_speed_m_per_s = float("still_speed=", sleep.still_speed_m_per_s)?;
    sleep.pool_wake_cells = float("pool_wake=", sleep.pool_wake_cells)?;
    sleep.wake_factor = float("wake=", sleep.wake_factor)?;
    sleep.rest_substeps = num("rest=", u64::from(sleep.rest_substeps))? as u32;
    world.set_water_sleep(sleep);
    let c = world.config().clone();
    println!(
        "   still head {:e} cells, still speed {:e} m/s, wake x{}, pool wake {:e} cells",
        sleep.still_head_cells, sleep.still_speed_m_per_s, sleep.wake_factor, sleep.pool_wake_cells
    );
    println!(
        "== {}x{}x{} tick {} ready in {:.1} s; sleep {} (eps {:e}, rest {})",
        c.width,
        c.height,
        c.depth,
        world.view().tick,
        t0.elapsed().as_secs_f64(),
        sleep.enabled,
        sleep.eps,
        sleep.rest_substeps
    );
    for _ in 0..num("pre=", 400)? {
        world.step_with(threads);
    }
    // `timed=` ticks of the plain step, timed whole: the cost a run sees.
    let timed = num("timed=", 0)?;
    if timed > 0 {
        let st0 = world.water_sleep_stats();
        let r0 = world.view().water_residual();
        let t = std::time::Instant::now();
        for _ in 0..timed {
            world.step_with(threads);
        }
        let ms = t.elapsed().as_secs_f64() * 1e3 / timed as f64;
        let st = world.water_sleep_stats();
        println!(
            "timed {timed} ticks: water step {ms:.3} ms/tick; asleep {:.1} % of wet-column substeps; residual {:.3e} -> {:.3e} m3",
            100.0 * (st.asleep - st0.asleep) as f64 / (st.wet - st0.wet).max(1) as f64,
            r0,
            world.view().water_residual()
        );
    }
    let (width, depth, height) = (c.width as usize, c.depth as usize, c.height as usize);
    let plane = width * depth;
    let substeps = c.water_substeps.max(1);
    let sub_dt = cubarium_voxel::DT / substeps as f64;
    let sig = |w: &World, out: &mut Vec<f64>| {
        let f = w.view().free;
        out.clear();
        out.resize(plane, 0.0);
        for y in 0..height {
            let row = &f[y * plane..(y + 1) * plane];
            for (o, &v) in out.iter_mut().zip(row) {
                *o += v;
            }
        }
    };
    // Pool columns and their surfaces: the highest full cell's row + 1 + that cell's fill.
    let pools = |w: &World| -> Vec<Option<f64>> {
        let f = w.view().free;
        (0..plane)
            .map(|col| {
                let top = (0..height).rev().find(|&y| f[y * plane + col] >= 0.99)?;
                Some(if top + 1 < height { (top + 1) as f64 + f[(top + 1) * plane + col] } else { height as f64 })
            })
            .collect()
    };
    let faces: Vec<(usize, usize)> = (0..plane)
        .flat_map(|col| {
            let (x, z) = (col % width, col / width);
            let e = z * width + (x + 1) % width;
            let mut v = vec![(col, e)];
            if z + 1 < depth {
                v.push((col, col + width));
            }
            v
        })
        .collect();
    const PHASES: [&str; 9] = ["rain", "evaporate", "infiltrate", "fall", "exchange", "drain", "water_table", "spring", "outlet"];
    // Per phase: pool-column changes > eps; pool faces whose change difference > 1e-7, 1e-6,
    // 1e-5; the sum of |difference| over pool faces; pool-column samples; pool-face samples;
    // the net change over pool columns.
    #[derive(Clone, Copy, Default)]
    struct Acc {
        drift: u64,
        cols: u64,
        d7: u64,
        d6: u64,
        d5: u64,
        dsum: f64,
        faces: u64,
        net: f64,
        abs: f64,
    }
    let mut acc = [Acc::default(); 9];
    let (mut before, mut after) = (Vec::new(), Vec::new());
    let ticks = num("ticks=", 400)?;
    let st0 = world.water_sleep_stats();
    let mut ns = [0u128; 9];
    let mut lvl = [0u64; 6];
    let mut lvl_faces = 0u64;
    let r0 = world.view().water_residual();
    let (mut slept, mut flips, mut was) = (vec![0u32; plane], vec![0u32; plane], vec![false; plane]);
    for _ in 0..ticks {
        let pool = pools(&world);
        let pool_faces: Vec<(usize, usize)> = faces.iter().copied().filter(|&(a, b)| pool[a].is_some() && pool[b].is_some()).collect();
        let pool_cols: Vec<usize> = (0..plane).filter(|&c| pool[c].is_some()).collect();
        let mut run = |world: &mut World, k: usize, f: &mut dyn FnMut(&mut World)| {
            sig(world, &mut before);
            let t = std::time::Instant::now();
            f(world);
            ns[k] += t.elapsed().as_nanos();
            sig(world, &mut after);
            let a = &mut acc[k];
            for &col in &pool_cols {
                let d = after[col] - before[col];
                a.cols += 1;
                a.drift += u64::from(d.abs() > eps);
                a.net += d;
                a.abs += d.abs();
            }
            for &(p, q) in &pool_faces {
                let dd = ((after[p] - before[p]) - (after[q] - before[q])).abs();
                a.faces += 1;
                a.d7 += u64::from(dd > 1e-7);
                a.d6 += u64::from(dd > 1e-6);
                a.d5 += u64::from(dd > 1e-5);
                a.dsum += dd;
            }
        };
        let due = world.water_due();
        water::begin(&mut world);
        run(&mut world, 0, &mut |w| water::rain(w));
        run(&mut world, 1, &mut |w| water::evaporate(w));
        for _ in 0..substeps {
            run(&mut world, 2, &mut |w| water::infiltrate(w, sub_dt, threads));
            run(&mut world, 3, &mut |w| water::fall(w, threads));
            if due {
                run(&mut world, 4, &mut |w| water::exchange(w, threads));
            }
        }
        if due {
            run(&mut world, 5, &mut |w| water::drain(w, threads));
            run(&mut world, 6, &mut |w| water::water_table(w, threads));
            run(&mut world, 7, &mut |w| water::spring(w));
            run(&mut world, 8, &mut |w| water::outlet(w));
        }
        world.advance_tick();
        for col in 0..plane {
            let a = world.water_column_asleep(col);
            slept[col] += u32::from(a);
            flips[col] += u32::from(a != was[col]);
            was[col] = a;
        }
        let pool = pools(&world);
        for &(a, b) in &faces {
            if let (Some(ea), Some(eb)) = (pool[a], pool[b]) {
                let d = (ea - eb).abs();
                lvl_faces += 1;
                for (j, t) in [1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2].iter().enumerate() {
                    lvl[j] += u64::from(d > *t);
                }
            }
        }
    }
    println!("per phase over pool columns (Δ = the phase's change to a column's water, cells):");
    for (k, n) in PHASES.iter().enumerate() {
        let a = acc[k];
        if a.cols == 0 {
            continue;
        }
        let per = |v: u64, of: u64| 100.0 * v as f64 / of.max(1) as f64;
        println!(
            "  {n:<11} {:>7.3} ms/tick | cols |Δ|>eps {:>5.1} %, mean |Δ| {:.1e}, net/col {:+.1e} | faces |Δa-Δb| >1e-7 {:>5.1} % >1e-6 {:>5.1} % >1e-5 {:>5.1} %, mean {:.1e}",
            ns[k] as f64 / 1e6 / ticks as f64,
            per(a.drift, a.cols),
            a.abs / a.cols as f64,
            a.net / a.cols as f64,
            per(a.d7, a.faces),
            per(a.d6, a.faces),
            per(a.d5, a.faces),
            a.dsum / a.faces.max(1) as f64
        );
    }
    let total: u128 = ns.iter().sum();
    let pool_n = pools(&world).iter().filter(|p| p.is_some()).count();
    println!(
        "water {:.3} ms/tick over {ticks} ticks; pool columns {pool_n}; lake faces |Δη| after a tick > 1e-7 {:.1} % 1e-6 {:.1} % 1e-5 {:.1} % 1e-4 {:.1} % 1e-3 {:.1} % 1e-2 {:.1} % (of {})",
        total as f64 / 1e6 / ticks as f64,
        100.0 * lvl[0] as f64 / lvl_faces.max(1) as f64,
        100.0 * lvl[1] as f64 / lvl_faces.max(1) as f64,
        100.0 * lvl[2] as f64 / lvl_faces.max(1) as f64,
        100.0 * lvl[3] as f64 / lvl_faces.max(1) as f64,
        100.0 * lvl[4] as f64 / lvl_faces.max(1) as f64,
        100.0 * lvl[5] as f64 / lvl_faces.max(1) as f64,
        lvl_faces / ticks.max(1)
    );
    {
        // Per pool column at the end: its steepest face (surface difference to a pool
        // neighbour) and its fastest face (|q| / depth, the shallower side's), and how many
        // columns are asleep.
        let pool = pools(&world);
        let (qx, qz, sky) = world.pipe_faces();
        let f = world.view().free;
        let depth_m = |c: usize| -> f64 {
            let b = sky.get(c).copied().unwrap_or(height as u32) as usize;
            pool[c].map_or(0.0, |e| (e - b as f64).max(0.0) * c_voxel(&world))
        };
        let _ = f;
        let (mut head, mut speed) = (Vec::new(), Vec::new());
        let mut asleep = 0usize;
        for col in 0..plane {
            let Some(e) = pool[col] else { continue };
            asleep += usize::from(world.water_column_asleep(col));
            let (x, z) = (col % width, col / width);
            let mut nb = vec![(z * width + (x + 1) % width, qx.get(col).copied().unwrap_or(0.0)), (z * width + (x + width - 1) % width, qx.get(z * width + (x + width - 1) % width).copied().unwrap_or(0.0))];
            if z + 1 < depth {
                nb.push((col + width, qz.get(col).copied().unwrap_or(0.0)));
            }
            if z > 0 {
                nb.push((col - width, qz.get(col - width).copied().unwrap_or(0.0)));
            }
            let (mut h, mut s) = (0.0f64, 0.0f64);
            for (n, q) in nb {
                if let Some(en) = pool[n] {
                    h = h.max((e - en).abs());
                }
                let d = depth_m(col).min(depth_m(n)).max(depth_m(col));
                if d > 0.0 {
                    s = s.max(q.abs() / d);
                }
            }
            head.push(h);
            speed.push(s);
        }
        let pct = |v: &mut Vec<f64>, q: f64| {
            v.sort_by(f64::total_cmp);
            v.get(((v.len() as f64 * q) as usize).min(v.len().saturating_sub(1))).copied().unwrap_or(0.0)
        };
        let share = |v: &[f64], t: f64| 100.0 * v.iter().filter(|&&x| x <= t).count() as f64 / v.len().max(1) as f64;
        println!(
            "pool columns {}: asleep now {}; steepest face |dη| cells p50 {:.1e} p75 {:.1e} p90 {:.1e} p99 {:.1e}, <=1e-4 {:.1} %, <=1e-3 {:.1} %; fastest face m/s p50 {:.1e} p75 {:.1e} p90 {:.1e} p99 {:.1e}, <=1e-3 {:.1} %, <=1e-2 {:.1} %",
            head.len(),
            asleep,
            pct(&mut head, 0.5),
            pct(&mut head, 0.75),
            pct(&mut head, 0.9),
            pct(&mut head, 0.99),
            share(&head, 1e-4),
            share(&head, 1e-3),
            pct(&mut speed, 0.5),
            pct(&mut speed, 0.75),
            pct(&mut speed, 0.9),
            pct(&mut speed, 0.99),
            share(&speed, 1e-3),
            share(&speed, 1e-2),
        );
    }
    if get("map=").is_some() {
        // Blocks of 8 x 8 columns over the pool columns: asleep share of tick ends (0-9, '.'
        // none asleep, ' ' no pool) and sleep flips per pool column per 100 ticks (0-9, capped).
        let pool = pools(&world);
        let (bw, bd) = (width.div_ceil(8), depth.div_ceil(8));
        let (mut a, mut fl, mut n) = (vec![0u64; bw * bd], vec![0u64; bw * bd], vec![0u64; bw * bd]);
        for col in 0..plane {
            if pool[col].is_none() {
                continue;
            }
            let k = (col / width / 8) * bw + (col % width) / 8;
            a[k] += u64::from(slept[col]);
            fl[k] += u64::from(flips[col]);
            n[k] += 1;
        }
        let x0 = (0..bw).find(|&x| (0..bd).any(|z| n[z * bw + x] > 0)).unwrap_or(0);
        let x1 = (0..bw).rev().find(|&x| (0..bd).any(|z| n[z * bw + x] > 0)).unwrap_or(0);
        println!("asleep share by 8x8 block (x {}..{}), | flips per column per 100 ticks:", x0 * 8, x1 * 8 + 7);
        for z in (0..bd).rev() {
            let row: String = (x0..=x1)
                .map(|x| {
                    let k = z * bw + x;
                    if n[k] == 0 { ' ' } else {
                        let f = a[k] as f64 / (n[k] * ticks) as f64;
                        if f == 0.0 { '.' } else { char::from(b'0' + ((f * 10.0) as u8).min(9)) }
                    }
                })
                .collect();
            let row2: String = (x0..=x1)
                .map(|x| {
                    let k = z * bw + x;
                    if n[k] == 0 { ' ' } else { char::from(b'0' + ((fl[k] as f64 * 100.0 / (n[k] * ticks) as f64) as u8).min(9)) }
                })
                .collect();
            println!("  {row} | {row2}");
        }
        if let Some((x, _, z)) = world.view().spring {
            println!("  spring at x {x} z {z}");
        }
    }
    let st = world.water_sleep_stats();
    let wet = (st.wet - st0.wet).max(1) as f64;
    let meas = (st.measured - st0.measured).max(1) as f64;
    println!(
        "sleep: asleep {:.1} % of wet-column substeps; awake moved {:.1} %, loose {:.1} %; wakes {} (drift {}, push {}), sleeps {}; looked {:.1} % of asleep; skipped cells {:.1} %",
        100.0 * (st.asleep - st0.asleep) as f64 / wet,
        100.0 * (st.moved - st0.moved) as f64 / meas,
        100.0 * (st.loose - st0.loose) as f64 / meas,
        st.wakes - st0.wakes,
        st.drift_wakes - st0.drift_wakes,
        st.push_wakes - st0.push_wakes,
        st.sleeps - st0.sleeps,
        100.0 * (st.looked - st0.looked) as f64 / (st.asleep - st0.asleep).max(1) as f64,
        100.0 * (st.skipped_cells - st0.skipped_cells) as f64 / (st.wet_cells - st0.wet_cells).max(1) as f64,
    );
    println!(
        "pools: {} builds, {:.0} members shared per substep, {} woken by the share",
        st.pool_builds - st0.pool_builds,
        (st.pooled - st0.pooled) as f64 / (st.substeps - st0.substeps).max(1) as f64,
        st.pool_wakes - st0.pool_wakes
    );
    let v = world.view();
    println!("residual {:.3e} m3 (start of the measure {r0:.3e}); free {:.4} m3; wet cells {}", v.water_residual(), world.pooled_m3(), world.wet_cells());
    Ok(())
}
