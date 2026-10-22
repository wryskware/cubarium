//! **Gather** (J-GATHER; colony P1 §3 wave 2): fruit from designated stands and vine faces, and
//! dead wood, carried to a store.
//!
//! A [`DesignationKind::Gather`] names sites. On each, three sources, in this order:
//! - **stand fruit**: the fruit on the site's plant ([`cubarium_voxel_flora::Flora::take_stand_fruit`]);
//! - **vine beads**: the fruit of the latticevine on the site voxel's four sides and its
//!   underside ([`cubarium_voxel_flora::Flora::take_fruit_patch`]), fruit to a gut;
//! - **dead wood** off the site's ground ([`cubarium_voxel_flora::Flora::take_dead_wood`]), wood.
//!
//! A source is worth the walk while it holds `fauna.settlement.gather.min_items` item units; a
//! gatherer carries one kind, so with fruit in its hands only fruit counts, with wood only wood.
//! The assignment pass hands out only a designation with a source worth it ([`open`]).
//!
//! The machine:
//! 1. **`Travel`** to the nearest designated site worth it (horizontal, wrapped; ties by site).
//! 2. **`Work`** there: `fruit_work_s` or `wood_work_s` seconds per item it will take — the
//!    least of its hands' room (`carry_items`) and what the source holds — then a
//!    **`Request::Take`** with the stand id ([`VINE`] and [`DEAD_WOOD`] name the other two
//!    sources), and **`Await`**. At Commit (after wildlife ate, §2.3.4) the take re-checks the
//!    colonist's reach and the stand on the site, takes at most its hands' room, by site and
//!    pro rata, books only what the plants handed over (the plants' `colony_*_out`, the colony's
//!    `from_flora`) and puts it in its hands. A partial or empty take is a receipt like any other.
//! 3. Hands full, or nothing left worth it: **`Deliver`** to the nearest store with room for the
//!    load (a `StoreIn`); none: it sets the load down where it stands (a loose item, which the
//!    haul job takes on when a store has room) and says `NoStoreRoom`.
//! 4. After a delivery it goes on while the designation holds a source worth it — unless its
//!    body wants food or its hour to sleep has come (then it is done, and the need pass sees to
//!    it).
//!
//! Asleep, it holds nothing. Fleeing, it keeps its load and its phase (`crate::jobs`).

use cubarium_voxel_fauna::{Actions, Animal, ItemUnits, SettlementConfig, State, TICK_HZ};
use cubarium_voxel_flora::{Face, FaceDir, Flora, Site, SpurPhase};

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

/// Item units of `food` in `organic` units.
fn items_of(food: BioFood, organic: f64, units: &ItemUnits) -> f64 {
    let u = food.item().unit(units);
    if u > 0.0 { organic / u } else { 0.0 }
}

