//! **Moving** (colony P1 §2.4; Astra 13, 19): the route epoch, approach faces, the capped field
//! cache and the counters.
//!
//! - **The epoch.** The boundary prepares each colonist lineage's walking graph once a tick,
//!   through the animal layer's own cache (`FaunaParam::ext_routes`), against the world the
//!   animals read, and hands the plans an immutable [`RouteEpoch`] keyed by `(world id, solid
//!   version)`. No epoch is `Blocked(RouteNotReady)`, never "unreachable".
//! - **Work sites, not cells.** A target (an item, a store, a dig cell, a column) resolves to an
//!   **approach face** — a graph node within reach of it, horizontally and in height — cached as a
//!   [`Site`] per epoch, never as a node index (which a rebuild renumbers).
//! - **Fields only for active destinations**, keyed by `(lineage, goal face)`, at most
//!   `route_fields_max`, the least recently used evicted first (ties by goal). A field is a
//!   breadth-first search out from the goal ([`RouteGraph::distances`]); a colonist steers by
//!   [`RouteGraph::pursue`] on it, the probes' straight steering kept for the last step.
//! - **When the solid version moves**, a lineage's approach faces and fields are dropped; a new
//!   graph with the same key (the water's wet mask) keeps them.
//!
//! The cache is derived state: never saved, rebuilt as the plans ask (a reload computes the same
//! fields from the same graph).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use bevy_ecs::prelude::Resource;
use cubarium_voxel::VoxelView;
use cubarium_voxel_fauna::{Actions, Animal, FaunaConfig, Founder, RouteGraph};
use cubarium_voxel_flora::Site;
use rustc_hash::FxHashMap;

use crate::designate::Blocked;

/// **A lineage's prepared graph for one boundary** (Astra 13).
#[derive(Clone)]
pub struct RouteEpoch {
    pub founder: Founder,
    /// `(world id, solid version)`; `None` for a view with no terrain key.
    pub key: Option<(u64, u64)>,
    pub graph: Arc<RouteGraph>,
}

/// What a goal is, for the approach and field caches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GoalKey {
    Column(u32, u32),
    Item(u64),
    Store(u64),
    Cell([u32; 3]),
    Site(Site),
    Animal(u64),
    Building(u64),
}

/// **Where a job travels**: its key, the point (metres `[x, y, z]`, `y` the height it is worked
/// at) and how near counts as there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Goal {
    pub key: GoalKey,
    pub at: [f64; 3],
    pub reach_m: f64,
}

/// The result of one tick's travel toward a goal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Travel {
    /// Within reach.
    Arrived,
    /// Hold these actions.
    Go(Actions),
    Blocked(Blocked),
}

/// **The route counters** (§2.4.5): the colonist graph's size and the field cache's, so the bound
/// is measured, not assumed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RouteCounters {
    /// The last prepared graph's nodes (support faces at every height), edges (each counted once)
    /// and bytes, for the colonist lineage (or the first lineage prepared).
    pub nodes: u64,
    pub edges: u64,
    pub graph_bytes: u64,
    /// Fields held now, and their bytes (entries × the map's entry size, rounded up).
    pub fields: u64,
    pub field_bytes: u64,
    /// Fields built, evicted, and epochs dropped for a moved solid version, this session.
    pub field_builds: u64,
    pub evictions: u64,
    pub invalidations: u64,
    /// Approach faces resolved this session.
    pub approaches: u64,
}

struct HaulDestination {
    source: Site,
    stores: Vec<(u64, [f64; 3])>,
    result: Result<u64, Blocked>,
}

struct Field {
    dist: FxHashMap<usize, u32>,
    used: u64,
}

/// Source searches are shared by assignment and spoil delivery, including failed dump
/// searches. Derived only: the graph epoch, source node, radius and eligible destinations
/// completely determine them. No tick, needs, stock room or refusal is cached here.
#[derive(Default)]
struct Searches {
    clock: u64,
    builds: u64,
    dump_searches: u64,
    fields: BTreeMap<(usize, usize, u32), (u64, Arc<FxHashMap<usize, u32>>)>,
    dumps: BTreeMap<(usize, Site), DumpSearch>,
}

