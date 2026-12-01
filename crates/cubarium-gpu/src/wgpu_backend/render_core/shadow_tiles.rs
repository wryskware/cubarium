//! A retained plant-only depth map. Each sun projection has its own reverse
//! index from receiver tiles to source bricks. Removing a brick dirties the
//! same tiles as inserting it, including the copies across either seam.
use super::*;
use crate::wgpu_backend::life_feed::LifeFeed;
use std::collections::{BTreeMap, BTreeSet};
use crate::wgpu_backend::render_core::{CoreLook, SunPath, fine_sun};
use fine_sun::{MAP, MAP_FORMAT};
use super::raster_sun::{Frame, depth_pass};

const TILE: u32 = 128;
const ROW: u32 = MAP / TILE;
const TILES: usize = (ROW * ROW) as usize;
type Dims = (u32, u32, u32);
type Member = (u32, i32, i32);

pub(crate) fn source() -> Result<String> {
    Ok(format!("{}\n{}", shader::compose("world.wgsl")?, include_str!("cached_plant.wgsl")))
}

struct Epoch {
    frame: Frame,
    map: wgpu::Texture,
    view: wgpu::TextureView,
    tiles: Vec<BTreeSet<Member>>,
    dirty: Vec<bool>,
    blank: Vec<bool>,
    cursor: usize,
}

fn tile_range(lo: f32, hi: f32, origin: f32, scale: f32) -> std::ops::Range<i32> {
    let tile = |x: f32| (x - origin) * scale / TILE as f32;
    tile(lo).floor() as i32 .. tile(hi).ceil() as i32
}

