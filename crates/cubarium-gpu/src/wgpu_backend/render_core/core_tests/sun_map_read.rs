//! SUN-MAP-READ: every sun ask reads the world sun map first (`rcore.wgsl` `rcSunMap`, read by
//! both `rcSun`s) and casts today's ray only where the map is unsure.
//!
//! SUN-MAP-JOIN: the map is the real one, SUN-MAP-BUILD's (`CoreLook::sun_map` on: the build
//! pass `rcore_sunmap_build.wgsl` over the world volume, kept by `sun_map::SunMap`), on the
//! builder's own fixture (`hw_sun.rs` `stoppers()`). Its header is read back from `rcExtra`
//! where the core published it ([`Head`], words `fine_sun::WORLD_HEADER..`, the layout
//! `sun_map::tests::the_header_words_the_builder_writes_are_the_words_the_reader_reads`
//! pins), only to find the regions the unsure cases overwrite.
//!
//! Oracles: the switch-off picture of the same view and world (the reader must not change it
//! beyond the few pixels the hardware-sun tests already allow, 10), and the counters' own
//! bookkeeping (every mesh-pass sun ask is put to the map while it is on). A map that is unsure
//! everywhere must draw the switch-off picture byte for byte (the cast is today's ray), one that
//! says lit everywhere must lose the shadows (the reader uses what the map says), and after a
//! change to the world, the very next frame must draw the switch-off picture of the changed
//! world (stale shadows or stale light are the failure).
//!
//! GPU only; skips without an adapter. The hardware sun's case needs `--features rtx` and a
//! device with ray queries.
#![forbid(unsafe_code)]

use super::hw_sun::stoppers;
use super::mesh_glyphs::{mesh_shot, stamp};
use super::*;
use crate::wgpu_backend::life_feed::read_words;
use crate::wgpu_backend::render_core::{MESH_4X, SunMapReads, SunPath, TerrainChange, WorkCounts, fine_sun, sun_map};

/// The world sun map's header as the core published it in `rcExtra`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Head {
    pub(super) words: [u32; sun_map::HEADER],
}

impl Head {
    pub(super) fn read(rig: &Rig, core: &RenderCore) -> (Head, Vec<u32>) {
        let buf = &core.fine_sun.buffer;
        let all = read_words(&rig.gpu, buf, buf.size()).unwrap();
        let words = all[fine_sun::WORLD_HEADER..fine_sun::WORLD_HEADER + sun_map::HEADER].try_into().unwrap();
        (Head { words }, all)
    }
    fn texels(&self) -> u32 {
        self.words[1] * self.words[2]
    }
    fn depths(&self) -> u32 {
        self.words[3]
    }
    /// The codes' first and second bits (a bit a texel each).
    fn codes(&self) -> [u32; 2] {
        [self.words[18], self.words[21]]
    }
    fn valid(&self) -> u32 {
        self.words[19]
    }
    fn valid_words(&self) -> u32 {
        (self.texels() / (sun_map::TILE * sun_map::TILE)).div_ceil(32)
    }
    fn top(&self) -> u32 {
        self.words[20]
    }
}

fn write(rig: &Rig, core: &RenderCore, at: u32, words: &[u32]) {
    rig.gpu.queue.write_buffer(&core.fine_sun.buffer, u64::from(at) * 4, bytemuck::cast_slice(words));
}

/// The same look with the world sun map on.
pub(super) fn on(look: CoreLook) -> CoreLook {
    CoreLook { sun_map: true, ..look }
}

/// Draw `view` with the map on until the map is whole for it, then once more at rest (no tile
/// rebuilt: checked), and return that picture. At most 24 frames (a 2048 map is 8 budgets).
pub(super) fn settled(rig: &Rig, core: &mut RenderCore, shot: &dyn Fn(&Rig, &mut RenderCore) -> Shot) -> Shot {
    for _ in 0..24 {
        shot(rig, core);
        if core.sun_map_settled() == Some(true) {
            let at_rest = shot(rig, core);
            let c = core.work_counts(&rig.gpu).unwrap().sun_map;
            assert_eq!(c, sun_map::Counts::default(), "the map at rest rebuilt tiles");
            return at_rest;
        }
    }
    panic!("the world sun map did not settle in 24 frames");
}

/// `hw_sun.rs`'s views of the stoppers.
fn views() -> Vec<(&'static str, CoreView)> {
    vec![
        ("canopy, perspective", CoreCamera::perspective([20.0, 3.0, 12.0], 30.0, 45.0, 40.0, 22.0).view(PIC)),
        ("canopy, straight down", CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 90.0, 16.0).view(PIC)),
        ("crowns on the floor", CoreCamera::perspective([10.5, 2.5, 6.5], 200.0, 40.0, 40.0, 8.0).view(PIC)),
        ("animals and log", CoreCamera::orthographic([29.0, 2.0, 11.0], 330.0, 35.0, 12.0).view(PIC)),
        ("chunk border and seam", CoreCamera::perspective([8.0, 3.0, 17.0], 160.0, 30.0, 40.0, 28.0).view(PIC)),
    ]
}

pub(super) fn mesh(sun: SunPath) -> CoreLook {
    CoreLook { primary: MESH_4X, sun, life: false, water: false, aa: Antialias::None, ..CoreLook::default() }
}