struct DumpSearch {
    targets: Vec<([u32; 3], Site)>,
    result: Option<([u32; 3], Site)>,
    used: u64,
}

/// **The colony's route cache** (module note; session state).
#[derive(Resource, Default)]
pub struct RouteCache {
    epochs: BTreeMap<usize, RouteEpoch>,
    /// The lineages prepared this boundary.
    ready: std::collections::BTreeSet<usize>,
    approach: BTreeMap<(usize, GoalKey), (Goal, Option<Site>)>,
    haul_destinations: BTreeMap<(usize, u64), HaulDestination>,
    fields: BTreeMap<(usize, Site), Field>,
    clock: u64,
    searches: Mutex<Searches>,
    pub counters: RouteCounters,
}

/// The horizontal offset from `(x0, z0)` to `(x1, z1)` the shortest way round the world `wrap`
/// (x on every world, z on a torus too): [`WrapM::delta`], bit for bit the ring's old offset.
pub fn wrapped(x0: f64, z0: f64, x1: f64, z1: f64, wrap: cubarium_voxel::WrapM) -> (f64, f64) {
    wrap.delta((x0, z0), (x1, z1))
}

/// The actions that take `body` toward `to` (metres, `(x, z)`, x wrapping round the world `wrap`
/// round): turn toward it (a full turn at a quarter turn off or more) and walk at cruise × the
/// cosine of the heading error (none facing away), feed 0. `None` within `arrive_m`.
pub fn steer(body: &Animal, to: (f64, f64), arrive_m: f64, wrap: cubarium_voxel::WrapM) -> Option<Actions> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let p = body.pose;
    let (dx, dz) = wrapped(p.x, p.z, to.0, to.1, wrap);
    if dx.hypot(dz) <= arrive_m {
        return None;
    }
    // The heading is from +z toward +x, and a positive turn raises it.
    let err = (dx.atan2(dz) - p.heading_rad + PI).rem_euclid(TAU) - PI;
    Some(Actions { forward: err.cos().max(0.0), turn: (err / FRAC_PI_2).clamp(-1.0, 1.0), feed: 0.0 })
}

/// Whether `body` is within `reach_m` of `at`: horizontally (wrapped) and, in height, within
/// twice that of its base.
pub fn within(body: &Animal, at: [f64; 3], reach_m: f64, wrap: cubarium_voxel::WrapM) -> bool {
    let (dx, dz) = wrapped(body.pose.x, body.pose.z, at[0], at[2], wrap);
    dx.hypot(dz) <= reach_m && (body.pose.y_m - at[1]).abs() <= 2.0 * reach_m.max(0.25)
}

/// Node `body` stands on in `graph` (its own face, else the nearest its motor reaches).
pub fn node_of(graph: &RouteGraph, view: &VoxelView<'_>, config: &FaunaConfig, body: &Animal) -> Option<usize> {
    let f = body.founder?;
    let phys = config.founder(f);
    let b = phys.body_at(body.body);
    let v = view.config.voxel_m;
    let r = b.footprint_radius();
    let own = (r / v).ceil().max(1.0) as u32;
    graph
        .node_under(view, body.site, (body.pose.x, body.pose.z), r, b.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(&b), own)
        .or_else(|| graph.node_near(body.site, (body.pose.x, body.pose.z), own + 1))
}

