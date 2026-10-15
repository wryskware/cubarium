//! **The kin knobs**, per lineage: the shares `r` (§10.3), the comparison switch (§11.7,
//! topic 10), the `twins` comparison's layout and the brain stage (§10.4). Training knobs, like curiosity's: a TOML file of
//! one `[<lineage>]` table per lineage (`--kin FILE`), nothing in the sim or a save.
//!
//! **The defaults are today's training exactly**: every share 0 and the `per_body`
//! comparison. The design's "0.5 to start" is the value the kin file sets for the lineages
//! that train with kin (`config/training/kin-2026-10-12.toml`), not a code default, so a
//! lineage nobody configured trains as it does today.

use std::path::Path;

use cubarium_voxel::registry::{Range, Registry, Row};
use cubarium_voxel_fauna::Founder;
use serde::{Deserialize, Serialize};

use super::roster::Relation;

/// The share `r` of each relative's own base score added to a body's score, by how the
/// relative is related to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KinShares {
    /// Share of each of its calves' base scores (fraction, `[0, 1]`).
    pub calf: f64,
    /// Share of its mother's base score (fraction, `[0, 1]`).
    pub mother: f64,
    /// Share of each sibling's base score (fraction, `[0, 1]`).
    pub sibling: f64,
    /// Share of each packmate's base score (fraction, `[0, 1]`).
    pub packmate: f64,
}

impl KinShares {
    /// The share for `relation`.
    pub fn of(&self, relation: Relation) -> f64 {
        match relation {
            Relation::Calf => self.calf,
            Relation::Mother => self.mother,
            Relation::Sibling => self.sibling,
            Relation::Packmate => self.packmate,
        }
    }

    /// Every share 0: the score is the body's own, as today.
    pub fn is_zero(&self) -> bool {
        Relation::ALL.iter().all(|r| self.of(*r) == 0.0)
    }

    /// The same share for every relation.
    pub fn uniform(r: f64) -> KinShares {
        KinShares { calf: r, mother: r, sibling: r, packmate: r }
    }
}

/// **Where a relative's target share comes from** (KIN-RAMP; Wrysk's "Score topic 5").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KinMode {
    /// Today's fixed share per relation ([`KinShares`]).
    #[default]
    Shares,
    /// The pair's relatedness from the recorded pedigree ([`super::relatedness`]) times the
    /// relation's weight ([`KinWeights`]); [`KinShares`] is not read. Read only by the
    /// `policy_gradient` comparison.
    Relatedness,
}

/// Per-relation weights on the relatedness target (KIN-RAMP): a relative's target share is
/// its relatedness times the weight of how it is related (dimensionless, `1`: the
/// relatedness itself).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KinWeights {
    /// Weight on each calf's relatedness (dimensionless).
    pub calf: f64,
    /// Weight on its mother's relatedness (dimensionless).
    pub mother: f64,
    /// Weight on each sibling's relatedness (a shared recorded mother id; dimensionless).
    pub sibling: f64,
    /// Weight on each packmate's relatedness (same pack, no closer relation; dimensionless).
    pub packmate: f64,
    /// Weight on the relatedness of kin the roster names no relation for (grandmother and
    /// grandcalf, aunt and niece, cousins outside a pack; dimensionless).
    pub other: f64,
}

impl Default for KinWeights {
    fn default() -> KinWeights {
        KinWeights { calf: 1.0, mother: 1.0, sibling: 1.0, packmate: 1.0, other: 1.0 }
    }
}

impl KinWeights {
    /// The weight for `relation` (`None`: kin with no roster relation).
    pub fn of(&self, relation: Option<Relation>) -> f64 {
        match relation {
            Some(Relation::Calf) => self.calf,
            Some(Relation::Mother) => self.mother,
            Some(Relation::Sibling) => self.sibling,
            Some(Relation::Packmate) => self.packmate,
            None => self.other,
        }
    }
}

/// **Relatedness targets** (KIN-RAMP; Wrysk's "Score topic 5": mother and calf and full
/// siblings 0.5, half-siblings 0.25, packmates by actual kinship). A `[<lineage>.relatedness]`
/// table; at its default (`mode = "shares"`) the lineage keeps today's fixed shares.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KinTargets {
    pub mode: KinMode,
    /// **Founders of one group** (fraction, `[0, 1]`): the relatedness of two bodies the world
    /// founded together as one family or pack (a shared founding mother id,
    /// [`cubarium_voxel_fauna::is_founding_mother`]); no parents are recorded for them.
    pub founders: f64,
    /// **Maternal siblings whose fathers are not recorded** (fraction, `[0, 1]`): 0.5 reads
    /// them as full siblings, 0.25 as half. The sim records no father today, so every pair of
    /// siblings by a living-born mother takes this value.
    pub unknown_father: f64,
    /// Per-relation weights on the relatedness (`[<lineage>.relatedness.weights]`).
    pub weights: KinWeights,
}

