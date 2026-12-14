//! **The tree-guard colony** (`design/colony-plan-2026-10-18.md`): one sessile body per
//! colony, of [`Founder::Colony`](crate::Founder::Colony) (a placeholder identifier until
//! Wrysk names the lineage, plan §12.1), anchored to its larva host ([`crate::Anchor`]).
//!
//! COLONY C1 built the identity and the inert anchored body: the body never moves, and no
//! shared phase, sense or rule of another body sees it ([`crate::anchored`]).
//!
//! COLONY C2 is its physiology, a three-line budget on the larva field's clock (plan §3):
//! - **kills**: the colony whose territory holds a larva host ([`territories`]) has a
//!   per-larva hazard on it ([`hazards`], the Holling form the model was calibrated on); the
//!   host loses `1 − exp(−Σh·dt)` of every cohort, eggs included
//!   ([`crate::larva::colony_take`]), split among the colonies by hazard, so the step is
//!   order-free;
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
//! COLONY C4 is its defence: while it holds `defend`, a foliage bite at its crown shrinks by
//! `1 − deter · defend` (the third factor of `step::browse_factors`, so the browser's offer
//! and its giving-up rule feel it), each deterred bite costing `defend_cost` workers;
//! seedporters are never deterred ([`guard_of`]).
//!
//! COLONY C5 is its mind: the phase builds its own observation (the manifest's 76 inputs,
//! Host slots of its territory nearest first with the home host first), samples its controller on its period
//! (a brain's [`crate::Controller::decide`] with the Host slots as place rows, or
//! [`crate::ColonyKeeper`]), writes its intent record, and gates each action by the held
//! intent: `focus` under forage ([`hunts`]), `defend` under defend, the release under bud
//! (valid only with a full pool and an unguarded host in range).

use std::collections::{BTreeMap, BTreeSet};

use cubarium_voxel::{DT, VoxelView, World};
use cubarium_voxel_flora::{DepositKind, Flora, FloraView, Site, Taken, VineId};
use serde::{Deserialize, Serialize};

use crate::larva::{Books, LarvaHost};
use crate::{Anchor, Animal, Departure, FaunaConfig, Founder, Pose};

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
    /// Its reach: every larva host within this many metres of the nest, wrapped horizontally,
    /// that no nearer colony holds ([`territories`]).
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
    /// A latticevine is big enough to found on at this leaf over a full vaulttree crown's
    /// edible foliage (from the flora config: `alpha · wood_max · (1 − graze_refuge)`).
    pub big_vine_leaf: f64,
    /// Workers lost per deterred bite (plan §12, decision 3; COLONY C4): defence costs only
    /// where it deters, so a brain that defends a crown nobody strips pays nothing and one
    /// that swarms every browser pays per bite.
    pub defend_cost: f64,
    /// **World founding's switch** (COLONY C3, [`crate::Founding::PerHost`]): a fresh world
    /// puts one colony on every crowned vaulttree and uncovered big vine. On by default (the
    /// coordinator's call 2026-10-18: the colonies are the bellwing's decided regulator,
    /// with its larval background death at 0.3/h); off for colony-off experiments.
    pub found_per_host: bool,
    /// **Its own tree only** (RS-RIMLING, plan §2 "Eaters": the tree-guard takes young on its
    /// own anchored tree, never soil eggs or its neighbours'), a switch: a colony hunts the
    /// young on its home host alone, so a nearby crop, vine or patch is out of its reach;
    /// false: every larva host in its territory ([`ColonyTable::forage_m`], the rule before).
    pub hunt_home_only: bool,
}

