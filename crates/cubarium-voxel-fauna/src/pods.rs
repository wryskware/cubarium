//! **The rimling's flying adults as pods** (RS-SEAMS, RS-RIMLING; plan
//! `/build/scratch/RIMLING-PLAN/plan.md` §2 "Rimling stocks" and "Pod behaviour", design note
//! `design/rimling-bird-bellwing-2026-12-03.md`).
//!
//! Plainly: a swarm of tiny insects is a group object with a headcount that moves as one. A pod
//! is one such group: where it is, a whole number of heads, and the matter they hold together
//! (structure, reserve, their mineral and energy, a pesticide dose). A pod is either settled on
//! a host plant or flying toward one. Nothing here is an animal body: the rimling is a counted
//! lineage ([`crate::Founding::Pods`]).
//!
//! The stored state and the parts other packages share:
//! - [`PodField`]: every pod, sorted by id, saved by name, counted in the layer's organic,
//!   mineral and energy totals ([`crate::FaunaView::organic`]);
//! - [`PodField::take_one`]: a hunter's catch, exactly one head and its share of every store;
//! - [`PodBins`]: every pod, flying or settled on its host, binned on the plane, rebuilt once a
//!   tick before the senses ([`crate::step`]), for a hunter's radius query;
//! - [`PodCatch`]: a hunter's claim on one head of one pod, resolved in the act's serial pass
//!   in id order ([`crate::step`]'s act), the parcel handed to [`crate::skewgaze::deliver_catch`];
//! - [`RimlingConfig`]: the clocks, bounds and rates (`fauna.rimling.*`).
//!
//! The behaviour (RS-RIMLING), on two clocks from the births' serial lane:
//! - [`step_motion`] (every `pod_move_s`, 4 Hz): each flying pod flies one segment toward its
//!   goal, inside a height band over the ground and never through a solid voxel, the world's
//!   seams wrapped; at night a lit lanternjaw lure within `lure_draw_m` turns it toward the lure
//!   and a strike takes one head ([`take_one_of`]); a pod at its goal lands, and a landing pod
//!   joins a pod settled on the same host.
//! - [`step_ecology`] (every `pod_step_s`, 2 s): a settled pod feeds through the same insect
//!   withdrawals as the young ([`crate::larva::take_leaf`]) and pays its upkeep, a flying one its
//!   upkeep and flight from its reserve; heads age in bins and die whole by keyed draws (the
//!   background rate, old age at the lineage's median life, starvation), to litter at the local
//!   support, never carrion; a settled pod lays into damp topsoil under its host
//!   ([`crate::rimling_eggs`]); it lifts when its host's leaf falls under `lift_leaf_s` of its
//!   need, its host is gone, or it has stayed `hop_s`; at lift the nearest host within a row hop
//!   that can hold it takes it whole, else it splits up to `split_ways` by spare leaf (children
//!   at least `split_min_heads`) and the rest drifts, burning reserve; flying pods that meet with
//!   similar headings merge (at most `max_heads`).
//!
//! Emergence ([`emerge`]) moves the young's whole heads into a pod at their host; explicit
//! founding ([`crate::Fauna::found_rimlings`]) places paid eggs, young and pods for tests and
//! runs. Every flow is booked in [`RimlingBooks`].

use cubarium_voxel::{DT, KeyedRng, VoxelView};
use cubarium_voxel_flora::{DepositKind, Face as VineFace, FaceLayer, Flora, FloraView, Site, Taken};
use serde::{Deserialize, Serialize};

use crate::larva::{Larva, LarvaHost};
use crate::Founder;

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
    // --- RS-RIMLING: flight (plan §2 "Pod behaviour"; Neon's numbers, each a starting knob) ---
    /// A flying pod's speed, m/s. 1.2: a small insect's flight.
    pub cruise_m_s: f64,
    /// The height it cruises at over the ground under it, metres. 0.8.
    pub cruise_height_m: f64,
    /// The height band it keeps over the ground under it, metres: never lower than
    /// `band_min_m` (0.15) nor higher than `band_max_m` (4).
    pub band_min_m: f64,
    pub band_max_m: f64,
    /// It lands when this near its goal host's landing point on the plane, metres. 0.3.
    pub land_m: f64,
    // --- feeding and upkeep ---
    /// Leaf one adult eats at most, kg dry a second: the note's 0.12 g a world day (720 s).
    pub eat_per_head_s: f64,
    /// The reserve an adult keeps at most, × its structure. 0.5.
    pub reserve_max: f64,
    /// Background death rate of an adult, per second (disease, accidents; the hunters' catches
    /// are their own). 1e-4 (about 7 % a world day).
    pub death_per_s: f64,
    /// A pod whose reserve has run out and whose upkeep comes off its structure dies whole
    /// after this long, seconds. 720 (a world day).
    pub starve_s: f64,
    // --- laying ---
    /// A settled pod lays at most this often, seconds. 180 (a quarter world day).
    pub lay_every_s: f64,
    /// Eggs one head lays at a laying at most (half the heads are females). 1.
    pub eggs_per_head: f64,
    /// The reserve kept back from laying, × structure. 0.25.
    pub lay_reserve_floor: f64,
    /// Topsoil under the host this damp (its pore fill, 0..1) or wetter takes eggs. 0.25.
    pub lay_moisture_min: f64,
    // --- lift, split, landing and merging ---
    /// A settled pod lifts when its host's edible leaf is under this long of its heads' eating,
    /// seconds. 360 (half a world day).
    pub lift_leaf_s: f64,
    /// A healthy pod lifts after staying this long on one host, seconds: the short hops that
    /// put residents in the air where birds catch them. 252 (0.35 world days).
    pub hop_s: f64,
    /// The hosts a lifting pod considers lie within this, metres. 5.
    pub sense_m: f64,
    /// The nearest host within this that can hold the whole pod takes it whole (a dense row),
    /// metres. 2.
    pub row_hop_m: f64,
    /// A lifting pod that no near host takes whole splits at most this many ways by spare leaf.
    pub split_ways: u32,
    /// A split's child holds at least this many heads. 10.
    pub split_min_heads: u32,
    /// The heads no host takes drift this long before they look again, seconds; a flying pod
    /// still short of its goal this long looks again too. 30.
    pub drift_s: f64,
    /// Flying pods this near, metres, with headings within `merge_heading_deg`, merge. 1.
    pub merge_m: f64,
    pub merge_heading_deg: f64,
    /// A merge of flying pods never makes one of more heads than this. 500.
    pub max_heads: u32,
    // --- the lanternjaw's lure ---
    /// A lit lure draws a flying pod within this, metres. 3 ("within a few metres").
    pub lure_draw_m: f64,
    /// A hungry jaw whose lure a pod comes this near strikes and takes one head, metres. 0.3.
    pub lure_strike_m: f64,
    // --- the soil eggs (RS-RIMLING, [`crate::rimling_eggs`]) ---
    /// Eggs this old can hatch, seconds. 720 (a world day).
    pub egg_mature_s: f64,
    /// Eggs lose viability at this rate, per second: about 40 world days to half. 2.4e-5.
    pub egg_viability_per_s: f64,
    /// ... and this much faster under standing water, per second: about 2 world days from
    /// whole to `egg_viable_min`. 1.6e-3.
    pub egg_drown_per_s: f64,
    /// A cohort whose viability falls under this dies, to litter. 0.1.
    pub egg_viable_min: f64,
    /// Mature eggs hatch after a rain once their soil's moisture (pore fill, 0..1) reaches
    /// this. 0.35.
    pub egg_hatch_moisture: f64,
    /// Hatchlings climb onto the nearest leafy host within this, metres. 0.5.
    pub hatch_reach_m: f64,
}

impl Default for RimlingConfig {
    fn default() -> RimlingConfig {
        RimlingConfig {
            pod_move_s: 0.25,
            pod_step_s: 2.0,
            egg_step_s: 10.0,
            egg_cohorts_max: 4,
            pod_age_bins: 4,
            pod_bin_m: 2.0,
            cruise_m_s: 1.2,
            cruise_height_m: 0.8,
            band_min_m: 0.15,
            band_max_m: 4.0,
            land_m: 0.3,
            eat_per_head_s: 1.2e-4 / 720.0,
            reserve_max: 0.5,
            death_per_s: 1.0e-4,
            starve_s: 720.0,
            lay_every_s: 180.0,
            eggs_per_head: 1.0,
            lay_reserve_floor: 0.25,
            lay_moisture_min: 0.25,
            lift_leaf_s: 360.0,
            hop_s: 252.0,
            sense_m: 5.0,
            row_hop_m: 2.0,
            split_ways: 3,
            split_min_heads: 10,
            drift_s: 30.0,
            merge_m: 1.0,
            merge_heading_deg: 60.0,
            max_heads: 500,
            lure_draw_m: 3.0,
            lure_strike_m: 0.3,
            egg_mature_s: 720.0,
            egg_viability_per_s: 2.4e-5,
            egg_drown_per_s: 1.6e-3,
            egg_viable_min: 0.1,
            egg_hatch_moisture: 0.35,
            hatch_reach_m: 0.5,
        }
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
    /// RS-RIMLING: where it is going and how long it has been at it ([`Trip`]).
    #[serde(default)]
    pub trip: Trip,
}

/// **A pod's trip** (RS-RIMLING): where a flying pod flies to, how long it has stayed on its host
/// or been on its way, and its host's (or goal's) site and vine face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trip {
    /// The point a flying pod flies to (its goal host's landing point, or the end of its
    /// drift), metres `[x, height, z]`.
    pub to: [f64; 3],
    /// Seconds since it settled (settled) or set off (flying).
    pub stay_s: f64,
    /// Its host's site (a stand's site, a vine's root, a patch's leafiest cell): where it lays
    /// and where its dead fall; a flying pod's goal's.
    pub site: Option<Site>,
    /// A vine host's face (its young's anchor, where it feeds).
    pub anchor: Option<VineFace>,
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
        let parcel = take_one_of(&mut self.pods[k]);
        if self.pods[k].count == 0 {
            self.pods.remove(k);
        }
        Some(parcel)
    }
}

/// **One head out of pod `p`** ([`PodField::take_one`]'s rule, for a pod in hand): one rimling
/// and its share of every store, off the oldest age bin holding one; the last head takes the
/// exact remainder and leaves the pod with none (its owner deletes it).
pub(crate) fn take_one_of(p: &mut RimlingPod) -> Parcel {
    if p.count <= 1 {
        debug_assert_eq!(p.count, 1, "a stored pod holds at least one head");
        let all = Parcel { organic: p.body + p.reserve, mineral: p.mineral, energy: p.energy, dose: p.dose };
        *p = RimlingPod { count: 0, body: 0.0, reserve: 0.0, mineral: 0.0, energy: 0.0, dose: 0.0, ages: Vec::new(), ..p.clone() };
        return all;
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
    Parcel { organic: body + reserve, mineral, energy, dose }
}

/// The share of a pod's stores some heads take: structure, reserve, mineral, energy, dose.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Share {
    pub(crate) body: f64,
    pub(crate) reserve: f64,
    pub(crate) mineral: f64,
    pub(crate) energy: f64,
    pub(crate) dose: f64,
}

impl Share {
    pub(crate) fn taken(&self) -> Taken {
        Taken { organic: self.body + self.reserve, mineral: self.mineral, energy: self.energy }
    }
}

