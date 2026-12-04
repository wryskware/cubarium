//! WATER-FIELDS (M5): the ripple-snail's nearest water and wet bank by walk distance.
//! Frozen before decisions. Water/soil facts follow M3's timer
//! (capped at one second); film has its own timer, independent of plant scheduling.
//!
//! MAPS-SPREAD (SCHEDULE, 2026-11-30; Wrysk: "re-phasing the water map and four cue fields
//! across ticks (same rules and period)"): the water and soil facts are re-read a
//! period's share at a time, not all on one tick. The faces are cut into `period` runs
//! of the face list (the period in ticks, 20 at the one-second cap), and run `c` is re-read on
//! the fauna ticks `t` with `t mod period = c` ([`run_of_tick`]): every face is still re-read
//! once a period, and no tick re-reads more than one run. The phase is a function of the
//! fauna's tick, which the save holds; the save retains the facts each run last read. A warm
//! that finds runs owed (ticks with no ripple-snail due skip the warm) reads every run whose
//! tick passed since the last one, before any decision reads the map.
//!
//! The distances follow the facts on the tick they change: a run whose reads flip a face's
//! water or wet-bank fact updates the distance field from the faces that flipped
//! ([`redistance`]), which leaves exactly what a whole search of the new facts leaves. So the
//! map an animal reads is always the whole search of the facts as last read, and each face's
//! fact is the world's as of that face's last read.
use std::sync::Arc;
use serde::{Serialize, Deserialize};

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FloraView, Site};

use crate::encounter::route_ver::{self, Answer, FieldKey};
use crate::{FaunaCore, Founder, RouteGraph};

const WATER: u32 = 1;
const WET_LAND: u32 = 2;
const EDIBLE: u32 = 4; // Two film buckets: none / edible. Scores still read live stock.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Node {
    water: u16,
    land: u16,
    facts: u32,
}

#[derive(Debug)]
pub(crate) struct WaterField {
    pub(crate) graph: Arc<RouteGraph>,
    graph_key: FieldKey,
    nodes: Vec<Node>,
    terrain: Option<(u64, u64)>,
    passage: Option<cubarium_voxel::PassageStamp>,
    /// The last fauna tick whose run of faces has been re-read (MAPS-SPREAD): the runs of the
    /// ticks after it are owed.
    read_through: u64,
    /// The water facts' period in ticks the runs were cut for.
    period: u64,
    film_at: u64,
    // Config edits invalidate facts and the reach as well as graph/terrain edits.
    params: (f64, f64, f64, f64, f64),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct WaterFields(pub(crate) Option<Arc<WaterField>>, Option<Box<SavedWater>>);

impl super::Maps {
    pub(crate) fn unsampled(&self) -> bool {
        match (&self.water.0, &self.water.1) {
            (Some(f), _) => f.passage.as_ref().is_none_or(|stamp| !stamp.current()),
            (_, Some(p)) => p.passage.as_ref().is_some_and(|stamp| !stamp.current()),
            _ => true,
        }
    }
}

/// Two faces per byte in graph order. Each nibble holds water, wet land and
/// edible film. Distances are exactly the bounded search of these bits.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedWater {
    #[serde(with = "cubarium_voxel::statecodec::bytes")]
    facts: Vec<u8>,
    faces: usize,
    #[serde(skip)]
    passage: Option<cubarium_voxel::PassageStamp>,
    /// Lets a captured layer be driven again against its copied world. The
    /// on-disk checkpoint is bound to the world supplied at load instead.
    #[serde(skip)]
    solid_version: Option<u64>,
    read_through: u64,
    period: u64,
    film_at: u64,
    params: (f64, f64, f64, f64, f64),
}

impl Serialize for WaterFields {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let Some(field) = &self.0 else { return self.1.serialize(s) };
        Some(SavedWater::from_field(field)).serialize(s)
    }
}

impl SavedWater {
    fn from_field(field: &WaterField) -> Self {
        Self {
            facts: field.nodes.chunks(2).map(|pair| {
                let high = pair.get(1).map_or(0, |n| n.facts as u8);
                (pair[0].facts as u8) | (high << 4)
            }).collect(),
            faces: field.nodes.len(),
            passage: None,
            solid_version: field.terrain.map(|(_, version)| version),
            read_through: field.read_through,
            period: field.period,
            film_at: field.film_at,
            params: field.params,
        }
    }
}

impl<'de> Deserialize<'de> for WaterFields {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let saved = Option::<Box<SavedWater>>::deserialize(d)?;
        if let Some(p) = &saved {
            if p.facts.len() != p.faces.div_ceil(2) || p.facts.iter().any(|byte| byte & 0x88 != 0) {
                return Err(serde::de::Error::custom("invalid water map face facts"));
            }
        }
        Ok(Self(None, saved))
    }
}

impl WaterFields {
    /// A writer owns a fixed copy of the world. Later terrain edits on the live
    /// world must not invalidate that copy's held facts while it is being written.
    pub(crate) fn freeze_for_save(&mut self) {
        if let Some(field) = self.0.take() {
            self.1 = field.passage.as_ref().filter(|stamp| stamp.current())
                .map(|_| Box::new(SavedWater::from_field(&field)));
        } else if let Some(saved) = &mut self.1 {
            if saved.passage.take().is_some_and(|stamp| !stamp.current()) {
                self.1 = None;
            }
        }
    }

    pub(crate) fn bind_loaded(&mut self, view: &VoxelView<'_>) {
        let Some(saved) = self.1.as_mut().filter(|s| s.passage.is_none()) else { return };
        if saved.solid_version.is_some_and(|version| version != view.solid_version) {
            self.1 = None;
        } else {
            saved.passage = view.passage_stamp();
            saved.solid_version = view.solid_cache_key().map(|(_, version)| version);
        }
    }
}

impl SavedWater {
    fn restore(&self, graph: Arc<RouteGraph>, view: &VoxelView<'_>) -> WaterField {
        let facts = |i: usize| u32::from((self.facts[i / 2] >> (4 * (i % 2))) & 7);
        let distances = |bit, reach| {
            let sources = (0..self.faces).filter(|&i| facts(i) & bit != 0);
            graph.distances_multi(sources, steps(self.params.4, reach, graph.voxel_m()))
        };
        let water = distances(WATER, self.params.2);
        let land = distances(WET_LAND, self.params.3);
        let nodes = (0..self.faces).map(|i| Node { water: water[i], land: land[i], facts: facts(i) }).collect();
        WaterField {
            graph_key: graph.stamp.as_ref().map_or(FieldKey::Unstamped, |s| FieldKey::Whole(s.version)),
            graph, nodes, terrain: view.solid_cache_key(), passage: view.passage_stamp(), params: self.params,
            read_through: self.read_through, period: self.period, film_at: self.film_at,
        }
    }
}

