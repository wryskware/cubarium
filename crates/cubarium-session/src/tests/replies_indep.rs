//! HUD-NONBLOCK-TESTS: independent tests of the session's send-now path (`edit_send`,
//! `query_send`, `take_reply`), written from the requirements, not the implementation:
//! a ticket comes back at once; a take never waits; each answer (or loss) is given exactly
//! once and to its own ticket; a waiting ticket is lost when the loop dies or nothing comes
//! within the bound, and never before the bound or for a reply that came in time; settled
//! replies nobody takes are forgotten.
//!
//! The loop is held by a hook that blocks at its install until the test lets it go (a
//! bounded wait), so "the loop is busy" needs no timing; a blocking read after the release is
//! the FIFO barrier ("everything sent before has been answered"). Ticket ages are moved with
//! the session's test clock seam (`age_tickets`), never by sleeping.

use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

use super::colony_session;
use crate::replies::KEEP;
use crate::{Lost, Reply, Session};

/// Holds the loop at the hook's install until released (or 20 s pass); then, if asked, the
/// loop thread panics there, as a crashed loop would.
struct Hold {
    release: mpsc::Receiver<()>,
    then_die: bool,
}

impl crate::LoopHook for Hold {
    fn installed(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, _: crate::HookClock) {
        let _ = self.release.recv_timeout(Duration::from_secs(20));
        if self.then_die {
            panic!("HUD-NONBLOCK-TESTS: the loop dies here on purpose");
        }
    }
    fn period(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, _: bool, _: crate::HookClock) {}
}

/// Hold the session's loop; dropping the returned sender releases it.
fn hold(session: &Session, then_die: bool) -> mpsc::Sender<()> {
    let (tx, rx) = mpsc::channel();
    session.set_hook(Some(Box::new(Hold { release: rx, then_die })));
    tx
}

/// A dig order on the fixture's soil floor (y = 1): it has targets, so the sim accepts it.
fn dig() -> Value {
    json!({"colony": {"op": "designate", "kind": "dig", "box": {"x": [10, 4], "y": [1, 1], "z": [8, 1]}, "layer": "slice", "face": [0, 1, 0]}})
}

/// Cancelling an order that does not exist: the sim refuses it (`ok: false`).
fn cancel_nothing() -> Value {
    json!({"colony": {"op": "cancel", "id": 987_654}})
}

fn ready_value(r: Reply, what: &str) -> Value {
    match r {
        Reply::Ready(Ok(v)) => v,
        other => panic!("{what}: expected a ready answer, got {other:?}"),
    }
}

/// Requirement 1: send returns at once; a take while the loop is busy says pending and does
/// not use the ticket up; once answered, each ticket gets its own answer exactly once (an
/// accepted edit, a refused one and a read sent behind them are not mixed up).
#[test]
fn each_ticket_gets_its_own_answer_exactly_once() {
    let session = colony_session();
    let gate = hold(&session, false);
    let accepted = session.edit_send(&dig());
    let refused = session.edit_send(&cancel_nothing());
    let read = session.query_send("colony", &Value::Null);
    assert!(accepted != refused && refused != read && accepted != read, "distinct tickets");
    for _ in 0..2 {
        for t in [accepted, refused, read] {
            assert_eq!(session.take_reply(t), Reply::Pending, "ticket {t}: pending while the loop is held, and asking again changes nothing");
        }
    }
    drop(gate);
    // Barrier: a blocking read is answered after everything sent before it.
    session.query("colony", &Value::Null).unwrap();

    // Taken out of order on purpose.
    let r = ready_value(session.take_reply(refused), "the refused cancel");
    assert_eq!(r["ok"], json!(false), "the cancel of a missing order gets its own refusal: {r}");
    let a = ready_value(session.take_reply(accepted), "the dig");
    assert_eq!(a["ok"], json!(true), "the dig gets its own acceptance: {a}");
    let ids: Vec<u64> = a["ids"].as_array().expect("ids").iter().map(|v| v.as_u64().unwrap()).collect();
    assert!(!ids.is_empty(), "the accepted dig made orders: {a}");
    let c = ready_value(session.take_reply(read), "the colony read");
    let rows = c["designations"].as_array().expect("a colony reply has designations");
    for id in &ids {
        assert!(rows.iter().any(|d| d["id"] == json!(id)), "the read sent after the dig sees its order {id}: {c}");
    }

    for t in [accepted, refused, read] {
        assert_eq!(session.take_reply(t), Reply::Lost(Lost::Unknown), "ticket {t}: an answer is handed out once");
    }
}

/// Requirement 1: the age bound fires — not before it, and not on a ticket whose answer came
/// in time even if nobody asked for it until after the bound.
#[test]
fn the_bound_fires_at_its_age_only_for_unanswered_tickets() {
    let session = colony_session();
    let margin = Duration::from_secs(2);

    let gate = hold(&session, false);
    let stuck = session.edit_send(&dig());
    session.age_tickets(KEEP - margin);
    assert_eq!(session.take_reply(stuck), Reply::Pending, "not lost before the bound");
    session.age_tickets(margin * 2);
    assert_eq!(session.take_reply(stuck), Reply::Lost(Lost::NoReply), "lost once past the bound");
    assert_eq!(session.take_reply(stuck), Reply::Lost(Lost::Unknown), "the loss is told once");
    drop(gate);
    session.query("colony", &Value::Null).unwrap();

    // Answered at once (the barrier proves the reply was sent), first asked for past the bound.
    let in_time = session.edit_send(&dig());
    session.query("colony", &Value::Null).unwrap();
    session.age_tickets(KEEP + margin);
    let r = session.take_reply(in_time);
    assert!(
        !matches!(r, Reply::Lost(Lost::NoReply) | Reply::Pending),
        "a ticket answered in time is never reported as unanswered: {r:?}"
    );
}

/// Requirement 1: answers nobody takes do not pile up — after twice the bound, with the
/// session in use in between, none of them is kept.
#[test]
fn untaken_answers_are_forgotten() {
    let session = colony_session();
    let tickets: Vec<u64> = (0..3).map(|_| session.edit_send(&cancel_nothing())).collect();
    session.query("colony", &Value::Null).unwrap();
    for _ in 0..2 {
        session.age_tickets(KEEP + Duration::from_secs(1));
        // Ordinary use (asking about some other ticket) between the two ages.
        let _ = session.take_reply(u64::MAX);
    }
    assert_eq!(session.ticket_count(), 0, "nothing kept after twice the bound");
    for t in tickets {
        assert_eq!(session.take_reply(t), Reply::Lost(Lost::Unknown));
    }
}

/// Requirement 1: tickets waiting when the loop ends (here it dies mid-run, with an edit and
/// a read queued behind the hook) are reported lost, not left pending forever.
#[test]
fn tickets_waiting_when_the_loop_dies_are_lost() {
    let session = colony_session();
    let gate = hold(&session, true);
    let edit = session.edit_send(&dig());
    let read = session.query_send("jobs_at", &json!({"cell": [10, 1, 8], "animal": -1}));
    assert_eq!(session.take_reply(edit), Reply::Pending);
    drop(gate);
    // Joins the (now dead) loop thread: from here the loop has certainly ended.
    session.stopper().shutdown();
    assert_eq!(session.take_reply(edit), Reply::Lost(Lost::LoopGone));
    assert_eq!(session.take_reply(read), Reply::Lost(Lost::LoopGone));
    assert_eq!(session.take_reply(edit), Reply::Lost(Lost::Unknown), "told once");
}
