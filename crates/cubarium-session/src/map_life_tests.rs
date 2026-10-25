//! MAP-LIFE's own checks on the editor's life (contract §2): Populate on live water freezes
//! the founding into authored intent and adds no water; Populate over life needs `replace`;
//! a result whose terrain moved since its snapshot is dropped. A short staged ring; the
//! acceptance verdict is the session's test override, so no tuned number decides it.

use super::*;
use crate::session::map_water::Stage;
use cubarium_voxel::{Landform, Recipe};
use cubarium_voxel_sim::found::{WaterInputs, prepare_water};
use cubarium_voxel_sim::params::Params;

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

fn exec(cfg: &cubarium_voxel::Config) -> SimParams {
    SimParams { world: cfg.clone(), threads: 1, ..SimParams::default() }
}

/// The reply for `ticket`, made first: `tickets()` holds its lock while it waits.
fn reply(s: &Session, ticket: u64) -> Result<Value, String> {
    s.tickets().receive(ticket)
}

/// A session whose editor map is the ring with its water prepared (stage `live`).
fn with_water() -> (Session, f64) {
    let mut s = Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() });
    s.accept = Some(|_| true);
    let cfg = ring();
    let mut world = World::dry(cfg.clone()).unwrap();
    let prepared = prepare_water(&mut world, &WaterInputs::default(), &()).unwrap();
    let total = world.view().total_water_m3();
    let (flora, fauna) = LayerConfig::new(&Params::defaults(), cfg.voxel_m).layers();
    let p = Prepared { world, flora, fauna, label: "ring".into(), exec: exec(&cfg) };
    reply(&s, s.install_editor(p)).expect("installed");
    let mut e = lock(&s.editor);
    e.water.prepared = Some(Arc::new(prepared));
    e.water.stage = Stage::Live;
    drop(e);
    (s, total)
}

#[test]
fn populate_freezes_the_founding_into_authored_intent_and_adds_no_water() {
    let (s, total) = with_water();
    let p0 = lock(&s.editor).revisions.p;
    let made = reply(&s, s.map_populate(&json!({}))).expect("populated");
    assert_eq!(made["ok"], true);
    assert!(made["placed"]["plants"].as_u64().unwrap() > 0, "{made}");
    let state = s.map_state();
    assert_eq!(state["life"]["mode"], "authored");
    assert_eq!(state["life"]["applied"], true);
    assert_eq!(state["state"], "ready");
    let snap = take_snapshot(&s.to_sim).unwrap();
    assert!(snap.revisions.p > p0, "P moved");
    let (stands, bodies) = (snap.flora.view().stands.len(), snap.fauna.view().animals.len());
    let e = lock(&s.editor);
    assert_eq!(e.life.intent.plants.len(), stands);
    assert_eq!(e.life.intent.animals.iter().filter(|a| a.stage != intent::AnimalStage::Egg).count(), bodies);
    let first_next = e.life.intent.next_id;
    let meta = e.current.as_ref().unwrap().meta.clone();
    drop(e);
    assert_eq!(meta.population_digest.as_deref(), Some(intent::digest(&lock(&s.editor).life.intent).as_str()));
    let after = snap.world.view().total_water_m3();
    assert!((after - total).abs() <= 1e-9 * total.max(1.0), "no water added: {total} then {after}");
    assert!(!lock(&s.editor).water.running, "the water's run state is restored");

    let again = reply(&s, s.map_populate(&json!({})));
    assert!(again.unwrap_err().starts_with("map_populated"));
    reply(&s, s.map_populate(&json!({"replace": true}))).expect("replaced");
    let e = lock(&s.editor);
    assert!(e.life.intent.plants.iter().all(|p| p.id >= first_next), "editor ids are never reused");
}

