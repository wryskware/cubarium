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

/// PATH-EXPORT: the rows of a chunk one patch job retests (a work split, not a knob).
const BAND_ROWS: u32 = 4;

/// The most lineages one L0 annotates (one bit each).
pub(crate) const MAX_LINEAGES: usize = 16;

/// **The column table**: every face of one face set, by chunk and column. Shared (behind an
/// `Arc`) by every graph read off one L0 and the graphs derived from them.
#[derive(Clone, Debug)]
pub(crate) struct Columns {
    width: u32,
    depth: u32,
    /// WRAP-FAUNA: whether `z` wraps (a torus): the chunks of the first and last rows are
    /// then neighbours across the seam, as the first and last columns' are across x.
    wrap_z: bool,
    /// Chunks across the ring.
    nx: u32,
    /// Chunk `cz · nx + cx`; each behind an `Arc`, so a patched table (PATH-S3) shares the
    /// chunks it did not rebuild with the table before.
    chunks: Vec<Arc<ChunkCols>>,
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
    /// Chunk `(cx, cz)`'s columns of a `width × depth` terrain, each column's faces
    /// `ys(x, z)` (ascending layers).
    fn build(width: u32, depth: u32, cx: u32, cz: u32, ys: &mut impl FnMut(u32, u32) -> Vec<u32>) -> ChunkCols {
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
        ch
    }

    /// The local index of the face on layer `y` of local column `c`, if it is one.
    fn find(&self, c: u32, y: u32) -> Option<u32> {
        let r = self.column(c);
        let ys = &self.ys[r.start as usize..r.end as usize];
        ys.binary_search(&y).ok().map(|at| r.start + at as u32)
    }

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
    fn build(wrap: cubarium_voxel::Wrap, mut ys: impl FnMut(u32, u32) -> Vec<u32>) -> Columns {
        let (width, depth) = (wrap.width, wrap.depth);
        let (nx, nz) = (width.div_ceil(CHUNK), depth.div_ceil(CHUNK));
        assert!(CHUNK * CHUNK <= u32::from(u16::MAX), "a chunk's columns fit a u16");
        let mut chunks = Vec::with_capacity((nx * nz) as usize);
        for cz in 0..nz {
            for cx in 0..nx {
                chunks.push(Arc::new(ChunkCols::build(width, depth, cx, cz, &mut ys)));
            }
        }
        let mut cols = Columns { width, depth, wrap_z: wrap.wrap_z, nx, chunks, base: Vec::new() };
        cols.rebase();
        cols
    }

    /// Each chunk's first flat id again, after a chunk's faces changed (PATH-S3).
    fn rebase(&mut self) {
        self.base.clear();
        self.base.push(0u32);
        for ch in &self.chunks {
            let last = *self.base.last().expect("one entry");
            self.base.push(last + ch.len());
        }
    }

