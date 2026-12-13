//! Independent RF-WORLD contracts: CPU models follow render-feed plan §§1.1, 4.1–4.6.
//! The existing tests supply no expected data. Fixtures deliberately fit in tiny headless worlds.
#![forbid(unsafe_code)]

use super::super::*;
use crate::voxel::VoxelTexel;
use crate::wgpu_backend::sky_bake::SkyBakeTables;
use crate::wgpu_backend::upload::UploadRing;
use std::collections::{BTreeMap, BTreeSet};

type Dims = (u32, u32, u32);
const PRESENT: u32 = 1 << 24;
const OVER: u32 = 1 << 25;
const CANOPY: u32 = 1 << 26;

fn gpu() -> Option<Gpu> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("SKIPPED independent RF-WORLD: GPU unavailable: {e}");
            return None;
        }
    };
    if !roof_storage_ok(&gpu) {
        eprintln!("SKIPPED independent RF-WORLD: GPU lacks R8Uint storage");
        return None;
    }
    eprintln!(
        "independent RF-WORLD: executing headless compute on {}",
        gpu.name
    );
    Some(gpu)
}

fn submit<R>(gpu: &Gpu, f: impl FnOnce(&mut wgpu::CommandEncoder, &mut Upload<'_>) -> R) -> R {
    let mut ring = UploadRing::new(gpu, 4096, 1);
    let mut enc = gpu.encoder("independent RF-WORLD");
    let mut up = ring.begin(gpu, 0).unwrap();
    let result = f(&mut enc, &mut up);
    up.finish(&mut enc);
    let submission = gpu.queue.submit([enc.finish()]);
    gpu.wait(Some(submission), Duration::from_secs(20)).unwrap();
    result
}

fn n((w, h, d): Dims) -> usize {
    (w * h * d) as usize
}
fn at((w, h, _): Dims, x: u32, y: u32, z: u32) -> usize {
    ((z * h + y) * w + x) as usize
}
fn xyz((w, h, _): Dims, i: usize) -> (u32, u32, u32) {
    let i = i as u32;
    (i % w, i / w % h, i / (w * h))
}
fn brick(d: Dims, i: usize) -> u32 {
    let (x, y, z) = xyz(d, i);
    (z / 8 * d.1.div_ceil(8) + y / 8) * d.0.div_ceil(8) + x / 8
}
fn reduced((w, h, d): Dims, side: u32) -> Dims {
    (w.div_ceil(side), h.div_ceil(side), d.div_ceil(side))
}
fn materials() -> Vec<FeedMaterial> {
    (0..9)
        .map(|code| FeedMaterial::of_code(code, code % 2 == 1))
        .collect()
}
fn texture(gpu: &Gpu, d: Dims, format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.texture(
        "independent fixture",
        wgpu::Extent3d {
            width: d.0,
            height: d.1,
            depth_or_array_layers: d.2,
        },
        wgpu::TextureDimension::D3,
        format,
        wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
    )
}
fn write(
    gpu: &Gpu,
    tex: &wgpu::Texture,
    origin: (u32, u32, u32),
    d: Dims,
    bytes: &[u8],
    stride: u32,
) {
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: origin.0,
                y: origin.1,
                z: origin.2,
            },
            aspect: wgpu::TextureAspect::All,
        },
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(d.0 * stride),
            rows_per_image: Some(d.1),
        },
        wgpu::Extent3d {
            width: d.0,
            height: d.1,
            depth_or_array_layers: d.2,
        },
    );
}
fn load(gpu: &Gpu, d: Dims, wrap: bool, terrain: &[u32], marks: &[u32]) -> WorldFeed {
    let mut feed = WorldFeed::new(gpu, d, wrap, &materials()).unwrap();
    submit(gpu, |e, up| {
        feed.upload_whole(
            gpu,
            e,
            up,
            &[
                WholeSlice::Terrain {
                    first: 0,
                    words: terrain,
                },
                WholeSlice::Marks {
                    first: 0,
                    words: marks,
                },
            ],
        )
        .unwrap()
    });
    feed.take_columns();
    feed
}
fn apply_cpu(t: &mut [u32], m: &mut [u32], lanes: &LaneLists, marks: &MarkList) {
    for (list, byte) in [(&lanes.material, 0), (&lanes.water, 1), (&lanes.pore, 2)] {
        for (&i, &value) in list.cells.iter().zip(&list.vals) {
            let mut bytes = t[i as usize].to_le_bytes();
            bytes[byte] = value;
            t[i as usize] = u32::from_le_bytes(bytes);
        }
    }
    for (&i, &word) in marks.cells.iter().zip(&marks.words) {
        m[i as usize] = word;
    }
}

