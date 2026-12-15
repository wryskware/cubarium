//! Sparse light pages belonging to one feed world. Only the published life front
//! is read. Queue order retires old atlas views with their submitted draws.
use super::*;
use std::collections::{BTreeSet, HashSet};

/// The atlas's row width in words (`world.wgsl`'s `lightWord` reads it as a constant).
pub const ATLAS_WIDTH: u32 = 4096;

/// The bricks holding a canopy-dependent mark to resolve again, added to `pages` (sorted and
/// deduplicated when any were added): every one when the light changed, else those in a
/// changed brick column (`columns` sorted; brick b's column is x + bw z, `grid` = (bw, bh)).
/// PRES-PROF: a few changed columns look up their own bricks rather than every marked brick
/// in the world being tested against them each frame.
fn canopy_pages(marks: &HashMap<u32, HashSet<u32>>, columns: &[u32], (bw, bh): (u32, u32), light_changed: bool, pages: &mut Vec<u32>) {
    if !light_changed && columns.is_empty() {
        return;
    }
    if !light_changed && columns.len() * bh as usize <= marks.len() {
        for &c in columns {
            let (x, z) = (c % bw, c / bw);
            pages.extend((0..bh).map(|y| (z * bh + y) * bw + x).filter(|b| marks.contains_key(b)));
        }
    } else {
        pages.extend(marks.keys().copied().filter(|b|
            light_changed || columns.binary_search(&(b % bw + bw * (b / (bw * bh)))).is_ok()));
    }
    pages.sort_unstable();
    pages.dedup();
}

pub struct PlantOccupancy {
    dims: (u32, u32, u32),
    atlas: wgpu::Texture,
    view: wgpu::TextureView,
    pipe: wgpu::ComputePipeline,
    resolve: super::plant_resolve::PlantResolve,
    published: Vec<u32>,
    dims_buf: Option<wgpu::Buffer>,
    jobs: JobBuffer,
    group: Option<OccupancyGroup>,
    last_lit: Option<bool>,
    pages: BTreeMap<u32, u32>,
    slots: Spans,
    canopy_marks: HashMap<u32, HashSet<u32>>,
    changed: BTreeSet<u32>,
}

struct OccupancyGroup {
    buffers: [wgpu::Buffer; 4],
    group: wgpu::BindGroup,
}

fn texture(gpu: &Gpu, width: u32, height: u32) -> wgpu::Texture {
    gpu.texture("plant light pages", wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        wgpu::TextureDimension::D2, wgpu::TextureFormat::Rg32Uint,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST)
}

impl PlantOccupancy {
    pub(crate) const SOURCE: &str = concat!(
        include_str!("../../../shaders/plant_occupancy.wgsl"),
        "\n",
        include_str!("../../../shaders/feed_marks.wgsl"),
    );