    /// The number of chunks.
    pub(crate) fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Every support face of `view`'s terrain, as any lineage reads it: DOOR-ROUTE, the
    /// faces a door-passing lineage stands on too ([`faces_in_column`]).
    pub(crate) fn of_terrain(view: &VoxelView<'_>) -> Columns {
        let open = view.may_hold_doors().then(|| view.doors_open());
        let wrap = view.config.wrap();
        let (width, depth) = (wrap.width, wrap.depth);
        let (nx, nz) = (width.div_ceil(CHUNK), depth.div_ceil(CHUNK));
        assert!(CHUNK * CHUNK <= u32::from(u16::MAX), "a chunk's columns fit a u16");
        let n = (nx * nz) as usize;
        let threads = cubarium_voxel::default_threads();
        let chunks = {
            let open = open.as_ref();
            let jobs: Vec<crate::par::Job<'_, Arc<ChunkCols>>> = (0..n)
                .map(|k| -> crate::par::Job<'_, Arc<ChunkCols>> {
                    let (cx, cz) = (k as u32 % nx, k as u32 / nx);
                    Box::new(move || {
                        Arc::new(ChunkCols::build(width, depth, cx, cz, &mut |x, z| {
                            faces_in_column(view, open, x, z)
                        }))
                    })
                })
                .collect();
            crate::par::run(threads, jobs)
        };
        let mut cols = Columns { width, depth, wrap_z: wrap.wrap_z, nx, chunks, base: Vec::new() };
        cols.rebase();
        cols
    }

    /// The table of `faces` (any order, no repeats) on a ring `width` round and `depth` deep
    /// ([`Columns::of_sites_on`] on a ring).
    pub(crate) fn of_sites(width: u32, depth: u32, faces: &[Site]) -> Columns {
        Columns::of_sites_on(cubarium_voxel::Wrap::ring(width, depth), faces)
    }

    /// WRAP-FAUNA: the table of `faces` (any order, no repeats) on the columns `wrap`.
    pub(crate) fn of_sites_on(wrap: cubarium_voxel::Wrap, faces: &[Site]) -> Columns {
        let mut by: Vec<(u32, u32, u32)> = faces.iter().map(|f| (f.z, f.x, f.y)).collect();
        by.sort_unstable();
        Columns::build(wrap, |x, z| {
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
        Some(self.base[k] + self.chunks[k].find(c, site.y)?)
    }

    /// PATH-S4: the flat ids of column `(x, z)`'s faces, ascending in layer (none off the
    /// terrain).
    pub(crate) fn column_ids(&self, x: u32, z: u32) -> std::ops::Range<u32> {
        if x >= self.width || z >= self.depth {
            return 0..0;
        }
        let (k, c) = self.locate(x, z);
        let r = self.chunks[k].column(c);
        self.base[k] + r.start..self.base[k] + r.end
    }

    /// Bytes held (the readout's memory figure).
    pub(crate) fn bytes(&self) -> usize {
        self.chunks.iter().map(|c| c.col.capacity() * 4 + c.ys.capacity() * 4 + c.colof.capacity() * 2).sum::<usize>()
            + self.base.capacity() * 4
    }

    /// The ring's width and the map's depth, in columns.
    pub(crate) fn dims(&self) -> (u32, u32) {
        (self.width, self.depth)
    }

    /// WRAP-FAUNA: the table's columns as a [`cubarium_voxel::Wrap`].
    pub(crate) fn wrap(&self) -> cubarium_voxel::Wrap {
        cubarium_voxel::Wrap { width: self.width, depth: self.depth, wrap_z: self.wrap_z }
    }

    /// PATH-EXPORT: chunk `k`'s first flat id, each local column's first face (`col`, one
    /// more entry) and its faces' layers (`ys`).
    pub(crate) fn chunk_faces(&self, k: usize) -> (u32, &[u32], &[u32]) {
        let ch = &self.chunks[k];
        (self.base[k], &ch.col, &ch.ys)
    }

    /// Whether chunk `k` is the same chunk (one `Arc`) in `self` and `other`.
    pub(crate) fn same_chunk(&self, other: &Columns, k: usize) -> bool {
        Arc::ptr_eq(&self.chunks[k], &other.chunks[k])
    }

    /// The column `(x, z)` of chunk `k`'s local column `c`.
    pub(crate) fn column_at(&self, k: usize, c: u32) -> (u32, u32) {
        let ch = &self.chunks[k];
        (ch.x0 + c % ch.w, ch.z0 + c / ch.w)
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
    /// DOOR-ROUTE: whether it passes doors (the colonist lineage alone,
    /// [`crate::Founder::passes_doors`]): its nodes and edges are tested on the door-open
    /// view ([`cubarium_voxel::VoxelView::doors_open`]), every other lineage's on the world as it is.
    doors: bool,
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
            doors: false,
        }
    }

    /// DOOR-ROUTE: this lineage, passing doors or not (the route rule's `passes_doors`).
    pub(crate) fn passing_doors(mut self, passes: bool) -> Lineage {
        self.doors = passes;
        self
    }

    /// Whether its graph keeps line edges apart from its edges.
    pub(crate) fn has_lines(&self) -> bool {
        self.r_line.is_some()
    }

    /// **PATH-S3: how far a cell this lineage's tests read can lie**, in columns (Chebyshev,
    /// the ring wrapped) from the test's owner: the face of a node test, the owning end of an
    /// edge (`+x`/`+z` neighbour, a climb's foot). `ceil(r / v) + 1` for the wider of its
    /// discs:
    ///
    /// - a disc centred on a column's centre overlaps columns within `ceil(r / v)` of it
    ///   ([`crate::body::pose_clear`]'s box: the ground under the disc, then the solid over
    ///   it);
    /// - one centred anywhere between the owner's centre and its neighbour's (the edge's
    ///   midpoint, the motor's sub-steps over a tight edge, `motor_walk`) overlaps columns
    ///   within `ceil(r / v) + 1` of the owner;
    /// - the support and headroom tests read the face's own column, a wall (`wall_ascent`)
    ///   the foot's and its neighbour's.
    ///
    /// So a cell flipped further than this from a test's owner leaves its verdict as it was
    /// (plan §3.2, here measured from the owner, so it is the dirty box's radius itself).
    pub(crate) fn reach(&self, voxel_m: f64) -> u32 {
        let rr = self.r_line.map_or(self.r, |rl| rl.max(self.r));
        (rr / voxel_m).ceil().max(0.0) as u32 + 1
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

    /// The lineages annotated, by slot.
    pub(crate) fn lineages(&self) -> &[Lineage] {
        &self.lineages
    }

    /// The number of chunks.
    pub(crate) fn chunk_count(&self) -> usize {
        self.cols.chunk_count()
    }

    /// **PATH-S3: the chunks the flipped `cells` dirty** (plan §3.2), in chunk order, or `None`
    /// past `limit` of them: every chunk with a column within `R` (wrapped in x, and in z on a
    /// torus) of a flipped cell's column, `R` the largest [`Lineage::reach`] annotated.
    ///
    /// Why rebuilding those chunks whole is exact: a chunk's annotation is its faces' node
    /// bits and the edges they own, and each of those tests reads only columns within `R` of
    /// its owner, so a chunk with no column within `R` of a flip reads no flipped cell. Only
    /// the support faces of a flipped cell's own column change, so its faces stay as they
    /// were too, and so does the far face of every edge it owns (one column away, never a
    /// flipped column), which [`SharedL0::rebuild_chunks`] only renumbers.
    pub(crate) fn dirty_chunks(&self, config: &cubarium_voxel::Config, cells: impl Iterator<Item = usize>, limit: usize) -> Option<Vec<usize>> {
        let cols = &*self.cols;
        assert_eq!((config.width, config.depth), (cols.width, cols.depth), "the L0's terrain");
        let r = self.lineages.iter().map(|l| l.reach(self.voxel_m)).max().unwrap_or(1);
        let wrap = cols.wrap();
        let mut dirty = vec![false; cols.chunks.len()];
        let mut count = 0usize;
        let (mut cxs, mut czs): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
        // The chunks a span of columns (or rows) meets, each once: a span crossing a seam
        // is two runs.
        let chunks_of = |span: cubarium_voxel::Span, out: &mut Vec<u32>| {
            out.clear();
            for run in span.runs() {
                if run.is_empty() {
                    continue;
                }
                for k in run.start / CHUNK..=(run.end - 1) / CHUNK {
                    if !out.contains(&k) {
                        out.push(k);
                    }
                }
            }
        };
        for cell in cells {
            let (x, _, z) = config.coords(cell);
            chunks_of(wrap.x_span(x as u32, r), &mut cxs);
            chunks_of(wrap.z_span(z, r), &mut czs);
            for &cz in &czs {
                for &cx in &cxs {
                    let k = (cz * cols.nx + cx) as usize;
                    if !dirty[k] {
                        dirty[k] = true;
                        count += 1;
                        if count > limit {
                            return None;
                        }
                    }
                }
            }
        }
        Some((0..dirty.len()).filter(|&k| dirty[k]).collect())
    }

    /// **PATH-EXPORT: per column, the lineages whose tests there can read a flipped cell**: a
    /// `width × depth` map (`z · width + x`) of slot bits, lineage `s`'s bit on every column
    /// within its [`Lineage::reach`] (wrapped in x) of a flipped cell's column. Every node
    /// test and every edge test of a lineage owned outside its columns reads no flipped cell
    /// ([`SharedL0::dirty_chunks`]'s argument, column by column and lineage by lineage).
    pub(crate) fn near_columns(&self, config: &cubarium_voxel::Config, cells: &[usize]) -> Vec<u16> {
        let mut near = vec![0u16; (config.width * config.depth) as usize];
        let mut by_reach: Vec<(u32, u16)> = Vec::new();
        for (s, l) in self.lineages.iter().enumerate() {
            let r = l.reach(self.voxel_m);
            match by_reach.iter_mut().find(|e| e.0 == r) {
                Some(e) => e.1 |= 1 << s,
                None => by_reach.push((r, 1 << s)),
            }
        }
        for (r, bits) in by_reach {
            for (m, on) in near.iter_mut().zip(near_map(config, cells, r)) {
                if on {
                    *m |= bits;
                }
            }
        }
        near
    }

    /// **PATH-S3: rebuild chunks `dirty`** (sorted, as [`SharedL0::dirty_chunks`] gives them)
    /// from `view`'s terrain, for every lineage annotated: their columns, then their node
    /// bits, then the edges their faces own, as [`SharedL0::new`] and
    /// [`SharedL0::annotate`] build them. An edge a chunk outside `dirty` owns into one of
    /// them keeps its bits and has its far end renumbered by site. Then the key order is
    /// merged again. Returns the slots whose graph changed: a node, a line bit, or an edge
    /// (with its line bit) added or lost, compared by site.
    ///
    /// `dirty` must cover every chunk the flips since this L0's terrain dirty
    /// ([`SharedL0::dirty_chunks`]), or the L0 no longer equals a fresh build.
    ///
    /// PATH-EXPORT: with `near` ([`SharedL0::near_columns`] of those flips), only the faces of
    /// the columns it marks are tested afresh in each rebuilt chunk and the rest copied, so a
    /// dig retests its own neighbourhood, not its chunks whole; `None` retests them whole.
    pub(crate) fn rebuild_chunks(&mut self, view: &VoxelView<'_>, dirty: &[usize], near: Option<&[u16]>, threads: usize) -> u16 {
        let c = view.config;
        assert_eq!(c.voxel_m.to_bits(), self.voxel_m.to_bits(), "the L0's terrain");
        debug_assert!(dirty.windows(2).all(|p| p[0] < p[1]), "dirty chunks sorted");
        if dirty.is_empty() {
            return 0;
        }
        let nk = self.cols.chunks.len();
        let mut is_dirty = vec![false; nk];
        for &k in dirty {
            is_dirty[k] = true;
        }
        let old_cols = self.cols.clone();
        // Columns: a new table sharing the clean chunks with the old one.
        {
            let cols = Arc::make_mut(&mut self.cols);
            let (w, d, nx) = (cols.width, cols.depth, cols.nx);
            let open = view.may_hold_doors().then(|| view.doors_open());
            for &k in dirty {
                let (cx, cz) = (k as u32 % nx, k as u32 / nx);
                cols.chunks[k] = Arc::new(ChunkCols::build(w, d, cx, cz, &mut |x, z| faces_in_column(view, open.as_ref(), x, z)));
            }
            cols.rebase();
        }
        let all: Vec<(usize, Lineage)> = self.lineages.iter().copied().enumerate().collect();
        // Nodes (each chunk's own faces), then edges (which read the neighbours' nodes).
        // PATH-EXPORT: with `near`, each chunk in bands of rows, so a dig's few chunks spread
        // over the pool; every band's results come back in order.
        let bands: Vec<(usize, std::ops::Range<u32>)> = dirty
            .iter()
            .flat_map(|&k| {
                let ch = &self.cols.chunks[k];
                let rows = (ch.col.len() as u32 - 1) / ch.w;
                let per = if near.is_some() { BAND_ROWS } else { rows.max(1) };
                (0..rows.div_ceil(per)).map(move |b| (k, b * per * ch.w..((b + 1) * per).min(rows) * ch.w))
            })
            .collect();
        let parts = {
            let (cols, old_cols, ann, all) = (&*self.cols, &*old_cols, &self.ann, &all);
            let jobs: Vec<crate::par::Job<'_, (Vec<u16>, Vec<u16>)>> = bands
                .iter()
                .map(|(k, cr)| -> crate::par::Job<'_, (Vec<u16>, Vec<u16>)> {
                    let (k, cr) = (*k, cr.clone());
                    Box::new(move || match near {
                        Some(near) => nodes_near(view, cols, k, all, near, (&old_cols.chunks[k], &ann[k]), cr),
                        None => nodes_of(view, cols, k, all),
                    })
                })
                .collect();
            let mut by_chunk: Vec<(Vec<u16>, Vec<u16>)> = Vec::with_capacity(dirty.len());
            let mut last = usize::MAX;
            for ((k, _), (node, wide)) in bands.iter().zip(crate::par::run(threads, jobs)) {
                if *k != last {
                    by_chunk.push((node, wide));
                    last = *k;
                } else {
                    let e = by_chunk.last_mut().expect("a chunk");
                    e.0.extend(node);
                    e.1.extend(wide);
                }
            }
            by_chunk
        };
        let mut old_ann = Vec::with_capacity(dirty.len());
        for (&k, (node, wide)) in dirty.iter().zip(parts) {
            let n = node.len();
            let fresh = ChunkAnn { node, wide, step_off: vec![0; n + 1], climb_off: vec![0; n + 1], ..ChunkAnn::default() };
            old_ann.push(std::mem::replace(&mut self.ann[k], fresh));
        }
        let parts = {
            let (cols, old_cols, ann, all, old_ann, is_dirty) = (&*self.cols, &*old_cols, &self.ann, &all, &old_ann, &is_dirty);
            let index_of = |k: usize| dirty.binary_search(&k).expect("a dirty chunk");
            let jobs: Vec<crate::par::Job<'_, (Vec<Edge>, Vec<Edge>)>> = bands
                .iter()
                .map(|(k, cr)| -> crate::par::Job<'_, (Vec<Edge>, Vec<Edge>)> {
                    let (k, cr, i) = (*k, cr.clone(), index_of(*k));
                    Box::new(move || match near {
                        Some(near) => edges_near(view, cols, ann, k, all, near, &old_ann[i], old_cols, is_dirty, cr),
                        None => edges_of(view, cols, ann, k, all),
                    })
                })
                .collect();
            let mut by_chunk: Vec<(Vec<Edge>, Vec<Edge>)> = Vec::with_capacity(dirty.len());
            let mut last = usize::MAX;
            for ((k, _), (steps, climbs)) in bands.iter().zip(crate::par::run(threads, jobs)) {
                if *k != last {
                    by_chunk.push((steps, climbs));
                    last = *k;
                } else {
                    let e = by_chunk.last_mut().expect("a chunk");
                    e.0.extend(steps);
                    e.1.extend(climbs);
                }
            }
            by_chunk
        };
        for (&k, (steps, climbs)) in dirty.iter().zip(parts) {
            let a = &mut self.ann[k];
            let n = a.node.len();
            a.step_off = offsets(&steps, n);
            a.steps = steps;
            a.climb_off = offsets(&climbs, n);
            a.climbs = climbs;
        }
        // Clean chunks' edges into a rebuilt chunk: the same far face, renumbered. Within one
        // owner and direction the far faces share a column, so renumbering keeps their order.
        let cols = &*self.cols;
        let renumber = |e: &mut Edge| {
            let fk = e.far_chunk as usize;
            if is_dirty[fk] {
                let old = &old_cols.chunks[fk];
                let c = u32::from(old.colof[e.far as usize]);
                e.far = cols.chunks[fk].find(c, old.ys[e.far as usize]).expect("a clean edge's far face is a face still");
            }
        };
        for k in 0..nk {
            if is_dirty[k] || !self.neighbours(k).iter().any(|&j| is_dirty[j]) {
                continue;
            }
            let a = &mut self.ann[k];
            a.steps.iter_mut().for_each(renumber);
            a.climbs.iter_mut().for_each(renumber);
        }
        // Which slots changed, by site (with `near`, only its columns can have).
        let mut changed = 0u16;
        for (i, &k) in dirty.iter().enumerate() {
            for slot in 0..self.lineages.len() {
                let bit = 1u16 << slot;
                if changed & bit == 0 && slot_view(&old_cols, &old_ann[i], k, bit, near) != slot_view(&self.cols, &self.ann[k], k, bit, near) {
                    changed |= bit;
                }
            }
        }
        // The key order: the clean chunks' faces as they were, the rebuilt chunks' merged in.
        let mut fresh: Vec<(u64, u32, u32)> = Vec::new();
        for &k in dirty {
            let ch = &self.cols.chunks[k];
            fresh.extend((0..ch.len()).map(|l| (crate::encounter::site_key(ch.site(l)), k as u32, l)));
        }
        fresh.sort_unstable();
        let old_order = std::mem::take(&mut self.order);
        let mut order = Vec::with_capacity(old_order.len() + fresh.len());
        let mut fresh = fresh.into_iter().peekable();
        for (k, l) in old_order.into_iter().filter(|&(k, _)| !is_dirty[k as usize]) {
            let key = crate::encounter::site_key(self.cols.chunks[k as usize].site(l));
            while let Some(&(_, fc, fl)) = fresh.peek().filter(|f| f.0 < key) {
                order.push((fc, fl));
                fresh.next();
            }
            order.push((k, l));
        }
        order.extend(fresh.map(|(_, k, l)| (k, l)));
        self.order = order;
        debug_assert_eq!(self.order.len(), self.cols.len(), "every face once in the key order");
        changed
    }

    /// Chunk `k`'s four neighbours (x wrapped over the seam; z too on a torus, where the
    /// first and last rows of chunks meet; none past a ring's depth edges).
    fn neighbours(&self, k: usize) -> Vec<usize> {
        let cols = &*self.cols;
        let (nx, nz) = (cols.nx as usize, cols.depth.div_ceil(CHUNK) as usize);
        let (cx, cz) = (k % nx, k / nx);
        let chunks = cubarium_voxel::Wrap { width: nx as u32, depth: nz as u32, wrap_z: cols.wrap_z };
        let mut out = vec![cz * nx + (cx + 1) % nx, cz * nx + (cx + nx - 1) % nx];
        for dz in [1, -1] {
            if let Some(nz) = chunks.z(cz as i64 + dz) {
                out.push(nz as usize * nx + cx);
            }
        }
        out
    }

    fn flat(&self, k: u32, local: u32) -> u32 {
        self.cols.base[k as usize] + local
    }

    /// The column table.
    pub(crate) fn columns(&self) -> &Arc<Columns> {
        &self.cols
    }

    /// Into `out`, column `(x, z)`'s faces that are nodes of lineage `slot`, ascending.
    pub(crate) fn column_nodes(&self, x: u32, z: u32, slot: usize, out: &mut Vec<Site>) {
        let cols = &*self.cols;
        if x >= cols.width || z >= cols.depth {
            return;
        }
        let (k, c) = cols.locate(x, z);
        let ch = &cols.chunks[k];
        for l in ch.column(c) {
            if self.ann[k].node[l as usize] & 1 << slot != 0 {
                out.push(Site { x, y: ch.ys[l as usize], z });
            }
        }
    }

    /// **PATH-EXPORT: face `f`'s row in lineage `slot`'s graph, as faces** (its lines' row
    /// with `line`), in the order [`SharedL0::export`] pushes it: every edge it has, step
    /// edges then climbs, each band by [`row_key`] ([`crate::encounter::row_entry_key`] on a
    /// ring). Into `out` as (the far face, whether a climb). `f` must be a node of the
    /// lineage and the ring at least 3 columns wide (its `+x` and `-x` neighbours apart), as
    /// a torus is deep ([`cubarium_voxel::TORUS_MIN_DEPTH`]).
    pub(crate) fn row_of(&self, f: Site, slot: usize, line: bool, out: &mut Vec<(Site, bool)>) {
        out.clear();
        let bit = 1u16 << slot;
        let cols = &*self.cols;
        let wrap = cols.wrap();
        let pick = |e: &Edge| if line { e.line & bit != 0 } else { e.mask & bit != 0 };
        let Some(g) = cols.get(f) else { return };
        let (k, c) = cols.locate(f.x, f.z);
        let l = g - cols.base[k];
        let site = |fk: u32, far: u32| cols.chunks[fk as usize].site(far);
        let a = &self.ann[k];
        // Owned step edges, then step edges owned by the -x and -z neighbours' faces.
        let mut steps: Vec<(Site, bool)> = Vec::new();
        for e in &a.steps[a.step_off[l as usize] as usize..a.step_off[l as usize + 1] as usize] {
            if pick(e) {
                steps.push((site(e.far_chunk, e.far), false));
            }
        }
        let _ = c;
        let into = |ox: u32, oz: u32, dirs: &[u8], climb: bool, out: &mut Vec<(Site, bool)>| {
            let (ok, oc) = cols.locate(ox, oz);
            let oa = &self.ann[ok];
            for p in cols.chunks[ok].column(oc) {
                let es = if climb {
                    &oa.climbs[oa.climb_off[p as usize] as usize..oa.climb_off[p as usize + 1] as usize]
                } else {
                    &oa.steps[oa.step_off[p as usize] as usize..oa.step_off[p as usize + 1] as usize]
                };
                for e in es {
                    if dirs.contains(&e.dir) && e.far_chunk as usize == k && e.far == l && pick(e) {
                        out.push((cols.chunks[ok].site(p), climb));
                    }
                }
            }
        };
        for (dx, dz, dir) in [(-1, 0, 0u8), (0, -1, 1)] {
            if let Some((ox, oz)) = wrap.step(f.x, f.z, dx, dz) {
                into(ox, oz, &[dir], false, &mut steps);
            }
        }
        let key = |climb: bool| move |e: &(Site, bool)| row_key(f, e.0, wrap, climb);
        steps.sort_unstable_by_key(key(false));
        // Climbs from it as the foot, then onto it as the top from each neighbour's feet.
        let mut climbs: Vec<(Site, bool)> = Vec::new();
        for e in &a.climbs[a.climb_off[l as usize] as usize..a.climb_off[l as usize + 1] as usize] {
            if pick(e) {
                climbs.push((site(e.far_chunk, e.far), true));
            }
        }
        for (dir, &(dx, dz)) in WALL_DIRS.iter().enumerate() {
            let Some((ox, oz)) = wrap.step(f.x, f.z, -dx, -dz) else {
                continue;
            };
            into(ox, oz, &[dir as u8], true, &mut climbs);
        }
        climbs.sort_unstable_by_key(key(true));
        out.extend(steps);
        out.extend(climbs);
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

/// **PATH-S3: the share of the chunks past which an edit batch is rebuilt whole** (plan
/// §3.5): more than a quarter of them dirty, and a whole build (on the pool) costs about as
/// much as the patch.
pub const GLOBAL_FRACTION_DENOM: usize = 4;

/// **PATH-S3: a shared L0 kept current across terrain edits** (plan §3): built whole once,
/// then patched chunk by chunk from the world's edit log ([`VoxelView::solid_changes_since`]),
/// rebuilt whole when the log has lost changes, the world is another one, or a batch dirties
/// more than a quarter of the chunks. After every update each lineage's graph read off it
/// ([`RouteL0::terrain`]) equals a fresh build's.
#[derive(Clone, Debug)]
pub struct RouteL0 {
    l0: SharedL0,
    /// The world and solid version it reflects ([`VoxelView::solid_cache_key`]); `None` when
    /// built off a view with no key (terrain alone), which is never patched.
    key: Option<(u64, u64)>,
    /// The key of its last whole build.
    built: Option<(u64, u64)>,
    /// Per slot, the solid version its graph last changed at (its whole build, its late
    /// annotation, or a patch that changed it).
    changed_at: Vec<u64>,
}

/// What [`RouteL0::update`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteUpdate {
    /// The terrain is still the one it reflects.
    Unchanged,
    /// Patched: `chunks` of the L0's rebuilt; the slots (bit per slot) whose graph changed.
    Local { chunks: usize, changed: u16 },
    /// Rebuilt whole, and why.
    Global(Rebuild),
}

