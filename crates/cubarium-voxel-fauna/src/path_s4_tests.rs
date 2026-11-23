//! **PATH-S4: water flips as a per-lineage wet mask, and the event-driven water read**
//! (design/pathfinding-plan-2026-10-18.md §1.4, §3.3, §5, §8.1, §9 S4), tested apart from the
//! implementation.
//!
//! - A re-wetted graph is the graph a fresh labelling of the same mask gives: the same live
//!   nodes, each node's component id (its lowest face's key), sizes, canonical extents and
//!   component count, and the same nodes and rows as a compact build of the live nodes alone
//!   (`differs_from`). The expected components come from a brute-force walk in this file
//!   (minimal covering arc by trying every start column), not from the code under test.
//! - A re-wet never changes the graph it started from (copy-on-write).
//! - The wet-set read lists exactly the wet cells over solid ground; the event-driven water
//!   read lists the scan's faces and depths; the depth cap changes no wade decision.
//! - `Fauna::routes` hands out the fresh graph, a new `Arc` exactly when the graph changed,
//!   the graph before the last change when the water returns, and keeps an equal graph's
//!   `Arc` across a terrain edit under masked nodes while flipping the next water change on
//!   the new terrain's numbering.
//!
//! Fixtures are tiny hand graphs and small worlds; randomness is seeded; nothing tuned is
//! pinned (the repair's work bounds are read from their constants).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::route_wet::{LOCAL_FLIPS, LOCAL_FRACTION, SPLIT_BUDGET};
use super::*;
use crate::{Activity, Fauna, FaunaConfig, Founder};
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
}

