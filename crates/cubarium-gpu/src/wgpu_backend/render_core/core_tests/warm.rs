//! WARM-TESTS: independent checks of the render core's pipelines compiled ahead of need
//! (RCG-WARM, WARM-LIFE): `CorePipelines::build` / `fits` / `RenderCore::with_pipelines`.
//! Oracles come from the contract, not from recorded pictures:
//! - the app's warm-up compiles for a small world and hands the result to the real one, so
//!   pipelines built for one world size must fit and draw any other world of the same
//!   device, effect switches and plant drawing exactly as `RenderCore::new` does (same
//!   compiled code, same inputs: the same bytes);
//! - they must be refused (and `with_pipelines` must error) for another effect set, another
//!   plant drawing, or another device's world layout;
//! - the first frame through `with_pipelines` creates no pipeline or shader module (wgpu's
//!   live object counters, so only with the `counters` feature; skipped, with a note,
//!   without it).
//!
//! A child of `core_tests`, sharing its rig, scenes and readbacks. GPU tests skip without an
//! adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::figures::{FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry, CLASS_NONE};
use crate::plants::{PlantMotion, PlantRec, SETTLED, pack_cell};
use crate::wgpu_backend::render_core::{CorePipelines, FineScene};

/// A renderer of `p` on `gpu` with a headless target, one walk frame drawn over an empty
/// floor (so `with_pipelines` finds its world inputs and any refusal is the misfit alone).
fn drawn(gpu: &Gpu, p: VoxelParams) -> (VoxelRenderer, Headless) {
    let mut r = VoxelRenderer::new(gpu, p, &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let mut t = Headless::new(gpu, &r).expect("headless target");
    let (w, h, d) = (p.width, p.height, p.depth);
    let mut cells = vec![VoxelTexel::default(); (w * h * d) as usize];
    for z in 0..d {
        for x in 0..w {
            cells[VoxelStaging::index(w, h, x, 0, z)] = VoxelTexel::pack(1, 0, 0.0, true, 0.0, 0);
        }
    }
    assert!(r.stage([1; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&cells, w, h, d, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.fill(255);
        st.canopy.fill(0);
        st.glow.fill(0);
        if let Some(list) = st.plants {
            list.cells.clear();
            list.plants = vec![PlantRec::default()];
        }
    }));
    r.force_look_for_test(crate::weather::noon(&p));
    t.draw(gpu, &mut r, ()).expect("walk frame");
    (r, t)
}

/// The rig's switches on a smaller world (the warm-up's case: it compiles for a small world
/// of the app's config and hands the pipelines to the real one).
fn small(p: VoxelParams) -> VoxelParams {
    VoxelParams { width: 16, height: 12, depth: 12, raster_w: 64, ..p }
}

fn plants_on() -> VoxelParams {
    VoxelParams { plants: Some(PlantMotion::default()), ..params() }
}

const DRY: (u32, u32, u32) = (12, 2, 12);

/// Everything the free camera draws: terrain with a block and a pillar, a pool of free water
/// in a basin, a dry trunk cell the plant pass draws (as a resting model cell), and one
/// animal in the open.
fn everything(rig: &mut Rig) {
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
    let tile = FigureTile {
        first: 0,
        count: 1,
        pos: [26.5, 2.0, 8.5],
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        centre: [0.0, 0.5, 0.0],
        radius: 1.0,
        pose: [0.0; 4],
        palette: 0,
        bones: None,
    };
    rig.r.set_figures(FigureFrame {
        figures: vec![FigureInstance { id: 1, a: tile, b: None, weight_b: 0.0, alpha: 1.0, highlight: 0.0 }],
        palette: vec![PaletteEntry { base: [0.7, 0.1, 0.03], emit: None }],
        ..Default::default()
    });
    let mut s = Scene::empty().floor();
    for y in 2..9 {
        s.solid(6, y, 6, 2);
    }
    // A basin (walls at y 2, x 16..24, z 14..22) holding water at y 2 inside.
    for z in 14..22 {
        for x in 16..24 {
            if x == 16 || x == 23 || z == 14 || z == 21 {
                s.solid(x, 2, z, 2);
            } else {
                s.cells[idx(x, 2, z)] = VoxelTexel::pack(0, 0, 0.8, false, 0.0, 0);
                s.sky[idx(x, 2, z)] = 255;
            }
        }
    }
    s.part(DRY.0, DRY.1, DRY.2, PART_TRUNK);
    rig.key += 1;
    let p = rig.r.params();
    let still = pack_cell([DRY.0, DRY.1, DRY.2], 0, 0.0, false, SETTLED, 0);
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&s.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&s.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        st.styles[1] = VoxelStyle::new([0.7, 0.2, 0.1], [0.7, 0.2, 0.1], [0.7, 0.2, 0.1]);
        let list = st.plants.expect("the plant pass's list");
        list.cells = vec![still];
        list.plants = vec![PlantRec::default()];
    }));
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

fn plants_rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = plants_on();
    let r = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// An oblique perspective view over the whole fixture (pillar, basin, trunk, animal).