impl RouteCache {
    /// **Lineage `epoch.founder`'s epoch for this boundary.** A moved key drops the lineage's
    /// approach faces and fields (counted); the same key keeps them, whatever the graph's water.
    pub fn set_epoch(&mut self, epoch: RouteEpoch) {
        let k = epoch.founder.index();
        let moved = self.epochs.get(&k).is_some_and(|e| e.key != epoch.key || epoch.key.is_none());
        if moved {
            self.approach.retain(|(f, _), _| *f != k);
            self.fields.retain(|(f, _), _| *f != k);
            self.haul_destinations.retain(|(f, _), _| *f != k);
            let searches = self.searches.get_mut().expect("source searches");
            searches.fields.retain(|(f, _, _), _| *f != k);
            searches.dumps.retain(|(f, _), _| *f != k);
            self.counters.invalidations += 1;
        }
        let fresh = !self.epochs.contains_key(&k) || moved;
        if fresh && (epoch.founder == Founder::Colonist || self.counters.nodes == 0) {
            let g = &epoch.graph;
            let n = g.faces.len();
            let edges: u64 = (0..n).map(|i| g.neighbours(i).count() as u64).sum::<u64>() / 2;
            self.counters.nodes = n as u64;
            self.counters.edges = edges;
            self.counters.graph_bytes = g.bytes() as u64;
        }
        self.epochs.insert(k, epoch);
        self.ready.insert(k);
        self.recount();
    }

    /// Lineage `founder`'s epoch this boundary, if prepared.
    pub fn epoch(&self, founder: Founder) -> Option<&RouteEpoch> {
        let k = founder.index();
        self.ready.contains(&k).then(|| self.epochs.get(&k)).flatten()
    }

    /// A new boundary: no lineage is prepared until it is again (a missing one is
    /// `RouteNotReady`). The last keys, approach faces and fields stay, keyed to them.
    pub fn begin(&mut self) {
        self.ready.clear();
    }

    fn recount(&mut self) {
        self.counters.fields = self.fields.len() as u64;
        let entry = (std::mem::size_of::<(usize, u32)>() + 1) as u64;
        self.counters.field_bytes = self.fields.values().map(|f| f.dist.capacity() as u64 * entry).sum();
    }

    /// **Prepare `goal` for lineage `founder`** (serial, before the plans): its approach face
    /// (cached for the epoch) and the field to it (built if missing, its use stamped; the cache
    /// trimmed to `max_fields`). Nothing without an epoch.
    pub fn prepare(&mut self, founder: Founder, goal: &Goal, wrap: cubarium_voxel::WrapM, max_fields: usize) {
        let k = founder.index();
        let Some(epoch) = self.epoch(founder) else { return };
        let graph = epoch.graph.clone();
        let Some(site) = self.resolve(founder, goal, wrap) else { return };
        self.clock += 1;
        let clock = self.clock;
        match self.fields.get_mut(&(k, site)) {
            Some(f) => f.used = clock,
            None => {
                let Some(node) = graph.face(site) else { return };
                let dist = graph.distances(node, u32::MAX);
                self.fields.insert((k, site), Field { dist, used: clock });
                self.counters.field_builds += 1;
                while self.fields.len() > max_fields.max(1) {
                    // The least recently used, ties by goal (the map's order).
                    let Some((&oldest, _)) = self.fields.iter().min_by_key(|(key, f)| (f.used, **key)) else { break };
                    self.fields.remove(&oldest);
                    self.counters.evictions += 1;
                }
            }
        }
        self.recount();
    }

    /// **`goal`'s approach face for lineage `founder`** (cached for the epoch; no field built):
    /// `None` without an epoch or with none in reach.
    pub fn resolve(&mut self, founder: Founder, goal: &Goal, wrap: cubarium_voxel::WrapM) -> Option<Site> {
        let k = founder.index();
        let graph = self.epoch(founder)?.graph.clone();
        if let Some((old, site)) = self.approach.get(&(k, goal.key))
            && old == goal
        {
            return *site;
        }
        self.counters.approaches += 1;
        let site = approach(&graph, goal, wrap);
        self.approach.insert((k, goal.key), (*goal, site));
        site
    }

    /// The approach face prepared for `goal`: `None` not prepared, `Some(None)` none in reach.
    pub fn approach_of(&self, founder: Founder, key: GoalKey) -> Option<Option<Site>> {
        self.approach.get(&(founder.index(), key)).map(|(_, site)| *site)
    }

