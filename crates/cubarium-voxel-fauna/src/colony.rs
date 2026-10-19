//! **The tree-guard colony** (`design/colony-plan-2026-10-18.md`): one sessile body per
//! colony, of [`Founder::Colony`](crate::Founder::Colony) (a placeholder identifier until
//! Wrysk names the lineage, plan §12.1), anchored to its larva host ([`crate::Anchor`]).
//!
//! COLONY C1 builds the identity and the inert anchored body: the body never moves, and no
//! shared phase, sense or rule of another body sees it ([`crate::anchored`]). The colony's own
//! phase, its numbers and its readers are declared here with their final signatures; the
//! later packages fill them (each stub is marked `COLONY C2`…`C5`). Every stub an ordinary
//! world can reach is a no-op, so a world with no colony body steps exactly as before.

use cubarium_voxel::{DT, VoxelView};
use cubarium_voxel_flora::{Flora, FloraView};
use serde::{Deserialize, Serialize};

use crate::larva::{Books, LarvaHost};
use crate::{Animal, Fauna, FaunaConfig};

/// **The colony's numbers** (`fauna.colony.*`, colony plan §3), one table for the lineage as
/// `fauna.predation.*` is. The defaults are the plan's model values; every one is a
/// placeholder. COLONY C2: the registry rows and the step that reads them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColonyTable {
    /// Search rate per worker, leaf square metres an hour (the Holling `a`).
    pub attack_m2_per_h: f64,
    /// Handling time per larva, seconds (the Holling `Th`).
    pub handling_s: f64,
    /// Brood made per organic unit of larva killed (≡ 4 workers per larva).
    pub colony_yield: f64,
    /// One worker's organic matter, org-units: the body is `workers × worker_organic`.
    pub worker_organic: f64,
    /// Worker turnover, per second (0.5 an hour): the colony's upkeep.
    pub worker_death_per_s: f64,
    /// The brood lag, seconds: three stages of `brood_s / 3`.
    pub brood_s: f64,
    /// The sap or fruit top-up, workers per leaf square metre of the home host.
    pub sap_workers_per_m2: f64,
    /// Its reach: every larva host within this many metres of the nest, wrapped horizontally.
    pub forage_m: f64,
    /// Its efficiency on a host in reach other than its own.
    pub vine_efficiency: f64,
    /// The floor, workers: `body_min` is `min_workers × worker_organic`.
    pub min_workers: f64,
    /// Above this many workers its excess fills the swarm pool.
    pub split_workers: f64,
    /// A pool of this many workers founds one daughter.
    pub found_workers: f64,
    /// A world-founded colony's workers.
    pub world_found_workers: f64,
    /// The share of the excess over `split_workers` moved to the pool an hour.
    pub swarm_per_h: f64,
    /// The home crown's foliage fraction under which the heuristic defends a bitten crown.
    pub deter_below: f64,
    /// The share of a foliage bite a defended crown withholds.
    pub deter: f64,
    /// Leaf square metres per unit of edible foliage (a full vaulttree is ~55 m²).
    pub leaf_m2_per_foliage: f64,
    /// How far a bud may go, metres; 0 is anywhere, nearest first.
    pub bud_range_m: f64,
    /// A latticevine is big enough to found on at this leaf over the mean crowned
    /// vaulttree's edible foliage.
    pub big_vine_leaf: f64,
    /// Workers lost per deterred bite (plan §12, decision 3).
    pub defend_cost: f64,
}

