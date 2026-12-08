//! REAL-LIGHT (`--light-sheet`, `--light-cost`): today's lean light and the real light side by
//! side on the saved world, each picture held at a moment of the world's own year (the
//! renderer's capture switches, [`year::switches`]) with the light model held by
//! `capture_light`; no tick is run.
//!
//! `--light-sheet`, from the app's opening camera at the game's 45-degree pitch (and again
//! zoomed out `--light-wide` times when above 0), one still per model and moment:
//! `OUT/light-<model>-<moment>[-wide]/000000.png`, moments `summer` (midsummer noon), `winter`
//! (midwinter noon), `dusk` (the equinox evening, the drawn sun `--light-dusk-deg` up) and
//! `night` (the equinox midnight); and `close` (midsummer noon, the opening camera zoomed in
//! `--light-close` times: a hillside's faces at their own N·L). `OUT/light.json` names each
//! still's moment and the light the renderer drew it under (direction, the sun's and the sky's
//! real light, the exposure).
//!
//! `--light-cost`: the frozen midsummer-noon frame at the first of `--cost-sizes`, arms lean,
//! real, lean (A/B/A in one run), each `--cost-warm` frames untimed then `--cost-frames`
//! timed, each submitted alone and its passes read from the core's GPU timestamps. Medians and
//! spreads in `OUT/light-cost.json`.

use super::*;
use cubarium_gpu::weather::LightModel;

fn model_name(m: LightModel) -> &'static str {
    match m {
        LightModel::Lean => "lean",
        LightModel::Real => "real",
    }
}

/// The moments: a name, the season (`when_tilt` phase of year n), the day's phase.
fn moments(args: &Args, cfg: &cubarium_voxel::Config) -> Result<Vec<(&'static str, cubarium_voxel::year::Season, f64)>> {
    let ys = cfg.year;
    let n = args.year_number as f64;
    let summer = ys.season_at(&cfg.day, ys.when_tilt(n, 0.0));
    let winter = ys.season_at(&cfg.day, ys.when_tilt(n, 0.5));
    let equinox = ys.season_at(&cfg.day, ys.when_tilt(n, 0.25));
    // The drawn sun stands `noon_el / 70` of the simulation's height.
    let light = cubarium::voxel::LightConfig::default();
    let len = light.sun.iter().map(|x| x * x).sum::<f32>().sqrt();
    let noon_el = if len > 0.0 { (light.sun[1] / len).asin().to_degrees() } else { 0.0 };
    let sim_deg = f64::from(args.light_dusk_deg * cubarium_gpu::weather::NOON_ELEVATION_DEG / noon_el.max(1e-3));
    let dusk = (0..=20_000)
        .map(|k| 0.5 + 0.5 * f64::from(k) / 20_000.0)
        .find(|&p| equinox.sun_at_phase(&cfg.day, p).elevation.to_degrees() <= sim_deg)
        .context("the sun never sinks that low")?;
    Ok(vec![("summer", summer, 0.5), ("winter", winter, 0.5), ("dusk", equinox, dusk), ("night", equinox, 0.0)])
}

/// Hold `model` at season `s` and day `phase`, aim `cam`, and return the settled frame drawn
/// under them, once the cached sun map owes nothing.
fn held(live: &mut Live, cfg: &cubarium_voxel::Config, model: LightModel, s: &cubarium_voxel::year::Season, phase: f64,
    cam: &CoreCamera, label: &str) -> Result<cubarium::sink::gpu::voxel::hosted::HostedFrame> {
    let (day, year) = year::switches(&cfg.day, s, phase);
    live.host.free_edit_look(|look| {
        look.capture_day = Some(day);
        look.capture_year = Some(year);
        look.capture_light = Some(model);
    });
    live.aim(cam)?;
    let mut f = live.settled(Duration::from_millis(1500), Duration::from_millis(500), Duration::from_secs(10))?;
    for _ in 0..20 {
        if f.capture_day == Some(day) && f.capture_light == Some(model) { break; }
        f = live.settled(Duration::from_millis(500), Duration::from_millis(500), Duration::from_secs(8))?;
    }
    ensure!(f.capture_day == Some(day) && f.capture_light == Some(model), "{label}: no frame drawn under the asked sky and light");
    for _ in 0..40 {
        if !live.host.with_frozen_free_frame(|_, _, core, _| Ok(core.shadow_work_pending()))? { break; }
        f = live.settled(Duration::from_millis(300), Duration::from_millis(200), Duration::from_secs(8))?;
    }
    Ok(f)
}

