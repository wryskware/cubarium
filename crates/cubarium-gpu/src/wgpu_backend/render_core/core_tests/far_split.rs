//! FAR-512-TESTS: independent checks of FAR-512's four switches and its counters
//! (`mesh_shade.wgsl` extraPlan / extraJob / extra, `rcore_plant.wgsl` rcPlantPlan /
//! rcPlantJob / rcPlantShade, `life.rs` plant_hw_source and FIGURE_CULL_MARGIN,
//! `figures.rs` Packed::reach, `work_count.rs`).
//!
//! Contract (FAR-512's own words): each switch leaves the picture unchanged, the plants'
//! hardware sun aside, which is the march's within a stated tolerance. A pixel whose jobs
//! find no room shades them itself; an animal is drawn only on laps it can reach in view and
//! never loses one it can. Oracles: the same switch off on the same tiny hand-built world and
//! view (byte for byte), the march (for the hardware sun), hand-worked geometry (where a cell
//! lands) and the counters' documented meanings (whether a fixture overflows the job room).
//! Never recorded pictures. GPU tests skip without an adapter; the hardware sun's skip without
//! ray queries (`cargo nextest run -p cubarium-gpu --features rtx far_split`).
//!
//! A child of `core_tests`, sharing its rig, scenes and readbacks.
#![forbid(unsafe_code)]

use super::*;
use crate::figures::{CLASS_NONE, CLASS_TORSO, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};
use crate::plants::{PlantMotion, PlantRec, SETTLED, pack_cell};
use crate::wgpu_backend::mesh_core::ShadeCap;
use crate::wgpu_backend::render_core::{MESH_4X, Primary, WorkCounts};

/// A frame at `PIC`: the meshes synced from the CPU-side cells first on the mesh primary.
fn frame(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook) -> Shot {
    if matches!(look.primary, super::super::Primary::Mesh { .. }) {
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    }
    rig.shot(core, view, look)
}

/// That frame again with counting on, and its counts; counting off after.
pub(super) fn counted(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook) -> (Shot, WorkCounts) {
    core.set_counting(&rig.gpu, true);
    let shot = frame(rig, core, scene, view, look);
    let counts = core.work_counts(&rig.gpu).expect("work counts");
    core.set_counting(&rig.gpu, false);
    (shot, counts)
}

fn differing(a: &Shot, b: &Shot) -> usize {
    (0..a.surface.len()).filter(|&p| step(&a.rgba, &b.rgba, p) > 0).count()
}

pub(super) fn same_picture(a: &Shot, b: &Shot, what: &str) {
    assert!(a.rgba == b.rgba, "{what}: the pictures differ at {} pixels", differing(a, b));
    assert!(a.surface == b.surface, "{what}: the surfaces differ at {} pixels", (0..a.surface.len()).filter(|&p| a.surface[p] != b.surface[p]).count());
}

pub(super) fn mesh_look() -> CoreLook {
    CoreLook { primary: MESH_4X, aa: Antialias::None, life: false, water: false, ..CoreLook::default() }
}

const PX: u64 = PIC.0 as u64 * PIC.1 as u64;

// --- 1. the extra pass split ---------------------------------------------------------------

/// A world 64 x 16 x 64, deep enough for far views to fall on the ground everywhere: the
/// floor and pillars 1-9 tall of three materials from a fixed LCG, one across the seam.
pub(super) const BIG: (u32, u32, u32) = (64, 16, 64);

fn big_rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams { width: BIG.0, height: BIG.1, depth: BIG.2, raster_w: BIG.0 * 4, raster_h: 320, ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

pub(super) fn big_world() -> Scene {
    let (w, h, d) = BIG;
    let n = (w * h * d) as usize;
    let mut s = Scene { cells: vec![VoxelTexel::default(); n], sky: vec![255; n] };
    let solid = |s: &mut Scene, x: u32, y: u32, z: u32, m: u8| {
        let i = VoxelStaging::index(w, h, x, y, z);
        s.cells[i] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
        s.sky[i] = 0;
    };
    for z in 0..d {
        for x in 0..w {
            solid(&mut s, x, 0, z, 1);
            solid(&mut s, x, 1, z, 3);
        }
    }
    let mut seed = 0x2545_F491u32;
    for i in 0..160 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let (x, z, top) = (if i == 0 { 63 } else { (seed >> 8) % w }, (seed >> 16) % d, 3 + (seed >> 24) % 9);
        for y in 2..top {
            solid(&mut s, x, y, z, 1 + (y % 3) as u8);
        }
    }
    s
}

