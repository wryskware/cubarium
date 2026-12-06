//! RENDER-TESTS-A: independent checks of RTX-APP (the free camera's sun traced in hardware on
//! the app's device, the march as the fallback; `mesh_core/rtx.rs`, `shaders/mesh_rtx.wgsl`,
//! `wgpu_backend.rs` `allow_ray_queries`).
//!
//! Oracles: the march, which RTX-APP keeps as the reference ("both give the march's picture;
//! only the cost differs"), on the same tiny world and view; the device's own adapter
//! features; and which chunks an edit can change worked from the cells (a stamped cell is never
//! terrain, so no terrain quad depends on it). The hardware tests need the `rtx` feature
//! (`cargo nextest run -p cubarium-gpu --features rtx hw_sun`) and skip without an adapter or
//! without ray queries; the fallback tests run in every build.
//!
//! `allow_ray_queries` is process-wide: these tests set it before opening their device and
//! clear it after, which is safe under nextest (a process a test); under `cargo test`'s
//! threads another test opening a device at the same moment could see it set.
#![forbid(unsafe_code)]

use super::mesh_glyphs::{mesh_shot, stamped_scene};
use super::*;
use crate::wgpu_backend::render_core::SunPath;
use crate::wgpu_backend::{allow_ray_queries, ray_queries_allowed};

/// Whether the environment refuses ray queries (`CUBARIUM_RTX=0`, as documented).
fn env_refuses() -> bool {
    std::env::var("CUBARIUM_RTX").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no"))
}

/// A device asks for ray queries only where they are allowed and its adapter has them: with
/// the app's switch off, never; on, exactly when this build has the `rtx` feature, the
/// environment does not refuse them, and the adapter offers them. Rejects a device that asks
/// regardless of the switch (the cube's and the panel's tools would trace), or one that never
/// asks where it may.
#[test]
fn a_device_asks_for_ray_queries_only_where_allowed_and_the_adapter_has_them() {
    allow_ray_queries(false);
    let off = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return;
        }
    };
    assert!(!ray_queries_allowed(), "the switch is off");
    assert!(!off.ray_queries(), "a device opened with ray queries not allowed has them");
    drop(off);
    allow_ray_queries(true);
    let on = Gpu::open().expect("a second device");
    let has = on.adapter.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY);
    let allowed = cfg!(feature = "rtx") && !env_refuses();
    assert_eq!(ray_queries_allowed(), allowed, "allowed: the feature {} and the environment", cfg!(feature = "rtx"));
    assert_eq!(on.ray_queries(), allowed && has, "allowed {allowed}, the adapter has them {has}");
    allow_ray_queries(false);
}

/// The app's look (the mesh at 4x, the sun asked of the hardware) on a device without ray
/// queries draws the march's picture byte for byte and says it did not trace; with ray queries
/// but no hardware sun pipelines handed in, the same. Rejects a hardware path that, lacking the
/// device or the pipelines, draws everything lit (no stopper and no terrain shadow) or fails.
#[test]
fn without_ray_queries_or_pipelines_the_apps_look_draws_the_marchs_picture() {
    for allowed in [false, true] {
        allow_ray_queries(allowed);
        let Some(mut rig) = rig() else {
            allow_ray_queries(false);
            return;
        };
        if allowed && !rig.gpu.ray_queries() {
            eprintln!("no ray queries on this device: the second half is the first");
        }
        let scene = stamped_scene();
        rig.load(&scene);
        let mut core = rig.core();
        assert!(!core.hardware_sun_ready(), "nothing handed in");
        for (what, view) in super::mesh_glyphs::near_views() {
            let app = mesh_shot(&rig, &mut core, &scene, &view, CoreLook { sun: SunPath::HardwarePlantMarch, ..CoreLook::four_samples() });
            assert!(!core.hardware_sun_drawn(), "ray queries {}: {what}: the app's frame says it traced its sun", rig.gpu.ray_queries());
            let march = mesh_shot(&rig, &mut core, &scene, &view, CoreLook { sun: SunPath::March, ..CoreLook::four_samples() });
            assert!(app.rgba == march.rgba, "ray queries {}: {what}: the app's look differs from the march at {} pixels", rig.gpu.ray_queries(), (0..app.surface.len()).filter(|&p| step(&app.rgba, &march.rgba, p) > 0).count());
            assert!(app.surface == march.surface, "{what}: the surfaces differ");
        }
        rig.no_errors();
        allow_ray_queries(false);
    }
}