impl Default for KinTargets {
    fn default() -> KinTargets {
        KinTargets { mode: KinMode::Shares, founders: 0.5, unknown_father: 0.5, weights: KinWeights::default() }
    }
}

impl KinTargets {
    pub fn is_default(&self) -> bool {
        *self == KinTargets::default()
    }
}

/// How a lineage's variants are compared (§11.7, topic 10: a switch, not a commitment).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    /// Each body its own variant, scores z-scored within each world and lineage and pooled
    /// as today ([`crate::es::voxel::live::trainer::pooled_scores`]). The live windows'
    /// default; with shares above 0 and one pack per world the shared kin term cancels.
    #[default]
    PerBody,
    /// One shared variant per family or pack ([`super::Roster::families`]), compared raw
    /// across worlds (topic 2's fallback).
    Family,
    /// Matched copies from one saved start: one focal body on `+ε` in one copy and `−ε`
    /// in the other, everything else identical ([`super::matched`]). The staged
    /// encounters' default.
    Matched,
    /// **All-sign twins** (LIVE-TWINS; LJ-TWIN's measured comparison): at each world's
    /// window boundary the world is captured as one saved start; from it, two copies run a
    /// short twin window ([`TwinKnobs::window_s`]) with **every body of the lineage** on
    /// `+ε_p` in one copy and on `−ε_p` in the other (its newborns too), every other body on
    /// its lineage's centre or heuristic. A copy's score is the lineage's **summed**
    /// kin-weighted score over the window (every body of the lineage the copy metered,
    /// newborns included, relatives counted as the kin shares say) **over the number of
    /// bodies put on the variant at the start**: summed, so a birth or a death in one twin
    /// moves the score by what it did to the lineage rather than by how it changed a head
    /// count (a mean over the bodies alive would score a birth as a lower average); over the
    /// start's head count, a constant shared by both twins, so a start with many bodies does
    /// not outweigh one with few. The twin's measurement is `+` minus `−`
    /// ([`super::twins`]). The live world itself then runs its window with this lineage on
    /// its centre, so the worlds live on as before. Distinct from the focal `matched`.
    ///
    /// **Half-and-half by default** (TWIN-MIX): with [`TwinKnobs::carrier_share`] below 1
    /// only a drawn subset carries `±ε_p` and the twin is scored by
    /// [`super::twins::estimate`] (the carrier's direct effect, its kin-weighted effect on
    /// relatives, and [`TwinKnobs::stranger_weight`] times its effect on the rest); the
    /// all-sign twin above is `carrier_share = 1, stranger_weight = 1`.
    Twins,
    /// **Per-decision policy gradient on the top's intent choice** (PG-PILOT,
    /// `design/handoffs/pg-pilot-2026-10-14.md`; the training review's option D). No
    /// variants and no twin copies: in the live windows every body of the lineage runs the
    /// centre with its top **sampling** its intent proposal at the arbitration temperature
    /// (hold and margin stay the environment's rules), each decision is logged with what
    /// the top saw, and each body's reward stream is its own net energy (the loss at death
    /// included) plus the kin shares of its relatives' ([`crate::es::voxel::pg::reward`]).
    /// The update is a clipped (PPO-style) advantage-weighted log-prob step on the top's
    /// intent head with a learned value baseline and GAE ([`crate::es::voxel::pg::learner`]),
    /// its knobs in [`LineageKin::pg`]. Stage 1 only (the bottom frozen). Checks and the
    /// deployed brain stay at argmax.
    PolicyGradient,
}

