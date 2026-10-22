//! **Butcher** (J-WOOD-MEAT; colony P1 §2.3.5, §7.6): a `Butcher` op on a site's carrion pool →
//! meat loads, carried to a store.
//!
//! A [`DesignationKind::Butcher`] is a claim on **taking from the site's carrion pool**, never
//! ownership of the carcass: a kill pools its carrion at the body's site (the animal layer's
//! kill), and scavengers eat from it meanwhile. Wildlife eats first, in the act; the colony takes
//! what is left at Commit (§2.3.4). So the pool's carrion is always the meat the colony took plus
//! what lies there plus what the scavengers (and decay) took: nothing is booked twice.
//!
//! The job's machine:
//! 1. **`Travel`** to the site along the route (hands holding something else are emptied first:
//!    a `SetDown` where it stands);
//! 2. **`Work`** there for `wood_meat.butcher_s`, then a `Butcher` op;
//! 3. **`Await`** its receipt: a cut in hand goes on to `Deliver`; nothing cut (the pool spent,
//!    the site gone) ends the job;
//! 4. **`Deliver`** to the nearest store with room for the load (none: it sets the load down
//!    where it stands, a loose item the haul job takes on), a `StoreIn`, and **`Await`** it.
//!
//! The job ends after each load; the designation, open again, is taken by whoever is nearest
//! (often the same colonist) until the pool is spent, when the Commit marks it done.
//!
//! **The hunt's hand-off** goes through the same op (`jobs::hunt`): a `Butcher` op from a
//! colonist that holds a claimed hunt designation cuts nothing; it closes the hunt and opens a
//! butcher designation on the carcass's site (when its pool holds carrion and none is open
//! there).

use cubarium_voxel_fauna::{Actions, Animal, ComponentId, Founder, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::Site;

use crate::boundary::{Frozen, Out, Seat};
use crate::commit::CommitCx;
use crate::designate::{Designation, DesignationKind, Status};
use crate::jobs::{Dest, Phase};
use crate::ops::{Amounts, Op, Outcome, Reject, Request};
use crate::route::{Goal, GoalKey, Travel};
use crate::stock::{BioFood, Held, LotKey, Stock};
use crate::ColonyState;

/// Whether this job plans and commits.
pub const READY: bool = true;

/// [`crate::jobs::Job::count`] while it waits on its cut.
const CUTTING: u32 = 0;
/// ... on its own `SetDown`.
const SETTING_DOWN: u32 = 1;
/// ... on its `StoreIn`.
const STORING: u32 = 2;
/// ... on emptying its hands before it travels.
const CLEARING: u32 = 3;

/// A carrion pool this small (organic units) is spent.
pub(crate) const SPENT: f64 = 1e-9;

/// Where a site is worked from: the top of its support face.
pub(crate) fn site_at(site: Site, v: f64) -> [f64; 3] {
    [(f64::from(site.x) + 0.5) * v, (f64::from(site.y) + 1.0) * v, (f64::from(site.z) + 0.5) * v]
}

/// The butcher designation's site, for job `me`.
fn site_of(f: &Frozen<'_>, me: &Seat) -> Option<Site> {
    match f.state.designations.get(me.job.designation?)?.kind {
        DesignationKind::Butcher { site } => Some(site),
        _ => None,
    }
}

/// Where it travels this tick: the site (`Travel`) or its store (`Deliver`).
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    match me.job.phase {
        Phase::Travel => site_of(f, me).map(|site| Goal { key: GoalKey::Site(site), at: site_at(site, f.voxel_m), reach_m: f.knobs.reach_m }),
        Phase::Deliver => crate::jobs::haul::dest_goal(f, me.job.dest?),
        _ => None,
    }
}

