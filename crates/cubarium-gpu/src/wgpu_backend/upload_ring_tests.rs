//! UPLOAD-RING: the ring's slots hold one usual frame; a frame that writes more goes on in
//! one-shot buffers, every write landing, later writes over earlier ones. Bricks share copy
//! rows. Oracle: the bytes the test wrote, against the images and buffers read back. The
//! device tests skip where no GPU device opens.
#![forbid(unsafe_code)]

use super::*;
use std::time::Duration;

fn device() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            None
        }
    }
}

fn texture(gpu: &Gpu, size: (u32, u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("upload ring test image"),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: size.2 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format,
        usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// A 3D image of `texel`-byte texels read back whole, rows packed.
fn read_image(gpu: &Gpu, t: &wgpu::Texture, texel: u32) -> Vec<u8> {
    let (w, h, d) = (t.width(), t.height(), t.depth_or_array_layers());
    let pitch = (w * texel).next_multiple_of(256);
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
    let out = read_mapped(gpu, encoder, &buffer);
    out.chunks(pitch as usize).flat_map(|row| row[..(w * texel) as usize].to_vec()).collect()
}

fn read_buffer(gpu: &Gpu, b: &wgpu::Buffer) -> Vec<u8> {
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("upload ring test read-back"),
        size: b.size(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("upload ring test read-back");
    encoder.copy_buffer_to_buffer(b, 0, &buffer, 0, b.size());
    read_mapped(gpu, encoder, &buffer)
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

fn submit(gpu: &Gpu, encoder: wgpu::CommandEncoder) {
    let submission = gpu.queue.submit([encoder.finish()]);
    gpu.device
        .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(Duration::from_secs(20)) })
        .expect("the frame finished");
}

/// The brick copy layout, worked by hand: 8-texel rows of 4-byte texels are 32 bytes, so 8
/// bricks share each 256-byte row and a group of 8 takes 8 rows x 8 slabs x 256 = 16 KiB.
#[test]
fn bricks_of_four_byte_texels_go_eight_to_a_row() {
    assert_eq!(brick_rows(8, 4), (8, 256));
    assert_eq!(brick_block(8, 4), 16384);
    assert_eq!(bricks_bytes(0, 8, 4), 0);
    assert_eq!(bricks_bytes(1, 8, 4), 16384);
    assert_eq!(bricks_bytes(8, 8, 4), 16384);
    assert_eq!(bricks_bytes(9, 8, 4), 32768);
    // A row that does not divide 256 gets a row of its own, padded to the copy pitch.
    assert_eq!(brick_rows(8, 3), (1, 256));
    assert_eq!(brick_rows(8, 64), (1, 512));
    assert_eq!(bricks_bytes(2, 8, 64), 2 * 512 * 64);
}

/// A frame that writes many times its slot: a whole image, then a box over part of it, then a
/// buffer, then a few words over part of that, each past the last one-shot buffer's end.
/// Every write lands and the later write wins where two overlap.
#[test]
fn a_frame_past_its_slot_lands_every_write_in_order() {
    let Some(gpu) = device() else { return };
    let mut ring = UploadRing::new(&gpu, 1024, 2);
    ring.spill_min = 256;
    // Rows of 37 bytes: neither a multiple of 4 nor of the 256-byte pitch.
    let (w, h, d) = (37u32, 11u32, 9u32);
    let image = texture(&gpu, (w, h, d), wgpu::TextureFormat::R8Uint);
    let target = buffer(&gpu, "upload ring test buffer", 8192, wgpu::BufferUsages::COPY_SRC);
    let whole: Vec<u8> = (0..w * h * d).map(|i| (i * 7 % 251) as u8).collect();
    let (bo, bs) = ((3u32, 2u32, 1u32), (5u32, 4u32, 3u32));
    let boxed = vec![0xEE; (bs.0 * bs.1 * bs.2) as usize];
    let words: Vec<u8> = (0..8192u32).map(|i| (i * 13 % 253) as u8).collect();
    let over = [0xA5u8; 16];

    let mut encoder = gpu.encoder("upload ring test frame");
    let mut up = ring.begin(&gpu, 0).expect("a slot");
    up.texture(&mut encoder, &image, wgpu::Origin3d::ZERO, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d }, 1, &whole)
        .expect("the whole image");
    up.texture(
        &mut encoder,
        &image,
        wgpu::Origin3d { x: bo.0, y: bo.1, z: bo.2 },
        wgpu::Extent3d { width: bs.0, height: bs.1, depth_or_array_layers: bs.2 },
        1,
        &boxed,
    )
    .expect("the box");
    up.bytes(&mut encoder, &target, 0, &words).expect("the buffer");
    up.bytes(&mut encoder, &target, 100, &over).expect("the words over it");
    assert!(up.spills() >= 2, "a frame of {} KiB in a 1 KiB slot took {} one-shot buffers", (whole.len() + words.len()) / 1024, up.spills());
    up.finish(&mut encoder);
    submit(&gpu, encoder);
    ring.retire();

    let mut want = whole.clone();
    for z in 0..bs.2 {
        for y in 0..bs.1 {
            for x in 0..bs.0 {
                want[(((bo.2 + z) * h + bo.1 + y) * w + bo.0 + x) as usize] = 0xEE;
            }
        }
    }
    let got = read_image(&gpu, &image, 1);
    let off: Vec<usize> = (0..want.len()).filter(|&i| got[i] != want[i]).collect();
    assert!(off.is_empty(), "{} image bytes differ, first at {:?}", off.len(), off.first());
    let mut want = words.clone();
    want[100..116].copy_from_slice(&over);
    assert_eq!(read_buffer(&gpu, &target), want, "the buffer is the words with the later 16 over them");
    assert!(ring.spilled().buffers >= 2 && ring.spilled().bytes >= (whole.len() + words.len()) as u64);

    // The slot is mapped again for the next frame, and a frame that fits takes no one-shot buffer.
    gpu.poll_now().expect("poll");
    let before = ring.spilled();
    let mut encoder = gpu.encoder("upload ring test small frame");
    let mut up = ring.begin(&gpu, 0).expect("the slot again");
    up.bytes(&mut encoder, &target, 0, &[1, 2, 3, 4]).expect("a word");
    up.finish(&mut encoder);
    submit(&gpu, encoder);
    assert_eq!(ring.spilled(), before, "a frame inside its slot takes no one-shot buffer");
    assert_eq!(&read_buffer(&gpu, &target)[..4], &[1, 2, 3, 4]);
}

/// Bricks packed side by side, the last ones partial at the image's far edges, in a scrambled
/// order, the first group in the slot and the rest past it: each lands in its own place, and
/// the one brick not sent keeps what the image held.
#[test]
fn tight_bricks_land_each_in_its_own_place() {
    let Some(gpu) = device() else { return };
    // 21 x 13 x 10: bricks 3 x 2 x 2, partial at x 16..21, y 8..13, z 8..10.
    let (w, h, d) = (21u32, 13u32, 10u32);
    let (bw, bh) = (3u32, 2u32);
    let image = texture(&gpu, (w, h, d), wgpu::TextureFormat::Rgba8Uint);
    // One group of 8 fits the slot (16 KiB), the second goes past it.
    let mut ring = UploadRing::new(&gpu, brick_block(8, 4) + 256, 2);
    ring.spill_min = 256;
    let order: Vec<u32> = vec![11, 0, 7, 3, 9, 1, 10, 4, 2, 8, 6]; // brick 5 is not sent
    let slot = 512usize;
    let texel = |b: u32, x: u32, y: u32, z: u32| [b as u8 + 1, x as u8, y as u8, z as u8];
    let mut src = vec![0u8; order.len() * slot * 4];
    let mut boxes = Vec::new();
    for (k, &b) in order.iter().enumerate() {
        let (x0, y0, z0) = ((b % bw) * 8, (b / bw % bh) * 8, (b / (bw * bh)) * 8);
        let size = ((w - x0).min(8), (h - y0).min(8), (d - z0).min(8));
        for dz in 0..size.2 {
            for dy in 0..size.1 {
                for dx in 0..size.0 {
                    let at = (k * slot + ((dz * 8 + dy) * 8 + dx) as usize) * 4;
                    src[at..at + 4].copy_from_slice(&texel(b, x0 + dx, y0 + dy, z0 + dz));
                }
            }
        }
        boxes.push((
            wgpu::Origin3d { x: x0, y: y0, z: z0 },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: size.2 },
        ));
    }
    let mut encoder = gpu.encoder("upload ring test bricks");
    let mut up = ring.begin(&gpu, 0).expect("a slot");
    up.bricks(&mut encoder, &image, 4, 8, &boxes, &src).expect("the bricks");
    assert_eq!(up.spills(), 1, "11 bricks are two groups: one in the slot, one past it");
    up.finish(&mut encoder);
    submit(&gpu, encoder);

    let got = read_image(&gpu, &image, 4);
    let mut off = 0;
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                let b = (z / 8 * bh + y / 8) * bw + x / 8;
                let want = if b == 5 { [0; 4] } else { texel(b, x, y, z) };
                let at = (((z * h + y) * w + x) * 4) as usize;
                if got[at..at + 4] != want {
                    off += 1;
                }
            }
        }
    }
    assert_eq!(off, 0, "texels out of place");
}
