//! FREE-THREAD-TESTS: independent checks of the device's off-frame freeing thread
//! (`off_frame.rs`), written from its requirements rather than its output:
//!
//! - an owner's close (or the device's drop) has freed everything handed over before it;
//! - a hand-over never waits for the thread, even while a close waits on it;
//! - a close is bounded, and past its bound later hand-overs are freed in place;
//! - a hand-over racing a close is freed exactly once and never after the close returned;
//! - an item that panics in its drop hangs nothing and loses nothing behind it;
//! - an item may hand over or close from its own drop, in place or on the freeing thread.
//!
//! Items are probes whose drop is observable (a channel message naming the dropping thread, an
//! `Arc` count); a thread is held busy by a plug whose drop blocks on a channel the test owns.
//! Every wait is bounded and fails the test. The two GPU checks drive the real plant path (a
//! staged revision publishing and replacing its front) and skip without a device. A child of
//! `plant_stall_tests` for its feed fixtures.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::off_frame::{Freed, OffFrame};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Barrier, OnceLock};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// The longest any step here may take before the test fails.
const WAIT: Duration = Duration::from_secs(10);
/// A close bound longer than every test here: a close that returns within [`WAIT`] did not
/// give up on its bound.
const LONG: Duration = Duration::from_secs(60);

/// Runs its closure when dropped.
struct OnDrop<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

fn on_drop<F: FnOnce() + Send + 'static>(f: F) -> OnDrop<F> {
    OnDrop(Some(f))
}

/// An item that sends the id of the thread that dropped it.
fn signal(tx: Sender<ThreadId>) -> impl Send + 'static {
    on_drop(move || {
        let _ = tx.send(std::thread::current().id());
    })
}

/// Hand `off` an item that holds its thread until the returned sender sends (or `hold`
/// passes, or the sender is dropped); returns once the thread is freeing it.
fn plug(off: &OffFrame, hold: Duration) -> Sender<()> {
    let (started_tx, started) = channel();
    let (release_tx, release) = channel::<()>();
    let item = on_drop(move || {
        let _ = started_tx.send(());
        let _ = release.recv_timeout(hold);
    });
    assert_eq!(off.hand(item), Freed::Queued, "fixture: the plug goes to the freeing thread");
    started.recv_timeout(WAIT).expect("fixture: the freeing thread takes the plug");
    release_tx
}

/// Run `f` on a thread of its own and return its result, failing if it takes past `WAIT`
/// (the thread is then left: it is what hung).
fn within<T: Send + 'static>(what: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(WAIT).unwrap_or_else(|_| panic!("{what} did not return within {WAIT:?}"))
}

// --- the close is bounded ---------------------------------------------------------------------

/// **Requirement 3.** A close whose thread is stuck in an item's drop gives up after its
/// bound (not before: it did wait; not long after: it did not wait for the item), and a later
/// hand-over is freed in place on its caller. Guards a close that never times out, one that
/// returns without waiting, and one that leaves the stuck lane open to later hand-overs.
#[test]
fn a_close_past_its_bound_returns_after_the_bound_and_later_hand_overs_free_in_place() {
    let bound = Duration::from_millis(200);
    let off = OffFrame::new(2, bound);
    let release = plug(&off, LONG);
    let (behind_tx, behind) = channel();
    assert_eq!(off.hand(signal(behind_tx)), Freed::Queued);
    let (closed_tx, closed) = channel();
    std::thread::scope(|s| {
        s.spawn(|| {
            let start = Instant::now();
            off.close();
            let _ = closed_tx.send(start.elapsed());
        });
        let took = match closed.recv_timeout(bound + WAIT) {
            Ok(took) => took,
            Err(_) => {
                let _ = release.send(());
                panic!("the close waited for the stuck item far past its bound {bound:?}");
            }
        };
        assert!(took >= bound, "the close returned after {took:?}, before its bound {bound:?}");
        assert!(behind.try_recv().is_err(), "fixture: the item behind the stuck one still waits");

        let here = std::thread::current().id();
        let (late_tx, late) = channel();
        assert_eq!(off.hand(signal(late_tx)), Freed::InPlace, "a hand-over after a close that gave up went to the stuck thread");
        assert_eq!(late.try_recv().ok(), Some(here), "the late item was not freed on its caller before the hand-over returned");

        // The thread left running still frees what it held once it is unstuck.
        release.send(()).unwrap();
        behind.recv_timeout(WAIT).expect("the left thread never freed the item queued behind the stuck one");
    });
}