/// **Whole heads out of a pod by age bin** (RS-RIMLING): `per_bin[k]` heads off bin `k` (at
/// most what it holds), with their share of every store (heads over heads); taking every head
/// takes the exact remainder and leaves the pod empty. The heads taken and their share.
pub(crate) fn take_heads(p: &mut RimlingPod, per_bin: &[u32]) -> (u32, Share) {
    let n: u32 = p.ages.iter().zip(per_bin).map(|(b, k)| (*k).min(b.count)).sum();
    if n == 0 {
        return (0, Share::default());
    }
    if n >= p.count {
        let all = Share { body: p.body, reserve: p.reserve, mineral: p.mineral, energy: p.energy, dose: p.dose };
        let heads = p.count;
        p.count = 0;
        p.body = 0.0;
        p.reserve = 0.0;
        p.mineral = 0.0;
        p.energy = 0.0;
        p.dose = 0.0;
        p.ages.clear();
        return (heads, all);
    }
    let f = f64::from(n) / f64::from(p.count);
    let out = Share { body: p.body * f, reserve: p.reserve * f, mineral: p.mineral * f, energy: p.energy * f, dose: p.dose * f };
    p.body -= out.body;
    p.reserve -= out.reserve;
    p.mineral -= out.mineral;
    p.energy -= out.energy;
    p.dose -= out.dose;
    p.count -= n;
    for (b, k) in p.ages.iter_mut().zip(per_bin) {
        b.count -= (*k).min(b.count);
    }
    p.ages.retain(|b| b.count > 0);
    (n, out)
}

/// `heads` of a pod's heads spread over its age bins in proportion (largest remainders first,
/// then bin order): whole heads, summing to `heads.min(count)`.
pub(crate) fn spread_over_bins(p: &RimlingPod, heads: u32) -> Vec<u32> {
    let total = u64::from(p.count.max(1));
    let want = u64::from(heads.min(p.count));
    let mut alloc: Vec<u32> = p.ages.iter().map(|b| (u64::from(b.count) * want / total) as u32).collect();
    let mut left = want - alloc.iter().map(|&a| u64::from(a)).sum::<u64>();
    let mut order: Vec<usize> = (0..p.ages.len()).collect();
    order.sort_by_key(|&k| (std::cmp::Reverse((u64::from(p.ages[k].count) * want) % total), k));
    for k in order {
        if left == 0 {
            break;
        }
        if alloc[k] < p.ages[k].count {
            alloc[k] += 1;
            left -= 1;
        }
    }
    alloc
}

/// **A pod split off** (RS-RIMLING): `heads` of `p`'s heads, spread over its age bins in
/// proportion, with their share of every store, as a new pod at `p`'s place in `p`'s state and
/// clocks (its id is the field's to give). `None` for no heads or all of them.
pub(crate) fn split_off(p: &mut RimlingPod, heads: u32) -> Option<RimlingPod> {
    if heads == 0 || heads >= p.count {
        return None;
    }
    let per = spread_over_bins(p, heads);
    let ages: Vec<AgeBin> =
        p.ages.iter().zip(&per).filter(|(_, k)| **k > 0).map(|(b, k)| AgeBin { count: *k, born_s: b.born_s }).collect();
    let (n, share) = take_heads(p, &per);
    Some(RimlingPod {
        id: 0,
        pos: p.pos,
        prev_pos: p.prev_pos,
        state: p.state,
        count: n,
        body: share.body,
        reserve: share.reserve,
        mineral: share.mineral,
        energy: share.energy,
        ages,
        unfed_s: p.unfed_s,
        lay_s: p.lay_s,
        dose: share.dose,
        trip: p.trip,
    })
}

/// **Pod `b` merged into pod `a`** (RS-RIMLING): heads and every store added; the clocks by
/// heads; the age bins joined, the closest two of them merged at the older's time while there
/// are more than `bins_max`, so a merge never makes old heads young. `a` keeps its id, place,
/// state and trip.
pub(crate) fn merge(a: &mut RimlingPod, b: RimlingPod, bins_max: u32) {
    let (na, nb) = (f64::from(a.count), f64::from(b.count));
    let n = na + nb;
    if n > 0.0 {
        a.unfed_s = (a.unfed_s * na + b.unfed_s * nb) / n;
        a.lay_s = (a.lay_s * na + b.lay_s * nb) / n;
    }
    a.count += b.count;
    a.body += b.body;
    a.reserve += b.reserve;
    a.mineral += b.mineral;
    a.energy += b.energy;
    a.dose += b.dose;
    a.ages.extend(b.ages);
    a.ages.sort_by(|x, y| x.born_s.total_cmp(&y.born_s));
    let most = bins_max.max(1) as usize;
    while a.ages.len() > most {
        // The two closest in time; the earlier pair among equals.
        let k = (0..a.ages.len() - 1)
            .min_by(|&i, &j| (a.ages[i + 1].born_s - a.ages[i].born_s).total_cmp(&(a.ages[j + 1].born_s - a.ages[j].born_s)).then(i.cmp(&j)))
            .expect("two bins at least");
        let later = a.ages.remove(k + 1);
        a.ages[k].count += later.count;
        a.ages[k].born_s = a.ages[k].born_s.min(later.born_s);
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

/// **The pods binned on the plane, flying or settled** (Wrysk 2026-12-10: the skewgaze takes
/// rimlings that are not flying too; the frozen sensing view's: rebuilt once a tick,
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
    /// Every pod of `field` on the world `ring`, in cells at least `bin_m` on a side.
    pub fn build(field: &PodField, ring: cubarium_voxel::WrapM, bin_m: f64, tick: u64) -> PodBins {
        let at: Vec<(u64, [f64; 3])> = field.pods.iter().map(|p| (p.id, p.pos)).collect();
        let bins = crate::body_bins::BodyBins::build(ring, bin_m, at.iter().enumerate().map(|(k, (_, pos))| (k as u32, pos[0], pos[2])));
        PodBins { bins, at, ring: Some(ring), built: Some(tick) }
    }

    /// How many pods it holds.
    pub fn len(&self) -> usize {
        self.at.len()
    }

    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }

    /// The pods within `reach` metres of `(x, z)` on the plane (the wrapped distance),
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

/// Heads and the matter they carry, cumulative: one flow of the rimling's books.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Flow {
    pub heads: f64,
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
}

impl Flow {
    pub fn add(&mut self, heads: f64, t: Taken) {
        self.heads += heads;
        self.organic += t.organic;
        self.mineral += t.mineral;
        self.energy += t.energy;
    }
}

/// The soil eggs' death causes ([`RimlingBooks::eggs_died`]): viability run out on dry or damp
/// ground, viability run out under standing water, the unviable share of a hatch, their soil
/// face gone (dug or eroded away).
pub const EGG_AGED: usize = 0;
pub const EGG_DROWNED: usize = 1;
pub const EGG_UNVIABLE: usize = 2;
pub const EGG_LOST: usize = 3;
/// The adults' death causes ([`RimlingBooks::adults_died`]): the background rate, old age (the
/// lineage's median life), starvation (reserve gone and upkeep off the structure `starve_s`).
pub const ADULT_BACKGROUND: usize = 0;
pub const ADULT_OLD: usize = 1;
pub const ADULT_STARVED: usize = 2;
/// The adults' eaters ([`RimlingBooks::adults_caught`]): a hunter's claim (the skewgaze), a
/// lanternjaw's lure.
pub const CAUGHT_HUNTER: usize = 0;
pub const CAUGHT_LURE: usize = 1;
/// The young's eaters ([`RimlingBooks::young_caught`]).
pub const CAUGHT_SEEDPORTER: usize = 0;
pub const CAUGHT_COLONY: usize = 1;
pub const CAUGHT_BROWSER: usize = 2;
/// The host classes ([`RimlingBooks::young_leaf`], [`RimlingBooks::adult_leaf`]): a stand, a
/// vine, a ground-cover patch ([`crate::larva::host_class`]).
pub const HOST_STAND: usize = 0;
pub const HOST_VINE: usize = 1;
pub const HOST_FIELD: usize = 2;

/// **The rimling's books** (`FaunaLedger::rimling`), cumulative. The young's flows are the larva
/// field's books ([`crate::larva::LarvaLedger`]: hatched in, founded, leaf, emerged out, eaten,
/// dead), the rimling being the larva lineage. Per stage, over any interval, for heads and for
/// each currency:
/// - eggs: change = `eggs_founded + eggs_laid − eggs_hatched − Σ eggs_died`;
/// - adults (pods): change = `adults_founded + adults_emerged + adults_leaf − adults_respired −
///   adults_excreted − adults_laid − Σ adults_died − Σ adults_caught` (heads: founded + emerged
///   − died − caught; the leaf, respiration, excretion and laying carry no heads of adults;
///   `adults_laid.heads` counts the eggs laid).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RimlingBooks {
    /// Heads taken out of pods by hunters' catches, and their organic matter.
    pub caught: u64,
    pub caught_organic: f64,
    /// Leaf eaten (organic) by the young and by the adults, by host class.
    pub young_leaf: [f64; 3],
    pub adult_leaf: [f64; 3],
    pub eggs_founded: Flow,
    pub eggs_laid: Flow,
    pub eggs_hatched: Flow,
    pub eggs_died: [Flow; 4],
    pub adults_founded: Flow,
    pub adults_emerged: Flow,
    pub adults_leaf: Flow,
    /// Respired (organic and its energy; no mineral).
    pub adults_respired: Flow,
    /// To litter alive: the leaf they did not absorb with its mineral and energy, and the
    /// mineral shed with what they respired.
    pub adults_excreted: Flow,
    pub adults_laid: Flow,
    pub adults_died: [Flow; 3],
    pub adults_caught: [Flow; 2],
    pub young_caught: [Flow; 3],
    /// **Work** (diagnostics, counts): host steps of the young, motion steps of flying pods,
    /// host candidates read at lifts, hatches and drifts, lifts, splits and merges.
    pub work_young_hosts: u64,
    pub work_pod_moves: u64,
    pub work_candidates: u64,
    pub lifts: u64,
    pub splits: u64,
    pub merges: u64,
}

/// Book one catch of `parcel` by an eater ([`CAUGHT_HUNTER`], [`CAUGHT_LURE`]).
pub(crate) fn book_catch(b: &mut RimlingBooks, eater: usize, parcel: Parcel) {
    if eater == CAUGHT_HUNTER {
        b.caught += 1;
        b.caught_organic += parcel.organic;
    }
    b.adults_caught[eater.min(1)].add(1.0, Taken { organic: parcel.organic, mineral: parcel.mineral, energy: parcel.energy });
}

// ------------------------------------------------------------------ behaviour (RS-RIMLING)

/// Keyed streams' domains: deaths, drift headings, hatch draws.
const DOMAIN_POD_DEATH: u64 = 0x5EED_0D_0001;
const DOMAIN_POD_DRIFT: u64 = 0x5EED_0D_0002;
pub(crate) const DOMAIN_EGG_HATCH: u64 = 0x5EED_0D_0003;

/// **A binomial draw**, `n` trials at chance `p`, exact, by skipping the failures between
/// successes (geometric gaps), so a pod of hundreds at a small rate costs a draw or two.
pub(crate) fn binomial(rng: &mut KeyedRng, n: u32, p: f64) -> u32 {
    if n == 0 || !(p > 0.0) {
        return 0;
    }
    if p >= 1.0 {
        return n;
    }
    if p > 0.5 {
        return n - binomial(rng, n, 1.0 - p);
    }
    let lq = (1.0 - p).ln();
    let mut k = 0u32;
    let mut at = 0u64;
    loop {
        // A unit in (0, 1]: the failures before the next success.
        let u = 1.0 - rng.unit();
        let gap = (u.ln() / lq).floor();
        if !gap.is_finite() || gap >= f64::from(n) {
            break;
        }
        at += gap as u64 + 1;
        if at > u64::from(n) {
            break;
        }
        k += 1;
    }
    k
}