fn s(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

// ---------------------------------------------------------------------------------------
// Hand graphs and the brute-force oracle.

/// A hand-built terrain graph: faces in key order, symmetric rows between faces in
/// neighbouring columns (x wrapping on the ring, z not).
struct Hand {
    faces: Vec<Site>,
    rows: Vec<Vec<usize>>,
    width: u32,
    depth: u32,
}

impl Hand {
    fn new(width: u32, depth: u32, faces: impl IntoIterator<Item = Site>, linked: impl Fn(Site, Site) -> bool) -> Hand {
        assert!(width >= 4, "the ring is wide enough that +x and -x are different columns");
        let mut faces: Vec<Site> = faces.into_iter().collect();
        faces.sort_by_key(|&f| site_key(f));
        faces.dedup();
        assert!(faces.iter().all(|f| f.x < width && f.z < depth), "faces on the map");
        let mut by_col: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        for (i, f) in faces.iter().enumerate() {
            by_col.entry((f.x, f.z)).or_default().push(i);
        }
        let mut rows = vec![Vec::new(); faces.len()];
        for i in 0..faces.len() {
            let a = faces[i];
            for col in [((a.x + 1) % width, a.z), (a.x, a.z + 1)] {
                for &j in by_col.get(&col).map(Vec::as_slice).unwrap_or(&[]) {
                    if linked(a, faces[j]) {
                        rows[i].push(j);
                        rows[j].push(i);
                    }
                }
            }
        }
        Hand { faces, rows, width, depth }
    }

    fn n(&self) -> usize {
        self.faces.len()
    }

    fn node(&self, f: Site) -> usize {
        self.faces.iter().position(|&g| g == f).unwrap_or_else(|| panic!("fixture: {f:?} is a face"))
    }

    fn raw(&self, faces: Vec<Site>, rows: Vec<Vec<usize>>) -> RawGraph {
        RawGraph {
            index: NodeIndex::of_faces(self.width, self.depth, &faces),
            faces,
            adj: Csr::from_lists(rows),
            lines: None,
            gait: Default::default(),
            climb: 0,
            width: self.width,
            depth: self.depth,
            wrap_z: false,
            voxel_m: V,
        }
    }

    /// The terrain graph with no mask (a graph built from the world).
    fn unmasked(&self) -> RouteGraph {
        RouteGraph::from_raw(self.raw(self.faces.clone(), self.rows.clone()))
    }

    /// The live graph for `keep` as `RouteTerrain::graph` derives it: the terrain graph with
    /// the others masked, labelled in one pass.
    fn graph(&self, keep: &[bool]) -> RouteGraph {
        let mut g = self.unmasked();
        g.wet = route_wet::mask_of(keep);
        let (components, live) = route_wet::label(&g.faces, &g.adj, g.wet.as_ref(), g.width);
        g.components = components;
        g.live = live;
        g
    }

    /// A compact build of the kept nodes alone (the derivation before PATH-S4).
    fn compact(&self, keep: &[bool]) -> RouteGraph {
        let idx: Vec<usize> = (0..self.n()).filter(|&i| keep[i]).collect();
        let mut remap = vec![usize::MAX; self.n()];
        for (k, &i) in idx.iter().enumerate() {
            remap[i] = k;
        }
        let faces = idx.iter().map(|&i| self.faces[i]).collect();
        let rows = idx.iter().map(|&i| self.rows[i].iter().filter(|&&j| keep[j]).map(|&j| remap[j]).collect()).collect();
        RouteGraph::from_raw(self.raw(faces, rows))
    }
}

/// The minimal arc of the ring covering `cols`, by trying every occupied start column:
/// `width - 1` when every column is occupied.
fn arc_brute(cols: &BTreeSet<u32>, width: u32) -> u32 {
    if cols.len() as u32 == width {
        return width - 1;
    }
    cols.iter().map(|&x0| cols.iter().map(|&c| (c + width - x0) % width).max().expect("a column")).min().expect("a column")
}

/// What a fresh labelling of `keep` must give, walked here by brute force.
struct Want {
    id: Vec<Option<ComponentId>>,
    size: Vec<usize>,
    sizes: FxHashMap<ComponentId, usize>,
    extents: FxHashMap<ComponentId, (u32, u32)>,
}

fn want(h: &Hand, keep: &[bool]) -> Want {
    let n = h.n();
    let mut comp = vec![usize::MAX; n];
    let mut members: Vec<Vec<usize>> = Vec::new();
    for s0 in 0..n {
        if !keep[s0] || comp[s0] != usize::MAX {
            continue;
        }
        let c = members.len();
        comp[s0] = c;
        let mut m = vec![s0];
        let mut k = 0;
        while k < m.len() {
            let i = m[k];
            k += 1;
            for &j in &h.rows[i] {
                if keep[j] && comp[j] == usize::MAX {
                    comp[j] = c;
                    m.push(j);
                }
            }
        }
        members.push(m);
    }
    let mut out = Want { id: vec![None; n], size: vec![0; n], sizes: FxHashMap::default(), extents: FxHashMap::default() };
    for m in &members {
        let id = ComponentId::of_lowest(*m.iter().map(|&i| &h.faces[i]).min_by_key(|f| site_key(**f)).expect("a member"));
        let cols: BTreeSet<u32> = m.iter().map(|&i| h.faces[i].x).collect();
        let arc = arc_brute(&cols, h.width);
        let ex = if 2 * arc >= h.width { EXTENT_WIDE } else { arc };
        let z0 = m.iter().map(|&i| h.faces[i].z).min().expect("a member");
        let z1 = m.iter().map(|&i| h.faces[i].z).max().expect("a member");
        for &i in m {
            out.id[i] = Some(id);
            out.size[i] = m.len();
        }
        out.sizes.insert(id, m.len());
        out.extents.insert(id, (ex, z1 - z0));
    }
    out
}

/// `g` against the brute-force labelling of `keep`, its own fresh relabelling
/// (`labels_differ`: the slot records too), and a compact build (`differs_from`, both ways).
fn check(g: &RouteGraph, h: &Hand, keep: &[bool], what: &str) {
    let n = h.n();
    assert_eq!(g.faces.len(), n, "{what}: node numbers are the terrain's");
    for i in 0..n {
        assert_eq!(g.is_node(i), keep[i], "{what}: node {i} {:?} masked = {}", h.faces[i], !keep[i]);
    }
    assert_eq!(g.node_count(), keep.iter().filter(|&&k| k).count(), "{what}: live node count");
    let w = want(h, keep);
    for i in 0..n {
        assert_eq!(g.components.get(i), w.id[i], "{what}: component of {:?}", h.faces[i]);
        assert_eq!(g.component_len(i), w.size[i], "{what}: component size at {:?}", h.faces[i]);
    }
    assert_eq!(g.sizes(), w.sizes, "{what}: sizes");
    assert_eq!(g.extents(), w.extents, "{what}: extents");
    assert_eq!(g.components.count(), w.sizes.len(), "{what}: component count");
    if let Some(why) = g.labels_differ() {
        panic!("{what}: the repaired labels are not a fresh labelling's: {why}");
    }
    let fresh = h.compact(keep);
    if let Some(why) = g.differs_from(&fresh) {
        panic!("{what}: not the compact build: {why}");
    }
    if let Some(why) = fresh.differs_from(g) {
        panic!("{what}: the compact build differs from it: {why}");
    }
}

/// From the graph on `keep`, every node flipped alone (masked if live, unmasked if masked),
/// each against the oracle.
fn every_single_flip(h: &Hand, keep: &[bool], what: &str) {
    let base = h.graph(keep);
    check(&base, h, keep, &format!("{what}: base"));
    for v in 0..h.n() {
        let (g, how) = base.rewet(&[(v as u32, keep[v])]);
        assert!(how.local, "{what}: one flip is repaired locally");
        let mut k = keep.to_vec();
        k[v] = !keep[v];
        check(&g, h, &k, &format!("{what}: {} {:?}", if keep[v] { "flood" } else { "dry" }, h.faces[v]));
    }
}

fn all(n: usize) -> Vec<bool> {
    vec![true; n]
}

fn random_keep(n: usize, rng: &mut Rng, one_in: u64) -> Vec<bool> {
    (0..n).map(|_| rng.below(one_in) != 0).collect()
}

/// Neighbouring faces on one layer, or across layers where `climb` says.
fn same_layer(a: Site, b: Site) -> bool {
    a.y == b.y
}

// ---------------------------------------------------------------------------------------
// rewet against the oracle.

/// Single floods and dries on hand shapes, from an unmasked graph and from a randomly
/// masked one. Shapes: a chain along x (arc ends, two-piece splits, the lowest node at an
/// end), a chain along z (z ends), a T with three equal arms and a cross with one long arm
/// (three- and four-way splits, the open rest), a one-row ring around the whole strip and a
/// two-row ring with a spur (a ring-wide component losing a column, or not when the other
/// row still holds it), blobs either side of the seam (merges across the wrap), and two
/// layers joined at a few climbs (a column holding the component on another layer).
/// Catches: a split piece left on the old slot, a rest keeping a lowest node that left, an
/// extent shrunk at a column another node still holds or not shrunk at an emptied end, a
/// ring-wide component's new arc started at the wrong column, merges that keep the
/// largest's id, arcs merged without the wrap.
#[test]
fn single_floods_and_dries_match_a_fresh_labelling_on_hand_shapes() {
    let mut rng = Rng(0x5400_0001);
    let mut shapes: Vec<(&str, Hand)> = Vec::new();
    shapes.push(("chain x", Hand::new(32, 8, (2..=14).map(|x| s(x, 1, 3)), same_layer)));
    shapes.push(("chain z", Hand::new(16, 16, (0..12).map(|z| s(5, 1, z)), same_layer)));
    // A T: centre (8, 8), arms of three west, east and south.
    let t: Vec<Site> = std::iter::once(s(8, 1, 8)).chain((5..8).map(|x| s(x, 1, 8))).chain((9..12).map(|x| s(x, 1, 8))).chain((9..12).map(|z| s(8, 1, z))).collect();
    shapes.push(("T", Hand::new(24, 16, t, same_layer)));
    // A cross whose north arm is long.
    let cross: Vec<Site> = std::iter::once(s(8, 1, 9))
        .chain((6..8).map(|x| s(x, 1, 9)))
        .chain((9..11).map(|x| s(x, 1, 9)))
        .chain((10..12).map(|z| s(8, 1, z)))
        .chain((0..9).map(|z| s(8, 1, z)))
        .collect();
    shapes.push(("cross", Hand::new(24, 12, cross, same_layer)));
    shapes.push(("ring", Hand::new(12, 4, (0..12).map(|x| s(x, 1, 1)), same_layer)));
    let band: Vec<Site> = (0..10).flat_map(|x| [s(x, 2, 2), s(x, 2, 3)]).chain([s(5, 2, 4)]).collect();
    shapes.push(("band", Hand::new(10, 6, band, same_layer)));
    let seam: Vec<Site> = [14u32, 15, 0, 1].iter().flat_map(|&x| (1..4).map(move |z| s(x, 1, z))).chain([s(3, 1, 2), s(12, 1, 2)]).collect();
    shapes.push(("seam", Hand::new(16, 6, seam, same_layer)));
    // Two layers over a 6 × 5 patch, joined where x + z is a multiple of 4.
    let layers: Vec<Site> = (0..6).flat_map(|x| (0..5).flat_map(move |z| [s(x, 1, z), s(x, 4, z)])).collect();
    shapes.push(("layers", Hand::new(8, 5, layers, |a, b| a.y == b.y || (a.x + a.z) % 4 == 0)));
    let mut splits3 = 0;
    for (name, h) in &shapes {
        every_single_flip(h, &all(h.n()), &format!("{name} (unmasked)"));
        for k in 0..2 {
            let keep = random_keep(h.n(), &mut rng, 4);
            every_single_flip(h, &keep, &format!("{name} (mask {k})"));
        }
        // Fixture: some single flood in the unmasked shape splits it three ways or more.
        for v in 0..h.n() {
            let mut k = all(h.n());
            k[v] = false;
            splits3 += usize::from(want(h, &k).sizes.len() >= 3);
        }
    }
    assert!(splits3 >= 2, "fixture: the T and the cross split three or more ways");
}

/// A node dried between three components joins them under the lowest id of the three,
/// which is not the largest's; the size is theirs plus one and the extent spans them all.
/// Hand values: west arm x 8..9 (2 nodes, the lowest keys), north arm x 10, z 0..4 (5),
/// east arm x 11..19 (9, the largest); the centre (10, 1, 5) dries. Catches the merged
/// component keeping the largest's id (its slot's), a size missing the node or an arm,
/// and an extent taken from the largest arm alone.
#[test]
fn drying_a_node_joins_three_components_under_the_lowest_id() {
    let mut faces: Vec<Site> = vec![s(8, 1, 5), s(9, 1, 5), s(10, 1, 5)];
    faces.extend((0..5).map(|z| s(10, 1, z)));
    faces.extend((11..20).map(|x| s(x, 1, 5)));
    let h = Hand::new(64, 8, faces, same_layer);
    let centre = h.node(s(10, 1, 5));
    let mut keep = all(h.n());
    keep[centre] = false;
    let base = h.graph(&keep);
    check(&base, &h, &keep, "three arms");
    let (west, north, east) = (ComponentId::of_lowest(s(8, 1, 5)), ComponentId::of_lowest(s(10, 1, 0)), ComponentId::of_lowest(s(11, 1, 5)));
    assert_eq!(base.sizes(), [(west, 2), (north, 5), (east, 9)].into_iter().collect::<FxHashMap<_, _>>(), "fixture: three arms");
    let (g, how) = base.rewet(&[(centre as u32, false)]);
    assert!(how.local);
    keep[centre] = true;
    check(&g, &h, &keep, "centre dried");
    assert_eq!(g.sizes(), [(west, 17)].into_iter().collect::<FxHashMap<_, _>>(), "one component under the west arm's id");
    // Columns 8..=19: arc 11; rows 0..=5.
    assert_eq!(g.extents()[&west], (11, 5));
    // The same three across the seam: the west arm on x = 62..63, the centre on x = 0.
    let wrap = |f: Site| s((f.x + 64 - 10) % 64, f.y, f.z);
    let h2 = Hand::new(64, 8, h.faces.iter().map(|&f| wrap(f)), same_layer);
    let c2 = h2.node(wrap(s(10, 1, 5)));
    let mut keep2 = all(h2.n());
    keep2[c2] = false;
    let (g2, _) = h2.graph(&keep2).rewet(&[(c2 as u32, false)]);
    keep2[c2] = true;
    check(&g2, &h2, &keep2, "centre dried across the seam");
    // The lowest key is now the centre column's north end (0, 1, 0); the arc still 11.
    assert_eq!(g2.sizes(), [(ComponentId::of_lowest(s(0, 1, 0)), 17)].into_iter().collect::<FxHashMap<_, _>>());
    assert_eq!(g2.extents()[&ComponentId::of_lowest(s(0, 1, 0))], (11, 5));
}

/// The lowest node leaving a component moves its id to the lowest node left, in a small
/// component and in one past the walk-small size (over 4096 nodes, where the repair scans
/// forward in key order), whether the node is flooded off an end or leaves in a piece split
/// off. Decoy nodes of another component sit between the old lowest and the new one in key
/// order, so a scan that takes the next node regardless of component is caught. Hand
/// values: the new id is the grid's corner (1, 1, 0) or (2, 1, 0).
#[test]
fn the_lowest_node_leaving_moves_the_id_in_small_and_large_components() {
    // Small: a chain; flood its west end.
    let h = Hand::new(32, 4, (3..9).map(|x| s(x, 1, 1)), same_layer);
    let (g, _) = h.graph(&all(h.n())).rewet(&[(0, true)]);
    let mut keep = all(h.n());
    keep[0] = false;
    check(&g, &h, &keep, "small chain, west end flooded");
    assert_eq!(g.components.get(h.node(s(4, 1, 1))), Some(ComponentId::of_lowest(s(4, 1, 1))));

    // Large, an end: the grid x 1..80 × z 0..64 with (0, 1, 0) hung on its corner, and the
    // decoys (0, 1, 1..64) a chain of their own.
    let main = |f: Site| f.x >= 1 || f.z == 0;
    let faces: Vec<Site> = (0..80).flat_map(|x| (0..64).map(move |z| s(x, 1, z))).collect();
    let h = Hand::new(128, 64, faces, |a, b| main(a) == main(b));
    let corner = h.node(s(0, 1, 0));
    let size = want(&h, &all(h.n())).size[corner];
    assert!(size > 4096, "fixture: the component is past the walk-small size ({size})");
    let (g, how) = h.graph(&all(h.n())).rewet(&[(corner as u32, true)]);
    assert!(how.local);
    let mut keep = all(h.n());
    keep[corner] = false;
    check(&g, &h, &keep, "large grid, lowest end flooded");
    assert_eq!(g.components.get(h.node(s(1, 1, 0))), Some(ComponentId::of_lowest(s(1, 1, 0))));
    assert_eq!(g.components.get(h.node(s(0, 1, 1))), Some(ComponentId::of_lowest(s(0, 1, 1))), "the decoys keep theirs");

    // Large, a piece split off: (0, 1, 0) hangs on (1, 1, 0), which joins the grid x 2..80;
    // the decoys are (1, 1, 1..64). Flooding (1, 1, 0) splits (0, 1, 0) off.
    let main = |f: Site| f.x >= 2 || f.z == 0;
    let faces: Vec<Site> = (0..80).flat_map(|x| (0..64).map(move |z| s(x, 1, z))).filter(|f| f.x != 0 || f.z == 0).collect();
    let h = Hand::new(128, 64, faces, |a, b| main(a) == main(b));
    let bridge = h.node(s(1, 1, 0));
    let (g, how) = h.graph(&all(h.n())).rewet(&[(bridge as u32, true)]);
    assert!(how.local);
    let mut keep = all(h.n());
    keep[bridge] = false;
    check(&g, &h, &keep, "large grid, lowest piece split off");
    assert_eq!(g.components.get(h.node(s(2, 1, 0))), Some(ComponentId::of_lowest(s(2, 1, 0))));
    assert_eq!(g.component_len(h.node(s(0, 1, 0))), 1, "the piece split off alone");
}

/// Extents shrink only at an emptied end, through the wrap. Hand values: a ring of 12
/// columns (ring-wide) loses columns 6, 5, 7, 4, 8, 3 in turn: first an interior column
/// (the arc becomes 7..=5 through the seam, still wide), then ends either side, down to the
/// six columns {9, 10, 11, 0, 1, 2}: arc 5, under half of 12. The same on two rows, where a
/// column empties only when both rows' nodes have gone. And a chain along z losing both
/// ends. Catches a ring-wide component's new
/// arc started at the wrong column after it loses one (visible once it shrinks under half
/// the ring), and an end shrink that ignores the wrap.
#[test]
fn extents_shrink_at_emptied_ends_through_the_wrap() {
    let h = Hand::new(12, 3, (0..12).map(|x| s(x, 1, 1)), same_layer);
    let mut keep = all(h.n());
    let mut g = h.graph(&keep);
    for x in [6u32, 5, 7, 4, 8, 3] {
        let v = h.node(s(x, 1, 1));
        g = g.rewet(&[(v as u32, true)]).0;
        keep[v] = false;
        check(&g, &h, &keep, &format!("ring less column {x}"));
    }
    let id = ComponentId::of_lowest(s(0, 1, 1));
    assert_eq!(g.extents(), [(id, (5, 0))].into_iter().collect::<FxHashMap<_, _>>(), "columns 9..=2: arc 5");

    // Two rows: losing one row's node keeps the column; losing both empties it.
    let h = Hand::new(12, 4, (0..12).flat_map(|x| [s(x, 1, 1), s(x, 1, 2)]), same_layer);
    let mut keep = all(h.n());
    let mut g = h.graph(&keep);
    for f in [s(6, 1, 1), s(5, 1, 2), s(6, 1, 2), s(5, 1, 1), s(7, 1, 1), s(7, 1, 2), s(4, 1, 1), s(4, 1, 2), s(8, 1, 2), s(8, 1, 1), s(3, 1, 1)] {
        let v = h.node(f);
        g = g.rewet(&[(v as u32, true)]).0;
        keep[v] = false;
        check(&g, &h, &keep, &format!("band less {f:?}"));
    }
    // Columns 9..=2 left (column 3 still holds (3, 1, 2)): arc 6, wide on 12.
    assert_eq!(g.extents()[&ComponentId::of_lowest(s(0, 1, 1))], (EXTENT_WIDE, 1));
    let v = h.node(s(3, 1, 2));
    g = g.rewet(&[(v as u32, true)]).0;
    keep[v] = false;
    check(&g, &h, &keep, "band less column 3");
    assert_eq!(g.extents()[&ComponentId::of_lowest(s(0, 1, 1))], (5, 1));

    // A chain along z loses its far end, then its near end.
    let h = Hand::new(8, 10, (0..10).map(|z| s(2, 1, z)), same_layer);
    let (g, _) = h.graph(&all(h.n())).rewet(&[(h.node(s(2, 1, 9)) as u32, true), (h.node(s(2, 1, 0)) as u32, true)]);
    let mut keep = all(h.n());
    keep[h.node(s(2, 1, 9))] = false;
    keep[h.node(s(2, 1, 0))] = false;
    check(&g, &h, &keep, "z chain less both ends");
    assert_eq!(g.extents()[&ComponentId::of_lowest(s(2, 1, 1))], (0, 7));
}

/// More flips than the local bound relabel the whole graph, and the result is the fresh
/// labelling either side of the bound; no-op and repeated flips in the list do nothing
/// beyond their last value. Catches a whole relabel that forgets to set the mask bits first,
/// a local repair that applies a repeated flip twice, and a no-op flip that repairs anyway.
#[test]
fn more_flips_than_the_local_bound_relabel_the_whole_graph() {
    let h = Hand::new(64, 40, (0..48).flat_map(|x| (0..40).map(move |z| s(x, 1 + u32::from((x / 7 + z / 5) % 3 == 0), z))), |a, b| a.y.abs_diff(b.y) <= 1);
    let n = h.n();
    let bound = LOCAL_FLIPS.max(n / LOCAL_FRACTION);
    assert!(n > bound + 2, "fixture: room for more flips than the bound");
    let mut rng = Rng(0x5400_0002);
    let keep0 = random_keep(n, &mut rng, 3);
    let base = h.graph(&keep0);
    for count in [bound, bound + 1] {
        let mut order: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            order.swap(i, rng.below(i as u64 + 1) as usize);
        }
        let mut flips: Vec<(u32, bool)> = order[..count].iter().map(|&v| (v as u32, keep0[v])).collect();
        // A no-op (a masked node masked again) and a node flipped and flipped back.
        let masked = (0..n).find(|&v| !keep0[v]).expect("fixture: a masked node");
        let live = (0..n).find(|&v| keep0[v] && !order[..count].contains(&v)).expect("fixture: a live node not flipped");
        flips[0] = (masked as u32, true);
        flips[1] = (live as u32, true);
        flips.push((live as u32, false));
        let flips = if count == bound { flips[..count].to_vec() } else { flips };
        let mut keep = keep0.clone();
        for &(v, deep) in &flips {
            keep[v as usize] = !deep;
        }
        let (g, how) = base.rewet(&flips);
        assert_eq!(how.local, flips.len() <= bound, "{count} flips: repaired locally exactly up to the bound");
        check(&g, &h, &keep, &format!("{} flips", flips.len()));
    }
}