/// Select among semantic candidates, then encode. No GPU packing or compose helper is used.
fn texels(d: Dims, t: &[u32], m: &[u32], life: &[LifeCell], canopy: bool) -> Vec<VoxelTexel> {
    t.iter()
        .enumerate()
        .map(|(i, &word)| {
            let [code, water, pore, _] = word.to_le_bytes();
            let mut out = VoxelTexel::pack_built(code, 0, 0, 0.0, true, 0.0, 0).0;
            out[1] = water;
            out[2] = if code % 2 == 1 { pore } else { 0 };
            if code != 0 {
                return VoxelTexel(out);
            }
            let mark = m[i];
            let vine = mark & PRESENT != 0 && mark & 7 == 0;
            let plant = life
                .iter()
                .enumerate()
                .filter(|(_, p)| p.cell as usize == i && (p.priority != 2 || (water == 0 && !vine)))
                // RF-CLAIM-ORDER: a trunk (part 1) before a crown, then the stand the stamp
                // placed later, then the earlier entry; never the slot.
                .min_by_key(|(order, p)| (p.priority, p.life & 7 != 1, std::cmp::Reverse(p.order), *order));
            let mark_priority = if mark & OVER != 0 { 0 } else { 3 };
            if mark & PRESENT != 0 && plant.is_none_or(|(_, p)| mark_priority <= p.priority) {
                out[0] |= (mark as u8 & 63) << 2;
                out[2] = (mark >> 8) as u8;
                out[3] = (mark >> 16) as u8;
                if canopy && mark & CANOPY != 0 {
                    let y = xyz(d, i).1;
                    let mut transmission = 255u32;
                    for (height, value) in [(7, 192), (3, 128), (1, 64), (0, 32)] {
                        if height > y {
                            transmission = value;
                        }
                    }
                    out[2] = ((transmission * 15 + 127) / 255) as u8;
                }
            } else if let Some((_, p)) = plant {
                out[0] |= p.life << 2;
                out[2] = p.b;
                out[3] = 0;
            }
            VoxelTexel(out)
        })
        .collect()
}

/// Occupancy is the union of terrain, drawn life, shadowing life and open-water classes.
/// Aggregate directly from cell coordinates at each scale, independently of the GPU's two passes.
fn hierarchy(d: Dims, cells: &[VoxelTexel], side: u32) -> Vec<u32> {
    let blocks = reduced(d, side);
    let mut out = vec![0; n(blocks)];
    for (i, v) in cells.iter().enumerate() {
        let material = v.0[0] & 3;
        let part = (v.0[0] >> 2) & 7;
        let mut classes = 0;
        if material != 0 {
            classes |= 1;
        }
        if (1..=6).contains(&part) {
            classes |= 2;
        }
        if [1, 2, 3, 5, 6].contains(&part) {
            classes |= 4;
        }
        if material == 0 && v.0[1] > 0 {
            classes |= 8;
        }
        let (x, y, z) = xyz(d, i);
        out[at(blocks, x / side, y / side, z / side)] |= classes;
    }
    out
}
/// Search strictly above each cell, rather than reproducing roof_table's descending scan.
fn roof(d: Dims, t: &[u32]) -> Vec<u8> {
    (0..n(d))
        .map(|i| {
            let (x, y, z) = xyz(d, i);
            (y + 1..d.1)
                .find(|&above| t[at(d, x, above, z)] & 255 != 0)
                .map_or(0, |above| (above - y).min(255) as u8)
        })
        .collect()
}
fn dirty(feed: &WorldFeed, gpu: &Gpu) -> BTreeSet<u32> {
    feed.read_dirty(gpu)
        .unwrap()
        .iter()
        .enumerate()
        .flat_map(|(word, &bits)| {
            (0..32)
                .filter(move |b| bits & (1 << b) != 0)
                .map(move |b| word as u32 * 32 + b)
        })
        .collect()
}
fn list(entries: impl IntoIterator<Item = (u32, u8)>) -> LaneList {
    let sorted: BTreeMap<_, _> = entries.into_iter().collect();
    LaneList {
        cells: sorted.keys().copied().collect(),
        vals: sorted.values().copied().collect(),
    }
}
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }
}
struct Planes {
    volume: wgpu::Texture,
    l1: wgpu::Texture,
    l2: wgpu::Texture,
    roof: wgpu::Texture,
}
impl Planes {
    fn new(gpu: &Gpu, d: Dims) -> Self {
        Self {
            volume: texture(gpu, d, wgpu::TextureFormat::Rgba8Uint),
            l1: texture(gpu, reduced(d, 4), crate::wgpu_backend::render_core::BRICK1_FORMAT),
            l2: texture(gpu, reduced(d, 16), wgpu::TextureFormat::R32Uint),
            roof: texture(gpu, d, wgpu::TextureFormat::R8Uint),
        }
    }
    fn derive(&self, gpu: &Gpu, f: &WorldFeed, e: &mut wgpu::CommandEncoder, up: &mut Upload<'_>) {
        f.record_hierarchy(
            gpu,
            e,
            up,
            &self.volume,
            (
                &self.l1.create_view(&Default::default()),
                &self.l2.create_view(&Default::default()),
            ),
            false,
        )
        .unwrap();
        f.record_roof(gpu, e, up, &self.roof, false).unwrap();
    }
    fn check(&self, gpu: &Gpu, f: &WorldFeed, d: Dims, v: &[VoxelTexel], t: &[u32]) {
        assert_eq!(f.read_volume(gpu, &self.volume).unwrap(), v, "volume");
        assert_eq!(
            f.read_bricks(gpu, &self.l1).unwrap(),
            hierarchy(d, v, 4),
            "level 1"
        );
        assert_eq!(
            f.read_bricks(gpu, &self.l2).unwrap(),
            hierarchy(d, v, 16),
            "level 2"
        );
        assert_eq!(f.read_roof(gpu, &self.roof).unwrap(), roof(d, t), "roof");
    }
}

