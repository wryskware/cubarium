//! LOAD-FAIL and DEV-ROWS (independent pass), through a hosted renderer drawing a world
//! (GPU; skipped without a device).
//!
//! LOAD-FAIL: `Hosted::graphics()` is what the shell's loading screen reads (through
//! `WorldRenderer.graphics_state()`). Oracle from the contract: while the world is drawn
//! through the render core and its core is being built, it says Building, with the time
//! waited growing as real time passes and no reason; once the core is built and the world
//! drawn through it, nothing (the default: idle, 0 s, no reason); the fixed view, which
//! does not wait on the core, says nothing either. The build is held by claiming the core
//! here (the store then says `Building`, as the warm-up's claim does), so the state is held
//! for as long as the test needs, never guessed from time.
//!
//! DEV-ROWS: options set from another thread while free pictures are drawn do not deadlock
//! the presenter, whose pass holds the renderer's lock and reads the controls and the
//! config in force.
#![forbid(unsafe_code)]

use super::*;
use super::super::super::warm;

/// Read `host.graphics()` until `ok` says so, at most `within`; the last reading.
fn graphics_until(host: &Hosted, within: Duration, what: &str, ok: impl Fn(&Graphics) -> bool) -> Graphics {
    let deadline = Instant::now() + within;
    loop {
        let g = host.graphics();
        if ok(&g) {
            return g;
        }
        if let Some(e) = host.error() {
            panic!("the renderer failed waiting for {what}: {e}");
        }
        assert!(Instant::now() < deadline, "{what} not within {within:?}: last {g:?}");
        // Keep frames moving so the presenter keeps passing.
        while host.take_frame().is_some() {}
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// **The graphics state says Building, with its time, while the world waits on its render
/// core, and nothing once it is drawn.** A still world drawn in the fixed view: nothing to
/// say. The core claimed (building), V pressed: within 20 s of the presenter's passes the
/// state is Building with no reason; 400 ms of real time later the time waited has grown by
/// at least 300 ms. The core then built here and the first free frame drawn: the state is
/// the default again. Rejects a presenter that never publishes the state (always idle), one
/// whose time stands still, a Building left behind once the world is drawn, and a reason
/// given where nothing failed.
#[test]
fn graphics_indep_building_while_the_core_is_built_then_nothing_once_drawn() {
    let _queues = preview_queues();
    if !gpu_here() {
        return;
    }
    let host = host("graphics-building");
    host.show_still(move || Some(candidate(24, 731)), 0, false);
    frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
    assert_eq!(host.graphics(), Graphics::default(), "the fixed view waits on no core");

    let (gpu, layout, params) = core_inputs(&host);
    assert!(warm::claim_core(&layout, &params), "nobody else has claimed the core");
    host.set_free(true);
    let first = graphics_until(&host, Duration::from_secs(20), "Building", |g| g.state == GraphicsState::Building);
    assert!(first.reason.is_empty(), "a reason while building: {:?}", first.reason);
    std::thread::sleep(Duration::from_millis(400));
    let later = graphics_until(&host, Duration::from_secs(10), "the wait to grow", |g| {
        g.state == GraphicsState::Building && g.waited_s >= first.waited_s + 0.3
    });
    assert!(later.waited_s.is_finite() && later.waited_s < 600.0, "waited {} s", later.waited_s);

    warm::build_core(&gpu, &layout, &params);
    assert_eq!(stage_of(&layout, &params), "ready");
    frames_until(&host, Duration::from_secs(60), |f| f.iter().any(|f| f.free));
    let after = graphics_until(&host, Duration::from_secs(10), "nothing to say", |g| g.state == GraphicsState::Idle);
    assert_eq!(after, Graphics::default(), "drawn through its core, the state still says something");
    host.set_free(false);
}

/// **Options set from another thread while free pictures are drawn never deadlock the
/// presenter.** A still world drawn through the free camera (its core built here). A thread
/// sets options of every reach, the horizon and haze ones taking the renderer's own lock,
/// 100 times with the cap between 30 and 1000; meanwhile this thread keeps taking frames.
/// The setter finishes within 60 s and free frames are drawn afterwards (the presenter is
/// alive), with the last rock look reading back. Rejects a lock-order deadlock between the
/// config in force, the controls and the renderer's lock.
#[test]
fn live_option_indep_options_set_while_free_pictures_are_drawn_do_not_deadlock() {
    use toml::Value;
    let _queues = preview_queues();
    if !gpu_here() {
        return;
    }
    let host = std::sync::Arc::new(host("options-threads"));
    host.show_still(move || Some(candidate(24, 732)), 0, false);
    frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
    let (gpu, layout, params) = core_inputs(&host);
    if warm::claim_core(&layout, &params) {
        warm::build_core(&gpu, &layout, &params);
    }
    host.set_free(true);
    frames_until(&host, Duration::from_secs(120), |f| f.iter().any(|f| f.free));

    let (done, finished) = std::sync::mpsc::channel();
    let setter = {
        let host = host.clone();
        std::thread::spawn(move || {
            let horizon = host.option("light.horizon").expect("light.horizon is an option");
            let Some(Value::Boolean(haze)) = host.option("light.torus_haze_enabled") else { panic!("haze is a switch") };
            for i in 0..100 {
                let rock = if i % 2 == 0 { "strata" } else { "slate" };
                host.set_option("render.rock_look", Value::String(rock.into())).unwrap();
                host.set_option("render.meadow.sheen", Value::Float(0.5 + (i % 3) as f64 * 0.25)).unwrap();
                host.set_option("light.horizon", horizon.clone()).unwrap();
                host.set_option("light.torus_haze_enabled", Value::Boolean(haze ^ (i % 2 == 0))).unwrap();
                host.set_option("vine_tiles", Value::Boolean(i % 2 == 0)).unwrap();
                host.set_fps_cap(if i % 2 == 0 { 30.0 } else { 1000.0 });
            }
            host.set_option("light.torus_haze_enabled", Value::Boolean(haze)).unwrap();
            done.send(()).unwrap();
        })
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        while host.take_frame().is_some() {}
        match finished.recv_timeout(Duration::from_millis(5)) {
            Ok(()) => break,
            Err(_) => assert!(Instant::now() < deadline, "setting options from another thread did not finish within 60 s: a deadlock"),
        }
    }
    setter.join().unwrap();
    host.free_orbit(20.0, 5.0);
    frames_until(&host, Duration::from_secs(30), |f| f.iter().any(|f| f.free));
    assert_eq!(host.option("render.rock_look"), Some(Value::String("slate".into())));
    host.set_free(false);
}
