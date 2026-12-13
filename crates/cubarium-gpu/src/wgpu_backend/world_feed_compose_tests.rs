//! RF-WORLD checkpoint 2: the compose and the rolling scrub. Oracle: [`reference`], the plan's
//! §4.2 rule written out on the CPU (solid takes the terrain texel; in air the lowest
//! priority of the mark lane's word and the life bins wins, the lane's mark on a tie; among
//! bin entries a trunk (part 1) before a crown (RF-W5-PLANTS), then the highest stamp order
//! (RF-CLAIM-ORDER), then entry order; a leaving plant only in dry air with no vine). The
//! device tests skip where no GPU device opens.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::brick_of;
use crate::wgpu_backend::upload::UploadRing;

fn device() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            None
        }
    }
}

fn mix(i: u32) -> u32 {
    let x = (i ^ 0x5bd1_e995).wrapping_mul(0x9E37_79B1).rotate_left(13);
    x ^ x >> 15
}

/// Codes 0 (air) to 8 (the built kinds), some porous.
fn materials() -> Vec<FeedMaterial> {
    (0..=8u8).map(|c| FeedMaterial::of_code(c, matches!(c, 2 | 3 | 6 | 7))).collect()
}

const PRESENT: u32 = 1 << 24;
const OVER: u32 = 1 << 25;
const FROM_CANOPY: u32 = 1 << 26;

struct World {
    dims: (u32, u32, u32),
    terrain: Vec<u32>,
    marks: Vec<u32>,
    life: Vec<LifeCell>,
    /// The canopy plane, `w × 2d` texels of four u16.
    canopy: Vec<[u16; 4]>,
}

/// A scrambled world: half air, water and dry cells, marks of every kind (vines, over plants,
/// b from canopy, and words without *present*), and up to three life cells a cell with few
/// slots and stamp orders, so priorities, parts, orders and entry order all decide (and the
/// slot never does).
fn scene(dims: (u32, u32, u32), salt: u32) -> World {
    let (w, h, d) = dims;
    let n = w * h * d;
    let r = |i: u32, k: u32| mix(i.wrapping_mul(7).wrapping_add(k).wrapping_add(salt.wrapping_mul(0x10001)));
    let terrain = (0..n)
        .map(|i| {
            let m = (if r(i, 0) % 100 < 55 { 0 } else { 1 + r(i, 1) % 8 }) as u8;
            let water = if r(i, 2) % 5 < 2 { 0 } else { r(i, 3) as u8 };
            terrain_word(m, water, r(i, 4) as u8)
        })
        .collect();
    let marks = (0..n)
        .map(|i| {
            let k = r(i, 5) % 10;
            if k < 4 {
                return 0;
            }
            let life = if k == 4 { (1 + r(i, 6) % 7) << 3 } else { r(i, 6) & 0x3F | 1 };
            let mut word = life | (r(i, 7) & 0xFF) << 8 | (r(i, 8) & 0xFF) << 16;
            if k != 9 {
                word |= PRESENT;
            }
            if r(i, 9) % 5 == 0 {
                word |= OVER;
            }
            if r(i, 10) % 3 == 0 {
                word |= FROM_CANOPY;
            }
            word
        })
        .collect();
    let mut life = Vec::new();
    for i in 0..n {
        let k = r(i, 11) % 20;
        if k >= 9 {
            continue;
        }
        for j in 0..1 + k % 3 {
            let priority = [1, 2, 1, 2, 0, 3][(r(i, 12 + j) % 6) as usize];
            life.push(LifeCell {
                cell: i,
                priority,
                slot: r(i, 15 + j) % 4 * 0x3_3333,
                life: (r(i, 18 + j) & 0x3F) as u8,
                b: r(i, 21 + j) as u8,
                leaving: priority == 2,
                order: r(i, 24 + j) % 3,
            });
        }
    }
    // Interleave the cells' entries so a brick's bin is not in cell order.
    life.sort_by_key(|c| mix(c.cell ^ u32::from(c.priority) << 20 ^ c.slot));
    let mut canopy = vec![[0u16; 4]; (w * 2 * d) as usize];
    for z in 0..d {
        for x in 0..w {
            let steps = r(z * w + x, 30) % 5;
            let mut cell = h + 2;
            let mut t = 1.0f32;
            let mut s = [(0u16, 0u16); 4];
            for k in 0..steps as usize {
                cell = cell.saturating_sub(1 + r(z * w + x, 31 + k as u32) % 3);
                t *= 0.4 + (r(z * w + x, 35 + k as u32) % 60) as f32 / 100.0;
                s[k] = (cell as u16, (t * 255.0).round() as u16);
            }
            for k in steps as usize..4 {
                s[k] = (0, s[k.max(1) - 1].1);
            }
            canopy[(2 * z * w + x) as usize] = [s[0].0, s[0].1, s[1].0, s[1].1];
            canopy[((2 * z + 1) * w + x) as usize] = [s[2].0, s[2].1, s[3].0, s[3].1];
        }
    }
    World { dims, terrain, marks, life, canopy }
}

