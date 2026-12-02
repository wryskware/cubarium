//! Pair the two visibility draws on one paused feed under the cached sun.
use super::live::Live;
use anyhow::{Context, Result, ensure};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, Primary, SunPath};
use std::{collections::BTreeMap, io::Write, path::Path, process::{Command, Stdio}};

#[derive(serde::Deserialize)]
struct Pose {
    focus: [f32; 3],
    yaw: f32,
    pitch: f32,
    fov: f32,
    zoom: f32,
}

pub fn capture(live: &mut Live, out: &Path, cameras: &Path, film: bool) -> Result<()> {
    let poses: BTreeMap<String, Pose> = serde_json::from_slice(&std::fs::read(cameras)?)?;
    std::fs::create_dir_all(out)?;
    let size = live.size;
    for (name, pose) in poses {
        if film && name != "far" { continue; }
        let cam = CoreCamera::perspective(pose.focus, pose.yaw, pose.pitch, pose.fov, pose.zoom);
        live.host.free_place(cam);
        live.run_for(0.5)?;
        live.host.with_frozen_free_view(cam, size, |gpu, r, core, look| {
            ensure!(matches!(look.sun, SunPath::Cached { filtered: true, .. })
                && look.primary == Primary::Mesh { samples: 1 }, "plant comparison requires one sample and the filtered cached sun");
            core.set_presentation_seconds(Some(0.0));
            core.set_fine_clock(0.0);
            // Complete any retained map work before comparing two draws.
            for _ in 0..128 {
                core.render(gpu, r, &cam.view(size), look, size)?;
                if !core.shadow_work_pending() { break; }
            }
            ensure!(!core.shadow_work_pending(), "shadow map still updating at {name}");
            if film {
                let path = out.join("far-orbit.mp4");
                let width = size.0;
                let labels = format!("pad=iw:ih+80:0:80:color=0x18191c,drawtext=text='Original cells':x=30:y=12:fontsize=48:fontcolor=white,drawtext=text='Indexed cells':x={}:y=12:fontsize=48:fontcolor=white", width+30);
                let mut encoder = Command::new("ffmpeg").args(["-nostdin","-y","-v","error","-f","rawvideo","-pix_fmt","rgba","-s",
                    &format!("{}x{}",2*width,size.1),"-r","60","-i","-","-vf",&labels,
                    "-filter_threads","2","-threads","4","-c:v","libx264","-preset","veryfast","-pix_fmt","yuv444p","-crf","12"])
                    .arg(&path).stdin(Stdio::piped()).spawn()?;
                let mut input = encoder.stdin.take().context("film encoder input")?;
                let result = (|| -> Result<()> {
                    let row = width as usize * 4;
                    let mut pair = vec![0u8; row * 2 * size.1 as usize];
                    let mut changed = 0usize;
                    for frame in 0..180 {
                        let seconds = f64::from(frame) / 60.0;
                        core.set_presentation_seconds(Some(seconds));
                        core.set_fine_clock(seconds);
                        let pose = CoreCamera { yaw_deg: cam.yaw_deg + 12.0 * seconds as f32, ..cam };
                        let view = pose.view(size);
                        for side in 0..2 {
                            let mode = CoreLook { indexed_plant_quads: side == 1, ..look };
                            let (rgba, _) = core.render(gpu, r, &view, mode, size)?;
                            for (dst, src) in pair.chunks_exact_mut(2*row).zip(rgba.chunks_exact(row)) {
                                dst[side*row..(side+1)*row].copy_from_slice(src);
                            }
                        }
                        changed += pair.chunks_exact(2*row).filter(|r| r[..row] != r[row..]).count();
                        input.write_all(&pair)?;
                    }
                    println!("PLANT_FILM 180 paired frames, {changed} unequal scanlines");
                    Ok(())
                })();
                drop(input);
                let status = encoder.wait()?;
                result?;
                ensure!(status.success(), "ffmpeg failed writing {}", path.display());
            } else {
                let mut reference = None;
                for (suffix, indexed_plant_quads) in [("off", false), ("on", true)] {
                    let mode = CoreLook { indexed_plant_quads, ..look };
                    let (rgba, _) = core.render(gpu, r, &cam.view(size), mode, size)?;
                    cubarium_gpu::target::write_png(&out.join(format!("{name}-{suffix}.png")), size.0, size.1, &rgba)?;
                    let surface = core.read_surface(gpu)?;
                    if let Some(previous) = reference.take() {
                        let changed = surface.iter().zip(previous).filter(|(a,b)| *a != b).count();
                        println!("PLANT_STILL {name} {changed} unequal surface pixels");
                    } else { reference = Some(surface); }
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}
