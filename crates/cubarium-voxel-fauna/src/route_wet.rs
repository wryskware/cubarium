//! **PATH-S4: water flips as a per-lineage wet mask** (`design/pathfinding-plan-2026-10-18.md`
//! §3.3, §5). Water never changes a lineage's terrain graph: its live walking graph is the
//! terrain graph with the nodes under water deeper than the adult wades **masked**, one bit
//! per terrain node ([`RouteGraph::rewet`]). Every traversal skips a masked node, which is
//! exactly what the remapped graph before PATH-S4 left out (ROUTE-GRAPH's tight-edge proof,
//! [`super::RouteTerrain`]): the node set, the rows in order, the line rows, the components,
//! their sizes and canonical extents are the fresh build's, node for node, under the terrain
//! numbering instead of a compact one.
//!
//! A flip copies no whole-graph array. The faces, the index and the rows are the terrain
//! graph's, shared behind `Arc`s; the mask and the component labels are stored in fixed
//! chunks behind `Arc`s ([`CowVec`]), so a re-wetted graph shares every chunk it did not
//! write with the graph before it, and the graph before stays valid for whoever holds it.
//!
//! The components are repaired where the flip is ([`Components`]): each node carries a
//! component *slot*, and each slot its canonical id (its lowest face's key), size and extent,
//! so renaming a component writes one slot, not its nodes.
//! - **A node dries** (unmasked): it joins the components of its live neighbours; the
//!   largest keeps its slot and the others are relabelled into it (smaller to larger). The id
//!   is the least of theirs and the node's key; the extents merge as arcs about the node's
//!   column.
//! - **A node floods** (masked): searches from each of its live neighbours run in turn, a node
//!   at a time, merging when they meet (Even's interleaved search). When all meet, the
//!   component only lost the node; when all but one have closed, the closed ones are the
//!   pieces split off, enumerated, and the open one keeps the slot. The cost is local unless
//!   a large piece really splits off, and a search past [`SPLIT_BUDGET`] nodes relabels the
//!   one component whole instead.
//! - **The rest keeps its slot**: its size is counted, its id moves only when its lowest node
//!   left it (the next is the first of its nodes after it in key order, the nodes being in key
//!   order), and its extent shrinks only at a boundary row or column the removed nodes held,
//!   read off the column table.
//!
//! Many flips at once (past [`LOCAL_FLIPS`] or a fraction of the graph) relabel the whole
//! graph in one pass, as does a slot table grown past twice its live slots.

use std::collections::VecDeque;
use std::sync::Arc;

use cubarium_voxel_flora::Site;
use rustc_hash::{FxHashMap, FxHashSet};

use super::{ComponentId, Csr, EXTENT_WIDE, RouteGraph, site_key};

/// A [`CowVec`] chunk's length, as a shift.
const CHUNK_SHIFT: u32 = 12;
const CHUNK_LEN: usize = 1 << CHUNK_SHIFT;

/// The most flips one re-wetting repairs locally before relabelling the whole graph (with
/// [`LOCAL_FRACTION`]): a pure work bound, not a knob.
pub(crate) const LOCAL_FLIPS: usize = 256;
/// ... or one flip per this many live nodes, when that is more.
pub(crate) const LOCAL_FRACTION: usize = 64;
/// The most nodes a flood's split search visits before relabelling the component whole.
pub(crate) const SPLIT_BUDGET: usize = 1 << 14;
/// A component this small has its new lowest node found by walking it, not by a scan.
const WALK_SMALL: u32 = 4096;

/// **A vector in fixed chunks behind `Arc`s**: a clone shares every chunk, and a write copies
/// the one chunk it lands in (when it is shared).
#[derive(Clone, Debug)]
pub(crate) struct CowVec<T> {
    len: usize,
    chunks: Vec<Arc<Vec<T>>>,
}

impl<T: Clone> CowVec<T> {
    pub(crate) fn from_vec(v: Vec<T>) -> CowVec<T> {
        let len = v.len();
        let chunks = v.chunks(CHUNK_LEN).map(|c| Arc::new(c.to_vec())).collect();
        CowVec { len, chunks }
    }

    /// PATH-EXPORT: the vector of `len` items `f(0..len)`, written straight into its chunks.
    pub(crate) fn from_fn(len: usize, mut f: impl FnMut(usize) -> T) -> CowVec<T> {
        let chunks = (0..len.div_ceil(CHUNK_LEN))
            .map(|c| {
                let r = c * CHUNK_LEN..((c + 1) * CHUNK_LEN).min(len);
                let mut v = Vec::with_capacity(CHUNK_LEN);
                v.extend(r.map(&mut f));
                Arc::new(v)
            })
            .collect();
        CowVec { len, chunks }
    }

    #[inline]
    pub(crate) fn get(&self, i: usize) -> &T {
        &self.chunks[i >> CHUNK_SHIFT][i & (CHUNK_LEN - 1)]
    }

    #[inline]
    pub(crate) fn set(&mut self, i: usize, x: T) {
        Arc::make_mut(&mut self.chunks[i >> CHUNK_SHIFT])[i & (CHUNK_LEN - 1)] = x;
    }

    pub(crate) fn push(&mut self, x: T) {
        if self.len.is_multiple_of(CHUNK_LEN) {
            self.chunks.push(Arc::new(Vec::with_capacity(CHUNK_LEN)));
        }
        Arc::make_mut(self.chunks.last_mut().expect("a chunk")).push(x);
        self.len += 1;
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> + '_ {
        self.chunks.iter().flat_map(|c| c.iter())
    }

    pub(crate) fn bytes(&self) -> usize {
        self.chunks.iter().map(|c| c.capacity() * std::mem::size_of::<T>()).sum::<usize>() + self.chunks.capacity() * std::mem::size_of::<usize>()
    }
}