    /// The field to approach face `site` for lineage `founder`, if built.
    pub fn field(&self, founder: Founder, site: Site) -> Option<&FxHashMap<usize, u32>> {
        self.fields.get(&(founder.index(), site)).map(|f| &f.dist)
    }

    /// Nearest store by delivery route from the item's approach face, ties by store id.
    /// Both successful and failed choices stay cached until the epoch, item face or eligible
    /// stores change. Fields share the movement cache and its configured bound.
    pub fn haul_store(&mut self, founder: Founder, item: u64, source: Site, stores: Vec<(u64, [f64; 3])>, reach: f64, wrap: cubarium_voxel::WrapM, max_fields: usize) -> Result<u64, Blocked> {
        let key = (founder.index(), item);
        if let Some(cached) = self.haul_destinations.get(&key)
            && cached.source == source
            && cached.stores == stores
        {
            return cached.result;
        }
        let epoch = self.epoch(founder).ok_or(Blocked::RouteNotReady)?.clone();
        let from = epoch.graph.face(source).ok_or(Blocked::Unreachable)?;
        let mut best: Option<(u32, u64)> = None;
        for &(id, at) in &stores {
            let goal = Goal { key: GoalKey::Store(id), at, reach_m: reach };
            self.prepare(founder, &goal, wrap, max_fields);
            let Some(site) = self.resolve(founder, &goal, wrap) else {
                continue;
            };
            let Some(steps) = self.field(founder, site).and_then(|f| f.get(&from)).copied() else {
                continue;
            };
            if best.is_none_or(|b| (steps, id) < b) {
                best = Some((steps, id));
            }
        }
        let result = best.map(|(_, id)| id).ok_or(if stores.is_empty() { Blocked::NoStoreRoom } else { Blocked::NoReachableStore });
        self.haul_destinations.insert(key, HaulDestination { source, stores, result });
        result
    }

    /// Exact BFS reuse, bounded independently of the travel fields so idle workers cannot
    /// evict a moving worker's destination. A changed source, radius or terrain rebuilds it.
    pub(crate) fn search_field(
        &self,
        founder: Founder,
        from: usize,
        steps: u32,
        max_fields: usize,
    ) -> Option<Arc<FxHashMap<usize, u32>>> {
        let graph = &self.epoch(founder)?.graph;
        let mut searches = self.searches.lock().expect("source searches");
        searches.clock += 1;
        let clock = searches.clock;
        let key = (founder.index(), from, steps);
        if let Some((used, field)) = searches.fields.get_mut(&key) {
            *used = clock;
            return Some(field.clone());
        }
        let field = Arc::new(graph.distances(from, steps));
        searches.builds += 1;
        searches.fields.insert(key, (clock, field.clone()));
        while searches.fields.len() > max_fields.max(1) {
            let oldest = *searches
                .fields
                .iter()
                .min_by_key(|(k, (used, _))| (*used, **k))?
                .0;
            searches.fields.remove(&oldest);
        }
        Some(field)
    }

