//! **The save slots listed off Godot's thread** (APP-SAVE-STALL): reading a slots root
//! ([`cubarium_session::store::list_saves`]: every slot's folder and its `meta.json`) can take
//! a while on a full disk, and the save slots page asks for it as it opens and after every
//! save. [`send`] starts the reading on a thread of its own and returns a ticket at once;
//! [`take`] gives the listing once it has been read, never waiting.
//!
//! A listing nobody takes is forgotten [`KEEP`] after it was asked for, once it has been read.
//! Every thread started here is joined: by [`take`], by that forgetting, or at teardown
//! ([`stop`]).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long a listing read but never taken is kept.
pub const KEEP: Duration = Duration::from_secs(60);

enum Listing {
    Reading(JoinHandle<Value>),
    /// Read on the asking thread (a thread would not start).
    Read(Value),
}

struct Asked {
    ticket: u64,
    since: Instant,
    listing: Listing,
}

#[derive(Default)]
struct Lists {
    next: u64,
    asked: Vec<Asked>,
}

static LISTS: Mutex<Lists> = Mutex::new(Lists { next: 0, asked: Vec::new() });

/// What [`take`] gives for a ticket.
#[derive(Debug, PartialEq)]
pub(crate) enum Taken {
    /// Still being read: ask again on a later frame.
    Pending,
    /// The listing, given once.
    Ready(Value),
    /// Not a listing asked for here, or already taken or forgotten.
    Unknown,
}

/// The listing of the slots under `root`, as the session's `saves` query gives it.
pub(crate) fn listing(root: &Path) -> Value {
    serde_json::to_value(cubarium_session::store::list_saves(root)).unwrap_or(Value::Array(Vec::new()))
}

/// Start reading the slots under `root` with `read` (on a thread of its own); returns the
/// ticket for [`take`] at once.
pub(crate) fn send(root: PathBuf, read: fn(&Path) -> Value) -> u64 {
    let mut lists = LISTS.lock().unwrap_or_else(|e| e.into_inner());
    forget_old(&mut lists, Instant::now(), None);
    lists.next += 1;
    let ticket = lists.next;
    let for_thread = root.clone();
    let spawned = std::thread::Builder::new()
        .name("cubarium-save-list".into())
        .spawn(move || read(&for_thread));
    let listing = match spawned {
        Ok(thread) => Listing::Reading(thread),
        Err(e) => {
            eprintln!("cubarium: no thread to list the saves on ({e}); listing them here");
            Listing::Read(read(&root))
        }
    };
    lists.asked.push(Asked { ticket, since: Instant::now(), listing });
    ticket
}

/// The listing for `ticket`, once; never waits.
pub(crate) fn take(ticket: u64) -> Taken {
    take_at(ticket, Instant::now())
}

/// [`take`] as at `now`. The ticket asked for is looked up before the old listings are
/// forgotten: a reading that took longer than [`KEEP`] goes to the asker still waiting for it.
fn take_at(ticket: u64, now: Instant) -> Taken {
    let mut lists = LISTS.lock().unwrap_or_else(|e| e.into_inner());
    let taken = match lists.asked.iter().position(|a| a.ticket == ticket) {
        None => Taken::Unknown,
        Some(at) if matches!(&lists.asked[at].listing, Listing::Reading(t) if !t.is_finished()) => Taken::Pending,
        Some(at) => match lists.asked.remove(at).listing {
            Listing::Read(v) => Taken::Ready(v),
            // A reading that panicked lists nothing, as a root that cannot be read.
            Listing::Reading(t) => Taken::Ready(t.join().unwrap_or(Value::Array(Vec::new()))),
        },
    };
    // Never the ticket just asked for: its reading may end between the look above and here,
    // and its asker is still waiting for it.
    forget_old(&mut lists, now, Some(ticket));
    taken
}

