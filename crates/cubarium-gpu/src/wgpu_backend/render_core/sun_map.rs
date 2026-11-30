//! Orthographic depth of the first whole world caster. See the rcExtra ABI in fine_sun.
use super::{CorePipelines, CoreView, Gpu, VoxelParams, VoxelRenderer, fine_sun, skycut::CellBox};
use anyhow::Result;
use std::ops::Range;

pub(super) const TILE: u32 = 32;
const MAX_SIDE: u32 = 4096;
const BUDGET: usize = 512; // 32 frames for 4096². Dirty tiles share this budget.
pub(super) const HEADER: usize = 21;
const CLEAN: u8 = 0;
const SWEEP: u8 = 1;
pub(super) const PLANT: u8 = 2;
pub(super) const TERRAIN: u8 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rebuilt {
    pub tiles: u32,
    pub texels: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub sweep: Rebuilt,
    pub terrain: Rebuilt,
    pub plant: Rebuilt,
}

type V = [f32; 3];
fn dot(a: V, b: V) -> f32 { a[0]*b[0] + a[1]*b[1] + a[2]*b[2] }
fn cross(a: V, b: V) -> V {
    [a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0]]
}
fn unit(v: V) -> V { let len = dot(v, v).sqrt(); v.map(|x| x/len) }

#[derive(Clone, Copy, Debug, PartialEq)]
struct Window {
    sun: V, u: V, v: V, origin: V,
    pitch: f32, depth_unit: f32, side: u32, top: u32,
}

impl Window {
    fn fit(view: &CoreView, size: (u32, u32), s: u32, sun: V, side: u32, top: u32) -> Option<Self> {
        let sun = unit(sun);
        // A horizontal line on a torus has no sun-side slab entrance. Near the horizon
        // cap the walk length too; an absent map leaves the exact ray available.
        if !(sun[1] >= 1.0/32.0) { return None; }
        let u = if sun[0] == 0.0 && sun[2] == 0.0 { [1.,0.,0.] }
            else { unit(cross(sun, [0.,1.,0.])) };
        let v = cross(sun, u);
        let focus_d = view.camera_focus_depth.unwrap_or_else(|| {
            if view.forward[1].abs() > 1e-4 { ((top as f32*0.5-view.eye[1])/view.forward[1]).clamp(0.,view.rays.reach) }
            else { 0.0 }
        });
        let focus: V = std::array::from_fn(|i| view.eye[i] + focus_d*view.forward[i]);
        let centre = [size.0 as f32*0.5, size.1 as f32*0.5];
        let (o, d) = view.rays.at([centre[0]+1., centre[1]]);
        let t = dot(std::array::from_fn(|i| focus[i]-o[i]), view.forward)/dot(d,view.forward);
        let step: V = std::array::from_fn(|i| o[i]+t*d[i]-focus[i]);
        let pitch = (2.0 / dot(step,step).sqrt().max(1.0/s.max(1) as f32)).log2().floor().exp2();
        let span = side as f32 / pitch;
        let snap = span / 8.0;
        let lo = |axis| (dot(focus,axis)/snap).round()*snap - 0.5*span;
        let (a,b) = (lo(u),lo(v));
        // All rays start on one plane above the slab. UV zero is its lower-index corner.
        let far = (top as f32 + 1.0 - b*v[1] - (span*v[1]).min(0.0)) / sun[1];
        let origin: V = std::array::from_fn(|i| a*u[i]+b*v[i]+far*sun[i]);
        let depth_unit = (top as f32+2.0+span*v[1].abs()) / (sun[1]*65534.0);
        Some(Self { sun,u,v,origin,pitch,depth_unit,side,top })
    }

    fn words(self, bank: usize) -> [u32; HEADER] {
        let n = self.side*self.side;
        let valid_words = (n/(TILE*TILE)).div_ceil(32);
        let base = fine_sun::BASE_WORDS + bank as u32 * (n/2 + n/32 + valid_words);
        let mut h = [0; HEADER];
        h[..4].copy_from_slice(&[1,self.side,self.side,base]);
        for (dst, a) in h[4..16].chunks_exact_mut(3).zip([self.sun,self.u,self.v,self.origin]) {
            dst.copy_from_slice(&a.map(f32::to_bits));
        }
        h[16..].copy_from_slice(&[self.pitch.to_bits(), self.depth_unit.to_bits(), base+n/2, base+n/2+n/32,self.top]);
        h
    }

