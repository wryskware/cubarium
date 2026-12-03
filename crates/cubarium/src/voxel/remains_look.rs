//! **REMAINS-DRAW: a dead body's drawing moves with its decay** (`[render.remains]`;
//! `design/direction.md`, "A dead body stays a body", 2026-12-03: "carcases can just be like
//! desaturated versions of the existing models or something like that which get more greyed
//! and washed out as they decay? maybe shrink too").
//!
//! Interim, until decayed bodies have models of their own. A dead body is drawn as its
//! lineage's own model lying on its side (REMAINS-MODEL, [`super::remains_model`];
//! `design/direction.md`, "Dead bodies are drawn as the animal's own model", 2026-12-03). Its
//! colours leave their saturation and are pulled toward one grey as the record's decay
//! fraction ([`cubarium_voxel_fauna::Remains::decay_fraction`]) goes from 0 (fresh: the living
//! model's colours exactly) to 1 (where an uneaten body ends), its glowing parts go dark
//! early, and optionally it shrinks too. Presentation only: no rule reads any of it.

use serde::{Deserialize, Serialize};

use crate::present::srgb_linear;

/// The decay fraction is drawn in this many even steps, so a body changes colour (and the
/// renderer's mark palette gains a style) at most this many times in its life. 32 steps of a
/// fade are not told apart by eye at the rate a body rots.
pub const FADE_LEVELS: f64 = 32.0;

/// `[render.remains]`: how a dead body's colour and size follow its decay.
///
/// ```toml
/// [render.remains]
/// saturation_at_end = 0.2   # the share of its colour's saturation a body keeps at decay 1
/// grey_srgb = 0x8C8882      # the washed-out grey it is pulled toward
/// grey_pull = 0.55          # how far toward that grey at decay 1 (0 none, 1 all the way)
/// curve = 1.0               # the fade's shape: decay ^ curve (1 linear, above 1 late, below 1 early)
/// glow_gone_at = 0.25       # the decay by which a glowing part's light is gone (linear to it)
/// shrink = false            # shrink the body as it decays
/// shrink_to = 0.7           # with shrink on, its size at decay 1
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RemainsLook {
    /// The share of its saturation a body's colour keeps at decay 1, `0..=1` (1: none lost;
    /// 0: a grey of the colour's own lightness).
    pub saturation_at_end: f32,
    /// The grey the colour is pulled toward, `0xRRGGBB` (sRGB).
    pub grey_srgb: u32,
    /// How far the colour has moved to [`RemainsLook::grey_srgb`] at decay 1, `0..=1`.
    pub grey_pull: f32,
    /// The fade's shape: the fade's progress is `decay ^ curve` (positive; 1, linear, the
    /// default).
    pub curve: f32,
    /// The decay fraction by which a glowing part's light has gone out, `0..=1`: its emission
    /// falls in a straight line from whole at decay 0 to none here (a dead animal does not
    /// glow; 0: dark from death).
    pub glow_gone_at: f32,
    /// Shrink the body as it decays (off by default).
    pub shrink: bool,
    /// With [`RemainsLook::shrink`] on, the body's size at decay 1 as a share of its size at
    /// death, `0..=1`, reached on the same curve as the colour; it shrinks toward the ground
    /// it lies on, its lowest point staying there.
    pub shrink_to: f32,
}

impl Default for RemainsLook {
    fn default() -> Self {
        RemainsLook {
            saturation_at_end: 0.2,
            grey_srgb: 0x008C_8882,
            grey_pull: 0.55,
            curve: 1.0,
            glow_gone_at: 0.25,
            shrink: false,
            shrink_to: 0.7,
        }
    }
}

impl RemainsLook {
    /// No fade, no shrink, and glowing parts lit for good: the living model's colours at every
    /// decay.
    pub const OFF: RemainsLook = RemainsLook {
        saturation_at_end: 1.0,
        grey_srgb: 0x008C_8882,
        grey_pull: 0.0,
        curve: 1.0,
        glow_gone_at: f32::INFINITY,
        shrink: false,
        shrink_to: 1.0,
    };

