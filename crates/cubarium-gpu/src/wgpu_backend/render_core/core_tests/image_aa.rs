//! IMAGE-AA: the single-frame filters' mechanism, from pictures built by hand (a hard
//! staircase edge between two greys, a flat field, a checker inside one face) and the core's
//! own frames with the switch off, on and across a resize. Nothing is pinned to a tuned
//! threshold or a picture's hash: the expectations are which pixels may change and that an
//! edge's pixels take values strictly between its two sides.
use super::*;
use crate::wgpu_backend::render_core::{Primary, image_aa::{self, Filter, ImageAa}};

const DARK: u8 = 40;
const LIGHT: u8 = 220;
const SIZE: (u32, u32) = (64, 48);

/// A staircase edge of slope 1/4 (dark below the line `y = x / 4 + 12`), and `flat` a
/// region kept at one grey everywhere; returns the encoded RGBA picture.
fn staircase(size: (u32, u32)) -> Vec<u8> {
    let mut px = Vec::with_capacity((size.0 * size.1 * 4) as usize);
    for y in 0..size.1 {
        for x in 0..size.0 {
            let v = if (y as f32) > x as f32 / 4. + 12. { DARK } else { LIGHT };
            px.extend_from_slice(&[v, v, v, 255]);
        }
    }
    px
}

/// Whether pixel (x, y) has a pixel of a different input value within Chebyshev distance `r`.
fn near_change(input: &[u8], size: (u32, u32), x: u32, y: u32, r: i64) -> bool {
    let at = |x: i64, y: i64| input[4 * (y as usize * size.0 as usize + x as usize)];
    let v = at(x as i64, y as i64);
    (-r..=r).any(|dy| (-r..=r).any(|dx| {
        let (qx, qy) = (x as i64 + dx, y as i64 + dy);
        qx >= 0 && qy >= 0 && qx < size.0 as i64 && qy < size.1 as i64 && at(qx, qy) != v
    }))
}

struct Run {
    out: Vec<u8>,
    lanes: [u32; 8],
}

/// Filter `rgba` (encoded) with `mode` at `size`, with `surface` words when given.
fn run(gpu: &Gpu, mode: ImageAa, size: (u32, u32), rgba: &[u8], surface: Option<&[[u32; 4]]>) -> Run {
    let pipes = image_aa::Pipelines::build(gpu);
    let mut f = Filter::new(gpu, size);
    let extent = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
    gpu.queue.write_texture(f.input_texture.as_image_copy(), rgba,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * size.0), rows_per_image: Some(size.1) }, extent);
    let out = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("image aa test output"), size: extent, mip_level_count: 1, sample_count: 1,
        dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[image_aa::ENCODED],
    });
    let surface_texture = surface.map(|words| {
        let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("image aa test surface"), size: extent, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba32Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[],
        });
        gpu.queue.write_texture(t.as_image_copy(), bytemuck::cast_slice(words),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(16 * size.0), rows_per_image: Some(size.1) }, extent);
        t.create_view(&Default::default())
    });
    let view = out.create_view(&Default::default());
    let encoded = out.create_view(&wgpu::TextureViewDescriptor { format: Some(image_aa::ENCODED), ..Default::default() });
    let mut encoder = gpu.encoder("image aa test");
    f.record(gpu, &mut encoder, &pipes, mode, &view, &encoded, surface_texture.as_ref().map(|v| (v, size)), true);
    gpu.queue.submit([encoder.finish()]);
    let out = read_raw(gpu, &out, 4);
    let c = f.counts.read(gpu).unwrap();
    let errors = gpu.take_errors();
    assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
    Run { out, lanes: std::array::from_fn(|i| c[i]) }
}