/// What the renderer drew the last frame under.
fn drawn_light(live: &Live) -> Result<serde_json::Value> {
    live.host.with_frozen_free_frame(|_, r, _, _| {
        let l = r.look();
        let len = l.sun.iter().map(|x| x * x).sum::<f32>().sqrt();
        Ok(json!({
            "model": model_name(l.light_model), "dir": l.sun, "strength": l.sun_strength,
            "deg": if len > 0.0 { (l.sun[1] / len).asin().to_degrees() } else { f32::NAN },
            "real_sun": l.real_sun, "real_sky": l.real_sky, "exposure": l.exposure,
        }))
    })
}

pub(super) fn sheet(args: &Args, live: &mut Live, out: &Path, start: Option<CoreCamera>, cfg: &cubarium_voxel::Config) -> Result<()> {
    let start = start.context("--light-sheet needs the opening camera (--start)")?;
    ensure!(cfg.day.mode == cubarium_voxel::weather::DayMode::Cycle, "--light-sheet needs a cyclic day clock, not {:?}", cfg.day.mode);
    let zoomed = |k: f32| CoreCamera {
        zoom: (start.zoom * k).clamp(cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN,
            cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MAX),
        pitch_deg: super::night::PITCH_DEG,
        ..start
    };
    let cam = CoreCamera { pitch_deg: super::night::PITCH_DEG, ..start };
    let mut views = vec![("", cam)];
    if args.light_wide > 0.0 {
        views.push(("-wide", zoomed(args.light_wide)));
    }
    let moments = moments(args, cfg)?;
    let mut shown = BTreeMap::new();
    let mut shot = |live: &mut Live, model: LightModel, name: &str, s: &cubarium_voxel::year::Season, phase: f64, cam: &CoreCamera| -> Result<()> {
        let label = format!("light-{}-{name}", model_name(model));
        let f = held(live, cfg, model, s, phase, cam, &label)?;
        let dir = out.join(&label);
        std::fs::create_dir_all(&dir)?;
        png(&dir.join("000000.png"), &f)?;
        let sun = s.sun_at_phase(&cfg.day, phase);
        shown.insert(label, json!({
            "moment": name, "years": s.years, "tilt_phase": s.tilt_phase, "hour": phase * 24.0,
            "sun_deg": sun.elevation.to_degrees(), "noon_deg": s.noon_elevation_deg, "brightness": s.brightness,
            "camera": {"yaw_deg": cam.yaw_deg, "pitch_deg": cam.pitch_deg, "zoom": cam.zoom},
            "light": drawn_light(live)?, "tick": f.tick,
        }));
        Ok(())
    };
    for (suffix, cam) in &views {
        for (name, s, phase) in &moments {
            for model in [LightModel::Lean, LightModel::Real] {
                shot(live, model, &format!("{name}{suffix}"), s, *phase, cam)?;
            }
        }
    }
    let close = zoomed(args.light_close);
    let (_, summer, noon) = &moments[0];
    for model in [LightModel::Lean, LightModel::Real] {
        shot(live, model, "close", summer, *noon, &close)?;
    }
    drop(shot);
    // Round 2: the real light with the winter lever off (`light-real-lever0-<moment>`), the
    // opening camera only, so the lever's effect shows beside it.
    let configured = cubarium::sink::gpu::voxel::real_light(&cubarium::voxel::LightConfig::default());
    live.host.set_real_light(cubarium_gpu::weather::RealLight { winter: 0.0, ..configured })?;
    for (name, s, phase) in &moments {
        let label = format!("light-real-lever0-{name}");
        let f = held(live, cfg, LightModel::Real, s, *phase, &cam, &label)?;
        let dir = out.join(&label);
        std::fs::create_dir_all(&dir)?;
        png(&dir.join("000000.png"), &f)?;
        let sun = s.sun_at_phase(&cfg.day, *phase);
        shown.insert(label, json!({
            "moment": name, "years": s.years, "tilt_phase": s.tilt_phase, "hour": phase * 24.0,
            "sun_deg": sun.elevation.to_degrees(), "noon_deg": s.noon_elevation_deg, "brightness": s.brightness,
            "camera": {"yaw_deg": cam.yaw_deg, "pitch_deg": cam.pitch_deg, "zoom": cam.zoom},
            "light": drawn_light(live)?, "tick": f.tick, "winter_tint": 0.0,
        }));
    }
    live.host.set_real_light(configured)?;
    live.host.free_edit_look(|look| {
        look.capture_day = None;
        look.capture_year = None;
        look.capture_light = None;
    });
    let real = cubarium::voxel::LightConfig::default();
    let knobs = json!({"real_sun_colour": real.real_sun_colour, "real_sun": real.real_sun, "real_sky": real.real_sky,
        "real_air": real.real_air, "real_balance": real.real_balance, "real_sky_scatter": real.real_sky_scatter,
        "winter_tint": real.winter_tint, "winter_span_deg": real.winter_span_deg, "winter_sun_colour": real.winter_sun_colour,
        "winter_sky_colour": real.winter_sky_colour, "winter_sky_gain": real.winter_sky_gain,
        "exposure_key": real.exposure_key, "exposure_adapt": real.exposure_adapt,
        "exposure_min": real.exposure_min, "exposure_max": real.exposure_max, "tone_start": real.tone_start,
        "tone_desaturate": real.tone_desaturate});
    std::fs::write(out.join("light.json"), serde_json::to_string_pretty(&json!({"knobs_default": knobs, "stills": shown}))?)?;
    Ok(())
}

