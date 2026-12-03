//! WATER-V2 (2026-10-25): the waters `free_water_capture` draws (`FWC_WATERS`) and its camera
//! paths (`FWC_MOTION`): each path's frames drawn once for every water, each 4K frame's centre
//! 1920 x 1080 (round the lake the camera frames) laid into a 2 x 2 grid under a label band
//! a row, straight into one x264 yuv444p CRF 12 MP4 (`OUT/motion/<path>.mp4`). The bands are
//! left dark for `FWC_MOTION_LABELS` (an RGBA PNG the grid's size, the job's) to be laid over.
//! The world is frozen; the clock runs at 30 fps of sim time, so the water moves.
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use cubarium::sink::gpu::voxel::VoxelGpuSink;
use cubarium_gpu::wgpu_backend::render_core::screen_water::ScreenWater;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, RenderCore, SkyLook};
use cubarium_voxel_sim::Sim;

/// A water to draw: its name and the look's screen water (`None`: today's).
pub type Arm = (String, Option<ScreenWater>);

/// The waters environment variable `var` names (comma-separated; `today` when unset).
pub fn arms(var: &str) -> Result<Vec<Arm>> {
    let list = std::env::var(var).unwrap_or_else(|_| "today".into());
    let arms: Vec<Arm> = list
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|n| match n {
            "today" => Ok((n.to_string(), None)),
            "weather" | "weather-calm" | "weather-windy" | "weather-storm" => Ok((n.to_string(), Some(ScreenWater::calm()))),
            other => ScreenWater::preset(other).map(|w| (other.to_string(), Some(w))).with_context(|| format!("{var}: no water {other:?}")),
        })
        .collect::<Result<_>>()?;
    ensure!(!arms.is_empty(), "{var} names no water");
    Ok(arms)
}

/// Resolve a weather arm through the same config as the app. Fixed/traced arms retain
/// their original path. Capture-only overrides are applied separately below.
pub fn look(base: CoreLook, water: Option<ScreenWater>, name: &str) -> Result<CoreLook> {
    let mut look = CoreLook { water_screen: water, water_weather: None, ..base };
    if name.starts_with("weather") {
        cubarium::voxel::WaterConfig::default().apply(&mut look)?;
    }
    Ok(look)
}

/// Frozen weather for the stills and timing rows. Rain is the renderer's real weather
/// input, eased before the row; the wind override bypasses only the packet target.
pub fn weather_arm(sink: &mut VoxelGpuSink, core: &mut RenderCore, name: &str, tick: u64) -> Result<()> {
    let state = match name {
        "weather-calm" => Some((0.0, cubarium_gpu::weather::Rain::Clear, 0.0)),
        "weather-windy" => Some((1.0, cubarium_gpu::weather::Rain::Clear, 0.0)),
        "weather-storm" => Some((1.75, cubarium_gpu::weather::Rain::Downpour, 0.0001)),
        _ => None,
    };
    core.set_water_weather_wind(state.map(|s| s.0));
    core.reset_water_weather();
    if let Some((_, rain, rate)) = state {
        sink.renderer_mut().set_weather(cubarium_gpu::weather::Weather {
            rain, rain_m_per_s: rate, cloud_cover: if rate > 0.0 { 1.0 } else { 0.0 },
            ..cubarium_gpu::weather::Weather::CLEAR_NOON
        });
        // Let existing sky/rain easing settle, using the frame clock, without sim ticks.
        sink.set_clock(tick, 0.0);
        sink.set_clock(tick + 300 * u64::from(cubarium_voxel::TICK_HZ), 0.0);
        sink.render()?;
    }
    Ok(())
}