#[test]
fn populate_on_a_dry_map_is_refused() {
    let s = Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() });
    assert!(reply(&s, s.map_populate(&json!({}))).unwrap_err().starts_with("map_none"));
    let cfg = ring();
    let world = World::dry(cfg.clone()).unwrap();
    let (flora, fauna) = LayerConfig::new(&Params::defaults(), cfg.voxel_m).layers();
    reply(&s, s.install_editor(Prepared { world, flora, fauna, label: "dry".into(), exec: exec(&cfg) })).unwrap();
    assert!(reply(&s, s.map_populate(&json!({}))).unwrap_err().starts_with("map_dry"));
    assert!(reply(&s, s.map_life_apply()).unwrap_err().starts_with("map_dry"));
}

#[test]
fn a_result_whose_terrain_moved_since_its_snapshot_is_dropped() {
    let s = Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() });
    let (out, _reader) = mpsc::channel();
    let mut host = Loop::new(SessionOptions { feed: false, ..Default::default() }, out, s.shared.clone());
    let cfg = ring();
    let world = World::dry(cfg.clone()).unwrap();
    let hash = world.terrain_hash();
    let (flora, fauna) = LayerConfig::new(&Params::defaults(), cfg.voxel_m).layers();
    host.install_mode(Prepared { world, flora, fauna, label: "ring".into(), exec: exec(&cfg) }, 0, None, true);
    let snap = lock(&s.editor).revisions;
    lock(&s.editor).revisions.t += 1; // a terrain edit after the snapshot
    let other = cubarium_voxel::map::flat_blank(cfg.clone(), Some(1.0)).unwrap();
    assert_ne!(other.terrain_hash(), hash);
    let (flora, fauna) = LayerConfig::new(&Params::defaults(), cfg.voxel_m).layers();
    let (tx, rx) = mpsc::channel();
    host.life_commit(Commit {
        kind: Kind::Apply { refused: Vec::new(), approximate: 0, ids: BTreeMap::new() },
        world: other,
        flora,
        fauna,
        snap,
        tick: 0,
        job: None,
        auto: None,
        reply: Some(tx),
        was: RunWas { running: false },
    });
    assert!(rx.recv().unwrap().unwrap_err().starts_with("map_stale"));
    assert_eq!(host.run.as_ref().unwrap().sim.world().terrain_hash(), hash, "the editor world is untouched");
    assert!(!lock(&s.editor).life.applied);
}

#[test]
fn life_mode_bumps_p_and_writes_the_intent_into_the_map_document() {
    let (s, _) = with_water();
    let mut e = lock(&s.editor);
    let p0 = e.revisions.p;
    assert!(life_edit(&mut e, &json!({"mode": "sideways"})).unwrap_err().starts_with("map_spec"));
    assert_eq!(life_edit(&mut e, &json!({"mode": "automatic"})).unwrap()["mode"], "automatic");
    assert_eq!(e.revisions.p, p0 + 1);
    let meta = &e.current.as_ref().unwrap().meta;
    let read = intent::parse(meta.population_intent.as_ref().unwrap()).unwrap();
    assert_eq!(read.mode, Mode::Automatic);
    assert_eq!(meta.population_digest.as_deref(), Some(intent::digest(&read).as_str()));
}

