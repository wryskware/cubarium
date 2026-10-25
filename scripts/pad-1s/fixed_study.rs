// Adapted from the original pad-trim sampling test; used only by the lab study.
/// Sample `rgba` into the displayed screen picture using a CPU reference of `world_view.gd`'s
/// `capture()` point read and `SHADER` box filter, asserting no sample ever leaves the crop.
fn pad_display_pictures(
    rgba: &[u8],
    width: u32,
    height: u32,
    view_x: i32,
    view_y: i32,
    factor: u32,
    overview: Projection,
    center: [f32; 2],
    zoom: f32,
    screen: (u32, u32),
) -> (Vec<u8>, Vec<u8>) {
    let (out_w, out_h) = (screen.0 as i32, screen.1 as i32);
    let ring = overview.raster_w as f32;
    let full_h = overview.raster_h as f32;
    let base_step = (ring / (screen.0 as f32)).max(full_h / (screen.1 as f32));
    let f = factor as f32;
    let step_px = (base_step / (zoom as f32)) * f;
    let crop_cx = ((view_x as f32) + (width as f32) * 0.5) / f;
    let crop_cy = ((view_y as f32) + (height as f32) * 0.5) / f;
    let mut dx = ((center[0] as f32) - crop_cx + ring * 0.5).rem_euclid(ring) - ring * 0.5;
    if dx <= -ring * 0.5 {
        dx += ring;
    }
    let dy = (center[1] as f32) - crop_cy;
    let src_cx = (width as f32) * 0.5 + dx * f;
    let src_cy = (height as f32) * 0.5 + dy * f;
    let wrap_frame = width == u32::from(overview.raster_w) * factor;
    let w_i = width as i32;
    let h_i = height as i32;
    let texel = |x: i32, y: i32| -> [u8; 4] {
        assert!(
            y >= 0 && y < h_i,
            "sampled y={y} outside 0..{h_i} (center={center:?}, view_y={view_y})"
        );
        let wx = if wrap_frame {
            x.rem_euclid(w_i)
        } else {
            assert!(
                x >= 0 && x < w_i,
                "sampled x={x} outside 0..{w_i} (center={center:?}, view_x={view_x})"
            );
            x
        };
        let idx = ((y * w_i + wx) * 4) as usize;
        rgba[idx..idx + 4].try_into().unwrap()
    };
    let linear: [f32; 256] = std::array::from_fn(|i| {
        let c = i as f32 / 255.0;
        if c < 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    let mut captured = Vec::with_capacity((screen.0 * screen.1 * 4) as usize);
    let mut filtered = Vec::with_capacity((screen.0 * screen.1 * 4) as usize);
    for py in 0..out_h {
        let delta_y = ((py as f32) + 0.5 - (out_h as f32) * 0.5) * step_px;
        let sy = (src_cy + delta_y).floor() as i32;
        let lo_y = src_cy + delta_y - 0.5 * step_px;
        let hi_y = src_cy + delta_y + 0.5 * step_px;
        let y0 = lo_y.floor() as i32;
        let y1 = (hi_y.ceil() as i32 - 1).min(y0 + 7);
        for px in 0..out_w {
            let delta_x = ((px as f32) + 0.5 - (out_w as f32) * 0.5) * step_px;
            let sx = (src_cx + delta_x).floor() as i32;
            captured.extend_from_slice(&texel(sx, sy));
            let lo_x = src_cx + delta_x - 0.5 * step_px;
            let hi_x = src_cx + delta_x + 0.5 * step_px;
            let x0 = lo_x.floor() as i32;
            let x1 = (hi_x.ceil() as i32 - 1).min(x0 + 7);
            let mut sum = [0.0f32; 4];
            let mut wsum = 0.0f32;
            for y in y0..=y1 {
                let wy = (hi_y.min((y + 1) as f32) - lo_y.max(y as f32)).max(0.0);
                if wy <= 1e-4 {
                    continue;
                }
                for x in x0..=x1 {
                    let wx = (hi_x.min((x + 1) as f32) - lo_x.max(x as f32)).max(0.0);
                    let w = wx * wy;
                    if wx > 1e-4 {
                        let c = texel(x, y);
                        for k in 0..4 {
                            sum[k] += linear[c[k] as usize] * w;
                        }
                        wsum += w;
                    }
                }
            }
            for k in 0..4 {
                let c = (sum[k] / wsum.max(1e-5)).max(0.0);
                let encoded = if c < 0.0031308 {
                    c * 12.92
                } else {
                    1.055 * c.powf(1.0 / 2.4) - 0.055
                };
                filtered.push((encoded * 255.0).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    (captured, filtered)
}

/// Records both point-read captures and the displayed box-filtered image.
/// Image differences are reported by the lab, while bounds remain assertions.
#[test]
#[ignore = "study: run by name through labd on the 5090"]
fn pad_1s_fixed_view_pan_study() {
    let _queues = preview_queues();
    assert!(gpu_here(), "the study requires the lab GPU");
    let spec: Vec<u32> = std::env::var("PAD_STUDY_SCREEN")
        .unwrap_or_else(|_| "96,54,4".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(spec.len(), 3);
    let screen = (spec[0], spec[1]);
    let out = std::path::PathBuf::from(std::env::var("PAD_STUDY_OUT").expect("PAD_STUDY_OUT"));
    std::fs::create_dir_all(&out).unwrap();
    let c = if screen.0 <= 160 {
        cubarium_voxel::Config {
            width: 32,
            height: 14,
            depth: 8,
            ..Default::default()
        }
    } else {
        cubarium_voxel::Config {
            width: 288,
            height: 138,
            depth: 48,
            ..Default::default()
        }
    };
    let mut cfg = VoxelConfig {
        px_per_voxel: spec[2],
        textures: false,
        vine_tiles: false,
        lighting: crate::voxel::Lighting::Lit,
        sim: cubarium_session::SimParams {
            world: c.clone(),
            ..Default::default()
        },
        ..VoxelConfig::default()
    };
    cfg.light.volumetric = false;
    cfg.light.sky_fade_s = 0.0;
    let overview =
        Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c).unwrap();
    let mut sink = VoxelGpuSink::offscreen(&cfg, overview, None).expect("an offscreen sink");
    let world = sheltered(&c, 450);
    let flora = Flora::new(cubarium_voxel_flora::FloraConfig::default());
    let fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
    let deadline = Instant::now() + Duration::from_secs(120);
    while !(sink.stage_world(&world, &flora, &fauna) && !sink.light_pending()) {
        assert!(
            Instant::now() < deadline,
            "world and sky plane never staged"
        );
        sink.wait_sky(Duration::from_millis(20));
    }
    sink.set_clock(0, 0.0);
    let mut geometry = String::new();
    for factor in [1, 4] {
        let (full, target) = super::detail_projection(overview, factor, screen).unwrap();
        let offsets: &[(f32, f32)] = if factor == 1 {
            &[
                (0.0, 0.0),
                (0.25, 0.0),
                (0.7, 0.0),
                (1.35, 0.0),
                (2.8, 0.0),
                (4.15, 0.0),
            ]
        } else {
            &[
                (0.0, 0.0),
                (0.2, 0.15),
                (0.65, 0.55),
                (1.1, 1.1),
                (1.75, 1.85),
                (2.4, 2.65),
                (3.15, 3.4),
                (3.9, 3.95),
            ]
        };
        let mut r = sink.projected_renderer(&cfg, target).unwrap();
        let mut ring = ReadbackRing::new(&sink.gpu, r.raster_size(), 2).unwrap();
        for (i, &(dx, dy)) in offsets.iter().enumerate() {
            // Keep the original tiny fixture framing. At full screen sizes,
            // focus on the slab's edge and floor rather than empty upper air.
            let step = (f32::from(overview.raster_w) / screen.0 as f32)
                .max(f32::from(overview.raster_h) / screen.1 as f32);
            let center = if screen.0 > 160 && factor > 1 {
                [
                    overview.col(i64::from(c.width / 3)) as f32 + dx,
                    f32::from(overview.raster_h)
                        - screen.1 as f32 * step / (2 * factor) as f32
                        - overview.s as f32
                        + dy,
                ]
            } else {
                [
                    f32::from(overview.raster_w) * 0.5 + dx,
                    f32::from(overview.raster_h) * 0.5 + dy,
                ]
            };
            let (x, y) = super::detail_origin(
                center,
                factor,
                u32::from(target.raster_w),
                u32::from(target.raster_h),
                target.s,
            );
            r.set_view_x(x);
            r.set_view_y(y, u32::from(full.raster_h));
            let mut bytes = Vec::new();
            ring.submit_source(&sink.gpu, &mut r, (), 0).unwrap();
            ring.drain_source(&sink.gpu, &mut r, |_, rows| bytes.extend_from_slice(rows))
                .unwrap();
            let (point, filtered) = pad_display_pictures(
                &bytes,
                u32::from(target.raster_w),
                u32::from(target.raster_h),
                r.view_x(),
                r.view_y(),
                factor,
                overview,
                center,
                factor as f32,
                screen,
            );
            for (mode, picture) in [("point", point), ("filter", filtered)] {
                cubarium_gpu::target::write_png(
                    &out.join(format!("z{factor}-{mode}-{i:02}.png")),
                    screen.0,
                    screen.1,
                    &picture,
                )
                .unwrap();
            }
            geometry.push_str(&format!(
                "z{factor} pan {i} center={center:?} raster={}x{} origin={},{} s={}\n",
                target.raster_w,
                target.raster_h,
                r.view_x(),
                r.view_y(),
                target.s
            ));
        }
        drop(ring);
        r.destroy(&sink.gpu);
    }
    std::fs::write(out.join("geometry.txt"), geometry).unwrap();
}