/// The world's time, seconds.
fn now_s(tick: u64) -> f64 {
    tick as f64 * DT
}

/// The rimling's larva table: its own, or the reference rimling table when a config has none
/// (its hosts are still any leafy plant).
fn table_of(config: &crate::FaunaConfig) -> Larva {
    config.founder(Founder::Rimling).larva.unwrap_or(Larva::RIMLING)
}

/// The column centre of `site`, metres `(x, z)`.
fn centre(site: Site, v: f64) -> (f64, f64) {
    ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v)
}

/// **A host's landing point** (where a pod settles and is seen): a stand's crown middle over its
/// site (within the band), half a voxel out from a vine face, a patch cell's surface plus the
/// band's floor.
pub(crate) fn host_point(view: &VoxelView<'_>, fv: &FloraView<'_>, cfg: &RimlingConfig, key: LarvaHost, site: Site, anchor: Option<VineFace>) -> [f64; 3] {
    let v = view.config.voxel_m;
    let (x, z) = centre(site, v);
    let lo = crate::surface_m(site.y, v) + cfg.band_min_m.max(0.0);
    match key {
        LarvaHost::Stand(id) => stand_point(view, cfg, site, fv.stands_on(site).iter().find(|s| s.id == id).and_then(|s| crate::larva::crown_band(fv, s))),
        LarvaHost::Vine(_) => match anchor {
            Some(f) => {
                let (dx, dy, dz) = f.dir.offset();
                let c = crate::larva::face_centre(f, v);
                [c.0 + 0.5 * v * dx as f64, c.1 + 0.5 * v * dy as f64, c.2 + 0.5 * v * dz as f64]
            }
            None => [x, lo, z],
        },
        LarvaHost::Field { .. } => [x, lo, z],
    }
}

/// One host a pod (or a hatch) can go to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cand {
    pub(crate) host: LarvaHost,
    pub(crate) site: Site,
    pub(crate) anchor: Option<VineFace>,
    /// Its landing point.
    pub(crate) at: [f64; 3],
    /// From the query point to the host, metres (3D, the plane wrapped).
    pub(crate) d: f64,
    /// The edible leaf it offers (a vine's near its face, a patch's over the patch).
    pub(crate) leaf: f64,
}

/// **The leafy hosts of table `t` within `reach` metres of `p`** (RS-RIMLING): every leafy
/// stand ([`crate::larva::hosts_stand`]) whose site is in reach, each vine at its nearest leafy
/// wall face in reach (its leaf near that face), and each ground-cover patch with a cell of a
/// species in reach (its leaf over the patch); in order of distance, then host. Reads the
/// stands of the columns in reach (the stand list is in site order), the vines' wall cells and
/// the field's column windows; `work` counts the candidates read.
pub(crate) fn hosts_near(view: &VoxelView<'_>, fv: &FloraView<'_>, cfg: &RimlingConfig, t: &Larva, p: [f64; 3], reach: f64, work: &mut u64) -> Vec<Cand> {
    let found = Found::search(view, fv, cfg, t, p, reach, None);
    *work += found.work;
    found.into_cands()
}

/// **Every vine's covered faces, every direction** (BIRTH-HITCHES), in shares by `id mod`
/// their count: what a pod step's lift searches read a vine's faces near a face from
/// ([`crate::larva::vine_faces_near_of`]) instead of the voxels round it, and a vine's nearest
/// face from when its leaf changed ([`Found::refresh`]). Built from the cover as it stands; a
/// pod step crops leaf but never adds, removes or re-owns a covered face, so each list holds
/// every face its vine owns for the whole step (each face's leaf is read live).
pub(crate) struct VineFaces {
    shares: Vec<rustc_hash::FxHashMap<cubarium_voxel_flora::VineId, Vec<VineFace>>>,
}

/// Covered faces per pool job of [`VineFaces::of`], at least (a cost shape, not a knob).
const FACES_PER_JOB: usize = 16_384;

impl VineFaces {
    /// The cover's faces by vine, read on `threads` of the pool: runs of the faces in storage
    /// order sorted into one list per share, then each share's map built from its lists.
    pub(crate) fn of(fv: &FloraView<'_>, threads: usize) -> VineFaces {
        type Pair = (cubarium_voxel_flora::VineId, VineFace);
        let cover = fv.cover;
        let runs = crate::par::ranges(cover.face_count(), threads, FACES_PER_JOB);
        let parts = runs.len().max(1);
        let sort: Vec<crate::par::Job<'_, Vec<Vec<Pair>>>> = runs
            .into_iter()
            .map(|run| -> crate::par::Job<'_, Vec<Vec<Pair>>> {
                Box::new(move || {
                    let mut shares: Vec<Vec<Pair>> = vec![Vec::with_capacity(run.len() / parts + 1); parts];
                    for slot in run {
                        if let Some(f) = cover.in_slot(slot) {
                            shares[(f.owner % parts as u64) as usize].push((f.owner, f.face));
                        }
                    }
                    shares
                })
            })
            .collect();
        let mut shares: Vec<Vec<Vec<Pair>>> = (0..parts).map(|_| Vec::new()).collect();
        for run in crate::par::run(threads, sort) {
            for (k, list) in run.into_iter().enumerate() {
                shares[k].push(list);
            }
        }
        type Map = rustc_hash::FxHashMap<cubarium_voxel_flora::VineId, Vec<VineFace>>;
        let build: Vec<crate::par::Job<'_, Map>> = shares
            .into_iter()
            .map(|lists| -> crate::par::Job<'_, Map> {
                Box::new(move || {
                    let mut map = Map::default();
                    for (owner, face) in lists.into_iter().flatten() {
                        map.entry(owner).or_default().push(face);
                    }
                    map
                })
            })
            .collect();
        VineFaces { shares: crate::par::run(threads, build) }
    }

    /// Vine `id`'s covered faces.
    pub(crate) fn of_vine(&self, id: cubarium_voxel_flora::VineId) -> &[VineFace] {
        self.shares.get((id % self.shares.len().max(1) as u64) as usize).and_then(|m| m.get(&id)).map_or(&[], Vec::as_slice)
    }
}

/// Where a candidate stands in the order a search finds it: the stands in run, then stand
/// order, then the vines in id order, then the patches in key order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Stand(usize, usize),
    Vine(cubarium_voxel_flora::VineId),
    Field(usize),
}

/// What a search round `p` reads: the columns and rows in reach and the vines' wall cells over
/// them ([`hosts_near`]'s prologue).
struct Reach {
    p: [f64; 3],
    reach: f64,
    r2: f64,
    v: f64,
    ring: cubarium_voxel::WrapM,
    xs: cubarium_voxel::Span,
    zs: cubarium_voxel::Span,
    /// The wall cells over the columns in reach, sorted, each once.
    cells: Vec<(u32, u32)>,
}

impl Reach {
    /// `None` for a reach that reads nothing (negative or not finite, or an empty world).
    fn of(view: &VoxelView<'_>, p: [f64; 3], reach: f64) -> Option<Reach> {
        let c = view.config;
        let v = c.voxel_m;
        if !(reach >= 0.0) || !reach.is_finite() || !(v > 0.0) || c.width == 0 || c.depth == 0 {
            return None;
        }
        let wrap = c.wrap();
        let r_cols = (reach / v).ceil() as u32 + 1;
        let cx = wrap.x((p[0] / v).floor() as i64);
        let cz = wrap.z(((p[2] / v).floor() as i64).clamp(0, i64::from(c.depth) - 1))?;
        let xs = wrap.x_span(cx, r_cols);
        let zs = wrap.z_span(cz, r_cols);
        let wc = cubarium_voxel_flora::WALL_CELL.max(1);
        let mut cells: Vec<(u32, u32)> = Vec::new();
        for xr in xs.runs() {
            for zr in zs.runs() {
                if xr.is_empty() || zr.is_empty() {
                    continue;
                }
                for gx in xr.start / wc..=(xr.end - 1) / wc {
                    for gz in zr.start / wc..=(zr.end - 1) / wc {
                        cells.push((gx, gz));
                    }
                }
            }
        }
        cells.sort_unstable();
        cells.dedup();
        Some(Reach { p, reach, r2: reach * reach, v, ring: c.wrap_m(), xs, zs, cells })
    }

    /// From the query point to `q`, metres (3D, the plane wrapped).
    fn dist(&self, q: [f64; 3]) -> f64 {
        let p = self.p;
        (self.ring.dist2((p[0], p[2]), (q[0], q[2])) + (q[1] - p[1]) * (q[1] - p[1])).sqrt()
    }

    /// Stand `s`'s candidate, `first` the first stand on its site with its id (whose crown the
    /// landing point reads, [`host_point`]): a leafy host whose site is in reach. Its layers are
    /// read once for its leaf, its hosting and, when it is that first stand, its crown band.
    #[allow(clippy::too_many_arguments)]
    fn stand(&self, view: &VoxelView<'_>, fv: &FloraView<'_>, cfg: &RimlingConfig, t: &Larva, s: &cubarium_voxel_flora::Stand, first: &cubarium_voxel_flora::Stand) -> Option<Cand> {
        if s.place == FaceLayer::Fungus || !self.zs.contains(s.site.z) {
            return None;
        }
        let (sx, sz) = centre(s.site, self.v);
        if self.ring.dist2((self.p[0], self.p[2]), (sx, sz)) > self.r2 || !crate::larva::hosts_stand_kind(t, fv, s) {
            return None;
        }
        let layers: smallvec::SmallVec<[cubarium_voxel_flora::StandLayer; 8]> = fv.layers(s).collect();
        // `FloraView::edible_foliage`, on the layers read.
        let leaf = if !(s.foliage > 0.0) { 0.0 } else { layers.iter().map(|l| l.edible()).sum() };
        if !(leaf > 0.0) {
            return None;
        }
        let band = if std::ptr::eq(first, s) { crate::larva::crown_band_of(layers.iter().copied()) } else { crate::larva::crown_band(fv, first) };
        let key = LarvaHost::Stand(s.id);
        let at = stand_point(view, cfg, s.site, band);
        Some(Cand { host: key, site: s.site, anchor: None, at, d: self.dist(at), leaf })
    }

    /// Vine `id`'s candidate at its nearest leafy face `face`: none for a vine gone or dormant.
    /// Its leaf near the face is read from `faces` when given, else from the voxels round it.
    #[allow(clippy::too_many_arguments)]
    fn vine(&self, view: &VoxelView<'_>, fv: &FloraView<'_>, cfg: &RimlingConfig, t: &Larva, id: cubarium_voxel_flora::VineId, face: VineFace, faces: Option<&VineFaces>) -> Option<Cand> {
        let vine = fv.cover.vine(id)?;
        if vine.dormant {
            return None;
        }
        let near_m = if t.vine_reach_m > 0.0 { t.vine_reach_m } else { self.v };
        let near = match faces {
            Some(f) => crate::larva::vine_faces_near_of(view, fv, id, face, near_m, f.of_vine(id)),
            None => crate::larva::vine_faces_near(view, fv, id, face, near_m),
        };
        let leaf: f64 = near.iter().map(|(_, l)| *l).sum();
        let key = LarvaHost::Vine(id);
        let at = host_point(view, fv, cfg, key, vine.root, Some(face));
        Some(Cand { host: key, site: vine.root, anchor: Some(face), at, d: self.dist(at), leaf })
    }

