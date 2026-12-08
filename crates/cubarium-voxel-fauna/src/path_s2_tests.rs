//! **PATH-S2: the shared chunked L0** (design/pathfinding-plan-2026-10-18.md §2, §5, §8.2, §9
//! S2), tested apart from the implementation.
//!
//! - Every lineage's graph read off the L0 (terrain, walking, founding, the live graph derived
//!   from the terrain one) is the monolithic build's (the oracle), at 1 and 4 threads, on
//!   fixtures with caves under roofs, walls at the seam (W not a multiple of 32), chunk
//!   borders, partial-depth chunks, a world under one chunk and an aligned 64 × 32 one.
//! - Several climbers share climb edges (one edge, several bits).
//! - Lines narrower than the node disc (none kept) and wider (tight edges decided by the
//!   motor's walk).
//! - Lineages annotated one at a time, in batches and all at once read off identical graphs.
//! - `Fauna::routes`: the L0's first pass is the lineages that asked on the terrain before,
//!   later askers are added once, one terrain build per lineage per change, graphs equal to
//!   the oracle.
//! - The column table: its face set is every support face, and `face()` answers exactly the
//!   graph's own nodes everywhere (chunk borders, the last partial chunk, non-face layers,
//!   x or z out of range, nodes dropped for water).
//!
//! Expected values are the oracle (`raw_monolithic`, through `oracle_for_*`), hand-built
//! site lists, or a model of who asked when; nothing tuned is pinned. Randomness is seeded.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::*;
use crate::{Activity, Fauna, FaunaConfig, Founder, RouteGraph, RouteTerrain};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const V: f64 = 0.125;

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
    fn perm<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i as u64 + 1) as usize);
        }
    }
}

fn s(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

fn set(world: &mut World, x: u32, y: u32, z: u32, m: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
}

// ---------------------------------------------------------------------------------------
// Fixtures.

/// Seeded rolling ground with:
/// - a tall climbable wall on the last column (x = W - 1, beside x = 0 across the seam), and
///   one on x = 31 (beside the chunk border at 32) when the world is that wide;
/// - two caves under rock roofs on pillars (ground under a roof: two faces in one column),
///   one of them across x = 32 and z = 32 where the world reaches them;
/// - a ledge, a raised terrace;
/// - a pond with a deep and a shallow half, filled, so some lineages refuse some faces.
fn world(seed: u64, w: u32, d: u32, h: u32) -> World {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x2545_F491);
    let mut world = World::empty(VoxelConfig { width: w, height: h, depth: d, voxel_m: V, seed, ..VoxelConfig::default() });
    let mut top = vec![3u32; (w * d) as usize];
    for t in top.iter_mut() {
        *t = 3 + u32::from(rng.below(5) == 0);
    }
    // A terrace one or two up.
    let (tx, tz, rise) = (rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32, 1 + rng.below(2) as u32);
    for z in tz..(tz + 6).min(d) {
        for x in tx..tx + 7 {
            top[(z * w + x % w) as usize] += rise;
        }
    }
    // The pond basin: floor 1 on its west half, 2 on its east half, rim at 3.
    let (pw, pd) = (8.min(w - 2), 6.min(d - 2));
    let (px, pz) = (2 + rng.below(u64::from(w - pw - 1)) as u32, 1 + rng.below(u64::from(d - pd - 1)) as u32);
    for z in pz..pz + pd {
        for x in px..px + pw {
            top[(z * w + x) as usize] = if x < px + pw / 2 { 1 } else { 2 };
        }
    }
    for z in 0..d {
        for x in 0..w {
            for y in 0..=top[(z * w + x) as usize] {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
            }
        }
    }
    let in_pond = |x: u32, z: u32| (px..px + pw).contains(&x) && (pz..pz + pd).contains(&z);
    // Walls, tall enough to be climbs, not steps.
    let mut walls = vec![w - 1];
    if w > 32 {
        walls.push(31);
    }
    for wx in walls {
        let hgt = (10 + rng.below(4) as u32).min(h - 8);
        for z in d / 5..d - d / 5 {
            if in_pond(wx, z) {
                continue;
            }
            for y in 1..hgt {
                set(&mut world, wx, y, z, Material::Rock);
            }
        }
    }
    // Caves: a rock roof on corner pillars, the ground under it open.
    let caves = [((w.min(64) / 2).saturating_sub(5), (d / 2).saturating_sub(4), 10u32, 9u32), (rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32, 8, 6)];
    for (k, &(cx, cz, cw, cd)) in caves.iter().enumerate() {
        let cd = cd.min(d - cz);
        let ry = 9 + k as u32 * 3 + rng.below(3) as u32;
        for z in cz..cz + cd {
            for x in cx..cx + cw {
                if !in_pond(x % w, z) {
                    set(&mut world, x % w, ry, z, Material::Rock);
                }
            }
        }
        for (x, z) in [(cx, cz), (cx + cw - 1, cz), (cx, cz + cd - 1), (cx + cw - 1, cz + cd - 1)] {
            if !in_pond(x % w, z) {
                for y in 1..ry {
                    set(&mut world, x % w, y, z, Material::Rock);
                }
            }
        }
    }
    // A ledge.
    let (lx, lz) = (rng.below(u64::from(w)) as u32, rng.below(u64::from(d.saturating_sub(3)).max(1)) as u32);
    for z in lz..(lz + 3).min(d) {
        for x in lx..lx + 4 {
            if !in_pond(x % w, z) {
                set(&mut world, x % w, 7, z, Material::Rock);
            }
        }
    }
    // Water: two layers over the deep half, one over the shallow half (up to the rim).
    for z in pz..pz + pd {
        for x in px..px + pw {
            let floor = top[(z * w + x) as usize];
            for y in floor + 1..=3 {
                world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: V * V * V });
            }
        }
    }
    world.step_with(1);
    world
}