/// Forget the listings read and asked for more than [`KEEP`] ago (joining their threads),
/// except `waited`'s.
fn forget_old(lists: &mut Lists, now: Instant, waited: Option<u64>) {
    let mut kept = Vec::with_capacity(lists.asked.len());
    for a in lists.asked.drain(..) {
        let done = !matches!(&a.listing, Listing::Reading(t) if !t.is_finished());
        if done && Some(a.ticket) != waited && now.duration_since(a.since) >= KEEP {
            if let Listing::Reading(t) = a.listing {
                let _ = t.join();
            }
        } else {
            kept.push(a);
        }
    }
    lists.asked = kept;
}

/// Join every reading still running and forget every listing (the library is being unloaded).
pub(crate) fn stop() {
    let asked = std::mem::take(&mut LISTS.lock().unwrap_or_else(|e| e.into_inner()).asked);
    for a in asked {
        if let Listing::Reading(t) = a.listing {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn until_ready(ticket: u64) -> Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match take(ticket) {
                Taken::Pending => {
                    assert!(Instant::now() < deadline, "the listing did not come within 10 s");
                    std::thread::yield_now();
                }
                Taken::Ready(v) => return v,
                Taken::Unknown => panic!("ticket {ticket} unknown"),
            }
        }
    }

    /// The listing is read on another thread than the asker's, comes back as the reader made
    /// it, and is given once.
    #[test]
    fn a_listing_is_read_off_the_asking_thread_and_given_once() {
        static READER: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);
        fn read(root: &Path) -> Value {
            *READER.lock().unwrap() = Some(std::thread::current().id());
            Value::String(root.display().to_string())
        }
        let ticket = send(PathBuf::from("/some/saves"), read);
        assert_eq!(until_ready(ticket), Value::String("/some/saves".into()));
        assert_ne!(READER.lock().unwrap().expect("read"), std::thread::current().id());
        assert_eq!(take(ticket), Taken::Unknown, "a listing is given once");
    }

    /// A slow reading is pending, not waited for: `take` returns while the reader is held.
    #[test]
    fn take_never_waits_for_a_reading() {
        static GATE: Mutex<()> = Mutex::new(());
        fn read(_: &Path) -> Value {
            let _held = GATE.lock().unwrap();
            Value::Bool(true)
        }
        let held = GATE.lock().unwrap();
        let ticket = send(PathBuf::from("/x"), read);
        let asked = Instant::now();
        assert_eq!(take(ticket), Taken::Pending);
        assert!(asked.elapsed() < Duration::from_secs(5), "take returned without the reading");
        drop(held);
        assert_eq!(until_ready(ticket), Value::Bool(true));
    }

    /// Two listings asked for at once each answer their own ticket.
    #[test]
    fn tickets_answer_their_own_listing() {
        fn read(root: &Path) -> Value {
            Value::String(root.display().to_string())
        }
        let a = send(PathBuf::from("/a"), read);
        let b = send(PathBuf::from("/b"), read);
        assert_ne!(a, b);
        assert_eq!(until_ready(b), Value::String("/b".into()));
        assert_eq!(until_ready(a), Value::String("/a".into()));
    }

    /// A reading that takes longer than [`KEEP`] (a slow or stalled disk) is still given to
    /// the asker who has been waiting for it, on the first take after it is read.
    #[test]
    fn a_reading_slower_than_keep_is_still_given() {
        static GATE: Mutex<()> = Mutex::new(());
        fn read(_: &Path) -> Value {
            let _held = GATE.lock().unwrap();
            Value::String("Slot 1".into())
        }
        let held = GATE.lock().unwrap();
        let ticket = send(PathBuf::from("/slow"), read);
        let later = Instant::now() + KEEP + Duration::from_secs(1);
        assert_eq!(take_at(ticket, later), Taken::Pending, "still reading after KEEP");
        drop(held);
        let deadline = Instant::now() + Duration::from_secs(10);
        let got = loop {
            match take_at(ticket, later) {
                Taken::Pending => {
                    assert!(Instant::now() < deadline, "the listing did not come within 10 s");
                    std::thread::yield_now();
                }
                other => break other,
            }
        };
        assert_eq!(got, Taken::Ready(Value::String("Slot 1".into())), "the asker gets the slow listing");
    }

    /// A listing read but never taken is still forgotten once it is older than [`KEEP`].
    #[test]
    fn a_listing_never_taken_is_forgotten() {
        fn read(_: &Path) -> Value {
            Value::Bool(true)
        }
        let ticket = send(PathBuf::from("/never"), read);
        let deadline = Instant::now() + Duration::from_secs(10);
        while matches!(&LISTS.lock().unwrap().asked.iter().find(|a| a.ticket == ticket).unwrap().listing,
            Listing::Reading(t) if !t.is_finished())
        {
            assert!(Instant::now() < deadline, "the reading did not finish within 10 s");
            std::thread::yield_now();
        }
        // Another ticket's take, past KEEP, forgets this one.
        let other = send(PathBuf::from("/other"), read);
        let later = Instant::now() + KEEP + Duration::from_secs(1);
        let _ = take_at(other, later);
        assert_eq!(take(ticket), Taken::Unknown, "an untaken listing goes after KEEP");
    }

    /// The real reading: a root that does not exist lists nothing.
    #[test]
    fn a_missing_root_lists_nothing() {
        let ticket = send(PathBuf::from("/nonexistent/cubarium/saves/root"), listing);
        assert_eq!(until_ready(ticket), Value::Array(Vec::new()));
    }
}