/// Why an update rebuilt the L0 whole (plan §3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rebuild {
    /// The view has no key, or the L0 was built off one without (terrain alone).
    NoKey,
    /// Another world (a load, a swap, a clone).
    World,
    /// The edit log has dropped flips since the L0's version.
    Overflow,
    /// The flips dirty more than the limit of chunks.
    Spread,
}

impl RouteL0 {
    /// The L0 of `view`'s terrain annotated for `lineages`, on the pool when `threads > 1`.
    pub(crate) fn build(view: &VoxelView<'_>, lineages: &[Lineage], threads: usize) -> RouteL0 {
        let mut l0 = SharedL0::new(view);
        l0.annotate(view, lineages, threads);
        let key = view.solid_cache_key();
        RouteL0 { l0, key, built: key, changed_at: vec![key.map_or(0, |k| k.1); lineages.len()] }
    }

    /// **The walking terrain L0 of every lineage in `phys`** (the clearances of
    /// [`crate::RouteTerrain::for_walking`]), slot `k` lineage `phys[k]`.
    pub fn for_walking(view: &VoxelView<'_>, phys: &[&crate::FounderPhysiology], clearance_m: f64, line_clearance_m: f64, threads: usize) -> RouteL0 {
        let v = view.config.voxel_m;
        let lins: Vec<Lineage> = phys.iter().map(|p| Lineage::of(p, v, clearance_m, line_clearance_m, f64::INFINITY)).collect();
        Self::build(view, &lins, threads)
    }

