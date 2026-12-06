//! `load_hold_probe` (LOAD-HOLD): **a world opened on the hosted path, from the load to its
//! first picture, with and without the app's view hold.** As the app opens a save: a session
//! placed as `CubariumSession` places it, running (the shell resumes a loaded world), the
//! renderer `WorldRenderer::start` makes (core only), frames taken about every 8 ms. With
//! `--hold` the session is held (`Session::set_view_hold`) from before the load until the first
//! free frame of the new world is taken, as the shell holds it until its loading screen comes
//! down on that frame. Prints one JSON line: seconds from the load sent to the world installed
//! and to the first free frame, the ticks stepped and the loop's step time by then, the CPU
//! the process and the sim's threads used meanwhile, and that the world ticks once released.
//!
//! ```text
//! cargo run --release -p cubarium --features rtx --example load_hold_probe -- \
//!     --save DIR [--hold] [--config config/desktop/terrarium.toml] [--root REPO] \
//!     [--width 2560 --height 1440] [--json OUT.json]
//! ```
//! A cold driver cache without touching the user's: `CUBARIUM_PIPELINE_CACHE=<empty dir>` and
//! `__GL_SHADER_DISK_CACHE_PATH=<empty dir>`.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Result, bail, ensure};
use clap::Parser;
use cubarium::sink::gpu::voxel::hosted::{Hosted, HostedOptions};
use cubarium_session::{LoopStage, Session, SessionOptions};

#[derive(Parser)]
struct Args {
    #[arg(long)]
    save: PathBuf,
    /// Hold the world from before the load until its first free frame.
    #[arg(long)]
    hold: bool,
    #[arg(long, default_value = "config/desktop/terrarium.toml")]
    config: PathBuf,
    #[arg(long, default_value = ".")]
    root: PathBuf,
    #[arg(long, default_value_t = 2560)]
    width: u32,
    #[arg(long, default_value_t = 1440)]
    height: u32,
    /// Give up on the first frame after this long.
    #[arg(long, default_value_t = 240.0)]
    limit_s: f64,
    #[arg(long)]
    json: Option<PathBuf>,
}

/// CPU ms each thread name has used (`/proc/self/task/*/schedstat`), trailing digits dropped.
fn cpu_by_name() -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else { return out };
    for t in dir.flatten() {
        let name = std::fs::read_to_string(t.path().join("comm")).unwrap_or_default().trim().to_string();
        let ss = std::fs::read_to_string(t.path().join("schedstat")).unwrap_or_default();
        if let Some(ns) = ss.split_whitespace().next().and_then(|x| x.parse::<f64>().ok()) {
            *out.entry(name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-').to_string()).or_default() += ns / 1e6;
        }
    }
    out
}

/// The process's own CPU ms (user + system), all threads, those exited included.
fn cpu_process_ms() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = stat.rsplit(')').next().unwrap_or("");
    let f: Vec<&str> = after.split_whitespace().collect();
    // utime and stime are fields 14 and 15; after the ")" (field 3 first) the 12th and 13th.
    let field = |i: usize| f.get(i).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
    (field(11) + field(12)) * 1000.0 / 100.0
}

fn load_avg() -> String {
    std::fs::read_to_string("/proc/loadavg").unwrap_or_default().split_whitespace().take(3).collect::<Vec<_>>().join(" ")
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    let size = (args.width, args.height);
    cubarium_gpu::wgpu_backend::allow_ray_queries(cfg!(feature = "rtx"));
    let reserve = cubarium::sink::gpu::voxel::WORKER_RESERVE;
    let load_before = load_avg();
    let host = Hosted::new(HostedOptions { config: args.config.clone(), root: args.root.clone(), screen: size, fps: 60.0, highlight_mix: 0.4 })?;
    host.warm_pipelines();
    host.set_core_only(true);
    host.free_set_size(size);
    let placement = cubarium_session::HostedCpus::current(reserve);
    let session = Session::with_placement(SessionOptions { worker_reserve: reserve, feed: false, ..SessionOptions::default() }, placement);
    session.set_hook(Some(host.hook()));
    if args.hold {
        session.set_view_hold(true);
    }
    let (cpu0, threads0) = (cpu_process_ms(), cpu_by_name());
    let started = Instant::now();
    session.load(&args.save);
    let mut installed = None;
    let mut first = None;
    while first.is_none() {
        if let Some(e) = host.error() {
            bail!("the renderer failed: {e}");
        }
        let st = session.status();
        if let Some(e) = &st.last_error {
            bail!("the load failed: {e}");
        }
        if installed.is_none() && st.running && st.generation >= 1 {
            installed = Some((started.elapsed().as_secs_f64(), st.tick));
        }
        while let Some(f) = host.take_frame() {
            if f.free && !f.rgba.is_empty() && first.is_none() {
                first = Some(started.elapsed().as_secs_f64());
            }
        }
        ensure!(started.elapsed().as_secs_f64() < args.limit_s, "no free frame in {} s", args.limit_s);
        std::thread::sleep(Duration::from_millis(8));
    }
    let at_frame = session.status();
    let step_ms = session.loop_stages().get(LoopStage::Step) as f64 / 1e6;
    let (cpu1, threads1) = (cpu_process_ms(), cpu_by_name());
    let load_during = load_avg();
    if args.hold {
        session.set_view_hold(false);
    }
    let released = Instant::now();
    while session.status().tick <= at_frame.tick && released.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let after = session.status();
    let mut threads = serde_json::Map::new();
    for (k, v) in &threads1 {
        let d = v - threads0.get(k).copied().unwrap_or(0.0);
        if d >= 100.0 {
            threads.insert(k.clone(), serde_json::json!(d.round()));
        }
    }
    let (installed_s, loaded_tick) = installed.unwrap_or((f64::NAN, 0));
    let out = serde_json::json!({
        "hold": args.hold,
        "installed_s": installed_s,
        "first_frame_s": first,
        "loaded_tick": loaded_tick,
        "tick_at_first_frame": at_frame.tick,
        "ticks_stepped_by_first_frame": at_frame.stepped,
        "step_ms_by_first_frame": step_ms.round(),
        "cpu_ms_open_to_frame": (cpu1 - cpu0).round(),
        "thread_cpu_ms_open_to_frame": threads,
        "ticks_within_10s_of_release": after.tick.saturating_sub(at_frame.tick),
        "paused": after.paused,
        "speed": after.speed,
        "load_before": load_before,
        "load_at_frame": load_during,
    });
    println!("LOAD-HOLD {out}");
    if let Some(p) = &args.json {
        std::fs::write(p, serde_json::to_string_pretty(&out)?)?;
    }
    session.set_hook(None);
    session.close();
    drop(host);
    Ok(())
}
