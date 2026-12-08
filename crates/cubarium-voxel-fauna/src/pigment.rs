//! **A body's nectar pigment** (BELLWING-PIGMENT, Wrysk 2026-12-04: "diet only"; 2026-12-05:
//! "Pigment is a property of each nectar plant", "Amber is the second pigment";
//! `design/art-direction/standing-picks.md`, "The bellwing"). A body of a lineage that takes pigment up
//! ([`PigmentUptake::gain`] > 0: the bellwing) carries one amount per [`Pigment`] in
//! [`crate::Animal::pigment`], each in `[0, 1]`, 0 at birth. No colour is inherited.
//!
//! - **Gain**: each sip of nectar whose plant carries a pigment
//!   ([`cubarium_voxel_flora::SpeciesConfig::nectar_pigment`]) raises that pigment toward 1:
//!   `p ← 1 − (1 − p)·exp(−gain · strength · nectar / body_max)`, so the rise is in proportion
//!   to the nectar drunk times the plant's strength while `p` is low, and slows as `p` nears 1
//!   ([`gain`]). `nectar` is the organic matter the sip took, `body_max` the lineage's adult
//!   structure, so the knob is per adult body mass of nectar and does not move with the
//!   org-unit mass scale. Pigment never changes the nectar, the sip or any energy budget.
//! - **Fade**: every pigment halves each [`PigmentUptake::half_life_s`] ([`fade`]), once a tick
//!   in the maintenance pass, the body's own write.
//!
//! The defaults ([`uptake_of`]) come from a hand budget
//! (`/build/scratch/PIGMENT/budget.md`): with an adult bellwing's measured nectar intake of
//! 0.1–0.3 adult body masses a world day, a bloomcrown-only diet holds magenta at 0.81–0.93,
//! and two half-lives after it stops it is down to a quarter.

pub use cubarium_voxel_flora::Pigment;
use serde::{Deserialize, Serialize};

use crate::Founder;

/// A body's amount of each pigment, by [`Pigment::index`], each in `[0, 1]`.
pub type Pigments = [f32; Pigment::COUNT];

/// **A lineage's pigment uptake** ([`crate::FounderPhysiology::pigment`]): every number a knob
/// (`fauna.founders.<lineage>.pigment.*`). The default is off: no gain, no fade.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PigmentUptake {
    /// The rise per adult body mass of full-strength pigment nectar drunk, the exponent's rate in
    /// [`gain`]. 0: this lineage takes no pigment up.
    pub gain: f64,
    /// The half-life of every pigment, seconds. 0 or less: it never fades.
    pub half_life_s: f64,
}

/// [`PigmentUptake::gain`]'s default for the bellwing, per adult body mass of nectar (the
/// budget's choice: 0.81 of full at the low end of its measured intake).
pub const BELLWING_PIGMENT_GAIN: f64 = 10.0;

/// [`PigmentUptake::half_life_s`]'s default for the bellwing, in world days ("a few world
/// days", the brief; Wrysk left how fast the blush fades open).
pub const BELLWING_PIGMENT_HALF_LIFE_DAYS: f64 = 3.0;

/// The lineage's pigment uptake at the default clocks: the bellwing's, off for every other
/// lineage ([`uptake_derived`] at `EcologyClocks::DEFAULT`, whose day is `body::DAY_S`).
pub fn uptake_of(founder: Founder) -> PigmentUptake {
    uptake_derived(founder, cubarium_voxel::weather::EcologyClocks::DEFAULT)
}

/// The lineage's pigment uptake under `clocks`: the half-life is stated in world days, so it
/// follows `clocks.day_s` as every other day-stated default does
/// ([`crate::FounderPhysiology::derived`]); the gain is per adult body mass of nectar and does
/// not move with the clocks.
pub fn uptake_derived(founder: Founder, clocks: cubarium_voxel::weather::EcologyClocks) -> PigmentUptake {
    match founder {
        Founder::Bellwing => PigmentUptake {
            gain: BELLWING_PIGMENT_GAIN,
            half_life_s: BELLWING_PIGMENT_HALF_LIFE_DAYS * clocks.day_s,
        },
        _ => PigmentUptake::default(),
    }
}

/// **The gain of one sip**: `nectar` organic units of a nectar carrying `pigment` at
/// `strength`, drunk by a body of a lineage with adult structure `body_max` and `uptake`.
/// Nothing for no pigment, no strength, no nectar or no gain.
pub fn gain(amounts: &mut Pigments, pigment: Option<Pigment>, strength: f64, nectar: f64, body_max: f64, uptake: &PigmentUptake) {
    let Some(pigment) = pigment else {
        return;
    };
    if !(body_max > 0.0) {
        return;
    }
    let x = uptake.gain * strength * nectar / body_max;
    if !(x > 0.0) || !x.is_finite() {
        return;
    }
    let p = f64::from(amounts[pigment.index()]).clamp(0.0, 1.0);
    let after = 1.0 - (1.0 - p) * (-x).exp();
    amounts[pigment.index()] = after.clamp(0.0, 1.0) as f32;
}

/// The share of every pigment a body keeps over `dt` seconds at `half_life_s`: 1 (no fade)
/// for a half-life of 0 or less.
pub fn kept(half_life_s: f64, dt: f64) -> f32 {
    if half_life_s > 0.0 && half_life_s.is_finite() {
        0.5f64.powf(dt / half_life_s) as f32
    } else {
        1.0
    }
}

/// **The fade**: every pigment times `kept` ([`kept`]). Nothing to do for a body with none.
pub fn fade(amounts: &mut Pigments, kept: f32) {
    if kept >= 1.0 {
        return;
    }
    for p in amounts.iter_mut() {
        if *p > 0.0 {
            *p *= kept;
        }
    }
}

/// **The pigment a bloom's nectar carries** and its strength: the stand's species'
/// ([`cubarium_voxel_flora::SpeciesConfig::nectar_pigment`]) or the latticevine's. Read before
/// the sip, as [`crate::sip_kind`] is (a stand drained to nothing still is the species it was).
pub(crate) fn of_bloom(fv: &cubarium_voxel_flora::FloraView<'_>, bloom: crate::Bloom, place: cubarium_voxel_flora::FaceLayer) -> (Option<Pigment>, f64) {
    match bloom {
        crate::Bloom::Vine(_) => {
            let vc = &fv.config.latticevine;
            (vc.nectar_pigment, vc.nectar_pigment_strength)
        }
        crate::Bloom::Stand(site) => match fv.stand_in(site, place) {
            Some(st) => {
                let sc = fv.config.species(st.species);
                (sc.nectar_pigment, sc.nectar_pigment_strength)
            }
            None => (None, 0.0),
        },
    }
}

/// **The read-out**: the mean amount of each pigment over the bodies of `founder` in `animals`
/// (the living roster), and how many there are. All 0 for none.
pub fn mean_of<'a>(animals: impl IntoIterator<Item = &'a crate::Animal>, founder: Founder) -> (Pigments, usize) {
    let mut sum = [0.0f64; Pigment::COUNT];
    let mut n = 0usize;
    for a in animals {
        if a.founder == Some(founder) {
            n += 1;
            for (s, p) in sum.iter_mut().zip(a.pigment) {
                *s += f64::from(p);
            }
        }
    }
    let mut mean = [0.0f32; Pigment::COUNT];
    if n > 0 {
        for (m, s) in mean.iter_mut().zip(sum) {
            *m = (s / n as f64) as f32;
        }
    }
    (mean, n)
}

#[cfg(test)]
#[path = "pigment_tests.rs"]
mod tests;
