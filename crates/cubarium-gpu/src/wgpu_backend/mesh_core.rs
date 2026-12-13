//! MESH-BAKEOFF (Wrysk, 2026-10-20): the free camera's picture from chunk meshes instead of
//! rays, originally for a bake-off and now the render core's mesh primary
//! ([`super::render_core::Primary::Mesh`]). It reads the same world inputs and core bricks.
//!
//! - **Meshes** ([`mesher`]): greedy-merged faces per 16^3 chunk, all six sides, the ring
//!   wrapped in x (and z on a torus), built on the CPU from the upload cells when supplied,
//!   otherwise from the voxel volume read back once. Class changes remesh the affected chunks
//!   and their boundary neighbours; water and colour alone do not. One vertex pool
//!   (Float32x3 positions, and a face index a vertex beside them), one shared u16 quad index pattern, one slot a
//!   chunk: a per-chunk BLAS for the ray-tracing follow-on is a slot over that index buffer.
//! - **Raster** (`shaders/mesh_raster.wgsl`): the visible chunk columns of each ring lap
//!   (frustum-culled on the CPU) in one multi-draw-indirect a lap, 1, 4 or 8 samples a
//!   pixel, each sample storing the face texel it met.
//! - **Shade** (`shaders/mesh_shade.wgsl`, compute): every distinct texel of a pixel's
//!   samples shaded once with the core's own functions (sun march, AO, sky light, edge rules,
//!   grain, haze), averaged by coverage into the final colour; the texel most samples met
//!   fills the core's other outputs (centre colour, view depth, surface, motion).
//! - **Slicer**: faces of cells at or above the visible top are dropped in the fragment
//!   shader, and the cut tops are a mesh of their own, rebuilt when the level changes.
//!
//! MESH-GLYPHS: the core's stamped plant and animal cells are meshed too (their faces after
//! each chunk's terrain quads), and drawn by a raster pipeline of their own whose fragment
//! keeps a sample only where the glyph is opaque (`rcGlyphOpaque`), so they draw as the ray
//! core's walk draws them. The meshes come from the CPU-side cells the volume is uploaded
//! from ([`MeshCore::with_cells`], [`MeshCore::sync`], [`MeshCore::sync_bricks`]): no GPU
//! read-back on the edit path (the read-back stays for a core given no cells). Each chunk
//! lists its stamped cells and its sun stoppers ([`MeshCore::chunk_cells`]), for RTX-APP's
//! stop geometry.
#![forbid(unsafe_code)]

pub mod mesher;
#[cfg(feature = "rtx")]
pub mod rtx;
pub mod water;
mod list_probe;
use super::job_room;
// MESH-EXTRA-2D-TESTS: msDispatchGrow's laws (rows of 4096, the old 1-D grid below one).
#[cfg(test)]
mod list_grow_tests;
// VRAM-TESTS: the job room's rule, checked independently.
#[cfg(test)]
mod job_room_independent;

use std::collections::HashMap;
use std::time::Instant;

use anyhow::{Context, Result, ensure};

use super::Gpu;
use super::render_core::{CoreLook, CoreView, EdgeRules, Mat4, TileBox};
use super::shader::Specialization;
use super::render_core::core_modules::CoreShader;
use super::voxel::VoxelRenderer;
use mesher::{CHUNK, ChunkMesh, Solid};
use super::render_core::skycut::SkyCut;
use super::render_core::life::raster_sun::Frame as SunFrame;

/// Quads a draw can hold: the shared index pattern is u16.
const MAX_QUADS: u32 = 16384;
const LAP_STRIDE: u64 = 256;
/// Ring laps drawn, either side of the first.
const LAPS: i32 = 16;
/// The core's camera block (`rcore.wgsl`'s CoreCam), one size for both primaries.
use super::render_core::CAM_BYTES;
/// Visibility buffer format (64 bits/sample on both ring and torus; TORUS-VIS packs the 12-bit
/// torus lap slot into `v.w[8..15]` and `cell[28..31]` along with 10+8+10-bit cell coords).
const VIS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Uint;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// TORUS-VIS: a torus's visibility cell packs x, y and z in 10, 8 and 10 bits (the ring's keeps
/// 12/9/11), so a torus world is at most 1024 x 256 x 1024 cells; a bigger one is refused here
/// rather than drawn with wrapped cells.
fn ensure_torus_fits(p: &crate::voxel::VoxelParams) -> Result<()> {
    ensure!(
        !p.wrap_z || (p.width <= 1024 && p.height <= 256 && p.depth <= 1024),
        "a torus world's visibility packs its cells in 10/8/10 bits: at most 1024 x 256 x 1024 cells, not {} x {} x {}",
        p.width, p.height, p.depth
    );
    Ok(())
}

/// Whether a mesh frame can draw `samples` samples a pixel, given what the adapter offers
/// (`supported(format, samples)`; [`samples_supported`] asks the adapter): 1, 4 or 8, and
/// past 1 the visibility and depth formats must both multisample at that count. Only the
/// count asked for is checked (ASTRA D1): Mesh{4} draws where 4x is offered and 8x is not.
pub fn check_samples(samples: u32, supported: impl Fn(wgpu::TextureFormat, u32) -> bool) -> Result<()> {
    ensure!(matches!(samples, 1 | 4 | 8), "the mesh primary draws 1, 4 or 8 samples, not {samples}");
    if samples > 1 {
        for f in [VIS, DEPTH] {
            ensure!(supported(f, samples), "the mesh primary at {samples}x needs {samples}x multisampling of {f:?}, which this adapter does not offer; ask for a count it does (1x always draws)");
        }
    }
    Ok(())
}

/// [`check_samples`] against `gpu`'s adapter.
pub fn samples_supported(gpu: &Gpu, samples: u32) -> Result<()> {
    check_samples(samples, |f, n| gpu.adapter.get_texture_format_features(f).flags.sample_count_supported(n))
}

/// [`check_samples`] against `offer` (bit n set: n samples offered for both formats), or
/// against `gpu`'s adapter when `None`: the record path's seam for the adapter's facts
/// ([`super::render_core::RenderCore::set_sample_offer`]).
pub(crate) fn samples_offered(gpu: &Gpu, samples: u32, offer: Option<u32>) -> Result<()> {
    match offer {
        None => samples_supported(gpu, samples),
        Some(mask) => check_samples(samples, |_, n| n < 32 && mask & (1 << n) != 0),
    }
}
const RASTER: &str = include_str!("../../shaders/mesh_raster.wgsl");
/// Where the stamped cells' fragment starts in [`RASTER`] (the terrain's module stops there).
const GLYPH_PASS: &str = "// GLYPH_PASS";
/// The raster's camera block: view-projection, info, opts.
const RASTER_CAM_BYTES: u64 = 112;
const SHADE: &str = include_str!("../../shaders/mesh_shade.wgsl");
const POST: &str = include_str!("../../shaders/rcore_post.wgsl");

#[derive(Clone, Copy, Debug, Default)]
struct Slot {
    /// First vertex in the pool.
    base: u32,
    /// Quads the slot holds.
    cap: u32,
    /// The terrain's quads, from `base`; then the stamped cells' (MESH-GLYPHS).
    quads: u32,
    glyphs: u32,
    /// A hash of the terrain's quads (RTX-APP: a chunk's terrain BLAS is rebuilt only when
    /// they change, not when only its stamped cells did).
    terrain: u64,
}

/// A hash of a chunk mesh's terrain quads ([`Slot::terrain`]).
fn terrain_hash(m: &ChunkMesh) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ m.terrain_quads() as u64;
    for p in &m.positions[..m.terrain_quads() * 4] {
        for v in p {
            h = (h ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// GPU time of each pass, ms, and what was drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshTimes {
    pub raster: f64,
    /// Every pixel's main texel.
    pub shade: f64,
    /// The listed pixels' other texels, and the motion output.
    pub extra: f64,
    /// Pixels whose samples met more than one terrain texel.
    pub listed: u32,
    pub resolve: f64,
    /// Indirect draws issued (all laps), quads in them, and the CPU time of the culling.
    pub draws: u32,
    pub quads: u64,
    pub cull_ms: f64,
}

impl MeshTimes {
    /// Everything but the readback resolve, as `CoreTimes::core`.
    pub fn total(&self) -> f64 {
        self.raster + self.shade + self.extra
    }
}

/// What the meshes hold.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshStats {
    pub chunks: usize,
    pub nonempty: usize,
    pub quads: u64,
    /// The stamped cells' quads (MESH-GLYPHS), beside `quads` (the terrain's), and cells.
    pub glyph_quads: u64,
    pub glyph_cells: u64,
    /// Bytes of vertices in use, and the pool's size.
    pub vertex_bytes: u64,
    pub pool_bytes: u64,
    pub index_bytes: u64,
    /// The CPU copy of which cells are terrain.
    pub cpu_bytes: u64,
}

/// One remesh: chunks meshed, quads written, CPU time to mesh and to upload (write and wait).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Remesh {
    pub chunks: usize,
    pub quads: u64,
    pub mesh_ms: f64,
    pub upload_ms: f64,
    /// Chunks that outgrew their slot and moved to the pool's end.
    pub moved: usize,
}

/// RB-UNTANGLE: **the meshing done off the presenter.** The pack thread keeps its own copy
/// of the cells' classes ([`Solid`]) beside the cells it composes, and meshes the chunks a
/// class change reaches as it prepares a world packet; the presenter writes the meshes it is
/// handed ([`super::render_core::RenderCore::install_meshes`]) and keeps drawing the old
/// version until its texels, classes and meshes can flip together. The meshes are those [`MeshCore::sync`] would make from the same cells: the same classes,
/// meshed by the same [`mesher::mesh_chunk`].
#[derive(Clone)]
pub struct MeshPrep {
    solid: Solid,
    /// RF-SWITCH 4a: the chunk meshes carry their classes ([`ChunkMesh::classes`]): classes
    /// given ([`Self::from_classes`]), which no receiver can work out from texels.
    carry: bool,
}

impl MeshPrep {
    /// Classes of `cells` (texture order, one texel a cell) of a `dims` world.
    pub fn new(dims: [u32; 3], wrap_z: bool, cells: &[[u8; 4]]) -> MeshPrep {
        MeshPrep { solid: Solid::from_cells(dims, cells).with_wrap_z(wrap_z), carry: false }
    }

    /// RENDER-FEED: classes given directly (texture order, one a cell: the encoder's, from
    /// material and marks), not classed from texels.
    pub fn from_classes(dims: [u32; 3], wrap_z: bool, classes: Vec<u8>) -> MeshPrep {
        let mut solid = Solid::new(dims).with_wrap_z(wrap_z);
        solid.set_all(classes);
        MeshPrep { solid, carry: true }
    }

    /// RENDER-FEED: every class given afresh, and the chunks whose meshes that changes
    /// meshed (as [`Self::reload_all`]).
    pub fn set_all_classes(&mut self, classes: Vec<u8>) -> Vec<([u32; 3], ChunkMesh)> {
        let chunks = self.solid.set_all(classes);
        self.carried(self.mesh_chunks(&chunks))
    }

    /// RENDER-FEED: the classes of `cells` (texture-order indices) set to `class` of each,
    /// and the chunks whose meshes that changes meshed (as [`Self::update`]).
    pub fn update_cells(&mut self, cells: &[u32], class: impl Fn(u32) -> u8) -> Vec<([u32; 3], ChunkMesh)> {
        let chunks = self.solid.set_cells(cells, class);
        self.carried(self.mesh_chunks(&chunks))
    }

    /// RF-SWITCH 4a: each mesh with its chunk's classes, when they are given ones.
    fn carried(&self, mut meshes: Vec<([u32; 3], ChunkMesh)>) -> Vec<([u32; 3], ChunkMesh)> {
        if self.carry {
            for (c, m) in &mut meshes {
                m.classes = Some(self.solid.chunk_classes(*c));
            }
        }
        meshes
    }

    /// The classes held.
    pub fn solid(&self) -> &Solid {
        &self.solid
    }

    /// The world's size.
    pub fn dims(&self) -> [u32; 3] {
        self.solid.dims()
    }

    /// Whether the classes are those of a torus.
    pub fn wrap_z(&self) -> bool {
        self.solid.wrap_z()
    }

    /// Class `boxes` (origin, extent; as [`Solid::reload`]) afresh from `cells` and mesh every
    /// chunk whose mesh that can change, over the threads available: `(chunk, mesh)`, chunk
    /// order. Nothing when no class changed.
    pub fn update(&mut self, cells: &[[u8; 4]], boxes: &[([u32; 3], [u32; 3])]) -> Vec<([u32; 3], ChunkMesh)> {
        if boxes.is_empty() {
            return Vec::new();
        }
        let chunks = self.solid.reload(cells, Some(boxes));
        self.mesh_chunks(&chunks)
    }

    /// RB-UNTANGLE-2: every class afresh from `cells` (a full pack), in place (no second
    /// class copy while the new one is made). RB-UNTANGLE-3: and the chunks whose meshes
    /// that changes meshed, as [`Self::update`] (nothing when no class moved: a full pack of
    /// water or colour alone makes no mesh work).
    pub fn reload_all(&mut self, cells: &[[u8; 4]]) -> Vec<([u32; 3], ChunkMesh)> {
        let chunks = self.solid.reload(cells, None);
        self.mesh_chunks(&chunks)
    }

    /// RB-UNTANGLE-2: **the whole world's meshes, made here**: a copy of the classes and every
    /// chunk's mesh, for a mesh primary to take whole ([`MeshCore::install_whole`]) instead
    /// of classing and meshing the world itself (a full pack, or meshes it had to drop).
    pub fn whole(&self) -> WholeMeshes {
        let c = self.solid.chunk_dims();
        let mut chunks = Vec::with_capacity((c[0] * c[1] * c[2]) as usize);
        for z in 0..c[2] {
            for x in 0..c[0] {
                for y in 0..c[1] {
                    chunks.push([x, y, z]);
                }
            }
        }
        WholeMeshes { classes: self.solid.clone(), meshes: self.mesh_chunks(&chunks) }
    }

    /// `chunks` meshed over the threads available, in order.
    fn mesh_chunks(&self, chunks: &[[u32; 3]]) -> Vec<([u32; 3], ChunkMesh)> {
        let solid = &self.solid;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
        if chunks.len() < 8 || threads == 1 {
            return chunks.iter().map(|&c| (c, mesher::mesh_chunk(solid, c))).collect();
        }
        let per = chunks.len().div_ceil(threads);
        std::thread::scope(|s| {
            let jobs: Vec<_> = chunks
                .chunks(per)
                .map(|part| s.spawn(move || part.iter().map(|&c| (c, mesher::mesh_chunk(solid, c))).collect::<Vec<_>>()))
                .collect();
            jobs.into_iter().flat_map(|j| j.join().expect("pack mesher thread")).collect()
        })
    }

    /// The classes, for checks.
    pub fn classes(&self) -> &Solid {
        &self.solid
    }
}

/// RB-UNTANGLE-2: a whole world's classes and every chunk's mesh, made off the presenter
/// ([`MeshPrep::whole`]).
pub struct WholeMeshes {
    pub classes: Solid,
    pub meshes: Vec<([u32; 3], ChunkMesh)>,
}

impl WholeMeshes {
    /// Every quad of every chunk.
    pub fn quads(&self) -> u64 {
        self.meshes.iter().map(|(_, m)| m.quads() as u64).sum()
    }
}

/// RB-UNTANGLE-3: **meshes going in over several frames, shown at once** ([`MeshCore::stage`]):
/// a whole world's (a pool of its own, swapped in when every mesh is written), or one group
/// of chunk meshes too big for a frame (written to fresh room in the pool, the chunks' slots
/// switched over when the last is written). Until then the old meshes draw.
pub enum MeshStage {
    Whole(WholeMeshes),
    Group(Vec<([u32; 3], ChunkMesh)>),
}

/// RB-UNTANGLE-3: one frame's step of a staged install ([`MeshCore::step_staged`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct StagedStep {
    /// Quads written this frame.
    pub quads: u64,
    /// Every mesh written and the install shown this frame: what it installed.
    pub shown: Option<Remesh>,
    /// The pool has no room for the group (past the device's buffer limit): nothing of it is
    /// shown; whole meshes (a pool laid out afresh) are the way on.
    pub no_room: bool,
}

/// RB-UNTANGLE-4: a whole world's pool written for the next version (its classes, slots and
/// stamped cells beside it): it replaces the live pool at the flip.
struct WholePool {
    classes: Solid,
    positions: wgpu::Buffer,
    faces: wgpu::Buffer,
    capacity: u32,
    used: u32,
    free: Vec<(u32, u32)>,
    slots: Vec<Slot>,
    cells: Vec<(Vec<u32>, Vec<u32>)>,
}

/// RB-UNTANGLE-4: **the next version's classes and meshes, staged** ([`MeshCore::flip_pending`]):
/// meshes still to write; those written (a whole world's own pool, or fresh room in the live
/// pool that no slot names yet); the classes worked out for cell boxes. Nothing of it is drawn
/// or read (the slice caps included) until the flip makes all of it the core's at once.
#[derive(Default)]
struct Pending {
    whole: Option<WholePool>,
    queue: std::collections::VecDeque<(usize, ChunkMesh)>,
    written: Vec<(usize, Slot, (Vec<u32>, Vec<u32>))>,
    classes: Vec<(([u32; 3], [u32; 3]), Vec<u8>)>,
    quads: u64,
    chunks: usize,
}

/// RB-UNTANGLE-2: the most quads a frame installs of prepared chunk meshes
/// ([`MeshCore::install_prepared`]); the rest wait for the next frame while the old meshes
/// draw. 2^18 quads are 16 MiB of vertex writes.
pub const INSTALL_QUADS: u64 = 1 << 18;

struct Image {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

struct Targets {
    size: (u32, u32),
    samples: u32,
    vis: Image,
    depth: Image,
    colour: Image,
    final_: Image,
    depth_out: Image,
    surface: Image,
    motion: Image,
    srgb: Image,
    out_group: wgpu::BindGroup,
    extra_group: wgpu::BindGroup,
    list: wgpu::Buffer,
    jobs: ExtraJobs,
    motion_group: wgpu::BindGroup,
    resolve_group: wgpu::BindGroup,
}

/// The mesh's own images and groups over the render core's targets ([`MeshCore::record_into`]).
struct Attached {
    size: (u32, u32),
    samples: u32,
    /// The core targets' generation these groups bind ([`CoreTargets::generation`]).
    generation: u64,
    /// Bumped at every attach: the layers that bind these images key on it.
    epoch: u64,
    vis: Image,
    depth: Image,
    list: wgpu::Buffer,
    keys: wgpu::Buffer,
    jobs: ExtraJobs,
    out_group: wgpu::BindGroup,
    extra_group: wgpu::BindGroup,
    /// VRAM: `None` while the core draws no motion ([`CoreTargets::motion`]).
    motion_group: Option<wgpu::BindGroup>,
}

/// FAR-512: the split extra pass's jobs (`mesh_shade.wgsl` `extraPlan` / `extraJob`): the
/// head (the job pass's indirect arguments and the count) and the jobs (then their colours and
/// classes) in one buffer, and each listed pixel's first job. Room for 1.5 jobs a pixel (a
/// pixel whose jobs find none shades them in `extra`, as before); VRAM: in the core's targets,
/// as many as the frames ask for ([`job_room`]).
struct ExtraJobs {
    jobs: wgpu::Buffer,
    /// The jobs `jobs` has room for.
    room: u64,
    base: wgpu::Buffer,
    /// WATER-FAR: the floors under the water the extra pass lends the water layer
    /// (`msFloors`: the counters' count, then each entry's samples' colours; WATER-FAR-2: room
    /// for every pixel, a listed pixel's entry its place in the list, so none runs out:
    /// 16 B x samples x pixels, 133 MB at 1080p and 531 MB at 4K on 4 samples) and each
    /// pixel's entry (`msFloorAt`).
    pub(crate) floors: wgpu::Buffer,
    pub(crate) floor_at: wgpu::Buffer,
    /// The head copied out for the job pass's indirect arguments (a dispatch may not read
    /// its arguments from a buffer it writes).
    args: wgpu::Buffer,
}

/// WATER-FAR-2: the floors buffer's bytes, room for every pixel's samples (a listed pixel's
/// entry is its place in the list), within a binding of `limit` bytes. On a device whose limit
/// is smaller, a frame whose listed pixels' samples pass the room lends none (WATER-FAR-3:
/// the shade lists them, the extra pass shades their floors; nothing hangs on the threads'
/// order). Every device asks for the adapter's limits (`wgpu_backend.rs` `open_instance`).
fn floor_bytes(px: u64, samples: u32, limit: u64) -> u64 {
    let want = 16 + 16 * u64::from(samples) * px.max(16);
    want.min(limit / 16 * 16).max(16 + 16 * u64::from(samples))
}

/// The floors buffer's most bytes: the device's storage binding and buffer limits, and
/// `room_cap` (0: none; a diagnostic's smaller room, [`MeshCore::set_floor_room_cap`]).
fn floor_limit(gpu: &Gpu, room_cap: u64) -> u64 {
    let l = gpu.device.limits();
    let device = u64::from(l.max_storage_buffer_binding_size).min(l.max_buffer_size);
    if room_cap == 0 { device } else { device.min(room_cap) }
}

fn floor_storage_bytes(px: u64, samples: u32, limit: u64, traced_water: bool) -> (u64, u64) {
    if traced_water { (floor_bytes(px, samples, limit), 4 * px.max(1)) } else { (32, 4) }
}

/// One sample can only list vine blockers (pixel index and depth). With
/// multiple samples a listed pixel also has a two-word shared-light stash.
fn extra_list_bytes(px: u64, samples: u32) -> u64 {
    16 + px * if samples == 1 { 8 } else { 12 }
}

/// The jobs' buffer: their head and room for `room` jobs.
fn job_buffer(gpu: &Gpu, room: u64) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("mesh extra jobs"),
        size: 16 + 16 * room,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn extra_jobs(gpu: &Gpu, size: (u32, u32), samples: u32, room_cap: u64, traced_water: bool, room: u64) -> ExtraJobs {
    let px = u64::from(size.0) * u64::from(size.1);
    let (floors, floor_at) = floor_storage_bytes(px, samples, floor_limit(gpu, room_cap), traced_water);
    // The compact vine pass reads its requests from the list itself.
    // A single sample cannot have another texel to shade. Keep valid
    // bindings for the common layout, even after a multisampled frame.
    let (room, bases) = if samples == 1 { (1, 1) } else { (room, px.max(1)) };
    let buffer = |label: &str, bytes: u64, extra: wgpu::BufferUsages| {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | extra,
            mapped_at_creation: false,
        })
    };
    ExtraJobs {
        jobs: job_buffer(gpu, room),
        room,
        base: buffer("mesh extra job bases", 4 * bases, wgpu::BufferUsages::COPY_DST),
        floors: buffer("mesh floors under water", floors, wgpu::BufferUsages::COPY_DST),
        floor_at: buffer("mesh floor entries", floor_at, wgpu::BufferUsages::COPY_DST),
        args: gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh extra job arguments"),
            size: 16,
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
    }
}

