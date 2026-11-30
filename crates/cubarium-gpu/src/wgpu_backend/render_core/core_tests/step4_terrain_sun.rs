//! STEP4-MEASURE-TESTS: independent checks of the timing-only terrain sun
//! ([`SunPath::HardwareTerrain`]: `mesh_core/rtx.rs`, `build_plant_hw_shade`'s `terrain_only`)
//! **with the plant pass on** (the package's own test drew with `life: false`, so the plant
//! shade's terrain-only pipeline was never used), and of the plant pass's parts the bench reads
//! (`CoreTimes::plant_*`, summed into `HostedStats::plant_passes`).
//!
//! Contract (the package's brief): under the terrain sun the terrain's shadows are the full
//! hardware sun's; a plant, a log and an interim animal cast no shade on terrain or on
//! plants; drawing it leaves the app's suns as they were. Oracles: the same receivers with no
//! caster at all under the same sun (a caster that casts nothing changes nothing where the
//! surface is the same); the full hardware sun ([`SunPath::Hardware`], the march's picture by
//! RENDER-TESTS-A) on the same world; the full sun's frame drawn before any terrain-sun frame.
//! Tolerance: as RENDER-TESTS-A, at most 10 pixels of a view differ by more than 4 levels
//! (a sun ray grazing a cell edge exactly can be stopped on one path and pass on the other).
//! A child of `far_split` (its plant rig and frames); needs ray queries and the `rtx` feature.
#![forbid(unsafe_code)]

use super::super::mesh_glyphs::stamp;
use super::*;
use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;
use crate::wgpu_backend::render_core::SunPath;

/// Where a caster stands: a 5 x 5 slab at y 10 over x 12..17, z 9..14. The sun (toward it
/// +0.447 x, +0.794 y, -0.412 z) throws its shadow 0.56 voxels toward -x and 0.52 toward +z a
/// voxel of height: 7 down to the plants' tops (y 3), x 8..13, z 12.6..17.6, of which the
/// plants hold z 12.6..16 left of the slab; 8 down to the floor's top (y 2), x 7.5..12.5,
/// z 13.2..18.2, of which the floor shows z 16..18.2.
const SLAB: (std::ops::Range<u32>, u32, std::ops::Range<u32>) = (12..17, 10, 9..14);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Caster {
    None,
    Terrain,
    Plant,
    Log,
    Animal,
}

/// The receivers (the floor; a flat layer of plant cells at y 2 over x 2..20, z 2..16, which
/// shades nothing of its own: the sun's rays from its tops rise into open air), and `caster`
/// as the slab. The plant pass's list: the layer, and the slab when it is a plant.
fn scene(caster: Caster) -> (Scene, Vec<[u32; 4]>) {
    let mut s = Scene::empty().floor();
    let mut cells = Vec::new();
    let mut plant = |s: &mut Scene, x: u32, y: u32, z: u32| {
        s.part(x, y, z, PART_TRUNK);
        cells.push(pack_cell([x, y, z], 0, 0.0, false, SETTLED, 0));
    };
    for z in 2..16 {
        for x in 2..20 {
            plant(&mut s, x, 2, z);
        }
    }
    let (xs, y, zs) = SLAB;
    for z in zs.clone() {
        for x in xs.clone() {
            match caster {
                Caster::None => {}
                Caster::Terrain => s.solid(x, y, z, 2),
                Caster::Plant => plant(&mut s, x, y, z),
                Caster::Log => stamp(&mut s, x, y, z, PART_LOG, 0, 0.0),
                Caster::Animal => stamp(&mut s, x, y, z, PART_ANIMAL_INTERIM, 3, 0.0),
            }
        }
    }
    (s, cells)
}

fn look(sun: SunPath) -> CoreLook {
    CoreLook { primary: MESH_4X, sun, life: true, water: false, aa: Antialias::None, ..CoreLook::default() }
}

/// Straight down over the slab and the shadows it throws.
fn view() -> CoreView {
    CoreCamera::orthographic([12.0, 3.0, 12.0], 0.0, 90.0, 24.0).view(PIC)
}

fn is_plant(s: [u32; 4]) -> bool {
    kind(s) == 2
}

/// The floor's top (the soil at y 1), by the surface's cell.
fn is_floor(s: [u32; 4]) -> bool {
    kind(s) == 1 && (s[0] >> 12) & 511 == 1
}

