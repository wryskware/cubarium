//! LIFE-TESTS: independent checks of RC-LIFE, the animals and plants in the render core
//! (`render_core/life.rs`, `shaders/rcore_figure.wgsl`, `rcore_plant.wgsl`). Expectations come
//! from geometry worked by hand (a unit model cube seen straight down, the ring's slab), tiny
//! hand-built scenes and frames, and the core's own outputs (its surface key and depth with
//! the passes off); never from recorded pictures. GPU tests skip without an adapter.
//!
//! A child of `core_tests`, so it shares that module's rig, scenes and readbacks.
#![forbid(unsafe_code)]

use super::*;
use crate::figures::{
    CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, MAX_FIGS, MAX_TILES,
    MAX_VOXELS, PaletteEntry, pack_core,
};
use crate::plants::{PlantMotion, PlantRec, SETTLED, pack_cell};
use crate::wgpu_backend::render_core::life::laps;
use crate::wgpu_backend::render_core::Primary;

// --- the ring's laps (CPU) ---------------------------------------------------------------------

/// Where the ray `(o, d)` is inside the slab `0 <= y <= h`, `0 <= z <= d` for `0 <= t <= reach`:
/// the slab clip worked out here, independently of `laps`.
fn in_slab(o: Vec3, dir: Vec3, h: f32, d: f32, reach: f32) -> Option<(f32, f32)> {
    let (mut t0, mut t1) = (0.0f32, reach);
    for (lo, hi, oa, da) in [(0.0, h, o[1], dir[1]), (0.0, d, o[2], dir[2])] {
        if da == 0.0 {
            if oa < lo || oa > hi {
                return None;
            }
        } else {
            let (a, b) = ((lo - oa) / da, (hi - oa) / da);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
    }
    (t0 <= t1).then_some((t0, t1))
}

/// The laps a ray of the picture meets inside today's wide strip (640 x 128 x 96) that `laps`
/// (margin 8) leaves out, over views at each of `zooms` from along the ring both ways and
/// across it, steep and shallow, both projections, focused mid-lap and either side of the
/// seam: for a grid four times finer than the pass's own (with the picture's corners), each
/// ray's x where it enters and leaves the slab (x is monotone along a ray, so the laps
/// between are met too), with no margin at all; the margin `laps` is given is only slack.
fn missed_laps(zooms: &[f32]) -> Vec<String> {
    const SIZE: (u32, u32) = (192, 108);
    const N: u32 = 128;
    let world = (640u32, 128u32, 96u32);
    let mut missed = Vec::new();
    for yaw in [0.0f32, 45.0, 90.0, 180.0, 270.0, 315.0] {
        for pitch in [5.0f32, 30.0, 90.0] {
            for &zoom in zooms {
                for fx in [3.0f32, 320.0, 637.0] {
                    for (what, cam) in [
                        ("perspective", CoreCamera::perspective([fx, 40.0, 48.0], yaw, pitch, 35.0, zoom)),
                        ("parallel", CoreCamera::orthographic([fx, 40.0, 48.0], yaw, pitch, zoom)),
                    ] {
                        let view = cam.view(SIZE);
                        let got = laps(&view, SIZE, world, 8.0);
                        let mut met = std::collections::BTreeSet::new();
                        for j in 0..=N {
                            for i in 0..=N {
                                let q = [SIZE.0 as f32 * i as f32 / N as f32, SIZE.1 as f32 * j as f32 / N as f32];
                                let (o, d) = view.rays.at(q);
                                let Some((t0, t1)) = in_slab(o, d, world.1 as f32, world.2 as f32, view.rays.reach) else { continue };
                                for t in [t0, t1] {
                                    met.insert(((o[0] + d[0] * t) / world.0 as f32).floor() as i32);
                                }
                            }
                        }
                        let out: Vec<_> = met.iter().filter(|l| !got.contains(l)).collect();
                        if !out.is_empty() {
                            missed.push(format!("{what} yaw {yaw} pitch {pitch} zoom {zoom} focus x {fx}: rays meet laps {met:?}, laps gives {got:?}"));
                        }
                    }
                }
            }
        }
    }
    missed
}

/// Every lap a ray of the picture meets inside the world is drawn, from close up to an
/// overview of the strip (zoom 1500). A cap that kept the far laps and dropped the near
/// ones, or a coarse grid that missed a corner, fails here.
#[test]
fn laps_hold_every_lap_the_pictures_rays_meet_in_the_world() {
    let missed = missed_laps(&[60.0, 300.0, 1500.0]);
    assert!(missed.is_empty(), "{} views miss laps, e.g.\n{}", missed.len(), missed[..missed.len().min(6)].join("\n"));
}

/// DEFECT (LIFE-TESTS, 2026-10-20): at the farthest zoom (`ZOOM_MAX`) the animals and plants
/// are left out of laps the core's rays reach, so terrain is drawn there without them. Two
/// causes. (1) `laps` keeps at most `MAX_LAPS` (8) laps from its first: a parallel overview
/// at zoom 4096 is 7282 voxels wide and sees 11 to 13 laps of the 640 strip (yaw 0 pitch 30,
/// focus x 320: rays meet laps -6..=6, `laps` gives -6..2), and a perspective view across
/// the strip sees 9 (-4..=4 against -4..4). (2) Its 33 x 33 ray grid assumes the x extremes
/// lie on rays through the picture's border, but a ray's reach (zoom + 1200) bounds the
/// visible region by a sphere, so the extreme can lie inside the picture: perspective yaw 45
/// pitch 30 zoom 4096 (192 x 108) has an interior ray, at pixel (138.75, 31.2), meeting the
/// world 151.6 voxels past the last lap given (margin 8 or 48 alike); zooms up to 3500 are
/// clear. Minimal repro: this test (`missed_laps` lists each view). Fixed in RC-LOD: `laps` is
/// the mesh raster's lap law, exact over the frustum and the slab, with no lap cap of its own.
#[test]
fn laps_hold_every_lap_the_pictures_rays_meet_at_the_farthest_zoom() {
    let missed = missed_laps(&[ZOOM_MAX]);
    assert!(missed.is_empty(), "{} views miss laps, e.g.\n{}", missed.len(), missed[..missed.len().min(6)].join("\n"));
}

// --- packing the frame for the core (CPU) ------------------------------------------------------

fn tile(pos: [f32; 3], palette: u32) -> FigureTile {
    FigureTile {
        first: 0,
        count: 1,
        pos,
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        centre: [0.0, 0.5, 0.0],
        radius: 1.0,
        pose: [0.0; 4],
        palette,
        bones: None,
    }
}

fn figure(id: u64, a: FigureTile, b: Option<FigureTile>, weight_b: f32) -> FigureInstance {
    FigureInstance {
        id,
        a,
        b,
        weight_b,
        alpha: 1.0,
        highlight: 0.0,
    }
}

fn palette(colours: &[[f32; 3]]) -> Vec<PaletteEntry> {
    colours.iter().map(|&base| PaletteEntry { base, emit: None }).collect()
}

/// A packed figure as the GPU reads it (`Fig` in `figure.wgsl`, 48 bytes): `anchor` (-, -,
/// tile B's weight, the fade), `tiles` (A, B or -1, the frame index, -).
#[derive(Clone, Copy, Debug)]
struct Fig {
    anchor: [f32; 4],
    tiles: [i32; 4],
}

fn figs(p: &crate::figures::Packed) -> Vec<Fig> {
    let word = |b: &[u8], i: usize| [b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]];
    p.core_bytes()[1]
        .chunks_exact(48)
        .map(|b| Fig {
            anchor: std::array::from_fn(|i| f32::from_le_bytes(word(b, i))),
            tiles: std::array::from_fn(|i| i32::from_le_bytes(word(b, 4 + i))),
        })
        .collect()
}

