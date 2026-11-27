//! `step3_film` (STEP3-MEASURE): **films and the far-zoom A/B of what the hosted app draws**,
//! headless. The real hosted path runs as `hosted_capture` has it ([`live`]): a session runs the
//! saved world, the hosted renderer's hook posts it to the pack thread, the presenter adopts each
//! version and the free camera (the render core alone, as the app's view sets it) draws frames
//! that are handed over by read-back. No window or surface is ever made.
//!
//! ```text
//! cargo run --release -p cubarium --features rtx --example step3_film -- \
//!     --save DIR --shots scenes.json --scene NAME --out DIR \
//!     [--config config/desktop/terrarium.toml] [--width 1920 --height 1080] [--fine] \
//!     [--settle 30] [--seconds 20] [--camera near] [--zoom-to far] [--run]
//! ```
//!
//! `--shots` is `hosted_capture --scenes` output (its `shots` and `look.shots`), plus `animals`
//! (made here: the 32 x 32 columns with the most animals). Every scene aims `--camera`, draws
//! `--settle` seconds (the GPU world's load, its sky bake and the hardware sun's pipelines),
//! then records `--seconds` of real time into `OUT/film-raw.mp4` at 60 frames a second: at
//! each 60 Hz tick the newest frame the presenter has handed over is written (piped raw to
//! `ffmpeg`, x264 yuv444p crf 12), so the film holds each picture exactly as long as a 60 Hz
//! display of the app would; the capture loop never waits on the encoder. `OUT/film.json`
//! has each new frame's time, so the rate the capture held is counted, not assumed.
//! The world is paused unless `--run` (speed 1) or the scene runs it.
//!
//! Scenes: `orbit` (12 degrees a second round the camera's focus); `zoom` (that orbit while
//! zooming out from `--camera` to `--zoom-to`'s zoom at a constant rate, through the plant
//! one-box threshold if the config sets one); `plan` (the plan view fades in a second in and
//! out at the middle; still camera); `downpour` (speed 1; `weather downpour` a second in;
//! slow orbit); `still-ab` (the A/B's stills and timing: the settled picture at `--camera`
//! and at `--zoom-to`, `OUT/near.png` and `OUT/far.png`, then the orbit at `--zoom-to` for
//! `--seconds` with the presenter's per-pass GPU means over it in `OUT/film.json`).
//!
//! `OUT/film.json`: the scene, camera, size, config, frames drawn and kept, the times, and the
//! presenter's stats over the recording (frames, GPU ms a frame, each pass's ms a frame).
#[path = "hosted_capture/live.rs"]
mod live;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::Parser;
use cubarium::sink::gpu::voxel::hosted::{HostedStats, PASS_NAMES};
use cubarium_voxel::World;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::Flora;
use live::{Live, Shot};
use serde_json::json;

#[derive(Parser)]
#[command(about = "Headless films and the far-zoom A/B of the hosted app's picture")]
struct Args {
    #[arg(long)]
    save: PathBuf,
    #[arg(long)]
    shots: PathBuf,
    #[arg(long)]
    scene: String,
    #[arg(long)]
    out: PathBuf,
    /// The app's presentation config (game/world/world_view.gd DEFAULT_CONFIG).
    #[arg(long, default_value = "config/desktop/terrarium.toml")]
    config: PathBuf,
    #[arg(long, default_value_t = 1920)]
    width: u32,
    #[arg(long, default_value_t = 1080)]
    height: u32,
    /// The fine models on, as the app's Settings default has them (`FINE_DEFAULT`).
    #[arg(long)]
    fine: bool,
    #[arg(long, default_value_t = 30.0)]
    settle: f64,
    #[arg(long, default_value_t = 20.0)]
    seconds: f64,
    #[arg(long, default_value = "near")]
    camera: String,
    #[arg(long, default_value = "far")]
    zoom_to: String,
    /// Run the world at speed 1 while recording (else paused, unless the scene runs it).
    #[arg(long)]
    run: bool,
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

/// The named shots of `hosted_capture --scenes` output: `shots`, then `look.shots`.
fn shots(path: &Path) -> Result<BTreeMap<String, Shot>> {
    let v: serde_json::Value = serde_json::from_reader(std::fs::File::open(path).with_context(|| format!("{path:?}"))?)?;
    let mut all = BTreeMap::new();
    for table in [&v["shots"], &v["look"]["shots"]] {
        if let Some(m) = table.as_object() {
            for (k, s) in m {
                all.insert(k.clone(), serde_json::from_value::<Shot>(s.clone())?);
            }
        }
    }
    Ok(all)
}

/// A real-time 60 fps film: raw RGBA frames piped to ffmpeg by a thread of its own.
struct Film {
    tx: Option<Sender<Arc<Vec<u8>>>>,
    writer: Option<std::thread::JoinHandle<Result<()>>>,
    child: Child,
    ticks: u64,
}

impl Film {
    fn start(path: &Path, size: (u32, u32)) -> Result<Film> {
        let mut child = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s"])
            .arg(format!("{}x{}", size.0, size.1))
            .args(["-r", "60", "-i", "-", "-c:v", "libx264", "-preset", "veryfast", "-crf", "12", "-pix_fmt", "yuv444p"])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .context("ffmpeg")?;
        let mut stdin = child.stdin.take().context("ffmpeg's stdin")?;
        let (tx, rx) = channel::<Arc<Vec<u8>>>();
        let writer = std::thread::spawn(move || -> Result<()> {
            for frame in rx {
                stdin.write_all(&frame)?;
            }
            Ok(())
        });
        Ok(Film { tx: Some(tx), writer: Some(writer), child, ticks: 0 })
    }

