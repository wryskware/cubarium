//! SKY-CUT (RENDER-ARCH §1.2, 2026-10-20): the slicer's sky fan, out of the frame.
//!
//! Under a slicer cut, `rcSky` adds back the share of the staged sky plane's 17-ray fan that
//! only terrain above the cut blocked (`rcSkyCut`, RC-FIX). That share depends on the open
//! cell, the cut's level and the terrain alone, so it is cast once per cell into an f32 a
//! cell (`shaders/rcore_skycut.wgsl`) and read there: the same f32 the per-pixel
//! fan gives, so the same picture. It is rebuilt when the level, the brick skipping
//! or the terrain changes ([`SkyCut::invalidate`], called from the core's brick patch); with
//! no cut nothing reads it and nothing is built.
//!
//! DIG-PATH (Astra's review R2, 2026-10-20): a terrain edit the core is told the cells of
//! ([`SkyCut::invalidate_cells`]) rebuilds only the cells whose fan it can reach — the cone under
//! each changed box, [`reach`] cells out per row below it, boxed in bands of [`BAND`] rows, cones
//! apart kept apart ([`partial_regions`]) — not every cell under the cut; a change that is not
//! terrain (water, life) rebuilds nothing. A terrain change of unknown extent still rebuilds
//! everything. [`reach`] is this module's own conservative reach, measured in the renderer's
//! frame (the lowest 30° fan rays from the middle of the open cell's floor, plus the half cell
//! to its edge, rounded up), not `cubarium_voxel::edit_log::sky_reach` (a face's sky
//! visibility, measured from the face's top, one row higher); it is at least as wide at every
//! height.
//!
//! It holds every cell under the cut, whatever its sky plane: the plane is read at draw time,
//! so a new plane needs no rebuild. An f32 rather than a byte keeps it exact (4 bytes a cell:
//! 31.5 MB on the wide world, 134 MB, the portable binding limit, at 512x128x512). It is a
//! storage buffer, not an image: the core's passes already use the device's 21 sampled
//! images a stage.
//!
//! [`SkyCut`] is a cheap clone of shared handles, so a second primary drawing the same
//! world (the mesh path) reads and keeps current the same cells.
//!
//! SKYCUT-BOUND (2026-10-21): no frame casts more than `[light] sky_cut_cell_steps` loop steps
//! of fan ([`cell_costs`], [`plan_frames`]); a longer rebuild is cast over several frames into
//! a second buffer while the old cells and their cut keep being drawn, and swapped in whole
//! ([`SkyCut::ensure`] hands back the level a frame draws).
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use anyhow::ensure;

use super::super::Gpu;

pub(super) const SKYCUT: &str = include_str!("../../../shaders/rcore_skycut.wgsl");

/// The binding `rcore.wgsl` reads the cells at, in every pass's group 1.
pub const BINDING: u32 = 9;

/// The rebuild kernel and its group-1 layout (bricks, the cells, the parameters).
#[derive(Clone)]
pub struct SkyCutPipelines {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl SkyCutPipelines {
    pub(super) fn build(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, core_source: &str, constants: &[(&str, f64)]) -> anyhow::Result<Self> {
        let source = format!("{core_source}\n{}", super::strip_imports(SKYCUT));
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("core sky cut"),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        });
        let cs = wgpu::ShaderStages::COMPUTE;
        let layout = super::layout(gpu, "core sky cut", &[
            super::entry(1, super::uint3d(), cs),
            super::entry(2, super::uint3d(), cs),
            super::entry(24, super::storage_buffer(false), cs),
            super::entry(25, super::uniform(true), cs),
        ]);
        let pipeline = super::compute(gpu, "core sky cut", &module, "skyCutBuild", &[Some(world_layout), Some(&layout)], constants);
        Ok(Self { pipeline, layout })
    }
}

/// The group-1 layout entry for the cells, in `stages`.
pub fn layout_entry(stages: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    super::entry(BINDING, super::storage_buffer(true), stages)
}

/// A box of cells, `x` round the ring (`x.end` may pass the width and wraps), `y` up, `z`
/// across the strip: where the terrain changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellBox {
    pub x: std::ops::Range<u32>,
    pub y: std::ops::Range<u32>,
    pub z: std::ops::Range<u32>,
}

/// Rows per band of a partial rebuild: each band's box takes the reach of its lowest row.
pub const BAND: u32 = 16;

/// How far, in cells, a change `dy` rows above a cell can sit sideways and still meet one
/// of the cell's fan rays (`rcSkyRay`): the lowest rays climb at 30° from the middle of the
/// cell's floor, so a sample in the change's row (below `dy + 1` up) is at most
/// `(dy + 1) · cot 30°` out, plus the half cell to the cell's edge, rounded up.
pub fn reach(dy: u32) -> u32 {
    ((f64::from(dy) + 1.0) * 3f64.sqrt() + 0.5).ceil() as u32
}

