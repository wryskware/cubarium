//! **REAL-LIGHT** (Wrysk, 2026-12-07, "do A"; `design/weather-and-year.md`, "How the season shows by day",
//! "Sunlight becomes real
//! light"): a surface's colour is its own (the palette colour is its albedo), lit by the sun
//! (the sun's colour times its strength times N·L times the shadow), plus the sky's soft light
//! (the sky's colour, with the ambient occlusion), plus the emitters' light. Built behind
//! `[light] model = "real"`; `"lean"` is today's light (a sunlit texel leaning toward a fixed
//! colour).
//!
//! The season shows mainly as the light's colour: the sun's light crosses more air when the
//! sun is low, which takes out more blue, so a low sun's light is redder and dimmer
//! ([`through_air`]). Distance changes the sun's brightness and size only, never its colour.
//! Every colour and strength here is a knob for Wrysk to pick from pictures.
//!
//! The sun, sky and moon light are **pre-exposed** ([`RealLight::exposure`]): multiplied by
//! the camera's exposure before the shader reads them, so the sky, the haze, the clouds and
//! the glowing things keep the colours they were drawn with whatever the exposure, and the
//! lit land is what the exposure brightens. The display step that follows ([`tone`], the
//! resolve's `toneMap`) maps the linear picture to the screen without clipping bright tops.

/// `[light] model`: which light the lit tier draws with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightModel {
    /// Today's light: a sunlit texel leans toward a fixed colour (`[light] sun_tint`), no N·L
    /// on the light, no exposure or tone step.
    Lean,
    /// REAL-LIGHT: albedo times (sun · N·L · shadow + sky · AO) plus the emitters' light, the
    /// sun's colour from its height, an exposure and a tone curve. The default (Wrysk, 2026-12-08).
    #[default]
    Real,
}

/// REAL-LIGHT's knobs (`[light] real_*`, `exposure_*`, `tone_*`). Interim numbers: Wrysk picks
/// the colours and strengths from pictures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RealLight {
    pub model: LightModel,
    /// The sun's colour before it enters the air (linear; used at unit luminance).
    pub sun_colour: [f32; 3],
    /// How much of each channel (r, g, b) one air mass takes out (the optical depth of the
    /// air straight up): the sun's light through `m` air masses keeps `exp(-air · m)`.
    pub air: [f32; 3],
    /// How far the camera's white balance takes out the colour one air mass gives the sun
    /// (round 2, Wrysk 2026-12-07, "The noon sun is near-white"): 1, a sun straight overhead
    /// shows in `sun_colour` itself and only the extra air of a lower sun reddens it
    /// ([`seen_through_air`]); 0, the overhead air's own tint shows too.
    pub balance: f32,
    /// The sun's light at the top of the air, overhead, at the season's unit brightness.
    pub sun: f32,
    /// The sky's light: the sky's colour (as drawn, the hemisphere's mean) times this.
    pub sky: f32,
    /// The share of the sun's light the air takes out of its beam that comes back as the
    /// sky's light, in the sky's hue ([`sky_light`]): the lower the sun, the more air it
    /// crosses, so the sky's share of the light rises as it sinks and the shade at dusk
    /// keeps a soft light. The sun's only (the moon's adds none).
    pub sky_scatter: f32,
    /// The winter lever (round 2, Wrysk 2026-12-07, "sure do A"), a stylised tint on the
    /// tilt season's low sun: at full midwinter ([`winter_amount`] 1) the sun's colour
    /// before the air moves this far toward `winter_sun`, and the sky's light this far
    /// toward `winter_sky` and up by `winter_sky_gain`. 0 is the physics alone.
    pub winter: f32,
    /// The degrees the noon sun stands under the year's mean noon ([`NOON_ELEVATION_DEG`])
    /// at full midwinter: the tilt season's noon swing. The lever grows from nothing at
    /// the equinox (the mean noon) to full here, and is nothing all summer.
    pub winter_span_deg: f32,
    /// The winter sun's colour (linear, used at unit luminance): deep red.
    pub winter_sun: [f32; 3],
    /// The winter sky light's colour (linear, used at unit luminance): violet.
    pub winter_sky: [f32; 3],
    /// How much brighter the sky's light is at full lever and full midwinter (1: twice).
    pub winter_sky_gain: f32,
    /// The exposure: how bright open flat ground is drawn (white albedo, linear) when the
    /// exposure fully adapts to the light on it.
    pub key: f32,
    /// How much of the way the exposure adapts to the light: 1 every hour and season is
    /// drawn at the key, 0 a fixed exposure of 1 (the light's own brightness shows).
    pub adapt: f32,
    /// The exposure's range.
    pub exposure_min: f32,
    pub exposure_max: f32,
    /// Seconds (the frame clock) the exposure takes to move a factor e closer to a new light.
    pub adapt_s: f32,
    /// The tone curve: linear values under this are shown as they are; above it they bend
    /// smoothly toward white instead of clipping.
    pub tone_start: f32,
    /// How far a bent (bright) colour desaturates toward white, 0..1.
    pub tone_desaturate: f32,
}

