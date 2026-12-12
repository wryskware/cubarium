//! **RB-UNTANGLE: the pack prepares, the presenter adopts** (render rebuild step 1; Astra's
//! design part 3, `design/7_Research/astra-render-rethink-2026-10-31.md`).
//!
//! The live world's pack thread owns its CPU preparation outright: the [`Packer`] (its master
//! texels, stands, animals, palette, light planes), the snapshot [`Mirror`], the weather's
//! column tops and a copy of the cells' mesh classes ([`MeshPrep`]). It never touches the
//! renderer. Each snapshot it prepares becomes an immutable [`Prepared`] packet: the 8³
//! bricks whose texels changed (their bytes, or the whole volume), the slow planes whose keys
//! moved, the style table, poses and plant list, the meshes of the chunks a class change
//! reaches, the renderer calls the pack used to make itself, and what the presenter reads of
//! the packer between packs ([`Feed`]).
//!
//! The presenter alone owns the renderer, the render core and the frames. At a frame boundary
//! it takes the newest ready packet ([`Handover::take`]) and adopts it
//! ([`VoxelGpuSink::adopt`]): the bricks are copied into its own copy of the texels (`front`,
//! the twin packer's master); a whole volume swaps in, with a second copy prepared by the
//! pack thread swapped into the staging store. Whole volumes larger than 32 MiB upload in
//! slices of up to 32 MiB into a back texture, then flip on the last slice's frame. The pack's
//! work is never under the presenter's lock, and the presenter never waits for a pack.
//!
//! **No update is lost and none goes onto the wrong base.** A packet carries everything that
//! changed since the packet before it was published (its `base`). If the presenter has not
//! taken a packet by the time the next is published, the newer absorbs it
//! ([`Prepared::absorb`]): the older's bricks the newer lacks are still current (every brick
//! changed since is in the newer), its planes and meshes the newer lacks likewise, so the
//! merged packet carries everything since the older's base. The presenter adopts a packet only
//! onto the base it names ([`Handover::take`] refuses any other), and a packet it cannot stage
//! yet goes back to the slot, where the next publication absorbs it.
//!
//! **RB-UNTANGLE-2: the shared slot is a pointer swap.** The slot's lock covers moving boxes
//! in and out, nothing else: a publication takes the waiting packets out, absorbs them on the
//! pack thread with the lock free, and puts the merged one back ([`Handover::publish`]); the
//! presenter's take, give-back and recycling only move boxes; adopted packets go back to the
//! pack thread to be freed or reused ([`Handover::recycle`]). The presenter's per-frame mesh
//! work is bounded ([`PendingMeshes::batch`]: at most [`INSTALL_QUADS`] of chunk meshes a
//! frame, the old meshes drawing meanwhile); the pack thread makes every update mesh, whole
//! recovery meshes included ([`WholeMeshes`]). The core's first mesh build is local; later
//! updates come from the pack thread. The presenter's own state (its pending
//! meshes, the notes a packet carries) is capped, so nothing grows while the free camera is
//! not drawing.
//!
//! **RB-UNTANGLE-4: one version at a time, shown whole** (Astra's third review). The free
//! camera's core has a front state (the GPU volume, the mesh classes, the slice caps, the
//! installed meshes: what frames draw) and a pending state (the next version: the adopted
//! packet's pack waiting in the renderer, held, and its meshes and classes staged in the core,
//! [`MeshCore`](cubarium_gpu::wgpu_backend::mesh_core::MeshCore)'s pending, written over as
//! many frames as the budget needs and never drawn). The frame whose upload carries the
//! pending texels (a brick pack, or a whole volume's last slice and its flip) also flips the
//! staged meshes and classes and drops the caps: one frame makes all of it visible. While a
//! version is pending, newer packets wait in the slot, absorbed there by the pack thread
//! ([`VoxelGpuSink::may_adopt`]). Meshes owed whole hold nothing (the pack's whole meshes may
//! ride the next packet); texels that go up meanwhile, or through the fixed view, leave the
//! core behind them ([`Split::texels_ahead`]) and the free camera draws no frame until a flip
//! brings it level. A fresh renderer draws no frame until its volume is complete
//! ([`VoxelRenderer::front_complete`]).

use super::*;
use cubarium_gpu::voxel::{BRICK, BrickOwed, Carried, PoseTable, SLOW_PLANES, VoxelStyle, PLANE_CANOPY, PLANE_GLOW, PLANE_GLYPHS, PLANE_ROOF, PLANE_SKY, PLANE_STYLES};
use cubarium_gpu::wgpu_backend::mesh_core::mesher::ChunkMesh;
use cubarium_gpu::wgpu_backend::mesh_core::{INSTALL_QUADS, MeshPrep, WholeMeshes};
use std::sync::Mutex;

/// Prepared chunk-mesh quads the presenter keeps waiting (the free camera not drawing, or
/// slower than the pack) before it drops them and asks the pack for whole meshes instead:
/// 2^20 quads are 64 MiB of vertices.
const PENDING_QUADS: u64 = 1 << 20;
/// Plane-change notes ([`VoxelRenderer::note_plane_change`]) one packet carries, and their
/// boxes, before they are dropped: the renderer then copies those planes whole (the packet
/// carries them whole anyway), never wrong.
const MAX_NOTES: usize = 64;
const MAX_NOTE_BOXES: usize = 4096;
/// Adopted packets waiting for the pack thread to free them; past this (the pack thread not
/// running, a paused world) the presenter frees the oldest itself.
const MAX_SPENT: usize = 4;

/// A cell box `(origin, extent)`, as [`cubarium_gpu::wgpu_backend::mesh_core::mesher::Solid::reload`] takes it.
pub(super) type CellBox3 = ([u32; 3], [u32; 3]);

/// What changed in a cell's mesh class (terrain, or a stamped plant or animal part) since the
/// packet before: nothing, these 8³ bricks, or anywhere (no previous classes to compare).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum CoreShape {
    #[default]
    Nothing,
    Whole,
    Bricks(Vec<u32>),
}

impl CoreShape {
    /// `self` then `later`.
    pub(super) fn merge(&mut self, later: CoreShape) {
        *self = match (std::mem::take(self), later) {
            (CoreShape::Whole, _) | (_, CoreShape::Whole) => CoreShape::Whole,
            (CoreShape::Nothing, b) | (b, CoreShape::Nothing) => b,
            (CoreShape::Bricks(mut a), CoreShape::Bricks(b)) => {
                a.extend(b);
                a.sort_unstable();
                a.dedup();
                CoreShape::Bricks(a)
            }
        };
    }
}

impl CoreTerrain {
    /// `self` then `later` (a list nobody takes stops growing: whole).
    pub(super) fn merge(&mut self, later: CoreTerrain) {
        *self = match (std::mem::take(self), later) {
            (CoreTerrain::Whole, _) | (_, CoreTerrain::Whole) => CoreTerrain::Whole,
            (CoreTerrain::Nothing, b) | (b, CoreTerrain::Nothing) => b,
            (CoreTerrain::Boxes(mut a), CoreTerrain::Boxes(b)) => {
                a.extend(b);
                if a.len() > 4096 { CoreTerrain::Whole } else { CoreTerrain::Boxes(a) }
            }
        };
    }
}

/// The cell boxes of 8³ bricks `bricks` of a `w × h × d` world (texture brick numbering).
pub(super) fn brick_boxes(bricks: &[u32], w: u32, h: u32, d: u32) -> Vec<CellBox3> {
    let (bw, bh) = (w.div_ceil(BRICK), h.div_ceil(BRICK));
    bricks
        .iter()
        .map(|&b| {
            let (x, y, z) = ((b % bw) * BRICK, ((b / bw) % bh) * BRICK, (b / (bw * bh)) * BRICK);
            ([x, y, z], [BRICK.min(w - x), BRICK.min(h - y), BRICK.min(d - z)])
        })
        .collect()
}

/// What the presenter reads of the packer between packs: the twin packer's fields, as of the
/// packet ([`Packer::take_feed`]).
pub(super) struct Feed {
    candle: Option<Candle>,
    ease: Option<GlowEase>,
    vine_fades: VineFades,
    plants: Option<plants::PlantTracker>,
    effects: crate::voxel::effects::Effects,
    // Only the CPU-packed fallback transports its animal state here.
    packed_animals: Option<(FigureModels, Vec<super::FineAnimal>)>,
    vine_source: Option<Arc<crate::voxel::vine_fine::live::Source>>,
    fine_bloomcrowns: Vec<u64>,
    /// RF-SWITCH 4b: a fed pack's fine bloomcrowns as instances ([`Packer::fed_plants`]).
    fed_plants: Option<Arc<Vec<plants::PlantSlot>>>,
    /// COVER-WIRE: the cover looks' faces ([`super::Packer`]'s).
    cover_faces: Option<Arc<crate::voxel::cover_feed::CoverFaces>>,
    style_overflow: u64,
    wet: bool,
    /// The lit tier's sky plane for the terrain packed is still being baked.
    pub(super) light_pending: bool,
}

/// **Meshes made off the presenter, waiting for the free camera's core** (RB-UNTANGLE-2):
/// a whole world's classes and meshes to take first, the bricks whose classes moved since,
/// and chunk meshes, newest per chunk, in arrival order. Bounded: past [`PENDING_QUADS`] the
/// chunk meshes are dropped and whole meshes are owed (`owed`: the core draws its old meshes
/// until they come; while owed, newer chunk meshes are dropped too, the whole supersedes
/// them). Kept only while the core has meshes: its first build classes the texels itself.
///
/// RB-UNTANGLE-4: every batch now goes into the core's pending state and nothing of it shows
/// before the version flips, so a group's seam can never crack; the groups remain the units a
/// frame hands the core, grouped in linear time (each chunk's neighbours looked up).
///
/// RB-UNTANGLE-3 (seams): the chunk meshes wait in **groups**, each shown whole in one frame.
/// A packet's meshes split into groups of chunks that touch (faces, edges or corners; x
/// round the ring, z too on a torus): a seam's two sides always land together. A group that
/// shares or touches a chunk of a group already waiting joins it (the newer mesh per chunk),
/// so coalescing never splits a seam either. A frame takes whole groups within its budget; a
/// group over the budget alone is staged (written over frames, shown at once).
#[derive(Default)]
pub(super) struct PendingMeshes {
    whole: Option<Box<WholeMeshes>>,
    bricks: Vec<u32>,
    /// RB-UNTANGLE-4 (Astra P1.3): the chunk meshes waiting, newest per chunk, each with its
    /// group; the groups by id, and their ids in arrival order. Joining looks up a chunk's 27
    /// neighbours here, never every waiting chunk: linear in the chunks merged.
    chunks: rustc_hash::FxHashMap<[u32; 3], (u64, ChunkMesh)>,
    groups: rustc_hash::FxHashMap<u64, Group>,
    order: std::collections::BTreeMap<u64, u64>,
    next: u64,
    quads: u64,
    /// The world's chunks along each axis and whether z wraps (`None`: neither axis wraps,
    /// for checks): what "touching" means.
    grid: Option<([u32; 3], bool)>,
    /// Meshes were dropped (or a full pack came with none): whole meshes are owed.
    pub(super) owed: bool,
    /// The pack was asked for them ([`Split::whole_asked`]).
    pub(super) asked: bool,
}

/// One group of touching chunks waiting ([`PendingMeshes`]): its place in arrival order, its
/// chunks in the order they joined, their quads.
#[derive(Default)]
struct Group {
    order: u64,
    chunks: Vec<[u32; 3]>,
    quads: u64,
}

/// One frame's mesh work for the core: a whole world to stage (alone in its frame), the
/// class boxes to bring up, the groups to show now within the budget, one group to stage.
#[derive(Default)]
pub(super) struct MeshBatch {
    pub(super) whole: Option<Box<WholeMeshes>>,
    pub(super) boxes: Vec<CellBox3>,
    /// The groups shown this frame, flattened (checks), and as groups ([`Self::groups`]).
    pub(super) meshes: Vec<([u32; 3], ChunkMesh)>,
    sizes: Vec<usize>,
    /// A group over the budget: staged, shown whole once written.
    pub(super) staged: Option<Vec<([u32; 3], ChunkMesh)>>,
}

