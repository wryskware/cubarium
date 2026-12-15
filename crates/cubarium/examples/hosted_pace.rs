//! `hosted_pace` (APP-PACE): **the app's two rates, headless.** A saved world runs on the
//! hosted path the way the app's world view runs it (a session placed as `CubariumSession`
//! places it, `Hosted::new` as `WorldRenderer::start` makes it, the core only, a loop taking
//! frames about every 8 ms like Godot's), at `--speed`, while the free camera turns slowly.
//! Each second prints the app's `--print-world-fps` rates (camera pictures/s = free frames,
//! world versions/s = adoptions) and where the time went on each thread (the renderer's own
//! stats: presenter submit wall, lock wait, adopt, pack/encode, the loop's snapshot copy).
//! A measurement tool; frames come back by read-back here (the app hands them over in shared
//! slots where it can).
//!
//! ```text
//! cargo run --release -p cubarium --features rtx --example hosted_pace -- \
//!     --save DIR [--config config/desktop/terrarium.toml] [--root REPO] [--width 2560 --height 1440] \
//!     [--seconds 30] [--warm 20] [--speed 1] [--paused] [--orbit-dps 4] [--fine on|off|config] [--vine-fine on|off] \
//!     [--shadows map|traced] [--aa off|smooth|four_samples] [--scale 100|67|50] [--resolve own|fsr] [--fsr-motion camera|objects] [--json OUT.json] [--png OUT.png] [--film OUT.mp4] [--stills DIR --stills-count 60] \
//!     [--mem-csv OUT.csv] [--churn SECONDS] [--first-frame-s 900] [--look-at X Y --zoom 0.3]
//! ```
//!
//! VRAM-GROW: `--mem-csv` writes one row a second from the start (the allocator's live bytes,
//! its peak, and this process's `nvidia-smi` compute memory) so graphics memory can be followed
//! over a session; `--churn` steps through camera moves, option changes, a resize and a world
//! reload, one every SECONDS after the warm-up, naming each step in the row it took effect.
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Result, bail, ensure};
use clap::Parser;
use cubarium::sink::gpu::voxel::hosted::{Hosted, HostedOptions, HostedStats};
use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
use cubarium_gpu::wgpu_backend::render_core::fine::census;
use cubarium_session::{LoopStage, Session, SessionOptions};

#[derive(Parser)]
struct Args {
    #[arg(long)]
    save: PathBuf,
    #[arg(long, default_value = "config/desktop/terrarium.toml")]
    config: PathBuf,
    /// CULL-SIZE: a counted frame before the warm-up (printed `COUNTS_FIRST`), as the oracle
    /// (`CUBARIUM_FINE_ORACLE=1`, which implies it) needs one to leave the hidden fine entries
    /// out from; pass it to the arm without the oracle so both arms count first.
    #[arg(long)]
    count_first: bool,
    /// What the config's relative asset paths are relative to (the app's repository).
    #[arg(long, default_value = ".")]
    root: PathBuf,
    #[arg(long, default_value_t = 2560)]
    width: u32,
    #[arg(long, default_value_t = 1440)]
    height: u32,
    /// Seconds measured, after the warm-up.
    #[arg(long, default_value_t = 30.0)]
    seconds: f64,
    /// Seconds from the first free frame before measuring (the GPU world's load, sky bake).
    #[arg(long, default_value_t = 20.0)]
    warm: f64,
    #[arg(long, default_value_t = 1.0)]
    speed: f64,
    #[arg(long)]
    paused: bool,
    /// The camera's turn, degrees a second.
    #[arg(long, default_value_t = 4.0)]
    orbit_dps: f32,
    /// Voxels across the picture at the focus.
    #[arg(long, default_value_t = 160.0)]
    across: f32,
    #[arg(long, default_value_t = 45.0)]
    pitch: f32,
    /// POSE-FAR: `orbit` (the probe's: `--across` voxels across at `--pitch`) or `game` (the
    /// app's own opening view: the free camera as the hosted renderer frames a fresh world,
    /// which the shell's `reset_framing` asks for; `--across` and `--pitch` unused).
    #[arg(long, default_value = "orbit")]
    view: String,
    /// POSE-FAR: then zoom by this factor toward the focus (under 1 moves in), as the wheel.
    #[arg(long, default_value_t = 1.0)]
    zoom: f32,
    /// GLOW-EDGE: before the zoom, pan so what picture point `X Y` (pixels) shows comes to
    /// the middle, as a pan drag from there to the middle would.
    #[arg(long, num_args = 2)]
    look_at: Option<Vec<f32>>,
    /// Then turn the camera this many degrees about the focus before the run starts (the orbit's first yaw).
    #[arg(long, default_value_t = 0.0)]
    yaw: f32,
    /// Match game/main.gd's FINE_DEFAULT. Use "config" to keep the raw renderer setting.
    #[arg(long, default_value = "on", value_parser = ["on", "off", "config"])]
    fine: String,
    #[arg(long, value_parser = ["on", "off"])]
    vine_fine: Option<String>,
    #[arg(long)]
    shadows: Option<String>,
    #[arg(long)]
    aa: Option<String>,
    /// VEG-3070: the app's render scale, percent (100, 67 or 50, as its Settings page offers),
    /// under every `--aa` choice (AA-SETTINGS).
    #[arg(long)]
    scale: Option<u32>,
    /// FSR-PORT: what resolves Smooth's frames, the game's own resolve or AMD's FSR
    /// (`light.smooth_resolve`; the config's when not given).
    #[arg(long, value_parser = ["own", "fsr"])]
    resolve: Option<String>,
    /// PLANT-MV: what FSR's motion vectors hold, the camera's alone or the swaying plants' own
    /// too (`light.fsr_motion`; the config's when not given).
    #[arg(long, value_parser = ["camera", "objects"])]
    fsr_motion: Option<String>,
    /// FAR-LOOKS: output pixels per world voxel below which ground cover uses coarser 1-voxel blocks (0 off).
    #[arg(long)]
    cover_far_px: Option<f32>,
    /// FAR-LOOKS: fine-pass direct sun under traced shadows (`march` or `hardware`).
    #[arg(long)]
    fine_sun: Option<String>,
    #[arg(long)]
    json: Option<PathBuf>,
    /// The last camera picture, a PNG.
    #[arg(long)]
    png: Option<PathBuf>,
    /// A real-time MP4 (60 fps, a quarter of the size each way) of the pictures as they came
    /// during the last `--film-seconds` of the run: each 1/60 s shows the newest picture
    /// arrived by then, so the film runs at the app's pace.
    #[arg(long)]
    film: Option<PathBuf>,
    #[arg(long, default_value_t = 8.0)]
    film_seconds: f64,
    /// PLANT-MV: keep the first `--stills-count` camera pictures after the warm-up, full size,
    /// and write them at the end as `DIR/NNN.png`, with `DIR/frames.csv` naming each one's
    /// count of finished camera frames (a step over 1 is a picture missed between two).
    #[arg(long)]
    stills: Option<PathBuf>,
    #[arg(long, default_value_t = 60)]
    stills_count: usize,
    /// VRAM-GROW: a CSV of memory over time, one row a second from the start.
    #[arg(long)]
    mem_csv: Option<PathBuf>,
    /// Logical CPUs kept for the picture side (the app's `WORKER_RESERVE`, 4: two whole cores
    /// on a 6-core machine, with the sim's pools and the helpers pinned to the rest). 2 keeps
    /// one core; 0 pins nothing, so every thread may use every CPU. Default: the app's.
    #[arg(long)]
    reserve: Option<usize>,
    /// VRAM-GROW: seconds between churn steps (zoom, pitch, pan, shadows, AA, vines, a resize,
    /// a world reload) after the warm-up; 0 = none.
    #[arg(long, default_value_t = 0.0)]
    churn: f64,
    /// Seconds to wait for the loaded world's first free frame before giving up. Generous: a
    /// cold shader cache compiles the render core and the hardware sun's pipelines first
    /// (92 s on the laptop; 110 s of hardware sun compiles alone on a loaded desktop).
    #[arg(long, default_value_t = 900.0)]
    first_frame_s: f64,
}

