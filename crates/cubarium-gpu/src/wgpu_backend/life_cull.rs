//! **RF-SWITCH: the plant pass's cull under `FEED_LIFE`** (`shaders/life_cull.wgsl`). The
//! expanded cells live only on the GPU, so the cull runs there: each frame, for each lap the
//! view sees, the indices of the cells whose box can be in view, in the cells' own order, and
//! that lap's indirect draw over them. The plant pass draws lap `j` with `k.x = j`
//! (`rcore_plant_feed.wgsl`'s `lifeCellOf`). Each instance still names its cell by the cell's
//! own index, so the visibility key, picks and the shade are as without the cull, and with the
//! order kept the picture is too.
//!
//! The frustum test encloses the current sway and drape reach with a voxel of margin.
//! The camera pass can also drop a cell wholly behind the plant shade's depth limit,
//! using the current frame's farthest depth in each 8x8 tile. The sun and standalone
//! draws have no camera depth and keep their original lists.
//!
//! **RF-VRAM: the list's room.** The list has room for every cell once (the cells' capacity
//! and a quarter), not once a lap: World 5's orbit sees 11 laps, and room for every cell on
//! every one took 187 MiB, where a view lists under a million cells (4 MiB). A view whose
//! laps together see more cells than the room has (`cull_write` reads the scan's total)
//! uses [`ALL_CELLS`] for each lap's head and its draw covers every cell. With camera depth,
//! one mask per cell still fits and `lifeCellOf` skips copies missing from its mask. Otherwise
//! the vertex pass reads hidden slots from the list's suffix and tests clip and size as usual.

use anyhow::Result;
use bytemuck::{Pod, Zeroable};

use super::{Gpu, LifeDraw, ScanParams, Staging, bind, storage, uniform};

/// The most laps one cull lists; a view with more draws every cell on each lap.
pub const CULL_LAPS: usize = 16;
/// RF-VRAM: a lap head meaning "no list: every cell" (`life_cull.wgsl`'s `ALL_CELLS`), written
/// when the laps see more cells than the list has room for.
pub const ALL_CELLS: u32 = u32::MAX;
// life_cull.wgsl can store a physical cell address in 24 bits beside seven lap bits.
const _: () = assert!(super::MAX_DRAWN_CELLS < (1 << 24));
/// World voxels added to every side of a cell's box (`plant_cull::MARGIN`'s reason).
pub const CULL_MARGIN: f32 = 1.0;
/// Cells a block (the shader's workgroup).
const BLOCK: u32 = 256;
/// `life_scan.wgsl`'s block of values.
const SCAN_BLOCK: u32 = 1024;
/// Render pixels on a side of a depth tile (`life_cull.wgsl`'s TILE).
const TILE: u32 = 8;

/// RF-VRAM: the list's room, in cells, for an expansion with room for `cells` cells: every
/// cell once and a quarter more (laps share it; past it the cull draws every cell).
pub fn list_room(cells: u32) -> u64 {
    let cells = u64::from(cells);
    cells + cells / 4
}

/// `life_cull.wgsl`'s `CullParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct CullParams {
    view_proj: [[f32; 4]; 4],
    laps: [[f32; 4]; CULL_LAPS],
    n_laps: u32,
    blocks: u32,
    slot_cap: u32,
    slots: u32,
    reach: f32,
    margin: f32,
    clock: f32,
    grow: f32,
    hidden_n: u32,
    /// RF-VRAM: the list's room in cells, after its head.
    list_cap: u32,
    flat: u32,
    draw_flags: u32,
    glyph_mask: u32,
    far_px: f32,
    far_band: f32,
    far_height: f32,
    /// HORIZON: the bend's focus x and z, k, flat radius ([`LifeCull::set_bend`]).
    bend: [f32; 4],
    /// Ring dimensions, then fine plant command count and cover wind strength.
    ring: [f32; 4],
    depth: [f32; 4],
}

/// **CULL-SIZE: the cull's uniform for the counted frame's census tests**
/// (`fine_census_tests.wgsl`): the fields the fine box tests read, as [`LifeCull::record`],
/// [`LifeCull::set_bend`], [`LifeCull::set_ring`], [`LifeCull::set_fine_prefix`] and
/// [`LifeCull::set_depth`] write them (the view, the plants' slots, the bend, the ring with the
/// plant commands and the cover's wind, the picture size, parallel reach and bias); the cell
/// cull's own left zero.
pub(crate) fn census_params(view_proj: [[f32; 4]; 4], slots: (u32, u32), bend: [f32; 4], ring: [f32; 4], depth: [f32; 4]) -> Vec<u8> {
    let p = CullParams { view_proj, slots: slots.0, slot_cap: slots.1, bend, ring, depth, ..Zeroable::zeroed() };
    bytemuck::bytes_of(&p).to_vec()
}

/// **NEAREST-COPY: a plant the fine pass draws, whose coarse cells the plant pass leaves out**
/// (`slot`), and on which copy. A grown plant is drawn fine on its nearest copy round the ring
/// alone: `at` is the x and z of that copy's anchor, and a cell of the plant is left out only
/// on the lap that draws it within half a map of `at` (on x; on z too where the world wraps on
/// z): every other copy shows its coarse cells whole. `None`: left out on every lap (a fine
/// trial's plant, drawn fine on every copy).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HiddenPlant {
    pub slot: u32,
    pub at: Option<[f32; 2]>,
}

impl HiddenPlant {
    /// Left out on every lap.
    pub fn everywhere(slot: u32) -> Self {
        Self { slot, at: None }
    }

    /// **Whether the copy of the cell at world voxel `cell` (x, z) drawn moved by `off` (x, z: a
    /// lap's offset) is left out**, on a ring `ring` wide (x) and deep (z; 0 where z does not
    /// wrap): the cell's centre so moved lies in `at - ring / 2 .. at + ring / 2`, half open, so
    /// exactly one lap's copy of each cell is (`life_cull.wgsl`'s `hiddenOn`).
    pub fn hides(&self, cell: [u32; 2], off: [f32; 2], ring: [f32; 2]) -> bool {
        let Some(at) = self.at else { return true };
        let within = |c: u32, o: f32, a: f32, r: f32| {
            let d = c as f32 + 0.5 + o - a;
            d >= -0.5 * r && d < 0.5 * r
        };
        within(cell[0], off[0], at[0], ring[0]) && (ring[1] <= 0.0 || within(cell[1], off[1], at[1], ring[1]))
    }