fn pipeline(wrap: bool) {
    let Some(gpu) = gpu() else { return };
    let d = (19, 11, 21); // Partial edges at both hierarchy scales; several level-2 blocks.
    let mut rng = Rng(0x4d59_5df4_d0f3_3173);
    let mut t: Vec<_> = (0..n(d))
        .map(|_| {
            let r = rng.next();
            (if r % 5 == 0 { r % 8 + 1 } else { 0 })
                | ((r >> 8 & 255) << 8)
                | ((r >> 16 & 255) << 16)
        })
        .collect();
    let mut m = vec![0; n(d)];
    let life: Vec<_> = (0..90)
        .map(|k| LifeCell {
            cell: rng.next() % n(d) as u32,
            priority: 1 + (k % 2) as u8,
            slot: 100 - k,
            life: 1 + (k % 6) as u8,
            b: k as u8,
            leaving: k % 2 != 0,
            order: k % 3,
        })
        .collect();
    let bins = LifeBins::build(&gpu, d, &life).unwrap();
    let mut f = load(&gpu, d, wrap, &t, &m);
    let p = Planes::new(&gpu, d);
    let mut expected = vec![VoxelTexel([0; 4]); n(d)];
    let mut saw_deferred = false;
    for tick in 0..12 {
        if (1..=4).contains(&tick) {
            let lanes = LaneLists {
                material: list((0..15).map(|_| (rng.next() % n(d) as u32, (rng.next() % 9) as u8))),
                water: list((0..15).map(|_| (rng.next() % n(d) as u32, rng.next() as u8))),
                pore: list((0..15).map(|_| (rng.next() % n(d) as u32, rng.next() as u8))),
            };
            let marks: BTreeMap<_, _> = (0..15)
                .map(|k| {
                    (
                        rng.next() % n(d) as u32,
                        if k % 3 == 0 {
                            0
                        } else {
                            PRESENT | (rng.next() & 0x00ff_ff3f)
                        },
                    )
                })
                .collect();
            let marks = MarkList {
                cells: marks.keys().copied().collect(),
                words: marks.values().copied().collect(),
            };
            f.stage(&lanes, &marks).unwrap();
            apply_cpu(&mut t, &mut m, &lanes, &marks);
        }
        submit(&gpu, |e, up| f.record_apply(&gpu, e, up).unwrap());
        let before = dirty(&f, &gpu);
        let budget = if tick % 2 == 0 { 3 } else { 2 };
        submit(&gpu, |e, up| {
            f.record_compose(&gpu, e, up, &p.volume, &bins, None, budget)
                .unwrap();
            p.derive(&gpu, &f, e, up);
        });
        let after = dirty(&f, &gpu);
        assert!(after.is_subset(&before));
        let done: BTreeSet<_> = before.difference(&after).copied().collect();
        assert_eq!(
            done.len(),
            before.len().min(budget as usize),
            "budget consumes exactly its share"
        );
        saw_deferred |= !after.is_empty();
        let now = texels(d, &t, &m, &life, false);
        for i in 0..n(d) {
            if done.contains(&brick(d, i)) {
                expected[i] = now[i];
            }
        }
        p.check(&gpu, &f, d, &expected, &t);
        assert_eq!(f.read_terrain(&gpu).unwrap(), t);
        assert_eq!(f.read_marks(&gpu).unwrap(), m);
    }
    assert!(saw_deferred, "fixture must defer bricks");
    assert!(dirty(&f, &gpu).is_empty(), "bounded drain loses no bricks");
    assert_eq!(expected, texels(d, &t, &m, &life, false));
}
#[test]
fn rf_world_pipeline_ring() {
    pipeline(false);
}
#[test]
fn rf_world_pipeline_torus() {
    pipeline(true);
}