fn over_all() -> CoreView {
    CoreCamera::perspective([20.0, 3.0, 12.0], 20.0, 40.0, 35.0, 45.0).view(PIC)
}

/// **Pipelines compiled for another world size draw this one exactly as `new` does**, with
/// every pass on (core, sky, life with the plant pass, water). The pipelines come from a
/// renderer of a smaller world that is destroyed before they are used, as the warm-up's
/// are. The passes are checked to be in the picture (turning water or life off changes it),
/// so the equality covers them.
#[test]
fn render_core_pipelines_from_a_smaller_world_draw_the_same_frame_as_new() {
    let Some(mut rig) = plants_rig() else { return };
    let pipes = {
        let (mut other, mut t) = drawn(&rig.gpu, small(plants_on()));
        let pipes = CorePipelines::build(&rig.gpu, other.world_layout(), &other.params()).expect("core pipelines");
        assert!(pipes.fits(&rig.r), "a smaller world of the same device and switches is fitted");
        t.destroy(&rig.gpu);
        other.destroy(&rig.gpu);
        pipes
    };
    everything(&mut rig);
    let view = over_all();
    let look = CoreLook::default();
    assert!(look.life && look.water, "the default look draws life and water");

    let mut warm = RenderCore::with_pipelines(&rig.gpu, &rig.r, &pipes).expect("core from warm pipelines");
    let mut cold = RenderCore::new(&rig.gpu, &rig.r).expect("core compiling its own");
    assert!(warm.sky_look().on && cold.sky_look().on, "the sky passes are on by default");
    let a = rig.shot(&mut warm, &view, look);
    let b = rig.shot(&mut cold, &view, look);
    let differing = a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)).filter(|(x, y)| x != y).count();
    assert_eq!(differing, 0, "{differing} pixels differ between the warm and the compiled core");
    assert!(a.surface == b.surface, "the surface outputs differ");

    // The fixture exercises the passes the equality claims to cover.
    let kinds: std::collections::BTreeSet<u32> = a.surface.iter().map(|s| kind(*s)).collect();
    assert!(kinds.contains(&3), "an animal pixel is in the picture: kinds {kinds:?}");
    let dry = rig.shot(&mut warm, &view, CoreLook { water: false, ..look });
    assert!(dry.rgba != a.rgba, "the water pass changes the picture");
    let lifeless = rig.shot(&mut warm, &view, CoreLook { life: false, ..look });
    assert!(lifeless.rgba != a.rgba, "the life passes change the picture");
    let first = &a.rgba[0..4];
    assert!(a.rgba.chunks_exact(4).any(|p| p != first), "the picture is not one flat colour");
    rig.no_errors();
}

/// **`fits` refuses another effect set or another plant drawing, and `with_pipelines` errors
/// on each**; another world size alone (one world layout on the device) is fitted. Another
/// device's layout is the defect below.
#[test]
fn render_core_pipelines_fit_only_the_same_layout_switches_and_plant_drawing() {
    let Some(rig) = rig() else { return };
    let base = params();
    let pipes = CorePipelines::build(&rig.gpu, rig.r.world_layout(), &base).expect("core pipelines");
    assert!(pipes.fits(&rig.r), "they fit the renderer they were built for");
    assert_eq!(pipes.plant_models(), false);
    assert_eq!(pipes.spec(), CorePipelines::spec_of(&base));

    let other_effects = VoxelParams {
        effects: crate::sunvis::Effects { shadows: !base.effects.shadows, ..base.effects },
        ..base
    };
    assert_ne!(CorePipelines::spec_of(&other_effects), CorePipelines::spec_of(&base), "the fixture: a different effect set");
    let cases = [("another world size", small(base), true), ("another effect set", other_effects, false), ("plants drawn as models", plants_on(), false)];
    for (what, p, fit) in cases {
        let (mut r, mut t) = drawn(&rig.gpu, p);
        assert_eq!(r.world_layout() == rig.r.world_layout(), true, "{what}: the world layout is shared on the device");
        assert_eq!(pipes.fits(&r), fit, "{what}: fits");
        let made = RenderCore::with_pipelines(&rig.gpu, &r, &pipes);
        assert_eq!(made.is_ok(), fit, "{what}: with_pipelines {}", made.as_ref().err().map_or(String::new(), |e| format!("{e:#}")));
        t.destroy(&rig.gpu);
        r.destroy(&rig.gpu);
    }

    rig.no_errors();
}

