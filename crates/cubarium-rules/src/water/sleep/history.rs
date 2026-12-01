//! Tick-boundary state. The next fall overwrites traversal masks and movement
//! outputs. Stack levels and prefixes can be read again from the saved fills.
//! Pool membership and summation order, including departures awaiting a rebuild,
//! depend on how the columns arrived at those fills.
use super::{NO_POOL, Sleep};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct History {
    asleep: Vec<u8>,
    quiet: Vec<u16>,
    anchor: Vec<f64>,
    pending: Vec<u32>,
    wet: Vec<u32>,
    drifted: Vec<u8>,
    any_asleep: bool,
    pools: Vec<Vec<u32>>,
    membership: Vec<u32>,
    fresh: Vec<u32>,
    left: bool,
    rebuild: bool,
    since_build: u32,
    stamp: Vec<u32>,
    pass: u32,
    /// The last revision consumed by the solver, before any pending terrain edits.
    pub passage_revision: Option<u64>,
}

impl Sleep {
    pub fn history(&self, passage_revision: Option<u64>) -> Option<History> {
        (self.plane != 0).then(|| History {
            asleep: self.asleep.clone(),
            quiet: self.quiet.clone(),
            anchor: self.anchor.clone(),
            pending: self.pending.clone(),
            wet: self.wet.clone(),
            drifted: self.drifted.clone(),
            any_asleep: self.any_asleep,
            pools: self.pools.lists.clone(),
            membership: self.pools.of.clone(),
            fresh: self.pools.fresh.clone(),
            left: self.pools.left,
            rebuild: self.pools.hard,
            since_build: self.pools.since_build,
            stamp: self.pools.stamp.clone(),
            pass: self.pools.pass,
            passage_revision,
        })
    }
}

impl History {
    pub fn restore(self, plane: usize, height: u32) -> Result<Sleep, &'static str> {
        let lengths = [self.asleep.len(), self.quiet.len(), self.anchor.len(),
            self.wet.len(), self.drifted.len(), self.membership.len()];
        if lengths.iter().any(|&n| n != plane) || !(self.stamp.is_empty() || self.stamp.len() == plane)
            || self.wet.iter().any(|&n| n > height)
            || self.asleep.iter().chain(&self.drifted).any(|&x| x > 1)
            || self.anchor.iter().any(|x| !x.is_finite())
        {
            return Err("invalid water sleep column history");
        }
        if self.pools.iter().flatten().chain(&self.fresh).chain(&self.pending).any(|&c| c as usize >= plane)
            || self.membership.iter().any(|&p| p != NO_POOL && p as usize >= self.pools.len())
        {
            return Err("invalid water sleep pool or column index");
        }
        let mut state = Sleep::default();
        state.ensure(plane);
        state.asleep = self.asleep;
        state.quiet = self.quiet;
        state.anchor = self.anchor;
        state.pending = self.pending;
        state.wet = self.wet;
        state.drifted = self.drifted;
        state.any_asleep = self.any_asleep;
        let p = &mut state.pools;
        p.lists = self.pools;
        p.of = self.membership;
        p.fresh = self.fresh;
        p.left = self.left;
        p.hard = self.rebuild;
        p.since_build = self.since_build;
        p.stamp = self.stamp;
        p.pass = self.pass;
        Ok(state)
    }
}