#[test]
fn rf_world_scatter_spill_isolated() {
    let Some(gpu) = gpu() else { return };
    let d = (19, 9, 17);
    let mut t: Vec<_> = (0..n(d)).map(|i| 0x00bd_6a00 | (i % 9) as u32).collect();
    let mut m = vec![PRESENT | 0x0033_7706; n(d)];
    let mut f = load(&gpu, d, false, &t, &m);
    // Uneven word and byte slices, including an unaligned byte start, precede the lists.
    let words = vec![0x0054_3203; 13];
    let bytes: Vec<u8> = (0..37).map(|i| (i * 19) as u8).collect();
    let mark_words = vec![PRESENT | 0x0027_4e07; 17];
    submit(&gpu, |e, up| {
        f.upload_whole(
            &gpu,
            e,
            up,
            &[
                WholeSlice::Terrain {
                    first: 21,
                    words: &words,
                },
                WholeSlice::Byte {
                    lane: Lane::Water,
                    first: 9,
                    bytes: &bytes,
                },
                WholeSlice::Marks {
                    first: 11,
                    words: &mark_words,
                },
            ],
        )
        .unwrap()
    });
    t[21..34].copy_from_slice(&words);
    for (i, &b) in bytes.iter().enumerate() {
        t[9 + i] = (t[9 + i] & !0xff00) | (u32::from(b) << 8);
    }
    m[11..28].copy_from_slice(&mark_words);
    gpu.queue
        .write_buffer(f.dirty(), 0, &vec![0; f.dirty_words() as usize * 12]);
    f.max_groups = 2; // More than 512 records must use the second dispatch dimension.
    let cells: Vec<_> = (0..n(d) as u32)
        .filter(|&i| {
            let (x, y, z) = xyz(d, i as usize);
            (x < 8 && y < 8 && z < 8) || i == n(d) as u32 - 1
        })
        .collect();
    let lanes = LaneLists {
        material: list(cells.iter().map(|&i| (i, ((i + 1) % 9) as u8))),
        water: list(cells.iter().map(|&i| (i, i.wrapping_mul(73) as u8))),
        pore: list(
            cells
                .iter()
                .step_by(3)
                .map(|&i| (i, i.wrapping_mul(41) as u8)),
        ),
    };
    let marks = MarkList {
        cells: cells.clone(),
        words: cells
            .iter()
            .map(|&i| if i % 2 == 0 { 0 } else { PRESENT | i })
            .collect(),
    };
    let want_dirty: BTreeSet<_> = cells.iter().map(|&i| brick(d, i as usize)).collect();
    f.stage(&lanes, &marks).unwrap();
    apply_cpu(&mut t, &mut m, &lanes, &marks);
    // Stage another batch before apply; it must win, including a deleted mark.
    let later = LaneLists {
        water: list([(0, 91)]),
        ..Default::default()
    };
    let deleted = MarkList {
        cells: vec![0],
        words: vec![0],
    };
    f.stage(&later, &deleted).unwrap();
    apply_cpu(&mut t, &mut m, &later, &deleted);
    let spills = super::frame(&gpu, 256, |e, up| f.record_apply(&gpu, e, up).unwrap());
    assert!(spills > 0, "fixture must overflow the upload ring");
    assert_eq!(
        f.read_terrain(&gpu).unwrap(),
        t,
        "including untouched bytes and cells"
    );
    assert_eq!(f.read_marks(&gpu).unwrap(), m);
    assert_eq!(
        dirty(&f, &gpu),
        want_dirty,
        "exact record bricks, including partial edges"
    );
}

#[test]
fn rf_world_partial_resync_keeps_neighbour_edits() {
    let Some(gpu) = gpu() else { return };
    let d = (3, 2, 1);
    let marks = [0, 0, 0, 0, 0, PRESENT | 0x0023_4506];
    let mut f = load(&gpu, d, false, &[terrain_word(1, 11, 12); 6], &marks);
    let bins = LifeBins::build(&gpu, d, &[]).unwrap();
    let vol = texture(&gpu, d, wgpu::TextureFormat::Rgba8Uint);
    let roof = texture(&gpu, d, wgpu::TextureFormat::R8Uint);

    // Edit both neighbours of the upcoming replacement, then draw this version.
    let edits = LaneLists {
        material: list([(3, 0)]),
        water: list([(0, 81), (3, 83)]),
        pore: list([(5, 95)]),
    };
    f.stage(&edits, &MarkList::default()).unwrap();
    submit(&gpu, |e, up| {
        f.record_apply(&gpu, e, up).unwrap();
        f.record_compose(&gpu, e, up, &vol, &bins, None, f.bricks()).unwrap();
        f.record_roof(&gpu, e, up, &roof, false).unwrap();
    });

    // Replace cells 1 and 2, overlap the latter with a pore slice, then open
    // the roof at the last cell, exposing the mark that was under the solid.
    let slices = [
        WholeSlice::Terrain { first: 1, words: &[terrain_word(3, 21, 31), terrain_word(5, 22, 32)] },
        WholeSlice::Byte { lane: Lane::Pore, first: 2, bytes: &[42, 43, 44] },
        WholeSlice::Byte { lane: Lane::Material, first: 4, bytes: &[7, 0] },
    ];
    submit(&gpu, |e, up| {
        f.upload_whole(&gpu, e, up, &slices).unwrap();
        f.record_compose(&gpu, e, up, &vol, &bins, None, f.bricks()).unwrap();
        f.record_roof(&gpu, e, up, &roof, false).unwrap();
    });
    let want = [
        terrain_word(1, 81, 12), terrain_word(3, 21, 31), terrain_word(5, 22, 42),
        terrain_word(0, 83, 43), terrain_word(7, 11, 44), terrain_word(0, 11, 95),
    ];
    assert_eq!(f.read_terrain(&gpu).unwrap(), want);
    assert_eq!(f.read_marks(&gpu).unwrap(), marks);
    assert_eq!(f.read_volume(&gpu, &vol).unwrap(), texels(d, &want, &marks, &[], false));
    assert_eq!(f.read_roof(&gpu, &roof).unwrap(), [0, 1, 0, 0, 0, 0]);
}

