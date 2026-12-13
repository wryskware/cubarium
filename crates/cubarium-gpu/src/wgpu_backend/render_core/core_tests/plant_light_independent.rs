//! STEP3-LIGHT-TESTS: an independent pass over the plant light pages.
//!
//! The law: what a light reader sees of plants equals what it saw when plants were stamped
//! into the composed world. The oracle is the stamped volume the compose still writes for
//! tools (`WorldFeed::record_compose` given the published claim bins and the canopy plane):
//! the texels every light reader read before plants left the compose. The probe compiles
//! the production voxel, water and hierarchy readers, binds the resolved texture and its
//! two skip levels, and evaluates them at every cell, including across wrapped seams.
#![forbid(unsafe_code)]

use super::life_feed::instance;
use super::map_read;
use crate::voxel::VoxelTexel;
use crate::wgpu_backend::Gpu;
use crate::wgpu_backend::life_feed::{
    GpuInstance, KeyLayout, LifeFeed, PLANT_ROLE_BASE, PlantOccupancy, ShapeCell, ShapeLib, pack_disc,
};
use crate::wgpu_backend::upload::{Upload, UploadRing};
use crate::wgpu_backend::world_feed::{
    FeedMaterial, LaneList, LaneLists, LifeBins, MarkList, SCRUB, VOLUME_USAGE, WholeSlice, WorldFeed, terrain_word,
};
use std::collections::BTreeMap;
use std::time::Duration;

const DIMS: (u32, u32, u32) = (64, 24, 32);
const PRESENT: u32 = 1 << 24;
const OVER: u32 = 1 << 25;
const FROM_CANOPY: u32 = 1 << 26;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n.max(1)
    }
}

fn idx(x: u32, y: u32, z: u32) -> u32 {
    let (w, h, _) = DIMS;
    x + w * (y + h * z)
}

fn function(source: &str, name: &str) -> String {
    let start = source.find(&format!("fn {name}(")).expect(name);
    let open = start + source[start..].find('{').unwrap();
    let mut depth = 0;
    for (i, c) in source[open..].char_indices() {
        if c == '{' {
            depth += 1;
        }
        if c == '}' {
            depth -= 1;
            if depth == 0 {
                return source[start..open + i + 1].to_string();
            }
        }
    }
    panic!("unterminated {name}")
}

/// The production readers, unedited, over three bindings.
fn probe_source() -> String {
    let mut s = String::from(
        r#"
override WRAP_Z: bool = false;
override LIT: bool = true;
const BIT_DRAWN = 2u;
const BIT_SUN = 4u;
var<private> W: i32;
var<private> H: i32;
var<private> D: i32;
@group(0) @binding(0) var voxels: texture_3d<u32>;
@group(0) @binding(1) var brick1: texture_3d<u32>;
@group(0) @binding(2) var brick2: texture_3d<u32>;
@group(0) @binding(3) var<storage, read_write> probed: array<vec4<u32>>;
@group(0) @binding(4) var<uniform> probeDims: vec4<u32>;
"#,
    );
    let world = include_str!("../../../../shaders/world.wgsl");
    for name in ["wrapMod", "wrapX", "wrapZ", "offZ", "inY", "terrainAt", "at", "matOf", "solidV", "solidAt", "freeQ"] {
        s.push_str(&function(world, name));
        s.push('\n');
    }
    for name in ["rcB1", "rcB2", "rcPlantBits"] {
        s.push_str(&function(include_str!("../../../../shaders/rcore.wgsl"), name));
    }
    s.push_str(
        r#"
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
    W = i32(probeDims.x);
    H = i32(probeDims.y);
    D = i32(probeDims.z);
    let n = probeDims.x * probeDims.y * probeDims.z;
    if (g.x >= n) { return; }
    // Read one lap round the ring (and the torus) on odd probes: the seams' wraps.
    let lap = i32(probeDims.w);
    let x = i32(g.x % probeDims.x) + lap * W;
    let y = i32((g.x / probeDims.x) % probeDims.y);
    var z = i32(g.x / (probeDims.x * probeDims.y));
    if (WRAP_Z) { z -= lap * D; }
    let c = vec3(x, y, z);
    probed[2u * g.x] = at(x, y, z);
    probed[2u * g.x + 1u] = vec4(rcPlantBits(c, false), rcPlantBits(c, true), u32(solidAt(x, y, z)), u32(freeQ(x, y, z)));
}
"#,
    );
    s
}

fn materials() -> Vec<FeedMaterial> {
    (0..=8u8).map(|c| FeedMaterial::of_code(c, matches!(c, 2 | 3))).collect()
}

fn volume(gpu: &Gpu, label: &str) -> wgpu::Texture {
    let (w, h, d) = DIMS;
    gpu.texture(
        label,
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
        wgpu::TextureDimension::D3,
        wgpu::TextureFormat::Rgba8Uint,
        VOLUME_USAGE | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
    )
}

/// One shape a kind: a tree (trunk, 3x3 crown), one crown cell, one trunk cell, a drape
/// and a crown blob over a short trunk. Returns (id, height) per kind.
fn shapes(lib: &mut ShapeLib) -> Vec<(u32, i32)> {
    let cell = |offset, tag, material| ShapeCell { offset, tag, material, rank: 0 };
    let mut tree: Vec<_> = (0..3).map(|y| cell([0, y, 0], 0x00, 1)).collect();
    for dx in -1..=1 {
        for dz in -1..=1 {
            tree.push(cell([dx, 3, dz], 0x10, 2));
        }
    }
    let mut blob = vec![cell([0, 0, 0], 0x00, 1), cell([0, 1, 0], 0x00, 1)];
    for dx in 0..2 {
        for dy in 2..4 {
            for dz in 0..2 {
                blob.push(cell([dx, dy, dz], 0x11, 3));
            }
        }
    }
    let drape = vec![cell([0, 0, 0], 0x20, 4), cell([0, -1, 0], 0x20, 4), cell([1, 0, 0], 0x30, 5)];
    [(tree, 4), (vec![cell([0, 0, 0], 0x10, 2)], 1), (vec![cell([0, 0, 0], 0x00, 1)], 1), (drape, 1), (blob, 4)]
        .into_iter()
        .map(|(cells, top)| (lib.push(&cells, top, None).unwrap(), top))
        .collect()
}

