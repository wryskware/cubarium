//! UPLOAD-RING-TESTS (independent): a frame's writes, however far past its ring slot, land on
//! the GPU exactly, in write order.
//!
//! Contract (UPLOAD-RING brief, requirement 1): whatever a frame uploads lands — every write, in
//! the order written (a later write over the same texels or bytes wins), nothing dropped,
//! truncated or reordered — whether it fits the slot or goes on in one-shot buffers. Oracle: a
//! CPU model that applies the same writes in the same order to zeroed copies of the targets,
//! compared byte for byte with the targets read back. The writes are a fixed-seed mix (replay:
//! the seed and frame are in every failure message) of buffer words, 3D boxes of one-byte
//! texels (rows of odd length, so no row is a multiple of 4 or of the 256-byte copy pitch) and
//! tight bricks (partial at all three far edges), overlapping each other, in a 512-byte slot:
//! almost all of every frame is past the slot. Two one-shot sizings: buffers as small as the
//! write under way allows (many per frame, writes straddling their ends) and the default (one
//! large buffer, every piece at its own offset in it). Skips where no GPU device opens.
#![forbid(unsafe_code)]

use super::*;
use std::time::Duration;

/// The R8 image: 45 x 7 x 13.
const IW: u32 = 45;
const IH: u32 = 7;
const ID: u32 = 13;
/// The brick image: 21 x 13 x 10 of 4-byte texels, bricks 3 x 2 x 2, the last partial in x
/// (16..21), y (8..13) and z (8..10).
const BW: u32 = 21;
const BH: u32 = 13;
const BD: u32 = 10;
const EDGE: u32 = 8;
/// The target buffer's bytes.
const BUF: usize = 4096;

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n.max(1))) as u32
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn texture(gpu: &Gpu, size: (u32, u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("upload ring indep image"),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: size.2 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn read_mapped(gpu: &Gpu, encoder: wgpu::CommandEncoder, buffer: &wgpu::Buffer) -> Vec<u8> {
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.device
        .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(Duration::from_secs(20)) })
        .expect("the read-back finished");
    let out = slice.get_mapped_range().expect("mapped").to_vec();
    buffer.unmap();
    out
}

/// A 3D image read back whole, rows packed.
fn read_image(gpu: &Gpu, t: &wgpu::Texture, texel: u32) -> Vec<u8> {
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
    let out = read_mapped(gpu, encoder, &buffer);
    out.chunks(pitch as usize).flat_map(|row| row[..(w * texel) as usize].to_vec()).collect()
}

