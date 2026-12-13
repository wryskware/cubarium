//! RF-WORLD checkpoint 3: the brick hierarchy and the roof from lists, and the water and
//! material columns. Oracles, from the plan's rules (§4.4; stage 1 plan §4.4):
//! - the hierarchy: a level-1 block is the OR of `bits` over its 4³ cells of the volume (cells
//!   past the edge empty), a level-2 block the OR of its 4³ level-1 blocks: [`level1`],
//!   [`level2`] over the volume read back;
//! - the roof: `roof_table`'s rule written out again ([`roof_ref`]): voxels up to the nearest
//!   solid cell above in the column, clamped to 255, 0 under open sky; solid is a material
//!   code other than 0.
//!
//! The device tests skip where no GPU device opens (the roof's where it lacks R8Uint storage).
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::wgpu_backend::render_core::TileBox;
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

fn materials() -> Vec<FeedMaterial> {
    (0..=8u8).map(|c| FeedMaterial::of_code(c, matches!(c, 2 | 3))).collect()
}

const PRESENT: u32 = 1 << 24;

/// One frame through a fresh 1 MiB ring: `f` records into it, then it is submitted and waited
/// for.
fn frame(gpu: &Gpu, f: impl FnOnce(&mut wgpu::CommandEncoder, &mut Upload<'_>)) {
    let mut ring = UploadRing::new(gpu, 1 << 20, 1);
    let mut encoder = gpu.encoder("feed derive test frame");
    let mut up = ring.begin(gpu, 0).expect("a slot");
    f(&mut encoder, &mut up);
    up.finish(&mut encoder);
    let submission = gpu.queue.submit([encoder.finish()]);
    gpu.wait(Some(submission), Duration::from_secs(20)).expect("the frame finished");
}

/// Scrambled lanes: about half air, water in some cells, marks (with parts, so every
/// hierarchy bit shows up) in some.
fn scene((w, h, d): (u32, u32, u32), salt: u32) -> (Vec<u32>, Vec<u32>) {
    let n = w * h * d;
    let r = |i: u32, k: u32| mix(i.wrapping_mul(11).wrapping_add(k).wrapping_add(salt.wrapping_mul(0x10001)));
    let terrain = (0..n)
        .map(|i| {
            let m = if r(i, 0) % 100 < 70 { 0 } else { 1 + r(i, 1) % 8 } as u8;
            let water = if r(i, 2) % 7 < 5 { 0 } else { r(i, 3) as u8 | 1 };
            terrain_word(m, water, r(i, 4) as u8)
        })
        .collect();
    let marks = (0..n).map(|i| if r(i, 5) % 9 < 7 { 0 } else { PRESENT | r(i, 6) & 0x00FF_FF3F }).collect();
    (terrain, marks)
}

fn texture(gpu: &Gpu, label: &str, (w, h, d): (u32, u32, u32), format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
    gpu.texture(
        label,
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
        wgpu::TextureDimension::D3,
        format,
        usage | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
    )
}

/// Every texel of `tex` (`texel` bytes each) set to `bytes`.
fn fill(gpu: &Gpu, tex: &wgpu::Texture, texel: u32, bytes: &[u8]) {
    let (w, h, d) = (tex.width(), tex.height(), tex.depth_or_array_layers());
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * texel), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
    );
}

const SENTINEL: u32 = 0xDEAD_BEEF;
const ROOF_SENTINEL: u8 = 0xEE;

fn dims1((w, h, d): (u32, u32, u32)) -> (u32, u32, u32) {
    (w.div_ceil(4), h.div_ceil(4), d.div_ceil(4))
}

/// The two hierarchy levels of a `dims` world, sentinel-filled.
fn levels(gpu: &Gpu, dims: (u32, u32, u32)) -> (wgpu::Texture, wgpu::Texture) {
    let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
    let n1 = dims1(dims);
    let l1 = texture(gpu, "test l1", n1, crate::wgpu_backend::render_core::BRICK1_FORMAT, usage);
    let l2 = texture(gpu, "test l2", dims1(n1), wgpu::TextureFormat::R32Uint, usage);
    sentinel_levels(gpu, &l1, &l2);
    (l1, l2)
}

