//! **PATH-S2: the shared, chunked L0 route graph** (`design/pathfinding-plan-2026-10-18.md`
//! §2, §5, §8.2).
//!
//! One pass over 32 × 32-column, full-height chunks reads every support face of the terrain
//! once and annotates it for every lineage asked: a node bit where the lineage's disc stands
//! clear, a line bit where its wider line disc does too, and per candidate edge between
//! faces in neighbouring columns an edge bit and a line bit (step edges up to the largest
//! mutual step of the lineages, a climber's walls as climb edges carrying the climbers'
//! bits). Each lineage's [`crate::RouteGraph`] is then read off it ([`SharedL0::export`])
//! node for node, edge for edge and in the same row order as the monolithic build, so every
//! consumer reads the graph it read before.
//!
//! - **Faces** live in their chunk, grouped by column (local column `lz · w + lx`), each
//!   column's faces ascending in `y`: the [`Columns`] table, shared by every graph read off
//!   the L0, in place of a per-lineage `FxHashMap<Site, usize>`. A face's flat id is its
//!   chunk's base plus its local index.
//! - **The face set is every support face** (no lineage's test), so a lineage added later
//!   ([`SharedL0::annotate`]) annotates the same faces.
//! - **Edges are kept by their owning face** (the end that has the other as its `+x`,
//!   across the ring's seam, or `+z` neighbour; a climb's foot), sorted by (owner, dir, far
//!   face), in the owner's chunk. The far end is a local index in the chunk its column lies
//!   in, so an edge crosses a chunk border (or the seam) like any other.
//!
//! Every test is the monolithic build's own (`pose_clear`, `motor_walk`, `wall_ascent`,
//! `has_headroom`, the water and the depth edges), with the same arguments, so the bits are
//! exactly its verdicts.

use std::sync::Arc;

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::Site;

use crate::body::{StepLimits, has_headroom};

/// A chunk's side in columns.
pub(crate) const CHUNK: u32 = 32;

/// The most lineages one L0 annotates (one bit each).
pub(crate) const MAX_LINEAGES: usize = 16;

/// **The column table**: every face of one face set, by chunk and column. Shared (behind an
/// `Arc`) by every graph read off one L0 and the graphs derived from them.
#[derive(Clone, Debug)]
pub(crate) struct Columns {
    width: u32,
    depth: u32,
    /// Chunks across the ring.
    nx: u32,
    /// Chunk `cz · nx + cx`.
    chunks: Vec<ChunkCols>,
    /// The flat id of each chunk's first face; one more entry, the face count.
    base: Vec<u32>,
}

/// One chunk's columns and faces.
#[derive(Clone, Debug)]
struct ChunkCols {
    x0: u32,
    z0: u32,
    w: u32,
    /// Local column `c`'s faces are `col[c]..col[c + 1]`; `w · d + 1` entries.
    col: Vec<u32>,
    /// Each face's layer, ascending within a column.
    ys: Vec<u32>,
    /// Each face's local column.
    colof: Vec<u16>,
}

impl ChunkCols {
    fn site(&self, local: u32) -> Site {
        let c = u32::from(self.colof[local as usize]);
        Site { x: self.x0 + c % self.w, y: self.ys[local as usize], z: self.z0 + c / self.w }
    }

    fn column(&self, c: u32) -> std::ops::Range<u32> {
        self.col[c as usize]..self.col[c as usize + 1]
    }

    fn len(&self) -> u32 {
        self.ys.len() as u32
    }
}

