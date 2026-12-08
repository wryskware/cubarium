//! CLOUD-VOXELS (`--cloud-sheet`, `--cloud-sheet-film`, `--cloud-sheet-cost`): the cloud
//! looks side by side, the same cameras and weather for every look, so looks (settings, or two
//! builds) can be compared cell by cell. Needs `--start`.
//!
//! A look spec is `LABEL[:key=value[:key=value...]]`: `[render]` keys over the app's defaults
//! (`key=value` is a TOML line), e.g. `blocky`, `cell-4:clouds_cell=4.0`. Rows, each
//! `OUT/<row>-<label>/000000.png`, noon of year 1's spring unless named, in this order:
//! - `under`: tilted up to the app's limit at its furthest zoom (the eye just under the layer),
//!   turned a quarter from the opening yaw, patchy: looking along the layer;
//! - `far`: zoomed out to the furthest the camera allows under the layer, patchy;
//! - `far-storm`: the same under storm cover;
//! - `horizon-noon`: the `horizon-dusk` camera at noon, patchy (VIEW-DISTANCE: where the
//!   clouds end against the land's haze);
//! - `horizon-dusk`: tilted up to the app's limit and turned toward the sun low at dusk, at the
//!   middle zoom, patchy (turned a little off the sun, `--cloud-sheet-sun-off` degrees, so the
//!   disc is in view beside the opening view's middle);
//! - `dusk-away`: the same turned away from the sun (its sun-side faces toward the eye);
//! - `far-sunset`: the far view at dusk, turned side-on to the sun, patchy;
//! - `middle`: zoomed halfway (in the logarithm) from the opening view to `far`.
//!
//! `--cloud-sheet-cost`: each look and `sky` (no volumes: the baseline the cloud part is taken
//! from) at every row, the frozen frame drawn at 3840 x 2160 (`--cost-warm` untimed, then
//! `--cost-frames` timed from the core's GPU timestamps): `OUT/cloud-sheet-cost.json`.
//!
//! `--cloud-sheet-film`: per look a real-time clip at `--fps` in `OUT/film-<label>/`: a slow
//! zoom from close to far (8 s), a slow orbit at far zoom (8 s), the clouds drifting at game
//! speed (4 s) then 32 times faster (4 s), and the cover going from patchy to storm (6 s).

use super::*;
use cubarium_voxel::registry::CloudWeather;

/// A look: its label and the `[render]` it draws with.
fn spec(s: &str) -> Result<(String, cubarium::voxel::RenderConfig)> {
    let mut parts = s.split(':');
    let label = parts.next().filter(|l| !l.is_empty()).with_context(|| format!("look spec {s:?}: no label"))?;
    let mut text = String::new();
    // A bare look name (`blocky`, `decks`, `sky`) is the look itself.
    if cubarium_voxel::registry::Clouds::from_name(label).is_some() {
        text.push_str(&format!("clouds = \"{label}\"\n"));
    }
    for kv in parts {
        let (k, v) = kv.split_once('=').with_context(|| format!("look spec {s:?}: {kv:?} is not key=value"))?;
        text.push_str(&format!("{k} = {v}\n"));
    }
    let render: cubarium::voxel::RenderConfig = toml::from_str(&text).with_context(|| format!("look spec {s:?}"))?;
    Ok((label.to_string(), render))
}