/// Of the pixels `keep` passes that show the same surface in both, those where `a` is darker
/// than `b` by more than 4 levels (the summed channels), over the plants and over the floor.
fn darker(a: &Shot, b: &Shot, keep: &[bool]) -> (usize, usize) {
    let lum = |s: &Shot, p: usize| -> i32 { (0..3).map(|c| i32::from(s.rgba[4 * p + c])).sum() };
    let n = |f: fn([u32; 4]) -> bool| {
        (0..a.surface.len()).filter(|&p| keep[p] && a.surface[p] == b.surface[p] && f(a.surface[p]) && lum(a, p) + 4 < lum(b, p)).count()
    };
    (n(is_plant), n(is_floor))
}

/// Of the pixels `keep` passes that show the same surface in both, those whose colour differs
/// by more than 4 levels in a channel.
fn apart(a: &Shot, b: &Shot, keep: &[bool]) -> usize {
    (0..a.surface.len()).filter(|&p| keep[p] && a.surface[p] == b.surface[p] && step(&a.rgba, &b.rgba, p) > 4).count()
}

/// **With the plants drawn, the terrain sun keeps the terrain's shadow as the full sun casts
/// it, and a plant, a log or an interim animal casts none, on the floor or on plants; the full
/// sun draws as before once the terrain sun has drawn.** The receivers (floor, a flat layer of
/// listed plant cells) and one slab overhead, each kind in turn: terrain, a plant (listed and
/// in the volume), a log, an interim animal (solid: glyph 3, no pore). Straight down, plants on,
/// the app's mesh primary.
/// - Each non-terrain slab: the terrain sun's frame is the frame of the receivers alone under
///   the same sun wherever the surface is the same (it casts nothing); under the full sun the
///   slab darkens the receivers at 30 or more plant and 30 or more floor pixels (the check is
///   not idle).
/// - The terrain slab: the terrain sun's frame is the full sun's, on the pixels where the
///   receivers alone draw the same under both suns (the full sun also lets the plant layer
///   shade its own edges and the floor beside it, which the terrain sun rightly does not:
///   those pixels say nothing of the terrain's shadow); and there the slab darkens 30 or more
///   plant and floor pixels under the terrain sun (its shadow is drawn).
/// - The full sun's frame of the receivers drawn first and again after every terrain-sun frame
///   is the same byte for byte, and the app's sun then draws the full sun's picture.
/// Rejects a plant shade that still traces the stop geometry or marches the plant bricks under
/// the terrain sun, mesh passes that do, a terrain sun that drops the terrain from either, and
/// a terrain-sun frame that leaves the full sun's plant shade or shade passes swapped.
#[test]
fn with_plants_drawn_the_terrain_sun_keeps_terrain_shadows_and_drops_every_other_caster() {
    let Some(mut rig) = plant_rig(true) else { return };
    if !rig.gpu.ray_queries() {
        eprintln!("skipped: the device has no ray queries");
        return;
    }
    let (bare, bare_cells) = scene(Caster::None);
    load_plants(&mut rig, &bare, &bare_cells);
    let mut core = rig.core();
    let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
    assert!(pipes.plant_shade().is_some(), "the plants' hardware shade did not compile");
    core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
    core.set_split_plants(true);
    let view = view();
    let full_first = frame(&rig, &mut core, &bare, &view, look(SunPath::Hardware));
    assert!(core.hardware_sun_drawn(), "the full sun's frame did not trace");
    let alone = frame(&rig, &mut core, &bare, &view, look(SunPath::HardwareTerrain));
    assert!(core.hardware_sun_drawn(), "the terrain sun's frame did not trace");
    assert!(full_first.surface.iter().filter(|s| is_plant(**s)).count() >= 1000, "the fixture: under 1000 plant pixels in view");
    let every = vec![true; alone.surface.len()];
    // Where the receivers alone shade nothing of their own under the full sun.
    let unshaded: Vec<bool> = (0..alone.surface.len()).map(|p| alone.surface[p] == full_first.surface[p] && step(&alone.rgba, &full_first.rgba, p) <= 4).collect();
    let self_shaded = darker(&full_first, &alone, &every);
    let mut rows = Vec::new();
    for caster in [Caster::Terrain, Caster::Plant, Caster::Log, Caster::Animal] {
        let (s, cells) = scene(caster);
        load_plants(&mut rig, &s, &cells);
        core.rebuild_bricks(&rig.gpu).unwrap();
        let terrain_sun = frame(&rig, &mut core, &s, &view, look(SunPath::HardwareTerrain));
        assert!(core.hardware_sun_drawn(), "{caster:?}: the terrain sun's frame did not trace");
        let full = frame(&rig, &mut core, &s, &view, look(SunPath::Hardware));
        assert!(core.hardware_sun_drawn(), "{caster:?}: the full sun's frame did not trace");
        if caster == Caster::Terrain {
            let off = apart(&terrain_sun, &full, &unshaded);
            let (plants, floor) = darker(&terrain_sun, &alone, &unshaded);
            rows.push((caster, off, plants, floor));
            assert!(off <= 10, "the terrain's shadow under the terrain sun differs from the full sun's at {off} pixels");
            assert!(plants >= 30 && floor >= 30, "the terrain slab darkens only {plants} plant and {floor} floor pixels under the terrain sun: its shadow is lost");
        } else {
            let cast = apart(&terrain_sun, &alone, &every);
            let (plants, floor) = darker(&full, &full_first, &every);
            rows.push((caster, cast, plants, floor));
            assert!(plants >= 30 && floor >= 30, "the fixture: the {caster:?} slab shades only {plants} plant and {floor} floor pixels under the full sun");
            assert!(cast <= 10, "the {caster:?} slab changes {cast} pixels of the receivers under the terrain sun: it casts shade");
        }
    }
    eprintln!("receivers self-shaded under the full sun (plants, floor): {self_shaded:?}; (caster, pixels apart, plant px, floor px): {rows:?}");
    load_plants(&mut rig, &bare, &bare_cells);
    core.rebuild_bricks(&rig.gpu).unwrap();
    let full_again = frame(&rig, &mut core, &bare, &view, look(SunPath::Hardware));
    same_picture(&full_again, &full_first, "the full sun after the terrain sun has drawn");
    let app = frame(&rig, &mut core, &bare, &view, look(SunPath::HardwarePlantMarch));
    assert!(core.hardware_sun_drawn(), "the app's sun after the terrain sun did not trace");
    let off = apart(&app, &full_first, &vec![true; app.surface.len()]);
    assert!(off <= 10, "the app's sun after the terrain sun differs from the full sun at {off} pixels");
    rig.no_errors();
}