impl Columns {
    /// The table of the faces `ys(x, z)` gives for each column (ascending layers).
    fn build(width: u32, depth: u32, mut ys: impl FnMut(u32, u32) -> Vec<u32>) -> Columns {
        let (nx, nz) = (width.div_ceil(CHUNK), depth.div_ceil(CHUNK));
        assert!(CHUNK * CHUNK <= u32::from(u16::MAX), "a chunk's columns fit a u16");
        let mut chunks = Vec::with_capacity((nx * nz) as usize);
        let mut base = Vec::with_capacity((nx * nz) as usize + 1);
        base.push(0u32);
        for cz in 0..nz {
            for cx in 0..nx {
                let (x0, z0) = (cx * CHUNK, cz * CHUNK);
                let (w, d) = (CHUNK.min(width - x0), CHUNK.min(depth - z0));
                let mut ch = ChunkCols { x0, z0, w, col: Vec::with_capacity((w * d + 1) as usize), ys: Vec::new(), colof: Vec::new() };
                ch.col.push(0);
                for lz in 0..d {
                    for lx in 0..w {
                        let c = lz * w + lx;
                        let col = ys(x0 + lx, z0 + lz);
                        debug_assert!(col.windows(2).all(|p| p[0] < p[1]), "a column's faces ascend");
                        ch.colof.extend(std::iter::repeat_n(c as u16, col.len()));
                        ch.ys.extend(col);
                        ch.col.push(ch.ys.len() as u32);
                    }
                }
                let last = *base.last().expect("one entry");
                base.push(last + ch.len());
                chunks.push(ch);
            }
        }
        Columns { width, depth, nx, chunks, base }
    }

    /// Every support face of `view`'s terrain.
    pub(crate) fn of_terrain(view: &VoxelView<'_>) -> Columns {
        Columns::build(view.config.width, view.config.depth, |x, z| view.supports_in_column(i64::from(x), z))
    }

    /// The table of `faces` (any order, no repeats).
    pub(crate) fn of_sites(width: u32, depth: u32, faces: &[Site]) -> Columns {
        let mut by: Vec<(u32, u32, u32)> = faces.iter().map(|f| (f.z, f.x, f.y)).collect();
        by.sort_unstable();
        Columns::build(width, depth, |x, z| {
            // Columns are asked in chunk order, not (z, x) order: find the column's run.
            let lo = by.partition_point(|&(fz, fx, _)| (fz, fx) < (z, x));
            by[lo..].iter().take_while(|&&(fz, fx, _)| (fz, fx) == (z, x)).map(|&(_, _, y)| y).collect()
        })
    }

    /// The number of faces.
    pub(crate) fn len(&self) -> usize {
        *self.base.last().expect("one entry") as usize
    }

    /// The chunk and local column of column `(x, z)`.
    fn locate(&self, x: u32, z: u32) -> (usize, u32) {
        let (cx, cz) = (x / CHUNK, z / CHUNK);
        let k = (cz * self.nx + cx) as usize;
        let ch = &self.chunks[k];
        (k, (z - ch.z0) * ch.w + (x - ch.x0))
    }

    /// The flat id of the face on `site`, if it is one.
    pub(crate) fn get(&self, site: Site) -> Option<u32> {
        if site.x >= self.width || site.z >= self.depth {
            return None;
        }
        let (k, c) = self.locate(site.x, site.z);
        let ch = &self.chunks[k];
        let r = ch.column(c);
        let ys = &ch.ys[r.start as usize..r.end as usize];
        let at = ys.iter().position(|&y| y == site.y)?;
        Some(self.base[k] + r.start + at as u32)
    }

    /// Bytes held (the readout's memory figure).
    pub(crate) fn bytes(&self) -> usize {
        self.chunks.iter().map(|c| c.col.capacity() * 4 + c.ys.capacity() * 4 + c.colof.capacity() * 2).sum::<usize>()
            + self.base.capacity() * 4
    }
}

/// **One lineage as the L0 annotates it**: the adult's disc, line disc, headroom, step and
/// walls, and the water it is refused for (`f64::INFINITY`: the terrain alone).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lineage {
    /// The bare disc's radius (the depth edges' test).
    r0: f64,
    /// The node and edge disc: the bare one grown by the margin.
    r: f64,
    /// The lines' disc, when wider than the nodes' (else the lines are every edge).
    r_line: Option<f64>,
    room: u32,
    step: StepLimits,
    climb: u32,
    walls: bool,
    wade: f64,
}

