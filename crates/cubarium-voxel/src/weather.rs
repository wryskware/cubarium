//! Weather: the day clock, temperature, the sky's capacity and the rain modes
//! (`design/handoffs/voxel-weather-2026-09-24.md`).
//!
//! **The top of this file is the pinned seam between the simulation and the renderer.**
//! The weather model (below the seam) fills [`WeatherView`] from the world's weather
//! state; the presenter draws from it and from nothing else about the weather.
//!
//! The model is one lumped air store with a temperature: a day clock
//! ([`DayClock`]), a climate ([`Climate`]) whose temperature sets how much water the air
//! can hold, continuous cloud rain and **events** drawn once a simulated minute from
//! hazards weighted by humidity, the afternoon, cooling air and fronts. With the cloud
//! stage on, cloud rain replaces natural drizzle events; showers and downpours keep their
//! hazards. Forced downpours are checked every tick. Random draws are keyed by seed and
//! time, so a world's weather follows from its seed — except under `[world.day] mode = "local"`, the one place a wall clock
//! enters the simulation.

use serde::{Deserialize, Serialize};

use crate::{DT, TICK_HZ, World};

/// What is falling (or hanging) in the sky.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RainMode {
    /// Neither event rain nor cloud rain.
    #[default]
    Clear,
    Drizzle,
    Shower,
    /// A storm: the heaviest rain, and the only mode with lightning.
    Downpour,
}

/// One lightning strike. The view carries the **most recent** strike, not a per-tick
/// flag, so a presenter that stages every few ticks still sees it and animates its flash
/// and decay from `tick` on its own frame clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Strike {
    /// The tick it struck.
    pub tick: u64,
    /// The column it struck: `x` along the ring, `z` into the depth.
    pub x: u32,
    pub z: u32,
    /// A per-strike draw for the bolt's shape, so every strike looks different and the
    /// same strike looks the same on every frame.
    pub seed: u32,
}

/// Everything the presenter knows about the weather and the time of day. `Copy`, a few
/// dozen bytes, filled once per tick.
///
/// **Visual quantities.** `day_phase`, `daylight` and `sun_elevation` are what to
/// *draw*. With the day clock off (`[world.day] mode = "off"`) they hold the fixed look
/// (noon or midnight) while the simulation's own light stays full day; the simulation
/// reads its light from the world, never from this view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherView {
    /// Air temperature, °C. Only differences matter to the model.
    pub temperature_c: f32,
    /// Relative humidity: the atmosphere store over the capacity at this temperature.
    /// Above 1 is supersaturated; [`Climate::rh_max`] triggers a forced downpour
    /// rather than clamping this value.
    pub rh: f32,
    pub mode: RainMode,
    /// The rate rain is falling at now, m/s. Zero exactly when `mode` is `Clear`.
    pub rain_m_per_s: f32,
    /// Ground fog density, 0 (none) to 1 (thick).
    pub fog: f32,
    /// Cloud cover, 0 (clear) to 1 (overcast): cloud-store thickness with the cloud
    /// stage on, otherwise a scaled RH. At least 0.6 / 0.75 / 0.9 by default while it
    /// drizzles / showers / pours ([`cloud_floor`]).
    pub cloud_cover: f32,
    /// Where in the day, `0..1`: 0 midnight, 0.5 noon, wrapping.
    pub day_phase: f32,
    /// How much daylight, 0 (night) to 1 (full day), smooth through twilight.
    pub daylight: f32,
    /// The sun's elevation above the horizon, radians; negative below it.
    pub sun_elevation: f32,
    /// YEAR-SUN: the drawn day's noon height, radians (the day clock's own without a
    /// season), so the drawn path can follow the tilt season.
    pub noon_elevation: f32,
    /// YEAR-SUN: the sun's apparent diameter and its light, 1 = today's (the year's mean):
    /// the distance season ([`crate::year::Season`]).
    pub sun_size: f32,
    pub sun_brightness: f32,
    /// SEASONS-YEAR: the drying the near sun brings, a share of today's rate
    /// ([`crate::year::YearSky::distance_heat_effect`]): an amount the simulation reads (like
    /// `rh` and `temperature_c`), 1 at a heat effect of 0 or with no season.
    pub life_heat: f32,
    /// The most recent lightning strike, if the world has had one.
    pub last_strike: Option<Strike>,
}

impl WeatherView {
    /// A clear noon: what a world with no weather state draws.
    pub const CLEAR_NOON: WeatherView = WeatherView {
        temperature_c: 26.0,
        rh: 0.0,
        mode: RainMode::Clear,
        rain_m_per_s: 0.0,
        fog: 0.0,
        cloud_cover: 0.0,
        day_phase: 0.5,
        daylight: 1.0,
        // The model's noon peak, 70° (`DayClock::noon_elevation_deg`).
        sun_elevation: 1.221_730_5,
        noon_elevation: 1.221_730_5,
        sun_size: 1.0,
        sun_brightness: 1.0,
        life_heat: 1.0,
        last_strike: None,
    };
}

impl Default for WeatherView {
    fn default() -> WeatherView {
        WeatherView::CLEAR_NOON
    }
}

// ================================================================== the model (WX1)

/// Ticks in one simulated minute: the cadence of the drift and the fronts.
pub const TICKS_PER_MIN: u64 = 60 * TICK_HZ as u64;
// The Clausius–Clapeyron slope, the forced-downpour humidity, the evaporation span, the
// stream's floor, the swell's time constants and the auto speed's exponent are
// `Climate` fields (`cc_per_c`, `rh_max`, `evaporation_rh_span`, `stream_floor_rh`,
// `swell_rise_s`, `swell_fall_s`, `auto_speed_exponent`); the sun's noon elevation,
// twilight and temperature peak are `DayClock` fields.

/// A lightning strike picks the highest of this many random sky-open columns.
pub const STRIKE_COLUMNS: usize = 4;

/// The weather stream: splitmix64 over the world seed, a key (the minute, or the tick for
/// what happens inside one) and a per-draw tag. The generator's own idiom.
const WEATHER_STREAM: u64 = 0x_5745_4154_4845_525F;
const TAG_DRIFT_A: u64 = 1;
const TAG_DRIFT_B: u64 = 2;
const TAG_FRONT: u64 = 3;
const TAG_FRONT_DEPTH: u64 = 4;
const TAG_RAIN: u64 = 5;
const TAG_GAP: u64 = 6;
const TAG_STRIKE_WAIT: u64 = 7;
const TAG_STRIKE_SEED: u64 = 8;
const TAG_SEASON_JITTER: u64 = 9;
const TAG_TREND_A: u64 = 10;
const TAG_TREND_B: u64 = 11;
const TAG_STRIKE_COLUMN: u64 = 16;
// The spell machine's draws are keyed by the count of draws, not the tick ([`Spell::drawn`]):
// tags apart from every tick-keyed one (`TAG_STRIKE_COLUMN` takes 16..16 + STRIKE_COLUMNS).
const TAG_SPELL_FAIR: u64 = 32;
const TAG_SPELL_KIND: u64 = 33;
const TAG_SPELL_LEN: u64 = 34;

/// A uniform draw in `[0, 1)` from the weather stream.
pub(crate) fn draw(seed: u64, key: u64, tag: u64) -> f64 {
    let z = WEATHER_STREAM
        ^ seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ key.wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ tag.wrapping_mul(0x1656_67B1_9E37_79F9);
    crate::unit_from_bits(crate::mix(z))
}

/// A standard normal draw (Box–Muller over two stream draws).
fn normal(seed: u64, key: u64) -> f64 {
    normal_tagged(seed, key, TAG_DRIFT_A, TAG_DRIFT_B)
}

/// A standard normal draw from the two stream draws under tags `a` and `b`.
fn normal_tagged(seed: u64, key: u64, a: u64, b: u64) -> f64 {
    let u1 = draw(seed, key, a).max(1e-300);
    let u2 = draw(seed, key, b);
    (-2.0 * u1.ln()).sqrt() * (core::f64::consts::TAU * u2).cos()
}

/// `3x² − 2x³` on `x` clamped to `[0, 1]`: an ease with flat ends.
fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

// ------------------------------------------------------------------ the day clock

/// How the day clock runs: `[world.day] mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DayMode {
    /// A day and night of [`DayClock::length_min`] simulated minutes.
    #[default]
    Cycle,
    /// The wall clock, with today's sunrise and sunset at [`DayClock::latitude`] and
    /// [`DayClock::longitude`] (06:00 and 18:00 on the local clock without them).
    Local,
    /// No night in the simulation: plants always lit, animals never sleep, no diurnal
    /// temperature. The picture holds [`DayClock::look`].
    Off,
}

/// The fixed picture of a clock that is off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    #[default]
    Day,
    Night,
}

/// `[world.day]`: Wrysk's decision 1 (2026-09-24).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DayClock {
    pub mode: DayMode,
    /// Cycle: one day and night, minutes of simulated time. Also the length of a "day"
    /// the climate's per-day rates count in when the clock is off.
    pub length_min: f64,
    /// Cycle: the share of it the sun is up.
    pub daylight: f64,
    /// Cycle: where a fresh world starts, on a 24-hour clock of its day.
    pub start_hour: f64,
    /// Local: the place whose sunrise and sunset the day follows, degrees (north, east).
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    /// Off only: the picture alone.
    pub look: Look,
    /// WX3 round 4, the plant night rule: while it is dark, plant maintenance and leaf
    /// loss (senescence) run at this fraction of their daytime rate — dark respiration
    /// and a resting leaf, instead of the leftover of the day clock (~12× nature) meeting
    /// the biological one (~3,000×), where one night is months of a plant's upkeep
    /// (`design/7_Research/ecology-parameter-audit-2026-09-28.md` §2). The applied rate is
    /// `rate × (d + (1 − d) · plant_night_factor)` with `d` = `World::life_daylight`, so
    /// twilight is continuous. Default 0.11 (`K_day / K_year` = 120 / 1,095 on the 12-min
    /// day / 8-h bio-year; updated from 0.05 in ECO-C2); 1 is no rule.
    /// Saprotrophs do not read it.
    pub plant_night_factor: f64,
    /// The sun's elevation at noon, degrees above the horizon. By day the elevation is
    /// a sine that peaks at this at the middle of the daylight.
    pub noon_elevation_deg: f64,
    /// Civil twilight, degrees: daylight is a smoothstep of the elevation over ±this many
    /// degrees about the horizon.
    pub twilight_deg: f64,
    /// Where in the daylight the day's temperature peaks, as a share of it from sunrise
    /// (2/3: two thirds of the way through); the afternoon convection bump is centred
    /// there.
    pub temperature_peak_fraction: f64,
    /// The share of the day the sun is up on the **civil** clock — the local mode without a
    /// place, and the fixed picture of a clock that is off — centred on noon (0.5: up from
    /// 06:00 to 18:00).
    pub civil_daylight: f64,
}

impl Default for DayClock {
    fn default() -> DayClock {
        DayClock {
            mode: DayMode::Cycle,
            length_min: 12.0,
            daylight: 0.67,
            start_hour: 8.0,
            latitude: None,
            longitude: None,
            look: Look::Day,
            plant_night_factor: 0.11,
            noon_elevation_deg: 70.0,
            twilight_deg: 6.0,
            temperature_peak_fraction: 2.0 / 3.0,
            civil_daylight: 0.5,
        }
    }
}

impl DayClock {
    /// Seconds in one of this clock's days: the unit the climate's per-day rates count.
    pub fn day_s(&self) -> f64 {
        match self.mode {
            DayMode::Local => 86_400.0,
            DayMode::Cycle | DayMode::Off => self.length_min * 60.0,
        }
    }

    /// The cycle's phase at `tick`: 0 midnight, 0.5 noon.
    pub fn cycle_phase(&self, tick: u64) -> f64 {
        (self.start_hour / 24.0 + tick as f64 * DT / (self.length_min * 60.0)).rem_euclid(1.0)
    }

    /// The cycle's sunrise and sunset phases: `0.5 ∓ daylight / 2`.
    pub fn cycle_rise_set(&self) -> (f64, f64) {
        (0.5 - self.daylight / 2.0, 0.5 + self.daylight / 2.0)
    }

    /// `(phase, sunrise, sunset)` at wall time `unix_s` (seconds since 1970, UTC).
    ///
    /// With a place: solar time there, from the standard NOAA approximation (the
    /// equation of time and the declination for the date), so solar noon is phase 0.5
    /// and the season sets the day's length. Without one: [`DayClock::civil_phase`] on
    /// the machine's own UTC offset.
    pub fn local_phase(&self, unix_s: f64) -> (f64, f64, f64) {
        let (Some(lat), Some(lon)) = (self.latitude, self.longitude) else {
            return self.civil_phase(unix_s, local_utc_offset_s());
        };
        let days = (unix_s / 86_400.0).floor();
        let utc_min = (unix_s - days * 86_400.0) / 60.0;
        let (doy, year_days) = day_of_year(days as i64);
        let g = core::f64::consts::TAU / year_days * (doy as f64 + (utc_min / 60.0 - 12.0) / 24.0);
        let eqtime = 229.18
            * (0.000075 + 0.001868 * g.cos()
                - 0.032077 * g.sin()
                - 0.014615 * (2.0 * g).cos()
                - 0.040849 * (2.0 * g).sin());
        let decl = 0.006918 - 0.399912 * g.cos() + 0.070257 * g.sin() - 0.006758 * (2.0 * g).cos()
            + 0.000907 * (2.0 * g).sin()
            - 0.002697 * (3.0 * g).cos()
            + 0.00148 * (3.0 * g).sin();
        let lat = lat.to_radians();
        let cos_ha = (90.833f64.to_radians().cos() / (lat.cos() * decl.cos())
            - lat.tan() * decl.tan())
        .clamp(-1.0, 1.0);
        let day = (cos_ha.acos().to_degrees() / 180.0).clamp(0.05, 0.95);
        let noon_min = 720.0 - 4.0 * lon - eqtime;
        let phase = (0.5 + (utc_min - noon_min) / 1440.0).rem_euclid(1.0);
        (phase, 0.5 - day / 2.0, 0.5 + day / 2.0)
    }

    /// Sunrise and sunset, as phases, on the civil clock: centred on noon, the sun up for
    /// [`DayClock::civil_daylight`] of the day.
    pub fn civil_rise_set(&self) -> (f64, f64) {
        (0.5 - self.civil_daylight / 2.0, 0.5 + self.civil_daylight / 2.0)
    }

    /// `(phase, sunrise, sunset)` on the civil clock `utc_offset_s` from UTC: the local
    /// clock's own hour, with the sun up from 06:00 to 18:00 at the default
    /// [`DayClock::civil_daylight`].
    pub fn civil_phase(&self, unix_s: f64, utc_offset_s: f64) -> (f64, f64, f64) {
        let (rise, set) = self.civil_rise_set();
        (((unix_s + utc_offset_s) / 86_400.0).rem_euclid(1.0), rise, set)
    }

    /// Where the simulation's sun is at `tick`: the cycle, the wall clock, or noon when
    /// the clock is off.
    pub fn sun(&self, tick: u64, wall_s: Option<f64>) -> Sun {
        match self.mode {
            DayMode::Cycle => {
                let (rise, set) = self.cycle_rise_set();
                Sun::at(self, self.cycle_phase(tick), rise, set)
            }
            DayMode::Local => {
                let now = wall_s.unwrap_or_else(wall_clock_s);
                let (phase, rise, set) = self.local_phase(now);
                Sun::at(self, phase, rise, set)
            }
            DayMode::Off => {
                let (rise, set) = self.civil_rise_set();
                Sun::at(self, 0.5, rise, set)
            }
        }
    }
}

/// The wall clock, seconds since 1970 UTC. Read only by a `local` day clock.
fn wall_clock_s() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// The machine's UTC offset in seconds, from `date +%z` (this crate has no unsafe code
/// and no time-zone table), read once an hour. Zero if it cannot be read.
fn local_utc_offset_s() -> f64 {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(f64, f64)>> = Mutex::new(None);
    let now = wall_clock_s();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, offset)) = *cache
        && (now - at).abs() < 3600.0
    {
        return offset;
    }
    let offset = std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| {
            let s = s.trim();
            let sign = if s.starts_with('-') { -1.0 } else { 1.0 };
            let digits = s.trim_start_matches(['+', '-']);
            (digits.len() == 4).then_some(())?;
            let h: f64 = digits[..2].parse().ok()?;
            let m: f64 = digits[2..].parse().ok()?;
            Some(sign * (h * 3600.0 + m * 60.0))
        })
        .unwrap_or(0.0);
    *cache = Some((now, offset));
    offset
}

/// `(day of the year from 0, days in that year)` for a day count since 1970-01-01.
fn day_of_year(days: i64) -> (i64, f64) {
    // Howard Hinnant's civil_from_days, for the year alone.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy_march = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy_march + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let jan1 = days_from_civil(year);
    (days - jan1, if leap { 366.0 } else { 365.0 })
}