    /// The lap (x, z) whose copy of the cell at world voxel `cell` (x, z) is left out, on a ring
    /// `ring` as [`Self::hides`] has it; `None` where every lap's is. A lap `(x, z)` is offset
    /// `(x ring.0, z ring.1)`.
    pub fn lap_of(&self, cell: [u32; 2], ring: [f32; 2]) -> Option<(i32, i32)> {
        let at = self.at?;
        let lap = |c: u32, a: f32, r: f32| ((a - 0.5 * r - c as f32 - 0.5) / r).ceil() as i32;
        Some((lap(cell[0], at[0], ring[0]), if ring[1] > 0.0 { lap(cell[1], at[1], ring[1]) } else { 0 }))
    }
}

/// NEAREST-COPY: **the words the cull and the plant pass read `hidden` (ascending by slot) as**:
/// the slots, then each one's x, then each one's z (f32 bits; an x of all ones: every lap).
pub fn hidden_words(hidden: &[HiddenPlant]) -> Vec<u32> {
    let mut words = Vec::with_capacity(hidden.len() * 3);
    words.extend(hidden.iter().map(|h| h.slot));
    words.extend(hidden.iter().map(|h| h.at.map_or(u32::MAX, |a| a[0].to_bits())));
    words.extend(hidden.iter().map(|h| h.at.map_or(0, |a| a[1].to_bits())));
    words
}

/// The cell and fine plant culls share the view, wind tips and terrain depth tiles.
pub(crate) fn cull_source() -> String {
    format!("{}\n{}\n{}", include_str!("../../shaders/life_cull.wgsl"),
        include_str!("render_core/plant_far_rule.wgsl"), include_str!("../../shaders/life_fine_cull.wgsl"))
}

/// FAR-COVER-2: what the cull needs of the far level this frame
/// ([`super::super::render_core::plant_far`]): its brick table (binding 14), the handover in
/// render pixels of a voxel's edge, its band and the render height.
#[derive(Clone, Debug)]
pub(crate) struct FarInput {
    pub bricks: wgpu::Buffer,
    pub px: f32,
    pub band: f32,
    pub height: f32,
}

/// What one [`LifeCull::record`] gives the plant pass: the list (its head, one first place a
/// lap, then the cells; the plant pass's group 1 binding 7) and the draws' arguments (lap `j`
/// at byte `16 j`), for `laps` laps.
#[derive(Clone, Debug)]
pub struct Culled {
    pub list: wgpu::Buffer,
    pub args: wgpu::Buffer,
    pub laps: usize,
    pub(crate) quads: Option<wgpu::Buffer>,
}

impl Culled {
    /// The original commands stay at the front for the draw-list counters.
    pub(crate) fn indexed_args_offset(&self, lap: usize) -> u64 {
        (16 * CULL_LAPS + 20 * lap) as u64
    }
}

// rcPlantVert chooses its face from vertex / 6 and UV from vertex % 6.
// Preserve the triangle diagonal, winding and order at every equal-depth tie.
fn quad_indices() -> [u16; 36] {
    std::array::from_fn(|i| (i / 6 * 6 + [0, 1, 2, 0, 2, 5][i % 6]) as u16)
}

struct CullGroups {
    // Counts, sums, list and hidden are invalidated locally when they grow.
    // The front's three buffers can change independently on a revision publish.
    front: [wgpu::Buffer; 9],
    count: wgpu::BindGroup,
    write: wgpu::BindGroup,
    order: wgpu::BindGroup,
    scans: [wgpu::BindGroup; 3],
}

#[derive(Clone)]
pub(crate) struct CullPipelines {
    depth_tiles: wgpu::ComputePipeline,
    fine: wgpu::ComputePipeline,
    /// HIDDEN-CULL: the cull of every entry by itself (`life_fine_cull.wgsl`).
    entry: [wgpu::ComputePipeline; 4],
    count: wgpu::ComputePipeline,
    write: wgpu::ComputePipeline,
    order: wgpu::ComputePipeline,
    scan: [wgpu::ComputePipeline; 3],
}

struct DepthTiles {
    source: wgpu::TextureView,
    group: wgpu::BindGroup,
    buffer: wgpu::Buffer,
    dims: [u32; 2],
    params: [f32; 4],
}

struct FineCull {
    args: wgpu::Buffer,
    inputs: [wgpu::Buffer; 5],
    group: wgpu::BindGroup,
}

/// **HIDDEN-CULL: what the cull of every entry by itself is run over** (`life_fine_cull.wgsl`'s
/// `cull_fine_entries`): the camera's culled prefix of records (`records` of `args`, the first
/// `plants` of them the grown plants'), a merged frame's dynamic layer-A records (that list's
/// own, from its first), the camera instances they draw (`rows`: every run ends within them), the
/// arena and copies the boxes are read from, the kept instances' numbers (`remap`, a word each)
/// and copy references (`refs`, COVER-CULL: four words each, the fine data group's binding 8,
/// what the vertex reads), whether a cover brick's box can be made (`cover`: the cover's wind is
/// known; else a brick is kept), and (COVER-CULL) whether the terrain's tiles may skip a brick
/// (`cover_terrain`; else only a brick wholly off the picture is skipped).
pub(crate) struct EntryInputs<'a> {
    pub(crate) args: &'a wgpu::Buffer,
    pub(crate) records: u32,
    pub(crate) plants: u32,
    pub(crate) dyn_args: Option<(&'a wgpu::Buffer, u32)>,
    pub(crate) rows: u32,
    pub(crate) arena: &'a wgpu::Buffer,
    pub(crate) copies: &'a wgpu::Buffer,
    pub(crate) remap: &'a wgpu::Buffer,
    pub(crate) refs: &'a wgpu::Buffer,
    pub(crate) cover: bool,
    pub(crate) cover_terrain: bool,
}

/// **HIDDEN-CULL: what the cull of every entry gives the draws**: each list's records as kept
/// (the main list's, `None` with none culled; the dynamic list's), and by instance its mark and
/// its number among those kept (`life_fine_cull.wgsl`'s `fineMarks` and `fineKept`, which a
/// census counts by), over `rows` instances.
#[derive(Clone)]
pub(crate) struct EntryCulled {
    pub(crate) main: Option<wgpu::Buffer>,
    pub(crate) dynamic: Option<wgpu::Buffer>,
    pub(crate) marks: wgpu::Buffer,
    pub(crate) kept: wgpu::Buffer,
    pub(crate) rows: u32,
}