/// Whether bit `i` of `bits` is set.
#[inline]
pub(crate) fn bit(bits: &CowVec<u64>, i: usize) -> bool {
    (bits.get(i >> 6) >> (i & 63)) & 1 != 0
}

fn set_bit(bits: &mut CowVec<u64>, i: usize, on: bool) {
    let w = *bits.get(i >> 6);
    let m = 1u64 << (i & 63);
    bits.set(i >> 6, if on { w | m } else { w & !m });
}

/// The mask of the nodes `keep` leaves out, or `None` when it keeps every node.
pub(crate) fn mask_of(keep: &[bool]) -> Option<CowVec<u64>> {
    if keep.iter().all(|&k| k) {
        return None;
    }
    let mut words = vec![0u64; keep.len().div_ceil(64)];
    for (i, _) in keep.iter().enumerate().filter(|(_, k)| !**k) {
        words[i >> 6] |= 1 << (i & 63);
    }
    Some(CowVec::from_vec(words))
}

/// A node's slot when it is masked (on no component).
pub(crate) const NO_SLOT: u32 = u32::MAX;
/// What a masked node's component reads.
static NO_COMPONENT: ComponentId = ComponentId(u64::MAX);

/// One component's record: its node count, the minimal arc of the ring covering its columns
/// (`x0` and its length `arc`, `width - 1` with `x0 = 0` when it covers every column), and the
/// rows it spans (`z0` and its length `zarc`): on a ring the least row and `max - min`; on a
/// torus (WRAP-FAUNA) the minimal arc of the `z` axis covering its rows, as `x`'s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Comp {
    size: u32,
    x0: u32,
    arc: u32,
    z0: u32,
    zarc: u32,
}

/// **Each node's walkable component** (PATH-S4): indexed by node like the `Vec` it replaces
/// (`components[i]`, `components.iter()`), a masked node reading an id no component has.
/// Behind it, each node holds a slot and each slot a component's canonical id, size and
/// extent, all in [`CowVec`]s.
#[derive(Clone, Debug)]
pub struct Components {
    slot: CowVec<u32>,
    ids: CowVec<ComponentId>,
    info: CowVec<Comp>,
    /// Slots in use.
    count: usize,
    /// WRAP-FAUNA: the depth when `z` wraps (a torus), else 0: what the `z` extents are
    /// measured on ([`Comp`]).
    zn: u32,
}

impl std::ops::Index<usize> for Components {
    type Output = ComponentId;
    fn index(&self, i: usize) -> &ComponentId {
        match *self.slot.get(i) {
            NO_SLOT => &NO_COMPONENT,
            s => self.ids.get(s as usize),
        }
    }
}

impl Components {
    /// The node count, masked nodes included.
    pub fn len(&self) -> usize {
        self.slot.len()
    }

    /// Whether there are no nodes.
    pub fn is_empty(&self) -> bool {
        self.slot.len() == 0
    }

    /// Each node's component, in node order.
    pub fn iter(&self) -> ComponentsIter<'_> {
        ComponentsIter { of: self, at: 0 }
    }

    /// Node `i`'s component, if `i` is a node on a component.
    pub fn get(&self, i: usize) -> Option<ComponentId> {
        (i < self.len()).then(|| self[i]).filter(|&k| k != NO_COMPONENT)
    }

    /// The number of components.
    pub fn count(&self) -> usize {
        self.count
    }

    #[inline]
    pub(crate) fn slot_of(&self, i: usize) -> u32 {
        *self.slot.get(i)
    }

    /// Node `i`'s component's node count (0 off every component).
    pub(crate) fn size_of(&self, i: usize) -> usize {
        match self.slot.get(i) {
            &NO_SLOT => 0,
            &s => self.info.get(s as usize).size as usize,
        }
    }

    /// Node `i`'s component's extent ([`RouteGraph::island`]'s reading).
    pub(crate) fn extent_of(&self, i: usize, width: u32) -> Option<(u32, u32)> {
        match self.slot.get(i) {
            &NO_SLOT => None,
            &s => Some(extent(self.info.get(s as usize), width, self.zn)),
        }
    }

    /// Every component's (size, extent), by id.
    pub(crate) fn table(&self, width: u32) -> FxHashMap<ComponentId, (usize, (u32, u32))> {
        self.ids.iter().zip(self.info.iter()).filter(|(k, _)| **k != NO_COMPONENT).map(|(&k, c)| (k, (c.size as usize, extent(c, width, self.zn)))).collect()
    }

    pub(crate) fn bytes(&self) -> usize {
        self.slot.bytes() + self.ids.bytes() + self.info.bytes()
    }

    fn alloc(&mut self, id: ComponentId, c: Comp) -> u32 {
        self.ids.push(id);
        self.info.push(c);
        self.count += 1;
        (self.ids.len() - 1) as u32
    }

    fn free(&mut self, s: u32) {
        self.ids.set(s as usize, NO_COMPONENT);
        self.info.set(s as usize, Comp::default());
        self.count -= 1;
    }

    /// Test hooks: a component's id and extent overwritten (the `differs_from` checks).
    #[cfg(test)]
    pub(crate) fn relabel_for_test(&mut self, old: ComponentId, new: ComponentId) {
        let s = self.ids.iter().position(|&k| k == old).expect("a component");
        self.ids.set(s, new);
    }

    #[cfg(test)]
    pub(crate) fn set_extent_for_test(&mut self, id: ComponentId, (ex, ez): (u32, u32), width: u32) {
        let s = self.ids.iter().position(|&k| k == id).expect("a component");
        let mut c = *self.info.get(s);
        c.arc = if ex == EXTENT_WIDE { width - 1 } else { ex };
        c.zarc = if ez == EXTENT_WIDE { self.zn.saturating_sub(1) } else { ez };
        self.info.set(s, c);
    }
}