    /// Rank the currently eligible dump faces by the original (height, distance, cell)
    /// ordering. Callers recheck terrain, water, pending edits, body clearance and component
    /// locally before passing targets; only the expensive search is memoized. Empty targets
    /// need no world traversal. Both successes and failures invalidate on any target change.
    pub(crate) fn dump_choice(
        &self,
        founder: Founder,
        source: Site,
        targets: Vec<([u32; 3], Site)>,
        max_fields: usize,
    ) -> Option<([u32; 3], Site)> {
        let graph = &self.epoch(founder)?.graph;
        let from = graph.face(source)?;
        let key = (founder.index(), source);
        {
            let mut searches = self.searches.lock().expect("source searches");
            searches.clock += 1;
            let clock = searches.clock;
            if let Some(old) = searches.dumps.get_mut(&key)
                && old.targets == targets
            {
                old.used = clock;
                return old.result;
            }
            searches.dump_searches += 1;
        }
        let result = if targets.is_empty() {
            None
        } else {
            let field = self.search_field(founder, from, u32::MAX, max_fields)?;
            targets
                .iter()
                .filter_map(|&(c, site)| Some(((c[1], *field.get(&graph.face(site)?)?, c), site)))
                .min()
                .map(|((_, _, c), site)| (c, site))
        };
        let mut searches = self.searches.lock().expect("source searches");
        let used = searches.clock;
        searches.dumps.insert(
            key,
            DumpSearch {
                targets,
                result,
                used,
            },
        );
        while searches.dumps.len() > max_fields.max(1) {
            let oldest = *searches.dumps.iter().min_by_key(|(k, d)| (d.used, **k))?.0;
            searches.dumps.remove(&oldest);
        }
        result
    }

    /// Cumulative source BFS builds and dump searches (including failed ones), for diagnostics.
    pub fn search_counts(&self) -> (u64, u64) {
        let searches = self.searches.lock().expect("source searches");
        (searches.builds, searches.dump_searches)
    }

    /// Drop choices for items no longer loose, bounding this derived cache to live work.
    pub fn retain_hauls(&mut self, items: &crate::Items) {
        self.haul_destinations.retain(|(_, id), _| items.get(*id).is_some());
    }

    /// The fields held, `(lineage index, goal face)`, in key order (tests, counters).
    pub fn field_keys(&self) -> Vec<(usize, Site)> {
        self.fields.keys().copied().collect()
    }
}

