//! **FAR-COVER-2: the far level of the plant cells.** Beyond a handover size the plant pass
//! draws one box for each occupied 2x2x2 block of the world grid in place of its cells, built
//! per brick (8³ voxels) from every stand with cells there, not per stand: World 5's far cover
//! is small overlapping ground cover, and merging inside one stand was measured not to pay
//! (`runs/render-60-2026-11-30/plant-lod/stand-lod.md`).
//!
//! - **What a block stands for.** Each of its eight voxels' claim (the cell the volume shows
//!   there: live, the voxel's winner, not a drape cord), by cell index (`plant_far.wgsl`'s
//!   `far_build`). Its box is the box of its occupied voxels; a fragment on it writes the cell
//!   of the voxel under it, front layer first (`rcore_plant_far.wgsl`), so the shade, the glow,
//!   the sun and a pick see real cells. Where no voxel is under the fragment it is discarded,
//!   or with [`FarSettings::fill`] the block's first voxel is written (solid over its box).
//! - **The handover** (`plant_far_rule.wgsl`): a block goes far on a lap where one voxel at its
//!   centre spans fewer pixels of the output picture than [`FarSettings::px`] (RESOLVE-LEVELS:
//!   not of a smaller render target under the temporal resolve), each block's limit moved by a
//!   hash within [`FarSettings::band`]; the cell cull leaves out exactly those blocks' cells.
//! - **Upkeep.** The feed's published claim pages (the bricks whose claims were resolved) are
//!   taken each revision ([`FarCover::sync`]); each such brick draws its cells at once (its
//!   table entry cleared before the frame's culls) and is rebuilt within [`FarSettings::budget`]
//!   bricks a frame, from a published revision at least as new as its change. Nothing is ever
//!   drawn from a stale block: an unbuilt brick draws its cells.
//! - **Memory.** A page of 64 entries of 32 bytes a brick with plant cells, the list (two words
//!   an entry), the brick table (a word a brick).
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use bytemuck::{Pod, Zeroable};

use crate::wgpu_backend::Gpu;
use crate::wgpu_backend::life_feed::{CULL_LAPS, FarInput, LifeDraw, LifeFeed};

/// Words before the entries: the head (4) and the laps' x, z offsets.
pub(crate) const STORE: u64 = 4 + 2 * CULL_LAPS as u64;
const ENTRY_WORDS: u64 = 8;
const PAGE_ENTRIES: u64 = 64;
/// Words of the brick table before its bricks.
const BRICK_HEAD: u64 = 4;
/// The list's room in entries a page entry (a block is on about two laps of a far view).
const LIST_PER_ENTRY: u64 = 2;

/// The far level's WGSL: its passes and the handover rule.
pub(crate) fn source() -> String {
    format!("{}\n{}", include_str!("plant_far.wgsl"), include_str!("plant_far_rule.wgsl"))
}

/// **The far level's knobs** (`CoreLook::far_cover`). Off by default.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FarSettings {
    /// The handover: blocks whose centre voxel spans fewer output pixels than this (its edge,
    /// vertically) are drawn as blocks.
    pub px: f32,
    /// The handover's spread, a fraction of `px`: each block's own limit is `px` times
    /// `1 + band (h - 1/2)`, `h` a hash of its place in `[0, 1)`.
    pub band: f32,
    /// A fragment over no voxel of its block takes the block's first voxel (solid boxes)
    /// instead of being discarded.
    pub fill: bool,
    /// Bricks built at most a frame.
    pub budget: u32,
}

impl Default for FarSettings {
    fn default() -> Self {
        FarSettings { px: 2.0, band: 0.5, fill: false, budget: 256 }
    }
}

