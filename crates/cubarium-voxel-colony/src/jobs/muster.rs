//! **A seat in a mustering hunt party** (HUNT-PARTY, `crate::stations`): walk to the station
//! (`Travel`) and wait there (`Await`) until the party sets off — the station's serial step then
//! gives every member an ordinary hunt of the party's quarry — or the muster closes. The job's
//! `dest` is the station, its `target` the seat it holds ([`Target::Seat`]), its `count` the post.
//!
//! The seat is the colonist's own: it leaves (the job is done, its claim released) when the claim
//! is gone, when its body falls asleep, when it is hungry with food in a store (the post's own
//! free test), or when its hour to rest weighs over the offer rule's tiredness allowance at normal
//! dots — nobody is held to a party its body calls it away from. A travel blocked past
//! `blocked_after_s` leaves too.

use cubarium_voxel_fauna::{Actions, Animal, SettlementConfig, TICK_HZ};

use crate::assign::Target;
use crate::boundary::{Frozen, Out, Seat};
use crate::jobs::{Dest, Phase};
use crate::route::{Goal, Travel};

/// Whether this job plans and commits.
pub const READY: bool = true;

/// The station it musters at.
fn station(me: &Seat) -> Option<u64> {
    match me.job.dest {
        Some(Dest::Station(s)) => Some(s),
        _ => None,
    }
}

/// Where it travels this tick: its station's origin face, until it is there.
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    (me.job.phase == Phase::Travel).then_some(())?;
    crate::stations::goal(f.cx, f.state, station(me)?)
}

/// Whether body `body`'s own state calls it away from a seat (module note).
fn called_away(f: &Frozen<'_>, body: &Animal) -> bool {
    if body.state == cubarium_voxel_fauna::State::Asleep {
        return true;
    }
    if crate::stations::stores_edible(&f.state.stores) && crate::jobs::eat::hungry(body) {
        return true;
    }
    let orders = f.knobs.orders;
    let tired = if crate::jobs::sleep::wants(f.cx, body) { 1.0 } else { 0.0 };
    tired > orders.allowance(orders.tired_allow, orders.normal_dots())
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let (Some(s), Some(seat @ Target::Seat { .. })) = (station(me), job.target) else {
        out.push(Out::Done);
        return;
    };
    if f.state.claims.holder(seat) != Some(me.id) || called_away(f, body) {
        out.push(Out::Hold(Actions::REST));
        out.push(Out::Done);
        return;
    }
    let Some(goal) = crate::stations::goal(f.cx, f.state, s) else {
        out.push(Out::Done);
        return;
    };
    match job.phase {
        Phase::Travel => match crate::jobs::arrive(f, body, &goal, f.knobs.reach_m, crate::jobs::Spot::Point(goal.at)) {
            Travel::Arrived => {
                out.push(Out::Hold(Actions::REST));
                out.push(Out::Job(job.at(Phase::Await, f.tick)));
            }
            Travel::Go(a) => out.push(Out::Hold(a)),
            Travel::Blocked(why) => {
                out.push(Out::Hold(Actions::REST));
                out.push(Out::Block(why));
                if f.tick.saturating_sub(job.since) > SettlementConfig::ticks(f.knobs.blocked_after_s, TICK_HZ) {
                    out.push(Out::Done);
                }
            }
        },
        Phase::Await => out.push(Out::Hold(Actions::REST)),
        _ => out.push(Out::Done),
    }
}