/// **The split extra pass draws the single pass's picture, with room for every job and past
/// it.** A deep world of pillars on the mesh primary at 4x, through views from near (a texel
/// spans several pixels: few jobs, all fit) to far (a texel is a quarter of a pixel's width:
/// a pixel's four samples meet four texels no neighbour's main texel shares, three jobs a
/// pixel, past the room of 1.5), uncapped, under the default cap and under a cap of two texels
/// (one job a pixel, then borrows or fallbacks past it). Each frame split equals the frame
/// unsplit byte for byte, picture and surface. The counters show each regime is reached (so
/// the equality is not idle): uncapped, the jobs the plan lists are exactly the texels the
/// unsplit pass shades (`shaded`); a view where all fit (`jobs == shaded > 0`); a view whose
/// texels pass the room (`shaded > 1.5 px`), where some pixels still got room (`0 < jobs <=
/// room`) and the rest shaded themselves. Unsplit, no job is made. Rejects a pixel without
/// room that drops its texels or reads another pixel's jobs, a plan whose order or reuse
/// differs from `extra`'s loop (a texel takes another's colour), and a job pass that shades
/// a texel differently.
#[test]
fn the_split_extra_pass_draws_the_single_pass_picture_with_and_past_its_room() {
    let Some(mut rig) = big_rig() else { return };
    let scene = big_world();
    rig.load(&scene);
    let mut core = rig.core();
    let room = (PX * 3).div_ceil(2);
    let views = [
        ("near, straight down", CoreCamera::orthographic([20.0, 4.0, 30.0], 0.0, 90.0, 8.0).view(PIC)),
        ("near, perspective", CoreCamera::perspective([16.0, 4.0, 30.0], 37.0, 40.0, 40.0, 14.0).view(PIC)),
        ("far, straight down", CoreCamera::orthographic([32.0, 2.0, 32.0], 0.0, 90.0, 56.0).view(PIC)),
        ("far, across the seam", CoreCamera::orthographic([0.5, 4.0, 32.0], 143.0, 60.0, 44.0).view(PIC)),
    ];
    let two = ShadeCap { texels: 2, under_px: 1.0e9, any_face: true, plants_under_px: 0.0, classes: true };
    let (mut fits, mut overflows) = (Vec::new(), Vec::new());
    for (what, view) in &views {
        for (cap_name, cap) in [("uncapped", ShadeCap::OFF), ("default cap", ShadeCap::default()), ("cap 2", two)] {
            let at = format!("{what}, {cap_name}");
            core.set_shade_cap(cap);
            core.set_split_extra(false);
            let one = frame(&rig, &mut core, &scene, view, mesh_look());
            let (_, n_one) = counted(&rig, &mut core, &scene, view, mesh_look());
            core.set_split_extra(true);
            let split = frame(&rig, &mut core, &scene, view, mesh_look());
            let (_, n_split) = counted(&rig, &mut core, &scene, view, mesh_look());
            same_picture(&split, &one, &at);
            assert_eq!(n_one.jobs, 0, "{at}: the single pass made {} jobs", n_one.jobs);
            assert!(u64::from(n_split.jobs) <= room, "{at}: {} jobs past the room {room}", n_split.jobs);
            if cap == ShadeCap::OFF {
                let need = u64::from(n_one.shaded);
                // A stale job can cost a shade even though no pixel uses its colour.
                assert_eq!(n_split.shaded, n_one.shaded, "{at}: queued and local shades must cover each extra texel once");
                eprintln!("{at}: {need} texels shaded unsplit, {} jobs split (room {room})", n_split.jobs);
                if need <= room {
                    assert_eq!(n_split.jobs, n_one.shaded, "{at}: {} texels to shade, all fit the room {room}, but {} jobs", need, n_split.jobs);
                    if need > 0 {
                        fits.push(at.clone());
                    }
                } else {
                    assert!(n_split.jobs > 0 && n_split.jobs < n_one.shaded, "{at}: {need} texels past the room {room}, {} jobs", n_split.jobs);
                    overflows.push(at.clone());
                }
            }
        }
    }
    assert!(!fits.is_empty(), "no uncapped view had jobs that all fit: the fitting case is idle");
    assert!(!overflows.is_empty(), "no uncapped view passed the job room: the fallback is idle");
    rig.no_errors();
}

/// **VRAM: the job room in the core's targets grows to what the frames ask for, and the
/// picture never changes.** The deep pillar world near and straight down, uncapped (every
/// listed texel a job, all within today's room). The reference is the split off. With the
/// room started at 16 jobs (fewer than the view asks for), the first split frame passes it,
/// its count read back as it is submitted grows the room to half again what it asked, and
/// from the next frame every job fits (`jobs == shaded`); every frame is the reference's byte
/// for byte, picture and surface. Rejects a room that does not follow the count, a resized
/// job buffer the extra pass does not rebind (the picture or a validation error), and a
/// count that is never read back.
#[test]
fn the_extra_job_room_grows_to_what_frames_ask_for_and_the_picture_never_changes() {
    let Some(mut rig) = big_rig() else { return };
    let scene = big_world();
    rig.load(&scene);
    let mut core = rig.core();
    core.set_shade_cap(ShadeCap::OFF);
    core.set_split_extra(false);
    let today = (PX * 3).div_ceil(2);
    // The first of the split test's views whose jobs pass the start but fit today's room.
    let (view, one, need) = [
        CoreCamera::orthographic([20.0, 4.0, 30.0], 0.0, 90.0, 8.0).view(PIC),
        CoreCamera::perspective([16.0, 4.0, 30.0], 37.0, 40.0, 40.0, 14.0).view(PIC),
        CoreCamera::orthographic([0.5, 4.0, 32.0], 143.0, 60.0, 44.0).view(PIC),
        CoreCamera::orthographic([32.0, 2.0, 32.0], 0.0, 90.0, 56.0).view(PIC),
    ]
    .into_iter()
    .find_map(|view| {
        frame(&rig, &mut core, &scene, &view, mesh_look());
        let (one, n_one) = counted(&rig, &mut core, &scene, &view, mesh_look());
        let need = u64::from(n_one.shaded);
        eprintln!("{need} jobs asked (today's room {today})");
        (need > 16 && need <= today).then_some((view, one, need))
    })
    .expect("no view asks for more jobs than the start and fewer than today's room");
    core.set_split_extra(true);
    core.mesh.as_mut().unwrap().restart_job_room(16);
    let held = |core: &RenderCore| core.mesh.as_ref().unwrap().job_room_held().unwrap();
    let (first, n_first) = counted(&rig, &mut core, &scene, &view, mesh_look());
    same_picture(&first, &one, "the first frame, past its room of 16");
    assert_eq!(held(&core), 16, "the first frame's room is the start");
    assert!(u64::from(n_first.jobs) <= 16, "{} jobs in a room of 16", n_first.jobs);
    let mut rooms = Vec::new();
    for i in 0..3 {
        let (shot, n) = counted(&rig, &mut core, &scene, &view, mesh_look());
        same_picture(&shot, &one, &format!("frame {} after the first", i + 1));
        rooms.push(held(&core));
        assert_eq!(u64::from(n.jobs), need, "frame {}: {} jobs of {need} in a room of {}", i + 1, n.jobs, held(&core));
    }
    assert!(core.mesh.as_ref().unwrap().job_reads() >= 1, "no count was read back");
    assert!(rooms.iter().all(|&r| r >= need && r <= today), "rooms {rooms:?} for {need} jobs (today's {today})");
    rig.no_errors();
}