impl MeshBatch {
    pub(super) fn is_empty(&self) -> bool {
        self.whole.is_none() && self.boxes.is_empty() && self.meshes.is_empty() && self.staged.is_none()
    }

    /// The groups shown this frame, by their chunks (checks).
    #[cfg(test)]
    pub(super) fn group_chunks(&self) -> Vec<Vec<[u32; 3]>> {
        let mut at = 0;
        self.sizes
            .iter()
            .map(|n| {
                at += n;
                self.meshes[at - n..at].iter().map(|(c, _)| *c).collect()
            })
            .collect()
    }

    /// The core's work for this frame ([`RenderCore::install_meshes`]), `budget` quads.
    pub(super) fn into_work(self, budget: u64) -> cubarium_gpu::wgpu_backend::render_core::MeshWork {
        let MeshBatch { whole, boxes, mut meshes, sizes, staged } = self;
        let mut now = Vec::with_capacity(sizes.len());
        for n in sizes.iter().rev() {
            now.push(meshes.split_off(meshes.len() - n));
        }
        now.reverse();
        cubarium_gpu::wgpu_backend::render_core::MeshWork { whole: whole.map(|w| *w), staged, boxes, now, budget }
    }
}

/// Class bricks a frame brings up ([`PendingMeshes::batch`]): 2^21 cells scanned.
const CLASS_BRICKS: usize = 4096;

impl PendingMeshes {
    /// The world the chunks are of (what touching means, round the ring and a torus).
    pub(super) fn set_grid(&mut self, dims: (u32, u32, u32), wrap_z: bool) {
        let c = cubarium_gpu::wgpu_backend::mesh_core::mesher::CHUNK;
        self.grid = Some(([dims.0.div_ceil(c), dims.1.div_ceil(c), dims.2.div_ceil(c)], wrap_z));
    }

    /// Nothing waits (the grid kept), `owed` as given.
    fn cleared(&self, owed: bool) -> PendingMeshes {
        PendingMeshes { grid: self.grid, owed, ..PendingMeshes::default() }
    }

    /// An adopted packet's meshes on top of these: `shape` where classes moved, `whole` a
    /// whole world's (which replaces everything waiting), `meshes` chunk meshes (newest per
    /// chunk wins). `core_meshes`: the core has meshes to bring up (otherwise nothing waits).
    pub(super) fn merge(&mut self, shape: &CoreShape, whole: Option<Box<WholeMeshes>>, meshes: Vec<([u32; 3], ChunkMesh)>, core_meshes: bool) {
        if !core_meshes {
            *self = self.cleared(false);
            return;
        }
        if let Some(w) = whole {
            *self = PendingMeshes { whole: Some(w), ..self.cleared(false) };
        } else if *shape == CoreShape::Whole {
            // A full pack with no meshes (made while the pack had no classes yet): every class
            // may have moved, so whole meshes are owed (asked again).
            *self = self.cleared(true);
            return;
        }
        if self.owed {
            return;
        }
        if let CoreShape::Bricks(b) = shape {
            self.add_bricks(b);
        }
        for (c, m) in meshes {
            self.join(c, m);
        }
        if self.quads > PENDING_QUADS {
            *self = self.cleared(true);
        }
    }

    /// RB-UNTANGLE-3 (Astra P2.4): bricks whose classes moved after the whole world a packet
    /// carries ([`Prepared::after_whole`]): brought up once the whole is in.
    pub(super) fn add_bricks(&mut self, b: &[u32]) {
        if self.owed || b.is_empty() {
            return;
        }
        self.bricks.extend_from_slice(b);
        self.bricks.sort_unstable();
        self.bricks.dedup();
    }

    /// The chunks touching `c` (itself included; x round the ring, z round a torus), once each.
    fn around(&self, c: [u32; 3]) -> Vec<[u32; 3]> {
        let mut out = Vec::with_capacity(27);
        for dz in -1i64..=1 {
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let mut at = [0u32; 3];
                    let mut ok = true;
                    for (k, d) in [dx, dy, dz].into_iter().enumerate() {
                        let v = i64::from(c[k]) + d;
                        let wraps = matches!(self.grid, Some((_, wz)) if k == 0 || (k == 2 && wz));
                        let n = self.grid.map_or(i64::MAX, |(n, _)| i64::from(n[k]));
                        at[k] = match v {
                            _ if wraps && n > 0 => v.rem_euclid(n) as u32,
                            v if v < 0 || v >= n => {
                                ok = false;
                                0
                            }
                            v => v as u32,
                        };
                    }
                    if ok && !out.contains(&at) {
                        out.push(at);
                    }
                }
            }
        }
        out
    }

    /// Chunk `c`'s newer mesh `m` in: into the group it or a touching chunk is in, the groups
    /// it bridges joined into one (at the earliest's place in arrival order; the biggest keeps
    /// its chunks, the others' move to it); alone, last in order, otherwise.
    fn join(&mut self, c: [u32; 3], m: ChunkMesh) {
        let mut hits: Vec<u64> = Vec::new();
        for n in self.around(c) {
            if let Some((g, _)) = self.chunks.get(&n)
                && !hits.contains(g)
            {
                hits.push(*g);
            }
        }
        let q = m.quads() as u64;
        let target = match hits.as_slice() {
            [] => {
                let id = self.next;
                self.next += 1;
                self.groups.insert(id, Group { order: id, ..Group::default() });
                self.order.insert(id, id);
                id
            }
            [one] => *one,
            _ => {
                let keep = *hits.iter().max_by_key(|g| self.groups[g].chunks.len()).unwrap();
                let first = hits.iter().map(|g| self.groups[g].order).min().unwrap();
                for &g in hits.iter().filter(|&&g| g != keep) {
                    let gone = self.groups.remove(&g).expect("a waiting group");
                    self.order.remove(&gone.order);
                    for ch in &gone.chunks {
                        if let Some(e) = self.chunks.get_mut(ch) {
                            e.0 = keep;
                        }
                    }
                    let k = self.groups.get_mut(&keep).unwrap();
                    k.chunks.extend(gone.chunks);
                    k.quads += gone.quads;
                }
                let k = self.groups.get_mut(&keep).unwrap();
                if k.order != first {
                    self.order.remove(&k.order);
                    k.order = first;
                    self.order.insert(first, keep);
                }
                keep
            }
        };
        let g = self.groups.get_mut(&target).unwrap();
        match self.chunks.insert(c, (target, m)) {
            Some((_, old)) => {
                let oq = old.quads() as u64;
                g.quads = g.quads - oq + q;
                self.quads = self.quads - oq + q;
            }
            None => {
                g.chunks.push(c);
                g.quads += q;
                self.quads += q;
            }
        }
    }

    /// The first waiting group taken out: its meshes, in the order its chunks joined.
    fn pop_group(&mut self) -> Option<Vec<([u32; 3], ChunkMesh)>> {
        let (_, id) = self.order.pop_first()?;
        let g = self.groups.remove(&id).expect("a waiting group");
        self.quads -= g.quads;
        Some(g.chunks.into_iter().map(|c| (c, self.chunks.remove(&c).expect("a waiting chunk").1)).collect())
    }

    /// The quads of the first waiting group.
    fn first_quads(&self) -> Option<u64> {
        self.order.first_key_value().map(|(_, id)| self.groups[id].quads)
    }

    /// Whether anything waits for the core (the free camera draws again until it is in).
    pub(super) fn pending(&self) -> bool {
        self.whole.is_some() || !self.bricks.is_empty() || !self.chunks.is_empty()
    }

    /// This frame's share ([`MeshBatch`]), nothing while the core is still staging an
    /// install (`staging`: they go in order). The whole world alone if one waits; else up to
    /// [`CLASS_BRICKS`] class boxes and whole groups in arrival order up to `budget` quads, or
    /// the first group alone, staged, when it is over the budget by itself.
    pub(super) fn batch(&mut self, budget: u64, dims: (u32, u32, u32), staging: bool) -> MeshBatch {
        let mut out = MeshBatch::default();
        if staging {
            return out;
        }
        if let Some(w) = self.whole.take() {
            out.whole = Some(w);
            return out;
        }
        let (w, h, d) = dims;
        let n = self.bricks.len().min(CLASS_BRICKS);
        let rest = self.bricks.split_off(n);
        out.boxes = brick_boxes(&std::mem::replace(&mut self.bricks, rest), w, h, d);
        let mut q = 0u64;
        while let Some(gq) = self.first_quads() {
            if gq > budget {
                if q == 0 {
                    out.staged = self.pop_group();
                }
                break;
            }
            if q + gq > budget {
                break;
            }
            q += gq;
            let g = self.pop_group().unwrap();
            out.sizes.push(g.len());
            out.meshes.extend(g);
        }
        out
    }

    /// The pool had no room: what waits is dropped and whole meshes are owed.
    pub(super) fn drop_for_whole(&mut self) {
        *self = self.cleared(true);
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        !self.pending()
    }

    /// Chunk meshes and quads waiting (checks).
    #[cfg(test)]
    pub(super) fn waiting(&self) -> (usize, u64) {
        (self.chunks.len(), self.quads)
    }

    /// The groups waiting, as their chunks (checks).
    #[cfg(test)]
    pub(super) fn group_chunks(&self) -> Vec<Vec<[u32; 3]>> {
        self.order.values().map(|id| self.groups[id].chunks.clone()).collect()
    }
}

/// `newer` over `older`, newest per chunk, chunk order kept.
fn merge_meshes(older: &mut Vec<([u32; 3], ChunkMesh)>, newer: Vec<([u32; 3], ChunkMesh)>) {
    if older.is_empty() {
        *older = newer;
        return;
    }
    let have: rustc_hash::FxHashMap<[u32; 3], usize> = older.iter().enumerate().map(|(k, (c, _))| (*c, k)).collect();
    for (c, m) in newer {
        match have.get(&c) {
            Some(&k) => older[k].1 = m,
            None => older.push((c, m)),
        }
    }
}

/// **One prepared world packet**: see the module.
pub(super) struct Prepared {
    pub(super) generation: u64,
    /// This packet's number, and the packet whose state it applies to (0: the world as it was
    /// handed over at the split).
    pub(super) seq: u64,
    pub(super) base: u64,
    pub(super) tick: u64,
    /// Older packets this one absorbed, unadopted.
    pub(super) absorbed: u64,
    keys: [u64; SLOW_PLANES],
    /// The texels changed since `base`: the whole volume, or these bricks.
    voxels: Vec<VoxelTexel>,
    /// RB-UNTANGLE-3: with a whole volume, a second copy of it made on the pack thread: the
    /// renderer's staging store takes it by a swap ([`VoxelGpuSink::adopt`]), so the presenter
    /// copies no volume. Adopted, it carries the stores it replaced back to the pack thread.
    stage: Vec<VoxelTexel>,
    /// Stores the renderer let go of ([`VoxelRenderer::take_released_volume`]), freed with
    /// the packet on the pack thread.
    freed: Vec<Vec<VoxelTexel>>,
    pub(super) carried: Carried,
    /// Where cells' mesh classes changed since `base` (the bricks the core's classes are
    /// brought up under), the chunk meshes that made (prepared here off the presenter), and
    /// a whole world's classes and meshes when the presenter asked for them again: installed
    /// first. A full texel pack still meshes only chunks whose classes changed.
    pub(super) shape: CoreShape,
    /// RB-UNTANGLE-3 (Astra P2.4): with `shape` whole, the bricks whose classes moved after
    /// that whole (a whole packet absorbed into a later incremental one): brought up after
    /// the whole meshes are in.
    pub(super) after_whole: Vec<u32>,
    meshes: Vec<([u32; 3], ChunkMesh)>,
    whole: Option<Box<WholeMeshes>>,
    /// The slow planes whose keys moved since `base` (roof, sky, glow, canopy: the whole
    /// plane), by plane index; the style table travels whole in every packet, and the glyphs
    /// never (they follow the presenter's projection: its own).
    planes: [Option<Vec<u8>>; SLOW_PLANES],
    notes: Vec<(usize, u64, u64, Vec<cubarium_gpu::voxel::PlaneBox>)>,
    styles: Vec<VoxelStyle>,
    emit_curves: [u8; cubarium_gpu::voxel::MAX_STYLES],
    styles_key: u64,
    poses: PoseTable,
    plant_list: Option<cubarium_gpu::plants::PlantList>,
    /// The figure models not yet on the GPU (`first`, cells), the tick and the specs.
    figure_put: Option<(usize, Vec<cubarium_gpu::figures::FigureVoxel>)>,
    figure_push: Option<(u64, Vec<Spec>)>,
    fresh_sky: bool,
    restore_sky: bool,
    sunvis: Option<Snapshot>,
    weather: (f32, f32),
    fog_floor: Option<f32>,
    set_weather: Option<cubarium_gpu::weather::Weather>,
    pub(super) core_terrain: CoreTerrain,
    pub(super) feed: Feed,
    /// RENDER-FEED (the plan's §5.4, its `feed: FeedLists`; named `lists` beside the
    /// existing [`Feed`]): the encoder's lists since `base`, merged by key when a newer
    /// packet absorbs this one ([`super::encode::Encoded::absorb`]).
    pub(super) lists: Option<Box<super::encode::Encoded>>,
    /// The pack's CPU milliseconds.
    pub(super) pack_ms: f64,
}

