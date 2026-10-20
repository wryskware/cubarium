//! **SLEEPING-WATER's equality probe**: one settled world, cloned, stepped side by side with
//! the sleeping columns off (A) and on (B), water alone. Every `every=` ticks: each world's
//! free water, wet cells, aquifer, conservation residual and pool levels, B's asleep share,
//! wakes and sleeps, and where the two differ most.
//!
//! A **pool column** is one whose lowest wet run is at least two cells deep; its level is the
//! surface of that run (`y + free` of its top cell). `shower=TICK:M3` drops a rain pulse of
//! that volume on both worlds at that tick after the split (`Command::RainPulse`).
//!
//! `water_sleep_pair [config=FILE.toml] [set=KEY=VALUE ...] [seed=1] [settle=3000] [warm=0]
//! [ticks=12000] [every=600] [threads=8] [shower=TICK:M3]`
use cubarium_voxel::{Command, World};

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
    // The B arm sleeps whatever the config ships (sleep ships off): the config gives the
    // sleep knobs, the pair decides who sleeps.
    let on = cubarium_voxel::WaterSleep { enabled: true, ..config.water_sleep };
    let off = cubarium_voxel::WaterSleep { enabled: false, ..on };
    config.water_sleep = off;
    let threads = num("threads=", 8)? as usize;
    let shower: Option<(u64, f64)> = match get("shower=") {
        Some(v) => {
            let (t, m) = v.split_once(':').ok_or("shower=TICK:M3")?;
            Some((t.parse().map_err(|e| format!("shower tick: {e}"))?, m.parse().map_err(|e| format!("shower m3: {e}"))?))
        }
        None => None,
    };
    let t0 = std::time::Instant::now();
    let mut a = World::new(config);
    let s = a.settle(num("settle=", 3000)? as u32);
    for _ in 0..num("warm=", 0)? {
        a.step_with(threads);
    }
    let mut b = a.clone();
    // `b=sleep` (the default): B sleeps. `b=control`: B stays awake and gets a 1e-12-cell
    // nudge in one pool cell, so |A-B| shows how far two awake runs drift apart on their own.
    let mode = get("b=").unwrap_or("sleep");
    let mut on = on;
    if let Some(e) = get("eps=") {
        on.eps = e.parse().map_err(|e| format!("eps: {e}"))?;
    }
    if let Some(r) = get("rest=") {
        on.rest_substeps = r.parse().map_err(|e| format!("rest: {e}"))?;
    }
    if let Some(d) = get("deadband=") {
        let d: f64 = d.parse().map_err(|e| format!("deadband: {e}"))?;
        a.set_free_flow_deadband(d);
        b.set_free_flow_deadband(d);
    }
    match mode {
        "sleep" => b.set_water_sleep(on),
        "control" => {
            let v = b.view();
            let i = v.free.iter().position(|&f| f > 0.3 && f < 0.9).ok_or("no pool cell to nudge")?;
            let (plane, w) = (v.config.width as usize * v.config.depth as usize, v.config.width as usize);
            let (y, col) = (i / plane, i % plane);
            let vol = 1e-12 * v.config.voxel_volume();
            b.apply(Command::AddWater { x: (col % w) as i64, y: y as u32, z: (col / w) as u32, volume_m3: vol });
            println!("control: B awake, nudged by 1e-12 cell at ({}, {y}, {})", col % w, col / w);
        }
        m => return Err(format!("b={m}: sleep or control")),
    }
    let c = a.config().clone();
    println!(
        "== {file} seed {}: {}x{}x{}, settle {} ticks (converged {}), split after {:.1} s; B: eps {:e} rest {} substeps",
        c.seed,
        c.width,
        c.height,
        c.depth,
        s.ticks,
        s.converged,
        t0.elapsed().as_secs_f64(),
        on.eps,
        on.rest_substeps
    );
    let plane = c.width as usize * c.depth as usize;
    let height = c.height as usize;
    let (mut ta, mut tb) = (0.0f64, 0.0f64);
    let ticks = num("ticks=", 12000)?;
    let every = num("every=", 600)?.max(1);
    let mut last = b.water_sleep_stats();
    for k in 1..=ticks {
        if let Some((at, m3)) = shower
            && k == at
        {
            a.apply(Command::RainPulse { volume_m3: m3 });
            b.apply(Command::RainPulse { volume_m3: m3 });
            println!("  t+{k}: shower of {m3} m3 on both");
        }
        let t = std::time::Instant::now();
        a.step_with(threads);
        ta += t.elapsed().as_secs_f64();
        let t = std::time::Instant::now();
        b.step_with(threads);
        tb += t.elapsed().as_secs_f64();
        if k % every == 0 || k == ticks {
            let (va, vb) = (a.view(), b.view());
            let col_sum = |free: &[f64], col: usize| (0..height).map(|y| free[y * plane + col]).sum::<f64>();
            let level = |free: &[f64], col: usize| -> Option<f64> {
                let mut y = 0;
                while y < height && free[y * plane + col] <= 0.0 {
                    y += 1;
                }
                let start = y;
                while y + 1 < height && free[(y + 1) * plane + col] > 0.0 {
                    y += 1;
                }
                (y < height && y > start).then(|| y as f64 + free[y * plane + col])
            };
            let (mut worst, mut at, mut differ) = (0.0f64, 0usize, 0usize);
            let mut diffs: Vec<f64> = Vec::new();
            let (mut lvl_worst, mut pools_a, mut pools_b, mut lvl_sum_a, mut lvl_sum_b, mut both) = (0.0f64, 0, 0, 0.0, 0.0, 0);
            for col in 0..plane {
                let (sa, sb) = (col_sum(va.free, col), col_sum(vb.free, col));
                let d = (sa - sb).abs();
                if sa > 0.0 || sb > 0.0 {
                    diffs.push(d);
                }
                if d > worst {
                    worst = d;
                    at = col;
                }
                if d > 0.01 {
                    differ += 1;
                }
                let (la, lb) = (level(va.free, col), level(vb.free, col));
                pools_a += usize::from(la.is_some());
                pools_b += usize::from(lb.is_some());
                if let (Some(la), Some(lb)) = (la, lb) {
                    lvl_worst = lvl_worst.max((la - lb).abs());
                    lvl_sum_a += la;
                    lvl_sum_b += lb;
                    both += 1;
                }
            }
            diffs.sort_by(f64::total_cmp);
            let pct = |q: f64| diffs.get(((diffs.len() as f64 * q) as usize).min(diffs.len().saturating_sub(1))).copied().unwrap_or(0.0);
            println!(
                "    column water |A-B| over {} wet columns: mean {:.2e}, median {:.2e}, p90 {:.2e}, p99 {:.2e}, max {:.3} cells",
                diffs.len(),
                diffs.iter().sum::<f64>() / diffs.len().max(1) as f64,
                pct(0.5),
                pct(0.9),
                pct(0.99),
                worst
            );
            let st = b.water_sleep_stats();
            let wet = st.wet - last.wet;
            let meas = (st.measured - last.measured).max(1) as f64;
            println!(
                "    B awake-column substeps {:.0}/substep: moved by the exchange {:.1} %, loose {:.1} %; wakes by drift {}, by push {}",
                meas / (every * u64::from(c.water_substeps)) as f64,
                100.0 * (st.moved - last.moved) as f64 / meas,
                100.0 * (st.loose - last.loose) as f64 / meas,
                st.drift_wakes - last.drift_wakes,
                st.push_wakes - last.push_wakes
            );
            println!(
                "  t+{k:>6}: A free {:.4} wet {} aq {:.4} res {:.2e} | B free {:.4} wet {} aq {:.4} res {:.2e} | asleep {:.1} % wakes {} sleeps {} | pools A {pools_a} B {pools_b}, mean level A {:.4} B {:.4}, worst {:.4} cells | columns off by >0.01 cell {differ}, worst {worst:.4} at ({}, {}) | ms/tick A {:.2} B {:.2}",
                a.pooled_m3(),
                a.wet_cells(),
                va.aquifer_m3,
                va.water_residual(),
                b.pooled_m3(),
                b.wet_cells(),
                vb.aquifer_m3,
                vb.water_residual(),
                100.0 * (st.asleep - last.asleep) as f64 / wet.max(1) as f64,
                st.wakes - last.wakes,
                st.sleeps - last.sleeps,
                lvl_sum_a / both.max(1) as f64,
                lvl_sum_b / both.max(1) as f64,
                lvl_worst,
                at % c.width as usize,
                at / c.width as usize,
                1e3 * ta / every as f64,
                1e3 * tb / every as f64,
            );
            last = st;
            ta = 0.0;
            tb = 0.0;
        }
    }
    Ok(())
}
