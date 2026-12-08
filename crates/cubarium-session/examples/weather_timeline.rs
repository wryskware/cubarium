//! **WEATHER-TIMING's measurement: the rain on the world day's clock, weather and water only.**
//! Measurement only; nothing here is tuned.
//!
//! Founds a bare world (no stands, no animals) from a config file the app launches with, at a
//! small size so it steps fast, and steps the real `World` (weather, rain, evaporation, the
//! Core, the water) for `days` world days. The lumped sky is intensive in the footprint (what
//! the air holds is a share of the world's water; rain and evaporation are per square metre),
//! so a small terrarium keeps the weather's timing; what it lacks is the plants'
//! transpiration, which feeds the sky on a grown world.
//!
//! ```text
//! cargo run --release -p cubarium-session --example weather_timeline -- \
//!     config=config/desktop/terrarium.toml size=96,48,32 seed=1 days=32 row_s=10 \
//!     rows=OUT/rows.csv spells=OUT/spells.csv [climate.KEY=VALUE ...] [threads=4]
//! ```
//!
//! `rows`: one row per `row_s` simulated seconds: time, world day, whether the dry season
//! holds, the rain that fell over the row (mm over the footprint), the mode at the row's end,
//! the moisture `M`, the cloud cover, the season's warmth and the natural hazards' multiplier.
//! `spells`: one row per rain spell (any rain falling, events or the cloud's own): start and
//! end in seconds, the heaviest mode, the rain in mm, and whether a hazard event ran in it.
//! `climate.KEY=VALUE` sets one `[world.climate]` key over the file's (`climate.shower.rate_r0=1`).

use std::io::Write;
use std::path::PathBuf;

use cubarium_session::WorldSpec;
use cubarium_voxel::weather::{Climate, RainMode};
use cubarium_voxel::{DT, World};

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

fn rank(m: RainMode) -> u8 {
    match m {
        RainMode::Clear => 0,
        RainMode::Drizzle => 1,
        RainMode::Shower => 2,
        RainMode::Downpour => 3,
    }
}

