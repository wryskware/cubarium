//! **PATH-S5: versioned route-field caches, and the water read by column masks**
//! (design/pathfinding-plan-2026-10-18.md §3.6, §8.1, §9 S5), tested apart from the
//! implementation.
//!
//! The oracle throughout is a fresh search on the graph as it stands (`RouteGraph::distances`,
//! `pack::wading_field`) or, for the water read, the definition walked here cell by cell.
//!
//! - A bounded field (a hunter's, a pack's reach) is served without a search while the 32 × 32
//!   route chunks its search read keep their versions, and equals a fresh search then; a
//!   change in one of them (a node it holds, or a masked neighbour of a node it expanded,
//!   across a chunk border, the ring's wrap, a partial chunk's seam, or a z border) makes it
//!   search again.
//! - A terrain change that moves the node numbering renumbers a still-valid field; a field
//!   two numberings old is searched again; a flip after the change still renumbers.
//! - Unbounded fields (dens', packs' whole-graph) are dropped on any graph change; a graph
//!   with no versions shares no field.
//! - A pups' field holds while every node its search judged by its water judges the same.
//! - A water change that a flip undoes brings back the graph before with its versions, so the
//!   fields its chunks still hold stay.
//! - What a terrain change changed (`RouteTerrain::changes_from`) is what a face-by-face
//!   comparison finds.
//! - `RouteWater::read` lists the definition's faces and depths, and its per-chunk deepest
//!   water is the per-chunk maximum of the depths it summed.
//!
//! Fixtures are small hand worlds; randomness is seeded; no tuned number is pinned (depths
//! are placed relative to the lineage's own wade depth, read from the config).

use std::collections::BTreeSet;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::route_ver::{Stamp, Versions};
use super::*;
use crate::{Fauna, FaunaConfig, FieldCache, FieldStats, Founder};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const V: f64 = 0.125;
/// A route chunk's side in columns (plan §2: 32 × 32 chunks).
const SIDE: u32 = 32;
/// The Veilhound.
const VH: Founder = Founder::Chorister;

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn s(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

/// Column `(x, z)`'s route chunk on a map `width` columns wide, numbered row by row.
fn chunk(width: u32, x: u32, z: u32) -> usize {
    ((z / SIDE) * width.div_ceil(SIDE) + x / SIDE) as usize
}

fn set(world: &mut World, x: u32, y: u32, z: u32, m: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
}

fn add(world: &mut World, x: u32, y: u32, z: u32, fill: f64) {
    world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: fill * V * V * V });
}

/// Rock ground on bedrock, solid from y = 0 up to `top(x, z)`.
fn ground(w: u32, d: u32, h: u32, top: impl Fn(u32, u32) -> u32) -> World {
    let mut world = World::empty(VoxelConfig { width: w, height: h, depth: d, voxel_m: V, seed: 11, ..VoxelConfig::default() });
    for z in 0..d {
        for x in 0..w {
            for y in 0..=top(x, z) {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Rock });
            }
        }
    }
    world
}

fn wade_of(c: &FaunaConfig, f: Founder) -> f64 {
    let p = c.founder(f);
    p.wade_depth_m(&p.adult_body())
}

fn field_stats(fauna: &Fauna, which: FieldCache) -> FieldStats {
    let r = fauna.route_stats();
    match which {
        FieldCache::Hunt => r.hunt_fields,
        FieldCache::Pack => r.pack_fields,
        FieldCache::Den => r.den_fields,
    }
}

/// The four columns next to `(x, z)` (x wrapping on the ring, z not).
fn next_columns(w: u32, d: u32, x: u32, z: u32) -> Vec<(u32, u32)> {
    let mut out = vec![((x + 1) % w, z), ((x + w - 1) % w, z)];
    if z + 1 < d {
        out.push((x, z + 1));
    }
    if z > 0 {
        out.push((x, z - 1));
    }
    out
}

