//! CLOUDS-COST (`--clouds-cost`): what the cloud volumes cost the GPU, per view and per look.
//! A measurement only: nothing here changes how anything is drawn.
//!
//! The opening camera (`--start`, needed) and three views made from it: `close` (as it opens),
//! `far` (zoomed out to the furthest the camera allows under the clouds with the app's look,
//! or `--clouds-far` where nothing stops it), `middle` (the zoom halfway between the two, in
//! its logarithm) and `horizon` (tilted up to the app's limit, `camera_pitch_min_deg`, and
//! zoomed out to its own furthest). Every look is drawn at the same four cameras.
//! Patchy cover is held, at noon of year 1's spring (the sun up, so the cloud shadows run).
//!
//! Per size in `--cost-sizes` (W,H pairs), view and arm (`sky`, `blocky`, `decks`, and
//! `blocky-off`: blocky with `clouds_view = off`, its shadows kept and its faces not drawn):
//! the frozen frame rendered `--cost-warm` times untimed, then `--cost-frames` times, each
//! submitted alone and waited for, its passes read from the core's GPU timestamps
//! ([`CoreTimes`](cubarium_gpu::wgpu_backend::render_core::CoreTimes)). Medians, the 10th
//! and 90th percentiles, in `OUT/clouds-cost.json`; the settled 1280 x 720 still of each view
//! and arm in `OUT/cost-<view>-<arm>/000000.png` (that the arms differ).

use super::*;
use cubarium_gpu::wgpu_backend::render_core::clouds::{CloudLook, CloudView};
use cubarium_voxel::registry::CloudWeather;

/// The quantiles of `v` (sorted in place): median, p10, p90.
fn spread(v: &mut [f64]) -> serde_json::Value {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v.get(((v.len() as f64 - 1.0) * q).round() as usize).copied();
    json!({"median": at(0.5), "p10": at(0.1), "p90": at(0.9)})
}

pub(super) fn cost(args: &Args, live: &mut Live, out: &Path, start: Option<CoreCamera>, cfg: &cubarium_voxel::Config) -> Result<()> {
    let start = start.context("--clouds-cost needs the opening camera (--start)")?;
    ensure!(!args.cost_sizes.is_empty() && args.cost_sizes.len() % 2 == 0, "--cost-sizes W,H[,W,H...]");
    let sizes: Vec<(u32, u32)> = args.cost_sizes.chunks(2).map(|c| (c[0], c[1])).collect();
    let base = live.host.free_look().context("no free look")?.clouds;
    let light = cubarium::voxel::LightConfig::default();
    let season = cfg.year.season_at(&cfg.day, cfg.year.when_tilt(1.0, 0.75));
    let (day, year) = year::switches(&cfg.day, &season, 0.5);
    let patchy = CloudWeather::Patchy.forced();
    let arms = [
        ("sky", CloudLook::Sky, base.view),
        ("blocky", CloudLook::Blocky, base.view),
        ("decks", CloudLook::Decks, base.view),
        ("blocky-off", CloudLook::Blocky, CloudView::Off),
    ];
    let set = |live: &Live, look: CloudLook, view: CloudView| {
        live.host.free_edit_look(|l| {
            l.clouds = cubarium_gpu::wgpu_backend::render_core::clouds::Clouds { look, view, ..base };
            l.capture_clouds = patchy;
            l.capture_day = Some(day);
            l.capture_year = Some(year);
        });
    };
    // The furthest `cam` zooms out under the app's blocky clouds (a frame drawn with them first).
    let limit = |live: &mut Live, cam: &CoreCamera| -> Result<f32> {
        set(live, CloudLook::Blocky, base.view);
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
    for (s, &size) in sizes.iter().enumerate() {
        for (view_name, cam) in views {
            for (arm, look, view) in arms {
                set(live, look, view);
                live.aim(&cam)?;
                let f = live.settled(Duration::from_millis(1200), Duration::from_millis(500), Duration::from_secs(30))?;
                ensure!(f.capture_day == Some(day), "{view_name}-{arm}: no frame drawn under the asked sky");
                if s == 0 {
                    let dir = out.join(format!("cost-{view_name}-{arm}"));
                    std::fs::create_dir_all(&dir)?;
                    png(&dir.join("000000.png"), &f)?;
                }
                let drawn = live.host.free_shown_camera().unwrap_or(cam);
                let (warm, n) = (args.cost_warm, args.cost_frames.max(1));
                let timed = live.host.with_frozen_free_frame(|gpu, r, core, l| {
                    ensure!(l.clouds.look == look && l.clouds.view == view, "the frozen look is not the asked arm: {:?}", l.clouds);
                    let v = drawn.view(size);
                    for _ in 0..warm {
                        core.render(gpu, r, &v, l, size)?;
                    }
                    let mut pass: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
                    for _ in 0..n {
                        if let Some(t) = core.render(gpu, r, &v, l, size)?.1 {
                            for (k, ms) in [("frame", t.frame()), ("atmos", t.atmos), ("primary", t.primary), ("water", t.water),
                                ("plants", t.plants), ("figures", t.figures), ("particles", t.particles), ("bloom", t.bloom),
                                ("resolve", t.resolve), ("flag", t.flag), ("refine", t.refine)] {
                                pass.entry(k).or_default().push(ms);
                            }
                        }
                    }
                    let frames = pass.get("frame").map_or(0, Vec::len);
                    let passes: BTreeMap<&str, serde_json::Value> = pass.iter_mut().map(|(k, v)| (*k, spread(v))).collect();
                    // CLOUD-VOXELS-FINISH: what the cells' pass drew (faces stored, laps, draws, faces drawn).
                    let s = core.cloud_cells().1;
                    Ok(json!({"adapter": gpu.name, "frames": frames, "passes": passes, "temporal": l.temporal.map(|t| t.render_ratio),
                        "clouds": format!("{:?}", l.clouds),
                        "cells": {"faces": s.faces, "laps": s.laps, "draws": s.draws, "drawn_faces": s.drawn_faces}}))
                })?;
                eprintln!("hosted_capture: cost {}x{} {view_name} {arm}: {timed}", size.0, size.1);
                cells.push(json!({"size": [size.0, size.1], "view": view_name, "arm": arm, "camera": format!("{drawn:?}"),
                    "eye_y": drawn.eye()[1], "timed": timed}));
            }
        }
    }
    live.host.free_edit_look(|l| {
        l.clouds = base;
        l.capture_clouds = None;
        l.capture_day = None;
        l.capture_year = None;
    });
    let settings = json!({"base": format!("{base:?}"), "noon_day": day, "year": year, "warm": args.cost_warm, "frames": args.cost_frames,
        "views": views.iter().map(|(n, c)| (n.to_string(), format!("{c:?}"))).collect::<BTreeMap<_, _>>()});
    std::fs::write(out.join("clouds-cost.json"), serde_json::to_string_pretty(&json!({"settings": settings, "cells": cells}))?)?;
    Ok(())
}
