//! FAR-TESTS (independent, device): `light.fine_sun` (`CoreLook::fine_sun`).
//!
//! Requirements: `hardware` takes the fine models' direct sun from the terrain's hardware ray
//! query, and is only meaningful where the sun is traced in hardware; anywhere else (a sun
//! that is not traced, a device without ray queries) it draws what `march` draws and does not
//! fail. Where it is meaningful it must give the same sun answer as the march: a fine model in
//! a terrain wall's shadow at midday is shaded, the same model in the open is lit.
//!
//! The scene: the floor, a terrain wall 10 high at x 24..26 across z 2..22, the fixture's sun
//! (toward it: +x, up, -z). A 2 x 2 x 2 fine box's top at (21, 4, 11) is in the wall's shadow
//! (its sun ray reaches x 24 at y 9.3, under the wall's top at 12); at (9, 4, 11) it is in the
//! open (the ray passes x 24 at y 30). Brightness is judged against the same frame without
//! the box (the pixel must change: it shows the box) and between the two places, never a
//! pinned value. GPU only; skips without an adapter, and the traced cases without `rtx` or a
//! device with ray queries.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, FineSun, SunPath};

/// The floor's top (bedrock at y 0, soil at y 1).
const G: f32 = 2.0;
const SHADED: [f32; 3] = [20.0, G, 10.0];
const OPEN: [f32; 3] = [8.0, G, 10.0];

/// A solid 2 x 2 x 2 box at quarter-voxel fine voxels, one level.
fn box2() -> Model {
    let cells = (0..8).flat_map(|x| (0..8).flat_map(move |y| (0..8).map(move |z| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: "box".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.8, 0.8, 0.8], emit: None }],
    )
    .unwrap()
}

/// The box spanning `at .. at + (2, 2, 2)` (a quarter turn lays its x and z along the world's).
fn placed(at: [f32; 3]) -> Vec<FineInstance> {
    vec![FineInstance { key: 1, model: 0, place: FinePlace::Building { pos: at, heading: std::f32::consts::FRAC_PI_2 } }]
}

fn now() -> LodLook {
    LodLook { fade_s: 0.0, ..LodLook::default() }
}

fn walled() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 24..26 {
        for z in 2..22 {
            for y in 2..12 {
                s.solid(x, y, z, 2);
            }
        }
    }
    s
}

/// Straight down over the box's two places and the wall.
fn view() -> CoreView {
    CoreCamera::orthographic([16.0, G, 12.0], 0.0, PITCH_MAX, 28.0).view(PIC)
}

#[cfg(feature = "rtx")]
fn lum(shot: &Shot, p: usize) -> i32 {
    shot.rgba[4 * p..4 * p + 3].iter().map(|&c| i32::from(c)).sum()
}

/// The pixel of the box's top middle when it stands at `at`.
#[cfg(feature = "rtx")]
fn top_of(v: &CoreView, at: [f32; 3]) -> usize {
    let q = v.project([at[0] + 1.0, at[1] + 2.0, at[2] + 1.0], PIC).expect("the box's top projects");
    assert!(q[0] >= 0.0 && q[1] >= 0.0 && (q[0] as u32) < PIC.0 && (q[1] as u32) < PIC.1, "the box's top {q:?} is off the picture");
    q[1] as usize * PIC.0 as usize + q[0] as usize
}

fn shoot(rig: &Rig, core: &mut RenderCore, scene: &Scene, look: CoreLook) -> Shot {
    if matches!(look.primary, super::super::Primary::Mesh { .. }) {
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    }
    rig.shot(core, &view(), look)
}

/// The same frames under `march` and `hardware` with `look`'s sun, box in each place: the two
/// pictures are byte for byte the same (and the box is drawn, so they are not both empty).
fn same_as_march(rig: &mut Rig, core: &mut RenderCore, scene: &Scene, look: CoreLook, what: &str) {
    core.set_fine_instances(vec![], now(), Some(0));
    let bare = shoot(rig, core, scene, look);
    for at in [SHADED, OPEN] {
        core.set_fine_instances(placed(at), now(), Some(0));
        let march = shoot(rig, core, scene, CoreLook { fine_sun: FineSun::March, ..look });
        let hardware = shoot(rig, core, scene, CoreLook { fine_sun: FineSun::Hardware, ..look });
        let again = shoot(rig, core, scene, CoreLook { fine_sun: FineSun::March, ..look });
        let differ = |a: &Shot, b: &Shot| (0..a.surface.len()).filter(|&p| step(&a.rgba, &b.rgba, p) > 0).count();
        assert!(differ(&march, &bare) > 0, "fixture, {what}: the box at {at:?} changes nothing");
        assert_eq!(differ(&march, &again), 0, "fixture, {what}: two march frames differ");
        assert_eq!(differ(&hardware, &march), 0, "{what}: box at {at:?}: `hardware` without a traced sun draws otherwise than `march`");
        rig.no_errors();
    }
}

