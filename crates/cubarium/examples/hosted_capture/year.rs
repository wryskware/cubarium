//! YEAR-SUN's stills and film (`--year`): the saved world drawn under chosen moments of its
//! year. Each picture holds the season and the hour on the renderer's capture switches
//! (`capture_day`: the day's phase, daylight and the sun's height; `capture_year`: the day's
//! noon height, the sun's size and its light), computed from the world's own `[world.day]` and
//! `[world.year]` by the simulation's season model (`cubarium_voxel::year`); no tick is run.
//!
//! Stills `OUT/year-<row>-<column>/000000.png`, with `OUT/year.json` naming each one's moment,
//! day length, noon height, size and light:
//! - columns `summer`, `autumn`, `winter`, `spring`: the moments of year `--year-number` at
//!   which the tilt cycle stands at midsummer, autumn, midwinter and spring (the counted year
//!   runs summer to summer, SEASONS-YEAR: its start, a quarter, half and three quarters in);
//! - rows `open` (noon, the opening camera), `up` (noon, the opening camera tilted up to the
//!   app's limit and turned toward the sun), `dusk` (the same at the hour the shortest day's
//!   sun sets);
//! - `distance-near`, `distance-far`: the distance cycle alone (the tilt's strength 0) at the
//!   orbit's first nearest and farthest points from the start of year `--year-number` (the
//!   orbit is the slower cycle, `1 / (1 - precession)` years), tilted toward the sun at the
//!   afternoon hour it stands `--year-low-deg` up;
//! - `harsh` (tilt midwinter and farthest) and `mild` (tilt midsummer and nearest), likewise.
//! Film `OUT/year-film/%06d.png`: one year from `--year-number` in `--year-film` seconds at the
//! fixed hour `--year-hour`, tilted toward where the sun stands then.

use super::*;
use cubarium_voxel::year::{Season, YearSky};

/// The renderer's two capture switches for `s` at day `phase`.
pub(super) fn switches(day: &cubarium_voxel::weather::DayClock, s: &Season, phase: f64) -> ([f32; 3], [f32; 3]) {
    let sun = s.sun_at_phase(day, phase);
    (
        [sun.phase as f32, sun.daylight as f32, sun.elevation as f32],
        [s.noon_elevation_deg.to_radians() as f32, s.size as f32, s.brightness as f32],
    )
}

/// The afternoon phase at which `s`'s sun stands `deg` above the horizon in the simulation
/// (sunset when it never climbs that high).
pub(super) fn afternoon_at(s: &Season, deg: f64) -> f64 {
    let (rise, day) = (0.5 - s.daylight / 2.0, s.daylight);
    let k = (deg / s.noon_elevation_deg).clamp(0.0, 1.0);
    rise + day * (1.0 - k.asin() / core::f64::consts::PI)
}

struct Sky {
    day: cubarium_voxel::weather::DayClock,
    day_min: f64,
    az0: f32,
    noon_el: f32,
    tilt: f32,
}

impl Sky {
    /// The opening camera tilted up to the app's limit and turned toward the drawn sun at
    /// `phase`.
    fn toward(&self, start: &CoreCamera, phase: f64) -> CoreCamera {
        let az = cubarium_gpu::weather::path_azimuth(self.az0, phase as f32).to_degrees();
        CoreCamera { yaw_deg: (180.0 - az).rem_euclid(360.0), pitch_deg: self.tilt, ..*start }
    }

    /// The drawn sun's height for the simulation's `elevation` (radians), degrees.
    fn drawn_deg(&self, elevation: f64) -> f32 {
        (elevation as f32 * self.noon_el / cubarium_gpu::weather::NOON_ELEVATION_DEG.to_radians()).to_degrees()
    }

    fn record(&self, s: &Season, phase: f64) -> serde_json::Value {
        let sun = s.sun_at_phase(&self.day, phase);
        json!({
            "years": s.years, "tilt_phase": s.tilt_phase, "distance_phase": s.distance_phase,
            "hour": phase * 24.0,
            "day_hours": s.daylight * 24.0, "day_min_real": s.daylight * self.day.length_min,
            "noon_deg": s.noon_elevation_deg, "noon_drawn_deg": self.drawn_deg(s.noon_elevation_deg.to_radians()),
            "sun_deg": sun.elevation.to_degrees(), "sun_drawn_deg": self.drawn_deg(sun.elevation),
            "size": s.size, "brightness": s.brightness,
            "shortest_day_hours": self.day_min * 24.0,
        })
    }
}