/// [`Components::iter`].
pub struct ComponentsIter<'a> {
    of: &'a Components,
    at: usize,
}

impl<'a> Iterator for ComponentsIter<'a> {
    type Item = &'a ComponentId;
    fn next(&mut self) -> Option<&'a ComponentId> {
        let of: &'a Components = self.of;
        (self.at < of.len()).then(|| {
            self.at += 1;
            &of[self.at - 1]
        })
    }
}

impl<'a> IntoIterator for &'a Components {
    type Item = &'a ComponentId;
    type IntoIter = ComponentsIter<'a>;
    fn into_iter(self) -> ComponentsIter<'a> {
        self.iter()
    }
}

/// A component's extent as the graph reads it: the arc, [`EXTENT_WIDE`] at half the ring or
/// more, and the rows' span: `max - min` on a ring; on a torus (`zn` its depth) the rows' arc,
/// [`EXTENT_WIDE`] at half the depth or more, as `x`'s (WRAP-FAUNA).
fn extent(c: &Comp, width: u32, zn: u32) -> (u32, u32) {
    let wide = |arc: u32, n: u32| if u64::from(arc) * 2 >= u64::from(n) { EXTENT_WIDE } else { arc };
    (wide(c.arc, width), if zn > 0 { wide(c.zarc, zn) } else { c.zarc })
}

/// WRAP-FAUNA: row `z0 + d` of a record's rows, round a torus `zn` deep (`zn` 0: a ring).
#[inline]
fn row_at(zn: u32, z0: u32, d: u32) -> u32 {
    if zn > 0 { (z0 + d) % zn } else { z0 + d }
}

/// **An arc `(start, arc)` on an axis `n` long after values `removed` left it** (the shrink
/// [`RouteGraph::repair_rest`] makes on each axis): an end shrinks only past a value it lost
/// and `holds` no longer holds. A wrapping axis's whole arc (`arc >= n - 1`) becomes the arc
/// after the values gone, which are one run (a connected component's values are one arc); a
/// bounded axis never wraps.
fn shrink_arc(start: u32, arc: u32, n: u32, wraps: bool, removed: &FxHashSet<u32>, holds: impl Fn(u32) -> bool) -> (u32, u32) {
    let at = |d: u32| if wraps { (start + d) % n } else { start + d };
    if wraps && arc >= n - 1 {
        let mut gone: Vec<u32> = removed.iter().copied().filter(|&v| !holds(v)).collect();
        if gone.is_empty() {
            return (start, arc);
        }
        gone.sort_unstable();
        let set: FxHashSet<u32> = gone.iter().copied().collect();
        let last = *gone.iter().find(|&&v| !set.contains(&((v + 1) % n))).expect("the values left are one arc");
        return ((last + 1) % n, n - gone.len() as u32 - 1);
    }
    let (mut a, mut b) = (0u32, arc);
    while a < b && removed.contains(&at(a)) && !holds(at(a)) {
        a += 1;
    }
    while b > a && removed.contains(&at(b)) && !holds(at(b)) {
        b -= 1;
    }
    (at(a), b - a)
}

/// **The components of `faces` and `adj` less the nodes `wet` masks** on a ring `width` round
/// ([`label_on`] on a ring; the depth does not enter). For callers that know only the width;
/// a graph's own labelling is [`label_on`] with its topology.
#[allow(dead_code)]
pub(super) fn label(faces: &[Site], adj: &Csr, wet: Option<&CowVec<u64>>, width: u32) -> (Components, usize) {
    label_on(faces, adj, wet, cubarium_voxel::Wrap::ring(width, u32::MAX))
}

/// **The components of `faces` and `adj` less the nodes `wet` masks** on the columns `wrap`,
/// in one pass: the walk of the graph build before PATH-S4 (`RouteGraph::from_raw`), each
/// component's id its lowest face's key and its x extent the minimal arc covering its columns,
/// read off the walk; its z extent likewise on a torus (WRAP-FAUNA: z unwrapped along the
/// walk as x is), and the least row and `max - min` on a ring. With the live node count.
pub(super) fn label_on(faces: &[Site], adj: &Csr, wet: Option<&CowVec<u64>>, wrap: cubarium_voxel::Wrap) -> (Components, usize) {
    let width = wrap.width;
    let n = faces.len();
    let masked = |i: usize| wet.is_some_and(|w| bit(w, i));
    let w = i64::from(width);
    let zn = if wrap.wrap_z { wrap.depth } else { 0 };
    let mut slot = vec![NO_SLOT; n];
    let mut ux: Vec<i64> = vec![0; n];
    let mut uz: Vec<i64> = vec![0; n];
    let mut rows: Vec<u32> = Vec::new();
    let (mut ids, mut info) = (Vec::new(), Vec::new());
    let mut stack = Vec::new();
    let mut cols: Vec<u32> = Vec::new();
    let mut live = 0;
    for s0 in 0..n {
        if slot[s0] != NO_SLOT || masked(s0) {
            continue;
        }
        let k = ids.len() as u32;
        slot[s0] = k;
        ux[s0] = i64::from(faces[s0].x);
        uz[s0] = i64::from(faces[s0].z);
        let (mut x0, mut x1, mut z0, mut z1) = (ux[s0], ux[s0], uz[s0], uz[s0]);
        let mut low = site_key(faces[s0]);
        let mut size = 0u32;
        stack.push(s0);
        cols.clear();
        rows.clear();
        while let Some(i) = stack.pop() {
            size += 1;
            if cfg!(debug_assertions) {
                cols.push(faces[i].x);
                rows.push(faces[i].z);
            }
            for &j in &adj[i] {
                if slot[j] == NO_SLOT && !masked(j) {
                    slot[j] = k;
                    let d = (i64::from(faces[j].x) - i64::from(faces[i].x)).rem_euclid(w);
                    ux[j] = ux[i] + if d > w / 2 { d - w } else { d };
                    uz[j] = uz[i] + wrap.dz(i64::from(faces[i].z), i64::from(faces[j].z));
                    (x0, x1) = (x0.min(ux[j]), x1.max(ux[j]));
                    (z0, z1) = (z0.min(uz[j]), z1.max(uz[j]));
                    low = low.min(site_key(faces[j]));
                    stack.push(j);
                }
            }
        }
        live += size as usize;
        let arc = u32::try_from(x1 - x0).unwrap_or(u32::MAX).min(width.saturating_sub(1));
        let x0 = if arc == width.saturating_sub(1) { 0 } else { x0.rem_euclid(w) as u32 };
        debug_assert_eq!((x0, arc), arc_of(width, &mut cols), "the walk's arc");
        debug_assert!(cols.is_empty() || arc == super::covering_arc(&mut cols, width), "the walk's arc is the covering arc");
        // On a ring z never folds, so this is the least row and `max - min`.
        let (z0, zarc) = if zn > 0 {
            let zarc = u32::try_from(z1 - z0).unwrap_or(u32::MAX).min(zn - 1);
            (if zarc == zn - 1 { 0 } else { z0.rem_euclid(i64::from(zn)) as u32 }, zarc)
        } else {
            (z0 as u32, (z1 - z0) as u32)
        };
        debug_assert_eq!((z0, zarc), span_of(zn, &mut rows), "the walk's rows");
        ids.push(ComponentId(low));
        info.push(Comp { size, x0, arc, z0, zarc });
    }
    let count = ids.len();
    (Components { slot: CowVec::from_vec(slot), ids: CowVec::from_vec(ids), info: CowVec::from_vec(info), count, zn }, live)
}

