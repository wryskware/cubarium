//! **Butcher** (J-WOOD-MEAT; colony P1 §2.3.5, §7.6): a `Butcher` op on a dead body → meat
//! loads, carried to a store.
//!
//! REMAINS (`design/direction.md`, "A dead body stays a body"): a death leaves the body as its
//! remains record on the animal layer, holding its matter. A [`DesignationKind::Butcher`] names
//! that record by id and is a claim on **taking from it**, never ownership of the carcass:
//! scavengers eat from it meanwhile, a Veilhound may drag it, it rots. Wildlife eats first, in
//! the act; the colony takes what is left at Commit (§2.3.4), out of the animal layer's books
//! (`butchered_out`) into the colony's (`from_fauna`). So what the body died with is always the
//! meat the colony took plus what it holds plus what the scavengers (and decay) took: nothing is
//! booked twice. The job works where the body lies now.
//!
//! The job's machine:
//! 1. **`Travel`** to the site along the route (hands holding something else are emptied first:
//!    a `SetDown` where it stands);
//! 2. **`Work`** there `wood_meat.meat_s_per_org` per unit of the cut, then a `Butcher` op;
//! 3. **`Await`** its receipt: a cut in hand goes on to `Deliver`; nothing cut (the body
//!    spent, or gone) ends the job;
//! 4. **`Deliver`** to the nearest store with room for the load (none: it sets the load down
//!    where it stands, a loose item the haul job takes on), a `StoreIn`, and **`Await`** it.
//!
//! The job ends after each load; the designation, open again, is taken by whoever is nearest
//! (often the same colonist) until the body is spent, when the Commit marks it done.
//!
//! **Scavenging** (FOOD-STAPLE, [`scavenge`]; off by default since 2026-10-24, when Wrysk ruled
//! that colonists eat what they hunt, not carrion): a dead body — any death's, not only a
//! colonist's kill — near a store gets a butcher designation without the player. The colony
//! sees it: a body lying within `wood_meat.scavenge_radius_m` of a store on its face's walking
//! component (what the store's people would see), when one cut of it pays the trip from that
//! store and back (`crate::trip`, the grown colonist's body) and no butcher designation is open
//! or claimed on it. The pack still eats first, in the act.
//!
//! **The hunt's hand-off** goes through the same op (`jobs::hunt`): a `Butcher` op from a
//! colonist that holds a claimed hunt designation cuts nothing; it closes the hunt and opens a
//! butcher designation on the dead body (when it holds organic matter and none is open on
//! it).

use cubarium_voxel_fauna::{Actions, Animal, ComponentId, Founder, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::Site;

use crate::boundary::{Frozen, Out, Seat};
use crate::commit::CommitCx;
use crate::designate::{Designation, DesignationKind, Status};
use crate::jobs::{Dest, Phase};
use crate::ops::{Amounts, Op, Outcome, Reject, Request};
use crate::route::{Goal, GoalKey, Travel};
use crate::stock::{BioFood, Held, LotKey, Measure, Stock};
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

/// A dead body holding this little (organic units) is spent.
pub(crate) const SPENT: f64 = 1e-9;

/// Where a site is worked from: the top of its support face.
pub(crate) fn site_at(site: Site, v: f64) -> [f64; 3] {
    [(f64::from(site.x) + 0.5) * v, (f64::from(site.y) + 1.0) * v, (f64::from(site.z) + 0.5) * v]
}

/// REMAINS: the face dead body `remains` lies on now, while it holds organic matter.
pub(crate) fn lies_at(f: &crate::boundary::Ctx<'_>, remains: u64) -> Option<Site> {
    f.view.remains_of(remains).filter(|r| r.held.organic > SPENT).map(|r| r.site)
}

/// The butcher designation's dead body for job `me`, and the face it lies on now (`None` once
/// it is spent or gone).
fn body_of(f: &Frozen<'_>, me: &Seat) -> Option<(u64, Option<Site>)> {
    match f.state.designations.get(me.job.designation?)?.kind {
        DesignationKind::Butcher { remains, .. } => Some((remains, lies_at(f, remains))),
        _ => None,
    }
}

/// The face job `me`'s dead body lies on now.
fn site_of(f: &Frozen<'_>, me: &Seat) -> Option<Site> {
    body_of(f, me).and_then(|(_, site)| site)
}

/// Where it travels this tick: the body (`Travel`) or its store (`Deliver`).
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    match me.job.phase {
        Phase::Travel => site_of(f, me).map(|site| Goal { key: GoalKey::Site(site), at: site_at(site, f.voxel_m), reach_m: f.knobs.reach_m }),
        Phase::Deliver => crate::jobs::haul::dest_goal(f, me.job.dest?),
        _ => None,
    }
}