/// One still under `s` at day `phase` from `cam`.
fn still(live: &mut Live, out: &Path, sky: &Sky, label: &str, s: &Season, phase: f64, cam: &CoreCamera,
    shown: &mut BTreeMap<String, serde_json::Value>) -> Result<()> {
    let (day, year) = switches(&sky.day, s, phase);
    live.host.free_edit_look(|look| {
        look.capture_day = Some(day);
        look.capture_year = Some(year);
    });
    live.aim(cam)?;
    let mut f = live.settled(Duration::from_millis(1500), Duration::from_millis(500), Duration::from_secs(10))?;
    for _ in 0..20 {
        if f.capture_day == Some(day) { break; }
        f = live.settled(Duration::from_millis(500), Duration::from_millis(500), Duration::from_secs(8))?;
    }
    ensure!(f.capture_day == Some(day), "{label}: no frame drawn under the asked sky {day:?}");
    let dir = out.join(label);
    std::fs::create_dir_all(&dir)?;
    png(&dir.join("000000.png"), &f)?;
    let mut rec = sky.record(s, phase);
    rec["camera"] = json!({"yaw_deg": cam.yaw_deg, "pitch_deg": cam.pitch_deg});
    rec["tick"] = json!(f.tick);
    shown.insert(label.to_string(), rec);
    Ok(())
}

/// DUSK-SHADOWS (`--dusk`): the sun setting, from the app's opening camera at the game's
/// 45-degree pitch: one still per `--dusk-deg` (the simulation's sun height, degrees; negative
/// after sunset, the moon rising), at the equinox of year `--year-number`, each taken once the
/// cached sun map has caught up; with `--dusk-wide` above 0, each again from the same camera
/// zoomed out that many times (`wide`: more land, so lit ground and long shadows show even when
/// the opening view lies in a hill's shade). `OUT/dusk-<i>-<up|down><deg>[-wide]/000000.png`,
/// `OUT/dusk.json` (each still's light as the renderer holds it: direction, height, strength).
pub(super) fn dusk(args: &Args, live: &mut Live, out: &Path, start: Option<CoreCamera>, cfg: &cubarium_voxel::Config) -> Result<()> {
    let start = start.context("--dusk needs the opening camera (--start)")?;
    ensure!(cfg.day.mode == cubarium_voxel::weather::DayMode::Cycle, "--dusk needs a cyclic day clock, not {:?}", cfg.day.mode);
    let ys = cfg.year;
    let light = cubarium::voxel::LightConfig::default();
    let len = light.sun.iter().map(|x| x * x).sum::<f32>().sqrt();
    let s = ys.season_at(&cfg.day, ys.when_tilt(args.year_number as f64, 0.25));
    let sky = Sky {
        day: cfg.day,
        day_min: s.daylight,
        az0: cubarium_gpu::weather::noon_azimuth(light.sun),
        noon_el: if len > 0.0 { (light.sun[1] / len).asin() } else { 0.0 },
        tilt: light.camera_pitch_min_deg,
    };
    let cam = CoreCamera { pitch_deg: super::night::PITCH_DEG, ..start };
    let mut views = vec![("", cam)];
    if args.dusk_wide > 0.0 {
        let zoom = (cam.zoom * args.dusk_wide).clamp(cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN,
            cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MAX);
        views.push(("-wide", CoreCamera { zoom, ..cam }));
    }
    let mut shown = BTreeMap::new();
    for (i, &deg) in args.dusk_deg.iter().enumerate() {
        // The first phase past noon at which the sun stands at or under `deg`.
        let phase = (0..=20_000)
            .map(|k| 0.5 + 0.5 * f64::from(k) / 20_000.0)
            .find(|&p| s.sun_at_phase(&sky.day, p).elevation.to_degrees() <= f64::from(deg))
            .context("the sun never sinks that low")?;
        let side = if deg < 0.0 { "down" } else { "up" };
        for (suffix, cam) in &views {
            let label = format!("dusk-{:02}-{side}{}{suffix}", i + 1, deg.abs());
            still(live, out, &sky, &label, &s, phase, cam, &mut shown)?;
            // The cached sun map rebuilds over frames after the clock jumps: take it again
            // once it owes nothing.
            for _ in 0..40 {
                if !live.host.with_frozen_free_frame(|_, _, core, _| Ok(core.shadow_work_pending()))? { break; }
                live.settled(Duration::from_millis(300), Duration::from_millis(200), Duration::from_secs(8))?;
            }
            still(live, out, &sky, &label, &s, phase, cam, &mut shown)?;
            // The light the renderer drew this still under (the world uniform's `sunK`).
            let (dir, strength) = live.host.with_frozen_free_frame(|_, r, _, _| {
                let l = r.look();
                Ok((l.sun, l.sun_strength))
            })?;
            let len = dir.iter().map(|x| x * x).sum::<f32>().sqrt();
            if let Some(rec) = shown.get_mut(&label) {
                rec["light"] = json!({
                    "dir": dir, "strength": strength,
                    "deg": if len > 0.0 { (dir[1] / len).asin().to_degrees() } else { f32::NAN },
                });
            }
        }
    }
    live.host.free_edit_look(|look| {
        look.capture_day = None;
        look.capture_year = None;
    });
    std::fs::write(out.join("dusk.json"), serde_json::to_string_pretty(&json!({"stills": shown}))?)?;
    Ok(())
}

