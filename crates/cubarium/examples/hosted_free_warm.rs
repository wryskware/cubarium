//! `hosted_free_warm`: how soon the free camera's first frame arrives after V (RCG-WARM),
//! headless, through the hosted renderer the Godot app drives. A session generates one
//! candidate, founds it and runs it with the hosted renderer hooked in; `--free-after` seconds
//! after the first live frame the free camera is asked for (what V does), and this prints how
//! long until its first frame, how many of today's frames came in between, and the longest gap
//! between frames. A timing, not a check; no window is ever opened.
//!
//! ```text
//! cargo run --release -p cubarium --example hosted_free_warm -- \
//!     [--config config/desktop/terrarium-wide.toml] [--seed 1] [--no-warm] \
//!     [--free-after 0] [--timeout 240] [--load DIR] [--rtx] [--hold 0]
//! ```
//!
//! The probe selects the traced sun. With `--features rtx` and `--rtx`, it enables ray queries
//! where the adapter has them: the free camera marches its sun until the hardware pipelines
//! are ready, then traces it (the sink logs when). `--hold S` keeps
//! taking free frames S seconds after the first, and prints their count and longest gap.
//!
//! `--load` runs a saved state (`cubarium_voxel_sim::saved`) instead of founding a candidate.
//!
//! `--no-warm` skips the app's pipeline warm-up ([`Hosted::warm_pipelines`]), so only the
//! hosted renderer's own background build makes the core's pipelines. For a cold driver
//! cache, point `__GL_SHADER_DISK_CACHE_PATH` and `CUBARIUM_PIPELINE_CACHE` at empty
//! directories of your own.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use cubarium::sink::gpu::voxel::hosted::{Hosted, HostedOptions};
use cubarium_session::{Prepared, Session, SessionOptions, SimParams, WorldSpec};

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let (mut config, mut seed, mut warm, mut free_after, mut timeout, mut load) =
        (PathBuf::from("config/desktop/terrarium-wide.toml"), 1u64, true, 0.0f64, 240.0f64, None::<PathBuf>);
    let (mut rtx, mut hold) = (false, 0.0f64);
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().with_context(|| format!("{k} needs a value"));
        match k.as_str() {
            "--config" => config = PathBuf::from(v()?),
            "--seed" => seed = v()?.parse()?,
            "--no-warm" => warm = false,
            "--free-after" => free_after = v()?.parse()?,
            "--timeout" => timeout = v()?.parse()?,
            "--load" => load = Some(PathBuf::from(v()?)),
            "--rtx" => rtx = true,
            "--hold" => hold = v()?.parse()?,
            _ => bail!("unexpected argument {k}"),
        }
    }
    let root = std::env::current_dir()?;
    let t0 = Instant::now();
    let ms = |t: Instant| (t - t0).as_secs_f64() * 1e3;
    let deadline = t0 + Duration::from_secs_f64(timeout);
    cubarium_gpu::wgpu_backend::allow_ray_queries(rtx);
    let session = Session::new(SessionOptions::default());
    let hosted = Hosted::new(HostedOptions {
        config: root.join(&config),
        root: root.clone(),
        screen: (1920, 1080),
        fps: 60.0,
        highlight_mix: 0.4,
    })?;
    hosted.set_sun_shadows(cubarium_voxel::registry::SunShadows::Traced);
    hosted.set_antialiasing(cubarium_voxel::registry::Antialiasing::FourSamples);
    if warm {
        hosted.warm_pipelines();
    }
    session.set_hook(Some(hosted.hook()));
    if let Some(dir) = &load {
        let saved = cubarium_voxel_sim::saved::load(dir, &[]).map_err(anyhow::Error::msg)?;
        session.install(Prepared {
            world: saved.world,
            flora: saved.flora,
            fauna: saved.fauna,
            label: format!("hosted_free_warm {}", dir.display()),
            exec: SimParams::default(),
        });
    } else {
        let spec = WorldSpec { config: Some(root.join(&config)), ..Default::default() };
        session.generate_candidates_seeded(&spec, &[Some(seed)]).map_err(anyhow::Error::msg)?;
        while !session.candidate_ready(0) {
            if Instant::now() > deadline {
                bail!("no candidate in {timeout} s");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!("hosted_free_warm: candidate ready at {:.0} ms", ms(Instant::now()));
        session.promote(0).map_err(anyhow::Error::msg)?;
    }

    let (mut first_live, mut asked, mut first_free) = (None::<Instant>, None::<Instant>, None::<Instant>);
    let (mut today_after_v, mut last_frame, mut max_gap) = (0u64, None::<Instant>, Duration::ZERO);
    let (mut free_frames, mut last_free, mut free_gap) = (0u64, None::<Instant>, Duration::ZERO);
    loop {
        let now = Instant::now();
        if now > deadline {
            break;
        }
        if let Some(e) = hosted.error() {
            bail!("the renderer failed: {e}");
        }
        if let Some(f) = hosted.take_frame() {
            if let Some(l) = last_frame
                && asked.is_some()
            {
                max_gap = max_gap.max(now - l);
            }
            last_frame = Some(now);
            if f.generation > 0 && first_live.is_none() {
                first_live = Some(now);
                eprintln!("hosted_free_warm: first live frame at {:.0} ms", ms(now));
            }
            if asked.is_some() {
                if f.free && first_free.is_none() {
                    first_free = Some(now);
                    eprintln!("hosted_free_warm: first free frame at {:.0} ms", ms(now));
                }
                if f.free {
                    free_frames += 1;
                    if let Some(l) = last_free {
                        free_gap = free_gap.max(now - l);
                    }
                    last_free = Some(now);
                } else {
                    today_after_v += 1;
                }
                if first_free.is_some_and(|t| now - t >= Duration::from_secs_f64(hold)) {
                    hosted.recycle(f);
                    break;
                }
            }
            hosted.recycle(f);
        }
        if asked.is_none() && first_live.is_some_and(|l| now - l >= Duration::from_secs_f64(free_after)) {
            asked = Some(now);
            eprintln!("hosted_free_warm: V at {:.0} ms", ms(now));
            hosted.set_free(true);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    match (asked, first_free) {
        (Some(a), Some(f)) => println!(
            "hosted_free_warm: first free frame {:.0} ms after V (at {:.0} ms); {today_after_v} of today's frames between; longest frame gap after V {:.0} ms",
            (f - a).as_secs_f64() * 1e3,
            ms(f),
            max_gap.as_secs_f64() * 1e3
        ),
        (Some(a), None) => println!(
            "hosted_free_warm: no free frame in {:.0} ms after V; {today_after_v} of today's frames meanwhile; longest gap {:.0} ms",
            (Instant::now() - a).as_secs_f64() * 1e3,
            max_gap.as_secs_f64() * 1e3
        ),
        _ => println!("hosted_free_warm: no live frame before the timeout"),
    }
    if hold > 0.0 {
        println!(
            "hosted_free_warm: {free_frames} free frames in the {hold} s after the first; longest gap between them {:.0} ms",
            free_gap.as_secs_f64() * 1e3
        );
    }
    let stats = hosted.stats();
    println!("hosted_free_warm: stats {stats:?}");
    hosted.set_free(false);
    session.set_hook(None);
    session.close();
    drop(hosted);
    Ok(())
}