pub(crate) fn steps(detour: f64, reach: f64, voxel_m: f64) -> u32 {
    (detour.max(0.0) * reach.max(0.0) / voxel_m)
        .ceil()
        .min(f64::from(u16::MAX - 1)) as u32
}

fn due(now: u64, at: u64, seconds: f64) -> bool {
    now < at || now - at >= cubarium_voxel::ticks_at_least_one(seconds)
}

/// MAPS-SPREAD: the run of faces fauna tick `tick` re-reads, of `period`.
pub(crate) fn run_of_tick(tick: u64, period: u64) -> usize {
    (tick % period.max(1)) as usize
}

/// Run `run`'s faces, of `faces` cut into `period` runs: contiguous, in face order, sizes
/// differing by at most one.
pub(crate) fn run_faces(run: usize, faces: usize, period: u64) -> std::ops::Range<usize> {
    let p = period.max(1) as usize;
    run * faces / p..(run + 1) * faces / p
}

/// The runs owed on fauna tick `tick` when the runs through tick `through` were read: every
/// run whose tick lies in `(through, tick]`, each once, in tick order; `None` when that is
/// every run (a period or more passed, or the clock went back).
fn owed_runs(tick: u64, through: u64, period: u64) -> Option<Vec<usize>> {
    let p = period.max(1);
    if tick < through || tick - through >= p {
        return None;
    }
    Some((through + 1..=tick).map(|t| run_of_tick(t, p)).collect())
}

/// Above this share of the faces flipping in one read, the distances are searched whole: a
/// cost bound, never a different answer ([`redistance`] equals the whole search).
const WHOLE_SEARCH_SHARE: usize = 16;

/// **The bounded distance field after some faces' source facts flipped** (MAPS-SPREAD).
/// `dist` holds [`RouteGraph::distances_multi`] of the sources before; `flipped` lists every
/// face whose `is_source` answer changed (each once, any order). Afterwards `dist` holds
/// `distances_multi` of the sources `is_source` names now, element for element. Returns how
/// many nodes' distances were searched again (a work count).
///
/// The removed sources go first: the nodes whose every shortest route led to one of them
/// are found layer by layer (a node at distance `d + 1` is lost when none of its neighbours
/// at `d` is kept), cleared, and searched again from their kept neighbours in order of
/// distance. The added sources then search outward, lowering what they reach. Both are
/// shortest-route searches over the same reciprocal unit edges as the whole search, so the
/// distances are the whole search's (the shortest route length to a source is unique).
fn redistance(graph: &RouteGraph, dist: &mut [u16], is_source: impl Fn(usize) -> bool, flipped: &[usize], max_steps: u32) -> usize {
    redistance_in(graph, &mut Plain(dist, is_source), flipped, max_steps)
}

/// FAUNA-TRIM: what [`redistance_in`] reads and writes: one kind's distance by node, and
/// whether a node is that kind's source now.
trait Field {
    fn get(&self, i: usize) -> u16;
    fn set(&mut self, i: usize, d: u16);
    fn source(&self, i: usize) -> bool;
}

/// Distances in a slice of their own, sources by a test ([`redistance`]).
struct Plain<'a, F>(&'a mut [u16], F);

impl<F: Fn(usize) -> bool> Field for Plain<'_, F> {
    fn get(&self, i: usize) -> u16 {
        self.0[i]
    }
    fn set(&mut self, i: usize, d: u16) {
        self.0[i] = d;
    }
    fn source(&self, i: usize) -> bool {
        (self.1)(i)
    }
}

/// FAUNA-TRIM: one kind's distances where the field keeps them, in its nodes, with the
/// nodes' facts as the sources: a sparse update touches only the nodes it visits, instead
/// of copying every node's distance out and back.
struct InNodes<'a> {
    nodes: &'a mut [Node],
    bit: u32,
}

impl Field for InNodes<'_> {
    fn get(&self, i: usize) -> u16 {
        if self.bit == WET_LAND { self.nodes[i].land } else { self.nodes[i].water }
    }
    fn set(&mut self, i: usize, d: u16) {
        if self.bit == WET_LAND {
            self.nodes[i].land = d;
        } else {
            self.nodes[i].water = d;
        }
    }
    fn source(&self, i: usize) -> bool {
        self.nodes[i].facts & self.bit != 0
    }
}

/// [`redistance`] over any [`Field`].
fn redistance_in(graph: &RouteGraph, dist: &mut impl Field, flipped: &[usize], max_steps: u32) -> usize {
    let limit = max_steps.min(u32::from(u16::MAX - 1));
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    for &i in flipped {
        if !graph.is_node(i) {
            continue;
        }
        if dist.source(i) {
            added.push(i);
        } else if dist.get(i) == 0 {
            removed.push(i);
        }
    }
    let mut work = 0;
    if !removed.is_empty() {
        // FAUNA-TRIM: the lost nodes as a set, not a flag for every node.
        let mut lost: rustc_hash::FxHashSet<usize> = rustc_hash::FxHashSet::default();
        let mut all = Vec::new();
        let mut layer = removed;
        for &i in &layer {
            lost.insert(i);
        }
        while !layer.is_empty() {
            all.extend_from_slice(&layer);
            let mut next = Vec::new();
            for &i in &layer {
                let d = dist.get(i);
                if u32::from(d) >= limit {
                    continue;
                }
                for j in graph.row(i) {
                    if lost.contains(&j) || dist.get(j) != d + 1 {
                        continue;
                    }
                    if !graph.row(j).any(|k| dist.get(k) == d && !lost.contains(&k)) {
                        lost.insert(j);
                        next.push(j);
                    }
                }
            }
            layer = next;
        }
        for &i in &all {
            dist.set(i, u16::MAX);
        }
        // Each lost node's best through a kept neighbour, then a search in distance order
        // that merges those starts with the nodes it reaches.
        let mut starts: Vec<(u16, usize)> = Vec::new();
        for &i in &all {
            let best = graph.row(i).filter(|&k| dist.get(k) != u16::MAX && u32::from(dist.get(k)) < limit).map(|k| dist.get(k) + 1).min();
            if let Some(b) = best {
                dist.set(i, b);
                starts.push((b, i));
            }
        }
        starts.sort_unstable();
        let (mut queue, mut head, mut next_start) = (Vec::new(), 0usize, 0usize);
        loop {
            let i = match (starts.get(next_start), queue.get(head)) {
                (Some(&(d, s)), Some(&q)) => {
                    if d <= dist.get(q) {
                        next_start += 1;
                        if dist.get(s) != d {
                            continue;
                        }
                        s
                    } else {
                        head += 1;
                        q
                    }
                }
                (Some(&(d, s)), None) => {
                    next_start += 1;
                    if dist.get(s) != d {
                        continue;
                    }
                    s
                }
                (None, Some(&q)) => {
                    head += 1;
                    q
                }
                (None, None) => break,
            };
            let d = dist.get(i);
            if u32::from(d) >= limit {
                continue;
            }
            for j in graph.row(i) {
                if dist.get(j) > d + 1 {
                    dist.set(j, d + 1);
                    queue.push(j);
                }
            }
        }
        work += all.len();
    }
    let mut queue: Vec<usize> = Vec::with_capacity(added.len());
    for &i in &added {
        if dist.get(i) != 0 {
            dist.set(i, 0);
            queue.push(i);
        }
    }
    let mut head = 0;
    while let Some(&i) = queue.get(head) {
        head += 1;
        let d = dist.get(i);
        if u32::from(d) >= limit {
            continue;
        }
        for j in graph.row(i) {
            if dist.get(j) > d + 1 {
                dist.set(j, d + 1);
                queue.push(j);
            }
        }
    }
    work + queue.len()
}

