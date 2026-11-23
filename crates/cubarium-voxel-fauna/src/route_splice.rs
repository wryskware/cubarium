//! **PATH-EXPORT: a lineage's terrain graph carried across a terrain change**
//! (`design/pathfinding-plan-2026-10-18.md` §3.2, §3.4): the graph the shared L0 would export
//! whole ([`crate::route_l0::SharedL0::export`]), built from the lineage's graph before the
//! change instead, re-read off the L0 only near the flips.
//!
//! **Why it is exact.** Let `R` be the lineage's [`crate::route_l0::Lineage::reach`]. A node
//! test, and an edge test owned by a face, read only columns within `R` of the face
//! (PATH-S3's argument), so outside the columns within `R` of a flipped cell every face keeps
//! its node bit and the edges it owns. Call the columns within `R + 1` the **dirty columns**
//! and their nodes the dirty nodes. An edge joins neighbouring columns, so an edge with an
//! end outside the dirty columns is owned outside the columns within `R`: it is as it was.
//! So a node outside the dirty columns keeps its face, and its row as faces (every entry is
//! an edge with an end outside); a dirty node's row is read off the L0 afresh
//! ([`crate::route_l0::SharedL0::row_of`], in the export's push order). The nodes stay in key
//! order, so the clean nodes keep their order and only shift by the dirty nodes gained or
//! lost before them: the splice copies their faces and rows in runs, renumbered.
//!
//! Costs: the dirty nodes' rows are a dig's own neighbourhood; the rest is copying (faces,
//! rows, the index, each node's cell) with a renumbering, no node test and no search.

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::Site;

use super::{Csr, NodeIndex, RawGraph, RouteGraph, RouteTerrain, site_key};

/// **What a terrain change did to one lineage's terrain graph** ([`RouteTerrain::spliced`]).
#[derive(Clone, Debug)]
pub(crate) struct Splice {
    /// Each old node's node now (`u32::MAX`: gone): a dirty node's by its face.
    pub(crate) map: Vec<u32>,
    /// Each node's old node, for the nodes outside the dirty columns (`u32::MAX`: a dirty
    /// node, whether or not its face was one before).
    pub(crate) inv: Vec<u32>,
    /// The old graph's nodes in the dirty columns, ascending; the new graph's, ascending.
    pub(crate) old_dirty: Vec<u32>,
    pub(crate) new_dirty: Vec<u32>,
}

impl Splice {
    /// Whether the two graphs have the same nodes, so number them the same.
    pub(crate) fn same_nodes(&self) -> bool {
        self.old_dirty.len() == self.new_dirty.len() && self.old_dirty.iter().all(|&i| self.map[i as usize] != u32::MAX)
    }

    /// Whether new node `j` is outside the dirty columns, with old node `inv[j]`.
    #[inline]
    pub(crate) fn clean_new(&self, j: usize) -> Option<usize> {
        let i = self.inv[j];
        (i != u32::MAX).then_some(i as usize)
    }

    /// Whether old node `i` is outside the dirty columns.
    #[inline]
    pub(crate) fn clean_old(&self, i: usize) -> bool {
        let j = self.map[i];
        j != u32::MAX && self.inv[j as usize] == i as u32
    }
}

/// One stretch of the new numbering: old nodes `i0..i0 + len` copied to `j0..`, or one dirty
/// node.
#[derive(Clone, Copy, Debug)]
enum Seg {
    Run { i0: usize, len: usize },
    Dirty(usize),
}

