//! VH-AGES, independent pass (Wrysk 2026-12-08, `design/veilhound.md` "Arrival"): a Veilhound
//! is drawn from the last of its rig's age stages it has reached, by its age since birth over
//! its whole lifespan since birth, so a founder that arrives old is drawn maned from its first
//! tick; an entry's stage shares out of order or out of 0..1 refuse it. Stage shares and sim
//! knobs are set here; nothing pins the shipped stages or a tuned default.
use super::{FineAnimal, FineRigged, fine_animals, pose_fine_animals};
use cubarium_gpu::fine_pose::{PoseClips, PoseDriver, PoseLook};
use cubarium_gpu::frig;
use cubarium_voxel_fauna::Founder;

const VH: Founder = Founder::Chorister;
const UNIT: f32 = 0.125;

fn rigged(stages: Vec<(usize, f64)>) -> Vec<FineRigged> {
    vec![FineRigged {
        founder: VH,
        offset: [0.0; 3],
        driver: PoseDriver::with_clips(&frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05), UNIT, [None, None], &PoseClips::default()),
        tints: None,
        stages,
        upright_intents: Vec::new(),
        perched: None, body: None,
    }]
}

/// The model each body draws (by id) under a rig with `stages`, one frame.
fn drawn(stages: Vec<(usize, f64)>, animals: &[FineAnimal]) -> std::collections::HashMap<u64, usize> {
    let seen: Vec<_> = animals.iter().map(|a| (a.id, a.founder, [a.id as f32 * 4.0, 5.0])).collect();
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
    let mut r = rigged(stages);
    pose_fine_animals(&mut r, &[(VH, 0)], animals, &seen, 0.0, &look, &mut Vec::new()).iter().map(|x| (x.0, x.1)).collect()
}

/// A layer of introduced Veilhound founders whose every lifespan is the median, five
/// independence ages, with the old share and old band given (the young band 1 to 1.5): an
/// arrival is `age / 5` independence ages through its whole life on its first tick.
fn founders(share: f64, old: (f64, f64), n: i64) -> (cubarium_voxel_fauna::Fauna, cubarium_voxel::World) {
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, LifeConfig, StartingStores};
    let width = 16 * n as u32 + 16;
    let c = Config { width, height: 24, depth: 16, voxel_m: 0.125, ..Config::default() };
    let mut world = World::empty(c);
    for x in 0..i64::from(width) {
        for z in 0..16 {
            for y in 0..=2 {
                world.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fc = FaunaConfig::default();
    fc.life = LifeConfig { lifespan_shape: 3.0, lifespan_draw_min: 1.0, lifespan_draw_max: 1.0, ..fc.life };
    let indep = 400.0;
    let ph = &mut fc.founders[VH.index()];
    ph.core.lifespan_median_s = 5.0 * indep;
    let mut pk = ph.pack.expect("the Veilhound has a pack table");
    (pk.independence_age_s, pk.founder_age_min, pk.founder_age_max) = (indep, 1.0, 1.5);
    (pk.founder_old_share, pk.founder_old_age_min, pk.founder_old_age_max) = (share, old.0, old.1);
    ph.pack = Some(pk);
    let mut fauna = Fauna::new(fc);
    for k in 0..n {
        assert!(
            fauna.apply(&world, FaunaCommand::IntroduceFounder { x: 8 + 16 * k, z: 8, founder: VH, stores: StartingStores::FULL, heading_rad: 0.0 }),
            "fixture: Veilhound {k}"
        );
    }
    (fauna, world)
}

/// **Requirement 4 from the sim to the stage.** Under stages from 0.35, 0.45 and 0.55 of the
/// whole lifespan (models 1, 2, 3): young founders (0.2 to 0.3 through their lives on
/// arrival) draw the young model; founders arriving 2.0 to 2.2, 2.3 to 2.7 and 3 to 4
/// independence ages old (0.40 to 0.44, 0.46 to 0.54, 0.6 to 0.8) draw the first, second and
/// last stage on their first tick. The same old bodies with their arrival age taken away
/// (drawn from their time here alone) draw the young model, so the stage comes from the age
/// since birth.
#[test]
fn a_founder_draws_the_stage_its_age_since_birth_has_reached_from_its_first_tick() {
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), 0.125).expect("the coarse models");
    let stages = vec![(1, 0.35), (2, 0.45), (3, 0.55)];
    for (share, old, want) in [(0.0, (3.0, 4.0), 0usize), (1.0, (2.0, 2.2), 1), (1.0, (2.3, 2.7), 2), (1.0, (3.0, 4.0), 3)] {
        let (fauna, _world) = founders(share, old, 3);
        let mut members = Vec::new();
        fine_animals(fauna.view(), Some(&lib), &mut members);
        assert_eq!(members.len(), 3, "fixture: every founder is drawn fine");
        let got = drawn(stages.clone(), &members);
        for m in &members {
            assert_eq!(got[&m.id], want, "share {share}, old band {old:?}: body {} at {:?} of its life", m.id, m.lived);
        }
        // Taken from its time here alone (no arrival age) the same body is young.
        let mut bodies = fauna.view().animals.to_vec();
        for b in &mut bodies {
            b.arrival_age_ticks = 0;
        }
        let view = cubarium_voxel_fauna::FaunaView { animals: &bodies, ..fauna.view() };
        fine_animals(view, Some(&lib), &mut members);
        let got = drawn(stages.clone(), &members);
        assert!(members.iter().all(|m| got[&m.id] == 0), "share {share}: with no arrival age every founder is young on its first tick: {got:?}");
    }
}