/// The nearest store (horizontal, wrapped; ties by id) with room for `items` item units for
/// colonist `by`, from `at`.
pub(crate) fn store_with_room(f: &Frozen<'_>, at: [f64; 3], items: f64, by: u64) -> Option<u64> {
    let units = &f.knobs.units;
    f.state
        .stores
        .0
        .iter()
        .filter(|s| crate::assign::store_room(f.state, s.id, Some(by), units) + 1e-12 >= items)
        .map(|s| {
            let (dx, dz) = crate::route::wrapped(at[0], at[2], s.at[0], s.at[2], f.ring_m);
            (dx.hypot(dz), s.id)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, id)| id)
}

/// **COLONY-REACH-GATES: the nearest store reachable on walking component `comp`** of lineage
/// `founder`'s epoch graph (horizontal, wrapped, from `at`; ties by id) with room for `items`
/// item units for colonist `by`: a store whose approach face ([`crate::route::approach`]) is a
/// node of that component. `None` with no epoch, or none such.
pub(crate) fn store_on(f: &Frozen<'_>, founder: Founder, comp: ComponentId, at: [f64; 3], items: f64, by: u64) -> Option<u64> {
    let epoch = f.routes.epoch(founder)?;
    let units = &f.knobs.units;
    f.state
        .stores
        .0
        .iter()
        .filter(|s| crate::assign::store_room(f.state, s.id, Some(by), units) + 1e-12 >= items)
        .filter(|s| {
            let goal = Goal { key: GoalKey::Store(s.id), at: s.at, reach_m: f.knobs.reach_m };
            crate::route::approach(&epoch.graph, &goal, f.ring_m).and_then(|site| epoch.graph.component_of(site)) == Some(comp)
        })
        .map(|s| {
            let (dx, dz) = crate::route::wrapped(at[0], at[2], s.at[0], s.at[2], f.ring_m);
            (dx.hypot(dz), s.id)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, id)| id)
}

/// The walking component body `body` stands on in its lineage's epoch graph, if prepared.
pub(crate) fn component_of_body(f: &Frozen<'_>, body: &Animal) -> Option<(Founder, ComponentId)> {
    let founder = body.founder?;
    let epoch = f.routes.epoch(founder)?;
    let node = crate::route::node_of(&epoch.graph, &f.world, f.config, body)?;
    Some((founder, epoch.graph.components[node]))
}

/// Hand on to `Deliver`: to the nearest store with room for the carry, else set it down here.
/// COLONY-REACH-GATES: with the routes prepared, only a store on the colonist's own walking
/// component counts, so a cut whose store can't be reached is set down at once and the job
/// stops (the assignment pass then leaves the designation open, no_reachable_store).
pub(crate) fn deliver(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let Some(held) = me.carry.load.as_ref() else {
        out.push(Out::Done);
        return;
    };
    let items = held.stock.items(&f.knobs.units);
    let at = [body.pose.x, body.pose.y_m, body.pose.z];
    let store = match component_of_body(f, body) {
        Some((founder, comp)) => store_on(f, founder, comp, at, items, me.id),
        None => store_with_room(f, at, items, me.id),
    };
    match store {
        Some(store) => {
            let mut next = me.job.at(Phase::Deliver, f.tick);
            next.dest = Some(Dest::Store(store));
            out.push(Out::Job(next));
        }
        None => set_down(f, me, out),
    }
}