/// **The approach face of `goal`** on `graph`: the node nearest the goal's point horizontally
/// (wrapped), among the nodes within its reach whose surface is within twice the reach of the
/// point's height; ties by the node's key. When none is in reach, the nearest within four
/// times the reach (the last steps are straight). `None`: nothing near.
pub fn approach(graph: &RouteGraph, goal: &Goal, wrap: cubarium_voxel::WrapM) -> Option<Site> {
    let v = graph.voxel_m();
    let tall = 2.0 * goal.reach_m.max(0.25);
    for radius in [goal.reach_m, 4.0 * goal.reach_m] {
        let best = graph
            .nodes_around((goal.at[0], goal.at[2]), radius)
            .filter_map(|i| {
                let (cx, cz) = graph.centre(i);
                let (dx, dz) = wrapped(goal.at[0], goal.at[2], cx, cz, wrap);
                let d = dx.hypot(dz);
                let surface = (f64::from(graph.faces[i].y) + 1.0) * v;
                (d <= radius && (surface - goal.at[1]).abs() <= tall).then(|| (d, graph.node_key(i), i))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some((_, _, i)) = best {
            return Some(graph.faces[i]);
        }
    }
    None
}

impl Goal {
    /// **The centre of column `(x, z)`**, at its surface (the top support face's, or the floor
    /// with none), arrival half a voxel round it: the walk probe's goal.
    pub(crate) fn column(x: u32, z: u32, f: &crate::boundary::Ctx<'_>) -> Goal {
        let v = f.voxel_m;
        let y = f.world.surface_y(i64::from(x), z).map_or(0.0, |y| (f64::from(y) + 1.0) * v);
        Goal {
            key: GoalKey::Column(x, z),
            at: [(f64::from(x) + 0.5) * v, y, (f64::from(z) + 0.5) * v],
            reach_m: crate::jobs::ARRIVE_VOXELS * v,
        }
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;
    use cubarium_voxel::{Command, Config, Material, Topology, World};

    fn fixture(topology: Topology) -> (World, RouteEpoch) {
        let mut world = World::empty(Config {
            width: 16,
            height: 8,
            depth: 12,
            voxel_m: 1.0,
            topology,
            ..Default::default()
        });
        for z in 0..12 {
            for x in 0..16 {
                world.apply(Command::SetMaterial {
                    x,
                    y: 1,
                    z,
                    material: Material::Rock,
                });
            }
        }
        let config = FaunaConfig::default();
        let graph =
            Arc::new(config.walking_graph(&world.view(), config.founder(Founder::Colonist)));
        (
            world,
            RouteEpoch {
                founder: Founder::Colonist,
                key: Some((1, 1)),
                graph,
            },
        )
    }

    #[test]
    fn cached_searches_are_fresh_searches_across_sources_radii_and_epochs() {
        for topology in [Topology::Ring, Topology::Torus] {
            let (_world, mut epoch) = fixture(topology);
            let mut routes = RouteCache::default();
            routes.set_epoch(epoch.clone());
            let n = epoch.graph.faces.len();
            assert!(n > 1);
            for from in [0, n / 2, n - 1] {
                for steps in [0, 2, u32::MAX] {
                    let field = routes.search_field(epoch.founder, from, steps, 12).unwrap();
                    assert_eq!(*field, epoch.graph.distances(from, steps));
                    let before = routes.search_counts();
                    routes.begin();
                    routes.set_epoch(epoch.clone());
                    assert!(Arc::ptr_eq(
                        &field,
                        &routes.search_field(epoch.founder, from, steps, 12).unwrap()
                    ));
                    assert_eq!(routes.search_counts(), before);
                }
            }
            let before = routes.search_counts().0;
            epoch.key = Some((1, 2));
            routes.set_epoch(epoch.clone());
            routes.search_field(epoch.founder, 0, 2, 1).unwrap();
            assert_eq!(routes.search_counts().0, before + 1);
            assert_eq!(routes.searches.lock().unwrap().fields.len(), 1);
            epoch.key = None;
            routes.set_epoch(epoch.clone());
            routes.search_field(epoch.founder, 0, 2, 1).unwrap();
            routes.set_epoch(epoch.clone());
            routes.search_field(epoch.founder, 0, 2, 1).unwrap();
            assert_eq!(
                routes.search_counts().0,
                before + 3,
                "unkeyed graphs never reuse a field"
            );
        }
    }

    #[test]
    fn blocked_spoil_without_a_dump_is_not_researched_each_tick_and_new_destinations_wake_it() {
        let (_world, mut epoch) = fixture(Topology::Torus);
        let mut routes = RouteCache::default();
        routes.set_epoch(epoch.clone());
        let source = epoch.graph.faces[0];
        assert_eq!(routes.dump_choice(epoch.founder, source, vec![], 4), None);
        let before = routes.search_counts();
        assert_eq!(before, (0, 1), "no BFS at all without an eligible dump");
        for _ in 0..8 {
            routes.begin();
            routes.set_epoch(epoch.clone());
            assert_eq!(routes.dump_choice(epoch.founder, source, vec![], 4), None);
        }
        assert_eq!(
            routes.search_counts(),
            before,
            "blocked work does not repeat the route search"
        );
        let target = epoch.graph.faces[1];
        let cells = vec![
            ([2, 2, 2], target),
            ([1, 2, 1], source),
            ([1, 3, 1], source),
        ];
        // The original rule: bottom up, then route distance, then cell.
        assert_eq!(
            routes.dump_choice(epoch.founder, source, cells.clone(), 4),
            Some(([1, 2, 1], source))
        );
        let before = routes.search_counts();
        assert_eq!(
            routes.dump_choice(epoch.founder, source, cells, 4),
            Some(([1, 2, 1], source))
        );
        assert_eq!(routes.search_counts(), before);
        assert_eq!(
            routes.dump_choice(epoch.founder, source, vec![], 4),
            None,
            "removing/closing the dump invalidates success too"
        );
        epoch.key = Some((1, 2));
        routes.set_epoch(epoch.clone());
        routes.dump_choice(epoch.founder, source, vec![], 4);
        assert_eq!(
            routes.search_counts().1,
            before.1 + 2,
            "terrain edits invalidate failed choices"
        );
    }
}