/// One face's water and soil facts (the film bit kept).
fn water_facts(view: &VoxelView<'_>, s: Site, facts: u32, margin_m: f64, moisture_min: f64) -> u32 {
    let water = crate::body::water_within(view, i64::from(s.x), s.y, s.z, margin_m);
    let land = !water && crate::body::ground_moisture(view, i64::from(s.x), s.y, s.z) >= moisture_min;
    (facts & EDIBLE)
        | if water {
            WATER
        } else if land {
            WET_LAND
        } else {
            0
        }
}

pub(crate) fn warm(fauna: &mut FaunaCore, view: &VoxelView<'_>, fv: &FloraView<'_>) {
    if !fauna.config.maps.water_fields {
        fauna.maps.water = WaterFields::default();
        return;
    }
    let phys = *fauna.config.founder(Founder::RippleSnail);
    let Some(am) = phys.amphibious.filter(|am| am.on_land) else {
        return;
    };
    let graph = fauna.routes(view, Founder::RippleSnail);
    let tick = fauna.tick;
    let cfg = fauna.config.maps;
    let period = cubarium_voxel::ticks_at_least_one(fauna.config.teachers.route_water_every_s.min(1.0));
    let params = (
        phys.water_margin_m,
        am.step_moisture_min,
        am.water_search_m,
        am.roam_search_m,
        fauna.config.teachers.route_detour,
    );
    // A matched checkpoint resumes its owed runs. A solidity or config edit
    // since the last warm invalidates the held map just as it does in memory.
    fauna.maps.water.bind_loaded(view);
    if let Some(saved) = fauna.maps.water.1.take() {
        if saved.passage.as_ref().is_none_or(|stamp| stamp.current())
            && saved.params == params && saved.period == period && saved.faces == graph.faces.len()
        {
            fauna.maps.water.0 = Some(Arc::new(saved.restore(graph.clone(), view)));
        }
    }
    let reset = fauna.maps.water.0.as_ref().is_none_or(|f| {
        !f.on_graph(&graph) || f.terrain != view.solid_cache_key() || f.params != params || f.period != period
    });
    // M3 may stagger other lineages; our resource facts never wait for that resolve.
    // MAPS-SPREAD: the runs whose ticks passed since the last read; `None` is every face.
    let owed = if reset {
        None
    } else {
        let f = fauna.maps.water.0.as_ref().expect("not a reset");
        owed_runs(tick, f.read_through, period)
    };
    let water_due = owed.as_ref().is_none_or(|runs| !runs.is_empty());
    let film_due = reset
        || fauna
            .maps
            .water
            .0
            .as_ref()
            .is_some_and(|f| due(tick, f.film_at, cfg.water_film_every_s));
    if !water_due && !film_due {
        return;
    }
    if reset {
        fauna.maps.water.0 = Some(Arc::new(WaterField {
            graph_key: graph
                .stamp
                .as_ref()
                .map_or(FieldKey::Unstamped, |s| FieldKey::Whole(s.version)),
            nodes: vec![Node::default(); graph.faces.len()],
            graph,
            terrain: view.solid_cache_key(),
            passage: view.passage_stamp(),
            read_through: tick,
            period,
            film_at: tick,
            params,
        }));
    }
    let field = Arc::make_mut(fauna.maps.water.0.as_mut().expect("initialized above"));
    let graph = &field.graph;
    let threads = fauna.pool_threads.max(1);
    let n = field.nodes.len();
    // The face ranges this warm re-reads the water facts of: the owed runs, or every face.
    let ranges: Vec<std::ops::Range<usize>> = match (&owed, water_due) {
        (_, false) => Vec::new(),
        (None, true) => vec![0..n],
        (Some(runs), true) => runs.iter().map(|&r| run_faces(r, n, period)).collect(),
    };
    let was: Vec<u32> = ranges.iter().flat_map(|r| field.nodes[r.clone()].iter().map(|n| n.facts)).collect();
    // The reads, split over the workers: each job a disjoint slice of nodes.
    let (margin, moisture) = (phys.water_margin_m, am.step_moisture_min);
    if film_due {
        // The film: every face, its own timer. With the water due on every face, one pass.
        let whole = ranges.len() == 1 && ranges[0] == (0..n);
        let chunk = n.div_ceil(threads).max(1);
        let jobs: Vec<crate::par::Job<'_, ()>> = field
            .nodes
            .chunks_mut(chunk)
            .enumerate()
            .map(|(k, nodes)| -> crate::par::Job<'_, ()> {
                Box::new(move || {
                    for (offset, node) in nodes.iter_mut().enumerate() {
                        let s = graph.faces[k * chunk + offset];
                        if whole {
                            node.facts = water_facts(view, s, node.facts, margin, moisture);
                        }
                        let edible = fv.edible_film_at(s) > 0.0;
                        node.facts = (node.facts & !EDIBLE) | if edible { EDIBLE } else { 0 };
                    }
                })
            })
            .collect();
        crate::par::run(threads, jobs);
        if !whole {
            read_ranges(&mut field.nodes, graph, &ranges, threads, view, margin, moisture);
        }
    } else {
        read_ranges(&mut field.nodes, graph, &ranges, threads, view, margin, moisture);
    }
    let read: usize = ranges.iter().map(|r| r.len()).sum();
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add(cubarium_voxel::profile::Count::WaterMapFaces, read as u64);
    if water_due {
        let flips = |bit: u32| -> Vec<usize> {
            let mut out = Vec::new();
            let mut k = 0;
            for r in &ranges {
                for i in r.clone() {
                    if (was[k] ^ field.nodes[i].facts) & bit != 0 {
                        out.push(i);
                    }
                    k += 1;
                }
            }
            out
        };
        let (water_flips, land_flips) = (flips(WATER), flips(WET_LAND));
        let water_steps = steps(params.4, am.water_search_m, graph.voxel_m());
        let land_steps = steps(params.4, am.roam_search_m, graph.voxel_m());
        // A kind none of whose faces flipped keeps its distances; one that did is searched
        // again from its flips, or whole after a reset or when many flipped.
        let whole = |flipped: &[usize]| reset || flipped.len() * WHOLE_SEARCH_SHARE > n.max(1);
        let kinds = [(WATER, &water_flips, water_steps, whole(&water_flips)), (WET_LAND, &land_flips, land_steps, whole(&land_flips))];
        // The whole searches on the workers, from the facts.
        let nodes = &field.nodes;
        let sources = move |bit: u32| nodes.iter().enumerate().filter_map(move |(i, n)| (n.facts & bit != 0).then_some(i));
        let jobs: Vec<crate::par::Job<'_, Option<Vec<u16>>>> = kinds
            .iter()
            .map(|&(bit, _, max_steps, whole)| -> crate::par::Job<'_, Option<Vec<u16>>> {
                Box::new(move || whole.then(|| graph.distances_multi(sources(bit), max_steps)))
            })
            .collect();
        let mut searched = 0;
        for ((bit, ..), d) in kinds.iter().zip(crate::par::run(threads, jobs)) {
            let Some(d) = d else { continue };
            searched += n;
            for (node, d) in field.nodes.iter_mut().zip(d) {
                if *bit == WET_LAND {
                    node.land = d;
                } else {
                    node.water = d;
                }
            }
        }
        // FAUNA-TRIM: a few flipped faces update their kind's distances where the nodes hold
        // them, touching only the nodes the update visits.
        for &(bit, flipped, max_steps, whole) in &kinds {
            if whole || flipped.is_empty() {
                continue;
            }
            if crate::old_path(crate::Trim::Maps) {
                let old = |n: &Node| if bit == WET_LAND { n.land } else { n.water };
                let mut d: Vec<u16> = field.nodes.iter().map(old).collect();
                let nodes = &field.nodes;
                searched += redistance(graph, &mut d, |i| nodes[i].facts & bit != 0, flipped, max_steps);
                for (n, d) in field.nodes.iter_mut().zip(d) {
                    if bit == WET_LAND {
                        n.land = d;
                    } else {
                        n.water = d;
                    }
                }
            } else {
                searched += redistance_in(graph, &mut InNodes { nodes: &mut field.nodes, bit }, flipped, max_steps);
            }
            debug_assert!(
                field.nodes.iter().map(|n| if bit == WET_LAND { n.land } else { n.water }).collect::<Vec<u16>>()
                    == graph.distances_multi(field.nodes.iter().enumerate().filter_map(|(i, n)| (n.facts & bit != 0).then_some(i)), max_steps),
                "MAPS-SPREAD: the distances updated from the flipped faces differ from a whole search"
            );
        }
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::add(cubarium_voxel::profile::Count::WaterMapSearched, searched as u64);
        #[cfg(feature = "profile")]
        {
            // Fine clocks only: the faces flipped, and the distance entries copied out and
            // back (the replaced sparse path's two copies of every node, per kind updated).
            let sparse = kinds.iter().filter(|k| !k.3 && !k.1.is_empty()).count();
            cubarium_voxel::profile::spot::count("maps.water.flipped", (water_flips.len() + land_flips.len()) as u64);
            cubarium_voxel::profile::spot::count("maps.water.sparse_updates", sparse as u64);
            cubarium_voxel::profile::spot::count("maps.water.sparse_visited", searched.saturating_sub(n * kinds.iter().filter(|k| k.3).count()) as u64);
        }
        let _ = searched;
        field.read_through = tick;
    }
    let _ = read;
    if film_due {
        field.film_at = tick;
    }
}

