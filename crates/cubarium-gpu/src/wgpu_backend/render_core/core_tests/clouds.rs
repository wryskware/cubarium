//! CLOUDS: the cloud volumes' mechanism on a small torus (`render_core/clouds.rs`,
//! `shaders/rcore_clouds.wgsl`). Expectations are comparisons between settings and the field's
//! own law (a torus is periodic), never recorded pictures. Skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::clouds::{CloudLook, CloudView, Clouds, ShadowFrom};
use crate::wgpu_backend::render_core::horizon::{Horizon, LandEnd};
use crate::wgpu_backend::render_core::Primary;
use crate::weather::{Look, Weather, WeatherEase};

const WORLD: (u32, u32, u32) = (64, 16, 64);
const SIZE: (u32, u32) = (160, 96);

fn torus_rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams { width: WORLD.0, height: WORLD.1, depth: WORLD.2, raster_w: WORLD.0 * 4, raster_h: 320, wrap_z: true, ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// Bedrock and soil everywhere: the floor's top at y 2.
fn floor() -> Scene {
    let (w, h, d) = WORLD;
    let n = (w * h * d) as usize;
    let mut s = Scene { cells: vec![VoxelTexel::default(); n], sky: vec![255; n] };
    for z in 0..d {
        for x in 0..w {
            for (y, m) in [(0, 1u8), (1, 3)] {
                let i = VoxelStaging::index(w, h, x, y, z);
                s.cells[i] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
                s.sky[i] = 0;
            }
        }
    }
    s
}

/// Noon under `cover` (0..1) of cloud: what the weather hands the passes.
fn weather(p: &VoxelParams, cover: f32) -> Look {
    let w = Weather { cloud_cover: cover, ..Weather::CLEAR_NOON };
    crate::weather::look(&WeatherEase::default().advance(&w, 0.0, p.width, 0.0), p)
}

/// The volumes sized for this small map: a slab 8 over the top (y 24 to 72), clouds about 16
/// voxels across, 8-voxel cells.
fn volumes(look: CloudLook) -> Clouds {
    Clouds { look, base: 8.0, thickness: 48.0, size: 32.0, cell: 8.0, shadow: 0.8, ..Clouds::SKY }
}

/// The picture under `cover` with `clouds`, through the sky passes, from `cam`.
fn draw(rig: &mut Rig, core: &mut RenderCore, cam: &CoreCamera, cover: f32, clouds: Clouds) -> Vec<u8> {
    draw_under(rig, core, cam, cover, clouds, Horizon::TODAY)
}

/// [`draw`] with the land ending as `horizon` says.
fn draw_under(rig: &mut Rig, core: &mut RenderCore, cam: &CoreCamera, cover: f32, clouds: Clouds, horizon: Horizon) -> Vec<u8> {
    let p = rig.r.params();
    rig.r.force_look_for_test(weather(&p, cover));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
    let look = CoreLook { primary: Primary::Ray, aa: Antialias::None, life: false, water: false, clouds, horizon, ..CoreLook::default() };
    core.render(&rig.gpu, &rig.r, &cam.view(SIZE), look, SIZE).expect("core frame").0
}

fn sky_core(rig: &Rig) -> RenderCore {
    let mut core = RenderCore::new(&rig.gpu, &rig.r).expect("render core");
    core.set_sky(SkyLook { weather: false, bloom: false, ..SkyLook::default() });
    core
}

/// Pixels whose colour differs by more than one 8-bit step in any channel.
fn differ(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(x, y)| (0..3).any(|c| x[c].abs_diff(y[c]) > 1)).count()
}

fn mean_luma(a: &[u8]) -> f32 {
    a.chunks_exact(4).map(|p| 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])).sum::<f32>()
        / (a.len() / 4) as f32
}

/// Above the slab, looking down through it at the floor (the eye at y ~123).
fn above() -> CoreCamera {
    CoreCamera { pitch_deg: 60.0, ..CoreCamera::perspective([32.0, 2.0, 32.0], 20.0, 60.0, 35.0, 140.0) }
}

/// Under the slab, looking down at the floor (the eye at y ~17): no ray reaches the clouds,
/// so all they can do here is shade the floor.
fn under() -> CoreCamera {
    CoreCamera { pitch_deg: 30.0, ..CoreCamera::perspective([32.0, 2.0, 32.0], 20.0, 30.0, 35.0, 30.0) }
}

