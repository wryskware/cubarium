//! UPLOAD-RING on the renderer: one staging store for both ring buffers, a ring slot sized for
//! a usual frame. Contract: after every frame the voxel image holds the newest pack's volume,
//! texel for texel — after a first frame larger than the slot, after a whole pack that
//! overwrote a waiting brick pack, after brick packs, after a frame displaced before it ran,
//! and on a second renderer of another size (a resize). A whole volume's room in the store
//! goes back once nothing can record it again. Oracle: the volumes the test packed, against
//! the image read back. Skips where no GPU device opens.
#![forbid(unsafe_code)]

use super::*;
use crate::target::Headless;
use std::time::Duration;

fn params(width: u32, height: u32, depth: u32) -> VoxelParams {
    VoxelParams { width, height, depth, raster_w: 512, raster_h: 240, ..crate::voxel::tests::params() }
}

/// The voxel image read back, texture order.
fn read_volume(gpu: &Gpu, r: &VoxelRenderer) -> Vec<VoxelTexel> {
    let t = &r.world[0].texture;
    let (w, h, d) = (t.width(), t.height(), t.depth_or_array_layers());
    let pitch = (w * 4).next_multiple_of(256);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("upload ring test read-back"),
        size: u64::from(pitch * h * d),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("upload ring test read-back");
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
    let mut out = Vec::with_capacity((w * h * d) as usize);
    for row in mapped.chunks(pitch as usize) {
        out.extend(row[..(w * 4) as usize].chunks_exact(4).map(|t| VoxelTexel([t[0], t[1], t[2], t[3]])));
    }
    drop(mapped);
    buffer.unmap();
    out
}

/// A volume that differs from every other `seed`'s in every texel.
fn volume(p: &VoxelParams, seed: u8) -> Vec<VoxelTexel> {
    (0..p.voxel_count()).map(|i| VoxelTexel([seed, (i % 251) as u8, (i / 251 % 241) as u8, (i % 7) as u8])).collect()
}