/// The water facts of the faces in `ranges`, split over up to `threads` jobs of about equal
/// size (each a disjoint slice of nodes).
fn read_ranges(nodes: &mut [Node], graph: &RouteGraph, ranges: &[std::ops::Range<usize>], threads: usize, view: &VoxelView<'_>, margin: f64, moisture: f64) {
    let total: usize = ranges.iter().map(|r| r.len()).sum();
    if total == 0 {
        return;
    }
    let chunk = total.div_ceil(threads).max(1);
    // Cut every range into slices of at most `chunk` faces, in order, without overlap.
    let mut slices: Vec<(usize, &mut [Node])> = Vec::new();
    let mut sorted: Vec<std::ops::Range<usize>> = ranges.to_vec();
    sorted.sort_by_key(|r| r.start);
    let mut rest: &mut [Node] = nodes;
    let mut base = 0;
    for r in sorted {
        if r.is_empty() {
            continue;
        }
        let (_, tail) = std::mem::take(&mut rest).split_at_mut(r.start - base);
        let (mut mine, tail) = tail.split_at_mut(r.len());
        rest = tail;
        base = r.end;
        let mut start = r.start;
        while !mine.is_empty() {
            let take = chunk.min(mine.len());
            let (head, tail) = std::mem::take(&mut mine).split_at_mut(take);
            slices.push((start, head));
            start += take;
            mine = tail;
        }
    }
    let jobs: Vec<crate::par::Job<'_, ()>> = slices
        .into_iter()
        .map(|(start, slice)| -> crate::par::Job<'_, ()> {
            Box::new(move || {
                for (offset, node) in slice.iter_mut().enumerate() {
                    node.facts = water_facts(view, graph.faces[start + offset], node.facts, margin, moisture);
                }
            })
        })
        .collect();
    crate::par::run(threads, jobs);
}

impl Clone for WaterField {
    fn clone(&self) -> Self {
        Self {
            graph: self.graph.clone(),
            graph_key: self.graph_key.clone(),
            nodes: self.nodes.clone(),
            terrain: self.terrain,
            passage: self.passage.clone(),
            read_through: self.read_through,
            period: self.period,
            film_at: self.film_at,
            params: self.params,
        }
    }
}

impl WaterField {
    /// All nodes are potential sources, so every route chunk participates. A
    /// whole-graph route_ver key invalidates on any changed chunk or renumbering.
    pub(crate) fn on_graph(&self, graph: &Arc<RouteGraph>) -> bool {
        matches!(
            route_ver::check(&self.graph_key, &self.graph, graph),
            Answer::Same | Answer::Kept
        )
    }

    pub(crate) fn current(&self, view: &VoxelView<'_>) -> bool {
        self.terrain.is_some() && self.terrain == view.solid_cache_key()
    }