/// `sky` draws today's picture: whatever the volumes' other knobs say, the painted sky's
/// look draws exactly what the default look draws, and the volumes (any other look, the same
/// weather) draw something else.
#[test]
fn sky_draws_todays_picture_whatever_the_volume_knobs() {
    let Some(mut rig) = torus_rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    assert_eq!(CoreLook::default().clouds, Clouds::SKY, "today's look is the default");
    for cam in [above(), under()] {
        let today = draw(&mut rig, &mut core, &cam, 0.9, Clouds::SKY);
        let knobs = Clouds { shadow: 1.0, view: CloudView::ClearView, base: 0.0, thickness: 4.0, size: 8.0, far: false, ..Clouds::SKY };
        let sky = draw(&mut rig, &mut core, &cam, 0.9, knobs);
        assert_eq!(differ(&today, &sky), 0, "the painted sky's look ignores the volume knobs");
        let soft = draw(&mut rig, &mut core, &cam, 0.9, volumes(CloudLook::Soft));
        let n = differ(&today, &soft);
        assert!(n * 10 > today.len() / 4, "the volumes change the picture ({n} pixels)");
    }
    rig.no_errors();
}

/// Cover 0 draws no cloud and no shadow: every volume look under a clear sky draws the
/// painted sky's picture under it (which has no cloud either). Under cover the same looks
/// change it: from above the clouds hide the floor, from under them their shadows darken it
/// under broken cloud; CLOUDS-R2: under a closed sky they add no shade (the weather's light
/// already dims an overcast day).
#[test]
fn a_clear_sky_draws_no_cloud_and_no_shadow() {
    let Some(mut rig) = torus_rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    for cam in [above(), under()] {
        let clear = draw(&mut rig, &mut core, &cam, 0.0, Clouds::SKY);
        for look in [CloudLook::Soft, CloudLook::Blocky, CloudLook::Decks] {
            let got = draw(&mut rig, &mut core, &cam, 0.0, volumes(look));
            assert_eq!(differ(&clear, &got), 0, "{look:?}: cover 0 drew something");
        }
    }
    for look in [CloudLook::Soft, CloudLook::Blocky, CloudLook::Decks] {
        let sky = draw(&mut rig, &mut core, &above(), 0.95, Clouds::SKY);
        let got = draw(&mut rig, &mut core, &above(), 0.95, volumes(look));
        let n = differ(&sky, &got);
        assert!(n * 4 > sky.len() / 4, "{look:?}: overcast from above hides the floor ({n} pixels)");
        let lit = draw(&mut rig, &mut core, &under(), 0.6, Clouds { shadow: 0.0, ..volumes(look) });
        let shaded = draw(&mut rig, &mut core, &under(), 0.6, volumes(look));
        assert!(mean_luma(&shaded) < mean_luma(&lit) - 5.0, "{look:?}: broken cloud shades the floor ({} vs {})",
            mean_luma(&shaded), mean_luma(&lit));
        let lit = draw(&mut rig, &mut core, &under(), 1.0, Clouds { shadow: 0.0, ..volumes(look) });
        let closed = draw(&mut rig, &mut core, &under(), 1.0, volumes(look));
        assert_eq!(differ(&lit, &closed), 0, "{look:?}: a closed sky adds no shade");
    }
    rig.no_errors();
}

/// `off` draws no cloud: its picture is the volumes' with the slab moved out of every ray's
/// reach (and no far deck, no shadow); its shadows stay a setting of their own.
#[test]
fn off_draws_no_cloud() {
    let Some(mut rig) = torus_rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    for look in [CloudLook::Soft, CloudLook::Blocky, CloudLook::Decks] {
        let none = Clouds { base: 1.0e5, far: false, shadow: 0.0, ..volumes(look) };
        let off = Clouds { view: CloudView::Off, shadow: 0.0, ..volumes(look) };
        let want = draw(&mut rig, &mut core, &above(), 0.95, none);
        let got = draw(&mut rig, &mut core, &above(), 0.95, off);
        assert_eq!(differ(&want, &got), 0, "{look:?}: off drew a cloud");
        let shown = draw(&mut rig, &mut core, &above(), 0.95, volumes(look));
        assert!(differ(&want, &shown) * 4 > want.len() / 4, "{look:?}: solid hides the floor where off does not");
        let lit = draw(&mut rig, &mut core, &under(), 0.6, off);
        let shaded = draw(&mut rig, &mut core, &under(), 0.6, Clouds { shadow: 0.8, ..off });
        assert!(mean_luma(&shaded) < mean_luma(&lit) - 5.0, "{look:?}: off keeps its shadows when asked");
    }
    rig.no_errors();
}

// --- the field loops: the production WGSL, sampled ----------------------------------------------

fn function(source: &str, name: &str) -> String {
    let start = source.find(&format!("fn {name}(")).expect(name);
    let open = start + source[start..].find('{').unwrap();
    let mut depth = 0;
    for (i, c) in source[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return source[start..open + i + 1].to_string();
                }
            }
            _ => {}
        }
    }
    panic!("unterminated {name}")
}