/// The boxes (origin, count) a rebuild after `stale` casts under a cut at `top` in a `world`
/// (`(w, h, d)`): per band of [`BAND`] rows under the highest changed row, each box's cone (its
/// reach at the band's lowest row); cones that overlap or touch (round the ring too) are merged
/// into their bounding box, and cones apart stay apart (two digs far round the ring recast
/// their own cones, not the stretch between them); each split where it wraps the ring. Empty
/// when nothing needs casting.
pub fn partial_regions(stale: &[CellBox], world: (u32, u32, u32), top: u32) -> Vec<([u32; 3], [u32; 3])> {
    let (w, _, d) = world;
    let (wi, di) = (i64::from(w), i64::from(d));
    let mut out = Vec::new();
    let Some(ytop) = stale.iter().map(|b| b.y.end).max() else { return out };
    let ytop = ytop.min(top);
    let mut yb = 0;
    while yb < ytop {
        let ye = (yb + BAND).min(ytop);
        // Each box's cone over this band: x as (start in 0..w, length ≤ w), z clipped, the
        // band's rows up to the box's top.
        let mut cones: Vec<Cone> = Vec::new();
        for b in stale.iter().filter(|b| b.y.start < b.y.end && b.y.end > yb && b.x.start < b.x.end && b.z.start < b.z.end) {
            let r = i64::from(reach(b.y.end - 1 - yb.min(b.y.end - 1)));
            let (x0, x1) = (i64::from(b.x.start) - r, i64::from(b.x.end) + r);
            let (z0, z1) = ((i64::from(b.z.start) - r).max(0), (i64::from(b.z.end) + r).min(di));
            if z0 < z1 {
                cones.push(Cone::new(x0, x1 - x0, z0, z1, ye.min(b.y.end), wi));
            }
        }
        // Merge every pair that overlaps or touches until none does (a merge can grow a box
        // into a third).
        let mut merged = true;
        while merged {
            merged = false;
            'pairs: for i in 0..cones.len() {
                for j in i + 1..cones.len() {
                    if let Some(m) = cones[i].merge(&cones[j], wi) {
                        cones[i] = m;
                        cones.swap_remove(j);
                        merged = true;
                        break 'pairs;
                    }
                }
            }
        }
        for c in cones.iter().filter(|c| yb < c.y1) {
            let (y, ny) = (yb, c.y1 - yb);
            let (z, nz) = (c.z0 as u32, (c.z1 - c.z0) as u32);
            if c.x + c.len <= wi {
                out.push(([c.x as u32, y, z], [c.len as u32, ny, nz]));
            } else {
                out.push(([c.x as u32, y, z], [(wi - c.x) as u32, ny, nz]));
                out.push(([0, y, z], [(c.x + c.len - wi) as u32, ny, nz]));
            }
        }
        yb = ye;
    }
    out
}

/// One cone's box in a band of [`partial_regions`]: `x` its start round the ring (`0..w`),
/// `len` its cells round (at most `w`), `z0..z1`, and the band's rows up to `y1`.
#[derive(Clone, Copy, Debug)]
struct Cone {
    x: i64,
    len: i64,
    z0: i64,
    z1: i64,
    y1: u32,
}

impl Cone {
    fn new(x0: i64, len: i64, z0: i64, z1: i64, y1: u32, w: i64) -> Self {
        if len >= w { Cone { x: 0, len: w, z0, z1, y1 } } else { Cone { x: x0.rem_euclid(w), len, z0, z1, y1 } }
    }

    /// The bounding box of `self` and `o` when they overlap or touch (in z, and in x round a
    /// ring `w` round; every cone of a band starts at its lowest row, so they always meet in
    /// y), else `None`.
    fn merge(&self, o: &Cone, w: i64) -> Option<Cone> {
        if o.z0 > self.z1 || self.z0 > o.z1 {
            return None;
        }
        let (z0, z1, y1) = (self.z0.min(o.z0), self.z1.max(o.z1), self.y1.max(o.y1));
        if self.len >= w || o.len >= w {
            return Some(Cone { x: 0, len: w, z0, z1, y1 });
        }
        // The copy of `o` a lap either way that touches `self`, if any; the shortest union.
        (-1..=1)
            .map(|k| o.x + k * w)
            .filter(|&ox| ox <= self.x + self.len && self.x <= ox + o.len)
            .map(|ox| {
                let x0 = self.x.min(ox);
                (x0, (self.x + self.len).max(ox + o.len) - x0)
            })
            .min_by_key(|&(_, len)| len)
            .map(|(x0, len)| Cone::new(x0, len, z0, z1, y1, w))
    }
}

/// `MAX_STEPS` in `rcore.wgsl`: the most samples one ray of the fan takes (`rcSkyRay`).
pub const MAX_STEPS: u32 = 1024;

