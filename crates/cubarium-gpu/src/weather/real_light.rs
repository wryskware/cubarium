//! **REAL-LIGHT** (Wrysk, 2026-12-07, "do A"; `design/direction.md`, "Sunlight becomes real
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
    #[default]
    Lean,
    /// REAL-LIGHT: albedo times (sun · N·L · shadow + sky · AO) plus the emitters' light, the
    /// sun's colour from its height, an exposure and a tone curve.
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
    /// The sun's light at the top of the air, overhead, at the season's unit brightness.
    pub sun: f32,
    /// The sky's light: the sky's colour (as drawn, the hemisphere's mean) times this.
    pub sky: f32,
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
            model: LightModel::Lean,
            // A red dwarf's light, about 3300 K, before the air.
            sun_colour: crate::palette::srgb_linear(0xFF_B8_7A),
            air: [0.2, 0.45, 0.8],
            sun: 1.0,
            sky: 0.6,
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

#[cfg(test)]
#[path = "real_light_tests.rs"]
mod tests;