fn sentinel_levels(gpu: &Gpu, l1: &wgpu::Texture, l2: &wgpu::Texture) {
    for (t, width) in [(l1, 4), (l2, 1)] {
        let n = t.width() * t.height() * t.depth_or_array_layers();
        fill(gpu, t, width * 4, bytemuck::cast_slice(&vec![SENTINEL; (n * width) as usize]));
    }
}

fn views(l1: &wgpu::Texture, l2: &wgpu::Texture) -> (wgpu::TextureView, wgpu::TextureView) {
    (l1.create_view(&Default::default()), l2.create_view(&Default::default()))
}

fn volume(gpu: &Gpu, dims: (u32, u32, u32)) -> wgpu::Texture {
    texture(gpu, "test volume", dims, wgpu::TextureFormat::Rgba8Uint, VOLUME_USAGE)
}

/// `rcore_bricks.wgsl`'s `bits`: solid, a drawn part, a sun-stopping part, water in air.
fn bits(t: VoxelTexel) -> u32 {
    let (r, g) = (u32::from(t.0[0]), t.0[1]);
    let part = (r >> 2) & 7;
    u32::from(r & 3 != 0)
        | if (1..=6).contains(&part) { 2 } else { 0 }
        | if matches!(part, 1 | 2 | 3 | 5 | 6) { 4 } else { 0 }
        | if r & 3 == 0 && g != 0 { 8 } else { 0 }
}

fn level1(vol: &[VoxelTexel], dims: (u32, u32, u32)) -> Vec<u32> {
    level1_texels(vol, dims).iter().map(|b| b[0]).collect()
}

fn level1_texels(vol: &[VoxelTexel], (w, h, d): (u32, u32, u32)) -> Vec<[u32; 4]> {
    let n1 = dims1((w, h, d));
    let mut out = vec![[0; 4]; (n1.0 * n1.1 * n1.2) as usize];
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                let b = &mut out[((z / 4 * n1.1 + y / 4) * n1.0 + x / 4) as usize];
                let v = vol[((z * h + y) * w + x) as usize];
                b[0] |= bits(v);
                let part = v.part();
                if !matches!(part, 1 | 2 | 3 | 5 | 6) { continue; }
                if matches!(part, 2 | 3) {
                    let h = crate::cord::cell_hash(x as i32, y as i32, z as i32, 32) & 65535;
                    if h * 15 < u32::from(v.0[2] >> 4) * 65536 { continue; }
                }
                let k = x % 4 + 4 * (y % 4) + 16 * (z % 4);
                b[1 + (k / 32) as usize] |= 1 << (k % 32);
                if matches!(part, 2 | 5 | 6) { b[3] |= 1 << (k % 32); }
            }
        }
    }
    out
}

fn level2(l1: &[u32], n1: (u32, u32, u32)) -> Vec<u32> {
    let n2 = dims1(n1);
    let mut out = vec![0; (n2.0 * n2.1 * n2.2) as usize];
    for z in 0..n1.2 {
        for y in 0..n1.1 {
            for x in 0..n1.0 {
                out[((z / 4 * n2.1 + y / 4) * n2.0 + x / 4) as usize] |= l1[((z * n1.1 + y) * n1.0 + x) as usize];
            }
        }
    }
    out
}

/// `roof_table` (crates/cubarium/src/sink/gpu/voxel.rs) over the terrain lane.
fn roof_ref(terrain: &[u32], (w, h, d): (u32, u32, u32)) -> Vec<u8> {
    let mut out = vec![0u8; terrain.len()];
    for z in 0..d {
        for x in 0..w {
            let mut nearest: Option<u32> = None;
            for y in (0..h).rev() {
                let i = ((z * h + y) * w + x) as usize;
                out[i] = nearest.map_or(0, |r| (r - y).min(255) as u8);
                if terrain[i] & 0xFF != 0 {
                    nearest = Some(y);
                }
            }
        }
    }
    out
}

fn loaded(gpu: &Gpu, dims: (u32, u32, u32), wrap_z: bool, terrain: &[u32], marks: &[u32]) -> WorldFeed {
    let mut feed = WorldFeed::new(gpu, dims, wrap_z, &materials()).expect("a feed");
    frame(gpu, |e, up| {
        let slices = [WholeSlice::Terrain { first: 0, words: terrain }, WholeSlice::Marks { first: 0, words: marks }];
        feed.upload_whole(gpu, e, up, &slices).expect("whole");
    });
    feed
}