/// REVIEW-APP-TESTS: independent tests of `take_at` (REVIEW-APP-FIX). Expectations come from
/// the module's contract: a listing is given once, to the ticket that asked for it, however long
/// its reading took; a ticket never handed out is unknown; a reading still under way is never
/// forgotten.
#[cfg(test)]
mod independent_tests {
    use super::*;

    /// Take `ticket` as at `now` until it is no longer pending (at most 10 s of real time).
    fn take_when_read(ticket: u64, now: Instant) -> Taken {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match take_at(ticket, now) {
                Taken::Pending => {
                    assert!(Instant::now() < deadline, "ticket {ticket} still pending after 10 s");
                    std::thread::yield_now();
                }
                other => return other,
            }
        }
    }

    #[test]
    fn a_ticket_never_sent_is_unknown() {
        assert_eq!(take(u64::MAX), Taken::Unknown);
        assert_eq!(take_at(u64::MAX, Instant::now() + KEEP * 2), Taken::Unknown);
    }

    /// Two tickets out at once, one of them reading for longer than [`KEEP`]: the other's take
    /// past KEEP gives the other its own listing and does not drop the slow one, which is
    /// then given (once) to its own asker, also past KEEP.
    #[test]
    fn a_slow_listing_survives_another_tickets_take_and_is_given_once() {
        static GATE: Mutex<()> = Mutex::new(());
        fn slow(_: &Path) -> Value {
            let _held = GATE.lock().unwrap_or_else(|e| e.into_inner());
            Value::String("slow".into())
        }
        fn quick(root: &Path) -> Value {
            Value::String(root.display().to_string())
        }
        let held = GATE.lock().unwrap();
        let a = send(PathBuf::from("/slow"), slow);
        let b = send(PathBuf::from("/quick"), quick);
        let later = Instant::now() + KEEP + Duration::from_secs(5);
        assert_eq!(take_when_read(b, later), Taken::Ready(Value::String("/quick".into())), "b gets its own listing");
        assert_eq!(take_at(a, later), Taken::Pending, "the slow reading is still pending, not forgotten");
        drop(held);
        assert_eq!(take_when_read(a, later), Taken::Ready(Value::String("slow".into())), "a gets its listing past KEEP");
        assert_eq!(take_at(a, later), Taken::Unknown, "a listing is given once");
        assert_eq!(take_at(b, later), Taken::Unknown, "b's listing was given once too");
    }
}
