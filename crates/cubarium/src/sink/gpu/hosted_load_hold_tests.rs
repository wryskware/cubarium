//! LOAD-HOLD: a world installed held ([`cubarium_session::Session::set_view_hold`]) on the
//! hosted renderer still gets its first version posted, packed and drawn: its first free
//! frame comes with nothing stepped (no deadlock of a renderer waiting for a tick while the
//! world waits for the renderer), and released, the world steps. A child of the frame tests,
//! for their host and terrain.
#![forbid(unsafe_code)]

use super::*;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};

#[test]
fn load_hold_a_held_world_is_drawn_with_nothing_stepped_and_steps_once_released() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let host = host("load-hold");
    // As the app's renderer: the render core only, so no frame of the world comes before the
    // core's first (`present`).
    host.set_core_only(true);
    host.free_set_size(SIZE);
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let world = terrain(&c);
    let tick = world.tick();
    let (flora, fauna) = bare();
    let exec = SimParams { threads: 1, ..SimParams::default() };
    let session = Session::new(SessionOptions { exec: exec.clone(), feed: false, ..SessionOptions::default() });
    session.set_hook(Some(host.hook()));
    session.set_view_hold(true);
    session.install(Prepared { world, flora, fauna, label: "held".into(), exec });
    let frame = until(&host, Duration::from_secs(60), "the held world's first free frame", || {
        assert_eq!(session.status().stepped, 0, "nothing is stepped while held");
        std::iter::from_fn(|| host.take_frame()).find(|f| f.free && !f.rgba.is_empty() && f.generation >= 1)
    });
    let st = session.status();
    assert_eq!((st.tick, st.stepped), (tick, 0), "drawn with nothing stepped: {st:?}");
    assert_eq!(frame.tick, tick, "the picture is of the installed tick");
    assert!(!st.paused, "the hold is not the player's pause");
    session.set_view_hold(false);
    let deadline = Instant::now() + Duration::from_secs(20);
    while session.status().tick == tick {
        assert!(Instant::now() < deadline, "released, the world steps");
        std::thread::sleep(Duration::from_millis(5));
    }
    session.set_hook(None);
    session.close();
}