// Compare the saved membership with a fresh grouping by visibility key, including
// the picture after neighbour reuse, cap selection and job overflow.
#[test]
fn saved_terrain_groups_match_regrouping_on_far_lod_and_glyph_views() {
    let Some(mut far) = big_rig() else { return };
    let pillars = big_world();
    far.load(&pillars);
    let far_view = CoreCamera::orthographic([0.5, 4.0, 32.0], 143.0, 60.0, 44.0).view(PIC);

    fn compare(rig: &Rig, scene: &Scene, view: &CoreView, what: &str) {
        let mut core = rig.core();
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
        for samples in [4, 8] {
            if ![wgpu::TextureFormat::Rgba16Uint, wgpu::TextureFormat::Depth32Float].into_iter()
                .all(|f| rig.gpu.adapter.get_texture_format_features(f).flags.sample_count_supported(samples)) {
                continue;
            }
            let look = CoreLook { primary: Primary::Mesh { samples }, ..mesh_look() };
            for split in [false, true] {
                core.set_split_extra(split);
                core.mesh.as_mut().unwrap().regroup_samples = true;
                let (reference, old) = counted(rig, &mut core, scene, view, look);
                core.mesh.as_mut().unwrap().regroup_samples = false;
                let (saved, new) = counted(rig, &mut core, scene, view, look);
                let at = format!("{what} {samples}x split={split}");
                same_picture(&saved, &reference, &at);
                let passes = 1 + u32::from(split);
                assert!(new.listed > 0, "{at}: no listed pixels");
                assert_eq!(old.listed, new.listed, "{at}");
                assert_eq!(new.group_reads, samples * PIC.0 * PIC.1, "{at}");
                assert_eq!(old.group_reads, new.group_reads + passes * samples * new.listed, "{at}");
                assert_eq!(old.representative_reads, 0, "{at}");
                assert_eq!(old.listed_texels, new.listed_texels, "{at}");
                assert_eq!(new.representative_reads, passes * new.listed_texels, "{at}");
                eprintln!("{at}: {} listed; grouping and representative reads {} -> {} + {}",
                    new.listed, old.group_reads, new.group_reads, new.representative_reads);
            }
        }
        rig.no_errors();
    }

    compare(&far, &pillars, &far_view, "far split");
    let mut small = mesh_glyphs::leafy_rig(far.gpu);
    let mut lod = Scene::empty().floor();
    for y in 2..8 { lod.solid(20, y, 12, 2); }
    small.load(&lod);
    let lod_view = CoreCamera::orthographic([20.0, 4.0, 12.0], 30.0, 45.0, 40.0).view(PIC);
    compare(&small, &lod, &lod_view, "LOD pillar");

    let glyphs = mesh_glyphs::stamped_scene();
    mesh_glyphs::load_leafy(&mut small, &glyphs);
    compare(&small, &glyphs, &mesh_glyphs::near_views()[2].1, "mesh glyph seam");
}

