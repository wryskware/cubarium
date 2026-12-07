//! CLOUDS-TESTS (independent pass): the cloud layer's laws on a map whose sides (60 x 44) are
//! a multiple of neither the cloud cell (8) nor the field's feature size (32), through whole
//! frames of the render core: a camera moved a lap and a drift of a lap draw the same
//! picture; at night clouds are never brighter than the sky behind them and cast no shadow;
//! from the ground the clouds fade out toward their reach (the land's full haze distance)
//! instead of stopping there; the
//! shadow source never changes the cloud bodies drawn.
//!
//! CLOUD-VOXELS: the pass's probes of the per-pixel field and shadow WGSL (`clField`,
//! `clShadowAt` sampled on the GPU) went with that field: the clouds are stored cells now
//! (`render_core/cloud_cells.rs`, whose own tests cover the grid's wrap), and the shadows are
//! read from the cells' columns.
//!
//! Expectations come from the requirements' meaning (a torus has no seam; a shadow is cast
//! along the sun; a fade has no cliff), never from recorded pictures or values. Skips
//! without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::clouds::{CloudLook, CloudView, Clouds, ShadowFrom};
use crate::wgpu_backend::render_core::horizon::{Horizon, LandEnd};
use crate::wgpu_backend::render_core::Primary;
use crate::weather::{Look, Weather, WeatherEase};

const W: u32 = 60;
const D: u32 = 44;
const H: u32 = 16;
const SIZE: (u32, u32) = (160, 96);
/// The slab: the map's top (16) plus 8, 48 thick; features of 32, 8-voxel cells.
const SLAB: (f32, f32) = (24.0, 72.0);

// --- whole frames -------------------------------------------------------------------------------

