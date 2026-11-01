//! `hosted_vram` (RF-VRAM): **where the hosted app's video memory goes**, headless. The real
//! hosted path runs a saved world as `hosted_capture` does ([`live`]); a sampler thread reads the
//! shared device's allocator report every millisecond, so the peak and what held it are caught,
//! not only the steady state. Phases: the install, the first free frame, `--settle` seconds at
//! the first size, then each `--resize` size in turn (`--hold` seconds each).
//!
//! ```text
//! cargo run --release -p cubarium --features rtx --example hosted_vram -- \
//!     --save DIR [--width 3840 --height 2160] [--resize 2560x1440,3840x2160] [--settle 20] \
//!     [--hold 10] [--out report.json] [--top 40]
//! ```
//!
//! Prints, per phase, the allocator's live and reserved bytes and its allocations by label
//! (count, bytes), largest first; then the peak and the labels held at it. `--out` writes the
//! same as JSON. It uses only the hosted API main had before RF-SWITCH and the shared device
//! ([`cubarium::sink::gpu::voxel::warm::shared_gpu`]), so it builds on either side.
#[path = "hosted_capture/live.rs"]
mod live;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use cubarium_voxel::World;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::Flora;
use live::Live;
use serde_json::json;

#[derive(Parser)]
#[command(about = "The hosted app's video memory by label, its peak and what held it")]
struct Args {
    #[arg(long, default_value = "config/desktop/terrarium-wide.toml")]
    config: PathBuf,
    #[arg(long)]
    save: PathBuf,
    #[arg(long, default_value_t = 3840)]
    width: u32,
    #[arg(long, default_value_t = 2160)]
    height: u32,
    /// Sizes to switch to after the settle, in order (`WxH`).
    #[arg(long, value_delimiter = ',')]
    resize: Vec<String>,
    #[arg(long, default_value_t = 20.0)]
    settle: f64,
    #[arg(long, default_value_t = 10.0)]
    hold: f64,
    #[arg(long, default_value_t = 40)]
    top: usize,
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long)]
    no_warm: bool,
    /// Seconds of the world running (speed 1, a downpour, the camera orbiting 12 degrees a
    /// second) after the resizes; prints each label's largest reading over them.
    #[arg(long, default_value_t = 0.0)]
    run: f64,
    /// The fine models on, as the app's Settings default has them (`FINE_DEFAULT`).
    #[arg(long)]
    fine: bool,
}

fn load(dir: &Path) -> Result<(World, Flora, Fauna)> {
    if dir.join("world.voxel").is_file() {
        let s = cubarium_voxel_sim::saved::load(dir, &[]).map_err(anyhow::Error::msg)?;
        Ok((s.world, s.flora, s.fauna))
    } else {
        let s = cubarium_session::store::load_save(dir)?;
        Ok((s.world, s.flora, s.fauna))
    }
}

/// One reading: live and reserved bytes, and the live allocations by label (count, bytes).
#[derive(Clone, Default)]
struct Reading {
    live: u64,
    reserved: u64,
    by_label: BTreeMap<String, (u64, u64)>,
}

fn read(device: &wgpu::Device) -> Option<Reading> {
    let r = device.generate_allocator_report()?;
    let mut by_label: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for a in &r.allocations {
        let e = by_label.entry(a.name.clone()).or_default();
        e.0 += 1;
        e.1 += a.size;
    }
    Some(Reading { live: r.total_allocated_bytes, reserved: r.total_reserved_bytes, by_label })
}

fn mib(b: u64) -> f64 {
    b as f64 / (1u64 << 20) as f64
}

fn show(phase: &str, r: &Reading, top: usize) -> serde_json::Value {
    println!("== {phase}: live {:.1} MiB, reserved {:.1} MiB", mib(r.live), mib(r.reserved));
    let mut rows: Vec<_> = r.by_label.iter().collect();
    rows.sort_by(|a, b| b.1.1.cmp(&a.1.1));
    for (name, (n, bytes)) in rows.iter().take(top) {
        println!("  {:>9.1} MiB  x{:<5} {name}", mib(*bytes), n);
    }
    json!({
        "phase": phase, "live_mib": mib(r.live), "reserved_mib": mib(r.reserved),
        "labels": rows.iter().map(|(name, (n, bytes))| json!({"label": name, "count": n, "mib": mib(*bytes)})).collect::<Vec<_>>(),
    })
}

/// The sampler's peak: the reading with the most live bytes, its phase, and the most reserved.
#[derive(Default)]
struct Peak {
    live: Reading,
    phase: String,
    reserved: u64,
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    let root = std::env::current_dir()?;
    let (world, flora, fauna) = load(&args.save)?;
    let config = root.join(&args.config);
    let size = (args.width, args.height);
    let mut sizes = Vec::new();
    for s in &args.resize {
        let (w, h) = s.split_once('x').context("--resize takes WxH")?;
        sizes.push((w.parse::<u32>()?, h.parse::<u32>()?));
    }
    cubarium_gpu::wgpu_backend::allow_ray_queries(cfg!(feature = "rtx"));
    let gpu = cubarium::sink::gpu::voxel::warm::shared_gpu()?;
    println!("device: {}", gpu.name);