/// `[light] sky_cut_cell_steps` by default: the most loop steps of the fan ([`cell_costs`]) one
/// frame's share of a rebuild may take ([`plan_frames`]). An `rcSkyRay` step is a brick test or
/// two (texture loads), a skip's ray-box exit or a solid load: about 80 lane instructions, so a
/// 5080 (84 SMs at ~2.6 GHz, a third of peak) takes about 10⁸ steps a millisecond and a 28-SM
/// card about 3·10⁷: 2³⁰ steps is at most ~10 ms on the 5080 (~40 ms on the smaller card),
/// and real fans stop far sooner (a ray ends at its first solid; empty bricks are jumped).
pub const CELL_STEPS_DEFAULT: u64 = 1 << 30;

/// The fan `rcSkyCut` casts: the zenith, then for each of eight azimuths (45° apart) the ray at
/// 60° and the ray at 30° up.
fn fan() -> [[f64; 3]; 17] {
    let (s, c) = (0.866_025_403_784_438_6, 0.5);
    let mut f = [[0.0, 1.0, 0.0]; 17];
    for a in 0..8 {
        let phi = f64::from(a) * std::f64::consts::FRAC_PI_4;
        let (hx, hz) = (phi.cos(), phi.sin());
        f[1 + 2 * a as usize] = [c * hx, s, c * hz];
        f[2 + 2 * a as usize] = [s * hx, c, s * hz];
    }
    f
}

/// **The most loop steps `skyCutBuild` can take for a cell of each row**, row `z · h + y` of a
/// `world` (`(w, h, d)`; a row's `w` cells cost the same): 1, and for each of the fan's 17 rays
/// the `k` (quarter steps along the ray, at least one a loop step) at which its sample leaves
/// through the world's top or its depth, plus one for the f32 arithmetic, at most
/// [`MAX_STEPS`]. A solid, or an empty brick jumped, ends a ray or its loop sooner, never later:
/// an upper bound on every terrain and cut.
pub fn cell_costs(world: (u32, u32, u32)) -> Vec<u32> {
    let (_, h, d) = world;
    let fan = fan();
    let mut out = Vec::with_capacity(h as usize * d as usize);
    for z in 0..d {
        for y in 0..h {
            let mut cost = 1u32;
            for r in &fan {
                // The sample `p + r · k/4` from the floor's middle `(y, z + 0.5)`.
                let mut k = 4.0 * f64::from(h - y) / r[1];
                if r[2] > 1e-9 {
                    k = k.min(4.0 * (f64::from(d) - (f64::from(z) + 0.5)) / r[2]);
                } else if r[2] < -1e-9 {
                    k = k.min(4.0 * (f64::from(z) + 0.5) / -r[2]);
                }
                cost += (k.ceil() as u32 + 1).clamp(1, MAX_STEPS);
            }
            out.push(cost);
        }
    }
    out
}

/// A box of cells one dispatch fills: origin and count, `(x, y, z)`.
pub type Region = ([u32; 3], [u32; 3]);

/// **A rebuild of `regions` cut into frames of at most `budget` loop steps** (`cost(y, z)`: a
/// cell's at most, [`cell_costs`]): each frame the boxes it dispatches, in order, every cell of
/// every region in exactly one box. A frame takes whole z slabs of a region while they fit, then
/// whole rows of the next slab, then a run of the next row's cells, and closes only when the
/// next cell would break the budget, so each frame is as full as the budget lets it be. A cell
/// that costs more than the budget on its own is a frame of its own.
pub fn plan_frames(regions: &[Region], cost: impl Fn(u32, u32) -> u64, budget: u64) -> Vec<Vec<Region>> {
    let budget = budget.max(1);
    let mut frames = Vec::new();
    let mut frame: Vec<Region> = Vec::new();
    let mut left = budget;
    for &(o, c) in regions.iter().filter(|(_, c)| c.iter().all(|&n| n > 0)) {
        let [x0, y0, z0] = o;
        let (x1, y1, z1) = (x0 + c[0], y0 + c[1], z0 + c[2]);
        let row = |y: u32, z: u32| cost(y, z) * u64::from(c[0]);
        let slab = |z: u32| (y0..y1).map(|y| row(y, z)).sum::<u64>();
        let (mut x, mut y, mut z) = (x0, y0, z0);
        while z < z1 {
            if x == x0 && y == y0 {
                let (mut n, mut spent) = (0, 0);
                while z + n < z1 {
                    let s = slab(z + n);
                    if spent + s > left {
                        break;
                    }
                    spent += s;
                    n += 1;
                }
                if n > 0 {
                    frame.push(([x0, y0, z], [c[0], c[1], n]));
                    left -= spent;
                    z += n;
                    continue;
                }
            }
            if x == x0 {
                let (mut m, mut spent) = (0, 0);
                while y + m < y1 {
                    let r = row(y + m, z);
                    if spent + r > left {
                        break;
                    }
                    spent += r;
                    m += 1;
                }
                if m > 0 {
                    frame.push(([x0, y, z], [c[0], m, 1]));
                    left -= spent;
                    y += m;
                    if y == y1 {
                        (y, z) = (y0, z + 1);
                    }
                    continue;
                }
            }
            let cell = cost(y, z).max(1);
            let mut n = u64::from(x1 - x).min(left / cell) as u32;
            if n == 0 && frame.is_empty() {
                n = 1;
            }
            if n > 0 {
                frame.push(([x, y, z], [n, 1, 1]));
                left = left.saturating_sub(u64::from(n) * cell);
                x += n;
                if x == x1 {
                    x = x0;
                    y += 1;
                    if y == y1 {
                        (y, z) = (y0, z + 1);
                    }
                }
                continue;
            }
            frames.push(std::mem::take(&mut frame));
            left = budget;
        }
    }
    if !frame.is_empty() {
        frames.push(frame);
    }
    frames
}