/// A flood that splits a component into two pieces each larger than half the split
/// budget runs past the budget and relabels the component whole; the result is the fresh
/// labelling. Hand values: the two blobs keep their corners' ids. Catches the over-budget
/// relabel leaving nodes on the freed slot, or a piece's id or extent from the old record.
#[test]
fn a_split_search_past_its_budget_relabels_the_component() {
    let side = ((SPLIT_BUDGET as f64 * 0.6).sqrt().ceil()) as u32;
    let width = 2 * side + 9;
    let faces: Vec<Site> = (0..side).flat_map(|x| (0..side).map(move |z| s(x, 1, z))).chain(std::iter::once(s(side, 1, 0))).chain((side + 1..2 * side + 1).flat_map(|x| (0..side).map(move |z| s(x, 1, z)))).collect();
    let h = Hand::new(width, side, faces, same_layer);
    let bridge = h.node(s(side, 1, 0));
    let (g, how) = h.graph(&all(h.n())).rewet(&[(bridge as u32, true)]);
    assert_eq!(how.over_budget, 1, "fixture: the split search ran past its budget");
    let mut keep = all(h.n());
    keep[bridge] = false;
    check(&g, &h, &keep, "two blobs split");
    let (a, b) = (ComponentId::of_lowest(s(0, 1, 0)), ComponentId::of_lowest(s(side + 1, 1, 0)));
    let n = (side * side) as usize;
    assert_eq!(g.sizes(), [(a, n), (b, n)].into_iter().collect::<FxHashMap<_, _>>());
    assert_eq!(g.extents()[&a], (side - 1, side - 1));
}

