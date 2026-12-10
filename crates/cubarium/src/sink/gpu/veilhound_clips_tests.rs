//! VEILHOUND-CLIPS: the app's side of the howl and the display: the call a Veilhound made at
//! its current decision sample reaching the fine animal, and a rig's `howl_calls` (and
//! VEILHOUND-DISPLAY: its display clip, for a body at a meeting's display) choosing the
//! driver's act. Synthetic rigs and hand-set bodies; the sim
//! is not run.
use super::{FineAnimal, FineRigged, fine_animals, pose_fine_animals};
use cubarium_gpu::fine_pose::{Act, PoseClips, PoseDriver, PoseLook};
use cubarium_gpu::frig::{self, Rig};
use cubarium_voxel_fauna::Founder;

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;

/// The bending cylinder with `howl` and `threat` loops (its walk's frames, turned).
fn rig() -> Rig {
    let mut r = frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
    for (name, by) in [("howl", 0.4f32), ("threat", -0.7)] {
        let mut c = r.clip("walk").unwrap().clone();
        c.name = name.into();
        c.speed_mps = None;
        for f in 0..c.frames {
            c.matrices[2 * f + 1] = frig::turn_about_z(by, [0.25, 0.06, 0.0]);
        }
        r.clips.push(c);
    }
    r
}

/// Real Veilhounds placed by the sim (not run), their intent records set by hand: one whose
/// current sample (this tick) made the regroup howl reads `regroup_howl`; one whose sample made
/// the hunt cue reads `hunt_cue`; one whose howl was at a sample a controller period and more
/// ago reads none (that sample is over); one that called nothing reads none.
#[test]
fn the_fine_animal_reads_the_call_of_its_current_sample_only() {
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, StartingStores};
    let c = Config { width: 64, height: 24, depth: 16, voxel_m: 0.125, ..Config::default() };
    let mut world = World::empty(c.clone());
    for x in 0..64 {
        for z in 0..16 {
            for y in 0..=2 {
                world.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut ids = Vec::new();
    for k in 0..4 {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: 6 + 14 * k, z: 8, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: 0.0 }), "fixture: Veilhound {k}");
        ids.push(fauna.view().ledger.births - 1);
    }
    let kinds = cubarium_voxel_fauna::calls::kinds_of(Founder::Chorister);
    let kind = |name: &str| kinds.iter().position(|k| *k == name).expect("the Veilhound's call kinds") as u8 + 1;
    let period = (FaunaConfig::default().manifest(Founder::Chorister).controller_period_s / cubarium_voxel::DT).round() as u64;
    let now = 10_000u64;
    let view = cubarium_voxel_fauna::FaunaView { tick: now, ..fauna.view() };
    let mut bodies = view.animals.to_vec();
    for (k, (call, sampled)) in [(kind("regroup_howl"), now), (kind("hunt_cue"), now - 1), (kind("regroup_howl"), now - period), (0, now)].into_iter().enumerate() {
        let b = bodies.iter_mut().find(|a| a.id == ids[k]).expect("placed");
        b.intent.executed.call = call;
        b.intent.sample_tick = sampled;
    }
    let view = cubarium_voxel_fauna::FaunaView { animals: &bodies, ..view };
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    let mut members: Vec<FineAnimal> = Vec::new();
    fine_animals(view, Some(&lib), &mut members);
    let call = |k: usize| members.iter().find(|m| m.id == ids[k]).unwrap_or_else(|| panic!("fixture: Veilhound {k} is a fine animal")).call;
    assert_eq!((call(0), call(1), call(2), call(3)), ("regroup_howl", "hunt_cue", "", ""));
}

/// A rig whose entry reads `regroup_howl` as calling and names a display clip: a still body
/// that calls howls (one whose call is the hunt cue does not); a body at a meeting's display
/// (VEILHOUND-DISPLAY: [`FineAnimal::displaying`]) displays; the same bodies under a rig with no
/// call list and no display clip rest.
#[test]
fn a_rigs_entry_chooses_who_howls_and_who_displays() {
    let clips = |lists: bool| PoseClips {
        howl: "howl".into(),
        display: if lists { "threat".into() } else { String::new() },
        howl_when: if lists { vec!["regroup_howl".into()] } else { Vec::new() },
        ..PoseClips::default()
    };
    let make = |lists: bool| FineRigged {
        founder: Founder::Chorister,
        offset: [0.0; 3],
        driver: PoseDriver::with_clips(&rig(), UNIT, [None, None], &clips(lists)),
        tints: None,
        stages: Vec::new(),
        upright_intents: Vec::new(),
        perched: None, body: None,
    };
    let (mut listed, mut empty) = (vec![make(true)], vec![make(false)]);
    let species = [(Founder::Chorister, 0usize)];
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
    let hound = |id: u64, displaying: bool, call: &'static str| FineAnimal { displaying, call, ..FineAnimal::plain(id, Founder::Chorister, false) };
    let animals = [hound(1, false, "regroup_howl"), hound(2, false, "hunt_cue"), hound(3, true, ""), hound(4, false, "")];
    let seen: Vec<_> = animals.iter().map(|a| (a.id, a.founder, [a.id as f32 * 4.0, 5.0])).collect();
    // Two frames: rest first, then the signals (a call is a body entering the calling set).
    let quiet: Vec<FineAnimal> = animals.iter().map(|a| FineAnimal { displaying: false, call: "", ..*a }).collect();
    for r in [&mut listed, &mut empty] {
        pose_fine_animals(r, &species, &quiet, &seen, 0.0, &look, &mut Vec::new());
        for f in 1..10 {
            pose_fine_animals(r, &species, &animals, &seen, f as f64 * FRAME, &look, &mut Vec::new());
        }
    }
    let act = |r: &[FineRigged], id: u64| r[0].driver.act(id).unwrap().0;
    assert_eq!([1, 2, 3, 4].map(|id| act(&listed, id)), [Act::Howl, Act::Rest, Act::Display, Act::Rest]);
    assert_eq!([1, 2, 3, 4].map(|id| act(&empty, id)), [Act::Rest; 4]);
}
