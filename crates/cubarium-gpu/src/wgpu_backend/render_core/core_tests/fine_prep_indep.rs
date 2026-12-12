//! FINE-TESTS (independent): **a frame the fine pass keeps is the frame a fresh pass makes from
//! the same inputs, and no frame is kept across a change of any of them.**
//!
//! The oracle throughout is a fresh pass (a new core, the same models, instances, switches,
//! clock and renderer) drawing the same view: its first frame is made from scratch, so the
//! continuing pass's picture must equal it whether that pass kept its frame or made one. Each
//! change also asks the public meter (`fine_cpu().reused`) that a frame was made, and each
//! fixture checks that its change shows, so an equality cannot pass on a picture that never
//! held the thing under test. Nothing here pins a default, a count of the fixture's or a hash.
//!
//! A child of `core_tests`, GPU only; skips without an adapter as every test here does.
#![forbid(unsafe_code)]

use super::*;
use super::cover_put_indep::block;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::frig::{IDENTITY, Rows};
use crate::wgpu_backend::render_core::fine::FineStats;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary, SunPath, temporal::Settings};

/// The floor's top (`Scene::floor`).
const G: f32 = 2.0;

/// A `w x h x w` box of world voxels at quarter-voxel fine voxels, one level.
fn tall(w: i32, h: i32, colour: [f32; 3]) -> Model {
    let n = 4;
    let cells = (0..w * n).flat_map(move |x| (0..h * n).flat_map(move |y| (0..w * n).map(move |z| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: "tall".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: colour, emit: None }],
    )
    .unwrap()
}

fn free(key: u64, model: usize, pos: [f32; 3]) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Free { pos, heading: std::f32::consts::FRAC_PI_2 } }
}

fn building(key: u64, model: usize, pos: [f32; 3]) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Building { pos, heading: std::f32::consts::FRAC_PI_2 } }
}

fn meadow(key: u64, model: usize, pos: [f32; 3], still: bool) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Meadow { pos, layered: true, still } }
}

/// Everything the pass is given besides the view and the renderer.
#[derive(Clone)]
struct Setup {
    models: Vec<Model>,
    instances: Vec<FineInstance>,
    look: LodLook,
    level: Option<u8>,
    poses: Vec<Rows>,
    appear: f32,
    clock: f64,
    shadows: bool,
    debug: bool,
    /// A fixed meadow wind (set on the core), or none set.
    wind: Option<f32>,
}

impl Setup {
    fn new(models: Vec<Model>, instances: Vec<FineInstance>) -> Setup {
        // No level fades: only the change under test moves a frame.
        let look = LodLook { fade_s: 0.0, ..LodLook::default() };
        Setup { models, instances, look, level: None, poses: Vec::new(), appear: 0.0, clock: 0.0, shadows: true, debug: false, wind: None }
    }

    /// What the presenter hands the pass each picture.
    fn apply(&self, core: &mut RenderCore) {
        core.set_fine_appear(self.appear);
        core.set_fine_shadows(self.shadows);
        core.set_fine_debug_levels(self.debug);
        core.set_fine_clock(self.clock);
        core.set_fine_poses(self.poses.clone());
        core.set_fine_instances(self.instances.clone(), self.look, self.level);
    }

    /// A new pass for it.
    fn install(&self, rig: &Rig, core: &mut RenderCore) {
        if let Some(wind) = self.wind {
            core.set_meadow(&rig.gpu, &[], Some(wind), true).unwrap();
        }
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: self.models.clone(), ..Default::default() })).unwrap();
    }
}

/// What one picture shows and whether the pass kept its last frame for it.
struct Pic {
    rgba: Vec<u8>,
    reused: bool,
    stats: FineStats,
}

/// One picture as the app draws it: the setup handed over, the meshes synced for the mesh
/// primary, the frame drawn at `size`.
fn picture(rig: &Rig, core: &mut RenderCore, s: &Setup, scene: &Scene, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Pic {
    s.apply(core);
    if matches!(look.primary, Primary::Mesh { .. }) {
        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    }
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, size).expect("core frame");
    let cpu = core.fine_cpu().expect("a fine pass");
    Pic { rgba, reused: cpu.reused, stats: core.fine_stats().unwrap() }
}