/// What column `(x, z)`'s foliage lets through above `y` (`Canopy::through`): the running
/// product of the steps drawn above `y`, highest first.
fn through(world: &World, x: u32, z: u32, y: u32) -> f32 {
    let w = world.dims.0;
    let a = world.canopy[(2 * z * w + x) as usize];
    let b = world.canopy[((2 * z + 1) * w + x) as usize];
    let steps = [(a[0], a[1]), (a[2], a[3]), (b[0], b[1]), (b[2], b[3])];
    steps.iter().take_while(|s| u32::from(s.0) > y).last().map_or(1.0, |s| f32::from(s.1) / 255.0)
}

/// The plan's §4.2 rule on the CPU.
fn reference(world: &World, canopy_on: bool) -> Vec<VoxelTexel> {
    let (w, h, _) = world.dims;
    let mats = materials();
    let mut bins: Vec<Vec<(usize, &LifeCell)>> = vec![Vec::new(); world.terrain.len()];
    for (order, c) in world.life.iter().enumerate() {
        bins[c.cell as usize].push((order, c));
    }
    (0..world.terrain.len())
        .map(|i| {
            let t = world.terrain[i];
            let (code, water, pore) = (t & 0xFF, (t >> 8) as u8, (t >> 16) as u8);
            let m = mats[code as usize];
            let plain = VoxelTexel([m.r, water, if m.porous { pore } else { 0 }, m.a]);
            if code != 0 {
                return plain;
            }
            let mark = world.marks[i];
            let present = mark & PRESENT != 0;
            let vine = present && mark & 7 == 0;
            // (priority, 0 for the lane's mark / 1 for a bin entry, 0 for a trunk / 1 for
            // anything else, the stamp order reversed (the later stand first), entry order)
            let mut best: Option<((u8, u8, u8, u32, usize), VoxelTexel)> = None;
            let mut offer = |key, texel| {
                if best.is_none_or(|(k, _)| key < k) {
                    best = Some((key, texel));
                }
            };
            let r = |life: u32| m.r | (life as u8 & 0x3F) << 2;
            if present {
                let (x, y, z) = (i as u32 % w, i as u32 / w % h, i as u32 / (w * h));
                let b = if mark & FROM_CANOPY != 0 && canopy_on {
                    (through(world, x, z, y).clamp(0.0, 1.0) * 15.0).round() as u8
                } else {
                    (mark >> 8) as u8
                };
                let pri = if mark & OVER != 0 { 0 } else { 3 };
                offer((pri, 0, 0, 0, 0), VoxelTexel([r(mark), water, b, (mark >> 16) as u8]));
            }
            // In the bin of the cell's brick, entries keep the input order.
            for &(order, c) in &bins[i] {
                if c.priority == 2 && (water != 0 || vine) {
                    continue;
                }
                let crown = u8::from(c.life & 7 != 1);
                offer((c.priority, 1, crown, u32::MAX - c.order, order), VoxelTexel([r(u32::from(c.life)), water, c.b, 0]));
            }
            best.map_or(plain, |(_, t)| t)
        })
        .collect()
}

fn volume(gpu: &Gpu, (w, h, d): (u32, u32, u32)) -> wgpu::Texture {
    gpu.texture(
        "feed test volume",
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
        wgpu::TextureDimension::D3,
        wgpu::TextureFormat::Rgba8Uint,
        VOLUME_USAGE | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
    )
}

/// Write `texels` into the box at `origin` of `size`.
fn write_box(gpu: &Gpu, tex: &wgpu::Texture, origin: [u32; 3], size: [u32; 3], texels: &[VoxelTexel]) {
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d { x: origin[0], y: origin[1], z: origin[2] },
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(texels),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size[0] * 4), rows_per_image: Some(size[1]) },
        wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: size[2] },
    );
}