/// Random edits over about a twentieth of the cells, the first and last cell and the far
/// corners always among them: material, water and pore bytes and mark words.
fn edits((w, h, d): (u32, u32, u32), salt: u32) -> (LaneLists, MarkList) {
    let n = w * h * d;
    let mut cells: BTreeSet<u32> = (0..n).filter(|&i| mix(i ^ salt.wrapping_mul(0x9E37)) % 20 == 0).collect();
    cells.extend([0, n - 1, w - 1, (h - 1) * w, (d - 1) * w * h]);
    let (mut lanes, mut marks) = (LaneLists::default(), MarkList::default());
    for c in cells {
        let r = mix(c.wrapping_add(salt));
        let lists = [&mut lanes.material, &mut lanes.water, &mut lanes.pore];
        let vals = [if r % 2 == 0 { 0 } else { (1 + r % 8) as u8 }, (r >> 8) as u8, (r >> 16) as u8];
        for (k, (list, v)) in lists.into_iter().zip(vals).enumerate() {
            if r >> (24 + k) & 1 == 0 {
                list.cells.push(c);
                list.vals.push(v);
            }
        }
        if r >> 28 & 1 == 0 {
            marks.cells.push(c);
            marks.words.push(if r >> 29 & 1 == 0 { 0 } else { PRESENT | mix(r) & 0x00FF_FF3F });
        }
    }
    (lanes, marks)
}

/// The lists applied to CPU copies of the lanes (§5.1).
fn apply_cpu(terrain: &mut [u32], marks: &mut [u32], lanes: &LaneLists, m: &MarkList) {
    for (list, lane) in [(&lanes.material, Lane::Material), (&lanes.water, Lane::Water), (&lanes.pore, Lane::Pore)] {
        for (&c, &v) in list.cells.iter().zip(&list.vals) {
            let t = &mut terrain[c as usize];
            *t = *t & !(0xFF << lane.shift()) | u32::from(v) << lane.shift();
        }
    }
    for (&c, &word) in m.cells.iter().zip(&m.words) {
        marks[c as usize] = word;
    }
}

fn assert_levels(gpu: &Gpu, feed: &WorldFeed, vol: &wgpu::Texture, l1: &wgpu::Texture, l2: &wgpu::Texture, what: &str) {
    let dims = feed.dims();
    let expected = level1_texels(&feed.read_volume(gpu, vol).unwrap(), dims);
    let got: Vec<[u32; 4]> = bytemuck::pod_collect_to_vec(&feed.read_texture(gpu, l1, 16).unwrap());
    assert_eq!(got, expected, "{what}: level 1 classes and masks");
    let want1: Vec<_> = expected.iter().map(|b| b[0]).collect();
    assert_eq!(feed.read_bricks(gpu, l2).unwrap(), level2(&want1, dims1(dims)), "{what}: level 2");
}

/// **The hierarchy from the compose's list equals a whole rebuild** after random edits: partial
/// blocks of both levels on every axis, several level-2 blocks, and a torus.
#[test]
fn hierarchy_from_the_list_equals_a_whole_rebuild() {
    let Some(gpu) = device() else { return };
    let bins_of = |dims| LifeBins::empty(&gpu, dims);
    for (dims, wrap_z) in [((9, 5, 17), false), ((40, 18, 33), false), ((16, 9, 24), true)] {
        let (mut terrain, mut marks) = scene(dims, dims.0);
        let mut feed = loaded(&gpu, dims, wrap_z, &terrain, &marks);
        let bins = bins_of(dims);
        let vol = volume(&gpu, dims);
        let (l1, l2) = levels(&gpu, dims);
        let (v1, v2) = views(&l1, &l2);
        // The load: every brick composed, the hierarchy from that list.
        frame(&gpu, |e, up| {
            feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
            feed.record_hierarchy(&gpu, e, up, &vol, (&v1, &v2), false).expect("hierarchy");
        });
        assert_levels(&gpu, &feed, &vol, &l1, &l2, &format!("{dims:?} load"));
        for round in 0..2 {
            let (lanes, m) = edits(dims, round * 7 + dims.1);
            apply_cpu(&mut terrain, &mut marks, &lanes, &m);
            feed.stage(&lanes, &m).expect("staged");
            frame(&gpu, |e, up| {
                feed.record_apply(&gpu, e, up).expect("applied");
                feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
                feed.record_hierarchy(&gpu, e, up, &vol, (&v1, &v2), false).expect("hierarchy");
            });
            assert!(feed.read_counters(&gpu).unwrap().composed > 0, "the edits composed bricks");
            assert_levels(&gpu, &feed, &vol, &l1, &l2, &format!("{dims:?} round {round}"));
            // The whole rebuild from the same volume gives the same blocks.
            let (w1, w2) = levels(&gpu, dims);
            let (wv1, wv2) = views(&w1, &w2);
            frame(&gpu, |e, up| feed.record_hierarchy(&gpu, e, up, &vol, (&wv1, &wv2), true).expect("whole"));
            assert_eq!(feed.read_texture(&gpu, &w1, 16).unwrap(), feed.read_texture(&gpu, &l1, 16).unwrap(), "{dims:?} whole level 1");
            assert_eq!(feed.read_bricks(&gpu, &w2).unwrap(), feed.read_bricks(&gpu, &l2).unwrap(), "{dims:?} whole level 2");
        }
    }
}