impl Prepared {
    /// RB-UNTANGLE-3: a whole volume's second copy for the renderer's store, made here on the
    /// pack thread when it lacks one ([`Prepared::make_stage_copy`]).
    fn make_stage_copy(&mut self) {
        if !self.carried.full {
            self.stage = Vec::new();
            return;
        }
        if self.stage.len() != self.voxels.len() {
            self.stage.clear();
            self.stage.extend_from_slice(&self.voxels);
        }
    }

    /// Take in `older`, a packet published before this one and never adopted, so this one
    /// carries everything since `older`'s base. Its bricks this one lacks are current (every
    /// brick changed after `older` was published is in this one), as are its planes and
    /// chunk meshes this one lacks; its figure models come before this one's. A whole world's
    /// meshes in this one, or this one's `shape` being `CoreShape::Whole`, supersede the older's
    /// meshes. Plane notes past [`MAX_NOTES`] are dropped (those planes copy whole).
    pub(super) fn absorb(&mut self, mut older: Prepared, dims: (u32, u32, u32)) {
        let (w, h, d) = dims;
        let volume = w as usize * h as usize * d as usize;
        // RB-UNTANGLE-3: an older whole volume under this packet's bricks: its stage copy takes
        // the same bricks (what `carry_displaced` makes of its voxels), never a fresh copy.
        if older.carried.full && !self.carried.full && older.stage.len() == volume {
            let mut stage = std::mem::take(&mut older.stage);
            cubarium_gpu::voxel::apply_upload(&self.voxels, &self.carried, w, h, d, &mut stage);
            self.stage = stage;
        }
        cubarium_gpu::voxel::carry_displaced(&mut older.voxels, &older.carried, &mut self.voxels, &mut self.carried, w, h, d);
        self.base = older.base;
        self.absorbed += 1 + older.absorbed;
        let newer_full = self.shape == CoreShape::Whole;
        // RB-UNTANGLE-3 (Astra P2.4): an older whole with this packet's class bricks after it
        // keeps those bricks (brought up after the whole), never loses them to the whole.
        match (&older.shape, &self.shape) {
            (CoreShape::Whole, CoreShape::Bricks(b)) => {
                let mut after = std::mem::take(&mut older.after_whole);
                after.extend_from_slice(b);
                after.sort_unstable();
                after.dedup();
                self.after_whole = after;
            }
            (CoreShape::Whole, CoreShape::Nothing) => self.after_whole = std::mem::take(&mut older.after_whole),
            _ => {}
        }
        let mut shape = older.shape;
        shape.merge(std::mem::take(&mut self.shape));
        self.shape = shape;
        if self.whole.is_none() && !newer_full {
            self.whole = older.whole;
            let mut meshes = older.meshes;
            merge_meshes(&mut meshes, std::mem::take(&mut self.meshes));
            self.meshes = meshes;
        }
        for (mine, theirs) in self.planes.iter_mut().zip(older.planes) {
            if mine.is_none() {
                *mine = theirs;
            }
        }
        let mut notes = older.notes;
        notes.append(&mut self.notes);
        let boxes: usize = notes.iter().map(|n| n.3.len()).sum();
        self.notes = if notes.len() > MAX_NOTES || boxes > MAX_NOTE_BOXES { Vec::new() } else { notes };
        self.figure_put = match (older.figure_put, self.figure_put.take()) {
            (Some((first, mut a)), Some((_, b))) => {
                a.extend(b);
                Some((first, a))
            }
            (a, b) => b.or(a),
        };
        if self.figure_push.is_none() {
            self.figure_push = older.figure_push;
        }
        self.fresh_sky |= older.fresh_sky;
        self.restore_sky |= older.restore_sky;
        if self.sunvis.is_none() {
            self.sunvis = older.sunvis;
        }
        if self.fog_floor.is_none() {
            self.fog_floor = older.fog_floor;
        }
        let mut terrain = older.core_terrain;
        terrain.merge(std::mem::take(&mut self.core_terrain));
        self.core_terrain = terrain;
        // RENDER-FEED: the lists merge by key; an older packet's lists stand when this one
        // has none.
        self.lists = match (older.lists, self.lists.take()) {
            (Some(o), Some(mut n)) => {
                n.absorb(*o);
                Some(n)
            }
            (o, n) => n.or(o),
        };
        self.pack_ms += older.pack_ms;
    }
}

/// **The slot packets wait in between the pack thread and the presenter.** Its lock is held
/// only to move boxes: see the module.
#[derive(Default)]
pub(super) struct Handover {
    slot: Mutex<Slot>,
}

#[derive(Default)]
struct Slot {
    /// The newest packet published and not taken.
    packet: Option<Box<Prepared>>,
    /// A packet the presenter took and handed back (always older than `packet`, and on the
    /// presenter's base).
    returned: Option<Box<Prepared>>,
    /// Packets adopted, for the pack thread to free or reuse.
    spent: Vec<Box<Prepared>>,
    /// RB-UNTANGLE-3 (Astra P1.2): whole meshes the pack made when asked with no snapshot to
    /// prepare, of the world as of packet `.0` (the last published): handed out only once
    /// that packet is adopted, or taken in by the next publication.
    whole: Option<(u64, Box<WholeMeshes>)>,
    generation: u64,
    /// The last packet published (taken or not), and the dims packets absorb at.
    last: u64,
    dims: (u32, u32, u32),
    /// Packets absorbed unadopted, over the run.
    absorbed: u64,
}

/// A publication between taking the waiting packets out and putting the merged one back
/// ([`Handover::publish`]): the merge runs with the slot's lock free.
struct Claim {
    packet: Box<Prepared>,
    older: Option<Box<Prepared>>,
    returned: Option<Box<Prepared>>,
    whole: Option<Box<WholeMeshes>>,
    dims: (u32, u32, u32),
}

impl Claim {
    /// The new packet with the waiting ones absorbed: the newest published first, then the
    /// one handed back (older still).
    /// Whole meshes made between the older packets and this one (as of this one's base)
    /// supersede the older packets' chunk meshes; this one's own come after them.
    fn merged(self) -> Box<Prepared> {
        let Claim { mut packet, older, returned, whole, dims } = self;
        let whole = whole.filter(|_| packet.whole.is_none() && packet.shape != CoreShape::Whole);
        let own = if whole.is_some() { std::mem::take(&mut packet.meshes) } else { Vec::new() };
        if let Some(o) = older {
            packet.absorb(*o, dims);
        }
        if let Some(r) = returned {
            packet.absorb(*r, dims);
        }
        if let Some(w) = whole {
            packet.whole = Some(w);
            packet.meshes = own;
        }
        packet
    }
}

impl Handover {
    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new world's packets from now on (its seq numbers start again at 1, its base at 0).
    /// What waited is freed after the lock is let go.
    pub(super) fn reset(&self, generation: u64, dims: (u32, u32, u32)) {
        let old = {
            let mut s = self.lock();
            let absorbed = s.absorbed;
            std::mem::replace(&mut *s, Slot { generation, dims, absorbed, ..Slot::default() })
        };
        drop(old);
    }

    /// The pack thread: publish `p`, absorbing the packets still waiting (published, or
    /// handed back). Its seq and base are set here. A packet of another world than the slot's
    /// is dropped. The lock is held twice, each time for a few pointer moves; the absorbing
    /// (and the freeing of what it replaces) runs between, on this thread.
    #[cfg(test)]
    pub(super) fn publish(&self, p: Box<Prepared>) {
        if let Some(claim) = self.claim(p) {
            let mut p = claim.merged();
            p.make_stage_copy();
            self.place(p);
        }
    }

    /// [`Self::publish`], on the pack thread holding the world's texels as of `p`
    /// (`master`): a merged packet whose bricks the renderer would send as the whole volume
    /// anyway (past a quarter of them) goes as the whole volume, made here, so the presenter
    /// never copies a volume out of its own texels.
    pub(super) fn publish_with(&self, p: Box<Prepared>, master: &[VoxelTexel]) {
        self.publish_as(p, Some(master), None);
    }

    /// RENDER-FEED: [`Self::publish`] of a packet carrying the encoder's lists; once merged,
    /// a list past `cap` ([`super::encode::LIST_CAP`]) goes whole from `images`, the
    /// encoder's images at `p`'s version ([`super::encode::Encoded::cap`]).
    pub(super) fn publish_feed(&self, p: Box<Prepared>, cap: usize, images: &dyn super::encode::WholeImages) {
        self.publish_as(p, None, Some((cap, images)));
    }

    /// A CPU fallback carries both texels and encoder lists. Coalescing may promote
    /// either to a whole image, so keep both sources available.
    pub(super) fn publish_with_feed(&self, p: Box<Prepared>, master: &[VoxelTexel], cap: usize, images: &dyn super::encode::WholeImages) {
        self.publish_as(p, Some(master), Some((cap, images)));
    }

    fn publish_as(&self, p: Box<Prepared>, master: Option<&[VoxelTexel]>, lists: Option<(usize, &dyn super::encode::WholeImages)>) {
        if let Some(claim) = self.claim(p) {
            let (w, h, d) = claim.dims;
            let mut p = claim.merged();
            let (bw, bh, bd) = cubarium_gpu::voxel::brick_dims(w, h, d);
            let bricks = (bw * bh * bd) as usize;
            if let Some(master) = master
                && !p.carried.full
                && master.len() == w as usize * h as usize * d as usize
                && cubarium_gpu::voxel::bricks_go_whole(p.carried.bricks.len(), bricks, master.len())
            {
                p.voxels.clear();
                p.voxels.extend_from_slice(master);
                p.carried = Carried { full: true, bricks: Vec::new() };
                p.stage.clear();
            }
            if let Some((cap, images)) = lists
                && let Some(l) = p.lists.as_mut()
            {
                l.cap(cap, images);
            }
            p.make_stage_copy();
            self.place(p);
        }
    }

    /// RB-UNTANGLE-3 (Astra P1.2): whole meshes the pack thread made with no packet to carry
    /// them (asked while the world is paused), of the world as of the last packet published:
    /// into that packet if it still waits (they supersede its chunk meshes), else kept for
    /// the presenter to take once it has adopted that packet ([`Self::take_whole`]).
    pub(super) fn publish_whole(&self, generation: u64, w: Box<WholeMeshes>) {
        let stale = {
            let mut guard = self.lock();
            let s = &mut *guard;
            if s.generation != generation {
                Some((Some(w), Vec::new()))
            } else {
                let last = s.last;
                let target = match (&mut s.packet, &mut s.returned) {
                    (Some(p), _) if p.seq == last => Some(p),
                    (None, Some(r)) if r.seq == last => Some(r),
                    _ => None,
                };
                match target {
                    Some(p) => {
                        p.whole = Some(w);
                        Some((None, std::mem::take(&mut p.meshes)))
                    }
                    None => s.whole.replace((last, w)).map(|(_, old)| (Some(old), Vec::new())),
                }
            }
        };
        drop(stale);
    }