/// **The twins comparison's layout** (LIVE-TWINS): how many twin measurements a
/// generation makes and how long each runs. Read only by a lineage on
/// [`Comparison::Twins`]; every other lineage ignores it. The defaults are the layout chosen
/// from LJ-TWIN's measured ICCs (`design/handoffs/live-twins-2026-10-13.md`; the run's
/// handback says why).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TwinKnobs {
    /// One twin window, simulated seconds (each copy runs this long from its start).
    pub window_s: f64,
    /// Antithetic pairs drawn per generation (the lineage's table has `2·pairs` variants).
    pub pairs: usize,
    /// Starts each pair is measured on (distinct worlds' boundary starts; at most the
    /// run's worlds). A pair's score is the mean of its measurements.
    pub starts: usize,
    /// Null twins per generation: both copies on candidate 0 from one start, the
    /// determinism floor (their gap must be 0); readout only, never in the update.
    pub nulls: usize,
    /// **Carriers** (TWIN-MIX): the share of the lineage's bodies at the start that carry
    /// the variant in a twin (fraction, `(0, 1]`); the rest run the centre in both copies.
    /// A fresh subset is drawn for every twin from its seed, the same in both copies
    /// ([`super::twins::carriers`]). `1`: every body, all-sign twins exactly (then
    /// [`TwinKnobs::stranger_weight`] must be 1).
    pub carrier_share: f64,
    /// **The stranger dial** (TWIN-MIX): the weight on the carriers' social effect on the
    /// lineage's other bodies (fraction, `[0, 1]`). `0`: a twin scores the carrier's direct
    /// effect plus its kin-weighted effect on relatives, topic 2 exactly; `1`: the effect on
    /// every other body counts in full, relatives at `1 + r` (all-sign twins' weighting).
    /// The estimator is [`super::twins::estimate`].
    pub stranger_weight: f64,
}

impl Default for TwinKnobs {
    fn default() -> TwinKnobs {
        TwinKnobs { window_s: 120.0, pairs: 1024, starts: 1, nulls: 1, carrier_share: 0.5, stranger_weight: 0.0 }
    }
}

impl TwinKnobs {
    pub fn is_default(&self) -> bool {
        *self == TwinKnobs::default()
    }

    /// Every body carries the variant: the all-sign twins of LIVE-TWINS, scored as before.
    pub fn all_sign(&self) -> bool {
        self.carrier_share >= 1.0
    }

    /// The knobs that the registry's ranges cannot say: at `carrier_share = 1` no body is
    /// left to tell a carrier's direct effect from its social one, so the score is the
    /// all-sign sum and the dial must say so (`stranger_weight = 1`).
    pub fn check(&self) -> Result<(), String> {
        if self.all_sign() && self.stranger_weight != 1.0 {
            return Err(format!(
                "twins: carrier_share = 1 scores every body (all-sign twins), which is stranger_weight = 1; \
                 stranger_weight = {} needs carrier_share below 1",
                self.stranger_weight
            ));
        }
        Ok(())
    }
}

/// Which layers of a two-layer brain the variants perturb (§10.4). A plain brain has no
/// top and ignores it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrainStage {
    /// Stage 1: only the top; the bottom stays at its copy.
    #[default]
    Top,
    /// Stage 2: both layers.
    Both,
}

/// One lineage's kin knobs: a `[<lineage>]` table of the kin file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LineageKin {
    pub shares: KinShares,
    pub comparison: Comparison,
    pub stage: BrainStage,
    /// The `twins` comparison's layout (`[<lineage>.twins]`); left out of a written
    /// config at its default, so a run that never names it writes what it wrote before.
    #[serde(skip_serializing_if = "TwinKnobs::is_default")]
    pub twins: TwinKnobs,
    /// The `policy_gradient` comparison's learner (`[<lineage>.pg]`, PG-PILOT); left out of
    /// a written config at its default, as `twins` is.
    #[serde(skip_serializing_if = "crate::es::voxel::pg::PgKnobs::is_default")]
    pub pg: crate::es::voxel::pg::PgKnobs,
    /// Where the kin terms' target shares come from (`[<lineage>.relatedness]`, KIN-RAMP);
    /// left out of a written config at its default (today's fixed shares), as `twins` is.
    #[serde(skip_serializing_if = "KinTargets::is_default")]
    pub relatedness: KinTargets,
}

impl LineageKin {
    /// Whether this lineage trains exactly as it did before KIN-TRAIN.
    pub fn is_today(&self) -> bool {
        self.shares.is_zero() && self.comparison == Comparison::PerBody
    }
}

/// Every lineage's kin knobs, in [`Founder::ALL`] order. The default is today's training.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KinConfig {
    pub lineages: [LineageKin; Founder::COUNT],
}

impl KinConfig {
    pub fn of(&self, f: Founder) -> &LineageKin {
        &self.lineages[f.index()]
    }

