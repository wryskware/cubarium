//! LOAD-PROGRESS: a load's parts as a reader sees them, on a tiny founded world. Mechanisms
//! only: the read's fraction rises to the whole, the rebuild's steps come in their order, a
//! finished load leaves its part times, and nothing here pins a duration.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cubarium_observatory::Command;

use crate::load_meter::{LoadMeter, LoadProgress, REBUILD_STEPS, RebuildStep};
use crate::session::prepare_new;
use crate::{Session, SessionOptions, SimParams, WorldSpec, store};

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "cubarium-load-meter-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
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

/// A 32 x 24 x 4 strip that founds quickly (as `tests.rs`' tiny world).
fn tiny_spec(dir: &Path) -> WorldSpec {
    let path = dir.join("tiny.toml");
    std::fs::write(
        &path,
        "threads = 2\n\
         [world]\nwidth = 32\nheight = 24\ndepth = 4\nvoxel_m = 0.25\n\
         [world.landform]\npreset = \"default\"\n\
         [world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n\
         [world.climate]\nopening_min_s = 1.0\n\
         [world.founding]\nwater_preroll = \"simulate\"\n",
    )
    .unwrap();
    WorldSpec { config: Some(path), seed: Some(5), ..WorldSpec::default() }
}

fn options() -> SessionOptions {
    SessionOptions { exec: SimParams { threads: 2, ..SimParams::default() }, ..SessionOptions::default() }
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

/// A session running a freshly founded tiny world, paused, and a save of it in `slot`.
fn saved(tag: &str) -> (Session, Scratch, PathBuf) {
    let scratch = Scratch::new(tag);
    let spec = tiny_spec(&scratch.0);
    let prepared = prepare_new(&spec.sim_params().unwrap(), &spec).expect("a tiny world founds");
    let session = Session::new(options());
    session.install(prepared);
    wait(&session, "the world is installed", |st| st.running && st.generation == 1);
    session.command(Command::Pause);
    wait(&session, "paused", |st| st.paused);
    let slot = scratch.0.join("slot");
    session.save_blocking(&slot, Duration::from_secs(30)).expect("saves");
    (session, scratch, slot)
}

/// The bytes of the files a load of `slot` reads: its newest world and that tick's layers.
fn save_bytes(slot: &Path) -> u64 {
    let (tick, world) = std::fs::read_dir(slot)
        .unwrap()
        .flatten()
        .filter_map(|e| Some((store::parse_voxel_tick(e.file_name().to_str()?)?, e.path())))
        .max_by_key(|(t, _)| *t)
        .expect("a world file");
    let (flora, fauna) = store::layer_files(slot, tick);
    [world, flora, fauna].iter().map(|p| std::fs::metadata(p).unwrap().len()).sum()
}

#[test]
fn a_metered_load_reads_to_the_whole_then_rebuilds_in_order() {
    let (session, _scratch, slot) = saved("order");
    drop(session);
    let total = save_bytes(&slot);
    let meter = LoadMeter::default();
    meter.begin(store::read_meta(&slot).ok().map(|m| m.size));
    let p = crate::prepare_loaded_metered(&SimParams { threads: 2, ..SimParams::default() }, &slot, &meter).expect("loads");
    meter.finish();
    let trace: Vec<LoadProgress> = meter.trace.lock().unwrap().clone();

    // The read: its total is the save's files, and what was read only rises, to that total.
    let reads: Vec<&LoadProgress> = trace.iter().filter(|t| t.part == "read").collect();
    assert!(reads.iter().any(|t| t.total == total), "the read's total is the save's bytes ({total}): {reads:?}");
    let with_total: Vec<u64> = reads.iter().filter(|t| t.total == total).map(|t| t.done).collect();
    assert!(with_total.windows(2).all(|w| w[0] <= w[1]), "the bytes read never fall: {with_total:?}");
    assert_eq!(with_total.last().copied(), Some(total), "the read reaches the whole save");

    // Every read comes before every rebuild step.
    let first_rebuild = trace.iter().position(|t| t.part == "rebuild").expect("a rebuild");
    assert!(trace[first_rebuild..].iter().all(|t| t.part != "read"), "no reading after the rebuild began");

    // The rebuild's steps the load itself takes, in their order, each counted as the ones
    // before it finished.
    let steps: Vec<(String, u64, u64)> =
        trace.iter().filter(|t| t.part == "rebuild").map(|t| (t.step.clone(), t.done, t.total)).collect();
    let want: Vec<(String, u64, u64)> = [RebuildStep::Terrain, RebuildStep::Plants, RebuildStep::Animals, RebuildStep::LivingWorld]
        .iter()
        .map(|s| (REBUILD_STEPS[*s as usize].to_string(), *s as u64, REBUILD_STEPS.len() as u64))
        .collect();
    assert_eq!(steps, want, "the load's steps in order");

    // Finished: no part under way, and the part times and bytes of this load kept.
    let last = trace.last().unwrap();
    assert_eq!(last.part, "");
    assert_eq!(last.loads, 1);
    assert_eq!(last.bytes, total, "the bytes the load read");
    assert!(last.read_s >= 0.0 && last.rebuild_s > 0.0, "the part times: {last:?}");
    let c = p.world.config();
    assert_eq!(last.size, [c.width, c.height, c.depth], "the world's size");
}

#[test]
fn a_session_load_reports_its_parts_and_keeps_their_times() {
    let (session, _scratch, slot) = saved("session");
    let before = session.status();
    assert_eq!(before.load.part, "", "no load under way: {:?}", before.load);
    assert_eq!(before.load.size, [32, 24, 4], "an install tells the size of its world");
    let loads = before.load.loads;
    session.load_blocking(&slot, Duration::from_secs(30)).expect("loads");
    let st = wait(&session, "the loaded world is installed", |st| st.generation > before.generation);
    assert_eq!(st.load.part, "", "the load is over");
    assert_eq!(st.load.loads, loads + 1, "one more finished load");
    assert_eq!(st.load.bytes, save_bytes(&slot), "the bytes it read");
    assert!(st.load.rebuild_s > 0.0 && st.load.read_s >= 0.0, "its part times: {:?}", st.load);
    assert_eq!(st.load.size, [32, 24, 4]);

    // A failed load: over, and the finished one's times stand.
    let kept = st.load.clone();
    session.load_blocking(&slot.join("missing"), Duration::from_secs(30)).expect_err("nothing to load");
    let after = session.status().load;
    assert_eq!(after.part, "");
    assert_eq!((after.loads, after.bytes, after.read_s, after.rebuild_s), (kept.loads, kept.bytes, kept.read_s, kept.rebuild_s));
}

#[test]
fn a_big_file_is_read_in_counted_chunks() {
    let scratch = Scratch::new("chunks");
    let path = scratch.0.join("big.bin");
    let len = store::READ_CHUNK * 2 + 12_345;
    let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, &data).unwrap();
    let meter = LoadMeter::default();
    meter.begin(None);
    meter.read_total(len as u64);
    let got = store::read_metered(&path, &meter).expect("reads");
    assert!(got == data, "the bytes come back whole");
    let done: Vec<u64> = meter.trace.lock().unwrap().iter().filter(|t| t.total == len as u64).map(|t| t.done).collect();
    assert!(done.len() >= 3 + 1, "read in at least three counted chunks: {done:?}");
    assert!(done.windows(2).all(|w| w[0] < w[1] || w[0] == 0), "rising: {done:?}");
    assert_eq!(done.last().copied(), Some(len as u64));
}

#[test]
fn outside_a_load_the_rebuild_steps_say_nothing() {
    let meter = LoadMeter::default();
    meter.rebuild(RebuildStep::Simulation);
    let p = meter.progress();
    assert_eq!((p.part.as_str(), p.done, p.total, p.loads), ("", 0, 0, 0));
}
