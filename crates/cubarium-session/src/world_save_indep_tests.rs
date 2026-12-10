//! WORLD-SAVE-TESTS: the session's store over the world's named save (schema 30) and today's
//! positional saves (schema 29). Independent of the implementer's tests: expectations come from
//! Wrysk's save rule (every save that loaded before still loads; a save holds one consistent
//! state; damage is not a version) and from the save list's words before WORLD-SAVE
//! (`git show 8f844aa39^:crates/cubarium-session/src/store.rs`, `other_version`).

use std::path::{Path, PathBuf};

use cubarium_voxel::{World, savefile, snapshot};
use cubarium_voxel_sim::{Sim, SimConfig};
use serde_json::{Value, json};

use crate::session::prepare_new;
use crate::{WorldSpec, store};

/// A scratch directory of the test's own, removed when it drops (even on a failure).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("cubarium-world-save-indep-{tag}-{}", std::process::id()));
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

/// The session tests' tiny founding (32 × 24 × 4 at 0.25 m, the lake gate open, a short
/// opening shower), written as a config file.
fn tiny_spec(dir: &Path, seed: u64) -> WorldSpec {
    tiny_spec_with(dir, seed, "")
}

/// [`tiny_spec`] with `climate` added to its `[world.climate]` table.
fn tiny_spec_with(dir: &Path, seed: u64, climate: &str) -> WorldSpec {
    let path = dir.join("tiny.toml");
    std::fs::write(
        &path,
        format!(
            "threads = 1\n\
             [world]\nwidth = 32\nheight = 24\ndepth = 4\nvoxel_m = 0.25\n\
             [world.landform]\npreset = \"default\"\n\
             [world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n\
             [world.climate]\nopening_min_s = 1.0\n{climate}\
             [world.founding]\nwater_preroll = \"simulate\"\n"
        ),
    )
    .unwrap();
    WorldSpec { config: Some(path), seed: Some(seed), ..WorldSpec::default() }
}

/// The chained live tick on the calling thread: deterministic for the layers it is given.
fn serial() -> SimConfig {
    SimConfig { threads: 1, overlap: false, water_every: 1 }
}

fn set_meta_world_schema(dir: &Path, schema: u32) {
    let path = dir.join(store::META_FILE);
    let mut meta: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    meta["schema"]["world"] = json!(schema);
    std::fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();
}

/// `dir`'s world file, as the schema-29 writer would have written it (compressed, as the store
/// writes every layer), with the metadata saying so: a save made before WORLD-SAVE.
fn make_schema_29(dir: &Path, world: &World) {
    let file = dir.join(format!("world-{}.voxel", world.tick()));
    assert!(file.is_file(), "the store wrote {}", file.display());
    std::fs::write(&file, savefile::compress(&snapshot::v29::encode_for_tests(world))).unwrap();
    assert_eq!(snapshot::schema_tag(&std::fs::read(&file).unwrap()), Some(29), "the world file is schema 29");
    set_meta_world_schema(dir, 29);
}

fn layer_bytes(dir: &Path, tick: u64) -> (Vec<u8>, Vec<u8>) {
    let (flora, fauna) = store::layer_files(dir, tick);
    (std::fs::read(flora).unwrap(), std::fs::read(fauna).unwrap())
}

