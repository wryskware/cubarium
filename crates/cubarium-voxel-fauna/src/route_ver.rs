//! **PATH-S5: versioned route-field caches** (`design/pathfinding-plan-2026-10-18.md` §3.6).
//!
//! A live walking graph handed out by [`crate::Fauna::routes`] carries a [`Stamp`]: the id of
//! its node numbering, its own version, and a version per route chunk (the shared L0's
//! [`crate::route_l0::CHUNK`]-column squares). Every version comes from one per-world counter
//! that only increases ([`Versions`]), so two graphs with equal versions of a chunk hold the
//! same there: its nodes (as faces), each node's row (as faces) and each node's wet-mask bit.
//! A graph derived from another keeps the versions of the chunks it did not change.
//!
//! The caches keyed on them ([`FieldKey`]):
//!
//! - a bounded field (a hunter's, a pack's reach) holds while every chunk its search read
//!   keeps its version: the chunks of the nodes it holds, and of the columns next to each node
//!   it expanded (an edge joins a column to one of its four neighbours; a masked neighbour is
//!   read and refused there). A search reads nothing else, so it would find the same steps
//!   from the same face. When only the numbering moved, the field is renumbered;
//! - an unbounded field (a den's, a pack's whole-graph field) holds while the lineage graph's
//!   version does (no L1/L2 yet, plan §3.6's abstract version).

use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::RouteGraph;

/// A route chunk's side, as a shift: the shared L0's chunk ([`crate::route_l0::CHUNK`]).
pub(crate) const CHUNK_SHIFT: usize = 5;
const _: () = assert!(1 << CHUNK_SHIFT == crate::route_l0::CHUNK as usize, "the L0's chunk");

/// The route chunks across `width` columns (or down `depth` rows).
pub(crate) fn chunks_across(width: u32) -> usize {
    (width as usize).div_ceil(1 << CHUNK_SHIFT)
}

/// The route chunks of a `width` × `depth` map.
pub(crate) fn chunk_count(width: u32, depth: u32) -> usize {
    chunks_across(width) * chunks_across(depth)
}

/// Column `(x, z)`'s route chunk, `across` chunks to a row.
#[inline]
pub(crate) fn chunk_at(across: usize, x: u32, z: u32) -> usize {
    (z as usize >> CHUNK_SHIFT) * across + (x as usize >> CHUNK_SHIFT)
}

impl RouteGraph {
    /// WRAP-FAUNA: the graph's columns as a [`cubarium_voxel::Wrap`] (its width, depth and
    /// topology), for the route modules' steps and spans.
    #[inline]
    pub(crate) fn route_wrap(&self) -> cubarium_voxel::Wrap {
        cubarium_voxel::Wrap { width: self.width, depth: self.depth, wrap_z: self.wrap_z }
    }
}

/// **The per-world version counter**: every number it hands out is new.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Versions {
    last: u64,
}

impl Versions {
    /// A version no one has had.
    pub(crate) fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }
}

/// **A live graph's versions** (plan §3.6).
#[derive(Debug)]
pub(crate) struct Stamp {
    /// Its node numbering's id: two graphs with equal ids number the same faces the same.
    pub(crate) numbering: u64,
    /// The lineage graph's version: new with every graph.
    pub(crate) version: u64,
    /// Per route chunk ([`chunk_at`]): the version of what a search reads there.
    pub(crate) chunks: Arc<[u64]>,
    /// The route chunks to a row.
    pub(crate) across: usize,
    /// From the numbering before (its id) to this one: each old node's node here
    /// (`u32::MAX`: gone).
    pub(crate) remap: Option<(u64, Arc<[u32]>)>,
}

impl Stamp {
    /// The stamp of a graph on a `width` × `depth` map that shares nothing with any before.
    pub(crate) fn fresh(v: &mut Versions, width: u32, depth: u32) -> Stamp {
        let all = v.next();
        Stamp {
            numbering: v.next(),
            version: v.next(),
            chunks: vec![all; chunk_count(width, depth)].into(),
            across: chunks_across(width),
            remap: None,
        }
    }

    /// The stamp of a graph derived from this one's: chunks `dirty` (any order, repeats
    /// allowed) changed, every other kept; `numbering`, when given, is the new numbering with
    /// the map from this one's.
    pub(crate) fn derived(&self, v: &mut Versions, dirty: impl IntoIterator<Item = usize>, numbering: Option<Arc<[u32]>>) -> Stamp {
        let mut chunks: Option<Vec<u64>> = None;
        let mut bump = 0;
        for k in dirty {
            let c = chunks.get_or_insert_with(|| {
                bump = v.next();
                self.chunks.to_vec()
            });
            c[k] = bump;
        }
        let (numbering, remap) = match numbering {
            Some(map) => (v.next(), Some((self.numbering, map))),
            None => (self.numbering, self.remap.clone()),
        };
        Stamp {
            numbering,
            version: v.next(),
            chunks: chunks.map_or_else(|| self.chunks.clone(), Into::into),
            across: self.across,
            remap,
        }
    }
}