/// The hosted pipeline (feed_world.rs's frame order) beside a stamped twin.
struct Twin {
    live: WorldFeed,
    oracle: WorldFeed,
    life: LifeFeed,
    pages: PlantOccupancy,
    live_vol: wgpu::Texture,
    stamp_vol: wgpu::Texture,
    canopy: wgpu::Texture,
    probe: [wgpu::ComputePipeline; 2],
    levels: [wgpu::TextureView; 2],
    wrap_z: bool,
    clock: f32,
    scrub_fixed: u32,
    frames: u32,
    /// Material edits staged on the hosted world that its volume does not show yet (a
    /// limited compose budget), cell to code; the oracle takes each once the volume shows it.
    owed: BTreeMap<u32, u8>,
    /// Cells compared with the stamp, and stamped plant cells among them, over all frames.
    compared: usize,
    plants_seen: usize,
}

struct Seen {
    /// The published light pages' jobs this frame (`PlantOccupancy::record`).
    jobs: usize,
    composed: u32,
    seen: u32,
    live: Vec<VoxelTexel>,
    stamp: Vec<VoxelTexel>,
    plant_cells: usize,
}

fn frame(gpu: &Gpu, f: impl FnOnce(&mut wgpu::CommandEncoder, &mut Upload<'_>)) {
    let mut ring = UploadRing::new(gpu, 4 << 20, 1);
    let mut encoder = gpu.encoder("plant light twin frame");
    let mut up = ring.begin(gpu, 0).expect("a slot");
    f(&mut encoder, &mut up);
    up.finish(&mut encoder);
    let submission = gpu.queue.submit([encoder.finish()]);
    gpu.wait(Some(submission), Duration::from_secs(20)).expect("the frame finished");
}

impl Twin {
    fn new(gpu: &Gpu, wrap_z: bool, lib: &ShapeLib, terrain: &[u32], marks: &[u32]) -> Twin {
        let (w, _, d) = DIMS;
        let mut live = WorldFeed::new(gpu, DIMS, wrap_z, &materials()).unwrap();
        let mut oracle = WorldFeed::new(gpu, DIMS, wrap_z, &materials()).unwrap();
        frame(gpu, |e, up| {
            let slices = [WholeSlice::Terrain { first: 0, words: terrain }, WholeSlice::Marks { first: 0, words: marks }];
            live.upload_whole(gpu, e, up, &slices).unwrap();
            oracle.upload_whole(gpu, e, up, &slices).unwrap();
        });
        let mut pages = PlantOccupancy::new(gpu, DIMS);
        let (cells, words): (Vec<u32>, Vec<u32>) =
            marks.iter().enumerate().filter(|(_, m)| **m != 0).map(|(i, &m)| (i as u32, m)).unzip();
        pages.marks(true, &cells, &words);
        let canopy = gpu.texture(
            "twin canopy plane",
            wgpu::Extent3d { width: w, height: 2 * d, depth_or_array_layers: 1 },
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba16Uint,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plant light reader probe"),
            source: wgpu::ShaderSource::Wgsl(probe_source().into()),
        });
        let probe = [false, true].map(|lit| {
            gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("plant light reader probe"),
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("WRAP_Z", f64::from(u8::from(wrap_z))), ("LIT", f64::from(u8::from(lit)))],
                    ..Default::default()
                },
                cache: None,
            })
        });
        Twin {
            live,
            oracle,
            life: LifeFeed::new(gpu, DIMS, wrap_z, lib).unwrap(),
            pages,
            live_vol: volume(gpu, "twin hosted volume"),
            stamp_vol: volume(gpu, "twin stamped volume"),
            canopy,
            probe,
            levels: [4, 16].map(|size| gpu.texture("probed light hierarchy",
                wgpu::Extent3d { width: w.div_ceil(size), height: DIMS.1.div_ceil(size),
                    depth_or_array_layers: d.div_ceil(size) }, wgpu::TextureDimension::D3,
                if size == 4 { crate::wgpu_backend::render_core::BRICK1_FORMAT } else { wgpu::TextureFormat::R32Uint },
                VOLUME_USAGE | wgpu::TextureUsages::COPY_SRC).create_view(&Default::default())),
            wrap_z,
            clock: 0.0,
            scrub_fixed: 0,
            frames: 0,
            owed: BTreeMap::new(),
            compared: 0,
            plants_seen: 0,
        }
    }

    /// One frame: the lane and mark edits to both worlds, then the hosted order (apply,
    /// expire, expand, canopy, plant bytes, light pages, terrain-only scrub and compose),
    /// then the stamp of the same published bins and canopy into the oracle's volume.
    fn frame(&mut self, gpu: &Gpu, lanes: &LaneLists, marks: &MarkList, lit: bool) -> Seen {
        let (w, _, d) = DIMS;
        self.clock += 0.5;
        let clock = self.clock;
        let edited = !lanes.material.cells.is_empty() || !lanes.water.cells.is_empty() || !marks.cells.is_empty();
        if edited {
            self.live.stage(lanes, marks).unwrap();
            self.oracle.stage(lanes, marks).unwrap();
        }
        self.pages.marks(false, &marks.cells, &marks.words);
        let mut jobs = 0;
        let Twin { live, oracle, life, pages, live_vol, stamp_vol, canopy, levels, .. } = self;
        frame(gpu, |e, up| {
            live.record_apply(gpu, e, up).unwrap();
            oracle.record_apply(gpu, e, up).unwrap();
            life.expire(clock);
            life.record_expand(gpu, e, None).unwrap();
            let plane = life.record_canopy(gpu, e, clock, None).unwrap();
            e.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &plane.buffer,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 8), rows_per_image: Some(2 * d) },
                },
                canopy.as_image_copy(),
                wgpu::Extent3d { width: w, height: 2 * d, depth_or_array_layers: 1 },
            );
            life.record_plant_bytes(gpu, e).unwrap();
            jobs = pages.record(gpu, e, life, live.marks()).unwrap();
            live.record_scrub(gpu, e, up, live_vol, None, None, SCRUB).unwrap();
            let all = live.bricks();
            live.record_compose(gpu, e, up, live_vol, None, None, all).unwrap();
            pages.resolve(gpu, e, live, live_vol, canopy, lit, &life.last_plant_update().dirty_columns,
                false, Some((&levels[0], &levels[1])), up).unwrap();
            let out = life.out();
            let bins = LifeBins { offsets: out.bins.offsets.clone(), cells: out.bins.cells.clone(), bricks: out.bins.bricks };
            oracle.dirty_all(e, up).unwrap();
            let all = oracle.bricks();
            oracle.record_compose(gpu, e, up, stamp_vol, &bins, lit.then_some(&*canopy), all).unwrap();
        });
        self.frames += 1;
        let counts = self.live.read_counters(gpu).unwrap();
        if self.frames == 1 {
            self.scrub_fixed = counts.scrub_fixed_texels;
        }
        assert_eq!(counts.scrub_fixed_texels, self.scrub_fixed,
            "frame {}: the terrain-only scrub found the hosted volume stale", self.frames);
        let live_tex = self.live.read_volume(gpu, &self.live_vol).unwrap();
        let stamp = self.oracle.read_volume(gpu, &self.stamp_vol).unwrap();
        let plant_cells = self.check(gpu, &live_tex, &stamp, lit);
        self.compared += stamp.len();
        self.plants_seen += plant_cells;
        Seen { jobs, composed: counts.composed, seen: counts.seen, live: live_tex, stamp, plant_cells }
    }

    /// STEP3-LIGHT-TESTS-3: one hosted frame under a terrain compose budget of `budget`
    /// bricks, then the oracle's stamp of the terrain the hosted volume shows. The oracle
    /// takes a material edit only once the hosted volume shows it (each edit flips a cell's
    /// solidity, so the read-back tells), so its stamp is the hosted terrain of this frame
    /// plus the published plants and canopy: what every light reader must see on this
    /// frame, whatever the budget left owed.
    fn frame_budget(&mut self, gpu: &Gpu, edits: &BTreeMap<u32, u8>, lit: bool, budget: u32) -> Seen {
        let (w, _, d) = DIMS;
        self.clock += 0.5;
        let clock = self.clock;
        if !edits.is_empty() {
            let lanes = LaneLists { material: sorted_lane(edits), ..Default::default() };
            self.live.stage(&lanes, &MarkList::default()).unwrap();
            for (&c, &v) in edits {
                assert!(self.owed.insert(c, v).is_none(), "fixture: cell {c} edited again while its edit is owed");
            }
        }
        let mut jobs = 0;
        let Twin { live, life, pages, live_vol, canopy, levels, .. } = self;
        frame(gpu, |e, up| {
            live.record_apply(gpu, e, up).unwrap();
            life.expire(clock);
            life.record_expand(gpu, e, None).unwrap();
            let plane = life.record_canopy(gpu, e, clock, None).unwrap();
            e.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &plane.buffer,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 8), rows_per_image: Some(2 * d) },
                },
                canopy.as_image_copy(),
                wgpu::Extent3d { width: w, height: 2 * d, depth_or_array_layers: 1 },
            );
            life.record_plant_bytes(gpu, e).unwrap();
            jobs = pages.record(gpu, e, life, live.marks()).unwrap();
            live.record_scrub(gpu, e, up, live_vol, None, None, SCRUB).unwrap();
            live.record_compose(gpu, e, up, live_vol, None, None, budget).unwrap();
            pages.resolve(gpu, e, live, live_vol, canopy, lit, &life.last_plant_update().dirty_columns,
                false, Some((&levels[0], &levels[1])), up).unwrap();
        });
        let live_tex = self.live.read_volume(gpu, &self.live_vol).unwrap();
        let shown: BTreeMap<u32, u8> = self.owed.iter()
            .filter(|&(&c, &v)| (live_tex[c as usize].0[0] & 3 != 0) == (v != 0))
            .map(|(&c, &v)| (c, v)).collect();
        self.owed.retain(|c, _| !shown.contains_key(c));
        if !shown.is_empty() {
            let lanes = LaneLists { material: sorted_lane(&shown), ..Default::default() };
            self.oracle.stage(&lanes, &MarkList::default()).unwrap();
        }
        let Twin { oracle, life, stamp_vol, canopy, .. } = self;
        frame(gpu, |e, up| {
            oracle.record_apply(gpu, e, up).unwrap();
            let out = life.out();
            let bins = LifeBins { offsets: out.bins.offsets.clone(), cells: out.bins.cells.clone(), bricks: out.bins.bricks };
            oracle.dirty_all(e, up).unwrap();
            let all = oracle.bricks();
            oracle.record_compose(gpu, e, up, stamp_vol, &bins, lit.then_some(&*canopy), all).unwrap();
        });
        self.frames += 1;
        let counts = self.live.read_counters(gpu).unwrap();
        if self.frames == 1 {
            self.scrub_fixed = counts.scrub_fixed_texels;
        }
        assert_eq!(counts.scrub_fixed_texels, self.scrub_fixed,
            "frame {}: the terrain-only scrub found the hosted volume stale", self.frames);
        let stamp = self.oracle.read_volume(gpu, &self.stamp_vol).unwrap();
        let plant_cells = self.check(gpu, &live_tex, &stamp, lit);
        self.compared += stamp.len();
        self.plants_seen += plant_cells;
        Seen { jobs, composed: counts.composed, seen: counts.seen, live: live_tex, stamp, plant_cells }
    }

    /// Every cell: the readers' `at()` over the resolved light volume
    /// equals the stamped texel, and no skip level hides a stamped plant cell.
    fn check(&self, gpu: &Gpu, live: &[VoxelTexel], stamp: &[VoxelTexel], lit: bool) -> usize {
        let (w, h, d) = DIMS;
        let n = (w * h * d) as usize;
        let bytes = (n * 32) as u64;
        let out = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("probe out"), size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false,
        });
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("probe read"), size: bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
        });
        let dims = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("probe dims"), size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        let lap = self.frames % 2;
        gpu.queue.write_buffer(&dims, 0, bytemuck::cast_slice(&[w, h, d, lap]));
        let pipe = &self.probe[usize::from(lit)];
        let views = [self.pages.resolved(), &self.levels[0], &self.levels[1]];
        let mut entries: Vec<_> = views.iter().enumerate()
            .map(|(i, v)| wgpu::BindGroupEntry { binding: i as u32, resource: wgpu::BindingResource::TextureView(v) })
            .collect();
        entries.push(wgpu::BindGroupEntry { binding: 3, resource: out.as_entire_binding() });
        entries.push(wgpu::BindGroupEntry { binding: 4, resource: dims.as_entire_binding() });
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probe"), layout: &pipe.get_bind_group_layout(0), entries: &entries,
        });
        let mut e = gpu.encoder("plant light reader probe");
        {
            let mut pass = e.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((n as u32).div_ceil(64), 1, 1);
        }
        e.copy_buffer_to_buffer(&out, 0, &read, 0, bytes);
        let words: Vec<u32> = map_read(gpu, e, &read, |b| bytemuck::cast_slice(b).to_vec());
        let mut bad = Vec::new();
        let mut hidden = Vec::new();
        let mut terrain_bad = Vec::new();
        let mut plants = 0;
        for i in 0..n {
            let got = &words[8 * i..8 * i + 4];
            let want = stamp[i].0.map(u32::from);
            if got != &want[..] {
                bad.push(i);
            }
            // Terrain and water readers see the stamp's terrain and water, never a plant.
            let solid = stamp[i].0[0] & 3 != 0;
            if (words[8 * i + 6] != 0) != solid || words[8 * i + 7] != u32::from(stamp[i].0[1]) {
                terrain_bad.push(i);
            }
            // A stamped plant cell: air in the terrain lane, a role slot in `a`.
            let plant = live[i].0[0] & 3 == 0 && u32::from(stamp[i].0[3]) >= PLANT_ROLE_BASE;
            if plant {
                plants += 1;
                let (fine, coarse) = (words[8 * i + 4], words[8 * i + 5]);
                if fine & 4 == 0 || coarse & 4 == 0 {
                    hidden.push((i, fine, coarse));
                }
            }
        }
        let at = |i: usize| (i as u32 % w, i as u32 / w % h, i as u32 / (w * h));
        assert!(
            bad.is_empty(),
            "torus {} frame {} lap {lap} lit {lit}: {} cells read unlike the stamp; first {:?}: read {:?}, stamped {:?}, hosted texel {:?}",
            self.wrap_z, self.frames, bad.len(),
            bad.first().map(|&i| at(i)),
            bad.first().map(|&i| &words[8 * i..8 * i + 4]),
            bad.first().map(|&i| stamp[i]),
            bad.first().map(|&i| live[i]),
        );
        assert!(
            hidden.is_empty(),
            "torus {} frame {}: {} stamped plant cells sit under an empty skip level; first {:?} (4^3 bits {:?}, 16^3 bits {:?})",
            self.wrap_z, self.frames, hidden.len(),
            hidden.first().map(|h| at(h.0)), hidden.first().map(|h| h.1), hidden.first().map(|h| h.2),
        );
        assert!(terrain_bad.is_empty(), "torus {} frame {}: {} cells' solidAt/freeQ differ from the stamp; first {:?}",
            self.wrap_z, self.frames, terrain_bad.len(), terrain_bad.first().map(|&i| at(i)));
        // STEP3-LIGHT-TESTS-3: each skip level is exactly the OR of its cells' bits over the
        // stamp (`rcore_bricks.wgsl`'s contract: 1 solid, 2 a drawn part 1-6, 4 a sun part
        // 1,2,3,5,6, 8 water in an open cell). Not only never hiding a caster: a block whose
        // last plant left reads without plant bits, and a block's terrain bits stay.
        let bits = |t: &VoxelTexel| {
            let (r, g) = (u32::from(t.0[0]), t.0[1]);
            let part = (r >> 2) & 7;
            u32::from(r & 3 != 0) | u32::from((1..=6).contains(&part)) << 1
                | u32::from(matches!(part, 1 | 2 | 3 | 5 | 6)) << 2 | u32::from(r & 3 == 0 && g != 0) << 3
        };
        let blocks = |size: u32| (w.div_ceil(size), h.div_ceil(size));
        let block = |i: usize, size: u32| {
            let (bw, bh) = blocks(size);
            let (x, y, z) = at(i);
            (x / size + bw * (y / size + bh * (z / size))) as usize
        };
        let mut levels = [vec![0u32; (blocks(4).0 * blocks(4).1 * d.div_ceil(4)) as usize],
            vec![0u32; (blocks(16).0 * blocks(16).1 * d.div_ceil(16)) as usize]];
        for (i, t) in stamp.iter().enumerate() {
            levels[0][block(i, 4)] |= bits(t);
            levels[1][block(i, 16)] |= bits(t);
        }
        let skip_bad: Vec<_> = (0..n).filter(|&i| words[8 * i + 4] != levels[0][block(i, 4)] || words[8 * i + 5] != levels[1][block(i, 16)])
            .map(|i| (at(i), [words[8 * i + 4], levels[0][block(i, 4)]], [words[8 * i + 5], levels[1][block(i, 16)]]))
            .collect();
        assert!(skip_bad.is_empty(),
            "torus {} frame {} lap {lap}: {} cells read a skip level unlike the OR of the stamp's cells; first {:?} (4^3 read/want, 16^3 read/want)",
            self.wrap_z, self.frames, skip_bad.len(), skip_bad.first());
        let errors = gpu.take_errors();
        assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
        plants
    }
}