/// The quantiles of `v` (sorted in place): median, p10, p90.
fn spread(v: &mut [f64]) -> serde_json::Value {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v.get(((v.len() as f64 - 1.0) * q).round() as usize).copied();
    json!({"median": at(0.5), "p10": at(0.1), "p90": at(0.9)})
}

pub(super) fn cost(args: &Args, live: &mut Live, out: &Path, start: Option<CoreCamera>, cfg: &cubarium_voxel::Config) -> Result<()> {
    let start = start.context("--light-cost needs the opening camera (--start)")?;
    ensure!(args.cost_sizes.len() >= 2, "--cost-sizes W,H");
    let size = (args.cost_sizes[0], args.cost_sizes[1]);
    let cam = CoreCamera { pitch_deg: super::night::PITCH_DEG, ..start };
    let moments = moments(args, cfg)?;
    let (_, summer, noon) = &moments[0];
    let mut arms = Vec::new();
    for (i, model) in [LightModel::Lean, LightModel::Real, LightModel::Lean].into_iter().enumerate() {
        let label = format!("{}-{}", i + 1, model_name(model));
        held(live, cfg, model, summer, *noon, &cam, &label)?;
        let drawn = live.host.free_shown_camera().unwrap_or(cam);
        let (warm, n) = (args.cost_warm, args.cost_frames.max(1));
        let timed = live.host.with_frozen_free_frame(|gpu, r, core, l| {
            ensure!(r.look().light_model == model, "the frozen frame is not the asked light");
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
            Ok(json!({"adapter": gpu.name, "frames": frames, "passes": passes, "temporal": l.temporal.map(|t| t.render_ratio)}))
        })?;
        eprintln!("hosted_capture: light cost {}x{} {label}: {timed}", size.0, size.1);
        arms.push(json!({"arm": label, "model": model_name(model), "timed": timed}));
    }
    live.host.free_edit_look(|look| {
        look.capture_day = None;
        look.capture_year = None;
        look.capture_light = None;
    });
    std::fs::write(out.join("light-cost.json"), serde_json::to_string_pretty(&json!({"size": [size.0, size.1],
        "camera": format!("{cam:?}"), "warm": args.cost_warm, "frames": args.cost_frames, "arms": arms}))?)?;
    Ok(())
}