impl ExtraJobs {
    fn bindings(&self) -> [(u32, wgpu::BindingResource<'_>); 4] {
        [
            (15, self.jobs.as_entire_binding()),
            (18, self.base.as_entire_binding()),
            (19, self.floors.as_entire_binding()),
            (37, self.floor_at.as_entire_binding()),
        ]
    }
}

/// The shade passes' entry points, by kind: every pixel's main texel, the extra pass, and
/// FAR-512's split of it (its plan and its jobs).
pub(crate) const SHADE_ENTRIES: [&str; SHADE_KINDS] = ["shade", "extra", "extraPlan", "extraJob", "shadeOne", "shadeMix"];
/// The shade passes' entry points: `shade`, the extra pass's three, ONE-LIGHT's `shadeOne` and
/// ONE-LIGHT-4's `shadeMix` (its shadow-edge exchange).
pub(crate) const SHADE_KINDS: usize = 6;
/// `shadeOne`'s kind: a shade-group pass, not an extra one.
const SHADE_ONE: usize = 4;
/// `shadeMix`'s kind: a shade-group pass after `shadeOne`.
const SHADE_MIX: usize = 5;
/// The passes replaced together for hardware lighting. Kind 2 (`extraPlan`)
/// only lists texels, so it always uses the ordinary pipeline without a TLAS.
const LIGHTING_KINDS: [usize; SHADE_KINDS - 1] = [0, 1, 3, SHADE_ONE, SHADE_MIX];

/// Whether shade kind `kind` is one of the extra pass's (its group, not the shade outputs').
pub(super) fn extra_kind(kind: usize) -> bool {
    (1..SHADE_ONE).contains(&kind)
}

/// ONE-LIGHT-4: `shadeOne`'s exchange inputs for `shadeMix`, eight words a pixel
/// (`mesh_shade.wgsl` `msMix`); none to keep at one sample (no one light there).
fn mix_bytes(size: (u32, u32), samples: u32) -> u64 {
    if samples > 1 { 32 * u64::from(size.0) * u64::from(size.1) } else { 32 }
}

/// A frame's draws, made ready ([`MeshCore::prepare`]).
struct Prepared {
    glyphs: bool,
    draws: u32,
    quads: u64,
    cull_ms: f64,
    ccw: bool,
    sliced: bool,
}

/// The images and groups one frame's passes draw into.
struct Groups<'a> {
    vis: &'a wgpu::TextureView,
    depth: &'a wgpu::TextureView,
    out_group: &'a wgpu::BindGroup,
    extra_group: &'a wgpu::BindGroup,
    /// VRAM: the motion pass runs only with a group (the core asked for the motion).
    motion_group: Option<&'a wgpu::BindGroup>,
    list: &'a wgpu::Buffer,
    jobs: &'a ExtraJobs,
}

/// The render core's targets the mesh primary writes (`RenderCore`'s images, MESH-PRIMARY):
/// the centre colour, view depth, surface (with the water pass's wet flag), motion, and the
/// antialiased final colour.
pub struct CoreTargets<'a> {
    pub centre: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub surface: &'a wgpu::TextureView,
    /// VRAM: `None` while nothing asks for the motion: its pass does not run.
    pub motion: Option<&'a wgpu::TextureView>,
    pub final_: &'a wgpu::TextureView,
    /// Which allocation of the core's targets these are (it grows each time they are made
    /// anew): the mesh rebinds whenever it differs from what it last bound, however many
    /// frames it sat out (ASTRA D2).
    pub generation: u64,
}

/// RC-LOD (`design/render-architecture-2026-10-20.md` §1.5): the far-zoom cap on the extra
/// shade pass. Where a face texel spans fewer than `under_px` pixels at a pixel's main texel,
/// the pixel shades at most `texels` distinct texels (those with the most samples, its main
/// texel first); its other samples take the colour of the nearest texel shaded or reused on
/// the same face plane. Texels a neighbouring pixel shaded as its main texel are reused as
/// before and cost nothing. `texels` 0 is no cap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadeCap {
    pub texels: u32,
    pub under_px: f32,
    /// Where no texel on the same face plane is coloured, take the nearest coloured texel of
    /// another face instead of shading (a hard cap; off shades it).
    pub any_face: bool,
    /// The plant pass's LOD: where a plant cell's face texels span fewer than this many
    /// pixels, the cell is shaded as one box, one texel a face (the texel its first sample in
    /// the pixel met), instead of each texel its samples met. 0 is off.
    pub plants_under_px: f32,
    /// LOD-EDGES: a capped sample borrows only a texel of its own class (material, today's
    /// edge bands, whether the sun reached it), else it is shaded: far zoom neither thins nor
    /// smears an edge line or a shadow's edge. Off borrows from any coloured texel (RC-LOD).
    pub classes: bool,
}

impl ShadeCap {
    /// Reference render height (1080p) at which `under_px` and `plants_under_px` are tuned.
    pub const REF_HEIGHT: u32 = 1080;

    /// No cap: every distinct texel shaded (MESH-PRIMARY's picture).
    pub const OFF: Self = Self { texels: 0, under_px: 0.0, any_face: false, plants_under_px: 0.0, classes: false };

    /// CAP-4K: scale `under_px` and `plants_under_px` from 1080p reference pixels to a render
    /// target `height` pixels tall (`height / 1080`), so 1080p is unchanged and 4K uses 2×.
    pub fn for_height(self, height: u32) -> Self {
        let scale = height as f32 / Self::REF_HEIGHT as f32;
        Self {
            under_px: self.under_px * scale,
            plants_under_px: self.plants_under_px * scale,
            ..self
        }
    }

    /// The extra pass's `msCap`: `w` holds the class bit (1) and FIX-R4's `recast` bit (2,
    /// [`MeshCore::set_recast_probes`]) and the reference grouping bit (4).
    fn immediates(self, recast: bool, regroup: bool) -> [f32; 4] {
        let w = u8::from(self.classes) | (u8::from(recast) << 1) | (u8::from(regroup) << 2);
        [self.texels as f32, self.under_px, f32::from(u8::from(self.any_face)), f32::from(w)]
    }
}

impl Default for ShadeCap {
    /// Three texels where a texel is under one pixel, a fourth from the nearest coloured
    /// texel; the plants' one box off. RC-LOD's measure (1080p, life, water and sky on, against
    /// uncapped): mean 0.06/255, p99 1 at e-far and 0.10, p99 2 at 512^2 far. §1.5's two
    /// texels give p99 5 at 512^2 far (terrain alone), and the plants' one box under one pixel
    /// p99 8 there: both past its bound (mean 0.5, p99 4). Borrowing by class (LOD-EDGES)
    /// keeps that bound on edge-dense far terrain too.
    fn default() -> Self {
        Self { texels: 3, under_px: 1.0, any_face: true, plants_under_px: 0.0, classes: true }
    }
}

/// The extra pass's immediate block (`msCap`).
pub(crate) const CAP_IMMEDIATES: u32 = 32;

/// A pixel footprint in face texels is affine in axial depth (constant for parallel rays).
/// From one texel per pixel down to `full_px` (a texel's size in pixels: one light there and
/// under it), ease between the looks: the shaders' footprint is 0 at one texel per pixel and
/// 1 at `1 / full_px` texels per pixel (`full_px` 0.8: one more MSAA sample's share at 4x).
pub(super) fn one_light_band(view: &CoreView, s: u32, samples: u32, under_px: f32, full_px: f32) -> [f32; 2] {
    if under_px <= 0.0 || samples <= 1 || !(full_px > 0.0) { return [0.0; 2]; }
    let norm = |a: [f32; 3]| a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let axial: f32 = view.rays.dir.iter().zip(view.forward).map(|(a, b)| a * b).sum();
    // Footprint units a texel per pixel past one: 1 / (1 / full - 1), to five decimals (so
    // 0.8, not exact in binary, is exactly 4); 1 px is a step.
    let f = f64::from(full_px.min(0.9999));
    let k = ((f / (1.0 - f)) * 1e5).round() as f32 / 1e5;
    let scale = s as f32 * k * under_px.min(1.0);
    [scale * norm(view.rays.dir_y) / axial.abs().max(1e-6),
     scale * norm(view.rays.origin_y) - k]
}

struct Cap {
    top: u32,
    positions: Option<wgpu::Buffer>,
    faces: Option<wgpu::Buffer>,
    /// The terrain's cut tops, then the stamped cells'.
    quads: u32,
    glyphs: u32,
}

/// One frame's draws for a view ([`MeshCore::draws`]).
#[derive(Default, Debug, PartialEq)]
struct Draws {
    laps: Vec<(u32, u32, u32)>,
    glyph_laps: Vec<(u32, u32, u32)>,
    args: Vec<[u32; 5]>,
    quads: u64,
}

/// Add a draw of `quads` quads from vertex `base` to `args`, merged into the last one when it
/// runs on and it was pushed since `first`.
fn push_draw(args: &mut Vec<[u32; 5]>, first: usize, base: u32, quads: u32) {
    if args.len() > first {
        let last = args.last_mut().unwrap();
        let n = last[0] / 6;
        if last[3] + n * 4 == base && n + quads <= MAX_QUADS {
            last[0] += quads * 6;
            return;
        }
    }
    args.push([quads * 6, 1, 0, base, 0]);
}

mod cull;
mod vines;
pub use vines::{SetCounts as VineSetCounts, VineUploadPlan};
#[cfg(test)]
pub(crate) use vines::PATCH_SHADER as VINE_PATCH_SHADER;

pub struct MeshCore {
    pub(super) figure_tiles: wgpu::Buffer,
    /// CPU bounds and draw buffers, reused until the next frame.
    cull: cull::Cull,
    last_cull_ms: f64,
    world: [u32; 3],
    solid: Solid,
    slots: Vec<Slot>,
    /// Each chunk's stamped cells and sun stoppers (MESH-GLYPHS, [`MeshCore::chunk_cells`]).
    cells: Vec<(Vec<u32>, Vec<u32>)>,
    positions: wgpu::Buffer,
    faces: wgpu::Buffer,
    /// Vertices the pool holds, and the first free one.
    capacity: u32,
    used: u32,
    /// Slots a grown chunk left, `(first vertex, quads)`, taken again before the pool's end
    /// (DIG-PATH, Astra's review R3): local growth reuses them instead of running the pool
    /// out into a whole repack. Emptied by a repack.
    free: Vec<(u32, u32)>,
    quad_index: wgpu::Buffer,
    indirect: wgpu::Buffer,
    indirect_cap: u64,
    laps_group: wgpu::BindGroup,
    raster_cam: wgpu::Buffer,
    raster_group: wgpu::BindGroup,
    /// The stamped cells' raster's group 3: the raster camera and the laps.
    glyph_group: wgpu::BindGroup,
    lap_buffer: wgpu::Buffer,
    vines: vines::Vines,
    pipes: MeshPipelines,
    head_read: wgpu::Buffer,
    /// The render core's targets this draws into (MESH-PRIMARY), and the mesh's own beside
    /// them.
    attached: Option<Attached>,
    /// The sample counts taken as offered ([`samples_offered`]; `None`: the adapter's).
    pub(crate) sample_offer: Option<u32>,
    /// Attaches made so far ([`Attached::epoch`]).
    attaches: u64,
    /// The voxel volume the meshes are read from (the renderer's, for the core's dirty list).
    volume: wgpu::Texture,
    cam_buffer: wgpu::Buffer,
    cam_group: wgpu::BindGroup,
    /// RF-VRAM: the bricks `cam_group` binds, and the sky cut's cells' generation it holds
    /// (made again when the first cut makes the cells, [`SkyCut::cells`]).
    cam_bricks: (wgpu::TextureView, wgpu::TextureView),
    sky_cut_gen: u64,
    /// MODELS-SHADOW: the fine sun buffer `cam_group` binds (the core's, [`Self::set_extra`];
    /// an empty one of its own until then).
    extra: wgpu::Buffer,
    /// SKY-CUT: the slicer's sky fan, kept current here when drawn on its own (the core
    /// keeps it current when this draws into the core's targets).
    sky_cut: SkyCut,
    targets: Option<Targets>,
    cap: Option<Cap>,
    /// RB-UNTANGLE-4: the next version's classes and meshes, staged ([`Pending`]).
    pending: Option<Pending>,
    /// MODELS-WORLD: the chunks holding hidden cells were given meshes made without them
    /// ([`MeshCore::set_hidden`] remeshes them).
    hidden_owed: bool,
    /// RC-LOD: the far-zoom cap on the extra pass.
    shade_cap: ShadeCap,
    pub(super) one_light_band: [f32; 2],
    /// ONE-LIGHT-4: a relaxed pixel takes the light of the texel under its centre, not its
    /// face's central texel (`[light] one_light_anchor = "texel"`).
    pub(super) one_light_texel: bool,
    pub(super) probe_vine_surface: bool,
    /// WATER-FAR-3 diagnostics: the floors buffer's room capped at these bytes (0: the
    /// device's), [`MeshCore::set_floor_room_cap`].
    floor_room_cap: u64,
    /// RB-UNTANGLE-5 (checks): the live pool held at this many vertices, as on a device whose
    /// buffer limit it had reached ([`MeshCore::hold_pool_at_limit`]); lifted when the pool is
    /// laid out afresh.
    pool_room_cap: Option<u32>,
    /// Only the traced water consumes the extra pass's lent floors.
    traced_water: bool,
    /// FAR-512: the shade and extra passes' work counters (`mesh_shade.wgsl` `msCount`).
    counts: super::work_count::WorkCounter,
    /// FAR-512: the laps the last frame drew, the terrain's and the stamped cells'.
    pub(crate) last_laps: (u32, u32),
    /// VRAM: the motion passes recorded into the core's targets (none while the core draws no
    /// motion).
    pub(crate) motion_passes: u64,
    /// VRAM: the extra pass's job room in the core's targets, from the jobs frames asked for
    /// (read back as they are submitted), and its least size ([`job_room::FLOOR_JOBS`]; a
    /// test's smaller one).
    job_room: job_room::Room,
    job_counts: job_room::Counts,
    job_floor: u64,
    /// FAR-512: the extra pass split into its plan, its jobs and itself (on by default).
    split_extra: bool,
    /// FIX-R4: a debug switch, the capped extra pass casting a probed texel's sun again in
    /// its full shade, as before (off by default: the shade takes the probe's).
    recast_probes: bool,
    /// Compare the saved group word with grouping by key again in the extra passes.
    pub(super) regroup_samples: bool,
    timing: super::timing::Timing,
    prev_view_proj: Option<Mat4>,
    /// The whole build: read back, mesh, upload (CPU ms), and the meshing alone.
    pub build_ms: f64,
    pub mesh_ms: f64,
    /// RTX-MESH: the chunks remeshed since its last BLAS sync (RTX-APP: kept only while a
    /// [`rtx::MeshRtx`] tracks this core, `rt_track`), and its shade passes.
    #[cfg(feature = "rtx")]
    rt_dirty: Vec<usize>,
    #[cfg(feature = "rtx")]
    rt_track: bool,
    #[cfg(feature = "rtx")]
    rt_shade: Option<rtx::ShadeOverride>,
}

fn entry(binding: u32, ty: wgpu::BindingType, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    }
}
fn texture(sample_type: wgpu::TextureSampleType, multisampled: bool, dim: wgpu::TextureViewDimension) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type,
        view_dimension: dim,
        multisampled,
    }
}
fn storage(format: wgpu::TextureFormat) -> wgpu::BindingType {
    wgpu::BindingType::StorageTexture {
        access: wgpu::StorageTextureAccess::WriteOnly,
        format,
        view_dimension: wgpu::TextureViewDimension::D2,
    }
}
fn uniform(dynamic: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: dynamic,
        min_binding_size: None,
    }
}
fn layout(gpu: &Gpu, label: &str, entries: &[wgpu::BindGroupLayoutEntry]) -> wgpu::BindGroupLayout {
    gpu.device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
}
fn group(gpu: &Gpu, label: &str, layout: &wgpu::BindGroupLayout, resources: &[(u32, wgpu::BindingResource<'_>)]) -> wgpu::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: *binding,
            resource: resource.clone(),
        })
        .collect();
    gpu.bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &entries,
    })
}
fn image(gpu: &Gpu, label: &str, size: (u32, u32), samples: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> Image {
    let texture = gpu.sized_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    Image { texture, view }
}
fn vertex_buffer(gpu: &Gpu, label: &str, bytes: u64) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.max(16),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}
/// RTX-MESH: what the pool's positions and the quad index add on a device that traces rays
/// (the trial's own), so a chunk's BLAS builds from its slot.
fn blas_input(gpu: &Gpu) -> wgpu::BufferUsages {
    #[cfg(feature = "rtx")]
    if gpu.device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
        return wgpu::BufferUsages::BLAS_INPUT;
    }
    let _ = gpu;
    wgpu::BufferUsages::empty()
}
/// The mesh pool's size in vertices for `total` meshed vertices: a quarter spare and room for
/// four chunks' worst growth. R3: its positions (12 bytes a vertex) must fit one buffer of
/// `limit` bytes (the device's `max_buffer_size`) and its count a `u32`; a world that needs
/// more fails cleanly here (also when the arithmetic itself would overflow), not in the
/// allocation.
fn pool_plan(total: u64, limit: u64) -> Result<u32> {
    let capacity = total.checked_add(total / 4).and_then(|c| c.checked_add(4 * u64::from(MAX_QUADS)));
    let bytes = capacity.and_then(|c| c.checked_mul(12));
    match (capacity, bytes) {
        (Some(c), Some(b)) if b <= limit => {
            u32::try_from(c).map_err(|_| anyhow::anyhow!("the mesh pool needs {c} vertices ({total} meshed and a quarter spare), over a u32's count"))
        }
        _ => anyhow::bail!(
            "the mesh pool needs {} bytes of positions ({total} vertices and a quarter spare), over the device's {limit}-byte buffer limit",
            bytes.map_or_else(|| "more than u64::MAX".to_string(), |b| b.to_string())
        ),
    }
}

/// The first freed slot `(base, quads)` in `free` of at least `cap` quads, taken: its base, and
/// the rest of it kept free (an exact fit leaves nothing behind).
fn take_free(free: &mut Vec<(u32, u32)>, cap: u32) -> Option<u32> {
    let k = free.iter().position(|&(_, c)| c >= cap)?;
    let (base, c) = free[k];
    if c > cap {
        free[k] = (base + cap * 4, c - cap);
    } else {
        free.swap_remove(k);
    }
    Some(base)
}

/// A blocking wait on `submission`, counted by [`Gpu::waits`].
fn wait(gpu: &Gpu, submission: wgpu::SubmissionIndex) -> Result<()> {
    gpu.wait(Some(submission), std::time::Duration::from_secs(60))?;
    Ok(())
}
fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

/// Read a box of the `rgba8uint` voxel volume back: its bytes and the bytes a row.
fn read_volume(gpu: &Gpu, texture: &wgpu::Texture, origin: [u32; 3], extent: [u32; 3]) -> Result<(Vec<u8>, usize)> {
    let row = (u64::from(extent[0]) * 4).next_multiple_of(256);
    let size = row * u64::from(extent[1]) * u64::from(extent[2]);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("mesh volume readback"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("mesh volume readback");
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: origin[0],
                y: origin[1],
                z: origin[2],
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row as u32),
                rows_per_image: Some(extent[1]),
            },
        },
        wgpu::Extent3d {
            width: extent[0],
            height: extent[1],
            depth_or_array_layers: extent[2],
        },
    );
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    wait(gpu, submission)?;
    let bytes = slice
        .get_mapped_range()
        .map_err(|e| anyhow::anyhow!("volume readback: {e:?}"))?
        .to_vec();
    buffer.unmap();
    Ok((bytes, row as usize))
}

/// [`in_view`] of `view`, for geometry drawn under its HORIZON bend
/// ([`CoreView::bent_box`]): a box far away is drawn lower, so it can come into view from
/// above the picture's top. The same as [`in_view`] when flat.
pub fn in_view_of(view: &CoreView, lo: [f32; 3], hi: [f32; 3]) -> bool {
    let (lo, hi) = view.bent_box(lo, hi);
    in_view(&view.view_proj, lo, hi)
}

/// The six inward clip planes of one view, for testing many boxes on their drawn laps.
pub(super) struct ViewPlanes<'a> {
    pub(super) view: &'a CoreView,
    planes: [[f32; 4]; 6],
    scale: [f32; 4],
}

impl<'a> ViewPlanes<'a> {
    pub(super) fn new(view: &'a CoreView) -> Self {
        let m = view.view_proj;
        let planes = [
            m.map(|[x, _, _, w]| w + x), m.map(|[x, _, _, w]| w - x),
            m.map(|[_, y, _, w]| w + y), m.map(|[_, y, _, w]| w - y),
            m.map(|[_, _, z, _]| z), m.map(|[_, _, z, w]| w - z),
        ];
        let scale = m.map(|[x, y, z, w]| w.abs() + x.abs().max(y.abs()).max(z.abs()));
        Self { view, planes, scale }
    }

    /// Like [`in_view_of`]. Keep its one-corner accept for boxes inside. For
    /// a miss, one plane that excludes even its best corner is enough to cull.
    #[inline]
    pub(super) fn in_view(&self, lo: [f32; 3], hi: [f32; 3]) -> bool {
        let (lo, hi) = self.view.bent_box(lo, hi);
        let [x, y, z, w] = super::render_core::camera::transform(&self.view.view_proj, lo, 1.);
        let i = if x.abs() > w {
            usize::from(x > 0.)
        } else if y.abs() > w {
            2 + usize::from(y > 0.)
        } else if z < 0. {
            4
        } else if z > w {
            5
        } else {
            return true;
        };
        let p = self.planes[i];
        let best = |k: usize| (p[k] * lo[k]).max(p[k] * hi[k]);
        let support = best(0) + best(1) + best(2) + p[3];
        // A clip term rounds at most four times, a combined plane term five.
        // At half an epsilon each, eight epsilons leave room for both and the
        // bound itself. Use the original rows' sizes even where w and z cancel.
        let term = |k: usize| self.scale[k] * (lo[k].abs() + hi[k].abs());
        let scale = term(0) + term(1) + term(2) + self.scale[3];
        let error = 8. * f32::EPSILON * scale + f32::MIN_POSITIVE;
        if support < -error && scale < f32::MAX * 0.5 {
            return false;
        }
        // Straddles this plane, or too close to call. Check the other corners as usual.
        in_view(&self.view.view_proj, lo, hi)
    }
}

/// Whether the box `lo..hi` (world voxels) may be in view of `vp` (clip z 0..1).
pub fn in_view(vp: &Mat4, lo: [f32; 3], hi: [f32; 3]) -> bool {
    let mut all_out = 0b11_1111u32;
    for i in 0..8 {
        let p = [
            if i & 1 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 4 == 0 { lo[2] } else { hi[2] },
        ];
        let c = super::render_core::camera::transform(vp, p, 1.0);
        let mut out = 0u32;
        out |= u32::from(c[0] < -c[3]);
        out |= u32::from(c[0] > c[3]) << 1;
        out |= u32::from(c[1] < -c[3]) << 2;
        out |= u32::from(c[1] > c[3]) << 3;
        out |= u32::from(c[2] < 0.0) << 4;
        out |= u32::from(c[2] > c[3]) << 5;
        all_out &= out;
        if all_out == 0 {
            return true;
        }
    }
    all_out == 0
}

/// The laps of the ring (`k`: x in `k w .. (k + 1) w`) the view can see of a world `w x h x d`,
/// widened by `margin` voxels every way, within the laps the mesh draws (`-LAPS .. LAPS`): the
/// x range of the view's frustum (its near and far planes the rays' ends) cut by the world's
/// slab (y in 0..h, z in 0..d), exactly, from the vertices of that convex polytope. The mesh
/// raster and the life passes both draw these (RC-LOD, §1.4).
pub fn laps(view: &CoreView, [w, h, d]: [f32; 3], margin: f32) -> std::ops::Range<i32> {
    let Some(([lo, hi], _)) = extents(view, h, Some(d), margin) else { return 0..0 };
    let m = f64::from(margin);
    let w = f64::from(w);
    let first = (((lo - m) / w).floor() as i32).max(-LAPS);
    let last = (((hi + m) / w).floor() as i32).min(LAPS - 1);
    first..(last + 1).max(first)
}

/// The x and z extents (`[lo, hi]` each) of the view's frustum cut by the slab `y` in
/// `-margin .. h + margin` and, given `d`, `z` in `-margin .. d + margin`, from the vertices of
/// that convex polytope; `None` when they do not meet.
fn extents(view: &CoreView, h: f32, d: Option<f32>, margin: f32) -> Option<([f64; 2], [f64; 2])> {
    projected_extents(view, h, d, margin, [0.; 2])
}