/// **FIX-R4: past the cap, a texel whose class probe cast its sun and which is then shaded in
/// full takes the probe's answer instead of casting the same ray again; the picture is the
/// same.** The deep pillar world at far zoom under a cap of two texels with classes (one
/// texel shaded a pixel, the rest probe their sun to find a texel of their class, and those
/// with none are shaded in full), each frame drawn with the old recast (the debug switch
/// `set_recast_probes(true)`) and without. Oracles: the switch alone, byte for byte, and the
/// counters' documented meanings: recasting, no probe is reused and every probed full shade's
/// ray is lost; taking, none is lost (the fixture is terrain, whose own light asks exactly
/// the probe's point and cell), as many are reused as were lost, and the full shades cast
/// exactly that many fewer sun rays; everything else the pass does is the same. Not idle: the
/// views reuse at least one probe. Rejects a shade that takes another texel's or a top
/// light's sun (the picture), a handover that never happens or leaks to a later texel (the
/// counts), and a counter that is not written.
#[test]
fn a_capped_full_shade_takes_its_probed_sun() {
    let Some(mut rig) = big_rig() else { return };
    let scene = big_world();
    rig.load(&scene);
    let mut core = rig.core();
    let two = ShadeCap { texels: 2, under_px: 1.0e9, any_face: true, plants_under_px: 0.0, classes: true };
    core.set_shade_cap(two);
    let views = [
        ("far, straight down", CoreCamera::orthographic([32.0, 2.0, 32.0], 0.0, 90.0, 56.0).view(PIC)),
        ("far, across the seam", CoreCamera::orthographic([0.5, 4.0, 32.0], 143.0, 60.0, 44.0).view(PIC)),
        ("far, perspective", CoreCamera::perspective([32.0, 4.0, 32.0], 37.0, 50.0, 40.0, 80.0).view(PIC)),
    ];
    let mut reused = 0u64;
    for (what, view) in &views {
        core.set_recast_probes(true);
        let (old, n_old) = counted(&rig, &mut core, &scene, view, mesh_look());
        core.set_recast_probes(false);
        let (new, n_new) = counted(&rig, &mut core, &scene, view, mesh_look());
        same_picture(&new, &old, what);
        eprintln!(
            "{what}: probes {}, lost {} -> {}, reused {} -> {}, extra suns {} -> {}",
            n_new.probes, n_old.probes_lost, n_new.probes_lost, n_old.probes_reused, n_new.probes_reused, n_old.extra_suns, n_new.extra_suns
        );
        assert_eq!(n_old.probes_reused, 0, "{what}: recasting, {} probes reused", n_old.probes_reused);
        assert_eq!(n_new.probes_lost, 0, "{what}: taking, {} probes' rays not taken", n_new.probes_lost);
        assert_eq!(n_new.probes_reused, n_old.probes_lost, "{what}: {} probes reused, {} lost when recast", n_new.probes_reused, n_old.probes_lost);
        assert_eq!(
            u64::from(n_old.extra_suns),
            u64::from(n_new.extra_suns) + u64::from(n_new.probes_reused),
            "{what}: the full shades' sun rays fell from {} to {}, not by the {} reused",
            n_old.extra_suns,
            n_new.extra_suns,
            n_new.probes_reused
        );
        let rest = |n: &WorkCounts| [n.main, n.listed, n.other, n.reused, n.capped_px, n.borrowed, n.fallback, n.shaded, n.probes, n.jobs, n.shade_suns];
        assert_eq!(rest(&n_new), rest(&n_old), "{what}: the pass's other work changed");
        reused += u64::from(n_new.probes_reused);
    }
    assert!(reused > 0, "no view reused a probe: the handover is idle");
    rig.no_errors();
}

// --- 2. the plant shade split --------------------------------------------------------------

