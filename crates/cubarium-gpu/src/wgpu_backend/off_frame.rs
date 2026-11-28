//! FREE-THREAD: **what the frame thread hands off to be freed, freed on a thread its device
//! owns.** APP-STALL-2 frees a replaced plant front (5-8 ms on World 5) off the presenter's
//! frame. Its thread was a detached static: nothing waited for it, so a process could end
//! while it was still releasing a front's buffers (the front then held the last reference to
//! the device, so the thread ran `vkDestroyDevice` while the driver's exit handlers tore the
//! driver down: `free(): invalid pointer`, a test binary after its last test, 2026-11-27).
//!
//! Each [`Gpu`](super::Gpu) owns one [`OffFrame`]. Its thread starts on the first hand-over
//! and is closed and joined when the device goes ([`OffFrame::close`]; `Gpu`'s drop, and
//! the app's shared device let go at quit, `cubarium::sink::gpu::voxel::warm`).
//!
//! - **The queue** ([`QUEUE`] deep) holds what waits for the thread. A hand-over never waits:
//!   a full queue, a closed one or no thread frees the item in place, on the caller, as it was
//!   freed before APP-STALL-2, so memory never piles up behind the thread.
//! - **The lock** only orders a hand-over against [`OffFrame::close`]: an item is either queued
//!   before the close took the queue (and the close waits for it) or sees it closed (and is
//!   freed in place). The thread never takes it, and nothing is freed under it, so an item's
//!   drop may hand over or close again.
//! - **The close** drops the sender (the thread frees what is queued, then its loop ends) and
//!   waits for the thread's end for at most [`CLOSE_BOUND`]; past that it says so on stderr and
//!   leaves the thread (the old behaviour). Called on the thread itself (an item whose drop let
//!   the owner go), it cannot wait for itself: it shuts the queue, returns at once and the
//!   thread, once that drop returns, frees the rest of the queue and ends. The thread's end is
//!   kept ([`State::Draining`]), so a later close from another thread still waits for it.
//! - **The closing turn** makes closes from other threads take turns: a second close waits for
//!   the first and then finds everything freed, instead of returning while the first still
//!   waits. A hand-over never takes it, and neither does a close on the freeing thread (which
//!   would otherwise wait for a closer that waits for it).
#![forbid(unsafe_code)]

use std::sync::{Mutex, OnceLock};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::thread::{JoinHandle, ThreadId};
use std::time::Duration;

/// Items waiting for the thread (beside the one it frees).
pub(crate) const QUEUE: usize = 2;
/// How long a close waits for the thread to free what it holds: two queued fronts and one in
/// hand take tens of milliseconds.
pub(crate) const CLOSE_BOUND: Duration = Duration::from_secs(5);

type Item = Box<dyn Send>;

/// What became of a hand-over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Freed {
    /// Queued for the thread.
    Queued,
    /// Freed on the caller before the hand-over returned: the queue was full or closed, or
    /// no thread could start.
    InPlace,
}

enum State {
    /// No hand-over yet: no thread.
    Idle,
    Open(Lane),
    /// The queue was shut by a close on the freeing thread, which could not wait for its own
    /// end: hand-overs free in place, and the next close from another thread waits for it.
    Draining(Tail),
    /// Closed, or the thread could not start: everything is freed in place.
    Closed,
}

struct Lane {
    tx: SyncSender<Item>,
    tail: Tail,
}

/// The thread's end, for a close to wait on.
struct Tail {
    /// Disconnected once the thread's loop has ended (returned or unwound).
    done: Receiver<()>,
    thread: JoinHandle<()>,
}

/// Frees what a frame thread hands over on a thread of its own ([module](self)).
pub(crate) struct OffFrame {
    state: Mutex<State>,
    /// Held by a close from another thread for as long as it waits.
    closing: Mutex<()>,
    /// The freeing thread, once it has started.
    freer: OnceLock<ThreadId>,
    depth: usize,
    bound: Duration,
}

impl Default for OffFrame {
    fn default() -> Self {
        OffFrame::new(QUEUE, CLOSE_BOUND)
    }
}

impl OffFrame {
    pub(crate) fn new(depth: usize, bound: Duration) -> Self {
        OffFrame { state: Mutex::new(State::Idle), closing: Mutex::new(()), freer: OnceLock::new(), depth, bound }
    }

    /// Free `item` off this thread. Never waits for the freeing thread.
    pub(crate) fn hand<T: Send + 'static>(&self, item: T) -> Freed {
        let item: Item = Box::new(item);
        let refused = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*state, State::Idle) {
                *state = spawn(self.depth).map_or(State::Closed, |lane| {
                    let _ = self.freer.set(lane.tail.thread.thread().id());
                    State::Open(lane)
                });
            }
            match &*state {
                State::Open(lane) => match lane.tx.try_send(item) {
                    Ok(()) => return Freed::Queued,
                    Err(TrySendError::Full(item) | TrySendError::Disconnected(item)) => item,
                },
                _ => item,
            }
        };
        // Outside the lock: the item's drop may hand over or close.
        drop(refused);
        Freed::InPlace
    }

    /// Close the queue and wait (at most the bound) for the thread to free what it holds.
    /// Later hand-overs free in place. Idempotent; on the freeing thread it only shuts the queue.
    pub(crate) fn close(&self) {
        let on_freer = self.freer.get() == Some(&std::thread::current().id());
        // Closes from other threads take turns, so none returns while another still waits.
        let _turn = (!on_freer).then(|| self.closing.lock().unwrap_or_else(|e| e.into_inner()));
        let (tx, tail) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let (tx, tail) = match std::mem::replace(&mut *state, State::Closed) {
                State::Open(Lane { tx, tail }) => (Some(tx), tail),
                State::Draining(tail) => (None, tail),
                State::Idle | State::Closed => return,
            };
            if on_freer {
                // It cannot wait for itself: keep its end for the next close.
                *state = State::Draining(tail);
                (tx, None)
            } else {
                (tx, Some(tail))
            }
        };
        drop(tx);
        let Some(Tail { done, thread }) = tail else { return };
        match done.recv_timeout(self.bound) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                let _ = thread.join();
            }
            Err(RecvTimeoutError::Timeout) => eprintln!(
                "cubarium GPU: the off-frame freeing thread did not finish within {:?}; left running",
                self.bound
            ),
        }
    }
}

impl Drop for OffFrame {
    fn drop(&mut self) {
        self.close();
    }
}

fn spawn(depth: usize) -> Option<Lane> {
    let (tx, rx) = sync_channel::<Item>(depth);
    let (done_tx, done) = sync_channel::<()>(0);
    let thread = std::thread::Builder::new()
        .name("plant front drop".into())
        .spawn(move || {
            let _done = done_tx;
            for item in rx {
                drop(item);
            }
        })
        .ok()?;
    Some(Lane { tx, tail: Tail { done, thread } })
}

#[cfg(test)]
#[path = "off_frame_tests.rs"]
mod tests;