    /// The newest frame for every 60 Hz tick up to time `t`.
    fn advance(&mut self, t: f64, newest: &Option<Arc<Vec<u8>>>) -> Result<()> {
        let Some(f) = newest else { return Ok(()) };
        let due = (t * 60.0).floor() as u64;
        while self.ticks < due {
            self.tx.as_ref().context("film closed")?.send(f.clone()).map_err(|_| anyhow::anyhow!("the film writer stopped"))?;
            self.ticks += 1;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<u64> {
        drop(self.tx.take());
        if let Some(w) = self.writer.take() {
            w.join().map_err(|_| anyhow::anyhow!("the film writer panicked"))??;
        }
        let status = self.child.wait()?;
        anyhow::ensure!(status.success(), "ffmpeg failed: {status}");
        Ok(self.ticks)
    }
}

/// The `animals` shot: the 32 x 32 column cell with the most animals, framed close.
fn animals_shot(fauna: &Fauna) -> Option<Shot> {
    let mut cells: BTreeMap<(u32, u32), (u32, [f64; 3])> = BTreeMap::new();
    for a in fauna.view().animals {
        let e = cells.entry((a.site.x / 32, a.site.z / 32)).or_default();
        e.0 += 1;
        for (acc, v) in e.1.iter_mut().zip([a.site.x, a.site.y, a.site.z]) {
            *acc += f64::from(v);
        }
    }
    let (_, (n, sum)) = cells.into_iter().max_by_key(|(_, (n, _))| *n)?;
    let m = sum.map(|v| (v / f64::from(n)) as f32);
    Some(Shot { focus: [m[0] + 0.5, m[1] + 1.0, m[2] + 0.5], yaw_deg: 30.0, pitch_deg: 35.0, across: 48.0, perspective: false })
}

/// The presenter's work between two stats readings: free frames, GPU ms a frame and each
/// free pass's GPU ms a frame.
fn spent(a: &HostedStats, b: &HostedStats) -> serde_json::Value {
    let n = b.pass_free_n.saturating_sub(a.pass_free_n).max(1) as f64;
    let frames = b.free_frames.saturating_sub(a.free_frames);
    let passes: serde_json::Map<String, serde_json::Value> = PASS_NAMES.iter().enumerate()
        .filter(|(_, name)| name.starts_with("free_"))
        .map(|(i, name)| (name.to_string(), json!((b.passes[i] - a.passes[i]) / n)))
        .collect();
    json!({
        "free_frames": frames, "timed_frames": b.pass_free_n - a.pass_free_n,
        "free_gpu_ms_per_frame": (b.free_gpu_ms - a.free_gpu_ms) / frames.max(1) as f64,
        "passes_ms_per_frame": passes,
    })
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    let root = std::env::current_dir()?;
    let mut shots = shots(&args.shots)?;
    let size = (args.width, args.height);
    std::fs::create_dir_all(&args.out)?;
    let (world, flora, fauna) = load(&args.save)?;
    if let Some(s) = animals_shot(&fauna) {
        shots.insert("animals".into(), s);
    }
    let shot = *shots.get(&args.camera).with_context(|| format!("no shot {:?} in {:?}", args.camera, args.shots))?;
    let to = *shots.get(&args.zoom_to).with_context(|| format!("no shot {:?}", args.zoom_to))?;
    cubarium_gpu::wgpu_backend::allow_ray_queries(cfg!(feature = "rtx"));
    let device = cubarium::sink::gpu::voxel::warm::shared_gpu()?.name.clone();
    eprintln!("device: {device}");
    let t0 = Instant::now();
    let mut live = Live::open(&root.join(&args.config), &root, size, world, flora, fauna, true)?;
    live.host.set_fine_enabled(args.fine);
    live.pause_at(None, Duration::from_secs(240))?;
    live.first_frame(Duration::from_secs(240))?;
    live.aim(&shot.camera(size))?;
    live.run_for(args.settle)?;
    eprintln!("step3_film: settled after {:.1} s", t0.elapsed().as_secs_f64());
    let mut notes = serde_json::Map::new();

    if args.scene == "still-ab" {
        live.aim(&shot.camera(size))?;
        let near = live.settled(Duration::from_secs(2), Duration::from_millis(500), Duration::from_secs(20))?;
        cubarium_gpu::target::write_png(&args.out.join("near.png"), near.width, near.height, &near.rgba)?;
        live.aim(&to.camera(size))?;
        let far = live.settled(Duration::from_secs(2), Duration::from_millis(500), Duration::from_secs(20))?;
        cubarium_gpu::target::write_png(&args.out.join("far.png"), far.width, far.height, &far.rgba)?;
        live.run_for(2.0)?;
    }
    let far_zoom = to.camera(size).zoom;
    let near_zoom = shot.camera(size).zoom;
    let running = args.run || args.scene == "downpour";
    if running {
        live.session.console("speed 1");
        live.session.console("p off");
    }
    let record = args.scene != "still-ab";
    let mut film = if record { Some(Film::start(&args.out.join("film-raw.mp4"), size)?) } else { None };
    let mut newest: Option<Arc<Vec<u8>>> = None;
    let before = live.host.stats();
    let start = Instant::now();
    let mut last = start;
    let mut times = Vec::new();
    let mut fired = [false; 2];
    loop {
        let now = Instant::now();
        let t = now.duration_since(start).as_secs_f64();
        if t >= args.seconds {
            break;
        }
        if let Some(e) = live.host.error() {
            bail!("the renderer failed: {e}");
        }
        let dt = now.duration_since(last).as_secs_f32();
        last = now;
        match args.scene.as_str() {
            "orbit" | "still-ab" => live.host.free_orbit(12.0 * dt, 0.0),
            "zoom" => {
                live.host.free_orbit(12.0 * dt, 0.0);
                // A constant zoom rate from the near shot's zoom to the far one's over the film.
                live.host.free_zoom((far_zoom / near_zoom).powf(dt / args.seconds as f32));
            }
            "downpour" => {
                live.host.free_orbit(4.0 * dt, 0.0);
                if t >= 1.0 && !fired[0] {
                    fired[0] = true;
                    live.session.console("weather downpour");
                    notes.insert("downpour_at_s".into(), json!(t));
                }
            }
            "plan" => {
                if t >= 1.0 && !fired[0] {
                    fired[0] = true;
                    live.host.set_plan_mode(true);
                    notes.insert("plan_on_at_s".into(), json!(t));
                }
                if t >= args.seconds * 0.5 + 0.5 && !fired[1] {
                    fired[1] = true;
                    live.host.set_plan_mode(false);
                    notes.insert("plan_off_at_s".into(), json!(t));
                }
            }
            other => bail!("no scene {other:?} (orbit, zoom, plan, downpour, still-ab)"),
        }
        if let Some(f) = live.drain() {
            if record {
                newest = Some(Arc::new(f.rgba));
            }
            times.push(t);
        }
        if let Some(film) = film.as_mut() {
            film.advance(t, &newest)?;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let after = live.host.stats();
    if running {
        live.session.console("p on");
    }
    let film_frames = match film.take() {
        Some(f) => f.finish()?,
        None => 0,
    };
    let shown_rate = times.len() as f64 / args.seconds;
    eprintln!("step3_film: {} frames in {:.1} s ({shown_rate:.1}/s)", times.len(), args.seconds);
    std::fs::write(args.out.join("film.json"), serde_json::to_string_pretty(&json!({
        "device": device, "scene": args.scene, "camera": args.camera, "shot": shot, "zoom_to": args.zoom_to, "zoom_from_to": [near_zoom, far_zoom],
        "size": [size.0, size.1], "config": args.config, "fine": args.fine, "running": running, "seconds": args.seconds,
        "frames": times.len(), "film_frames_60fps": film_frames, "frames_per_s": shown_rate,
        "times_s": times, "notes": notes, "presenter": spent(&before, &after),
    }))?)?;
    live.close();
    Ok(())
}
