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
//!   the owner go), it cannot wait for itself: it returns at once and the thread, once that
//!   drop returns, frees the rest of the queue and ends.
#![forbid(unsafe_code)]

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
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
    /// Closed, or the thread could not start: everything is freed in place.
    Closed,
}

struct Lane {
    tx: SyncSender<Item>,
    /// Disconnected once the thread's loop has ended (returned or unwound).
    done: Receiver<()>,
    thread: JoinHandle<()>,
}

/// Frees what a frame thread hands over on a thread of its own ([module](self)).
pub(crate) struct OffFrame {
    state: Mutex<State>,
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
        OffFrame { state: Mutex::new(State::Idle), depth, bound }
    }

    /// Free `item` off this thread. Never waits for the freeing thread.
    pub(crate) fn hand<T: Send + 'static>(&self, item: T) -> Freed {
        let item: Item = Box::new(item);
        let refused = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*state, State::Idle) {
                *state = spawn(self.depth).map_or(State::Closed, State::Open);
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
    /// Later hand-overs free in place. Idempotent.
    pub(crate) fn close(&self) {
        let state = std::mem::replace(&mut *self.state.lock().unwrap_or_else(|e| e.into_inner()), State::Closed);
        let State::Open(Lane { tx, done, thread }) = state else { return };
        drop(tx);
        if thread.thread().id() == std::thread::current().id() {
            return;
        }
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
    Some(Lane { tx, done, thread })
}

#[cfg(test)]
#[path = "off_frame_tests.rs"]
mod tests;