/// HIDDEN-CULL: the entry cull's buffers and groups, made again when an input buffer changes or
/// the instances or records outgrow them.
struct EntryCull {
    inputs: Vec<wgpu::Buffer>,
    rows_cap: u32,
    records_cap: [u32; 2],
    marks: wgpu::Buffer,
    kept: wgpu::Buffer,
    sums: wgpu::Buffer,
    scan_params: wgpu::Buffer,
    /// The main list's uniform (`fineEntryU`) and the dynamic list's.
    uniforms: [wgpu::Buffer; 2],
    visible: [wgpu::Buffer; 2],
    mark: [Option<wgpu::BindGroup>; 2],
    records: [Option<wgpu::BindGroup>; 2],
    test: wgpu::BindGroup,
    remap: wgpu::BindGroup,
    scans: [wgpu::BindGroup; 3],
}

/// **HIDDEN-CULL: the switch**, read once: `CUBARIUM_FINE_ENTRY_CULL=0` keeps today's cull of
/// whole records (a record of up to 16 instances, emptied only when all are behind the
/// terrain); unset or anything else, every entry is tested by itself, off the picture too.
pub(crate) fn entry_cull_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("CUBARIUM_FINE_ENTRY_CULL").map_or(true, |v| v != "0"))
}

fn depth_tiles(size: (u32, u32)) -> [u32; 2] {
    [size.0.div_ceil(TILE), size.1.div_ceil(TILE)]
}

/// The cull's buffers, grown to the cells and laps they serve.
pub struct LifeCull {
    pipes: CullPipelines,
    params: wgpu::Buffer,
    scan_params: wgpu::Buffer,
    counts: wgpu::Buffer,
    counts_cap: u32,
    sums: wgpu::Buffer,
    list: wgpu::Buffer,
    list_cap: u64,
    list_hidden_cap: u64,
    args: wgpu::Buffer,
    /// RF-SWITCH 4a: the slots the fine pass draws instead, and the room for them.
    hidden: wgpu::Buffer,
    hidden_cap: u64,
    masks: wgpu::Buffer,
    flat: bool,
    compact_faces: bool,
    indexed: bool,
    quads: Option<wgpu::Buffer>,
    order_chunks: bool,
    omit_coincident: bool,
    legacy_bindings: bool,
    pub(crate) solid_glyphs: u32,
    force_overflow: bool,
    /// HORIZON: the bend the culled cells are drawn with ([`Self::set_bend`]).
    bend: [f32; 4],
    /// NEAREST-COPY: the ring the hidden copies are found on ([`Self::set_ring`]).
    ring: [f32; 4],
    groups: Option<CullGroups>,
    /// FAR-COVER-2: this frame's far level (`None`: off), and the table bound without one.
    far: Option<FarInput>,
    far_none: wgpu::Buffer,
    depth_cull: bool,
    depth: Option<DepthTiles>,
    fine: Option<FineCull>,
    entry: Option<EntryCull>,
}

impl CullPipelines {
    pub(crate) fn build(gpu: &Gpu) -> Self {
        let module = |label, src: &str| {
            gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(src.to_owned().into()),
            })
        };
        // PLANT-WHY: a probe's edits (none unless `CUBARIUM_PLANT_WHY` names one).
        let source = crate::wgpu_backend::render_core::plant_why::PlantWhy::get()
            .edit_cull(&cull_source())
            .expect("the plant cull's probe edits");
        let cull = module("life cull", &source);
        let scan = module("life scan", include_str!("../../shaders/life_scan.wgsl"));
        let make = |module: &wgpu::ShaderModule, entry: &str| {
            crate::pipeline_cache::compute_pipeline(
                &gpu.device,
                &wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: None,
                    module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: gpu.disk_pipeline_cache(),
                },
            )
        };
        Self {
            depth_tiles: make(&cull, "depth_tiles"),
            fine: make(&cull, "cull_fine_draws"),
            entry: ["cull_fine_mark", "cull_fine_entries", "cull_fine_remap", "cull_fine_records"].map(|e| make(&cull, e)),
            count: make(&cull, "cull_count"),
            write: make(&cull, "cull_write"),
            order: make(&cull, "order_chunks"),
            scan: [make(&scan, "scan_blocks"), make(&scan, "scan_sums"), make(&scan, "scan_add")],
        }
    }
}

impl LifeCull {
    /// HORIZON: the next culls keep the cells the bend draws into view (`Bend::row`: the
    /// focus's x and z, k, the flat radius; k zero is flat, as before).
    pub fn set_bend(&mut self, row: [f32; 4]) {
        self.bend = row;
    }

    /// NEAREST-COPY: the ring the next culls' hidden copies are found on ([`HiddenPlant::hides`]):
    /// its width, and its depth where it wraps on z (else 0).
    pub fn set_ring(&mut self, width: f32, depth: f32) {
        self.ring = [width, depth, 0.0, 0.0];
    }

    /// Alongside the ring in this camera's CullParams. The plant prefix fits
    /// exactly in a float (one workgroup per record, at most 65535 records).
    pub(crate) fn set_fine_prefix(&mut self, plants: u32, wind: f32) {
        self.ring[2] = plants as f32;
        self.ring[3] = wind;
    }

    pub fn new(gpu: &Gpu) -> Self {
        Self::with_pipelines(gpu, &CullPipelines::build(gpu))
    }