/// What the far level held and did (counts for benches and tests).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FarStats {
    /// Frames recorded with the far level on.
    pub frames: u64,
    /// Bricks built in all, in the last frame, at most in a frame.
    pub built: u64,
    pub built_last: u32,
    pub built_max: u32,
    /// Bricks waiting to be built after the last frame.
    pub waiting: u32,
    /// Bricks the journal named in all (changes taken), and full restarts.
    pub changed: u64,
    pub restarts: u64,
    /// Pages allocated, and the bytes of the far buffers.
    pub pages: u32,
    pub bytes: u64,
    /// Of the bricks built, those a change named (not a restart): in all, the frames that
    /// built any, the most in one frame, and the most frames one waited from its change
    /// being taken to its build.
    pub changed_built: u64,
    pub changed_frames: u64,
    pub changed_max: u32,
    pub changed_wait_max: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    view_proj: [[f32; 4]; 4],
    laps: [[f32; 4]; CULL_LAPS],
    n_laps: u32,
    entries: u32,
    px: f32,
    band: f32,
    height: f32,
    list_start: u32,
    list_cap: u32,
    bricks: u32,
    bw: u32,
    bh: u32,
    jobs: u32,
    counting: u32,
}

/// The far draw for one frame: the far buffer (group 1 binding 7 of the far draw) and its
/// indirect arguments (18 vertices, the listed instances; then the counters).
#[derive(Clone, Debug)]
pub(crate) struct FarFrame {
    pub far: wgpu::Buffer,
    pub args: wgpu::Buffer,
}

#[derive(Clone)]
pub(super) struct Pipes {
    build: wgpu::ComputePipeline,
    begin: wgpu::ComputePipeline,
    cull: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
}

impl Pipes {
    pub(super) fn build(gpu: &Gpu) -> Self {
        let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plant far level"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let make = |entry: &str| {
            crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: gpu.disk_pipeline_cache(),
            })
        };
        Self { build: make("far_build"), begin: make("far_begin"), cull: make("far_cull"), finish: make("far_finish") }
    }
}

/// The far level's GPU side, made on its first recorded frame.
struct FarGpu {
    far: wgpu::Buffer,
    bricks: wgpu::Buffer,
    args: wgpu::Buffer,
    params: wgpu::Buffer,
    jobs: wgpu::Buffer,
}

pub(crate) struct FarCover {
    pipes: Pipes,
    grid: (u32, u32, u32),
    journal: Option<crate::wgpu_backend::life_feed::ShadowJournal>,
    seen: Option<u64>,
    /// Each brick with a page, and its page.
    pages: BTreeMap<u32, u32>,
    free: Vec<u32>,
    page_cap: u32,
    /// Bricks to build: each with the least published revision to build it from, the frame
    /// it was queued at and whether a restart queued it.
    queue: BTreeMap<u32, (u64, u64, bool)>,
    /// Bricks to draw as cells from this frame (their table entries cleared first).
    clear: BTreeSet<u32>,
    clear_all: bool,
    gpu: Option<FarGpu>,
    pub(crate) stats: FarStats,
    /// Whether the far cull counts its listed blocks this frame (counting frames).
    pub(crate) counting: bool,
    /// Whether the last frame the plant pass drew used the far level.
    pub(crate) drew: bool,
}

impl FarCover {
    /// The far level of a feed whose brick grid is `grid`; its GPU side comes with its first frame.
    pub(super) fn new(grid: (u32, u32, u32), pipes: &Pipes) -> FarCover {
        FarCover {
            pipes: pipes.clone(),
            grid,
            journal: None,
            seen: None,
            pages: BTreeMap::new(),
            free: Vec::new(),
            page_cap: 0,
            queue: BTreeMap::new(),
            clear: BTreeSet::new(),
            clear_all: true,
            gpu: None,
            stats: FarStats::default(),
            counting: false,
            drew: false,
        }
    }

    fn make_gpu(gpu: &Gpu, grid: (u32, u32, u32)) -> FarGpu {
        let bricks = grid.0 * grid.1 * grid.2;
        let table = storage(gpu, "plant far bricks", (BRICK_HEAD + u64::from(bricks)) * 4, wgpu::BufferUsages::empty());
        gpu.queue.write_buffer(&table, 4, bytemuck::cast_slice(&[grid.0, grid.1]));
        FarGpu {
            far: storage(gpu, "plant far blocks", (STORE + 1) * 4, wgpu::BufferUsages::empty()),
            bricks: table,
            args: storage(gpu, "plant far draw", 16 * 4, wgpu::BufferUsages::INDIRECT),
            params: gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("plant far params"),
                size: std::mem::size_of::<Params>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            jobs: storage(gpu, "plant far jobs", 8, wgpu::BufferUsages::empty()),
        }
    }