/// **Without a hardware-traced sun, `hardware` draws the march picture and does not fail.**
/// On a device opened without ray queries (the hardware sun asked for and not there), and
/// on the default cached sun, the march, and the ray primary. Rejects a switch that swaps
/// pipelines or bindings whenever it is set, and one that fails where the trace is missing.
#[test]
fn fine_sun_hardware_without_a_traced_sun_draws_the_march_picture() {
    let Some(mut rig) = rig() else { return };
    let scene = walled();
    rig.load(&scene);
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![box2()], ..Default::default() })).unwrap();
    for (what, look) in [
        ("no ray queries, hardware sun asked", CoreLook { sun: SunPath::HardwarePlantMarch, ..CoreLook::four_samples() }),
        ("cached sun", CoreLook::four_samples()),
        ("marched sun", CoreLook { sun: SunPath::March, ..CoreLook::four_samples() }),
        ("ray primary", CoreLook::default()),
    ] {
        same_as_march(&mut rig, &mut core, &scene, look, what);
        assert!(!core.hardware_sun_drawn(), "fixture, {what}: the frame traced");
    }
}

/// The hardware sun (`--features rtx`, a device with ray queries).
#[cfg(feature = "rtx")]
mod traced {
    use super::*;
    use crate::wgpu_backend::allow_ray_queries;
    use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;

    fn traced_rig() -> Option<Rig> {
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
        let p = params();
        let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
        let target = Headless::new(&gpu, &r).expect("headless target");
        Some(Rig { gpu, r, target, key: 0 })
    }