    /// Highest cached support no higher than the scan's ceiling. Same column order as
    /// the old scan; unreachable faces never become walking targets.
    pub(crate) fn film_face(&self, x: u32, z: u32, top: u32) -> Option<Site> {
        let i = self.graph.highest_node_in(x, z, top)?;
        (self.nodes[i].facts & (WET_LAND | EDIBLE) == (WET_LAND | EDIBLE))
            .then_some(self.graph.faces[i])
    }

    fn distance(&self, i: usize, land: bool) -> u16 {
        if land {
            self.nodes[i].land
        } else {
            self.nodes[i].water
        }
    }

    /// Only a body's own shunned goal needs another bounded search. Ordinary
    /// decisions read the shared descent without a search or a world scan.
    pub(crate) fn path_avoiding(
        &self,
        from: usize,
        land: bool,
        max_steps: u32,
        shunned: &[u64],
    ) -> Option<Vec<usize>> {
        let path = self.path(from, land, max_steps)?;
        let key = |i: usize| FaunaCore::walk_key_face(self.graph.faces[i]);
        if !shunned.contains(&key(*path.last()?)) {
            return Some(path);
        }
        let distances = self.graph.distances(from, max_steps);
        let source = if land { WET_LAND } else { WATER };
        let goal = distances
            .iter()
            .filter(|(i, _)| self.nodes[**i].facts & source != 0 && !shunned.contains(&key(**i)))
            .min_by_key(|(i, d)| (**d, self.graph.node_key(**i)))
            .map(|(&i, _)| i)?;
        self.graph.path(from, goal, max_steps)
    }

    /// **The oracle's walk length** (ORACLE-CHECK): the steps from `from` to the nearest face
    /// this field holds as water (or wet bank) and `shunned` does not hold, searched from
    /// `from` alone, as if there were no field; `None` when none lies within `max_steps`.
    /// [`WaterField::path_avoiding`]'s walk must be this long. The facts are the field's own:
    /// how old they may be is its timer's business, not the walk's.
    #[cfg(feature = "profile")]
    pub(crate) fn rebuilt_steps(&self, from: usize, land: bool, max_steps: u32, shunned: &[u64]) -> Option<u32> {
        let source = if land { WET_LAND } else { WATER };
        self.graph
            .distances(from, max_steps)
            .into_iter()
            .filter(|&(i, _)| {
                self.nodes[i].facts & source != 0
                    && !shunned.contains(&FaunaCore::walk_key_face(self.graph.faces[i]))
            })
            .map(|(_, d)| d)
            .min()
    }

    /// Follow steepest descent on CSR rows, with the graph's stable node-key tie break.
    /// The source face remains the body's walk/shun key, even as its next hop changes.
    pub(crate) fn path(&self, from: usize, land: bool, max_steps: u32) -> Option<Vec<usize>> {
        let d = self.distance(from, land);
        if d == u16::MAX || u32::from(d) > max_steps {
            return None;
        }
        let mut path = vec![from];
        let mut i = from;
        while self.distance(i, land) > 0 {
            i = self
                .graph
                .neighbours(i)
                .filter(|&j| self.distance(j, land).checked_add(1) == Some(self.distance(i, land)))
                .min_by_key(|&j| self.graph.node_key(j))?;
            path.push(i);
        }
        Some(path)
    }
}

