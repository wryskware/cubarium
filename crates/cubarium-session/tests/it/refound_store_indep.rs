//! SAVE-REFOUND independent tests on the app's store (`design/save-refound-plan-2026-12-08.md`
//! §5 "Same schema unchanged", "A save from the new build loaded as if one schema higher",
//! "Before the summary", "Save list"), beside LOAD-WIRING's `refound_wiring_tests`, which use an
//! empty world. Here the save has animals and a colony, so counts, colonists and the note mean
//! something.
//!
//! The higher schema is faked: the fauna file retagged and `meta.json`'s fauna schema set to
//! this build's plus one; no schema number is written by hand. Founding counts and the landing
//! party are set explicitly; no tuned number is pinned.

use std::path::{Path, PathBuf};

use cubarium_session::load_note;
use cubarium_session::load_meter::LoadMeter;
use cubarium_session::store::{self, LoadError, OnAnimals};
use cubarium_voxel::World;
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{ArrivalAge, ArrivalMode, Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::Flora;
use cubarium_voxel_sim::colony;
use cubarium_voxel_sim::refound::Source;

const SCHEMA: u32 = cubarium_voxel_fauna::SCHEMA;

/// Every lineage's founding count 0 but three frondgrazers and two littershredders (each its own
/// group) and, when `loft`, two loftstriders; a landing party of 3; in `mode`.
fn config(mode: ArrivalMode, loft: bool) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].founding_count = 0;
    }
    let mut set = vec![(Founder::Browser, 3), (Founder::Blind, 2)];
    if loft {
        set.push((Founder::Loftstrider, 2));
    }
    for (f, n) in set {
        c.founders[f.index()].founding_count = n;
        c.founders[f.index()].arrival_group = 0;
    }
    c.founding.arrival.mode = mode;
    c.settlement.landing.party = 3;
    c
}

/// A seeded authored world with a landed colony (a store with provisions, three colonists, one
/// carrying meat).
fn colony_world() -> (World, Flora, Fauna) {
    let mut world = cubarium_voxel_sim::scene::authored(cubarium_voxel::Config { width: 64, height: 24, depth: 6, ..cubarium_voxel::Config::default() });
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(config(ArrivalMode::AtFounding, false));
    cubarium_voxel_sim::habitat::seed(&mut world, &mut flora, &mut fauna);
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    colony::install(&mut fauna).unwrap();
    let at = fauna.view().animals.iter().find(|a| a.founder == Some(Founder::Browser)).map(|a| [a.pose.x, a.pose.y_m, a.pose.z]).expect("a frondgrazer");
    let (_, landed) = cubarium_voxel_sim::land_layers(&world, &mut flora, &mut fauna, at, None, ArrivalAge::Young).unwrap();
    assert_eq!(landed, 3);
    let first = colony::colonists(&fauna)[0].0;
    let meat = colony::Stock::bio(colony::BioFood::Meat, cubarium_voxel_flora::Taken { organic: 0.1, mineral: 0.001, energy: 0.4 });
    colony::give_carry(&mut fauna, first, meat).unwrap();
    (world, flora, fauna)
}

fn count(fauna: &Fauna, f: Founder) -> usize {
    fauna.view().animals.iter().filter(|a| a.founder == Some(f)).count()
}

/// A save root of this test's own on the target's disk, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("refound-store-indep-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Scratch(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect();
    v.sort();
    v
}

fn set_meta_schema(dir: &Path, layer: &str, schema: u32) {
    let path = dir.join(store::META_FILE);
    let mut meta: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    meta["schema"][layer] = serde_json::json!(schema);
    std::fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();
}

/// The save in `dir` as a build one animal schema later would have written it.
fn fauna_one_higher(dir: &Path, tick: u64) {
    let (_, fauna_file) = store::layer_files(dir, tick);
    let raw = cubarium_voxel::savefile::decompress(&std::fs::read(&fauna_file).unwrap()).unwrap().into_owned();
    let later = cubarium_voxel::statecodec::retag(&raw, SCHEMA + 1).expect("a named envelope");
    std::fs::write(&fauna_file, cubarium_voxel::savefile::compress(&later)).unwrap();
    set_meta_schema(dir, "fauna", SCHEMA + 1);
}