/// Days since 1970-01-01 of 1 January of `year`.
fn days_from_civil(year: i64) -> i64 {
    let y = year - 1; // January counts in the previous March-based year
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = 306; // 1 January is day 306 of the March-based year
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The sun at one moment: where in the day it is, and how high.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sun {
    /// 0 midnight, 0.5 noon.
    pub phase: f64,
    /// Sunrise and sunset, as phases.
    pub rise: f64,
    pub set: f64,
    /// Radians above the horizon; negative at night.
    pub elevation: f64,
    /// 0 (night) to 1 (day), a smoothstep of the elevation over civil twilight.
    pub daylight: f64,
}

impl Sun {
    /// The sun at `phase` on a day that rises at `rise` and sets at `set`.
    ///
    /// By day the elevation is a sine that peaks at [`DayClock::noon_elevation_deg`] at the
    /// middle of the daylight and crosses zero at sunrise and sunset. By night it is the
    /// negative sine over the night, scaled so the curve's slope is continuous at the
    /// horizon. Daylight is a smoothstep over [`DayClock::twilight_deg`].
    pub fn at(clock: &DayClock, phase: f64, rise: f64, set: f64) -> Sun {
        let peak = clock.noon_elevation_deg.to_radians();
        let day = (set - rise).clamp(1e-6, 1.0 - 1e-6);
        let night = 1.0 - day;
        let since_rise = (phase - rise).rem_euclid(1.0);
        let elevation = if since_rise <= day {
            peak * (core::f64::consts::PI * since_rise / day).sin()
        } else {
            let depth = (peak * night / day).min(core::f64::consts::FRAC_PI_2);
            -depth * (core::f64::consts::PI * (since_rise - day) / night).sin()
        };
        let tw = clock.twilight_deg.to_radians();
        let x = ((elevation + tw) / (2.0 * tw)).clamp(0.0, 1.0);
        Sun {
            phase,
            rise,
            set,
            elevation,
            daylight: x * x * (3.0 - 2.0 * x),
        }
    }

    /// The temperature peak: `peak_fraction` of the way through the daylight
    /// ([`DayClock::temperature_peak_fraction`]).
    pub fn peak(&self, peak_fraction: f64) -> f64 {
        (self.rise + (self.set - self.rise) * peak_fraction).rem_euclid(1.0)
    }
}

/// The diurnal temperature curve, `−1` at sunrise and `+1` `peak_fraction` of the way
/// through the daylight: a half cosine up to the peak and a half cosine back down to the
/// next sunrise.
pub fn diurnal_shape(phase: f64, rise: f64, set: f64, peak_fraction: f64) -> f64 {
    let up = ((set - rise) * peak_fraction).clamp(1e-6, 1.0 - 1e-6);
    let p = (phase - rise).rem_euclid(1.0);
    let pi = core::f64::consts::PI;
    if p <= up {
        -(pi * p / up).cos()
    } else {
        -(pi * (1.0 + (p - up) / (1.0 - up))).cos()
    }
}

/// The afternoon (convection) bump: 1 at the temperature peak, a Gaussian `width` of the
/// cycle wide, measured round the clock.
pub fn afternoon_bump(sun: &Sun, width: f64, peak_fraction: f64) -> f64 {
    if !(width > 0.0) {
        return 0.0;
    }
    let d = (sun.phase - sun.peak(peak_fraction)).rem_euclid(1.0);
    let d = d.min(1.0 - d);
    (-0.5 * (d / width).powi(2)).exp()
}

// ------------------------------------------------------------------ the climate

/// One rain mode's row of the climate: its hazard, its rate, and when it stops.
///
/// `λ = lambda_max_per_h · σ((H − rh50) / width) · max(0, 1 + g_aft·A + g_cool·K + g_front·F)`
/// events per simulated hour ([`hazard`]). `H` is the mode's humidity reading
/// ([`reads_moisture`]): RH for drizzle, a saturation effect; the moisture `M` for the
/// convective modes, shower and downpour (WX1b).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RainParams {
    /// Events per simulated hour at saturation of the logistic and no boosts.
    pub lambda_max_per_h: f64,
    /// The humidity (RH, or `M` for a convective mode) at which the logistic is half.
    pub rh50: f64,
    /// The logistic's width in the same reading.
    pub width: f64,
    /// Gains on the afternoon bump `A`, the cooling rate `K` (°C per simulated hour,
    /// capped) and a fresh front `F`.
    pub g_aft: f64,
    pub g_cool: f64,
    pub g_front: f64,
    /// The rate it rains at, in multiples of [`crate::Config::rain_m_per_s`] (R₀).
    pub rate_r0: f64,
    /// The event ends when its humidity reading (RH, or `M`) falls to this.
    pub stop_rh: f64,
    /// Or when it has rained this long, minutes of nature (the weather speed divides it).
    pub longest_min: f64,
    /// While it rains the air relaxes toward this much cooler, °C.
    pub cool_c: f64,
}

/// Every [`RainParams`] key as an optional override: one row of `[world.climate.<mode>]`.
macro_rules! rain_keys {
    ($($k:ident),* $(,)?) => {
        /// A `[world.climate.<mode>]` table: any [`RainParams`] key, each replacing the
        /// preset's.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        pub struct RainSpec { $(pub $k: Option<f64>,)* }
        impl RainSpec {
            fn apply(&self, to: &mut RainParams) { $(if let Some(v) = self.$k { to.$k = v; })* }
            fn capture(from: &RainParams) -> RainSpec { RainSpec { $($k: Some(from.$k),)* } }
        }
    };
}
rain_keys!(
    lambda_max_per_h,
    rh50,
    width,
    g_aft,
    g_cool,
    g_front,
    rate_r0,
    stop_rh,
    longest_min,
    cool_c,
);

/// How much faster than nature the weather runs: `[world.climate] weather_speed`, a
/// number or `"auto"` (Wrysk's decision 8, 2026-09-24: on a short day, faster than
/// nature, but not by the whole compression of the day).
///
/// `auto` is `(24 h / cycle length)^0.65`: 5.0 on the default 2 h day, 1 on a 24 h
/// cycle and under the `local` clock (`off` counts `length_min`).
/// [`Climate::at_speed`] says what it scales and what it leaves alone.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum WeatherSpeed {
    #[default]
    Auto,
    Fixed(f64),
}

/// Seconds in a day of nature: what the preset's "days" (the drift's time scale, a
/// front's recovery) count before the weather speed divides them.
pub const NATURE_DAY_S: f64 = 86_400.0;

impl WeatherSpeed {
    /// The factor on this clock.
    pub fn factor(self, day: &DayClock, auto_exponent: f64) -> f64 {
        match self {
            WeatherSpeed::Fixed(x) => x,
            WeatherSpeed::Auto => match day.mode {
                DayMode::Local => 1.0,
                DayMode::Cycle | DayMode::Off => {
                    (1440.0 / day.length_min).powf(auto_exponent)
                }
            },
        }
    }
}

/// `"auto"` or a number in a TOML file; a number in a snapshot (`auto` as −1), because
/// postcard cannot tell a string from a number without being told.
impl Serialize for WeatherSpeed {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match (self, s.is_human_readable()) {
            (WeatherSpeed::Auto, true) => s.serialize_str("auto"),
            (WeatherSpeed::Auto, false) => s.serialize_f64(-1.0),
            (WeatherSpeed::Fixed(x), _) => s.serialize_f64(*x),
        }
    }
}

impl<'de> Deserialize<'de> for WeatherSpeed {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<WeatherSpeed, D::Error> {
        struct V;
        impl serde::de::Visitor<'_> for V {
            type Value = WeatherSpeed;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("\"auto\" or a positive number")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<WeatherSpeed, E> {
                if v == "auto" {
                    Ok(WeatherSpeed::Auto)
                } else {
                    Err(E::custom(format!(
                        "weather_speed is \"auto\" or a number, not {v:?}"
                    )))
                }
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<WeatherSpeed, E> {
                Ok(if v < 0.0 {
                    WeatherSpeed::Auto
                } else {
                    WeatherSpeed::Fixed(v)
                })
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<WeatherSpeed, E> {
                self.visit_f64(v as f64)
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<WeatherSpeed, E> {
                self.visit_f64(v as f64)
            }
        }
        if d.is_human_readable() {
            d.deserialize_any(V)
        } else {
            d.deserialize_f64(V)
        }
    }
}

/// The named climates: `[world.climate] preset`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClimatePreset {
    /// Lowland tropical rainforest: warm, almost seasonless, wet, with afternoon storms.
    #[default]
    TropicalJungle,
}

impl ClimatePreset {
    pub const ALL: [ClimatePreset; 1] = [ClimatePreset::TropicalJungle];

    pub fn name(self) -> &'static str {
        match self {
            ClimatePreset::TropicalJungle => "tropical_jungle",
        }
    }

    pub fn find(name: &str) -> Option<ClimatePreset> {
        ClimatePreset::ALL.into_iter().find(|p| p.name() == name)
    }

    pub fn climate(self) -> Climate {
        match self {
            ClimatePreset::TropicalJungle => Climate::tropical_jungle(),
        }
    }
}

/// **A moment of the Cubarium biological year** ([`Climate::year`]): which biological year
/// since tick 0 (`0, 1, 2, ...`) and where in it, `[0, 1)`. Decoupled from the Core's
/// progressive dry-season cycle (ECO-C2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Year {
    pub number: i64,
    pub phase: f64,
}

/// **State of the Core's progressive wet/dry maintenance cycle** ([`Climate::dry_season_cycle`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrySeasonCycle {
    /// Zero-based cycle index (`0` = first dry season after `dry_season_phase_days`).
    pub cycle: u64,
    /// Whether this moment is inside the cycle's dry season.
    pub in_dry: bool,
    /// Dry-season length of this cycle, world days.
    pub dry_days: f64,
    /// Wet-season length following this cycle's dry spell, world days.
    pub wet_days: f64,
    /// Elapsed world days within this cycle (`[0, dry_days + wet_days)`).
    pub offset_days: f64,
}

/// **Dry-season clock state** for biological rules timed against the Core's dry cycle
/// (e.g. breeding conceived after a dry season ends, [`Climate::dry_season_clock`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrySeasonClock {
    /// Dry seasons are disabled (`!dry_season`, zero period, or zero length).
    Off,
    /// Dry seasons are enabled, before the first dry season starts (`days < dry_season_phase_days`).
    BeforeFirst,
    /// Inside cycle `c`: drought while `c.in_dry`, post-dry wet spell for `c.offset_days - c.dry_days`.
    Cycle(DrySeasonCycle),
}

/// **Master ecological clocks & primary-production inputs** (ECO-C4a derivation layer):
/// plant and animal per-second rates are derived from these few inputs so changing a clock
/// or `p_world` recomputes every derived rate coherently without hand-editing hundreds of
/// constants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EcologyClocks {
    /// World day length, seconds (`DayClock::day_s()`, default `720.0` = 12 min, `K_day = 120×`).
    pub day_s: f64,
    /// Daylight fraction of the world day (`DayClock::daylight`, default `0.67`).
    pub daylight: f64,
    /// Plant night upkeep/senescence multiplier (`DayClock::plant_night_factor`, default `0.11`).
    pub plant_night_factor: f64,
    /// Biological year length, seconds (`Climate::bio_year_days * day_s`, default `28,800.0` = 8 h).
    pub bio_year_s: f64,
    /// Animal metabolic clock ratio over the world day (`K_metab / K_day`, default `1.5` = `180× / 120×`).
    pub k_metab_over_day: f64,
    /// World primary-production multiplier over Earth tropical/subtropical NPP (`P_world`, default `18.0`).
    pub p_world: f64,
}

impl EcologyClocks {
    /// Shipped Stage C4a `P4` defaults: 12-min world day, 8-h biological year (`40` world days),
    /// `180×` metabolic clock (`k_metab_over_day = 1.5`), `plant_night_factor = 0.11`, `p_world = 18.0`.
    pub const DEFAULT: Self = Self {
        day_s: 12.0 * 60.0,
        daylight: 0.67,
        plant_night_factor: 0.11,
        bio_year_s: 40.0 * 12.0 * 60.0,
        k_metab_over_day: 1.5,
        p_world: 18.0,
    };

    /// Build clocks from a world's [`DayClock`] and [`Climate`], keeping the caller's metabolic
    /// ratio and `p_world` (falling back to [`Self::DEFAULT`] for disabled/zero clocks).
    pub fn from_world(
        day: &DayClock,
        climate: &Climate,
        k_metab_over_day: f64,
        p_world: f64,
    ) -> Self {
        let day_s = if day.day_s() > 0.0 { day.day_s() } else { Self::DEFAULT.day_s };
        let bio_year_s = if climate.bio_year_days > 0.0 {
            climate.bio_year_days * day_s
        } else {
            Self::DEFAULT.bio_year_s
        };
        Self {
            day_s,
            daylight: day.daylight.clamp(0.01, 1.0),
            plant_night_factor: day.plant_night_factor.clamp(0.0, 1.0),
            bio_year_s,
            k_metab_over_day,
            p_world,
        }
    }

    /// Sunlit seconds per biological year (`bio_year_s * daylight`).
    pub const fn photo_year_s(self) -> f64 {
        self.bio_year_s * self.daylight
    }

    /// Effective plant upkeep/senescence seconds per biological year
    /// (`bio_year_s * (daylight + plant_night_factor * (1 - daylight))`).
    pub const fn active_year_s(self) -> f64 {
        self.bio_year_s * (self.daylight + self.plant_night_factor * (1.0 - self.daylight))
    }

    /// Effective animal awake-equivalent fraction of a world day at `sleep_upkeep`.
    pub const fn eff_day_frac(self, sleep_upkeep: f64) -> f64 {
        self.daylight + (1.0 - self.daylight) * sleep_upkeep
    }
}

impl Default for EcologyClocks {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// **Ecological clock and primary-production scaling inputs** (`[world.ecology]`, ECO-C4a /
/// CLOCK-KNOBS): the two cross-layer scaling knobs that sit beside `[world.day]` and
/// `[world.climate]` to form [`EcologyClocks`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EcologyScale {
    /// Animal metabolic clock ratio over the world day (`K_metab / K_day`, default `1.5` = `180× / 120×`).
    pub k_metab_over_day: f64,
    /// World primary-production multiplier over Earth tropical/subtropical NPP (`P_world`, default `18.0`).
    pub p_world: f64,
}

impl Default for EcologyScale {
    fn default() -> Self {
        Self {
            k_metab_over_day: EcologyClocks::DEFAULT.k_metab_over_day,
            p_world: EcologyClocks::DEFAULT.p_world,
        }
    }
}

impl Year {
    /// Whether the phase lies in the window of `width` (a share of the year) opening at
    /// `start`, wrapping past the year's end; a width of 1 or more is the whole year, 0 none.
    pub fn in_window(&self, start: f64, width: f64) -> bool {
        if !(width > 0.0) {
            return false;
        }
        width >= 1.0 || (self.phase - start).rem_euclid(1.0) < width
    }
}