    pub(crate) fn grid(&self) -> (u32, u32, u32) {
        self.grid
    }

    /// Take the feed's published changes: the bricks whose claims were resolved draw their
    /// cells from the next frame and wait to be built again (all of them on a new feed or a
    /// revision this level never saw).
    pub(crate) fn sync(&mut self, feed: &LifeFeed) {
        let (id, rev) = feed.far_inputs();
        let restart = self.journal.as_ref().is_none_or(|j| !std::sync::Arc::ptr_eq(j, id)) || feed.brick_grid() != self.grid;
        if !restart && self.seen == Some(rev) {
            return;
        }
        match feed.far_changes(self.seen.filter(|_| !restart)) {
            Some(bricks) => {
                self.stats.changed += bricks.len() as u64;
                for brick in bricks {
                    self.clear.insert(brick);
                    if feed.shadow_page_capacity(brick, 0) > 0 {
                        let since = self.queue.get(&brick).map_or(self.stats.frames, |q| q.1);
                        self.queue.insert(brick, (rev, since, false));
                    } else {
                        self.queue.remove(&brick);
                        if let Some(page) = self.pages.remove(&brick) { self.free.push(page); }
                    }
                }
            }
            None => {
                self.stats.restarts += 1;
                self.clear_all = true;
                self.clear.clear();
                self.free.extend(self.pages.values());
                self.pages.clear();
                self.queue = feed.shadow_pages().map(|b| (b, (rev, self.stats.frames, true))).collect();
            }
        }
        self.journal = Some(id.clone());
        self.seen = Some(rev);
    }

    /// Bricks waiting to be built.
    pub(crate) fn waiting(&self) -> usize {
        self.queue.len()
    }

    /// Room for `pages` pages: a larger far buffer with the built entries copied over (its
    /// head is written after, each frame).
    fn grow(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, pages: u32) {
        if pages <= self.page_cap {
            return;
        }
        let g = self.gpu.as_mut().expect("far level on the GPU");
        let cap = (pages + pages / 4).max(64);
        let entries = u64::from(cap) * PAGE_ENTRIES;
        let words = STORE + entries * ENTRY_WORDS + entries * LIST_PER_ENTRY;
        let far = storage(gpu, "plant far blocks", words * 4, wgpu::BufferUsages::empty());
        let built = u64::from(self.page_cap) * PAGE_ENTRIES * ENTRY_WORDS * 4;
        if built > 0 {
            encoder.copy_buffer_to_buffer(&g.far, STORE * 4, &far, STORE * 4, built);
        }
        g.far = far;
        self.page_cap = cap;
    }

