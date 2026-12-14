use super::*;
use crate::wgpu_backend::render_core::{CorePipelines, Primary, SunPath, temporal::Settings};

pub(super) const SETTINGS: Settings = Settings {
    render_ratio: 1., period: 8, still_frames: 64., move_frames: 8., live_frames: 4., depth_tolerance: 0.02,
    change: 0.03, zoom_limit: 1.5, history_filter: 1., cut_distance: 10., cut_angle: 20.,
};

/// Root-mean-square difference of two RGBA8 pictures' colour, 0..255.
pub(super) fn rms(a: &[u8], b: &[u8]) -> f64 {
    let (sum, n) = a.chunks_exact(4).zip(b.chunks_exact(4)).fold((0f64, 0usize), |(s, n), (p, q)| {
        (s + (0..3).map(|c| (f64::from(p[c]) - f64::from(q[c])).powi(2)).sum::<f64>(), n + 3)
    });
    (sum / n as f64).sqrt()
}

#[test]
fn temporal_history_restarts_as_the_default_map_finishes_warming() {
    let mut rig = rig().expect("GPU for the temporal sun transition");
    let scene = sparse();
    rig.load(&scene);
    let pipes = CorePipelines::build_base(&rig.gpu, rig.r.world_layout(), &rig.r.params()).unwrap();
    let mut core = RenderCore::with_pipelines(&rig.gpu, &rig.r, &pipes).unwrap();
    core.set_sky(SkyLook { on: false, ..SkyLook::default() });
    core.set_presentation_seconds(Some(0.));
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    core.set_counting(&rig.gpu, true);
    let look = CoreLook {
        primary: Primary::Mesh { samples: 1 }, temporal: Some(SETTINGS), ..CoreLook::four_samples()
    };
    let view = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.).view(PIC);
    assert_eq!(core.ready_look(look).sun, SunPath::HardwarePlantMarch);
    rig.shot(&mut core, &view, look);
    rig.shot(&mut core, &view, look);
    assert!(core.work_counts(&rig.gpu).unwrap().temporal_reads[1] > 0);

    pipes.warm_map(&rig.gpu);
    assert_eq!(core.ready_look(look).sun, SunPath::FILTERED_MAP);
    let first_map = rig.shot(&mut core, &view, look);
    assert!(core.shadow_cache.is_some());
    assert_eq!(core.work_counts(&rig.gpu).unwrap().temporal_reads[1], 0);
    rig.shot(&mut core, &view, look);
    assert!(core.work_counts(&rig.gpu).unwrap().temporal_reads[1] > 0);
    let reference = rig.shot(&mut core, &view, CoreLook { temporal: None, ..look });
    assert!(first_map.rgba == reference.rgba && first_map.surface == reference.surface);
    rig.no_errors();
}