/// Re-wetting a graph built from the world (no mask at all): no flips, flips that leave
/// every node as it is, one flood, and a batch past the local bound. Catches the first mask
/// made at the wrong length or set before the repair reads it, and a no-op flip on an
/// unmasked graph counted as a change.
#[test]
fn re_wetting_a_graph_that_masks_nothing() {
    let h = Hand::new(40, 30, (0..30).flat_map(|x| (0..30).map(move |z| s(x, 1, z))).filter(|f| (f.x * 7 + f.z * 3) % 11 != 0), same_layer);
    let n = h.n();
    let base = h.unmasked();
    check(&base, &h, &all(n), "unmasked");
    check(&base.rewet(&[]).0, &h, &all(n), "no flips");
    let noop: Vec<(u32, bool)> = (0..n as u32).step_by(7).map(|v| (v, false)).collect();
    check(&base.rewet(&noop).0, &h, &all(n), "flips to dry on dry nodes");
    let mid = h.node(s(15, 1, 15));
    let mut keep = all(n);
    keep[mid] = false;
    check(&base.rewet(&[(mid as u32, true)]).0, &h, &keep, "one flood");
    let bound = LOCAL_FLIPS.max(n / LOCAL_FRACTION);
    let batch: Vec<(u32, bool)> = (0..n as u32).step_by(2).take(bound + 1).map(|v| (v, true)).collect();
    let mut keep = all(n);
    for &(v, _) in &batch {
        keep[v as usize] = false;
    }
    let (g, how) = base.rewet(&batch);
    assert!(!how.local, "fixture: past the bound");
    check(&g, &h, &keep, "a batch past the bound");
}