/// Tile `t`'s first bone in the packed bone list (`rig.x`, the tile's ninth vec4), or -1.
fn tile_rig(p: &crate::figures::Packed, t: i32) -> i32 {
    let b = &p.core_bytes()[0][t as usize * 144 + 128..];
    i32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// A packed figure names the frame figure it came from (the surface's kind 3 x, for
/// picking), not its place in the packed list: here the frame's first figure cannot be
/// held (its palette entry is not in the frame) and is dropped, so packed figure 0 is frame
/// figure 1. A cross-fade keeps tile B and its weight; a figure without tile B gets weight
/// 0 whatever the frame says (the composite would otherwise fade its only tile out). The
/// draws name each figure's tiles, A then B, with their cells.
#[test]
fn pack_core_names_frame_figures_and_keeps_b_weights_only_with_a_tile_b() {
    let mut b = tile([5.5, 2.0, 3.5], 1);
    b.first = 7;
    b.count = 3;
    let frame = FigureFrame {
        figures: vec![
            figure(10, tile([1.5, 2.0, 3.5], 9), None, 0.0),
            figure(11, tile([5.5, 2.0, 3.5], 0), Some(b), 0.25),
            figure(12, tile([9.5, 2.0, 3.5], 1), None, 0.6),
        ],
        palette: palette(&[[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]),
        ..Default::default()
    };
    let p = pack_core(&frame, 4);
    assert_eq!((p.figs.len(), p.dropped), (2, 1));
    let f = figs(&p);
    let (f0, f1) = (f[0], f[1]);
    assert_eq!(f0.tiles[2], 1, "packed figure 0 is frame figure 1");
    assert_eq!(f1.tiles[2], 2, "packed figure 1 is frame figure 2");
    assert!(f0.tiles[0] >= 0 && f0.tiles[1] >= 0 && f0.tiles[0] != f0.tiles[1]);
    assert_eq!(f0.anchor[2], 0.25, "a cross-fade keeps tile B's weight");
    assert_eq!(f1.tiles[1], -1);
    assert_eq!(f1.anchor[2], 0.0, "no tile B: no B weight");
    assert!(p.core_has_b());
    let draws: Vec<_> = p.core_draws().collect();
    assert_eq!(draws, vec![
        (f0.tiles[0] as u32, 0, 1, 0, false),
        (f0.tiles[1] as u32, 7, 3, 0, true),
        (f1.tiles[0] as u32, 0, 1, 1, false),
    ]);
    // Without any tile B the composite skips layer B.
    let a_only = FigureFrame { figures: vec![frame.figures[2]], ..frame.clone() };
    assert!(!pack_core(&a_only, 4).core_has_b());
}

/// A rigged tile's bones are copied into the packed bone list and the tile points at its own
/// copy; a tile whose bones run past the frame's is drawn unrigged (-1), never pointing at
/// another figure's or unwritten bones.
#[test]
fn pack_core_gives_each_rigged_tile_its_own_bones() {
    let bone = |k: f32| [[1.0, 0.0, 0.0, k], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let rigged = |first: u32, n: u32| FigureTile { bones: Some((first, n)), ..tile([1.5, 2.0, 3.5], 0) };
    let frame = FigureFrame {
        figures: vec![
            figure(1, rigged(1, 2), None, 0.0),
            figure(2, rigged(3, 2), None, 0.0),
            figure(3, rigged(4, 3), None, 0.0),
        ],
        palette: palette(&[[1.0, 0.0, 0.0]]),
        bones: (0..5).map(|k| bone(k as f32)).collect(),
        ..Default::default()
    };
    let p = pack_core(&frame, 4);
    assert_eq!(p.figs.len(), 3);
    let f = figs(&p);
    let rig = |k: usize| tile_rig(&p, f[k].tiles[0]);
    assert_eq!(p.bones.len(), 4);
    for (f, from) in [(0usize, 1usize), (1, 3)] {
        let at = rig(f) as usize;
        assert_eq!(&p.bones[at..at + 2], &frame.bones[from..from + 2], "figure {f}'s bones");
    }
    assert_eq!(rig(2), -1, "bones past the frame's: unrigged");
}

/// When the buffers fill, figures are left out whole, never half written: tiles and figures
/// stay within the pass's limits, every draw names a held tile of a held figure with cells
/// inside the model buffer, and a cross-fade whose tile B no longer fits keeps tile A at full
/// weight. 1023 cross-fades (2046 tiles), one plain figure (2047), then a cross-fade whose
/// tile A is the last tile that fits, then more than the figure limit.
#[test]
fn pack_core_leaves_whole_figures_out_when_the_buffers_are_full() {
    let pal = palette(&[[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
    let fade = |id| figure(id, tile([1.5, 2.0, 3.5], 0), Some(tile([1.5, 2.0, 3.5], 1)), 0.4);
    let mut figures: Vec<_> = (0..1023).map(fade).collect();
    figures.push(figure(5000, tile([1.5, 2.0, 3.5], 0), None, 0.0));
    figures.push(fade(5001));
    figures.extend((0..MAX_FIGS as u64).map(|id| figure(6000 + id, tile([1.5, 2.0, 3.5], 0), None, 0.0)));
    // And one whose cells run past the model buffer.
    figures.insert(3, figure(9000, FigureTile { first: MAX_VOXELS as u32 - 1, count: 2, ..tile([1.5, 2.0, 3.5], 0) }, None, 0.0));
    let n = figures.len();
    let p = pack_core(&FigureFrame { figures, palette: pal, ..Default::default() }, 4);
    assert!(p.tiles.len() <= MAX_TILES && p.figs.len() <= MAX_FIGS);
    assert_eq!(p.tiles.len(), MAX_TILES, "the tiles fill");
    assert_eq!(p.figs.len() + p.dropped, n, "every figure is held or counted dropped");
    let f = figs(&p);
    let last = f.iter().find(|f| f.tiles[2] == 1025).expect("the cross-fade on the last tile is held");
    assert_eq!((last.tiles[1], last.anchor[2]), (-1, 0.0), "tile B did not fit: tile A at full weight");
    assert!(f.iter().all(|f| f.tiles[2] != 3), "the figure past the model buffer is left out");
    for (t, first, count, f, _) in p.core_draws() {
        assert!((t as usize) < p.tiles.len() && (f as usize) < p.figs.len());
        assert!((first + count) as usize <= MAX_VOXELS);
    }
}

// --- the passes on the GPU -----------------------------------------------------------------------

/// The core's rig, with the plant pass when `plants` (the renderer then draws plants as
/// models, at the default supersample).
fn life_rig(plants: bool) -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams {
        plants: plants.then(PlantMotion::default),
        ..params()
    };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// [`Rig::load`] with the plant pass's cell list (plant 0, the still plant).
fn load_plants(rig: &mut Rig, scene: &Scene, cells: Vec<[u32; 4]>) {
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
        st.styles[1] = VoxelStyle::new([0.7, 0.2, 0.1], [0.7, 0.2, 0.1], [0.7, 0.2, 0.1]);
        let list = st.plants.expect("the plant pass's list");
        list.cells = cells;
        list.plants = vec![PlantRec::default()];
    });
    assert!(ok, "no staging slot free");
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

/// One model cell, every face open: at a tile's P it fills x and z within half a voxel of
/// P and y from P up one voxel.
fn one_cell_model(rig: &mut Rig) {
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
}

fn figure_sun_scene(rig: &mut Rig) -> CoreView {
    one_cell_model(rig);
    // Open sun, a roof displaced toward the sun, a trunk canopy and a roof
    // whose projected edge at x ~= 25.6 crosses the fourth cube.
    let figures = [5.5, 11.5, 18.5, 25.5].into_iter().enumerate().map(|(i, x)| {
        figure(i as u64, tile([x, 2.0, 12.5], 0), None, 0.0)
    }).collect();
    rig.r.set_figures(FigureFrame {
        figures,
        palette: palette(&[[0.7, 0.4, 0.1]]),
        ..Default::default()
    });
    let mut scene = Scene::empty().floor();
    for z in 8..12 {
        for x in 13..17 { scene.solid(x, 8, z, 2); }
        for x in 20..24 { scene.part(x, 8, z, PART_TRUNK); }
        scene.solid(29, 8, z, 2);
    }
    rig.load(&scene);
    CoreCamera::orthographic([16.0, 3.0, 12.5], 0.0, 90.0, 17.0).view(PIC)
}

#[test]
fn figure_sun_counts_fragment_asks_and_one_answer_per_drawn_cube() {
    let Some(mut rig) = life_rig(false) else { return };
    let view = figure_sun_scene(&mut rig);
    let mut core = rig.core();
    let ordinary = CoreLook { water: false, ..life() };
    let reference = rig.shot(&mut core, &view, ordinary);
    core.set_counting(&rig.gpu, true);
    let counted = rig.shot(&mut core, &view, ordinary);
    let counts = core.work_counts(&rig.gpu).unwrap();
    assert_eq!(reference.rgba, counted.rgba);
    assert_eq!(reference.surface, counted.surface);
    assert!(counts.figure_frags > 4 && counts.figure_suns > 4);
    assert_eq!(counts.figure_cube_suns, 0);
    let trial = CoreLook { figure_sun: super::super::FigureSun::PerCube, ..ordinary };
    let cached = rig.shot(&mut core, &view, trial);
    let counts = core.work_counts(&rig.gpu).unwrap();
    assert_eq!(counts.figure_cube_suns, 4);
    assert_eq!(counts.figure_suns, 0);
    assert_eq!(reference.surface, cached.surface);
    let mut centre = [false; 4];
    let mut crossed_edge = false;
    for (i, ((a, b), s)) in reference.rgba.chunks_exact(4).zip(cached.rgba.chunks_exact(4))
        .zip(&reference.surface).enumerate()
    {
        if kind(*s) != 3 {
            continue;
        }
        let figure = s[0] as usize;
        if figure == 3 && a != b {
            crossed_edge = true;
        }
        // The top-down view's middle row, within half a pixel of each cap centre.
        let centre_x = f64::from(PIC.0) / 2.0
            + ([5.5, 11.5, 18.5, 25.5][figure] - 16.0) * f64::from(PIC.1) / 17.0;
        if i % PIC.0 as usize == centre_x.floor() as usize && i / PIC.0 as usize == PIC.1 as usize / 2 {
            assert_eq!(a, b, "the cap centre of figure {figure}");
            centre[figure] = true;
        }
    }
    assert_eq!(centre, [true; 4]);
    assert!(crossed_edge, "the shadow line crosses the fourth cube");
    let switched_off = rig.shot(&mut core, &view, ordinary);
    assert_eq!(reference.rgba, switched_off.rgba);
    assert_eq!(core.work_counts(&rig.gpu).unwrap().figure_cube_suns, 0);
    rig.no_errors();
}

/// Two cores made before profiling share each diagnostic pipeline even
/// after the original warm set is dropped.
#[cfg(feature = "counters")]
#[test]
fn counted_figure_layers_compile_once_per_draw_path_across_warm_cores() {
    use super::super::{CorePipelines, FigureSun};

    let Some(mut rig) = life_rig(false) else { return };
    let view = figure_sun_scene(&mut rig);
    let gpu = &rig.gpu;
    let pipes = CorePipelines::build(gpu, rig.r.world_layout(), &rig.r.params()).unwrap();
    let mut first = RenderCore::with_pipelines(gpu, &rig.r, &pipes).unwrap();
    let mut second = RenderCore::with_pipelines(gpu, &rig.r, &pipes).unwrap();
    drop(pipes);
    let live = || gpu.device.get_internal_counters().hal.render_pipelines.read();
    let warm = live();
    assert!(warm > 0, "pipeline counters disabled");
    let march = CoreLook { water: false, figure_sun: FigureSun::March, ..life() };
    let cubes = CoreLook { figure_sun: FigureSun::PerCube, ..march };
    for look in [march, cubes] {
        rig.shot(&mut first, &view, look);
        assert_eq!(live(), warm, "an ordinary frame compiled a pipeline");
    }
    first.set_counting(gpu, true);
    second.set_counting(gpu, true);
    assert_eq!(live(), warm, "enabling counts compiled unused variants");
    for (look, extra) in [(march, 1isize), (cubes, 2)] {
        for core in [&mut first, &mut second] {
            rig.shot(core, &view, look);
            let counts = core.work_counts(gpu).unwrap();
            assert!(counts.figure_frags > 0);
            assert_eq!(counts.figure_suns > 0, look.figure_sun == FigureSun::March);
            assert_eq!(counts.figure_cube_suns > 0, look.figure_sun == FigureSun::PerCube);
            assert_eq!(live(), warm + extra, "one shared pipeline per measured path");
        }
    }
    rig.no_errors();
}

/// FIGURE-WHY: a counted frame (the animal layers drawn under statistics queries with the
/// timed pipelines, then again with the counting build) leaves the picture and the surface as
/// the uncounted frame has them, and so does the frame after it; its counts hold together:
/// each of the four one-voxel figures is one instance a draw, on every lap either drawn or
/// culled (drawn and culled add up to four a lap; each figure drawn at least once), every drawn
/// one in some distance band, none stood in for; the layer drawn and the uploads are counted; the body
/// cubes' statistics are present where the device has them and the fine models' are zero.
#[test]
fn a_counted_animal_frame_keeps_the_picture_and_its_counts_hold() {
    let Some(mut rig) = life_rig(false) else { return };
    assert_eq!(super::super::figure_why::FigureWhy::get(), super::super::figure_why::FigureWhy::Off,
        "run with CUBARIUM_FIGURE_WHY unset");
    let view = figure_sun_scene(&mut rig);
    let mut core = rig.core();
    let look = CoreLook { water: false, ..life() };
    let plain = rig.shot(&mut core, &view, look);
    core.set_counting(&rig.gpu, true);
    let counted = rig.shot(&mut core, &view, look);
    let n = core.work_counts(&rig.gpu).unwrap();
    core.set_counting(&rig.gpu, false);
    let again = rig.shot(&mut core, &view, look);
    assert!(plain.rgba == counted.rgba && plain.surface == counted.surface, "the counted frame changes the picture");
    assert!(plain.rgba == again.rgba && plain.surface == again.surface, "the frame after a counted one changes the picture");
    let l = n.life;
    assert_eq!(u64::from(l.figure_draws), l.figure_instances, "{l:?}");
    assert!(l.figure_instances >= 4, "{l:?}");
    assert_eq!(l.figure_instances + l.figure_culled_instances, 4 * u64::from(l.figure_laps), "{l:?}");
    assert_eq!(l.figure_instances_by_band.iter().sum::<u64>(), l.figure_instances, "{l:?}");
    assert_eq!(l.figure_hidden_instances, 0, "{l:?}");
    assert!(l.figure_layer_px[0] > 0 && l.figure_upload_bytes > 0, "{l:?}");
    assert!(n.figure_frags > 0, "{n:?}");
    let has_stats = rig.gpu.device.features().contains(wgpu::Features::PIPELINE_STATISTICS_QUERY);
    assert_eq!(n.figure_stats.is_some(), has_stats, "{n:?}");
    if let Some(s) = n.figure_stats {
        let c = s.coarse;
        assert!(c.vertices > 0 && c.fragments > 0, "{s:?}");
        assert!(0 < c.primitives_out && c.primitives_out <= c.primitives_in, "{s:?}");
        assert_eq!(s.fine, Default::default(), "no fine model drew: {s:?}");
    }
    eprintln!("counted animal frame: {n:?}");
    rig.no_errors();
}

fn life() -> CoreLook {
    CoreLook { life: true, ..plain() }
}

#[test]
fn vine_cells_leave_skin_and_live_figures_visible_in_front_of_the_wall() {
    vine_figure_occlusion(life());
}

#[test]
fn one_sample_vines_bound_skin_and_live_depth_to_the_figure() {
    vine_figure_occlusion(CoreLook { primary: Primary::Mesh { samples: 1 }, ..life() });
}

fn vine_figure_occlusion(base: CoreLook) {
    use crate::fine::{FineStyle, LodLook};
    use crate::frig::{IDENTITY, bending_cylinder};
    use crate::voxel::{PART_CROWN_HEART, ROLE_VINE_MARK};
    use crate::wgpu_backend::render_core::{FineInstance, FineLive, FinePlace, FineScene};

    let Some(mut rig) = rig_with_params(VoxelParams {
        plants: None,
        effects: crate::sunvis::Effects { shadows: false, ao: false, ..params().effects },
        ..params()
    }) else { return };
    let model_rig = std::sync::Arc::new(bending_cylinder(0.05, 0.25, 0.06, 1.0, 24, 0.02));
    let model = crate::fine_skin::model("figure", &model_rig, 0.125, 8, 1).unwrap();
    let live = FineLive { model: 0, rig: model_rig, unit_m: 0.125 };
    let body = |z| FigureFrame {
        figures: vec![figure(7, tile([10.0, 5.05, z], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    };
    one_cell_model(&mut rig);
    rig.r.set_figures(body(6.55));
    let mut scene = Scene::empty();
    scene.solid(11, 5, 7, 2);
    let style = VoxelStyle::new([0.1, 0.2, 0.7], [0.1, 0.2, 0.7], [0.1, 0.2, 0.7]).with_role(ROLE_VINE_MARK);
    rig.load_style(&scene, style);
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![model], live: Some(live), ..Default::default() })).unwrap();
    core.set_fine_poses(vec![IDENTITY; 2]);
    core.set_fine_instances(vec![
        FineInstance { key: 7, model: 0, place: FinePlace::Figure { id: 7, pose: Some((0, 2)), tint: 0 } },
    ], LodLook { fade_s: 0.0, ..Default::default() }, Some(0));

    // The rig is four voxels long along +x. At 16 pixels per voxel, the
    // picture centre is inside the covered cell; one voxel right is clear.
    let view = CoreCamera::orthographic([11.5, 5.5, 6.5], 0.0, 0.0, 4.0).view(PIC);
    let centre = (PIC.0 * (PIC.1 / 2) + PIC.0 / 2) as usize;
    let pixels = [centre, centre + 16];
    let look = CoreLook { water: false, haze: false, ..base };
    let mesh = matches!(look.primary, Primary::Mesh { .. });
    if mesh {
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
        core.set_counting(&rig.gpu, true);
    }
    let styles = [FineStyle::Skin, FineStyle::Live];
    let before = styles.map(|draw| {
        core.set_fine_style(draw);
        rig.shot(&mut core, &view, look)
    });

    scene.part(11, 5, 6, PART_CROWN_HEART);
    rig.load_style(&scene, style);
    core.rebuild_bricks(&rig.gpu).unwrap();
    if mesh { core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap(); }
    for (draw, before) in styles.into_iter().zip(before) {
        core.set_fine_style(draw);
        let covered = rig.shot(&mut core, &view, look);
        if mesh {
            let n = core.work_counts(&rig.gpu).unwrap();
            assert!(n.vine_pixels > 0);
            if super::super::super::mesh_core::vine_feedback() {
                let repeat = rig.shot(&mut core, &view, look);
                assert_eq!(repeat.surface, covered.surface);
                assert_eq!(repeat.rgba, covered.rgba);
                let warm = core.work_counts(&rig.gpu).unwrap();
                assert!(warm.vine_walks > 0, "the raster requested this vine tile");
            } else if super::super::super::mesh_core::figure_walk() {
                assert_eq!(n.vine_walks, 0, "the figure-walk control traces in raster only");
            } else {
                assert!(n.vine_walks > 0, "a vine inside a figure bound needs its blocker");
                assert_eq!(n.figure_vine_walks, 0, "animal fragments must never trace");
            }
        }
        let stats = core.fine_stats().unwrap();
        assert_eq!((stats.instances, stats.live), (1, u32::from(draw == FineStyle::Live)));
        for p in pixels {
            let hit = covered.surface[p];
            assert_eq!((kind(hit), hit[0]), (3, 0), "{draw:?} figure at pixel {p}");
            assert_eq!(hit, before.surface[p], "{draw:?} surface and depth at pixel {p}");
            assert_eq!(covered.rgba[4 * p..4 * p + 4], before.rgba[4 * p..4 * p + 4],
                "{draw:?} colour at pixel {p}");
        }
    }

    // Move the figure behind the solid support. It still spans the same pixels,
    // but the wall hides its centre and the exposed vine is picked there.
    rig.r.set_figures(body(8.55));
    let behind = rig.shot(&mut core, &view, look);
    assert_eq!((kind(behind.surface[centre]), behind.surface[centre][0]), (2, cell(11, 5, 6)));
    assert_eq!(kind(behind.surface[pixels[1]]), 3);
    if mesh {
        // The previous frame had a model here. Removing it must clear its tiles
        // even though the visible vine and the terrain mesh have not changed.
        rig.r.set_figures(FigureFrame::default());
        let empty = rig.shot(&mut core, &view, look);
        assert_eq!(kind(empty.surface[centre]), 2);
        if super::super::super::mesh_core::vine_feedback() {
            rig.shot(&mut core, &view, look);
        }
        let n = core.work_counts(&rig.gpu).unwrap();
        assert!(n.vine_pixels > 0);
        if super::super::super::mesh_core::vine_feedback() || super::super::super::mesh_core::masked_vines() {
            assert_eq!(n.vine_walks, 0, "an empty animal layer needs no vine walks");
        }
    }
    rig.no_errors();
}

/// A figure passes across a fine vine quad with open air behind both. The
/// uncovered reference proves that supporting rock cannot satisfy the depth test.
#[test]
fn animal_crosses_fine_vine_depth_in_both_directions() {
    use crate::voxel::{PART_CROWN_HEART, ROLE_VINE_MARK};
    use crate::wgpu_backend::render_core::vine::CopyDraw;
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    let mut scene = Scene::empty();
    scene.part(11, 5, 6, PART_CROWN_HEART);
    let blue = [0.1, 0.2, 0.7];
    rig.load_style(&scene, VoxelStyle::new(blue, blue, blue).with_role(ROLE_VINE_MARK));
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let view = CoreCamera::orthographic([11.5,5.5,6.5], 0., 0., 4.).view(PIC);
    let fine = || CopyDraw { sides: crate::wgpu_backend::render_core::vine::ALL_SIDES,
        origin: [8,0,0], lap: (0,0), ranges: None, weight_b: 0.,
        layers: [Some(std::sync::Arc::new(vec![[26 | 42 << 6 | 52 << 12 | 2 << 21 | 2 << 23, 0]])), None],
    };
    for samples in [1,4] {
        let look = CoreLook { primary: Primary::Mesh { samples }, water: false, haze: false,
            stamped: true, ..life() };
        rig.r.set_figures(FigureFrame::default());
        core.set_vine_draws(&rig.gpu, vec![fine()]).unwrap();
        core.set_counting(&rig.gpu, true);
        let wall = rig.shot(&mut core, &view, look);
        assert!(core.work_counts(&rig.gpu).unwrap().fine_vine_pixels > 0);
        let covered: Vec<_> = (0..wall.surface.len()).filter(|&p|
            kind(wall.surface[p]) == 2 && wall.surface[p][0] == cell(11,5,6)).collect();
        assert!(covered.len() > 4);
        for (z, expected) in [(5., 3), (8., 2), (5., 3)] {
            rig.r.set_figures(FigureFrame {
                figures: vec![figure(7, tile([11.5, 5.0, z], 0), None, 0.)],
                palette: palette(&[[0.7,0.1,0.03]]), ..Default::default()
            });
            let draw = rig.shot(&mut core, &view, look);
            assert!(covered.iter().all(|&p| kind(draw.surface[p]) == expected),
                "figure at z={z}, samples={samples}");
        }
        // Leave the old mesh installed while removing the plain mark. The same
        // rear figure now shows through its old pixels on this very draw.
        rig.r.set_figures(FigureFrame {
            figures: vec![figure(7, tile([11.5, 5.0, 8.], 0), None, 0.)],
            palette: palette(&[[0.7,0.1,0.03]]), ..Default::default()
        });
        rig.load_style(&Scene::empty(), VoxelStyle::new(blue,blue,blue).with_role(ROLE_VINE_MARK));
        core.sync_meshes(&rig.gpu, &rig.r, &Scene::empty().cells).unwrap();
        let gone = rig.shot(&mut core, &view, look);
        assert_eq!(core.work_counts(&rig.gpu).unwrap().fine_vine_pixels, 0);
        assert!(covered.iter().all(|&p| kind(gone.surface[p]) == 3));
        rig.load_style(&scene, VoxelStyle::new(blue,blue,blue).with_role(ROLE_VINE_MARK));
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    }
    rig.no_errors();
}

/// The final colour (rgba16f, linear, before the sky passes), a pixel at a time.
fn final_colour(gpu: &Gpu, core: &RenderCore) -> Vec<[f32; 4]> {
    let f16 = |b: u16| -> f32 {
        let (s, e, m) = (b >> 15, (b >> 10) & 31, f32::from(b & 1023));
        let v = match e {
            0 => m * 2f32.powi(-24),
            31 => f32::NAN,
            _ => (1.0 + m / 1024.0) * 2f32.powi(i32::from(e) - 15),
        };
        if s == 1 { -v } else { v }
    };
    read_raw(gpu, &core.targets.as_ref().unwrap().final_colour(core.drew_water).texture, 8)
        .chunks_exact(8)
        .map(|c| std::array::from_fn(|i| f16(u16::from_le_bytes([c[2 * i], c[2 * i + 1]]))))
        .collect()
}

/// The pixel centre's ray of a straight-down orthographic view: where it starts, (x, z).
fn ground(view: &CoreView, p: usize) -> (Vec3, f32, f32) {
    let (o, _) = view.rays.at([(p % PIC.0 as usize) as f32 + 0.5, (p / PIC.0 as usize) as f32 + 0.5]);
    (o, o[0], o[2])
}

/// How far (pixels, signed: + inside) a straight-down pixel centre at (x, z) is inside the
/// square `[x0, x0 + 1] x [z0, z0 + 1]`, for `px` voxels a pixel.
fn inside(x: f32, z: f32, x0: f32, z0: f32, px: f32) -> f32 {
    [x - x0, x0 + 1.0 - x, z - z0, z0 + 1.0 - z].into_iter().fold(f32::MAX, f32::min) / px
}

/// Straight down on the floor (top at y 2): an animal under a roof (y 8) is hidden and an
/// animal in the open shows. Exactly the open animal's top square (x 20..21, z 9..10, at y 3)
/// is surface kind 3, naming frame figure 1 (the hidden one is figure 0), at the top face's
/// view depth; no pixel under the roof shows an animal, and the roof is what the hidden
/// animal's pixel meets. Then a perspective view from above at an angle: each kind 3 pixel
/// wholly on the top face has a depth between its corners' (the nearest of its samples).
#[test]
fn an_animal_under_a_roof_is_hidden_and_one_in_the_open_names_its_frame_index() {
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![
            figure(1, tile([8.5, 2.0, 9.5], 0), None, 0.0),
            figure(2, tile([20.5, 2.0, 9.5], 0), None, 0.0),
        ],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    let mut scene = Scene::empty().floor();
    for z in 6..13 {
        for x in 4..13 {
            scene.solid(x, 8, z, 2);
        }
    }
    rig.load(&scene);
    let mut core = rig.core();
    let height = 16.0;
    let view = CoreCamera::orthographic([14.0, 3.0, 10.0], 0.0, 90.0, height).view(PIC);
    let px = height / PIC.1 as f32;
    let shot = rig.shot(&mut core, &view, life());
    let mut shown = 0;
    for (p, s) in shot.surface.iter().enumerate() {
        let (o, x, z) = ground(&view, p);
        let into = inside(x, z, 20.0, 9.0, px);
        if kind(*s) == 3 {
            shown += 1;
            assert_eq!(s[0], 1, "pixel {p} names frame figure {}", s[0]);
            assert!(into > -1.0, "pixel {p} at ({x}, {z}) is kind 3 outside the open animal's top");
            let depth = f32::from_bits(s[2]);
            assert!((depth - (o[1] - 3.0)).abs() < 1e-2, "pixel {p}: depth {depth}, the top face is at {}", o[1] - 3.0);
        } else {
            assert!(into < 1.0, "pixel {p} at ({x}, {z}) is inside the open animal's top but kind {}", kind(*s));
        }
        if inside(x, z, 8.0, 9.0, px) > 0.0 {
            assert_eq!((kind(*s), s[0]), (1, cell(x as u32, 8, z as u32)), "pixel {p}: the roof hides the animal");
        }
    }
    assert!(shown >= 9, "{shown} pixels show the open animal");

    let persp = CoreCamera::perspective([20.5, 3.0, 9.5], 30.0, 60.0, 35.0, 12.0).view(PIC);
    let shot = rig.shot(&mut core, &persp, life());
    let mut checked = 0;
    for (p, s) in shot.surface.iter().enumerate() {
        if kind(*s) != 3 {
            continue;
        }
        assert_eq!(s[0], 1);
        let (px_, py) = ((p % PIC.0 as usize) as f32, (p / PIC.0 as usize) as f32);
        let corners: Option<Vec<f32>> = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
            .into_iter()
            .map(|(dx, dy)| {
                let (o, d) = persp.rays.at([px_ + dx, py + dy]);
                let t = (o[1] - 3.0) / -d[1];
                let (x, z) = (o[0] + d[0] * t, o[2] + d[2] * t);
                (inside(x, z, 20.0, 9.0, 1.0) > 0.0).then(|| t * dot(d, persp.forward))
            })
            .collect();
        let Some(c) = corners else { continue };
        let (lo, hi) = c.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        let depth = f32::from_bits(s[2]);
        assert!(depth >= lo - 1e-2 && depth <= hi + 1e-2, "pixel {p}: depth {depth} outside its corners' {lo}..{hi}");
        checked += 1;
    }
    assert!(checked >= 20, "{checked} perspective pixels wholly on the top face");
    rig.no_errors();
}

/// Over the sky (an empty world), the final colour's alpha is the share of each pixel the
/// animal covers: 1 inside its top square, 0 well outside, and in all the square's area in
/// pixels (64 at 1/8 voxel a pixel), within half the edge pixels' count (4 samples a pixel).
/// No pixel goes above 1. Kind 3 is written exactly where the pixel is at least half
/// covered.
#[test]
fn coverage_over_the_sky_is_the_share_of_each_pixel_the_animal_covers() {
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile([20.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let height = 8.0;
    let view = CoreCamera::orthographic([20.3, 3.0, 12.6], 0.0, 90.0, height).view(PIC);
    let px = height / PIC.1 as f32;
    let shot = rig.shot(&mut core, &view, life());
    let colour = final_colour(&rig.gpu, &core);
    let (mut sum, mut edges) = (0.0f32, 0);
    for (p, c) in colour.iter().enumerate() {
        let (_, x, z) = ground(&view, p);
        let into = inside(x, z, 20.0, 12.0, px);
        let a = c[3];
        assert!(a <= 1.0 + 1e-3, "pixel {p}: alpha {a}");
        if into >= 1.0 {
            assert!((a - 1.0).abs() < 1e-3, "pixel {p} inside the square: alpha {a}");
        } else if into <= -1.0 {
            assert_eq!(a, 0.0, "pixel {p} outside the square: alpha {a}");
        } else {
            edges += 1;
        }
        sum += a;
        assert_eq!(kind(shot.surface[p]) == 3, a >= 0.5, "pixel {p}: alpha {a}, kind {}", kind(shot.surface[p]));
    }
    let area = 1.0 / (px * px);
    assert!((sum - area).abs() <= 0.5 * edges as f32, "covered {sum} pixels, the square is {area} ({edges} edge pixels)");
    rig.no_errors();
}

/// A cross-fade (tile A and tile B of one figure, here the same cube in red and in blue)
/// covers its pixels fully at any weight, and its colour is A's and B's mixed by tile B's
/// weight: at 0.3, 0.7 of the weight-0 picture and 0.3 of the weight-1 picture. A figure in
/// the same frame without a tile B, whatever weight the frame gives it, stays fully covered.
#[test]
fn a_cross_fade_covers_fully_and_mixes_tile_b_by_its_weight() {
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    let pal = palette(&[[0.8, 0.1, 0.05], [0.05, 0.2, 0.9]]);
    let frame = |w: f32| FigureFrame {
        figures: vec![
            figure(1, tile([18.5, 2.0, 12.5], 0), Some(tile([18.5, 2.0, 12.5], 1)), w),
            figure(2, tile([22.5, 2.0, 12.5], 0), None, 0.6),
        ],
        palette: pal.clone(),
        ..Default::default()
    };
    rig.r.set_figures(frame(0.0));
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let height = 8.0;
    let view = CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, height).view(PIC);
    let px = height / PIC.1 as f32;
    let mut at = |w: f32| {
        rig.r.set_figures(frame(w));
        rig.shot(&mut core, &view, life());
        final_colour(&rig.gpu, &core)
    };
    let (c0, c1, mid) = (at(0.0), at(1.0), at(0.3));
    let (mut faded, mut plain_) = (0, 0);
    for p in 0..c0.len() {
        let (_, x, z) = ground(&view, p);
        if inside(x, z, 18.0, 12.0, px) >= 1.0 {
            faded += 1;
            for (w, c) in [(0.0, c0[p]), (1.0, c1[p]), (0.3, mid[p])] {
                assert!((c[3] - 1.0).abs() < 1e-3, "pixel {p} at weight {w}: alpha {}", c[3]);
            }
            let apart = (0..3).map(|i| (c0[p][i] - c1[p][i]).abs()).fold(0.0, f32::max);
            assert!(apart > 0.05, "pixel {p}: tiles A and B look alike ({:?} {:?})", c0[p], c1[p]);
            for i in 0..3 {
                let want = 0.7 * c0[p][i] + 0.3 * c1[p][i];
                assert!((mid[p][i] - want).abs() <= 2e-3 + 2e-3 * want, "pixel {p} channel {i}: {} at weight 0.3, want {want}", mid[p][i]);
            }
        }
        if inside(x, z, 22.0, 12.0, px) >= 1.0 {
            plain_ += 1;
            assert!((mid[p][3] - 1.0).abs() < 1e-3, "pixel {p} of the figure without tile B: alpha {}", mid[p][3]);
        }
    }
    assert!(faded >= 20 && plain_ >= 20, "{faded} cross-fade and {plain_} plain pixels checked");
    rig.no_errors();
}

/// Slot 128 in B and slot 0 in A have the same low bits. They must depth-test as
/// different figures. Also check the last slot before the split and the first after it in A.
#[test]
fn figure_slots_across_the_low_bit_boundary_stay_distinct_in_both_layers() {
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    // Fill unused slots off camera.
    let mut figures: Vec<_> = (0..129).map(|i| figure(i, tile([6.5, 2.0, 12.5], 0), None, 0.0)).collect();
    figures[0].a = tile([20.5, 2.0, 12.5], 0);
    figures[127].a = tile([18.5, 2.0, 12.5], 0);
    figures[128] = figure(128, tile([22.5, 2.0, 12.5], 0), Some(tile([20.5, 4.0, 12.5], 0)), 0.5);
    rig.r.set_figures(FigureFrame { figures, palette: palette(&[[0.7, 0.1, 0.03]]), ..Default::default() });
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let view = b_view();
    let shot = rig.shot(&mut core, &view, life());
    let colour = final_colour(&rig.gpu, &core);
    for (x0, slot, alpha) in [(18.0, 127, 1.0), (20.0, 128, 0.5), (22.0, 128, 0.5)] {
        let mut checked = 0;
        for (p, &s) in shot.surface.iter().enumerate() {
            let (_, x, z) = ground(&view, p);
            if inside(x, z, x0, 12.0, 8.0 / PIC.1 as f32) >= 1.0 {
                assert_eq!((kind(s), s[0]), (3, slot), "pixel {p}");
                assert!((colour[p][3] - alpha).abs() < 1e-3, "pixel {p}: {:?}", colour[p]);
                checked += 1;
            }
        }
        assert!(checked > 0, "no interior pixels at x {x0}");
    }
    rig.no_errors();
}

/// More figures than the buffers hold: those past the figure limit are left out, nothing
/// else is drawn in their place, and the frame draws without a validation error. 2048 figures
/// at one place (drawn), the 2049th alone at another (left out).
#[test]
fn figures_past_the_buffers_are_left_out_and_draw_nothing() {
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    let mut figures: Vec<_> = (0..MAX_FIGS as u64).map(|id| figure(id, tile([18.5, 2.0, 12.5], 0), None, 0.0)).collect();
    figures.push(figure(99_999, tile([22.5, 2.0, 12.5], 0), None, 0.0));
    rig.r.set_figures(FigureFrame { figures, palette: palette(&[[0.7, 0.1, 0.03]]), ..Default::default() });
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let height = 8.0;
    let view = CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, height).view(PIC);
    let px = height / PIC.1 as f32;
    let shot = rig.shot(&mut core, &view, life());
    let colour = final_colour(&rig.gpu, &core);
    let mut held = 0;
    for (p, s) in shot.surface.iter().enumerate() {
        let (_, x, z) = ground(&view, p);
        if kind(*s) == 3 {
            assert!((s[0] as usize) < MAX_FIGS, "pixel {p} names frame figure {}", s[0]);
            held += 1;
        }
        if inside(x, z, 22.0, 12.0, px) > -1.0 {
            assert_eq!((kind(*s), colour[p][3]), (0, 0.0), "pixel {p}: the left-out figure drew");
        }
    }
    assert!(held >= 20, "{held} pixels show the held figures");
    rig.no_errors();
}

/// COVER-FAULTS: the fine pass's instances have figure slots of their own past the animals':
/// with a frame of [`MAX_FIGS`] animal figures (every slot the animals have) all 64 fine
/// instances in view still draw, and their records fit the figure buffer after the animals'
/// (no validation error). The room used to be what the animals left: here none.
#[test]
fn fine_instances_draw_beside_a_frame_full_of_animal_figures() {
    use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    let figures = (0..MAX_FIGS as u64).map(|id| figure(id, tile([18.5, 2.0, 12.5], 0), None, 0.0)).collect();
    rig.r.set_figures(FigureFrame { figures, palette: palette(&[[0.7, 0.1, 0.03]]), ..Default::default() });
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let cube = super::cover_put_indep::block(&[[0.1, 0.8, 0.2]], 1);
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![cube], ..Default::default() })).unwrap();
    let n = 64u32;
    let at = |i: u32| [15.5 + (i % 8) as f32, 2.0, 9.5 + (i / 8) as f32];
    core.set_fine_instances((0..n).map(|i| FineInstance { key: 1000 + u64::from(i), model: 0,
        place: FinePlace::Free { pos: at(i), heading: 0.0 } }).collect(), crate::fine::LodLook::default(), Some(0));
    let view = CoreCamera::orthographic([18.5, 3.0, 12.5], 0.0, 90.0, 16.0).view(PIC);
    rig.shot(&mut core, &view, life());
    let stats = core.fine_stats().expect("a fine pass");
    assert_eq!((stats.instances, stats.dropped), (n, 0), "every fine instance in view drew");
    rig.no_errors();
}

// --- LAYER-B-RECT: layer B over the cross-fading figures' rect only -------------------------------

/// Layer B's bytes a pixel, from its formats: 4 samples of rgba16f colour and slot high bits, r8 slot, rgba16f
/// emission and depth32.
const B_BYTES_PER_PX: u64 = crate::wgpu_backend::render_core::life::FIG_SAMPLES as u64 * (8 + 1 + 8 + 4);

/// The straight-down view the cross-fade tests share (12 x 8 voxels over the picture).
fn b_view() -> CoreView {
    CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, 8.0).view(PIC)
}

/// Where on the floor (y 2) the pixel `q` of the straight-down view looks.
fn floor_at(view: &CoreView, q: [f32; 2]) -> [f32; 3] {
    let (o, _) = view.rays.at(q);
    [o[0], 2.0, o[2]]
}

/// A frame of a red-to-blue cross-fade at weight `w` at each of `fading`, and a plain red
/// figure at `plain`.
fn fades(fading: &[[f32; 3]], plain: [f32; 3], w: f32) -> FigureFrame {
    let mut figures: Vec<_> = fading.iter().enumerate()
        .map(|(i, &p)| figure(i as u64 + 10, tile(p, 0), Some(tile(p, 1)), w))
        .collect();
    figures.push(figure(1, tile(plain, 0), None, 0.0));
    FigureFrame { figures, palette: palette(&[[0.8, 0.1, 0.05], [0.05, 0.2, 0.9]]), ..Default::default() }
}

/// The picture, the surface and the final colour's bytes of one frame.
fn b_shot(rig: &Rig, core: &mut RenderCore, view: &CoreView) -> (Shot, Vec<u8>) {
    let shot = rig.shot(core, view, life());
    let colour = read_raw(&rig.gpu, &core.targets.as_ref().unwrap().final_colour(core.drew_water).texture, 8);
    (shot, colour)
}

/// Two cores over one rig: B on its rect (the default) and the full-screen B (as before).
fn b_cores(rig: &Rig) -> (RenderCore, RenderCore) {
    let rect = rig.core();
    let mut full = rig.core();
    full.set_full_layer_b(true);
    (rect, full)
}

/// The rect core's frame against the full-screen core's: every byte of the picture, the
/// surface and the final colour alike.
fn same_as_full(rig: &Rig, rect: &mut RenderCore, full: &mut RenderCore, view: &CoreView, what: &str) -> Shot {
    let (a, ca) = b_shot(rig, rect, view);
    let (b, cb) = b_shot(rig, full, view);
    let differ = a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)).filter(|(p, q)| p != q).count();
    assert!(a.rgba == b.rgba, "{what}: {differ} picture pixels differ from the full-screen layers'");
    assert!(a.surface == b.surface, "{what}: the surface differs from the full-screen layers'");
    assert!(ca == cb, "{what}: the final colour differs from the full-screen layers'");
    assert!(a.surface.iter().any(|s| kind(*s) == 3), "{what}: no animal drawn (an idle check)");
    a
}

