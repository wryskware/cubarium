//! LOAD-HOLD: the app's view hold ([`Session::set_view_hold`]). While held, a living world
//! installed (founded, loaded, switched to) steps no tick, yet its hook hears the install and
//! every loop period, so a renderer gets its first version; on release the world goes on as
//! the player's own pause and speed say, which the hold never touches. A session never asked
//! steps as before. Expectations come from the requirement and the pacer's law (a speed of 3
//! owes exactly 3 ticks a loop period), never from a run's output.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cubarium_observatory::Command;

use crate::session::prepare_new;
use crate::{HookClock, LoopHook, Prepared, Session, SessionOptions, SimParams, WorldSpec};

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("cubarium-load-hold-{tag}-{}", std::process::id()));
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

fn tiny_config(dir: &Path) -> PathBuf {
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
    path
}

fn prepared(dir: &Path, seed: u64) -> Prepared {
    let spec = WorldSpec { config: Some(tiny_config(dir)), seed: Some(seed), ..WorldSpec::default() };
    prepare_new(&spec.sim_params().unwrap(), &spec).expect("a tiny world founds")
}

fn options() -> SessionOptions {
    SessionOptions { exec: SimParams { threads: 2, ..SimParams::default() }, ..SessionOptions::default() }
}

/// Every clock the loop hands its hook: `(install, clock)`, the install's first.
type Seen = Arc<Mutex<Vec<(bool, HookClock)>>>;

struct Clocks(Seen);

impl LoopHook for Clocks {
    fn installed(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, clock: HookClock) {
        self.0.lock().unwrap().push((true, clock));
    }
    fn period(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, _: bool, clock: HookClock) {
        self.0.lock().unwrap().push((false, clock));
    }
}

fn hooked(options: SessionOptions) -> (Session, Seen) {
    let session = Session::new(options);
    let seen: Seen = Arc::default();
    session.set_hook(Some(Box::new(Clocks(seen.clone()))));
    (session, seen)
}