pub(super) fn differing(a: &Shot, b: &Shot) -> usize {
    (0..a.surface.len()).filter(|&p| step(&a.rgba, &b.rgba, p) > 0).count()
}

/// The pixels the hardware-sun tests allow a sun path to differ from the march by.
const ALLOWED: usize = 10;

/// The map's own bookkeeping, checked on every counted frame with it on: each shade-pass sun
/// ask (`rcLit`'s) is put to the map, and the extra pass's asks lie between its full shades'
/// suns and those plus its probes (a probe asks only for a face turned to the sun). Where a
/// fine model's shadow already darkens a point wholly (`fine`), `rcSun` answers before the map
/// is asked, so the asks may fall short of the suns.
fn check_asks(c: &WorkCounts, what: &str, fine: bool) -> (u32, u32) {
    let r = c.sun_map_read;
    let suns = c.extra_suns + c.probes;
    if fine {
        assert!(r.shade_asks <= c.shade_suns && r.extra_asks <= suns, "{what}: asks {r:?} past {} shade suns or {suns} extra", c.shade_suns);
    } else {
        assert_eq!(r.shade_asks, c.shade_suns, "{what}: shade asks put to the map ({r:?}, {} suns)", c.shade_suns);
        assert!(r.extra_asks >= c.extra_suns && r.extra_asks <= suns, "{what}: extra asks {r:?} against {} suns and {} probes", c.extra_suns, c.probes);
    }
    assert!(r.shade_mapped <= r.shade_asks && r.extra_mapped <= r.extra_asks && r.plant_mapped <= r.plant_asks, "{what}: {r:?}");
    (r.shade_asks + r.extra_asks + r.plant_asks, r.shade_mapped + r.extra_mapped + r.plant_mapped)
}

/// The stoppers' views under `look`: switch off, then on (the map whole for each view). Each
/// view's on picture differs from its off picture at no more than [`ALLOWED`] pixels, and over
/// the views the map answers at least nine asks in ten. Returns (asks, answered).
fn off_and_on(rig: &mut Rig, core: &mut RenderCore, scene: &Scene, look: CoreLook) -> (u32, u32) {
    core.set_counting(&rig.gpu, true);
    let mut offs = Vec::new();
    for (_, view) in views() {
        offs.push(mesh_shot(rig, core, scene, &view, look));
        assert_eq!(core.work_counts(&rig.gpu).unwrap().sun_map_read, Default::default(), "the map off, asks counted");
    }
    let (mut asks, mut mapped, mut rows) = (0, 0, Vec::new());
    for ((what, view), off) in views().into_iter().zip(&offs) {
        let on = settled(rig, core, &|rig, core| mesh_shot(rig, core, scene, &view, on(look)));
        let (a, m) = check_asks(&core.work_counts(&rig.gpu).unwrap(), what, false);
        asks += a;
        mapped += m;
        rows.push((what, differing(&on, off), a, m));
    }
    let bad: Vec<_> = rows.iter().filter(|r| r.1 > ALLOWED).collect();
    assert!(bad.is_empty(), "views where the map's picture differs from the march's at over {ALLOWED} pixels: {bad:?} (all, (view, pixels, asks, answered): {rows:?})");
    assert!(asks > 0 && mapped * 10 >= asks * 9, "the map answered {mapped} of {asks} sun asks (rows {rows:?})");
    eprintln!("sun asks answered by the map: {mapped} of {asks} ({rows:?})");
    rig.no_errors();
    (asks, mapped)
}

/// **With the map on, the march's picture, and nine sun asks in ten answered by the map.**
/// The mesh primary at 4x with the march on the stoppers' world, each of `hw_sun.rs`'s views.
/// Rejects a reader that misplaces the map's texels or depths (shadows moved or lost), that
/// answers where the four texels disagree or the line crosses a part-way cell (notched edges,
/// a crown's hash shadow wrong), or that casts for nearly everything (no saving).
#[test]
fn with_the_map_on_the_march_draws_its_picture_and_the_map_answers_most_asks() {
    let Some(mut rig) = rig() else { return };
    let scene = stoppers();
    rig.load(&scene);
    let mut core = rig.core();
    off_and_on(&mut rig, &mut core, &scene, mesh(SunPath::March));
}

