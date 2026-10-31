//! Lock-independence probes. No world is installed and no GPU is opened.
#![forbid(unsafe_code)]
use super::*;
use std::sync::mpsc;

#[test]
fn rb_stats_does_not_take_the_renderer_lock() {
    let host = super::super::hosted_frame_tests::host("rb-stats");
    std::thread::scope(|scope| {
        let host = &host;
        let held = host.shared.sink.lock().unwrap();
        let (sent, received) = mpsc::sync_channel(1);
        scope.spawn(move || {
            sent.send(host.stats()).unwrap();
        });
        let result = received.recv_timeout(Duration::from_secs(2));
        // Always release before joining, including on failure: a broken lock cannot hang the suite.
        drop(held);
        assert!(result.is_ok(), "stats waited for the renderer lock");
    });
}

#[test]
fn rb_app_calls_complete_while_the_pack_side_is_held() {
    let host = super::super::hosted_frame_tests::host("rb-controls");
    std::thread::scope(|scope| {
        let host = &host;
        let held = host.shared.pack_side.lock().unwrap();
        let (sent, received) = mpsc::channel();
        let worker = scope.spawn(move || {
            host.stats();
            sent.send("stats").unwrap();
            host.take_frame();
            sent.send("take_frame").unwrap();
            host.set_camera(2.0, [5.0, 3.0], (96, 64));
            host.set_free(true);
            host.free_orbit(12.0, 4.0);
            host.free_zoom(1.1);
            host.free_set_pointer(Some((48, 32)), 2.0);
            sent.send("camera").unwrap();
            host.pick(48, 32, 2.0);
            host.free_pick();
            sent.send("picking").unwrap();
        });
        let mut failed = None;
        for expected in ["stats", "take_frame", "camera", "picking"] {
            if received.recv_timeout(Duration::from_secs(2)).ok() != Some(expected) {
                failed = Some(expected);
                break;
            }
        }
        drop(held);
        worker.join().unwrap();
        assert!(failed.is_none(), "{:?} waited for the pack side", failed);
    });
}