/// A rig whose renderer draws plants as models (2x supersample, the default), on a device
/// opened with ray queries allowed when `rtx`.
fn plant_rig(rtx: bool) -> Option<Rig> {
    crate::wgpu_backend::allow_ray_queries(rtx);
    let opened = Gpu::open();
    crate::wgpu_backend::allow_ray_queries(false);
    let gpu = match opened {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams { plants: Some(PlantMotion::default()), ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// Stage `scene` with `cells` as the plant pass's list (one still plant) and draw a walk frame.
fn load_plants(rig: &mut Rig, scene: &Scene, cells: &[[u32; 4]]) {
    rig.key += 1;
    let p = rig.r.params();
    let ok = rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&scene.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&scene.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        st.styles[1] = VoxelStyle::new([0.7, 0.2, 0.1], [0.3, 0.6, 0.2], [0.5, 0.5, 0.1]);
        let list = st.plants.expect("the plant pass's list");
        list.cells = cells.to_vec();
        list.plants = vec![PlantRec::default()];
    });
    assert!(ok, "no staging slot free");
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

/// The floor; a grove of dry plant cells (stamped trunk cells the plant pass draws): a layer
/// at y 2 over x 4..36, z 4..20 with a gap, columns 2..7 tall from a fixed LCG; and, when
/// `roof`, a terrain roof at y 9 over x 10..22, z 6..14 whose shadow (the sun is toward +x,
/// up, -z) falls on part of the grove.
fn grove(roof: bool) -> (Scene, Vec<[u32; 4]>) {
    let mut s = Scene::empty().floor();
    let mut cells = Vec::new();
    let mut put = |s: &mut Scene, x: u32, y: u32, z: u32| {
        s.part(x, y, z, PART_TRUNK);
        cells.push(pack_cell([x, y, z], 0, 0.0, false, SETTLED, 0));
    };
    for z in 4..20 {
        for x in 4..36 {
            if !(24..27).contains(&x) {
                put(&mut s, x, 2, z);
            }
        }
    }
    let mut seed = 0x9E37_79B9u32;
    for _ in 0..30 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let (x, z, h) = (4 + (seed >> 8) % 32, 4 + (seed >> 16) % 16, 4 + (seed >> 24) % 6);
        if (24..27).contains(&x) {
            continue;
        }
        for y in 3..h {
            if s.cells[idx(x, y, z)] == VoxelTexel::default() {
                put(&mut s, x, y, z);
            }
        }
    }
    if roof {
        for z in 6..14 {
            for x in 10..22 {
                s.solid(x, 9, z, 2);
            }
        }
    }
    (s, cells)
}

fn plant_look() -> CoreLook {
    CoreLook { life: true, water: false, ..plain() }
}

/// **The split plant shade draws the single pass's picture, with room for every texel and
/// past it.** The grove under its roof on the ray primary (2x plant supersample): a near view
/// over the grove's edge (plants on part of the picture, about a texel a covered pixel: all
/// fit the room of one job a pixel) and far views (every pixel over plants holds up to four
/// texels: past the room), with the plants' one box off and on. Split equals unsplit byte for
/// byte, picture and surface. The counters show both regimes: the distinct texels shaded
/// (`plant_texels`, what the plan lists) at most the pixels in one view and more than them in
/// another. Rejects a pixel without room that loses its plant (or reads another's jobs), jobs
/// read back in another order than the pixel's samples met them, a texel lit differently on
/// its own thread, and a lost emitter light or hole bit.
#[test]
fn the_split_plant_shade_draws_the_single_pass_picture_with_and_past_its_room() {
    let Some(mut rig) = plant_rig(false) else { return };
    let (scene, cells) = grove(true);
    load_plants(&mut rig, &scene, &cells);
    let mut core = rig.core();
    let views = [
        ("near, the grove's edge", CoreCamera::orthographic([36.0, 3.0, 12.0], 0.0, 90.0, 8.0).view(PIC)),
        ("far, straight down", CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC)),
        ("far, perspective", CoreCamera::perspective([20.0, 3.0, 12.0], 200.0, 35.0, 40.0, 45.0).view(PIC)),
    ];
    let one_box = ShadeCap { plants_under_px: 1.0e9, ..ShadeCap::OFF };
    let (mut fits, mut overflows) = (Vec::new(), Vec::new());
    for (what, view) in &views {
        for (lod, cap) in [("every texel", ShadeCap::OFF), ("one box", one_box)] {
            let at = format!("{what}, {lod}");
            core.set_shade_cap(cap);
            core.set_split_plants(false);
            let one = frame(&rig, &mut core, &scene, view, plant_look());
            core.set_split_plants(true);
            let split = frame(&rig, &mut core, &scene, view, plant_look());
            let (_, n) = counted(&rig, &mut core, &scene, view, plant_look());
            same_picture(&split, &one, &at);
            assert!(one.surface.iter().any(|s| kind(*s) == 2), "{at}: no plant in view");
            let texels = u64::from(n.plant_texels);
            eprintln!("{at}: {texels} plant texels (room {PX})");
            assert!(texels > 0, "{at}: no plant texel counted");
            if texels <= PX {
                fits.push(format!("{at}: {texels}"));
            } else {
                overflows.push(format!("{at}: {texels}"));
            }
        }
    }
    assert!(!fits.is_empty(), "no view's plant texels fit the room of {PX}: {overflows:?}");
    assert!(!overflows.is_empty(), "no view's plant texels passed the room of {PX}: {fits:?}");
    rig.no_errors();
}

// --- 3. the counters ----------------------------------------------------------------------

/// The planner reserves a whole pixel at once. When its last group crosses
/// the end of the queue, that entire pixel shades locally. At most one such
/// group can straddle the end, no matter which thread gets there first.
pub(super) fn check_extra_jobs(core: &RenderCore, n: &WorkCounts, samples: u32, split: bool, at: &str) {
    // Over-cap fallback shades run locally and never request a slot.
    let planned = n.shaded.checked_sub(n.fallback).expect("every fallback shades a texel");
    if !split {
        assert_eq!(n.jobs, 0, "{at}: no job pass");
        return;
    }
    let room = core.mesh.as_ref().and_then(|mesh| mesh.job_room_held()).expect("mesh job room") as u32;
    if planned <= room {
        assert_eq!(n.jobs, planned, "{at}: every requested job fits");
    } else {
        assert!(n.jobs <= room && room - n.jobs < samples,
            "{at}: {} of {planned} jobs in {room} slots, at most one partial {samples}-sample pixel", n.jobs);
    }
}

/// Every counter of a frame's passes (the CPU-side laps and draws aside).
fn pass_counters(n: &WorkCounts) -> [u32; 27] {
    [
        n.main, n.main_stamped, n.listed, n.shade_suns, n.other, n.other_stamped, n.reused, n.capped_px, n.borrowed, n.fallback, n.shaded, n.probes,
        n.probes_lost, n.probes_reused, n.jobs, n.extra_suns, n.plant_frags, n.plant_written, n.plant_pixels, n.plant_samples, n.plant_hidden,
        n.plant_texels, n.plant_suns, n.plant_shown, n.group_reads, n.representative_reads, n.listed_texels,
    ]
}