/// **A map that is unsure everywhere draws the switch-off picture byte for byte** (each ask
/// casts today's ray along the map's sun, the renderer's): every tile invalid; built under
/// another shown top. Neither answers an ask, yet each ask is put to it. **One whose every
/// texel knows nothing clear** (SUN-MAP-SHARE: code 3, as a part-way cell on its line makes
/// it) draws that picture too and answers no ask lit, while the shadows it answers are those
/// of the map as built, ask for ask (a shadow is a cell read from the world; the code is not
/// read for it). And **one that says lit everywhere loses the
/// shadows**: the reader takes what the map says. On the mesh primary (counted) and the ray
/// primary.
#[test]
fn an_unsure_map_draws_the_switch_off_picture_and_a_lit_one_loses_the_shadows() {
    let Some(mut rig) = rig() else { return };
    let scene = stoppers();
    rig.load(&scene);
    for (primary, look) in [("mesh", mesh(SunPath::March)), ("ray", CoreLook { life: false, water: false, aa: Antialias::None, ..CoreLook::default() })] {
        let mut core = rig.core();
        core.set_counting(&rig.gpu, true);
        let counted = primary == "mesh";
        let (_, view) = &views()[1];
        let shot = |rig: &Rig, core: &mut RenderCore, look: CoreLook| if counted { mesh_shot(rig, core, &scene, view, look) } else { rig.shot(core, view, look) };
        let off = shot(&rig, &mut core, look);
        settled(&rig, &mut core, &|rig, core| shot(rig, core, on(look)));
        let built = core.work_counts(&rig.gpu).unwrap();
        let whole = if counted { check_asks(&built, "the map whole", false).1 } else { 0 };
        // Each slot of the unanswered asks (`SunMapReads::WHY`), over the three passes.
        let whys = |r: &SunMapReads| -> [u32; 8] { std::array::from_fn(|i| r.shade_why[i] + r.extra_why[i] + r.plant_why[i]) };
        // The asks and their slots with no tile valid: every ask the ray's, by what it found.
        let mut unanswered: Option<(u32, [u32; 8])> = None;
        let (head, saved) = Head::read(&rig, &core);
        let region = |at: u32, n: u32| saved[at as usize..(at + n) as usize].to_vec();
        let n = head.texels();
        for case in ["no tile valid", "nothing known clear", "another shown top"] {
            // Each overwrite stands while the map is at rest: the core rewrites a region only
            // for tiles it rebuilds, and its header only when the header changes.
            let writes = match case {
                "no tile valid" => vec![(head.valid(), vec![0; head.valid_words() as usize])],
                "nothing known clear" => head.codes().map(|at| (at, vec![u32::MAX; (n / 32) as usize])).to_vec(),
                _ => vec![((fine_sun::WORLD_HEADER + 20) as u32, vec![head.top() - 1])],
            };
            for (at, words) in &writes {
                write(&rig, &core, *at, words);
            }
            let on_pic = shot(&rig, &mut core, on(look));
            assert_eq!(core.work_counts(&rig.gpu).unwrap().sun_map, sun_map::Counts::default(), "{primary}, {case}: fixture: the map rebuilt over the overwrite");
            assert_eq!(differing(&on_pic, &off), 0, "{primary}, {case}: the unsure map's picture differs from the switch-off one");
            if counted {
                let c = core.work_counts(&rig.gpu).unwrap();
                let (asks, mapped) = check_asks(&c, case, false);
                if case == "nothing known clear" {
                    // No ask answered lit: every ask the ray found lit is unanswered, as with
                    // no tile valid, and none for want of being in front of a landing plane
                    // (no texel is sure of its square). The shadows answered are the map's as
                    // built (a dark answer is a cell read from the world, the code unread):
                    // the same asks the ray found dark unanswered, slot by slot.
                    let (none_asks, none) = unanswered.expect("the case with no tile valid runs first");
                    let (now, was) = (whys(&c.sun_map_read), whys(&built.sun_map_read));
                    assert_eq!(asks, none_asks, "{primary}, {case}: fixture: the asks differ from those with no tile valid");
                    assert_eq!(now[2], 0, "{primary}, {case}: asks found not in front of a landing plane, so some texel was taken as sure of its square: {now:?}");
                    assert_eq!(now[..3].iter().sum::<u32>(), none[..3].iter().sum::<u32>(), "{primary}, {case}: asks the ray found lit answered by the map: {now:?} against {none:?} with no tile valid");
                    assert_eq!(now[3..], was[3..], "{primary}, {case}: the shadows and part lights the map answers are not those of the map as built");
                    assert!(mapped > 0 && mapped < whole, "{primary}, {case}: fixture: {mapped} of {asks} asks answered, {whole} by the map as built (the map as built answers both shadows and light)");
                } else {
                    assert!(asks > 0 && mapped == 0, "{primary}, {case}: {mapped} of {asks} asks answered");
                    if case == "no tile valid" {
                        unanswered = Some((asks, whys(&c.sun_map_read)));
                    }
                }
            }
            for (at, words) in &writes {
                write(&rig, &core, *at, &region(*at, words.len() as u32));
            }
        }
        // Lit everywhere: every depth a miss.
        write(&rig, &core, head.depths(), &vec![u32::MAX; (n / 2) as usize]);
        let lit = shot(&rig, &mut core, on(look));
        let lost = differing(&lit, &off);
        assert!(lost >= 50, "{primary}: a map that says lit everywhere changes only {lost} pixels: the reader ignores it");
        rig.no_errors();
    }
}

