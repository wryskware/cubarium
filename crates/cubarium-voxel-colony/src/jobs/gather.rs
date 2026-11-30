//! **Gather** (J-GATHER; colony P1 §3 wave 2): fruit from designated stands and vine faces, and
//! dead wood, carried to a store.
//!
//! A [`DesignationKind::Gather`] names sites. On each, it looks for:
//! - **stand fruit**: the top plant's fruit, then the understorey's ([`Flora::take_stand_fruit_in`]);
//! - **vine beads**: the fruit of the latticevine on the site voxel's four sides and its
//!   underside ([`cubarium_voxel_flora::Flora::take_fruit_patch`]), fruit to a gut;
//! - **dead wood** off the site's ground ([`cubarium_voxel_flora::Flora::take_dead_wood`]), wood.
//!
//! **Worth the walk** (FOOD-STAPLE; `crate::trip`): a designation is worth it for a colonist
//! while the trip pays in its own physiology — `yield × take ≥ trip_margin × (maintenance +
//! motor) × body × (walk / cruise + work)` — `take` summed over the designation's sites holding
//! the food, nearest first from the colonist, until one load (`gather.carry_body_fraction` of its
//! body, less what it holds); `walk` from the colonist to the farthest of those sites and on to
//! its nearest store (to where it stands, with none), less the walk to the store it owes anyway
//! with a load in hand; `work` that take at `fruit_s_per_org` or `wood_s_per_org`. A gatherer
//! carries one kind, so with fruit in its hands only fruit counts, with wood only wood; empty, it
//! tries fruit, then wood. No display unit enters (`fauna.settlement.units` only rounds the UI's
//! counts). The assignment pass hands out only a designation worth it ([`open`]).
//!
//! The machine:
//! 1. **`Travel`** to the nearest designated site holding the trip's food (horizontal, wrapped;
//!    ties by site).
//! 2. **`Work`** there: `fruit_s_per_org` or `wood_s_per_org` seconds per organic unit it will
//!    take off the site's first source holding it — the least of its hands' room and what the
//!    source holds — then a **`Request::Take`** with the stand id ([`VINE`] and [`DEAD_WOOD`]
//!    name the other two sources), and **`Await`**. At Commit (after wildlife ate, §2.3.4) the
//!    take re-checks the colonist's reach and the stand on the site, takes at most its hands'
//!    room, by site and pro rata, books only what the plants handed over (the plants'
//!    `colony_*_out`, the colony's `from_flora`) and puts it in its hands. A partial or empty
//!    take is a receipt like any other.
//! 3. Hands full, or nothing left worth it: **`Deliver`** to the nearest store with room for the
//!    load (a `StoreIn`); none: it sets the load down where it stands (a loose item, which the
//!    haul job takes on when a store has room) and says `NoStoreRoom`.
//! 4. After a delivery it goes on while the designation is worth it — unless its
//!    body wants food or its hour to sleep has come (then it is done, and the need pass sees to
//!    it).
//!
//! Asleep, it holds nothing. Fleeing, it keeps its load and its phase (`crate::jobs`).

use cubarium_voxel_fauna::{Actions, Animal, SettlementConfig, State, TICK_HZ};
use cubarium_voxel_flora::{Face, FaceDir, FaceLayer, Flora, FloraView, Site, SpurPhase, Stand};

use crate::assign::Target;
use crate::boundary::{Ctx, Frozen, Out, Seat};
use crate::commit::CommitCx;
use crate::designate::{Blocked, DesignationKind};
use crate::jobs::{Dest, Phase};
use crate::ops::{Amounts, Op, Outcome, Reject, Request};
use crate::route::{Goal, GoalKey, Travel};
use crate::stock::{BioFood, Held, Stock};

/// Whether this job plans and commits.
pub const READY: bool = true;

/// [`Request::Take`]'s `stand` for the site's **vine beads** (stand ids count up from 0 and never
/// reach it).
pub const VINE: u64 = u64::MAX;
/// [`Request::Take`]'s `stand` for the site's **dead wood**.
pub const DEAD_WOOD: u64 = u64::MAX - 1;

/// [`crate::jobs::Job::count`] in `Await`: which op it waits on.
const AWAIT_TAKE: u32 = 0;
const AWAIT_STORE: u32 = 1;
const AWAIT_SET_DOWN: u32 = 2;

/// A small slack on item comparisons (pure numerics).
const EPS: f64 = 1e-9;

