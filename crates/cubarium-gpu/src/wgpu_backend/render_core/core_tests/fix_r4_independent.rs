//! FIX-R4-TESTS: independent checks that a sun handed in by the capped extra pass's class probe
//! (`mesh_shade.wgsl` `extra`, `rcore.wgsl` `rcGiveSun` / `rcLit`) is taken only by the ray it
//! answers, and that the work counters keep their documented meanings.
//!
//! Contract (FIX-R4's brief): the picture is unchanged in every case, and a handed-in sun never
//! lights a point it was not cast for. Oracles: the debug switch `set_recast_probes(true)` (the
//! full shade casts every ray itself, as before FIX-R4) on the same tiny world, view and sun,
//! byte for byte; and the counters' meanings (`WorkCounts`): a probe that cast a ray and whose
//! texel then fell back to a full shade is either taken by it (`probes_reused`) or not
//! (`probes_lost`); recasting, none is taken; every ray taken is one the full shades did not
//! cast (`extra_suns`); a sun the face is turned from, or below the horizon, casts no ray.
//! Never recorded pictures or counts. GPU tests skip without an adapter, the hardware sun's
//! without ray queries (`cargo nextest run -p cubarium-gpu --features rtx fix_r4_independent`).
//!
//! A child of `core_tests`, sharing its rig, scenes and readbacks.
#![forbid(unsafe_code)]

use super::far_split::{BIG, big_world, counted, mesh_look, same_picture};
use super::*;
use crate::wgpu_backend::mesh_core::ShadeCap;
use crate::wgpu_backend::render_core::{MESH_4X, WorkCounts};

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