/// **The fine models' shadow still multiplies in first.** A 2 x 8 x 2 building (a fine model)
/// and a terrain pillar on the floor; under the ray primary and the app's mesh: with the map
/// on, the picture is the switch-off one within [`ALLOWED`] pixels, the building's shadow
/// still lands (the floor darkens where it falls, against the same map with no building), and
/// the pillar's terrain shadow too.
#[test]
fn the_fine_models_shadow_multiplies_in_first_with_the_map_on() {
    use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
    use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary};
    let Some(mut rig) = rig() else { return };
    let mut scene = Scene::empty().floor();
    for y in 2..9 {
        scene.solid(22, y, 10, 2);
    }
    rig.load(&scene);
    let n = 4;
    let cells = (0..2 * n).flat_map(move |x| (0..8 * n).flat_map(move |y| (0..2 * n).map(move |z| ([x, y, z], 0u16, 0u8))));
    let tall = Model::build(
        &ModelSpec { name: "tall".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.8, 0.8, 0.8], emit: None }],
    )
    .unwrap();
    let box_at = vec![FineInstance { key: 1, model: 0, place: FinePlace::Building { pos: [13.0, 2.0, 9.0], heading: std::f32::consts::FRAC_PI_2 } }];
    let now = LodLook { fade_s: 0.0, ..LodLook::default() };
    let view = CoreCamera::orthographic([16.0, 2.0, 12.0], 0.0, PITCH_MAX, 24.0).view(PIC);
    for (primary, look) in [("ray", CoreLook::default()), ("app mesh", CoreLook::app())] {
        let mut core = rig.core();
        core.set_counting(&rig.gpu, true);
        let mesh = matches!(look.primary, Primary::Mesh { .. });
        let shot = |rig: &Rig, core: &mut RenderCore, look: CoreLook| if mesh { mesh_shot(rig, core, &scene, &view, look) } else { rig.shot(core, &view, look) };
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![tall.clone()], ..Default::default() })).unwrap();
        core.set_fine_instances(box_at.clone(), now, Some(0));
        let off = shot(&rig, &mut core, look);
        let on_pic = settled(&rig, &mut core, &|rig, core| shot(rig, core, on(look)));
        let d = differing(&on_pic, &off);
        assert!(d <= ALLOWED, "{primary}: with the map on the picture differs from off at {d} pixels");
        if mesh {
            let (asks, mapped) = check_asks(&core.work_counts(&rig.gpu).unwrap(), primary, true);
            assert!(asks > 0 && mapped * 10 >= asks * 9, "{primary}: the map answered {mapped} of {asks}");
        }
        core.set_fine_instances(vec![], now, Some(0));
        let bare = settled(&rig, &mut core, &|rig, core| shot(rig, core, on(look)));
        let shaded = (0..on_pic.surface.len()).filter(|&p| on_pic.surface[p] == bare.surface[p] && step(&on_pic.rgba, &bare.rgba, p) > 4).count();
        assert!(shaded >= 20, "{primary}: with the map on the building shades only {shaded} pixels of what shows in both");
        // The pillar's shadow: a map that says lit everywhere changes the floor.
        let (head, _) = Head::read(&rig, &core);
        write(&rig, &core, head.depths(), &vec![u32::MAX; (head.texels() / 2) as usize]);
        let lit = shot(&rig, &mut core, on(look));
        assert!(differing(&lit, &bare) >= 20, "{primary}: fixture: the pillar casts nothing the map answers");
        rig.no_errors();
    }
}

