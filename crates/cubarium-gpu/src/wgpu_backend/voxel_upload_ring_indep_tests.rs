//! UPLOAD-RING-TESTS (independent): the renderer's images hold the newest pack after every
//! submitted frame, through the frame-sized ring and the one staging store.
//!
//! Contract (UPLOAD-RING brief): every submitted frame leaves the voxel image (and the roof and
//! sky planes) equal to the pack that frame carried, texel for texel; a full upload is whole in
//! the frame that carries it; a frame recorded and dropped leaves nothing missing from the next
//! submitted frame; a pack staged while an earlier frame is in flight neither reaches nor
//! corrupts that frame; one-shot upload buffers are released once their frame has run; the
//! ring's slots are sized for a frame's share, not the world. Oracle: the volumes and planes the
//! test packed, against the images read back. Worlds are no multiple of the 8-texel brick in any
//! axis, so the far bricks are partial, and brick packs include both ends of a row at the x-wrap
//! seam. Skips where no GPU device opens.
#![forbid(unsafe_code)]

use super::*;
use crate::target::Headless;
use std::time::Duration;

fn gpu() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            None
        }
    }
}

/// An unlit world `w x h x d`.
fn flat(w: u32, h: u32, d: u32) -> VoxelParams {
    VoxelParams { width: w, height: h, depth: d, raster_w: 512, raster_h: 240, ..crate::voxel::tests::params() }
}

/// A lit world with every effect off (the roof and the sky planes go up).
fn lit(w: u32, h: u32, d: u32) -> VoxelParams {
    VoxelParams {
        width: w,
        height: h,
        depth: d,
        base: 100,
        raster_w: w * 4,
        raster_h: 128,
        lit: true,
        haze: 0.0,
        plants: None,
        effects: crate::sunvis::Effects { shadows: false, reflections: false, glow: false, ao: false, ..Default::default() },
        ..crate::voxel::tests::params()
    }
}

/// A world image read back whole, rows packed (any texel size).
fn read_image(gpu: &Gpu, t: &wgpu::Texture) -> Vec<u8> {
    let texel = t.format().block_copy_size(None).expect("a plain format");
    let (w, h, d) = (t.width(), t.height(), t.depth_or_array_layers());
    let pitch = (w * texel).next_multiple_of(256);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("upload ring indep read-back"),
        size: u64::from(pitch * h * d),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("upload ring indep read-back");
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pitch), rows_per_image: Some(h) },
        },
        t.size(),
    );
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.device
        .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(Duration::from_secs(20)) })
        .expect("the read-back finished");
    let mapped = slice.get_mapped_range().expect("mapped");
    let out = mapped.chunks(pitch as usize).flat_map(|row| row[..(w * texel) as usize].to_vec()).collect();
    drop(mapped);
    buffer.unmap();
    out
}

/// The image of world plane `i` equals `want` (one byte a texel for the planes, four for the
/// voxels), else a panic naming the first differing texel.
fn assert_image(gpu: &Gpu, r: &VoxelRenderer, i: usize, want: &[u8], what: &str) {
    let p = r.params();
    let got = read_image(gpu, &r.world[i].texture);
    assert_eq!(got.len(), want.len(), "{what}: image {i} size");
    let texel = want.len() / p.voxel_count();
    let off: Vec<usize> = (0..want.len()).filter(|&k| got[k] != want[k]).collect();
    if let Some(&k) = off.first() {
        let t = (k / texel) as u32;
        let (x, y, z) = (t % p.width, t / p.width % p.height, t / (p.width * p.height));
        panic!("{what}: {} bytes of image {i} differ from the newest pack, first at ({x}, {y}, {z})", off.len());
    }
}

fn assert_volume(gpu: &Gpu, r: &VoxelRenderer, want: &[VoxelTexel], what: &str) {
    assert_image(gpu, r, 0, bytemuck::cast_slice(want), what);
}

/// A volume whose texels differ by position in every row and slab, and from every other seed's.
fn volume(p: &VoxelParams, seed: u8) -> Vec<VoxelTexel> {
    let mut v = Vec::with_capacity(p.voxel_count());
    for z in 0..p.depth {
        for y in 0..p.height {
            for x in 0..p.width {
                v.push(VoxelTexel([seed, x as u8, (y + 61 * z) as u8, (x / 7 + y * 3) as u8 ^ seed]));
            }
        }
    }
    v
}

