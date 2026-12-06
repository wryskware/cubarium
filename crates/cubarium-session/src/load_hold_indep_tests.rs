//! LOAD-HOLD independent tests (TESTS-SHELL), from the owner's request ("while the gfx are
//! still loading on a world, the sim is running. can we pause the sim until the world
//! finishes loading?") and the package's stated rules, not from the implementer's tests:
//! - a hold set on a world already running at the top speed stops it at once and for as long
//!   as it lasts; a speed the player picks during the hold is the one in force after the
//!   release, and the release owes no catch-up ticks for the held time;
//! - the hold is not the player's pause: a Resume asked while held steps nothing until the
//!   release, and is in force after it;
//! - the map editor's world is never held: its water steps and runs under a hold.
//!
//! Oracles: the pacer's law (a speed of `s` owes `s` ticks a loop period, `MAX_SPEED` the
//! most), counted in the loop's own periods (the hook hears every one), never in wall time.
//! Bounds carry one period's batch at the old speed as slack (a batch cut short by the hold);
//! a burst for the held time would be the held periods times the speed, many times that.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cubarium_observatory::Command;
use serde_json::{Value, json};

use super::map_session::take_snapshot;
use crate::console::MAX_SPEED;
use crate::session::prepare_new;
use crate::{HookClock, LoopHook, Prepared, Reply, Session, SessionOptions, SimParams, WorldSpec};

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("cubarium-load-hold-indep-{tag}-{}", std::process::id()));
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

/// A tiny living world (32×24×4), cheap enough that a loop period at speed 8 is never late.
fn prepared(dir: &Path, seed: u64) -> Prepared {
    let path = dir.join("tiny.toml");
    std::fs::write(
        &path,
        "threads = 1\n\
         [world]\nwidth = 32\nheight = 24\ndepth = 4\nvoxel_m = 0.25\n\
         [world.landform]\npreset = \"default\"\n\
         [world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n\
         [world.climate]\nopening_min_s = 1.0\n\
         [world.founding]\nwater_preroll = \"simulate\"\n",
    )
    .unwrap();
    let spec = WorldSpec { config: Some(path), seed: Some(seed), ..WorldSpec::default() };
    prepare_new(&spec.sim_params().unwrap(), &spec).expect("a tiny world founds")
}

fn options() -> SessionOptions {
    SessionOptions { feed: false, exec: SimParams { threads: 1, ..SimParams::default() }, ..SessionOptions::default() }
}

/// Every period clock the loop hands its hook, in order.
type Heard = Arc<Mutex<Vec<HookClock>>>;

struct Periods(Heard);

impl LoopHook for Periods {
    fn installed(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, _: HookClock) {}
    fn period(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, _: bool, clock: HookClock) {
        self.0.lock().unwrap().push(clock);
    }
}

fn hooked(options: SessionOptions) -> (Session, Heard) {
    let session = Session::new(options);
    let heard: Heard = Arc::default();
    session.set_hook(Some(Box::new(Periods(heard.clone()))));
    (session, heard)
}

/// Wait (at most 60 s) until `done` holds.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "{what}: not within 60 s");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Wait for `n` more loop periods; the clocks of those `n` periods.
fn periods(heard: &Heard, n: usize) -> Vec<HookClock> {
    let from = heard.lock().unwrap().len();
    until(&format!("{n} loop periods"), || heard.lock().unwrap().len() >= from + n);
    heard.lock().unwrap()[from..from + n].to_vec()
}

/// A hold set while the world runs at the top speed stops it within a period and keeps it
/// still for forty more (2 s of world time at speed 1, over 2 500 ticks at this speed). The
/// player turns the speed down to 8 while held: released, the world goes on at 8 a period,
/// with no ticks owed for the forty held periods (at 8 that alone would be 320).
#[test]
fn load_hold_indep_a_hold_stops_a_world_at_top_speed_and_the_release_goes_on_at_the_speed_picked_meanwhile() {
    let scratch = Scratch::new("top");
    let p = prepared(&scratch.0, 21);
    let installed = p.world.tick();
    let (session, heard) = hooked(SessionOptions { speed: MAX_SPEED, ..options() });
    session.install(p);
    until("the world runs", || session.status().tick > installed + 10);
    assert_eq!(session.status().speed, MAX_SPEED, "fixture: the world runs at the top speed");

    session.set_view_hold(true);
    // The period under way when the hold lands may finish the tick it is in; the next steps none.
    periods(&heard, 2);
    let held_at = session.status().tick;
    let held = periods(&heard, 40);
    let st = session.status();
    assert_eq!(st.tick, held_at, "held at the top speed, the world stands still over 40 periods: {st:?}");
    assert!(held.iter().all(|c| c.stepped == 0), "no held period steps: {:?}", held.iter().map(|c| c.stepped).collect::<Vec<_>>());
    assert!(!st.paused && st.speed == MAX_SPEED, "the hold changes neither the player's pause nor speed: {st:?}");

    session.command(Command::SetSpeed(8.0));
    until("the player's new speed is taken while held", || session.status().speed == 8.0);
    assert_eq!(session.status().tick, held_at, "a speed change while held steps nothing");

    session.set_view_hold(false);
    let after = periods(&heard, 20);
    let stepped: u64 = after.iter().map(|c| c.stepped).sum();
    let ticks = session.status().tick - held_at;
    assert!(stepped > 0 && ticks > 0, "released, the world steps again");
    // 20 periods at 8 owe 160, plus at most one period's batch at the old speed cut short by
    // the hold (64) and the ticks of the periods begun since the last one counted (8).
    let most = 20 * 8 + MAX_SPEED as u64 + 8;
    assert!(ticks <= most, "released at speed 8, no burst for the held time: {ticks} ticks in 20 periods (at most {most})");
    let at_speed = after.iter().filter(|c| c.stepped == 8).count();
    assert!(at_speed >= 10, "released periods step the 8 the player picked: {:?}", after.iter().map(|c| c.stepped).collect::<Vec<_>>());
    assert!(after.iter().all(|c| !c.paused && c.speed == 8.0), "the hook hears the world running at 8");
}

