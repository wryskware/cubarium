//! The weather and the time of day as the voxel renderer draws them (package WX2,
//! `design/handoffs/voxel-weather-2026-09-24.md`). **Interim look**: every colour below is
//! the palette's (`crates/cubarium/src/voxel/present.rs` and the species colours), and
//! every gain and time constant is a placeholder for Wrysk to judge from GIFs.
//!
//! Three steps, all on the CPU and all cheap:
//!
//! 1. [`Weather`]: what the simulation says (the renderer's copy of
//!    `cubarium_voxel::weather::WeatherView`; this crate depends on no world crate).
//! 2. [`WeatherEase`]: that, eased on the every-frame clock, so **nothing pops**: a new
//!    world, a front or a rain mode moves the picture over seconds, never between frames.
//! 3. [`look`]: the eased weather turned into what the shader reads: the sky's gradient
//!    and its dawn/dusk band, the ambient and sun light, the clouds' colours, the flat
//!    tier's tint. At a clear noon it is exactly today's picture: the palette's sky, haze
//!    and ambient, the configured sun, and a flat tint of one.
//!
//! The sun arcs through the front hemisphere (it must: a sun behind the scene leaves
//! every drawn front face in self-shadow). At noon it is the configured `[light] sun`; it
//! rises far to the left ([`AZ_RISE`]) and sets to the front right ([`AZ_SET`]), so the
//! long shadows of dawn fall right and those of dusk fall back and left. At night a weak
//! cool moon takes the sun's slot, half a day behind it.

use crate::voxel::VoxelParams;

pub mod real_light;
pub use real_light::{LightModel, RealLight};

/// What is falling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rain {
    #[default]
    Clear,
    Drizzle,
    Shower,
    Downpour,
}

/// The most recent lightning strike (`cubarium_voxel::weather::Strike`), placed for
/// drawing: when it struck on the frame clock, and the struck column with its top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strike {
    /// Sim seconds when it struck (the view's tick over the tick rate).
    pub at_s: f64,
    pub x: u32,
    pub z: u32,
    /// The struck column's highest solid voxel (the sink looks it up).
    pub y: u32,
    pub seed: u32,
}

/// The weather to draw: `cubarium_voxel::weather::WeatherView`'s drawn fields, with the
/// same meanings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weather {
    pub rain: Rain,
    pub rain_m_per_s: f32,
    pub fog: f32,
    pub cloud_cover: f32,
    /// 0 midnight, 0.5 noon, wrapping.
    pub day_phase: f32,
    pub daylight: f32,
    /// Radians; negative below the horizon.
    pub sun_elevation: f32,
    /// YEAR-SUN: the drawn day's noon height, radians ([`NOON_ELEVATION_DEG`] without a
    /// season), and the sun's apparent size and light (1: today's, the year's mean).
    pub noon_elevation: f32,
    pub sun_size: f32,
    pub sun_brightness: f32,
    pub last_strike: Option<Strike>,
}

impl Weather {
    /// A clear noon: today's picture.
    pub const CLEAR_NOON: Weather = Weather {
        rain: Rain::Clear,
        rain_m_per_s: 0.0,
        fog: 0.0,
        cloud_cover: 0.0,
        day_phase: 0.5,
        daylight: 1.0,
        sun_elevation: core::f32::consts::FRAC_PI_2,
        noon_elevation: NOON_ELEVATION_DEG * core::f32::consts::PI / 180.0,
        sun_size: 1.0,
        sun_brightness: 1.0,
        last_strike: None,
    };
}

impl Default for Weather {
    fn default() -> Weather {
        Weather::CLEAR_NOON
    }
}

// --- easing ------------------------------------------------------------------------------

/// Seconds of sim time for the day's own quantities (phase, daylight, the sun) to close
/// most of a jump: they move continuously in the simulation, so this only smooths a
/// discontinuity (a new world, a clock mode change).
pub const SKY_TAU_S: f32 = 0.5;
/// Seconds for cloud cover to follow the view: clouds build and clear over a minute.
pub const CLOUD_TAU_S: f32 = 12.0;
/// Seconds for the storm's darkening to follow a downpour's start and end.
pub const STORM_TAU_S: f32 = 8.0;
/// How far clouds drift, voxels a second of sim time (along +x, round the ring).
pub const CLOUD_DRIFT: f64 = 0.35;
/// The shader's twinkle clock wraps at this many seconds; every twinkle has a whole
/// number of periods in it, so the wrap is invisible. The rain runs on it too.
pub const TWINKLE_WRAP_S: f64 = 3600.0;
/// Seconds for a rain mode to fade in or out (checkpoint 2): a shower comes in over a few
/// seconds, and one mode cross-fades into the next.
pub const RAIN_TAU_S: f32 = 2.5;
/// Seconds for the rain's haze (its veil over the depth of the scene) to follow the rain
/// (FOG-MOTION): far slower than the streaks, so the veil gathers and thins as weather
/// does, over about a minute, instead of switching in with the mode. At night it is most
/// of what a drizzle shows (a pale veil over the dark scene and sky), and at
/// [`RAIN_TAU_S`] it came and went in a couple of seconds.
pub const RAIN_HAZE_TAU_S: f32 = 20.0;
/// Seconds for the fog to follow the view. The model moves fog over minutes; this only
/// smooths a jump (a new world, a preview).
pub const FOG_TAU_S: f32 = 3.0;
/// The weather model's reference rain rate, m/s (a shower; `water::shower`'s R₀).
pub const R0: f32 = 3.5e-5;

// --- lightning ------------------------------------------------------------------------------

/// A stroke's rise to its peak, seconds: the one fast attack in the weather.
pub const STROKE_ATTACK_S: f64 = 0.025;
/// The fill flash's decay (e-folding), seconds: about 8 % left after 200 ms, 2 % after 300.
pub const FLASH_DECAY_S: f64 = 0.08;
/// The bolt's own decay, a little longer than the fill's: it lingers as an afterimage.
pub const BOLT_DECAY_S: f64 = 0.13;
/// The re-strokes' strengths as shares of the first stroke's.
pub const RESTROKE: [f32; 2] = [0.6, 0.38];
/// Every stroke comes at least this long after the one before: at most three flashes (the
/// stroke and two re-strokes) in any second.
pub const STROKE_GAP_S: f64 = 0.34;
/// How strong a flash is at its peak: the fill light it adds, as a share of the day's
/// ambient (a moderate peak: the storm-dark world lifts to about a bright day, not white).
pub const FLASH_FILL: f32 = 0.75;
/// The flat tier's flash: how far its tint lifts at the peak.
pub const FLAT_FLASH: f32 = 0.55;