impl Default for RealLight {
    fn default() -> RealLight {
        RealLight {
            model: LightModel::Real,
            // Near-white, a little warm: the palette shows as painted at midday (round 2).
            sun_colour: crate::palette::srgb_linear(0xFF_F6_EC),
            air: [0.2, 0.45, 0.8],
            balance: 1.0,
            sun: 1.0,
            sky: 0.6,
            sky_scatter: 0.03,
            winter: 0.4,
            winter_span_deg: 20.0,
            winter_sun: crate::palette::srgb_linear(0xFF_50_30),
            winter_sky: crate::palette::srgb_linear(0x96_6E_FF),
            winter_sky_gain: 1.0,
            key: 1.6,
            adapt: 0.75,
            exposure_min: 0.25,
            exposure_max: 4.0,
            adapt_s: 2.0,
            tone_start: 0.76,
            tone_desaturate: 0.15,
        }
    }
}

/// The air masses a ray toward a body `sin_el` (the sine of its height) above the horizon
/// crosses, relative to straight up (Kasten and Young, 1989): 1 overhead, about 2 at 30
/// degrees, about 10 at 5 degrees, about 38 on the horizon. A body under the horizon is taken
/// at the horizon.
pub fn air_mass(sin_el: f32) -> f32 {
    let el = sin_el.clamp(0.0, 1.0).asin().to_degrees();
    1.0 / (sin_el.clamp(0.0, 1.0) + 0.505_72 * (el + 6.079_95).powf(-1.636_4))
}

/// `colour` (linear, any brightness) after crossing the air toward a body `sin_el` up: each
/// channel times `exp(-air · m)`, `m` the [`air_mass`]. So a lower sun's light is dimmer and,
/// with `air` larger for blue than red, redder.
pub fn through_air(colour: [f32; 3], air: [f32; 3], sin_el: f32) -> [f32; 3] {
    let m = air_mass(sin_el);
    [0, 1, 2].map(|i| colour[i] * (-air[i].max(0.0) * m).exp())
}

/// `colour` as the camera sees it after the air toward a body `sin_el` up, white-balanced
/// by `balance` air masses: each channel times `exp(-air · max(m − balance, 0))`. At a
/// balance of 1 a body straight overhead keeps its colour exactly and a lower one reddens
/// and dims by the extra air it crosses; at 0 this is [`through_air`].
pub fn seen_through_air(colour: [f32; 3], air: [f32; 3], sin_el: f32, balance: f32) -> [f32; 3] {
    let m = (air_mass(sin_el) - balance.max(0.0)).max(0.0);
    [0, 1, 2].map(|i| colour[i] * (-air[i].max(0.0) * m).exp())
}

/// How far into winter the tilt season stands, by the drawn day's noon height
/// (`noon_elevation`, radians): 0 at the year's mean noon ([`NOON_ELEVATION_DEG`], the
/// equinox) and all summer, rising to 1 when the noon sun stands `winter_span_deg` lower
/// (midwinter); times the lever ([`RealLight::winter`], 0..1). So the lever follows the
/// tilt, never the sun's distance.
pub fn winter_amount(r: &RealLight, noon_elevation: f32) -> f32 {
    let lever = r.winter.clamp(0.0, 1.0);
    if !(lever > 0.0) || !(r.winter_span_deg > 0.0) {
        return 0.0;
    }
    let drop = NOON_ELEVATION_DEG - noon_elevation.to_degrees();
    lever * (drop / r.winter_span_deg).clamp(0.0, 1.0)
}