    /// Annotate one more lineage on the pool when `threads > 1`; its slot.
    pub(crate) fn annotate_one(&mut self, view: &VoxelView<'_>, lineage: Lineage, threads: usize) -> usize {
        debug_assert_eq!(view.solid_cache_key(), self.key, "the L0's terrain");
        let s = self.l0.annotate(view, &[lineage], threads)[0];
        self.changed_at.push(self.key.map_or(0, |k| k.1));
        s
    }

    /// The key of the terrain it reflects.
    pub fn key(&self) -> Option<(u64, u64)> {
        self.key
    }

    /// The number of chunks.
    pub fn chunk_count(&self) -> usize {
        self.l0.chunk_count()
    }

    /// Bytes held (the readout's memory figure).
    pub fn bytes(&self) -> usize {
        self.l0.bytes()
    }

    /// **Bring it to `view`'s terrain by patching** (module docs, [`RouteL0`]): `Ok` when it
    /// was current or the patch did it (at most `limit` chunks), `Err` why it must be
    /// rebuilt whole (and it is left as it was).
    /// PATH-EXPORT: with `near`, only the flips' neighbourhood is retested in the chunks they
    /// dirty ([`SharedL0::rebuild_chunks`]); without, the chunks whole (the path before).
    pub(crate) fn patch(&mut self, view: &VoxelView<'_>, threads: usize, limit: usize, near: bool) -> Result<RouteUpdate, Rebuild> {
        let now = view.solid_cache_key().ok_or(Rebuild::NoKey)?;
        let was = self.key.ok_or(Rebuild::NoKey)?;
        if was == now {
            return Ok(RouteUpdate::Unchanged);
        }
        if was.0 != now.0 {
            return Err(Rebuild::World);
        }
        let cells: Vec<usize> = view.solid_changes_since(was.1).ok_or(Rebuild::Overflow)?.collect();
        let dirty = self.l0.dirty_chunks(view.config, cells.iter().copied(), limit).ok_or(Rebuild::Spread)?;
        // PATH-EXPORT: only the flips' neighbourhood retested in the chunks they dirty.
        let near = near.then(|| self.l0.near_columns(view.config, &cells));
        let changed = self.l0.rebuild_chunks(view, &dirty, near.as_deref(), threads);
        for (slot, at) in self.changed_at.iter_mut().enumerate() {
            if changed & 1 << slot != 0 {
                *at = now.1;
            }
        }
        self.key = Some(now);
        Ok(RouteUpdate::Local { chunks: dirty.len(), changed })
    }

