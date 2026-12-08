//! **The rimling's flying adults as pods** (RS-SEAMS; plan `/build/scratch/RIMLING-PLAN/plan.md`
//! §2 "Rimling stocks", design note `design/rimling-bird-bellwing-2026-12-03.md`).
//!
//! Plainly: a swarm of tiny insects is a group object with a headcount that moves as one. A pod
//! is one such group: where it is, a whole number of heads, and the matter they hold together
//! (structure, reserve, their mineral and energy, a pesticide dose). A pod is either settled on
//! a host plant or flying toward one. Nothing here is an animal body: the rimling is a counted
//! lineage ([`crate::Founding::Pods`]).
//!
//! This module holds the stored state and the parts other packages share:
//! - [`PodField`]: every pod, sorted by id, saved by name, counted in the layer's organic,
//!   mineral and energy totals ([`crate::FaunaView::organic`]);
//! - [`PodField::take_one`]: a hunter's catch, exactly one head and its share of every store;
//! - [`PodBins`]: the flying pods binned on the plane, rebuilt once a tick before the senses
//!   ([`crate::step`]), for a hunter's radius query;
//! - [`PodCatch`]: a hunter's claim on one head of one pod, resolved in the act's serial pass
//!   in id order ([`crate::step`]'s act), the parcel handed to [`crate::skewgaze::deliver_catch`];
//! - [`RimlingConfig`]: the clocks and bounds (`fauna.rimling.*`).
//!
//! The behaviour (motion, feeding, upkeep, laying, ageing, lift, split, land, merge) is the
//! next package's: [`step_motion`] and [`step_ecology`] are its hooks, called on their clocks
//! from the births' serial lane, and do nothing yet.

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::Flora;
use serde::{Deserialize, Serialize};

use crate::larva::LarvaHost;

/// **The rimling's clocks and bounds** (`fauna.rimling.*`; every number a knob with a registry
/// row). The clocks are the plan's (§2 "Pod behaviour"): flying pods move at 4 Hz, pod ecology
/// runs every 2 s, the soil egg bank every 10 s.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RimlingConfig {
    /// The flying pods' motion clock, seconds ([`step_motion`]). 0.25 (4 Hz).
    pub pod_move_s: f64,
    /// The pods' ecology clock, seconds ([`step_ecology`]: feeding, upkeep, laying, ageing,
    /// lift, split, landing, merging). 2.
    pub pod_step_s: f64,
    /// The soil egg bank's clock, seconds ([`crate::rimling_eggs::step`]). 10, the larva
    /// field's.
    pub egg_step_s: f64,
    /// Egg cohorts one soil cell holds at most ([`crate::rimling_eggs::EggBank`]). 4.
    pub egg_cohorts_max: u32,
    /// Age bins one pod holds at most ([`RimlingPod::ages`]): merging pods add their bins, so
    /// joining young adults never makes old ones young. 4.
    pub pod_age_bins: u32,
    /// The side of a [`PodBins`] cell, metres: a compute bound, not ecology (a query reads the
    /// cells its reach meets and filters by distance). 2.
    pub pod_bin_m: f64,
}

impl Default for RimlingConfig {
    fn default() -> RimlingConfig {
        RimlingConfig { pod_move_s: 0.25, pod_step_s: 2.0, egg_step_s: 10.0, egg_cohorts_max: 4, pod_age_bins: 4, pod_bin_m: 2.0 }
    }
}

/// Where a pod is in its life: on a host plant, or in the air.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PodState {
    /// Settled on a host plant, feeding there.
    Settled { host: LarvaHost },
    /// In the air, toward `goal` (a host it has chosen) or none yet (drifting).
    Flying { goal: Option<LarvaHost> },
}

/// One age bin of a pod: `count` heads that emerged at `born_s` (the world's time, seconds).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AgeBin {
    pub count: u32,
    pub born_s: f64,
}

/// **One pod** (module note): `count` whole rimlings holding `body` (structure) and `reserve`
/// organic in all, with their `mineral` and `energy`, and a pesticide `dose` (0 until the colony
/// can spray). Its heads by emergence time are its `ages` (they sum to `count`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RimlingPod {
    pub id: u64,
    /// Where it is now and where it was at its last motion step, metres: `[x, height above the
    /// world's floor, z]`. Between motion steps a reader may interpolate.
    pub pos: [f64; 3],
    pub prev_pos: [f64; 3],
    pub state: PodState,
    /// Whole heads; never 0 in a stored pod (an empty pod is deleted).
    pub count: u32,
    pub body: f64,
    pub reserve: f64,
    pub mineral: f64,
    pub energy: f64,
    /// Heads by emergence time, oldest first, at most [`RimlingConfig::pod_age_bins`].
    pub ages: Vec<AgeBin>,
    /// Seconds unfed (upkeep unpaid).
    #[serde(default)]
    pub unfed_s: f64,
    /// Seconds since it last laid.
    #[serde(default)]
    pub lay_s: f64,
    /// The pesticide dose the pod holds in all (0 today; the colony's spraying is later).
    #[serde(default)]
    pub dose: f64,
}

