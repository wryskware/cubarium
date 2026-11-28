//! FREE-THREAD: the freeing thread's owner waits for what it holds, and a hand-over never
//! waits for it. Items here are probes whose drop is observable (an `Arc` count, or a message
//! naming the thread that dropped it); the thread is held busy by a plug whose drop blocks
//! until the test lets it go. Every wait is bounded.
use super::*;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

const WAIT: Duration = Duration::from_secs(10);

/// Runs its closure when dropped.
struct OnDrop<F: FnOnce() + Send>(Option<F>);

impl<F: FnOnce() + Send> Drop for OnDrop<F> {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

fn on_drop<F: FnOnce() + Send>(f: F) -> OnDrop<F> {
    OnDrop(Some(f))
}

/// An item that says which thread dropped it.
fn named(tx: Sender<Option<String>>) -> impl Send + 'static {
    on_drop(move || {
        let _ = tx.send(std::thread::current().name().map(str::to_owned));
    })
}

/// Hand `off` a plug and return once its thread is freeing it; the thread then holds it
/// until the returned sender sends (or is dropped).
fn plug(off: &OffFrame) -> Sender<()> {
    let (started_tx, started) = channel();
    let (release_tx, release) = channel::<()>();
    let item = on_drop(move || {
        let _ = started_tx.send(());
        let _ = release.recv_timeout(WAIT);
    });
    assert_eq!(off.hand(item), Freed::Queued, "the first hand-over goes to the thread");
    started.recv_timeout(WAIT).expect("the freeing thread takes the plug");
    release_tx
}

fn freed_by(rx: &Receiver<Option<String>>) -> Option<String> {
    rx.recv_timeout(WAIT).expect("the item was dropped")
}

#[test]
fn close_waits_for_the_item_the_thread_holds_and_every_queued_one() {
    let off = OffFrame::new(2, WAIT);
    let release = plug(&off);
    let held = Arc::new(());
    assert_eq!(off.hand(held.clone()), Freed::Queued);
    assert_eq!(off.hand(held.clone()), Freed::Queued);
    let (closed_tx, closed) = channel();
    std::thread::scope(|s| {
        s.spawn(|| {
            off.close();
            closed_tx.send(Arc::strong_count(&held)).unwrap();
        });
        // The thread holds the plug, so the close cannot have finished yet.
        assert!(closed.recv_timeout(Duration::from_millis(100)).is_err(), "the close returned while the thread held the plug");
        release.send(()).unwrap();
        let left = closed.recv_timeout(WAIT).expect("the close returned once the plug went");
        assert_eq!(left, 1, "the close returned before the queued items were freed");
    });
}

#[test]
fn a_hand_over_after_the_close_frees_in_place() {
    // Closed with the thread running, and closed before any thread started.
    for started in [true, false] {
        let off = OffFrame::new(2, WAIT);
        if started {
            let early = Arc::new(());
            assert_eq!(off.hand(early.clone()), Freed::Queued);
            off.close();
            assert_eq!(Arc::strong_count(&early), 1, "the close waited for the queued item");
        } else {
            off.close();
        }
        off.close();
        let (tx, rx) = channel();
        assert_eq!(off.hand(named(tx)), Freed::InPlace, "started {started}");
        let here = std::thread::current().name().map(str::to_owned);
        assert_eq!(rx.try_recv().expect("freed before the hand-over returned"), here, "started {started}");
    }
}

#[test]
fn a_full_queue_frees_in_place_and_returns_at_once() {
    let off = OffFrame::new(2, WAIT);
    let release = plug(&off);
    let queued = Arc::new(());
    assert_eq!(off.hand(queued.clone()), Freed::Queued);
    assert_eq!(off.hand(queued.clone()), Freed::Queued);
    // The thread is held by the plug: a hand-over that waited for room would not return
    // until the plug's own bound, and would then be queued.
    let (tx, rx) = channel();
    assert_eq!(off.hand(named(tx)), Freed::InPlace);
    let here = std::thread::current().name().map(str::to_owned);
    assert_eq!(rx.try_recv().expect("freed before the hand-over returned"), here);
    assert_eq!(Arc::strong_count(&queued), 3, "the queued items wait for the thread");
    release.send(()).unwrap();
    off.close();
    assert_eq!(Arc::strong_count(&queued), 1);
}

/// An item that owns the last reference to the owner: its drop, on the freeing thread,
/// drops the owner, whose close cannot wait for its own thread. It returns, and the thread
/// still frees what was queued behind the item.
#[test]
fn an_item_dropping_the_last_owner_on_the_freeing_thread_does_not_wait_for_itself() {
    let off = Arc::new(OffFrame::new(2, WAIT));
    let release = plug(&off);
    let (owner_tx, owner_gone) = channel();
    let owner = off.clone();
    let last = on_drop(move || {
        drop(owner);
        let _ = owner_tx.send(std::thread::current().name().map(str::to_owned));
    });
    assert_eq!(off.hand(last), Freed::Queued);
    let (behind_tx, behind) = channel();
    assert_eq!(off.hand(named(behind_tx)), Freed::Queued);
    drop(off);
    release.send(()).unwrap();
    let thread = Some("plant front drop".to_owned());
    assert_eq!(freed_by(&owner_gone), thread, "the owner's drop returned on the freeing thread");
    assert_eq!(freed_by(&behind), thread, "the item queued behind it is still freed");
}

/// The device's drop waits for what was handed to it.
#[test]
fn a_dropped_device_has_freed_what_its_frames_handed_off() {
    let gpu = match super::super::Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            println!("skipped: no GPU device ({e:#})");
            return;
        }
    };
    let release = plug(&gpu.off_frame);
    let held = Arc::new(());
    assert_eq!(gpu.free_off_frame(held.clone()), Freed::Queued);
    // The plug goes while the drop waits or before it starts: either way the item is freed
    // by the time the drop returns.
    let releaser = std::thread::spawn(move || release.send(()));
    drop(gpu);
    assert_eq!(Arc::strong_count(&held), 1, "the device went before the item handed to it was freed");
    let _ = releaser.join();
}

/// Two closes from two threads: neither returns while the thread still holds an item, so a
/// second owner never sees "closed" while the first close is still waiting.
#[test]
fn two_closes_from_other_threads_both_wait_for_what_the_thread_holds() {
    let off = OffFrame::new(2, WAIT);
    let release = plug(&off);
    let held = Arc::new(());
    assert_eq!(off.hand(held.clone()), Freed::Queued);
    let (closed_tx, closed) = channel();
    std::thread::scope(|s| {
        for _ in 0..2 {
            let closed_tx = closed_tx.clone();
            let (off, held) = (&off, &held);
            s.spawn(move || {
                off.close();
                closed_tx.send(Arc::strong_count(held)).unwrap();
            });
        }
        assert!(closed.recv_timeout(Duration::from_millis(100)).is_err(), "a close returned while the thread held the plug");
        release.send(()).unwrap();
        for _ in 0..2 {
            let left = closed.recv_timeout(WAIT).expect("both closes return once the plug went");
            assert_eq!(left, 1, "a close returned before the queued item was freed");
        }
    });
}