/// The slicer level a frame draws: the highest visible level for a visible top `top` in a world
/// `h` tall (`camera::visible_top`'s inverse), `None` uncut.
pub fn slice_for(top: u32, h: u32) -> Option<i32> {
    (top < h).then(|| top.max(1) as i32 - 1)
}

/// The slicer's sky fan per cell, shared by every primary drawing one world.
///
/// **SKYCUT-BOUND (2026-10-21)**: a rebuild is cut by what it can cost ([`plan_frames`], at most
/// `[light] sky_cut_cell_steps` loop steps a frame), not cast whole inside one frame's
/// submission: the 17 rays of up to [`MAX_STEPS`] steps a cell held the GPU, at 512x128x512, for
/// up to ~6·10¹¹ steps in one submission (the 10-21 freeze began with a submission the GPU
/// could not preempt). A rebuild that fits one frame is cast into the cells in that frame, as
/// before. A longer one is cast into a second buffer of the same size (made on the first such
/// rebuild; a partial one starts from a copy of the cells) over as many frames as it takes,
/// while the cells, and the cut they were cast for, keep being drawn: [`SkyCut::ensure`] hands
/// back the level the frame draws, the old one until the new cells are whole. The frame that
/// casts the last share copies them over the cells and draws the new level: the same picture,
/// in the same frame, that a slicer step drew before, only that step's frame comes later.
#[derive(Clone)]
pub struct SkyCut {
    cells: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    bricks: (wgpu::TextureView, wgpu::TextureView),
    world: (u32, u32, u32),
    /// [`cell_costs`] of this world.
    costs: Arc<Vec<u32>>,
    state: Arc<Mutex<State>>,
}

/// What the cells were last built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    top: u32,
    skip: bool,
    per_pixel: bool,
}

/// A rebuild under way: its frames ([`plan_frames`]) and the next one to cast.
struct Job {
    key: Key,
    frames: Vec<Vec<Region>>,
    next: usize,
    partial: bool,
    cells: u64,
}

struct State {
    /// What the cells hold, and the cut drawn: `None` before the first build.
    front: Option<Key>,
    /// The terrain changed somewhere unknown since the cells were cast: they are drawn until
    /// a whole rebuild replaces them.
    dirty: bool,
    /// Terrain boxes changed since the cells (or the rebuild under way) were cast (`x`
    /// unwrapped, may pass the width): the next rebuild recasts only the cells they can reach.
    stale: Vec<CellBox>,
    job: Option<Job>,
    /// The second buffer a rebuild of more than one frame is cast into, and its group.
    back: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    /// The cells' group, and the parameter slots both groups read (`slots` of them).
    group: wgpu::BindGroup,
    params: wgpu::Buffer,
    slots: usize,
    cell_steps: u64,
    per_pixel: bool,
    timing: super::super::timing::Timing,
    pending: bool,
    last_ms: Option<f64>,
    rebuilds: u64,
    /// Cells the last rebuild cast (counted per dispatch box, so a box's overlap with
    /// another counts twice), how many rebuilds were partial, and how many frames the last
    /// rebuild took.
    last_cells: u64,
    partial: u64,
    last_frames: u64,
}

const PARAM_BYTES: u64 = 48;
/// One dispatch's parameters a slot apart (the uniform offset alignment).
const PARAM_STRIDE: u64 = 256;