/// The graph a re-wet starts from is unchanged after it, and after more re-wets from it and
/// from its result: copy-on-write across chunks (the graph has more nodes than one chunk
/// holds, and the flips land in both). Catches a write through a shared chunk, which would
/// change the older graph a hunter's field is still keyed on.
#[test]
fn a_re_wet_leaves_the_graph_it_started_from_unchanged() {
    let h = Hand::new(128, 64, (0..90).flat_map(|x| (0..64).map(move |z| s(x, 1, z))), |a, b| (a.x + b.x + a.z) % 13 != 0);
    let n = h.n();
    assert!(n > 4096 + 64, "fixture: more nodes than one chunk");
    type Snap = (Vec<bool>, Vec<Option<ComponentId>>, Vec<usize>, FxHashMap<ComponentId, usize>, FxHashMap<ComponentId, (u32, u32)>, usize, usize);
    let snap = |g: &RouteGraph| -> Snap {
        (
            (0..n).map(|i| g.is_node(i)).collect(),
            (0..n).map(|i| g.components.get(i)).collect(),
            (0..n).map(|i| g.component_len(i)).collect(),
            g.sizes(),
            g.extents(),
            g.node_count(),
            g.components.count(),
        )
    };
    let mut rng = Rng(0x5400_0003);
    let pick = |rng: &mut Rng, keep: &[bool], k: usize| -> Vec<(u32, bool)> {
        (0..k).map(|i| if i % 2 == 0 { rng.below(4096) as usize } else { 4096 + rng.below((n - 4096) as u64) as usize }).map(|v| (v as u32, keep[v])).collect()
    };
    let apply = |keep: &[bool], flips: &[(u32, bool)]| {
        let mut k = keep.to_vec();
        for &(v, deep) in flips {
            k[v as usize] = !deep;
        }
        k
    };
    for (name, keep0) in [("unmasked", all(n)), ("masked", random_keep(n, &mut rng, 5))] {
        let base = if name == "unmasked" { h.unmasked() } else { h.graph(&keep0) };
        let before = snap(&base);
        let f1 = pick(&mut rng, &keep0, 12);
        let (a, _) = base.rewet(&f1);
        let ka = apply(&keep0, &f1);
        let a_before = snap(&a);
        let f2 = pick(&mut rng, &keep0, 12);
        let (b, _) = base.rewet(&f2);
        let f3 = pick(&mut rng, &ka, 12);
        let (c, _) = a.rewet(&f3);
        assert!(snap(&base) == before, "{name}: the base graph changed under re-wets from it");
        assert!(snap(&a) == a_before, "{name}: a re-wetted graph changed under a re-wet from it");
        check(&base, &h, &keep0, &format!("{name}: base after"));
        check(&a, &h, &ka, &format!("{name}: first"));
        check(&b, &h, &apply(&keep0, &f2), &format!("{name}: second from the base"));
        check(&c, &h, &apply(&ka, &f3), &format!("{name}: third from the first"));
    }
}

/// Seeded random graphs (rings 4 to 33 wide, up to three stacked faces per column, random
/// links) through chains of re-wets with flips clustered about a node, sometimes repeated or
/// no-ops, and now and then a batch past the local bound; every graph in the chain against
/// the oracle. Errors in a slot record (a stale arc start) surface in later repairs here.
#[test]
fn random_flip_chains_match_a_fresh_labelling() {
    let mut rng = Rng(0x5400_0004);
    let mut whole = 0;
    for case in 0..20 {
        let width = [4u32, 5, 7, 16, 33][case % 5];
        let depth = 2 + rng.below(8) as u32;
        let mut faces = Vec::new();
        for x in 0..width {
            for z in 0..depth {
                let mut ys: Vec<u32> = (0..rng.below(4)).map(|_| rng.below(6) as u32).collect();
                ys.sort_unstable();
                ys.dedup();
                faces.extend(ys.into_iter().map(|y| s(x, y, z)));
            }
        }
        let seed = rng.next();
        let h = Hand::new(width, depth, faces, |a, b| {
            let k = site_key(a) ^ site_key(b).rotate_left(17) ^ seed;
            a.y.abs_diff(b.y) <= 3 && (k.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 60) < 12
        });
        let n = h.n();
        if n < 2 {
            continue;
        }
        let mut keep = random_keep(n, &mut rng, 5);
        let mut g = h.graph(&keep);
        for round in 0..30 {
            let mut flips = Vec::new();
            if round % 13 == 12 && n > LOCAL_FLIPS + 1 {
                for v in 0..n {
                    if rng.below(n as u64) < (LOCAL_FLIPS + 1) as u64 * 2 {
                        flips.push((v as u32, rng.below(2) == 0));
                    }
                }
            } else {
                let mut at = rng.below(n as u64) as usize;
                for _ in 0..1 + rng.below(6) {
                    let deep = if rng.below(8) == 0 { !keep[at] } else { keep[at] };
                    flips.push((at as u32, deep));
                    if rng.below(6) == 0 {
                        flips.push((at as u32, deep));
                    }
                    let row = &h.rows[at];
                    at = if !row.is_empty() && rng.below(4) != 0 { row[rng.below(row.len() as u64) as usize] } else { rng.below(n as u64) as usize };
                }
            }
            for &(v, deep) in &flips {
                keep[v as usize] = !deep;
            }
            let (next, how) = g.rewet(&flips);
            whole += usize::from(!how.local);
            check(&next, &h, &keep, &format!("case {case} ({width}×{depth}, {n} nodes) round {round}"));
            g = next;
        }
    }
    assert!(whole > 0, "fixture: some batch went past the local bound");
}

// ---------------------------------------------------------------------------------------
// The water read.

fn set(world: &mut World, x: u32, y: u32, z: u32, m: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
}

fn add(world: &mut World, x: u32, y: u32, z: u32, fill: f64) {
    world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: fill * V * V * V });
}

type Rect = (std::ops::Range<u32>, std::ops::Range<u32>);

/// Rock ground with its top at `ground` (bedrock under it), and pits over the rectangles
/// `pits` (x range, z range) with their floors at y = 1.
fn pit_world(w: u32, d: u32, h: u32, ground: u32, pits: &[Rect]) -> World {
    pit_world_of(w, d, h, ground, pits, Material::Rock)
}

/// [`pit_world`] in `ground_m` (soil drains water; rock holds it).
fn pit_world_of(w: u32, d: u32, h: u32, ground: u32, pits: &[Rect], ground_m: Material) -> World {
    let mut world = World::empty(VoxelConfig { width: w, height: h, depth: d, voxel_m: V, seed: 7, ..VoxelConfig::default() });
    for z in 0..d {
        for x in 0..w {
            let top = if pits.iter().any(|(xs, zs)| xs.contains(&x) && zs.contains(&z)) { 1 } else { ground };
            for y in 0..=top {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { ground_m });
            }
        }
    }
    world
}

