//! Exercise the actual dispatch and verify two constant-colour interiors at both target ratios.
use anyhow::{Result, ensure};
use cubarium_gpu::wgpu_backend::{
    Gpu,
    render_core::fsr::{Frame, Upscaler},
};
use sp_fidelity_wgpu::readback::Readback;
use wgpu::{TextureFormat as F, TextureUsages as U};

fn main() -> Result<()> {
    let sizes: &[(u32, u32)] = match std::env::args().nth(1).as_deref() {
        Some("quality") => &[(1707, 960)],
        Some("performance") => &[(1280, 720)],
        None => &[(1707, 960), (1280, 720)],
        Some(other) => anyhow::bail!("unknown mode {other}, expected quality or performance"),
    };
    let gpu = Gpu::open_with_cache_dir(None)?;
    let info = gpu.adapter.get_info();
    println!(
        "{} {:?} {:?}, storage textures/stage {}",
        info.name,
        info.backend,
        sp_fidelity_wgpu::resource_set(gpu.device.features()),
        gpu.device.limits().max_storage_textures_per_shader_stage
    );
    for &(width, height) in sizes {
        println!("Creating FSR 3.1 context for {width}x{height} -> 2560x1440 (FP32)");
        let output_size = (2560, 1440);
        let mut fsr = Upscaler::new(&gpu.device, (width, height), output_size)?;
        ensure!(
            gpu.take_errors().is_empty(),
            "FSR context validation failed"
        );
        let make = |label, width, height, format, usage| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let input = U::TEXTURE_BINDING | U::COPY_DST;
        let colour = make("colour", width, height, F::Rgba8Unorm, input);
        let depth = make("depth", width, height, F::R32Float, input);
        let motion = make("motion", width, height, F::Rg16Float, input);
        let reactive = make("reactive", width, height, F::R8Unorm, input);
        let output = make(
            "output",
            output_size.0,
            output_size.1,
            F::Rgba16Float,
            U::STORAGE_BINDING | U::COPY_SRC,
        );
        // Red and green halves, at constant depth, static camera. Neither half can be blank.
        let pixels: Vec<u8> = (0..height)
            .flat_map(|_| {
                (0..width).flat_map(|x| {
                    if x < width / 2 {
                        [255, 0, 0, 255]
                    } else {
                        [0, 255, 0, 255]
                    }
                })
            })
            .collect();
        let write = |tex: &wgpu::Texture, data: &[u8]| {
            gpu.queue.write_texture(
                tex.as_image_copy(),
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * width),
                    rows_per_image: None,
                },
                tex.size(),
            )
        };
        write(&colour, &pixels);
        write(
            &depth,
            bytemuck::cast_slice(&vec![0.5f32; (width * height) as usize]),
        );
        for i in 0..2 {
            let mut enc = gpu.encoder("FSR flat-field check");
            fsr.record(
                &gpu.device,
                &mut enc,
                Frame {
                    colour: &colour,
                    depth: &depth,
                    motion: &motion,
                    reactive: &reactive,
                    output: &output,
                    jitter: [0., 0.],
                    reset: i == 0,
                    near: 0.1,
                    far: 1000.,
                    fov_y: 0.7,
                    meters_per_unit: 1.,
                    delta_ms: 1000. / 60.,
                    sharpness: None,
                },
            )?;
            let copy = Readback::texture(&gpu.device, &mut enc, &output, 0);
            gpu.queue.submit([enc.finish()]);
            let data = Readback::read_all(&gpu.device, vec![copy]).pop().unwrap();
            let errors = gpu.take_errors();
            ensure!(errors.is_empty(), "{errors:?}");
            for (x, expected) in [(640, [0x3c00u16, 0, 0]), (1920, [0, 0x3c00, 0])] {
                let offset = (720 * 2560 + x) * 8;
                let rgb: [u16; 3] = std::array::from_fn(|c| {
                    u16::from_le_bytes([data[offset + 2 * c], data[offset + 2 * c + 1]])
                });
                println!("{width}x{height} frame {i} x{x}: {rgb:x?}");
                for (a, e) in rgb.into_iter().zip(expected) {
                    let magnitude = a & 0x7fff;
                    ensure!(
                        if e == 0 {
                            magnitude < 0x2400
                        } else {
                            (0x3be0..=0x3c10).contains(&a)
                        },
                        "flat-field output differs from its input"
                    );
                }
            }
        }
    }
    Ok(())
}
