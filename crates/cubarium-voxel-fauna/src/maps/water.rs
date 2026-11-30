//! WATER-FIELDS (M5): the ripple-snail's nearest water and wet bank by walk distance.
//! Derived, frozen before decisions, never saved. Water/soil facts follow M3's timer
//! (capped at one second); film has its own timer, independent of plant scheduling.
use std::sync::Arc;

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
    water_at: u64,
    film_at: u64,
    // Config edits invalidate facts and the reach as well as graph/terrain edits.
    params: (f64, f64, f64, f64, f64),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct WaterFields(pub(crate) Option<Arc<WaterField>>);

pub(crate) fn steps(detour: f64, reach: f64, voxel_m: f64) -> u32 {
    (detour.max(0.0) * reach.max(0.0) / voxel_m)
        .ceil()
        .min(f64::from(u16::MAX - 1)) as u32
}

fn due(now: u64, at: u64, seconds: f64) -> bool {
    now < at || now - at >= cubarium_voxel::ticks_at_least_one(seconds)
}

pub(crate) fn warm(fauna: &mut FaunaCore, view: &VoxelView<'_>, fv: &FloraView<'_>) {
    if !fauna.config.maps.water_fields {
        fauna.maps.water.0 = None;
        return;
    }
    let phys = *fauna.config.founder(Founder::RippleSnail);
    let Some(am) = phys.amphibious.filter(|am| am.on_land) else {
        return;
    };
    let graph = fauna.routes(view, Founder::RippleSnail);
    let tick = fauna.tick;
    let cfg = fauna.config.maps;
    let params = (
        phys.water_margin_m,
        am.step_moisture_min,
        am.water_search_m,
        am.roam_search_m,
        fauna.config.teachers.route_detour,
    );
    let reset = fauna.maps.water.0.as_ref().is_none_or(|f| {
        !f.on_graph(&graph) || f.terrain != view.solid_cache_key() || f.params != params
    });
    // M3 may stagger other lineages; our resource facts never wait for that resolve.
    let water_due = reset
        || fauna.maps.water.0.as_ref().is_some_and(|f| {
            due(
                tick,
                f.water_at,
                fauna.config.teachers.route_water_every_s.min(1.0),
            )
        });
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
            water_at: tick,
            film_at: tick,
            params,
        }));
    }
    let field = Arc::make_mut(fauna.maps.water.0.as_mut().expect("initialized above"));
    let graph = &field.graph;
    let threads = fauna.pool_threads.max(1);
    let chunk = field.nodes.len().div_ceil(threads).max(1);
    let jobs = field
        .nodes
        .chunks_mut(chunk)
        .enumerate()
        .map(|(k, nodes)| -> crate::par::Job<'_, ()> {
            Box::new(move || {
                for (offset, n) in nodes.iter_mut().enumerate() {
                    let s = graph.faces[k * chunk + offset];
                    if water_due {
                        let water = crate::body::water_within(
                            view,
                            i64::from(s.x),
                            s.y,
                            s.z,
                            phys.water_margin_m,
                        );
                        let land = !water
                            && crate::body::ground_moisture(view, i64::from(s.x), s.y, s.z)
                                >= am.step_moisture_min;
                        n.facts = (n.facts & EDIBLE)
                            | if water {
                                WATER
                            } else if land {
                                WET_LAND
                            } else {
                                0
                            };
                    }
                    if film_due {
                        let edible = fv.edible_film_at(s) > 0.0;
                        n.facts = (n.facts & !EDIBLE) | if edible { EDIBLE } else { 0 };
                    }
                }
            })
        })
        .collect();
    crate::par::run(threads, jobs);
    if water_due {
        let nodes = &field.nodes;
        let jobs: Vec<crate::par::Job<'_, Vec<u16>>> = vec![
            Box::new(|| {
                graph.distances_multi(
                    nodes
                        .iter()
                        .enumerate()
                        .filter_map(|(i, n)| (n.facts & WATER != 0).then_some(i)),
                    steps(params.4, am.water_search_m, graph.voxel_m()),
                )
            }),
            Box::new(|| {
                graph.distances_multi(
                    nodes
                        .iter()
                        .enumerate()
                        .filter_map(|(i, n)| (n.facts & WET_LAND != 0).then_some(i)),
                    steps(params.4, am.roam_search_m, graph.voxel_m()),
                )
            }),
        ];
        let mut distances = crate::par::run(threads, jobs).into_iter();
        let water = distances.next().expect("two fields");
        let land = distances.next().expect("two fields");
        for ((n, water), land) in field.nodes.iter_mut().zip(water).zip(land) {
            n.water = water;
            n.land = land;
        }
        field.water_at = tick;
    }
    if film_due {
        field.film_at = tick;
    }
}

impl Clone for WaterField {
    fn clone(&self) -> Self {
        Self {
            graph: self.graph.clone(),
            graph_key: self.graph_key.clone(),
            nodes: self.nodes.clone(),
            terrain: self.terrain,
            water_at: self.water_at,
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
        for tick in 1..=period {
            f.tick = tick;
            warm(&mut f, &w.view(), &flora.view());
            let now = f.maps.water.0.as_ref().unwrap();
            assert_eq!(now.water_at, if tick < period { 0 } else { period });
            assert!(tick - now.water_at < period);
        }
        let now = f.maps.water.0.as_ref().unwrap();
        let i = now.graph.face(s).unwrap();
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
}