/// `[world.climate]`: a named preset of the keys below, any of which the table can
/// override one by one (`[world.climate.downpour] rate_r0 = 1.2`, say). The preset sets
/// temperature and wetness; the landform still sets how much water the world has.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ClimateSpec", into = "ClimateSpec")]
pub struct Climate {
    pub preset: ClimatePreset,
    /// How much faster than nature the weather runs ([`WeatherSpeed`]). The time
    /// constants below are **nature's**; [`Climate::at_speed`] applies it.
    pub weather_speed: WeatherSpeed,
    /// Mean air temperature, °C.
    pub temperature_c: f64,
    /// The diurnal swing, ± °C: coolest at sunrise, warmest two thirds through the day.
    pub diurnal_c: f64,
    /// Day-to-day drift: a mean-reverting random walk with this standard deviation, °C,
    /// over `drift_days` days of nature.
    pub drift_sd_c: f64,
    pub drift_days: f64,
    /// Cold fronts per day; each cools by a depth drawn from `front_min_c..front_max_c`
    /// over `front_onset_min` and recovers over `front_recovery_days`. `F` is 1 for the
    /// first `front_window_min` after one arrives.
    pub fronts_per_day: f64,
    pub front_min_c: f64,
    pub front_max_c: f64,
    pub front_onset_min: f64,
    pub front_recovery_days: f64,
    pub front_window_min: f64,
    /// Rain cooling's time constant, simulated minutes (the depth is per mode).
    pub rain_cool_min: f64,
    /// What the air holds at the mean temperature, as a share of the world's water.
    pub capacity_share: f64,
    /// The afternoon bump's width, as a share of the cycle.
    pub afternoon_width: f64,
    /// The cooling rate `K` is capped here, °C per simulated hour.
    pub cooling_cap_c_per_h: f64,
    /// After an event, the next natural start waits a gap drawn from this range, seconds
    /// of simulated time. `0 / 0` turns the gap off.
    pub dry_gap_min_s: f64,
    pub dry_gap_max_s: f64,
    /// **The storm draw's cadence** (WEATHER-TIMING, Wrysk 2026-12-07: "now that days are 12
    /// minutes, we have the option of having short rain storms make sense on the same time
    /// scale"): a natural start is drawn every this many seconds of simulated time, each draw
    /// with probability `1 − e^(−λ · rain_draw_s / 3600)`. 60 was the old once-a-minute draw,
    /// which on a 12-minute day let storms start only on the even hours. Not scaled by the
    /// weather speed.
    pub rain_draw_s: f64,
    /// **Rainier and drier days** (WEATHER-TIMING, Wrysk 2026-12-07: "there can be days that
    /// are more rainy than others so like weather shifts trends over longer day+ scales"):
    /// the natural hazards are multiplied by a smooth, seeded, log-normal trend
    /// `exp(wet_trend_sd · z(t) − wet_trend_sd² · var(t) / 2)` (mean 1), `z` a standard normal
    /// drawn every `wet_trend_days` world days and eased between draws. Derived from the
    /// world seed and the tick: nothing saved. `wet_trend_sd = 0` turns it off.
    pub wet_trend_sd: f64,
    pub wet_trend_days: f64,
    /// **Rain comes in spells sized on the game clock** (RAIN-SPELLS, Wrysk 2026-12-10, card
    /// 20261208-kqqkt: "irl you get days where half or the entire day is rain. other days have a
    /// storm front come in for an hour and thats it"): a weather state machine ([`Spell`]). After
    /// a spell a fair stretch is drawn; when it is over, the next spell is drawn, its kind and
    /// its length first, and it starts once the sky holds its rain at its least rate above
    /// `spell_floor_m` (fair days load the sky). It runs:
    ///
    /// - a **rainy day**: steady rain for `spell_rainy_min_h..spell_rainy_max_h` game hours, at the
    ///   rate the sky's water above `spell_floor_m` lasts the rest of the spell, held to
    ///   `spell_rainy_r0_min..spell_rainy_r0_max` R₀ (none once the sky is at the floor: the spell
    ///   keeps its overcast);
    /// - a **storm front**: `spell_storm_edge_h` game hours of clouds rolling in, then
    ///   `spell_storm_min_h..spell_storm_max_h` of hard rain at the downpour's `rate_r0`, with its
    ///   lightning, then `spell_storm_edge_h` of clearing rain at `spell_storm_tail_r0`.
    ///
    /// A spell is a rainy day with probability `spell_rainy_share` times the season's rain
    /// multiplier ([`Climate::season_rain_scale`]), else a storm front. A fair stretch is
    /// `spell_fair_min_h..spell_fair_max_h` wet-season game hours, run at the natural rain's
    /// multiplier ([`Climate::rain_scale`]: the season and the day-scale trend) as it changes, so
    /// a dry season brings long fair stretches and few rainy days, and the rain's return ends
    /// one soon after; in the wet season a fuller sky runs it out faster
    /// ([`Climate::spell_full_m`]). A running spell ends early once a dry season has taken the
    /// sky under `spell_floor_m` (the Core's draw, [`Climate::dry_season_rh`]): it has nothing
    /// left to rain until the season eases out, so it does not hold its overcast over dry ground. Between spells the shower's own hazard still draws a
    /// brief convective shower; the downpour's natural draw is the storm front's now. Every draw
    /// is uniform in its range. A game hour is a 24th of [`DayClock::day_s`] (30 s on the
    /// 12-minute day), not scaled by the weather speed. `spells = false`: WEATHER-TIMING's
    /// hazard draws for every mode, each event ending at its `stop_rh`.
    pub spells: bool,
    pub spell_fair_min_h: f64,
    pub spell_fair_max_h: f64,
    pub spell_floor_m: f64,
    pub spell_rainy_share: f64,
    pub spell_rainy_min_h: f64,
    pub spell_rainy_max_h: f64,
    pub spell_rainy_r0_min: f64,
    pub spell_rainy_r0_max: f64,
    pub spell_storm_min_h: f64,
    pub spell_storm_max_h: f64,
    pub spell_storm_edge_h: f64,
    pub spell_storm_tail_r0: f64,
    /// The cloud cover a spell's sky has at least (visual only): all through a rainy day, and
    /// through a storm front's hard rain, ramped up over its build-up and down over its clearing.
    pub spell_overcast: f64,
    /// **A fuller sky brings the next spell sooner** (Wrysk 2026-12-10, card 20261208-kqqkt, A):
    /// in the wet season a fair stretch runs out faster by the sky's water above
    /// `spell_floor_m` over this moisture's, when that is more than 1 ([`sky_fullness`]). A
    /// lake world's extra evaporation rains out in the wet season rather than building up
    /// aloft; a drier sky leaves the stretches as drawn (the start gate waits on it). The dry
    /// season takes none of it, eased by its level. At or under `spell_floor_m`: off.
    pub spell_full_m: f64,
    /// **The biological year** (ECO-C2, Wrysk 2026-12-02: "i think 8h is fine", decoupled from
    /// the Core's wet/dry maintenance cycle): world days (`DayClock::day_s`) per biological
    /// year. Default `40.0` world days (`40 × 12 min = 8.0 h = 28,800 s`, `K_year = 1,095×`
    /// nature). Drives [`Climate::year`] and annual breeding (`litters_per_year`). `0` turns
    /// the year clock off (`Climate::year` returns `None`).
    pub bio_year_days: f64,
    /// **The Core's progressive dry-season cycle** (DRY-SEASON → CORE-SEASON → ECO-C2, Wrysk
    /// 2026-12-02: first dry season 5–10 days in, "dry seasons should get longer and wet
    /// seasons shorter as we progress"): the Core shuts down its pump (`Config::core`), the
    /// air warms by `dry_season_warm_c`, and drained ground dries down. Off: seasonless.
    ///
    /// Counts **world days** ([`DayClock::day_s`]) from tick 0: an initial wet stretch of
    /// `dry_season_phase_days`, then cycle `k = 0, 1, 2, …` each having a dry spell
    /// `min(dry_season_len_days + k · dry_season_len_step_days, dry_season_len_max_days)`
    /// followed by a wet spell
    /// `max(wet_0 − (k + 1) · dry_season_wet_step_days, dry_season_wet_min_days)` where
    /// `wet_0 = max(dry_season_every_days − dry_season_len_days, 0)`. Setting both step
    /// knobs to `0` recovers a constant period of `dry_season_every_days`. Not scaled by
    /// weather speed and independent of [`Climate::bio_year_days`].
    pub dry_season: bool,
    /// Base wet+dry reference period, world days (`wet_0 = max(dry_season_every_days -
    /// dry_season_len_days, 0)`; with `dry_season_wet_step_days > 0`, wet spell `k` is
    /// `max(wet_0 - (k + 1) * wet_step, wet_min)`, so cycle 0 runs `dry_0 + (wet_0 - wet_step)`).
    /// `0` disables dry seasons.
    pub dry_season_every_days: f64,
    /// Cycle-0 dry-season length, world days (0: no dry season).
    pub dry_season_len_days: f64,
    /// World days from founding (tick 0) to the first dry season's start.
    pub dry_season_phase_days: f64,
    /// Additional world days added to each subsequent dry season (`0`: constant dry length).
    pub dry_season_len_step_days: f64,
    /// Upper cap on a progressive dry season's length, world days.
    pub dry_season_len_max_days: f64,
    /// World days subtracted from each subsequent wet spell (`0`: constant wet length).
    pub dry_season_wet_step_days: f64,
    /// Lower floor on a progressive wet spell's length, world days.
    pub dry_season_wet_min_days: f64,
    /// **When each dry season starts is somewhat hard to predict** (WEATHER-TIMING, Wrysk
    /// 2026-12-07: "it should be somewhat hard to predict"): dry season `k` starts
    /// `dry_season_jitter_days · (2u_k − 1)` world days from its scheduled day, `u_k` a seeded
    /// uniform draw per cycle; its length is kept, so the wet spells either side give and
    /// take. The amplitude is held under 0.45 of the shortest wet spell and under
    /// `dry_season_phase_days`, so the seasons never overlap or start before founding. Every
    /// reader of the dry-season clock sees the shifted schedule ([`Climate::dry_season_cycle`]).
    pub dry_season_jitter_days: f64,
    /// The natural rain hazards' multiplier in the heart of a dry season (0: no natural
    /// rain). 1 from CORE-SEASON to WEATHER-TIMING (the season dried the world through the
    /// Core's pump and its warmth alone; 0.05 was DRY-SEASON's). Since WEATHER-TIMING the
    /// multiplier is eased, not a step ([`Climate::dry_season_level`]): from 1 toward this over
    /// `dry_season_lead_days` before a dry season starts, and back over `dry_season_lag_days`
    /// after it ends (Wrysk 2026-12-07: "it starts raining less frequently into the dry
    /// season. so the transition doesnt have to be a binary switch").
    pub dry_season_rain: f64,
    pub dry_season_lead_days: f64,
    pub dry_season_lag_days: f64,
    /// **The season's warmth** (CORE-SEASON, Wrysk: the dry season "runs warmer"; the Core's
    /// cooling circulation is off): the air relaxes toward this much warmer inside a season,
    /// and back after, over `dry_season_warm_min` simulated minutes (not scaled by the weather
    /// speed). The target itself eases in over `dry_season_lead_days` and out over
    /// `dry_season_lag_days` ([`Climate::dry_season_level`], WEATHER-TIMING). Warmer air holds more (`cc_per_c`), so the clouds burn off, the skies read
    /// clear and the ground dries faster; the convective modes read the moisture against the
    /// warmer air too ([`World::moisture`]).
    pub dry_season_warm_c: f64,
    pub dry_season_warm_min: f64,
    /// Whether a dry season holds the forced downpour at `rh_max` off (DRY-SEASON's rule;
    /// off since CORE-SEASON, kept for comparison).
    pub dry_season_hold_valve: bool,
    /// **The dry season's sun dries the topsoil** (ECO-REBALANCE DRY-SOIL): exposed ground
    /// loses pore water to the air at this reference rate, metres of water a second over a
    /// column's footprint, times the dry season's level ([`Climate::dry_season_level`], so it
    /// eases in and out with the season), the air's demand ([`evaporation_scale`] under the
    /// closed budget) and the near sun's heat ([`crate::World::life_heat`]). A column gives it
    /// only once its sky-open run holds no free water, from the soil run under its surface,
    /// to `dry_soil_evaporation_depth_m` deep, top layer first, limited by the water held
    /// there; a column whose saturated zone reaches into that depth keeps its water. What it
    /// takes is evaporation ([`crate::Ledger::evaporation_out`], its share
    /// [`crate::Ledger::soil_evaporation_out`]) into the atmosphere ([`crate::water::dry_soil`]).
    /// 0: soil water leaves only through leaves and drainage.
    pub dry_soil_evaporation_m_per_s: f64,
    /// How deep under the surface the dry season's sun draws soil water from, metres (rounded
    /// to whole rows).
    pub dry_soil_evaporation_depth_m: f64,
    /// **The dry season's air is desert-dry** (ECO-REBALANCE DRY-AIR, Wrysk 2026-12-11, card
    /// 20261211-rv2zb: "about 20 % humidity", Arizona): under the closed budget, with the Core
    /// on, the Core draws the sky's vapour above `1 − level · (1 − dry_season_rh)` of what the
    /// air holds at the season's mean temperature (the climate's mean plus the season's warmth,
    /// [`crate::World::moisture`]'s basis, so the draw follows the store and not the hour's
    /// warmth) into its reservoir, `level` the dry season's ([`Climate::dry_season_level`]), so
    /// the target eases down over the lead and back up over the lag. The vapour relaxes to it
    /// over `dry_air_draw_s` ([`crate::water::core_draw`]). The cloud is not drawn: in air this
    /// dry it burns off into vapour (`cloud_evaporate_min`) and the draw takes that. 1: off.
    pub dry_season_rh: f64,
    /// The dry season's draw's time constant, seconds of simulated time (not scaled by the
    /// weather speed): the vapour above the target goes `1 − e^(−dt / dry_air_draw_s)` of the way
    /// each water step. 0: all of it at once.
    pub dry_air_draw_s: f64,
    /// **The wet season opens with the rain the dry air lost** (ECO-REBALANCE WET-BREAK, Wrysk
    /// 2026-12-14, card 20261214-s5d48): once the dry season is over (its level 0), the Core
    /// breathes the vapour it drew ([`crate::Ledger::core_drawn`]) and has not yet returned back
    /// into the sky, `1 − e^(−dt / wet_break_s)` of what it still owes each water step, never more
    /// than its reservoir holds ([`crate::water::core_return`]). Seconds of simulated time (not
    /// scaled by the weather speed). 0: all of it at once.
    pub wet_break_s: f64,
    /// Fog forms at or above `fog_form_rh` (with no shower or downpour falling) in the
    /// dawn window — from `fog_dawn_before` of the cycle before sunrise to
    /// `fog_dawn_after` after — or while the air cools faster than
    /// `fog_cooling_c_per_h`. Its density rises toward
    /// `min(1, (RH − fog_clear_rh) / fog_span_rh)` over `fog_form_min`, and it clears over
    /// `fog_clear_min` once RH falls under `fog_clear_rh` or the sun is `fog_burn_after`
    /// of the cycle past sunrise.
    pub fog_form_rh: f64,
    pub fog_clear_rh: f64,
    pub fog_span_rh: f64,
    pub fog_dawn_before: f64,
    pub fog_dawn_after: f64,
    pub fog_burn_after: f64,
    pub fog_cooling_c_per_h: f64,
    pub fog_form_min: f64,
    pub fog_clear_min: f64,
    /// Lightning in a downpour: strikes a Poisson process of this mean interval, each
    /// interval clamped to `strike_min_s..strike_max_s`, seconds.
    pub strike_mean_s: f64,
    pub strike_min_s: f64,
    pub strike_max_s: f64,
    /// The **stream swell** (WX1 addendum): while it rains, the spring's stream runs at
    /// `reentry_m3_per_s · (1 + s)`, with `s` relaxing toward
    /// `storm_stream_gain · clamp(rate / downpour rate, 0, 1)`; 0 turns it off. Paid for
    /// by the store the stream already draws on, above its floor.
    pub storm_stream_gain: f64,
    /// The host's opening rain ([`World::open_with_rain`]) falls at least this long,
    /// seconds, before its stop humidity may end it.
    pub opening_min_s: f64,
    /// The Clausius–Clapeyron slope: what the air holds grows by this fraction per °C
    /// (0.07: 7 % per °C).
    pub cc_per_c: f64,
    /// Reaching this humidity starts a forced downpour, without clamping it (held off
    /// inside a dry season with `dry_season_hold_valve`). With the cloud stage it reads the
    /// whole sky, vapour and cloud ([`World::sky_rh`]), and is a far safety valve: the cloud
    /// rains its excess out long before (the stage holds the sky near 1.0-1.25).
    pub rh_max: f64,
    /// Evaporation from open water scales with `max(0, 1 − RH) / evaporation_rh_span`:
    /// the configured rate at RH `1 − span`, none at saturation.
    pub evaporation_rh_span: f64,
    /// The atmosphere-fed stream draws only while the sky stands above this RH (WX1b).
    pub stream_floor_rh: f64,
    /// The stream swell's time constants, seconds of simulated time: it rises toward its
    /// target over `swell_rise_s` while it rains and falls back over `swell_fall_s` after
    /// (~95 % gone 2.5 min after the event). Not scaled by the weather speed.
    pub swell_rise_s: f64,
    pub swell_fall_s: f64,
    /// The exponent of the `auto` weather speed: `(24 h / cycle length)^auto_speed_exponent`.
    pub auto_speed_exponent: f64,
    /// The relative humidity a closed world's sky is founded at (WX1b).
    pub founding_rh: f64,
    /// The sky's cloud cover (visual only). With the cloud stage it follows the cloud store,
    /// `cloud / (cloud_full_share · C(temperature_c))`; without it, it is
    /// `(RH - cloud_start_rh) / cloud_span_rh`. Clamped to `0..=1`, with a floor by rain mode
    /// while it rains: drizzle, shower and downpour fall from at least `cloud_floor_drizzle`
    /// / `_shower` / `_downpour`.
    pub cloud_start_rh: f64,
    pub cloud_span_rh: f64,
    pub cloud_floor_drizzle: f64,
    pub cloud_floor_shower: f64,
    pub cloud_floor_downpour: f64,
    /// **The cloud stage** (CORE-SEASON, Wrysk 2026-10-19: "wouldnt normally that extra
    /// humidity become clouds"). Vapour past saturation condenses into a lumped cloud store
    /// ([`World::cloud_m3`]) and cloud evaporates back into an unsaturated sky — saturation
    /// adjustment, as bulk cloud schemes do it (Soong & Ogura 1973), relaxed over
    /// `cloud_condense_min` / `cloud_evaporate_min` of nature. The morning burn-off is the
    /// warming air's deficit taking the cloud back. The cloud rains out by its thickness,
    /// Kessler's (1969) autoconversion: `(cloud − threshold) / cloud_rain_min`, the
    /// threshold `cloud_rain_threshold · C(temperature_c)` (his 0.5 g/kg of cloud water
    /// against ~20 g/kg the tropical air holds at saturation: 0.025) and his rate 10⁻³ s⁻¹
    /// (16.7 min of nature). That rain is continuous and holds no event slot; it reads as
    /// drizzle at `cloud_drizzle_r0` R₀ and up (out under half of that), a shower at
    /// `cloud_shower_r0`, a downpour at `cloud_downpour_r0`. The drizzle mode's own hazard
    /// is off under the stage (its row stays for the stage off); the convective modes keep
    /// theirs, read the whole sky's moisture and draw on the cloud first. Off: the weather
    /// exactly as before.
    pub cloud_stage: bool,
    pub cloud_condense_min: f64,
    pub cloud_evaporate_min: f64,
    pub cloud_rain_min: f64,
    pub cloud_rain_threshold: f64,
    pub cloud_full_share: f64,
    pub cloud_drizzle_r0: f64,
    pub cloud_shower_r0: f64,
    pub cloud_downpour_r0: f64,
    pub drizzle: RainParams,
    pub shower: RainParams,
    pub downpour: RainParams,
}

macro_rules! climate_keys {
    ($($k:ident),* $(,)?) => {
        /// The `[world.climate]` table as written: a preset name and any key of
        /// [`Climate`], each replacing the preset's. A snapshot writes every key.
        #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        pub struct ClimateSpec {
            pub preset: Option<String>,
            pub weather_speed: Option<WeatherSpeed>,
            pub dry_season: Option<bool>,
            pub dry_season_hold_valve: Option<bool>,
            pub cloud_stage: Option<bool>,
            pub spells: Option<bool>,
            $(pub $k: Option<f64>,)*
            pub drizzle: Option<RainSpec>,
            pub shower: Option<RainSpec>,
            pub downpour: Option<RainSpec>,
        }
        impl ClimateSpec {
            fn apply(&self, to: &mut Climate) {
                if let Some(v) = self.weather_speed { to.weather_speed = v; }
                if let Some(v) = self.dry_season { to.dry_season = v; }
                if let Some(v) = self.dry_season_hold_valve { to.dry_season_hold_valve = v; }
                if let Some(v) = self.cloud_stage { to.cloud_stage = v; }
                if let Some(v) = self.spells { to.spells = v; }
                $(if let Some(v) = self.$k { to.$k = v; })*
                if let Some(s) = &self.drizzle { s.apply(&mut to.drizzle); }
                if let Some(s) = &self.shower { s.apply(&mut to.shower); }
                if let Some(s) = &self.downpour { s.apply(&mut to.downpour); }
            }
        }
        impl From<Climate> for ClimateSpec {
            fn from(c: Climate) -> ClimateSpec {
                ClimateSpec {
                    preset: Some(c.preset.name().to_string()),
                    weather_speed: Some(c.weather_speed),
                    dry_season: Some(c.dry_season),
                    dry_season_hold_valve: Some(c.dry_season_hold_valve),
                    cloud_stage: Some(c.cloud_stage),
                    spells: Some(c.spells),
                    $($k: Some(c.$k),)*
                    drizzle: Some(RainSpec::capture(&c.drizzle)),
                    shower: Some(RainSpec::capture(&c.shower)),
                    downpour: Some(RainSpec::capture(&c.downpour)),
                }
            }
        }
    };
}
climate_keys!(
    temperature_c,
    diurnal_c,
    drift_sd_c,
    drift_days,
    fronts_per_day,
    front_min_c,
    front_max_c,
    front_onset_min,
    front_recovery_days,
    front_window_min,
    rain_cool_min,
    capacity_share,
    afternoon_width,
    cooling_cap_c_per_h,
    dry_gap_min_s,
    dry_gap_max_s,
    rain_draw_s,
    wet_trend_sd,
    wet_trend_days,
    spell_fair_min_h,
    spell_fair_max_h,
    spell_floor_m,
    spell_rainy_share,
    spell_rainy_min_h,
    spell_rainy_max_h,
    spell_rainy_r0_min,
    spell_rainy_r0_max,
    spell_storm_min_h,
    spell_storm_max_h,
    spell_storm_edge_h,
    spell_storm_tail_r0,
    spell_overcast,
    spell_full_m,
    bio_year_days,
    dry_season_every_days,
    dry_season_len_days,
    dry_season_phase_days,
    dry_season_len_step_days,
    dry_season_len_max_days,
    dry_season_wet_step_days,
    dry_season_wet_min_days,
    dry_season_jitter_days,
    dry_season_rain,
    dry_season_lead_days,
    dry_season_lag_days,
    dry_season_warm_c,
    dry_season_warm_min,
    dry_soil_evaporation_m_per_s,
    dry_soil_evaporation_depth_m,
    dry_season_rh,
    dry_air_draw_s,
    wet_break_s,
    fog_form_rh,
    fog_clear_rh,
    fog_span_rh,
    fog_dawn_before,
    fog_dawn_after,
    fog_burn_after,
    fog_cooling_c_per_h,
    fog_form_min,
    fog_clear_min,
    strike_mean_s,
    strike_min_s,
    strike_max_s,
    storm_stream_gain,
    opening_min_s,
    cc_per_c,
    rh_max,
    evaporation_rh_span,
    stream_floor_rh,
    swell_rise_s,
    swell_fall_s,
    auto_speed_exponent,
    founding_rh,
    cloud_start_rh,
    cloud_span_rh,
    cloud_floor_drizzle,
    cloud_floor_shower,
    cloud_floor_downpour,
    cloud_condense_min,
    cloud_evaporate_min,
    cloud_rain_min,
    cloud_rain_threshold,
    cloud_full_share,
    cloud_drizzle_r0,
    cloud_shower_r0,
    cloud_downpour_r0,
);

