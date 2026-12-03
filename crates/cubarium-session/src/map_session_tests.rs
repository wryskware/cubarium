use super::*;

#[path = "stack_picker_tests.rs"]
mod stack_picker;

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-editor-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn map(&self) -> PathBuf {
        self.0.join("map")
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn session() -> Session {
    Session::new(SessionOptions {
        feed: false,
        exec: SimParams {
            threads: 1,
            ..Default::default()
        },
        ..Default::default()
    })
}
fn reply(s: &Session, ticket: u64) -> Result<Value, String> {
    s.tickets().receive(ticket)
}
fn tiny() -> Prepared {
    let config = cubarium_voxel::Config {
        width: 8,
        height: 9,
        depth: 5,
        voxel_m: 0.2,
        closed_water_budget: true,
        ..Default::default()
    };
    Prepared {
        world: map::flat_blank(config, Some(0.8)).unwrap(),
        flora: Flora::new(Default::default()),
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "fixture".into(),
        exec: SimParams {
            threads: 1,
            ..Default::default()
        },
    }
}

#[test]
fn editor_install_pauses_both_clocks_keeps_outlet_and_has_no_home() {
    let s = session();
    let (out, _reader) = mpsc::channel();
    let mut host = Loop::new(
        SessionOptions {
            feed: false,
            ..Default::default()
        },
        out,
        s.shared.clone(),
    );
    for outlet_open in [false, true] {
        let mut p = tiny();
        p.world
            .apply(cubarium_voxel::Command::SetOutlet { open: outlet_open });
        host.install_mode(p, 0, None, true);
        let run = host.run.as_ref().unwrap();
        assert!(run.console.paused);
        assert!(run.editor);
        assert_eq!(run.sim.world().outlet_open(), outlet_open);
        assert_eq!(run.sim.world().view().total_water_m3(), 0.0);
        assert!(s.home().is_none());
        assert!(
            !s.status().running,
            "editor is excluded from Continue and world saves"
        );
        let (tx, rx) = mpsc::channel();
        host.period(&rx);
        assert_eq!(
            host.run.as_ref().unwrap().sim.world().tick(),
            0,
            "life and water never step"
        );
        drop(tx);
        host.handle(ToSim::Line("r".into()));
        assert!(host.run.as_ref().unwrap().console.paused);
        let (tx, rx) = mpsc::channel();
        host.save(PathBuf::from("/unused"), Some(tx), true);
        assert!(rx.recv().unwrap().unwrap_err().contains("editor_map"));
    }
}

/// The editor world as it stands at a loop command point.
fn editor_world(s: &Session) -> World {
    take_snapshot(&s.to_sim).expect("an editor snapshot").world
}

#[test]
fn map_blank_save_load_through_session_keeps_material_and_thumbnail() {
    let s = session();
    let scratch = Scratch::new();
    let made = reply(
        &s,
        s.map_blank(&json!({"size": "terrarium", "kind": "flat", "ground_m": 1.0})),
    )
    .unwrap();
    assert_eq!(made["ok"], true);
    assert_eq!(made["map"]["size"], "terrarium");
    assert!(s.status().paused);
    assert!(s.home().is_none());
    let before = editor_world(&s).terrain_hash();
    let png = b"thumbnail bytes are passed through unchanged";
    let saved = reply(&s, s.map_save(&scratch.map(), "Flat specimen", png)).unwrap();
    assert_eq!(saved["info"]["name"], "Flat specimen");
    assert_eq!(std::fs::read(scratch.map().join("thumb.png")).unwrap(), png);
    assert_eq!(s.map_state()["dirty"], false);
    let loaded = reply(&s, s.map_load(&scratch.map())).unwrap();
    assert_eq!(loaded["map"]["name"], "Flat specimen");
    assert_eq!(editor_world(&s).terrain_hash(), before);
    assert_eq!(editor_world(&s).view().total_water_m3(), 0.0);
    assert!(s.status().paused && !s.status().running);
    assert!(s.home().is_none());
}

#[test]
fn map_generate_uses_dry_candidate_and_installs_no_water() {
    let s = session();
    let made = reply(
        &s,
        s.map_generate(&json!({"size": "terrarium", "preset": "terrarium-small", "seed": 7})),
    )
    .unwrap();
    assert_eq!(made["ok"], true);
    assert_eq!(editor_world(&s).view().total_water_m3(), 0.0);
    let e = lock(&s.editor);
    let current = e.current.as_ref().unwrap();
    assert_eq!(current.meta.provenance.seed, Some(7));
    assert_eq!(
        current.meta.provenance.generator.as_deref(),
        Some("terrarium-small")
    );
    assert!(s.status().paused);
}

#[test]
fn map_list_reads_metadata_even_when_terrain_is_missing() {
    let s = session();
    let scratch = Scratch::new();
    let p = tiny();
    map::save_map(
        scratch.map(),
        &p.world,
        &MapMeta::new("metadata only", &p.world),
        None, None,
    )
    .unwrap();
    std::fs::remove_file(scratch.map().join("terrain.bin")).unwrap();
    std::fs::create_dir(scratch.0.join("broken")).unwrap();
    let rows = s.map_list(&scratch.0);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["name"], "broken");
    assert!(rows[0]["error"].as_str().unwrap().contains("map_info"));
    assert_eq!(rows[1]["name"], "metadata only");
    assert!(rows[1].get("error").is_none());
    assert_eq!(rows[1]["dir"], scratch.map().to_string_lossy().as_ref());
}