    /// Vine `id`'s nearest leafy wall face in reach, by distance then face, read from its own
    /// faces: what the search's pass over the wall cells keeps for it.
    fn nearest_face(&self, fv: &FloraView<'_>, id: cubarium_voxel_flora::VineId, faces: &VineFaces) -> Option<VineFace> {
        let wc = cubarium_voxel_flora::WALL_CELL.max(1);
        let mut best: Option<(f64, VineFace)> = None;
        for &face in faces.of_vine(id) {
            if face.dir.is_underside() || self.cells.binary_search(&(face.x / wc, face.z / wc)).is_err() {
                continue;
            }
            let Some(cf) = fv.cover.face(face) else { continue };
            if cf.owner != id || !(cf.leafiness > 0.0) {
                continue;
            }
            let q = crate::larva::face_centre(face, self.v);
            let d = self.dist([q.0, q.1, q.2]);
            if d > self.reach {
                continue;
            }
            if best.is_none_or(|b| (d, face) < b) {
                best = Some((d, face));
            }
        }
        best.map(|b| b.1)
    }
}

/// A stand's landing point: its crown band's middle over `site` (the band's floor without a
/// crown), within the band ([`host_point`]'s stand).
fn stand_point(view: &VoxelView<'_>, cfg: &RimlingConfig, site: Site, band: Option<(f64, f64)>) -> [f64; 3] {
    let v = view.config.voxel_m;
    let (x, z) = centre(site, v);
    let g = crate::surface_m(site.y, v);
    let (lo, hi) = (g + cfg.band_min_m.max(0.0), g + cfg.band_max_m.max(cfg.band_min_m.max(0.0)));
    let y = band.map_or(lo, |(a, b)| 0.5 * (a + b));
    [x, y.clamp(lo, hi), z]
}

/// The order of a search's list: distance, then host, then [`Rank`] (the order found, which
/// the stable sort of the found list keeps among equals).
fn found_order(a: &(Rank, Cand), b: &(Rank, Cand)) -> std::cmp::Ordering {
    a.1.d.total_cmp(&b.1.d).then(a.1.host.cmp(&b.1.host)).then(a.0.cmp(&b.0))
}

/// **One search's candidates, each with its [`Rank`]** (BIRTH-HITCHES), in [`hosts_near`]'s
/// order, with the candidates it read (`work`). A host's candidate depends on that host and
/// the query alone, so one can be read again as the plants stand now and put back in its place
/// ([`Found::refresh`]): what lets a pod step read its lifts ahead on the pool.
#[derive(Clone)]
pub(crate) struct Found {
    p: [f64; 3],
    reach: f64,
    list: Vec<(Rank, Cand)>,
    work: u64,
}

/// **The hosts a pod step's feeding has eaten from so far** (BIRTH-HITCHES): the sites of the
/// stands, the vines, and whether any patch. A take only lowers leaf; it never adds, removes or
/// moves a stand, a covered face or a field cell.
#[derive(Default)]
pub(crate) struct Written {
    sites: Vec<Site>,
    vines: Vec<cubarium_voxel_flora::VineId>,
    fields: bool,
}

impl Written {
    /// `offer` is about to be eaten from.
    pub(crate) fn note(&mut self, fv: &FloraView<'_>, offer: &crate::larva::Offer) {
        match offer {
            crate::larva::Offer::Stand(site, _) => self.sites.push(*site),
            crate::larva::Offer::Vine(faces) => {
                for (face, _) in faces {
                    if let Some(cf) = fv.cover.face(*face) {
                        self.vines.push(cf.owner);
                    }
                }
            }
            crate::larva::Offer::Field(..) => self.fields = true,
        }
    }
}

impl Found {
    /// [`hosts_near`]'s search, before the sort is let go of; a vine's leaf read from `faces`
    /// when given.
    pub(crate) fn search(view: &VoxelView<'_>, fv: &FloraView<'_>, cfg: &RimlingConfig, t: &Larva, p: [f64; 3], reach: f64, faces: Option<&VineFaces>) -> Found {
        let mut found = Found { p, reach, list: Vec::new(), work: 0 };
        let Some(r) = Reach::of(view, p, reach) else { return found };
        let v = r.v;
        let out = &mut found.list;
        let work = &mut found.work;
        // Stands: the stand list is in site order, so the columns in reach are runs of it.
        for (k_run, run) in r.xs.runs().into_iter().enumerate() {
            if run.is_empty() {
                continue;
            }
            let lo = fv.stands.partition_point(|s| s.site.x < run.start);
            let hi = fv.stands.partition_point(|s| s.site.x < run.end);
            // The stands so far on the current site: `FloraView::stands_on` is that run.
            let mut on: smallvec::SmallVec<[&cubarium_voxel_flora::Stand; 4]> = smallvec::SmallVec::new();
            for (k, s) in (lo..hi).zip(fv.stands.range(lo..hi)) {
                *work += 1;
                if on.first().is_some_and(|o| o.site != s.site) {
                    on.clear();
                }
                on.push(s);
                // The first stand on its site with its id.
                let first = on.iter().copied().find(|o| o.id == s.id).unwrap_or(s);
                if let Some(c) = r.stand(view, fv, cfg, t, s, first) {
                    out.push((Rank::Stand(k_run, k), c));
                }
            }
        }
        // Vines: each vine's nearest leafy wall face in reach.
        if fv.cover.face_count() > 0 {
            let mut best: std::collections::BTreeMap<cubarium_voxel_flora::VineId, (f64, VineFace)> = std::collections::BTreeMap::new();
            for &(gx, gz) in &r.cells {
                for cf in fv.cover.wall_covered_in_cell(gx, gz) {
                    *work += 1;
                    if !(cf.leafiness > 0.0) {
                        continue;
                    }
                    let q = crate::larva::face_centre(cf.face, v);
                    let d = r.dist([q.0, q.1, q.2]);
                    if d > reach {
                        continue;
                    }
                    let e = best.entry(cf.owner).or_insert((d, cf.face));
                    if (d, cf.face) < (e.0, e.1) {
                        *e = (d, cf.face);
                    }
                }
            }
            for (id, (_, face)) in best {
                if let Some(c) = r.vine(view, fv, cfg, t, id, face, faces) {
                    out.push((Rank::Vine(id), c));
                }
            }
        }
        // Ground-cover patches: each (patch, species) with a cell in reach.
        let n = crate::larva::patch_cells(t, v);
        if n > 0 && !fv.field.is_empty() {
            let mut keys: std::collections::BTreeMap<(Site, cubarium_voxel_flora::Species), f64> = std::collections::BTreeMap::new();
            for xr in r.xs.runs() {
                for x in xr {
                    for zr in r.zs.runs() {
                        if zr.is_empty() {
                            continue;
                        }
                        for cell in fv.field.column_window(x, zr.start, zr.end - 1) {
                            *work += 1;
                            let (sx, sz) = centre(cell.site, v);
                            let q = [sx, crate::surface_m(cell.site.y, v), sz];
                            let d = r.dist(q);
                            if d > reach {
                                continue;
                            }
                            for st in &cell.stocks {
                                if st.cover > 0.0 && st.foliage > 0.0 {
                                    let e = keys.entry((crate::larva::patch_anchor(cell.site, n), st.species)).or_insert(d);
                                    *e = e.min(d);
                                }
                            }
                        }
                    }
                }
            }
            for (k, ((anchor, species), d)) in keys.into_iter().enumerate() {
                let cells = crate::larva::patch_cells_of(fv, anchor, species, n);
                *work += cells.len() as u64;
                let leaf: f64 = cells.iter().map(|c| c.edible).sum();
                let Some(top) = cells.iter().max_by(|a, b| a.edible.total_cmp(&b.edible).then(b.site.cmp(&a.site))) else { continue };
                let key = LarvaHost::Field { anchor, species };
                let at = host_point(view, fv, cfg, key, top.site, None);
                out.push((Rank::Field(k), Cand { host: key, site: top.site, anchor: None, at, d, leaf }));
            }
        }
        out.sort_by(found_order);
        found
    }

    /// Whether it was searched round `p` within `reach`.
    /// Whether `other` is this search to the bit: the same hosts in the same order, each with
    /// the same landing point, distance and leaf, and the same work counted.
    fn is(&self, other: &Found) -> bool {
        let bits = |c: &Cand| (c.host, c.site, c.anchor, c.at.map(f64::to_bits), c.d.to_bits(), c.leaf.to_bits());
        self.work == other.work && self.list.len() == other.list.len() && self.list.iter().zip(&other.list).all(|(a, b)| bits(&a.1) == bits(&b.1))
    }

    pub(crate) fn is_at(&self, p: [f64; 3], reach: f64) -> bool {
        self.p == p && self.reach == reach
    }

    /// The candidates it read.
    pub(crate) fn work(&self) -> u64 {
        self.work
    }

    /// **Read again the candidates of the hosts `written` names, as the plants stand now**
    /// (BIRTH-HITCHES): each stand on a written site and each written vine dropped and read
    /// again ([`Reach::stand`], [`Reach::nearest_face`], [`Reach::vine`]), and put in its place.
    /// Every other candidate depends on its own host and the query alone, which no take
    /// changed, so the list is then the one a search now would find, with the same `work` (a
    /// take moves nothing the search counts). `false` when a patch was eaten: a patch's
    /// candidate reads its cells whole, and the caller searches afresh.
    pub(crate) fn refresh(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, cfg: &RimlingConfig, t: &Larva, faces: &VineFaces, written: &Written) -> bool {
        if written.fields {
            return false;
        }
        let Some(r) = Reach::of(view, self.p, self.reach) else { return true };
        let mut sites = written.sites.clone();
        sites.sort_unstable();
        sites.dedup();
        let mut vines = written.vines.clone();
        vines.sort_unstable();
        vines.dedup();
        // Each written host's candidate read again ...
        let mut fresh: Vec<(Rank, Cand)> = Vec::new();
        for &site in &sites {
            let Some(k_run) = r.xs.runs().iter().position(|run| run.contains(&site.x)) else { continue };
            let on = fv.stands_on(site);
            let base = fv.stands.partition_point(|s| s.site < site);
            for (j, s) in on.iter().enumerate() {
                let first = on[..=j].iter().find(|o| o.id == s.id).unwrap_or(s);
                if let Some(c) = r.stand(view, fv, cfg, t, s, first) {
                    fresh.push((Rank::Stand(k_run, base + j), c));
                }
            }
        }
        if fv.cover.face_count() > 0 {
            for &id in &vines {
                if let Some(face) = r.nearest_face(fv, id, faces)
                    && let Some(c) = r.vine(view, fv, cfg, t, id, face, Some(faces))
                {
                    fresh.push((Rank::Vine(id), c));
                }
            }
        }
        // ... in place of the one read ahead: the old dropped, the new merged in in order.
        self.list.retain(|(rank, c)| match rank {
            Rank::Stand(..) => sites.binary_search(&c.site).is_err(),
            Rank::Vine(id) => vines.binary_search(id).is_err(),
            Rank::Field(_) => true,
        });
        if !fresh.is_empty() {
            fresh.sort_by(found_order);
            let old = std::mem::take(&mut self.list);
            self.list.reserve(old.len() + fresh.len());
            let (mut a, mut b) = (old.into_iter().peekable(), fresh.into_iter().peekable());
            loop {
                let take_a = match (a.peek(), b.peek()) {
                    (Some(x), Some(y)) => found_order(x, y) != std::cmp::Ordering::Greater,
                    (Some(_), None) => true,
                    (None, Some(_)) => false,
                    (None, None) => break,
                };
                let e = if take_a { a.next() } else { b.next() };
                self.list.extend(e);
            }
        }
        true
    }

