//! GROUNDCOVER-4 captures (a tool for one package, kept beside its stills in
//! `art/gen/runs/groundcover-2026-10-19/`): two worlds from one seed, A (stands: the switch
//! off) and B (the field drawn as tufts: the switch on), stepped side by side and drawn
//! headless (never a window).
//!
//! `zz_groundcover_capture OUT CONFIG_A CONFIG_B SEED PX STILLS [FILM]`
//!
//! - STILLS: comma list of sim minutes (0 = as founded): full rasters `OUT/{a,b}/m{MIN}.png`,
//!   and per still the windows of B's field holding the most meadow (springturf cover),
//!   shaded pad (velvetpad cover × (1 − light)), grazing (turf cover × defence) and cure
//!   (cured cover), as raster rects in `OUT/regions.txt` (`MIN NAME COL ROW W H SCORE`).
//! - FILM: `SPEED:FROM-TO[,FROM-TO…]`, sim minutes at SPEED × real time, 30 fps, A over B,
//!   full raster with a label band each, to `OUT/film.mp4` (x264 yuv444p crf 12). Each
//!   frame's tick is staged, at most 99 ticks apart, so a tuft's arrival grows in and every
//!   fade plays on the video's clock.
//!
//! `GC_THREADS` (default 4): simulation threads per world.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, Seeds, VoxelConfig, found as found_habitat, params_of};
use cubarium_voxel_flora::Species;
use cubarium_voxel_sim::{Sim, SimConfig};

const FPS: f64 = 30.0;
const BAND: u32 = 64;
const FONT: &str = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf";

fn config(path: &Path, px: u32) -> Result<VoxelConfig> {
    let text = std::fs::read_to_string(path).with_context(|| format!("{}", path.display()))?;
    let table: toml::Table = text.parse()?;
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    cfg.px_per_voxel = px;
    Ok(cfg)
}

fn world(cfg: &VoxelConfig, seed: u64, threads: usize) -> Result<Sim> {
    let t0 = Instant::now();
    let params = params_of(cfg, &[])?;
    let founded = found_habitat(
        &cfg.sim.world,
        &LayerConfig::new(&params, cfg.sim.world.voxel_m),
        cubarium_voxel_fauna::FaunaConfig::default().founder_counts(),
        Seeds::from(seed),
        false,
    );
    eprintln!("founded in {:.1} s (field {})", t0.elapsed().as_secs_f64(), founded.flora.config().groundcover_field);
    Ok(Sim::new(founded.world, founded.flora, founded.fauna, SimConfig::with_threads(threads), None))
}

fn sink(cfg: &VoxelConfig) -> Result<VoxelGpuSink> {
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    VoxelGpuSink::new(
        cfg,
        proj,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )
}