/// At eight pixels per voxel, the end animals' unit-radius bounds span the screen
/// by at least 18 rows or 36 columns, over a quarter of this 96 x 64 picture.
/// Moving the strip must keep both layers smaller than the full-screen reference.
#[test]
fn moving_animal_strips_keep_both_layers_small_and_match_full_screen_picks_and_colour() {
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    rig.load(&Scene::empty());
    let view = b_view();
    let (w, h) = PIC;
    let mut full = rig.core();
    full.set_full_layer_a(true);
    full.set_full_layer_b(true);
    for horizontal in [true, false] {
        // Start fresh for each orientation since layers retain their previous extent.
        let mut rect = rig.core();
        for quarter in [1, 3] {
            let (x, y) = (quarter * w / 4, quarter * h / 4);
            let pixels = if horizontal {
                [[2, y - 1], [w - 2, y + 1], [w / 2, y]]
            } else {
                [[x - 10, 2], [x + 10, h - 2], [x, h / 2]]
            };
            let [left, right, plain] = pixels.map(|[x, y]| floor_at(&view, [x as f32, y as f32]));
            rig.r.set_figures(fades(&[left, right], plain, 0.5));
            let shot = same_as_full(&rig, &mut rect, &mut full, &view, &format!("strip {pixels:?}"));
            for (i, [x, y]) in pixels.into_iter().enumerate() {
                let s = shot.surface[(y * w + x) as usize];
                assert_eq!((kind(s), s[0]), (3, i as u32), "pick at ({x}, {y})");
            }
            for (name, layer) in [("A", rect.layer_a()), ("B", rect.layer_b())] {
                let (_, size, bytes) = layer.unwrap();
                let screen = B_BYTES_PER_PX * u64::from(w * h);
                assert!(bytes > screen / 4 && bytes < screen, "strip {pixels:?} layer {name}: {size:?}, {bytes} bytes");
            }
        }
    }
    rig.no_errors();
}