fn refound_load(dir: &Path, cfg: &FaunaConfig) -> store::LoadedSave {
    store::load_save_metered(dir, &LoadMeter::default(), OnAnimals::Refound(cfg)).unwrap_or_else(|e| panic!("the switch loads it: {e}"))
}

/// **Same schema, then one higher, through the app's store.** Today's save loads the same with
/// or without the switch (its summary garbage: never needed). Faked one schema later, the save
/// list offers it as loadable and re-founded; the plain load refuses it naming the animal
/// layer; the switch loads it with the land as saved, the lineages at their saved counts, the
/// colonists back by their old ids with what they carried, the store as saved, and a note that
/// names each lineage by its player label. Nothing is written into the save.
#[test]
fn a_later_animal_schema_loads_through_the_store_with_its_colony() {
    let (world, flora, fauna) = colony_world();
    let root = Scratch::new("later");
    let dir = root.0.join("slot");
    store::save_whole(&dir, &world, &flora, &fauna).unwrap();
    let tick = world.tick();
    let cfg = config(ArrivalMode::ByCapacity, false);

    // Same schema: unchanged by the switch, and the summary is not needed.
    let summary = std::fs::read(store::summary_file(&dir, tick)).expect("the save wrote its animal summary");
    std::fs::write(store::summary_file(&dir, tick), b"\x00 garbage").unwrap();
    let before = folder(&dir);
    let plain = store::load_save(&dir).unwrap_or_else(|e| panic!("today's save loads: {e}"));
    let same = refound_load(&dir, &cfg);
    assert!(same.refounded.is_none(), "no re-founding of a readable save");
    assert_eq!(same.fauna.save(), plain.fauna.save(), "the same animal layer either way");
    assert_eq!(folder(&dir), before, "loading wrote nothing");
    std::fs::write(store::summary_file(&dir, tick), &summary).unwrap();

    fauna_one_higher(&dir, tick);
    let listed = store::list_saves(&root.0);
    let slot = listed.iter().find(|s| s.name == "slot").expect("listed");
    assert!(slot.loadable && slot.refound && slot.problem.is_none(), "offered as re-founded: {slot:?}");

    let before = folder(&dir);
    match store::load_save(&dir) {
        Err(e @ LoadError::OtherVersion { layer: "fauna", .. }) => assert!(e.to_string().contains("animal"), "names the animal layer: {e}"),
        Err(e) => panic!("refused, but not as the animal layer: {e}"),
        Ok(_) => panic!("the plain load must refuse a later animal schema"),
    }
    let loaded = refound_load(&dir, &cfg);
    assert_eq!(folder(&dir), before, "loading wrote nothing");
    let r = loaded.refounded.clone().expect("a report");
    assert_eq!((r.source, r.found_schema), (Source::Summary, Some(SCHEMA + 1)));
    assert!(loaded.world == world, "the land and water as saved");
    for f in [Founder::Browser, Founder::Blind] {
        assert_eq!(count(&loaded.fauna, f), count(&fauna, f), "{f:?} at its saved count");
    }
    let olds: Vec<u64> = colony::colonists(&fauna).into_iter().map(|c| c.0).collect();
    assert_eq!(r.colonists.iter().map(|c| c.0).collect::<Vec<_>>(), olds, "every colonist by its old id");
    let news: Vec<u64> = r.colonists.iter().map(|c| c.1.expect("a body each")).collect();
    let (_, _, carry, _) = colony::colonist(&loaded.fauna, news[0]).expect("a colonist on the new body");
    let (_, _, was, _) = colony::colonist(&fauna, olds[0]).unwrap();
    assert_eq!(carry.load.map(|h| h.id), was.load.map(|h| h.id), "what it carried");
    assert_eq!(colony::state(&loaded.fauna).stores, colony::state(&fauna).stores, "the store and its fill");

    let note = load_note(&r);
    for (f, _, placed, _) in &r.lineages {
        if *placed > 0 {
            let label = cubarium_observatory::query::lineage_label(*f);
            assert!(note.contains(label), "the note names {label}: {note}");
        }
    }
    assert!(note.contains(&olds[0].to_string()) && note.contains(&news[0].to_string()), "old and new colonist numbers: {note}");
}

