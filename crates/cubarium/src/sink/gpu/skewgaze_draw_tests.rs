//! RS-DRAW: the skewgaze in the app's fine pass: its lineage resolves to its rig (the owner's
//! accepted model, at its own size) with the landing and the perched mesh; a body is drawn fine
//! though the lineage has no coarse model; a landed body draws the perched mesh at its own bind
//! from touchdown, and the flying mesh again from the first frame of its take-off.
use super::{FineAnimal, FineRigged, fine_animals, pose_fine_animals};
use crate::voxel::{FineConfig, FineRig};
use cubarium_gpu::fine_pose::{PoseDriver, PoseLook};
use cubarium_voxel_fauna::Founder;

const UNIT: f64 = 0.125;
const FRAME: f64 = 1.0 / 60.0;

/// The shipped entry, its folders from the checkout.
fn entry() -> FineRig {
    let e = FineConfig::default().rig_entries().remove("skewgaze").expect("the skewgaze has a rig entry");
    let root = crate::manifest_dir().join("../..");
    FineRig { dir: root.join(&e.dir), perched_dir: root.join(&e.perched_dir), ..e }
}

fn loaded() -> crate::voxel::fine::LoadedRig {
    let config = FineConfig { enabled: true, rigs: std::collections::BTreeMap::from([("skewgaze".to_string(), entry())]), ..FineConfig::default() };
    let (name, l) = crate::voxel::fine::load_rigs(&config, UNIT).pop().expect("one entry");
    assert_eq!(name, "skewgaze");
    l.unwrap_or_else(|e| panic!("the skewgaze's rig loads: {e:#}"))
}

#[test]
fn the_skewgaze_resolves_to_its_rig_at_its_own_size_with_a_landing_and_a_perched_mesh() {
    let e = entry();
    assert!(e.dir.ends_with("assets/fine-rigs/skewgaze") && e.perched_dir.ends_with("assets/fine-rigs/skewgaze/perched"));
    let l = loaded();
    assert_eq!(l.founder, Founder::Skewgaze);
    // About 30 cm long, drawn at its own size.
    assert!((0.25..0.35).contains(&(l.rig.length_m * e.scale as f32)), "{} m", l.rig.length_m);
    let p = l.clips.perch.as_ref().expect("a landing");
    assert_eq!((p.land.as_str(), p.idle.as_ref().map(|i| i.0.as_str())), ("perch", Some("idle")));
    assert_eq!(l.clips.walk, "hover");
    assert!(l.perched_error.is_none(), "{:?}", l.perched_error);
    let perched = l.perched.as_ref().expect("the perched chain");
    assert_eq!(perched.fix.len(), l.rig.bones.len());
}

#[test]
fn a_skewgaze_is_a_fine_animal_though_its_lineage_has_no_coarse_model() {
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Pose, StartingStores};
    let c = Config { width: 64, height: 24, depth: 16, voxel_m: UNIT, ..Config::default() };
    let mut world = World::empty(c.clone());
    for x in 0..64 {
        for z in 0..16 {
            for y in 0..=2 {
                world.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    let pose = Pose { x: 4.0, z: 1.0, heading_rad: 0.0, y_m: 1.5 };
    assert!(fauna.apply(&world, FaunaCommand::IntroduceAloft { pose, founder: Founder::Skewgaze, stores: StartingStores::FULL }), "fixture: a skewgaze");
    let id = fauna.view().ledger.births - 1;
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), UNIT).unwrap();
    assert!(lib.animal(Founder::Skewgaze).is_none(), "fixture: the skewgaze has no coarse model");
    let mut members: Vec<FineAnimal> = Vec::new();
    fine_animals(fauna.view(), Some(&lib), &mut members);
    let m = members.iter().find(|m| m.id == id).expect("the skewgaze is a fine animal");
    assert_eq!(m.founder, Founder::Skewgaze);
}

#[test]
fn a_landed_skewgaze_draws_its_perched_mesh_from_touchdown_until_it_takes_off() {
    let l = loaded();
    let (flying, perched) = (0usize, 1usize);
    let fix = std::sync::Arc::new(l.perched.as_ref().unwrap().fix.clone());
    let land_s = l.clips.perch.as_ref().unwrap().land_s;
    let driver = PoseDriver::with_clips(&l.rig, UNIT as f32, [None, None], &l.clips);
    let mut rigged = vec![FineRigged { founder: Founder::Skewgaze, offset: l.offset, driver, tints: None, stages: Vec::new(), upright_intents: Vec::new(), perched: Some((perched, fix)), body: None }];
    let species = [(Founder::Skewgaze, flying)];
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.05, speed_smooth_s: 0.05 };
    let seen = [(9u64, Founder::Skewgaze, [10.0f32, 10.0])];
    let mut now = 0.0;
    let mut step = |air: bool, frames: usize| {
        let bird = FineAnimal { airborne: air, ..FineAnimal::plain(9, Founder::Skewgaze, false) };
        let mut out = Vec::new();
        for _ in 0..frames {
            let mut rows = Vec::new();
            let list = pose_fine_animals(&mut rigged, &species, &[bird], &seen, now, &look, &mut rows);
            now += FRAME;
            let (_, model, pose) = list[0];
            let (first, n) = pose.expect("posed");
            out.push((model, rows[first as usize..(first + n) as usize].to_vec()));
        }
        out
    };
    assert!(step(true, 30).iter().all(|(m, _)| *m == flying), "in the air: the flying mesh");
    let landing = step(false, (2.0 * land_s / FRAME) as usize + 10);
    let half = (0.5 * land_s / FRAME) as usize;
    assert_eq!(landing[half].0, flying, "halfway down: the flying mesh, folding");
    let (model, rows) = landing.last().unwrap();
    assert_eq!(*model, perched, "landed: the perched mesh");
    // Landed, the perched mesh stands at its own bind: its sculpt exactly.
    let worst = rows.iter().flat_map(|r| r.iter().zip(&cubarium_gpu::frig::IDENTITY).flat_map(|(a, i)| a.iter().zip(i).map(|(x, y)| (x - y).abs()))).fold(0.0f32, f32::max);
    assert!(worst < 1e-3, "the perched mesh's landed rows are {worst} from its bind");
    assert_eq!(step(true, 1)[0].0, flying, "taking off: the flying mesh from the first frame");
}

#[test]
fn rows_compose_in_order_and_invert() {
    use crate::voxel::fine::{compose_rows, invert_rows};
    // A quarter turn about y (x -> -z, z -> x), then a move by (1, 2, 3); and a stretch by 2 in x.
    let turn = [[0.0, 0.0, 1.0, 1.0], [0.0, 1.0, 0.0, 2.0], [-1.0, 0.0, 0.0, 3.0]];
    let stretch = [[2.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let apply = |m: &cubarium_gpu::frig::Rows, p: [f32; 3]| -> [f32; 3] { std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3]) };
    let p = [0.5, -1.0, 2.0];
    // Turn after stretch: the stretch first.
    assert_eq!(apply(&compose_rows(&turn, &stretch), p), apply(&turn, apply(&stretch, p)));
    for m in [turn, stretch, compose_rows(&turn, &stretch)] {
        let back = apply(&invert_rows(&m).expect("invertible"), apply(&m, p));
        assert!(back.iter().zip(p).all(|(a, b)| (a - b).abs() < 1e-5), "{back:?}");
    }
    assert!(invert_rows(&[[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]).is_none(), "a flat map has no inverse");
}