/// VRAM-GROW: this process's GPU memory as `nvidia-smi` reports it (MiB), sampled once a
/// second on its own thread so the frame loop never waits on the tool; 0 until known.
fn nvsmi_sampler() -> std::sync::Arc<std::sync::atomic::AtomicU64> {
    let out = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let o = out.clone();
    let pid = std::process::id().to_string();
    std::thread::Builder::new()
        .name("nvsmi".into())
        .spawn(move || loop {
            if let Ok(r) = std::process::Command::new("nvidia-smi")
                .args(["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"])
                .output()
            {
                let text = String::from_utf8_lossy(&r.stdout);
                let mib = text
                    .lines()
                    .filter_map(|l| l.split_once(','))
                    .filter(|(p, _)| p.trim() == pid)
                    .filter_map(|(_, m)| m.trim().parse::<u64>().ok())
                    .sum::<u64>();
                o.store(mib, std::sync::atomic::Ordering::Relaxed);
            }
            std::thread::sleep(Duration::from_secs(1));
        })
        .expect("nvsmi thread");
    out
}

/// VRAM-GROW: the churn's steps, in order, repeated.
const CHURN: [&str; 14] = [
    "zoom-in", "zoom-out", "pitch-up", "pitch-down", "pan", "shadows-map", "shadows-traced",
    "aa-smooth", "aa-four", "vines-off", "vines-on", "size-small", "size-back", "reload",
];

/// A picture a quarter of the size each way (a 4x4 box), RGBA.
fn quarter(f: &cubarium::sink::gpu::voxel::hosted::HostedFrame) -> (u32, u32, Vec<u8>) {
    let (w, h) = (f.width / 4, f.height / 4);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 4];
            for dy in 0..4 {
                let row = ((y * 4 + dy) * f.width + x * 4) as usize * 4;
                for dx in 0..4 {
                    for c in 0..4 {
                        acc[c] += u32::from(f.rgba[row + dx * 4 + c]);
                    }
                }
            }
            let o = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (acc[c] / 16) as u8;
            }
        }
    }
    (w, h, out)
}

fn write_film(path: &std::path::Path, frames: &[(f64, (u32, u32, Vec<u8>))], seconds: f64) -> Result<()> {
    use std::io::Write;
    let Some((_, (w, h, _))) = frames.first() else { bail!("no pictures for the film") };
    let mut ff = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", "60", "-i", "-",
            "-c:v", "libx264", "-pix_fmt", "yuv444p", "-crf", "12"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    let mut stdin = ff.stdin.take().expect("piped");
    let start = frames[0].0;
    let mut i = 0;
    for n in 0..(seconds * 60.0) as usize {
        let t = start + n as f64 / 60.0;
        while i + 1 < frames.len() && frames[i + 1].0 <= t {
            i += 1;
        }
        stdin.write_all(&frames[i].1.2)?;
    }
    drop(stdin);
    ensure!(ff.wait()?.success(), "ffmpeg failed");
    Ok(())
}