    pub(crate) fn with_pipelines(gpu: &Gpu, pipes: &CullPipelines) -> Self {
        Self {
            pipes: pipes.clone(),
            params: uniform(gpu, "life cull params", std::mem::size_of::<CullParams>() as u64),
            scan_params: uniform(gpu, "life cull scan params", std::mem::size_of::<ScanParams>() as u64),
            counts: storage(gpu, "life cull counts", 16, wgpu::BufferUsages::empty()),
            counts_cap: 0,
            sums: storage(gpu, "life cull sums", 16, wgpu::BufferUsages::empty()),
            list: storage(gpu, "life cull list", (CULL_LAPS as u64 + 2) * 4, wgpu::BufferUsages::empty()),
            list_cap: 1,
            list_hidden_cap: 0,
            args: storage(gpu, "life cull draws", CULL_LAPS as u64 * 16, wgpu::BufferUsages::INDIRECT),
            hidden: storage(gpu, "life cull hidden slots", 16, wgpu::BufferUsages::empty()),
            hidden_cap: 4,
            groups: None,
            masks: storage(gpu, "plant visibility lap masks", 16, wgpu::BufferUsages::empty()),
            compact_faces: false,
            indexed: false,
            quads: None,
            order_chunks: false,
            omit_coincident: false,
            legacy_bindings: false,
            solid_glyphs: 0,
            flat: std::env::var_os("CUBARIUM_PLANT_BENCH_FLAT_CULL").is_some(),
            force_overflow: std::env::var_os("CUBARIUM_PLANT_BENCH_OVERFLOW").is_some(),
            bend: [0.0; 4],
            ring: [0.0; 4],
            far: None,
            far_none: storage(gpu, "life cull without far blocks", 16, wgpu::BufferUsages::empty()),
            depth_cull: false,
            depth: None,
            fine: None,
            entry: None,
        }
    }

    /// FAR-COVER-2: the far level the next [`Self::record`]s leave out cells for (`None`: off).
    pub(crate) fn set_far(&mut self, far: Option<FarInput>) {
        self.far = far;
    }

    /// The core's vertex shader also accepts three candidate faces per box, starting
    /// at vertex 36. Keep the six-face indirect ABI for standalone users of the cull.
    pub(crate) fn for_visibility(gpu: &Gpu, pipes: &CullPipelines) -> Self {
        let mut cull = Self::with_pipelines(gpu, pipes);
        cull.omit_coincident = std::env::var_os("CUBARIUM_PLANT_BENCH_KEEP_SHARED").is_none();
        cull.compact_faces = std::env::var_os("CUBARIUM_PLANT_BENCH_SIX_FACES").is_none();
        cull.order_chunks = !cull.flat && std::env::var_os("CUBARIUM_PLANT_BENCH_LIST_ORDER").is_none();
        cull.depth_cull = !cull.flat && std::env::var_os("CUBARIUM_PLANT_BENCH_NO_DEPTH_CULL").is_none();
        cull
    }

    pub(crate) fn release_depth(&mut self) {
        if self.depth.take().is_some() { self.groups = None; }
        self.release_fine();
    }

    pub(crate) fn release_fine(&mut self) {
        self.fine = None;
        self.entry = None;
    }

    pub(crate) fn fine_bytes(&self) -> u64 {
        self.fine.as_ref().map_or(0, |f| f.args.size())
            + self.entry.as_ref().map_or(0, |e| e.visible.iter().chain([&e.marks, &e.kept, &e.sums]).map(wgpu::Buffer::size).sum())
    }