fn sorted_lane(edits: &BTreeMap<u32, u8>) -> LaneList {
    LaneList { cells: edits.keys().copied().collect(), vals: edits.values().copied().collect() }
}

fn random_mark(rng: &mut Rng) -> u32 {
    let k = rng.below(10);
    // A vine has no part (`is_vine`); the others a part and glyph.
    let life = if k < 3 { (1 + rng.below(7)) << 3 } else { (rng.next() & 0x3F) | 1 };
    // `a` stays below the plant role slots so a stamped plant is told by its `a` alone.
    let mut word = life | (rng.next() & 0xFF) << 8 | rng.below(200) << 16;
    if k != 9 {
        word |= PRESENT;
    }
    if rng.below(4) == 0 {
        word |= OVER;
    }
    if rng.below(3) == 0 {
        word |= FROM_CANOPY;
    }
    word
}

#[derive(Clone, Copy)]
struct Stand {
    kind: usize,
    at: (u32, u32, u32),
}

fn record(shapes: &[(u32, i32)], slot: u32, s: Stand, canopy: bool) -> GpuInstance {
    let (shape, top) = shapes[s.kind];
    let mut r = instance(slot, shape, s.at);
    if canopy {
        r.site = s.at.0 | s.at.2 << 16;
        r.discs[0] = pack_disc((s.at.1 as i32 + top - 1) as u16, 300 + 40 * (slot % 10) as u16, 2, 4);
    }
    r
}

