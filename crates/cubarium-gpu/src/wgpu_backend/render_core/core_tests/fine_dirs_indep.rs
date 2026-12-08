//! DIRS-TESTS (independent pass over FINE-DIRS): **the cull by direction never changes what is
//! drawn.** Requirements (the FINE-DIRS brief): no face that could be seen is dropped, for any
//! kind of entry and camera; the sun map casts from every face that faces the sun, not the
//! eye; whatever is indexed by face names the same face after the sort; a model put unsorted
//! at run time draws as the same model given whole.
//!
//! Oracle throughout: the same pass with the cull switched off (`dirs_cull`, the switch
//! `CUBARIUM_FINE_DIRS=off` sets), which submits every face and leaves the facing test to the
//! shader. Pictures and the fine sun map must be the same to the byte. Each fixture also shows
//! that the cull is at work in it (fewer faces submitted than its entries' levels hold), so an
//! equality never passes on a frame the cull did not touch.
//!
//! A child of `core_tests`, GPU only; skips without an adapter as every test here does.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec, by_direction};
use crate::fine_skin::{MeshVoxel, model_from_voxels_in};
use crate::frig::{IDENTITY, Rows};
use crate::wgpu_backend::render_core::fine::FineStats;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary, SunPath};

/// The floor's top (`Scene::floor`).
const G: f32 = 2.0;
/// Larger than `PIC`, so a sliver of a face is a few pixels.
const SIZE: (u32, u32) = (192, 128);

/// The two-part figure's cells (quarter voxels, the model frame's 0 at its low corner): a base
/// 2 x 1 x 2 world voxels (bone 0, colour 0) with a notch, and on it a post 1 x 1.5 x 1 with an
/// arm off its top (bone 1, colour 1). Every direction has faces, unevenly.
fn two_part_cells() -> Vec<([i32; 3], u8)> {
    let mut cells = Vec::new();
    for x in 0..8 {
        for z in 0..8 {
            for y in 0..4 {
                if !(x >= 6 && z >= 6 && y >= 2) {
                    cells.push(([x, y, z], 0u8));
                }
            }
        }
    }
    for x in 0..4 {
        for z in 2..6 {
            for y in 4..10 {
                cells.push(([x, y, z], 1));
            }
        }
    }
    for x in 4..8 {
        for z in 2..4 {
            for y in 8..10 {
                cells.push(([x, y, z], 1));
            }
        }
    }
    cells
}

/// The figure as a rigged model: each face follows its voxel's bone rigidly.
fn rigged() -> Model {
    Model::build(
        &ModelSpec { name: "dirs-indep rigged".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: true },
        Grid::from_cells(two_part_cells().into_iter().map(|(p, b)| (p, u16::from(b), b))),
        vec![Colour { base: [0.85, 0.45, 0.2], emit: None }, Colour { base: [0.2, 0.55, 0.85], emit: None }],
    )
    .unwrap()
}

/// The figure as a skinned model (each voxel bound wholly to its part's bone).
fn skinned() -> Model {
    let voxels: Vec<MeshVoxel> = two_part_cells()
        .into_iter()
        .map(|(p, b)| MeshVoxel { p, srgb: if b == 0 { [210, 200, 60] } else { [150, 60, 200] }, inf: [(b, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)] })
        .collect();
    model_from_voxels_in("dirs-indep skinned", &voxels, 0.25, 1, None).unwrap()
}

/// An uneven stepped block, unrigged (quarter voxels, three world voxels across).
fn steps(colour: [f32; 3]) -> Model {
    let cells = (0..12).flat_map(move |x| (0..10).flat_map(move |z| (0..(x / 3 + z / 4 + 2)).filter(move |y| (x + 2 * y + z) % 9 != 4).map(move |y| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: "dirs-indep steps".into(), finest: 0.25, anchor: [-1.5, 0.0, -1.25], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: colour, emit: None }],
    )
    .unwrap()
}

/// Bone 1 turned half a turn about the model's z through (1, 2.5): the post and arm stand
/// upside down on the base's top, so their rest -y and -x faces face up and to +x.
const FLIP: Rows = [[-1.0, 0.0, 0.0, 2.0], [0.0, -1.0, 0.0, 5.0], [0.0, 0.0, 1.0, 0.0]];

fn posed(key: u64, model: usize, pos: [f32; 3], heading: f32) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Posed { pos, heading, first: 0, count: 2 } }
}

fn free(key: u64, model: usize, pos: [f32; 3], heading: f32) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Free { pos, heading } }
}

