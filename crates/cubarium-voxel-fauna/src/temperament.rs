//! **Temperament** (TEMPERAMENT, `design/temperament-2026-10-18.md`, Wrysk's five calls in §0):
//! three personal dials on the rules, inherited so the world itself selects them.
//!
//! - **The dials.** Every body carries a [`Temperament`]: bold–shy, social–loner and
//!   restless–patient, each a score in −1..+1; 0 is today's rules (call 2). Curiosity folds
//!   into the loner end.
//! - **Where they come from** (call 1, [`fresh`], [`at_birth`]). A founder or an arrival draws
//!   each score uniformly over the whole range. A newborn copies its mother's scores plus a
//!   small Gaussian nudge (`nudge_sd`), clamped to the range; a hatchling copies the scores its
//!   clutch carries (the layer's). About one birth in ten (`fresh_share`) draws fresh instead,
//!   and with `inherit` off every birth is fresh (call 5). Keyed and deterministic, like the
//!   lifespan draw ([`crate::draw_lifespan_ticks`]): the body's id plus a site/tick salt.
//! - **How strong** (call 3). A score of ±1 shifts each mapped rule number by up to ±`amplitude`
//!   (0.4 shipped) of itself; [`effect`] is the one place a score turns into a number. A
//!   quantity that may be zero or negative takes an additive offset, `amplitude × sign × score
//!   × scale`, in its own units instead. Amplitude 0 makes a trait inert: all three at 0 is
//!   today's behaviour exactly (the A/B's off arm).
//! - **Fixed for life** (call 4). Nothing rewrites the scores after birth; the rules' own
//!   state effects (hunger, wounds, age roaming, sleeping alone) work on top, unchanged.
//! - **Where they act.** At the read sites, by the copy-and-override idiom: [`Dials::of`] a
//!   body, then [`Dials::tactics`], [`Dials::vigilance`], ... return the lineage's table with
//!   this body's numbers in it. The config tables stay untouched. The map from trait to knob
//!   is one table per kind of rule, so a knob a lineage leaves at 0 (off) stays off under any
//!   score: a lineage only feels the knobs it uses (§1.2).
//!
//! The scores are the body's own state: the heuristics read them as they read its hunger.
//! Nothing scores or rewards them; selection is survival and young over whole lives.

use serde::{Deserialize, Serialize};

use crate::{Animal, Cadence, Defence, FaunaConfig, Flight, Glider, Herding, HuntConfig, Hunter, Hunker, Nursing, Rhythm, Tactics, Vigilance};

/// **A body's three dials** (module note), each in −1..+1; 0 is today's rules. `+` is the bold,
/// social or restless end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Temperament {
    pub bold: f64,
    pub social: f64,
    pub restless: f64,
}

impl Temperament {
    /// The neutral body: today's rules.
    pub const NEUTRAL: Temperament = Temperament { bold: 0.0, social: 0.0, restless: 0.0 };

    /// The score on trait `t`.
    pub fn score(&self, t: Trait) -> f64 {
        match t {
            Trait::Bold => self.bold,
            Trait::Social => self.social,
            Trait::Restless => self.restless,
        }
    }

    /// Every score clamped to −1..+1 (a score that is not finite reads 0).
    pub fn clamped(self) -> Temperament {
        let c = |s: f64| if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
        Temperament { bold: c(self.bold), social: c(self.social), restless: c(self.restless) }
    }
}

/// One of the three shared traits (call 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trait {
    /// Bold (+) or shy (−).
    Bold,
    /// Social (+) or loner and curious (−).
    Social,
    /// Restless (+) or patient (−).
    Restless,
}

impl Trait {
    pub const ALL: [Trait; 3] = [Trait::Bold, Trait::Social, Trait::Restless];

    pub fn name(self) -> &'static str {
        match self {
            Trait::Bold => "bold",
            Trait::Social => "social",
            Trait::Restless => "restless",
        }
    }
}

/// Which way a knob moves at a trait's `+` end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// Larger at the bold, social or restless end.
    Up,
    /// Smaller at the bold, social or restless end.
    Down,
}

impl Sign {
    fn value(self) -> f64 {
        match self {
            Sign::Up => 1.0,
            Sign::Down => -1.0,
        }
    }
}

/// How a score moves a knob ([`effect`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A positive quantity: `base × (1 + amplitude × sign × score)`.
    Mul,
    /// A quantity that may be zero or negative: `base + amplitude × sign × score × scale`,
    /// `scale` in the knob's own units.
    Add(f64),
}

