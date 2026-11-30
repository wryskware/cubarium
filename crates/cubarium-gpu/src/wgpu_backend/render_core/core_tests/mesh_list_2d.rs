//! MESH-EXTRA-2D-TESTS: the mesh extra pass's list-fed dispatches past wgpu's 65,535
//! workgroups a dimension, on the real core at 4K (`mesh_shade.wgsl` shade / extraPlan /
//! extraJob / extra, `mesh_core.rs`'s head writes, `list_probe.rs`).
//!
//! Contract (MESH-EXTRA-2D): every list entry is processed exactly once at any list length;
//! the head the shaders grow is rows of 4096 workgroups. Before the fix a 4K far view's
//! lists needed more than 65,535 groups and the passes were silently skipped.
//!
//! Oracles, none recorded: (1) the shade pass's own count of the pixels it listed
//! (`WorkCounts::listed`) against the pixels the extra pass handled, made countable a pixel
//! each by a cap of two texels under any texel size (`capped_px`: one a listed pixel whose
//! main texel is ground, which a straight-down view of a floor everywhere makes every
//! pixel, checked by `main` = all pixels); (2) the unsplit extra pass's shades within the
//! cap (`shaded - fallback`, its loop being the plan's) against the jobs the split's plan
//! listed (the job head's count), and that count against the jobs the job pass ran
//! (`jobs`); (3) each head against rows of 4096 worked from its count; (4) the split's
//! picture against the unsplit's, byte for byte (FAR-512's contract), so a plan or job read
//! at the wrong entry shows. Views are chosen so the lists pass 65,535 x 64 entries; the
//! test fails if none does (the case would be idle). Skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::mesh_core::ShadeCap;
use crate::wgpu_backend::render_core::{MESH_4X, WorkCounts};

/// The app's 4K frame.
const SIZE: (u32, u32) = (3840, 2160);
const PX: u64 = SIZE.0 as u64 * SIZE.1 as u64;
/// MESH-EXTRA-2D's rows: workgroups a row; threads a workgroup.
const ROW: u32 = 4096;
const LANES: u32 = 64;
/// The entries the old one-dimensional dispatch could reach: 65,535 groups of 64.
const OLD_REACH: u64 = 65_535 * 64;

/// A torus 64 x 16 x 64, so a far view meets the floor in every pixel (its laps): bedrock
/// and soil everywhere, pillars 1-9 tall of three materials from a fixed LCG.
const WORLD: (u32, u32, u32) = (64, 16, 64);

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

fn floor_world() -> Scene {
    let (w, h, d) = WORLD;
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
    for _ in 0..160 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let (x, z, top) = ((seed >> 8) % w, (seed >> 16) % d, 3 + (seed >> 24) % 9);
        for y in 2..top {
            solid(&mut s, x, y, z, 1 + (y % 3) as u8);
        }
    }
    s
}

fn look() -> CoreLook {
    CoreLook { primary: MESH_4X, aa: Antialias::None, life: false, water: false, ..CoreLook::default() }
}

/// A 4K frame with counting on: its picture and surface, counts, and both list heads.
fn counted(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView) -> (Shot, WorkCounts, [[u32; 4]; 2]) {
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    core.set_counting(&rig.gpu, true);
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look(), SIZE).expect("core frame");
    let surface = core.read_surface(&rig.gpu).expect("surface");
    let counts = core.work_counts(&rig.gpu).expect("work counts");
    let heads = core.meshes().expect("mesh core").list_dispatches(&rig.gpu).expect("list heads");
    core.set_counting(&rig.gpu, false);
    (Shot { rgba, surface }, counts, heads)
}

fn same_picture(a: &Shot, b: &Shot, what: &str) {
    let px = (0..a.surface.len()).filter(|&p| step(&a.rgba, &b.rgba, p) > 0).count();
    assert!(a.rgba == b.rgba, "{what}: the split's picture differs at {px} pixels");
    let sf = (0..a.surface.len()).filter(|&p| a.surface[p] != b.surface[p]).count();
    assert!(a.surface == b.surface, "{what}: the split's surface differs at {sf} pixels");
}

/// The head a list of `count` entries must have: rows of 4096 workgroups, z one.
fn rows(count: u32) -> [u32; 3] {
    let groups = count.div_ceil(LANES);
    [groups.min(ROW), groups.div_ceil(ROW), 1]
}

