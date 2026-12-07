//! CLOUDS-TESTS (independent pass): the free camera under the cloud layer, and the
//! `[render] clouds*` settings through the config.
//!
//! The layer's floor is taken from the settings' meaning (`clouds_base` voxels over the map's
//! top), never from the code's slab; "as drawn" is the land's curve, measured from the drawn
//! camera's focus (the core view's rule), at the eye the app draws (raised to the low-eye
//! floor when tilted past `PITCH_MIN`). Settings go to the rig the way the app hands them:
//! `[render]` knobs -> `clouds_of` -> `Clouds::eye_limit` -> `FreeRig::cloud_floor` each frame.
use super::*;
use cubarium_voxel::registry::{CloudShadowFrom, CloudView, CloudWeather, Clouds};

const SIZE: (u32, u32) = (1280, 720);
const DT: f32 = 1.0 / 60.0;
const HEIGHT: u32 = 256;

fn params() -> cubarium_gpu::voxel::VoxelParams {
    let cfg = crate::voxel::VoxelConfig::default();
    let projection = crate::voxel::project::Projection {
        s: 1, rise: 1, width: 512, height: HEIGHT, depth: 512,
        raster_w: 512, raster_h: 768, base: 768, cropped: false,
    };
    let mut p = crate::sink::gpu::voxel::params_of(&cfg, projection, false);
    p.wrap_z = true;
    p
}

fn render(look: Clouds, view: CloudView, base: f32, thickness: f32) -> crate::voxel::RenderConfig {
    crate::voxel::RenderConfig { clouds: look, clouds_view: view, clouds_base: base, clouds_thickness: thickness, ..Default::default() }
}

/// What the app hands the rig for `render` this frame.
fn floor_of(render: &crate::voxel::RenderConfig, bend: Bend) -> Option<(f32, Bend)> {
    crate::sink::gpu::voxel::clouds_of(render).eye_limit(HEIGHT).map(|f| (f, bend))
}

/// The eye as drawn: the drawn camera's, raised to the low-eye floor past `PITCH_MIN`.
fn drawn_eye(c: &CoreCamera) -> [f32; 3] {
    let mut e = c.eye();
    if let Some(y) = low_eye_floor(c) {
        e[1] = e[1].max(y);
    }
    e
}

/// How far the drawn eye is under the floor at world y `floor` as drawn over it (positive:
/// under it): the curve lowers the layer as it lowers the land, measured from the focus.
fn under_floor(c: &CoreCamera, floor: f32, shape: Bend) -> f32 {
    let e = drawn_eye(c);
    floor - shape.centred([c.focus[0], c.focus[2]]).drop_at(e) - e[1]
}

fn rig(focus_y: f32, pitch: f32) -> FreeRig {
    let mut r = FreeRig::new(CoreCamera::perspective([256.0, focus_y, 386.0], 0.0, 30.0, FOV_Y_DEG, 28.0));
    r.target.pitch_deg = pitch;
    r.current.pitch_deg = pitch;
    r
}

/// One app frame: the settings handed over, then the framed advance.
fn frame(r: &mut FreeRig, floor: Option<(f32, Bend)>, p: &cubarium_gpu::voxel::VoxelParams) {
    r.cloud_floor = floor;
    r.advance_framed(DT, Wraps::of(p.width, p.depth, p.wrap_z), Collide::Off, |_, _| None, None, SIZE, p);
}

