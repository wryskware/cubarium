//! Orthographic depth of the first whole world caster. See the rcExtra ABI in fine_sun.
use super::{CorePipelines, CoreView, Gpu, VoxelParams, VoxelRenderer, fine_sun, skycut::CellBox};
use anyhow::Result;
use std::ops::Range;
mod feed;
#[cfg(test)]
pub(crate) mod model;
#[cfg(test)]
mod model_indep;

pub(super) const TILE: u32 = 32;
const MAX_SIDE: u32 = 4096;
const BUDGET: usize = 512; // 32 frames for 4096². Dirty tiles share this budget.
/// The header words published at `rcExtra[fine_sun::WORLD_HEADER..]` (the layout is
/// `fine_sun::WORLD_HEADER`'s; [`Window::words`] writes it, `rcore.wgsl`'s `sm*` read it).
pub(super) const HEADER: usize = 22;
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
    /// All sweep tiles, split by the reason the bank was fitted.
    pub sweep: Rebuilt,
    pub initial: Rebuilt,
    pub sun: Rebuilt,
    pub window: Rebuilt,
    pub cut: Rebuilt,
    pub terrain: Rebuilt,
    pub plant: Rebuilt,
}

type V = [f32; 3];
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(v: V) -> V {
    let len = dot(v, v).sqrt();
    v.map(|x| x / len)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Window {
    sun: V,
    u: V,
    v: V,
    origin: V,
    pitch: f32,
    depth_unit: f32,
    side: u32,
    top: u32,
}

impl Window {
    fn fit(view: &CoreView, size: (u32, u32), s: u32, sun: V, side: u32, top: u32) -> Option<Self> {
        let sun = unit(sun);
        // A horizontal line on a torus has no sun-side slab entrance. Near the horizon
        // cap the walk length too; an absent map leaves the exact ray available.
        if !(sun[1] >= 1.0 / 32.0) {
            return None;
        }
        let u = if sun[0] == 0.0 && sun[2] == 0.0 {
            [1., 0., 0.]
        } else {
            unit(cross(sun, [0., 1., 0.]))
        };
        let v = cross(sun, u);
        let focus_d = view.camera_focus_depth.unwrap_or_else(|| {
            if view.forward[1].abs() > 1e-4 {
                ((top as f32 * 0.5 - view.eye[1]) / view.forward[1]).clamp(0., view.rays.reach)
            } else {
                0.0
            }
        });
        let focus: V = std::array::from_fn(|i| view.eye[i] + focus_d * view.forward[i]);
        let pixels = super::fine::px_per_voxel(view, size, focus);
        // One to two texels per face texel or screen pixel, whichever covers more world.
        let pitch = (2.0 * pixels.min(s.max(1) as f32)).max(1. / 32.).log2().floor().exp2();
        Some(Self::at(sun, u, v, focus, pitch, side, top))
    }

    /// The window of `side` texels each way at `pitch` a voxel round `focus`, snapped to an
    /// eighth of its span (`sun_map/model.rs` `Frame::fit` is this, for the model's search).
    fn at(sun: V, u: V, v: V, focus: V, pitch: f32, side: u32, top: u32) -> Self {
        let span = side as f32 / pitch;
        let snap = span / 8.0;
        let lo = |axis| (dot(focus, axis) / snap).round() * snap - 0.5 * span;
        let (a, b) = (lo(u), lo(v));
        // All rays start on one plane above the slab. UV zero is its lower-index corner.
        let far = (top as f32 + 1.0 - b * v[1] - (span * v[1]).min(0.0)) / sun[1];
        let origin: V = std::array::from_fn(|i| a * u[i] + b * v[i] + far * sun[i]);
        let depth_unit = (top as f32 + 2.0 + span * v[1].abs()) / (sun[1] * 65534.0);
        Self {
            sun,
            u,
            v,
            origin,
            pitch,
            depth_unit,
            side,
            top,
        }
    }

    fn words(self, bank: usize) -> [u32; HEADER] {
        let n = self.side * self.side;
        let valid_words = (n / (TILE * TILE)).div_ceil(32);
        let stride = n / 2 + n / 32 + valid_words;
        let base = fine_sun::BASE_WORDS + bank as u32 * stride;
        // The near bits of both banks lie past both, so the older words keep their places.
        let near = fine_sun::BASE_WORDS + 2 * stride + bank as u32 * (n / 32);
        let mut h = [0; HEADER];
        h[..4].copy_from_slice(&[1, self.side, self.side, base]);
        for (dst, a) in h[4..16]
            .chunks_exact_mut(3)
            .zip([self.sun, self.u, self.v, self.origin])
        {
            dst.copy_from_slice(&a.map(f32::to_bits));
        }
        h[16..].copy_from_slice(&[
            self.pitch.to_bits(),
            self.depth_unit.to_bits(),
            base + n / 2,
            base + n / 2 + n / 32,
            self.top,
            near,
        ]);
        h
    }

    // AABB of the four rays at the top and bottom of the slab, in unwrapped coordinates.
    fn footprint(self) -> [(f32, f32); 2] {
        let mut bounds = [(f32::INFINITY, f32::NEG_INFINITY); 2];
        for a in [0., self.side as f32 / self.pitch] {
            for b in [0., self.side as f32 / self.pitch] {
                let o: V = std::array::from_fn(|i| self.origin[i] + a * self.u[i] + b * self.v[i]);
                for y in [0., self.top as f32] {
                    let t = (y - o[1]) / self.sun[1];
                    for (bound, i) in bounds.iter_mut().zip([0, 2]) {
                        let p = o[i] + self.sun[i] * t;
                        bound.0 = bound.0.min(p);
                        bound.1 = bound.1.max(p);
                    }
                }
            }
        }
        bounds
    }
}

#[derive(Clone, Copy)]
enum Refit {
    Initial,
    Sun,
    Window,
    Cut,
}

struct Bank {
    refit: Refit,
    footprint: [(f32, f32); 2],
    pending: [usize; 4],
    window: Window,
    // One exclusive charge per tile. A known terrain edit takes precedence over plant work.
    owed: Vec<u8>,
    valid: Vec<u32>,
}
impl Bank {
    fn new(window: Window, refit: Refit) -> Self {
        let tiles = (window.side / TILE).pow(2) as usize;
        Self {
            window,
            refit,
            footprint: window.footprint(),
            pending: [0, tiles, 0, 0],
            owed: vec![SWEEP; tiles],
            valid: vec![0; tiles.div_ceil(32)],
        }
    }
    fn all(&mut self, cause: u8) {
        self.owed.fill(cause);
        self.valid.fill(0);
        self.pending = [0; 4];
        self.pending[cause as usize] = self.owed.len();
    }
    fn dirty(&mut self, b: &CellBox, dims: (u32, u32, u32), wrap_z: bool, cause: u8) {
        let w = self.window;
        if b.x.is_empty() || b.z.is_empty() || b.y.start >= b.y.end.min(w.top) {
            return;
        }
        let footprint = self.footprint;
        let laps = |r: &Range<u32>, n: u32, bounds: (f32, f32)| {
            ((bounds.0 - r.end as f32) / n as f32).ceil() as i32
                ..=((bounds.1 - r.start as f32) / n as f32).floor() as i32
        };
        let zs = if wrap_z {
            laps(&b.z, dims.2, footprint[1])
        } else {
            0..=0
        };
        let xs = laps(&b.x, dims.0, footprint[0]);
        // At a very distant zoom one edit can repeat through thousands of laps. Bound
        // CPU projection as well as GPU work; unreadied tiles stay invalid.
        let lap_count = |r: &std::ops::RangeInclusive<i32>| (i64::from(*r.end()) - i64::from(*r.start()) + 1).max(0);
        if lap_count(&xs).saturating_mul(lap_count(&zs)) > self.owed.len() as i64 {
            self.all(cause);
            return;
        }
        let count = (w.side / TILE) as i32;
        for z in zs {
            for x in xs.clone() {
                let lo = [
                    b.x.start as f32 + x as f32 * dims.0 as f32,
                    b.y.start as f32,
                    b.z.start as f32 + z as f32 * dims.2 as f32,
                ];
                let hi = [
                    lo[0] + b.x.len() as f32,
                    b.y.end.min(w.top) as f32,
                    lo[2] + b.z.len() as f32,
                ];
                let tiles = |axis: V| {
                    let mut min = 0.0;
                    let mut max = 0.0;
                    for i in 0..3 {
                        let a = (lo[i] - w.origin[i]) * axis[i];
                        let b = (hi[i] - w.origin[i]) * axis[i];
                        min += a.min(b);
                        max += a.max(b);
                    }
                    // A texel's code looks half a texel round its line: a cell changes the
                    // texels a texel past its own projection too.
                    let (min, max) = (min * w.pitch - 1.0, max * w.pitch + 1.0);
                    ((min / TILE as f32).floor() as i32).clamp(0, count)..((max / TILE as f32).ceil() as i32).clamp(0, count)
                };
                let us = tiles(w.u);
                for v in tiles(w.v) {
                    for u in us.clone() {
                        let i = (v * count + u) as usize;
                        let old = self.owed[i];
                        if old >= cause {
                            continue;
                        }
                        if old != CLEAN {
                            self.pending[old as usize] -= 1;
                        }
                        self.pending[cause as usize] += 1;
                        self.owed[i] = cause;
                        self.valid[i / 32] &= !(1 << (i % 32));
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct Schedule {
    banks: [Option<Bank>; 2],
    front: usize,
}
impl Schedule {
    fn all(&mut self, cause: u8) {
        for b in self.banks.iter_mut().flatten() {
            b.all(cause);
        }
    }

    fn advance(&mut self, target: Window, budget: usize, jobs: &mut Vec<u32>) -> Counts {
        jobs.clear();
        if self.banks[self.front]
            .as_ref()
            .is_some_and(|b| b.window.top != target.top)
        {
            self.banks[self.front] = None;
            self.front = 1 - self.front;
            self.banks[self.front] = Some(Bank::new(target, Refit::Cut));
        }
        let f = self.front;
        let back = 1 - f;
        if self.banks[f].is_none() {
            self.banks[f] = Some(Bank::new(target, Refit::Initial));
        } else if self.banks[f].as_ref().unwrap().window != target && self.banks[back].is_none() {
            // Freeze the sweep's basis until it completes even when the day clock moves every frame.
            let reason = if self.banks[f].as_ref().unwrap().window.sun != target.sun {
                Refit::Sun
            } else {
                Refit::Window
            };
            self.banks[back] = Some(Bank::new(target, reason));
        }
        let mut counts = Counts::default();
        for cause in [TERRAIN, PLANT, SWEEP] {
            for bank in [f, back] {
                let Some(b) = &mut self.banks[bank] else { continue };
                if jobs.len() == budget {
                    break;
                }
                if b.pending[cause as usize] == 0 {
                    continue;
                }
                for (i, owed) in b.owed.iter_mut().enumerate() {
                    if *owed != cause {
                        continue;
                    }
                    jobs.push(((bank as u32) << 31) | i as u32);
                    b.valid[i / 32] |= 1 << (i % 32);
                    *owed = CLEAN;
                    b.pending[cause as usize] -= 1;
                    let c = match cause {
                        TERRAIN => &mut counts.terrain,
                        PLANT => &mut counts.plant,
                        _ => &mut counts.sweep,
                    };
                    c.tiles += 1;
                    c.texels += TILE * TILE;
                    if cause == SWEEP {
                        let c = match b.refit {
                            Refit::Initial => &mut counts.initial,
                            Refit::Sun => &mut counts.sun,
                            Refit::Window => &mut counts.window,
                            Refit::Cut => &mut counts.cut,
                        };
                        c.tiles += 1;
                        c.texels += TILE * TILE;
                    }
                    if jobs.len() == budget || b.pending[cause as usize] == 0 {
                        break;
                    }
                }
            }
        }
        if self.banks[back].as_ref().is_some_and(|b| b.pending == [0; 4]) {
            self.front = back;
            // Kept until recording consumes both descriptors and valid masks.
        }
        counts
    }
}

pub(crate) fn source() -> Result<String> {
    let core = super::source()?.replace("var<storage, read> rcExtra:", "var<storage, read_write> rcExtra:");
    Ok(format!(
        "{core}\n{}",
        include_str!("../../../shaders/rcore_sunmap_build.wgsl")
    ))
}

pub(super) struct SunMap {
    side: u32,
    feed: feed::Feed,
    schedule: Schedule,
    jobs: Vec<u32>,
    /// Tiles built a frame: [`BUDGET`], but where a test asks for a sweep of several frames.
    budget: usize,
    params: wgpu::Buffer,
    group: wgpu::BindGroup,
    pipe: wgpu::ComputePipeline,
    emit_version: Option<u64>,
    shrinking: Vec<u32>,
    pub(super) counts: Counts,
}
impl SunMap {
    pub(super) fn side(p: &VoxelParams) -> u32 {
        (2 * p.s * p.width.max(p.depth).max(p.height))
            .clamp(TILE, MAX_SIDE)
            .next_power_of_two()
    }
    pub(super) fn extra_bytes(side: u32) -> u64 {
        let n = side * side;
        u64::from(2 * (n / 2 + n / 32 + (n / (TILE * TILE)).div_ceil(32)) + 2 * (n / 32)) * 4
    }
    pub(super) fn new(gpu: &Gpu, r: &VoxelRenderer, extra: &wgpu::Buffer, bricks: &super::Bricks) -> Result<Self> {
        let p = r.params();
        let src = source()?;
        let constants =
            super::life::module_constants(&src, super::Specialization(CorePipelines::spec_of(&p)), p.wrap_z)?;
        let constants: Vec<_> = constants.iter().map(|(s, v)| (s.as_str(), *v)).collect();
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("world sun depth"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let cs = wgpu::ShaderStages::COMPUTE;
        let layout = super::layout(
            gpu,
            "world sun depth",
            &[
                super::entry(1, super::uint3d(), cs),
                super::entry(2, super::uint3d(), cs),
                super::entry(10, super::storage_buffer(false), cs),
                super::entry(24, super::storage_buffer(true), cs),
            ],
        );
        let pipe = super::compute(
            gpu,
            "world sun depth",
            &module,
            "sunMapBuild",
            &[Some(r.world_inputs().unwrap().0), Some(&layout)],
            &constants,
        );
        let params = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("world sun tile jobs"),
            size: ((2 * HEADER + BUDGET) * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = super::group(
            gpu,
            "world sun depth",
            &layout,
            &[
                (1, wgpu::BindingResource::TextureView(&bricks.l1.view)),
                (2, wgpu::BindingResource::TextureView(&bricks.l2.view)),
                (10, extra.as_entire_binding()),
                (24, params.as_entire_binding()),
            ],
        );
        Ok(Self {
            side: Self::side(&p),
            emit_version: None,
            shrinking: Vec::new(),
            feed: Default::default(),
            schedule: Schedule::default(),
            jobs: Vec::with_capacity(BUDGET),
            budget: BUDGET,
            params,
            group,
            pipe,
            counts: Counts::default(),
        })
    }

    pub(super) fn all(&mut self, cause: u8) {
        self.schedule.all(cause);
    }
    /// Build at most `tiles` tiles a frame from now on (no more than [`BUDGET`]), so that a
    /// small fixture's sweep takes several frames.
    #[cfg(test)]
    pub(super) fn set_budget_for_test(&mut self, tiles: usize) {
        self.budget = tiles.clamp(1, BUDGET);
    }
    /// One bank, every tile of it built and none owed (see `RenderCore::sun_map_settled`).
    pub(super) fn settled(&self) -> bool {
        let s = &self.schedule;
        s.banks[1 - s.front].is_none() && s.banks[s.front].as_ref().is_some_and(|b| b.pending == [0; 4])
    }
    pub(super) fn dirty(&mut self, b: &CellBox, dims: (u32, u32, u32), wrap_z: bool, cause: u8) {
        for bank in self.schedule.banks.iter_mut().flatten() {
            bank.dirty(b, dims, wrap_z, cause);
        }
    }
    pub(super) fn record(
        &mut self,
        gpu: &Gpu,
        e: &mut wgpu::CommandEncoder,
        r: &VoxelRenderer,
        view: &CoreView,
        size: (u32, u32),
        top: u32,
        paused: bool,
        extra: &wgpu::Buffer,
    ) -> [u32; HEADER] {
        self.counts = Counts::default();
        let (version, cells) = r.sun_plant_sizes();
        if self.emit_version.replace(version) != Some(version) {
            let p = r.params();
            let old = std::mem::take(&mut self.shrinking);
            for index in old
                .iter()
                .copied()
                .chain(cells.iter().filter(|e| e.plant.is_some()).map(|e| e.cell))
            {
                let (x, y, z) = (
                    index % p.width,
                    index / p.width % p.height,
                    index / (p.width * p.height),
                );
                self.dirty(
                    &CellBox {
                        x: x..x + 1,
                        y: y..y + 1,
                        z: z..z + 1,
                    },
                    (p.width, p.height, p.depth),
                    p.wrap_z,
                    PLANT,
                );
            }
            self.shrinking = old;
            self.shrinking.clear();
            self.shrinking
                .extend(cells.iter().filter(|e| e.plant.is_some()).map(|e| e.cell));
        }
        let target = Window::fit(view, size, r.params().s, r.look().sun, self.side, top);
        if paused || target.is_none() {
            return [0; HEADER];
        }
        let old_front = self.schedule.front;
        self.counts = self.schedule.advance(target.unwrap(), self.budget, &mut self.jobs);
        let front = self.schedule.front;
        let mut desc = [[0; HEADER]; 2];
        for (i, b) in self.schedule.banks.iter().enumerate() {
            if let Some(b) = b {
                desc[i] = b.window.words(i);
                if !self.jobs.is_empty() {
                    gpu.queue
                        .write_buffer(extra, u64::from(desc[i][19]) * 4, bytemuck::cast_slice(&b.valid));
                }
            }
        }
        if !self.jobs.is_empty() {
            gpu.queue
                .write_buffer(&self.params, 0, bytemuck::cast_slice(desc.as_flattened()));
            gpu.queue.write_buffer(
                &self.params,
                (2 * HEADER * 4) as u64,
                bytemuck::cast_slice(&self.jobs),
            );
            let mut pass = e.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("world sun depth tiles"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipe);
            pass.set_bind_group(0, r.world_inputs().unwrap().1, &[0]);
            pass.set_bind_group(1, &self.group, &[]);
            pass.dispatch_workgroups(self.jobs.len() as u32, TILE, 1);
        }
        if front != old_front {
            self.schedule.banks[old_front] = None;
        }
        desc[front]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertical(side: u32) -> Window {
        Window {
            sun: [0., 1., 0.],
            u: [1., 0., 0.],
            v: [0., 0., -1.],
            origin: [0., 9., 64.],
            pitch: 1.,
            depth_unit: 10. / 65534.,
            side,
            top: 8,
        }
    }

    /// SUN-MAP-FIX2: a look builds and reads the map where it asks for it, under every sun
    /// but the timing-only terrain sun (whose ray lets plants, logs and interim animals
    /// through, so a map that sees them would answer against it), and nowhere by default.
    #[test]
    fn the_map_is_read_under_every_sun_that_asks_but_the_terrain_sun() {
        use super::super::{CoreLook, SunPath};
        assert!(!CoreLook::default().sun_map_on());
        for sun in [SunPath::March, SunPath::Hardware, SunPath::HardwarePlantMarch, SunPath::HardwareTerrain] {
            assert!(!CoreLook { sun, sun_map: false, ..CoreLook::default() }.sun_map_on(), "{sun:?}: a map nobody asked for");
            let asked = CoreLook { sun, sun_map: true, ..CoreLook::default() }.sun_map_on();
            assert_eq!(asked, sun != SunPath::HardwareTerrain, "{sun:?}");
        }
    }

    #[test]
    fn one_dig_and_a_seam_plant_only_owe_the_tiles_their_cells_project_onto() {
        let mut s = Schedule::default();
        let mut jobs = Vec::new();
        let w = vertical(64);
        assert_eq!(s.advance(w, 4, &mut jobs).sweep.texels, 64 * 64);
        s.banks[0].as_mut().unwrap().dirty(
            &CellBox {
                x: 9..10,
                y: 5..6,
                z: 50..51,
            },
            (64, 8, 64),
            true,
            TERRAIN,
        );
        assert_eq!(
            s.advance(w, 4, &mut jobs).terrain,
            Rebuilt {
                tiles: 1,
                texels: 32 * 32
            }
        );
        assert_eq!(jobs, [0]);
        s.banks[0].as_mut().unwrap().dirty(
            &CellBox {
                x: 63..65,
                y: 1..2,
                z: 63..65,
            },
            (64, 8, 64),
            true,
            PLANT,
        );
        assert_eq!(s.advance(w, 4, &mut jobs).plant.tiles, 4);
        assert_eq!(s.advance(w, 4, &mut jobs), Counts::default());
    }

    #[test]
    fn moving_sun_finishes_one_basis_and_edits_follow_both_banks() {
        let mut s = Schedule::default();
        let mut jobs = Vec::new();
        let w = vertical(64);
        s.advance(w, 4, &mut jobs);
        let mut next = w;
        next.origin[1] += 1.;
        s.advance(next, 1, &mut jobs);
        let b = CellBox {
            x: 1..2,
            y: 0..1,
            z: 62..63,
        };
        for bank in s.banks.iter_mut().flatten() {
            bank.dirty(&b, (64, 8, 64), true, TERRAIN);
        }
        assert_eq!(s.advance(next, 1, &mut jobs).terrain.tiles, 1);
        assert_eq!(jobs, [0]);
        assert_eq!(s.banks[1].as_ref().unwrap().valid[0] & 1, 0);
        let mut later = next;
        later.origin[1] += 1.;
        s.advance(later, 4, &mut jobs);
        assert_eq!(s.banks[s.front].as_ref().unwrap().window, next);
        later.top = 3;
        s.advance(later, 1, &mut jobs);
        assert_eq!(s.banks[s.front].as_ref().unwrap().valid, [1]);
        assert_eq!(s.banks[s.front].as_ref().unwrap().window.top, 3);
    }

    /// The word an `rcore.wgsl` accessor `fn {name}(` reads, past `SM_AT`: the number after
    /// `SM_AT + ` (or `smVec(`) in its body, 0 for a body reading `rcExtra[SM_AT]` alone.
    fn reader_word(src: &str, name: &str) -> u32 {
        let start = src.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("rcore.wgsl has no fn {name}"));
        let end = src[start..].find("\n}").unwrap_or_else(|| src[start..].find('\n').unwrap());
        let line_end = src[start..].find('\n').unwrap();
        // A one-line accessor ends at its line; a longer one at its closing brace.
        let body = if src[start..start + line_end].trim_end().ends_with('}') { &src[start..start + line_end] } else { &src[start..start + end] };
        let num = |after: &str| -> Option<u32> {
            let at = body.find(after)? + after.len();
            Some(body[at..].chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap())
        };
        num("SM_AT + ").or_else(|| num("smVec(")).unwrap_or_else(|| {
            assert!(body.contains("rcExtra[SM_AT]"), "{name}: no header word in {body:?}");
            0
        })
    }

    /// SUN-MAP-SHARE: **the model's allowances are the shaders'.** The search
    /// (`sun_map/model.rs`) proves the rule for the numbers the model holds. Each one a shader
    /// names is read here from the shader that uses it: the depth's `f32` allowance, the
    /// witness's band and its margin inside its cell (`rcore.wgsl`), the builder's half texel
    /// and its `f32` allowance (`rcore_sunmap_build.wgsl`), the ray's reach in crossings
    /// (`world.wgsl`), the miss. Fails if a shader's number moves without the model's.
    #[test]
    fn the_models_allowances_are_the_shaders() {
        let number = |src: &str, name: &str| -> f32 {
            let at = src.find(&format!("const {name} = ")).unwrap_or_else(|| panic!("no const {name}")) + name.len() + 9;
            src[at..].split(';').next().unwrap().trim().trim_end_matches('u').parse().unwrap_or_else(|_| panic!("const {name} is not a number"))
        };
        let rcore = include_str!("../../../shaders/rcore.wgsl");
        let build = include_str!("../../../shaders/rcore_sunmap_build.wgsl");
        let world = include_str!("../../../shaders/world.wgsl");
        for (src, name, ours) in [
            (rcore, "SM_TOL", model::SM_TOL),
            (rcore, "SM_BAND", model::SM_BAND),
            (rcore, "SM_IN", model::SM_IN),
            (rcore, "SM_MISS", model::MISS as f32),
            (build, "SM_REACH", model::SM_REACH),
            (build, "SM_REACH_F32", model::SM_REACH_F32),
            (world, "SUN_MARCH", model::SUN_MARCH as f32),
        ] {
            assert_eq!(number(src, name), ours, "{name}");
        }
    }

    /// SUN-MAP-JOIN: **the header words the builder writes are the words the reader reads.**
    /// A window of distinct values, written by [`Window::words`] (the only Rust writer), read
    /// back word by word where each `sm*` accessor of `rcore.wgsl` reads it, and where the
    /// build shader reads its own copy (`rcore_sunmap_build.wgsl`, `HEADER` words a bank).
    /// Fails if either side moves a word, the reader's base drifts from
    /// `fine_sun::WORLD_HEADER`, its tile from [`TILE`], or the shown top (word 44) is dropped.
    #[test]
    fn the_header_words_the_builder_writes_are_the_words_the_reader_reads() {
        let rcore = include_str!("../../../shaders/rcore.wgsl");
        let build = include_str!("../../../shaders/rcore_sunmap_build.wgsl");
        let konst = |name: &str| -> u32 {
            let at = rcore.find(&format!("const {name} = ")).unwrap() + name.len() + 9;
            rcore[at..].chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap()
        };
        assert_eq!(konst("SM_AT") as usize, fine_sun::WORLD_HEADER);
        assert_eq!(konst("SM_TILE"), TILE);
        assert_eq!(konst("SM_MISS"), 65535, "the builder's miss (`smRay`'s 65535u)");
        let w = Window {
            sun: [0.1, 0.9, 0.2],
            u: [0.3, 0.0, -0.4],
            v: [0.5, 0.6, 0.7],
            origin: [11.0, 12.0, 13.0],
            pitch: 4.0,
            depth_unit: 0.125,
            side: 128,
            top: 37,
        };
        for bank in [0, 1] {
            let h = w.words(bank);
            let f = |i: u32| f32::from_bits(h[i as usize]);
            let vec = |name: &str| {
                let i = reader_word(rcore, name);
                [f(i), f(i + 1), f(i + 2)]
            };
            assert_eq!(h[reader_word(rcore, "smOn") as usize], 1);
            // smSize reads two words: across, then down.
            let size = reader_word(rcore, "smSize") as usize;
            assert_eq!([h[size], h[size + 1]], [w.side, w.side]);
            assert_eq!(vec("smSun"), w.sun);
            assert_eq!(vec("smU"), w.u);
            assert_eq!(vec("smV"), w.v);
            assert_eq!(vec("smOrigin"), w.origin);
            assert_eq!(f(reader_word(rcore, "smPitch")), w.pitch);
            assert_eq!(f(reader_word(rcore, "smUnit")), w.depth_unit);
            assert_eq!(h[reader_word(rcore, "smTop") as usize], w.top, "word 44: the shown top");
            // The depths, then the codes' first bits, then the valid bits, each where the
            // reader looks; the codes' second bits past both banks.
            let n = w.side * w.side;
            let stride = n / 2 + n / 32 + (n / (TILE * TILE)).div_ceil(32);
            let depths = h[reader_word(rcore, "smDepth") as usize];
            assert_eq!(depths, fine_sun::BASE_WORDS + bank as u32 * stride);
            assert_eq!(h[reader_word(rcore, "smCodeFirst") as usize], depths + n / 2);
            assert_eq!(h[reader_word(rcore, "smValid") as usize], depths + n / 2 + n / 32);
            assert_eq!(h[reader_word(rcore, "smCodeSecond") as usize], fine_sun::BASE_WORDS + 2 * stride + bank as u32 * (n / 32));
        }
        // The build shader's copy: `HEADER` words a bank, the jobs after both.
        assert!(build.contains(&format!("(job >> 31u) * {HEADER}u")), "the build's bank stride is not {HEADER}");
        assert!(build.contains(&format!("smJobs[{}u + group.x]", 2 * HEADER)), "the build's jobs do not start at {}", 2 * HEADER);
        for (word, what) in [(1, "width"), (3, "depths"), (4, "sun"), (7, "u"), (10, "v"), (13, "origin"), (16, "pitch"), (17, "unit"), (18, "the codes' first bits"), (20, "top"), (21, "the codes' second bits")] {
            assert!(build.contains(&format!("h+{word}u")), "the build no longer reads its {what} at word {word}");
        }
    }

    /// SUN-MAP-SHARE: **the model's search runs on the window the device fits.** The frame
    /// `model::Frame::fit` gives is [`Window::at`]'s, word for word, for suns high, low, along
    /// an axis and straight down, pitches a half to sixteen, a focus in a far lap: the same
    /// axes, origin, depth unit and side, so a texel edge the search puts on a cell's face is
    /// one the device puts there. Fails if either fit moves without the other.
    #[test]
    fn the_models_frame_is_the_windows() {
        for sun in [[-0.4013063, 0.62125605, -0.67304844], [0.6987402, 0.23414724, -0.6759713], [1.0, 0.0349, 0.0], [0.0, 1.0, 0.0], [0.0, 0.5, -1.0]] {
            for (pitch, side, top, focus) in [(8.0, 4096, 256, [229.5, 26.0, 326.5]), (4.0, 4096, 256, [256.0, 100.0, 256.0]), (0.5, 256, 9, [3.0, 4.0, 5.0]), (16.0, 512, 12, [12301.0, 6.0, -777.0])] {
                // Each fit makes the sun a unit vector itself, once.
                let f = model::Frame::fit(sun, focus, pitch, side, top as i32);
                let sun = unit(sun);
                let u = if sun[0] == 0.0 && sun[2] == 0.0 { [1., 0., 0.] } else { unit(cross(sun, [0., 1., 0.])) };
                let w = Window::at(sun, u, cross(sun, u), focus, pitch, side, top);
                assert_eq!((w.sun, w.u, w.v, w.origin, w.pitch, w.depth_unit, [w.side; 2]), (f.sun, f.u, f.v, f.origin, f.pitch, f.depth_unit, f.side), "sun {sun:?}, pitch {pitch}, side {side}");
            }
        }
    }

    #[test]
    fn build_entry_validates_without_ray_queries() {
        let src = source().unwrap();
        let module = naga::front::wgsl::parse_str(&src).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all() - naga::valid::Capabilities::RAY_QUERY,
        )
        .validate(&module)
        .unwrap();
    }
}