impl Epoch {
    fn new(gpu: &Gpu, frame: Frame, dims: Dims, pages: &BTreeMap<u32, u32>) -> Self {
        let map = gpu.texture("retained plant depths", wgpu::Extent3d { width: MAP, height: MAP, depth_or_array_layers: 1 },
            wgpu::TextureDimension::D2, MAP_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let mut e = Self { frame, view: map.create_view(&Default::default()), map, tiles: vec![BTreeSet::new(); TILES],
            dirty: vec![false; TILES], blank: vec![true; TILES], cursor: 0 };
        for &id in pages.keys() { e.touch(id, true, dims); }
        e
    }

    fn touch(&mut self, brick: u32, present: bool, (w,h,d): Dims) {
        let win = self.frame.window.unwrap();
        let bw = w.div_ceil(8);
        let bh = h.div_ceil(8);
        let x = (brick % bw * 8) as f32;
        let y = (brick / bw % bh * 8) as f32;
        let z = (brick / bw / bh * 8) as f32;
        let axis = |v: f32, slope: f32, period: u32, lap: i32, origin, scale| {
            let base = v + lap as f32 * period as f32 - slope * y;
            let a = tile_range(base - (8. * slope).max(0.), base + 8. - (8. * slope).min(0.), origin, scale);
            a.start.max(0)..a.end.min(ROW as i32)
        };
        for &(lx,lz) in &self.frame.laps {
            let xs = axis(x, win.a, w, lx, win.x0, win.kx);
            let zs = axis(z, win.b, d, lz, win.z0, win.kz);
            for tz in zs {
                for tx in xs.clone() {
                    let i = (tz * ROW as i32 + tx) as usize;
                    let key = (brick,lx,lz);
                    if present { self.tiles[i].insert(key); } else { self.tiles[i].remove(&key); }
                    self.dirty[i] = true;
                }
            }
        }
    }

    fn visible(&self, view: &CoreView, (_,h,d): Dims, torus: bool) -> Vec<bool> {
        let win = self.frame.window.unwrap();
        let mut result = vec![false; TILES];
        let Some((xs,zs)) = crate::wgpu_backend::mesh_core::projected_extents(view, h as f32,
            (!torus).then_some(d as f32), 1., [win.a,win.b]) else { return result; };
        let indices = |span: [f64;2], origin, scale, wraps| {
            let r = tile_range(span[0] as f32, span[1] as f32, origin, scale);
            if wraps {
                (r.start..r.end.min(r.start.saturating_add(ROW as i32))).map(|i| i.rem_euclid(ROW as i32)).collect::<Vec<_>>()
            } else { (r.start.max(0)..r.end.min(ROW as i32)).collect() }
        };
        let x = indices(xs,win.x0,win.kx,true);
        for z in indices(zs,win.z0,win.kz,torus) {
            for &tx in &x { result[(z * ROW as i32 + tx) as usize] = true; }
        }
        result
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    feed: Option<wgpu::Buffer>,
    records: Option<wgpu::Buffer>,
    revision: Option<u64>,
    excluded: u32,
    pages: BTreeMap<u32,u32>,
    front: Option<Epoch>,
    back: Option<Epoch>,
    settings: Option<(i32,bool)>,
    pipes: Option<Pipes>,
}

impl Cache {
    pub(crate) fn sync(&mut self, feed: &LifeFeed, dims: Dims, mask: u32) {
        let (id,rev,records) = feed.shadow_inputs();
        self.records = Some(records.clone());
        let reset = self.feed.as_ref() != Some(id) || self.excluded != mask;
        if !reset && self.revision == Some(rev) { return; }
        let update = feed.last_plant_update();
        let full = reset || self.revision.and_then(|v| v.checked_add(1)) != Some(rev)
            || (update.claim_pages.is_empty() && update.geometry_slots == 0 && update.appearance_slots == 0);
        if full {
            self.front = None;
            self.back = None;
            self.pages.clear();
        }
        let mut change = |brick| {
            let n = feed.shadow_page_capacity(brick,mask);
            let old = self.pages.remove(&brick);
            if n != 0 { self.pages.insert(brick,n); }
            if old.is_some() || n != 0 {
                for e in self.front.iter_mut().chain(&mut self.back) { e.touch(brick,n != 0,dims); }
            }
        };
        if full { feed.shadow_pages().for_each(change); }
        else { for &brick in &update.claim_pages { change(brick); } }
        self.feed = Some(id.clone());
        self.excluded = mask;
        self.revision = Some(rev);
    }

    pub(crate) fn invalidate(&mut self) {
        for e in self.front.iter_mut().chain(&mut self.back) {
            for (i,tile) in e.tiles.iter().enumerate() { if !tile.is_empty() { e.dirty[i] = true; } }
        }
    }

    pub(in crate::wgpu_backend::render_core) fn update(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, renderer: &VoxelRenderer,
        world: &wgpu::BindGroup, life: &Life, view: &CoreView, requested: &Frame, look: CoreLook, top: i32)
        -> Result<(Frame, wgpu::Texture, Counts)> {
        let dims = life.world_size;
        let filtered = matches!(look.sun, SunPath::Cached { filtered: true, .. });
        if self.settings != Some((top,filtered)) {
            self.front = None;
            self.back = None;
            self.settings = Some((top,filtered));
        }
        let desired = requested.window.unwrap();
        let front = self.front.get_or_insert_with(|| Epoch::new(gpu,requested.clone(),dims,&self.pages));
        let old = front.frame.window.unwrap();
        let drift = ((old.a-desired.a).abs()*old.kx).max((old.b-desired.b).abs()*old.kz) * dims.1 as f32;
        if self.back.is_none() && drift > look.shadow_drift_texels.max(0.) {
            self.back = Some(Epoch::new(gpu,requested.clone(),dims,&self.pages));
        }
        if self.pipes.is_none() { self.pipes = Some(Pipes::new(gpu,renderer)?); }
        let p = self.pipes.as_ref().unwrap();
        let mut counts = Counts::default();
        let cap = (look.shadow_tiles_per_frame as usize).clamp(1,TILES-1);
        let mut budget = cap;
        let mut swap = false;
        // Give the new projection a share even during continuous flora changes.
        for (building,e) in self.back.iter_mut().map(|e| (true,e)).chain(self.front.iter_mut().map(|e| (false,e))) {
            let visible = e.visible(view,dims,life.wrap_z);
            let allowance = if building { cap.div_ceil(2) } else { budget };
            let before = counts.tiles;
            p.paint(gpu,enc,e,&self.pages,life,self.records.as_ref(),world,visible.as_slice(),
                allowance,self.excluded,top,filtered,&mut counts)?;
            budget -= counts.tiles-before;
            if building { swap = visible.iter().zip(&e.dirty).all(|(v,d)| !(*v && *d)); }
        }
        if swap { self.front = self.back.take(); }
        let front = self.front.as_ref().unwrap();
        let mut frame = front.frame.clone();
        if filtered {
            frame.mode = 4;
            frame.window.as_mut().unwrap().strength = ((renderer.world_sun()[1]-fine_sun::LOW_SUN)
                / (fine_sun::LOW_SUN_FULL-fine_sun::LOW_SUN)).clamp(0.,1.);
        }
        Ok((frame,front.map.clone(),counts))
    }
}

#[derive(Default,Debug)]
pub(crate) struct Counts { pub tiles: usize, pub blocks: usize, pub clears: usize }

struct Pipes { draw: wgpu::RenderPipeline, clear: wgpu::RenderPipeline, data: wgpu::BindGroupLayout }
impl Pipes {
    fn new(gpu: &Gpu, r: &VoxelRenderer) -> Result<Self> {
        let src = source()?;
        let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("retained plant casters"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let data = layout(gpu,"plant claim pages",&(0..4).map(storage_entry).collect::<Vec<_>>());
        let build = |clear| {
            let groups = [Some(r.world_layout()),Some(&data)];
            let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("plant shadow tile"), bind_group_layouts: if clear { &[] } else { &groups },
                immediate_size: if clear { 0 } else { 48 } });
            let blocks = [Some(wgpu::VertexBufferLayout { array_stride: 16, step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Sint32x4] })];
            crate::pipeline_cache::render_pipeline(&gpu.device,&wgpu::RenderPipelineDescriptor {
                label: Some("plant shadow tile"), layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some(if clear { "clearShadowTile" } else { "cachedPlant" }),
                    buffers: if clear { &[] } else { &blocks }, compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &[("WRAP_Z", f64::from(r.params().wrap_z))], ..Default::default()
                    } },
                primitive: Default::default(), depth_stencil: Some(wgpu::DepthStencilState { format: MAP_FORMAT,
                    depth_write_enabled: Some(true), depth_compare: Some(if clear { wgpu::CompareFunction::Always } else { wgpu::CompareFunction::Greater }),
                    stencil: Default::default(), bias: Default::default() }),
                fragment: None, multisample: Default::default(), multiview_mask: None, cache: gpu.disk_pipeline_cache() })
        };
        Ok(Self { draw: build(false), clear: build(true), data })
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(&self,gpu: &Gpu,enc: &mut wgpu::CommandEncoder,e: &mut Epoch,pages: &BTreeMap<u32,u32>,
        life: &Life, records: Option<&wgpu::Buffer>, world: &wgpu::BindGroup, visible: &[bool], budget: usize,
        excluded: u32, top: i32, filtered: bool, counts: &mut Counts) -> Result<()> {
        let mut clear = Vec::new();
        let mut draws = Vec::new();
        let mut blocks = Vec::<[i32;4]>::new();
        let mut next = e.cursor;
        for offset in 0..TILES {
            let i = (e.cursor+offset)%TILES;
            if !visible[i] || !e.dirty[i] { continue; }
            if !e.blank[i] { clear.push(i); e.blank[i] = true; }
            if draws.len() >= budget { continue; }
            let start = blocks.len() as u32;
            for &(brick,x,z) in &e.tiles[i] {
                for first in (0..pages[&brick]).step_by(32) { blocks.push([brick as i32, first as i32,x,z]); }
            }
            e.dirty[i] = false;
            e.blank[i] = blocks.len() == start as usize;
            draws.push((i,start..blocks.len() as u32));
            next = (i+1)%TILES;
        }
        e.cursor = next;
        counts.blocks += blocks.len();
        counts.tiles += draws.len();
        counts.clears += clear.len();
        if blocks.is_empty() && clear.is_empty() { return Ok(()); }
        let jobs = (!blocks.is_empty()).then(|| {
            use wgpu::util::DeviceExt;
            gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("dirty shadow pages"),
                contents: bytemuck::cast_slice(&blocks), usage: wgpu::BufferUsages::VERTEX })
        });
        let scissor = |pass: &mut wgpu::RenderPass<'_>, i: usize| pass.set_scissor_rect(i as u32%ROW*TILE,i as u32/ROW*TILE,TILE,TILE);
        let mut pass = depth_pass(enc,&e.view,"update plant shadow tiles",false);
        pass.set_pipeline(&self.clear);
        for i in clear { scissor(&mut pass,i); pass.draw(0..3,0..1); }
        if let (Some(jobs),Some(ld),Some(records)) = (jobs.as_ref(),life.life_draw.as_ref(),records) {
            let buffers = [&ld.out.bins.offsets,&ld.out.bins.cells,&ld.out.cells,records];
            let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("plant shadow pages"), layout: &self.data,
                entries: &buffers.iter().enumerate().map(|(i,b)| wgpu::BindGroupEntry { binding: i as u32,resource: b.as_entire_binding() }).collect::<Vec<_>>() });
            let w = e.frame.window.unwrap();
            let u = [w.a,w.b,w.x0,w.z0,2.*w.kx/MAP as f32,-2.*w.kz/MAP as f32,1./life.world_size.1 as f32,ld.grow_s,
                f32::from_bits(excluded),f32::from_bits(top as u32),f32::from_bits(u32::from(filtered)),ld.clock];
            pass.set_pipeline(&self.draw);
            pass.set_bind_group(0,world,&[0]);
            pass.set_bind_group(1,&group,&[]);
            pass.set_immediates(0,bytemuck::cast_slice(&u));
            pass.set_vertex_buffer(0,jobs.slice(..));
            for (i,range) in draws { if !range.is_empty() { scissor(&mut pass,i); pass.draw(0..32*6,range); } }
        }
        Ok(())
    }
}
