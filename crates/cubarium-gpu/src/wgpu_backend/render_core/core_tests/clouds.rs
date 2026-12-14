//! CLOUDS and CLOUD-VOXELS: the cloud cells' mechanism on a small torus through whole frames
//! (`render_core/clouds.rs`, `cloud_cells.rs`, `cloud_layer.rs`, `shaders/rcore_clouds.wgsl`,
//! `rcore_cloud_cells.wgsl`). Expectations are comparisons between settings, never recorded
//! pictures. Skips without an adapter.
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
    // Under the slab the cells can only shade the floor, and their shadow eases out as the
    // cover closes in (`clShadowAt`: about 7% of its strength at 0.9, gone by 0.97), so a
    // 0.9 shadow is about one 8-bit step: there the cover is 0.6, where it is whole.
    for (cam, cover) in [(above(), 0.9), (under(), 0.6)] {
        let today = draw(&mut rig, &mut core, &cam, cover, Clouds::SKY);
        let knobs = Clouds { shadow: 1.0, view: CloudView::ClearView, base: 0.0, thickness: 4.0, size: 8.0, far: false, ..Clouds::SKY };
        let sky = draw(&mut rig, &mut core, &cam, cover, knobs);
        assert_eq!(differ(&today, &sky), 0, "the painted sky's look ignores the volume knobs");
        assert!(core.cloud_layer.cells().grid().is_none(), "the painted sky stores no cells");
        let cells = draw(&mut rig, &mut core, &cam, cover, volumes(CloudLook::Blocky));
        let n = differ(&today, &cells);
        assert!(n * 10 > today.len() / 4, "the cells change the picture ({n} pixels)");
        assert!(core.cloud_layer.cells().grid().is_some() && !core.cloud_layer.cells().quads().is_empty());
        let again = draw(&mut rig, &mut core, &cam, cover, Clouds::SKY);
        assert_eq!(differ(&today, &again), 0, "back to the painted sky: today's picture");
        assert!(core.cloud_layer.cells().grid().is_none() && core.cloud_layer.cells().quads().is_empty(), "and no cells kept");
    }
    rig.no_errors();
}

/// CLOUD-VOXELS: the cells are filled and their faces made only when the weather or a setting
/// changes them: frames under the same weather (the camera moved, the clouds drifted) fill
/// nothing and upload nothing.
#[test]
fn frames_under_the_same_weather_rebuild_nothing() {
    let Some(mut rig) = torus_rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    draw(&mut rig, &mut core, &above(), 0.6, volumes(CloudLook::Blocky));
    let first = core.cloud_layer.stats;
    assert!(first.faces > 0 && first.upload_bytes > 0, "{first:?}");
    let moved = CoreCamera { yaw_deg: 50.0, ..above() };
    draw(&mut rig, &mut core, &moved, 0.6, volumes(CloudLook::Blocky));
    let p = rig.r.params();
    let drifted = Look { drift: 9.5, ..weather(&p, 0.6) };
    rig.r.force_look_for_test(drifted);
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
    let look = CoreLook { primary: Primary::Ray, aa: Antialias::None, life: false, water: false, clouds: volumes(CloudLook::Blocky), ..CoreLook::default() };
    core.render(&rig.gpu, &rig.r, &above().view(SIZE), look, SIZE).expect("core frame");
    let after = core.cloud_layer.stats;
    assert_eq!((after.fills, after.meshes, after.upload_bytes), (first.fills, first.meshes, 0), "{after:?}");
    draw(&mut rig, &mut core, &above(), 0.95, volumes(CloudLook::Blocky));
    assert!(core.cloud_layer.stats.fills > first.fills, "a new cover fills the cells again");
    rig.no_errors();
}