fn per(a: f64, n: u64) -> f64 {
    if n == 0 { 0.0 } else { a / n as f64 }
}

/// One window's rates and per-item costs from two stats samples `dt` seconds apart.
fn window(a: &HostedStats, b: &HostedStats, dt: f64, ticks: f64) -> serde_json::Value {
    let free = b.free_frames - a.free_frames;
    // Both GPU streams are cumulative. Divide by the same picture count so
    // the two costs add up even when a feed ran without a camera picture.
    let gpu = b.free_gpu_ms - a.free_gpu_ms;
    let feed: f64 = b.feed_passes.iter().zip(a.feed_passes).map(|(end, start)| end - start).sum();
    let adopt = b.adoptions - a.adoptions;
    let packs = b.packs - a.packs;
    let encodes = b.encodes - a.encodes;
    let snaps = b.snapshots - a.snapshots;
    let calls = b.present_calls - a.present_calls;
    // PACK-MARKS: with CUBARIUM_PACK_LAPS=1, the snapshot copy's parts, ms a snapshot.
    let before: std::collections::HashMap<&str, f64> = a.post_laps.iter().collect();
    let post_laps: serde_json::Map<String, serde_json::Value> = b
        .post_laps
        .iter()
        .map(|(k, v)| (k.to_string(), serde_json::json!(per(v - before.get(k).copied().unwrap_or(0.0), snaps))))
        .collect();
    // VEG-3070: each camera pass's mean GPU ms a timed picture (the plant pass's parts and the
    // sun map's beside it; `free_plant_cull` is inside `free_plant_vis`).
    use cubarium::sink::gpu::voxel::hosted::{PASS_NAMES, PLANT_PASS_NAMES};
    let timed = b.pass_free_n - a.pass_free_n;
    let round = |ms: f64| (ms * 1000.0).round() / 1000.0;
    let mut passes = serde_json::Map::new();
    for (i, name) in PASS_NAMES.iter().enumerate().filter(|(_, n)| n.starts_with("free_")) {
        passes.insert(name.to_string(), serde_json::json!(round(per(b.passes[i] - a.passes[i], timed))));
    }
    for (i, name) in PLANT_PASS_NAMES.iter().enumerate() {
        passes.insert(name.to_string(), serde_json::json!(round(per(b.plant_passes[i] - a.plant_passes[i], timed))));
    }
    // The GPU world's stages, ms a timed feed submission (`feed_samples` of them in the window).
    let fed = b.feed_pass_n - a.feed_pass_n;
    for (i, name) in cubarium::sink::gpu::voxel::hosted::FEED_PASS_NAMES.iter().enumerate() {
        passes.insert(name.to_string(), serde_json::json!(round(per(b.feed_passes[i] - a.feed_passes[i], fed))));
    }
    serde_json::json!({
        "post_laps": post_laps,
        "passes": passes,
        "pictures_s": free as f64 / dt,
        "versions_s": adopt as f64 / dt,
        "ticks_s": ticks / dt,
        "snapshots_s": snaps as f64 / dt,
        "packs_s": packs as f64 / dt,
        "encodes_s": encodes as f64 / dt,
        "present_calls_s": calls as f64 / dt,
        "free_submit_wall_ms": per(b.free_wall_ms - a.free_wall_ms, free),
        "free_gpu_ms": per(gpu, free),
        "core_gpu_ms": per(gpu - feed, free),
        "feed_gpu_ms": per(feed, free),
        "pictures": free,
        "core_samples": b.pass_free_n - a.pass_free_n,
        "feed_samples": b.feed_pass_n - a.feed_pass_n,
        "scrub_fixed_texels": b.scrub_fixed_texels,
        "free_latency_ms": per(b.free_latency_ms - a.free_latency_ms, free),
        "present_lock_wait_ms": per(b.present_wait_ms - a.present_wait_ms, calls),
        // PRESENT-LAPS: the presenter's call, ms a picture: whole, intake, finished frames taken
        // off the card, frames posted, the new picture's submit.
        "present_laps_ms": serde_json::json!({
            "call": per(b.present_laps_ms[0] - a.present_laps_ms[0], free),
            "intake": per(b.present_laps_ms[1] - a.present_laps_ms[1], free),
            "deliver": per(b.present_laps_ms[2] - a.present_laps_ms[2], free),
            "post": per(b.present_laps_ms[3] - a.present_laps_ms[3], free),
            "free": per(b.present_laps_ms[4] - a.present_laps_ms[4], free),
            "free_prep": per(b.present_laps_ms[5] - a.present_laps_ms[5], free),
            "free_submit": per(b.present_laps_ms[6] - a.present_laps_ms[6], free),
        }),
        "adopt_ms": per(b.adopt_ms - a.adopt_ms, adopt),
        "pack_ms": per(b.pack_ms - a.pack_ms, packs),
        "pack_hold_ms": per(b.pack_hold_ms - a.pack_hold_ms, packs),
        "encode_ms": per(b.encode_ms - a.encode_ms, encodes),
        "snapshot_ms": per(b.snapshot_ms - a.snapshot_ms, snaps),
        "producer_ms": per(b.producer_ms - a.producer_ms, b.producers - a.producers),
        "free_uploads_s": (b.free_uploads - a.free_uploads) as f64 / dt,
        "uploads_owed_s": (b.free_uploads_owed - a.free_uploads_owed) as f64 / dt,
        "packets_absorbed_s": (b.packets_absorbed - a.packets_absorbed) as f64 / dt,
        "packs_refused": b.packs_refused - a.packs_refused,
        "copy_ms": per(b.copy_ms - a.copy_ms, free),
        "vram_mib": b.vram_bytes as f64 / (1 << 20) as f64,
    })
}