/// The seam world: W = 45 (the last chunk 13 columns wide), D = 40 (the last chunk row 8
/// deep), walls on x = 44 and x = 31, a cave across x = 32 and z = 32.
fn seam_world() -> World {
    world(1, 45, 40, 36)
}

/// W and D under one chunk.
fn small_world() -> World {
    world(2, 20, 12, 32)
}

/// Two whole chunks.
fn aligned_world() -> World {
    world(3, 64, 32, 36)
}

fn climbers() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].climbs_walls = true;
    }
    c
}

fn same(a: &RouteGraph, b: &RouteGraph, what: &str) {
    if let Some(d) = a.differs_from(b) {
        panic!("{what}: {d}");
    }
}

/// What a fixture's graphs exercised, so a passing equality is known to have covered it.
#[derive(Default, Debug)]
struct Seen {
    climb_entries: usize,
    seam_climbs: usize,
    seam_entries: usize,
    border_entries: usize,
    stacked_columns: usize,
    dropped_for_water: usize,
}

fn tally(g: &RouteGraph, mutual: u32, seen: &mut Seen) {
    for i in 0..g.faces.len() {
        let a = g.faces[i];
        for j in g.neighbours(i) {
            let b = g.faces[j];
            seen.climb_entries += usize::from(a.y.abs_diff(b.y) > mutual);
            seen.seam_climbs += usize::from(a.y.abs_diff(b.y) > mutual && a.x.abs_diff(b.x) > 1);
            seen.seam_entries += usize::from(a.x.abs_diff(b.x) > 1);
            seen.border_entries += usize::from(a.x / CHUNK != b.x / CHUNK || a.z / CHUNK != b.z / CHUNK);
        }
    }
    let mut cols: HashMap<(u32, u32), usize> = HashMap::new();
    for f in g.faces.iter() {
        *cols.entry((f.x, f.z)).or_default() += 1;
    }
    seen.stacked_columns += cols.values().filter(|&&n| n > 1).count();
}