    /// The fade's progress at decay fraction `decay`, `0..=1`: the decay in
    /// [`FADE_LEVELS`] steps, then shaped by [`RemainsLook::curve`]. Exactly 0 at decay 0.
    pub fn progress(&self, decay: f64) -> f32 {
        let d = if decay.is_finite() { decay.clamp(0.0, 1.0) } else { 0.0 };
        let q = ((d * FADE_LEVELS).round() / FADE_LEVELS) as f32;
        let curve = if self.curve.is_finite() && self.curve > 0.0 { self.curve } else { 1.0 };
        if q <= 0.0 { 0.0 } else { q.powf(curve).clamp(0.0, 1.0) }
    }

    /// `linear` (a body's colour in linear light) at decay fraction `decay`, in linear light.
    ///
    /// The colour moves in a straight line in sRGB-encoded space, so even steps of decay read
    /// as even steps of fade: from itself at decay 0 (returned unchanged) to its end colour,
    /// which is the colour at [`RemainsLook::saturation_at_end`] of its saturation (about its
    /// own Rec. 709 lightness) moved [`RemainsLook::grey_pull`] of the way to the grey.
    pub fn colour(&self, linear: [f32; 3], decay: f64) -> [f32; 3] {
        let u = self.progress(decay);
        if u <= 0.0 {
            return linear;
        }
        let c = linear.map(encode);
        let grey = srgb_linear(self.grey_srgb).map(encode);
        let end = end_colour(c, grey, unit(self.saturation_at_end), unit(self.grey_pull));
        std::array::from_fn(|i| decode(c[i] + (end[i] - c[i]) * u))
    }

    /// The share of its light a glowing part keeps at decay fraction `decay`, `0..=1`: 1 at
    /// decay 0, falling in a straight line to 0 at [`RemainsLook::glow_gone_at`] (the decay in
    /// [`FADE_LEVELS`] steps, as the colour's); always 0 with the knob at 0.
    pub fn glow(&self, decay: f64) -> f32 {
        let d = if decay.is_finite() { decay.clamp(0.0, 1.0) } else { 0.0 };
        let q = ((d * FADE_LEVELS).round() / FADE_LEVELS) as f32;
        let gone = if self.glow_gone_at.is_nan() { 0.0 } else { self.glow_gone_at.max(0.0) };
        if gone <= 0.0 { 0.0 } else { (1.0 - q / gone).clamp(0.0, 1.0) }
    }

    /// The share of its size at death a body is drawn at, at decay fraction `decay`: 1 with
    /// shrink off, else from 1 at decay 0 to [`RemainsLook::shrink_to`] at decay 1.
    pub fn scale(&self, decay: f64) -> f64 {
        if !self.shrink {
            return 1.0;
        }
        let u = f64::from(self.progress(decay));
        1.0 + (f64::from(unit(self.shrink_to)) - 1.0) * u
    }
}

/// `c` (sRGB-encoded) kept at `saturation` of its saturation, then moved `pull` of the way
/// to `grey`.
fn end_colour(c: [f32; 3], grey: [f32; 3], saturation: f32, pull: f32) -> [f32; 3] {
    let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    std::array::from_fn(|i| {
        let flat = luma + (c[i] - luma) * saturation;
        flat + (grey[i] - flat) * pull
    })
}

fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 }
}

/// Linear light to the sRGB-encoded value.
fn encode(l: f32) -> f32 {
    let l = l.clamp(0.0, 1.0);
    if l <= 0.003_130_8 { 12.92 * l } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
}

/// The sRGB-encoded value to linear light.
fn decode(e: f32) -> f32 {
    let e = e.clamp(0.0, 1.0);
    if e <= 0.040_45 { e / 12.92 } else { ((e + 0.055) / 1.055).powf(2.4) }
}