/// The wet cells over solid ground by the definition, from `free` and solidity cell by
/// cell, column by column and each column ascending.
fn wet_over_solid_scan(world: &World) -> Vec<usize> {
    let view = world.view();
    let c = view.config;
    let mut out = Vec::new();
    for z in 0..c.depth {
        for x in 0..c.width {
            for y in 1..c.height {
                let i = c.index(i64::from(x), y, z);
                if view.free[i] > 0.0 && !view.is_solid(i64::from(x), y, z) && view.is_solid(i64::from(x), y - 1, z) {
                    out.push(i);
                }
            }
        }
    }
    out
}

/// Every support face with free water in the cell over it deeper than `over`, with its
/// full depth (`water_depth_m`), in column order and each column ascending.
fn wet_faces_scan(world: &World, over: f64) -> Vec<(Site, f64)> {
    let view = world.view();
    let c = view.config;
    let mut out = Vec::new();
    for z in 0..c.depth {
        for x in 0..c.width {
            for y in 0..c.height.saturating_sub(1) {
                if view.is_support(i64::from(x), y, z) && view.free[c.index(i64::from(x), y + 1, z)] > 0.0 {
                    let d = view.water_depth_m(i64::from(x), y, z);
                    if d > over {
                        out.push((s(x, y, z), d));
                    }
                }
            }
        }
    }
    out
}

/// The water world: a pit pond, a cave under the ground's east with water on its floor and
/// on its roof (two support faces with water in one column), and a cell of water dropped
/// from high up (in transit, over no solid cell).
fn water_world(h: u32) -> World {
    let (w, d) = (28, 16);
    let mut world = pit_world(w, d, h, 5, &[(3..10, 3..9)]);
    for x in 14..21 {
        for z in 4..11 {
            for y in 2..=3 {
                set(&mut world, x, y, z, Material::Air);
            }
        }
    }
    for x in 3..10 {
        for z in 3..9 {
            for y in 2..=3 {
                add(&mut world, x, y, z, 1.0);
            }
            add(&mut world, x, 4, z, 0.5);
        }
    }
    for x in 15..19 {
        for z in 5..9 {
            add(&mut world, x, 2, z, 0.8);
            add(&mut world, x, 6, z, 0.6);
        }
    }
    add(&mut world, 24, h - 3, 12, 1.0);
    world
}

/// `wet_over_solid` against the definition (free water in a void cell over a solid one),
/// cell for cell and in order, before any step, after steps, and after edits under water (a
/// cave floor cell dug out from under its water, a wet pond cell filled with rock). Also the
/// event-driven read (`RouteWater::read`) against the scan (`read_scan`) and the definition:
/// the same faces with the same depths, in face order. Catches a shifted mask (the cell
/// under the water listed, or a cell over air), water in caves missed, the top or bottom
/// row dropped, columns out of order, and stale water after an edit.
#[test]
fn the_wet_set_read_is_the_wet_cells_over_solid_ground() {
    let mut world = water_world(24);
    let (mut trusted, mut cave, mut stacked, mut transit) = (0, false, false, false);
    let mut compare = |world: &World, at: &str| {
        let view = world.view();
        let mut got = Vec::new();
        if !view.wet_over_solid(&mut got) {
            return;
        }
        trusted += 1;
        let want = wet_over_solid_scan(world);
        assert_eq!(got, want, "{at}: the wet cells over solid ground, in column order");
        let plane = (view.config.width * view.config.depth) as usize;
        let mut cols: HashMap<usize, usize> = HashMap::new();
        for &i in &got {
            *cols.entry(i % plane).or_default() += 1;
            let (x, y, z) = ((i % plane) % view.config.width as usize, i / plane, (i % plane) / view.config.width as usize);
            cave |= (y as u32 + 1..view.config.height).any(|yy| view.is_solid(x as i64, yy, z as u32));
        }
        stacked |= cols.values().any(|&k| k >= 2);
        transit |= (0..view.free.len()).any(|i| view.free[i] > 0.0 && !got.contains(&i) && i / plane > 8);
        // The read off it lists the scan's faces and depths.
        let mut water = RouteWater::new(&view);
        water.read(&view, 0.0, f64::INFINITY);
        let event = water.wet_faces();
        water.read_scan(&view, 0.0);
        assert_eq!(event, water.wet_faces(), "{at}: the event-driven read lists the scan's faces and depths");
        assert_eq!(event, wet_faces_scan(world, 0.0), "{at}: the faces with water deeper than 0, by definition");
        water.read(&view, 0.1, f64::INFINITY);
        assert_eq!(water.wet_faces(), wet_faces_scan(world, 0.1), "{at}: over 0.1 m");
    };
    compare(&world, "before a step");
    world.step_with(1);
    compare(&world, "after a step");
    for k in 0..3 {
        world.step_with(1);
        compare(&world, &format!("after step {}", k + 2));
    }
    set(&mut world, 16, 1, 6, Material::Air);
    set(&mut world, 5, 2, 5, Material::Rock);
    compare(&world, "after the edits");
    world.step_with(1);
    compare(&world, "a step after the edits");
    assert!(trusted >= 6, "fixture: the stepped world has a trusted wet set ({trusted} reads)");
    assert!(cave && stacked, "fixture: water in a cave, and two wet faces in one column");
    assert!(transit, "fixture: some water in transit, over no solid cell");
}