/// Every lineage of `c` on `world`: the L0's terrain graphs (all lineages in one pass, 1 and
/// 4 threads), walking, founding and derived live graphs against the monolithic build.
fn check_against_oracle(world: &World, c: &FaunaConfig, what: &str) -> Seen {
    let view = world.view();
    let all: Vec<_> = Founder::ALL.iter().map(|&f| c.founder(f)).collect();
    let (clear, line) = (c.route_clearance_m, c.route_line_clearance_m);
    let (t1, _) = RouteTerrain::for_walking_all(&view, &all, clear, line, 1);
    let (t4, _) = RouteTerrain::for_walking_all(&view, &all, clear, line, 4);
    let mut seen = Seen::default();
    for (k, &f) in Founder::ALL.iter().enumerate() {
        let phys = c.founder(f);
        let at = format!("{what} {f:?}");
        let oracle_terrain = RouteTerrain::oracle_for_walking(&view, phys, clear, line).whole();
        same(&t1[k].whole(), &oracle_terrain, &format!("{at}: terrain, 1 thread"));
        same(&t4[k].whole(), &oracle_terrain, &format!("{at}: terrain, 4 threads"));
        same(&RouteTerrain::for_walking(&view, phys, clear, line).whole(), &oracle_terrain, &format!("{at}: terrain alone"));
        let oracle_walk = RouteGraph::oracle_for_walking(&view, phys, clear, line);
        same(&RouteGraph::for_walking(&view, phys, clear, line), &oracle_walk, &format!("{at}: walking"));
        for t in [&t1[k], &t4[k]] {
            let mut keep = Vec::new();
            t.wadeable(&view, &mut keep);
            same(&t.graph(&keep), &oracle_walk, &format!("{at}: derived live graph"));
        }
        let m = c.founding.clearance_margin_m;
        same(&RouteGraph::for_founder(&view, phys, m), &RouteGraph::oracle_for_founder(&view, phys, m), &format!("{at}: founding"));
        tally(&oracle_walk, phys.step_limits(V).mutual(), &mut seen);
        seen.dropped_for_water += oracle_terrain.faces.len() - oracle_walk.faces.len();
    }
    seen
}

// ---------------------------------------------------------------------------------------
// The L0 against the oracle.

/// The seam world (W = 45, D = 40: partial chunks on both axes), default lineages. Catches a
/// lost seam wrap (`+x` of x = 44 is x = 0), an edge across a chunk border pointing into the
/// wrong chunk, a partial chunk's column stride, a cave's upper face lost, and the water test.
#[test]
fn the_l0_is_the_monolithic_build_on_the_seam_world() {
    let seen = check_against_oracle(&seam_world(), &FaunaConfig::default(), "seam default");
    // The equality covered every shape it is meant to.
    assert!(seen.seam_entries > 0 && seen.border_entries > 0, "fixture: edges across the seam and chunk borders ({seen:?})");
    assert!(seen.stacked_columns > 0, "fixture: caves put two nodes in a column ({seen:?})");
    assert!(seen.dropped_for_water > 0, "fixture: the pond drops some lineage's nodes ({seen:?})");
}

/// The seam world with every lineage a climber: climbs onto the wall at x = W - 1 from x = 0
/// across the seam, and onto the wall at x = 31 from the next chunk.
#[test]
fn the_l0_is_the_monolithic_build_on_the_seam_world_with_climbers() {
    let seen = check_against_oracle(&seam_world(), &climbers(), "seam climbers");
    assert!(seen.climb_entries > 0 && seen.seam_climbs > 0, "fixture: climbs, one across the seam ({seen:?})");
    assert!(seen.dropped_for_water > 0, "fixture: the pond drops some lineage's nodes ({seen:?})");
}

/// W = 20, D = 12: one partial chunk. Catches chunk sizes taken as 32 regardless of the world.
#[test]
fn the_l0_is_the_monolithic_build_under_one_chunk() {
    let world = small_world();
    let seen = check_against_oracle(&world, &climbers(), "small climbers");
    assert!(seen.seam_entries > 0, "fixture: edges across the seam ({seen:?})");
    assert!(seen.climb_entries > 0, "fixture: climbs ({seen:?})");
}

/// W = 64, D = 32: whole chunks, the seam on a chunk border.
#[test]
fn the_l0_is_the_monolithic_build_on_an_aligned_world() {
    let world = aligned_world();
    let seen = check_against_oracle(&world, &FaunaConfig::default(), "aligned default");
    assert!(seen.seam_entries > 0 && seen.border_entries > 0, "fixture: edges across the seam and chunk borders ({seen:?})");
}

