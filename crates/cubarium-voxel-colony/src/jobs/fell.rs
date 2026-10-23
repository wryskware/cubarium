//! **Fell** (J-WOOD-MEAT; colony P1 §2.2.9): a `Fell` op → FLORA-TAKE's `fell_stand` → wood loads
//! at the stump.
//!
//! A [`DesignationKind::Fell`] names one stand and the site it is rooted on. The job's machine:
//! 1. **`Travel`** to the stand's site along the route;
//! 2. **`Work`** there for `wood_meat.fell_s` (a stand already gone skips the work: the op's
//!    refusal closes the designation), then a `Fell` op;
//! 3. **`Await`** its receipt, and it is done.
//!
//! At Commit the stand is split **once** (`Flora::fell_stand`): its wood leaves the plants as
//! colony stock (booked the plants' `colony_*_out` and the colony's `from_flora`); its foliage
//! and fruit lie as litter at the stump and the stump as dead wood, both still the plants'. The
//! wood is laid at the stump as loose loads of at most `wood_meat.wood_load`, which the haul job
//! carries to a store with room.

use bevy_ecs::system::SystemState;
use cubarium_voxel::World;
use cubarium_voxel_fauna::{Actions, Animal, Fauna, FaunaParam, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::{Flora, Site};

use crate::boundary::{ColonyParam, Frozen, Out, Seat};
use crate::commit::CommitCx;
use crate::designate::{DesignationKind, Status};
use crate::jobs::Phase;
use crate::ops::{Amounts, Op, Outcome, Reject, Request};
use crate::route::{Goal, GoalKey, Travel};
use crate::stock::{BioFood, Held, Stock};
use crate::ColonyState;

/// Whether this job plans and commits.
pub const READY: bool = true;

/// **The brush's fell target** (BRUSH-TARGET): `stand` still stands on `site` and is not a
/// ground cover ([`cubarium_voxel_flora::SpeciesConfig::ground_cover`], the role, never a name).
/// Target-only: no colonist, store room or route is weighed — assignment's output gate
/// ([`crate::assign`]'s `output_open`) still decides who can take the order.
pub fn target(flora: &Flora, stand: u64, site: Site) -> bool {
    flora
        .view()
        .stand_at(site)
        .is_some_and(|s| s.id == stand && !flora.config().species(s.species).ground_cover)
}

/// The input stands whose fell output gate accepts at least one current colonist.
/// Not the brush's filter (that is [`target`]); a read of assignment's gate.
/// Refreshes only derived body/route views; no orders, claims or jobs are written.
pub fn available(
    world: &World,
    flora: &Flora,
    fauna: &mut Fauna,
    stands: &[(u64, Site)],
) -> Vec<u64> {
    if stands.is_empty() {
        return Vec::new();
    }
    let ecs = fauna.ecs_mut();
    let mut params = SystemState::<(FaunaParam, ColonyParam)>::new(ecs);
    let (mut fauna, colony) = params.get_mut(ecs).expect("installed colony and fauna resources");
    colony.fell_available(&mut fauna, world, flora, stands)
}

/// The fell designation's stand and site, for job `me`.
fn stand_of(f: &Frozen<'_>, me: &Seat) -> Option<(u64, Site)> {
    match f.state.designations.get(me.job.designation?)?.kind {
        DesignationKind::Fell { stand, site } => Some((stand, site)),
        _ => None,
    }
}

/// Where it travels this tick: the stand's site (`Travel`).
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    if me.job.phase != Phase::Travel {
        return None;
    }
    let (_, site) = stand_of(f, me)?;
    Some(Goal { key: GoalKey::Site(site), at: crate::jobs::butcher::site_at(site, f.voxel_m), reach_m: f.knobs.reach_m })
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let knobs = f.knobs;
    let reach = knobs.reach_m;
    let Some((stand, site)) = stand_of(f, me) else {
        out.push(Out::Done);
        return;
    };
    let fell = |out: &mut Vec<Out>| {
        let mut next = job.at(Phase::Await, f.tick);
        next.progress = 0.0;
        out.push(Out::Job(next));
        out.push(Out::Request(Request::Fell { stand }));
    };
    let standing = f.flora.view().stand_at(site).is_some_and(|s| s.id == stand);
    match job.phase {
        Phase::Travel => {
            if !standing {
                // Gone (eaten, died, felled): the op's refusal closes the designation.
                out.push(Out::Hold(Actions::REST));
                fell(out);
                return;
            }
            let goal = Goal { key: GoalKey::Site(site), at: crate::jobs::butcher::site_at(site, f.voxel_m), reach_m: reach };
            match crate::jobs::arrive(f, body, &goal, reach, crate::jobs::Spot::Point(goal.at)) {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    let mut next = job.at(Phase::Work, f.tick);
                    next.progress = 0.0;
                    out.push(Out::Job(next));
                }
                Travel::Go(a) => out.push(Out::Hold(a)),
                Travel::Blocked(why) => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(why));
                    if f.tick.saturating_sub(job.since) > SettlementConfig::ticks(knobs.blocked_after_s, TICK_HZ) {
                        out.push(Out::Done);
                    }
                }
            }
        }
        Phase::Work => {
            out.push(Out::Hold(Actions::REST));
            let mut next = job;
            next.progress += 1.0 / f64::from(TICK_HZ);
            if !standing || next.progress + 1e-9 >= knobs.wood_meat.fell_s {
                fell(out);
            } else {
                out.push(Out::Job(next));
            }
        }
        Phase::Await => {
            out.push(Out::Hold(Actions::REST));
            let Some(op) = job.op else {
                out.push(Out::Done);
                return;
            };
            match f.state.receipts.0.get(&op) {
                None if f.state.ops.0.contains_key(&op) => {}
                None => out.push(Out::Done),
                Some(_) => {
                    out.push(Out::Consume(op));
                    out.push(Out::Done);
                }
            }
        }
        _ => out.push(Out::Done),
    }
}