/// The chunks a search out to `steps` read by the plan's rule, computed here: every node it
/// holds, and the columns next to every node it expanded (closer than `steps`).
fn chunks_read(g: &RouteGraph, field: &FxHashMap<usize, u32>, steps: u32) -> BTreeSet<usize> {
    let (w, d) = (g.width(), g.depth());
    let mut out = BTreeSet::new();
    for (&i, &st) in field {
        let f = g.faces[i];
        out.insert(chunk(w, f.x, f.z));
        if st < steps {
            for (x, z) in next_columns(w, d, f.x, f.z) {
                out.insert(chunk(w, x, z));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Route-field keys on stamped graphs, as `Fauna::routes` stamps them.

/// A flat 40 × 40 floor (2 × 2 route chunks, the far ones partial: x and z in 32..40; the
/// edge rows z = 0 and 39 hold no node), the Veilhound's terrain on it, and graphs stamped as `Fauna::routes` stamps them (plan §3.6):
/// a built graph fresh, a re-wet one derived with the flipped nodes' chunks bumped and its
/// numbering kept.
struct Bench {
    terrain: RouteTerrain,
    v: Versions,
    fauna: Fauna,
    w: u32,
    d: u32,
}

const FLOOR: u32 = 3;

impl Bench {
    fn new() -> Bench {
        let (w, d) = (40, 40);
        let world = ground(w, d, 14, |_, _| FLOOR);
        let c = FaunaConfig::default();
        let terrain = c.walking_terrain(&world.view(), c.founder(VH));
        // The map's first and last rows are too near its edge to stand on.
        let on = |z: u32| (1..d - 1).contains(&z);
        assert_eq!(terrain.shape.faces.len(), (w * (d - 2)) as usize, "fixture: one node per column off the edge rows");
        assert!((0..w).all(|x| (1..d - 1).all(|z| terrain.shape.face(s(x, FLOOR, z)).is_some())), "fixture: a node on every column off the edge rows");
        assert!(terrain.shape.faces.iter().all(|f| f.y == FLOOR), "fixture: every node on the floor");
        let whole = terrain.whole();
        for i in 0..whole.faces.len() {
            let f = whole.faces[i];
            let mut got: Vec<(u32, u32)> = whole.neighbours(i).map(|j| (whole.faces[j].x, whole.faces[j].z)).collect();
            let mut want: Vec<(u32, u32)> = next_columns(w, d, f.x, f.z).into_iter().filter(|&(_, z)| on(z)).collect();
            got.sort_unstable();
            want.sort_unstable();
            assert_eq!(got, want, "fixture: {f:?} joins the four columns next to it and no other");
        }
        Bench { terrain, v: Versions::default(), fauna: Fauna::new(c), w, d }
    }

    fn node(&self, (x, z): (u32, u32)) -> usize {
        self.terrain.shape.face(s(x, FLOOR, z)).expect("fixture: a floor node")
    }

    /// A built graph with columns `masked` masked, freshly stamped.
    fn graph(&mut self, masked: &[(u32, u32)]) -> Arc<RouteGraph> {
        let mut keep = vec![true; self.terrain.shape.faces.len()];
        for &col in masked {
            keep[self.node(col)] = false;
        }
        let mut g = self.terrain.graph(&keep);
        g.stamp = Some(Arc::new(Stamp::fresh(&mut self.v, self.w, self.d)));
        Arc::new(g)
    }

    /// `from` with columns `flips` masked (`true`) or unmasked, stamped as a flip is.
    fn flip(&mut self, from: &Arc<RouteGraph>, flips: &[((u32, u32), bool)]) -> Arc<RouteGraph> {
        let nodes: Vec<(u32, bool)> = flips.iter().map(|&(col, m)| (self.node(col) as u32, m)).collect();
        let (mut g, _) = from.rewet(&nodes);
        let w = self.w;
        let dirty = flips.iter().map(|&((x, z), _)| chunk(w, x, z));
        g.stamp = Some(Arc::new(from.stamp.as_deref().expect("a stamped graph").derived(&mut self.v, dirty, None)));
        Arc::new(g)
    }

    /// Cache `which`'s field for `id` to column `goal` of `g` out to `steps`, and whether
    /// it took a search.
    fn ask(&mut self, which: FieldCache, g: &Arc<RouteGraph>, id: u64, goal: (u32, u32), steps: u32) -> (Arc<FxHashMap<usize, u32>>, bool) {
        let at = g.face(s(goal.0, FLOOR, goal.1)).expect("the goal is a node");
        let before = field_stats(&self.fauna, which).builds;
        let field = self.fauna.route_field(which, g, id, at, steps);
        (field, field_stats(&self.fauna, which).builds > before)
    }

    fn fresh(&self, g: &RouteGraph, goal: (u32, u32), steps: u32) -> FxHashMap<usize, u32> {
        g.distances(g.face(s(goal.0, FLOOR, goal.1)).expect("the goal is a node"), steps)
    }
}

/// A hunter's field out to 6 steps from (10, 10), all in chunk 0: flips in chunks 1, 2 and
/// 3 (one at a time, on top of each other) leave it served without a search and equal to a
/// fresh search; a flip in chunk 0 outside its reach makes it search again (the chunk is
/// the unit); a flip inside it makes it search again and finds the new field. Catches a
/// field kept across a change in a chunk it read, and a field dropped for a change in a
/// chunk it never read (no reuse at all).
#[test]
fn a_bounded_field_holds_across_flips_outside_the_chunks_it_read() {
    let mut b = Bench::new();
    let (goal, steps) = ((10, 10), 6);
    let mut g = b.graph(&[]);
    let (field, built) = b.ask(FieldCache::Hunt, &g, 1, goal, steps);
    assert!(built, "the first ask searches");
    assert_eq!(chunks_read(&g, &field, steps), BTreeSet::from([0]), "fixture: the search read chunk 0 alone");
    for (k, col) in [(36, 10), (10, 36), (36, 36)].into_iter().enumerate() {
        g = b.flip(&g, &[(col, true)]);
        let (got, built) = b.ask(FieldCache::Hunt, &g, 1, goal, steps);
        assert!(!built, "flip {k} at {col:?} (chunk {}) is outside the chunks the field read: served without a search", chunk(b.w, col.0, col.1));
        assert_eq!(*got, b.fresh(&g, goal, steps), "flip {k}: the served field is a fresh search's");
    }
    g = b.flip(&g, &[((28, 28), true)]);
    let (got, built) = b.ask(FieldCache::Hunt, &g, 1, goal, steps);
    assert!(built, "a flip in chunk 0, which the field read, makes it search again");
    assert_eq!(*got, b.fresh(&g, goal, steps));
    let before = got;
    g = b.flip(&g, &[((11, 10), true)]);
    let fresh = b.fresh(&g, goal, steps);
    assert_ne!(*before, fresh, "fixture: masking a node next to the goal changes the field");
    let (got, built) = b.ask(FieldCache::Hunt, &g, 1, goal, steps);
    assert!(built, "a flip inside the field makes it search again");
    assert_eq!(*got, fresh);
    assert_eq!(field_stats(&b.fauna, FieldCache::Hunt).kept, 3, "the three flips outside were served as kept");
}

/// A masked node next to a node the search expanded is read there (refused), so unmasking
/// it must make the field search again even though no node of the field lies in its chunk.
/// Each case puts the expanded node one step short of the field's reach (so its neighbours
/// are read and no further node is), with a masked wall in the next column or row:
/// - across the border between chunk 0 and chunk 1 (x = 31 | 32);
/// - across the ring's wrap (x = 0 | 39, chunk 0 | 1);
/// - across the seam out of a partial chunk (x = 39 | 0: the map is 40 wide, so the last
///   chunk holds 8 columns and the next column is chunk 0's);
/// - across a z border (z = 31 | 32, chunk 0 | 2).
///
/// Catches neighbours left out of the chunks read, the wrap taken as a clamp, the seam's
/// next column taken as x = 40 (still the partial chunk), a z neighbour left out, and only
/// nodes at least two short of the reach treated as expanded.
#[test]
fn a_masked_neighbour_of_an_expanded_node_is_read_across_borders_wraps_and_seams() {
    struct Case {
        what: &'static str,
        goal: (u32, u32),
        steps: u32,
        wall: Vec<(u32, u32)>,
        open: (u32, u32),
    }
    let cols = |x: u32| (1..39).map(move |z| (x, z)).collect::<Vec<_>>();
    let rows = |z: u32| (0..40).map(move |x| (x, z)).collect::<Vec<_>>();
    let cases = [
        Case { what: "chunk border", goal: (20, 10), steps: 12, wall: cols(32), open: (32, 10) },
        Case { what: "the ring's wrap", goal: (6, 10), steps: 7, wall: cols(39), open: (39, 10) },
        Case { what: "a partial chunk's seam", goal: (38, 10), steps: 2, wall: cols(0), open: (0, 10) },
        Case { what: "z border", goal: (10, 28), steps: 4, wall: rows(32), open: (10, 32) },
    ];
    for (id, case) in cases.iter().enumerate() {
        let mut b = Bench::new();
        let id = id as u64 + 1;
        let g = b.graph(&case.wall);
        let (field, built) = b.ask(FieldCache::Hunt, &g, id, case.goal, case.steps);
        assert!(built, "{}: the first ask searches", case.what);
        let open_chunk = chunk(b.w, case.open.0, case.open.1);
        assert!(
            field.keys().all(|&i| chunk(b.w, g.faces[i].x, g.faces[i].z) != open_chunk),
            "{}: fixture: no node of the field is in the opened column's chunk {open_chunk}",
            case.what
        );
        let border = next_columns(b.w, b.d, case.open.0, case.open.1)
            .into_iter()
            .find(|&c| field.get(&b.node(c)).is_some_and(|&st| st + 1 == case.steps))
            .unwrap_or_else(|| panic!("{}: fixture: a node next to the opened column one step short of the reach", case.what));
        let g1 = b.flip(&g, &[(case.open, false)]);
        let fresh = b.fresh(&g1, case.goal, case.steps);
        assert!(fresh.contains_key(&b.node(case.open)), "{}: fixture: the opened node joins the field (next to {border:?})", case.what);
        let (got, built) = b.ask(FieldCache::Hunt, &g1, id, case.goal, case.steps);
        assert!(built, "{}: the opened node's chunk was read through {border:?}: search again", case.what);
        assert_eq!(*got, fresh, "{}: the field is a fresh search's", case.what);
    }
}

/// Unbounded fields (a den's, a pack's whole-graph field) hold on the lineage graph's
/// version: served on the same graph, searched again after a flip anywhere, while a
/// bounded pack field far from the flip is served. Catches a whole-graph field keyed on
/// chunks (a field that reads every chunk kept after a change in one) and the pack cache's
/// bounded and whole fields mixed up.
#[test]
fn unbounded_fields_are_dropped_on_any_graph_change() {
    let mut b = Bench::new();
    let goal = (10, 10);
    let g0 = b.graph(&[]);
    let asks = [(FieldCache::Den, 1, u32::MAX), (FieldCache::Pack, 2, u32::MAX), (FieldCache::Pack, 3, 6)];
    for &(which, id, steps) in &asks {
        let (_, built) = b.ask(which, &g0, id, goal, steps);
        assert!(built, "{which:?} {id}: the first ask searches");
    }
    for &(which, id, steps) in &asks {
        let (got, built) = b.ask(which, &g0, id, goal, steps);
        assert!(!built, "{which:?} {id}: the same graph serves it");
        assert_eq!(*got, b.fresh(&g0, goal, steps));
    }
    let g1 = b.flip(&g0, &[((36, 36), true)]);
    for &(which, id, steps) in &asks {
        let (got, built) = b.ask(which, &g1, id, goal, steps);
        assert_eq!(built, steps == u32::MAX, "{which:?} {id} (steps {steps}): searched again exactly when unbounded");
        assert_eq!(*got, b.fresh(&g1, goal, steps), "{which:?} {id}");
    }
}

/// A graph with no versions (one `rewet` hands back, or one built from the world) shares no
/// field with another graph, even one equal to it: a field cached on a stamped graph is
/// searched again on an unstamped equal graph, and one cached on the unstamped graph is
/// searched again on a stamped graph with the first graph's very versions. Catches a missing
/// stamp read as "no change".
#[test]
fn a_graph_without_versions_shares_no_field() {
    let mut b = Bench::new();
    let goal = (10, 10);
    let g0 = b.graph(&[]);
    b.ask(FieldCache::Hunt, &g0, 1, goal, 6);
    let bare = Arc::new(g0.rewet(&[]).0);
    assert!(bare.stamp.is_none(), "fixture: a re-wet graph has no versions until its owner stamps it");
    let (got, built) = b.ask(FieldCache::Hunt, &bare, 1, goal, 6);
    assert!(built, "an unstamped graph: search again");
    assert_eq!(*got, b.fresh(&bare, goal, 6));
    let restamped = Arc::new({
        let mut g = (*bare).clone();
        g.stamp = g0.stamp.clone();
        g
    });
    let (_, built) = b.ask(FieldCache::Hunt, &restamped, 1, goal, 6);
    assert!(built, "a field found on an unstamped graph holds on that graph alone");
}

// ---------------------------------------------------------------------------------------
// Through `Fauna::routes`: flips and digs in a world.

/// The goal and reach of the hunter fields asked below.
const STEPS: u32 = 6;

/// Hunter `id`'s field to face `goal` on the Veilhound's graph as `fauna` hands it out,
/// out to [`STEPS`]: the graph, the field, whether it took a search, and a fresh search.
fn hunt(fauna: &mut Fauna, world: &World, id: u64, goal: Site) -> (Arc<RouteGraph>, Arc<FxHashMap<usize, u32>>, bool, FxHashMap<usize, u32>) {
    let view = world.view();
    let g = fauna.routes(&view, VH);
    let at = g.face(goal).expect("the goal is a node");
    let before = field_stats(fauna, FieldCache::Hunt).builds;
    let field = fauna.hunt_path(&g, id, at, STEPS);
    let built = field_stats(fauna, FieldCache::Hunt).builds > before;
    let fresh = g.distances(at, STEPS);
    (g, field, built, fresh)
}

/// A world tick: the world stepped, the layer's clock on.
fn tick(world: &mut World, fauna: &mut Fauna) {
    world.step_with(1);
    fauna.tick += 1;
}

/// Pits 4 deep (floors at y = 1 in ground topped at y = 5), filled to the rim: 0.5 m of
/// water, deeper than the Veilhound wades.
fn flood(world: &mut World, xs: std::ops::Range<u32>, zs: std::ops::Range<u32>) {
    for z in zs {
        for x in xs.clone() {
            for y in 2..=5 {
                add(world, x, y, z, 1.0);
            }
        }
    }
}

fn in_rect(x: u32, z: u32, r: &(std::ops::Range<u32>, std::ops::Range<u32>)) -> bool {
    r.0.contains(&x) && r.1.contains(&z)
}

/// Floods in a world 72 × 40 (3 × 2 route chunks, the third column of chunks partial) read
/// through `Fauna::routes`: a pit in chunk 1 and one in the partial corner chunk 5 leave a
/// hunter's field in chunk 0 served, equal to a fresh search, while a den's whole-graph
/// field is searched again each time; a pit in chunk 0 (beyond the hunter's reach) makes
/// the hunter's field search again. Catches the flipped nodes' chunks taken from the wrong
/// numbering or the wrong map width (the partial chunk), a flip that bumps no chunk, and a
/// flip that bumps every chunk.
#[test]
fn floods_read_through_routes_keep_the_fields_whose_chunks_hold() {
    let (w, d) = (72, 40);
    let pits = [(40..48, 8..16), (66..70, 34..38), (20..28, 22..30)];
    let mut world = ground(w, d, 12, |x, z| if pits.iter().any(|r| in_rect(x, z, r)) { 1 } else { 5 });
    assert_eq!([chunk(w, 40, 8), chunk(w, 66, 34), chunk(w, 20, 22)], [1, 5, 0], "fixture: the pits' chunks");
    let mut c = FaunaConfig::default();
    // Every tick, as before FAUNA-MAPS M3: these checks hold the kept graph to a fresh build at
    // every read; the clock's staleness has its own tests (`route_water_clock_tests`).
    c.teachers.route_water_every_s = 0.0;
    assert!(wade_of(&c, VH) < 0.45, "fixture: 0.5 m of water is deeper than the Veilhound wades");
    let mut fauna = Fauna::new(c);
    world.step_with(1);
    let goal = s(8, 5, 8);
    let (g, field, built, _) = hunt(&mut fauna, &world, 1, goal);
    assert!(built);
    assert_eq!(chunks_read(&g, &field, STEPS), BTreeSet::from([0]), "fixture: the hunter's search read chunk 0 alone");
    let den = |fauna: &mut Fauna, g: &Arc<RouteGraph>| {
        let before = field_stats(fauna, FieldCache::Den).builds;
        let at = g.face(goal).expect("a node");
        let f = fauna.route_field(FieldCache::Den, g, 9, at, u32::MAX);
        assert_eq!(*f, g.distances(at, u32::MAX), "the den's field is a fresh search's");
        field_stats(fauna, FieldCache::Den).builds > before
    };
    assert!(den(&mut fauna, &g));
    let mut last = g;
    for (k, pit) in pits.iter().enumerate() {
        flood(&mut world, pit.0.clone(), pit.1.clone());
        tick(&mut world, &mut fauna);
        let (g, field, built, fresh) = hunt(&mut fauna, &world, 1, goal);
        assert!(!Arc::ptr_eq(&g, &last), "fixture: flooding pit {k} changes the Veilhound's graph");
        let floor = g.faces.iter().position(|&f| f == s(pit.0.start, 1, pit.1.start)).expect("fixture: the pit floor is a terrain node");
        assert!(!g.is_node(floor), "fixture: pit {k}'s floor is masked");
        assert_eq!(built, k == 2, "pit {k} (chunk {}): the hunter's field searches again exactly when its chunk 0 changed", chunk(w, pit.0.start, pit.1.start));
        assert_eq!(*field, fresh, "pit {k}: the hunter's field is a fresh search's");
        assert!(den(&mut fauna, &g), "pit {k}: the den's whole-graph field is searched again");
        last = g;
    }
}

/// Ground topped at y = 5 with a terrace one lower over x 6..15, z 4..13 (all in chunk 0),
/// 72 × 40, and pit `pit` (floor at y = 1).
fn terrace_world(pit: Option<(std::ops::Range<u32>, std::ops::Range<u32>)>) -> World {
    ground(72, 40, 12, move |x, z| {
        if pit.as_ref().is_some_and(|r| in_rect(x, z, r)) {
            1
        } else if (6..15).contains(&x) && (4..13).contains(&z) {
            4
        } else {
            5
        }
    })
}

/// The terrace's goal: the hunter fields from it hold faces on both layers, so a node keyed
/// before the upper layer's (any new face at y = 4 east of it) moves the upper nodes'
/// numbers and not the goal's.
const TERRACE_GOAL: Site = Site { x: 10, y: 4, z: 8 };

fn assert_terrace_field(g: &RouteGraph, field: &FxHashMap<usize, u32>) {
    assert!(field.keys().any(|&i| g.faces[i].y == 4) && field.keys().any(|&i| g.faces[i].y == 5), "fixture: the field holds faces on both layers");
    assert_eq!(chunks_read(g, field, STEPS), BTreeSet::from([0]), "fixture: the search read chunk 0 alone");
}

/// A dig in chunk 1 (a face lowered a layer) moves the node numbering under a field that
/// read chunk 0 alone: it is served renumbered, without a search, equal to a fresh search
/// on the new numbering; then a dig inside the field makes it search again. Catches a
/// field kept under a moved numbering without renumbering (its upper-layer node numbers
/// name other faces), a renumbering that skips the goal, and a dig under a field missed.
#[test]
fn a_dig_that_moves_the_numbering_renumbers_a_field_its_chunks_kept() {
    let mut world = terrace_world(None);
    let mut fauna = Fauna::new(FaunaConfig::default());
    world.step_with(1);
    let (g0, f0, built, _) = hunt(&mut fauna, &world, 1, TERRACE_GOAL);
    assert!(built);
    assert_terrace_field(&g0, &f0);
    set(&mut world, 50, 5, 20, Material::Air);
    tick(&mut world, &mut fauna);
    let (g1, f1, built, fresh) = hunt(&mut fauna, &world, 1, TERRACE_GOAL);
    let moved = f0.keys().filter(|&&i| g1.face(g0.faces[i]) != Some(i)).count();
    assert!(moved > 0, "fixture: the dig moved the numbers of nodes in the field");
    assert_ne!(*f0, fresh, "fixture: the old field's numbers are not the new field's");
    assert!(!built, "the dig left chunk 0 as it was: the field is served");
    assert_eq!(*f1, fresh, "the served field is renumbered onto the new numbering");
    assert_eq!(field_stats(&fauna, FieldCache::Hunt).renumbered, 1);
    set(&mut world, 12, 4, 9, Material::Air);
    tick(&mut world, &mut fauna);
    let (_, f2, built, fresh) = hunt(&mut fauna, &world, 1, TERRACE_GOAL);
    assert!(built, "a dig under the field makes it search again");
    assert_eq!(*f2, fresh);
}

/// A field two numberings old is searched again, though the chunks it read kept their
/// versions: a dig in chunk 1 moves the field's upper-layer node numbers, the graph is
/// handed out, then a block set on the ground in chunk 3 (a face raised a layer, keyed after
/// every node of the field) moves the numbering again without moving those nodes. A map
/// from the second numbering applied to the first's numbers would leave every number as
/// it is and serve a field naming the wrong faces. Catches a field renumbered through a map
/// from a numbering it was not found on.
#[test]
fn a_field_two_numberings_old_is_searched_again() {
    let mut world = terrace_world(None);
    let mut fauna = Fauna::new(FaunaConfig::default());
    world.step_with(1);
    let (g0, f0, built, _) = hunt(&mut fauna, &world, 1, TERRACE_GOAL);
    assert!(built);
    assert_terrace_field(&g0, &f0);
    set(&mut world, 50, 5, 20, Material::Air);
    tick(&mut world, &mut fauna);
    let g1 = fauna.routes(&world.view(), VH);
    set(&mut world, 20, 6, 36, Material::Rock);
    tick(&mut world, &mut fauna);
    let (g2, f2, built, fresh) = hunt(&mut fauna, &world, 1, TERRACE_GOAL);
    assert!(f0.keys().all(|&i| g1.face(g0.faces[i]).is_some_and(|j| g2.face(g0.faces[i]) == Some(j))), "fixture: the second change keeps the field's faces' numbers");
    assert!(f0.keys().any(|&i| g2.face(g0.faces[i]) != Some(i)), "fixture: the first change moved some of them");
    assert_eq!(g2.face(TERRACE_GOAL), g0.face(TERRACE_GOAL), "fixture: the goal's number never moved");
    assert!(built, "a field two numberings old: search again");
    assert_eq!(*f2, fresh);
}

/// A flip after a dig still renumbers: the dig (chunk 1) moves the numbering and the graph
/// is handed out with no field asked; then a pit in chunk 1 floods (a flip, which keeps the
/// numbering) and the field, still on the numbering before the dig, is asked: served
/// renumbered, equal to a fresh search. Catches the map to the new numbering lost at the
/// next flip (every field the dig left valid searched again after the first flood).
#[test]
fn a_flip_after_a_dig_still_renumbers_a_field() {
    let pit = (40..48, 8..16);
    let mut world = terrace_world(Some(pit.clone()));
    let mut c = FaunaConfig::default();
    // Every tick, as before FAUNA-MAPS M3: these checks hold the kept graph to a fresh build at
    // every read; the clock's staleness has its own tests (`route_water_clock_tests`).
    c.teachers.route_water_every_s = 0.0;
    assert!(wade_of(&c, VH) < 0.45, "fixture: 0.5 m of water is deeper than the Veilhound wades");
    let mut fauna = Fauna::new(c);
    world.step_with(1);
    let (g0, f0, built, _) = hunt(&mut fauna, &world, 1, TERRACE_GOAL);
    assert!(built);
    assert_terrace_field(&g0, &f0);
    set(&mut world, 50, 5, 20, Material::Air);
    tick(&mut world, &mut fauna);
    let g1 = fauna.routes(&world.view(), VH);
    flood(&mut world, pit.0.clone(), pit.1.clone());
    tick(&mut world, &mut fauna);
    let (g2, f2, built, fresh) = hunt(&mut fauna, &world, 1, TERRACE_GOAL);
    assert!(!Arc::ptr_eq(&g1, &g2), "fixture: the flood changed the graph");
    assert_ne!(*f0, fresh, "fixture: the field's numbers moved");
    assert!(!built, "the dig and the flood left chunk 0 as it was: served");
    assert_eq!(*f2, fresh, "renumbered onto the numbering after the dig");
}

/// An edit only under masked nodes (a deep pond's floor raised a cell at x = 44, the water
/// still too deep) moves the terrain's numbering and keeps the live graph's `Arc`, with
/// its twin on the new numbering; then a block set on the ground in chunk 4 (a face raised a
/// layer) moves the numbering again. A field from a dry pit floor across the ring's seam (x
/// 66..72 and 0..6, chunks 2 and 0; its goal keyed before the raised face, its far side
/// after, so the first move shifts the far side's numbers and not the goal's, and the block
/// shifts none of the field's) was found on the numbering
/// before both: it is searched again, and is a fresh search's. Catches the next change's
/// versions derived from the kept `Arc`'s stamp instead of its twin's (the map from the
/// twin's numbering labelled as one from the field's: the field served with its far side's
/// numbers one off, and the raise's chunk bump lost).
#[test]
fn a_change_after_an_edit_under_masked_nodes_derives_from_the_twins_numbering() {
    let pond = (40..48, 8..16);
    let dry = |x: u32, z: u32| (x >= 66 || x < 6) && (4..16).contains(&z);
    let mut world = ground(72, 40, 12, |x, z| if in_rect(x, z, &pond) || dry(x, z) { 1 } else { 5 });
    let c = FaunaConfig::default();
    assert!(wade_of(&c, VH) < 3.0 * V - 0.01, "fixture: water three cells deep is deeper than the Veilhound wades");
    flood(&mut world, pond.0.clone(), pond.1.clone());
    world.step_with(1);
    let mut fauna = Fauna::new(c);
    let (goal, steps) = (s(2, 1, 10), 5);
    let g0 = fauna.routes(&world.view(), VH);
    let at = g0.face(goal).expect("the dry pit's floor is a node");
    let f0 = fauna.hunt_path(&g0, 1, at, steps);
    assert_eq!(chunks_read(&g0, &f0, steps), BTreeSet::from([0, 2]), "fixture: the field read chunks 0 and 2 alone");
    set(&mut world, 44, 2, 12, Material::Rock);
    tick(&mut world, &mut fauna);
    let g1 = fauna.routes(&world.view(), VH);
    assert!(Arc::ptr_eq(&g0, &g1), "fixture: the raise under the pond leaves the live graph's Arc");
    let twin = fauna.pack_routes[&VH.index()].shaped.clone().expect("fixture: the kept graph has a twin on the new numbering");
    assert!(f0.keys().any(|&i| twin.face(g0.faces[i]) != Some(i)), "fixture: the raise moved some of the field's numbers");
    set(&mut world, 50, 6, 36, Material::Rock);
    tick(&mut world, &mut fauna);
    let g2 = fauna.routes(&world.view(), VH);
    let bad: Vec<_> = f0.keys().map(|&i| g0.faces[i]).filter(|&f| twin.face(f) != g2.face(f)).map(|f| (f, twin.face(f), g2.face(f), g0.face(f))).take(5).collect();
    assert!(bad.is_empty(), "fixture: the dig left the field's numbers as the twin had them: {bad:?}");
    let at = g2.face(goal).expect("a node");
    assert_eq!(Some(at), g0.face(goal), "fixture: the goal's number never moved");
    let before = field_stats(&fauna, FieldCache::Hunt).builds;
    let f2 = fauna.hunt_path(&g2, 1, at, steps);
    assert_eq!(*f2, g2.distances(at, steps), "the field is a fresh search's");
    assert!(field_stats(&fauna, FieldCache::Hunt).builds > before, "a field two numberings old: search again");
}

/// A flood that drains back (a one-face hollow in chunk 1 with a soil floor, filled just
/// past the shallowest wader's wade depth, read from the config) brings back the graph
/// before, with its versions: a hunter's field in chunk 0 is served at every change, the
/// swap back included; a field that read the hollow's chunk and a den's whole-graph field
/// search again at each. Catches the graph brought back with new versions (every field
/// dropped for a change undone) and a field kept across the swap that read the hollow.
#[test]
fn a_flood_undone_keeps_the_fields_whose_chunks_still_hold() {
    let (w, d, h) = (72, 24, 12);
    let top = 6;
    let hollow = (50u32, 12u32);
    assert_eq!(chunk(w, hollow.0, hollow.1), 1, "fixture: the hollow is in chunk 1");
    let c = FaunaConfig::default();
    let probe = {
        let mut p = ground(w, d, h, |_, _| top);
        set(&mut p, hollow.0, top, hollow.1, Material::Air);
        p
    };
    let (lineage, wade) = Founder::ALL
        .iter()
        .map(|&f| (f, wade_of(&c, f)))
        .filter(|&(f, wade)| wade > 0.0 && wade.is_finite() && c.walking_graph(&probe.view(), c.founder(f)).face(s(hollow.0, top - 1, hollow.1)).is_some())
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("fixture: some wader stands in a one-face hollow");
    let cells = (wade / V).floor() as u32 + 1;
    assert!(top > cells + 1, "fixture: the hollow is shallower than the ground ({cells} cells for {lineage:?})");
    let mut world = ground(w, d, h, |_, _| top);
    for y in top - cells + 1..=top {
        set(&mut world, hollow.0, y, hollow.1, Material::Air);
    }
    set(&mut world, hollow.0, top - cells, hollow.1, Material::Soil);
    set(&mut world, hollow.0, top - cells - 1, hollow.1, Material::Soil);
    world.step_with(1);
    let mut fauna = Fauna::new(c);
    let near = s(8, top, 8);
    let by_hollow = s(40, top, 12);
    let ask = |fauna: &mut Fauna, world: &World, which: FieldCache, id: u64, goal: Site, steps: u32| {
        let g = fauna.routes(&world.view(), lineage);
        let at = g.face(goal).expect("a node");
        let before = field_stats(fauna, which).builds;
        let f = fauna.route_field(which, &g, id, at, steps);
        assert_eq!(*f, g.distances(at, steps), "{which:?} {id}: a fresh search's field");
        (g, field_stats(fauna, which).builds > before, f)
    };
    let (g0, _, f) = ask(&mut fauna, &world, FieldCache::Hunt, 1, near, STEPS);
    assert_eq!(chunks_read(&g0, &f, STEPS), BTreeSet::from([0]), "fixture: the near field read chunk 0 alone");
    let (_, _, f) = ask(&mut fauna, &world, FieldCache::Hunt, 2, by_hollow, 12);
    assert!(chunks_read(&g0, &f, 12).contains(&1), "fixture: the field by the hollow read its chunk");
    ask(&mut fauna, &world, FieldCache::Den, 3, near, u32::MAX);
    let mut left = (wade + 0.003) / V;
    for y in top - cells + 1..=top {
        add(&mut world, hollow.0, y, hollow.1, left.min(1.0));
        left = (left - 1.0).max(0.0);
    }
    let reuses0 = fauna.route_stats().reuses;
    let (mut last, mut changes) = (g0, 0);
    for t in 0..60 {
        tick(&mut world, &mut fauna);
        let g = fauna.routes(&world.view(), lineage);
        if Arc::ptr_eq(&g, &last) {
            continue;
        }
        changes += 1;
        let (_, built, _) = ask(&mut fauna, &world, FieldCache::Hunt, 1, near, STEPS);
        assert!(!built, "tick {t}: the near field's chunk held: served");
        let (_, built, _) = ask(&mut fauna, &world, FieldCache::Hunt, 2, by_hollow, 12);
        assert!(built, "tick {t}: the field by the hollow read the flipped chunk: search again");
        let (_, built, _) = ask(&mut fauna, &world, FieldCache::Den, 3, near, u32::MAX);
        assert!(built, "tick {t}: the den's whole-graph field: search again");
        last = g;
        if fauna.route_stats().reuses > reuses0 {
            break;
        }
    }
    assert!(fauna.route_stats().reuses > reuses0, "fixture: {lineage:?}'s graph changed back to the one before ({changes} changes)");
    assert!(changes >= 2, "fixture: a flood and its undoing");
}

// ---------------------------------------------------------------------------------------
// Pups' fields.

/// A flat floor 40 × 40 (2 × 2 chunks), the den at (8, 8) in chunk 0 and a patch of water in
/// chunk 1 (x 34..38, z 10..14: across the x border, not the z one).
const PUP_FLOOR: u32 = 2;
const PATCH: (std::ops::Range<u32>, std::ops::Range<u32>) = (34..38, 10..14);

fn pup_world() -> World {
    ground(40, 40, 12, |_, _| PUP_FLOOR)
}

/// The patch's water exactly `depth_m` deep (topped up; under one cell).
fn patch_water(world: &mut World, depth_m: f64) {
    assert!(depth_m < V, "fixture: one cell holds it");
    for z in PATCH.1.clone() {
        for x in PATCH.0.clone() {
            let have = world.view().water_depth_m(i64::from(x), PUP_FLOOR, z);
            if depth_m > have {
                add(world, x, PUP_FLOOR + 1, z, (depth_m - have) / V);
            }
        }
    }
    for z in PATCH.1.clone() {
        for x in PATCH.0.clone() {
            let got = world.view().water_depth_m(i64::from(x), PUP_FLOOR, z);
            assert!((got - depth_m).abs() < 1e-9, "fixture: ({x}, {z}) holds {got}, not {depth_m}");
        }
    }
}

/// The pups' den field for pack 1 at wade `wade_m`, whether it took a search, and a fresh
/// wading search.
fn pups(fauna: &mut Fauna, world: &World, wade_m: f64) -> (Arc<RouteGraph>, Arc<FxHashMap<usize, u32>>, bool, FxHashMap<usize, u32>) {
    let view = world.view();
    let g = fauna.routes(&view, VH);
    let goal = g.face(s(8, PUP_FLOOR, 8)).expect("the den is a node");
    let before = fauna.route_stats().pup_fields.builds;
    let (g2, field) = fauna.pup_den_path(&view, VH, 1, goal, wade_m);
    assert!(Arc::ptr_eq(&g, &g2));
    let built = fauna.route_stats().pup_fields.builds > before;
    let fresh = crate::pack::wading_field(&view, &g, goal, wade_m);
    (g, field, built, fresh)
}

fn patch_nodes(g: &RouteGraph) -> Vec<usize> {
    let mut out = Vec::new();
    for z in PATCH.1.clone() {
        for x in PATCH.0.clone() {
            out.push(g.face(s(x, PUP_FLOOR, z)).expect("fixture: a patch node"));
        }
    }
    out
}

/// Water shallower than the wade asked on chunk 1, where no node was refused, then topped
/// up past it (still within the grown body's wade, so the graph is the same): the field is
/// searched again and leaves the patch out. The chunk's deepest water is what shows it.
/// Catches a chunk with no refused node passed without its deepest water read, and that
/// water read off another chunk (x and z swapped, the patch's chunk 1 read as the dry
/// chunk 2).
#[test]
fn water_past_the_wade_on_a_chunk_with_no_refused_node_drops_a_pups_field() {
    let c = FaunaConfig::default();
    let adult = wade_of(&c, VH);
    let (shallow, wade, deep) = (0.25 * V, 0.5 * V, 0.75 * V);
    assert!(deep < adult, "fixture: the deeper water is still waded by a grown body");
    assert_eq!(chunk(40, PATCH.0.start, PATCH.1.start), 1, "fixture: the patch is in chunk 1");
    let mut world = pup_world();
    patch_water(&mut world, shallow);
    let mut fauna = Fauna::new(c);
    let (g0, field, built, fresh) = pups(&mut fauna, &world, wade);
    assert!(built);
    assert_eq!(*field, fresh);
    assert_eq!(field.len(), g0.node_count(), "fixture: every node waded, none refused");
    fauna.tick += 1;
    let (g1, field, built, fresh) = pups(&mut fauna, &world, wade);
    assert!(Arc::ptr_eq(&g0, &g1) && !built, "nothing changed: served");
    assert_eq!(*field, fresh);
    patch_water(&mut world, deep);
    fauna.tick += 1;
    let (g2, field, built, fresh) = pups(&mut fauna, &world, wade);
    assert!(Arc::ptr_eq(&g0, &g2), "fixture: water a grown body wades leaves its graph");
    assert!(patch_nodes(&g2).iter().all(|k| !fresh.contains_key(k)), "fixture: the patch is too deep for the pups now");
    assert!(built, "the patch's water passed the wade: search again");
    assert_eq!(*field, fresh);
}

/// The wade asked moving about the patch's depth (0.5 of a cell; the rest of the floor dry):
/// crossing it either way searches again, moves that cross no judged depth are served, the
/// asked wade going down included (no "cached wade at most the asked" rule), and every
/// field served is a fresh search's. Catches a refused chunk passed on its deepest water
/// (a refused node admitted by a deeper wade missed), a shallower wade served from a deeper
/// one's field, and fields searched again for wade moves that change nothing.
#[test]
fn a_wade_crossing_a_judged_depth_drops_a_pups_field_and_one_crossing_none_keeps_it() {
    let c = FaunaConfig::default();
    let depth = 0.5 * V;
    assert!(depth < wade_of(&c, VH), "fixture: a grown body wades the patch");
    let mut world = pup_world();
    patch_water(&mut world, depth);
    let mut fauna = Fauna::new(c);
    // A tick in, so the graph's water came from the shared read.
    pups(&mut fauna, &world, 0.75 * V);
    fauna.tick += 1;
    let mut admitted = true;
    for (k, (wade, searched)) in [(0.75, false), (0.9, false), (0.6, false), (0.4, true), (0.3, false), (0.45, false), (0.55, true), (0.7, false)].into_iter().enumerate() {
        let (g, field, built, fresh) = pups(&mut fauna, &world, wade * V);
        let waded = patch_nodes(&g).iter().all(|n| fresh.contains_key(n));
        assert_eq!(waded, wade * V >= depth, "fixture: ask {k}: the patch is waded exactly at a wade past its depth");
        assert_eq!(searched, admitted != waded, "fixture: ask {k}: a search is expected exactly when the wade crossed the depth");
        assert_eq!(built, searched, "ask {k} (wade {wade} of a cell, patch {} m): searched again exactly when it crossed the patch's depth", depth);
        assert_eq!(*field, fresh, "ask {k}: a fresh search's field");
        admitted = waded;
    }
}

// ---------------------------------------------------------------------------------------
// What a terrain change changed.

/// The nodes of `g` on columns in `rect` (x range, z range), in order.
fn nodes_in(g: &RouteGraph, rect: &(std::ops::Range<u32>, std::ops::Range<u32>)) -> BTreeSet<u32> {
    (0..g.faces.len() as u32).filter(|&i| in_rect(g.faces[i as usize].x, g.faces[i as usize].z, rect)).collect()
}

/// `RouteTerrain::changes_from` against a face-by-face comparison of two terrains on a
/// 72 × 70 map (3 × 3 route chunks, the last row and column partial): random ground, then
/// random digs and fills (none in the first two pairs), with masks over small random
/// rectangles that mostly carry over (the same in the first pair). The chunks it lists are
/// exactly those of faces only one terrain has, and of faces both have whose row (as faces,
/// in order) or mask bit differs; it gives no map exactly when the two face lists are the
/// same, and otherwise each old node's node in the new terrain (`u32::MAX` when gone).
/// Catches a mask change missed, rows compared by node number (every chunk a moved number
/// runs through listed), a changed face's chunk missed, a wrong map, and a map handed out
/// for an unmoved numbering. Terrains of different maps are not compared.
#[test]
fn what_a_terrain_change_changed_is_a_face_by_face_comparison() {
    let (w, d, h) = (72, 70, 10);
    let c = FaunaConfig::default();
    let phys = c.founder(VH);
    let (mut moved, mut partial) = (0, 0);
    for seed in 0..8u64 {
        let mut rng = Rng(0x5005_0000 + seed);
        let tops: Vec<u32> = (0..w * d).map(|_| 3 + rng.below(3) as u32).collect();
        let mut world = ground(w, d, h, |x, z| tops[(z * w + x) as usize]);
        let old = c.walking_terrain(&world.view(), phys);
        let edits = if seed < 2 { 0 } else { 1 + rng.below(3) };
        for _ in 0..edits {
            let (x, z) = (rng.below(u64::from(w)) as u32, 2 + rng.below(u64::from(d - 4)) as u32);
            let t = tops[(z * w + x) as usize];
            if rng.below(2) == 0 {
                set(&mut world, x, t, z, Material::Air);
            } else {
                set(&mut world, x, t + 1, z, Material::Rock);
            }
        }
        let new = c.walking_terrain(&world.view(), phys);
        let (a, b) = (&old.shape, &new.shape);
        let rect = |rng: &mut Rng| {
            let (x, z) = (rng.below(u64::from(w - 6)) as u32, rng.below(u64::from(d - 6)) as u32);
            (x..x + 1 + rng.below(5) as u32, z..z + 1 + rng.below(5) as u32)
        };
        let old_deep: Vec<u32> = nodes_in(a, &rect(&mut rng)).into_iter().collect();
        let at_new: FxHashMap<Site, usize> = b.faces.iter().enumerate().map(|(j, &f)| (f, j)).collect();
        let at_old: FxHashMap<Site, usize> = a.faces.iter().enumerate().map(|(i, &f)| (f, i)).collect();
        let mut deep: BTreeSet<u32> = old_deep.iter().filter_map(|&i| at_new.get(&a.faces[i as usize])).map(|&j| j as u32).collect();
        if seed != 0 {
            deep.extend(nodes_in(b, &rect(&mut rng)));
            if let Some(&first) = deep.iter().next() {
                deep.remove(&first);
            }
        }
        let deep: Vec<u32> = deep.into_iter().collect();
        let row = |g: &RouteGraph, i: usize| -> Vec<Site> { g.adj[i].iter().map(|&p| g.faces[p]).collect() };
        let mut want = BTreeSet::new();
        for (i, &f) in a.faces.iter().enumerate() {
            match at_new.get(&f) {
                None => {
                    want.insert(chunk(w, f.x, f.z));
                }
                Some(&j) => {
                    let masked_a = old_deep.binary_search(&(i as u32)).is_ok();
                    let masked_b = deep.binary_search(&(j as u32)).is_ok();
                    if masked_a != masked_b || row(a, i) != row(b, j) {
                        want.insert(chunk(w, f.x, f.z));
                    }
                }
            }
        }
        for f in b.faces.iter() {
            if !at_old.contains_key(f) {
                want.insert(chunk(w, f.x, f.z));
            }
        }
        let map: Vec<u32> = a.faces.iter().map(|f| at_new.get(f).map_or(u32::MAX, |&j| j as u32)).collect();
        let mut dirty = Vec::new();
        let got = new.changes_from(&old, &old_deep, &deep, &mut dirty).expect("two terrains of one map compare");
        let dirty: BTreeSet<usize> = dirty.into_iter().collect();
        assert_eq!(dirty, want, "seed {seed} ({edits} edits): the chunks changed");
        if a.faces == b.faces {
            assert_eq!(got, None, "seed {seed}: the same faces, the same numbers: no map");
        } else {
            assert_eq!(got, Some(map), "seed {seed}: each old node's node");
            moved += 1;
        }
        partial += usize::from(!want.is_empty() && want.len() < 5);
    }
    assert!(moved >= 4, "fixture: most pairs with edits moved the numbering ({moved})");
    assert!(partial >= 4, "fixture: most pairs changed a few of the nine chunks ({partial})");
    let wider = c.walking_terrain(&ground(w + 8, d, h, |_, _| 4).view(), phys);
    let flat = c.walking_terrain(&ground(w, d, h, |_, _| 4).view(), phys);
    assert!(wider.changes_from(&flat, &[], &[], &mut Vec::new()).is_err(), "another map: not compared");
}

// ---------------------------------------------------------------------------------------
// The water read.

/// The depth on support face `(x, y, z)` walked here, cell by cell up the column as
/// `water_depth_m` walks it, stopped once it passes `cap` metres.
fn depth_until(world: &World, x: u32, y: u32, z: u32, cap: f64) -> f64 {
    let view = world.view();
    let c = view.config;
    let mut sum = 0.0;
    for yy in y + 1..c.height {
        if view.is_solid(i64::from(x), yy, z) {
            break;
        }
        let f = view.free[c.index(i64::from(x), yy, z)];
        if !(f > 0.0) {
            break;
        }
        sum += f;
        if sum * c.voxel_m > cap {
            break;
        }
    }
    sum * c.voxel_m
}

/// Every support face with free water over it: the face and its depth summed to `cap`,
/// in face order (column by column, each column ascending).
fn wet_faces_until(world: &World, cap: f64) -> Vec<(Site, f64)> {
    let view = world.view();
    let c = view.config;
    let mut out = Vec::new();
    for z in 0..c.depth {
        for x in 0..c.width {
            for y in 0..c.height.saturating_sub(1) {
                if view.is_support(i64::from(x), y, z) && view.free[c.index(i64::from(x), y + 1, z)] > 0.0 {
                    out.push((s(x, y, z), depth_until(world, x, y, z, cap)));
                }
            }
        }
    }
    out
}

/// Per route chunk, the deepest of `faces`' depths (0 where none).
fn chunk_maxima(world: &World, faces: &[(Site, f64)]) -> Vec<f64> {
    let c = world.view().config;
    let mut out = vec![0.0f64; (c.width.div_ceil(SIDE) * c.depth.div_ceil(SIDE)) as usize];
    for &(f, dep) in faces {
        let k = chunk(c.width, f.x, f.z);
        out[k] = out[k].max(dep);
    }
    out
}

/// A random world of columns with caves under the ground (two or three support faces in a
/// column), floating blocks, columns reaching the top row and one row short of it; water
/// poured on the ground, cave floors, block tops and the top row; stepped once.
fn cave_world(seed: u64, w: u32, d: u32, h: u32) -> World {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig { width: w, height: h, depth: d, voxel_m: V, seed: 3 + seed, ..VoxelConfig::default() });
    let mut pour = Vec::new();
    for z in 0..d {
        for x in 0..w {
            let tall = rng.below(12);
            let top = match tall {
                0 => h - 1,
                1 => h - 2,
                _ => 2 + rng.below(6) as u32,
            };
            for y in 0..=top {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Rock });
            }
            if top + 1 < h {
                pour.push((x, top + 1, z));
            }
            if top >= 5 && rng.below(3) == 0 {
                let a = 2 + rng.below(u64::from(top - 4)) as u32;
                let b = (a + 1 + rng.below(2) as u32).min(top - 1);
                for y in a..=b {
                    set(&mut world, x, y, z, Material::Air);
                }
                pour.push((x, a, z));
            }
            if top + 5 < h - 1 && rng.below(5) == 0 {
                let y = top + 3 + rng.below(u64::from(h - 2 - top - 4)) as u32;
                set(&mut world, x, y, z, Material::Rock);
                pour.push((x, y + 1, z));
            }
        }
    }
    for (x, y, z) in pour {
        if rng.below(2) == 0 {
            continue;
        }
        let cells = 1 + rng.below(3) as u32;
        for k in 0..cells {
            if y + k < h {
                add(&mut world, x, y + k, z, if k + 1 == cells { 0.05 + 0.95 * rng.unit() } else { 1.0 });
            }
        }
    }
    world.step_with(1);
    world
}

/// The read on random cave worlds (37 × 35 and 40 × 40: partial chunks either way)
/// against the definition walked here: for several `(over, cap)` (a wide cap before a
/// narrower one, so a stale maximum would show; one `over` past every depth), the faces listed are exactly those whose
/// depth summed to the cap passes `over`, with that depth, in face order, and each chunk's
/// deepest water is the deepest depth summed to the cap on any of its wet faces, listed
/// or not. Catches the face numbered off its rank among the column's supports, a run
/// summed past a dry or solid cell, the cap tested before adding a cell, a column's top
/// row taken as a face, a chunk's maximum taken only over listed faces, read off the
/// wrong chunk (x and z swapped, the map's width for the chunks across), or kept from the
/// read before.
#[test]
fn the_read_and_its_chunk_maxima_are_the_definitions_on_random_cave_worlds() {
    // Over past every depth first: nothing listed, every chunk's maximum still read.
    let params = [(10.0, f64::INFINITY), (0.0, f64::INFINITY), (0.07, 0.4), (0.0, 0.2), (0.05, 0.05), (0.2, 1.5 * V)];
    let (mut stacked, mut top_row, mut truncated, mut shallow_unlisted) = (0, 0, 0, 0);
    for (k, &(w, d)) in [(37u32, 35u32), (40, 40), (37, 35), (40, 40)].iter().enumerate() {
        let h = [20, 128, 256, 259][k];
        let world = cave_world(0x5005_1000 + k as u64, w, d, h);
        let view = world.view();
        assert!(view.wet_solid_masks().is_some(), "fixture: world {k} reads its water by masks");
        let mut water = RouteWater::new(&view);
        for &(over, cap) in &params {
            water.read(&view, over, cap);
            let all = wet_faces_until(&world, cap);
            let want: Vec<(Site, f64)> = all.iter().copied().filter(|&(_, dep)| dep > over).collect();
            let got = water.wet_faces();
            assert_eq!(got.len(), want.len(), "world {k} over {over} cap {cap}: the faces listed");
            for (g, wnt) in got.iter().zip(&want) {
                assert_eq!(g.0, wnt.0, "world {k} over {over} cap {cap}: the face");
                assert_eq!(g.1.to_bits(), wnt.1.to_bits(), "world {k} over {over} cap {cap}: {:?}'s depth {} against {}", g.0, g.1, wnt.1);
            }
            let maxima = chunk_maxima(&world, &all);
            for (c, &m) in maxima.iter().enumerate() {
                assert_eq!(water.chunk_max(c).to_bits(), m.to_bits(), "world {k} over {over} cap {cap}: chunk {c}'s deepest water {} against {m}", water.chunk_max(c));
            }
            for &(f, dep) in &all {
                let full = view.water_depth_m(i64::from(f.x), f.y, f.z);
                truncated += usize::from(dep < full);
                top_row += usize::from(f.y + 2 == h);
                shallow_unlisted += usize::from(dep <= over && dep > 0.0);
            }
            let mut per_col: FxHashMap<(u32, u32), usize> = FxHashMap::default();
            for &(f, _) in &all {
                *per_col.entry((f.x, f.z)).or_default() += 1;
            }
            stacked += per_col.values().filter(|&&n| n >= 2).count();
        }
    }
    assert!(stacked > 0, "fixture: columns with two wet faces (caves, blocks)");
    assert!(top_row > 0, "fixture: water on the row under the top");
    assert!(truncated > 0, "fixture: depths summed only past the cap");
    assert!(shallow_unlisted > 0, "fixture: wet faces too shallow to list, whose chunk maxima count");
}

/// The explicit scan oracle's chunk maxima are still the
/// per-chunk maxima of `water_depth_m` over the wet faces. Catches the scan's maxima left
/// unset or read off the wrong chunk.
#[test]
fn the_scans_chunk_maxima_are_the_per_chunk_maxima_of_the_depths() {
    let world = cave_world(0x5005_2000, 37, 35, 130);
    let view = world.view();
    assert!(view.wet_solid_masks().is_some(), "fixture: multiword masks");
    let mut water = RouteWater::new(&view);
    water.read_scan(&view, 0.05);
    let all: Vec<(Site, f64)> = wet_faces_until(&world, f64::INFINITY);
    assert!(all.len() > 50, "fixture: wet faces ({})", all.len());
    let maxima = chunk_maxima(&world, &all);
    assert!(maxima.iter().all(|&m| m > 0.0), "fixture: water in every chunk");
    for (c, &m) in maxima.iter().enumerate() {
        assert_eq!(water.chunk_max(c).to_bits(), m.to_bits(), "chunk {c}");
    }
}