    /// The presenter: whole meshes made with no packet ([`Self::publish_whole`]) once the
    /// packet they are as of is the last adopted (`adopted`) of world `generation`.
    pub(super) fn take_whole(&self, generation: u64, adopted: u64) -> Option<Box<WholeMeshes>> {
        let mut s = self.lock();
        if s.generation != generation || s.whole.as_ref().is_none_or(|(at, _)| *at != adopted) {
            return None;
        }
        s.whole.take().map(|(_, w)| w)
    }

    /// Number `p` and take the waiting packets out (`None`: another world's, dropped).
    fn claim(&self, mut p: Box<Prepared>) -> Option<Claim> {
        let mut s = self.lock();
        if p.generation != s.generation {
            drop(s);
            drop(p);
            return None;
        }
        s.last += 1;
        p.seq = s.last;
        p.base = s.last - 1;
        let (older, returned) = (s.packet.take(), s.returned.take());
        s.absorbed += u64::from(older.is_some()) + u64::from(returned.is_some());
        let whole = s.whole.take().map(|(_, w)| w);
        Some(Claim { packet: p, older, returned, whole, dims: s.dims })
    }

    /// Put a merged packet in the slot (dropped, after the lock, if the world changed since
    /// it was claimed). Only the pack thread fills `packet`, so it is empty here.
    fn place(&self, p: Box<Prepared>) {
        let stale = {
            let mut s = self.lock();
            if p.generation != s.generation {
                Some(p)
            } else {
                debug_assert!(s.packet.is_none(), "one publisher");
                s.packet.replace(p)
            }
        };
        drop(stale);
    }

    /// The presenter: the waiting packet of world `generation` that applies to `adopted`
    /// (the last packet adopted): one handed back first, else the newest. A packet on
    /// another base is never handed out.
    pub(super) fn take(&self, generation: u64, adopted: u64) -> Option<Box<Prepared>> {
        let mut s = self.lock();
        if s.generation != generation {
            return None;
        }
        if s.returned.as_ref().is_some_and(|p| p.base == adopted) {
            return s.returned.take();
        }
        if s.packet.as_ref().is_some_and(|p| p.base == adopted) {
            return s.packet.take();
        }
        None
    }

    /// The presenter could not stage `p` yet: back into the slot (a pointer move), where it
    /// is handed out again or the next publication absorbs it.
    pub(super) fn give_back(&self, p: Box<Prepared>) {
        let mut s = self.lock();
        if p.generation != s.generation {
            drop(s);
            drop(p);
            return;
        }
        match s.returned.take() {
            None => s.returned = Some(p),
            // Never: the presenter holds one packet at a time and takes a returned one
            // first. Kept correct anyway: the newer absorbs the older (under the lock).
            Some(other) => {
                let dims = s.dims;
                let (mut newer, older) = if other.seq > p.seq { (other, p) } else { (p, other) };
                newer.absorb(*older, dims);
                s.returned = Some(newer);
            }
        }
    }

    /// The presenter: `p` adopted; the pack thread frees it (or reuses its buffers). Past
    /// [`MAX_SPENT`] waiting the oldest is freed here.
    pub(super) fn recycle(&self, p: Box<Prepared>) {
        let extra = {
            let mut s = self.lock();
            s.spent.push(p);
            (s.spent.len() > MAX_SPENT).then(|| s.spent.remove(0))
        };
        drop(extra);
    }

    /// The pack thread: the adopted packets to free or reuse.
    pub(super) fn take_spent(&self) -> Vec<Box<Prepared>> {
        std::mem::take(&mut self.lock().spent)
    }

    /// Whether a packet waits (tests).
    #[cfg(test)]
    pub(super) fn waiting(&self) -> bool {
        let s = self.lock();
        s.packet.is_some() || s.returned.is_some()
    }

    /// Packets absorbed unadopted over the run.
    pub(super) fn absorbed(&self) -> u64 {
        self.lock().absorbed
    }
}

/// RB-UNTANGLE-2 (Astra P2.5): **a plant pick's stand, asked of the pack thread.** The
/// stands are the pack thread's; the presenter never waits for them. It publishes the pick
/// first (no stand yet) and then asks ([`Self::ask`]); whoever holds the pack's state next
/// answers ([`Self::answer`]): the pack thread at the end of a pack, or the presenter's next
/// pass when the pack is idle. RB-UNTANGLE-3 (Astra P2.6): the question carries the pick's
/// own serial (unique per pick published, never a frame's tag, which several probes of one
/// frame share) and its world's generation; the answer lands only in that pick of that
/// world.
#[derive(Default)]
pub(super) struct StandAsk {
    q: Mutex<Option<(u64, u64, [u32; 3])>>,
}

impl StandAsk {
    /// Ask for the stand in `cell` of the pick numbered `serial` (already published) in world
    /// `generation`.
    pub(super) fn ask(&self, serial: u64, generation: u64, cell: [u32; 3]) {
        if let Ok(mut q) = self.q.lock() {
            *q = Some((serial, generation, cell));
        }
    }

    /// Answer the question waiting, if any, with the stands of world `generation` (the side
    /// answering): `stand_at` names the stand, `put` gives it to the pick (serial,
    /// generation; it drops it unless that pick of that world is still the one shown).
    /// Whether one was answered. RB-UNTANGLE-4 (Astra P2.6): filtered by world before it is
    /// taken: a newer world's question is left for that world's side (an old pack worker
    /// still running never consumes it); an older world's is dropped.
    pub(super) fn answer(&self, generation: u64, stand_at: impl FnOnce([u32; 3]) -> Option<u64>, put: impl FnOnce(u64, u64, Option<u64>)) -> bool {
        let taken = self.q.lock().ok().and_then(|mut q| match *q {
            Some((_, g, _)) if g == generation => q.take(),
            Some((_, g, _)) if g < generation => {
                *q = None;
                None
            }
            _ => None,
        });
        let Some((serial, generation, cell)) = taken else { return false };
        put(serial, generation, stand_at(cell));
        true
    }

    /// RB-UNTANGLE-4: a world installed: any question of the old one dropped.
    pub(super) fn clear(&self) {
        if let Ok(mut q) = self.q.lock() {
            *q = None;
        }
    }

    /// Whether a question waits.
    pub(super) fn waiting(&self) -> bool {
        self.q.lock().is_ok_and(|q| q.is_some())
    }
}

/// RB-UNTANGLE-2 (Astra P2.7): whether the pack thread prepares the world again soon after
/// publishing `p`: while the packer's sky plane or the presenter's light shafts are still
/// baking. Paused, these packets are the only frames that show the light once it lands.
pub(super) fn light_unfinished(p: &Prepared, ctx: &PrepCtx) -> bool {
    p.feed.light_pending || ctx.sunvis_pending
}

/// What the pack thread reads of the presenter's side each pack.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PrepCtx {
    /// The frame clock, seconds of sim time (the candles' light, the sun-visibility bake).
    pub(super) clock_s: f64,
    /// The light shafts' bake is still pending (founding waits for it too).
    pub(super) sunvis_pending: bool,
    /// The light shafts want a world snapshot for a rebake.
    pub(super) sunvis_wants_world: bool,
    /// RB-UNTANGLE-2: how many times the presenter has asked for whole meshes.
    pub(super) whole_asked: u64,
    /// FINE-PLANTS-9: the world those asks are of (the presenter's sink's generation). A pack
    /// side answers only its own world's asks: a count left from the world before (or a new
    /// world's asks read while the old side is still in) is never taken as its own.
    pub(super) generation: u64,
}

/// The outcome of one preparation.
pub(super) enum Prep {
    Ready(Box<Prepared>),
    /// The founding frame waits for the sky plane: nothing prepared, the snapshot stays owed.
    AwaitingLight,
}

/// **The pack thread's own state**: see the module.
pub(super) struct PackSide {
    pub(super) packer: Packer,
    mirror: Mirror,
    params: VoxelParams,
    tops: (Option<u64>, Vec<u16>),
    awaiting_light: bool,
    /// The bricks changed since the last packet was published.
    owed: BrickOwed,
    /// Each slow plane's key as last published.
    sent: [u64; SLOW_PLANES],
    mesh: Option<MeshPrep>,
    /// The renderer draws plants as models (its plant pass takes a list).
    plant_list: bool,
    figures: bool,
    weather_preview: bool,
    force_rain: bool,
    pub(super) generation: u64,
    /// Preparations made over the run.
    pub(super) prepared: u64,
    /// RB-UNTANGLE-2: the presenter's last ask for whole meshes answered
    /// ([`PrepCtx::whole_asked`]), and a spent packet's brick buffer to fill again.
    whole_done: u64,
    spare: Vec<VoxelTexel>,
    /// RENDER-FEED (RF-SWITCH): the encoder ([`Self::set_encoder`]); the lists encoded and not
    /// yet published (a pack that waited for its light), absorbed into the next packet; the
    /// last clock it encoded at (its clock never runs back).
    encoder: Option<Box<super::encode::Encoder>>,
    /// Only a fully GPU-fed split may discard CPU packing; fallback also has an encoder.
    fed: bool,
    held_lists: Option<Box<super::encode::Encoded>>,
    feed_now: f64,
}

