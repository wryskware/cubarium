//! **PATH-EXPORT, independent tests**: a lineage's route graph carried across terrain edits
//! (`RouteExport::Local`, one by one and in the step's batch on pools of several sizes)
//! equals a fresh global build, and its versions equal the whole path's
//! (`RouteExport::Global`).
//!
//! The oracle is a fresh `Fauna` per ask: no graph before, so no splice, no near band and
//! no local repair, its L0 built whole (PATH-S2/S3, checked against the monolithic build by
//! their own tests). That reaches the loftstrider (reach 11), which the monolithic oracle
//! of `path_export_tests` leaves out. Versions cannot equal a fresh build's (a fresh stamp),
//! so every carried arm's stamp is compared with the Global arm's, which stamps from
//! `changes_from` on a whole export. Route answers (bounded distance fields and reachability
//! between seeded pairs) are compared as sites, beside the structural compare.
//!
//! Nothing tuned is pinned: the fixtures' claims (a split into three, a node at the array's
//! end, the local bound straddled) are checked from the oracle graphs and the config.

use std::sync::Arc;

use crate::route_l0::{Lineage, near_list};
use crate::encounter::route_wet::LOCAL_FLIPS;
use crate::{Activity, Fauna, FaunaConfig, Founder, RouteExport, RouteGraph};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::Site;

const V: f64 = 0.125;

/// xorshift, seeded.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x % n.max(1)
    }
}

fn set(world: &mut World, x: u32, y: u32, z: u32, m: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
}

fn ground(w: u32, d: u32, h: u32, seed: u64, g: impl Fn(u32, u32) -> u32) -> World {
    let mut world = World::empty(VoxelConfig { width: w, height: h, depth: d, voxel_m: V, seed, ..VoxelConfig::default() });
    for z in 0..d {
        for x in 0..w {
            for y in 0..=g(x, z) {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
            }
        }
    }
    world.step_with(1);
    world
}

fn top(world: &World, x: u32, z: u32) -> u32 {
    let h = world.view().config.height;
    (0..h).rev().find(|&y| world.view().is_solid(i64::from(x), y, z)).expect("bedrock")
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    // Every tick, as before FAUNA-MAPS M3: these checks hold the kept graph to a fresh build at
    // every read; the clock's staleness has its own tests (`route_water_clock_tests`).
    c.teachers.route_water_every_s = 0.0;
    c
}

/// Walkers of every reach the roster has: the loftstrider's long one beside the short ones,
/// climbers, a flier's ground graph, finite and infinite wade depths.
fn lineages(c: &FaunaConfig) -> Vec<Founder> {
    let mut who: Vec<Founder> = Founder::ALL.into_iter().filter(|&f| f != Founder::Colony && f != Founder::Lanternjaw && f != Founder::Browser).collect();
    who.sort_by_key(|&f| std::cmp::Reverse(reach(c, f)));
    who
}

fn reach(c: &FaunaConfig, f: Founder) -> u32 {
    Lineage::of(c.founder(f), V, c.route_clearance_m, c.route_line_clearance_m, f64::INFINITY).reach(V)
}

/// One way of following the edits.
struct Arm {
    name: &'static str,
    fauna: Fauna,
    batch: bool,
}

fn arm(c: &FaunaConfig, name: &'static str, mode: RouteExport, threads: usize, batch: bool) -> Arm {
    let mut fauna = Fauna::new(c.clone());
    fauna.set_route_export(mode);
    fauna.pool_threads = threads;
    Arm { name, fauna, batch }
}

/// The arms every test follows the edits with: the whole path, carried one by one, and
/// carried in the batch on pools of 4 and 2.
fn arms(c: &FaunaConfig) -> Vec<Arm> {
    vec![
        arm(c, "global", RouteExport::Global, 1, false),
        arm(c, "local one by one", RouteExport::Local, 1, false),
        arm(c, "local batch x4", RouteExport::Local, 4, true),
        arm(c, "local batch x2", RouteExport::Local, 2, true),
    ]
}