struct Rows {
    noon: [f32; 3],
    dusk: [f32; 3],
    year: [f32; 3],
    cams: Vec<(&'static str, CoreCamera, Option<[f32; 2]>, bool)>,
}

fn set(live: &Live, render: &cubarium::voxel::RenderConfig, cover: Option<[f32; 2]>, day: [f32; 3], year: [f32; 3]) {
    let c = cubarium::sink::gpu::voxel::clouds_of(render);
    live.host.free_edit_look(|l| {
        l.clouds = c;
        l.capture_clouds = cover;
        l.capture_day = Some(day);
        l.capture_year = Some(year);
    });
}

fn rows(args: &Args, live: &mut Live, start: CoreCamera, cfg: &cubarium_voxel::Config, first: &cubarium::voxel::RenderConfig) -> Result<Rows> {
    let light = cubarium::voxel::LightConfig::default();
    let season = cfg.year.season_at(&cfg.day, cfg.year.when_tilt(1.0, 0.75));
    let (noon, year) = year::switches(&cfg.day, &season, 0.5);
    // Dusk: the sun 6 degrees up in the afternoon.
    let k = (6.0 / season.noon_elevation_deg).clamp(0.0, 1.0);
    let dusk_phase = 0.5 - season.daylight / 2.0 + season.daylight * (1.0 - k.asin() / std::f64::consts::PI);
    let (dusk, _) = year::switches(&cfg.day, &season, dusk_phase);
    let patchy = CloudWeather::Patchy.forced();
    // The furthest `cam` zooms out under the first look's layer (a frame drawn with it first).
    let mut limit = |cam: &CoreCamera| -> Result<f32> {
        let volumes = if first.clouds == cubarium_voxel::registry::Clouds::Sky {
            cubarium::voxel::RenderConfig { clouds: cubarium_voxel::registry::Clouds::Blocky, ..first.clone() }
        } else {
            first.clone()
        };
        set(live, &volumes, patchy, noon, year);
        live.aim(cam)?;
        live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
        Ok(live.host.free_under_clouds_zoom(cam).unwrap_or(args.clouds_far).min(args.clouds_far))
    };
    let far = CoreCamera { zoom: limit(&start)?, ..start };
    let middle = CoreCamera { zoom: (0.5 * (start.zoom.ln() + far.zoom.ln())).exp(), ..start };
    let az0 = cubarium_gpu::weather::noon_azimuth(light.sun);
    let az = cubarium_gpu::weather::path_azimuth(az0, dusk[0]).to_degrees();
    let facing = (180.0 - az).rem_euclid(360.0);
    let toward = CoreCamera { yaw_deg: (facing + args.cloud_sheet_sun_off).rem_euclid(360.0), pitch_deg: light.camera_pitch_min_deg, ..middle };
    let away = CoreCamera { yaw_deg: (facing + 180.0).rem_euclid(360.0), ..toward };
    // Far zoom at dusk, the sun side-on (a quarter turn from facing it).
    let sideways = CoreCamera { yaw_deg: (facing + 90.0).rem_euclid(360.0), ..far };
    let up = CoreCamera { yaw_deg: (start.yaw_deg + 90.0).rem_euclid(360.0), pitch_deg: light.camera_pitch_min_deg, ..start };
    let under = CoreCamera { zoom: limit(&up)?, ..up };
    let storm = CloudWeather::Storm.forced();
    let mut cams = vec![
        ("under", under, patchy, false),
        ("far", far, patchy, false),
        ("far-storm", far, storm, false),
        ("horizon-noon", toward, patchy, false),
        ("horizon-dusk", toward, patchy, true),
        ("dusk-away", away, patchy, true),
        ("far-sunset", sideways, patchy, true),
        ("middle", middle, patchy, false),
    ];
    if !args.cloud_sheet_rows.is_empty() {
        cams.retain(|(row, ..)| args.cloud_sheet_rows.iter().any(|r| r == row));
    }
    Ok(Rows { noon, dusk, year, cams })
}

fn still(live: &mut Live, day: [f32; 3]) -> Result<cubarium::sink::gpu::voxel::hosted::HostedFrame> {
    let mut f = live.settled(Duration::from_millis(1200), Duration::from_millis(500), Duration::from_secs(30))?;
    for _ in 0..20 {
        if f.capture_day == Some(day) { break; }
        f = live.settled(Duration::from_millis(500), Duration::from_millis(500), Duration::from_secs(8))?;
    }
    ensure!(f.capture_day == Some(day), "no frame drawn under the asked sky {day:?}");
    Ok(f)
}

/// The quantiles of `v` (sorted in place): median, p10, p90.
fn spread(v: &mut [f64]) -> serde_json::Value {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v.get(((v.len() as f64 - 1.0) * q).round() as usize).copied();
    json!({"median": at(0.5), "p10": at(0.1), "p90": at(0.9)})
}

pub(super) fn sheet(args: &Args, live: &mut Live, out: &Path, start: Option<CoreCamera>, cfg: &cubarium_voxel::Config) -> Result<()> {
    let start = start.context("--cloud-sheet needs the opening camera (--start)")?;
    let looks: Vec<_> = args.cloud_sheet.iter().map(|s| spec(s)).collect::<Result<_>>()?;
    let first = looks.first().context("--cloud-sheet: no look")?.1.clone();
    let r = rows(args, live, start, cfg, &first)?;
    let mut shown = BTreeMap::new();
    if !args.cloud_sheet_cost {
        for (label, render) in &looks {
            for (row, cam, cover, dusk) in &r.cams {
                let day = if *dusk { r.dusk } else { r.noon };
                set(live, render, *cover, day, r.year);
                live.aim(cam)?;
                let f = still(live, day).with_context(|| format!("{row}-{label}"))?;
                let dir = out.join(format!("{row}-{label}"));
                std::fs::create_dir_all(&dir)?;
                png(&dir.join("000000.png"), &f)?;
                shown.insert(format!("{row}-{label}"), json!({"camera": format!("{cam:?}"), "shown": format!("{:?}", live.host.free_shown_camera()),
                    "eye_y": cam.eye()[1], "cover": cover, "day": day, "clouds": format!("{:?}", cubarium::sink::gpu::voxel::clouds_of(render))}));
            }
        }
        std::fs::write(out.join("cloud-sheet.json"), serde_json::to_string_pretty(&shown)?)?;
        return Ok(());
    }
    // The timing: every look and the painted sky (the baseline) at every row, 4K.
    let size = (3840u32, 2160u32);
    let sky = cubarium::voxel::RenderConfig { clouds: cubarium_voxel::registry::Clouds::Sky, ..first.clone() };
    let mut arms: Vec<(String, cubarium::voxel::RenderConfig)> = vec![("sky".into(), sky)];
    arms.extend(looks.iter().filter(|(l, _)| l != "sky").cloned());
    let mut cells = Vec::new();
    for (row, cam, cover, dusk) in &r.cams {
        for (label, render) in &arms {
            let day = if *dusk { r.dusk } else { r.noon };
            set(live, render, *cover, day, r.year);
            live.aim(cam)?;
            still(live, day).with_context(|| format!("cost {row}-{label}"))?;
            let drawn = live.host.free_shown_camera().unwrap_or(*cam);
            let want = cubarium::sink::gpu::voxel::clouds_of(render);
            let (warm, n) = (args.cost_warm, args.cost_frames.max(1));
            let timed = live.host.with_frozen_free_frame(|gpu, rr, core, l| {
                ensure!(l.clouds == want, "the frozen look is not the asked arm: {:?}", l.clouds);
                let v = drawn.view(size);
                for _ in 0..warm {
                    core.render(gpu, rr, &v, l, size)?;
                }
                let mut pass: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
                for _ in 0..n {
                    if let Some(t) = core.render(gpu, rr, &v, l, size)?.1 {
                        for (k, ms) in [("frame", t.frame()), ("atmos", t.atmos), ("primary", t.primary), ("water", t.water),
                            ("plants", t.plants), ("particles", t.particles), ("bloom", t.bloom)] {
                            pass.entry(k).or_default().push(ms);
                        }
                    }
                }
                let frames = pass.get("frame").map_or(0, Vec::len);
                let passes: BTreeMap<&str, serde_json::Value> = pass.iter_mut().map(|(k, v)| (*k, spread(v))).collect();
                Ok(json!({"adapter": gpu.name, "frames": frames, "passes": passes}))
            })?;
            eprintln!("hosted_capture: cloud-sheet cost {row} {label}: {timed}");
            cells.push(json!({"row": row, "label": label, "camera": format!("{drawn:?}"), "timed": timed}));
        }
    }
    std::fs::write(out.join("cloud-sheet-cost.json"), serde_json::to_string_pretty(&json!({"size": [size.0, size.1], "cells": cells}))?)?;
    Ok(())
}

pub(super) fn film(args: &Args, live: &mut Live, out: &Path, start: Option<CoreCamera>, cfg: &cubarium_voxel::Config,
    clips: &mut BTreeMap<String, serde_json::Value>) -> Result<()> {
    let start = start.context("--cloud-sheet-film needs the opening camera (--start)")?;
    let looks: Vec<_> = args.cloud_sheet_film.iter().map(|s| spec(s)).collect::<Result<_>>()?;
    let first = looks.first().context("--cloud-sheet-film: no look")?.1.clone();
    let r = rows(args, live, start, cfg, &first)?;
    let far = r.cams[2].1;
    let patchy = CloudWeather::Patchy.forced().unwrap();
    let storm = CloudWeather::Storm.forced().unwrap();
    let ease = |x: f32| { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) };
    for (label, render) in &looks {
        let dir = out.join(format!("film-{label}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let mut next = 0usize;
        let mut segments = Vec::new();
        let mut keep = |seg: &str, drawn: u32| -> Result<()> {
            let from = out.join(format!("film-{label}-{seg}"));
            let mut names: Vec<_> = std::fs::read_dir(&from)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
            names.sort();
            for p in names {
                std::fs::rename(&p, dir.join(format!("{next:06}.png")))?;
                next += 1;
            }
            std::fs::remove_dir_all(&from)?;
            segments.push(json!({"segment": seg, "frames_drawn": drawn, "ends_at_frame": next}));
            Ok(())
        };
        // 1. Zoom from close to far, evenly in the logarithm.
        set(live, render, Some(patchy), r.noon, r.year);
        live.aim(&start)?;
        still(live, r.noon)?;
        let secs = 8.0;
        let drawn = record(live, &out.join(format!("film-{label}-zoom")), secs, args.fps, |l, e| {
            let z = (start.zoom.ln() + (far.zoom.ln() - start.zoom.ln()) * ease((e / secs) as f32)).exp();
            if let Some(c) = l.host.free_camera() && (c.zoom / z - 1.0).abs() > 1e-4 {
                l.host.free_zoom(z / c.zoom);
            }
        })?;
        keep("zoom", drawn)?;
        // 2. A slow orbit at far zoom.
        live.aim(&far)?;
        still(live, r.noon)?;
        let drawn = record(live, &out.join(format!("film-{label}-orbit")), secs, args.fps, |l, e| {
            if let Some(c) = l.host.free_camera() {
                let want = far.yaw_deg + 60.0 * ease((e / secs) as f32);
                let d = (want - c.yaw_deg + 540.0).rem_euclid(360.0) - 180.0;
                if d.abs() > 1e-3 { l.host.free_orbit(d, 0.0); }
            }
        })?;
        keep("orbit", drawn)?;
        // 3. The drift at game speed, then 32 times faster.
        live.aim(&far)?;
        still(live, r.noon)?;
        live.session.console("speed 1");
        live.session.console("p off");
        let drawn = record(live, &out.join(format!("film-{label}-drift")), 4.0, args.fps, |_, _| {})?;
        keep("drift", drawn)?;
        live.session.console("speed 32");
        let drawn = record(live, &out.join(format!("film-{label}-drift-fast")), 4.0, args.fps, |_, _| {})?;
        live.session.console("p on");
        live.session.console("speed 1");
        keep("drift-fast", drawn)?;
        // 4. The cover from patchy to storm.
        let cover_secs = 6.0;
        let drawn = record(live, &out.join(format!("film-{label}-cover")), cover_secs, args.fps, |l, e| {
            let k = ease((e / cover_secs) as f32);
            let c = [patchy[0] + (storm[0] - patchy[0]) * k, patchy[1] + (storm[1] - patchy[1]) * k];
            l.host.free_edit_look(|look| look.capture_clouds = Some(c));
        })?;
        keep("cover", drawn)?;
        clips.insert(format!("film-{label}"), json!({"segments": segments, "fps": args.fps, "far": format!("{far:?}")}));
    }
    live.host.free_edit_look(|l| {
        l.capture_clouds = None;
        l.capture_day = None;
        l.capture_year = None;
    });
    Ok(())
}
