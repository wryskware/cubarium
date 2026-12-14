//! COVER-GUARD: **a guarded static list's cover bricks draw, with any camera inside its guard,
//! the picture that camera's exact list draws.** The static list is made aside (a test link
//! that runs each job at once) for a list camera with a guard; the next picture installs it and
//! draws it with a camera moved to the guard's edge (the eye along each axis, the view turned
//! in yaw and in pitch). Each such picture is compared byte for byte with a picture of the same
//! camera from a pass that makes every picture's own exact list (today's synchronous path).
//!
//! The layered bricks blend their levels by how many pixels a voxel spans at each blade's root,
//! so anything of the list camera's that reaches that blend shows as blades a sample off: the
//! bricks stand from near to far so their roots span every band's blend.
//!
//! A child of `core_tests`, GPU only; skips without an adapter as every test here does.
#![forbid(unsafe_code)]

use std::any::Any;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::wgpu_backend::render_core::fine::aside::{
    AsideMeter, FineLink, LinkFault, ModelPuts, StaticAnswer, StaticStep, StaticTask, StepAsk,
};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// The pictures' size: larger than the rig's, so the bricks' edges cover many samples.
const SIZE: (u32, u32) = (192, 128);

/// A layered cover patch (eighth-voxel cells, four levels): a voxel square of blade columns of
/// heights from one to six cells (each cell's bone byte its tier above the root), two colours.
fn patch(name: &str, seed: i32, colours: [[f32; 3]; 2]) -> Model {
    let cells = (0..8).flat_map(move |x| (0..8).flat_map(move |z| {
        let h = 1 + (x * 3 + z * 5 + seed).rem_euclid(6);
        (0..h).map(move |y| ([x, y, z], ((x + z) % 2) as u16, y as u8))
    }));
    Model::build(
        &ModelSpec { name: name.into(), finest: 0.125, anchor: [0.0; 3], levels: 4, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        colours.iter().map(|&base| Colour { base, emit: None }).collect(),
    )
    .unwrap()
}

fn models() -> Vec<Model> {
    vec![
        patch("velvet", 0, [[0.55, 0.35, 0.85], [0.42, 0.28, 0.75]]),
        patch("moss", 2, [[0.30, 0.62, 0.25], [0.22, 0.50, 0.30]]),
    ]
}

/// Cover bricks on the floor, one a voxel, over most of the world: from the cameras' feet to
/// past the focus. Still and windy ones alternate (the wind is the pass's clock's, the same in
/// both passes).
fn instances() -> Vec<FineInstance> {
    let mut out = Vec::new();
    for x in 6..34u32 {
        for z in 2..22u32 {
            let key = 5000 + u64::from(x * 100 + z);
            let model = ((x + 2 * z) % 2) as usize;
            out.push(FineInstance { key, model, place: FinePlace::Meadow { pos: [x as f32, 2.0, z as f32], layered: true, still: (x + z) % 3 != 0 } });
        }
    }
    out
}

fn look() -> LodLook {
    LodLook { fade_s: 0.0, ..LodLook::default() }
}

/// The list's camera: low over the bricks, so their roots run from about 25 pixels a voxel
/// near the bottom of the picture to under 3 at the top.
fn list_camera() -> CoreCamera {
    CoreCamera::perspective([20.0, 2.0, 12.0], 25.0, 28.0, 40.0, 13.0)
}

/// `c` with its eye moved by `by` (the view's direction kept).
fn moved(c: &CoreCamera, by: [f32; 3]) -> CoreCamera {
    CoreCamera { focus: [0, 1, 2].map(|k| c.focus[k] + by[k]), ..*c }
}

/// `c` turned by `yaw` and `pitch` degrees about its eye.
fn turned(c: &CoreCamera, yaw: f32, pitch: f32) -> CoreCamera {
    let (f, _, _) = c.basis();
    let eye = [0, 1, 2].map(|k| c.focus[k] - f[k] * c.zoom);
    let t = CoreCamera { yaw_deg: c.yaw_deg + yaw, pitch_deg: c.pitch_deg + pitch, ..*c };
    let (f2, _, _) = t.basis();
    CoreCamera { focus: [0, 1, 2].map(|k| eye[k] + f2[k] * t.zoom), ..t }
}

/// Cameras at the guard's edge round `list` (a share of the guard below one, for rounding): the
/// eye moved along the view's right, up and forward both ways, and the view turned in yaw and
/// in pitch both ways.
fn edge_cameras(list: &CoreCamera, eye: f32, turn_deg: f32) -> Vec<(String, CoreCamera)> {
    let share = 0.98;
    let (f, r, u) = list.basis();
    let mut out = Vec::new();
    for (name, axis) in [("right", r), ("up", u), ("forward", f)] {
        for sign in [1.0f32, -1.0] {
            let by = axis.map(|v| v * sign * share * eye);
            out.push((format!("eye {name} {sign:+}"), moved(list, by)));
        }
    }
    for sign in [1.0f32, -1.0] {
        out.push((format!("yaw {sign:+}"), turned(list, sign * share * turn_deg, 0.0)));
        out.push((format!("pitch {sign:+}"), turned(list, 0.0, sign * share * turn_deg)));
    }
    // Both at once, at half the guard each.
    let half = turned(&moved(list, [r[0] * 0.49 * eye, r[1] * 0.49 * eye, r[2] * 0.49 * eye]), 0.49 * turn_deg, 0.0);
    out.push(("eye right, yaw, half each".into(), half));
    out
}

/// The owner's step: the cover bricks, the same every list.
struct Bricks(Vec<FineInstance>);

impl StaticStep for Bricks {
    fn step(&mut self, _: &StepAsk, _: &mut ModelPuts<'_>) -> Vec<FineInstance> {
        self.0.clone()
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

/// What the test and its link share: the guard each list is asked with, and the answer made.
#[derive(Default)]
struct Shared {
    guard: (f32, f32),
    answer: Option<StaticAnswer>,
}

/// A lister that makes each job as it is posted (on the picture thread): the next picture
/// installs the list made for the picture before.
struct Link {
    step: Bricks,
    shared: Arc<Mutex<Shared>>,
}

impl FineLink for Link {
    fn post(&mut self, task: StaticTask) -> Result<(), StaticTask> {
        let answer = task.run(&mut self.step);
        self.shared.lock().unwrap().answer = Some(answer);
        Ok(())
    }
    fn take_back(&mut self) -> Option<StaticTask> {
        None
    }
    fn receive(&mut self, epoch: u64, _: Duration) -> Result<Option<StaticAnswer>, LinkFault> {
        Ok(self.shared.lock().unwrap().answer.take().filter(|a| a.epoch() == epoch))
    }
    fn out(&self) -> bool {
        self.shared.lock().unwrap().answer.is_some()
    }
    fn step_now(&mut self, ask: &StepAsk, puts: &mut ModelPuts<'_>) -> Option<Vec<FineInstance>> {
        Some(self.step.step(ask, puts))
    }
    fn guard(&mut self, _: &CoreView, _: (u32, u32)) -> (f32, f32) {
        self.shared.lock().unwrap().guard
    }
    fn changed_stands(&mut self, _: u64) -> Option<Arc<[u32]>> {
        None
    }
}

fn picture(rig: &Rig, core: &mut RenderCore, view: &CoreView) -> Vec<u8> {
    core.render(&rig.gpu, &rig.r, view, CoreLook::four_samples(), SIZE).expect("core frame").0
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p != q).count()
}

/// **The law for cover bricks**: at the 3070 run's guards (4 voxels and 4 degrees, 2 and 2), a
/// list made for the list camera with the guard, drawn with each camera at the guard's edge
/// (and the list made for that camera drawn with the list camera), is that camera's exact
/// list's picture to the byte. Not vacuous: each such picture drew a guarded list made for
/// another camera (the meter), the list was not capped, and the bricks fill much of it.
#[test]
fn a_guarded_cover_list_drawn_with_cameras_across_its_guard_draws_their_exact_pictures() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let all = instances();
    let list = list_camera();
    let list_view = list.view(SIZE);

    // Today's synchronous path: every picture its own exact list.
    let mut sync = rig.core();
    sync.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models(), ..Default::default() })).unwrap();
    sync.set_fine_instances(all.clone(), look(), None);
    let _ = picture(&rig, &mut sync, &list_view);
    let at_list = picture(&rig, &mut sync, &list_view);
    let mut empty = rig.core();
    empty.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models(), ..Default::default() })).unwrap();
    let bare = picture(&rig, &mut empty, &list_view);
    let covered = differing(&at_list, &bare);
    assert!(covered * 4 > (SIZE.0 * SIZE.1) as usize, "fixture: the bricks cover a quarter of the picture ({covered} pixels)");

    let mut bad = Vec::new();
    let mut checked = 0;
    for (eye, turn_deg) in [(4.0f32, 4.0f32), (2.0, 2.0)] {
        let shared = Arc::new(Mutex::new(Shared { guard: (eye, turn_deg.to_radians()), answer: None }));
        let mut aside = rig.core();
        aside.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models(), ..Default::default() })).unwrap();
        aside.set_fine_link(&rig.gpu, Some(Box::new(Link { step: Bricks(all.clone()), shared: shared.clone() })));
        aside.set_fine_instances(all.clone(), look(), None);
        let first = picture(&rig, &mut aside, &list_view);
        assert!(aside.fine_aside_meter().is_some_and(|m| m.sync), "fixture: the first picture made its own list");
        assert_eq!(differing(&first, &at_list), 0, "guard {eye} voxels {turn_deg} degrees: the list camera's own exact list is the synchronous picture");
        // What the guard costs here: the guarded list's entries and faces against the exact one's.
        let _ = picture(&rig, &mut aside, &list_view);
        let (g, e) = (aside.fine_stats().unwrap_or_default(), sync.fine_stats().unwrap_or_default());
        eprintln!("cover guard {eye} voxels {turn_deg} degrees: entries {} (exact {}), faces {} (exact {}), faces before the direction cull {} (exact {})",
            g.entries, e.entries, g.faces, e.faces, g.faces_whole, e.faces_whole);
        for (name, cam) in edge_cameras(&list, eye, turn_deg) {
            let view = cam.view(SIZE);
            let want = picture(&rig, &mut sync, &view);
            // The list camera's picture first: it posts the list for the list camera.
            let _ = picture(&rig, &mut aside, &list_view);
            let got = picture(&rig, &mut aside, &view);
            let meter: AsideMeter = aside.fine_aside_meter().expect("the aside meter");
            let guarded = (meter.guard[0] - eye).abs() < 1e-4 && (meter.guard[1] - turn_deg).abs() < 1e-3;
            assert!(!meter.sync && guarded, "{name}: the picture drew the list camera's guarded list: {meter:?}");
            let n = differing(&got, &want);
            if n != 0 {
                bad.push(format!("guard {eye} voxels {turn_deg} degrees, {name}: {n} pixels differ"));
            }
            // And the other way: the list made for this camera, drawn with the list camera.
            let back = picture(&rig, &mut aside, &list_view);
            let meter = aside.fine_aside_meter().expect("the aside meter");
            assert!(!meter.sync, "{name}: back at the list camera, the guarded list fits: {meter:?}");
            let n = differing(&back, &at_list);
            if n != 0 {
                bad.push(format!("guard {eye} voxels {turn_deg} degrees, {name}'s list at the list camera: {n} pixels differ"));
            }
            checked += 2;
        }
        rig.no_errors();
    }
    assert!(bad.is_empty(), "{} of {checked} pictures drawn from a guarded list differ from the exact list's:\n{}", bad.len(), bad.join("\n"));
}