/// Set the carry down where it stands, and wait on that.
fn set_down(f: &Frozen<'_>, me: &Seat, out: &mut Vec<Out>) {
    if me.carry.load.is_none() {
        out.push(Out::Done);
        return;
    }
    let mut next = me.job.at(Phase::Await, f.tick);
    next.count = SETTING_DOWN;
    out.push(Out::Job(next));
    out.push(Out::Request(Request::SetDown));
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let knobs = f.knobs;
    let reach = knobs.reach_m;
    let blocked_too_long = || f.tick.saturating_sub(job.since) > SettlementConfig::ticks(knobs.blocked_after_s, TICK_HZ);
    let meat = |h: &Held| h.stock.key() == LotKey::Bio(BioFood::Meat);
    if matches!(job.phase, Phase::Travel | Phase::Work)
        && site_of(f, me).is_some_and(|site| !f.flora.view().ground_at(site).is_some_and(|g| g.carrion > SPENT))
    {
        out.push(Out::Hold(Actions::REST));
        out.push(Out::TargetGone);
        return;
    }
    match job.phase {
        Phase::Travel => {
            let Some(site) = site_of(f, me) else {
                out.push(Out::Done);
                return;
            };
            // Hands holding something else are emptied first.
            if me.carry.load.as_ref().is_some_and(|h| !meat(h)) {
                out.push(Out::Hold(Actions::REST));
                let mut next = job.at(Phase::Await, f.tick);
                next.count = CLEARING;
                out.push(Out::Job(next));
                out.push(Out::Request(Request::SetDown));
                return;
            }
            let goal = Goal { key: GoalKey::Site(site), at: site_at(site, f.voxel_m), reach_m: reach };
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
                    if blocked_too_long() {
                        out.push(Out::Done);
                    }
                }
            }
        }
        Phase::Work => {
            let Some(site) = site_of(f, me) else {
                out.push(Out::Done);
                return;
            };
            out.push(Out::Hold(Actions::REST));
            let mut next = job;
            next.progress += 1.0 / f64::from(TICK_HZ);
            if next.progress + 1e-9 >= knobs.wood_meat.butcher_s {
                next = next.at(Phase::Await, f.tick);
                next.count = CUTTING;
                next.progress = 0.0;
                out.push(Out::Job(next));
                out.push(Out::Request(Request::Butcher { site }));
            } else {
                out.push(Out::Job(next));
            }
        }
        Phase::Deliver => {
            if me.carry.load.is_none() {
                out.push(Out::Done);
                return;
            }
            let Some(Dest::Store(store)) = job.dest else {
                set_down(f, me, out);
                return;
            };
            let Some(goal) = crate::jobs::haul::dest_goal(f, Dest::Store(store)) else {
                set_down(f, me, out);
                return;
            };
            match crate::jobs::arrive(f, body, &goal, reach, crate::jobs::Spot::Point(goal.at)) {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    let mut next = job.at(Phase::Await, f.tick);
                    next.count = STORING;
                    out.push(Out::Job(next));
                    out.push(Out::Request(Request::StoreIn { store }));
                }
                Travel::Go(a) => out.push(Out::Hold(a)),
                Travel::Blocked(why) => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(why));
                    if blocked_too_long() {
                        set_down(f, me, out);
                    }
                }
            }
        }
        Phase::Await => {
            let Some(op) = job.op else {
                out.push(Out::Done);
                return;
            };
            out.push(Out::Hold(Actions::REST));
            let Some(r) = f.state.receipts.0.get(&op) else {
                if !f.state.ops.0.contains_key(&op) {
                    out.push(Out::Done);
                }
                return;
            };
            out.push(Out::Consume(op));
            match (job.count, r.outcome) {
                // Hands empty: on to the site.
                (CLEARING, _) => out.push(Out::Job(job.at(Phase::Travel, f.tick))),
                // A cut in hand (this one, or one it held): to a store.
                (CUTTING, _) if me.carry.load.as_ref().is_some_and(meat) => deliver(f, me, body, out),
                (CUTTING, _) => out.push(Out::Done),
                (STORING, Outcome::Rejected(_)) if me.carry.load.is_some() => set_down(f, me, out),
                _ => out.push(Out::Done),
            }
        }
        _ => out.push(Out::Done),
    }
}