    /// **HIDDEN-CULL: every entry the camera's culled records draw, tested by itself** (the
    /// module's `cull_fine_entries`) against this picture's view and terrain tiles, and the
    /// records written again to draw the kept ones through `inputs.remap`. Only after a
    /// successful camera cull in this encoder (its depth tiles); `None` without them or records.
    /// Dispatches: a lane a record twice (mark, write), a group of 32 lanes an instance, a lane
    /// an instance, and the scan's blocks of 1,024 instances.
    pub(crate) fn record_entries(
        &mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, draw: &LifeDraw, inputs: &EntryInputs<'_>,
    ) -> Option<EntryCulled> {
        let depth = self.depth.as_ref()?.buffer.clone();
        let dyn_records = inputs.dyn_args.map_or(0, |d| d.1);
        let counts = [inputs.records, dyn_records];
        // COVER-CULL: every kept instance must find its room in both lists (else nothing is culled).
        let room = (inputs.remap.size() / 4).min(inputs.refs.size() / 16);
        if counts == [0, 0] || inputs.rows == 0 || u64::from(inputs.rows) > 65535 * 65535 || u64::from(inputs.rows) > room {
            return None;
        }
        let mut key = vec![inputs.args.clone(), inputs.arena.clone(), inputs.copies.clone(), inputs.remap.clone(), inputs.refs.clone(), draw.slots.clone(), depth.clone()];
        key.extend(inputs.dyn_args.map(|d| d.0.clone()));
        let fits = self.entry.as_ref().is_some_and(|e| e.inputs == key && inputs.rows <= e.rows_cap
            && counts[0] <= e.records_cap[0] && counts[1] <= e.records_cap[1] && e.mark[1].is_some() == inputs.dyn_args.is_some());
        if !fits {
            let old = self.entry.take();
            let grow = |n: u32, had: u32| n.max(had).max(1).next_power_of_two();
            let rows_cap = grow(inputs.rows, old.as_ref().map_or(0, |e| e.rows_cap));
            let records_cap = [0, 1].map(|i| grow(counts[i], old.as_ref().map_or(0, |e| e.records_cap[i])));
            let words = |label: &str, n: u32| storage(gpu, label, 4 * u64::from(n), wgpu::BufferUsages::empty());
            let marks = words("fine entry cull marks", rows_cap);
            let kept = words("fine entry cull kept", rows_cap + 1);
            let sums = words("fine entry cull sums", rows_cap.div_ceil(SCAN_BLOCK).max(1));
            let scan_params = uniform(gpu, "fine entry cull scan params", std::mem::size_of::<ScanParams>() as u64);
            let uniforms = [0, 1].map(|_| uniform(gpu, "fine entry cull records", 16));
            let visible = [0, 1].map(|i| storage(gpu, "visible fine camera entries", 20 * u64::from(records_cap[i]), wgpu::BufferUsages::INDIRECT));
            let p = &self.pipes.entry;
            let sources = [Some(inputs.args), inputs.dyn_args.map(|d| d.0)];
            let mark = [0, 1].map(|i| sources[i].map(|src| bind(gpu, &p[0], "fine entry cull marks", &[
                (18, src), (38, &marks), (41, &uniforms[i]),
            ])));
            let records = [0, 1].map(|i| sources[i].map(|src| bind(gpu, &p[3], "fine entry cull records", &[
                (18, src), (21, &visible[i]), (39, &kept), (41, &uniforms[i]),
            ])));
            let test = bind(gpu, &p[1], "fine entry cull tests", &[
                (0, &self.params), (2, &draw.slots), (15, &depth), (19, inputs.arena), (20, inputs.copies),
                (38, &marks), (39, &kept), (41, &uniforms[0]),
            ]);
            let remap = bind(gpu, &p[2], "fine entry cull remap", &[
                (20, inputs.copies), (39, &kept), (40, inputs.remap), (41, &uniforms[0]), (42, inputs.refs),
            ]);
            let scans = self.pipes.scan.each_ref().map(|s| bind(gpu, s, "fine entry cull scan", &[(0, &scan_params), (1, &kept), (2, &sums)]));
            self.entry = Some(EntryCull { inputs: key, rows_cap, records_cap, marks, kept, sums, scan_params, uniforms, visible, mark, records, test, remap, scans });
        }
        let e = self.entry.as_ref()?;
        let rows = inputs.rows;
        let scan = ScanParams { n: rows, blocks: rows.div_ceil(SCAN_BLOCK), _pad: [0; 2] };
        let cover = u32::from(inputs.cover) | (u32::from(inputs.cover && inputs.cover_terrain) << 1);
        let mut staging = Staging::default();
        staging.put(bytemuck::bytes_of(&scan), &e.scan_params);
        staging.put(bytemuck::cast_slice(&[inputs.records, inputs.plants.min(inputs.records), rows, cover]), &e.uniforms[0]);
        staging.put(bytemuck::cast_slice(&[dyn_records, 0, rows, cover]), &e.uniforms[1]);
        staging.record(gpu, encoder).ok()?;
        encoder.clear_buffer(&e.marks, 0, Some(4 * u64::from(rows)));
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("fine camera entry cull"), timestamp_writes: None,
        });
        let p = &self.pipes.entry;
        for (i, &n) in counts.iter().enumerate() {
            if let Some(group) = e.mark[i].as_ref().filter(|_| n > 0) {
                pass.set_pipeline(&p[0]);
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(n.div_ceil(64), 1, 1);
            }
        }
        pass.set_pipeline(&p[1]);
        pass.set_bind_group(0, &e.test, &[]);
        pass.dispatch_workgroups(rows.min(65535), rows.div_ceil(65535), 1);
        pass.set_pipeline(&self.pipes.scan[0]);
        pass.set_bind_group(0, &e.scans[0], &[]);
        pass.dispatch_workgroups(scan.blocks.max(1), 1, 1);
        pass.set_pipeline(&self.pipes.scan[1]);
        pass.set_bind_group(0, &e.scans[1], &[]);
        pass.dispatch_workgroups(1, 1, 1);
        pass.set_pipeline(&self.pipes.scan[2]);
        pass.set_bind_group(0, &e.scans[2], &[]);
        pass.dispatch_workgroups(scan.blocks.max(1), 1, 1);
        pass.set_pipeline(&p[2]);
        pass.set_bind_group(0, &e.remap, &[]);
        pass.dispatch_workgroups(rows.div_ceil(64), 1, 1);
        for (i, &n) in counts.iter().enumerate() {
            if let Some(group) = e.records[i].as_ref().filter(|_| n > 0) {
                pass.set_pipeline(&p[3]);
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(n.div_ceil(64), 1, 1);
            }
        }
        drop(pass);
        Some(EntryCulled {
            main: (inputs.records > 0).then(|| e.visible[0].clone()),
            dynamic: (dyn_records > 0).then(|| e.visible[1].clone()),
            marks: e.marks.clone(),
            kept: e.kept.clone(),
            rows,
        })
    }

    /// Only after a successful camera cull in this encoder. The CPU's indirect
    /// buffer survives camera frames and also carries B and sun draws.
    /// Write a fresh copy of just the requested camera prefix every picture.
    pub(crate) fn record_fine(
        &mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, draw: &LifeDraw,
        (records, [source, arena, copies]): (u32, [&wgpu::Buffer; 3]),
    ) -> Option<&wgpu::Buffer> {
        let depth = &self.depth.as_ref()?.buffer;
        // One group per record, up to the portable dispatch limit.
        if records == 0 || records > 65535 { return None; }
        let bytes = 20 * u64::from(records);
        let inputs = [source, arena, copies, &draw.slots, depth];
        if self.fine.as_ref().is_none_or(|f| bytes > f.args.size() || f.inputs.each_ref() != inputs) {
            if source.size() > u64::from(gpu.device.limits().max_storage_buffer_binding_size) { return None; }
            let args = match self.fine.take() {
                Some(f) if bytes <= f.args.size() => f.args,
                _ => storage(gpu, "visible fine camera draws", 20 * u64::from(records.next_power_of_two()),
                    wgpu::BufferUsages::INDIRECT),
            };
            let group = bind(gpu, &self.pipes.fine, "fine camera depth cull", &[
                (0, &self.params), (2, &draw.slots), (15, depth), (18, source),
                (19, arena), (20, copies), (21, &args),
            ]);
            self.fine = Some(FineCull { args, inputs: inputs.map(Clone::clone), group });
        }
        let f = self.fine.as_ref()?;
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("fine camera depth cull"), timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipes.fine);
        pass.set_bind_group(0, &f.group, &[]);
        pass.dispatch_workgroups(records, 1, 1);
        Some(&f.args)
    }

    /// Use the same resolved view depth and bias as the shade's plantGroups.
    /// Only the camera calls this. Resolution changes rebind the source, and
    /// projection changes need just a uniform update.
    pub(crate) fn set_depth(
        &mut self,
        gpu: &Gpu,
        source: &wgpu::TextureView,
        size: (u32, u32),
        draw: &LifeDraw,
        parallel_reach: f32,
        bias: f32,
    ) {
        let dims = depth_tiles(size);
        let tiles = u64::from(dims[0]) * u64::from(dims[1]);
        // A small feed has fewer candidates than even the number of tiles.
        if !self.depth_cull || draw.out.cells.size() / 16 < tiles {
            self.release_depth();
            return;
        }
        let params = [size.0 as f32, size.1 as f32, parallel_reach, bias];
        if let Some(d) = &mut self.depth && &d.source == source {
            d.params = params;
            return;
        }
        let buffer = storage(gpu, "plant depth tiles", 4 * tiles, wgpu::BufferUsages::empty());
        let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("plant depth tiles"),
            layout: &self.pipes.depth_tiles.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 16, resource: buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 17, resource: wgpu::BindingResource::TextureView(source) },
            ],
        });
        self.groups = None;
        self.depth = Some(DepthTiles { source: source.clone(), group, buffer, dims, params });
    }

    pub(crate) fn set_indexed(&mut self, gpu: &Gpu, on: bool) {
        self.indexed = on && !self.legacy_bindings;
        if self.indexed && self.quads.is_none() {
            let index = super::super::upload::buffer(gpu, "plant quad corners", 72, wgpu::BufferUsages::INDEX);
            gpu.queue.write_buffer(&index, 0, bytemuck::cast_slice(&quad_indices()));
            self.quads = Some(index);
            self.args = storage(gpu, "life cull draws with indexed commands", CULL_LAPS as u64 * 36, wgpu::BufferUsages::INDIRECT);
            self.groups = None;
        }
    }

    /// Load both kernels from the capture's reference revision. Its bindings end at 7.
    pub(crate) fn capture_reference(gpu: &Gpu, source: &str) -> Self {
        let mut cull = Self::new(gpu);
        let shader = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("reference plant cull"), source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = |entry| crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
            label: Some(entry), layout: None, module: &shader, entry_point: Some(entry),
            compilation_options: Default::default(), cache: gpu.disk_pipeline_cache(),
        });
        cull.pipes.count = pipeline("cull_count");
        cull.pipes.write = pipeline("cull_write");
        cull.legacy_bindings = true;
        cull.flat = true;
        cull
    }

    /// The list buffer the plant pass binds (binding 7), as it stands.
    pub fn list(&self) -> &wgpu::Buffer {
        &self.list
    }

    /// RF-PLANT-COST: the cells the last [`Self::record`] listed over its first `laps` laps
    /// (read back: waits on the GPU). For benches and tests.
    pub fn listed(&self, gpu: &Gpu, laps: usize) -> Result<u64> {
        let words = super::read_words(gpu, &self.args, 16 * laps.min(CULL_LAPS) as u64)?;
        Ok(words.chunks(4).map(|a| u64::from(a[1])).sum())
    }

    /// **The cull** of `draw`'s cells for a view whose clip transform is `view_proj` (the
    /// plant pass's `life.viewProj`, column-major), on the laps offset by `laps` (world voxels:
    /// `k.z W`, 0, and on a torus `k.w D`), drape cords reaching `reach` voxels. `None` with
    /// no lap, or more than [`CULL_LAPS`]: draw every cell. RF-SWITCH 4a: no cell of a slot in
    /// `hidden` (ascending by slot: the plants the fine pass draws instead) is drawn on the lap
    /// it is hidden on (NEAREST-COPY: [`HiddenPlant::hides`], on the ring of [`Self::set_ring`]).
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        draw: &LifeDraw,
        view_proj: [[f32; 4]; 4],
        laps: &[[f32; 3]],
        reach: f32,
        hidden: &[HiddenPlant],
    ) -> Result<Option<Culled>> {
        if laps.is_empty() || laps.len() > CULL_LAPS || !reach.is_finite() {
            return Ok(None);
        }
        let meter = super::plant_meter::Sample::begin(gpu,encoder,"cull");
        let out = &draw.out;
        let cap = (out.cells.size() / 16).min(u64::from(u32::MAX)) as u32;
        let blocks = cap.div_ceil(BLOCK).max(1);
        let n = laps.len() as u32 * blocks;
        let mask_bytes = u64::from(blocks) * u64::from(BLOCK) * 4;
        if !self.flat && mask_bytes > self.masks.size() {
            self.groups = None;
            self.masks = storage(gpu, "plant visibility lap masks", mask_bytes, wgpu::BufferUsages::empty());
        }
        let words = if self.order_chunks { 3 * n + 1 } else { n + 1 };
        if words > self.counts_cap {
            self.groups = None;
            self.counts_cap = words.next_power_of_two();
            self.counts = storage(gpu, "life cull counts", u64::from(self.counts_cap) * 4, wgpu::BufferUsages::empty());
            self.sums = storage(gpu, "life cull sums", u64::from(self.counts_cap.div_ceil(SCAN_BLOCK).max(1)) * 4, wgpu::BufferUsages::empty());
        }
        // RF-VRAM: room for every cell once, whatever the laps (the module header).
        let want = list_room(cap);
        let hidden = hidden_words(hidden);
        if want > self.list_cap || hidden.len() as u64 > self.list_hidden_cap {
            self.groups = None;
            self.list_cap = self.list_cap.max(want);
            self.list_hidden_cap = self.list_hidden_cap.max((hidden.len() as u64).next_power_of_two());
            self.list = storage(gpu, "life cull list", (CULL_LAPS as u64 + self.list_cap + self.list_hidden_cap + 1) * 4, wgpu::BufferUsages::empty());
        }
        let mut lap_rows = [[0.0f32; 4]; CULL_LAPS];
        for (row, l) in lap_rows.iter_mut().zip(laps) {
            *row = [l[0], l[1], l[2], 0.0];
        }
        let params = CullParams {
            view_proj,
            laps: lap_rows,
            n_laps: laps.len() as u32,
            blocks,
            slot_cap: out.slot_cap,
            slots: out.slots,
            reach,
            margin: CULL_MARGIN,
            clock: draw.clock,
            grow: draw.grow_s,
            hidden_n: (hidden.len() / 3) as u32,
            list_cap: if self.force_overflow { 0 } else { self.list_cap.min(u64::from(u32::MAX)) as u32 },
            flat: u32::from(self.flat),
            glyph_mask: self.solid_glyphs,
            far_px: self.far.as_ref().filter(|_| !self.legacy_bindings).map_or(0.0, |f| f.px),
            far_band: self.far.as_ref().map_or(0.0, |f| f.band),
            far_height: self.far.as_ref().map_or(0.0, |f| f.height),
            bend: self.bend,
            ring: self.ring,
            depth: self.depth.as_ref().map_or([0.0; 4], |d| d.params),
            draw_flags: u32::from(self.compact_faces) | (u32::from(self.order_chunks) << 1) | (u32::from(self.omit_coincident) << 2) | (u32::from(self.indexed) << 3),
        };
        if hidden.len() as u64 > self.hidden_cap {
            self.groups = None;
            self.hidden_cap = (hidden.len() as u64).next_power_of_two();
            self.hidden = storage(gpu, "life cull hidden slots", self.hidden_cap * 4, wgpu::BufferUsages::empty());
        }
        let scan = ScanParams { n, blocks: n.div_ceil(SCAN_BLOCK), _pad: [0; 2] };
        let mut staging = Staging::default();
        staging.put(bytemuck::bytes_of(&params), &self.params);
        staging.put(bytemuck::bytes_of(&scan), &self.scan_params);
        // On overflow the vertex pass walks the live directory and consults this
        // sorted suffix (and NEAREST-COPY its copies' x and z after it, [`hidden_words`])
        // before drawing a cell which the fine pass already owns.
        let hidden_end = self.list.size() - 4;
        staging.put_at(bytemuck::bytes_of(&params.hidden_n), &self.list, hidden_end);
        // The cull and its overflow path read identical words. Give both copies the
        // same source. Fill one pooled source, then use at most one more for the tail
        // (a one-off as usual if the tail itself exceeds the pool's size limit).
        let bytes = bytemuck::cast_slice(&hidden);
        let start = hidden_end - bytes.len() as u64;
        let room = super::STAGING_BYTES - staging.bytes.len();
        let (first, tail) = bytes.split_at(room.min(bytes.len()));
        staging.put_copies(first, &[(&self.list, start), (&self.hidden, 0)]);
        staging.record(gpu, encoder)?;
        if !tail.is_empty() {
            let offset = first.len() as u64;
            let mut extra = Staging::default();
            extra.put_copies(tail, &[(&self.list, start + offset), (&self.hidden, offset)]);
            extra.record(gpu, encoder)?;
        }
        let far_bricks = self.far.as_ref().map_or(&self.far_none, |f| &f.bricks);
        let front = [&out.cells, &draw.slots, &out.offsets, &out.keys, &out.prev_keys, &draw.params, &out.rows, &out.row_of, far_bricks];
        if self.groups.as_ref().is_none_or(|g| g.front.each_ref() != front) {
            let mut entries = vec![
                (0, &self.params),
                (1, &out.cells),
                (2, &draw.slots),
                (3, &out.offsets),
                (4, &self.counts),
                (7, &self.hidden),
            ];
            if !self.legacy_bindings { entries.push((8, &self.masks)); entries.push((14, far_bricks)); }
            let mut inputs = entries.to_vec();
            if !self.legacy_bindings { inputs.extend([(9, &out.keys), (10, &out.prev_keys),
                (11, &draw.params), (12, &out.rows), (13, &out.row_of),
                (15, self.depth.as_ref().map_or(&self.far_none, |d| &d.buffer))]); }
            let count = bind(gpu, &self.pipes.count, "life cull count", &inputs);
            let mut all = entries.to_vec();
            all.extend([(5, &self.list), (6, &self.args)]);
            let write = bind(gpu, &self.pipes.write, "life cull write", &all);
            let order = bind(gpu, &self.pipes.order, "order plant chunks", &[(0, &self.params), (4, &self.counts)]);
            let scans = self.pipes.scan.each_ref().map(|p| {
                bind(gpu, p, "life cull scan", &[(0, &self.scan_params), (1, &self.counts), (2, &self.sums)])
            });
            self.groups = Some(CullGroups { front: front.map(Clone::clone), count, write, order, scans });
        }
        let groups = self.groups.as_ref().unwrap();
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("life cull"), timestamp_writes: None });
        if let Some(d) = &self.depth {
            pass.set_pipeline(&self.pipes.depth_tiles);
            pass.set_bind_group(0, &d.group, &[]);
            pass.dispatch_workgroups(d.dims[0].div_ceil(8), d.dims[1], 1);
        }
        pass.set_pipeline(&self.pipes.count);
        pass.set_bind_group(0, &groups.count, &[]);
        pass.dispatch_workgroups(blocks, 1, 1);
        pass.set_pipeline(&self.pipes.scan[0]);
        pass.set_bind_group(0, &groups.scans[0], &[]);
        pass.dispatch_workgroups(scan.blocks.max(1), 1, 1);
        pass.set_pipeline(&self.pipes.scan[1]);
        pass.set_bind_group(0, &groups.scans[1], &[]);
        pass.dispatch_workgroups(1, 1, 1);
        pass.set_pipeline(&self.pipes.scan[2]);
        pass.set_bind_group(0, &groups.scans[2], &[]);
        pass.dispatch_workgroups(scan.blocks.max(1), 1, 1);
        if self.order_chunks {
            pass.set_pipeline(&self.pipes.order);
            pass.set_bind_group(0, &groups.order, &[]);
            pass.dispatch_workgroups(blocks.div_ceil(16 * 32), laps.len() as u32, 1);
        }
        pass.set_pipeline(&self.pipes.write);
        pass.set_bind_group(0, &groups.write, &[]);
        pass.dispatch_workgroups(blocks, 1, 1);
        drop(pass);
        if let Some(m) = meter { m.finish(gpu,encoder,laps.len()); }
        Ok(Some(Culled {
            list: self.list.clone(), args: self.args.clone(), laps: laps.len(),
            quads: if self.indexed { self.quads.clone() } else { None },
        }))
    }
}