/// The checks every filter must pass on the staircase: pixels two or more away from a change
/// in the input are byte-identical, and the edge gets values strictly between its sides
/// (at least one a step: the 64-wide line climbs 16 steps).
fn assert_edge_filtered(name: &str, input: &[u8], size: (u32, u32), out: &[u8], only_near: i64) {
    let mut between = 0;
    for y in 0..size.1 {
        for x in 0..size.0 {
            let i = 4 * (y * size.0 + x) as usize;
            if !near_change(input, size, x, y, only_near) {
                assert_eq!(&out[i..i + 4], &input[i..i + 4], "{name}: ({x}, {y}) is {only_near}+ px from any edge and changed");
            }
            if out[i] > DARK + 4 && out[i] < LIGHT - 4 {
                between += 1;
            }
        }
    }
    assert!(between >= 16, "{name}: only {between} edge pixels took intermediate values");
}

#[test]
fn image_filters_soften_a_hard_staircase_and_leave_flat_pixels_untouched() {
    let Ok(gpu) = Gpu::open() else { eprintln!("skipped: no GPU device"); return };
    let input = staircase(SIZE);
    let px = SIZE.0 * SIZE.1;
    // Off: nothing runs and the filter writes nothing (the core never binds it then).
    let off = run(&gpu, ImageAa::Off, SIZE, &input, None);
    assert_eq!(off.lanes, [0; 8], "off counts no work");

    let fxaa = run(&gpu, ImageAa::Fxaa, SIZE, &input, None);
    // FXAA changes only pixels whose four neighbours hold the edge.
    assert_edge_filtered("fxaa", &input, SIZE, &fxaa.out, 1);
    assert_eq!(fxaa.lanes[0], px, "one FXAA fragment a pixel");
    assert!(fxaa.lanes[2] > 0 && fxaa.lanes[2] < px / 4, "edge pixels past the early exit: {:?}", fxaa.lanes);
    assert!(fxaa.lanes[1] >= 5 * px, "at least the five early taps a pixel: {:?}", fxaa.lanes);

    let smaa = run(&gpu, ImageAa::Smaa, SIZE, &input, None);
    // SMAA blends a pixel with one neighbour across an edge it shares.
    assert_edge_filtered("smaa", &input, SIZE, &smaa.out, 1);
    let [edge_px, _, edged, weight_px, _, blend_px, _, blended] = smaa.lanes;
    assert_eq!((edge_px, blend_px), (px, px), "edge and blend passes run a fragment a pixel: {:?}", smaa.lanes);
    assert!(edged > 0 && edged < px / 4, "only the line's pixels hold an edge: {:?}", smaa.lanes);
    assert!(weight_px > 0 && weight_px <= edged, "the weight pass runs only on stencilled pixels: {:?}", smaa.lanes);
    assert!(blended > 0, "{:?}", smaa.lanes);
}

#[test]
fn surface_edges_follow_the_geometry_and_never_the_colour_inside_a_face() {
    let Ok(gpu) = Gpu::open() else { eprintln!("skipped: no GPU device"); return };
    let mut input = staircase(SIZE);
    // A checker of the two greys in a block well inside the light side (one face): every
    // pixel differs from its neighbours, so luma sees edges everywhere in it.
    let block = (40..56, 2..8);
    for y in block.1.clone() {
        for x in block.0.clone() {
            let v = if (x + y) % 2 == 0 { DARK } else { LIGHT };
            input[4 * (y * SIZE.0 + x) as usize..][..3].copy_from_slice(&[v, v, v]);
        }
    }
    // The surface: below the line a front face (k 0), above it a top (k 1), one depth.
    let depth = 50f32.to_bits();
    let words: Vec<[u32; 4]> = (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| {
        let k = if (y as f32) > x as f32 / 4. + 12. { 0 } else { 1 };
        [0, k | (1 << 11), depth, 0]
    })).collect();
    let surface = run(&gpu, ImageAa::SmaaSurface, SIZE, &input, Some(&words));
    for y in block.1.clone() {
        for x in block.0.clone() {
            let i = 4 * (y * SIZE.0 + x) as usize;
            assert_eq!(&surface.out[i..i + 4], &input[i..i + 4], "surface edges left ({x}, {y}) of the one-face checker unchanged");
        }
    }
    // Away from the checker the staircase is the only geometry, and it is filtered.
    let mut plain = input.clone();
    for y in block.1.clone() {
        for x in block.0.clone() {
            plain[4 * (y * SIZE.0 + x) as usize..][..3].copy_from_slice(&[LIGHT; 3]);
        }
    }
    let mut masked = surface.out.clone();
    for y in block.1.clone() {
        for x in block.0.clone() {
            masked[4 * (y * SIZE.0 + x) as usize..][..3].copy_from_slice(&[LIGHT; 3]);
        }
    }
    assert_edge_filtered("smaa surface", &plain, SIZE, &masked, 1);
    // A depth jump on one face direction is an edge too: the same staircase, all tops, the
    // dark side twice as deep.
    let words: Vec<[u32; 4]> = (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| {
        let d = if (y as f32) > x as f32 / 4. + 12. { 100f32 } else { 50. };
        [0, 1 | (1 << 11), d.to_bits(), 0]
    })).collect();
    let deep = run(&gpu, ImageAa::SmaaSurface, SIZE, &plain, Some(&words));
    assert_edge_filtered("smaa depth jump", &plain, SIZE, &deep.out, 1);
}