/// Extents of the clipped receiver volume along the two shadow-map axes.
pub(crate) fn projected_extents(view: &CoreView, h: f32, d: Option<f32>, margin: f32, slope: [f32; 2]) -> Option<([f64; 2], [f64; 2])> {
    let m = &view.view_proj;
    let row = |r: usize| ([f64::from(m[0][r]), f64::from(m[1][r]), f64::from(m[2][r])], f64::from(m[3][r]));
    let (x, y, z, ww) = (row(0), row(1), row(2), row(3));
    let add = |a: ([f64; 3], f64), b: ([f64; 3], f64), s: f64| ([a.0[0] + s * b.0[0], a.0[1] + s * b.0[1], a.0[2] + s * b.0[2]], a.1 + s * b.1);
    let (m, hm) = (f64::from(margin), f64::from(h + margin));
    // Half-spaces a.p + b >= 0: the frustum's six, then the slab's (y, then z on a ring).
    let mut planes = vec![
        add(ww, x, 1.0),
        add(ww, x, -1.0),
        add(ww, y, 1.0),
        add(ww, y, -1.0),
        z,
        add(ww, z, -1.0),
        ([0.0, 1.0, 0.0], m),
        ([0.0, -1.0, 0.0], hm),
    ];
    if let Some(d) = d {
        planes.push(([0.0, 0.0, 1.0], m));
        planes.push(([0.0, 0.0, -1.0], f64::from(d + margin)));
    }
    vertex_extents(planes, slope)
}

/// The frustum of `view` cut by the box `lo..hi` (world voxels): the x and z extents of that
/// convex polytope, from its vertices; `None` when they do not meet.
fn box_extents(view: &CoreView, lo: [f64; 3], hi: [f64; 3]) -> Option<([f64; 2], [f64; 2])> {
    let m = &view.view_proj;
    let row = |r: usize| ([f64::from(m[0][r]), f64::from(m[1][r]), f64::from(m[2][r])], f64::from(m[3][r]));
    let (x, y, z, ww) = (row(0), row(1), row(2), row(3));
    let add = |a: ([f64; 3], f64), b: ([f64; 3], f64), s: f64| ([a.0[0] + s * b.0[0], a.0[1] + s * b.0[1], a.0[2] + s * b.0[2]], a.1 + s * b.1);
    let mut planes = vec![add(ww, x, 1.0), add(ww, x, -1.0), add(ww, y, 1.0), add(ww, y, -1.0), z, add(ww, z, -1.0)];
    for k in 0..3 {
        let mut n = [0.0; 3];
        n[k] = 1.0;
        planes.push((n, -lo[k]));
        n[k] = -1.0;
        planes.push((n, hi[k]));
    }
    vertex_extents(planes, [0.0; 2])
}

/// The x and z extents (x and z less y times `slope`) of the polytope of half-spaces `planes`
/// (`a.p + b >= 0`), from its vertices; `None` when it is empty.
fn vertex_extents(mut planes: Vec<([f64; 3], f64)>, slope: [f32; 2]) -> Option<([f64; 2], [f64; 2])> {
    for (a, b) in &mut planes {
        let n = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        if n > 0.0 {
            *a = a.map(|v| v / n);
            *b /= n;
        }
    }
    let det = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for i in 0..planes.len() {
        for j in i + 1..planes.len() {
            for k in j + 1..planes.len() {
                let (pi, pj, pk) = (planes[i], planes[j], planes[k]);
                let dt = det(pi.0, pj.0, pk.0);
                if dt.abs() < 1e-9 {
                    continue;
                }
                // a.p = -b for the three: Cramer's rule.
                let rhs = [-pi.1, -pj.1, -pk.1];
                let col = |c: usize| [pi.0[c], pj.0[c], pk.0[c]];
                let px = det(rhs, col(1), col(2)) / dt;
                let py = det(col(0), rhs, col(2)) / dt;
                let pz = det(col(0), col(1), rhs) / dt;
                if planes.iter().all(|(a, b)| a[0] * px + a[1] * py + a[2] * pz + b >= -1e-3) {
                    let px = px - py * f64::from(slope[0]);
                    let pz = pz - py * f64::from(slope[1]);
                    lo = [lo[0].min(px), lo[1].min(pz)];
                    hi = [hi[0].max(px), hi[1].max(pz)];
                }
            }
        }
    }
    (lo[0] <= hi[0]).then_some(([lo[0], hi[0]], [lo[1], hi[1]]))
}

/// A lap's entry in the laps' uniform table ([`lap_table`]): on a ring `lap + LAPS`; on a torus
/// the pair's [`Laps::slot`].
pub(crate) fn lap_entry(wrap_z: bool, lap: i32, lap_z: i32) -> u32 {
    if wrap_z { Laps::slot(lap, lap_z) } else { (lap + LAPS) as u32 }
}

/// The laps' uniform table (the rastered layers' `Lap`, one a [`LAP_STRIDE`]): on a ring
/// `-LAPS .. LAPS` in x (`(lap, 0, 0, 0)`); on a torus every pair's slot
/// (`(kx, kz, slot, 0)`, [`Laps::slot`]'s order).
pub(crate) fn lap_table(wrap_z: bool) -> Vec<u8> {
    let entries: Vec<[f32; 4]> = if wrap_z {
        let n = 2 * TORUS_LAPS;
        (0..n * n).map(|i| [(i % n - TORUS_LAPS) as f32, (i / n - TORUS_LAPS) as f32, i as f32, 0.0]).collect()
    } else {
        (0..2 * LAPS).map(|i| [(i - LAPS) as f32, 0.0, 0.0, 0.0]).collect()
    };
    let mut bytes = vec![0u8; entries.len() * LAP_STRIDE as usize];
    for (i, e) in entries.iter().enumerate() {
        bytes[i * LAP_STRIDE as usize..][..16].copy_from_slice(bytemuck::cast_slice(e));
    }
    bytes
}

/// Torus table reach on each axis: 32 laps either side, 64 x 64 slots. At 512 voxels
/// this reaches 16384 voxels; at 256 it reaches 8192. Both cover the full camera frustum
/// at ZOOM_MAX (including its corners) at the app's 4K 16:9 framing. Smaller worlds or
/// unusually wide custom FOVs can still reach the table's limit.
/// The matching decoder is `rcLapsOf`; the 12-bit slot splits across `v.w[8..15]` and `cell[28..31]`.
pub const TORUS_LAPS: i32 = 32;

/// **The copies of the world a view meets** (WRAP-RENDER, §3.1): lap `(kx, kz)` is the world
/// moved by `kx` widths in x and `kz` depths in z. On a ring `z` is `0..1` (the strip has one
/// copy across) and `x` is [`laps`]'; on a torus both are ranges of whole laps, within
/// `-TORUS_LAPS .. TORUS_LAPS`. The free camera's passes draw these, and the app's picks and
/// camera follow (WRAP-APP) can ask the same: [`laps_2d`] makes them, [`Laps::in_view`] keeps
/// the pairs whose copy is in view at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Laps {
    pub x: std::ops::Range<i32>,
    pub z: std::ops::Range<i32>,
}

impl Laps {
    /// No lap at all.
    pub fn is_empty(&self) -> bool {
        self.x.is_empty() || self.z.is_empty()
    }

    /// How many pairs: the rectangle's area.
    pub fn len(&self) -> usize {
        self.x.len() * self.z.len()
    }

    /// Every pair, x fastest.
    pub fn iter(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.z.clone().flat_map(move |kz| self.x.clone().map(move |kx| (kx, kz)))
    }

    /// The pairs whose copy of the world (`dims`, widened by `margin` voxels every way) may be
    /// in view at all ([`in_view`] of its box), x fastest: a rectangle of laps seen at a slant
    /// holds pairs the frustum misses whole.
    pub fn in_view<'a>(&'a self, view: &'a CoreView, [w, h, d]: [f32; 3], margin: f32) -> impl Iterator<Item = (i32, i32)> + 'a {
        self.iter().filter(move |&(kx, kz)| {
            let (x0, z0) = (kx as f32 * w, kz as f32 * d);
            in_view_of(view, [x0 - margin, -margin, z0 - margin], [x0 + w + margin, h + margin, z0 + d + margin])
                && haze_reach(view, [x0 - margin, -margin, z0 - margin], [x0 + w + margin, h + margin, z0 + d + margin])
        })
    }

    /// The pairs the life passes draw (plants, figures, particles) for a world `dims` that wraps
    /// in z or not, their copies widened by `margin`: on a ring every lap, as before; on a
    /// torus those in view ([`Self::in_view`]) where a voxel can still span a pixel
    /// ([`px_reach`], §3.1's ≥ 1 px rule: past that the terrain still repeats, the life does
    /// not), so zoomed out their cost follows what is seen, not how many laps are.
    pub fn for_life(&self, view: &CoreView, [w, h, d]: [f32; 3], wrap_z: bool, margin: f32) -> Vec<(i32, i32)> {
        if !wrap_z {
            return self.iter().collect();
        }
        self.in_view(view, [w, h, d], margin)
            .filter(|&(kx, kz)| {
                let (x0, z0) = (kx as f32 * w, kz as f32 * d);
                px_reach(view, [x0 - margin, -margin, z0 - margin], [x0 + w + margin, h + margin, z0 + d + margin])
            })
            .collect()
    }

    /// The torus's slot of pair `(kx, kz)` (both in `-TORUS_LAPS .. TORUS_LAPS`): its entry in
    /// the laps' uniform table, and the slot a rastered layer's texel names it by
    /// (`rcore.wgsl`'s `rcLapsOf` is the inverse).
    pub fn slot(kx: i32, kz: i32) -> u32 {
        debug_assert!((-TORUS_LAPS..TORUS_LAPS).contains(&kx) && (-TORUS_LAPS..TORUS_LAPS).contains(&kz));
        ((kx + TORUS_LAPS) + 2 * TORUS_LAPS * (kz + TORUS_LAPS)) as u32
    }
}

/// Whether any point in the box is closer than full haze in the ground plane.
/// Uses drawn coordinates and the camera eye, ignoring height and view direction.
/// Zero disables it; ring views always carry zero. Fully hazed tangencies are dropped.
pub fn haze_reach(view: &CoreView, lo: [f32; 3], hi: [f32; 3]) -> bool {
    haze_margin(view, lo, hi).0
}

/// Whether the box reaches into view through the haze, and how far
/// the eye must move on the ground before that answer can change.
#[inline]
pub fn haze_margin(view: &CoreView, lo: [f32; 3], hi: [f32; 3]) -> (bool, f64) {
    if view.haze_full <= 0.0 {
        return (true, f64::INFINITY);
    }
    let nearest = [
        view.eye[0].clamp(lo[0], hi[0]),
        view.eye[1],
        view.eye[2].clamp(lo[2], hi[2]),
    ];
    let distance = super::render_core::sky::ground_haze_distance(nearest, view.eye);
    if distance.is_finite() {
        (distance < view.haze_full, (f64::from(view.haze_full) - f64::from(distance)).abs())
    } else {
        (true, f64::INFINITY)
    }
}

/// WRAP-RENDER's ≥ 1 px rule (§3.1): whether a voxel somewhere in the box `lo..hi` is still at
/// least a pixel across in `view`: its nearest view depth is within `1 / |dir_x|` (a
/// perspective ray's step a pixel, at unit view depth). Parallel rays (`dir_x` zero) draw a
/// voxel the same size everywhere: always.
pub fn px_reach(view: &CoreView, lo: [f32; 3], hi: [f32; 3]) -> bool {
    let s = view.rays.dir_x.iter().map(|v| v * v).sum::<f32>().sqrt();
    if s == 0.0 {
        return true;
    }
    let (e, f) = (view.rays.origin, view.forward);
    // The view depth is linear: its least over the box is at the corner the forward axis
    // points away from.
    let near: f32 = (0..3).map(|a| f[a] * (if f[a] >= 0.0 { lo[a] } else { hi[a] } - e[a])).sum();
    near <= 1.0 / s
}

/// **The laps the view can see** of a world `w x h x d` that wraps in z too (`wrap_z`, a torus)
/// or not, widened by `margin` voxels every way: on a ring `Laps { x: laps(..), z: 0..1 }`,
/// exactly; on a torus, the x and z ranges of the view's frustum cut by the slab `y` in
/// `0..h` (no z bound: the world repeats that way too), from the vertices of that polytope,
/// each within `-TORUS_LAPS .. TORUS_LAPS` (the camera stays over lap `(0, 0)`, as on the
/// ring, where the cap is `LAPS`).
pub fn laps_2d(view: &CoreView, [w, h, d]: [f32; 3], wrap_z: bool, margin: f32) -> Laps {
    if !wrap_z {
        return Laps { x: laps(view, [w, h, d], margin), z: 0..1 };
    }
    // HORIZON: a bent copy is drawn as much as the bend's drop at the view's reach lower: room
    // for it below the slab (and, conservatively, round it), then `Laps::in_view` keeps those seen.
    // The farthest ground drawn from the focus: the reach from the eye plus the eye's own
    // ground distance from the focus.
    let reach = if view.haze_full > 0.0 { view.haze_full } else { view.rays.reach };
    let off = (view.eye[0] - view.bend.at[0]).hypot(view.eye[2] - view.bend.at[1]);
    let sink = view.bend.drop(reach + off).min(1.0e5);
    let Some((xs, zs)) = extents(view, h, None, margin + sink) else { return Laps { x: 0..0, z: 0..0 } };
    let m = f64::from(margin);
    // VIEW-DISTANCE: no copy wholly past the full haze (`haze_reach`: ground distance from the
    // eye) is a lap at all: each axis also stops at the eye's ground position plus or minus
    // that distance, so the rectangle is the copies the distance reaches (3 x 3 round an eye
    // mid-map on a 512 map at 96 m, at most 4 x 4 near a corner), not the frustum's far plane.
    let haze = f64::from(view.haze_full);
    let axis = |[lo, hi]: [f64; 2], size: f32, eye: f32| -> std::ops::Range<i32> {
        let size = f64::from(size);
        let first = ((lo - m) / size).floor().clamp(-1e6, 1e6) as i32;
        let last = ((hi + m) / size).floor().clamp(-1e6, 1e6) as i32;
        let (first, last) = if haze > 0.0 && haze.is_finite() {
            let eye = f64::from(eye);
            // A copy whose nearest edge is exactly the distance away is fully hazed (strict `<`).
            let near = ((eye - haze - m) / size).floor().clamp(-1e6, 1e6) as i32;
            let far = (((eye + haze + m) / size).ceil() - 1.0).clamp(-1e6, 1e6) as i32;
            (first.max(near), last.min(far))
        } else {
            (first, last)
        };
        let first = first.max(-TORUS_LAPS);
        first..(last + 1).min(TORUS_LAPS).max(first)
    };
    Laps { x: axis(xs, w, view.eye[0]), z: axis(zs, d, view.eye[2]) }
}

/// PIC-COST: **the ground each drawn copy of the world shows**: for each lap pair of `laps`
/// (the life passes' own, [`super::render_core::life::life_laps`]) the x and z ranges
/// (`[lo, hi]` each, unwrapped voxels) of the view's frustum cut by that copy of a world
/// `w x h x d` (z not wrapping when `wrap_z` is false: lap z 0, depth `0..d`), widened by
/// `margin` every way and down by the most HORIZON's bend lowers any point of the copy. Every
/// point of a copy the view draws (where the bend draws it) has its x and z inside its pair's
/// ranges; a pair the frustum misses is left out. The presenter poses only the animals that
/// can reach them.
pub fn lap_grounds(view: &CoreView, [w, h, d]: [f32; 3], laps: &[(i32, i32)], margin: f32) -> Vec<([f64; 2], [f64; 2])> {
    let (w, h, d, m) = (f64::from(w), f64::from(h), f64::from(d), f64::from(margin));
    let [ax, az] = view.bend.at.map(f64::from);
    laps.iter()
        .filter_map(|&(kx, kz)| {
            let (x0, z0) = (kx as f64 * w - m, kz as f64 * d - m);
            let (x1, z1) = (x0 + w + 2.0 * m, z0 + d + 2.0 * m);
            let far = ((x0 - ax).abs().max((x1 - ax).abs())).hypot((z0 - az).abs().max((z1 - az).abs()));
            let sink = f64::from(view.bend.drop(far as f32).min(1.0e5));
            box_extents(view, [x0, -m - sink, z0], [x1, h + m, z1])
        })
        .collect()
}

#[cfg(test)]
mod lap_grounds_tests {
    use super::*;
    use crate::wgpu_backend::render_core::CoreCamera;
    use crate::wgpu_backend::render_core::horizon::Bend;

    /// PIC-COST: every point of a 256 x 64 x 256 torus the view draws (where the bend draws it),
    /// on any copy of 5 x 5, stands inside its own copy's ground; flat and bent. A copy far
    /// from the camera shows none of the world, and the near one not all of it.
    #[test]
    fn every_point_the_view_draws_stands_inside_its_copys_ground() {
        let size = (160, 90);
        let (w, h, d) = (256.0f32, 64.0f32, 256.0f32);
        let laps: Vec<(i32, i32)> = (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))).collect();
        for k in [0.0, 1.0 / 2000.0] {
            let view = CoreCamera::framing([128.0, 20.0, 128.0], 30.0, 45.0, 35.0, 120.0, size).view(size);
            let view = view.with_bend(Bend { at: view.bend.at, k, flat: 40.0 });
            let grounds: Vec<Option<([f64; 2], [f64; 2])>> = laps.iter().map(|&l| lap_grounds(&view, [w, h, d], &[l], 0.0).pop()).collect();
            let mut drawn = 0;
            for i in 0..250 {
                for j in 0..250 {
                    for y in [0.0, h / 2.0, h] {
                        let p = [i as f32 * 5.0 - 512.0 + 0.5, y, j as f32 * 5.0 - 512.0 + 0.5];
                        let q = view.bend.bent(p);
                        if !in_view(&view.view_proj, q, q) {
                            continue;
                        }
                        drawn += 1;
                        let lap = ((p[0] / w).floor() as i32, (p[2] / d).floor() as i32);
                        let g = laps.iter().position(|&l| l == lap).and_then(|i| grounds[i]);
                        let (x, z) = (f64::from(p[0]), f64::from(p[2]));
                        assert!(g.is_some_and(|([x0, x1], [z0, z1])| x0 <= x && x <= x1 && z0 <= z && z <= z1),
                            "bend {k}: {p:?} drawn on copy {lap:?}, outside its ground {g:?}");
                    }
                }
            }
            assert!(drawn > 100, "bend {k}: the grid meets the view ({drawn})");
            let at = laps.iter().position(|&l| l == (0, 0)).unwrap();
            let ([x0, x1], [z0, z1]) = grounds[at].expect("the camera's own copy is seen");
            assert!((x1 - x0) * (z1 - z0) < f64::from(w * d), "bend {k}: not the whole copy: x {x0}..{x1} z {z0}..{z1}");
            assert!(grounds.iter().any(Option::is_none), "bend {k}: some copy is out of view");
        }
    }
}

/// Whether a face wound counter-clockwise seen from outside is counter-clockwise on screen:
/// the screen's x and y axes against the view axis (perspective rays fan by `dir_x` /
/// `dir_y`, parallel ones step by `origin_x` / `origin_y`).
fn ccw(view: &CoreView) -> bool {
    let r = &view.rays;
    let pick = |a: [f32; 3], b: [f32; 3]| if a.iter().any(|v| *v != 0.0) { a } else { b };
    let x = pick(r.dir_x, r.origin_x);
    let y = pick(r.dir_y, r.origin_y);
    let f = view.forward;
    let det = x[0] * (y[1] * f[2] - y[2] * f[1]) - x[1] * (y[0] * f[2] - y[2] * f[0]) + x[2] * (y[0] * f[1] - y[1] * f[0]);
    det > 0.0
}

/// The render core's camera layout (`rcore.wgsl`'s group 1: the camera block, the two
/// brick levels and SKY-CUT's per-cell sky fan), for a mesh core drawn on its own.
fn core_cam_layout(gpu: &Gpu) -> wgpu::BindGroupLayout {
    let d3 = texture(wgpu::TextureSampleType::Uint, false, wgpu::TextureViewDimension::D3);
    let cs = wgpu::ShaderStages::COMPUTE;
    layout(gpu, "mesh shade camera", &[
        entry(0, uniform(false), cs),
        entry(1, d3, cs),
        entry(2, d3, cs),
        super::render_core::skycut::layout_entry(cs),
        super::render_core::fine_sun::layout_entry(cs),
    ])
}

/// The shade module's source (the core's, this pass's and the water layer's kernels), for a
/// one-sample visibility image and a multisampled one.
fn shade_sources_from(core: &str) -> [String; 2] {
    let ms = format!("{core}\n{SHADE}\n{}", water::WATER);
    [one_sample(&ms), ms]
}

/// CORE-3070: [`shade_sources_from`] the core's source.
pub(crate) fn shade_sources() -> Result<[String; 2]> {
    Ok(shade_sources_from(&super::render_core::source()?))
}

/// Count individual memory operations only in a study process, outside timed arms.
pub(super) fn shade_read_study() -> bool {
    std::env::var("CUBARIUM_SHADE_READS").as_deref() == Ok("1")
}

pub(super) fn enable_shade_read_counts(source: String) -> String {
    if shade_read_study() {
        source.replace("const RC_COUNT_SHADE_READS = false;", "const RC_COUNT_SHADE_READS = true;")
    } else {
        source
    }
}

/// 512 by 256 screen tiles, one bit each (16 KiB, the portable uniform limit).
pub(super) const VINE_TILE_BYTES: usize = 512 * 256 / 8;

// A capture opts in before building pipelines. The app compiles out both oracle branches.
static VINE_DEPTH_COMPARISON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[doc(hidden)]
pub fn enable_vine_depth_comparison() {
    VINE_DEPTH_COMPARISON.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub(super) fn compare_vine_depth() -> bool {
    VINE_DEPTH_COMPARISON.load(std::sync::atomic::Ordering::Relaxed)
}

fn shade_cost() -> &'static str {
    static MODE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    MODE.get_or_init(|| std::env::var("CUBARIUM_SHADE_COST").unwrap_or_default())
}

pub(super) fn geometry_vine_bounds() -> bool { shade_cost().is_empty() }

pub(super) fn masked_vines() -> bool {
    matches!(shade_cost(), "" | "masked_compact" | "masked_inline")
}

pub(super) fn vine_feedback() -> bool {
    shade_cost() == "feedback"
}

fn compact_vines() -> bool {
    matches!(shade_cost(), "" | "masked_compact" | "feedback")
}

#[cfg(test)]
pub(super) fn figure_walk() -> bool {
    shade_cost() == "figure_walk"
}

/// The shade source for a one-sample visibility image (a plain texture), the terrain's and the
/// water's.
pub(crate) fn one_sample(ms_source: &str) -> String {
    let probe = shade_cost();
    let switch = match probe {
        "" | "masked_compact" => Some("MS_COMPACT_VINES"),
        "masked_inline" => Some("MS_MASK_VINE_DEPTH"),
        "feedback" => Some("MS_COMPACT_VINES"),
        "figure_walk" => Some("MS_DEFER_VINE_DEPTH"),
        "merged" => None,
        "no_vine_depth" => Some("MS_SKIP_VINE_DEPTH"),
        "fixed_bias" => Some("RC_FIXED_FILTER_BIAS"),
        "no_footprint" => Some("MS_SKIP_FOOTPRINT"),
        _ => panic!("unknown CUBARIUM_SHADE_COST {probe:?}"),
    };
    let mut source = ms_source.to_owned();
    if compare_vine_depth() {
        source = source.replace("const MS_COMPARE_VINE_DEPTH = false;", "const MS_COMPARE_VINE_DEPTH = true;");
    }
    if vine_feedback() {
        source = source.replace("const RC_VINE_FEEDBACK = false;", "const RC_VINE_FEEDBACK = true;");
    }
    if let Some(name) = switch {
        source = source.replace(&format!("const {name} = false;"), &format!("const {name} = true;"));
    }
    enable_shade_read_counts(source)
        .replace("texture_multisampled_2d<u32>", "texture_2d<u32>")
        .replace("i32(textureNumSamples(visTex))", "1")
        .replace("i32(textureNumSamples(waterVis))", "1")
}