/// The light of a strike `age` seconds after it struck: the fill flash (0..1) and the
/// bolt's brightness (0..1). The first stroke, then one or two re-strokes (by `seed`), each
/// a fast attack and a smooth exponential decay, never closer than [`STROKE_GAP_S`]. Zero
/// before the strike and once it has faded.
pub fn strike_light(age: f64, seed: u32) -> (f32, f32) {
    if !(0.0..4.0).contains(&age) {
        return (0.0, 0.0);
    }
    let r = |k: u32| f64::from((seed >> (8 * k)) & 0xFF) / 255.0;
    let restrokes = 1 + (seed & 1) as usize;
    let mut at = [0.0f64; 3];
    let mut amp = [1.0f32, 0.0, 0.0];
    for k in 0..restrokes {
        at[k + 1] = at[k] + STROKE_GAP_S + 0.14 * r(k as u32 + 1);
        amp[k + 1] = RESTROKE[k];
    }
    let (mut flash, mut bolt) = (0.0f64, 0.0f64);
    for k in 0..=restrokes {
        let t = age - at[k];
        if t < 0.0 {
            continue;
        }
        let rise = (t / STROKE_ATTACK_S).min(1.0);
        let rise = rise * rise * (3.0 - 2.0 * rise);
        let past = (t - STROKE_ATTACK_S).max(0.0);
        let a = f64::from(amp[k]) * rise;
        flash += a * (-past / FLASH_DECAY_S).exp();
        bolt += a * (-past / BOLT_DECAY_S).exp();
    }
    // Below a few thousandths a flash is gone: say so, so the sky stops animating.
    let cut = |v: f64| if v < 0.004 { 0.0 } else { v.min(1.0) as f32 };
    (cut(flash), cut(bolt))
}

/// The weather as drawn this frame: every quantity eased toward the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eased {
    pub day_phase: f32,
    pub daylight: f32,
    pub sun_elevation: f32,
    /// YEAR-SUN ([`Weather::noon_elevation`], [`Weather::sun_size`],
    /// [`Weather::sun_brightness`]).
    pub noon_elevation: f32,
    pub sun_size: f32,
    pub sun_brightness: f32,
    pub cloud_cover: f32,
    /// 1 through a downpour, 0 outside one.
    pub storm: f32,
    /// How far the clouds have drifted, voxels, wrapped at the ring's width.
    pub drift: f32,
    /// Sim seconds, wrapped at [`TWINKLE_WRAP_S`].
    pub seconds: f32,
    /// How much of each rain mode is falling (drizzle, shower, downpour), each 0..1,
    /// fading over [`RAIN_TAU_S`]: a change of mode cross-fades.
    pub rain: [f32; 3],
    /// The rain rate, m/s, eased as the modes are.
    pub rain_rate: f32,
    /// How much of each rain mode's haze hangs in the air (drizzle, shower, downpour),
    /// each 0..1, following the modes over [`RAIN_HAZE_TAU_S`].
    pub haze: [f32; 3],
    /// Ground fog, 0..1.
    pub fog: f32,
    /// The most recent strike's fill flash and bolt ([`strike_light`]), and the strike.
    pub flash: f32,
    pub bolt: f32,
    pub strike: Option<Strike>,
}

impl Eased {
    /// Nothing falling, no fog, no strike.
    pub const DRY: Eased = Eased {
        day_phase: 0.5,
        daylight: 1.0,
        sun_elevation: core::f32::consts::FRAC_PI_2,
        noon_elevation: NOON_ELEVATION_DEG * core::f32::consts::PI / 180.0,
        sun_size: 1.0,
        sun_brightness: 1.0,
        cloud_cover: 0.0,
        storm: 0.0,
        drift: 0.0,
        seconds: 0.0,
        rain: [0.0; 3],
        rain_rate: 0.0,
        haze: [0.0; 3],
        fog: 0.0,
        flash: 0.0,
        bolt: 0.0,
        strike: None,
    };
}

/// Follows a [`Weather`] on the frame clock.
#[derive(Clone, Debug, Default)]
pub struct WeatherEase {
    state: Option<Eased>,
    drift: f64,
    seconds: f64,
}

fn ease(from: f32, to: f32, dt: f32, tau: f32) -> f32 {
    if dt <= 0.0 {
        return from;
    }
    from + (to - from) * (1.0 - (-dt / tau).exp())
}