impl TryFrom<ClimateSpec> for Climate {
    type Error = String;
    fn try_from(spec: ClimateSpec) -> Result<Climate, String> {
        let preset = match spec.preset.as_deref() {
            None => ClimatePreset::default(),
            Some(name) => ClimatePreset::find(name).ok_or_else(|| {
                let known: Vec<&str> = ClimatePreset::ALL.iter().map(|p| p.name()).collect();
                format!("no climate preset is called {name:?}; the shipped ones are {known:?}")
            })?,
        };
        let mut climate = preset.climate();
        spec.apply(&mut climate);
        Ok(climate)
    }
}

impl Default for Climate {
    fn default() -> Climate {
        Climate::tropical_jungle()
    }
}

impl Climate {
    /// Lowland tropical rainforest (`design/handoffs/voxel-weather-2026-09-24.md`, "The
    /// model"): the brief's starting values, calibrated in WX1.
    ///
    /// **Calibration (WX1b).** Showers and downpours read the moisture `M`
    /// ([`reads_moisture`]); round 3's workarounds for the RH gate are undone and the
    /// values are fitted from the brief's shape in `M` on a 0-D mirror of this model (one
    /// store at the terrarium's capacity, evaporation and transpiration fitted to the
    /// round-3 census; 24 seeds x 4 h young and lush, 4 x 24 h lush). Convection is the
    /// afternoon gain: shower 4 (brief 1), downpour 20 (brief 3), with wider logistics
    /// (0.08) so a moist afternoon fires below rh50. Downpour 2 R0 (the brief's floor),
    /// shower λ 1.5, downpour λ 1.0 and rh50 1.13, drizzle rh50 0.98 (it stays nocturnal).
    /// Mirror: 0.40 / 0.51 of the volume in 12–18 (terrarium seeds 1 / 2), downpours
    /// 5.3 / 4.1 min, showers 4.3 / 3.1 min, downpours 56 / 43 % of the volume.
    pub fn tropical_jungle() -> Climate {
        Climate {
            preset: ClimatePreset::TropicalJungle,
            weather_speed: WeatherSpeed::Auto,
            temperature_c: 26.0,
            diurnal_c: 3.0,
            drift_sd_c: 1.0,
            drift_days: 3.0,
            fronts_per_day: 0.1,
            front_min_c: 2.0,
            front_max_c: 4.0,
            front_onset_min: 30.0,
            front_recovery_days: 0.3,
            front_window_min: 30.0,
            rain_cool_min: 20.0,
            capacity_share: 0.03,
            afternoon_width: 0.08,
            cooling_cap_c_per_h: 3.0,
            dry_gap_min_s: 60.0,
            dry_gap_max_s: 180.0,
            // WEATHER-TIMING: a draw every 10 s is every 20 minutes of a 12-minute day's clock,
            // so a storm can start at any time of day, not only on the even hours.
            rain_draw_s: 10.0,
            // A day can run about 1.6x wetter or drier than the trend's mean (one sd), and a
            // trend holds for a day or two: new values every 1.5 days, eased between.
            wet_trend_sd: 0.5,
            wet_trend_days: 1.5,
            // RAIN-SPELLS (Wrysk 2026-12-10, card 20261208-kqqkt): rain in spells on the game
            // clock. A fair stretch of 6-36 game hours in the wet season (three to twelve real
            // minutes at 1x), longer by 1 / 0.3 in a dry season's heart.
            spells: true,
            spell_fair_min_h: 6.0,
            spell_fair_max_h: 36.0,
            // A spell's rain leaves at least M 0.5 aloft (the downpour's old stop), and a spell
            // waits until the sky holds its rain above that: fair days load the sky a rainy day
            // rains out.
            spell_floor_m: 0.5,
            // About half the wet season's spells are rainy days (0.15 in a dry season's heart,
            // times dry_season_rain 0.3): the rest storm fronts.
            spell_rainy_share: 0.5,
            // Wrysk: "days where half or the entire day is rain"; the brief's 6-24 game hours.
            spell_rainy_min_h: 6.0,
            spell_rainy_max_h: 24.0,
            // A rainy day falls at 0.15-0.8 R0 (0.15-0.85 mm a game hour): what the sky's
            // water lasts it, never so light it stops reading as rain.
            spell_rainy_r0_min: 0.15,
            spell_rainy_r0_max: 0.8,
            // Wrysk: "a storm front come in for an hour and thats it": 0.5-1.5 game hours of
            // the downpour's rate, an hour of clouds rolling in before and of clearing after.
            spell_storm_min_h: 0.5,
            spell_storm_max_h: 1.5,
            spell_storm_edge_h: 1.0,
            spell_storm_tail_r0: 0.4,
            // A rainy day looks overcast all day, whatever the cloud store reads.
            spell_overcast: 0.95,
            // A bare world's sky sits at M 0.5-0.7 between spells, World 6 kept's at 0.8 and
            // climbing (RAIN-SPELLS runs): over 0.7, spells come sooner in proportion.
            spell_full_m: 0.7,
            // ECO-C2 (Wrysk 2026-12-02): 8 h biological year (40 × 12-min world days, K_year = 1095x),
            // cleanly decoupled from the progressive Core wet/dry maintenance cycle.
            bio_year_days: 40.0,
            // ECO-C2 progressive Core cycle: first dry season 7.0 days in (84 min at 1x / 28 min at 3x),
            // starting at 2.5 d dry / 7.0 d wet and escalating (+0.5 d dry up to 6.0 d, -0.5 d wet down
            // to 3.0 d). Off in the base preset; the desktop display presets turn it on.
            dry_season: false,
            dry_season_every_days: 9.5,
            dry_season_len_days: 2.5,
            dry_season_phase_days: 7.0,
            dry_season_len_step_days: 0.5,
            dry_season_len_max_days: 6.0,
            dry_season_wet_step_days: 0.5,
            dry_season_wet_min_days: 3.0,
            // WEATHER-TIMING: a dry season starts up to a day early or late (the first one on
            // day 6 to 8, inside Wrysk's 5-10).
            dry_season_jitter_days: 1.0,
            // WEATHER-TIMING: storms come less often over the two days before a dry season,
            // down to 0.3 of the wet season's chance inside it, and come back over a day
            // after. The Core and the warmth still do the drying (CORE-SEASON).
            dry_season_rain: 0.3,
            dry_season_lead_days: 2.0,
            dry_season_lag_days: 1.0,
            // A tropical dry season's afternoons run 2-4 degC over the wet season's; 4 lifts
            // what the air holds by e^0.28 = 1.32, so a saturated wet-season sky reads RH 0.76
            // and its cloud burns off. 6 min ramp = 20% of a 30-min Cycle-1 dry season.
            dry_season_warm_c: 4.0,
            dry_season_warm_min: 6.0,
            dry_season_hold_valve: false,
            // ECO-REBALANCE DRY-SOIL working default: 50 mm a 12-minute world day at reference
            // air, so a 0.5 m turf box dries from field capacity to the cure line in about two
            // days of the first dry spell (the rebalance's dry-land diagnosis, 2026-12-11).
            dry_soil_evaporation_m_per_s: 0.05 / 720.0,
            dry_soil_evaporation_depth_m: 0.5,
            // ECO-REBALANCE DRY-AIR (Wrysk 2026-12-11): a desert's air, about 20 % (Arizona).
            dry_season_rh: 0.2,
            // A third of a game hour on the 12-minute day (30 s): the dry season's inflow (the
            // probe's soil and open-water evaporation, ~0.1 m³/s at RH 0.85 and some 5x that at
            // 0.2 by the air's demand) holds the vapour only inflow x tau (~5 m³, 0.02 RH) over the
            // target in a sky that holds ~235 m³, and a wet sky's excess is gone in a minute.
            dry_air_draw_s: 10.0,
            // ECO-REBALANCE WET-BREAK (Wrysk 2026-12-14), a placeholder: about two game hours on
            // the 12-minute day, so the dry season's held-back vapour fills the sky within the
            // first game hours of the wet season and the break opens with rain or a storm.
            wet_break_s: 60.0,
            fog_form_rh: 0.9,
            fog_clear_rh: 0.85,
            fog_span_rh: 0.15,
            fog_dawn_before: 0.1,
            fog_dawn_after: 0.06,
            fog_burn_after: 0.1,
            fog_cooling_c_per_h: 0.5,
            fog_form_min: 10.0,
            fog_clear_min: 15.0,
            strike_mean_s: 30.0,
            strike_min_s: 10.0,
            strike_max_s: 60.0,
            // Wrysk's pick from the gain 0 | 2 | 4 video (2026-09-25): 5x the flow at a
            // downpour's peak.
            storm_stream_gain: 4.0,
            opening_min_s: 60.0,
            cc_per_c: 0.07,
            rh_max: 1.5,
            evaporation_rh_span: 0.4,
            stream_floor_rh: 0.5,
            swell_rise_s: 45.0,
            swell_fall_s: 50.0,
            auto_speed_exponent: 0.65,
            founding_rh: 0.6,
            cloud_start_rh: 0.4,
            cloud_span_rh: 0.6,
            cloud_floor_drizzle: 0.6,
            cloud_floor_shower: 0.75,
            cloud_floor_downpour: 0.9,
            cloud_stage: true,
            // Saturation adjustment is fast (seconds to minutes); a minute of nature keeps
            // the vapour within a percent of saturation at the wide world's inflow.
            cloud_condense_min: 1.0,
            cloud_evaporate_min: 2.0,
            // Kessler (1969): k = 1e-3 /s, q_c0 = 0.5 g/kg.
            cloud_rain_min: 1000.0 / 60.0,
            cloud_rain_threshold: 0.025,
            // The steady wet-season cloud at the wide world's ~40 m3/h inflow is ~0.1-0.13 of
            // what the air holds: most of an overcast.
            cloud_full_share: 0.15,
            cloud_drizzle_r0: 0.01,
            cloud_shower_r0: 0.5,
            cloud_downpour_r0: 1.5,
            drizzle: RainParams {
                lambda_max_per_h: 1.5,
                rh50: 0.98,
                width: 0.03,
                g_aft: -0.8,
                g_cool: 1.0,
                g_front: 0.5,
                rate_r0: 0.1,
                stop_rh: 0.8,
                longest_min: 90.0,
                cool_c: 0.5,
            },
            shower: RainParams {
                lambda_max_per_h: 1.5,
                rh50: 1.0,
                width: 0.08,
                g_aft: 4.0,
                g_cool: 0.25,
                g_front: 1.0,
                rate_r0: 1.0,
                stop_rh: 0.7,
                longest_min: 30.0,
                cool_c: 1.5,
            },
            downpour: RainParams {
                lambda_max_per_h: 1.0,
                rh50: 1.13,
                width: 0.08,
                g_aft: 20.0,
                g_cool: 0.5,
                g_front: 3.0,
                rate_r0: 2.0,
                stop_rh: 0.5,
                longest_min: 50.0,
                cool_c: 3.0,
            },
        }
    }