/// The renderer's sun (toward it), everything else the fixture's clear noon; a walk frame after.
fn set_sun(rig: &mut Rig, toward: [f32; 3]) {
    let mut look = crate::weather::noon(&rig.r.params());
    look.sun = unit(toward);
    rig.r.force_look_for_test(look);
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

/// A cap that always holds (one texel a pixel shaded, or two), samples borrowing from any face,
/// by class or not: past it, a texel borrows, or probes its sun and then falls back.
fn cap(texels: u32, classes: bool) -> ShadeCap {
    ShadeCap { texels, under_px: 1.0e9, any_face: true, plants_under_px: 0.0, classes }
}

/// Everything the pass does but the counters FIX-R4 redefined: equal with the switch on and off.
fn rest(n: &WorkCounts) -> [u32; 12] {
    [n.main, n.main_stamped, n.listed, n.shade_suns, n.other, n.reused, n.capped_px, n.borrowed, n.fallback, n.shaded, n.probes, n.jobs]
}

/// The counters' laws for one frame drawn recasting (`old`) and taking (`new`).
/// - Recasting, no full shade takes a probe's ray.
/// - The probes that cast a ray and fell back are the same frames apart; recasting every one is
///   lost, taking each is reused or lost: `new.reused + new.lost == old.lost`.
/// - Each ray taken is one the full shades no longer cast: `old.extra_suns == new.extra_suns +
///   new.reused`.
/// - A counted probe is a probe and a fallback: `reused + lost <= min(probes, fallback)`.
/// - Without classes nothing probes, so nothing is handed over.
fn laws(at: &str, old: &WorkCounts, new: &WorkCounts, classes: bool) {
    assert_eq!(rest(new), rest(old), "{at}: the pass's other work changed with the switch");
    assert_eq!(old.probes_reused, 0, "{at}: recasting, {} probes' rays taken", old.probes_reused);
    assert_eq!(
        new.probes_reused + new.probes_lost,
        old.probes_lost,
        "{at}: taking, {} reused + {} lost, but {} probes' rays recast",
        new.probes_reused,
        new.probes_lost,
        old.probes_lost
    );
    assert_eq!(
        u64::from(old.extra_suns),
        u64::from(new.extra_suns) + u64::from(new.probes_reused),
        "{at}: the full shades cast {} rays recasting and {} taking, with {} taken",
        old.extra_suns,
        new.extra_suns,
        new.probes_reused
    );
    for (mode, n) in [("recasting", old), ("taking", new)] {
        let counted = n.probes_reused + n.probes_lost;
        assert!(counted <= n.probes.min(n.fallback), "{at}: {mode}, {counted} probes counted of {} probes and {} fallbacks", n.probes, n.fallback);
    }
    if !classes {
        assert_eq!((new.probes, new.probes_reused, new.probes_lost), (0, 0, 0), "{at}: without classes something probed or was handed over");
    }
}

/// One frame recasting and one taking: the same picture (the requirement), the counters' laws.
fn both(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook, at: &str, classes: bool) -> (WorkCounts, WorkCounts) {
    core.set_recast_probes(true);
    let (old, n_old) = counted(rig, core, scene, view, look);
    core.set_recast_probes(false);
    let (new, n_new) = counted(rig, core, scene, view, look);
    same_picture(&new, &old, at);
    laws(at, &n_old, &n_new, classes);
    (n_old, n_new)
}

// --- 1. terrain: every pass form, suns high, low, along a face, below the horizon ----------

/// **Terrain past the cap draws the same picture whichever way its probed suns reach the full
/// shade, under every pass form and sun, and the counters keep their meanings.** The deep
/// pillar world at far zoom (texels under a pixel), under a cap of one texel and of two, with
/// classes and without, the extra pass split and single; suns: the fixture's (high, oblique),
/// low from +x along the z faces (they get exactly no sun, the -x faces are turned from it, so
/// no probe of theirs casts a ray), along the x faces, and below the horizon. Each frame drawn
/// recasting and taking: byte for byte (picture and surface), and [`laws`]. Terrain's own light
/// is the first `rcLit` its full shade asks, for the probe's very point and cell, so taking,
/// no probe's ray is lost. Below the horizon the probes still run but no ray is cast anywhere:
/// none handed over, none cast by the full shades. Not idle: some frames reuse probes, and the
/// below-horizon frames probe. Rejects a hand-over that lights another texel (the picture), a
/// counter not written or counting probes that cast nothing, and a hand-over that only some
/// pass forms make.
#[test]
fn terrain_past_the_cap_keeps_its_picture_for_every_pass_form_and_sun() {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return;
        }
    };
    let mut rig = big_rig_on(gpu);
    let scene = big_world();
    rig.load(&scene);
    let mut core = rig.core();
    let views = [
        ("far, across the seam", CoreCamera::orthographic([0.5, 4.0, 32.0], 143.0, 40.0, 44.0).view(PIC)),
        ("far, perspective", CoreCamera::perspective([32.0, 4.0, 32.0], 250.0, 35.0, 40.0, 80.0).view(PIC)),
    ];
    let suns = [
        ("the fixture's sun", [0.4472, 0.7937, -0.4123]),
        ("low from +x, along the z faces", [0.94, 0.342, 0.0]),
        ("along the x faces", [0.0, 0.55, -0.83]),
        ("below the horizon", [0.6, -0.3, 0.5]),
    ];
    let mut reused = 0u64;
    for (sun_name, sun) in suns {
        set_sun(&mut rig, sun);
        let below = sun[1] < 0.0;
        let mut probes = 0u64;
        for (what, view) in &views {
            for (texels, classes, split) in [(1, true, true), (1, true, false), (2, true, true), (1, false, true), (1, false, false)] {
                let at = format!("{sun_name}, {what}, cap {texels}, classes {classes}, split {split}");
                core.set_shade_cap(cap(texels, classes));
                core.set_split_extra(split);
                let (old, new) = both(&rig, &mut core, &scene, view, mesh_look(), &at, classes);
                assert_eq!(new.probes_lost, 0, "{at}: terrain's own light asks the probe's ray, yet {} were not taken", new.probes_lost);
                if below {
                    for (mode, n) in [("recasting", &old), ("taking", &new)] {
                        assert_eq!((n.extra_suns, n.probes_reused, n.probes_lost), (0, 0, 0), "{at}: {mode}, a sun below the horizon cast or handed over a ray");
                    }
                }
                eprintln!("{at}: probes {}, fallback {}, lost {} -> {}, reused {}, extra suns {} -> {}", new.probes, new.fallback, old.probes_lost, new.probes_lost, new.probes_reused, old.extra_suns, new.extra_suns);
                probes += u64::from(new.probes);
                reused += u64::from(new.probes_reused);
            }
        }
        if below {
            assert!(probes > 0, "{sun_name}: nothing probed, so the no-ray case is idle");
        }
    }
    assert!(reused > 0, "no frame took a probe's ray: the hand-over is idle");
    rig.no_errors();
}