/// The picture a fresh pass draws for the same (its first frame, made).
fn fresh(rig: &Rig, s: &Setup, scene: &Scene, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Pic {
    let mut core = rig.core();
    s.install(rig, &mut core);
    let p = picture(rig, &mut core, s, scene, view, look, size);
    assert!(!p.reused, "a fresh pass's first frame is made");
    p
}

/// Still pictures until the pass keeps its frame (at most three: one meets new keys, one is
/// made knowing them, the next is kept); the kept picture.
fn settle(rig: &Rig, core: &mut RenderCore, s: &Setup, scene: &Scene, view: &CoreView, look: CoreLook, size: (u32, u32), what: &str) -> Pic {
    for _ in 0..3 {
        let p = picture(rig, core, s, scene, view, look, size);
        if p.reused {
            return p;
        }
    }
    panic!("{what}: no frame kept within three still pictures");
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p != q).count()
}

fn same(a: &Pic, b: &Pic, what: &str) {
    assert_eq!(a.rgba.len(), b.rgba.len(), "{what}: picture sizes");
    assert!(a.rgba == b.rgba, "{what}: {} pixels differ", differing(&a.rgba, &b.rgba));
}

/// The renderer's sun turned toward `toward` (normalised), with the walk frame that uploads it.
fn set_sun(rig: &mut Rig, toward: [f32; 3]) {
    let l = (toward[0] * toward[0] + toward[1] * toward[1] + toward[2] * toward[2]).sqrt();
    let mut look = crate::weather::noon(&rig.r.params());
    look.sun = toward.map(|c| c / l);
    rig.r.force_look_for_test(look);
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

fn perspective(focus: [f32; 3], across: f32, size: (u32, u32)) -> CoreView {
    CoreCamera::framing(focus, 20.0, 35.0, 35.0, across, size).view(size)
}

/// **Posed rows changed under the same instances make a frame, and it is a fresh pass's.** A
/// `Posed` box is drawn with the identity row, then with the row moved two voxels along x, the
/// instance list itself unchanged (the presenter sets the same list each picture). Rejects a
/// pass that keys its frame on the instances alone and keeps the old pose.
#[test]
fn posed_rows_moved_under_the_same_instances_make_a_fresh_passs_frame() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let posed = FineInstance { key: 1, model: 0, place: FinePlace::Posed { pos: [12.0, G, 6.0], heading: 0.0, first: 0, count: 1 } };
    let mut s = Setup::new(vec![block(&[[0.9, 0.6, 0.2]], 8)], vec![posed]);
    s.level = Some(0);
    s.poses = vec![IDENTITY];
    let view = perspective([13.0, G, 7.0], 16.0, PIC);
    let look = CoreLook::default();
    let mut core = rig.core();
    s.install(&rig, &mut core);
    let rest = settle(&rig, &mut core, &s, &scene, &view, look, PIC, "identity");
    assert!(rest.stats.instances == 1, "the fixture draws its posed box: {:?}", rest.stats);
    s.poses = vec![[[1.0, 0.0, 0.0, 2.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]];
    let moved = picture(&rig, &mut core, &s, &scene, &view, look, PIC);
    assert!(!moved.reused, "the pose moved: a frame made");
    assert!(moved.rgba != rest.rgba, "the fixture's pose change shows");
    same(&moved, &fresh(&rig, &s, &scene, &view, look, PIC), "moved pose against a fresh pass");
    let still = settle(&rig, &mut core, &s, &scene, &view, look, PIC, "moved pose");
    same(&still, &moved, "the kept frame after the pose change");
    rig.no_errors();
}

/// **The sun turning, the fine shadows switched off and the debug levels switched on each
/// make a frame a fresh pass draws.** A tall box casts on the floor in view. Rejects a key that
/// leaves out the sun (the kept frame's sun window and casts are the old sun's) or either
/// switch.
#[test]
fn the_sun_turning_and_the_passs_switches_make_a_fresh_passs_frame() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut s = Setup::new(vec![tall(2, 8, [0.85, 0.85, 0.85])], vec![free(1, 0, [12.0, G, 12.0])]);
    s.level = Some(0);
    let view = CoreCamera::framing([12.0, G, 13.0], 210.0, 60.0, 35.0, 30.0, PIC).view(PIC);
    let look = CoreLook::default();
    let mut core = rig.core();
    s.install(&rig, &mut core);
    let lit = settle(&rig, &mut core, &s, &scene, &view, look, PIC, "first sun");
    assert_eq!((lit.stats.instances, lit.stats.casters), (1, 1), "the fixture's box is in view and casts: {:?}", lit.stats);

    set_sun(&mut rig, [-0.45, 0.8, -0.4]);
    let turned = picture(&rig, &mut core, &s, &scene, &view, look, PIC);
    assert!(!turned.reused, "the sun turned: a frame made");
    same(&turned, &fresh(&rig, &s, &scene, &view, look, PIC), "the turned sun against a fresh pass");
    let with_shadow = settle(&rig, &mut core, &s, &scene, &view, look, PIC, "turned sun");

    s.shadows = false;
    let off = picture(&rig, &mut core, &s, &scene, &view, look, PIC);
    assert!(!off.reused, "shadows switched off: a frame made");
    assert!(off.rgba != with_shadow.rgba, "the fixture's fine shadow shows");
    same(&off, &fresh(&rig, &s, &scene, &view, look, PIC), "shadows off against a fresh pass");
    settle(&rig, &mut core, &s, &scene, &view, look, PIC, "shadows off");

    s.debug = true;
    let debug = picture(&rig, &mut core, &s, &scene, &view, look, PIC);
    assert!(!debug.reused, "debug levels on: a frame made");
    assert!(debug.rgba != off.rgba, "the fixture's debug colours show");
    same(&debug, &fresh(&rig, &s, &scene, &view, look, PIC), "debug levels against a fresh pass");
    rig.no_errors();
}