impl Lineage {
    /// `phys`' adult with clearances `margin_m` (nodes, edges) and `line_margin_m` (lines),
    /// refused for water deeper than `wade` metres: `RouteGraph::raw`'s parameters.
    pub(crate) fn of(phys: &crate::FounderPhysiology, voxel_m: f64, margin_m: f64, line_margin_m: f64, wade: f64) -> Lineage {
        let body = phys.adult_body();
        let step = phys.step_limits(voxel_m);
        let margin_m = margin_m.max(0.0);
        let r0 = body.footprint_radius();
        Lineage {
            r0,
            r: r0 + margin_m,
            r_line: (line_margin_m > margin_m).then(|| r0 + line_margin_m),
            room: body.headroom_voxels(voxel_m),
            step,
            climb: step.mutual(),
            walls: phys.climbs_walls,
            wade,
        }
    }

    /// Whether its graph keeps line edges apart from its edges.
    pub(crate) fn has_lines(&self) -> bool {
        self.r_line.is_some()
    }
}

/// One annotated edge, kept by its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Edge {
    /// The owner's local index in this chunk.
    owner: u32,
    /// The far end: its chunk, and its local index there.
    far_chunk: u32,
    far: u32,
    /// Step edges: 0 `+x`, 1 `+z`. Climbs: the index of the direction in `+x, -x, +z, -z`.
    dir: u8,
    /// The lineages whose graph has the edge, and whose lines have it.
    mask: u16,
    line: u16,
}

impl Edge {
    fn key(&self) -> (u32, u8, u32) {
        (self.owner, self.dir, self.far)
    }
}

/// One chunk's annotation.
#[derive(Clone, Debug, Default)]
struct ChunkAnn {
    /// Per face: the lineages whose disc stands clear on it.
    node: Vec<u16>,
    /// Per face: the lineages whose line disc stands clear on it too (every node bit of a
    /// lineage without a wider line disc).
    wide: Vec<u16>,
    /// Step edges by owner; face `p`'s are `steps[step_off[p]..step_off[p + 1]]`.
    steps: Vec<Edge>,
    step_off: Vec<u32>,
    /// Climb edges by foot, likewise.
    climbs: Vec<Edge>,
    climb_off: Vec<u32>,
}

/// **The shared annotated L0** of one terrain (module docs).
#[derive(Clone, Debug)]
pub(crate) struct SharedL0 {
    cols: Arc<Columns>,
    ann: Vec<ChunkAnn>,
    /// Every face as (chunk, local), in canonical key order ([`crate::encounter::site_key`]):
    /// the order a lineage's graph numbers its nodes in.
    order: Vec<(u32, u32)>,
    lineages: Vec<Lineage>,
    voxel_m: f64,
}

/// One lineage's graph read off the L0: its nodes in key order, each face's node (`u32::MAX`:
/// none) by flat id, and its rows (edges; lines when kept apart), each row in the monolithic
/// build's push order, with the length of each row's step band.
pub(crate) struct Export {
    pub(crate) cols: Arc<Columns>,
    pub(crate) faces: Vec<Site>,
    pub(crate) remap: Vec<u32>,
    pub(crate) adj: (Vec<usize>, Vec<usize>),
    pub(crate) adj_steps: Vec<usize>,
    pub(crate) lines: Option<((Vec<usize>, Vec<usize>), Vec<usize>)>,
    pub(crate) climb: u32,
}