/// Only the blocks of the bricks the compose wrote are rewritten: a level-1 block elsewhere
/// keeps what it held, and a level-2 block over none of them too.
#[test]
fn the_hierarchy_rewrites_only_the_composed_bricks_blocks() {
    let Some(gpu) = device() else { return };
    let dims = (40, 18, 33);
    let (terrain, marks) = scene(dims, 5);
    let mut feed = loaded(&gpu, dims, false, &terrain, &marks);
    let bins = LifeBins::empty(&gpu, dims);
    let vol = volume(&gpu, dims);
    let (l1, l2) = levels(&gpu, dims);
    let (v1, v2) = views(&l1, &l2);
    frame(&gpu, |e, up| {
        feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
    });
    // One material record in the last (partial) brick along x, y and z: cell (39, 17, 32).
    let cell = (32 * 18 + 17) * 40 + 39;
    let lanes = LaneLists { material: LaneList { cells: vec![cell], vals: vec![3] }, ..Default::default() };
    feed.stage(&lanes, &MarkList::default()).expect("staged");
    frame(&gpu, |e, up| {
        feed.record_apply(&gpu, e, up).expect("applied");
        feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
        feed.record_hierarchy(&gpu, e, up, &vol, (&v1, &v2), false).expect("hierarchy");
    });
    let n1 = dims1(dims);
    let want1 = level1(&feed.read_volume(&gpu, &vol).unwrap(), dims);
    let got1 = feed.read_bricks(&gpu, &l1).unwrap();
    // The 8³ brick (4, 2, 4) covers level-1 blocks x 8..10, y 4..5 (n1.1 = 5), z 8..9 (n1.2 = 9).
    let ours = |x: u32, y: u32, z: u32| (8..10).contains(&x) && y == 4 && z == 8;
    for z in 0..n1.2 {
        for y in 0..n1.1 {
            for x in 0..n1.0 {
                let i = ((z * n1.1 + y) * n1.0 + x) as usize;
                let want = if ours(x, y, z) { want1[i] } else { SENTINEL };
                assert_eq!(got1[i], want, "level 1 ({x}, {y}, {z})");
            }
        }
    }
    let n2 = dims1(n1);
    let want2 = level2(&got1, n1);
    let got2 = feed.read_bricks(&gpu, &l2).unwrap();
    for (i, (&g, &w)) in got2.iter().zip(&want2).enumerate() {
        let parent = i as u32 == (2 * n2.1 + 1) * n2.0 + 2;
        assert_eq!(g, if parent { w } else { SENTINEL }, "level 2 block {i}");
    }
}