/// The last cell of the torus is bit 63 of its 4³ block. Its 16³ parent is half height.
/// No terrain brick is composed after installation. Both levels keep the same
/// class flags, even when the crown lets all the light through.
#[test]
fn plant_only_edits_refresh_sun_masks_without_changing_occupancy() {
    let Ok(gpu) = Gpu::open() else {
        eprintln!("skipped: no GPU device");
        return;
    };
    let (w, h, d) = DIMS;
    let air = vec![0; (w * h * d) as usize];
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let shapes = shapes(&mut lib);
    let mut twin = Twin::new(&gpu, true, &lib, &air, &air);
    let at = (w - 1, h - 1, d - 1);
    let high = 1u32 << 31;
    // One crown in its column. Transmission 0 and 1023/1024 quantize to
    // 0/15 and 15/15, so the hash cannot change either answer.
    for (kind, transmission, expected, label) in [
        (1, 0,    [6, 0, high, high], "opaque crown"),
        (1, 1023, [6, 0, 0, 0],       "open crown"),
        (1, 0,    [6, 0, high, high], "opaque again"),
        (2, 0,    [6, 0, high, 0],    "trunk changes only the detail mask"),
    ] {
        let mut stand = record(&shapes, 0, Stand { kind, at }, true);
        stand.discs[0] = pack_disc(at.1 as u16, transmission, 0, 0);
        twin.life.upsert(&[stand]);
        let seen = twin.frame(&gpu, &LaneLists::default(), &MarkList::default(), true);
        if twin.frames > 1 {
            assert_eq!(seen.composed, 0, "{label} should update via plant pages alone");
        }
        let bytes = super::read_raw(&gpu, twin.levels[0].texture(), 16);
        let last = bytemuck::pod_read_unaligned::<[u32; 4]>(&bytes[bytes.len() - 16..]);
        assert_eq!(last, expected, "{label}");
    }
}