/// Rigged and skinned figures posed (model 0 rigged, 1 skinned) at several headings, and one
/// of each standing unposed (they show the cull at work).
fn figures() -> Vec<FineInstance> {
    vec![
        posed(1, 0, [10.0, G, 8.0], 0.0),
        posed(2, 0, [16.0, G, 13.0], 2.2),
        posed(3, 1, [22.0, G, 8.0], 0.7),
        posed(4, 1, [28.0, G, 13.0], 4.0),
        free(5, 0, [13.0, G, 17.0], 1.0),
        free(6, 1, [25.0, G, 17.0], 5.0),
    ]
}

/// The game's orbit from above, a low close look across the figures, and a parallel camera
/// straight down (the flipped parts' rest -y faces face it).
fn figure_views() -> Vec<(&'static str, CoreView)> {
    vec![
        ("orbit 45", CoreCamera::framing([19.0, 3.0, 12.0], 45.0, 45.0, 35.0, 26.0, SIZE).view(SIZE)),
        ("low close", CoreCamera::framing([16.0, 3.5, 11.0], 200.0, 12.0, 50.0, 9.0, SIZE).view(SIZE)),
        ("parallel down", CoreCamera::orthographic([19.0, 3.0, 12.0], 30.0, PITCH_MAX, 18.0).view(SIZE)),
    ]
}

/// One frame: the picture, the fine sun map's texels and the pass's meter.
struct Frame {
    rgba: Vec<u8>,
    map: Vec<u8>,
    stats: FineStats,
}

fn frame(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook) -> Frame {
    if matches!(look.primary, Primary::Mesh { .. }) {
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    }
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, SIZE).expect("core frame");
    let map = read_raw(&rig.gpu, &core.fine_sun.map, 2);
    Frame { rgba, map, stats: core.fine_stats().expect("a fine pass") }
}

/// A fresh core with `models`, the cull on or off, `poses` and `instances` handed over.
fn core_with(rig: &Rig, models: Vec<Model>, cull: bool, poses: &[Rows], instances: &[FineInstance]) -> RenderCore {
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models, ..Default::default() })).unwrap();
    core.fine.as_mut().unwrap().dirs_cull = cull;
    hand(&mut core, poses, instances);
    core
}

/// What the presenter hands the pass each picture (no level fades, the finest level).
fn hand(core: &mut RenderCore, poses: &[Rows], instances: &[FineInstance]) {
    core.set_fine_poses(poses.to_vec());
    core.set_fine_instances(instances.to_vec(), LodLook { fade_s: 0.0, ..LodLook::default() }, Some(0));
}

fn differing(a: &[u8], b: &[u8], bpp: usize) -> usize {
    assert_eq!(a.len(), b.len(), "the same size");
    a.chunks_exact(bpp).zip(b.chunks_exact(bpp)).filter(|(p, q)| p != q).count()
}

/// The cull on (`a`) draws what it off (`b`) draws: the picture and the fine sun map.
fn same(a: &Frame, b: &Frame, what: &str) {
    let px = differing(&a.rgba, &b.rgba, 4);
    assert_eq!(px, 0, "{what}: {px} pixels differ with the cull on (on {:?}, off {:?})", a.stats, b.stats);
    let texels = differing(&a.map, &b.map, 2);
    assert_eq!(texels, 0, "{what}: {texels} fine sun map texels differ with the cull on");
}

/// **Rigged and skinned figures posed by their bones draw the same with the cull.** Their
/// second bone turns the post and arm upside down, so faces that face down and away at rest
/// face up and toward the cameras; the cull must not decide from the rest frame. Unposed
/// figures of both kinds stand beside them, so the frame's cull is at work. From an orbit, a
/// low close look and a parallel camera straight down, the pictures and the fine sun map are
/// the same with the cull on and off. Rejects posed or skinned entries culled by their rest
/// pose (the flipped post loses the faces it now shows), and a skinned draw's records named
/// from a face's old place.
#[test]
fn dirs_indep_posed_rigged_and_skinned_figures_draw_the_same_with_the_cull() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let models = || vec![rigged(), skinned()];
    assert!(!models()[1].levels[0].skin.is_empty(), "fixture: the second model is skinned");
    let poses = [IDENTITY, FLIP];
    let look = CoreLook::default();
    let mut on = core_with(&rig, models(), true, &poses, &figures());
    let mut off = core_with(&rig, models(), false, &poses, &figures());
    let (mut faces, mut whole) = (0, 0);
    for (k, (name, view)) in figure_views().iter().enumerate() {
        let a = frame(&rig, &mut on, &scene, view, look);
        let b = frame(&rig, &mut off, &scene, view, look);
        assert!(a.stats.instances > 0 && a.stats.casters > 0, "{name}: the fixture draws figures and they cast: {:?}", a.stats);
        (faces, whole) = (faces + a.stats.faces, whole + a.stats.faces_whole);
        same(&a, &b, name);
        if k == 0 {
            // The pose shows: the same frame at rest differs.
            hand(&mut on, &[IDENTITY, IDENTITY], &figures());
            let rest = frame(&rig, &mut on, &scene, view, look);
            assert!(differing(&rest.rgba, &a.rgba, 4) > 0, "fixture: the flipped pose shows in the picture");
            hand(&mut on, &poses, &figures());
        }
    }
    assert!(faces < whole, "the cull is at work in the frames ({faces} of {whole} faces)");
    rig.no_errors();
}