    /// The climate as the model runs it on `day`: nature's time scales divided by the
    /// weather speed — the events' longest durations, the fog, rain-cooling and cloud
    /// time constants, a front's ramp, recovery and fresh window, the drift's time scale —
    /// and the hazards' `λmax` multiplied by it. The diurnal curve, the afternoon bump
    /// and the dawn window stay tied to the cycle; the dry gap, the lightning interval,
    /// the rain rates and the fronts per day are not scaled.
    pub fn at_speed(&self, day: &DayClock) -> Climate {
        let k = self.weather_speed.factor(day, self.auto_speed_exponent).max(1e-9);
        let mut c = *self;
        c.drift_days /= k;
        c.front_onset_min /= k;
        c.front_recovery_days /= k;
        c.front_window_min /= k;
        c.rain_cool_min /= k;
        c.fog_form_min /= k;
        c.fog_clear_min /= k;
        c.cloud_condense_min /= k;
        c.cloud_evaporate_min /= k;
        c.cloud_rain_min /= k;
        for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
            m.longest_min /= k;
            m.lambda_max_per_h *= k;
        }
        c
    }

    /// `(dry_days, wet_days)` for zero-based Core dry-season cycle `cycle`: dry starts at
    /// `dry_season_len_days` and grows by `dry_season_len_step_days` up to
    /// `dry_season_len_max_days`; wet starts from `wet_0 = (dry_season_every_days -
    /// dry_season_len_days).max(0)` and shrinks by `dry_season_wet_step_days` per cycle
    /// (starting on the wet spell after cycle 0) down to `dry_season_wet_min_days`.
    pub fn dry_season_cycle_lengths(&self, cycle: u64) -> (f64, f64) {
        let d0 = self.dry_season_len_days.max(0.0);
        let w0 = (self.dry_season_every_days - d0).max(0.0);
        let ds = self.dry_season_len_step_days.max(0.0);
        let d_cap = self.dry_season_len_max_days.max(d0);
        let ws = self.dry_season_wet_step_days.max(0.0);
        let w_floor = self.dry_season_wet_min_days.clamp(0.0, w0);
        let dry = if ds > 0.0 {
            (d0 + cycle as f64 * ds).min(d_cap)
        } else {
            d0
        };
        let wet = if ws > 0.0 {
            (w0 - (cycle + 1) as f64 * ws).max(w_floor)
        } else {
            w0
        };
        (dry, wet)
    }

    /// Cumulative world days spanned by cycles `0..n` (each cycle = dry spell + following
    /// wet spell), in O(1) closed form.
    fn dry_season_cum_days(&self, n: u64) -> f64 {
        if n == 0 {
            return 0.0;
        }
        let d0 = self.dry_season_len_days.max(0.0);
        let w0 = (self.dry_season_every_days - d0).max(0.0);
        let ds = self.dry_season_len_step_days.max(0.0);
        let d_cap = self.dry_season_len_max_days.max(d0);
        let ws = self.dry_season_wet_step_days.max(0.0);
        let w_floor = self.dry_season_wet_min_days.clamp(0.0, w0);
        sum_ramp_up(n, d0, ds, d_cap) + sum_ramp_down_shifted(n, w0, ws, w_floor)
    }

    /// Whether the Core's dry seasons are on and have a length on `day`'s clock.
    fn dry_season_on(&self, day: &DayClock) -> bool {
        self.dry_season
            && self.dry_season_every_days > 0.0
            && self.dry_season_len_days > 0.0
            && day.day_s() > 0.0
    }

    /// The scheduled (unshifted) cycle `since` world days after `dry_season_phase_days`:
    /// the `k` with `cum(k) <= since < cum(k + 1)`. `since >= 0`.
    fn dry_season_scheduled_cycle(&self, since: f64) -> u64 {
        let ds = self.dry_season_len_step_days.max(0.0);
        let ws = self.dry_season_wet_step_days.max(0.0);
        if !(ds > 0.0) && !(ws > 0.0) {
            let every = self.dry_season_cum_days(1);
            return if every > 0.0 { (since / every).floor().max(0.0) as u64 } else { 0 };
        }
        // Progressive schedule: `dry_season_cum_days(n)` is strictly increasing with step >= d0.
        let d0 = self.dry_season_len_days;
        let mut lo = 0u64;
        let mut hi = (since / d0).ceil().clamp(0.0, (u64::MAX / 2) as f64) as u64 + 1;
        while self.dry_season_cum_days(hi) <= since {
            lo = hi;
            hi = hi.saturating_mul(2);
            if hi == u64::MAX {
                break;
            }
        }
        while lo + 1 < hi {
            let mid = lo + (hi - lo) / 2;
            if self.dry_season_cum_days(mid) <= since {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// The jitter's amplitude as applied, world days: [`Climate::dry_season_jitter_days`]
    /// held under 0.45 of the shortest wet spell (so a dry season never reaches the next) and
    /// under `dry_season_phase_days` (so the first never starts before founding).
    pub fn dry_season_jitter_amplitude(&self) -> f64 {
        let d0 = self.dry_season_len_days.max(0.0);
        let w0 = (self.dry_season_every_days - d0).max(0.0);
        let shortest_wet = if self.dry_season_wet_step_days > 0.0 {
            self.dry_season_wet_min_days.clamp(0.0, w0)
        } else {
            w0
        };
        let j = self.dry_season_jitter_days.max(0.0).min(0.45 * shortest_wet);
        j.min(self.dry_season_phase_days.max(0.0))
    }

    /// World days, from `dry_season_phase_days`, at which dry season `cycle` starts for the
    /// world seeded `seed`: its scheduled start shifted by the seeded jitter.
    pub fn dry_season_start(&self, seed: u64, cycle: u64) -> f64 {
        let j = self.dry_season_jitter_amplitude();
        let shift = if j > 0.0 { j * (2.0 * draw(seed, cycle, TAG_SEASON_JITTER) - 1.0) } else { 0.0 };
        self.dry_season_cum_days(cycle) + shift
    }

    /// The cycle running `since` world days after `dry_season_phase_days` on the shifted
    /// schedule, or `None` before the first dry season. The shift is under half of every
    /// cycle's span, so the cycle is the scheduled one or a neighbour.
    fn dry_season_cycle_at(&self, seed: u64, since: f64) -> Option<u64> {
        let mut k: i64 = if since >= 0.0 { self.dry_season_scheduled_cycle(since) as i64 } else { -1 };
        if k >= 0 && since < self.dry_season_start(seed, k as u64) {
            k -= 1;
        } else if since >= self.dry_season_start(seed, (k + 1) as u64) {
            k += 1;
        }
        u64::try_from(k).ok()
    }

    /// World days since `dry_season_phase_days` at `tick`.
    fn dry_season_since(&self, day: &DayClock, tick: u64) -> f64 {
        tick as f64 * DT / day.day_s() - self.dry_season_phase_days
    }

    /// The active Core dry-season cycle at `tick` on `day`'s clock for the world seeded
    /// `seed`, or `None` before the first dry season or when disabled / zero-length. The
    /// schedule is the progressive one ([`Climate::dry_season_cycle_lengths`]) with each dry
    /// season's start shifted by the seeded jitter ([`Climate::dry_season_jitter_days`]); a
    /// dry season keeps its length, and `wet_days` is the wet spell as shifted (from this dry
    /// season's end to the next one's start).
    pub fn dry_season_cycle(&self, day: &DayClock, seed: u64, tick: u64) -> Option<DrySeasonCycle> {
        if !self.dry_season_on(day) {
            return None;
        }
        let since = self.dry_season_since(day, tick);
        let cycle = self.dry_season_cycle_at(seed, since)?;
        let start = self.dry_season_start(seed, cycle);
        let next = self.dry_season_start(seed, cycle + 1);
        let (dry_days, _) = self.dry_season_cycle_lengths(cycle);
        let offset_days = (since - start).max(0.0);
        Some(DrySeasonCycle {
            cycle,
            in_dry: offset_days < dry_days,
            dry_days,
            wet_days: (next - start - dry_days).max(0.0),
            offset_days,
        })
    }

    /// Dry-season clock state at `tick` on `day`'s clock for the world seeded `seed`,
    /// distinguishing disabled dry seasons (`Off`) from the initial wet window before the
    /// first dry season (`BeforeFirst`).
    pub fn dry_season_clock(&self, day: &DayClock, seed: u64, tick: u64) -> DrySeasonClock {
        if !self.dry_season_on(day) {
            return DrySeasonClock::Off;
        }
        match self.dry_season_cycle(day, seed, tick) {
            Some(c) => DrySeasonClock::Cycle(c),
            None => DrySeasonClock::BeforeFirst,
        }
    }

    /// World days from founding to the first dry season's start for the world seeded `seed`
    /// (`dry_season_phase_days` shifted by the jitter); `None` with dry seasons off.
    pub fn first_dry_season_day(&self, day: &DayClock, seed: u64) -> Option<f64> {
        self.dry_season_on(day)
            .then(|| self.dry_season_phase_days + self.dry_season_start(seed, 0))
    }

    /// Whether the Core's dry season holds at `tick` on `day`'s clock for the world seeded
    /// `seed`. World days count [`DayClock::day_s`] from tick 0.
    pub fn in_dry_season(&self, day: &DayClock, seed: u64, tick: u64) -> bool {
        self.dry_season_cycle(day, seed, tick).is_some_and(|c| c.in_dry)
    }

    /// **The dry season's air target** (DRY-AIR, [`Climate::dry_season_rh`]): the share of what
    /// the air holds at the season's mean temperature that the Core's draw leaves the sky's vapour
    /// at the dry season's `level` ([`Climate::dry_season_level`]): 1 (no draw) at level 0,
    /// `dry_season_rh` at level 1. 1 when `dry_season_rh` is 1 or more (off).
    pub fn dry_air_target(&self, level: f64) -> f64 {
        if !(self.dry_season_rh < 1.0) {
            return 1.0;
        }
        1.0 - level.clamp(0.0, 1.0) * (1.0 - self.dry_season_rh.max(0.0))
    }

    /// **How far into the dry season the weather is**, 0 (the wet season's heart) to 1 (inside
    /// a dry season): eased up with a smoothstep over the `dry_season_lead_days` before each
    /// dry season starts and back down over the `dry_season_lag_days` after it ends, on the
    /// shifted schedule. A lead or lag of 0 is a step there. 0 with dry seasons off.
    pub fn dry_season_level(&self, day: &DayClock, seed: u64, tick: u64) -> f64 {
        if !self.dry_season_on(day) {
            return 0.0;
        }
        let since = self.dry_season_since(day, tick);
        let (to_next, since_end) = match self.dry_season_cycle_at(seed, since) {
            None => (self.dry_season_start(seed, 0) - since, f64::INFINITY),
            Some(k) => {
                let start = self.dry_season_start(seed, k);
                let (dry, _) = self.dry_season_cycle_lengths(k);
                if since - start < dry {
                    return 1.0;
                }
                (self.dry_season_start(seed, k + 1) - since, since - start - dry)
            }
        };
        let ease = |left: f64, over: f64| if over > 0.0 { smoothstep(1.0 - left / over) } else { 0.0 };
        ease(to_next, self.dry_season_lead_days).max(ease(since_end, self.dry_season_lag_days))
    }

    /// **The Cubarium biological year** (ECO-C2, Wrysk 2026-12-02: 8 h = 40 twelve-minute
    /// world days, decoupled from the Core's progressive dry-season schedule): one year is
    /// `bio_year_days` world days ([`DayClock::day_s`]), starting at year `0`, phase `0` at
    /// tick 0. Runs independently of [`Climate::dry_season`] and the Core cycle knobs.
    /// `None` only when `bio_year_days <= 0` or `day_s <= 0`.
    pub fn year(&self, day: &DayClock, tick: u64) -> Option<Year> {
        let day_s = day.day_s();
        if !(self.bio_year_days > 0.0) || !(day_s > 0.0) {
            return None;
        }
        let days = tick as f64 * DT / day_s;
        let y = days / self.bio_year_days;
        let number = y.floor();
        Some(Year {
            number: number as i64,
            phase: (y - number).clamp(0.0, 1.0 - f64::EPSILON),
        })
    }

    /// A biological year's length, seconds (`bio_year_days` world days); 0 with no year.
    pub fn year_s(&self, day: &DayClock) -> f64 {
        (self.bio_year_days * day.day_s()).max(0.0)
    }

    /// The season's share of the natural rain hazards' multiplier at `tick`: 1 in the wet
    /// season's heart, `dry_season_rain` inside a dry season, eased between by
    /// [`Climate::dry_season_level`]; 1 always with dry seasons off.
    pub fn season_rain_scale(&self, day: &DayClock, seed: u64, tick: u64) -> f64 {
        let level = self.dry_season_level(day, seed, tick);
        1.0 + (self.dry_season_rain.max(0.0) - 1.0) * level
    }

    /// The day-scale wetness trend at `tick` ([`Climate::wet_trend_sd`]): a log-normal
    /// multiplier of mean 1, eased between seeded draws `wet_trend_days` world days apart; 1
    /// with the trend off or no day clock.
    pub fn wet_trend(&self, day: &DayClock, seed: u64, tick: u64) -> f64 {
        let sd = self.wet_trend_sd;
        let span_s = self.wet_trend_days * day.day_s();
        if !(sd > 0.0) || !(span_s > 0.0) {
            return 1.0;
        }
        let x = tick as f64 * DT / span_s;
        let k = x.floor();
        let s = smoothstep(x - k);
        let k = k as u64;
        let z0 = normal_tagged(seed, k, TAG_TREND_A, TAG_TREND_B);
        let z1 = normal_tagged(seed, k + 1, TAG_TREND_A, TAG_TREND_B);
        let z = (1.0 - s) * z0 + s * z1;
        let var = (1.0 - s) * (1.0 - s) + s * s;
        (sd * z - 0.5 * sd * sd * var).exp()
    }

    /// The natural rain hazards' multiplier at `tick`: the season's
    /// ([`Climate::season_rain_scale`]) times the day-scale trend ([`Climate::wet_trend`]).
    pub fn rain_scale(&self, day: &DayClock, seed: u64, tick: u64) -> f64 {
        self.season_rain_scale(day, seed, tick) * self.wet_trend(day, seed, tick)
    }

    /// What the air holds at `t_c`, cubic metres, in a world of `total_m3`:
    /// `capacity_share · total · e^{0.07 (T − temperature_c)}`.
    pub fn capacity_m3(&self, total_m3: f64, t_c: f64) -> f64 {
        self.capacity_share * total_m3 * (self.cc_per_c * (t_c - self.temperature_c)).exp()
    }

    /// A mode's row. `Clear` has none.
    pub fn mode(&self, mode: RainMode) -> Option<&RainParams> {
        match mode {
            RainMode::Clear => None,
            RainMode::Drizzle => Some(&self.drizzle),
            RainMode::Shower => Some(&self.shower),
            RainMode::Downpour => Some(&self.downpour),
        }
    }
}

/// Sum of `min(start + k * step, cap)` for `k = 0..n` in O(1).
fn sum_ramp_up(n: u64, start: f64, step: f64, cap: f64) -> f64 {
    if n == 0 {
        return 0.0;
    }
    if !(step > 0.0) || cap <= start {
        return n as f64 * start;
    }
    let m_f = ((cap - start) / step).ceil();
    let m = if m_f >= u64::MAX as f64 { u64::MAX } else { m_f.max(0.0) as u64 };
    let r = n.min(m);
    let rf = r as f64;
    let ramp = rf * start + step * (rf * (rf - 1.0) * 0.5);
    let tail = (n - r) as f64 * cap;
    ramp + tail
}

/// Sum of `max(w0 - (k + 1) * step, floor)` for `k = 0..n` in O(1).
fn sum_ramp_down_shifted(n: u64, w0: f64, step: f64, floor: f64) -> f64 {
    if n == 0 {
        return 0.0;
    }
    if !(step > 0.0) || w0 <= floor {
        return n as f64 * w0;
    }
    let first = w0 - step;
    if first <= floor {
        return n as f64 * floor;
    }
    let m_f = ((first - floor) / step).ceil();
    let m = if m_f >= u64::MAX as f64 { u64::MAX } else { m_f.max(0.0) as u64 };
    let r = n.min(m);
    let rf = r as f64;
    let ramp = rf * first - step * (rf * (rf - 1.0) * 0.5);
    let tail = (n - r) as f64 * floor;
    ramp + tail
}

/// The multiplier on the configured evaporation rate: `max(0, 1 − RH) / 0.4` times what
/// the warmer or cooler air can take, `C(T) / C(temperature_c)`.
pub fn evaporation_scale(c: &Climate, rh: f64, t_c: f64) -> f64 {
    (1.0 - rh).max(0.0) / c.evaporation_rh_span * (c.cc_per_c * (t_c - c.temperature_c)).exp()
}

/// Whether a mode's start and stop read the moisture `M` rather than RH (WX1b).
///
/// With one lumped store, RH is lowest in the afternoon, when the capacity peaks with the
/// temperature, so an RH gate fought the afternoon bump: round 3 put 0–35 % of the rain
/// in 12–18 and started storms at RH 0.65–0.77. Convection is fed by how much water the
/// air carries, not by how near it is to saturation, so showers and downpours read
/// `M = atmosphere / C(temperature_c)`. Drizzle, fog, the soft evaporation limit and the
/// hard limit keep RH: those are saturation effects.
pub fn reads_moisture(mode: RainMode) -> bool {
    matches!(mode, RainMode::Shower | RainMode::Downpour)
}

/// A mode's hazard, events per simulated hour, at its humidity reading `rh` (RH, or `M`
/// for a convective mode). Zero at or under the mode's stop value: an event that would
/// end the tick it starts is not drawn.
pub fn hazard(p: &RainParams, rh: f64, a: f64, k: f64, f: f64) -> f64 {
    if rh <= p.stop_rh || !(p.lambda_max_per_h > 0.0) {
        return 0.0;
    }
    let s = 1.0 / (1.0 + (-(rh - p.rh50) / p.width).exp());
    let boost = (1.0 + p.g_aft * a + p.g_cool * k + p.g_front * f).max(0.0);
    let l = p.lambda_max_per_h * s * boost;
    if l.is_nan() { 0.0 } else { l }
}

// ------------------------------------------------------------------ the state

/// Mode indices for the per-mode counters: drizzle, shower, downpour.
fn mode_index(mode: RainMode) -> Option<usize> {
    match mode {
        RainMode::Clear => None,
        RainMode::Drizzle => Some(0),
        RainMode::Shower => Some(1),
        RainMode::Downpour => Some(2),
    }
}

const MODES: [RainMode; 3] = [RainMode::Drizzle, RainMode::Shower, RainMode::Downpour];

/// A cold front: arrived at `start_tick`, cooling by `depth_c` at its deepest.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Front {
    pub start_tick: u64,
    pub depth_c: f64,
}

/// What the weather is doing on the spell machine's clock (RAIN-SPELLS, [`Climate::spells`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpellKind {
    /// Between spells: fair weather. A brief convective shower may still fall.
    #[default]
    Fair,
    /// Steady rain for half to all of a game day, under an overcast.
    RainyDay,
    /// Clouds roll in, about an hour of hard rain with lightning, then it clears.
    StormFront,
}

/// **The spell machine's state** (RAIN-SPELLS, [`Climate::spells`]): the fair stretch or the
/// spell running, and the draws made so far. A spell is the running event
/// ([`Cause::Spell`]); this says how long it lasts and how it rains. Part of the snapshot; a
/// save made before it loads at the default, and the machine draws a fair stretch from the
/// tick it first steps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spell {
    pub kind: SpellKind,
    /// When this spell or fair stretch began.
    pub start_tick: u64,
    /// A spell: the first tick after it. A fair stretch: the earliest tick the next spell may
    /// start (it waits there for the sky to hold the next spell's rain).
    pub end_tick: u64,
    /// A storm front's hard rain falls from `hard_from` until `hard_to`: its build-up before,
    /// its clearing after. A rainy day's are its start and end.
    pub hard_from: u64,
    pub hard_to: u64,
    /// Fair stretches and spells drawn so far: the key of the next draw. Zero before the
    /// machine has run.
    pub drawn: u64,
    /// What the spell is raining now, multiples of [`crate::Config::rain_m_per_s`].
    pub rate_r0: f64,
    /// What had come into the sky by the last tick ([`crate::Ledger::atmosphere_in`]), cubic
    /// metres: the next tick's difference is the sky's inflow, which a rainy day rains on top
    /// of its share of the store. `None` before the machine has seen a tick.
    pub sky_in_m3: Option<f64>,
    /// A fair stretch: the rate it runs out at ([`fair_rate`]: the natural rain's multiplier and
    /// the sky's fullness) its `end_tick` was last timed at. The stretch is owed in wet-season hours, so as the multiplier
    /// changes its end is re-timed ([`fair_follow`]): a stretch drawn in a dry season ends soon
    /// after the rain returns. Zero: not re-timed.
    pub fair_scale: f64,
}

impl Spell {
    /// The cloud cover the spell's sky has at least at `tick` (visual only,
    /// [`Climate::spell_overcast`]): all of it through a rainy day and a storm's hard rain,
    /// ramped up over the storm's build-up and down over its clearing; none when fair.
    pub fn overcast(&self, c: &Climate, tick: u64) -> f64 {
        let share = |from: u64, to: u64| {
            if to > from { (tick.saturating_sub(from) as f64 / (to - from) as f64).clamp(0.0, 1.0) } else { 1.0 }
        };
        let o = c.spell_overcast.clamp(0.0, 1.0);
        match self.kind {
            SpellKind::Fair => 0.0,
            SpellKind::RainyDay => o,
            SpellKind::StormFront if tick < self.hard_from => o * share(self.start_tick, self.hard_from),
            SpellKind::StormFront if tick < self.hard_to => o,
            SpellKind::StormFront => o * (1.0 - share(self.hard_to, self.end_tick)),
        }
    }
}

/// Ticks in a game hour: a 24th of the day clock's day, at least one.
fn game_hour_ticks(day: &DayClock) -> f64 {
    (day.day_s() / 24.0 * f64::from(TICK_HZ)).max(1.0)
}

/// Why an event started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cause {
    /// The minute's draw.
    Natural,
    /// RH reached `Climate::rh_max`.
    Forced,
    /// The host's opening rain ([`World::open_with_rain`]).
    Opening,
    /// A development command ([`World::force_rain`]).
    Commanded,
    /// The spell machine ([`Climate::spells`]): a rainy day or a storm front ([`Weather::spell`]).
    Spell,
}

/// One rain event, running or finished: the `--weather-log` row.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventRecord {
    pub mode: RainMode,
    pub cause: Cause,
    pub start_tick: u64,
    /// The first tick without its rain. Equal to `start_tick` while it runs.
    pub end_tick: u64,
    /// RH, the moisture `M`, °C and the day's phase at the start.
    pub rh: f64,
    pub moisture: f64,
    pub temperature_c: f64,
    pub day_phase: f64,
    /// Seconds since the previous event ended; `None` for the world's first.
    pub since_previous_s: Option<f64>,
    /// What fell, cubic metres.
    pub volume_m3: f64,
}

/// What the weather has done since the world began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WeatherCounts {
    /// Events started, per mode, whatever the cause.
    pub drizzles: u64,
    pub showers: u64,
    pub downpours: u64,
    /// Downpours forced by RH reaching `Climate::rh_max` (also counted in `downpours`).
    pub forced: u64,
    /// Minute draws that would have started drizzle, shower, downpour inside a dry gap.
    pub gap_blocked: [u64; 3],
    pub strikes: u64,
    /// What fell, per mode and per quarter of the day (00–06, 06–12, 12–18, 18–24).
    pub rain_by_mode_m3: [f64; 3],
    pub rain_by_quarter_m3: [f64; 4],
    /// Events finished: [`Weather::last_finished`] is the newest.
    pub events_finished: u64,
    /// The highest RH any tick ended at.
    pub max_rh: f64,
}