/// A cross-fade at each corner and edge of the picture (its rect cut by the screen's edge)
/// draws exactly what the full-screen layer B draws, from a layer smaller than the screen
/// whose origin and size hold the fade's pixels.
#[test]
fn a_cross_fade_at_each_edge_and_corner_draws_as_the_full_screen_layer_b() {
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    rig.load(&Scene::empty());
    let (mut rect, mut full) = b_cores(&rig);
    let view = b_view();
    let (w, h) = (PIC.0 as f32, PIC.1 as f32);
    let plain = floor_at(&view, [0.5 * w, 0.5 * h]);
    for (qx, qy) in [(1.0, 1.0), (0.5 * w, 1.0), (w - 1.0, 1.0), (1.0, 0.5 * h), (w - 1.0, 0.5 * h), (1.0, h - 1.0), (0.5 * w, h - 1.0), (w - 1.0, h - 1.0)] {
        let at = floor_at(&view, [qx, qy]);
        for weight in [0.0, 0.4, 1.0] {
            rig.r.set_figures(fades(&[at], plain, weight));
            same_as_full(&rig, &mut rect, &mut full, &view, &format!("a fade at pixel ({qx}, {qy}), weight {weight}"));
            let (origin, size, _) = rect.layer_b().expect("layer B");
            assert!(u64::from(size.0) * u64::from(size.1) < u64::from(PIC.0) * u64::from(PIC.1), "a fade at ({qx}, {qy}): layer B {size:?} is the screen's");
            assert!(origin.0 as f32 <= qx && qx < (origin.0 + size.0) as f32 && origin.1 as f32 <= qy && qy < (origin.1 + size.1) as f32,
                "a fade at ({qx}, {qy}): layer B {size:?} at {origin:?} misses it");
        }
    }
    rig.no_errors();
}

/// A figure moving away during its fade grows the rect past the layer (it is made again
/// mid-fade) with no pixel changed, through leaving the fade and entering a new one.
#[test]
fn a_rect_that_grows_mid_fade_changes_no_pixel() {
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    rig.load(&Scene::empty());
    let (mut rect, mut full) = b_cores(&rig);
    let view = b_view();
    let (w, h) = (PIC.0 as f32, PIC.1 as f32);
    let still = floor_at(&view, [0.3 * w, 0.5 * h]);
    let plain = floor_at(&view, [0.5 * w, 0.15 * h]);
    let mut sizes = Vec::new();
    for step in 0..6 {
        let weight = step as f32 / 5.0;
        let moving = floor_at(&view, [(0.3 + 0.1 * step as f32) * w, (0.5 + 0.06 * step as f32) * h]);
        rig.r.set_figures(fades(&[still, moving], plain, weight));
        same_as_full(&rig, &mut rect, &mut full, &view, &format!("step {step}"));
        sizes.push(rect.layer_b().expect("layer B").1);
    }
    let grew = sizes.windows(2).any(|p| p[1].0 * p[1].1 > p[0].0 * p[0].1);
    assert!(grew, "the layer never grew mid-fade: {sizes:?}");
    rig.r.set_figures(fades(&[], plain, 0.0));
    same_as_full(&rig, &mut rect, &mut full, &view, "after the fade");
    rig.r.set_figures(fades(&[floor_at(&view, [0.8 * w, 0.8 * h])], plain, 0.5));
    same_as_full(&rig, &mut rect, &mut full, &view, "a new fade");
    rig.no_errors();
}

/// Fades over the whole picture (every corner at once) take the full-screen layer at origin
/// 0, and draw what it draws.
#[test]
fn fades_over_the_whole_picture_take_the_full_screen_layer_b() {
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    rig.load(&Scene::empty());
    let (mut rect, mut full) = b_cores(&rig);
    let view = b_view();
    let (w, h) = (PIC.0 as f32, PIC.1 as f32);
    let corners: Vec<_> = [(2.0, 2.0), (w - 2.0, 2.0), (2.0, h - 2.0), (w - 2.0, h - 2.0)].iter().map(|&(x, y)| floor_at(&view, [x, y])).collect();
    rig.r.set_figures(fades(&corners, floor_at(&view, [0.5 * w, 0.5 * h]), 0.5));
    same_as_full(&rig, &mut rect, &mut full, &view, "fades at every corner");
    let (origin, size, _) = rect.layer_b().expect("layer B");
    assert_eq!((origin, size), ((0, 0), PIC), "fades at every corner");
    rig.no_errors();
}

/// Layer B's bytes: no fade keeps a 1 x 1 placeholder; one small fade a layer smaller than
/// the screen, at its size's bytes; fades over the picture the full screen's.
#[test]
fn layer_b_takes_a_placeholder_without_a_fade_its_rect_for_one_and_the_screen_past_the_cap() {
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let view = b_view();
    let (w, h) = (PIC.0 as f32, PIC.1 as f32);
    let plain = floor_at(&view, [0.5 * w, 0.5 * h]);
    rig.r.set_figures(fades(&[], plain, 0.0));
    rig.shot(&mut core, &view, life());
    assert_eq!(core.layer_b().expect("layer B").2, B_BYTES_PER_PX, "no fade: a 1 x 1 placeholder");
    rig.r.set_figures(fades(&[floor_at(&view, [0.25 * w, 0.25 * h])], plain, 0.5));
    rig.shot(&mut core, &view, life());
    let (_, size, bytes) = core.layer_b().expect("layer B");
    let screen = B_BYTES_PER_PX * u64::from(PIC.0) * u64::from(PIC.1);
    assert_eq!(bytes, B_BYTES_PER_PX * u64::from(size.0) * u64::from(size.1));
    assert!(bytes > B_BYTES_PER_PX && bytes < screen, "one small fade: {bytes} bytes ({size:?}), the screen's {screen}");
    let corners: Vec<_> = [(2.0, 2.0), (w - 2.0, 2.0), (2.0, h - 2.0), (w - 2.0, h - 2.0)].iter().map(|&(x, y)| floor_at(&view, [x, y])).collect();
    rig.r.set_figures(fades(&corners, plain, 0.5));
    rig.shot(&mut core, &view, life());
    assert_eq!(core.layer_b().expect("layer B").2, screen, "fades over the picture");
    rig.no_errors();
}