/// **What a cached route field holds on** (plan §3.6's cache keys).
#[derive(Clone, Debug)]
pub(crate) enum FieldKey {
    /// Its graph had no stamp (a graph built from the world): it holds on that `Arc` alone.
    Unstamped,
    /// An unbounded field: it holds while the lineage graph's version is this.
    Whole(u64),
    /// A bounded field: it holds while every chunk its search read keeps the version listed
    /// (sorted by chunk); its node numbers are numbering `numbering`'s.
    Bounded { numbering: u64, touched: Box<[(u32, u64)]> },
}

/// How a cached field answered a request ([`check`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The same graph `Arc`.
    Same,
    /// Another graph whose versions show the field unchanged.
    Kept,
    /// As `Kept`, under a moved numbering: the field must be renumbered (the map given).
    Renumber,
    /// It does not hold: search again.
    Miss,
}

impl FieldKey {
    /// The key of a field found on `graph` out to `steps` (`u32::MAX`: unbounded).
    pub(crate) fn of(graph: &RouteGraph, field: &FxHashMap<usize, u32>, steps: u32) -> FieldKey {
        let Some(stamp) = graph.stamp.as_deref() else { return FieldKey::Unstamped };
        if steps == u32::MAX {
            return FieldKey::Whole(stamp.version);
        }
        FieldKey::Bounded { numbering: stamp.numbering, touched: touched(graph, stamp, field, steps) }
    }
}

/// **The chunks a search from a node out to `steps` read on `graph`**, with their versions,
/// sorted: [`RouteGraph::distances`] reads the row of every node it expands (closer than
/// `steps`) and the mask bit of every node in those rows, which lie in the node's column or
/// one of its four neighbours (`RouteGraph`'s edges); every node it reaches is in `field`.
pub(crate) fn touched(graph: &RouteGraph, stamp: &Stamp, field: &FxHashMap<usize, u32>, steps: u32) -> Box<[(u32, u64)]> {
    let wrap = graph.route_wrap();
    let across = stamp.across;
    let mut seen = vec![0u64; stamp.chunks.len().div_ceil(64)];
    let mut mark = |k: usize| seen[k >> 6] |= 1 << (k & 63);
    for (&i, &s) in field {
        let f = graph.faces[i];
        mark(chunk_at(across, f.x, f.z));
        if s < steps {
            // The four neighbouring columns: x round the ring; z across a torus's seam, and
            // none past a ring's walls.
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if let Some((x, z)) = wrap.step(f.x, f.z, dx, dz) {
                    mark(chunk_at(across, x, z));
                }
            }
        }
    }
    let mut out = Vec::new();
    for (word, &bits) in seen.iter().enumerate() {
        let mut b = bits;
        while b != 0 {
            let k = word * 64 + b.trailing_zeros() as usize;
            b &= b - 1;
            out.push((k as u32, stamp.chunks[k]));
        }
    }
    out.into_boxed_slice()
}

/// **Whether a field cached on `was` under `key` answers on `now`**.
pub(crate) fn check(key: &FieldKey, was: &Arc<RouteGraph>, now: &Arc<RouteGraph>) -> Answer {
    if Arc::ptr_eq(was, now) {
        return Answer::Same;
    }
    let Some(stamp) = now.stamp.as_deref() else { return Answer::Miss };
    match key {
        FieldKey::Unstamped => Answer::Miss,
        FieldKey::Whole(v) => {
            if *v == stamp.version {
                Answer::Kept
            } else {
                Answer::Miss
            }
        }
        FieldKey::Bounded { numbering, touched } => {
            if !touched.iter().all(|&(k, v)| stamp.chunks[k as usize] == v) {
                Answer::Miss
            } else if *numbering == stamp.numbering {
                Answer::Kept
            } else if stamp.remap.as_ref().is_some_and(|(from, _)| from == numbering) {
                Answer::Renumber
            } else {
                Answer::Miss
            }
        }
    }
}

/// `field`, found from node `goal`, renumbered onto `now`'s numbering by the map `now`'s stamp
/// carries from the one before, when `goal` is node `want` there; `None` if it is not, or if a
/// node of the field is gone (which unchanged chunks rule out).
pub(crate) fn renumber(now: &RouteGraph, goal: usize, want: usize, field: &FxHashMap<usize, u32>) -> Option<FxHashMap<usize, u32>> {
    let (_, map) = now.stamp.as_deref()?.remap.as_ref()?;
    let at = |i: usize| map.get(i).copied().filter(|&j| j != u32::MAX).map(|j| j as usize);
    if at(goal)? != want {
        return None;
    }
    let mut out = FxHashMap::with_capacity_and_hasher(field.len(), Default::default());
    for (&i, &s) in field {
        out.insert(at(i)?, s);
    }
    Some(out)
}

cubarium_voxel::heap_struct!(Stamp { chunks, remap });
impl cubarium_voxel::memory::HeapBytes for FieldKey {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        if let Self::Bounded { touched, .. } = self {
            cubarium_voxel::memory::HeapBytes::heap_bytes(
                touched,
                r,
                &cubarium_voxel::memory::child(p, "touched"),
            );
        }
    }
}
