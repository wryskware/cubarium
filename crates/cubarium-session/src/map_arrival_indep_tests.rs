//! **ARRIVAL-TESTS-2 (independent pass): the map editor's life operations place animals at
//! once; a saved map founded for play arrives by capacity.** The implementer's map tests do
//! not look at animals under the by-capacity mode. Here the editor's run parameters select
//! `by_capacity` by name (so the shipped default decides nothing), and:
//!
//! - **Populate** places the counts asked for: bodies stand in the editor world at once, the
//!   intent holds them, and no pending roster is opened;
//! - **Fill around** over a plants-only map adds bodies at once;
//! - **re-apply** places the intent's animals at once;
//! - **a saved map founded for play** with the same mode places none of them and opens a
//!   pending roster for each.
//!
//! The acceptance verdict is the session's test override, as in `map_life_tests`, so no tuned
//! number decides whether a founding is accepted. Animal counts are explicit.

use super::*;
use crate::session::map_water::Stage;
use cubarium_voxel::{Landform, Recipe};
use cubarium_voxel_fauna::ArrivalMode;
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_sim::found::{WaterInputs, prepare_water};
use cubarium_voxel_sim::params::Params;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicU64;

const GRAZER: Founder = Founder::Browser;
const SHREDDER: Founder = Founder::Blind;

fn ring() -> cubarium_voxel::Config {
    let mut recipe = Recipe::DEFAULT;
    recipe.water.min_lake_m2 = 0.0;
    recipe.water.min_tier_pools = 0;
    let mut cfg = cubarium_voxel::Config {
        width: 32,
        height: 24,
        depth: 4,
        voxel_m: 0.25,
        seed: 6,
        landform: Landform::Staged(recipe),
        ..cubarium_voxel::Config::default()
    };
    cfg.climate.opening_min_s = 1.0;
    cfg
}

/// Run parameters whose animals arrive by capacity, by name.
fn by_capacity_exec(cfg: &cubarium_voxel::Config) -> SimParams {
    let fauna: toml::Table = "founding.arrival.mode = \"by_capacity\"".parse().expect("a fauna table");
    SimParams { world: cfg.clone(), threads: 1, fauna, ..SimParams::default() }
}

fn reply(s: &Session, ticket: u64) -> Result<Value, String> {
    s.tickets().receive(ticket)
}

/// A session whose editor map is the ring with its water live, its run parameters by
/// capacity (checked), every founding accepted.
fn editor() -> Session {
    let mut s = Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() });
    s.accept = Some(|_| true);
    let cfg = ring();
    let mut world = World::dry(cfg.clone()).unwrap();
    let prepared = prepare_water(&mut world, &WaterInputs::default(), &()).unwrap();
    let exec = by_capacity_exec(&cfg);
    assert_eq!(exec.resolve_sets(&[]).unwrap().fauna.founding.arrival.mode, ArrivalMode::ByCapacity, "fixture: the map's parameters arrive by capacity");
    let (flora, fauna) = LayerConfig::new(&Params::defaults(), cfg.voxel_m).layers();
    reply(&s, s.install_editor(Prepared { world, flora, fauna, label: "ring".into(), exec })).expect("installed");
    let mut e = lock(&s.editor);
    e.water.prepared = Some(Arc::new(prepared));
    e.water.stage = Stage::Live;
    drop(e);
    s
}

/// Every lineage 0 but the frondgrazer and the littershredder at `n` each.
fn counts(n: usize) -> BTreeMap<&'static str, usize> {
    Founder::ALL.into_iter().map(|f| (f.name(), if f == GRAZER || f == SHREDDER { n } else { 0 })).collect()
}

/// The editor world's bodies of the two lineages, and whether its fauna has a roster open.
fn editor_animals(s: &Session) -> (usize, bool) {
    let snap = take_snapshot(&s.to_sim).unwrap();
    let n = snap.fauna.view().animals.iter().filter(|a| a.founder == Some(GRAZER) || a.founder == Some(SHREDDER)).count();
    (n, snap.fauna.arrivals().on())
}

fn intent_animals(s: &Session) -> usize {
    lock(&s.editor).life.intent.animals.iter().filter(|a| a.stage != intent::AnimalStage::Egg).count()
}