impl WeatherEase {
    /// Move `dt` seconds of sim time toward `target` and return the eased weather. The
    /// first call takes the target as it is (nothing to ease from). `width` is the ring's
    /// width in voxels, where the cloud drift wraps; `now_s` is the frame's sim time in
    /// seconds, unwrapped, which the lightning's flash is timed against.
    pub fn advance(&mut self, target: &Weather, dt: f32, width: u32, now_s: f64) -> Eased {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let storm = if target.rain == Rain::Downpour {
            1.0
        } else {
            0.0
        };
        let modes = match target.rain {
            Rain::Clear => [0.0; 3],
            Rain::Drizzle => [1.0, 0.0, 0.0],
            Rain::Shower => [0.0, 1.0, 0.0],
            Rain::Downpour => [0.0, 0.0, 1.0],
        };
        let rate = if target.rain == Rain::Clear {
            0.0
        } else {
            target.rain_m_per_s.max(0.0)
        };
        let (flash, bolt) = match target.last_strike {
            Some(s) => strike_light(now_s - s.at_s, s.seed),
            None => (0.0, 0.0),
        };
        self.seconds = (self.seconds + f64::from(dt)).rem_euclid(TWINKLE_WRAP_S);
        self.drift = (self.drift + f64::from(dt) * CLOUD_DRIFT).rem_euclid(f64::from(width.max(1)));
        let next = match self.state {
            None => Eased {
                day_phase: target.day_phase.rem_euclid(1.0),
                daylight: target.daylight,
                sun_elevation: target.sun_elevation,
                noon_elevation: target.noon_elevation,
                sun_size: target.sun_size,
                sun_brightness: target.sun_brightness,
                cloud_cover: target.cloud_cover,
                storm,
                drift: 0.0,
                seconds: 0.0,
                rain: modes,
                rain_rate: rate,
                haze: modes,
                fog: target.fog.clamp(0.0, 1.0),
                flash,
                bolt,
                strike: target.last_strike,
            },
            Some(s) => {
                // The phase wraps: ease along the shorter way round.
                let d = (target.day_phase - s.day_phase + 0.5).rem_euclid(1.0) - 0.5;
                Eased {
                    day_phase: (s.day_phase + ease(0.0, d, dt, SKY_TAU_S)).rem_euclid(1.0),
                    daylight: ease(s.daylight, target.daylight, dt, SKY_TAU_S),
                    sun_elevation: ease(s.sun_elevation, target.sun_elevation, dt, SKY_TAU_S),
                    noon_elevation: ease(s.noon_elevation, target.noon_elevation, dt, SKY_TAU_S),
                    sun_size: ease(s.sun_size, target.sun_size, dt, SKY_TAU_S),
                    sun_brightness: ease(s.sun_brightness, target.sun_brightness, dt, SKY_TAU_S),
                    cloud_cover: ease(s.cloud_cover, target.cloud_cover, dt, CLOUD_TAU_S),
                    storm: ease(s.storm, storm, dt, STORM_TAU_S),
                    drift: 0.0,
                    seconds: 0.0,
                    rain: [0, 1, 2].map(|i| {
                        let r = ease(s.rain[i], modes[i], dt, RAIN_TAU_S);
                        // The tail of an exponential is invisible: end it.
                        if modes[i] == 0.0 && r < 1e-3 { 0.0 } else { r }
                    }),
                    rain_rate: {
                        let r = ease(s.rain_rate, rate, dt, RAIN_TAU_S);
                        if rate == 0.0 && r < 1e-3 * R0 { 0.0 } else { r }
                    },
                    haze: [0, 1, 2].map(|i| {
                        let h = ease(s.haze[i], modes[i], dt, RAIN_HAZE_TAU_S);
                        if modes[i] == 0.0 && h < 1e-3 { 0.0 } else { h }
                    }),
                    fog: {
                        let f = ease(s.fog, target.fog.clamp(0.0, 1.0), dt, FOG_TAU_S);
                        if target.fog <= 0.0 && f < 1e-3 {
                            0.0
                        } else {
                            f
                        }
                    },
                    flash,
                    bolt,
                    strike: target.last_strike,
                }
            }
        };
        let next = Eased {
            drift: self.drift as f32,
            seconds: self.seconds as f32,
            ..next
        };
        self.state = Some(next);
        next
    }

    /// The eased weather as of the last [`WeatherEase::advance`], if there was one.
    pub fn current(&self) -> Option<Eased> {
        self.state
    }
}

// --- the look ------------------------------------------------------------------------------

/// The sun's elevation at noon in the day clock (`[world.day]`: the sine peaks at 70°).
/// The drawn sun reaches the configured `[light] sun`'s own elevation there.
pub const NOON_ELEVATION_DEG: f32 = 70.0;
/// Where the sun rises and sets, degrees of azimuth from straight toward the camera,
/// positive to the right. Both in the front hemisphere.
pub const AZ_RISE_DEG: f32 = -80.0;
pub const AZ_SET_DEG: f32 = 60.0;
/// The share of the day (either side of noon) over which the sun swings from its noon
/// azimuth to its rising or setting one.
pub const AZ_SWING: f32 = 0.3;
/// The sun's (and the moon's) strength fades in over this much of its height above the
/// horizon, degrees. DUSK-SHADOWS (Wrysk, 2026-12-07): no floor on the light's height: its
/// direction is the drawn sun's own right down to the horizon, so the shadows lengthen with
/// the setting sun and lose their contrast with its light; once it is down there is none.
pub const SUN_FADE_DEG: f32 = 6.0;
/// YEAR-SUN: the drawn sun's disc, its angular radius at the year's mean size, degrees
/// (a red dwarf close by: several times our sun's 0.27°), times `[light] sun_disc`'s gain
/// for its light. The disc is drawn at the sun's own height on the drawn path (no shadow
/// floor), so it sets on the horizon.
pub const SUN_DISC_DEG: f32 = 2.0;
/// The highest the drawn sun stands, degrees.
pub const SUN_TOP_DEG: f32 = 89.0;
/// The moon's strength as a share of the sun's.
pub const MOON: f32 = 0.3;
/// The ambient light at night as a share of the day's.
pub const NIGHT_AMBIENT: f32 = 0.34;
/// The night sky's zenith and horizon as shares of the day's.
pub const NIGHT_SKY: f32 = 0.5;
pub const NIGHT_HORIZON: f32 = 0.45;
/// How far haze darkens at night (a share of the day's haze colour).
pub const NIGHT_HAZE: f32 = 0.35;
/// What the unlit water (falls, the lake's cut face, foam) keeps at night.
pub const NIGHT_UNLIT: f32 = 0.45;
/// The twilight band's brightness at its peak (sun on the horizon), linear light.
pub const BAND_GAIN: f32 = 0.6;
/// How wide the twilight is, degrees of sun elevation either side of the horizon.
pub const TWILIGHT_DEG: f32 = 12.0;
/// How much a full overcast dims the sun and the ambient.
pub const OVERCAST_SUN: f32 = 0.85;
pub const OVERCAST_AMBIENT: f32 = 0.15;
/// How far a sunlit texel leans toward the warm light when the sun is on the horizon.
pub const WARM_LEAN: f32 = 0.22;
/// How far a moonlit texel leans toward the moon's cool light.
pub const MOON_LEAN: f32 = 0.05;

/// The day sky's weight comes in as the sun climbs from here (degrees; the twilight band
/// has faded most of the way) ...
pub const DAY_SKY_FROM_DEG: f32 = 6.0;
/// ... and is whole from here.
pub const DAY_SKY_TO_DEG: f32 = 28.0;
/// How far a full overcast greys and dims the day sky, and how far a storm darkens it.
pub const OVERCAST_SKY_GREY: f32 = 0.4;
pub const OVERCAST_SKY_DIM: f32 = 0.25;
/// How far a storm turns the day sky to [`STORM_SLATE_SRGB`]: a downpour's sky is slate,
/// with no peach left in the cloud gaps (Fable, 2026-09-25, with Wrysk's checkpoint 2 look).
pub const STORM_SKY_SLATE: f32 = 0.85;
/// A storm's sky: a dark slate violet.
pub const STORM_SLATE_SRGB: u32 = 0x3A3454;
/// How far a storm turns the day clouds to its own: a grey-violet body over a dark slate
/// underside, so a downpour's sky reads heavy rather than a pale overcast.
pub const STORM_CLOUD: f32 = 0.8;
pub const STORM_CLOUD_SRGB: u32 = 0x6E6690;
pub const STORM_CLOUD_SHADE_SRGB: u32 = 0x2A2540;
/// How far a downpour dims the ambient light, on top of its cloud cover.
pub const STORM_AMBIENT: f32 = 0.3;