/// The stamps' differences, if any (numbering, version, chunk versions, remap).
fn stamps_differ(a: &RouteGraph, b: &RouteGraph) -> Option<String> {
    match (&a.stamp, &b.stamp) {
        (None, None) => None,
        (Some(s), Some(t)) => {
            if s.numbering != t.numbering || s.version != t.version {
                return Some(format!("numbering/version {}/{} vs {}/{}", s.numbering, s.version, t.numbering, t.version));
            }
            if s.chunks[..] != t.chunks[..] || s.across != t.across {
                return Some(format!("chunk versions {:?} vs {:?}", &s.chunks[..], &t.chunks[..]));
            }
            let remap = |r: &Option<(u64, Arc<[u32]>)>| r.as_ref().map(|(id, m)| (*id, m.to_vec()));
            if remap(&s.remap) != remap(&t.remap) {
                return Some("remap".into());
            }
            None
        }
        _ => Some("one stamped, one not".into()),
    }
}

/// The live nodes' sites, in order.
fn sites(g: &RouteGraph) -> Vec<Site> {
    g.nodes().map(|i| g.faces[i]).collect()
}

/// Route answers on `got` and `want` from seeded node pairs: the bounded distance field from
/// each start (as sites), whether a goal is reached at all, and the route's length.
fn routes_differ(got: &RouteGraph, want: &RouteGraph, rng: &mut Rng) -> Option<String> {
    let nodes = sites(want);
    if nodes.is_empty() {
        return None;
    }
    for _ in 0..2 {
        let (a, b) = (nodes[rng.below(nodes.len() as u64) as usize], nodes[rng.below(nodes.len() as u64) as usize]);
        let (ga, wa) = (got.face(a)?, want.face(a).expect("a node"));
        let (gb, wb) = (got.face(b)?, want.face(b).expect("a node"));
        let field = |g: &RouteGraph, from: usize| {
            let mut v: Vec<(u64, u32)> = g.distances(from, 20).into_iter().map(|(k, s)| (crate::encounter::site_key(g.faces[k]), s)).collect();
            v.sort_unstable();
            v
        };
        if field(got, ga) != field(want, wa) {
            return Some(format!("the distance field from {a:?}"));
        }
        if got.reaches(ga, gb, u32::MAX) != want.reaches(wa, wb, u32::MAX) {
            return Some(format!("whether {a:?} reaches {b:?}"));
        }
        if got.path(ga, gb, u32::MAX).map(|p| p.len()) != want.path(wa, wb, u32::MAX).map(|p| p.len()) {
            return Some(format!("the route length from {a:?} to {b:?}"));
        }
    }
    None
}

/// The edits followed by every arm, checked after each.
struct Follow {
    c: FaunaConfig,
    who: Vec<Founder>,
    arms: Vec<Arm>,
    rng: Rng,
    /// The Arcs each arm handed out last, by lineage.
    last: Vec<Vec<Option<Arc<RouteGraph>>>>,
}

impl Follow {
    fn new(c: FaunaConfig, who: Vec<Founder>, world: &World) -> Follow {
        Follow::with(c, who, world, Vec::new())
    }

    /// With `more` arms beside the usual ones.
    fn with(c: FaunaConfig, who: Vec<Founder>, world: &World, more: Vec<Arm>) -> Follow {
        let mut arms = arms(&c);
        arms.extend(more);
        let last = arms.iter().map(|_| vec![None; Founder::COUNT]).collect();
        let mut f = Follow { c, who, arms, rng: Rng(0x9E37_79B9_7F4A_7C15), last };
        f.ask(world, "first");
        f
    }

