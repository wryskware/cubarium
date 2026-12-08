//! **The year as the planetoid's orbit** (YEAR-SUN; Wrysk, 2026-12-05, `design/weather-and-year.md`,
//! "The year":
//! "Showing a year pass"): the sun changes over the year in two ways, each with its own
//! strength: by **tilt** (the day's length and the sun's noon height) and by **distance**
//! (the red sun swells and brightens, then shrinks and dims). The two cycles are not in
//! step: a fast precession slips the orbit against the tilt season a little every year, so
//! years differ in character over a "great year" of `1 / precession` years.
//!
//! **The counted year is the seasons' year** (SEASONS-YEAR; Wrysk, 2026-12-07, "we can do
//! seasons year"): a year runs tilt midsummer to tilt midsummer, the same 40-day working
//! biological year the calendar, the top bar and the "once a year" rules count
//! ([`crate::weather::Climate::year`]); the orbit is the slower cycle drifting through it,
//! so the near sun lands in a different season each year (a harsh year when it lands in
//! summer).
//!
//! The season is real in the simulation, and its **effect on life starts at zero**: the
//! drawn sun always follows the season, while the amounts the simulation reads see three
//! strengths, each 0 (today's sun exactly) to 1 (the season's): [`YearSky::life_effect`]
//! the tilt season (day length and noon height), [`YearSky::distance_light_effect`] the
//! near sun's light (plant light) and [`YearSky::distance_heat_effect`] its heat (drying).
//! When the animals are active follows the drawn sun whatever the strengths (WAKE-SUN,
//! [`crate::World::drawn_sun`]).
//!
//! Nothing here is saved state: every quantity is a pure function of the tick (through
//! [`crate::weather::Climate::year`], today's year) and the settings, or of a held moment
//! ([`crate::World::hold_year`], a capture switch, not saved).
//!
//! The model, for `t` = years since year 0 began (the year's number plus its phase):
//! - tilt phase `τ = frac(t)` (0 tilt midsummer, 1/2 midwinter): the counted year; distance
//!   phase `d = frac(t (1 − precession))` (0 nearest, 1/2 farthest): the orbit takes
//!   `1 / (1 − precession)` years. So `τ − d = precession · t` grows by `precession` a year
//!   and comes back after `1 / precession` years.
//! - day length: `daylight + tilt_strength · tilt_daylight_swing · cos 2πτ`, kept in
//!   [0.05, 0.95]; noon height: `noon_elevation_deg + tilt_strength · tilt_noon_swing_deg ·
//!   cos 2πτ`, kept in [1°, 90°]. Both average to today's over a year.
//! - distance `r = 1 − e cos 2πd`, `e = distance_strength · eccentricity`; apparent size
//!   `√(1 − e²) / r` and brightness `(1 − e²)^{3/2} / r²`: both 1 at `e = 0`, and both
//!   average to 1 (today's sun) over the orbit.
//! - what life sees of the distance: plant light `1 + distance_light_effect · (brightness −
//!   1)` of today's ([`Suns::light`]) and drying `1 + distance_heat_effect · (brightness −
//!   1)` of today's ([`Suns::heat`]): exactly 1 at a strength of 0, the brightness itself at 1.

use serde::{Deserialize, Serialize};

use crate::weather::{DayClock, DayMode, Sun, Year};