/// **A live world saved at schema 29 survives the format, through the store.** A founded tiny
/// world (plants and animals, water and weather under way), stepped on, saved whole; its world
/// file replaced by the schema-29 bytes of the same world. The save list calls it loadable;
/// `load_save` and `resume` give back the same world; the plants and animals load beside it.
/// Stepped on from that load, the coupled layers stay what they are when stepped on from the
/// same save written at schema 30: the same world, and the same plant and animal layers byte
/// for byte.
#[test]
fn a_founded_stepped_save_written_at_schema_29_loads_and_steps_on_as_today() {
    let scratch = Scratch::new("live29");
    // Schema 29 predates the rain's spell machine (RAIN-SPELLS) and cannot hold its state: a
    // world saved at 29 is one without it, so this one runs with spells off.
    let spec = tiny_spec_with(&scratch.0, 7, "spells = false\n");
    let prepared = prepare_new(&spec.sim_params().unwrap(), &spec).expect("a tiny world founds");
    let mut sim = Sim::ambient(prepared.world, prepared.flora, prepared.fauna, serial());
    for _ in 0..120 {
        sim.step();
    }
    let pops = |f: &cubarium_voxel_flora::Flora, a: &cubarium_voxel_fauna::Fauna| {
        serde_json::to_value(cubarium_observatory::query::populations(f, a)).unwrap()
    };
    let animals_alive: u64 = pops(sim.flora(), sim.fauna())["animals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["alive"].as_u64().unwrap())
        .sum();
    assert!(animals_alive > 0, "the founded world has animals");
    assert!(sim.world().view().total_water_m3() > 0.0, "the founded world has water");

    let today = scratch.0.join("today");
    let old = scratch.0.join("old");
    for dir in [&today, &old] {
        std::fs::create_dir_all(dir).unwrap();
        store::save_whole(dir, sim.world(), sim.flora(), sim.fauna()).unwrap();
    }
    make_schema_29(&old, sim.world());

    let listed = store::list_saves(&scratch.0);
    let slot = listed.iter().find(|s| s.name == "old").expect("the schema-29 save is listed");
    assert!(slot.loadable && slot.problem.is_none(), "a schema-29 save is listed loadable: {slot:?}");

    let a = store::load_save(&today).unwrap_or_else(|e| panic!("today's save loads: {e}"));
    let b = store::load_save(&old).unwrap_or_else(|e| panic!("a schema-29 save loads: {e}"));
    assert!(b.world == *sim.world(), "the schema-29 save loads as the world that was saved");
    assert!(a.world == b.world);
    assert_eq!(pops(&b.flora, &b.fauna), pops(sim.flora(), sim.fauna()), "the plants and animals load beside it");
    let resumed = store::resume(&old).unwrap().expect("the display resumes it");
    assert!(resumed.0 == *sim.world(), "`resume` gives the same world");

    const ON: usize = 60;
    let mut sa = Sim::ambient(a.world, a.flora, a.fauna, serial());
    let mut sb = Sim::ambient(b.world, b.flora, b.fauna, serial());
    for _ in 0..ON {
        sa.step();
        sb.step();
    }
    assert!(sa.world().tick() > sim.world().tick());
    assert!(sb.world() == sa.world(), "{ON} ticks on, the world from schema 29 is the world from schema 30");
    let (ea, eb) = (scratch.0.join("a-on"), scratch.0.join("b-on"));
    for (dir, s) in [(&ea, &sa), (&eb, &sb)] {
        std::fs::create_dir_all(dir).unwrap();
        store::save_whole(dir, s.world(), s.flora(), s.fauna()).unwrap();
    }
    let tick = sa.world().tick();
    assert!(layer_bytes(&ea, tick) == layer_bytes(&eb, tick), "{ON} ticks on, the plant and animal layers are the same bytes");
}

/// The words the save list shows for a save of another version, exactly as before
/// WORLD-SAVE (`other_version`): hand-written here from that format, not called.
fn another_version_words(world: u32) -> String {
    let flora = cubarium_voxel_flora::snapshot::SCHEMA;
    let fauna = cubarium_voxel_fauna::SCHEMA;
    format!(
        "made by another version of Cubarium (schemas world {world} flora {flora} fauna {fauna}; this build \
         reads 30 {flora} {fauna}); it can't be loaded"
    )
}

/// **The save list**: a save whose world is schema 29 or 30 is loadable; one of 28 (before the
/// converter) or 31 (a newer build) is listed, not loadable, with the words the player saw
/// before; and the loader refuses those two as another version of the world layer.
#[test]
fn the_save_list_reads_schemas_29_and_30_and_refuses_older_and_newer_in_the_same_words() {
    let scratch = Scratch::new("list");
    let world = World::empty(cubarium_voxel::Config { width: 8, height: 8, depth: 4, ..Default::default() });
    let flora = cubarium_voxel_flora::Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(world.config().voxel_m));
    let fauna = cubarium_voxel_fauna::Fauna::new(Default::default());
    for schema in [28, 29, 30, 31] {
        let dir = scratch.0.join(format!("s{schema}"));
        std::fs::create_dir_all(&dir).unwrap();
        store::save_whole(&dir, &world, &flora, &fauna).unwrap();
        if schema == 29 {
            make_schema_29(&dir, &world);
        } else {
            set_meta_world_schema(&dir, schema);
        }
    }
    let listed = store::list_saves(&scratch.0);
    assert_eq!(listed.len(), 4);
    for slot in &listed {
        let schema: u32 = slot.name[1..].parse().unwrap();
        match schema {
            29 | 30 => assert!(slot.loadable && slot.problem.is_none(), "schema {schema}: {slot:?}"),
            _ => {
                assert!(!slot.loadable, "schema {schema} is not loadable");
                assert_eq!(slot.problem.as_deref(), Some(another_version_words(schema).as_str()), "schema {schema}'s words");
            }
        }
        let loaded = store::load_save(&slot.path);
        match (schema, loaded) {
            (29 | 30, Ok(l)) => assert!(l.world == world, "schema {schema} loads the world"),
            (28 | 31, Err(store::LoadError::OtherVersion { layer: "world", found, expected: 30 })) => {
                assert_eq!(found, schema);
            }
            (_, Err(e)) => panic!("schema {schema}: {e}"),
            (_, Ok(_)) => panic!("schema {schema} loaded"),
        }
    }
}