#[test]
fn temporal_resolve_draws_once_settles_on_a_still_camera_and_starts_cold_after_cuts() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let view = cam.view(PIC);
    let off = CoreLook { primary: Primary::Mesh { samples: 1 }, water: false, life: false, ..CoreLook::default() };
    let on = CoreLook { temporal: Some(SETTINGS), ..off };
    let today = CoreLook { primary: Primary::Mesh { samples: 4 }, ..off };
    let original = rig.shot(&mut core, &view, today);
    let expected = rig.shot(&mut core, &view, off);
    // A cold resolve is the centred sample alone, and the frame is drawn once.
    core.set_counting(&rig.gpu, true);
    let first = rig.shot(&mut core, &view, on);
    assert_eq!(expected.rgba, first.rgba, "cold resolve uses the centre sample");
    assert_eq!(core.work_counts(&rig.gpu).unwrap().scene_draws, 1, "one scene draw a temporal frame");
    // Still camera: the first cycle averages (each frame moves the picture by about 1/k of
    // the jitter's change), then each sample weighs 1/64: the frame-to-frame change falls by
    // far more than 8 times once a cycle is in.
    let mut frames = vec![first.rgba];
    let mut jittered_surface = false;
    for _ in 0..40 {
        let s = rig.shot(&mut core, &view, on);
        jittered_surface |= s.surface != expected.surface;
        frames.push(s.rgba);
    }
    let counts = core.work_counts(&rig.gpu).unwrap();
    core.set_counting(&rig.gpu, false);
    assert_eq!(counts.scene_draws, 1);
    assert_eq!(counts.temporal_reads[0], PIC.0 * PIC.1, "one resolve thread a pixel");
    assert_eq!(counts.temporal_reads[1], PIC.0 * PIC.1, "an unchanged camera reads each pixel's own history once");
    assert_eq!(counts.temporal_reads[5], 0, "nothing restarts on a settled still camera");
    assert!(jittered_surface, "the surface is the jittered frame's (no centred redraw)");
    let early = rms(&frames[1], &frames[2]);
    let late = (32..40).map(|i| rms(&frames[i], &frames[i + 1])).fold(0f64, f64::max);
    assert!(early > 0.0, "the jitter must move something across voxel edges");
    assert!(late * 8.0 <= early, "a still camera settles: first cycle {early:.3}, after 32 frames at most {late:.3}");
    // Switching the resolve off leaves today's pictures exactly as they were.
    let restored = rig.shot(&mut core, &view, off);
    assert!(restored.rgba == expected.rgba && restored.surface == expected.surface);
    let restored_app = rig.shot(&mut core, &view, today);
    assert!(restored_app.rgba == original.rgba && restored_app.surface == original.surface,
        "returning to the four-sample mesh restores every colour and surface word");
    // An explicit cut, a resize, a jump, a rebind and a load each start cold: the first
    // frame after is the centred sample alone (no pixel of the old view survives).
    for event in ["cut", "resize", "jump", "world rebind", "load"] {
        for _ in 0..3 { rig.shot(&mut core, &view, on); }
        let mut size = PIC;
        let mut after = view;
        let mut look = on;
        match event {
            "cut" => look.camera_epoch = 1,
            "resize" => size = (PIC.0 + 3, PIC.1 - 1),
            "jump" => after = CoreCamera { yaw_deg: cam.yaw_deg + 48., ..cam }.view(size),
            "world rebind" => core.rebind(&rig.gpu, &rig.r),
            _ => {
                let new_world = Scene::empty().floor();
                rig.load(&new_world);
                core.rebind(&rig.gpu, &rig.r);
                let mut enc = rig.gpu.encoder("reload world");
                core.record_tiles(&rig.gpu, &mut enc, None);
                rig.gpu.queue.submit([enc.finish()]);
                core.sync_meshes(&rig.gpu, &rig.r, &new_world.cells).unwrap();
            }
        }
        let fresh = core.render(&rig.gpu, &rig.r, &after, look, size).unwrap().0;
        let reference = core.render(&rig.gpu, &rig.r, &after, CoreLook { temporal: None, ..look }, size).unwrap().0;
        assert!(fresh == reference, "{event} leaked history");
    }
    rig.no_errors();
}

#[test]
fn temporal_resolve_under_the_sky_holds_still_and_reprojects_a_small_turn() {
    // The sky pass on: the atmosphere reads the resolved colour through the centred camera.
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = RenderCore::new(&rig.gpu, &rig.r).expect("render core");
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    // The weather eases on this clock: held, the sky itself does not move.
    core.set_presentation_seconds(Some(0.0));
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let off = CoreLook { primary: Primary::Mesh { samples: 1 }, water: false, life: false, ..CoreLook::default() };
    let on = CoreLook { temporal: Some(SETTINGS), ..off };
    let mut last = Vec::new();
    let mut late = 0f64;
    for i in 0..40 {
        let rgba = core.render(&rig.gpu, &rig.r, &cam.view(PIC), on, PIC).unwrap().0;
        if i >= 32 { late = late.max(rms(&last, &rgba)); }
        last = rgba;
    }
    assert!(late < 1.0, "a still camera under the sky holds: frame-to-frame rms {late:.3}");
    // A small turn keeps history where the view still holds it, so few pixels restart and
    // the frame differs from a cold one-sample frame of the new view.
    core.set_counting(&rig.gpu, true);
    let turned = CoreCamera { yaw_deg: cam.yaw_deg + 0.5, ..cam }.view(PIC);
    let warm = core.render(&rig.gpu, &rig.r, &turned, on, PIC).unwrap().0;
    let c = core.work_counts(&rig.gpu).unwrap();
    core.set_counting(&rig.gpu, false);
    assert!(c.temporal_reads[4] > c.temporal_reads[0], "most pixels reproject onto history: {:?}", c.temporal_reads);
    assert!((c.temporal_reads[5] as f64) < 0.25 * c.temporal_reads[0] as f64, "few restarts on a half-degree turn: {:?}", c.temporal_reads);
    let cold = core.render(&rig.gpu, &rig.r, &turned, CoreLook { camera_epoch: 9, ..on }, PIC).unwrap().0;
    assert!(warm != cold);
    // A zoom cut: the same eye and aim at half the field of view magnifies every history
    // texel twice over, past the 1.5 limit: (almost) every pixel starts cold.
    for _ in 0..10 { core.render(&rig.gpu, &rig.r, &cam.view(PIC), on, PIC).unwrap(); }
    core.set_counting(&rig.gpu, true);
    let zoomed = CoreCamera::perspective([18., 3., 10.], 21., 37., 47. / 2., 28.).view(PIC);
    core.render(&rig.gpu, &rig.r, &zoomed, on, PIC).unwrap();
    let z = core.work_counts(&rig.gpu).unwrap();
    core.set_counting(&rig.gpu, false);
    assert!(z.temporal_reads[5] as f64 > 0.9 * z.temporal_reads[0] as f64, "a zoom cut starts cold: {:?}", z.temporal_reads);
    rig.no_errors();
}