/// The mesh primary's shader pipelines and layouts (MESH-PRIMARY): built once a device and
/// world layout, ahead of need with the render core's (`CorePipelines`), so the first mesh
/// frame compiles nothing at four samples (the app default) or one sample.
/// The eight-sample raster and the standalone study's shadows-off shade compile on first use.
/// Cheap to clone (wgpu handles).
#[derive(Clone)]
pub struct MeshPipelines {
    world_layout: wgpu::BindGroupLayout,
    raster_cam_layout: wgpu::BindGroupLayout,
    lap_layout: wgpu::BindGroupLayout,
    raster_layout: wgpu::PipelineLayout,
    raster_module: wgpu::ShaderModule,
    /// MESH-GLYPHS: the stamped cells' raster (the core's library, then the raster with its
    /// groups in group 3, `fsGlyph`), its group 3 and pipeline layout (the world in group 0).
    glyph_layout: wgpu::BindGroupLayout,
    glyph_raster_layout: wgpu::PipelineLayout,
    glyph_module: CoreShader,
    shade_modules: [CoreShader; 2],
    constants: Vec<(String, f64)>,
    /// The effect switches these were built with (FAR-512: the hardware plant shade's).
    #[cfg_attr(not(feature = "rtx"), allow(dead_code))]
    pub(crate) spec: [bool; super::shader::SPEC_IDS],
    /// WRAP-RENDER: built for a torus (`WRAP_Z` set in every pass; [`Self::wrap_z`]).
    wrap_z: bool,
    /// The shade passes' group 1: the render core's camera layout.
    cam_layout: wgpu::BindGroupLayout,
    out_layouts: [wgpu::BindGroupLayout; 2],
    extra_layouts: [wgpu::BindGroupLayout; 2],
    motion_layout: wgpu::BindGroupLayout,
    motion: wgpu::ComputePipeline,
    resolve: wgpu::RenderPipeline,
    resolve_layout: wgpu::BindGroupLayout,
    /// REAL-LIGHT: the shared resolve's tone step (`rcore_post.wgsl`'s `tone`), held off here:
    /// this resolve draws today's light.
    tone_group: wgpu::BindGroup,
    rasters: HashMap<(u32, bool, bool), wgpu::RenderPipeline>,
    vine_rasters: HashMap<(u32, bool, bool), wgpu::RenderPipeline>,
    glyph_rasters: HashMap<(u32, bool, bool), wgpu::RenderPipeline>,
    shades: HashMap<(bool, bool, usize), wgpu::ComputePipeline>,
    /// WATER-RASTER's water layer (its kernels share the shade modules).
    water: water::WaterPipelines,
}

/// The stamped cells' raster source: the core's library, then the raster with its two groups
/// moved to group 3 (the world is group 0 there).
pub(crate) fn glyph_raster_source(core: &str) -> String {
    let raster = RASTER
        .replace("@group(0) @binding(0) var<uniform> rc:", "@group(3) @binding(0) var<uniform> rc:")
        .replace("@group(1) @binding(0) var<uniform> lapU:", "@group(3) @binding(1) var<uniform> lapU:");
    format!("{core}\n{raster}")
}

/// The terrain's raster source: [`RASTER`] up to the stamped cells' fragment, after the
/// `WRAP_Z` override it reads (`world.wgsl` declares it in the stamped cells' module).
pub(crate) fn terrain_raster_source() -> String {
    format!("override WRAP_Z: bool = false;\n{}", RASTER.split(GLYPH_PASS).next().unwrap())
}

impl MeshPipelines {
    /// Whether `other` draws as these do: the same world layout and effect switches (RTX-APP:
    /// what the hardware sun's pipelines are compiled for).
    pub fn same(&self, other: &Self) -> bool {
        self.world_layout == other.world_layout && self.constants == other.constants
    }

    /// WRAP-RENDER: whether these draw a world that wraps in z too (a torus).
    pub fn wrap_z(&self) -> bool {
        self.wrap_z
    }

    /// The app's default sample count: the architecture's 4x MSAA (§1.1).
    pub const WARM_SAMPLES: u32 = 4;

    /// Compile for worlds of `world_layout`, shading through `cam_layout` (the render core's
    /// camera group) with the core's effect switches `spec` ([`super::render_core::CorePipelines::spec_of`]),
    /// for a world that wraps in z too (`wrap_z`, a torus: `WRAP_Z` set) or not.
    /// With `warm`, compile the four- and one-sample passes now; otherwise they compile
    /// on first use.
    pub fn build(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, cam_layout: &wgpu::BindGroupLayout, spec: [bool; super::shader::SPEC_IDS], wrap_z: bool, warm: bool) -> Result<Self> {
        Self::build_with_water(gpu, world_layout, cam_layout, spec, wrap_z, warm, None)
    }

    pub(super) fn build_with_water(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, cam_layout: &wgpu::BindGroupLayout, spec: [bool; super::shader::SPEC_IDS], wrap_z: bool, warm: bool,
        look: Option<&super::render_core::CoreLook>) -> Result<Self> {
        use wgpu::ShaderStages as St;
        use wgpu::TextureFormat as F;
        let cs = St::COMPUTE;
        let raster_cam_layout = layout(gpu, "mesh raster camera", &[entry(0, uniform(false), St::VERTEX_FRAGMENT)]);
        let lap_layout = layout(gpu, "mesh lap", &[entry(0, uniform(true), St::VERTEX_FRAGMENT)]);
        let raster_layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh raster"),
            bind_group_layouts: &[Some(&raster_cam_layout), Some(&lap_layout)],
            immediate_size: 0,
        });
        let raster_module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh raster"),
            source: wgpu::ShaderSource::Wgsl(terrain_raster_source().into()),
        });
        let core = super::render_core::source()?;
        let glyph_layout = layout(gpu, "mesh glyph raster", &[
            entry(0, uniform(false), St::VERTEX_FRAGMENT),
            entry(1, uniform(true), St::VERTEX_FRAGMENT),
            entry(2, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false, min_binding_size: None }, St::VERTEX_FRAGMENT),
        ]);
        let glyph_raster_layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh glyph raster"),
            bind_group_layouts: &[Some(world_layout), None, None, Some(&glyph_layout)],
            immediate_size: 0,
        });
        let glyph_module = CoreShader::new(gpu, "mesh glyph raster", glyph_raster_source(&core));
        // The shade pass: the core's source with this pass appended (and the water layer's
        // kernels, WATER-RASTER), once multisampled and once not (a one-sample visibility image
        // is a plain texture).
        let [one_source, ms_source] = shade_sources_from(&core);
        let module = naga::front::wgsl::parse_str(&ms_source)
            .map_err(|e| anyhow::anyhow!("mesh_shade.wgsl: {}", e.emit_to_string(&ms_source)))?;
        let constants = super::shader::constants_for(&module, Specialization(spec), wrap_z);
        let shade_modules = [one_source, ms_source.clone()].map(|s| CoreShader::new(gpu, "mesh shade", s));
        let storage_rw = || wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let out_layouts = [false, true].map(|ms| {
            layout(gpu, "mesh shade outputs", &[
                entry(0, storage(F::Rgba16Float), cs),
                entry(1, storage(F::Rg32Float), cs),
                entry(2, storage(F::Rgba32Uint), cs),
                entry(5, storage(F::Rgba16Float), cs),
                entry(8, texture(wgpu::TextureSampleType::Uint, ms, wgpu::TextureViewDimension::D2), cs),
                entry(10, storage_rw(), cs),
                entry(11, storage_rw(), cs),
                entry(14, storage_rw(), cs),
                entry(16, storage_rw(), cs),
                entry(42, uniform(false), cs),
            ])
        });
        let extra_layouts = [false, true].map(|ms| {
            layout(gpu, "mesh extra", &[
                entry(1, storage(F::Rg32Float), cs),
                entry(4, wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                }, cs),
                entry(5, storage(F::Rgba16Float), cs),
                entry(6, texture(wgpu::TextureSampleType::Float { filterable: false }, false, wgpu::TextureViewDimension::D2), cs),
                entry(8, texture(wgpu::TextureSampleType::Uint, ms, wgpu::TextureViewDimension::D2), cs),
                entry(11, storage_rw(), cs),
                entry(14, storage_rw(), cs),
                entry(15, storage_rw(), cs),
                entry(18, storage_rw(), cs),
                entry(19, storage_rw(), cs),
                entry(37, storage_rw(), cs),
            ])
        });
        let motion_layout = layout(gpu, "mesh motion", &[
            entry(3, storage(F::Rg32Float), cs),
            entry(9, texture(wgpu::TextureSampleType::Float { filterable: false }, false, wgpu::TextureViewDimension::D2), cs),
        ]);
        let motion = gpu.validated("mesh motion", || {
            let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mesh motion"),
                bind_group_layouts: &[None, Some(cam_layout), Some(&motion_layout)],
                immediate_size: 0,
            });
            let constants: Vec<(&str, f64)> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let (module, constants) = shade_modules[0].for_pipeline(gpu, &["motion"], &constants);
            Ok(crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                label: Some("mesh motion"),
                layout: Some(&pl),
                module: &module,
                entry_point: Some("motion"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants,
                    ..Default::default()
                },
                cache: gpu.disk_pipeline_cache(),
            }))
        })?;
        let resolve_layout = layout(gpu, "mesh resolve", &[entry(
            0,
            texture(wgpu::TextureSampleType::Float { filterable: false }, false, wgpu::TextureViewDimension::D2),
            St::FRAGMENT,
        )]);
        let tone_layout = layout(gpu, "mesh tone", &[entry(0, uniform(false), St::FRAGMENT)]);
        let tone_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh tone (off)"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let tone_group = group(gpu, "mesh tone", &tone_layout, &[(0, tone_buffer.as_entire_binding())]);
        let post = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh resolve"),
            source: wgpu::ShaderSource::Wgsl(POST.into()),
        });
        let vertex = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fullscreen"),
            source: wgpu::ShaderSource::Wgsl(super::shader::Shader::Fullscreen.runtime_source().into()),
        });
        let resolve_pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh resolve"),
            bind_group_layouts: &[Some(&resolve_layout), Some(&tone_layout)],
            immediate_size: 0,
        });
        let resolve = crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
            label: Some("mesh resolve"),
            layout: Some(&resolve_pl),
            vertex: wgpu::VertexState {
                module: &vertex,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &post,
                entry_point: Some("resolve"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: F::Rgba8UnormSrgb,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let water = water::WaterPipelines::new(gpu, &raster_cam_layout, &lap_layout, &ms_source, look)?;
        let mut pipes = Self {
            world_layout: world_layout.clone(),
            raster_cam_layout,
            lap_layout,
            raster_layout,
            raster_module,
            glyph_layout,
            glyph_raster_layout,
            glyph_module,
            shade_modules,
            constants,
            spec,
            wrap_z,
            cam_layout: cam_layout.clone(),
            out_layouts,
            extra_layouts,
            motion_layout,
            motion,
            resolve,
            resolve_layout,
            tone_group,
            rasters: HashMap::new(),
            glyph_rasters: HashMap::new(),
            vine_rasters: HashMap::new(),
            shades: HashMap::new(),
            water,
        };
        if warm {
            for samples in [Self::WARM_SAMPLES, 1] {
                pipes.warm_samples(gpu, samples, look.map_or(water::WaterPasses::Both, |l| l.water_passes()))?;
            }
        }
        Ok(pipes)
    }

    fn warm_samples(&mut self, gpu: &Gpu, samples: u32, water: water::WaterPasses) -> Result<()> {
        let ms = samples > 1;
        // The water shade needs only the layouts and modules. Start it beside
        // the terrain shades, before waiting for any of this sample count's passes.
        let (made, water_shaders) = std::thread::scope(|s| {
            let p = &*self;
            let make_water = move || p.warm_water_shaders(gpu, ms, water);
            let water_thread = crate::pipeline_cache::spawn_compile(s, "cubarium-water-shade", make_water);
            let threads: Vec<_> = (1..SHADE_ENTRIES.len())
                .map(|kind| {
                    crate::pipeline_cache::spawn_compile(s, "cubarium-mesh-extra", move || {
                        gpu.validated("mesh extra", || Ok(p.make_shade(gpu, ms, true, kind)))
                    })
                })
                .collect();
            let mut out = vec![gpu.validated("mesh shade", || Ok(p.make_shade(gpu, ms, true, 0)))];
            for (i, t) in threads.into_iter().enumerate() {
                out.push(match t {
                    Ok(t) => t.join().map_err(|_| anyhow::anyhow!("the mesh extra compile panicked")).and_then(|r| r),
                    Err(_) => gpu.validated("mesh extra", || Ok(p.make_shade(gpu, ms, true, i + 1))),
                });
            }
            let shaders = match water_thread {
                Ok(t) => t.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the water shade compile panicked"))),
                Err(_) => make_water(),
            };
            (out, shaders)
        });
        for (kind, pipe) in made.into_iter().enumerate() {
            self.shades.insert((ms, true, kind), pipe?);
        }
        water_shaders?;
        for ccw in [false, true] {
            for sliced in [false, true] {
                let r = gpu.validated("mesh raster", || Ok(self.make_raster(gpu, samples, ccw, sliced, false, false)))?;
                self.rasters.insert((samples, ccw, sliced), r);
                let g = gpu.validated("mesh glyph raster", || Ok(self.make_raster(gpu, samples, ccw, sliced, true, false)))?;
                self.glyph_rasters.insert((samples, ccw, sliced), g);
                let v = gpu.validated("fine vine raster", || Ok(self.make_raster(gpu, samples, ccw, sliced, true, true)))?;
                self.vine_rasters.insert((samples, ccw, sliced), v);
            }
        }
        self.warm_shared_water(gpu, samples)
    }

    /// The terrain's raster, or (`glyph`) the stamped cells'.
    fn make_raster(&self, gpu: &Gpu, samples: u32, ccw: bool, sliced: bool, glyph: bool, vine: bool) -> wgpu::RenderPipeline {
        let mut constants: Vec<(&str, f64)> = vec![("SLICED", if sliced { 1.0 } else { 0.0 })];
        if glyph {
            constants.extend(self.constants.iter().map(|(k, v)| (k.as_str(), *v)));
        } else if self.wrap_z {
            constants.push((super::shader::WRAP_Z, 1.0));
        }
        let vs = if vine { "vsVine" } else { "vs" };
        let glyph_fs = if vine { "fsVine" } else { "fsGlyph" };
        let (module, layout, label, fs) = if glyph {
            let (module, built) = self.glyph_module.for_pipeline(gpu, &[vs, glyph_fs], &constants);
            let inlined = built.is_empty();
            if inlined {
                constants.clear();
            }
            (module, &self.glyph_raster_layout, "mesh glyph raster", glyph_fs)
        } else {
            (self.raster_module.clone(), &self.raster_layout, "mesh raster", "fs")
        };
        let module = &module;
        crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(vs),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                buffers: if vine { &[Some(wgpu::VertexBufferLayout {
                    array_stride: 8, step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32x2, offset: 0, shader_location: 0 }],
                })] } else { &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 12,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x3,
                            offset: 0,
                            shader_location: 0,
                        }],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 4,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Uint32,
                            offset: 0,
                            shader_location: 1,
                        }],
                    }),
                ] },
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(fs),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: VIS,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: if ccw { wgpu::FrontFace::Ccw } else { wgpu::FrontFace::Cw },
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            multiview_mask: None,
            cache: gpu.disk_pipeline_cache(),
        })
    }

    /// The shade pass of `kind` ([`SHADE_ENTRIES`]).
    fn make_shade(&self, gpu: &Gpu, ms: bool, shadows: bool, kind: usize) -> wgpu::ComputePipeline {
        let extra = extra_kind(kind);
        let outs = if extra { &self.extra_layouts } else { &self.out_layouts };
        let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh shade"),
            bind_group_layouts: &[Some(&self.world_layout), Some(&self.cam_layout), Some(&outs[usize::from(ms)])],
            immediate_size: CAP_IMMEDIATES,
        });
        let constants: Vec<(&str, f64)> = self
            .constants
            .iter()
            .map(|(k, v)| (k.as_str(), if k == "1" && !shadows { 0.0 } else { *v }))
            .chain(cfg!(test).then_some(("MS_GROUP_ORACLE", 1.0)))
            .collect();
        let (module, constants) = self.shade_modules[usize::from(ms)].for_pipeline(gpu, &[SHADE_ENTRIES[kind]], &constants);
        crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
            label: Some(if extra { "mesh extra" } else { "mesh shade" }),
            layout: Some(&layout),
            module: &module,
            entry_point: Some(SHADE_ENTRIES[kind]),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            cache: gpu.disk_pipeline_cache(),
        })
    }

    fn raster(&mut self, gpu: &Gpu, samples: u32, ccw: bool, sliced: bool, glyphs: bool) {
        if !self.rasters.contains_key(&(samples, ccw, sliced)) {
            let r = self.make_raster(gpu, samples, ccw, sliced, false, false);
            self.rasters.insert((samples, ccw, sliced), r);
        }
        if glyphs && !self.glyph_rasters.contains_key(&(samples, ccw, sliced)) {
            let r = self.make_raster(gpu, samples, ccw, sliced, true, false);
            self.glyph_rasters.insert((samples, ccw, sliced), r);
            let v = self.make_raster(gpu, samples, ccw, sliced, true, true);
            self.vine_rasters.insert((samples, ccw, sliced), v);
        }
    }

    fn shade(&mut self, gpu: &Gpu, ms: bool, shadows: bool, kind: usize) {
        if !self.shades.contains_key(&(ms, shadows, kind)) {
            let p = self.make_shade(gpu, ms, shadows, kind);
            self.shades.insert((ms, shadows, kind), p);
        }
    }

    /// The raster's camera block and group, the laps' group, the stamped cells' raster's group
    /// (both), and the shared quad index.
    fn draw_buffers(&self, gpu: &Gpu) -> (wgpu::Buffer, wgpu::BindGroup, wgpu::BindGroup, wgpu::Buffer, wgpu::Buffer) {
        let raster_cam = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh raster camera"),
            size: RASTER_CAM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let raster_group = group(gpu, "mesh raster camera", &self.raster_cam_layout, &[(0, raster_cam.as_entire_binding())]);
        let lap_bytes = lap_table(self.wrap_z);
        let laps = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh laps"),
            size: lap_bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&laps, 0, &lap_bytes);
        let lap = || {
            wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &laps,
                offset: 0,
                size: wgpu::BufferSize::new(16),
            })
        };
        let laps_group = group(gpu, "mesh lap", &self.lap_layout, &[(0, lap())]);
        let quads: Vec<u16> = (0..MAX_QUADS)
            .flat_map(|q| {
                let b = (q * 4) as u16;
                [b, b + 1, b + 2, b, b + 2, b + 3]
            })
            .collect();
        let quad_index = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh quad index"),
            size: (quads.len() * 2) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST | blas_input(gpu),
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&quad_index, 0, bytemuck::cast_slice(&quads));
        (raster_cam, raster_group, laps_group, laps, quad_index)
    }
}

/// Split a dirty axis into in-bounds spans, wrapping at most one lap or clipping.
fn tile_spans(range: &std::ops::Range<u32>, size: u32, wraps: bool) -> Vec<(u32, u32)> {
    if size == 0 || range.start >= range.end {
        return Vec::new();
    }
    if !wraps {
        let (a, b) = (range.start.min(size), range.end.min(size));
        return if a < b { vec![(a, b)] } else { Vec::new() };
    }
    let a = range.start % size;
    let len = (range.end - range.start).min(size);
    let first = len.min(size - a);
    let mut spans = vec![(a, a + first)];
    if first < len {
        spans.push((0, len - first));
    }
    spans
}

impl MeshCore {
    /// Meshes for `renderer`'s world, which must have finished a frame; `bricks` are the
    /// render core's ([`super::render_core::RenderCore::bricks`]), which the sun march skips
    /// empty space over, and `sky_cut` the slicer's per-cell sky fan over them
    /// ([`super::render_core::RenderCore::sky_cut`]).
    pub fn new(gpu: &Gpu, renderer: &VoxelRenderer, bricks: (&wgpu::TextureView, &wgpu::TextureView), sky_cut: &SkyCut) -> Result<Self> {
        let p = renderer.params();
        ensure!(p.lit, "the mesh path draws the lit tier, as the core");
        // Its own camera layout, as the core's (`rcore.wgsl`'s group 1), when drawn alone.
        let cam_layout = core_cam_layout(gpu);
        ensure_torus_fits(&p)?;
        let pipes = MeshPipelines::build(gpu, renderer.world_layout(), &cam_layout, super::render_core::CorePipelines::spec_of(&p), p.wrap_z, false)?;
        Self::with_pipelines(gpu, renderer, bricks, sky_cut, pipes)
    }

    /// [`Self::new`] with pipelines compiled ahead ([`MeshPipelines::build`]; the render
    /// core's, whose camera layout they share, MESH-PRIMARY): the volume is read back and
    /// meshed here.
    pub fn with_pipelines(
        gpu: &Gpu,
        renderer: &VoxelRenderer,
        bricks: (&wgpu::TextureView, &wgpu::TextureView),
        sky_cut: &SkyCut,
        pipes: MeshPipelines,
    ) -> Result<Self> {
        Self::with_cells(gpu, renderer, bricks, sky_cut, pipes, None)
    }

    /// [`Self::with_pipelines`], meshed from `cells` (the CPU-side cells the volume was
    /// uploaded from, its texture order: the sink's pack master) when given, with no GPU
    /// read-back; from the volume read back otherwise.
    pub fn with_cells(
        gpu: &Gpu,
        renderer: &VoxelRenderer,
        bricks: (&wgpu::TextureView, &wgpu::TextureView),
        sky_cut: &SkyCut,
        pipes: MeshPipelines,
        cells: Option<&[[u8; 4]]>,
    ) -> Result<Self> {
        Self::build(gpu, renderer, bricks, sky_cut, pipes, cells, None)
    }

    /// RF-SWITCH 4a: [`Self::with_pipelines`] from whole meshes made off the presenter (the
    /// render feed's pack, [`MeshPrep::whole`]): their classes and meshes taken as they are,
    /// nothing read back or meshed here.
    pub fn with_whole(
        gpu: &Gpu,
        renderer: &VoxelRenderer,
        bricks: (&wgpu::TextureView, &wgpu::TextureView),
        sky_cut: &SkyCut,
        pipes: MeshPipelines,
        whole: WholeMeshes,
    ) -> Result<Self> {
        Self::build(gpu, renderer, bricks, sky_cut, pipes, None, Some(whole))
    }

    fn build(
        gpu: &Gpu,
        renderer: &VoxelRenderer,
        bricks: (&wgpu::TextureView, &wgpu::TextureView),
        sky_cut: &SkyCut,
        pipes: MeshPipelines,
        cells: Option<&[[u8; 4]]>,
        whole: Option<WholeMeshes>,
    ) -> Result<Self> {
        let started = Instant::now();
        let p = renderer.params();
        ensure!(p.lit, "the mesh path draws the lit tier, as the core");
        renderer
            .world_inputs()
            .context("the renderer has not finished a frame yet")?;
        let world = [p.width, p.height, p.depth];
        ensure!(p.width < 4096 && p.height <= 512 && p.depth < 2048, "cells pack in 12/9/11 bits");
        ensure_torus_fits(&p)?;
        let (solid, meshes) = match whole {
            Some(w) => {
                ensure!(w.classes.dims() == world && w.classes.wrap_z() == p.wrap_z, "whole meshes of another world");
                (w.classes, Some(w.meshes))
            }
            None => (Self::classes_of(gpu, renderer, world, cells)?.with_wrap_z(p.wrap_z), None),
        };
        let mut core = Self::from_solid(gpu, renderer, bricks, sky_cut, pipes, solid)?;
        match meshes {
            None => core.repack(gpu)?,
            Some(given) => {
                let mut all: Vec<ChunkMesh> = (0..core.slots.len()).map(|_| ChunkMesh::default()).collect();
                for (c, m) in given {
                    let i = core.chunk_index(c);
                    all[i] = m;
                }
                core.repack_with(gpu, all)?;
            }
        }
        core.build_ms = ms(started);
        gpu.check_alive()?;
        Ok(core)
    }