const CHILD: &str = "CUBARIUM_FREE_THREAD_TESTS_CHILD";

/// Not a test of its own: [`a_close_past_its_bound_says_so_on_stderr`] runs it in a child
/// process ("late": the close gives up on its bound; "in time": the thread finishes first).
#[test]
#[ignore = "run in a child process by a_close_past_its_bound_says_so_on_stderr"]
fn child_close() {
    let Ok(mode) = std::env::var(CHILD) else { return };
    let bound = Duration::from_millis(50);
    let off = OffFrame::new(2, bound);
    let release = plug(&off, WAIT);
    if mode == "late" {
        off.close();
        release.send(()).unwrap();
    } else {
        release.send(()).unwrap();
        off.close();
    }
}

/// **Requirement 3, the process boundary.** A close that gives up says so on stderr: the
/// child whose close gives up writes a line to stderr that the child whose close finished in
/// time does not. Guards a close that leaves its thread silently.
#[test]
fn a_close_past_its_bound_says_so_on_stderr() {
    let name = concat!(module_path!(), "::child_close").split_once("::").expect("crate prefix").1;
    let run = |mode: &str| -> Vec<String> {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--ignored", "--nocapture", "--test-threads", "1"])
            .env(CHILD, mode)
            .output()
            .expect("the test binary runs as a child");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && stdout.contains("1 passed"), "fixture: the {mode} child ran its one test:\n{stdout}");
        String::from_utf8_lossy(&out.stderr).lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect()
    };
    let in_time = run("in time");
    let late = run("late");
    let said: Vec<&String> = late.iter().filter(|l| !in_time.contains(l)).collect();
    assert!(!said.is_empty(), "a close that gave up on its bound wrote nothing to stderr (late: {late:?}; in time: {in_time:?})");
}

// --- the frame thread never waits ---------------------------------------------------------------

/// **Requirement 2.** While a close waits on a busy thread, a hand-over from another thread
/// returns at once (freed in place: the queue is full and closing). Guards a close that holds
/// the lock while it waits, which would stall the frame thread for the whole bound.
#[test]
fn a_hand_over_while_a_close_waits_on_a_busy_thread_returns_at_once() {
    let off = OffFrame::new(2, LONG);
    let release = plug(&off, LONG);
    let queued = Arc::new(());
    assert_eq!(off.hand(queued.clone()), Freed::Queued);
    assert_eq!(off.hand(queued.clone()), Freed::Queued);
    let (closed_tx, closed) = channel();
    let (handed_tx, handed) = channel();
    std::thread::scope(|s| {
        s.spawn(|| {
            off.close();
            let _ = closed_tx.send(());
        });
        // Not a readiness wait: whether or not the close has begun, the hand-over below must
        // return at once; the pause only lets the close reach its wait so the check has teeth.
        assert!(closed.recv_timeout(Duration::from_millis(200)).is_err(), "the close returned while the thread held the plug");
        s.spawn(|| {
            let (tx, rx) = channel();
            let freed = off.hand(signal(tx));
            let _ = handed_tx.send((freed, rx.try_recv().ok(), std::thread::current().id()));
        });
        let got = handed.recv_timeout(WAIT);
        release.send(()).unwrap();
        let (freed, freed_on, caller) = got.expect("a hand-over waited for a close that was waiting on the thread");
        assert_eq!(freed, Freed::InPlace);
        assert_eq!(freed_on, Some(caller), "freed in place, on its caller, before the hand-over returned");
        closed.recv_timeout(WAIT).expect("the close returns once the plug goes");
        assert_eq!(Arc::strong_count(&queued), 1, "the close returned before the queued items were freed");
    });
}

// --- a hand-over racing a close ------------------------------------------------------------------

/// What became of the probes of one race round.
struct Ledger {
    drops: Vec<AtomicU32>,
    /// Drops on any thread but the handing one: the freeing thread's.
    off_caller: AtomicUsize,
    caller: OnceLock<ThreadId>,
}

struct Probe {
    id: usize,
    ledger: Arc<Ledger>,
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.ledger.drops[self.id].fetch_add(1, SeqCst);
        if self.ledger.caller.get() != Some(&std::thread::current().id()) {
            self.ledger.off_caller.fetch_add(1, SeqCst);
        }
    }
}