    /// Its candidates in order.
    pub(crate) fn into_cands(self) -> Vec<Cand> {
        self.list.into_iter().map(|(_, c)| c).collect()
    }
}

/// The heads a host's leaf holds for a pod's stay: its leaf over `lift_leaf_s` of one head's
/// eating, less the heads already settled there.
fn spare(cfg: &RimlingConfig, leaf: f64, settled: u32) -> u32 {
    let per = cfg.eat_per_head_s.max(0.0) * cfg.lift_leaf_s.max(0.0);
    let holds = if per > 0.0 { (leaf.max(0.0) / per).floor().min(f64::from(u32::MAX)) as u32 } else if leaf > 0.0 { u32::MAX } else { 0 };
    holds.saturating_sub(settled)
}

/// **Where a lifting pod of `count` heads goes** (plan §2 "Split/land"): `(candidate, heads)`
/// allocations; heads left out of them drift. The nearest host within `row_hop_m` that can hold
/// the whole pod takes it whole (a dense bed: the group lands together on the next row);
/// otherwise up to `split_ways` hosts with the most spare leaf share it in proportion to their
/// spare heads, each child at least `split_min_heads` (a pod too small for that goes whole to
/// the nearest host that can hold it, if any). One rule for wild growth and crops.
fn choose(cfg: &RimlingConfig, count: u32, cands: &[Cand], spare_of: &dyn Fn(&Cand) -> u32) -> Vec<(usize, u32)> {
    let viable: Vec<(usize, u32)> = cands.iter().enumerate().map(|(k, c)| (k, spare_of(c))).filter(|(_, s)| *s >= 1).collect();
    if let Some(&(k, _)) = viable.iter().find(|&&(k, s)| cands[k].d <= cfg.row_hop_m && s >= count) {
        return vec![(k, count)];
    }
    let mut by_spare = viable.clone();
    by_spare.sort_by(|a, b| b.1.cmp(&a.1).then(cands[a.0].d.total_cmp(&cands[b.0].d)).then(cands[a.0].host.cmp(&cands[b.0].host)));
    by_spare.truncate(cfg.split_ways.max(1) as usize);
    let total: u64 = by_spare.iter().map(|(_, s)| u64::from(*s)).sum();
    let place = u64::from(count).min(total);
    let mut alloc: Vec<(usize, u32, u32)> = by_spare
        .iter()
        .map(|&(k, s)| (k, if total > 0 { (place * u64::from(s) / total) as u32 } else { 0 }, s))
        .collect();
    let mut left = place - alloc.iter().map(|a| u64::from(a.1)).sum::<u64>();
    for a in alloc.iter_mut() {
        if left == 0 {
            break;
        }
        if a.1 < a.2 {
            a.1 += 1;
            left -= 1;
        }
    }
    let kept: Vec<(usize, u32)> = alloc.into_iter().filter(|a| a.1 >= cfg.split_min_heads.max(1)).map(|a| (a.0, a.1)).collect();
    if !kept.is_empty() {
        return kept;
    }
    viable.iter().find(|&&(_, s)| s >= count).map(|&(k, _)| vec![(k, count)]).unwrap_or_default()
}

/// Send pod `p` flying to candidate `c`.
fn set_off(p: &mut RimlingPod, c: &Cand) {
    p.state = PodState::Flying { goal: Some(c.host) };
    p.prev_pos = p.pos;
    p.trip = Trip { to: c.at, stay_s: 0.0, site: Some(c.site), anchor: c.anchor };
}

/// Send pod `p` drifting: `drift_s` of flight in a keyed direction, no goal.
fn set_drift(view: &VoxelView<'_>, cfg: &RimlingConfig, p: &mut RimlingPod, tick: u64) {
    let mut rng = KeyedRng::keyed(DOMAIN_POD_DRIFT, p.id, tick, u64::from(p.count));
    let a = rng.unit() * std::f64::consts::TAU;
    let d = cfg.cruise_m_s.max(0.0) * cfg.drift_s.max(0.0);
    let to = canon(view, [p.pos[0] + d * a.sin(), p.pos[1], p.pos[2] + d * a.cos()]);
    p.state = PodState::Flying { goal: None };
    p.prev_pos = p.pos;
    p.trip = Trip { to, stay_s: 0.0, site: None, anchor: None };
}

/// A point put on the world: `x` (and `z` on a torus) wrapped, `z` held inside a ring's walls.
fn canon(view: &VoxelView<'_>, q: [f64; 3]) -> [f64; 3] {
    let c = view.config;
    let v = c.voxel_m;
    let (w, d) = (f64::from(c.width) * v, f64::from(c.depth) * v);
    let x = if w > 0.0 { q[0].rem_euclid(w) } else { q[0] };
    let z = if c.topology.wraps_z() && d > 0.0 { q[2].rem_euclid(d) } else { q[2].clamp(0.0, (d - 1e-6).max(0.0)) };
    [x, q[1], z]
}

/// Whether the point `q` is in the air (not inside a solid voxel; under the world's floor is
/// solid, above its top is air).
fn in_air(view: &VoxelView<'_>, q: [f64; 3]) -> bool {
    let c = view.config;
    let v = c.voxel_m;
    let y = (q[1] / v).floor();
    if !(y >= 0.0) {
        return false;
    }
    if y >= f64::from(c.height) {
        return true;
    }
    let x = c.wrap().x((q[0] / v).floor() as i64);
    let Some(z) = c.wrap().z((q[2] / v).floor() as i64) else { return false };
    !view.is_solid(i64::from(x), y as u32, z)
}

/// The top of the ground under the point `q`, metres (0 with none).
fn ground_under(view: &VoxelView<'_>, q: [f64; 3]) -> f64 {
    crate::flight::support_below(view, q[0], q[2], q[1]).map_or(0.0, |s| crate::surface_m(s.y, view.config.voxel_m))
}

/// The local support under a pod: its host's site settled, the face under it flying.
fn local_site(view: &VoxelView<'_>, p: &RimlingPod) -> Option<Site> {
    if !p.flying()
        && let Some(s) = p.trip.site
    {
        return Some(s);
    }
    let top = f64::from(view.config.height) * view.config.voxel_m;
    crate::flight::support_below(view, p.pos[0], p.pos[2], p.pos[1]).or_else(|| crate::flight::support_below(view, p.pos[0], p.pos[2], top))
}

/// **One flight segment** of pod `p` toward `aim`, `step` metres at most: across the plane (the
/// seams wrapped) and toward its cruise height (the aim's own height once within two steps);
/// a segment that would cross a solid voxel is not flown and the pod climbs instead (or holds,
/// with rock above too); then held inside the band over the ground under it.
fn fly(view: &VoxelView<'_>, cfg: &RimlingConfig, p: &mut RimlingPod, aim: [f64; 3], step: f64) {
    let c = view.config;
    let v = c.voxel_m;
    let ring = c.wrap_m();
    let (dx, dz) = ring.delta((p.pos[0], p.pos[2]), (aim[0], aim[2]));
    let dh = dx.hypot(dz);
    let ground = ground_under(view, p.pos);
    let ty = if dh <= 2.0 * step.max(v) { aim[1] } else { ground + cfg.cruise_height_m };
    let k = if dh > 0.0 { step.min(dh) / dh } else { 0.0 };
    let dy = (ty - p.pos[1]).clamp(-step, step);
    let to = [p.pos[0] + dx * k, p.pos[1] + dy, p.pos[2] + dz * k];
    // The segment in the air: sampled at half a voxel.
    let len = (dx * k).hypot(dz * k).hypot(dy);
    let n = ((len / (0.5 * v)).ceil() as usize).max(1);
    let clear = (1..=n).all(|i| {
        let f = i as f64 / n as f64;
        in_air(view, [p.pos[0] + dx * k * f, p.pos[1] + dy * f, p.pos[2] + dz * k * f])
    });
    if clear {
        p.pos = canon(view, to);
    } else {
        let up = [p.pos[0], p.pos[1] + step, p.pos[2]];
        if in_air(view, up) {
            p.pos = up;
        }
    }
    let g = ground_under(view, p.pos);
    let (lo, hi) = (g + cfg.band_min_m.max(0.0), g + cfg.band_max_m.max(cfg.band_min_m.max(0.0)));
    if p.pos[1] > hi {
        p.pos[1] = hi;
    } else if p.pos[1] < lo && in_air(view, [p.pos[0], lo, p.pos[2]]) {
        p.pos[1] = lo;
    }
}

/// Matter to litter at `site` (booked a deposit), or out of the world with no site (booked
/// removed, as a refused deposit is): the books stay closed.
fn to_litter(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, site: Option<Site>, t: Taken) {
    if !(t.organic > 0.0 || t.mineral > 0.0 || t.energy > 0.0) {
        return;
    }
    match site {
        Some(s) => {
            fauna.ledger_mut().book_deposit(flora, s, DepositKind::Litter, t);
        }
        None => {
            let l = fauna.ledger_mut();
            l.removed_organic_out += t.organic.max(0.0);
            l.removed_mineral_out += t.mineral.max(0.0);
            l.removed_energy_out += t.energy.max(0.0);
        }
    }
}

/// Organic `o` and its energy `e` respired by adults, booked as upkeep or digestion.
fn respire(fauna: &mut crate::live::Cx<'_>, o: f64, e: f64, maintenance: bool) {
    if !(o > 0.0) && !(e > 0.0) {
        return;
    }
    let (o, e) = (o.max(0.0), e.max(0.0));
    let l = fauna.ledger_mut();
    l.respired_out += o;
    if maintenance {
        l.respired_maintenance_out += o;
    } else {
        l.respired_digestion_out += o;
    }
    l.heat_out += e;
    l.rimling.adults_respired.add(0.0, Taken { organic: o, mineral: 0.0, energy: e });
}

/// `o` of pod `p`'s organic matter burned for upkeep: off its reserve first, then its structure;
/// the mineral it held excreted to litter (`litter`), the organic and energy respired. What it
/// could not pay (all its matter gone).
fn burn(fauna: &mut crate::live::Cx<'_>, p: &mut RimlingPod, o: f64, litter: &mut Taken) -> (f64, f64) {
    let total = p.body + p.reserve;
    if !(o > 0.0) || !(total > 0.0) {
        return (0.0, o.max(0.0));
    }
    let from_reserve = o.min(p.reserve);
    let from_body = (o - from_reserve).min(p.body);
    let paid = from_reserve + from_body;
    let f = (paid / total).min(1.0);
    let (e, m) = (p.energy * f, p.mineral * f);
    p.reserve -= from_reserve;
    p.body -= from_body;
    p.energy -= e;
    p.mineral -= m;
    respire(fauna, paid, e, true);
    litter.mineral += m;
    fauna.ledger_mut().rimling.adults_excreted.add(0.0, Taken { organic: 0.0, mineral: m, energy: 0.0 });
    (from_body, (o - paid).max(0.0))
}