fn founding_fixture(scratch: &Scratch) -> (World, WorldSpec) {
    let mut recipe = cubarium_voxel::Recipe::DEFAULT;
    recipe.water.min_lake_m2 = 0.0;
    recipe.water.min_tier_pools = 0;
    let mut config = cubarium_voxel::Config {
        width: 32, height: 24, depth: 4, voxel_m: 0.25, seed: 6,
        landform: cubarium_voxel::Landform::Staged(recipe), ..Default::default()
    };
    config.climate.opening_min_s = 1.0;
    config.founding.water_preroll = cubarium_voxel::WaterPreroll::Direct;
    let world = World::dry(config).unwrap();
    map::save_map(scratch.map(), &world, &MapMeta::new("Named garden", &world), Some(b"thumbnail"), None).unwrap();
    // Placement tests use explicit counts, so tuning a lineage cannot break the fixture.
    let spec = WorldSpec {
        sets: Founder::ALL.iter().map(|f| format!("fauna.founders.{}.founding_count=0", f.name())).collect(),
        ..Default::default()
    };
    (world, spec)
}

fn join_founding(s: &Session) -> FoundingInfo {
    s.threads.workers.lock().unwrap().pop().unwrap().join().unwrap();
    s.founding()
}

fn map_files(dir: &Path) -> Vec<(std::ffi::OsString, Vec<u8>, std::time::SystemTime)> {
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| {
        let e = e.unwrap();
        (e.file_name(), std::fs::read(e.path()).unwrap(), e.metadata().unwrap().modified().unwrap())
    }).collect();
    files.sort();
    files
}

#[test]
fn saved_map_founding_preserves_terrain_and_files_and_installs_a_separate_home() {
    let scratch = Scratch::new();
    let (world, spec) = founding_fixture(&scratch);
    let before = map_files(&scratch.map());
    let s = session();
    s.command(cubarium_observatory::Command::Pause);
    let home = scratch.0.join("world-home");
    s.found_map_into(&scratch.map(), &spec, Some(home.clone())).unwrap();
    let f = join_founding(&s);
    assert_eq!(f.state, "done", "{f:?}");
    assert_eq!(f.terrain, Some(format!("{:016x}", world.terrain_hash())));
    assert!(f.told.iter().any(|p| p == "placing") && f.told.last().unwrap() == "starting");
    // A normal save roundtrip also barriers the asynchronous installation.
    s.save_blocking(&home, Duration::from_secs(10)).unwrap();
    assert_eq!(s.home(), Some(home.clone()));
    let saved = prepare_loaded(&SimParams::default(), &home).unwrap();
    assert_eq!(saved.world.terrain_hash(), world.terrain_hash());
    let c = saved.world.config();
    let original = world.config();
    assert_eq!((c.width, c.height, c.depth), (original.width, original.height, original.depth));
    for at in [(0, 0, 0), (4, 5, 2), (20, 15, 1)] {
        assert_eq!(saved.world.view().material_at(at.0, at.1, at.2), world.view().material_at(at.0, at.1, at.2));
    }
    assert_eq!(map_files(&scratch.map()), before, "files, bytes and mtimes unchanged");
    assert!(home.join("meta.json").exists());
}

