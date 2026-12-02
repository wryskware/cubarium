//! Headless World 5 shadow-map comparisons. All cameras are taken from the supplied JSON.
#[path = "hosted_capture/live.rs"]
mod live;
#[path = "hosted_capture/shadow.rs"]
mod shadow;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use clap::Parser;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, Projection};
use cubarium_voxel::World;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::Flora;
use live::Live;
use serde_json::json;

#[derive(Parser)]
#[command(about = "Stills and a film of the sun map variants, headless")]
struct Args {
    #[arg(long, default_value = "config/desktop/terrarium-wide.toml")]
    config: PathBuf,
    #[arg(long)]
    save: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value_t = 2560)]
    width: u32,
    #[arg(long, default_value_t = 1440)]
    height: u32,
    #[arg(long, value_delimiter = ',', default_value = "today,map_plants,map_all,map_plants_coarse,map_all_coarse,map_plants_1024,map_all_1024,map_plants_coarse_1024,map_all_coarse_1024,today@end")]
    variants: Vec<String>,
    /// Cameras from an earlier run (`cameras.json`), so another size draws the same views.
    #[arg(long)]
    cameras: Option<PathBuf>,
    #[arg(long, default_value_t = 2.5)]
    mid: f32,
    #[arg(long, default_value_t = 8.0)]
    close: f32,
    /// The longest wait for a variant's hardware sun and lighting, seconds.
    #[arg(long, default_value_t = 120.0)]
    ready: f64,
    /// Variants to film in turn, for example `--film today,map_all`.
    #[arg(long, value_delimiter = ',')]
    film: Vec<String>,
    #[arg(long, default_value_t = 10.0)]
    seconds: f64,
    #[arg(long, default_value_t = 60)]
    fps: u32,
    #[arg(long)]
    no_warm: bool,
    /// Replay the ground-cover knob from the exact same bound terrain, plants and water.
    #[arg(long)]
    ground_pair: bool,
    /// Step the simulation through one low-sun hour at a fixed camera for the film.
    #[arg(long)]
    sun_hour: bool,
    /// Film a configured solar hour over the frozen save, starting at this game hour.
    #[arg(long, requires = "sun_hour")]
    sun_start_hour: Option<f64>,
    /// Game hours to cross in the frozen-day capture (one real-time hour segment is 300 s on World 5).
    #[arg(long, default_value_t = 1.)]
    sun_span_hours: f64,
    /// Take the stills under the configured sun at this game hour over the frozen save.
    #[arg(long)]
    still_hour: Option<f64>,
    /// The day clock's wall time, unix seconds: a `local` day clock follows the real time, so
    /// pictures taken minutes apart have the sun in another place unless it is pinned.
    #[arg(long)]
    wall: Option<f64>,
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