    /// The far level for this frame, recorded into `encoder` before the cell cull: clear the
    /// changed bricks, build up to the budget, then list the blocks that go far on `laps` (the
    /// cell cull's offsets) for `view_proj` at `height` output pixels. `None` (the cell cull
    /// then leaves nothing out) with too many laps or none.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        ld: &LifeDraw,
        view_proj: [[f32; 4]; 4],
        laps: &[[f32; 3]],
        height: f32,
        settings: FarSettings,
    ) -> Option<(FarFrame, FarInput)> {
        if laps.is_empty() || laps.len() > CULL_LAPS || settings.px <= 0.0 {
            return None;
        }
        self.stats.frames += 1;
        let (bw, bh, bd) = self.grid;
        let bricks = bw * bh * bd;
        let table = &self.gpu.get_or_insert_with(|| Self::make_gpu(gpu, self.grid)).bricks;
        if std::mem::take(&mut self.clear_all) {
            encoder.clear_buffer(table, BRICK_HEAD * 4, None);
        }
        for brick in std::mem::take(&mut self.clear) {
            if brick < bricks {
                gpu.queue.write_buffer(table, (BRICK_HEAD + u64::from(brick)) * 4, &[0; 4]);
            }
        }
        // Build: the queue's first bricks whose change the drawn revision has.
        let drawn = ld.out.revision;
        let ready: Vec<u32> = self.queue.iter().filter(|&(_, q)| q.0 <= drawn).map(|(&b, _)| b)
            .take(settings.budget as usize).collect();
        let mut jobs = Vec::with_capacity(ready.len());
        let mut changed = 0;
        for brick in ready {
            if let Some((_, since, false)) = self.queue.remove(&brick) {
                changed += 1;
                self.stats.changed_wait_max = self.stats.changed_wait_max.max(self.stats.frames - since);
            }
            let page = match self.pages.get(&brick) {
                Some(&p) => p,
                None => {
                    let p = self.free.pop().unwrap_or(self.pages.len() as u32);
                    self.pages.insert(brick, p);
                    p
                }
            };
            jobs.push([brick, page]);
        }
        let used = self.pages.values().copied().max().map_or(0, |p| p + 1);
        self.grow(gpu, encoder, used);
        let g = self.gpu.as_mut().expect("far level on the GPU");
        let entries = self.page_cap * PAGE_ENTRIES as u32;
        let list_start = STORE + u64::from(entries) * ENTRY_WORDS;
        let list_cap = (u64::from(entries) * LIST_PER_ENTRY) as u32;
        let mut lap_rows = [[0.0f32; 4]; CULL_LAPS];
        let mut lap_words = [0u32; 2 * CULL_LAPS];
        for (j, l) in laps.iter().enumerate() {
            lap_rows[j] = [l[0], l[1], l[2], 0.0];
            lap_words[2 * j] = l[0].to_bits();
            lap_words[2 * j + 1] = l[2].to_bits();
        }
        let params = Params {
            view_proj,
            laps: lap_rows,
            n_laps: laps.len() as u32,
            entries,
            px: settings.px,
            band: settings.band,
            height,
            list_start: list_start as u32,
            list_cap,
            bricks,
            bw,
            bh,
            jobs: jobs.len() as u32,
            counting: u32::from(self.counting),
        };
        gpu.queue.write_buffer(&g.params, 0, bytemuck::bytes_of(&params));
        let mut head = vec![list_start as u32, entries, list_cap, 0];
        head.extend_from_slice(&lap_words);
        gpu.queue.write_buffer(&g.far, 0, bytemuck::cast_slice(&head));
        self.stats.built += jobs.len() as u64;
        self.stats.built_last = jobs.len() as u32;
        self.stats.built_max = self.stats.built_max.max(jobs.len() as u32);
        self.stats.changed_built += u64::from(changed);
        self.stats.changed_frames += u64::from(changed > 0);
        self.stats.changed_max = self.stats.changed_max.max(changed);
        self.stats.waiting = self.queue.len() as u32;
        self.stats.pages = self.pages.len() as u32;
        let bind = |pipe: &wgpu::ComputePipeline, label: &str, entries: &[(u32, &wgpu::Buffer)]| {
            crate::wgpu_backend::life_feed::bind(gpu, pipe, label, entries)
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("plant far level"), timestamp_writes: None });
        if !jobs.is_empty() {
            let bytes = (jobs.len() * 8) as u64;
            if bytes > g.jobs.size() {
                g.jobs = storage(gpu, "plant far jobs", bytes.next_power_of_two(), wgpu::BufferUsages::empty());
            }
            gpu.queue.write_buffer(&g.jobs, 0, bytemuck::cast_slice(&jobs));
            let group = bind(&self.pipes.build, "plant far build", &[
                (0, &g.params), (1, &ld.out.bins.offsets), (2, &ld.out.bins.cells), (3, &ld.out.cells),
                (4, &g.jobs), (5, &g.far), (6, &g.bricks),
            ]);
            pass.set_pipeline(&self.pipes.build);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(jobs.len() as u32, 1, 1);
        }
        let group = bind(&self.pipes.begin, "plant far begin", &[(6, &g.bricks), (7, &g.args)]);
        pass.set_pipeline(&self.pipes.begin);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        if entries > 0 {
            let group = bind(&self.pipes.cull, "plant far cull", &[(0, &g.params), (5, &g.far), (6, &g.bricks), (7, &g.args)]);
            pass.set_pipeline(&self.pipes.cull);
            pass.set_bind_group(0, &group, &[]);
            let groups = entries.div_ceil(64);
            let gx = groups.min(65535);
            pass.dispatch_workgroups(gx, groups.div_ceil(gx), 1);
        }
        let group = bind(&self.pipes.finish, "plant far finish", &[(0, &g.params), (6, &g.bricks), (7, &g.args)]);
        pass.set_pipeline(&self.pipes.finish);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        drop(pass);
        self.stats.bytes = g.far.size() + g.bricks.size() + g.args.size() + g.jobs.size() + g.params.size();
        let input = FarInput { bricks: g.bricks.clone(), px: settings.px, band: settings.band, height };
        Some((FarFrame { far: g.far.clone(), args: g.args.clone() }, input))
    }

    /// The last frame's far cull counters (waits on the GPU): the instances listed, whether
    /// the list ran out of room, the instances by the render pixels a voxel at the block's
    /// centre spans (under 1, 1 to 2, 2 to 4, 4 and over), and the voxels they stand for.
    pub(crate) fn counts(&self, gpu: &Gpu) -> Result<[u32; 8]> {
        let Some(g) = &self.gpu else { return Ok([0; 8]) };
        let w = crate::wgpu_backend::life_feed::read_words(gpu, &g.args, 40)?;
        Ok([w[1], w[4], w[5], w[6], w[7], w[8], w[9], 0])
    }

    /// The brick table's word for `brick` (tests; waits on the GPU): its page plus one, 0 unbuilt.
    #[cfg(test)]
    pub(crate) fn brick_word(&self, gpu: &Gpu, brick: u32) -> Result<u32> {
        let g = self.gpu.as_ref().expect("far level on the GPU");
        let w = crate::wgpu_backend::life_feed::read_words(gpu, &g.bricks, (BRICK_HEAD + u64::from(brick) + 1) * 4)?;
        Ok(w[(BRICK_HEAD + u64::from(brick)) as usize])
    }

    /// Brick `brick`'s built entries (tests; waits on the GPU): each occupied block's least
    /// voxel, its mask and its eight cell indices.
    #[cfg(test)]
    pub(crate) fn entries_of(&self, gpu: &Gpu, brick: u32) -> Result<Vec<([u32; 3], u32, [u32; 8])>> {
        let Some(&page) = self.pages.get(&brick) else { return Ok(Vec::new()) };
        let g = self.gpu.as_ref().expect("far level on the GPU");
        let words = crate::wgpu_backend::life_feed::read_words(gpu, &g.far, g.far.size())?;
        let mut out = Vec::new();
        for e in 0..PAGE_ENTRIES {
            let at = (STORE + (u64::from(page) * PAGE_ENTRIES + e) * ENTRY_WORDS) as usize;
            let w = &words[at..at + 8];
            if w[1] & 255 == 0 { continue; }
            out.push(([w[0] & 4095, (w[0] >> 12) & 1023, w[0] >> 22], w[1] & 255, unpack(w[2..8].try_into().unwrap())));
        }
        Ok(out)
    }
}

