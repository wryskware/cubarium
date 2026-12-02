//! FAR-COVER-2: the far level of the plant cells against every cell drawn, on one paused feed
//! under the cached sun: per camera pose, a still of each arm (the temporal resolve run to rest
//! on a still camera), the pair side by side under a header, 1:1 crops where the handover
//! falls, and the picks the far level answers; or a 60 pictures-a-second far orbit, each arm
//! with its own history, side by side.
use super::live::Live;
use anyhow::{Context, Result, ensure};
use cubarium_gpu::wgpu_backend::life_feed::plant_pick_slot;
use cubarium_gpu::wgpu_backend::render_core::life::plant_far::FarSettings;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, RenderCore};
use std::{collections::BTreeMap, io::{Read, Write}, path::Path, process::{Command, Stdio}};

#[derive(serde::Deserialize)]
struct Pose {
    focus: [f32; 3],
    yaw: f32,
    pitch: f32,
    fov: f32,
    zoom: f32,
}

/// An arm: its label and its far level (`None`: every cell).
pub type Arm = (String, Option<FarSettings>);

const HEADER: u32 = 96;
const STILL_FRAMES: u32 = 24;

fn scene(look: &CoreLook, size: (u32, u32)) -> (u32, u32) {
    match look.temporal {
        Some(t) => {
            let dim = |n: u32| (n as f32 / t.render_ratio.clamp(1., 2.)).round().max(1.) as u32;
            (dim(size.0), dim(size.1))
        }
        None => size,
    }
}

/// Side-by-side labelled pictures through ffmpeg (one PNG, or the film's encoder input).
fn labels(width: u32, names: &[&str]) -> String {
    let mut f = format!("pad=iw:ih+{HEADER}:0:{HEADER}:color=0x18191c");
    for (i, n) in names.iter().enumerate() {
        let text = n.replace(':', "\\:").replace('\'', "");
        f += &format!(",drawtext=text='{text}':x={}:y=20:fontsize=52:fontcolor=white", i as u32 * width + 30);
    }
    f
}

fn sheet(path: &Path, rgba: &[u8], size: (u32, u32), names: &[&str]) -> Result<()> {
    let mut child = Command::new("ffmpeg").args(["-nostdin", "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s",
        &format!("{}x{}", size.0, size.1), "-i", "-", "-vf", &labels(size.0 / names.len() as u32, names), "-frames:v", "1"])
        .arg(path).stdin(Stdio::piped()).spawn()?;
    child.stdin.take().context("sheet input")?.write_all(rgba)?;
    ensure!(child.wait()?.success(), "ffmpeg failed writing {}", path.display());
    Ok(())
}

/// Pictures side by side: each `w x h`, `pics` in order.
fn beside(pics: &[&[u8]], w: u32, h: u32) -> Vec<u8> {
    let row = w as usize * 4;
    let mut out = vec![0u8; row * pics.len() * h as usize];
    for (y, dst) in out.chunks_exact_mut(row * pics.len()).enumerate() {
        for (i, p) in pics.iter().enumerate() {
            dst[i * row..(i + 1) * row].copy_from_slice(&p[y * row..(y + 1) * row]);
        }
    }
    out
}

fn crop(rgba: &[u8], size: (u32, u32), at: (u32, u32), c: (u32, u32)) -> Vec<u8> {
    let mut out = Vec::with_capacity((c.0 * c.1 * 4) as usize);
    for y in at.1..at.1 + c.1 {
        let s = ((y * size.0 + at.0) * 4) as usize;
        out.extend_from_slice(&rgba[s..s + (c.0 * 4) as usize]);
    }
    out
}

/// Render `look` on `view` until the far level has built every brick (at most 400 frames).
fn far_ready(gpu: &cubarium_gpu::Gpu, r: &cubarium_gpu::VoxelRenderer, core: &mut RenderCore,
             view: &cubarium_gpu::wgpu_backend::render_core::CoreView, look: CoreLook, size: (u32, u32)) -> Result<u32> {
    let mut n = 0;
    while core.far_cover_waiting() > 0 && n < 400 {
        core.render(gpu, r, view, look, size)?;
        n += 1;
    }
    ensure!(core.far_cover_waiting() == 0, "the far level still has {} bricks to build", core.far_cover_waiting());
    Ok(n)
}