/// The sun's colour before the air (unit luminance) at winter amount `w`
/// ([`winter_amount`]): `sun_colour` moved `w` of the way toward `winter_sun`.
pub fn sun_hue(r: &RealLight, w: f32) -> [f32; 3] {
    let w = w.clamp(0.0, 1.0);
    let (a, b) = (unit(r.sun_colour), unit(r.winter_sun));
    [0, 1, 2].map(|i| a[i] * (1.0 - w) + b[i] * w)
}

/// The sky's light (linear, before the exposure): the sky's colour as drawn (`drawn`, the
/// hemisphere's mean) times `sky`, its hue moved `w` of the way toward `winter_sky` and its
/// brightness up by `w · winter_sky_gain` (the winter lever, [`winter_amount`]); plus
/// `sky_scatter` of `lost` (the luminance the air took out of the sun's beam) in the drawn
/// sky's hue (white if the sky is drawn black).
pub fn sky_light(r: &RealLight, drawn: [f32; 3], lost: f32, w: f32) -> [f32; 3] {
    let w = w.clamp(0.0, 1.0);
    let base = drawn.map(|c| c * r.sky.max(0.0));
    let l = luma(base);
    let lit = if l > 0.0 {
        let (a, b) = (unit(base), unit(r.winter_sky));
        let k = l * (1.0 + w * r.winter_sky_gain.max(0.0));
        [0, 1, 2].map(|i| (a[i] * (1.0 - w) + b[i] * w) * k)
    } else {
        base
    };
    let scatter = r.sky_scatter.max(0.0) * lost.max(0.0);
    // A sky drawn black still scatters: white, then.
    let hue = unit(drawn);
    [0, 1, 2].map(|i| lit[i] + scatter * hue[i])
}

/// The exposure the light settles to: `(key / open)^adapt`, inside the range, where `open` is
/// the light on open flat ground (white albedo, linear, before the exposure). No light at all
/// takes the range's top.
pub fn exposure_target(r: &RealLight, open: f32) -> f32 {
    let (lo, hi) = (r.exposure_min.max(1e-4), r.exposure_max.max(r.exposure_min.max(1e-4)));
    if !(open > 0.0) {
        return hi;
    }
    (r.key.max(0.0) / open).powf(r.adapt.clamp(0.0, 1.0)).clamp(lo, hi)
}

/// `from` moved toward `to` over `dt` seconds with time constant `tau` (0 or less: at once).
pub fn adapt(from: f32, to: f32, dt: f32, tau: f32) -> f32 {
    if tau <= 0.0 || !(dt >= 0.0) {
        return to;
    }
    to + (from - to) * (-dt / tau).exp()
}

/// The resolve's tone curve (`rcore_post.wgsl`'s `toneMap`, the CPU's copy): the linear
/// picture to the display's 0..1. Colours whose brightest channel is under `start` are kept
/// as they are; above it the brightest channel bends toward 1 (never reaching it), the
/// colour scaled with it, and leans toward white by `desaturate` of what was taken off (the
/// Khronos PBR Neutral shoulder, without its toe).
pub fn tone(c: [f32; 3], start: f32, desaturate: f32) -> [f32; 3] {
    let start = start.clamp(0.0, 0.999);
    let peak = c[0].max(c[1]).max(c[2]);
    if peak <= start {
        return c;
    }
    let d = 1.0 - start;
    let new_peak = 1.0 - d * d / (peak + d - start);
    let s = new_peak / peak;
    let g = 1.0 - 1.0 / (desaturate.max(0.0) * (peak - new_peak) + 1.0);
    c.map(|k| k * s * (1.0 - g) + new_peak * g)
}

use super::{luma, unit, NOON_ELEVATION_DEG};

#[cfg(test)]
#[path = "real_light_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "real_light_indep_tests.rs"]
mod indep_tests;