/// `[world.year]`: the year's two cycles and what life sees of them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct YearSky {
    /// How strong the tilt season is: 0 is none (today's day length and noon height all
    /// year), 1 the swings below.
    pub tilt_strength: f64,
    /// At tilt strength 1, the share of a day the daylight gains at tilt midsummer and
    /// loses at midwinter.
    pub tilt_daylight_swing: f64,
    /// At tilt strength 1, the degrees the noon sun stands higher at midsummer and lower
    /// at midwinter.
    pub tilt_noon_swing_deg: f64,
    /// How strong the distance season is: 0 is none (today's sun all year), 1 the
    /// eccentricity below.
    pub distance_strength: f64,
    /// At distance strength 1, the orbit's eccentricity: the sun is `1 − e` of its mean
    /// distance at its nearest and `1 + e` at its farthest.
    pub eccentricity: f64,
    /// How far the orbit slips against the tilt season (the counted year) each year, a
    /// share of a year (0: the two in step, every year alike): the orbit takes
    /// `1 / (1 − precession)` years. The great year is `1 / precession` years.
    pub precession: f64,
    /// How much of the **tilt** season the simulation's **amounts** of light and energy
    /// see (the life sun's day length and noon height: the plant light's day, the plant
    /// night rule, the day's temperature curve, the hours a body dries in): 0 is today's
    /// day exactly, whatever the season; 1 the season's. The drawn sun always follows the
    /// season, and so do the animals' waking, sleeping and hunting (WAKE-SUN, Wrysk
    /// 2026-12-07: they live by the sun in the sky, [`crate::World::drawn_sun`]). The
    /// distance season reaches the amounts through the two strengths below, independently.
    pub life_effect: f64,
    /// How much of the near sun's **light** the plants see (Wrysk 2026-12-07, "B": a near
    /// sun brings light and heat): plant light is `1 + distance_light_effect · (brightness −
    /// 1)` of today's ([`Season::brightness`], the drawn season's), so photosynthesis,
    /// and through it nectar and fruit, follow the distance season. 0 is today's light
    /// all year; 1 the distance season's whole swing. Independent of [`YearSky::life_effect`]:
    /// the two multiply (a longer day of a brighter sun).
    pub distance_light_effect: f64,
    /// How much of the near sun's **heat** the land's drying sees: open water's
    /// evaporation, the plants' transpiration (what dries the soil) and a body's drying by
    /// day run at `1 + distance_heat_effect · (brightness − 1)` of today's rate. 0 is
    /// today's drying all year; 1 the distance season's whole swing. Independent of
    /// [`YearSky::life_effect`] and of the light's strength.
    pub distance_heat_effect: f64,
}

impl Default for YearSky {
    fn default() -> YearSky {
        YearSky {
            tilt_strength: 1.0,
            tilt_daylight_swing: 0.12,
            tilt_noon_swing_deg: 20.0,
            distance_strength: 1.0,
            eccentricity: 0.2,
            precession: 0.2,
            life_effect: 0.0,
            distance_light_effect: 0.0,
            distance_heat_effect: 0.0,
        }
    }
}

/// The sun's season at one moment of the year.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Season {
    /// Years since year 0 began: the year's number plus its phase.
    pub years: f64,
    /// Where in the tilt cycle, `[0, 1)`: 0 tilt midsummer, 1/2 midwinter.
    pub tilt_phase: f64,
    /// Where in the orbit, `[0, 1)`: 0 nearest the sun, 1/2 farthest.
    pub distance_phase: f64,
    /// The share of the day the sun is up.
    pub daylight: f64,
    /// The sun's height at noon, degrees.
    pub noon_elevation_deg: f64,
    /// The sun's apparent diameter, 1 = today's (the year's mean).
    pub size: f64,
    /// The sun's light, 1 = today's (the year's mean).
    pub brightness: f64,
}

const DAYLIGHT_MIN: f64 = 0.05;
const DAYLIGHT_MAX: f64 = 0.95;
const NOON_MIN_DEG: f64 = 1.0;
const NOON_MAX_DEG: f64 = 90.0;
/// The most eccentric orbit the model takes (the settings' ranges keep it below this).
const E_MAX: f64 = 0.9;

impl Season {
    /// Today's sun, no season: the day clock's own day length and noon height, size and
    /// brightness 1.
    pub fn today(day: &DayClock, years: f64) -> Season {
        Season {
            years,
            tilt_phase: 0.0,
            distance_phase: 0.0,
            daylight: day.daylight,
            noon_elevation_deg: day.noon_elevation_deg,
            size: 1.0,
            brightness: 1.0,
        }
    }