/// Requirement 6: whatever zoom is asked, at any tilt (level, looking up past the low-eye
/// floor, steep, and tilting steeper mid-ease), from a focus low or high in the map, flat or
/// under the curve, and with the slab's floor and thickness changed, the drawn eye is never
/// at or above the layer's floor as drawn. A camera without clouds would go above it in some
/// of these cases (else the check would hold vacuously).
#[test]
fn the_drawn_eye_never_reaches_the_cloud_floor_for_any_ask() {
    let p = params();
    let flat = Bend::default();
    let bent = Bend { at: [0.0, 0.0], k: 1.0 / 2048.0, flat: 128.0 };
    let mut bound = 0;
    for (base, thickness) in [(8.0, 48.0), (2.0, 200.0), (40.0, 1.0)] {
        let floor = HEIGHT as f32 + base;
        let settings = render(Clouds::Blocky, CloudView::Under, base, thickness);
        // Focus heights from the floor of the map to a summit (kept under the floor by more
        // than the closest zoom: no camera could stay under a focus above that).
        for focus_y in [3.0, 120.0, HEIGHT as f32 - 6.0] {
            for pitch in [p.camera_pitch_min_deg, 0.0, 12.0, 30.0, 60.0, 89.0] {
                for shape in [flat, bent] {
                    for (ask, steepen) in [(1000.0, 0.0), (1000.0, 45.0), (6.0, 0.0)] {
                        let mut r = rig(focus_y, pitch);
                        r.zoom_by(ask);
                        let mut free = rig(focus_y, pitch);
                        free.zoom_by(ask);
                        for i in 0..150 {
                            if i == 40 {
                                r.orbit(0.0, steepen);
                                free.orbit(0.0, steepen);
                            }
                            frame(&mut r, floor_of(&settings, shape), &p);
                            frame(&mut free, None, &p);
                            let room = under_floor(&r.current, floor, shape);
                            assert!(room > 0.0,
                                "base {base} thickness {thickness} focus y {focus_y} pitch {pitch} bent {} ask {ask} steepen {steepen} \
                                 frame {i}: the drawn eye is {:.2} voxels ABOVE the cloud floor (zoom {})",
                                !shape.is_flat(), -room, r.current.zoom);
                            if under_floor(&free.current, floor, shape) <= 0.0 {
                                bound += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(bound > 1000, "the cases must reach the layer without clouds ({bound} frames did)");
}

/// Requirement 6: with `solid`, or with the painted sky (`clouds = "sky"`), the zoom is not
/// limited by the layer: the same asks give the same camera as no clouds at all. Changing the
/// setting while the app runs takes effect: an eye already above the floor comes under it
/// on the first frame `under` is drawn, and switching back to `solid` frees the next ask.
#[test]
fn the_cloud_view_limits_only_under_drawn_volumes_and_switches_at_run_time() {
    let p = params();
    let shape = Bend::default();
    let floor = HEIGHT as f32 + 8.0;
    let under = render(Clouds::Blocky, CloudView::Under, 8.0, 48.0);
    let solid = render(Clouds::Blocky, CloudView::Solid, 8.0, 48.0);
    let sky = render(Clouds::Sky, CloudView::Under, 8.0, 48.0);
    for unlimited in [&solid, &sky] {
        let (mut r, mut free) = (rig(63.0, 40.0), rig(63.0, 40.0));
        for k in 0..3 {
            r.zoom_by(8.0);
            free.zoom_by(8.0);
            for _ in 0..90 {
                frame(&mut r, floor_of(unlimited, shape), &p);
                frame(&mut free, None, &p);
            }
            assert_eq!(r.target.zoom, free.target.zoom, "{:?}/{:?} ask {k}: the zoom was limited", unlimited.clouds, unlimited.clouds_view);
            assert_eq!(r.current, free.current, "{:?}/{:?} ask {k}: the drawn camera differs", unlimited.clouds, unlimited.clouds_view);
        }
        assert!(under_floor(&r.current, floor, shape) < 0.0, "the free camera must have gone above the floor ({})", r.current.zoom);
        // The setting changes to `under` while the eye is above the layer.
        frame(&mut r, floor_of(&under, shape), &p);
        assert!(under_floor(&r.current, floor, shape) > 0.0, "the first frame under drawn clouds: the eye is {} above the floor",
            -under_floor(&r.current, floor, shape));
        for _ in 0..120 {
            frame(&mut r, floor_of(&under, shape), &p);
            assert!(under_floor(&r.current, floor, shape) > 0.0);
        }
        let held = r.current.zoom;
        // Back to `solid`: the next ask goes past the layer again.
        r.zoom_by(4.0);
        for _ in 0..120 {
            frame(&mut r, floor_of(&solid, shape), &p);
        }
        assert!(r.current.zoom > 1.05 * held, "after switching to solid the zoom stayed at {} (held at {held})", r.current.zoom);
        assert!(under_floor(&r.current, floor, shape) < 0.0, "solid: the eye may go up through the layer");
    }
}

/// Requirement 8: every `[render] clouds*` setting reads from the config file, reaches the
/// renderer's clouds as written, and writes back out to the same settings; an unknown mode
/// name and a number outside its range (the registry rows' own ranges: shadow a fraction,
/// sizes positive, the floor and the reach not negative) are refused when the config loads.
#[test]
fn cloud_settings_round_trip_through_the_config_and_bad_values_are_refused() {
    use cubarium_gpu::wgpu_backend::render_core::clouds as core;
    let dir = std::env::temp_dir().join(format!("clouds-indep-config-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("clouds.toml");
    let load = |text: &str| {
        std::fs::write(&file, text).unwrap();
        crate::voxel::load_config(&file)
    };
    let text = "[render]\nclouds = \"decks\"\nclouds_view = \"clear-view\"\nclouds_shadow_from = \"cells\"\n\
        clouds_weather = \"storm\"\nclouds_base = 12.5\nclouds_thickness = 30.0\nclouds_size = 96.0\nclouds_cell = 6.0\n\
        clouds_shadow = 0.25\nclouds_clear_share = 0.4\nclouds_far = false\nclouds_reach = 1.5\nclouds_opacity = 0.45\nclouds_glow = 0.6\nclouds_glow_reach = 2.0\n";
    let cfg = load(text).expect("the cloud settings load");
    let r = &cfg.render;
    assert_eq!((r.clouds, r.clouds_view, r.clouds_shadow_from, r.clouds_weather),
        (Clouds::Decks, CloudView::ClearView, CloudShadowFrom::Cells, CloudWeather::Storm));
    assert_eq!((r.clouds_base, r.clouds_thickness, r.clouds_size, r.clouds_cell), (12.5, 30.0, 96.0, 6.0));
    assert_eq!((r.clouds_shadow, r.clouds_clear_share, r.clouds_far, r.clouds_reach), (0.25, 0.4, false, 1.5));
    // As the renderer gets them.
    let drawn = crate::sink::gpu::voxel::clouds_of(r);
    assert_eq!(drawn, core::Clouds {
        look: core::CloudLook::Decks, base: 12.5, thickness: 30.0, size: 96.0, cell: 6.0, opacity: 0.45, glow: 0.6, glow_reach: 2.0, shadow: 0.25,
        shadow_from: core::ShadowFrom::Cells, view: core::CloudView::ClearView, clear_share: 0.4, far: false, reach: 1.5,
    });
    // Written out and read back: the same settings.
    let written = toml::to_string(&cfg).expect("the config writes as TOML");
    assert_eq!(load(&written).expect("the written config loads").render, cfg.render);

    let mut taken = Vec::new();
    for bad in [
        "clouds = \"fog\"", "clouds_view = \"above\"", "clouds_shadow_from = \"hard\"", "clouds_weather = \"rainy\"",
        "clouds_shadow = 1.5", "clouds_shadow = -0.2", "clouds_thickness = 0.0", "clouds_thickness = -10.0",
        "clouds_base = -4.0", "clouds_size = 0.0", "clouds_cell = -1.0", "clouds_reach = -1.0", "clouds_clear_share = 0.0",
        "clouds_base = nan", "clouds = \"soft\"", "clouds_opacity = 1.5", "clouds_opacity = -0.1",
    ] {
        if load(&format!("[render]\n{bad}\n")).is_ok() {
            taken.push(bad);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(taken.is_empty(), "the config took bad cloud settings: {taken:?}");
}