pub(super) fn year(args: &Args, live: &mut Live, out: &Path, start: Option<CoreCamera>, cfg: &cubarium_voxel::Config,
    clips: &mut BTreeMap<String, serde_json::Value>) -> Result<()> {
    let start = start.context("--year needs the opening camera (--start)")?;
    ensure!(cfg.day.mode == cubarium_voxel::weather::DayMode::Cycle, "--year needs a cyclic day clock, not {:?}", cfg.day.mode);
    let ys = cfg.year;
    let light = cubarium::voxel::LightConfig::default();
    let len = light.sun.iter().map(|x| x * x).sum::<f32>().sqrt();
    let n = args.year_number as f64;
    let winter = ys.season_at(&cfg.day, ys.when_tilt(n, 0.5));
    let sky = Sky {
        day: cfg.day,
        day_min: winter.daylight,
        az0: cubarium_gpu::weather::noon_azimuth(light.sun),
        noon_el: if len > 0.0 { (light.sun[1] / len).asin() } else { 0.0 },
        tilt: light.camera_pitch_min_deg,
    };
    let mut shown = BTreeMap::new();
    let columns = [("summer", 0.0), ("autumn", 0.25), ("winter", 0.5), ("spring", 0.75)];
    let dusk = 0.5 + sky.day_min / 2.0;
    for (name, tilt_phase) in columns {
        let s = ys.season_at(&cfg.day, ys.when_tilt(n, tilt_phase));
        still(live, out, &sky, &format!("year-open-{name}"), &s, 0.5, &start, &mut shown)?;
        still(live, out, &sky, &format!("year-up-{name}"), &s, 0.5, &sky.toward(&start, 0.5), &mut shown)?;
        still(live, out, &sky, &format!("year-dusk-{name}"), &s, dusk, &sky.toward(&start, dusk), &mut shown)?;
    }
    let low = f64::from(args.year_low_deg) / f64::from(sky.drawn_deg(1.0)).max(1e-6);
    let flat = YearSky { tilt_strength: 0.0, ..ys };
    let pairs = [
        ("year-distance-near", flat.season_at(&cfg.day, flat.when_distance(n, 0.0))),
        ("year-distance-far", flat.season_at(&cfg.day, flat.when_distance(n, 0.5))),
        ("year-harsh", ys.season_of(&cfg.day, n, 0.5, 0.5)),
        ("year-mild", ys.season_of(&cfg.day, n, 0.0, 0.0)),
    ];
    for (label, s) in pairs {
        let phase = afternoon_at(&s, low.to_degrees());
        still(live, out, &sky, label, &s, phase, &sky.toward(&start, phase), &mut shown)?;
    }
    live.host.free_edit_look(|look| {
        look.capture_day = None;
        look.capture_year = None;
    });
    if args.year_film > 0.0 {
        let secs = args.year_film;
        let phase = f64::from(args.year_hour) / 24.0;
        let cam = sky.toward(&start, phase);
        live.aim(&cam)?;
        let first = ys.season_at(&cfg.day, n);
        let (day, year) = switches(&cfg.day, &first, phase);
        live.host.free_edit_look(|look| {
            look.capture_day = Some(day);
            look.capture_year = Some(year);
        });
        live.settled(Duration::from_millis(1500), Duration::from_millis(500), Duration::from_secs(10))?;
        let drawn = record(live, &out.join("year-film"), secs, args.fps, |l, e| {
            let s = ys.season_at(&cfg.day, n + e / secs);
            let (day, year) = switches(&cfg.day, &s, phase);
            l.host.free_edit_look(|look| {
                look.capture_day = Some(day);
                look.capture_year = Some(year);
            });
        })?;
        live.host.free_edit_look(|look| {
            look.capture_day = None;
            look.capture_year = None;
        });
        let year_s = cfg.climate.year_s(&cfg.day);
        clips.insert("year-film".to_string(), json!({"seconds": secs, "frames_drawn": drawn, "hour": args.year_hour,
            "year_number": args.year_number, "year_real_hours": year_s / 3600.0, "speedup": year_s / secs,
            "camera": {"yaw_deg": cam.yaw_deg, "pitch_deg": cam.pitch_deg}}));
    }
    let settings = json!({"world.year": serde_json::to_value(ys)?, "day_length_min": cfg.day.length_min,
        "daylight": cfg.day.daylight, "noon_elevation_deg": cfg.day.noon_elevation_deg,
        "year_days": cfg.climate.bio_year_days, "year_real_hours": cfg.climate.year_s(&cfg.day) / 3600.0,
        "camera_tilt_deg": sky.tilt, "low_deg": args.year_low_deg});
    std::fs::write(out.join("year.json"), serde_json::to_string_pretty(&json!({"settings": settings, "stills": shown, "clips": clips}))?)?;
    Ok(())
}