/// A retained map may reuse draw records while it still projects the same casters.
#[test]
fn cached_map_reuses_only_matching_fine_casters() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    set_sun(&mut rig, [0.6, 0.8, 0.0]);
    let mut s = Setup::new(vec![tall(2, 8, [0.85; 3])], vec![free(1, 0, [12.0, G, 12.0])]);
    s.level = Some(0);
    let view = CoreCamera::framing([13.0, G, 12.0], 210.0, 60.0, 35.0, 30.0, PIC).view(PIC);
    let map = CoreLook { sun: SunPath::FILTERED_MAP, shadow_tile_texels: 128, ..CoreLook::four_samples() };
    let mut core = rig.core();
    s.install(&rig, &mut core);
    let kept = settle(&rig, &mut core, &s, &scene, &view, map, PIC, "cached map");
    assert!(kept.stats.cast_faces > 0);
    assert_eq!(kept.stats.upload_bytes, 0);
    same(&kept, &fresh(&rig, &s, &scene, &view, map, PIC), "same projection");

    let finer = CoreLook { shadow_tile_texels: 64, ..map };
    let resized = picture(&rig, &mut core, &s, &scene, &view, finer, PIC);
    assert!(!resized.reused, "the visible receiver tile axes changed");
    set_sun(&mut rig, [-0.6, 0.8, 0.0]);
    let turned = picture(&rig, &mut core, &s, &scene, &view, finer, PIC);
    assert!(!turned.reused, "the projection changed");
    assert!(differing(&turned.rgba, &resized.rgba) > 0);
    same(&turned, &fresh(&rig, &s, &scene, &view, finer, PIC), "turned projection");
    rig.no_errors();
}