impl RouteTerrain {
    /// **PATH-EXPORT: this graph carried to `l0`'s terrain** (module docs): lineage `slot`'s
    /// terrain graph on it, node for node, row for row and index for index what
    /// [`RouteTerrain::from_l0`] reads off it, when `self` is the lineage's terrain graph read
    /// off an L0 of the same world before the flips `cells` (every cell whose solidity changed
    /// since, [`VoxelView::solid_changes_since`]). Its water is not bound. `None` when the
    /// graph cannot be carried (not read off an L0 of this map, a ring under 4 columns, or
    /// another lineage's shape): the caller exports it whole.
    pub(crate) fn spliced(&self, view: &VoxelView<'_>, l0: &crate::route_l0::SharedL0, slot: usize, cells: &[usize]) -> Option<(RouteTerrain, Splice)> {
        let g = &self.shape;
        let c = view.config;
        let (w, d) = (c.width, c.depth);
        let lin = *l0.lineages().get(slot)?;
        if !g.sorted || w < 4 || (g.width, g.depth, g.wrap_z) != (w, d, c.topology.wraps_z()) || g.wet.is_some() || lin.has_lines() != g.lines.is_some() {
            return None;
        }
        let cols_n = l0.columns().clone();
        let cols_o = g.index.cols.clone();
        if cols_o.dims() != (w, d) || cols_o.chunk_count() != cols_n.chunk_count() || g.index.remap.len() != cols_o.len() {
            return None;
        }
        let (near, list) = crate::route_l0::near_list(c, cells, lin.reach(c.voxel_m) + 1);
        // The dirty nodes, old and new.
        let mut old_dirty: Vec<u32> = Vec::new();
        let mut fresh: Vec<Site> = Vec::new();
        for &(x, z) in &list {
            old_dirty.extend(g.index.column(x, z).map(|i| i as u32));
            l0.column_nodes(x, z, slot, &mut fresh);
        }
        old_dirty.sort_unstable();
        fresh.sort_unstable_by_key(|&f| site_key(f));
        let faces_o = &g.faces;
        let n_o = faces_o.len();
        let pos: Vec<usize> = fresh
            .iter()
            .map(|&f| {
                let k = site_key(f);
                faces_o.partition_point(|&h| site_key(h) < k)
            })
            .collect();
        let n_n = n_o - old_dirty.len() + fresh.len();
        let mut faces: Vec<Site> = Vec::with_capacity(n_n);
        let mut map = vec![u32::MAX; n_o];
        let mut inv: Vec<u32> = Vec::with_capacity(n_n);
        let mut new_dirty: Vec<u32> = Vec::with_capacity(fresh.len());
        let mut segs: Vec<Seg> = Vec::new();
        let (mut i, mut a, mut b) = (0usize, 0usize, 0usize);
        loop {
            while b < fresh.len() && pos[b] <= i {
                segs.push(Seg::Dirty(b));
                new_dirty.push(faces.len() as u32);
                inv.push(u32::MAX);
                faces.push(fresh[b]);
                b += 1;
            }
            if i >= n_o {
                break;
            }
            if old_dirty.get(a).is_some_and(|&v| v as usize == i) {
                a += 1;
                i += 1;
                continue;
            }
            let e = old_dirty.get(a).map_or(n_o, |&v| v as usize).min(pos.get(b).copied().unwrap_or(n_o)).min(n_o);
            debug_assert!(e > i, "a run holds a node");
            let j0 = faces.len();
            faces.extend_from_slice(&faces_o[i..e]);
            for (t, m) in map[i..e].iter_mut().enumerate() {
                *m = (j0 + t) as u32;
            }
            inv.extend((i..e).map(|v| v as u32));
            segs.push(Seg::Run { i0: i, len: e - i });
            i = e;
        }
        debug_assert_eq!(faces.len(), n_n, "every node placed");
        debug_assert!(faces.windows(2).all(|p| site_key(p[0]) < site_key(p[1])), "nodes in key order");
        let id_of = |f: Site| faces.binary_search_by_key(&site_key(f), |&h| site_key(h)).ok();
        // A dirty old node whose face is still a node: its node now.
        for &i in &old_dirty {
            if let Ok(q) = fresh.binary_search_by_key(&site_key(faces_o[i as usize]), |&h| site_key(h)) {
                map[i as usize] = new_dirty[q];
            }
        }
        // Rows: the clean nodes' renumbered, the dirty nodes' read off the L0.
        let mut buf: Vec<(Site, bool)> = Vec::new();
        let mut rows = |old: &Csr, line: bool| -> Option<Csr> {
            let mut off: Vec<usize> = Vec::with_capacity(n_n + 1);
            let mut to: Vec<usize> = Vec::with_capacity(old.to.len() + 64);
            off.push(0);
            for seg in &segs {
                match *seg {
                    Seg::Run { i0, len } => {
                        let (s0, s1) = (old.off[i0], old.off[i0 + len]);
                        let base = to.len();
                        to.extend(old.to[s0..s1].iter().map(|&v| map[v] as usize));
                        off.extend(old.off[i0 + 1..=i0 + len].iter().map(|&o| o - s0 + base));
                    }
                    Seg::Dirty(q) => {
                        l0.row_of(fresh[q], slot, line, &mut buf);
                        for &(f, _) in &buf {
                            to.push(id_of(f)?);
                        }
                        off.push(to.len());
                    }
                }
            }
            debug_assert!(to.iter().all(|&j| j < n_n), "every row entry is a node");
            Some(Csr { off, to })
        };
        let adj = rows(&g.adj, false)?;
        let lines = match g.lines.as_deref() {
            Some(old) => Some(rows(old, true)?),
            None => None,
        };
        // The index on the L0's column table: an unrebuilt chunk's entries renumbered, a
        // rebuilt chunk's column by column (a clean column keeps its faces).
        let mo = |v: u32| if v == u32::MAX { v } else { map[v as usize] };
        let mut remap = vec![u32::MAX; cols_n.len()];
        for k in 0..cols_n.chunk_count() {
            let (bn, coln, ysn) = cols_n.chunk_faces(k);
            let (bo, colo, yso) = cols_o.chunk_faces(k);
            let (bn, bo) = (bn as usize, bo as usize);
            if cols_n.same_chunk(&cols_o, k) {
                for (r, &o) in remap[bn..bn + ysn.len()].iter_mut().zip(&g.index.remap[bo..bo + yso.len()]) {
                    *r = mo(o);
                }
                continue;
            }
            if coln.len() != colo.len() {
                return None;
            }
            for cc in 0..coln.len() - 1 {
                let (x, z) = cols_n.column_at(k, cc as u32);
                let (rn, ro) = (coln[cc] as usize..coln[cc + 1] as usize, colo[cc] as usize..colo[cc + 1] as usize);
                if near[(z * w + x) as usize] {
                    for t in rn {
                        remap[bn + t] = id_of(Site { x, y: ysn[t], z }).map_or(u32::MAX, |j| j as u32);
                    }
                } else {
                    if ysn[rn.clone()] != yso[ro.clone()] {
                        return None;
                    }
                    for (tn, to) in rn.zip(ro) {
                        remap[bn + tn] = mo(g.index.remap[bo + to]);
                    }
                }
            }
        }
        // Each node's cell over it.
        let mut above: Vec<usize> = Vec::with_capacity(n_n);
        for seg in &segs {
            match *seg {
                Seg::Run { i0, len } => above.extend_from_slice(&self.above[i0..i0 + len]),
                Seg::Dirty(q) => {
                    let f = fresh[q];
                    above.push(c.index(i64::from(f.x), f.y + 1, f.z));
                }
            }
        }
        let raw = RawGraph { faces, index: NodeIndex { cols: cols_n, remap }, adj, lines, gait: g.gait, climb: g.climb, width: w, depth: d, wrap_z: g.wrap_z, voxel_m: g.voxel_m };
        let shape = RouteGraph::unlabelled_sorted(raw, true);
        Some((RouteTerrain { shape, above, wade: self.wade, node_of: Vec::new() }, Splice { map, inv, old_dirty, new_dirty }))
    }