    // AABB of the four rays at the top and bottom of the slab, in unwrapped coordinates.
    fn footprint(self) -> [(f32,f32); 2] {
        let mut bounds = [(f32::INFINITY,f32::NEG_INFINITY);2];
        for a in [0.,self.side as f32/self.pitch] {
            for b in [0.,self.side as f32/self.pitch] {
                let o: V = std::array::from_fn(|i| self.origin[i]+a*self.u[i]+b*self.v[i]);
                for y in [0.,self.top as f32] {
                    let t = (y-o[1])/self.sun[1];
                    for (bound,i) in bounds.iter_mut().zip([0,2]) {
                        let p = o[i]+self.sun[i]*t;
                        bound.0 = bound.0.min(p);
                        bound.1 = bound.1.max(p);
                    }
                }
            }
        }
        bounds
    }
}

struct Bank {
    window: Window,
    // One exclusive charge per tile. A known terrain edit takes precedence over plant work.
    owed: Vec<u8>,
    valid: Vec<u32>,
}
impl Bank {
    fn new(window: Window) -> Self {
        let tiles = (window.side/TILE).pow(2) as usize;
        Self {window, owed: vec![SWEEP;tiles], valid: vec![0;tiles.div_ceil(32)]}
    }
    fn dirty(&mut self, b: &CellBox, dims: (u32,u32,u32), wrap_z: bool, cause: u8) {
        let w = self.window;
        if b.x.is_empty() || b.z.is_empty() || b.y.start >= b.y.end.min(w.top) { return; }
        let footprint = w.footprint();
        let laps = |r: &Range<u32>, n: u32, bounds: (f32,f32)| {
            ((bounds.0-r.end as f32)/n as f32).ceil() as i32..=((bounds.1-r.start as f32)/n as f32).floor() as i32
        };
        let zs = if wrap_z { laps(&b.z,dims.2,footprint[1]) } else { 0..=0 };
        let count = (w.side/TILE) as i32;
        for z in zs {
            for x in laps(&b.x,dims.0,footprint[0]) {
                let lo = [b.x.start as f32 + x as f32*dims.0 as f32,b.y.start as f32,b.z.start as f32 + z as f32*dims.2 as f32];
                let hi = [lo[0]+b.x.len() as f32,b.y.end.min(w.top) as f32,lo[2]+b.z.len() as f32];
                let tiles = |axis: V| {
                    let mut min = 0.0;
                    let mut max = 0.0;
                    for i in 0..3 {
                        let a = (lo[i]-w.origin[i])*axis[i];
                        let b = (hi[i]-w.origin[i])*axis[i];
                        min += a.min(b); max += a.max(b);
                    }
                    let k = w.pitch/TILE as f32;
                    ((min*k).floor() as i32).clamp(0,count)..((max*k).ceil() as i32).clamp(0,count)
                };
                let us = tiles(w.u);
                for v in tiles(w.v) {
                    for u in us.clone() {
                        let i = (v*count+u) as usize;
                        self.owed[i] = self.owed[i].max(cause);
                        self.valid[i/32] &= !(1 << (i%32));
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct Schedule {
    banks: [Option<Bank>;2],
    front: usize,
}
impl Schedule {
    fn all(&mut self, cause: u8) {
        for b in self.banks.iter_mut().flatten() { b.owed.fill(cause); b.valid.fill(0); }
    }

    fn advance(&mut self, target: Window, budget: usize, jobs: &mut Vec<u32>) -> Counts {
        jobs.clear();
        let f = self.front;
        let back = 1-f;
        if self.banks[f].as_ref().is_none_or(|b| b.window.top != target.top) {
            self.banks = [None,None];
            self.banks[f] = Some(Bank::new(target));
        } else if self.banks[f].as_ref().unwrap().window != target && self.banks[back].is_none() {
            // Freeze the sweep's basis until it completes even when the day clock moves every frame.
            self.banks[back] = Some(Bank::new(target));
        }
        let mut counts = Counts::default();
        for cause in [TERRAIN,PLANT,SWEEP] {
            for bank in [f,back] {
                let Some(b) = &mut self.banks[bank] else { continue };
                if jobs.len() == budget { break; }
                for (i,owed) in b.owed.iter_mut().enumerate() {
                    if *owed != cause { continue; }
                    jobs.push(((bank as u32)<<31) | i as u32);
                    b.valid[i/32] |= 1 << (i%32);
                    *owed = CLEAN;
                    let c = match cause { TERRAIN => &mut counts.terrain, PLANT => &mut counts.plant, _ => &mut counts.sweep };
                    c.tiles += 1; c.texels += TILE*TILE;
                    if jobs.len() == budget { break; }
                }
            }
        }
        if self.banks[back].as_ref().is_some_and(|b| b.owed.iter().all(|&c| c==CLEAN)) {
            self.front = back;
            // Kept until recording consumes both descriptors and valid masks.
        }
        counts
    }
}

pub(crate) fn source() -> Result<String> {
    let core = super::source()?.replace("var<storage, read> rcExtra:", "var<storage, read_write> rcExtra:");
    Ok(format!("{core}\n{}",include_str!("../../../shaders/rcore_sunmap_build.wgsl")))
}

pub(super) struct SunMap {
    side: u32,
    schedule: Schedule,
    jobs: Vec<u32>,
    params: wgpu::Buffer,
    group: wgpu::BindGroup,
    pipe: wgpu::ComputePipeline,
    pub(super) counts: Counts,
}
impl SunMap {
    pub(super) fn side(p: &VoxelParams) -> u32 {
        (2*p.s*p.width.max(p.depth).max(p.height)).clamp(TILE,MAX_SIDE).next_power_of_two()
    }
    pub(super) fn extra_bytes(side: u32) -> u64 {
        let n = side*side;
        u64::from(2*(n/2+n/32+(n/(TILE*TILE)).div_ceil(32)))*4
    }
    pub(super) fn new(gpu: &Gpu, r: &VoxelRenderer, extra: &wgpu::Buffer) -> Result<Self> {
        let p = r.params();
        let src = source()?;
        let constants = super::life::module_constants(&src, super::Specialization(CorePipelines::spec_of(&p)), p.wrap_z)?;
        let constants: Vec<_> = constants.iter().map(|(s,v)|(s.as_str(),*v)).collect();
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("world sun depth"), source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let cs = wgpu::ShaderStages::COMPUTE;
        let layout = super::layout(gpu,"world sun depth",&[
            super::entry(10,super::storage_buffer(false),cs),
            super::entry(24,super::storage_buffer(true),cs),
        ]);
        let pipe = super::compute(gpu,"world sun depth",&module,"sunMapBuild",&[Some(r.world_inputs().unwrap().0),Some(&layout)],&constants);
        let params = gpu.buffer(&wgpu::BufferDescriptor { label: Some("world sun tile jobs"), size: ((2*HEADER+BUDGET)*4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation:false });
        let group = super::group(gpu,"world sun depth",&layout,&[(10,extra.as_entire_binding()),(24,params.as_entire_binding())]);
        Ok(Self {side:Self::side(&p), schedule:Schedule::default(),jobs:Vec::with_capacity(BUDGET),params,group,pipe,counts:Counts::default()})
    }

    pub(super) fn all(&mut self,cause:u8) { self.schedule.all(cause); }
    pub(super) fn dirty(&mut self,b:&CellBox,dims:(u32,u32,u32),wrap_z:bool,cause:u8) {
        for bank in self.schedule.banks.iter_mut().flatten() { bank.dirty(b,dims,wrap_z,cause); }
    }
    pub(super) fn record(&mut self,gpu:&Gpu,e:&mut wgpu::CommandEncoder,r:&VoxelRenderer,view:&CoreView,size:(u32,u32),top:u32,paused:bool,extra:&wgpu::Buffer) -> [u32;HEADER] {
        self.counts = Counts::default();
        let target = Window::fit(view,size,r.params().s,r.look().sun,self.side,top);
        if paused || target.is_none() { return [0;HEADER]; }
        let old_front = self.schedule.front;
        self.counts = self.schedule.advance(target.unwrap(), BUDGET,&mut self.jobs);
        let front = self.schedule.front;
        let mut desc = [[0;HEADER];2];
        for (i,b) in self.schedule.banks.iter().enumerate() {
            if let Some(b) = b {
                desc[i] = b.window.words(i);
                if !self.jobs.is_empty() {
                    gpu.queue.write_buffer(extra,u64::from(desc[i][19])*4,bytemuck::cast_slice(&b.valid));
                }
            }
        }
        if !self.jobs.is_empty() {
            gpu.queue.write_buffer(&self.params,0,bytemuck::cast_slice(desc.as_flattened()));
            gpu.queue.write_buffer(&self.params,(2*HEADER*4) as u64,bytemuck::cast_slice(&self.jobs));
            let mut pass = e.begin_compute_pass(&wgpu::ComputePassDescriptor {label:Some("world sun depth tiles"),timestamp_writes:None});
            pass.set_pipeline(&self.pipe);
            pass.set_bind_group(0,r.world_inputs().unwrap().1,&[]);
            pass.set_bind_group(1,&self.group,&[]);
            pass.dispatch_workgroups(self.jobs.len() as u32,TILE,1);
        }
        if front != old_front { self.schedule.banks[old_front] = None; }
        desc[front]
    }
}
