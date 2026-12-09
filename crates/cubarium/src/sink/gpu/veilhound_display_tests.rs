//! VEILHOUND-DISPLAY: the app's side of a meeting's display: the fact the layer's view carries
//! ([`cubarium_voxel_fauna::FaunaView::displaying`]) reaching the fine animal, and the fine
//! animal at its display playing the Veilhound entry's display clip (and nothing for an entry
//! without one). The sim's own side (a hound at its meeting's display reads so on the view) is
//! `cubarium-voxel-fauna`'s `bonds_display_tests`.
use super::{FineAnimal, FineRigged, fine_animals, pose_fine_animals};
use cubarium_gpu::fine_pose::{Act, PoseDriver, PoseLook};
use crate::voxel::FineRig;
use cubarium_voxel_fauna::{Displays, FaunaView, Founder};

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;

/// Three real Veilhounds placed by the sim (not run) on a soil plain.
fn hounds() -> (cubarium_voxel_fauna::Fauna, Vec<u64>, crate::voxel::model::ModelLibrary) {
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
    for k in 0..3 {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: 6 + 20 * k, z: 8, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: 0.0 }), "fixture: Veilhound {k}");
        ids.push(fauna.view().ledger.births - 1);
    }
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    (fauna, ids, lib)
}

/// The view's display reaches the fine animal: with the view carrying the middle hound as
/// displaying (ids copied out, as the pose hand-off carries them), that one reads displaying and
/// the other two do not; with the layer's own view (no meeting in its memory) and with a view
/// carrying none, no one does.
#[test]
fn the_fine_animal_reads_the_views_display() {
    let (fauna, ids, lib) = hounds();
    let read = |view: FaunaView<'_>| -> Vec<bool> {
        let mut members: Vec<FineAnimal> = Vec::new();
        fine_animals(view, Some(&lib), &mut members);
        ids.iter().map(|id| members.iter().find(|m| m.id == *id).unwrap_or_else(|| panic!("fixture: Veilhound {id} is a fine animal")).displaying).collect()
    };
    let one = [ids[1]];
    assert_eq!(read(FaunaView { displays: Displays::Ids(&one), ..fauna.view() }), [false, true, false]);
    assert_eq!(read(fauna.view()), [false; 3], "no meeting in the hounds' memory");
    assert_eq!(read(FaunaView { displays: Displays::None, ..fauna.view() }), [false; 3]);
}

/// The Veilhound's entry (its real rig, `assets/fine-rigs/veilhound/young`) plays its display
/// for a still body at its meeting's display; a still body not at one does not display; a
/// body at its display that moves walks (moving outranks the display). The same entry without
/// a display clip (and so without the display's lead) never shows the display act.
#[test]
fn a_still_veilhound_at_its_display_plays_the_entrys_display_clip_and_an_entry_without_one_does_not() {
    let real = FineRig::veilhound();
    let dir = crate::manifest_dir().join("../..").join(&real.dir);
    let with = FineRig { dir, age_stages: Vec::new(), ..real };
    assert!(!with.display_clip.is_empty(), "fixture: the Veilhound's entry names a display clip");
    let without = FineRig {
        display_clip: String::new(),
        leads: with.leads.iter().filter(|l| l.state != with.display_clip).cloned().collect(),
        ..with.clone()
    };
    let run = |entry: &FineRig| -> [Act; 3] {
        let l = crate::voxel::fine::load_rig("chorister", entry, f64::from(UNIT)).unwrap_or_else(|e| panic!("{e:#}"));
        let mut rigged = vec![FineRigged {
            founder: l.founder,
            offset: l.offset,
            driver: PoseDriver::with_clips(&l.rig, UNIT, [None, None], &l.clips),
            tints: None,
            stages: Vec::new(),
            upright_intents: l.upright_intents.clone(),
            perched: None, body: None,
        }];
        let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
        let body = |id: u64, displaying: bool| FineAnimal { displaying, ..FineAnimal::plain(id, Founder::Chorister, false) };
        let animals = [body(1, true), body(2, false), body(3, true)];
        let quiet: Vec<FineAnimal> = animals.iter().map(|a| FineAnimal { displaying: false, ..*a }).collect();
        // Body 3 moves 4 voxels a second along x; the others stand.
        let seen = |f: usize| -> Vec<(u64, Founder, [f32; 2])> {
            animals.iter().map(|a| (a.id, a.founder, [a.id as f32 * 40.0 + if a.id == 3 { 4.0 * (f as f64 * FRAME) as f32 } else { 0.0 }, 5.0])).collect()
        };
        let species = [(Founder::Chorister, 0usize)];
        pose_fine_animals(&mut rigged, &species, &quiet, &seen(0), 0.0, &look, &mut Vec::new());
        for f in 1..120 {
            pose_fine_animals(&mut rigged, &species, &animals, &seen(f), f as f64 * FRAME, &look, &mut Vec::new());
        }
        [1, 2, 3].map(|id| rigged[0].driver.act(id).expect("posed").0)
    };
    let [shown, plain, moving] = run(&with);
    assert_eq!((shown, plain), (Act::Display, Act::Rest), "the Veilhound's entry: the still body at its display displays; the other rests");
    assert!(matches!(moving, Act::Walk | Act::Run), "a body at its display that moves walks or runs ({moving:?})");
    let acts = run(&without);
    assert!(!acts.contains(&Act::Display), "no display clip: no display act ({acts:?})");
}