/// Whether pod `p` lifts at a step of `dt` whatever its feeding: its stay runs out (settled,
/// `hop_s`; flying, `drift_s`), as [`step_ecology`] tests it.
fn sure_to_lift(cfg: &RimlingConfig, p: &RimlingPod, dt: f64) -> bool {
    let stay = p.trip.stay_s + dt;
    match p.state {
        PodState::Settled { .. } => stay >= cfg.hop_s.max(0.0),
        PodState::Flying { .. } => stay >= cfg.drift_s.max(0.0),
    }
}

/// Heads out of `p` by bin (`per_bin`), dead of `cause`, to `litter`.
fn deaths(fauna: &mut crate::live::Cx<'_>, p: &mut RimlingPod, per_bin: &[u32], cause: usize, litter: &mut Taken) {
    let (n, share) = take_heads(p, per_bin);
    if n == 0 {
        return;
    }
    let t = share.taken();
    litter.organic += t.organic;
    litter.mineral += t.mineral;
    litter.energy += t.energy;
    fauna.ledger_mut().rimling.adults_died[cause.min(2)].add(f64::from(n), t);
}

/// **The pods' ecology** (RS-RIMLING; module note): run every [`RimlingConfig::pod_step_s`] on
/// its phase ([`cubarium_voxel::cadence::RIMLING`]) from the births' serial lane. Each pod in id
/// order: ageing and deaths, feeding or flight upkeep, starvation, laying, lift (and split);
/// then the flying pods that meet merge.
pub(crate) fn step_ecology(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora) {
    if fauna.pods.pods.is_empty() {
        return;
    }
    let cfg = fauna.config.rimling;
    let t = table_of(&fauna.config);
    let phys = *fauna.config.founder(Founder::Rimling);
    let sc = phys.core;
    let dt = cubarium_voxel::ticks_at_least_one(cfg.pod_step_s.max(DT)) as f64 * DT;
    let tick = fauna.tick;
    let now = now_s(tick);
    let life = sc.lifespan_median_s;
    let y = t.foliage_yield.clamp(0.0, 1.0);
    let n_t = sc.n_tissue;
    let mut pods = std::mem::take(&mut fauna.pods.pods);
    // The heads settled on each host as the step began, less those that leave, plus those sent.
    let mut on_host: rustc_hash::FxHashMap<LarvaHost, u32> = rustc_hash::FxHashMap::default();
    for p in &pods {
        if let PodState::Settled { host } = p.state {
            *on_host.entry(host).or_default() += p.count;
        }
    }
    // BIRTH-HITCHES: the lifts this step is sure of (a stay run out) searched ahead on the pool,
    // on the plants as the step begins; each is brought up to date at its turn with the hosts
    // the feeding before it ate from ([`Found::refresh`]), so it is the search it would make then.
    let threads = fauna.pool_threads.max(1);
    let mut faces: Option<VineFaces> = None;
    let mut ahead: rustc_hash::FxHashMap<u64, Found> = rustc_hash::FxHashMap::default();
    if threads > 1 {
        let sure: Vec<(u64, [f64; 3])> = pods
            .iter()
            .filter(|p| p.count > 0 && sure_to_lift(&cfg, p, dt))
            .map(|p| (p.id, p.pos))
            .collect();
        if sure.len() > 1 {
            cubarium_voxel::voxel_spot!("rimling.lifts_ahead", {
                let fv = flora.view();
                let vf = cubarium_voxel::voxel_spot!("rimling.lifts_ahead.faces", { VineFaces::of(&fv, threads) });
                #[cfg(feature = "profile")]
                cubarium_voxel::profile::spot::count("rimling.lifts_ahead.pods", sure.len() as u64);
                // Pods on one host stand at one point: one search for each point.
                let bits = |p: [f64; 3]| p.map(f64::to_bits);
                let mut points: Vec<[u64; 3]> = sure.iter().map(|&(_, at)| bits(at)).collect();
                points.sort_unstable();
                points.dedup();
                #[cfg(feature = "profile")]
                cubarium_voxel::profile::spot::count("rimling.lifts_ahead.points", points.len() as u64);
                let found = {
                    let (fv, vf, cfg, t) = (&fv, &vf, &cfg, &t);
                    let jobs: Vec<crate::par::Job<'_, Found>> = points
                        .iter()
                        .map(|&at| -> crate::par::Job<'_, Found> { Box::new(move || Found::search(view, fv, cfg, t, at.map(f64::from_bits), cfg.sense_m, Some(vf))) })
                        .collect();
                    crate::par::run(threads, jobs)
                };
                for &(id, at) in &sure {
                    if let Ok(k) = points.binary_search(&bits(at)) {
                        ahead.insert(id, found[k].clone());
                    }
                }
                faces = Some(vf);
            });
        }
    }
    let mut written = Written::default();
    let mut born: Vec<RimlingPod> = Vec::new();
    for p in pods.iter_mut() {
        let mut litter = Taken::default();
        let site = local_site(view, p);
        let was = p.count;
        p.trip.stay_s += dt;
        p.lay_s += dt;
        // 1. Deaths: old age (a bin past the lineage's median life dies whole), then the
        //    background rate, whole heads by keyed draws per bin.
        let old: Vec<u32> = p.ages.iter().map(|b| if life > 0.0 && now - b.born_s >= life { b.count } else { 0 }).collect();
        deaths(fauna, p, &old, ADULT_OLD, &mut litter);
        let q = 1.0 - (-cfg.death_per_s.max(0.0) * dt).exp();
        if q > 0.0 && p.count > 0 {
            let draws: Vec<u32> = p
                .ages
                .iter()
                .enumerate()
                .map(|(k, b)| binomial(&mut KeyedRng::keyed(DOMAIN_POD_DEATH, p.id, tick, k as u64), b.count, q))
                .collect();
            deaths(fauna, p, &draws, ADULT_BACKGROUND, &mut litter);
        }
        // 2. Feeding (settled) and upkeep.
        let mut host_gone = false;
        let mut leaf_left = f64::INFINITY;
        let upkeep_rate = sc.maintenance_per_s.max(0.0) + if p.flying() { phys.motor_respiration_per_s.max(0.0) } else { 0.0 };
        let mut short = 0.0;
        if p.count > 0 {
            let u = upkeep_rate * p.body * dt;
            let mut paid = 0.0;
            if let PodState::Settled { host } = p.state {
                let (now_host, leaf_before) = {
                    let fv = flora.view();
                    let whole: Option<Vec<(VineFace, f64)>> = match host {
                        LarvaHost::Vine(id) if !(t.vine_reach_m > 0.0) => Some(
                            fv.cover.faces_of(id).iter().filter(|f| f.leafiness > 0.0).map(|f| (f.face, f.leafiness * fv.config.latticevine.leaf_mass)).collect(),
                        ),
                        _ => None,
                    };
                    let hn = crate::larva::host_now(&t, view, &fv, host, p.trip.site.unwrap_or(Site { x: 0, y: 0, z: 0 }), p.trip.anchor, whole.as_deref());
                    let leaf = hn.leaf(&fv);
                    (hn, leaf)
                };
                if !now_host.exists {
                    host_gone = true;
                } else {
                    p.trip.site = Some(now_host.site);
                    p.trip.anchor = now_host.anchor;
                    let room = (cfg.reserve_max.max(0.0) * p.body - p.reserve).max(0.0);
                    let want = (cfg.eat_per_head_s.max(0.0) * f64::from(p.count) * dt).min(if y > 0.0 { (u + room) / y } else { 0.0 });
                    let leaf = match &now_host.offer {
                        Some(o) if want > 0.0 => {
                            written.note(&flora.view(), o);
                            crate::larva::take_leaf(flora, o, want)
                        }
                        _ => Taken::default(),
                    };
                    leaf_left = (leaf_before - leaf.organic).max(0.0);
                    if leaf.organic > 0.0 || leaf.mineral > 0.0 {
                        let l = fauna.ledger_mut();
                        l.eaten_organic_in += leaf.organic;
                        l.eaten_mineral_in += leaf.mineral;
                        l.eaten_energy_in += leaf.energy;
                        l.eaten_by_food[crate::Food::Foliage.index()] += leaf.organic;
                        l.rimling.adult_leaf[crate::larva::host_class(host)] += leaf.organic;
                        l.rimling.adults_leaf.add(0.0, leaf);
                    }
                    let absorbed = y * leaf.organic;
                    paid = u.min(absorbed);
                    let gain = (absorbed - paid).min(room).min(if n_t > 0.0 { leaf.mineral / n_t } else { f64::INFINITY }).max(0.0);
                    let digest = (absorbed - paid - gain).max(0.0);
                    let per = |x: f64| if leaf.organic > 0.0 { leaf.energy * x / leaf.organic } else { 0.0 };
                    p.reserve += gain;
                    p.mineral += n_t * gain;
                    p.energy += per(gain);
                    respire(fauna, paid, per(paid), true);
                    respire(fauna, digest, per(digest), false);
                    let frass = Taken {
                        organic: (leaf.organic - absorbed).max(0.0),
                        mineral: (leaf.mineral - n_t * gain).max(0.0),
                        energy: (leaf.energy - per(gain) - per(paid) - per(digest)).max(0.0),
                    };
                    litter.organic += frass.organic;
                    litter.mineral += frass.mineral;
                    litter.energy += frass.energy;
                    fauna.ledger_mut().rimling.adults_excreted.add(0.0, frass);
                }
            }
            // The rest of the upkeep off the reserve, then the structure.
            let (off_body, unpaid) = burn(fauna, p, (u - paid).max(0.0), &mut litter);
            short = off_body + unpaid;
            if u > 0.0 {
                if short > 0.0 {
                    p.unfed_s += dt * (short / u).min(1.0);
                } else {
                    p.unfed_s = 0.0;
                }
            }
        }
        // 3. Starvation: its reserve long gone, the whole pod dies.
        if p.count > 0 && ((short > 0.0 && p.unfed_s >= cfg.starve_s.max(0.0)) || !(p.body > 0.0)) {
            let all: Vec<u32> = p.ages.iter().map(|b| b.count).collect();
            deaths(fauna, p, &all, ADULT_STARVED, &mut litter);
        }
        // 4. Laying, settled on a live host, into damp topsoil under it.
        if p.count > 0 && !p.flying() && !host_gone && p.lay_s >= cfg.lay_every_s.max(0.0) {
            lay(fauna, view, &cfg, &sc, p);
        }
        to_litter(fauna, flora, site, litter);
        // The dead leave their host's count.
        if let PodState::Settled { host } = p.state
            && let Some(h) = on_host.get_mut(&host)
        {
            *h = h.saturating_sub(was - p.count);
        }
        if p.count == 0 {
            continue;
        }
        // 5. Lift and choose, or look again.
        let lift = match p.state {
            PodState::Settled { host } => {
                let need = cfg.eat_per_head_s.max(0.0) * f64::from(p.count) * cfg.lift_leaf_s.max(0.0);
                let go = host_gone || leaf_left < need || p.trip.stay_s >= cfg.hop_s.max(0.0);
                if go && let Some(h) = on_host.get_mut(&host) {
                    *h = h.saturating_sub(p.count);
                }
                go.then_some(Some(host))
            }
            PodState::Flying { goal } => {
                let stale = goal.is_some_and(|g| {
                    let fv = flora.view();
                    let hn = crate::larva::host_now(&t, view, &fv, g, p.trip.site.unwrap_or(Site { x: 0, y: 0, z: 0 }), p.trip.anchor, None);
                    !hn.exists || (hn.offer.is_none() && !matches!(g, LarvaHost::Vine(_) if !(t.vine_reach_m > 0.0)))
                });
                (stale || p.trip.stay_s >= cfg.drift_s.max(0.0)).then_some(None)
            }
        };
        if let Some(from) = lift {
            let cands = cubarium_voxel::voxel_spot!("rimling.lift_search", {
                let fv = flora.view();
                let mut ready = ahead.remove(&p.id).filter(|f| f.is_at(p.pos, cfg.sense_m));
                let current = match (ready.as_mut(), faces.as_ref()) {
                    (Some(f), Some(vf)) => f.refresh(view, &fv, &cfg, &t, vf, &written),
                    _ => false,
                };
                let found = match ready {
                    Some(f) if current => {
                        if cfg!(debug_assertions) {
                            let now = Found::search(view, &fv, &cfg, &t, p.pos, cfg.sense_m, None);
                            assert!(f.is(&now), "BIRTH-HITCHES: pod {}'s search read ahead and brought up to date is the search made now", p.id);
                        }
                        f
                    }
                    _ => {
                        #[cfg(feature = "profile")]
                        cubarium_voxel::profile::spot::count("rimling.lift_search.fresh", 1);
                        // On the pool, a vine's faces read once for the step's searches.
                        let vf = (threads > 1).then(|| &*faces.get_or_insert_with(|| VineFaces::of(&fv, threads)));
                        Found::search(view, &fv, &cfg, &t, p.pos, cfg.sense_m, vf)
                    }
                };
                fauna.ledger_mut().rimling.work_candidates += found.work();
                let mut c = found.into_cands();
                c.retain(|c| Some(c.host) != from);
                c
            });
            if from.is_some() {
                fauna.ledger_mut().rimling.lifts += 1;
            }
            let spare_of = |c: &Cand| spare(&cfg, c.leaf, on_host.get(&c.host).copied().unwrap_or(0));
            let alloc = choose(&cfg, p.count, &cands, &spare_of);
            let placed: u32 = alloc.iter().map(|a| a.1).sum();
            let mut parts: Vec<(Option<usize>, RimlingPod)> = Vec::new();
            if placed >= p.count && !alloc.is_empty() {
                // Every head placed: the pod itself takes the first allocation.
                for &(k, heads) in &alloc[1..] {
                    if let Some(child) = split_off(p, heads) {
                        parts.push((Some(k), child));
                    }
                }
                set_off(p, &cands[alloc[0].0]);
                *on_host.entry(cands[alloc[0].0].host).or_default() += p.count;
            } else {
                for &(k, heads) in &alloc {
                    if let Some(child) = split_off(p, heads) {
                        parts.push((Some(k), child));
                    }
                }
                set_drift(view, &cfg, p, tick);
            }
            fauna.ledger_mut().rimling.splits += parts.len() as u64;
            for (k, mut child) in parts {
                if let Some(k) = k {
                    set_off(&mut child, &cands[k]);
                    *on_host.entry(cands[k].host).or_default() += child.count;
                }
                born.push(child);
            }
        }
    }
    pods.retain(|p| p.count > 0);
    for mut b in born {
        b.id = fauna.pods.next_id;
        fauna.pods.next_id += 1;
        pods.push(b);
    }
    merge_flying(&mut pods, view, &cfg, &mut fauna.ledger_mut().rimling);
    pods.retain(|p| p.count > 0);
    fauna.pods.pods = pods;
}

/// **Laying** (plan §2 "Soil eggs"): a settled pod past its laying clock lays into the topsoil
/// under its host when that face is soil, damp (its moisture at least `lay_moisture_min`) and
/// under no standing water: `eggs_per_head` an adult, as many as its reserve above the floor
/// pays at the lineage's egg (`egg_organic`), each egg its share of the pod's mineral, energy and
/// dose. Its clock restarts at a laying.
fn lay(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, cfg: &RimlingConfig, sc: &crate::SpeciesConfig, p: &mut RimlingPod) {
    let Some(site) = p.trip.site else { return };
    let c = view.config;
    if site.y >= c.height || site.z >= c.depth {
        return;
    }
    let x = i64::from(site.x);
    if view.material_at(x, site.y, site.z) != cubarium_voxel::Material::Soil
        || crate::body::ground_moisture(view, x, site.y, site.z) < cfg.lay_moisture_min
        || view.standing_depth_m(x, site.y, site.z) > 0.0
    {
        return;
    }
    let egg = sc.reproduction.egg_organic;
    let total = p.body + p.reserve;
    if !(egg > 0.0) || !(total > 0.0) {
        return;
    }
    let spend = (p.reserve - cfg.lay_reserve_floor.max(0.0) * p.body).max(0.0);
    let by_reserve = (spend / egg).floor();
    let eggs = (f64::from(p.count) * cfg.eggs_per_head.max(0.0)).floor().min(by_reserve).min(f64::from(u32::MAX));
    if !(eggs >= 1.0) {
        return;
    }
    let o = eggs * egg;
    let f = o / total;
    let cohort = crate::rimling_eggs::EggCohort {
        count: eggs as u32,
        organic: o,
        mineral: p.mineral * f,
        energy: p.energy * f,
        age_s: 0.0,
        viability: 1.0,
        rain_mark: fauna.eggs.rain_episodes,
        dose: p.dose * f,
    };
    p.reserve -= o;
    p.mineral -= cohort.mineral;
    p.energy -= cohort.energy;
    p.dose -= cohort.dose;
    p.lay_s = 0.0;
    let paid = Taken { organic: cohort.organic, mineral: cohort.mineral, energy: cohort.energy };
    let b = &mut fauna.ledger_mut().rimling;
    b.adults_laid.add(eggs, paid);
    b.eggs_laid.add(eggs, paid);
    let max = cfg.egg_cohorts_max;
    crate::rimling_eggs::lay(&mut fauna.eggs, site, cohort, max);
}

/// **Flying pods that meet merge** (plan §2 "Merge"): two flying pods within `merge_m` (in 3D,
/// the plane wrapped) whose headings (toward their trip's end) lie within `merge_heading_deg`
/// merge into the lower id when together they hold at most `max_heads`; each pod at most once a
/// step, in id order. Never distant pods.
fn merge_flying(pods: &mut [RimlingPod], view: &VoxelView<'_>, cfg: &RimlingConfig, books: &mut RimlingBooks) {
    let flying: Vec<usize> = (0..pods.len()).filter(|&k| pods[k].flying() && pods[k].count > 0).collect();
    if flying.len() < 2 || !(cfg.merge_m > 0.0) {
        return;
    }
    let ring = view.config.wrap_m();
    let bins = crate::body_bins::BodyBins::build(ring, cfg.merge_m.max(cfg.pod_bin_m), flying.iter().map(|&k| (k as u32, pods[k].pos[0], pods[k].pos[2])));
    let heading = |p: &RimlingPod| {
        let (dx, dz) = ring.delta((p.pos[0], p.pos[2]), (p.trip.to[0], p.trip.to[2]));
        let h = dx.hypot(dz);
        (h > 1e-9).then(|| (dx / h, dz / h))
    };
    let cos_max = cfg.merge_heading_deg.clamp(0.0, 180.0).to_radians().cos();
    let mut gone = vec![false; pods.len()];
    let mut near: Vec<u32> = Vec::new();
    for &i in &flying {
        if gone[i] {
            continue;
        }
        bins.around(pods[i].pos[0], pods[i].pos[2], cfg.merge_m, &mut near);
        let mut js: Vec<usize> = near.iter().map(|&j| j as usize).filter(|&j| j > i && !gone[j]).collect();
        js.sort_unstable();
        for j in js {
            let (a, b) = (&pods[i], &pods[j]);
            let d2 = ring.dist2((a.pos[0], a.pos[2]), (b.pos[0], b.pos[2])) + (a.pos[1] - b.pos[1]).powi(2);
            if d2 > cfg.merge_m * cfg.merge_m || a.count.saturating_add(b.count) > cfg.max_heads {
                continue;
            }
            let aligned = match (heading(a), heading(b)) {
                (Some(u), Some(w)) => u.0 * w.0 + u.1 * w.1 >= cos_max,
                _ => false,
            };
            if !aligned {
                continue;
            }
            let empty = RimlingPod { count: 0, body: 0.0, reserve: 0.0, mineral: 0.0, energy: 0.0, dose: 0.0, ages: Vec::new(), ..pods[j].clone() };
            let b = std::mem::replace(&mut pods[j], empty);
            merge(&mut pods[i], b, cfg.pod_age_bins);
            gone[j] = true;
            books.merges += 1;
        }
    }
    // The merged-away records hold no heads now; the caller drops them.
}

/// **The flying pods' motion** (RS-RIMLING; module note): run every
/// [`RimlingConfig::pod_move_s`] from the births' serial lane. Each flying pod in id order flies
/// one segment ([`fly`]) toward its trip's end, or toward the nearest lit lure within
/// `lure_draw_m`; a pod within `lure_strike_m` of a lure whose jaw is hungry and not striking
/// loses one head to it (into its stomach as meat, the jaw then recovering as after any strike;
/// one strike a jaw a step); a pod within `land_m` of its goal settles there, joining any pod
/// already settled on that host.
pub(crate) fn step_motion(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, _flora: &mut Flora) {
    if !fauna.pods.pods.iter().any(RimlingPod::flying) {
        return;
    }
    let cfg = fauna.config.rimling;
    let dt = cubarium_voxel::ticks_at_least_one(cfg.pod_move_s.max(DT)) as f64 * DT;
    let step = cfg.cruise_m_s.max(0.0) * dt;
    let lures = crate::light::pod_lures(fauna, view);
    let ring = view.config.wrap_m();
    let d3 = |a: [f64; 3], b: [f64; 3]| (ring.dist2((a[0], a[2]), (b[0], b[2])) + (a[1] - b[1]).powi(2)).sqrt();
    let mut struck: Vec<u64> = Vec::new();
    let mut pods = std::mem::take(&mut fauna.pods.pods);
    let mut moves = 0u64;
    for p in pods.iter_mut() {
        if !p.flying() || p.count == 0 {
            continue;
        }
        moves += 1;
        p.prev_pos = p.pos;
        let lure = lures
            .iter()
            .map(|l| (d3(l.at, p.pos), l))
            .filter(|(d, _)| *d <= cfg.lure_draw_m)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.body.cmp(&b.1.body)))
            .map(|(_, l)| *l);
        let aim = lure.map_or(p.trip.to, |l| l.at);
        fly(view, &cfg, p, aim, step);
        if let Some(l) = lure
            && l.ready
            && !struck.contains(&l.body)
            && d3(l.at, p.pos) <= cfg.lure_strike_m
            && crate::light::strike_pod(fauna, l.body, p)
        {
            struck.push(l.body);
            if p.count == 0 {
                continue;
            }
        }
        if lure.is_none()
            && let PodState::Flying { goal: Some(host) } = p.state
            && ring.dist2((p.pos[0], p.pos[2]), (p.trip.to[0], p.trip.to[2])) <= cfg.land_m * cfg.land_m
        {
            p.state = PodState::Settled { host };
            p.pos = p.trip.to;
            p.prev_pos = p.pos;
            p.trip.stay_s = 0.0;
        }
    }
    pods.retain(|p| p.count > 0);
    join_settled(&mut pods, &cfg, &mut fauna.ledger_mut().rimling);
    fauna.ledger_mut().rimling.work_pod_moves += moves;
    fauna.pods.pods = pods;
}