/// **Requirement 4.** A hander and a closer start together at a barrier, 200 rounds, half
/// with the thread already running. Every probe is dropped exactly once; one freed in place is
/// dropped before its hand-over returns; one handed after the close returned is never queued;
/// and the freeing thread drops nothing after the close returned (its drop count then is
/// final). Guards a hand-over that slips into a queue the close no longer waits for, a lost
/// or doubly freed item, and a close that returns before the thread is done.
#[test]
fn a_hand_over_racing_a_close_is_freed_once_and_never_after_the_close_returned() {
    const ROUNDS: usize = 200;
    const ITEMS: usize = 6;
    let (mut queued, mut in_place) = (0, 0);
    for round in 0..ROUNDS {
        let off = OffFrame::new(2, WAIT);
        let ledger = Arc::new(Ledger {
            drops: (0..=ITEMS).map(|_| AtomicU32::new(0)).collect(),
            off_caller: AtomicUsize::new(0),
            caller: OnceLock::new(),
        });
        let warm = round % 2 == 1;
        if warm {
            assert_eq!(off.hand(Probe { id: ITEMS, ledger: ledger.clone() }), Freed::Queued, "fixture: the warm-up item starts the thread");
        }
        let barrier = Barrier::new(2);
        let closed = AtomicBool::new(false);
        // The close starts once `gate` hand-overs have returned: 0 is the free race, and the
        // other rounds put the close at every point of the hander's run, so both outcomes are
        // reached whichever thread the scheduler favours (under load the close won every free
        // race: 0 queued of 1200).
        let gate = round % (ITEMS + 1);
        let handed = AtomicUsize::new(0);
        let (outcomes, final_at_close) = std::thread::scope(|s| {
            let hander = s.spawn(|| {
                ledger.caller.set(std::thread::current().id()).unwrap();
                barrier.wait();
                (0..ITEMS)
                    .map(|id| {
                        let after_close = closed.load(SeqCst);
                        let freed = off.hand(Probe { id, ledger: ledger.clone() });
                        if freed == Freed::InPlace {
                            assert_eq!(ledger.drops[id].load(SeqCst), 1, "round {round}: item {id} freed in place was not dropped before its hand-over returned");
                        }
                        assert!(!(after_close && freed == Freed::Queued), "round {round}: item {id} was queued after the close returned");
                        handed.fetch_add(1, SeqCst);
                        freed
                    })
                    .collect::<Vec<_>>()
            });
            let closer = s.spawn(|| {
                barrier.wait();
                let deadline = std::time::Instant::now() + WAIT;
                while handed.load(SeqCst) < gate {
                    assert!(std::time::Instant::now() < deadline, "round {round}: the hander never reached {gate} hand-overs");
                    std::thread::yield_now();
                }
                off.close();
                let at_close = ledger.off_caller.load(SeqCst);
                closed.store(true, SeqCst);
                at_close
            });
            (hander.join().expect("hander"), closer.join().expect("closer"))
        });
        drop(off);
        for id in 0..ITEMS + usize::from(warm) {
            assert_eq!(ledger.drops[id].load(SeqCst), 1, "round {round}: item {id} was dropped {} times", ledger.drops[id].load(SeqCst));
        }
        assert_eq!(
            ledger.off_caller.load(SeqCst),
            final_at_close,
            "round {round}: the freeing thread dropped items after the close returned"
        );
        queued += outcomes.iter().filter(|&&f| f == Freed::Queued).count();
        in_place += outcomes.iter().filter(|&&f| f == Freed::InPlace).count();
    }
    assert!(queued > 0 && in_place > 0, "fixture: the race saw both outcomes ({queued} queued, {in_place} in place)");
}

// --- items whose drop misbehaves ---------------------------------------------------------------

