//! **Kin-weighted training** (KIN-TRAIN, the trainer half of package 8 of
//! `design/behaviour-ai-2026-10-11.md`; §0 topics 2 and 10, §10.3, §10.4, §11.7).
//!
//! - [`roster`]: who counts as whose relative over a window or episode.
//! - [`config`]: the per-lineage knobs: shares, the comparison switch, the brain stage.
//! - [`score`]: the kin-weighted score and its parts.
//! - [`compare`]: the comparison switch's scorers, family placement, the pair update.
//! - [`relatedness`]: relatedness from the recorded pedigree, and the kin terms' target
//!   shares (KIN-RAMP).
//! - [`matched`]: the matched-copies runner over any scene, and the null pair.
//! - [`twins`]: all-sign twins of a live world's boundary start (the `twins` comparison).
//! - [`stage`]: stage 1 (the top only) and stage 2 perturbations.
//! - [`checks`]: the frozen-brain noise, signal and held-out checks a run switches on.

pub mod checks;
pub mod compare;
pub mod config;
pub mod matched;
pub mod relatedness;
pub mod roster;
pub mod score;
pub mod stage;
pub mod twins;

#[cfg(test)]
mod relatedness_tests;
#[cfg(test)]
mod tests;

pub use compare::{PairScores, ascend_pairs, place_families};
pub use config::{BrainStage, Comparison, KinConfig, KinMode, KinShares, KinTargets, KinWeights, LineageKin, TwinKnobs};
pub use roster::{KinRecord, Relation, Roster};
pub use relatedness::Pedigree;
pub use score::{KinParts, kin_scores};