const SENTINEL: VoxelTexel = VoxelTexel([0xAB; 4]);

fn sentinel(gpu: &Gpu, tex: &wgpu::Texture, (w, h, d): (u32, u32, u32)) {
    write_box(gpu, tex, [0; 3], [w, h, d], &vec![SENTINEL; (w * h * d) as usize]);
}

fn canopy_texture(gpu: &Gpu, world: &World) -> wgpu::Texture {
    let (w, _, d) = world.dims;
    let tex = gpu.texture(
        "feed test canopy",
        wgpu::Extent3d { width: w, height: 2 * d, depth_or_array_layers: 1 },
        wgpu::TextureDimension::D2,
        wgpu::TextureFormat::Rgba16Uint,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        bytemuck::cast_slice(&world.canopy),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 8), rows_per_image: Some(2 * d) },
        wgpu::Extent3d { width: w, height: 2 * d, depth_or_array_layers: 1 },
    );
    tex
}

/// One frame through a fresh 1 MiB ring: `f` records into it, then it is submitted and waited
/// for.
fn frame(gpu: &Gpu, f: impl FnOnce(&mut wgpu::CommandEncoder, &mut Upload<'_>)) {
    let mut ring = UploadRing::new(gpu, 1 << 20, 1);
    let mut encoder = gpu.encoder("feed compose test frame");
    let mut up = ring.begin(gpu, 0).expect("a slot");
    f(&mut encoder, &mut up);
    up.finish(&mut encoder);
    let submission = gpu.queue.submit([encoder.finish()]);
    gpu.wait(Some(submission), Duration::from_secs(20)).expect("the frame finished");
}

/// A feed holding `world`'s lanes whole, every brick dirty (nothing composed yet).
fn loaded(gpu: &Gpu, world: &World, wrap_z: bool) -> WorldFeed {
    let mut feed = WorldFeed::new(gpu, world.dims, wrap_z, &materials()).expect("a feed");
    frame(gpu, |e, up| {
        let slices = [WholeSlice::Terrain { first: 0, words: &world.terrain }, WholeSlice::Marks { first: 0, words: &world.marks }];
        feed.upload_whole(gpu, e, up, &slices).expect("whole");
    });
    feed
}

/// The texels of brick `b`, in texture order, with their indices.
fn brick_cells((w, h, d): (u32, u32, u32), b: u32) -> Vec<usize> {
    (0..w * h * d).filter(|&i| brick_of(w, h, i % w, i / w % h, i / (w * h)) == b).map(|i| i as usize).collect()
}

#[test]
fn every_texel_follows_the_priority_rule() {
    let Some(gpu) = device() else { return };
    // Partial bricks on every axis; then a torus with whole bricks along x and z.
    for (dims, wrap_z) in [((9, 5, 17), false), ((16, 9, 24), true)] {
        let world = scene(dims, dims.0);
        let bins = LifeBins::build(&gpu, dims, &world.life).expect("bins");
        let canopy = canopy_texture(&gpu, &world);
        for lit in [true, false] {
            let mut feed = loaded(&gpu, &world, wrap_z);
            let vol = volume(&gpu, dims);
            sentinel(&gpu, &vol, dims);
            frame(&gpu, |e, up| {
                let c = lit.then_some(&canopy);
                feed.record_compose(&gpu, e, up, &vol, &bins, c, COMPOSE_BUDGET).expect("composed");
            });
            let got = feed.read_volume(&gpu, &vol).unwrap();
            let want = reference(&world, lit);
            let bad: Vec<usize> = (0..want.len()).filter(|&i| got[i] != want[i]).collect();
            assert!(
                bad.is_empty(),
                "{dims:?} lit {lit}: {} texels differ, first {:?}: got {:?}, want {:?}",
                bad.len(),
                bad.first(),
                bad.first().map(|&i| got[i]),
                bad.first().map(|&i| want[i])
            );
            assert!(feed.read_dirty(&gpu).unwrap().iter().all(|&w| w == 0), "dirty bits left");
            let n = feed.read_counters(&gpu).unwrap();
            assert_eq!((n.composed, n.deferred), (feed.bricks(), 0));
        }
    }
}

#[test]
fn only_dirty_bricks_are_composed() {
    let Some(gpu) = device() else { return };
    let dims = (9, 5, 17);
    let mut world = scene(dims, 3);
    let bins = LifeBins::empty(&gpu, dims);
    world.life.clear();
    let mut feed = loaded(&gpu, &world, false);
    let vol = volume(&gpu, dims);
    frame(&gpu, |e, up| {
        feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
    });
    sentinel(&gpu, &vol, dims);
    // A material byte in brick 1 (x 8, z 0..8), a mark in brick 2 (x 0..8, z 8..16).
    let (a, b) = (8 + 9 * 2, 9 * 5 * 9 + 9 + 3);
    let lanes = LaneLists { material: LaneList { cells: vec![a], vals: vec![0] }, ..Default::default() };
    let marks = MarkList { cells: vec![b], words: vec![PRESENT | 0x00AA_5502] };
    feed.stage(&lanes, &marks).expect("staged");
    frame(&gpu, |e, up| {
        feed.record_apply(&gpu, e, up).expect("applied");
        feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
    });
    world.terrain[a as usize] &= !0xFF;
    world.marks[b as usize] = PRESENT | 0x00AA_5502;
    let want = reference(&world, false);
    let got = feed.read_volume(&gpu, &vol).unwrap();
    let touched = [brick_of(9, 5, 8, 2, 0), brick_of(9, 5, 3, 1, 9)];
    assert_eq!(touched, [1, 2]);
    for brick in 0..feed.bricks() {
        for i in brick_cells(dims, brick) {
            let expect = if touched.contains(&brick) { want[i] } else { SENTINEL };
            assert_eq!(got[i], expect, "brick {brick} cell {i}");
        }
    }
    assert!(feed.read_dirty(&gpu).unwrap().iter().all(|&w| w == 0), "dirty bits left");
    assert_eq!(feed.read_counters(&gpu).unwrap().composed, 2);
}

/// FEED-PACE: **what a frame owes follows what moved.** A new feed owes no compose, no scrub
/// lap and no roof. A whole slice owes all three; a compose within the budget takes every
/// dirty brick it owed; a scrub lap (5 bricks a frame over 18 bricks: 4 frames) owes its
/// compose each frame and nothing once it is done. A water record owes a compose and a lap
/// but no roof, and its compose brings the volume to the lanes; a material record owes the
/// roof too, taken once. A compose under the budget leaves the rest owed. A skipped compose
/// leaves no live bricks and zero counts, as a compose that found none.
#[test]
fn the_compose_scrub_and_roof_are_owed_only_after_the_lanes_move() {
    let Some(gpu) = device() else { return };
    let dims = (20, 9, 17); // 3 × 2 × 3 = 18 bricks
    let mut world = scene(dims, 7);
    world.life.clear();
    let bins = LifeBins::empty(&gpu, dims);
    let mut fresh = WorldFeed::new(&gpu, dims, false, &materials()).expect("a feed");
    assert!(!fresh.compose_owed() && !fresh.scrub_owed() && !fresh.take_roof_owed(), "a new feed owes something");
    let mut feed = loaded(&gpu, &world, false);
    assert!(feed.compose_owed() && feed.scrub_owed(), "a whole slice owes no compose or lap");
    assert!(feed.take_roof_owed(), "a whole terrain slice owes no roof");
    assert!(!feed.take_roof_owed(), "the roof's mark was not taken");
    let vol = volume(&gpu, dims);
    frame(&gpu, |e, up| {
        feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
    });
    assert!(!feed.compose_owed(), "a compose of every brick still owes one");
    assert!(feed.composed_live());
    for k in 0..4 {
        assert!(feed.scrub_owed(), "the lap ended after {k} of 4 frames");
        frame(&gpu, |e, up| {
            feed.record_scrub(&gpu, e, up, &vol, &bins, None, 5).expect("scrubbed");
            assert!(feed.compose_owed(), "a scrub frame owes no compose");
            feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
        });
    }
    assert!(!feed.scrub_owed() && !feed.compose_owed(), "a lap over an unchanged world still owes work");
    assert_eq!(feed.read_volume(&gpu, &vol).unwrap(), reference(&world, false));

    // A skipped compose: nothing live, the counts zero.
    frame(&gpu, |e, _| feed.skip_compose(e));
    assert!(!feed.composed_live());
    let n = feed.read_counters(&gpu).unwrap();
    assert_eq!((n.seen, n.composed, n.deferred), (0, 0, 0));

    // A water record.
    let cell = 19 + 20 * (8 + 9 * 16);
    let lanes = LaneLists { water: LaneList { cells: vec![cell], vals: vec![77] }, ..Default::default() };
    feed.stage(&lanes, &MarkList::default()).expect("staged");
    assert!(!feed.compose_owed(), "staging alone owes a compose");
    frame(&gpu, |e, up| feed.record_apply(&gpu, e, up).expect("applied"));
    assert!(feed.compose_owed() && feed.scrub_owed(), "a water record owes no compose or lap");
    assert!(!feed.take_roof_owed(), "a water record owes the roof");
    frame(&gpu, |e, up| {
        feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
    });
    world.terrain[cell as usize] = world.terrain[cell as usize] & !0xFF00 | 77 << 8;
    assert_eq!(feed.read_volume(&gpu, &vol).unwrap(), reference(&world, false), "the water record's compose");
    assert_eq!(feed.read_counters(&gpu).unwrap().composed, 1);

    // A material record owes the roof, once.
    let lanes = LaneLists { material: LaneList { cells: vec![cell], vals: vec![0] }, ..Default::default() };
    feed.stage(&lanes, &MarkList::default()).expect("staged");
    frame(&gpu, |e, up| feed.record_apply(&gpu, e, up).expect("applied"));
    assert!(feed.take_roof_owed(), "a material record owes no roof");
    assert!(!feed.take_roof_owed());

    // A compose under the budget leaves the rest owed.
    frame(&gpu, |e, up| feed.dirty_all(e, up).expect("all dirty"));
    let mut frames = 0;
    while feed.compose_owed() {
        frame(&gpu, |e, up| {
            feed.record_compose(&gpu, e, up, &vol, &bins, None, 4).expect("composed");
        });
        frames += 1;
        assert!(frames <= 18, "the compose never pays off what it owes");
    }
    let dirty: u32 = feed.read_dirty(&gpu).unwrap()[..feed.dirty_words() as usize].iter().map(|w| w.count_ones()).sum();
    assert_eq!(dirty, 0, "the compose stopped owing with {dirty} bricks dirty");
}

#[test]
fn the_budget_defers_bricks_without_losing_them() {
    let Some(gpu) = device() else { return };
    let dims = (20, 9, 17); // 3 × 2 × 3 = 18 bricks
    let mut world = scene(dims, 5);
    let bins = LifeBins::build(&gpu, dims, &world.life).expect("bins");
    let mut feed = loaded(&gpu, &world, false);
    let vol = volume(&gpu, dims);
    sentinel(&gpu, &vol, dims);
    let mut left = feed.bricks();
    while left > 0 {
        frame(&gpu, |e, up| {
            feed.record_compose(&gpu, e, up, &vol, &bins, None, 4).expect("composed");
        });
        let n = feed.read_counters(&gpu).unwrap();
        assert_eq!((n.composed, n.deferred), (left.min(4), left - left.min(4)));
        let dirty: u32 = feed.read_dirty(&gpu).unwrap().iter().map(|w| w.count_ones()).sum();
        left -= left.min(4);
        assert_eq!(dirty, left);
    }
    assert_eq!(feed.read_volume(&gpu, &vol).unwrap(), reference(&world, false));

    // A lane record's brick goes before bricks only a whole slice dirtied.
    sentinel(&gpu, &vol, dims);
    let cell = 19 + 20 * (8 + 9 * 16); // x 19, y 8, z 16: the last brick
    let lanes = LaneLists { water: LaneList { cells: vec![cell], vals: vec![77] }, ..Default::default() };
    feed.stage(&lanes, &MarkList::default()).expect("staged");
    frame(&gpu, |e, up| {
        feed.upload_whole(&gpu, e, up, &[WholeSlice::Marks { first: 0, words: &world.marks }]).expect("whole");
        feed.record_apply(&gpu, e, up).expect("applied");
        feed.record_compose(&gpu, e, up, &vol, &bins, None, 1).expect("composed");
    });
    world.terrain[cell as usize] = world.terrain[cell as usize] & !0xFF00 | 77 << 8;
    let want = reference(&world, false);
    let got = feed.read_volume(&gpu, &vol).unwrap();
    let last = feed.bricks() - 1;
    for brick in 0..feed.bricks() {
        for i in brick_cells(dims, brick) {
            assert_eq!(got[i], if brick == last { want[i] } else { SENTINEL }, "brick {brick} cell {i}");
        }
    }
    let dirty: u32 = feed.read_dirty(&gpu).unwrap().iter().map(|w| w.count_ones()).sum();
    assert_eq!(dirty, feed.bricks() - 1);
}

#[test]
fn a_stale_brick_is_fixed_within_one_scrub_lap_and_counted() {
    let Some(gpu) = device() else { return };
    let dims = (20, 9, 17); // 18 bricks; 5 a frame laps them in 4 frames
    let world = scene(dims, 9);
    let bins = LifeBins::build(&gpu, dims, &world.life).expect("bins");
    let canopy = canopy_texture(&gpu, &world);
    let mut feed = loaded(&gpu, &world, false);
    let vol = volume(&gpu, dims);
    let step = |feed: &mut WorldFeed| {
        frame(&gpu, |e, up| {
            feed.record_scrub(&gpu, e, up, &vol, &bins, Some(&canopy), 5).expect("scrubbed");
            feed.record_compose(&gpu, e, up, &vol, &bins, Some(&canopy), COMPOSE_BUDGET).expect("composed");
        });
    };
    frame(&gpu, |e, up| {
        feed.record_compose(&gpu, e, up, &vol, &bins, Some(&canopy), COMPOSE_BUDGET).expect("composed");
    });
    // A clean lap finds nothing.
    for _ in 0..4 {
        step(&mut feed);
    }
    let n = feed.read_counters(&gpu).unwrap();
    assert_eq!((n.scrub_fixed_texels, n.scrub_fixed_bricks), (0, 0));
    // Spoil a 3 × 2 × 2 box inside brick 7 (x 8..16, y 0..8, z 8..16).
    let want = reference(&world, true);
    let (origin, size) = ([9, 3, 10], [3, 2, 2]);
    let mut stale = Vec::new();
    for z in 0..2 {
        for y in 0..2 {
            for x in 0..3 {
                let i = ((origin[2] + z) * 9 + origin[1] + y) * 20 + origin[0] + x;
                let t = want[i as usize];
                stale.push(VoxelTexel([t.0[0] ^ 0x55, t.0[1], t.0[2], t.0[3]]));
            }
        }
    }
    assert_eq!(brick_of(20, 9, 9, 3, 10), 7);
    write_box(&gpu, &vol, origin, size, &stale);
    for _ in 0..4 {
        step(&mut feed);
    }
    assert_eq!(feed.read_volume(&gpu, &vol).unwrap(), want);
    let n = feed.read_counters(&gpu).unwrap();
    assert_eq!((n.scrub_fixed_texels, n.scrub_fixed_bricks), (12, 1));
}

#[test]
fn life_cells_bin_by_brick_in_order() {
    let dims = (9, 5, 17);
    let cells = [
        LifeCell { cell: 9 * 5 * 16 + 8, priority: 1, slot: 7, life: 3, b: 9, leaving: false, order: 0 },
        LifeCell { cell: 1, priority: 2, slot: (1 << 20) - 1, life: 63, b: 255, leaving: true, order: u32::MAX },
    ];
    // The first: x 8, y 0, z 16, brick 5, local (0, 0, 0). The second: brick 0, local x 1.
    assert_eq!(cells[0].words(9, 5), [1 << 9 | 7 << 12, 3 | 9 << 8, 0, 0]);
    assert_eq!(cells[1].words(9, 5), [1 | 2 << 9 | ((1 << 20) - 1) << 12, 63 | 255 << 8 | 1 << 24, 0, u32::MAX]);
    let Some(gpu) = device() else { return };
    assert!(LifeBins::build(&gpu, dims, &[LifeCell { cell: 9 * 5 * 17, ..cells[0] }]).is_err());
    assert!(LifeBins::build(&gpu, dims, &[LifeCell { slot: 1 << 20, ..cells[0] }]).is_err());
}

// --- PRESENTER-QUIET: kept bind groups follow every resource they bind ------------------------

/// **The compose's and the scrub's kept groups follow a new volume, new bins and a new canopy
/// plane; the same inputs again make no group.** A feed warmed on volume A with world 1's bins
/// and canopy (A then equals the §4.2 rule); then a fresh sentinel-filled volume B scrubbed in
/// one lap and composed must equal the rule too (a scrub group kept over A reads A, finds
/// nothing stale and leaves B untouched; a compose group kept over A writes A); then bins and a
/// canopy of world 2 over the same lanes, scrubbed and composed into B, must equal the rule of
/// world 1's lanes with world 2's life and canopy (a kept "feed compose" group would still
/// read world 1's). Guards PRESENTER-QUIET's caches (`compose.rs`'s `ComposeGroups`).
#[test]
fn kept_compose_and_scrub_groups_follow_every_replaced_resource() {
    let Some(gpu) = device() else { return };
    let dims = (20, 9, 17);
    let world = scene(dims, 31);
    let bins = LifeBins::build(&gpu, dims, &world.life).expect("bins");
    let canopy = canopy_texture(&gpu, &world);
    let mut feed = loaded(&gpu, &world, false);
    let all = feed.bricks();
    let vol_a = volume(&gpu, dims);
    sentinel(&gpu, &vol_a, dims);
    frame(&gpu, |e, up| {
        feed.record_scrub(&gpu, e, up, &vol_a, &bins, Some(&canopy), 5).expect("scrubbed");
        feed.record_compose(&gpu, e, up, &vol_a, &bins, Some(&canopy), COMPOSE_BUDGET).expect("composed");
    });
    let want = reference(&world, true);
    assert_eq!(feed.read_volume(&gpu, &vol_a).unwrap(), want, "warm, volume A");

    // The same inputs again: every group kept.
    let before = gpu.creation_counts().bind_groups;
    frame(&gpu, |e, up| {
        feed.record_scrub(&gpu, e, up, &vol_a, &bins, Some(&canopy), 5).expect("scrubbed");
        feed.record_compose(&gpu, e, up, &vol_a, &bins, Some(&canopy), COMPOSE_BUDGET).expect("composed");
    });
    assert_eq!(gpu.creation_counts().bind_groups - before, 0, "the same inputs made bind groups");

    // A new volume: one whole scrub lap marks every brick stale, the compose rewrites them.
    let vol_b = volume(&gpu, dims);
    sentinel(&gpu, &vol_b, dims);
    frame(&gpu, |e, up| {
        feed.record_scrub(&gpu, e, up, &vol_b, &bins, Some(&canopy), all).expect("scrubbed");
        feed.record_compose(&gpu, e, up, &vol_b, &bins, Some(&canopy), COMPOSE_BUDGET).expect("composed");
    });
    assert_eq!(feed.read_volume(&gpu, &vol_b).unwrap(), want, "volume B");
    assert_eq!(feed.read_volume(&gpu, &vol_a).unwrap(), want, "volume A untouched");

    // New bins and a new canopy plane over the same lanes.
    let world2 = scene(dims, 32);
    let mixed = World { dims, terrain: world.terrain.clone(), marks: world.marks.clone(), life: world2.life.clone(), canopy: world2.canopy.clone() };
    let want2 = reference(&mixed, true);
    assert_ne!(want2, want, "fixture: world 2's life and canopy change the picture");
    let bins2 = LifeBins::build(&gpu, dims, &mixed.life).expect("bins");
    let canopy2 = canopy_texture(&gpu, &mixed);
    frame(&gpu, |e, up| {
        feed.record_scrub(&gpu, e, up, &vol_b, &bins2, Some(&canopy2), all).expect("scrubbed");
        feed.record_compose(&gpu, e, up, &vol_b, &bins2, Some(&canopy2), COMPOSE_BUDGET).expect("composed");
    });
    assert_eq!(feed.read_volume(&gpu, &vol_b).unwrap(), want2, "volume B with world 2's bins and canopy");
    // Back to no bins and no canopy (the hosted feed's inputs): terrain and marks alone.
    let bare = World { dims, terrain: world.terrain.clone(), marks: world.marks.clone(), life: Vec::new(), canopy: world.canopy.clone() };
    frame(&gpu, |e, up| {
        feed.record_scrub(&gpu, e, up, &vol_b, None, None, all).expect("scrubbed");
        feed.record_compose(&gpu, e, up, &vol_b, None, None, COMPOSE_BUDGET).expect("composed");
    });
    assert_eq!(feed.read_volume(&gpu, &vol_b).unwrap(), reference(&bare, false), "volume B without bins or canopy");
}

/// FEED-PACE-TESTS: the independent pass over the paced stages (`world_feed_pace_indep_tests.rs`).
#[path = "world_feed_pace_indep_tests.rs"]
mod pace_indep;
