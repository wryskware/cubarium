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

/// What the cells were last built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    top: u32,
    skip: bool,
    per_pixel: bool,
}

struct State {
    built: Option<Key>,
    /// Terrain boxes changed since `built` was cast (`x` unwrapped, may pass the width):
    /// the next cut frame recasts only the cells they can reach.
    stale: Vec<CellBox>,
    per_pixel: bool,
    timing: super::super::timing::Timing,
    pending: bool,
    last_ms: Option<f64>,
    rebuilds: u64,
    /// Cells the last rebuild cast (counted per dispatch box, so a box's overlap with
    /// another counts twice), and how many rebuilds were partial.
    last_cells: u64,
    partial: u64,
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

/// The slicer's sky fan per cell, shared by every primary drawing one world.
#[derive(Clone)]
pub struct SkyCut {
    cells: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    params: wgpu::Buffer,
    world: (u32, u32, u32),
    state: Arc<Mutex<State>>,
}

const PARAM_BYTES: u64 = 48;
/// One dispatch's parameters a slot apart (the uniform offset alignment).
const PARAM_STRIDE: u64 = 256;

impl SkyCut {
    pub(super) fn new(gpu: &Gpu, pipes: &SkyCutPipelines, world: (u32, u32, u32), bricks: (&wgpu::TextureView, &wgpu::TextureView)) -> anyhow::Result<Self> {
        let bytes = 4 * u64::from(world.0) * u64::from(world.1) * u64::from(world.2);
        ensure!(
            bytes <= u64::from(gpu.device.limits().max_storage_buffer_binding_size),
            "the slicer's sky fan per cell takes {bytes} bytes, over the device's storage binding limit"
        );
        let cells = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core sky cut cells"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let slots = Self::slots(world);
        let params = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core sky cut"),
            size: PARAM_STRIDE * slots as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = super::group(gpu, "core sky cut", &pipes.layout, &[
            (1, wgpu::BindingResource::TextureView(bricks.0)),
            (2, wgpu::BindingResource::TextureView(bricks.1)),
            (24, cells.as_entire_binding()),
            (25, wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &params, offset: 0, size: wgpu::BufferSize::new(PARAM_BYTES) })),
        ]);
        Ok(Self {
            cells,
            pipeline: pipes.pipeline.clone(),
            group,
            params,
            world,
            state: Arc::new(Mutex::new(State {
                built: None,
                stale: Vec::new(),
                per_pixel: false,
                timing: Default::default(),
                pending: false,
                last_ms: None,
                rebuilds: 0,
                last_cells: 0,
                partial: 0,
            })),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The cells, for binding [`BINDING`] of a pass's group 1.
    pub fn binding(&self) -> wgpu::BindingResource<'_> {
        self.cells.as_entire_binding()
    }

    /// The parameter slots a world needs: a partial rebuild's two boxes a band at most.
    fn slots(world: (u32, u32, u32)) -> usize {
        2 * world.1.div_ceil(BAND).max(1) as usize
    }

    /// The terrain changed (somewhere unknown): rebuild every cell before the next cut frame.
    pub fn invalidate(&self) {
        let mut s = self.state();
        s.built = None;
        s.stale.clear();
    }

    /// The terrain changed in `boxes` alone: the next cut frame recasts only the cells whose
    /// fan they can reach ([`partial_regions`]). Nothing to do before the first build.
    pub fn invalidate_cells(&self, boxes: &[CellBox]) {
        let mut s = self.state();
        if s.built.is_some() {
            s.stale.extend_from_slice(boxes);
        }
    }

    /// Cells the last rebuild cast, and how many rebuilds so far were partial.
    pub fn last_rebuild_cells(&self) -> (u64, u64) {
        let s = self.state();
        (s.last_cells, s.partial)
    }

    /// Cast the fan per shaded texel instead (the reference the cells are checked against).
    pub fn set_per_pixel(&self, on: bool) {
        self.state().per_pixel = on;
    }

    pub fn per_pixel(&self) -> bool {
        self.state().per_pixel
    }

    /// How many times the cells were rebuilt.
    pub fn rebuilds(&self) -> u64 {
        self.state().rebuilds
    }

    /// The last rebuild's GPU time, ms, once a wait has seen it through.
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

    /// Record a rebuild into `encoder` ahead of the frame's passes when the cells are not the
    /// ones for a cut at `top` (`CoreView::visible_top`) with brick skipping `skip`; whether
    /// it rebuilt. Uncut (`top` at the world's height) nothing reads it: nothing to do.
    pub fn ensure(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, world: &wgpu::BindGroup, top: u32, skip: bool) -> bool {
        let (w, h, d) = self.world;
        let top = top.clamp(1, h);
        if top >= h {
            return false;
        }
        let mut s = self.state();
        let key = Key { top, skip, per_pixel: s.per_pixel };
        let regions = if s.built == Some(key) {
            if s.stale.is_empty() {
                return false;
            }
            let r = partial_regions(&s.stale, self.world, top);
            s.stale.clear();
            if r.is_empty() {
                return false;
            }
            r
        } else {
            s.stale.clear();
            vec![([0, 0, 0], [w, top, d])]
        };
        let partial = s.built == Some(key);
        if s.pending {
            // The last rebuild's stamps, if its frame is done; a frame still in flight drops them.
            Self::retire(&mut s, gpu);
            s.pending = false;
        }
        let mut bytes = vec![0u8; PARAM_STRIDE as usize * regions.len()];
        for (k, (o, c)) in regions.iter().enumerate() {
            let words = [top, skip as u32, key.per_pixel as u32, 0, o[0], o[1], o[2], 0, c[0], c[1], c[2], 0];
            for (i, v) in words.iter().enumerate() {
                let at = k * PARAM_STRIDE as usize + 4 * i;
                bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        gpu.queue.write_buffer(&self.params, 0, &bytes);
        let frame = s.timing.begin(gpu, 2);
        if let Some(f) = &frame {
            f.stamp(encoder, 0);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core sky cut"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, world, &[0]);
            for (k, (_, c)) in regions.iter().enumerate() {
                pass.set_bind_group(1, &self.group, &[(k as u64 * PARAM_STRIDE) as u32]);
                pass.dispatch_workgroups(c[0].div_ceil(4), c[1].div_ceil(4), c[2].div_ceil(4));
            }
        }
        match frame {
            Some(f) => {
                f.stamp(encoder, 1);
                s.timing.finish(encoder, f);
                s.pending = true;
            }
            None => s.timing.retire(),
        }
        s.built = Some(key);
        s.rebuilds += 1;
        s.partial += u64::from(partial);
        s.last_cells = regions.iter().map(|(_, c)| u64::from(c[0]) * u64::from(c[1]) * u64::from(c[2])).sum();
        true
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
}