/// The middle of the densest 32 x 32 block of plant stands, two cells over their sites
/// (`hosted_capture`'s forest).
fn forest(world: &World, flora: &Flora) -> Option<[f32; 3]> {
    let view = world.view();
    let mut cells: BTreeMap<(u32, u32), (u32, [f64; 3])> = BTreeMap::new();
    for s in flora.view().stands {
        let e = cells.entry((s.site.x / 32, s.site.z / 32)).or_default();
        e.0 += 1;
        for (acc, v) in e.1.iter_mut().zip([s.site.x, s.site.y, s.site.z]) {
            *acc += f64::from(v);
        }
    }
    let (_, (n, sum)) = cells.iter().max_by_key(|(_, (n, _))| *n)?;
    let m = sum.map(|v| v / f64::from(*n));
    Some([(m[0] as f32 + 0.5).min(view.config.width as f32), m[1] as f32 + 2.0, (m[2] as f32 + 0.5).min(view.config.depth as f32)])
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Cam {
    focus: [f32; 3],
    yaw: f32,
    pitch: f32,
    zoom: f32,
    /// The vertical field of view, degrees; `None` orthographic.
    fov: Option<f32>,
}

impl Cam {
    fn of(c: &CoreCamera) -> Self {
        let fov = match c.projection {
            Projection::Perspective { fov_y_deg } => Some(fov_y_deg),
            Projection::Orthographic => None,
        };
        Self { focus: c.focus, yaw: c.yaw_deg, pitch: c.pitch_deg, zoom: c.zoom, fov }
    }

    fn camera(&self, base: &CoreCamera) -> CoreCamera {
        CoreCamera {
            focus: self.focus,
            yaw_deg: self.yaw,
            pitch_deg: self.pitch,
            zoom: self.zoom,
            projection: self.fov.map_or(Projection::Orthographic, |f| Projection::Perspective { fov_y_deg: f }),
            ..*base
        }
    }

    /// A face texel's size in pixels at the focus, on a picture `rows` tall, `s` texels a voxel.
    fn texel_px(&self, s: u32, rows: u32) -> f32 {
        let tall = match self.fov {
            Some(f) => 2.0 * self.zoom * (f.to_radians() * 0.5).tan(),
            None => self.zoom,
        };
        rows as f32 / (s as f32 * tall)
    }
}

/// A counted frame (`Hosted::free_count_next`), drawn as the paused world stands.
fn counted(live: &mut Live) -> Result<cubarium_gpu::wgpu_backend::render_core::WorkCounts> {
    live.host.free_count_next();
    let start = Instant::now();
    loop {
        if let Some(c) = live.host.free_take_counts() {
            return Ok(c);
        }
        ensure!(start.elapsed() < Duration::from_secs(30), "the counted frame never came");
        live.drain();
        // A paused world draws only when something changes: a hair of orbit asks a frame.
        live.host.free_orbit(1e-4, 0.0);
        std::thread::sleep(Duration::from_millis(5));
        live.host.free_orbit(-1e-4, 0.0);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Frames for `seconds`, each asked by a hair of orbit there and back (a paused world draws
/// only when something changes).
fn draw_for(live: &mut Live, seconds: f64) -> Result<u64> {
    let until = Instant::now() + Duration::from_secs_f64(seconds);
    let (mut n, mut sign) = (0, 1.0f32);
    while Instant::now() < until {
        live.host.free_orbit(sign * 1e-4, 0.0);
        sign = -sign;
        n += u64::from(live.drain().is_some());
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(n)
}

/// Variant `name` drawn: its edit made, then frames until (bounded) a counted frame traced
/// its sun in hardware and the newest frame's lighting is ready. Returns the seconds taken.
fn ready(live: &mut Live, name: &str, timeout: f64) -> Result<f64> {
    live.host.free_edit_look(shadow::edit(look_of(name))?);
    let start = Instant::now();
    loop {
        draw_for(live, 1.0)?;
        let c = counted(live)?;
        // The sky plane is baked over frames (a whole bake ~3,400 at World 5's size) and a
        // paused world draws only when something changes: frames are asked until it is done.
        let lit = live.latest.as_ref().is_some_and(|f| f.lighting_ready) && !live.host.stats().unlit;
        if c.hardware_sun == shadow::path(look_of(name))?.hardware() && lit && !live.host.shadow_map_pending() {
            return Ok(start.elapsed().as_secs_f64());
        }
        ensure!(start.elapsed().as_secs_f64() < timeout,
            "variant {name}: no hardware sun ({}) or lighting ({lit}) in {timeout} s", c.hardware_sun);
    }
}

/// A variant's look: its name up to an `@` (`v0@end`: today's again, filed apart).
fn look_of(name: &str) -> &str {
    name.split('@').next().unwrap_or(name)
}

/// Require the requested tick, submitted camera and shadow path in the same returned frame.
fn frame_at(live: &mut Live, want: &CoreCamera, tick: u64, variant: &str, day: Option<[f32; 3]>) -> Result<(cubarium::sink::gpu::voxel::hosted::HostedFrame, bool)> {
    let sun = shadow::path(look_of(variant))?;
    let start = Instant::now();
    loop {
        live.drain();
        if live.latest.as_ref().is_some_and(|f| f.tick == tick && f.capture_day == day)
            && let Some((shown,path)) = live.latest.as_ref().and_then(|f| f.capture_view)
            && path == sun
            && live::close(&shown, want, 1e-4)
        {
            return Ok((live.latest.clone().expect("a frame"), true));
        }
        if start.elapsed() > Duration::from_secs(3) {
            anyhow::bail!("no new frame matched tick {tick} and the requested camera");
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let mut args = Args::parse();
    args.variants.retain(|v| !v.is_empty());
    args.film.retain(|v| !v.is_empty());
    ensure!(!args.sun_hour || args.sun_start_hour.is_some() || args.film.len() == 1, "each moving-sun film starts from the saved tick and takes one variant");
    let root = std::env::current_dir()?;
    for v in args.variants.iter().chain(args.film.iter()) {
        shadow::edit(look_of(v)).map(drop)?;
    }
    let (mut world, flora, fauna) = load(&args.save)?;
    if args.wall.is_some() {
        world.set_wall_clock(args.wall);
    }
    let day = {
        let d = &world.config().day;
        let sun = d.sun(world.tick(), args.wall);
        json!({"mode": format!("{:?}", d.mode), "wall": args.wall, "phase": sun.phase, "elevation": sun.elevation})
    };
    eprintln!("shadow_look: day {day}");
    let wood = forest(&world, &flora).context("no plant stands in the save")?;
    let clock = world.config().day.clone();
    let ticks_per_hour = world.config().day.length_min * 60.0 * f64::from(cubarium_voxel::TICK_HZ) / 24.0;
    let size = (args.width, args.height);
    std::fs::create_dir_all(&args.out)?;
    let t0 = Instant::now();
    let mut live = Live::open(&root.join(&args.config), &root, size, world, flora, fauna, !args.no_warm)?;
    // The fine models on, as the app's Settings default has them (`hosted_vram --fine`).
    live.host.set_fine_enabled(true);
    let tick = live.pause_at(None, Duration::from_secs(240))?;
    live.first_frame(Duration::from_secs(240))?;
    eprintln!("shadow_look: paused at tick {tick}, first frame after {:.1} s", t0.elapsed().as_secs_f64());
    let base = live.host.free_camera().context("the free camera was not framed")?;
    let cams: BTreeMap<String, Cam> = match &args.cameras {
        Some(f) => serde_json::from_slice(&std::fs::read(f)?)?,
        None => {
            let far = Cam::of(&base);
            let near = |k: f32| Cam { focus: wood, zoom: far.zoom / k, ..far };
            BTreeMap::from([("far".to_string(), far), ("mid".to_string(), near(args.mid)), ("close".to_string(), near(args.close))])
        }
    };
    if args.cameras.is_none() {
        std::fs::write(args.out.join("cameras.json"), serde_json::to_vec_pretty(&cams)?)?;
    }
    let mut stills = Vec::new();
    let still_day = args.still_hour.map(|hour| {
        let (rise, set) = clock.cycle_rise_set();
        let sun = cubarium_voxel::weather::Sun::at(&clock, hour / 24., rise, set);
        [sun.phase as f32, sun.daylight as f32, sun.elevation as f32]
    });
    live.host.free_edit_look(|look| look.capture_day = still_day);
    for v in &args.variants {
        let waited = ready(&mut live, v, args.ready)?;
        eprintln!("shadow_look: {v} ready after {waited:.1} s");
        for (name, cam) in &cams {
            let want = cam.camera(&base);
            let away = CoreCamera { yaw_deg: want.yaw_deg + 0.25, ..want };
            live.host.free_place(away);
            frame_at(&mut live, &away, tick,v,still_day)?;
            live.host.free_place(want);
            // A cached map owes the tiles a new view reaches before its picture is complete.
            ready(&mut live, v, args.ready)?;
            live.host.free_place(want);
            let (f, on) = frame_at(&mut live, &want, tick,v,still_day)?;
            let path = args.out.join(format!("{v}-{name}.png"));
            cubarium_gpu::target::write_png(&path, f.width, f.height, &f.rgba)?;
            stills.push(json!({"variant": v, "camera": name, "png": path, "tick": f.tick, "camera_matched": on,
                "texel_px": cam.texel_px(f.s.max(1), f.height), "s": f.s, "ready_s": waited}));
        }
    }
    if args.ground_pair {
        let v = "map_all_cached_ground";
        ready(&mut live,v,args.ready)?;
        for (name,cam) in &cams {
            let want = cam.camera(&base);
            live.host.free_place(want);
            frame_at(&mut live,&want,tick,v,None)?;
            let images = live.host.shadow_ground_pair(want,size)?;
            for (rgba,tag) in images.iter().zip(["casts","omitted","repeat"]) {
                cubarium_gpu::target::write_png(&args.out.join(format!("ground-{tag}-{name}.png")),size.0,size.1,rgba)?;
            }
        }
    }
    if !args.variants.is_empty() {
        std::fs::write(args.out.join("stills.json"), serde_json::to_vec_pretty(&json!({"tick": tick, "day": day, "size": [size.0, size.1], "stills": stills}))?)?;
    }
    if std::env::var_os("CUBARIUM_SHADOW_COUNTS").is_some() {
        let counts = live.host.shadow_species_counts()?;
        std::fs::write(args.out.join("plant-counts.json"),serde_json::to_vec(&counts)?)?;
    }
    for v in &args.film {
        live.host.free_edit_look(|look| look.capture_day = None);
        let waited = ready(&mut live, v, args.ready)?;
        let far = cams["far"].camera(&base);
        let away = CoreCamera { yaw_deg: far.yaw_deg + 0.25, ..far };
        live.host.free_place(away);
        frame_at(&mut live, &away, tick,v,None)?;
        let motion = if args.sun_hour { "low-sun-hour" } else { "far-orbit" };
        let path = args.out.join(format!("film-{v}-{motion}.mp4"));
        let mut ffmpeg = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", size.0, size.1)])
            .args(["-r", &args.fps.to_string(), "-i", "-", "-c:v", "libx264", "-preset", "fast", "-crf", "12", "-pix_fmt", "yuv444p"])
            .args(["-vf", &format!("pad=iw:ih+64:0:64:black,drawtext=text='{v}   {motion}':fontcolor=white:fontsize=38:x=24:y=8")])
            .arg(&path)
            .stdin(Stdio::piped())
            .spawn()
            .context("ffmpeg")?;
        let mut pipe = ffmpeg.stdin.take().context("ffmpeg's stdin")?;
        let n = (args.seconds * f64::from(args.fps)).round() as u32;
        let mut missed = 0;
        let start = Instant::now();
        for i in 0..n {
            let want = if args.sun_hour { far } else { CoreCamera { yaw_deg: far.yaw_deg + 12.0 * i as f32 / args.fps as f32, ..far } };
            let phase_sample = args.sun_start_hour.map(|hour| {
                let phase = (hour + args.sun_span_hours * f64::from(i) / f64::from(n.saturating_sub(1).max(1))) / 24.;
                let (rise, set) = clock.cycle_rise_set();
                let sun = cubarium_voxel::weather::Sun::at(&clock, phase, rise, set);
                [sun.phase as f32, sun.daylight as f32, sun.elevation as f32]
            });
            if phase_sample.is_some() { live.host.free_edit_look(|look| look.capture_day = phase_sample); }
            let want_tick = if args.sun_hour && phase_sample.is_none() {
                let goal = tick + (f64::from(i) * ticks_per_hour / f64::from(n.saturating_sub(1).max(1))).round() as u64;
                live.pause_at(Some(goal), Duration::from_secs(30))?;
                goal
            } else { tick };
            live.host.free_place(want);
            if i == 0 && phase_sample.is_some() {
                // Start the sweep from the requested hour with a complete projection.
                frame_at(&mut live,&want,want_tick,v,phase_sample)?;
                ready(&mut live,v,args.ready)?;
                live.host.free_place(want);
            }
            let (f, on) = frame_at(&mut live, &want, want_tick,v,phase_sample)?;
            missed += u32::from(!on);
            pipe.write_all(&f.rgba)?;
        }
        drop(pipe);
        ensure!(ffmpeg.wait()?.success(), "ffmpeg failed");
        std::fs::write(args.out.join(format!("film-{v}-{motion}.json")), serde_json::to_vec_pretty(&json!({
            "variant": v, "frames": n, "fps": args.fps, "degrees_a_second": if args.sun_hour {0.0} else {12.0}, "frames_not_matched": missed,
            "sun_start_hour": args.sun_start_hour, "sun_span_hours": args.sun_span_hours, "real_seconds_per_game_hour": clock.length_min * 60. / 24., "ready_s": waited, "seconds_taken": start.elapsed().as_secs_f64(), "tick": tick,
        }))?)?;
        eprintln!("shadow_look: film {v}: {n} frames, {missed} not matched, {:.1} s", start.elapsed().as_secs_f64());
    }
    live.close();
    Ok(())
}