    /// Every arm asked on `world` as it is now; each graph equal to a fresh build's, its
    /// labels fresh, its routes the fresh build's, its stamp the whole path's, and its Arc
    /// the one before exactly when the graph did not change. The fresh graphs, by lineage.
    fn ask(&mut self, world: &World, what: &str) -> Vec<Arc<RouteGraph>> {
        let view = world.view();
        let mut fresh = Fauna::new(self.c.clone());
        fresh.set_route_export(RouteExport::Global);
        let want: Vec<Arc<RouteGraph>> = self.who.iter().map(|&f| fresh.routes(&view, f)).collect();
        let who = self.who.clone();
        let mut got: Vec<Vec<Arc<RouteGraph>>> = Vec::new();
        for (ai, a) in self.arms.iter_mut().enumerate() {
            a.fauna.tick += 1;
            if a.batch {
                a.fauna.warm_routes(&view, &who);
            }
            let gs: Vec<Arc<RouteGraph>> = who.iter().map(|&f| a.fauna.routes(&view, f)).collect();
            for (k, &f) in who.iter().enumerate() {
                let g = &gs[k];
                if let Some(why) = g.differs_from(&want[k]) {
                    panic!("{what}: {f:?} ({}) differs from a fresh build: {why}", a.name);
                }
                if let Some(why) = g.labels_differ() {
                    panic!("{what}: {f:?} ({}) carries labels a fresh labelling does not: {why}", a.name);
                }
                if let Some(why) = routes_differ(g, &want[k], &mut self.rng) {
                    panic!("{what}: {f:?} ({}) answers a route query unlike a fresh build: {why}", a.name);
                }
                if let Some(before) = &self.last[ai][f.index()] {
                    let same = before.differs_from(g).is_none();
                    assert_eq!(Arc::ptr_eq(before, g), same, "{what}: {f:?} ({}): the Arc before is kept exactly when the graph is the same", a.name);
                }
                self.last[ai][f.index()] = Some(g.clone());
            }
            got.push(gs);
        }
        // Versions: every arm stamps as the whole path does (same counter, same order).
        for ai in 1..got.len() {
            for (k, &f) in who.iter().enumerate() {
                if let Some(why) = stamps_differ(&got[ai][k], &got[0][k]) {
                    panic!("{what}: {f:?}'s versions ({}) differ from the whole path's: {why}", self.arms[ai].name);
                }
            }
        }
        want
    }

    fn carried(&self) -> Vec<u64> {
        self.arms.iter().map(|a| a.fauna.route_stats().terrain_spliced).collect()
    }

    /// The carried arms carried something (a fallback to the whole path cannot pass).
    fn assert_carried(&self) {
        for (a, n) in self.arms.iter().zip(self.carried()) {
            if a.name != "global" {
                assert!(n > 0, "{}: the graphs were carried across the edits", a.name);
            }
        }
    }
}

/// The flips a carried live graph repairs for an edit `cells` from `old` to `new` (no water):
/// the live nodes in the dirty columns (reach + 1 of a flip) on both sides, and the bound
/// past which it is labelled whole. A fixture check only (which side of the bound an edit
/// falls), not an oracle.
fn flips_and_bound(c: &FaunaConfig, f: Founder, view: &cubarium_voxel::VoxelView<'_>, cells: &[usize], old: &RouteGraph, new: &RouteGraph) -> (usize, usize) {
    let (near, _) = near_list(view.config, cells, reach(c, f) + 1);
    let w = view.config.width as usize;
    let inside = |g: &RouteGraph| sites(g).into_iter().filter(|s| near[s.z as usize * w + s.x as usize]).count();
    let live = old.nodes().count();
    (inside(old) + inside(new), LOCAL_FLIPS.max(live / 4))
}