/// `master` with bricks `bricks` changed to `seed`'s, still differing by position.
fn change_bricks(p: &VoxelParams, master: &mut [VoxelTexel], bricks: &[u32], seed: u8) {
    let (bw, bh, _) = brick_dims(p.width, p.height, p.depth);
    for &b in bricks {
        let (x0, y0, z0) = ((b % bw) * BRICK, (b / bw % bh) * BRICK, (b / (bw * bh)) * BRICK);
        for z in z0..(z0 + BRICK).min(p.depth) {
            for y in y0..(y0 + BRICK).min(p.height) {
                for x in x0..(x0 + BRICK).min(p.width) {
                    let t = &mut master[VoxelStaging::index(p.width, p.height, x, y, z)].0;
                    t[0] = seed;
                    t[3] = seed ^ (x as u8).wrapping_add(z as u8);
                }
            }
        }
    }
}

/// The bricks of `p` at its far edges and its seam: both ends of the first row (x 0 and the
/// partial last column, the x-wrap seam), the partial top brick, the partial far slab's brick,
/// the far corner (partial in all three), and one interior brick.
fn edge_bricks(p: &VoxelParams) -> Vec<u32> {
    let (bw, bh, bd) = brick_dims(p.width, p.height, p.depth);
    let at = |x: u32, y: u32, z: u32| (z * bh + y) * bw + x;
    vec![at(0, 0, 0), at(bw - 1, 0, 0), at(1, bh - 1, 1), at(2, 1, bd - 1), at(bw - 1, bh - 1, bd - 1), at(1, 1, 1)]
}

/// The roof and sky a test packs, with their keys.
#[derive(Clone)]
struct Planes {
    roof: Vec<u8>,
    sky: Vec<u8>,
    keys: (u64, u64),
}

/// What a pack carries in its voxels.
enum Pack<'a> {
    Whole,
    Bricks(&'a [u32]),
}