#[test]
fn rf_world_sparse_resync_recomposes_air_and_plant_cells() {
    let Some(gpu) = gpu() else { return };
    let d = (29, 13, 17);
    let mut terrain = vec![0; n(d)];
    let mut marks = vec![0; n(d)];
    let old = at(d, 3, 3, 3) as u32;
    let corner = at(d, 28, 12, 16) as u32;
    let over = PRESENT | OVER | 0x0023_4506;
    marks[old as usize] = over;
    let life = [old, corner - 4, corner].map(|cell| LifeCell {
        cell, priority: 1, slot: 1, life: 1, b: 93, leaving: false, order: 0,
    });
    let bins = LifeBins::build(&gpu, d, &life).unwrap();
    let mut f = load(&gpu, d, false, &terrain, &marks);
    let vol = texture(&gpu, d, wgpu::TextureFormat::Rgba8Uint);
    let compose = |f: &mut WorldFeed, clear: bool| {
        submit(&gpu, |e, up| {
            if clear {
                f.clear_marks(e, up).unwrap();
            }
            f.record_apply(&gpu, e, up).unwrap();
            f.record_compose(&gpu, e, up, &vol, &bins, None, f.bricks()).unwrap();
        });
    };
    compose(&mut f, false);
    assert_eq!(f.read_volume(&gpu, &vol).unwrap(), texels(d, &terrain, &marks, &life, false));

    // Grow past the buffer already bound by compose. Leave the first brick to
    // the clear alone. The 152 new marks fit in one group, their writes need two.
    let cells: Vec<_> = (0..n(d))
        .filter(|&i| {
            let (x, y, z) = xyz(d, i);
            x % 4 == 0 && y % 4 == 0 && z % 4 == 0 && brick(d, i) != 0
        })
        .map(|i| i as u32)
        .collect();
    let install = MarkList {
        words: cells.iter().map(|&i| PRESENT | (i << 8) | 5).collect(),
        cells,
    };
    // Free a page, then reuse it at another local offset. The ordinary mark
    // stays under one stem while the later mark covers the corner stem.
    let remove = MarkList { cells: vec![8], words: vec![0] };
    let replace = MarkList { cells: vec![9, corner], words: vec![PRESENT | 0x0007_8902, over] };
    let wet = LaneLists { water: list([(9, 73)]), ..Default::default() };
    let empty = LaneLists::default();
    marks.fill(0);
    for (lanes, edits) in [(&empty, &install), (&empty, &remove), (&wet, &replace)] {
        f.stage(lanes, edits).unwrap();
        apply_cpu(&mut terrain, &mut marks, lanes, edits);
    }
    compose(&mut f, true);
    assert_eq!(f.read_marks(&gpu).unwrap(), marks);
    assert_eq!(f.read_volume(&gpu, &vol).unwrap(), texels(d, &terrain, &marks, &life, false));
}

#[test]
fn rf_world_compose_budget_retains_and_prioritizes() {
    let Some(gpu) = gpu() else { return };
    let d = (25, 9, 9);
    let mut t = vec![1u32; n(d)];
    let m = vec![0; n(d)];
    let mut f = load(&gpu, d, false, &t, &m);
    let bins = LifeBins::empty(&gpu, d);
    let vol = texture(&gpu, d, wgpu::TextureFormat::Rgba8Uint);
    let sentinel = VoxelTexel([0x9b; 4]);
    write(
        &gpu,
        &vol,
        (0, 0, 0),
        d,
        bytemuck::cast_slice(&vec![sentinel; n(d)]),
        4,
    );
    // A high-numbered lane brick must go ahead of whole-slice-only bricks.
    let cell = n(d) as u32 - 1;
    let lanes = LaneLists {
        material: list([(cell, 2)]),
        ..Default::default()
    };
    f.stage(&lanes, &MarkList::default()).unwrap();
    t[cell as usize] = 2;
    let mut expected = vec![sentinel; n(d)];
    for frame in 0..f.bricks() {
        submit(&gpu, |e, up| {
            f.record_apply(&gpu, e, up).unwrap();
            f.record_compose(&gpu, e, up, &vol, &bins, None, 1).unwrap();
        });
        let pending = dirty(&f, &gpu);
        assert_eq!(
            pending.len(),
            (f.bricks() - frame - 1) as usize,
            "carry-over persists"
        );
        if frame == 0 {
            assert!(
                !pending.contains(&brick(d, cell as usize)),
                "lane records go first"
            );
        }
        let all = texels(d, &t, &m, &[], false);
        for i in 0..n(d) {
            if !pending.contains(&brick(d, i)) {
                expected[i] = all[i];
            }
        }
        assert_eq!(
            f.read_volume(&gpu, &vol).unwrap(),
            expected,
            "only budgeted bricks written"
        );
        let counts = f.read_counters(&gpu).unwrap();
        assert_eq!(counts.composed, 1);
        assert_eq!(counts.deferred, pending.len() as u32);
    }
    assert_eq!(expected, texels(d, &t, &m, &[], false));
}