impl SkyCut {
    pub(super) fn new(gpu: &Gpu, pipes: &SkyCutPipelines, world: (u32, u32, u32), bricks: (&wgpu::TextureView, &wgpu::TextureView)) -> anyhow::Result<Self> {
        let bytes = Self::bytes(world);
        ensure!(
            bytes <= u64::from(gpu.device.limits().max_storage_buffer_binding_size),
            "the slicer's sky fan per cell takes {bytes} bytes, over the device's storage binding limit"
        );
        let cells = Self::cell_buffer(gpu, world, "core sky cut cells");
        let slots = 2 * world.1.div_ceil(BAND).max(1) as usize;
        let params = Self::param_buffer(gpu, slots);
        let bricks = (bricks.0.clone(), bricks.1.clone());
        let group = Self::group_for(gpu, &pipes.layout, &bricks, &cells, &params);
        Ok(Self {
            cells,
            pipeline: pipes.pipeline.clone(),
            layout: pipes.layout.clone(),
            bricks,
            world,
            costs: Arc::new(cell_costs(world)),
            state: Arc::new(Mutex::new(State {
                front: None,
                dirty: false,
                stale: Vec::new(),
                job: None,
                back: None,
                group,
                params,
                slots,
                cell_steps: CELL_STEPS_DEFAULT,
                per_pixel: false,
                timing: Default::default(),
                pending: false,
                last_ms: None,
                rebuilds: 0,
                last_cells: 0,
                partial: 0,
                last_frames: 0,
            })),
        })
    }

    fn bytes(world: (u32, u32, u32)) -> u64 {
        4 * u64::from(world.0) * u64::from(world.1) * u64::from(world.2)
    }

    fn cell_buffer(gpu: &Gpu, world: (u32, u32, u32), label: &str) -> wgpu::Buffer {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: Self::bytes(world),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn param_buffer(gpu: &Gpu, slots: usize) -> wgpu::Buffer {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core sky cut"),
            size: PARAM_STRIDE * slots as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn group_for(gpu: &Gpu, layout: &wgpu::BindGroupLayout, bricks: &(wgpu::TextureView, wgpu::TextureView), out: &wgpu::Buffer, params: &wgpu::Buffer) -> wgpu::BindGroup {
        super::group(gpu, "core sky cut", layout, &[
            (1, wgpu::BindingResource::TextureView(&bricks.0)),
            (2, wgpu::BindingResource::TextureView(&bricks.1)),
            (24, out.as_entire_binding()),
            (25, wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: params, offset: 0, size: wgpu::BufferSize::new(PARAM_BYTES) })),
        ])
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The cells, for binding [`BINDING`] of a pass's group 1.
    pub fn binding(&self) -> wgpu::BindingResource<'_> {
        self.cells.as_entire_binding()
    }

    /// The most loop steps one frame's share of a rebuild may take (`[light]
    /// sky_cut_cell_steps`, at least 1; [`plan_frames`]). A rebuild under way keeps its plan.
    pub fn set_cell_steps(&self, steps: u64) {
        self.state().cell_steps = steps.max(1);
    }

    pub fn cell_steps(&self) -> u64 {
        self.state().cell_steps
    }

    /// The terrain changed (somewhere unknown): the cells, still drawn, are rebuilt whole, and
    /// a rebuild under way starts again.
    pub fn invalidate(&self) {
        let mut s = self.state();
        s.dirty = true;
        s.job = None;
        s.stale.clear();
    }

    /// The terrain changed in `boxes` alone: the next rebuild recasts only the cells whose fan
    /// they can reach ([`partial_regions`]); one under way finishes first. Nothing to do before
    /// the first build.
    pub fn invalidate_cells(&self, boxes: &[CellBox]) {
        let mut s = self.state();
        if s.front.is_some() || s.job.is_some() {
            s.stale.extend_from_slice(boxes);
        }
    }

    /// Cells the last rebuild cast, and how many rebuilds so far were partial.
    pub fn last_rebuild_cells(&self) -> (u64, u64) {
        let s = self.state();
        (s.last_cells, s.partial)
    }

    /// How many frames the last rebuild took, and whether one is under way.
    pub fn last_rebuild_frames(&self) -> (u64, bool) {
        let s = self.state();
        (s.last_frames, s.job.is_some())
    }

    /// Cast the fan per shaded texel instead (the reference the cells are checked against).
    pub fn set_per_pixel(&self, on: bool) {
        self.state().per_pixel = on;
    }

    pub fn per_pixel(&self) -> bool {
        self.state().per_pixel
    }

    /// How many rebuilds have been completed.
    pub fn rebuilds(&self) -> u64 {
        self.state().rebuilds
    }

    /// The last rebuild frame's GPU time, ms, once a wait has seen it through.
    pub fn last_rebuild_ms(&self, gpu: &Gpu) -> Option<f64> {
        let mut s = self.state();
        Self::retire(&mut s, gpu);
        s.last_ms
    }

    fn retire(s: &mut State, gpu: &Gpu) {
        if !s.pending {
            return;
        }
        s.timing.retire();
        if let Some(t) = s.timing.stamps() {
            s.pending = false;
            s.last_ms = Some(t[1].wrapping_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6);
        }
    }

