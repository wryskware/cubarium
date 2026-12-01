//! WARM-PROGRESS-TESTS: independent checks of the first-frame progress contract
//! (`WorldRenderer.warm_progress()` → {done, total, phase, ready}). Oracles come from the
//! contract, never from the stage weights or the order of phase labels:
//! - `done` never decreases within one install, `total` is fixed for it;
//! - done == total exactly when ready, and a phase is named exactly while not ready;
//! - the first delivered frame alone makes it ready (optional upgrades never hold it back);
//! - a new install resets it and completions from any earlier install are ignored;
//! - before any world it is {0, 0, "", false}, and a read never waits on renderer locks.
//! CPU only: no device, no world staged.
#![forbid(unsafe_code)]

use super::super::{Hosted, HostedOptions};
use super::*;
use std::sync::mpsc;
use std::time::Duration;

/// The stage identifiers only; their weights and labels are the implementation's choice.
fn stages() -> Vec<Stage> {
    STAGES.iter().map(|&(s, _, _)| s).collect()
}

/// Every ordering of `items` (6 stages: 720 orders, each a handful of atomic ops).
fn permutations(items: &[Stage]) -> Vec<Vec<Stage>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut out = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(i);
        for mut tail in permutations(&rest) {
            tail.insert(0, first);
            out.push(tail);
        }
    }
    out
}

/// The laws that must hold for any snapshot of an attached install.
fn assert_coherent(p: WarmProgress, what: &str) {
    assert!(p.total > 0, "{what}: an attached world must need some work, got {p:?}");
    assert!(p.done <= p.total, "{what}: done past total {p:?}");
    assert_eq!(p.done == p.total, p.ready, "{what}: done == total must hold exactly when ready {p:?}");
    assert_eq!(p.phase.is_empty(), p.ready, "{what}: a phase is named exactly while not ready {p:?}");
}

/// Rejects a stage sharing another's bit, a zero-weight stage (done == total while still not
/// ready), a completion that clears earlier ones, a repeat that counts twice, and a total that
/// moves with progress, in whatever order the stages report. Every stage reporting, in any
/// order, is the whole first-frame need: it ends ready with done == total.
#[test]
fn any_completion_order_is_monotonic_and_ready_exactly_at_done_equals_total() {
    let p = Progress::default();
    for order in permutations(&stages()) {
        let ticket = p.begin();
        let start = p.snapshot();
        assert_eq!(start.done, 0, "a new install starts from nothing {start:?}");
        assert!(!start.ready);
        assert_coherent(start, "fresh install");
        let mut before = start;
        for (i, &stage) in order.iter().enumerate() {
            p.complete(ticket, stage);
            let now = p.snapshot();
            assert_coherent(now, "after a stage");
            assert!(now.done >= before.done, "done fell {before:?} -> {now:?}");
            assert_eq!(now.total, start.total, "total moved within one install");
            // Each stage reports once more (a worker that falls back reports again).
            p.complete(ticket, stage);
            assert_eq!(p.snapshot(), now, "a repeated completion changed the snapshot");
            if i + 1 < order.len() {
                assert!(!now.ready, "ready before every stage reported ({} of {})", i + 1, order.len());
            }
            before = now;
        }
        let end = p.snapshot();
        assert!(end.ready && end.done == end.total, "every stage reported but not ready {end:?}");
    }
}

/// The first delivered frame is the end of the first-frame work: from any partial state
/// (nothing reported, the core never usable, a fixed view that never asked for it, …)
/// finishing makes it ready, done == total, no phase. Nothing optional (hardware sun, LIVE)
/// has a stage that could hold it back. Later reports for the same install change nothing.
#[test]
fn the_first_frame_makes_any_partial_install_ready() {
    let all = stages();
    let p = Progress::default();
    for subset in 0u32..(1 << all.len()) {
        let ticket = p.begin();
        for (i, &stage) in all.iter().enumerate() {
            if subset & (1 << i) != 0 {
                p.complete(ticket, stage);
            }
        }
        let partial = p.snapshot();
        assert_coherent(partial, "partial install");
        p.finish(ticket);
        let ready = p.snapshot();
        assert!(ready.ready, "subset {subset:#b}: the first frame did not make it ready {ready:?}");
        assert_eq!(ready.done, ready.total);
        assert_eq!(ready.total, partial.total, "finishing changed the total");
        assert!(ready.done >= partial.done);
        assert!(ready.phase.is_empty());
        for &stage in &all {
            p.complete(ticket, stage);
        }
        assert_eq!(p.snapshot(), ready, "a late stage report moved a ready install");
    }
}

