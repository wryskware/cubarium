//! SKY-PLANES-TESTS: the box uploads on a real device (`VoxelRenderer::record`'s
//! `texture_rows` per box of the roof and the sky).
//!
//! Contract: after every frame, the roof and sky images the walk and the core read hold the
//! latest planes, byte for byte, whether a frame carried boxes or a whole plane; a frame that
//! carries boxes uploads no more than a plane's worth. Oracle: the planes as the test wrote
//! them, against the images read back. Tiny world (19 x 9 x 6: rows of 19 bytes, no multiple of
//! 4 or of the 256-byte copy pitch). Skips where no GPU device opens.
#![forbid(unsafe_code)]

use super::*;
use crate::target::Headless;

const W: u32 = 19;
const H: u32 = 9;
const D: u32 = 6;
const N: usize = (W * H * D) as usize;
/// The world planes' indices in `VoxelRenderer::world` (`record`'s plane table).
const ROOF_IMAGE: usize = 1;
const SKY_IMAGE: usize = 6;

fn params() -> VoxelParams {
    VoxelParams {
        width: W,
        height: H,
        depth: D,
        base: 100,
        raster_w: W * 4,
        raster_h: 128,
        lit: true,
        haze: 0.0,
        plants: None,
        effects: crate::sunvis::Effects { shadows: false, reflections: false, glow: false, ao: false, ..Default::default() },
        ..crate::voxel::tests::params()
    }
}

fn at(x: u32, y: u32, z: u32) -> usize {
    ((z * H + y) * W + x) as usize
}

/// A one-byte-a-texel 3D image read back whole, in plane order.
fn read_plane(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<u8> {
    let pitch = W.next_multiple_of(256);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("sky planes test read-back"),
        size: u64::from(pitch * H * D),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("sky planes test read-back");
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pitch), rows_per_image: Some(H) },
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: D },
    );
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.device
        .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(std::time::Duration::from_secs(20)) })
        .expect("the read-back finished");
    let mapped = slice.get_mapped_range().expect("mapped");
    let mut out = Vec::with_capacity(N);
    for row in mapped.chunks(pitch as usize) {
        out.extend_from_slice(&row[..W as usize]);
    }
    drop(mapped);
    buffer.unmap();
    out
}

struct Rig {
    gpu: Gpu,
    r: VoxelRenderer,
    target: Headless,
    roof: Vec<u8>,
    sky: Vec<u8>,
    keys: (u64, u64),
    first: bool,
}