/// **A property: any short edit sequence on rugged ground, every arm equals a fresh build.**
/// Seeded sequences of small digs and builds, a third of them on the world's corners and the
/// ring's seam (x 0 | w-1, z 0 and d-1: reach wraps in x and is clipped in z), every few
/// rounds an edit undone the next tick (the graph is then the one before it, nodes, rows
/// and components). Catches drift a single edit hides, a seam or corner the near band misses,
/// versions that differ between the whole path, the batch, and pools of different sizes, and
/// route answers that differ where the structure compare is blind.
#[test]
fn random_edit_sequences_match_a_fresh_build_in_every_arm() {
    let (w, d, h) = (48u32, 32u32, 20u32);
    for seed in [0xA11C_E5EEu64] {
        let mut bumps = Rng(seed ^ 0x55);
        let tops: Vec<u32> = (0..w * d).map(|_| 3 + u32::from(bumps.below(5) == 0) + u32::from(bumps.below(9) == 0) * 3).collect();
        let mut world = ground(w, d, h, seed, |x, z| tops[(z * w + x) as usize]);
        let c = config();
        // The loftstrider's long reach is the pillars' test's (its graph is the costly one).
        let who: Vec<Founder> = lineages(&c).into_iter().filter(|&f| f != Founder::Loftstrider).collect();
        // And the self-checking mode in a batch of 3 (its own asserts against the whole path).
        let check = arm(&c, "check batch x3", RouteExport::Check, 3, true);
        let mut l = Follow::with(c, who, &world, vec![check]);
        let mut rng = Rng(seed);
        let mut before: Option<Vec<Arc<RouteGraph>>> = None;
        for round in 0..6 {
            let undo = round % 3 == 2;
            let mut log: Vec<(u32, u32, u32, Material)> = Vec::new();
            for _ in 0..1 + rng.below(2) {
                let edge = rng.below(3) == 0;
                let (x, z) = if edge {
                    let xs = [0, 1, w - 2, w - 1];
                    let zs = [0, 1, d - 2, d - 1, rng.below(u64::from(d)) as u32];
                    (xs[rng.below(4) as usize], zs[rng.below(5) as usize])
                } else {
                    (rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32)
                };
                let size = 1 + rng.below(3) as u32;
                let build = rng.below(3) == 0;
                for dz in 0..size {
                    for dx in 0..size {
                        let (xx, zz) = ((x + dx) % w, (z + dz).min(d - 1));
                        let t = top(&world, xx, zz);
                        let y = if build { t + 1 } else { t };
                        if (build && y + 2 < h) || (!build && y > 1) {
                            log.push((xx, y, zz, world.view().material_at(i64::from(xx), y, zz)));
                            set(&mut world, xx, y, zz, if build { Material::Rock } else { Material::Air });
                        }
                    }
                }
            }
            world.step_with(1);
            let now = l.ask(&world, &format!("seed {seed:#x} round {round}"));
            if undo {
                for &(x, y, z, m) in log.iter().rev() {
                    set(&mut world, x, y, z, m);
                }
                world.step_with(1);
                let back = l.ask(&world, &format!("seed {seed:#x} round {round} undone"));
                let was = before.as_ref().expect("an ask before");
                for (k, f) in l.who.iter().enumerate() {
                    assert!(back[k].differs_from(&was[k]).is_none(), "seed {seed:#x} round {round}: {f:?}'s graph after the undo is the one before the edit");
                }
                before = Some(back);
            } else {
                before = Some(now);
            }
        }
        l.assert_carried();
    }
}

/// Rock pillars on flat ground removed one a tick and built again: a pillar narrows the
/// loftstrider's disc (reach 11) far from it and the small lineages' near it, so one dig
/// changes nodes and edges up to each lineage's own reach away, the loftstrider's past every
/// short reach. One pillar stands by the seam (x 1), its long reach wrapping round the ring.
/// Catches a near band (the L0's retest, the splice's dirty columns) sized by a shorter
/// reach than a lineage's own, or by the reach without the edge's extra column.
#[test]
fn pillars_removed_beside_long_and_short_reach_lineages_match_a_fresh_build() {
    let (w, d, h, g) = (48u32, 32u32, 36u32, 3u32);
    let mut world = ground(w, d, h, 23, |_, _| g);
    let pillars = [(1u32, 16u32), (26, 14)];
    for &(x, z) in &pillars {
        for y in g + 1..g + 14 {
            set(&mut world, x, y, z, Material::Rock);
        }
    }
    world.step_with(1);
    let c = config();
    let who = vec![Founder::Loftstrider, Founder::Blind, Founder::RippleSnail];
    let long = reach(&c, who[0]);
    assert!(who.iter().skip(1).any(|&f| reach(&c, f) + 4 < long), "fixture: a long reach beside short ones");
    let mut l = Follow::new(c, who, &world);
    assert!(l.ask(&world, "start")[0].node_count() > 0, "fixture: the longest reach has nodes");
    for &(x, z) in &pillars {
        for y in g + 1..g + 14 {
            set(&mut world, x, y, z, Material::Air);
        }
        world.step_with(1);
        l.ask(&world, &format!("pillar ({x}, {z}) removed"));
    }
    for &(x, z) in &pillars {
        for y in g + 1..g + 14 {
            set(&mut world, x, y, z, Material::Rock);
        }
        world.step_with(1);
        l.ask(&world, &format!("pillar ({x}, {z}) built"));
    }
    l.assert_carried();
}