/// **Plant light pages read like the stamped volume after any plant edit sequence.**
/// Fixed seeds, a ring and a torus. Each frame takes random births, removals, reshapes,
/// moves, leaves (fades), terrain digs under stands and terrain raised into crowns, water
/// over stands and mark edits on plant cells (vines, marks over plants, canopy-shaded
/// marks); stands sit at the ring's x seam, the torus z seam and alone at 16-cell block
/// corners. A dense edit is published in batches (a small revision budget stands in for
/// the 2,048-slot boundary: the batching is the same) and every frame of it is checked
/// against the stamp of the front revision's bins. Then churn: pages come and go without
/// the atlas growing. A plant-only frame composes no terrain brick and leaves the hosted
/// volume byte-identical while light pages are published.
#[test]
fn plant_light_pages_read_like_the_stamped_volume_after_random_edits() {
    let Ok(gpu) = Gpu::open() else {
        eprintln!("skipped: no GPU device");
        return;
    };
    let (w, h, d) = DIMS;
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let shapes = shapes(&mut lib);
    for (wrap_z, seed) in [(false, 0x5eed_1234_u64), (true, 0x0dd_ba11_u64)] {
        let mut rng = Rng(seed);
        let n = (w * h * d) as usize;
        let mut terrain = vec![0u32; n];
        let mut marks = vec![0u32; n];
        for z in 0..d {
            for x in 0..w {
                let top = if rng.below(9) == 0 { 3 + rng.below(6) } else { 3 };
                for y in 0..h {
                    let i = idx(x, y, z) as usize;
                    let pond = (40..52).contains(&x) && (4..12).contains(&z) && (3..7).contains(&y);
                    let code = if y < top { 1 + (x + z) % 3 } else { 0 };
                    terrain[i] = terrain_word(code as u8, if pond { 180 } else { 0 }, (x * 7 + y) as u8);
                    if code == 0 && rng.below(40) == 0 {
                        marks[i] = random_mark(&mut rng);
                    }
                }
            }
        }
        let mut twin = Twin::new(&gpu, wrap_z, &lib, &terrain, &marks);
        let mut stands: BTreeMap<u32, Stand> = BTreeMap::new();
        // Fixed stands: alone at 16-cell block corners and across block borders, on the
        // ring's x seam and the torus z seam, and under the pond's water.
        let fixed = [
            Stand { kind: 1, at: (16, 16, 16) },
            Stand { kind: 1, at: (31, 15, 31) },
            Stand { kind: 2, at: (47, 20, 0) },
            Stand { kind: 0, at: (w - 1, 10, 9) },
            Stand { kind: 0, at: (0, 12, d - 1) },
            Stand { kind: 1, at: (w - 1, 8, d - 1) },
            Stand { kind: 0, at: (44, 3, 6) },
            Stand { kind: 4, at: (15, 7, 15) },
        ];
        for (k, s) in fixed.iter().enumerate() {
            stands.insert(k as u32, *s);
        }
        let mut next = fixed.len() as u32;
        let random_stand = |rng: &mut Rng| {
            let kind = rng.below(shapes.len() as u32) as usize;
            Stand { kind, at: (rng.below(w), 3 + rng.below(h - 9), rng.below(d)) }
        };
        for _ in 0..40 {
            stands.insert(next, random_stand(&mut rng));
            next += 1;
        }
        let records: Vec<_> = stands.iter().map(|(&slot, &s)| record(&shapes, slot, s, slot % 3 == 0)).collect();
        twin.life.upsert(&records);
        let seen = twin.frame(&gpu, &LaneLists::default(), &MarkList::default(), true);
        assert!(seen.jobs > 0 && seen.plant_cells > 50, "installation published {} jobs, {} plant cells", seen.jobs, seen.plant_cells);
        let mut last = seen.live;
        let mut stamped_changes = 0;
        let mut previous_stamp = seen.stamp;
        for step in 0..16 {
            let mut lanes: [BTreeMap<u32, u8>; 2] = Default::default();
            let mut mark_edits: BTreeMap<u32, u32> = BTreeMap::new();
            let terrain_step = step % 3 == 2;
            let mut ups = Vec::new();
            let mut removes = Vec::new();
            let mut leaves = Vec::new();
            for _ in 0..2 + rng.below(5) {
                let live: Vec<u32> = stands.keys().copied().collect();
                let pick = live[rng.below(live.len() as u32) as usize];
                match rng.below(6) {
                    0 => {
                        let s = random_stand(&mut rng);
                        stands.insert(next, s);
                        ups.push(record(&shapes, next, s, rng.below(2) == 0));
                        next += 1;
                    }
                    1 if pick >= fixed.len() as u32 => {
                        stands.remove(&pick);
                        removes.push(pick);
                    }
                    2 => {
                        // A reshape fades between the two shapes from now.
                        let old = stands[&pick];
                        let new = Stand { kind: (old.kind + 1 + rng.below(4) as usize) % shapes.len(), ..old };
                        stands.insert(pick, new);
                        let mut r = record(&shapes, pick, new, pick % 3 == 0);
                        r.prev_shape = shapes[old.kind].0;
                        r.t0 = twin.clock;
                        ups.push(r);
                    }
                    3 if pick >= fixed.len() as u32 => {
                        let mut s = stands[&pick];
                        s.at = ((s.at.0 + 1 + rng.below(3)) % w, s.at.1, (s.at.2 + rng.below(2)) % d);
                        stands.insert(pick, s);
                        ups.push(record(&shapes, pick, s, pick % 3 == 0));
                    }
                    4 if pick >= fixed.len() as u32 => {
                        stands.remove(&pick);
                        leaves.push(pick);
                    }
                    _ => {
                        // A mark onto a stand's own cells, or a removal of one.
                        let s = stands[&pick];
                        let cell = idx(s.at.0, (s.at.1 + rng.below(3)).min(h - 1), s.at.2);
                        mark_edits.insert(cell, if rng.below(4) == 0 { 0 } else { random_mark(&mut rng) });
                    }
                }
            }
            if terrain_step {
                // Dig out the ground under one stand; raise terrain into another's crown;
                // flood a third; and move some marks onto plant cells.
                let live: Vec<Stand> = stands.values().copied().collect();
                for k in 0..3 {
                    let s = live[rng.below(live.len() as u32) as usize];
                    let (x, y, z) = s.at;
                    match k {
                        0 => {
                            for yy in y.saturating_sub(2)..y {
                                lanes[0].insert(idx(x, yy, z), 0);
                            }
                        }
                        1 => {
                            lanes[0].insert(idx(x, (y + 3).min(h - 1), z), 2);
                        }
                        _ => {
                            for yy in y..(y + 4).min(h) {
                                lanes[1].insert(idx(x, yy, z), 90 + rng.below(100) as u8);
                            }
                        }
                    }
                }
            }
            // The mark lane must not lose its marks in the hosted volume; `marks()` sees
            // exactly what the hosted apply sees.
            let mark_list = MarkList { cells: mark_edits.keys().copied().collect(), words: mark_edits.values().copied().collect() };
            let lane_lists = LaneLists { material: sorted_lane(&lanes[0]), water: sorted_lane(&lanes[1]), ..Default::default() };
            let plant_only = lane_lists.material.cells.is_empty() && lane_lists.water.cells.is_empty() && mark_list.cells.is_empty();
            let plants_changed = !ups.is_empty() || !removes.is_empty() || !leaves.is_empty();
            twin.life.upsert(&ups);
            twin.life.remove(&removes);
            twin.life.leave(&leaves, twin.clock);
            let seen = twin.frame(&gpu, &lane_lists, &mark_list, true);
            if plant_only {
                assert_eq!((seen.seen, seen.composed), (0, 0), "step {step}: a plant-only frame composed terrain");
                assert!(seen.live == last, "step {step}: a plant-only frame wrote the hosted volume");
                if plants_changed {
                    assert!(seen.jobs > 0, "step {step}: a plant edit published no light page");
                }
            }
            stamped_changes += usize::from(seen.stamp != previous_stamp);
            previous_stamp = seen.stamp;
            last = seen.live;

            if step == 8 {
                // A dense edit: each batch publishes nothing until the revision is whole.
                twin.life.set_revision_budget(3);
                let mut dense = Vec::new();
                for (&slot, s) in stands.iter_mut().filter(|(slot, _)| **slot >= fixed.len() as u32).take(10) {
                    s.at = ((s.at.0 + 5) % w, s.at.1, s.at.2);
                    dense.push(record(&shapes, slot, *s, slot % 3 == 0));
                }
                twin.life.upsert(&dense);
                let mut batches = 0;
                loop {
                    let seen = twin.frame(&gpu, &LaneLists::default(), &MarkList::default(), true);
                    assert_eq!(seen.composed, 0, "a dense plant edit composed terrain");
                    batches += 1;
                    if !twin.life.staging_revision() {
                        break;
                    }
                    assert!(batches < 20, "the dense revision never published");
                }
                assert!(batches >= 3, "the dense edit published in {batches} frames, not in batches");
                twin.life.set_revision_budget(2048);
            }
        }
        assert!(stamped_changes >= 8, "the edit sequence changed the stamp in only {stamped_changes} steps");

        // Churn: single stands come and go in otherwise empty pages. Released pages give
        // their atlas slots back, so the atlas stops growing after the first cycle. The
        // edited world above keeps nearly every page resident (its stands and its
        // canopy-shaded marks), so churn runs in its own plant-free, mark-free twin where
        // each churn stand is alone in its 8-cell page: a page that keeps its slot after
        // its last stand left leaks 8 slots a cycle, past the atlas's headroom.
        let bare_marks = vec![0u32; n];
        let mut churner = Twin::new(&gpu, wrap_z, &lib, &terrain, &bare_marks);
        let churn: Vec<u32> = (500..508).collect();
        let mut heights = Vec::new();
        let mut churn_cells = 0;
        for cycle in 0..8u32 {
            let born: Vec<_> = churn.iter().enumerate()
                .map(|(k, &slot)| record(&shapes, slot, Stand { kind: 1, at: (8 * k as u32 + 3 * (cycle % 2), 21, 2 + 9 * (cycle % 3)) }, false))
                .collect();
            churner.life.upsert(&born);
            let seen = churner.frame(&gpu, &LaneLists::default(), &MarkList::default(), true);
            assert!(seen.jobs > 0, "cycle {cycle}: the churn stands published no page");
            churn_cells += seen.plant_cells;
            churner.life.remove(&churn);
            let seen = churner.frame(&gpu, &LaneLists::default(), &MarkList::default(), true);
            assert!(seen.jobs > 0, "cycle {cycle}: emptied pages published nothing");
            assert_eq!(seen.plant_cells, 0, "cycle {cycle}: a churn stand outlived its removal");
            heights.push(churner.pages.texture().height());
        }
        assert!(churn_cells >= 8 * 8, "fixture: the churn stands drew {churn_cells} stamped cells");
        assert!(heights.iter().all(|&h| h == heights[0]), "the light atlas grew under churn: rows {heights:?}");
        // Remove every stand: no reader sees a plant (the stamp holds none either).
        let all: Vec<u32> = stands.keys().copied().collect();
        twin.life.remove(&all);
        // Stands that left fade out over a few frames; each frame is still checked against
        // the stamp, and the fades must end.
        let mut fading = 0;
        while twin.frame(&gpu, &LaneLists::default(), &MarkList::default(), true).plant_cells != 0 {
            fading += 1;
            assert!(fading < 32, "leaving stands never finished fading");
        }
        // Unlit, the canopy byte of a mark is its own (no plane), as the stamp's was.
        twin.life.upsert(&records);
        twin.frame(&gpu, &LaneLists::default(), &MarkList::default(), false);
        eprintln!("torus {wrap_z}: {} frames, {} cells compared, {} stamped plant cells among them, {stamped_changes} stamp changes; churn {} frames, {churn_cells} plant cells, atlas rows {heights:?}",
            twin.frames, twin.compared, twin.plants_seen, churner.frames);
    }
}