/// **After a change, the very next frame is the march's picture of the changed world.** Two
/// cores over one world: one with the map on (kept whole between changes), one with it off.
/// After each change (a dig, a plant born, a plant dying, a plant moved, the sun stepped, the
/// slicer stepped, the world loaded again), every frame until the map is whole again, and the
/// first at rest, the map's picture differs from the march's of the same world at no more than
/// [`ALLOWED`] pixels: a tile the change touched is rebuilt or left invalid (a ray), never read
/// stale. The sun step is the one change the design lets show for a sweep (STEP4-SCOPE section
/// 2: "shadows follow the sun in sub-texel steps"): the map answers, and casts its unsure rays,
/// along the sun it was built for until the new map is swapped in, so during that sweep the
/// picture may differ from the march's under the new sun by no more than the march's own
/// pictures under the old and the new sun differ (plus [`ALLOWED`]); after it, [`ALLOWED`].
#[test]
fn after_each_change_the_maps_picture_is_the_marchs_from_the_next_frame() {
    let Some(mut rig) = rig() else { return };
    let mut scene = stoppers();
    rig.load(&scene);
    let mut with = rig.core();
    let mut without = rig.core();
    with.set_counting(&rig.gpu, true);
    let look = mesh(SunPath::March);
    let view = CoreCamera::perspective([20.0, 3.0, 12.0], 30.0, 45.0, 40.0, 22.0).view(PIC);
    let cut_view = CoreView { slice: Some(5), ..view };
    settled(&rig, &mut with, &|rig, core| mesh_shot(rig, core, &scene, &view, on(look)));
    let mut rebuilt_after = Vec::new();
    for change in ["dig", "plant born", "plant dies", "plant moves", "sun step", "slicer step", "world load"] {
        let mut v = view;
        let mut step_moves = 0;
        let mut tiles: Vec<TileBox> = Vec::new();
        let mut plant = false;
        match change {
            // A pillar cell under the canopy's light, and a terrain cell of the pillar at x 33.
            "dig" => {
                scene.cells[idx(33, 5, 4)] = Default::default();
                scene.cells[idx(6, 5, 14)] = Default::default();
                tiles = vec![TileBox { x: 33..34, z: 4..5 }, TileBox { x: 6..7, z: 14..15 }];
            }
            "plant born" => {
                for y in 2..7 {
                    stamp(&mut scene, 15, y, 8, PART_TRUNK, 0, 0.0);
                }
                tiles = vec![TileBox { x: 15..16, z: 8..9 }];
                plant = true;
            }
            "plant dies" => {
                for y in 2..7 {
                    scene.cells[idx(20, y, 11)] = Default::default();
                }
                tiles = vec![TileBox { x: 20..21, z: 11..12 }];
                plant = true;
            }
            "plant moves" => {
                for y in 2..7 {
                    scene.cells[idx(15, y, 8)] = Default::default();
                    stamp(&mut scene, 17, y, 6, PART_TRUNK, 0, 0.0);
                }
                tiles = vec![TileBox { x: 15..16, z: 8..9 }, TileBox { x: 17..18, z: 6..7 }];
                plant = true;
            }
            "sun step" => {
                let before = mesh_shot(&rig, &mut without, &scene, &v, look);
                let mut l = rig.r.look();
                let s = l.sun;
                // About 0.6 degrees round the vertical: a few hours of the 1x clock at once.
                let (c, sn) = (0.01f32.cos(), 0.01f32.sin());
                l.sun = [s[0] * c - s[2] * sn, s[1], s[0] * sn + s[2] * c];
                rig.r.force_look_for_test(l);
                rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
                let after = mesh_shot(&rig, &mut without, &scene, &v, look);
                step_moves = differing(&before, &after);
                assert!(step_moves > 0, "fixture: the sun step moves nothing");
            }
            "slicer step" => v = cut_view,
            _ => {}
        }
        if change == "world load" {
            rig.load(&scene);
            for c in [&mut with, &mut without] {
                c.rebuild_bricks(&rig.gpu).unwrap();
            }
        } else if !tiles.is_empty() {
            rig.load(&scene);
            let terrain = if plant { TerrainChange::None } else { TerrainChange::Unknown };
            for c in [&mut with, &mut without] {
                c.update_tiles_with(&rig.gpu, &tiles, terrain.clone()).unwrap();
            }
        }
        let mut worst = Vec::new();
        let mut frames = 0;
        let edge = change == "sun step";
        loop {
            let on_pic = mesh_shot(&rig, &mut with, &scene, &v, on(look));
            let c = with.work_counts(&rig.gpu).unwrap();
            let off = mesh_shot(&rig, &mut without, &scene, &v, look);
            let d = differing(&on_pic, &off);
            let whole = with.sun_map_settled() == Some(true);
            worst.push(d);
            frames += 1;
            if frames == 1 {
                rebuilt_after.push((change, c.sun_map));
            }
            let bound = if edge && !whole { step_moves + ALLOWED } else { ALLOWED };
            assert!(d <= bound, "{change}: frame {frames} after it, the map's picture differs from the march's at {d} pixels (bound {bound}; counts {:?})", c.sun_map);
            if whole && c.sun_map == sun_map::Counts::default() {
                break;
            }
            assert!(frames < 40, "{change}: the map did not come to rest in 40 frames");
        }
        eprintln!("{change}: {frames} frames to rest, differing pixels by frame {worst:?}");
    }
    eprintln!("tiles rebuilt on the first frame after each change: {rebuilt_after:?}");
    rig.no_errors();
}