/// **One pod a host** (plan §2 "Merge": a landing pod joins a settled pod on its host): the
/// settled pods on one host merge into the lowest id.
fn join_settled(pods: &mut Vec<RimlingPod>, cfg: &RimlingConfig, books: &mut RimlingBooks) {
    let mut first: rustc_hash::FxHashMap<LarvaHost, usize> = rustc_hash::FxHashMap::default();
    let mut joined = false;
    for k in 0..pods.len() {
        let PodState::Settled { host } = pods[k].state else { continue };
        match first.get(&host) {
            None => {
                first.insert(host, k);
            }
            Some(&i) => {
                let empty = RimlingPod { count: 0, body: 0.0, reserve: 0.0, mineral: 0.0, energy: 0.0, dose: 0.0, ages: Vec::new(), ..pods[k].clone() };
                let b = std::mem::replace(&mut pods[k], empty);
                merge(&mut pods[i], b, cfg.pod_age_bins);
                books.merges += 1;
                joined = true;
            }
        }
    }
    if joined {
        pods.retain(|p| p.count > 0);
    }
}

/// **Emergence** (plan §2: whole heads move into a pod at the host): `heads` adults of the
/// rimling leave the young on `key` (its site and a vine's anchor `at`) carrying `parcel` (their
/// structure at the emergence body, the rest reserve) and `dose`; they join the pod settled on
/// that host, else settle as a new pod at its landing point. Booked `adults_emerged`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emerge(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    lineage: Founder,
    key: LarvaHost,
    at: (Site, Option<VineFace>),
    heads: u32,
    parcel: Taken,
    dose: f64,
) {
    if heads == 0 {
        return;
    }
    let cfg = fauna.config.rimling;
    let (body_each, _) = crate::larva::emerge_size_in(&fauna.config, lineage).unwrap_or((fauna.config.founder(lineage).core.body_max, 0.0));
    let body = (f64::from(heads) * body_each).min(parcel.organic).max(0.0);
    let now = now_s(fauna.tick);
    let point = host_point(view, fv, &cfg, key, at.0, at.1);
    let pod = RimlingPod {
        id: 0,
        pos: point,
        prev_pos: point,
        state: PodState::Settled { host: key },
        count: heads,
        body,
        reserve: (parcel.organic - body).max(0.0),
        mineral: parcel.mineral,
        energy: parcel.energy,
        ages: vec![AgeBin { count: heads, born_s: now }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose,
        trip: Trip { to: point, stay_s: 0.0, site: Some(at.0), anchor: at.1 },
    };
    fauna.ledger_mut().rimling.adults_emerged.add(f64::from(heads), parcel);
    let bins = cfg.pod_age_bins;
    if let Some(k) = fauna.pods.pods.iter().position(|p| p.state == PodState::Settled { host: key }) {
        merge(&mut fauna.pods.pods[k], pod, bins);
        fauna.ledger_mut().rimling.merges += 1;
    } else {
        fauna.pods.add(pod);
    }
}

/// What [`crate::Fauna::found_rimlings`] places.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimlingFounding {
    /// Where to look for hosts, `(x, z, radius)` metres; `None`: the whole world.
    pub near: Option<(f64, f64, f64)>,
    /// Require host soil wet enough to hatch and free of standing water.
    pub require_damp_soil: bool,
    /// A ceiling on eggs and young combined; zero permits no eggs or young.
    pub head_limit: usize,
    /// Soil cells under the leafiest hosts that take an egg cohort, and its eggs (mature,
    /// waiting for the next rain).
    pub egg_cells: u32,
    pub eggs_per_cell: u32,
    /// Hosts that take a cohort of young, and its young (half grown).
    pub young_hosts: u32,
    pub young_per_host: f64,
    /// Hosts that take a settled pod, and its heads (just emerged, their reserve full).
    pub pods: u32,
    pub heads_per_pod: u32,
}