#[test]
fn saved_map_corrupt_terrain_and_rejected_founders_are_named_and_install_nothing() {
    let scratch = Scratch::new();
    let (_, mut spec) = founding_fixture(&scratch);
    let s = session();
    // The founders placed at founding (by name, ARRIVAL-2), so their count can be rejected:
    // arrival by capacity places none at founding and rejects no world for them.
    spec.sets.push("fauna.founding.arrival.mode=at_founding".into());
    spec.sets.push("fauna.founders.frondgrazer.founding_count=100000".into());
    s.found_map_into(&scratch.map(), &spec, None).unwrap();
    let f = join_founding(&s);
    assert_eq!(f.state, "rejected", "{f:?}");
    assert!(f.terrain_rejection.is_some());
    assert!(f.error.unwrap().contains("Named garden"));
    std::fs::write(scratch.map().join("terrain.bin"), b"broken").unwrap();
    assert_eq!(s.map_list(&scratch.0)[0]["name"], "Named garden");
    s.found_map_into(&scratch.map(), &WorldSpec::default(), None).unwrap();
    let f = join_founding(&s);
    assert_eq!(f.state, "failed", "{f:?}");
    assert!(f.error.unwrap().contains("Named garden"));
    assert_eq!(s.status().generation, 0);
    assert!(s.home().is_none());
}

#[test]
fn saved_map_cancel_and_source_home_refusal_install_nothing() {
    let scratch = Scratch::new();
    let (_, spec) = founding_fixture(&scratch);
    let s = session();
    assert!(s.found_map_into(&scratch.map(), &spec, Some(scratch.map().join("save"))).unwrap_err().contains("map_home"));
    s.found_map_into(&scratch.map(), &spec, None).unwrap();
    s.cancel();
    let f = join_founding(&s);
    assert_eq!(f.state, "cancelled");
    assert_eq!(s.status().generation, 0);
}

#[test]
fn map_refusals_name_bad_size_preset_kind_path_capability_and_missing_map() {
    let s = session();
    for (spec, name) in [
        (json!({"size": "unknown", "kind": "flat"}), "map_size"),
        (json!({"size": "custom", "kind": "flat"}), "map_size"),
        (json!({"size": "terrarium", "kind": "bowl"}), "map_kind"),
        (
            json!({"size": "terrarium", "kind": "flat", "extra": 1}),
            "map_spec",
        ),
    ] {
        assert!(reply(&s, s.map_blank(&spec)).unwrap_err().contains(name));
    }
    assert!(
        reply(
            &s,
            s.map_generate(&json!({"size": "terrarium", "preset": "missing", "seed": 1}))
        )
        .unwrap_err()
        .contains("map_preset")
    );
    assert!(
        reply(&s, s.map_load(Path::new("relative")))
            .unwrap_err()
            .contains("map_path")
    );
    let scratch = Scratch::new();
    assert!(
        reply(&s, s.map_save(&scratch.map(), "missing", &[]))
            .unwrap_err()
            .contains("map_none")
    );
    let p = tiny();
    map::save_map(
        scratch.map(),
        &p.world,
        &MapMeta::new("capability", &p.world),
        None, None,
    )
    .unwrap();
    let path = scratch.map().join("map.json");
    let mut meta: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    meta["required_capabilities"] = json!(["future_editor_op"]);
    std::fs::write(path, serde_json::to_vec(&meta).unwrap()).unwrap();
    assert!(
        reply(&s, s.map_load(&scratch.map()))
            .unwrap_err()
            .contains("future_editor_op")
    );
}

#[test]
fn long_generate_reports_progress_is_cancellable_and_cannot_install_stale_work() {
    let s = session();
    let job = s.begin_map("generate").unwrap();
    let (at_stage, stage) = mpsc::channel();
    let (resume, gate) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        job.progress(0.2, "Generating dry terrain").unwrap();
        at_stage.send(()).unwrap();
        gate.recv().unwrap();
        let exec = SimParams {
            world: tiny().world.config().clone(),
            threads: 1,
            ..Default::default()
        };
        crate::founding::dry_candidate(
            &exec,
            &WorldSpec {
                seed: Some(1),
                empty: true,
                ..Default::default()
            },
            &|| !job.cancel.load(Ordering::SeqCst),
        )
    });
    stage.recv_timeout(Duration::from_secs(10)).unwrap();
    let state = s.map_state();
    assert_eq!(state["state"], "working");
    assert_eq!(state["progress"], 0.2);
    assert_eq!(state["label"], "Generating dry terrain");
    s.cancel();
    assert_eq!(s.map_state()["state"], "failed");
    resume.send(()).unwrap();
    assert_eq!(worker.join().unwrap().err().as_deref(), Some("cancelled"));
    assert_eq!(s.status().generation, 0);
    assert_eq!(s.map_state()["map"], Value::Null);
    let ticket =
        s.map_generate(&json!({"size": "terrarium", "preset": "terrarium-small", "seed": 1}));
    s.cancel();
    assert!(reply(&s, ticket).is_err());
    assert_eq!(s.status().generation, 0);
}