/// **Counting off records nothing; on, it counts the frame's work and leaves its picture
/// alone.** The grove on the mesh primary, far (plants and listed pixels both): a core that
/// never counted reads every pass counter 0; the same frame counted reads work in each pass
/// (main texels, listed pixels, extra shades and jobs, plant fragments, pixels and texels),
/// within the counters' own relations (written fragments at most those run; hidden and shown
/// at most the samples and pixels; jobs at most the shades; listed and main at most the
/// pixels), and draws the uncounted picture byte for byte (the plants' counting visibility
/// build meets the same samples).
#[test]
fn counting_off_records_nothing_and_on_counts_without_changing_the_picture() {
    let Some(mut rig) = plant_rig(false) else { return };
    let (scene, cells) = grove(true);
    load_plants(&mut rig, &scene, &cells);
    let mut core = rig.core();
    core.set_shade_cap(ShadeCap::OFF);
    let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC);
    let look = CoreLook { life: true, ..mesh_look() };
    let plain_frame = frame(&rig, &mut core, &scene, &view, look);
    let off = core.work_counts(&rig.gpu).expect("work counts");
    assert_eq!(pass_counters(&off), [0; 27], "counting never on, yet counted: {off:?}");

    let (shot, n) = counted(&rig, &mut core, &scene, &view, look);
    same_picture(&shot, &plain_frame, "counted against uncounted");
    for (name, v) in [("main", n.main), ("listed", n.listed), ("other", n.other), ("shaded", n.shaded), ("jobs", n.jobs), ("plant_frags", n.plant_frags), ("plant_pixels", n.plant_pixels), ("plant_texels", n.plant_texels), ("plant_shown", n.plant_shown)] {
        assert!(v > 0, "{name} is 0 in a counted far frame of plants and terrain: {n:?}");
    }
    let px = PX as u32;
    assert!(n.plant_written <= n.plant_frags && n.plant_hidden <= n.plant_samples && n.plant_shown <= n.plant_pixels, "{n:?}");
    assert!(n.plant_pixels <= px && n.plant_texels <= n.plant_samples, "{n:?}");
    assert!(n.jobs <= n.shaded && n.main <= px && n.listed <= px, "{n:?}");
    rig.no_errors();
}

/// **Counting asked for before the core's first mesh frame counts that frame.** `set_counting`
/// is documented as counting "from the next frame"; on a fresh core it is the first frame's
/// switch too. The same far frame as above, counting set before any frame: its shade pass
/// must count its main texels.
///
/// FAR-512-TESTS found the mesh passes did not count (the switch reached only a mesh core that
/// already existed); fixed in WATER-FAR (`RenderCore` keeps the switch for a mesh core made
/// later).
#[test]
fn counting_set_before_the_first_mesh_frame_counts_it() {
    let Some(mut rig) = plant_rig(false) else { return };
    let (scene, cells) = grove(true);
    load_plants(&mut rig, &scene, &cells);
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC);
    let _ = frame(&rig, &mut core, &scene, &view, CoreLook { life: true, ..mesh_look() });
    let n = core.work_counts(&rig.gpu).expect("work counts");
    assert!(n.plant_pixels > 0, "the plant counters are off too: {n:?}");
    assert!(n.main > 0 && n.listed > 0, "counting set before the first mesh frame: the mesh passes counted nothing ({n:?})");
    rig.no_errors();
}

// --- 4. animal lap culling ----------------------------------------------------------------

/// A one-cell tile of model `first`, axes `axes`, anchor `pos`, sphere `centre`, `radius`.
fn tile(first: u32, pos: [f32; 3], axes: [[f32; 3]; 3], centre: [f32; 3], radius: f32, pose: [f32; 4]) -> FigureTile {
    FigureTile { first, count: 1, pos, axes, centre, radius, pose, palette: 0, bones: None }
}

const UPRIGHT: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The animals for the culling test (W 40). Models: 0 a cell at the anchor; 1 a cell 40 cells
/// along -z; 2 a body (torso) cell at the anchor.
/// - figure 0 at x 39.7 (lap 0's end: its lap -1 copy, at -0.3, is the one by the seam);
/// - figure 1 at x -0.4 (an anchor left of the seam: wrapped, 39.6, on lap 0; drawn on lap -1);
/// - figure 2 at x 40.3 (an anchor past the ring's width: 0.3 on lap 0);
/// - figure 3, model 1: anchor at z 52.5, 40 voxels from its cell (z 12.5), its sphere (centre
///   40 along -z, radius 1) honest: the anchor's own box is far out of view, the cell in it;
/// - figure 4, model 2, lying on its side (its up axis -x) with a body settle of 10 voxels
///   (`pose[0]`): the settle moves the cell 9 to 10 voxels along +x, out of the sphere
///   (centre at the anchor, radius 1) but inside FIGURE_CULL_MARGIN; anchor x -8.5, cell at
///   x 0.5..1.5.
/// All at y 2..3 on the floor (top y 2), z near 12.5.
fn culling_frame() -> FigureFrame {
    let side = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let still = [0.0; 4];
    let tiles = [
        tile(0, [39.7, 2.0, 11.5], UPRIGHT, [0.0, 0.5, 0.0], 1.0, still),
        tile(0, [-0.4, 2.0, 13.5], UPRIGHT, [0.0, 0.5, 0.0], 1.0, still),
        tile(0, [40.3, 2.0, 9.5], UPRIGHT, [0.0, 0.5, 0.0], 1.0, still),
        tile(1, [2.5, 2.0, 52.5], UPRIGHT, [0.0, 0.5, -40.0], 1.0, still),
        tile(2, [-8.5, 2.5, 15.5], side, [0.0, 0.5, 0.0], 1.0, [10.0, 0.0, 0.0, 0.0]),
    ];
    FigureFrame {
        figures: tiles.iter().enumerate().map(|(i, &a)| FigureInstance { id: i as u64 + 1, a, b: None, weight_b: 0.0, alpha: 1.0, highlight: 0.0 }).collect(),
        palette: vec![PaletteEntry { base: [0.7, 0.1, 0.03], emit: None }],
        ..Default::default()
    }
}

