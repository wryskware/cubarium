//! **The terrain edit log** (PATH-S1, `design/pathfinding-plan-2026-10-18.md` §3.1): the
//! world's `solid_version` and a bounded ring of the cells whose solidity flipped.
//!
//! The route graph — and anything else that reads only [`Material::is_solid`] (support faces,
//! column queries) — keys on `solid_version`, not `terrain_version`: a soil ↔ rock change
//! moves the terrain version and leaves this one where it was.
//!
//! **One entry per version.** Every flip bumps the version by one and pushes its cell, so
//! the ring's last entry is the cell of the current version and entry `k` from the end is
//! the cell of version `solid_version − k`. A reader that last saw version `v` asks
//! [`SolidLog::since`] for the cells flipped after it and gets them in order, or `None` when
//! the ring has dropped any of them (or `v` is not a version of this log): rebuild globally.
//!
//! **A cache, not state:** not serialized. A decoded world starts at version 0 with an empty
//! log, which is safe because every reader keys on the world's runtime identity as well
//! ([`crate::VoxelView::solid_cache_key`]), and a decoded or cloned world has a fresh one.
//!
//! [`Material::is_solid`]: crate::Material::is_solid

use std::collections::VecDeque;

/// The most flips the ring keeps. A reader further behind than this rebuilds globally.
/// Four bytes an entry, so 16 KiB when full.
pub const SOLID_LOG_CAP: usize = 4096;

/// The world's `solid_version` and the cells of its most recent flips ([`crate::edit_log`]).
#[derive(Clone, Debug, Default)]
pub struct SolidLog {
    version: u64,
    /// The cell of each of the last `cells.len()` versions, oldest first.
    cells: VecDeque<u32>,
}

/// A log compares equal whatever it holds: it is a cache of the edit history, and two worlds
/// holding the same terrain are the same world (a snapshot round trip compares them).
impl PartialEq for SolidLog {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl SolidLog {
    /// How many solidity flips this world has committed since it was built or decoded.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Record that cell `i` flipped between solid and void: one version, one entry.
    pub(crate) fn record(&mut self, i: usize) {
        let i = u32::try_from(i).expect("a world has fewer than 2^32 cells");
        if self.cells.len() == SOLID_LOG_CAP {
            self.cells.pop_front();
        }
        self.cells.push_back(i);
        self.version += 1;
    }

    /// The cells flipped after version `v`, oldest first (a cell flipped twice appears
    /// twice), or `None` when the ring no longer holds all of them or `v` is ahead of this
    /// log: the reader has lost changes and rebuilds globally. `since(version())` is empty.
    pub fn since(&self, v: u64) -> Option<impl ExactSizeIterator<Item = usize> + '_> {
        let behind = self.version.checked_sub(v)?;
        let behind = usize::try_from(behind).ok().filter(|&b| b <= self.cells.len())?;
        Some(
            self.cells
                .range(self.cells.len() - behind..)
                .map(|&i| i as usize),
        )
    }

    /// How many entries the ring holds now (at most [`SOLID_LOG_CAP`]).
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// Whether the ring is empty.
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }
}