#[test]
fn temporal_upscale_cold_frame_repeats_the_independently_drawn_scene_samples() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let off = CoreLook { primary: Primary::Mesh { samples: 1 }, water: false, life: false, ..CoreLook::default() };
    let low = (48, 32);
    let full = (96, 64);
    let reference = core.render(&rig.gpu, &rig.r, &cam.view(low), off, low).unwrap().0;
    let words = core.read_surface(&rig.gpu).unwrap();
    let on = CoreLook { temporal: Some(Settings { render_ratio: 2., ..SETTINGS }), ..off };
    let cold = core.render(&rig.gpu, &rig.r, &cam.view(full), on, full).unwrap().0;
    let surface = core.read_surface(&rig.gpu).unwrap();
    assert_eq!(cold.len(), 96 * 64 * 4);
    for y in 0..64 {
        for x in 0..96 {
            let p = x + 96 * y;
            let s = x / 2 + 48 * (y / 2);
            assert_eq!(&cold[4*p..4*p+4], &reference[4*s..4*s+4]);
            assert_eq!(surface[p], words[s]);
        }
    }
    assert!(core.surface_texel((96, 0)).is_none());
    rig.no_errors();
}

#[test]
fn temporal_upscale_settles_after_a_continuous_turn() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let size = (97, 63);
    for render_ratio in [1.5, 2.] {
        let settings = Settings { render_ratio, ..SETTINGS };
        let look = CoreLook { primary: Primary::Mesh { samples: 1 }, water: false, life: false,
            temporal: Some(settings), ..CoreLook::default() };
        let render = |core: &mut RenderCore, cam: CoreCamera| core.render(&rig.gpu, &rig.r, &cam.view(size), look, size).unwrap().0;
        for i in 0..settings.phases()+4 {
            render(&mut core, CoreCamera { yaw_deg: cam.yaw_deg - (settings.phases()+4-i) as f32 * 0.25, ..cam });
        }
        let moving = render(&mut core, cam);
        let mut last = moving.clone();
        let mut late: f64 = 0.;
        for i in 0..2*settings.phases() {
            let frame = render(&mut core, cam);
            if i > settings.phases() { late = late.max(rms(&last, &frame)); }
            last = frame;
        }
        assert!(late < 1., "ratio {render_ratio}, adjacent RMS {late}");
        assert!(rms(&last, &moving) > 1., "the stationary reconstruction acquired new detail");
    }
    rig.no_errors();
}