    /// Read a kin file's text: one `[<lineage>]` table per lineage by its code name; a
    /// lineage left out keeps the default. Every share is range-checked by [`registry`].
    pub fn parse(text: &str) -> Result<KinConfig, String> {
        let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut c = KinConfig::default();
        for (name, value) in table {
            let f = Founder::ALL
                .into_iter()
                .find(|f| f.name() == name)
                .ok_or_else(|| {
                    format!(
                        "unknown lineage [{name}]; the lineages are {}",
                        Founder::ALL.map(|f| f.name()).join(", ")
                    )
                })?;
            let l: LineageKin = value
                .try_into()
                .map_err(|e: toml::de::Error| format!("[{name}]: {e}"))?;
            c.lineages[f.index()] = l;
        }
        registry().check(&c)?;
        for f in Founder::ALL {
            c.of(f).twins.check().map_err(|why| format!("[{}]: {why}", f.name()))?;
            if c.of(f).comparison == Comparison::PolicyGradient && c.of(f).stage != BrainStage::Top {
                return Err(format!(
                    "[{}]: the policy_gradient comparison is stage 1 (stage = \"top\"): the bottom stays frozen so the top's inputs are fixed",
                    f.name()
                ));
            }
            if c.of(f).relatedness.mode == KinMode::Relatedness && c.of(f).comparison != Comparison::PolicyGradient {
                return Err(format!(
                    "[{}]: relatedness.mode = \"relatedness\" is read only by the policy_gradient comparison",
                    f.name()
                ));
            }
        }
        Ok(c)
    }

    pub fn load(path: &Path) -> Result<KinConfig, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        KinConfig::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// `--kin FILE`, or today's training without one.
    pub fn from_flag(path: Option<&Path>) -> Result<KinConfig, String> {
        path.map_or_else(|| Ok(KinConfig::default()), KinConfig::load)
    }
}

/// The kin knobs' registry rows (root `kin`; `lineages.*` is the lineage by index, in
/// [`Founder::ALL`] order). Training-side, like the two-layer `brain` table.
pub fn kin_rows() -> Vec<Row> {
    let share = |name: &'static str, what: &'static str| {
        Row::new(format!("kin.lineages.*.shares.{name}"), "fraction", Range::fraction(), what)
    };
    vec![
        share("calf", "KIN-TRAIN: share of each calf's own base score (E_end - E_start + E_given)/body_ref added to a body's training score; 0 = today"),
        share("mother", "KIN-TRAIN: share of its mother's own base score added to a body's training score; 0 = today"),
        share("sibling", "KIN-TRAIN: share of each sibling's (shared recorded mother id) own base score added to a body's training score; 0 = today"),
        share("packmate", "KIN-TRAIN: share of each packmate's own base score added to a body's training score; 0 = today"),
        Row::new("kin.lineages.*.twins.window_s", "s", Range::closed(1.0, 3600.0),
            "LIVE-TWINS: one twin window on the `twins` comparison, simulated seconds per copy"),
        Row::new("kin.lineages.*.twins.pairs", "count", Range::closed(1.0, 65536.0),
            "LIVE-TWINS: antithetic pairs per generation on the `twins` comparison"),
        Row::new("kin.lineages.*.twins.starts", "count", Range::closed(1.0, 4096.0),
            "LIVE-TWINS: distinct boundary starts each pair is measured on (at most the run's worlds)"),
        Row::new("kin.lineages.*.twins.nulls", "count", Range::closed(0.0, 4096.0),
            "LIVE-TWINS: null twins (both copies on one candidate) per generation, the determinism readout"),
        Row::new("kin.lineages.*.twins.carrier_share", "fraction", Range::fraction().open_lo(),
            "TWIN-MIX: share of the lineage's bodies at a twin's start drawn to carry the variant (the rest run the centre in both copies); 1 = all-sign twins"),
        Row::new("kin.lineages.*.twins.stranger_weight", "fraction", Range::fraction(),
            "TWIN-MIX: weight on the carriers' social effect on the lineage's other bodies; 0 = direct + kin-weighted relatives (topic 2), 1 = every body in full (all-sign)"),
        Row::new("kin.lineages.*.relatedness.founders", "fraction", Range::fraction(),
            "KIN-RAMP: relatedness of two bodies founded together as one family or pack (a shared founding mother id); read in relatedness mode"),
        Row::new("kin.lineages.*.relatedness.unknown_father", "fraction", Range::fraction(),
            "KIN-RAMP: relatedness of maternal siblings whose fathers are not recorded (0.5 full, 0.25 half); read in relatedness mode"),
    ]
    .into_iter()
    .chain(["calf", "mother", "sibling", "packmate", "other"].into_iter().map(|name| {
        Row::new(format!("kin.lineages.*.relatedness.weights.{name}"), "weight", Range::nonneg(),
            "KIN-RAMP: weight on this relation's relatedness in its target share (1 = the relatedness); `other` is kin with no roster relation")
    }))
    .chain(crate::es::voxel::pg::knobs::rows("kin.lineages.*.pg"))
    .collect()
}

/// The standalone table, root `kin`.
pub fn registry() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Registry::new("kin", kin_rows(), Vec::new(), Vec::new()))
}
