//! Headless fixed-view sizing through the same Hosted path as the app. The world
//! uses the shipped desktop simulation config; --present supplies only projection.
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cubarium::sink::gpu::voxel::hosted::{Hosted, HostedOptions};
use cubarium_session::{Session, SessionOptions, WorldSpec};

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let mut present = None;
    let mut screen = (3840, 2160);
    let mut zoom = 1.0f32;
    let mut seconds = 20.0;
    let mut args = std::env::args().skip(1);
    while let Some(key) = args.next() {
        let value = args
            .next()
            .with_context(|| format!("{key} needs a value"))?;
        match key.as_str() {
            "--present" => present = Some(PathBuf::from(value)),
            "--screen" => {
                let (w, h) = value.split_once('x').context("screen is WxH")?;
                screen = (w.parse()?, h.parse()?);
            }
            "--zoom" => zoom = value.parse()?,
            "--seconds" => seconds = value.parse()?,
            _ => bail!("unexpected argument {key}"),
        }
    }
    let root = std::env::current_dir()?;
    let hosted = Hosted::new(HostedOptions {
        config: present.context("--present FILE is required")?,
        root: root.clone(),
        screen,
        fps: 60.0,
        highlight_mix: 0.4,
    })?;
    let session = Session::new(SessionOptions::default());
    session.set_hook(Some(hosted.hook()));
    session
        .generate_candidates_seeded(
            &WorldSpec {
                config: Some(root.join("config/desktop/terrarium.toml")),
                size: Some([288, 138, 48]),
                ..Default::default()
            },
            &[Some(5)],
        )
        .map_err(anyhow::Error::msg)?;
    let deadline = Instant::now() + Duration::from_secs(240);
    while !session.candidate_ready(0) {
        if Instant::now() >= deadline {
            bail!("candidate timed out");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    session.promote(0).map_err(anyhow::Error::msg)?;
    let mut started = None;
    let mut before = None;
    let mut camera = false;
    let mut frames = 0;
    loop {
        if Instant::now() >= deadline {
            bail!("fixed view timed out");
        }
        if let Some(error) = hosted.error() {
            bail!("renderer: {error}");
        }
        if let Some(frame) = hosted.take_frame() {
            if frame.generation > 0 && !camera {
                hosted.set_camera(
                    zoom,
                    [
                        frame.ring_width as f32 * 0.5,
                        frame.full_height as f32 * 0.5,
                    ],
                    screen,
                );
                camera = true;
            }
            if camera
                && frame.generation > 0
                && frame.lighting_ready
                && frame.s as f64 / frame.base_s as f64 >= f64::from(zoom)
            {
                if started.is_none() {
                    #[cfg(target_os = "linux")]
                    check_affinity()?;
                    eprintln!(
                        "fixed-walk-probe: screen={}x{} raster={}x{} zoom={zoom} s={} tick={}",
                        screen.0, screen.1, frame.width, frame.height, frame.s, frame.tick
                    );
                    before = Some(hosted.stats());
                    started = Some(Instant::now());
                }
                frames += 1;
            }
            hosted.recycle(frame);
        }
        if started.is_some_and(|s| s.elapsed().as_secs_f64() >= seconds) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let after = hosted.stats();
    let before = before.context("no lit frame")?;
    let n = after.pass_fixed_n - before.pass_fixed_n;
    anyhow::ensure!(n > 0, "no GPU timing samples");
    println!(
        "fixed-walk-probe: pass_names={:?}",
        cubarium::sink::gpu::voxel::hosted::PASS_NAMES
    );
    println!(
        "fixed-walk-probe: frames={frames} samples={n} zoom={zoom} passes_ms={:?}",
        after
            .passes
            .iter()
            .zip(before.passes)
            .map(|(a, b)| (a - b) / n as f64)
            .collect::<Vec<_>>()
    );
    session.set_hook(None);
    Ok(())
}

#[cfg(target_os = "linux")]
fn check_affinity() -> Result<()> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    let mask = status
        .lines()
        .find(|line| line.starts_with("Cpus_allowed_list:"))
        .context("process CPU mask")?;
    for entry in std::fs::read_dir("/proc/self/task")? {
        let entry = entry?;
        let Ok(status) = std::fs::read_to_string(entry.path().join("status")) else {
            continue;
        };
        let thread_mask = status
            .lines()
            .find(|line| line.starts_with("Cpus_allowed_list:"))
            .context("thread CPU mask")?;
        // The GPU driver's own threads set their own masks; step counts don't depend on it.
        if thread_mask != mask {
            let comm = std::fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
            eprintln!(
                "fixed-walk-probe: thread {} ({}) has its own mask: {thread_mask} vs {mask}",
                entry.file_name().to_string_lossy(),
                comm.trim()
            );
        }
    }
    eprintln!("fixed-walk-probe: process mask {mask}");
    Ok(())
}
