//! VIEW-DISTANCE (`--view-cost`): what iterating the map's copies costs, per view, sun and rain.
//! A measurement only: nothing here changes how anything is drawn.
//!
//! The four views of [`super::clouds_cost`] (`close`, `middle`, `far`, `horizon`, from the
//! opening camera, `--start`, needed), each under three suns (`noon`; `sun10` and `sun5`: the
//! afternoon sun 10 and 5 degrees up, 5 a low sun; DUSK-SHADOWS took
//! away the map's floor, so lower suns draw too) and two skies (`dry`: patchy cover; `rain`: the storm preset). Per cell,
//! at the first of `--cost-sizes`: the frozen frame rendered `--cost-warm` times untimed, then
//! `--cost-frames` times, each submitted alone and waited for, read from the core's GPU
//! timestamps (the sun map's four passes, the particles, the frame) and its CPU particle
//! preparation; then the last frame's counts ([`RenderCore::view_counts`]: the sun raster's
//! laps and terrain quads, the particles alive and the (particle, lap) pairs visited), and the
//! CPU time of the frame's lap culling (the terrain's lap pairs in view, and the life passes'
//! at a 48 and an 8 voxel margin) timed over 400 repeats. Medians, 10th and 90th percentiles,
//! in `OUT/view-cost.json`; the settled still of each cell in `OUT/view-<view>-<sun>-<sky>.png`.
//!
//! [`RenderCore::view_counts`]: cubarium_gpu::wgpu_backend::render_core::RenderCore::view_counts

use super::*;
use cubarium_gpu::wgpu_backend::mesh_core::laps_2d;
use cubarium_voxel::registry::CloudWeather;

fn spread(v: &mut [f64]) -> serde_json::Value {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v.get(((v.len() as f64 - 1.0) * q).round() as usize).copied();
    json!({"median": at(0.5), "p10": at(0.1), "p90": at(0.9)})
}