    /// The classes of `cells`, or of the volume read back.
    fn classes_of(gpu: &Gpu, renderer: &VoxelRenderer, world: [u32; 3], cells: Option<&[[u8; 4]]>) -> Result<Solid> {
        let p = renderer.params();
        Ok(match cells {
            Some(cells) => {
                ensure!(cells.len() == (p.width * p.height * p.depth) as usize, "one texel a cell");
                Solid::from_cells(world, cells)
            }
            None => {
                let (bytes, row) = read_volume(gpu, renderer.volume_view().texture(), [0, 0, 0], world)?;
                Solid::from_volume(world, &bytes, row)
            }
        }
        .with_wrap_z(p.wrap_z))
    }

    /// The shade's camera group: the camera block, the bricks, the sky cut's cells.
    fn cam_group_of(gpu: &Gpu, layout: &wgpu::BindGroupLayout, cam: &wgpu::Buffer, bricks: &(wgpu::TextureView, wgpu::TextureView), cells: &wgpu::Buffer, extra: &wgpu::Buffer) -> wgpu::BindGroup {
        group(gpu, "mesh shade camera", layout, &[
            (0, cam.as_entire_binding()),
            (1, wgpu::BindingResource::TextureView(&bricks.0)),
            (2, wgpu::BindingResource::TextureView(&bricks.1)),
            (super::render_core::skycut::BINDING, cells.as_entire_binding()),
            (super::render_core::fine_sun::BINDING, extra.as_entire_binding()),
        ])
    }

    /// MODELS-SHADOW: the render core's fine sun buffer (its models' sun map and the hidden
    /// cells, `render_core::fine_sun`) in place of this core's own empty one.
    pub(crate) fn set_extra(&mut self, gpu: &Gpu, extra: &wgpu::Buffer) {
        self.extra = extra.clone();
        let (cells, generation) = self.sky_cut.cells();
        self.cam_group = Self::cam_group_of(gpu, &self.pipes.cam_layout, &self.cam_buffer, &self.cam_bricks, &cells, &self.extra);
        self.sky_cut_gen = generation;
    }

    /// A mesh core of `solid`'s classes, its pool not laid out yet.
    fn from_solid(
        gpu: &Gpu,
        renderer: &VoxelRenderer,
        bricks: (&wgpu::TextureView, &wgpu::TextureView),
        sky_cut: &SkyCut,
        pipes: MeshPipelines,
        solid: Solid,
    ) -> Result<Self> {
        let p = renderer.params();
        let world = [p.width, p.height, p.depth];
        let (raster_cam, raster_group, laps_group, lap_buffer, quad_index) = pipes.draw_buffers(gpu);
        let vines = vines::Vines::new(gpu);
        let glyph_group = vines.group(gpu, &pipes, &raster_cam, &lap_buffer);
        let cam_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh shade camera"),
            size: CAM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bricks = (bricks.0.clone(), bricks.1.clone());
        let (cells, sky_cut_gen) = sky_cut.cells();
        let extra = super::render_core::fine_sun::placeholder(gpu);
        let cam_group = Self::cam_group_of(gpu, &pipes.cam_layout, &cam_buffer, &bricks, &cells, &extra);

        let indirect_cap = 4096;
        let indirect = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh draws"),
            size: indirect_cap * 20,
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let chunks = solid.chunk_dims();
        let n = (chunks[0] * chunks[1] * chunks[2]) as usize;
        let figure_tiles = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("figure screen tiles"),
            size: VINE_TILE_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Standalone mesh callers have no figure planner. Keep their full depth override.
        gpu.queue.write_buffer(&figure_tiles, 0, &[255; VINE_TILE_BYTES]);
        let core = Self {
            figure_tiles,
            cull: cull::Cull::default(),
            last_cull_ms: 0.0,
            world,
            solid,
            slots: vec![Slot::default(); n],
            cells: vec![Default::default(); n],
            positions: vertex_buffer(gpu, "mesh positions", 16),
            faces: vertex_buffer(gpu, "mesh faces", 16),
            capacity: 0,
            used: 0,
            free: Vec::new(),
            quad_index,
            indirect,
            indirect_cap,
            laps_group,
            raster_cam,
            raster_group,
            glyph_group, lap_buffer, vines,
            pipes,
            attached: None,
            sample_offer: None,
            attaches: 0,
            volume: renderer.volume_view().texture().clone(),
            head_read: gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("mesh extra count"),
                size: 16,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            cam_buffer,
            cam_group,
            cam_bricks: bricks,
            sky_cut_gen,
            extra,
            sky_cut: sky_cut.clone(),
            targets: None,
            cap: None,
            pending: None,
            hidden_owed: false,
            shade_cap: ShadeCap::OFF,
            one_light_band: [0.0; 2],
            one_light_texel: false,
            probe_vine_surface: false,
            floor_room_cap: 0,
            pool_room_cap: None,
            traced_water: false,
            counts: super::work_count::WorkCounter::new(gpu, "mesh work counters"),
            last_laps: (0, 0),
            motion_passes: 0,
            job_room: job_room::Room::new(),
            job_counts: job_room::Counts::new(gpu),
            job_floor: job_room::FLOOR_JOBS,
            split_extra: true,
            recast_probes: false,
            regroup_samples: false,
            timing: super::timing::Timing::default(),
            prev_view_proj: None,
            build_ms: 0.0,
            mesh_ms: 0.0,
            #[cfg(feature = "rtx")]
            rt_dirty: Vec::new(),
            #[cfg(feature = "rtx")]
            rt_track: false,
            #[cfg(feature = "rtx")]
            rt_shade: None,
        };
        Ok(core)
    }

    fn chunk_at(&self, i: usize) -> [u32; 3] {
        let c = self.solid.chunk_dims();
        let i = i as u32;
        let cy = i % c[1];
        let col = i / c[1];
        [col % c[0], cy, col / c[0]]
    }

    fn chunk_index(&self, at: [u32; 3]) -> usize {
        let c = self.solid.chunk_dims();
        ((at[2] * c[0] + at[0]) * c[1] + at[1]) as usize
    }

    /// Mesh `chunks` over the threads available.
    fn mesh(&self, chunks: &[usize]) -> Vec<ChunkMesh> {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
        if chunks.len() < 8 || threads == 1 {
            return chunks.iter().map(|&i| mesher::mesh_chunk(&self.solid, self.chunk_at(i))).collect();
        }
        let per = chunks.len().div_ceil(threads);
        std::thread::scope(|s| {
            let jobs: Vec<_> = chunks
                .chunks(per)
                .map(|part| s.spawn(move || part.iter().map(|&i| mesher::mesh_chunk(&self.solid, self.chunk_at(i))).collect::<Vec<_>>()))
                .collect();
            jobs.into_iter().flat_map(|j| j.join().expect("mesher thread")).collect()
        })
    }

    /// Mesh every chunk and lay the pool out afresh, a quarter spare.
    fn repack(&mut self, gpu: &Gpu) -> Result<()> {
        let all: Vec<usize> = (0..self.slots.len()).collect();
        let t = Instant::now();
        let meshes = self.mesh(&all);
        self.mesh_ms = ms(t);
        self.repack_with(gpu, meshes)
    }