    pub fn new(gpu: &Gpu, dims: (u32, u32, u32)) -> Self {
        let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plant light occupancy"), source: wgpu::ShaderSource::Wgsl(Self::SOURCE.into()),
        });
        let pipe = crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
            label: Some("publish plant light pages"), layout: None, module: &module, entry_point: Some("publish"),
            compilation_options: Default::default(), cache: gpu.disk_pipeline_cache(),
        });
        let atlas = texture(gpu, 1, 1);
        let view = atlas.create_view(&Default::default());
        Self { dims, atlas, view, pipe, resolve: super::plant_resolve::PlantResolve::new(gpu, dims),
            published: Vec::new(), dims_buf: None, jobs: JobBuffer::default(), group: None, last_lit: None, pages: Default::default(), slots: Default::default(),
            canopy_marks: Default::default(), changed: Default::default() }
    }

    pub fn view(&self) -> &wgpu::TextureView { &self.view }

    pub fn texture(&self) -> &wgpu::Texture { &self.atlas }

    pub fn resolved(&self) -> &wgpu::TextureView { &self.resolve.view }

    /// Resolve exactly the terrain bricks just composed and the changed plant pages.
    /// Canopy-dependent marks can also live below the edited plant's page.
    pub fn resolve(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder,
        world: &super::super::world_feed::WorldFeed, terrain: &wgpu::Texture,
        canopy: &wgpu::Texture, lit: bool, columns: &[u32], whole: bool,
        hierarchy: Option<(&wgpu::TextureView, &wgpu::TextureView)>,
        upload: &mut super::super::upload::Upload<'_>) -> Result<()> {
        let (w,h,_) = self.dims;
        let (bw,bh) = (w.div_ceil(8),h.div_ceil(8));
        let mut pages = self.published.clone();
        let light_changed = self.last_lit.replace(lit) != Some(lit);
        canopy_pages(&self.canopy_marks, columns, (bw, bh), light_changed, &mut pages);
        self.resolve.record(gpu, encoder, world, terrain, &self.view, canopy, lit, whole,
            &pages, hierarchy, upload)
    }

    /// A mark can mask a winner, or take its shade from the live canopy even on
    /// a page with no stands. Track only those latter marks for page residency.
    pub fn marks(&mut self, whole: bool, cells: &[u32], words: &[u32]) {
        if whole {
            self.changed.extend(self.pages.keys());
            self.canopy_marks.clear();
        }
        let (w,h,_) = self.dims;
        for (&cell, &word) in cells.iter().zip(words) {
            let b = crate::voxel::brick_of(w,h,cell % w,(cell / w) % h,cell / (w*h));
            self.changed.insert(b);
            if word & (5 << 24) == 5 << 24 {
                self.canopy_marks.entry(b).or_default().insert(cell);
            } else if let Some(marks) = self.canopy_marks.get_mut(&b) {
                marks.remove(&cell);
                if marks.is_empty() { self.canopy_marks.remove(&b); }
            }
        }
    }

    /// FEED-STEP: **nothing to publish or resolve** beyond the life's last update: no page
    /// held back for a later [`Self::record`] and the light mode the last resolve had.
    pub fn quiet(&self, lit: bool) -> bool {
        self.changed.is_empty() && self.last_lit == Some(lit)
    }

    /// Keep this frame's dirty pages for a later [`Self::record`]: a frame that cannot
    /// publish yet (a load's lanes still going up) would otherwise lose them to the next
    /// expansion, which starts a new update.
    pub fn carry(&mut self, feed: &LifeFeed) {
        self.changed.extend(&feed.last_plant_update().dirty_pages);
    }

    /// Publish after canopy/plant bytes. Geometry, appearances, and terrain
    /// changes affecting crown counts all reach the same page set here.
    pub fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, feed: &LifeFeed,
        marks: &wgpu::Buffer) -> Result<usize> {
        self.published.clear();
        let update = feed.last_plant_update();
        let mut dirty = std::mem::take(&mut self.changed);
        dirty.extend(&update.dirty_pages);
        if dirty.is_empty() { return Ok(0); }
        let (bw,bh,bd) = feed.brick_grid;
        let bricks = bw * bh * bd;
        let data = bricks.next_multiple_of(512);
        let meter = plant_meter::Sample::begin(gpu, encoder, "occupancy");
        let mut jobs = Vec::new();
        for b in dirty {
            let resident = feed.ranges.pages.contains_key(&b) || self.canopy_marks.contains_key(&b);
            let address = if resident {
                let slot = self.pages.entry(b).or_insert_with(|| self.slots.alloc(1));
                data + *slot * 512
            } else if let Some(slot) = self.pages.remove(&b) {
                self.slots.release(slot, 1);
                0
            } else { continue };
            self.published.push(b);
            jobs.push([b, address, 0, 0]);
        }
        if jobs.is_empty() { return Ok(0); }
        let count = jobs.len();
        let limit = gpu.device.limits().max_texture_dimension_2d;
        // The shaders' readers take this width as a constant (`world.wgsl`'s `lightWord`), a
        // power of two for a shift and mask.
        let width = ATLAS_WIDTH;
        anyhow::ensure!(limit >= width, "plant light atlas needs {width}-texel rows, limit {limit}");
        let rows = (data + 512 * self.slots.top).div_ceil(width);
        if self.atlas.width() != width || rows > self.atlas.height() {
            anyhow::ensure!(rows <= limit, "plant light atlas needs {rows} rows, limit {limit}");
            let new = texture(gpu, width, rows.saturating_add(rows / 4).min(limit));
            if self.atlas.width() == width {
                encoder.copy_texture_to_texture(self.atlas.as_image_copy(), new.as_image_copy(), self.atlas.size());
            }
            self.view = new.create_view(&Default::default());
            self.atlas = new;
            self.group = None;
        }
        let (w,h,d) = self.dims;
        if self.dims_buf.is_none() {
            self.dims_buf = Some(filled(gpu, "plant light dimensions", bytemuck::cast_slice(&[w,h,d,0]), wgpu::BufferUsages::UNIFORM)?);
        }
        for chunk in jobs.chunks(gpu.device.limits().max_compute_workgroups_per_dimension as usize) {
            let bytes = bytemuck::cast_slice(chunk);
            let list = self.jobs.reserve(gpu, "plant light page updates", bytes.len() as u64);
            let mut staging = Staging::default();
            staging.put(bytes, list);
            staging.record(gpu, encoder)?;
            let key = [list, &feed.bins, &feed.bin_cells, marks];
            if self.group.as_ref().is_none_or(|g| g.buffers.each_ref() != key) {
                let buffers = [self.dims_buf.as_ref().unwrap(), list, &feed.bins, &feed.bin_cells, marks];
                let mut entries: Vec<_> = buffers.iter().enumerate().map(|(i,b)| wgpu::BindGroupEntry {
                    binding: i as u32, resource: b.as_entire_binding(),
                }).collect();
                entries.push(wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&self.view) });
                let group = gpu.bind_group(&wgpu::BindGroupDescriptor { label: Some("plant light pages"),
                    layout: &self.pipe.get_bind_group_layout(0), entries: &entries });
                self.group = Some(OccupancyGroup { buffers: key.map(Clone::clone), group });
            }
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("publish plant light pages"), timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipe);
            pass.set_bind_group(0,&self.group.as_ref().unwrap().group,&[]);
            pass.dispatch_workgroups(chunk.len() as u32,1,1);
        }
        if let Some(m) = meter { m.finish(gpu, encoder, count); }
        Ok(count)
    }
}

