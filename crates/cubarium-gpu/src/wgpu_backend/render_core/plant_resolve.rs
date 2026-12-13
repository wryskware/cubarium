//! Cache the effective light texel at the same coordinates as the terrain.
//! The mesher and scrubber keep their terrain-only input.
use super::{plant_meter, uniform, JobBuffer};
use super::super::{Gpu, upload::Upload, world_feed::WorldFeed};
use anyhow::Result;

pub(super) struct PlantResolve {
    pub view: wgpu::TextureView,
    pipeline: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    pages: JobBuffer,
    composed_group: Option<ResolveGroup>,
    pages_group: Option<ResolveGroup>,
}

struct ResolveGroup {
    terrain: wgpu::TextureView,
    canopy: wgpu::TextureView,
    atlas: wgpu::TextureView,
    list: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl PlantResolve {
    pub fn new(gpu: &Gpu, (width,height,depth): (u32,u32,u32)) -> Self {
        let texture = gpu.texture("resolved light voxels",
            wgpu::Extent3d { width, height, depth_or_array_layers: depth }, wgpu::TextureDimension::D3,
            wgpu::TextureFormat::Rgba8Uint, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING);
        let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor { label: Some("resolve light"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../../shaders/plant_resolve.wgsl").into()) });
        let pipeline = crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
            label: Some("resolve plant light"), layout: None, module: &module, entry_point: Some("resolve"),
            compilation_options: Default::default(), cache: gpu.disk_pipeline_cache(),
        });
        Self { view: texture.create_view(&Default::default()), pipeline,
            params: uniform(gpu, "resolve light params", 16), pages: JobBuffer::default(),
            composed_group: None, pages_group: None }
    }

    pub fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, world: &WorldFeed,
        terrain: &wgpu::Texture, atlas: &wgpu::TextureView, canopy: &wgpu::Texture, lit: bool,
        whole: bool, pages: &[u32], hierarchy: Option<(&wgpu::TextureView,&wgpu::TextureView)>,
        upload: &mut Upload<'_>) -> Result<()> {
        upload.bytes(encoder, &self.params, 0, bytemuck::cast_slice(&[whole as u32, lit as u32, 0, 0]))?;
        let dispatch = |encoder: &mut wgpu::CommandEncoder, cache: &mut Option<ResolveGroup>,
                        list: &wgpu::Buffer, count: Option<u32>| {
            if cache.as_ref().is_none_or(|g| g.terrain.texture() != terrain || g.canopy.texture() != canopy
                || &g.atlas != atlas || &g.list != list) {
                let terrain = terrain.create_view(&Default::default());
                let canopy = canopy.create_view(&Default::default());
                let [t, a, c, out] = [&terrain, atlas, &canopy, &self.view].map(wgpu::BindingResource::TextureView);
                let resources = [t, a, c, out, list.as_entire_binding(), self.params.as_entire_binding()];
                let entries: Vec<_> = resources.into_iter().enumerate().map(|(i, resource)|
                    wgpu::BindGroupEntry { binding: i as u32, resource }).collect();
                let group = gpu.bind_group(&wgpu::BindGroupDescriptor { label: Some("resolve light voxels"),
                    layout: &self.pipeline.get_bind_group_layout(0), entries: &entries });
                *cache = Some(ResolveGroup { terrain, canopy, atlas: atlas.clone(), list: list.clone(), group });
            }
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &cache.as_ref().unwrap().group, &[]);
            if let Some(n) = count {
                let x = n.min(gpu.device.limits().max_compute_workgroups_per_dimension);
                pass.dispatch_workgroups(x,n.div_ceil(x),1);
            } else {
                pass.dispatch_workgroups_indirect(world.compose_grid(), 0);
            }
        };
        // FEED-PACE: a frame without a compose has no composed bricks to follow.
        if whole || world.composed_live() {
            dispatch(encoder, &mut self.composed_group, world.composed(), whole.then(|| world.bricks()));
            if let Some(levels) = hierarchy {
                world.record_hierarchy(gpu, encoder, upload, self.view.texture(), levels, whole)?;
            }
        }
        if !whole && !pages.is_empty() {
            let meter = plant_meter::Sample::begin(gpu, encoder, "resolve");
            let n = pages.len() as u32;
            let list = self.pages.reserve(gpu, "resolve plant pages", 32 + 4 * u64::from(n));
            upload.bytes(encoder, list, 0, bytemuck::cast_slice(&[0, n, 0, 0, 0, 0, 0, 0]))?;
            upload.bytes(encoder, list, 32, bytemuck::cast_slice(pages))?;
            dispatch(encoder, &mut self.pages_group, list, Some(n));
            if let Some(levels) = hierarchy {
                world.hierarchy_list(gpu, encoder, upload, self.view.texture(), levels, false, list, Some(n))?;
            }
            if let Some(m) = meter { m.finish(gpu, encoder, pages.len()); }
        }
        Ok(())
    }
}