/// One source on a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// The fruit of the plant stand with this id.
    Stand(u64),
    Vine,
    DeadWood,
}

impl Source {
    fn stand(self) -> u64 {
        match self {
            Source::Stand(id) => id,
            Source::Vine => VINE,
            Source::DeadWood => DEAD_WOOD,
        }
    }

    fn of(stand: u64) -> Source {
        match stand {
            VINE => Source::Vine,
            DEAD_WOOD => Source::DeadWood,
            id => Source::Stand(id),
        }
    }

    fn food(self) -> BioFood {
        match self {
            Source::Stand(_) | Source::Vine => BioFood::Fruit,
            Source::DeadWood => BioFood::Wood,
        }
    }
}

/// The faces of site voxel `s` a vine's beads may hang on: its four sides and its underside.
fn vine_faces(s: Site) -> [Face; 5] {
    let f = |dir| Face::new(s.x, s.y, s.z, dir);
    [f(FaceDir::SIDES[0]), f(FaceDir::SIDES[1]), f(FaceDir::SIDES[2]), f(FaceDir::SIDES[3]), f(FaceDir::Down)]
}

/// The site's two plant layers in gather order, if occupied.
fn plants_on<'a>(view: &FloraView<'a>, site: Site) -> impl Iterator<Item = &'a Stand> {
    view.stands_on(site)
        .iter()
        .filter(|st| matches!(st.place, FaceLayer::Plant | FaceLayer::Under))
}

/// **What site `s` holds of `food`**, organic units, and its first source holding any (module
/// note's order: stand fruit, then vine beads; dead wood).
fn holds(flora: &Flora, s: Site, food: BioFood) -> (f64, Option<Source>) {
    let view = flora.view();
    match food {
        BioFood::Fruit => {
            let mut stands = plants_on(&view, s).filter(|st| st.fruit > 0.0).peekable();
            let first_stand = stands.peek().map(|st| Source::Stand(st.id));
            let fruit: f64 = stands.map(|st| st.fruit).sum();
            let beads: f64 = vine_faces(s).iter().map(|&f| flora.spur_stock(f, SpurPhase::Fruit)).sum();
            (fruit + beads.max(0.0), first_stand.or_else(|| (beads > 0.0).then_some(Source::Vine)))
        }
        BioFood::Wood => {
            let wood = view.ground_at(s).map_or(0.0, |g| g.dead_wood);
            (wood.max(0.0), (wood > 0.0).then_some(Source::DeadWood))
        }
        BioFood::Meat => (0.0, None),
    }
}

/// Whether this site currently holds any of the sources the gather job can take.
/// The brush uses the job's own source accounting, before a colonist weighs the trip.
pub fn available(flora: &Flora, site: Site) -> bool {
    holds(flora, site, BioFood::Fruit).0 > 0.0 || holds(flora, site, BioFood::Wood).0 > 0.0
}