impl Default for ColonyTable {
    fn default() -> ColonyTable {
        ColonyTable {
            attack_m2_per_h: 0.12,
            handling_s: 360.0,
            colony_yield: 0.13,
            worker_organic: 6.5e-6,
            worker_death_per_s: 1.39e-4,
            brood_s: 3600.0,
            sap_workers_per_m2: 0.4,
            // COLONY-REACH (2026-10-18): 6 m left 51-83 % of bellwing larvae out of every
            // colony's reach on the wide world (vines far from crowns); 15 m brings it to ~0.1
            // before any vine nest (runs/bw-colony/reach/).
            forage_m: 15.0,
            vine_efficiency: 0.5,
            min_workers: 5.0,
            split_workers: 150.0,
            found_workers: 20.0,
            world_found_workers: 100.0,
            swarm_per_h: 0.1,
            deter_below: 0.4,
            deter: 0.5,
            // ECO-C1 (1 org = 1 kg dry): a foliage unit is 1.0 kg dry leaf (`foliage_kg_per_unit`,
            // flora `vaulttree()`) at SLA 13 m²/kg, so a full 6.5-m vaulttree's 4.2 kg is 54.6 m².
            leaf_m2_per_foliage: 1.0 * 13.0,
            bud_range_m: 0.0,
            big_vine_leaf: 0.5,
            // COLONY C4 placeholder: a hundredth of a worker per deterred bite. A loftstrider
            // bites four times a second, so one feeding at a defended crown costs ~0.04
            // workers/s, about three times a 100-worker colony's turnover, while it stays.
            defend_cost: 0.01,
            found_per_host: true,
            hunt_home_only: true,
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
    /// COLONY C4: workers lost to deterred bites (`defend_cost` each), to the host's litter.
    pub defend_out: Books,
    /// COLONY C6: larvae killed (a density, eggs included) and their organic matter, and the
    /// count split by where (on its own host or another in reach) and by host kind.
    pub kills: f64,
    pub kills_organic: f64,
    pub kills_home: f64,
    pub kills_reach: f64,
    pub kills_tree: f64,
    pub kills_vine: f64,
    /// COLONY C5: colony samples by the intent held after them (forage, defend, bud).
    pub held_samples: [u64; 3],
}

/// **The colony phase's clock**, ticks: the larva field's own clock, read from the config
/// whichever lineage lives as larvae (RS-SEAMS: it read the bellwing's table, which the bellwing
/// no longer carries): the shortest `step_s` of the lineages with a larva table, or with none the
/// field's reference table's (10 s); at least one tick.
pub fn stride_ticks(config: &FaunaConfig) -> u64 {
    let step_s = crate::Founder::ALL
        .iter()
        .filter_map(|&f| config.founder(f).larva.map(|t| t.step_s))
        .reduce(f64::min)
        .unwrap_or(crate::larva::Larva::BELLWING.step_s);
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
    /// COLONY C5: the executed `focus` (0 unless `forage` is held) and the host it weights in
    /// [`hunts`] (the held subject's host slot), set at each sample.
    pub focus: f64,
    pub focus_host: Option<LarvaHost>,
    /// COLONY C4: the executed `defend` strength (0 unless `defend` is held), set at each
    /// sample; a foliage bite at its crown shrinks by `1 − deter · defend`.
    pub defend: f64,
    /// COLONY C4: foliage bites at its home stand since its last sample (any browser; the
    /// `Home` module's "browsers biting"), and of them the deterred ones since its last step
    /// (each costs `defend_cost` workers there).
    pub bites: u32,
    pub deterred: u32,
    /// COLONY C5, the observation's memory: the body and the home host's hatched larvae at
    /// the last sample (the net-change sign and the larva trend), and the top-up into brood
    /// and the turnover, organic per second, averaged over about an hour (the top-up's share
    /// of upkeep).
    pub last_body: f64,
    pub last_larvae: f64,
    pub topup_rate: f64,
    pub upkeep_rate: f64,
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
        // RS-RIMLING: a ground-cover patch is never a colony's home.
        LarvaHost::Field { .. } => None,
    }
}

/// **Whether a colony's host still stands** (plan §2): its stand alive and still a crowned
/// vaulttree (`profile_stage ≥ 1`), however stripped; its vine not cleared.
fn host_stands(fv: &FloraView<'_>, host: LarvaHost) -> bool {
    match host {
        LarvaHost::Stand(id) => fv.stands.iter().any(|s| s.id == id && is_stand_host(s)),
        LarvaHost::Vine(id) => fv.cover.vine(id).is_some(),
        LarvaHost::Field { .. } => false,
    }
}

/// Whether stand `s` can be a stand host ([`host_stands`]): a crowned vaulttree.
fn is_stand_host(s: &cubarium_voxel_flora::Stand) -> bool {
    s.species == crate::larva::STAND_HOST && s.profile_stage >= 1
}

/// Every vine's leafy leaf (Σ leafiness × `leaf_mass`), in one pass over the cover.
///
/// TICK-TAIL-2: read off [`HostReads`]'s pass on the compute pool (each vine's leaf summed in
/// storage order, as the scan of every covered face summed it), the same map to the bit; the
/// colony phase asks it up to three times on its tick (host loss, the samples, the budget).
fn vine_leaf(fv: &FloraView<'_>) -> BTreeMap<VineId, f64> {
    let vines = vine_reads(fv, crate::par::pool_threads());
    let out = vines.iter().filter(|(_, v)| v.leafy).map(|(&id, v)| (id, v.leaf)).collect();
    debug_assert_eq!(out, vine_leaf_scan(fv), "TICK-TAIL-2: the pooled vine leaf differs from the scan");
    out
}

/// [`vine_leaf`] as one scan of every covered face: what the pass is checked against.
fn vine_leaf_scan(fv: &FloraView<'_>) -> BTreeMap<VineId, f64> {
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
fn host_leaf(fv: &FloraView<'_>, vines: &BTreeMap<VineId, f64>, host: LarvaHost, site: Option<Site>) -> f64 {
    match host {
        LarvaHost::Stand(id) => fv.stand_by_id_near(id, site).map_or(0.0, |s| fv.edible_foliage(s)),
        LarvaHost::Vine(id) => vines.get(&id).copied().unwrap_or(0.0),
        LarvaHost::Field { .. } => 0.0,
    }
}

/// Wrapped horizontal distance between two sites' column centres, metres (`x` wraps).
fn site_distance(a: Site, b: Site, voxel_m: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> f64 {
    let ring = ring.into();
    let dx = ((f64::from(a.x) - f64::from(b.x)) * voxel_m).rem_euclid(ring.x_m.max(f64::MIN_POSITIVE));
    let dx = dx.min(ring.x_m - dx).max(0.0);
    let dz = if ring.z_m > 0.0 { ring.delta((0.0, f64::from(b.z) * voxel_m), (0.0, f64::from(a.z) * voxel_m)).1 } else { (f64::from(a.z) - f64::from(b.z)) * voxel_m };
    dx.hypot(dz)
}

/// **A full vaulttree crown's edible foliage**, foliage units, from the flora config alone:
/// `alpha · wood_max` held above the grazing floors (`graze_refuge` of it). What "big" vine
/// is measured against (COLONY C6 fix: not the live mean of the crowned trees, so a vine
/// colony can be founded and bud to in a world with no crown yet).
pub fn full_crown_leaf(fv: &FloraView<'_>) -> f64 {
    let sc = fv.config.species(crate::larva::STAND_HOST);
    (sc.alpha * sc.wood_max * (1.0 - sc.graze_refuge.clamp(0.0, 1.0))).max(0.0)
}

/// **The hosts a colony may guard** (plan §4): every crowned vaulttree with leaf
/// ([`crate::larva::stand_hosts`]), and every non-dormant **big** latticevine, one whose
/// leafy leaf is at least `big_vine_leaf` × a full vaulttree crown's edible foliage
/// ([`full_crown_leaf`]). Each with its site (a vine's root) and its leaf, in host order.
fn guardable(fv: &FloraView<'_>, t: &ColonyTable, vines: &BTreeMap<VineId, f64>) -> Vec<(LarvaHost, Site, f64)> {
    let mut out = Vec::new();
    for s in fv.stands.iter().filter(|s| crate::larva::stand_hosts(fv, s)) {
        out.push((LarvaHost::Stand(s.id), s.site, fv.edible_foliage(s)));
    }
    let big = t.big_vine_leaf.max(0.0) * full_crown_leaf(fv);
    for (&id, &leaf) in vines {
        let Some(v) = fv.cover.vine(id) else { continue };
        if !v.dormant && leaf > 0.0 && leaf >= big {
            out.push((LarvaHost::Vine(id), v.root, leaf));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// [`guardable`] read on `threads` of the pool (BIRTH-HITCHES): runs of the stands, and of the
/// vines, each read by one job and joined in run order, so the list is pushed in the order the
/// serial reads push it before the same stable sort.
fn guardable_on(fv: &FloraView<'_>, t: &ColonyTable, vines: &BTreeMap<VineId, f64>, threads: usize) -> Vec<(LarvaHost, Site, f64)> {
    guardable_in(fv, t, vines, threads, STANDS_PER_JOB, VINES_PER_JOB)
}

/// [`guardable_on`] with at least `stands_per` stands and `vines_per` vines a job.
fn guardable_in(fv: &FloraView<'_>, t: &ColonyTable, vines: &BTreeMap<VineId, f64>, threads: usize, stands_per: usize, vines_per: usize) -> Vec<(LarvaHost, Site, f64)> {
    type Row = (LarvaHost, Site, f64);
    let stands = fv.stands;
    let jobs: Vec<crate::par::Job<'_, Vec<Row>>> = crate::par::ranges(stands.len(), threads, stands_per)
        .into_iter()
        .map(|run| -> crate::par::Job<'_, Vec<Row>> {
            Box::new(move || stands.range(run).filter(|s| crate::larva::stand_hosts(fv, s)).map(|s| (LarvaHost::Stand(s.id), s.site, fv.edible_foliage(s))).collect())
        })
        .collect();
    let mut out: Vec<Row> = crate::par::run(threads, jobs).into_iter().flatten().collect();
    let big = t.big_vine_leaf.max(0.0) * full_crown_leaf(fv);
    let leaf: Vec<(VineId, f64)> = vines.iter().map(|(&id, &l)| (id, l)).collect();
    let leaf = &leaf;
    let jobs: Vec<crate::par::Job<'_, Vec<Row>>> = crate::par::ranges(leaf.len(), threads, vines_per)
        .into_iter()
        .map(|run| -> crate::par::Job<'_, Vec<Row>> {
            Box::new(move || {
                let mut rows = Vec::new();
                for &(id, leaf) in &leaf[run] {
                    let Some(v) = fv.cover.vine(id) else { continue };
                    if !v.dormant && leaf > 0.0 && leaf >= big {
                        rows.push((LarvaHost::Vine(id), v.root, leaf));
                    }
                }
                rows
            })
        })
        .collect();
    out.extend(crate::par::run(threads, jobs).into_iter().flatten());
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Vines per pool job of [`guardable_on`], at least (a cost shape, not a knob).
const VINES_PER_JOB: usize = 4_096;

/// **Every crowned vaulttree's id and site** (a Host slot's stand hosts, BIRTH-HITCHES): the
/// stands read in runs on `threads` of the pool, joined in stand order, a later stand of an id
/// setting its site as the one map built a stand at a time had it.
fn stand_host_sites(fv: &FloraView<'_>, threads: usize) -> rustc_hash::FxHashMap<u64, Site> {
    stand_host_sites_in(fv, threads, STANDS_PER_JOB)
}

/// [`stand_host_sites`] with at least `per_job` stands a job.
fn stand_host_sites_in(fv: &FloraView<'_>, threads: usize, per_job: usize) -> rustc_hash::FxHashMap<u64, Site> {
    let stands = fv.stands;
    let jobs: Vec<crate::par::Job<'_, Vec<(u64, Site)>>> = crate::par::ranges(stands.len(), threads, per_job)
        .into_iter()
        .map(|run| -> crate::par::Job<'_, Vec<(u64, Site)>> { Box::new(move || stands.range(run).filter(|s| is_stand_host(s)).map(|s| (s.id, s.site)).collect()) })
        .collect();
    let mut out = rustc_hash::FxHashMap::default();
    for (id, site) in crate::par::run(threads, jobs).into_iter().flatten() {
        out.insert(id, site);
    }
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
    ring: impl Into<cubarium_voxel::WrapM> + Copy,
) -> Option<LarvaHost> {
    let ring = ring.into();
    targets
        .iter()
        .filter(|(h, _, _)| !guarded.contains(h))
        .map(|(h, s, _)| (site_distance(from, *s, voxel_m, ring), *h))
        .filter(|(d, _)| !(t.bud_range_m > 0.0) || *d <= t.bud_range_m)
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, h)| h)
}

/// **Territories** (Wrysk 2026-10-19: "ants are pretty territorial normally"; the plan's
/// model hunts each host by its nearest nest): which of `nests` (id, home, nest site) hunts
/// each of `hosts`. A colony's home is its own; any other host goes to the nearest nest within
/// `forage_m` of its site (ties to the lower id), or to none. So no larva host is hunted by
/// two colonies at once, and overlapping reaches split the ground instead of stacking hazard.
fn territories(
    nests: &[(u64, LarvaHost, Site)],
    hosts: impl IntoIterator<Item = (LarvaHost, Site)>,
    t: &ColonyTable,
    voxel_m: f64,
    ring: impl Into<cubarium_voxel::WrapM> + Copy,
) -> BTreeMap<LarvaHost, u64> {
    let find = Territories::new(nests, t, voxel_m, ring);
    let mut near = Vec::new();
    let mut out = BTreeMap::new();
    for (k, s) in hosts {
        if let Some(id) = find.owner(k, s, &mut near) {
            out.insert(k, id);
        }
    }
    out
}

/// [`territories`]' rule for one host at a time: the nests, their homes and their bins, read
/// once (TICK-TAIL: so the samples' scene can ask host by host, on the pool, without first
/// gathering every host into one ordered map). A host's owner depends on that host alone.
struct Territories<'n> {
    nests: &'n [(u64, LarvaHost, Site)],
    homes: rustc_hash::FxHashMap<LarvaHost, u64>,
    bins: Option<crate::body_bins::BodyBins>,
    forage_m: f64,
    voxel_m: f64,
    ring: cubarium_voxel::WrapM,
}

impl<'n> Territories<'n> {
    fn new(nests: &'n [(u64, LarvaHost, Site)], t: &ColonyTable, voxel_m: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Self {
        let ring = ring.into();
        // SIM-SMALL: each host's home colonies looked up, and its nearest nest read from the
        // nests binned by `forage_m`, instead of every nest for every host. The nearest is the
        // least by (distance, id), a total order, so reading a superset of the nests in reach in
        // another order gives the scan's answer.
        let mut homes: rustc_hash::FxHashMap<LarvaHost, u64> = rustc_hash::FxHashMap::default();
        for &(id, home, _) in nests {
            homes.entry(home).and_modify(|m| *m = (*m).min(id)).or_insert(id);
        }
        let bins = (ring.x_m.is_finite() && ring.depth_m.is_finite() && t.forage_m.is_finite() && t.forage_m > 0.0).then(|| {
            let at = |s: Site| (f64::from(s.x) * voxel_m, f64::from(s.z) * voxel_m);
            crate::body_bins::BodyBins::build(ring, t.forage_m, nests.iter().enumerate().map(|(k, n)| (k as u32, at(n.2).0, at(n.2).1)))
        });
        Territories { nests, homes, bins, forage_m: t.forage_m, voxel_m, ring }
    }

    /// The colony that hunts host `k` at `s`: its home's (the lowest id), else the nearest nest
    /// within `forage_m` (ties to the lower id), else none. `near` is scratch.
    fn owner(&self, k: LarvaHost, s: Site, near: &mut Vec<u32>) -> Option<u64> {
        if let Some(&id) = self.homes.get(&k) {
            return Some(id);
        }
        let (voxel_m, ring, forage_m) = (self.voxel_m, self.ring, self.forage_m);
        let best = |it: &mut dyn Iterator<Item = &(u64, LarvaHost, Site)>| {
            it.map(|&(id, _, at)| (site_distance(at, s, voxel_m, ring), id))
                .filter(|(d, _)| *d <= forage_m)
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                .map(|(_, id)| id)
        };
        match &self.bins {
            Some(b) => {
                b.around(f64::from(s.x) * voxel_m, f64::from(s.z) * voxel_m, forage_m, near);
                let nests = self.nests;
                best(&mut near.iter().map(|&n| &nests[n as usize]))
            }
            None => best(&mut self.nests.iter()),
        }
    }
}

/// **[`territories`] then [`held_by`], on the pool** (TICK-TAIL): each colony's hosts of `hosts`
/// (distinct hosts, in any order), in host order. A host's owner depends on that host alone, so
/// `hosts` is split over `threads` of the pool and the owners are joined in list order; each
/// colony's list is then put in host order, which is the order the ordered map's walk gave.
fn held_on_pool(
    nests: &[(u64, LarvaHost, Site)],
    hosts: &[(LarvaHost, Site)],
    t: &ColonyTable,
    voxel_m: f64,
    ring: impl Into<cubarium_voxel::WrapM> + Copy,
    threads: usize,
) -> rustc_hash::FxHashMap<u64, Vec<(LarvaHost, Site)>> {
    let find = Territories::new(nests, t, voxel_m, ring);
    let owners: Vec<Option<u64>> = {
        let find = &find;
        let jobs: Vec<crate::par::Job<'_, Vec<Option<u64>>>> = crate::par::ranges(hosts.len(), threads, OWNERS_PER_JOB)
            .into_iter()
            .map(|r| -> crate::par::Job<'_, Vec<Option<u64>>> {
                Box::new(move || {
                    let mut near = Vec::new();
                    hosts[r].iter().map(|&(k, s)| find.owner(k, s, &mut near)).collect()
                })
            })
            .collect();
        crate::par::run(threads, jobs).into_iter().flatten().collect()
    };
    let mut held: rustc_hash::FxHashMap<u64, Vec<(LarvaHost, Site)>> = rustc_hash::FxHashMap::default();
    for (&(k, s), owner) in hosts.iter().zip(&owners) {
        if let Some(id) = *owner {
            held.entry(id).or_default().push((k, s));
        }
    }
    for list in held.values_mut() {
        list.sort_unstable_by_key(|x| x.0);
    }
    held
}

/// SIM-SMALL: which of `hosts` (in their order) each colony holds by `owner`, so a colony's
/// territory is read from its own list instead of every host looked up for every colony.
fn held_by<T: Copy>(owner: &BTreeMap<LarvaHost, u64>, hosts: impl Iterator<Item = (LarvaHost, T)>) -> rustc_hash::FxHashMap<u64, Vec<T>> {
    let mut out: rustc_hash::FxHashMap<u64, Vec<T>> = rustc_hash::FxHashMap::default();
    for (k, x) in hosts {
        if let Some(&id) = owner.get(&k) {
            out.entry(id).or_default().push(x);
        }
    }
    out
}

/// **Each colony's hazards** (plan §3), at the layer's state now: for colony body `i`, every
/// larva host in its territory ([`territories`] over the colonies not in `skip`: its home,
/// and every host within `forage_m` of its nest no nearer colony holds) and its per-larva
/// hazard per second, `h = eff · a · W / (LA + a · Th · Σ eff·L)` — the plan's
/// `eff · a · W / LA / (1 + a · Th · Σ eff·L / LA)` multiplied through by `LA`, so a
/// stripped home (`LA` 0) leaves it handling-bound and finite. `eff` is 1 on its own host
/// and `vine_efficiency` on any other, `W` its workers, `LA` its home host's leaf area
/// (leaf × `leaf_m2_per_foliage`), `L` each host's larvae, eggs included. Colonies in `skip`
/// take nothing.
///
/// **Focus** (COLONY C5): under `forage` with a subject host, `focus` `f` moves that share of
/// the search to the subject. Each host in reach gets attention `w = (1 − f) + f · n` on the
/// subject and `1 − f` elsewhere (`n` the hosts in reach, so the attention summed is `n`, as
/// with none), and `h = eff · w · a · W / (LA + a · Th · Σ eff · w · L)`. With no subject or
/// focus 0 every `w` is 1: exactly the model's rule, the heuristic's default.
fn hunts(fauna: &(impl crate::live::AsSee + ?Sized), fv: &FloraView<'_>, skip: &BTreeSet<u64>) -> Vec<(usize, Vec<(LarvaHost, f64)>)> {
    let fauna = &fauna.see();
    let Some(geometry) = fauna.world_geometry else { return Vec::new() };
    hunt_core(&fauna.config, fauna.larvae.hosts(), || fauna.animals.iter(), fv, (fauna.geometry_wrap(), geometry.1), skip)
        .into_iter()
        .filter(|c| !c.reach.is_empty())
        .map(|c| (c.index, c.reach.iter().map(|r| (r.host, r.h)).collect()))
        .collect()
}

/// One host a colony hunts, as [`hunt_core`] reads it: its site, its larvae and the per-larva
/// hazard per second.
struct Reach {
    host: LarvaHost,
    site: Site,
    larvae: f64,
    h: f64,
}

/// One colony as [`hunt_core`] reads it: its place among the bodies, id, home, nest site,
/// workers and the hosts it hunts, in host order (empty when its territory is).
struct Hunt {
    index: usize,
    id: u64,
    home: LarvaHost,
    nest: Site,
    workers: f64,
    reach: Vec<Reach>,
}

/// **The one path [`hunts`] and [`grounds`] share** (COLONY-SHOW): every colony body not in
/// `skip`, in body order, with its territory ([`territories`]) and hazards (the rule on
/// [`hunts`]), on the world `(ring, voxel_m)`. A colony whose territory holds no larva host is
/// listed with no reach.
fn hunt_core<'b, I: Iterator<Item = &'b Animal>>(
    config: &FaunaConfig,
    larvae: impl Iterator<Item = (&'b LarvaHost, &'b crate::larva::HostLarvae)>,
    animals: impl Fn() -> I,
    fv: &FloraView<'_>,
    (ring, v): (impl Into<cubarium_voxel::WrapM> + Copy, f64),
    skip: &BTreeSet<u64>,
) -> Vec<Hunt> {
    let ring = ring.into();
    let t = config.colony;
    let a_s = t.attack_m2_per_h.max(0.0) / 3600.0;
    let th = t.handling_s.max(0.0);
    // The larvae a colony can find on each host: outside its crown's cover (BW-COVER).
    let hosts: Vec<(LarvaHost, Site, f64)> =
        larvae.map(|(k, h)| (*k, h.site, h.count() * crate::larva::exposed(config, h))).collect();
    let vines = if !hosts.is_empty() && animals().any(|a| is_colony(a) && matches!(a.anchor, Some(Anchor { host: LarvaHost::Vine(_) }))) {
        vine_leaf(fv)
    } else {
        BTreeMap::new()
    };
    let nests: Vec<(u64, LarvaHost, Site)> = animals()
        .filter(|a| is_colony(a) && !skip.contains(&a.id))
        .filter_map(|a| a.anchor.map(|n| (a.id, n.host, a.site)))
        .collect();
    let owner = territories(&nests, hosts.iter().map(|&(k, s, _)| (k, s)), &t, v, ring);
    let held = held_by(&owner, hosts.iter().map(|h| (h.0, *h)));
    let mut out = Vec::new();
    for (i, a) in animals().enumerate() {
        let Some(Anchor { host: home }) = a.anchor else { continue };
        if !is_colony(a) || skip.contains(&a.id) {
            continue;
        }
        let w = workers(config, a);
        let mut hunt = Hunt { index: i, id: a.id, home, nest: a.site, workers: w, reach: Vec::new() };
        // RS-RIMLING: with `hunt_home_only` (the default) its own tree's young alone.
        let reach: Vec<(LarvaHost, Site, f64, f64)> = held
            .get(&a.id)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter(|&&(k, _, _)| !t.hunt_home_only || k == home)
            .map(|&(k, s, n)| (k, s, if k == home { 1.0 } else { t.vine_efficiency.max(0.0) }, n))
            .collect();
        if reach.is_empty() {
            out.push(hunt);
            continue;
        }
        let la = host_leaf(fv, &vines, home, Some(a.site)) * t.leaf_m2_per_foliage.max(0.0);
        let focus = if a.colony.focus.is_finite() { a.colony.focus.clamp(0.0, 1.0) } else { 0.0 };
        let reach: Vec<(LarvaHost, Site, f64, f64)> = match a.colony.focus_host {
            Some(subject) if focus > 0.0 => {
                let n = reach.len() as f64;
                reach
                    .iter()
                    .map(|&(k, s, eff, l)| (k, s, eff * ((1.0 - focus) + if k == subject { focus * n } else { 0.0 }), l))
                    .collect()
            }
            _ => reach,
        };
        let load: f64 = reach.iter().map(|&(_, _, eff, n)| eff * n).sum();
        let denom = la + a_s * th * load;
        hunt.reach = reach
            .iter()
            .map(|&(k, s, eff, n)| Reach { host: k, site: s, larvae: n, h: if denom > 0.0 && w > 0.0 { eff * a_s * w / denom } else { 0.0 } })
            .collect();
        out.push(hunt);
    }
    out
}

/// **One colony's ground, for the presenter** (COLONY-SHOW): its nest, its workers and its
/// territory as the colony step hunts it now.
#[derive(Clone, Debug, PartialEq)]
pub struct Ground {
    /// The colony body's id.
    pub colony: u64,
    pub home: LarvaHost,
    /// The colony body's site (its anchor's).
    pub nest: Site,
    /// [`workers`].
    pub workers: f64,
    /// Its territory as [`hunts`] hunts it now: home first, then host order.
    pub hosts: Vec<Hunted>,
}

/// One host in a colony's [`Ground`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hunted {
    pub host: LarvaHost,
    /// The larva host's site, as the larva field holds it.
    pub site: Site,
    /// What the colony takes there now, larvae per hour: the per-larva hazard × the host's
    /// larvae × 3600.
    pub kills_per_h: f64,
}

/// **Every colony's ground**, in colony id order: the same territories and hazards the next
/// colony step's hunt would use (no colony skipped; geometry from `world`). A pure read.
/// Cost: one pass over hosts × colonies for the territories, plus each colony's own reach.
pub fn grounds(fauna: &crate::FaunaView<'_>, flora: &FloraView<'_>, world: &VoxelView<'_>) -> Vec<Ground> {
    let v = world.config.voxel_m;
    let geometry = (world.config.wrap_m(), v);
    let animals = fauna.animals;
    let mut out: Vec<Ground> = hunt_core(fauna.config, fauna.larvae.hosts(), || animals.iter(), flora, geometry, &BTreeSet::new())
        .into_iter()
        .map(|c| {
            let mut hosts: Vec<Hunted> = c
                .reach
                .iter()
                .map(|r| Hunted { host: r.host, site: r.site, kills_per_h: r.h * r.larvae * 3600.0 })
                .collect();
            if let Some(k) = hosts.iter().position(|h| h.host == c.home) {
                let home = hosts.remove(k);
                hosts.insert(0, home);
            }
            Ground { colony: c.id, home: c.home, nest: c.nest, workers: c.workers, hosts }
        })
        .collect();
    out.sort_by_key(|g| g.colony);
    out
}

/// The colony hunting `host` (at most one: [`territories`]) and its per-larva hazard `h_c`
/// per second (plan §3), at the current state: what the colony step takes `1 − exp(−Σ h_c · dt)` of every cohort on `host`
/// by, split by `h_c / Σ h_c`.
pub fn hazards(fauna: &(impl crate::live::AsSee + ?Sized), fv: &FloraView<'_>, host: LarvaHost) -> Vec<(u64, f64)> {
    let fauna = &fauna.see();
    hunts(fauna, fv, &BTreeSet::new())
        .into_iter()
        .filter_map(|(i, h)| h.iter().find(|(k, _)| *k == host).map(|(_, x)| (fauna.animals[i].id, *x)))
        .collect()
}

/// Which colony book a flow to the litter is booked in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Out {
    Turnover,
    Excess,
    Defend,
}