/// One tick digs three trenches across a narrow ring (deeper than any walker's step), cutting
/// the ground into three; the next tick fills all three, joining them. On a long ring the
/// repair is local (its flips under the bound); on a short one it is past the bound and
/// labelled whole; both must equal a fresh build. Catches a split search that closes one
/// piece and keeps the other two together, a merge of three left as two, and the two sides
/// of the fallback disagreeing.
#[test]
fn one_dig_cuts_the_ring_in_three_and_one_fill_joins_it() {
    let mut sides = [false; 2];
    for w in [384u32, 48] {
        let (d, h, g) = (12u32, 18u32, 12u32);
        let mut world = ground(w, d, h, 31, |_, _| g);
        let c = config();
        let who: Vec<Founder> = lineages(&c).into_iter().filter(|&f| !c.founder(f).climbs_walls).collect();
        let deepest = who.iter().map(|&f| c.founder(f).step_limits(V).mutual()).max().expect("a walker");
        assert!(deepest + 1 < g, "fixture: the trenches are deeper than any step");
        let mut l = Follow::new(c.clone(), who.clone(), &world);
        let xs = [w / 6, w / 2, 5 * w / 6];
        let at = [w / 3, 2 * w / 3, w - 2];
        let first = l.ask(&world, "before");
        let mut cells = Vec::new();
        for &x in &xs {
            for z in 0..d {
                for y in 1..=g {
                    cells.push(world.view().config.index(i64::from(x), y, z));
                    set(&mut world, x, y, z, Material::Air);
                }
            }
        }
        world.step_with(1);
        let cut = l.ask(&world, "three trenches");
        let mid = d / 2;
        let mut any = false;
        for (k, &f) in who.iter().enumerate() {
            let ids: Vec<_> = at.iter().map(|&x| cut[k].component_of(Site { x, y: g, z: mid })).collect();
            if ids.iter().all(Option::is_some) && first[k].component_of(Site { x: at[0], y: g, z: mid }).is_some() {
                any = true;
                let joined = at.iter().all(|&x| first[k].component_of(Site { x, y: g, z: mid }) == first[k].component_of(Site { x: at[0], y: g, z: mid }));
                assert!(joined, "fixture: {f:?}'s ground is one component before");
                assert!(ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2], "{f:?}: three trenches cut the ring into three ({ids:?})");
                let (flips, bound) = flips_and_bound(&c, f, &world.view(), &cells, &first[k], &cut[k]);
                sides[usize::from(flips > bound)] = true;
            }
        }
        assert!(any, "fixture: some walker stands on the ground between the trenches");
        for &x in &xs {
            for z in 0..d {
                for y in 1..=g {
                    set(&mut world, x, y, z, Material::Soil);
                }
            }
        }
        world.step_with(1);
        let joined = l.ask(&world, "three trenches filled");
        for k in 0..who.len() {
            assert!(joined[k].differs_from(&first[k]).is_none(), "{:?}: the filled ring is the ring before", who[k]);
        }
        l.assert_carried();
    }
    assert!(sides[0] && sides[1], "fixture: the cut repaired locally on one ring and past the bound on the other ({sides:?})");
}

