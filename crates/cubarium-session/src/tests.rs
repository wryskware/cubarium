//! Mechanisms only, on tiny founded worlds: no pinned numbers, no tuned values, nothing
//! past a few hundred ticks.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cubarium_observatory::Command;
use serde_json::{Value, json};

use crate::feed::{CHUNK, CHUNK_CELLS, View};
use crate::session::prepare_new;
use crate::{Session, SessionOptions, SimParams, WorldSpec, store};

/// This crate's directory: the running checkout's when cargo set `CARGO_MANIFEST_DIR` at
/// run time (`cargo test`, `cargo nextest`, `cargo run`), else the one it was built in. A
/// test binary cargo did not rebuild keeps the baked path of an older checkout, which may
/// be gone.
fn manifest_dir() -> std::path::PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")))
}

/// A scratch directory of the test's own, removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "cubarium-session-{tag}-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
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

/// A tiny world's config file: a 32 x 24 x 4 strip at 0.25 m, with a lake gate that
/// passes anything and a one-second opening shower, so founding is quick.
fn tiny_config(dir: &Path) -> PathBuf {
    let path = dir.join("tiny.toml");
    std::fs::write(
        &path,
        "tilt_degrees = 30.0 # a presentation key: the session ignores it\n\
         threads = 2\n\
         [world]\nwidth = 32\nheight = 24\ndepth = 4\nvoxel_m = 0.25\n\
         [world.landform]\npreset = \"default\"\n\
         [world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n\
         [world.climate]\nopening_min_s = 1.0\n\
         [world.founding]\nwater_preroll = \"simulate\" # a mechanism fixture, founded as before FOUNDING-FAST-B\n",
    )
    .unwrap();
    path
}

fn spec(dir: &Path, seed: u64) -> WorldSpec {
    WorldSpec { config: Some(tiny_config(dir)), seed: Some(seed), ..WorldSpec::default() }
}

fn options() -> SessionOptions {
    SessionOptions { exec: SimParams { threads: 2, ..SimParams::default() }, ..SessionOptions::default() }
}

/// A session running a freshly founded tiny world, and its scratch directory.
fn running(tag: &str) -> (Session, Scratch) {
    let scratch = Scratch::new(tag);
    let s = spec(&scratch.0, 5);
    let prepared = prepare_new(&s.sim_params().unwrap(), &s).expect("a tiny world founds");
    let session = Session::new(options());
    session.install(prepared);
    wait(&session, "the world is installed", |st| st.running && st.generation == 1);
    (session, scratch)
}