    /// `day` with this season's day length and noon height.
    pub fn clock(&self, day: &DayClock) -> DayClock {
        DayClock { daylight: self.daylight, noon_elevation_deg: self.noon_elevation_deg, ..*day }
    }

    /// The sun at `tick` on a cyclic day of this season: the day's phase is the clock's,
    /// sunrise and sunset sit this season's daylight either side of noon.
    pub fn sun(&self, day: &DayClock, tick: u64) -> Sun {
        self.sun_at_phase(day, day.cycle_phase(tick))
    }

    /// The sun at day `phase` (0 midnight, 1/2 noon) on a day of this season.
    pub fn sun_at_phase(&self, day: &DayClock, phase: f64) -> Sun {
        let clock = self.clock(day);
        let (rise, set) = clock.cycle_rise_set();
        Sun::at(&clock, phase, rise, set)
    }
}

impl YearSky {
    /// The orbit's eccentricity at the distance strength, kept below [`E_MAX`].
    pub fn eccentricity_now(&self) -> f64 {
        (self.distance_strength * self.eccentricity).clamp(0.0, E_MAX)
    }

    /// The orbit's turns a year: `1 − precession` (the orbit is the slower cycle).
    fn orbits_per_year(&self) -> f64 {
        1.0 - self.precession
    }

    /// The season at `years` (years since year 0 began) on `day`'s clock: the tilt phase is
    /// the year's own phase, the orbit's slips `precession` behind it a year.
    pub fn season_at(&self, day: &DayClock, years: f64) -> Season {
        let tilt_phase = years.rem_euclid(1.0);
        let distance_phase = (years * self.orbits_per_year()).rem_euclid(1.0);
        self.season_of(day, years, tilt_phase, distance_phase)
    }

    /// The years (from `from` on, within a year) at which the tilt cycle stands at
    /// `tilt_phase`: the moment of a year that is that year's tilt midsummer (0), autumn
    /// (1/4), midwinter (1/2) or spring (3/4). The tilt cycle is the counted year, so this
    /// is the year's number plus `tilt_phase`.
    pub fn when_tilt(&self, from: f64, tilt_phase: f64) -> f64 {
        (from - tilt_phase).ceil() + tilt_phase
    }

    /// The years (from `from` on, within one orbit) at which the orbit stands at
    /// `distance_phase`: 0 the sun's nearest, 1/2 its farthest.
    pub fn when_distance(&self, from: f64, distance_phase: f64) -> f64 {
        let k = self.orbits_per_year();
        ((from * k - distance_phase).ceil() + distance_phase) / k
    }

    /// The season with its two phases given (whatever the clock says): for pictures of a
    /// pairing the precession brings round only some years.
    pub fn season_of(&self, day: &DayClock, years: f64, tilt_phase: f64, distance_phase: f64) -> Season {
        let tau = core::f64::consts::TAU;
        let tilt = self.tilt_strength * (tau * tilt_phase).cos();
        // The clamps bound the swing only: the clock's own day is always inside them, so with
        // no tilt the season is the clock's day exactly, whatever the clock holds.
        let daylight = (day.daylight + tilt * self.tilt_daylight_swing)
            .clamp(DAYLIGHT_MIN.min(day.daylight), DAYLIGHT_MAX.max(day.daylight));
        let noon = (day.noon_elevation_deg + tilt * self.tilt_noon_swing_deg)
            .clamp(NOON_MIN_DEG.min(day.noon_elevation_deg), NOON_MAX_DEG.max(day.noon_elevation_deg));
        let e = self.eccentricity_now();
        let r = 1.0 - e * (tau * distance_phase).cos();
        let k = 1.0 - e * e;
        Season {
            years,
            tilt_phase,
            distance_phase,
            daylight,
            noon_elevation_deg: noon,
            size: k.sqrt() / r,
            brightness: k * k.sqrt() / (r * r),
        }
    }

