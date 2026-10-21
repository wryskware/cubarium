//! ECS-C-TESTS-3: independent tests for ASTRA-FIX-1 R2 and D1 beyond the implementer's
//! `colony_load_validation.rs` (`design/7_Research/astra-fauna-ecs-review-2026-10-20.md`):
//! - R2: an extension trailer must name each extension once, in name order; any name (not
//!   only the colony's) twice, or two names out of order, is refused; a sorted trailer with an
//!   unknown extension on either side of the colony's rides through load and save unchanged;
//! - D1: the save-directory loader (`saved::load`) returns an `Err` for bad colony bytes.
//!
//! Real colony state is made through the colony crate's API, and the trailer is split off a
//! real save (the core's envelope is `save_core_only`'s bytes), so no layout is mirrored here.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{SAVE_NAME, colonist};

use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::saved;

/// `organic` of wood, nothing else (a test's stock; the old probe's kilograms).
fn wood(organic: f64) -> cubarium_voxel_colony::Stock {
    cubarium_voxel_colony::Stock::bio(cubarium_voxel_colony::BioFood::Wood, cubarium_voxel_flora::Taken { organic, mineral: 0.0, energy: 0.0 })
}

fn flat_world() -> World {
    let (w, d) = (24, 8);
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 6,
        depth: d,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Three bodies, the middle one a colonist carrying 3 kg of stone.
fn with_colonist(world: &World) -> (Fauna, u64) {
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    for (k, founder) in [Founder::Blind, Founder::Browser, Founder::Blind].into_iter().enumerate() {
        assert!(fauna.apply(world, FaunaCommand::IntroduceFounder { x: 3 + 6 * k as i64, z: 4, founder, stores: StartingStores::FULL, heading_rad: 0.0 }));
    }
    let id = fauna.view().animals[1].id;
    cubarium_voxel_colony::make_colonist(&mut fauna, id).expect("a colonist");
    cubarium_voxel_colony::give_carry(&mut fauna, id, wood(3.0)).expect("its carry");
    (fauna, id)
}

/// The core's envelope and the extension trailer of a real save.
fn split(fauna: &Fauna) -> (Vec<u8>, Vec<(String, Vec<u8>)>) {
    let core = fauna.save_core_only();
    let full = fauna.save();
    assert!(full.starts_with(&core), "fixture: a save is the core's envelope, then the trailer");
    let trailer: Vec<(String, Vec<u8>)> = postcard::from_bytes(&full[core.len()..]).expect("fixture: the trailer reads");
    (core, trailer)
}

/// A fauna file: `core`, then a trailer of `exts` exactly as given.
fn file(core: &[u8], exts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let exts: Vec<(String, Vec<u8>)> = exts.iter().map(|(n, b)| (n.to_string(), b.clone())).collect();
    let mut out = core.to_vec();
    out.extend(postcard::to_stdvec(&exts).unwrap());
    out
}

/// **R2: a trailer names each extension once, in name order.** Two unknown extensions out
/// of name order are refused, and so is one unknown name twice (the check is not the
/// colony's alone); both through `Fauna::load` and the sim's loader. A sorted trailer with
/// unknown extensions sorting before and after the colony's loads, installs the colonist,
/// and saves back byte for byte (the writer puts the installed codec's bytes in name order
/// between the pending ones).
#[test]
fn a_trailer_out_of_name_order_or_naming_one_twice_is_refused_and_a_sorted_one_rides_through() {
    let world = flat_world();
    let (fauna, id) = with_colonist(&world);
    let (core, trailer) = split(&fauna);
    let colony = trailer.iter().find(|(n, _)| n == SAVE_NAME).expect("fixture: the save has the colony's extension").1.clone();
    for (case, exts) in [
        ("out of order", vec![("zz-b", vec![1u8]), ("aa-a", vec![2u8])]),
        ("an unknown name twice", vec![("zz-x", vec![1u8]), ("zz-x", vec![2u8])]),
        ("the colony after a later name", vec![("zz-b", vec![1u8]), (SAVE_NAME, colony.clone())]),
    ] {
        let bytes = file(&core, &exts);
        let e = Fauna::load(&bytes).err().unwrap_or_else(|| panic!("{case}: Fauna::load accepted it"));
        assert!(format!("{e:#}").contains("twice or out of order"), "{case}: {e:#}");
        assert!(saved::decode_fauna(&bytes).is_err(), "{case}: the sim's loader refuses it");
    }
    let sorted = file(&core, &[("aa-before", vec![9, 9]), (SAVE_NAME, colony), ("zz-after", vec![7])]);
    let loaded = saved::decode_fauna(&sorted).expect("a sorted trailer loads");
    assert!(colonist(&loaded, id).is_some(), "the colony's extension beside unknown ones installs");
    assert_eq!(loaded.save(), sorted, "and saves back byte for byte, in name order");
}

/// **D1 on the save-directory loader**: a save directory whose animal layer carries a
/// truncated colony payload is an `Err` from `saved::load`, naming the colony state, not a
/// panic; the same directory with the whole payload loads with its colonist.
#[test]
fn a_save_directory_with_a_truncated_colony_payload_is_an_err_from_saved_load() {
    let world = flat_world();
    let (fauna, id) = with_colonist(&world);
    let flora = Flora::new(FloraConfig::default());
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("colony-save-paths-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    saved::save(&dir, &world, &flora, &fauna, 0).expect("the save directory is written");
    let good = saved::load(&dir, &[]);
    let (core, trailer) = split(&fauna);
    let (name, bytes) = trailer.iter().find(|(n, _)| n == SAVE_NAME).expect("fixture: the colony's extension").clone();
    std::fs::write(dir.join("fauna.bin"), file(&core, &[(name.as_str(), bytes[..bytes.len() - 2].to_vec())])).unwrap();
    let bad = saved::load(&dir, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    let good = good.expect("the whole payload loads");
    assert!(colonist(&good.fauna, id).is_some(), "with its colonist");
    let why = bad.err().expect("the truncated payload is an Err");
    assert!(why.contains("colony"), "the reason names the colony state: {why}");
}