/// The far-split world's rig (64 x 16 x 64), on `gpu`.
fn big_rig_on(gpu: Gpu) -> Rig {
    let p = VoxelParams { width: BIG.0, height: BIG.1, depth: BIG.2, raster_w: BIG.0 * 4, raster_h: 320, ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Rig { gpu, r, target, key: 0 }
}

// --- 2. stamped glyph texels whose side lights its top first -------------------------------

/// Glyphs whose side faces take the top's light (`rcGlyphFace`, lit with `topFirst`): glyph 1's
/// front rows are all tone 3 (the side drawn in its top's light alone: its own light is never
/// asked, so a probe handed over for the side's point is never taken); glyph 2's are tone 2
/// (a rim under open sky: the top's light asked first, then the side's own).
const TOP_ONLY: u8 = 1;
const RIM: u8 = 2;

/// `Rig::load` with the glyph atlas holding [`TOP_ONLY`] and [`RIM`] for the trunk (cap rows
/// tone 0, pigment 0 everywhere), then `sun`.
fn load_posts(rig: &mut Rig, scene: &Scene, sun: [f32; 3]) {
    rig.key += 1;
    let p = rig.r.params();
    let (s, rise) = (p.s as usize, p.rise as usize);
    let ok = rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&scene.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        for (glyph, tone) in [(TOP_ONLY, 3u8), (RIM, 2u8)] {
            let first = (usize::from(PART_TRUNK) * 8 + usize::from(glyph)) * (s + rise) * s;
            st.glyphs[first..first + s * s].fill(tone << 2);
        }
        st.sky.copy_from_slice(&scene.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        st.styles[1] = VoxelStyle::new([0.7, 0.2, 0.1], [0.7, 0.2, 0.1], [0.7, 0.2, 0.1]);
    });
    assert!(ok, "no staging slot free");
    set_sun(rig, sun);
}

/// The low sun of the glyph fixture: from +x, 20 degrees up (tan 0.364); the z faces exactly
/// along it, the -x faces turned from it.
const LOW_SUN: [f32; 3] = [0.9397, 0.3420, 0.0];

/// The floor (top at y 2) and a grid of one-cell trunk posts at y 2, glyphs [`TOP_ONLY`] and
/// [`RIM`] alternating, each with a terrain block one cell tall two cells toward +x. Under
/// [`LOW_SUN`], a post's +x side (plane x + 1) is shadowed below y = 3 - 0.364 by the block
/// (its ray crosses the block's face x + 2 at y + 0.364 < 3) and lit above, while the post's
/// top (y 3) sees the sun over the block: the side's own sun and its top's differ on most of
/// the side's texels, so a top light that took the side's probed sun would darken them.
fn posts() -> Scene {
    let mut s = Scene::empty().floor();
    let mut k = 0u8;
    for x in (3..36).step_by(5) {
        for z in (3..22).step_by(4) {
            super::mesh_glyphs::stamp(&mut s, x, 2, z, PART_TRUNK, if k % 2 == 0 { TOP_ONLY } else { RIM }, 0.0);
            s.solid(x + 2, 2, z, 2);
            k += 1;
        }
    }
    s
}

fn glyph_look() -> CoreLook {
    CoreLook { primary: MESH_4X, aa: Antialias::None, stamped: true, life: false, water: false, haze: false, ..CoreLook::default() }
}

/// Far views of the posts from four sides (each side face is seen, with its post's top, inside
/// pixels of several texels).
fn post_views() -> Vec<(String, CoreView)> {
    [35.0f32, 125.0, 215.0, 305.0]
        .into_iter()
        .map(|yaw| (format!("far, yaw {yaw}"), CoreCamera::orthographic([20.0, 2.5, 12.0], yaw, 35.0, 30.0).view(PIC)))
        .collect()
}

/// **A stamped side whose top is lit first never takes its own probed sun into the top's light,
/// and a hand-over its shade does not take never survives into another texel.** The posts'
/// world ([`posts`]) under the low sun, at far zoom from four sides, under a cap of one texel
/// with classes (a stamped texel's class is its sun bit alone, so a side texel past the cap
/// whose own point is shadowed, in a pixel whose coloured stamped texel is lit, probes and falls
/// back), split and single. Each frame drawn recasting and taking: byte for byte, and [`laws`].
/// Not idle: taking, some probes' rays are lost (a [`TOP_ONLY`] side's full shade never asks
/// its own ray, so its hand-over is left for the next `rcLit` to refuse: the top's, then every
/// later texel's) and some are reused (a [`RIM`] side's own light, asked after its top's).
/// Rejects an `rcLit` that takes a handed-in sun for another point or cell (the top, a texel
/// beside it, a later texel), and a hand-over left over past its texel.
#[test]
fn a_glyph_top_lit_first_never_takes_its_sides_probed_sun() {
    let Some(mut rig) = rig() else { return };
    let scene = posts();
    load_posts(&mut rig, &scene, LOW_SUN);
    let mut core = rig.core();
    let (mut lost, mut reused) = (0u64, 0u64);
    for (what, view) in post_views() {
        for split in [true, false] {
            let at = format!("{what}, split {split}");
            core.set_shade_cap(cap(1, true));
            core.set_split_extra(split);
            let (old, new) = both(&rig, &mut core, &scene, &view, glyph_look(), &at, true);
            eprintln!("{at}: stamped {}, probes {}, fallback {}, lost {} -> {}, reused {}, extra suns {} -> {}", new.other_stamped, new.probes, new.fallback, old.probes_lost, new.probes_lost, new.probes_reused, old.extra_suns, new.extra_suns);
            lost += u64::from(new.probes_lost);
            reused += u64::from(new.probes_reused);
        }
    }
    assert!(lost > 0, "taking, no probe's ray was left untaken: no top-only side fell back past the cap");
    assert!(reused > 0, "taking, no probe's ray was reused: no rim side fell back past the cap");
    rig.no_errors();
}

