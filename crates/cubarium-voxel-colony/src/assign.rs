//! **Claims, reservations and the serial assignment pass** (colony P1 §2.3.2–3; Astra 14).
//!
//! **Claims bind colonists only**: a colony reservation of a target (an item, a stand, a site,
//! an animal), never a wildlife one. A claim is live: it goes when its claimant or its animal
//! target leaves the layer. **Reservations** add quantities: how much of a target a colonist
//! takes, and the store room its haul will fill, so a store never passes its capacity with
//! inbound room reserved.
//!
//! **Assignment is one serial pass at the start of the boundary**, before any plan. Idle
//! colonists go in id order; each considers reachable open work nearest first by route
//! distance, taking the first offer it accepts, found by one bounded search outward from it (`work_search_steps`, over the
//! designations' chunk index and the loose items), never a field per candidate. Ties go to the
//! lower designation (or item) id. What it reserves is written as it goes, so a later colonist
//! sees it; the result is frozen and the per-body plans read it. Only kinds whose module is
//! ready ([`crate::jobs::JobKind::ready`]) are handed out.

use std::collections::BTreeMap;

use cubarium_voxel_fauna::Founder;
use serde::{Deserialize, Serialize};

use crate::ColonyState;
use crate::boundary::{Ctx, Frozen, Seat};
use crate::designate::{Blocked, DesignationKind, Status};
use crate::jobs::{Dest, Job, JobKind, Phase};
use crate::route::{Goal, GoalKey, RouteCache};
use crate::stock::{Cell, StockId};

/// What a job can claim, so two colonists never take the same target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Workshop(u64),
    ArmAtStore(u64),
    Animal(u64),
    Plant(u64),
    /// A loose item (its stock id).
    Item(StockId),
    /// A voxel, `[x, y, z]`.
    Site(Cell),
    /// A designation (one colonist works it at a time).
    Designation(u64),
    /// HUNT-PARTY: seat `seat` of hunt party `party` mustering at a station (`crate::stations`);
    /// seat 0 is its leader's. The claim is the seat: who holds it is in the party.
    Seat { party: u64, seat: u32 },
}

/// **The claims**: each target's claiming colonist (its animal id). Saved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Claims(pub BTreeMap<Target, u64>);

impl Claims {
    /// Every claim colonist `by` holds released.
    pub fn release_by(&mut self, by: u64) {
        self.0.retain(|_, holder| *holder != by);
    }

    /// Every claim held by, or on, one of `ids` (rising) released.
    pub fn release(&mut self, ids: &[u64]) {
        let has = |id: u64| ids.binary_search(&id).is_ok();
        self.0.retain(|t, by| !has(*by) && !matches!(*t, Target::Animal(a) if has(a)));
    }

    /// Claim `target` for `by` (it keeps one it holds). `false` when another holds it.
    pub fn take(&mut self, target: Target, by: u64) -> bool {
        match self.0.get(&target) {
            Some(&holder) => holder == by,
            None => {
                self.0.insert(target, by);
                true
            }
        }
    }

    pub fn holder(&self, target: Target) -> Option<u64> {
        self.0.get(&target).copied()
    }
}

/// **One colonist's reservation**: the quantity of its target it takes (its own unit) and the
/// store room its delivery fills (FOOD-STAPLE: in the stock's own unit, counted in `measure`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reservation {
    pub qty: f64,
    pub store: Option<u64>,
    pub room: f64,
    #[serde(default)]
    pub measure: crate::stock::Measure,
    /// CISTERN-2: the cistern (its building) whose room `room` m³ of water on its way fills (a
    /// fetch's or a carried load's pour); `None` for every other reservation, and in a save from
    /// before it.
    #[serde(default)]
    pub cistern: Option<u64>,
}

/// **The reservations**, by colonist. Saved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reservations(pub BTreeMap<u64, Reservation>);

impl Reservations {
    /// CISTERN-2: water reserved inbound to cistern `cistern`, m³, by every colonist but `but`.
    pub fn inbound_cistern(&self, cistern: u64, but: Option<u64>) -> f64 {
        self.0.iter().filter(|(c, r)| r.cistern == Some(cistern) && Some(**c) != but).map(|(_, r)| r.room).sum()
    }

    /// Room in `m` reserved inbound to store `store`, by every colonist but `but`.
    pub fn inbound(&self, store: u64, but: Option<u64>, m: crate::stock::Measure) -> f64 {
        self.0.iter().filter(|(c, r)| r.store == Some(store) && r.measure == m && Some(**c) != but).map(|(_, r)| r.room).sum()
    }

    pub fn release(&mut self, ids: &[u64]) {
        self.0.retain(|c, _| ids.binary_search(c).is_err());
    }
}

/// Store `store`'s free room in `m` for colonist `by`: its capacity in it less what it holds in
/// it and what others reserved inbound in it (FOOD-STAPLE: each stock's own unit, never item
/// units).
/// CISTERN-2: no store takes water ([`crate::Store::capacity_of`]): water goes into a cistern.
pub fn store_room(state: &ColonyState, store: u64, by: Option<u64>, m: crate::stock::Measure) -> f64 {
    let Some(s) = state.stores.get(store) else { return 0.0 };
    s.capacity_of(m) - s.held(m) - state.reservations.inbound(store, by, m)
}