/// **An uncached map never keeps a frame, and the traced frame after it is made afresh.** Under the
/// raster sun map every frame is made; back on the traced sun the first frame is made (not the
/// traced frame from before the map, whose entries the map's frames wrote over) and draws the
/// picture from before the map and a fresh pass's; the next is kept.
#[test]
fn a_map_sun_never_keeps_a_frame_and_the_traced_frame_after_it_is_made() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut s = Setup::new(vec![tall(2, 8, [0.85, 0.85, 0.85]), block(&[[0.2, 0.7, 0.9]], 8)], vec![
        free(1, 0, [12.0, G, 12.0]),
        free(2, 1, [16.0, G, 10.0]),
    ]);
    s.level = Some(0);
    let view = CoreCamera::framing([13.0, G, 12.0], 210.0, 60.0, 35.0, 30.0, PIC).view(PIC);
    let traced = CoreLook { sun: SunPath::March, ..CoreLook::four_samples() };
    let map = CoreLook { sun: SunPath::Raster { terrain_ray: false, coarse: false, small: true, draw_only: false }, ..CoreLook::four_samples() };
    let mut core = rig.core();
    s.install(&rig, &mut core);
    let before = settle(&rig, &mut core, &s, &scene, &view, traced, PIC, "traced");
    assert!(before.stats.instances == 2, "the fixture draws both boxes: {:?}", before.stats);
    for i in 0..3 {
        assert!(!picture(&rig, &mut core, &s, &scene, &view, map, PIC).reused, "map frame {i}: made");
    }
    let back = picture(&rig, &mut core, &s, &scene, &view, traced, PIC);
    assert!(!back.reused, "the first traced frame after the map is made");
    same(&back, &before, "traced again against traced before the map");
    same(&back, &fresh(&rig, &s, &scene, &view, traced, PIC), "traced again against a fresh pass");
    assert!(picture(&rig, &mut core, &s, &scene, &view, traced, PIC).reused, "the next traced frame is kept");
    rig.no_errors();
}

/// **The camera zooming, crossing the ring's seam, coming back a whole lap round, and a
/// smaller picture each draw a fresh pass's frame**, and the pass keeps its frames again after
/// each. Instances stand either side of the x seam (the world is a ring 40 wide). A zoom, the
/// seam crossing and the new size must make a frame; the lap-round view (the seam-crossed focus
/// less a whole lap) may keep one only if it draws the same.
#[test]
fn zooming_crossing_the_seam_a_lap_round_and_a_new_size_draw_a_fresh_passs_frame() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let w = W as f32;
    let s = Setup::new(vec![block(&[[0.9, 0.3, 0.2]], 8), block(&[[0.2, 0.8, 0.4], [0.9, 0.9, 0.2]], 6)], vec![
        free(1, 0, [w - 4.0, G, 5.0]),
        free(2, 1, [w - 1.5, G, 8.0]),
        free(3, 0, [1.0, G, 6.0]),
        meadow(4, 1, [3.0, G, 4.0], true),
        meadow(5, 1, [w - 6.0, G, 9.0], true),
    ]);
    let look = CoreLook::default();
    let small = (PIC.0 / 2, PIC.1 / 2);
    let base = perspective([w - 1.0, G, 6.0], 20.0, PIC);
    let steps: [(&str, CoreView, (u32, u32), bool); 4] = [
        ("zoomed in", perspective([w - 1.0, G, 6.0], 12.0, PIC), PIC, true),
        ("across the seam", perspective([w + 1.0, G, 6.0], 12.0, PIC), PIC, true),
        ("a lap round", perspective([1.0, G, 6.0], 12.0, PIC), PIC, false),
        ("a smaller picture", perspective([1.0, G, 6.0], 12.0, small), small, true),
    ];
    let mut core = rig.core();
    s.install(&rig, &mut core);
    let mut last = settle(&rig, &mut core, &s, &scene, &base, look, PIC, "base view");
    assert!(last.stats.instances >= 3, "the fixture draws its instances: {:?}", last.stats);
    for (what, view, size, must_make) in steps {
        let got = picture(&rig, &mut core, &s, &scene, &view, look, size);
        if must_make {
            assert!(!got.reused, "{what}: a frame made");
        }
        if what != "a lap round" && size == PIC {
            assert!(got.rgba != last.rgba, "{what}: the fixture's change shows");
        }
        same(&got, &fresh(&rig, &s, &scene, &view, look, size), &format!("{what} against a fresh pass"));
        last = settle(&rig, &mut core, &s, &scene, &view, look, size, what);
        same(&last, &got, &format!("{what}: the kept frame"));
    }
    rig.no_errors();
}