/// The node and line margins other than the config's: lines narrower than the node disc
/// and equal to it (no lines kept), a negative node margin (clamped), and lines wider (a
/// tight edge kept only where the motor walks it both ways). Catches a line graph kept
/// where it must not be, and tight edges kept without the motor's walk or dropped with it.
#[test]
fn line_margins_narrower_and_wider_match_the_oracle() {
    let world = seam_world();
    let view = world.view();
    let c = climbers();
    let mut refused_tight = 0;
    for &f in &Founder::ALL {
        let phys = c.founder(f);
        for (m, l) in [(0.04, 0.01), (0.03, 0.03), (-0.02, 0.0), (0.01, 0.06)] {
            same(&RouteGraph::for_walking(&view, phys, m, l), &RouteGraph::oracle_for_walking(&view, phys, m, l), &format!("{f:?} margins {m}/{l}"));
        }
        // With lines wider, the edges are the wide ones and the tight ones the motor walks;
        // without, every edge the disc passes. An edge in the second and not the first is a
        // tight edge the motor's walk refused.
        let plain = RouteGraph::oracle_for_walking(&view, phys, 0.01, 0.01);
        let wide = RouteGraph::oracle_for_walking(&view, phys, 0.01, 0.06);
        for i in 0..plain.faces.len() {
            let a = plain.faces[i];
            let wi = wide.face(a).expect("the same nodes");
            let kept: HashSet<Site> = wide.neighbours(wi).map(|j| wide.faces[j]).collect();
            refused_tight += plain.neighbours(i).filter(|&j| !kept.contains(&plain.faces[j])).count();
        }
    }
    assert!(refused_tight > 0, "fixture: some tight edge is refused by the motor's walk");
    // And some tight edge is kept: an L0 edge in a lineage's graph without its line bit.
    let mut l0 = SharedL0::new(&view);
    let lins: Vec<Lineage> = Founder::ALL.iter().map(|&f| Lineage::of(c.founder(f), V, 0.01, 0.06, f64::INFINITY)).collect();
    l0.annotate(&view, &lins, 1);
    let tight_kept = l0.ann.iter().flat_map(|a| &a.steps).any(|e| e.mask & !e.line != 0);
    assert!(tight_kept, "fixture: some tight edge is kept by the motor's walk");
}

// ---------------------------------------------------------------------------------------
// Several climbers, and lineages added later.

/// Every lineage a climber: the L0 keeps a shared climb as one edge carrying several
/// lineages' bits, and each lineage's graph is still its monolithic one. Catches a climb
/// candidate's bits overwritten rather than merged (the other climbers lose the edge), and
/// a climb edge given to a lineage that does not climb.
#[test]
fn climbers_share_climb_edges_bit_by_bit() {
    let world = seam_world();
    let view = world.view();
    // Climbers and non-climbers mixed: every other lineage climbs.
    let mut c = FaunaConfig::default();
    for (k, f) in Founder::ALL.into_iter().enumerate() {
        c.founders[f.index()].climbs_walls = k % 2 == 0;
    }
    let (clear, line) = (c.route_clearance_m, c.route_line_clearance_m);
    let mut l0 = SharedL0::new(&view);
    let lins: Vec<Lineage> = Founder::ALL.iter().map(|&f| Lineage::of(c.founder(f), V, clear, line, f64::INFINITY)).collect();
    let slots = l0.annotate(&view, &lins, 1);
    let shared = l0.ann.iter().flat_map(|a| &a.climbs).filter(|e| e.mask.count_ones() >= 2).count();
    assert!(shared > 0, "fixture: some climb edge is shared by two climbers");
    let climbing: u16 = Founder::ALL.iter().zip(&slots).filter(|(f, _)| c.founder(**f).climbs_walls).fold(0, |m, (_, &s)| m | 1 << s);
    for e in l0.ann.iter().flat_map(|a| &a.climbs) {
        assert_eq!(e.mask & !climbing, 0, "a climb edge carries only climbers' bits");
        assert_eq!(e.line & !e.mask, 0, "a line bit only on an edge of the lineage");
    }
    for e in l0.ann.iter().flat_map(|a| &a.steps) {
        assert_eq!(e.line & !e.mask, 0, "a line bit only on an edge of the lineage");
    }
    for (&f, &slot) in Founder::ALL.iter().zip(&slots) {
        let phys = c.founder(f);
        let t = RouteTerrain::from_l0(&view, &l0, slot, phys.wade_depth_m(&phys.adult_body()));
        same(&t.whole(), &RouteTerrain::oracle_for_walking(&view, phys, clear, line).whole(), &format!("{f:?}"));
    }
}

