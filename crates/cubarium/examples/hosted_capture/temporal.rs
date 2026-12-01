//! Fixed-tick comparisons. Hand each camera sample directly to x264 at 1/60 s.
use std::{collections::BTreeMap, io::Write, path::Path, process::{Command, Stdio}, time::Duration};
use anyhow::{Context, Result, ensure};
use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
use super::live::Live;

#[derive(serde::Deserialize)]
struct Pose { focus: [f32; 3], yaw: f32, pitch: f32, fov: f32, zoom: f32 }

#[derive(Clone, Copy, clap::ValueEnum, PartialEq, Eq)]
pub enum Proof { All, Stills, Orbit, Still, Specks }

fn movie(path: &Path, size: (u32,u32), frames: u32, mut get: impl FnMut(u32) -> Result<Vec<u8>>) -> Result<()> {
    let mut child = Command::new("ffmpeg").args(["-nostdin","-y","-v","error","-f","rawvideo","-pix_fmt","rgba","-s",
        &format!("{}x{}",size.0,size.1),"-r","60","-i","-","-c:v","libx264","-threads","4","-preset","veryfast",
        "-pix_fmt","yuv444p","-crf","12"]).arg(path).stdin(Stdio::piped()).spawn()?;
    let mut pipe = child.stdin.take().context("encoder stdin")?;
    let sent: Result<()> = (0..frames).try_for_each(|i| { pipe.write_all(&get(i)?)?; Ok(()) });
    drop(pipe);
    let status = child.wait()?;
    sent?;
    ensure!(status.success(), "encoding {} failed", path.display());
    Ok(())
}

pub fn capture(live: &mut Live, dir: &Path, cameras: &Path, proof: Proof) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let poses: BTreeMap<String,Pose> = serde_json::from_slice(&std::fs::read(cameras)?)?;
    for (name, pose) in poses {
        let stills = matches!(proof,Proof::All|Proof::Stills);
        let still = name == "mid" && matches!(proof,Proof::All|Proof::Still);
        let orbit = name == "far" && matches!(proof,Proof::All|Proof::Orbit|Proof::Specks);
        if !stills && !still && !orbit { continue; }
        let cam = CoreCamera::perspective(pose.focus,pose.yaw,pose.pitch,pose.fov,pose.zoom);
        live.host.free_place(cam);
        let size = live.size;
        let start = std::time::Instant::now();
        loop {
            live.run_for(0.15)?;
            if live.latest.as_ref().is_some_and(|f| f.lighting_ready && f.capture_view.is_some_and(|(shown,_)| super::live::close(&shown,&cam,1e-4))) { break; }
            ensure!(start.elapsed() < Duration::from_secs(45), "no lit matched {name} frame");
        }
        live.host.with_frozen_free_view(cam,size,|gpu,r,core,look| {
            let render = |core: &mut cubarium_gpu::wgpu_backend::render_core::RenderCore, c: CoreCamera| -> Result<Vec<u8>> {
                let bytes = core.render(gpu,r,&c.view(size),look,size)?.0;
                ensure!(core.hardware_sun_drawn(),"capture lost the hardware sun");
                Ok(bytes)
            };
            if stills {
                let n = look.temporal.map_or(1,|s| 2*s.period.max(1));
                let mut bytes = Vec::new();
                for _ in 0..n { bytes = render(core,cam)?; }
                cubarium_gpu::target::write_png(&dir.join(format!("{name}.png")),size.0,size.1,&bytes)?;
            }
            if still {
                core.reset_history();
                movie(&dir.join("still.mp4"),size,300,|_| render(core,cam))?;
            }
            if orbit {
                ensure!(size == (2560,1440),"speck oracle uses 1440p");
                core.reset_history();
                let mut frame = |i: u32| -> Result<Vec<u8>> {
                    let c = CoreCamera { yaw_deg: cam.yaw_deg + 12. * i as f32 / 60., ..cam };
                    let bytes = render(core,c)?;
                    if (300..360).contains(&i) {
                        let crop: Vec<_> = bytes.chunks_exact(4 * 2560).skip(610).take(340)
                            .flat_map(|row| row[4*1380..4*1900].iter().copied()).collect();
                        cubarium_gpu::target::write_png(&dir.join(format!("ground-{i}.png")),520,340,&crop)?;
                    }
                    Ok(bytes)
                };
                if proof == Proof::Specks { for i in 280..360 { frame(i)?; } }
                else { movie(&dir.join("orbit.mp4"),size,180,|i| frame(180+i))?; }
            }
            Ok(())
        })?;
    }
    Ok(())
}