/// **The stores a haul of `items` in `m` may go to** for colonist `by`: those with room for it
/// (CISTERN-2: none for water).
pub(crate) fn haul_stores(state: &ColonyState, by: Option<u64>, m: crate::stock::Measure, items: f64) -> Vec<(u64, [f64; 3])> {
    let room = |s: &&crate::Store| store_room(state, s.id, by, m) + 1e-12 >= items;
    state.stores.0.iter().filter(room).map(|s| (s.id, s.at)).collect()
}

/// A candidate's job and goal.
struct Candidate {
    /// Its tie-break id (designation or item).
    id: u64,
    job: Job,
    goal: Goal,
    reservation: Reservation,
    claim: Target,
    /// LANDING-PROVISIONS: food work (a hunt, a butcher, a fruit gather, a haul of food): the
    /// way a hungry colonist with no food store in reach eats ([`feeds`]).
    feeds: bool,
}

/// What the pass did (the boundary's record).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Assigned {
    pub jobs: u32,
    pub idle: u32,
    pub searched: u32,
    /// BEACONS: a free colonist (idle, awake, not fleeing, its needs met) searched for work.
    pub free: bool,
    /// BEACONS: the orders a searcher (a hungry one too) weighed and refused, or found closed to
    /// it, this pass; rising id.
    pub declined: Vec<u64>,
}

/// **The assignment pass** (module note): `seats` (id order) whose job is idle and who may work
/// (standing, not fleeing, not asleep) consider reachable candidates nearest first and take
/// the first offer they accept; their new
/// job is written into `seats` (the boundary writes it to the component). The claims and
/// reservations go into `state` as it goes.
pub(crate) fn run(f: &Ctx<'_>, state: &mut ColonyState, routes: &mut RouteCache, seats: &mut [Seat]) -> Assigned {
    let mut why = PassReasons::default();
    // STATIONS-A: the stations' needs, holders and open posts first, so a post goes to the
    // best-suited free colonist before any of them takes other work.
    crate::stations::upkeep(f, state, seats);
    // HUNT-PARTY: the mustering parties kept, filled from the free colonists, or set off.
    crate::stations::muster(f, state, seats);
    let mut out = pass(f, state, routes, seats, &mut why);
    out.free = why.searched;
    out.declined = why.refused.iter().chain(why.each.keys()).copied().collect();
    out.declined.sort_unstable();
    out.declined.dedup();
    why.write(f, state, seats);
    out
}

/// BRUSH-REASON: what this pass learned about each offered order it did not hand out, read from
/// the pass's own view and written once, after it ([`PassReasons::write`]): the order's
/// **current** reason (`Designation::blocked`), not the cumulative `reasons` counts.
#[derive(Default)]
struct PassReasons {
    /// A colonist searched for work (an idle one, free, its route ready, its needs met).
    searched: bool,
    /// A searching colonist found no route graph ready.
    route_not_ready: bool,
    /// Idle seats left to their body's needs this pass (index into the seats).
    tending: rustc_hash::FxHashSet<usize>,
    /// Orders some searcher could have worked but took another (nobody left free for them).
    passed: rustc_hash::FxHashSet<u64>,
    /// Orders some searcher weighed and declined (`refused`, its own state, never `blocked`).
    refused: rustc_hash::FxHashSet<u64>,
    /// The first specific reason a searcher found an order closed to it.
    each: rustc_hash::FxHashMap<u64, Blocked>,
}

impl PassReasons {
    fn found(&mut self, id: u64, why: Blocked) {
        self.each.entry(id).or_insert(why);
    }

    /// The single write point: each open, delivered order gets this pass's reason. Not
    /// delivered wins (an undelivered order is left as it is); a refusal clears it; the
    /// watchdog's `NoProgress` and a dig's loose-spoil `NoStoreRoom` keep their owners' rules;
    /// an order no searcher learned anything about reads no colonist free.
    fn write(self, f: &Ctx<'_>, state: &mut ColonyState, seats: &[Seat]) {
        let resting = |(k, s): (usize, &Seat)| {
            s.fleeing || s.body.state == cubarium_voxel_fauna::State::Asleep || s.job.kind == JobKind::Sleep || self.tending.contains(&k)
        };
        let global = if self.searched {
            None
        } else if !seats.is_empty() && seats.iter().enumerate().all(resting) {
            Some(Blocked::AllResting)
        } else if self.route_not_ready {
            Some(Blocked::RouteNotReady)
        } else {
            Some(Blocked::NoColonistFree)
        };
        let (voxel_m, tick) = (f.voxel_m, f.tick);
        let loose = |state: &ColonyState, kind: &DesignationKind| matches!(kind, DesignationKind::Dig { cells } if crate::jobs::dig::loose_cells(state, cells, voxel_m) > 0);
        for i in 0..state.designations.list.len() {
            let d = &state.designations.list[i];
            if !d.offered(tick) || d.blocked == Some(Blocked::NoProgress) || matches!(d.kind, DesignationKind::Dump { .. }) || loose(state, &d.kind) {
                continue;
            }
            let id = d.id;
            let now = if self.refused.contains(&id) {
                None
            } else if let Some(why) = self.each.get(&id) {
                Some(*why)
            } else if self.passed.contains(&id) {
                Some(Blocked::NoColonistFree)
            } else {
                // Searched by nobody who could reach it: no free colonist has it, whatever
                // stopped it before (a cause that went must not linger).
                global.or(Some(Blocked::NoColonistFree))
            };
            state.designations.list[i].blocked = now;
        }
    }
}