/// Matter out of a colony to the litter of its nest's site, booked in the colony's books
/// (`turnover`, `excess` or `defend`) and on the layer's boundary.
fn to_litter(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, site: Site, b: Books, out: Out) {
    let t = taken_of(b);
    if !(t.organic > 0.0 || t.mineral > 0.0 || t.energy > 0.0) {
        return;
    }
    let l = &mut fauna.ledger_mut().colony;
    match out {
        Out::Turnover => l.turnover_out.add(t),
        Out::Excess => l.excess_out.add(t),
        Out::Defend => l.defend_out.add(t),
    }
    fauna.ledger_mut().book_deposit(flora, site, DepositKind::Litter, t);
}

// ------------------------------------------------------------------ C5: the samples

/// A pool at least this close to `found_workers` (relative) is full: what the `bud` mask, the
/// `pool_found` channel and the release read alike.
const FULL_TOLERANCE: f64 = 1e-9;

/// The `Home` module's "seedporters on it": seedporters within this horizontal distance of
/// the nest, metres (about a crown's half-width; an observation reference, not ecology).
const SEEDPORTER_ON_HOST_M: f64 = 1.5;

/// One minus the top-up and turnover averages' weight on a step of `dt` (an hour's memory).
fn hour_weight(dt: f64) -> f64 {
    -(-dt / 3600.0).exp_m1()
}

/// The colony's menu index of `name` (forage, defend, bud).
fn intent_index(name: &str) -> usize {
    crate::intent::menu_of(Founder::Colony).index(name).expect("the colony's menu")
}

/// Whether a pool of `pool` organic holds a bud of `found_workers` workers.
fn pool_full(t: &ColonyTable, pool: f64) -> bool {
    let found = t.found_workers * t.worker_organic;
    found > 0.0 && pool >= found * (1.0 - FULL_TOLERANCE)
}

/// **What the samples read of the world**, once per colony step.
struct Scene {
    ring: cubarium_voxel::WrapM,
    v: f64,
    /// The longest horizontal distance in the world (a bud target's proximity reference with
    /// `bud_range_m` 0).
    span: f64,
    /// Where a bud may go ([`guardable`]).
    targets: Vec<(LarvaHost, Site, f64)>,
    guarded: BTreeSet<LarvaHost>,
    /// Every colony's id and nest site.
    nests: Vec<(u64, Site)>,
    /// Which colony holds each host ([`territories`] over the colonies not lost this step,
    /// as [`hunts`] reads them), by colony: each colony's hosts with their sites, in host
    /// order (SIM-SMALL: a colony's slots read its own list, not every host). The hosts are
    /// every host a Host slot may hold: every crowned vaulttree however stripped, every vine,
    /// and every host holding larvae, so slots keep their host while leaf and larvae change.
    held: rustc_hash::FxHashMap<u64, Vec<(LarvaHost, Site)>>,
    /// What the observations read of each host's plant ([`HostReads`]), gathered once.
    reads: HostReads,
    /// Every vine's leaf ([`vine_leaf`], read off `reads`), for the budget's top-up after the
    /// samples (BIRTH-HITCHES).
    vines: BTreeMap<VineId, f64>,
}