/// The 8³ bricks covering chunks `meshes` (16³ cells each) of a `dims` world, sorted.
fn chunk_bricks(meshes: &[([u32; 3], ChunkMesh)], (w, h, d): (u32, u32, u32)) -> Vec<u32> {
    let per = cubarium_gpu::wgpu_backend::mesh_core::mesher::CHUNK / BRICK;
    let (bw, bh, bd) = cubarium_gpu::voxel::brick_dims(w, h, d);
    let mut out = Vec::new();
    for (c, _) in meshes {
        for z in c[2] * per..((c[2] + 1) * per).min(bd) {
            for y in c[1] * per..((c[1] + 1) * per).min(bh) {
                for x in c[0] * per..((c[0] + 1) * per).min(bw) {
                    out.push((z * bh + y) * bw + x);
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Non-overlapping times within a packet's feed preparation.
#[derive(Default)]
pub(super) struct FeedTimes {
    pub(super) fine_plants_ms: f64,
    pub(super) meshes_ms: f64,
}

impl PackSide {
    pub(super) fn params(&self) -> VoxelParams {
        self.params
    }

    /// RB-UNTANGLE-3 (Astra P1.2): the whole world's meshes when the presenter asked for them
    /// since they were last made (`ctx`), as of the last packet prepared; made here, on the
    /// pack thread, with or without a snapshot to prepare.
    pub(super) fn whole_if_asked(&mut self, ctx: &PrepCtx) -> Option<Box<WholeMeshes>> {
        if ctx.generation != self.generation || ctx.whole_asked <= self.whole_done {
            return None;
        }
        let mesh = self.mesh.as_ref()?;
        self.whole_done = ctx.whole_asked;
        Some(Box::new(mesh.whole()))
    }

    /// Wait up to `timeout` for the sky plane being baked (tests: a prepared packet that
    /// still waits for its light is prepared again once it lands).
    #[cfg(test)]
    pub(super) fn wait_sky(&mut self, timeout: Duration) -> bool {
        match self.packer.light.as_mut() {
            Some(l) if !l.current => l.worker.wait(timeout),
            _ => true,
        }
    }

    /// RENDER-FEED: the encoder of this world from now on, which last encoded at frame-clock
    /// `now` (the install's whole lists, [`super::encode::Encoder::whole`]).
    /// RF-SWITCH 4a: `mesh`, the classes of the version it encoded last (the install's), are
    /// the ones the pack's meshes go on from ([`Self::feed_meshes`]).
    /// Only the fully fed split releases its CPU state. A fallback keeps packing beside
    /// the encoder (whose lists still supply mesh classes).
    pub(super) fn set_encoder(&mut self, encoder: super::encode::Encoder, now: f64, mesh: MeshPrep) {
        if self.fed && self.encoder.is_none() {
            self.packer = self.packer.fed_holder(&self.params);
            self.mirror = Mirror::default();
            self.owed = BrickOwed::new(1, 1, 1);
            self.spare = Vec::new();
        }
        self.encoder = Some(Box::new(encoder));
        self.mesh = Some(mesh);
        self.held_lists = None;
        self.feed_now = now;
    }

    /// RENDER-FEED: **the lists of `snap`'s version** (§1.2), encoded at frame-clock `now`
    /// (held at the last clock if it went back), with any lists still held absorbed; `None`
    /// without an encoder.
    pub(super) fn encode(&mut self, snap: &mut PackSnapshot, now: f64) -> Option<Box<super::encode::Encoded>> {
        let enc = self.encoder.as_mut()?;
        self.feed_now = self.feed_now.max(now);
        let mut lists = Box::new(enc.encode_snapshot(snap, self.feed_now));
        if let Some(older) = self.held_lists.take() {
            lists.absorb(*older);
        }
        Some(lists)
    }

    /// RF-SWITCH 4a (plan §1.2, §2.4): **packet `p`'s meshes from the encoder's classes**
    /// (material and mark words; plants are in none, so a growing plant remeshes nothing):
    /// the chunks its lists reclassed, each mesh carrying its chunk's classes, or the whole
    /// world's when the presenter asked (`ctx`). The classes start at the first version the
    /// encoder encoded (no meshes then: the presenter asks for whole ones). Nothing without
    /// an encoder or lists.
    /// RF-SWITCH 4b: on a fed side, also what reads this version's slots and grids: the
    /// fine bloomcrowns as instances, and the light shafts' snapshot when they want one
    /// (terrain, marks and carcasses: the plants are instances on the GPU).
    pub(super) fn feed_meshes(&mut self, snap: &mut PackSnapshot, p: &mut Prepared, ctx: &PrepCtx) -> FeedTimes {
        let mut times = FeedTimes::default();
        let (Some(enc), Some(lists)) = (self.encoder.as_deref_mut(), p.lists.as_deref()) else { return times };
        let (view, _, _) = snap.scene_views();
        p.feed.vine_source = enc.vine_detail.source.clone();
        if self.fed {
            lap!("feed: before fine plants");
            // The fed presenter reads only the ordered draws. The separate
            // stand IDs belong to the encoder and the stamped fallback.
            let started = Instant::now();
            p.feed.fed_plants = Some(enc.published_plants());
            times.fine_plants_ms = started.elapsed().as_secs_f64() * 1e3;
            lap!("feed: fine plants");
            if ctx.sunvis_wants_world {
                let (stands, animals) = enc.grids();
                p.sunvis = Some(Snapshot::of(&view, stands, animals, None, self.params.drape_cords.on()));
            }
        }
        lap!("feed: before meshes");
        let started = Instant::now();
        match self.mesh.as_mut() {
            None => self.mesh = Some(enc.mesh_prep(&view, self.params.wrap_z)),
            Some(m) => p.meshes = enc.update_mesh(m, &view, lists),
        }
        if ctx.generation == self.generation
            && ctx.whole_asked > self.whole_done
            && let Some(m) = &self.mesh
        {
            self.whole_done = ctx.whole_asked;
            p.whole = Some(Box::new(m.whole()));
            p.meshes.clear();
        }
        times.meshes_ms = started.elapsed().as_secs_f64() * 1e3;
        lap!("feed: meshes");
        times
    }

    /// RENDER-FEED: the frame clock the encoder last encoded at.
    #[cfg(test)]
    pub(super) fn feed_now(&self) -> f64 {
        self.feed_now
    }

    /// RENDER-FEED: lists no packet carried (the pack waited for its light): the next packet
    /// takes them in.
    pub(super) fn hold_lists(&mut self, lists: Box<super::encode::Encoded>) {
        self.held_lists = Some(lists);
    }

    /// RENDER-FEED: the encoder, if this world has one (its images are what a list past the
    /// cap goes whole from, [`super::encode::Encoded::cap`]).
    pub(super) fn encoder(&self) -> Option<&super::encode::Encoder> {
        self.encoder.as_deref()
    }

    /// Send every slow plane again with the next packet (the renderer's store lost them).
    pub(super) fn resend_planes(&mut self) {
        self.sent = [u64::MAX; SLOW_PLANES];
    }

    /// The flora stand drawn in cell `(x, y, z)` as of the last preparation (PICK-STAND).
    /// RF-SWITCH 4b: none on a fed side (its picks go by instance slot).
    pub(super) fn stand_at(&self, cell: [u32; 3]) -> Option<u64> {
        if self.fed() {
            return None;
        }
        self.packer.stands.owner_id(i64::from(cell[0]), cell[1], cell[2])
    }

    /// The animals' cells as of the last preparation, for the pick map (RF-SWITCH 4b: on a
    /// fed side, the encoder's: the carcasses; living animals are figures).
    pub(super) fn animal_cells(&self) -> Vec<((u32, u32, u32), u64)> {
        match self.encoder.as_deref() {
            Some(enc) if self.fed() => enc.animal_cells(),
            _ => self.packer.animals.owned_cells(),
        }
    }

    /// RF-SWITCH 4b: the texels a merged packet goes whole from: the packer's (none on a fed
    /// side: [`Handover::publish_feed`]).
    pub(super) fn master(&self) -> &[VoxelTexel] {
        &self.packer.delta.master
    }

    /// Whether the installed GPU world owns every plane, so this side packs nothing.
    /// `packer` is then only its [`Packer::fed_holder`], the mirror empty.
    pub(super) fn fed(&self) -> bool {
        self.fed
    }

    /// RB-UNTANGLE-2: packets the presenter adopted, freed here (off the presenter); a small
    /// brick buffer is kept for the next packet. A whole volume's is never kept (it would
    /// hold a second volume between full packs).
    pub(super) fn recycle(&mut self, spent: Vec<Box<Prepared>>) {
        let p = self.params;
        let volume = p.width as usize * p.height as usize * p.depth as usize;
        for mut packet in spent {
            if self.spare.capacity() == 0 && packet.voxels.capacity() * 8 <= volume {
                self.spare = std::mem::take(&mut packet.voxels);
            }
            drop(packet);
        }
    }

    /// The particle settings from now on (the pack's own effects).
    pub(super) fn set_particles(&mut self, config: crate::voxel::effects::ParticleConfig, now: f64) {
        self.packer.effects.set_config(config, now);
    }

    /// Prepare `snap` (its tick) into a packet: everything [`Stager::stage`] does but the
    /// renderer's part, which the packet carries.
    pub(super) fn prepare(&mut self, snap: &mut PackSnapshot, ctx: PrepCtx) -> Prep {
        self.packer.cover_faces = snap.cover_faces();
        if self.fed() {
            return self.prepare_fed(snap);
        }
        let started = Instant::now();
        super::super::pack_timer::start();
        self.mirror.apply(snap);
        lap!("mirror");
        let p = self.params;
        let (w, h, d) = (p.width, p.height, p.depth);
        // RB-UNTANGLE-4: the classes the presenter's meshes were made from, built before this
        // pack moves the texels (they are the last packet's, the presenter's front). Built
        // later, a full first pack (a dig the terrain patch could not take) found no change to
        // mesh and owed whole meshes instead: no mesh came from the pack thread.
        // RF-SWITCH 4a: with an encoder the classes are its own ([`Self::feed_meshes`]).
        if self.mesh.is_none() && self.encoder.is_none() && self.packer.delta.master.len() == w as usize * h as usize * d as usize {
            let cells: &[[u8; 4]] = bytemuck::cast_slice(&self.packer.delta.master);
            self.mesh = Some(MeshPrep::new([w, h, d], p.wrap_z, cells));
        }
        let (view, flora, fauna) = self.mirror.views(snap);
        let hint = self.mirror.hint(snap);
        let packer = &mut self.packer;
        let candle_s = if ctx.clock_s > 0.0 { ctx.clock_s } else { view.tick as f64 / f64::from(cubarium_voxel::TICK_HZ) };
        let keys = packer.prepare_with(&view, flora, fauna, candle_s, hint);
        let fresh_sky = std::mem::take(&mut packer.fresh_sky);
        let sunvis = ctx.sunvis_wants_world.then(|| {
            let canopy = packer.light.as_ref().map(|l| &l.canopy);
            Snapshot::of(&view, &packer.stands, &packer.animals, canopy, p.drape_cords.on())
        });
        let mut restore_sky = false;
        if self.awaiting_light {
            if packer.light_pending() || ctx.sunvis_pending {
                return Prep::AwaitingLight;
            }
            self.awaiting_light = false;
            restore_sky = true;
        }
        let (figure_put, figure_push) = if self.figures && !packer.published_poses {
            let (first, cells) = packer.figure_models.pending();
            let put = (!cells.is_empty()).then(|| (first, cells.to_vec()));
            packer.figure_models.uploaded();
            (put, Some((view.tick, packer.figure_specs.clone())))
        } else {
            (None, None)
        };
        lap!("sunvis");
        let notes: Vec<_> = packer.plane_notes.drain(..).collect();
        let mut voxels = std::mem::take(&mut self.spare);
        let mut carried = Carried::default();
        let mut styles = vec![VoxelStyle::default(); cubarium_gpu::voxel::MAX_STYLES];
        let mut emit_curves = [0u8; cubarium_gpu::voxel::MAX_STYLES];
        let mut styles_key = 0;
        let mut poses = PoseTable::EMPTY;
        let mut plant_list = self.plant_list.then(cubarium_gpu::plants::PlantList::default);
        let mut nothing: [u8; 0] = [];
        let (mut n1, mut n2, mut n3, mut n4) = ([0u8; 0], [0u8; 0], [0u8; 0], [0u8; 0]);
        packer.fill_with(
            &view,
            w,
            h,
            d,
            VoxelStaging {
                plants: plant_list.as_mut(),
                voxels: &mut voxels,
                roof: &mut nothing,
                styles: &mut styles,
                glyphs: &mut n1,
                sky: &mut n2,
                canopy: &mut n3,
                glow: &mut n4,
                poses: &mut poses,
                emit_curves: &mut emit_curves,
                write: [false; SLOW_PLANES],
                regions: Default::default(),
                owed: &mut self.owed,
                carried: &mut carried,
                styles_key: &mut styles_key,
            },
            hint,
        );
        // The free camera's own shape list is the sink's (tools); the packets carry this one's.
        packer.core_shape = CoreShape::Nothing;
        // Published: what this packet carries is owed no more (a packet absorbed later carries
        // its bricks on in the newer one, `Prepared::absorb`).
        self.owed.taken(&carried);
        lap!("stage");
        // The slow planes whose keys moved since the last packet (whole: they move with the
        // terrain or a bake, not every tick).
        let mut planes: [Option<Vec<u8>>; SLOW_PLANES] = Default::default();
        for (i, plane) in planes.iter_mut().enumerate() {
            // The glyphs are the presenter's (they follow its projection, which a detail zoom
            // changes): never sent.
            if i == PLANE_STYLES || i == PLANE_GLYPHS || keys[i] == self.sent[i] {
                continue;
            }
            let src: Option<&[u8]> = match i {
                PLANE_ROOF => Some(&packer.roof),
                PLANE_SKY => packer.light.as_ref().map(|l| l.sky.as_slice()),
                PLANE_CANOPY => packer.light.as_ref().map(|l| l.canopy_plane.as_slice()),
                PLANE_GLOW => packer.light.as_ref().map(|l| if packer.incremental { l.glow_set.bytes.as_slice() } else { l.glow.bytes.as_slice() }),
                _ => None,
            };
            if let Some(src) = src {
                *plane = Some(src.to_vec());
            }
            self.sent[i] = keys[i];
        }
        // The mesh classes (Astra flaw 4): a full pack classes everything again (in place);
        // otherwise only the bricks where a cell's class changed (terrain, or a stamped part),
        // meshed here.
        let full = packer.delta.last_full;
        let cells: &[[u8; 4]] = bytemuck::cast_slice(&packer.delta.master);
        let fed = self.encoder.is_some();
        let (shape, mut meshes) = if fed {
            // RF-SWITCH 4a: meshes come from the encoder's classes ([`Self::feed_meshes`]).
            let _ = std::mem::take(&mut packer.delta.shape);
            (CoreShape::Nothing, Vec::new())
        } else if full {
            match self.mesh.as_mut() {
                // RB-UNTANGLE-3: a full pack's classes are compared with the last ones: only
                // the chunks whose meshes moved are meshed (none for water or colour), their
                // bricks the presenter's classes come up under.
                Some(mesh) => {
                    let meshes = mesh.reload_all(cells);
                    if meshes.is_empty() { (CoreShape::Nothing, meshes) } else { (CoreShape::Bricks(chunk_bricks(&meshes, (w, h, d))), meshes) }
                }
                None => {
                    self.mesh = Some(MeshPrep::new([w, h, d], p.wrap_z, cells));
                    (CoreShape::Whole, Vec::new())
                }
            }
        } else {
            let mut bricks = std::mem::take(&mut packer.delta.shape);
            bricks.sort_unstable();
            bricks.dedup();
            if bricks.is_empty() {
                (CoreShape::Nothing, Vec::new())
            } else {
                let boxes = brick_boxes(&bricks, w, h, d);
                let meshes = match self.mesh.as_mut() {
                    Some(mesh) => mesh.update(cells, &boxes),
                    None => Vec::new(),
                };
                (CoreShape::Bricks(bricks), meshes)
            }
        };
        // RB-UNTANGLE-2: the whole world's meshes, made here so the presenter never classes or
        // meshes the world, whenever it asks (it dropped meshes). They supersede this pack's
        // chunk meshes.
        let mut whole = None;
        if !fed
            && ctx.generation == self.generation
            && ctx.whole_asked > self.whole_done
            && let Some(mesh) = &self.mesh
        {
            self.whole_done = ctx.whole_asked;
            whole = Some(Box::new(mesh.whole()));
            meshes.clear();
        }
        lap!("meshes");
        let atmosphere = if p.sky_gradient && view.atmosphere_m3 > 0.0 { (view.atmosphere_m3 as f32 / 1.5).clamp(0.1, 1.0) } else { 0.0 };
        let raining = view.is_raining() && !self.weather_preview;
        let rain_tick = if p.sky_gradient && (raining || self.force_rain) { view.tick as f32 } else { 0.0 };
        let mut fog_floor = None;
        if self.tops.0 != Some(view.terrain_version) {
            let n = (p.width * p.depth) as usize;
            let floor = match &packer.tops_patch {
                Some((from, to, cols)) if self.tops.0 == Some(*from) && *to == view.terrain_version && self.tops.1.len() == n => {
                    super::super::weather::patch_column_tops(&view, &mut self.tops.1, cols)
                }
                _ => {
                    let (tops, floor) = super::super::weather::column_tops(&view);
                    self.tops.1 = tops;
                    floor
                }
            };
            self.tops.0 = Some(view.terrain_version);
            fog_floor = Some(floor);
        }
        let set_weather = (!self.weather_preview).then(|| {
            let mut wv = view.weather;
            if self.force_rain && wv.mode == cubarium_voxel::weather::RainMode::Clear {
                wv.mode = cubarium_voxel::weather::RainMode::Shower;
                wv.rain_m_per_s = cubarium_gpu::weather::R0;
            }
            let tops = &self.tops.1;
            super::super::weather::weather_of(&wv, |x, z| super::super::weather::top_of(tops, p.width, x, z))
        });
        lap!("weather");
        let tick = view.tick;
        let core_terrain = packer.take_core_terrain();
        let feed = packer.take_feed(!packer.published_poses);
        self.mirror.packed();
        self.prepared += 1;
        Prep::Ready(Box::new(Prepared {
            generation: self.generation,
            seq: 0,
            base: 0,
            tick,
            absorbed: 0,
            keys,
            voxels,
            stage: Vec::new(),
            freed: Vec::new(),
            carried,
            shape,
            after_whole: Vec::new(),
            meshes,
            whole,
            planes,
            notes,
            styles,
            emit_curves,
            styles_key,
            poses,
            plant_list,
            figure_put,
            figure_push,
            fresh_sky,
            restore_sky,
            sunvis,
            weather: (atmosphere, rain_tick),
            fog_floor,
            set_weather,
            core_terrain,
            feed,
            lists: None,
            pack_ms: started.elapsed().as_secs_f64() * 1e3,
        }))
    }
    /// **RF-SWITCH 4b: one fed preparation** (the plan's §1.2): no texels, planes, plant list
    /// or style table (the encoder's lists carry the world; [`Self::encode`] and
    /// [`Self::feed_meshes`] fill them in after), only what the presenter reads beside them:
    /// the particles (`Effects::observe` over the snapshot's scene), the fine lists, the
    /// candle, the weather and fog floor from the column tops (patched where the version's
    /// material records moved them). Never waits for light: the sky is resident.
    fn prepare_fed(&mut self, snap: &mut PackSnapshot) -> Prep {
        let started = Instant::now();
        super::super::pack_timer::start();
        let p = self.params;
        let world = snap.world_id();
        let terrain_cols = snap.feed_material_columns();
        let (view, flora, fauna) = snap.scene_views();
        let packer = &mut self.packer;
        packer.effects.observe(&view, flora, fauna, world);
        lap!("effects");
        // STEP3-ENCODE: with an encoder its walk keeps the fine bloomcrowns
        // ([`Self::feed_meshes`]); a scan of every stand only before it is installed.
        if self.encoder.is_none() {
            super::fine_bloomcrowns(flora, &mut packer.fine_bloomcrowns);
        }
        lap!("fine");
        let atmosphere = if p.sky_gradient && view.atmosphere_m3 > 0.0 { (view.atmosphere_m3 as f32 / 1.5).clamp(0.1, 1.0) } else { 0.0 };
        let raining = view.is_raining() && !self.weather_preview;
        let rain_tick = if p.sky_gradient && (raining || self.force_rain) { view.tick as f32 } else { 0.0 };
        let mut fog_floor = None;
        if self.tops.0 != Some(view.terrain_version) {
            let n = (p.width * p.depth) as usize;
            let floor = match terrain_cols {
                Some(cols) if self.tops.0.is_some() && self.tops.1.len() == n => super::super::weather::patch_column_tops(&view, &mut self.tops.1, &cols),
                _ => {
                    let (tops, floor) = super::super::weather::column_tops(&view);
                    self.tops.1 = tops;
                    floor
                }
            };
            self.tops.0 = Some(view.terrain_version);
            fog_floor = Some(floor);
        }
        let set_weather = (!self.weather_preview).then(|| {
            let mut wv = view.weather;
            if self.force_rain && wv.mode == cubarium_voxel::weather::RainMode::Clear {
                wv.mode = cubarium_voxel::weather::RainMode::Shower;
                wv.rain_m_per_s = cubarium_gpu::weather::R0;
            }
            let tops = &self.tops.1;
            super::super::weather::weather_of(&wv, |x, z| super::super::weather::top_of(tops, p.width, x, z))
        });
        lap!("weather");
        let mut feed = packer.take_feed(false);
        feed.candle = self.encoder.as_deref().and_then(|e| e.candle());
        // The lit tier redraws on its clock while water may show: the GPU world holds the
        // water, so a fed world always may.
        feed.wet = true;
        feed.light_pending = false;
        self.prepared += 1;
        Prep::Ready(Box::new(Prepared {
            generation: self.generation,
            seq: 0,
            base: 0,
            tick: view.tick,
            absorbed: 0,
            keys: self.sent,
            voxels: Vec::new(),
            stage: Vec::new(),
            freed: Vec::new(),
            carried: Carried::default(),
            shape: CoreShape::Nothing,
            after_whole: Vec::new(),
            meshes: Vec::new(),
            whole: None,
            planes: Default::default(),
            notes: Vec::new(),
            styles: Vec::new(),
            emit_curves: [0; cubarium_gpu::voxel::MAX_STYLES],
            styles_key: 0,
            poses: PoseTable::EMPTY,
            plant_list: None,
            figure_put: None,
            figure_push: None,
            fresh_sky: false,
            restore_sky: false,
            sunvis: None,
            weather: (atmosphere, rain_tick),
            fog_floor,
            set_weather,
            core_terrain: CoreTerrain::Nothing,
            feed,
            lists: None,
            pack_ms: started.elapsed().as_secs_f64() * 1e3,
        }))
    }
}

impl Packer {
    /// What the presenter reads of this packer between packs, as of now ([`Feed`]).
    fn take_feed(&self, packed_animals: bool) -> Feed {
        Feed {
            candle: self.candle,
            ease: self.ease.clone(),
            vine_fades: self.vine_fades.clone(),
            plants: self.plants.as_ref().map(|t| t.presenter_copy()),
            effects: self.effects.presenter_copy(),
            packed_animals: packed_animals.then(|| (self.figure_models.clone(), self.fine_animals.clone())),
            vine_source: self.vine_source.clone(),
            fine_bloomcrowns: self.fine_bloomcrowns.clone(),
            fed_plants: self.fed_plants.clone(),
            cover_faces: self.cover_faces.clone(),
            style_overflow: self.style_overflow,
            wet: self.wet,
            light_pending: self.light_pending(),
        }
    }

    /// The presenter's twin of this packer once the pack thread owns it (RB-UNTANGLE): no
    /// light planes, stand or animal grids of its own (a one-cell world's), but this packer's
    /// texels (`front`: what the renderer stages from from now on) and what the presenter reads
    /// between packs, taken in from each packet adopted ([`Packer::put_feed`]).
    /// RF-SWITCH 4b: `fed` (the render feed: the GPU world holds the texels, the instances
    /// the plants and their glow) keeps no texels, plant tracker, glow ramps or vine fades.
    fn twin(&self, p: &VoxelParams, fed: bool) -> Packer {
        let tiny = VoxelParams { width: 1, height: 1, depth: 1, lit: false, ..*p };
        let mut t = Packer::new(&tiny, self.models.clone(), self.vine_tiles, self.species.clone(), Emission::OFF);
        t.light = None;
        t.core_vines = self.core_vines;
        t.figures = self.figures;
        t.published_poses = self.published_poses;
        t.incremental = self.incremental;
        if !fed {
            t.delta.master = self.delta.master.clone();
        }
        t.delta.full = false;
        t.put_feed(self.take_feed(!fed && !self.published_poses));
        if fed {
            t.plants = None;
            t.ease = None;
            t.vine_fades = VineFades::default();
        }
        t
    }

    /// RF-SWITCH 4b: **what a fed pack side keeps of this packer** (the render feed: the
    /// encoder makes every list, nothing is packed): a one-cell packer holding its particles
    /// (moved), candle, figure and fine settings and models. No texels, grids, planes or plant
    /// tracker; this packer is dropped after.
    fn fed_holder(&mut self, p: &VoxelParams) -> Packer {
        // The presenter already has the install's plants. The encoder supplies
        // every subsequent list, so take_feed needn't clone and discard that one.
        self.fed_plants = None;
        self.fine_bloomcrowns.clear();
        self.vine_source = None;
        let mut t = self.twin(p, true);
        t.effects = std::mem::take(&mut self.effects);
        t.figure_cells = std::mem::take(&mut self.figure_cells);
        t
    }

    /// Take in a packet's [`Feed`] (the twin).
    fn put_feed(&mut self, f: Feed) {
        self.candle = f.candle;
        self.ease = f.ease;
        self.vine_fades = f.vine_fades;
        self.plants = f.plants;
        self.effects = f.effects;
        if let Some((models, fine)) = f.packed_animals {
            self.figure_models = models;
            self.fine_animals = fine;
        }
        self.vine_source = f.vine_source;
        self.fine_bloomcrowns = f.fine_bloomcrowns;
        self.fed_plants = f.fed_plants;
        self.cover_faces = f.cover_faces;
        self.style_overflow = f.style_overflow;
        self.wet = f.wet;
    }
}

/// The presenter's side of a split sink ([`VoxelGpuSink::split_pack_side`]).
#[derive(Default)]
pub(super) struct Split {
    /// The last packet adopted (0: the world handed over at the split).
    pub(super) adopted: u64,
    pub(super) light_pending: bool,
    pub(super) meshes: PendingMeshes,
    /// RB-UNTANGLE-2: times whole meshes were asked of the pack ([`PrepCtx::whole_asked`]).
    pub(super) whole_asked: u64,
    /// RB-UNTANGLE-4: the GPU volume holds texels the core's meshes and classes are behind
    /// (the fixed view, or an upload while whole meshes are owed, carried them): the free
    /// camera shows no frame until a flip brings the meshes level.
    pub(super) texels_ahead: bool,
    /// RB-UNTANGLE-4: the free camera is the one drawing (the presenter's last pass): newer
    /// packets wait while its next version is staged.
    pub(super) free_live: bool,
    /// RB-UNTANGLE-4: quads the core writes a frame (`None`: [`INSTALL_QUADS`]; checks set
    /// fewer to stage a version over several frames).
    pub(super) install_budget: Option<u64>,
    /// RENDER-FEED: lists staged ([`VoxelGpuSink::stage_lists`]), the install's whole ones
    /// included; in tests, the image they build.
    pub(super) lists_staged: u64,
    #[cfg(test)]
    pub(super) feed_image: super::encode::FeedImage,
    /// Adoptions, and their presenter milliseconds (sum, max).
    pub(super) adoptions: u64,
    pub(super) adopt_ms: f64,
    pub(super) adopt_max_ms: f64,
}

impl Split {
    /// RB-UNTANGLE-4 (Astra P1.2): meshes owed whole are asked of the pack at once, the moment
    /// they are owed (the presenter's next pass hands the ask over and wakes the pack), never
    /// waiting for a frame to take a batch.
    pub(super) fn ask_owed(&mut self) {
        if self.meshes.owed && !self.meshes.asked {
            self.meshes.asked = true;
            self.whole_asked += 1;
        }
    }
}

/// Why a packet was not adopted.
pub(super) enum Refused {
    /// The renderer has no staging buffer free yet: try again next frame.
    NoBuffer(Box<Prepared>),
    /// A slow plane the renderer's store lacks is not in the packet (the renderer was
    /// replaced): the pack must send its planes again.
    PlanesMissing(Box<Prepared>),
}

impl<T: SinkTarget> VoxelGpuSink<T> {
    /// RB-UNTANGLE: hand the pack's own state to a pack thread for good: the packer (as
    /// staged so far), the mirror, the column tops, the founding wait. The sink keeps a twin
    /// packer holding the texels and what the presenter reads ([`Packer::twin`]), and from
    /// now on takes the world only by [`Self::adopt`].
    pub(super) fn split_pack_side(&mut self, generation: u64) -> PackSide {
        self.split_with(generation, false)
    }

    /// **RF-SWITCH 4b: the split of a fed world** (the render feed): as
    /// [`Self::split_pack_side`], but the twin keeps no texels and the pack side packs
    /// nothing: `encoder` (which last encoded at frame-clock `now`, with mesh classes `mesh`)
    /// makes every version's lists ([`PackSide::set_encoder`]).
    /// The install's own version (the encoder's whole lists) is the first the presenter
    /// draws: its fine bloomcrowns go to the presenter with it, as every later version's go
    /// ([`PackSide::feed_meshes`]). EDITOR-VANISH-FIX2: without them a fresh install drew a
    /// ripe bloomcrown as its far model until a version was packed, and a paused world never
    /// packs one.
    pub(super) fn split_fed(&mut self, generation: u64, mut encoder: super::encode::Encoder, now: f64, mesh: MeshPrep) -> PackSide {
        self.packer.fine_bloomcrowns.clear();
        self.packer.vine_source = encoder.vine_detail.source.clone();
        self.packer.fed_plants = Some(encoder.published_plants());
        let mut side = self.split_with(generation, true);
        side.set_encoder(encoder, now, mesh);
        side
    }

    fn split_with(&mut self, generation: u64, fed: bool) -> PackSide {
        let p = self.renderer.params();
        let twin = self.packer.twin(&p, fed);
        let packer = std::mem::replace(&mut self.packer, twin);
        let mirror = std::mem::take(&mut self.mirror);
        let tops = std::mem::take(&mut self.tops);
        self.tops = (tops.0, tops.1.clone());
        self.split = Some(Split { light_pending: packer.light_pending(), ..Split::default() });
        if let Some(s) = self.split.as_mut() {
            s.meshes.set_grid((p.width, p.height, p.depth), p.wrap_z);
        }
        // RB-UNTANGLE-3 (Astra P1.3): whole volumes go up in slices, the last complete one
        // drawing meanwhile. RF-SWITCH 4b: none go up under the feed.
        self.renderer.set_sliced_whole(!fed);
        let mut owed = BrickOwed::new(p.width, p.height, p.depth);
        // Nothing owed yet: the twin's texels are the packer's.
        owed.taken(&Carried { full: true, bricks: Vec::new() });
        PackSide {
            mesh: None,
            packer,
            mirror,
            params: p,
            tops,
            awaiting_light: self.awaiting_light,
            owed,
            sent: self.renderer.store_keys(),
            plant_list: self.renderer.has_plant_pass(),
            figures: self.figure_track.is_some(),
            weather_preview: self.weather_preview.is_some(),
            force_rain: self.force_rain,
            generation,
            prepared: 0,
            whole_done: 0,
            spare: Vec::new(),
            encoder: None,
            fed,
            held_lists: None,
            feed_now: f64::NEG_INFINITY,
        }
    }

    /// **RENDER-FEED: the encoder's lists of one adopted version** (or an install's whole
    /// ones), in adoption order, staged into the GPU world ([`super::feed_world::FeedWorld`]):
    /// they reach the GPU in the frame that shows their version. A sink with no GPU world
    /// drops them. Tests keep the image they build ([`Split::feed_image`]).
    pub(super) fn stage_lists(&mut self, lists: Box<super::encode::Encoded>) {
        let split = self.split.get_or_insert_with(Split::default);
        split.lists_staged += 1;
        #[cfg(test)]
        split.feed_image.apply(&lists);
        if let Some(feed) = self.feed_world.as_mut()
            && let Err(e) = feed.stage(lists)
        {
            eprintln!("cubarium voxel: the GPU world refused a version's lists: {e:#}");
        }
    }

    /// RB-UNTANGLE-4: quads the free camera's core writes a frame ([`Split::install_budget`]).
    pub(super) fn install_budget(&self) -> u64 {
        self.split.as_ref().and_then(|s| s.install_budget).unwrap_or(INSTALL_QUADS)
    }

    /// RB-UNTANGLE-4 (checks): stage versions over frames of `quads` quads each.
    #[cfg(test)]
    pub(super) fn set_install_budget(&mut self, quads: u64) {
        if let Some(s) = self.split.as_mut() {
            s.install_budget = Some(quads);
        }
    }

    /// Whether this sink's pack runs on a pack thread of its own ([`Self::split_pack_side`]).
    pub(super) fn split(&self) -> Option<&Split> {
        self.split.as_ref()
    }

    /// RB-UNTANGLE: adopt packet `p` at a frame boundary (the presenter): its bricks into the
    /// texels, then the renderer staged from them exactly as [`Stager::stage`] stages a pack.
    /// Refused (handed back) when the renderer has no staging buffer free. Adopted, the
    /// spent packet comes back, for the pack thread to free ([`Handover::recycle`]).
    pub(super) fn adopt(&mut self, mut p: Box<Prepared>) -> std::result::Result<Box<Prepared>, Refused> {
        let started = Instant::now();
        if !self.renderer.can_stage() {
            self.packs_skipped += 1;
            return Err(Refused::NoBuffer(p));
        }
        // RB-UNTANGLE-4 (Astra P1.3): bricks over a waiting whole volume are written into the
        // store that holds it (a moved upload); bricks that would push what the images still
        // lack past a quarter wait instead (the pack absorbs them and sends a whole volume it
        // made): the presenter never copies the volume out of its texels.
        // RENDER-FEED: with a GPU world the volume (and where it owns them, the roof and the
        // sky) never go up from the store: no brick waits on the store, and those planes are
        // never missing.
        let fed = self.renderer.feed_planes();
        let patch_whole = !fed.volume && !p.carried.full && self.renderer.store_holds_waiting_whole();
        if !fed.volume && !p.carried.full && !patch_whole && self.renderer.bricks_would_go_whole(p.carried.bricks.len()) {
            self.packs_skipped += 1;
            return Err(Refused::NoBuffer(p));
        }
        let lacks = self.renderer.store_lacks(p.keys);
        let owned = |i: usize| (i == PLANE_ROOF && fed.roof) || (i == PLANE_SKY && fed.sky) || ((i == PLANE_CANOPY || i == PLANE_GLOW) && fed.life);
        if lacks.iter().enumerate().any(|(i, &l)| l && i != PLANE_STYLES && i != PLANE_GLYPHS && !owned(i) && p.planes[i].is_none()) {
            return Err(Refused::PlanesMissing(p));
        }
        let rp = self.renderer.params();
        let (w, h, d) = (rp.width, rp.height, rp.depth);
        // The texels: the packet's bricks over the front copy (a whole volume swaps in).
        // RF-SWITCH 4b: none under the render feed (the GPU world composes the volume).
        let front = &mut self.packer.delta.master;
        if fed.volume {
        } else if p.carried.full {
            std::mem::swap(front, &mut p.voxels);
        } else {
            cubarium_gpu::voxel::apply_upload(&p.voxels, &p.carried, w, h, d, front);
        }
        // The renderer, in `Stager::stage`'s order.
        if p.fresh_sky && self.sky_fade_s > 0.0 && self.frames > 0 {
            self.renderer.set_sky_lift(1.0);
            self.sky_fade = Some(self.presenter_now.unwrap_or_else(Instant::now));
        }
        if let Some(sv) = self.sunvis.as_mut() {
            sv.after_pack_with(self.clock_s, rp.sun, p.sunvis.take(), &mut self.renderer);
        }
        if p.restore_sky {
            self.awaiting_light = false;
            if let Err(e) = restore_sky(&mut self.founding_sky, &mut self.renderer) {
                eprintln!("cubarium voxel: restoring the sky after founding: {e:#}");
            }
        }
        // The CPU-packed fallback keeps its own figure path.
        if p.figure_push.is_some() && let Some(track) = self.figure_track.as_mut()
        {
            if let Some((first, cells)) = p.figure_put.take()
                && !self.renderer.put_figure_models(first, &cells)
            {
                eprintln!("cubarium voxel: the model pass is full; new animal models are not drawn");
            }
            if let Some((tick, specs)) = p.figure_push.take() {
                track.push(tick, &specs, self.clock_s);
            }
            self.figure_tick = None;
        }
        for (plane, from, to, boxes) in p.notes.drain(..) {
            self.renderer.note_plane_change(plane, from, to, boxes);
        }
        // RENDER-FEED: the version's lists, staged with its pack (both go up in the frame that
        // carries it); the mark style table is the GPU world's.
        if let Some(lists) = p.lists.take() {
            self.stage_lists(lists);
        }
        let marks = self.feed_world.as_ref().map(|f| f.mark_styles());
        let front = &self.packer.delta.master;
        let glyphs = &self.packer.glyphs;
        let packet = &mut *p;
        let volume = w as usize * h as usize * d as usize;
        let mut swapped = false;
        self.renderer.stage(packet.keys, |out| {
            if fed.volume {
                // The GPU world composes the volume: nothing of it goes into the store.
            } else if packet.carried.full {
                out.owed.mark_full();
                // RB-UNTANGLE-3 (Astra P1.3): the pack's second copy of the volume becomes the
                // store (a swap); the store it replaces goes back with the packet.
                if packet.stage.len() == volume {
                    std::mem::swap(out.voxels, &mut packet.stage);
                    out.carried.full = true;
                    out.carried.bricks.clear();
                    swapped = true;
                }
            } else if patch_whole && out.voxels.len() >= volume {
                // RB-UNTANGLE-4: the store holds the waiting whole volume: this packet's bricks
                // over it, and it goes up whole (still owed whole).
                out.owed.mark_full();
                cubarium_gpu::voxel::apply_upload(&packet.voxels, &packet.carried, w, h, d, out.voxels);
                out.carried.full = true;
                out.carried.bricks.clear();
                swapped = true;
            } else {
                for &b in &packet.carried.bricks {
                    out.owed.mark(b);
                }
            }
            if let (Some(dst), Some(list)) = (out.plants, packet.plant_list.as_mut()) {
                std::mem::swap(dst, list);
            }
            *out.poses = packet.poses;
            match marks {
                Some((styles, curves, key)) => {
                    out.styles.copy_from_slice(&styles[..out.styles.len()]);
                    *out.emit_curves = *curves;
                    *out.styles_key = key;
                }
                None => {
                    out.styles.copy_from_slice(&packet.styles[..out.styles.len()]);
                    *out.emit_curves = packet.emit_curves;
                    *out.styles_key = packet.styles_key;
                }
            }
            let regions = &out.regions;
            for (i, dst) in [(PLANE_ROOF, &mut *out.roof), (PLANE_GLYPHS, &mut *out.glyphs), (PLANE_SKY, &mut *out.sky), (PLANE_CANOPY, &mut *out.canopy), (PLANE_GLOW, &mut *out.glow)] {
                if !out.write[i] || (i == PLANE_ROOF && fed.roof) || (i == PLANE_SKY && fed.sky) {
                    continue;
                }
                // The glyphs: the presenter's own, of its projection.
                let src = match &packet.planes[i] {
                    _ if i == PLANE_GLYPHS => glyphs,
                    Some(src) => src,
                    None => continue,
                };
                if dst.len() != src.len() {
                    continue;
                }
                match &regions[i] {
                    Some(boxes) if i == PLANE_ROOF || i == PLANE_SKY => boxes.iter().for_each(|b| b.copy(w, h, dst, src)),
                    _ => dst.copy_from_slice(src),
                }
            }
            if !swapped && !fed.volume {
                cubarium_gpu::voxel::write_upload(front, w, h, d, out.owed, out.voxels, out.carried);
            }
        });
        if let Some(v) = self.renderer.take_released_volume() {
            p.freed.push(v);
        }
        self.renderer.update_weather(p.weather.0, p.weather.1);
        if let Some(floor) = p.fog_floor {
            self.renderer.set_fog_floor(floor);
        }
        if let Some(weather) = p.set_weather {
            self.renderer.set_weather(weather);
        }
        self.renderer.set_water_visible(p.feed.wet);
        self.ticks_staged += 1;
        self.staged_tick = Some(p.tick);
        // What the presenter reads between packs, and what the free camera's core takes with
        // the next upload.
        let feed = std::mem::replace(&mut p.feed, Packer::new_feed_placeholder());
        let light_pending = feed.light_pending;
        self.packer.put_feed(feed);
        self.packer.core_terrain.merge(std::mem::take(&mut p.core_terrain));
        let core_meshes = self.pack_meshes();
        let split = self.split.get_or_insert_with(Split::default);
        split.light_pending = light_pending;
        split.adopted = p.seq;
        split.meshes.merge(&p.shape, p.whole.take(), std::mem::take(&mut p.meshes), core_meshes);
        split.meshes.add_bricks(&p.after_whole);
        split.ask_owed();
        let ms = started.elapsed().as_secs_f64() * 1e3;
        split.adoptions += 1;
        split.adopt_ms += ms;
        split.adopt_max_ms = split.adopt_max_ms.max(ms);
        self.pack_ms += p.pack_ms;
        self.last_pack_ms = p.pack_ms;
        Ok(p)
    }
}

impl Packer {
    /// An empty [`Feed`], to move a packet's out of it.
    fn new_feed_placeholder() -> Feed {
        Feed {
            candle: None,
            ease: None,
            vine_fades: VineFades::default(),
            plants: None,
            effects: Default::default(),
            packed_animals: None,
            vine_source: None,
            fine_bloomcrowns: Vec::new(),
            fed_plants: None,
            cover_faces: None,
            style_overflow: 0,
            wet: false,
            light_pending: false,
        }
    }
}

impl<T: SinkTarget> VoxelGpuSink<T> {
    /// Whether the free camera's core has meshes the pack's meshes bring up.
    pub(super) fn core_has_meshes(&self) -> bool {
        self.core.as_ref().is_some_and(|(c, _)| c.has_meshes())
    }

    /// RF-SWITCH 4a: whether the pack's meshes wait for the core: it has meshes, or (the
    /// render feed) it exists and takes its first meshes whole from the pack.
    pub(super) fn pack_meshes(&self) -> bool {
        self.core_has_meshes() || (self.feeds() && self.core.is_some())
    }

    /// This frame's share of the meshes waiting ([`PendingMeshes::batch`]); `staging`: the
    /// core is still staging an install (nothing more until it is in). `None` for a sink
    /// packing for itself; whole meshes are asked for as soon as they are owed ([`Split::ask_owed`]).
    pub(super) fn take_mesh_batch(&mut self, staging: bool) -> Option<MeshBatch> {
        let p = self.renderer.params();
        let s = self.split.as_mut()?;
        s.ask_owed();
        let budget = s.install_budget.unwrap_or(INSTALL_QUADS);
        Some(s.meshes.batch(budget, (p.width, p.height, p.depth), staging))
    }

    /// RB-UNTANGLE-3 (Astra P1.1): mesh work still owed the free camera's core (meshes
    /// waiting, or an install going in over frames): its frames keep coming until it is done.
    /// RB-UNTANGLE-4: and the version the free camera holds back for them: the held pack, or
    /// texels gone ahead of the meshes (not while whole meshes are owed: the pack's answer
    /// brings frames again, [`Self::put_whole`] or the packet carrying them).
    pub(super) fn mesh_work_pending(&self) -> bool {
        let Some(s) = self.split.as_ref() else { return false };
        let core = self.core.as_ref().is_some_and(|(c, _)| c.has_meshes());
        s.meshes.pending()
            || self.core.as_ref().is_some_and(|(c, _)| c.mesh_staging())
            || (core && !s.meshes.owed && (s.texels_ahead || (s.free_live && self.renderer.waiting_carried().is_some())))
    }

    /// RB-UNTANGLE-4: **whether the presenter may adopt the next packet now.** The renderer
    /// must have a staging buffer and no whole volume going up in slices. While the free
    /// camera draws a core with meshes, one version is pending at a time: a packet waits
    /// (the pack absorbs newer ones) until the version before it is flipped whole (its texels
    /// up, its meshes and classes staged and shown), unless whole meshes are owed (the packet
    /// may be the one carrying them; nothing is held then).
    pub(super) fn may_adopt(&self) -> bool {
        if !self.renderer.can_stage() {
            return false;
        }
        let Some(s) = self.split.as_ref() else { return true };
        if !s.free_live || !self.core_has_meshes() || s.meshes.owed {
            return true;
        }
        !(self.renderer.waiting_carried().is_some() || s.meshes.pending() || s.texels_ahead || self.core.as_ref().is_some_and(|(c, _)| c.mesh_staging()))
    }

    /// RB-UNTANGLE-4: the free camera draws (`true`) or the fixed view does (the presenter's
    /// pass, for the next adoption).
    pub(super) fn set_free_live(&mut self, on: bool) {
        if let Some(s) = self.split.as_mut() {
            s.free_live = on;
        }
    }

    /// RB-UNTANGLE-4: a fixed-view frame was recorded: texels it carried up while mesh work
    /// is still waiting leave the core's meshes behind the volume.
    pub(super) fn after_fixed_frame(&mut self) {
        let behind = self.renderer.waiting_carried().is_none() && self.mesh_work_pending_raw();
        if let Some(s) = self.split.as_mut()
            && behind
        {
            s.texels_ahead = true;
        }
    }

    /// Mesh work of adopted packets not yet shown: waiting, staged or owed.
    fn mesh_work_pending_raw(&self) -> bool {
        self.core_has_meshes()
            && (self.split.as_ref().is_some_and(|s| s.meshes.pending() || s.meshes.owed) || self.core.as_ref().is_some_and(|(c, _)| c.mesh_staging()))
    }

    /// RB-UNTANGLE-3 (Astra P1.2): whole meshes the pack made with no packet, as of the packet
    /// last adopted ([`Handover::take_whole`]).
    pub(super) fn put_whole(&mut self, w: Box<WholeMeshes>) {
        let core_meshes = self.pack_meshes();
        if let Some(s) = self.split.as_mut() {
            s.meshes.merge(&CoreShape::Nothing, Some(w), Vec::new(), core_meshes);
            s.ask_owed();
        }
    }

}

#[cfg(test)]
impl Prepared {
    /// A packet of world `generation` carrying `voxels` as `carried` says, and nothing else.
    pub(super) fn bare(generation: u64, voxels: Vec<VoxelTexel>, carried: Carried) -> Prepared {
        Prepared {
            generation,
            seq: 0,
            base: 0,
            tick: 0,
            absorbed: 0,
            keys: [0; SLOW_PLANES],
            voxels,
            stage: Vec::new(),
            freed: Vec::new(),
            carried,
            shape: CoreShape::Nothing,
            after_whole: Vec::new(),
            meshes: Vec::new(),
            whole: None,
            planes: Default::default(),
            notes: Vec::new(),
            styles: Vec::new(),
            emit_curves: [0; cubarium_gpu::voxel::MAX_STYLES],
            styles_key: 0,
            poses: PoseTable::EMPTY,
            plant_list: None,
            figure_put: None,
            figure_push: None,
            fresh_sky: false,
            restore_sky: false,
            sunvis: None,
            weather: (0.0, 0.0),
            fog_floor: None,
            set_weather: None,
            core_terrain: CoreTerrain::Nothing,
            feed: Packer::new_feed_placeholder(),
            lists: None,
            pack_ms: 0.0,
        }
    }

    /// The packet's texels, for checks.
    pub(super) fn voxels(&self) -> &[VoxelTexel] {
        &self.voxels
    }

    /// Its prepared meshes, for checks.
    pub(super) fn meshes(&self) -> &[([u32; 3], ChunkMesh)] {
        &self.meshes
    }

    pub(super) fn set_shape(&mut self, shape: CoreShape, meshes: Vec<([u32; 3], ChunkMesh)>) {
        self.shape = shape;
        self.meshes = meshes;
    }

    pub(super) fn set_whole(&mut self, whole: WholeMeshes) {
        self.whole = Some(Box::new(whole));
    }

    pub(super) fn whole(&self) -> Option<&WholeMeshes> {
        self.whole.as_deref()
    }

    pub(super) fn set_notes(&mut self, n: usize) {
        self.notes = (0..n).map(|k| (PLANE_ROOF, k as u64, k as u64 + 1, Vec::new())).collect();
    }

    pub(super) fn notes(&self) -> usize {
        self.notes.len()
    }

    pub(super) fn set_plane(&mut self, i: usize, bytes: Vec<u8>) {
        self.planes[i] = Some(bytes);
    }

    pub(super) fn plane(&self, i: usize) -> Option<&[u8]> {
        self.planes[i].as_deref()
    }
}

/// The hand-over's mechanism on explicit packets (CPU).
#[cfg(test)]
#[path = "prepared_tests.rs"]
mod prepared_tests;