fn pass(f: &Ctx<'_>, state: &mut ColonyState, routes: &mut RouteCache, seats: &mut [Seat], why: &mut PassReasons) -> Assigned {
    crate::jobs::dig::refresh_loose(f, state);
    // Validate before the idle/route gates: missing targets cannot supply an assignment goal.
    for designation in &mut state.designations.list {
        if designation.status != Status::Open {
            continue;
        }
        let gone = match designation.kind {
            DesignationKind::Hunt { animal } => f.view.bodies().binary_search_by_key(&animal, |a| a.id).is_err(),
            DesignationKind::Fell { stand, site } => !crate::jobs::fell::target(f.flora, stand, site),
            DesignationKind::Butcher { remains, .. } => !f.view.remains_of(remains).is_some_and(|r| r.held.organic > crate::jobs::butcher::SPENT),
            _ => false,
        };
        if gone {
            designation.target_gone();
        }
    }
    let mut out = Assigned::default();
    // TRAVEL-ARRIVE: a shun lasts until its tick.
    state.shunned.retain(|_, until| *until > f.tick);
    state.haul_blocked.retain(|id, why| {
        if *why == Blocked::NoProgress {
            state.shunned.keys().any(|(_, target)| *target == Target::Item(*id))
        } else {
            state.items.get(*id).is_some()
        }
    });
    routes.retain_hauls(&state.items);
    let idle: Vec<usize> = (0..seats.len()).filter(|&k| seats[k].job.kind == JobKind::Idle).collect();
    if idle.is_empty() {
        return out;
    }
    let any_work = idle.iter().any(|&k| seats[k].carry.load.is_some() || crate::jobs::relieve::due(&seats[k].urge)) || !state.items.0.is_empty() || state.designations.list.iter().any(|d| d.offered(f.tick)) || crate::jobs::eat::needs_work(state) || state.stations.any_work() || crate::jobs::craft::ordered(state)
        // CISTERN: a built cistern with room wants water fetched.
        || (JobKind::Fetch.ready() && crate::jobs::fetch::wanted(&f.world, f.knobs, state))
        // CISTERN-2: an idle colonist thirsty enough to drink.
        || idle.iter().any(|&k| crate::jobs::drink::thirsty(f, &seats[k].body))
        // DIG-SHELTER: an idle body in an unfinished building's wall line steps off even when
        // nothing else is open (the crews' ops wait on it until it does).
        || {
            let frozen = crate::boundary::Frozen { cx: f, state, routes };
            idle.iter().any(|&k| crate::jobs::build::blocking_any(&frozen, &seats[k].body))
        };
    if !any_work {
        out.idle = idle.len() as u32;
        return out;
    }
    let (w, d) = (f.world.config.width, f.world.config.depth);
    // What another colonist's job already names (a dev op's job claims at its first plan, so
    // its target is not yet in the claims): never handed to an idle one.
    let busy: std::collections::BTreeSet<Target> = seats
        .iter()
        .filter(|s| s.job.kind != JobKind::Idle)
        .flat_map(|s| s.job.target.into_iter().chain(s.job.designation.map(Target::Designation)))
        .collect();
    for k in idle {
        let seat = &seats[k];
        if seat.fleeing || seat.body.state == cubarium_voxel_fauna::State::Asleep {
            out.idle += 1;
            continue;
        }
        let Some(founder) = seat.body.founder else { continue };
        let Some(epoch) = routes.epoch(founder).cloned() else {
            why.route_not_ready = true;
            note(state, Blocked::RouteNotReady, f.tick);
            out.idle += 1;
            continue;
        };
        // Hands already holding stock go home before needs or fresh work. This also
        // recovers a load whose previous job was dropped or lost its resume claim.
        // LATRINE: an urgent need to go comes first (the load goes along, and home after).
        if let Some(load) = seat.carry.load.as_ref().filter(|_| !crate::jobs::relieve::urgent(f, &seat.urge, &seat.body)) {
            // CISTERN-2: water goes to a cistern with room, or is poured out (no store takes it).
            if load.stock.key() == crate::stock::LotKey::Water {
                let (m3, at) = (load.stock.m3(), [seat.body.pose.x, seat.body.pose.y_m, seat.body.pose.z]);
                let generation = seat.job.generation.wrapping_add(1);
                let job = crate::jobs::fetch::home(f, state, seat.id, at, m3);
                seats[k].job = Job { generation, since: f.tick, ..job };
                out.jobs += 1;
                continue;
            }
            let (items, measure) = (load.stock.qty(), load.stock.measure());
            let stores = haul_stores(state, Some(seat.id), measure, items);
            let dest = if state.shunned.contains_key(&(seat.id, Target::Item(load.id))) {
                // Reuse haul's destinationless SetDown transaction: the parcel keeps its id
                // and remains shunned after it becomes a loose haul item again.
                Err(Blocked::NoProgress)
            } else if load.stock.item() == crate::stock::Item::Spoil {
                let frozen = crate::boundary::Frozen { cx: f, state, routes };
                crate::jobs::dig::dump_cell(&frozen, &seat.body).map(|(c, _)| Dest::Dump(c)).ok_or(Blocked::NoStoreRoom)
            } else { crate::route::node_of(&epoch.graph, &f.world, f.config, &seat.body)
                .ok_or(Blocked::Unreachable)
                .and_then(|from| routes.haul_store(founder, load.id, epoch.graph.faces[from], stores,
                    f.knobs.reach_m, f.wrap, f.knobs.route_fields_max as usize)).map(Dest::Store) };
            crate::release(state, seat.id);
            let mut job = Job {
                kind: JobKind::Haul, phase: Phase::Deliver,
                generation: seat.job.generation.wrapping_add(1), since: f.tick,
                ..Job::default()
            };
            match dest {
                Ok(dest) => {
                    job.dest = Some(dest);
                    job.target = Some(Target::Item(load.id));
                    if let Dest::Store(store) = dest {
                        state.reservations.0.insert(seat.id, Reservation {
                            qty: load.stock.qty(), store: Some(store), room: items, measure, cistern: None,
                        });
                    }
                }
                Err(why) => {
                    // A destinationless delivery uses haul's transactional SetDown.
                    job.blocked = Some(why);
                    job.blocked_since = Some(f.tick);
                }
            }
            seats[k].job = job;
            out.jobs += 1;
            continue;
        }
        let Some(from) = crate::route::node_of(&epoch.graph, &f.world, f.config, &seat.body) else {
            note(state, Blocked::Unreachable, f.tick);
            out.idle += 1;
            continue;
        };
        out.searched += 1;
        let field = routes.search_field(founder, from, f.knobs.work_search_steps, f.knobs.route_fields_max as usize).expect("prepared assignment epoch");
        // DIG-SHELTER: one standing in an unfinished building's unbuilt wall or roof cell steps
        // off it first (its flush would wait on the body, and an idle body never moves).
        let off = {
            let frozen = crate::boundary::Frozen { cx: f, state, routes };
            crate::jobs::build::step_off(&frozen, &seat.body, &epoch.graph, &field)
        };
        if let Some((x, z)) = off {
            let generation = seats[k].job.generation.wrapping_add(1);
            seats[k].job = Job { generation, since: f.tick, ..Job::walk_to(x, z) };
            out.jobs += 1;
            continue;
        }
        // LATRINE: a need to go that is due first (a latrine, away from camp, or where it
        // stands): a short errand between jobs.
        if let Some(job) = crate::jobs::relieve::need(f, state, routes, founder, &epoch.graph, &field, seats, k) {
            why.tending.insert(k);
            let generation = seats[k].job.generation.wrapping_add(1);
            seats[k].job = Job { generation, since: f.tick, ..job };
            out.jobs += 1;
            continue;
        }
        // CISTERN-2: thirst before hunger: a thirsty colonist drinks at the nearest reachable
        // water (a lake, a stream, a cistern); with none in reach it goes on as it would.
        if let Some(job) = crate::jobs::drink::need(f, state, routes, founder, &epoch.graph, &field, &seats[k]) {
            why.tending.insert(k);
            let generation = seats[k].job.generation.wrapping_add(1);
            seats[k].job = Job { generation, since: f.tick, ..job };
            out.jobs += 1;
            continue;
        }
        // J-GATHER: the body's needs first (eat from a store, sleep in a shelter, or stay idle
        // so its own rules feed or rest it).
        // LANDING-PROVISIONS (the trap fix): hungry with no food store in reach, it does not
        // idle: food work is its way of eating (a hunt, a butcher, a fruit gather, a haul of
        // food: the food reaches a store, and the need pass then sends it there to eat). Other
        // work stays closed while the need holds; danger still weighs the food offers.
        let food_only = match crate::jobs::eat::need(f, state, routes, founder, &epoch.graph, &field, &seats[k]) {
            crate::jobs::eat::Need::Job(job) => {
                why.tending.insert(k);
                let generation = seats[k].job.generation.wrapping_add(1);
                seats[k].job = Job { generation, since: f.tick, ..job };
                out.jobs += 1;
                continue;
            }
            crate::jobs::eat::Need::Body => true,
            crate::jobs::eat::Need::Free => false,
        };
        // STATIONS-A: a kit in hands with no post goes back to its rack first; a post's holder
        // works its trade's chain (butcher orders, meat hauls, painted hunts) before the post.
        let post = state.stations.holding(seat.id);
        if post.is_none()
            && let Some((station, p)) = state.stations.kit_of(seat.id)
        {
            let generation = seats[k].job.generation.wrapping_add(1);
            seats[k].job = Job { generation, since: f.tick, ..crate::stations::kit_job(station, p, false) };
            out.jobs += 1;
            continue;
        }
        if !food_only {
            why.searched = true;
        }
        let mut cands = candidates(f, state, routes, &field, seat, w, d, why, food_only);
        if post.is_some() {
            cands.retain(|c| crate::stations::chain(state, &c.job));
        }
        let failures: std::collections::BTreeSet<_> = state.haul_blocked.values().copied().collect();
        for why in failures { note(state, why, f.tick); }
        // BRUSH-REASON: an order another colonist's job names is not free for this one.
        for c in cands.iter().filter(|c| busy.contains(&c.claim)) {
            if let Some(dg) = c.job.designation { why.found(dg, Blocked::ClaimedByAnother); }
        }
        cands.retain(|c| !busy.contains(&c.claim) && !state.shunned.contains_key(&(seat.id, c.claim)));
        cands.sort_by_key(|c| c.id);
        let mut ranked: Vec<(u32, u64, usize)> = Vec::new();
        let mut unreachable = 0;
        for (ci, c) in cands.iter().enumerate() {
            let Some(site) = routes.resolve(founder, &c.goal, f.wrap) else {
                unreachable += 1;
                if let Some(dg) = c.job.designation { why.found(dg, Blocked::Unreachable); }
                continue;
            };
            let Some(node) = epoch.graph.face(site) else { continue };
            let Some(&steps) = field.get(&node) else {
                unreachable += 1;
                if let Some(dg) = c.job.designation { why.found(dg, Blocked::Unreachable); }
                continue;
            };
            ranked.push((steps, c.id, ci));
        }
        ranked.sort_unstable();
        if ranked.is_empty() && unreachable > 0 {
            note(state, Blocked::Unreachable, f.tick);
        }
        // ORDERS-SIM-A: nearest first, each order weighed as an offer (`crate::offer`); a refusal
        // is recorded and the next nearest weighed. Implicit hauls are not offers.
        let orders = f.knobs.orders;
        let mut weigher: Option<crate::offer::Weigher> = None;
        let mut chosen = None;
        for &(_, _, ci) in &ranked {
            let c = &cands[ci];
            let Some(dg) = c.job.designation else {
                chosen = Some(ci);
                break;
            };
            let w = weigher.get_or_insert_with(|| crate::offer::Weigher::of(f, &seats[k]));
            let Some((dots, hunt)) = state.designations.get(dg).map(|d| (d.priority, crate::offer::quarry(f, state, &seats[k], &d.kind, w, c.goal.at))) else { continue };
            let mut burdens = w.at(c.goal.at, orders.danger_radius_m, f.wrap, hunt.as_ref());
            // LANDING-PROVISIONS: hunger refuses other work, never food work (it is how the
            // hungry eat); danger and tiredness weigh as ever.
            if c.feeds {
                burdens.hunger = 0.0;
            }
            match crate::offer::weigh(&orders, f.config, &seats[k].body, dots, burdens) {
                None => {
                    chosen = Some(ci);
                    break;
                }
                Some(no) => {
                    why.refused.insert(dg);
                    if let Some(d) = state.designations.get_mut(dg) {
                        d.refuse(seats[k].id, no, f.tick);
                    }
                }
            }
        }
        let Some(ci) = chosen else {
            // STATIONS-A: nothing on the chain: the post's own work (the kit, then a quarry).
            if let Some((station, p)) = post
                && let Some(job) = crate::stations::work(f, state, routes, &epoch.graph, &field, &seats[k], station, p, seats)
            {
                let generation = seats[k].job.generation.wrapping_add(1);
                seats[k].job = Job { generation, since: f.tick, ..job };
                out.jobs += 1;
                continue;
            }
            if food_only {
                // No food work it takes: its body's own rules see to it, as before.
                why.tending.insert(k);
            }
            out.idle += 1;
            continue;
        };
        // BRUSH-REASON: the reachable orders it passed over for this one have nobody free now.
        for &(_, _, cj) in &ranked {
            if cj != ci && let Some(dg) = cands[cj].job.designation { why.passed.insert(dg); }
        }
        let seat = &seats[k];
        let c = cands.swap_remove(ci);
        let by = seat.id;
        if !state.claims.take(c.claim, by) {
            out.idle += 1;
            continue;
        }
        if let Some(dg) = c.job.designation
            && let Some(des) = state.designations.get_mut(dg)
        {
            des.status = Status::Claimed(by);
            // ORDERS-SIM-A: taken (again): its refusal by this colonist and any interruption end.
            des.taken(by);
            // Taken again: the watchdog's mark is over (other reasons are their owners'), and
            // so is this pass's (BRUSH-REASON: taken, nothing blocks it).
            if des.blocked == Some(Blocked::NoProgress) || des.blocked.is_some_and(assignment_reason) {
                des.blocked = None;
            }
        }
        if c.reservation != Reservation::default() {
            state.reservations.0.insert(by, c.reservation);
        }
        let generation = seats[k].job.generation.wrapping_add(1);
        seats[k].job = Job { generation, since: f.tick, ..c.job };
        out.jobs += 1;
    }
    out
}