/// **The trip a designation of `sites` offers** a colonist at `at` with body `body`, holding
/// `held` organic units of `hands` (module note): the food it would gather and its sites holding
/// it, nearest first (horizontal, wrapped; ties by site), while the trip pays. `None` when no
/// food pays.
fn trip(f: &Frozen<'_>, sites: &[Site], at: [f64; 3], body: &Animal, held: f64, hands: Option<BioFood>) -> Option<(BioFood, Vec<Site>)> {
    let k = f.knobs;
    let founder = body.founder?;
    let carrier = crate::trip::Carrier::of(f.config, k, founder, body.body);
    let room = (k.carry_load(body.body) - held).max(0.0);
    if !(room > EPS) {
        return None;
    }
    let dist = |a: [f64; 3], b: [f64; 3]| {
        let (dx, dz) = crate::route::wrapped(a[0], a[2], b[0], b[2], f.wrap);
        dx.hypot(dz)
    };
    let home = f
        .state
        .stores
        .0
        .iter()
        .map(|s| (dist(at, s.at), s.id, s.at))
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map_or(at, |(_, _, p)| p);
    let owed = if held > 0.0 { dist(at, home) } else { 0.0 };
    let foods: &[BioFood] = match hands {
        Some(BioFood::Fruit) => &[BioFood::Fruit],
        Some(BioFood::Wood) => &[BioFood::Wood],
        Some(BioFood::Meat) => &[],
        None => &[BioFood::Fruit, BioFood::Wood],
    };
    for &food in foods {
        let mut near: Vec<(f64, Site, f64)> = sites
            .iter()
            .filter_map(|&s| {
                let (q, _) = holds(f.flora, s, food);
                (q > 0.0).then(|| (dist(at, site_goal(f, s).at), s, q))
            })
            .collect();
        if near.is_empty() {
            continue;
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let (mut take, mut far) = (0.0, near[0].1);
        for &(_, s, q) in &near {
            if take + EPS >= room {
                break;
            }
            take += q.min(room - take);
            far = s;
        }
        let far_at = site_goal(f, far).at;
        let walk = (dist(at, far_at) + dist(far_at, home) - owed).max(0.0);
        let per = match food {
            BioFood::Wood => k.gather.wood_s_per_org,
            _ => k.gather.fruit_s_per_org,
        };
        if carrier.pays(food, take, walk, per.max(0.0) * take, k.trip_margin) {
            return Some((food, near.into_iter().map(|(_, s, _)| s).collect()));
        }
    }
    None
}

/// What its hands hold: `Ok(None)` empty, `Ok(Some(food))` a bio load of that food, `Err(())`
/// anything else (it cannot gather into it).
fn hands(me: &Seat) -> Result<Option<BioFood>, ()> {
    match me.carry.load.as_ref().map(|h| &h.stock) {
        None => Ok(None),
        Some(Stock::Bio { food: food @ (BioFood::Fruit | BioFood::Wood), .. }) => Ok(Some(*food)),
        Some(_) => Err(()),
    }
}

/// What its hands hold, organic units.
fn held(me: &Seat) -> f64 {
    me.carry.load.as_ref().map_or(0.0, |h| h.stock.qty())
}

/// The organic units its hands still take: `carry_body_fraction` of its body less its load.
fn room(me: &Seat, body: &Animal, knobs: &SettlementConfig) -> f64 {
    (knobs.carry_load(body.body) - held(me)).max(0.0)
}

/// A designated site's goal: its top face (the assignment pass's for a gather designation).
fn site_goal(f: &Ctx<'_>, s: Site) -> Goal {
    let v = f.voxel_m;
    Goal { key: GoalKey::Site(s), at: [(f64::from(s.x) + 0.5) * v, (f64::from(s.y) + 1.0) * v, (f64::from(s.z) + 0.5) * v], reach_m: f.knobs.reach_m }
}

/// **Whether a designation of `kind` has work for `seat`** (the assignment pass's filter): any
/// designation but a gather; a gather while its trip pays for the seat (module note).
pub(crate) fn open(f: &Ctx<'_>, state: &crate::ColonyState, routes: &crate::route::RouteCache, kind: &DesignationKind, seat: &Seat) -> bool {
    let DesignationKind::Gather { sites } = kind else { return true };
    let Ok(h) = hands(seat) else { return false };
    let frozen = Frozen { cx: f, state, routes };
    let b = &seat.body;
    trip(&frozen, sites, [b.pose.x, b.pose.y_m, b.pose.z], b, held(seat), h).is_some()
}

/// LANDING-PROVISIONS: whether the trip a gather of `kind` offers `seat` now is for fruit (food;
/// [`open`]'s trip, which tries fruit before dead wood).
pub(crate) fn fruit_trip(f: &Ctx<'_>, state: &crate::ColonyState, routes: &crate::route::RouteCache, kind: &DesignationKind, seat: &Seat) -> bool {
    let DesignationKind::Gather { sites } = kind else { return false };
    let Ok(h) = hands(seat) else { return false };
    let frozen = Frozen { cx: f, state, routes };
    let b = &seat.body;
    trip(&frozen, sites, [b.pose.x, b.pose.y_m, b.pose.z], b, held(seat), h).is_some_and(|(food, _)| food == BioFood::Fruit)
}

/// The designation's sites, while it is a gather.
fn sites<'a>(f: &'a Frozen<'_>, me: &Seat) -> Option<&'a [Site]> {
    match f.state.designations.get(me.job.designation?).map(|d| &d.kind) {
        Some(DesignationKind::Gather { sites }) => Some(sites),
        _ => None,
    }
}

/// **Its target site and the trip's food**: its target, while it still holds the food of a trip
/// that pays; else the nearest site of that trip (module note).
fn target(f: &Frozen<'_>, me: &Seat, body: &Animal, h: Option<BioFood>) -> Option<(Site, BioFood)> {
    let p = body.pose;
    let (food, near) = trip(f, sites(f, me)?, [p.x, p.y_m, p.z], body, held(me), h)?;
    if let Some(Target::Site([x, y, z])) = me.job.target {
        let s = Site { x, y, z };
        if near.contains(&s) {
            return Some((s, food));
        }
    }
    near.first().map(|&s| (s, food))
}

/// The nearest store with room for its load (its own unit, FOOD-STAPLE; horizontal, wrapped;
/// ties by id).
fn store_for(f: &Frozen<'_>, me: &Seat, load: &Stock) -> Option<u64> {
    let p = me.body.pose;
    let (items, m) = (load.qty(), load.measure());
    f.state
        .stores
        .0
        .iter()
        .filter(|s| crate::assign::store_room(f.state, s.id, Some(me.id), m) + EPS >= items)
        .map(|s| {
            let (dx, dz) = crate::route::wrapped(p.x, p.z, s.at[0], s.at[2], f.wrap);
            (dx.hypot(dz), s.id)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, id)| id)
}

/// Whether its body needs it elsewhere: food, or its hour to sleep with a shelter to go to.
fn needs_break(f: &Frozen<'_>, me: &Seat, body: &Animal) -> bool {
    break_for(f, me, body).is_some()
}

/// ORDERS-SIM-A: what its body needs it for, when anything: food first (ate), then its hour to
/// sleep with a shelter to go to (slept). LATRINE: a body due to go (relieved) is read off its
/// urge (between loads; an urgent one drops the job anyway, `crate::jobs::relieve::interrupts`).
fn break_for(f: &Frozen<'_>, me: &Seat, body: &Animal) -> Option<crate::designate::Interrupt> {
    if crate::jobs::eat::hungry(body) {
        Some(crate::designate::Interrupt::Ate)
    } else if crate::jobs::relieve::due(&me.urge) {
        Some(crate::designate::Interrupt::Relieved)
    } else if crate::jobs::sleep::wants(f, body) && crate::jobs::sleep::shelters(f.state).next().is_some() {
        Some(crate::designate::Interrupt::Slept)
    } else {
        None
    }
}

/// Where it travels this tick: its site (`Travel`) or its store (`Deliver`).
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    match me.job.phase {
        Phase::Travel => target(f, me, &me.body, hands(me).ok()?).map(|(s, _)| site_goal(f, s)),
        Phase::Deliver => crate::jobs::haul::dest_goal(f, me.job.dest?),
        _ => None,
    }
}