/// Eight 24-bit indices from six words (`far_build`'s packing).
#[cfg(test)]
pub(crate) fn unpack(w: [u32; 6]) -> [u32; 8] {
    std::array::from_fn(|s| {
        let bit = 24 * (s & 3);
        let word = 3 * (s >> 2) + bit / 32;
        let shift = bit % 32;
        let mut v = w[word] >> shift;
        if shift > 8 { v |= w[word + 1] << (32 - shift); }
        v & 0xFF_FFFF
    })
}

fn storage(gpu: &Gpu, label: &str, size: u64, extra: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16).next_multiple_of(4),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC | extra,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::unpack;

    #[test]
    fn far_indices_unpack_as_the_build_packs_them() {
        let idx: [u32; 8] = [0xABCDEF, 1, 0xFFFFFF, 0x123456, 0, 0x800000, 0x7FFFFF, 42];
        // `far_build`'s words.
        let w = [
            idx[0] | (idx[1] << 24), (idx[1] >> 8) | (idx[2] << 16), (idx[2] >> 16) | (idx[3] << 8),
            idx[4] | (idx[5] << 24), (idx[5] >> 8) | (idx[6] << 16), (idx[6] >> 16) | (idx[7] << 8),
        ];
        assert_eq!(unpack(w), idx);
    }
}