/// **The one place a score turns into a number** (module note, call 3): the effective value of
/// a knob whose config value is `base`, for a body at `score` on a trait of `amplitude`, moving
/// `sign`-wards at the `+` end. The score is clamped to −1..+1 and the amplitude to 0..1, so a
/// multiplicative knob stays within `base × (1 ± amplitude)` and keeps its sign. At score 0 or
/// amplitude 0 it is `base` exactly. Pure.
pub fn effect(base: f64, kind: Kind, amplitude: f64, sign: Sign, score: f64) -> f64 {
    let s = if score.is_finite() { score.clamp(-1.0, 1.0) } else { 0.0 };
    let amp = if amplitude.is_finite() { amplitude.clamp(0.0, 1.0) } else { 0.0 };
    let shift = amp * sign.value() * s;
    if shift == 0.0 {
        return base;
    }
    match kind {
        Kind::Mul => base * (1.0 + shift),
        Kind::Add(scale) => base + shift * if scale.is_finite() { scale } else { 0.0 },
    }
}

/// **A lineage's dial strengths** (call 3): a score of ±1 shifts each mapped knob by up to this
/// share of itself, per trait. 0 makes the trait inert.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Amplitude {
    pub bold: f64,
    pub social: f64,
    pub restless: f64,
}

impl Default for Amplitude {
    /// Wrysk's ±40 % (call 3: "clearly visible, extremes about ±40%").
    fn default() -> Amplitude {
        Amplitude { bold: 0.4, social: 0.4, restless: 0.4 }
    }
}

impl Amplitude {
    pub fn of(&self, t: Trait) -> f64 {
        match t {
            Trait::Bold => self.bold,
            Trait::Social => self.social,
            Trait::Restless => self.restless,
        }
    }
}

/// **The additive knobs' scales** ([`Kind::Add`]): what a score of ±1 at amplitude 1 adds to a
/// knob that may be zero or negative, in the knob's own units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scales {
    /// `pack.tactics.commit_value`, meals: a bold hound starts a chase on a lower value.
    pub commit_value: f64,
    /// `pack.tactics.give_up_value`, meals: a bold hound gives up on a lower value.
    pub give_up_value: f64,
}

impl Default for Scales {
    /// Half a meal: at ±40 % a hound's chase threshold moves ±0.2 meals around the shipped 0,
    /// against a kick's `wound_cost` of 0.5 meals.
    fn default() -> Scales {
        Scales { commit_value: 0.5, give_up_value: 0.5 }
    }
}

/// **A lineage's temperament table** (`fauna.founders.<lineage>.temperament`, module note).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TemperamentTable {
    /// The dial strengths, per trait (call 3).
    pub amplitude: Amplitude,
    /// The sd of a newborn's Gaussian nudge from its mother's score, on the −1..+1 scale.
    pub nudge_sd: f64,
    /// The chance a birth draws fresh scores instead of copying its mother's (call 5).
    pub fresh_share: f64,
    /// Inheritance on; off, every birth draws fresh (call 5's fallback). A switch.
    pub inherit: bool,
    /// The additive knobs' scales.
    pub scale: Scales,
}

impl Default for TemperamentTable {
    /// Wrysk's calls (2026-10-18): ±40 %, a nudge a tenth of the 2-wide range, one birth in ten
    /// fresh, inheritance on.
    fn default() -> TemperamentTable {
        TemperamentTable { amplitude: Amplitude::default(), nudge_sd: 0.2, fresh_share: 0.1, inherit: true, scale: Scales::default() }
    }
}

impl TemperamentTable {
    /// Every trait inert: today's rules (the A/B's off arm).
    pub fn inert() -> TemperamentTable {
        TemperamentTable { amplitude: Amplitude { bold: 0.0, social: 0.0, restless: 0.0 }, ..TemperamentTable::default() }
    }
}

// ------------------------------------------------------------------ the draws

/// The keyed stream's domain for temperament draws.
const DOMAIN_TEMPER: u64 = 0x7E3B_E2A3_0000_0001;

/// **A fresh draw** (call 1): each score uniform over −1..+1, keyed by the body's id and its
/// site/tick `salt` ([`crate::lifespan_salt`]). For founders, arrivals, a birth's fresh blood,
/// and a hatchling whose clutch carries no scores.
pub fn fresh(id: u64, salt: u64) -> Temperament {
    let mut rng = cubarium_voxel::KeyedRng::keyed(DOMAIN_TEMPER, id, salt, 0);
    let mut u = || 2.0 * rng.unit() - 1.0;
    Temperament { bold: u(), social: u(), restless: u() }.clamped()
}