/// Keep a shore in the central crop: follow the lake in four directions and focus on
/// its closest wet column before dry ground. The world is frozen throughout the sweep.
#[allow(dead_code)] // Also compiled by wrap_capture.
fn shore_focus(sink: &VoxelGpuSink, sim: &Sim, lake: [f32; 3]) -> [f32; 3] {
    let p = sink.params();
    let view = sim.world().view();
    let mut best = (p.width.max(p.depth), lake);
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        let mut previous = lake;
        for step in 1..p.width.max(p.depth) {
            let x = lake[0] as i32 + dx * step as i32;
            let z = lake[2] as i32 + dz * step as i32;
            if x < 0 || x >= p.width as i32 || z < 0 || z >= p.depth as i32 { break; }
            if !(0..p.height).any(|y| view.free_at(i64::from(x), y, z as u32) > 0.0) {
                if step < best.0 { best = (step, previous); }
                break;
            }
            previous = [x as f32 + 0.5, lake[1], z as f32 + 0.5];
        }
    }
    best.1
}

/// Forty seconds, one fixed lake/shore view. Stream 4K into ffmpeg; only the central
/// 1920x1080 crop plus a readable header is encoded, never a directory of raw frames.
#[allow(dead_code)] // Also compiled by wrap_capture.
pub fn weather_sweep(out: &Path, sink: &mut VoxelGpuSink, sim: &Sim, core: &mut RenderCore,
    lake: [f32; 3], fov: f32, size: (u32, u32)) -> Result<()> {
    ensure!(size == (3840, 2160), "weather sweep crops a 4K source");
    use cubarium_gpu::weather::{Rain, Weather};
    let lake = shore_focus(sink, sim, lake);
    let camera = CoreCamera::framing(lake, 25.0, 25.0, fov, 48.0, size);
    let look = look(cubarium::sink::gpu::voxel::hosted::free_cam::traced_four_samples(), None, "weather")?;
    let labels = [("CALM", 0, 5), ("BREEZY", 5, 11), ("WINDY", 11, 17),
        ("SHOWER", 17, 23), ("STORM", 23, 29), ("CALM - settling", 29, 40)];
    let mut filter = format!("crop=1920:1080,pad=1920:{}:0:{BAND}:color=0x121218", 1080 + BAND);
    for (name, start, end) in labels {
        filter.push_str(&format!(",drawtext=fontfile=/usr/share/fonts/noto/NotoSans-Bold.ttf:text='{name}':fontsize=64:fontcolor=0xffe678:x=32:y=22:enable='gte(t,{start})*lt(t,{end})'"));
    }
    let mut enc = Command::new("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y",
        "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "3840x2160", "-r", "30", "-i", "pipe:0",
        "-vf", &filter, "-filter_threads", "4", "-an", "-c:v", "libx264", "-threads", "4",
        "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv444p"])
        .arg(out.join("weather-sweep.mp4")).stdin(Stdio::piped()).spawn()?;
    let mut input = enc.stdin.take().context("weather encoder stdin")?;
    let tick0 = sim.world().tick() + 300 * u64::from(cubarium_voxel::TICK_HZ);
    sink.renderer_mut().set_weather(Weather::CLEAR_NOON);
    sink.set_clock(tick0, 0.0);
    core.reset_water_weather();
    core.reset_history();
    core.set_sky(SkyLook::for_camera(&camera));
    let result = (|| -> Result<()> {
        for frame in 0..1200u32 {
            let seconds = f64::from(frame) / 30.0;
            core.set_presentation_seconds(Some(seconds));
            let (wind, rain, rate) = if seconds < 5.0 { (0.0, Rain::Clear, 0.0) }
                else if seconds < 11.0 { (0.35, Rain::Clear, 0.0) }
                else if seconds < 17.0 { (1.0, Rain::Clear, 0.0) }
                else if seconds < 23.0 { (0.7, Rain::Shower, 0.00001) }
                else if seconds < 29.0 { (1.75, Rain::Downpour, 0.0001) }
                else { (0.0, Rain::Clear, 0.0) };
            core.set_water_weather_wind(Some(wind));
            sink.renderer_mut().set_weather(Weather { rain, rain_m_per_s: rate,
                cloud_cover: if rate > 0.0 { 1.0 } else { 0.0 }, ..Weather::CLEAR_NOON });
            let ticks = seconds * f64::from(cubarium_voxel::TICK_HZ);
            sink.set_clock(tick0 + ticks.floor() as u64, ticks.fract());
            let (gpu, renderer) = sink.renderer_parts();
            let (rgba, _) = core.render(gpu, renderer, &camera.view(size), look, size)?;
            input.write_all(&rgba)?;
        }
        Ok(())
    })();
    drop(input);
    let status = enc.wait()?;
    result?;
    ensure!(status.success(), "weather sweep encoder failed: {status}");
    core.set_water_weather_wind(None);
    Ok(())
}