/// WRAP-FAUNA: the rows `rows` (any order; sorted and deduplicated here) as a record's `(z0,
/// zarc)`: the least row and `max - min` on a ring (`zn` 0), the minimal covering arc of a
/// torus `zn` deep ([`arc_of`]). `(0, 0)` for none.
fn span_of(zn: u32, rows: &mut Vec<u32>) -> (u32, u32) {
    if zn > 0 {
        return arc_of(zn, rows);
    }
    match (rows.iter().min(), rows.iter().max()) {
        (Some(&a), Some(&b)) => (a, b - a),
        _ => (0, 0),
    }
}

/// The minimal arc of the ring covering `cols` (sorted and deduplicated here): its first
/// column and length, `(0, width - 1)` when every column is in it.
fn arc_of(width: u32, cols: &mut Vec<u32>) -> (u32, u32) {
    cols.sort_unstable();
    cols.dedup();
    let m = cols.len();
    if m == 0 {
        return (0, 0);
    }
    if m as u32 >= width {
        return (0, width.saturating_sub(1));
    }
    // The widest gap between occupied columns, the ring's wrap included, starts the arc.
    let mut best = (cols[0] + width - cols[m - 1], 0usize);
    for i in 0..m - 1 {
        let g = cols[i + 1] - cols[i];
        if g > best.0 {
            best = (g, i + 1);
        }
    }
    (cols[best.1], width - best.0)
}

/// The arcs of components that each hold a column next to column `xu` (within one), and `xu`
/// itself, merged: one arc, every column when they wrap the ring.
fn merge_arcs(width: u32, xu: u32, arcs: impl Iterator<Item = (u32, u32)>) -> (u32, u32) {
    let w = i64::from(width);
    let (mut lo, mut hi) = (0i64, 0i64);
    for (x0, arc) in arcs {
        if arc >= width - 1 {
            return (0, width - 1);
        }
        let mut r = (i64::from(x0) - i64::from(xu)).rem_euclid(w);
        if r > 1 {
            r -= w;
        }
        lo = lo.min(r);
        hi = hi.max(r + i64::from(arc));
    }
    if hi - lo >= w - 1 { (0, width - 1) } else { ((i64::from(xu) + lo).rem_euclid(w) as u32, (hi - lo) as u32) }
}

/// What one re-wetting did ([`RouteGraph::rewet`]; PATH-S4's readout).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rewet {
    /// Nodes flipped.
    pub flips: usize,
    /// Whether the components were repaired locally (else relabelled whole).
    pub local: bool,
    /// Nodes the local repair walked (searches, relabels, scans).
    pub visited: usize,
    /// Components relabelled whole after a split search ran past its budget.
    pub over_budget: usize,
}

/// How a flood's split search ended.
enum Search {
    /// Every neighbour still reaches every other: the component only lost the node.
    Connected,
    /// The closed searches' nodes (each a piece split off), and a node of the open one (the
    /// rest), if one stayed open.
    Split { pieces: Vec<Vec<usize>>, rest: Option<usize> },
    /// Past the budget.
    Over,
}

impl RouteGraph {
    /// Whether node `i` is on the graph (not masked for its water).
    #[inline]
    pub fn is_node(&self, i: usize) -> bool {
        i < self.faces.len() && self.wet.as_ref().is_none_or(|w| !bit(w, i))
    }

