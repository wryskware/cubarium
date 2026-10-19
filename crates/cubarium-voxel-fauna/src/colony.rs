//! **The tree-guard colony** (`design/colony-plan-2026-10-18.md`): one sessile body per
//! colony, of [`Founder::Colony`](crate::Founder::Colony) (a placeholder identifier until
//! Wrysk names the lineage, plan §12.1), anchored to its larva host ([`crate::Anchor`]).
//!
//! COLONY C1 built the identity and the inert anchored body: the body never moves, and no
//! shared phase, sense or rule of another body sees it ([`crate::anchored`]).
//!
//! COLONY C2 is its physiology, a three-line budget on the larva field's clock (plan §3):
//! - **kills**: every colony reaching a larva host has a per-larva hazard ([`hazards`], the
//!   Holling form the model was calibrated on); the host loses `1 − exp(−Σh·dt)` of every
//!   cohort, eggs included ([`crate::larva::colony_take`]), split among the colonies by
//!   hazard, so the step is order-free;
//! - **brood**: `colony_yield` of a kill's organic matter (and the top-up) enters a 3-stage
//!   brood of `brood_s / 3` each, whose last stage becomes workers; what a kill does not make
//!   brood goes to the host's litter;
//! - **top-up**: sap from a vaulttree's reserve ([`Flora::take_sap`]) or fruit off its vine,
//!   `sap_workers_per_m2 × leaf area × worker_death_per_s` workers' worth a second;
//! - **turnover**: `worker_death_per_s` of the workers die to the host's litter; a colony
//!   under its floor (`min_workers`) departs `Starved` by the shared deaths path, its corpse
//!   to the same litter. No respiration: matter only moves, in all three currencies.
//!
//! COLONY C3 is its breeding: per-host world founding ([`found`]), the swarm pool (above
//! `split_workers` while an unguarded host is in bud range), the bud (a daughter of
//! `found_workers` with `mother` set, to the nearest unguarded host) and the abscond when its
//! host is gone (at least `found_workers`: it moves; else it dies `Starved`, counted
//! `died_host_lost`).
//!
//! COLONY C4 (defence) and C5 (the colony's controller samples, observation and intent
//! record) build on the marked hooks; until then the phase runs the heuristic's defaults
//! (forage spread over its reach, release a full pool) and its controller is not sampled.

use std::collections::{BTreeMap, BTreeSet};

use cubarium_voxel::{DT, VoxelView, World};
use cubarium_voxel_flora::{DepositKind, Flora, FloraView, Site, Taken, VineId};
use serde::{Deserialize, Serialize};

use crate::larva::{Books, LarvaHost};
use crate::{Anchor, Animal, Departure, Fauna, FaunaConfig, Founder, Pose};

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
    /// **World founding's switch** (COLONY C3, [`crate::Founding::PerHost`]): a fresh world
    /// puts one colony on every crowned vaulttree and uncovered big vine. On by default (the
    /// coordinator's call 2026-10-18: the colonies are the bellwing's decided regulator,
    /// with its larval background death at 0.3/h); off for colony-off experiments.
    pub found_per_host: bool,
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
            // Derived (plan §3, `runs/bw-colony/read.txt` §1): a foliage unit is 0.42 kg of
            // leaf (`foliage_kg_per_unit`, flora `vaulttree()`) at SLA 13 m²/kg, so a full
            // 6.5-m vaulttree's 4.2 kg is 55 m².
            leaf_m2_per_foliage: 0.42 * 13.0,
            bud_range_m: 0.0,
            big_vine_leaf: 0.5,
            defend_cost: 0.0,
            found_per_host: true,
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

/// **A colony's brood and swarm pool** ([`Animal::colony`]), in all three currencies:
/// `brood[0..3]` the three brood stages (a kill or a top-up enters stage 0; stage 2 matures
/// into workers), `pool` the workers set aside for its next bud. Zero for every other body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColonyStores {
    pub brood: [Books; 3],
    pub pool: Books,
}

impl ColonyStores {
    /// The brood, the three stages summed.
    pub fn brood_total(&self) -> Books {
        let mut t = Books::default();
        for b in &self.brood {
            add(&mut t, *b);
        }
        t
    }