fn rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams { width: W, height: H, depth: D, raster_w: W * 4, raster_h: 320, wrap_z: true, ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// Bedrock and soil everywhere: the floor's top at y 2.
fn floor() -> Scene {
    let n = (W * H * D) as usize;
    let mut s = Scene { cells: vec![VoxelTexel::default(); n], sky: vec![255; n] };
    for z in 0..D {
        for x in 0..W {
            for (y, m) in [(0, 1u8), (1, 3)] {
                let i = VoxelStaging::index(W, H, x, y, z);
                s.cells[i] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
                s.sky[i] = 0;
            }
        }
    }
    s
}

/// What the weather hands the passes: `cover` at noon, or at night.
fn weather(p: &VoxelParams, cover: f32, night: bool) -> Look {
    let w = if night {
        Weather { cloud_cover: cover, day_phase: 0.0, daylight: 0.0, sun_elevation: -0.7, ..Weather::CLEAR_NOON }
    } else {
        Weather { cloud_cover: cover, ..Weather::CLEAR_NOON }
    };
    crate::weather::look(&WeatherEase::default().advance(&w, 0.0, p.width, 0.0), p)
}

/// Volumes sized for the small map: the slab y 24 to 72, features 32, 8-voxel cells.
fn volumes(look: CloudLook) -> Clouds {
    Clouds { look, base: 8.0, thickness: 48.0, size: 32.0, cell: 8.0, shadow: 0.8, view: CloudView::Solid, far: false, ..Clouds::SKY }
}

/// The picture of the weather `look` with `clouds`, from `cam`.
fn draw(rig: &mut Rig, core: &mut RenderCore, cam: &CoreCamera, look: Look, clouds: Clouds, horizon: Horizon) -> Vec<u8> {
    rig.r.force_look_for_test(look);
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
    let core_look = CoreLook { primary: Primary::Ray, aa: Antialias::None, life: false, water: false, clouds, horizon, ..CoreLook::default() };
    core.render(&rig.gpu, &rig.r, &cam.view(SIZE), core_look, SIZE).expect("core frame").0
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

fn luma(p: &[u8]) -> f32 {
    0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
}

/// Above the slab (eye about y 123) looking down through it, at `focus`.
fn above(focus: [f32; 3]) -> CoreCamera {
    CoreCamera::perspective(focus, 20.0, 60.0, 35.0, 140.0)
}

/// Under the slab looking down at the floor: the clouds can only shade it.
fn under() -> CoreCamera {
    CoreCamera::perspective([30.0, 2.0, 22.0], 20.0, 30.0, 35.0, 30.0)
}

/// On the floor tilted up: sky and clouds above, the land below the horizon.
fn ground_up() -> CoreCamera {
    CoreCamera { pitch_deg: -10.0, ..CoreCamera::perspective([30.0, 6.0, 22.0], 20.0, 10.0, 35.0, 10.0) }
}

/// The land ends in haze `widths` map widths out: VIEW-DISTANCE, the clouds' reach too.
fn haze_at(widths: f32) -> Horizon {
    Horizon { end: LandEnd::Haze, distance_vox: widths * W.max(D) as f32, band_vox: 0.25 * W.max(D) as f32, ..Horizon::TODAY }
}

/// Requirement 3 through the whole frame: over the corner where both wraps meet, the camera
/// moved by a lap in x, in z and in both draws the same clouds and shadows; a drift of a lap
/// draws the same shaded floor, and a drift of 13 voxels moves the shadows.
#[test]
fn a_lap_of_camera_or_drift_draws_the_same_clouds_and_shadows() {
    let Some(mut rig) = rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let p = rig.r.params();
    let noon = weather(&p, 0.6, false);
    for (look, from) in [(CloudLook::Blocky, ShadowFrom::Cells), (CloudLook::Blocky, ShadowFrom::Smooth), (CloudLook::Decks, ShadowFrom::Cells)] {
        let clouds = Clouds { shadow_from: from, ..volumes(look) };
        let corner = [0.0, 2.0, 0.0];
        let base = draw(&mut rig, &mut core, &above(corner), noon, clouds, Horizon::TODAY);
        let none = draw(&mut rig, &mut core, &above(corner), noon, Clouds::SKY, Horizon::TODAY);
        let n = base.len() / 4;
        assert!(differ(&base, &none) * 10 > n, "{look:?}: the clouds show over the corner");
        for (dx, dz) in [(W as f32, 0.0), (0.0, -(D as f32)), (W as f32, D as f32)] {
            let rolled = draw(&mut rig, &mut core, &above([dx, 2.0, dz]), noon, clouds, Horizon::TODAY);
            let off = differ(&base, &rolled);
            assert!(off * 100 <= n, "{look:?}: moved a lap ({dx}, {dz}) the picture differs in {off} of {n} pixels");
        }
        let drifted = |d: f32| Look { drift: noon.drift + d, ..noon };
        let shaded = draw(&mut rig, &mut core, &under(), noon, clouds, Horizon::TODAY);
        let lap = draw(&mut rig, &mut core, &under(), drifted(W as f32), clouds, Horizon::TODAY);
        let off = differ(&shaded, &lap);
        assert!(off * 100 <= n, "{look:?}: a drift of a lap changed {off} of {n} pixels of the shaded floor");
        let moved = draw(&mut rig, &mut core, &under(), drifted(13.0), clouds, Horizon::TODAY);
        assert!(differ(&shaded, &moved) * 20 > n, "{look:?}: a drift of 13 voxels left the shadows where they were");
    }
    rig.no_errors();
}

/// Requirement 4 at night: seen from the ground against the night sky, no cloud pixel is
/// brighter than the same pixel with no cloud drawn (the sky behind it), while the clouds do
/// show (as darker shapes); and the floor under them is not shaded at all.
#[test]
fn at_night_clouds_never_glow_and_cast_no_shadow() {
    let Some(mut rig) = rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let p = rig.r.params();
    let night = weather(&p, 0.6, true);
    for look in [CloudLook::Blocky, CloudLook::Decks] {
        let clouds = Clouds { far: true, shadow: 0.0, ..volumes(look) };
        let sky = draw(&mut rig, &mut core, &ground_up(), night, Clouds { view: CloudView::Off, ..clouds }, Horizon::TODAY);
        let got = draw(&mut rig, &mut core, &ground_up(), night, clouds, Horizon::TODAY);
        let brighter: Vec<(usize, f32)> = sky.chunks_exact(4).zip(got.chunks_exact(4)).enumerate()
            .map(|(i, (s, g))| (i, luma(g) - luma(s))).filter(|&(_, d)| d > 1.5).collect();
        let darker = sky.chunks_exact(4).zip(got.chunks_exact(4)).filter(|(s, g)| luma(g) < luma(s) - 1.5).count();
        assert!(darker > 200, "{look:?}: the night clouds show ({darker} pixels darker than the sky)");
        assert!(brighter.is_empty(), "{look:?}: {} cloud pixels brighter than the night sky behind them (first {:?}, most {:?})",
            brighter.len(), brighter.first(), brighter.iter().map(|b| b.1).fold(0.0f32, f32::max));
        let lit = draw(&mut rig, &mut core, &under(), night, Clouds { shadow: 0.0, ..volumes(look) }, Horizon::TODAY);
        for from in [ShadowFrom::Smooth, ShadowFrom::Cells] {
            let shaded = draw(&mut rig, &mut core, &under(), night, Clouds { shadow: 1.0, shadow_from: from, ..volumes(look) }, Horizon::TODAY);
            assert_eq!(differ(&lit, &shaded), 0, "{look:?} {from:?}: a night shadow");
        }
    }
    rig.no_errors();
}

/// Requirement 7: from the ground tilted up under an overcast sky, rays whose way into the
/// slab is well out carry cloud; the cloud thins out toward its reach (VIEW-DISTANCE: the
/// land's full haze distance, here five map widths) and is
/// all but gone just short of it (a cut-off would leave those rays about as cloudy as the near
/// ones: a dense look's few voxels of path cover them), with no cliff on the way (no twentieth
/// of the reach loses over half the most cloud seen: a fade, not an earlier cut). How fast it
/// thins is the look's own (a low ray crosses only a cloud's thin underside before the fade).
#[test]
fn from_the_ground_clouds_fade_out_toward_their_reach() {
    let Some(mut rig) = rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let p = rig.r.params();
    let overcast = weather(&p, 0.95, false);
    let cam = ground_up();
    let reach = 5.0;
    let r = reach * W.max(D) as f32;
    let view = cam.view(SIZE);
    // Each pixel's ground distance to where its ray reaches the slab's floor (y 24).
    let bin = |lo: f32, hi: f32| -> Vec<usize> {
        (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y))).filter(|&(x, y)| {
            let (o, d) = view.rays.at([x as f32 + 0.5, y as f32 + 0.5]);
            if d[1] <= 0.0 {
                return false;
            }
            let g = (SLAB.0 - o[1]) / d[1] * d[0].hypot(d[2]);
            g > lo * r && g < hi * r
        }).map(|(x, y)| (y * SIZE.0 + x) as usize).collect()
    };
    let (near, far) = (bin(0.3, 0.45), bin(0.9, 0.98));
    assert!(near.len() > 100 && far.len() > 50, "bins {} {}", near.len(), far.len());
    let bins: Vec<Vec<usize>> = (5..20).map(|k| bin(k as f32 * 0.05, k as f32 * 0.05 + 0.05)).collect();
    assert!(bins.iter().all(|b| b.len() > 30));
    for look in [CloudLook::Blocky, CloudLook::Decks] {
        let clouds = Clouds { shadow: 0.0, ..volumes(look) };
        let clear = draw(&mut rig, &mut core, &cam, overcast, Clouds { view: CloudView::Off, ..clouds }, haze_at(reach));
        let cloudy = draw(&mut rig, &mut core, &cam, overcast, clouds, haze_at(reach));
        let change = |px: &[usize]| px.iter().map(|&i| (0..3).map(|c| clear[4 * i + c].abs_diff(cloudy[4 * i + c])).max().unwrap() as f32).sum::<f32>() / px.len() as f32;
        let (n, f) = (change(&near), change(&far));
        // The change by twentieths of the reach, from the land out: how it falls off.
        let profile: Vec<f32> = bins.iter().map(|b| change(b)).collect();
        let peak = profile.iter().copied().fold(0.0f32, f32::max);
        let cliff = profile.windows(2).map(|w| w[0] - w[1]).fold(0.0f32, f32::max);
        assert!(n > 8.0, "{look:?}: well inside the reach the overcast shows ({n})");
        assert!(f < 0.35 * n, "{look:?}: just short of the reach the clouds still change the sky by {f} (near {n}): a cut, not a fade");
        assert!(cliff <= 0.5 * peak, "{look:?}: the clouds drop by {cliff} (of {peak}) within a twentieth of the reach: {profile:?}");
    }
    rig.no_errors();
}