/// Where the paths go: the deepest water's surface, the world's middle, the view's tilt, the
/// world's size, the field of view.
pub struct Scene {
    pub lake: [f32; 3],
    pub mid: [f32; 3],
    pub tilt: f32,
    pub world: (u32, u32, u32),
    pub fov: f32,
}

/// The height of the label band over each row of the grid, pixels.
pub const BAND: u32 = 120;
const CELL: (u32, u32) = (1920, 1080);

/// The foot of the tallest run of falling water (its lowest falling cell's floor), if any.
fn fall_foot(sim: &Sim, (w, h, d): (u32, u32, u32)) -> Option<([f32; 3], u32)> {
    let v = sim.world().view();
    let mut best: Option<([f32; 3], u32)> = None;
    for z in 0..d {
        for x in 0..w {
            let (mut run, mut foot) = (0u32, 0u32);
            for y in 1..h {
                if v.free_at(i64::from(x), y, z) <= 0.0 {
                    continue;
                }
                let below = v.material_at(i64::from(x), y - 1, z).is_solid();
                if !below && v.free_at(i64::from(x), y - 1, z) < 1.0 {
                    if run == 0 {
                        foot = y;
                    }
                    run += 1;
                }
            }
            if run >= 2 && best.is_none_or(|(_, r)| run > r) {
                best = Some(([x as f32 + 0.5, foot as f32, z as f32 + 0.5], run));
            }
        }
    }
    best
}