#[cfg(test)]
mod hidden_tests {
    use super::HiddenPlant;

    /// A full fine pass can need two pooled sources. After warm-up a change on
    /// either side of the split must reach both the cull and the overflow list.
    #[test]
    fn large_hidden_uploads_reuse_sources_and_fill_both_lists() {
        use super::{Gpu, LifeCull, hidden_words};
        use super::super::{LifeFeed, LifeWind, read_words, stall_tests};

        let gpu = match Gpu::open() {
            Ok(gpu) => gpu,
            Err(e) => {
                println!("skipped: no GPU device ({e:#})");
                return;
            }
        };
        let (lib, shape) = stall_tests::lib();
        let mut feed = LifeFeed::new(&gpu, (64, 32, 64), true, &lib).unwrap();
        feed.upsert(&[stall_tests::stand(0, shape, 4, 4)]);
        let mut enc = gpu.encoder("hidden upload fixture");
        feed.record_expand(&gpu, &mut enc, None).unwrap();
        let wind = LifeWind { breeze: Default::default(), seconds: 0.0, rain: [0.0; 3] };
        let draw = feed.record_draw(&gpu, &mut enc, 0.0, &wind, &[1.0; 20]).unwrap();
        gpu.queue.submit([enc.finish()]);
        let mut cull = LifeCull::new(&gpu);
        cull.set_ring(64.0, 64.0);
        let view = std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1.0 } else { 0.0 }));
        for (frame, n) in [12_288u32, 10_578, 12_288, 0].into_iter().enumerate() {
            let hidden: Vec<_> = (0..n).map(|slot| HiddenPlant {
                slot, at: Some([slot as f32, frame as f32 - slot as f32]),
            }).collect();
            let mut enc = gpu.encoder("hidden upload");
            let before = gpu.creation_counts().buffers;
            let waits = gpu.waits();
            cull.record(&gpu, &mut enc, &draw, view, &[[0.0; 3]], 0.0, &hidden).unwrap().unwrap();
            assert_eq!(gpu.waits(), waits);
            if frame > 0 {
                assert_eq!(gpu.creation_counts().buffers, before, "warm cull with {n} hidden plants");
            }
            gpu.queue.submit([enc.finish()]);
            let mut expected = hidden_words(&hidden);
            let words = read_words(&gpu, &cull.hidden, expected.len() as u64 * 4).unwrap();
            assert_eq!(words, expected, "cull input");
            expected.push(n);
            let list = read_words(&gpu, &cull.list, cull.list.size()).unwrap();
            assert_eq!(&list[list.len() - expected.len()..], expected, "overflow suffix");
        }
        assert!(gpu.take_errors().is_empty());
    }

    /// NEAREST-COPY: a plant drawn fine on one copy has each of its cells left out on exactly
    /// one lap, the one that draws it within half a map of the fine copy's anchor (a crown
    /// across the seam: its cells stored on the far side are left out on the lap before), and
    /// [`HiddenPlant::lap_of`] names that lap; a plant drawn fine everywhere, on every lap; on a
    /// torus z picks the lap too.
    #[test]
    fn a_hidden_plants_cells_are_left_out_on_its_fine_copys_lap_alone() {
        let ring = [64.0, 0.0];
        // Rooted at x 1, drawn fine on lap 1 (anchor 65.5): its crown spans x -3 ..= 5, stored
        // as 61..=63 and 0..=5.
        let h = HiddenPlant { slot: 7, at: Some([65.5, 20.5]) };
        let laps_hiding = |h: &HiddenPlant, cell: [u32; 2], ring: [f32; 2]| -> Vec<(i32, i32)> {
            let zs: Vec<i32> = if ring[1] > 0.0 { (-2..=2).collect() } else { vec![0] };
            (-2..=2).flat_map(|x| zs.iter().map(move |&z| (x, z)))
                .filter(|&(x, z)| h.hides(cell, [x as f32 * ring[0], z as f32 * ring[1]], ring))
                .collect()
        };
        for x in [0u32, 1, 5] {
            assert_eq!(laps_hiding(&h, [x, 20], ring), [(1, 0)], "cell {x}: on the fine copy's lap alone");
            assert_eq!(h.lap_of([x, 20], ring), Some((1, 0)));
        }
        for x in [61u32, 63] {
            assert_eq!(laps_hiding(&h, [x, 20], ring), [(0, 0)], "cell {x}: across the seam, on the lap before");
            assert_eq!(h.lap_of([x, 20], ring), Some((0, 0)));
        }
        // Every cell of the ring is left out on exactly one lap, the one `lap_of` names.
        for x in 0..64u32 {
            let laps = laps_hiding(&h, [x, 20], ring);
            assert_eq!(laps.len(), 1, "cell {x}: {laps:?}");
            assert_eq!(h.lap_of([x, 20], ring), Some(laps[0]));
        }
        let all = HiddenPlant::everywhere(7);
        assert!((-2..=2).all(|l| all.hides([3, 20], [l as f32 * 64.0, 0.0], ring)), "drawn fine everywhere: every lap");
        assert_eq!(all.lap_of([3, 20], ring), None);
        // A torus 64 by 32: the fine copy on lap (1, -1) (anchor z 20.5 - 32).
        let torus = [64.0, 32.0];
        let h = HiddenPlant { slot: 7, at: Some([65.5, -11.5]) };
        for z in [15u32, 20, 25] {
            assert_eq!(laps_hiding(&h, [2, z], torus), [(1, -1)], "z {z}");
            assert_eq!(h.lap_of([2, z], torus), Some((1, -1)));
        }
    }
}