/// A trench along z, one cell longer each time and filled again the next tick, on ground
/// sized so its repair crosses the local bound (max(LOCAL_FLIPS, live / 4)) partway: the
/// edits just under and just over it (within one cell's worth of flips) both equal a fresh
/// build. Catches a local repair that goes wrong only when large, and an off-by-one fallback.
#[test]
fn edits_just_under_and_just_over_the_local_bound_match_a_fresh_build() {
    // Live nodes under 4 · LOCAL_FLIPS, so the bound is LOCAL_FLIPS and a trench crosses it.
    let (w, d, h, g) = (40u32, 24u32, 14u32, 6u32);
    let mut world = ground(w, d, h, 37, |_, _| g);
    let c = config();
    let who = vec![Founder::Blind, Founder::RippleSnail];
    let mut l = Follow::new(c.clone(), who.clone(), &world);
    let x = 20u32;
    // (lineage, flips, bound) for every edit.
    let mut seen: Vec<(usize, usize, usize)> = Vec::new();
    let mut prev = l.ask(&world, "flat");
    for n in (2..d).step_by(2) {
        let mut cells = Vec::new();
        for z in 0..n {
            for y in g - 2..=g {
                cells.push(world.view().config.index(i64::from(x), y, z));
                set(&mut world, x, y, z, Material::Air);
            }
        }
        world.step_with(1);
        let dug = l.ask(&world, &format!("trench of {n}"));
        for (k, &f) in who.iter().enumerate() {
            let (flips, bound) = flips_and_bound(&c, f, &world.view(), &cells, &prev[k], &dug[k]);
            seen.push((k, flips, bound));
        }
        for z in 0..n {
            for y in g - 2..=g {
                set(&mut world, x, y, z, Material::Soil);
            }
        }
        world.step_with(1);
        prev = l.ask(&world, &format!("trench of {n} filled"));
    }
    // Some lineage has an edit within one step under the bound and one within a step over.
    let straddled = (0..who.len()).any(|k| {
        let mine: Vec<(usize, usize)> = seen.iter().filter(|e| e.0 == k).map(|e| (e.1, e.2)).collect();
        let step = mine.windows(2).map(|p| p[1].0.abs_diff(p[0].0)).max().unwrap_or(0);
        mine.iter().any(|&(f, b)| f <= b && f + step > b) && mine.iter().any(|&(f, b)| f > b && f <= b + step)
    });
    assert!(straddled, "fixture: the sweep crosses the bound ({seen:?})");
    l.assert_carried();
}

/// Renumbering at the ends of the node array (nodes ascend by layer first): a basin's floor
/// holds the lowest nodes and a plateau's top the highest; the basin is deepened (nodes added
/// before all) and filled (the first nodes removed), the plateau raised (nodes added after
/// all) and cut (the last removed); then a whole 32-column chunk is filled to the ceiling, so
/// it has no node (its index empty), and dug out again. Catches a renumbering run that is
/// off at the array's start or end, and an index left pointing into an emptied chunk.
#[test]
fn renumbering_at_the_array_ends_and_an_emptied_chunk_match_a_fresh_build() {
    let (w, d, h, g) = (128u32, 40u32, 20u32, 6u32);
    let basin = |x: u32, z: u32| (40..52).contains(&x) && (12..26).contains(&z);
    let plateau = |x: u32, z: u32| (80..92).contains(&x) && (12..26).contains(&z);
    let mut world = ground(w, d, h, 41, |x, z| if basin(x, z) { 3 } else if plateau(x, z) { 12 } else { g });
    let c = config();
    let who: Vec<Founder> = vec![Founder::Blind, Founder::Capgnawer, Founder::RippleSnail, Founder::Seedporter];
    let mut l = Follow::new(c, who.clone(), &world);
    let ends = |gs: &[Arc<RouteGraph>], what: &str, low: u32, high: u32| {
        for (k, g) in gs.iter().enumerate() {
            let s = sites(g);
            let (first, last) = (s.first().expect("nodes"), s.last().expect("nodes"));
            assert!(first.y == low && basin(first.x, first.z), "fixture {what}: {:?}'s first node {first:?} is on the basin floor", who[k]);
            assert!(last.y == high && plateau(last.x, last.z), "fixture {what}: {:?}'s last node {last:?} is on the plateau", who[k]);
        }
    };
    let edit = |world: &mut World, f: &dyn Fn(u32, u32) -> bool, ys: std::ops::RangeInclusive<u32>, m: Material| {
        for z in 0..d {
            for x in 0..w {
                if f(x, z) {
                    for y in ys.clone() {
                        set(world, x, y, z, m);
                    }
                }
            }
        }
        world.step_with(1);
    };
    ends(&l.ask(&world, "start"), "start", 3, 12);
    edit(&mut world, &basin, 3..=3, Material::Air);
    ends(&l.ask(&world, "basin deepened"), "basin deepened", 2, 12);
    edit(&mut world, &basin, 3..=4, Material::Soil);
    ends(&l.ask(&world, "basin filled"), "basin filled", 4, 12);
    edit(&mut world, &plateau, 13..=13, Material::Rock);
    ends(&l.ask(&world, "plateau raised"), "plateau raised", 4, 13);
    edit(&mut world, &plateau, 12..=13, Material::Air);
    ends(&l.ask(&world, "plateau cut"), "plateau cut", 4, 11);
    let chunk = |x: u32, z: u32| x < 32 && z < 32;
    edit(&mut world, &chunk, g + 1..=h - 1, Material::Rock);
    let full = l.ask(&world, "chunk filled to the ceiling");
    for (k, g) in full.iter().enumerate() {
        assert!(sites(g).iter().all(|s| !chunk(s.x, s.z)), "fixture: {:?} has no node in the filled chunk", who[k]);
    }
    edit(&mut world, &chunk, g + 1..=h - 1, Material::Air);
    l.ask(&world, "chunk dug out");
    l.assert_carried();
}