#[test]
fn rf_world_scrub_lap_repairs_and_counts() {
    let Some(gpu) = gpu() else { return };
    let d = (17, 9, 9);
    let t = vec![1; n(d)];
    let m = vec![0; n(d)];
    let mut f = load(&gpu, d, false, &t, &m);
    let bins = LifeBins::empty(&gpu, d);
    let vol = texture(&gpu, d, wgpu::TextureFormat::Rgba8Uint);
    submit(&gpu, |e, up| {
        f.record_compose(&gpu, e, up, &vol, &bins, None, f.bricks())
            .unwrap();
    });
    let bad = VoxelTexel([0x6d; 4]);
    // Two distant bricks, one a partial corner: exactly three corrupt texels.
    write(
        &gpu,
        &vol,
        (1, 1, 0),
        (2, 1, 1),
        bytemuck::cast_slice(&[bad; 2]),
        4,
    );
    write(
        &gpu,
        &vol,
        (16, 8, 8),
        (1, 1, 1),
        bytemuck::cast_slice(&[bad]),
        4,
    );
    for _ in 0..f.bricks().div_ceil(2) {
        submit(&gpu, |e, up| {
            f.record_scrub(&gpu, e, up, &vol, &bins, None, 2).unwrap();
            f.record_compose(&gpu, e, up, &vol, &bins, None, f.bricks())
                .unwrap();
        });
    }
    assert_eq!(
        f.read_volume(&gpu, &vol).unwrap(),
        texels(d, &t, &m, &[], false)
    );
    let counts = f.read_counters(&gpu).unwrap();
    assert_eq!(
        (counts.scrub_fixed_texels, counts.scrub_fixed_bricks),
        (3, 2)
    );
    // A second clean lap must not inflate the diagnostic.
    submit(&gpu, |e, up| {
        f.record_scrub(&gpu, e, up, &vol, &bins, None, f.bricks())
            .unwrap()
    });
    assert_eq!(f.read_counters(&gpu).unwrap().scrub_fixed_texels, 3);
}

#[test]
fn rf_world_empty_pipeline_preserves_every_resource() {
    let Some(gpu) = gpu() else { return };
    let d = (9, 7, 11);
    let t = vec![0x00ba_6501; n(d)];
    let m = vec![PRESENT | 0x0021_8906; n(d)];
    let mut f = load(&gpu, d, false, &t, &m);
    let bins = LifeBins::empty(&gpu, d);
    let p = Planes::new(&gpu, d);
    submit(&gpu, |e, up| {
        f.record_compose(&gpu, e, up, &p.volume, &bins, None, f.bricks())
            .unwrap();
        p.derive(&gpu, &f, e, up);
    });
    // Sentinels differ from recomputed values: catch accidental rewrites, even if semantically equal.
    let v = vec![VoxelTexel([0x51; 4]); n(d)];
    let a = vec![[0x7132_449au32; 4]; n(reduced(d, 4))];
    let b = vec![0xe01a_895cu32; n(reduced(d, 16))];
    let r = vec![0x8b; n(d)];
    write(&gpu, &p.volume, (0, 0, 0), d, bytemuck::cast_slice(&v), 4);
    write(
        &gpu,
        &p.l1,
        (0, 0, 0),
        reduced(d, 4),
        bytemuck::cast_slice(&a),
        16,
    );
    write(
        &gpu,
        &p.l2,
        (0, 0, 0),
        reduced(d, 16),
        bytemuck::cast_slice(&b),
        4,
    );
    write(&gpu, &p.roof, (0, 0, 0), d, &r, 1);
    f.stage(&LaneLists::default(), &MarkList::default())
        .unwrap();
    submit(&gpu, |e, up| {
        f.record_apply(&gpu, e, up).unwrap();
        f.record_compose(&gpu, e, up, &p.volume, &bins, None, 1)
            .unwrap();
        p.derive(&gpu, &f, e, up);
    });
    assert_eq!(f.read_terrain(&gpu).unwrap(), t);
    assert_eq!(f.read_marks(&gpu).unwrap(), m);
    assert!(dirty(&f, &gpu).is_empty());
    assert_eq!(f.read_volume(&gpu, &p.volume).unwrap(), v);
    assert_eq!(f.read_texture(&gpu, &p.l1, 16).unwrap(), bytemuck::cast_slice::<_, u8>(&a));
    assert_eq!(f.read_bricks(&gpu, &p.l2).unwrap(), b);
    assert_eq!(f.read_roof(&gpu, &p.roof).unwrap(), r);
}

#[test]
fn rf_world_roof_edges_and_deep_gap() {
    let Some(gpu) = gpu() else { return };
    let d = (9, 263, 9);
    let mut t = vec![0; n(d)];
    // Roofs strictly above cells: the solid cell itself must still see open sky.
    for (x, z) in [(0, 0), (8, 0), (0, 8), (8, 8)] {
        t[at(d, x, 261, z)] = 1;
    }
    let mut f = load(&gpu, d, true, &t, &vec![0; n(d)]);
    let r = texture(&gpu, d, wgpu::TextureFormat::R8Uint);
    write(&gpu, &r, (0, 0, 0), d, &vec![0xa7; n(d)], 1);
    submit(&gpu, |e, up| f.record_roof(&gpu, e, up, &r, false).unwrap());
    let expected = roof(d, &t);
    assert_eq!(expected[at(d, 8, 0, 8)], 255, "fixture exercises clamping");
    assert_eq!(f.read_roof(&gpu, &r).unwrap(), expected);
    let lanes = LaneLists {
        material: list([
            (at(d, 8, 261, 8) as u32, 0),
            (at(d, 8, 4, 8) as u32, 2),
            (at(d, 0, 261, 0) as u32, 1), // Same-value material record.
        ]),
        ..Default::default()
    };
    f.stage(&lanes, &MarkList::default()).unwrap();
    apply_cpu(&mut t, &mut vec![0; n(d)], &lanes, &MarkList::default());
    submit(&gpu, |e, up| {
        f.record_apply(&gpu, e, up).unwrap();
        f.record_roof(&gpu, e, up, &r, false).unwrap();
    });
    assert_eq!(f.read_roof(&gpu, &r).unwrap(), roof(d, &t));
    // Consumed roof dirtiness must cause no second write.
    write(&gpu, &r, (0, 0, 0), d, &vec![0x6c; n(d)], 1);
    submit(&gpu, |e, up| f.record_roof(&gpu, e, up, &r, false).unwrap());
    assert_eq!(f.read_roof(&gpu, &r).unwrap(), vec![0x6c; n(d)]);
}

