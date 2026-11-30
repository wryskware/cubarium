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
//!
//! SKYCUT-FIX (2026-10-21): the bound knows the terrain. Under a cut the core counts it on the
//! GPU (`skyCutCount`, read back a frame or two later, [`Stats`]): each row's cheap cells (terrain
//! in bricks that hold terrain, whose every ray ends at its first sample, [`CHEAP_COST`]) and the
//! brick rows that hold any terrain; an open cell's rays are then walked brick row by brick row,
//! a quarter step a loop step only in rows holding terrain, brick skips elsewhere
//! ([`open_costs`]). A change in known boxes keeps the counts a bound without the GPU (their cells
//! open, their brick rows holding terrain) until a recount; a change of unknown extent forgets
//! them, and a rebuild of more than one frame waits up to [`COUNT_WAIT`] frames for the next
//! count. The kernel and the picture are unchanged.
//!
//! RF-VRAM (2026-11-01): the cells are made by the first cut, not with the core: uncut, nothing
//! reads them, and on World 5 they are 256 MiB. Until then the passes bind a stand-in of a few
//! bytes; a consumer's group follows the cells through [`SkyCut::cells`]' generation. The
//! second buffer a rebuild of more than one frame casts into goes when that rebuild is done.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use anyhow::ensure;

use super::super::Gpu;

pub(crate) const SKYCUT: &str = include_str!("../../../shaders/rcore_skycut.wgsl");

/// The binding `rcore.wgsl` reads the cells at, in every pass's group 1.
pub const BINDING: u32 = 9;

/// The rebuild kernel and its group-1 layout (bricks, the cells, the parameters), and the
/// terrain count the cost bound reads ([`Stats`]) and its layout (bricks, the counts).
#[derive(Clone)]
pub struct SkyCutPipelines {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    count: wgpu::ComputePipeline,
    count_layout: wgpu::BindGroupLayout,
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
        let count_layout = super::layout(gpu, "core sky cut count", &[
            super::entry(1, super::uint3d(), cs),
            super::entry(2, super::uint3d(), cs),
            super::entry(26, super::storage_buffer(false), cs),
        ]);
        let count = super::compute(gpu, "core sky cut count", &module, "skyCutCount", &[Some(world_layout), Some(&count_layout)], constants);
        Ok(Self { pipeline, layout, count, count_layout })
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
    partial_regions_in(stale, world, false, top)
}