    /// Keep the cells current for a cut at `top` (`CoreView::visible_top`) with brick skipping
    /// `skip`, recording this frame's share of any rebuild into `encoder` ahead of the frame's
    /// passes, and hand back the visible top the frame draws: `top` once its cells are whole
    /// (at once when the rebuild fits a frame), the cut the cells hold until then (the world's
    /// height before any was built). Uncut (`top` at the world's height) nothing reads them:
    /// nothing to do, and a rebuild under way is dropped.
    pub fn ensure(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, world: &wgpu::BindGroup, top: u32, skip: bool) -> u32 {
        let (w, h, d) = self.world;
        let top = top.clamp(1, h);
        let mut s = self.state();
        if top >= h {
            s.job = None;
            return h;
        }
        let key = Key { top, skip, per_pixel: s.per_pixel };
        if s.job.as_ref().is_some_and(|j| j.key != key) {
            s.job = None;
        }
        if s.job.is_none() {
            let (regions, partial) = if s.front == Some(key) && !s.dirty {
                if s.stale.is_empty() {
                    return top;
                }
                let r = partial_regions(&s.stale, self.world, top);
                s.stale.clear();
                if r.is_empty() {
                    return top;
                }
                (r, true)
            } else {
                s.stale.clear();
                s.dirty = false;
                (vec![([0, 0, 0], [w, top, d])], false)
            };
            let costs = &self.costs;
            let frames = if key.per_pixel {
                plan_frames(&regions, |_, _| 1, s.cell_steps)
            } else {
                plan_frames(&regions, |y, z| u64::from(costs[(z * h + y) as usize]), s.cell_steps)
            };
            let cells = regions.iter().map(|(_, c)| u64::from(c[0]) * u64::from(c[1]) * u64::from(c[2])).sum();
            s.job = Some(Job { key, frames, next: 0, partial, cells });
        }
        self.cast(gpu, encoder, world, &mut s);
        s.front.map_or(h, |k| k.top)
    }