// --- VRAM-LAYER-A -------------------------------------------------------------------------------

fn a_cores(rig: &Rig) -> (RenderCore, RenderCore) {
    let rect = rig.core();
    let mut full = rig.core();
    full.set_full_layer_a(true);
    (rect, full)
}

#[test]
fn layer_a_at_each_edge_and_corner_matches_full_screen() {
    let Some(mut rig) = life_rig(false) else {
        return;
    };
    one_cell_model(&mut rig);
    rig.load(&Scene::empty());
    let (mut rect, mut full) = a_cores(&rig);
    let view = b_view();
    let (w, h) = (PIC.0 as f32, PIC.1 as f32);
    for (x, y) in [
        (1.0, 1.0),
        (w / 2.0, 1.0),
        (w - 1.0, 1.0),
        (1.0, h / 2.0),
        (w - 1.0, h / 2.0),
        (1.0, h - 1.0),
        (w / 2.0, h - 1.0),
        (w - 1.0, h - 1.0),
    ] {
        rig.r.set_figures(fades(&[], floor_at(&view, [x, y]), 0.0));
        same_as_full(
            &rig,
            &mut rect,
            &mut full,
            &view,
            &format!("layer A at {x}, {y}"),
        );
        let (origin, size, _) = rect.layer_a().unwrap();
        assert!(size.0 * size.1 < PIC.0 * PIC.1);
        assert!(origin.0 as f32 <= x && x < (origin.0 + size.0) as f32);
        assert!(origin.1 as f32 <= y && y < (origin.1 + size.1) as f32);
    }
    rig.no_errors();
}

#[test]
fn layer_a_grows_for_a_moving_herd_through_a_fade_without_changing_pixels() {
    let Some(mut rig) = life_rig(false) else {
        return;
    };
    one_cell_model(&mut rig);
    rig.load(&Scene::empty());
    let (mut rect, mut full) = a_cores(&rig);
    let view = b_view();
    let (w, h) = (PIC.0 as f32, PIC.1 as f32);
    let still = floor_at(&view, [0.3 * w, 0.5 * h]);
    let mut sizes = Vec::new();
    for step in 0..6 {
        let moving = floor_at(
            &view,
            [
                (0.3 + 0.1 * step as f32) * w,
                (0.5 + 0.06 * step as f32) * h,
            ],
        );
        rig.r
            .set_figures(fades(&[moving], still, step as f32 / 5.0));
        same_as_full(
            &rig,
            &mut rect,
            &mut full,
            &view,
            &format!("layer A herd step {step}"),
        );
        sizes.push(rect.layer_a().unwrap().1);
    }
    assert!(
        sizes.windows(2).any(|s| s[1].0 * s[1].1 > s[0].0 * s[0].1),
        "never grew: {sizes:?}"
    );
    rig.r.set_figures(fades(&[], still, 0.0));
    same_as_full(&rig, &mut rect, &mut full, &view, "layer A after fade");
    rig.no_errors();
}

#[test]
fn layer_a_full_screen_fallback_matches_and_never_exceeds_screen_bytes() {
    let Some(mut rig) = life_rig(false) else {
        return;
    };
    one_cell_model(&mut rig);
    rig.load(&Scene::empty());
    let (mut rect, mut full) = a_cores(&rig);
    let view = b_view();
    let (w, h) = (PIC.0 as f32, PIC.1 as f32);
    let corners: Vec<_> = [
        (2.0, 2.0),
        (w - 2.0, 2.0),
        (2.0, h - 2.0),
        (w - 2.0, h - 2.0),
    ]
    .iter()
    .map(|&(x, y)| floor_at(&view, [x, y]))
    .collect();
    rig.r
        .set_figures(fades(&corners, floor_at(&view, [0.5 * w, 0.5 * h]), 0.5));
    same_as_full(
        &rig,
        &mut rect,
        &mut full,
        &view,
        "layer A herd over screen",
    );
    assert_eq!(
        rect.layer_a().unwrap(),
        (
            (0, 0),
            PIC,
            B_BYTES_PER_PX * u64::from(PIC.0) * u64::from(PIC.1)
        )
    );
    rig.no_errors();
}

#[test]
fn layer_a_placeholder_small_herd_and_offscreen_frame_have_the_right_bytes_and_no_stale_pixels() {
    let Some(mut rig) = life_rig(false) else {
        return;
    };
    one_cell_model(&mut rig);
    rig.load(&Scene::empty());
    let (mut rect, mut full) = a_cores(&rig);
    let view = b_view();
    rig.r.set_figures(FigureFrame::default());
    rig.shot(&mut rect, &view, life());
    assert_eq!(rect.layer_a().unwrap().2, B_BYTES_PER_PX);
    rig.r.set_figures(fades(
        &[],
        floor_at(&view, [PIC.0 as f32 * 0.25, PIC.1 as f32 * 0.25]),
        0.0,
    ));
    same_as_full(&rig, &mut rect, &mut full, &view, "layer A small herd");
    let (_, size, bytes) = rect.layer_a().unwrap();
    assert_eq!(
        bytes,
        B_BYTES_PER_PX * u64::from(size.0) * u64::from(size.1)
    );
    assert!(bytes > B_BYTES_PER_PX && bytes < B_BYTES_PER_PX * u64::from(PIC.0) * u64::from(PIC.1));
    rig.r
        .set_figures(fades(&[], floor_at(&view, [-1000.0, -1000.0]), 0.0));
    let (a, ca) = b_shot(&rig, &mut rect, &view);
    let (b, cb) = b_shot(&rig, &mut full, &view);
    assert_eq!(a.rgba, b.rgba, "offscreen herd left stale layer A pixels");
    assert_eq!(a.surface, b.surface);
    assert_eq!(ca, cb);
    assert!(!a.surface.iter().any(|s| kind(*s) == 3));
    rig.no_errors();
}

// --- the plant pass ------------------------------------------------------------------------------

const DRY: (u32, u32, u32) = (20, 2, 12);
const WET: (u32, u32, u32) = (24, 2, 12);

/// The floor, a dry trunk cell and a wet one on it.
fn trunks() -> Scene {
    let mut s = Scene::empty().floor();
    s.part(DRY.0, DRY.1, DRY.2, PART_TRUNK);
    s.cells[idx(WET.0, WET.1, WET.2)] = VoxelTexel::pack(0, PART_TRUNK, 0.5, false, 0.0, 1);
    s
}

/// The surface at the pixel straight down over cell (x, z)'s centre.
fn over(view: &CoreView, shot: &Shot, (x, _, z): (u32, u32, u32)) -> [u32; 4] {
    let q = view.project([x as f32 + 0.5, 2.5, z as f32 + 0.5], PIC).expect("on screen");
    shot.surface[q[1] as usize * PIC.0 as usize + q[0] as usize]
}

fn down() -> CoreView {
    CoreCamera::orthographic([22.0, 3.0, 12.0], 0.0, 90.0, 12.0).view(PIC)
}

/// The core's walk leaves a dry plant cell out only when the plant pass draws it: with the
/// pass on and an empty plant list, the dry trunk's pixel meets the floor under it; with the
/// life passes off, or a renderer without the plant pass, it meets the stamped trunk; a wet
/// trunk (which the plant pass never draws) is met in every case.
#[test]
fn the_walk_leaves_a_dry_plant_cell_out_only_when_the_plant_pass_draws() {
    let view = down();
    for plants in [true, false] {
        let Some(mut rig) = life_rig(plants) else { return };
        if plants {
            load_plants(&mut rig, &trunks(), vec![]);
        } else {
            rig.load(&trunks());
        }
        let mut core = rig.core();
        for on in [true, false] {
            let shot = rig.shot(&mut core, &view, CoreLook { life: on, ..plain() });
            let at = format!("plant pass {plants}, life {on}");
            let dry = over(&view, &shot, DRY);
            if plants && on {
                assert_eq!((kind(dry), dry[0]), (1, cell(DRY.0, 1, DRY.2)), "{at}: the dry trunk's pixel");
            } else {
                assert_eq!((kind(dry), dry[0]), (2, cell(DRY.0, DRY.1, DRY.2)), "{at}: the dry trunk's pixel");
            }
            let wet = over(&view, &shot, WET);
            assert_eq!((kind(wet), wet[0]), (2, cell(WET.0, WET.1, WET.2)), "{at}: the wet trunk's pixel");
        }
        rig.no_errors();
    }
}

/// The plant pass draws a settled dry cell where the stamped cell was: the same surface cell,
/// face and kind 2 (at rest), and the stamped cell's view depth. A cell arriving that has not
/// begun to grow (scale 0) draws nothing: the picture and surface are the empty list's.
#[test]
fn the_plant_pass_draws_a_resting_cell_in_place_and_nothing_at_grow_in_zero() {
    let Some(mut rig) = life_rig(true) else { return };
    let view = down();
    let still = pack_cell([DRY.0, DRY.1, DRY.2], 0, 0.0, false, SETTLED, 0);
    load_plants(&mut rig, &trunks(), vec![still]);
    let mut core = rig.core();
    let stamped = rig.shot(&mut core, &view, CoreLook { life: false, ..plain() });
    let drawn = rig.shot(&mut core, &view, life());
    let (a, b) = (over(&view, &stamped, DRY), over(&view, &drawn, DRY));
    assert_eq!((kind(b), b[0], face(b)), (2, a[0], face(a)), "the plant pass's cell against the stamped cell");
    let (da, db) = (f32::from_bits(a[2]), f32::from_bits(b[2]));
    assert!((da - db).abs() < 1e-2, "depth {db}, the stamped cell's {da}");

    load_plants(&mut rig, &trunks(), vec![]);
    let empty = rig.shot(&mut core, &view, life());
    let unborn = pack_cell([DRY.0, DRY.1, DRY.2], 0, 0.0, false, 1.0e9, 0);
    load_plants(&mut rig, &trunks(), vec![unborn]);
    let zero = rig.shot(&mut core, &view, life());
    assert_eq!(kind(over(&view, &zero, DRY)), 1, "a cell at scale 0 is drawn");
    assert!(zero.rgba == empty.rgba, "a cell at scale 0 changes the picture");
    assert!(zero.surface == empty.surface, "a cell at scale 0 changes the surface");
    rig.no_errors();
}

/// The last allowed cell's visibility key must name the same texels, depth and
/// colour as cell zero. Unborn padding contributes nothing, including in the
/// counting pipeline. This exercises the instance+1 carry at the cell cap.
#[test]
fn the_plant_visibility_keeps_the_last_cell_and_counting_picture() {
    let Some(mut rig) = life_rig(true) else { return };
    let view = down();
    let still = pack_cell([DRY.0, DRY.1, DRY.2], 0, 0.0, false, SETTLED, 0);
    load_plants(&mut rig, &trunks(), vec![still]);
    let mut core = rig.core();
    let first = rig.shot(&mut core, &view, life());
    assert_eq!(kind(over(&view, &first, DRY)), 2, "the fixture draws a plant");
    let unborn = pack_cell([DRY.0, DRY.1, DRY.2], 0, 0.0, false, 1.0e9, 0);
    let mut cells = vec![unborn; crate::plants::MAX_PLANT_CELLS];
    *cells.last_mut().unwrap() = still;
    load_plants(&mut rig, &trunks(), cells);
    for counting in [false, true] {
        core.set_counting(&rig.gpu, counting);
        let last = rig.shot(&mut core, &view, life());
        assert!(last.rgba == first.rgba, "counting {counting}: the last cell changes the picture");
        assert!(last.surface == first.surface, "counting {counting}: the last cell changes the surface or depth");
    }
    rig.no_errors();
}

/// Two coincident trunk instances pass the glyph test, but only the first passes
/// strict depth. A counted draw must preserve that distinction.
#[test]
fn plant_counts_separate_candidates_from_depth_writes() {
    let Some(mut rig) = life_rig(true) else { return };
    let cell = pack_cell([DRY.0, DRY.1, DRY.2], 0, 0.0, false, SETTLED, 0);
    load_plants(&mut rig, &trunks(), vec![cell, cell]);
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let _ = rig.shot(&mut core, &down(), life());
    let counts = core.work_counts(&rig.gpu).unwrap();
    assert!(counts.plant_samples > 0);
    assert_eq!(counts.life.plant_cells, 2);
    assert_eq!(counts.plant_depth_writes, counts.plant_samples);
    assert_eq!(counts.plant_written, 2 * counts.plant_samples);
    assert_eq!(counts.plant_write_limit_samples, 0);
    rig.no_errors();
}