#[test]
fn one_sample_with_a_cached_map_shades_each_visible_texel_once_under_jitter() {
    use crate::wgpu_backend::{mesh_core::ShadeCap, render_core::SunPath};
    let mut rig = rig_with_params(VoxelParams { shade_cap_texels: 1, ..params() }).unwrap();
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    core.set_counting(&rig.gpu, true);
    let view = CoreCamera::orthographic([20., 4., 12.], 20., 65., 40.).view(PIC);
    let look = CoreLook {
        primary: Primary::Mesh { samples: 1 },
        sun: SunPath::Cached { include_ground: false, filtered: true },
        temporal: Some(Settings { render_ratio: 1.5, ..SETTINGS }),
        water: false, life: false, ..CoreLook::default()
    };
    // Compare the same second (jittered) frame with exact and configured lighting.
    let jittered = |core: &mut RenderCore| {
        core.reset_history();
        rig.shot(core, &view, look);
        rig.shot(core, &view, look)
    };
    core.set_shade_cap(ShadeCap::OFF);
    let exact = jittered(&mut core);
    core.use_configured_shade_cap();
    let shared = jittered(&mut core);
    assert!(shared.rgba == exact.rgba && shared.surface == exact.surface);

    let surface = core.surface_texture().unwrap();
    assert_eq!((surface.width(), surface.height()), (64, 43));
    let words = read_raw(&rig.gpu, surface, 16);
    let visible = words.chunks_exact(16)
        .filter(|w| face(bytemuck::pod_read_unaligned(w)) != 7)
        .count() as u32;
    let counts = core.work_counts(&rig.gpu).unwrap();
    assert!(visible > 0);
    assert_eq!(counts.main, visible);
    assert_eq!(counts.group_reads, surface.width() * surface.height());
    assert_eq!((counts.one_light_pixels, counts.one_light_blend, counts.one_light_mixed), (0, 0, 0));
    assert_eq!((counts.listed, counts.shaded, counts.scene_draws), (0, 0, 1));
    rig.no_errors();
}

#[test]
fn a_receding_pool_reveals_its_dry_floor_on_a_stopped_camera() {
    let Some(mut rig) = rig() else { return };
    let dry = Scene::empty().floor();
    let mut wet = dry.clone();
    for z in 6..18 {
        for x in 12..28 {
            for y in 2..5 { water(&mut wet, x, y, z, 1.); }
        }
    }
    rig.load(&wet);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &wet.cells).unwrap();
    let view = CoreCamera::orthographic([20., 3., 12.], 0., 90., 20.).view(PIC);
    let look = CoreLook { temporal: Some(SETTINGS), water: true, life: false, primary: Primary::Mesh { samples: 1 }, ..plain() };
    // A running world: the water moves on the frame clock, and the pool recedes on a tick.
    for i in 0..16 {
        rig.run_clock(i);
        rig.shot(&mut core, &view, look);
    }
    let old = rig.shot(&mut core, &view, look);
    rig.load(&dry);
    core.update_tiles_with(&rig.gpu, &[TileBox { x: 12..28, z: 6..18 }], super::super::TerrainChange::None).unwrap();
    rig.run_clock(17);
    let got = rig.shot(&mut core, &view, look);
    let sample = super::super::temporal::shift(view, PIC, core.temporal.as_ref().unwrap().jitter);
    let now = rig.shot(&mut core, &sample, CoreLook { temporal: None, ..look });
    let drained: Vec<_> = (0..old.surface.len()).filter(|&p| old.surface[p][3] >> 24 != 0
        && now.surface[p][3] >> 24 == 0 && diff(&now.rgba, p, &old.rgba, p) > 24).collect();
    assert!(drained.len() > 100);
    let worst = drained.iter().map(|&p| diff(&got.rgba, p, &now.rgba, p)).max().unwrap();
    assert!(worst <= 1, "a newly exposed floor pixel retained {worst} levels of water colour");
    rig.no_errors();
}

/// FSR-PORT (the fsr-spike trial's test): through FSR, a turn moves the picture and an explicit
/// cut gives back the cold view's picture and picks, at 67 % and 50 %.
#[test]
fn fsr_cut_restores_the_cold_world_at_both_render_scales() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let view = cam.view(PIC);
    let other = CoreCamera { yaw_deg: cam.yaw_deg + 8., ..cam }.view(PIC);
    for (ratio, sharpness) in [(1.5, 0.), (2., 0.5)] {
        let look = CoreLook { primary: Primary::Mesh { samples: 1 }, water: false, life: false,
            temporal: Some(Settings { render_ratio: ratio, ..SETTINGS }),
            fsr: Some(crate::wgpu_backend::render_core::temporal::FsrSettings { sharpness, reactive: 0.9, meters_per_voxel: 0.125, object_motion: false }),
            ..CoreLook::default() };
        let fresh = rig.shot(&mut core, &view, look);
        let moving = rig.shot(&mut core, &other, look);
        assert!(rms(&fresh.rgba, &moving.rgba) > 1., "turning must move visible geometry");
        let cut = rig.shot(&mut core, &view, CoreLook { camera_epoch: 1, ..look });
        assert!(rms(&fresh.rgba, &cut.rgba) < 0.5, "cut must match the cold view");
        assert_eq!(fresh.surface, cut.surface, "cold picks use centred scene samples");
    }
    rig.no_errors();
}
