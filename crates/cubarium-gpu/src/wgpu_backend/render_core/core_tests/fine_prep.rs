//! FINE-PREP: the fine pass's frame is the last one again while nothing it is made from
//! changes, and made afresh, as a fresh pass makes it, after any change.

use super::*;
use super::cover_put_indep::block;
use crate::figures::{FigureFrame, FigureInstance, FigureTile, PaletteEntry};
use crate::fine::{LodLook, Model};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// No fades: a change of level shows at once, so no frame is held back by one.
fn look() -> LodLook {
    LodLook { fade_s: 0.0, ..LodLook::default() }
}

fn view_at(x: f32) -> CoreView {
    CoreCamera::framing([x, 5.0, 6.0], 20.0, 25.0, 35.0, 20.0, PIC).view(PIC)
}

/// What a pass is given: its models, its instances, a forced level, and the figures drawn.
#[derive(Clone)]
struct State {
    models: Vec<Model>,
    instances: Vec<FineInstance>,
    level: Option<u8>,
    view: CoreView,
    figures: FigureFrame,
}

fn free(key: u64, model: usize, x: f32, z: f32) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Free { pos: [x, 5.0, z], heading: 0.0 } }
}

fn meadow(key: u64, model: usize, x: f32, z: f32) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Meadow { pos: [x, 4.0, z], layered: true, still: true } }
}

fn follower(key: u64, model: usize, id: u64) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Figure { id, pose: None, tint: 0 } }
}

fn body(id: u64, pos: [f32; 3], highlight: f32) -> FigureInstance {
    let tile = FigureTile {
        first: 0, count: 1, pos, axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        centre: [0.0, 0.5, 0.0], radius: 1.0, pose: [0.0; 4], palette: 0, bones: None,
    };
    FigureInstance { id, a: tile, b: None, weight_b: 0.0, alpha: 1.0, highlight }
}

/// The meadow instances' model: [`block`]'s cubes at the coarse cover band's half voxel, one
/// level. A layered level of a whole voxel or more is the far level (FAR-LOOKS), drawn only
/// with `cover_far_px` on, so `block`'s own levels would draw nothing as meadow.
fn tuft(rgb: &[[f32; 3]], n: i32) -> Model {
    use crate::fine::{Colour, Fill, Grid, ModelSpec};
    let spec = ModelSpec { name: "tuft".into(), finest: 0.5, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false };
    let cells = (0..n).map(|i| ([2 * (i % 4), 0, 2 * (i / 4)], (i % rgb.len() as i32) as u16, 0));
    Model::build(&spec, Grid::from_cells(cells), rgb.iter().map(|&base| Colour { base, emit: None }).collect()).unwrap()
}

fn figures(bodies: Vec<FigureInstance>) -> FigureFrame {
    FigureFrame { figures: bodies, palette: vec![PaletteEntry { base: [0.8, 0.3, 0.1], emit: None }], ..FigureFrame::default() }
}

impl State {
    fn new() -> State {
        let models = vec![
            block(&[[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]], 8),
            block(&[[0.0, 0.0, 1.0]], 6),
            tuft(&[[0.2, 0.8, 0.3], [0.6, 0.9, 0.2]], 6),
        ];
        let instances = vec![
            free(1, 0, 8.0, 5.0),
            free(2, 1, 13.0, 8.0),
            meadow(3, 2, 10.0, 3.0),
            meadow(4, 2, 16.0, 4.0),
            follower(5, 1, 70),
        ];
        State { models, instances, level: None, view: view_at(12.0), figures: figures(vec![body(70, [18.0, 5.0, 6.0], 0.0)]) }
    }

    /// Its picture from a pass made for it alone (its first frame).
    fn fresh(&self, rig: &mut Rig) -> Vec<u8> {
        rig.r.set_figures(self.figures.clone());
        let mut core = rig.core();
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: self.models.clone(), ..Default::default() })).unwrap();
        core.set_fine_instances(self.instances.clone(), look(), self.level);
        let pic = rig.shot(&mut core, &self.view, CoreLook::default()).rgba;
        assert_eq!(core.fine.as_ref().unwrap().frames, [1, 0], "a fresh pass makes its first frame");
        pic
    }
}

/// The frames a pass made and reused.
fn frames(core: &RenderCore) -> [u64; 2] {
    core.fine.as_ref().unwrap().frames
}

/// A pass shown the same thing twice (the presenter sets the same instances each picture)
/// draws its last frame again, uploading nothing, with the same picture, counts and picks;
/// that picture is the one a fresh pass draws.
#[test]
fn a_still_frame_of_an_unchanged_pass_is_the_last_frame_again() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let st = State::new();
    let want = st.fresh(&mut rig);
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: st.models.clone(), ..Default::default() })).unwrap();
    core.set_fine_instances(st.instances.clone(), look(), st.level);
    // The first frame meets every key; the second is made knowing them.
    let met = rig.shot(&mut core, &st.view, CoreLook::default()).rgba;
    assert_eq!(frames(&core), [1, 0]);
    let first = rig.shot(&mut core, &st.view, CoreLook::default()).rgba;
    assert_eq!(frames(&core), [2, 0], "a frame that met keys first is not kept");
    assert!(met == first);
    let [made, reused] = frames(&core);
    let stats = core.fine_stats().unwrap();
    let picks = core.fine.as_ref().unwrap().picks.clone();
    assert!(stats.instances >= 3, "the fixture draws its instances ({} drawn)", stats.instances);
    assert!(stats.upload_bytes > 0);
    for _ in 0..2 {
        core.set_fine_instances(st.instances.clone(), look(), st.level);
        let again = rig.shot(&mut core, &st.view, CoreLook::default()).rgba;
        assert!(again == first, "the same picture");
    }
    assert_eq!(frames(&core), [made, reused + 2], "both still frames were the first again");
    let f = core.fine.as_ref().unwrap();
    assert!(f.cpu.reused);
    assert_eq!(core.fine_stats().unwrap(), super::super::fine::FineStats { upload_bytes: 0, ..stats }, "the same counts, nothing uploaded");
    assert_eq!(core.fine.as_ref().unwrap().picks, picks);
    assert!(first == want, "a fresh pass's picture");
    rig.no_errors();
}