/// **A 4K list past the old dimension limit is processed once an entry, split or not.**
/// Straight-down orthographic views of the torus's floor at 4K, a texel well under a pixel
/// (every pixel's four samples meet several texels: listed), under a cap of two texels at
/// any size (each listed pixel shades its main texel and plans at most one job; the rest
/// borrow or fall back). Rejects a dispatch dropped or cut to its first row (`capped_px`,
/// `jobs` short), an entry run twice (either long), a head grown past a row in x or by a
/// row per reservation in y (the grids), the plan skipping or repeating pixels (the job
/// count against the unsplit pass's shades), and a job read or written at another entry
/// (the split's picture).
#[test]
fn a_4k_list_past_the_old_limit_is_processed_once_an_entry() {
    let Some(mut rig) = torus_rig() else { return };
    let scene = floor_world();
    rig.load(&scene);
    let mut core = rig.core();
    let limit = rig.gpu.device.limits().max_compute_workgroups_per_dimension;
    let cap = ShadeCap { texels: 2, under_px: 1.0e9, any_face: true, plants_under_px: 0.0, classes: true };
    core.set_shade_cap(cap);
    // The laps' haze off: the far laps keep the floor's own texels (colour only either way).
    core.set_torus_haze(false, 0.0, 1.0, 1.0);
    let (mut pixels_past, mut jobs_past) = (Vec::new(), Vec::new());
    // A pixel 0.5 and 0.875 voxels across (FAR-512-TESTS' far view's scale), centred on the
    // world so the laps either way stay well inside the torus table's reach.
    for height in [1080.0f32, 1890.0] {
        let at = format!("4K, picture {height} voxels tall");
        let view = CoreCamera::orthographic([32.0, 2.0, 32.0], 0.0, 90.0, height).view(SIZE);
        core.set_split_extra(false);
        let (one, n, heads) = counted(&rig, &mut core, &scene, &view);
        eprintln!("{at}: listed {} (old reach {OLD_REACH}), pixel head {:?}; shaded {} fallback {}", n.listed, heads[0], n.shaded, n.fallback);
        assert_eq!(u64::from(n.main), PX, "{at}: {} of {PX} pixels have a main texel: the floor must fill the view", n.main);
        assert_eq!(heads[0][3], n.listed, "{at}: the pixel list holds {} entries, the shade listed {}", heads[0][3], n.listed);
        assert_eq!(n.capped_px, n.listed, "{at}: the extra pass handled {} of {} listed pixels", n.capped_px, n.listed);
        assert_eq!(heads[0][..3], rows(n.listed), "{at}: pixel head for {} entries", n.listed);
        assert!(heads[0][..3].iter().all(|&g| g <= limit), "{at}: pixel head {:?} past the device's {limit}", heads[0]);
        assert_eq!(n.jobs, 0, "{at}: the single pass made {} jobs", n.jobs);
        let planned = n.shaded - n.fallback;

        core.set_split_extra(true);
        // VRAM: the job room follows the jobs the last split frame asked for (read back as it
        // was submitted): one frame first, so the counted frame has room for every job.
        counted(&rig, &mut core, &scene, &view);
        let (split, s, heads) = counted(&rig, &mut core, &scene, &view);
        eprintln!("{at}, split: job head {:?}, jobs {}; unsplit shades within the cap {planned}", heads[1], s.jobs);
        same_picture(&split, &one, &at);
        assert_eq!(heads[0][..3], rows(n.listed), "{at}, split: pixel head for {} entries", n.listed);
        assert_eq!((s.listed, s.capped_px), (n.listed, n.listed), "{at}, split: listed / extra-handled pixels");
        assert_eq!(heads[1][3], planned, "{at}, split: the plan listed {} jobs; the single pass shaded {planned} within the cap", heads[1][3]);
        assert!(u64::from(planned) <= u64::from(n.listed), "{at}: a cap of two plans at most one job a listed pixel");
        assert_eq!(heads[1][..3], rows(planned), "{at}, split: job head for {planned} entries");
        assert!(heads[1][..3].iter().all(|&g| g <= limit), "{at}, split: job head {:?} past the device's {limit}", heads[1]);
        // At most a job a pixel: within the job room (1.5 a pixel), so every job runs.
        assert_eq!(s.jobs, planned, "{at}, split: the job pass ran {} of {planned} jobs", s.jobs);
        assert_eq!((s.shaded, s.fallback), (n.shaded, n.fallback), "{at}, split: shades / fallbacks");
        if u64::from(n.listed) > OLD_REACH {
            pixels_past.push(at.clone());
        }
        if u64::from(planned) > OLD_REACH {
            jobs_past.push(at);
        }
    }
    assert!(!pixels_past.is_empty(), "no view listed more than {OLD_REACH} pixels: the pixel list's case is idle");
    assert!(!jobs_past.is_empty(), "no view planned more than {OLD_REACH} jobs: the job list's case is idle");
    rig.no_errors();
}
