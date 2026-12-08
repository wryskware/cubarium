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
//! Laying, hatching, drying and dying are the next package's: [`step`] is its hook, called on
//! its clock from the births' serial lane, and does nothing yet.

use std::collections::BTreeMap;

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{Flora, Site};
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

/// **The egg bank's step** (the next package's hook): run every
/// [`crate::pods::RimlingConfig::egg_step_s`] on its phase
/// ([`cubarium_voxel::cadence::RIMLING_EGGS`]) from the births' serial lane. Nothing yet.
pub(crate) fn step(_fauna: &mut crate::live::Cx<'_>, _view: &VoxelView<'_>, _flora: &mut Flora) {}
