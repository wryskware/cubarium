//! SAVE-103-TESTS (independent pass): the session store over fauna schema-103 saves (`SaveMeta::
//! loadable`, `store::list_saves`, and `store::load_save`).

use std::path::{Path, PathBuf};

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World, savefile, statecodec};
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{ArrivalMode, Command as FaunaCommand, Fauna, FaunaConfig, Founder, Founding, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig};
use serde_json::{Value, json};

use crate::store;

/// A scratch directory under the worktree's target (never `/tmp`), cleaned up on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/session-save103-indep")
            .join(format!("{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A tiny 8 × 8 × 4 world with soil on row 1, an empty plant layer, and an animal layer holding
/// one `Browser` body, `Browser` on the arrival roster, and explicit `Rimling` (count 6, group 3)
/// and `Skewgaze` (count 4) settings still `Off` on the saved roster.
fn tiny_layers() -> (World, Flora, Fauna) {
    let mut world = World::empty(VoxelConfig {
        width: 8,
        height: 8,
        depth: 4,
        voxel_m: 0.25,
        ..VoxelConfig::default()
    });
    for z in 0..4 {
        for x in 0..8 {
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let flora = Flora::new(FloraConfig::for_voxel_size(world.config().voxel_m));
    let mut cfg = FaunaConfig::default();
    cfg.founding.reference_land_m2 = 0.0;
    cfg.founding.arrival.mode = ArrivalMode::ByCapacity;
    cfg.founders[Founder::Rimling.index()].founding = Founding::Pods;
    cfg.founders[Founder::Rimling.index()].founding_per_world = false;
    cfg.founders[Founder::Rimling.index()].founding_count = 6;
    cfg.founders[Founder::Rimling.index()].arrival_group = 3;
    cfg.founders[Founder::Skewgaze.index()].founding = Founding::Bodies;
    cfg.founders[Founder::Skewgaze.index()].founding_per_world = false;
    cfg.founders[Founder::Skewgaze.index()].founding_count = 4;

    let mut fauna = Fauna::new(cfg);
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 3,
            z: 2,
            founder: Founder::Browser,
            stores: StartingStores::HUNGRY,
            heading_rad: 0.25,
        },
    ));
    let mut groups = [(ArrivalState::Off, 0usize); Founder::COUNT];
    let mut ceilings = [0usize; Founder::COUNT];
    groups[Founder::Browser.index()] = (ArrivalState::Pending, 2);
    ceilings[Founder::Browser.index()] = 6;
    cubarium_voxel_sim::arrival::open(&world, &flora, &mut fauna, groups, ceilings);
    (world, flora, fauna)
}

fn set_meta_fauna_schema(dir: &Path, schema: u32) {
    let path = dir.join(store::META_FILE);
    let mut meta: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    meta["schema"]["fauna"] = json!(schema);
    std::fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();
}

fn retag_fauna_file(dir: &Path, tick: u64, fauna: &Fauna, schema: u32) {
    let (_, fauna_file) = store::layer_files(dir, tick);
    let retagged = statecodec::retag(&fauna.save(), schema).expect("named fauna envelope");
    std::fs::write(fauna_file, savefile::compress(&retagged)).unwrap();
}

fn another_version_words(fauna_schema: u32) -> String {
    let world = cubarium_voxel::snapshot::SCHEMA;
    let flora = cubarium_voxel_flora::snapshot::SCHEMA;
    let current_fauna = cubarium_voxel_fauna::SCHEMA;
    format!(
        "made by another version of Cubarium (schemas world {world} flora {flora} fauna {fauna_schema}; this build \
         reads {world} {flora} {current_fauna}); it can't be loaded"
    )
}

/// `SaveMeta::loadable`, `store::list_saves`, and `store::load_save` accept fauna schemas 103 and
/// 104, refuse 102 and 105 as another version of the `fauna` layer, and on a 103 load put
/// `Rimling` and `Skewgaze` onto the arrival roster with their hand-worked groups and ceilings.
#[test]
fn save_meta_list_saves_and_load_save_accept_fauna_103_and_104_and_refuse_102_and_105() {
    let scratch = Scratch::new("meta-and-load");
    let (world, flora, fauna) = tiny_layers();

    for schema in [102u32, 103, 104, 105] {
        let dir = scratch.0.join(format!("f{schema}"));
        std::fs::create_dir_all(&dir).unwrap();
        store::save_whole(&dir, &world, &flora, &fauna).unwrap();
        if schema != 104 {
            set_meta_fauna_schema(&dir, schema);
            retag_fauna_file(&dir, world.tick(), &fauna, schema);
        }
        let meta = store::read_meta(&dir).unwrap();
        assert_eq!(meta.schema.fauna, schema);
        assert_eq!(meta.loadable(), matches!(schema, 103 | 104), "SaveMeta::loadable for fauna {schema}");
    }

    let listed = store::list_saves(&scratch.0);
    assert_eq!(listed.len(), 4);
    for slot in &listed {
        let schema: u32 = slot.name[1..].parse().unwrap();
        match schema {
            103 | 104 => {
                assert!(slot.loadable && slot.problem.is_none(), "fauna {schema} listed loadable: {slot:?}");
            }
            102 | 105 => {
                assert!(!slot.loadable, "fauna {schema} listed not loadable: {slot:?}");
                assert_eq!(
                    slot.problem.as_deref(),
                    Some(another_version_words(schema).as_str()),
                    "fauna {schema} problem message",
                );
            }
            _ => unreachable!(),
        }

        let loaded = store::load_save(&slot.path);
        match (schema, loaded) {
            (103, Ok(l)) => {
                assert_eq!(l.fauna.view().animals, fauna.view().animals);
                assert!(l.fauna.added_since_save().is_empty());
                let rim = *l.fauna.arrivals().of(Founder::Rimling);
                let sk = *l.fauna.arrivals().of(Founder::Skewgaze);
                assert_eq!((rim.state, rim.group, rim.ceiling), (ArrivalState::Pending, 3, 6));
                assert_eq!((sk.state, sk.group, sk.ceiling), (ArrivalState::Pending, 2, 4));
            }
            (104, Ok(l)) => {
                assert_eq!(l.fauna.view().animals, fauna.view().animals);
                assert_eq!(l.fauna.arrivals().of(Founder::Rimling).state, ArrivalState::Off);
                assert_eq!(l.fauna.arrivals().of(Founder::Skewgaze).state, ArrivalState::Off);
            }
            (102 | 105, Err(store::LoadError::OtherVersion { layer: "fauna", found, expected: 104 })) => {
                assert_eq!(found, schema);
            }
            (_, Err(e)) => panic!("fauna {schema} unexpected error: {e}"),
            (_, Ok(_)) => panic!("fauna {schema} should have been refused"),
        }
    }
}

/// `load_save` also checks the decompressed animal file's own schema tag: without `meta.json` a
/// fauna-103 file still loads, and a fauna-102 file (without `meta.json`, or behind a `meta.json`
/// claiming 103) is refused as `LoadError::OtherVersion { layer: "fauna", found: 102, .. }` rather
/// than misreported as `Damaged`.
#[test]
fn load_save_reads_fauna_103_and_refuses_fauna_102_from_the_layer_tag_itself() {
    let scratch = Scratch::new("layer-tag");
    let (world, flora, fauna) = tiny_layers();

    // No meta.json, fauna file at 103 -> loads and admits the added lineages.
    let no_meta_103 = scratch.0.join("no-meta-103");
    std::fs::create_dir_all(&no_meta_103).unwrap();
    store::save_whole(&no_meta_103, &world, &flora, &fauna).unwrap();
    std::fs::remove_file(no_meta_103.join(store::META_FILE)).unwrap();
    retag_fauna_file(&no_meta_103, world.tick(), &fauna, 103);
    let loaded = store::load_save(&no_meta_103).expect("fauna 103 loads without meta.json");
    assert_eq!(loaded.fauna.arrivals().of(Founder::Rimling).state, ArrivalState::Pending);
    assert_eq!(loaded.fauna.arrivals().of(Founder::Skewgaze).state, ArrivalState::Pending);

    // meta.json says 103, or meta.json is absent, while fauna file is 102 -> OtherVersion(102).
    for (name, keep_meta_103) in [("meta-103-bytes-102", true), ("no-meta-bytes-102", false)] {
        let dir = scratch.0.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        store::save_whole(&dir, &world, &flora, &fauna).unwrap();
        if keep_meta_103 {
            set_meta_fauna_schema(&dir, 103);
        } else {
            std::fs::remove_file(dir.join(store::META_FILE)).unwrap();
        }
        retag_fauna_file(&dir, world.tick(), &fauna, 102);
        match store::load_save(&dir) {
            Err(store::LoadError::OtherVersion { layer: "fauna", found: 102, expected: 104 }) => {}
            Err(e) => panic!("{name}: expected OtherVersion fauna 102, got {e:?}"),
            Ok(_) => panic!("{name}: fauna 102 bytes loaded"),
        }
    }
}