/// A standard normal draw (Box–Muller over two stream draws).
fn normal(rng: &mut cubarium_voxel::KeyedRng) -> f64 {
    let u1 = rng.unit().max(1e-300);
    let u2 = rng.unit();
    (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
}

/// **A newborn's scores** (calls 1 and 5): with `mother` (its mother's scores, or its clutch's)
/// and inheritance on, a `fresh_share` chance of a [`fresh`] draw, else the mother's scores
/// each plus a Gaussian nudge of sd `nudge_sd`, clamped to −1..+1. With no `mother`, or
/// `inherit` off, fresh. Keyed like [`fresh`].
pub fn at_birth(table: &TemperamentTable, mother: Option<Temperament>, id: u64, salt: u64) -> Temperament {
    let Some(m) = mother.filter(|_| table.inherit) else {
        return fresh(id, salt);
    };
    let mut rng = cubarium_voxel::KeyedRng::keyed(DOMAIN_TEMPER, id, salt, 1);
    let share = if table.fresh_share.is_finite() { table.fresh_share.clamp(0.0, 1.0) } else { 0.0 };
    if share > 0.0 && rng.unit() < share {
        return fresh(id, salt);
    }
    let sd = if table.nudge_sd.is_finite() { table.nudge_sd.max(0.0) } else { 0.0 };
    let m = m.clamped();
    if sd == 0.0 {
        return m;
    }
    let mut nudge = |s: f64| s + sd * normal(&mut rng);
    Temperament { bold: nudge(m.bold), social: nudge(m.social), restless: nudge(m.restless) }.clamped()
}

// ------------------------------------------------------------------ the map onto the rules

/// **A body's dials as its rules read them** (module note): its scores and its lineage's table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dials {
    pub scores: Temperament,
    pub table: TemperamentTable,
}

impl Dials {
    /// Body `a`'s dials; a body of no lineage reads neutral.
    pub fn of(config: &FaunaConfig, a: &Animal) -> Dials {
        match a.founder {
            Some(f) => Dials { scores: a.temperament, table: config.founder(f).temperament },
            None => Dials::neutral(),
        }
    }

    /// Today's rules.
    pub fn neutral() -> Dials {
        Dials { scores: Temperament::NEUTRAL, table: TemperamentTable::default() }
    }

    /// A multiplicative knob ([`Kind::Mul`]).
    pub fn mul(&self, t: Trait, sign: Sign, base: f64) -> f64 {
        effect(base, Kind::Mul, self.table.amplitude.of(t), sign, self.scores.score(t))
    }

    /// A multiplicative knob two traits move: their shifts add, and the sum stays within the
    /// larger of the two amplitudes, so the knob keeps call 3's bound (two ±40 % factors would
    /// compound to 0.36–1.96).
    pub fn mul2(&self, (t1, s1): (Trait, Sign), (t2, s2): (Trait, Sign), base: f64) -> f64 {
        let amp = |t: Trait| {
            let a = self.table.amplitude.of(t);
            if a.is_finite() { a.clamp(0.0, 1.0) } else { 0.0 }
        };
        let cap = amp(t1).max(amp(t2));
        if cap == 0.0 {
            return base;
        }
        let shift = |t: Trait, s: Sign| effect(1.0, Kind::Mul, amp(t), s, self.scores.score(t)) - 1.0;
        effect(base, Kind::Mul, cap, Sign::Up, (shift(t1, s1) + shift(t2, s2)) / cap)
    }

    /// An additive knob ([`Kind::Add`]) of `scale`.
    pub fn add(&self, t: Trait, sign: Sign, base: f64, scale: f64) -> f64 {
        effect(base, Kind::Add(scale), self.table.amplitude.of(t), sign, self.scores.score(t))
    }

    /// **The Veilhound's tactics** (§1.2):
    /// - bold: + `test_m`, − `commit_value` and − `give_up_value` (additive), + `give_up_wound`,
    ///   + `give_up_stall_s`, − `wound_cost`;
    /// - social: − `follow_m` (a howl nearer than this is not worth walking to);
    /// - restless: − `commit_s`, − `give_up_stall_s` (its two shifts add within one amplitude,
    ///   [`Dials::mul2`]).
    pub fn tactics(&self, t: &Tactics) -> Tactics {
        use {Sign::*, Trait::*};
        let s = self.table.scale;
        Tactics {
            test_m: self.mul(Bold, Up, t.test_m),
            commit_value: self.add(Bold, Down, t.commit_value, s.commit_value),
            give_up_value: self.add(Bold, Down, t.give_up_value, s.give_up_value),
            give_up_wound: self.mul(Bold, Up, t.give_up_wound),
            give_up_stall_s: self.mul2((Bold, Up), (Restless, Down), t.give_up_stall_s),
            wound_cost: self.mul(Bold, Down, t.wound_cost),
            follow_m: self.mul(Social, Down, t.follow_m),
            commit_s: self.mul(Restless, Down, t.commit_s),
            ..*t
        }
    }