/// Per thread name (the renderer's and the session's), the ms on a CPU and the ms runnable
/// but waiting for one (`/proc/self/task/*/schedstat`), summed over threads of that name.
/// The sim's phase clocks and named spots (`cubarium_voxel::profile`, process-global), as
/// `app_tick` reads them.
type Clocks = (Vec<u64>, std::collections::BTreeMap<&'static str, (u64, u64)>);

fn clocks() -> Clocks {
    use cubarium_voxel::profile::{self, Phase};
    (Phase::ALL.into_iter().map(profile::nanos).collect(), profile::spot::read().into_iter().map(|(n, ns, calls)| (n, (ns, calls))).collect())
}

/// TICK-PLAY: where a tick's wall time goes in play, ms a tick over the measured window: the
/// session loop's stages (`loop`: the step, the hook that copies the world for the renderer,
/// the publish; `outside_stages` is the rest of the tick's wall time) and the sim's own phase
/// clocks and spots over 0.05 ms (`phases`: the legs, `gpu.wait`, the mirror, the settle).
fn tick_parts(session: &Session, from: &(cubarium_session::LoopStages, Clocks), wall_s: f64, ticks: f64) -> serde_json::Value {
    use cubarium_voxel::profile::Phase;
    if ticks <= 0.0 {
        return serde_json::Value::Null;
    }
    let (now, ph) = (session.loop_stages(), clocks());
    let mut stages = serde_json::Map::new();
    let mut sum = 0.0;
    for s in LoopStage::ALL {
        let ms = (now.0[s as usize] - from.0.0[s as usize]) as f64 / 1e6 / ticks;
        sum += ms;
        stages.insert(s.name().into(), serde_json::json!(ms));
    }
    let tick_wall_ms = wall_s * 1e3 / ticks;
    stages.insert("outside_stages".into(), serde_json::json!(tick_wall_ms - sum));
    stages.insert("tick_wall_ms".into(), serde_json::json!(tick_wall_ms));
    let mut phases = serde_json::Map::new();
    for (i, p) in Phase::ALL.into_iter().enumerate() {
        let ms = ph.0[i].saturating_sub(from.1.0[i]) as f64 / 1e6 / ticks;
        if ms > 0.05 {
            phases.insert(format!("{p:?}"), serde_json::json!(ms));
        }
    }
    for (n, (ns, _)) in &ph.1 {
        let ms = ns.saturating_sub(from.1.1.get(n).map_or(0, |x| x.0)) as f64 / 1e6 / ticks;
        if ms > 0.05 {
            phases.insert((*n).to_string(), serde_json::json!(ms));
        }
    }
    serde_json::json!({"loop": stages, "phases": phases})
}

fn sched() -> std::collections::BTreeMap<String, (f64, f64, usize)> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else { return out };
    for t in dir.flatten() {
        let p = t.path();
        let name = std::fs::read_to_string(p.join("comm")).unwrap_or_default().trim().to_string();
        let ss = std::fs::read_to_string(p.join("schedstat")).unwrap_or_default();
        let v: Vec<f64> = ss.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if v.len() >= 2 {
            // A thread pinned to a few CPUs (the presenter) keeps its own row.
            let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
            let cpus = status.lines().find_map(|l| l.strip_prefix("Cpus_allowed_list:")).unwrap_or("").trim().to_string();
            let base = name.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
            let key = if cpus.len() < 12 { format!("{base}@{cpus}") } else if name.starts_with("cubarium-") {
                format!("{name}#{}", t.file_name().to_string_lossy())
            } else { base };
            let e = out.entry(key).or_insert((0.0, 0.0, 0));
            e.0 += v[0] / 1e6;
            e.1 += v[1] / 1e6;
            e.2 += 1;
        }
    }
    out
}

fn sched_delta(a: &std::collections::BTreeMap<String, (f64, f64, usize)>, b: &std::collections::BTreeMap<String, (f64, f64, usize)>, dt: f64) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for (k, (run, wait, n)) in b {
        let (r0, w0, _) = a.get(k).copied().unwrap_or((0.0, 0.0, 0));
        let (r, w) = ((run - r0) / dt, (wait - w0) / dt);
        if r + w > 20.0 {
            m.insert(k.clone(), serde_json::json!({"run_ms_s": r.round(), "wait_ms_s": w.round(), "threads": n}));
        }
    }
    serde_json::Value::Object(m)
}

/// PIC-COST: with `CUBARIUM_PACE_PERF=OUT.data`, `perf record` (DWARF call stacks) of the
/// presenter thread over the measured seconds, so its record and submit can be broken down.
fn perf_presenter(seconds: f64) -> Option<std::process::Child> {
    let out = std::env::var_os("CUBARIUM_PACE_PERF")?;
    let tid = std::fs::read_dir("/proc/self/task").ok()?.flatten().find_map(|t| {
        let name = std::fs::read_to_string(t.path().join("comm")).unwrap_or_default();
        (name.trim() == "cubarium-hosted").then(|| t.file_name().to_string_lossy().into_owned())
            .filter(|_| std::fs::read_to_string(t.path().join("status")).unwrap_or_default().lines()
                .find_map(|l| l.strip_prefix("Cpus_allowed_list:")).is_some_and(|c| c.trim().len() < 12))
    })?;
    eprintln!("hosted_pace: perf record of the presenter thread {tid} for {seconds:.0} s");
    std::process::Command::new("perf")
        .arg("record")
        // POSE-PAR: `CUBARIUM_PACE_PERF_ARGS` replaces the sampling flags (`-F 999 -b`: branch
        // stacks, where DWARF unwinding fails on this binary).
        .args(std::env::var("CUBARIUM_PACE_PERF_ARGS").map_or_else(
            |_| vec!["-F".to_owned(), "499".to_owned(), "--call-graph".to_owned(), "dwarf,16384".to_owned()],
            |a| a.split_whitespace().map(str::to_owned).collect()))
        .args(["-q", "-t", &tid, "-o"])
        .arg(out)
        .args(["--", "sleep", &format!("{seconds:.0}")])
        .spawn()
        .ok()
}