/// **What the samples read of each host's plant, gathered in one pass** (TICK-TAIL): a vine's
/// covered faces and their summed leafiness, whether any of them holds fruit, its leaf as
/// [`vine_leaf`] sums it, and a stand's place among the stands and whether any stand of its id
/// holds reserve. The samples read the
/// plants and never write them, so for the whole of step 2 these are exactly what
/// [`foliage_fraction`] and the top-up channel's scans over every covered face and every stand
/// would find; the leafiness is summed per vine in storage order, as the scan sums it, so the
/// fraction is the same number to the bit. Before, each observation scanned the cover once per
/// vine among its home, Host slots and bud target (up to eight times) and the stands as often.
struct HostReads {
    /// Per vine ([`VineRead`]).
    vines: rustc_hash::FxHashMap<VineId, VineRead>,
    /// Per stand id: its first place in `stands` and whether any stand of that id holds reserve.
    /// (TICK-TAIL-2: in shares by `id mod` their count, built side by side.)
    stands: Vec<rustc_hash::FxHashMap<u64, (usize, bool)>>,
}

/// Hosts a pool job decides the owners of, at least (a cost shape, not a knob).
const OWNERS_PER_JOB: usize = 1024;
/// Covered faces per pool job of [`HostReads::of`], at least (a cost shape, not a knob).
const FACES_PER_JOB: usize = 16_384;

/// **Every vine's [`VineRead`]**, on `threads` of the pool ([`vine_reads_in`] with the
/// pass's own split).
fn vine_reads(fv: &FloraView<'_>, threads: usize) -> rustc_hash::FxHashMap<VineId, VineRead> {
    vine_reads_in(fv, crate::par::ranges(fv.cover.face_count(), threads, FACES_PER_JOB).len(), threads)
}

/// Stands per pool job of [`stand_reads`], at least (a cost shape, not a knob).
const STANDS_PER_JOB: usize = 8_192;

/// **[`HostReads`]'s stands** (TICK-TAIL-2): per stand id, its first place among the stands and
/// whether any stand of that id holds reserve, in shares by `id mod` their count. As
/// [`vine_reads_in`]: runs of the stands sorted into one list per share in order, then each
/// share's map built from its lists run by run, so each id first meets its first place.
/// It was one map built a stand at a time (World 5: about 2.5 ms of the colony tick).
fn stand_reads(fv: &FloraView<'_>, threads: usize) -> Vec<rustc_hash::FxHashMap<u64, (usize, bool)>> {
    let stands = fv.stands;
    let runs = crate::par::ranges(stands.len(), threads, STANDS_PER_JOB);
    let parts = runs.len().max(1);
    let sort: Vec<crate::par::Job<'_, Vec<Vec<(u64, usize, bool)>>>> = runs
        .into_iter()
        .map(|run| -> crate::par::Job<'_, Vec<Vec<(u64, usize, bool)>>> {
            Box::new(move || {
                let mut shares: Vec<Vec<(u64, usize, bool)>> = (0..parts).map(|_| Vec::with_capacity(run.len() / parts + 1)).collect();
                for (k, s) in run.clone().zip(stands.range(run)) {
                    shares[(s.id % parts as u64) as usize].push((s.id, k, s.reserve > 0.0));
                }
                shares
            })
        })
        .collect();
    let mut shares: Vec<Vec<Vec<(u64, usize, bool)>>> = (0..parts).map(|_| Vec::new()).collect();
    for run in crate::par::run(threads, sort) {
        for (p, list) in run.into_iter().enumerate() {
            shares[p].push(list);
        }
    }
    let build: Vec<crate::par::Job<'_, rustc_hash::FxHashMap<u64, (usize, bool)>>> = shares
        .into_iter()
        .map(|lists| -> crate::par::Job<'_, rustc_hash::FxHashMap<u64, (usize, bool)>> {
            Box::new(move || {
                let mut map: rustc_hash::FxHashMap<u64, (usize, bool)> = rustc_hash::FxHashMap::default();
                map.reserve(lists.iter().map(Vec::len).sum());
                for (id, k, reserve) in lists.into_iter().flatten() {
                    map.entry(id).or_insert((k, false)).1 |= reserve;
                }
                map
            })
        })
        .collect();
    crate::par::run(threads, build)
}

/// [`vine_reads`] in `parts` shares of the vines (by `id mod parts`, at least one).
///
/// TICK-TAIL-2: two passes. Each job of the first takes a run of the covered faces in storage
/// order and sorts what the sums read of each face (its owner, leafiness and fruit) into one
/// list per share, in order; each job of the second takes one share's lists run by run, so it
/// meets each of its vines' faces in storage order and sums them as the one scan did. Every
/// face is read once (TICK-TAIL's single pass had each of `parts` jobs read every face).
fn vine_reads_in(fv: &FloraView<'_>, parts: usize, threads: usize) -> rustc_hash::FxHashMap<VineId, VineRead> {
    type Read = (VineId, f64, bool);
    let leaf_mass = fv.config.latticevine.leaf_mass;
    let cover = fv.cover;
    let parts = parts.max(1);
    let runs = crate::par::ranges(cover.face_count(), threads, FACES_PER_JOB);
    let sort: Vec<crate::par::Job<'_, Vec<Vec<Read>>>> = runs
        .into_iter()
        .map(|run| -> crate::par::Job<'_, Vec<Vec<Read>>> {
            Box::new(move || {
                let mut shares: Vec<Vec<Read>> = vec![Vec::with_capacity(run.len() / parts + 1); parts];
                for slot in run {
                    let Some(f) = cover.in_slot(slot) else { continue };
                    shares[(f.owner % parts as u64) as usize].push((f.owner, f.leafiness, f.fruit > 0.0));
                }
                shares
            })
        })
        .collect();
    let mut by_run = crate::par::run(threads, sort);
    // Share `p`'s lists, run by run (storage order).
    let mut shares: Vec<Vec<Vec<Read>>> = (0..parts).map(|_| Vec::with_capacity(by_run.len())).collect();
    for run in &mut by_run {
        for (p, list) in run.drain(..).enumerate() {
            shares[p].push(list);
        }
    }
    let sum: Vec<crate::par::Job<'_, rustc_hash::FxHashMap<VineId, VineRead>>> = shares
        .into_iter()
        .map(|lists| -> crate::par::Job<'_, rustc_hash::FxHashMap<VineId, VineRead>> {
            Box::new(move || {
                let mut vines: rustc_hash::FxHashMap<VineId, VineRead> = rustc_hash::FxHashMap::default();
                for (owner, leafiness, fruit) in lists.into_iter().flatten() {
                    let e = vines.entry(owner).or_default();
                    e.faces += 1;
                    e.leafiness += leafiness.max(0.0);
                    e.fruit |= fruit;
                    if leafiness > 0.0 {
                        e.leafy = true;
                        e.leaf += leafiness * leaf_mass;
                    }
                }
                vines
            })
        })
        .collect();
    let mut vines: rustc_hash::FxHashMap<VineId, VineRead> = rustc_hash::FxHashMap::default();
    for part in crate::par::run(threads, sum) {
        vines.extend(part);
    }
    vines
}

/// One vine's covered faces as [`HostReads`] reads them, each sum in storage order.
#[derive(Clone, Copy, Default)]
struct VineRead {
    /// Its covered faces.
    faces: usize,
    /// Their leafiness, each at least 0, summed: [`foliage_fraction`]'s numerator.
    leafiness: f64,
    /// Whether one holds fruit: the top-up channel.
    fruit: bool,
    /// Whether one is leafy (leafiness above 0): it is in [`vine_leaf`]'s map.
    leafy: bool,
    /// The leafy faces' leafiness × `leaf_mass`, summed: its value in [`vine_leaf`]'s map.
    leaf: f64,
}

impl HostReads {
    /// The pass, on `threads` of the pool: each job reads every covered face in storage order
    /// and keeps the vines of its own share of ids (`id mod jobs`), so each vine's sums are
    /// taken in storage order by one job, whatever the count.
    fn of(fv: &FloraView<'_>, threads: usize) -> HostReads {
        let parts = crate::par::ranges(fv.cover.face_count(), threads, FACES_PER_JOB).len();
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::spot::count("colony.faces", fv.cover.face_count() as u64);
        HostReads::of_in(fv, parts, threads)
    }

    /// [`HostReads::of`] in `parts` jobs (at least one) on `threads` of the pool.
    fn of_in(fv: &FloraView<'_>, parts: usize, threads: usize) -> HostReads {
        let vines = vine_reads_in(fv, parts, threads);
        let stands = stand_reads(fv, threads);
        HostReads { vines, stands }
    }

    /// Stand id `id`'s first place among the stands and whether any stand of that id holds
    /// reserve.
    fn stand(&self, id: u64) -> Option<(usize, bool)> {
        self.stands.get((id % self.stands.len().max(1) as u64) as usize)?.get(&id).copied()
    }

    /// [`foliage_fraction`], read from the pass.
    fn foliage_fraction(&self, fv: &FloraView<'_>, host: LarvaHost) -> Option<f64> {
        match host {
            LarvaHost::Stand(id) => {
                let s = &fv.stands[self.stand(id)?.0];
                let cap = fv.config.species(s.species).alpha * s.wood.max(0.0);
                (cap > 0.0).then(|| (s.foliage.max(0.0) / cap).max(0.0))
            }
            LarvaHost::Vine(id) => self.vines.get(&id).and_then(|v| (v.faces > 0).then(|| v.leafiness / v.faces as f64)),
            LarvaHost::Field { .. } => None,
        }
    }

    /// [`vine_leaf`], read from the pass: every vine with a leafy face and their leaf.
    fn vine_leaf(&self) -> BTreeMap<VineId, f64> {
        self.vines.iter().filter(|(_, v)| v.leafy).map(|(&id, v)| (id, v.leaf)).collect()
    }

    /// Whether `host` has a top-up to give: a stand of its id with reserve, a face of its vine
    /// with fruit.
    fn topup(&self, host: LarvaHost) -> bool {
        match host {
            LarvaHost::Stand(id) => self.stand(id).is_some_and(|s| s.1),
            LarvaHost::Vine(id) => self.vines.get(&id).is_some_and(|v| v.fruit),
            LarvaHost::Field { .. } => false,
        }
    }
}

impl Scene {
    /// `threads`: the compute pool's share for the cover pass and the territories, which give
    /// the same scene at any count.
    #[allow(clippy::too_many_arguments)]
    fn of(
        fauna: &(impl crate::live::AsSee + ?Sized),
        fv: &FloraView<'_>,
        view: &VoxelView<'_>,
        t: &ColonyTable,
        guarded: &BTreeSet<LarvaHost>,
        lost: &BTreeSet<u64>,
        threads: usize,
    ) -> Scene {
        let fauna = &fauna.see();
        let v = view.config.voxel_m;
        let ring = view.config.wrap_m();
        // TICK-TAIL: one pass over the covered faces for the vines' leaf and the observations'
        // reads alike (it was two, the first into an ordered map a face at a time).
        let reads = cubarium_voxel::voxel_spot!("colony.scene.reads", { HostReads::of(fv, threads) });
        let vines = reads.vine_leaf();
        cubarium_voxel::voxel_seq!(spots, "colony.scene.territories");
        // Every host a Host slot may hold, each at its site: a crowned vaulttree's, overwritten
        // by a later stand of its id; a vine's root; a larva host's own where neither set one.
        // TICK-TAIL: gathered into a hash map rather than an ordered one; each colony's list is
        // put in host order below, so `held` is what the ordered map's walk gave.
        // BIRTH-HITCHES: the vines (each id once in the cover) pushed as they are, not hashed one
        // by one; a larva host joins when neither set it, as the map's `or_insert` had it.
        let stands = stand_host_sites(fv, threads);
        let mut list: Vec<(LarvaHost, Site)> = Vec::with_capacity(stands.len() + fv.cover.vines().len());
        list.extend(stands.iter().map(|(&id, &site)| (LarvaHost::Stand(id), site)));
        list.extend(fv.cover.vines().iter().map(|vine| (LarvaHost::Vine(vine.id), vine.root)));
        for (k, h) in fauna.larvae.hosts() {
            let set = match *k {
                LarvaHost::Stand(id) => stands.contains_key(&id),
                LarvaHost::Vine(id) => fv.cover.vine(id).is_some(),
                LarvaHost::Field { .. } => false,
            };
            if !set {
                list.push((*k, h.site));
            }
        }
        let homes: Vec<(u64, LarvaHost, Site)> = fauna
            .animals
            .iter()
            .filter(|a| is_colony(a) && !lost.contains(&a.id))
            .filter_map(|a| a.anchor.map(|n| (a.id, n.host, a.site)))
            .collect();
        cubarium_voxel::voxel_seq_next!(spots, "colony.scene.owners");
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::spot::count("colony.hosts", list.len() as u64);
        let held = held_on_pool(&homes, &list, t, v, ring, threads);
        cubarium_voxel::voxel_seq_next!(spots, "colony.scene.guardable");
        let targets = guardable_on(fv, t, &vines, threads);
        cubarium_voxel::voxel_seq_next!(spots, "colony.scene.rest");
        Scene {
            ring,
            v,
            span: (0.5 * ring.x_m).hypot(f64::from(view.config.depth) * v),
            targets,
            guarded: guarded.clone(),
            nests: fauna.animals.iter().filter(|a| is_colony(a)).map(|a| (a.id, a.site)).collect(),
            held,
            reads,
            vines,
        }
    }