/// The parts of an export that a graph is read from.
fn export_parts(e: &Export) -> (Vec<Site>, Vec<u32>, (Vec<usize>, Vec<usize>), Vec<usize>, Option<((Vec<usize>, Vec<usize>), Vec<usize>)>, u32) {
    (e.faces.clone(), e.remap.clone(), e.adj.clone(), e.adj_steps.clone(), e.lines.clone(), e.climb)
}

/// Lineages annotated all at once, one at a time in a seeded order, and in two batches on
/// four threads (`merge` adding lineages onto an existing L0) give each lineage the same
/// export. Terrain lineages and wading ones (the water test on nodes and motor walks), the
/// lines wider than the nodes. Catches `merge` dropping or overwriting an old lineage's bits
/// on a shared edge, duplicating a shared edge, or edges of a later lineage put out of key
/// order (offsets wrong).
#[test]
fn lineages_added_one_at_a_time_read_off_the_same_graphs() {
    let world = seam_world();
    let view = world.view();
    let c = climbers();
    // RS-SEAMS: a counted lineage (the rimling) has no body and never asks for a route graph.
    let mut lins: Vec<Lineage> = Founder::ALL
        .iter()
        .filter(|f| !c.founder(**f).counted())
        .map(|&f| Lineage::of(c.founder(f), V, 0.01, 0.05, f64::INFINITY))
        .collect();
    for f in [Founder::Blind, Founder::Lanternjaw, Founder::Seedporter, Founder::Chorister] {
        let phys = c.founder(f);
        lins.push(Lineage::of(phys, V, 0.01, 0.05, phys.wade_depth_m(&phys.adult_body())));
    }
    assert!(lins.len() <= MAX_LINEAGES);
    let mut whole = SharedL0::new(&view);
    let slots = whole.annotate(&view, &lins, 1);
    assert_eq!(slots, (0..lins.len()).collect::<Vec<_>>(), "slots in order");
    let want: Vec<_> = (0..lins.len()).map(|k| export_parts(&whole.export(k))).collect();
    let mut rng = Rng(7);
    for round in 0..2 {
        let mut order: Vec<usize> = (0..lins.len()).collect();
        rng.perm(&mut order);
        // One at a time.
        let mut one = SharedL0::new(&view);
        let mut slot_of = vec![usize::MAX; lins.len()];
        for &k in &order {
            slot_of[k] = one.annotate(&view, &[lins[k]], if round == 0 { 1 } else { 4 })[0];
        }
        // Two batches, four threads.
        let mut two = SharedL0::new(&view);
        let cut = order.len() / 3;
        let mut slot2 = vec![usize::MAX; lins.len()];
        for part in [&order[..cut], &order[cut..]] {
            let batch: Vec<Lineage> = part.iter().map(|&k| lins[k]).collect();
            for (&k, s) in part.iter().zip(two.annotate(&view, &batch, 4)) {
                slot2[k] = s;
            }
        }
        for k in 0..lins.len() {
            assert!(export_parts(&one.export(slot_of[k])) == want[k], "round {round}: lineage {k} added one at a time (order {order:?})");
            assert!(export_parts(&two.export(slot2[k])) == want[k], "round {round}: lineage {k} added in two batches (order {order:?})");
        }
        // An empty batch adds nothing.
        assert!(two.annotate(&view, &[], 1).is_empty());
        assert_eq!(two.lineages.len(), lins.len());
    }
    // The fixture shares edges between lineages, so the merge did merge.
    let shared = whole.ann.iter().flat_map(|a| a.steps.iter().chain(&a.climbs)).filter(|e| e.mask.count_ones() >= 2).count();
    assert!(shared > 0, "fixture: shared edges");
}