/// The world's weather state. Part of the snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Weather {
    pub(crate) sun: Sun,
    pub(crate) temp_c: f64,
    pub(crate) drift_c: f64,
    pub(crate) front: Option<Front>,
    pub(crate) rain_cool_c: f64,
    /// Last tick's smooth temperature terms (diurnal, front, rain cooling): what the
    /// cooling rate is measured on. The random drift is left out of it, so a minute's
    /// drift step never reads as a cold snap.
    pub(crate) smooth_c: f64,
    pub(crate) cooling_c_per_h: f64,
    pub(crate) mode: RainMode,
    pub(crate) event: Option<EventRecord>,
    /// Natural starts wait until this tick.
    pub(crate) gap_until: u64,
    pub(crate) last_end: Option<u64>,
    pub(crate) fog: f64,
    pub(crate) last_strike: Option<Strike>,
    pub(crate) next_strike: u64,
    pub(crate) last_finished: Option<EventRecord>,
    /// The stream swell `s`: the spring's stream runs at `reentry_m3_per_s · (1 + s)`.
    pub(crate) swell: f64,
    /// What the stream actually brought up last tick, cubic metres per second.
    pub(crate) stream_m3_s: f64,
    /// The season's warmth now, °C (CORE-SEASON): relaxes toward
    /// [`Climate::dry_season_warm_c`] times [`Climate::dry_season_level`]: eased in before a
    /// dry season, full inside it, eased back to zero after.
    pub(crate) season_c: f64,
    /// The cloud stage's own rain (CORE-SEASON): the mode it reads as (`Clear` while none
    /// falls) and what fell last tick, metres per second over the sky-open cells.
    pub(crate) cloud_mode: RainMode,
    pub(crate) cloud_rain_m_s: f64,
    pub counts: WeatherCounts,
    /// The spell machine (RAIN-SPELLS, [`Climate::spells`]). Saves before it load at the default.
    #[serde(default)]
    pub(crate) spell: Spell,
    /// A wall time injected in place of the machine's clock, for a `local` day clock.
    #[serde(skip)]
    pub(crate) wall_clock_s: Option<f64>,
    /// YEAR-SUN's capture switch ([`World::hold_year`]): the moment of the year the season
    /// is held at while the day runs on. Not saved.
    #[serde(skip)]
    pub(crate) year_hold: Option<Year>,
}

impl Weather {
    /// A world's weather at `tick` before anything has happened: the sun where the
    /// clock puts it, the air at its mean plus the diurnal term, no event, no gap.
    pub(crate) fn fresh(config: &crate::Config, tick: u64, wall_clock_s: Option<f64>) -> Weather {
        let sun = crate::year::suns(config, tick, wall_clock_s, None).life;
        let smooth = diurnal_c(config, &sun);
        Weather {
            sun,
            temp_c: config.climate.temperature_c + smooth,
            drift_c: 0.0,
            front: None,
            rain_cool_c: 0.0,
            smooth_c: smooth,
            cooling_c_per_h: 0.0,
            // The open budget's prescribed rain falls from the first tick: a shower.
            mode: if !config.closed_water_budget && config.rain_m_per_s > 0.0 {
                RainMode::Shower
            } else {
                RainMode::Clear
            },
            event: None,
            gap_until: 0,
            last_end: None,
            fog: 0.0,
            last_strike: None,
            next_strike: 0,
            last_finished: None,
            swell: 0.0,
            stream_m3_s: 0.0,
            season_c: 0.0,
            cloud_mode: RainMode::Clear,
            cloud_rain_m_s: 0.0,
            counts: WeatherCounts::default(),
            spell: Spell::default(),
            wall_clock_s,
            year_hold: None,
        }
    }

    pub fn mode(&self) -> RainMode {
        self.mode
    }
    pub fn temperature_c(&self) -> f64 {
        self.temp_c
    }
    pub fn fog(&self) -> f64 {
        self.fog
    }
    /// How fast the air is cooling, °C per simulated hour (0 while warming, capped).
    pub fn cooling_c_per_h(&self) -> f64 {
        self.cooling_c_per_h
    }
    pub fn sun(&self) -> Sun {
        self.sun
    }
    pub fn front(&self) -> Option<Front> {
        self.front
    }
    /// The event running now, if any.
    pub fn event(&self) -> Option<&EventRecord> {
        self.event.as_ref()
    }
    /// The newest finished event; [`WeatherCounts::events_finished`] says whether it is
    /// new since a reader last looked.
    pub fn last_finished(&self) -> Option<&EventRecord> {
        self.last_finished.as_ref()
    }
    pub fn last_strike(&self) -> Option<Strike> {
        self.last_strike
    }
    /// The stream swell `s` ([`Climate::storm_stream_gain`]).
    pub fn swell(&self) -> f64 {
        self.swell
    }
    /// What the spring's stream brought up last tick, cubic metres per second.
    pub fn stream_m3_s(&self) -> f64 {
        self.stream_m3_s
    }
    /// The tick natural starts wait for; zero or past when there is no gap.
    pub fn gap_until(&self) -> u64 {
        self.gap_until
    }
    /// The season's warmth now, °C ([`Climate::dry_season_warm_c`]).
    pub fn season_c(&self) -> f64 {
        self.season_c
    }
    /// The mode the cloud stage's own rain reads as; `Clear` while none falls.
    pub fn cloud_mode(&self) -> RainMode {
        self.cloud_mode
    }
    /// What the cloud stage's own rain dropped last tick, metres per second over the sky.
    pub fn cloud_rain_m_s(&self) -> f64 {
        self.cloud_rain_m_s
    }
    /// The spell machine's state: the fair stretch or the spell running ([`Climate::spells`]).
    pub fn spell(&self) -> &Spell {
        &self.spell
    }
    /// The running spell's kind: `Fair` between spells, with the machine off, and while an
    /// event that is not a spell falls.
    pub fn spell_kind(&self) -> SpellKind {
        match self.event {
            Some(e) if e.cause == Cause::Spell => self.spell.kind,
            _ => SpellKind::Fair,
        }
    }
}

impl Default for Weather {
    fn default() -> Weather {
        Weather::fresh(&crate::Config::default(), 0, None)
    }
}

/// The diurnal term, °C: zero with the clock off.
fn diurnal_c(config: &crate::Config, sun: &Sun) -> f64 {
    if config.day.mode == DayMode::Off {
        0.0
    } else {
        config.climate.diurnal_c * diurnal_shape(sun.phase, sun.rise, sun.set, config.day.temperature_peak_fraction)
    }
}

/// A front's term at `tick`, °C (negative), and whether it is still fresh (`F`). `None`
/// once it has recovered.
fn front_term(c: &Climate, front: Front, tick: u64) -> Option<(f64, bool)> {
    let min = tick.saturating_sub(front.start_tick) as f64 * DT / 60.0;
    let onset = c.front_onset_min.max(1e-9);
    let recovery = (c.front_recovery_days * NATURE_DAY_S / 60.0).max(1e-9);
    let fresh = min < c.front_window_min;
    if min < onset {
        Some((-front.depth_c * min / onset, fresh))
    } else if min < onset + recovery {
        Some((-front.depth_c * (1.0 - (min - onset) / recovery), fresh))
    } else {
        None
    }
}

// ------------------------------------------------------------------ the tick

/// One tick of weather: the clock, the temperature, and — under the closed budget — the
/// rain events, lightning and fog. The start of the tick's rain phase
/// ([`crate::water::rain`]); the open budget's prescribed rain falls from here too.
/// `threads` splits the rain's credit by column bands (`crate::water::rain_with`); the
/// result is the same at every thread count.
pub(crate) fn step(w: &mut World, threads: usize) {
    let tick = w.tick;
    let seed = w.config.seed;
    let clock = w.config.day;
    let c = w.config.climate.at_speed(&clock);
    let day_s = clock.day_s();
    let off = clock.mode == DayMode::Off;

    // The clock: the sun life lives by (YEAR-SUN: today's at a life effect of 0).
    let sun = crate::year::suns(&w.config, tick, w.weather.wall_clock_s, w.weather.year_hold).life;
    w.weather.sun = sun;

    // The slow terms, once a minute: the drift's step and whether a front arrives.
    let minute = tick / TICKS_PER_MIN;
    if tick % TICKS_PER_MIN == 0 {
        let wx = &mut w.weather;
        if c.drift_sd_c > 0.0 && c.drift_days > 0.0 {
            let a = (-60.0 / (c.drift_days * NATURE_DAY_S)).exp();
            wx.drift_c =
                wx.drift_c * a + c.drift_sd_c * (1.0 - a * a).sqrt() * normal(seed, minute);
        } else {
            wx.drift_c = 0.0;
        }
        if c.fronts_per_day > 0.0 {
            let p = 1.0 - (-c.fronts_per_day * 60.0 / day_s).exp();
            if draw(seed, minute, TAG_FRONT) < p {
                let depth = c.front_min_c
                    + (c.front_max_c - c.front_min_c) * draw(seed, minute, TAG_FRONT_DEPTH);
                wx.front = Some(Front {
                    start_tick: tick,
                    depth_c: depth,
                });
            }
        }
    }

    // The temperature.
    let (front_c, fresh_front) = match w.weather.front.and_then(|f| front_term(&c, f, tick)) {
        Some(t) => t,
        None => {
            w.weather.front = None;
            (0.0, false)
        }
    };
    let cool_target = -c.mode(w.weather.mode).map_or(0.0, |m| m.cool_c);
    let relax = 1.0 - (-DT / (c.rain_cool_min.max(1e-9) * 60.0)).exp();
    w.weather.rain_cool_c += (cool_target - w.weather.rain_cool_c) * relax;
    // The season's warmth (CORE-SEASON): the Core's cooling is off while it rests. A smooth
    // term, so the season's end reads as cooling (`K`), which is when the storms return.
    // WEATHER-TIMING (cubarium-8f: "nothing in the world should switch at once"): the
    // target follows the dry-season level, so it eases in over the lead and out over the
    // lag like the rain, and is the full warmth inside a season.
    let warm_target = c.dry_season_warm_c * c.dry_season_level(&clock, seed, tick);
    let warm_relax = relax_share(c.dry_season_warm_min);
    w.weather.season_c += (warm_target - w.weather.season_c) * warm_relax;
    let smooth = diurnal_c(&w.config, &sun) + front_c + w.weather.rain_cool_c + w.weather.season_c;
    w.weather.cooling_c_per_h =
        ((w.weather.smooth_c - smooth) / DT * 3600.0).clamp(0.0, c.cooling_cap_c_per_h);
    w.weather.smooth_c = smooth;
    w.weather.temp_c = c.temperature_c + w.weather.drift_c + smooth;

    if w.config.closed_water_budget {
        let a = if off {
            0.0
        } else {
            afternoon_bump(&sun, c.afternoon_width, w.config.day.temperature_peak_fraction)
        };
        clouds(w, &c);
        events(w, &c, a, if fresh_front { 1.0 } else { 0.0 }, threads);
        swell(w, &c);
    } else {
        w.weather.mode = if w.config.rain_m_per_s > 0.0 {
            RainMode::Shower
        } else {
            RainMode::Clear
        };
        crate::water::prescribed_rain(w, threads);
    }

    fog(w, &c, off);
    let rh = w.rh();
    if rh > w.weather.counts.max_rh {
        w.weather.counts.max_rh = rh;
    }
}

/// The share of the way a relaxation over `min` simulated minutes goes in one tick; all of
/// it at zero.
fn relax_share(min: f64) -> f64 {
    if min > 0.0 { 1.0 - (-DT / (min * 60.0)).exp() } else { 1.0 }
}

/// **The cloud stage's saturation adjustment** (CORE-SEASON, [`Climate::cloud_stage`]):
/// vapour past what the air holds now condenses into the cloud store, and cloud evaporates
/// back into a sky under saturation, each relaxed over its time constant. Internal to the
/// sky; booked as [`crate::Ledger::condensed`] and [`crate::Ledger::cloud_evaporated`].
fn clouds(w: &mut World, c: &Climate) {
    if !c.cloud_stage {
        return;
    }
    let cap = w.config.climate.capacity_m3(w.ledger.expected_total(), w.weather.temp_c);
    if !(cap > 0.0) {
        return;
    }
    let vapour = w.atmosphere_m3;
    if vapour > cap {
        let dq = (vapour - cap) * relax_share(c.cloud_condense_min);
        w.atmosphere_m3 -= dq;
        w.cloud_m3 += dq;
        w.ledger.condensed += dq;
    } else if w.cloud_m3 > 0.0 {
        let dq = ((cap - vapour) * relax_share(c.cloud_evaporate_min)).min(w.cloud_m3);
        w.cloud_m3 -= dq;
        w.atmosphere_m3 += dq;
        w.ledger.cloud_evaporated += dq;
    }
}

/// The cloud's own rain this tick, cubic metres, and the mode it reads as: Kessler's
/// autoconversion over the threshold ([`Climate::cloud_stage`]), classed by its rate over the
/// world's footprint in R₀ with a drizzle hysteresis (it starts at `cloud_drizzle_r0`, stops
/// under half of it). Nothing falls while it reads `Clear`.
fn cloud_rain(w: &World, c: &Climate) -> (f64, RainMode) {
    // R₀ is the unit every rain falls in; a world with none does not rain.
    let r0 = w.config.rain_m_per_s;
    if !c.cloud_stage || !(w.cloud_m3 > 0.0) || !(r0 > 0.0) {
        return (0.0, RainMode::Clear);
    }
    let cap_mean = w
        .config
        .climate
        .capacity_m3(w.ledger.expected_total(), w.config.climate.temperature_c);
    let threshold = c.cloud_rain_threshold * cap_mean;
    let volume = (w.cloud_m3 - threshold).max(0.0) * relax_share(c.cloud_rain_min);
    if !(volume > 0.0) {
        return (0.0, RainMode::Clear);
    }
    let footprint = f64::from(w.config.width) * f64::from(w.config.depth) * w.config.cell_area();
    let rate = if footprint > 0.0 { volume / DT / footprint / r0 } else { 0.0 };
    let raining = w.weather.cloud_mode != RainMode::Clear;
    let mode = if rate >= c.cloud_downpour_r0 {
        RainMode::Downpour
    } else if rate >= c.cloud_shower_r0 {
        RainMode::Shower
    } else if rate >= c.cloud_drizzle_r0 || (raining && rate >= 0.5 * c.cloud_drizzle_r0) {
        RainMode::Drizzle
    } else {
        RainMode::Clear
    };
    if mode == RainMode::Clear { (0.0, mode) } else { (volume, mode) }
}

/// The closed budget's rain: end an event past its longest, force a downpour at the hard
/// limit, run the spell machine or draw the natural starts, and rain the running event and the
/// cloud's own rain.
fn events(w: &mut World, c: &Climate, a: f64, f: f64, threads: usize) {
    let tick = w.tick;
    let seed = w.config.seed;
    // The natural start's draw cadence ([`Climate::rain_draw_s`]), at least one tick.
    let draw_ticks = crate::ticks_at_least_one(c.rain_draw_s);

    // What came into the sky over the last tick, m³/s (evaporation, transpiration): a rainy
    // day rains it on top of its share of the store.
    let sky_in = w.ledger.atmosphere_in;
    let inflow = match w.weather.spell.sky_in_m3 {
        Some(last) if sky_in >= last => (sky_in - last) / DT,
        _ => 0.0,
    };

    // A spell lasts its drawn length ([`spell_machine`]); every other event its mode's longest.
    if let Some(e) = w.weather.event
        && e.cause != Cause::Spell
    {
        let longest = c.mode(e.mode).map_or(0.0, |m| m.longest_min) * 60.0 * f64::from(TICK_HZ);
        if (tick - e.start_tick) as f64 >= longest.round() {
            end(w, c, tick);
        }
    }

    let rh = w.rh();
    // The valve reads the whole sky under the cloud stage: the vapour alone never passes
    // saturation by much there.
    let valve = if c.cloud_stage { w.sky_rh() } else { rh };
    // DRY-SEASON held the forced downpour off inside a season (kept as a lever: with the
    // valve kept and no cloud stage, the closed cycle refilled to `rh_max` about 45 min after
    // each downpour and a season never dried the ground).
    let held = c.dry_season_hold_valve && c.in_dry_season(&w.config.day, seed, tick);
    let downpour_falling = w.weather.event.is_some_and(|e| e.mode == RainMode::Downpour);
    if valve >= c.rh_max && !held && !downpour_falling {
        if w.weather.event.is_some() {
            end(w, c, tick);
        }
        start(w, c, RainMode::Downpour, Cause::Forced);
    } else if c.spells {
        spell_machine(w, c, rh, a, f, draw_ticks);
    } else if w.weather.event.is_none() && tick % draw_ticks == 0 {
        natural_draw(w, c, rh, a, f, draw_ticks, &MODES);
    }

    // The cloud's own rain: a spell starts when it first reads as rain.
    let (cloud_volume, cloud_mode) = cloud_rain(w, c);
    let was = w.weather.cloud_mode;
    if was == RainMode::Clear && cloud_mode != RainMode::Clear {
        match cloud_mode {
            RainMode::Drizzle => w.weather.counts.drizzles += 1,
            RainMode::Shower => w.weather.counts.showers += 1,
            RainMode::Downpour => w.weather.counts.downpours += 1,
            RainMode::Clear => {}
        }
        w.ledger.rain_events += 1;
    }
    w.weather.cloud_mode = cloud_mode;

    // The running event's rate and the mode it falls as now: a spell's follow the sky's water
    // and its phase; any other event's are its mode's.
    let event = w.weather.event;
    if c.spells {
        w.weather.spell.sky_in_m3 = Some(sky_in);
    }
    let (event_r0, event_mode) = match event {
        Some(e) if e.cause == Cause::Spell => spell_rain(w, c, inflow),
        Some(e) => (c.mode(e.mode).map_or(0.0, |m| m.rate_r0), e.mode),
        None => (0.0, RainMode::Clear),
    };
    if event.is_some_and(|e| e.cause == Cause::Spell) {
        w.weather.spell.rate_r0 = event_r0;
    }
    let event_rate = event_r0 * w.config.rain_m_per_s;
    let mode_was = w.weather.mode;
    w.weather.mode = if event_mode != RainMode::Clear { event_mode } else { cloud_mode };
    // Lightning starts with the downpour, whichever rain it is.
    if w.weather.mode == RainMode::Downpour && mode_was != RainMode::Downpour {
        w.weather.next_strike = tick + strike_wait(c, seed, tick);
    }
    w.weather.cloud_rain_m_s = 0.0;
    if event.is_none() && cloud_volume <= 0.0 {
        return;
    }
    let fell = crate::water::deliver_sky_on(w, event_rate, cloud_volume, threads);
    w.weather.cloud_rain_m_s = fell.cloud_m_per_s;
    let q = ((w.weather.sun.phase * 4.0) as usize).min(3);
    if let Some(m) = mode_index(event_mode) {
        w.weather.counts.rain_by_mode_m3[m] += fell.event_m3;
        w.weather.counts.rain_by_quarter_m3[q] += fell.event_m3;
    }
    if event.is_some()
        && let Some(ev) = w.weather.event.as_mut()
    {
        ev.volume_m3 += fell.event_m3;
    }
    if let Some(m) = mode_index(cloud_mode) {
        w.weather.counts.rain_by_mode_m3[m] += fell.cloud_m3;
        w.weather.counts.rain_by_quarter_m3[q] += fell.cloud_m3;
    }

    if w.weather.mode == RainMode::Downpour && tick >= w.weather.next_strike {
        strike(w, c);
    }

    // A spell ends at its drawn end ([`spell_machine`]), not at a stop humidity.
    let Some(e) = event.filter(|e| e.cause != Cause::Spell) else {
        return;
    };
    let params = *c.mode(e.mode).expect("an event has a mode");
    let opening = (c.opening_min_s * f64::from(TICK_HZ)).round() as u64;
    let early = e.cause == Cause::Opening && tick + 1 - e.start_tick < opening;
    let reading = if reads_moisture(e.mode) { w.moisture() } else { w.rh() };
    let sky = w.atmosphere_m3 + w.cloud_m3;
    if !(fell.event_m3 > 0.0) || sky <= 0.0 || (reading <= params.stop_rh && !early) {
        end(w, c, tick + 1);
        w.weather.mode = w.weather.cloud_mode;
    }
}