/// Count only the atmosphere's groups. Two full-size colour views stand in for
/// the temporal history pair so the test needs neither meshes nor a resolve.
#[test]
fn sky_groups_follow_the_bound_views() {
    let Some(mut rig) = torus_rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let gpu = &rig.gpu;
    let params = rig.r.params();
    let (_, world) = rig.r.world_inputs().unwrap();
    let view = above().view(SIZE);
    core.ensure_targets(gpu, SIZE, SIZE, false);
    let t = core.targets.as_ref().unwrap();
    core.sky.ensure_targets(gpu, t, &core.resolve_layout);
    let mut encoder = gpu.encoder("sky bindings");
    let mut made = |clouds: Clouds, temporal: bool, odd: bool, water: bool| {
        let colour = &t.final_colour(odd).view;
        let surface = &t.final_surface(water).view;
        let inputs = core.cloud_layer.record(gpu, &mut encoder, world, &view, SIZE, [0.; 2], &clouds, 0.,
            [0.6, 0., 0.], params.sun, [WORLD.0, WORLD.1, WORLD.2], true, colour, surface, &core.sky.sky_buffer);
        let before = gpu.creation_counts().bind_groups;
        core.sky.record_atmos(gpu, &mut encoder, world, &core.cam_group, &view, &core.sky_look, &clouds, 0.,
            inputs, (colour, surface), None, &params, [0.; 2], temporal);
        gpu.creation_counts().bind_groups - before
    };
    let cells = volumes(CloudLook::Blocky);
    assert_eq!(made(cells, false, false, false), 1);
    assert_eq!(made(Clouds { view: CloudView::Off, ..cells }, false, false, false), 0);
    assert_eq!(made(cells, false, true, true), 1);
    // Same surface, different colour. No unused plain group on the cloud path.
    assert_eq!(made(cells, true, false, true), 1);
    assert_eq!(made(cells, true, true, true), 0);
    assert_eq!(made(cells, true, false, true), 0);
    let finer = Clouds { cell: 4., ..cells };
    assert_eq!(made(finer, true, false, true), 1, "the columns outgrew their buffer");
    assert_eq!(made(finer, true, true, true), 1, "both colours need the new buffer");
    assert_eq!(made(finer, true, true, false), 1, "the dry surface replaced the wet one");
    assert_eq!(made(Clouds::SKY, true, true, false), 1);
    assert_eq!(made(Clouds::SKY, true, false, false), 1);
    assert_eq!(made(Clouds::SKY, true, true, false), 0);
    assert_eq!(made(cells, true, true, false), 1, "the cells returned with new images");
    let _ = encoder.finish();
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
        for look in [CloudLook::Blocky, CloudLook::Decks] {
            let got = draw(&mut rig, &mut core, &cam, 0.0, volumes(look));
            assert_eq!(differ(&clear, &got), 0, "{look:?}: cover 0 drew something");
        }
    }
    for look in [CloudLook::Blocky, CloudLook::Decks] {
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
    for look in [CloudLook::Blocky, CloudLook::Decks] {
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

/// CLOUDS-R2 and CLOUD-VOXELS: the shadows' source is its own setting: under the slab (no ray
/// reaches a cloud, so the floor's shading is all the clouds do), the smooth shadows come from
/// the columns' field, the same for blocky and decks (one field, two ways of keeping its
/// cells), and the cells cast other shadows.
#[test]
fn the_shadows_come_from_the_smooth_shapes_or_the_cells_as_set() {
    let Some(mut rig) = torus_rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let with = |look, from| Clouds { shadow_from: from, ..volumes(look) };
    let decks = draw(&mut rig, &mut core, &under(), 0.6, with(CloudLook::Decks, ShadowFrom::Smooth));
    let smooth = draw(&mut rig, &mut core, &under(), 0.6, with(CloudLook::Blocky, ShadowFrom::Smooth));
    let cells = draw(&mut rig, &mut core, &under(), 0.6, with(CloudLook::Blocky, ShadowFrom::Cells));
    let lit = draw(&mut rig, &mut core, &under(), 0.6, Clouds { shadow: 0.0, ..with(CloudLook::Blocky, ShadowFrom::Smooth) });
    assert_eq!(differ(&decks, &smooth), 0, "the smooth shadows are the field's, whatever cells it keeps");
    assert!(differ(&lit, &smooth) * 10 > lit.len() / 4, "the smooth shadows shade the floor");
    assert!(differ(&smooth, &cells) * 20 > lit.len() / 4, "the cells cast other shadows");
    rig.no_errors();
}

/// VIEW-DISTANCE (Wrysk, 2026-12-07: you see a fixed distance before the haze is full, the
/// clouds included; 0a00b18e8: "the clouds reach the haze distance, no further"): the clouds'
/// reach is the land's full haze distance, whatever it is set to. On a 64-voxel torus a camera
/// on the floor tilted up sees the slab (y 24 to 72) along rays that first reach its floor
/// between 1.1 and 2.5 map widths out. With the land's haze full at five map widths those
/// pixels carry cloud under an overcast sky (they differ from the same sky with no volumes
/// drawn: inside the near half of the reach, before the fade); with it full at one map width
/// the same pixels show no cloud at all (every point of those rays is past the reach), each
/// look alike. (CLOUDS-R2 had the clouds go past the land on a reach of their own; that
/// setting, `clouds_reach`, is gone.)
#[test]
fn the_clouds_reach_the_lands_haze_distance_and_no_further() {
    let Some(mut rig) = torus_rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let haze_at = |widths: f32| Horizon { end: LandEnd::Haze, distance_vox: widths * 64.0, band_vox: 16.0, ..Horizon::TODAY };
    let (near, far) = (haze_at(1.0), haze_at(5.0));
    let cam = CoreCamera { pitch_deg: -10.0, ..CoreCamera::perspective([32.0, 6.0, 32.0], 20.0, 10.0, 35.0, 10.0) };
    // The pixels whose ray first meets the slab's floor past the near haze (with a margin) and
    // before the far reach's fade begins (half of it).
    let view = cam.view(SIZE);
    let (land, fade) = (64.0 * 1.1, 0.5 * 5.0 * 64.0);
    let band: Vec<usize> = (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y))).filter(|&(x, y)| {
        let (o, d) = view.rays.at([x as f32 + 0.5, y as f32 + 0.5]);
        let t = (24.0 - o[1]) / d[1];
        let ground = t * d[0].hypot(d[2]);
        d[1] > 0.0 && ground > land && ground < fade
    }).map(|(x, y)| (y * SIZE.0 + x) as usize).collect();
    assert!(band.len() > 200, "the view has a band of sky between the two distances ({} pixels)", band.len());
    for look in [CloudLook::Blocky, CloudLook::Decks] {
        let clouds = Clouds { far: false, shadow: 0.0, ..volumes(look) };
        let carried = |horizon: Horizon, core: &mut RenderCore, rig: &mut Rig| {
            let clear = draw_under(rig, core, &cam, 0.95, Clouds { view: CloudView::Off, ..clouds }, horizon);
            let overcast = draw_under(rig, core, &cam, 0.95, clouds, horizon);
            band.iter().filter(|&&i| (0..3).any(|c| clear[4 * i + c].abs_diff(overcast[4 * i + c]) > 1)).count()
        };
        let inside = carried(far, &mut core, &mut rig);
        assert!(inside * 2 > band.len(), "{look:?}: haze at five widths: {inside} of {} pixels carry cloud", band.len());
        let past = carried(near, &mut core, &mut rig);
        assert_eq!(past, 0, "{look:?}: haze at one width: {past} of {} pixels past it still carry cloud", band.len());
    }
    rig.no_errors();
}