/// [`partial_regions`] for a world that wraps in z too (`wrap_z`, a torus, WRAP-RENDER): a
/// cone's rows that pass the depth wrap round it, split at the seam into a cone each side (the
/// two then merge as any others do; across the seam they stay apart, as cones apart do).
pub fn partial_regions_in(stale: &[CellBox], world: (u32, u32, u32), wrap_z: bool, top: u32) -> Vec<([u32; 3], [u32; 3])> {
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
            let (z0, z1) = (i64::from(b.z.start) - r, i64::from(b.z.end) + r);
            let rows: Vec<(i64, i64)> = if !wrap_z {
                vec![(z0.max(0), z1.min(di))]
            } else if z1 - z0 >= di {
                vec![(0, di)]
            } else {
                let a = z0.rem_euclid(di);
                let b = a + (z1 - z0);
                if b <= di { vec![(a, b)] } else { vec![(a, di), (0, b - di)] }
            };
            for (z0, z1) in rows {
                if z0 < z1 {
                    cones.push(Cone::new(x0, x1 - x0, z0, z1, ye.min(b.y.end), wi));
                }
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
/// and real fans stop far sooner (a ray ends at its first solid; empty bricks are jumped). With
/// the terrain counted (SKYCUT-FIX, [`Stats`]) the bound sits about 4-6x over the kernel's
/// replayed loop on hand-built terrain, so a frame's share is nearer 2 ms of a 5080 (1 ms of a
/// 5090); the ~10 ms is only where the kernel takes every step the bound counts.
pub const CELL_STEPS_DEFAULT: u64 = 1 << 30;

/// What a cell costs whose every fan ray ends at its first sample ([`Stats`]: terrain, in a
/// 4³ and a 16³ brick that hold terrain): 1, and two a ray (its one loop step, and the one
/// every ray is counted over its steps in [`cell_costs`]).
pub const CHEAP_COST: u32 = 1 + 2 * 17;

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

/// Ray `r` of the fan from the middle of the floor of a cell at `(y, z)`: how far it goes
/// before it leaves through the world's top or its depth, and the most loop steps that takes it
/// a quarter step at a time (plus one, at most [`MAX_STEPS`]).
fn air_steps(world: (u32, u32, u32), wrap_z: bool, y: u32, z: u32, r: &[f64; 3]) -> (f64, u32) {
    let (_, h, d) = world;
    let mut t = f64::from(h - y) / r[1];
    // WRAP-RENDER: on a torus a ray never leaves through the depth, only the top.
    if !wrap_z && r[2] > 1e-9 {
        t = t.min((f64::from(d) - (f64::from(z) + 0.5)) / r[2]);
    } else if !wrap_z && r[2] < -1e-9 {
        t = t.min((f64::from(z) + 0.5) / -r[2]);
    }
    (t, ((4.0 * t).ceil() as u32 + 1).clamp(1, MAX_STEPS))
}

/// Ray `r` from a cell at `(y, z)` with empty bricks skipped, on terrain whose 4³ bricks hold
/// terrain only in the brick rows `lit` marks (`zb · ceil(h / 4) + yb`: a brick row is the
/// bricks of every `x` at one `(yb, zb)`). A ray's path in `y` and `z` is the same from every
/// cell of a row, so it is walked brick row by brick row: in a marked one, at most a quarter step
/// a loop step (`4 · len + 1` samples); in an unmarked one every step is a skip out of an empty
/// brick, at most two a brick (the sample after a skip can land on the brick's own face, and the
/// next is a quarter step on). The empty bricks met are at most one a segment and one a brick
/// face crossed in `x` (each 4 cells, and the ring's seam once a lap) on the whole path; a step
/// of slack a segment for the f32 arithmetic at its ends, one for the step that leaves. Never
/// more than the ray's [`air_steps`].
fn skip_steps(world: (u32, u32, u32), wrap_z: bool, lit: &[bool], lit16: &[bool], y: u32, z: u32, r: &[f64; 3]) -> u32 {
    let (w, h, d) = world;
    let (h4, d4) = (i64::from(h.div_ceil(4)), i64::from(d.div_ceil(4)));
    let h16 = i64::from(h.div_ceil(16));
    let (end, air) = air_steps(world, wrap_z, y, z, r);
    // WRAP-RENDER: on a torus whose depth is whole 16³ bricks the brick rows wrap with the
    // world (the seam is a brick face); any other torus takes the air bound.
    if wrap_z && d % 16 != 0 {
        return air;
    }
    let (y0, z0) = (f64::from(y), f64::from(z) + 0.5);
    let (mut yb, mut zb) = (i64::from(y / 4), i64::from(z / 4));
    let (step_y, mut next_y) = (4.0 / r[1], (4.0 * (yb + 1) as f64 - y0) / r[1]);
    let (dz, step_z, mut next_z) = if r[2] > 1e-6 {
        (1, 4.0 / r[2], (4.0 * (zb + 1) as f64 - z0) / r[2])
    } else if r[2] < -1e-6 {
        (-1, -4.0 / r[2], (4.0 * zb as f64 - z0) / r[2])
    } else {
        (0, f64::INFINITY, f64::INFINITY)
    };
    // Brick faces crossed in `x` on the whole path, the first and the seam's partial lap
    // included.
    let faces = (end * r[0].abs() * (0.25 + 1.0 / f64::from(w))).floor() + 2.0;
    let (mut t, mut steps, mut unmarked) = (0.0f64, 1.0f64, 0.0f64);
    // The 16³ brick row the last segment skipped through whole, if it was one.
    let mut skipped16 = None;
    loop {
        let next = next_y.min(next_z).min(end);
        let len = next - t;
        let zr = if wrap_z { zb.rem_euclid(d4) } else { zb };
        let inside = (0..d4).contains(&zr) && (0..h4).contains(&yb);
        let row16 = (yb / 4, zr / 4);
        if inside && !lit16[(row16.1 * h16 + row16.0) as usize] {
            // Every brick of this 16³ brick row is empty: its 4³ brick rows are one segment.
            if skipped16 != Some(row16) {
                steps += 3.0;
                unmarked = 1.0;
                skipped16 = Some(row16);
            }
        } else if inside && lit[(zr * h4 + yb) as usize] {
            steps += 4.0 * len + 2.0;
            skipped16 = None;
        } else {
            steps += 3.0;
            unmarked = 1.0;
            skipped16 = None;
        }
        if steps >= f64::from(air) {
            return air;
        }
        if next >= end {
            break;
        }
        t = next;
        if next_y <= next_z {
            yb += 1;
            next_y += step_y;
        } else {
            zb += dz;
            next_z += step_z;
        }
    }
    air.min((steps + 2.0 * faces * unmarked).ceil() as u32 + 1)
}

/// **The most loop steps `skyCutBuild` can take for a cell of each row**, row `z · h + y` of a
/// `world` (`(w, h, d)`; a row's `w` cells cost the same): 1, and for each of the fan's 17 rays
/// the `k` (quarter steps along the ray, at least one a loop step) at which its sample leaves
/// through the world's top or its depth, plus one for the f32 arithmetic, at most
/// [`MAX_STEPS`]. A solid, or an empty brick jumped, ends a ray or its loop sooner, never later:
/// an upper bound on every terrain and cut.
pub fn cell_costs(world: (u32, u32, u32)) -> Vec<u32> {
    cell_costs_in(world, false)
}

/// [`cell_costs`] for a world that wraps in z too (`wrap_z`, a torus: a ray leaves only
/// through the top).
pub fn cell_costs_in(world: (u32, u32, u32), wrap_z: bool) -> Vec<u32> {
    let (_, h, d) = world;
    let fan = fan();
    let mut out = Vec::with_capacity(h as usize * d as usize);
    for z in 0..d {
        for y in 0..h {
            out.push(1 + fan.iter().map(|r| air_steps(world, wrap_z, y, z, r).1).sum::<u32>());
        }
    }
    out
}

/// **[`cell_costs`] where empty bricks are skipped and it is known which brick rows hold
/// terrain** (`lit`, [`skip_steps`]): an upper bound on every terrain whose terrain bricks lie in
/// those brick rows, with brick skipping on.
pub fn open_costs(world: (u32, u32, u32), lit: &[bool]) -> Vec<u32> {
    open_costs_in(world, false, lit)
}

/// [`open_costs`] for a world that wraps in z too (`wrap_z`, a torus).
pub fn open_costs_in(world: (u32, u32, u32), wrap_z: bool, lit: &[bool]) -> Vec<u32> {
    let (_, h, d) = world;
    let (h4, d4) = (h.div_ceil(4), d.div_ceil(4));
    assert_eq!(lit.len(), (h4 * d4) as usize, "a mark a brick row");
    // The 16³ brick rows: marked when any of their 4³ brick rows is.
    let (h16, d16) = (h4.div_ceil(4), d4.div_ceil(4));
    let mut lit16 = vec![false; (h16 * d16) as usize];
    for zb in 0..d4 {
        for yb in 0..h4 {
            if lit[(zb * h4 + yb) as usize] {
                lit16[((zb / 4) * h16 + yb / 4) as usize] = true;
            }
        }
    }
    let lit16 = &lit16;
    let fan = fan();
    let row = |z: u32| (0..h).map(|y| 1 + fan.iter().map(|r| skip_steps(world, wrap_z, lit, lit16, y, z, r)).sum::<u32>()).collect::<Vec<u32>>();
    // Slabs of rows over the cores: a 512x128x512 world is ~10⁸ brick-row segments.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16) as u32;
    let chunk = d.div_ceil(threads.max(1)).max(1);
    std::thread::scope(|s| {
        let parts: Vec<_> = (0..d).step_by(chunk as usize).map(|z0| s.spawn(move || (z0..(z0 + chunk).min(d)).flat_map(row).collect::<Vec<u32>>())).collect();
        parts.into_iter().flat_map(|p| p.join().expect("a cost slab")).collect()
    })
}

/// **What the terrain tells the cost bound** (`skyCutCount` in `shaders/rcore_skycut.wgsl`):
/// for each row `z · h + y`, how many of its cells are cheap ([`CHEAP_COST`]: terrain in
/// bricks that hold terrain), and for each 4³ brick row `(zb, yb)` (at `zb · ceil(h / 4) + yb`)
/// whether any of its bricks holds terrain; and from those, [`open_costs`]. After a change in
/// known boxes it is kept an upper bound without the GPU ([`Stats::apply`]): every cell of a
/// box counts as open and every brick row it touches as holding terrain.
#[derive(Clone, Debug, PartialEq)]
pub struct Stats {
    pub cheap: Vec<u32>,
    pub lit: Vec<bool>,
    /// [`open_costs`] for `costed`, the marks they were last computed for.
    open: Arc<Vec<u32>>,
    costed: Vec<bool>,
}

impl Stats {
    /// The words `skyCutCount` writes for a `world`.
    pub fn words(world: (u32, u32, u32)) -> usize {
        let (_, h, d) = world;
        (h * d + h.div_ceil(4) * d.div_ceil(4)) as usize
    }

    pub fn from_words(world: (u32, u32, u32), words: &[u32]) -> Self {
        let (_, h, d) = world;
        let rows = (h * d) as usize;
        assert_eq!(words.len(), Self::words(world), "the count's words");
        Self { cheap: words[..rows].to_vec(), lit: words[rows..].iter().map(|&v| v != 0).collect(), open: Arc::default(), costed: Vec::new() }
    }

    /// The terrain changed in `boxes`: their cells count as open, their brick rows as holding
    /// terrain.
    pub fn apply(&mut self, world: (u32, u32, u32), boxes: &[CellBox]) {
        let (w, h, d) = world;
        let h4 = h.div_ceil(4);
        for b in boxes {
            let n = b.x.end.saturating_sub(b.x.start).min(w);
            let (y0, y1, z0, z1) = (b.y.start, b.y.end.min(h), b.z.start, b.z.end.min(d));
            if n == 0 || y0 >= y1 || z0 >= z1 {
                continue;
            }
            for z in z0..z1 {
                for y in y0..y1 {
                    let i = (z * h + y) as usize;
                    self.cheap[i] = self.cheap[i].saturating_sub(n);
                }
            }
            for zb in z0 / 4..=(z1 - 1) / 4 {
                for yb in y0 / 4..=(y1 - 1) / 4 {
                    self.lit[(zb * h4 + yb) as usize] = true;
                }
            }
        }
    }

    /// The open cells' costs for the marks as they are, recomputed only when they changed.
    pub fn open(&mut self, world: (u32, u32, u32)) -> &[u32] {
        self.refresh(world);
        &self.open
    }

    /// Bring the open cells' costs up to the marks (lazily: a brick row newly marked is rare,
    /// and a 512x128x512 world's costs take a while).
    pub fn refresh(&mut self, world: (u32, u32, u32)) {
        self.refresh_in(world, false);
    }

    /// [`Self::refresh`] for a world that wraps in z too (`wrap_z`, a torus: [`open_costs_in`]).
    /// One world's stats are always refreshed for the one topology.
    pub fn refresh_in(&mut self, world: (u32, u32, u32), wrap_z: bool) {
        if self.costed != self.lit || self.open.is_empty() {
            self.open = Arc::new(open_costs_in(world, wrap_z, &self.lit));
            self.costed = self.lit.clone();
        }
    }
}

/// **The most loop steps `n` cells of row `(y, z)` can take**: each open cell its row's
/// `open` cost, each cheap one [`CHEAP_COST`], the dearest first (any `n` of the row's cells
/// cost at most this). Without counts, every cell is open.
#[derive(Clone, Copy)]
pub struct RowBound<'a> {
    pub world: (u32, u32, u32),
    pub open: &'a [u32],
    pub cheap: Option<&'a [u32]>,
}

impl RowBound<'_> {
    pub fn of(&self, y: u32, z: u32, n: u32) -> u64 {
        let (w, h, _) = self.world;
        let i = (z * h + y) as usize;
        let open = u64::from(self.open[i].max(CHEAP_COST));
        let n = u64::from(n);
        match self.cheap {
            None => open * n,
            Some(c) => {
                let o = n.min(u64::from(w.saturating_sub(c[i])));
                o * open + (n - o) * u64::from(CHEAP_COST)
            }
        }
    }
}