/// FIGURE-WHY: the plant and animal counters keep to their own slots of the one counter buffer.
/// A dry trunk alone, an animal beside it alone, then both, each one counted frame: with both,
/// every plant count is the trunk's alone and every animal count the animal's alone; alone,
/// each leaves the other's counts at zero. (Before FIGURE-WHY the animals' fragments, sun asks
/// and cube suns were added into slots 8..10, which the plants' neighbour, terrain and
/// depth-write counts read: an animal in view raised all three.)
#[test]
fn plant_and_animal_counters_keep_to_their_own_slots() {
    let Some(mut rig) = life_rig(true) else { return };
    one_cell_model(&mut rig);
    let trunk = pack_cell([DRY.0, DRY.1, DRY.2], 0, 0.0, false, SETTLED, 0);
    let animal = FigureFrame {
        figures: vec![figure(1, tile([17.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    };
    let view = down();
    load_plants(&mut rig, &trunks(), vec![trunk]);
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let mut counted = |animal: Option<&FigureFrame>, plant: bool| {
        rig.r.set_figures(animal.cloned().unwrap_or_default());
        load_plants(&mut rig, &trunks(), if plant { vec![trunk] } else { vec![] });
        let _ = rig.shot(&mut core, &view, life());
        core.work_counts(&rig.gpu).unwrap()
    };
    let plants_of = |c: &super::super::WorkCounts| [
        c.plant_frags, c.plant_written, c.plant_neighbour_frags, c.plant_terrain_frags,
        c.plant_depth_writes, c.plant_write_limit_samples, c.plant_hole_free_frags,
        c.plant_pixels, c.plant_samples, c.plant_texels, c.plant_suns,
    ];
    let animals_of = |c: &super::super::WorkCounts| [c.figure_frags, c.figure_suns, c.figure_cube_suns];
    let plant = counted(None, true);
    let alone = counted(Some(&animal), false);
    let both = counted(Some(&animal), true);
    assert!(plant.plant_frags > 0 && plant.plant_depth_writes > 0, "the trunk is drawn: {:?}", plants_of(&plant));
    assert!(alone.figure_frags > 0 && alone.figure_suns > 0, "the animal is drawn: {:?}", animals_of(&alone));
    assert_eq!(animals_of(&plant), [0; 3], "the trunk alone adds to the animal counts");
    assert_eq!(plants_of(&alone), [0; 11], "the animal alone adds to the plant counts");
    assert_eq!(plants_of(&both), plants_of(&plant), "the animal beside the trunk changes the plant counts");
    assert_eq!(animals_of(&both), animals_of(&alone), "the trunk beside the animal changes the animal counts");
    rig.no_errors();
}

/// A plant hides an animal under it: three by three dry trunk cells at y 6 over an animal on
/// the floor, straight down, and no pixel is an animal. With the plant list empty (the walk
/// still leaves the cells out, so only the plant pass's occluder could hide it) the animal
/// shows: the check is not idle.
#[test]
fn an_animal_under_a_plant_is_hidden() {
    let Some(mut rig) = life_rig(true) else { return };
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile([20.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    let mut scene = Scene::empty().floor();
    let mut cells = Vec::new();
    for z in 11..14 {
        for x in 19..22 {
            scene.part(x, 6, z, PART_TRUNK);
            cells.push(pack_cell([x, 6, z], 0, 0.0, false, SETTLED, 0));
        }
    }
    let view = CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, 8.0).view(PIC);
    load_plants(&mut rig, &scene, vec![]);
    let mut core = rig.core();
    let open = rig.shot(&mut core, &view, life());
    assert!(open.surface.iter().any(|s| kind(*s) == 3), "without the plant the animal shows");
    load_plants(&mut rig, &scene, cells);
    let hidden = rig.shot(&mut core, &view, life());
    let shown = hidden.surface.iter().filter(|s| kind(**s) == 3).count();
    assert_eq!(shown, 0, "{shown} pixels show the animal under the plant");
    assert_eq!(kind(over(&view, &hidden, (20, 6, 12))), 2, "the plant is drawn");
    rig.no_errors();
}

/// **RB-UNTANGLE-5 (Astra P2): a model put after a zoom draws in the rebound core.** A core
/// draws its renderer (no models yet); a renderer of the same world replaces it (the detail
/// zoom's path: the core rebound, the old renderer destroyed); then a model is put into the
/// new renderer's model pass and an animal of it set in the open. The rebound core draws the
/// animal (surface kind 3, naming its frame figure) at exactly the pixels a core made afresh
/// on the new renderer does. Rejects an animal pass still reading the replaced renderer's
/// model cells (the animal never shows).
#[test]
fn a_model_put_after_a_zoom_draws_in_the_rebound_core() {
    let Some(mut rig) = life_rig(false) else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut core = rig.core();
    let view = CoreCamera::orthographic([20.5, 3.0, 9.5], 0.0, 90.0, 16.0).view(PIC);
    rig.shot(&mut core, &view, life());

    let p = rig.r.params();
    let next = VoxelRenderer::new(&rig.gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let mut old = std::mem::replace(&mut rig.r, next);
    rig.target = Headless::new(&rig.gpu, &rig.r).expect("headless target");
    core.rebind(&rig.gpu, &rig.r);
    old.destroy(&rig.gpu);

    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile([20.5, 2.0, 9.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    rig.load(&scene);
    core.rebuild_bricks(&rig.gpu).expect("bricks rebuilt");
    let got = rig.shot(&mut core, &view, life());
    let mut fresh = rig.core();
    let want = rig.shot(&mut fresh, &view, life());
    let animal = |s: &Shot| -> Vec<(usize, u32)> {
        s.surface.iter().enumerate().filter(|(_, s)| kind(**s) == 3).map(|(p, s)| (p, s[0])).collect()
    };
    let (got, want) = (animal(&got), animal(&want));
    assert!(want.len() >= 9, "fixture: a fresh core draws {} animal pixels", want.len());
    assert!(!got.is_empty(), "the rebound core draws no animal: it reads the replaced renderer's models");
    assert_eq!(got, want, "the rebound core's animal differs from a fresh core's");
    rig.no_errors();
}

/// **RESOLVE-LEVELS: the render scale never changes which level a fine model draws.** One fine
/// figure (a skinned rod, four levels: 1/8 to 1 world voxel) seen orthographically, its
/// `target_px` set from the pixels a world voxel spans at its anchor in the 96x64 output so
/// the ideal level there is 1.25 (hand worked: ideal = log2(target / (px finest)); the nearest
/// level 1). Drawn at four samples and Smooth at 100 %, 67 % and 50 % of that output, it draws
/// level 1 every time, and the centre pixel's surface names the figure (kind 3, frame index 0)
/// at each. The fixture is shown sensitive first: picked by the render target's pixels (the
/// pick before RESOLVE-LEVELS), 67 % asks 1.25 + log2 1.5 = 1.83 and 50 % 2.25: level 2 both.
#[test]
fn the_render_scale_changes_no_fine_level_and_the_figure_still_picks() {
    use super::temporal::SETTINGS;
    use crate::fine::LodLook;
    use crate::frig::{IDENTITY, bending_cylinder};
    use crate::wgpu_backend::render_core::fine::px_per_voxel;
    use crate::wgpu_backend::render_core::temporal::Settings;
    use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

    let Some(mut rig) = rig_with_params(VoxelParams {
        plants: None,
        effects: crate::sunvis::Effects { shadows: false, ao: false, ..params().effects },
        ..params()
    }) else { return };
    let rod = bending_cylinder(0.05, 0.25, 0.06, 1.0, 24, 0.02);
    let model = crate::fine_skin::model("rod", &rod, 0.125, 8, 4).unwrap();
    assert!(model.levels.len() >= 3, "fixture: the rod has {} levels", model.levels.len());
    let finest = model.finest;
    let at = [10.0, 5.05, 6.55];
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(7, tile(at, 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![model], ..Default::default() })).unwrap();
    core.set_fine_poses(vec![IDENTITY; 2]);
    let view = CoreCamera::orthographic([11.5, 5.5, 6.5], 0.0, 0.0, 4.0).view(PIC);
    let px = px_per_voxel(&view, PIC, at);
    assert!(px > 1.0, "fixture: a world voxel spans {px} output pixels");
    let target_px = px * finest * 1.25f32.exp2();
    core.set_fine_instances(vec![
        FineInstance { key: 7, model: 0, place: FinePlace::Figure { id: 7, pose: Some((0, 2)), tint: 0 } },
    ], LodLook { target_px, hysteresis: 0.25, fade_s: 0.0 }, None);

    let base = CoreLook { water: false, haze: false, life: true, ..plain() };
    let smooth = |render_ratio: f32| CoreLook {
        primary: Primary::Mesh { samples: 1 },
        temporal: Some(Settings { render_ratio, ..SETTINGS }),
        ..base
    };
    let arms = [
        ("four samples", CoreLook { primary: Primary::Mesh { samples: 4 }, ..base }),
        ("smooth 100 %", smooth(1.0)),
        ("smooth 67 %", smooth(1.5)),
        ("smooth 50 %", smooth(2.0)),
    ];
    let centre = (PIC.0 * (PIC.1 / 2) + PIC.0 / 2) as usize;
    let draw = |core: &mut RenderCore, look: CoreLook, by_render: bool| {
        core.set_levels_by_render_px(by_render);
        core.forget_fine_levels();
        let shot = rig.shot(core, &view, look);
        let picks = core.fine_picks().to_vec();
        assert_eq!(picks.len(), 1, "one fine instance in view: {picks:?}");
        (picks[0], shot.surface[centre])
    };
    // The old pick moves the level at the smaller targets: the arms can differ.
    for (name, look) in &arms[2..] {
        let (pick, _) = draw(&mut core, *look, true);
        assert_eq!(pick.level, 2, "{name}, levels by render pixels: {pick:?}");
    }
    for (name, look) in arms {
        let (pick, hit) = draw(&mut core, look, false);
        assert!((pick.ideal - 1.25).abs() < 0.02, "{name}: ideal level {} (1.25 asked)", pick.ideal);
        assert_eq!((pick.model, pick.level), (0, 1), "{name}: {pick:?}");
        assert_eq!((kind(hit), hit[0]), (3, 0), "{name}: the centre pixel names the figure");
    }
    rig.no_errors();
}

#[test]
fn brick_edge_spur_uses_its_source_pick_and_its_own_depth() {
    use crate::voxel::{PART_CROWN_HEART, ROLE_VINE_MARK};
    use crate::wgpu_backend::render_core::vine::CopyDraw;
    let Some(mut rig) = life_rig(false) else { return };
    one_cell_model(&mut rig);
    let mut scene = Scene::empty();
    scene.part(7, 5, 6, PART_CROWN_HEART);
    let blue = [0.1, 0.2, 0.7];
    let style = VoxelStyle::new(blue, blue, blue).with_role(ROLE_VINE_MARK);
    rig.load_style(&scene, style);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    // The spur's quarter-cell front is at z=6.5, just across the x=8 brick edge.
    // Its signed three-bit x offset points one cell left to the plain source.
    let front = 42 << 6 | 52 << 12 | 1 << 21;
    core.set_vine_draws(&rig.gpu, vec![CopyDraw { sides: crate::wgpu_backend::render_core::vine::ALL_SIDES,
        origin: [8, 0, 0], lap: (0, 0), ranges: None, weight_b: 0.,
        layers: [Some(std::sync::Arc::new(vec![[front, 7]])), None],
    }]).unwrap();
    let view = CoreCamera::orthographic([8.125, 5.375, 6.5], 0., 0., 2.).view(PIC);
    let centre = (PIC.0 * (PIC.1 / 2) + PIC.0 / 2) as usize;
    for samples in [1, 4] {
        let look = CoreLook { primary: Primary::Mesh { samples }, water: false, haze: false,
            stamped: true, ..life() };
        // The animal's front is z - 0.5. Both positions put it inside the
        // spill voxel, on opposite sides of the spur's actual depth plane.
        for (z, expected) in [(6.875, 3), (7.125, 2)] {
            rig.r.set_figures(FigureFrame {
                figures: vec![figure(7, tile([8.125, 5., z], 0), None, 0.)],
                palette: palette(&[[0.7, 0.1, 0.03]]), ..Default::default()
            });
            let hit = rig.shot(&mut core, &view, look).surface[centre];
            assert_eq!(kind(hit), expected, "z={z}, samples={samples}");
            if expected == 2 {
                assert_eq!(hit[0], cell(7, 5, 6), "spur must pick its source");
            }
        }
        let empty = Scene::empty();
        rig.load_style(&empty, style);
        core.sync_meshes(&rig.gpu, &rig.r, &empty.cells).unwrap();
        assert_eq!(kind(rig.shot(&mut core, &view, look).surface[centre]), 3,
            "removing the source exposes the rear animal on this draw");
        rig.load_style(&scene, style);
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    }
    rig.no_errors();
}

// --- SENSOR: the drone's sensor view ------------------------------------------------------------

fn sensor(show: super::super::sensor::SensorShow) -> CoreLook {
    sensor_for(show, &[1])
}

/// The sensor showing `show` for the animals `chosen` (sim ids).
fn sensor_for(show: super::super::sensor::SensorShow, chosen: &[u64]) -> CoreLook {
    use super::super::sensor::{SensorAnimals, SensorLook};
    CoreLook { sensor: SensorLook { show, animals: SensorAnimals::of(chosen), ..SensorLook::OFF }, ..life() }
}

/// SENSOR stage 2: a frame with the sensor on, drawn twice and the second kept (a frame is
/// armed, its record's planes written and its patches drawn, after one that found a chosen
/// animal hidden or easing).
fn sensor_shot(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook) -> Shot {
    rig.shot(core, view, look);
    rig.shot(core, view, look)
}

/// **SENSOR: an animal under a plant is recorded; one under a roof is not; off draws today's
/// picture.** The plant scene of [`an_animal_under_a_plant_is_hidden`]: with the sensor on
/// (each edge) the record holds hidden pixels for one animal and the picture differs from
/// the sensor off; the frame with it off again equals a core that never had it on, and holds
/// nothing. Then the animal under a roof of terrain (no plant): no hidden pixel is recorded.
#[test]
fn a_hidden_animal_is_recorded_only_behind_plants_and_off_changes_nothing() {
    use super::super::sensor::SensorShow;
    let Some(mut rig) = life_rig(true) else { return };
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile([20.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    let mut scene = Scene::empty().floor();
    let mut cells = Vec::new();
    for z in 11..14 {
        for x in 19..22 {
            scene.part(x, 6, z, PART_TRUNK);
            cells.push(pack_cell([x, 6, z], 0, 0.0, false, SETTLED, 0));
        }
    }
    let view = CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, 8.0).view(PIC);
    load_plants(&mut rig, &scene, cells);
    let mut fresh = rig.core();
    let never = rig.shot(&mut fresh, &view, life());
    let mut core = rig.core();
    let before = rig.shot(&mut core, &view, life());
    assert!(before.rgba == never.rgba && before.surface == never.surface);
    for show in ["first", "again"] {
        let on = sensor_shot(&rig, &mut core, &view, sensor(SensorShow::Patch));
        let n = core.sensor_counts(&rig.gpu).expect("counts");
        eprintln!("{show:?}: {n:?}");
        assert!(n.armed && n.drawn && n.dispatches == 8, "{show:?}: every pass runs: {n:?}");
        assert!(n.rects == 1 && n.rect_pixels > 0 && n.rect_pixels < u64::from(PIC.0 * PIC.1), "{show:?}: one rect, not the picture: {n:?}");
        assert!(n.hidden_pixels >= 9, "{show:?}: {} hidden pixels recorded", n.hidden_pixels);
        assert_eq!(n.slots.len(), 1, "{show:?}: {:?}", n.slots);
        assert!(n.slots[0].hidden_pixels >= 9 && n.slots[0].hidden_fragments >= n.slots[0].hidden_pixels, "{:?}", n.slots);
        assert_eq!(n.slots[0].animal, 1);
        assert_eq!(n.unchosen_hidden_fragments, 0);
        assert!(n.bytes > 0 && n.dispatches > 0);
        assert!(n.patch_pixels > 0, "{show:?}: {} patch pixels", n.patch_pixels);
        assert!(on.rgba != never.rgba, "{show:?} leaves the picture as it was");
        assert!(on.surface == never.surface, "{show:?} changes the surface");
    }
    let off = rig.shot(&mut core, &view, life());
    assert!(off.rgba == never.rgba && off.surface == never.surface, "the frame after the sensor is off differs");
    assert!(core.sensor_counts(&rig.gpu).is_err(), "the sensor holds its record while off");

    let mut roofed = Scene::empty().floor();
    for z in 10..16 {
        for x in 17..24 {
            roofed.solid(x, 8, z, 2);
        }
    }
    load_plants(&mut rig, &roofed, vec![]);
    let mut core = rig.core();
    let shot = sensor_shot(&rig, &mut core, &view, sensor(SensorShow::Patch));
    assert!(shot.surface.iter().all(|s| kind(*s) != 3), "fixture: the roof hides the animal");
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    assert_eq!((n.hidden_pixels, n.visible_pixels), (0, 0), "an animal under terrain is recorded: {n:?}");
    rig.no_errors();
}

/// **SENSOR-PROTO-3: the patch hugs the animal.** One animal wholly under a bed of plants,
/// seen from above close enough to be about 16 pixels across. Its patch reaches
/// d = max(a quarter of its box's height, 6 px at 1080 lines) from its pixels: a pixel one
/// pixel outside its box is drawn in the sensor's look (differs from the sensor off), while a
/// pixel 0.9 of the box's width from its centre, which stage 2's patch covered fully (its box
/// grown 30 %, an ellipse through the grown corners, feathered over its outer 15 %), is now
/// beyond the reach and stays today's picture.
#[test]
fn the_tight_patch_covers_beside_the_animal_and_not_far_inside_the_old_box() {
    use super::super::sensor::SensorShow;
    let Some(mut rig) = life_rig(true) else { return };
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile([20.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    let mut scene = Scene::empty().floor();
    let mut cells = Vec::new();
    for z in 10..16 {
        for x in 16..26 {
            scene.part(x, 6, z, PART_TRUNK);
            cells.push(pack_cell([x, 6, z], 0, 0.0, false, SETTLED, 0));
        }
    }
    let view = CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, 4.0).view(PIC);
    load_plants(&mut rig, &scene, cells);
    let mut fresh = rig.core();
    let never = rig.shot(&mut fresh, &view, life());
    let mut core = rig.core();
    let on = sensor_shot(&rig, &mut core, &view, sensor(SensorShow::Patch));
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    assert!(on.surface.iter().all(|s| kind(*s) != 3), "fixture: the plants hide the animal");
    assert_eq!(n.slots.len(), 1, "{n:?}");
    let b = n.slots[0];
    let size = [(b.last[0] - b.first[0] + 1) as f32, (b.last[1] - b.first[1] + 1) as f32];
    let centre = [(b.first[0] + b.last[0]) as f32 / 2.0, (b.first[1] + b.last[1]) as f32 / 2.0];
    let reach = (0.25 * size[1]).max(6.0 * PIC.1 as f32 / 1080.0);
    assert!(size[0] >= 12.0 && size[1] >= 12.0, "fixture: the animal is too small on screen: {b:?}");
    assert_eq!(on.rgba.len(), 4 * (PIC.0 * PIC.1) as usize);
    let px = |x: u32, y: u32| {
        let i = 4 * (y * PIC.0 + x) as usize;
        (&on.rgba[i..i + 4], &never.rgba[i..i + 4])
    };
    let row = centre[1].round() as u32;
    let near = b.last[0] + 1;
    let (a, z) = px(near, row);
    assert!(a != z, "a pixel beside the animal ({near}, {row}) is not in the patch: {a:?} {b:?}");
    // Stage 2's patch at the far pixel: an ellipse of radii 1.414 x (half the box + 30 % of it),
    // fully covered inside 85 % of them.
    let far = (centre[0] + 0.9 * size[0]).round();
    let old = (far - centre[0]) / (1.41421356 * (0.5 * size[0] + (0.3 * size[0]).max(12.0 * PIC.1 as f32 / 1080.0)));
    assert!(old < 0.85 && far < PIC.0 as f32, "fixture: the far pixel is not well inside stage 2's patch ({old})");
    assert!(far - b.last[0] as f32 > reach + 1.0, "fixture: the far pixel is within the reach {reach}");
    let (a, z) = px(far as u32, row);
    assert_eq!(a, z, "a pixel {:.1} px beyond the animal's box (reach {reach:.1}) is in the patch", far - b.last[0] as f32);
    rig.no_errors();
}

/// **SENSOR-PROTO-2: only a chosen animal's hidden fragments are recorded.** Two animals (sim
/// ids 1 and 2) stand under one bed of plants, 2 voxels apart (a voxel's gap), both wholly hidden. With only 2
/// chosen, the record holds hidden pixels for 2 alone: one slot, naming 2, with every hidden
/// pixel of the frame, while 1's hidden fragments are dropped (counted, not recorded). With
/// both chosen, both take a slot in the order given. With none chosen nothing is recorded.
#[test]
fn an_unchosen_animal_behind_a_plant_records_no_hidden_pixels() {
    use super::super::sensor::SensorShow;
    let Some(mut rig) = life_rig(true) else { return };
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        // Stage 2: the record keeps only what falls in a chosen animal's rect (its box grown by
        // the patch's reach), so the unchosen animal stands a voxel's gap beside the chosen one,
        // inside its rect.
        figures: vec![figure(1, tile([20.5, 2.0, 12.5], 0), None, 0.0), figure(2, tile([22.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    let mut scene = Scene::empty().floor();
    let mut cells = Vec::new();
    for z in 11..14 {
        for x in 17..24 {
            scene.part(x, 6, z, PART_TRUNK);
            cells.push(pack_cell([x, 6, z], 0, 0.0, false, SETTLED, 0));
        }
    }
    let view = CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, 8.0).view(PIC);
    load_plants(&mut rig, &scene, cells);
    let mut core = rig.core();

    let shot = sensor_shot(&rig, &mut core, &view, sensor_for(SensorShow::Patch, &[2]));
    assert!(shot.surface.iter().all(|s| kind(*s) != 3), "fixture: the plants hide both animals");
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    assert_eq!(n.slots.len(), 1, "{:?}", n.slots);
    assert_eq!(n.slots[0].animal, 2);
    assert!(n.slots[0].hidden_pixels >= 4, "the chosen animal's hidden pixels: {n:?}");
    assert_eq!(n.hidden_pixels, u64::from(n.slots[0].hidden_pixels), "an unchosen animal's hidden pixels are recorded: {n:?}");
    assert!(n.unchosen_hidden_fragments > 0, "fixture: the unchosen animal reached the record: {n:?}");
    // Both chosen: each its own slot and box, in the order given.
    let both = {
        sensor_shot(&rig, &mut core, &view, sensor_for(SensorShow::Patch, &[2, 1]));
        core.sensor_counts(&rig.gpu).expect("counts")
    };
    assert_eq!(both.slots.iter().map(|s| s.animal).collect::<Vec<_>>(), vec![2, 1], "{both:?}");
    assert_eq!(both.slots[0].animal, n.slots[0].animal, "the chosen animal's slot changed with another chosen beside it");
    assert_eq!((both.slots[0].first, both.slots[0].last, both.slots[0].hidden_pixels), (n.slots[0].first, n.slots[0].last, n.slots[0].hidden_pixels));
    let (a, b) = (both.slots[0], both.slots[1]);
    assert!(a.last[0] < b.first[0] || b.last[0] < a.first[0], "the two boxes meet: {both:?}");
    assert_eq!(both.hidden_pixels, u64::from(a.hidden_pixels + b.hidden_pixels));

    sensor_shot(&rig, &mut core, &view, sensor_for(SensorShow::Patch, &[]));
    let none = core.sensor_counts(&rig.gpu).expect("counts");
    assert!(none.slots.is_empty() && none.hidden_pixels == 0, "{none:?}");
    assert_eq!((none.rects, none.dispatches), (0, 0), "no chosen animal on screen runs a pass: {none:?}");
    rig.no_errors();
}

/// **SENSOR stage 2: a chosen animal in plain sight costs no patch.** One animal on open
/// ground (no plant over it), chosen: it has a rect and its box is recorded, but no fragment
/// is hidden, so after any number of frames no frame is armed, no patch is drawn and only the
/// head's clear and the two single-workgroup passes run; the picture is the sensor off's. A
/// chosen animal not in the world has no rect and no pass runs.
#[test]
fn a_chosen_animal_in_plain_sight_draws_no_patch() {
    use super::super::sensor::SensorShow;
    let Some(mut rig) = life_rig(true) else { return };
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile([20.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    load_plants(&mut rig, &Scene::empty().floor(), vec![]);
    let view = CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, 8.0).view(PIC);
    let mut fresh = rig.core();
    let never = rig.shot(&mut fresh, &view, life());
    let mut core = rig.core();
    let mut on = rig.shot(&mut core, &view, sensor(SensorShow::Patch));
    for _ in 0..2 {
        on = rig.shot(&mut core, &view, sensor(SensorShow::Patch));
    }
    assert!(on.surface.iter().any(|s| kind(*s) == 3), "fixture: the animal is in sight");
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    assert_eq!(n.slots.len(), 1, "its box is recorded: {n:?}");
    assert_eq!(n.slots[0].hidden_fragments, 0, "{n:?}");
    assert!(n.rects == 1 && n.rect_pixels > 0, "{n:?}");
    assert!(!n.armed && !n.drawn && n.patch_pixels == 0, "{n:?}");
    assert_eq!(n.dispatches, 3, "the clear, the arm and the boxes alone: {n:?}");
    assert!(on.rgba == never.rgba, "a chosen animal in sight changes the picture");

    rig.shot(&mut core, &view, sensor_for(SensorShow::Patch, &[99]));
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    assert_eq!((n.rects, n.dispatches), (0, 0), "{n:?}");
    rig.no_errors();
}

/// **SENSOR stage 2: a patch eases in on the frame clock.** The hidden animal of
/// [`a_hidden_animal_is_recorded_only_behind_plants_and_off_changes_nothing`], chosen, with
/// the frame clock stepping 0.1 s a frame and an ease of 0.25 s: its slot's ease is 0.4, 0.8,
/// then 1 over three frames (the first frame is not armed and draws nothing; the second draws
/// the patch at 0.8). Chosen again after a frame without it, it starts from 0.
#[test]
fn a_patch_eases_in_over_its_ease_time() {
    use super::super::sensor::SensorShow;
    let Some(mut rig) = life_rig(true) else { return };
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile([20.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    let mut scene = Scene::empty().floor();
    let mut cells = Vec::new();
    for z in 11..14 {
        for x in 19..22 {
            scene.part(x, 6, z, PART_TRUNK);
            cells.push(pack_cell([x, 6, z], 0, 0.0, false, SETTLED, 0));
        }
    }
    let view = CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, 8.0).view(PIC);
    load_plants(&mut rig, &scene, cells);
    let mut core = rig.core();
    let mut look = sensor(SensorShow::Patch);
    look.sensor.dt = 0.1;
    let mut seen = Vec::new();
    for _ in 0..3 {
        rig.shot(&mut core, &view, look);
        let n = core.sensor_counts(&rig.gpu).expect("counts");
        seen.push((n.slots.first().map_or(-1.0, |s| s.ease), n.drawn));
    }
    let want = [(0.4, false), (0.8, true), (1.0, true)];
    for ((ease, drawn), (e, d)) in seen.iter().zip(want) {
        assert!((ease - e).abs() < 1e-4 && *drawn == d, "eases {seen:?}, want {want:?}");
    }
    rig.shot(&mut core, &view, sensor_for(SensorShow::Patch, &[]));
    rig.shot(&mut core, &view, look);
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    assert!((n.slots[0].ease - 0.4).abs() < 1e-4, "chosen again, its ease starts from 0: {n:?}");
    rig.no_errors();
}

/// SENSOR-RECT: the picture size of [`a_chosen_animal_seen_close_gets_a_rect_hugging_its_box`].
const RECT_PIC: (u32, u32) = (480, 270);

/// The screen box (first and last pixel, inclusive) of the pixels whose surface names an
/// animal, or `None`.
fn animal_box(surface: &[[u32; 4]], size: (u32, u32)) -> Option<[u32; 4]> {
    let mut b: Option<[u32; 4]> = None;
    for (i, _) in surface.iter().enumerate().filter(|(_, s)| kind(**s) == 3) {
        let (x, y) = (i as u32 % size.0, i as u32 / size.0);
        b = Some(b.map_or([x, y, x, y], |b| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]));
    }
    b
}

/// **SENSOR-RECT: a chosen animal seen close gets a rect hugging its box, and loses no
/// fragment.** Seen at 16 voxels from a 45-degree yaw (where projecting a figure's spheres as
/// boxes made a rect of most of the picture), partly behind a bed of plants, two ways: a
/// rigged body of cubes (7 x 3 x 3 voxels, its legs on a second bone stepped forward and
/// turned), and one cube with a fine model (a rod 4 voxels long, posed) standing in for it.
/// Each way:
/// - every fragment is kept: the record's box of the animal (hidden and visible pixels) holds
///   its silhouette's box drawn with no plants (within a pixel the other way);
/// - one rect, of at most 1.6 times the box grown by what the rect must add (the reach, a
///   quarter of the box's height, two distance cells, the pad, and a cell of alignment).
///   1.6 leaves room for the CPU's oriented boxes round a turned body; the spheres gave 3 to 8.
#[test]
fn a_chosen_animal_seen_close_gets_a_rect_hugging_its_box() {
    use super::super::sensor::{SensorShow, cell_px};
    use crate::fine::LodLook;
    use crate::frig::{IDENTITY, bending_cylinder};
    use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};
    let Some(mut rig) = life_rig(true) else { return };
    let at = [20.5, 2.0, 12.5];
    let view = CoreCamera::perspective([20.5, 3.5, 12.5], 45.0, 30.0, 35.0, 16.0).view(RECT_PIC);
    // The plants: three cells high, on the camera's side of the animal (the eye is toward -x, -z).
    let mut scene = Scene::empty().floor();
    let mut cells = Vec::new();
    for z in 6..=14u32 {
        for x in 13..=22u32 {
            if x + z <= 31 {
                for y in 2..=4 {
                    scene.part(x, y, z, PART_TRUNK);
                    cells.push(pack_cell([x, y, z], 0, 0.0, false, SETTLED, 0));
                }
            }
        }
    }
    let shoot = |rig: &Rig, core: &mut RenderCore, look: CoreLook| {
        core.render(&rig.gpu, &rig.r, &view, look, RECT_PIC).expect("core frame");
        core.read_surface(&rig.gpu).expect("surface")
    };
    let check = |rig: &mut Rig, core: &mut RenderCore, what: &str| {
        load_plants(rig, &Scene::empty().floor(), vec![]);
        let open = shoot(rig, core, life());
        let drawn = animal_box(&open, RECT_PIC).unwrap_or_else(|| panic!("{what}: fixture: the animal is not in the picture"));
        load_plants(rig, &scene, cells.clone());
        for _ in 0..2 {
            shoot(rig, core, sensor(SensorShow::Patch));
        }
        let n = core.sensor_counts(&rig.gpu).expect("counts");
        assert_eq!(n.slots.len(), 1, "{what}: {n:?}");
        let s = n.slots[0];
        assert!(s.hidden_pixels > 0 && s.hidden_pixels < (drawn[2] - drawn[0] + 1) * (drawn[3] - drawn[1] + 1),
            "{what}: fixture: the plants hide part of the animal: {s:?}");
        let kept = [s.first[0], s.first[1], s.last[0], s.last[1]];
        assert!(kept[0] <= drawn[0] && kept[1] <= drawn[1] && kept[2] >= drawn[2] && kept[3] >= drawn[3],
            "{what}: fragments outside the rect were lost: recorded box {kept:?}, drawn {drawn:?}, rect {n:?}");
        assert!(kept[0] + 1 >= drawn[0] && kept[1] + 1 >= drawn[1] && kept[2] <= drawn[2] + 1 && kept[3] <= drawn[3] + 1,
            "{what}: the recorded box {kept:?} passes the drawn one {drawn:?}");
        let (w, h) = ((drawn[2] - drawn[0] + 1) as f32, (drawn[3] - drawn[1] + 1) as f32);
        let cell = cell_px(RECT_PIC.1) as f32;
        let grow = (0.25 * h).max(6.0 * RECT_PIC.1 as f32 / 1080.0) + 2.0 * cell + 2.0 + cell;
        let bound = 1.6 * (w + 2.0 * grow) * (h + 2.0 * grow);
        assert_eq!(n.rects, 1, "{what}: {n:?}");
        assert!((n.rect_pixels as f32) <= bound,
            "{what}: the rect holds {} pixels, more than 1.6 x the box {w} x {h} grown by {grow:.1} ({bound:.0}): {n:?}", n.rect_pixels);
        eprintln!("{what}: drawn box {w} x {h}, rect {} px (bound {bound:.0}), planned {:?}", n.rect_pixels, s.planned);
    };

    // A rigged body of cubes: bone 0 the body, bone 1 the legs, stepped and turned.
    let mut body = Vec::new();
    for x in -3i8..=3 {
        for y in 1i8..=2 {
            for z in -1i8..=1 {
                body.push(FigureVoxel::new([x, y, z], 0, CLASS_NONE, false, 63, 0));
            }
        }
    }
    for x in [-3i8, 3] {
        for z in [-1i8, 1] {
            body.push(FigureVoxel::new([x, 0, z], 0, CLASS_NONE, false, 63, 0).with_bone(1));
        }
    }
    assert!(rig.r.put_figure_models(0, &body));
    let (s, c) = 0.3f32.sin_cos();
    let legs = [[c, -s, 0.0, 0.5], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let rigged = FigureTile {
        count: body.len() as u32,
        centre: [0.0, 1.5, 0.0],
        radius: 4.2,
        bones: Some((0, 2)),
        ..tile(at, 0)
    };
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, rigged, None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        bones: vec![IDENTITY, legs],
        ..Default::default()
    });
    // A core needs a frame the renderer has finished (loading the plants draws one).
    load_plants(&mut rig, &Scene::empty().floor(), vec![]);
    let mut core = rig.core();
    check(&mut rig, &mut core, "cubes");

    // One cube, and a posed fine rod 4 voxels long standing in for it.
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile(at, 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    let rod = crate::fine_skin::model("rod", &bending_cylinder(0.05, 0.25, 0.06, 1.0, 24, 0.02), 0.125, 8, 4).unwrap();
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![rod], ..Default::default() })).unwrap();
    core.set_fine_poses(vec![IDENTITY; 2]);
    core.set_fine_instances(vec![FineInstance { key: 1, model: 0, place: FinePlace::Figure { id: 1, pose: Some((0, 2)), tint: 0 } }],
        LodLook::default(), Some(0));
    check(&mut rig, &mut core, "fine rod");
    rig.no_errors();
}

/// SENSOR-TESTS: the independent pass on the drone sensor view (GPU).
#[path = "sensor_indep.rs"]
mod sensor_indep;

// --- SENSOR-LOOKS: the patch's palette and seeing through terrain (look questions 5 and 3) -------

/// The sensor on for animal 1 with its patch style changed by `edit`.
fn sensor_styled(chosen: super::super::sensor::SensorAnimals, edit: impl FnOnce(&mut super::super::sensor::SensorStyle)) -> CoreLook {
    use super::super::sensor::SensorShow;
    let mut look = sensor_for(SensorShow::Patch, &[]);
    look.sensor.animals = chosen;
    edit(&mut look.sensor.patch);
    look
}

/// An 8-bit pixel's hue (degrees) and chroma (its largest channel less its least).
fn hue_chroma(p: &[u8]) -> (f32, f32) {
    let [r, g, b] = [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let c = hi - lo;
    let h = if c <= 0.0 { 0.0 } else if hi == r { 60.0 * ((g - b) / c).rem_euclid(6.0) } else if hi == g { 60.0 * ((b - r) / c + 2.0) } else { 60.0 * ((r - g) / c + 4.0) };
    (h, c)
}

/// **SENSOR-LOOKS (question 5): the player's palette leaves no cyber colour in the patch and
/// no pixel outside it changed.** The plant bed of
/// [`the_tight_patch_covers_beside_the_animal_and_not_far_inside_the_old_box`] over the red
/// animal, drawn with the sensor off, in the cyber palette and in the player's (#42C5F8, hue
/// 197 degrees). Every pixel the cyber patch leaves as today's is today's in the player's too;
/// inside the animal's recorded box (all of it within the patch's full cover), every pixel of
/// any colour (chroma over 0.06) is within 20 degrees of the player's hue, where the cyber
/// palette has pixels of the animal's red (the check is not idle).
#[test]
fn the_player_palette_is_one_colour_inside_the_patch_and_nothing_outside() {
    use super::super::sensor::{SensorAnimals, SensorPalette};
    let Some(mut rig) = life_rig(true) else { return };
    one_cell_model(&mut rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile([20.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    let mut scene = Scene::empty().floor();
    let mut cells = Vec::new();
    for z in 10..16 {
        for x in 16..26 {
            scene.part(x, 6, z, PART_TRUNK);
            cells.push(pack_cell([x, 6, z], 0, 0.0, false, SETTLED, 0));
        }
    }
    let view = CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, 4.0).view(PIC);
    load_plants(&mut rig, &scene, cells);
    let mut fresh = rig.core();
    let never = rig.shot(&mut fresh, &view, life());
    let mut core = rig.core();
    let chosen = SensorAnimals::of(&[1]);
    let cyber = sensor_shot(&rig, &mut core, &view, sensor_styled(chosen, |_| {}));
    let b = core.sensor_counts(&rig.gpu).expect("counts").slots[0];
    let player = sensor_shot(&rig, &mut core, &view, sensor_styled(chosen, |s| s.palette = SensorPalette::Player));
    assert!(cyber.surface.iter().all(|s| kind(*s) != 3), "fixture: the plants hide the animal");
    assert!(cyber.rgba != never.rgba && player.rgba != cyber.rgba, "fixture: the patches are drawn and differ");
    let mut outside = 0;
    for i in 0..(PIC.0 * PIC.1) as usize {
        let px = 4 * i..4 * i + 4;
        if cyber.rgba[px.clone()] == never.rgba[px.clone()] {
            outside += 1;
            assert_eq!(player.rgba[px.clone()], never.rgba[px], "pixel {i} outside the patch changed");
        }
    }
    assert!(outside > (PIC.0 * PIC.1 / 4) as usize, "fixture: the patch is most of the picture ({outside} outside)");
    let ink = hue_chroma(&[0x42, 0xC5, 0xF8]).0;
    let (mut coloured, mut red) = (0, 0);
    for y in b.first[1]..=b.last[1] {
        for x in b.first[0]..=b.last[0] {
            let i = 4 * (y * PIC.0 + x) as usize;
            let (h, c) = hue_chroma(&player.rgba[i..i + 4]);
            if c > 0.06 {
                coloured += 1;
                let off = (h - ink).abs().min(360.0 - (h - ink).abs());
                assert!(off < 20.0, "pixel ({x}, {y}) {:?} has hue {h:.0}, the player's is {ink:.0}", &player.rgba[i..i + 4]);
            }
            let (h, c) = hue_chroma(&cyber.rgba[i..i + 4]);
            if c > 0.06 && !(30.0..330.0).contains(&h) { red += 1; }
        }
    }
    assert!(coloured > 0 && red > 0, "fixture: the box has coloured pixels ({coloured}) and the cyber patch red ones ({red})");
    rig.no_errors();
}

/// The red animal on the floor at (20.5, 2, 12.5) and, with `wall`, a wall of rock (x 16..25,
/// y 2..6, z 15) between it and a camera low to its +z side, which hides it wholly; else a
/// roof of rock over it (y 8), seen from above.
fn terrain_scene(rig: &mut Rig, wall: bool) -> CoreView {
    one_cell_model(rig);
    rig.r.set_figures(FigureFrame {
        figures: vec![figure(1, tile([20.5, 2.0, 12.5], 0), None, 0.0)],
        palette: palette(&[[0.7, 0.1, 0.03]]),
        ..Default::default()
    });
    let mut scene = Scene::empty().floor();
    if wall {
        for y in 2..7 {
            for x in 16..26 {
                scene.solid(x, y, 15, 2);
            }
        }
    } else {
        for z in 10..16 {
            for x in 17..24 {
                scene.solid(x, 8, z, 2);
            }
        }
    }
    load_plants(rig, &scene, vec![]);
    if wall {
        CoreCamera::orthographic([20.5, 3.0, 12.5], 180.0, 20.0, 10.0).view(PIC)
    } else {
        CoreCamera::orthographic([20.5, 3.0, 12.5], 0.0, 90.0, 8.0).view(PIC)
    }
}

/// **SENSOR-LOOKS (question 3): through_ground records a chosen animal behind a terrain wall,
/// and not one under a terrain roof.** Behind the wall: with the switch off (the default)
/// nothing is recorded and the picture is the sensor off's; with it on the animal's hidden
/// pixels are recorded and its patch drawn. Under the roof with the switch on: marked roofed
/// (as the app marks an animal terrain stands over) nothing is recorded; unmarked, its
/// fragments would be (the mark is what keeps them out).
#[test]
fn through_ground_sees_behind_a_wall_and_not_under_a_roof() {
    use super::super::sensor::SensorAnimals;
    let Some(mut rig) = life_rig(true) else { return };
    let view = terrain_scene(&mut rig, true);
    let mut fresh = rig.core();
    let never = rig.shot(&mut fresh, &view, life());
    assert!(never.surface.iter().all(|s| kind(*s) != 3), "fixture: the wall hides the animal");
    let chosen = SensorAnimals::of(&[1]);
    let mut core = rig.core();
    let off = sensor_shot(&rig, &mut core, &view, sensor_styled(chosen, |_| {}));
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    assert_eq!((n.hidden_pixels, n.visible_pixels, n.drawn), (0, 0, false), "the switch off records the animal behind the wall: {n:?}");
    assert!(off.rgba == never.rgba && off.surface == never.surface, "the switch off changes the picture");
    let on = sensor_shot(&rig, &mut core, &view, sensor_styled(chosen, |s| s.through_ground = true));
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    assert!(n.hidden_pixels >= 4 && n.drawn && n.patch_pixels > 0, "behind the wall, nothing recorded or drawn: {n:?}");
    assert_eq!(n.slots.len(), 1, "{n:?}");
    assert_eq!(n.unchosen_hidden_fragments, 0);
    assert!(on.rgba != never.rgba && on.surface == never.surface, "the patch is drawn over the wall, the surface kept");

    let view = terrain_scene(&mut rig, false);
    let mut core = rig.core();
    let shot = sensor_shot(&rig, &mut core, &view, sensor_styled(chosen.roofed_where(|_| true), |s| s.through_ground = true));
    assert!(shot.surface.iter().all(|s| kind(*s) != 3), "fixture: the roof hides the animal");
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    assert_eq!((n.hidden_pixels, n.visible_pixels, n.drawn), (0, 0, false), "an animal under a roof is recorded: {n:?}");
    sensor_shot(&rig, &mut core, &view, sensor_styled(chosen, |s| s.through_ground = true));
    let n = core.sensor_counts(&rig.gpu).expect("counts");
    assert!(n.hidden_pixels >= 4, "fixture: unmarked, the roofed animal's fragments are recorded: {n:?}");
    rig.no_errors();
}