/// The rain rings' density on open water: `1 − e^(−RING_RATE · rate/R₀)`, so a shower
/// (R₀) has about the density W-2 chose (0.55 of the cells) and a downpour more.
pub const RING_RATE: f32 = 0.8;
/// The streaks: the palette's water surface this far toward its light (half white), their
/// light's floor at night (a share of the day's), and how much of a flash they catch.
pub const RAIN_LIGHT: f32 = 0.55;
pub const RAIN_FLOOR: f32 = 0.35;
pub const RAIN_FLASH: f32 = 0.5;
/// The fog: density a voxel of path at its floor when the view's fog is 1, how much of the
/// ambient and of the sun it sends back (lit by both, it glows at dawn), the flash's share,
/// and how much emitter glow it scatters (their halo in it).
pub const FOG_DENSITY: f32 = 0.1;
pub const FOG_AMBIENT: f32 = 0.3;
pub const FOG_SUN: f32 = 0.35;
pub const FOG_FLASH: f32 = 0.4;
pub const FOG_GLOW: f32 = 0.5;
/// The fog's own hue, which the ambient leans a third of the way to: a pale lavender.
pub const FOG_LAVENDER_SRGB: u32 = 0xC8B8F0;

/// How the ground fog moves (FOG-MOTION, `design/handoffs/fog-motion-2026-10-10.md`, a
/// trial for Wrysk to pick from video; `[light] fog_motion`). Every mode keeps the fog's
/// own drifting pattern (`voxel.frag`'s `fogNoise`); the speeds are voxels and seconds of
/// sim time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogMotion {
    pub mode: FogMode,
    /// Breathing: how far a bank's density swings either way, as a share of it (0..1).
    pub breath: f32,
    /// Breathing: seconds for a bank to swell, thin and swell again (nudged to a whole
    /// number of them in the weather clock's 3600 s wrap).
    pub breath_s: f32,
    /// Flowing: how fast the banks and the pattern in them drift along +x (the way the
    /// clouds drift and the plants' breeze runs), voxels a second, on top of the drift
    /// the pattern always has (nudged to a whole number of laps round the ring in 3600 s).
    pub flow: f32,
}

/// [`FogMotion::mode`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FogMode {
    /// The fog as it was (its fine pattern evolving and drifting with the clouds).
    Fixed,
    /// And each bank's density swells and thins slowly, every bank on its own phase.
    Breathing,
    /// And the banks drift along with the air.
    Flowing,
    /// Flowing, and less of a flat sheet (candidate d): the band's top billows with the
    /// fog's pattern and its density is taken at two depths along each ray. Wrysk's pick
    /// (2026-10-10), the default; the others stay as graphics settings.
    #[default]
    Deep,
}

impl FogMode {
    /// The shader's code for it (`fogM.x`).
    pub fn code(self) -> f32 {
        match self {
            FogMode::Fixed => 0.0,
            FogMode::Breathing => 1.0,
            FogMode::Flowing => 2.0,
            FogMode::Deep => 3.0,
        }
    }
}

/// `[light] fog_breath`, `fog_breath_s` and `fog_flow` by default (subtle first guesses
/// for Wrysk to tune from the video).
pub const FOG_BREATH_DEFAULT: f32 = 0.5;
pub const FOG_BREATH_S_DEFAULT: f32 = 40.0;
pub const FOG_FLOW_DEFAULT: f32 = 0.5;

impl Default for FogMotion {
    fn default() -> FogMotion {
        FogMotion {
            mode: FogMode::Deep,
            breath: FOG_BREATH_DEFAULT,
            breath_s: FOG_BREATH_S_DEFAULT,
            flow: FOG_FLOW_DEFAULT,
        }
    }
}

impl FogMotion {
    /// The shader's `fogM`: the mode, the breath's swing, its period, the flow.
    pub fn uniform(&self) -> [f32; 4] {
        [
            self.mode.code(),
            self.breath.clamp(0.0, 1.0),
            self.breath_s.max(1.0),
            self.flow.max(0.0),
        ]
    }
}

/// `[light] star_bloom` by default: how much of the brightest stars' light feeds the
/// bloom (0 skips it).
pub const STAR_BLOOM_DEFAULT: f32 = 0.15;

/// The lowest the ambient level goes (any night setting): the sun's (or the moon's) share
/// is sent to the shader over that level and the ambient colour times it, so a level of
/// exactly 0 would take the directional light with it. This far down the ambient itself is
/// far under one step of an 8-bit picture.
pub const AMBIENT_LEVEL_MIN: f32 = 1e-6;

/// **The night's light from the sky** (`[light] night_direct`, `night_direct_colour`,
/// `night_ambient`; NIGHT-LIGHT, 2026-12-05, knobs for the owner's previews of nights from
/// truly dark to a faint glow). The defaults are today's night. None of these touches the
/// glowing things (their texels, their light, their bloom), the stars or the sky's own
/// colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NightLight {
    /// The night's directional light (today a moon opposite the sun) as a share of the
    /// sun's strength: [`MOON`] by default, `0` for none. Its cool lean scales with it
    /// ([`MOON_LEAN`] at [`MOON`]).
    pub direct: f32,
    /// The hue a texel lit by it leans toward, linear light; `None` is today's (the
    /// palette's light a share toward white). A hue given here is used at the luminance of
    /// today's, so this changes its colour and not its strength.
    pub colour: Option<[f32; 3]>,
    /// The ambient light at night as a share of the day's: [`NIGHT_AMBIENT`] by default,
    /// `0` for none (the emitters' light still adds as it does today).
    pub ambient: f32,
}

impl Default for NightLight {
    fn default() -> NightLight {
        NightLight {
            direct: MOON,
            colour: None,
            ambient: NIGHT_AMBIENT,
        }
    }
}

/// The lit tier's daytime sky (WX2 checkpoint 1b, `[light] day_sky`): interim variants
/// for Wrysk to choose between. Every one reads as day by **value** (pale, high-key, the
/// horizon lightest) and parts from the violet-blue terrain by **hue**; none is a blue
/// sky (Wrysk, 2026-09-24: blue behind blue-violet terrain loses the ridge).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DaySky {
    /// Wrysk's pick (2026-09-25): a red dwarf's day. A coral-apricot horizon through a
    /// salmon-rose middle to a pale lilac zenith; dimmer and redder than the first
    /// apricot haze, the terrain's complement, kin to the sunsets.
    #[default]
    Warm,
    /// A pale electric mint horizon to an aqua-teal zenith.
    Mint,
    /// A near-white lavender haze: the ridge a darker silhouette against it.
    Lilac,
}