/// **Forgetting the levels makes a frame, and a building eased in before stays whole.** After
/// `forget_fine_levels` the next frame is made, at a still camera draws what it drew before (and
/// what a fresh pass draws), and the pass keeps its frames again.
#[test]
fn forgetting_the_levels_makes_a_frame_that_draws_as_before() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut s = Setup::new(vec![block(&[[0.9, 0.3, 0.2]], 8), tall(2, 4, [0.8, 0.8, 0.7])], vec![
        free(1, 0, [10.0, G, 5.0]),
        building(2, 1, [14.0, G, 7.0]),
    ]);
    s.appear = 1.0;
    let view = perspective([12.0, G, 6.0], 18.0, PIC);
    let look = CoreLook::default();
    let mut core = rig.core();
    s.install(&rig, &mut core);
    // Eased in by clock 5.
    for c in [0.0, 0.5, 5.0] {
        s.clock = c;
        picture(&rig, &mut core, &s, &scene, &view, look, PIC);
    }
    let before = settle(&rig, &mut core, &s, &scene, &view, look, PIC, "before forgetting");
    core.forget_fine_levels();
    let after = picture(&rig, &mut core, &s, &scene, &view, look, PIC);
    assert!(!after.reused, "levels forgotten: a frame made");
    same(&after, &before, "after forgetting against before");
    let mut whole = s.clone();
    whole.appear = 0.0;
    same(&after, &fresh(&rig, &whole, &scene, &view, look, PIC), "after forgetting against a fresh pass (building whole)");
    settle(&rig, &mut core, &s, &scene, &view, look, PIC, "after forgetting");
    rig.no_errors();
}

/// **A building appearing in view makes every frame while it eases in, then frames are kept
/// again**, and the kept frame is the whole building a fresh pass draws. Appear time 1 s:
/// frames at 0.25, 0.5 and 0.75 s are each made and differ; past the ease the pass keeps its
/// frame within three pictures.
#[test]
fn a_building_easing_in_in_view_makes_each_frame_until_it_is_whole() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut s = Setup::new(vec![block(&[[0.9, 0.3, 0.2]], 8), tall(2, 4, [0.8, 0.8, 0.7])], vec![free(1, 0, [10.0, G, 5.0])]);
    s.appear = 1.0;
    s.level = Some(0);
    let view = perspective([12.0, G, 6.0], 18.0, PIC);
    let look = CoreLook::default();
    let mut core = rig.core();
    s.install(&rig, &mut core);
    settle(&rig, &mut core, &s, &scene, &view, look, PIC, "before the building");
    s.instances.push(building(2, 1, [14.0, G, 7.0]));
    picture(&rig, &mut core, &s, &scene, &view, look, PIC);
    let mut easing = Vec::new();
    for c in [0.25, 0.5, 0.75] {
        s.clock = c;
        let p = picture(&rig, &mut core, &s, &scene, &view, look, PIC);
        assert!(!p.reused, "clock {c}: the building is easing in: a frame made");
        easing.push(p.rgba);
    }
    assert!(easing[0] != easing[2], "the fixture's building shows its ease");
    s.clock = 2.0;
    let whole = settle(&rig, &mut core, &s, &scene, &view, look, PIC, "eased in");
    let mut at_once = s.clone();
    at_once.appear = 0.0;
    same(&whole, &fresh(&rig, &at_once, &scene, &view, look, PIC), "eased in against a fresh pass's whole building");
    rig.no_errors();
}