    /// **PATH-EXPORT's check**: where this terrain graph differs from `other` in any array a
    /// fresh export fills (the nodes, the rows and line rows in order, the index, each node's
    /// cell), or `None`.
    pub(crate) fn differs_in_arrays(&self, other: &RouteTerrain) -> Option<String> {
        let (a, b) = (&self.shape, &other.shape);
        if a.faces != b.faces {
            return Some(format!("nodes {} vs {}", a.faces.len(), b.faces.len()));
        }
        if a.adj != b.adj {
            let i = (0..a.faces.len()).find(|&i| a.adj[i] != b.adj[i]);
            return Some(format!("rows (first at node {i:?}: {:?})", i.map(|i| a.faces[i])));
        }
        if a.lines != b.lines {
            return Some("line rows".into());
        }
        if a.index.remap != b.index.remap {
            return Some("index".into());
        }
        if self.above != other.above {
            return Some("cells over the nodes".into());
        }
        if (a.climb, a.width, a.depth, a.wrap_z, a.sorted) != (b.climb, b.width, b.depth, b.wrap_z, b.sorted) {
            return Some("dimensions".into());
        }
        None
    }

    /// **PATH-S5's change set on a splice** ([`RouteTerrain::changes_from`], what it would
    /// find, read off the splice): into `dirty`, the route chunk of every node one graph has
    /// and the other lacks, and of every node both have whose row (as faces) or mask bit
    /// differs; each old node's node here when the numbering moved. A clean node keeps its
    /// row as faces, so only the dirty nodes and the clean ones whose mask bit flipped are
    /// looked at. `old_deep`, `deep`: the sorted masked nodes of each.
    pub(crate) fn changes_spliced(&self, old: &RouteTerrain, sp: &Splice, old_deep: &[u32], deep: &[u32], dirty: &mut Vec<usize>) -> Option<Vec<u32>> {
        let (a, b) = (&old.shape, &self.shape);
        let across = super::route_ver::chunks_across(b.width);
        let chunk = |f: Site| super::route_ver::chunk_at(across, f.x, f.z);
        let has = |list: &[u32], i: usize| list.binary_search(&(i as u32)).is_ok();
        let same_row = |i: usize, j: usize| {
            let (ra, rb) = (&a.adj[i], &b.adj[j]);
            ra.len() == rb.len() && ra.iter().zip(rb).all(|(&p, &q)| a.faces[p] == b.faces[q])
        };
        let mut kept = vec![false; sp.new_dirty.len()];
        for &i in &sp.old_dirty {
            let i = i as usize;
            match sp.map[i] {
                u32::MAX => dirty.push(chunk(a.faces[i])),
                j => {
                    let j = j as usize;
                    if let Ok(q) = sp.new_dirty.binary_search(&(j as u32)) {
                        kept[q] = true;
                    }
                    if has(old_deep, i) != has(deep, j) || !same_row(i, j) {
                        dirty.push(chunk(b.faces[j]));
                    }
                }
            }
        }
        for (q, &j) in sp.new_dirty.iter().enumerate() {
            if !kept[q] {
                dirty.push(chunk(b.faces[j as usize]));
            }
        }
        // A clean node's mask bit, either way: the clean old deep nodes renumbered (in order,
        // the clean nodes keeping theirs) against the clean new ones, in one walk.
        let mut olds = old_deep.iter().filter(|&&i| sp.clean_old(i as usize)).map(|&i| sp.map[i as usize]).peekable();
        let mut news = deep.iter().copied().filter(|&j| sp.clean_new(j as usize).is_some()).peekable();
        loop {
            match (olds.peek().copied(), news.peek().copied()) {
                (Some(x), Some(y)) if x == y => {
                    olds.next();
                    news.next();
                }
                (Some(x), y) if y.is_none_or(|y| x < y) => {
                    dirty.push(chunk(b.faces[x as usize]));
                    olds.next();
                }
                (_, Some(y)) => {
                    dirty.push(chunk(b.faces[y as usize]));
                    news.next();
                }
                _ => break,
            }
        }
        (!sp.same_nodes()).then(|| sp.map.clone())
    }
}