    /// RB-UNTANGLE-2: the pool grown to hold `need` more vertices past its end, its contents
    /// copied over on the GPU (a copy recorded and submitted, no CPU meshing): what a chunk
    /// outgrowing the pool costs instead of a whole repack. False when the grown pool would
    /// pass the device's buffer limit (the caller repacks).
    fn grow(&mut self, gpu: &Gpu, need: u32) -> Result<bool> {
        let want = u64::from(self.used) + u64::from(need);
        let Ok(capacity) = pool_plan(want, self.pool_limit(gpu)) else { return Ok(false) };
        if capacity <= self.capacity {
            return Ok(false);
        }
        let positions = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh positions"),
            size: (u64::from(capacity) * 12).max(16),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC | blas_input(gpu),
            mapped_at_creation: false,
        });
        let faces = vertex_buffer(gpu, "mesh faces", u64::from(capacity) * 4);
        if self.used > 0 {
            // After the writes already queued into the old pool (a queue's writes run ahead of
            // the next submission's commands).
            let mut encoder = gpu.encoder("mesh pool grows");
            encoder.copy_buffer_to_buffer(&self.positions, 0, &positions, 0, u64::from(self.used) * 12);
            encoder.copy_buffer_to_buffer(&self.faces, 0, &faces, 0, u64::from(self.used) * 4);
            gpu.queue.submit([encoder.finish()]);
        }
        self.positions = positions;
        self.faces = faces;
        self.capacity = capacity;
        #[cfg(feature = "rtx")]
        if self.rt_track {
            self.rt_dirty = (0..self.slots.len()).collect();
        }
        Ok(true)
    }

    /// RB-UNTANGLE-2: **a whole world's classes and meshes made off the presenter**
    /// ([`MeshPrep::whole`]) taken in: the classes swapped in, the pool laid out afresh from
    /// the given meshes (as [`Self::repack`] lays out its own). No classing, no meshing here;
    /// the pool's writes are queued, never waited on. Chunks the meshes lack are empty.
    pub fn install_whole(&mut self, gpu: &Gpu, whole: WholeMeshes) -> Result<Remesh> {
        ensure!(whole.classes.dims() == self.solid.dims() && whole.classes.wrap_z() == self.solid.wrap_z(), "whole meshes of another world");
        let t = Instant::now();
        let mut meshes: Vec<ChunkMesh> = (0..self.slots.len()).map(|_| ChunkMesh::default()).collect();
        let mut quads = 0;
        for (c, m) in whole.meshes {
            quads += m.quads() as u64;
            let i = self.chunk_index(c);
            meshes[i] = m;
        }
        let hidden = self.solid.hidden().clone();
        self.solid = whole.classes;
        self.rehide(hidden);
        let chunks = meshes.len();
        self.repack_with(gpu, meshes)?;
        self.cap = None;
        Ok(Remesh { chunks, quads, mesh_ms: 0.0, upload_ms: ms(t), moved: chunks })
    }

    /// RB-UNTANGLE-3: **the prepared meshes of one group, shown this frame**: written as
    /// [`Self::install_prepared`] writes them, but never meshing anything here: when the pool
    /// cannot hold the group even grown (past the device's buffer limit), nothing of it is
    /// written and `None` comes back (whole meshes, a pool laid out afresh, are the way on).
    pub fn install_group(&mut self, gpu: &Gpu, meshes: Vec<([u32; 3], ChunkMesh)>) -> Result<Option<Remesh>> {
        if meshes.is_empty() {
            return Ok(Some(Remesh::default()));
        }
        self.hidden_owed |= !self.solid.hidden().is_empty();
        let (chunks, meshes): (Vec<usize>, Vec<ChunkMesh>) = meshes.into_iter().map(|(c, m)| (self.chunk_index(c), m)).unzip();
        // The room the chunks that outgrow their slots take, found as `write_meshes` finds it.
        let mut free = self.free.clone();
        let mut end = u64::from(self.used);
        for (&i, m) in chunks.iter().zip(&meshes) {
            let (quads, glyphs) = Self::counts(i, m)?;
            let total = quads + glyphs;
            if total <= self.slots[i].cap {
                continue;
            }
            let cap = total + total / 4 + 16;
            if take_free(&mut free, cap).is_none() {
                end += u64::from(cap) * 4;
            }
        }
        if end > u64::from(self.pool_room()) {
            let need = u32::try_from(end - u64::from(self.used)).unwrap_or(u32::MAX);
            if !self.grow(gpu, need)? {
                return Ok(None);
            }
        }
        self.write_meshes(gpu, &chunks, meshes, 0.0, false).map(Some)
    }

    /// RB-UNTANGLE-3: begin installing `stage` over several frames ([`Self::step_staged`]);
    /// the old meshes draw until it is shown. RB-UNTANGLE-4: a group joins what is staged
    /// already (one version shown at once); a whole world replaces it.
    pub fn stage(&mut self, gpu: &Gpu, stage: MeshStage) -> Result<()> {
        match stage {
            MeshStage::Whole(w) => self.stage_whole(gpu, w),
            MeshStage::Group(g) => {
                self.stage_meshes(g);
                Ok(())
            }
        }
    }

    /// RB-UNTANGLE-4: stage a whole world's classes and meshes into a pool of its own (what
    /// was staged before is given up: the whole supersedes it).
    pub fn stage_whole(&mut self, gpu: &Gpu, whole: WholeMeshes) -> Result<()> {
        ensure!(whole.classes.dims() == self.solid.dims() && whole.classes.wrap_z() == self.solid.wrap_z(), "whole meshes of another world");
        self.abandon_pending();
        let total: u64 = whole.meshes.iter().map(|(_, m)| m.positions.len() as u64).sum();
        let capacity = pool_plan(total, gpu.device.limits().max_buffer_size)?;
        let positions = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh positions"),
            size: (u64::from(capacity) * 12).max(16),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC | blas_input(gpu),
            mapped_at_creation: false,
        });
        let faces = vertex_buffer(gpu, "mesh faces", u64::from(capacity) * 4);
        let n = self.slots.len();
        let queue = whole.meshes.into_iter().map(|(c, m)| (self.chunk_index(c), m)).collect();
        self.pending = Some(Pending {
            whole: Some(WholePool { classes: whole.classes, positions, faces, capacity, used: 0, free: Vec::new(), slots: vec![Slot::default(); n], cells: vec![Default::default(); n] }),
            queue,
            ..Pending::default()
        });
        Ok(())
    }

    /// RB-UNTANGLE-4: stage chunk meshes on top of what is staged (the newest per chunk shows).
    /// RF-SWITCH 4a: a mesh carrying its chunk's classes stages them too (taken in at the
    /// flip, after any classes staged before).
    pub fn stage_meshes(&mut self, meshes: Vec<([u32; 3], ChunkMesh)>) {
        if meshes.is_empty() {
            return;
        }
        let mut q = Vec::with_capacity(meshes.len());
        let mut classes = Vec::new();
        for (c, mut m) in meshes {
            if let Some(cls) = m.classes.take() {
                classes.push((Solid::chunk_box(c), cls));
            }
            q.push((self.chunk_index(c), m));
        }
        let pending = self.pending.get_or_insert_with(Pending::default);
        match &mut pending.whole {
            Some(w) => classes.iter().for_each(|(b, cls)| w.classes.put_box(*b, cls)),
            None => pending.classes.extend(classes),
        }
        pending.queue.extend(q);
    }

    /// RB-UNTANGLE-4: stage the classes `cells` give `boxes` (origin, extent), taken in at the
    /// flip: worked out here (bounded by the boxes given), never shown before.
    pub fn stage_classes(&mut self, cells: &[[u8; 4]], boxes: &[([u32; 3], [u32; 3])]) -> Result<()> {
        if boxes.is_empty() {
            return Ok(());
        }
        ensure!(cells.len() == self.solid.dims().iter().map(|&v| v as usize).product::<usize>(), "one texel a cell");
        let pending = self.pending.get_or_insert_with(Pending::default);
        match &mut pending.whole {
            Some(w) => {
                w.classes.reload(cells, Some(boxes));
            }
            None => pending.classes.extend(boxes.iter().map(|&b| (b, self.solid.classes_of(cells, b)))),
        }
        Ok(())
    }

    /// RB-UNTANGLE-5 (checks): **the live pool takes nothing past what it holds**, as on a
    /// device whose buffer limit it had reached: no room past the vertices used, no growing
    /// (a staged chunk then finds no room: [`StagedStep::no_room`]). Lifted when the pool is
    /// laid out afresh (whole meshes installed or flipped, a repack).
    #[doc(hidden)]
    pub fn hold_pool_at_limit(&mut self) {
        self.pool_room_cap = Some(self.used);
    }

    /// The live pool's room, vertices: its capacity (held lower by [`Self::hold_pool_at_limit`]).
    fn pool_room(&self) -> u32 {
        self.pool_room_cap.map_or(self.capacity, |c| c.min(self.capacity))
    }

    /// The bytes of positions the live pool may grow to: the device's buffer limit (held at
    /// the vertices used by [`Self::hold_pool_at_limit`]).
    fn pool_limit(&self, gpu: &Gpu) -> u64 {
        let device = gpu.device.limits().max_buffer_size;
        self.pool_room_cap.map_or(device, |c| device.min(u64::from(c) * 12))
    }

    /// RB-UNTANGLE-4: a replacement renderer's volume read from now on ([`super::render_core::RenderCore::rebind`]).
    pub fn rebind(&mut self, renderer: &VoxelRenderer) {
        self.volume = renderer.volume_view().texture().clone();
    }

    /// RB-UNTANGLE-4: whether the volume read is `renderer`'s (checks).
    pub fn volume_is(&self, renderer: &VoxelRenderer) -> bool {
        *renderer.volume_view().texture() == self.volume
    }

    /// RB-UNTANGLE-3: whether a staged install is still going in (RB-UNTANGLE-4: anything
    /// staged and not yet flipped).
    pub fn staging(&self) -> bool {
        self.pending.is_some()
    }

    /// RB-UNTANGLE-4: every staged mesh is written: the flip may come.
    pub fn pending_ready(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.queue.is_empty())
    }

    /// RB-UNTANGLE-4: write up to `budget` quads more of what is staged (one mesh at least),
    /// showing nothing. With no room even grown (past the device's buffer limit) what was
    /// staged is given up (`no_room`: whole meshes, a pool laid out afresh, are the way on).
    /// Queued, never waited on.
    pub fn step_pending(&mut self, gpu: &Gpu, budget: u64) -> Result<StagedStep> {
        let Some(mut p) = self.pending.take() else { return Ok(StagedStep::default()) };
        let mut out = StagedStep::default();
        while let Some((_, m)) = p.queue.front() {
            let q = m.quads() as u64;
            if out.quads > 0 && out.quads + q > budget {
                break;
            }
            let (i, m) = p.queue.pop_front().unwrap();
            let (gq, gg) = Self::counts(i, &m)?;
            let need = gq + gg;
            match &mut p.whole {
                Some(w) => {
                    let old = w.slots[i];
                    let (base, cap) = if need <= old.cap {
                        (old.base, old.cap)
                    } else {
                        let cap = if old.cap == 0 { need } else { need + need / 4 + 16 };
                        let base = match take_free(&mut w.free, cap) {
                            Some(base) => base,
                            None if u64::from(w.used) + u64::from(cap) * 4 <= u64::from(w.capacity) => {
                                w.used += cap * 4;
                                w.used - cap * 4
                            }
                            None => {
                                out.no_room = true;
                                return Ok(out);
                            }
                        };
                        if old.cap > 0 {
                            w.free.push((old.base, old.cap));
                        }
                        (base, cap)
                    };
                    if !m.positions.is_empty() {
                        gpu.queue.write_buffer(&w.positions, u64::from(base) * 12, bytemuck::cast_slice(&m.positions));
                        gpu.queue.write_buffer(&w.faces, u64::from(base) * 4, bytemuck::cast_slice(&m.faces));
                    }
                    w.slots[i] = Slot { base, cap, quads: gq, glyphs: gg, terrain: terrain_hash(&m) };
                    w.cells[i] = (m.glyph_cells, m.stop_cells);
                }
                None => {
                    let cap = need + need / 4 + 16;
                    let base = match take_free(&mut self.free, cap) {
                        Some(base) => base,
                        None if self.used + cap * 4 <= self.pool_room() || self.grow(gpu, cap * 4)? => {
                            self.used += cap * 4;
                            self.used - cap * 4
                        }
                        None => {
                            // No room even grown: what was staged is given up, its room back.
                            for (_, slot, _) in p.written.drain(..) {
                                self.free.push((slot.base, slot.cap));
                            }
                            out.no_room = true;
                            return Ok(out);
                        }
                    };
                    self.write(gpu, base, &m);
                    let slot = Slot { base, cap, quads: gq, glyphs: gg, terrain: terrain_hash(&m) };
                    p.written.push((i, slot, (m.glyph_cells, m.stop_cells)));
                }
            }
            out.quads += q;
            p.quads += q;
            p.chunks += 1;
        }
        self.pending = Some(p);
        Ok(out)
    }

    /// RB-UNTANGLE-4: **the flip**: everything staged becomes the core's at once (a world's
    /// pool and classes swapped in, or the written chunks' slots switched over and the staged
    /// classes taken in), the slice caps rebuilt from the new classes. `None` while a mesh is
    /// still to write (or nothing is staged).
    pub fn flip_pending(&mut self) -> Option<Remesh> {
        if !self.pending_ready() {
            return None;
        }
        let p = self.pending.take()?;
        let t = Instant::now();
        let chunks = match p.whole {
            Some(w) => {
                let hidden = self.solid.hidden().clone();
                self.solid = w.classes;
                self.rehide(hidden);
                self.positions = w.positions;
                self.faces = w.faces;
                self.capacity = w.capacity;
                self.used = w.used;
                self.free = w.free;
                self.pool_room_cap = None;
                self.slots = w.slots;
                self.cells = w.cells;
                #[cfg(feature = "rtx")]
                if self.rt_track {
                    self.rt_dirty = (0..self.slots.len()).collect();
                }
                self.slots.len()
            }
            None => {
                for (i, slot, c) in p.written {
                    let old = self.slots[i];
                    if old.cap > 0 {
                        self.free.push((old.base, old.cap));
                    }
                    self.slots[i] = slot;
                    self.cells[i] = c;
                    #[cfg(feature = "rtx")]
                    if self.rt_track {
                        self.rt_dirty.push(i);
                    }
                }
                p.chunks
            }
        };
        for (b, classes) in &p.classes {
            self.solid.put_box(*b, classes);
        }
        self.hidden_owed |= !self.solid.hidden().is_empty();
        self.cap = None;
        Some(Remesh { chunks, quads: p.quads, mesh_ms: 0.0, upload_ms: ms(t), moved: chunks })
    }

    /// RB-UNTANGLE-3: write up to `budget` quads more of the staged install (one mesh at
    /// least); the frame that writes its last shows it whole ([`Self::step_pending`], then
    /// [`Self::flip_pending`]). Queued, never waited on.
    pub fn step_staged(&mut self, gpu: &Gpu, budget: u64) -> Result<StagedStep> {
        let mut out = self.step_pending(gpu, budget)?;
        if !out.no_room {
            out.shown = self.flip_pending();
        }
        Ok(out)
    }

    /// RB-UNTANGLE-4: what is staged given up: room written in the live pool back to it (a
    /// world's own pool just goes).
    pub fn abandon_pending(&mut self) {
        if let Some(p) = self.pending.take()
            && p.whole.is_none()
        {
            for (_, slot, _) in p.written {
                self.free.push((slot.base, slot.cap));
            }
        }
    }

    /// RB-UNTANGLE-3: the classes brought up to `cells` over `boxes` (origin, extent), no
    /// meshing: what the chunk meshes made off the presenter were made from. RB-UNTANGLE-4:
    /// at once (the slice caps rebuilt from them); the split sink stages its classes instead
    /// ([`Self::stage_classes`]).
    pub fn reload_classes(&mut self, cells: &[[u8; 4]], boxes: &[([u32; 3], [u32; 3])]) -> Result<()> {
        ensure!(cells.len() == self.solid.dims().iter().map(|&v| v as usize).product::<usize>(), "one texel a cell");
        if !boxes.is_empty() {
            self.solid.reload(cells, Some(boxes));
            self.cap = None;
        }
        Ok(())
    }

    /// The pool laid out afresh from `meshes` (chunk `i`'s at `i`), a quarter spare.
    fn repack_with(&mut self, gpu: &Gpu, meshes: Vec<ChunkMesh>) -> Result<()> {
        // RB-UNTANGLE-3: a group staged into the old pool has nowhere to go.
        self.pending = None;
        self.pool_room_cap = None;
        let total: u64 = meshes.iter().map(|m| m.positions.len() as u64).sum();
        let capacity = pool_plan(total, gpu.device.limits().max_buffer_size)?;
        self.free.clear();
        self.positions = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh positions"),
            size: (u64::from(capacity) * 12).max(16),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC | blas_input(gpu),
            mapped_at_creation: false,
        });
        #[cfg(feature = "rtx")]
        if self.rt_track {
            self.rt_dirty = (0..self.slots.len()).collect();
        }
        self.faces = vertex_buffer(gpu, "mesh faces", u64::from(capacity) * 4);
        self.capacity = capacity;
        self.used = 0;
        for (i, m) in meshes.into_iter().enumerate() {
            let (quads, glyphs) = Self::counts(i, &m)?;
            self.slots[i] = Slot {
                base: self.used,
                cap: quads + glyphs,
                quads,
                glyphs,
                terrain: terrain_hash(&m),
            };
            self.write(gpu, self.used, &m);
            self.used += (quads + glyphs) * 4;
            self.cells[i] = (m.glyph_cells, m.stop_cells);
        }
        Ok(())
    }

    /// A chunk mesh's terrain and stamped quads, each a draw of its own (at most [`MAX_QUADS`]).
    fn counts(i: usize, m: &ChunkMesh) -> Result<(u32, u32)> {
        let (quads, glyphs) = (m.terrain_quads() as u32, m.glyphs as u32);
        ensure!(quads <= MAX_QUADS && glyphs <= MAX_QUADS, "chunk {i} has {quads} + {glyphs} quads, over {MAX_QUADS}");
        Ok((quads, glyphs))
    }

    fn write(&self, gpu: &Gpu, base: u32, m: &ChunkMesh) {
        if m.positions.is_empty() {
            return;
        }
        gpu.queue.write_buffer(&self.positions, u64::from(base) * 12, bytemuck::cast_slice(&m.positions));
        gpu.queue.write_buffer(&self.faces, u64::from(base) * 4, bytemuck::cast_slice(&m.faces));
    }

    /// MODELS-WORLD: classes taken in from elsewhere keep the hidden cells, and the chunks
    /// holding them are owed a remesh (the meshes that came with them were made without).
    fn rehide(&mut self, hidden: std::sync::Arc<[u32]>) {
        self.solid.set_hidden(hidden);
        self.hidden_owed = !self.solid.hidden().is_empty();
    }

    /// **MODELS-WORLD: the cells `cells` (world cells, any order) drawn as open** from now on:
    /// the cells a building model stands in for (a hunter's rack's or a latrine's timber).
    /// The world's volume, its light and its bricks are not touched; only the meshes of the
    /// chunks touching a cell that changes (or that are owed one) are made again, queued.
    pub fn set_hidden(&mut self, gpu: &Gpu, cells: &[[u32; 3]]) -> Result<Remesh> {
        let [w, h, d] = self.world;
        let mut list: Vec<u32> = cells
            .iter()
            .filter(|c| c[0] < w && c[1] < h && c[2] < d)
            .map(|c| (c[2] * h + c[1]) * w + c[0])
            .collect();
        list.sort_unstable();
        list.dedup();
        let same = *self.solid.hidden().as_ref() == *list.as_slice();
        if same && !self.hidden_owed {
            return Ok(Remesh::default());
        }
        let mut chunks: Vec<[u32; 3]> = if same { Vec::new() } else { self.solid.set_hidden(list.into()) };
        if std::mem::take(&mut self.hidden_owed) {
            chunks.extend(self.solid.hidden_chunks());
        }
        let mut idx: Vec<usize> = chunks.into_iter().map(|c| self.chunk_index(c)).collect();
        idx.sort_unstable();
        idx.dedup();
        if idx.is_empty() {
            return Ok(Remesh::default());
        }
        self.remesh_with(gpu, &idx, false)
    }

    /// Remesh `chunks` and upload them, waiting for the upload (a tool's timed path); a chunk
    /// that outgrows its slot moves to a freed slot or the pool's end (a full repack when
    /// neither has room).
    pub fn remesh(&mut self, gpu: &Gpu, chunks: &[usize]) -> Result<Remesh> {
        self.remesh_with(gpu, chunks, true)
    }

    /// [`Self::remesh`]; `wait`: submit and wait for the writes (the timed path). The frame
    /// path (D5) only queues them: the frame's own submission carries them ahead of the
    /// raster and the acceleration structure builds that read them.
    fn remesh_with(&mut self, gpu: &Gpu, chunks: &[usize], wait_upload: bool) -> Result<Remesh> {
        let t = Instant::now();
        let meshes = self.mesh(chunks);
        let mesh_ms = ms(t);
        self.write_meshes(gpu, chunks, meshes, mesh_ms, wait_upload)
    }

    /// RB-UNTANGLE: `meshes` (chunk `chunks[k]`'s mesh at `k`, as [`mesher::mesh_chunk`] makes
    /// it from this core's classes) into the pool, as [`Self::remesh`] writes what it meshed.
    fn write_meshes(&mut self, gpu: &Gpu, chunks: &[usize], meshes: Vec<ChunkMesh>, mesh_ms: f64, wait_upload: bool) -> Result<Remesh> {
        let t = Instant::now();
        let mut out = Remesh {
            chunks: chunks.len(),
            mesh_ms,
            ..Default::default()
        };
        for (&i, m) in chunks.iter().zip(meshes) {
            let (quads, glyphs) = Self::counts(i, &m)?;
            let total = quads + glyphs;
            out.quads += u64::from(total);
            #[cfg(feature = "rtx")]
            if self.rt_track {
                self.rt_dirty.push(i);
            }
            let slot = &mut self.slots[i];
            if total <= slot.cap {
                slot.quads = quads;
                slot.glyphs = glyphs;
                slot.terrain = terrain_hash(&m);
                let base = slot.base;
                self.write(gpu, base, &m);
                self.cells[i] = (m.glyph_cells, m.stop_cells);
                continue;
            }
            let cap = total + total / 4 + 16;
            let old = (slot.base, slot.cap);
            let base = match take_free(&mut self.free, cap) {
                Some(base) => base,
                None if self.used + cap * 4 <= self.pool_room() => {
                    self.used += cap * 4;
                    self.used - cap * 4
                }
                // RB-UNTANGLE-2: the pool grown on the GPU, nothing meshed again here.
                None if self.grow(gpu, cap * 4)? => {
                    self.used += cap * 4;
                    self.used - cap * 4
                }
                None => {
                    // The pool is full: everything meshed afresh (this chunk's new mesh with it).
                    self.repack(gpu)?;
                    out.moved = chunks.len();
                    break;
                }
            };
            if old.1 > 0 {
                self.free.push(old);
            }
            let slot = &mut self.slots[i];
            *slot = Slot {
                base,
                cap,
                quads,
                glyphs,
                terrain: terrain_hash(&m),
            };
            out.moved += 1;
            self.write(gpu, base, &m);
            self.cells[i] = (m.glyph_cells, m.stop_cells);
        }
        if wait_upload {
            let submission = gpu.queue.submit([]);
            wait(gpu, submission)?;
        }
        out.upload_ms = ms(t);
        self.cap = None;
        Ok(out)
    }

    /// The chunks a change to `cell` can alter ([`mesher::touching`]).
    pub fn chunks_touching(&self, cell: [u32; 3]) -> Vec<usize> {
        let mut out = Vec::new();
        mesher::touching(self.world, self.solid.wrap_z(), cell, |c| {
            let i = self.chunk_index(c);
            if !out.contains(&i) {
                out.push(i);
            }
        });
        out
    }

    /// Set one cell terrain or open in the meshes' copy (not the renderer's volume) and
    /// remesh what it touches: a dig's cost.
    pub fn dig(&mut self, gpu: &Gpu, cell: [u32; 3], solid: bool) -> Result<Remesh> {
        self.solid.set(cell[0], cell[1], cell[2], solid);
        let chunks = self.chunks_touching(cell);
        self.remesh(gpu, &chunks)
    }

    /// Whether a cell is terrain in the meshes' copy.
    pub fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        self.solid.get(x, y, z)
    }

    /// The render core's dirty list: read `tiles` (every level) back from the renderer's
    /// volume, after their cells were uploaded, and remesh the chunks they and their borders
    /// touch.
    pub fn update_tiles(&mut self, gpu: &Gpu, renderer: &VoxelRenderer, tiles: &[TileBox]) -> Result<Remesh> {
        ensure!(*renderer.volume_view().texture() == self.volume, "another renderer's volume");
        self.update_tiles_here(gpu, tiles)
    }

    /// The whole volume read back again and the chunks whose cells changed remeshed, with
    /// their neighbours across each face: the render core's full brick rebuild (no dirty list
    /// known), until the remesh comes from the CPU-side cells (MESH-GLYPHS).
    pub fn refresh(&mut self, gpu: &Gpu) -> Result<Remesh> {
        let (bytes, row) = read_volume(gpu, &self.volume, [0, 0, 0], self.world)?;
        let fresh = Solid::from_volume(self.world, &bytes, row).with_wrap_z(self.solid.wrap_z());
        drop(bytes);
        let changed = self.solid.changed_chunks(&fresh);
        self.solid = fresh;
        let c = self.solid.chunk_dims();
        let mut chunks = Vec::new();
        for [x, y, z] in changed {
            let (x, y, z) = (x as i32, y as i32, z as i32);
            for [dx, dy, dz] in [[0, 0, 0], [1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]] {
                let (ny, mut nz) = (y + dy, z + dz);
                // z round the world on a torus, as x.
                if self.solid.wrap_z() {
                    nz = nz.rem_euclid(c[2] as i32);
                }
                if ny < 0 || ny >= c[1] as i32 || nz < 0 || nz >= c[2] as i32 {
                    continue;
                }
                let nx = (x + dx).rem_euclid(c[0] as i32) as u32;
                let i = self.chunk_index([nx, ny as u32, nz as u32]);
                if !chunks.contains(&i) {
                    chunks.push(i);
                }
            }
        }
        if chunks.is_empty() {
            return Ok(Remesh::default());
        }
        self.remesh(gpu, &chunks)
    }

    /// MESH-GLYPHS: the meshes brought up to `cells` (the CPU-side cells the volume was
    /// uploaded from, as [`Self::with_cells`]) over `tiles` (every level), or over the whole
    /// world (`None`): the cells there classed afresh, and the chunks whose meshes that can
    /// change remeshed. No GPU read-back.
    pub fn sync(&mut self, gpu: &Gpu, cells: &[[u8; 4]], tiles: Option<&[TileBox]>) -> Result<Remesh> {
        self.sync_with(gpu, cells, tiles, true)
    }

    /// [`Self::sync`] on a frame's path (D5): the vertex writes queued, nothing waited on;
    /// the frame's submission carries them ahead of what reads them.
    pub fn sync_queued(&mut self, gpu: &Gpu, cells: &[[u8; 4]], tiles: Option<&[TileBox]>) -> Result<Remesh> {
        self.sync_with(gpu, cells, tiles, false)
    }

    /// RB-UNTANGLE: meshes made off the presenter ([`MeshPrep`]) from the same `cells`, over
    /// the cell boxes whose classes may have changed (origin, extent; as [`Solid::reload`]
    /// takes them). This core's classes are brought up to `cells` over `boxes` (a scan of the
    /// boxes alone, no meshing), then the given chunk meshes are written as [`Self::remesh`]
    /// writes its own. Queued, never waited on.
    pub fn install_prepared(&mut self, gpu: &Gpu, cells: &[[u8; 4]], boxes: &[([u32; 3], [u32; 3])], meshes: Vec<([u32; 3], ChunkMesh)>) -> Result<Remesh> {
        ensure!(cells.len() == self.solid.dims().iter().map(|&v| v as usize).product::<usize>(), "one texel a cell");
        let t = Instant::now();
        if !boxes.is_empty() {
            self.solid.reload(cells, Some(boxes));
        }
        let class_ms = ms(t);
        if meshes.is_empty() {
            return Ok(Remesh { mesh_ms: class_ms, ..Remesh::default() });
        }
        let (chunks, meshes): (Vec<usize>, Vec<ChunkMesh>) = meshes.into_iter().map(|(c, m)| (self.chunk_index(c), m)).unzip();
        self.hidden_owed |= !self.solid.hidden().is_empty();
        self.write_meshes(gpu, &chunks, meshes, class_ms, false)
    }

    fn sync_with(&mut self, gpu: &Gpu, cells: &[[u8; 4]], tiles: Option<&[TileBox]>, wait_upload: bool) -> Result<Remesh> {
        let [w, h, d] = self.world;
        let boxes: Option<Vec<([u32; 3], [u32; 3])>> = tiles.map(|tiles| {
            tiles
                .iter()
                .filter(|t| t.x.start < t.x.end && t.z.start < t.z.end.min(d))
                .map(|t| ([t.x.start % w, 0, t.z.start], [(t.x.end - t.x.start).min(w), h, t.z.end.min(d) - t.z.start]))
                .collect()
        });
        self.sync_boxes(gpu, cells, boxes.as_deref(), wait_upload)
    }

    /// [`Self::sync`] over dirty 8^3 bricks (`cubarium_gpu::voxel::BRICK`; the snapshot's
    /// dirty-brick numbering, x fastest, then y, then z).
    pub fn sync_bricks(&mut self, gpu: &Gpu, cells: &[[u8; 4]], bricks: &[u32]) -> Result<Remesh> {
        use crate::voxel::BRICK;
        let [w, h, _] = self.world;
        let (bw, bh) = (w.div_ceil(BRICK), h.div_ceil(BRICK));
        let boxes: Vec<([u32; 3], [u32; 3])> = bricks
            .iter()
            .map(|&b| ([(b % bw) * BRICK, ((b / bw) % bh) * BRICK, (b / (bw * bh)) * BRICK], [BRICK; 3]))
            .collect();
        self.sync_boxes(gpu, cells, Some(&boxes), true)
    }

    fn sync_boxes(&mut self, gpu: &Gpu, cells: &[[u8; 4]], boxes: Option<&[([u32; 3], [u32; 3])]>, wait_upload: bool) -> Result<Remesh> {
        ensure!(cells.len() == self.solid.dims().iter().map(|&v| v as usize).product::<usize>(), "one texel a cell");
        let t = Instant::now();
        let changed = self.solid.reload(cells, boxes);
        let class_ms = ms(t);
        let chunks: Vec<usize> = changed.into_iter().map(|c| self.chunk_index(c)).collect();
        let mut out = if chunks.is_empty() { Remesh::default() } else { self.remesh_with(gpu, &chunks, wait_upload)? };
        out.mesh_ms += class_ms;
        Ok(out)
    }

    /// Chunk `i`'s stamped cells and its sun stoppers (`mesher::pack_cell`: x | y << 12 |
    /// z << 21), from the CPU-side cells: RTX-APP's stop geometry is built from these.
    pub fn chunk_cells(&self, i: usize) -> (&[u32], &[u32]) {
        let (g, s) = &self.cells[i];
        (g, s)
    }

    /// How many chunks there are.
    pub fn chunk_count(&self) -> usize {
        self.slots.len()
    }

    /// The meshes as the pool holds them, read back (a check, never on a frame or edit path):
    /// each chunk's quads in pool order, as [`mesher::mesh_chunk`] gives them, with the lists.
    pub fn read_meshes(&self, gpu: &Gpu) -> Result<Vec<ChunkMesh>> {
        let read = |buffer: &wgpu::Buffer, bytes: u64| -> Result<Vec<u8>> {
            let staging = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("mesh pool readback"),
                size: bytes.max(4),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = gpu.encoder("mesh pool readback");
            encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, bytes.max(4));
            let submission = gpu.queue.submit([encoder.finish()]);
            let slice = staging.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            wait(gpu, submission)?;
            let out = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("pool readback: {e:?}"))?.to_vec();
            staging.unmap();
            Ok(out)
        };
        let used = u64::from(self.used);
        let positions: Vec<[f32; 3]> = bytemuck::cast_slice(&read(&self.positions, used * 12)?[..(used * 12) as usize]).to_vec();
        let faces: Vec<u32> = bytemuck::cast_slice(&read(&self.faces, used * 4)?[..(used * 4) as usize]).to_vec();
        Ok(self
            .slots
            .iter()
            .zip(&self.cells)
            .map(|(s, (g, st))| {
                let range = s.base as usize..(s.base + 4 * (s.quads + s.glyphs)) as usize;
                ChunkMesh {
                    positions: positions[range.clone()].to_vec(),
                    faces: faces[range].to_vec(),
                    glyphs: s.glyphs as usize,
                    glyph_cells: g.clone(),
                    stop_cells: st.clone(),
                    classes: None,
                }
            })
            .collect())
    }

    /// Every chunk meshed afresh from this core's CPU-side cells, in chunk order: what a new
    /// core over the same cells would hold.
    pub fn fresh_meshes(&self) -> Vec<ChunkMesh> {
        let all: Vec<usize> = (0..self.slots.len()).collect();
        self.mesh(&all)
    }

    /// Whether this core's CPU-side classes equal those of `cells` (a check).
    pub fn classes_match(&self, cells: &[[u8; 4]]) -> bool {
        self.solid == Solid::from_cells(self.world, cells).with_wrap_z(self.solid.wrap_z())
    }

    /// [`Self::update_tiles`] from the volume this was built from.
    pub fn update_tiles_here(&mut self, gpu: &Gpu, tiles: &[TileBox]) -> Result<Remesh> {
        let [w, h, d] = self.world;
        let mut chunks = Vec::new();
        for tile in tiles {
            let xs = tile_spans(&tile.x, w, true);
            for (z0, z1) in tile_spans(&tile.z, d, self.solid.wrap_z()) {
                for &(a, b) in &xs {
                    let (bytes, row) = read_volume(gpu, &self.volume, [a, 0, z0], [b - a, h, z1 - z0])?;
                    self.solid.load_region([a, 0, z0], [b - a, h, z1 - z0], &bytes, row);
                    // One cell past each side: a neighbour's face may now show or hide.
                    let cd = self.solid.chunk_dims();
                    let xs: Vec<u32> = (i64::from(a) - 1..=i64::from(b)).map(|x| x.rem_euclid(i64::from(w)) as u32 / CHUNK).collect();
                    // z one past each side too: clipped to the strip, round the world on a torus.
                    let zs: Vec<u32> = if self.solid.wrap_z() {
                        (i64::from(z0) - 1..=i64::from(z1)).map(|z| z.rem_euclid(i64::from(d)) as u32 / CHUNK).collect()
                    } else {
                        (z0.saturating_sub(1)..=z1.min(d - 1)).map(|z| z / CHUNK).collect()
                    };
                    for &x in &xs {
                        for &z in &zs {
                            for y in 0..cd[1] {
                                let i = self.chunk_index([x, y, z]);
                                if !chunks.contains(&i) {
                                    chunks.push(i);
                                }
                            }
                        }
                    }
                }
            }
        }
        self.remesh(gpu, &chunks)
    }

    pub fn stats(&self) -> MeshStats {
        let quads: u64 = self.slots.iter().map(|s| u64::from(s.quads)).sum();
        let glyph_quads: u64 = self.slots.iter().map(|s| u64::from(s.glyphs)).sum();
        MeshStats {
            chunks: self.slots.len(),
            nonempty: self.slots.iter().filter(|s| s.quads + s.glyphs > 0).count(),
            quads,
            glyph_quads,
            glyph_cells: self.cells.iter().map(|c| c.0.len() as u64).sum(),
            vertex_bytes: (quads + glyph_quads) * 4 * 16,
            pool_bytes: u64::from(self.capacity) * 16,
            index_bytes: u64::from(MAX_QUADS) * 12,
            cpu_bytes: u64::from(self.world[0]) * u64::from(self.world[1]) * u64::from(self.world[2]),
        }
    }

    /// CPU time spent constructing the last frame's mesh draw list, excluding upload.
    pub fn last_cull_ms(&self) -> f64 {
        self.last_cull_ms
    }

    /// FAR-512: count the shade and extra passes' work from the next frame (a debug switch;
    /// [`MeshCore::work_counts`] reads them).
    pub fn set_counting(&mut self, gpu: &Gpu, on: bool) {
        self.counts.set(gpu, on);
    }

    /// FAR-512: split the extra pass (its shades within the cap made a texel a thread: the
    /// same picture, faster where many pixels are listed) or not (one pass, as before).
    pub fn set_split_extra(&mut self, on: bool) {
        self.split_extra = on;
    }

    /// FIX-R4: a debug switch. On, a capped texel whose class probe cast its sun and which is
    /// then shaded in full casts that sun again (before FIX-R4); off (the default), the full
    /// shade takes the probe's answer. The same picture either way; the work counters'
    /// `probes_lost`, `probes_reused` and `extra_suns` show the difference.
    pub fn set_recast_probes(&mut self, on: bool) {
        self.recast_probes = on;
    }

    /// FAR-512: the last frame's shade and extra counters (`mesh_shade.wgsl`'s `MS_N_*`), with
    /// counting on; waits on the GPU.
    pub fn work_counts(&self, gpu: &Gpu) -> Result<[u32; super::work_count::WorkCounter::SLOTS]> {
        self.counts.read(gpu)
    }

    /// RC-LOD: the far-zoom cap the extra pass shades with from the next frame (`OFF` until
    /// set: the bake-off's own frames; the render core sets its own each frame).
    pub fn set_shade_cap(&mut self, cap: ShadeCap) {
        self.shade_cap = cap;
    }

    /// WATER-FAR-3, diagnostics only: cap the floors the mesh lends the water at `bytes`
    /// (0: the device's limit), as on a device whose storage binding is that small. The
    /// buffers are made again on the next frame.
    #[doc(hidden)]
    pub fn set_floor_room_cap(&mut self, bytes: u64) {
        if bytes != self.floor_room_cap {
            self.floor_room_cap = bytes;
            self.targets = None;
            self.attached = None;
        }
    }

    /// Select before recording: changing the consumer rebuilds the bindings and floor room
    /// together, so the very first traced frame has full room. Screen water keeps one entry.
    pub(crate) fn set_traced_water(&mut self, on: bool) {
        if on != self.traced_water {
            self.traced_water = on;
            self.targets = None;
            self.attached = None;
        }
    }

    /// Forget last frame's view: the next frame's motion is zero.
    pub fn reset_history(&mut self) {
        self.prev_view_proj = None;
    }

    fn ensure_targets(&mut self, gpu: &Gpu, size: (u32, u32), samples: u32) {
        if self.targets.as_ref().is_some_and(|t| t.size == size && t.samples == samples) {
            return;
        }
        use wgpu::TextureFormat as F;
        use wgpu::TextureUsages as U;
        let rw = U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_SRC;
        let vis = image(gpu, "mesh visibility", size, samples, VIS, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
        let depth = image(gpu, "mesh depth buffer", size, samples, DEPTH, U::RENDER_ATTACHMENT);
        let colour = image(gpu, "mesh centre colour", size, 1, F::Rgba16Float, rw);
        let final_ = image(gpu, "mesh final colour", size, 1, F::Rgba16Float, rw);
        let depth_out = image(gpu, "mesh view depth", size, 1, F::Rg32Float, rw);
        let surface = image(gpu, "mesh surface", size, 1, F::Rgba32Uint, rw);
        let motion = image(gpu, "mesh motion", size, 1, F::Rg32Float, rw);
        let srgb = image(gpu, "mesh srgb", size, 1, F::Rgba8UnormSrgb, U::RENDER_ATTACHMENT | U::COPY_SRC);
        fn tv(i: &Image) -> wgpu::BindingResource<'_> {
            wgpu::BindingResource::TextureView(&i.view)
        }
        let (list, keys, mix) = self.lists(gpu, size, samples);
        let out_group = group(gpu, "mesh shade outputs", &self.pipes.out_layouts[usize::from(samples > 1)], &[
            (0, tv(&colour)),
            (1, tv(&depth_out)),
            (2, tv(&surface)),
            (5, tv(&final_)),
            (8, tv(&vis)),
            (10, list.as_entire_binding()),
            (11, keys.as_entire_binding()),
            (14, self.counts.binding()),
            (16, mix.as_entire_binding()),
            (42, self.figure_tiles.as_entire_binding()),
        ]);
        let px = u64::from(size.0) * u64::from(size.1);
        let jobs = extra_jobs(gpu, size, samples, self.floor_room_cap, self.traced_water, job_room::cap(px));
        let mut extra: Vec<(u32, wgpu::BindingResource<'_>)> = vec![
            (1, tv(&depth_out)),
            (4, list.as_entire_binding()),
            (5, tv(&final_)),
            (6, tv(&colour)),
            (8, tv(&vis)),
            (11, keys.as_entire_binding()),
            (14, self.counts.binding()),
        ];
        extra.extend(jobs.bindings());
        let extra_group = group(gpu, "mesh extra", &self.pipes.extra_layouts[usize::from(samples > 1)], &extra);
        let motion_group = group(gpu, "mesh motion", &self.pipes.motion_layout, &[(3, tv(&motion)), (9, tv(&depth_out))]);
        let resolve_group = group(gpu, "mesh resolve", &self.pipes.resolve_layout, &[(0, tv(&final_))]);
        self.targets = Some(Targets {
            size,
            samples,
            vis,
            depth,
            colour,
            final_,
            depth_out,
            surface,
            motion,
            srgb,
            out_group,
            extra_group,
            list,
            jobs,
            motion_group,
            resolve_group,
        });
    }

    /// The cut tops at visible top `top`, rebuilt when it changes.
    pub(super) fn ensure_cap(&mut self, gpu: &Gpu, top: u32) {
        if self.cap.as_ref().is_some_and(|c| c.top == top) {
            return;
        }
        let m = mesher::cut_tops(&self.solid, top);
        let (positions, faces) = if m.positions.is_empty() {
            (None, None)
        } else {
            let p = vertex_buffer(gpu, "mesh cut tops", (m.positions.len() * 12) as u64);
            let f = vertex_buffer(gpu, "mesh cut top faces", (m.faces.len() * 4) as u64);
            gpu.queue.write_buffer(&p, 0, bytemuck::cast_slice(&m.positions));
            gpu.queue.write_buffer(&f, 0, bytemuck::cast_slice(&m.faces));
            (Some(p), Some(f))
        };
        self.cap = Some(Cap {
            top,
            positions,
            faces,
            quads: m.terrain_quads() as u32,
            glyphs: m.glyphs as u32,
        });
    }

    /// The slice caps at visible top `top` (built as a frame builds them): their terrain and
    /// stamped quads (checks).
    #[cfg(test)]
    pub(crate) fn cap_at(&mut self, gpu: &Gpu, top: u32) -> (u32, u32) {
        self.ensure_cap(gpu, top);
        self.cap.as_ref().map_or((0, 0), |c| (c.quads, c.glyphs))
    }

    /// Draw the map's terrain from the live slots. A change in the pool
    /// never makes a cached base vertex, count or cut cap stale.
    pub(crate) fn draw_sun(
        &mut self, pass: &mut wgpu::RenderPass<'_>, vp: &Mat4, frame: &SunFrame, top: u32,
        set_lap: impl Fn(&mut wgpu::RenderPass<'_>, [f32; 2]),
    ) -> u64 {
        self.cull.sun.select(self.world, self.solid.chunk_dims(), &self.slots, frame, top, vp);
        let mut count = 0;
        let mut draw = |pass: &mut wgpu::RenderPass<'_>, base: u32, quads: u32| {
            count += u64::from(quads);
            for at in (0..quads).step_by(MAX_QUADS as usize) {
                pass.draw_indexed(0..6 * (quads - at).min(MAX_QUADS), (base + 4 * at) as i32, 0..1);
            }
        };
        pass.set_index_buffer(self.quad_index.slice(..), wgpu::IndexFormat::Uint16);
        let [w, _, d] = self.world.map(|n| n as f32);
        for (i, &(x, z)) in frame.laps.iter().enumerate() {
            let lap = [x as f32 * w, z as f32 * d];
            set_lap(pass, lap);
            pass.set_vertex_buffer(0, self.positions.slice(..));
            for &index in self.cull.sun.lap(i) {
                let slot = &self.slots[index as usize];
                draw(pass, slot.base, slot.quads);
            }
            // The cap spans the whole layer. Only its terrain prefix casts here.
            if let Some(Cap { top: cut, positions: Some(p), quads, .. }) = &self.cap
                && *cut == top && *quads > 0
            {
                let lo = [lap[0], top as f32, lap[1]];
                let hi = [lap[0] + w, top as f32, lap[1] + d];
                if frame.reaches(lo, hi) && in_view(vp, lo, hi) {
                    pass.set_vertex_buffer(0, p.slice(..));
                    draw(pass, 0, *quads);
                }
            }
        }
        count
    }

    /// The draws for `view`: each lap in view, and its chunk columns in view, merged where
    /// their slots run on; the terrain's, then (`glyphs`) the stamped cells', whose laps'
    /// first draws count on from the terrain's.
    fn draws(&mut self, view: &CoreView, top: u32, glyphs: bool) {
        self.cull.draws(self.world, self.solid.chunk_dims(), &self.slots, self.pipes.wrap_z, view, top, glyphs);
    }

    /// The raster's camera block and the draws for `view`, uploaded, and the pipelines a
    /// frame at `samples` uses built.
    /// `glyphs`: the stamped cells drawn, and whether the plant pass draws the dry plant cells
    /// (`None`: stamped cells off).
    fn prepare(&mut self, gpu: &Gpu, view: &CoreView, samples: u32, shadows: bool, glyphs: Option<bool>) -> Result<Prepared> {
        ensure!(matches!(samples, 1 | 4 | 8), "1, 4 or 8 samples, not {samples}");
        let [w, h, d] = self.world;
        let top = view.visible_top(h) as u32;
        let sliced = top < h;
        if sliced {
            self.ensure_cap(gpu, top);
        }
        let mut rc = Vec::with_capacity(RASTER_CAM_BYTES as usize);
        for col in view.view_proj {
            for x in col {
                rc.extend_from_slice(&x.to_le_bytes());
            }
        }
        for x in [w as f32, top as f32, h as f32, d as f32] {
            rc.extend_from_slice(&x.to_le_bytes());
        }
        // PIC-VINES: the vine coverage rows' first and end in the copy table (`vineReplaces`).
        let (coverage, coverage_end) = self.vines.coverage_rows();
        for x in [u32::from(glyphs == Some(true)), coverage, coverage_end, 0] {
            rc.extend_from_slice(&x.to_le_bytes());
        }
        for x in view.bend.row() {
            rc.extend_from_slice(&x.to_le_bytes());
        }
        gpu.queue.write_buffer(&self.raster_cam, 0, &rc);
        let t = Instant::now();
        self.draws(view, top, glyphs.is_some());
        let cull_ms = ms(t);
        self.last_cull_ms = cull_ms;
        let Draws { args, quads, .. } = &self.cull.out;
        if args.len() as u64 > self.indirect_cap {
            self.indirect_cap = (args.len() as u64).next_power_of_two();
            self.indirect = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("mesh draws"),
                size: self.indirect_cap * 20,
                usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !args.is_empty() {
            gpu.queue.write_buffer(&self.indirect, 0, bytemuck::cast_slice(args));
        }
        let ccw = ccw(view);
        self.pipes.raster(gpu, samples, ccw, sliced, glyphs.is_some());
        for kind in 0..SHADE_ENTRIES.len() {
            self.pipes.shade(gpu, samples > 1, shadows, kind);
        }
        Ok(Prepared {
            glyphs: glyphs.is_some(),
            draws: args.len() as u32,
            quads: *quads,
            cull_ms,
            ccw,
            sliced,
        })
    }

    /// The raster, shade, extra and motion passes into `encoder`, stamped 0 (before the
    /// raster), 1 (after it), 2 (after the shade) and 3 (after the extra and motion).
    #[allow(clippy::too_many_arguments)]
    fn encode(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        prep: &Prepared,
        samples: u32,
        shadows: bool,
        size: (u32, u32),
        world: &wgpu::BindGroup,
        cam_group: &wgpu::BindGroup,
        g: Groups<'_>,
        stamp: &dyn Fn(&mut wgpu::CommandEncoder, u32),
    ) {
        let raster = &self.pipes.rasters[&(samples, prep.ccw, prep.sliced)];
        let kinds = |kind: usize| &self.pipes.shades[&(samples > 1, shadows, kind)];
        let plan = kinds(2);
        let lighting = LIGHTING_KINDS.map(kinds);
        // RTX-MESH: the trial's shade passes in place of these, its TLAS in group 3.
        // WARM-KEY: only where they were compiled for this frame's sample count.
        #[cfg(feature = "rtx")]
        let rt = self.rt_shade.as_ref().filter(|_| shadows).and_then(|o| o.pipes[usize::from(samples > 1)].as_ref().map(|p| (p, &o.group)));
        #[cfg(feature = "rtx")]
        let lighting = rt.map_or(lighting, |(p, _)| p.each_ref());
        let [shade, extra, job, one, mix] = lighting;
        self.counts.begin(gpu);
        stamp(encoder, 0);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mesh raster"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: g.vis,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                // Kept: the water layer (WATER-RASTER) tests its surfaces against it.
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: g.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(raster);
            pass.set_bind_group(0, &self.raster_group, &[]);
            pass.set_index_buffer(self.quad_index.slice(..), wgpu::IndexFormat::Uint16);
            pass.set_vertex_buffer(0, self.positions.slice(..));
            pass.set_vertex_buffer(1, self.faces.slice(..));
            for &(entry, first, n) in &self.cull.out.laps {
                pass.set_bind_group(1, &self.laps_group, &[(u64::from(entry) * LAP_STRIDE) as u32]);
                pass.multi_draw_indexed_indirect(&self.indirect, u64::from(first) * 20, n);
            }
            // The cut tops' quads `from..to` (a group over each lap bound by `bind`).
            let cap = self.cap.as_ref().filter(|_| prep.sliced);
            let draw_cap = |pass: &mut wgpu::RenderPass<'_>, from: u32, to: u32, bind: &dyn Fn(&mut wgpu::RenderPass<'_>, u32)| {
                if let Some(Cap { positions: Some(p), faces: Some(f), .. }) = cap {
                    pass.set_vertex_buffer(0, p.slice(..));
                    pass.set_vertex_buffer(1, f.slice(..));
                    for &(lap, _, _) in &self.cull.out.laps {
                        bind(pass, lap);
                        let mut q = from;
                        while q < to {
                            let n = (to - q).min(MAX_QUADS);
                            pass.draw_indexed(0..n * 6, (q * 4) as i32, 0..1);
                            q += n;
                        }
                    }
                }
            };
            let lap_offset = |entry: u32| (u64::from(entry) * LAP_STRIDE) as u32;
            if let Some(c) = cap {
                draw_cap(&mut pass, 0, c.quads, &|pass, lap| pass.set_bind_group(1, &self.laps_group, &[lap_offset(lap)]));
            }
            // MESH-GLYPHS: the stamped cells' faces, after the terrain's (so the terrain's depth
            // rejects what it hides before the glyph test runs).
            if prep.glyphs {
                let glyph = &self.pipes.glyph_rasters[&(samples, prep.ccw, prep.sliced)];
                pass.set_pipeline(glyph);
                pass.set_bind_group(0, world, &[0]);
                pass.set_vertex_buffer(0, self.positions.slice(..));
                pass.set_vertex_buffer(1, self.faces.slice(..));
                for &(entry, first, n) in &self.cull.out.glyph_laps {
                    pass.set_bind_group(3, &self.glyph_group, &[lap_offset(entry)]);
                    pass.multi_draw_indexed_indirect(&self.indirect, u64::from(first) * 20, n);
                }
                if let Some(c) = cap.filter(|c| c.glyphs > 0) {
                    draw_cap(&mut pass, c.quads, c.quads + c.glyphs, &|pass, lap| pass.set_bind_group(3, &self.glyph_group, &[lap_offset(lap)]));
                }
                if self.vines.drawn() {
                    pass.set_pipeline(&self.pipes.vine_rasters[&(samples, prep.ccw, prep.sliced)]);
                    self.vines.draw(&mut pass, &self.glyph_group);
                }
            }
        }
        stamp(encoder, 1);
        let mut cap = [0.0; 8];
        cap[..4].copy_from_slice(&self.shade_cap.immediates(self.recast_probes, self.regroup_samples));
        // ONE-LIGHT-4: `msCap.cap.w`'s bit 8, the texel anchor (`[light] one_light_anchor`).
        if self.probe_vine_surface { cap[3] = f32::from(cap[3] as u8 | 16); }
        if self.one_light_texel { cap[3] = f32::from(cap[3] as u8 | 8); }
        cap[4..6].copy_from_slice(&self.one_light_band);
        cap[6] = f32::from(u8::from(self.traced_water));
        cap[7] = f32::from(u8::from(self.split_extra));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("mesh shade"),
                timestamp_writes: None,
            });
            pass.set_pipeline(shade);
            pass.set_immediates(0, bytemuck::cast_slice(&cap));
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_bind_group(2, g.out_group, &[]);
            #[cfg(feature = "rtx")]
            if let Some((_, group)) = rt {
                pass.set_bind_group(3, group, &[]);
            }
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
            // ONE-LIGHT-3: the pixels it marked lit under one light, a pass of their own
            // (timed with the shade's); none to mark without the one-light band.
            if self.one_light_band != [0.0; 2] {
                pass.set_pipeline(one);
                pass.set_immediates(0, bytemuck::cast_slice(&cap));
                pass.set_bind_group(0, world, &[0]);
                pass.set_bind_group(1, cam_group, &[]);
                pass.set_bind_group(2, g.out_group, &[]);
                #[cfg(feature = "rtx")]
                if let Some((_, group)) = rt {
                    pass.set_bind_group(3, group, &[]);
                }
                pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
                // ONE-LIGHT-4: the shadow-edge exchange over every relaxed pixel's neighbours.
                pass.set_pipeline(mix);
                pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
            }
        }
        stamp(encoder, 2);
        // FAR-512: the extra pass's shades within the cap planned, then shaded a texel a
        // thread; `extra` takes them (or, split off, shades them all itself as before).
        if self.split_extra && samples == 1 && compact_vines() {
            // This sample count has no extra texels. Its list feeds only the
            // blocker queries, directly in the existing extra dispatch.
            stamp(encoder, 6);
            stamp(encoder, 7);
        } else if self.split_extra {
            gpu.queue.write_buffer(&g.jobs.jobs, 0, bytemuck::cast_slice(&[0u32, 0, 1, 0]));
            for is_job in [false, true] {
                let (label, pipe, args) = if is_job {
                    encoder.copy_buffer_to_buffer(&g.jobs.jobs, 0, &g.jobs.args, 0, 16);
                    ("mesh extra jobs", job, &g.jobs.args)
                } else {
                    ("mesh extra plan", plan, g.list)
                };
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some(label),
                    timestamp_writes: None,
                });
                pass.set_pipeline(pipe);
                pass.set_immediates(0, bytemuck::cast_slice(&cap));
                pass.set_bind_group(0, world, &[0]);
                pass.set_bind_group(1, cam_group, &[]);
                pass.set_bind_group(2, g.extra_group, &[]);
                #[cfg(feature = "rtx")]
                if is_job && let Some((_, group)) = rt {
                    pass.set_bind_group(3, group, &[]);
                }
                pass.dispatch_workgroups_indirect(args, 0);
                drop(pass);
                // The core's stamps 16 and 17: after the plan, after the jobs.
                stamp(encoder, if is_job { 7 } else { 6 });
            }
        }
        // WATER-FAR: the floors' entries afresh (the extra pass lends them with the water on).
        encoder.clear_buffer(&g.jobs.floors, 0, Some(16));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("mesh extra"),
                timestamp_writes: None,
            });
            pass.set_pipeline(extra);
            pass.set_immediates(0, bytemuck::cast_slice(&cap));
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_bind_group(2, g.extra_group, &[]);
            #[cfg(feature = "rtx")]
            if let Some((_, group)) = rt {
                pass.set_bind_group(3, group, &[]);
            }
            pass.dispatch_workgroups_indirect(g.list, 0);
        }
        // FAR-512: the extra pass's own time (stamp 5; the motion's is 5 to 3).
        stamp(encoder, 5);
        if let Some(motion_group) = g.motion_group {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("mesh motion"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipes.motion);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_bind_group(2, motion_group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
        stamp(encoder, 3);
        self.counts.finish(encoder);
    }

    /// Record a frame of `renderer`'s world through `view` at `size`, `samples` (1, 4 or 8)
    /// a pixel, into `encoder`; its passes stamped into `timing` (4 stamps). Returns the
    /// draws issued, the quads in them and the CPU time of the culling.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &VoxelRenderer,
        view: &CoreView,
        look: CoreLook,
        samples: u32,
        shadows: bool,
        size: (u32, u32),
        timing: Option<&super::timing::Frame>,
    ) -> Result<(u32, u64, f64)> {
        let (_, world) = renderer
            .world_inputs()
            .context("the renderer has not finished a frame yet")?;
        samples_supported(gpu, samples)?;
        self.ensure_targets(gpu, size, samples);
        // SKYCUT-BOUND: the cut whose sky fan is whole drawn (the asked one once it is).
        let asked = view.visible_top(self.world[1]) as u32;
        let top = self.sky_cut.ensure(gpu, encoder, world, asked, look.skip);
        let (cells, generation) = self.sky_cut.cells();
        if generation != self.sky_cut_gen {
            self.cam_group = Self::cam_group_of(gpu, &self.pipes.cam_layout, &self.cam_buffer, &self.cam_bricks, &cells, &self.extra);
            self.sky_cut_gen = generation;
        }
        let shown;
        let view = if top == asked {
            view
        } else {
            shown = CoreView { slice: super::render_core::skycut::slice_for(top, self.world[1]), ..*view };
            &shown
        };

        // The core's camera block (`rcore.wgsl`'s CoreCam), one sample a pixel.
        let r = &view.rays;
        let mut block = Vec::with_capacity(CAM_BYTES as usize);
        let mut put = |v: [f32; 3], x: f32| {
            for c in [v[0], v[1], v[2], x] {
                block.extend_from_slice(&c.to_le_bytes());
            }
        };
        put(r.origin, size.0 as f32);
        put(r.origin_x, size.1 as f32);
        put(r.origin_y, r.reach);
        put(r.dir, top as f32);
        put(r.dir_x, 1.0);
        put(r.dir_y, 0.0);
        put(view.forward, 0.0);
        let prev = self.prev_view_proj.unwrap_or(view.view_proj);
        for col in prev {
            for x in col {
                block.extend_from_slice(&x.to_le_bytes());
            }
        }
        let edges = match look.edges {
            EdgeRules::Off => 0u32,
            EdgeRules::Fixed => 1,
            EdgeRules::Facing => 2,
        };
        // Stamped cells as the look says (no plant pass on the mesh drawn alone).
        for x in [edges, look.stamped as u32, look.haze as u32, (!look.skip) as u32] {
            block.extend_from_slice(&x.to_le_bytes());
        }
        // RC-SKY's haze block: today's haze by world z (the mesh study draws no sky passes),
        // RC-WATER's switches: no water (the study's is the core's), and whatever CoreCam
        // holds after them: zero.
        block.resize(CAM_BYTES as usize, 0);
        gpu.queue.write_buffer(&self.cam_buffer, 0, &block);
        self.prev_view_proj = Some(view.view_proj);
        let prep = self.prepare(gpu, view, samples, shadows, look.stamped.then_some(false))?;
        // PIC-VINES: the vine rows and arguments changed, scattered before the raster reads them.
        self.vines.record_patches(gpu, encoder);
        let t = self.targets.as_ref().unwrap();
        let head: Vec<u8> = [0u32, 0, 1, 0].iter().flat_map(|x| x.to_le_bytes()).collect();
        gpu.queue.write_buffer(&t.list, 0, &head);
        // Its own frames take 5 stamps (0-4); the extra pass's own (5) is the core's alone.
        let stamp = |encoder: &mut wgpu::CommandEncoder, i: u32| {
            if let (Some(f), true) = (timing, i < 5) {
                f.stamp(encoder, i);
            }
        };
        let groups = Groups {
            vis: &t.vis.view,
            depth: &t.depth.view,
            out_group: &t.out_group,
            extra_group: &t.extra_group,
            motion_group: Some(&t.motion_group),
            list: &t.list,
            jobs: &t.jobs,
        };
        self.encode(gpu, encoder, &prep, samples, shadows, size, world, &self.cam_group, groups, &stamp);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mesh resolve"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.srgb.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipes.resolve);
            pass.set_bind_group(0, &t.resolve_group, &[]);
            pass.set_bind_group(1, &self.pipes.tone_group, &[]);
            pass.draw(0..3, 0..1);
        }
        stamp(encoder, 4);
        encoder.copy_buffer_to_buffer(&t.list, 0, &self.head_read, 0, 16);
        Ok((prep.draws, prep.quads, prep.cull_ms))
    }

    /// FREE-CAM-OOM: drop the images and buffers sized by the picture, its own and those over
    /// the core's targets (made again on the next frame).
    pub(crate) fn release_targets(&mut self) {
        self.attached = None;
        self.targets = None;
    }

    /// MESH-PRIMARY: the render core's primary pass drawn from the meshes, into the core's
    /// own targets (`out`, rebound whenever their generation changed), shading through the core's
    /// camera group (`cam_group`, its block written by the core for one sample a pixel).
    /// `glyphs`: the stamped cells drawn, and whether the plant pass draws the dry plant
    /// cells (`None`: stamped cells off; the core's `CoreLook::stamped`).
    /// Stamps 0 before the raster and 3 after the motion pass; 1 and 2 after the raster and
    /// the main-texel shade. Returns the draws issued.
    #[allow(clippy::too_many_arguments)]
    pub fn record_into(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        world: &wgpu::BindGroup,
        cam_group: &wgpu::BindGroup,
        view: &CoreView,
        samples: u32,
        size: (u32, u32),
        out: CoreTargets<'_>,
        glyphs: Option<bool>,
        stamp: &dyn Fn(&mut wgpu::CommandEncoder, u32),
    ) -> Result<u32> {
        samples_offered(gpu, samples, self.sample_offer)?;
        let prep = self.prepare(gpu, view, samples, true, glyphs)?;
        // PIC-VINES: the vine rows and arguments changed, scattered before the raster reads them.
        self.vines.record_patches(gpu, encoder);
        let px = u64::from(size.0) * u64::from(size.1);
        // VRAM: the job room follows what the last frame read back asked for.
        if let Some(want) = self.job_counts.take(gpu) {
            self.job_room.asked(u64::from(want), px, self.job_floor);
        }
        if self.attached.as_ref().is_none_or(|a| a.size != size || a.samples != samples || a.generation != out.generation) {
            self.attaches += 1;
            self.attached = Some(self.attach(gpu, size, samples, &out));
        }
        let room = self.job_room.for_picture(px, self.job_floor);
        if self.split_extra && samples > 1 && self.attached.as_ref().is_some_and(|a| a.jobs.room != room) {
            // Only the jobs' buffer and the extra pass's group are made again (the water's
            // floors, lent through the same struct, are kept, so it need not rebind).
            let mut a = self.attached.take().unwrap();
            a.jobs.jobs = job_buffer(gpu, room);
            a.jobs.room = room;
            a.extra_group = self.extra_group(gpu, samples, &out, &a.vis, &a.list, &a.keys, &a.jobs);
            self.attached = Some(a);
        }
        let a = self.attached.as_ref().unwrap();
        let head: Vec<u8> = [0u32, 0, 1, 0].iter().flat_map(|x| x.to_le_bytes()).collect();
        gpu.queue.write_buffer(&a.list, 0, &head);
        let groups = Groups {
            vis: &a.vis.view,
            depth: &a.depth.view,
            out_group: &a.out_group,
            extra_group: &a.extra_group,
            motion_group: a.motion_group.as_ref(),
            list: &a.list,
            jobs: &a.jobs,
        };
        self.last_laps = (self.cull.out.laps.len() as u32, self.cull.out.glyph_laps.len() as u32);
        self.motion_passes += u64::from(groups.motion_group.is_some());
        self.encode(gpu, encoder, &prep, samples, true, size, world, cam_group, groups, stamp);
        if self.split_extra && !(samples == 1 && compact_vines()) {
            self.job_counts.read(encoder, &a.jobs.jobs);
        }
        Ok(prep.draws)
    }

    #[cfg(test)]
    pub(super) fn test_extra_list(&self) -> &wgpu::Buffer {
        &self.attached.as_ref().expect("mesh targets for the last frame").list
    }

    /// What the water layer reads of the last frame drawn into the core's targets: the
    /// visibility, the depth buffer and the main texels' keys (WATER-RASTER).
    pub(crate) fn water_inputs(&self) -> Option<water::MeshInputs<'_>> {
        let a = self.attached.as_ref()?;
        #[cfg(feature = "rtx")]
        let rt = self.rt_shade.as_ref().and_then(|r| {
            let ms = usize::from(a.samples > 1);
            r.pipes[ms].as_ref()?;
            Some((r.water[ms].as_ref()?, &r.group, r.sun.mr_sun()))
        });
        #[cfg(not(feature = "rtx"))]
        let rt = None;
        Some(water::MeshInputs {
            vis: &a.vis.view,
            depth: &a.depth.view,
            keys: &a.keys,
            floors: &a.jobs.floors,
            floor_at: &a.jobs.floor_at,
            rt,
            epoch: a.epoch,
        })
    }

    /// The mesh's own images over the core's targets `out`.
    fn attach(&self, gpu: &Gpu, size: (u32, u32), samples: u32, out: &CoreTargets<'_>) -> Attached {
        use wgpu::TextureUsages as U;
        let vis = image(gpu, "mesh visibility", size, samples, VIS, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
        let depth = image(gpu, "mesh depth buffer", size, samples, DEPTH, U::RENDER_ATTACHMENT);
        let (list, keys, mix) = self.lists(gpu, size, samples);
        let ms = usize::from(samples > 1);
        let out_group = group(gpu, "mesh shade outputs", &self.pipes.out_layouts[ms], &[
            (0, wgpu::BindingResource::TextureView(out.centre)),
            (1, wgpu::BindingResource::TextureView(out.depth)),
            (2, wgpu::BindingResource::TextureView(out.surface)),
            (5, wgpu::BindingResource::TextureView(out.final_)),
            (8, wgpu::BindingResource::TextureView(&vis.view)),
            (10, list.as_entire_binding()),
            (11, keys.as_entire_binding()),
            (14, self.counts.binding()),
            (16, mix.as_entire_binding()),
            (42, self.figure_tiles.as_entire_binding()),
        ]);
        let px = u64::from(size.0) * u64::from(size.1);
        let jobs = extra_jobs(gpu, size, samples, self.floor_room_cap, self.traced_water, self.job_room.for_picture(px, self.job_floor));
        let extra_group = self.extra_group(gpu, samples, out, &vis, &list, &keys, &jobs);
        let motion_group = out.motion.map(|motion| group(gpu, "mesh motion", &self.pipes.motion_layout, &[
            (3, wgpu::BindingResource::TextureView(motion)),
            (9, wgpu::BindingResource::TextureView(out.depth)),
        ]));
        Attached {
            size,
            samples,
            generation: out.generation,
            epoch: self.attaches,
            vis,
            depth,
            list,
            keys,
            jobs,
            out_group,
            extra_group,
            motion_group,
        }
    }

    /// The extra pass's group over the core's targets `out`.
    #[allow(clippy::too_many_arguments)]
    fn extra_group(
        &self,
        gpu: &Gpu,
        samples: u32,
        out: &CoreTargets<'_>,
        vis: &Image,
        list: &wgpu::Buffer,
        keys: &wgpu::Buffer,
        jobs: &ExtraJobs,
    ) -> wgpu::BindGroup {
        let mut extra: Vec<(u32, wgpu::BindingResource<'_>)> = vec![
            (1, wgpu::BindingResource::TextureView(out.depth)),
            (4, list.as_entire_binding()),
            (5, wgpu::BindingResource::TextureView(out.final_)),
            (6, wgpu::BindingResource::TextureView(out.centre)),
            (8, wgpu::BindingResource::TextureView(&vis.view)),
            (11, keys.as_entire_binding()),
            (14, self.counts.binding()),
        ];
        extra.extend(jobs.bindings());
        group(gpu, "mesh extra", &self.pipes.extra_layouts[usize::from(samples > 1)], &extra)
    }

    /// VRAM: start the job room afresh at `floor` jobs, its least (tests).
    #[cfg(test)]
    pub(crate) fn restart_job_room(&mut self, floor: u64) {
        self.job_floor = floor;
        self.job_room = job_room::Room::starting(floor);
    }

    /// VRAM: the job room the core's targets hold (tests).
    #[cfg(test)]
    pub(crate) fn job_room_held(&self) -> Option<u64> {
        self.attached.as_ref().map(|a| a.jobs.room)
    }

    /// VRAM: the job-count read-backs taken so far (tests).
    #[cfg(test)]
    pub(crate) fn job_reads(&self) -> u64 {
        self.job_counts.taken
    }

    /// The extra pass's pixel list, the main texels' keys and the one-light exchange's inputs
    /// (ONE-LIGHT-4, [`mix_bytes`]), for a picture of `size` at `samples`.
    fn lists(&self, gpu: &Gpu, size: (u32, u32), samples: u32) -> (wgpu::Buffer, wgpu::Buffer, wgpu::Buffer) {
        let keys = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh main texels"),
            size: 8 * u64::from(size.0) * u64::from(size.1),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let list = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh extra list"),
            size: extra_list_bytes(u64::from(size.0) * u64::from(size.1), samples),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let mix = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh one-light exchange"),
            size: mix_bytes(size, samples),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        (list, keys, mix)
    }

    /// Draw a frame and wait for it: the sRGB picture (RGBA8) and each pass's GPU time.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        gpu: &Gpu,
        renderer: &VoxelRenderer,
        view: &CoreView,
        look: CoreLook,
        samples: u32,
        shadows: bool,
        size: (u32, u32),
    ) -> Result<(Vec<u8>, Option<MeshTimes>)> {
        let mut encoder = gpu.encoder("mesh core");
        let frame = self.timing.begin(gpu, 5);
        let (draws, quads, cull_ms) = self.record(gpu, &mut encoder, renderer, view, look, samples, shadows, size, frame.as_ref())?;
        if let Some(f) = frame {
            self.timing.finish(&mut encoder, f);
        }
        let submission = gpu.queue.submit([encoder.finish()]);
        wait(gpu, submission)?;
        self.timing.retire();
        gpu.check_alive()?;
        let listed = {
            let slice = self.head_read.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            gpu.wait(None, std::time::Duration::from_secs(10))?;
            let n = {
                let bytes = slice
                    .get_mapped_range()
                    .map_err(|e| anyhow::anyhow!("extra count: {e:?}"))?;
                u32::from_le_bytes(bytes[12..16].try_into().unwrap())
            };
            self.head_read.unmap();
            n
        };
        let period = f64::from(gpu.queue.get_timestamp_period()) / 1e6;
        let times = self.timing.stamps().map(|t| {
            let ms = |a: usize, b: usize| t[b].wrapping_sub(t[a]) as f64 * period;
            MeshTimes {
                raster: ms(0, 1),
                shade: ms(1, 2),
                extra: ms(2, 3),
                listed,
                resolve: ms(3, 4),
                draws,
                quads,
                cull_ms,
            }
        });
        let rgba = super::headless::read_texture(gpu, &self.targets.as_ref().unwrap().srgb.texture)?;
        Ok((rgba, times))
    }

    /// The outputs at the last drawn size, as the core's.
    pub fn outputs(&self) -> Option<super::render_core::CoreOutputs<'_>> {
        let t = self.targets.as_ref()?;
        Some(super::render_core::CoreOutputs {
            colour: &t.final_.view,
            centre: Some(&t.colour.view),
            // No water in the mesh study (RC-WATER's outputs).
            dry: &t.colour.view,
            water: None,
            depth: &t.depth_out.view,
            surface: &t.surface.view,
            motion: Some(&t.motion.view),
            // The mesh study draws no sky passes (RC-SKY's `shown`).
            shown: None,
        })
    }

    /// The surface output read back, as `RenderCore::read_surface`.
    pub fn read_surface(&self, gpu: &Gpu) -> Result<Vec<[u32; 4]>> {
        let t = self.targets.as_ref().context("nothing drawn yet")?;
        read_rgba32u(gpu, &t.surface.texture)
    }
}