/// The water test on nodes, at its boundary: a lineage refused for water deeper than `wade`
/// has exactly its terrain graph's nodes whose water is no deeper than `wade` (a face with
/// water exactly `wade` deep stays), for `wade` set to each depth the pond really has.
/// Catches `>=` for `>`, and the water read off the wrong cell.
#[test]
fn a_node_is_refused_exactly_for_water_deeper_than_its_wade() {
    let world = seam_world();
    let view = world.view();
    let c = FaunaConfig::default();
    let depth = |f: &Site| view.water_depth_m(i64::from(f.x), f.y, f.z);
    let mut checked = 0;
    for &f in &Founder::ALL {
        let mut l0 = SharedL0::new(&view);
        let dry = l0.annotate(&view, &[Lineage::of(c.founder(f), V, 0.0, 0.0, f64::INFINITY)], 1)[0];
        let terrain = l0.export(dry).faces;
        let mut depths: Vec<f64> = terrain.iter().map(depth).filter(|&d| d > 0.0).collect();
        depths.sort_by(f64::total_cmp);
        depths.dedup();
        if depths.len() < 2 {
            continue;
        }
        let mut wades: Vec<f64> = depths.iter().copied().step_by(depths.len().div_ceil(6)).collect();
        wades.push(*depths.last().expect("two depths"));
        wades.push(0.0);
        wades.push(depths[0] / 2.0);
        let lins: Vec<Lineage> = wades.iter().map(|&w| Lineage::of(c.founder(f), V, 0.0, 0.0, w)).collect();
        for (&w, slot) in wades.iter().zip(l0.annotate(&view, &lins, 1)) {
            let want: Vec<Site> = terrain.iter().copied().filter(|t| depth(t) <= w).collect();
            assert!(l0.export(slot).faces == want, "{f:?}, wade {w}: the nodes are the terrain's no deeper than the wade");
            checked += 1;
        }
    }
    assert!(checked > 0, "fixture: some lineage has nodes under two depths of water");
}

// ---------------------------------------------------------------------------------------
// The column table and `face()`.

/// A hand-built face list on a 45 × 40 ring (partial chunks on both axes): every listed face
/// gets its own id, ids ascend with the layer within a column, and nothing else is a face —
/// other layers of a face's column, x or z out of range, x past the ring that wraps onto a
/// face. The listing order does not matter. Catches a partial chunk's column stride taken as
/// 32, a chunk index off by a row, and an out-of-range column read as a wrapped one.
#[test]
fn the_column_table_finds_exactly_its_faces() {
    let (w, d) = (45u32, 40u32);
    let mut faces = vec![
        s(0, 3, 0),
        s(31, 4, 31),
        s(32, 4, 31),
        s(31, 4, 32),
        s(32, 4, 32),
        s(44, 3, 0),
        s(0, 3, 39),
        s(44, 6, 39),
        s(40, 2, 35),
        s(40, 5, 35),
        s(40, 9, 35),
        s(5, 1, 33),
        s(33, 7, 2),
    ];
    let mut rng = Rng(11);
    let n = faces.len();
    for round in 0..4 {
        rng.perm(&mut faces);
        let cols = Columns::of_sites(w, d, &faces);
        assert_eq!(cols.len(), n, "round {round}");
        let ids: Vec<u32> = faces.iter().map(|&f| cols.get(f).unwrap_or_else(|| panic!("round {round}: {f:?} listed"))).collect();
        let distinct: HashSet<u32> = ids.iter().copied().collect();
        assert_eq!(distinct.len(), n, "round {round}: one id per face");
        assert!(ids.iter().all(|&g| (g as usize) < n), "round {round}: ids under the face count");
        let id = |f: Site| cols.get(f).expect("listed");
        assert!(id(s(40, 2, 35)) < id(s(40, 5, 35)) && id(s(40, 5, 35)) < id(s(40, 9, 35)), "round {round}: a column's faces ascend");
        let listed: HashSet<Site> = faces.iter().copied().collect();
        for x in 0..w + 40 {
            for z in 0..d + 40 {
                for y in 0..12 {
                    let f = s(x, y, z);
                    if !listed.contains(&f) {
                        assert_eq!(cols.get(f), None, "round {round}: {f:?} is no face");
                    }
                }
            }
        }
        assert_eq!(cols.get(s(u32::MAX, 3, 0)), None);
        assert_eq!(cols.get(s(0, 3, u32::MAX)), None);
    }
}