// --- 3. the hardware sun -------------------------------------------------------------------

#[cfg(feature = "rtx")]
mod traced {
    use super::*;
    use crate::wgpu_backend::allow_ray_queries;
    use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;
    use crate::wgpu_backend::render_core::SunPath;

    /// A device with ray queries, or `None` (skipped).
    fn traced_gpu() -> Option<Gpu> {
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
        Some(gpu)
    }

    fn traced_core(rig: &Rig) -> RenderCore {
        let mut core = rig.core();
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
        core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
        core
    }

    /// **Under the hardware sun, the probe's traced answer handed to the full shade draws the
    /// recast picture.** The probe and the full shade both ask `mesh_rtx.wgsl`'s `rcSun` (a ray
    /// query) on the app's sun path; each frame drawn recasting and taking, byte for byte, with
    /// [`laws`], says it traced. The pillar world under the fixture's sun (cap one and two, by
    /// class, split and single) and the posts' world under the low sun (whose stamped sides
    /// light their top first). Not idle: some frame reuses a traced probe. Rejects a hand-over
    /// whose value is not the full shade's own trace (another point, another cell, the march's
    /// answer on a traced frame).
    #[test]
    fn the_hardware_sun_draws_the_same_picture_taking_or_recasting() {
        let Some(gpu) = traced_gpu() else { return };
        let look = |base: CoreLook| CoreLook { sun: SunPath::HardwarePlantMarch, ..base };
        let mut reused = 0u64;

        let mut rig = big_rig_on(gpu);
        let scene = big_world();
        rig.load(&scene);
        let mut core = traced_core(&rig);
        let views = [
            ("far, across the seam", CoreCamera::orthographic([0.5, 4.0, 32.0], 143.0, 40.0, 44.0).view(PIC)),
            ("far, perspective", CoreCamera::perspective([32.0, 4.0, 32.0], 250.0, 35.0, 40.0, 80.0).view(PIC)),
        ];
        for (what, view) in &views {
            for (texels, split) in [(1, true), (1, false), (2, true)] {
                let at = format!("traced pillars, {what}, cap {texels}, split {split}");
                core.set_shade_cap(cap(texels, true));
                core.set_split_extra(split);
                let (_, new) = both(&rig, &mut core, &scene, view, look(mesh_look()), &at, true);
                assert!(core.hardware_sun_drawn(), "{at}: the frame did not trace");
                eprintln!("{at}: probes {}, lost {}, reused {}, extra suns {}", new.probes, new.probes_lost, new.probes_reused, new.extra_suns);
                reused += u64::from(new.probes_reused);
            }
        }
        rig.no_errors();
        let gpu = rig.gpu;

        let p = params();
        let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
        let target = Headless::new(&gpu, &r).expect("headless target");
        let mut rig = Rig { gpu, r, target, key: 0 };
        let scene = posts();
        load_posts(&mut rig, &scene, LOW_SUN);
        let mut core = traced_core(&rig);
        for (what, view) in post_views() {
            let at = format!("traced posts, {what}");
            core.set_shade_cap(cap(1, true));
            core.set_split_extra(true);
            let (_, new) = both(&rig, &mut core, &scene, &view, look(glyph_look()), &at, true);
            assert!(core.hardware_sun_drawn(), "{at}: the frame did not trace");
            eprintln!("{at}: probes {}, lost {}, reused {}, extra suns {}", new.probes, new.probes_lost, new.probes_reused, new.extra_suns);
            reused += u64::from(new.probes_reused);
        }
        assert!(reused > 0, "no traced frame took a probe's ray: the hand-over is idle on the hardware sun");
        rig.no_errors();
    }
}
