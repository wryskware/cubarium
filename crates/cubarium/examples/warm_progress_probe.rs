//! Headless app-path loading-bar probe. Run only in a labd GPU task.
//! warm_progress_probe OUT CONFIG SAVE ROOT CACHE
#![forbid(unsafe_code)]
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use cubarium::sink::gpu::voxel::hosted::{Hosted, HostedOptions};
use cubarium_session::{Session, SessionOptions};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    ensure!(
        args.len() == 5,
        "usage: warm_progress_probe OUT CONFIG SAVE ROOT CACHE"
    );
    let [out, config, save, root, cache] = args.as_slice() else {
        unreachable!()
    };
    std::fs::create_dir_all(out)?;
    let _shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    cubarium_gpu::pipeline_cache::set_dir(Some(cache.clone()));
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let h = Hosted::new(HostedOptions {
        config: config.clone(),
        root: root.clone(),
        screen: (160, 90),
        fps: 10.0,
        highlight_mix: 0.4,
    })?;
    let mut rows = std::fs::File::create(out.join("progress.tsv"))?;
    writeln!(rows, "t\tdone\ttotal\tphase\tready")?;
    let p = h.warm_progress();
    ensure!(
        p.done == 0 && p.total == 0 && p.phase.is_empty() && !p.ready,
        "unexpected unattached progress: {p:?}"
    );
    writeln!(rows, "0\t{}\t{}\t{}\t{}", p.done, p.total, p.phase, p.ready)?;
    // Same Hosted + Session hook and background warm-up used by WorldRenderer.
    let saved = cubarium_voxel_sim::saved::load(save, &[]).map_err(anyhow::Error::msg)?;
    let prepared = cubarium_session::Prepared {
        exec: cubarium_session::SimParams {
            world: saved.world.config().clone(),
            threads: 4,
            ..Default::default()
        },
        world: saved.world,
        flora: saved.flora,
        fauna: saved.fauna,
        label: "warm-progress probe".into(),
    };
    h.set_free(true);
    h.warm_pipelines();
    let session = Session::new(SessionOptions {
        speed: 0.0,
        feed: false,
        exec: cubarium_session::SimParams {
            threads: 4,
            ..Default::default()
        },
        ..Default::default()
    });
    session.set_hook(Some(h.hook()));
    let start = Instant::now();
    session.install(prepared);
    let mut previous = None;
    let mut first_frame = false;
    loop {
        if let Some(frame) = h.take_frame() {
            if !first_frame {
                cubarium_gpu::target::write_png(
                    &out.join("first-frame.png"),
                    frame.width,
                    frame.height,
                    &frame.rgba,
                )?;
                first_frame = true;
            }
            h.recycle(frame);
        }
        let p = h.warm_progress();
        writeln!(
            rows,
            "{:.3}\t{}\t{}\t{}\t{}",
            start.elapsed().as_secs_f64(),
            p.done,
            p.total,
            p.phase,
            p.ready
        )?;
        rows.flush()?;
        ensure!(p.done <= p.total, "over-complete progress: {p:?}");
        if p.total > 0 {
            ensure!((p.done == p.total) == p.ready, "readiness mismatch: {p:?}");
            if let Some((done, total)) = previous {
                ensure!(
                    p.done >= done && p.total == total,
                    "progress decreased or total changed"
                );
            }
            previous = Some((p.done, p.total));
        }
        if p.ready && first_frame {
            break;
        }
        ensure!(h.error().is_none(), "renderer: {:?}", h.error());
        ensure!(
            session.status().last_error.is_none(),
            "session: {:?}",
            session.status().last_error
        );
        ensure!(
            start.elapsed() < Duration::from_secs(240),
            "no first frame within 240 s"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    std::fs::write(
        out.join("timings.txt"),
        format!("first-frame-ready {:.3} s\n", start.elapsed().as_secs_f64()),
    )?;
    session.set_hook(None);
    drop(session);
    drop(h);
    std::fs::write(
        out.join("DONE"),
        "Monotonic progress and first frame observed.\n",
    )
    .context("writing probe completion")?;
    Ok(())
}