    let phase = Arc::new(Mutex::new(String::from("open")));
    let peak = Arc::new(Mutex::new(Peak::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let sampler = {
        let (gpu, phase, peak, stop) = (gpu.clone(), phase.clone(), peak.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if let Some(r) = read(&gpu.device)
                    && let Ok(mut p) = peak.lock()
                {
                    p.reserved = p.reserved.max(r.reserved);
                    if r.live > p.live.live {
                        p.phase = phase.lock().map(|s| s.clone()).unwrap_or_default();
                        p.live = r;
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let set_phase = |name: &str| {
        if let Ok(mut p) = phase.lock() {
            *p = name.to_string();
        }
    };

    let mut phases = Vec::new();
    let t0 = Instant::now();
    set_phase("install");
    let mut live = Live::open(&config, &root, size, world, flora, fauna, !args.no_warm)?;
    if args.fine {
        live.host.set_fine_enabled(true);
    }
    let at = live.pause_at(None, Duration::from_secs(240))?;
    eprintln!("hosted_vram: paused at tick {at} after {:.1} s", t0.elapsed().as_secs_f64());
    set_phase("first frame");
    live.first_frame(Duration::from_secs(240))?;
    eprintln!("hosted_vram: first free frame after {:.1} s", t0.elapsed().as_secs_f64());
    phases.push(show(&format!("first frame {}x{}", size.0, size.1), &read(&gpu.device).unwrap_or_default(), args.top));
    set_phase(&format!("settle {}x{}", size.0, size.1));
    let n = live.run_for(args.settle)?;
    eprintln!("hosted_vram: {n} settle frames");
    phases.push(show(&format!("settled {}x{}", size.0, size.1), &read(&gpu.device).unwrap_or_default(), args.top));
    for s in sizes {
        set_phase(&format!("resize to {}x{}", s.0, s.1));
        live.host.free_set_size(s);
        live.size = s;
        let n = live.run_for(args.hold)?;
        eprintln!("hosted_vram: {n} frames at {}x{}", s.0, s.1);
        phases.push(show(&format!("held {}x{}", s.0, s.1), &read(&gpu.device).unwrap_or_default(), args.top));
    }
    if args.run > 0.0 {
        set_phase("running");
        let base = read(&gpu.device).unwrap_or_default();
        let mut most: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        let mut most_live = 0u64;
        live.session.console("weather downpour");
        live.session.console("speed 1");
        live.session.console("p off");
        let (start, mut last, mut sampled) = (Instant::now(), Instant::now(), Instant::now());
        let mut n = 0u64;
        while start.elapsed().as_secs_f64() < args.run {
            n += u64::from(live.drain().is_some());
            let dt = last.elapsed().as_secs_f32();
            last = Instant::now();
            live.host.free_orbit(12.0 * dt, 0.0);
            if sampled.elapsed() >= Duration::from_millis(250)
                && let Some(r) = read(&gpu.device)
            {
                sampled = Instant::now();
                most_live = most_live.max(r.live);
                for (k, v) in r.by_label {
                    let e = most.entry(k).or_default();
                    *e = (e.0.max(v.0), e.1.max(v.1));
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        live.session.console("p on");
        eprintln!("hosted_vram: {n} frames running");
        println!("== running {:.0} s: largest live {:.1} MiB (paused {:.1}); labels that grew:", args.run, mib(most_live), mib(base.live));
        let mut grew: Vec<_> = most.iter().map(|(k, v)| (k.clone(), v.1, base.by_label.get(k).map_or(0, |b| b.1))).filter(|r| r.1 > r.2).collect();
        grew.sort_by(|a, b| (b.1 - b.2).cmp(&(a.1 - a.2)));
        for (k, m, b) in grew.iter().take(args.top) {
            println!("  +{:>8.1} MiB  ({:.1} -> {:.1})  {k}", mib(m - b), mib(*b), mib(*m));
        }
        phases.push(json!({"phase": "running", "largest_live_mib": mib(most_live),
            "grew": grew.iter().map(|(k, m, b)| json!({"label": k, "from_mib": mib(*b), "to_mib": mib(*m)})).collect::<Vec<_>>()}));
    }
    stop.store(true, Ordering::Relaxed);
    let _ = sampler.join();
    let p = peak.lock().map_err(|_| anyhow::anyhow!("peak poisoned"))?;
    let peak_json = show(&format!("PEAK (during {})", p.phase), &p.live, args.top);
    println!("peak reserved {:.1} MiB", mib(p.reserved));
    if let Some(out) = &args.out {
        std::fs::write(out, serde_json::to_string_pretty(&json!({
            "device": gpu.name, "size": [size.0, size.1], "phases": phases, "peak": peak_json, "peak_reserved_mib": mib(p.reserved),
        }))?)?;
    }
    drop(p);
    live.close();
    Ok(())
}