/// Its load to a store: `Deliver` (no destination yet: the next tick picks one).
fn to_deliver(f: &Frozen<'_>, me: &Seat, out: &mut Vec<Out>) {
    let mut next = me.job.at(Phase::Deliver, f.tick);
    next.dest = None;
    next.progress = 0.0;
    out.push(Out::Job(next));
}

/// No more work here: deliver what it holds, else done.
fn finish(f: &Frozen<'_>, me: &Seat, out: &mut Vec<Out>) {
    if me.carry.load.is_some() {
        to_deliver(f, me, out);
    } else {
        out.push(Out::Done);
    }
}

/// Set its load down where it stands, and wait on that.
fn set_down(f: &Frozen<'_>, me: &Seat, out: &mut Vec<Out>) {
    let mut next = me.job.at(Phase::Await, f.tick);
    next.count = AWAIT_SET_DOWN;
    out.push(Out::Job(next));
    out.push(Out::Request(Request::SetDown));
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    if body.state == State::Asleep {
        return;
    }
    let job = me.job;
    let k = f.knobs;
    let reach = k.reach_m;
    let blocked_too_long = || f.tick.saturating_sub(job.since) > SettlementConfig::ticks(k.blocked_after_s, TICK_HZ);
    let designated = job.designation.is_some_and(|d| f.state.designations.get(d).is_some());
    if let Some(d) = job.designation
        && designated
        && f.state.claims.holder(Target::Designation(d)) != Some(me.id)
    {
        out.push(Out::Claim(Target::Designation(d)));
    }
    match job.phase {
        Phase::Travel | Phase::Work => {
            let Ok(h) = hands(me) else {
                finish(f, me, out);
                return;
            };
            if !designated || room(me, body, k) <= EPS {
                finish(f, me, out);
                return;
            }
            let Some((site, food)) = target(f, me, body, h) else {
                finish(f, me, out);
                return;
            };
            let cell = [site.x, site.y, site.z];
            let mut next = job;
            if next.target != Some(Target::Site(cell)) {
                next = job.at(Phase::Travel, f.tick);
                next.target = Some(Target::Site(cell));
                next.progress = 0.0;
            }
            let goal = site_goal(f, site);
            match crate::jobs::arrive(f, body, &goal, reach, crate::jobs::Spot::Point(goal.at)) {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    if next.phase != Phase::Work {
                        next = next.at(Phase::Work, f.tick);
                        next.progress = 0.0;
                    }
                    let (_, Some(source)) = holds(f.flora, site, food) else {
                        out.push(Out::Job(next));
                        return;
                    };
                    let there = match source {
                        Source::Stand(id) => plants_on(&f.flora.view(), site)
                            .find(|st| st.id == id)
                            .map_or(0.0, |st| st.fruit),
                        Source::Vine => vine_faces(site).iter().map(|&x| f.flora.spur_stock(x, SpurPhase::Fruit)).sum(),
                        Source::DeadWood => f.flora.view().ground_at(site).map_or(0.0, |g| g.dead_wood),
                    };
                    let per = match food {
                        BioFood::Wood => k.gather.wood_s_per_org,
                        _ => k.gather.fruit_s_per_org,
                    };
                    let need_s = per.max(0.0) * there.max(0.0).min(room(me, body, k));
                    next.progress += 1.0 / f64::from(TICK_HZ);
                    if next.progress + EPS >= need_s {
                        next = next.at(Phase::Await, f.tick);
                        next.count = AWAIT_TAKE;
                        out.push(Out::Job(next));
                        out.push(Out::Request(Request::Take { site, stand: source.stand() }));
                    } else {
                        out.push(Out::Job(next));
                    }
                }
                Travel::Go(a) => {
                    if next.phase == Phase::Work {
                        next = next.at(Phase::Travel, f.tick);
                    }
                    out.push(Out::Hold(a));
                    if next != job {
                        out.push(Out::Job(next));
                    }
                }
                Travel::Blocked(why) => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(why));
                    if next != job {
                        out.push(Out::Job(next));
                    }
                    if blocked_too_long() {
                        finish(f, me, out);
                    }
                }
            }
        }
        Phase::Deliver => {
            let Some(load) = me.carry.load.as_ref() else {
                if designated && !needs_break(f, me, body) {
                    let mut next = job.at(Phase::Travel, f.tick);
                    next.target = None;
                    out.push(Out::Job(next));
                } else {
                    // ORDERS-SIM-A: an order let go for the body's needs is interrupted.
                    if designated && let Some(cause) = break_for(f, me, body) {
                        out.push(Out::Interrupted(cause));
                    }
                    out.push(Out::Done);
                }
                return;
            };
            let store = match job.dest {
                Some(Dest::Store(s)) if f.state.stores.get(s).is_some() => Some(s),
                _ => store_for(f, me, &load.stock),
            };
            let Some(store) = store else {
                out.push(Out::Hold(Actions::REST));
                out.push(Out::Block(Blocked::NoStoreRoom));
                set_down(f, me, out);
                return;
            };
            let mut next = job;
            if next.dest != Some(Dest::Store(store)) {
                next.dest = Some(Dest::Store(store));
            }
            let Some(goal) = crate::jobs::haul::dest_goal(f, Dest::Store(store)) else {
                set_down(f, me, out);
                return;
            };
            match crate::jobs::arrive(f, body, &goal, reach, crate::jobs::Spot::Point(goal.at)) {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    let mut next = next.at(Phase::Await, f.tick);
                    next.count = AWAIT_STORE;
                    out.push(Out::Job(next));
                    out.push(Out::Request(Request::StoreIn { store }));
                }
                Travel::Go(a) => {
                    out.push(Out::Hold(a));
                    if next != job {
                        out.push(Out::Job(next));
                    }
                }
                Travel::Blocked(why) => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(why));
                    if next != job {
                        out.push(Out::Job(next));
                    }
                    if blocked_too_long() {
                        set_down(f, me, out);
                    }
                }
            }
        }
        Phase::Await => {
            let Some(op) = job.op else {
                finish(f, me, out);
                return;
            };
            out.push(Out::Hold(Actions::REST));
            let Some(r) = f.state.receipts.0.get(&op) else {
                if !f.state.ops.0.contains_key(&op) {
                    finish(f, me, out);
                }
                return;
            };
            out.push(Out::Consume(op));
            let more = designated && !needs_break(f, me, body);
            match (job.count, r.outcome) {
                (AWAIT_TAKE, _) => {
                    // Taken (all, part or none): on while its hands have room and a source is
                    // worth it, else to the store.
                    let full = room(me, body, k) <= EPS;
                    if !full && more {
                        let mut next = job.at(Phase::Travel, f.tick);
                        next.progress = 0.0;
                        out.push(Out::Job(next));
                    } else {
                        finish(f, me, out);
                    }
                }
                (AWAIT_STORE, Outcome::Committed(_)) | (AWAIT_SET_DOWN, _) => {
                    if more && me.carry.load.is_none() {
                        let mut next = job.at(Phase::Travel, f.tick);
                        next.target = None;
                        next.dest = None;
                        next.progress = 0.0;
                        out.push(Out::Job(next));
                    } else {
                        // ORDERS-SIM-A: an order let go for the body's needs is interrupted.
                        if designated && me.carry.load.is_none() && let Some(cause) = break_for(f, me, body) {
                            out.push(Out::Interrupted(cause));
                        }
                        out.push(Out::Done);
                    }
                }
                (AWAIT_STORE, Outcome::Rejected(_)) => {
                    if me.carry.load.is_some() {
                        set_down(f, me, out);
                    } else {
                        out.push(Out::Done);
                    }
                }
                _ => out.push(Out::Done),
            }
        }
        _ => out.push(Out::Done),
    }
}