#[test]
fn the_core_picture_is_unchanged_with_the_filter_off_and_survives_a_resize() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let view = cam.view(PIC);
    let off = CoreLook { primary: Primary::Mesh { samples: 1 }, water: false, life: false, ..CoreLook::default() };
    assert_eq!(off.image_aa, ImageAa::Off, "off by default");
    let before = rig.shot(&mut core, &view, off);
    for mode in [ImageAa::Fxaa, ImageAa::Smaa, ImageAa::SmaaSurface] {
        let on = rig.shot(&mut core, &view, CoreLook { image_aa: mode, ..off });
        assert_ne!(on.rgba, before.rgba, "{mode:?} changes the scene's edges");
        assert_eq!(on.surface, before.surface, "{mode:?} filters the picture only");
        // Changed pixels sit next to a colour change of the unfiltered picture.
        let input: Vec<u8> = before.rgba.clone();
        for y in 0..PIC.1 {
            for x in 0..PIC.0 {
                let i = 4 * (y * PIC.0 + x) as usize;
                if on.rgba[i..i + 3] != input[i..i + 3] {
                    let differs = (-1i64..=1).any(|dy| (-1i64..=1).any(|dx| {
                        let (qx, qy) = (x as i64 + dx, y as i64 + dy);
                        qx >= 0 && qy >= 0 && qx < PIC.0 as i64 && qy < PIC.1 as i64
                            && input[4 * (qy as usize * PIC.0 as usize + qx as usize)..][..3] != input[i..i + 3]
                    }));
                    assert!(differs, "{mode:?}: ({x}, {y}) changed inside a flat area");
                }
            }
        }
        let back = rig.shot(&mut core, &view, off);
        assert_eq!(back.rgba, before.rgba, "switching {mode:?} off restores the picture exactly");
    }
    // A resize with the filter on: the new size draws, filters and switches off again.
    let small = (64, 40);
    let small_view = cam.view(small);
    for mode in [ImageAa::Fxaa, ImageAa::Smaa] {
        let on = core.render(&rig.gpu, &rig.r, &view, CoreLook { image_aa: mode, ..off }, PIC).unwrap().0;
        assert_eq!(on.len(), (4 * PIC.0 * PIC.1) as usize);
        let plain = core.render(&rig.gpu, &rig.r, &small_view, off, small).unwrap().0;
        let filtered = core.render(&rig.gpu, &rig.r, &small_view, CoreLook { image_aa: mode, ..off }, small).unwrap().0;
        assert_eq!(filtered.len(), (4 * small.0 * small.1) as usize, "{mode:?} at the new size");
        assert_ne!(filtered, plain, "{mode:?} filters at the new size");
        let again = core.render(&rig.gpu, &rig.r, &small_view, off, small).unwrap().0;
        assert_eq!(again, plain);
    }
    rig.no_errors();
}