/// On the seam world, the terrain's column table holds exactly the support faces. Catches a
/// face set filtered by some lineage's test (a lineage added later would miss faces) or a
/// column read from the wrong place.
#[test]
fn the_terrain_table_is_every_support_face() {
    let world = seam_world();
    let view = world.view();
    let c = view.config;
    let cols = Columns::of_terrain(&view);
    let mut n = 0;
    for x in 0..c.width {
        for z in 0..c.depth {
            for y in 0..c.height {
                let support = view.is_support(i64::from(x), y, z);
                n += usize::from(support);
                assert_eq!(cols.get(s(x, y, z)).is_some(), support, "({x}, {y}, {z})");
            }
        }
    }
    assert_eq!(cols.len(), n);
}

/// `face()` on the L0's graphs answers exactly each graph's own node list, probed on every
/// site of the world and past it: chunk borders, the last partial chunk, layers that are no
/// face, x or z out of range, and in the derived live graph the nodes dropped for water.
/// Catches a derived graph's index still pointing at terrain node numbers, a dropped node
/// still found, and a lookup that wraps x.
#[test]
fn face_answers_each_graphs_own_nodes() {
    let world = seam_world();
    let view = world.view();
    let c = climbers();
    let cfg = view.config;
    let all: Vec<_> = Founder::ALL.iter().map(|&f| c.founder(f)).collect();
    let (terrains, _) = RouteTerrain::for_walking_all(&view, &all, c.route_clearance_m, c.route_line_clearance_m, 1);
    let mut dropped = 0;
    let mut covered = [false; 4];
    for (k, &f) in Founder::ALL.iter().enumerate() {
        let whole = terrains[k].whole();
        let mut keep = Vec::new();
        terrains[k].wadeable(&view, &mut keep);
        let live = terrains[k].graph(&keep);
        let founding = RouteGraph::for_founder(&view, c.founder(f), c.founding.clearance_margin_m);
        for (name, g) in [("terrain", &whole), ("live", &live), ("founding", &founding)] {
            // PATH-S4: a live graph keeps the terrain's node numbers, its masked nodes no nodes.
            let want: HashMap<Site, usize> = g.nodes().map(|i| (g.faces[i], i)).collect();
            for x in 0..cfg.width + 34 {
                for z in 0..cfg.depth + 34 {
                    for y in 0..cfg.height + 2 {
                        let site = s(x, y, z);
                        assert_eq!(g.face(site), want.get(&site).copied(), "{f:?} {name}: face({site:?})");
                    }
                }
            }
            for n in g.nodes().map(|i| g.faces[i]) {
                covered[0] |= n.x == 31 || n.x == 32;
                covered[1] |= n.z == 31 || n.z == 32;
                covered[2] |= n.x >= 32 && n.z >= 32;
            }
        }
        for (t, &kept) in whole.faces.iter().zip(&keep) {
            if !kept {
                dropped += 1;
                assert_eq!(live.face(*t), None, "{f:?}: a node dropped for water is no node of the live graph");
                assert!(whole.face(*t).is_some());
            }
        }
        covered[3] |= keep.iter().any(|k| !k);
    }
    assert!(covered.iter().all(|&c| c), "fixture: nodes on both chunk borders, in the last partial chunk, and dropped for water ({covered:?}, {dropped} dropped)");
}

// ---------------------------------------------------------------------------------------
// `Fauna::routes`.