pub fn capture(live: &mut Live, out: &Path, cameras: &Path, arms: &[Arm], film: bool) -> Result<()> {
    let poses: BTreeMap<String, Pose> = serde_json::from_slice(&std::fs::read(cameras)?)?;
    std::fs::create_dir_all(out)?;
    let size = live.size;
    for (name, pose) in poses {
        if film && name != "far" { continue; }
        let cam = CoreCamera::perspective(pose.focus, pose.yaw, pose.pitch, pose.fov, pose.zoom);
        live.host.free_place(cam);
        live.run_for(0.5)?;
        live.host.with_frozen_free_view(cam, size, |gpu, r, core, look| {
            core.set_presentation_seconds(Some(0.0));
            core.set_fine_clock(0.0);
            let view = cam.view(size);
            for _ in 0..128 {
                core.render(gpu, r, &view, look, size)?;
                if !core.shadow_work_pending() { break; }
            }
            ensure!(!core.shadow_work_pending(), "shadow map still updating at {name}");
            if let Some(far) = arms.iter().find_map(|a| a.1) {
                let n = far_ready(gpu, r, core, &view, CoreLook { far_cover: Some(far), ..look }, size)?;
                println!("FAR_READY {name} after {n} frames: {:?}", core.far_cover_stats());
            }
            if film { film_pair(gpu, r, core, look, cam, size, arms, out) } else { stills(gpu, r, core, look, cam, size, arms, out, &name) }
        })?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn stills(gpu: &cubarium_gpu::Gpu, r: &cubarium_gpu::VoxelRenderer, core: &mut RenderCore, look: CoreLook, cam: CoreCamera,
          size: (u32, u32), arms: &[Arm], out: &Path, name: &str) -> Result<()> {
    let view = cam.view(size);
    let mut pics = Vec::new();
    let mut surfaces = Vec::new();
    for (label, far) in arms {
        core.reset_history();
        let mode = CoreLook { far_cover: *far, ..look };
        let mut rgba = Vec::new();
        for _ in 0..STILL_FRAMES {
            rgba = core.render(gpu, r, &view, mode, size)?.0;
        }
        cubarium_gpu::target::write_png(&out.join(format!("{name}-{label}.png")), size.0, size.1, &rgba)?;
        surfaces.push(core.read_surface(gpu)?);
        pics.push(rgba);
    }
    // Where the handover falls: the surface pixels whose view depth puts one voxel within the
    // band of the first far arm's handover; the crop centred on their median.
    let scene = scene(&look, size);
    let m = view.view_proj;
    let up = (m[0][1] * m[0][1] + m[1][1] * m[1][1] + m[2][1] * m[2][1]).sqrt();
    let mut at = (size.0 / 2, size.1 / 2);
    if let Some(far) = arms.iter().find_map(|a| a.1) {
        let (sw, sh) = scene;
        let surface = &surfaces[0];
        let (lo, hi) = (far.px * (1.0 - far.band / 2.0), far.px * (1.0 + far.band / 2.0));
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        // The surface is the scene's or the output's size.
        let (gw, gh) = if surface.len() == (sw * sh) as usize { (sw, sh) } else { size };
        if surface.len() == (gw * gh) as usize {
            for (i, s) in surface.iter().enumerate() {
                let depth = f32::from_bits(s[2]);
                if depth <= 0.0 || !depth.is_finite() { continue; }
                let px = 0.5 * sh as f32 * up / depth;
                if px >= lo && px <= hi {
                    xs.push(((i as u32 % gw) as f32 * size.0 as f32 / gw as f32) as u32);
                    ys.push(((i as u32 / gw) as f32 * size.1 as f32 / gh as f32) as u32);
                }
            }
        }
        if !xs.is_empty() {
            xs.sort_unstable();
            ys.sort_unstable();
            at = (xs[xs.len() / 2], ys[ys.len() / 2]);
        }
        println!("FAR_BAND {name}: {} surface pixels in the band {lo:.2}..{hi:.2} px, crop centre {at:?}", xs.len());
    }
    let c = (640u32, 360u32);
    let corner = (at.0.saturating_sub(c.0 / 2).min(size.0 - c.0), at.1.saturating_sub(c.1 / 2).min(size.1 - c.1));
    let names: Vec<&str> = arms.iter().map(|a| a.0.as_str()).collect();
    let refs: Vec<&[u8]> = pics.iter().map(|p| p.as_slice()).collect();
    sheet(&out.join(format!("{name}-sheet.png")), &beside(&refs, size.0, size.1), (size.0 * arms.len() as u32, size.1), &names)?;
    let crops: Vec<Vec<u8>> = pics.iter().map(|p| crop(p, size, corner, c)).collect();
    let crefs: Vec<&[u8]> = crops.iter().map(|p| p.as_slice()).collect();
    sheet(&out.join(format!("{name}-crop.png")), &beside(&crefs, c.0, c.1), (c.0 * arms.len() as u32, c.1), &names)?;
    println!("FAR_CROP {name}: {c:?} output pixels at {corner:?}");
    // The picture's mean colour and its luminance's spread (contrast) per arm, and each arm's
    // difference from the first, four times over, as a picture.
    for ((label, _), p) in arms.iter().zip(&pics) {
        let n = (size.0 * size.1) as f64;
        let mut sum = [0f64; 3];
        let (mut l1, mut l2) = (0f64, 0f64);
        for px in p.chunks_exact(4) {
            for k in 0..3 { sum[k] += f64::from(px[k]); }
            let l = 0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2]);
            l1 += l;
            l2 += l * l;
        }
        let mean = l1 / n;
        println!("FAR_TONE {name} {label}: mean rgb [{:.2}, {:.2}, {:.2}], mean luma {mean:.2}, luma sd {:.2}",
            sum[0] / n, sum[1] / n, sum[2] / n, (l2 / n - mean * mean).max(0.0).sqrt());
    }
    for ((label, _), p) in arms.iter().zip(&pics).skip(1) {
        let mut diff = vec![255u8; p.len()];
        let mut changed = 0u64;
        for ((d, a), b) in diff.chunks_exact_mut(4).zip(pics[0].chunks_exact(4)).zip(p.chunks_exact(4)) {
            let e = (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap();
            changed += u64::from(e > 8);
            let v = e.saturating_mul(4);
            d[..3].copy_from_slice(&[v, v, v]);
        }
        cubarium_gpu::target::write_png(&out.join(format!("{name}-{label}-difference.png")), size.0, size.1, &diff)?;
        println!("FAR_DIFF {name} {label}: {changed} pixels differ by more than 8 of 255 in a channel");
    }
    // Picks: on each far arm, the plant pixels whose stand differs from every cell's (the
    // first arm) at the same pixel, and those that name no stand where every cell's do.
    let base = &surfaces[0];
    for ((label, far), surface) in arms.iter().zip(&surfaces).skip(1) {
        let (mut plant, mut same, mut lost, mut gained) = (0u64, 0u64, 0u64, 0u64);
        for (a, b) in base.iter().zip(surface) {
            match (plant_pick_slot(*a), plant_pick_slot(*b)) {
                (Some(x), Some(y)) => { plant += 1; if x == y { same += 1; } }
                (Some(_), None) => lost += 1,
                (None, Some(_)) => gained += 1,
                _ => {}
            }
        }
        println!("FAR_PICK {name} {label} {far:?}: {plant} pixels pick a stand in both, {same} the same stand; {lost} lost a stand, {gained} gained one");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn film_pair(gpu: &cubarium_gpu::Gpu, r: &cubarium_gpu::VoxelRenderer, core: &mut RenderCore, look: CoreLook, cam: CoreCamera,
             size: (u32, u32), arms: &[Arm], out: &Path) -> Result<()> {
    const FRAMES: u32 = 180;
    let frame_bytes = (size.0 * size.1 * 4) as usize;
    // Each arm's frames to a scratch file, its own temporal history, then side by side.
    let scratch = std::env::var_os("CUBARIUM_FAR_FILM_SCRATCH").map_or_else(|| out.join(".film-frames"), std::path::PathBuf::from);
    std::fs::create_dir_all(&scratch)?;
    let mut files = Vec::new();
    for (i, (_, far)) in arms.iter().enumerate() {
        let path = scratch.join(format!("arm{i}.rgba"));
        let mut f = std::io::BufWriter::new(std::fs::File::create(&path)?);
        core.reset_history();
        let mode = CoreLook { far_cover: *far, ..look };
        for frame in 0..FRAMES {
            let seconds = f64::from(frame) / 60.0;
            core.set_presentation_seconds(Some(seconds));
            core.set_fine_clock(seconds);
            let pose = CoreCamera { yaw_deg: cam.yaw_deg + 12.0 * seconds as f32, ..cam };
            let (rgba, _) = core.render(gpu, r, &pose.view(size), mode, size)?;
            f.write_all(&rgba)?;
        }
        f.flush()?;
        files.push(path);
    }
    let names: Vec<&str> = arms.iter().map(|a| a.0.as_str()).collect();
    let path = out.join("far-orbit.mp4");
    let mut encoder = Command::new("ffmpeg").args(["-nostdin", "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s",
        &format!("{}x{}", size.0 * arms.len() as u32, size.1), "-r", "60", "-i", "-", "-vf", &labels(size.0, &names),
        "-filter_threads", "2", "-threads", "4", "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv444p", "-crf", "12"])
        .arg(&path).stdin(Stdio::piped()).spawn()?;
    let mut input = encoder.stdin.take().context("film encoder input")?;
    let result = (|| -> Result<()> {
        let mut readers: Vec<_> = files.iter().map(|p| std::fs::File::open(p).map(std::io::BufReader::new)).collect::<std::io::Result<_>>()?;
        let mut bufs = vec![vec![0u8; frame_bytes]; arms.len()];
        for _ in 0..FRAMES {
            for (rd, b) in readers.iter_mut().zip(bufs.iter_mut()) { rd.read_exact(b)?; }
            let refs: Vec<&[u8]> = bufs.iter().map(|b| b.as_slice()).collect();
            input.write_all(&beside(&refs, size.0, size.1))?;
        }
        Ok(())
    })();
    drop(input);
    let status = encoder.wait()?;
    std::fs::remove_dir_all(&scratch)?;
    result?;
    ensure!(status.success(), "ffmpeg failed writing {}", path.display());
    println!("FAR_FILM {} frames of {} arms: {}", FRAMES, arms.len(), path.display());
    Ok(())
}