/// **An empty compose list changes nothing**: no hierarchy block and no roof texel.
#[test]
fn an_empty_composed_list_changes_nothing() {
    let Some(gpu) = device() else { return };
    let dims = (16, 9, 24);
    let (terrain, marks) = scene(dims, 9);
    let mut feed = loaded(&gpu, dims, true, &terrain, &marks);
    let bins = LifeBins::empty(&gpu, dims);
    let vol = volume(&gpu, dims);
    let (l1, l2) = levels(&gpu, dims);
    let (v1, v2) = views(&l1, &l2);
    let roof = roof_storage_ok(&gpu).then(|| texture(&gpu, "test roof", dims, wgpu::TextureFormat::R8Uint, ROOF_USAGE));
    frame(&gpu, |e, up| {
        feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
        feed.record_hierarchy(&gpu, e, up, &vol, (&v1, &v2), false).expect("hierarchy");
        if let Some(r) = &roof {
            feed.record_roof(&gpu, e, up, r, false).expect("roof");
        }
    });
    sentinel_levels(&gpu, &l1, &l2);
    let n = (dims.0 * dims.1 * dims.2) as usize;
    if let Some(r) = &roof {
        fill(&gpu, r, 1, &vec![ROOF_SENTINEL; n]);
    }
    // Nothing staged: the compose takes no brick.
    frame(&gpu, |e, up| {
        feed.record_apply(&gpu, e, up).expect("applied");
        feed.record_compose(&gpu, e, up, &vol, &bins, None, COMPOSE_BUDGET).expect("composed");
        feed.record_hierarchy(&gpu, e, up, &vol, (&v1, &v2), false).expect("hierarchy");
        if let Some(r) = &roof {
            feed.record_roof(&gpu, e, up, r, false).expect("roof");
        }
    });
    assert_eq!(feed.read_counters(&gpu).unwrap().composed, 0);
    assert!(feed.read_bricks(&gpu, &l1).unwrap().iter().all(|&b| b == SENTINEL), "a level-1 block changed");
    assert!(feed.read_bricks(&gpu, &l2).unwrap().iter().all(|&b| b == SENTINEL), "a level-2 block changed");
    if let Some(r) = &roof {
        assert!(feed.read_roof(&gpu, r).unwrap().iter().all(|&b| b == ROOF_SENTINEL), "a roof texel changed");
    }
}

/// Ground with caves and overhangs: columns solid below a scrambled height, holes in it, and
/// floating cells above. Column (1, 1) holds only its top cell, so a tall world's gap passes
/// 255 under it.
fn ground((w, h, d): (u32, u32, u32), salt: u32) -> Vec<u32> {
    (0..w * h * d)
        .map(|i| {
            let (x, y, z) = (i % w, i / w % h, i / (w * h));
            let top = mix(z * w + x + salt) % h;
            let solid = if (x, z) == (1, 1) {
                y == h - 1
            } else {
                (y < top && mix(i ^ salt) % 6 != 0) || mix(i.wrapping_mul(3) ^ salt) % 23 == 0
            };
            terrain_word(if solid { 1 + (mix(i) % 8) as u8 } else { 0 }, (mix(i + 1) % 3) as u8, 0)
        })
        .collect()
}