impl Rig {
    /// Stage the current planes under the current keys (only the boxes the renderer hands out,
    /// or whole where it hands out none), draw a frame, and return the bytes it uploaded.
    fn frame(&mut self, what: &str) -> u64 {
        let mut keys = [1; SLOW_PLANES];
        keys[PLANE_ROOF] = self.keys.0;
        keys[PLANE_SKY] = self.keys.1;
        let p = self.r.params();
        let first = std::mem::take(&mut self.first);
        let (roof, sky) = (&self.roof, &self.sky);
        let ok = self.r.stage(keys, |st| {
            if first {
                st.owed.mark_full();
                let cells = vec![VoxelTexel::pack(2, 0, 0.0, true, 0.0, 0); p.voxel_count()];
                write_upload(&cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
            }
            for (plane, dst, src) in [(PLANE_ROOF, st.roof, roof), (PLANE_SKY, st.sky, sky)] {
                if !st.write[plane] {
                    continue;
                }
                match &st.regions[plane] {
                    Some(boxes) => boxes.iter().for_each(|b| b.copy(W, H, dst, src)),
                    None => dst.copy_from_slice(src),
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
        assert!(ok, "{what}: no staging buffer free");
        let before = self.r.upload_totals().0;
        self.target.draw(&self.gpu, &mut self.r, ()).expect("a walk frame");
        let sent = self.r.upload_totals().0 - before;
        let (roof_img, sky_img) = (read_plane(&self.gpu, &self.r.world[ROOF_IMAGE].texture), read_plane(&self.gpu, &self.r.world[SKY_IMAGE].texture));
        for (name, img, want) in [("roof", &roof_img, &self.roof), ("sky", &sky_img, &self.sky)] {
            let off: Vec<usize> = (0..N).filter(|&i| img[i] != want[i]).collect();
            if let Some(&i) = off.first() {
                let (x, y, z) = (i as u32 % W, i as u32 / W % H, i as u32 / (W * H));
                panic!("{what}: the {name} image differs from the plane at {} bytes, first ({x}, {y}, {z}): {} != {}", off.len(), img[i], want[i]);
            }
        }
        sent
    }

    /// Plane `sky` (or the roof) moves to `new` under the next key, noted with its diff or not.
    fn change(&mut self, sky: bool, new: Vec<u8>, noted: bool) {
        let (plane, old, key) = if sky {
            (PLANE_SKY, &mut self.sky, &mut self.keys.1)
        } else {
            (PLANE_ROOF, &mut self.roof, &mut self.keys.0)
        };
        if noted {
            let boxes = PlaneBox::diff(W, H, old, &new);
            self.r.note_plane_change(plane, *key, *key + 1, boxes);
        }
        *key += 1;
        *old = new;
    }
}

/// **After every frame, the roof and sky images are the latest planes, whether the frame carried
/// boxes or whole planes; a boxed frame uploads less than one plane.** Two staging buffers
/// alternate under the frames, so the boxes are packed into a buffer two changes behind and
/// uploaded to images one behind. Changes: one byte at the far corner and one at the first cell;
/// the top row of the last slab and both ends of a row at the ring's seam (x 0 and x 18); roof
/// columns at both x ends and both z edges; a whole-plane change (noted: its box is the plane);
/// a skipped version (unnoted, every byte new: it uploads whole); and one noted change after it.
/// Rejects a box uploaded at the wrong offset or pitch, its last row or slab dropped, and a box
/// path that never runs (the boxed frames' byte counts). Which history goes whole is the CPU
/// tests' (`crate::voxel::sky_planes_tests`).
#[test]
fn box_uploads_leave_the_roof_and_sky_images_equal_to_the_latest_planes() {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return;
        }
    };
    let p = params();
    let mut r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("a renderer");
    r.force_look_for_test(crate::weather::noon(&p));
    let target = Headless::new(&gpu, &r).expect("a headless target");
    let roof: Vec<u8> = (0..N).map(|i| (i * 7 % 13) as u8).collect();
    let sky: Vec<u8> = (0..N).map(|i| (i * 29 % 256) as u8).collect();
    let mut rig = Rig { gpu, r, target, roof, sky, keys: (1, 1), first: true };
    rig.frame("the first frame");
    rig.frame("the second buffer's first pack");

    let mut s = rig.sky.clone();
    s[at(W - 1, H - 1, D - 1)] ^= 0xFF;
    s[at(0, 0, 0)] ^= 0xFF;
    rig.change(true, s, true);
    let sent = rig.frame("two corner bytes");
    assert!(sent < N as u64, "two corner bytes uploaded {sent} bytes, a plane is {N}");

    let mut s = rig.sky.clone();
    for x in 0..W {
        s[at(x, H - 1, D - 1)] = s[at(x, H - 1, D - 1)].wrapping_add(3);
    }
    s[at(0, 4, 2)] ^= 0x11;
    s[at(W - 1, 4, 2)] ^= 0x22;
    rig.change(true, s, true);
    let sent = rig.frame("the top row and the seam's ends");
    assert!(sent < N as u64, "the top row and two seam bytes uploaded {sent} bytes, a plane is {N}");

    let mut f = rig.roof.clone();
    for (x, z) in [(0, 0), (W - 1, 0), (0, D - 1), (W - 1, D - 1)] {
        for y in 0..H {
            f[at(x, y, z)] = f[at(x, y, z)].wrapping_add(40);
        }
    }
    rig.change(false, f, true);
    let sent = rig.frame("roof columns at the corners");
    assert!(sent < N as u64, "four roof columns uploaded {sent} bytes, a plane is {N}");

    let s: Vec<u8> = rig.sky.iter().map(|v| v.wrapping_add(1)).collect();
    rig.change(true, s, true);
    rig.frame("a whole-plane change");

    let s: Vec<u8> = (0..N).map(|i| (i * 53 % 251) as u8).collect();
    rig.change(true, s, false);
    let sent = rig.frame("a skipped version");
    assert!(sent >= N as u64, "a skipped version uploaded {sent} bytes, less than the plane's {N}");
    rig.frame("the other buffer after the skip");

    let mut s = rig.sky.clone();
    s[at(9, 4, 3)] ^= 0x5A;
    rig.change(true, s, true);
    rig.frame("a change after the skip");
    rig.frame("the other buffer after it");
    rig.target.destroy(&rig.gpu);
    rig.r.destroy(&rig.gpu);
}