    /// **Bring it to `view`'s terrain**: patched when it can be with at most `limit` chunks
    /// dirty, rebuilt whole (same lineages, on the pool when `threads > 1`) otherwise.
    pub fn update_with_limit(&mut self, view: &VoxelView<'_>, threads: usize, limit: usize) -> RouteUpdate {
        match self.patch(view, threads, limit, true) {
            Ok(u) => u,
            Err(why) => {
                let lineages = self.l0.lineages().to_vec();
                *self = Self::build(view, &lineages, threads);
                RouteUpdate::Global(why)
            }
        }
    }

    /// [`RouteL0::update_with_limit`] with the plan's limit: a quarter of the chunks.
    pub fn update(&mut self, view: &VoxelView<'_>, threads: usize) -> RouteUpdate {
        let limit = self.chunk_count() / GLOBAL_FRACTION_DENOM;
        self.update_with_limit(view, threads, limit)
    }

    pub(crate) fn slot_revision(&self, slot: usize) -> u64 {
        self.changed_at[slot].max(self.built.map_or(0, |k| k.1))
    }

    pub(crate) fn restore_slot_revision(&mut self, slot: usize, revision: u64) {
        self.changed_at[slot] = revision;
        if let Some(built) = &mut self.built { built.1 = built.1.min(revision); }
    }

    /// Whether slot `slot`'s graph is the one it was on the terrain keyed `key`: the same
    /// world, no whole build since, and no patch since that changed it.
    pub(crate) fn unchanged_since(&self, slot: usize, key: (u64, u64)) -> bool {
        self.key.is_some_and(|now| now.0 == key.0 && key.1 <= now.1)
            && self.built.is_some_and(|b| b.0 == key.0 && b.1 <= key.1)
            && self.changed_at.get(slot).is_some_and(|&at| at <= key.1)
    }

    /// **PATH-EXPORT: slot `slot`'s terrain graph carried from `old`** (its graph on an
    /// earlier terrain of this world, before the flips `cells`), or `None`
    /// ([`crate::RouteTerrain::spliced`]).
    pub(crate) fn spliced(&self, view: &VoxelView<'_>, slot: usize, old: &crate::RouteTerrain, cells: &[usize]) -> Option<(crate::RouteTerrain, crate::encounter::route_splice::Splice)> {
        debug_assert_eq!(view.solid_cache_key(), self.key, "the L0's terrain");
        old.spliced(view, &self.l0, slot, cells)
    }