impl DaySky {
    /// Zenith, middle and horizon (sRGB).
    pub fn srgb(self) -> [u32; 3] {
        match self {
            DaySky::Warm => [0xCC_B0_D8, 0xE0_A8_A8, 0xF2_BC_96],
            DaySky::Mint => [0x55_C6_CE, 0x98_EC_E0, 0xD8_FF_F2],
            DaySky::Lilac => [0xC2_B6_EA, 0xDD_D4_F6, 0xF6_F1_FF],
        }
    }

    /// The clouds by day: their near-white body and their shadowed underside (sRGB).
    pub fn cloud_srgb(self) -> [u32; 2] {
        match self {
            DaySky::Warm => [0xF7_E0_D6, 0x7E_64_B4],
            DaySky::Mint => [0xF6_FF_FC, 0x84_78_C8],
            DaySky::Lilac => [0xFF_FF_FF, 0x86_72_C6],
        }
    }
}

/// Palette colours the weather adds (sRGB), all already in the game's palette.
pub const MAGENTA_SRGB: u32 = 0xFF2AFC;
pub const ORANGE_SRGB: u32 = 0xFF9B50;
pub const PURPLE_SRGB: u32 = 0x59206B;
pub const DEEP_BLUE_SRGB: u32 = 0x1E2798;
pub const BEDROCK_SRGB: u32 = 0x1A1038;

/// A low sun's light: the palette's orange a quarter of the way to its magenta.
fn warm_light() -> [f32; 3] {
    lerp3(srgb(ORANGE_SRGB), srgb(MAGENTA_SRGB), 0.25)
}

fn srgb(hex: u32) -> [f32; 3] {
    let ch = |s: u32| {
        let c = ((hex >> s) & 0xFF) as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    [ch(16), ch(8), ch(0)]
}

/// `a·(1−t) + b·t`: exactly `a` at 0 and exactly `b` at 1.
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] * (1.0 - t) + b[i] * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