/// CULL-SIZE: one practical cull test's count in the census's JSON.
fn cull_test(t: &census::CullTest) -> serde_json::Value {
    serde_json::json!({"skipped": t.skipped, "skipped_faces": t.skipped_faces, "misses": t.misses, "miss_faces": t.miss_faces})
}

/// VEG-3070: one counted frame's plant, model and animal work, with the fine lists' census
/// (`Hosted::free_count_census`), taken after the timed seconds with the camera still turning.
fn counted(host: &Hosted, dps: f32) -> Result<serde_json::Value> {
    use serde_json::json;
    host.free_count_census();
    let (start, mut last) = (Instant::now(), Instant::now());
    let c = loop {
        if let Some(c) = host.free_take_counts() {
            break c;
        }
        ensure!(start.elapsed() < Duration::from_secs(30), "the counted frame never came");
        while host.take_frame().is_some() {}
        let dt = last.elapsed().as_secs_f32();
        last = Instant::now();
        host.free_orbit(dps * dt, 0.0);
        std::thread::sleep(Duration::from_millis(2));
    };
    let stats = |s: cubarium_gpu::wgpu_backend::render_core::plant_why::PlantStats| json!({
        "vertices": s.vertices, "primitives_in": s.primitives_in, "primitives_out": s.primitives_out, "fragments": s.fragments,
    });
    let l = &c.life;
    // In parts: one `json!` of every field passes the macro's recursion limit.
    let plants = json!({
        "cells": l.plant_cells, "laps": l.plant_laps, "instances": l.plant_instances,
        "draws": l.plant_draws, "vertices": l.plant_vertices, "stats": c.plant_stats.map(stats),
        "frags": c.plant_frags, "written": c.plant_written, "pixels": c.plant_pixels,
        "samples": c.plant_samples, "hidden": c.plant_hidden, "texels": c.plant_texels,
        "suns": c.plant_suns, "shown": c.plant_shown,
        "census_cells": c.plant_census_cells.to_vec(), "census_fragments": c.plant_census_fragments.to_vec(),
        "far_blocks": c.far_blocks, "far_voxels": c.far_voxels, "far_frags": c.far_frags,
    });
    let figures = json!({
        "draws": l.figure_draws, "instances": l.figure_instances, "frags": c.figure_frags,
        "instances_by_band": l.figure_instances_by_band.to_vec(), "layer_px": l.figure_layer_px.to_vec(),
        "stats": c.figure_stats.map(|s| json!({"coarse": stats(s.coarse), "fine": stats(s.fine)})),
    });
    let fine = c.fine.map(|f| {
        let drawn = json!({
            "instances": f.instances, "entries": f.entries, "candidates": f.candidates, "draws": f.draws,
            "calls": f.calls, "passed": f.passed, "per_level": f.per_level.to_vec(), "fading": f.fading,
            "faces": f.faces, "faces_whole": f.faces_whole, "dropped": f.dropped,
        });
        let grown = json!({
            "casters": f.casters, "cast_faces": f.cast_faces, "plant_candidates": f.plant_candidates,
            "plant_entries": f.plant_entries, "plants_seen": f.plants_seen, "plants_drawn": f.plants_drawn,
            "plants_cut": f.plants_cut, "plant_faces": f.plant_faces,
            "plant_nearest_copy_faces": f.plant_nearest_copy_faces,
        });
        json!({"drawn": drawn, "grown": grown})
    });
    // TRI-WHY: the fine entries by kind, level and drawn size, and those hidden (counted frame).
    let census = c.fine_census.map(|f| {
        let kinds: serde_json::Map<String, serde_json::Value> = census::KINDS.iter().zip(&f.kinds).map(|(name, k)| {
            (name.to_string(), json!({
                "models": k.models, "levels": [k.levels_min, k.levels_max], "coarsest_voxel": [k.coarsest_min, k.coarsest_max],
                "entries": k.entries.to_vec(), "faces": k.faces.to_vec(), "faces_whole": k.faces_whole.to_vec(),
                "entries_by_voxel_px": k.entries_by_voxel_px.to_vec(), "faces_by_voxel_px": k.faces_by_voxel_px.to_vec(),
                "coarsest_by_voxel_px": k.coarsest_by_voxel_px.to_vec(),
                "entries_by_extent_px": k.entries_by_extent_px.to_vec(), "faces_by_extent_px": k.faces_by_extent_px.to_vec(),
                "measured": k.measured, "hidden": k.hidden, "hidden_faces": k.hidden_faces, "by_shown_px": k.by_shown_px.to_vec(),
                // CULL-SIZE: the hidden by why, and what each practical test skips and misses.
                "hidden_outside": k.hidden_outside, "hidden_outside_faces": k.hidden_outside_faces,
                "hidden_boxed": k.hidden_boxed, "hidden_boxed_faces": k.hidden_boxed_faces,
                "tile_terrain": cull_test(&k.tile_terrain), "tile_all": cull_test(&k.tile_all),
                "box_drawn": cull_test(&k.box_drawn), "terrain_cull": cull_test(&k.terrain_cull),
            }))
        }).collect();
        let o = &f.oracle;
        json!({
            "whole": f.whole, "measured_a": f.measured_a, "measured_plants": f.measured_plants, "layer_b": f.layer_b,
            "size": [f.size.0, f.size.1], "voxel_px_edges": census::VOXEL_PX.to_vec(), "extent_px_edges": census::EXTENT_PX.to_vec(),
            "shown_px_edges": census::SHOWN_PX.to_vec(), "kinds": kinds,
            "tested_tiles": f.tested & census::TESTED_TILES != 0, "tested_terrain_cull": f.tested & census::TESTED_TERRAIN_CULL != 0,
            "oracle": json!({
                "on": o.on, "hidden": o.hidden, "hidden_faces": o.hidden_faces, "pictures": o.pictures,
                "skipped_last": o.skipped_last, "refused": o.refused,
            }),
        })
    });
    let fine = fine.map(|mut f| {
        f["census"] = census.unwrap_or(serde_json::Value::Null);
        f
    });
    let terrain = json!({
        "main": c.main, "listed": c.listed, "shade_suns": c.shade_suns, "other": c.other, "shaded": c.shaded,
        "water_pixels": c.water.pixels, "scene_draws": c.scene_draws, "hardware_sun": c.hardware_sun,
    });
    Ok(json!({"plants": plants, "figures": figures, "fine": fine, "terrain": terrain}))
}