/// One count of `why` on every open designation (the most common shows after
/// `blocked_after_s`).
fn note(state: &mut ColonyState, why: Blocked, tick: u64) {
    let ix = Blocked::ALL.iter().position(|b| *b == why).unwrap_or(0);
    // ORDERS-SIM-A: an order not yet delivered is not blocked; it is not delivered.
    for d in state.designations.list.iter_mut().filter(|d| d.offered(tick)) {
        d.reasons[ix] = d.reasons[ix].saturating_add(1);
    }
}

/// The work seat `seat` could take now: hauls of unclaimed loose items to a store with room,
/// and the open designations near it whose kind is ready.
/// BRUSH-REASON: the reasons the assignment pass sets on an order nobody took (cleared when taken).
fn assignment_reason(why: Blocked) -> bool {
    matches!(
        why,
        Blocked::NoColonistFree | Blocked::AllResting | Blocked::RouteNotReady | Blocked::NoStoreRoom | Blocked::NoReachableStore | Blocked::Unreachable | Blocked::ClaimedByAnother | Blocked::WaitingToCommit
    )
}

#[allow(clippy::too_many_arguments)]
fn candidates(f: &Ctx<'_>, state: &mut ColonyState, routes: &mut RouteCache, field: &rustc_hash::FxHashMap<usize, u32>, seat: &Seat, w: u32, d: u32, why: &mut PassReasons, food_only: bool) -> Vec<Candidate> {
    let mut out = Vec::new();
    let reach = f.knobs.reach_m;
    if JobKind::Haul.ready() && seat.carry.load.is_none() {
        for item in &state.items.0 {
            if state.claims.holder(crate::assign::Target::Item(item.stock.id)).is_some() {
                continue;
            }
            let food = edible_item(item.stock.stock.item());
            if food_only && !food {
                continue;
            }
            let (items, measure) = (item.stock.stock.qty(), item.stock.stock.measure());
            let Some(founder) = seat.body.founder else {
                continue;
            };
            let goal = Goal { key: GoalKey::Item(item.stock.id), at: item.at, reach_m: reach };
            let dest = match routes.resolve(founder, &goal, f.wrap) {
                None => Err(Blocked::OutOfReach),
                Some(source) if routes.epoch(founder).and_then(|e| e.graph.face(source)).is_none_or(|node| !field.contains_key(&node)) => Err(Blocked::Unreachable),
                Some(source) if item.stock.stock.item() == crate::stock::Item::Spoil => {
                    let frozen = crate::boundary::Frozen { cx: f, state, routes };
                    crate::jobs::dig::dump_from(&frozen, &seat.body, source)
                        .map(|(c, _)| Dest::Dump(c)).ok_or(Blocked::NoStoreRoom)
                }
                Some(source) => {
                    let stores = haul_stores(state, Some(seat.id), measure, items);
                    routes.haul_store(founder, item.stock.id, source, stores, reach, f.wrap, f.knobs.route_fields_max as usize).map(Dest::Store)
                }
            };
            let shunned = state.shunned.keys().any(|(_, target)| *target == Target::Item(item.stock.id));
            let dest = match dest {
                Ok(dest) => {
                    if !shunned { state.haul_blocked.remove(&item.stock.id); }
                    dest
                }
                Err(why) => {
                    if !shunned { state.haul_blocked.insert(item.stock.id, why); }
                    continue;
                }
            };
            let reservation = match dest {
                // FOOD-STAPLE-3: a wood haul reserves room for the stump lots it will carry
                // (`crate::haul_bundle`), as much of them as the store holds room for; the
                // pick-up takes whole lots up to the reserved room.
                Dest::Store(s) => {
                    let room = crate::haul_bundle(state, item, f.knobs.carry_load(seat.body.body)).min(store_room(state, s, Some(seat.id), measure)).max(items);
                    Reservation { qty: room, store: Some(s), room, measure, cistern: None }
                }
                _ => Reservation::default(),
            };
            out.push(Candidate {
                id: item.stock.id,
                job: Job::haul(item.stock.id, dest),
                goal: Goal { key: GoalKey::Item(item.stock.id), at: item.at, reach_m: reach },
                reservation,
                claim: Target::Item(item.stock.id),
                feeds: food,
            });
        }
    }
    let mut dry = Vec::new();
    let crafts = crate::jobs::craft::candidates(f, state, routes, field, seat, food_only, &mut dry);
    for (b, none) in dry {
        if none {
            state.craft_dry.insert(b);
        } else {
            state.craft_dry.remove(&b);
        }
    }
    for (job, goal, feeds) in crafts {
        let claim = job.target.expect("a craft candidate has a station or store");
        if state.claims.holder(claim).is_none() {
            let id = match claim { Target::Workshop(id) | Target::ArmAtStore(id) => id, _ => unreachable!() };
            out.push(Candidate { id, job, goal, claim, feeds, reservation: Reservation::default() });
        }
    }
    // CISTERN: water fetched to a cistern with room, offered like a haul (no order), ranked with
    // the rest by route steps to the water's edge. Not food work.
    if JobKind::Fetch.ready() && !food_only
        && let Some((job, goal, reservation, claim)) = crate::jobs::fetch::candidate(f, state, routes, field, seat)
    {
        let id = job.dest.and_then(|d| match d { Dest::Cistern(b) => Some(b), _ => None }).unwrap_or(u64::MAX);
        out.push(Candidate { id, job, goal, reservation, claim, feeds: false });
    }
    let cx = (seat.body.pose.x / f.voxel_m).floor().rem_euclid(f64::from(w)) as u32;
    let wrap = f.world.config.wrap();
    let cz = (seat.body.pose.z / f.voxel_m).floor();
    let cz = if wrap.wrap_z { cz.rem_euclid(f64::from(d)) as u32 % d.max(1) } else { cz.clamp(0.0, f64::from(d.saturating_sub(1))) as u32 };
    let near = state.designations.open_near(wrap, cx, cz, f.knobs.work_search_steps);
    let mut no_stand = false;
    let mut no_store: Vec<u64> = Vec::new();
    for id in near {
        let Some(des) = state.designations.get(id) else { continue };
        let kind = job_kind(&des.kind);
        // Dump designations are destinations for dig/haul, never empty-handed work.
        if matches!(des.kind, DesignationKind::Dump { .. }) { continue; }
        let food = feeds(f, state, routes, &des.kind, seat);
        if food_only && !food { continue; }
        if let DesignationKind::Dig { cells } = &des.kind {
            let frozen = crate::boundary::Frozen { cx: f, state, routes };
            if crate::jobs::dig::backlog_full(&frozen, cells) {
                why.found(id, Blocked::WaitingToCommit);
                continue;
            }
            if crate::jobs::dig::loose_cells(state, cells, f.voxel_m) > 0 && crate::jobs::dig::next_cell(&frozen, &seat.body, cells).is_none() { continue; }
        }
        // ORDERS-SIM-A: an order is offered only once its drone has delivered it.
        if !des.delivery.delivered(f.tick) || !kind.ready() || state.claims.holder(Target::Designation(id)).is_some() || !crate::jobs::gather::open(f, state, routes, &des.kind, seat) {
            continue;
        }
        // PLAN-LAYER: a plan piece's Build order is taken only while it has a fill to work
        // with stock to hand (`jobs::build::plan_gate`); else it waits, saying why.
        if let DesignationKind::Build { blueprint } = des.kind
            && let Some(b) = state.buildings.get(blueprint)
        {
            let frozen = crate::boundary::Frozen { cx: f, state, routes };
            if let Some(why_not) = crate::jobs::build::plan_gate(&frozen, seat.carry.load.as_ref().map(|h| h.stock.key()), &seat.body, b) {
                why.found(id, why_not);
                continue;
            }
        }
        // A dig is worked from its next cell's standing face in the colonist's own walking
        // component (`jobs::dig::next_cell`), not from its first cell's approach face: the
        // reach this pass tests is the one the job will travel.
        let goal = if let DesignationKind::Dig { cells } = &des.kind {
            let frozen = crate::boundary::Frozen { cx: f, state, routes };
            let Some((_, stand)) = crate::jobs::dig::next_cell(&frozen, &seat.body, cells) else {
                no_stand = true;
                why.found(id, Blocked::Unreachable);
                continue;
            };
            crate::jobs::dig::stand_goal(stand, f.voxel_m, f.knobs.reach_m)
        } else {
            let Some(goal) = designation_goal(f, state, &des.kind) else { continue };
            goal
        };
        let frozen = Frozen { cx: f, state, routes };
        if let Err(no) = output_gate(&frozen, &des.kind, seat, &goal) {
            no_store.push(id);
            why.found(id, no);
            continue;
        }
        out.push(Candidate {
            id,
            job: Job { kind, phase: Phase::Travel, designation: Some(id), ..Job::default() },
            goal,
            reservation: Reservation::default(),
            claim: Target::Designation(id),
            feeds: food,
        });
    }
    if no_stand {
        note(state, Blocked::Unreachable, f.tick);
    }
    // The designations with no reachable store stay open, each counted under NoReachableStore.
    let ix = Blocked::ALL.iter().position(|b| *b == Blocked::NoReachableStore).unwrap_or(0);
    for id in no_store {
        if let Some(d) = state.designations.get_mut(id) {
            d.reasons[ix] = d.reasons[ix].saturating_add(1);
        }
    }
    let _ = Founder::Colonist;
    out
}