    /// The nodes on the graph, in order.
    pub fn nodes(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.faces.len()).filter(move |&i| self.is_node(i))
    }

    /// The number of nodes on the graph (masked nodes aside).
    pub fn node_count(&self) -> usize {
        self.live
    }

    /// Node `i`'s row: its neighbours on the graph, in order.
    #[inline]
    pub(crate) fn row(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        self.adj[i].iter().copied().filter(move |&j| self.unmasked(j))
    }

    /// Whether node `j` (a node of the terrain graph) is not masked.
    #[inline]
    pub(crate) fn unmasked(&self, j: usize) -> bool {
        self.wet.as_ref().is_none_or(|w| !bit(w, j))
    }

    /// **PATH-S4: this graph with the nodes `flips` names masked (`true`: under water deeper
    /// than the adult wades) or unmasked (`false`)**, its components repaired where the
    /// flips are. The result is the graph [`super::RouteTerrain::graph`] derives for the new
    /// mask, and shares every chunk it did not write with this one. Node numbers are this
    /// graph's (the terrain's). A flip that leaves a node as it is does nothing.
    pub fn rewet(&self, flips: &[(u32, bool)]) -> (RouteGraph, Rewet) {
        let mut g = self.clone();
        // PATH-S5: another graph, so not this one's versions (its owner stamps it).
        g.stamp = None;
        let n = g.faces.len();
        let mut out = Rewet { flips: flips.len(), local: true, ..Rewet::default() };
        if g.wet.is_none() {
            g.wet = Some(CowVec::from_vec(vec![0u64; n.div_ceil(64)]));
        }
        let local = g.sorted && g.width >= 4 && flips.len() <= LOCAL_FLIPS.max(g.live / LOCAL_FRACTION);
        if !local {
            let wet = g.wet.as_mut().expect("made above");
            for &(k, deep) in flips {
                set_bit(wet, k as usize, deep);
            }
            g.relabel_all();
            out.local = false;
            return (g, out);
        }
        for &(k, deep) in flips {
            let k = k as usize;
            if deep == !g.is_node(k) {
                continue;
            }
            if deep { g.flood(k, &mut out) } else { g.dry(k, &mut out) }
        }
        if g.components.ids.len() > 2 * g.components.count + 1024 {
            g.relabel_all();
        }
        (g, out)
    }

    /// **PATH-EXPORT: the live graph on terrain graph `shape`, carried from this one across
    /// splice `sp`** ([`super::route_splice`]): `self` the live graph on the old terrain
    /// graph's numbering, `deep` the sorted nodes of `shape` the new graph masks. The result
    /// is [`super::RouteTerrain::graph`]'s for that mask (its nodes, rows, mask, components,
    /// sizes and canonical extents), its components repaired where the change is:
    ///
    /// 1. on this graph, the nodes the change removes are masked at once — every dirty node,
    ///    and every clean node now under water — and each component they leave is searched
    ///    from their live neighbours at once ([`RouteGraph::flood_set`]), so it splits only
    ///    where they held it together;
    /// 2. the labels move to the new numbering with every dirty node masked (the clean nodes
    ///    keep their faces and rows, so their components stand);
    /// 3. the dirty nodes the new graph keeps, and the clean nodes the water left, are
    ///    unmasked one by one ([`RouteGraph::dry`]), joining the components they touch.
    ///
    /// With the clean nodes whose mask bit flipped. `None` when the change is too large to
    /// repair locally (past a quarter of the live nodes) or the graphs are not in key order:
    /// the caller labels the graph whole.
    pub(crate) fn spliced(&self, shape: &RouteGraph, sp: &super::route_splice::Splice, deep: &[u32]) -> Option<(RouteGraph, Rewet, usize)> {
        let (n_o, n_n) = (self.faces.len(), shape.faces.len());
        if !(self.sorted && shape.sorted && self.width >= 4 && sp.map.len() == n_o && sp.inv.len() == n_n) {
            return None;
        }
        let mut words = vec![0u64; n_n.div_ceil(64)];
        for &j in deep {
            words[j as usize >> 6] |= 1 << (j & 63);
        }
        let deep_at = |j: usize| (words[j >> 6] >> (j & 63)) & 1 != 0;
        // What leaves the old graph: the dirty nodes on it, and the clean nodes the water took.
        let mut gone: Vec<usize> = sp.old_dirty.iter().map(|&i| i as usize).filter(|&i| self.is_node(i)).collect();
        let mut clean_flips = 0usize;
        for &j in deep {
            if let Some(i) = sp.clean_new(j as usize)
                && self.is_node(i)
            {
                gone.push(i);
                clean_flips += 1;
            }
        }
        // What joins the new graph: its dirty nodes out of the water, and the clean nodes
        // the water left.
        let mut back: Vec<usize> = sp.new_dirty.iter().map(|&j| j as usize).filter(|&j| !deep_at(j)).collect();
        if let Some(wet) = &self.wet {
            for (wi, &word) in wet.iter().enumerate() {
                let mut m = word;
                while m != 0 {
                    let i = wi * 64 + m.trailing_zeros() as usize;
                    m &= m - 1;
                    if i < n_o && sp.clean_old(i) && !deep_at(sp.map[i] as usize) {
                        back.push(sp.map[i] as usize);
                        clean_flips += 1;
                    }
                }
            }
        }
        if gone.len() + back.len() > LOCAL_FLIPS.max(self.live / 4) {
            return None;
        }
        gone.sort_unstable();
        back.sort_unstable();
        let mut out = Rewet { flips: gone.len() + back.len(), local: true, ..Rewet::default() };
        let mut g = self.clone();
        g.stamp = None;
        if g.wet.is_none() {
            g.wet = Some(CowVec::from_vec(vec![0u64; n_o.div_ceil(64)]));
        }
        g.flood_set(&gone, &mut out);
        // The labels on the new numbering, every dirty node and every node to come back masked.
        for &j in &sp.new_dirty {
            words[j as usize >> 6] |= 1 << (j & 63);
        }
        for &j in &back {
            words[j >> 6] |= 1 << (j & 63);
        }
        let slot = CowVec::from_fn(n_n, |j| sp.clean_new(j).map_or(NO_SLOT, |i| g.components.slot_of(i)));
        let mut h = shape.clone();
        h.stamp = None;
        h.wet = Some(CowVec::from_vec(words));
        h.components = Components { slot, ids: g.components.ids, info: g.components.info, count: g.components.count, zn: g.components.zn };
        h.live = g.live;
        for &j in &back {
            h.dry(j, &mut out);
        }
        if h.components.ids.len() > 2 * h.components.count + 1024 {
            h.relabel_all();
        }
        if deep.is_empty() {
            h.wet = None;
        }
        Some((h, out, clean_flips))
    }

    /// **PATH-EXPORT: the nodes `xs` masked at once** (ascending, each on the graph): each
    /// component they leave loses them, and is searched from their live neighbours together
    /// ([`RouteGraph::split_search`]), so it splits only where they held it together. As
    /// [`RouteGraph::flood`] for one node.
    fn flood_set(&mut self, xs: &[usize], out: &mut Rewet) {
        let mut by: Vec<(u32, usize)> = Vec::with_capacity(xs.len());
        for &v in xs {
            if !self.is_node(v) {
                continue;
            }
            let s = self.components.slot_of(v);
            debug_assert_ne!(s, NO_SLOT, "a node on the graph has a component");
            set_bit(self.wet.as_mut().expect("a mask"), v, true);
            self.components.slot.set(v, NO_SLOT);
            self.live -= 1;
            by.push((s, v));
        }
        by.sort_unstable();
        let mut at = 0;
        while at < by.len() {
            let s = by[at].0;
            let end = at + by[at..].iter().take_while(|e| e.0 == s).count();
            let removed: Vec<usize> = by[at..end].iter().map(|e| e.1).collect();
            at = end;
            let mut c = *self.components.info.get(s as usize);
            c.size -= removed.len() as u32;
            if c.size == 0 {
                self.components.free(s);
                continue;
            }
            let mut seeds: Vec<usize> = removed.iter().flat_map(|&v| self.row(v)).collect();
            seeds.sort_unstable();
            seeds.dedup();
            debug_assert!(!seeds.is_empty() && seeds.iter().all(|&j| self.components.slot_of(j) == s), "the nodes left neighbour the ones gone");
            let search = if seeds.len() == 1 { Search::Connected } else { self.split_search(s, &seeds, out) };
            match search {
                Search::Connected => self.repair_rest(s, c, &removed, seeds[0], out),
                Search::Split { pieces, rest } => {
                    let mut removed = removed;
                    for p in &pieces {
                        c.size -= p.len() as u32;
                        self.new_component(p);
                        removed.extend_from_slice(p);
                    }
                    match rest {
                        Some(r) => self.repair_rest(s, c, &removed, r, out),
                        None => {
                            debug_assert_eq!(c.size, 0, "every piece closed");
                            self.components.free(s);
                        }
                    }
                }
                Search::Over => {
                    out.over_budget += 1;
                    self.relabel_component(s, &seeds, out);
                }
            }
        }
    }

    /// The components relabelled in one pass over the graph as masked.
    fn relabel_all(&mut self) {
        let (c, live) = label_on(&self.faces, &self.adj, self.wet.as_ref(), self.route_wrap());
        self.components = c;
        self.live = live;
    }

    /// Whether column `(x, z)` holds a node of slot `s`.
    fn column_holds(&self, s: u32, x: u32, z: u32) -> bool {
        self.index.cols.column_ids(x, z).any(|g| {
            let i = self.index.remap[g as usize];
            i != u32::MAX && self.components.slot_of(i as usize) == s
        })
    }

    /// Node `v` masked: its component loses it, and splits where it held it together.
    fn flood(&mut self, v: usize, out: &mut Rewet) {
        let s = self.components.slot_of(v);
        debug_assert_ne!(s, NO_SLOT, "a node on the graph has a component");
        set_bit(self.wet.as_mut().expect("a mask"), v, true);
        self.components.slot.set(v, NO_SLOT);
        self.live -= 1;
        let mut c = *self.components.info.get(s as usize);
        c.size -= 1;
        if c.size == 0 {
            self.components.free(s);
            return;
        }
        let mut seeds: Vec<usize> = self.row(v).collect();
        seeds.sort_unstable();
        seeds.dedup();
        debug_assert!(!seeds.is_empty() && seeds.iter().all(|&j| self.components.slot_of(j) == s), "a node's neighbours share its component");
        let search = if seeds.len() == 1 { Search::Connected } else { self.split_search(s, &seeds, out) };
        match search {
            Search::Connected => self.repair_rest(s, c, &[v], seeds[0], out),
            Search::Split { pieces, rest } => {
                let mut removed = vec![v];
                for p in &pieces {
                    c.size -= p.len() as u32;
                    self.new_component(p);
                    removed.extend_from_slice(p);
                }
                match rest {
                    Some(r) => self.repair_rest(s, c, &removed, r, out),
                    None => {
                        debug_assert_eq!(c.size, 0, "every piece closed");
                        self.components.free(s);
                    }
                }
            }
            Search::Over => {
                out.over_budget += 1;
                self.relabel_component(s, &seeds, out);
            }
        }
    }

    /// Searches from each of `seeds` over slot `s`'s nodes, a node at a time in turn, merged
    /// when they meet; see [`Search`].
    fn split_search(&self, s: u32, seeds: &[usize], out: &mut Rewet) -> Search {
        let k = seeds.len();
        let mut owner: FxHashMap<usize, usize> = FxHashMap::default();
        let mut parent: Vec<usize> = (0..k).collect();
        let mut queue: Vec<VecDeque<usize>> = seeds.iter().map(|&sd| VecDeque::from([sd])).collect();
        let mut members: Vec<Vec<usize>> = seeds.iter().map(|&sd| vec![sd]).collect();
        for (q, &sd) in seeds.iter().enumerate() {
            owner.insert(sd, q);
        }
        fn find(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }
        let (mut classes, mut closed) = (k, Vec::new());
        let mut active: Vec<usize> = (0..k).collect();
        let mut seen = k;
        loop {
            let mut at = 0;
            while at < active.len() {
                let r0 = active[at];
                if parent[r0] != r0 {
                    active.swap_remove(at);
                    continue;
                }
                let Some(i) = queue[r0].pop_front() else {
                    closed.push(r0);
                    active.swap_remove(at);
                    if classes - closed.len() <= 1 {
                        out.visited += seen;
                        let pieces = closed.iter().map(|&c| std::mem::take(&mut members[c])).collect();
                        let rest = active.iter().copied().find(|&a| parent[a] == a).map(|a| members[a][0]);
                        return Search::Split { pieces, rest };
                    }
                    continue;
                };
                let mut r = r0;
                for j in self.row(i) {
                    if self.components.slot_of(j) != s {
                        continue;
                    }
                    match owner.get(&j).copied() {
                        None => {
                            owner.insert(j, r);
                            queue[r].push_back(j);
                            members[r].push(j);
                            seen += 1;
                        }
                        Some(o) => {
                            let ro = find(&mut parent, o);
                            if ro != r {
                                let (win, lose) = if members[ro].len() >= members[r].len() { (ro, r) } else { (r, ro) };
                                let q = std::mem::take(&mut queue[lose]);
                                queue[win].extend(q);
                                let m = std::mem::take(&mut members[lose]);
                                members[win].extend(m);
                                parent[lose] = win;
                                classes -= 1;
                                r = win;
                                if classes == 1 {
                                    out.visited += seen;
                                    return Search::Connected;
                                }
                                if classes - closed.len() == 1 {
                                    // Only this one is open: the closed ones split off.
                                    out.visited += seen;
                                    let pieces = closed.iter().map(|&c| std::mem::take(&mut members[c])).collect();
                                    return Search::Split { pieces, rest: Some(members[r][0]) };
                                }
                            }
                        }
                    }
                }
                if seen > SPLIT_BUDGET {
                    out.visited += seen;
                    return Search::Over;
                }
                at += 1;
            }
        }
    }

    /// A new slot for the closed piece `members` (taken off its old slot).
    fn new_component(&mut self, members: &[usize]) {
        let mut cols: Vec<u32> = members.iter().map(|&i| self.faces[i].x).collect();
        let (x0, arc) = arc_of(self.width, &mut cols);
        let low = members.iter().map(|&i| site_key(self.faces[i])).min().expect("a member");
        let mut rows: Vec<u32> = members.iter().map(|&i| self.faces[i].z).collect();
        let (z0, zarc) = span_of(self.components.zn, &mut rows);
        let s = self.components.alloc(ComponentId(low), Comp { size: members.len() as u32, x0, arc, z0, zarc });
        for &i in members {
            self.components.slot.set(i, s);
        }
    }

    /// Slot `s`'s component after it lost `removed` (no longer on `s`): `c` its record with
    /// the size counted, `member` one of its nodes. Its id moves only when its lowest node
    /// left; its extent shrinks only at a row or column `removed` held.
    fn repair_rest(&mut self, s: u32, mut c: Comp, removed: &[usize], member: usize, out: &mut Rewet) {
        let su = s as usize;
        let old = *self.components.ids.get(su);
        if let Some(&gone) = removed.iter().find(|&&i| site_key(self.faces[i]) == old.0) {
            let low = if c.size <= WALK_SMALL {
                let mut low = u64::MAX;
                let mut seen = FxHashSet::default();
                let mut stack = vec![member];
                seen.insert(member);
                while let Some(i) = stack.pop() {
                    low = low.min(site_key(self.faces[i]));
                    for j in self.row(i) {
                        if self.components.slot_of(j) == s && seen.insert(j) {
                            stack.push(j);
                        }
                    }
                }
                out.visited += seen.len();
                low
            } else {
                // The nodes are in key order, and every node of the rest keys above the one
                // that left: the first of them after it is the lowest.
                let j = (gone + 1..self.faces.len()).find(|&j| self.components.slot_of(j) == s).expect("the rest has nodes");
                out.visited += j - gone;
                site_key(self.faces[j])
            };
            self.components.ids.set(su, ComponentId(low));
        }
        let (w, zn) = (self.width, self.components.zn);
        let rows: FxHashSet<u32> = removed.iter().map(|&i| self.faces[i].z).collect();
        let cols: FxHashSet<u32> = removed.iter().map(|&i| self.faces[i].x).collect();
        // The rows first (each read across the columns' arc), then the columns (each read
        // down the rows' arc as it now is): on a ring the rows are a bounded axis, on a torus
        // (WRAP-FAUNA) an arc as the columns are.
        let row_holds = |z: u32| (0..=c.arc).any(|d| self.column_holds(s, (c.x0 + d) % w, z));
        (c.z0, c.zarc) = shrink_arc(c.z0, c.zarc, if zn > 0 { zn } else { self.depth }, zn > 0, &rows, row_holds);
        let col_holds = |x: u32| (0..=c.zarc).any(|d| self.column_holds(s, x, row_at(zn, c.z0, d)));
        (c.x0, c.arc) = shrink_arc(c.x0, c.arc, w, true, &cols, col_holds);
        self.components.info.set(su, c);
    }

    /// Slot `s`'s nodes walked from `seeds` and relabelled whole: the largest piece keeps
    /// the slot.
    fn relabel_component(&mut self, s: u32, seeds: &[usize], out: &mut Rewet) {
        let mut pieces: Vec<Vec<usize>> = Vec::new();
        let mut seen = FxHashSet::default();
        for &sd in seeds {
            if !seen.insert(sd) {
                continue;
            }
            let mut piece = vec![sd];
            let mut k = 0;
            while k < piece.len() {
                let i = piece[k];
                k += 1;
                for j in self.row(i) {
                    if self.components.slot_of(j) == s && seen.insert(j) {
                        piece.push(j);
                    }
                }
            }
            pieces.push(piece);
        }
        out.visited += seen.len();
        self.components.free(s);
        for p in &pieces {
            self.new_component(p);
        }
    }

    /// Node `u` unmasked: it joins its live neighbours' components into one.
    fn dry(&mut self, u: usize, out: &mut Rewet) {
        set_bit(self.wet.as_mut().expect("a mask"), u, false);
        self.live += 1;
        let f = self.faces[u];
        // Each neighbouring component, with a node of it next to `u`.
        let mut near: Vec<(u32, usize)> = Vec::new();
        for j in self.row(u) {
            let s = self.components.slot_of(j);
            if s != NO_SLOT && !near.iter().any(|&(t, _)| t == s) {
                near.push((s, j));
            }
        }
        let Some(&(t, _)) = near.iter().max_by_key(|&&(s, _)| (self.components.info.get(s as usize).size, std::cmp::Reverse(s))) else {
            let s = self.components.alloc(ComponentId(site_key(f)), Comp { size: 1, x0: f.x, arc: 0, z0: f.z, zarc: 0 });
            self.components.slot.set(u, s);
            return;
        };
        let mut c = *self.components.info.get(t as usize);
        let mut low = self.components.ids.get(t as usize).0.min(site_key(f));
        let arcs: Vec<(u32, u32)> = near.iter().map(|&(s, _)| self.components.info.get(s as usize)).map(|i| (i.x0, i.arc)).collect();
        (c.x0, c.arc) = merge_arcs(self.width, f.x, arcs.into_iter());
        // The rows: merged as arcs about the node's row on a torus (WRAP-FAUNA), as least
        // and greatest on a ring.
        let zn = self.components.zn;
        let zarcs: Vec<(u32, u32)> = near.iter().map(|&(s, _)| self.components.info.get(s as usize)).map(|i| (i.z0, i.zarc)).collect();
        (c.z0, c.zarc) = if zn > 0 {
            merge_arcs(zn, f.z, zarcs.into_iter())
        } else {
            let lo = zarcs.iter().map(|a| a.0).fold(f.z, u32::min);
            let hi = zarcs.iter().map(|a| a.0 + a.1).fold(f.z, u32::max);
            (lo, hi - lo)
        };
        c.size += 1;
        for &(o, at) in near.iter().filter(|&&(o, _)| o != t) {
            let oc = *self.components.info.get(o as usize);
            c.size += oc.size;
            low = low.min(self.components.ids.get(o as usize).0);
            // Relabel the smaller component into the larger.
            let mut stack = vec![at];
            self.components.slot.set(at, t);
            let mut moved = 1;
            let mut next: Vec<usize> = Vec::new();
            while let Some(i) = stack.pop() {
                next.clear();
                next.extend(self.row(i));
                for &j in &next {
                    if self.components.slot_of(j) == o {
                        self.components.slot.set(j, t);
                        stack.push(j);
                        moved += 1;
                    }
                }
            }
            debug_assert_eq!(moved, oc.size as usize, "the whole component relabelled");
            out.visited += moved;
            self.components.free(o);
        }
        self.components.slot.set(u, t);
        self.components.ids.set(t as usize, ComponentId(low));
        self.components.info.set(t as usize, c);
    }

    /// **PATH-S4's consistency check**: where this graph's component labels differ from a
    /// fresh labelling of its nodes as masked — ids, sizes, extents, and the arcs' and rows'
    /// positions the local repair reads — or `None`. Not for the live path.
    #[doc(hidden)]
    pub fn labels_differ(&self) -> Option<String> {
        let (fresh, live) = label_on(&self.faces, &self.adj, self.wet.as_ref(), self.route_wrap());
        if live != self.live {
            return Some(format!("live nodes {} vs {live}", self.live));
        }
        for i in 0..self.faces.len() {
            if self.components[i] != fresh[i] {
                return Some(format!("node {i} {:?}: {} vs {}", self.faces[i], self.components[i], fresh[i]));
            }
            let (a, b) = (self.components.slot_of(i), fresh.slot_of(i));
            if (a == NO_SLOT) != (b == NO_SLOT) {
                return Some(format!("node {i}: slot {a} vs {b}"));
            }
            if a != NO_SLOT && self.components.info.get(a as usize) != fresh.info.get(b as usize) {
                return Some(format!("node {i} {:?}: record {:?} vs {:?}", self.faces[i], self.components.info.get(a as usize), fresh.info.get(b as usize)));
            }
        }
        if self.components.count != fresh.count {
            return Some(format!("components {} vs {}", self.components.count, fresh.count));
        }
        None
    }
}

impl<T: cubarium_voxel::memory::HeapBytes> cubarium_voxel::memory::HeapBytes for CowVec<T> {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        cubarium_voxel::memory::HeapBytes::heap_bytes(&self.chunks, r, p);
    }
}
cubarium_voxel::heap_struct!(Comp {});
cubarium_voxel::heap_struct!(ComponentId {});
cubarium_voxel::heap_struct!(Components { slot, ids, info });

#[cfg(test)]
mod memory_tests {
    use super::*;
    use cubarium_voxel::memory::{HeapBytes, Report};

    #[test]
    fn shared_chunks_count_once_and_each_owners_slots_count() {
        let a = CowVec::from_vec(vec![3u32; 7]);
        let b = a.clone();
        let outer =
            (a.chunks.capacity() + b.chunks.capacity()) * std::mem::size_of::<Arc<Vec<u32>>>();
        let chunk = &a.chunks[0];
        let shared = chunk.capacity() * std::mem::size_of::<u32>()
            + std::mem::size_of::<Vec<u32>>()
            + 2 * std::mem::size_of::<usize>();
        let mut report = Report::default();
        a.heap_bytes(&mut report, "route");
        b.heap_bytes(&mut report, "route");
        assert_eq!(report.total(), outer + shared);
    }
}