/// **The roof follows solidity edits and only them**: after the load it equals `roof_table`;
/// after digs, builds and fills at the world's edges, every column under an 8³ brick a
/// material record touched equals `roof_table` of the new terrain, and the columns under
/// bricks that only water, pore and mark records touched keep what they held. Includes a
/// column deeper than 255 and a torus.
#[test]
fn the_roof_follows_solidity_edits() {
    let Some(gpu) = device() else { return };
    if !roof_storage_ok(&gpu) {
        eprintln!("skipped: this device has no R8Uint storage");
        return;
    }
    for (dims, wrap_z) in [((9, 270, 3), false), ((19, 12, 17), false), ((16, 9, 24), true)] {
        let (w, h, d) = dims;
        let n = (w * h * d) as usize;
        let mut terrain = ground(dims, w * h);
        let marks = vec![0; n];
        let mut feed = loaded(&gpu, dims, wrap_z, &terrain, &marks);
        let roof = texture(&gpu, "test roof", dims, wgpu::TextureFormat::R8Uint, ROOF_USAGE);
        fill(&gpu, &roof, 1, &vec![ROOF_SENTINEL; n]);
        // The load's whole terrain slice marked every brick for the roof.
        frame(&gpu, |e, up| feed.record_roof(&gpu, e, up, &roof, false).expect("roof"));
        assert_eq!(feed.read_roof(&gpu, &roof).unwrap(), roof_ref(&terrain, dims), "{dims:?} load");
        let at = |x: u32, y: u32, z: u32| (z * h + y) * w + x;
        if h > 256 {
            assert_eq!(feed.read_roof(&gpu, &roof).unwrap()[at(1, 0, 1) as usize], 255, "the clamp");
        }
        fill(&gpu, &roof, 1, &vec![ROOF_SENTINEL; n]);
        // A dig at the top corner, a build at the far top corner, a fill at the floor, a
        // record that rewrites a cell's own material; water, pore and marks in the far column
        // of bricks along x on the first row of bricks along z.
        let mut material: BTreeMap<u32, u8> = BTreeMap::new();
        material.insert(at(0, h - 1, 0), 0);
        material.insert(at(0, h / 2, 0), 0);
        material.insert(at(w - 1, h - 1, d - 1), 4);
        material.insert(at(w - 1, 0, d - 1), 2);
        material.insert(at(w / 2, h - 2, d - 1), 6);
        let same = at(1, 0, d - 1);
        material.insert(same, (terrain[same as usize] & 0xFF) as u8);
        let other = at(w - 1, h / 2, 0);
        let lanes = LaneLists {
            material: LaneList { cells: material.keys().copied().collect(), vals: material.values().copied().collect() },
            water: LaneList { cells: vec![other], vals: vec![200] },
            pore: LaneList { cells: vec![other], vals: vec![9] },
        };
        let m = MarkList { cells: vec![other], words: vec![PRESENT | 0x0101_0101] };
        let mut marks = marks;
        apply_cpu(&mut terrain, &mut marks, &lanes, &m);
        feed.stage(&lanes, &m).expect("staged");
        frame(&gpu, |e, up| {
            feed.record_apply(&gpu, e, up).expect("applied");
            feed.record_roof(&gpu, e, up, &roof, false).expect("roof");
        });
        let want = roof_ref(&terrain, dims);
        let got = feed.read_roof(&gpu, &roof).unwrap();
        let touched: BTreeSet<(u32, u32)> = material.keys().map(|&c| (c % w / 8, c / (w * h) / 8)).collect();
        if d > 8 {
            assert!(!touched.contains(&((w - 1) / 8, 0)), "the water-only column of bricks is apart");
        }
        for z in 0..d {
            for x in 0..w {
                let ours = touched.contains(&(x / 8, z / 8));
                for y in 0..h {
                    let i = at(x, y, z) as usize;
                    let expect = if ours { want[i] } else { ROOF_SENTINEL };
                    assert_eq!(got[i], expect, "{dims:?} ({x}, {y}, {z}) under a material record: {ours}");
                }
            }
        }
        // The marks were taken: a second pass writes nothing; `whole` writes every column.
        fill(&gpu, &roof, 1, &vec![ROOF_SENTINEL; n]);
        frame(&gpu, |e, up| feed.record_roof(&gpu, e, up, &roof, false).expect("roof"));
        assert!(feed.read_roof(&gpu, &roof).unwrap().iter().all(|&b| b == ROOF_SENTINEL), "{dims:?}: marks left");
        frame(&gpu, |e, up| feed.record_roof(&gpu, e, up, &roof, true).expect("whole roof"));
        assert_eq!(feed.read_roof(&gpu, &roof).unwrap(), want, "{dims:?} whole");
    }
}

/// The columns of a [`Columns::Listed`], each box one z row.
fn columns_of(c: &Columns) -> BTreeSet<(u32, u32)> {
    let Columns::Listed(boxes) = c else { panic!("listed columns") };
    let mut out = BTreeSet::new();
    for TileBox { x, z } in boxes {
        assert_eq!(z.len(), 1, "one row a box");
        for xx in x.clone() {
            assert!(out.insert((xx, z.start)), "column ({xx}, {}) twice", z.start);
        }
    }
    out
}