/// **The plant pass's parts the bench reads add up to the plant pass.** On a frame with the
/// split plant shade (visibility, plan, jobs, shade all run) under the full sun with a plant
/// slab overhead: visibility + plan + jobs + shade equals `plants` within a nanosecond (each
/// part is a difference of the same timestamps, so their sum telescopes to the pass's own; a
/// nanosecond is a tick of the timer and far above the doubles' rounding), every part is
/// non-negative and the cull lies inside the visibility pass (`plant_cull <= plant_vis`; so
/// the five names `PLANT_PASS_NAMES` lists sum to the pass plus the cull wherever the cull
/// runs; the bench's reader must leave `free_plant_cull` out of a sum). Rejects a part read off
/// the wrong pair of timestamps, or a stamp left unwritten.
#[test]
fn the_plant_parts_add_up_to_the_plant_pass() {
    let Some(mut rig) = plant_rig(true) else { return };
    if !rig.gpu.ray_queries() {
        eprintln!("skipped: the device has no ray queries");
        return;
    }
    let (s, cells) = scene(Caster::Plant);
    load_plants(&mut rig, &s, &cells);
    let mut core = rig.core();
    let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
    core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
    core.set_split_plants(true);
    core.sync_meshes(&rig.gpu, &rig.r, &s.cells).expect("sync meshes");
    let mut seen = 0;
    for sun in [SunPath::Hardware, SunPath::HardwareTerrain, SunPath::HardwareTerrain] {
        let (_, times) = core.render(&rig.gpu, &rig.r, &view(), look(sun), PIC).expect("core frame");
        let Some(t) = times else { continue };
        seen += 1;
        let parts = [t.plant_vis, t.plant_cull, t.plant_plan, t.plant_jobs, t.plant_shade];
        assert!(parts.iter().all(|ms| ms.is_finite() && *ms >= 0.0), "{sun:?}: a part is negative or not finite: {parts:?}");
        let sum = t.plant_vis + t.plant_plan + t.plant_jobs + t.plant_shade;
        assert!((sum - t.plants).abs() <= 1e-6, "{sun:?}: vis + plan + jobs + shade = {sum} ms, the pass {} ms", t.plants);
        assert!(t.plant_cull <= t.plant_vis, "{sun:?}: the cull {} ms outside the visibility pass {} ms", t.plant_cull, t.plant_vis);
        assert!(t.plants > 0.0, "{sun:?}: the plant pass took no time: it did not run");
    }
    if seen == 0 {
        eprintln!("skipped: the device gave no timestamps");
    } else {
        eprintln!("plant parts checked on {seen} timed frames");
    }
    rig.no_errors();
}