/// **Culling an animal's laps drops no lap it can be seen on.** Five one-cell animals placed
/// round the seam (anchors just inside the ring's width, left of 0 and past the width), one
/// whose cell lies 40 voxels from its anchor (its sphere's centre far from the anchor), and
/// one whose body settle carries its cell out of its sphere (inside the stated margin).
/// Straight down over the seam (x -6..6), each figure shows where worked by hand (the
/// unculled frame's surface names each frame figure at least once, at its cell); a wide view
/// over several laps and a perspective view along the ring see the copies on many laps. In
/// every view the culled frame equals the unculled one byte for byte, picture and surface,
/// and the culled frame draws fewer tiles over the seam and in the wide view (each sees laps
/// where some copies are out of view: the cull is not idle). Rejects a cull that places a tile on the lap without wrapping its
/// anchor as the shader does (figures 1 and 2 lose their only visible copy), one that reaches
/// only the sphere's radius from the anchor (figure 3), and one with no margin for the pose
/// (figure 4).
#[test]
fn culling_animal_laps_drops_no_lap_in_view() {
    let Some(mut rig) = rig() else { return };
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
    assert!(rig.r.put_figure_models(1, &[FigureVoxel::new([0, 0, -40], 0, CLASS_NONE, false, 63, 0)]));
    assert!(rig.r.put_figure_models(2, &[FigureVoxel::new([0; 3], 0, CLASS_TORSO, false, 63, 0)]));
    rig.r.set_figures(culling_frame());
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut core = rig.core();
    let look = CoreLook { life: true, ..plain() };
    let seam = CoreCamera::orthographic([0.0, 3.0, 12.0], 0.0, 90.0, 8.0).view(PIC);
    let views = [
        ("over the seam", seam.clone()),
        ("wide, five laps", CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 120.0).view(PIC)),
        ("along the ring", CoreCamera::perspective([2.0, 6.0, 12.0], 90.0, 20.0, 40.0, 30.0).view(PIC)),
    ];
    for (what, view) in &views {
        core.set_cull_figure_laps(false);
        let all = frame(&rig, &mut core, &scene, view, look);
        let drawn_all = core.work_counts(&rig.gpu).expect("counts").life.figure_draws;
        core.set_cull_figure_laps(true);
        let culled = frame(&rig, &mut core, &scene, view, look);
        let drawn_culled = core.work_counts(&rig.gpu).expect("counts").life.figure_draws;
        same_picture(&culled, &all, what);
        assert!(drawn_culled <= drawn_all, "{what}: culled draws {drawn_culled} past the unculled {drawn_all}");
        if *what != "along the ring" {
            assert!(drawn_culled < drawn_all, "{what}: the cull drew all {drawn_all} draws: idle");
        }
        if *what == "over the seam" {
            // Each figure's cell, worked by hand: (frame index, x, z) of the cell's top square.
            for (f, x, z) in [(0u32, -0.3f32, 11.5f32), (1, -0.4, 13.5), (2, 0.3, 9.5), (3, 2.5, 12.5), (4, 1.0, 15.5)] {
                let q = seam.project([x, 3.0, z], PIC).expect("on screen");
                let p = q[1] as usize * PIC.0 as usize + q[0] as usize;
                let s = all.surface[p];
                assert_eq!((kind(s), s[0]), (3, f), "{what}: figure {f}'s cell at ({x}, {z}) not drawn where worked out (pixel {p}: {s:?})");
            }
        }
    }
    rig.no_errors();
}

// --- 5. the plants' sun in hardware --------------------------------------------------------

#[cfg(feature = "rtx")]
mod traced {
    use super::*;
    use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;
    use crate::wgpu_backend::render_core::SunPath;

    fn app(split: bool, core: &mut RenderCore) -> CoreLook {
        core.set_split_plants(split);
        CoreLook { primary: MESH_4X, sun: SunPath::Hardware, life: true, water: false, aa: Antialias::None, ..CoreLook::default() }
    }

    /// The largest channel difference over the picture, and the pixels that differ at all.
    fn delta(a: &Shot, b: &Shot) -> (u8, usize) {
        let worst = (0..a.surface.len()).map(|p| step(&a.rgba, &b.rgba, p)).max().unwrap_or(0);
        (worst, differing(a, b))
    }