/// Completions from the install before last, from the last one, and from one exactly 2^16
/// installs back (it aliases the current install under any 8- or 16-bit install counter)
/// neither advance, finish nor clear a partly progressed current install; only the current
/// ticket finishes it.
#[test]
fn completions_from_any_earlier_install_never_touch_the_current_one() {
    let all = stages();
    let p = Progress::default();
    let ancient = p.begin();
    p.complete(ancient, all[0]);
    // ancient + (2^16 - 3) + two_back + last + current: current is 2^16 installs on.
    for _ in 0..(1u32 << 16) - 3 {
        p.begin();
    }
    let two_back = p.begin();
    p.complete(two_back, all[1]);
    let last = p.begin();
    p.complete(last, all[2]);
    let current = p.begin();
    let fresh = p.snapshot();
    assert_eq!(fresh.done, 0, "a new install must reset {fresh:?}");
    assert!(!fresh.ready);
    p.complete(current, all[all.len() - 1]);
    let partway = p.snapshot();
    assert_coherent(partway, "current install partway");
    assert!(!partway.ready);
    for stale in [ancient, two_back, last] {
        for &stage in &all {
            p.complete(stale, stage);
        }
        p.finish(stale);
        assert_eq!(p.snapshot(), partway, "an earlier install's completion moved the current one");
    }
    p.finish(current);
    let done = p.snapshot();
    assert!(done.ready && done.done == done.total, "{done:?}");
}

fn host() -> crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
    Hosted::new(HostedOptions {
        config: root.join("config/desktop/terrarium-512.toml"),
        root: root.into(),
        screen: (160, 90),
        fps: 10.0,
        highlight_mix: 0.4,
    })
    .unwrap()
    .into()
}

/// `h.warm_progress()` on this thread while another thread holds the renderer's locks. The
/// holder lets go on request or after a 10 s deadline; a read that waited for any of them
/// only returns after the deadline, which the holder reports.
fn read_while_locked(h: &Hosted) -> WarmProgress {
    let s = &*h.shared;
    std::thread::scope(|scope| {
        let (held_tx, held_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let holder = scope.spawn(move || {
            let guards = (
                s.sink.lock().unwrap(),
                s.spare.lock().unwrap(),
                s.clock.lock().unwrap(),
                s.controls.lock().unwrap(),
                s.pick.lock().unwrap(),
                s.stats.lock().unwrap(),
                s.error.lock().unwrap(),
                s.light_wait.lock().unwrap(),
                s.core_job.lock().unwrap(),
            );
            held_tx.send(()).unwrap();
            let on_request = release_rx.recv_timeout(Duration::from_secs(10)).is_ok();
            drop(guards);
            on_request
        });
        held_rx.recv_timeout(Duration::from_secs(10)).expect("the holder never took the renderer's locks");
        let p = h.warm_progress();
        let _ = release_tx.send(());
        assert!(holder.join().unwrap(), "warm_progress waited for the renderer's locks");
        p
    })
}

/// Through the public `Hosted::warm_progress`: before any world the exact contract shape
/// {0, 0, "", false}; and reads return while another thread holds the renderer's locks,
/// before an install, partway through one and once it is ready.
#[test]
fn reads_before_attach_are_all_zero_and_never_wait_on_renderer_locks() {
    let h = host();
    let p = h.warm_progress();
    assert_eq!((p.done, p.total, p.phase, p.ready), (0, 0, "", false), "shape before attach");
    assert_eq!(read_while_locked(&h), WarmProgress::default(), "before attach, under the locks");

    let progress = &h.shared.warm_progress;
    let ticket = progress.begin();
    progress.complete(ticket, stages()[0]);
    let mid = read_while_locked(&h);
    assert!(!mid.ready && mid.done > 0 && mid.total > mid.done, "progress not visible under the locks {mid:?}");
    progress.finish(ticket);
    let end = read_while_locked(&h);
    assert!(end.ready && end.done == end.total, "{end:?}");
}