/// The sun of `params()`, toward +x, up and -z.
fn sun() -> [f32; 3] {
    params().sun
}

/// Stepped blocks turned every which way and a building: they cast on the floor and on each
/// other.
fn casters() -> Vec<FineInstance> {
    vec![
        free(1, 0, [12.0, G, 10.0], 0.4),
        free(2, 1, [16.0, G, 14.0], 2.0),
        free(3, 0, [21.0, G, 9.0], 3.7),
        free(4, 1, [25.0, G, 14.0], 5.3),
        FineInstance { key: 5, model: 0, place: FinePlace::Building { pos: [18.0, G, 18.0], heading: std::f32::consts::FRAC_PI_2 } },
    ]
}

/// **The sun map casts from the faces that face the sun, whichever way the eye looks, on the
/// raster path as on the traced one.** The camera looks from the -x, +z side and the sun
/// shines from +x and -z: the faces the eye sees and the faces the sun lights share only +y.
/// Under the traced sun, the raster sun map and the cached map the app draws with, the fine
/// sun map's texels (and the picture) are the same with the cull on and off; the sun map's
/// cull is at work (fewer faces cast than its casts' levels hold) and the fixture's casts mark
/// the map (it differs from one with no casters). Rejects a sun map that takes the eye's
/// directions (its sun-facing sides go missing from the map), and one culled on one path only.
#[test]
fn dirs_indep_the_sun_map_casts_the_faces_facing_the_sun_on_every_sun_path() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let models = || vec![steps([0.8, 0.75, 0.6]), steps([0.4, 0.7, 0.5])];
    let view = CoreCamera::framing([18.0, 3.0, 13.0], 135.0, 35.0, 35.0, 26.0, SIZE).view(SIZE);
    let s = sun();
    assert!(view.eye[0] < 12.0 && view.eye[2] > 18.0 && s[0] > 0.0 && s[2] < 0.0, "fixture: the eye on the -x, +z side ({:?}), the sun from +x, -z ({s:?})", view.eye);
    let looks = [
        ("traced", CoreLook::default()),
        ("raster", CoreLook { sun: SunPath::Raster { terrain_ray: false, coarse: false, small: true, draw_only: false }, ..CoreLook::default() }),
        ("cached, four samples", CoreLook::four_samples()),
    ];
    for (name, look) in looks {
        let a = frame(&rig, &mut core_with(&rig, models(), true, &[], &casters()), &scene, &view, look);
        let b = frame(&rig, &mut core_with(&rig, models(), false, &[], &casters()), &scene, &view, look);
        let bare = frame(&rig, &mut core_with(&rig, models(), true, &[], &[]), &scene, &view, look);
        assert!(a.stats.casters >= 4, "{name}: the fixture's models cast: {:?}", a.stats);
        assert!(a.stats.cast_faces < a.stats.cast_faces_whole, "{name}: the sun map's cull is at work ({} of {})", a.stats.cast_faces, a.stats.cast_faces_whole);
        assert!(differing(&a.map, &bare.map, 2) > 0, "{name}: the fixture's casts mark the fine sun map");
        same(&a, &b, name);
    }
    rig.no_errors();
}

/// The model's faces in an order not by direction: voxel by voxel, each voxel's six in turn.
fn unsorted(mut m: Model) -> Model {
    for l in &mut m.levels {
        l.faces.sort_by_key(|f| (f[0] & crate::fine::VOXEL_MASK, crate::fine::word_face(f[0])));
    }
    m
}