/// **The water and material columns**: the water set is the columns of every water and
/// material record, the material set those of material records, across two stages, with
/// nothing from pore and mark records; a take empties them; a whole slice makes its kinds
/// `All`.
#[test]
fn columns_follow_water_and_material_records() {
    let Some(gpu) = device() else { return };
    let dims = (16, 9, 24);
    let (w, h, _) = dims;
    let mut feed = WorldFeed::new(&gpu, dims, true, &materials()).expect("a feed");
    let col = |c: u32| (c % w, c / (w * h));
    let mut want_water = BTreeSet::new();
    let mut want_material = BTreeSet::new();
    for salt in [1, 2] {
        let (lanes, m) = edits(dims, salt);
        want_material.extend(lanes.material.cells.iter().map(|&c| col(c)));
        want_water.extend(lanes.material.cells.iter().chain(&lanes.water.cells).map(|&c| col(c)));
        feed.stage(&lanes, &m).expect("staged");
    }
    // A pore and a mark record alone add no column.
    let lone = 3 * w * h + 2 * w + 5;
    let lanes = LaneLists { pore: LaneList { cells: vec![lone], vals: vec![1] }, ..Default::default() };
    feed.stage(&lanes, &MarkList { cells: vec![lone], words: vec![PRESENT] }).expect("staged");
    assert!(!want_water.contains(&col(lone)));
    let got = feed.take_columns();
    assert_eq!(columns_of(&got.water), want_water);
    assert_eq!(columns_of(&got.material), want_material);
    assert_eq!(feed.take_columns(), FeedColumns::default(), "a take empties them");
    let words = vec![0u32; (w * h) as usize];
    frame(&gpu, |e, up| {
        feed.upload_whole(&gpu, e, up, &[WholeSlice::Byte { lane: Lane::Water, first: 0, bytes: &vec![0u8; 10] }]).expect("whole")
    });
    let lanes = LaneLists { material: LaneList { cells: vec![lone], vals: vec![1] }, ..Default::default() };
    feed.stage(&lanes, &MarkList::default()).expect("staged");
    let got = feed.take_columns();
    assert_eq!(got.water, Columns::All);
    assert_eq!(columns_of(&got.material), BTreeSet::from([col(lone)]));
    frame(&gpu, |e, up| feed.upload_whole(&gpu, e, up, &[WholeSlice::Terrain { first: 0, words: &words }]).expect("whole"));
    assert_eq!(feed.take_columns(), FeedColumns { water: Columns::All, material: Columns::All, sky: SkyBoxes::All });
}

// --- PRESENTER-QUIET: kept bind groups follow every resource they bind ------------------------

/// A list in the resolve's form (`plant_resolve.rs`): the count at word 1, `bricks` from word 8.
fn brick_list(gpu: &Gpu, bricks: &[u32]) -> wgpu::Buffer {
    let mut words = vec![0u32, bricks.len() as u32, 0, 0, 0, 0, 0, 0];
    words.extend_from_slice(bricks);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("test brick list"),
        size: words.len() as u64 * 4,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&buffer, 0, bytemuck::cast_slice(&words));
    buffer
}