impl RouteGraph {
    /// **PATH-EXPORT: whether two live graphs across a splice are the same graph**
    /// ([`RouteGraph::differs_from`] finding nothing): `self` the live graph before on the old
    /// terrain graph's numbering, `new` the live graph after, `clean_flips` the clean nodes
    /// whose mask bit flipped between them ([`RouteGraph::spliced`]). A clean node keeps its
    /// face and rows, so they are the same graph exactly when no clean node's mask flipped, the
    /// dirty nodes on each graph are the same faces, and each has the same row and line row
    /// (as faces, its masked neighbours left out) on both.
    pub(crate) fn same_across(&self, new: &RouteGraph, sp: &Splice, clean_flips: usize) -> bool {
        if clean_flips != 0 || (self.climb, self.width, self.depth, self.wrap_z) != (new.climb, new.width, new.depth, new.wrap_z) || self.voxel_m.to_bits() != new.voxel_m.to_bits() {
            return false;
        }
        let olds = sp.old_dirty.iter().map(|&i| i as usize).filter(|&i| self.is_node(i));
        let news = sp.new_dirty.iter().map(|&j| j as usize).filter(|&j| new.is_node(j));
        let (olds, news): (Vec<usize>, Vec<usize>) = (olds.collect(), news.collect());
        let live_row = |g: &RouteGraph, rows: &Csr, i: usize| rows[i].iter().copied().filter(|&k| g.unmasked(k)).map(|k| g.faces[k]).collect::<Vec<Site>>();
        let lines_same = match (&self.lines, &new.lines) {
            (None, None) => true,
            (Some(p), Some(q)) => olds.iter().zip(&news).all(|(&i, &j)| live_row(self, p, i) == live_row(new, q, j)),
            _ => false,
        };
        olds.len() == news.len()
            && olds.iter().zip(&news).all(|(&i, &j)| self.faces[i] == new.faces[j] && live_row(self, &self.adj, i) == live_row(new, &new.adj, j))
            && lines_same
    }

    /// Whether `new`, across splice `sp`, is on the same terrain graph as `self` (the same
    /// faces, rows and line rows: [`RouteGraph::same_shape`]), `self` on the old terrain
    /// graph's numbering.
    pub(crate) fn same_shape_across(&self, new: &RouteGraph, sp: &Splice) -> bool {
        if !sp.same_nodes() {
            return false;
        }
        let rows_same = |p: &Csr, q: &Csr| sp.old_dirty.iter().all(|&i| p[i as usize] == q[i as usize]);
        rows_same(&self.adj, &new.adj)
            && match (&self.lines, &new.lines) {
                (None, None) => true,
                (Some(p), Some(q)) => rows_same(p, q),
                _ => false,
            }
    }
}