    /// Brood and pool: what the colony holds beyond its workers.
    pub fn total(&self) -> Books {
        let mut t = self.brood_total();
        add(&mut t, self.pool);
        t
    }
}

fn add(t: &mut Books, b: Books) {
    t.organic += b.organic;
    t.mineral += b.mineral;
    t.energy += b.energy;
}

fn scaled(b: Books, f: f64) -> Books {
    Books { organic: b.organic * f, mineral: b.mineral * f, energy: b.energy * f }
}

fn minus(a: Books, b: Books) -> Books {
    Books { organic: a.organic - b.organic, mineral: a.mineral - b.mineral, energy: a.energy - b.energy }
}

fn books_of(t: Taken) -> Books {
    Books { organic: t.organic, mineral: t.mineral, energy: t.energy }
}

fn taken_of(b: Books) -> Taken {
    Taken { organic: b.organic.max(0.0), mineral: b.mineral.max(0.0), energy: b.energy.max(0.0) }
}

/// The colony's brood, organic (the three stages summed).
pub fn brood(a: &Animal) -> f64 {
    a.colony.brood_total().organic
}

/// The colony's swarm pool, organic.
pub fn swarm_pool(a: &Animal) -> f64 {
    a.colony.pool.organic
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

/// A colony body: anchored, of the colony lineage.
fn is_colony(a: &Animal) -> bool {
    crate::anchored(a) && a.founder == Some(Founder::Colony)
}

/// **Where a nest on `host` stands** (plan §2): a vaulttree's column centre at mid-crown
/// height ([`crate::larva::crown_band`]), on the stand's site; a vine's root face. `None`
/// when the host is gone or a stand has no crown.
pub(crate) fn anchor_pose(fv: &FloraView<'_>, host: LarvaHost, voxel_m: f64) -> Option<(Site, Pose)> {
    match host {
        LarvaHost::Stand(id) => {
            let s = fv.stands.iter().find(|s| s.id == id)?;
            let (lo, hi) = crate::larva::crown_band(fv, s)?;
            Some((s.site, Pose { y_m: 0.5 * (lo + hi), ..Pose::at_site(s.site, voxel_m) }))
        }
        LarvaHost::Vine(id) => {
            let root = fv.cover.vine(id)?.root;
            Some((root, Pose::at_site(root, voxel_m)))
        }
    }
}

/// **Whether a colony's host still stands** (plan §2): its stand alive and still a crowned
/// vaulttree (`profile_stage ≥ 1`), however stripped; its vine not cleared.
fn host_stands(fv: &FloraView<'_>, host: LarvaHost) -> bool {
    match host {
        LarvaHost::Stand(id) => fv
            .stands
            .iter()
            .any(|s| s.id == id && s.species == crate::larva::STAND_HOST && s.profile_stage >= 1),
        LarvaHost::Vine(id) => fv.cover.vine(id).is_some(),
    }
}

/// Every vine's leafy leaf (Σ leafiness × `leaf_mass`), in one pass over the cover.
fn vine_leaf(fv: &FloraView<'_>) -> BTreeMap<VineId, f64> {
    let leaf_mass = fv.config.latticevine.leaf_mass;
    let mut out: BTreeMap<VineId, f64> = BTreeMap::new();
    for f in fv.cover.iter() {
        if f.leafiness > 0.0 {
            *out.entry(f.owner).or_default() += f.leafiness * leaf_mass;
        }
    }
    out
}

/// A host's leaf, foliage units: a stand's edible foliage, a vine's leafy leaf.
fn host_leaf(fv: &FloraView<'_>, vines: &BTreeMap<VineId, f64>, host: LarvaHost) -> f64 {
    match host {
        LarvaHost::Stand(id) => fv.stands.iter().find(|s| s.id == id).map_or(0.0, |s| fv.edible_foliage(s)),
        LarvaHost::Vine(id) => vines.get(&id).copied().unwrap_or(0.0),
    }
}

/// Wrapped horizontal distance between two sites' column centres, metres (`x` wraps).
fn site_distance(a: Site, b: Site, voxel_m: f64, ring: f64) -> f64 {
    let dx = ((f64::from(a.x) - f64::from(b.x)) * voxel_m).rem_euclid(ring.max(f64::MIN_POSITIVE));
    let dx = dx.min(ring - dx).max(0.0);
    let dz = (f64::from(a.z) - f64::from(b.z)) * voxel_m;
    dx.hypot(dz)
}

/// **The hosts a colony may guard** (plan §4): every crowned vaulttree with leaf
/// ([`crate::larva::stand_hosts`]), and every non-dormant **big** latticevine, one whose
/// leafy leaf is at least `big_vine_leaf` × the mean edible foliage of the crowned
/// vaulttrees (with no crowned vaulttree there is no mean, and no vine is big). Each with
/// its site (a vine's root) and its leaf, in host order.
fn guardable(fv: &FloraView<'_>, t: &ColonyTable, vines: &BTreeMap<VineId, f64>) -> Vec<(LarvaHost, Site, f64)> {
    let mut out = Vec::new();
    let mut crowned = 0.0;
    let mut n = 0usize;
    for s in fv.stands.iter().filter(|s| crate::larva::stand_hosts(fv, s)) {
        let leaf = fv.edible_foliage(s);
        crowned += leaf;
        n += 1;
        out.push((LarvaHost::Stand(s.id), s.site, leaf));
    }
    if n > 0 {
        let big = t.big_vine_leaf.max(0.0) * crowned / n as f64;
        for (&id, &leaf) in vines {
            let Some(v) = fv.cover.vine(id) else { continue };
            if !v.dormant && leaf > 0.0 && leaf >= big {
                out.push((LarvaHost::Vine(id), v.root, leaf));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The nearest host of `targets` no colony guards, within `bud_range_m` of `from` (0:
/// anywhere), ties to the lower host: where a bud or an abscond goes.
fn nearest_unguarded(
    targets: &[(LarvaHost, Site, f64)],
    guarded: &BTreeSet<LarvaHost>,
    from: Site,
    t: &ColonyTable,
    voxel_m: f64,
    ring: f64,
) -> Option<LarvaHost> {
    targets
        .iter()
        .filter(|(h, _, _)| !guarded.contains(h))
        .map(|(h, s, _)| (site_distance(from, *s, voxel_m, ring), *h))
        .filter(|(d, _)| !(t.bud_range_m > 0.0) || *d <= t.bud_range_m)
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, h)| h)
}

/// **Each colony's hazards** (plan §3), at the layer's state now: for colony body `i`, every
/// larva host in its reach (site within `forage_m` of its nest) and its per-larva hazard per
/// second, `h = eff · a · W / (LA + a · Th · Σ eff·L)` — the plan's
/// `eff · a · W / LA / (1 + a · Th · Σ eff·L / LA)` multiplied through by `LA`, so a
/// stripped home (`LA` 0) leaves it handling-bound and finite. `eff` is 1 on its own host
/// and `vine_efficiency` on any other, `W` its workers, `LA` its home host's leaf area
/// (leaf × `leaf_m2_per_foliage`), `L` each host's larvae, eggs included. Colonies in `skip`
/// take nothing.
///
/// COLONY C5: a forage subject's `focus` weights its host here; with none (or focus 0) this
/// is exactly the model's rule, the heuristic's default.
fn hunts(fauna: &Fauna, fv: &FloraView<'_>, skip: &BTreeSet<u64>) -> Vec<(usize, Vec<(LarvaHost, f64)>)> {
    let Some((ring, v)) = fauna.world_geometry else { return Vec::new() };
    let t = fauna.config.colony;
    let a_s = t.attack_m2_per_h.max(0.0) / 3600.0;
    let th = t.handling_s.max(0.0);
    let hosts: Vec<(LarvaHost, Site, f64)> = fauna.larvae.hosts().map(|(k, h)| (*k, h.site, h.count())).collect();
    if hosts.is_empty() {
        return Vec::new();
    }
    let vines = if fauna.animals.iter().any(|a| is_colony(a) && matches!(a.anchor, Some(Anchor { host: LarvaHost::Vine(_) }))) {
        vine_leaf(fv)
    } else {
        BTreeMap::new()
    };
    let mut out = Vec::new();
    for (i, a) in fauna.animals.iter().enumerate() {
        let Some(Anchor { host: home }) = a.anchor else { continue };
        if !is_colony(a) || skip.contains(&a.id) {
            continue;
        }
        let w = workers(&fauna.config, a);
        let reach: Vec<(LarvaHost, f64, f64)> = hosts
            .iter()
            .filter(|(_, s, _)| site_distance(a.site, *s, v, ring) <= t.forage_m)
            .map(|&(k, _, n)| (k, if k == home { 1.0 } else { t.vine_efficiency.max(0.0) }, n))
            .collect();
        if reach.is_empty() {
            continue;
        }
        let la = host_leaf(fv, &vines, home) * t.leaf_m2_per_foliage.max(0.0);
        let load: f64 = reach.iter().map(|&(_, eff, n)| eff * n).sum();
        let denom = la + a_s * th * load;
        let h: Vec<(LarvaHost, f64)> = reach
            .iter()
            .map(|&(k, eff, _)| (k, if denom > 0.0 && w > 0.0 { eff * a_s * w / denom } else { 0.0 }))
            .collect();
        out.push((i, h));
    }
    out
}

/// Each colony reaching `host` and its per-larva hazard `h_c` per second (plan §3), at the
/// current state: what the colony step takes `1 − exp(−Σ h_c · dt)` of every cohort on `host`
/// by, split by `h_c / Σ h_c`.
pub fn hazards(fauna: &Fauna, fv: &FloraView<'_>, host: LarvaHost) -> Vec<(u64, f64)> {
    hunts(fauna, fv, &BTreeSet::new())
        .into_iter()
        .filter_map(|(i, h)| h.iter().find(|(k, _)| *k == host).map(|(_, x)| (fauna.animals[i].id, *x)))
        .collect()
}

/// Matter out of a colony to the litter of its nest's site, booked in the colony's books
/// (`turnover` or `excess`) and on the layer's boundary.
fn to_litter(fauna: &mut Fauna, flora: &mut Flora, site: Site, b: Books, turnover: bool) {
    let t = taken_of(b);
    if !(t.organic > 0.0 || t.mineral > 0.0 || t.energy > 0.0) {
        return;
    }
    let l = &mut fauna.ledger.colony;
    if turnover {
        l.turnover_out.add(t);
    } else {
        l.excess_out.add(t);
    }
    fauna.book_deposit(flora, site, DepositKind::Litter, t);
}

/// The colony's decision at a sample (COLONY C5's hook): today the heuristic's default for
/// every colony — forage spread over its reach (no focus), no defence, and release a pool
/// that holds `found_workers` toward the nearest unguarded host. C5 samples the colony's
/// controller here (the brain's or `ColonyKeeper`'s answer, its intent gating each action),
/// and C4 reads its `defend` from it.
#[derive(Clone, Copy, Debug)]
struct Policy {
    release: bool,
}

fn policy(fauna: &Fauna, i: usize) -> Policy {
    let _ = (fauna, i);
    Policy { release: true }
}

/// **The colony phase** (colony plan §3-§6), called by `step::reproduce` right after the
/// larva field steps (and with births off, where only the buds wait): on the larva field's
/// clock, in order —
/// 1. **host loss**: a colony whose host is gone absconds to the nearest unguarded host if
///    it holds at least `found_workers`, else its matter goes to the litter and it departs
///    `Starved` in the deaths that follow (counted `died_host_lost`);
/// 2. **kills**: every host's take at the hazards of the state before any take
///    ([`hazards`]), split by hazard;
/// 3. per colony: the **brood** matures a stage, the kill's `colony_yield` and the
///    **top-up** enter it (mineral over the colony's `n_tissue`, and the rest of a kill, to
///    the litter), the **turnover** goes to the litter, the excess over `split_workers`
///    flows to the **pool** while an unguarded host is in bud range, and a pool of
///    `found_workers` **buds** a daughter into `newborns` (births on).
///
/// A no-op off its clock and in any world without a colony body.
///
/// COLONY C4: the defence. COLONY C5: the controller samples and the intent record.
pub fn step(fauna: &mut Fauna, view: &VoxelView<'_>, flora: &mut Flora, newborns: &mut Vec<Animal>) {
    if !fauna.animals.iter().any(is_colony) {
        return;
    }
    let s = stride_ticks(&fauna.config);
    if fauna.tick % s != 0 {
        return;
    }
    let dt = s as f64 * DT;
    let v = view.config.voxel_m;
    let ring = f64::from(view.config.width) * v;
    fauna.world_geometry = Some((ring, v));
    let t = fauna.config.colony;
    let core = fauna.config.founder(Founder::Colony).core;
    let n_tissue = core.n_tissue.max(0.0);
    let wo = t.worker_organic;

    // The hosts a colony could move to, read once (lazily: only a bud or an abscond needs
    // them), and the hosts guarded now.
    let mut targets: Option<Vec<(LarvaHost, Site, f64)>> = None;
    let targets_of = |flora: &Flora, targets: &mut Option<Vec<(LarvaHost, Site, f64)>>| {
        if targets.is_none() {
            let fv = flora.view();
            *targets = Some(guardable(&fv, &t, &vine_leaf(&fv)));
        }
    };
    let mut guarded: BTreeSet<LarvaHost> =
        fauna.animals.iter().filter(|a| is_colony(a)).filter_map(|a| a.anchor.map(|x| x.host)).collect();

    // 1. Host loss.
    let mut lost: BTreeSet<u64> = BTreeSet::new();
    for i in 0..fauna.animals.len() {
        let a = fauna.animals[i];
        let Some(Anchor { host }) = a.anchor else { continue };
        if !is_colony(&a) || host_stands(&flora.view(), host) {
            continue;
        }
        guarded.remove(&host);
        let to = if a.body >= t.found_workers * wo {
            targets_of(flora, &mut targets);
            nearest_unguarded(targets.as_deref().unwrap_or(&[]), &guarded, a.site, &t, v, ring)
        } else {
            None
        };
        if let Some((to, (site, pose))) = to.and_then(|h| anchor_pose(&flora.view(), h, v).map(|p| (h, p))) {
            let b = &mut fauna.animals[i];
            b.anchor = Some(Anchor { host: to });
            b.site = site;
            b.pose = Pose { heading_rad: b.pose.heading_rad, ..pose };
            guarded.insert(to);
            fauna.ledger.colony.absconds += 1;
        } else {
            // Too small to move, or nowhere to go: its workers, brood and pool to the litter
            // of its old site, and the shared deaths take it `Starved` (plan §12.5).
            let all = Books { organic: a.body, mineral: a.mineral, energy: a.energy };
            let mut all = all;
            add(&mut all, a.colony.total());
            to_litter(fauna, flora, a.site, all, true);
            let b = &mut fauna.animals[i];
            b.body = 0.0;
            b.mineral = 0.0;
            b.energy = 0.0;
            b.colony = ColonyStores::default();
            fauna.ledger.colony.died_host_lost += 1;
            lost.insert(a.id);
        }
    }

    // 2. Kills, order-free: every hazard read before any take.
    let mut kills: BTreeMap<usize, Books> = BTreeMap::new();
    {
        let fv = flora.view();
        let hunts = hunts(fauna, &fv, &lost);
        let mut by_host: BTreeMap<LarvaHost, Vec<(usize, f64)>> = BTreeMap::new();
        for (i, hs) in &hunts {
            for &(k, h) in hs {
                if h > 0.0 {
                    by_host.entry(k).or_default().push((*i, h));
                }
            }
        }
        for (host, takers) in by_host {
            let sum: f64 = takers.iter().map(|(_, h)| h).sum();
            let fraction = -(-sum * dt).exp_m1();
            let Some(got) = crate::larva::colony_take(fauna, host, fraction) else { continue };
            for (i, h) in takers {
                add(kills.entry(i).or_default(), scaled(books_of(got), h / sum));
            }
        }
    }

    // 3. Each colony's budget, in id order.
    let mature = if t.brood_s > 0.0 { -(-3.0 * dt / t.brood_s).exp_m1() } else { 1.0 };
    let die = -(-t.worker_death_per_s.max(0.0) * dt).exp_m1();
    let swarm = -(-t.swarm_per_h.max(0.0) / 3600.0 * dt).exp_m1();
    let vines = if fauna.animals.iter().any(|a| is_colony(a) && matches!(a.anchor, Some(Anchor { host: LarvaHost::Vine(_) }))) {
        vine_leaf(&flora.view())
    } else {
        BTreeMap::new()
    };
    for i in 0..fauna.animals.len() {
        let a = fauna.animals[i];
        let Some(Anchor { host: home }) = a.anchor else { continue };
        if !is_colony(&a) || lost.contains(&a.id) {
            continue;
        }
        let site = a.site;
        let mut c = a.colony;
        let mut body = Books { organic: a.body, mineral: a.mineral, energy: a.energy };
        // The brood matures one stage: stage 2 into workers.
        let moved = c.brood.map(|b| scaled(b, mature));
        add(&mut body, moved[2]);
        c.brood[2] = minus(c.brood[2], moved[2]);
        add(&mut c.brood[2], moved[1]);
        c.brood[1] = minus(c.brood[1], moved[1]);
        add(&mut c.brood[1], moved[0]);
        c.brood[0] = minus(c.brood[0], moved[0]);
        // The kill: its yield into the brood, its mineral up to the colony's tissue, its
        // energy pro rata; the rest to the litter.
        let mut excess = Books::default();
        let into_brood = |c: &mut ColonyStores, excess: &mut Books, got: Books, yield_: f64| {
            let o = (yield_ * got.organic).max(0.0);
            let m = got.mineral.min(n_tissue * o).max(0.0);
            let e = if got.organic > 0.0 { (got.energy * o / got.organic).min(got.energy).max(0.0) } else { 0.0 };
            let b = Books { organic: o, mineral: m, energy: e };
            add(&mut c.brood[0], b);
            add(excess, minus(got, b));
        };
        if let Some(&got) = kills.get(&i) {
            into_brood(&mut c, &mut excess, got, t.colony_yield.clamp(0.0, 1.0));
        }
        // The top-up: sap from its vaulttree's reserve, fruit off its vine's faces.
        let la = {
            let fv = flora.view();
            host_leaf(&fv, &vines, home) * t.leaf_m2_per_foliage.max(0.0)
        };
        let want = t.sap_workers_per_m2.max(0.0) * la * t.worker_death_per_s.max(0.0) * wo * dt;
        if want > 0.0 {
            let got = match home {
                LarvaHost::Stand(_) => flora.take_sap(site, want).map(|g| (g, true)),
                LarvaHost::Vine(id) => {
                    let faces: Vec<_> = flora.view().cover.iter().filter(|f| f.owner == id).map(|f| f.face).collect();
                    flora.take_fruit_patch(&faces, want).map(|g| (g, false))
                }
            };
            if let Some((g, sap)) = got {
                let l = &mut fauna.ledger;
                l.eaten_organic_in += g.organic;
                l.eaten_mineral_in += g.mineral;
                l.eaten_energy_in += g.energy;
                if sap {
                    l.colony.sap_in.add(g);
                } else {
                    l.eaten_by_food[crate::Food::Fruit.index()] += g.organic;
                    l.colony.fruit_in.add(g);
                }
                into_brood(&mut c, &mut excess, books_of(g), 1.0);
            }
        }
        to_litter(fauna, flora, site, excess, false);
        // The turnover: workers die to the litter, their mineral and energy pro rata.
        let dead = scaled(body, die);
        body = minus(body, dead);
        to_litter(fauna, flora, site, dead, true);
        // The pool: the excess over the split, while an unguarded host is in bud range.
        let w = if wo > 0.0 { body.organic / wo } else { 0.0 };
        let mut bud_to = None;
        if w > t.split_workers || c.pool.organic > 0.0 {
            targets_of(flora, &mut targets);
            bud_to = nearest_unguarded(targets.as_deref().unwrap_or(&[]), &guarded, site, &t, v, ring);
        }
        if w > t.split_workers && bud_to.is_some() && body.organic > 0.0 {
            let share = ((w - t.split_workers) * swarm * wo / body.organic).clamp(0.0, 1.0);
            let flow = scaled(body, share);
            body = minus(body, flow);
            add(&mut c.pool, flow);
        }
        {
            let b = &mut fauna.animals[i];
            b.body = body.organic;
            b.mineral = body.mineral;
            b.energy = body.energy;
            b.colony = c;
        }
        // The bud: a pool of `found_workers` founds a daughter on the nearest unguarded host.
        let found = t.found_workers * wo;
        let Some(to) = bud_to else { continue };
        if !fauna.births_enabled || !policy(fauna, i).release || !(found > 0.0) || c.pool.organic < found * (1.0 - 1e-12) {
            continue;
        }
        let Some((dsite, dpose)) = anchor_pose(&flora.view(), to, v) else { continue };
        let share = (found / c.pool.organic).min(1.0);
        let mut parcel = scaled(c.pool, share);
        parcel.organic = found.min(c.pool.organic);
        c.pool = minus(c.pool, parcel);
        if share >= 1.0 {
            c.pool = Books::default();
        }
        let mother = {
            let b = &mut fauna.animals[i];
            b.colony = c;
            b.reproduction.given += parcel.organic;
            b.id
        };
        if let Some(r) = &mut fauna.census_readout {
            r.organic_given[Founder::Colony.index()] += parcel.organic;
        }
        let mut d = crate::step::newborn(
            fauna,
            (crate::Species::Frondgrazer, Some(Founder::Colony)),
            (dsite, dpose),
            parcel.organic,
            taken_of(parcel),
            core.lifespan_median_s,
        );
        d.anchor = Some(Anchor { host: to });
        d.mother = Some(mother);
        newborns.push(d);
        guarded.insert(to);
        fauna.ledger.colony.buds += 1;
    }
}

/// **A colony's corpse** (plan §2, from the shared deaths path): its workers, brood and pool
/// to its host site's litter, whole; no carrion and no carcass record, so nothing
/// scavenges it. The death booked as any body's.
pub(crate) fn bury(fauna: &mut Fauna, flora: &mut Flora, a: &Animal, cause: Departure) {
    let corpse = Taken { organic: a.stored_organic(), mineral: a.stored_mineral(), energy: a.stored_energy() };
    fauna.book_deposit(flora, a.site, DepositKind::Litter, corpse);
    fauna.ledger.deaths += 1;
    fauna.book_departure(a, cause);
}

/// **World founding** ([`Fauna::found_colonies`], [`crate::Founding::PerHost`], plan §4): a
/// colony of `world_found_workers` on every crowned vaulttree, then on every big vine (the
/// leafiest first) with no nest within `forage_m` of its root. How many were founded.
pub(crate) fn found(fauna: &mut Fauna, world: &World, flora: &Flora) -> usize {
    let t = fauna.config.colony;
    let c = world.config();
    let v = c.voxel_m;
    let ring = f64::from(c.width) * v;
    let fv = flora.view();
    let mut cands = guardable(&fv, &t, &vine_leaf(&fv));
    // Trees first (host order), then vines by leaf, leafiest first.
    cands.sort_by(|a, b| {
        let vine = |h: &LarvaHost| matches!(h, LarvaHost::Vine(_));
        vine(&a.0).cmp(&vine(&b.0)).then(if vine(&a.0) { b.2.total_cmp(&a.2) } else { std::cmp::Ordering::Equal }).then(a.0.cmp(&b.0))
    });
    let mut guarded: BTreeSet<LarvaHost> =
        fauna.animals.iter().filter(|a| is_colony(a)).filter_map(|a| a.anchor.map(|x| x.host)).collect();
    let mut nests: Vec<Site> = fauna.animals.iter().filter(|a| is_colony(a)).map(|a| a.site).collect();
    let mut n = 0;
    for (host, site, _) in cands {
        if guarded.contains(&host) {
            continue;
        }
        if matches!(host, LarvaHost::Vine(_)) && nests.iter().any(|s| site_distance(*s, site, v, ring) <= t.forage_m) {
            continue;
        }
        let start = ColonyStart { workers: t.world_found_workers, pool_workers: 0.0 };
        if let Some(id) = fauna.introduce_colony(world, flora, host, start) {
            let _ = fauna.install_founder_controller(id, Founder::Colony);
            guarded.insert(host);
            nests.push(site);
            n += 1;
        }
    }
    n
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
