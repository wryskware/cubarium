//! Cache the effective light texel at the same coordinates as the terrain.
//! The mesher and scrubber keep their terrain-only input.
use super::{filled, plant_meter};
use super::super::{Gpu, upload::Upload, world_feed::WorldFeed};
use anyhow::Result;

pub(super) struct PlantResolve {
    pub view: wgpu::TextureView,
    pipeline: wgpu::ComputePipeline,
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
        Self { view: texture.create_view(&Default::default()), pipeline }
    }

    pub fn record(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, world: &WorldFeed,
        terrain: &wgpu::Texture, atlas: &wgpu::TextureView, canopy: &wgpu::Texture, lit: bool,
        whole: bool, pages: &[u32], hierarchy: Option<(&wgpu::TextureView,&wgpu::TextureView)>,
        upload: &mut Upload<'_>) -> Result<()> {
        let params = filled(gpu, "resolve light params", bytemuck::cast_slice(&[whole as u32, lit as u32, 0, 0]),
            wgpu::BufferUsages::UNIFORM)?;
        let terrain_view = terrain.create_view(&Default::default());
        let canopy_view = canopy.create_view(&Default::default());
        let dispatch = |encoder: &mut wgpu::CommandEncoder, list: &wgpu::Buffer, count: Option<u32>| {
            let mut entries: Vec<_> = [&terrain_view, atlas, &canopy_view, &self.view].into_iter()
                .enumerate().map(|(i, v)| wgpu::BindGroupEntry { binding: i as u32,
                    resource: wgpu::BindingResource::TextureView(v) }).collect();
            entries.push(wgpu::BindGroupEntry { binding: 4, resource: list.as_entire_binding() });
            entries.push(wgpu::BindGroupEntry { binding: 5, resource: params.as_entire_binding() });
            let group = gpu.bind_group(&wgpu::BindGroupDescriptor { label: Some("resolve light voxels"),
                layout: &self.pipeline.get_bind_group_layout(0), entries: &entries });
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            if let Some(n) = count {
                let x = n.min(gpu.device.limits().max_compute_workgroups_per_dimension);
                pass.dispatch_workgroups(x,n.div_ceil(x),1);
            } else {
                pass.dispatch_workgroups_indirect(world.compose_grid(), 0);
            }
        };
        dispatch(encoder, world.composed(), whole.then(|| world.bricks()));
        if let Some(levels) = hierarchy {
            world.record_hierarchy(gpu, encoder, upload, self.view.texture(), levels, whole)?;
        }
        if !whole && !pages.is_empty() {
            let meter = plant_meter::Sample::begin(gpu, encoder, "resolve");
            let mut words = vec![0; 8];
            words[1] = pages.len() as u32;
            words.extend_from_slice(pages);
            let list = filled(gpu, "resolve plant pages", bytemuck::cast_slice(&words), wgpu::BufferUsages::STORAGE)?;
            dispatch(encoder, &list, Some(words[1]));
            if let Some(levels) = hierarchy {
                world.hierarchy_list(gpu, encoder, upload, self.view.texture(), levels, false, &list, Some(words[1]))?;
            }
            if let Some(m) = meter { m.finish(gpu, encoder, pages.len()); }
        }
        Ok(())
    }
}