#[test]
fn rf_world_compose_priority_and_canopy() {
    let Some(gpu) = gpu() else { return };
    let d = (9, 9, 9);
    let mut t = vec![0; n(d)];
    let mut m = vec![0; n(d)];
    let mut life = Vec::new();
    // Each row repeats distinct conflicts in another brick/local coordinate.
    for y in 0..9 {
        for x in 0..9 {
            let i = at(d, x, y, 8);
            if x == 0 {
                t[i] = 0x00a1_7205;
            } // Porous built solid overrides all life.
            if x == 1 {
                t[i] = 0x00a1_7206;
            } // Nonporous built solid.
            if x == 6 {
                t[i] = 1 << 8;
            } // Wet air excludes leaving.
            m[i] = PRESENT | CANOPY | (43 << 16) | (219 << 8) | if x == 7 { 0 } else { 6 };
            if x == 2 {
                m[i] |= OVER;
            }
            if x == 8 {
                m[i] = 0;
            }
            // Stamp orders: slot 3's second entry is placed last, so it wins over the lower
            // slot's first entry and the higher slot alike.
            for (priority, slot, value, order) in [(1, 9, 31, 1), (1, 3, 47, 0), (1, 3, 63, 2)] {
                life.push(LifeCell {
                    cell: i as u32,
                    priority: if x >= 5 {
                        2
                    } else if x == 4 {
                        3
                    } else {
                        priority
                    },
                    slot,
                    life: 2,
                    b: value,
                    leaving: x >= 5,
                    order,
                });
            }
        }
    }
    let bins = LifeBins::build(&gpu, d, &life).unwrap();
    let canopy = gpu.texture(
        "independent canopy",
        wgpu::Extent3d {
            width: d.0,
            height: d.2 * 2,
            depth_or_array_layers: 1,
        },
        wgpu::TextureDimension::D2,
        wgpu::TextureFormat::Rgba16Uint,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    let canopy_words: Vec<u16> = (0..d.2 * 2)
        .flat_map(|row| {
            (0..d.0).flat_map(move |_| {
                if row % 2 == 0 {
                    [7, 192, 3, 128]
                } else {
                    [1, 64, 0, 32]
                }
            })
        })
        .collect();
    write(
        &gpu,
        &canopy,
        (0, 0, 0),
        (d.0, d.2 * 2, 1),
        bytemuck::cast_slice(&canopy_words),
        8,
    );
    for bound in [false, true] {
        let mut f = load(&gpu, d, true, &t, &m);
        let vol = texture(&gpu, d, wgpu::TextureFormat::Rgba8Uint);
        submit(&gpu, |e, up| {
            f.record_compose(
                &gpu,
                e,
                up,
                &vol,
                &bins,
                bound.then_some(&canopy),
                f.bricks(),
            )
            .unwrap();
        });
        assert_eq!(
            f.read_volume(&gpu, &vol).unwrap(),
            texels(d, &t, &m, &life, bound)
        );
    }
}

/// A small, explicitly specified 17-ray fan, not the renderer's tuned fan defaults.
struct Fan {
    steps: Vec<[i32; 4]>,
    rays: [[u32; 4]; 17],
    lut: Vec<u32>,
}
impl Fan {
    fn new(h: u32) -> Self {
        let dirs = [
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
            (0, -1),
            (1, -1),
        ];
        let mut steps = Vec::new();
        let mut rays = [[0; 4]; 17];
        for (r, ray) in rays.iter_mut().enumerate() {
            let start = steps.len() as u32;
            for y in 1..=h as i32 {
                let (dx, dz) = if r == 0 { (0, 0) } else { dirs[(r - 1) % 8] };
                let reach = if r <= 8 { y / 2 } else { y };
                steps.push([dx * reach, y, dz * reach, 0]);
            }
            *ray = [start, h, 0, 0];
        }
        let mut lut = vec![0; (1 << 17) / 4];
        for mask in 0u32..1 << 17 {
            lut[(mask / 4) as usize] |= ((mask.count_ones() * 255 + 8) / 17) << (mask % 4 * 8);
        }
        Self { steps, rays, lut }
    }
    fn tables(&self, wrap: bool) -> SkyBakeTables<'_> {
        SkyBakeTables {
            steps: &self.steps,
            rays: &self.rays,
            lut: &self.lut,
            wrap_z: wrap,
        }
    }
}
fn sky_scene(d: Dims) -> Vec<u32> {
    (0..n(d))
        .map(|i| {
            let (x, y, z) = xyz(d, i);
            u32::from(y == 0 || (y == 5 && (x + z) % 3 != 0) || (x == 4 && z == 3 && y < 7))
        })
        .collect()
}
fn finish_sky(
    gpu: &Gpu,
    f: &WorldFeed,
    sky: &mut SkyResident,
    plane: &wgpu::Texture,
    budget: u64,
) -> Vec<SkyStep> {
    let mut steps = Vec::new();
    for _ in 0..512 {
        if sky.idle() {
            return steps;
        }
        steps.push(submit(gpu, |e, up| {
            sky.bake_step(gpu, e, up, f, plane, budget).unwrap()
        }));
    }
    panic!("sky did not finish its bounded fixture");
}
fn whole_sky(gpu: &Gpu, f: &WorldFeed, fan: &Fan) -> Vec<u8> {
    let mut sky = SkyResident::new(gpu, f, &fan.tables(f.wrap_z())).unwrap();
    let plane = texture(gpu, f.dims(), wgpu::TextureFormat::R8Uint);
    sky.bake_whole();
    finish_sky(gpu, f, &mut sky, &plane, u64::MAX);
    sky.read_plane(gpu, f, &plane).unwrap()
}
fn seam_edits(d: Dims) -> LaneLists {
    LaneLists {
        material: list([
            (at(d, 0, 5, 0) as u32, 0),
            (at(d, d.0 - 1, 5, 0) as u32, 0),
            (at(d, 0, 5, d.2 - 1) as u32, 0),
            (at(d, d.0 - 1, 5, d.2 - 1) as u32, 0),
            (at(d, 0, 6, d.2 - 1) as u32, 2), // A raised seam column too.
        ]),
        ..Default::default()
    }
}