#[cfg(feature = "rtx")]
mod traced {
    use super::super::mesh_glyphs::{leafy_rig, load_leafy, stamp};
    use super::*;
    use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;
    use crate::wgpu_backend::render_core::MESH_4X;

    // WARM-KEY-TESTS: the lazy modes and the spread first build (`hw_sun/traced/`).
    mod warm_key_independent;
    // WARM-KEY-FIX: a set handed in or grown while the structures stand is taken again.
    mod warm_key_fix;
    // TRACED-PACE (independent pass): work follows what changed, bounded a picture, starving
    // nothing; the packed TLAS holds the live instances; off and on again ends the same.
    mod traced_pace_indep;

    /// The floor with what stops the sun, each case of `mrStops` and `mrRun` (RTX-APP):
    /// - a canopy of crown cells whose hash lets some sun through (pore 0.5: a pass share of
    ///   8/15), over the floor, so its shadow is the per-cell hash's;
    /// - crown cells sitting on the floor, so the floor's top seen through their holes starts
    ///   its sun ray inside a run of stop cells (the origin cell's run);
    /// - a trunk, a log, interim animals (one with a glyph, one with the soft-mark bits: glyph
    ///   0 and a pore under a quarter, which the core's pose switch decides);
    /// - a run of stoppers across a chunk border (x 15 | 16) and one across the ring's seam;
    /// - a sprout (stamped, never a stopper) and terrain pillars.
    fn stoppers() -> Scene {
        let mut s = Scene::empty().floor();
        for x in 18..23 {
            for z in 9..14 {
                stamp(&mut s, x, 7, z, PART_CROWN, (x + 2 * z) as u8 % 4, 0.5);
            }
        }
        for (x, z) in [(10, 6), (11, 6), (10, 7)] {
            stamp(&mut s, x, 2, z, PART_CROWN, 1, 0.5);
        }
        for y in 2..7 {
            stamp(&mut s, 20, y, 11, PART_TRUNK, 0, 0.0);
        }
        for x in 26..29 {
            stamp(&mut s, x, 2, 15, PART_LOG, 0, 0.0);
        }
        stamp(&mut s, 30, 2, 8, PART_ANIMAL_INTERIM, 3, 0.0);
        stamp(&mut s, 31, 2, 8, PART_ANIMAL_INTERIM, 0, 0.2);
        for x in 14..18 {
            stamp(&mut s, x, 4, 16, PART_CROWN_HEART, 0, 0.0);
        }
        for x in [38, 39, 0, 1] {
            stamp(&mut s, x, 3, 18, PART_TRUNK, 0, 0.0);
        }
        stamp(&mut s, 24, 2, 9, PART_SPROUT, 0, 0.0);
        for y in 2..6 {
            s.solid(6, y, 14, 2);
            s.solid(33, y, 4, 3);
        }
        s
    }