/// A world taller than the solid masks: `wet_over_solid` declines, and the water read takes
/// the scan, listing the definition's faces and depths. Catches the fast path taken on a
/// world whose columns do not fit one mask word (water above row 127 lost or misplaced).
#[test]
fn a_tall_world_reads_its_water_by_masks() {
    // Exercise water above and below the first word boundary.
    let h = 130;
    let mut world = water_world(h);
    world.step_with(1);
    let view = world.view();
    let mut cells = Vec::new();
    assert!(view.wet_over_solid(&mut cells));
    assert!(!cells.is_empty());
    let mut water = RouteWater::new(&view);
    water.read(&view, 0.0, f64::INFINITY);
    let want = wet_faces_scan(&world, 0.0);
    assert!(want.len() > 10, "fixture: wet faces ({})", want.len());
    assert_eq!(water.wet_faces(), want);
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

fn wade_of(c: &FaunaConfig, f: Founder) -> f64 {
    let p = c.founder(f);
    p.wade_depth_m(&p.adult_body())
}

/// The depth cap changes no wade decision: with depths summed only past a cap at or above a
/// lineage's wade depth, its deep nodes are exactly the nodes `wadeable` (the full depth)
/// refuses; and every depth listed is the full depth when that is within the cap, else a
/// partial sum past the cap and within the full depth. Water of many depths over a stepped
/// pit floor. Catches a cap compared before adding the cell (a depth stopped short of the
/// wade), a partial sum read as a decision under a wade past the cap, and a listing that
/// drops a face whose partial sum passes `over` but not the cap.
#[test]
fn the_depth_cap_changes_no_wade_decision() {
    let (w, d, h) = (30, 18, 20);
    let mut world = pit_world(w, d, h, 7, &[(3..27, 3..15)]);
    let mut rng = Rng(0x5400_0005);
    for x in 3..27 {
        for z in 3..15 {
            let floor = 1 + rng.below(6) as u32;
            for y in 2..=floor {
                set(&mut world, x, y, z, Material::Rock);
            }
            for y in floor + 1..=6 {
                add(&mut world, x, y, z, 1.0);
            }
            add(&mut world, x, 7, z, rng.below(10) as f64 / 10.0);
        }
    }
    world.step_with(1);
    let view = world.view();
    let c = FaunaConfig::default();
    let wades: Vec<(Founder, f64)> = Founder::ALL.iter().map(|&f| (f, wade_of(&c, f))).filter(|&(_, w)| w >= 0.0 && w.is_finite()).collect();
    let over = wades.iter().map(|&(_, w)| w).fold(f64::INFINITY, f64::min);
    let deepest = wades.iter().map(|&(_, w)| w).fold(0.0, f64::max);
    let mut water = RouteWater::new(&view);
    let (mut truncated, mut decided, mut waded) = (0, 0, 0);
    for &(f, wade) in &wades {
        let mut terrain = c.walking_terrain(&view, c.founder(f));
        terrain.bind(&water);
        let mut keep = Vec::new();
        terrain.wadeable(&view, &mut keep);
        let want: Vec<u32> = (0..keep.len() as u32).filter(|&k| !keep[k as usize]).collect();
        for cap in [wade, deepest, wade + V / 3.0] {
            water.read(&view, over, cap);
            for (site, got) in water.wet_faces() {
                let full = view.water_depth_m(i64::from(site.x), site.y, site.z);
                if full <= cap {
                    assert_eq!(got.to_bits(), full.to_bits(), "{f:?} cap {cap}: {site:?} within the cap reads its full depth");
                } else {
                    assert!(got > cap && got <= full, "{f:?} cap {cap}: {site:?} past the cap reads a partial sum past it ({got} of {full})");
                    truncated += usize::from(got < full);
                }
            }
            let mut deep = Vec::new();
            terrain.deep_nodes(&water, &mut deep);
            assert_eq!(deep, want, "{f:?} (wade {wade}) cap {cap}: the deep nodes are the nodes it does not wade");
            decided += deep.len();
        }
        waded += keep.iter().zip(terrain.shape.faces.iter()).filter(|(k, f)| **k && view.water_depth_m(i64::from(f.x), f.y, f.z) > 0.0).count();
    }
    assert!(truncated > 0, "fixture: some depth summed only to the cap");
    assert!(decided > 0 && waded > 0, "fixture: some nodes refused for their water and some wet ones waded");
}

// ---------------------------------------------------------------------------------------
// Fauna::routes.

/// Each lineage's kept graph against a fresh build of the world as it stands; its `Arc`
/// against the last one: the same exactly when the graph is. When the graph changes back to
/// the one before its last change, the `Arc` handed out is that graph's.
struct Track {
    arc: Arc<RouteGraph>,
    fresh: RouteGraph,
    prev: Option<(Arc<RouteGraph>, RouteGraph)>,
}

fn check_routes(fauna: &mut Fauna, world: &World, order: &[Founder], tracks: &mut [Option<Track>], reuses: &mut usize, at: &str) {
    let view = world.view();
    for &f in order {
        let kept = fauna.routes(&view, f);
        let fresh = fauna.config.walking_graph(&view, fauna.config.founder(f));
        if let Some(why) = kept.differs_from(&fresh) {
            panic!("{at}: {f:?}'s kept graph is not the fresh one: {why}");
        }
        let next = match tracks[f.index()].take() {
            None => Track { arc: kept, fresh, prev: None },
            Some(t) => {
                let same = t.fresh.differs_from(&fresh).is_none();
                assert_eq!(Arc::ptr_eq(&t.arc, &kept), same, "{at}: {f:?}'s Arc is the last one exactly when its graph is (same = {same})");
                if same {
                    Track { arc: kept, ..t }
                } else {
                    if let Some((parc, pfresh)) = &t.prev
                        && pfresh.differs_from(&fresh).is_none()
                    {
                        assert!(Arc::ptr_eq(parc, &kept), "{at}: {f:?}'s graph changed back: the graph before comes back");
                        *reuses += 1;
                    }
                    Track { arc: kept, fresh, prev: Some((t.arc, t.fresh)) }
                }
            }
        };
        tracks[f.index()] = Some(next);
    }
    fauna.tick += 1;
}

fn tracks() -> Vec<Option<Track>> {
    (0..Founder::COUNT).map(|_| None).collect()
}

/// A terrain edit only under masked nodes (the deep pond's floor raised a layer at its
/// centre, the water still deeper than the wade over it) keeps the graph's `Arc` for each
/// lineage whose live graph it leaves equal; the next water change (deep water over the
/// pit's dry east, whose nodes key after the moved face, so the old and new terrain number
/// them differently) is flipped on the new terrain's numbering. Every lineage's kept graph
/// is the fresh build throughout, with a new `Arc` exactly when its graph changed. Catches the
/// next flips applied to the kept graph in the old terrain's numbering (the wrong nodes
/// flooded), and an equal graph handed out under a new `Arc` (every route field dropped).
#[test]
fn an_edit_under_masked_nodes_keeps_the_arc_and_the_next_flip_lands_on_the_twin() {
    let (w, d, h) = (40, 24, 16);
    let mut world = pit_world(w, d, h, 5, &[(4..20, 4..20), (22..36, 4..20)]);
    for z in 4..20 {
        for x in 4..20 {
            for y in 2..=5 {
                add(&mut world, x, y, z, 1.0);
            }
        }
    }
    world.step_with(1);
    let mut cells = Vec::new();
    assert!(world.view().wet_over_solid(&mut cells), "fixture: the water read takes the wet set");
    let c = config();
    let mut fauna = Fauna::new(c.clone());
    let mut t = tracks();
    let mut reuses = 0;
    check_routes(&mut fauna, &world, &Founder::ALL, &mut t, &mut reuses, "start");
    let wholes: Vec<RouteGraph> = Founder::ALL.iter().map(|&f| c.walking_terrain(&world.view(), c.founder(f)).whole()).collect();
    let before: Vec<Arc<RouteGraph>> = t.iter().map(|k| k.as_ref().expect("checked").arc.clone()).collect();
    // The floor raised a layer at the pond's centre: three full layers stay over it.
    set(&mut world, 12, 2, 12, Material::Rock);
    check_routes(&mut fauna, &world, &Founder::ALL, &mut t, &mut reuses, "the floor raised under the pond");
    let twins: Vec<Founder> = Founder::ALL
        .iter()
        .copied()
        .filter(|&f| {
            let terrain_moved = c.walking_terrain(&world.view(), c.founder(f)).whole().differs_from(&wholes[f.index()]).is_some();
            terrain_moved && Arc::ptr_eq(&before[f.index()], &t[f.index()].as_ref().expect("checked").arc)
        })
        .collect();
    assert!(!twins.is_empty(), "fixture: some lineage's terrain moved only under its masked nodes");
    let kept: Vec<Arc<RouteGraph>> = t.iter().map(|k| k.as_ref().expect("checked").arc.clone()).collect();
    // Deep water over the pit's dry east.
    for z in 4..20 {
        for x in 26..32 {
            for y in 2..=5 {
                add(&mut world, x, y, z, 1.0);
            }
        }
    }
    check_routes(&mut fauna, &world, &Founder::ALL, &mut t, &mut reuses, "deep water over the east");
    for f in &twins {
        assert!(!Arc::ptr_eq(&kept[f.index()], &t[f.index()].as_ref().expect("checked").arc), "fixture: {f:?}'s graph changed with the east flooded");
    }
    check_routes(&mut fauna, &world, &Founder::ALL, &mut t, &mut reuses, "a tick later");
}

/// The aquatic snail (an infinite wade depth) is never masked, whoever makes the tick's
/// shared water read: its graph holds every terrain node under deep water, and water that
/// changes other lineages' graphs leaves its `Arc`. Catches an infinite wade turned into a
/// depth cap of zero or a finite cutoff, and the snail masked for water past the others'.
#[test]
fn the_aquatic_snail_is_never_masked() {
    let (w, d, h) = (32, 20, 14);
    let mut world = pit_world(w, d, h, 5, &[(4..16, 4..16), (18..28, 4..16)]);
    for z in 4..16 {
        for x in 4..16 {
            for y in 2..=5 {
                add(&mut world, x, y, z, 1.0);
            }
        }
    }
    world.step_with(1);
    let c = config();
    assert_eq!(wade_of(&c, Founder::RippleSnail), f64::INFINITY, "fixture: the snail wades any depth");
    let mut fauna = Fauna::new(c.clone());
    let snail_first: Vec<Founder> = std::iter::once(Founder::RippleSnail).chain(Founder::ALL.iter().copied().filter(|&f| f != Founder::RippleSnail)).collect();
    let mut t = tracks();
    let mut reuses = 0;
    check_routes(&mut fauna, &world, &snail_first, &mut t, &mut reuses, "start");
    let snail = t[Founder::RippleSnail.index()].as_ref().expect("checked").arc.clone();
    let terrain = c.walking_terrain(&world.view(), c.founder(Founder::RippleSnail));
    assert_eq!(snail.node_count(), terrain.len(), "every terrain node is on the snail's graph");
    assert!((0..snail.faces.len()).all(|i| snail.is_node(i)));
    let pond = s(10, 1, 10);
    assert!(snail.face(pond).is_some(), "fixture: the pond floor is the snail's");
    let masked_elsewhere = Founder::ALL.iter().any(|&f| f != Founder::RippleSnail && t[f.index()].as_ref().expect("checked").arc.face(pond).is_none() && wade_of(&c, f).is_finite());
    assert!(masked_elsewhere, "fixture: the pond floor is too deep for some lineage");
    let others: Vec<Arc<RouteGraph>> = t.iter().map(|k| k.as_ref().expect("checked").arc.clone()).collect();
    for z in 4..16 {
        for x in 20..26 {
            for y in 2..=5 {
                add(&mut world, x, y, z, 1.0);
            }
        }
    }
    check_routes(&mut fauna, &world, &snail_first, &mut t, &mut reuses, "the east flooded");
    assert!(Arc::ptr_eq(&snail, &t[Founder::RippleSnail.index()].as_ref().expect("checked").arc), "the snail's graph is unchanged");
    assert!(
        Founder::ALL.iter().any(|&f| !Arc::ptr_eq(&others[f.index()], &t[f.index()].as_ref().expect("checked").arc)),
        "fixture: the flood changed some lineage's graph"
    );
}

/// Water rising and falling about a wade depth: a one-face hollow with a soil floor in rock
/// ground, filled just past the shallowest wader's wade depth (read from the config, so no
/// tuned depth is assumed) and draining into its floor, so that lineage's deep nodes go
/// from none to the hollow's face and back to none; then a second hollow filled the same
/// way. At every tick every lineage's kept graph is the fresh build, its `Arc` new exactly
/// when its graph changed, and when a graph changes back to the one before its last change
/// the old `Arc` comes back. Catches a change back re-wetted into a new `Arc` (fields
/// dropped for nothing), the wrong graph restored, and the next flip applied to the wrong
/// graph after a reuse.
#[test]
fn a_graph_changed_back_brings_back_the_graph_before() {
    let (w, d, h) = (24, 12, 12);
    let c = config();
    let ground = 6;
    let mut world = pit_world(w, d, h, ground, &[]);
    let hollows = [(6u32, 5u32), (17, 5)];
    // The shallowest wader that stands in a one-face hollow.
    let probe = {
        let mut p = pit_world(w, d, h, ground, &[]);
        for &(x, z) in &hollows {
            set(&mut p, x, ground, z, Material::Air);
        }
        p
    };
    let (lineage, wade) = Founder::ALL
        .iter()
        .map(|&f| (f, wade_of(&c, f)))
        .filter(|&(f, wade)| wade > 0.0 && wade.is_finite() && c.walking_graph(&probe.view(), c.founder(f)).face(s(hollows[0].0, ground - 1, hollows[0].1)).is_some())
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("fixture: some wader stands in a one-face hollow");
    let cells = (wade / V).floor() as u32 + 1;
    assert!(ground > cells, "fixture: the hollow is shallower than the ground ({cells} cells for {lineage:?})");
    for &(x, z) in &hollows {
        for y in ground - cells + 1..=ground {
            set(&mut world, x, y, z, Material::Air);
        }
        set(&mut world, x, ground - cells, z, Material::Soil);
        set(&mut world, x, ground - cells - 1, z, Material::Soil);
    }
    // Filled to a few millimetres past the wade depth.
    let fill = |world: &mut World, (x, z): (u32, u32)| {
        let mut left = (wade + 0.003) / V;
        for y in ground - cells + 1..=ground {
            add(world, x, y, z, left.min(1.0));
            left = (left - 1.0).max(0.0);
        }
    };
    world.step_with(1);
    let mut fauna = Fauna::new(c.clone());
    let mut t = tracks();
    let mut reuses = 0;
    check_routes(&mut fauna, &world, &Founder::ALL, &mut t, &mut reuses, "start");
    let mut filled_second = None;
    for tick in 0..40 {
        if tick == 0 {
            fill(&mut world, hollows[0]);
        }
        if reuses > 0 && filled_second.is_none() {
            fill(&mut world, hollows[1]);
            filled_second = Some(tick);
        }
        world.step_with(1);
        check_routes(&mut fauna, &world, &Founder::ALL, &mut t, &mut reuses, &format!("tick {tick}"));
        if filled_second.is_some_and(|k| tick > k + 1) {
            break;
        }
    }
    assert!(reuses > 0, "fixture: {lineage:?}'s graph changed back to the one before its last change");
    assert!(filled_second.is_some(), "fixture: a flip after the change back");
}
