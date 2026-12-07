//! DEV-ROWS (independent pass), through a hosted renderer with no world (no GPU): the dev
//! panel's set-by-name options (`Hosted::set_option` / `Hosted::option`) and its frame cap
//! (`Hosted::set_fps_cap`).
//!
//! Oracles from the contract, not from output: before any option is set the renderer reads
//! its config file; a known key's value reads back and reaches what the renderer draws with
//! next exactly as if the file had said it (a second renderer whose file says so is the
//! reference); an unknown key or a wrong value is refused and changes nothing, now or for a
//! renderer started later; nothing is written to the config's folder; options a renderer
//! only reads when it starts are reported as such. The values set are kept process-wide
//! (`live_option::remember`), so these tests need a process each (nextest).
#![forbid(unsafe_code)]

use super::hosted_frame_tests::TestHost;
use super::*;
use crate::voxel::live_option::Reach;
use toml::Value;

/// A folder of this test's own under the build's target folder (never the system's temp).
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = crate::manifest_dir().join("../../target/indep-scratch").join(format!("live-option-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    /// The folder's files and their bytes, by name.
    fn contents(&self) -> Vec<(String, Vec<u8>)> {
        let mut out: Vec<_> = std::fs::read_dir(&self.0).unwrap()
            .map(|e| e.unwrap())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap_or_default()))
            .collect();
        out.sort();
        out
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A hosted renderer on a presentation config file in `dir` that says `rock_look` and
/// `vine_tiles = false` (no world: the presenter idles, once a period).
fn host_in(dir: &Scratch, rock_look: &str) -> TestHost {
    let config = dir.0.join("still.toml");
    std::fs::write(
        &config,
        format!("tilt_degrees = 30.0\npx_per_voxel = 4\nlighting = \"lit\"\ntextures = false\nvine_tiles = false\n\n[render]\nrock_look = \"{rock_look}\"\n"),
    )
    .unwrap();
    let root = crate::manifest_dir().join("../..");
    Hosted::new(HostedOptions { config, root, screen: (64, 64), fps: 60.0, highlight_mix: 0.0 }).expect("a hosted renderer").into()
}

fn name(s: &str) -> Value {
    Value::String(s.into())
}

/// **Before any option is set the renderer reads its file; a set rock look reads back and
/// is drawn as the file's would be, now if the free camera is on, or when it next turns on;
/// a renderer started later starts with the latest value; nothing is written.** A's file
/// says "rose" (not the default), B's "strata". A reads "rose" with no dev-panel config in
/// force. Setting "strata" on A is reported as reaching the picture between pictures (rock),
/// reads back, and gives A's free camera exactly B's rock. With the free camera off, setting
/// "rose" back and turning it on gives the rose rock again. After "slate" is set, C, started
/// on a file that says "rose", reads "slate". A's config folder is byte for byte as written.
/// Rejects an option that only reads back (the picture untouched), one taken only by the
/// next world, a write to the config file, and a value forgotten by later renderers.
#[test]
fn live_option_indep_a_set_option_reads_back_reaches_the_free_camera_and_later_renderers() {
    let (da, db, dc) = (Scratch::new("a"), Scratch::new("b"), Scratch::new("c"));
    let a = host_in(&da, "rose");
    let b = host_in(&db, "strata");
    let written = da.contents();

    assert_eq!(a.option("render.rock_look"), Some(name("rose")), "the file's value before any set");
    assert_eq!(a.option("vine_tiles"), Some(Value::Boolean(false)));
    assert!(a.shared.live.lock().unwrap().is_none(), "no dev-panel config in force before any set");

    a.set_free(true);
    b.set_free(true);
    let rose = a.free_look().expect("free camera on").rock;
    let strata = b.free_look().expect("free camera on").rock;
    assert_ne!(rose, strata, "precondition: the two looks draw rock differently");

    assert_eq!(a.set_option("render.rock_look", name("strata")).unwrap(), Reach::Rock);
    assert_eq!(a.option("render.rock_look"), Some(name("strata")));
    assert_eq!(a.free_look().unwrap().rock, strata, "the free camera's next picture draws the set look");

    // Set while the free camera is off: it starts with the value set.
    a.set_free(false);
    assert!(!a.free_on());
    assert_eq!(a.set_option("render.rock_look", name("rose")).unwrap(), Reach::Rock);
    a.set_free(true);
    assert_eq!(a.free_look().unwrap().rock, rose, "turned on after the set: the set look");

    a.set_option("render.rock_look", name("slate")).unwrap();
    let c = host_in(&dc, "rose");
    assert_eq!(c.option("render.rock_look"), Some(name("slate")), "a renderer started later reads the latest set value over its file");

    assert_eq!(da.contents(), written, "the config folder changed: an option was written to disk");
    drop((a, b, c));
}

/// **An unknown key or a wrong value is refused and changes nothing.** On a renderer whose
/// file says rock "rose" and no vine tiles, with the free camera on: a key the config does
/// not have, a whole table, a number or an unknown name for the rock look, a word for a
/// switch and a fraction over 1 are each refused. Afterwards the options read as the file
/// says, the free camera's look is the very one it had, no dev-panel config is in force, and
/// a renderer started later reads its own file (nothing refused was kept for it). Rejects a
/// refusal that still stores the value, half-applies it to the look, or remembers it.
#[test]
fn live_option_indep_refused_values_change_nothing_now_or_later() {
    let (da, dl) = (Scratch::new("refused"), Scratch::new("refused-later"));
    let a = host_in(&da, "rose");
    a.set_free(true);
    let look = a.free_look().unwrap();
    for (key, value) in [
        ("render.no_such_option", Value::Boolean(true)),
        ("render", Value::Boolean(true)),
        ("render.rock_look", Value::Integer(3)),
        ("render.rock_look", name("marble")),
        ("vine_tiles", name("yes")),
        ("render.rock.cap", Value::Float(1.5)),
    ] {
        assert!(a.set_option(key, value.clone()).is_err(), "{key} = {value} was taken");
    }
    assert_eq!(a.option("render.rock_look"), Some(name("rose")));
    assert_eq!(a.option("vine_tiles"), Some(Value::Boolean(false)));
    assert_eq!(a.option("render.no_such_option"), None);
    assert_eq!(a.free_look().unwrap(), look, "a refused option changed the free camera's look");
    assert!(a.shared.live.lock().unwrap().is_none(), "a refused option put a dev-panel config in force");

    let later = host_in(&dl, "rose");
    assert_eq!(later.option("render.rock_look"), Some(name("rose")), "a refused value reached a later renderer");
    assert_eq!(later.option("vine_tiles"), Some(Value::Boolean(false)));
    drop((a, later));
}

/// **Setting one option changes only that option in the config the renderer reads next
/// (every world it opens), on the app's own config file; an option read only at a start is
/// reported so.** On `config/desktop/terrarium.toml`: setting each of a few options (rock,
/// meadow, horizon, haze and start-only ones) to the value it has leaves the config in force
/// equal to the file's; flipping `vine_tiles` is reported as needing a restart, reads back,
/// and the config in force differs from the file's in that field alone. Rejects a set that
/// loses or rewrites other fields on the way (the renderer's rooted asset folders, its rigs,
/// its pins), which every later world would open with.
#[test]
fn live_option_indep_a_set_option_changes_only_that_option_in_the_config_in_force() {
    let root = crate::manifest_dir().join("../..");
    let host: TestHost = Hosted::new(HostedOptions {
        config: root.join("config/desktop/terrarium.toml"), root, screen: (64, 64), fps: 60.0, highlight_mix: 0.0,
    })
    .expect("a hosted renderer on the app's config")
    .into();
    let file = host.shared.cfg.clone();
    assert_eq!(host.shared.live_cfg(), file);
    for key in ["render.rock_look", "render.meadow.sheen", "light.horizon", "light.torus_haze_enabled", "vine_tiles", "drape.cords"] {
        let v = host.option(key).unwrap_or_else(|| panic!("{key} is an option of the app's config"));
        host.set_option(key, v).unwrap_or_else(|e| panic!("{key} set to its own value: {e:#}"));
        assert!(host.shared.live_cfg() == file, "{key} set to its own value changed the config in force");
    }
    let Some(Value::Boolean(vines)) = host.option("vine_tiles") else { panic!("vine_tiles is a switch") };
    assert_eq!(host.set_option("vine_tiles", Value::Boolean(!vines)).unwrap(), Reach::Restart);
    assert_eq!(host.option("vine_tiles"), Some(Value::Boolean(!vines)));
    let mut force = host.shared.live_cfg();
    assert_eq!(force.vine_tiles, !vines);
    force.vine_tiles = vines;
    assert!(force == file, "flipping vine_tiles changed more of the config in force than vine_tiles");
}

/// **FRAME-CAP: the presenter takes a new cap while it runs, without a restart.** A renderer
/// started at 60 a second with no world: its presenter has nothing to draw, so it passes
/// once a period (`Pace::wait`'s idle bound), which `HostedStats::present_calls` counts. Capped
/// at 5, a 1 s window holds at most 5 passes (one more for the bell the change rings, one
/// for the window's edge); capped at 200, it holds at most 202 and well over the 7 that 5 a
/// second would allow (at least 20: a tenth of the cap, leaving room for a loaded machine).
/// The cap reads back clamped to 1..=1000 and a rate that is not a number is ignored.
/// Rejects a presenter that reads its cap only when started, and a cap that is not clamped.
#[test]
fn frame_cap_indep_the_presenter_takes_a_new_cap_without_a_restart() {
    let d = Scratch::new("cap");
    let host = host_in(&d, "rose");
    let passes_over = |span: Duration| {
        let c0 = host.stats().present_calls;
        std::thread::sleep(span);
        host.stats().present_calls - c0
    };

    host.set_fps_cap(5.0);
    assert_eq!(host.fps_cap(), 5.0);
    // The pass the bell wakes takes the cap; the window starts after it.
    std::thread::sleep(Duration::from_millis(50));
    let slow = passes_over(Duration::from_secs(1));
    assert!(slow <= 7, "{slow} presenter passes in 1 s capped at 5 a second");

    host.set_fps_cap(200.0);
    std::thread::sleep(Duration::from_millis(50));
    let fast = passes_over(Duration::from_secs(1));
    assert!((20..=202).contains(&fast), "{fast} presenter passes in 1 s capped at 200 a second");

    host.set_fps_cap(f64::NAN);
    host.set_fps_cap(f64::INFINITY);
    assert_eq!(host.fps_cap(), 200.0, "a rate that is not a finite number changed the cap");
    host.set_fps_cap(0.0);
    assert_eq!(host.fps_cap(), 1.0, "below one a second");
    host.set_fps_cap(1e6);
    assert_eq!(host.fps_cap(), 1000.0, "above the 'no cap' top of 1000 a second");
}

/// **Options set from another thread while the presenter runs and the app's thread works
/// the free camera never deadlock.** One thread sets options of every reach (rock, meadow,
/// horizon, haze, start-only) and the cap 300 times; another turns the free camera on and
/// off and edits its look (the controls' lock held while the config in force is read) as
/// often; the presenter passes at 1000 a second throughout. Both finish within 30 s (each
/// round is microseconds: the bound only catches a lock-order deadlock), and the options
/// read back as last set. Without a world: the GPU-side wait is in the graphics tests.
#[test]
fn live_option_indep_set_option_from_another_thread_does_not_deadlock() {
    let d = Scratch::new("threads");
    let host = Arc::new(host_in(&d, "rose"));
    host.set_fps_cap(1000.0);
    let (done, finished) = std::sync::mpsc::channel::<&'static str>();
    let setter = {
        let (host, done) = (host.clone(), done.clone());
        std::thread::spawn(move || {
            let haze = host.option("light.torus_haze_enabled");
            let horizon = host.option("light.horizon");
            for i in 0..300 {
                let rock = if i % 2 == 0 { "strata" } else { "slate" };
                host.set_option("render.rock_look", name(rock)).unwrap();
                host.set_option("render.meadow.sheen", Value::Float(0.5 + (i % 3) as f64 * 0.25)).unwrap();
                host.set_option("light.horizon", horizon.clone().unwrap()).unwrap();
                host.set_option("light.torus_haze_enabled", haze.clone().unwrap()).unwrap();
                host.set_option("vine_tiles", Value::Boolean(i % 2 == 0)).unwrap();
                host.set_fps_cap(if i % 2 == 0 { 500.0 } else { 1000.0 });
            }
            done.send("setter").unwrap();
        })
    };
    let app = {
        let host = host.clone();
        std::thread::spawn(move || {
            for i in 0..300 {
                host.set_free(i % 2 == 0);
                host.free_edit_look(|l| { let rock = l.rock; l.rock = rock; });
                let _ = host.free_look();
                let _ = host.option("render.rock_look");
            }
            done.send("app").unwrap();
        })
    };
    let bound = Instant::now() + Duration::from_secs(30);
    for _ in 0..2 {
        let left = bound.saturating_duration_since(Instant::now());
        finished.recv_timeout(left).expect("a thread setting options or working the free camera did not finish within 30 s: a deadlock");
    }
    setter.join().unwrap();
    app.join().unwrap();
    assert_eq!(host.option("render.rock_look"), Some(name("slate")), "the last value set reads back");
    assert_eq!(host.option("vine_tiles"), Some(Value::Boolean(false)));
}
