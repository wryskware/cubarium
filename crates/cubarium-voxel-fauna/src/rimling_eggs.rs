//! **The rimling's eggs in the soil** (RS-SEAMS; plan `/build/scratch/RIMLING-PLAN/plan.md` §2
//! "Soil eggs", design note `design/rimling-bird-bellwing-2026-12-03.md`).
//!
//! Plainly: rimling eggs wait in damp soil and hatch after rain. A game keeps them as a count per
//! patch of ground: here a bank keyed by the soil support face ([`Site`], elevation included),
//! each face holding up to [`crate::pods::RimlingConfig::egg_cohorts_max`] cohorts, each a whole
//! number of eggs with their organic matter, mineral and energy, their age, viability, the rain
//! episode they last saw and their pesticide dose. The bank is saved by name and counted in the
//! layer's totals ([`crate::FaunaView::organic`]).
//!
//! The bank also counts **rain episodes** ([`EggBank::note_rain`], from the fauna's weather read
//! every tick), so a shower that starts and ends between two egg steps is never missed.
//!
//! RS-RIMLING: a landed pod lays into the bank ([`lay`], from [`crate::pods`]); the bank's
//! [`step`], on its clock from the births' serial lane, ages the eggs, kills the unviable and the
//! drowned, and hatches mature eggs after a rain onto the nearest leafy host
//! ([`crate::larva::hatch_onto`]).

use std::collections::BTreeMap;

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{Flora, Site, Taken};
use serde::{Deserialize, Serialize};

/// **One egg cohort** in a soil cell: `count` whole eggs holding `organic` matter in all, with
/// their `mineral` and `energy`, `age_s` since laid, their `viability` (the share still able to
/// hatch, 0..1), the rain episode they last saw ([`EggBank::rain_episodes`]) and their pesticide
/// `dose`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EggCohort {
    pub count: u32,
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
    pub age_s: f64,
    pub viability: f64,
    #[serde(default)]
    pub rain_mark: u64,
    #[serde(default)]
    pub dose: f64,
}

/// **The soil egg bank**: each soil face's egg cohorts, in face order, and the rain episodes
/// counted so far.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EggBank {
    cells: BTreeMap<Site, Vec<EggCohort>>,
    /// Rain episodes begun since the world began: one each time rain starts at the fauna's
    /// weather read ([`EggBank::note_rain`]).
    #[serde(default)]
    pub rain_episodes: u64,
    /// Whether it rained at the last weather read.
    #[serde(default)]
    pub raining: bool,
}

/// An empty bank, for views that carry no eggs.
pub static NO_EGGS: EggBank = EggBank::new();

impl EggBank {
    pub const fn new() -> EggBank {
        EggBank { cells: BTreeMap::new(), rain_episodes: 0, raining: false }
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Every soil face holding eggs and its cohorts, in face order.
    pub fn cells(&self) -> impl Iterator<Item = (&Site, &Vec<EggCohort>)> {
        self.cells.iter()
    }

    /// The cohorts on soil face `site`.
    pub fn at(&self, site: Site) -> &[EggCohort] {
        self.cells.get(&site).map_or(&[], Vec::as_slice)
    }

    /// The cohorts on soil face `site`, to change (an emptied face is to be removed with
    /// [`EggBank::clear_empty`]).
    pub fn at_mut(&mut self, site: Site) -> &mut Vec<EggCohort> {
        self.cells.entry(site).or_default()
    }

    /// Drop every cohort holding no eggs, and every face left with none.
    pub fn clear_empty(&mut self) {
        self.cells.retain(|_, v| {
            v.retain(|c| c.count > 0);
            !v.is_empty()
        });
    }

    /// Eggs on every face.
    pub fn eggs(&self) -> u64 {
        self.cells.values().flatten().map(|c| u64::from(c.count)).sum()
    }

    pub fn organic(&self) -> f64 {
        self.cells.values().flatten().map(|c| c.organic).sum()
    }

    pub fn mineral(&self) -> f64 {
        self.cells.values().flatten().map(|c| c.mineral).sum()
    }

    pub fn energy(&self) -> f64 {
        self.cells.values().flatten().map(|c| c.energy).sum()
    }

    /// **The weather read** (every tick, the fauna's): a rain that begins now counts one more
    /// episode.
    pub fn note_rain(&mut self, raining: bool) {
        if raining && !self.raining {
            self.rain_episodes += 1;
        }
        self.raining = raining;
    }
}

impl cubarium_voxel::memory::HeapBytes for EggBank {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        let n = self.cells.len() * std::mem::size_of::<(Site, Vec<EggCohort>)>();
        r.record(&child(p, "cells.payload_lower_bound"), n, n);
        for v in self.cells.values() {
            r.vec(&child(p, "cells.cohorts"), v);
        }
    }
}