/// Water alone, then water beside a dig that changes no node: a pond is raised past some
/// lineages' wade depth with no solid change (the terrain key stands: PATH-S4's path), then
/// raised further in the same tick as a sealed cell is dug deep under dry ground far off (a
/// solid change: the graph is carried, its only changes the clean nodes the water flips),
/// then the sealed cell is filled while the water stands. Catches a carried graph that drops
/// the water's clean flips, a compare that calls a water-only change the same graph (its Arc
/// handed out again), and a carried mask read from a stale water read.
#[test]
fn water_only_flips_and_a_dig_that_moves_no_node_match_a_fresh_build() {
    let (w, d, h, g) = (64u32, 40u32, 20u32, 8u32);
    let pond = |x: u32, z: u32| (8..24).contains(&x) && (8..24).contains(&z);
    let mut world = ground(w, d, h, 43, |x, z| if pond(x, z) { 2 } else { g });
    let c = config();
    let who = lineages(&c);
    let mut l = Follow::new(c, who.clone(), &world);
    let water = |world: &mut World, ys: std::ops::RangeInclusive<u32>| {
        for y in ys {
            for z in 8..24 {
                for x in 8..24 {
                    world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: V * V * V });
                }
            }
        }
    };
    let masked = |gs: &[Arc<RouteGraph>]| gs.iter().map(|g| g.faces.len() - g.node_count()).collect::<Vec<_>>();
    let dry = l.ask(&world, "dry");
    let key0 = world.view().solid_cache_key();
    water(&mut world, 3..=3);
    world.step_with(1);
    assert_eq!(world.view().solid_cache_key(), key0, "fixture: water alone leaves the terrain key");
    let shallow = l.ask(&world, "water alone");
    water(&mut world, 4..=6);
    set(&mut world, 50, 2, 30, Material::Air);
    world.step_with(1);
    assert_ne!(world.view().solid_cache_key(), key0, "fixture: the sealed dig is a terrain change");
    let deep = l.ask(&world, "water and a sealed dig");
    assert!(masked(&dry).iter().all(|&m| m == 0) && masked(&shallow).iter().any(|&m| m > 0), "fixture: the water alone masks some lineage's nodes");
    assert!(masked(&deep).iter().zip(masked(&shallow)).any(|(a, b)| a != &b), "fixture: the water beside the dig flips more");
    set(&mut world, 50, 2, 30, Material::Soil);
    world.step_with(1);
    l.ask(&world, "sealed cell filled");
    l.assert_carried();
}