/// What [`crate::Fauna::found_rimlings`] placed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RimlingFounded {
    pub eggs: u64,
    pub young: f64,
    pub pods: u32,
    pub heads: u64,
}

impl crate::Fauna {
    /// **Found rimlings** (RS-RIMLING): paid egg cohorts, young and settled pods on the leafiest
    /// hosts of the rimling's table near `plan.near` (or anywhere), the leafiest first: eggs in
    /// the soil face under each of the first `egg_cells` hosts whose face is soil, young on the
    /// first `young_hosts`, a pod on the first `pods`. Everything placed is introduced matter
    /// (booked `introduced_*`, and `eggs_founded`, the larva field's `founded`,
    /// `adults_founded`), so the books stay closed.
    pub fn found_rimlings(&mut self, world: &cubarium_voxel::World, flora: &Flora, plan: &RimlingFounding) -> RimlingFounded {
        let view = world.view();
        let fv = flora.view();
        let config = self.config().clone();
        let cfg = config.rimling;
        let t = table_of(&config);
        let phys = *config.founder(Founder::Rimling);
        let sc = phys.core;
        let v = view.config.voxel_m;
        let (cx, cz, reach) = plan.near.unwrap_or((
            0.5 * f64::from(view.config.width) * v,
            0.5 * f64::from(view.config.depth) * v,
            f64::from(view.config.width).hypot(f64::from(view.config.depth)) * v,
        ));
        let ground = crate::flight::support_below(&view, cx, cz, f64::from(view.config.height) * v).map_or(0.0, |s| crate::surface_m(s.y, v));
        let mut work = 0;
        let mut cands = hosts_near(&view, &fv, &cfg, &t, [cx, ground, cz], reach, &mut work);
        let soil = |c: &Cand| {
            let s = c.site;
            s.y < view.config.height && s.z < view.config.depth
                && view.material_at(i64::from(s.x), s.y, s.z) == cubarium_voxel::Material::Soil
        };
        cands.retain(|c| c.leaf > 0.0 && (!plan.require_damp_soil || (soil(c)
            && view.standing_depth_m(i64::from(c.site.x), c.site.y, c.site.z) == 0.0
            && crate::body::ground_moisture(&view, i64::from(c.site.x), c.site.y, c.site.z) >= cfg.egg_hatch_moisture)));
        cands.sort_by(|a, b| b.leaf.total_cmp(&a.leaf).then(a.d.total_cmp(&b.d)).then(a.host.cmp(&b.host)));
        let mut out = RimlingFounded::default();
        let now = now_s(self.tick());
        let mut core = self.edit_core();
        // Eggs: mature, waiting for a rain to come.
        let egg = sc.reproduction.egg_organic;
        let mut cells = 0;
        let mut planted = rustc_hash::FxHashSet::default();
        let mut left = plan.head_limit;
        for c in &cands {
            if cells >= plan.egg_cells || left == 0 || plan.eggs_per_cell == 0 || !(egg > 0.0) {
                break;
            }
            let s = c.site;
            if !soil(c) || !planted.insert(s) {
                continue;
            }
            let n = (plan.eggs_per_cell as usize).min(left) as u32;
            left -= n as usize;
            let o = f64::from(n) * egg;
            let cohort = crate::rimling_eggs::EggCohort {
                count: n,
                organic: o,
                mineral: sc.n_tissue * o,
                energy: sc.energy_density * o,
                age_s: cfg.egg_mature_s.max(0.0),
                viability: 1.0,
                rain_mark: core.eggs.rain_episodes,
                dose: 0.0,
            };
            let paid = Taken { organic: cohort.organic, mineral: cohort.mineral, energy: cohort.energy };
            let l = core.ledger_mut();
            l.introduced_organic_in += paid.organic;
            l.introduced_mineral_in += paid.mineral;
            l.introduced_energy_in += paid.energy;
            l.rimling.eggs_founded.add(f64::from(n), paid);
            crate::rimling_eggs::lay(&mut core.eggs, s, cohort, cfg.egg_cohorts_max);
            out.eggs += u64::from(n);
            cells += 1;
        }
        // Young: half grown.
        if plan.young_per_host > 0.0
            && let Some((_, target)) = crate::larva::emerge_size_in(&config, Founder::Rimling)
        {
            let inc = sc.reproduction.incubation_s.max(0.0);
            let body = (egg * target).sqrt().max(egg).min(target);
            for c in cands.iter().take(plan.young_hosts as usize) {
                let count = plan.young_per_host.min(left as f64);
                if count == 0.0 {
                    break;
                }
                left = left.saturating_sub(count.ceil() as usize);
                let organic = count * body;
                let cohort = crate::larva::Cohort {
                    count,
                    organic,
                    mineral: sc.n_tissue * organic,
                    energy: sc.energy_density * organic,
                    age_s: inc + 0.5 * t.period_s,
                    unfed_s: 0.0,
                    mother: None,
                    dose: 0.0,
                };
                crate::larva::introduce(&mut core, Founder::Rimling, c.host, c.site, c.anchor, cohort, Some(flora));
                out.young += count;
            }
        }
        // Pods: just emerged, settled on their host.
        let body_each = sc.body_max;
        for c in cands.iter().take(plan.pods as usize) {
            let heads = plan.heads_per_pod;
            if heads == 0 {
                break;
            }
            let body = f64::from(heads) * body_each;
            let reserve = body * t.emerge_reserve_fraction.max(0.0);
            let organic = body + reserve;
            let pod = RimlingPod {
                id: 0,
                pos: c.at,
                prev_pos: c.at,
                state: PodState::Settled { host: c.host },
                count: heads,
                body,
                reserve,
                mineral: sc.n_tissue * organic,
                energy: sc.energy_density * organic,
                ages: vec![AgeBin { count: heads, born_s: now }],
                unfed_s: 0.0,
                lay_s: 0.0,
                dose: 0.0,
                trip: Trip { to: c.at, stay_s: 0.0, site: Some(c.site), anchor: c.anchor },
            };
            let paid = Taken { organic, mineral: pod.mineral, energy: pod.energy };
            let l = core.ledger_mut();
            l.introduced_organic_in += paid.organic;
            l.introduced_mineral_in += paid.mineral;
            l.introduced_energy_in += paid.energy;
            l.rimling.adults_founded.add(f64::from(heads), paid);
            let bins = cfg.pod_age_bins;
            if let Some(k) = core.pods.pods.iter().position(|p| p.state == PodState::Settled { host: c.host }) {
                merge(&mut core.pods.pods[k], pod, bins);
            } else {
                core.pods.add(pod);
            }
            out.pods += 1;
            out.heads += u64::from(heads);
        }
        out
    }
}

/// **The rimling's stocks by stage** (RS-RIMLING): eggs in the soil, young on their hosts (the
/// larva field's count of the rimling, the ready fraction included), adults in pods.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RimlingStocks {
    pub eggs: u64,
    pub young: f64,
    pub adults: u64,
}

impl crate::FaunaView<'_> {
    /// [`RimlingStocks`] now.
    pub fn rimling_stocks(&self) -> RimlingStocks {
        RimlingStocks { eggs: self.eggs.eggs(), young: self.larvae.count_of(Founder::Rimling), adults: self.pods.heads() }
    }
}

#[cfg(test)]
#[path = "pods_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "rimling_tests.rs"]
mod rimling_tests;

#[cfg(test)]
#[path = "birth_hitches_pods_indep_tests.rs"]
mod birth_hitches_pods_indep_tests;