#[test]
fn editor_install_replies_after_commit_and_gameplay_refuses() {
    let s = session();
    let ticket = s.install_editor(tiny());
    assert_eq!(reply(&s, ticket).unwrap()["ok"], true);
    assert_eq!(s.status().generation, 1);
    assert!(s.status().paused && !s.status().running);
    let reply = s
        .edit(&json!({"op": "pick"}), Duration::from_secs(1))
        .unwrap();
    assert!(reply["error"].as_str().unwrap().contains("editor_map"));
}

#[test]
fn map_tickets_survive_the_short_edit_timeout() {
    let s = session();
    let (tx, rx) = mpsc::channel();
    let ticket = s.tickets().wait(Source::Map(rx));
    s.age_tickets(crate::replies::KEEP + Duration::from_secs(1));
    assert_eq!(s.take_reply(ticket), Reply::Pending);
    tx.send(Ok(json!({"ok": true}))).unwrap();
    assert_eq!(s.take_reply(ticket), Reply::Ready(Ok(json!({"ok": true}))));
}

#[test]
fn map_compat_session_load_and_save_keep_water_and_population() {
    use cubarium_voxel_sim::found::intent::{self, Mode, PopulationIntent};
    let scratch = Scratch::new();
    let s = session();
    let mut world = tiny().world;
    world.apply(cubarium_voxel::Command::AddWater { x: 2, y: 4, z: 2, volume_m3: 0.001 });
    let mut meta = MapMeta::new("old", &world);
    meta.water_intent = Some(map::WaterIntent { prepared: true, ..Default::default() });
    let pop = PopulationIntent { mode: Mode::Authored, ..Default::default() };
    let old_pop = serde_json::to_string(&pop).unwrap().replace("\"counts\":null,", "");
    meta.population_intent = Some(serde_json::from_str(&old_pop).unwrap());
    map::save_map(scratch.map(), &world, &meta, None, Some(&world)).unwrap();
    let inputs = serde_json::to_string(&(&meta.resolved_config, &meta.declarations, meta.water_intent.as_ref().unwrap())).unwrap();
    let section = serde_json::to_string(&meta.resolved_config.map_editor).unwrap();
    let older = inputs.replace(&format!(",\"map_editor\":{section}"), "");
    let water_key = map::digest::hash(b"cubarium-map-water-v1\0", older.as_bytes());
    let population_key = map::digest::hash(b"cubarium-map-population-v1\0", old_pop.as_bytes());
    let path = scratch.map().join("map.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    doc["water_digest"] = water_key.clone().into();
    doc["water_bin"]["water_digest"] = water_key.clone().into();
    doc["population_digest"] = population_key.clone().into();
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    reply(&s, s.map_load(&scratch.map())).expect("old map loads in the session");
    let state = s.map_state();
    assert_eq!(state["water"]["water_bin"], "loaded", "no Rebuild: {state}");
    assert_eq!(state["life"]["mode"], "authored", "population not discarded: {state}");
    assert_eq!(editor_world(&s).view().free, world.view().free);
    let before = lock(&s.editor).revisions;
    {
        let e = lock(&s.editor);
        let meta = &e.current.as_ref().unwrap().meta;
        assert_eq!(meta.water_key(), Some(water_key));
        assert_eq!(meta.population_digest, Some(population_key));
    }
    let second = scratch.0.join("resaved");
    reply(&s, s.map_save(&second, "resaved", b"")).unwrap();
    assert_eq!(lock(&s.editor).revisions, before, "saving moves no input revision");
    let saved = map::load_meta(&second).unwrap();
    {
        let e = lock(&s.editor);
        let current = &e.current.as_ref().unwrap().meta;
        assert_eq!(current.water_digest, saved.water_digest);
        assert_eq!(current.water_key(), saved.water_digest);
        assert_eq!(current.population_digest, saved.population_digest);
        let value = current.population_intent.as_ref().unwrap();
        assert!(value.get("counts").is_none(), "no population edit inserts a default");
        assert!(intent::matches_digest(value, &e.life.intent, current.population_digest.as_deref().unwrap()));
    }
    reply(&s, s.map_load(&second)).unwrap();
    assert_eq!(s.map_state()["water"]["water_bin"], "loaded");
    assert_eq!(s.map_state()["life"]["mode"], "authored");
}

/// The stacked masses come only on the square world, at its 32 m height and on its torus
/// (the recipe refuses a world under its 24.5 m summits); other sizes refuse them.
#[test]
fn stacked_masses_pair_only_with_the_square_world_at_its_own_height() {
    let ws = world_spec("w512", Some("terrain-stack"), Some(1)).expect("the stacked square");
    assert_eq!(ws.size, Some([512, 256, 512]));
    assert_eq!(ws.terrain.as_deref(), Some("terrain-stack"));
    let world = ws.sim_params().expect("the stacked square parses").world;
    assert_eq!((world.width, world.height, world.depth), (512, 256, 512));
    assert_eq!(world.topology, cubarium_voxel::Topology::Torus);
    // The terrarium square keeps its own 16 m world.
    let terrarium = world_spec("w512", Some("terrarium"), Some(1)).unwrap();
    assert_eq!(terrarium.size, Some([512, 128, 512]));
    for size in ["terrarium", "widescreen", "wide"] {
        let refused = world_spec(size, Some("terrain-stack"), Some(1)).unwrap_err();
        assert!(refused.contains("map_preset"), "{size}: {refused}");
    }
}

/// The catalog's pairings agree with the session: a size's default terrain is offered on
/// it, and a terrain's own extent is the one its preset is written for.
#[test]
fn catalog_pairings_name_listed_presets_at_their_written_size() {
    let catalog = catalog();
    let table = crate::params::preset_table();
    let listed = table["terrain"].as_array().unwrap();
    for t in catalog["terrain"].as_array().unwrap() {
        if t["size"].is_null() {
            continue;
        }
        let p = listed.iter().find(|p| p["name"] == t["name"]).expect("a paired terrain is listed");
        assert_eq!(t["size"], p["written_for"]["size"], "{}", t["name"]);
        for size in t["sizes"].as_array().expect("a terrain with its own size names its sizes") {
            assert!(catalog["sizes"].as_array().unwrap().iter().any(|s| s["id"] == *size), "{size}");
        }
    }
    for s in catalog["sizes"].as_array().unwrap() {
        let Some(name) = s["default_terrain"].as_str() else { continue };
        let t = catalog_terrain(&catalog, name).expect("a default terrain is in the catalog");
        assert!(t["sizes"].as_array().is_none_or(|ids| ids.contains(&s["id"])), "{name} on {}", s["id"]);
    }
}

/// The editor's frame read (`map_state_try`, `map_checks_try`): what the Godot editor calls
/// every frame.
fn frame_state(s: &Session) -> Option<Value> {
    s.map_state_try()
}

/// A frame read again until another holder (the loop's command point) lets it through: bounded.
fn frame_read_until_free(s: &Session, read: impl Fn(&Session) -> Option<Value>) -> Value {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(v) = read(s) {
            return v;
        }
        assert!(Instant::now() < deadline, "the editor stayed locked with no writer holding it");
        std::thread::yield_now();
    }
}