/// Directions of the step candidates (the owner's `+x` and `+z` neighbours), and of the walls.
const STEP_DIRS: [(i64, i64); 2] = [(1, 0), (0, 1)];
const WALL_DIRS: [(i64, i64); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

impl SharedL0 {
    /// Every support face of `view`'s terrain, annotated for no lineage yet.
    pub(crate) fn new(view: &VoxelView<'_>) -> SharedL0 {
        let cols = Columns::of_terrain(view);
        let ann = cols.chunks.iter().map(|ch| {
            let n = ch.len() as usize;
            ChunkAnn { node: vec![0; n], wide: vec![0; n], step_off: vec![0; n + 1], climb_off: vec![0; n + 1], ..ChunkAnn::default() }
        }).collect();
        let mut keyed: Vec<(u64, u32, u32)> = Vec::with_capacity(cols.len());
        for (k, ch) in cols.chunks.iter().enumerate() {
            for local in 0..ch.len() {
                keyed.push((crate::encounter::site_key(ch.site(local)), k as u32, local));
            }
        }
        keyed.sort_unstable();
        let order = keyed.into_iter().map(|(_, k, l)| (k, l)).collect();
        SharedL0 { cols: Arc::new(cols), ann, order, lineages: Vec::new(), voxel_m: view.config.voxel_m }
    }

    /// **Annotate `lineages`** in one pass over the chunks (nodes, then edges, which read
    /// the neighbouring chunks' nodes), on the compute pool when `threads > 1`; their slots
    /// in order. `view` must be the terrain [`SharedL0::new`] read. Each chunk's results
    /// come back in chunk order and every bit is one pure test, so the annotation does not
    /// depend on `threads`.
    pub(crate) fn annotate(&mut self, view: &VoxelView<'_>, lineages: &[Lineage], threads: usize) -> Vec<usize> {
        let first = self.lineages.len();
        assert!(first + lineages.len() <= MAX_LINEAGES, "at most {MAX_LINEAGES} lineages share an L0");
        assert_eq!(view.config.voxel_m.to_bits(), self.voxel_m.to_bits(), "the L0's terrain");
        self.lineages.extend_from_slice(lineages);
        let slots: Vec<usize> = (first..self.lineages.len()).collect();
        if slots.is_empty() {
            return slots;
        }
        let new: Vec<(usize, Lineage)> = slots.iter().map(|&s| (s, self.lineages[s])).collect();
        let nk = self.cols.chunks.len();
        // Nodes.
        let parts = {
            let (cols, new) = (&*self.cols, &new);
            let jobs: Vec<crate::par::Job<'_, (Vec<u16>, Vec<u16>)>> =
                (0..nk).map(|k| -> crate::par::Job<'_, (Vec<u16>, Vec<u16>)> { Box::new(move || nodes_of(view, cols, k, new)) }).collect();
            crate::par::run(threads, jobs)
        };
        for (a, (node, wide)) in self.ann.iter_mut().zip(parts) {
            for (o, n) in a.node.iter_mut().zip(node) {
                *o |= n;
            }
            for (o, n) in a.wide.iter_mut().zip(wide) {
                *o |= n;
            }
        }
        // Edges.
        let parts = {
            let (cols, ann, new) = (&*self.cols, &self.ann, &new);
            let jobs: Vec<crate::par::Job<'_, (Vec<Edge>, Vec<Edge>)>> = (0..nk)
                .map(|k| -> crate::par::Job<'_, (Vec<Edge>, Vec<Edge>)> { Box::new(move || edges_of(view, cols, ann, k, new)) })
                .collect();
            crate::par::run(threads, jobs)
        };
        for (a, (steps, climbs)) in self.ann.iter_mut().zip(parts) {
            let n = a.node.len();
            a.steps = merge(std::mem::take(&mut a.steps), steps);
            a.step_off = offsets(&a.steps, n);
            a.climbs = merge(std::mem::take(&mut a.climbs), climbs);
            a.climb_off = offsets(&a.climbs, n);
        }
        slots
    }

    fn flat(&self, k: u32, local: u32) -> u32 {
        self.cols.base[k as usize] + local
    }

    /// **Lineage `slot`'s graph** (module docs): nodes in key order, rows in the monolithic
    /// build's push order: for each node in key order its `+x` then `+z` step edges by
    /// ascending far layer, each pushed into both ends' rows; then likewise every climb, by
    /// foot and direction.
    pub(crate) fn export(&self, slot: usize) -> Export {
        let bit = 1u16 << slot;
        let lin = self.lineages[slot];
        let n_all = self.cols.len();
        let mut remap = vec![u32::MAX; n_all];
        let mut faces = Vec::new();
        let mut nodes: Vec<(u32, u32)> = Vec::new();
        for &(k, l) in &self.order {
            if self.ann[k as usize].node[l as usize] & bit != 0 {
                remap[self.flat(k, l) as usize] = faces.len() as u32;
                faces.push(self.cols.chunks[k as usize].site(l));
                nodes.push((k, l));
            }
        }
        let rows = |line: bool| {
            let pick = |e: &Edge| if line { e.line & bit != 0 } else { e.mask & bit != 0 };
            let n = faces.len();
            let mut deg = vec![0usize; n];
            let mut band = vec![0usize; n];
            for (i, &(k, l)) in nodes.iter().enumerate() {
                let a = &self.ann[k as usize];
                for e in &a.steps[a.step_off[l as usize] as usize..a.step_off[l as usize + 1] as usize] {
                    if pick(e) {
                        let j = remap[self.flat(e.far_chunk, e.far) as usize] as usize;
                        deg[i] += 1;
                        deg[j] += 1;
                    }
                }
            }
            band.copy_from_slice(&deg);
            for (i, &(k, l)) in nodes.iter().enumerate() {
                let a = &self.ann[k as usize];
                for e in &a.climbs[a.climb_off[l as usize] as usize..a.climb_off[l as usize + 1] as usize] {
                    if pick(e) {
                        let j = remap[self.flat(e.far_chunk, e.far) as usize] as usize;
                        deg[i] += 1;
                        deg[j] += 1;
                    }
                }
            }
            let mut off = Vec::with_capacity(n + 1);
            off.push(0usize);
            for d in &deg {
                off.push(off.last().expect("one entry") + d);
            }
            let mut to = vec![0usize; *off.last().expect("one entry")];
            let mut at: Vec<usize> = off[..n].to_vec();
            for climbs in [false, true] {
                for (i, &(k, l)) in nodes.iter().enumerate() {
                    let a = &self.ann[k as usize];
                    let es = if climbs {
                        &a.climbs[a.climb_off[l as usize] as usize..a.climb_off[l as usize + 1] as usize]
                    } else {
                        &a.steps[a.step_off[l as usize] as usize..a.step_off[l as usize + 1] as usize]
                    };
                    for e in es {
                        if pick(e) {
                            let j = remap[self.flat(e.far_chunk, e.far) as usize] as usize;
                            to[at[i]] = j;
                            at[i] += 1;
                            to[at[j]] = i;
                            at[j] += 1;
                        }
                    }
                }
            }
            ((off, to), band)
        };
        let (adj, adj_steps) = rows(false);
        let lines = lin.has_lines().then(|| rows(true));
        Export { cols: self.cols.clone(), faces, remap, adj, adj_steps, lines, climb: lin.climb }
    }

    /// Bytes held, the column table included (the readout's memory figure).
    pub(crate) fn bytes(&self) -> usize {
        let e = std::mem::size_of::<Edge>();
        self.ann
            .iter()
            .map(|a| (a.node.capacity() + a.wide.capacity()) * 2 + (a.steps.capacity() + a.climbs.capacity()) * e + (a.step_off.capacity() + a.climb_off.capacity()) * 4)
            .sum::<usize>()
            + self.order.capacity() * 8
            + self.cols.bytes()
    }
}

/// Chunk `k`'s node and line bits for the lineages `new` (slot, lineage): each face's
/// `RouteGraph::raw` node tests (standable: support, the water, headroom; inside the depth
/// edges; the disc clear at its centre) and, on a node, the line disc's.
fn nodes_of(view: &VoxelView<'_>, cols: &Columns, k: usize, new: &[(usize, Lineage)]) -> (Vec<u16>, Vec<u16>) {
    let c = view.config;
    let v = c.voxel_m;
    let ch = &cols.chunks[k];
    let n = ch.len() as usize;
    let (mut node, mut wide) = (vec![0u16; n], vec![0u16; n]);
    for local in 0..ch.len() {
        let f = ch.site(local);
        let (x, cx, cz) = (i64::from(f.x), (f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
        let mut water: Option<f64> = None;
        for &(slot, l) in new {
            if !(cz + 1e-9 >= l.r0 && cz <= f64::from(c.depth) * v - l.r0 + 1e-9) {
                continue;
            }
            // `standable_faces`' water test; a depth is never past an infinite wade.
            if l.wade < f64::INFINITY && *water.get_or_insert_with(|| view.water_depth_m(x, f.y, f.z)) > l.wade {
                continue;
            }
            if !has_headroom(view, x, f.y, f.z, l.room) {
                continue;
            }
            if !crate::body::pose_clear(view, cx, cz, f.y, l.r, l.room, l.step) {
                continue;
            }
            node[local as usize] |= 1 << slot;
            if l.r_line.is_none_or(|rl| crate::body::pose_clear(view, cx, cz, f.y, rl, l.room, l.step)) {
                wide[local as usize] |= 1 << slot;
            }
        }
    }
    (node, wide)
}

/// Chunk `k`'s edges for the lineages `new`, owned by its faces, in key order: each node's
/// step candidates in its `+x` and `+z` neighbour columns within the lineage's mutual step
/// (the disc clear at the midpoint on both layers; a tight edge kept only where the motor
/// walks it both ways), and a climber's walls (`wall_ascent`), as `RouteGraph::raw` tests
/// them.
fn edges_of(view: &VoxelView<'_>, cols: &Columns, ann: &[ChunkAnn], k: usize, new: &[(usize, Lineage)]) -> (Vec<Edge>, Vec<Edge>) {
    let c = view.config;
    let v = c.voxel_m;
    let ch = &cols.chunks[k];
    let a = &ann[k];
    let new_bits: u16 = new.iter().fold(0, |m, &(s, _)| m | 1 << s);
    let by_slot = |s: usize| new.iter().find(|&&(t, _)| t == s).map(|&(_, l)| l).expect("a new slot");
    let (mut steps, mut climbs) = (Vec::new(), Vec::new());
    let mut cands: Vec<(u32, u32, u16, u16)> = Vec::new();
    for p in 0..ch.len() {
        let pn = a.node[p as usize] & new_bits;
        if pn == 0 {
            continue;
        }
        let f = ch.site(p);
        let pw = a.wide[p as usize];
        for (dir, &(dx, dz)) in STEP_DIRS.iter().enumerate() {
            let nz = i64::from(f.z) + dz;
            if nz >= i64::from(c.depth) {
                continue;
            }
            let nx = (i64::from(f.x) + dx).rem_euclid(i64::from(c.width)) as u32;
            let (fk, fc) = cols.locate(nx, nz as u32);
            let fch = &cols.chunks[fk];
            let fa = &ann[fk];
            let (mx, mz) = ((f64::from(f.x) + 0.5 + dx as f64 / 2.0) * v, (f64::from(f.z) + 0.5 + dz as f64 / 2.0) * v);
            let a_pt = ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
            let b_pt = (a_pt.0 + dx as f64 * v, a_pt.1 + dz as f64 * v);
            // The disc (and line disc) at the midpoint on the owner's layer, per slot.
            let mut at_p: [Option<bool>; MAX_LINEAGES] = [None; MAX_LINEAGES];
            let mut line_at_p: [Option<bool>; MAX_LINEAGES] = [None; MAX_LINEAGES];
            for q in fch.column(fc) {
                let ny = fch.ys[q as usize];
                let qn = fa.node[q as usize] & pn;
                if qn == 0 {
                    continue;
                }
                let (mut mask, mut line) = (0u16, 0u16);
                let mut bits = qn;
                while bits != 0 {
                    let s = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let l = by_slot(s);
                    if !(f.y.saturating_sub(l.climb)..=f.y + l.climb).contains(&ny) {
                        continue;
                    }
                    let clear = |y: u32| crate::body::pose_clear(view, mx, mz, y, l.r, l.room, l.step);
                    if !(*at_p[s].get_or_insert_with(|| clear(f.y)) && clear(ny)) {
                        continue;
                    }
                    let bit = 1u16 << s;
                    match l.r_line {
                        Some(rl) => {
                            let clear_line = |y: u32| crate::body::pose_clear(view, mx, mz, y, rl, l.room, l.step);
                            if pw & bit != 0
                                && fa.wide[q as usize] & bit != 0
                                && *line_at_p[s].get_or_insert_with(|| clear_line(f.y))
                                && clear_line(ny)
                            {
                                mask |= bit;
                                line |= bit;
                            } else {
                                let walks = |from: (f64, f64), to: (f64, f64), y0: u32, y1: u32| {
                                    crate::body::motor_walk(view, from, to, y0, l.r, l.wade, l.room, l.step) == Some(y1)
                                };
                                if walks(a_pt, b_pt, f.y, ny) && walks(b_pt, a_pt, ny, f.y) {
                                    mask |= bit;
                                }
                            }
                        }
                        None => {
                            mask |= bit;
                            line |= bit;
                        }
                    }
                }
                if mask != 0 {
                    steps.push(Edge { owner: p, far_chunk: fk as u32, far: q, dir: dir as u8, mask, line });
                }
            }
        }
        let walls = pn & new.iter().filter(|(_, l)| l.walls).fold(0, |m, &(s, _)| m | 1 << s);
        if walls == 0 {
            continue;
        }
        for (dir, &d) in WALL_DIRS.iter().enumerate() {
            cands.clear();
            let mut bits = walls;
            while bits != 0 {
                let s = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let l = by_slot(s);
                let crate::Face::Climb(top) = crate::wall_ascent(view, i64::from(f.x), f.y, f.z, d, l.room, l.step.up) else {
                    continue;
                };
                let tz = i64::from(f.z) + d.1;
                if tz < 0 || tz >= i64::from(c.depth) {
                    continue;
                }
                let tx = (i64::from(f.x) + d.0).rem_euclid(i64::from(c.width)) as u32;
                let Some(g) = cols.get(Site { x: tx, y: top, z: tz as u32 }) else {
                    continue;
                };
                let fk = cols.base.partition_point(|&b| b <= g) - 1;
                let q = g - cols.base[fk];
                let bit = 1u16 << s;
                if ann[fk].node[q as usize] & bit == 0 {
                    continue;
                }
                let lb = if l.r_line.is_none() || (pw & bit != 0 && ann[fk].wide[q as usize] & bit != 0) { bit } else { 0 };
                match cands.iter_mut().find(|e| (e.0, e.1) == (fk as u32, q)) {
                    Some(e) => {
                        e.2 |= bit;
                        e.3 |= lb;
                    }
                    None => cands.push((fk as u32, q, bit, lb)),
                }
            }
            cands.sort_unstable_by_key(|e| e.1);
            climbs.extend(cands.iter().map(|&(fk, q, mask, line)| Edge { owner: p, far_chunk: fk, far: q, dir: dir as u8, mask, line }));
        }
    }
    (steps, climbs)
}

/// Two edge lists sorted by key, one list: an edge in both carries both's bits.
fn merge(old: Vec<Edge>, new: Vec<Edge>) -> Vec<Edge> {
    if old.is_empty() {
        return new;
    }
    let mut out = Vec::with_capacity(old.len() + new.len());
    let (mut a, mut b) = (old.into_iter().peekable(), new.into_iter().peekable());
    loop {
        match (a.peek(), b.peek()) {
            (Some(x), Some(y)) => match x.key().cmp(&y.key()) {
                std::cmp::Ordering::Less => out.push(a.next().expect("peeked")),
                std::cmp::Ordering::Greater => out.push(b.next().expect("peeked")),
                std::cmp::Ordering::Equal => {
                    let (mut x, y) = (a.next().expect("peeked"), b.next().expect("peeked"));
                    debug_assert_eq!(x.far_chunk, y.far_chunk, "one far column per owner and direction");
                    x.mask |= y.mask;
                    x.line |= y.line;
                    out.push(x);
                }
            },
            (Some(_), None) => out.push(a.next().expect("peeked")),
            (None, Some(_)) => out.push(b.next().expect("peeked")),
            (None, None) => break,
        }
    }
    out
}

/// Each owner's first edge in `edges` (sorted by owner), for `n` faces.
fn offsets(edges: &[Edge], n: usize) -> Vec<u32> {
    debug_assert!(edges.windows(2).all(|p| p[0].key() < p[1].key()), "edges sorted by key");
    let mut off = vec![0u32; n + 1];
    for e in edges {
        off[e.owner as usize + 1] += 1;
    }
    for i in 0..n {
        off[i + 1] += off[i];
    }
    off
}

#[cfg(test)]
#[path = "path_s2_tests.rs"]
mod path_s2_tests;