    fn traced_core(rig: &Rig) -> RenderCore {
        let mut core = rig.core();
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
        core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![box2()], ..Default::default() })).unwrap();
        core
    }

    /// A tuft at y=2 is shaded by the wall. A second painted shelf high
    /// enough to clear the wall must never lend its sunlight to this tuft.
    #[test]
    fn meadow_sun_matches_the_fragment_trace_when_the_painted_shelf_changes() {
        use crate::wgpu_backend::render_core::meadow::GroundPaint;
        let Some(mut rig) = traced_rig() else { return };
        let scene = walled();
        rig.load(&scene);
        let mut core = traced_core(&rig);
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
        let model = Model::build(
            &ModelSpec { name: "tuft".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
            Grid::from_cells((0..4).flat_map(|x| (0..4).map(move |z| ([x, 0, z], 0, 0)))),
            vec![Colour { base: [0.9, 0.1, 0.7], emit: None }],
        ).unwrap();
        core.set_fine_models(&rig.gpu, vec![model]).unwrap();
        let v = CoreCamera::orthographic([20.5, G, 10.5], 0.0, PITCH_MAX, 8.0).view(PIC);
        let look = CoreLook { sun: SunPath::HardwarePlantMarch, fine_sun: FineSun::Hardware, ..CoreLook::four_samples() };
        let low = GroundPaint { site: [20, 1, 10], rgba: 0xff338833 };
        let high = GroundPaint { site: [20, 9, 10], ..low };
        // Still air lets the same paint draw with the table disabled.
        core.set_meadow(&rig.gpu, &[low], Some(0.0), false).unwrap();
        let bare = rig.shot(&mut core, &v, look);
        let place = FinePlace::Meadow { pos: SHADED, layered: true, still: false };
        core.set_fine_instances(vec![FineInstance { key: 1, model: 0, place }], now(), Some(0));
        let reference = rig.shot(&mut core, &v, look);
        let centre = ((PIC.1 / 2) * PIC.0 + PIC.0 / 2) as usize;
        assert!(step(&bare.rgba, &reference.rgba, centre) > 0, "missing tuft");
        for paint in [&[low][..], &[low, high], &[low]] {
            core.set_meadow(&rig.gpu, paint, Some(0.0), true).unwrap();
            let frame = rig.shot(&mut core, &v, look);
            assert!(core.hardware_sun_drawn());
            assert_eq!(step(&reference.rgba, &frame.rgba, centre), 0);
        }
        rig.no_errors();
    }

    /// **Under the hardware-traced sun, a fine box in a wall's shadow is shaded and in the open
    /// lit, under `march` and under `hardware` alike**, for the full trace and the app's
    /// (terrain traced, plants marched), each frame saying it traced, and `hardware` building
    /// its own pipelines (so its answer is the hardware ray's, not the march's again).
    /// Rejects a hardware `rcSun` that misses the terrain (the shaded top lit), one that hits
    /// the box itself or starts under its face (the open top dark), and a switch that never
    /// leaves the march.
    #[test]
    fn a_fine_box_in_a_walls_shadow_is_shaded_under_both_fine_sun_modes() {
        let Some(mut rig) = traced_rig() else { return };
        let scene = walled();
        rig.load(&scene);
        let v = view();
        let (ps, po) = (top_of(&v, SHADED), top_of(&v, OPEN));
        for (sname, sun) in [("full trace", SunPath::Hardware), ("app", SunPath::HardwarePlantMarch)] {
            for mode in [FineSun::March, FineSun::Hardware] {
                let what = format!("{sname}, fine_sun {mode:?}");
                let mut core = traced_core(&rig);
                let look = CoreLook { sun, fine_sun: mode, ..CoreLook::four_samples() };
                core.set_fine_instances(vec![], now(), Some(0));
                let bare = shoot(&rig, &mut core, &scene, look);
                core.set_fine_instances(placed(SHADED), now(), Some(0));
                let shaded = shoot(&rig, &mut core, &scene, look);
                assert!(core.hardware_sun_drawn(), "{what}: the frame did not trace");
                core.set_fine_instances(placed(OPEN), now(), Some(0));
                let open = shoot(&rig, &mut core, &scene, look);
                assert!(core.hardware_sun_drawn(), "{what}: the frame did not trace");
                assert_eq!(core.fine_hw_sun.is_some(), mode == FineSun::Hardware,
                    "{what}: the hardware fine-sun pipelines are built only for `hardware`");
                assert!(step(&shaded.rgba, &bare.rgba, ps) > 0, "fixture, {what}: pixel {ps} does not show the shaded box");
                assert!(step(&open.rgba, &bare.rgba, po) > 0, "fixture, {what}: pixel {po} does not show the open box");
                let (dark, lit) = (lum(&shaded, ps), lum(&open, po));
                assert!(lit - dark > 24, "{what}: the box's top in the wall's shadow ({dark}) is not darker than in the open ({lit})");
                rig.no_errors();
            }
        }
    }

    /// A fine plant and an animal, both on x=21.5. The wall at x=24 intercepts
    /// both rays below y=10, even with the lift off the plant's cap. Check the
    /// visible surfaces too, so a missing receiver cannot pass as a shadow.
    #[test]
    fn hybrid_and_hardware_receivers_follow_the_current_wall_and_depth() {
        use crate::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};
        use crate::wgpu_backend::render_core::FigureSun;

        let Some(mut rig) = traced_rig() else { return };
        let mut open = Scene::empty();
        for x in 19..24 {
            for z in 9..16 { open.solid(x, 1, z, 3); }
        }
        let mut wall = walled();
        for scene in [&mut open, &mut wall] {
            for x in 16..19 {
                for z in 9..16 { scene.solid(x, 20 - x, z, 2); }
            }
        }
        // Grow from one occupied chunk to both layers across the map. These
        // distant rocks force a replacement, clear of the two rays and camera.
        for x in [1, 17, 38] {
            for z in [1, 22] { wall.solid(x, 17, z, 2); }
        }
        let animal = [21.5, G, 14.5];
        assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
        let a = FigureTile {
            first: 0, count: 1, pos: animal, palette: 0, pose: [0.; 4], bones: None,
            axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], centre: [0., 0.5, 0.], radius: 1.,
        };
        rig.r.set_figures(FigureFrame {
            figures: vec![FigureInstance { id: 7, a, b: None, weight_b: 0., alpha: 1., highlight: 0. }],
            palette: vec![PaletteEntry { base: [0.8; 3], emit: None }],
            ..Default::default()
        });
        rig.load(&open);
        let hybrid = CoreLook {
            sun: SunPath::Raster { terrain_ray: true, coarse: false, small: true, draw_only: false },
            fine_sun: FineSun::March, figure_sun: FigureSun::PerCube, water: false, haze: false,
            ..CoreLook::four_samples()
        };
        let hardware = CoreLook { sun: SunPath::HardwareTerrain, fine_sun: FineSun::Hardware, ..hybrid };
        let mut core = rig.core();
        let pipes = RtxPipelines::build_for(&rig.gpu, core.mesh_pipelines(), &[hybrid.hardware_sun_mode().unwrap()]).unwrap();
        core.set_hardware_sun(&rig.gpu, pipes).unwrap();
        core.set_hardware_sun_first_build(0);
        core.set_counting(&rig.gpu, true);
        core.sync_meshes(&rig.gpu, &rig.r, &open.cells).unwrap();
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![box2()], ..Default::default() })).unwrap();
        let place = FinePlace::Plant { root: [20., G, 9.], quarter: 0, plant: None, exponent: 1., top: 2. };
        core.set_fine_instances(vec![FineInstance { key: 1, model: 0, place }], now(), Some(0));

        let draw = |rig: &Rig, core: &mut RenderCore, look: CoreLook, size, label: &str| {
            let v = CoreCamera::orthographic([21.5, G, 12.5], 0., PITCH_MAX, 8.).view(size);
            assert_eq!(core.ready_look(look).sun, look.sun, "{label}: shadow fallback");
            let (rgba, _) = core.render(&rig.gpu, &rig.r, &v, look, size).unwrap();
            let shot = Shot { rgba, surface: core.read_surface(&rig.gpu).unwrap() };
            assert_eq!(core.hardware_sun_drawn(), look.sun.hardware(), "{label}: trace");
            rig.no_errors();
            [([21.5, 4., 10.5], u32::MAX), (add(animal, [0., 1., 0.]), 0)].map(|(top, id)| {
                let [x, y, _] = v.project(top, size).unwrap();
                let p = y as usize * size.0 as usize + x as usize;
                let key = shot.surface[p];
                assert_eq!((kind(key), key[0]), (3, id), "{label}: receiver at {top:?}");
                lum(&shot, p)
            })
        };
        let lit = draw(&rig, &mut core, hybrid, PIC, "open");
        let reused = draw(&rig, &mut core, hybrid, PIC, "unchanged");
        rig.load(&wall);
        core.rebuild_bricks(&rig.gpu).unwrap();
        core.sync_meshes(&rig.gpu, &rig.r, &wall.cells).unwrap();
        let build = core.hardware_sun_sync(&rig.gpu).unwrap().unwrap();
        assert!(build.tlas_recreated, "fixture must replace the terrain structure: {build:?}");
        let edited = draw(&rig, &mut core, hybrid, PIC, "first after replacement");
        core.reset_hardware_sun();
        let dark = draw(&rig, &mut core, hybrid, PIC, "fresh shadow");
        // Classify each cap by its own lit/shaded midpoint. Require more than
        // quantisation noise (a few RGB codes) between the two references.
        let check = |label: &str, got: [i32; 2], shaded: bool| {
            for i in 0..2 {
                let delta = lit[i] - dark[i];
                let want = if shaded { dark[i] } else { lit[i] };
                assert!(delta > 9 && 2 * (got[i] - want).abs() < delta,
                    "{label}: [plant, animal] {got:?}, open {lit:?}, shadow {dark:?}");
            }
        };
        check("unchanged", reused, false);
        check("first after replacement", edited, true);
        // Eight pixels per voxel. The widened frame moves both caps right
        // 28 pixels, onto x=25 in the old depth image, inside the wall.
        let wide = (152, 64);
        let both = CoreLook { fine_sun: FineSun::Hardware, ..hybrid };
        check("resized hybrid", draw(&rig, &mut core, both, wide, "resized hybrid"), true);
        assert_eq!(core.work_counts(&rig.gpu).unwrap().figure_cube_suns, 0, "hybrid takes precedence");
        check("hardware", draw(&rig, &mut core, hardware, wide, "hardware"), true);
        assert_eq!(core.work_counts(&rig.gpu).unwrap().figure_cube_suns, 1, "one body cube");
        let counted = CoreLook { figure_sun: FigureSun::March, ..hardware };
        check("counted", draw(&rig, &mut core, counted, wide, "counted"), true);
        assert!(core.work_counts(&rig.gpu).unwrap().figure_suns > 0, "body fragments query the sun");
        let march = CoreLook { sun: SunPath::March, ..counted };
        check("march", draw(&rig, &mut core, march, wide, "march"), true);
        rig.load(&open);
        core.rebuild_bricks(&rig.gpu).unwrap();
        core.sync_meshes(&rig.gpu, &rig.r, &open.cells).unwrap();
        check("wall gone", draw(&rig, &mut core, both, wide, "wall gone"), false);
    }

    /// **On a hardware-capable core, `hardware` with a sun that is not traced draws the march
    /// picture** (the cached sun and the march on the mesh primary, a hardware sun asked of
    /// the ray primary, which does not trace).
    #[test]
    fn on_a_traced_core_fine_sun_hardware_with_an_untraced_sun_draws_the_march_picture() {
        let Some(mut rig) = traced_rig() else { return };
        let scene = walled();
        rig.load(&scene);
        let mut core = traced_core(&rig);
        for (what, look) in [
            ("cached sun", CoreLook::four_samples()),
            ("marched sun", CoreLook { sun: SunPath::March, ..CoreLook::four_samples() }),
            ("ray primary, hardware sun asked", CoreLook { sun: SunPath::Hardware, ..CoreLook::default() }),
        ] {
            same_as_march(&mut rig, &mut core, &scene, look, what);
            assert!(!core.hardware_sun_drawn(), "fixture, {what}: the frame traced");
        }
    }
}