/// The hold is not the pause: the player resumes a paused world while it is held; it still
/// steps nothing until the release, and then runs (the Resume is what is in force).
#[test]
fn load_hold_indep_a_resume_asked_while_held_steps_nothing_until_the_release() {
    let scratch = Scratch::new("resume");
    let p = prepared(&scratch.0, 22);
    let installed = p.world.tick();
    let (session, heard) = hooked(SessionOptions { paused: true, ..options() });
    session.set_view_hold(true);
    session.install(p);
    until("the world is installed", || session.status().running);
    session.command(Command::Resume);
    until("the player's Resume is taken while held", || !session.status().paused);
    let held = periods(&heard, 20);
    let st = session.status();
    assert_eq!((st.tick, st.stepped), (installed, 0), "resumed by the player but held: nothing steps: {st:?}");
    assert!(held.iter().all(|c| c.stepped == 0 && c.paused), "the hook hears a still world while held");
    assert!(st.view_held && !st.paused, "held, and not paused by the player: {st:?}");

    session.set_view_hold(false);
    until("released, the resumed world ticks", || session.status().tick > installed);
    let st = session.status();
    assert!(!st.paused && !st.view_held, "released: running as the player left it: {st:?}");
}

/// A flat 8×9×5 editor map with its water added (stage `live`), so its water can step and run.
fn editor_map(s: &Session) {
    let config = cubarium_voxel::Config {
        width: 8,
        height: 9,
        depth: 5,
        voxel_m: 0.2,
        initial_aquifer_head_m: 0.5,
        reentry_floor_head_m: 0.0,
        closed_water_budget: true,
        ..Default::default()
    };
    let p = Prepared {
        world: cubarium_voxel::map::flat_blank(config, Some(0.8)).unwrap(),
        flora: cubarium_voxel_flora::Flora::new(Default::default()),
        fauna: cubarium_voxel_fauna::Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "flat".into(),
        exec: SimParams { threads: 1, ..Default::default() },
    };
    reply(s, s.install_editor(p)).expect("the editor map installs");
    let got = reply(s, s.map_add_water(&json!({}))).expect("Add water");
    assert_eq!(got["water"]["stage"], "live", "fixture: the editor's water is live: {got}");
}

fn reply(s: &Session, ticket: u64) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match s.take_reply(ticket) {
            Reply::Ready(r) => return r,
            Reply::Pending => {
                assert!(Instant::now() < deadline, "ticket {ticket}: no reply in 60 s");
                std::thread::sleep(Duration::from_millis(2));
            }
            other => panic!("ticket {ticket}: {other:?}"),
        }
    }
}

fn editor_tick(s: &Session) -> u64 {
    take_snapshot(&s.to_sim).expect("an editor snapshot").world.tick()
}

/// The map editor is never held: under a hold, its water steps the ticks asked and runs when
/// switched on, as without one.
#[test]
fn load_hold_indep_the_map_editor_is_never_held() {
    let s = Session::new(options());
    editor_map(&s);
    s.set_view_hold(true);
    assert!(s.view_held(), "fixture: the hold is on");
    let t0 = editor_tick(&s);
    reply(&s, s.map_edit(&json!({"op": "water_step", "ticks": 3}))).expect("water_step");
    until("held, the editor's water steps the 3 ticks asked", || editor_tick(&s) >= t0 + 3);
    let t1 = editor_tick(&s);
    reply(&s, s.map_edit(&json!({"op": "water_run", "running": true, "speed": 4.0}))).expect("water_run");
    until("held, the editor's running water ticks", || editor_tick(&s) > t1 + 4);
    reply(&s, s.map_edit(&json!({"op": "water_run", "running": false}))).expect("water stops");
    assert!(s.view_held(), "the editor's run leaves the app's hold as set");
}