#[cfg(test)]
mod indexed_tests {
    use super::quad_indices;

    #[test]
    fn indexed_triangles_keep_face_order_winding_and_uv() {
        let uv = [(0, 0), (1, 0), (1, 1), (0, 0), (1, 1), (0, 1)];
        for (vertex, index) in quad_indices().into_iter().enumerate() {
            let corner = usize::from(index);
            assert_eq!(corner / 6, vertex / 6);
            assert_eq!(uv[corner % 6], uv[vertex % 6]);
        }
        for face in quad_indices().chunks_exact(6) {
            let unique: std::collections::BTreeSet<_> = face.iter().collect();
            assert_eq!(unique.len(), 4);
        }
    }
}

#[test]
fn the_life_feed_plant_cull_matches_the_depth_tile_shader() {
    // A partial tile at either screen edge must have storage and a workgroup.
    assert_eq!(depth_tiles((1, 1)), [1, 1]);
    assert_eq!(depth_tiles((8 * TILE + 1, TILE + 1)), [9, 2]);
    let module = naga::front::wgsl::parse_str(&cull_source()).unwrap();
    let tile = module.constants.iter().find(|(_, c)| c.name.as_deref() == Some("TILE")).unwrap().1;
    assert!(matches!(module.global_expressions[tile.init], naga::Expression::Literal(naga::Literal::U32(TILE))));
    let reduce = module.entry_points.iter().find(|p| p.name == "depth_tiles").unwrap();
    assert_eq!(reduce.workgroup_size, [8 * TILE, 1, 1]);
    let params = module.types.iter().find(|(_, t)| t.name.as_deref() == Some("CullParams")).unwrap().1;
    let naga::TypeInner::Struct { span, members } = &params.inner else { panic!("uniform block") };
    assert_eq!(*span as usize, std::mem::size_of::<CullParams>());
    assert_eq!(members.last().unwrap().offset as usize, std::mem::offset_of!(CullParams, depth));
}