#[test]
fn rf_world_sky_regions_both_seams() {
    let Some(gpu) = gpu() else { return };
    let d = (13, 9, 11); // Last packed plane word is partial.
    let fan = Fan::new(d.1);
    for wrap in [false, true] {
        let mut t = sky_scene(d);
        // Ensure all four seam cells are actual roofs before digging.
        for (x, z) in [(0, 0), (12, 0), (0, 10), (12, 10)] {
            t[at(d, x, 5, z)] = 1;
        }
        let mut f = load(&gpu, d, wrap, &t, &vec![0; n(d)]);
        let mut sky = SkyResident::new(&gpu, &f, &fan.tables(wrap)).unwrap();
        let plane = texture(&gpu, d, wgpu::TextureFormat::R8Uint);
        sky.bake_whole();
        finish_sky(&gpu, &f, &mut sky, &plane, u64::MAX);
        let before = sky.read_plane(&gpu, &f, &plane).unwrap();
        let edits = seam_edits(d);
        f.stage(&edits, &MarkList::default()).unwrap();
        submit(&gpu, |e, up| f.record_apply(&gpu, e, up).unwrap());
        sky.bake_columns(&f.take_columns().sky);
        let steps = finish_sky(&gpu, &f, &mut sky, &plane, 20_000);
        assert!(steps.iter().any(|s| s.region_groups > 0));
        let after = sky.read_plane(&gpu, &f, &plane).unwrap();
        assert_ne!(before, after, "fixture must change the plane");
        assert_eq!(
            after,
            whole_sky(&gpu, &f, &fan),
            "seam regions equal a fresh whole bake; wrap={wrap}"
        );
    }
}

#[test]
fn rf_world_sky_mid_bake_edits() {
    let Some(gpu) = gpu() else { return };
    let d = (13, 9, 11);
    let fan = Fan::new(d.1);
    for wrap in [false, true] {
        let mut t = sky_scene(d);
        for (x, z) in [(0, 0), (12, 0), (0, 10), (12, 10)] {
            t[at(d, x, 5, z)] = 1;
        }
        let mut f = load(&gpu, d, wrap, &t, &vec![0; n(d)]);
        let mut sky = SkyResident::new(&gpu, &f, &fan.tables(wrap)).unwrap();
        let plane = texture(&gpu, d, wgpu::TextureFormat::R8Uint);
        write(&gpu, &plane, (0, 0, 0), d, &vec![0x71; n(d)], 1);
        let before = whole_sky(&gpu, &f, &fan);
        sky.bake_whole();
        let step = submit(&gpu, |e, up| {
            sky.bake_step(&gpu, e, up, &f, &plane, 12_000).unwrap()
        });
        assert!(
            !step.swapped && step.words > 0,
            "fixture must leave a whole bake in flight"
        );
        assert_eq!(
            sky.read_plane(&gpu, &f, &plane).unwrap(),
            vec![0x71; n(d)],
            "live plane before swap"
        );
        let edits = seam_edits(d);
        f.stage(&edits, &MarkList::default()).unwrap();
        submit(&gpu, |e, up| f.record_apply(&gpu, e, up).unwrap());
        sky.bake_columns(&f.take_columns().sky);
        let steps = finish_sky(&gpu, &f, &mut sky, &plane, 20_000);
        assert!(steps.iter().any(|s| s.swapped));
        let expected = whole_sky(&gpu, &f, &fan);
        assert!(
            before
                .iter()
                .zip(&expected)
                .take(step.words as usize * 4)
                .any(|(a, b)| a != b),
            "fixture must edit cells already written into the back plane"
        );
        assert_eq!(
            sky.read_plane(&gpu, &f, &plane).unwrap(),
            expected,
            "edits survive the back-plane swap; wrap={wrap}"
        );
    }
}
