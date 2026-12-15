//! MYC-SWITCH independent tests (package 4 of `design/glowcap-troops-plan-2026-12-14.md`,
//! "Saves"): through the session's own save and load (`store::save_whole`, `store::load_save`,
//! `store::list_saves`), a flora schema 49 save is refused by name and a schema 50 save holding
//! mycelium networks comes back as it went.
//!
//! The 49 save is faked the way the other save tests fake a schema: the flora file retagged
//! and, where the save has one, `meta.json`'s flora schema set to 49. The plan fixes the
//! numbers: schema 50 now, 49 refused, no conversion.

use std::path::{Path, PathBuf};

use cubarium_session::store::{self, LoadError};
use cubarium_voxel::{Command, Config, Material, World, savefile, statecodec};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig, Species};

/// A save folder under the cargo target's own scratch, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("myc-switch-indep-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A 2 m × 1 m ring at 0.125 m of wet soil, its first metre under a rock roof, with rule 9's
/// networks founded on it (spacing 0.5 m, discs of 0.25 m).
fn world_with_networks() -> (World, Flora, Fauna) {
    const V: f64 = 0.125;
    let mut w = World::empty(Config { width: 16, height: 8, depth: 8, voxel_m: V, seed: 23, ..Config::default() });
    let fc = w.config().materials.field_capacity(Material::Soil) * w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..8 {
        for x in 0..16 {
            w.apply(Command::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            for y in 1..=2 {
                w.apply(Command::AddWater { x, y, z, volume_m3: fc });
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
            if x < 8 {
                w.apply(Command::SetMaterial { x, y: 4, z, material: Material::Rock });
            }
        }
    }
    let mut c = FloraConfig::for_voxel_size(V);
    c.glowcap.dark_sky_full = 0.1;
    c.glowcap.dark_sky_max = 0.45;
    c.mycelium.dark_capacity_per_m2 = 0.020;
    c.mycelium.found_spacing_m = 0.5;
    c.mycelium.found_radius_m = 0.25;
    let mut flora = Flora::in_world(&w, c);
    assert!(flora.found_mycelium(&w) >= 2, "fixture: networks under the roof");
    (w, flora, Fauna::new(FaunaConfig::default()))
}

/// Rewrite `dir`'s flora file at `tick` as flora schema `schema` (same body, new tag).
fn retag_flora(dir: &Path, tick: u64, schema: u32) {
    let (flora_file, _) = store::layer_files(dir, tick);
    let raw = std::fs::read(&flora_file).unwrap();
    let plain = savefile::decompress(&raw).unwrap().into_owned();
    let old = statecodec::retag(&plain, schema).expect("the flora file is a named envelope");
    std::fs::write(&flora_file, savefile::compress(&old)).unwrap();
}

fn set_meta_flora_schema(dir: &Path, schema: u32) {
    let path = dir.join(store::META_FILE);
    let mut meta: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    meta["schema"]["flora"] = serde_json::json!(schema);
    std::fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();
}

fn assert_refused_49(got: Result<store::LoadedSave, LoadError>, case: &str) {
    match got {
        Err(e @ LoadError::OtherVersion { layer: "flora", found: 49, expected: 50 }) => {
            let words = e.to_string();
            assert!(words.contains("flora schema 49") && words.contains("reads 50"), "{case}: the refusal names the schemas: {words}");
        }
        Err(e) => panic!("{case}: refused for the wrong reason: {e:?}"),
        Ok(_) => panic!("{case}: a schema 49 flora save loaded"),
    }
}

/// **A schema 49 save is refused by name through the session's load.** This build writes
/// flora schema 50. A save whose `meta.json` and flora file both say 49 is refused as another
/// version's flora, 49 against 50, in words that say so, and the save list shows it as not
/// loadable; with no `meta.json` at all, the flora file's own tag refuses it the same way
/// (not as damage).
#[test]
fn a_schema_49_flora_save_is_refused_by_name() {
    assert_eq!(cubarium_voxel_flora::snapshot::SCHEMA, 50, "the switch writes flora schema 50");
    let (world, flora, fauna) = world_with_networks();
    let root = Scratch::new("refuse");

    let both = root.0.join("both");
    store::save_whole(&both, &world, &flora, &fauna).unwrap();
    assert!(store::load_save(&both).is_ok(), "fixture: the save loads before it is retagged");
    retag_flora(&both, world.tick(), 49);
    set_meta_flora_schema(&both, 49);
    assert_refused_49(store::load_save(&both), "meta and file say 49");

    let bare = root.0.join("no-meta");
    store::save_whole(&bare, &world, &flora, &fauna).unwrap();
    retag_flora(&bare, world.tick(), 49);
    std::fs::remove_file(bare.join(store::META_FILE)).unwrap();
    assert_refused_49(store::load_save(&bare), "the file alone says 49");

    let listed = store::list_saves(&root.0);
    let slot = listed.iter().find(|s| s.path == both).expect("the 49 save is listed");
    assert!(!slot.loadable, "a 49 save listed as loadable: {slot:?}");
    assert!(slot.problem.is_some(), "the list says why: {slot:?}");
}

/// **A schema 50 save holding mycelium networks round-trips through the session's load.**
/// The networks (ids, homes, stores, troops), every face's mycelium and its owner, the three
/// stocks and the books come back as saved, and no glowcap stand appears.
#[test]
fn a_schema_50_save_with_networks_round_trips() {
    let (world, flora, fauna) = world_with_networks();
    let root = Scratch::new("trip");
    let dir = root.0.join("w");
    let meta = store::save_whole(&dir, &world, &flora, &fauna).unwrap();
    assert_eq!(meta.schema.flora, 50);
    let loaded = store::load_save(&dir).unwrap_or_else(|e| panic!("a schema 50 save is refused: {e}"));
    assert!(loaded.world == world, "the world comes back");
    let (a, b) = (flora.view(), loaded.flora.view());
    let ids: Vec<u32> = a.network_ids().collect();
    assert!(!ids.is_empty());
    assert_eq!(ids, b.network_ids().collect::<Vec<_>>(), "the same networks");
    for id in &ids {
        assert_eq!(a.network(*id), b.network(*id), "network {id}");
    }
    let myc = |v: &cubarium_voxel_flora::FloraView<'_>| -> Vec<_> {
        v.ground.iter().filter(|g| g.myc > 0.0 || g.net != 0).map(|g| (g.site, g.net, g.myc.to_bits(), g.myc_mineral.to_bits(), g.myc_energy.to_bits())).collect()
    };
    let held = myc(&a);
    assert!(held.len() > ids.len(), "fixture: discs of more than one face");
    assert_eq!(held, myc(&b), "every face's mycelium and owner");
    for (book, x, y) in [("organic", a.organic(), b.organic()), ("mineral", a.mineral(), b.mineral()), ("energy", a.energy(), b.energy())] {
        assert!((x - y).abs() <= 1e-12 * x.abs().max(1.0), "{book}: {x} saved, {y} loaded");
    }
    let (o, e) = (b.organic() - b.ledger.expected_organic(), b.energy() - b.ledger.expected_energy());
    assert!(o.abs() <= 1e-9 * b.organic().abs().max(1.0) && e.abs() <= 1e-9 * b.energy().abs().max(1.0), "the loaded books close: {o} {e}");
    assert!(b.stands.iter().all(|s| s.species != Species::Glowcap), "a glowcap stand came back");
}