fn wait(session: &Session, what: &str, until: impl Fn(&crate::Status) -> bool) -> crate::Status {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let st = session.status();
        if until(&st) {
            return st;
        }
        assert!(Instant::now() < deadline, "timed out waiting until {what}: {st:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Wait for `n` more loop periods than the hook has heard so far; the clocks heard, all.
fn periods(seen: &Seen, n: usize) -> Vec<(bool, HookClock)> {
    let count = |s: &Seen| s.lock().unwrap().iter().filter(|(install, _)| !install).count();
    let want = count(seen) + n;
    let deadline = Instant::now() + Duration::from_secs(30);
    while count(seen) < want {
        assert!(Instant::now() < deadline, "{n} loop periods within 30 s");
        std::thread::sleep(Duration::from_millis(5));
    }
    seen.lock().unwrap().clone()
}

/// Held from before the install: the world stands at its installed tick with nothing stepped
/// over twenty periods (about twenty ticks had it run), its player state untouched (running,
/// speed 1, not paused) and no paused flag set; the hook hears the install and every period,
/// each saying paused (a renderer's clock and wind stand still) with nothing stepped. Released,
/// it ticks, and the hook hears it running.
#[test]
fn load_hold_a_held_install_steps_nothing_its_hook_hears_every_period_and_release_runs_it() {
    let scratch = Scratch::new("held");
    let p = prepared(&scratch.0, 5);
    let tick = p.world.tick();
    let (session, seen) = hooked(options());
    session.set_view_hold(true);
    assert!(session.view_held() && session.status().view_held);
    session.install(p);
    wait(&session, "the world is installed", |st| st.running && st.generation == 1);
    let heard = periods(&seen, 20);
    let st = session.status();
    assert_eq!((st.tick, st.stepped), (tick, 0), "a held world steps nothing: {st:?}");
    assert!(!st.paused && st.speed == 1.0, "the player's pause and speed are untouched by the hold: {st:?}");
    assert!(heard[0].0 && heard[0].1.tick == tick, "the install is heard first, at the installed tick: {heard:?}");
    assert!(heard.iter().filter(|(install, _)| !install).count() >= 20, "every period reaches the hook");
    for (_, c) in &heard {
        assert!(c.paused && c.stepped == 0 && c.tick == tick, "a held world is still to its hook: {c:?}");
    }

    session.set_view_hold(false);
    assert!(!session.status().view_held);
    wait(&session, "the released world ticks", |st| st.tick > tick);
    let after = periods(&seen, 3);
    let (_, last) = after.last().unwrap();
    assert!(!last.paused, "released, the hook hears the world running: {last:?}");
    assert!(!session.status().paused);
}

/// Held at speed 3 (the player's), the status keeps speed 3 and nothing is stepped; released,
/// every period that steps steps exactly 3 (the pacer's law at speed 3), so no debt built up
/// during the hold is paid in a burst.
#[test]
fn load_hold_release_goes_on_at_the_players_speed_with_no_burst() {
    let scratch = Scratch::new("speed");
    let p = prepared(&scratch.0, 6);
    let tick = p.world.tick();
    let (session, seen) = hooked(SessionOptions { speed: 3.0, ..options() });
    session.set_view_hold(true);
    session.install(p);
    wait(&session, "the world is installed", |st| st.running && st.generation == 1);
    periods(&seen, 10);
    let st = session.status();
    assert_eq!((st.tick, st.stepped, st.speed), (tick, 0, 3.0), "held at speed 3: {st:?}");
    let from = seen.lock().unwrap().len();
    session.set_view_hold(false);
    wait(&session, "the released world ticks", |st| st.tick > tick);
    let heard = periods(&seen, 10);
    let stepped: Vec<u64> = heard[from..].iter().filter(|(install, _)| !install).map(|(_, c)| c.stepped).collect();
    assert!(stepped.contains(&3), "released at speed 3, periods step 3: {stepped:?}");
    assert!(stepped.iter().all(|&n| n == 0 || n == 3), "a period steps the speed's 3 ticks, never a catch-up: {stepped:?}");
    assert_eq!(session.status().speed, 3.0);
}

/// The hold is not the pause: a session made paused, held and released, stays paused (no tick
/// over twenty periods) until the player resumes it; and a pause the player asks for during the
/// hold is kept after the release.
#[test]
fn load_hold_a_paused_world_stays_paused_after_release_and_a_pause_asked_while_held_is_kept() {
    let scratch = Scratch::new("paused");
    for pause_while_held in [false, true] {
        let p = prepared(&scratch.0, 7);
        let tick = p.world.tick();
        let (session, seen) = hooked(SessionOptions { paused: !pause_while_held, ..options() });
        session.set_view_hold(true);
        session.install(p);
        wait(&session, "the world is installed", |st| st.running && st.generation == 1);
        if pause_while_held {
            session.command(Command::Pause);
            wait(&session, "paused while held", |st| st.paused);
        }
        periods(&seen, 5);
        session.set_view_hold(false);
        periods(&seen, 20);
        let st = session.status();
        assert!(st.paused && st.tick == tick && st.stepped == 0, "released, a paused world stays paused (pause while held {pause_while_held}): {st:?}");
        session.command(Command::Resume);
        wait(&session, "resumed by the player, it ticks", |st| st.tick > tick);
    }
}

/// A save taken while the loaded world is held carries the tick it was loaded at, and one taken
/// after the release only the ticks stepped since. No timed autosave runs in the session; the
/// app's thread asks the status's `view_held` and skips (crates/cubarium-godot autosave).
#[test]
fn load_hold_a_save_during_the_hold_carries_the_loaded_tick() {
    let scratch = Scratch::new("save");
    let (a, b, c) = (scratch.0.join("a"), scratch.0.join("b"), scratch.0.join("c"));
    let saved = {
        let session = Session::new(SessionOptions { paused: true, ..options() });
        session.install(prepared(&scratch.0, 8));
        wait(&session, "the world is installed", |st| st.running);
        session.save_blocking(&a, Duration::from_secs(30)).expect("the first save").tick
    };
    let (session, seen) = hooked(options());
    session.set_view_hold(true);
    session.load(&a);
    wait(&session, "the save is loaded", |st| st.running && st.generation == 1);
    periods(&seen, 20);
    let held = session.save_blocking(&b, Duration::from_secs(30)).expect("a save while held");
    assert_eq!(held.tick, saved, "a save while held is at the loaded tick");
    assert_eq!(session.status().stepped, 0);
    session.set_view_hold(false);
    wait(&session, "the released world ticks", |st| st.tick > saved);
    let after = session.save_blocking(&c, Duration::from_secs(30)).expect("a save after the release");
    assert!(after.tick > saved, "after the release only stepped ticks are added");
    assert!(after.tick - saved <= session.status().stepped, "{} ticks over {} stepped", after.tick - saved, session.status().stepped);
}

/// A load that fails under the hold (the app then clears its loading screen and the hold)
/// leaves the running world installed and held, and the release lets it go on; nothing of the
/// failed load stays behind to hold it.
#[test]
fn load_hold_a_failed_load_under_the_hold_leaves_nothing_after_the_release() {
    let scratch = Scratch::new("failed");
    let p = prepared(&scratch.0, 9);
    let (session, seen) = hooked(options());
    session.install(p);
    wait(&session, "the world is installed", |st| st.running && st.generation == 1);
    session.set_view_hold(true);
    periods(&seen, 2);
    session.load(&scratch.0.join("no-such-save"));
    let deadline = Instant::now() + Duration::from_secs(30);
    while !session.take_notices().iter().any(|n| n.kind == "load_failed") {
        assert!(Instant::now() < deadline, "the load fails");
        std::thread::sleep(Duration::from_millis(5));
    }
    let tick = session.status().tick;
    periods(&seen, 10);
    let st = session.status();
    assert_eq!((st.generation, st.tick), (1, tick), "the running world stays, held: {st:?}");
    session.set_view_hold(false);
    wait(&session, "released, the running world ticks", |st| st.tick > tick);
}

/// A second world installed while the first is still held (opened while it loads) is held too,
/// at its own installed tick, until the one release.
#[test]
fn load_hold_a_second_world_opened_while_held_is_held_until_the_release() {
    let scratch = Scratch::new("second");
    let (first, second) = (prepared(&scratch.0, 10), prepared(&scratch.0, 11));
    let tick = second.world.tick();
    let (session, seen) = hooked(options());
    session.set_view_hold(true);
    session.install(first);
    wait(&session, "the first world is installed", |st| st.generation == 1);
    session.install(second);
    wait(&session, "the second world is installed", |st| st.running && st.generation == 2);
    periods(&seen, 10);
    let st = session.status();
    assert_eq!((st.tick, st.stepped), (tick, 0), "the second world is held too: {st:?}");
    session.set_view_hold(false);
    wait(&session, "released, the second world ticks", |st| st.tick > tick);
}

/// A session never asked to hold (headless runs, probes, captures) steps its world as before:
/// within twenty periods of the install it has ticked, and its hook hears it running.
#[test]
fn load_hold_a_session_never_asked_steps_as_before() {
    let scratch = Scratch::new("never");
    let p = prepared(&scratch.0, 12);
    let tick = p.world.tick();
    let (session, seen) = hooked(options());
    session.install(p);
    wait(&session, "the world is installed", |st| st.running && st.generation == 1);
    let heard = periods(&seen, 20);
    let st = session.status();
    assert!(!st.view_held && st.tick > tick && st.stepped > 0, "a session never asked steps: {st:?}");
    assert!(!heard[0].1.paused, "its install is heard running: {:?}", heard[0]);
}