/// A probe of `clField`, `clSoftAt` and `clCellAt` as the app compiles them, on a 64 x 48 torus
/// with the field drifted 7.25 voxels: each invocation samples a point (x 0..64, z 0..48, in
/// the slab, a quarter voxel past the grid), the same point a lap over in x (z 1), a lap back
/// in z (z 2), and the point 0.26 back along x (z 3) and along z (z 4): at x 0 or z 0 that
/// one is just across the wrap.
fn probe_source() -> String {
    let world = include_str!("../../../../shaders/world.wgsl");
    let voxel = include_str!("../../../../shaders/voxel.wgsl");
    let clouds = include_str!("../../../../shaders/rcore_clouds.wgsl");
    let mut s = String::from(
        r#"
        const W = 64; const D = 48;
        override WRAP_Z: bool = false;
        struct Weather { cloudK: vec4<f32> }
        struct Sky { c0: vec4<f32>, c1: vec4<f32> }
        var<private> u: Weather;
        var<private> sk: Sky;
        const CL_SALT: i32 = 150;
        @group(0) @binding(0) var<storage, read_write> samples: array<vec4<f32>>;
    "#,
    );
    for (text, names) in [
        (world, vec!["wrapMod", "cellHash"]),
        (voxel, vec!["wrapI", "hash01", "vnoise", "vnoiseZ"]),
        (clouds, vec!["clLook", "clH", "clNoise", "clField", "clFloor", "clRoof", "clSoftAt", "clCellSize", "clCellIn", "clCellAt"]),
    ] {
        for name in names {
            s.push_str(&function(text, name));
            s.push('\n');
        }
    }
    s.push_str(
        r#"
        @compute @workgroup_size(8, 8)
        fn main(@builtin(global_invocation_id) g: vec3<u32>) {
            if (g.x >= 64u || g.y >= 48u) { return; }
            u.cloudK = vec4(0.6, 7.25, 0.3, 0.0);
            sk.c0 = vec4(24.0, 72.0, 8.0, 2.0);
            sk.c1 = vec4(32.0, 0.0, 0.0, 0.0);
            var p = vec3(f32(g.x) + 0.25, 41.0, f32(g.y) + 0.25);
            if (g.z == 1u) { p.x += f32(W); }
            if (g.z == 2u) { p.z -= f32(D); }
            if (g.z == 3u) { p.x -= 0.26; }
            if (g.z == 4u) { p.z -= 0.26; }
            let f = clField(p.xz);
            let cs = clCellSize();
            let cell = clCellAt(vec3<i32>(floor(p / cs)), cs);
            samples[(g.z * 48u + g.y) * 64u + g.x] = vec4(f, clSoftAt(p, f), cell.x, cell.y);
        }
    "#,
    );
    s
}

#[test]
fn cloud_probe_shader_validates_with_both_topologies() {
    crate::wgpu_backend::shader::assert_wrap_specialises(&probe_source());
}

/// The field loops with no seam at the map's wrap: a point and the same point a lap over
/// (either way, either axis) read the same field, soft density and cell; and a point just
/// short of the wrap reads what the point at the wrap's start does, as near as neighbours
/// within the map are to each other.
#[test]
fn the_field_loops_with_no_seam_at_the_wrap() {
    let Ok(gpu) = Gpu::open() else { return };
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("cloud field samples"),
        source: wgpu::ShaderSource::Wgsl(probe_source().into()),
    });
    let pipeline = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("cloud field samples"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions { constants: &[("WRAP_Z", 1.0)], ..Default::default() },
        cache: None,
    });
    let bytes = 64 * 48 * 5 * 16;
    let buffer = |usage| gpu.buffer(&wgpu::BufferDescriptor { label: None, size: bytes, usage, mapped_at_creation: false });
    let out = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: out.as_entire_binding() }],
    });
    let mut encoder = gpu.encoder("cloud field samples");
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(8, 6, 5);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &read, 0, bytes);
    let v: Vec<[f32; 4]> = map_read(&gpu, encoder, &read, |b| b.chunks_exact(16).map(bytemuck::pod_read_unaligned).collect());
    let at = |lap: usize, x: usize, z: usize| v[(lap * 48 + z) * 64 + x];
    for z in 0..48 {
        for x in 0..64 {
            let a = at(0, x, z);
            for b in [at(1, x, z), at(2, x, z)] {
                for c in 0..4 {
                    assert!((a[c] - b[c]).abs() < 2e-4, "({x},{z}) value {c}: {a:?} a lap over is {b:?}");
                }
            }
        }
    }
    // Across the seam: a point and its neighbour 0.26 back read fields as near each other at
    // the wrap (x 0, z 0: the neighbour is on the map's far side) as anywhere else.
    for (lap, name) in [(3, "x"), (4, "z")] {
        let gap = |x: usize, z: usize| (at(0, x, z)[0] - at(lap, x, z)[0]).abs();
        let seam = |i: usize| if lap == 3 { gap(0, i) } else { gap(i, 0) };
        let inside = (1..48).flat_map(|z| (1..64).map(move |x| (x, z))).map(|(x, z)| gap(x, z)).fold(0.0f32, f32::max);
        let across = (0..if lap == 3 { 48 } else { 64 }).map(seam).fold(0.0f32, f32::max);
        // (a seam would jump by a good share of the field's range; the neighbours inside move
        // by its gradient times 0.26, and the seam's few pairs may land on a steep stretch)
        assert!(across <= 1.5 * inside + 1e-3, "{name}: a step of {across} across the wrap, at most {inside} inside the map");
    }
    let f: Vec<f32> = v[..3072].iter().map(|s| s[0]).collect();
    assert!(f.iter().any(|&x| x > 0.5) && f.iter().any(|&x| x < 0.05), "the fixture has cloud and clear sky");
    assert!(gpu.take_errors().is_empty());
}