fn read_buffer(gpu: &Gpu, b: &wgpu::Buffer) -> Vec<u8> {
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("upload ring indep read-back"),
        size: b.size(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("upload ring indep read-back");
    encoder.copy_buffer_to_buffer(b, 0, &buffer, 0, b.size());
    read_mapped(gpu, encoder, &buffer)
}

fn first_off(got: &[u8], want: &[u8]) -> Option<(usize, usize)> {
    let off: Vec<usize> = (0..want.len()).filter(|&i| got[i] != want[i]).collect();
    off.first().map(|&i| (off.len(), i))
}

/// The CPU model of the three targets.
struct Model {
    buf: Vec<u8>,
    image: Vec<u8>,
    bricks: Vec<u8>,
}

/// **Every write of a frame far past its slot lands, the later one winning where two overlap.**
/// Rejects: writes past the slot dropped or cut short (a piece or a texture's last rows or layers
/// missing), pieces of different writes sharing bytes of one one-shot buffer (a one-shot buffer
/// reused or written over before the GPU copied from it), pieces copied out of order, a partial
/// edge brick off by a row or slab, and a next frame that cannot take its slot again.
#[test]
fn every_write_of_a_frame_far_past_its_slot_lands_in_write_order() {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return;
        }
    };
    let target = buffer(&gpu, "upload ring indep buffer", BUF as u64, wgpu::BufferUsages::COPY_SRC);
    let image = texture(&gpu, (IW, IH, ID), wgpu::TextureFormat::R8Uint);
    let bimage = texture(&gpu, (BW, BH, BD), wgpu::TextureFormat::Rgba8Uint);
    // wgpu zero-initialises both.
    let mut m = Model {
        buf: vec![0; BUF],
        image: vec![0; (IW * IH * ID) as usize],
        bricks: vec![0; (BW * BH * BD * 4) as usize],
    };
    let (bw, bh) = (BW.div_ceil(EDGE), BH.div_ceil(EDGE));
    let nbricks = bw * bh * BD.div_ceil(EDGE);
    let slot_texels = (EDGE * EDGE * EDGE) as usize;

    // (one-shot minimum, seed): as small as a write allows, then the default.
    for (spill_min, seed) in [(Some(256u64), 0x5EED_0001u64), (None, 0x5EED_0002)] {
        let mut ring = UploadRing::new(&gpu, 512, 2);
        if let Some(s) = spill_min {
            ring.spill_min = s;
        }
        let mut rng = Lcg(seed);
        let spilled_before = ring.spilled();
        for frame in 0..3usize {
            let what = format!("seed {seed:#x} frame {frame}");
            let mut encoder = gpu.encoder("upload ring indep frame");
            let mut up = ring.begin(&gpu, frame % 2).expect("a free slot");
            for _ in 0..14 {
                match rng.below(3) {
                    0 => {
                        let len = 4 * (1 + rng.below(512) as usize);
                        let off = 4 * rng.below(((BUF - len) / 4 + 1) as u32) as usize;
                        let data = rng.bytes(len);
                        up.bytes(&mut encoder, &target, off as u64, &data).expect("a buffer write");
                        m.buf[off..off + len].copy_from_slice(&data);
                    }
                    1 => {
                        let (ox, oy, oz) = (rng.below(IW), rng.below(IH), rng.below(ID));
                        let (sx, sy, sz) = (1 + rng.below(IW - ox), 1 + rng.below(IH - oy), 1 + rng.below(ID - oz));
                        let data = rng.bytes((sx * sy * sz) as usize);
                        up.texture(
                            &mut encoder,
                            &image,
                            wgpu::Origin3d { x: ox, y: oy, z: oz },
                            wgpu::Extent3d { width: sx, height: sy, depth_or_array_layers: sz },
                            1,
                            &data,
                        )
                        .expect("a box write");
                        for z in 0..sz {
                            for y in 0..sy {
                                for x in 0..sx {
                                    m.image[(((oz + z) * IH + oy + y) * IW + ox + x) as usize] =
                                        data[((z * sy + y) * sx + x) as usize];
                                }
                            }
                        }
                    }
                    _ => {
                        // Distinct bricks in a shuffled order.
                        let mut ids: Vec<u32> = (0..nbricks).collect();
                        for i in (1..ids.len()).rev() {
                            ids.swap(i, rng.below(i as u32 + 1) as usize);
                        }
                        ids.truncate(1 + rng.below(nbricks) as usize);
                        let src = rng.bytes(ids.len() * slot_texels * 4);
                        let boxes: Vec<_> = ids
                            .iter()
                            .map(|&b| {
                                let (x0, y0, z0) = ((b % bw) * EDGE, (b / bw % bh) * EDGE, (b / (bw * bh)) * EDGE);
                                (
                                    wgpu::Origin3d { x: x0, y: y0, z: z0 },
                                    wgpu::Extent3d {
                                        width: (BW - x0).min(EDGE),
                                        height: (BH - y0).min(EDGE),
                                        depth_or_array_layers: (BD - z0).min(EDGE),
                                    },
                                )
                            })
                            .collect();
                        up.bricks(&mut encoder, &bimage, 4, EDGE, &boxes, &src).expect("a brick write");
                        for (k, (o, s)) in boxes.iter().enumerate() {
                            for dz in 0..s.depth_or_array_layers {
                                for dy in 0..s.height {
                                    for dx in 0..s.width {
                                        let from = (k * slot_texels + ((dz * EDGE + dy) * EDGE + dx) as usize) * 4;
                                        let to = ((((o.z + dz) * BH + o.y + dy) * BW + o.x + dx) * 4) as usize;
                                        m.bricks[to..to + 4].copy_from_slice(&src[from..from + 4]);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            up.finish(&mut encoder);
            let submission = gpu.queue.submit([encoder.finish()]);
            gpu.device
                .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(Duration::from_secs(20)) })
                .expect("the frame finished");
            ring.retire();

            if let Some((n, i)) = first_off(&read_buffer(&gpu, &target), &m.buf) {
                panic!("{what}: {n} buffer bytes differ from the writes in order, first at byte {i}");
            }
            if let Some((n, i)) = first_off(&read_image(&gpu, &image, 1), &m.image) {
                let (x, y, z) = (i as u32 % IW, i as u32 / IW % IH, i as u32 / (IW * IH));
                panic!("{what}: {n} image texels differ from the writes in order, first at ({x}, {y}, {z})");
            }
            if let Some((n, i)) = first_off(&read_image(&gpu, &bimage, 4), &m.bricks) {
                let t = i as u32 / 4;
                let (x, y, z) = (t % BW, t / BW % BH, t / (BW * BH));
                panic!("{what}: {n} brick image bytes differ from the writes in order, first at texel ({x}, {y}, {z})");
            }
        }
        // The path under test ran: these frames went far past a 512-byte slot.
        let s = ring.spilled();
        let floor = if spill_min.is_some() { 6 } else { 3 };
        assert!(
            s.buffers - spilled_before.buffers >= floor,
            "seed {seed:#x}: three frames of several KiB in a 512-byte slot took {} one-shot buffers",
            s.buffers - spilled_before.buffers
        );
    }
}