/// **Requirement 5.** An item that panics in its drop on the freeing thread: the item queued
/// behind it is still freed, a hand-over afterwards neither hangs nor is lost, the close
/// returns well before its bound, and a hand-over after the close frees in place. Guards a
/// close that waits out its bound (or forever) on a thread that died, and a hand-over sent to
/// a dead queue and lost.
#[test]
fn an_item_that_panics_in_its_drop_hangs_nothing_and_loses_nothing_behind_it() {
    let off = Arc::new(OffFrame::new(2, LONG));
    let release = plug(&off, WAIT);
    assert_eq!(off.hand(on_drop(|| panic!("FREE-THREAD-TESTS: an item that panics in its drop"))), Freed::Queued);
    let (behind_tx, behind) = channel();
    assert_eq!(off.hand(signal(behind_tx)), Freed::Queued);
    release.send(()).unwrap();
    behind.recv_timeout(WAIT).expect("the item queued behind the panicking one was never freed");

    let (after_tx, after) = channel();
    let o = off.clone();
    let _ = within("a hand-over after the thread panicked", move || o.hand(signal(after_tx)));
    let o = off.clone();
    within("a close after the thread panicked", move || o.close());
    after.try_recv().expect("an item handed over after the panic was not freed by the time the close returned");

    let (last_tx, last) = channel();
    assert_eq!(off.hand(signal(last_tx)), Freed::InPlace);
    assert_eq!(last.try_recv().ok(), Some(std::thread::current().id()));
}

/// **Requirement 6, in place.** An item freed in place (the queue is full) whose drop hands
/// over and then closes the owner returns, its own hand-over freed in place, and the close
/// still waits for what was queued. Guards an in-place item freed under the lock, whose
/// hand-over or close would then deadlock the frame thread.
#[test]
fn an_item_freed_in_place_may_hand_over_and_close_from_its_drop() {
    let off = Arc::new(OffFrame::new(2, LONG));
    let release = plug(&off, WAIT);
    let queued = Arc::new(());
    assert_eq!(off.hand(queued.clone()), Freed::Queued);
    assert_eq!(off.hand(queued.clone()), Freed::Queued);
    let (inner_tx, inner) = channel();
    let o = off.clone();
    let reentrant = on_drop(move || {
        let freed = o.hand(signal(inner_tx));
        assert_eq!(freed, Freed::InPlace, "the queue is full: the inner item frees in place");
        release.send(()).unwrap();
        o.close();
    });
    let o = off.clone();
    let freed = within("a hand-over whose in-place item hands over and closes", move || o.hand(reentrant));
    assert_eq!(freed, Freed::InPlace);
    inner.try_recv().expect("the inner item was freed before the outer hand-over returned");
    assert_eq!(Arc::strong_count(&queued), 1, "the close inside the item's drop did not wait for the queued items");
}

/// **Requirements 1 and 6.** An item's drop closes its owner on the freeing thread (it cannot
/// wait for itself, so it returns), while the thread still has an item handed over before it.
/// A close the owner then makes from outside, as the device's drop does, must wait for that
/// item, not return because the queue already reads closed.
#[test]
fn a_close_after_one_made_on_the_freeing_thread_still_waits_for_what_the_thread_holds() {
    let off = Arc::new(OffFrame::new(2, LONG));
    let release = plug(&off, WAIT);
    let (a_closed_tx, a_closed) = channel();
    let o = off.clone();
    assert_eq!(off.hand(on_drop(move || {
        o.close();
        let _ = a_closed_tx.send(());
    })), Freed::Queued);
    let (b_started_tx, b_started) = channel();
    let (b_release_tx, b_release) = channel::<()>();
    let held = Arc::new(());
    let weak = Arc::downgrade(&held);
    assert_eq!(off.hand(on_drop(move || {
        let _ = b_started_tx.send(());
        let _ = b_release.recv_timeout(WAIT);
        drop(held);
    })), Freed::Queued);
    release.send(()).unwrap();
    a_closed.recv_timeout(WAIT).expect("a close made on the freeing thread returned");
    b_started.recv_timeout(WAIT).expect("fixture: the thread frees the item queued behind");

    let (closed_tx, closed) = channel();
    let o = off.clone();
    let w = weak.clone();
    std::thread::spawn(move || {
        o.close();
        let _ = closed_tx.send(w.strong_count());
    });
    // The item is held by the test, so a close that waits cannot return in this window.
    let early = closed.recv_timeout(Duration::from_millis(200));
    b_release_tx.send(()).unwrap();
    assert!(early.is_err(), "the owner's close returned while the freeing thread still held an item handed over before it");
    let left = closed.recv_timeout(WAIT).expect("the owner's close returned");
    assert_eq!(left, 0, "the owner's close returned before the item was freed");
}

// --- the real path: a published revision's replaced front ---------------------------------------

/// Stands 1.. in a row of `n`, a dense edit for a revision budget below `n`.
fn edit(shape: u32, n: u32, z: u32) -> Vec<GpuInstance> {
    (0..n).map(|i| stand(10 + i, shape, 8 + 6 * i, z)).collect()
}

