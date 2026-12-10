//! RS-DRAW-TESTS (independent pass): the skewgaze drawn with its rig (RS-DRAW "Deliver" 3),
//! checked against the requirement through the app's own fine-pass functions
//! (`load_rigs`, `fine_animals`, `pose_fine_animals`) on the tracked rig folders:
//! - it is a fine animal at every size (it has no coarse model), while a lineage with a coarse
//!   model still draws fine only at its largest size;
//! - in the air it beats its wings (`hover`, moving); landing plays `perch` on the flying mesh
//!   and swaps to the folded perched mesh at touchdown; landed it holds `idle` on that mesh;
//! - a take-off in the middle of a landing stays on the flying mesh, plays the landing back
//!   and never jumps: no frame moves a bone row by more than one step of the landing clip
//!   (bound derived from the rig's own clip, below);
//! - a perched rig whose bones are not the flying rig's, or that is not bound in the landed
//!   pose, is refused at load (the bird is still drawn, from its flying rig);
//! - every other shipped rig keeps its landing as it was (none of its own; the bellwing's
//!   from its setting) and has no perched chain.
use std::path::PathBuf;

use super::{FineAnimal, FineRigged, fine_animals, pose_fine_animals};
use crate::voxel::fine::LoadedRig;
use crate::voxel::{FineConfig, FineRig};
use cubarium_gpu::fine_pose::{PoseDriver, PoseLook};
use cubarium_gpu::frig::Rows;
use cubarium_voxel_fauna::Founder;