/// Stage `master` (and `planes`, where the renderer asks for them).
fn stage(r: &mut VoxelRenderer, master: &[VoxelTexel], pack: Pack<'_>, planes: Option<&Planes>) {
    let p = r.params();
    let mut keys = [1; SLOW_PLANES];
    if let Some(pl) = planes {
        keys[PLANE_ROOF] = pl.keys.0;
        keys[PLANE_SKY] = pl.keys.1;
    }
    let ok = r.stage(keys, |st| {
        match pack {
            Pack::Whole => st.owed.mark_full(),
            Pack::Bricks(list) => list.iter().for_each(|&b| st.owed.mark(b)),
        }
        write_upload(master, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        for (plane, dst) in [(PLANE_ROOF, &mut *st.roof), (PLANE_SKY, &mut *st.sky)] {
            if !st.write[plane] {
                continue;
            }
            match planes {
                Some(pl) => {
                    let src = if plane == PLANE_ROOF { &pl.roof } else { &pl.sky };
                    match &st.regions[plane] {
                        Some(boxes) => boxes.iter().for_each(|b| b.copy(p.width, p.height, dst, src)),
                        None => dst.copy_from_slice(src),
                    }
                }
                None => dst.fill(0),
            }
        }
        if st.write[PLANE_GLYPHS] {
            st.glyphs.fill(0);
        }
        if st.write[PLANE_CANOPY] {
            st.canopy.fill(0);
        }
        if st.write[PLANE_GLOW] {
            st.glow.fill(0);
        }
        *st.styles_key = 1;
    });
    assert!(ok, "no staging buffer free");
}

/// Record a frame and submit it, without waiting.
fn submit(gpu: &Gpu, r: &mut VoxelRenderer) -> wgpu::SubmissionIndex {
    let mut encoder = gpu.encoder("upload ring indep frame");
    r.record(gpu, &mut encoder, None).expect("a frame recorded");
    gpu.queue.submit([encoder.finish()])
}

/// The oldest frame in flight has run.
fn retire(gpu: &Gpu, r: &mut VoxelRenderer, s: wgpu::SubmissionIndex) {
    gpu.wait(Some(s), Duration::from_secs(30)).expect("the frame ran");
    r.retire_frame();
}

/// Record a frame and drop it unsubmitted.
fn drop_frame(gpu: &Gpu, r: &mut VoxelRenderer) {
    let mut encoder = gpu.encoder("upload ring indep dropped frame");
    r.record(gpu, &mut encoder, None).expect("a frame recorded");
    drop(encoder);
    r.discard_frame();
}

/// 196 x 60 x 300: no axis a multiple of 8; the whole volume (18 MB of copy rows) is more than
/// a ring slot.
fn medium() -> VoxelParams {
    flat(196, 60, 300)
}

/// **Each submitted frame shows exactly the pack it carried; a pack staged while a frame is in
/// flight reaches only the next frame; a full upload is whole in its one frame.** Two frames in
/// flight share the one staging store: a full pack's frame in flight while bricks are packed
/// behind it, a brick frame in flight while a whole volume is packed behind it, and a full
/// frame in flight while another full pack waits (its retirement must not give the waiting
/// pack's room back). Rejects: a frame reading the store after a newer pack wrote it (the older
/// frame shows the newer bricks or a mix), a full upload split over frames (the first frame not
/// whole), writes past the slot dropped, a retiring frame freeing the waiting pack's whole
/// volume, and edge or seam bricks off by a row or slab.
#[test]
fn each_frame_shows_its_own_pack_while_newer_packs_wait_in_the_one_store() {
    let Some(gpu) = gpu() else { return };
    let p = medium();
    let mut r = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).expect("a renderer");
    assert!(
        upload::texture_bytes(extent((p.width, p.height, p.depth)), 4) > r.upload_slot_bytes(),
        "the test world's volume must be more than a slot ({} bytes)",
        r.upload_slot_bytes()
    );
    let edges = edge_bricks(&p);

    // A full pack's frame in flight; bricks packed behind it.
    let v1 = volume(&p, 1);
    stage(&mut r, &v1, Pack::Whole, None);
    let spills = r.upload_spills();
    let s = submit(&gpu, &mut r);
    assert!(r.upload_spills().buffers > spills.buffers, "the first frame went past its slot");
    let mut m = v1.clone();
    change_bricks(&p, &mut m, &edges, 2);
    stage(&mut r, &m, Pack::Bricks(&edges), None);
    retire(&gpu, &mut r, s);
    assert_volume(&gpu, &r, &v1, "a full frame, whole in its one frame, with bricks packed behind it");
    let s = submit(&gpu, &mut r);
    retire(&gpu, &mut r, s);
    assert_volume(&gpu, &r, &m, "the edge and seam bricks' frame after it");

    // A brick frame in flight; a whole volume packed behind it.
    let (bw, bh, _) = brick_dims(p.width, p.height, p.depth);
    let inner = [bw + 3, bw * bh * 4 + 5, bw * bh * 9 + bw * 2 + 1];
    change_bricks(&p, &mut m, &inner, 3);
    stage(&mut r, &m, Pack::Bricks(&inner), None);
    let s = submit(&gpu, &mut r);
    let v2 = volume(&p, 4);
    stage(&mut r, &v2, Pack::Whole, None);
    retire(&gpu, &mut r, s);
    assert_volume(&gpu, &r, &m, "a brick frame with a whole volume packed behind it");
    let s = submit(&gpu, &mut r);
    retire(&gpu, &mut r, s);
    assert_volume(&gpu, &r, &v2, "the whole volume's frame after it");

    // A full frame in flight; another full pack waiting when it retires.
    let v3 = volume(&p, 5);
    stage(&mut r, &v3, Pack::Whole, None);
    let s = submit(&gpu, &mut r);
    let v4 = volume(&p, 6);
    stage(&mut r, &v4, Pack::Whole, None);
    retire(&gpu, &mut r, s);
    assert_volume(&gpu, &r, &v3, "a full frame with another full pack waiting");
    let s = submit(&gpu, &mut r);
    retire(&gpu, &mut r, s);
    assert_volume(&gpu, &r, &v4, "the waiting full pack's frame after the first retired");

    // Bricks after the full packs: the store went back to bricks and they land in place.
    let mut m = v4;
    change_bricks(&p, &mut m, &edges, 7);
    stage(&mut r, &m, Pack::Bricks(&edges), None);
    let s = submit(&gpu, &mut r);
    retire(&gpu, &mut r, s);
    assert_volume(&gpu, &r, &m, "edge bricks after full packs");
    r.destroy(&gpu);
}