#[cfg(test)]
#[path = "water_schedule_indep_tests.rs"]
mod schedule_indep_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_voxel::{Command as Edit, Config, Material, Topology, World};

    fn floor(topology: Topology) -> World {
        let mut w = World::empty(Config {
            width: 8,
            depth: 8,
            height: 12,
            voxel_m: 0.25,
            topology,
            ..Config::default()
        });
        for x in 0..8 {
            for z in 0..8 {
                w.apply(Edit::SetMaterial {
                    x,
                    y: 1,
                    z,
                    material: Material::Soil,
                });
            }
        }
        w
    }

    fn graph(w: &World) -> RouteGraph {
        let mut c = crate::FaunaConfig::default();
        let p = &mut c.founders[Founder::RippleSnail.index()];
        p.adult_length_m = 0.1;
        p.adult_width_m = 0.1;
        p.adult_height_m = 0.1;
        c.walking_graph(&w.view(), c.founder(Founder::RippleSnail))
    }

    #[test]
    fn water_fields_multi_bfs_matches_each_node_on_seams_walls_doors_and_stacks() {
        let mut cases = vec![floor(Topology::Torus), floor(Topology::Ring)];
        let mut wall = floor(Topology::Torus);
        for z in 0..8 {
            for y in 2..8 {
                if z != 4 {
                    wall.apply(Edit::SetMaterial {
                        x: 3,
                        y,
                        z,
                        material: Material::Rock,
                    });
                }
            }
        }
        cases.push(wall);
        let mut stack = floor(Topology::Torus);
        for x in 1..7 {
            for z in 1..7 {
                stack.apply(Edit::SetMaterial {
                    x,
                    y: 5,
                    z,
                    material: Material::Rock,
                });
            }
        }
        cases.push(stack);
        let mut checked = 0;
        for w in cases {
            let g = graph(&w);
            let sources: Vec<_> = g
                .faces
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    ((s.x == 0 && s.z == 0) || (s.x == 6 && s.z == 6)).then_some(i)
                })
                .collect();
            assert!(!sources.is_empty());
            for bound in [0, 3, 12] {
                let d = g.distances_multi(
                    sources.iter().copied().chain(sources.iter().copied()),
                    bound,
                );
                for i in 0..g.faces.len() {
                    let old = g.distances(i, bound);
                    let expected = sources.iter().filter_map(|j| old.get(j)).min().copied();
                    assert_eq!(
                        (d[i] != u16::MAX).then_some(u32::from(d[i])),
                        expected,
                        "node {:?}, bound {bound}",
                        g.faces[i]
                    );
                    checked += 1;
                }
            }
            assert!(g.distances_multi([], 12).iter().all(|&d| d == u16::MAX));
        }
        eprintln!("water_fields BFS node/bound comparisons={checked}");
    }

    #[test]
    fn water_fields_snail_chooses_pond_by_walk_around_a_ridge() {
        let mut w = crate::reflex_test_support::flat(Topology::Torus);
        for z in 5..21 {
            for y in 3..9 {
                w.apply(Edit::SetMaterial {
                    x: 12,
                    y,
                    z,
                    material: Material::Rock,
                });
            }
        }
        let close = Site { x: 13, y: 2, z: 12 };
        let soon = Site { x: 6, y: 2, z: 12 };
        for s in [close, soon] {
            w.apply(Edit::AddWater {
                x: i64::from(s.x),
                y: s.y + 1,
                z: s.z,
                volume_m3: w.config().voxel_volume(),
            });
        }
        let flora = crate::reflex_test_support::plants();
        let mut f = crate::reflex_test_support::snail(&w, 10, 12);
        let id = f.animals()[0].id;
        f.body_mut(id).mobility.ashore = true;
        let mut cfg = (*f.config).clone();
        cfg.maps.water_fields = false;
        // A walking fixture: this ridge exceeds a step, with no wall-climb shortcut.
        let phys = &mut cfg.founders[Founder::RippleSnail.index()];
        phys.step_up_m = 0.25;
        phys.step_down_m = 0.25;
        phys.climbs_walls = false;
        f.config = Arc::new(cfg.clone());
        let old = f.lane(|f| crate::step::to_water(f, 0, &w.view(), &flora.view()));
        assert_eq!(old.unwrap().1, Some(FaunaCore::walk_key_face(close)));
        cfg.maps.water_fields = true;
        f.config = Arc::new(cfg);
        warm(&mut f, &w.view(), &flora.view());
        let field = f.maps.water.0.as_ref().unwrap();
        let from = field.graph.face(f.animals()[0].site).unwrap();
        let path = field.path(from, false, u32::MAX).unwrap();
        assert_eq!(field.graph.faces[*path.last().unwrap()], soon);
        let old_dist = field.graph.distances(from, u32::MAX)[&field.graph.face(close).unwrap()];
        assert!((path.len() - 1) < old_dist as usize);
        let new = f.lane(|f| crate::step::to_water(f, 0, &w.view(), &flora.view()));
        assert_eq!(new.unwrap().1, Some(FaunaCore::walk_key_face(soon)));
        eprintln!(
            "water_fields ridge old_steps={old_dist} new_steps={}",
            path.len() - 1
        );
    }

    /// ORACLE-CHECK: the field's walk from every node is as long as a search from that node
    /// alone to the nearest water it holds, with and without that water's face shunned.
    #[cfg(feature = "profile")]
    #[test]
    fn water_fields_walk_is_as_long_as_a_search_from_the_body_alone() {
        let mut w = crate::reflex_test_support::flat(Topology::Torus);
        for z in 5..21 {
            for y in 3..9 {
                w.apply(Edit::SetMaterial { x: 12, y, z, material: Material::Rock });
            }
        }
        for s in [Site { x: 13, y: 2, z: 12 }, Site { x: 6, y: 2, z: 12 }, Site { x: 20, y: 2, z: 3 }] {
            w.apply(Edit::AddWater { x: i64::from(s.x), y: s.y + 1, z: s.z, volume_m3: w.config().voxel_volume() });
        }
        let flora = crate::reflex_test_support::plants();
        let mut f = crate::reflex_test_support::snail(&w, 10, 12);
        let mut cfg = (*f.config).clone();
        cfg.maps.water_fields = true;
        f.config = Arc::new(cfg);
        warm(&mut f, &w.view(), &flora.view());
        let field = f.maps.water.0.as_ref().unwrap();
        let (mut walks, mut shunned_walks) = (0, 0);
        for bound in [4, 12, 40] {
            for from in 0..field.graph.faces.len() {
                let path = field.path_avoiding(from, false, bound, &[]);
                let steps = path.as_ref().map(|p| (p.len() - 1) as u32);
                assert_eq!(field.rebuilt_steps(from, false, bound, &[]), steps, "node {from}, bound {bound}");
                walks += usize::from(steps.is_some());
                let Some(goal) = path.and_then(|p| p.last().copied()).filter(|&g| g != from) else { continue };
                let shun = [FaunaCore::walk_key_face(field.graph.faces[goal])];
                let other = field.path_avoiding(from, false, bound, &shun).map(|p| (p.len() - 1) as u32);
                assert_eq!(field.rebuilt_steps(from, false, bound, &shun), other, "node {from}, bound {bound}, goal shunned");
                shunned_walks += usize::from(other.is_some());
            }
        }
        assert!(walks > 50 && shunned_walks > 10, "fixture: walks {walks}, with a shunned goal {shunned_walks}");
    }

    #[test]
    fn water_fields_parallel_build_and_descent_match_serial() {
        let mut w = crate::reflex_test_support::flat(Topology::Torus);
        let flora = crate::reflex_test_support::plants();
        w.apply(Edit::AddWater {
            x: 14,
            y: 3,
            z: 12,
            volume_m3: w.config().voxel_volume(),
        });
        let mut a = crate::reflex_test_support::snail(&w, 10, 12);
        let mut b = crate::snapshot::decode(&crate::snapshot::encode(&a)).unwrap();
        a.pool_threads = 1;
        b.pool_threads = 2;
        warm(&mut a, &w.view(), &flora.view());
        warm(&mut b, &w.view(), &flora.view());
        let (a, b) = (
            a.maps.water.0.as_ref().unwrap(),
            b.maps.water.0.as_ref().unwrap(),
        );
        assert_eq!(a.graph.faces, b.graph.faces);
        assert_eq!(a.nodes, b.nodes);
        for i in 0..a.nodes.len() {
            assert_eq!(a.path(i, false, 30), b.path(i, false, 30));
            assert_eq!(a.path(i, true, 30), b.path(i, true, 30));
        }
        assert_eq!(std::mem::size_of::<Node>(), 8);
    }

    #[test]
    fn water_fields_refresh_water_within_one_second_and_film_on_its_own_timer() {
        let mut w = crate::reflex_test_support::flat(Topology::Torus);
        let mut flora = crate::reflex_test_support::plants();
        let mut f = crate::reflex_test_support::snail(&w, 10, 12);
        let mut cfg = (*f.config).clone();
        cfg.maps.water_film_every_s = 0.4;
        // A long M3 timer cannot make M5 water facts older than one second.
        cfg.teachers.route_water_every_s = 5.0;
        f.config = Arc::new(cfg);
        warm(&mut f, &w.view(), &flora.view());
        let at = f.maps.water.0.clone().unwrap();
        let s = Site { x: 14, y: 2, z: 12 };
        w.apply(Edit::AddWater {
            x: i64::from(s.x),
            y: s.y + 1,
            z: s.z,
            volume_m3: w.config().voxel_volume(),
        });
        let period = cubarium_voxel::ticks_at_least_one(1.0);
        // MAPS-SPREAD: the flooded face is read on its own run's tick of the period, not on
        // the period's last tick with every other face.
        let i = at.graph.face(s).unwrap();
        let n = at.nodes.len();
        let run = (0..period as usize).find(|&r| run_faces(r, n, period).contains(&i)).unwrap();
        let read_on = if run == 0 { period } else { run as u64 };
        for tick in 1..=period {
            f.tick = tick;
            warm(&mut f, &w.view(), &flora.view());
            let now = f.maps.water.0.as_ref().unwrap();
            assert_eq!(now.read_through, tick, "every tick reads its run");
            assert_eq!(now.nodes[i].facts & WATER != 0, tick >= read_on, "tick {tick}: the face's run is read on tick {read_on}");
        }
        let now = f.maps.water.0.as_ref().unwrap();
        assert_eq!(now.nodes[i].water, 0, "flood reached the field");
        assert_eq!(now.nodes[i].facts & WATER, WATER);
        assert_eq!(at.nodes[i].facts & WATER, 0);
        let film_period = cubarium_voxel::ticks_at_least_one(f.config.maps.water_film_every_s);
        assert_eq!(now.film_at, period / film_period * film_period);
        crate::reflex_test_support::seed_land_film(&mut w, &mut flora);
        // Film changed without any plant step or crown generation change.
        let next = (period / film_period + 1) * film_period;
        f.tick = next;
        warm(&mut f, &w.view(), &flora.view());
        let now = f.maps.water.0.as_ref().unwrap();
        assert_eq!(now.film_at, next);
        assert!(now.nodes.iter().any(|n| n.facts & EDIBLE != 0));
        let was = now.clone();
        w.apply(Edit::SetMaterial {
            x: 18,
            y: 3,
            z: 12,
            material: Material::Rock,
        });
        warm(&mut f, &w.view(), &flora.view());
        assert!(
            !Arc::ptr_eq(&was, f.maps.water.0.as_ref().unwrap()),
            "terrain invalidates immediately"
        );
        assert!(!was.current(&w.view()));
    }

    /// A small deterministic generator for the flip tests.
    fn next(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    /// **MAPS-SPREAD: the distances updated from the flipped faces are a whole search's.**
    /// On the floor graphs of the search test (seams, a wall with a door, a stacked floor),
    /// random source sets change by a few faces at a time, by many, by removals only and by
    /// additions only, at bounds 0, 1, 3, 12 and unbounded; after every change the updated
    /// field equals `distances_multi` of the new sources, element for element.
    #[test]
    fn water_fields_distances_updated_from_flips_equal_a_whole_search() {
        let mut cases = vec![floor(Topology::Torus), floor(Topology::Ring)];
        let mut wall = floor(Topology::Torus);
        for z in 0..8 {
            for y in 2..8 {
                if z != 4 {
                    wall.apply(Edit::SetMaterial { x: 3, y, z, material: Material::Rock });
                }
            }
        }
        cases.push(wall);
        let mut stack = floor(Topology::Torus);
        for x in 1..7 {
            for z in 1..7 {
                stack.apply(Edit::SetMaterial { x, y: 5, z, material: Material::Rock });
            }
        }
        cases.push(stack);
        let mut rng = 0x9e37_79b9_7f4a_7c15u64;
        let mut checked = 0;
        for w in cases {
            let g = graph(&w);
            let n = g.faces.len();
            for bound in [0, 1, 3, 12, u32::MAX] {
                let mut on: Vec<bool> = (0..n).map(|_| next(&mut rng) % 5 == 0).collect();
                let sources = |on: &[bool]| on.iter().enumerate().filter_map(|(i, &s)| s.then_some(i)).collect::<Vec<_>>();
                let mut dist = g.distances_multi(sources(&on), bound);
                for round in 0..60 {
                    // A few faces, many, removals only, additions only, by turns.
                    let count = match round % 4 {
                        0 => 1 + (next(&mut rng) % 3) as usize,
                        1 => n / 3,
                        _ => 1 + (next(&mut rng) % 6) as usize,
                    };
                    let mut flipped = Vec::new();
                    for _ in 0..count {
                        let i = (next(&mut rng) % n as u64) as usize;
                        let want = match round % 4 {
                            2 => false,
                            3 => true,
                            _ => !on[i],
                        };
                        if on[i] != want && !flipped.contains(&i) {
                            on[i] = want;
                            flipped.push(i);
                        }
                    }
                    redistance(&g, &mut dist, |i| on[i], &flipped, bound);
                    assert_eq!(dist, g.distances_multi(sources(&on), bound), "bound {bound}, round {round}, flipped {flipped:?}");
                    checked += 1;
                }
            }
        }
        eprintln!("water_fields flip rounds checked={checked}");
    }

    /// The field a whole re-read gives now: a copy of the layer with no map, warmed.
    fn fresh(f: &crate::Fauna, w: &World, flora: &cubarium_voxel_flora::Flora) -> Arc<WaterField> {
        let mut g = crate::snapshot::decode(&crate::snapshot::encode(f)).unwrap();
        g.tick = f.tick;
        g.maps.water = WaterFields::default();
        warm(&mut g, &w.view(), &flora.view());
        g.maps.water.0.clone().unwrap()
    }

    /// The distances the field's own facts give by a whole search.
    fn searched(field: &WaterField, f: &crate::Fauna) -> (Vec<u16>, Vec<u16>) {
        let phys = *f.config.founder(Founder::RippleSnail);
        let am = phys.amphibious.unwrap();
        let detour = f.config.teachers.route_detour;
        let of = |bit: u32| field.nodes.iter().enumerate().filter_map(move |(i, n)| (n.facts & bit != 0).then_some(i));
        (
            field.graph.distances_multi(of(WATER), steps(detour, am.water_search_m, field.graph.voxel_m())),
            field.graph.distances_multi(of(WET_LAND), steps(detour, am.roam_search_m, field.graph.voxel_m())),
        )
    }

    /// **MAPS-SPREAD: what an animal reads is a whole re-read's whenever nothing changed
    /// since each face's last read.** Ponds come and go on chosen ticks; on every tick the
    /// field's distances are the whole search of its facts, each face's facts are a whole
    /// re-read's once its run was read after the last change, and a period after the last
    /// change the whole field is a fresh build's. Ticks with no warm (no ripple-snail due)
    /// are caught up by the next warm; a gap of a period or more reads every face.
    #[test]
    fn water_fields_spread_reads_equal_a_whole_read_once_each_run_is_read() {
        let mut w = crate::reflex_test_support::flat(Topology::Torus);
        let flora = crate::reflex_test_support::plants();
        let mut f = crate::reflex_test_support::snail(&w, 10, 12);
        let mut cfg = (*f.config).clone();
        cfg.maps.water_film_every_s = 1e6;
        f.config = Arc::new(cfg);
        warm(&mut f, &w.view(), &flora.view());
        let period = cubarium_voxel::ticks_at_least_one(f.config.teachers.route_water_every_s.min(1.0));
        let n = f.maps.water.0.as_ref().unwrap().nodes.len();
        let cell = w.config().voxel_volume();
        let ponds = [Site { x: 14, y: 2, z: 12 }, Site { x: 3, y: 2, z: 20 }, Site { x: 22, y: 2, z: 5 }];
        // (tick, pond, flood or drain), and ticks with no warm.
        let events = [(3u64, 0usize, true), (3, 1, true), (9, 2, true), (17, 0, false), (30, 1, false)];
        let skipped = [12u64, 13, 14, 33];
        // The tick each face was last read on, and the tick the world last changed.
        let mut last_read = vec![0u64; n];
        let mut changed = 0;
        let mut through = 0;
        for tick in 1..=80u64 {
            for &(t, p, flood) in &events {
                if t == tick {
                    let s = ponds[p];
                    let (x, y, z) = (i64::from(s.x), s.y + 1, s.z);
                    if flood {
                        w.apply(Edit::AddWater { x, y, z, volume_m3: cell });
                    } else {
                        w.apply(Edit::RemoveWater { x, y, z, volume_m3: 2.0 * cell });
                    }
                    changed = tick;
                }
            }
            // The world changes before the tick's warm reads it, as a step's reads follow it.
            f.tick = tick;
            if skipped.contains(&tick) || (40..=62).contains(&tick) {
                continue;
            }
            warm(&mut f, &w.view(), &flora.view());
            let runs: Vec<usize> = if tick - through >= period { (0..period as usize).collect() } else { (through + 1..=tick).map(|t| run_of_tick(t, period)).collect() };
            for r in runs {
                for i in run_faces(r, n, period) {
                    last_read[i] = tick;
                }
            }
            through = tick;
            let field = f.maps.water.0.clone().unwrap();
            assert_eq!(field.read_through, tick);
            let whole = fresh(&f, &w, &flora);
            let (water, land) = searched(&field, &f);
            assert_eq!(field.nodes.iter().map(|n| n.water).collect::<Vec<_>>(), water, "tick {tick}: the water distances are the search of the facts");
            assert_eq!(field.nodes.iter().map(|n| n.land).collect::<Vec<_>>(), land, "tick {tick}: the bank distances are the search of the facts");
            for i in 0..n {
                if last_read[i] >= changed {
                    assert_eq!(field.nodes[i].facts, whole.nodes[i].facts, "tick {tick}: face {i} read on tick {} after the change on {changed}", last_read[i]);
                }
            }
            if last_read.iter().all(|&t| t >= changed) {
                assert_eq!(field.nodes, whole.nodes, "tick {tick}: every face read since the change on {changed}");
            }
        }
        assert!(changed > 0 && through == 80);
    }

    /// **A load in the middle of the period skips no face and reads none twice over.**
    ///
    /// LOAD-MAPS-TESTS (independent pass) brought this to the new law. It was written when the
    /// map was derived, unsaved state, and required the loaded layer's first warm to read every
    /// face. LOAD-MAPS saves the held facts and their read clock, because the law (a world saved
    /// and loaded steps as the world never saved) cannot hold otherwise: a full re-read sees a
    /// flood the unbroken map has not read yet. What it protected stays: no face skipped, none
    /// read twice over, the runs following the saved tick. So now: a save **holding** the map's
    /// facts loads them and reads only the runs owed (none, on its own tick), its map the
    /// unbroken layer's on every tick after; a save **without** them (an old save: no `maps`)
    /// reads every face on its first warm, as before, and then follows the tick.
    #[test]
    fn water_fields_a_load_mid_period_reads_only_the_runs_owed_and_an_old_save_reads_whole() {
        let mut w = crate::reflex_test_support::flat(Topology::Torus);
        let flora = crate::reflex_test_support::plants();
        let mut f = crate::reflex_test_support::snail(&w, 10, 12);
        warm(&mut f, &w.view(), &flora.view());
        let period = cubarium_voxel::ticks_at_least_one(f.config.teachers.route_water_every_s.min(1.0));
        for tick in 1..=period + 7 {
            f.tick = tick;
            warm(&mut f, &w.view(), &flora.view());
        }
        w.apply(Edit::AddWater { x: 14, y: 3, z: 12, volume_m3: w.config().voxel_volume() });
        let whole = fresh(&f, &w, &flora);
        let held = f.maps.water.0.clone().unwrap();
        assert!(held.nodes != whole.nodes, "fixture: the flood is a fact the held map has not read");

        // The save holding the facts.
        let mut g = crate::snapshot::decode(&crate::snapshot::encode(&f)).unwrap();
        assert_eq!(g.tick, f.tick, "the phase's clock is saved");
        assert!(g.maps.water.0.is_none() && g.maps.water.1.is_some(), "the save holds the facts, restored at the first warm");
        warm(&mut g, &w.view(), &flora.view());
        let loaded = g.maps.water.0.clone().unwrap();
        assert_eq!((loaded.read_through, loaded.film_at), (held.read_through, held.film_at), "the read clocks are the saved ones");
        assert!(loaded.nodes == held.nodes, "on the save's own tick no run is owed: the load reads none");

        // A save without them: the map an old save leaves (no `maps` key reads as the default;
        // main's own encoder before LOAD-EQUAL, `testdata/load-equal-old-animals.bin`, says so).
        let unz = |b: &[u8]| cubarium_voxel::savefile::decompress(b).expect("decompresses").into_owned();
        let main_old = crate::Fauna::load(&unz(include_bytes!("../testdata/load-equal-old-animals.bin"))).unwrap();
        assert!(main_old.maps.water.0.is_none() && main_old.maps.water.1.is_none(), "an old save holds no water facts");
        let mut old = crate::snapshot::decode(&crate::snapshot::encode(&f)).unwrap();
        old.maps.water = WaterFields::default();
        warm(&mut old, &w.view(), &flora.view());
        let first = old.maps.water.0.clone().unwrap();
        assert_eq!(first.read_through, old.tick);
        assert_eq!(first.nodes, whole.nodes, "an old save's first warm reads every face");

        for tick in period + 8..=3 * period {
            f.tick = tick;
            g.tick = tick;
            old.tick = tick;
            warm(&mut f, &w.view(), &flora.view());
            warm(&mut g, &w.view(), &flora.view());
            warm(&mut old, &w.view(), &flora.view());
            let (a, b) = (f.maps.water.0.as_ref().unwrap(), g.maps.water.0.as_ref().unwrap());
            assert_eq!(b.read_through, tick);
            assert!(a.nodes == b.nodes, "tick {tick}: the loaded map is the unbroken one");
            assert_eq!(old.maps.water.0.as_ref().unwrap().read_through, tick);
        }
        // A period after the load every map has read every face since the flood.
        assert_eq!(f.maps.water.0.as_ref().unwrap().nodes, old.maps.water.0.as_ref().unwrap().nodes);
        assert_eq!(f.maps.water.0.as_ref().unwrap().nodes, fresh(&f, &w, &flora).nodes);
    }
}

#[cfg(test)]
#[path = "water_trim_indep_tests.rs"]
mod water_trim_indep_tests;