impl Default for ColonyTable {
    fn default() -> ColonyTable {
        ColonyTable {
            attack_m2_per_h: 0.12,
            handling_s: 360.0,
            colony_yield: 0.13,
            worker_organic: 1.3e-4,
            worker_death_per_s: 1.39e-4,
            brood_s: 3600.0,
            sap_workers_per_m2: 0.4,
            forage_m: 6.0,
            vine_efficiency: 0.5,
            min_workers: 5.0,
            split_workers: 150.0,
            found_workers: 20.0,
            world_found_workers: 100.0,
            swarm_per_h: 0.1,
            deter_below: 0.4,
            deter: 0.5,
            // COLONY C2: derived from a full vaulttree's edible foliage (plan §3: 55 m²).
            leaf_m2_per_foliage: 1.0,
            bud_range_m: 0.0,
            big_vine_leaf: 0.5,
            defend_cost: 0.0,
        }
    }
}

/// How a colony starts ([`Fauna::introduce_colony`]): its workers and its swarm pool's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColonyStart {
    pub workers: f64,
    pub pool_workers: f64,
}

/// **The colonies' books** ([`crate::FaunaLedger::colony`]), cumulative.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColonyLedger {
    /// The top-ups into brood: sap from a stand's reserve, fruit from a vine's faces.
    pub sap_in: Books,
    pub fruit_in: Books,
    /// Dead workers to the host's litter.
    pub turnover_out: Books,
    /// A kill's matter not made brood, to the host's litter.
    pub excess_out: Books,
    pub buds: u64,
    pub absconds: u64,
    pub died_host_lost: u64,
    pub bites_deterred: u64,
}

/// **The colony phase's clock**, ticks: the larva field's `step_s` (10 s), at least one.
pub fn stride_ticks(config: &FaunaConfig) -> u64 {
    let step_s = config
        .founder(crate::Founder::Bellwing)
        .larva
        .map_or(crate::larva::Larva::BELLWING.step_s, |t| t.step_s);
    cubarium_voxel::ticks_at_least_one(step_s.max(DT))
}

/// **The colony phase** (colony plan §3-§6), called by `step::reproduce` right after the
/// larva field steps: samples the colonies' controllers, takes, grows, turns over, defends,
/// swarms, buds (daughters into `newborns`) and absconds; a no-op off its clock.
///
/// COLONY C2: the take, the brood, the turnover and the top-up. COLONY C3: the pool, the
/// buds and the abscond. COLONY C4: the defence. COLONY C5: the controller samples and the
/// intent record. Until then it does nothing, for any world.
pub fn step(fauna: &mut Fauna, view: &VoxelView<'_>, flora: &mut Flora, newborns: &mut Vec<Animal>) {
    let _ = (fauna, view, flora, newborns);
}

/// The colony's brood, organic (the three stages summed). COLONY C2: no brood yet.
pub fn brood(a: &Animal) -> f64 {
    let _ = a;
    0.0
}

/// The colony's swarm pool, organic. COLONY C2: no pool yet.
pub fn swarm_pool(a: &Animal) -> f64 {
    let _ = a;
    0.0
}

/// Its workers: `body / worker_organic`.
pub fn workers(config: &FaunaConfig, a: &Animal) -> f64 {
    let w = config.colony.worker_organic;
    if w > 0.0 { a.body / w } else { 0.0 }
}

/// **The trainer's `E` for a colony**: body + brood + swarm pool, organic units.
pub fn energy(a: &Animal) -> f64 {
    a.body + brood(a) + swarm_pool(a)
}

/// Each colony reaching `host` and its per-larva hazard `h_c` per second (plan §3).
/// COLONY C2: none yet.
pub fn hazards(fauna: &Fauna, fv: &FloraView<'_>, host: LarvaHost) -> Vec<(u64, f64)> {
    let _ = (fauna, fv, host);
    Vec::new()
}

/// Whether the colony defends its crown now (held intent `defend`, a nonzero `defend`
/// action). COLONY C4: never yet.
pub fn defending(a: &Animal) -> bool {
    let _ = a;
    false
}

/// The home crown's foliage fraction (§5's `Home` module): foliage over `alpha · wood`.
/// COLONY C4: not read yet.
pub fn foliage_fraction(fv: &FloraView<'_>, host: LarvaHost) -> Option<f64> {
    let _ = (fv, host);
    None
}