/// An `rgba32uint` image read back, rows top to bottom.
pub fn read_rgba32u(gpu: &Gpu, texture: &wgpu::Texture) -> Result<Vec<[u32; 4]>> {
    let (w, h) = (texture.width(), texture.height());
    let row = (u64::from(w) * 16).next_multiple_of(256);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("rgba32uint readback"),
        size: row * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("rgba32uint readback");
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row as u32),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    wait(gpu, submission)?;
    let bytes = slice
        .get_mapped_range()
        .map_err(|e| anyhow::anyhow!("readback: {e:?}"))?;
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for px in bytes[y * row as usize..][..w as usize * 16].chunks_exact(16) {
            let word = |i: usize| u32::from_le_bytes(px[4 * i..4 * i + 4].try_into().unwrap());
            out.push([word(0), word(1), word(2), word(3)]);
        }
    }
    drop(bytes);
    buffer.unmap();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_planes_keep_a_box_cut_by_the_near_plane() {
        // Parallel rays start at z = -1 and travel along +z.
        let view = CoreView::oblique(1, 0, 32, -32., 0., 1., (64, 64));
        let planes = ViewPlanes::new(&view);
        let lo = [-0.5, -0.5, -1.5];
        assert!(!planes.in_view(lo, [0.5, 0.5, -1.25]));
        assert!(planes.in_view(lo, [0.5, 0.5, -1.]));
        assert!(planes.in_view(lo, [0.5, 0.5, -0.75]));
    }

    #[test]
    #[ignore = "study: run by name in release mode with --nocapture"]
    fn view_planes_vs_corners() {
        use crate::wgpu_backend::render_core::CoreCamera;
        use std::hint::black_box;

        let mut view = CoreCamera::perspective([2048., 64., 2048.], 34., 35., 50., 500.).view((3840, 2160));
        // 10k trees scattered among 19k patches. Zoom the distribution in and
        // out, then move it away to compare first-corner accepts and full misses.
        for (name, width, shift) in [("inside", 200., 0.), ("mixed", 1200., 0.), ("outside", 1200., -2000.)] {
            let boxes: Vec<_> = (0..29000).map(|i| {
                let offset = |n| ((i * n % 29000) as f32 / 29000. - 0.5) * width;
                let p = [2048. + offset(3917), 64., 2048. + offset(9283) + shift];
                let r = if i < 10000 { 5. } else { 10. };
                (p.map(|c| c - r), p.map(|c| c + r))
            }).collect();
            for k in [0., 0.0001] {
                view.bend.k = k;
                let planes = ViewPlanes::new(&view);
                let visible = boxes.iter().filter(|&&(lo, hi)| {
                    let seen = in_view_of(&view, lo, hi);
                    assert_eq!(planes.in_view(lo, hi), seen);
                    seen
                }).count();
                let mut times = [[0u128; 5]; 2];
                for n in 0..5 {
                    for arm in [n % 2, 1 - n % 2] {
                        let start = Instant::now();
                        for _ in 0..8 {
                            let rows = black_box(&boxes);
                            black_box(if arm == 0 {
                                rows.iter().filter(|&&(lo, hi)| in_view_of(&view, lo, hi)).count()
                            } else {
                                rows.iter().filter(|&&(lo, hi)| planes.in_view(lo, hi)).count()
                            });
                        }
                        times[arm][n] = start.elapsed().as_nanos();
                    }
                }
                let [old, new] = times.map(|mut t| { t.sort_unstable(); t[2] as f64 / 8. / boxes.len() as f64 });
                eprintln!("{name} k={k} visible={visible}/29000 corners={old:.2} planes={new:.2} ns/box");
            }
        }
    }

    #[test]
    fn the_last_listed_pixel_has_room_for_its_payload() {
        let pixels = 23 * 37;
        let last = pixels - 1;
        // mesh_shade.wgsl uses two adjacent words for a vine request,
        // or a word in the list plus two in the following stash.
        assert_eq!(extra_list_bytes(pixels, 1), 16 + 4 * (2 * last + 2));
        for samples in [4, 8] {
            assert_eq!(extra_list_bytes(pixels, samples), 16 + 4 * (pixels + 2 * last + 2));
        }
    }

    #[test]
    fn floor_storage_follows_the_traced_consumer() {
        for (px, samples, limit) in [(96 * 64, 4, 1 << 30), (3840 * 2160, 8, 1 << 28)] {
            assert_eq!(floor_storage_bytes(px, samples, limit, false), (32, 4));
            let (floors, entries) = floor_storage_bytes(px, samples, limit, true);
            assert_eq!(floors, floor_bytes(px, samples, limit));
            assert_eq!(entries, 4 * px);
            assert!(floors <= limit);
        }
    }

    #[test]
    fn tile_spans_wrap_or_clip_at_the_axis_seam() {
        for (range, wrapped, clipped) in [
            (2..6, vec![(2, 6)], vec![(2, 6)]),
            (8..12, vec![(8, 10), (0, 2)], vec![(8, 10)]),
            (18..22, vec![(8, 10), (0, 2)], vec![]),
            (10..14, vec![(0, 4)], vec![]),
            (3..33, vec![(3, 10), (0, 3)], vec![(3, 10)]),
            (4..4, vec![], vec![]),
            (6..2, vec![], vec![]),
        ] {
            assert_eq!(tile_spans(&range, 10, true), wrapped, "wrap {range:?}");
            assert_eq!(tile_spans(&range, 10, false), clipped, "clip {range:?}");
        }
        assert!(tile_spans(&(0..4), 0, true).is_empty());
    }

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }

    #[test]
    fn mesh_shaders_validate() {
        validate(&terrain_raster_source());
        validate(&glyph_raster_source(&super::super::render_core::source().unwrap()));
        validate(water::RASTER);
        let shade = format!("{}\n{SHADE}\n{}", super::super::render_core::source().unwrap(), water::WATER);
        validate(&shade);
        validate(&one_sample(&shade));
        // WRAP-RENDER: each module resolves with the torus switch set and unset.
        use crate::wgpu_backend::shader::assert_wrap_specialises;
        assert_wrap_specialises(&terrain_raster_source());
        assert_wrap_specialises(&glyph_raster_source(&super::super::render_core::source().unwrap()));
        assert_wrap_specialises(water::RASTER);
        assert_wrap_specialises(&shade);
    }

    #[test]
    fn only_the_sample_count_asked_for_must_be_offered() {
        // ASTRA D1: an adapter offering 1x and 4x but not 8x.
        let offers = |_: wgpu::TextureFormat, n: u32| n == 1 || n == 4;
        assert!(check_samples(4, offers).is_ok(), "Mesh{{4}} draws without 8x");
        assert!(check_samples(1, offers).is_ok());
        let err = check_samples(8, offers).unwrap_err().to_string();
        assert!(err.contains("8x"), "an explicit Mesh{{8}} says why: {err}");
        assert!(check_samples(2, |_, _| true).is_err(), "only 1, 4 or 8");
        // One format short is enough to refuse.
        assert!(check_samples(4, |f, n| n == 1 || f != DEPTH).is_err());
    }

    #[test]
    fn a_box_in_front_of_the_camera_is_in_view_and_one_behind_is_not() {
        let cam = super::super::render_core::CoreCamera::perspective([50.0, 10.0, 50.0], 0.0, 30.0, 35.0, 60.0);
        let view = cam.view((640, 360));
        assert!(in_view(&view.view_proj, [45.0, 5.0, 45.0], [55.0, 15.0, 55.0]));
        let eye = cam.eye();
        let f = view.forward;
        let behind = [eye[0] - 40.0 * f[0], eye[1] - 40.0 * f[1], eye[2] - 40.0 * f[2]];
        assert!(!in_view(&view.view_proj, [behind[0] - 1.0, behind[1] - 1.0, behind[2] - 1.0], [behind[0] + 1.0, behind[1] + 1.0, behind[2] + 1.0]));
    }
}