/// **The take at Commit** (module note): checked and applied whole, or refused. The colonist
/// must stand within reach of the site's top, with hands empty or holding the source's food,
/// and room in them; a stand take needs that stand still on the site. It takes at most the
/// hands' room, books what the plants handed over as theirs to the colony, and puts it in the
/// colonist's hands.
pub(crate) fn commit_take(cx: &mut CommitCx<'_>, op: &mut Op) -> Outcome {
    let Request::Take { site, stand } = op.request else { return Outcome::Rejected(Reject::WrongStock) };
    let Some(by) = op.colonist else { return Outcome::Rejected(Reject::ClaimantGone) };
    let v = cx.world.config().voxel_m;
    let at = [(f64::from(site.x) + 0.5) * v, (f64::from(site.y) + 1.0) * v, (f64::from(site.z) + 0.5) * v];
    if !cx.in_reach(Some(by), at) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    let source = Source::of(stand);
    let food = source.food();
    let place = if let Source::Stand(id) = source {
        let Some(st) = plants_on(&cx.flora.view(), site).find(|st| st.id == id) else {
            return Outcome::Rejected(Reject::TargetGone);
        };
        Some(st.place)
    } else {
        None
    };
    let knobs = *cx.knobs();
    let held = cx.carries.get(&by).and_then(|c| c.load.as_ref());
    let carried = match held {
        None => 0.0,
        Some(h) if h.stock.key() == crate::stock::LotKey::Bio(food) => h.stock.qty(),
        Some(_) => return Outcome::Rejected(Reject::NoRoom),
    };
    // FOOD-STAPLE: its hands take a share of its body, organic units.
    let Some(body) = cx.bodies.body_organic(by) else { return Outcome::Rejected(Reject::ClaimantGone) };
    let want = knobs.carry_load(body) - carried;
    if !(want > EPS) {
        return Outcome::Rejected(Reject::NoRoom);
    }
    let taken = match source {
        Source::Stand(_) => place.and_then(|place| cx.flora.take_stand_fruit_in(site, place, want)),
        Source::Vine => cx.flora.take_fruit_patch(&vine_faces(site), want),
        Source::DeadWood => cx.flora.take_dead_wood(site, want),
    };
    let Some(taken) = taken else { return Outcome::Rejected(Reject::TargetGone) };
    cx.flora.book_to_colony(taken);
    cx.state.ledger.from_flora(taken);
    let id = cx.new_id();
    let owner = cx.give_back(Some(by), Held { id, stock: Stock::bio(food, taken) }, op.at);
    Outcome::Committed(Amounts { taken, stock: Some(owner.id()), ..Amounts::default() })
}

/// **Dev op: designate `sites` for gathering** (tests, the quick; the session's designations are
/// SESSION-COLONY's): a gather designation of the placeholder colony, open, its id. Between
/// ticks only.
pub fn designate(fauna: &mut cubarium_voxel_fauna::Fauna, sites: Vec<Site>) -> Result<u64, String> {
    if sites.is_empty() {
        return Err("a gather designation of no site".into());
    }
    crate::offer(fauna, DesignationKind::Gather { sites }, None, true)
}

#[cfg(test)]
#[path = "gather_tests.rs"]
mod tests;
#[cfg(test)] #[path = "gather_under_indep_tests.rs"] mod gather_under_indep_tests;