/// **Requirement 4, the stage list.** Of two stages from the same share the body draws the
/// later one (the last reached, not the first); a stage from 0 is drawn from birth; no
/// lifespan draws no stage.
#[test]
fn the_last_stage_reached_wins_among_equal_shares_and_a_stage_from_zero_is_drawn_from_birth() {
    let hound = |id: u64, lived: [u64; 2]| FineAnimal { lived, ..FineAnimal::plain(id, VH, false) };
    let animals = [hound(1, [0, 100]), hound(2, [49, 100]), hound(3, [50, 100]), hound(4, [80, 100]), hound(5, [80, 0])];
    let got = drawn(vec![(1, 0.0), (2, 0.5), (3, 0.5)], &animals);
    assert_eq!([got[&1], got[&2], got[&3], got[&4], got[&5]], [1, 1, 3, 3, 0], "{got:?}");
}

/// Removes its folder on drop, pass or fail.
struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// **Requirement 4, the entry.** A stage share below 0 or not a number refuses the entry,
/// naming its key; two stages from the same share are in order (not out of it) and both load.
#[test]
fn a_stage_share_below_zero_or_not_a_number_refuses_the_entry_and_equal_shares_load() {
    use crate::voxel::FineRig;
    use cubarium_voxel::registry::FineAgeStage;
    let root = Scratch(std::env::temp_dir().join(format!("vh-age-stages-indep-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let young = frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
    let fatter = frig::Rig { meshes: frig::bending_cylinder(0.08, 0.25, 0.06, 1.0, 12, 0.05).meshes, ..young.clone() };
    frig::write(&root.0.join("young"), &young).unwrap();
    frig::write(&root.0.join("maned"), &fatter).unwrap();
    let stage = |from: f64| FineAgeStage { dir: root.0.join("maned"), from };
    let entry = |stages: Vec<FineAgeStage>| FineRig { dir: root.0.join("young"), per_world: 8, levels: 4, age_stages: stages, ..FineRig::default() };
    for (what, stages) in [("a share below 0", vec![stage(-0.1)]), ("a share that is not a number", vec![stage(0.3), stage(f64::NAN)])] {
        let e = crate::voxel::fine::load_rig("chorister", &entry(stages), 0.125).err().map(|e| format!("{e:#}")).unwrap_or_else(|| panic!("{what}: the entry loaded"));
        assert!(e.contains("age_stages"), "{what}: {e}");
    }
    let l = crate::voxel::fine::load_rig("chorister", &entry(vec![stage(0.5), stage(0.5)]), 0.125).unwrap_or_else(|e| panic!("equal shares load: {e:#}"));
    assert_eq!(l.stages.iter().map(|s| s.1).collect::<Vec<_>>(), [0.5, 0.5]);
    assert!(l.stage_errors.is_empty(), "{:?}", l.stage_errors);
}