/// Fixed in MESH-PRIMARY (`Gpu::id`, checked by `fits`). Was a DEFECT (WARM-TESTS, 2026-10-20): `CorePipelines::fits` (and so `RenderCore::with_pipelines`
/// and the warm store's `core_for`) accepts a renderer on **another device** whose world
/// layout was made in the same order: wgpu compares a `BindGroupLayout` by its id, and ids
/// are numbered per instance, so two devices' layouts made in the same order compare equal across
/// instances (seen here: two `Gpu::open`s, the same switches, `==` is true). The contract is
/// "fit any renderer on the same device"; nothing checks the device. Latent while every
/// renderer that reaches the store shares the app's one device (`warm::shared_gpu`); a window
/// sink (its own device) in a process whose store holds pipelines would be handed another
/// device's pipelines, and `with_pipelines` then panics inside wgpu-core making a bind
/// group ("Cannot get non-existent resource BindGroupLayoutId(10,1)", seen 2026-10-20)
/// instead of returning its misfit error. Repro: the second device's renderer is refused.
#[test]
fn render_core_pipelines_are_refused_for_another_devices_renderer() {
    let Some(rig) = rig() else { return };
    let base = params();
    let pipes = CorePipelines::build(&rig.gpu, rig.r.world_layout(), &base).expect("core pipelines");
    let Ok(second) = Gpu::open() else {
        eprintln!("skipped: no second device");
        return;
    };
    let (r, _t) = drawn(&second, base);
    assert!(!pipes.fits(&r), "another device's renderer is fitted");
    assert!(RenderCore::with_pipelines(&second, &r, &pipes).is_err(), "with_pipelines accepts another device's renderer");
}

/// Live compute pipelines, render pipelines and shader modules on `gpu` (wgpu's counters).
fn live(gpu: &Gpu) -> (isize, isize, isize) {
    let c = gpu.device.get_internal_counters().hal;
    (c.compute_pipelines.read(), c.render_pipelines.read(), c.shader_modules.read())
}

/// **The first free frame through `with_pipelines` compiles nothing**: no compute or render
/// pipeline and no shader module is created between the pipelines being handed over and the
/// first frame read back (plants as models, with the fine layer attached). A cold core made
/// through `new` does create them, so the counters see the core's creations. Counting rather than timing:
/// a warm driver cache can make a compile as quick as a frame, and a count is exact. wgpu
/// counts only with its `counters` feature (`--features counters`); without it this skips.
#[test]
fn render_core_first_frame_through_warm_pipelines_creates_no_pipeline() {
    let Some(mut rig) = plants_rig() else { return };
    let pipes = CorePipelines::build(&rig.gpu, rig.r.world_layout(), &rig.r.params()).expect("core pipelines");
    if live(&rig.gpu).0 == 0 {
        eprintln!("skipped: wgpu counts nothing without the `counters` feature");
        return;
    }
    everything(&mut rig);
    let view = over_all();
    let before = live(&rig.gpu);
    let mut warm = RenderCore::with_pipelines(&rig.gpu, &rig.r, &pipes).expect("core from warm pipelines");
    warm.set_fine(&rig.gpu, &rig.r, Some(FineScene::default())).expect("attach a fine scene");
    let shot = rig.shot(&mut warm, &view, CoreLook::default());
    assert!(shot.surface.iter().any(|s| kind(*s) == 3), "the frame drew the animal (the life passes ran)");
    let after = live(&rig.gpu);
    assert_eq!(after, before, "(compute, render pipelines, shader modules) live before and after the first warm frame");

    let mut cold = RenderCore::new(&rig.gpu, &rig.r).expect("core compiling its own");
    rig.shot(&mut cold, &view, CoreLook::default());
    let compiled = live(&rig.gpu);
    assert!(compiled.0 > after.0, "the counters see `new` compile the core: {after:?} -> {compiled:?}");
    drop((warm, cold));
    rig.no_errors();
}

#[test]
fn map_default_published_core_draws_during_warmup_and_switches_without_compiling() {
    use crate::wgpu_backend::render_core::SunPath;
    let mut rig = plants_rig().expect("GPU for map warm-up");
    everything(&mut rig);
    let pipes = CorePipelines::build_base(&rig.gpu, rig.r.world_layout(), &rig.r.params()).unwrap();
    let mut core = RenderCore::with_pipelines(&rig.gpu, &rig.r, &pipes).unwrap();
    let view = over_all();
    let app = CoreLook::four_samples();
    let traced = CoreLook { sun: SunPath::HardwarePlantMarch, ..app };
    assert!(!core.map_warm_finished());
    assert_eq!(core.ready_look(app).sun, traced.sun);
    let before = rig.shot(&mut core, &view, app);
    assert!(before.rgba == rig.shot(&mut core, &view, traced).rgba);
    pipes.warm_map(&rig.gpu);
    assert_eq!(core.ready_look(app).sun, app.sun);
    let counts = live(&rig.gpu);
    for look in [app, traced, app] {
        rig.shot(&mut core, &view, look);
        assert_eq!(live(&rig.gpu), counts, "the switch allocated a pipeline or shader module");
    }
    rig.no_errors();
}

#[test]
fn map_default_requires_copy_destination_on_the_depth_format() {
    use wgpu::TextureUsages as U;
    let traced = U::RENDER_ATTACHMENT | U::COPY_SRC;
    let side = super::super::fine_sun::MAP;
    assert!(super::super::check_map_support(traced, side).is_err());
    assert!(super::super::check_map_support(traced | U::COPY_DST, side).is_ok());
}