/// The loop's command point runs the quick tier, then the background tier, each on its own
/// thread over a snapshot, and their rows carry the snapshot's revisions.
#[test]
fn the_command_point_runs_both_tiers_on_snapshots_one_at_a_time() {
    let s = Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() });
    let (out, _reader) = mpsc::channel();
    let mut host = Loop::new(SessionOptions { feed: false, ..Default::default() }, out, s.shared.clone());
    let cfg = ring();
    let world = World::dry(cfg.clone()).unwrap();
    let meta = cubarium_voxel::map::MapMeta::new("ring", &world);
    let (flora, fauna) = LayerConfig::new(&Params::defaults(), cfg.voxel_m).layers();
    host.install_mode(Prepared { world, flora, fauna, label: "ring".into(), exec: exec(&cfg) }, 0, None, true);
    {
        let mut e = lock(&s.editor);
        e.current = Some(Current { meta, size: "custom".into() });
        e.exec = Some(exec(&cfg));
        e.checks.config.checks_debounce_ms = 0;
        e.checks.config.checks_background_debounce_ms = 0;
    }
    let join = |tier: Tier| {
        let h = {
            let mut e = lock(&s.editor);
            let r = e.checks.running.as_mut().expect("a run started");
            assert_eq!(r.tier, tier);
            r.handle.take().expect("its thread")
        };
        h.join().unwrap();
    };
    host.map_life_poll();
    join(Tier::Quick);
    host.map_life_poll();
    join(Tier::Background);
    host.map_life_poll();
    let v = s.map_checks();
    assert_eq!(v["quick"]["state"], "done", "{v}");
    assert_eq!(v["background"]["state"], "done", "{v}");
    let rows = v["rows"].as_array().unwrap();
    assert!(rows.iter().any(|r| r["check"] == "acceptance"), "no life placed is said: {v}");
    assert!(rows.iter().all(|r| r["current"] == true));
    assert!(lock(&s.editor).checks.running.is_none(), "nothing runs once both tiers ran");
}

#[test]
fn hand_populate_fill_keeps_fixed_editor_ids_and_commits_runtime_ids() {
    let (s, _) = with_water();
    reply(&s,s.map_populate(&json!({}))).unwrap();
    let fixed = lock(&s.editor).life.intent.clone();
    assert!(fixed.has_entries());
    let result = reply(&s,s.map_populate(&json!({"fill":true,"tries":1}))).unwrap();
    assert_eq!(result["life"]["mode"],"authored");
    let e = lock(&s.editor);
    assert!(!e.life.ids.is_empty(),"Populate must retain the frozen runtime mapping");
    for entry in fixed.all() { assert_eq!(e.life.intent.get(entry.id()),Some(entry)); }
    let rows = e.checks.value(e.revisions);
    for refusal in &e.life.refused {
        assert!(rows["rows"].as_array().unwrap().iter().any(|r| r["check"] == "placement_refused" && r["subject"]["editor_id"] == refusal.id));
    }
}

#[test]
fn fill_around_foodless_fixed_predator_reports_an_expectation_and_fills() {
    let (mut s, _) = with_water();
    s.accept = None;
    let snap = take_snapshot(&s.to_sim).unwrap();
    let y = snap.world.view().surface_y(20, 2).unwrap();
    let placed = reply(&s, s.map_edit(&json!({
        "op": "life_place", "kind": "animal", "code": Founder::Lanternjaw.name(),
        "at": {"face": [20, y, 2]}
    }))).expect("hand place the predator");
    let id = placed["id"].as_u64().unwrap();
    let counts: BTreeMap<_, _> = Founder::ALL.into_iter().map(|f| (f.name(), 0)).collect();
    let made = reply(&s, s.map_populate(&json!({"fill": true, "counts": counts, "tries": 3})))
        .expect("a fixed predator's food expectation must not refuse Fill around");
    assert_eq!(made["ok"], true, "Fill around succeeds: {made}");
    assert!(made["placed"]["plants"].as_u64().unwrap() > 0, "the automatic fill added plants: {made}");
    let checks = s.map_checks();
    let rows: Vec<_> = checks["rows"].as_array().unwrap().iter()
        .filter(|r| r["check"] == "fill_acceptance").collect();
    assert_eq!(rows.len(), 1, "one fixed predator's expectation: {checks}");
    assert_eq!(rows[0]["group"], "expectations");
    assert_eq!(rows[0]["subject"]["editor_id"], id);
    assert!(rows[0]["message"].as_str().unwrap().contains(
        cubarium_voxel_sim::found::checks::display(Founder::Lanternjaw)));
    let after = take_snapshot(&s.to_sim).unwrap();
    assert_eq!(after.fauna.view().animals.len(), 1, "the hand-placed animal is kept");
    assert_eq!(s.map_life_pick(&json!({"animal": after.fauna.view().animals[0].id}))["id"], id);
}