/// A box of cells one dispatch fills: origin and count, `(x, y, z)`.
pub type Region = ([u32; 3], [u32; 3]);

/// **A rebuild of `regions` cut into frames of at most `budget` loop steps** (`cost(y, z, n)`:
/// the most `n` cells of row `(y, z)` can take, nondecreasing in `n`, [`RowBound`]): each frame
/// the boxes it dispatches, in order, every cell of every region in exactly one box. A frame
/// takes whole z slabs of a region while they fit, then whole rows of the next slab, then a run
/// of the next row's cells, and closes only when the next cell would break the budget, so each
/// frame is as full as the budget lets it be. A cell that costs more than the budget on its own
/// is a frame of its own.
pub fn plan_frames(regions: &[Region], cost: impl Fn(u32, u32, u32) -> u64, budget: u64) -> Vec<Vec<Region>> {
    let budget = budget.max(1);
    let mut frames = Vec::new();
    let mut frame: Vec<Region> = Vec::new();
    let mut left = budget;
    for &(o, c) in regions.iter().filter(|(_, c)| c.iter().all(|&n| n > 0)) {
        let [x0, y0, z0] = o;
        let (x1, y1, z1) = (x0 + c[0], y0 + c[1], z0 + c[2]);
        let row = |y: u32, z: u32| cost(y, z, c[0]);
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
            // The longest run of this row's cells that fits (the bound is nondecreasing in n).
            let (mut lo, mut hi) = (0u32, x1 - x);
            while lo < hi {
                let mid = lo + (hi - lo).div_ceil(2);
                if cost(y, z, mid) <= left {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            let mut n = lo;
            if n == 0 && frame.is_empty() {
                n = 1;
            }
            if n > 0 {
                frame.push(([x, y, z], [n, 1, 1]));
                left = left.saturating_sub(cost(y, z, n));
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
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    count: wgpu::ComputePipeline,
    count_layout: wgpu::BindGroupLayout,
    bricks: (wgpu::TextureView, wgpu::TextureView),
    world: (u32, u32, u32),
    /// WRAP-RENDER: the world wraps in z too (a torus): rays wrap round the depth, cones too.
    wrap_z: bool,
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

/// A rebuild under way: its regions, its frames ([`plan_frames`]; none yet while it waits for
/// the terrain's count, [`COUNT_WAIT`]), the next one to cast, and the frames it waited.
struct Job {
    key: Key,
    regions: Vec<Region>,
    frames: Option<Vec<Vec<Region>>>,
    next: usize,
    partial: bool,
    cells: u64,
    waited: u64,
}

/// The most frames a rebuild of more than one frame on the bound without counts waits for the
/// terrain's count ([`Stats`]) before it is planned without it. Drawn meanwhile: the cut the
/// cells hold, as through any rebuild of more than one frame.
pub const COUNT_WAIT: u64 = 6;
/// Frames between recounts while changes in known boxes have loosened the counts.
const RECOUNT_FRAMES: u32 = 30;
/// Frames after which a count never seen back (its encoder dropped) is given up.
const COUNT_LOST: u32 = 120;
/// Changes in known boxes kept to replay over a count that predates them; more forget the counts.
const LOG_MAX: usize = 256;

/// A count's readback: the terrain generation it was asked at, and its words.
type Inbox = Arc<Mutex<Option<(u64, Vec<u32>)>>>;

struct State {
    /// RF-VRAM: the cells, a stand-in until the first cut ([`SkyCut::cells`]), whether they
    /// are made, and their generation (one a new buffer).
    cells: wgpu::Buffer,
    made: bool,
    cells_gen: u64,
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
    /// SKYCUT-FIX: what the bound knows of the terrain (`None`: nothing since the last change of
    /// unknown extent); the terrain's generation (one a change), the generation of its last
    /// change of unknown extent, and the changes in known boxes since the counts' generation.
    stats: Option<Stats>,
    era: u64,
    unknown_at: u64,
    log: Vec<(u64, Vec<CellBox>)>,
    /// The count asked and not seen back (its generation, frames since), frames since the last
    /// count was asked, where its readback lands, and the counts' buffer and group.
    counting: Option<(u64, u32)>,
    since_count: u32,
    inbox: Inbox,
    count_out: Option<(wgpu::Buffer, wgpu::BindGroup)>,
}

const PARAM_BYTES: u64 = 48;
/// One dispatch's parameters a slot apart (the uniform offset alignment).
const PARAM_STRIDE: u64 = 256;

impl SkyCut {
    pub(super) fn new(gpu: &Gpu, pipes: &SkyCutPipelines, world: (u32, u32, u32), wrap_z: bool, bricks: (&wgpu::TextureView, &wgpu::TextureView)) -> anyhow::Result<Self> {
        let bytes = Self::bytes(world);
        ensure!(
            bytes <= u64::from(gpu.device.limits().max_storage_buffer_binding_size),
            "the slicer's sky fan per cell takes {bytes} bytes, over the device's storage binding limit"
        );
        let cells = Self::stand_in(gpu);
        let slots = 2 * world.1.div_ceil(BAND).max(1) as usize;
        let params = Self::param_buffer(gpu, slots);
        let bricks = (bricks.0.clone(), bricks.1.clone());
        let group = Self::group_for(gpu, &pipes.layout, &bricks, &cells, &params);
        Ok(Self {
            pipeline: pipes.pipeline.clone(),
            layout: pipes.layout.clone(),
            count: pipes.count.clone(),
            count_layout: pipes.count_layout.clone(),
            bricks,
            world,
            wrap_z,
            costs: Arc::new(cell_costs_in(world, wrap_z)),
            state: Arc::new(Mutex::new(State {
                cells,
                made: false,
                cells_gen: 0,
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
                stats: None,
                era: 0,
                unknown_at: 0,
                log: Vec::new(),
                counting: None,
                since_count: 0,
                inbox: Arc::default(),
                count_out: None,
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

    /// RF-VRAM: what the passes bind before the first cut: nothing reads it.
    fn stand_in(gpu: &Gpu) -> wgpu::Buffer {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core sky cut cells (none yet)"),
            size: 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// RF-VRAM: the cells made for the first cut (a new generation), the group with them.
    fn make_cells(&self, gpu: &Gpu, s: &mut State) {
        if s.made {
            return;
        }
        s.cells = Self::cell_buffer(gpu, self.world, "core sky cut cells");
        s.made = true;
        s.cells_gen += 1;
        s.front = None;
        s.group = Self::group_for(gpu, &self.layout, &self.bricks, &s.cells, &s.params);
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

    /// The cells, for binding [`BINDING`] of a pass's group 1, and their generation: a group
    /// made with an older generation binds a buffer the cut no longer writes (RF-VRAM: a
    /// stand-in until the first cut, [`SkyCut::ensure`]). Make it again before the passes.
    pub fn cells(&self) -> (wgpu::Buffer, u64) {
        let s = self.state();
        (s.cells.clone(), s.cells_gen)
    }

    /// Whether the cells are made (RF-VRAM: by the first cut).
    pub fn cells_made(&self) -> bool {
        self.state().made
    }

    /// Whether the second buffer a rebuild of more than one frame casts into is held (RF-VRAM:
    /// only while such a rebuild is under way).
    pub fn holds_second_buffer(&self) -> bool {
        self.state().back.is_some()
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
        // Nothing known of the terrain until it is counted again.
        s.era += 1;
        s.unknown_at = s.era;
        s.stats = None;
        s.log.clear();
    }

    /// The terrain changed in `boxes` alone: the next rebuild recasts only the cells whose fan
    /// they can reach ([`partial_regions`]); one under way finishes first. Nothing to do before
    /// the first build.
    pub fn invalidate_cells(&self, boxes: &[CellBox]) {
        let mut s = self.state();
        if s.front.is_some() || s.job.is_some() {
            s.stale.extend_from_slice(boxes);
        }
        // The counts stay a bound with the boxes taken as open and holding terrain; kept, to
        // replay over a count asked before them.
        s.era += 1;
        let world = self.world;
        if let Some(st) = &mut s.stats {
            st.apply(world, boxes);
        }
        let era = s.era;
        s.log.push((era, boxes.to_vec()));
        if s.log.len() > LOG_MAX {
            s.unknown_at = s.era;
            s.stats = None;
            s.log.clear();
        }
    }

    /// What the bound knows of the terrain now ([`Stats`]), a count seen back taken first, if
    /// anything.
    pub fn stats(&self) -> Option<Stats> {
        let mut s = self.state();
        self.adopt(&mut s);
        s.stats.clone()
    }

    /// The most loop steps a rebuild of `regions` with brick skipping `skip` can take on what
    /// the bound knows of the terrain now (what [`Self::ensure`] plans a cached rebuild by).
    pub fn steps_of(&self, regions: &[Region], skip: bool) -> u64 {
        let mut s = self.state();
        self.adopt(&mut s);
        if let Some(st) = &mut s.stats {
            st.refresh_in(self.world, self.wrap_z);
        }
        let b = self.bound(&s, skip);
        regions.iter().map(|&(o, c)| (o[2]..o[2] + c[2]).flat_map(|z| (o[1]..o[1] + c[1]).map(move |y| (y, z))).map(|(y, z)| b.of(y, z, c[0])).sum::<u64>()).sum()
    }

    fn bound<'a>(&'a self, s: &'a State, skip: bool) -> RowBound<'a> {
        match &s.stats {
            Some(st) => RowBound { world: self.world, open: if skip { &st.open } else { &self.costs }, cheap: Some(&st.cheap) },
            None => RowBound { world: self.world, open: &self.costs, cheap: None },
        }
    }

    fn plan(&self, s: &mut State, key: Key, regions: &[Region]) -> Vec<Vec<Region>> {
        if key.per_pixel {
            return plan_frames(regions, |_, _, n| u64::from(n), s.cell_steps);
        }
        if let Some(st) = s.stats.as_mut().filter(|_| key.skip) {
            st.refresh_in(self.world, self.wrap_z);
        }
        let b = self.bound(s, key.skip);
        plan_frames(regions, |y, z, n| b.of(y, z, n), s.cell_steps)
    }

    /// Take a count seen back: kept when no change of unknown extent came after it was asked,
    /// with the changes in known boxes since replayed over it.
    fn adopt(&self, s: &mut State) {
        let Some((era, words)) = s.inbox.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        if s.counting.is_some_and(|(g, _)| g <= era) {
            s.counting = None;
        }
        if era < s.unknown_at || words.len() != Stats::words(self.world) {
            return;
        }
        let mut st = Stats::from_words(self.world, &words);
        if let Some(old) = s.stats.take() {
            (st.open, st.costed) = (old.open, old.costed);
        }
        for (g, boxes) in &s.log {
            if *g > era {
                st.apply(self.world, boxes);
            }
        }
        s.log.retain(|(g, _)| *g > era);
        s.stats = Some(st);
    }

    /// Ask the terrain's count ([`Stats`], `skyCutCount`) in this frame's `encoder` when the
    /// bound knows nothing, or every [`RECOUNT_FRAMES`] while changes have loosened it; one at a
    /// time. Its readback lands in the inbox when the frame's work is done.
    fn ask_count(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, world: &wgpu::BindGroup, s: &mut State) {
        s.since_count = s.since_count.saturating_add(1);
        if let Some((_, age)) = &mut s.counting {
            *age += 1;
            if *age < COUNT_LOST {
                return;
            }
            s.counting = None;
        }
        if s.stats.is_some() && (s.log.is_empty() || s.since_count < RECOUNT_FRAMES) {
            return;
        }
        let (_, h, d) = self.world;
        let groups = (h * d).div_ceil(64);
        if groups > gpu.device.limits().max_compute_workgroups_per_dimension {
            return;
        }
        let bytes = 4 * Stats::words(self.world) as u64;
        if s.count_out.is_none() {
            let out = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("core sky cut count"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let group = super::group(gpu, "core sky cut count", &self.count_layout, &[
                (1, wgpu::BindingResource::TextureView(&self.bricks.0)),
                (2, wgpu::BindingResource::TextureView(&self.bricks.1)),
                (26, out.as_entire_binding()),
            ]);
            s.count_out = Some((out, group));
        }
        let (out, group) = s.count_out.as_ref().unwrap();
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core sky cut count"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.count);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, group, &[]);
            pass.dispatch_workgroups(groups, 1, 1);
        }
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core sky cut count readback"),
            size: bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(out, 0, &read, 0, bytes);
        let (inbox, era, buffer) = (s.inbox.clone(), s.era, read.clone());
        encoder.map_buffer_on_submit(&read, wgpu::MapMode::Read, .., move |result| {
            if result.is_err() {
                return;
            }
            if let Ok(view) = buffer.slice(..).get_mapped_range() {
                let words: Vec<u32> = view.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
                drop(view);
                buffer.unmap();
                let mut slot = inbox.lock().unwrap_or_else(|e| e.into_inner());
                if slot.as_ref().is_none_or(|(g, _)| *g <= era) {
                    *slot = Some((era, words));
                }
            }
        });
        s.counting = Some((s.era, 0));
        s.since_count = 0;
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
        self.adopt(&mut s);
        if top >= h {
            s.job = None;
            return h;
        }
        self.make_cells(gpu, &mut s);
        self.ask_count(gpu, encoder, world, &mut s);
        let key = Key { top, skip, per_pixel: s.per_pixel };
        if s.job.as_ref().is_some_and(|j| j.key != key) {
            s.job = None;
        }
        if s.job.is_none() {
            let (regions, partial) = if s.front == Some(key) && !s.dirty {
                if s.stale.is_empty() {
                    return top;
                }
                let r = partial_regions_in(&s.stale, self.world, self.wrap_z, top);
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
            let frames = self.plan(&mut s, key, &regions);
            // SKYCUT-FIX: a rebuild of more than one frame on the bound without counts waits a
            // few frames for the count under way, which is usually far tighter.
            let frames = (frames.len() <= 1 || key.per_pixel || s.stats.is_some() || s.counting.is_none()).then_some(frames);
            let cells = regions.iter().map(|(_, c)| u64::from(c[0]) * u64::from(c[1]) * u64::from(c[2])).sum();
            s.job = Some(Job { key, regions, frames, next: 0, partial, cells, waited: 0 });
        } else if s.job.as_ref().is_some_and(|j| j.frames.is_none()) && (s.stats.is_some() || s.counting.is_none() || s.job.as_ref().is_some_and(|j| j.waited >= COUNT_WAIT)) {
            let mut job = s.job.take().unwrap();
            job.frames = Some(self.plan(&mut s, key, &job.regions));
            s.job = Some(job);
        }
        if let Some(job) = s.job.as_mut().filter(|j| j.frames.is_none()) {
            job.waited += 1;
        } else {
            self.cast(gpu, encoder, world, &mut s);
        }
        s.front.map_or(h, |k| k.top)
    }

    /// This frame's share of the rebuild under way: into the cells when the rebuild is a frame
    /// long, otherwise into the second buffer, copied over the cells by the last share.
    fn cast(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, world: &wgpu::BindGroup, s: &mut State) {
        let Some(job) = s.job.take() else { return };
        let Job { key, ref frames, next, partial, cells, waited, .. } = job;
        let frames = frames.as_deref().unwrap_or_default();
        let whole = frames.len() <= 1;
        let boxes: &[Region] = frames.get(next).map_or(&[], |f| f.as_slice());
        if boxes.len() > s.slots {
            s.slots = boxes.len().next_power_of_two();
            s.params = Self::param_buffer(gpu, s.slots);
            s.group = Self::group_for(gpu, &self.layout, &self.bricks, &s.cells, &s.params);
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
            encoder.copy_buffer_to_buffer(&s.cells, 0, &s.back.as_ref().unwrap().0, 0, Self::bytes(self.world));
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
            encoder.copy_buffer_to_buffer(&s.back.as_ref().unwrap().0, 0, &s.cells, 0, Self::bytes(self.world));
            // RF-VRAM: the second buffer goes with its rebuild (the queue keeps it until then).
            s.back = None;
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
            s.last_frames = waited + frames.len().max(1) as u64;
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

    /// Every cell of every region in exactly one box of one frame; each box inside its region;
    /// no frame over the budget (but a lone cell over it); each frame as full as it could be (its
    /// successor's first cell would have broken the budget).
    fn check(b: RowBound, regions: &[Region], budget: u64) -> Vec<Vec<Region>> {
        let world = b.world;
        let frames = plan_frames(regions, |y, z, n| b.of(y, z, n), budget);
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
        let steps = |r: &Region| -> u64 { (r.0[2]..r.0[2] + r.1[2]).flat_map(|z| (r.0[1]..r.0[1] + r.1[1]).map(move |y| (y, z))).map(|(y, z)| b.of(y, z, r.1[0])).sum() };
        for (k, f) in frames.iter().enumerate() {
            assert!(!f.is_empty(), "frame {k} is empty");
            let spent: u64 = f.iter().map(steps).sum();
            let lone = f.len() == 1 && f[0].1 == [1, 1, 1];
            assert!(spent <= budget || lone, "{world:?} frame {k}: {spent} steps over {budget}");
            if let Some(next) = frames.get(k + 1) {
                let first = next[0].0;
                assert!(spent + b.of(first[1], first[2], 1) > budget, "{world:?} frame {k} stops short ({spent} of {budget})");
            }
            for r in f {
                assert!(
                    regions.iter().any(|(o, c)| (0..3).all(|i| r.0[i] >= o[i] && r.0[i] + r.1[i] <= o[i] + c[i])),
                    "{world:?} frame {k}: box {r:?} is outside every region"
                );
                for z in r.0[2]..r.0[2] + r.1[2] {
                    for y in r.0[1]..r.0[1] + r.1[1] {
                        for x in r.0[0]..r.0[0] + r.1[0] {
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
        // Every cell open, then some rows with cheap cells (a run's bound then depends on its
        // length: the dearest cells first).
        let cheap: Vec<u32> = (0..20 * 9).map(|i| (i * 7 % 14) as u32).collect();
        for b in [RowBound { world, open: &costs, cheap: None }, RowBound { world, open: &costs, cheap: Some(&cheap) }] {
            let rows = || (0..9).flat_map(|z| (0..17).map(move |y| (y, z)));
            let total: u64 = rows().map(|(y, z)| b.of(y, z, 13)).sum();
            let dearest = rows().map(|(y, z)| b.of(y, z, 1)).max().unwrap();
            // A budget over the whole rebuild: one frame, one box (today's dispatch).
            let one = check(b, &whole, total);
            assert_eq!(one, vec![whole.to_vec()], "a rebuild within the budget is one box in one frame");
            // Slabs, rows and runs of cells; the last frame partial; budgets under the dearest
            // cell (each such cell a frame of its own, cheaper ones still sharing) and under
            // every cell. A frame spends at most the budget or, alone, its one cell: never more
            // than the larger of the budget and the dearest cell.
            for budget in [total - 1, total / 3, 20_000, 3_000, 700, 1] {
                let frames = check(b, &whole, budget);
                assert!(frames.len() as u64 >= total.div_ceil(budget.max(dearest)), "{budget}: {} frames", frames.len());
                assert!(frames.len() <= 13 * 17 * 9, "{budget}: {} frames, more than the cells", frames.len());
            }
            // A partial rebuild's boxes (one split across the seam), several to a frame.
            let parts = [([10, 0, 2], [3, 8, 4]), ([0, 0, 2], [4, 8, 4]), ([5, 8, 0], [6, 4, 9])];
            for budget in [u64::MAX, 50_000, 4_000, 1] {
                check(b, &parts, budget);
            }
        }
        assert!(plan_frames(&[], |_, _, n| u64::from(n), 10).is_empty(), "nothing to cast, no frames");
        assert!(plan_frames(&[([0, 0, 0], [4, 0, 4])], |_, _, n| u64::from(n), 10).is_empty(), "an empty box casts nothing");
    }

    /// A row's bound for `n` cells takes the open cells first: with `o` open, `n <= o` cells
    /// cost `n` open cells, and the rest cheap ones.
    #[test]
    fn a_row_bound_takes_the_open_cells_first() {
        let world = (10, 1, 1);
        let open = [100u32];
        let cheap = [6u32];
        let b = RowBound { world, open: &open, cheap: Some(&cheap) };
        let c = u64::from(CHEAP_COST);
        assert_eq!(b.of(0, 0, 3), 300);
        assert_eq!(b.of(0, 0, 4), 400);
        assert_eq!(b.of(0, 0, 5), 400 + c);
        assert_eq!(b.of(0, 0, 10), 400 + 6 * c);
        assert_eq!(RowBound { world, open: &open, cheap: None }.of(0, 0, 10), 1000);
    }

    /// A hand-built terrain and its bricks as the core builds them (`rcore_bricks.wgsl`: a 4³
    /// brick holds terrain when any cell does, a 16³ one when any of its 4³ bricks does).
    struct Terrain {
        world: (u32, u32, u32),
        solid: Vec<bool>,
        lit1: Vec<bool>,
        lit2: Vec<bool>,
    }

    impl Terrain {
        fn new(world: (u32, u32, u32), solid: impl Fn(u32, u32, u32) -> bool) -> Self {
            let (w, h, d) = world;
            let mut cells = vec![false; (w * h * d) as usize];
            let (w4, h4, d4) = (w.div_ceil(4), h.div_ceil(4), d.div_ceil(4));
            let (w16, h16) = (w4.div_ceil(4), h4.div_ceil(4));
            let mut lit1 = vec![false; (w4 * h4 * d4) as usize];
            let mut lit2 = vec![false; (w16 * h16 * d4.div_ceil(4)) as usize];
            for z in 0..d {
                for y in 0..h {
                    for x in 0..w {
                        if solid(x, y, z) {
                            cells[((z * h + y) * w + x) as usize] = true;
                            lit1[(((z / 4) * h4 + y / 4) * w4 + x / 4) as usize] = true;
                            lit2[(((z / 16) * h16 + y / 16) * w16 + x / 16) as usize] = true;
                        }
                    }
                }
            }
            Self { world, solid: cells, lit1, lit2 }
        }

        fn wrap(&self, x: i32) -> u32 {
            x.rem_euclid(self.world.0 as i32) as u32
        }

        fn solid_at(&self, c: [i32; 3]) -> bool {
            let (w, h, _) = self.world;
            self.solid[((c[2] as u32 * h + c[1] as u32) * w + self.wrap(c[0])) as usize]
        }

        fn lit(&self, c: [i32; 3], size: u32) -> bool {
            let (w, h, _) = self.world;
            let (w4, h4) = (w.div_ceil(4), h.div_ceil(4));
            let (x, y, z) = (self.wrap(c[0]), c[1] as u32, c[2] as u32);
            if size == 4 {
                self.lit1[(((z / 4) * h4 + y / 4) * w4 + x / 4) as usize]
            } else {
                let (w16, h16) = (w4.div_ceil(4), h4.div_ceil(4));
                self.lit2[(((z / 16) * h16 + y / 16) * w16 + x / 16) as usize]
            }
        }

        /// What `skyCutCount` writes: each row's cheap cells, then each brick row's flag.
        fn words(&self) -> Vec<u32> {
            let (w, h, d) = self.world;
            let mut out = Vec::with_capacity(Stats::words(self.world));
            for z in 0..d {
                for y in 0..h {
                    out.push((0..w).filter(|&x| {
                        let c = [x as i32, y as i32, z as i32];
                        self.solid_at(c) && self.lit(c, 4) && self.lit(c, 16)
                    }).count() as u32);
                }
            }
            for zb in 0..d.div_ceil(4) {
                for yb in 0..h.div_ceil(4) {
                    out.push(u32::from((0..w.div_ceil(4)).any(|xb| self.lit([4 * xb as i32, 4 * yb as i32, 4 * zb as i32], 4))));
                }
            }
            out
        }

        /// `rcSkyRay`'s loop replayed in f32, brick skipping `skip` (`rcSkip`, a brick at the
        /// seam stopping at the seam): its loop steps from `p` along `d`.
        fn ray(&self, p: [f32; 3], d: [f32; 3], skip: bool) -> u64 {
            let (w, h, dd) = (self.world.0 as i32, self.world.1 as f32, self.world.2 as f32);
            let st = d.map(|v| if v >= 0.0 { 1 } else { -1 });
            let rcp = d.map(|v| if v.abs() > 1e-7 { 1.0 / v } else { 1e30 });
            let mut k = 1i32;
            let mut n = 0;
            for _ in 0..MAX_STEPS {
                n += 1;
                let t = 0.25 * k as f32;
                let q = [p[0] + d[0] * t, p[1] + d[1] * t, p[2] + d[2] * t];
                if q[1] >= h || q[2] < 0.0 || q[2] >= dd {
                    return n;
                }
                let c = q.map(|v| v.floor() as i32);
                let mut b = 0;
                if skip {
                    if !self.lit(c, 16) {
                        b = 16;
                    } else if !self.lit(c, 4) {
                        b = 4;
                    }
                }
                if b > 0 {
                    let wx = self.wrap(c[0]) as i32;
                    let bx = (wx / b) * b;
                    let lo = [c[0] - (wx - bx), (c[1] / b) * b, (c[2] / b) * b];
                    let hi = [lo[0] + b.min(w - bx), lo[1] + b, lo[2] + b];
                    let mut out = f32::INFINITY;
                    for i in 0..3 {
                        let bound = if st[i] > 0 { hi[i] } else { lo[i] } as f32;
                        let tb = if d[i].abs() > 1e-7 { (bound - p[i]) * rcp[i] } else { 1e30 };
                        out = out.min(tb);
                    }
                    k = (k + 1).max((out * 4.0).ceil() as i32);
                    continue;
                }
                if self.solid_at(c) {
                    return n;
                }
                k += 1;
            }
            n
        }

        /// The kernel's loop steps for the cell at `(x, y, z)`: one, and each fan ray's.
        fn cell(&self, x: u32, y: u32, z: u32, skip: bool) -> u64 {
            let p = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
            let mut n = 1 + self.ray(p, [0.0, 1.0, 0.0], skip);
            for a in 0..8 {
                let phi = a as f32 * 0.785_398_2;
                let (hx, hz) = (phi.cos(), phi.sin());
                n += self.ray(p, [0.5 * hx, 0.866_025_4, 0.5 * hz], skip);
                n += self.ray(p, [0.866_025_4 * hx, 0.5, 0.866_025_4 * hz], skip);
            }
            n
        }
    }

    /// Worlds a bound could miss in: a tall spire on low ground (rays from beside it climb past
    /// its brick rows), a deep pit in high ground with a cave under it (open cells under
    /// terrain), and a block and an overhang across the ring's seam in a world whose width is no
    /// multiple of 4 (bricks cut short at the seam).
    fn terrains() -> Vec<(&'static str, Terrain)> {
        vec![
            ("spire", Terrain::new((40, 48, 24), |x, y, z| y < 3 || ((10..12).contains(&x) && (14..16).contains(&z) && y < 45))),
            ("pit", Terrain::new((37, 40, 20), |x, y, z| {
                let pit = (15..19).contains(&x) && (6..10).contains(&z) && y >= 2;
                let cave = (4..14).contains(&x) && (8..13).contains(&y) && (3..12).contains(&z);
                y < 24 && !pit && !cave
            })),
            ("seam", Terrain::new((37, 32, 18), |x, y, z| y < 2 || ((x >= 33 || x < 3) && y < 20 && (4..9).contains(&z)) || ((16..18).contains(&y) && (11..14).contains(&z)))),
        ]
    }

    /// With the terrain counted ([`Stats`]), the bound is at least the kernel's loop at every cell
    /// of every row, open or cheap, with and without brick skipping; without counts the air
    /// bound ([`cell_costs`]) still holds; and the counts lower it (a world with nothing above a
    /// low ceiling costs less than the air bound, one with terrain to its top exactly that).
    #[test]
    fn open_costs_bound_the_kernel_on_terrain() {
        for (what, t) in terrains() {
            let world = t.world;
            let (w, h, d) = world;
            let mut stats = Stats::from_words(world, &t.words());
            stats.refresh(world);
            let air = cell_costs(world);
            for skip in [true, false] {
                let b = RowBound { world, open: if skip { &stats.open } else { &air }, cheap: Some(&stats.cheap) };
                let plain = RowBound { world, open: &air, cheap: None };
                for z in 0..d {
                    for y in 0..h {
                        let runs: Vec<u64> = (0..w).map(|x| t.cell(x, y, z, skip)).collect();
                        let cheap = (0..w).filter(|&x| {
                            let c = [x as i32, y as i32, z as i32];
                            t.solid_at(c) && t.lit(c, 4) && t.lit(c, 16)
                        });
                        for x in cheap {
                            assert!(runs[x as usize] <= u64::from(CHEAP_COST), "{what} ({x}, {y}, {z}): a cheap cell runs {}", runs[x as usize]);
                        }
                        let i = (z * h + y) as usize;
                        let dearest = *runs.iter().max().unwrap();
                        assert!(dearest <= u64::from(b.open[i]), "{what} skip {skip} ({y}, {z}): bound {}, a cell runs {dearest}", b.open[i]);
                        let all: u64 = runs.iter().sum();
                        assert!(all <= b.of(y, z, w) && all <= plain.of(y, z, w), "{what} skip {skip} ({y}, {z}): the row runs {all}");
                    }
                }
            }
            let (tight, loose): (u64, u64) = (stats.open.iter().map(|&c| u64::from(c)).sum(), air.iter().map(|&c| u64::from(c)).sum());
            assert!(tight < loose, "{what}: counted {tight}, air {loose}");
        }
        let world = (8, 24, 12);
        let air: u64 = cell_costs(world).iter().map(|&c| u64::from(c)).sum();
        assert_eq!(open_costs(world, &[true; 18]).iter().map(|&c| u64::from(c)).sum::<u64>(), air, "terrain in every brick row: the air bound");
        assert!(open_costs(world, &[false; 18]).iter().map(|&c| u64::from(c)).sum::<u64>() * 2 < air, "nothing above the floor: well under the air bound");
    }

    /// Counts kept over a change in known boxes (a dig and a build) stay a bound on the world
    /// after it: no row with more cheap cells than it has, no brick row holding terrain unmarked.
    #[test]
    fn counts_kept_over_known_boxes_stay_a_bound() {
        let world = (37, 32, 18);
        let base = |x: u32, y: u32, z: u32| y < 10 || (x < 6 && y < 14 && z > 1);
        let a = Terrain::new(world, base);
        let dig = CellBox { x: 35..40, y: 4..10, z: 2..5 };
        let build = CellBox { x: 10..12, y: 20..29, z: 15..18 };
        let inside = |b: &CellBox, x: u32, y: u32, z: u32| b.y.contains(&y) && b.z.contains(&z) && (b.x.contains(&x) || b.x.contains(&(x + world.0)));
        let b = Terrain::new(world, |x, y, z| (base(x, y, z) && !inside(&dig, x, y, z)) || inside(&build, x, y, z));
        let mut kept = Stats::from_words(world, &a.words());
        kept.apply(world, &[dig, build]);
        let fresh = Stats::from_words(world, &b.words());
        assert!(kept.cheap.iter().zip(&fresh.cheap).all(|(k, f)| k <= f), "a row counts more cheap cells than it holds");
        assert!(kept.lit.iter().zip(&fresh.lit).all(|(k, f)| *k || !*f), "a brick row holding terrain is unmarked");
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

/// WRAP-RENDER: the sky cut's cones and its frame bound on a torus.
#[cfg(test)]
mod wrap_tests {
    use super::*;

    /// A change at row 0 of a torus casts its cone round the seam: worked by hand, a cell at
    /// `(10, 2, 0)` under a cut at 3 in a 64 x 16 x 32 world reaches `reach(2) = ⌈3√3 + ½⌉ = 6`
    /// cells, so x `4..17` and z `-6..7`, which on a torus is rows `26..32` and `0..7` (a ring
    /// clips it to `0..7`).
    #[test]
    fn a_cone_at_the_z_seam_wraps_round_it_on_a_torus_and_is_clipped_on_a_ring() {
        let world = (64, 16, 32);
        let change = [CellBox { x: 10..11, y: 2..3, z: 0..1 }];
        assert_eq!(reach(2), 6);
        let mut torus = partial_regions_in(&change, world, true, 3);
        torus.sort();
        assert_eq!(torus, vec![([4, 0, 0], [13, 3, 7]), ([4, 0, 26], [13, 3, 6])]);
        assert_eq!(partial_regions_in(&change, world, false, 3), vec![([4, 0, 0], [13, 3, 7])]);
        assert_eq!(partial_regions(&change, world, 3), partial_regions_in(&change, world, false, 3));
    }

    /// A cone deeper than the world covers every row once.
    #[test]
    fn a_cone_round_the_whole_depth_covers_it_once() {
        let world = (64, 40, 8);
        let regions = partial_regions_in(&[CellBox { x: 10..11, y: 30..31, z: 3..4 }], world, true, 40);
        assert!(!regions.is_empty());
        assert!(regions.iter().all(|&(o, c)| o[2] == 0 && c[2] == 8), "{regions:?}");
    }

    /// On a torus a fan ray leaves only through the top: no cell costs less than on a ring, and
    /// a cell at the front row, whose rays toward -z leave a ring at once, costs more.
    #[test]
    fn a_torus_cell_costs_at_least_a_rings_and_more_at_the_edges() {
        let world = (16, 24, 16);
        let (ring, torus) = (cell_costs_in(world, false), cell_costs_in(world, true));
        assert_eq!(ring, cell_costs(world));
        assert!(ring.iter().zip(&torus).all(|(r, t)| t >= r));
        let (h, d) = (world.1 as usize, world.2 as usize);
        for z in [0, d - 1] {
            assert!(torus[z * h] > ring[z * h], "row z {z}, y 0: torus {} ring {}", torus[z * h], ring[z * h]);
        }
        // Brick skipping keeps under the air bound on a torus too, with terrain everywhere
        // marked and on a depth of whole 16³ bricks.
        let lit = vec![true; (world.1.div_ceil(4) * world.2.div_ceil(4)) as usize];
        let open = open_costs_in(world, true, &lit);
        assert!(open.iter().zip(&torus).all(|(o, t)| o <= t));
    }
}