/// **Before the summary**: a later save with no `animals-N.json` re-founds from `meta.json`'s
/// counts. A count above zero opens arrived at that count; a lineage counted zero is not opened
/// arrived and gets nobody; the colony still comes back from the animal file's trailer; the
/// note says the counts came from the metadata.
#[test]
fn without_its_summary_a_later_save_refounds_from_meta_counts() {
    let (world, flora, fauna) = colony_world();
    let root = Scratch::new("meta");
    let dir = root.0.join("slot");
    let meta = store::save_whole(&dir, &world, &flora, &fauna).unwrap();
    let tick = world.tick();
    fauna_one_higher(&dir, tick);
    std::fs::remove_file(store::summary_file(&dir, tick)).unwrap();
    let meta_count = |f: Founder| meta.animals.iter().find(|(n, _)| n == f.name()).map(|(_, n)| *n as usize);
    let browsers = meta_count(Founder::Browser).expect("meta counts frondgrazers");
    assert!(browsers > 0);
    assert_eq!(meta_count(Founder::Loftstrider).unwrap_or(0), 0, "precondition: no loftstriders saved");

    let before = folder(&dir);
    let loaded = refound_load(&dir, &config(ArrivalMode::ByCapacity, true));
    assert_eq!(folder(&dir), before, "loading wrote nothing");
    let r = loaded.refounded.clone().expect("a report");
    assert_eq!(r.source, Source::MetaCounts);
    assert_eq!(count(&loaded.fauna, Founder::Browser), browsers, "the metadata's count");
    assert_eq!(loaded.fauna.arrivals().of(Founder::Browser).state, ArrivalState::Arrived);
    assert_eq!(count(&loaded.fauna, Founder::Loftstrider), 0);
    assert_ne!(loaded.fauna.arrivals().of(Founder::Loftstrider).state, ArrivalState::Arrived, "counted zero: opened as a new world opens it");
    assert_eq!(colony::colonists(&loaded.fauna).len(), 3, "the colonists from the trailer");
    assert!(r.colony_lost.is_none() && r.landed == 0, "{r:?}");
    assert!(load_note(&r).contains("metadata"), "{}", load_note(&r));
}

/// **The save list re-founds only the animals**: plants one schema later as well refuse the
/// save (not loadable, not marked re-founded, a problem given).
#[test]
fn the_save_list_does_not_offer_refounding_when_the_plants_cannot_be_read_either() {
    let (world, flora, fauna) = colony_world();
    let root = Scratch::new("list");
    let dir = root.0.join("both");
    store::save_whole(&dir, &world, &flora, &fauna).unwrap();
    fauna_one_higher(&dir, world.tick());
    set_meta_schema(&dir, "flora", cubarium_voxel_flora::snapshot::SCHEMA + 1);
    let listed = store::list_saves(&root.0);
    let slot = listed.iter().find(|s| s.name == "both").expect("listed");
    assert!(!slot.loadable && !slot.refound && slot.problem.is_some(), "{slot:?}");
    match store::load_save_metered(&dir, &LoadMeter::default(), OnAnimals::Refound(&config(ArrivalMode::ByCapacity, false))) {
        Err(e @ LoadError::OtherVersion { layer: "flora", .. }) => assert!(e.to_string().contains("plant"), "names the plants: {e}"),
        Err(e) => panic!("refused, but not as the plants: {e}"),
        Ok(_) => panic!("plants this build cannot read refuse the save, switch or not"),
    }
}