/// **Eggs into the bank** (RS-RIMLING): `cohort` onto soil face `site`; while the face holds more
/// than `most` cohorts the two oldest merge (eggs and every store added, age and viability by
/// eggs, the later rain mark kept so a merge never readies eggs early).
pub(crate) fn lay(bank: &mut EggBank, site: Site, cohort: EggCohort, most: u32) {
    if cohort.count == 0 {
        return;
    }
    let v = bank.at_mut(site);
    v.push(cohort);
    v.sort_by(|a, b| b.age_s.total_cmp(&a.age_s));
    while v.len() > most.max(1) as usize {
        let b = v.remove(1);
        let a = &mut v[0];
        let (na, nb) = (f64::from(a.count), f64::from(b.count));
        let n = na + nb;
        if n > 0.0 {
            a.age_s = (a.age_s * na + b.age_s * nb) / n;
            a.viability = (a.viability * na + b.viability * nb) / n;
        }
        a.count += b.count;
        a.organic += b.organic;
        a.mineral += b.mineral;
        a.energy += b.energy;
        a.dose += b.dose;
        a.rain_mark = a.rain_mark.max(b.rain_mark);
    }
}

/// **The egg bank's step** (RS-RIMLING; plan §2 "Soil eggs"): run every
/// [`crate::pods::RimlingConfig::egg_step_s`] on its phase
/// ([`cubarium_voxel::cadence::RIMLING_EGGS`]) from the births' serial lane. Each face in order,
/// each cohort:
/// 1. **ages**, and loses viability at `egg_viability_per_s` (and `egg_drown_per_s` more under
///    standing water); under `egg_viable_min` the cohort dies to litter on its face (drowned
///    when under water, else aged); a face no longer solid loses its eggs to the litter below;
/// 2. as it comes **of age** (`egg_mature_s`) it marks the rain episodes counted so far, less a
///    rain falling now (so a continuing shower readies it once);
/// 3. **hatches** once a rain has begun since that mark and its soil is moist (at least
///    `egg_hatch_moisture`): onto the nearest leafy host within `hatch_reach_m`
///    ([`crate::pods::hosts_near`]), as many eggs as a keyed draw at its viability gives, the
///    rest dead to litter (unviable). With no host in reach it waits while viable. A rain that
///    passed without moistening its soil leaves it waiting for the next.
///
/// Eggs pay no upkeep; they survive their host's death and dry spells.
pub(crate) fn step(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora) {
    use crate::pods::{EGG_AGED, EGG_DROWNED, EGG_LOST, EGG_UNVIABLE};
    if fauna.eggs.is_empty() {
        return;
    }
    let cfg = fauna.config.rimling;
    let lineage = crate::Founder::Rimling;
    let t = fauna.config.founder(lineage).larva;
    let inc = fauna.config.founder(lineage).core.reproduction.incubation_s;
    let dt = cubarium_voxel::ticks_at_least_one(cfg.egg_step_s.max(cubarium_voxel::DT)) as f64 * cubarium_voxel::DT;
    let tick = fauna.tick;
    let (episodes, raining) = (fauna.eggs.rain_episodes, fauna.eggs.raining);
    let c = view.config;
    let v = c.voxel_m;
    let sites: Vec<Site> = fauna.eggs.cells.keys().copied().collect();
    for site in sites {
        let Some(mut cohorts) = fauna.eggs.cells.remove(&site) else { continue };
        let x = i64::from(site.x);
        let inside = site.y < c.height && site.z < c.depth;
        let solid = inside && view.is_solid(x, site.y, site.z);
        let under_water = solid && view.standing_depth_m(x, site.y, site.z) > 0.0;
        let moisture = if solid { crate::body::ground_moisture(view, x, site.y, site.z) } else { 0.0 };
        let mut litter = Taken::default();
        let add = |l: &mut Taken, cohort: &EggCohort, f: f64| {
            l.organic += cohort.organic * f;
            l.mineral += cohort.mineral * f;
            l.energy += cohort.energy * f;
        };
        let mut kept = Vec::with_capacity(cohorts.len());
        // The face gone (dug or eroded away): every egg to the litter on the support below.
        let below = if solid {
            Some(site)
        } else {
            let (x_m, z_m) = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
            crate::flight::support_below(view, x_m, z_m, (f64::from(site.y) + 1.0) * v)
        };
        for mut e in cohorts.drain(..) {
            let all = Taken { organic: e.organic, mineral: e.mineral, energy: e.energy };
            if !solid {
                add(&mut litter, &e, 1.0);
                fauna.ledger_mut().rimling.eggs_died[EGG_LOST].add(f64::from(e.count), all);
                continue;
            }
            let before = e.age_s;
            e.age_s += dt;
            let loss = cfg.egg_viability_per_s.max(0.0) + if under_water { cfg.egg_drown_per_s.max(0.0) } else { 0.0 };
            e.viability = (e.viability * (-loss * dt).exp()).clamp(0.0, 1.0);
            if e.viability < cfg.egg_viable_min {
                add(&mut litter, &e, 1.0);
                let cause = if under_water { EGG_DROWNED } else { EGG_AGED };
                fauna.ledger_mut().rimling.eggs_died[cause].add(f64::from(e.count), all);
                continue;
            }
            let mature = cfg.egg_mature_s.max(0.0);
            if before < mature && e.age_s >= mature {
                e.rain_mark = episodes.saturating_sub(u64::from(raining));
            }
            let ready = e.age_s >= mature && episodes > e.rain_mark;
            if !ready {
                kept.push(e);
                continue;
            }
            if moisture < cfg.egg_hatch_moisture {
                // A rain that did not moisten this soil: wait for the next.
                if !raining {
                    e.rain_mark = episodes;
                }
                kept.push(e);
                continue;
            }
            // The nearest leafy host within reach.
            let Some(table) = t else {
                kept.push(e);
                continue;
            };
            let target = {
                let fv = flora.view();
                let (x_m, z_m) = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
                let mut work = 0u64;
                let near = crate::pods::hosts_near(view, &fv, &cfg, &table, [x_m, crate::surface_m(site.y, v), z_m], cfg.hatch_reach_m, &mut work);
                fauna.ledger_mut().rimling.work_candidates += work;
                near.into_iter().find(|h| h.leaf > 0.0)
            };
            let Some(host) = target else {
                kept.push(e);
                continue;
            };
            let mut rng = cubarium_voxel::KeyedRng::keyed(crate::pods::DOMAIN_EGG_HATCH, site_key(site), tick, u64::from(e.count));
            let heads = crate::pods::binomial(&mut rng, e.count, e.viability);
            let f = f64::from(heads) / f64::from(e.count);
            let hatched = Taken { organic: e.organic * f, mineral: e.mineral * f, energy: e.energy * f };
            let dead = Taken { organic: e.organic - hatched.organic, mineral: e.mineral - hatched.mineral, energy: e.energy - hatched.energy };
            if heads < e.count {
                litter.organic += dead.organic;
                litter.mineral += dead.mineral;
                litter.energy += dead.energy;
                fauna.ledger_mut().rimling.eggs_died[EGG_UNVIABLE].add(f64::from(e.count - heads), dead);
            }
            if heads > 0 {
                let young = crate::larva::Cohort::hatched(f64::from(heads), hatched, inc, e.dose * f);
                let fv = flora.view();
                let placed = crate::larva::hatch_onto(fauna, &fv, lineage, host.host, host.site, host.anchor, young);
                debug_assert!(placed, "the rimling has a larva table here");
                fauna.ledger_mut().rimling.eggs_hatched.add(f64::from(heads), hatched);
            }
        }
        if let Some(s) = below {
            if litter.organic > 0.0 || litter.mineral > 0.0 || litter.energy > 0.0 {
                fauna.ledger_mut().book_deposit(flora, s, cubarium_voxel_flora::DepositKind::Litter, litter);
            }
        } else if litter.organic > 0.0 || litter.mineral > 0.0 || litter.energy > 0.0 {
            let l = fauna.ledger_mut();
            l.removed_organic_out += litter.organic;
            l.removed_mineral_out += litter.mineral;
            l.removed_energy_out += litter.energy;
        }
        if !kept.is_empty() {
            fauna.eggs.cells.insert(site, kept);
        }
    }
}

/// A soil face as a key for the keyed streams.
fn site_key(s: Site) -> u64 {
    (u64::from(s.x) << 42) ^ (u64::from(s.y) << 21) ^ u64::from(s.z)
}