/// Requirement 5: the shadow source changes only the shadows. From the ground tilted up, every
/// pixel whose ray rises (sky and cloud, no ground to shade) is the same with shadows from the
/// smooth shapes or from the cells, for each cell look; and from under the slab the source
/// does change the shaded floor (the setting is live).
#[test]
fn the_shadow_source_leaves_the_cloud_bodies_alone() {
    let Some(mut rig) = rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let p = rig.r.params();
    let noon = weather(&p, 0.6, false);
    let cam = ground_up();
    let view = cam.view(SIZE);
    let rising: Vec<usize> = (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y)))
        .filter(|&(x, y)| view.rays.at([x as f32 + 0.5, y as f32 + 0.5]).1[1] > 0.0)
        .map(|(x, y)| (y * SIZE.0 + x) as usize).collect();
    assert!(rising.len() > 1000);
    for look in [CloudLook::Blocky, CloudLook::Decks] {
        let with = |from| Clouds { shadow_from: from, ..volumes(look) };
        let smooth = draw(&mut rig, &mut core, &cam, noon, with(ShadowFrom::Smooth), haze_at(5.0));
        let cells = draw(&mut rig, &mut core, &cam, noon, with(ShadowFrom::Cells), haze_at(5.0));
        let none = draw(&mut rig, &mut core, &cam, noon, Clouds { view: CloudView::Off, ..with(ShadowFrom::Smooth) }, haze_at(5.0));
        let off = rising.iter().filter(|&&i| (0..3).any(|c| smooth[4 * i + c] != cells[4 * i + c])).count();
        assert_eq!(off, 0, "{look:?}: {off} rising pixels change with the shadow source");
        let shown = rising.iter().filter(|&&i| (0..3).any(|c| smooth[4 * i + c].abs_diff(none[4 * i + c]) > 1)).count();
        assert!(shown * 10 > rising.len(), "{look:?}: the clouds show in the sky ({shown} pixels)");
        let a = draw(&mut rig, &mut core, &under(), noon, with(ShadowFrom::Smooth), Horizon::TODAY);
        let b = draw(&mut rig, &mut core, &under(), noon, with(ShadowFrom::Cells), Horizon::TODAY);
        assert!(differ(&a, &b) > 0, "{look:?}: the shadow source changes nothing on the floor");
    }
    rig.no_errors();
}