    /// **Slot `slot`'s terrain graph** ([`crate::RouteTerrain::for_walking`]'s, node for node),
    /// for `phys`' adult's wade depth. `view` must be the terrain it reflects.
    pub fn terrain(&self, view: &VoxelView<'_>, slot: usize, phys: &crate::FounderPhysiology) -> crate::RouteTerrain {
        debug_assert_eq!(view.solid_cache_key(), self.key, "the L0's terrain");
        crate::RouteTerrain::from_l0(view, &self.l0, slot, phys.wade_depth_m(&phys.adult_body()))
    }
}

/// **DOOR-ROUTE: the two readings of one terrain** the lineages' tests take: the world as
/// it is, and (when a lineage among those tested passes doors) the door-open view, a door
/// void ([`cubarium_voxel::Material::blocks`]). Each lineage's every node and edge test
/// reads [`Views::of`] its lineage, so the colonist's bits differ from the others' exactly
/// where a door is.
#[derive(Clone, Copy)]
struct Views<'v, 'a> {
    base: &'v VoxelView<'a>,
    open: Option<VoxelView<'a>>,
}

impl<'v, 'a> Views<'v, 'a> {
    fn new(view: &'v VoxelView<'a>, lineages: &[(usize, Lineage)]) -> Views<'v, 'a> {
        Views { base: view, open: lineages.iter().any(|(_, l)| l.doors).then(|| view.doors_open()) }
    }

    /// The view lineage `l`'s tests read.
    #[inline]
    fn of(&self, l: &Lineage) -> &VoxelView<'a> {
        match (&self.open, l.doors) {
            (Some(open), true) => open,
            _ => self.base,
        }
    }
}

/// **DOOR-ROUTE: column `(x, z)`'s faces in the L0's face set**: its support faces as the
/// world is, and with `open` (the door-open view, when the world may hold a door) the ones a
/// door-passing lineage stands on as well — the floor under a doorway, which a door roofs for
/// everyone else — ascending. A face one reading lacks is a node of no lineage reading it so:
/// a door-passing lineage's node test asks its own support, and for any other the door over a
/// face only the open reading has is solid in its headroom.
fn faces_in_column(view: &VoxelView<'_>, open: Option<&VoxelView<'_>>, x: u32, z: u32) -> Vec<u32> {
    let mut ys = view.supports_in_column(i64::from(x), z);
    if let Some(open) = open {
        let more = open.supports_in_column(i64::from(x), z);
        if more != ys {
            ys.extend(more);
            ys.sort_unstable();
            ys.dedup();
        }
    }
    ys
}

/// Chunk `k`'s node and line bits for the lineages `new` (slot, lineage): each face's
/// `RouteGraph::raw` node tests (standable: support, the water, headroom; inside a ring's
/// depth edges, which a torus has not; the disc clear at its centre) and, on a node, the line
/// disc's.
fn nodes_of(view: &VoxelView<'_>, cols: &Columns, k: usize, new: &[(usize, Lineage)]) -> (Vec<u16>, Vec<u16>) {
    let ch = &cols.chunks[k];
    let n = ch.len() as usize;
    let (mut node, mut wide) = (vec![0u16; n], vec![0u16; n]);
    let views = Views::new(view, new);
    for local in 0..ch.len() {
        (node[local as usize], wide[local as usize]) = node_bits(&views, ch.site(local), new);
    }
    (node, wide)
}