/// CLOUD-VOXELS-LOOK: the sunset glow shows at dusk (Wrysk, 2026-12-07: "sunsets with glows
/// reflecting from the clouds"). Round 1 gated it by the day sky's share, which is gone by
/// 6 degrees, so at dusk it changed nothing. From the floor tilted up under an overcast dusk
/// (the sun 6 degrees up in the afternoon), the cloud faces with the glow on are warmer (red
/// over blue) than with it off; at noon the glow changes nothing (it is a low sun's).
#[test]
fn the_sunset_glow_warms_the_clouds_at_dusk_and_not_at_noon() {
    let Some(mut rig) = torus_rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let p = rig.r.params();
    let dusk = Weather { cloud_cover: 0.95, day_phase: 0.72, sun_elevation: 6f32.to_radians(), ..Weather::CLEAR_NOON };
    let dusk = crate::weather::look(&WeatherEase::default().advance(&dusk, 0.0, p.width, 0.0), &p);
    let noon = weather(&p, 0.95);
    let cam = CoreCamera { pitch_deg: -10.0, ..CoreCamera::perspective([32.0, 6.0, 32.0], 20.0, 10.0, 35.0, 10.0) };
    let mut shot = |look: Look, glow: f32| {
        rig.r.force_look_for_test(look);
        rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
        let clouds = Clouds { shadow: 0.0, glow, glow_reach: 31.0, ..volumes(CloudLook::Blocky) };
        let core_look = CoreLook { primary: Primary::Ray, aa: Antialias::None, life: false, water: false, clouds, ..CoreLook::default() };
        core.render(&rig.gpu, &rig.r, &cam.view(SIZE), core_look, SIZE).expect("core frame").0
    };
    let (off, on) = (shot(dusk, 0.0), shot(dusk, 1.0));
    let warm = |p: &[u8]| i32::from(p[0]) - i32::from(p[2]);
    let warmer = off.chunks_exact(4).zip(on.chunks_exact(4)).filter(|(a, b)| warm(b) > warm(a) + 4).count();
    let cooler = off.chunks_exact(4).zip(on.chunks_exact(4)).filter(|(a, b)| warm(b) + 4 < warm(a)).count();
    assert!(warmer > 500, "at dusk the glow warms the clouds ({warmer} pixels warmer)");
    assert!(cooler * 10 < warmer, "and cools almost none ({cooler} cooler, {warmer} warmer)");
    let (off, on) = (shot(noon, 0.0), shot(noon, 1.0));
    assert_eq!(differ(&off, &on), 0, "at noon the glow changes nothing");
    rig.no_errors();
}