pub(super) fn cost(args: &Args, live: &mut Live, out: &Path, start: Option<CoreCamera>, cfg: &cubarium_voxel::Config) -> Result<()> {
    let start = start.context("--view-cost needs the opening camera (--start)")?;
    ensure!(args.cost_sizes.len() >= 2, "--cost-sizes W,H");
    let size = (args.cost_sizes[0], args.cost_sizes[1]);
    let base = live.host.free_look().context("no free look")?;
    let light = cubarium::voxel::LightConfig::default();
    let season = cfg.year.season_at(&cfg.day, cfg.year.when_tilt(1.0, 0.75));
    let suns = [("noon", 0.5), ("sun10", year::afternoon_at(&season, 10.0)), ("sun5", year::afternoon_at(&season, 5.0))];
    let skies = [("dry", CloudWeather::Patchy.forced()), ("rain", CloudWeather::Storm.forced())];
    let set = |live: &Live, phase: f64, sky: Option<[f32; 2]>| {
        let (day, year) = year::switches(&cfg.day, &season, phase);
        live.host.free_edit_look(|l| {
            l.capture_clouds = sky;
            l.capture_day = Some(day);
            l.capture_year = Some(year);
        });
        day
    };
    // The views as CLOUDS-COST made them: the furthest the camera zooms out under the app's
    // clouds, the middle zoom (in its logarithm) and the horizon tilt.
    let limit = |live: &mut Live, cam: &CoreCamera| -> Result<f32> {
        set(live, 0.5, skies[0].1);
        live.aim(cam)?;
        live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
        Ok(live.host.free_under_clouds_zoom(cam).unwrap_or(args.clouds_far).min(args.clouds_far))
    };
    let far = CoreCamera { zoom: limit(live, &start)?, ..start };
    let middle = CoreCamera { zoom: (0.5 * (start.zoom.ln() + far.zoom.ln())).exp(), ..start };
    let up = CoreCamera { pitch_deg: light.camera_pitch_min_deg, ..start };
    let horizon = CoreCamera { zoom: limit(live, &up)?, ..up };
    let views = [("close", start), ("middle", middle), ("far", far), ("horizon", horizon)];
    let mut cells = Vec::new();
    for (view_name, cam) in views {
        for (sun_name, phase) in suns {
            for (sky_name, sky) in skies {
                let day = set(live, phase, sky);
                live.aim(&cam)?;
                let f = live.settled(Duration::from_millis(1200), Duration::from_millis(500), Duration::from_secs(30))?;
                ensure!(f.capture_day == Some(day), "{view_name}-{sun_name}-{sky_name}: no frame drawn under the asked sky");
                png(&out.join(format!("view-{view_name}-{sun_name}-{sky_name}.png")), &f)?;
                let drawn = live.host.free_shown_camera().unwrap_or(cam);
                let (warm, n) = (args.cost_warm, args.cost_frames.max(1));
                let timed = live.host.with_frozen_free_frame(|gpu, r, core, l| {
                    let v = drawn.view(size);
                    for _ in 0..warm {
                        core.render(gpu, r, &v, l, size)?;
                    }
                    let mut pass: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
                    for _ in 0..n {
                        if let Some(t) = core.render(gpu, r, &v, l, size)?.1 {
                            let sun: f64 = t.sun_map_ms.iter().sum();
                            for (k, ms) in [("frame", t.frame()), ("sun_map", sun), ("sun_terrain", t.sun_map_ms[0]),
                                ("particles", t.particles), ("particle_prep_cpu", t.particle_prep)] {
                                pass.entry(k).or_default().push(ms);
                            }
                        }
                    }
                    let counts = core.view_counts();
                    // The frame's lap culling on the CPU: the terrain's pairs in view and the
                    // life passes' (fine models 48, plants and figures 8 voxels round).
                    let dv = core.drawn_view(&v, &l);
                    let (w, h, d) = core.world_dims();
                    let dims = [w as f32, h as f32, d as f32];
                    let wrap = core.wrap_z();
                    let reps = 400;
                    let mut kept = (0usize, 0usize, 0usize, 0usize);
                    let t0 = std::time::Instant::now();
                    for _ in 0..reps {
                        let laps = laps_2d(&dv, dims, wrap, 0.0);
                        kept.0 = laps.len();
                        kept.1 = laps.in_view(&dv, dims, 0.0).count();
                        kept.2 = laps_2d(&dv, dims, wrap, 48.0).for_life(&dv, dims, wrap, 48.0).len();
                        kept.3 = laps_2d(&dv, dims, wrap, 8.0).for_life(&dv, dims, wrap, 8.0).len();
                    }
                    let cull_us = t0.elapsed().as_secs_f64() * 1e6 / f64::from(reps);
                    let frames = pass.get("frame").map_or(0, Vec::len);
                    let passes: BTreeMap<&str, serde_json::Value> = pass.iter_mut().map(|(k, v)| (*k, spread(v))).collect();
                    Ok(json!({"adapter": gpu.name, "frames": frames, "passes": passes,
                        "sun": r.sun_direction(), "haze_full": dv.haze_full,
                        "sun_laps": counts.sun_laps, "sun_terrain_quads": counts.sun_terrain_quads,
                        "particles": {"base": counts.particles.base, "alive": counts.particles.alive,
                            "lap_visits": counts.particles.lap_visits, "submitted": counts.particles.submitted},
                        "laps": {"rect": kept.0, "terrain": kept.1, "life48": kept.2, "life8": kept.3, "cull_us": cull_us}}))
                })?;
                eprintln!("hosted_capture: view cost {view_name} {sun_name} {sky_name}: {timed}");
                cells.push(json!({"view": view_name, "sun": sun_name, "sky": sky_name, "camera": format!("{drawn:?}"),
                    "eye_y": drawn.eye()[1], "timed": timed}));
            }
        }
    }
    live.host.free_edit_look(|l| {
        l.capture_clouds = base.capture_clouds;
        l.capture_day = base.capture_day;
        l.capture_year = base.capture_year;
    });
    let settings = json!({"size": [size.0, size.1], "warm": args.cost_warm, "frames": args.cost_frames,
        "suns": suns.iter().map(|(n, p)| (n.to_string(), *p)).collect::<BTreeMap<_, _>>(),
        "views": views.iter().map(|(n, c)| (n.to_string(), format!("{c:?}"))).collect::<BTreeMap<_, _>>()});
    std::fs::write(out.join("view-cost.json"), serde_json::to_string_pretty(&json!({"settings": settings, "cells": cells}))?)?;
    Ok(())
}