#[cfg(test)]
mod class_tests;

#[cfg(test)]
mod view_planes_tests;

// DIG-PATH's slot reuse and the frame path's unwaited remesh (DIG-PATH-TESTS).
#[cfg(test)]
mod dig_path_tests;

// WRAP-RENDER: the 2D laps, their tables and the ≥ 1 px rule.
#[cfg(test)]
mod laps_tests;

// TERRAIN-GROUPS-TESTS: the sample-group word kept from `shade` (CPU model, the shader's bits).
#[cfg(test)]
mod group_word_tests;

impl MeshCore {
    /// Visit retained CPU containers; GPU/driver allocations are excluded.
    pub fn cpu_heap_bytes(&self, path: &str, visit: &mut crate::memory::Visitor<'_>) {
        crate::memory::vec(visit, &format!("{path}.slots"), &self.slots);
        crate::memory::vec(visit, &format!("{path}.cells"), &self.cells);
        crate::memory::vec(visit, &format!("{path}.free"), &self.free);
        self.cull.cpu_heap_bytes(path, visit);
        self.solid.cpu_heap_bytes(&format!("{path}.solid"), visit);
        for (a, b) in &self.cells {
            crate::memory::vec(visit, &format!("{path}.cells.stamped"), a);
            crate::memory::vec(visit, &format!("{path}.cells.stoppers"), b);
        }
        #[cfg(feature = "rtx")]
        crate::memory::vec(visit, &format!("{path}.rt_dirty"), &self.rt_dirty);
    }
}
#[cfg(test)]
mod haze_distance_tests {
    use super::*;
    use crate::wgpu_backend::render_core::CoreCamera;

    #[test]
    fn full_haze_culls_only_boxes_whose_nearest_ground_point_is_fully_hazed() {
        for pitch in [5.0, 35.0, 90.0] {
            for zoom in [4.0, 128.0, 4096.0] {
                for eye in [[0.0; 3], [7.0, 11.0, 13.0], [-37.0, 4096.0, 91.0]] {
                    let mut view = CoreCamera::perspective([0.0; 3], 30.0, pitch, 40.0, zoom).view((100, 100));
                    view.eye = eye;
                    view.haze_full = 5.0;
                    // Ground-plane rectangle distances: edge 4, tangent 5, diagonal 5,
                    // inside, and behind the eye. Height never changes the bound.
                    for (lo, hi, expected) in [
                        ([4.0, -10.0, -2.0], [8.0, 10.0, 2.0], true),
                        ([5.0, -10.0, -2.0], [8.0, 10.0, 2.0], false),
                        ([3.0, -10.0, 4.0], [8.0, 10.0, 9.0], false),
                        ([-2.0, -10.0, -2.0], [2.0, 10.0, 2.0], true),
                        ([-8.0, -10.0, -2.0], [-4.0, 10.0, 2.0], true),
                        ([-8.0, -10.0, -2.0], [-5.0, 10.0, 2.0], false),
                    ] {
                        let shift = |p: [f32; 3]| std::array::from_fn(|a| p[a] + eye[a]);
                        assert_eq!(haze_reach(&view, shift(lo), shift(hi)), expected);
                    }
                    view.haze_full = 0.0;
                    assert!(haze_reach(&view, [-300.0; 3], [-200.0; 3]));
                }
            }
        }
    }

    #[test]
    fn shade_cap_scales_from_1080p_reference_height() {
        let base = ShadeCap::default();
        assert_eq!(base.for_height(1080), base, "1080p behaviour is unchanged");
        assert_eq!(base.for_height(1080).under_px, 1.0);
        assert_eq!(base.for_height(1080).plants_under_px, 0.0);
        assert!((base.for_height(1440).under_px - 4.0 / 3.0).abs() < 1e-6);
        assert_eq!(base.for_height(2160).under_px, 2.0);
        assert_eq!(base.for_height(2160).plants_under_px, 0.0);

        let with_plants = ShadeCap { plants_under_px: 0.75, ..base };
        assert_eq!(with_plants.for_height(1080), with_plants);
        assert!((with_plants.for_height(1440).plants_under_px - 1.0).abs() < 1e-6);
        assert!((with_plants.for_height(2160).plants_under_px - 1.5).abs() < 1e-6);
        assert_eq!(ShadeCap::OFF.for_height(2160), ShadeCap::OFF);
    }
}

/// RB-UNTANGLE: the pack thread's meshing ([`MeshPrep`]) on explicit cells (CPU).
#[cfg(test)]
mod mesh_prep_tests {
    use super::mesher::{self, Solid};
    use super::MeshPrep;

    /// A 32 × 16 × 16 world: rock (material bits 1) below y 4, air above.
    fn cells() -> Vec<[u8; 4]> {
        let (w, h, d) = (32u32, 16u32, 16u32);
        let mut out = vec![[0u8; 4]; (w * h * d) as usize];
        for z in 0..d {
            for y in 0..4 {
                for x in 0..w {
                    out[((z * h + y) * w + x) as usize] = [1, 0, 0, 0];
                }
            }
        }
        out
    }

    fn at(x: u32, y: u32, z: u32) -> usize {
        ((z * 16 + y) * 32 + x) as usize
    }

    /// **Water or colour changes no class and meshes nothing; terrain meshes what it touches.**
    /// Worked by hand: a cell's class is its material bits (`r & 3`) or a stamped part (`r`'s
    /// part bits); water lives in `g`, style in `a`. Water put on the floor at (5, 4, 5), and a
    /// rock cell's style changed at (6, 3, 6), over boxes holding both: no mesh. A rock cell
    /// dug at (20, 3, 9) (chunk (1, 0, 0), not on a chunk border in x, y or z): its own chunk is
    /// meshed and equals a fresh mesher's mesh of the same cells. Rejects a water or colour change
    /// that remeshes, a dig that does not, or a mesh unlike the mesher's own.
    #[test]
    fn only_a_class_change_meshes_and_the_mesh_is_the_meshers() {
        let dims = [32, 16, 16];
        let mut c = cells();
        let mut prep = MeshPrep::new(dims, false, &c);
        c[at(5, 4, 5)][1] = 200;
        c[at(6, 3, 6)][3] = 17;
        let boxes = [([0, 0, 0], [16, 16, 16])];
        assert!(prep.update(&c, &boxes).is_empty(), "water and colour remeshed something");
        c[at(20, 3, 9)][0] = 0;
        let made = prep.update(&c, &[([16, 0, 8], [8, 8, 8])]);
        let chunks: Vec<[u32; 3]> = made.iter().map(|(k, _)| *k).collect();
        assert_eq!(chunks, vec![[1, 0, 0]], "the dig's own chunk alone");
        let fresh = Solid::from_cells(dims, &c);
        assert!(made[0].1 == mesher::mesh_chunk(&fresh, [1, 0, 0]), "the prepared mesh is not the mesher's");
        assert!(prep.classes() == &fresh, "the prepared classes are not the cells'");
    }

    /// **RB-UNTANGLE-2: the whole world's meshes made off the presenter are the mesher's.** The
    /// 32 × 16 × 16 world (2 × 1 × 1 chunks of 16³) classed, then a dig at (20, 3, 9) and every
    /// class reloaded in place (a full pack): the classes equal a fresh class of the cells, and
    /// `whole` hands every chunk once, each mesh equal to a fresh mesher's of the same cells.
    /// Rejects a stale class kept by the in-place reload, a chunk missing or twice, or a mesh
    /// unlike the mesher's.
    #[test]
    fn whole_meshes_are_every_chunk_as_the_mesher_makes_it() {
        let dims = [32, 16, 16];
        let mut c = cells();
        let mut prep = MeshPrep::new(dims, false, &c);
        c[at(20, 3, 9)][0] = 0;
        prep.reload_all(&c);
        let fresh = Solid::from_cells(dims, &c);
        assert!(prep.classes() == &fresh, "the in-place reload kept a stale class");
        let whole = prep.whole();
        assert!(whole.classes == fresh);
        let chunks: Vec<[u32; 3]> = whole.meshes.iter().map(|(k, _)| *k).collect();
        assert_eq!(chunks, vec![[0, 0, 0], [1, 0, 0]], "every chunk once");
        for (k, m) in &whole.meshes {
            assert!(*m == mesher::mesh_chunk(&fresh, *k), "chunk {k:?}'s mesh is not the mesher's");
        }
        assert!(whole.quads() > 0);
    }
}