/// **The `butcher` op at Commit**: checked and applied whole, or refused.
///
/// - **The hunt's hand-off** (its colonist holds a claimed hunt designation): the hunt is done,
///   and the carcass's site gets an open butcher designation when its pool holds carrion and
///   none is open there. Nothing is cut.
/// - **A cut**: the colonist within reach of the site, its hands empty or holding meat; up to
///   `wood_meat.meat_load` less what it holds, off the pool through the plants' `take_carrion`
///   (pro rata, possibly less: wildlife ate first), re-booked to the colony
///   (`book_to_colony`; the colony's `from_flora`), into its hands. A spent pool marks the
///   site's butcher designations done.
pub(crate) fn commit_butcher(cx: &mut CommitCx<'_>, op: &mut Op) -> Outcome {
    let Request::Butcher { site } = op.request else { return Outcome::Rejected(Reject::WrongStock) };
    let by = op.colonist;
    // The hand-off.
    if let Some(by) = by
        && let Some(d) = cx
            .state
            .designations
            .list
            .iter_mut()
            .find(|d| matches!(d.kind, DesignationKind::Hunt { .. }) && d.status == Status::Claimed(by))
    {
        d.status = Status::Done;
        let pool = carrion(cx, site);
        let open = cx.state.designations.list.iter().any(|d| d.status != Status::Done && d.kind == DesignationKind::Butcher { site });
        if pool > SPENT && !open {
            push(cx.state, DesignationKind::Butcher { site }, cx.tick);
        }
        return Outcome::Committed(Amounts::default());
    }
    let v = cx.world.config().voxel_m;
    let at = site_at(site, v);
    if !cx.in_reach(by, at) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    let load = cx.knobs().wood_meat.meat_load;
    let carried = match by.and_then(|b| cx.carries.get(&b)).and_then(|c| c.load.as_ref()) {
        None => 0.0,
        Some(h) if h.stock.key() == LotKey::Bio(BioFood::Meat) => h.stock.qty(),
        Some(_) => return Outcome::Rejected(Reject::NoRoom),
    };
    let want = load - carried;
    if !(want > SPENT) {
        return Outcome::Rejected(Reject::NoRoom);
    }
    let Some(taken) = cx.flora.take_carrion(site, want).filter(|t| t.organic > 0.0) else {
        for d in &mut cx.state.designations.list {
            if d.kind == (DesignationKind::Butcher { site }) {
                d.target_gone();
            }
        }
        return Outcome::Rejected(Reject::TargetGone);
    };
    cx.flora.book_to_colony(taken);
    cx.state.ledger.from_flora(taken);
    if carrion(cx, site) <= SPENT {
        done_at(cx.state, site);
    }
    let id = cx.new_id();
    let owner = cx.give_back(by, Held { id, stock: Stock::bio(BioFood::Meat, taken) }, at);
    Outcome::Committed(Amounts { taken, stock: Some(owner.id()), ..Amounts::default() })
}

/// The carrion pool on `site`, organic units.
fn carrion(cx: &CommitCx<'_>, site: Site) -> f64 {
    cx.flora.view().ground_at(site).map_or(0.0, |g| g.carrion)
}

/// Every butcher designation on `site` done.
fn done_at(state: &mut ColonyState, site: Site) {
    for d in state.designations.list.iter_mut() {
        if d.kind == (DesignationKind::Butcher { site }) {
            d.status = Status::Done;
        }
    }
}

/// A new open designation of `kind` of the placeholder colony, made at `tick`: its id.
pub(crate) fn push(state: &mut ColonyState, kind: DesignationKind, tick: u64) -> u64 {
    let id = state.ids.take();
    state.designations.push(Designation {
        id,
        colony: crate::PLACEHOLDER_COLONY,
        kind,
        status: Status::Open,
        since: tick,
        blocked: None,
        reasons: [0; crate::Blocked::ALL.len()],
    });
    id
}

/// **Dev op: designate the carrion pool on `site` for butchering** (tests, the quick; the
/// session's designations are SESSION-COLONY's): its id. Between ticks only.
pub fn designate(fauna: &mut cubarium_voxel_fauna::Fauna, site: Site) -> Result<u64, String> {
    let tick = fauna.tick();
    let mut state = crate::state_mut(fauna)?;
    Ok(push(&mut state, DesignationKind::Butcher { site }, tick))
}