    /// Colony `id`'s Host slots: its home first (distance 0), then every other host of its
    /// territory ([`territories`]: within `forage_m` of its nest, no nearer colony's),
    /// nearest first (ties by host), at most `n`. So its forage focus only ever falls on
    /// ground it hunts.
    fn slots(&self, id: u64, home: LarvaHost, site: Site, n: usize) -> Vec<(LarvaHost, Site, f64)> {
        let mut out = vec![(home, site, 0.0)];
        let mut rest: Vec<(LarvaHost, Site, f64)> = self
            .held
            .get(&id)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter(|(h, _)| *h != home)
            .map(|(h, s)| (*h, *s, site_distance(site, *s, self.v, self.ring)))
            .collect();
        rest.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.0.cmp(&b.0)));
        out.extend(rest);
        out.truncate(n);
        out
    }
}

/// Body `a`'s **observation** (colony plan §5; the manifest's 76 inputs, [`Manifest::colony`]):
/// `SelfColony`, `Home`, six `Host` slots, two `Neighbour`s and the `BudTarget`. Also the home
/// host's hatched larvae, for the next sample's trend.
///
/// [`Manifest::colony`]: crate::Manifest::colony
#[allow(clippy::too_many_arguments)]
fn observe(
    fauna: &(impl crate::live::AsSee + ?Sized),
    fv: &FloraView<'_>,
    a: &Animal,
    home: LarvaHost,
    slots: &[(LarvaHost, Site, f64)],
    n_slots: usize,
    bud: Option<(LarvaHost, Site)>,
    scene: &Scene,
) -> (Vec<f64>, f64) {
    let fauna = &fauna.see();
    let t = fauna.config.colony;
    let level = crate::observe_v3::level;
    let proximity = crate::observe_v3::proximity;
    let c01 = |x: f64| if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 };
    let frame = crate::observe_v3::Frame::of(a, scene.ring, fauna.tick);
    let at = |s: Site| frame.toward((f64::from(s.x) + 0.5) * scene.v, (f64::from(s.z) + 0.5) * scene.v);
    let mut o = Vec::with_capacity(76);
    // SelfColony.
    let w = workers(&fauna.config, a);
    let ratio = |x: f64, by: f64| if by > 0.0 && x.is_finite() { (x / by).clamp(0.0, 2.0) } else { 0.0 };
    o.push(ratio(w, t.split_workers));
    o.push(ratio(brood(a), a.body));
    o.push(c01(if t.found_workers > 0.0 && t.worker_organic > 0.0 {
        if pool_full(&t, swarm_pool(a)) { 1.0 } else { swarm_pool(a) / (t.found_workers * t.worker_organic) }
    } else {
        0.0
    }));
    o.push(if a.colony.upkeep_rate > 0.0 { c01(a.colony.topup_rate / a.colony.upkeep_rate) } else { 0.0 });
    let change = a.body - a.colony.last_body;
    o.push(if a.colony.last_body > 0.0 && change != 0.0 && change.is_finite() { change.signum() } else { 0.0 });
    o.push(c01(fauna.last_daylight.unwrap_or(1.0)));
    let phase = std::f64::consts::TAU * fauna.day_phase;
    o.push(phase.sin());
    o.push(phase.cos());
    // Home.
    let larvae_of = |h: LarvaHost, hatched: bool| {
        fauna.larvae.host(h).map_or(0.0, |l| {
            if hatched {
                l.hatched(fauna.config.founder(l.lineage).core.reproduction.incubation_s).0
            } else {
                l.count()
            }
        })
    };
    let hatched = larvae_of(home, true);
    let ff = scene.reads.foliage_fraction(fv, home).unwrap_or(0.0);
    o.push(level(hatched, 1.0));
    let before = a.colony.last_larvae.max(0.0);
    o.push(if hatched + before > 0.0 { ((hatched - before) / (hatched + before + 1.0)).clamp(-1.0, 1.0) } else { 0.0 });
    o.push(c01(ff));
    o.push(f64::from(ff < t.deter_below));
    o.push(level(f64::from(a.colony.bites), 1.0));
    let porters = fauna
        .animals
        .iter()
        .filter(|b| b.founder == Some(Founder::Seedporter))
        .filter(|b| {
            let (dx, dz) = scene.ring.delta((a.pose.x, a.pose.z), (b.pose.x, b.pose.z));
            dx.hypot(dz) <= SEEDPORTER_ON_HOST_M
        })
        .count();
    o.push(level(porters as f64, 1.0));
    let topup = scene.reads.topup(home);
    o.push(f64::from(topup));
    // Host slots.
    for k in 0..n_slots {
        match slots.get(k) {
            Some(&(h, s, d)) => {
                let (sin, cos, _) = at(s);
                o.extend([
                    1.0,
                    sin,
                    cos,
                    proximity(d, t.forage_m),
                    level(larvae_of(h, false), 1.0),
                    c01(scene.reads.foliage_fraction(fv, h).unwrap_or(0.0)),
                    // Always 0 under territories (another colony's home is never in this
                    // one's slots); kept for the manifest's layout.
                    f64::from(h != home && scene.guarded.contains(&h)),
                    f64::from(matches!(h, LarvaHost::Vine(_))),
                ]);
            }
            None => o.extend([0.0; 8]),
        }
    }
    // Neighbours: the two nearest other colonies.
    let mut others: Vec<(f64, u64, Site)> = scene
        .nests
        .iter()
        .filter(|(id, _)| *id != a.id)
        .map(|&(id, s)| (site_distance(a.site, s, scene.v, scene.ring), id, s))
        .collect();
    others.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    for k in 0..2 {
        match others.get(k) {
            Some(&(d, _, s)) => {
                let (sin, cos, _) = at(s);
                o.extend([1.0, sin, cos, proximity(d, 2.0 * t.forage_m)]);
            }
            None => o.extend([0.0; 4]),
        }
    }
    // BudTarget.
    match bud {
        Some((h, s)) => {
            let (sin, cos, _) = at(s);
            let d = site_distance(a.site, s, scene.v, scene.ring);
            let range = if t.bud_range_m > 0.0 { t.bud_range_m } else { scene.span };
            o.extend([1.0, sin, cos, proximity(d, range), c01(scene.reads.foliage_fraction(fv, h).unwrap_or(0.0))]);
        }
        None => o.extend([0.0; 5]),
    }
    (o, hatched)
}

/// **One colony's decision sample** (COLONY C5, colony plan §5): its observation and its Host
/// slots as candidate rows (place rows, home first), its intent mask (`bud` only with a full
/// pool and an unguarded host in range), its controller's answer (the body's own, else
/// [`crate::ColonyKeeper`]'s), the intent record (a brain's held intent as it held it; a
/// heuristic's proposal through the colony-scale hold), and the actions each gated by the held
/// intent: `focus` only under forage, `defend` only under defend, the release only under bud.
/// Whether it releases its pool now.
fn sample(fauna: &mut crate::live::Cx<'_>, flora: &Flora, i: usize, scene: &Scene) -> bool {
    use crate::intent::{self, PlaceKind, Subject};
    use crate::subjects::{Candidate, Candidates, DecisionPrep};
    let a = fauna.animals[i];
    let Some(Anchor { host: home }) = a.anchor else { return false };
    let t = fauna.config.colony;
    let fv = flora.view();
    let manifest = fauna.config.manifest(Founder::Colony);
    let menu = intent::menu_of(Founder::Colony);
    let n_body = (manifest.kin_slots + manifest.threat_slots + manifest.prey_slots) as usize;
    let n_slots = manifest.place_slots as usize;
    let slots = scene.slots(a.id, home, a.site, n_slots);
    let bud = cubarium_voxel::voxel_spot!("colony.bud_target", {
        nearest_unguarded(&scene.targets, &scene.guarded, a.site, &t, scene.v, scene.ring)
            .and_then(|h| scene.targets.iter().find(|x| x.0 == h).map(|x| (h, x.1)))
    });
    let bud_valid = pool_full(&t, swarm_pool(&a)) && bud.is_some();
    let (obs, hatched) = cubarium_voxel::voxel_spot!("colony.observe", { observe(fauna, &fv, &a, home, &slots, n_slots, bud, scene) });
    debug_assert_eq!(obs.len(), manifest.inputs(), "the colony's observation is its manifest's");

    // The candidate rows: the Host slots as place rows, nearest first.
    let frame = crate::observe_v3::Frame::of(&a, scene.ring, fauna.tick);
    let mut rows = vec![Candidate::default(); n_body];
    let mut row_host: Vec<Option<LarvaHost>> = vec![None; n_body];
    for k in 0..n_slots {
        match slots.get(k) {
            Some(&(h, s, _)) => {
                let (x, z) = ((f64::from(s.x) + 0.5) * scene.v, (f64::from(s.z) + 0.5) * scene.v);
                let y = crate::surface_m(s.y, scene.v);
                rows.push(crate::subjects::place_row(&frame, &a, PlaceKind::Host, x, z, y, fauna.tick, t.forage_m, f64::INFINITY, false));
                row_host.push(Some(h));
            }
            None => {
                rows.push(Candidate::default());
                row_host.push(None);
            }
        }
    }
    let candidates = Candidates { rows };
    let mut mask = intent::intent_mask(menu, false, |f| candidates.any(f));
    let (forage, defend, bud_k) = (intent_index("forage"), intent_index("defend"), intent_index("bud"));
    mask[bud_k] &= bud_valid;
    let rec = a.intent;
    let early_end = if mask.get(usize::from(rec.held)).copied().unwrap_or(false) { None } else { Some(crate::EarlyEnd::Masked) };
    let prep = DecisionPrep {
        menu: menu.len(),
        intent_mask: mask.clone(),
        flat: candidates.flat(),
        kinds: candidates.rows.iter().map(|c| c.kind).collect(),
        keys: candidates.rows.iter().map(|c| c.key()).collect(),
        candidate_mask: candidates.mask(menu),
        held_row: candidates.row_of(rec.subject),
        early_end,
        candidates,
    };

    // Its controller: a loaded brain's memory first, as the shared stage does.
    let id = a.id;
    if fauna.controllers.has(id)
        && let Some(m) = fauna.side.brain_memory.remove(&id)
    {
        fauna.controllers.restore(id, &m);
    }
    let own = fauna.controllers.take(id);
    let installed = own.is_some();
    let mut c: Box<dyn crate::Controller> = own.unwrap_or_else(|| Box::new(crate::ColonyKeeper::with_config(fauna.config.teachers)));
    let (response, decision) = if obs.iter().all(|v| v.is_finite()) {
        c.decide(&obs, &prep.input())
    } else {
        (crate::Response::Body(crate::Actions::REST, crate::BodyActions::default()), None)
    };
    let layer = c.layer();
    if installed {
        fauna.controllers.set(id, c);
    }
    let resolved = crate::controller::resolve(response, &manifest);

    // The record: a brain's decision as it held it; a heuristic's proposal through the hold.
    let executed = crate::Executed { actions: crate::Actions::REST, ..crate::Executed::default() };
    match decision {
        Some(d) if layer == crate::Layer::Brain => intent::record_brain(fauna, i, crate::Steer::Heuristic, &d, &prep, executed),
        d => {
            let teach = d.map_or_else(intent::Teach::default, |d| {
                let n = menu.named.len();
                let k = (0..n).fold(0, |b, k| if d.proposal[k] > d.proposal[b] { k } else { b });
                let subject = d.subject.and_then(|r| prep.candidates.rows.get(r)).map_or(Subject::None, |c| c.subject);
                intent::Teach { name: Some(menu.named[k].name), subject, ..intent::Teach::default() }
            });
            intent::record(fauna, i, Founder::Colony, crate::Steer::Heuristic, teach, &mask, executed);
        }
    }

    // The actions, each under its own intent.
    let rec = fauna.animals[i].intent;
    let held = usize::from(rec.held);
    let c01 = |x: f64| if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 };
    let focus = if held == forage { c01(resolved.body.focus) } else { 0.0 };
    let focus_host = if focus > 0.0 { prep.candidates.row_of(rec.subject).and_then(|r| row_host.get(r).copied().flatten()) } else { None };
    let defend_v = if held == defend { c01(resolved.body.defend) } else { 0.0 };
    let release = held == bud_k && bud_valid && c01(resolved.body.release) > 0.0;
    if let Some(n) = fauna.ledger_mut().colony.held_samples.get_mut(held) {
        *n += 1;
    }
    {
        let b = &mut fauna.animals[i];
        b.colony.focus = if focus_host.is_some() { focus } else { 0.0 };
        b.colony.focus_host = focus_host;
        b.colony.defend = defend_v;
        b.colony.bites = 0;
        b.colony.last_body = b.body;
        b.colony.last_larvae = hatched;
    }

    // The tap (cloning targets): the sample's observation and decision, as every body's.
    if fauna.tap.is_some() {
        let gated = crate::BodyActions { focus, defend: defend_v, release: f64::from(release), ..crate::BodyActions::default() };
        let tick = fauna.tick;
        let obs_sample = crate::TapSample {
            tick,
            observation: obs,
            own: crate::Held { actions: crate::Actions::REST, body: resolved.body },
            executed: crate::Held { actions: crate::Actions::REST, body: gated },
            steer: crate::Steer::Heuristic,
        };
        let decision_sample = crate::TapDecision {
            tick,
            proposal_row: prep.candidates.row_of(rec.proposal_subject),
            held_row: prep.candidates.row_of(rec.subject),
            prep,
            held_before: a.intent.held,
            proposal: rec.proposal,
            held: rec.held,
            executed: rec.executed,
            overridden: rec.overridden,
        };
        if let Some(tap) = fauna.tap.as_mut() {
            tap.push(id, Founder::Colony, obs_sample);
            tap.push_decision(id, Founder::Colony, decision_sample);
        }
    }
    release
}