/// Face `f`'s node and line bits for the lineages `new` ([`nodes_of`]).
fn node_bits(views: &Views<'_, '_>, f: Site, new: &[(usize, Lineage)]) -> (u16, u16) {
    let c = views.base.config;
    let v = c.voxel_m;
    let (mut node, mut wide) = (0u16, 0u16);
    let (x, cx, cz) = (i64::from(f.x), (f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
    let mut water: Option<f64> = None;
    let edges = !c.topology.wraps_z();
    for &(slot, l) in new {
        let view = views.of(&l);
        if edges && !(cz + 1e-9 >= l.r0 && cz <= f64::from(c.depth) * v - l.r0 + 1e-9) {
            continue;
        }
        // DOOR-ROUTE: the face set holds the faces of both readings; a door-passing
        // lineage stands only on its own (any other's headroom test refuses the rest: the
        // door over the face is solid to it).
        if l.doors && !view.is_support(x, f.y, f.z) {
            continue;
        }
        // `standable_faces`' water test; a depth is never past an infinite wade. A door
        // holds no free water, so the depth over a face is the same in either reading.
        if l.wade < f64::INFINITY && *water.get_or_insert_with(|| view.water_depth_m(x, f.y, f.z)) > l.wade {
            continue;
        }
        if !has_headroom(view, x, f.y, f.z, l.room) {
            continue;
        }
        if !crate::body::pose_clear(view, cx, cz, f.y, l.r, l.room, l.step) {
            continue;
        }
        node |= 1 << slot;
        if l.r_line.is_none_or(|rl| crate::body::pose_clear(view, cx, cz, f.y, rl, l.room, l.step)) {
            wide |= 1 << slot;
        }
    }
    (node, wide)
}

/// **PATH-EXPORT: chunk `k`'s node and line bits rebuilt only near the flips**: the faces of
/// the columns `near` marks (`z · width + x`) tested afresh, every other face's bits copied
/// from `old` (the chunk before; those columns' faces are its faces, unflipped). Exact for
/// the reason [`SharedL0::dirty_chunks`] is: a face's node tests read only columns within
/// its lineage's reach of it.
fn nodes_near(view: &VoxelView<'_>, cols: &Columns, k: usize, new: &[(usize, Lineage)], near: &[u16], old: (&ChunkCols, &ChunkAnn), cr: std::ops::Range<u32>) -> (Vec<u16>, Vec<u16>) {
    let ch = &cols.chunks[k];
    let width = cols.width;
    // This band's faces, from its first column's first.
    let f0 = ch.col[cr.start as usize];
    let n = (ch.col[cr.end as usize] - f0) as usize;
    let (mut node, mut wide) = (vec![0u16; n], vec![0u16; n]);
    let mut sub: Vec<(usize, Lineage)> = Vec::new();
    let views = Views::new(view, new);
    for c in cr {
        let (x, z) = (ch.x0 + c % ch.w, ch.z0 + c / ch.w);
        let r = ch.column(c);
        let m = near[(z * width + x) as usize];
        let (b0, b1) = ((r.start - f0) as usize, (r.end - f0) as usize);
        if m == 0 {
            let o = old.0.column(c);
            debug_assert_eq!(o.len(), r.len(), "an unflipped column keeps its faces");
            node[b0..b1].copy_from_slice(&old.1.node[o.start as usize..o.end as usize]);
            wide[b0..b1].copy_from_slice(&old.1.wide[o.start as usize..o.end as usize]);
            continue;
        }
        sub.clear();
        sub.extend(new.iter().filter(|(s, _)| m & 1 << s != 0));
        // A flipped column's faces are new; any other's are the old column's, whose bits the
        // lineages not retested here keep.
        let o = old.0.column(c);
        let same = o.len() == r.len() && o.clone().zip(r.clone()).all(|(a, b)| old.0.ys[a as usize] == ch.ys[b as usize]);
        for local in r.clone() {
            let (fresh, fresh_wide) = node_bits(&views, ch.site(local), &sub);
            let (keep, keep_wide) = if same {
                let a = (o.start + (local - r.start)) as usize;
                (old.1.node[a] & !m, old.1.wide[a] & !m)
            } else {
                debug_assert!(new.iter().all(|(s, _)| m & 1 << s != 0), "a flipped column is retested for every lineage");
                (0, 0)
            };
            node[(local - f0) as usize] = fresh | keep;
            wide[(local - f0) as usize] = fresh_wide | keep_wide;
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
    let ch = &cols.chunks[k];
    let (mut steps, mut climbs) = (Vec::new(), Vec::new());
    let mut cands: Vec<(u32, u32, u16, u16)> = Vec::new();
    let views = Views::new(view, new);
    for p in 0..ch.len() {
        edges_owned(&views, cols, ann, k, p, new, &mut steps, &mut climbs, &mut cands);
    }
    (steps, climbs)
}

/// **PATH-EXPORT: chunk `k`'s edges rebuilt only near the flips**: the edges owned by faces of
/// the columns `near` marks tested afresh ([`edges_owned`]), every other face's copied from
/// `old` (the chunk before, its columns' faces renumbered to this chunk's local indices, a
/// far end in a rebuilt chunk `is_dirty` renumbered by site in `old_cols`). Exact as
/// [`SharedL0::dirty_chunks`] is: an edge's tests read only columns within its lineage's
/// reach of its owner.
#[allow(clippy::too_many_arguments)]
fn edges_near(
    view: &VoxelView<'_>,
    cols: &Columns,
    ann: &[ChunkAnn],
    k: usize,
    new: &[(usize, Lineage)],
    near: &[u16],
    old: &ChunkAnn,
    old_cols: &Columns,
    is_dirty: &[bool],
    cr: std::ops::Range<u32>,
) -> (Vec<Edge>, Vec<Edge>) {
    let ch = &cols.chunks[k];
    let och = &old_cols.chunks[k];
    let width = cols.width;
    let (mut steps, mut climbs) = (Vec::new(), Vec::new());
    let mut cands: Vec<(u32, u32, u16, u16)> = Vec::new();
    let far_of = |e: &Edge| -> u32 {
        let fk = e.far_chunk as usize;
        if is_dirty[fk] {
            let o = &old_cols.chunks[fk];
            let c = u32::from(o.colof[e.far as usize]);
            cols.chunks[fk].find(c, o.ys[e.far as usize]).expect("a kept edge's far face is a face still")
        } else {
            e.far
        }
    };
    let mut sub: Vec<(usize, Lineage)> = Vec::new();
    let (mut fresh_steps, mut fresh_climbs) = (Vec::new(), Vec::new());
    let views = Views::new(view, new);
    for c in cr {
        let (x, z) = (ch.x0 + c % ch.w, ch.z0 + c / ch.w);
        let r = ch.column(c);
        let m = near[(z * width + x) as usize];
        let o = och.column(c);
        // The old column's edges, owner renumbered, for the lineages not retested here (a
        // flipped column is retested for every lineage, so its old faces never carry over).
        let kept = |op: u32, p: u32, steps: &mut Vec<Edge>, climbs: &mut Vec<Edge>| {
            let os = &old.steps[old.step_off[op as usize] as usize..old.step_off[op as usize + 1] as usize];
            let oc = &old.climbs[old.climb_off[op as usize] as usize..old.climb_off[op as usize + 1] as usize];
            let keep = |e: &Edge| (e.mask & !m != 0).then(|| Edge { owner: p, far: far_of(e), mask: e.mask & !m, line: e.line & !m, ..*e });
            steps.extend(os.iter().filter_map(keep));
            climbs.extend(oc.iter().filter_map(keep));
        };
        if m == 0 {
            for (op, p) in o.zip(r) {
                kept(op, p, &mut steps, &mut climbs);
            }
            continue;
        }
        sub.clear();
        sub.extend(new.iter().filter(|(s, _)| m & 1 << s != 0));
        let all = sub.len() == new.len();
        for (i, p) in r.enumerate() {
            if all {
                edges_owned(&views, cols, ann, k, p, &sub, &mut steps, &mut climbs, &mut cands);
                continue;
            }
            fresh_steps.clear();
            fresh_climbs.clear();
            edges_owned(&views, cols, ann, k, p, &sub, &mut fresh_steps, &mut fresh_climbs, &mut cands);
            let (mut old_steps, mut old_climbs) = (Vec::new(), Vec::new());
            kept(o.start + i as u32, p, &mut old_steps, &mut old_climbs);
            steps.extend(merge(old_steps, std::mem::take(&mut fresh_steps)));
            climbs.extend(merge(old_climbs, std::mem::take(&mut fresh_climbs)));
        }
    }
    (steps, climbs)
}

/// The edges face `p` of chunk `k` owns for the lineages `new` ([`edges_of`]), pushed onto
/// `steps` and `climbs` in key order.
#[allow(clippy::too_many_arguments)]
fn edges_owned(
    views: &Views<'_, '_>,
    cols: &Columns,
    ann: &[ChunkAnn],
    k: usize,
    p: u32,
    new: &[(usize, Lineage)],
    steps: &mut Vec<Edge>,
    climbs: &mut Vec<Edge>,
    cands: &mut Vec<(u32, u32, u16, u16)>,
) {
    let c = views.base.config;
    let v = c.voxel_m;
    let ch = &cols.chunks[k];
    let a = &ann[k];
    let new_bits: u16 = new.iter().fold(0, |m, &(s, _)| m | 1 << s);
    let by_slot = |s: usize| new.iter().find(|&&(t, _)| t == s).map(|&(_, l)| l).expect("a new slot");
    {
        let pn = a.node[p as usize] & new_bits;
        if pn == 0 {
            return;
        }
        let f = ch.site(p);
        let pw = a.wide[p as usize];
        let wrap = cols.wrap();
        for (dir, &(dx, dz)) in STEP_DIRS.iter().enumerate() {
            // The owner's `+x` (round the ring) or `+z` neighbour (across a torus's seam;
            // none past a ring's back). The midpoint and the far centre below stay unwrapped,
            // as across the x seam: the disc tests wrap what they read.
            let Some((nx, nz)) = wrap.step(f.x, f.z, dx, dz) else {
                continue;
            };
            let (fk, fc) = cols.locate(nx, nz);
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
                    let view = views.of(&l);
                    let clear = |y: u32| crate::body::pose_clear(view, mx, mz, y, l.r, l.room, l.step);
                    if !(*at_p[s].get_or_insert_with(|| clear(f.y)) && clear(ny)) {
                        continue;
                    }
                    let bit = 1u16 << s;
                    let wide = l.r_line.is_none_or(|rl| {
                        let clear_line = |y: u32| crate::body::pose_clear(view, mx, mz, y, rl, l.room, l.step);
                        pw & bit != 0 && fa.wide[q as usize] & bit != 0
                            && *line_at_p[s].get_or_insert_with(|| clear_line(f.y)) && clear_line(ny)
                    });
                    // Clearance alone cannot select the landing face. Each stored
                    // edge also serves the reverse goal field.
                    if !wide || (ny != f.y && l.step.up != l.step.down) {
                        let walks = |from, to, y0, y1| {
                            crate::body::motor_walk(view, from, to, y0, l.r, l.wade, l.room, l.step) == Some(y1)
                        };
                        if !(walks(a_pt, b_pt, f.y, ny) && walks(b_pt, a_pt, ny, f.y)) {
                            continue;
                        }
                    }
                    mask |= bit;
                    if wide {
                        line |= bit;
                    }
                }
                if mask != 0 {
                    steps.push(Edge { owner: p, far_chunk: fk as u32, far: q, dir: dir as u8, mask, line });
                }
            }
        }
        let walls = pn & new.iter().filter(|(_, l)| l.walls).fold(0, |m, &(s, _)| m | 1 << s);
        if walls == 0 {
            return;
        }
        for (dir, &d) in WALL_DIRS.iter().enumerate() {
            cands.clear();
            let mut bits = walls;
            while bits != 0 {
                let s = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let l = by_slot(s);
                let crate::Face::Climb(top) = crate::wall_ascent(views.of(&l), i64::from(f.x), f.y, f.z, d, l.room, l.step.up) else {
                    continue;
                };
                let Some((tx, tz)) = wrap.step(f.x, f.z, d.0, d.1) else {
                    continue;
                };
                let Some(g) = cols.get(Site { x: tx, y: top, z: tz }) else {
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
}

/// What chunk `k`'s annotation (`a`, its faces in `cols`) gives lineage `bit`, by site: its
/// nodes with their line bit, and the edges they own, (owner, direction, far face, line
/// bit), step edges then climbs, in key order. Two annotations of one chunk that give a
/// lineage equal views give it the same graph there (PATH-S3's change test).
#[allow(clippy::type_complexity)]
fn slot_view(cols: &Columns, a: &ChunkAnn, k: usize, bit: u16, near: Option<&[u16]>) -> (Vec<(Site, bool)>, Vec<(Site, u8, Site, bool)>) {
    let ch = &cols.chunks[k];
    let w = cols.width;
    let at = |l: u32| near.is_none_or(|m| {
        let c = u32::from(ch.colof[l as usize]);
        m[((ch.z0 + c / ch.w) * w + ch.x0 + c % ch.w) as usize] & bit != 0
    });
    let nodes = (0..ch.len()).filter(|&l| a.node[l as usize] & bit != 0 && at(l)).map(|l| (ch.site(l), a.wide[l as usize] & bit != 0)).collect();
    let edges = a
        .steps
        .iter()
        .map(|e| (e, false))
        .chain(a.climbs.iter().map(|e| (e, true)))
        .filter(|(e, _)| e.mask & bit != 0 && at(e.owner))
        .map(|(e, climb)| (ch.site(e.owner), e.dir + if climb { 2 } else { 0 }, cols.chunks[e.far_chunk as usize].site(e.far), e.line & bit != 0))
        .collect();
    (nodes, edges)
}

/// The columns within `r` (Chebyshev, wrapped in x, and in z on a torus) of a column of
/// `cells`: a `width × depth` map (`z · width + x`).
pub(crate) fn near_map(config: &cubarium_voxel::Config, cells: &[usize], r: u32) -> Vec<bool> {
    let (w, d) = (config.width, config.depth);
    let wrap = config.wrap();
    let mut near = vec![false; (w * d) as usize];
    let mut columns: Vec<(u32, u32)> = cells.iter().map(|&cell| {
        let (x, _, z) = config.coords(cell);
        (z, x as u32)
    }).collect();
    columns.sort_unstable();
    columns.dedup();
    for (z, x) in columns {
        let xs = wrap.x_span(x as u32, r);
        for zz in wrap.z_span(z, r).iter() {
            let row = zz as usize * w as usize;
            for run in xs.runs() {
                near[row + run.start as usize..row + run.end as usize].fill(true);
            }
        }
    }
    near
}

/// [`near_map`], and its columns as a list `(x, z)`, by row then column.
pub(crate) fn near_list(config: &cubarium_voxel::Config, cells: &[usize], r: u32) -> (Vec<bool>, Vec<(u32, u32)>) {
    let near = near_map(config, cells, r);
    let (w, d) = (config.width as usize, config.depth as usize);
    let wrap = config.wrap();
    // The rows within `r` of a flipped cell's (across a torus's seam too), each once.
    let mut rows = vec![false; d];
    for &cell in cells {
        let (_, _, z) = config.coords(cell);
        for run in wrap.z_span(z, r).runs() {
            rows[run.start as usize..run.end as usize].fill(true);
        }
    }
    let mut list = Vec::new();
    for z in (0..d).filter(|&z| rows[z]) {
        for x in 0..w {
            if near[z * w + x] {
                list.push((x as u32, z as u32));
            }
        }
    }
    (near, list)
}

/// **WRAP-FAUNA: [`crate::encounter::row_entry_key`] on the columns `wrap`**: the key an entry
/// `n` of row `i` was pushed under, where the `+z` neighbour of the last row is the first on a
/// torus (the seam's step edges are owned by the last row's faces, its climbs keyed `+z`
/// from a foot there). The same key as `row_entry_key` on a ring.
pub(crate) fn row_key(i: Site, n: Site, wrap: cubarium_voxel::Wrap, climb: bool) -> (u64, u8, u32) {
    let next_x = |a: u32| (a + 1) % wrap.width.max(1);
    let next_z = |a: u32| if wrap.wrap_z { (a + 1) % wrap.depth.max(1) } else { a + 1 };
    let key = crate::encounter::site_key;
    if climb {
        let (p, q) = if i.y < n.y { (i, n) } else { (n, i) };
        let dir = if q.z == p.z {
            if q.x == next_x(p.x) { 0 } else { 1 }
        } else if q.z == next_z(p.z) {
            2
        } else {
            3
        };
        return (key(p), dir, 0);
    }
    if n.z == i.z && n.x == next_x(i.x) {
        (key(i), 0, n.y)
    } else if n.x == i.x && n.z == next_z(i.z) {
        (key(i), 1, n.y)
    } else if i.z == n.z && i.x == next_x(n.x) {
        (key(n), 0, i.y)
    } else {
        (key(n), 1, i.y)
    }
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

#[cfg(test)]
#[path = "path_s3_tests.rs"]
mod path_s3_tests;

crate::memory::owner!(Columns { vectors [base] maps [] fields [chunks] });
crate::memory::owner!(ChunkCols { vectors [col, ys, colof] maps [] fields [] });
crate::memory::owner!(ChunkAnn { vectors [node, wide, steps, step_off, climbs, climb_off] maps [] fields [] });
crate::memory::owner!(SharedL0 { vectors [order, lineages] maps [] fields [cols, ann] });
crate::memory::owner!(RouteL0 { vectors [changed_at] maps [] fields [l0] });

#[cfg(test)]
#[path = "wrap_route_tests.rs"]
mod wrap_route_tests;

#[cfg(test)]
#[path = "wrap_fauna_tests.rs"]
mod wrap_fauna_tests;