/// **A building out of view whose shadow falls in view casts its whole shadow once it has eased
/// in.** The sun is low along x; a 16-voxel tower stands 13+ voxels to the side of a straight-down
/// view (out of it on every lap) and its shadow reaches into it. It appears at clock 0 with a 1 s
/// ease; the clock moves to 0.5 s and 2 s with nothing else changed. The cast's dither share
/// follows the ease (`alpha * appear`), so the frames at 0.5 s and 2 s must be made, and at 2 s
/// the pass must cast as a fresh pass with the tower whole does. Rejects a pass that keeps
/// frames while an out-of-view caster eases (its frame counted nothing as fading).
#[test]
fn a_building_easing_in_out_of_view_casts_its_whole_shadow_once_eased() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    // Toward the sun: +x and up, low: a point h over the floor shades it 4h/3 toward -x.
    set_sun(&mut rig, [0.8, 0.6, 0.0]);
    let models = vec![tall(2, 16, [0.85, 0.85, 0.85]), block(&[[0.9, 0.3, 0.2]], 4)];
    // A filler in view keeps the pass drawing something; cover never casts.
    let filler = meadow(1, 1, [12.0, G, 14.0], true);
    let mut s = Setup::new(models, vec![filler]);
    s.appear = 1.0;
    s.level = Some(0);
    let view = CoreCamera::orthographic([13.0, G, 13.0], 0.0, PITCH_MAX, 6.0).view(PIC);
    let look = CoreLook::default();
    let tower = building(2, 0, [30.0, G, 12.0]);
    let mut whole = s.clone();
    whole.appear = 0.0;
    whole.instances.push(tower);
    let reference = fresh(&rig, &whole, &scene, &view, look, PIC);
    assert_eq!((reference.stats.instances, reference.stats.casters), (1, 1),
        "the fixture's tower is out of view and casts (the filler alone in view): {:?}", reference.stats);
    let bare = fresh(&rig, &s, &scene, &view, look, PIC);
    assert!(bare.rgba != reference.rgba, "the fixture's tower shadow shows in view");

    let mut core = rig.core();
    s.install(&rig, &mut core);
    settle(&rig, &mut core, &s, &scene, &view, look, PIC, "before the tower");
    s.instances.push(tower);
    picture(&rig, &mut core, &s, &scene, &view, look, PIC);
    picture(&rig, &mut core, &s, &scene, &view, look, PIC);
    let mut seen = Vec::new();
    for c in [0.5, 2.0] {
        s.clock = c;
        let p = picture(&rig, &mut core, &s, &scene, &view, look, PIC);
        seen.push((c, p.reused, p.stats.casters, differing(&p.rgba, &reference.rgba)));
    }
    let (_, kept_mid, _, _) = seen[0];
    let (_, _, casters_end, diff_end) = seen[1];
    assert!(!kept_mid && casters_end == 1 && diff_end == 0,
        "the out-of-view tower's ease (clock, frame kept, casters, pixels differing from the whole tower's fresh pass): {seen:?}");
    rig.no_errors();
}