/// Review finding 5 (2026-11-26): a command point holds the editor while it rebuilds the
/// heightmap over every column; the frame's read must not wait for it, and must read the
/// writer's work once it lets go.
#[test]
fn a_held_editor_never_delays_the_frame_read_and_its_work_shows_once_released() {
    let s = session();
    assert_eq!(reply(&s, s.install_editor(tiny())).unwrap()["ok"], true);
    let before = frame_read_until_free(&s, frame_state);
    assert_ne!(before["label"], "Rebuilt heights");
    let editor = s.editor.clone();
    let (held_tx, held_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let writer = std::thread::spawn(move || {
        let mut e = lock(&editor);
        e.label = "Rebuilt heights".into();
        held_tx.send(()).unwrap();
        // Bounded: a reader that waits for the lock is let through after 3 s, and fails below.
        let _ = release_rx.recv_timeout(Duration::from_secs(3));
    });
    held_rx.recv_timeout(Duration::from_secs(5)).expect("the writer took the editor");
    let at = Instant::now();
    let state = frame_state(&s);
    let checks = s.map_checks_try();
    let waited = at.elapsed();
    release_tx.send(()).unwrap();
    writer.join().unwrap();
    assert!(waited < Duration::from_millis(500), "the frame's reads waited {waited:?} for the writer");
    assert!(state.is_none() && checks.is_none(), "a held editor gives the frame nothing new to read");
    let after = frame_read_until_free(&s, frame_state);
    assert_eq!(after["label"], "Rebuilt heights", "the writer's work shows once it is done");
    assert!(frame_read_until_free(&s, |s| s.map_checks_try())["rows"].is_array());
}

/// Review follow-up (2026-11-26): the editor's other two reads, the top-down picture's heightmap
/// and the Life page's entries, must not wait for a command point holding the editor either
/// (the heightmap rebuild holds it over every column), and must read the writer's work, with
/// the heightmap's own `t`, once it lets go.
#[test]
fn a_held_editor_never_delays_the_heightmap_or_entries_read() {
    let s = session();
    assert_eq!(reply(&s, s.install_editor(tiny())).unwrap()["ok"], true);
    let filter = json!({"offset": 0, "limit": 10});
    let before = frame_read_until_free(&s, |s| s.map_life_entries_try(&filter));
    assert!(before["total"].is_u64(), "an entries page: {before}");
    let editor = s.editor.clone();
    let (held_tx, held_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let writer = std::thread::spawn(move || {
        let mut e = lock(&editor);
        // The writer's work: a heightmap made at a new terrain revision (as the rebuild does).
        let t = e.revisions.t + 1000;
        e.revisions.t = t;
        e.heights.t = Some(t);
        held_tx.send(t).unwrap();
        // Bounded: a reader that waits for the lock is let through after 3 s, and fails below.
        let _ = release_rx.recv_timeout(Duration::from_secs(3));
    });
    let t = held_rx.recv_timeout(Duration::from_secs(5)).expect("the writer took the editor");
    let at = Instant::now();
    let heights = s.map_heightmap_try();
    let entries = s.map_life_entries_try(&filter);
    let waited = at.elapsed();
    release_tx.send(()).unwrap();
    writer.join().unwrap();
    assert!(waited < Duration::from_millis(500), "the frame's reads waited {waited:?} for the writer");
    assert!(heights.is_none() && entries.is_none(), "a held editor gives the frame nothing new to read");
    let deadline = Instant::now() + Duration::from_secs(2);
    let h = loop {
        if let Some(h) = s.map_heightmap_try() {
            break h.expect("the installed map has a heightmap");
        }
        assert!(Instant::now() < deadline, "the editor stayed locked with no writer holding it");
        std::thread::yield_now();
    };
    assert_eq!(h.t, t, "the heightmap read once the writer is done is the writer's, with its own t");
    let after = frame_read_until_free(&s, |s| s.map_life_entries_try(&filter));
    assert_eq!(after, s.map_life_entries(&filter), "a free frame read is the blocking read's value");
}

/// `map_state().checks.rev` moves exactly when what `map_checks()` reports does, so the editor
/// can fetch the rows only then; it never repeats across an editor clear.
#[test]
fn checks_rev_moves_with_the_rows_and_only_then() {
    let s = session();
    assert_eq!(reply(&s, s.install_editor(tiny())).unwrap()["ok"], true);
    let rev = |s: &Session| s.map_state()["checks"]["rev"].as_u64().expect("checks.rev");
    // The loop may still be running the first checks on the new map: compare a quiet editor.
    let held = lock(&s.editor);
    let quiet = held.checks.summary()["rev"].clone();
    assert_eq!(held.checks.summary()["rev"], quiet, "reading changes nothing");
    drop(held);
    let a = {
        let mut e = lock(&s.editor);
        let r = e.revisions;
        let row = cubarium_voxel_sim::found::checks::CheckRow {
            tier: cubarium_voxel_sim::found::checks::Tier::Quick,
            check: "review_probe".into(),
            group: cubarium_voxel_sim::found::checks::Group::Expectations,
            message: "a probe row".into(),
            at: None,
            subject: None,
        };
        e.checks.set_op_rows("review_probe", vec![row], r, 0);
        e.checks.summary()["rev"].as_u64().unwrap()
    };
    assert_ne!(json!(a), quiet, "new rows move the rev");
    assert!(s.map_checks()["rows"].as_array().unwrap().iter().any(|r| r["check"] == "review_probe"));
    lock(&s.editor).clear();
    assert_ne!(rev(&s), a, "a cleared editor's rev is new");
}