/// Stage `sim`'s world until its light is in (`free_water_capture`'s rule).
fn stage(sink: &mut VoxelGpuSink, sim: &Sim) -> Result<()> {
    loop {
        ensure!(sink.stage_world(sim.world(), sim.flora(), sim.fauna()), "the renderer refused a pack");
        if !sink.light_pending() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn encoder(out: &Path, path: &str, size: (u32, u32)) -> Result<std::process::Child> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s"])
        .arg(format!("{}x{}", size.0, size.1))
        .args(["-r", "30", "-i", "pipe:0"]);
    let labels = std::env::var_os("FWC_MOTION_LABELS");
    if let Some(l) = &labels {
        cmd.arg("-i").arg(l).args(["-filter_complex", "[0:v][1:v]overlay=0:0:format=auto[v]", "-map", "[v]"]);
    }
    cmd.args(["-an", "-c:v", "libx264", "-threads", "6", "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv444p"])
        .arg(out.join("motion").join(format!("{path}.mp4")))
        .stdin(Stdio::piped());
    cmd.spawn().context("start the clip's encoder (ffmpeg)")
}

/// Draw camera path `path` for every water in `arms` into `OUT/motion/<path>.mp4`; a line for
/// the log.
#[allow(clippy::too_many_arguments)]
pub fn capture(
    out: &Path,
    sink: &mut VoxelGpuSink,
    sim: &Sim,
    core: &mut RenderCore,
    scene: &Scene,
    arms: &[Arm],
    look: CoreLook,
    size: (u32, u32),
    path: &str,
    frames: u32,
) -> Result<String> {
    ensure!(size.0 >= CELL.0 && size.1 >= CELL.1, "the clips crop 1920 x 1080 from a picture at least that big");
    ensure!(frames >= 2, "a clip needs two frames");
    ensure!((1..=4).contains(&arms.len()), "the grid holds one to four waters");
    std::fs::create_dir_all(out.join("motion"))?;
    let (w, _, d) = scene.world;
    let fall = fall_foot(sim, scene.world);
    let close = fall.map_or(scene.lake, |(f, _)| f);
    let whole = w.max(d) as f32 * 1.1;
    let mut tick0 = sim.world().tick();
    let rain = path == "rain";
    if rain {
        // A shower over the frozen world (a capture-only override), eased in over two
        // minutes of sim time before the clip starts.
        sink.set_force_rain(true);
        stage(sink, sim)?;
        tick0 += 120 * u64::from(cubarium_voxel::TICK_HZ);
        sink.set_clock(tick0, 0.0);
        sink.render()?;
    }
    let grid = (2 * CELL.0, 2 * (BAND + CELL.1));
    let mut enc = encoder(out, path, grid)?;
    let mut input = enc.stdin.take().context("the encoder's input")?;
    let mut frame_buf = vec![0u8; (grid.0 * grid.1 * 4) as usize];
    core.reset_water_weather();
    let result = (|| -> Result<()> {
        for frame in 0..frames {
            // All arms in this output frame share one video timestamp.
            core.set_presentation_seconds(Some(f64::from(frame) / 30.0));
            let t = frame as f32 / (frames - 1) as f32;
            let lerp = |a: f32, b: f32| a + (b - a) * t;
            let camera = match path {
                "pan" => CoreCamera::framing([scene.lake[0] + (t - 0.5) * w as f32 * 0.15, scene.lake[1], scene.lake[2]], 0.0, scene.tilt, scene.fov, w as f32, size),
                "close" | "rain" => CoreCamera::framing(close, 25.0 + 20.0 * t, 25.0, scene.fov, 48.0, size),
                "zoom" => {
                    let at = [lerp(close[0], scene.mid[0]), lerp(close[1], scene.mid[1]), lerp(close[2], scene.mid[2])];
                    CoreCamera::framing(at, lerp(25.0, 0.0), lerp(25.0, scene.tilt), scene.fov, 48.0 * (whole / 48.0).powf(t), size)
                }
                other => bail!("FWC_MOTION: no path {other:?} (pan, close, zoom, rain)"),
            };
            let ticks = f64::from(frame) * f64::from(cubarium_voxel::TICK_HZ) / 30.0;
            sink.set_clock(tick0 + ticks.floor() as u64, ticks.fract());
            sink.render()?;
            core.set_sky(SkyLook::for_camera(&camera));
            let view = camera.view(size);
            frame_buf.fill(0);
            for (i, (_, water)) in arms.iter().enumerate() {
                let (gpu, renderer) = sink.renderer_parts();
                let (rgba, _) = core.render(gpu, renderer, &view, CoreLook { water_screen: *water, ..look }, size)?;
                let (cx, cy) = ((i as u32 % 2) * CELL.0, (i as u32 / 2) * (BAND + CELL.1) + BAND);
                let (x0, y0) = ((size.0 - CELL.0) / 2, (size.1 - CELL.1) / 2);
                for row in 0..CELL.1 {
                    let src = (((y0 + row) * size.0 + x0) * 4) as usize;
                    let dst = (((cy + row) * grid.0 + cx) * 4) as usize;
                    frame_buf[dst..dst + (CELL.0 * 4) as usize].copy_from_slice(&rgba[src..src + (CELL.0 * 4) as usize]);
                }
            }
            input.write_all(&frame_buf)?;
        }
        Ok(())
    })();
    drop(input);
    let status = enc.wait()?;
    if rain {
        sink.set_force_rain(false);
        stage(sink, sim)?;
    }
    result?;
    ensure!(status.success(), "the clip's encoder failed: {status}");
    Ok(format!(
        "motion {path}: {frames} frames at 30 fps, waters {:?}, lake {:?}, close at {close:?} ({}), 4K centre crops 1920x1080 in a 2x2 grid",
        arms.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(),
        scene.lake,
        fall.map_or_else(|| "no fall: the lake".to_string(), |(_, run)| format!("the foot of a {run}-cell fall"))
    ))
}