    /// **The plants' sun traced in hardware draws the march's picture within 10 pixels a
    /// view, and the split and single plant shades agree under it byte for byte.** The grove
    /// under its roof on the app's look (mesh 4x, the terrain's sun in hardware, plants on):
    /// the plants' sun traced (the default) against marched (`set_plant_hardware_sun(false)`),
    /// the terrain's traced in both, so only the plants' sun differs. Tolerance: at most 10
    /// pixels of the 6144 a view (0.16 %) differ at all, as RENDER-TESTS-A holds the terrain's
    /// hardware sun on these fixtures: a sun ray that grazes a cell edge or corner exactly can
    /// be stopped by one and pass the other (the float trace against the integer march), and
    /// the 4x mesh samples meet such texels at single pixels. A differing pixel's worst channel
    /// is held to the largest change the sun makes anywhere in the view (the roof's shadow on
    /// and off, marched): a tie flips a texel's sun, nothing more. Not idle: the hardware
    /// plant shade compiled and the frame traced; the roof's shadow changes at least 50 plant
    /// pixels; and with the roof taken out of the volume but left in the meshes (and so the
    /// TLAS), the traced plants keep its shadow where the marched lose it (the plants' sun is
    /// the trace's, not the march's twice). Rejects a hardware plant shade that is never used,
    /// that ignores the terrain (plants lit under the roof) or the plant cells' own stops, or
    /// whose split jobs trace differently from the single shade.
    #[test]
    fn the_plants_hardware_sun_draws_the_marchs_picture() {
        let Some(mut rig) = plant_rig(true) else { return };
        if !rig.gpu.ray_queries() {
            eprintln!("skipped: the device has no ray queries");
            return;
        }
        let (scene, cells) = grove(true);
        let (bare, _) = grove(false);
        load_plants(&mut rig, &scene, &cells);
        let mut core = rig.core();
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
        assert!(pipes.plant_shade().is_some(), "the plants' hardware shade did not compile: the comparison would be the march's against itself");
        core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
        let views = [
            ("straight down", CoreCamera::orthographic([16.0, 3.0, 11.0], 0.0, 90.0, 20.0).view(PIC)),
            ("perspective", CoreCamera::perspective([18.0, 3.0, 12.0], 200.0, 40.0, 40.0, 28.0).view(PIC)),
        ];
        let mut rows = Vec::new();
        for (what, view) in &views {
            core.set_plant_hardware_sun(true);
            let look = app(true, &mut core);
            let traced = frame(&rig, &mut core, &scene, view, look);
            assert!(core.hardware_sun_drawn(), "{what}: the frame did not trace");
            let look = app(false, &mut core);
            let traced_one = frame(&rig, &mut core, &scene, view, look);
            same_picture(&traced_one, &traced, &format!("{what}: traced, single against split"));
            core.set_plant_hardware_sun(false);
            let look = app(true, &mut core);
            let marched = frame(&rig, &mut core, &scene, view, look);
            assert!(traced.surface.iter().filter(|s| kind(**s) == 2).count() >= 200, "{what}: under 200 plant pixels in view");
            rows.push((what, delta(&traced, &marched), marched));
        }
        // The plants' sun is the hardware's when traced (the check is not the march's against
        // itself): the roof taken out of the volume alone, its meshes and so the TLAS left as
        // they were (no brick rebuild, no mesh sync), the traced plants keep the roof's shadow
        // and the marched ones lose it.
        load_plants(&mut rig, &bare, &cells);
        let (what, view) = &views[0];
        core.set_plant_hardware_sun(true);
        let look = app(true, &mut core);
        let stale_traced = rig.shot(&mut core, view, look);
        core.set_plant_hardware_sun(false);
        let stale_marched = rig.shot(&mut core, view, look);
        let apart = (0..stale_traced.surface.len()).filter(|&p| kind(stale_traced.surface[p]) == 2 && step(&stale_traced.rgba, &stale_marched.rgba, p) > 4).count();
        assert!(apart >= 50, "{what}: with the TLAS holding a roof the volume does not, the traced plants differ from the marched at only {apart} plant pixels: the plants' sun is not traced");
        // The sun's own effect: the roof taken away, marched.
        core.rebuild_bricks(&rig.gpu).unwrap();
        for (i, (what, view)) in views.iter().enumerate() {
            let look = app(true, &mut core);
            let open = frame(&rig, &mut core, &bare, view, look);
            let marched = &rows[i].2;
            let plant_lit = (0..open.surface.len()).filter(|&p| kind(marched.surface[p]) == 2 && open.surface[p] == marched.surface[p] && step(&open.rgba, &marched.rgba, p) > 4).count();
            assert!(plant_lit >= 50, "{what}: the roof's shadow changes only {plant_lit} plant pixels: the fixture is idle");
            let (sun_effect, _) = delta(&open, marched);
            let (worst, n) = rows[i].1;
            eprintln!("{what}: traced against marched plants: {n} pixels differ, worst {worst} (the sun's own effect {sun_effect})");
            assert!(n <= 10, "{what}: the plants' hardware sun differs from the march at {n} pixels (worst {worst})");
            assert!(worst <= sun_effect, "{what}: a pixel differs by {worst}, more than the sun's own effect {sun_effect}");
        }
        rig.no_errors();
    }
}

// TERRAIN-GROUPS-TESTS: saved sample groups against the regrouping reference.
#[path = "terrain_groups.rs"]
mod terrain_groups;
// STEP4-MEASURE-TESTS: the timing-only terrain sun with the plant pass on, and the plant
// pass's parts the bench reads.
#[cfg(feature = "rtx")]
#[path = "step4_terrain_sun.rs"]
mod step4_terrain_sun;
