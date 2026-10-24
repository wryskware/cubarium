//! **Replies taken later** (HUD-NONBLOCK, 2026-10-22): a caller on a frame clock (the Godot
//! HUD) sends an edit or a loop-bound read with [`crate::Session::edit_send`] or
//! [`crate::Session::query_send`], gets a ticket at once, and takes the reply on a later
//! frame with [`crate::Session::take_reply`]. Nothing here waits: a reply the loop has not
//! sent yet is [`Reply::Pending`]. The blocking `edit` and `query` stay as they were.
//!
//! **Ticket lifetime.** A ticket's reply is handed out once; the ticket is gone after that.
//! A ticket still waiting is dropped, and reads as [`Reply::Lost`] once, when
//! - the world is closed or replaced through the session (`close`, `load`, `install`):
//!   [`Lost::Closed`] / [`Lost::Replaced`] (its edit may still have reached the old world);
//! - the loop ends (its reply sender is gone): [`Lost::LoopGone`];
//! - no reply came within [`KEEP`] of sending: [`Lost::NoReply`].
//!
//! An answer or a loss nobody takes is forgotten [`KEEP`] after it was settled, so every
//! ordinary ticket is gone at most twice [`KEEP`] after it was sent. Long editor map work
//! instead stays pending until completion, explicit cancellation or replacement; its settled
//! reply has the same retention. A ticket that is unknown (taken,
//! forgotten, or never issued) reads as [`Lost::Unknown`].

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long an ordinary edit/read may wait, and how long any settled reply is kept untaken.
pub const KEEP: Duration = Duration::from_secs(60);

/// What [`crate::Session::take_reply`] gives for a ticket.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// Sent, not answered yet: ask again on a later frame.
    Pending,
    /// The answer, given once: an edit's JSON reply (always `Ok`), or a read's result.
    Ready(Result<Value, String>),
    /// No answer will come ([`Lost`]); given once, like an answer.
    Lost(Lost),
}

/// Why a ticket has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// The world was closed before the reply came.
    Closed,
    /// Another world was loaded or installed before the reply came.
    Replaced,
    /// The loop ended.
    LoopGone,
    /// No reply within [`KEEP`].
    NoReply,
    /// Not a ticket waiting here: already taken, forgotten untaken, or never issued.
    Unknown,
}

impl Lost {
    /// The name the Godot side reads (`take_reply`'s `why`).
    pub fn name(self) -> &'static str {
        match self {
            Lost::Closed => "closed",
            Lost::Replaced => "replaced",
            Lost::LoopGone => "loop_gone",
            Lost::NoReply => "no_reply",
            Lost::Unknown => "unknown",
        }
    }
}

/// Where a ticket's answer will come from.
pub(crate) enum Source {
    Edit(Receiver<Value>),
    Read(Receiver<Result<Value, String>>),
    /// Long editor work reports its own progress/cancellation; no 60 s execution limit.
    Map(Receiver<Result<Value, String>>),
}

enum State {
    Waiting(Source),
    Settled(Reply),
}

struct Ticket {
    state: State,
    /// When it was sent, or when it settled.
    since: Instant,
}

/// The session's tickets.
#[derive(Default)]
pub(crate) struct Tickets {
    next: u64,
    map: BTreeMap<u64, Ticket>,
}

impl Tickets {
    /// A new ticket waiting on `source`.
    pub(crate) fn wait(&mut self, source: Source) -> u64 {
        self.add(State::Waiting(source))
    }

    /// A new ticket already answered (a read answered off the loop, or refused at once).
    pub(crate) fn ready(&mut self, reply: Result<Value, String>) -> u64 {
        self.add(State::Settled(Reply::Ready(reply)))
    }

    fn add(&mut self, state: State) -> u64 {
        self.sweep(Instant::now());
        self.next += 1;
        self.map.insert(self.next, Ticket { state, since: Instant::now() });
        self.next
    }

    /// The reply for `ticket`, once (see the module's lifetime rule).
    pub(crate) fn take(&mut self, ticket: u64) -> Reply {
        let now = Instant::now();
        self.sweep(now);
        let Some(t) = self.map.get_mut(&ticket) else {
            return Reply::Lost(Lost::Unknown);
        };
        let State::Settled(reply) = &t.state else {
            return Reply::Pending;
        };
        let reply = reply.clone();
        self.map.remove(&ticket);
        reply
    }

    /// Every ticket still waiting is lost for `why` (a reply already in its channel still
    /// counts as an answer).
    pub(crate) fn drop_waiting(&mut self, why: Lost) {
        let now = Instant::now();
        for t in self.map.values_mut() {
            settle(t, now);
            if matches!(t.state, State::Waiting(_)) {
                *t = Ticket { state: State::Settled(Reply::Lost(why)), since: now };
            }
        }
    }

    /// Move answers out of their channels, lose what waited too long, forget what was
    /// settled too long ago.
    fn sweep(&mut self, now: Instant) {
        self.map.retain(|_, t| {
            settle(t, now);
            match t.state {
                State::Waiting(ref source) if !matches!(source, Source::Map(_)) && now.duration_since(t.since) >= KEEP => {
                    *t = Ticket { state: State::Settled(Reply::Lost(Lost::NoReply)), since: now };
                    true
                }
                State::Waiting(_) => true,
                State::Settled(_) => now.duration_since(t.since) < KEEP,
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    /// Tests block on a channel once, without polling or timing-dependent sleeps.
    #[cfg(test)]
    pub(crate) fn receive(&mut self, ticket: u64) -> Result<Value, String> {
        let t = self.map.remove(&ticket).expect("test ticket");
        match t.state {
            State::Waiting(Source::Read(rx) | Source::Map(rx)) => rx.recv_timeout(Duration::from_secs(60)).expect("test reply"),
            State::Settled(Reply::Ready(reply)) => reply,
            _ => panic!("expected a read ticket"),
        }
    }

    /// Age every ticket by `by` (tests: the lifetime rule without waiting a minute).
    #[cfg(test)]
    pub(crate) fn age(&mut self, by: Duration) {
        for t in self.map.values_mut() {
            t.since = t.since.checked_sub(by).unwrap_or(t.since);
        }
    }
}

/// A waiting ticket whose answer (or whose sender's end) has arrived becomes settled.
fn settle(t: &mut Ticket, now: Instant) {
    let State::Waiting(source) = &t.state else { return };
    let got = match source {
        Source::Edit(rx) => match rx.try_recv() {
            Ok(v) => Some(Reply::Ready(Ok(v))),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Reply::Lost(Lost::LoopGone)),
        },
        Source::Read(rx) | Source::Map(rx) => match rx.try_recv() {
            Ok(r) => Some(Reply::Ready(r)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Reply::Lost(Lost::LoopGone)),
        },
    };
    if let Some(reply) = got {
        *t = Ticket { state: State::Settled(reply), since: now };
    }
}