/// Whether the colony samples its controller this step: on its manifest's controller period
/// (10 s, the larva field's clock: every step), rounded up to whole steps.
fn sample_due(fauna: &(impl crate::live::AsSee + ?Sized), stride: u64) -> bool {
    let fauna = &fauna.see();
    let period = cubarium_voxel::ticks_at_least_one(fauna.config.manifest(Founder::Colony).controller_period_s.max(DT));
    let every = period.div_ceil(stride).max(1) * stride;
    cubarium_voxel::cadence::on_phase(fauna.tick, every, cubarium_voxel::cadence::LARVA)
}

/// **The colony phase** (colony plan §3-§6), called by `step::reproduce` right after the
/// larva field steps (and with births off, where only the buds wait): on the larva field's
/// clock, in order —
/// 1. **host loss**: a colony whose host is gone absconds to the nearest unguarded host if
///    it holds at least `found_workers`, else its matter goes to the litter and it departs
///    `Starved` in the deaths that follow (counted `died_host_lost`);
/// 2. **the samples** (C5, [`sample`]): each colony's observation, controller, intent record
///    and gated actions (`focus`, `defend`, the release);
/// 3. **defence's cost** (C4): `defend_cost` workers per bite its crown deterred since the
///    last step, to the litter;
/// 4. **kills**: every host's take at the hazards of the state before any take
///    ([`hazards`], a forage focus weighting its subject host), split by hazard;
/// 5. per colony: the **brood** matures a stage, the kill's `colony_yield` and the
///    **top-up** enter it (mineral over the colony's `n_tissue`, and the rest of a kill, to
///    the litter), the **turnover** goes to the litter, the excess over `split_workers`
///    flows to the **pool** while an unguarded host is in bud range, and a full pool it
///    **releases** under `bud` founds a daughter into `newborns` (births on).
///
/// A no-op off its clock and in any world without a colony body.
pub(crate) fn step(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora, newborns: &mut Vec<Animal>) {
    if !fauna.animals.iter().any(is_colony) {
        return;
    }
    let s = stride_ticks(&fauna.config);
    // TICK-TAILS: the larva clock's phase, so the colony phase still follows the larva field's
    // step on the same tick, off the other periodic pieces' ticks.
    if !cubarium_voxel::cadence::on_phase(fauna.tick, s, cubarium_voxel::cadence::LARVA) {
        return;
    }
    cubarium_voxel::voxel_seq!(spots, "colony.loss");
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::spot::count("colony.bodies", fauna.animals.iter().filter(|a| is_colony(a)).count() as u64);
    let dt = s as f64 * DT;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    fauna.world_geometry = Some((ring.x_m, v));
    fauna.world_wrap = Some(ring);
    let t = fauna.config.colony;
    let core = fauna.config.founder(Founder::Colony).core;
    let n_tissue = core.n_tissue.max(0.0);
    let wo = t.worker_organic;

    // The hosts a colony could move to (read lazily for host loss) and the hosts guarded now.
    let mut targets: Option<Vec<(LarvaHost, Site, f64)>> = None;
    // BIRTH-HITCHES: set when the scene's targets stand in for this read; the first use after
    // that is checked against the read itself in a debug build.
    let seeded = std::cell::Cell::new(false);
    let targets_of = |flora: &Flora, targets: &mut Option<Vec<(LarvaHost, Site, f64)>>| {
        if targets.is_none() {
            let fv = flora.view();
            *targets = Some(guardable(&fv, &t, &vine_leaf(&fv)));
        } else if cfg!(debug_assertions) && seeded.replace(false) {
            let fv = flora.view();
            let now = guardable(&fv, &t, &vine_leaf(&fv));
            assert!(targets.as_deref() == Some(now.as_slice()), "BIRTH-HITCHES: the scene's bud targets are the targets read at their first use");
        }
    };
    let mut guarded: BTreeSet<LarvaHost> =
        fauna.animals.iter().filter(|a| is_colony(a)).filter_map(|a| a.anchor.map(|x| x.host)).collect();

    // 1. Host loss.
    // TICK-TAIL-2: the stands a stand host may be, gathered once for the pass (host_stands's
    // test, one scan of the stands instead of one per colony): the pass writes litter only,
    // never a stand.
    let mut standing: Option<rustc_hash::FxHashSet<u64>> = None;
    let mut lost: BTreeSet<u64> = BTreeSet::new();
    for i in 0..fauna.animals.len() {
        let a = fauna.animals[i];
        let Some(Anchor { host }) = a.anchor else { continue };
        if !is_colony(&a) {
            continue;
        }
        let stands = match host {
            LarvaHost::Stand(id) => {
                let fv = flora.view();
                let set = standing.get_or_insert_with(|| stand_host_sites(&fv, fauna.pool_threads.max(1)).into_keys().collect());
                debug_assert_eq!(set.contains(&id), host_stands(&fv, host));
                set.contains(&id)
            }
            LarvaHost::Vine(_) | LarvaHost::Field { .. } => host_stands(&flora.view(), host),
        };
        if stands {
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
            fauna.ledger_mut().colony.absconds += 1;
        } else {
            // Too small to move, or nowhere to go: its workers, brood and pool to the litter
            // of its old site, and the shared deaths take it `Starved` (plan §12.5).
            let mut all = Books { organic: a.body, mineral: a.mineral, energy: a.energy };
            add(&mut all, a.colony.total());
            to_litter(fauna, flora, a.site, all, Out::Turnover);
            let b = &mut fauna.animals[i];
            b.body = 0.0;
            b.mineral = 0.0;
            b.energy = 0.0;
            b.colony = ColonyStores::default();
            fauna.ledger_mut().colony.died_host_lost += 1;
            lost.insert(a.id);
        }
    }

    // 2. The samples, on the colony's controller period.
    cubarium_voxel::voxel_seq_next!(spots, "colony.samples");
    let mut released: BTreeSet<u64> = BTreeSet::new();
    // BIRTH-HITCHES: what the scene read of the plants, kept for the budget. From the scene to
    // the budget's loop the plants take only litter (the samples read them, defence and kills
    // write litter and larvae), so the stands stand where they did and every vine's leaf and
    // every bud target are what the scene read: the budget's reads of them, the same.
    let mut kept: Option<(HostReads, BTreeMap<VineId, f64>)> = None;
    if sample_due(fauna, s) {
        let threads = fauna.pool_threads.max(1);
        let scene = cubarium_voxel::voxel_spot!("colony.scene", { Scene::of(fauna, &flora.view(), view, &t, &guarded, &lost, threads) });
        for i in 0..fauna.animals.len() {
            let a = &fauna.animals[i];
            if !is_colony(a) || lost.contains(&a.id) {
                continue;
            }
            if sample(fauna, flora, i, &scene) {
                released.insert(fauna.animals[i].id);
            }
        }
        if targets.is_none() {
            targets = Some(scene.targets);
            seeded.set(true);
        }
        kept = Some((scene.reads, scene.vines));
    }

    // 3. Defence's cost: `defend_cost` workers per deterred bite, pro rata to the litter.
    cubarium_voxel::voxel_seq_next!(spots, "colony.defend");
    for i in 0..fauna.animals.len() {
        let a = fauna.animals[i];
        if !is_colony(&a) || a.colony.deterred == 0 {
            continue;
        }
        fauna.animals[i].colony.deterred = 0;
        if lost.contains(&a.id) || !(a.body > 0.0) {
            continue;
        }
        let loss = (f64::from(a.colony.deterred) * t.defend_cost.max(0.0) * wo).min(a.body);
        if !(loss > 0.0) {
            continue;
        }
        let body = Books { organic: a.body, mineral: a.mineral, energy: a.energy };
        let dead = scaled(body, loss / a.body);
        let left = minus(body, dead);
        to_litter(fauna, flora, a.site, dead, Out::Defend);
        let b = &mut fauna.animals[i];
        b.body = left.organic.max(0.0);
        b.mineral = left.mineral.max(0.0);
        b.energy = left.energy.max(0.0);
    }

    // 4. Kills, order-free: every hazard read before any take.
    cubarium_voxel::voxel_seq_next!(spots, "colony.kills");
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
            // The larvae it took: `colony_take` takes only those outside the cover (BW-COVER).
            let before = fauna.ledger_mut().larva.eaten_colony;
            let Some(got) = crate::larva::colony_take(fauna, host, fraction) else { continue };
            let count = fauna.ledger_mut().larva.eaten_colony - before;
            let l = &mut fauna.ledger_mut().colony;
            l.kills += count;
            l.kills_organic += got.organic;
            match host {
                LarvaHost::Stand(_) => l.kills_tree += count,
                LarvaHost::Vine(_) => l.kills_vine += count,
                // RS-RIMLING: a patch is never a colony's home, and with `hunt_home_only` never
                // in its reach; counted with the vines (not a tree) if a territory takes one.
                LarvaHost::Field { .. } => l.kills_vine += count,
            }
            for (i, h) in takers {
                add(kills.entry(i).or_default(), scaled(books_of(got), h / sum));
                let share = count * h / sum;
                let home = fauna.animals[i].anchor.map(|x| x.host) == Some(host);
                let l = &mut fauna.ledger_mut().colony;
                if home {
                    l.kills_home += share;
                } else {
                    l.kills_reach += share;
                }
            }
        }
    }

    // 5. Each colony's budget, in id order.
    cubarium_voxel::voxel_seq_next!(spots, "colony.budget");
    let mature = if t.brood_s > 0.0 { -(-3.0 * dt / t.brood_s).exp_m1() } else { 1.0 };
    let die = -(-t.worker_death_per_s.max(0.0) * dt).exp_m1();
    let swarm = -(-t.swarm_per_h.max(0.0) / 3600.0 * dt).exp_m1();
    let remember = hour_weight(dt);
    let mut firsts: Option<Vec<rustc_hash::FxHashMap<u64, (usize, bool)>>> = None;
    let (kept_reads, kept_vines) = match kept {
        Some((reads, vines)) => (Some(reads), Some(vines)),
        None => (None, None),
    };
    let vines = if fauna.animals.iter().any(|a| is_colony(a) && matches!(a.anchor, Some(Anchor { host: LarvaHost::Vine(_) }))) {
        match kept_vines {
            Some(kept) => {
                debug_assert!(kept == vine_leaf(&flora.view()), "BIRTH-HITCHES: every vine's leaf is what the scene read");
                kept
            }
            None => vine_leaf(&flora.view()),
        }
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
        let into_brood = |c: &mut ColonyStores, excess: &mut Books, got: Books, yield_: f64| -> f64 {
            let o = (yield_ * got.organic).max(0.0);
            let m = got.mineral.min(n_tissue * o).max(0.0);
            let e = if got.organic > 0.0 { (got.energy * o / got.organic).min(got.energy).max(0.0) } else { 0.0 };
            let b = Books { organic: o, mineral: m, energy: e };
            add(&mut c.brood[0], b);
            add(excess, minus(got, b));
            o
        };
        if let Some(&got) = kills.get(&i) {
            into_brood(&mut c, &mut excess, got, t.colony_yield.clamp(0.0, 1.0));
        }
        // The top-up: sap from its vaulttree's reserve, fruit off its vine's faces.
        let la = {
            let fv = flora.view();
            // TICK-TAIL-2: a stand host's stand is the first of its id, read off one pooled
            // index of the stands (`stand_reads`, built at the first stand home) instead of a
            // scan of every stand per colony: the loop takes sap, fruit and litter, and never
            // adds, removes or moves a stand, so the index holds for the whole loop.
            let leaf = match home {
                LarvaHost::Stand(id) => {
                    let firsts = match &kept_reads {
                        Some(r) => &r.stands,
                        None => firsts.get_or_insert_with(|| stand_reads(&fv, fauna.pool_threads.max(1))),
                    };
                    let s = firsts.get((id % firsts.len().max(1) as u64) as usize).and_then(|m| m.get(&id)).map(|&(k, _)| &fv.stands[k]);
                    debug_assert!(match (s, fv.stand_by_id_near(id, None)) { (Some(a), Some(b)) => std::ptr::eq(a, b), (a, b) => a.is_none() && b.is_none() }, "TICK-TAIL-2: stand {id}'s first place");
                    s.map_or(0.0, |s| fv.edible_foliage(s))
                }
                LarvaHost::Vine(_) | LarvaHost::Field { .. } => host_leaf(&fv, &vines, home, None),
            };
            leaf * t.leaf_m2_per_foliage.max(0.0)
        };
        let want = t.sap_workers_per_m2.max(0.0) * la * t.worker_death_per_s.max(0.0) * wo * dt;
        let mut topped = 0.0;
        #[cfg(feature = "profile")]
        let _topup = cubarium_voxel::profile::spot::start("colony.topup");
        if want > 0.0 {
            let got = match home {
                LarvaHost::Stand(_) => flora.take_sap(site, want).map(|g| (g, true)),
                LarvaHost::Vine(id) => {
                    let faces: Vec<_> = flora.view().cover.iter().filter(|f| f.owner == id).map(|f| f.face).collect();
                    flora.take_fruit_patch(&faces, want).map(|g| (g, false))
                }
                LarvaHost::Field { .. } => None,
            };
            if let Some((g, sap)) = got {
                let l = fauna.ledger_mut();
                l.eaten_organic_in += g.organic;
                l.eaten_mineral_in += g.mineral;
                l.eaten_energy_in += g.energy;
                if sap {
                    l.colony.sap_in.add(g);
                } else {
                    l.eaten_by_food[crate::Food::Fruit.index()] += g.organic;
                    l.colony.fruit_in.add(g);
                }
                topped = into_brood(&mut c, &mut excess, books_of(g), 1.0);
            }
        }
        #[cfg(feature = "profile")]
        drop(_topup);
        to_litter(fauna, flora, site, excess, Out::Excess);
        // The turnover: workers die to the litter, their mineral and energy pro rata.
        let dead = scaled(body, die);
        body = minus(body, dead);
        to_litter(fauna, flora, site, dead, Out::Turnover);
        // The observation's hour averages: the top-up into brood and the turnover, per second.
        if dt > 0.0 {
            c.topup_rate += (topped / dt - c.topup_rate) * remember;
            c.upkeep_rate += (dead.organic / dt - c.upkeep_rate) * remember;
        }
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
        // The bud: a full pool it released under `bud` founds a daughter on the nearest
        // unguarded host (the sample checked one is in range; it is read again here, after any
        // bud this step).
        let found = t.found_workers * wo;
        let Some(to) = bud_to else { continue };
        if !fauna.births_enabled || !released.contains(&a.id) || !pool_full(&t, c.pool.organic) {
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
        if let Some(r) = fauna.census_readout_mut() {
            r.organic_given[Founder::Colony.index()] += parcel.organic;
        }
        let mut d = crate::step::newborn(
            fauna,
            (crate::Species::Frondgrazer, Some(Founder::Colony)),
            (dsite, dpose),
            parcel.organic,
            taken_of(parcel),
            core.lifespan_median_s,
            None,
        );
        // TEMPERAMENT: a colony body is neutral (its founder's table is inert).
        d.temperament = crate::Temperament::NEUTRAL;
        d.anchor = Some(Anchor { host: to });
        d.mother = Some(mother);
        if let Some(Anchor { host: from }) = a.anchor {
            let tick = fauna.tick;
            fauna.note_colony_event(ColonyEvent::Bud { tick, mother, daughter: d.id, from, to });
        }
        newborns.push(d);
        guarded.insert(to);
        fauna.ledger_mut().colony.buds += 1;
    }
}