/// The existing output/store gate of assignment (and of `jobs::fell::available`; the brush no longer reads it, BRUSH-TARGET).
/// A missing route epoch or approach remains the assignment reach test's responsibility.
pub(crate) fn output_open(
    f: &Frozen<'_>,
    kind: &DesignationKind,
    seat: &Seat,
    goal: &Goal,
) -> bool {
    output_gate(f, kind, seat, goal).is_ok()
}

/// [`output_open`] with its reason (BRUSH-REASON): `NoStoreRoom` when no store holds room for
/// one load, `NoReachableStore` when one does but not on the job's walking component.
fn output_gate(
    f: &Frozen<'_>,
    kind: &DesignationKind,
    seat: &Seat,
    goal: &Goal,
) -> Result<(), Blocked> {
    // COLONY-REACH-GATES: a butcher or fell job is taken only when a store with room for one
    // load of its output lies on the job site's walking component (the site's approach face's);
    // otherwise the cuts would be set down loose and the job taken again. A site with no
    // approach face is left to the reach test below. REACH-GATES-2: a hunt, whose kill site
    // isn't known yet, needs such a store (one meat load) on the hunter's own component.
    // FOOD-STAPLE-2: a meat load is the colonist's carried load (`carry_load`, a share of its
    // body); FOOD-STAPLE-3: so is a wood haul's (lots from the stump, at least one `wood_load`).
    let output = match *kind {
        DesignationKind::Butcher { .. } | DesignationKind::Hunt { .. } => {
            Some(f.knobs.carry_load(seat.body.body))
        }
        // FOOD-STAPLE-3: a haul from the stump carries lots up to a body share (at least one
        // whole lot), never more than the wood felling will yield.
        DesignationKind::Fell { stand, site } => {
            let wood = f
                .flora
                .view()
                .stands_on(site)
                .iter()
                .find(|s| s.id == stand)
                .map_or(f64::INFINITY, |s| s.wood * f.flora.config().fell_wood_fraction);
            Some(
                f.knobs
                    .carry_load(seat.body.body)
                    .max(f.knobs.wood_meat.wood_load)
                    .min(wood),
            )
        }
        _ => None,
    };
    if let Some(load) = output
        && let Some(founder) = seat.body.founder
        && let Some(epoch) = f.routes.epoch(founder)
    {
        let comp = if matches!(kind, DesignationKind::Hunt { .. }) {
            crate::jobs::butcher::component_of_body(f, &seat.body).map(|(_, c)| c)
        } else {
            crate::route::approach(&epoch.graph, goal, f.wrap)
                .and_then(|s| epoch.graph.component_of(s))
        };
        if let Some(comp) = comp {
            // FOOD-STAPLE: meat and wood loads are organic units, a store's organic room too.
            let items = load;
            let from = if matches!(kind, DesignationKind::Hunt { .. }) {
                [seat.body.pose.x, seat.body.pose.y_m, seat.body.pose.z]
            } else {
                goal.at
            };
            if crate::jobs::butcher::store_on(
                f,
                founder,
                comp,
                from,
                items,
                crate::stock::Measure::Organic,
                seat.id,
            )
            .is_none()
            {
                let room = f.state.stores.0.iter().any(|s| {
                    store_room(f.state, s.id, Some(seat.id), crate::stock::Measure::Organic) + 1e-12 >= items
                });
                return Err(if room { Blocked::NoReachableStore } else { Blocked::NoStoreRoom });
            }
        }
    }
    Ok(())
}

