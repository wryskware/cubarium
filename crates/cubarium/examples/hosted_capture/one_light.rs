//! Headless A/B measurements against one frozen hosted presentation.
use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use cubarium::sink::gpu::voxel::hosted::Hosted;
use cubarium_gpu::wgpu_backend::mesh_core::ShadeCap;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreView};
use serde_json::{Value, json};

#[derive(serde::Deserialize)]
struct Camera {
    focus: [f32; 3],
    yaw: f32,
    pitch: f32,
    zoom: f32,
    fov: f32,
}

impl Camera {
    fn view(&self) -> CoreCamera {
        CoreCamera::perspective(self.focus, self.yaw, self.pitch, self.fov, self.zoom)
    }
}

fn difference(a: &[u8], b: &[u8]) -> Value {
    let (mut changed, mut largest) = (0usize, 0u8);
    for (a, b) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        changed += usize::from(a[..3] != b[..3]);
        largest = largest.max((0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap());
    }
    json!({"changed": changed, "max_rgb_step": largest})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(super) enum Proof {
    Pictures,
    Specks,
    Times,
    Film,
    /// Work counts of the far camera, exact rule then one light (counting on).
    Counts,
}

type Images = [Vec<u8>; 3];

struct Strip {
    changed: i32,
    rgba: Vec<u8>,
    at: (usize, usize),
    pair: String,
}

// Reproject the old pixel centre at its measured axial depth into the new view. Count every
// visible surface with displacement < 0.1 pixel that changes any output RGB byte at that pixel.
fn crawl(a: &Images, b: &Images, surface: &[[u32; 4]], views: [CoreView; 2], size: (u32, u32),
         pair: &str, worst: &mut Vec<Strip>) -> Value {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let cols = width.div_ceil(64);
    let mut tiles = vec![0i32; cols * height.div_ceil(16)];
    let (mut tested, mut changed) = (0u32, [0u32; 3]);
    for (i, hit) in surface.iter().enumerate() {
        let depth = f32::from_bits(hit[2]);
        if hit[1] & 7 == 7 || !depth.is_finite() || depth <= 0.0 { continue; }
        let (x, y) = (i % width, i / width);
        let xy = [x as f32 + 0.5, y as f32 + 0.5];
        let (o, d) = views[0].rays.at(xy);
        let along: f32 = d.iter().zip(views[0].forward).map(|(a, b)| a * b).sum();
        let point = std::array::from_fn(|k| o[k] + d[k] * depth / along);
        let Some(q) = views[1].project(point, size) else { continue };
        if (xy[0] - q[0]).hypot(xy[1] - q[1]) >= 0.1 { continue; }
        tested += 1;
        for arm in 0..3 {
            let rgb = 4 * i..4 * i + 3;
            let moved = a[arm][rgb.clone()] != b[arm][rgb];
            changed[arm] += u32::from(moved);
            if moved && arm < 2 { tiles[(y / 16) * cols + x / 64] += if arm == 1 { 1 } else { -1 }; }
        }
    }
    let (tile, &score) = tiles.iter().enumerate().max_by_key(|(_, n)| **n).unwrap();
    let x = (tile % cols * 64).min(width - 64);
    let y = (tile / cols * 16).min(height - 16);
    let mut strip = Strip { changed: score, at: (x, y), pair: pair.into(), rgba: Vec::new() };
    for image in [&a[0], &b[0], &a[1], &b[1]] {
        for row in y..y + 16 {
            let start = 4 * (row * width + x);
            strip.rgba.extend_from_slice(&image[start..start + 4 * 64]);
        }
    }
    worst.push(strip);
    worst.sort_by_key(|s| std::cmp::Reverse(s.changed));
    worst.truncate(3);
    json!({"pair": pair, "eligible": tested, "exact": changed[0], "one": changed[1], "v1": changed[2]})
}

fn write_film(path: &Path, mut frame: impl FnMut(u32) -> Result<Vec<u8>>) -> Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    // Pipe each exact pose straight to the encoder. Raw 1440p frame dumps
    // would cost over 8 GiB for these ten seconds.
    let mut encoder = Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-n",
        "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "2560x1440", "-r", "60", "-i", "-",
        "-vf", "pad=iw:ih+150:0:150:black,drawtext=font=DejaVu Sans:text=World 5   |   One-light terrain   |   Far orbit:fontsize=46:fontcolor=white:x=30:y=45",
        "-c:v", "libx264", "-threads", "4", "-preset", "veryfast", "-pix_fmt", "yuv444p",
        "-crf", "12", "-movflags", "+faststart"]).arg(path)
        .stdin(Stdio::piped()).spawn().context("start orbit encoder")?;
    let mut pipe = encoder.stdin.take().context("encoder stdin")?;
    let encoded: Result<()> = (|| {
        for i in 0..600 {
            let rgba = frame(i)?;
            pipe.write_all(&rgba)?;
        }
        Ok(())
    })();
    drop(pipe);
    let status = encoder.wait()?;
    encoded?;
    ensure!(status.success(), "orbit encoder failed: {status}");
    Ok(())
}