/// **A colony's corpse** (plan §2, from the shared deaths path): its workers, brood and pool
/// to its host site's litter, whole; no carrion and no carcass record, so nothing
/// scavenges it. The death booked as any body's.
pub(crate) fn bury(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, a: &Animal, cause: Departure) {
    let corpse = Taken { organic: a.stored_organic(), mineral: a.stored_mineral(), energy: a.stored_energy() };
    fauna.ledger_mut().book_deposit(flora, a.site, DepositKind::Litter, corpse);
    fauna.ledger_mut().deaths += 1;
    fauna.ledger_mut().book_departure(a, cause);
}

/// **World founding** ([`Fauna::found_colonies`], [`crate::Founding::PerHost`], plan §4): a
/// colony of `world_found_workers` on every crowned vaulttree, then on every big vine (the
/// leafiest first) with no nest within `forage_m` of its root. How many were founded.
pub(crate) fn found(fauna: &mut crate::Fauna, world: &World, flora: &Flora) -> usize {
    let t = fauna.config.colony;
    let c = world.config();
    let v = c.voxel_m;
    let ring = c.wrap_m();
    let fv = flora.view();
    let mut cands = guardable(&fv, &t, &vine_leaf(&fv));
    // Trees first (host order), then vines by leaf, leafiest first.
    cands.sort_by(|a, b| {
        let vine = |h: &LarvaHost| matches!(h, LarvaHost::Vine(_));
        vine(&a.0).cmp(&vine(&b.0)).then(if vine(&a.0) { b.2.total_cmp(&a.2) } else { std::cmp::Ordering::Equal }).then(a.0.cmp(&b.0))
    });
    let mut guarded: BTreeSet<LarvaHost> =
        fauna.roster().iter().filter(|a| is_colony(a)).filter_map(|a| a.anchor.map(|x| x.host)).collect();
    let mut nests: Vec<Site> = fauna.roster().iter().filter(|a| is_colony(a)).map(|a| a.site).collect();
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

/// **Whether the colony defends its crown now** (COLONY C4): it holds `defend` and its
/// executed `defend` action is above 0.
pub fn defending(a: &Animal) -> bool {
    is_colony(a) && usize::from(a.intent.held) == intent_index("defend") && a.colony.defend > 0.0
}

/// **A host's foliage fraction** (§5's `Home` module; COLONY C4): a stand's foliage over the
/// capacity its wood carries (`alpha · wood`, the presenter's foliage states' measure); a
/// vine's mean leafiness over its covered faces. `None` when the host is gone (or a stand
/// carries no capacity, a vine no face).
pub fn foliage_fraction(fv: &FloraView<'_>, host: LarvaHost) -> Option<f64> {
    match host {
        LarvaHost::Stand(id) => {
            let s = fv.stands.iter().find(|s| s.id == id)?;
            let cap = fv.config.species(s.species).alpha * s.wood.max(0.0);
            (cap > 0.0).then(|| (s.foliage.max(0.0) / cap).max(0.0))
        }
        LarvaHost::Vine(id) => {
            let (n, leaf) = fv.cover.iter().filter(|f| f.owner == id).fold((0usize, 0.0), |(n, l), f| (n + 1, l + f.leafiness.max(0.0)));
            (n > 0).then(|| leaf / n as f64)
        }
        LarvaHost::Field { .. } => None,
    }
}

/// **A colony's floor**, organic: `min_workers × worker_organic` from the live config's colony
/// table (COLONY C6 fix: not the default table the placeholder physiology was built from).
pub fn body_min(config: &FaunaConfig) -> f64 {
    config.colony.min_workers.max(0.0) * config.colony.worker_organic.max(0.0)
}

/// **A foliage bite at a guarded stand** (COLONY C4, plan §6), read by the bite
/// (`step::founder_feed`) while the colonies are set aside: the index of the colony anchored to
/// the bitten stand among the set-aside bodies and the bite's factor, `1 − deter · defend`
/// while it defends, else 1. `None` for any meal but a stand's foliage, an unguarded stand,
/// and a seedporter's bite (never deterred).
pub(crate) fn guard_of(fauna: &(impl crate::live::AsSee + ?Sized), fv: &FloraView<'_>, meal: crate::body::Meal, biter: Founder) -> Option<(usize, f64)> {
    let fauna = &fauna.see();
    let crate::body::Meal::Stand { root, place, food: crate::Food::Foliage } = meal else { return None };
    if biter == Founder::Seedporter || fauna.anchored_aside.is_empty() {
        return None;
    }
    let stand = fv.stand_in(root, place)?.id;
    let k = fauna
        .anchored_aside
        .iter()
        .position(|a| is_colony(a) && a.anchor == Some(Anchor { host: LarvaHost::Stand(stand) }))?;
    let a = &fauna.anchored_aside[k];
    let deter = fauna.config.colony.deter;
    let factor = if defending(a) && deter.is_finite() {
        1.0 - deter.clamp(0.0, 1.0) * a.colony.defend.clamp(0.0, 1.0)
    } else {
        1.0
    };
    Some((k, factor))
}

/// **A foliage bite taken at a guarded stand** (COLONY C4): noted on the colony (its `Home`
/// module's "browsers biting"), and a deterred one counted for its cost and the ledger.
/// A deterred one is also recorded for the presenter ([`ColonyEvent::Deterred`]); `biter` is
/// the biting body's id.
pub(crate) fn note_bite(fauna: &mut crate::live::Cx<'_>, k: usize, factor: f64, biter: u64) {
    let Some(a) = fauna.anchored_aside.get_mut(k) else { return };
    a.colony.bites = a.colony.bites.saturating_add(1);
    if factor < 1.0 {
        a.colony.deterred = a.colony.deterred.saturating_add(1);
        let colony = a.id;
        fauna.ledger_mut().colony.bites_deterred += 1;
        let tick = fauna.tick;
        fauna.note_colony_event(ColonyEvent::Deterred { tick, colony, biter, factor });
    }
}

/// How many [`ColonyEvent`]s the layer keeps for the presenter; the oldest drop first.
pub const COLONY_EVENT_CAP: usize = 256;

/// **A colony moment the presenter draws** (COLONY-SHOW): presentation only, never saved and
/// read by no rule, so no sim number depends on it. [`crate::FaunaView::colony_events`] holds
/// the most recent [`COLONY_EVENT_CAP`], oldest first; a presenter keeps the last tick it read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColonyEvent {
    /// A foliage bite at a colony's home stand shrunk by its defence (factor < 1, counted
    /// where [`note_bite`] counts a deterred bite, including the fully deterred bite).
    Deterred { tick: u64, colony: u64, biter: u64, factor: f64 },
    /// A bud: the daughter is the new colony body's id as it stands in the world.
    Bud { tick: u64, mother: u64, daughter: u64, from: LarvaHost, to: LarvaHost },
}