fn load_avg() -> String {
    std::fs::read_to_string("/proc/loadavg").unwrap_or_default().split_whitespace().take(3).collect::<Vec<_>>().join(" ")
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    let size = (args.width, args.height);
    cubarium_gpu::wgpu_backend::allow_ray_queries(cfg!(feature = "rtx"));
    let reserve = args.reserve.unwrap_or(cubarium::sink::gpu::voxel::WORKER_RESERVE);
    // As `WorldRenderer::start` and `CubariumSession::init` make them. The picture thread and
    // the helpers that move off it take the same split as the session, as in the app.
    let host = Hosted::with_placement(
        HostedOptions { config: args.config.clone(), root: args.root.clone(), screen: size, fps: 60.0, highlight_mix: 0.4 },
        cubarium_session::HostedCpus::current(reserve),
    )?;
    host.warm_pipelines();
    host.set_core_only(true);
    // VINE-ASIDE: as the app (`CUBARIUM_VINE_LISTS=sync|aside` for the arms).
    host.free_set_vine_lists(true);
    // FINE-ASIDE: as the app (`CUBARIUM_FINE_LISTS=sync|aside` for the arms).
    host.free_set_fine_lists(true);
    host.free_set_size(size);
    if args.fine != "config" {
        host.set_fine_enabled(args.fine == "on");
    }
    eprintln!("hosted_pace: fine models {}", args.fine);
    if let Some(v) = &args.vine_fine {
        host.set_vine_fine(v == "on");
    }
    if let Some(s) = &args.shadows {
        host.set_sun_shadows(s.parse().map_err(anyhow::Error::msg)?);
    }
    if let Some(a) = &args.aa {
        host.set_antialiasing(a.parse().map_err(anyhow::Error::msg)?);
    }
    if let Some(percent) = args.scale {
        host.set_render_ratio(match percent {
            100 => 1.0,
            67 => 1.5,
            50 => 2.0,
            _ => bail!("--scale: 100, 67 or 50"),
        });
    }
    if let Some(r) = &args.resolve {
        host.set_smooth_resolve(r.parse().map_err(anyhow::Error::msg)?);
    }
    if let Some(m) = &args.fsr_motion {
        host.set_fsr_motion(m.parse().map_err(anyhow::Error::msg)?);
    }
    eprintln!("hosted_pace: Smooth resolves through {} (FSR motion: {})", host.smooth_resolve().name(), host.fsr_motion().name());
    if let Some(px) = args.cover_far_px.or_else(|| std::env::var("CUBARIUM_COVER_FAR_PX").ok().and_then(|v| v.parse().ok())) {
        host.set_cover_far_px(px);
    }
    if let Some(s) = args.fine_sun.clone().or_else(|| std::env::var("CUBARIUM_FINE_SUN").ok()) {
        host.set_fine_sun(s.parse().map_err(anyhow::Error::msg)?);
    }
    let placement = cubarium_session::HostedCpus::current(reserve);
    let session = Session::with_placement(SessionOptions { worker_reserve: reserve, feed: false, paused: true, ..SessionOptions::default() }, placement);
    session.set_hook(Some(host.hook()));
    // A refused save (another version's) says so at once instead of waiting out the first frame.
    session.load_blocking(&args.save, Duration::from_secs(120)).map_err(|e| anyhow::anyhow!("the save {}: {e}", args.save.display()))?;
    let started = Instant::now();
    let check = |host: &Hosted| -> Result<()> {
        if let Some(e) = host.error() {
            bail!("the renderer failed: {e}");
        }
        Ok(())
    };
    // The first free frame of the loaded world.
    let mut frames = 0u64;
    while frames == 0 {
        check(&host)?;
        while let Some(f) = host.take_frame() {
            frames += u64::from(f.free && !f.rgba.is_empty());
        }
        ensure!(started.elapsed().as_secs_f64() < args.first_frame_s,
            "no free frame in {} s (--first-frame-s): a cold shader cache's compiles (the render core, the hardware sun) \
             come first; see the log's \"compiled in\" lines for how far they got", args.first_frame_s);
        std::thread::sleep(Duration::from_millis(8));
    }
    eprintln!("hosted_pace: first free frame at {:.1} s", started.elapsed().as_secs_f64());
    // The 45-degree view, perspective, over the world's middle.
    host.free_set_locked(false);
    host.free_set_perspective(true);
    ensure!(matches!(args.view.as_str(), "orbit" | "game"), "--view: orbit or game");
    if let Some(cur) = host.free_camera().filter(|_| args.view == "orbit") {
        let want = CoreCamera::framing(cur.focus, cur.yaw_deg, args.pitch, 35.0, args.across, size);
        host.free_orbit(0.0, want.pitch_deg - cur.pitch_deg);
        host.free_zoom(want.zoom / cur.zoom);
    }
    if let Some(at) = &args.look_at {
        host.free_pan_begin((at[0], at[1]));
        host.free_pan_to((size.0 as f32 / 2.0, size.1 as f32 / 2.0));
        host.free_pan_end();
    }
    if args.zoom != 1.0 {
        host.free_zoom(args.zoom);
    }
    if args.yaw != 0.0 {
        host.free_orbit(args.yaw, 0.0);
    }
    if let Some(c) = host.free_camera() {
        eprintln!("hosted_pace: camera ({}) focus {:?} yaw {:.1} pitch {:.1} zoom {:.1} {:?}", args.view, c.focus, c.yaw_deg, c.pitch_deg, c.zoom, c.projection);
    }
    host.free_set_pointer(Some((size.0 / 2, size.1 / 2)), 6.0);
    session.console(&format!("speed {}", args.speed));
    if !args.paused {
        session.console("p off");
    }
    // POSE-DIFF: the warm-up starts once the hardware sun asked for is drawn. The app marches
    // the sun until its pipelines are compiled (a cold driver cache: 24-50 s each on a loaded
    // desktop), so without this a cold start's still was the march's picture (and its timing
    // the compiles') and a warm start's the traced one: 865 pixels of the game view apart.
    while host.hardware_sun_pending() {
        check(&host)?;
        while host.take_frame().is_some() {}
        ensure!(started.elapsed().as_secs_f64() < args.first_frame_s,
            "the hardware sun not drawn in {} s (--first-frame-s): see the log's \"compiled in\" lines", args.first_frame_s);
        std::thread::sleep(Duration::from_millis(8));
    }
    eprintln!("hosted_pace: the sun as asked from {:.1} s", started.elapsed().as_secs_f64());
    // CULL-SIZE: the oracle leaves out what a census found hidden, so a count comes first.
    if args.count_first || std::env::var("CUBARIUM_FINE_ORACLE").is_ok_and(|v| v == "1") {
        let counts = counted(&host, args.orbit_dps)?;
        println!("COUNTS_FIRST {counts}");
    }
    let mut last = Instant::now();
    let tick_of =|s: &Session| s.status().tick as f64;
    let run_until = Instant::now() + Duration::from_secs_f64(args.warm + args.seconds);
    let measure_from = Instant::now() + Duration::from_secs_f64(args.warm);
    let mut lines = Vec::new();
    let film_from = run_until - Duration::from_secs_f64(args.film_seconds);
    let mut film: Vec<(f64, (u32, u32, Vec<u8>))> = Vec::new();
    let mut last_frame = None;
    // Each kept picture with the free-frame count, its time in the window and the camera's yaw when it was taken.
    let mut stills: Vec<(u64, f64, f32, cubarium::sink::gpu::voxel::hosted::HostedFrame)> = Vec::new();
    let mut sample: Option<(Instant, HostedStats, f64)> = None;
    let mut first: Option<(Instant, HostedStats, f64)> = None;
    let mut threads = sched();
    let mut threads0 = threads.clone();
    let mut tick_from = None;
    let nvsmi = args.mem_csv.as_ref().map(|_| nvsmi_sampler());
    let mut mem_rows = String::from("t_s,alloc_mib,alloc_peak_mib,reserved_mib,nvsmi_mib,free_frames,event\n");
    let mut mem_next = Instant::now();
    let mut churn_next = measure_from;
    let mut churn_i = 0usize;
    let mut event = String::new();
    let mut perf: Option<std::process::Child> = None;
    while Instant::now() < run_until {
        check(&host)?;
        let now = Instant::now();
        let dt = (now - last).as_secs_f32();
        last = now;
        host.free_orbit(args.orbit_dps * dt, 0.0);
        if args.churn > 0.0 && now >= churn_next {
            churn_next = now + Duration::from_secs_f64(args.churn);
            let step = CHURN[churn_i % CHURN.len()];
            churn_i += 1;
            match step {
                "zoom-in" => host.free_zoom(3.0),
                "zoom-out" => host.free_zoom(1.0 / 3.0),
                "pitch-up" => host.free_orbit(0.0, 20.0),
                "pitch-down" => host.free_orbit(0.0, -20.0),
                "pan" => host.free_pan_views(0.5, 0.5),
                "shadows-map" => host.set_sun_shadows("map".parse().map_err(anyhow::Error::msg)?),
                "shadows-traced" => host.set_sun_shadows(args.shadows.as_deref().unwrap_or("traced").parse().map_err(anyhow::Error::msg)?),
                "aa-smooth" => host.set_antialiasing("smooth".parse().map_err(anyhow::Error::msg)?),
                "aa-four" => host.set_antialiasing(args.aa.as_deref().unwrap_or("four_samples").parse().map_err(anyhow::Error::msg)?),
                "vines-off" => host.set_vine_fine(false),
                "vines-on" => host.set_vine_fine(args.vine_fine.as_deref().is_none_or(|v| v == "on")),
                "size-small" => host.free_set_size((size.0 * 3 / 4, size.1 * 3 / 4)),
                "size-back" => host.free_set_size(size),
                "reload" => {
                    session.load(&args.save);
                    if !args.paused {
                        session.console("p off");
                    }
                }
                _ => unreachable!(),
            }
            eprintln!("hosted_pace: churn {step} at {:.1} s", started.elapsed().as_secs_f64());
            event.push_str(step);
        }
        if nvsmi.is_some() && now >= mem_next {
            mem_next += Duration::from_secs(1);
            let s = host.stats();
            let mib = |b: u64| b as f64 / (1u64 << 20) as f64;
            mem_rows.push_str(&format!(
                "{:.1},{:.1},{:.1},{:.1},{},{},{}\n",
                started.elapsed().as_secs_f64(),
                mib(s.vram_bytes),
                mib(s.vram_peak_bytes),
                mib(s.vram_reserved_bytes),
                nvsmi.as_ref().map_or(0, |n| n.load(std::sync::atomic::Ordering::Relaxed)),
                s.free_frames,
                std::mem::take(&mut event)
            ));
            // Written each row, so a run cut short keeps its curve.
            if let Some(p) = &args.mem_csv {
                std::fs::write(p, &mem_rows)?;
            }
        }
        while let Some(f) = host.take_frame() {
            if f.free && !f.rgba.is_empty() && f.width == size.0 && f.height == size.1 {
                if args.film.is_some() && now >= film_from {
                    film.push(((now - film_from).as_secs_f64(), quarter(&f)));
                }
                if args.stills.is_some() && now >= measure_from && stills.len() < args.stills_count {
                    let yaw = host.free_camera().map_or(f32::NAN, |c| c.yaw_deg);
                    stills.push((host.stats().free_frames, (now - measure_from).as_secs_f64(), yaw, f));
                    continue;
                }
                last_frame = Some(f);
            }
        }
        if now >= measure_from {
            let (stats, tick) = (host.stats(), tick_of(&session));
            match &sample {
                None => {
                    sample = Some((now, stats, tick));
                    first = Some((now, stats, tick));
                    threads = sched();
                    threads0 = threads.clone();
                    tick_from = Some((session.loop_stages(), clocks()));
                    perf = perf_presenter(args.seconds);
                }
                Some((at, s0, t0)) if (now - *at).as_secs_f64() >= 1.0 => {
                    let mut w = window(s0, &stats, (now - *at).as_secs_f64(), tick - t0);
                    let t = sched();
                    w["threads"] = sched_delta(&threads, &t, (now - *at).as_secs_f64());
                    threads = t;
                    println!("{} load {}", w, load_avg());
                    lines.push(w);
                    sample = Some((now, stats, tick));
                }
                _ => {}
            }
        }
        // PLANT-MV: while keeping stills, look for each picture as it lands.
        let keeping = args.stills.is_some() && now >= measure_from && stills.len() < args.stills_count;
        std::thread::sleep(Duration::from_millis(if keeping { 1 } else { 8 }));
    }
    if let Some(mut p) = perf {
        let _ = p.wait();
    }
    let (at, s0, t0) = first.expect("measured");
    let mut whole = window(&s0, &host.stats(), at.elapsed().as_secs_f64(), tick_of(&session) - t0);
    // FSR-ON: what really resolved the last Smooth frame (the own resolve where FSR cannot run).
    whole["smooth_resolve_drawn"] = serde_json::json!(host.smooth_resolve_drawn());
    whole["threads"] = sched_delta(&threads0, &sched(), at.elapsed().as_secs_f64());
    if let Some(from) = &tick_from {
        whole["tick"] = tick_parts(&session, from, at.elapsed().as_secs_f64(), tick_of(&session) - t0);
    }
    println!("WHOLE {} load {}", whole, load_avg());
    let counts = counted(&host, args.orbit_dps)?;
    println!("COUNTS {counts}");
    if let (Some(p), Some(f)) = (&args.png, &last_frame) {
        cubarium_gpu::target::write_png(p, f.width, f.height, &f.rgba)?;
    }
    if let Some(p) = &args.film {
        write_film(p, &film, args.film_seconds)?;
    }
    if let Some(dir) = &args.stills {
        std::fs::create_dir_all(dir)?;
        let mut csv = String::from("index,free_frames,t_s,yaw_deg\n");
        for (i, (n, t, yaw, f)) in stills.iter().enumerate() {
            cubarium_gpu::target::write_png(&dir.join(format!("{i:03}.png")), f.width, f.height, &f.rgba)?;
            csv.push_str(&format!("{i},{n},{t:.4},{yaw:.2}\n"));
        }
        std::fs::write(dir.join("frames.csv"), csv)?;
        ensure!(stills.len() == args.stills_count, "{} stills of {} (--seconds too short?)", stills.len(), args.stills_count);
    }
    if let Some(p) = &args.mem_csv {
        std::fs::write(p, &mem_rows)?;
    }
    if let Some(p) = &args.json {
        std::fs::write(p, serde_json::to_string_pretty(&serde_json::json!({"fine": args.fine, "whole": whole, "counts": counts, "seconds": lines, "load": load_avg()}))?)?;
    }
    session.set_hook(None);
    session.close();
    drop(host);
    Ok(())
}