/// Whether an item of `item` is food a gut takes (fruit, meat, a meal).
fn edible_item(item: crate::stock::Item) -> bool {
    use crate::stock::Item;
    matches!(item, Item::Fruit | Item::Meat | Item::Meal)
}

/// **LANDING-PROVISIONS: whether an order of `kind` is food work** for `seat`: a hunt or a
/// butcher (meat), or a gather whose trip for it is fruit (`jobs::gather::fruit_trip`; dead wood
/// is not food).
pub(crate) fn feeds(f: &Ctx<'_>, state: &ColonyState, routes: &RouteCache, kind: &DesignationKind, seat: &Seat) -> bool {
    match kind {
        DesignationKind::Hunt { .. } | DesignationKind::Butcher { .. } => true,
        DesignationKind::Gather { .. } => crate::jobs::gather::fruit_trip(f, state, routes, kind, seat),
        _ => false,
    }
}

/// The job kind that works a designation of `kind`.
pub fn job_kind(kind: &DesignationKind) -> JobKind {
    match kind {
        DesignationKind::Fell { .. } => JobKind::Fell,
        DesignationKind::Gather { .. } => JobKind::Gather,
        DesignationKind::Hunt { .. } => JobKind::Hunt,
        DesignationKind::Butcher { .. } => JobKind::Butcher,
        DesignationKind::Dig { .. } | DesignationKind::Dump { .. } => JobKind::Dig,
        DesignationKind::Build { .. } => JobKind::Build,
        DesignationKind::Haul { .. } => JobKind::Haul,
    }
}

