//! **The kit's errand** (STATIONS-A, `crate::stations`): walk to a station and take a post's kit
//! (`Travel`), or put it back (`Deliver`). The job's `dest` is the station, its `count` the post.
//!
//! On arrival (within reach of the station's origin face) it asks for the move, which the serial
//! apply makes when it still holds (a take needs the post held and the kit on the rack; a return
//! needs the kit in its hands), and the job is done. A return blocked past `blocked_after_s`
//! puts the kit back where it is (the kit is an abstract held state: never lost to a wall).

use cubarium_voxel_fauna::{Actions, Animal, SettlementConfig, TICK_HZ};

use crate::boundary::{Frozen, Out, Seat};
use crate::jobs::{Dest, Phase};
use crate::route::{Goal, Travel};

/// Whether this job plans and commits.
pub const READY: bool = true;

/// The station it walks to.
fn station(me: &Seat) -> Option<u64> {
    match me.job.dest {
        Some(Dest::Station(s)) => Some(s),
        _ => None,
    }
}

/// Where it travels this tick: its station's origin face.
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    matches!(me.job.phase, Phase::Travel | Phase::Deliver).then_some(())?;
    crate::stations::goal(f, f.state, station(me)?)
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let take = job.phase == Phase::Travel;
    let (Some(s), true) = (station(me), matches!(job.phase, Phase::Travel | Phase::Deliver)) else {
        out.push(Out::Done);
        return;
    };
    let Some(goal) = crate::stations::goal(f, f.state, s) else {
        out.push(Out::Done);
        return;
    };
    let post = job.count as usize;
    match crate::jobs::arrive(f, body, &goal, f.knobs.reach_m, crate::jobs::Spot::Point(goal.at)) {
        Travel::Arrived => {
            out.push(Out::Hold(Actions::REST));
            out.push(Out::Kit { station: s, post, take });
            out.push(Out::Done);
        }
        Travel::Go(a) => out.push(Out::Hold(a)),
        Travel::Blocked(why) => {
            out.push(Out::Hold(Actions::REST));
            out.push(Out::Block(why));
            if f.tick.saturating_sub(job.since) > SettlementConfig::ticks(f.knobs.blocked_after_s, TICK_HZ) {
                if !take {
                    out.push(Out::Kit { station: s, post, take: false });
                }
                out.push(Out::Done);
            }
        }
    }
}