/// A small lit world (37 x 13 x 22; 30 bricks, the far ones partial) with its first frame
/// drawn: volume `v`, roof and sky `planes`.
fn lit_rig(gpu: &Gpu) -> (VoxelRenderer, Headless, Vec<VoxelTexel>, Planes) {
    let p = lit(37, 13, 22);
    let mut r = VoxelRenderer::new(gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("a renderer");
    r.force_look_for_test(crate::weather::noon(&p));
    let mut target = Headless::new(gpu, &r).expect("a headless target");
    let n = p.voxel_count();
    let v = volume(&p, 1);
    let planes = Planes {
        roof: (0..n).map(|i| (i * 7 % 13) as u8).collect(),
        sky: (0..n).map(|i| (i * 29 % 256) as u8).collect(),
        keys: (1, 1),
    };
    stage(&mut r, &v, Pack::Whole, Some(&planes));
    target.draw(gpu, &mut r, ()).expect("the first frame");
    assert_planes(gpu, &r, &v, &planes, "the first frame");
    (r, target, v, planes)
}

/// The world images equal the newest pack: voxels, roof (image 1) and sky (image 6).
fn assert_planes(gpu: &Gpu, r: &VoxelRenderer, v: &[VoxelTexel], pl: &Planes, what: &str) {
    assert_volume(gpu, r, v, what);
    assert_image(gpu, r, 1, &pl.roof, &format!("{what} (roof)"));
    assert_image(gpu, r, 6, &pl.sky, &format!("{what} (sky)"));
}

/// `planes` with the roof (or the sky) moved to a new key: bytes at both ends of a row at the
/// x seam and the far corner, noted to the renderer with their boxes when `noted`.
fn change_plane(r: &mut VoxelRenderer, pl: &mut Planes, sky: bool, noted: bool, by: u8) {
    let p = r.params();
    let at = |x: u32, y: u32, z: u32| VoxelStaging::index(p.width, p.height, x, y, z);
    let (plane, bytes, key) = if sky {
        (PLANE_SKY, &mut pl.sky, &mut pl.keys.1)
    } else {
        (PLANE_ROOF, &mut pl.roof, &mut pl.keys.0)
    };
    let old = bytes.clone();
    for i in [at(0, 3, 5), at(p.width - 1, 3, 5), at(p.width - 1, p.height - 1, p.depth - 1)] {
        bytes[i] = bytes[i].wrapping_add(by);
    }
    if noted {
        r.note_plane_change(plane, *key, *key + 1, PlaneBox::diff(p.width, p.height, &old, bytes));
    }
    *key += 1;
}

/// **A frame recorded and dropped leaves nothing missing**: its bricks, its noted roof boxes and
/// its whole (unnoted) sky all reach the next submitted frame, which has no new pack of its own.
/// Rejects: a dropped frame's planes taken as uploaded (the images keep the older roof or sky),
/// its bricks never owed again, and its edge or seam bricks off by a row.
#[test]
fn a_dropped_frame_leaves_nothing_missing_from_the_next() {
    let Some(gpu) = gpu() else { return };
    let (mut r, mut target, mut v, mut pl) = lit_rig(&gpu);
    let p = r.params();
    let bricks = edge_bricks(&p);
    change_bricks(&p, &mut v, &bricks, 2);
    change_plane(&mut r, &mut pl, false, true, 40);
    change_plane(&mut r, &mut pl, true, false, 90);
    stage(&mut r, &v, Pack::Bricks(&bricks), Some(&pl));
    drop_frame(&gpu, &mut r);
    target.draw(&gpu, &mut r, ()).expect("the frame after the dropped one");
    assert_planes(&gpu, &r, &v, &pl, "the frame after a dropped frame");
    target.destroy(&gpu);
    r.destroy(&gpu);
}

/// **A frame dropped after a newer pack was staged still leaves nothing missing**: the next
/// submitted frame shows the newest pack, including the bricks only the dropped frame carried
/// (requirement 3: "the next submitted frame still shows the newest pack, including ... bricks
/// the dropped frame carried"). Sequence: bricks A and a roof change packed and recorded; bricks
/// B and a sky change packed behind it; the recorded frame dropped; one frame submitted.
#[test]
fn a_frame_dropped_after_a_newer_pack_leaves_nothing_missing_from_the_next() {
    let Some(gpu) = gpu() else { return };
    let (mut r, mut target, mut v, mut pl) = lit_rig(&gpu);
    let p = r.params();
    let (bw, bh, _) = brick_dims(p.width, p.height, p.depth);
    let a = [0, bw - 1];
    let b = [bw * bh + 2];
    change_bricks(&p, &mut v, &a, 3);
    change_plane(&mut r, &mut pl, false, true, 17);
    stage(&mut r, &v, Pack::Bricks(&a), Some(&pl));
    let mut encoder = gpu.encoder("upload ring indep frame to drop");
    r.record(&gpu, &mut encoder, None).expect("a frame recorded");
    change_bricks(&p, &mut v, &b, 4);
    change_plane(&mut r, &mut pl, true, true, 23);
    stage(&mut r, &v, Pack::Bricks(&b), Some(&pl));
    drop(encoder);
    r.discard_frame();
    target.draw(&gpu, &mut r, ()).expect("the frame after the dropped one");
    assert_planes(&gpu, &r, &v, &pl, "the frame after a frame dropped behind a newer pack");
    target.destroy(&gpu);
    r.destroy(&gpu);
}

/// **The ring is sized for a frame's share, not the world**: at a 512 x 128 x 512 world both
/// slots together map less than half of the voxel volume's own upload bytes (a ring sized for a
/// whole-world upload maps at least the volume per slot). Not a pinned size: any frame share
/// well under the world passes.
#[test]
fn the_ring_at_512_maps_a_small_share_of_the_world() {
    let Some(gpu) = gpu() else { return };
    let p = flat(512, 128, 512);
    let mut r = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).expect("a renderer");
    let volume = upload::texture_bytes(extent((p.width, p.height, p.depth)), 4);
    let mapped = r.mapped_upload_bytes();
    assert!(mapped > 0, "the ring maps something");
    assert!(
        mapped * 2 < volume,
        "the ring maps {mapped} bytes in all, the volume alone is {volume}: not a frame's share"
    );
    r.destroy(&gpu);
}