/// **The colonies at a glance** (COLONY C6, the census's colony columns, plan §7): counts and
/// sums over the living colony bodies, and the hosts they guard.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColonyCensus {
    pub colonies: usize,
    pub on_trees: usize,
    pub on_vines: usize,
    pub workers: f64,
    /// Organic: workers, brood, swarm pools.
    pub body: f64,
    pub brood: f64,
    pub pool: f64,
    /// Colonies defending now ([`defending`]).
    pub defending: usize,
    /// Standing crowned vaulttrees, including stripped crowns, and those a colony guards.
    pub crowned: usize,
    pub crowned_guarded: usize,
    /// Big vines (the founding rule's, [`full_crown_leaf`]) and those a colony guards.
    pub big_vines: usize,
    pub big_vines_guarded: usize,
}

/// [`ColonyCensus`] now. Reads every colony body wherever it is (in the layer's bodies between
/// ticks).
pub fn census(fauna: &(impl crate::live::AsSee + ?Sized), fv: &FloraView<'_>) -> ColonyCensus {
    let fauna = &fauna.see();
    let mut c = ColonyCensus::default();
    let mut guarded: BTreeSet<LarvaHost> = BTreeSet::new();
    for a in fauna.animals.iter().chain(fauna.anchored_aside.iter()).filter(|a| is_colony(a)) {
        c.colonies += 1;
        match a.anchor.map(|x| x.host) {
            Some(LarvaHost::Stand(_)) => c.on_trees += 1,
            Some(LarvaHost::Vine(_)) => c.on_vines += 1,
            Some(LarvaHost::Field { .. }) | None => {}
        }
        if let Some(x) = a.anchor {
            guarded.insert(x.host);
        }
        c.workers += workers(&fauna.config, a);
        c.body += a.body;
        c.brood += brood(a);
        c.pool += swarm_pool(a);
        c.defending += usize::from(defending(a));
    }
    // Guarded share counts standing crowns even when stripped below settlement eligibility.
    for s in fv.stands.iter().filter(|s| s.species == crate::larva::STAND_HOST && s.profile_stage >= 1) {
        c.crowned += 1;
        c.crowned_guarded += usize::from(guarded.contains(&LarvaHost::Stand(s.id)));
    }
    for (h, _, _) in guardable(fv, &fauna.config.colony, &vine_leaf(fv)) {
        if let LarvaHost::Vine(_) = h {
            c.big_vines += 1;
            c.big_vines_guarded += usize::from(guarded.contains(&h));
        }
    }
    c
}

/// The extra reaches [`ColonyReach::whatif`] tries beyond `forage_m`, metres.
pub const REACH_WHATIF_M: [f64; 4] = [8.0, 10.0, 12.0, 15.0];
/// The vine-nest leaf floors [`ColonyReach::whatif`] tries, m² of leaf (`leaf_m2_per_foliage`):
/// `None` the colonies now only, `Some(0.0)` stands for "≥ half the live mean crowned tree".
pub const NEST_WHATIF_M2: [Option<f64>; 5] = [None, Some(20.0), Some(0.0), Some(10.0), Some(5.0)];

/// **Larvae in and out of the colonies' reach** (COLONY-REACH probe; a reader, no rule): a
/// larva host is in reach when its site is within `forage_m` of a living colony's nest, the
/// same `site_distance ≤ forage_m` filter [`hunts`] applies, so "out of reach" is exactly
/// "no colony's kill can touch it".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColonyReach {
    /// Larvae (eggs and hatched) on stands / vines, in some colony's reach and out of all.
    pub in_tree: f64,
    pub out_tree: f64,
    pub in_vine: f64,
    pub out_vine: f64,
    /// The big-vine threshold (`big_vine_leaf` × [`full_crown_leaf`]), m² of leaf.
    pub big_m2: f64,
    /// The live mean crowned vaulttree's edible foliage, m² of leaf (0: none).
    pub mean_crown_m2: f64,
    /// The five leafiest non-dormant vines' leaf, m², largest first (0 where fewer).
    pub vine_top_m2: [f64; 5],
    /// Non-dormant vines with leaf ≥ 20 m², and ≥ half the live mean crowned tree.
    pub vines_ge_20: usize,
    pub vines_ge_half_crown: usize,
    /// Big vines (the founding rule's) whose root a colony's reach covers, and not.
    pub big_covered: usize,
    pub big_uncovered: usize,
    /// Out-of-reach larva share if the reach were `forage_m` then each of [`REACH_WHATIF_M`]
    /// (rows) and every non-dormant vine at or above each of [`NEST_WHATIF_M2`]'s floors also
    /// held a colony (columns).
    pub whatif: [[f64; 5]; 5],
}

/// [`ColonyReach`] now. Reads every colony body wherever it is, as [`census`] does.
pub fn reach_census(
    fauna: &(impl crate::live::AsSee + ?Sized),
    fv: &FloraView<'_>,
    world: &cubarium_voxel::Config,
) -> ColonyReach {
    let fauna = &fauna.see();
    let mut r = ColonyReach::default();
    // The world config is already available on the first sample after a load.
    let v = world.voxel_m;
    let ring = world.wrap_m();
    let t = fauna.config.colony;
    let m2 = t.leaf_m2_per_foliage.max(0.0);
    let nests: Vec<Site> = fauna.animals.iter().chain(fauna.anchored_aside.iter()).filter(|a| is_colony(a) && a.anchor.is_some()).map(|a| a.site).collect();
    let near = |s: Site, pts: &[Site]| pts.iter().map(|&n| site_distance(n, s, v, ring)).fold(f64::INFINITY, f64::min);
    let hosts: Vec<(bool, Site, f64)> =
        fauna.larvae.hosts().map(|(k, h)| (matches!(k, LarvaHost::Vine(_)), h.site, h.count())).collect();
    for &(vine, s, n) in &hosts {
        let inr = near(s, &nests) <= t.forage_m;
        match (vine, inr) {
            (false, true) => r.in_tree += n,
            (false, false) => r.out_tree += n,
            (true, true) => r.in_vine += n,
            (true, false) => r.out_vine += n,
        }
    }
    let leaf = vine_leaf(fv);
    let live: Vec<(Site, f64)> = leaf
        .iter()
        .filter_map(|(&id, &l)| fv.cover.vine(id).filter(|x| !x.dormant).map(|x| (x.root, l * m2)))
        .collect();
    let crowns: Vec<f64> = fv.stands.iter().filter(|s| crate::larva::stand_hosts(fv, s)).map(|s| fv.edible_foliage(s) * m2).collect();
    r.mean_crown_m2 = if crowns.is_empty() { 0.0 } else { crowns.iter().sum::<f64>() / crowns.len() as f64 };
    r.big_m2 = t.big_vine_leaf.max(0.0) * full_crown_leaf(fv) * m2;
    let mut sorted: Vec<f64> = live.iter().map(|x| x.1).collect();
    sorted.sort_by(|a, b| b.total_cmp(a));
    for (k, x) in sorted.iter().take(5).enumerate() {
        r.vine_top_m2[k] = *x;
    }
    let half = 0.5 * r.mean_crown_m2;
    r.vines_ge_20 = sorted.iter().filter(|&&x| x >= 20.0).count();
    r.vines_ge_half_crown = if half > 0.0 { sorted.iter().filter(|&&x| x >= half).count() } else { 0 };
    for &(s, l) in &live {
        if l > 0.0 && l >= r.big_m2 {
            if near(s, &nests) <= t.forage_m {
                r.big_covered += 1;
            } else {
                r.big_uncovered += 1;
            }
        }
    }
    let total: f64 = hosts.iter().map(|h| h.2).sum();
    let reaches: Vec<f64> = std::iter::once(t.forage_m).chain(REACH_WHATIF_M).collect();
    for (j, floor) in NEST_WHATIF_M2.iter().enumerate() {
        let mut pts = nests.clone();
        if let Some(f) = floor {
            let f = if *f == 0.0 { half } else { *f };
            if f > 0.0 {
                pts.extend(live.iter().filter(|x| x.1 >= f).map(|x| x.0));
            }
        }
        let d: Vec<(f64, f64)> = hosts.iter().map(|&(_, s, n)| (near(s, &pts), n)).collect();
        for (i, &reach) in reaches.iter().enumerate() {
            let out: f64 = d.iter().filter(|x| x.0 > reach).map(|x| x.1).sum();
            r.whatif[i][j] = if total > 0.0 { out / total } else { f64::NAN };
        }
    }
    r
}

#[cfg(test)]
#[path = "sim_small_colony_indep_tests.rs"]
mod sim_small_colony_indep_tests;

#[cfg(test)]
#[path = "tick_tail_colony_tests.rs"]
mod tick_tail_colony_tests;

#[cfg(test)]
#[path = "tick_tail_colony_indep_tests.rs"]
mod tick_tail_colony_indep_tests;

#[cfg(test)]
#[path = "tick_tail_world_indep_tests.rs"]
mod tick_tail_world_indep_tests;

#[cfg(test)]
#[path = "review_sim_fix_forage_indep_tests.rs"]
mod review_sim_fix_forage_indep_tests;

#[cfg(test)]
#[path = "tick_tail_2_reads_indep_tests.rs"]
mod tick_tail_2_reads_indep_tests;

#[cfg(test)]
#[path = "tick_tail_2_world_indep_tests.rs"]
mod tick_tail_2_world_indep_tests;

#[cfg(test)]
#[path = "birth_hitches_colony_indep_tests.rs"]
mod birth_hitches_colony_indep_tests;