    fn views() -> Vec<(&'static str, CoreView)> {
        vec![
            ("canopy, perspective", CoreCamera::perspective([20.0, 3.0, 12.0], 30.0, 45.0, 40.0, 22.0).view(PIC)),
            ("canopy, straight down", CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 90.0, 16.0).view(PIC)),
            ("crowns on the floor", CoreCamera::perspective([10.5, 2.5, 6.5], 200.0, 40.0, 40.0, 8.0).view(PIC)),
            ("animals and log", CoreCamera::orthographic([29.0, 2.0, 11.0], 330.0, 35.0, 12.0).view(PIC)),
            ("chunk border and seam", CoreCamera::perspective([8.0, 3.0, 17.0], 160.0, 30.0, 40.0, 28.0).view(PIC)),
        ]
    }

    fn mesh(sun: SunPath) -> CoreLook {
        CoreLook { primary: MESH_4X, sun, life: false, water: false, aa: Antialias::None, ..CoreLook::default() }
    }

    fn differing(a: &Shot, b: &Shot) -> usize {
        (0..a.surface.len()).filter(|&p| step(&a.rgba, &b.rgba, p) > 0).count()
    }

    /// A rig on a device with ray queries and a core with the hardware sun handed in, or
    /// `None` (skipped) where the device has none. The stamped cells are leaf cutouts
    /// ([`leafy_rig`]), so the floor under a crown on the ground, and a crown's face toward the
    /// next, show through the holes, each texel's sun ray starting in a run of stop cells.
    fn traced_rig(scene: &Scene) -> Option<(Rig, RenderCore)> {
        allow_ray_queries(true);
        let opened = Gpu::open();
        allow_ray_queries(false);
        let gpu = match opened {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("skipped: no GPU device ({e})");
                return None;
            }
        };
        if !gpu.ray_queries() {
            eprintln!("skipped: the device has no ray queries");
            return None;
        }
        let mut rig = leafy_rig(gpu);
        load_leafy(&mut rig, scene);
        let mut core = rig.core();
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
        core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
        Some((rig, core))
    }

    /// The hardware sun draws the march's picture within 10 pixels (pixels whose colour
    /// differs at all) at each small view of the stoppers' world, and says it traced. The
    /// stoppers do shade the floor in view (without them the floor's colour changes where its
    /// surface is the same). Rejects a trace that ignores the crown hash (a solid canopy
    /// shadow), skips the run its ray starts in (the floor under a crown lit), stops at a
    /// soft-marked or sprout cell the march passes, or loses a run across a chunk border or
    /// the seam.
    #[test]
    fn the_hardware_sun_draws_the_marchs_picture_on_small_fixtures() {
        let scene = stoppers();
        let Some((mut rig, mut core)) = traced_rig(&scene) else { return };
        let mut rows = Vec::new();
        let mut march_pics = Vec::new();
        for (what, view) in views() {
            let march = mesh_shot(&rig, &mut core, &scene, &view, mesh(SunPath::March));
            let hw = mesh_shot(&rig, &mut core, &scene, &view, mesh(SunPath::Hardware));
            assert!(core.hardware_sun_drawn(), "{what}: the hardware frame did not trace");
            rows.push((what, differing(&hw, &march)));
            march_pics.push(march);
        }
        // The origin cell's run is in view: the floor's top under the crowns on the ground,
        // seen through their holes.
        let under = march_pics[2].surface.iter().filter(|k| kind(**k) == 1 && face(**k) == 1 && [cell(10, 1, 6), cell(11, 1, 6), cell(10, 1, 7)].contains(&k[0])).count();
        assert!(under >= 20, "the floor under the crowns on the ground shows at {under} pixels: no sun ray starts in a run");
        let bad: Vec<_> = rows.iter().filter(|(_, d)| *d > 10).collect();
        assert!(bad.is_empty(), "views where the hardware sun differs from the march at over 10 pixels: {bad:?} (all {rows:?})");
        // The stoppers' shadows are in view: the world without them, same views.
        let mut bare = scene.clone();
        for t in bare.cells.iter_mut() {
            if t.material() == 0 {
                *t = VoxelTexel::default();
            }
        }
        load_leafy(&mut rig, &bare);
        core.rebuild_bricks(&rig.gpu).unwrap();
        let (_, view) = &views()[1];
        let open = mesh_shot(&rig, &mut core, &bare, view, mesh(SunPath::March));
        let shaded = (0..open.surface.len()).filter(|&p| open.surface[p] == march_pics[1].surface[p] && step(&open.rgba, &march_pics[1].rgba, p) > 4).count();
        assert!(shaded >= 50, "the stoppers shade only {shaded} pixels of the floor straight down: the fixture is idle");
        rig.no_errors();
    }

    /// RF-SWITCH 4a (render-feed plan §2.4): **plant shadows land on terrain under the hardware
    /// sun with the plants in no mesh.** The stoppers' world in the volume, its meshes made
    /// from the terrain alone (as the encoder's classes make them: no stop geometry). The app's
    /// sun ([`SunPath::HardwarePlantMarch`]: the terrain traced, then the march over the plant
    /// bricks) draws the march's picture within 10 pixels at every view and says it traced;
    /// the full query ([`SunPath::Hardware`]), with nothing to stop it, loses the shadows.
    /// Rejects a plant march that never runs (shadows gone), and one that stops on terrain the
    /// trace already passed.
    #[test]
    fn plant_shadows_land_on_terrain_under_the_hardware_plant_march() {
        let scene = stoppers();
        let Some((rig, mut core)) = traced_rig(&scene) else { return };
        let mut terrain = scene.clone();
        for t in terrain.cells.iter_mut() {
            if t.material() == 0 {
                *t = VoxelTexel::default();
            }
        }
        let (mut rows, mut lost) = (Vec::new(), 0);
        for (what, view) in views() {
            let march = mesh_shot(&rig, &mut core, &terrain, &view, mesh(SunPath::March));
            let plant_march = mesh_shot(&rig, &mut core, &terrain, &view, mesh(SunPath::HardwarePlantMarch));
            assert!(core.hardware_sun_drawn(), "{what}: the plant march frame did not trace");
            let full = mesh_shot(&rig, &mut core, &terrain, &view, mesh(SunPath::Hardware));
            rows.push((what, differing(&plant_march, &march)));
            lost += differing(&full, &march);
        }
        let bad: Vec<_> = rows.iter().filter(|(_, d)| *d > 10).collect();
        assert!(bad.is_empty(), "views where the plant march differs from the march at over 10 pixels: {bad:?} (all {rows:?})");
        assert!(lost >= 50, "fixture: with no stop geometry the full query loses the plants' shadows at only {lost} pixels");
        rig.no_errors();
    }

    /// WARM-KEY: **the first build of the structures is spread over frames, and the sun is
    /// marched until they are whole.** The same core builds them once all at once (budget 0:
    /// the reference picture and the count of terrain BLASes), then, its structures dropped,
    /// again at one terrain quad a frame: each frame makes at most one terrain BLAS, the chunks
    /// left fall every frame, no frame traces until none is left, the frames' BLASes add up to
    /// the whole build's, and the frame that finishes traces the whole build's picture (within
    /// the 10 pixels the march's comparisons allow); the frames before draw the march's.
    /// Rejects a first build made in one frame, a sun traced against half-built structures (a
    /// TLAS missing chunks: their shadows gone), and a build that never finishes.
    #[test]
    fn the_first_build_is_spread_over_frames_and_the_sun_marches_until_it_is_whole() {
        let scene = stoppers();
        let Some((rig, mut core)) = traced_rig(&scene) else { return };
        let (_, view) = &views()[0];
        core.set_hardware_sun_first_build(0);
        let whole_pic = mesh_shot(&rig, &mut core, &scene, view, mesh(SunPath::Hardware));
        let whole = core.hardware_sun_build().expect("a build");
        assert!(core.hardware_sun_drawn() && whole.pending == 0, "budget 0: whole in one frame ({whole:?})");
        assert!(whole.blas >= 2, "the fixture: at least two chunks with terrain ({whole:?})");
        let march_pic = mesh_shot(&rig, &mut core, &scene, view, mesh(SunPath::March));

        core.reset_hardware_sun();
        core.set_hardware_sun_first_build(1);
        let (mut made, mut left, mut frames) = (0, usize::MAX, 0);
        loop {
            let pic = mesh_shot(&rig, &mut core, &scene, view, mesh(SunPath::Hardware));
            let b = core.hardware_sun_build().expect("a build");
            frames += 1;
            assert!(frames <= whole.blas + 8, "the first build does not end ({b:?})");
            assert!(b.blas <= 1, "frame {frames}: {} terrain BLASes at one quad a frame", b.blas);
            assert!(b.pending < left, "frame {frames}: the chunks left did not fall ({} after {left})", b.pending);
            made += b.blas;
            left = b.pending;
            if left > 0 {
                assert!(!core.hardware_sun_drawn(), "frame {frames}: traced against half-built structures ({left} chunks left)");
                assert!(differing(&pic, &march_pic) <= 10, "frame {frames}: not the march's picture while building");
            } else {
                assert!(core.hardware_sun_drawn(), "the frame that finished did not trace");
                assert!(differing(&pic, &whole_pic) <= 10, "the finished structures' picture is not the whole build's");
                break;
            }
        }
        eprintln!("first build at one quad a frame: {frames} frames, {made} terrain BLASes (all at once: 1 frame, {})", whole.blas);
        assert!(frames >= 2, "the build was not spread ({frames} frame)");
        assert_eq!(made, whole.blas, "the frames' terrain BLASes against the whole build's");
        rig.no_errors();
    }

    /// STEP4-MEASURE: **the timing-only terrain sun traces the terrain alone.** The stoppers'
    /// world in the volume, its meshes from the terrain alone (as the app's are under the
    /// render feed). [`SunPath::HardwareTerrain`] compiles on its first frame and says it
    /// traced. Taking casters away only adds light: against the app's sun (the terrain, then
    /// the plant march) it is darker at no more than 10 pixels over all views, and lighter at
    /// 50 or more (the plants' shadows gone). The terrain pillars' shadows stay: it is darker
    /// than the march of the world with no stamped cells at no more than 10 pixels where
    /// that world shows the same surface. Rejects a terrain sun that falls back to the march
    /// (its pipelines never compiled), still marches the plant bricks, or drops terrain.
    #[test]
    fn the_terrain_sun_traces_the_terrain_alone() {
        let scene = stoppers();
        let Some((mut rig, mut core)) = traced_rig(&scene) else { return };
        let mut terrain = scene.clone();
        for t in terrain.cells.iter_mut() {
            if t.material() == 0 {
                *t = VoxelTexel::default();
            }
        }
        let lum = |s: &Shot, p: usize| -> i32 { (0..3).map(|c| i32::from(s.rgba[4 * p + c])).sum() };
        let (mut darker, mut lighter) = (0, 0);
        let mut alones = Vec::new();
        for (what, view) in views() {
            let alone = mesh_shot(&rig, &mut core, &terrain, &view, mesh(SunPath::HardwareTerrain));
            assert!(core.hardware_sun_drawn(), "{what}: the terrain sun's frame did not trace");
            let app = mesh_shot(&rig, &mut core, &terrain, &view, mesh(SunPath::HardwarePlantMarch));
            darker += (0..alone.surface.len()).filter(|&p| lum(&alone, p) + 4 < lum(&app, p)).count();
            lighter += (0..alone.surface.len()).filter(|&p| lum(&alone, p) > lum(&app, p) + 4).count();
            alones.push(alone);
        }
        assert!(darker <= 10, "the terrain sun is darker than the app's sun at {darker} pixels: it adds shade");
        assert!(lighter >= 50, "the terrain sun is lighter than the app's sun at only {lighter} pixels: it still marches the plants");
        let mut bare = scene.clone();
        for t in bare.cells.iter_mut() {
            if t.material() == 0 {
                *t = VoxelTexel::default();
            }
        }
        load_leafy(&mut rig, &bare);
        core.rebuild_bricks(&rig.gpu).unwrap();
        let mut lost_terrain = 0;
        for ((_, view), alone) in views().into_iter().zip(&alones) {
            let open = mesh_shot(&rig, &mut core, &bare, &view, mesh(SunPath::March));
            lost_terrain += (0..open.surface.len()).filter(|&p| open.surface[p] == alone.surface[p] && lum(alone, p) > lum(&open, p) + 4).count();
        }
        assert!(lost_terrain <= 10, "the terrain sun is lighter than the bare world's march at {lost_terrain} pixels: it drops terrain shadows");
        rig.no_errors();
    }

    /// An edit that changes only stamped cells rebuilds no terrain BLAS (a stamped cell is
    /// never terrain, so no terrain quad depends on it) but does rebuild the stop geometry of
    /// the chunks it touches; a terrain dig rebuilds a terrain BLAS; and after both, the traced
    /// picture is still the march's within 10 pixels. Rejects a terrain BLAS keyed on the whole
    /// chunk mesh (stamped quads included), a stop geometry left stale by an edit, and
    /// structures that stop following the meshes after the first build.
    #[test]
    fn a_stamped_only_edit_rebuilds_no_terrain_blas_and_the_trace_follows_edits() {
        let a = stoppers();
        let Some((mut rig, mut core)) = traced_rig(&a) else { return };
        let (_, view) = &views()[0];
        let _ = mesh_shot(&rig, &mut core, &a, view, mesh(SunPath::Hardware));
        assert!(core.hardware_sun_drawn() && core.hardware_sun_build().is_some_and(|b| b.built), "the first hardware frame built the structures");

        // Stamped cells only: a canopy cell goes, a trunk cell is added, a sprout becomes a log.
        let mut b = a.clone();
        b.cells[idx(21, 7, 12)] = VoxelTexel::default();
        stamp(&mut b, 22, 2, 12, PART_TRUNK, 0, 0.0);
        stamp(&mut b, 24, 2, 9, PART_LOG, 0, 0.0);
        load_leafy(&mut rig, &b);
        core.update_tiles(&rig.gpu, &[TileBox { x: 20..26, z: 8..14 }]).unwrap();
        let remesh = core.sync_meshes(&rig.gpu, &rig.r, &b.cells).unwrap().expect("a sync");
        assert!(remesh.chunks > 0, "the stamped edit remeshed nothing");
        let sync = core.hardware_sun_sync(&rig.gpu).unwrap().expect("structures to sync");
        assert_eq!(sync.blas, 0, "a stamped-only edit rebuilt {} terrain BLASes ({sync:?})", sync.blas);
        assert!(sync.stop_blas >= 1, "the stamped edit rebuilt no stop geometry ({sync:?})");

        // Terrain: a floor cell dug.
        let mut c = b.clone();
        c.cells[idx(12, 1, 12)] = VoxelTexel::default();
        load_leafy(&mut rig, &c);
        core.update_tiles(&rig.gpu, &[TileBox { x: 12..13, z: 12..13 }]).unwrap();
        core.sync_meshes(&rig.gpu, &rig.r, &c.cells).unwrap();
        let sync = core.hardware_sun_sync(&rig.gpu).unwrap().expect("structures to sync");
        assert!(sync.blas >= 1, "a dig rebuilt no terrain BLAS ({sync:?})");

        for (what, view) in views() {
            let march = mesh_shot(&rig, &mut core, &c, &view, mesh(SunPath::March));
            let hw = mesh_shot(&rig, &mut core, &c, &view, mesh(SunPath::Hardware));
            let d = differing(&hw, &march);
            assert!(d <= 10, "{what}: after the edits the hardware sun differs from the march at {d} pixels");
        }
        rig.no_errors();
    }
}