/// STEP3-LIGHT-TESTS-3: **a one-brick terrain compose budget never shows a wrong light
/// frame.** One 16-cube block (x 48..63, y 0..15, z 16..31: on the ring's x seam, and the
/// torus's z seam) holds a tall canopy stand T alone in its four pages, a canopy-shaded mark
/// in the page below T (alone there), a stand S whose crown is raised into, and a stand U whose trunk
/// starts buried. Terrain edits in five bricks (a crown cell made solid, U's buried trunk
/// freed, a T trunk cell made solid, plain air, another block's ground) go up one brick a
/// frame. While they are owed: T leaves (its pages are evicted, the mark's canopy shade
/// changes on a frame without terrain work), then terrain and a birth in T's evicted brick
/// land on one frame, then the owed bricks compose on frames without plant change; then T
/// comes back over freed cells under the same budget. Every frame, every cell (both laps) is
/// compared with the stamp of the terrain the hosted volume shows that frame plus the
/// published plants, and both skip levels with the OR of that stamp. Rejects plants lost
/// when their brick recomposes alone, a page change resolved over terrain the hosted volume
/// does not hold, a canopy mark left with the evicted stand's shade, stale skip bits of an
/// evicted page, and a resolve that waits for the terrain to catch up.
#[test]
fn a_one_brick_terrain_budget_never_shows_a_wrong_light_frame() {
    let Ok(gpu) = Gpu::open() else {
        eprintln!("skipped: no GPU device");
        return;
    };
    let (w, h, d) = DIMS;
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let shapes = shapes(&mut lib);
    let n = (w * h * d) as usize;
    let ground = 3;
    let mut terrain = vec![0u32; n];
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                let code = if y < ground { 1 + (x + z) % 3 } else { 0 };
                terrain[idx(x, y, z) as usize] = terrain_word(code as u8, 0, (x * 7 + y) as u8);
            }
        }
    }
    // Present, b from the canopy; a part-3 glyph with its own b and a.
    let mark_cell = idx(57, 4, 25);
    let mut marks = vec![0u32; n];
    marks[mark_cell as usize] = PRESENT | FROM_CANOPY | 0x0B | 0x40 << 8 | 37 << 16;
    let tall = Stand { kind: 0, at: (56, 9, 24) };
    let (t, s, u, v, q, r) = (30u32, 31, 32, 33, 34, 35);
    let stands = [
        record(&shapes, t, tall, true),
        record(&shapes, s, Stand { kind: 0, at: (50, 3, 18) }, false),
        record(&shapes, u, Stand { kind: 0, at: (53, 1, 29) }, false),
        record(&shapes, v, Stand { kind: 4, at: (10, 3, 8) }, true),
    ];
    let budget = 1;
    for wrap_z in [false, true] {
        let mut twin = Twin::new(&gpu, wrap_z, &lib, &terrain, &marks);
        twin.life.upsert(&stands);
        let all = twin.live.bricks();
        let installed = twin.frame_budget(&gpu, &BTreeMap::new(), true, all);
        assert!(installed.plant_cells > 20, "fixture: the stands drew {} stamped cells", installed.plant_cells);
        let mut lagging = 0;
        let mut step = |twin: &mut Twin, edits: &[((u32, u32, u32), u8)], what: &str| {
            let edits: BTreeMap<u32, u8> = edits.iter().map(|&((x, y, z), code)| (idx(x, y, z), code)).collect();
            let seen = twin.frame_budget(&gpu, &edits, true, budget);
            assert!(seen.composed <= budget, "{what}: the budget let {} bricks compose", seen.composed);
            lagging += usize::from(!twin.owed.is_empty());
            seen
        };
        let before = step(&mut twin, &[
            ((51, 6, 19), 2),
            ((53, 1, 29), 0),
            ((53, 2, 29), 0),
            ((56, 10, 24), 2),
            ((52, 13, 30), 2),
            ((20, 2, 5), 0),
        ], "terrain in five bricks");
        assert!(twin.owed.len() >= 3, "fixture: {} edits owed after the first budget frame", twin.owed.len());
        // STEP3-LIGHT-TESTS-4: the mark's 8-cell page holds no stand cell and no terrain
        // edit, so nothing but its canopy dependence can bring it into a resolve when T's
        // canopy leaves (with U's crown in it, U's page and brick refreshed it by chance).
        let page = |c: u32| ((c % w) / 8, (c / w % h) / 8, (c / (w * h)) / 8);
        assert!(before.stamp.iter().enumerate().all(|(i, t)| page(i as u32) != page(mark_cell)
            || t.0[0] & 3 != 0 || u32::from(t.0[3]) < PLANT_ROLE_BASE), "fixture: a stand draws into the canopy mark's page");
        assert!(twin.owed.keys().all(|&c| page(c) != page(mark_cell)), "fixture: a terrain edit lies in the canopy mark's page");
        twin.life.remove(&[t]);
        let removed = step(&mut twin, &[], "T leaves");
        assert!(removed.jobs > 0, "T's removal published no page");
        assert!(!twin.owed.is_empty(), "fixture: the terrain caught up before T left");
        assert_ne!(before.stamp[mark_cell as usize], removed.stamp[mark_cell as usize],
            "fixture: the mark's stamped shade does not follow T's canopy");
        twin.life.upsert(&[
            record(&shapes, q, Stand { kind: 2, at: (58, 12, 26) }, false),
            record(&shapes, r, Stand { kind: 0, at: (40, 5, 5) }, true),
        ]);
        step(&mut twin, &[((60, 4, 28), 2), ((50, 9, 22), 2)], "terrain and a birth in T's evicted brick");
        let mut frames = 0;
        while !twin.owed.is_empty() {
            step(&mut twin, &[], "the owed bricks compose");
            frames += 1;
            assert!(frames < 16, "the owed terrain never composed: {:?}", twin.owed);
        }
        // T comes back over its freed trunk cell and S's crown cell, both dug back to air.
        twin.life.upsert(&[record(&shapes, t, tall, true)]);
        step(&mut twin, &[((51, 6, 19), 0), ((56, 10, 24), 0), ((44, 2, 20), 0)], "T returns over freed cells");
        // STEP3-LIGHT-TESTS-4: the light goes off and on again while terrain is still owed,
        // on frames with no plant or terrain edit: unlit, the canopy mark reads its own shade
        // byte, lit again T's canopy (both checked against that frame's stamp).
        assert!(!twin.owed.is_empty(), "fixture: the terrain caught up before the light toggled");
        let unlit = twin.frame_budget(&gpu, &BTreeMap::new(), false, budget);
        let relit = twin.frame_budget(&gpu, &BTreeMap::new(), true, budget);
        assert_ne!(unlit.stamp[mark_cell as usize], relit.stamp[mark_cell as usize],
            "fixture: the mark's stamped shade does not follow the light");
        while !twin.owed.is_empty() {
            step(&mut twin, &[], "the second edit composes");
            frames += 1;
            assert!(frames < 32, "the second edit never composed: {:?}", twin.owed);
        }
        assert!(lagging >= 5, "fixture: only {lagging} frames ran with terrain owed");
        eprintln!("torus {wrap_z}: {} frames, {lagging} with terrain owed, {} cells compared, {} stamped plant cells",
            twin.frames, twin.compared, twin.plants_seen);
    }
}