/// Where a designation is worked from: its first site or cell (a job slice may refine its own).
pub(crate) fn designation_goal(f: &Ctx<'_>, state: &ColonyState, kind: &DesignationKind) -> Option<Goal> {
    let v = f.voxel_m;
    let reach = f.knobs.reach_m;
    let cell_goal = |c: Cell| Goal {
        key: GoalKey::Cell(c),
        at: [(f64::from(c[0]) + 0.5) * v, f64::from(c[1]) * v, (f64::from(c[2]) + 0.5) * v],
        reach_m: reach,
    };
    match kind {
        DesignationKind::Butcher { remains, site } => {
            // REMAINS: where the body lies now (a Veilhound may have dragged it).
            let site = crate::jobs::butcher::lies_at(f, *remains).unwrap_or(*site);
            Some(Goal { key: GoalKey::Site(site), at: crate::jobs::butcher::site_at(site, v), reach_m: reach })
        }
        DesignationKind::Fell { site, .. } => Some(Goal {
            key: GoalKey::Site(*site),
            at: [(f64::from(site.x) + 0.5) * v, (f64::from(site.y) + 1.0) * v, (f64::from(site.z) + 0.5) * v],
            reach_m: reach,
        }),
        DesignationKind::Gather { sites } => sites.first().map(|site| Goal {
            key: GoalKey::Site(*site),
            at: [(f64::from(site.x) + 0.5) * v, (f64::from(site.y) + 1.0) * v, (f64::from(site.z) + 0.5) * v],
            reach_m: reach,
        }),
        DesignationKind::Dig { cells } | DesignationKind::Dump { cells } => cells.first().map(|&c| cell_goal(c)),
        // CISTERN-3: a builder is sent to where the building is worked from (`blueprints::site_at`):
        // a cistern's anchor is its footprint's corner, which its own corner wall covers.
        DesignationKind::Build { blueprint } => state.buildings.get(*blueprint).map(|b| Goal { key: GoalKey::Building(b.id), at: crate::blueprints::site_at(f.config, b, v), reach_m: reach }),
        DesignationKind::Hunt { animal } => f.view.body(*animal).map(|a| Goal { key: GoalKey::Animal(*animal), at: [a.pose.x, a.pose.y_m, a.pose.z], reach_m: reach }),
        DesignationKind::Haul { .. } => None,
    }
}