fn scale3(a: [f32; 3], k: f32) -> [f32; 3] {
    a.map(|c| c * k)
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// `c` at unit luminance.
fn unit(c: [f32; 3]) -> [f32; 3] {
    let l = luma(c);
    if l > 0.0 { c.map(|k| k / l) } else { [1.0; 3] }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The unit direction toward a body at azimuth `az` (from straight toward the camera,
/// positive right) and elevation `el`, radians: x right, y up, z into the scene.
fn direction(az: f32, el: f32) -> [f32; 3] {
    [az.sin() * el.cos(), el.sin(), -az.cos() * el.cos()]
}

/// Everything the shader reads about the weather and the time of day.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The sky's zenith and horizon colours (linear): the palette's by day.
    pub sky: [f32; 3],
    pub sky_horizon: [f32; 3],
    /// The lit tier's haze colour.
    pub haze: [f32; 3],
    /// The ambient light's hue at unit luminance, and its level (1 by day).
    pub ambient: [f32; 3],
    pub ambient_level: f32,
    /// The unit direction toward the sun (or the moon), zero for none.
    pub sun: [f32; 3],
    /// The sun's share of the light, 0 to 1 at today's sun (1 at a clear noon); YEAR-SUN:
    /// times the season's brightness ([`Eased::sun_brightness`]).
    pub sun_strength: f32,
    /// YEAR-SUN: the sun's disc in the sky: the unit direction toward it and its angular
    /// radius (radians; 0: no disc), and its light (linear, before the palette's colours).
    pub sun_disc: [f32; 4],
    pub sun_disc_light: f32,
    /// CLOUD-VOXELS-LOOK: the sine of the sun's height in the day clock (negative under the
    /// horizon; what the day sky's share follows too). The light's direction, `sun`, is the
    /// drawn sun's (lower than this by the drawn path's scale) and the moon's at night: the clouds' sunset glow and
    /// dusk shade follow this instead.
    pub sun_height: f32,
    /// What a sunlit texel leans toward (`[light] sun_tint`): the palette's light by day,
    /// warm near the horizon, the moon's at night. The light itself stays the ambient's
    /// hue: its colour is this lean (a colour of its own in the walk costs occupancy).
    pub sun_lean: [f32; 3],
    /// How far a sunlit texel leans, times its N·L: the sun tint times the sun's strength,
    /// plus the low sun's warm lean over the sun's own height (so a top, whose N·L is that
    /// height, leans by the warm lean itself).
    pub sun_tint: f32,
    /// -1 when the sun is to the left, 1 to the right: which side the band leans to.
    pub sun_side: f32,
    /// How bright the stars are (0 by day).
    pub stars: f32,
    /// The twilight band: its strength, and its three colours from the top down.
    pub band: f32,
    pub band_colours: [[f32; 3]; 3],
    /// The clouds: cover, how stormy, drift (voxels), twinkle clock (seconds).
    pub cloud_cover: f32,
    pub storm: f32,
    pub drift: f32,
    pub seconds: f32,
    /// The clouds' body colour, their sunlit edge colour and how strong the edge is.
    pub cloud_body: [f32; 3],
    pub cloud_lit: [f32; 3],
    pub cloud_edge: f32,
    /// The flat tier's whole-picture tint (1 by day).
    pub tint: [f32; 3],
    /// What the lit tier's unlit water keeps (1 by day).
    pub unlit: f32,
    /// The lit tier's day sky ([`DaySky`]): how much of it shows (1 once the sun is well
    /// up, 0 at twilight and night), and its zenith, middle and horizon (linear, already
    /// greyed and dimmed by the cloud cover and the storm).
    pub day: f32,
    pub day_sky: [[f32; 3]; 3],
    /// The clouds by day: their body and their shadowed underside (linear).
    pub cloud_day: [f32; 3],
    pub cloud_shade: [f32; 3],
    /// How much of the brightest stars' light feeds the bloom (`[light] star_bloom`).
    pub star_bloom: f32,
    /// The rain (checkpoint 2): how much of each mode is falling (drizzle, shower,
    /// downpour), the rain rings' density on open water (0..1, from the rate), and the
    /// streaks' colour (linear: the palette's water surface toward its light, lit by the
    /// time of day and the flash).
    pub rain: [f32; 3],
    /// How much of each mode's haze hangs in the air ([`Eased::haze`]).
    pub rain_haze: [f32; 3],
    pub rings: f32,
    pub rain_colour: [f32; 3],
    /// Ground fog: its density a voxel of path at the fog's floor (0: none), the light it
    /// sends the camera (the ambient and the sun on it, linear), and how much of the
    /// emitters' glow it scatters.
    pub fog: f32,
    pub fog_colour: [f32; 3],
    pub fog_glow: f32,
    /// How much of the sun's light (`sun_lean` times `sun_strength`) the fog sends back.
    pub fog_sun: f32,
    /// Lightning: the fill flash (0..1) and its light (added to the ambient, linear), the
    /// bolt's brightness, and the strike it belongs to.
    pub flash: f32,
    pub flash_colour: [f32; 3],
    pub bolt: f32,
    pub strike: Option<Strike>,
    /// REAL-LIGHT ([`real_light`]): which light the lit tier draws with (`[light] model`, or
    /// a capture's override), the sun's (the moon's at night) direct light through the air
    /// and the sky's light (linear, before the exposure), and the exposure (the light's
    /// target here; the renderer eases it on the frame clock, [`real_light::adapt`]).
    pub light_model: LightModel,
    pub real_sun: [f32; 3],
    pub real_sky: [f32; 3],
    pub exposure: f32,
}

impl Look {
    /// Whether anything in the picture moves on its own from frame to frame (drifting
    /// clouds, twinkling stars, rain, drifting fog, a flash): the lit tier then redraws
    /// every frame.
    pub fn animated(&self) -> bool {
        self.cloud_cover > 1e-3
            || self.stars > 1e-3
            || self.rain.iter().any(|&r| r > 0.0)
            || self.rain_haze.iter().any(|&h| h > 0.0)
            || self.rings > 0.0
            || self.fog > 0.0
            || self.flash > 0.0
            || self.bolt > 0.0
    }

    /// The light the fog sends the camera where the sun reaches it: its ambient light and
    /// the sun's share, as the shader adds them without volumetric light.
    pub fn fog_light(&self) -> [f32; 3] {
        [0, 1, 2].map(|i| self.fog_colour[i] + self.fog_sun * self.sun_strength * self.sun_lean[i])
    }

    /// Whether `self` and `other` draw the same picture: equal, but for the drift and the
    /// twinkle clock when nothing in either sky moves on them.
    pub fn same_picture(&self, other: &Look) -> bool {
        if self.animated() || other.animated() {
            return self == other;
        }
        Look {
            drift: 0.0,
            seconds: 0.0,
            ..*self
        } == Look {
            drift: 0.0,
            seconds: 0.0,
            ..*other
        }
    }
}

/// The look of a clear noon: today's picture.
pub fn noon(p: &VoxelParams) -> Look {
    look(
        &WeatherEase::default().advance(&Weather::CLEAR_NOON, 0.0, p.width, 0.0),
        p,
    )
}

/// The drawn sun's azimuth at day `phase` (radians, from straight toward the camera,
/// positive to the right), for a noon azimuth `az0`: it swings from the rising azimuth to
/// noon's and on to the setting one over [`AZ_SWING`] either side of noon.
pub fn path_azimuth(az0: f32, phase: f32) -> f32 {
    let s = phase.rem_euclid(1.0) - 0.5;
    let u = (s.abs() / AZ_SWING).min(1.0);
    let end = if s < 0.0 { AZ_RISE_DEG } else { AZ_SET_DEG }.to_radians();
    lerp(az0, end, u)
}

/// The noon azimuth of a configured `[light] sun` (radians; 0 without a sun).
pub fn noon_azimuth(sun: [f32; 3]) -> f32 {
    if sun[1] > 0.0 { sun[0].atan2(-sun[2]) } else { 0.0 }
}

/// The picture's weather and time of day for `e`, over the palette and the `[light]`
/// knobs in `p`.
pub fn look(e: &Eased, p: &VoxelParams) -> Look {
    let dl = e.daylight.clamp(0.0, 1.0);
    let c = e.cloud_cover.clamp(0.0, 1.0);
    let el_deg = e.sun_elevation.to_degrees();

    // Twilight: a bell over the sun's crossing of the horizon, zero far from it (so a clear
    // noon is exactly the day's look).
    let tw = if el_deg.abs() < 4.0 * TWILIGHT_DEG {
        (-(el_deg / TWILIGHT_DEG).powi(2)).exp()
    } else {
        0.0
    };

    // --- the sun (or the moon) ---
    let len = (p.sun[0] * p.sun[0] + p.sun[1] * p.sun[1] + p.sun[2] * p.sun[2]).sqrt();
    let have_sun = len > 0.0 && p.sun[1] > 0.0;
    let noon_el = if have_sun {
        (p.sun[1] / len).asin()
    } else {
        0.0
    };
    let az0 = if have_sun {
        p.sun[0].atan2(-p.sun[2])
    } else {
        0.0
    };
    // YEAR-SUN: the drawn path's top follows the season's noon height (today's: the
    // configured sun's own height, never lower), so a tilt summer's sun climbs higher.
    let lift = e.noon_elevation / NOON_ELEVATION_DEG.to_radians();
    let top = if lift <= 1.0 + 1e-5 {
        noon_el
    } else {
        (noon_el * lift).min(SUN_TOP_DEG.to_radians()).max(noon_el)
    };
    let az_at = |phase: f32| -> f32 { path_azimuth(az0, phase) };
    let place = |phase: f32, el_view: f32| -> [f32; 3] {
        let s = phase.rem_euclid(1.0) - 0.5;
        let az = az_at(phase);
        let el = (el_view * noon_el / NOON_ELEVATION_DEG.to_radians())
            .min(top);
        if s == 0.0 && top <= noon_el && el_view * noon_el / NOON_ELEVATION_DEG.to_radians() >= noon_el {
            // Noon: the configured sun itself.
            return p.sun;
        }
        direction(az, el)
    };
    let fade = |deg: f32| smoothstep(0.0, SUN_FADE_DEG, deg);
    let clouded = 1.0 - OVERCAST_SUN * c.powf(1.5);

    let day_hue = p.ambient_colour;
    let indigo = lerp3(srgb(DEEP_BLUE_SRGB), srgb(PURPLE_SRGB), 0.35);
    let night_hue = unit(lerp3([1.0; 3], indigo, 0.75));
    let twilight_hue = unit(lerp3([1.0; 3], srgb(MAGENTA_SRGB), 0.45));
    let mut ambient = lerp3(night_hue, day_hue, dl);
    if tw > 0.0 {
        ambient = unit(lerp3(ambient, twilight_hue, 0.2 * tw));
    }

    // The extra lean: a low sun's warm light, the moon's cool one.
    let (sun, sun_strength, sun_lean, extra_lean) = if !have_sun {
        ([0.0; 3], 0.0, p.light, 0.0)
    } else if e.sun_elevation >= 0.0 {
        // Warm near the horizon, the palette's light high up.
        let warm = smoothstep(30.0, 2.0, el_deg);
        let lean = if warm > 0.0 {
            // Straight to the warm colour: halfway between cyan and orange is a grey.
            lerp3(p.light, warm_light(), (1.6 * warm).min(1.0))
        } else {
            p.light
        };
        let strength = fade(el_deg) * clouded * e.sun_brightness.max(0.0);
        (
            place(e.day_phase, e.sun_elevation),
            strength,
            lean,
            WARM_LEAN * warm * strength,
        )
    } else {
        let moon_el = -e.sun_elevation;
        let night = &p.night;
        let direct = night.direct.max(0.0);
        let fade_moon = fade(moon_el.to_degrees()) * clouded;
        let today = lerp3(p.light, [1.0; 3], 0.4);
        let lean = match night.colour {
            Some(c) if luma(c) > 0.0 => scale3(unit(c), luma(today)),
            _ => today,
        };
        (
            place(e.day_phase + 0.5, moon_el),
            direct * fade_moon,
            lean,
            MOON_LEAN * (direct / MOON) * fade_moon,
        )
    };
    // Which side the band leans to: the sun's own, above the horizon or under it, whatever
    // the moon's strength (the moon is on the other side, and a sun of no strength still set
    // where it set), so the lean moves smoothly through sunset and sunrise.
    let sun_side = if have_sun {
        place(e.day_phase, e.sun_elevation)[0].clamp(-1.0, 1.0)
    } else {
        0.0
    };
    // No strength, no sun: the walk skips the shadow march for a zero direction.
    let sun = if sun_strength > 0.0 { sun } else { [0.0; 3] };
    let sun_tint = if extra_lean > 0.0 {
        // Over the larger N·L of a top (the sun's height) and a front (its nearness to the
        // camera), so no face leans by more than the extra lean itself.
        (p.sun_tint * sun_strength + extra_lean / sun[1].max(-sun[2]).max(0.25)).min(1.0)
    } else {
        p.sun_tint * sun_strength
    };

    // YEAR-SUN: the disc, at the sun's own height on the drawn path (it sets on the horizon),
    // its size the season's; dimmed by cloud as the light is. None without a sun, with the
    // gain at zero, or once it is wholly below the horizon.
    let (sun_disc, sun_disc_light) = {
        let radius = SUN_DISC_DEG.to_radians() * e.sun_size.max(0.0);
        let el = (e.sun_elevation * noon_el / NOON_ELEVATION_DEG.to_radians()).min(top);
        if have_sun && p.sun_disc > 0.0 && radius > 0.0 && el > -radius {
            let d = direction(az_at(e.day_phase), el);
            ([d[0], d[1], d[2], radius], p.sun_disc * e.sun_brightness.max(0.0) * clouded)
        } else {
            ([0.0; 4], 0.0)
        }
    };

    let storm = e.storm.clamp(0.0, 1.0);
    let ambient_level = (lerp(p.night.ambient.max(0.0), 1.0, dl)
        * (1.0 - OVERCAST_AMBIENT * c)
        * (1.0 - STORM_AMBIENT * storm))
        .max(AMBIENT_LEVEL_MIN);

    // --- the sky ---
    let sky = lerp3(scale3(p.sky, NIGHT_SKY), p.sky, dl);
    let night_horizon = lerp3(
        scale3(p.sky_horizon, NIGHT_HORIZON),
        scale3(srgb(DEEP_BLUE_SRGB), 0.02),
        0.3,
    );
    let sky_horizon = lerp3(night_horizon, p.sky_horizon, dl);
    let mut haze = lerp3(scale3(p.haze_colour, NIGHT_HAZE), p.haze_colour, dl);
    if tw > 0.0 {
        haze = lerp3(haze, srgb(PURPLE_SRGB), 0.3 * tw);
    }
    let band = BAND_GAIN * tw * (1.0 - 0.75 * c);
    let band_colours = [srgb(PURPLE_SRGB), srgb(MAGENTA_SRGB), srgb(ORANGE_SRGB)];
    let stars = (1.0 - dl) * (1.0 - dl);

    // --- the clouds ---
    // By day a lifted haze, lit at the edges by the palette's light; at night a little
    // over the night horizon, edged by the moon; at twilight edged warm.
    let body_day = scale3(p.haze_colour, 2.2);
    let body_night = scale3(p.sky_horizon, 1.6);
    let cloud_body = lerp3(body_night, body_day, dl);
    let lit_day = scale3(p.light, 0.22);
    let lit_night = scale3(lerp3(p.light, [1.0; 3], 0.3), 0.025);
    let mut cloud_lit = lerp3(lit_night, lit_day, dl);
    if tw > 0.0 {
        let warm = lerp3(srgb(MAGENTA_SRGB), srgb(ORANGE_SRGB), 0.5);
        cloud_lit = lerp3(cloud_lit, scale3(warm, 0.3), tw);
    }
    let cloud_edge = lerp(0.6, 1.0, tw);

    // --- the flat tier's tint and the lit tier's unlit water ---
    let tint = [0, 1, 2].map(|i| ambient_level * ambient[i] / day_hue[i].max(1e-6));
    let tint = if dl >= 1.0 && tw == 0.0 && c == 0.0 && storm == 0.0 {
        [1.0; 3]
    } else {
        tint
    };
    // A flash lifts the flat tier's tint toward a cool white (nothing added without one, so
    // a clear noon's tint stays exactly one).
    let flash = e.flash.clamp(0.0, 1.0);
    let cool = unit(lerp3(day_hue, [1.0; 3], 0.6));
    let tint = if flash > 0.0 {
        [0, 1, 2].map(|i| tint[i] + FLAT_FLASH * flash * cool[i] / day_hue[i].max(1e-6))
    } else {
        tint
    };
    let unlit = lerp(NIGHT_UNLIT, 1.0, dl);

    // --- the lit tier's day sky ---
    // It comes in only once the twilight band has mostly gone, so dawn and dusk are
    // exactly checkpoint 1's; clouds grey and dim it, a storm darkens it.
    let day = if e.sun_elevation > 0.0 {
        smoothstep(DAY_SKY_FROM_DEG, DAY_SKY_TO_DEG, el_deg) * dl
    } else {
        0.0
    };
    let dim = 1.0 - OVERCAST_SKY_DIM * c;
    let slate = srgb(STORM_SLATE_SRGB);
    // `[light] day_sky_brightness` scales the chosen look, hues kept.
    let bright = p.day_sky_brightness.max(0.0);
    let day_sky = p.day_sky.srgb().map(|h| {
        let k = scale3(srgb(h), bright);
        let grey = [luma(k); 3];
        lerp3(
            scale3(lerp3(k, grey, OVERCAST_SKY_GREY * c), dim),
            slate,
            STORM_SKY_SLATE * storm,
        )
    });
    let [cloud_day, cloud_shade] = p.day_sky.cloud_srgb().map(|h| scale3(srgb(h), bright));
    let cloud_day = lerp3(cloud_day, srgb(STORM_CLOUD_SRGB), STORM_CLOUD * storm);
    let cloud_shade = lerp3(
        cloud_shade,
        srgb(STORM_CLOUD_SHADE_SRGB),
        STORM_CLOUD * storm,
    );

    // --- rain, fog, lightning (checkpoint 2) ---
    let flash_colour = scale3(cool, FLASH_FILL * flash);
    let rain = e.rain.map(|r| r.clamp(0.0, 1.0));
    let rate = e.rain_rate.max(0.0) / R0;
    let rings = if rate > 0.0 {
        1.0 - (-RING_RATE * rate).exp()
    } else {
        0.0
    };
    // The streaks catch the light of the sky: brighter by day, never gone at night. By day
    // the palette's water surface toward its light; at night the ambient's own lavender
    // indigo at the same brightness, since the water's cyan laid a teal veil over a dark sky.
    let rain_colour = {
        let day_rain = lerp3(p.water_surface, lerp3(p.light, [1.0; 3], 0.5), RAIN_LIGHT);
        let night_hue = unit(lerp3(ambient, unit(srgb(FOG_LAVENDER_SRGB)), 0.5));
        // A storm leans it that way too, so a downpour's veil keeps the sky slate violet.
        let c = lerp3(
            scale3(night_hue, luma(day_rain)),
            day_rain,
            dl * (1.0 - 0.6 * storm),
        );
        let lit = RAIN_FLOOR + (1.0 - RAIN_FLOOR) * ambient_level;
        [0, 1, 2].map(|i| c[i] * lit + RAIN_FLASH * flash_colour[i])
    };
    // --- REAL-LIGHT: the sun's own light through the air, the sky's light, the exposure ---
    let real = &p.real;
    // Round 2: the winter lever by the tilt season's noon height (never the distance).
    let winter = real_light::winter_amount(real, e.noon_elevation);
    // The sun's light at the top of the air, and what the camera sees of it after the air
    // (white-balanced to the overhead sun); the moon's as round 1 (no balance, no lever).
    let (real_sun, lost) = if sun_strength > 0.0 && e.sun_elevation >= 0.0 {
        let top = scale3(real_light::sun_hue(real, winter), real.sun.max(0.0) * sun_strength);
        let seen = real_light::seen_through_air(top, real.air, sun[1], real.balance);
        let after = real_light::through_air(top, real.air, sun[1]);
        (seen, (luma(top) - luma(after)).max(0.0))
    } else if sun_strength > 0.0 {
        // The moon: the night light's own colour, or today's moon hue.
        let hue = match p.night.colour {
            Some(c) if luma(c) > 0.0 => unit(c),
            _ => unit(lerp3(p.light, [1.0; 3], 0.4)),
        };
        (real_light::through_air(scale3(hue, real.sun.max(0.0) * sun_strength), real.air, sun[1]), 0.0)
    } else {
        ([0.0; 3], 0.0)
    };
    // The sky's light: the hemisphere's mean colour as drawn (the base gradient, the day sky
    // over it as much as it shows), the sun's light the air scattered, and the lever by day.
    // At night `[light] night_ambient` scales it as it scales today's ambient, relative to its
    // default (so the default night is unchanged and 0 leaves no sky light at night).
    let real_sky = {
        let base = lerp3(sky, sky_horizon, 0.5);
        let day_mean = [0, 1, 2].map(|i| (day_sky[0][i] + day_sky[1][i] + day_sky[2][i]) / 3.0);
        let light = real_light::sky_light(real, lerp3(base, day_mean, day), lost, winter * dl);
        scale3(light, lerp(p.night.ambient.max(0.0) / NIGHT_AMBIENT, 1.0, dl))
    };
    let open = p.ambient_gain.max(0.0)
        * luma([0, 1, 2].map(|i| real_sky[i] + real_sun[i] * sun[1].max(0.0)));
    let exposure = real_light::exposure_target(real, open);

    let fog = e.fog.clamp(0.0, 1.0);
    // Lit by the ambient (its hue and level, a little toward the palette's lavender) and a
    // flash; the shader adds the sun in its own colour ([`FOG_SUN`] of `sun_lean` times its
    // strength, or of the sun in the air with volumetric light on), so it glows at dawn.
    let fog_colour = {
        let hue = unit(lerp3(ambient, unit(srgb(FOG_LAVENDER_SRGB)), 0.35));
        [0, 1, 2].map(|i| FOG_AMBIENT * ambient_level * hue[i] + FOG_FLASH * flash_colour[i])
    };

    Look {
        sky,
        sky_horizon,
        haze,
        ambient,
        ambient_level,
        sun,
        sun_strength,
        sun_disc,
        sun_disc_light,
        sun_height: e.sun_elevation.sin(),
        sun_lean,
        sun_tint,
        sun_side,
        stars,
        band,
        band_colours,
        cloud_cover: c,
        storm: e.storm.clamp(0.0, 1.0),
        drift: e.drift,
        seconds: e.seconds,
        cloud_body,
        cloud_lit,
        cloud_edge,
        tint,
        unlit,
        day,
        day_sky,
        cloud_day,
        cloud_shade,
        star_bloom: p.star_bloom.max(0.0),
        rain,
        rain_haze: e.haze.map(|h| h.clamp(0.0, 1.0)),
        rings,
        rain_colour,
        fog: FOG_DENSITY * fog,
        fog_colour,
        fog_glow: FOG_GLOW,
        fog_sun: FOG_SUN,
        flash,
        flash_colour,
        bolt: e.bolt.clamp(0.0, 1.0),
        strike: if e.bolt > 0.0 || flash > 0.0 {
            e.strike
        } else {
            None
        },
        light_model: real.model,
        real_sun,
        real_sky,
        exposure,
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod night_light_tests;
#[cfg(test)]
mod night_light_independent;