/// Every fell designation of stand `stand` done.
fn done(state: &mut ColonyState, stand: u64, gone: bool) {
    for d in state.designations.list.iter_mut() {
        if matches!(d.kind, DesignationKind::Fell { stand: s, .. } if s == stand) {
            if gone {
                d.target_gone();
            } else {
                d.status = Status::Done;
            }
        }
    }
}

/// **The `fell` op at Commit**: checked and applied whole, or refused. The stand must still
/// stand and its colonist be within reach of its site; then `fell_stand` splits it once, the
/// wood is booked `from_flora` and laid at the stump in loads of at most `wood_meat.wood_load`
/// (each a loose item: the receipt names the first), and the stand's fell designations are
/// done. A stand gone refuses the op (`TargetGone`) and closes its designations too.
pub(crate) fn commit_fell(cx: &mut CommitCx<'_>, op: &mut Op) -> Outcome {
    let Request::Fell { stand } = op.request else { return Outcome::Rejected(Reject::WrongStock) };
    let Some(site) = cx.flora.view().stands.iter().find(|s| s.id == stand).map(|s| s.site) else {
        done(cx.state, stand, true);
        return Outcome::Rejected(Reject::TargetGone);
    };
    let v = cx.world.config().voxel_m;
    let at = crate::jobs::butcher::site_at(site, v);
    if !cx.in_reach(op.colonist, at) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    let Some(felled) = cx.flora.fell_stand(stand) else {
        done(cx.state, stand, true);
        return Outcome::Rejected(Reject::TargetGone);
    };
    cx.state.ledger.from_flora(felled.wood);
    let load = cx.knobs().wood_meat.wood_load;
    let mut wood = Stock::bio(BioFood::Wood, felled.wood);
    let mut first = None;
    while !wood.is_empty() {
        let part = wood.split(load).unwrap_or_else(|| std::mem::replace(&mut wood, Stock::bio(BioFood::Wood, Default::default())));
        if part.is_empty() {
            break;
        }
        let id = cx.new_id();
        first.get_or_insert(id);
        cx.state.put_loose(Held { id, stock: part }, at);
    }
    done(cx.state, stand, false);
    Outcome::Committed(Amounts { taken: felled.wood, stock: first, ..Amounts::default() })
}

/// **Dev op: designate stand `stand`, rooted on `site`, for felling** (tests, the quick; the
/// session's designations are SESSION-COLONY's): its id. Between ticks only.
pub fn designate(fauna: &mut cubarium_voxel_fauna::Fauna, stand: u64, site: Site) -> Result<u64, String> {
    crate::offer(fauna, DesignationKind::Fell { stand, site }, None, true)
}