const UNIT: f64 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
/// This file's cross-fade (the app's is a tuned knob).
const LOOK: PoseLook = PoseLook { fade_s: 0.25, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
/// A cross-fade over within one frame: what is drawn is the clips' own path, so a take-off's
/// motion is the landing's, frame by frame, and nothing a fade smooths can hide a jump.
const SNAP: PoseLook = PoseLook { fade_s: 0.5 * FRAME, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };

fn root() -> PathBuf {
    crate::manifest_dir().join("../..")
}

/// The shipped entry, its folders under the checkout.
fn entry() -> FineRig {
    let e = FineConfig::default().rig_entries().remove("skewgaze").expect("the skewgaze has a rig entry");
    FineRig { dir: root().join(&e.dir), perched_dir: root().join(&e.perched_dir), ..e }
}

fn load(name: &str, e: FineRig) -> LoadedRig {
    let config = FineConfig { enabled: true, rigs: std::collections::BTreeMap::from([(name.to_string(), e)]), ..FineConfig::default() };
    let (got, l) = crate::voxel::fine::load_rigs(&config, UNIT).pop().expect("one entry");
    assert_eq!(got, name);
    l.unwrap_or_else(|e| panic!("{name}'s rig loads: {e:#}"))
}

/// A folder of this test's own beside the test binary (never the system temp).
fn scratch(name: &str) -> PathBuf {
    let exe = std::env::current_exe().expect("the test binary");
    let d = exe.parent().expect("its folder").join("rs-draw-indep-scratch").join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn gap(a: &[Rows], b: &[Rows]) -> f32 {
    a.iter().zip(b).flat_map(|(x, y)| (0..3).flat_map(move |r| (0..4).map(move |c| (x[r][c] - y[r][c]).abs()))).fold(0.0, f32::max)
}

/// Every frame's rows of `clip` in `l`'s rig, at the world voxel.
fn frames(l: &LoadedRig, clip: &str) -> Vec<Vec<Rows>> {
    let c = l.rig.clip(clip).unwrap_or_else(|| panic!("the rig has {clip}"));
    (0..c.frames).map(|f| c.rows_at(f as f64 / f64::from(c.fps), l.rig.bones.len(), UNIT as f32)).collect()
}

/// One bird (id 9) posed frame by frame through the app's fine pass: model 0 the flying mesh,
/// model 1 the perched one.
struct Bird {
    rigged: Vec<FineRigged>,
    now: f64,
    look: PoseLook,
}

const FLYING_MESH: usize = 0;
const PERCHED_MESH: usize = 1;

impl Bird {
    fn new(l: &LoadedRig, look: PoseLook) -> Bird {
        let fix = std::sync::Arc::new(l.perched.as_ref().expect("the perched chain").fix.clone());
        let driver = PoseDriver::with_clips(&l.rig, UNIT as f32, [None, None], &l.clips);
        Bird { rigged: vec![FineRigged { founder: Founder::Skewgaze, offset: l.offset, driver, tints: None, stages: Vec::new(), upright_intents: Vec::new(), perched: Some((PERCHED_MESH, fix)), body: None }], now: 0.0, look }
    }

    /// `n` frames in the air or not: each frame's (model, rows, clip shown, lead).
    fn frames(&mut self, air: bool, n: usize) -> Vec<(usize, Vec<Rows>, Option<String>, Option<f64>)> {
        let bird = FineAnimal { airborne: air, ..FineAnimal::plain(9, Founder::Skewgaze, false) };
        (0..n)
            .map(|_| {
                let mut rows = Vec::new();
                let list = pose_fine_animals(&mut self.rigged, &[(Founder::Skewgaze, FLYING_MESH)], &[bird], &[(9, Founder::Skewgaze, [12.0, 12.0])], self.now, &self.look, &mut rows);
                self.now += FRAME;
                let (_, model, pose) = list[0];
                let (first, n) = pose.expect("posed");
                let s = self.rigged[0].driver.showing(9).expect("shown");
                (model, rows[first as usize..(first + n) as usize].to_vec(), s.clip.map(str::to_string), s.lead)
            })
            .collect()
    }
}

#[test]
fn a_skewgaze_of_any_size_is_a_fine_animal_and_a_coarse_lineage_keeps_its_size_rule() {
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Pose, StartingStores};
    let mut world = World::empty(Config { width: 48, height: 24, depth: 16, voxel_m: UNIT, ..Config::default() });
    for x in 0..48 {
        for z in 0..16 {
            for y in 0..=2 {
                world.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    let pose = Pose { x: 3.0, z: 1.0, heading_rad: 0.0, y_m: 1.5 };
    assert!(fauna.apply(&world, FaunaCommand::IntroduceAloft { pose, founder: Founder::Skewgaze, stores: StartingStores::FULL }), "fixture: a skewgaze");
    let bird = fauna.view().ledger.births - 1;
    assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: 30, z: 8, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }), "fixture: a frondgrazer");
    let grazer = fauna.view().ledger.births - 1;
    let lib = crate::voxel::model::ModelLibrary::load(&root().join("assets/voxel-models"), UNIT).expect("the coarse models");
    assert!(lib.animal(Founder::Skewgaze).is_none() && lib.animal(Founder::Browser).is_some(), "fixture: no coarse skewgaze, a coarse frondgrazer");
    let body = |fauna: &Fauna, id: u64| fauna.view().animals.iter().find(|a| a.id == id).expect("the body").body;
    let (bird_adult, grazer_adult) = (body(&fauna, bird), body(&fauna, grazer));
    let fine = |fauna: &Fauna| {
        let mut out = Vec::new();
        fine_animals(fauna.view(), Some(&lib), &mut out);
        out.iter().map(|m| m.id).collect::<Vec<u64>>()
    };
    assert!(fine(&fauna).contains(&grazer), "fixture: a full-grown frondgrazer is drawn fine");
    for share in [1.0, 0.4, 0.1, 0.02] {
        fauna.body_mut(bird).body = share * bird_adult;
        assert!(fine(&fauna).contains(&bird), "a skewgaze at {share} of its body is not a fine animal");
    }
    fauna.body_mut(grazer).body = 0.02 * grazer_adult;
    assert!(!fine(&fauna).contains(&grazer), "a small frondgrazer (a coarse lineage) is drawn fine: its size rule changed");
}

/// Aloft it plays `hover` and its wings move; on touchdown it plays `perch` (lead under one)
/// on the flying mesh; landed it draws the perched mesh, from `idle` (or the landing's held
/// end), still for the whole time it stays down.
#[test]
fn the_skewgaze_beats_its_wings_aloft_lands_on_its_perch_clip_and_holds_folded() {
    let l = load("skewgaze", entry());
    let land_s = l.clips.perch.as_ref().expect("a landing").land_s;
    let mut b = Bird::new(&l, LOOK);
    let air = b.frames(true, 30);
    assert!(air.iter().all(|f| f.0 == FLYING_MESH && f.2.as_deref() == Some("hover")), "aloft: the flying mesh beating its wings");
    let moved = air.windows(2).map(|w| gap(&w[0].1, &w[1].1)).fold(0.0, f32::max);
    assert!(moved > 1e-3, "aloft the pose never moves: the wings do not beat");
    let down = b.frames(false, (land_s / FRAME) as usize + 40);
    let half = (0.5 * land_s / FRAME) as usize;
    assert_eq!((down[half].0, down[half].2.as_deref()), (FLYING_MESH, Some("perch")), "halfway down");
    assert!(down[half].3.is_some_and(|x| x > 0.0 && x < 1.0), "halfway down the landing is under way: {:?}", down[half].3);
    let landed = &down[down.len() - 20..];
    for (model, rows, clip, _) in landed {
        assert_eq!(*model, PERCHED_MESH, "landed: the folded perched mesh");
        assert!(matches!(clip.as_deref(), Some("idle") | Some("perch")), "landed it shows {clip:?}");
        assert!(gap(rows, &landed[0].1) < 1e-4, "landed and still, the perched pose moves");
    }
}

/// The largest change of any bone row between neighbouring frames of the landing clip: one
/// clip step (the landing plays its 25 frames at 60 fps over its own 0.4 s, a frame a drawn
/// frame; 1.05 of it allows for the drawn frames not falling on the clip's).
fn perch_step(perch: &[Vec<Rows>]) -> f32 {
    1.05 * perch.windows(2).map(|w| gap(&w[0], &w[1])).fold(0.0, f32::max) + 1e-4
}

/// Down for half the landing, then up again (the requirement: take-off is the landing played
/// backward, and smooth). While the landing clip is shown, before and after the take-off, no
/// frame moves a bone row by more than one clip step; the take-off retraces the landing (its
/// j-th frame within one clip step of the landing's frame j before the cut); the flying mesh
/// is drawn throughout: the bird never touched down.
#[test]
fn a_take_off_halfway_through_a_landing_is_smooth_and_stays_on_the_flying_mesh() {
    let l = load("skewgaze", entry());
    let land_s = l.clips.perch.as_ref().expect("a landing").land_s;
    let perch = frames(&l, "perch");
    let bound = perch_step(&perch);
    let mut b = Bird::new(&l, SNAP);
    let air = b.frames(true, 40);
    let cut = (0.5 * land_s / FRAME) as usize;
    let down = b.frames(false, cut);
    let up = b.frames(true, 60);
    // The cut-short landing really moved: a snap back to its start would show.
    let moved = gap(&down[cut - 1].1, &perch[0]);
    assert!(moved > 3.0 * bound, "fixture: half a landing moved the pose {moved} from its start (one step {bound})");
    assert!(air.iter().chain(&down).chain(&up).all(|f| f.0 == FLYING_MESH), "a bird that never touched down drew its perched mesh");
    // Every frame showing the landing clip, from the second of the landing on, and the
    // frame into and out of the take-off.
    let shown: Vec<&(usize, Vec<Rows>, Option<String>, Option<f64>)> = down[1..].iter().chain(up.iter().take_while(|f| f.2.as_deref() == Some("perch"))).collect();
    assert!(shown.len() > cut, "the take-off plays the landing back: {} frames of it after the cut", shown.len() + 1 - cut);
    for (i, w) in shown.windows(2).enumerate() {
        let g = gap(&w[0].1, &w[1].1);
        assert!(g <= bound, "landing frame {} -> {}: a bone row moved {g}, more than one clip step ({bound})", i + 1, i + 2);
    }
    // (Landing frame 0, the touchdown's first, is the fade in from the wing beat, not yet on
    // the clip's path: the retrace is checked back to frame 1.)
    for j in 1..(cut - 1).min(up.len()) {
        if up[j - 1].2.as_deref() != Some("perch") {
            break;
        }
        let g = gap(&up[j - 1].1, &down[cut - 1 - j].1);
        assert!(g <= bound, "take-off frame {j} is {g} from the landing's frame {} (one step {bound})", cut - 1 - j);
    }
}

/// Fully landed then off again: the frame it takes off draws the flying mesh within one clip
/// step of the landed pose (the landing clip's end), the pose the perched mesh stood for.
#[test]
fn a_take_off_from_the_perch_starts_from_the_landed_pose() {
    let l = load("skewgaze", entry());
    let land_s = l.clips.perch.as_ref().expect("a landing").land_s;
    let perch = frames(&l, "perch");
    let bound = perch_step(&perch);
    let mut b = Bird::new(&l, SNAP);
    b.frames(true, 20);
    let down = b.frames(false, (land_s / FRAME) as usize + 30);
    assert_eq!(down.last().unwrap().0, PERCHED_MESH, "fixture: landed");
    let up = b.frames(true, 1);
    assert_eq!(up[0].0, FLYING_MESH, "taking off: the flying mesh");
    let g = gap(&up[0].1, perch.last().unwrap());
    assert!(g <= bound, "the take-off's first pose is {g} from the landed pose (one step {bound})");
}

/// The tracked perched rig with one change, written to this test's own folder, then loaded as
/// the entry's perched chain: the bird still loads (drawn from its flying rig) and the chain
/// is refused, with its reason given. The unchanged copy, written the same way, is accepted.
#[test]
fn a_perched_rig_with_other_bones_or_not_bound_landed_is_refused_at_load() {
    let e = entry();
    let perched = cubarium_gpu::frig::read(&e.perched_dir).expect("the tracked perched rig");
    let with = |name: &str, rig: &cubarium_gpu::frig::Rig| {
        let dir = scratch(name);
        cubarium_gpu::frig::write(&dir, rig).expect("written");
        let l = load("skewgaze", FineRig { perched_dir: dir.clone(), ..entry() });
        let _ = std::fs::remove_dir_all(&dir);
        l
    };
    let same = with("same", &perched);
    assert!(same.perched.is_some() && same.perched_error.is_none(), "fixture: the unchanged copy is accepted: {:?}", same.perched_error);

    let mut renamed = perched.clone();
    renamed.bones[3].name.push_str("-other");
    let l = with("renamed", &renamed);
    assert!(l.perched.is_none() && l.perched_error.is_some(), "a perched rig with a bone the flying rig lacks was accepted");
    assert_eq!(l.founder, Founder::Skewgaze, "the bird itself still loads");

    // The same names, one bone hung from another parent.
    let mut moved = perched.clone();
    let k = (1..moved.bones.len()).find(|&k| moved.bones[k].parent > 0).expect("a bone below the root's children");
    moved.bones[k].parent = 0;
    let l = with("reparented", &moved);
    assert!(l.perched.is_none() && l.perched_error.is_some(), "a perched rig with a bone on another parent was accepted");

    let mut unbound = perched.clone();
    let n = unbound.bones.len();
    let land = e.land_clip.clone();
    let c = unbound.clips.iter_mut().find(|c| c.name == land).expect("the perched rig's landing clip");
    let last = (c.frames - 1) * n;
    c.matrices[last][13] += 0.02; // the root ends 2 cm above its bind: not bound landed
    let l = with("unbound", &unbound);
    assert!(l.perched.is_none() && l.perched_error.is_some(), "a perched rig not bound in the landed pose was accepted");
}

/// Every other shipped rig: no landing or perched chain of its own, its loaded landing as
/// before (none, or for the bellwing its setting's), no perched chain.
#[test]
fn other_rigs_keep_their_landings_and_have_no_perched_mesh() {
    let config = FineConfig { enabled: true, ..FineConfig::default() };
    let entries = config.rig_entries();
    assert!(entries.len() >= 3, "other rigs to check: {:?}", entries.keys().collect::<Vec<_>>());
    let rooted = FineConfig {
        rigs: entries.iter().filter(|(k, _)| k.as_str() != "skewgaze").map(|(k, e)| (k.clone(), FineRig { dir: root().join(&e.dir), age_stages: e.age_stages.iter().map(|s| cubarium_voxel::registry::FineAgeStage { dir: root().join(&s.dir), from: s.from }).collect(), bodies: e.bodies.iter().map(|d| root().join(d)).collect(), ..e.clone() })).collect(),
        ..config.clone()
    };
    for (name, l) in crate::voxel::fine::load_rigs(&rooted, UNIT) {
        let e = &entries[&name];
        assert!(e.land_clip.is_empty() && e.perched_dir.as_os_str().is_empty(), "{name} names a landing or perched rig of its own");
        let l = l.unwrap_or_else(|err| panic!("{name} loads: {err:#}"));
        assert!(l.perched.is_none() && l.perched_error.is_none(), "{name} has a perched chain");
        let want = if l.founder == Founder::Bellwing { crate::voxel::fine::bellwing_perch(&config) } else { None };
        assert_eq!(l.clips.perch, want, "{name}'s landing changed");
    }
}
