//! Multi-source distances on reciprocal, unit-cost walking edges.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

use rustc_hash::FxHashSet;

use crate::RouteGraph;

pub(crate) const UNREACHED: u32 = u32::MAX;

pub(crate) trait Field {
    fn get(&self, i: usize) -> u32;
    fn set(&mut self, i: usize, distance: u32);
}

/// One expansion in a multi-source breadth-first search. Sources enter the queue at zero.
pub(crate) fn expand(graph: &RouteGraph, field: &mut (impl Field + ?Sized), queue: &mut VecDeque<usize>, limit: u32) -> Option<usize> {
    let i = queue.pop_front()?;
    let d = field.get(i);
    let mut relaxed = 0;
    if d < limit {
        for j in graph.row(i) {
            if field.get(j) > d + 1 {
                field.set(j, d + 1);
                queue.push_back(j);
                relaxed += 1;
            }
        }
    }
    Some(relaxed)
}

/// The snail's compact, bounded storage uses a different sentinel.
pub(crate) fn unpack(d: u16) -> u32 {
    if d == u16::MAX { UNREACHED } else { u32::from(d) }
}

pub(crate) fn pack(d: u32) -> u16 {
    d.min(u32::from(u16::MAX)) as u16
}

impl Field for [u16] {
    fn get(&self, i: usize) -> u32 { unpack(self[i]) }
    fn set(&mut self, i: usize, d: u32) { self[i] = pack(d); }
}

impl Field for Vec<u32> {
    fn get(&self, i: usize) -> u32 { self[i] }
    fn set(&mut self, i: usize, d: u32) { self[i] = d; }
}

pub(crate) fn compact_bfs(graph: &RouteGraph, sources: impl IntoIterator<Item = usize>, max_steps: u32) -> Vec<u16> {
    let mut dist = vec![u16::MAX; graph.faces.len()];
    let mut queue = VecDeque::new();
    for i in sources {
        if graph.is_node(i) && dist[i] != 0 {
            dist[i] = 0;
            queue.push_back(i);
        }
    }
    let limit = max_steps.min(u32::from(u16::MAX - 1));
    while expand(graph, dist.as_mut_slice(), &mut queue, limit).is_some() {}
    dist
}

/// Repair the field of the old sources to give the shortest distance to the new sources.
/// First find the nodes whose every shortest path used a removed source, in order of their
/// old distance. Clear them and search back in from the kept boundary in distance order.
/// Then search outward from added sources, lowering the distances they improve.
#[derive(Clone, Default)]
pub(crate) struct Repair {
    phase: Phase,
    lost: FxHashSet<usize>,
    removed: Vec<usize>,
    cursor: usize,
    starts: BinaryHeap<Reverse<(u32, usize)>>,
    added: VecDeque<usize>,
    queue: VecDeque<usize>,
    /// The snail's existing work count: lost faces plus visits in the added-source search.
    pub(crate) visited: usize,
}

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    FindLost,
    Clear,
    Boundary,
    Refill,
    SeedAdded,
    Spread,
}

impl Repair {
    /// List a changed source before stepping. Every removed source must be listed before the
    /// lost region is walked, since two removed sources can share the same shortest paths.
    pub(crate) fn flip(&mut self, i: usize, added: bool) {
        if added {
            self.added.push_back(i);
        } else if self.lost.insert(i) {
            self.removed.push(i);
        }
    }

    /// Process one face, returning the number of distance writes. `None` means finished.
    pub(crate) fn step(&mut self, graph: &RouteGraph, field: &mut (impl Field + ?Sized), limit: u32) -> Option<usize> {
        loop {
            match self.phase {
                Phase::FindLost => {
                    if let Some(&i) = self.removed.get(self.cursor) {
                        self.cursor += 1;
                        let d = field.get(i);
                        if d < limit {
                            for j in graph.row(i) {
                                if field.get(j) == d + 1 && !self.lost.contains(&j)
                                    && !graph.row(j).any(|k| field.get(k) == d && !self.lost.contains(&k))
                                {
                                    self.lost.insert(j);
                                    self.removed.push(j);
                                }
                            }
                        }
                        return Some(0);
                    }
                    self.visited = self.removed.len();
                    self.cursor = 0;
                    self.phase = Phase::Clear;
                }
                Phase::Clear => {
                    if let Some(&i) = self.removed.get(self.cursor) {
                        self.cursor += 1;
                        field.set(i, UNREACHED);
                        return Some(1);
                    }
                    self.cursor = 0;
                    self.phase = Phase::Boundary;
                }
                Phase::Boundary => {
                    if let Some(&i) = self.removed.get(self.cursor) {
                        self.cursor += 1;
                        if let Some(d) = graph.row(i).map(|j| field.get(j)).filter(|&d| d < limit).min() {
                            field.set(i, d + 1);
                            self.starts.push(Reverse((d + 1, i)));
                            return Some(1);
                        }
                        return Some(0);
                    }
                    self.phase = Phase::Refill;
                }
                Phase::Refill => {
                    // Boundary seeds arrive at their real distance, interleaved with the
                    // FIFO of neighbours reached by unit steps, as in the original repair.
                    let use_seed = self.starts.peek().is_some_and(|&Reverse((d, _))|
                        self.queue.front().is_none_or(|&i| d <= field.get(i)));
                    if use_seed {
                        let Reverse((d, i)) = self.starts.pop().expect("selected a seed");
                        if field.get(i) != d {
                            return Some(0);
                        }
                        self.queue.push_front(i);
                    }
                    if let Some(relaxed) = expand(graph, field, &mut self.queue, limit) {
                        return Some(relaxed);
                    }
                    self.phase = Phase::SeedAdded;
                }
                Phase::SeedAdded => {
                    if let Some(i) = self.added.pop_front() {
                        if field.get(i) != 0 {
                            field.set(i, 0);
                            self.queue.push_back(i);
                            return Some(1);
                        }
                        return Some(0);
                    }
                    self.phase = Phase::Spread;
                }
                Phase::Spread => {
                    let relaxed = expand(graph, field, &mut self.queue, limit)?;
                    self.visited += 1;
                    return Some(relaxed);
                }
            }
        }
    }
}