/// After each change (an instance moved, its model swapped, one born, one died, a level
/// forced, a model put in place, the followed figure moved or highlighted, the camera moved)
/// the pass makes a frame afresh, and it draws what a fresh pass given the same draws; the
/// still frames after it are that frame again (the first made again after a key is born).
#[test]
fn after_any_change_a_frame_is_made_and_draws_as_a_fresh_pass() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let mut st = State::new();
    rig.r.set_figures(st.figures.clone());
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene::default())).unwrap();
    core.set_fine_models_with_room(&rig.gpu, st.models.clone(), 1 << 16).unwrap();
    core.set_fine_instances(st.instances.clone(), look(), st.level);
    rig.shot(&mut core, &st.view, CoreLook::default());
    type Change = fn(&mut State);
    let changes: [(&str, Change); 8] = [
        ("moved", |s| s.instances[0] = free(1, 0, 9.0, 5.0)),
        ("model swapped", |s| s.instances[1].model = 0),
        ("born", |s| s.instances.push(free(9, 1, 15.0, 3.0))),
        ("died", |s| { s.instances.remove(2); }),
        ("level forced", |s| s.level = Some(1)),
        ("figure moved", |s| s.figures = figures(vec![body(70, [17.0, 5.0, 7.0], 0.0)])),
        ("figure highlighted", |s| s.figures = figures(vec![body(70, [17.0, 5.0, 7.0], 1.0)])),
        ("camera moved", |s| s.view = view_at(11.0)),
    ];
    for (what, change) in changes {
        let before = rig.shot(&mut core, &st.view, CoreLook::default()).rgba;
        change(&mut st);
        let [made, reused] = frames(&core);
        rig.r.set_figures(st.figures.clone());
        core.set_fine_instances(st.instances.clone(), look(), st.level);
        let got = rig.shot(&mut core, &st.view, CoreLook::default()).rgba;
        assert_eq!(frames(&core), [made + 1, reused], "{what}: a frame made");
        assert!(got != before, "{what}: the fixture's change shows");
        assert!(got == st.fresh(&mut rig), "{what}: a fresh pass's picture");
        for _ in 0..2 {
            rig.r.set_figures(st.figures.clone());
            core.set_fine_instances(st.instances.clone(), look(), st.level);
            let still = rig.shot(&mut core, &st.view, CoreLook::default()).rgba;
            assert!(still == got, "{what}: the still frames draw it again");
        }
        let born = u64::from(what == "born");
        assert_eq!(frames(&core), [made + 1 + born, reused + 2 - born], "{what}: the still frames after it are that frame again");
    }
    // A model put in place of one an instance draws.
    let [made, _] = frames(&core);
    let put = block(&[[1.0, 1.0, 1.0]], 3);
    assert!(core.put_fine_model(&rig.gpu, 0, put.clone()).unwrap());
    st.models[0] = put;
    let got = rig.shot(&mut core, &st.view, CoreLook::default()).rgba;
    assert_eq!(frames(&core)[0], made + 1, "put: a frame made");
    assert!(got == st.fresh(&mut rig), "put: a fresh pass's picture");
    rig.no_errors();
}

/// While a change of level fades, every frame is made (the fade moves with the clock); once
/// it has ended, the still frames are the last again.
#[test]
fn while_a_level_fades_each_frame_is_made() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let st = State::new();
    rig.r.set_figures(st.figures.clone());
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: st.models.clone(), ..Default::default() })).unwrap();
    // Every instance at its finest level, then asked for voxels far larger than its coarsest:
    // the free instances' change fades over a second.
    let fine = LodLook { target_px: 0.01, fade_s: 1.0, ..LodLook::default() };
    core.set_fine_clock(0.0);
    core.set_fine_instances(st.instances.clone(), fine, None);
    rig.shot(&mut core, &st.view, CoreLook::default());
    let far = st.view;
    core.set_fine_instances(st.instances.clone(), LodLook { target_px: 1000.0, ..fine }, None);
    rig.shot(&mut core, &far, CoreLook::default());
    assert!(core.fine_stats().unwrap().fading > 0, "the fixture starts a fade");
    let [made, reused] = frames(&core);
    for i in 1..=3 {
        core.set_fine_clock(0.2 * f64::from(i));
        rig.shot(&mut core, &far, CoreLook::default());
    }
    assert_eq!(frames(&core), [made + 3, reused], "every frame of the fade made");
    core.set_fine_clock(5.0);
    rig.shot(&mut core, &far, CoreLook::default());
    assert_eq!(core.fine_stats().unwrap().fading, 0, "the fade has ended");
    let [made, reused] = frames(&core);
    core.set_fine_clock(6.0);
    rig.shot(&mut core, &far, CoreLook::default());
    assert_eq!(frames(&core), [made, reused + 1], "after the fade the clock alone changes nothing");
    rig.no_errors();
}
