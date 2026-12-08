//! HDR-OUTPUT GPU tests: target format selection (`Rgba8UnormSrgb` vs `Rgba16Float`),
//! `resolve_hdr` shader mapping of fixed linear values against [`super::super::hdr::tone_hdr_rgb`]
//! under given paper white / peak nits, and exact SDR restoration when switched off.
use super::*;
use crate::wgpu_backend::render_core::{Primary, group, hdr::{HdrOutput, tone_hdr_rgb}};

/// Exact IEEE-754 binary16 (f16) bit pattern -> f32 (no external crate needed).
fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from((bits >> 10) & 0x1f);
    let frac = u32::from(bits & 0x3ff);
    let out = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            // Subnormal half -> normal f32.
            let mut f = frac;
            let mut e = 127 - 14;
            while (f & 0x400) == 0 {
                f <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((f & 0x3ff) << 13)
        }
    } else if exp == 31 {
        sign | (0xff << 23) | (frac << 13)
    } else {
        sign | ((exp + (127 - 15)) << 23) | (frac << 13)
    };
    f32::from_bits(out)
}

/// Exact f32 -> IEEE-754 binary16 (round-to-nearest-even for normal non-negative test values).
fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32 - 127;
    let frac = bits & 0x007f_ffff;
    if exp < -14 {
        return sign;
    }
    if exp > 15 {
        return sign | 0x7c00;
    }
    let h_exp = ((exp + 15) as u16) << 10;
    let h_frac = ((frac + 0x0000_1000) >> 13) as u16;
    sign | (h_exp + h_frac)
}

fn decode_rgba16f(bytes: &[u8]) -> Vec<[f32; 4]> {
    bytes
        .chunks_exact(8)
        .map(|px| [
            f16_to_f32(u16::from_le_bytes([px[0], px[1]])),
            f16_to_f32(u16::from_le_bytes([px[2], px[3]])),
            f16_to_f32(u16::from_le_bytes([px[4], px[5]])),
            f16_to_f32(u16::from_le_bytes([px[6], px[7]])),
        ])
        .collect()
}

#[test]
fn hdr_output_switches_target_format_maps_highlights_and_restores_sdr() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let view = cam.view(PIC);
    let sdr_look = CoreLook { primary: Primary::Mesh { samples: 1 }, water: false, life: false, ..CoreLook::default() };
    assert!(!sdr_look.hdr.enabled, "HDR output is off by default");

    // 1. SDR default: Rgba8UnormSrgb, 4 bytes/pixel.
    let (sdr_before, _) = core.render(&rig.gpu, &rig.r, &view, sdr_look, PIC).unwrap();
    assert_eq!(core.resolved().unwrap().format(), wgpu::TextureFormat::Rgba8UnormSrgb);
    assert_eq!(sdr_before.len(), (PIC.0 * PIC.1 * 4) as usize);

    // 2. HDR enabled: Rgba16Float, 8 bytes/pixel, finite values within [0, peak_linear], alpha 1.
    let hdr_cfg = HdrOutput::new(200.0, 1000.0);
    let hdr_look = CoreLook { hdr: hdr_cfg, ..sdr_look };
    let (hdr_bytes, _) = core.render(&rig.gpu, &rig.r, &view, hdr_look, PIC).unwrap();
    assert_eq!(core.resolved().unwrap().format(), wgpu::TextureFormat::Rgba16Float);
    assert_eq!(hdr_bytes.len(), (PIC.0 * PIC.1 * 8) as usize);
    let pixels = decode_rgba16f(&hdr_bytes);
    let peak = hdr_cfg.peak_linear();
    let mut max_rgb = 0.0f32;
    for p in &pixels {
        for &c in &p[..3] {
            assert!(c.is_finite() && c >= 0.0 && c <= peak + 1e-2, "HDR channel out of range [0, {peak}]: {p:?}");
            max_rgb = max_rgb.max(c);
        }
        assert!((p[3] - 1.0).abs() < 1e-3, "HDR alpha must be 1.0, got {}", p[3]);
    }
    assert!(max_rgb > 0.01, "HDR frame should not be black");

    // 3. Switching HDR back off restores Rgba8UnormSrgb and exact SDR bytes.
    let (sdr_after, _) = core.render(&rig.gpu, &rig.r, &view, sdr_look, PIC).unwrap();
    assert_eq!(core.resolved().unwrap().format(), wgpu::TextureFormat::Rgba8UnormSrgb);
    assert_eq!(sdr_after, sdr_before, "turning HDR off restores SDR bit-for-bit");

    // 4. Direct GPU check of `resolve_hdr` on fixed linear values under (200, 1000) and (200, 400).
    let samples: [[f32; 3]; 6] = [
        [0.0, 0.0, 0.0],
        [0.5, 0.25, 0.125],
        [1.0, 1.0, 1.0],
        [2.0, 2.0, 2.0],
        [5.0, 5.0, 5.0],
        [4.0, 2.0, 1.0],
    ];
    let extent = wgpu::Extent3d { width: samples.len() as u32, height: 1, depth_or_array_layers: 1 };
    let src = rig.gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hdr test src"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut src_bytes = Vec::with_capacity(samples.len() * 8);
    for c in samples {
        for v in [c[0], c[1], c[2], 1.0] {
            src_bytes.extend_from_slice(&f32_to_f16(v).to_le_bytes());
        }
    }
    rig.gpu.queue.write_texture(
        src.as_image_copy(),
        &src_bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(samples.len() as u32 * 8), rows_per_image: Some(1) },
        extent,
    );
    let src_view = src.create_view(&Default::default());
    let src_group = group(&rig.gpu, "hdr test resolve", &core.resolve_layout, &[(0, wgpu::BindingResource::TextureView(&src_view))]);
    let dst = rig.gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hdr test dst"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let dst_view = dst.create_view(&Default::default());

    for cfg in [HdrOutput::new(200.0, 1000.0), HdrOutput::new(200.0, 400.0)] {
        let params = cfg.uniform_params();
        rig.gpu.queue.write_buffer(&core.hdr_buffer, 0, bytemuck::bytes_of(&params));
        let mut encoder = rig.gpu.encoder("hdr test pass");
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hdr test resolve"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&core.resolve_hdr);
            pass.set_bind_group(0, &src_group, &[]);
            pass.set_bind_group(1, &core.hdr_group, &[]);
            pass.draw(0..3, 0..1);
        }
        let sub = rig.gpu.queue.submit([encoder.finish()]);
        rig.gpu.wait(Some(sub), std::time::Duration::from_secs(10)).unwrap();
        let out_bytes = crate::wgpu_backend::headless::read_texture(&rig.gpu, &dst).unwrap();
        let got = decode_rgba16f(&out_bytes);
        for (i, (&input, &pixel)) in samples.iter().zip(got.iter()).enumerate() {
            let want = tone_hdr_rgb(input, cfg.peak_linear());
            for ch in 0..3 {
                assert!(
                    (pixel[ch] - want[ch]).abs() < 1e-2,
                    "sample {i} ({input:?}) under {cfg:?} ch {ch}: GPU {} vs CPU {}",
                    pixel[ch],
                    want[ch]
                );
            }
        }
    }
    rig.no_errors();
}