#[cfg(test)]
mod pres_prof_tests {
    use super::*;

    /// PRES-PROF: looking the changed columns' bricks up finds the pages the whole scan finds.
    #[test]
    fn changed_columns_find_the_same_marked_bricks_as_the_whole_scan() {
        let (bw, bh, bd) = (8u32, 4u32, 6u32);
        let mut marks: HashMap<u32, HashSet<u32>> = HashMap::default();
        for b in (0..bw * bh * bd).filter(|b| b % 3 == 0 || b % 7 == 1) {
            marks.entry(b).or_default().insert(b * 10);
        }
        let column = |b: u32| b % bw + bw * (b / (bw * bh));
        let whole = |columns: &[u32]| {
            let mut v: Vec<u32> = marks.keys().copied().filter(|b| columns.contains(&column(*b))).collect();
            v.sort_unstable();
            v
        };
        for columns in [vec![0u32], vec![3, 9, 17, 40], vec![5, 6, 7]] {
            let mut pages = Vec::new();
            canopy_pages(&marks, &columns, (bw, bh), false, &mut pages);
            assert!(columns.len() * bh as usize <= marks.len(), "the lookup path is taken");
            assert_eq!(pages, whole(&columns), "columns {columns:?}");
        }
        let mut all = Vec::new();
        canopy_pages(&marks, &[], (bw, bh), true, &mut all);
        assert_eq!(all.len(), marks.len(), "a light change resolves every marked brick");
        let mut none = vec![2];
        canopy_pages(&marks, &[], (bw, bh), false, &mut none);
        assert_eq!(none, vec![2], "nothing changed: nothing added");
    }
}