impl RimlingPod {
    /// Its organic matter: structure and reserve.
    pub fn organic(&self) -> f64 {
        self.body + self.reserve
    }

    /// Whether it is in the air.
    pub fn flying(&self) -> bool {
        matches!(self.state, PodState::Flying { .. })
    }
}

/// **One caught rimling** ([`PodField::take_one`]): its organic matter (structure and reserve),
/// their mineral and energy, and its pesticide dose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Parcel {
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
    pub dose: f64,
}

/// **Every pod in the world**, sorted by id, and the id the next pod takes (ids never repeat).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PodField {
    pub next_id: u64,
    pods: Vec<RimlingPod>,
}

/// An empty field, for views that carry no pods.
pub static NO_PODS: PodField = PodField::new();

impl PodField {
    pub const fn new() -> PodField {
        PodField { next_id: 0, pods: Vec::new() }
    }

    /// Every pod, in id order.
    pub fn pods(&self) -> &[RimlingPod] {
        &self.pods
    }

    pub fn is_empty(&self) -> bool {
        self.pods.is_empty()
    }

    /// The pod with id `id`.
    pub fn get(&self, id: u64) -> Option<&RimlingPod> {
        self.pods.binary_search_by_key(&id, |p| p.id).ok().map(|k| &self.pods[k])
    }

    /// The pod with id `id`, to change in place (its id is not to change).
    pub fn get_mut(&mut self, id: u64) -> Option<&mut RimlingPod> {
        self.pods.binary_search_by_key(&id, |p| p.id).ok().map(|k| &mut self.pods[k])
    }

    /// Add `pod` under the next id (its own `id` is replaced), keeping the id order; the id.
    /// A pod with no heads is not stored (`None`).
    pub fn add(&mut self, mut pod: RimlingPod) -> Option<u64> {
        if pod.count == 0 {
            return None;
        }
        pod.id = self.next_id;
        self.next_id += 1;
        self.pods.push(pod);
        Some(self.next_id - 1)
    }

    /// Remove the pod with id `id` and hand it back.
    pub fn remove(&mut self, id: u64) -> Option<RimlingPod> {
        self.pods.binary_search_by_key(&id, |p| p.id).ok().map(|k| self.pods.remove(k))
    }

    /// Heads in every pod.
    pub fn heads(&self) -> u64 {
        self.pods.iter().map(|p| u64::from(p.count)).sum()
    }

    pub fn organic(&self) -> f64 {
        self.pods.iter().map(RimlingPod::organic).sum()
    }

    pub fn mineral(&self) -> f64 {
        self.pods.iter().map(|p| p.mineral).sum()
    }

    pub fn energy(&self) -> f64 {
        self.pods.iter().map(|p| p.energy).sum()
    }

    pub fn dose(&self) -> f64 {
        self.pods.iter().map(|p| p.dose).sum()
    }

    /// **One head out of pod `id`** (a catch): exactly one rimling and its share (one over the
    /// heads) of the pod's structure, reserve, mineral, energy and dose; the head comes off the
    /// oldest age bin that holds one. The last head takes the exact remainder of every store
    /// and the pod is deleted. `None`, changing nothing, for an id no pod holds (a stale or
    /// reused claim takes nothing).
    pub fn take_one(&mut self, id: u64) -> Option<Parcel> {
        let k = self.pods.binary_search_by_key(&id, |p| p.id).ok()?;
        let p = &mut self.pods[k];
        if p.count <= 1 {
            debug_assert_eq!(p.count, 1, "a stored pod holds at least one head");
            let p = self.pods.remove(k);
            return Some(Parcel { organic: p.body + p.reserve, mineral: p.mineral, energy: p.energy, dose: p.dose });
        }
        let share = 1.0 / f64::from(p.count);
        let (body, reserve, mineral, energy, dose) =
            (p.body * share, p.reserve * share, p.mineral * share, p.energy * share, p.dose * share);
        p.body -= body;
        p.reserve -= reserve;
        p.mineral -= mineral;
        p.energy -= energy;
        p.dose -= dose;
        p.count -= 1;
        if let Some(bin) = p.ages.iter_mut().find(|b| b.count > 0) {
            bin.count -= 1;
        }
        p.ages.retain(|b| b.count > 0);
        Some(Parcel { organic: body + reserve, mineral, energy, dose })
    }
}