/// The natural starts' draw over `modes` (WX1's hazards): at most one start, its mode drawn by
/// the hazards' shares; one blocked inside a dry gap is counted.
fn natural_draw(w: &mut World, c: &Climate, rh: f64, a: f64, f: f64, draw_ticks: u64, modes: &[RainMode]) {
    let tick = w.tick;
    let seed = w.config.seed;
    let k = w.weather.cooling_c_per_h;
    let moist = w.moisture();
    // The season and the day-scale trend scale the natural hazards (WEATHER-TIMING).
    let scale = c.rain_scale(&w.config.day, seed, tick).max(0.0);
    let draw_h = draw_ticks as f64 * DT / 3600.0;
    let p = MODES.map(|mode| {
        // Under the cloud stage the cloud's own rain is the drizzle.
        if !modes.contains(&mode) || (c.cloud_stage && mode == RainMode::Drizzle) {
            return 0.0;
        }
        let m = c.mode(mode).expect("a rain mode");
        let h = if reads_moisture(mode) { moist } else { rh };
        let mut l = hazard(m, h, a, k, f);
        if scale != 1.0 {
            l = if scale > 0.0 { l * scale } else { 0.0 };
        }
        1.0 - (-l * draw_h).exp()
    });
    let scale = p.iter().sum::<f64>().max(1.0);
    let u = draw(seed, tick / draw_ticks, TAG_RAIN);
    let mut acc = 0.0;
    let chosen = (0..3).find(|&m| {
        acc += p[m] / scale;
        u < acc
    });
    if let Some(m) = chosen {
        if tick < w.weather.gap_until {
            w.weather.counts.gap_blocked[m] += 1;
        } else {
            start(w, c, MODES[m], Cause::Natural);
        }
    }
}

/// **The spell machine** (RAIN-SPELLS, [`Climate::spells`]): ends a spell at its drawn end, and
/// once a fair stretch is over and the sky is moist enough, draws and starts the next spell.
/// Between spells the shower's own hazard may start a brief convective shower. While any
/// other event falls the machine waits.
fn spell_machine(w: &mut World, c: &Climate, rh: f64, a: f64, f: f64, draw_ticks: u64) {
    let tick = w.tick;
    if w.weather.spell.drawn == 0 {
        fair_from(w, c, tick);
    }
    match w.weather.event {
        Some(e) if e.cause == Cause::Spell => {
            if tick >= w.weather.spell.end_tick || dry_season_took_the_sky(w, c, tick) {
                end(w, c, tick);
            }
            return;
        }
        Some(_) => return,
        None => {}
    }
    if w.weather.spell.kind != SpellKind::Fair {
        // A spell whose event was taken away (a save, a command): fair from here.
        fair_from(w, c, tick);
    }
    if tick % draw_ticks == 0 {
        fair_follow(w, c);
    }
    // The fair stretch is over: the next spell starts once the sky holds its rain.
    let plan = (tick >= w.weather.spell.end_tick).then(|| plan_spell(w, c));
    if let Some(plan) = plan
        && spell_above_m3(w, c) >= spell_need_m3(w, c, &plan)
    {
        start_spell(w, c, plan);
    } else if tick % draw_ticks == 0 {
        natural_draw(w, c, rh, a, f, draw_ticks, &[RainMode::Shower]);
    }
}

/// A uniform draw in `lo..hi` (either order).
fn between(lo: f64, hi: f64, u: f64) -> f64 {
    let (lo, hi) = if hi < lo { (hi, lo) } else { (lo, hi) };
    lo + (hi - lo) * u
}

/// Begin a fair stretch at `from`: `spell_fair_min_h..spell_fair_max_h` game hours divided by
/// the natural rain's multiplier then ([`Climate::rain_scale`]).
fn fair_from(w: &mut World, c: &Climate, from: u64) {
    let seed = w.config.seed;
    let day = w.config.day;
    let n = w.weather.spell.drawn;
    let scale = fair_rate(w, c, from);
    let hours = between(c.spell_fair_min_h, c.spell_fair_max_h, draw(seed, n, TAG_SPELL_FAIR)).max(0.0) / scale;
    let ticks = (hours * game_hour_ticks(&day)).min(1e15).round() as u64;
    w.weather.spell = Spell {
        kind: SpellKind::Fair,
        start_tick: from,
        end_tick: from.saturating_add(ticks),
        hard_from: from,
        hard_to: from,
        drawn: n + 1,
        rate_r0: 0.0,
        sky_in_m3: w.weather.spell.sky_in_m3,
        fair_scale: scale,
    };
}

/// Re-time the running fair stretch at the natural rain's multiplier now: what is left of it
/// is owed in wet-season hours (the left ticks times the multiplier it was last timed at), and
/// runs at today's multiplier. A dry season stretches it; the rain's return shortens it.
fn fair_follow(w: &mut World, c: &Climate) {
    let tick = w.tick;
    let s = w.weather.spell;
    if s.kind != SpellKind::Fair || tick >= s.end_tick || !(s.fair_scale > 0.0) {
        return;
    }
    let scale = fair_rate(w, c, tick);
    if scale == s.fair_scale {
        return;
    }
    let left = (s.end_tick - tick) as f64 * s.fair_scale / scale;
    w.weather.spell.end_tick = tick.saturating_add(left.min(1e15).round() as u64);
    w.weather.spell.fair_scale = scale;
}

/// How fast a fair stretch runs out at `tick`, in wet-season hours a game hour: the natural
/// rain's multiplier ([`Climate::rain_scale`]), times the sky's fullness ([`sky_fullness`]) in
/// the wet season, eased out by the dry season's level.
fn fair_rate(w: &World, c: &Climate, tick: u64) -> f64 {
    let (day, seed) = (&w.config.day, w.config.seed);
    let wet = 1.0 - c.dry_season_level(day, seed, tick).clamp(0.0, 1.0);
    let full = sky_fullness(c, w.moisture());
    (c.rain_scale(day, seed, tick) * (1.0 + (full - 1.0) * wet)).max(1e-3)
}

/// How much sooner a fuller sky brings the next spell ([`Climate::spell_full_m`]): the sky's
/// water above the floor over `spell_full_m`'s, at least 1 (1 when off).
fn sky_fullness(c: &Climate, m: f64) -> f64 {
    let span = c.spell_full_m - c.spell_floor_m;
    if !(span > 0.0) || !m.is_finite() {
        return 1.0;
    }
    ((m - c.spell_floor_m) / span).max(1.0)
}

/// The next spell as drawn: its kind and mode, and its build-up, hard (or steady) rain and
/// clearing, game hours. Drawn from the machine's count and the season at the end of the fair
/// stretch before it, so it stays the same however long it waits on the sky.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SpellPlan {
    kind: SpellKind,
    mode: RainMode,
    build_h: f64,
    rain_h: f64,
    clear_h: f64,
}

fn plan_spell(w: &World, c: &Climate) -> SpellPlan {
    let seed = w.config.seed;
    let s = w.weather.spell;
    let rainy_p = c.spell_rainy_share * c.season_rain_scale(&w.config.day, seed, s.end_tick).max(0.0);
    let u = draw(seed, s.drawn, TAG_SPELL_LEN);
    if draw(seed, s.drawn, TAG_SPELL_KIND) < rainy_p {
        let h = between(c.spell_rainy_min_h, c.spell_rainy_max_h, u).max(0.0);
        SpellPlan { kind: SpellKind::RainyDay, mode: RainMode::Shower, build_h: 0.0, rain_h: h, clear_h: 0.0 }
    } else {
        let edge = c.spell_storm_edge_h.max(0.0);
        let h = between(c.spell_storm_min_h, c.spell_storm_max_h, u).max(0.0);
        SpellPlan { kind: SpellKind::StormFront, mode: RainMode::Downpour, build_h: edge, rain_h: h, clear_h: edge }
    }
}

/// What the sky must hold above [`Climate::spell_floor_m`] for `plan` to start, cubic metres:
/// its rain at its least rate over the world's footprint (a rainy day at
/// [`Climate::spell_rainy_r0_min`], a storm's hard rain and its clearing).
fn spell_need_m3(w: &World, c: &Climate, plan: &SpellPlan) -> f64 {
    let footprint = f64::from(w.config.width) * f64::from(w.config.depth) * w.config.cell_area();
    let hour_s = w.config.day.day_s() / 24.0;
    let r0_h = match plan.kind {
        SpellKind::Fair => 0.0,
        SpellKind::RainyDay => c.spell_rainy_r0_min.max(0.0) * plan.rain_h,
        SpellKind::StormFront => c.downpour.rate_r0.max(0.0) * plan.rain_h + c.spell_storm_tail_r0.max(0.0) * plan.clear_h,
    };
    r0_h * hour_s * w.config.rain_m_per_s * footprint
}

/// The sky's water above [`Climate::spell_floor_m`], cubic metres (negative under it): what a
/// spell may rain. The floor is read against what the air holds at the mean temperature and the
/// season's warmth, as the moisture `M` is ([`World::moisture`]).
fn spell_above_m3(w: &World, c: &Climate) -> f64 {
    let cap = w.config.climate.capacity_m3(
        w.ledger.expected_total(),
        w.config.climate.temperature_c + w.weather.season_c,
    );
    w.atmosphere_m3 + w.cloud_m3 - c.spell_floor_m * cap
}

/// Whether a dry season has taken the sky under [`Climate::spell_floor_m`]: the Core's draw holds
/// its air under the floor ([`Climate::dry_air_target`] below it, [`crate::water::core_draw`]),
/// so a running spell has nothing left to rain until the season eases out, and ends rather than
/// hold its overcast over dry ground for the rest of its length. While the target is still over
/// the floor (the wet season, early in the lead) a sky at the floor rains what evaporation brings
/// it ([`spell_rain`]) and the spell runs on: the season's warmth raises the floor's basis over
/// the lead, so a sky a spell has rained to the floor sits a hair under it then, and only the
/// target says the draw holds it there. The margin covers rounding.
fn dry_season_took_the_sky(w: &World, c: &Climate, tick: u64) -> bool {
    let level = c.dry_season_level(&w.config.day, w.config.seed, tick);
    if !(level > 0.0 && c.dry_air_target(level) < c.spell_floor_m) {
        return false;
    }
    let cap = w.config.climate.capacity_m3(
        w.ledger.expected_total(),
        w.config.climate.temperature_c + w.weather.season_c,
    );
    spell_above_m3(w, c) < -1e-9 * c.spell_floor_m * cap
}

/// Start `plan` now.
fn start_spell(w: &mut World, c: &Climate, plan: SpellPlan) {
    let tick = w.tick;
    let hour = game_hour_ticks(&w.config.day);
    let at = |h: f64| tick.saturating_add((h.max(0.0) * hour).min(1e15).round() as u64);
    let hard_from = at(plan.build_h);
    let hard_to = at(plan.build_h + plan.rain_h).max(hard_from + 1);
    let end_tick = at(plan.build_h + plan.rain_h + plan.clear_h).max(hard_to);
    let drawn = w.weather.spell.drawn + 1;
    let sky_in_m3 = w.weather.spell.sky_in_m3;
    w.weather.spell = Spell { kind: plan.kind, start_tick: tick, end_tick, hard_from, hard_to, drawn, rate_r0: 0.0, sky_in_m3, fair_scale: 0.0 };
    start(w, c, plan.mode, Cause::Spell);
}

/// What the running spell rains now, R₀, and the mode it falls as: a rainy day at the rate
/// the sky's water above [`Climate::spell_floor_m`] lasts the rest of it plus what comes into
/// the sky (`inflow_m3_s`, so the store runs down evenly to the floor at the spell's end), held
/// to its range; a storm front nothing over its build-up, the downpour's rate over its hard rain
/// and [`Climate::spell_storm_tail_r0`] over its clearing. Never more in a tick than the sky holds above the floor:
/// at the floor it rains what comes into the sky.
fn spell_rain(w: &World, c: &Climate, inflow_m3_s: f64) -> (f64, RainMode) {
    let tick = w.tick;
    let s = w.weather.spell;
    let r0 = w.config.rain_m_per_s;
    let above = spell_above_m3(w, c);
    if !(r0 > 0.0) || !(above > 0.0) {
        return (0.0, RainMode::Clear);
    }
    let footprint = f64::from(w.config.width) * f64::from(w.config.depth) * w.config.cell_area();
    if !(footprint > 0.0) {
        return (0.0, RainMode::Clear);
    }
    // Never more than the sky holds above the floor this tick: a spell that reaches the floor
    // goes on raining what comes into the sky, a steady light rain, rather than a rate that
    // overshoots the floor and stops on alternate ticks.
    let at_most = above / DT / footprint / r0;
    let (rate, mode) = match s.kind {
        SpellKind::Fair => (0.0, RainMode::Clear),
        SpellKind::RainyDay => {
            let left_s = (s.end_tick.saturating_sub(tick).max(1)) as f64 * DT;
            let lasts = (above / left_s + inflow_m3_s.max(0.0)) / footprint / r0;
            let (lo, hi) = (c.spell_rainy_r0_min.max(0.0), c.spell_rainy_r0_max.max(0.0));
            (lasts.clamp(lo.min(hi), hi), RainMode::Shower)
        }
        SpellKind::StormFront if tick < s.hard_from => (0.0, RainMode::Clear),
        SpellKind::StormFront if tick < s.hard_to => (c.downpour.rate_r0.max(0.0), RainMode::Downpour),
        SpellKind::StormFront => (c.spell_storm_tail_r0.max(0.0), RainMode::Shower),
    };
    (rate.min(at_most), mode)
}

/// How hard the running event rains, R₀: a spell's rate now, any other event's mode's.
fn event_rate_r0(w: &World, c: &Climate) -> f64 {
    match w.weather.event {
        Some(e) if e.cause == Cause::Spell => w.weather.spell.rate_r0,
        Some(e) => c.mode(e.mode).map_or(0.0, |m| m.rate_r0),
        None => 0.0,
    }
}

/// The stream swell: toward the gain times how hard it is raining, against a downpour,
/// while it rains; back toward nothing after.
fn swell(w: &mut World, c: &Climate) {
    // How hard it is raining, in R₀: the event's mode and the cloud's own rain.
    let event_r0 = event_rate_r0(w, c);
    let r0 = w.config.rain_m_per_s;
    let cloud_r0 = if r0 > 0.0 { w.weather.cloud_rain_m_s / r0 } else { 0.0 };
    let (target, tau) = if w.weather.mode != RainMode::Clear && c.downpour.rate_r0 > 0.0 {
        (
            c.storm_stream_gain * ((event_r0 + cloud_r0) / c.downpour.rate_r0).clamp(0.0, 1.0),
            c.swell_rise_s,
        )
    } else {
        (0.0, c.swell_fall_s)
    };
    let s = &mut w.weather.swell;
    *s += (target - *s) * (1.0 - (-DT / tau).exp());
}

/// Start an event of `mode` now.
fn start(w: &mut World, c: &Climate, mode: RainMode, cause: Cause) {
    let tick = w.tick;
    let rh = w.rh();
    let moisture = w.moisture();
    let wx = &mut w.weather;
    wx.event = Some(EventRecord {
        mode,
        cause,
        start_tick: tick,
        end_tick: tick,
        rh,
        moisture,
        temperature_c: wx.temp_c,
        day_phase: wx.sun.phase,
        since_previous_s: wx.last_end.map(|e| tick.saturating_sub(e) as f64 * DT),
        volume_m3: 0.0,
    });
    wx.mode = mode;
    match mode {
        RainMode::Drizzle => wx.counts.drizzles += 1,
        RainMode::Shower => wx.counts.showers += 1,
        RainMode::Downpour => {
            wx.counts.downpours += 1;
            wx.next_strike = tick + strike_wait(c, w.config.seed, tick);
        }
        RainMode::Clear => {}
    }
    if cause == Cause::Forced {
        w.weather.counts.forced += 1;
    }
    w.ledger.rain_events += 1;
}

/// End the running event; its rain stops before `end_tick`. Draws the dry gap.
fn end(w: &mut World, c: &Climate, end_tick: u64) {
    let seed = w.config.seed;
    // A spell's end begins the next fair stretch.
    if w.weather.event.is_some_and(|e| e.cause == Cause::Spell) {
        fair_from(w, c, end_tick);
    }
    let wx = &mut w.weather;
    let Some(mut e) = wx.event.take() else {
        return;
    };
    e.end_tick = end_tick;
    wx.last_finished = Some(e);
    wx.counts.events_finished += 1;
    wx.last_end = Some(end_tick);
    wx.mode = wx.cloud_mode;
    let hz = f64::from(TICK_HZ);
    let lo = (c.dry_gap_min_s * hz).round() as u64;
    let hi = ((c.dry_gap_max_s * hz).round() as u64).max(lo);
    wx.gap_until = if hi > 0 {
        let span = (hi - lo + 1) as f64;
        end_tick + lo + ((draw(seed, end_tick, TAG_GAP) * span) as u64).min(hi - lo)
    } else {
        0
    };
}

/// Ticks to the next strike: exponential with the climate's mean, clamped.
fn strike_wait(c: &Climate, seed: u64, tick: u64) -> u64 {
    let u = draw(seed, tick, TAG_STRIKE_WAIT);
    let s = (-c.strike_mean_s * (1.0 - u).ln()).clamp(c.strike_min_s, c.strike_max_s);
    crate::ticks_at_least_one(s)
}