/// Frames until the feed publishes the revision staged for `records` (budget 2, so staged).
fn publish(gpu: &Gpu, f: &mut LifeFeed, records: &[GpuInstance], clock: &mut f32) {
    f.upsert(records);
    let r0 = f.out().revision;
    for _ in 0..12 {
        *clock += 0.1;
        frame(gpu, f, *clock);
        if f.out().revision > r0 && !f.staging_revision() {
            return;
        }
    }
    panic!("fixture: the staged revision never published");
}

fn staged_feed(gpu: &Gpu) -> (LifeFeed, u32) {
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(gpu, DIMS, true, &lib).unwrap();
    f.set_timing(timing());
    f.set_revision_budget(2);
    f.upsert(&[stand(1, shape, 4, 4)]);
    frame(gpu, &mut f, 0.0);
    (f, shape)
}

/// **Requirement 1, end to end.** The freeing thread is held busy; a staged revision
/// publishes, so its replaced front waits behind the plug; the feed goes; the device is
/// dropped. When the drop returns, the front has been freed (every copy of the feed's shape
/// library let go). Guards a device whose drop leaves the front to a thread it no longer
/// waits for, the exit-time `vkDestroyDevice` race this commit fixes.
#[test]
fn a_front_published_while_the_thread_is_busy_is_freed_before_the_devices_drop_returns() {
    let Some(gpu) = open() else { return };
    let (mut f, shape) = staged_feed(&gpu);
    let weak = std::sync::Arc::downgrade(&f.models);
    // The plug lets itself go after a while (no thread of the test can release it while the
    // drop below runs); the fixture check below fails if it went before the drop began.
    let _release = plug(&gpu.off_frame, Duration::from_secs(2));
    let mut clock = 0.0;
    publish(&gpu, &mut f, &edit(shape, 6, 30), &mut clock);
    assert!(gpu.take_errors().is_empty());
    drop(f);
    assert!(weak.strong_count() >= 1, "fixture: the replaced front still waits behind the plug when the device goes");
    drop(gpu);
    assert_eq!(weak.strong_count(), 0, "the device's drop returned before the front handed to its thread was freed");
}

/// **Requirements 1 and 7.** The app's explicit close while the device lives on (warm.rs at
/// quit, a renderer still holding it): the close returns having freed the front queued behind
/// a busy thread; a revision published after it frees its replaced front in place, before the
/// frame that published it returns; and nothing waits. Guards a close that waits only in the
/// device's drop, and a front after the close sent to a thread nobody joins.
#[test]
fn after_the_apps_explicit_close_a_replaced_front_is_freed_in_place() {
    let Some(gpu) = open() else { return };
    let (mut f, shape) = staged_feed(&gpu);
    let weak = std::sync::Arc::downgrade(&f.models);
    let release = plug(&gpu.off_frame, LONG);
    let mut clock = 0.0;
    publish(&gpu, &mut f, &edit(shape, 6, 30), &mut clock);
    assert_eq!(weak.strong_count(), 2, "fixture: the feed and its replaced front, waiting behind the plug");
    let (o, w) = (&gpu, &weak);
    std::thread::scope(|s| {
        let (closed_tx, closed) = channel();
        s.spawn(move || {
            o.close_off_frame();
            let _ = closed_tx.send(w.strong_count());
        });
        // The plug is the test's, so a close that waits cannot return in this window.
        let early = closed.recv_timeout(Duration::from_millis(200));
        release.send(()).unwrap();
        assert!(early.is_err(), "the explicit close returned while the thread still held what was handed to it");
        let left = closed.recv_timeout(WAIT).expect("the explicit close returned");
        assert_eq!(left, 1, "the explicit close returned before the front queued behind the plug was freed");
    });

    let start = Instant::now();
    publish(&gpu, &mut f, &edit(shape, 6, 50), &mut clock);
    assert_eq!(weak.strong_count(), 1, "a front replaced after the close was not freed in place by its publishing frame");
    assert!(start.elapsed() < WAIT, "publishing after the close waited");
    let (tx, rx) = channel();
    assert_eq!(gpu.free_off_frame(signal(tx)), Freed::InPlace);
    assert_eq!(rx.try_recv().ok(), Some(std::thread::current().id()));
    assert!(gpu.take_errors().is_empty());
}
