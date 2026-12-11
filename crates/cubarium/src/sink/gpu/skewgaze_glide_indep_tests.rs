//! GLIDE-TESTS (independent pass): the skewgaze's glide (SKEWGAZE-GLIDE) through the app's
//! fine pass (`load_rigs` on `FineRig::skewgaze()` and the tracked rig folders,
//! `pose_fine_animals_at` with the drawn heights):
//! - cruising level it glides; coming down it glides; climbing it beats (`hover`);
//! - the heights given are what it reads its vertical speed from: the same slow descent with
//!   no heights beats;
//! - a gliding bird coming to rest still lands on its `perch` clip on the flying mesh and then
//!   draws the perched mesh.
//!
//! Speeds are set from the entry's own lines (a margin either side of each), never from their
//! tuned values: the lines are the art's to tune.
use std::collections::HashMap;
use std::path::PathBuf;

use super::{FineAnimal, FineRigged, pose_fine_animals, pose_fine_animals_at};
use crate::voxel::FineRig;
use crate::voxel::fine::LoadedRig;
use cubarium_gpu::fine_pose::{Act, PoseDriver, PoseLook};
use cubarium_voxel_fauna::Founder;

const UNIT: f64 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
/// This file's look (the app's is a tuned knob).
const LOOK: PoseLook = PoseLook { fade_s: 0.25, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
/// Frames after a change of speed before it is judged (the smoothing's settle).
const SETTLE: usize = 15;

const FLYING_MESH: usize = 0;
const PERCHED_MESH: usize = 1;

fn root() -> PathBuf {
    crate::manifest_dir().join("../..")
}

/// `FineRig::skewgaze()`, its folders under the checkout, loaded.
fn load() -> LoadedRig {
    let e = FineRig::skewgaze();
    let e = FineRig { dir: root().join(&e.dir), perched_dir: root().join(&e.perched_dir), ..e };
    let config = crate::voxel::FineConfig { enabled: true, rigs: std::collections::BTreeMap::from([("skewgaze".to_string(), e)]), ..crate::voxel::FineConfig::default() };
    let (_, l) = crate::voxel::fine::load_rigs(&config, UNIT).pop().expect("one entry");
    l.unwrap_or_else(|e| panic!("the skewgaze's rig loads: {e:#}"))
}

/// The speeds used (world voxels a second), from the entry's lines.
struct Paces {
    cruise: f32,
    slow: f32,
    sink: f32,
    climb: f32,
}

fn paces(l: &LoadedRig) -> Paces {
    let length = f64::from(l.rig.length_m) / UNIT;
    let c = &l.clips;
    Paces {
        cruise: (1.5 * c.glide_min_bl_s * length) as f32,
        slow: (0.3 * c.glide_min_bl_s * length) as f32,
        sink: (2.0 * c.glide_sink_m_s / UNIT) as f32,
        climb: (2.0 * c.glide_climb_m_s / UNIT) as f32,
    }
}

#[derive(Clone, Debug)]
struct Frame {
    model: usize,
    act: Act,
    clip: Option<String>,
}

/// Bird 9 posed frame by frame through the app's fine pass; its drawn place (x, height).
struct Bird {
    rigged: Vec<FineRigged>,
    now: f64,
    x: f32,
    y: f32,
}

impl Bird {
    fn new(l: &LoadedRig) -> Bird {
        let fix = std::sync::Arc::new(l.perched.as_ref().expect("the perched chain").fix.clone());
        let driver = PoseDriver::with_clips(&l.rig, UNIT as f32, [None, None], &l.clips);
        Bird { rigged: vec![FineRigged { founder: Founder::Skewgaze, offset: l.offset, driver, tints: None, stages: Vec::new(), upright_intents: Vec::new(), perched: Some((PERCHED_MESH, fix)), body: None }], now: 0.0, x: 12.0, y: 30.0 }
    }

    /// `n` frames in the air or not, at ground speed `vx` and vertical speed `vy` (up), its
    /// height passed or not.
    fn frames(&mut self, air: bool, vx: f32, vy: f32, heights: bool, n: usize) -> Vec<Frame> {
        let bird = FineAnimal { airborne: air, ..FineAnimal::plain(9, Founder::Skewgaze, false) };
        (0..n)
            .map(|_| {
                self.x += vx * FRAME as f32;
                self.y += vy * FRAME as f32;
                let mut rows = Vec::new();
                let seen = [(9, Founder::Skewgaze, [self.x, 12.0])];
                let species = [(Founder::Skewgaze, FLYING_MESH)];
                let list = if heights {
                    pose_fine_animals_at(&mut self.rigged, &species, &[bird], &seen, &HashMap::from([(9, self.y)]), self.now, &LOOK, &mut rows)
                } else {
                    pose_fine_animals(&mut self.rigged, &species, &[bird], &seen, self.now, &LOOK, &mut rows)
                };
                self.now += FRAME;
                let s = self.rigged[0].driver.showing(9).expect("shown");
                Frame { model: list[0].1, act: s.act, clip: s.clip.map(str::to_string) }
            })
            .collect()
    }
}

fn shown(frames: &[Frame]) -> Vec<(Act, Option<String>, usize)> {
    let mut out: Vec<(Act, Option<String>, usize)> = Vec::new();
    for f in frames {
        match out.last_mut() {
            Some((a, c, n)) if *a == f.act && *c == f.clip => *n += 1,
            _ => out.push((f.act, f.clip.clone(), 1)),
        }
    }
    out
}

fn all(frames: &[Frame], act: Act, clip: &str) -> bool {
    frames.iter().all(|f| f.act == act && f.clip.as_deref() == Some(clip) && f.model == FLYING_MESH)
}

/// The entry names the rig's `glide` clip; cruising level it glides, coming down slowly it
/// glides, and climbing at cruise it beats (`hover`), all on the flying mesh.
#[test]
fn a_skewgaze_cruising_or_coming_down_glides_and_climbing_beats() {
    let l = load();
    assert_eq!(l.clips.glide, "glide", "the skewgaze's entry names its glide clip");
    assert!(l.rig.clip("glide").is_some(), "the installed rig has the glide clip");
    let p = paces(&l);
    let mut b = Bird::new(&l);
    let cruise = b.frames(true, p.cruise, 0.0, true, 40);
    assert!(cruise[SETTLE..].iter().any(|f| f.act == Act::Glide && f.clip.as_deref() == Some("glide")), "cruising level it never glides: {:?}", shown(&cruise));
    let down = b.frames(true, p.slow, -p.sink, true, 60);
    assert!(all(&down[SETTLE..], Act::Glide, "glide"), "coming down it does not glide: {:?}", shown(&down));
    let up = b.frames(true, p.cruise, p.climb, true, 60);
    assert!(all(&up[SETTLE..], Act::Walk, "hover"), "climbing it does not beat: {:?}", shown(&up));
}

/// The heights the app passes are what the bird reads its descent from: a slow descent with
/// its heights glides; the same flight through the fine pass without heights beats throughout.
#[test]
fn the_drawn_heights_reach_the_driver() {
    let l = load();
    let p = paces(&l);
    let with = Bird::new(&l).frames(true, p.slow, -p.sink, true, 60);
    assert!(all(&with[SETTLE..], Act::Glide, "glide"), "with heights: {:?}", shown(&with));
    let without = Bird::new(&l).frames(true, p.slow, -p.sink, false, 60);
    assert!(all(&without, Act::Walk, "hover"), "without heights: {:?}", shown(&without));
}

/// A bird gliding down that comes to rest lands as a flapping one does: frame for frame the
/// same acts, clips and meshes as a bird that beat level at the same ground speed (both walk
/// on the ground until their drawn speed has settled, as any moving body does), then `perch`
/// on the flying mesh while it lands, then the folded perched mesh once landed.
#[test]
fn a_gliding_skewgaze_lands_on_its_perch_clip_and_holds_folded_as_a_flapping_one_does() {
    let l = load();
    let p = paces(&l);
    let land_s = l.clips.perch.as_ref().expect("a landing").land_s;
    let n = (land_s / FRAME) as usize + 60;
    let mut glider = Bird::new(&l);
    let down = glider.frames(true, p.slow, -p.sink, true, 60);
    assert_eq!(down.last().unwrap().act, Act::Glide, "fixture: gliding down: {:?}", shown(&down));
    let landed = glider.frames(false, 0.0, 0.0, true, n);
    let mut flapper = Bird::new(&l);
    let level = flapper.frames(true, p.slow, 0.0, true, 60);
    assert_eq!(level.last().unwrap().act, Act::Walk, "fixture: beating level: {:?}", shown(&level));
    let flapped = flapper.frames(false, 0.0, 0.0, true, n);
    let key = |f: &Frame| (f.act, f.clip.clone(), f.model);
    assert_eq!(landed.iter().map(key).collect::<Vec<_>>(), flapped.iter().map(key).collect::<Vec<_>>(), "landing from a glide: {:?}\nfrom a beat: {:?}", shown(&landed), shown(&flapped));
    assert!(landed.iter().any(|f| f.act == Act::Rest && f.clip.as_deref() == Some("perch") && f.model == FLYING_MESH), "it never plays its landing: {:?}", shown(&landed));
    assert!(landed[n - 20..].iter().all(|f| f.model == PERCHED_MESH), "landed from a glide, not the perched mesh: {:?}", landed.iter().map(|f| f.model).collect::<Vec<_>>());
}