/// A strike now: the highest top of a few random sky-open columns.
fn strike(w: &mut World, c: &Climate) {
    let tick = w.tick;
    let seed = w.config.seed;
    let picks: [f64; STRIKE_COLUMNS] =
        core::array::from_fn(|i| draw(seed, tick, TAG_STRIKE_COLUMN + i as u64));
    if let Some((x, z)) = crate::water::strike_column(w, &picks) {
        w.weather.last_strike = Some(Strike {
            tick,
            x,
            z,
            seed: (draw(seed, tick, TAG_STRIKE_SEED) * f64::from(u32::MAX)) as u32,
        });
        w.weather.counts.strikes += 1;
    }
    w.weather.next_strike = tick + strike_wait(c, seed, tick);
}

/// Fog: a state, visual only.
fn fog(w: &mut World, c: &Climate, off: bool) {
    let rh = w.rh();
    let wx = &mut w.weather;
    let sun = wx.sun;
    let since_rise = (sun.phase - sun.rise).rem_euclid(1.0);
    let (dawn, burning) = if off {
        (false, false)
    } else {
        (
            since_rise >= 1.0 - c.fog_dawn_before || since_rise <= c.fog_dawn_after,
            since_rise >= c.fog_burn_after && since_rise <= (sun.set - sun.rise).rem_euclid(1.0),
        )
    };
    let heavy = matches!(wx.mode, RainMode::Shower | RainMode::Downpour);
    let density = ((rh - c.fog_clear_rh) / c.fog_span_rh.max(1e-9)).clamp(0.0, 1.0);
    let clearing = rh < c.fog_clear_rh || burning;
    let forming = !clearing
        && rh >= c.fog_form_rh
        && !heavy
        && (dawn || wx.cooling_c_per_h > c.fog_cooling_c_per_h);
    let (target, tau_min) = if clearing {
        (0.0, c.fog_clear_min)
    } else if forming {
        (density, c.fog_form_min)
    } else {
        (wx.fog.min(density), c.fog_form_min)
    };
    wx.fog += (target - wx.fog) * (1.0 - (-DT / (tau_min.max(1e-9) * 60.0)).exp());
}

/// The least cloud cover a rain mode falls from: drizzle 0.6, shower 0.75, downpour 0.9.
pub fn cloud_floor(c: &Climate, mode: RainMode) -> f64 {
    match mode {
        RainMode::Clear => 0.0,
        RainMode::Drizzle => c.cloud_floor_drizzle,
        RainMode::Shower => c.cloud_floor_shower,
        RainMode::Downpour => c.cloud_floor_downpour,
    }
}

/// The view the presenter draws.
pub(crate) fn view(w: &World) -> WeatherView {
    let wx = &w.weather;
    let c = &w.config.climate;
    let rh = w.rh();
    let rain = match wx.mode {
        RainMode::Clear => 0.0,
        _ if w.config.closed_water_budget => {
            event_rate_r0(w, c) * w.config.rain_m_per_s + wx.cloud_rain_m_s
        }
        _ => w.config.rain_m_per_s,
    };
    let (civil_rise, civil_set) = w.config.day.civil_rise_set();
    // YEAR-SUN: the drawn sun always follows the season, whatever life sees of it.
    let suns = crate::year::suns(&w.config, w.tick, wx.wall_clock_s, wx.year_hold);
    let sun = match (w.config.day.mode, w.config.day.look) {
        (DayMode::Off, Look::Day) => Sun::at(&w.config.day, 0.5, civil_rise, civil_set),
        (DayMode::Off, Look::Night) => Sun::at(&w.config.day, 0.0, civil_rise, civil_set),
        _ if suns.season.is_some() => suns.drawn,
        _ => wx.sun,
    };
    let season = suns.season.unwrap_or(crate::year::Season::today(&w.config.day, 0.0));
    // Rain falls from cloud: while it rains the cover has a floor by mode, so an
    // afternoon shower (when RH reads low) does not fall from a clear sky.
    // Under the cloud stage the cover is the cloud store's thickness (CORE-SEASON).
    let cover = if c.cloud_stage {
        let cap_mean = c.capacity_m3(w.ledger.expected_total(), c.temperature_c);
        let full = c.cloud_full_share * cap_mean;
        if full > 0.0 { w.cloud_m3 / full } else { 0.0 }
    } else {
        (rh - c.cloud_start_rh) / c.cloud_span_rh
    };
    // A spell's sky is overcast whatever the cloud store reads (RAIN-SPELLS).
    let overcast = match wx.event {
        Some(e) if e.cause == Cause::Spell => wx.spell.overcast(c, w.tick),
        _ => 0.0,
    };
    let cloud = cover.clamp(0.0, 1.0).max(cloud_floor(c, wx.mode)).max(overcast);
    WeatherView {
        temperature_c: wx.temp_c as f32,
        rh: rh as f32,
        mode: wx.mode,
        rain_m_per_s: rain as f32,
        fog: wx.fog as f32,
        cloud_cover: cloud as f32,
        day_phase: sun.phase as f32,
        daylight: sun.daylight as f32,
        sun_elevation: sun.elevation as f32,
        noon_elevation: season.noon_elevation_deg.to_radians() as f32,
        sun_size: season.size as f32,
        sun_brightness: season.brightness as f32,
        life_heat: suns.heat as f32,
        last_strike: wx.last_strike,
    }
}

impl World {
    /// The weather state: the clock, the temperature, the event running and the counts.
    pub fn weather(&self) -> &Weather {
        &self.weather
    }

    /// The Cubarium year now ([`Climate::year`]).
    pub fn year(&self) -> Option<Year> {
        self.config.climate.year(&self.config.day, self.tick)
    }

    /// YEAR-SUN: the season the sun is drawn in now ([`crate::year::YearSky`]); `None` with
    /// no season (a clock that is not cyclic, or no year).
    pub fn season(&self) -> Option<crate::year::Season> {
        crate::year::suns(&self.config, self.tick, self.weather.wall_clock_s, self.weather.year_hold).season
    }

    /// YEAR-SUN: what the simulation's readers see of the season now
    /// ([`crate::year::YearSky::for_life`]): today's day length and noon height at a life
    /// effect of 0, today's size and light at a distance light effect of 0.
    pub fn life_season(&self) -> Option<crate::year::Season> {
        crate::year::suns(&self.config, self.tick, self.weather.wall_clock_s, self.weather.year_hold).life_season
    }

    /// YEAR-SUN's capture switch: hold the season at a moment of the year (`None` lets it
    /// follow the clock again) while the day goes on. Not saved. The life sun moves with it
    /// as the life effect says.
    pub fn hold_year(&mut self, at: Option<Year>) {
        self.weather.year_hold = at;
        self.weather.sun = crate::year::suns(&self.config, self.tick, self.weather.wall_clock_s, at).life;
    }

    /// Whether the climate's dry season holds now ([`Climate::in_dry_season`]).
    pub fn in_dry_season(&self) -> bool {
        self.config.climate.in_dry_season(&self.config.day, self.config.seed, self.tick)
    }

    /// The Core's active progressive dry-season cycle now ([`Climate::dry_season_cycle`]).
    pub fn dry_season_cycle(&self) -> Option<DrySeasonCycle> {
        self.config.climate.dry_season_cycle(&self.config.day, self.config.seed, self.tick)
    }

    /// The Core's dry-season clock state now ([`Climate::dry_season_clock`]).
    pub fn dry_season_clock(&self) -> DrySeasonClock {
        self.config.climate.dry_season_clock(&self.config.day, self.config.seed, self.tick)
    }

    /// Relative humidity: the atmosphere store over what the air holds at its
    /// temperature. Zero under the open budget, which has no store.
    pub fn rh(&self) -> f64 {
        let cap = self
            .config
            .climate
            .capacity_m3(self.ledger.expected_total(), self.weather.temp_c);
        if cap > 0.0 {
            self.atmosphere_m3 / cap
        } else {
            0.0
        }
    }

    /// The air's moisture `M`: the atmosphere store over what the air holds at the
    /// climate's **mean** temperature, so it moves only with the store, not with the day's
    /// warmth. What showers and downpours start and stop on ([`reads_moisture`]). Zero
    /// under the open budget.
    ///
    /// CORE-SEASON: the store is the whole sky, vapour and cloud (a storm rains what the air
    /// carries, condensed or not), and the mean temperature carries the season's warmth
    /// ([`Weather::season_c`]), so the warm dry-season air reads drier.
    pub fn moisture(&self) -> f64 {
        let cap = self.config.climate.capacity_m3(
            self.ledger.expected_total(),
            self.config.climate.temperature_c + self.weather.season_c,
        );
        if cap > 0.0 {
            (self.atmosphere_m3 + self.cloud_m3) / cap
        } else {
            0.0
        }
    }

    /// The whole sky's relative humidity: vapour and cloud over what the air holds at its
    /// temperature (CORE-SEASON). Equal to [`World::rh`] with no cloud. What the forced
    /// downpour's valve reads under the cloud stage.
    pub fn sky_rh(&self) -> f64 {
        let cap = self
            .config
            .climate
            .capacity_m3(self.ledger.expected_total(), self.weather.temp_c);
        if cap > 0.0 {
            (self.atmosphere_m3 + self.cloud_m3) / cap
        } else {
            0.0
        }
    }

    /// What the atmosphere-fed stream leaves aloft, cubic metres: RH
    /// [`Climate::stream_floor_rh`] of what the air holds at its temperature now.
    pub fn stream_floor_m3(&self) -> f64 {
        self.config
            .climate
            .stream_floor_rh
            * self
                .config
                .climate
                .capacity_m3(self.ledger.expected_total(), self.weather.temp_c)
    }

    /// The simulation's daylight, 0..1 — the life sun's share of the day's light: whether
    /// and how far it is day for plants (and a drying body); what plants earn by is this
    /// times the near sun's light ([`World::life_light`], SEASONS-YEAR). The animals wake
    /// and sleep by [`World::drawn_daylight`] (WAKE-SUN). Always 1 with the day clock off,
    /// whatever the picture shows.
    pub fn life_daylight(&self) -> f64 {
        if self.config.day.mode == DayMode::Off {
            1.0
        } else {
            self.weather.sun.daylight
        }
    }

    /// The plants' light, 0..: the life sun's daylight ([`World::life_daylight`]) times the
    /// light the near sun brings, a share of today's (SEASONS-YEAR,
    /// [`crate::year::YearSky::distance_light_effect`]; exactly the daylight at a light
    /// effect of 0). What photosynthesis earns by; gates that ask only whether it is day read
    /// [`World::life_daylight`].
    pub fn life_light(&self) -> f64 {
        let share = crate::year::suns(&self.config, self.tick, self.weather.wall_clock_s, self.weather.year_hold).light;
        self.life_daylight() * share
    }

    /// The drying the near sun brings, a share of today's rate (SEASONS-YEAR,
    /// [`crate::year::YearSky::distance_heat_effect`]): what open water's evaporation, the
    /// plants' transpiration and a body's drying by day are multiplied by. Exactly 1 at a heat
    /// effect of 0 and with no season.
    pub fn life_heat(&self) -> f64 {
        crate::year::suns(&self.config, self.tick, self.weather.wall_clock_s, self.weather.year_hold).heat
    }

    /// **The sun in the sky** (WAKE-SUN; Wrysk 2026-12-07, `design/weather-and-year.md`,
    /// "The seasons are real": "Animals
    /// wake and sleep by the drawn sun"): the sun the picture draws for the sim's clock, the
    /// season's whole sun whatever [`crate::year::YearSky::life_effect`] says. What decides
    /// **when** an animal is active (waking, sleeping, the activity windows, the lure, dusk)
    /// and what it sees of the light. Amounts of light and energy (plant growth, drying,
    /// temperature) keep the life sun ([`World::life_daylight`]). Derived from the world's sun
    /// and the settings, never saved; the world's sun itself with no season. Read it with the day clock
    /// on: with it off the readers take noon themselves.
    ///
    /// It is the drawn season's sun **at the life sun's moment of the day** (its phase): the
    /// world's sun is set at the start of a tick's step and read after the tick counter has
    /// moved, so the two stay one moment, and with no tilt or distance season the drawn sun
    /// is the life sun exactly.
    pub fn drawn_sun(&self) -> Sun {
        let suns = crate::year::suns(&self.config, self.tick, self.weather.wall_clock_s, self.weather.year_hold);
        match suns.season {
            Some(season) => season.sun_at_phase(&self.config.day, self.weather.sun.phase),
            None => self.weather.sun,
        }
    }

    /// The daylight of [`World::drawn_sun`], 0..1: what animals wake, sleep and see by.
    /// Always 1 with the day clock off, as [`World::life_daylight`].
    pub fn drawn_daylight(&self) -> f64 {
        if self.config.day.mode == DayMode::Off {
            1.0
        } else {
            self.drawn_sun().daylight
        }
    }

    /// What a plant's maintenance and senescence are multiplied by now: `d + (1 − d) ·
    /// plant_night_factor` with `d` = [`World::life_daylight`] — 1 by day and with the
    /// clock off, `plant_night_factor` at full night, continuous through twilight.
    pub fn plant_night_scale(&self) -> f64 {
        let d = self.life_daylight();
        d + (1.0 - d) * self.config.day.plant_night_factor
    }

    /// Seconds to the **ecological dawn** while the sun is down, `None` while it is up and
    /// always with the clock off (there is no night). The dawn is the simulation's own
    /// sunrise: the cycle's under `cycle`, the date's under today's coupled `local` mode
    /// (`design/ecology-timescales-2026-10-02.md` 1b). What the plants' night budget is
    /// spread over.
    pub fn life_to_dawn_s(&self) -> Option<f64> {
        if self.config.day.mode == DayMode::Off {
            return None;
        }
        let sun = self.weather.sun;
        let day = (sun.set - sun.rise).rem_euclid(1.0);
        let since_rise = (sun.phase - sun.rise).rem_euclid(1.0);
        (since_rise > day).then(|| (1.0 - since_rise) * self.config.day.day_s())
    }

    /// The temperature plants and animals live by, °C. The climate's mean with the day
    /// clock off, whatever the picture shows.
    pub fn life_temperature_c(&self) -> f64 {
        if self.config.day.mode == DayMode::Off {
            self.config.climate.temperature_c
        } else {
            self.weather.temp_c
        }
    }

    /// The simulation's place in the day: 0 midnight, 0.5 noon (always noon with the
    /// clock off).
    pub fn day_phase(&self) -> f64 {
        if self.config.day.mode == DayMode::Off {
            0.5
        } else {
            self.weather.sun.phase
        }
    }

    /// Set the length of a cyclic day at the current tick, before a loaded world runs.
    /// With no explicit phase, keep the sun where it was saved.
    pub fn set_loaded_cycle(&mut self, seconds: f64, phase: Option<f64>) -> anyhow::Result<()> {
        anyhow::ensure!(self.config.day.mode == DayMode::Cycle, "day length override requires a cyclic day clock");
        let minutes = seconds / 60.0;
        let length = minutes * 60.0;
        let phase = phase.unwrap_or_else(|| self.day_phase());
        anyhow::ensure!(length.is_finite() && length > DT, "day length must be finite and greater than one simulation tick ({DT} s)");
        anyhow::ensure!((0.0..1.0).contains(&phase), "solar phase must be in [0, 1)");
        let age = (self.tick as f64 * DT / length).rem_euclid(1.0);
        self.config.day.length_min = minutes;
        self.config.day.start_hour = ((phase - age).rem_euclid(1.0) * 24.0).rem_euclid(24.0);
        let (rise, set) = self.config.day.cycle_rise_set();
        self.weather.sun = Sun::at(&self.config.day, phase, rise, set);
        Ok(())
    }

    /// Use `unix_s` as the wall clock for a `local` day clock instead of the machine's
    /// (`None` to go back to it). Not saved.
    pub fn set_wall_clock(&mut self, unix_s: Option<f64>) {
        self.weather.wall_clock_s = unix_s;
        self.weather.sun = crate::year::suns(&self.config, self.tick, unix_s, self.weather.year_hold).life;
    }

    /// Start an event of `mode` now, whatever is falling and whatever the gap: the
    /// development flag `--weather-force MODE`, for captures. It stops by the ordinary
    /// rules. `Clear` ends the current event; cloud rain is unaffected. Returns whether
    /// anything changed; an open world or an empty sky cannot rain.
    pub fn force_rain(&mut self, mode: RainMode) -> bool {
        let c = self.config.climate.at_speed(&self.config.day);
        if mode == RainMode::Clear {
            let was = self.weather.event.is_some();
            end(self, &c, self.tick);
            return was;
        }
        if !self.config.closed_water_budget || !(self.atmosphere_m3 > 0.0) {
            return false;
        }
        if self.weather.event.is_some() {
            end(self, &c, self.tick);
        }
        start(self, &c, mode, Cause::Commanded);
        true
    }

    /// Start a shower now, gap or no gap: the host's opening rain, so a fresh world is
    /// seen wet before anything is planted. It rains at least
    /// [`Climate::opening_min_s`] before its stop humidity may end it, then stops by the
    /// ordinary rules. Returns whether the world is now raining: an event already
    /// falling is left as it is and counts; an open world or an empty sky cannot rain.
    pub fn open_with_rain(&mut self) -> bool {
        if self.weather.event.is_some() {
            return true;
        }
        if !self.config.closed_water_budget || !(self.atmosphere_m3 > 0.0) {
            return false;
        }
        let c = self.config.climate;
        start(self, &c, RainMode::Shower, Cause::Opening);
        true
    }
}

#[cfg(test)]
#[path = "weather_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "dry_season_testpass_tests.rs"]
mod dry_season_testpass_tests;

#[cfg(test)]
#[path = "core_season_testpass_tests.rs"]
mod core_season_testpass_tests;

#[cfg(test)]
#[path = "weather_timing_tests.rs"]
mod weather_timing_tests;

#[cfg(test)]
#[path = "weather_timing_indep_tests.rs"]
mod weather_timing_indep_tests;

#[cfg(test)]
#[path = "rain_spells_tests.rs"]
mod rain_spells_tests;

#[cfg(test)]
#[path = "rain_spells_indep_tests.rs"]
mod rain_spells_indep_tests;

#[cfg(test)]
#[path = "spell_dry_end_indep_tests.rs"]
mod spell_dry_end_indep_tests;