/// The nearest store (horizontal, wrapped; ties by id) with room for `items` of measure `m`
/// (FOOD-STAPLE: the stock's own unit) for colonist `by`, from `at`.
pub(crate) fn store_with_room(f: &Frozen<'_>, at: [f64; 3], items: f64, m: Measure, by: u64) -> Option<u64> {
    f.state
        .stores
        .0
        .iter()
        .filter(|s| crate::assign::store_room(f.state, s.id, Some(by), m) + 1e-12 >= items)
        .map(|s| {
            let (dx, dz) = crate::route::wrapped(at[0], at[2], s.at[0], s.at[2], f.wrap);
            (dx.hypot(dz), s.id)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, id)| id)
}

/// **COLONY-REACH-GATES: the nearest store reachable on walking component `comp`** of lineage
/// `founder`'s epoch graph (horizontal, wrapped, from `at`; ties by id) with room for `items` of
/// measure `m` for colonist `by`: a store whose approach face ([`crate::route::approach`]) is a
/// node of that component. `None` with no epoch, or none such.
pub(crate) fn store_on(f: &Frozen<'_>, founder: Founder, comp: ComponentId, at: [f64; 3], items: f64, m: Measure, by: u64) -> Option<u64> {
    let epoch = f.routes.epoch(founder)?;
    f.state
        .stores
        .0
        .iter()
        .filter(|s| crate::assign::store_room(f.state, s.id, Some(by), m) + 1e-12 >= items)
        .filter(|s| {
            let goal = Goal { key: GoalKey::Store(s.id), at: s.at, reach_m: f.knobs.reach_m };
            crate::route::approach(&epoch.graph, &goal, f.wrap).and_then(|site| epoch.graph.component_of(site)) == Some(comp)
        })
        .map(|s| {
            let (dx, dz) = crate::route::wrapped(at[0], at[2], s.at[0], s.at[2], f.wrap);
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
    let (items, m) = (held.stock.qty(), held.stock.measure());
    let at = [body.pose.x, body.pose.y_m, body.pose.z];
    let store = match component_of_body(f, body) {
        Some((founder, comp)) => store_on(f, founder, comp, at, items, m, me.id),
        None => store_with_room(f, at, items, m, me.id),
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
    if matches!(job.phase, Phase::Travel | Phase::Work) && body_of(f, me).is_some_and(|(_, site)| site.is_none()) {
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
            let Some((remains, Some(_))) = body_of(f, me) else {
                out.push(Out::Done);
                return;
            };
            out.push(Out::Hold(Actions::REST));
            let mut next = job;
            next.progress += 1.0 / f64::from(TICK_HZ);
            if next.progress + 1e-9 >= cut_work_s(f, me, body, remains) {
                next = next.at(Phase::Await, f.tick);
                next.count = CUTTING;
                next.progress = 0.0;
                out.push(Out::Job(next));
                out.push(Out::Request(Request::Butcher { remains }));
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
                (CUTTING, _) if me.carry.load.as_ref().is_some_and(meat) => {
                    // STATIONS-A: a cut taken is a butcher's practice.
                    if matches!(r.outcome, Outcome::Committed(_)) {
                        out.push(Out::Practice(crate::stations::Trade::Butcher));
                    }
                    deliver(f, me, body, out)
                }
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
///   and the dead body gets an open butcher designation when it holds organic matter and none
///   is open on it. Nothing is cut.
/// - **A cut**: the colonist within reach of where the body lies, its hands empty or holding
///   meat; up to one carried load (`SettlementConfig::carry_load` of its body) less what it
///   holds, off the body's record (pro rata, possibly less: wildlife ate first), out of the
///   animal layer (`butchered_out`) to the colony (`from_fauna`), into its hands. A spent body
///   marks its butcher designations done.
pub(crate) fn commit_butcher(cx: &mut CommitCx<'_>, op: &mut Op) -> Outcome {
    let Request::Butcher { remains } = op.request else { return Outcome::Rejected(Reject::WrongStock) };
    let by = op.colonist;
    let lying = cx.bodies.remains_at(remains);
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
        // ORDERS-SIM-A: the butcher hand-off carries the hunt's dots.
        let priority = d.priority;
        let open = cx.state.designations.list.iter().any(|d| d.status != Status::Done && matches!(d.kind, DesignationKind::Butcher { remains: r, .. } if r == remains));
        if let Some((site, held)) = lying
            && held > SPENT
            && !open
        {
            push(cx.state, DesignationKind::Butcher { remains, site }, cx.tick, priority);
        }
        return Outcome::Committed(Amounts::default());
    }
    let Some((site, held)) = lying.filter(|&(_, held)| held > SPENT) else {
        done_at(cx.state, remains, true);
        return Outcome::Rejected(Reject::TargetGone);
    };
    let v = cx.world.config().voxel_m;
    let at = site_at(site, v);
    if !cx.in_reach(by, at) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    // FOOD-STAPLE-2: a cut is one carried load, a share of the cutter's body.
    let Some(body) = by.and_then(|b| cx.bodies.body_organic(b)) else { return Outcome::Rejected(Reject::ClaimantGone) };
    let load = cx.knobs().carry_load(body);
    let carried = match by.and_then(|b| cx.carries.get(&b)).and_then(|c| c.load.as_ref()) {
        None => 0.0,
        Some(h) if h.stock.key() == LotKey::Bio(BioFood::Meat) => h.stock.qty(),
        Some(_) => return Outcome::Rejected(Reject::NoRoom),
    };
    let want = load - carried;
    if !(want > SPENT) {
        return Outcome::Rejected(Reject::NoRoom);
    }
    let taken = cx.bodies.take_remains(remains, want);
    if !(taken.organic > 0.0) {
        done_at(cx.state, remains, true);
        return Outcome::Rejected(Reject::TargetGone);
    }
    cx.state.ledger.from_fauna(taken);
    if !(held - taken.organic > SPENT) {
        done_at(cx.state, remains, false);
    }
    let id = cx.new_id();
    let owner = cx.give_back(by, Held { id, stock: Stock::bio(BioFood::Meat, taken) }, at);
    Outcome::Committed(Amounts { taken, stock: Some(owner.id()), ..Amounts::default() })
}

/// **FOOD-STAPLE-3: the work before a cut**, seconds: `wood_meat.meat_s_per_org` per organic
/// unit of the cut `commit_butcher` will take — one carried load less the meat in hand, or what
/// dead body `remains` still holds.
pub(crate) fn cut_work_s(f: &Frozen<'_>, me: &Seat, body: &Animal, remains: u64) -> f64 {
    let held = me.carry.load.as_ref().filter(|h| h.stock.key() == LotKey::Bio(BioFood::Meat)).map_or(0.0, |h| h.stock.qty());
    let left = f.view.remains_of(remains).map_or(0.0, |r| r.held.organic);
    let cut = (f.knobs.carry_load(body.body) - held).min(left).max(0.0);
    f.knobs.wood_meat.meat_s_per_org.max(0.0) * cut
}

/// Every butcher designation on dead body `remains` done (`gone`: its target gone, the
/// designation's own record of why).
fn done_at(state: &mut ColonyState, remains: u64, gone: bool) {
    for d in state.designations.list.iter_mut() {
        if matches!(d.kind, DesignationKind::Butcher { remains: r, .. } if r == remains) {
            if gone {
                d.target_gone();
            } else {
                d.status = Status::Done;
            }
        }
    }
}

/// A new open designation of `kind` of the placeholder colony, made at `tick` by the colony
/// itself (open at once: no drone) with `priority` dots: its id.
pub(crate) fn push(state: &mut ColonyState, kind: DesignationKind, tick: u64, priority: u8) -> u64 {
    let id = state.ids.take();
    state.designations.push(Designation::new(id, kind, tick, priority, crate::designate::Delivery::Instant));
    id
}

/// Whether the scavenge pass looks this tick: a radius, a store, and its period's tick.
pub(crate) fn scavenge_due(knobs: &SettlementConfig, state: &ColonyState, tick: u64) -> bool {
    let wm = &knobs.wood_meat;
    let period = SettlementConfig::ticks(wm.scavenge_period_s, TICK_HZ).max(1);
    // TICK-TAILS: on its own phase (`cubarium_voxel::cadence::SCAVENGE`).
    wm.scavenge_radius_m > 0.0 && !state.stores.0.is_empty() && cubarium_voxel::cadence::on_phase(tick, period, cubarium_voxel::cadence::SCAVENGE)
}

/// **The scavenge pass** (module note; serial, before the assignment pass, on its period): open
/// butcher designations on spent bodies are closed (`TargetGone`: it rotted or was eaten), then
/// each dead body near a store on its ground with no butcher designation open or claimed on it,
/// whose one cut pays (`min(what it holds, carry_load)` of the grown colonist's body, for the
/// walk there and back from its nearest such store and the cut's paced work), gets one. Reads
/// the bodies as the boundary finds them (wildlife has not eaten this tick yet; the cut at
/// Commit takes what is left).
///
/// `founder` is the colony's people's lineage (the colonists', the boundary's first seat's): its
/// walking graph says which ground a store stands on, its grown body judges the cut.
pub(crate) fn scavenge(f: &crate::boundary::Ctx<'_>, state: &mut ColonyState, routes: &crate::route::RouteCache, founder: Option<Founder>) -> u32 {
    if !scavenge_due(f.knobs, state, f.tick) {
        return 0;
    }
    let Some(founder) = founder else { return 0 };
    let Some(epoch) = routes.epoch(founder) else { return 0 };
    let graph = &epoch.graph;
    for d in state.designations.list.iter_mut() {
        if let DesignationKind::Butcher { remains, .. } = d.kind
            && d.status == Status::Open
            && lies_at(f, remains).is_none()
        {
            d.target_gone();
        }
    }
    let wm = f.knobs.wood_meat;
    let reach = f.knobs.reach_m;
    let dist = |a: [f64; 3], b: [f64; 3]| {
        let (dx, dz) = crate::route::wrapped(a[0], a[2], b[0], b[2], f.wrap);
        dx.hypot(dz)
    };
    let stores: Vec<([f64; 3], ComponentId)> = state
        .stores
        .0
        .iter()
        .filter_map(|s| {
            let goal = Goal { key: GoalKey::Store(s.id), at: s.at, reach_m: reach };
            Some((s.at, graph.component_of(crate::route::approach(graph, &goal, f.wrap)?)?))
        })
        .collect();
    if stores.is_empty() {
        return 0;
    }
    let busy: Vec<u64> = state
        .designations
        .list
        .iter()
        .filter(|d| d.status != Status::Done)
        .filter_map(|d| match d.kind {
            DesignationKind::Butcher { remains, .. } => Some(remains),
            _ => None,
        })
        .collect();
    let carrier = crate::trip::Carrier::adult(f.config, f.knobs, founder);
    let mut new: Vec<(u64, Site)> = Vec::new();
    for r in f.view.remains().iter().filter(|r| r.held.organic > SPENT) {
        let at = site_at(r.site, f.voxel_m);
        if !stores.iter().any(|(p, _)| dist(*p, at) <= wm.scavenge_radius_m) || busy.contains(&r.id) {
            continue;
        }
        let goal = Goal { key: GoalKey::Site(r.site), at, reach_m: reach };
        let Some(comp) = crate::route::approach(graph, &goal, f.wrap).and_then(|s| graph.component_of(s)) else { continue };
        let Some(d) = stores.iter().filter(|(_, c)| *c == comp).map(|(p, _)| dist(*p, at)).filter(|d| *d <= wm.scavenge_radius_m).min_by(f64::total_cmp) else {
            continue;
        };
        let cut = r.held.organic.min(f.knobs.carry_load(carrier.body));
        if carrier.pays(BioFood::Meat, cut, 2.0 * d, wm.meat_s_per_org.max(0.0) * cut, f.knobs.trip_margin) {
            new.push((r.id, r.site));
        }
    }
    for &(remains, site) in &new {
        push(state, DesignationKind::Butcher { remains, site }, f.tick, f.knobs.orders.normal_dots());
    }
    new.len() as u32
}

/// **Dev op: designate dead body `remains` for butchering** (tests, the quick; the session's
/// designations are SESSION-COLONY's): its id. Between ticks only.
pub fn designate(fauna: &mut cubarium_voxel_fauna::Fauna, remains: u64) -> Result<u64, String> {
    let Some(site) = fauna.view().remains.iter().find(|r| r.id == remains).map(|r| r.site) else {
        return Err(format!("no dead body {remains}"));
    };
    crate::offer(fauna, DesignationKind::Butcher { remains, site }, None, true)
}