/// **A model put unsorted into a slot at run time draws as the same model given whole.** A
/// pass holds two models and draws the second at three places; an unsorted model (faces voxel
/// by voxel) is then put into the second slot. With the cull on, its pictures from two views
/// are those of a pass given that model in its list from the start, with the cull off. The
/// put changes the picture (the fixture's replacement shows). Rejects a put that keeps the
/// faces unsorted (its direction runs name other directions' faces) and a put drawn with the
/// old model's direction spans.
#[test]
fn dirs_indep_a_model_put_unsorted_draws_as_the_same_model_given_whole() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let first = steps([0.8, 0.75, 0.6]);
    let old = Model::build(
        &ModelSpec { name: "dirs-indep old".into(), finest: 0.25, anchor: [-1.0, 0.0, -1.0], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..8).flat_map(|x| (0..3).flat_map(move |y| (0..8).map(move |z| ([x, y, z], 0u16, 0u8))))),
        vec![Colour { base: [0.9, 0.2, 0.2], emit: None }],
    )
    .unwrap();
    let new = rigged();
    let put = unsorted(new.clone());
    assert!(!by_direction(&put.levels[0].faces), "fixture: the put model's faces are not by direction");
    let instances = vec![free(1, 0, [12.0, G, 10.0], 0.4), free(2, 1, [17.0, G, 12.0], 1.1), free(3, 1, [22.0, G, 9.0], 3.0), free(4, 1, [26.0, G, 15.0], 4.6)];
    let views = [
        ("orbit 45", CoreCamera::framing([19.0, 3.0, 12.0], 45.0, 45.0, 35.0, 24.0, SIZE).view(SIZE)),
        ("orbit 220", CoreCamera::framing([19.0, 3.0, 12.0], 220.0, 30.0, 35.0, 24.0, SIZE).view(SIZE)),
    ];
    let look = CoreLook::default();
    let mut on = core_with(&rig, vec![first.clone(), old], true, &[], &instances);
    let before = frame(&rig, &mut on, &scene, &views[0].1, look);
    assert!(on.put_fine_model(&rig.gpu, 1, put).unwrap(), "the put is taken");
    hand(&mut on, &[], &instances);
    let mut whole = core_with(&rig, vec![first, new], false, &[], &instances);
    for (k, (name, view)) in views.iter().enumerate() {
        let a = frame(&rig, &mut on, &scene, view, look);
        let b = frame(&rig, &mut whole, &scene, view, look);
        assert!(a.stats.instances >= 3, "{name}: the fixture draws the put model: {:?}", a.stats);
        assert!(a.stats.faces < a.stats.faces_whole, "{name}: the cull is at work ({} of {})", a.stats.faces, a.stats.faces_whole);
        if k == 0 {
            assert!(differing(&before.rgba, &a.rgba, 4) > 0, "fixture: the put model shows");
        }
        same(&a, &b, name);
    }
    rig.no_errors();
}

/// **Under the FIGURE-WHY probe that splits each draw in two, the cull draws what it draws
/// without the cull.** The probe (`CUBARIUM_FIGURE_WHY=split_draws`, one a process: run this
/// by name with it set) halves the faces of each draw, now each run of directions; the halves
/// must still cover every face of each run, at its own place. The posed, skinned and standing
/// figures from an orbit: the pictures with the cull on and off are the same. Rejects halves
/// taken across a direction boundary or counted from the level's first face.
#[test]
#[ignore = "probe: run by name with CUBARIUM_FIGURE_WHY=split_draws"]
fn dirs_indep_the_split_draws_probe_draws_every_face_of_each_run() {
    use crate::wgpu_backend::render_core::figure_why::FigureWhy;
    assert_eq!(FigureWhy::get(), FigureWhy::SplitDraws, "run with CUBARIUM_FIGURE_WHY=split_draws");
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let models = || vec![rigged(), skinned()];
    let poses = [IDENTITY, FLIP];
    let look = CoreLook::default();
    let mut on = core_with(&rig, models(), true, &poses, &figures());
    let mut off = core_with(&rig, models(), false, &poses, &figures());
    let (mut faces, mut whole) = (0, 0);
    for (name, view) in figure_views() {
        let a = frame(&rig, &mut on, &scene, &view, look);
        let b = frame(&rig, &mut off, &scene, &view, look);
        (faces, whole) = (faces + a.stats.faces, whole + a.stats.faces_whole);
        same(&a, &b, name);
    }
    assert!(faces < whole, "the cull is at work in the frames ({faces} of {whole} faces)");
    rig.no_errors();
}