/// Set `path` (`shower.rate_r0`, `dry_season`) to `value` in the climate's table form.
fn set_climate(c: &mut Climate, path: &str, value: &str) {
    let mut table = toml::Value::try_from(*c).expect("the climate as a table");
    let parsed: toml::Value = value
        .parse::<bool>()
        .map(toml::Value::Boolean)
        .or_else(|_| value.parse::<f64>().map(toml::Value::Float))
        .unwrap_or_else(|_| toml::Value::String(value.to_string()));
    let mut at = &mut table;
    let keys: Vec<&str> = path.split('.').collect();
    for k in &keys[..keys.len() - 1] {
        at = at.get_mut(*k).unwrap_or_else(|| panic!("no climate table {k}"));
    }
    let last = keys[keys.len() - 1];
    let slot = at
        .as_table_mut()
        .expect("a table")
        .get_mut(last)
        .unwrap_or_else(|| panic!("no climate key {path}"));
    *slot = parsed;
    *c = table.try_into().unwrap_or_else(|e| panic!("climate.{path}={value}: {e}"));
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = PathBuf::from(arg(&args, "config").unwrap_or("config/desktop/terrarium.toml".into()));
    let size: Option<[u32; 3]> = arg(&args, "size").map(|s| {
        let v: Vec<u32> = s.split(',').map(|x| x.parse().expect("size=W,H,D")).collect();
        [v[0], v[1], v[2]]
    });
    let seed: u64 = arg(&args, "seed").map_or(1, |s| s.parse().expect("seed"));
    let days: f64 = arg(&args, "days").map_or(32.0, |s| s.parse().expect("days"));
    let row_s: f64 = arg(&args, "row_s").map_or(10.0, |s| s.parse().expect("row_s"));
    let threads: usize = arg(&args, "threads").map_or(4, |s| s.parse().expect("threads"));
    let rows_path = PathBuf::from(arg(&args, "rows").expect("rows=FILE"));
    let spells_path = PathBuf::from(arg(&args, "spells").expect("spells=FILE"));

    let spec = WorldSpec { config: Some(config.clone()), size, seed: Some(seed), empty: true, ..WorldSpec::default() };
    let mut params = spec.sim_params()?;
    params.world.seed = seed;
    for a in &args {
        if let Some(kv) = a.strip_prefix("climate.") {
            let (k, v) = kv.split_once('=').expect("climate.KEY=VALUE");
            set_climate(&mut params.world.climate, k, v);
        }
    }
    let mut w = World::new(params.world.clone());
    let cfg = w.config().clone();
    let footprint_m2 = f64::from(cfg.width) * f64::from(cfg.depth) * cfg.cell_area();
    let day_s = cfg.day.day_s();
    let speed = cfg.climate.weather_speed.factor(&cfg.day, cfg.climate.auto_speed_exponent);
    eprintln!(
        "weather_timeline: {} size {}x{}x{} seed {seed} footprint {footprint_m2:.1} m2 day {day_s} s \
         weather speed {speed:.2} dry season {} closed {}",
        config.display(),
        cfg.width,
        cfg.height,
        cfg.depth,
        cfg.climate.dry_season,
        cfg.closed_water_budget
    );
    w.open_with_rain();

    let mut rows = std::io::BufWriter::new(std::fs::File::create(&rows_path)?);
    let mut spells = std::io::BufWriter::new(std::fs::File::create(&spells_path)?);
    writeln!(rows, "t_s,day,in_dry,rain_mm,mode,moisture,rh,cloud_cover,season_c,temp_c,hazard_scale")?;
    writeln!(spells, "start_s,end_s,peak_mode,rain_mm,event")?;

    let ticks = (days * day_s / DT).round() as u64;
    let row_ticks = ((row_s / DT).round() as u64).max(1);
    let fell = |w: &World| w.weather().counts.rain_by_mode_m3.iter().sum::<f64>();
    let mut row_start = fell(&w);
    // The spell running: start tick, heaviest mode, rain at its start, an event seen.
    let mut spell: Option<(u64, RainMode, f64, bool)> = None;
    let mut finished = w.weather().counts.events_finished;
    let t0 = std::time::Instant::now();
    for _ in 0..ticks {
        w.step_with(threads);
        let tick = w.tick();
        let mode = w.weather().mode();
        let event_now = w.weather().event().is_some() || w.weather().counts.events_finished != finished;
        finished = w.weather().counts.events_finished;
        match (&mut spell, mode) {
            (None, RainMode::Clear) => {}
            (None, m) => spell = Some((tick - 1, m, fell(&w), event_now)),
            (Some(s), RainMode::Clear) => {
                let mm = (fell(&w) - s.2) / footprint_m2 * 1000.0;
                writeln!(
                    spells,
                    "{:.1},{:.1},{:?},{:.4},{}",
                    s.0 as f64 * DT,
                    tick as f64 * DT,
                    s.1,
                    mm,
                    u8::from(s.3 || event_now)
                )?;
                spell = None;
            }
            (Some(s), m) => {
                if rank(m) > rank(s.1) {
                    s.1 = m;
                }
                s.3 |= event_now;
            }
        }
        if tick % row_ticks == 0 {
            let now = fell(&w);
            let v = w.view();
            let c = &w.config().climate;
            writeln!(
                rows,
                "{:.1},{:.4},{},{:.5},{:?},{:.4},{:.4},{:.3},{:.3},{:.3},{:.4}",
                tick as f64 * DT,
                tick as f64 * DT / day_s,
                u8::from(w.in_dry_season()),
                (now - row_start) / footprint_m2 * 1000.0,
                mode,
                w.moisture(),
                w.rh(),
                v.weather.cloud_cover,
                w.weather().season_c(),
                w.weather().temperature_c(),
                c.rain_scale(&w.config().day, w.config().seed, tick),
            )?;
            row_start = now;
        }
    }
    rows.flush()?;
    spells.flush()?;
    eprintln!("weather_timeline: {ticks} ticks in {:.1} s", t0.elapsed().as_secs_f64());
    Ok(())
}