    /// **The ground response** (§1.2):
    /// - bold: − `flee_start_m` and `flee_stop_m` (one flight distance, so the stop stays
    ///   beyond the start), − `calm_margin_m`, + `freeze_tremor` and `withdraw_tremor` (one
    ///   startle threshold);
    /// - social: + `scan_kin_gain` (it trusts the herd's eyes more).
    pub fn vigilance(&self, v: &Vigilance) -> Vigilance {
        use {Sign::*, Trait::*};
        Vigilance {
            flee_start_m: self.mul(Bold, Down, v.flee_start_m),
            flee_stop_m: self.mul(Bold, Down, v.flee_stop_m),
            calm_margin_m: self.mul(Bold, Down, v.calm_margin_m),
            freeze_tremor: self.mul(Bold, Up, v.freeze_tremor),
            withdraw_tremor: self.mul(Bold, Up, v.withdraw_tremor),
            scan_kin_gain: self.mul(Social, Up, v.scan_kin_gain),
            ..*v
        }
    }

    /// **The hunker** (§1.2): bold + `enter_m`.
    pub fn hunker(&self, h: &Hunker) -> Hunker {
        Hunker { enter_m: self.mul(Trait::Bold, Sign::Up, h.enter_m), ..*h }
    }

    /// **The loftstrider's defence** (§1.2): bold − `keep_m`, + `w_guard`, − `w_move_off`,
    /// + `charge_m`.
    pub fn defence(&self, d: &Defence) -> Defence {
        use {Sign::*, Trait::*};
        Defence {
            keep_m: self.mul(Bold, Down, d.keep_m),
            w_guard: self.mul(Bold, Up, d.w_guard),
            w_move_off: self.mul(Bold, Down, d.w_move_off),
            charge_m: self.mul(Bold, Up, d.charge_m),
            ..*d
        }
    }

    /// **The group pull** (§1.2): social − `comfort_m`, + `pull`.
    pub fn herding(&self, h: &Herding) -> Herding {
        use {Sign::*, Trait::*};
        Herding { comfort_m: self.mul(Social, Down, h.comfort_m), pull: self.mul(Social, Up, h.pull), ..*h }
    }

    /// **The young's roam** (§1.2, curiosity on the loner end): social − `roam_m`,
    /// − `excursion_m`, − `excursion_per_h`.
    pub fn young(&self, y: &crate::roam::Young) -> crate::roam::Young {
        use {Sign::*, Trait::*};
        crate::roam::Young {
            roam_m: self.mul(Social, Down, y.roam_m),
            excursion_m: self.mul(Social, Down, y.excursion_m),
            excursion_per_h: y.excursion_per_h.map(|r| self.mul(Social, Down, r)),
            ..*y
        }
    }

    /// **The nursing leash** (§1.2): social − `leash_m`.
    pub fn nursing(&self, n: &Nursing) -> Nursing {
        Nursing { leash_m: self.mul(Trait::Social, Sign::Down, n.leash_m), ..*n }
    }

    /// **The seedporter's tree checks** (§1.2, curiosity on the loner end): social
    /// − `check_search_m`.
    pub fn glider(&self, g: &Glider) -> Glider {
        Glider { check_search_m: self.mul(Trait::Social, Sign::Down, g.check_search_m), ..*g }
    }

    /// **The lanternjaw's patrol**, the global `hunt.*` knobs scaled at their read sites (§1.2):
    /// social − `patrol_explore` (curiosity on the loner end); restless − `patch_wait_s`,
    /// − `patrol_give_up_s`.
    pub fn hunt(&self, h: &HuntConfig) -> HuntConfig {
        use {Sign::*, Trait::*};
        HuntConfig {
            patrol_explore: self.mul(Social, Down, h.patrol_explore),
            patch_wait_s: self.mul(Restless, Down, h.patch_wait_s),
            patrol_give_up_s: self.mul(Restless, Down, h.patrol_give_up_s),
            ..*h
        }
    }