/// **One-shot buffers go once their frame has run**: after warm-up, three more full packs (each
/// past its slot) leave the device's live buffer count and buffer memory where they were.
/// Counts with wgpu's `counters` feature (`--features counters`); without it this skips.
#[test]
fn full_uploads_leave_no_buffers_behind() {
    let Some(gpu) = gpu() else { return };
    let live = |gpu: &Gpu| {
        let c = gpu.device.get_internal_counters().hal;
        (c.buffers.read(), c.buffer_memory.read())
    };
    if live(&gpu).0 == 0 {
        eprintln!("skipped: wgpu counts nothing without the `counters` feature");
        return;
    }
    let p = medium();
    let mut r = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).expect("a renderer");
    let mut target = Headless::new(&gpu, &r).expect("a headless target");
    let mut frame = |r: &mut VoxelRenderer, seed: u8| {
        let v = volume(&p, seed);
        stage(r, &v, Pack::Whole, None);
        target.draw(&gpu, r, ()).expect("a full frame");
    };
    frame(&mut r, 1);
    frame(&mut r, 2);
    gpu.poll_now().expect("poll");
    let (before, spills) = (live(&gpu), r.upload_spills());
    for seed in 3..6 {
        frame(&mut r, seed);
    }
    gpu.poll_now().expect("poll");
    assert!(r.upload_spills().buffers >= spills.buffers + 3, "each full frame went past its slot");
    let after = live(&gpu);
    assert_eq!(
        after, before,
        "live (buffers, buffer bytes) after three more full frames, against before; spilled {:?} -> {:?}",
        spills,
        r.upload_spills()
    );
    target.destroy(&gpu);
    r.destroy(&gpu);
}