/// **The plants, figures and water read the one map.** `far_split.rs`'s grove under its roof
/// (the plant pass's cells; the roof's shadow falls on part of it), a pond beside it and three
/// one-voxel animals, two in the roof's shadow and one in the sun; the ray primary and the
/// app's mesh, life and water on. With the map on (whole), the picture is the switch-off one
/// within [`ALLOWED`] pixels and the plant shade puts its asks to the map, which answers most;
/// and a map that says lit everywhere lights plant pixels: the plant pass reads the core's
/// `rcExtra`, not a copy (SUN-MAP-JOIN's rebind of Life's camera group).
#[test]
fn the_plants_figures_and_water_read_the_one_map() {
    use super::far_split::{UPRIGHT, grove, load_plants, plant_rig, tile};
    use crate::figures::{CLASS_TORSO, FigureFrame, FigureInstance, FigureVoxel, PaletteEntry};
    let Some(mut rig) = plant_rig(false) else { return };
    let (mut scene, cells) = grove(true);
    for x in 36..40 {
        for z in 0..4 {
            water(&mut scene, x, 2, z, 1.0);
        }
    }
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_TORSO, false, 63, 0)]));
    let still = [0.0; 4];
    let tiles = [
        tile(0, [12.5, 3.0, 8.5], UPRIGHT, [0.0, 0.5, 0.0], 1.0, still),
        tile(0, [16.5, 3.0, 10.5], UPRIGHT, [0.0, 0.5, 0.0], 1.0, still),
        tile(0, [30.5, 3.0, 16.5], UPRIGHT, [0.0, 0.5, 0.0], 1.0, still),
    ];
    rig.r.set_figures(FigureFrame {
        figures: tiles.iter().enumerate().map(|(i, &a)| FigureInstance { id: i as u64 + 1, a, b: None, weight_b: 0.0, alpha: 1.0, highlight: 0.0 }).collect(),
        palette: vec![PaletteEntry { base: [0.7, 0.1, 0.03], emit: None }],
        ..Default::default()
    });
    load_plants(&mut rig, &scene, &cells);
    let views = [
        ("grove under the roof, straight down", CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC)),
        ("grove and pond, perspective", CoreCamera::perspective([24.0, 3.0, 10.0], 200.0, 35.0, 40.0, 30.0).view(PIC)),
    ];
    let looks = [("ray", CoreLook { life: true, water: true, aa: Antialias::None, ..CoreLook::default() }), ("app mesh", CoreLook { sun: SunPath::March, ..CoreLook::app() })];
    for (primary, look) in looks {
        let mut core = rig.core();
        core.set_counting(&rig.gpu, true);
        let mesh = primary != "ray";
        for (what, view) in &views {
            let at = format!("{primary}, {what}");
            let shot = |rig: &Rig, core: &mut RenderCore, look: CoreLook| if mesh { mesh_shot(rig, core, &scene, view, look) } else { rig.shot(core, view, look) };
            let off = shot(&rig, &mut core, look);
            let on_pic = settled(&rig, &mut core, &|rig, core| shot(rig, core, on(look)));
            let d = differing(&on_pic, &off);
            let r = core.work_counts(&rig.gpu).unwrap().sun_map_read;
            eprintln!("{at}: {d} pixels differ; asks {r:?}");
            assert!(d <= ALLOWED, "{at}: with the map on the picture differs from off at {d} pixels");
            assert!(on_pic.surface.iter().any(|s| kind(*s) == 2), "{at}: fixture: no plant in view");
            assert!(r.plant_asks > 0 && r.plant_mapped * 10 >= r.plant_asks * 9, "{at}: the plant shade's map answered {} of {} asks", r.plant_mapped, r.plant_asks);
            // Lit everywhere: the roof's shadow on the plants goes (the plant pass reads it).
            let (head, saved) = Head::read(&rig, &core);
            let depths = saved[head.depths() as usize..(head.depths() + head.texels() / 2) as usize].to_vec();
            write(&rig, &core, head.depths(), &vec![u32::MAX; depths.len()]);
            let lit = shot(&rig, &mut core, on(look));
            let plants_lit = (0..lit.surface.len()).filter(|&p| kind(on_pic.surface[p]) == 2 && step(&lit.rgba, &on_pic.rgba, p) > 0).count();
            assert!(plants_lit >= 10, "{at}: a map that says lit everywhere changes {plants_lit} plant pixels: the plant pass does not read it");
            write(&rig, &core, head.depths(), &depths);
        }
        rig.no_errors();
    }
}

/// The hardware sun (`mesh_rtx.wgsl`'s `rcSun`) reads the map as the march's does.
#[cfg(feature = "rtx")]
mod traced {
    use super::super::mesh_glyphs::{leafy_rig, load_leafy};
    use super::*;
    use crate::wgpu_backend::allow_ray_queries;
    use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;