/// Lineages ask for their walking graph in seeded permuted subsets across terrain edits
/// (one dug cell each), some twice, one round with nobody asking. At every ask the graph is
/// the oracle's; the terrain build count rises by one exactly on a lineage's first ask after
/// a change; the L0 is built once per change, its first pass annotating the lineages that
/// asked on the terrain the last L0 was built for plus the asker; a later asker is annotated
/// onto it once; and its asked set is who asked on it. Catches the asked set not carried
/// over (or carried from every terrain ever), a lineage annotated twice, an L0 rebuilt within
/// a terrain, and a stale graph after an edit.
#[test]
fn routes_carry_the_asked_set_and_build_each_lineage_once_per_change() {
    let mut world = world(4, 40, 24, 32);
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    // A climber too, so the shared L0 carries climb edges through the cache.
    c.founders[Founder::Browser.index()].climbs_walls = true;
    let mut fauna = Fauna::new(c);
    // Cold builds and late lineages use the same chunk pool as terrain patches.
    fauna.pool_threads = 4;
    let bit = |f: Founder| 1u32 << f.index();
    let mut rng = Rng(23);
    // Who asked on the terrain the current L0 was built for (none before the first).
    let mut prev_asked = 0u32;
    let mut digs = 0u32;
    for round in 0..7 {
        let mut askers: Vec<Founder> = Founder::ALL.into_iter().filter(|_| rng.below(3) != 0).collect();
        if round == 3 {
            askers.clear();
        }
        if round == 0 || round == 5 {
            askers = Founder::ALL.to_vec();
        }
        rng.perm(&mut askers);
        // Some ask twice, a tick later.
        let again: Vec<Founder> = askers.iter().copied().filter(|_| rng.below(3) == 0).collect();
        let asks: Vec<(Founder, bool)> = askers.iter().map(|&f| (f, false)).chain(again.iter().map(|&f| (f, true))).collect();
        let view = world.view();
        let key = view.solid_cache_key().expect("fixture: a keyed world");
        let mut asked = 0u32;
        let mut annotated = 0u32;
        let mut cols_ptr: Option<*const Columns> = None;
        for (n, &(f, later)) in asks.iter().enumerate() {
            if later && n == askers.len() {
                fauna.tick += 1;
            }
            let builds = fauna.route_stats().terrain_builds;
            let g = fauna.routes(&view, f);
            let phys = fauna.config.founder(f);
            same(&g, &RouteGraph::oracle_for_walking(&view, phys, fauna.config.route_clearance_m, fauna.config.route_line_clearance_m), &format!("round {round}: {f:?}"));
            let first_here = asked & bit(f) == 0;
            assert_eq!(fauna.route_stats().terrain_builds, builds + u64::from(first_here), "round {round}: {f:?} builds its terrain graph once per change");
            if n == 0 {
                annotated = prev_asked | bit(f);
            } else if first_here {
                annotated |= bit(f);
            }
            asked |= bit(f);
            let l = fauna.route_l0.as_ref().expect("an L0 after an ask");
            assert_eq!(l.l0.key(), Some(key), "round {round}: the L0 is the current terrain's");
            let ptr = Arc::as_ptr(&l.l0.l0.cols);
            assert!(cols_ptr.is_none_or(|p| p == ptr), "round {round}: one L0 per terrain");
            cols_ptr = Some(ptr);
            let have: u32 = Founder::ALL.iter().filter(|g| l.slots[g.index()].is_some()).fold(0, |m, g| m | bit(*g));
            assert_eq!(have, annotated, "round {round} after {f:?}: the lineages annotated (want {annotated:#b}, have {have:#b})");
            assert_eq!(l.l0.l0.lineages.len(), annotated.count_ones() as usize, "round {round}: each lineage annotated once");
            let slots: HashSet<usize> = l.slots.iter().flatten().copied().collect();
            assert_eq!(slots.len(), annotated.count_ones() as usize, "round {round}: distinct slots");
            assert_eq!(l.asked, asked, "round {round}: the asked set is who asked on this terrain");
        }
        if !asks.is_empty() {
            prev_asked = asked;
        }
        // One cell dug out of the open ground: a solidity flip, a new terrain key.
        let cfg = world.view().config;
        let (x, z) = (rng.below(u64::from(cfg.width)) as u32, rng.below(u64::from(cfg.depth)) as u32);
        let y = (1..cfg.height).rev().find(|&y| world.view().is_solid(i64::from(x), y, z)).expect("ground");
        set(&mut world, x, y, z, Material::Air);
        digs += 1;
        fauna.tick += 1;
    }
    assert!(digs > 0);
}

/// CORE's torus fixture exercises the same terrain/live/founding oracle comparison,
/// including the depth seam's nodes and partial chunks on both axes.
#[test]
fn the_l0_is_the_monolithic_build_on_the_core_torus_fixture() {
    let world = cubarium_voxel::fixture::flat(cubarium_voxel::fixture::torus(45, 32, 40), 2);
    check_against_oracle(&world, &FaunaConfig::default(), "CORE torus default");
    check_against_oracle(&world, &climbers(), "CORE torus climbers");
}