/// **Populate and re-apply place animals at once under by-capacity run parameters.**
/// Populate with 3 frondgrazers and 3 littershredders asked: bodies of them stand in the
/// editor world at once, the intent holds every body standing, and no roster is open. Re-
/// apply then places the intent's animals at once: the same number stand again.
#[test]
fn populate_and_reapply_place_animals_at_once_under_by_capacity_parameters() {
    let s = editor();
    reply(&s, s.map_populate(&json!({"counts": counts(3), "tries": 1}))).expect("populated");
    let (n, roster) = editor_animals(&s);
    assert!(n > 0, "Populate placed no frondgrazer or littershredder");
    assert!(!roster, "Populate opened a pending roster in the editor world");
    let held = intent_animals(&s);
    assert!(held >= n, "the intent holds {held} animals, {n} stand");
    reply(&s, s.map_life_apply()).expect("re-applied");
    let (again, roster) = editor_animals(&s);
    assert_eq!(again, n, "re-apply placed {again} of the {n} authored animals");
    assert!(!roster, "re-apply opened a pending roster");
}

/// **Fill around places animals at once.** Populate with no animal asked (plants only, no
/// body), then Fill around asking 3 frondgrazers and 3 littershredders: bodies of them stand
/// at once and no roster is open.
#[test]
fn fill_around_places_animals_at_once_under_by_capacity_parameters() {
    let s = editor();
    reply(&s, s.map_populate(&json!({"counts": counts(0), "tries": 1}))).expect("plants populated");
    assert_eq!(editor_animals(&s).0, 0, "fixture: no animal asked, none placed");
    reply(&s, s.map_populate(&json!({"fill": true, "counts": counts(3), "tries": 1}))).expect("filled around");
    let (n, roster) = editor_animals(&s);
    assert!(n > 0, "Fill around placed no frondgrazer or littershredder");
    assert!(!roster, "Fill around opened a pending roster");
}

// ------------------------------------------------------------------ played

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("cubarium-arrival-indep-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// **A saved map founded for play opens a pending roster.** The ring saved as a map, founded
/// for play with the by-capacity mode by name and 3 frondgrazers and 3 littershredders asked:
/// the world as saved has no body of either and each is pending on its roster.
#[test]
fn a_saved_map_founded_for_play_opens_a_pending_roster() {
    let scratch = Scratch::new();
    let map_dir = scratch.0.join("map");
    let mut cfg = ring();
    cfg.founding.water_preroll = cubarium_voxel::WaterPreroll::Direct;
    let world = World::dry(cfg).unwrap();
    map::save_map(&map_dir, &world, &MapMeta::new("Arrival ring", &world), None, None).unwrap();
    let mut sets: Vec<String> = Founder::ALL.iter().map(|f| format!("fauna.founders.{}.founding_count=0", f.name())).collect();
    for f in [GRAZER, SHREDDER] {
        sets.push(format!("fauna.founders.{}.founding_count=3", f.name()));
    }
    sets.push("fauna.founding.arrival.mode=by_capacity".into());
    let spec = WorldSpec { sets, ..Default::default() };
    let s = Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() });
    s.command(cubarium_observatory::Command::Pause);
    let home = scratch.0.join("home");
    s.found_map_into(&map_dir, &spec, Some(home.clone())).unwrap();
    s.threads.workers.lock().unwrap().pop().unwrap().join().unwrap();
    let f = s.founding();
    assert_eq!(f.state, "done", "{f:?}");
    s.save_blocking(&home, Duration::from_secs(10)).unwrap();
    let saved = prepare_loaded(&SimParams::default(), &home).unwrap();
    assert_eq!(saved.fauna.config().founding.arrival.mode, ArrivalMode::ByCapacity, "fixture: the played world arrives by capacity");
    for f in [GRAZER, SHREDDER] {
        assert_eq!(saved.fauna.view().animals.iter().filter(|a| a.founder == Some(f)).count(), 0, "{f:?} placed at founding in play");
        assert_eq!(saved.fauna.arrivals().of(f).state, ArrivalState::Pending, "{f:?}");
    }
}