/// CLOUDS-R2: the shadows' source is its own setting: under the slab (no ray reaches a cloud,
/// so the floor's shading is all the clouds do), blocky bodies with smooth shadows shade the
/// floor exactly as the soft look does, and with cell shadows differently.
#[test]
fn the_shadows_come_from_the_smooth_shapes_or_the_cells_as_set() {
    let Some(mut rig) = torus_rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let with = |look, from| Clouds { shadow_from: from, ..volumes(look) };
    let soft = draw(&mut rig, &mut core, &under(), 0.6, with(CloudLook::Soft, ShadowFrom::Smooth));
    let smooth = draw(&mut rig, &mut core, &under(), 0.6, with(CloudLook::Blocky, ShadowFrom::Smooth));
    let cells = draw(&mut rig, &mut core, &under(), 0.6, with(CloudLook::Blocky, ShadowFrom::Cells));
    let lit = draw(&mut rig, &mut core, &under(), 0.6, Clouds { shadow: 0.0, ..with(CloudLook::Blocky, ShadowFrom::Smooth) });
    assert_eq!(differ(&soft, &smooth), 0, "blocky's smooth shadows are soft's");
    assert!(differ(&lit, &smooth) * 10 > lit.len() / 4, "the smooth shadows shade the floor");
    assert!(differ(&smooth, &cells) * 20 > lit.len() / 4, "the cells cast other shadows");
    rig.no_errors();
}

/// CLOUDS-R2: from the ground the clouds go on past the land's draw distance. On a 64-voxel
/// torus whose land stops 64 voxels from the eye, a camera on the floor tilted up sees the
/// slab (y 24 to 72) along rays that reach its floor only past the land: under an overcast
/// sky those pixels carry cloud (they differ from the same sky with no volumes drawn), each
/// look alike. (Round 1 stopped every cloud at the land's draw distance: none of them would.)
#[test]
fn from_the_ground_the_clouds_go_on_past_the_land_toward_the_horizon() {
    let Some(mut rig) = torus_rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let horizon = Horizon { end: LandEnd::Haze, distance_worlds: 1.0, band_worlds: 0.25, ..Horizon::TODAY };
    let cam = CoreCamera { pitch_deg: -10.0, ..CoreCamera::perspective([32.0, 6.0, 32.0], 20.0, 10.0, 35.0, 10.0) };
    let reach = 5.0;
    // The pixels whose ray first meets the slab's floor past the land (with a margin) and
    // before the clouds' fade begins (half the reach).
    let view = cam.view(SIZE);
    let (land, fade) = (64.0 * 1.1, 0.5 * reach * 64.0);
    let past: Vec<usize> = (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y))).filter(|&(x, y)| {
        let (o, d) = view.rays.at([x as f32 + 0.5, y as f32 + 0.5]);
        let t = (24.0 - o[1]) / d[1];
        let ground = t * d[0].hypot(d[2]);
        d[1] > 0.0 && ground > land && ground < fade
    }).map(|(x, y)| (y * SIZE.0 + x) as usize).collect();
    assert!(past.len() > 200, "the view has a band of sky past the land ({} pixels)", past.len());
    for look in [CloudLook::Soft, CloudLook::Blocky] {
        let clouds = Clouds { far: false, reach, shadow: 0.0, ..volumes(look) };
        let clear = draw_under(&mut rig, &mut core, &cam, 0.95, Clouds { view: CloudView::Off, ..clouds }, horizon);
        let overcast = draw_under(&mut rig, &mut core, &cam, 0.95, clouds, horizon);
        let changed = past.iter().filter(|&&i| (0..3).any(|c| clear[4 * i + c].abs_diff(overcast[4 * i + c]) > 1)).count();
        assert!(changed * 2 > past.len(), "{look:?}: {changed} of {} pixels past the land carry cloud", past.len());
    }
    rig.no_errors();
}