    /// **The prey it takes on** (§1.2): bold + `prey_max_ratio`.
    pub fn hunter(&self, h: &Hunter) -> Hunter {
        Hunter { prey_max_ratio: self.mul(Trait::Bold, Sign::Up, h.prey_max_ratio), ..*h }
    }

    /// **The bellwing's flush** (§1.2): bold + `flush_reaction_s`.
    pub fn flight(&self, f: &Flight) -> Flight {
        Flight { flush_reaction_s: self.mul(Trait::Bold, Sign::Up, f.flush_reaction_s), ..*f }
    }

    /// **Rest bouts** (§1.2): restless − `rest_mean_h` and `rest_min_h` (one bout length, so the
    /// shortest stays under the mean).
    pub fn rhythm(&self, r: &Rhythm) -> Rhythm {
        use {Sign::*, Trait::*};
        Rhythm { rest_mean_h: self.mul(Restless, Down, r.rest_mean_h), rest_min_h: self.mul(Restless, Down, r.rest_min_h), ..*r }
    }

    /// **Stop and go** (§1.2): restless − `pause_min_s` and `pause_max_s`.
    pub fn cadence(&self, c: &Cadence) -> Cadence {
        use {Sign::*, Trait::*};
        Cadence { pause_min_s: self.mul(Restless, Down, c.pause_min_s), pause_max_s: self.mul(Restless, Down, c.pause_max_s), ..*c }
    }

    /// **Deep sleep** (§1.2): restless − `deep_per_min`.
    pub fn rest(&self, r: &crate::sleep::RestTable) -> crate::sleep::RestTable {
        crate::sleep::RestTable { deep_per_min: self.mul(Trait::Restless, Sign::Down, r.deep_per_min), ..*r }
    }

    /// **Leaving a patch** (§1.2): restless + the give-up fraction.
    pub fn give_up_fraction(&self, f: f64) -> f64 {
        self.mul(Trait::Restless, Sign::Up, f)
    }
}

/// **Every lineage's dials inert** (tests only): today's rules, for the cases that test a rule's
/// mechanism against the numbers its config says ([`crate::rhythm::fixed_config`] and the
/// scenes built on it). The bodies keep their scores; amplitude 0 makes them inert.
#[cfg(test)]
pub(crate) fn inert_all(c: &mut FaunaConfig) {
    for p in &mut c.founders {
        p.temperament = TemperamentTable::inert();
    }
}

// ------------------------------------------------------------------ the readout

/// **A lineage's dials** (a dev readout, never on the display): living bodies, and the mean and
/// sd of each trait over them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TraitTally {
    pub count: usize,
    pub mean: [f64; 3],
    pub sd: [f64; 3],
}

/// [`TraitTally`] per lineage over `animals`.
pub fn tally(animals: &[Animal]) -> [TraitTally; crate::Founder::COUNT] {
    let mut sum = [[0.0f64; 3]; crate::Founder::COUNT];
    let mut sq = [[0.0f64; 3]; crate::Founder::COUNT];
    let mut n = [0usize; crate::Founder::COUNT];
    for a in animals {
        let Some(f) = a.founder else { continue };
        let k = f.index();
        n[k] += 1;
        for (j, t) in Trait::ALL.iter().enumerate() {
            let s = a.temperament.score(*t);
            sum[k][j] += s;
            sq[k][j] += s * s;
        }
    }
    std::array::from_fn(|k| {
        let c = n[k];
        let mut out = TraitTally { count: c, ..TraitTally::default() };
        if c > 0 {
            for j in 0..3 {
                let m = sum[k][j] / c as f64;
                out.mean[j] = m;
                out.sd[j] = (sq[k][j] / c as f64 - m * m).max(0.0).sqrt();
            }
        }
        out
    })
}

/// **The census's trait lines** (module note's readout): one `temperament:` line per living
/// lineage, `at` naming the moment (e.g. `start`, `minute=60`, `end`): its count, then each
/// trait's mean and sd.
pub fn lines(animals: &[Animal], at: &str) -> Vec<String> {
    let t = tally(animals);
    crate::Founder::ALL
        .iter()
        .filter(|f| t[f.index()].count > 0)
        .map(|f| {
            let s = t[f.index()];
            let traits: Vec<String> = Trait::ALL
                .iter()
                .enumerate()
                .map(|(j, tr)| format!("{}={:+.3}±{:.3}", tr.name(), s.mean[j], s.sd[j]))
                .collect();
            format!("temperament: {at} {} n={} {}", f.name(), s.count, traits.join(" "))
        })
        .collect()
}