pub(super) fn compare(host: &Hosted, size: (u32, u32), cameras: &Path, report: &Path, proof: Proof) -> Result<()> {
    ensure!(size.0 >= 64 && size.1 >= 16, "picture too small for motion strips");
    let cams: BTreeMap<String, Camera> = serde_json::from_slice(&std::fs::read(cameras)?)?;
    let dir = report.with_extension("frames");
    std::fs::create_dir_all(&dir)?;
    host.with_frozen_free_frame(|gpu, renderer, core, look| {
        let params = renderer.params();
        ensure!(params.shade_cap_texels == 1, "the configured arm must use one light");
        let legacy = ShadeCap { under_px: params.shade_cap_under_px, plants_under_px: params.shade_cap_plants_under_px,
                                ..ShadeCap::default() }.for_height(size.1);
        let v1 = ShadeCap { texels: 1, under_px: f32::MAX, classes: false, any_face: true, ..legacy };
        let model_count = core.fine_models().map_or(0, <[_]>::len);
        ensure!(host.fine_enabled() && model_count > 0, "fine models unavailable for comparison");
        eprintln!("frozen view: {} fine models", model_count);
        if proof == Proof::Specks || proof == Proof::Film {
            ensure!(size == (2560, 1440), "the orbit proof uses the 1440p reference camera");
            let camera = cams.get("far").context("missing far camera")?.view();
            let orbit = |i: u32| CoreCamera { yaw_deg: camera.yaw_deg + 12.0 * i as f32 / 60.0, ..camera };
            if proof == Proof::Specks {
                for i in 300..360 {
                    let view = orbit(i).view(size);
                    for (name, exact) in [("exact", true), ("one", false)] {
                        if exact { core.set_shade_cap(legacy); } else { core.use_configured_shade_cap(); }
                        let (rgba, _) = core.render(gpu, renderer, &view, look, size)?;
                        ensure!(core.hardware_sun_drawn(), "orbit lost hardware sun");
                        // The reference crop was cut from the encoded film with its 150-row
                        // header. Also keep the literal raw-picture box given in the brief.
                        for (prefix, y) in [("", 610), ("raw-", 760)] {
                            let crop: Vec<_> = rgba.chunks_exact(4 * 2560).skip(y).take(340)
                                .flat_map(|row| row[4 * 1380..4 * 1900].iter().copied()).collect();
                            cubarium_gpu::target::write_png(&dir.join(format!("{prefix}{name}-{i}.png")), 520, 340, &crop)?;
                        }
                    }
                }
            } else {
                write_film(&dir.join("orbit.mp4"), |i| {
                    let (rgba, _) = core.render(gpu, renderer, &orbit(i).view(size), look, size)?;
                    ensure!(core.hardware_sun_drawn(), "orbit lost hardware sun");
                    Ok(rgba)
                })?;
            }
            return Ok(());
        }
        if proof == Proof::Counts {
            let view = cams.get("far").context("missing far camera")?.view().view(size);
            core.set_counting(gpu, true);
            let mut counts = serde_json::Map::new();
            for (arm, exact) in [("exact", true), ("one", false)] {
                if exact { core.set_shade_cap(legacy); } else { core.use_configured_shade_cap(); }
                core.render(gpu, renderer, &view, look, size)?;
                let n = core.work_counts(gpu)?;
                ensure!(n.hardware_sun, "counted frame lost hardware sun");
                counts.insert(arm.into(), super::counts_json(&n));
            }
            core.set_counting(gpu, false);
            std::fs::write(dir.join("counts.json"), serde_json::to_vec_pretty(&counts)?)?;
            return Ok(());
        }
        if proof == Proof::Times {
            ensure!(gpu.name.contains("5090"), "pass times require the RTX 5090");
            let mut times = Vec::new();
            for step in 0..9 {
                let mut camera = cams["far"].view();
                camera.yaw_deg += step as f32 * 1.5;
                for arm in [step % 2, 1 - step % 2] {
                    if arm == 0 { core.set_shade_cap(legacy); } else { core.use_configured_shade_cap(); }
                    let (_, t) = core.render(gpu, renderer, &camera.view(size), look, size)?;
                    ensure!(core.hardware_sun_drawn(), "timed frame lost the hardware sun");
                    if step == 0 { continue; }
                    let t = t.context("GPU timestamps unavailable")?;
                    times.push(json!({"arm": arm, "step": step, "free_extra": t.extra,
                        "free_shade": t.shade, "free_primary": t.primary, "frame": t.frame() + t.resolve}));
                }
            }
            std::fs::write(dir.join("times.json"), serde_json::to_vec_pretty(&times)?)?;
            return Ok(());
        }
        let mut stills = Vec::new();
        let mut motion = Vec::new();
        let mut worst = Vec::new();
        for name in ["close", "mid", "far"] {
            let cam = cams.get(name).context("missing close/mid/far camera")?.view().view(size);
            let mut images = Vec::new();
            let mut counts = Vec::new();
            let mut exact_surface = Vec::new();
            let mut surface_changes = 0;
            core.set_counting(gpu, true);
            for (arm, cap) in [("exact", Some(legacy)), ("v1", Some(v1)), ("one", None), ("exact-repeat", Some(legacy))] {
                if let Some(c) = cap { core.set_shade_cap(c); } else { core.use_configured_shade_cap(); }
                let (rgba, _) = core.render(gpu, renderer, &cam, look, size)?;
                if arm == "exact" {
                    exact_surface = core.read_surface(gpu)?;
                } else if arm == "one" {
                    let one_surface = core.read_surface(gpu)?;
                    surface_changes = exact_surface.iter().zip(&one_surface).filter(|(a, b)| a != b).count();
                }
                let n = core.work_counts(gpu)?;
                ensure!(n.hardware_sun, "comparison lost hardware sun");
                counts.push(super::counts_json(&n));
                cubarium_gpu::target::write_png(&dir.join(format!("{name}-{arm}.png")), size.0, size.1, &rgba)?;
                images.push(rgba);
            }
            stills.push(json!({"camera": name, "one_vs_exact": difference(&images[2], &images[0]),
                "one_vs_v1": difference(&images[2], &images[1]), "exact_repeat": difference(&images[0], &images[3]),
                "surface_changes": surface_changes, "counts": counts}));
        }
        core.set_counting(gpu, false);
        for sweep in ["orbit", "zoom"] {
            for step in 0..8 {
                let mut camera = cams["far"].view();
                if sweep == "orbit" { camera.yaw_deg += step as f32 * 45.0; }
                else { camera.zoom *= 0.5 + step as f32 / 12.0; }
                let mut shifted = camera;
                if sweep == "orbit" { shifted.yaw_deg += 0.002; } else { shifted.zoom *= 1.00005; }
                let views = [camera.view(size), shifted.view(size)];
                let mut frames: [Images; 2] = Default::default();
                let mut surface = Vec::new();
                for (i, view) in views.iter().enumerate() {
                    // Paired at exactly the same orbit position; reverse order every pair.
                    for arm in [step % 2, 1 - step % 2, 2] {
                        match arm {
                            0 => core.set_shade_cap(legacy),
                            1 => core.use_configured_shade_cap(),
                            _ => core.set_shade_cap(v1),
                        }
                        let (pixels, _) = core.render(gpu, renderer, view, look, size)?;
                        frames[i][arm] = pixels;
                        if i == 0 && arm == 0 { surface = core.read_surface(gpu)?; }
                    }
                }
                motion.push(crawl(&frames[0], &frames[1], &surface, views, size, &format!("{sweep}-{step}"), &mut worst));
            }
        }
        let mut strips = Vec::new();
        for (i, strip) in worst.iter().enumerate() {
            cubarium_gpu::target::write_png(&dir.join(format!("crawl-{i}.png")), 64, 64, &strip.rgba)?;
            strips.push(json!({"pair": strip.pair, "xy": strip.at, "excess": strip.changed}));
        }
        let result = json!({"device": gpu.name, "size": size, "stills": stills, "motion": motion, "strips": strips});
        std::fs::write(dir.join("comparison.json"), serde_json::to_vec_pretty(&result)?)?;
        println!("ONE_LIGHT {}", dir.join("comparison.json").display());
        Ok(())
    })
}