    /// **Under the hardware sun, with the map on, its picture, and nine asks in ten answered.**
    /// `hw_sun.rs`'s stoppers on leaf cutouts, the hardware sun handed in. Rejects a hardware
    /// `rcSun` that skips the map, or casts its unsure rays along another sun.
    #[test]
    fn with_the_map_on_the_hardware_sun_draws_its_picture_and_the_map_answers_most_asks() {
        allow_ray_queries(true);
        let opened = Gpu::open();
        allow_ray_queries(false);
        let gpu = match opened {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("skipped: no GPU device ({e})");
                return;
            }
        };
        if !gpu.ray_queries() {
            eprintln!("skipped: the device has no ray queries");
            return;
        }
        let scene = stoppers();
        let mut rig = leafy_rig(gpu);
        load_leafy(&mut rig, &scene);
        let mut core = rig.core();
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
        core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
        for sun in [SunPath::Hardware, SunPath::HardwarePlantMarch] {
            off_and_on(&mut rig, &mut core, &scene, mesh(sun));
            assert!(core.hardware_sun_drawn(), "{sun:?}: the frame did not trace");
        }
    }
    /// A leafy rig on a device with ray queries, `scene` loaded and the hardware sun handed
    /// in, or `None` (skipped).
    fn hw_rig(scene: &Scene) -> Option<(Rig, RenderCore)> {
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

    /// SUN-MAP-FIX2: **the timing-only terrain sun with the map asked for draws its own
    /// picture and builds no map.** `CoreLook { sun: HardwareTerrain, sun_map: true }` was
    /// accepted, and there the map (which sees plants, logs and interim animals) answered
    /// against that sun's ray (which lets them through) at each one's shadow. The core now
    /// runs that look with the map off ([`CoreLook::sun_map_on`]): on the stoppers' world
    /// (crowns, a log, interim animals), its picture is the one with the map not asked for,
    /// byte for byte, no map stands, and no ask is put to one.
    #[test]
    fn the_terrain_sun_with_the_map_asked_for_draws_its_own_picture() {
        let scene = stoppers();
        let Some((rig, mut core)) = hw_rig(&scene) else { return };
        let (what, view) = views().remove(0);
        let look = mesh(SunPath::HardwareTerrain);
        let off = mesh_shot(&rig, &mut core, &scene, &view, look);
        assert!(core.hardware_sun_drawn(), "{what}: the terrain sun's frame did not trace");
        core.set_counting(&rig.gpu, true);
        for _ in 0..3 {
            let asked = mesh_shot(&rig, &mut core, &scene, &view, on(look));
            assert!(core.hardware_sun_drawn(), "{what}: the terrain sun's frame with the map asked for did not trace");
            assert_eq!(core.sun_map_settled(), None, "a world sun map stands under the terrain sun");
            assert_eq!(core.work_counts(&rig.gpu).unwrap().sun_map_read, Default::default(), "asks put to a map under the terrain sun");
            assert_eq!(differing(&asked, &off), 0, "{what}: the terrain sun's picture changes with the map asked for");
        }
        // And the same core builds it again for the app's sun.
        let _ = settled(&rig, &mut core, &|rig, core| mesh_shot(rig, core, &scene, &view, on(mesh(SunPath::HardwarePlantMarch))));
        rig.no_errors();
    }

    /// Floor (top at y = 2), a terrain block x 10..13, y 2..4, z 8..11 and a lone terrain cell
    /// at (20, 2, 14), with an overhang over it at (21, 4, 14).
    fn terrain_blocks() -> Scene {
        let mut s = Scene::empty().floor();
        for x in 10..13 {
            for y in 2..4 {
                for z in 8..11 {
                    s.solid(x, y, z, 2);
                }
            }
        }
        s.solid(20, 2, 14, 2);
        s.solid(21, 4, 14, 2);
        s
    }

    /// Asks from a terrain cell itself, on its faces that the sun leaves it by (a fine model's,
    /// figure's or water's ask can stand in a terrain cell; the march reads that cell first and
    /// is dark there, the hardware's ray starts past the face and does not): every exposed face
    /// of [`terrain_blocks`]'s cells above the floor turned to `sun`, and the floor's top in
    /// x 4..30, z 4..20, each at 3 x 3 points off its edges.
    fn terrain_asks(scene: &Scene, sun: [f32; 3]) -> Vec<([f32; 3], [i32; 3])> {
        const AT: [f32; 3] = [0.25, 0.5, 0.75];
        let solid = |c: [i32; 3]| c.iter().all(|&v| v >= 0) && c[0] < W as i32 && c[1] < H as i32 && c[2] < D as i32 && scene.cells[idx(c[0] as u32, c[1] as u32, c[2] as u32)] != VoxelTexel::default();
        let mut out = Vec::new();
        for z in 0..D as i32 {
            for y in 1..H as i32 {
                for x in 0..W as i32 {
                    let c = [x, y, z];
                    if !solid(c) || (y == 1 && !((4..30).contains(&x) && (4..20).contains(&z))) {
                        continue;
                    }
                    for (axis, dir) in [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)] {
                        let mut across = c;
                        across[axis] += dir;
                        if solid(across) || sun[axis] * dir as f32 <= 0.0 {
                            continue;
                        }
                        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                        for i in AT {
                            for j in AT {
                                let mut p = c.map(|v| v as f32);
                                p[axis] += if dir > 0 { 1.0 } else { 0.0 };
                                p[a] += i;
                                p[b] += j;
                                out.push((p, c));
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// Each ask's `[sun, map]` on the device: `rcSun` of the hardware (`mesh_rtx.wgsl`, up to
    /// its probe) under `MR_SUN` `mr_sun`, with the map asked first (`map`) or not (its ray then
    /// cast along the map's sun, as an unsure ask's is), and `rcSunMap`'s answer.
    fn hw_probe(rig: &Rig, c: &RenderCore, asks: &[([f32; 3], [i32; 3])], mr_sun: u32, map: bool) -> Vec<[f32; 2]> {
        use super::super::super as core;
        let core_src = core::source().unwrap();
        assert_eq!(core_src.matches("fn rcSun(").count(), 1);
        let rtx = crate::wgpu_backend::mesh_core::rtx::RTX;
        let mut sun = rtx.split("// --- the probe").next().unwrap().replace("@group(3) @binding(1) var<uniform> mr: MrOpts;", "");
        let ask = "let mapped = smOn();";
        assert_eq!(sun.matches(ask).count(), 1, "the hardware rcSun no longer asks the map as the probe expects");
        if !map {
            sun = sun.replacen(ask, "let mapped = false; L = smSun();", 1);
        }
        let src = format!(
            "enable wgpu_ray_query;\n{}\n{sun}\n{}",
            core_src.replace("fn rcSun(", "fn rcSunMarch("),
            r#"
@group(2) @binding(24) var<storage,read_write> smProbeAsks: array<vec4<f32>>;
@compute @workgroup_size(64) fn hwSunProbe(@builtin(global_invocation_id) gid: vec3<u32>) {
    rcSetup();
    let i = gid.x;
    if (i < arrayLength(&smProbeAsks) / 2u) {
        let p = smProbeAsks[2u * i].xyz;
        let cell = vec3<i32>(smProbeAsks[2u * i + 1u].xyz);
        let m = rcSunMap(p, cell);
        let s = rcSun(p, cell);
        smProbeAsks[2u * i] = vec4(s, f32(m), 0.0, 0.0);
    }
}"#
        );
        let p = rig.r.params();
        let mut constants = core::life::module_constants(&src, core::Specialization(core::CorePipelines::spec_of(&p)), p.wrap_z).unwrap();
        constants.retain(|(k, _)| k != "MR_SUN");
        constants.push(("MR_SUN".to_owned(), f64::from(mr_sun)));
        let constants: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        let gpu = &rig.gpu;
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(src.into()) });
        let layout = core::layout(gpu, "hardware sun probe", &[core::entry(24, core::storage_buffer(false), wgpu::ShaderStages::COMPUTE)]);
        let rt = core::layout(gpu, "hardware sun probe tlas", &[core::entry(0, wgpu::BindingType::AccelerationStructure { vertex_return: false }, wgpu::ShaderStages::COMPUTE)]);
        let (world_layout, world) = rig.r.world_inputs().unwrap();
        let pipe = crate::pipeline_cache::ray_query_turn(|| {
            core::compute(gpu, "hardware sun probe", &module, "hwSunProbe", &[Some(world_layout), Some(&c.cam_layout), Some(&layout), Some(&rt)], &constants)
        });
        let words: Vec<f32> = asks.iter().flat_map(|&(p, cell)| [p[0], p[1], p[2], 0.0, cell[0] as f32, cell[1] as f32, cell[2] as f32, 0.0]).collect();
        let buf = gpu.buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (words.len() * 4) as u64,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&buf, 0, bytemuck::cast_slice(&words));
        let group = core::group(gpu, "hardware sun probe", &layout, &[(24, buf.as_entire_binding())]);
        let tlas = c.hw.rtx.as_ref().expect("the hardware sun's structures").tlas();
        let rt_group = core::group(gpu, "hardware sun probe tlas", &rt, &[(0, tlas.as_binding())]);
        let mut enc = gpu.encoder("hardware sun probe");
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &c.cam_group, &[]);
            pass.set_bind_group(2, &group, &[]);
            pass.set_bind_group(3, &rt_group, &[]);
            pass.dispatch_workgroups((asks.len() as u32).div_ceil(64), 1, 1);
        }
        gpu.queue.submit([enc.finish()]);
        let back = read_words(gpu, &buf, buf.size()).unwrap();
        (0..asks.len()).map(|i| [f32::from_bits(back[8 * i]), f32::from_bits(back[8 * i + 1])]).collect()
    }

    /// SUN-MAP-FIX2: **under the hardware sun (`MR_SUN` 1 and 3), an ask whose own cell is
    /// terrain is the hardware's, the map on or off.** `smOwnShade` darkens an ask whose own
    /// cell stops the sun whole, but not terrain: the march reads its own cell first (dark
    /// either way), the hardware's ray does not (`mrSun`: the terrain from 1e-3 along the ray,
    /// `mrRun` and `mrPlantSun` read a stop or plant cell alone). From the faces the sun leaves
    /// a terrain cell by ([`terrain_asks`]) that ray is lit wherever nothing stands sunward;
    /// with the map on each ask must get what it gets with the map off. Rejects an own-cell
    /// rule that darkens terrain (SUN-MAP-TESTS' mutant (d)).
    #[test]
    fn under_the_hardware_sun_an_ask_from_a_terrain_cell_is_the_hardwares() {
        let scene = terrain_blocks();
        let Some((mut rig, mut core)) = hw_rig(&scene) else { return };
        let view = CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 90.0, 26.0).view(PIC);
        let unit = |v: [f32; 3]| {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.map(|x| x / l)
        };
        let mut failures = Vec::new();
        let (mut asked, mut lit, mut shade) = (0, 0, 0);
        for sun in [unit([0.62, 0.74, 0.25]), unit([-0.55, 0.70, -0.45])] {
            let mut l = crate::weather::noon(&rig.r.params());
            l.sun = sun;
            rig.r.force_look_for_test(l);
            rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
            let _ = settled(&rig, &mut core, &|rig, core| mesh_shot(rig, core, &scene, &view, on(mesh(SunPath::Hardware))));
            assert!(core.hardware_sun_drawn(), "the frame did not trace");
            let asks = terrain_asks(&scene, sun);
            for mr_sun in [1, 3] {
                let off = hw_probe(&rig, &core, &asks, mr_sun, false);
                let on_ = hw_probe(&rig, &core, &asks, mr_sun, true);
                for ((&(p, cell), o), n) in asks.iter().zip(&off).zip(&on_) {
                    asked += 1;
                    lit += usize::from(o[0] >= 1.0);
                    shade += usize::from(o[0] <= 0.0);
                    if o[0] != n[0] {
                        failures.push(format!("sun {sun:?}, MR_SUN {mr_sun}: ask {p:?} from the terrain cell {cell:?}: the hardware {} with the map off, {} with it on (the map said {})", o[0], n[0], n[1]));
                    }
                }
            }
        }
        rig.no_errors();
        eprintln!("asks from a terrain cell: {asked}, the hardware lit at {lit} and dark at {shade} with the map off");
        assert!(failures.is_empty(), "{} failures: {:#?}", failures.len(), &failures[..failures.len().min(13)]);
        assert!(lit > 0 && shade > 0, "fixture: the hardware's ray from a terrain cell lit nowhere or dark nowhere");
    }
}