/// **The hierarchy's and the roof's kept groups follow a new volume, new levels, another list
/// and a new roof texture; the same inputs again make no group.** A feed warmed on volume A,
/// levels A and roof A, then given: volume B (another world's texels) into levels A; levels B
/// from volume B; a list naming only brick X, then another buffer naming only brick Y, then X's
/// again; a fresh roof texture. Each result against the CPU rule over the volume or terrain it
/// was given (`level1`, `roof_ref`): a group kept over a replaced resource would read volume A,
/// write levels A or roof A, or rebuild the old list's brick. Guards PRESENTER-QUIET's caches
/// (`derive.rs`'s `DeriveGroups`).
#[test]
fn kept_hierarchy_and_roof_groups_follow_every_replaced_resource() {
    let Some(gpu) = device() else { return };
    let dims = (16, 9, 24);
    let (terrain, marks) = scene(dims, 21);
    let mut feed = loaded(&gpu, dims, true, &terrain, &marks);
    let (terrain_b, marks_b) = scene(dims, 22);
    let mut other = loaded(&gpu, dims, true, &terrain_b, &marks_b);
    let bins = LifeBins::empty(&gpu, dims);
    let (vol_a, vol_b) = (volume(&gpu, dims), volume(&gpu, dims));
    let roof_ok = roof_storage_ok(&gpu);
    let n = (dims.0 * dims.1 * dims.2) as usize;
    let roof_a = roof_ok.then(|| texture(&gpu, "test roof a", dims, wgpu::TextureFormat::R8Uint, ROOF_USAGE));
    let (l1a, l2a) = levels(&gpu, dims);
    let (v1a, v2a) = views(&l1a, &l2a);
    frame(&gpu, |e, up| {
        feed.record_compose(&gpu, e, up, &vol_a, &bins, None, COMPOSE_BUDGET).expect("composed");
        feed.record_hierarchy(&gpu, e, up, &vol_a, (&v1a, &v2a), false).expect("hierarchy");
        if let Some(r) = &roof_a {
            feed.record_roof(&gpu, e, up, r, true).expect("roof");
        }
        other.record_compose(&gpu, e, up, &vol_b, &bins, None, COMPOSE_BUDGET).expect("composed b");
    });
    assert_levels(&gpu, &feed, &vol_a, &l1a, &l2a, "warm, volume A");
    assert_ne!(level1(&feed.read_volume(&gpu, &vol_a).unwrap(), dims), level1(&feed.read_volume(&gpu, &vol_b).unwrap(), dims), "fixture: the volumes differ in the hierarchy");

    // The same inputs again: every group kept.
    let before = gpu.creation_counts().bind_groups;
    frame(&gpu, |e, up| {
        feed.record_compose(&gpu, e, up, &vol_a, &bins, None, COMPOSE_BUDGET).expect("composed");
        feed.record_hierarchy(&gpu, e, up, &vol_a, (&v1a, &v2a), false).expect("hierarchy");
        if let Some(r) = &roof_a {
            feed.record_roof(&gpu, e, up, r, false).expect("roof");
        }
    });
    assert_eq!(gpu.creation_counts().bind_groups - before, 0, "the same inputs made bind groups");

    // A new volume into the same levels.
    sentinel_levels(&gpu, &l1a, &l2a);
    frame(&gpu, |e, up| feed.record_hierarchy(&gpu, e, up, &vol_b, (&v1a, &v2a), true).expect("hierarchy"));
    assert_levels(&gpu, &feed, &vol_b, &l1a, &l2a, "volume B into levels A");
    // New levels from the same volume.
    let (l1b, l2b) = levels(&gpu, dims);
    let (v1b, v2b) = views(&l1b, &l2b);
    sentinel_levels(&gpu, &l1a, &l2a);
    frame(&gpu, |e, up| feed.record_hierarchy(&gpu, e, up, &vol_b, (&v1b, &v2b), true).expect("hierarchy"));
    assert_levels(&gpu, &feed, &vol_b, &l1b, &l2b, "volume B into levels B");
    assert!(feed.read_bricks(&gpu, &l1a).unwrap().iter().all(|&b| b == SENTINEL), "levels A were written after levels B replaced them");

    // Lists: X's brick, then another buffer with Y's, then X's again.
    let (w, h, _) = dims;
    let n1 = dims1(dims);
    let want1 = level1(&feed.read_volume(&gpu, &vol_b).unwrap(), dims);
    let (bx, by) = (0u32, feed.bricks() - 1);
    let (list_x, list_y) = (brick_list(&gpu, &[bx]), brick_list(&gpu, &[by]));
    for (list, brick, what) in [(&list_x, bx, "list X"), (&list_y, by, "list Y"), (&list_x, bx, "list X again")] {
        sentinel_levels(&gpu, &l1b, &l2b);
        frame(&gpu, |e, up| feed.hierarchy_list(&gpu, e, up, &vol_b, (&v1b, &v2b), false, list, Some(1)).expect("hierarchy"));
        let got1 = feed.read_bricks(&gpu, &l1b).unwrap();
        for z in 0..n1.2 {
            for y in 0..n1.1 {
                for x in 0..n1.0 {
                    let i = ((z * n1.1 + y) * n1.0 + x) as usize;
                    let ours = crate::voxel::brick_of(w, h, 4 * x, 4 * y, 4 * z) == brick;
                    assert_eq!(got1[i], if ours { want1[i] } else { SENTINEL }, "{what}: level 1 ({x}, {y}, {z})");
                }
            }
        }
    }

    // A new roof texture.
    if let Some(r) = roof_a {
        assert_eq!(feed.read_roof(&gpu, &r).unwrap(), roof_ref(&terrain, dims), "warm roof A");
        let roof_b = texture(&gpu, "test roof b", dims, wgpu::TextureFormat::R8Uint, ROOF_USAGE);
        fill(&gpu, &roof_b, 1, &vec![ROOF_SENTINEL; n]);
        fill(&gpu, &r, 1, &vec![ROOF_SENTINEL; n]);
        frame(&gpu, |e, up| feed.record_roof(&gpu, e, up, &roof_b, true).expect("roof"));
        assert_eq!(feed.read_roof(&gpu, &roof_b).unwrap(), roof_ref(&terrain, dims), "roof B");
        assert!(feed.read_roof(&gpu, &r).unwrap().iter().all(|&b| b == ROOF_SENTINEL), "roof A was written after roof B replaced it");
    } else {
        eprintln!("the roof part skipped: this device has no R8Uint storage");
    }
}