/// **A damaged world file in a whole save is damage to the loader, never another version**: a
/// compressed world file cut short, a MessagePack document that is not a world, and an empty
/// file, each in a save whose metadata says schema 30.
#[test]
fn a_damaged_world_file_loads_as_damaged_never_as_another_version() {
    let scratch = Scratch::new("damaged");
    let world = World::empty(cubarium_voxel::Config { width: 8, height: 8, depth: 4, ..Default::default() });
    let flora = cubarium_voxel_flora::Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(world.config().voxel_m));
    let fauna = cubarium_voxel_fauna::Fauna::new(Default::default());
    let packed = savefile::compress(&world.save());
    let not_a_world = cubarium_voxel::statecodec::encode(&json!({ "kind": "flora", "stands": 3 }));
    let cases: [(&str, Vec<u8>); 3] = [
        ("a compressed world file cut short", packed[..packed.len() / 2].to_vec()),
        ("a MessagePack document that is not a world", not_a_world),
        ("an empty world file", Vec::new()),
    ];
    let mut wrong = Vec::new();
    for (i, (what, bytes)) in cases.into_iter().enumerate() {
        let dir = scratch.0.join(format!("d{i}"));
        std::fs::create_dir_all(&dir).unwrap();
        store::save_whole(&dir, &world, &flora, &fauna).unwrap();
        std::fs::write(dir.join(format!("world-{}.voxel", world.tick())), bytes).unwrap();
        match store::load_save(&dir) {
            Err(store::LoadError::Damaged(_)) => {}
            Err(e) => wrong.push(format!("{what}: {e}")),
            Ok(_) => wrong.push(format!("{what}: loaded")),
        }
    }
    assert!(wrong.is_empty(), "not refused as damaged:\n{}", wrong.join("\n"));
}

/// **The machine's own schema-29 saves** (a real-boundary check, run by hand): every save directory
/// named in `CUBARIUM_LIVE_SAVES` (separated by `:`) whose metadata says world schema 29 loads
/// whole through the store, read-only, with the tick and size its metadata records, and its
/// world saves on at schema 30 and loads back as the same world. Ignored: it reads the
/// machine's own saves.
#[test]
#[ignore = "reads saves named by CUBARIUM_LIVE_SAVES"]
fn the_machines_own_schema_29_saves_load_whole() {
    let dirs = std::env::var("CUBARIUM_LIVE_SAVES").expect("CUBARIUM_LIVE_SAVES names save directories");
    let mut checked = 0;
    for dir in dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from) {
        let meta = store::read_meta(&dir).unwrap_or_else(|e| panic!("{}: {e:#}", dir.display()));
        if meta.schema.world != 29 {
            eprintln!("{}: world schema {}, skipped", dir.display(), meta.schema.world);
            continue;
        }
        let loaded = store::load_save(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        let c = loaded.world.config();
        assert_eq!(loaded.world.tick(), meta.tick, "{}: the tick", dir.display());
        assert_eq!([c.width, c.height, c.depth], meta.size, "{}: the size", dir.display());
        let again = loaded.world.save();
        assert_eq!(snapshot::schema_tag(&again), Some(snapshot::SCHEMA));
        assert!(World::load(&again).unwrap() == loaded.world, "{}: saved on at 30, the same world", dir.display());
        eprintln!("{}: tick {} {:?} loads and saves on", dir.display(), meta.tick, meta.size);
        checked += 1;
    }
    assert!(checked > 0, "no schema-29 save among {dirs}");
}

#[test]
fn store_load_equal_ambient_fields_between_phase_ticks() {
    let scratch = Scratch::new("held-fields");
    let spec = tiny_spec(&scratch.0, 7);
    let p = prepare_new(&spec.sim_params().unwrap(), &spec).unwrap();
    let mut kept = crate::create::ready_sim(p.world, p.flora, p.fauna, serial());
    cubarium_voxel_sim::habitat::reinstall_heuristics(kept.fauna_mut());
    for _ in 0..13 { kept.step(); }
    store::save_whole(&scratch.0, kept.world(), kept.flora(), kept.fauna()).unwrap();
    let mut p = store::load_save(&scratch.0).unwrap_or_else(|e| panic!("{e}"));
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut p.fauna);
    let mut loaded = crate::create::ready_sim(p.world, p.flora, p.fauna, serial());
    for tick in 13..=33 {
        assert!(loaded.fauna().save() == kept.fauna().save(), "animal bytes at {tick}");
        kept.step();
        loaded.step();
    }
}