    /// This frame's share of the rebuild under way: into the cells when the rebuild is a frame
    /// long, otherwise into the second buffer, copied over the cells by the last share.
    fn cast(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, world: &wgpu::BindGroup, s: &mut State) {
        let Some(job) = s.job.take() else { return };
        let Job { key, ref frames, next, partial, cells } = job;
        let whole = frames.len() <= 1;
        let boxes: &[Region] = frames.get(next).map_or(&[], |f| f.as_slice());
        if boxes.len() > s.slots {
            s.slots = boxes.len().next_power_of_two();
            s.params = Self::param_buffer(gpu, s.slots);
            s.group = Self::group_for(gpu, &self.layout, &self.bricks, &self.cells, &s.params);
            if let Some((back, group)) = &mut s.back {
                *group = Self::group_for(gpu, &self.layout, &self.bricks, back, &s.params);
            }
        }
        if !whole && s.back.is_none() {
            let back = Self::cell_buffer(gpu, self.world, "core sky cut cells (next)");
            let group = Self::group_for(gpu, &self.layout, &self.bricks, &back, &s.params);
            s.back = Some((back, group));
        }
        if !whole && next == 0 && partial {
            // A partial rebuild recasts its cones over the cells as they are.
            encoder.copy_buffer_to_buffer(&self.cells, 0, &s.back.as_ref().unwrap().0, 0, Self::bytes(self.world));
        }
        if s.pending {
            // The last share's stamps, if its frame is done; a frame still in flight drops them.
            Self::retire(s, gpu);
            s.pending = false;
        }
        let mut bytes = vec![0u8; PARAM_STRIDE as usize * boxes.len()];
        for (k, (o, c)) in boxes.iter().enumerate() {
            let words = [key.top, key.skip as u32, key.per_pixel as u32, 0, o[0], o[1], o[2], 0, c[0], c[1], c[2], 0];
            for (i, v) in words.iter().enumerate() {
                let at = k * PARAM_STRIDE as usize + 4 * i;
                bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        if !bytes.is_empty() {
            gpu.queue.write_buffer(&s.params, 0, &bytes);
        }
        let frame = s.timing.begin(gpu, 2);
        if let Some(f) = &frame {
            f.stamp(encoder, 0);
        }
        if !boxes.is_empty() {
            let group = if whole { &s.group } else { &s.back.as_ref().unwrap().1 };
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core sky cut"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, world, &[0]);
            for (k, (_, c)) in boxes.iter().enumerate() {
                pass.set_bind_group(1, group, &[(k as u64 * PARAM_STRIDE) as u32]);
                pass.dispatch_workgroups(c[0].div_ceil(4), c[1].div_ceil(4), c[2].div_ceil(4));
            }
        }
        let done = next + 1 >= frames.len();
        if done && !whole {
            encoder.copy_buffer_to_buffer(&s.back.as_ref().unwrap().0, 0, &self.cells, 0, Self::bytes(self.world));
        }
        match frame {
            Some(f) => {
                f.stamp(encoder, 1);
                s.timing.finish(encoder, f);
                s.pending = true;
            }
            None => s.timing.retire(),
        }
        if done {
            s.front = Some(key);
            s.rebuilds += 1;
            s.partial += u64::from(partial);
            s.last_cells = cells;
            s.last_frames = frames.len().max(1) as u64;
        } else {
            s.job = Some(Job { next: next + 1, ..job });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered(regions: &[([u32; 3], [u32; 3])], x: u32, y: u32, z: u32) -> bool {
        regions.iter().any(|(o, c)| (o[0]..o[0] + c[0]).contains(&x) && (o[1]..o[1] + c[1]).contains(&y) && (o[2]..o[2] + c[2]).contains(&z))
    }

    /// Every cell under a change within its fan's reach (wrapped round the ring, clipped in
    /// z and at the cut) is recast; nothing at or above the cut, and far less than the world.
    #[test]
    fn a_partial_rebuild_covers_the_cone_under_a_change_across_the_seam() {
        let world = (64, 40, 48);
        let change = CellBox { x: 62..64, y: 18..20, z: 3..5 };
        let top = 30;
        let regions = partial_regions(std::slice::from_ref(&change), world, top);
        for y in 0..world.1 {
            for z in 0..world.2 {
                for x in 0..world.0 {
                    // A 30° ray from the middle of this cell's floor reaches (dy + 1) · √3
                    // out below the top of the change's row: the cells it can sample there.
                    let dy = 19i64 - i64::from(y);
                    let r = ((dy.max(0) + 1) as f64 * 3f64.sqrt() + 0.5).floor() as i64;
                    let dx = (0..2).map(|k| ((i64::from(x) - (62 + k)).rem_euclid(64)).min((62 + k - i64::from(x)).rem_euclid(64))).min().unwrap();
                    let dz = (3..5).map(|zz: i64| (i64::from(z) - zz).abs()).min().unwrap();
                    if y <= 19 && y < top && dx <= r && dz <= r {
                        assert!(covered(&regions, x, y, z), "cell ({x}, {y}, {z}) under the change is not recast");
                    }
                    if y >= top || y > 19 {
                        assert!(!covered(&regions, x, y, z), "cell ({x}, {y}, {z}) above the change or the cut is recast");
                    }
                }
            }
        }
        let cast: u64 = regions.iter().map(|(_, c)| u64::from(c[0]) * u64::from(c[1]) * u64::from(c[2])).sum();
        assert!(cast < u64::from(world.0 * top * world.2), "the partial rebuild casts {cast} cells, the whole cut's worth");
        assert!(partial_regions(&[], world, top).is_empty(), "no change, nothing cast");
    }

    /// `rcSkyRay`'s loop replayed in f32 where it runs longest (no solid, no brick jumped: a
    /// quarter step a loop step): the loop steps of each ray from the floor's middle of a cell
    /// at `(y, z)`, plus one for the cell.
    fn replay(world: (u32, u32, u32), y: u32, z: u32) -> u64 {
        let (h, d) = (world.1 as f32, world.2 as f32);
        let p = [0.5f32, y as f32, z as f32 + 0.5];
        let mut dirs = vec![[0.0f32, 1.0, 0.0]];
        for a in 0..8 {
            let phi = a as f32 * 0.785_398_2;
            let (hx, hz) = (phi.cos(), phi.sin());
            dirs.push([0.5 * hx, 0.866_025_4, 0.5 * hz]);
            dirs.push([0.866_025_4 * hx, 0.5, 0.866_025_4 * hz]);
        }
        let mut n = 1;
        for r in dirs {
            let mut k = 1;
            for _ in 0..MAX_STEPS {
                n += 1;
                let t = 0.25 * k as f32;
                let (qy, qz) = (p[1] + r[1] * t, p[2] + r[2] * t);
                if qy >= h || qz < 0.0 || qz >= d {
                    break;
                }
                k += 1;
            }
        }
        n
    }

    /// The cost table bounds the kernel's longest loop at every cell, and is no looser than a
    /// step a ray; it is the shader's `MAX_STEPS`.
    #[test]
    fn cell_costs_bound_the_longest_fan() {
        let src = include_str!("../../../shaders/rcore.wgsl");
        assert!(src.contains(&format!("const MAX_STEPS = {MAX_STEPS};")), "MAX_STEPS is not the shader's");
        for world in [(8, 24, 40), (4, 160, 6), (3, 300, 12)] {
            let costs = cell_costs(world);
            assert_eq!(costs.len(), (world.1 * world.2) as usize);
            for z in 0..world.2 {
                for y in 0..world.1 {
                    let (got, run) = (u64::from(costs[(z * world.1 + y) as usize]), replay(world, y, z));
                    assert!(got >= run && got <= run + 2 * 17, "{world:?} ({y}, {z}): cost {got}, the loop runs {run}");
                }
            }
        }
    }

    fn cost_of(c: &[u32], h: u32) -> impl Fn(u32, u32) -> u64 + '_ {
        move |y, z| u64::from(c[(z * h + y) as usize])
    }

    /// Every cell of every region in exactly one box of one frame; each box inside its region;
    /// no frame over the budget (but a lone cell over it); each frame as full as it could be (its
    /// successor's first cell would have broken the budget).
    fn check(world: (u32, u32, u32), regions: &[Region], budget: u64) -> Vec<Vec<Region>> {
        let costs = cell_costs(world);
        let cost = cost_of(&costs, world.1);
        let frames = plan_frames(regions, &cost, budget);
        let (w, h, d) = world;
        let mut seen = vec![0u32; (w * h * d) as usize];
        let mut want = vec![0u32; (w * h * d) as usize];
        for (o, c) in regions {
            for z in o[2]..o[2] + c[2] {
                for y in o[1]..o[1] + c[1] {
                    for x in o[0]..o[0] + c[0] {
                        want[((z * h + y) * w + x) as usize] += 1;
                    }
                }
            }
        }
        let steps = |b: &Region| -> u64 { (b.0[2]..b.0[2] + b.1[2]).flat_map(|z| (b.0[1]..b.0[1] + b.1[1]).map(move |y| (y, z))).map(|(y, z)| cost(y, z) * u64::from(b.1[0])).sum() };
        for (k, f) in frames.iter().enumerate() {
            assert!(!f.is_empty(), "frame {k} is empty");
            let spent: u64 = f.iter().map(steps).sum();
            let lone = f.len() == 1 && f[0].1 == [1, 1, 1];
            assert!(spent <= budget || lone, "{world:?} frame {k}: {spent} steps over {budget}");
            if let Some(next) = frames.get(k + 1) {
                let first = next[0].0;
                assert!(spent + cost(first[1], first[2]) > budget, "{world:?} frame {k} stops short ({spent} of {budget})");
            }
            for b in f {
                assert!(
                    regions.iter().any(|(o, c)| (0..3).all(|i| b.0[i] >= o[i] && b.0[i] + b.1[i] <= o[i] + c[i])),
                    "{world:?} frame {k}: box {b:?} is outside every region"
                );
                for z in b.0[2]..b.0[2] + b.1[2] {
                    for y in b.0[1]..b.0[1] + b.1[1] {
                        for x in b.0[0]..b.0[0] + b.1[0] {
                            seen[((z * h + y) * w + x) as usize] += 1;
                        }
                    }
                }
            }
        }
        assert!(seen == want, "{world:?}, budget {budget}: some cell is cast other than once per region");
        frames
    }

    #[test]
    fn plan_frames_bounds_each_frame_and_casts_every_cell_once() {
        let world = (13, 20, 9);
        let whole = [([0, 0, 0], [13, 17, 9])];
        let costs = cell_costs(world);
        let total: u64 = (0..9).flat_map(|z| (0..17).map(move |y| (y, z))).map(|(y, z)| u64::from(costs[(z * 20 + y) as usize]) * 13).sum();
        // A budget over the whole rebuild: one frame, one box (today's dispatch).
        let one = check(world, &whole, total);
        assert_eq!(one, vec![whole.to_vec()], "a rebuild within the budget is one box in one frame");
        // Slabs, rows and runs of cells; the last frame partial; budgets under the dearest cell
        // (each such cell a frame of its own, cheaper ones still sharing) and under every cell.
        // A frame spends at most the budget or, alone, its one cell: never more than the larger
        // of the budget and the dearest cell.
        let dearest = (0..9).flat_map(|z| (0..17).map(move |y| (y, z))).map(|(y, z)| u64::from(costs[(z * 20 + y) as usize])).max().unwrap();
        for budget in [total - 1, total / 3, 20_000, 3_000, 700, 1] {
            let frames = check(world, &whole, budget);
            assert!(frames.len() as u64 >= total.div_ceil(budget.max(dearest)), "{budget}: {} frames", frames.len());
            assert!(frames.len() <= 13 * 17 * 9, "{budget}: {} frames, more than the cells", frames.len());
        }
        // A partial rebuild's boxes (one split across the seam), several to a frame.
        let parts = [([10, 0, 2], [3, 8, 4]), ([0, 0, 2], [4, 8, 4]), ([5, 8, 0], [6, 4, 9])];
        for budget in [u64::MAX, 50_000, 4_000, 1] {
            check(world, &parts, budget);
        }
        assert!(plan_frames(&[], |_, _| 1, 10).is_empty(), "nothing to cast, no frames");
        assert!(plan_frames(&[([0, 0, 0], [4, 0, 4])], |_, _| 1, 10).is_empty(), "an empty box casts nothing");
    }

    /// The level a frame draws is the slicer level whose visible top is the one asked.
    #[test]
    fn slice_for_inverts_the_visible_top() {
        let h = 24;
        for top in 1..=h {
            assert_eq!(super::super::camera::visible_top(slice_for(top, h), h), top as i32, "top {top}");
        }
        assert_eq!(slice_for(h, h), None);
    }
}