    /// The season at a moment of the year.
    pub fn season(&self, day: &DayClock, at: Year) -> Season {
        self.season_at(day, at.number as f64 + at.phase)
    }

    /// What the simulation's readers see of `season`: `life_effect` of the way from today's
    /// day length and noon height to the season's, and `distance_light_effect` of the way
    /// from today's size and light to the season's (each exactly today's at 0). Its
    /// brightness is the plant light's share ([`YearSky::light`]).
    pub fn for_life(&self, day: &DayClock, season: &Season) -> Season {
        let (l, d) = (self.life_effect, self.distance_light_effect);
        Season {
            daylight: mix(day.daylight, season.daylight, l),
            noon_elevation_deg: mix(day.noon_elevation_deg, season.noon_elevation_deg, l),
            size: mix(1.0, season.size, d),
            brightness: mix(1.0, season.brightness, d),
            ..*season
        }
    }

    /// The plant light `season` brings, a share of today's: `1 + distance_light_effect ·
    /// (brightness − 1)`, exactly 1 at a strength of 0.
    pub fn light(&self, season: &Season) -> f64 {
        mix(1.0, season.brightness, self.distance_light_effect).max(0.0)
    }

    /// The drying `season` brings, a share of today's rate: `1 + distance_heat_effect ·
    /// (brightness − 1)`, exactly 1 at a strength of 0.
    pub fn heat(&self, season: &Season) -> f64 {
        mix(1.0, season.brightness, self.distance_heat_effect).max(0.0)
    }
}

/// `k` of the way from `today` to `s`: exactly `today` at 0 and `s` at 1.
fn mix(today: f64, s: f64, k: f64) -> f64 {
    if k == 0.0 {
        today
    } else if k == 1.0 {
        s
    } else {
        today + k * (s - today)
    }
}

/// The sun now, twice: what the simulation's readers live by (the life effect's share of
/// the season) and what is drawn (the whole season), with the season itself. Only a cyclic
/// day clock has a season; a `local` clock keeps its date's own, a clock that is off its
/// fixed picture, and both suns are then today's. `hold` fixes the moment of the year (the
/// capture switch); the day's phase still follows `tick`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Suns {
    pub life: Sun,
    pub drawn: Sun,
    /// The drawn season (its size and brightness are the drawn sun's); `None` with no
    /// season (not a cyclic clock, or no year).
    pub season: Option<Season>,
    /// What the readers see of it.
    pub life_season: Option<Season>,
    /// The plant light the near sun brings, a share of today's ([`YearSky::light`]); 1 with
    /// no season.
    pub light: f64,
    /// The drying the near sun brings, a share of today's rate ([`YearSky::heat`]); 1 with
    /// no season.
    pub heat: f64,
}

/// [`Suns`] for `config` at `tick`.
pub fn suns(config: &crate::Config, tick: u64, wall_s: Option<f64>, hold: Option<Year>) -> Suns {
    let day = &config.day;
    let today = day.sun(tick, wall_s);
    let year = match day.mode {
        DayMode::Cycle => hold.or_else(|| config.climate.year(day, tick)),
        DayMode::Local | DayMode::Off => None,
    };
    let Some(at) = year else {
        return Suns { life: today, drawn: today, season: None, life_season: None, light: 1.0, heat: 1.0 };
    };
    let season = config.year.season(day, at);
    let life_season = config.year.for_life(day, &season);
    let life = if config.year.life_effect == 0.0 { today } else { life_season.sun(day, tick) };
    Suns {
        life,
        drawn: season.sun(day, tick),
        season: Some(season),
        life_season: Some(life_season),
        light: config.year.light(&season),
        heat: config.year.heat(&season),
    }
}

#[cfg(test)]
#[path = "year_tests.rs"]
mod tests;