/// Stage `sim`'s tick with the presenter's clock at `film`.
fn stage(sink: &mut VoxelGpuSink, sim: &Sim, film: Instant) -> Result<()> {
    sink.set_presenter_clock(Some(film));
    sink.set_clock(sim.world().tick(), 0.0);
    loop {
        if !sink.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("the renderer refused a pack");
        }
        if !sink.light_pending() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn frame(sink: &mut VoxelGpuSink, tick: u64, film: Instant) -> Result<Vec<u8>> {
    sink.set_presenter_clock(Some(film));
    sink.set_clock(tick, 0.0);
    sink.render()?;
    sink.read_raster()
}

fn ffmpeg(path: &Path, w: u32, h: u32, labels: [&str; 2]) -> Result<Child> {
    let text = |t: &str, y: u32| format!("drawtext=fontfile={FONT}:text='{t}':fontcolor=white:fontsize=40:x=16:y={y}");
    let vf = format!("{},{}", text(labels[0], 12), text(labels[1], h / 2 + 12));
    Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s"])
        .arg(format!("{w}x{h}"))
        .args(["-r", "30", "-i", "-", "-vf"])
        .arg(vf)
        .args(["-c:v", "libx264", "-pix_fmt", "yuv444p", "-crf", "12", "-preset", "fast"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .context("starting ffmpeg")
}

/// The windows of B's field holding the most of each scene, as raster rects.
fn regions(sim: &Sim, proj: &Projection, m: f64, out: &mut impl Write) -> Result<()> {
    let flora = sim.flora().view();
    let c = sim.world().view().config.clone();
    let (ww, wd) = (64u32, 32u32);
    let names = ["meadow", "pad-under-trees", "grazed-lawn", "dry-brown"];
    // Per column `(x, z)`: each scene's score and the support height.
    let (w, d) = (c.width as usize, c.depth as usize);
    let mut score = vec![[0.0f64; 4]; w * d];
    let mut top = vec![0u32; w * d];
    for cell in flora.field.cells() {
        let i = cell.site.z as usize * w + cell.site.x as usize;
        top[i] = top[i].max(cell.site.y);
        for s in &cell.stocks {
            let sc = &mut score[i];
            match s.species {
                Species::Springturf => {
                    sc[0] += s.cover;
                    sc[2] += s.cover * s.defence;
                }
                Species::Velvetpad => sc[1] += s.cover * (1.0 - s.light.clamp(0.0, 1.0)),
                _ => {}
            }
            if s.cured {
                sc[3] += s.cover;
            }
        }
    }
    for (k, name) in names.iter().enumerate() {
        let mut best = (0u32, 0u32, -1.0f64);
        for z0 in (0..d.saturating_sub(wd as usize)).step_by(4) {
            for x0 in (0..w.saturating_sub(ww as usize)).step_by(8) {
                let mut s = 0.0;
                for z in z0..z0 + wd as usize {
                    for x in x0..x0 + ww as usize {
                        s += score[z * w + x][k];
                    }
                }
                if s > best.2 {
                    best = (x0 as u32, z0 as u32, s);
                }
            }
        }
        let (x0, z0, s) = best;
        let mut y = 0;
        for z in z0..z0 + wd {
            for x in x0..x0 + ww {
                y = y.max(top[z as usize * w + x as usize]);
            }
        }
        let (col0, row_far, _, _) = proj.front_rect(i64::from(x0), y, z0 + wd);
        let (col1, row_near, px, _) = proj.front_rect(i64::from(x0 + ww), y, z0);
        let rows_up = 24 * px as i32;
        let row0 = (row_far - rows_up).max(0);
        writeln!(out, "{m} {name} {col0} {row0} {} {} {s:.2}", col1 - col0, row_near + 4 * px as i32 - row0)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 6 {
        bail!("zz_groundcover_capture OUT CONFIG_A CONFIG_B SEED PX STILLS [SPEED:FROM-TO,...]");
    }
    let out = PathBuf::from(&a[0]);
    let px: u32 = a[4].parse()?;
    let (cfg_a, cfg_b) = (config(Path::new(&a[1]), px)?, config(Path::new(&a[2]), px)?);
    let seed: u64 = a[3].parse()?;
    let mut stills: Vec<f64> = a[5].split(',').filter(|s| !s.is_empty()).map(|m| m.parse()).collect::<Result<_, _>>()?;
    stills.sort_by(f64::total_cmp);
    let (speed, segments): (f64, Vec<(f64, f64)>) = match a.get(6) {
        Some(spec) => {
            let (sp, segs) = spec.split_once(':').context("FILM is SPEED:FROM-TO,...")?;
            let segs = segs
                .split(',')
                .map(|s| {
                    let (f, t) = s.split_once('-').context("a segment is FROM-TO")?;
                    Ok((f.parse()?, t.parse()?))
                })
                .collect::<Result<Vec<(f64, f64)>>>()?;
            (sp.parse()?, segs)
        }
        None => (1.0, Vec::new()),
    };
    let hz = f64::from(cubarium_voxel::TICK_HZ);
    let per_frame = speed * hz / FPS;
    if !segments.is_empty() && per_frame >= 99.0 {
        bail!("speed {speed}: {per_frame} ticks a frame would jump the plant pass's grow-in (99 at most)");
    }
    let threads: usize = std::env::var("GC_THREADS").ok().and_then(|t| t.parse().ok()).unwrap_or(4);
    for arm in ["a", "b"] {
        std::fs::create_dir_all(out.join(arm))?;
    }
    let mut regions_out = std::fs::File::create(out.join("regions.txt"))?;
    let t0 = Instant::now();
    let mut sims = [world(&cfg_a, seed, threads)?, world(&cfg_b, seed, threads)?];
    let mut sinks = [sink(&cfg_a)?, sink(&cfg_b)?];
    let proj = Projection::new(cfg_b.tilt_degrees, cfg_b.px_per_voxel, cfg_b.raster_height, &cfg_b.sim.world)?;
    let tick_of = |min: f64| (min * 60.0 * hz).round() as u64;
    let film0 = Instant::now();
    let end = stills.iter().copied().chain(segments.iter().map(|s| s.1)).fold(0.0, f64::max);
    let (rw, rh) = (sinks[0].params().raster_w, sinks[0].params().raster_h);
    let (ow, oh) = (rw, 2 * (rh + BAND));
    let mut ff: Option<Child> = None;
    let mut video_k = 0u64;
    // The video clock: real seconds of video so far; stills sit 30 s past it so every
    // fade has settled.
    let mut next_still = 0usize;
    let mut seg = 0usize;
    let mut seg_frames = 0u64;
    // Minutes count from the founded world (founding steps the world's clock).
    let tick0 = sims[0].world().tick();
    eprintln!("founded ticks: a {} b {}", tick0, sims[1].world().tick());
    loop {
        let tick = sims[0].world().tick();
        let min = (tick - tick0) as f64 / (60.0 * hz);
        let video = |k: u64| film0 + Duration::from_secs_f64(k as f64 / FPS);
        while next_still < stills.len() && tick - tick0 >= tick_of(stills[next_still]) {
            let m = stills[next_still];
            next_still += 1;
            let at = video(video_k) + Duration::from_secs(30);
            for (j, arm) in ["a", "b"].into_iter().enumerate() {
                stage(&mut sinks[j], &sims[j], at)?;
                let rgba = frame(&mut sinks[j], sims[j].world().tick(), at)?;
                cubarium_gpu::target::write_png(&out.join(arm).join(format!("m{m}.png")), rw, rh, &rgba)?;
            }
            regions(&sims[1], &proj, m, &mut regions_out)?;
            let f = |s: &Sim| s.flora().view().stands.len();
            eprintln!(
                "still m{m}: tick {tick} stands a {} b {} field cells b {} ({:.0} s)",
                f(&sims[0]),
                f(&sims[1]),
                sims[1].flora().view().field.cells().len(),
                t0.elapsed().as_secs_f64()
            );
        }
        while seg < segments.len() && min >= segments[seg].1 {
            seg += 1;
            seg_frames = 0;
        }
        if seg < segments.len() && min >= segments[seg].0 {
            let start = tick0 + tick_of(segments[seg].0);
            if (seg_frames as f64) * per_frame <= (tick - start) as f64 {
                let at = video(video_k);
                let ff = match &mut ff {
                    Some(c) => c,
                    None => ff.insert(ffmpeg(
                        &out.join("film.mp4"),
                        ow,
                        oh,
                        ["STANDS (main, switch off)", "FIELD AS TUFTS (branch, switch on)"],
                    )?),
                };
                let mut buf = vec![0u8; (ow * oh * 4) as usize];
                for px in buf.chunks_exact_mut(4) {
                    px.copy_from_slice(&[16, 16, 24, 255]);
                }
                for j in 0..2 {
                    stage(&mut sinks[j], &sims[j], at)?;
                    let rgba = frame(&mut sinks[j], sims[j].world().tick(), at)?;
                    let y0 = j as u32 * (rh + BAND) + BAND;
                    let row = (rw * 4) as usize;
                    for y in 0..rh {
                        let d = ((y0 + y) * ow * 4) as usize;
                        let s = (y * rw * 4) as usize;
                        buf[d..d + row].copy_from_slice(&rgba[s..s + row]);
                    }
                }
                ff.stdin.as_mut().context("ffmpeg stdin")?.write_all(&buf)?;
                video_k += 1;
                seg_frames += 1;
                if video_k % 150 == 0 {
                    eprintln!("film: {video_k} frames, min {min:.1} ({:.0} s)", t0.elapsed().as_secs_f64());
                }
            }
        }
        if min >= end && next_still >= stills.len() {
            break;
        }
        for s in &mut sims {
            s.step();
        }
    }
    if let Some(mut c) = ff {
        drop(c.stdin.take());
        c.wait()?;
    }
    eprintln!("done in {:.1} s", t0.elapsed().as_secs_f64());
    Ok(())
}