/// **Under the temporal resolve and the mesh primary's screen tiles, a pass that keeps its
/// frames draws what a pass made afresh every picture draws**, picture for picture: the jitter
/// moves the view each picture while the centred view stays, and the render scale changes half
/// way. Pass A is one pass throughout; pass B is replaced by a fresh pass before every picture
/// (so it never keeps a frame). Their pictures must be equal; A must have kept frames (else the
/// comparison proves nothing). First, without the resolve, a kept frame on the mesh primary's
/// tiles draws as the made one did. (The screen-tile replay itself is not distinguished here:
/// with no vines in the scene, a kept frame that replays no tiles draws the same picture.)
#[test]
fn under_jitter_and_screen_tiles_a_kept_frame_draws_as_a_frame_made_afresh() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut s = Setup::new(vec![block(&[[0.9, 0.3, 0.2]], 8), block(&[[0.2, 0.8, 0.4], [0.9, 0.9, 0.2]], 6), tall(2, 4, [0.8, 0.8, 0.7])], vec![
        free(1, 0, [10.0, G, 5.0]),
        free(2, 1, [15.0, G, 9.0]),
        meadow(3, 1, [12.0, G, 3.0], false),
        building(4, 2, [18.0, G, 6.0]),
    ]);
    s.level = Some(0);
    let view = perspective([14.0, G, 7.0], 18.0, PIC);
    let one = CoreLook { primary: Primary::Mesh { samples: 1 }, ..CoreLook::default() };
    let mut core = rig.core();
    s.install(&rig, &mut core);
    let made = picture(&rig, &mut core, &s, &scene, &view, one, PIC);
    let kept = settle(&rig, &mut core, &s, &scene, &view, one, PIC, "mesh primary, one sample");
    assert!(made.stats.instances >= 3, "the fixture draws its instances: {:?}", made.stats);
    same(&kept, &made, "the kept frame on the screen tiles against the made one");
    same(&kept, &fresh(&rig, &s, &scene, &view, one, PIC), "the kept frame on the screen tiles against a fresh pass");

    let settings = super::temporal::SETTINGS;
    let mut a = rig.core();
    let mut b = rig.core();
    s.install(&rig, &mut a);
    let mut kept_frames = 0;
    for (i, ratio) in [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 1.0, 1.0, 1.0].into_iter().enumerate() {
        let look = CoreLook { temporal: Some(Settings { render_ratio: ratio, ..settings }), ..one };
        let pa = picture(&rig, &mut a, &s, &scene, &view, look, PIC);
        s.install(&rig, &mut b);
        let pb = picture(&rig, &mut b, &s, &scene, &view, look, PIC);
        assert!(!pb.reused);
        kept_frames += usize::from(pa.reused);
        same(&pa, &pb, &format!("picture {i} (render ratio {ratio}, A kept its frame: {})", pa.reused));
    }
    assert!(kept_frames >= 3, "pass A kept frames under the jitter ({kept_frames})");
    rig.no_errors();
}

/// **On a running world, with only the clocks moving, the pass keeps its frame and each
/// picture is a fresh pass's at the same clocks.** The fine and meadow clocks and the renderer's
/// frame clock move every picture (a world running, the camera still), nothing else does.
/// Rejects a clock baked into kept entries, and a pass that makes every frame afresh while the
/// world runs. (This fixture's swaying cover showed no wind motion in the core tests' world, so
/// the wind's own motion over a kept frame is not established here.)
#[test]
fn on_a_running_world_the_kept_frame_draws_as_a_fresh_pass_at_the_same_clocks() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    // Blades a quarter voxel thin and three voxels tall, each cell's bone byte its height over
    // the root (what the meadow's bend reads).
    let blades = (0..8).flat_map(|x| (0..8).flat_map(move |z| (0..12).map(move |y| ([2 * x, y, 2 * z], (y / 6) as u16, y as u8))));
    let grass = Model::build(
        &ModelSpec { name: "grass".into(), finest: 0.25, anchor: [0.0; 3], levels: 2, fill: Fill::Ball, rigged: false },
        Grid::from_cells(blades),
        vec![Colour { base: [0.3, 0.8, 0.3], emit: None }, Colour { base: [0.6, 0.9, 0.2], emit: None }],
    )
    .unwrap();
    // Close enough for the cover's relief and wind (a voxel some 20 pixels across).
    let mut s = Setup::new(vec![grass], (0..4).map(|i| meadow(10 + i, 0, [11.0 + 1.5 * i as f32, G, 5.0 + (i % 2) as f32], false)).collect());
    s.wind = Some(1.0);
    let view = perspective([13.0, G, 6.0], 5.0, PIC);
    let look = CoreLook::default();
    let mut core = rig.core();
    s.install(&rig, &mut core);
    let mut kept = 0;
    for i in 0..8u32 {
        s.clock = f64::from(i) * 0.4;
        rig.run_clock(i);
        let p = picture(&rig, &mut core, &s, &scene, &view, look, PIC);
        kept += usize::from(p.reused);
        same(&p, &fresh(&rig, &s, &scene, &view, look, PIC), &format!("picture {i} against a fresh pass"));
            }
    assert!(kept >= 4, "the pass kept frames while only the clocks ran ({kept} of 8)");
    rig.no_errors();
}