fn wait(session: &Session, what: &str, until: impl Fn(&crate::Status) -> bool) -> crate::Status {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let st = session.status();
        if until(&st) {
            return st;
        }
        assert!(Instant::now() < deadline, "timed out waiting until {what}: {st:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn pause(session: &Session) -> u64 {
    session.command(Command::Pause);
    wait(session, "paused", |st| st.paused).tick
}

/// The first view of the current generation (the reset may still be in flight).
fn take_current(session: &Session) -> View {
    let generation = session.status().generation;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let v = session.take_view();
        if v.generation == generation {
            return v;
        }
        assert!(Instant::now() < deadline, "no view of generation {generation}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The material byte of cell `(x, y, z)` in the chunks of `view`, if its chunk is there.
fn material_in(view: &View, (x, y, z): (u32, u32, u32)) -> Option<u8> {
    let at = [x / CHUNK, y / CHUNK, z / CHUNK];
    let c = view.chunks.iter().find(|c| c.at == at)?;
    let (lx, ly, lz) = ((x % CHUNK) as usize, (y % CHUNK) as usize, (z % CHUNK) as usize);
    Some(c.bytes[(lz * CHUNK as usize + ly) * CHUNK as usize + lx])
}

/// Air cells of the world in a full view, one per distinct chunk, at most `n`.
fn air_cells(view: &View, n: usize) -> Vec<(u32, u32, u32)> {
    let [w, h, d] = view.dims;
    let mut out: Vec<(u32, u32, u32)> = Vec::new();
    for y in (0..h).rev() {
        for z in 0..d {
            for x in 0..w {
                if material_in(view, (x, y, z)) == Some(0)
                    && !out.iter().any(|o| [o.0 / CHUNK, o.1 / CHUNK, o.2 / CHUNK] == [x / CHUNK, y / CHUNK, z / CHUNK])
                {
                    out.push((x, y, z));
                    if out.len() == n {
                        return out;
                    }
                }
            }
        }
    }
    out
}

/// Takes views until `pred` holds over everything taken since the call, or panics.
fn take_until(session: &Session, what: &str, pred: impl Fn(&[View]) -> bool) -> Vec<View> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut taken = Vec::new();
    loop {
        taken.push(session.take_view());
        if pred(&taken) {
            return taken;
        }
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn counts(meta_or_pops: &Value, key: &str) -> Vec<(String, u64)> {
    meta_or_pops[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| match row {
            Value::Array(pair) => (pair[0].as_str().unwrap().to_string(), pair[1].as_u64().unwrap()),
            obj => (
                obj["species"].as_str().unwrap().to_string(),
                obj.get("alive").or(obj.get("stands")).and_then(Value::as_u64).unwrap(),
            ),
        })
        .collect()
}

#[test]
fn pause_stops_ticks() {
    let (session, _dir) = running("pause");
    session.console("speed 8");
    let before = session.status().tick;
    wait(&session, "the world ticks", |st| st.tick > before);
    let at = pause(&session);
    // Anything already due when the pause landed has landed by now.
    std::thread::sleep(Duration::from_millis(100));
    let at = session.status().tick.max(at);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(session.status().tick, at, "a paused world does not tick");
}

#[test]
fn step_n_while_paused_advances_exactly_n_ticks() {
    let (session, _dir) = running("step");
    pause(&session);
    std::thread::sleep(Duration::from_millis(100));
    let t0 = session.status().tick;
    session.command(Command::Step(5));
    wait(&session, "five steps", |st| st.tick >= t0 + 5);
    std::thread::sleep(Duration::from_millis(300));
    let st = session.status();
    assert_eq!(st.tick, t0 + 5, "exactly the steps asked for");
    assert!(st.paused, "stepping leaves it paused");
}

#[test]
fn save_then_load_gives_back_the_tick_and_the_species_counts() {
    let (session, dir) = running("roundtrip");
    session.console("speed 4");
    let before = session.status().tick;
    wait(&session, "the world ticks", |st| st.tick > before);
    pause(&session);
    std::thread::sleep(Duration::from_millis(100));
    let save = dir.0.join("slot");
    let meta = session.save_blocking(&save, Duration::from_secs(30)).expect("saves");
    let meta_json = serde_json::to_value(&meta).unwrap();
    assert_eq!(meta.tick, session.status().tick, "the save is of the world as it stood");
    // Move on, then come back.
    session.command(Command::Step(3));
    wait(&session, "three more steps", |st| st.tick == meta.tick + 3);
    let generation = session.status().generation;
    session.load_blocking(&save, Duration::from_secs(30)).expect("loads");
    let st = wait(&session, "the loaded world is installed", |st| st.generation > generation);
    assert_eq!(st.tick, meta.tick, "the tick the save was made at");
    assert!(st.paused, "loaded over a paused world, it stays paused");
    // The first publication of the loaded world.
    let deadline = Instant::now() + Duration::from_secs(10);
    let pops = loop {
        if let Ok(snap) = session.query("snapshot", &json!({}))
            && snap["summary"]["tick"].as_u64() == Some(meta.tick)
        {
            break snap["populations"].clone();
        }
        assert!(Instant::now() < deadline, "no publication of the loaded world");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(counts(&pops, "animals"), counts(&meta_json, "animals"));
    assert_eq!(counts(&pops, "plants"), counts(&meta_json, "plants"));
}

#[test]
fn a_save_from_another_version_is_refused_with_a_plain_error() {
    let (session, dir) = running("schema");
    pause(&session);
    let save = dir.0.join("slot");
    session.save_blocking(&save, Duration::from_secs(30)).expect("saves");

    // Its metadata says another schema.
    let meta_path = save.join(store::META_FILE);
    let mut meta: Value = serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    let real = meta["schema"]["world"].as_u64().unwrap();
    meta["schema"]["world"] = json!(real + 1000);
    std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
    let generation = session.status().generation;
    let err = session.load_blocking(&save, Duration::from_secs(30)).expect_err("refused");
    assert!(err.contains("another version"), "{err}");
    assert_eq!(session.status().generation, generation, "the running world is kept");

    // No metadata, and the world file itself is of another schema.
    std::fs::remove_file(&meta_path).unwrap();
    let world = std::fs::read_dir(&save)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "voxel"))
        .unwrap();
    // A later build writes a named envelope (world schema 30 on); a positional tag of more
    // than one byte was never written, so it would be damage, not another version.
    let bytes = cubarium_voxel::statecodec::encode(&json!({ "schema": real + 1000, "world": {} }));
    std::fs::write(&world, bytes).unwrap();
    let err = session.load_blocking(&save, Duration::from_secs(30)).expect_err("refused");
    assert!(err.contains("another version"), "{err}");
    // The reply came straight from the loop; the notice travels through the reader's hub.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !session.take_notices().iter().any(|n| n.kind == "load_failed") {
        assert!(Instant::now() < deadline, "the refusal is told to the reader");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A world's home is where it was last loaded from or saved into through the session: a
/// founded world has none, a refused load or a console save does not move it, and
/// another world installed, or the world closed, drops it.
#[test]
fn the_home_follows_the_worlds_own_loads_and_saves() {
    let (session, dir) = running("home");
    pause(&session);
    assert_eq!(session.home(), None, "a founded world has no home");
    let (a, b) = (dir.0.join("a"), dir.0.join("b"));
    session.save_blocking(&a, Duration::from_secs(30)).expect("saves");
    assert_eq!(session.home(), Some(a.clone()), "saved into a");
    session.save_blocking(&b, Duration::from_secs(30)).expect("saves");
    assert_eq!(session.stopper().home(), Some(b.clone()), "saved into b, read through the stopper");

    session.console(&format!("save {}", dir.0.join("console").display()));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !dir.0.join("console").join(store::META_FILE).exists() || session.status().saving {
        assert!(Instant::now() < deadline, "the console save is written");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(session.home(), Some(b.clone()), "a console save is not a home");

    let missing = dir.0.join("missing");
    session.load_blocking(&missing, Duration::from_secs(30)).expect_err("nothing to load");
    assert_eq!(session.home(), Some(b.clone()), "a refused load keeps the home");

    let generation = session.status().generation;
    session.load_blocking(&a, Duration::from_secs(30)).expect("loads");
    wait(&session, "the load is installed", |st| st.generation > generation);
    assert_eq!(session.home(), Some(a.clone()), "loaded from a");

    let s = spec(&dir.0, 6);
    session.install(prepare_new(&s.sim_params().unwrap(), &s).expect("founds"));
    wait(&session, "the new world is installed", |st| st.generation > generation + 1);
    assert_eq!(session.home(), None, "a newly founded world has no home");

    session.load_blocking(&a, Duration::from_secs(30)).expect("loads");
    assert_eq!(session.home(), Some(a.clone()));
    session.close();
    wait(&session, "closed", |st| !st.running);
    assert_eq!(session.home(), None, "no world, no home");
}

#[test]
fn the_metadata_is_read_without_loading_the_world() {
    let (session, dir) = running("meta");
    pause(&session);
    let saves = dir.0.join("saves");
    let slot = saves.join("one");
    let meta = session.save_blocking(&slot, Duration::from_secs(30)).expect("saves");
    // The world file is gone: what is read is the metadata alone.
    for p in std::fs::read_dir(&slot).unwrap().flatten().map(|e| e.path()) {
        if p.extension().is_some_and(|e| e == "voxel") {
            std::fs::write(&p, b"not a world").unwrap();
        }
    }
    let read = store::read_meta(&slot).expect("reads");
    assert_eq!(read, meta);
    let st = session.status();
    assert_eq!(read.size, [32, 24, 4]);
    assert_eq!(read.tick, st.tick);
    assert!(!read.animals.is_empty() && !read.plants.is_empty(), "species are listed");

    // A slot list shows it, and marks one of another version as not loadable.
    let other = saves.join("two");
    std::fs::create_dir_all(&other).unwrap();
    let mut old = serde_json::to_value(&meta).unwrap();
    old["schema"]["flora"] = json!(0);
    std::fs::write(other.join(store::META_FILE), serde_json::to_vec(&old).unwrap()).unwrap();
    std::fs::write(other.join("world-1.voxel"), b"").unwrap();
    let slots = store::list_saves(&saves);
    let one = slots.iter().find(|s| s.name == "one").expect("listed");
    assert!(one.loadable && one.meta.as_ref() == Some(&meta));
    let two = slots.iter().find(|s| s.name == "two").expect("listed");
    assert!(!two.loadable);
    assert!(two.problem.as_deref().is_some_and(|p| p.contains("another version")), "{:?}", two.problem);
    let via_query = session.query("saves", &json!({ "dir": saves.display().to_string() })).unwrap();
    assert_eq!(via_query.as_array().map(Vec::len), Some(2));
}

/// Every candidate settled (ready, failed or cancelled), within `secs`.
fn settled(session: &Session, secs: u64) -> Vec<crate::CandidateInfo> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let infos = session.candidates();
        if !infos.is_empty() && infos.iter().all(|c| c.state != "generating") {
            return infos;
        }
        assert!(Instant::now() < deadline, "the candidates did not settle in time: {infos:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The founding ended (any state but `founding`), within `secs`.
fn founded(session: &Session, secs: u64) -> crate::FoundingInfo {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let f = session.founding();
        if f.state != "founding" {
            return f;
        }
        assert!(Instant::now() < deadline, "the founding did not end in time: {f:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn no_workers(session: &Session) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while session.workers() > 0 {
        assert!(Instant::now() < deadline, "{} workers still running", session.workers());
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The material planes of a whole view, chunk by chunk (water left out).
fn materials(view: &View) -> Vec<([u32; 3], Vec<u8>)> {
    let mut out: Vec<([u32; 3], Vec<u8>)> =
        view.chunks.iter().map(|c| (c.at, c.bytes[..CHUNK_CELLS].to_vec())).collect();
    out.sort_by_key(|(at, _)| *at);
    out
}

fn options_judged(accept: fn(&cubarium_voxel_sim::habitat::Seeded) -> bool, tries: usize) -> SessionOptions {
    SessionOptions { accept: Some(accept), placement_tries: tries, ..options() }
}

/// **Candidates are bare terrains**: drawn side by side, nothing on them founded and
/// nothing running, each its own world with the seed it was asked for, its terrain hash
/// and the feasibility check's verdict.
#[test]
fn terrain_candidates_are_drawn_without_founding() {
    let scratch = Scratch::new("candidates");
    let session = Session::new(options());
    session.generate_candidates(&spec(&scratch.0, 21), 2).expect("starts");
    let infos = settled(&session, 120);
    assert!(infos.iter().all(|c| c.state == "ready"), "{infos:?}");
    assert_eq!(session.status().generation, 0, "nothing runs before a pick");
    let seeds: Vec<Option<u64>> = infos.iter().map(|c| c.seed).collect();
    assert_eq!(seeds, vec![Some(21), Some(22)]);
    for c in &infos {
        let pops = serde_json::to_value(c.populations.as_ref().expect("populations")).unwrap();
        let counted = |key: &str, field: &str| -> u64 {
            pops[key].as_array().map_or(0, |a| a.iter().map(|x| x[field].as_u64().unwrap_or(0)).sum())
        };
        assert_eq!(counted("animals", "alive") + counted("animals", "eggs"), 0, "no animal on a terrain: {pops}");
        assert_eq!(counted("plants", "stands"), 0, "no plant on a terrain: {pops}");
        assert!(c.terrain.is_some() && c.feasible.is_some(), "{c:?}");
    }
    let (a, b) = (session.candidate_view(0).unwrap(), session.candidate_view(1).unwrap());
    assert!(a.full && b.full);
    assert_ne!(materials(&a), materials(&b), "two seeds, two terrains");
    assert!(a.frame.as_ref().is_some_and(|f| f.animals.ids.is_empty() && f.plants.ids.is_empty()));
    no_workers(&session);
}

/// **A renderer reading a candidate holds its world, not the candidate list**: while a
/// reader is inside [`crate::CandidateSource::with`] (a thumbnail's renderer opening and
/// packing it, which takes seconds on a wide world), the picker's `candidates()` and a new
/// batch both go through, and the world handed out stays whole after the list moves on.
#[test]
fn a_candidate_reader_never_holds_the_list() {
    let scratch = Scratch::new("reader");
    let session = std::sync::Arc::new(Session::new(options()));
    session.generate_candidates(&spec(&scratch.0, 21), 1).expect("starts");
    assert_eq!(settled(&session, 120)[0].state, "ready");
    assert!(session.candidate_ready(0) && !session.candidate_ready(1));
    let source = session.candidate_source();
    let held = source.get(0).expect("a ready candidate's world");
    let (w, h, d) = (held.world.config().width, held.world.config().height, held.world.config().depth);
    let other = scratch.0.clone();
    let answered = source
        .with(0, |world, _, _| {
            // From another thread, as the picker polls on Godot's: it must not wait for us.
            let (tx, rx) = std::sync::mpsc::channel();
            let s = session.clone();
            let t = std::thread::spawn(move || {
                let listed = s.candidates().len();
                let batch = s.generate_candidates(&spec(&other, 31), 2);
                let _ = tx.send((listed, batch));
            });
            (rx.recv_timeout(Duration::from_secs(30)), t, world.config().width)
        })
        .expect("the candidate is ready");
    let (got, t, width) = answered;
    t.join().unwrap();
    let (listed, batch) = got.expect("candidates() and a new batch went through while a reader held a world");
    assert_eq!((listed, width), (1, w));
    assert!(batch.is_ok(), "{batch:?}");
    // The new batch replaced the list; the world handed out before is still the whole one.
    assert_eq!(session.candidates().len(), 2);
    assert_eq!(held.world.view().material.len(), (w * h * d) as usize);
    session.cancel();
    no_workers(&session);
}

/// **Founding the picked terrain keeps it**: the founded, running world has the
/// candidate's terrain (hash and material, chunk for chunk), the founding is told
/// through its stages to `done`, and the other candidates are dropped once it runs.
#[test]
fn founding_the_picked_candidate_keeps_its_terrain() {
    let scratch = Scratch::new("found");
    let session = Session::new(options_judged(|_| true, 3));
    session.generate_candidates(&spec(&scratch.0, 21), 2).expect("starts");
    let infos = settled(&session, 120);
    let before = materials(&session.candidate_view(1).unwrap());
    session.promote(1).expect("founding starts");
    assert!(session.promote(0).is_err(), "one founding at a time");
    let mut phases: Vec<String> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(120);
    let f = loop {
        let f = session.founding();
        if !f.phase.is_empty() && phases.last() != Some(&f.phase) {
            phases.push(f.phase.clone());
        }
        assert!((0.0..=1.0).contains(&f.progress), "{f:?}");
        if f.state != "founding" {
            break f;
        }
        assert!(Instant::now() < deadline, "the founding did not end: {f:?}");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(f.state, "done", "{f:?}");
    assert_eq!(f.terrain, infos[1].terrain, "the founded world's terrain hash is the candidate's");
    assert_eq!(f.attempt, 1);
    // The polled phases can skip a stage that ends between two reads; `told` keeps them all.
    assert!(f.told.len() > 1 && f.told.last().map(String::as_str) == Some("starting"), "the stages were told: {:?} (polled {phases:?})", f.told);
    wait(&session, "the founded world runs", |st| st.running && st.generation == 1);
    assert!(session.candidates().is_empty(), "the candidates are dropped");
    let after = materials(&take_current(&session));
    assert_eq!(before, after, "the running world's terrain is the candidate's, chunk for chunk");
    no_workers(&session);
}

/// **A refused placement is retried on the same terrain, then reported**: every try
/// refused, the founding fails with a plain message after the tries it was given, the
/// candidates stay to pick from, and nothing is installed.
#[test]
fn a_refused_founding_retries_on_the_same_terrain_and_reports() {
    let scratch = Scratch::new("refused");
    let session = Session::new(options_judged(|_| false, 2));
    session.generate_candidates(&spec(&scratch.0, 21), 1).expect("starts");
    let infos = settled(&session, 120);
    session.promote(0).expect("founding starts");
    let f = founded(&session, 120);
    assert_eq!(f.state, "failed", "{f:?}");
    assert_eq!((f.attempt, f.attempts), (2, 2), "both tries made: {f:?}");
    assert!(f.error.as_deref().is_some_and(|e| e.contains("terrain")), "{f:?}");
    assert_eq!(f.terrain, infos[0].terrain, "on the candidate's terrain");
    assert_eq!(session.candidates().len(), 1, "the candidate stays");
    assert_eq!(session.candidates()[0].terrain, infos[0].terrain, "unchanged");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(session.status().generation, 0, "nothing was installed");
    no_workers(&session);
}

/// **Cancel stops both**: candidates still being drawn (a spec no terrain can host, with
/// draws to spare, so they would go on) become `cancelled` and their threads end; a
/// founding in flight becomes `cancelled` at once, installs nothing, and its thread ends.
#[test]
fn cancel_stops_the_draws_and_the_founding() {
    let scratch = Scratch::new("cancel");
    let session = Session::new(SessionOptions { terrain_tries: 100_000, ..options() });
    let hopeless = WorldSpec {
        config: Some(tiny_config(&scratch.0)),
        seed: None,
        // The founders placed at founding (by name, ARRIVAL-2), so their count can refuse a
        // draw: arrival by capacity places none and would refuse nothing.
        sets: vec!["fauna.founding.arrival.mode=at_founding".into(), "fauna.founders.frondgrazer.founding_count=100000".into()],
        ..WorldSpec::default()
    };
    session.generate_candidates(&hopeless, 2).expect("starts");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(session.workers(), 2, "both still drawing");
    session.cancel();
    assert!(session.candidates().iter().all(|c| c.state == "cancelled"), "{:?}", session.candidates());
    no_workers(&session);

    // The founding's verdict waits for the test, so the cancel lands mid-founding.
    static RELEASED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    fn held(_: &cubarium_voxel_sim::habitat::Seeded) -> bool {
        while !RELEASED.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    }
    let session = Session::new(options_judged(held, 3));
    session.generate_candidates(&spec(&scratch.0, 21), 1).expect("starts");
    settled(&session, 120);
    session.promote(0).expect("founding starts");
    let deadline = Instant::now() + Duration::from_secs(60);
    while session.founding().phase != "placing" {
        assert!(Instant::now() < deadline, "the founding never reached its verdict: {:?}", session.founding());
        std::thread::sleep(Duration::from_millis(5));
    }
    session.cancel();
    assert_eq!(session.founding().state, "cancelled", "cancelled at once");
    RELEASED.store(true, std::sync::atomic::Ordering::SeqCst);
    no_workers(&session);
    assert_eq!(session.founding().attempt, 1, "no further try was made");
    assert_eq!(session.founding().state, "cancelled", "it stays cancelled");
    assert_eq!(session.status().generation, 0, "nothing was installed");
    assert_eq!(session.candidates()[0].state, "ready", "a ready candidate stays");
}

/// **Stopping a session stops every thread it started** ([`crate::SessionStop`], what the
/// Godot extension does before its library is unloaded, and what a drop does): the loop
/// is joined, and draws still going and a founding in flight are cancelled and end on
/// their own without being waited for. A second stop finds nothing running.
#[test]
fn stopping_a_session_stops_its_draws_its_founding_and_its_loop() {
    let scratch = Scratch::new("stop");
    let session = Session::new(SessionOptions { terrain_tries: 100_000, ..options() });
    let hopeless = WorldSpec {
        config: Some(tiny_config(&scratch.0)),
        seed: None,
        // The founders placed at founding (by name, ARRIVAL-2), so their count can refuse a
        // draw: arrival by capacity places none and would refuse nothing.
        sets: vec!["fauna.founding.arrival.mode=at_founding".into(), "fauna.founders.frondgrazer.founding_count=100000".into()],
        ..WorldSpec::default()
    };
    session.generate_candidates(&hopeless, 2).expect("starts");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(session.workers(), 2, "both still drawing");
    let stop = session.stopper();
    assert!(stop.shutdown(), "it had threads to stop");
    no_workers(&session);
    assert!(!stop.shutdown(), "a second stop finds nothing running");
    assert!(stop.alive(), "the session itself is still there");
    drop(session);
    assert!(!stop.alive(), "and gone once dropped");

    // The founding's verdict waits for the test, so the stop lands mid-founding.
    static RELEASED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    fn held(_: &cubarium_voxel_sim::habitat::Seeded) -> bool {
        while !RELEASED.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        false
    }
    let session = Session::new(options_judged(held, 3));
    session.generate_candidates(&spec(&scratch.0, 21), 1).expect("starts");
    settled(&session, 120);
    session.promote(0).expect("founding starts");
    let deadline = Instant::now() + Duration::from_secs(60);
    while session.founding().phase != "placing" {
        assert!(Instant::now() < deadline, "the founding never reached its verdict: {:?}", session.founding());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(session.stopper().shutdown(), "it had threads to stop, and did not wait for the held founding");
    RELEASED.store(true, std::sync::atomic::Ordering::SeqCst);
    no_workers(&session);
    assert_eq!(session.founding().attempt, 1, "the cancelled founding made no further try");
}

/// **The water slider's mechanism**: a spec's `water_level_m` is the terrarium's water
/// table in the world it makes, the same seeds bring the same terrains back at another
/// level, and a landform with no water table refuses it.
#[test]
fn a_water_level_is_the_terrariums_and_seeds_bring_terrains_back() {
    let scratch = Scratch::new("water");
    let path = scratch.0.join("terrarium.toml");
    std::fs::write(
        &path,
        "threads = 2\n[world]\nwidth = 64\nheight = 32\ndepth = 12\nvoxel_m = 0.125\n\
         [world.landform]\npreset = \"terrarium\"\nwater_level_m = 0.375\n\
         [world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n",
    )
    .unwrap();
    let at = |level: Option<f64>| WorldSpec { config: Some(path.clone()), water_level_m: level, empty: true, ..WorldSpec::default() };
    let level_of = |spec: &WorldSpec| match spec.sim_params().unwrap().world.landform {
        cubarium_voxel::Landform::Terrarium(t) => t.water_level_m,
        _ => panic!("a terrarium"),
    };
    assert_eq!(level_of(&at(None)), 0.375, "the file's own");
    for (_, m) in crate::params::WATER_LEVELS {
        assert_eq!(level_of(&at(Some(m))), m);
    }
    let info = Session::new(options()).query("spec", &serde_json::to_value(at(None)).unwrap()).unwrap();
    assert_eq!(info["landform"], "terrarium");
    assert_eq!(info["water_level_m"], 0.375);
    let staged = WorldSpec { water_level_m: Some(0.75), ..spec(&scratch.0, 1) };
    assert!(staged.sim_params().is_err(), "a staged ring has no water table");

    let session = Session::new(options());
    session.generate_candidates(&at(Some(0.375)), 2).expect("starts");
    let low = settled(&session, 120);
    let seeds: Vec<Option<u64>> = low.iter().map(|c| c.seed).collect();
    assert!(seeds.iter().all(Option::is_some), "{low:?}");
    session.generate_candidates_seeded(&at(Some(1.125)), &seeds).expect("starts");
    let high = settled(&session, 120);
    assert_eq!(high.iter().map(|c| c.seed).collect::<Vec<_>>(), seeds, "the same terrains back");
    no_workers(&session);
}

/// The new-world picker's load, in one process: candidates drawn side by side on the
/// shared water pool (worlds of 512 columns and more step water on it), each with seeds
/// drawn rather than asked and more frondgrazer founders than a small world can place, so
/// the feasibility check refuses every draw and each candidate fails after its draws (the
/// path the app was on when it died on 2026-10-08); and a second batch of a different size
/// started while the first is still drawing. Nothing crashes, and every candidate of the
/// batch that counts settles with the refusal said plainly.
#[test]
fn candidates_of_two_sizes_drawn_side_by_side_through_refusals() {
    let scratch = Scratch::new("candidates-drawn");
    let session = Session::new(SessionOptions { terrain_tries: 4, ..options() });
    let drawn = |size: [u32; 3]| WorldSpec {
        config: Some(tiny_config(&scratch.0)),
        size: Some(size),
        seed: None,
        // The founders placed at founding (by name, ARRIVAL-2), so their count can refuse a
        // draw: arrival by capacity places none and would refuse nothing.
        sets: vec!["fauna.founding.arrival.mode=at_founding".into(), "fauna.founders.frondgrazer.founding_count=100000".into()],
        ..WorldSpec::default()
    };
    session.generate_candidates(&drawn([64, 24, 8]), 4).expect("starts");
    session.generate_candidates(&drawn([96, 20, 6]), 4).expect("starts");
    let infos = settled(&session, 240);
    assert_eq!(infos.len(), 4);
    for c in &infos {
        assert_eq!(c.state, "failed", "{c:?}");
        assert!(c.error.as_deref().is_some_and(|e| e.contains("can't be placed")), "{c:?}");
    }
    no_workers(&session);
}

#[test]
fn a_changed_voxel_appears_in_the_next_view() {
    let (session, _dir) = running("voxel");
    pause(&session);
    let first = take_current(&session);
    let cell = air_cells(&first, 1)[0];
    session.console(&format!("m {} {} {} rock", cell.0, cell.1, cell.2));
    take_until(&session, "the edit is in a view", |views| {
        views.iter().any(|v| material_in(v, cell) == Some(2))
    });
}

#[test]
fn two_ticks_without_a_take_accumulate_both_changes() {
    let (session, _dir) = running("union");
    pause(&session);
    let first = take_current(&session);
    let cells = air_cells(&first, 2);
    assert_eq!(cells.len(), 2, "two air cells in two chunks");
    let t0 = session.status().tick;
    session.console(&format!("m {} {} {} rock", cells[0].0, cells[0].1, cells[0].2));
    session.command(Command::Step(1));
    wait(&session, "the first tick", |st| st.tick == t0 + 1);
    session.console(&format!("m {} {} {} rock", cells[1].0, cells[1].1, cells[1].2));
    session.command(Command::Step(1));
    wait(&session, "the second tick", |st| st.tick == t0 + 2);
    // Once the second tick's feed has reached the hub, take once.
    let deadline = Instant::now() + Duration::from_secs(10);
    while session.pending_frame_tick() != Some(t0 + 2) {
        assert!(Instant::now() < deadline, "the second tick's feed never arrived");
        std::thread::sleep(Duration::from_millis(5));
    }
    let v = session.take_view();
    assert_eq!(material_in(&v, cells[0]), Some(2), "the first tick's change");
    assert_eq!(material_in(&v, cells[1]), Some(2), "the second tick's change");
}

#[test]
fn the_first_take_after_a_load_returns_every_chunk() {
    let (session, dir) = running("full");
    pause(&session);
    let save = dir.0.join("slot");
    session.save_blocking(&save, Duration::from_secs(30)).expect("saves");
    // Drain whatever is pending, so only the load can fill the next take.
    let before = take_current(&session);
    session.load_blocking(&save, Duration::from_secs(30)).expect("loads");
    let v = take_current(&session);
    let [cx, cy, cz] = v.chunk_dims;
    assert!(v.full);
    assert_eq!(v.chunks.len(), (cx * cy * cz) as usize, "every chunk");
    assert!(v.chunks.iter().all(|c| c.bytes.len() == 3 * CHUNK_CELLS));
    assert!(v.frame.is_some(), "and the organisms");
    assert_eq!(
        v.chunks.iter().map(|c| (&c.at, &c.marks, &c.vines)).collect::<Vec<_>>(),
        before.chunks.iter().map(|c| (&c.at, &c.marks, &c.vines)).collect::<Vec<_>>(),
        "full surface replacement lists travel with the reset"
    );
    assert_eq!(v.frame.as_ref().unwrap().carcasses, before.frame.as_ref().unwrap().carcasses);
    let next = session.take_view();
    assert!(!next.full && next.chunks.len() < v.chunks.len(), "only the first take is whole");
}

#[test]
fn a_slow_reader_never_blocks_a_tick() {
    let (session, _dir) = running("slow");
    session.console("speed 4");
    let before = session.status().stepped;
    wait(&session, "the world ticks", |st| st.stepped > before);
    let session = std::sync::Arc::new(session);
    let reader = {
        let s = session.clone();
        std::thread::spawn(move || s.hold_hub_for(Duration::from_millis(800)))
    };
    // The reader now holds the hub; the loop goes on stepping.
    std::thread::sleep(Duration::from_millis(100));
    let during = session.status().stepped;
    std::thread::sleep(Duration::from_millis(500));
    let after = session.status().stepped;
    assert!(!reader.is_finished(), "the reader was still holding the hub");
    assert!(after > during, "ticks went on while the reader held the hub ({during} -> {after})");
    reader.join().unwrap();
    // And what was produced meanwhile reaches the reader once it lets go.
    let v = session.take_view();
    assert!(v.frame.is_some());
}

#[test]
fn a_spec_with_an_unknown_field_is_refused() {
    let bad: Result<WorldSpec, _> = serde_json::from_value(json!({ "sise": [1, 2, 3] }));
    assert!(bad.is_err());
    let scratch = Scratch::new("spec");
    let path = scratch.0.join("bad.toml");
    std::fs::write(&path, "[world]\nwidht = 4\n").unwrap();
    let spec = WorldSpec { config: Some(path), ..WorldSpec::default() };
    assert!(spec.sim_params().is_err(), "a misspelt [world] key is an error");
}

/// The shipped terrarium configs give a session its parameter set: the simulation half,
/// the presentation keys left to the binary.
#[test]
fn the_shipped_terrarium_configs_give_a_parameter_set() {
    let repo = manifest_dir().join("../..");
    for file in [
        "config/desktop/terrarium.toml",
        "config/desktop/terrarium-d72.toml",
        "config/desktop/terrarium-d96.toml",
        "config/desktop/terrarium-wide.toml",
        "config/voidrunner/terrarium.toml",
    ] {
        let spec = WorldSpec { config: Some(repo.join(file)), ..WorldSpec::default() };
        let params = spec.sim_params().unwrap_or_else(|e| panic!("{file}: {e:#}"));
        params.resolve_sets(&[]).unwrap_or_else(|e| panic!("{file}: {e:#}"));
    }
}

/// MEAT-VH (web-solve-c, Wrysk 2026-11-03: "set the new numbers as defaults"): the shipped
/// wide terrarium founds its meat eaters and the Veilhound on the solver's numbers, so no
/// config override masks the code default.
#[test]
fn the_wide_terrarium_founds_the_meat_and_veilhound_defaults() {
    use cubarium_voxel_fauna::{Food, Founder};
    let file = manifest_dir().join("../../config/desktop/terrarium-wide.toml");
    let spec = WorldSpec { config: Some(file), ..WorldSpec::default() };
    let params = spec.sim_params().unwrap().resolve_sets(&[]).unwrap();
    let f = |w: Founder| params.fauna.founder(w);
    let def = cubarium_voxel_fauna::FaunaConfig::default();
    let carrion = Food::Carrion.index();
    let vh = f(Founder::Chorister);
    let def_vh = def.founder(Founder::Chorister);
    let checks = [
        ("veilhound gut.mass_exponent", vh.gut.mass_exponent, def_vh.gut.mass_exponent),
        ("veilhound pack.provision_rate_per_s", vh.pack.as_ref().unwrap().provision_rate_per_s, def_vh.pack.as_ref().unwrap().provision_rate_per_s),
        ("veilhound carrion yield", vh.yield_by_food[carrion], def_vh.yield_by_food[carrion]),
        ("lanternjaw carrion yield", f(Founder::Lanternjaw).yield_by_food[carrion], def.founder(Founder::Lanternjaw).yield_by_food[carrion]),
        ("littershredder carrion yield", f(Founder::Blind).yield_by_food[carrion], def.founder(Founder::Blind).yield_by_food[carrion]),
        ("seedporter carrion yield", f(Founder::Seedporter).yield_by_food[carrion], def.founder(Founder::Seedporter).yield_by_food[carrion]),
        ("seedporter larva yield", f(Founder::Seedporter).yield_by_food[Food::Larva.index()], def.founder(Founder::Seedporter).yield_by_food[Food::Larva.index()]),
    ];
    for (name, got, want) in checks {
        assert!((got / want - 1.0).abs() < 0.01, "{name}: {got}, want {want} within 1%");
    }
}

/// Every preset the `presets` query lists is one a spec can name: a world spec built on
/// each landform name and each climate name parses, and a name it does not list does not.
#[test]
fn every_listed_preset_is_one_a_spec_can_name() {
    let scratch = Scratch::new("presets");
    let session = Session::new(options());
    let table = session.query("presets", &Value::Null).expect("the presets query answers");
    let names = |key: &str| -> Vec<String> {
        table[key]
            .as_array()
            .unwrap_or_else(|| panic!("`{key}` is a list"))
            .iter()
            .map(|p| p["name"].as_str().expect("each preset has a name").to_string())
            .collect()
    };
    let (terrain, climate) = (names("terrain"), names("climate"));
    assert!(!terrain.is_empty() && !climate.is_empty());
    let base = tiny_config(&scratch.0);
    let with = |terrain: Option<&str>, climate: Option<&str>| WorldSpec {
        config: Some(base.clone()),
        terrain: terrain.map(String::from),
        climate: climate.map(String::from),
        ..WorldSpec::default()
    };
    for t in &terrain {
        let mut spec = with(Some(t), None);
        // A local graph has a physical footprint. Exercise each map at the extent
        // its picker metadata declares rather than forcing it into the tiny ring.
        if let Some(size) = table["terrain"].as_array().unwrap().iter()
            .find(|p| p["name"].as_str() == Some(t.as_str()))
            .and_then(|p| p["written_for"]["size"].as_array()) {
            spec.size = Some(std::array::from_fn(|i| size[i].as_u64().unwrap() as u32));
        }
        spec.sim_params().unwrap_or_else(|e| panic!("terrain {t}: {e:#}"));
    }
    for c in &climate {
        with(None, Some(c)).sim_params().unwrap_or_else(|e| panic!("climate {c}: {e:#}"));
    }
    let unlisted = "not-a-listed-preset";
    assert!(!terrain.iter().any(|t| t == unlisted));
    assert!(with(Some(unlisted), None).sim_params().is_err(), "an unlisted landform is refused");
    assert!(with(None, Some(unlisted)).sim_params().is_err(), "an unlisted climate is refused");
}

#[test]
fn a_hand_built_surface_and_carcass_survive_a_full_take_after_load() {
    use cubarium_voxel_flora::DepositKind;
    let scratch = Scratch::new("surfaces-load");
    let mut world = crate::feed_tests::world();
    let mut flora = crate::feed_tests::flora();
    crate::feed_tests::deposit(&mut flora, 20, DepositKind::DeadWood, 1.0);
    // REMAINS: a dead body is its record on the animal layer.
    let mut fauna = cubarium_voxel_fauna::Fauna::new(Default::default());
    fauna.lay_remains(cubarium_voxel_flora::Site { x: 3, y: 1, z: 1 }, cubarium_voxel_fauna::Founder::Browser, 1.0, 0.0, 0.25)
        .expect("a body is laid");
    crate::feed_tests::vine(&mut world, &mut flora);
    let session = Session::new(options());
    session.install(crate::Prepared { world, flora, fauna,
        exec: options().exec, label: "fixture".into() });
    wait(&session, "installed", |s| s.running);
    pause(&session);
    let before = take_current(&session);
    assert!(before.chunks.iter().any(|c| !c.marks.is_empty()));
    assert!(before.chunks.iter().any(|c| !c.vines.is_empty()));
    assert!(!before.frame.as_ref().unwrap().carcasses.ids.is_empty());
    let save = scratch.0.join("slot");
    session.save_blocking(&save, Duration::from_secs(30)).unwrap();
    session.load_blocking(&save, Duration::from_secs(30)).unwrap();
    let after = take_current(&session);
    assert!(after.full);
    assert!(after.generation > before.generation);
    assert_eq!(after.chunks.len(), before.chunks.len());
    for (a, b) in after.chunks.iter().zip(&before.chunks) {
        assert_eq!((&a.at, &a.marks, &a.vines), (&b.at, &b.marks, &b.vines));
    }
    assert_eq!(after.frame.as_ref().unwrap().carcasses, before.frame.as_ref().unwrap().carcasses);
}

/// Ticks between vitals rows in [`vitals_rows_cover_every_column_and_live_lineage`]: a
/// "minute" short enough to pass two boundaries in a few dozen ticks.
const VITALS_EVERY: u64 = 20;

#[test]
fn vitals_rows_cover_every_column_and_live_lineage() {
    let scratch = Scratch::new("vitals");
    let s = spec(&scratch.0, 5);
    let prepared = prepare_new(&s.sim_params().unwrap(), &s).expect("a tiny world founds");
    let cadence = cubarium_observatory::Cadence { paused_wall_s: 0.05, ..Default::default() };
    let session = Session::new(SessionOptions { vitals_every: Some(VITALS_EVERY), cadence, speed: 32.0, ..options() });
    session.install(prepared);
    let start = wait(&session, "the world is installed", |st| st.running && st.generation == 1).tick;
    // Three row intervals at speed, then paused on a boundary (steps run at the clock's
    // own pace, so only the few to the boundary are stepped).
    wait(&session, "three row intervals", |st| st.tick >= start + 3 * VITALS_EVERY);
    let at = pause(&session);
    std::thread::sleep(Duration::from_millis(50));
    let at = session.status().tick.max(at);
    let to_boundary = (VITALS_EVERY - at % VITALS_EVERY) % VITALS_EVERY;
    session.command(Command::Step(to_boundary as u32));
    let tick = wait(&session, "the steps to a boundary", |st| st.tick == at + to_boundary).tick;
    assert_eq!(tick % VITALS_EVERY, 0);

    // The loop stores the tick after it sends the boundary's row, but the reader thread files
    // the row, so a busy machine can show the tick a moment before the row (bounded wait).
    let boundary = tick as f64 / crate::vitals::VitalsRun::MINUTE as f64;
    let deadline = Instant::now() + Duration::from_secs(10);
    let v = loop {
        let v = session.query("vitals", &json!({})).unwrap();
        let newest = v["animals"].as_array().and_then(|a| a.last()).and_then(|r| r[0].as_f64());
        if newest == Some(boundary) || Instant::now() >= deadline {
            break v;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let names = |key: &str| -> Vec<String> {
        v[key].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect()
    };
    let animal_columns = names("animal_columns");
    let plant_columns = names("plant_columns");
    assert_eq!(animal_columns.join(","), cubarium_observatory::vitals::VITALS_HEADER);
    assert_eq!(plant_columns.join(","), cubarium_observatory::vitals::PLANTS_HEADER);
    assert!(v["animal_columns"].as_array().unwrap().iter().all(|c| c["doc"].as_str().is_some_and(|d| !d.is_empty())));
    let animals = v["animals"].as_array().unwrap();
    let plants = v["plants"].as_array().unwrap();
    assert!(animals.iter().all(|r| r.as_array().unwrap().len() == animal_columns.len()), "every animal row carries every column");
    assert!(plants.iter().all(|r| r.as_array().unwrap().len() == plant_columns.len()), "every plant row carries every column");
    let minute_of = |r: &Value| r[0].as_f64().unwrap();
    let mut minutes: Vec<f64> = animals.iter().map(minute_of).collect();
    minutes.dedup();
    assert!(minutes.len() >= 3, "the start row and two boundaries: {minutes:?}");
    assert_eq!(v["started_minute"].as_f64(), Some(minutes[0]));
    assert_eq!(v["from_minute"].as_f64(), Some(minutes[0]));

    // One row per lineage each minute, and every lineage alive at the last one has its row.
    let lineage = animal_columns.iter().position(|c| c == "lineage").unwrap();
    let n = animal_columns.iter().position(|c| c == "n").unwrap();
    for m in &minutes {
        let mut at: Vec<&str> = animals.iter().filter(|r| minute_of(r) == *m).map(|r| r[lineage].as_str().unwrap()).collect();
        let len = at.len();
        at.sort_unstable();
        at.dedup();
        assert_eq!(at.len(), len, "one row per lineage at minute {m}");
    }
    let last = *minutes.last().unwrap();
    assert_eq!(last, tick as f64 / crate::vitals::VitalsRun::MINUTE as f64, "the newest row is the boundary the world stands on");
    let deadline = Instant::now() + Duration::from_secs(10);
    let live = loop {
        let snap = session.query("snapshot", &json!({})).unwrap();
        if snap["summary"]["tick"].as_u64() == Some(tick) {
            let mut l: Vec<String> = snap["animals"].as_array().unwrap().iter().map(|a| a["species"].as_str().unwrap().to_string()).collect();
            l.sort_unstable();
            l.dedup();
            break l;
        }
        assert!(Instant::now() < deadline, "no publication of the paused tick");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(!live.is_empty(), "the tiny world has animals");
    let mut rows: Vec<String> = animals
        .iter()
        .filter(|r| minute_of(r) == last && r[n].as_u64().unwrap_or(0) > 0)
        .map(|r| r[lineage].as_str().unwrap().to_string())
        .collect();
    rows.sort_unstable();
    assert_eq!(rows, live, "the lineages with bodies at the boundary are the live ones");
    let plant_species: Vec<&str> = plants.iter().filter(|r| minute_of(r) == last).map(|r| r[1].as_str().unwrap()).collect();
    assert_eq!(plant_species.len(), cubarium_voxel_flora::Species::ALL.len(), "one plant row per species");

    // `since` filters: only minutes after it.
    let since = session.query("vitals", &json!({ "since": minutes[1] })).unwrap();
    let after: Vec<f64> = since["animals"].as_array().unwrap().iter().map(minute_of).collect();
    assert!(!after.is_empty() && after.iter().all(|m| *m > minutes[1]), "since {} gave {after:?}", minutes[1]);
    assert!(since["plants"].as_array().unwrap().iter().all(|r| minute_of(r) > minutes[1]));
    assert!(session.status().vitals_ms > 0.0, "the recorder's cost is reported");
    let refused = session.query("no-such-query", &json!({})).unwrap_err();
    assert!(refused.contains("vitals"), "the unknown-query error lists vitals: {refused}");
}

/// WORLD-EDIT through the session: an edit's JSON reply, an `edit` line's notice, a body
/// held over a save is saved at its lift spot, and `pick` finds what an edit set down.
#[test]
fn edits_reply_as_json_and_a_save_keeps_what_is_held() {
    let (session, dir) = running("edit");
    pause(&session);
    let t = Duration::from_secs(10);
    let r = session.edit(&json!({"op": "populate", "lineage": "frondgrazer", "count": 1, "seed": 3}), t).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let id = r["populated"]["placed"][0]["body"]["id"].as_u64().expect("an id");
    let r = session.edit(&json!({"op": "remove_animal", "id": u64::MAX}), t).unwrap();
    assert_eq!(r["ok"], false);
    assert!(r["refused"].as_str().is_some_and(|s| !s.is_empty()));
    let r = session.edit(&json!({"op": "lift_animal", "id": id}), t).unwrap();
    let token = r["held"].as_u64().expect("a token");
    session.console(r#"edit {"op": "held"}"#);
    let deadline = Instant::now() + t;
    let said = loop {
        if let Some(n) = session.take_notices().into_iter().find(|n| n.kind == "edit") {
            break n.text;
        }
        assert!(Instant::now() < deadline, "no edit notice");
        std::thread::sleep(Duration::from_millis(5));
    };
    let said: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(said["held"][0]["id"].as_u64(), Some(id));
    let save = dir.0.join("slot");
    session.save_blocking(&save, Duration::from_secs(30)).expect("saves");
    let fauna = store::load_save(&save).map_err(|e| format!("{e:?}")).expect("reads back").fauna;
    let a = *fauna.view().animal(id).expect("a held body is saved at its lift spot");
    let r = session.edit(&json!({"op": "set_down", "held": token, "at": {"x": a.site.x, "y": a.site.y, "z": a.site.z}}), t).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let picked = session.query("pick", &json!({"x_m": a.pose.x, "y_m": a.pose.y_m, "z_m": a.pose.z, "radius_m": 0.5})).unwrap();
    assert!(picked["animals"].as_array().unwrap().iter().any(|p| p["id"].as_u64() == Some(id)), "{picked}");
}

#[test]
fn session_loads_rebuild_the_crown_reach_index_before_any_step() {
    use cubarium_voxel::{Command as WorldCommand, Config, Material, World};
    use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};
    let dir = Scratch::new("crown-load");
    let mut world = World::empty(Config { width: 8, height: 24, depth: 3, ..Config::default() });
    world.apply(WorldCommand::SetMaterial { x: 0, y: 1, z: 1, material: Material::Soil });
    let mut flora = Flora::new(FloraConfig::for_voxel_size(world.config().voxel_m));
    assert!(flora.apply(&world, FloraCommand::Seed {
        x: 0, z: 1, species: Species::Vaulttree, wood: flora.config().vaulttree.wood_max,
    }));
    let fauna = cubarium_voxel_fauna::Fauna::new(Default::default());
    store::save_whole(&dir.0, &world, &flora, &fauna).unwrap();
    let loaded = store::load_save(&dir.0).unwrap();
    let layers = store::load_layers(&dir.0, world.tick(), &world).unwrap();
    let resumed = store::resume(&dir.0).unwrap().unwrap().3.unwrap();
    let c = world.config();
    for back in [&loaded.flora, &layers.0, &resumed.0] {
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                let expected = flora.view().stands_near(x, z, c.width, c.depth).unwrap();
                assert!(back.view().stands_near(x, z, c.width, c.depth).unwrap().eq(expected));
            }
        }
        assert_eq!(cubarium_voxel_flora::snapshot::encode(back), cubarium_voxel_flora::snapshot::encode(&flora));
    }
}

/// **A save made before WORLD-SAVE still loads** (Wrysk has live worlds): a whole save whose
/// world file is the positional schema 29 and whose metadata says so is listed as loadable,
/// loads through the session's loader and the panel's resume as the same world, and the next
/// save of it is the current schema.
#[test]
fn a_save_with_a_schema_29_world_loads_as_the_same_world() {
    use cubarium_voxel::{Config, World, savefile, snapshot};
    use cubarium_voxel_fauna::Fauna;
    use cubarium_voxel_flora::{Flora, FloraConfig};
    let dir = Scratch::new("schema29");
    let mut world = World::empty(Config { width: 8, height: 8, depth: 4, ..Config::default() });
    world.apply(cubarium_voxel::Command::AddWater { x: 3, y: 2, z: 1, volume_m3: 1e-4 });
    let flora = Flora::new(FloraConfig::for_voxel_size(world.config().voxel_m));
    let fauna = Fauna::new(Default::default());
    store::save_whole(&dir.0, &world, &flora, &fauna).unwrap();
    let world_file = dir.0.join(format!("world-{}.voxel", world.tick()));
    std::fs::write(&world_file, savefile::compress(&snapshot::v29::encode_for_tests(&world))).unwrap();
    let meta_path = dir.0.join(store::META_FILE);
    let mut meta: Value = serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    meta["schema"]["world"] = json!(29);
    std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();

    assert!(store::read_meta(&dir.0).unwrap().loadable(), "a schema-29 save is listed as loadable");
    let loaded = store::load_save(&dir.0).map_err(|e| e.to_string()).expect("a schema-29 save loads");
    assert_eq!(loaded.world, world);
    let resumed = store::resume(&dir.0).unwrap().expect("the panel resumes it");
    assert_eq!(resumed.0, world);
    assert_eq!(snapshot::schema_tag(&loaded.world.save()), Some(snapshot::SCHEMA));

    // A world schema no converter reads is still another version.
    meta["schema"]["world"] = json!(28);
    std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
    assert!(!store::read_meta(&dir.0).unwrap().loadable());
    assert!(matches!(
        store::load_save(&dir.0),
        Err(store::LoadError::OtherVersion { layer: "world", found: 28, .. })
    ));
}

#[test]
fn disk_saves_accept_raw_layers_and_classify_compressed_headers() {
    use cubarium_voxel::{Config, World, savefile};
    use cubarium_voxel_fauna::Fauna;
    use cubarium_voxel_flora::{Flora, FloraConfig};
    let dir = Scratch::new("compression");
    let world = World::empty(Config { width: 8, height: 8, depth: 4, ..Config::default() });
    let flora = Flora::new(FloraConfig::for_voxel_size(world.config().voxel_m));
    let fauna = Fauna::new(Default::default());
    store::save_whole(&dir.0, &world, &flora, &fauna).unwrap();
    let (fl, fa) = store::layer_files(&dir.0, world.tick());
    let files = [dir.0.join(format!("world-{}.voxel", world.tick())), fl, fa];
    let raw = [world.save(), cubarium_voxel_flora::snapshot::encode(&flora), fauna.save()];
    for (path, bytes) in files.iter().zip(&raw) {
        let disk = std::fs::read(path).unwrap();
        assert_eq!(disk, savefile::compress(bytes));
    }
    assert_eq!(store::load_save(&dir.0).unwrap().world.save(), raw[0]);
    // Files from earlier today remain valid, including a mixture of raw and zstd layers.
    for (path, bytes) in files.iter().zip(&raw) {
        std::fs::write(path, bytes).unwrap();
        assert_eq!(store::load_save(&dir.0).unwrap().world.save(), raw[0]);
    }
    std::fs::remove_file(dir.0.join(store::META_FILE)).unwrap();
    for (i, layer, schema) in [
        (1, "flora", cubarium_voxel_flora::snapshot::SCHEMA),
        (2, "fauna", cubarium_voxel_fauna::SCHEMA),
    ] {
        let wrong = cubarium_voxel::statecodec::encode(&std::collections::BTreeMap::from([("schema", schema + 1)]));
        std::fs::write(&files[i], savefile::compress(&wrong)).unwrap();
        assert!(matches!(store::load_save(&dir.0), Err(store::LoadError::OtherVersion { layer: got, .. }) if got == layer));
        let mut damaged = savefile::compress(&raw[i]);
        damaged.pop();
        std::fs::write(&files[i], damaged).unwrap();
        assert!(matches!(store::load_save(&dir.0), Err(store::LoadError::Damaged(_))));
        std::fs::write(&files[i], &raw[i]).unwrap();
    }
}

fn colony_fixture(name: &str) -> Value {
    let path = manifest_dir()
        .join("../../game/tests/colony_fixtures")
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// A hand-built, paused world. Fixture coordinates are translated onto this small plain;
/// their original wrapped intervals are separately checked against drags.json below.
fn colony_session() -> Session {
    colony_session_with(|_, _, _| {})
}

fn colony_session_with(setup: impl FnOnce(&mut cubarium_voxel::World, &mut cubarium_voxel_flora::Flora, &mut cubarium_voxel_fauna::Fauna)) -> Session {
    let config = cubarium_voxel::Config { width: 32, height: 16, depth: 12, voxel_m: 0.25, soil_hold_deg: 0.0, ..Default::default() };
    colony_session_on(config, setup)
}

/// [`colony_session_with`] on a world of `config`'s size and topology: soil at `y = 1`, a
/// mature vaulttree at (4, 1, 4).
fn colony_session_on(
    config: cubarium_voxel::Config,
    setup: impl FnOnce(&mut cubarium_voxel::World, &mut cubarium_voxel_flora::Flora, &mut cubarium_voxel_fauna::Fauna),
) -> Session {
    use cubarium_voxel::{Material, World};
    let (width, depth) = (i64::from(config.width), config.depth);
    let mut world = World::empty(config);
    for z in 0..depth {
        for x in 0..width {
            world.apply(cubarium_voxel::Command::SetMaterial {
                x,
                y: 1,
                z,
                material: Material::Soil,
            });
        }
    }
    let mut flora = cubarium_voxel_flora::Flora::new(Default::default());
    flora
        .place_plant(
            &world,
            cubarium_voxel_flora::Species::Vaulttree,
            cubarium_voxel_flora::Site { x: 4, y: 1, z: 4 },
            cubarium_voxel_flora::PlantStage::Mature,
        )
        .unwrap();
    let mut fauna = cubarium_voxel_fauna::Fauna::new(Default::default());
    cubarium_voxel_sim::colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(cubarium_voxel_sim::colony::Geometry::new(world.config()));
    setup(&mut world, &mut flora, &mut fauna);
    let session = Session::new(SessionOptions {
        feed: false,
        exec: SimParams {
            threads: 1,
            ..Default::default()
        },
        ..Default::default()
    });
    session.install(crate::Prepared {
        world,
        flora,
        fauna,
        label: "colony API fixture".into(),
        exec: SimParams {
            threads: 1,
            ..Default::default()
        },
    });
    session.command(Command::Pause);
    // This read is a FIFO barrier after install/pause, no tick or polling required.
    session.query("colony", &Value::Null).unwrap();
    session
}

fn colony_edit(session: &Session, edit: Value) -> cubarium_voxel_sim::colony::query::EditReply {
    let reply = session.edit(&edit, Duration::from_secs(5)).unwrap();
    let typed =
        serde_json::from_value::<cubarium_voxel_sim::colony::query::EditReply>(reply.clone())
            .unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), reply);
    typed
}

#[test]
fn colony_contract_fixtures_parse_and_drags_preserve_the_seam() {
    use cubarium_voxel_sim::colony::query::*;
    let dir = manifest_dir().join("../../game/tests/colony_fixtures");
    for file in std::fs::read_dir(dir).unwrap() {
        let name = file.unwrap().file_name().to_string_lossy().into_owned();
        let v = colony_fixture(&name);
        let back = if name.starts_with("edit_") {
            serde_json::to_value(serde_json::from_value::<EditEnvelope>(v.clone()).unwrap())
                .unwrap()
        } else if name.starts_with("reply_edit_") {
            serde_json::to_value(serde_json::from_value::<EditReply>(v.clone()).unwrap()).unwrap()
        } else if name.starts_with("reply_jobs_at_") {
            serde_json::to_value(serde_json::from_value::<JobsAtReply>(v.clone()).unwrap()).unwrap()
        } else if name == "reply_colony.json" {
            serde_json::to_value(serde_json::from_value::<ColonyReply>(v.clone()).unwrap()).unwrap()
        } else if name == "reply_colonist.json" {
            serde_json::to_value(serde_json::from_value::<ColonistReply>(v.clone()).unwrap())
                .unwrap()
        } else if name == "marks.json" {
            serde_json::to_value(
                serde_json::from_value::<cubarium_voxel_sim::colony::ColonyMarks>(v.clone())
                    .unwrap(),
            )
            .unwrap()
        } else {
            continue;
        };
        assert_eq!(back, v, "{name}");
    }
    for drag in colony_fixture("drags.json").as_array().unwrap() {
        let a = serde_json::from_value(drag["a"].clone()).unwrap();
        let b = serde_json::from_value(drag["b"].clone()).unwrap();
        let wrap = cubarium_voxel::Wrap {
            width: drag["width"].as_u64().unwrap() as u32,
            depth: drag["depth"].as_u64().unwrap() as u32,
            wrap_z: drag["wrap_z"].as_bool().unwrap(),
        };
        let edit: EditEnvelope =
            serde_json::from_value(colony_fixture(drag["edit"].as_str().unwrap())).unwrap();
        let ColonyEdit::Designate { bounds, .. } = edit.colony else {
            panic!("designation")
        };
        assert_eq!(BoxSel::from_corners(a, b, wrap), bounds);
    }
}

#[test]
fn colony_fixture_edits_reach_the_paused_session_and_queries() {
    use cubarium_voxel_sim::colony::query::*;
    let session = colony_session();
    for name in [
        "edit_designate_seam.json",
        "edit_designate_elevated.json",
        "edit_designate_side.json",
        "edit_designate_click.json",
    ] {
        let mut edit = colony_fixture(name);
        let seam = name.contains("seam");
        edit["colony"]["box"] = if seam {
            json!({"x": [30, 6], "y": [1, 1], "z": [4, 5]})
        } else {
            json!({"x": [4, 1], "y": [1, 1], "z": [4, 1]})
        };
        let reply = colony_edit(&session, edit);
        assert!(reply.ok, "{name}: {reply:?}");
        assert_eq!(reply.count, if seam { 30 } else { 1 });
        let colony: ColonyReply =
            serde_json::from_value(session.query("colony", &Value::Null).unwrap()).unwrap();
        let designation = colony
            .designations
            .iter()
            .find(|d| Some(d.id) == reply.id)
            .unwrap();
        assert_eq!(designation.cells, reply.count);
        let mut cancel = colony_fixture("edit_cancel.json");
        cancel["colony"]["id"] = json!(reply.id.unwrap());
        assert!(colony_edit(&session, cancel).ok);
        assert!(
            session.query("colony", &Value::Null).unwrap()["designations"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    let mut spawn = colony_fixture("edit_spawn.json");
    spawn["colony"]["at"] = json!([5.0, 0.5, 1.0]);
    let spawned = colony_edit(&session, spawn);
    assert!(spawned.ok, "{spawned:?}");
    assert_eq!(
        spawned.count,
        colony_fixture("edit_spawn.json")["colony"]["n"]
            .as_u64()
            .unwrap() as u32
    );
    let colony: ColonyReply =
        serde_json::from_value(session.query("colony", &Value::Null).unwrap()).unwrap();
    assert_eq!(colony.colonists.len(), spawned.count as usize);
    for row in colony.colonists {
        let detail: ColonistReply =
            serde_json::from_value(session.query("colonist", &json!({"id": row.id})).unwrap())
                .unwrap();
        assert_eq!(detail.colonist, row);
    }
    // STATIONS-A: a blueprint on a top face places its template (J-DIG-BUILD's); one on a side
    // face, and unlock state (another slice's), are refused: the API must not fake a success.
    let mut top = colony_fixture("edit_blueprint.json");
    top["colony"]["at"] = json!([4, 1, 4]);
    let reply = colony_edit(&session, top);
    assert!(reply.ok && reply.id.is_some() && reply.count == 1, "a top-face blueprint is placed: {reply:?}");
    for name in [
        "edit_blueprint_side.json",
        "edit_unlock.json",
    ] {
        let mut edit = colony_fixture(name);
        if edit["colony"]["op"] == "blueprint" {
            edit["colony"]["at"] = json!([4, 1, 4]);
        }
        let reply = colony_edit(&session, edit);
        assert!(!reply.ok && reply.error.is_some(), "{name}: {reply:?}");
        assert_eq!(reply.count, 0);
    }
}

/// PLAN-VIEW: a blueprint preview names the cells the edit then places (placing nothing
/// itself) or the edit's own refusal; the placed blueprint is listed with its Build orders;
/// its cells, and an order's, come back for the highlight; an unknown id is refused.
#[test]
fn plan_view_reads_preview_list_and_highlight() {
    let session = colony_session();
    let cells_of = |v: &Value| -> Vec<Value> { v["cells"].as_array().unwrap().clone() };
    let terms = json!({"kind": "shelter", "at": [12, 1, 2], "wall": "timber"});
    let preview = session.query("blueprint_preview", &terms).unwrap();
    assert!(preview["error"].is_null(), "{preview}");
    assert!(!cells_of(&preview).is_empty());
    let none = session.query("buildings", &Value::Null).unwrap();
    assert!(none["buildings"].as_array().unwrap().is_empty(), "a preview places nothing: {none}");

    let mut side = terms.clone();
    side["face"] = json!([1, 0, 0]);
    let refused = session.query("blueprint_preview", &side).unwrap();
    let edit_refused = colony_edit(&session, json!({"colony": {"op": "blueprint", "kind": "shelter", "at": [12, 1, 2], "face": [1, 0, 0], "wall": "timber"}}));
    assert!(!edit_refused.ok);
    assert_eq!(refused["error"].as_str(), edit_refused.error.as_deref(), "the preview says the edit's words");
    assert!(cells_of(&refused).is_empty());

    let placed = colony_edit(&session, json!({"colony": {"op": "blueprint", "kind": "shelter", "at": [12, 1, 2], "face": [0, 1, 0], "wall": "timber"}}));
    assert!(placed.ok, "{placed:?}");
    let id = placed.id.unwrap();
    let listed = session.query("buildings", &Value::Null).unwrap();
    let row = listed["buildings"].as_array().unwrap().iter().find(|b| b["id"] == json!(id)).cloned().expect("the blueprint is listed");
    assert_eq!(row["kind"], "shelter");
    assert_eq!(row["cells"].as_u64().unwrap() as usize, cells_of(&preview).len());
    let orders = row["orders"].as_array().unwrap();
    assert!(!orders.is_empty(), "its Build orders: {row}");
    let colony = session.query("colony", &Value::Null).unwrap();
    for o in orders {
        assert!(colony["designations"].as_array().unwrap().iter().any(|d| d["id"] == *o && d["kind"] == "build"));
    }
    let mut want = cells_of(&preview);
    want.sort_by_key(|c| c.to_string());
    for of in [json!(id), orders[0].clone()] {
        let mut got = cells_of(&session.query("order_cells", &json!({"id": of})).unwrap());
        got.sort_by_key(|c| c.to_string());
        assert_eq!(got, want, "order_cells of {of}");
    }
    assert!(session.query("order_cells", &json!({"id": 999_999})).is_err());
    assert!(session.query("order_cells", &Value::Null).is_err());
}

fn plan_view_cells(reply: Value) -> Vec<[u32; 3]> {
    let mut cells: Vec<[u32; 3]> = serde_json::from_value(reply["cells"].clone()).unwrap();
    cells.sort_unstable();
    cells
}

/// PLAN-VIEW review (finding 6): a blueprint placed with chosen dots has every Build order at
/// those dots the moment it is placed (no follow-up edit, nothing for the plan view to keep);
/// dots past the levels are held to them; none gives normal; a store (no cells to build, no
/// orders) takes dots without leaving anything behind.
#[test]
fn plan_view_blueprint_dots_reach_its_build_orders_at_placement() {
    let session = colony_session();
    let colony = session.query("colony", &Value::Null).unwrap();
    let levels = colony["orders"]["levels"].as_u64().unwrap();
    let normal = colony["orders"]["normal"].as_u64().unwrap();
    let chosen = if normal == levels { 1 } else { levels };
    let place = |at: [u32; 3], kind: &str, priority: Option<u64>| {
        let mut edit = json!({"op": "blueprint", "kind": kind, "at": at, "face": [0, 1, 0]});
        if let Some(p) = priority {
            edit["priority"] = json!(p);
        }
        let reply = colony_edit(&session, json!({"colony": edit}));
        assert!(reply.ok, "{kind} at {at:?}: {reply:?}");
        reply.id.unwrap()
    };
    let dots_of = |building: u64| -> Vec<u64> {
        let listed = session.query("buildings", &Value::Null).unwrap();
        let orders: Vec<Value> = listed["buildings"].as_array().unwrap().iter()
            .find(|b| b["id"] == json!(building)).map_or_else(Vec::new, |b| b["orders"].as_array().unwrap().clone());
        let colony = session.query("colony", &Value::Null).unwrap();
        orders.iter().map(|o| colony["designations"].as_array().unwrap().iter()
            .find(|d| d["id"] == *o).expect("a listed order")["priority"].as_u64().unwrap()).collect()
    };
    let chosen_shelter = place([12, 1, 2], "shelter", Some(chosen));
    let dots = dots_of(chosen_shelter);
    assert!(!dots.is_empty() && dots.iter().all(|&d| d == chosen), "chosen dots {chosen} on every Build order: {dots:?}");
    let held = place([22, 1, 2], "shelter", Some(levels + 7));
    let dots = dots_of(held);
    assert!(!dots.is_empty() && dots.iter().all(|&d| d == levels), "dots past the levels are held to {levels}: {dots:?}");
    let plain = place([2, 1, 8], "hunters_rack", None);
    let dots = dots_of(plain);
    assert!(!dots.is_empty() && dots.iter().all(|&d| d == normal), "no dots: normal {normal}: {dots:?}");
    let store = place([26, 1, 8], "store", Some(chosen));
    assert!(dots_of(store).is_empty(), "a store opens no Build orders");
}

/// PLAN-VIEW review (finding 3): the colony read's plan rows carry what the plan view's tags
/// show (where, what it fills with, its dots), so the open view never fetches every cell.
#[test]
fn plan_view_piece_rows_carry_their_tag_aggregates() {
    let session = colony_session();
    let fill = colony_edit(&session, json!({"colony": {
        "op": "plan", "cells": [[20, 2, 9], [21, 2, 9], [21, 3, 9], [22, 2, 9]], "target": "earth", "priority": 4
    }}));
    let dig = colony_edit(&session, json!({"colony": {"op": "plan", "cells": [[6, 1, 2], [6, 1, 3]], "target": "air", "priority": 2}}));
    assert!(fill.ok && dig.ok, "{fill:?} {dig:?}");
    let colony = session.query("colony", &Value::Null).unwrap();
    let rows = colony["plan"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "two separate pieces: {rows:?}");
    let by_x = |x: f64| rows.iter().find(|r| (r["centre"][0].as_f64().unwrap_or(-1.0) - x).abs() < 1e-9).unwrap_or_else(|| panic!("a piece centred at x {x}: {rows:?}"));
    // Fill: mean x (20 + 21 + 21 + 22) / 4 = 21, centred; over its top cell (3); mean z 9.
    let f = by_x(21.5);
    assert_eq!(f["centre"], json!([21.5, 4.0, 9.5]));
    assert_eq!(f["material"], "earth");
    assert_eq!(f["priority"], 4);
    let d = by_x(6.5);
    assert_eq!(d["centre"], json!([6.5, 2.0, 3.0]));
    assert!(d["material"].is_null(), "all dig: no material: {d}");
    assert_eq!(d["priority"], 2);
}

#[test]
fn independent_plan_preview_matches_edit_without_changing_colony() {
    let session = colony_session();
    let before_colony = session.query("colony", &Value::Null).unwrap();
    let before_buildings = session.query("buildings", &Value::Null).unwrap();
    let terms = json!({"kind": "shelter", "at": [17, 1, 7], "face": [0, 1, 0], "wall": "stone"});

    for (at, face) in [([17, 1, 7], [1, 0, 0]), ([17, 8, 7], [0, 1, 0])] {
        let mut bad = terms.clone();
        bad["at"] = json!(at);
        bad["face"] = json!(face);
        let preview = session.query("blueprint_preview", &bad).unwrap();
        bad["op"] = json!("blueprint");
        let edit = colony_edit(&session, json!({"colony": bad}));
        assert!(!edit.ok, "invalid placement {bad} unexpectedly succeeded");
        let reason = edit.error.expect("the edit supplies refusal words");
        assert!(!reason.is_empty());
        assert_eq!(preview["error"], reason, "preview and edit refuse {bad} alike");
        assert!(plan_view_cells(preview).is_empty());
    }

    let preview = session.query("blueprint_preview", &terms).unwrap();
    assert!(preview["error"].is_null(), "{preview}");
    let predicted = plan_view_cells(preview);
    assert!(!predicted.is_empty(), "the shelter has a footprint");
    assert_eq!(session.query("colony", &Value::Null).unwrap(), before_colony,
        "preview reads and refused edits must not open orders or change the colony");
    assert_eq!(session.query("buildings", &Value::Null).unwrap(), before_buildings,
        "preview reads and refused edits must not create blueprints");

    let mut edit = terms;
    edit["op"] = json!("blueprint");
    let placed = colony_edit(&session, json!({"colony": edit}));
    assert!(placed.ok, "{placed:?}");
    let id = placed.id.unwrap();
    let actual = session.query("order_cells", &json!({"id": id})).unwrap();
    assert_eq!(plan_view_cells(actual), predicted, "preview matches the placed footprint");
}

#[test]
fn independent_plan_queries_list_unbuilt_and_resolve_order_cells() {
    use cubarium_voxel::Material;
    use cubarium_voxel_sim::colony::{self, BuildingKind, SiteCell};

    let built = [15, 2, 3];
    let complete = [25, 2, 3];
    let unbuilt = [16, 2, 3];
    let mut completed_id = 0;
    let mut unfinished_id = 0;
    let session = colony_session_with(|world, _, fauna| {
        for [x, y, z] in [built, complete] {
            world.apply(cubarium_voxel::Command::SetMaterial {
                x: i64::from(x),
                y,
                z,
                material: Material::Soil,
            });
        }
        let mut finished_site = SiteCell::new(built, Material::Soil, None);
        finished_site.built = true;
        unfinished_id = colony::place_building(
            fauna, BuildingKind::Shelter, [15, 1, 3],
            vec![finished_site.clone(), SiteCell::new(unbuilt, Material::Soil, None)], 0.0,
        ).unwrap();
        completed_id = colony::place_building(
            fauna, BuildingKind::Shelter, [25, 1, 3],
            vec![SiteCell { cell: complete, ..finished_site }], 0.0,
        ).unwrap();
    });
    let listed = session.query("buildings", &Value::Null).unwrap();
    let rows = listed["buildings"].as_array().unwrap();
    let listed_ids: Vec<_> = rows.iter().map(|row| row["id"].as_u64().unwrap()).collect();
    assert_eq!(listed_ids, [unfinished_id], "completed blueprint {completed_id} must drop out");
    assert_eq!(rows[0]["built"], 1, "partially built blueprints remain listed");

    let order = colony_edit(&session, json!({"colony": {
        "op": "designate", "kind": "dig", "box": {"x": [8, 2], "y": [1, 1], "z": [6, 1]},
        "layer": "slice", "face": [0, 1, 0], "instant": true
    }}));
    let beacon = colony_edit(&session, json!({"colony": {
        "op": "beacon", "kind": "gather", "at": [11, 1, 8], "radius": 2.5, "crew": 1, "instant": true
    }}));
    let piece_cells = [[21, 2, 9], [21, 3, 9]];
    let plan = colony_edit(&session, json!({"colony": {
        "op": "plan", "cells": piece_cells, "target": "earth"
    }}));
    assert!(order.ok && beacon.ok && plan.ok, "{order:?}, {beacon:?}, {plan:?}");
    let plans = session.query("plan", &Value::Null).unwrap();
    let pieces = plans["pieces"].as_array().unwrap();
    assert_eq!(pieces.len(), 1, "fixture creates one contiguous plan piece");
    let piece_id = pieces[0]["id"].as_u64().unwrap();

    for (id, expected) in [
        (order.id.unwrap(), vec![[8, 1, 6], [9, 1, 6]]),
        (unfinished_id, vec![unbuilt]),
        (beacon.id.unwrap(), vec![[11, 1, 8]]),
        (piece_id, piece_cells.to_vec()),
    ] {
        let reply = session.query("order_cells", &json!({"id": id})).unwrap();
        assert_eq!(reply["id"], id);
        assert_eq!(plan_view_cells(reply), expected, "exact highlight cells for {id}");
    }
    let unknown = u32::MAX as u64;
    match session.query("order_cells", &json!({"id": unknown})) {
        Ok(reply) => assert!(plan_view_cells(reply).is_empty(), "unknown id has no cells"),
        Err(message) => assert!(message.contains(&unknown.to_string()), "{message}"),
    }
}

#[test]
fn colony_malformed_payloads_are_refused_without_applying_anything() {
    let session = colony_session();
    let before = session.query("colony", &Value::Null).unwrap();
    let valid = json!({"colony": {"op": "designate", "kind": "dig", "box": {"x": [4, 1], "y": [1, 1], "z": [4, 1]}, "layer": "slice", "face": [0, 1, 0]}});
    let mut invalid = vec![
        json!({"colony": null}),
        json!({"colony": {"op": "bogus"}}),
        json!({"colony": {"op": "spawn", "at": [1, 1, 1], "n": 0}}),
        json!({"colony": {"op": "spawn", "at": [1, 1, 1], "n": -1}}),
        json!({"colony": {"op": "cancel", "id": "1"}}),
    ];
    for (pointer, value) in [
        ("/colony/box/x", json!([30, 33])),
        ("/colony/box/x", json!([0, 0])),
        ("/colony/box/y", json!([1, 2])),
        ("/colony/box/z", json!([1, 12])),
        ("/colony/face", json!([1, 1, 0])),
        ("/colony/face", json!([-128, 0, 0])),
    ] {
        let mut bad = valid.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        invalid.push(bad);
    }
    let mut extra = valid.clone();
    extra["op"] = json!("place");
    invalid.push(extra);
    let mut extra = valid.clone();
    extra["colony"]["unexpected"] = json!(true);
    invalid.push(extra);
    for bad in invalid {
        let reply = colony_edit(&session, bad.clone());
        assert!(
            !reply.ok && reply.error.as_ref().is_some_and(|s| !s.is_empty()),
            "{bad}: {reply:?}"
        );
        assert_eq!((reply.id, reply.count), (None, 0));
        assert_eq!(
            session.query("colony", &Value::Null).unwrap(),
            before,
            "{bad}"
        );
    }
    assert!(session.query("colonist", &json!({"id": -1})).is_err());
    assert!(session.query("colonist", &json!({"id": 999})).is_err());
    session.close();
    assert!(session.query("colony", &Value::Null).is_err());
    assert!(!colony_edit(&session, valid).ok);
}

fn brush_site(x: u32, z: u32) -> cubarium_voxel_flora::Site {
    cubarium_voxel_flora::Site { x, y: 1, z }
}

fn brush_wood(flora: &mut cubarium_voxel_flora::Flora, x: u32, z: u32) {
    assert!(flora.deposit_recycled(
        brush_site(x, z),
        cubarium_voxel_flora::Deposit {
            kind: cubarium_voxel_flora::DepositKind::DeadWood,
            organic: 1.0,
            mineral: 0.01,
            energy: 1.0,
        }
    ));
}

fn brush_body(
    world: &cubarium_voxel::World,
    flora: &cubarium_voxel_flora::Flora,
    fauna: &mut cubarium_voxel_fauna::Fauna,
    founder: cubarium_voxel_fauna::Founder,
    x: u32,
) -> u64 {
    let cubarium_voxel_fauna::Placed::Body { id, .. } = fauna
        .place_body(
            world,
            flora,
            founder,
            cubarium_voxel_fauna::Spot::Face(brush_site(x, 6)),
            Default::default(),
        )
        .unwrap()
    else {
        panic!("body")
    };
    id
}

fn brush_colony(
    world: &cubarium_voxel::World,
    flora: &cubarium_voxel_flora::Flora,
    fauna: &mut cubarium_voxel_fauna::Fauna,
) {
    let id = brush_body(
        world,
        flora,
        fauna,
        cubarium_voxel_fauna::Founder::Colonist,
        8,
    );
    cubarium_voxel_sim::colony::make_colonist(fauna, id).unwrap();
    cubarium_voxel_sim::colony::place_store(
        fauna,
        [1.625, 0.5, 1.625],
        world.config().voxel_m,
        100.0,
    )
    .unwrap();
}

#[test]
fn paint_radius_wraps_the_seam_and_deduplicates_samples_and_sites() {
    let session = colony_session_with(|_, flora, _| {
        for x in [31, 0, 1, 2] {
            brush_wood(flora, x, 4);
        }
    });
    let reply = colony_edit(
        &session,
        json!({"colony": {"op":"paint", "kind":"gather", "at":[[0,12,4],[0,12,4]], "radius":1.0, "animals":[], "instant":true}}),
    );
    assert!(reply.ok, "{reply:?}");
    assert_eq!(reply.count, 3);
    assert_eq!(reply.ids, vec![reply.id.unwrap()]);
    let row = &session.query("colony", &Value::Null).unwrap()["designations"][0];
    assert_eq!(row["cells"], 3);
    assert_eq!(row["at"], json!([0.125, 0.375, 1.125]));
}

#[test]
/// BRUSH-TARGET (2026-10-22): the brush no longer reads the reachable-store gate; the tree at
/// x 18, walled off from the store, still offers fell and paints (assignment keeps the gate).
fn paint_fell_ignores_the_reachable_store_gate_and_returns_all_ids() {
    use cubarium_voxel_flora::{PlantStage, Species};
    let session = colony_session_with(|world, flora, fauna| {
        for x in [5, 18] {
            flora
                .place_plant(
                    world,
                    Species::Vaulttree,
                    brush_site(x, 4),
                    PlantStage::Mature,
                )
                .unwrap();
        }
        for x in [12, 24] {
            for z in 0..12 {
                for y in 2..16 {
                    world.apply(cubarium_voxel::Command::SetMaterial {
                        x,
                        y,
                        z,
                        material: cubarium_voxel::Material::Rock,
                    });
                }
            }
        }
        brush_colony(world, flora, fauna);
    });
    assert_eq!(
        session
            .query("jobs_at", &json!({"cell":[18,1,4],"animal":-1}))
            .unwrap()["jobs"],
        json!(["fell"])
    );
    let reply = colony_edit(
        &session,
        json!({"colony": {"op":"paint","kind":"fell","at":[[4,1,4],[5,1,4],[18,1,4],[4,1,4]],"radius":0.0,"animals":[]}}),
    );
    assert!(reply.ok, "{reply:?}");
    assert_eq!(reply.count, 3);
    assert_eq!(reply.ids.len(), 3);
    assert_eq!(reply.id, reply.ids.first().copied());
    let colony = session.query("colony", &Value::Null).unwrap();
    for (row, id) in colony["designations"]
        .as_array()
        .unwrap()
        .iter()
        .zip(reply.ids)
    {
        assert_eq!(row["id"], id);
        let x = row["at"][0].as_f64().unwrap();
        assert!(x < 3.0 || (4.0..5.5).contains(&x), "a tree's column (x 4–5 or 18): {x}");
        let drone = &row["not_delivered"];
        assert_eq!(drone["from"], json!([1.625, 0.5, 1.625]));
        assert!(drone["launched_tick"].is_u64());
    }
    assert!(colony["orders"]["levels"].is_u64());
    assert!(colony["orders"]["normal"].is_u64());
}

#[test]
fn paint_gather_skips_sites_with_nothing_to_take() {
    let session = colony_session_with(|_, flora, _| brush_wood(flora, 5, 4));
    let reply = colony_edit(
        &session,
        json!({"colony": {"op":"paint","kind":"gather","at":[[4,1,4],[5,1,4],[6,1,4]],"radius":0.0,"animals":[],"instant":true}}),
    );
    assert!(reply.ok, "{reply:?}");
    assert_eq!(reply.count, 1);
    assert_eq!(
        session.query("colony", &Value::Null).unwrap()["designations"][0]["at"],
        json!([1.375, 0.375, 1.125])
    );
}

#[test]
fn paint_hunt_click_uses_the_sampled_animal_id() {
    let mut animal = 0;
    let mut colonist = 0;
    let session = colony_session_with(|world, flora, fauna| {
        animal = brush_body(
            world,
            flora,
            fauna,
            cubarium_voxel_fauna::Founder::Browser,
            18,
        );
        colonist = brush_body(
            world,
            flora,
            fauna,
            cubarium_voxel_fauna::Founder::Colonist,
            8,
        );
    });
    let picked = session
        .query("jobs_at", &json!({"cell":[-1,-1,-1],"animal":animal}))
        .unwrap();
    assert_eq!(picked["jobs"], json!(["hunt"]));
    assert_eq!(picked["target"], "animal");
    assert_eq!(picked, colony_fixture("reply_jobs_at_animal.json"));
    assert_eq!(
        session
            .query("jobs_at", &json!({"cell":[8,1,6],"animal":colonist}))
            .unwrap()["jobs"],
        json!([])
    );
    let reply = colony_edit(
        &session,
        json!({"colony": {"op":"paint","kind":"hunt","at":[],"radius":0.0,"animals":[animal,animal,colonist,u64::MAX],"instant":true}}),
    );
    assert!(reply.ok, "{reply:?}");
    assert_eq!(reply.count, 1);
    let colony = session.query("colony", &Value::Null).unwrap();
    let row = &colony["designations"][0];
    assert_eq!(row["kind"], "hunt");
    assert_eq!(row["at"][0], 18.5 * 0.25);
}

#[test]
fn paint_empty_targets_and_invalid_strokes_apply_nothing() {
    let session = colony_session();
    let before = session.query("colony", &Value::Null).unwrap();
    for body in [
        json!({"op":"paint","kind":"gather","at":[],"radius":0.0,"animals":[]}),
        json!({"op":"paint","kind":"gather","at":[[4,1,4]],"radius":0.0,"animals":[]}),
        // BRUSH-TARGET: the tree at (4, 4) is fellable without colonists now; bare ground is not.
        json!({"op":"paint","kind":"fell","at":[[20,1,8]],"radius":0.0,"animals":[]}),
        json!({"op":"paint","kind":"hunt","at":[[4,1,4],[32,1,4]],"radius":1.0,"animals":[]}),
        json!({"op":"paint","kind":"gather","at":[[4,1,4]],"radius":-1.0,"animals":[]}),
        json!({"op":"paint","kind":"dig","at":[[4,1,4]],"radius":0.0,"animals":[]}),
    ] {
        let reply = colony_edit(&session, json!({"colony":body}));
        assert!(!reply.ok, "{reply:?}");
        assert_eq!((reply.id, reply.count, reply.ids), (None, 0, vec![]));
        assert_eq!(session.query("colony", &Value::Null).unwrap(), before);
    }
}

#[test]
fn jobs_at_fruiting_tree_offers_fell_then_gather_and_ground_offers_none() {
    use cubarium_voxel_flora::{Flora, FloraConfig, PlantStage, Species};
    let session = colony_session_with(|world, flora, fauna| {
        let mut cfg = FloraConfig::default();
        cfg.vaulttree.flower_s = 0.0;
        cfg.vaulttree.fruit_rest_s = 0.0;
        cfg.vaulttree.fruit_drop_s = 1000.0;
        cfg.vaulttree.fruit_per_s = 1.0;
        cfg.vaulttree.fruit_cap = 0.01;
        cfg.vaulttree.pollination_floor = 1.0;
        *flora = Flora::new(cfg);
        flora
            .place_plant(
                world,
                Species::Vaulttree,
                brush_site(4, 4),
                PlantStage::Mature,
            )
            .unwrap();
        flora.stagger_founder_crops(world);
        assert!(flora.view().stand_at(brush_site(4, 4)).unwrap().fruit > 0.0);
        brush_colony(world, flora, fauna);
    });
    assert_eq!(
        session
            .query("jobs_at", &json!({"cell":[4,1,4],"animal":-1}))
            .unwrap(),
        colony_fixture("reply_jobs_at_tree.json")
    );
    assert_eq!(
        session
            .query("jobs_at", &json!({"cell":[6,1,4],"animal":-1}))
            .unwrap(),
        colony_fixture("reply_jobs_at_ground.json")
    );
    assert_eq!(
        session
            .query("jobs_at", &json!({"cell":[6,12,4],"animal":-1}))
            .unwrap()["target"],
        "none"
    );
    assert!(
        session
            .query("jobs_at", &json!({"cell":[1,2],"animal":-1}))
            .is_err()
    );
}

#[test]
fn colony_dev_spawn_brings_a_store_once_so_drones_have_an_origin() {
    let session = colony_session_with(|_, _, _| {});
    let stores = |s: &Session| s.query("colony", &Value::Null).unwrap()["stores"].as_array().unwrap().len();
    assert_eq!(stores(&session), 0, "the fixture starts with no store");
    let first = colony_edit(&session, json!({"colony": {"op": "spawn", "at": [2.0, 0.5, 2.0], "n": 2}}));
    assert!(first.ok && first.count >= 1, "{first:?}");
    assert_eq!(stores(&session), 1, "colonists arrive with their store");
    let again = colony_edit(&session, json!({"colony": {"op": "spawn", "at": [5.0, 0.5, 2.0], "n": 1}}));
    assert!(again.ok, "{again:?}");
    assert_eq!(stores(&session), 1, "a colony that has a store gets no second one");
    // An order now flies from that store instead of failing for want of a drone origin.
    let order = colony_edit(&session, json!({"colony": {"op": "designate", "kind": "dig", "box": {"x": [6, 1], "y": [1, 1], "z": [6, 1]}, "layer": "slice", "face": [0, 1, 0]}}));
    assert!(order.ok, "{order:?}");
    let reply = session.query("colony", &Value::Null).unwrap();
    let row = reply["designations"].as_array().unwrap().iter().find(|d| d["id"].as_u64() == order.id).unwrap().clone();
    assert_ne!(row["not_delivered"]["reason"], json!("no_drone_origin"), "{row}");
}

/// LANDING-PROVISIONS: a dev spawn with no count lands the party knob's colonists (set to 2
/// here), and their store holds meat (the landing's provisions, knob set to one day).
#[test]
fn colony_dev_spawn_without_a_count_lands_the_party_with_provisions() {
    let session = colony_session_with(|_, _, fauna| {
        let k = &mut fauna.config_mut().settlement.landing;
        k.party = 2;
        k.provisions_days = 1.0;
    });
    let landed = colony_edit(&session, json!({"colony": {"op": "spawn", "at": [2.0, 0.5, 2.0]}}));
    assert!(landed.ok, "{landed:?}");
    assert_eq!(landed.count, 2, "the party knob's count");
    let reply = session.query("colony", &Value::Null).unwrap();
    assert_eq!(reply["colonists"].as_array().unwrap().len(), 2);
    let stores = reply["stores"].as_array().unwrap();
    assert_eq!(stores.len(), 1, "with its store");
    let lots = stores[0]["lots"].as_array().unwrap();
    assert!(lots.iter().any(|l| l.to_string().contains("meat")), "the store holds the provisions: {lots:?}");
}

/// The Godot summon test's overrides go through the same WorldSpec parameter resolution.
#[test]
fn summon_born_share_override_is_accepted_by_the_world_spec_path() {
    let spec = WorldSpec {
        sets: vec!["fauna.settlement.landing.ready.days=0".into(), "fauna.settlement.landing.ready.born_share=0".into()],
        ..WorldSpec::default()
    };
    let params = spec.sim_params().expect("the Godot test's world spec");
    params.resolve_sets(&spec.sets).expect("the Godot test's readiness overrides are registered and accepted");
}

/// SUMMON-READY: a world with no prey reads not ready through `query("readiness")`, its `why`
/// naming prey, and a summon is refused with those words and lands nobody.
#[test]
fn readiness_query_says_why_and_a_summon_on_an_unready_world_is_refused() {
    let session = colony_session_with(|_, _, fauna| {
        fauna.config_mut().settlement.landing.ready.fruit_share = 0.0;
        fauna.config_mut().settlement.landing.ready.born_share = 0.0;
    });
    let r = session.query("readiness", &Value::Null).unwrap();
    assert_eq!(r["ready"], json!(false), "{r}");
    let why = r["why"].as_str().unwrap().to_string();
    assert!(why.contains("prey"), "{why}");
    let refused = colony_edit(&session, json!({"colony": {"op": "summon"}}));
    assert!(!refused.ok && refused.count == 0, "{refused:?}");
    assert_eq!(refused.error.as_deref(), Some(why.as_str()));
    let reply = session.query("colony", &Value::Null).unwrap();
    assert!(reply["colonists"].as_array().unwrap().is_empty());
}

/// SUMMON-READY: with nothing asked of the reach (no days of food) the world is ready, and a
/// summon lands the party knob's colonists with their store and provisions at the judged site.
#[test]
fn a_summon_on_a_ready_world_lands_the_party_with_provisions() {
    let session = colony_session_with(|_, _, fauna| {
        let k = &mut fauna.config_mut().settlement.landing;
        k.party = 2;
        k.provisions_days = 1.0;
        k.ready.days = 0.0;
        k.ready.born_share = 0.0;
    });
    let r = session.query("readiness", &Value::Null).unwrap();
    assert_eq!(r["ready"], json!(true), "{r}");
    assert_eq!(r["why"], json!(""));
    let landed = colony_edit(&session, json!({"colony": {"op": "summon"}}));
    assert!(landed.ok && landed.count == 2, "{landed:?}");
    let reply = session.query("colony", &Value::Null).unwrap();
    assert_eq!(reply["colonists"].as_array().unwrap().len(), 2);
    let stores = reply["stores"].as_array().unwrap();
    assert_eq!(stores.len(), 1, "with its store");
    assert!(stores[0]["lots"].as_array().unwrap().iter().any(|l| l.to_string().contains("meat")), "{stores:?}");
}

/// SUMMON-AGES: a summon takes the party's ages, `"young"` or `"mixed"`; an unknown value is
/// refused in plain words naming it and lands nobody.
#[test]
fn a_summon_takes_the_partys_ages_and_refuses_an_unknown_one() {
    let ready = || {
        colony_session_with(|_, _, fauna| {
            let k = &mut fauna.config_mut().settlement.landing;
            k.party = 2;
            k.provisions_days = 1.0;
            k.ready.days = 0.0;
            k.ready.born_share = 0.0;
        })
    };
    let session = ready();
    let refused = colony_edit(&session, json!({"colony": {"op": "summon", "ages": "old"}}));
    assert!(!refused.ok && refused.count == 0, "{refused:?}");
    let why = refused.error.unwrap_or_default();
    assert!(why.contains("old") && why.contains("young") && why.contains("mixed"), "{why}");
    let reply = session.query("colony", &Value::Null).unwrap();
    assert!(reply["colonists"].as_array().unwrap().is_empty(), "nobody landed");
    for ages in ["mixed", "young"] {
        let session = ready();
        let landed = colony_edit(&session, json!({"colony": {"op": "summon", "ages": ages}}));
        assert!(landed.ok && landed.count == 2, "{ages}: {landed:?}");
    }
}

/// WRAP-APP-2: on a torus, colonists land by the corner column and a dig box straddling both
/// seams designates, each answered at the paused loop's next command point.
#[test]
fn colony_spawn_and_a_dig_across_both_seams_answer_on_a_torus() {
    let config = cubarium_voxel::Config {
        width: 32,
        height: 16,
        depth: 32,
        voxel_m: 0.25,
        topology: cubarium_voxel::Topology::Torus,
        ..Default::default()
    };
    let session = colony_session_on(config, |_, _, _| {});
    let at = Instant::now();
    let landed = colony_edit(&session, json!({"colony": {"op": "spawn", "at": [0.375, 0.5, 0.375], "n": 2}}));
    assert!(landed.ok && landed.count >= 1, "{landed:?} after {:?}", at.elapsed());
    let at = Instant::now();
    let dig = colony_edit(&session, json!({"colony": {"op": "designate", "kind": "dig", "box": {"x": [30, 4], "y": [1, 1], "z": [30, 4]}, "layer": "top", "face": [0, 1, 0], "instant": true}}));
    assert!(dig.ok && dig.count == 16, "{dig:?} after {:?}", at.elapsed());
}

// --- replies taken later (HUD-NONBLOCK) ------------------------------------------------------

/// A hook that holds the loop at its install until the test lets it go (bounded): a busy loop
/// without timing anything.
struct Gate(std::sync::mpsc::Receiver<()>);

impl crate::LoopHook for Gate {
    fn installed(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, _: crate::HookClock) {
        let _ = self.0.recv_timeout(Duration::from_secs(20));
    }
    fn period(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, _: bool, _: crate::HookClock) {}
}

/// Hold the session's loop; dropping the returned sender (or sending on it) lets it go.
fn hold_loop(session: &Session) -> std::sync::mpsc::Sender<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    session.set_hook(Some(Box::new(Gate(rx))));
    tx
}

fn dig_edit() -> Value {
    json!({"colony": {"op": "designate", "kind": "dig", "box": {"x": [4, 5], "y": [1, 1], "z": [4, 1]}, "layer": "slice", "face": [0, 1, 0]}})
}

#[test]
fn a_sent_edit_is_pending_until_the_loop_answers_then_given_once() {
    use crate::{Lost, Reply};
    let session = colony_session();
    let gate = hold_loop(&session);
    let ticket = session.edit_send(&dig_edit());
    let read = session.query_send("colony", &Value::Null);
    assert_eq!(session.take_reply(ticket), Reply::Pending);
    assert_eq!(session.take_reply(read), Reply::Pending);
    // The blocking path is as it was: it gives up and says so.
    assert_eq!(session.edit(&json!({"colony": {"op": "cancel", "id": 999_999}}), Duration::from_millis(20)), Err("the edit did not finish in time".to_string()));
    drop(gate);
    // A blocking read is a FIFO barrier: everything sent before it has been answered.
    let after = session.query("colony", &Value::Null).unwrap();
    let Reply::Ready(Ok(reply)) = session.take_reply(ticket) else { panic!("the edit's reply is ready") };
    let reply: cubarium_voxel_sim::colony::query::EditReply = serde_json::from_value(reply).unwrap();
    assert!(reply.ok && !reply.ids.is_empty(), "{reply:?}");
    let rows = after["designations"].as_array().unwrap();
    for id in &reply.ids {
        assert!(rows.iter().any(|d| d["id"] == json!(id)), "order {id} is in the colony after the late reply");
    }
    assert!(matches!(session.take_reply(read), Reply::Ready(Ok(Value::Object(_)))));
    assert_eq!(session.take_reply(ticket), Reply::Lost(Lost::Unknown), "a reply is given once");
    assert_eq!(session.take_reply(read), Reply::Lost(Lost::Unknown));
    assert_eq!(session.ticket_count(), 0);
}

#[test]
fn waiting_tickets_are_lost_on_close_and_load_but_answered_ones_are_kept() {
    use crate::{Lost, Reply};
    let session = colony_session();
    let answered = session.edit_send(&dig_edit());
    session.query("colony", &Value::Null).unwrap();
    // A load drops what waits (this one fails to load, and the world runs on; the ticket is
    // lost all the same).
    let gate = hold_loop(&session);
    let late = session.edit_send(&dig_edit());
    session.load(Path::new("/nonexistent/cubarium-save"));
    assert_eq!(session.take_reply(late), Reply::Lost(Lost::Replaced));
    drop(gate);
    session.query("colony", &Value::Null).unwrap();
    // So does a close.
    let gate = hold_loop(&session);
    let edit = session.edit_send(&dig_edit());
    let read = session.query_send("jobs_at", &json!({"cell": [4, 1, 4], "animal": -1}));
    session.close();
    assert_eq!(session.take_reply(edit), Reply::Lost(Lost::Closed));
    assert_eq!(session.take_reply(read), Reply::Lost(Lost::Closed));
    assert!(matches!(session.take_reply(answered), Reply::Ready(Ok(_))), "an answer already in hand survives the load and the close");
    assert_eq!(session.take_reply(edit), Reply::Lost(Lost::Unknown), "a loss is told once");
    drop(gate);
    assert_eq!(session.ticket_count(), 0);
}

#[test]
fn tickets_never_outlive_their_bound_and_a_stopped_loop_loses_them() {
    use crate::replies::KEEP;
    use crate::{Lost, Reply};
    let session = colony_session();
    let gate = hold_loop(&session);
    let stuck = session.edit_send(&dig_edit());
    session.age_tickets(KEEP);
    assert_eq!(session.take_reply(stuck), Reply::Lost(Lost::NoReply));
    drop(gate);
    // An answer nobody takes is forgotten KEEP after it came.
    let untaken = session.edit_send(&dig_edit());
    session.query("colony", &Value::Null).unwrap();
    assert_eq!(session.take_reply(0), Reply::Lost(Lost::Unknown)); // any take settles what has come
    session.age_tickets(KEEP);
    assert_eq!(session.take_reply(untaken), Reply::Lost(Lost::Unknown));
    assert_eq!(session.ticket_count(), 0);
    // Reads answered off the loop, and refusals, are ready on the first take.
    let species = session.query_send("species", &Value::Null);
    assert!(matches!(session.take_reply(species), Reply::Ready(Ok(_))));
    let bad = session.query_send("jobs_at", &json!({"cell": [1, 2]}));
    assert!(matches!(session.take_reply(bad), Reply::Ready(Err(_))));
    let pick = session.query_send("pick", &json!({"x_m": 1.0, "y_m": 1.0, "z_m": 1.0}));
    assert!(matches!(session.take_reply(pick), Reply::Ready(Err(_))));
    // The loop gone: what is sent after has no one to answer it.
    assert!(session.stopper().shutdown());
    let orphan = session.edit_send(&dig_edit());
    assert_eq!(session.take_reply(orphan), Reply::Lost(Lost::LoopGone));
}

// Independent tests of the send-now replies (HUD-NONBLOCK-TESTS).
mod replies_indep;

/// PICK-STAND: a rock wall at x = 12 (y 2..=8) with a latticevine up its −x side, beads on
/// (12, 4, 4)'s −x face. Returns the beaded face.
fn vine_wall(world: &mut cubarium_voxel::World, flora: &mut cubarium_voxel_flora::Flora) -> cubarium_voxel_flora::Face {
    use cubarium_voxel_flora::{Face, FaceDir, Site, SpurPhase, VineSeed};
    for z in 0..12 {
        for y in 2..=8 {
            world.apply(cubarium_voxel::Command::SetMaterial { x: 12, y, z, material: cubarium_voxel::Material::Rock });
        }
    }
    let first = Face::new(12, 2, 4, FaceDir::NegX);
    let id = flora
        .seed_vine(world, VineSeed { root: Site { x: 11, y: 1, z: 4 }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine founder");
    for y in 3..=5 {
        assert!(flora.cover_face(world, id, Face::new(12, y, 4, FaceDir::NegX), 1.0), "fixture: cover y {y}");
    }
    let beaded = Face::new(12, 4, 4, FaceDir::NegX);
    assert!(flora.set_spur(beaded, SpurPhase::Fruit, 1.0e-3), "fixture: beads");
    beaded
}

/// PICK-STAND: a pick on a vine is what the free camera returns for it — the wall's terrain
/// cell and the face it was hit on (vine tiles drawn on terrain), or, with the vine drawn as
/// stamped cells, the air cell in front of the wall — below the column's top. `jobs_at` on
/// either names the vine and offers gather; `paint` gathers there; the wall's bare top
/// face and the bare face beside the beads are not the vine.
#[test]
fn pick_stand_vine_face_pick_resolves_to_the_vine_in_jobs_at_and_paint() {
    let session = colony_session_with(|world, flora, _| {
        vine_wall(world, flora);
    });
    let ask = |cell: [i64; 3], face: i64| {
        session.query("jobs_at", &json!({"cell": cell, "animal": -1, "face": face})).unwrap()
    };
    // Face numbering of the pick: 3 is −x, 1 is +y (top).
    let on_wall = ask([12, 4, 4], 3);
    assert_eq!((on_wall["target"].clone(), on_wall["jobs"].clone()), (json!("vine"), json!(["gather"])), "{on_wall}");
    let stamped = ask([11, 4, 4], 3);
    assert_eq!((stamped["target"].clone(), stamped["jobs"].clone()), (json!("vine"), json!(["gather"])), "{stamped}");
    assert_eq!(ask([12, 8, 4], 1)["target"], "ground", "the wall's top is not the vine");
    assert_eq!(ask([12, 4, 6], 3)["target"], "ground", "a bare face of the wall");
    let reply = colony_edit(
        &session,
        json!({"colony": {"op":"paint","kind":"gather","at":[[12,4,4]],"radius":0.0,"animals":[],"instant":true}}),
    );
    assert!(reply.ok, "{reply:?}");
    assert_eq!(reply.count, 1);
    let reply = colony_edit(
        &session,
        json!({"colony": {"op":"paint","kind":"gather","at":[[11,4,4]],"radius":0.0,"animals":[],"instant":true}}),
    );
    assert!(reply.ok, "the stamped vine cell: {reply:?}");
    assert_eq!(reply.count, 1);
}

/// Every file under `dir` with its bytes, to tell that a load wrote nothing there.
fn tree_bytes(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(tree_bytes(&p));
        } else {
            out.push((p.clone(), std::fs::read(&p).unwrap()));
        }
    }
    out.sort();
    out
}

#[test]
fn a_grown_world_cache_loads_as_a_save_and_is_never_written() {
    use cubarium_voxel_sim::grown::Cache;
    let scratch = Scratch::new("grown-load");
    let s = spec(&scratch.0, 5);
    let p = prepare_new(&s.sim_params().unwrap(), &s).expect("a tiny world founds");
    let made = store::SaveMeta::of(&p.world, &p.flora, &p.fauna);
    assert!(made.animals.iter().any(|(_, n)| *n > 0) && made.plants.iter().any(|(_, n)| *n > 0), "{made:?}");
    // The quicks' writer, under a cache root of this test's own.
    let minute = p.world.tick() / (60 * u64::from(cubarium_voxel_fauna::TICK_HZ));
    let cache = Cache::new(scratch.0.join("grown"), b"tiny", 5, minute);
    let entry = cache.store(&p.world, &p.flora, &p.fauna, false).expect("the cache stores");
    assert!(store::is_grown_cache(&entry));
    let before = tree_bytes(&scratch.0.join("grown"));

    let loaded = store::load_save(&entry).expect("a cache entry loads");
    assert_eq!(loaded.world.tick(), p.world.tick());
    assert_eq!(cubarium_voxel_sim::saved::load(&entry, &[]).unwrap().minute, minute);

    let session = Session::new(options());
    // Paused before it lands, so the counts are of the world as it was grown.
    session.command(Command::Pause);
    session.load_blocking(&entry, Duration::from_secs(30)).expect("the session loads the cache");
    let st = wait(&session, "the grown world is installed", |st| st.running && st.generation >= 1);
    assert_eq!(st.tick, p.world.tick(), "the tick it was grown to");
    assert_ne!(session.home().as_deref(), Some(entry.as_path()), "a cache is never the world's home");
    let deadline = Instant::now() + Duration::from_secs(10);
    let pops = loop {
        if let Ok(snap) = session.query("snapshot", &json!({}))
            && snap["summary"]["tick"].as_u64() == Some(p.world.tick())
        {
            break snap["populations"].clone();
        }
        assert!(Instant::now() < deadline, "no publication of the loaded world");
        std::thread::sleep(Duration::from_millis(10));
    };
    let made_json = serde_json::to_value(&made).unwrap();
    assert_eq!(counts(&pops, "animals"), counts(&made_json, "animals"));
    assert_eq!(counts(&pops, "plants"), counts(&made_json, "plants"));

    // A normal save of it, beside the cache, still loads as before.
    let slot = scratch.0.join("slot");
    let meta = session.save_blocking(&slot, Duration::from_secs(30)).expect("saves");
    assert!(!store::is_grown_cache(&slot));
    assert_eq!(store::load_save(&slot).expect("a session save loads").world.tick(), meta.tick);
    session.load_blocking(&slot, Duration::from_secs(30)).expect("the session loads its save");
    drop(session);
    assert_eq!(tree_bytes(&scratch.0.join("grown")), before, "loading wrote nothing into the cache");
}

/// RB-FEED: a session made the way the Godot app makes one (`feed: false`) does no feed
/// work while it ticks; a `subscribe_view` on the running world brings a whole view.
#[test]
fn an_app_session_builds_no_feed_until_a_view_subscribes() {
    let scratch = Scratch::new("feed-sub");
    let s = spec(&scratch.0, 5);
    let prepared = prepare_new(&s.sim_params().unwrap(), &s).expect("a tiny world founds");
    let session = Session::new(SessionOptions { feed: false, ..options() });
    session.install(prepared);
    let st = wait(&session, "the world is installed", |st| st.running && st.generation == 1);
    let t0 = st.tick;
    let st = wait(&session, "the world ticks", |st| st.tick >= t0 + 10);
    assert_eq!(st.feed_updates, 0, "no feed update while ticking unsubscribed");
    let v = take_current(&session);
    assert!(v.chunks.is_empty() && v.frame.is_none(), "no chunks or frame unsubscribed");

    session.subscribe_view();
    let taken = take_until(&session, "a whole view after subscribing", |t| t.iter().any(|v| v.full && !v.chunks.is_empty()));
    let whole = taken.iter().find(|v| v.full && !v.chunks.is_empty()).unwrap();
    let [cx, cy, cz] = whole.chunk_dims;
    assert_eq!(whole.chunks.len() as u32, cx * cy * cz, "every chunk in the first subscribed view");
    assert!(whole.frame.is_some(), "the frame comes with it");
    assert!(session.status().feed_updates >= 1);
}

// --- a world installed paused (FRAME-REPRO) ---------------------------------------------------

/// Every clock the loop hands the hook: the install's (`true`), then each period's.
struct Clocks(std::sync::Arc<std::sync::Mutex<Vec<(bool, crate::HookClock)>>>);

impl crate::LoopHook for Clocks {
    fn installed(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, clock: crate::HookClock) {
        self.0.lock().unwrap().push((true, clock));
    }
    fn period(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, _: bool, clock: crate::HookClock) {
        self.0.lock().unwrap().push((false, clock));
    }
}

/// FRAME-REPRO: a session made `paused` installs its first world paused. The install's own
/// clock already says so, so a presenter told of the install (the hosted renderer's frame
/// clock) holds at the installed tick from its first frame; and the world never steps while
/// the loop runs on at full speed for a second (twenty periods, about twenty ticks had it
/// run). The default session's install still says running. Before, the capture helper made
/// a running session and paused it with a `p on` after the install: the hook heard
/// `paused: false` at the install, and a frozen capture drew whatever fraction of a tick the
/// presenter's clock had run before the pause arrived.
#[test]
fn a_session_made_paused_installs_its_world_paused_and_never_steps_it() {
    for paused in [true, false] {
        let scratch = Scratch::new("installed-paused");
        let s = spec(&scratch.0, 5);
        let prepared = prepare_new(&s.sim_params().unwrap(), &s).expect("a tiny world founds");
        let tick = prepared.world.tick();
        let session = Session::new(SessionOptions { paused, ..options() });
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        session.set_hook(Some(Box::new(Clocks(seen.clone()))));
        session.install(prepared);
        let st = wait(&session, "the world is installed", |st| st.running && st.generation == 1);
        assert_eq!(st.paused, paused, "the installed world's state is the session's option");
        let deadline = Instant::now() + Duration::from_secs(20);
        while seen.lock().unwrap().iter().filter(|(install, _)| !install).count() < 20 {
            assert!(Instant::now() < deadline, "twenty loop periods within 20 s");
            std::thread::sleep(Duration::from_millis(5));
        }
        let seen = seen.lock().unwrap().clone();
        let (install, first) = seen[0];
        assert!(install, "the install is the hook's first call: {seen:?}");
        assert_eq!(first.tick, tick, "installed at the prepared world's tick");
        assert_eq!(first.paused, paused, "the install's clock carries the option (paused {paused}): {first:?}");
        if paused {
            for (_, c) in &seen {
                assert!(c.paused && c.tick == tick && c.stepped == 0, "a world made paused never runs or steps: {c:?} in {seen:?}");
            }
            assert_eq!(session.status().tick, tick, "the world stands at its installed tick");
        }
    }
}