impl cubarium_voxel::memory::HeapBytes for PodField {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "pods"), &self.pods);
        for pod in &self.pods {
            r.vec(&child(p, "pods.ages"), &pod.ages);
        }
    }
}

/// **The flying pods binned on the plane** (the frozen sensing view's: rebuilt once a tick,
/// before the senses, from the pods' positions as they stand): a hunter's radius query reads
/// the bins its reach meets and keeps the pods within it by the world's wrapped distance
/// (across every seam the world wraps), as [`crate::body_bins`] does for bodies.
#[derive(Clone, Debug, Default)]
pub struct PodBins {
    bins: crate::body_bins::BodyBins,
    /// `(pod id, x, height, z)` of each binned pod, in the pod field's id order: a bin index.
    at: Vec<(u64, [f64; 3])>,
    ring: Option<cubarium_voxel::WrapM>,
    /// The tick it was built at (never built: `None`, and it reads empty).
    pub built: Option<u64>,
}

impl PodBins {
    /// The flying pods of `field` on the world `ring`, in cells at least `bin_m` on a side.
    pub fn build(field: &PodField, ring: cubarium_voxel::WrapM, bin_m: f64, tick: u64) -> PodBins {
        let at: Vec<(u64, [f64; 3])> = field.pods.iter().filter(|p| p.flying()).map(|p| (p.id, p.pos)).collect();
        let bins = crate::body_bins::BodyBins::build(ring, bin_m, at.iter().enumerate().map(|(k, (_, pos))| (k as u32, pos[0], pos[2])));
        PodBins { bins, at, ring: Some(ring), built: Some(tick) }
    }

    /// How many flying pods it holds.
    pub fn len(&self) -> usize {
        self.at.len()
    }

    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }

    /// The flying pods within `reach` metres of `(x, z)` on the plane (the wrapped distance),
    /// as `(pod id, position)`, in ascending id, into `out` (cleared first).
    pub fn around(&self, x: f64, z: f64, reach: f64, out: &mut Vec<(u64, [f64; 3])>) {
        out.clear();
        let Some(ring) = self.ring else { return };
        if self.at.is_empty() {
            return;
        }
        let mut idx = Vec::new();
        self.bins.around(x, z, reach, &mut idx);
        let r2 = reach * reach;
        // The bin indices come back ascending, and the index order is the id order.
        out.extend(idx.into_iter().map(|k| self.at[k as usize]).filter(|(_, p)| ring.dist2((x, z), (p[0], p[2])) <= r2));
    }
}

/// **A hunter's claim on one head of one pod** (RS-SEAMS): collected from per-body rules (a
/// hunter's own decision pushes it through [`claim_catch`]) and resolved in the act's serial
/// pass at the hunter's turn, in id order, through [`PodField::take_one`]; a claim on a pod
/// emptied or deleted before its turn takes nothing. `for_nest`: the catch is carried to the
/// hunter's nest rather than eaten ([`crate::skewgaze::deliver_catch`] decides).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PodCatch {
    pub hunter: u64,
    pub pod: u64,
    pub for_nest: bool,
}

/// Claim one head of pod `pod` for the deciding body (module note, [`PodCatch`]). The next
/// package's hunting is its first caller.
#[allow(dead_code)]
pub(crate) fn claim_catch(o: &mut crate::own::Own<'_>, pod: u64, for_nest: bool) {
    let hunter = o.me.id;
    o.claim(move |cx| cx.pod_catches.push(PodCatch { hunter, pod, for_nest }));
}

/// **The rimling's books** (`FaunaLedger::rimling`): what the hooks of this package book; the
/// next packages add theirs here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RimlingBooks {
    /// Heads taken out of pods by hunters' catches, and their organic matter.
    pub caught: u64,
    pub caught_organic: f64,
}

/// **The flying pods' motion** (the next package's hook): run every
/// [`RimlingConfig::pod_move_s`] from the births' serial lane. Nothing yet.
pub(crate) fn step_motion(_fauna: &mut crate::live::Cx<'_>, _view: &VoxelView<'_>, _flora: &mut Flora) {}

/// **The pods' ecology** (the next package's hook): run every [`RimlingConfig::pod_step_s`] on
/// its phase ([`cubarium_voxel::cadence::RIMLING`]) from the births' serial lane. Nothing yet.
pub(crate) fn step_ecology(_fauna: &mut crate::live::Cx<'_>, _view: &VoxelView<'_>, _flora: &mut Flora) {}

#[cfg(test)]
#[path = "pods_tests.rs"]
mod tests;