/// **The best source on site `s`** for hands holding `hands` (`None`: empty), with its item
/// units: the first of stand fruit, vine beads, dead wood (module note) holding at least
/// `min_items`.
fn best(flora: &Flora, units: &ItemUnits, min_items: f64, s: Site, hands: Option<BioFood>) -> Option<(Source, f64)> {
    let view = flora.view();
    let fits = |food: BioFood| hands.is_none_or(|h| h == food);
    let worth = |food: BioFood, organic: f64| {
        let items = items_of(food, organic, units);
        (organic > 0.0 && items + EPS >= min_items).then_some(items)
    };
    if fits(BioFood::Fruit) {
        if let Some(stand) = view.stand_at(s)
            && let Some(items) = worth(BioFood::Fruit, stand.fruit)
        {
            return Some((Source::Stand(stand.id), items));
        }
        let beads: f64 = vine_faces(s).iter().map(|&f| flora.spur_stock(f, SpurPhase::Fruit)).sum();
        if let Some(items) = worth(BioFood::Fruit, beads) {
            return Some((Source::Vine, items));
        }
    }
    if fits(BioFood::Wood)
        && let Some(g) = view.ground_at(s)
        && let Some(items) = worth(BioFood::Wood, g.dead_wood)
    {
        return Some((Source::DeadWood, items));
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

/// The item units its hands still take (`carry_items` less its load).
fn room(me: &Seat, knobs: &SettlementConfig) -> f64 {
    let held = me.carry.load.as_ref().map_or(0.0, |h| h.stock.items(&knobs.units));
    (knobs.gather.carry_items - held).max(0.0)
}

/// A designated site's goal: its top face (the assignment pass's for a gather designation).
fn site_goal(f: &Ctx<'_>, s: Site) -> Goal {
    let v = f.voxel_m;
    Goal { key: GoalKey::Site(s), at: [(f64::from(s.x) + 0.5) * v, (f64::from(s.y) + 1.0) * v, (f64::from(s.z) + 0.5) * v], reach_m: f.knobs.reach_m }
}

/// **Whether a designation of `kind` has work for `seat`** (the assignment pass's filter): any
/// designation but a gather; a gather while one of its sites holds a source worth it for the
/// seat's hands.
pub(crate) fn open(f: &Ctx<'_>, kind: &DesignationKind, seat: &Seat) -> bool {
    let DesignationKind::Gather { sites } = kind else { return true };
    let Ok(h) = hands(seat) else { return false };
    let k = f.knobs;
    room(seat, k) > EPS && sites.iter().any(|&s| best(f.flora, &k.units, k.gather.min_items, s, h).is_some())
}

/// The designation's sites, while it is a gather.
fn sites<'a>(f: &'a Frozen<'_>, me: &Seat) -> Option<&'a [Site]> {
    match f.state.designations.get(me.job.designation?).map(|d| &d.kind) {
        Some(DesignationKind::Gather { sites }) => Some(sites),
        _ => None,
    }
}

/// **The nearest designated site worth it** for its hands (horizontal, wrapped; ties by site).
fn pick(f: &Frozen<'_>, me: &Seat, h: Option<BioFood>) -> Option<Site> {
    let k = f.knobs;
    let p = me.body.pose;
    sites(f, me)?
        .iter()
        .filter(|&&s| best(f.flora, &k.units, k.gather.min_items, s, h).is_some())
        .map(|&s| {
            let g = site_goal(f, s);
            let (dx, dz) = crate::route::wrapped(p.x, p.z, g.at[0], g.at[2], f.ring_m);
            (dx.hypot(dz), s)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, s)| s)
}

/// Its target site, when it is still worth it; else the next pick.
fn target(f: &Frozen<'_>, me: &Seat, h: Option<BioFood>) -> Option<Site> {
    let k = f.knobs;
    if let Some(Target::Site([x, y, z])) = me.job.target {
        let s = Site { x, y, z };
        if best(f.flora, &k.units, k.gather.min_items, s, h).is_some() {
            return Some(s);
        }
    }
    pick(f, me, h)
}

/// The nearest store with room for `items` (horizontal, wrapped; ties by id).
fn store_for(f: &Frozen<'_>, me: &Seat, items: f64) -> Option<u64> {
    let p = me.body.pose;
    f.state
        .stores
        .0
        .iter()
        .filter(|s| crate::assign::store_room(f.state, s.id, Some(me.id), &f.knobs.units) + EPS >= items)
        .map(|s| {
            let (dx, dz) = crate::route::wrapped(p.x, p.z, s.at[0], s.at[2], f.ring_m);
            (dx.hypot(dz), s.id)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, id)| id)
}

/// Whether its body needs it elsewhere: food, or its hour to sleep with a shelter to go to.
fn needs_break(f: &Frozen<'_>, body: &Animal) -> bool {
    crate::jobs::eat::hungry(body) || (crate::jobs::sleep::wants(f, body) && crate::jobs::sleep::shelters(f.state).next().is_some())
}

/// Where it travels this tick: its site (`Travel`) or its store (`Deliver`).
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    match me.job.phase {
        Phase::Travel => target(f, me, hands(me).ok()?).map(|s| site_goal(f, s)),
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
            if !designated || room(me, k) <= EPS {
                finish(f, me, out);
                return;
            }
            let Some(site) = target(f, me, h) else {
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
                    let Some((source, items)) = best(f.flora, &k.units, k.gather.min_items, site, h) else {
                        out.push(Out::Job(next));
                        return;
                    };
                    let per = match source.food() {
                        BioFood::Wood => k.gather.wood_work_s,
                        _ => k.gather.fruit_work_s,
                    };
                    let need_s = per.max(0.0) * items.min(room(me, k));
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
                if designated && !needs_break(f, body) {
                    let mut next = job.at(Phase::Travel, f.tick);
                    next.target = None;
                    out.push(Out::Job(next));
                } else {
                    out.push(Out::Done);
                }
                return;
            };
            let items = load.stock.items(&k.units);
            let store = match job.dest {
                Some(Dest::Store(s)) if f.state.stores.get(s).is_some() => Some(s),
                _ => store_for(f, me, items),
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
            let more = designated && !needs_break(f, body);
            match (job.count, r.outcome) {
                (AWAIT_TAKE, _) => {
                    // Taken (all, part or none): on while its hands have room and a source is
                    // worth it, else to the store.
                    let full = room(me, k) <= EPS;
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
    if let Source::Stand(id) = source
        && cx.flora.view().stand_at(site).is_none_or(|s| s.id != id)
    {
        return Outcome::Rejected(Reject::TargetGone);
    }
    let knobs = *cx.knobs();
    let held = cx.carries.get(&by).and_then(|c| c.load.as_ref());
    let carried = match held {
        None => 0.0,
        Some(h) if h.stock.key() == crate::stock::LotKey::Bio(food) => h.stock.qty(),
        Some(_) => return Outcome::Rejected(Reject::NoRoom),
    };
    let unit = food.item().unit(&knobs.units);
    let want = knobs.gather.carry_items * unit - carried;
    if !(want > EPS * unit.max(1.0)) {
        return Outcome::Rejected(Reject::NoRoom);
    }
    let taken = match source {
        Source::Stand(_) => cx.flora.take_stand_fruit(site, want),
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
    let tick = fauna.tick();
    let mut state = crate::state_mut(fauna)?;
    let id = state.ids.take();
    state.designations.push(crate::designate::Designation {
        id,
        colony: crate::PLACEHOLDER_COLONY,
        kind: DesignationKind::Gather { sites },
        status: crate::designate::Status::Open,
        since: tick,
        blocked: None,
        reasons: [0; Blocked::ALL.len()],
    });
    Ok(id)
}