/// Stage `master`: the whole volume when `whole`, else the bricks `changed` lists marked.
fn stage(r: &mut VoxelRenderer, master: &[VoxelTexel], whole: bool, changed: &[u32]) {
    let p = r.params();
    let ok = r.stage([1; SLOW_PLANES], |st| {
        if whole {
            st.owed.mark_full();
        }
        for &b in changed {
            st.owed.mark(b);
        }
        write_upload(master, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        if st.write[PLANE_ROOF] {
            st.roof.fill(0);
        }
        if st.write[PLANE_GLYPHS] {
            st.glyphs.fill(0);
        }
        if st.write[PLANE_SKY] {
            st.sky.fill(255);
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

/// `master` with every texel of bricks `bricks` changed to `seed`'s.
fn change_bricks(p: &VoxelParams, master: &mut [VoxelTexel], bricks: &[u32], seed: u8) {
    let (bw, bh, _) = brick_dims(p.width, p.height, p.depth);
    for &b in bricks {
        let (x0, y0, z0) = ((b % bw) * BRICK, (b / bw % bh) * BRICK, (b / (bw * bh)) * BRICK);
        for z in z0..(z0 + BRICK).min(p.depth) {
            for y in y0..(y0 + BRICK).min(p.height) {
                for x in x0..(x0 + BRICK).min(p.width) {
                    master[VoxelStaging::index(p.width, p.height, x, y, z)].0[0] = seed;
                }
            }
        }
    }
}

fn assert_volume(gpu: &Gpu, r: &VoxelRenderer, want: &[VoxelTexel], what: &str) {
    let got = read_volume(gpu, r);
    let off = got.iter().zip(want).filter(|(a, b)| a != b).count();
    assert_eq!(off, 0, "{what}: {off} texels of the voxel image differ from the pack");
}

#[test]
fn a_gpu_world_keeps_upload_room_only_for_the_remaining_pack() {
    let Ok(gpu) = Gpu::open() else { return };
    let p = VoxelParams { lit: true, ..params(96, 48, 80) };
    let mut r = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).unwrap();
    let packed = r.upload_slot_bytes();
    let storage = super::super::world_feed::roof_storage_ok(&gpu);
    r.take_feed_planes(&gpu, storage, storage).unwrap();
    r.take_feed_life(&gpu).unwrap();
    let plants = crate::plants::MAX_PLANT_CELLS * 16 + crate::plants::MAX_PLANTS * 4;
    assert!(r.upload_slot_bytes() + (plants as u64) < packed, "both the plant and volume shares went away");
    // The store still carries a full pack on load. Its feed-owned planes
    // stay off the upload path, even on the first frame.
    r.set_upload_only(true);
    stage(&mut r, &volume(&p, 1), true, &[]);
    let mut encoder = gpu.encoder("feed pack after transfer");
    r.record(&gpu, &mut encoder, None).unwrap();
    drop(encoder);
    r.discard_frame();
    assert_eq!(r.upload_spills().buffers, 0);
}

#[test]
fn the_voxel_image_holds_the_newest_pack_through_spills_overwrites_discards_and_a_resize() {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return;
        }
    };
    // 192 x 64 x 448: its whole volume (21 MiB of copy rows) is more than a slot (about
    // 14 MiB here, most of it the fixed figure and plant geometry room).
    let p = params(192, 64, 448);
    let mut r = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).expect("a renderer");
    let mut target = Headless::new(&gpu, &r).expect("a headless target");
    let whole_bytes = upload::texture_bytes(extent((p.width, p.height, p.depth)), 4);
    assert!(
        whole_bytes > r.upload_slot_bytes(),
        "the test world must outgrow a slot ({whole_bytes} bytes, a slot {})",
        r.upload_slot_bytes()
    );
    let n = p.voxel_count();
    let bricks = brick_dims(p.width, p.height, p.depth);
    let last = bricks.0 * bricks.1 * bricks.2 - 1;

    // A first frame many times its slot goes up whole, in that one frame.
    let mut master = volume(&p, 1);
    stage(&mut r, &master, true, &[]);
    target.draw(&gpu, &mut r, ()).expect("the first frame");
    assert!(r.upload_spills().buffers > 0, "the first frame went past its slot");
    assert_volume(&gpu, &r, &master, "the first frame");
    assert_eq!(r.staging.voxels.capacity(), 0, "the whole volume's room went back once its frame ran");

    // Bricks waiting, then a whole pack over them before any frame: the whole one goes up.
    let changed = [0, 1, last];
    change_bricks(&p, &mut master, &changed, 2);
    stage(&mut r, &master, false, &changed);
    master = volume(&p, 3);
    stage(&mut r, &master, true, &[]);
    target.draw(&gpu, &mut r, ()).expect("the whole pack over the bricks");
    assert_volume(&gpu, &r, &master, "a whole pack over waiting bricks");

    // Brick packs: only their bricks, from a store no bigger than they are.
    let spills = r.upload_spills();
    let changed = [5, bricks.0, last - 1, last];
    change_bricks(&p, &mut master, &changed, 4);
    stage(&mut r, &master, false, &changed);
    assert_eq!(r.staging.voxels.len(), changed.len() * BRICK_TEXELS, "the store holds the four bricks");
    assert!(r.staging.voxels.capacity() < n, "a brick pack keeps no whole volume's room");
    target.draw(&gpu, &mut r, ()).expect("a brick frame");
    assert_eq!(r.upload_spills(), spills, "four bricks fit the slot");
    assert_volume(&gpu, &r, &master, "a brick frame");

    // A whole pack's frame displaced before it ran: the next frame carries it again.
    let before = master.clone();
    master = volume(&p, 5);
    stage(&mut r, &master, true, &[]);
    let mut encoder = gpu.encoder("a frame that never runs");
    r.record(&gpu, &mut encoder, None).expect("recorded");
    drop(encoder);
    r.discard_frame();
    assert_volume(&gpu, &r, &before, "a displaced frame changes nothing");
    target.draw(&gpu, &mut r, ()).expect("the frame after the displaced one");
    assert_volume(&gpu, &r, &master, "the frame after a displaced whole pack");

    // A brick pack displaced: its bricks go up with the next pack.
    let changed = [7, 9];
    change_bricks(&p, &mut master, &changed, 6);
    stage(&mut r, &master, false, &changed);
    let mut encoder = gpu.encoder("a brick frame that never runs");
    r.record(&gpu, &mut encoder, None).expect("recorded");
    drop(encoder);
    r.discard_frame();
    let more = [11];
    change_bricks(&p, &mut master, &more, 7);
    stage(&mut r, &master, false, &more);
    target.draw(&gpu, &mut r, ()).expect("the pack after a displaced brick frame");
    assert_volume(&gpu, &r, &master, "a pack after a displaced brick frame");
    target.destroy(&gpu);
    r.destroy(&gpu);

    // A resize: another renderer, another world size, its first frame whole.
    let q = params(200, 72, 216);
    let mut r = VoxelRenderer::new(&gpu, q, &VoxelTextures::empty(q.s, q.rise)).expect("a renderer");
    let mut target = Headless::new(&gpu, &r).expect("a headless target");
    let master = volume(&q, 8);
    stage(&mut r, &master, true, &[]);
    target.draw(&gpu, &mut r, ()).expect("the resized first frame");
    assert_volume(&gpu, &r, &master, "the resized world's first frame");
    target.destroy(&gpu);
    r.destroy(&gpu);
}
