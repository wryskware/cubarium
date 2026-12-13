//! **The colony boundary** (COLONY-BRIDGE; colony P1 §2.1.1): every colony job, at the one point
//! of every driver — after the animals' reads and before their act, on every schedule and thread
//! count.
//!
//! It keeps its rule — **plan, then one apply** — and gains three steps in front:
//! 1. **needs**: each colonist's [`Needs`] read from its body;
//! 2. **route preparation**: each colonist lineage's walking graph prepared once, against the
//!    world the animals read this tick, as an immutable epoch (`crate::route`);
//! 3. **the serial assignment pass** (`crate::assign`): idle colonists in id order take the
//!    nearest reachable work, reserving as they go (after the beacons' step, `crate::beacons`,
//!    which opens a beacon's next targets);
//! 4. **the plans**: each colonist plans from the frozen view (the bodies as the act will start
//!    from them, the plants as the boundary finds them, the colony's state and the route cache);
//! 5. **one serial apply**, in `(colonist id, sequence)` order, in **one** animal-layer lane: held
//!    actions on the bodies, claims, pick-ups into carries, job updates, and requests, which
//!    become ops (`crate::ops`) committed at the tick's Commit.
//!
//! Nothing depends on the query's order or the thread count: the colonists are sorted by id, the
//! ops numbered in apply order.

use bevy_ecs::prelude::{Entity, With};
use bevy_ecs::system::{Query, ResMut, SystemParam};
use cubarium_voxel::{VoxelView, World};
use cubarium_voxel_fauna::ecs::{AnimalId, ExtView};
use cubarium_voxel_fauna::{Actions, Animal, FaunaConfig, FaunaParam, Founder, SettlementConfig};
use cubarium_voxel_flora::Flora;

use crate::assign::Target;
use crate::designate::{Blocked, Interrupt, Interruption};
use crate::jobs::{self, Job, Yield};
use crate::needs;
use crate::ops::{ColonyRequests, OpId, Request};
use crate::route::{Goal, RouteCache, RouteEpoch, Travel};
use crate::stock::StockId;
use crate::stations::{Practice, Trade};
use crate::{Carry, Colonist, ColonyPass, ColonyState, ColonyTimes, Needs, Urge, Wary};

/// **The colony boundary's reads and writes**: the colonists' colony components and the colony's
/// resources. It holds no animal component and no animal resource (the bodies come through the
/// [`FaunaParam`] it is handed), so a system may take it beside [`FaunaParam`].
#[derive(SystemParam)]
pub struct ColonyParam<'w, 's> {
    colonists: Query<'w, 's, (Entity, &'static AnimalId, &'static mut Job, &'static mut Carry, &'static mut Needs, &'static mut Wary, &'static mut Practice, &'static mut Urge), With<Colonist>>,
    state: ResMut<'w, ColonyState>,
    requests: ResMut<'w, ColonyRequests>,
    routes: ResMut<'w, RouteCache>,
    pass: ResMut<'w, ColonyPass>,
    /// WRAP-APP-3: the stage times (measurement only; absent on a layer installed before them).
    times: Option<ResMut<'w, ColonyTimes>>,
}

/// One colonist's output of its plan, applied in `(colonist id, sequence)` order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Out {
    /// Hold these actions on its body for this tick's act.
    Hold(Actions),
    /// Claim this target; a failed claim drops the rest of its outputs and its job.
    Claim(Target),
    /// Loose item `id` into its carry (it must hold the item's claim and have room).
    PickUp(StockId),
    /// Ask for a write: an op, committed at Commit. Its id is written to the job's `op`.
    Request(Request),
    /// Its op's receipt read (once).
    Consume(OpId),
    /// The job's new state (same kind and generation).
    Job(Job),
    /// Its job is done: idle, its claims and reservations released.
    Done,
    /// Start immediate in-place relief after `Done` released the previous job.
    BeginAccident,
    /// Close a missing target and release the job.
    TargetGone,
    /// Why its job stopped.
    Block(Blocked),
    /// Its job is dropped for this reason (the travel watchdog's `NoProgress`): idle, its claims
    /// and reservations released, its designation open again with the reason shown, its target
    /// shunned by it for `travel_shun_s`.
    Drop(Blocked),
    /// Its body flees: the job yields (§2.5.2).
    Yield,
    /// ORDERS-SIM-A: its job lets its order go for the body's needs (ate, slept): the order is
    /// interrupted. Before the `Done` that ends the job.
    Interrupted(Interrupt),
    /// The flight is over: the job resumes.
    Resume,
    /// FLEE-SITE: the flight is over, and weighed again as an offer its order is refused for
    /// this burden: the order is open again with the refusal kept, the job idle.
    Decline(crate::designate::Refuse),
    /// Ask the act to strike this animal (J-WOOD-MEAT).
    #[allow(dead_code, reason = "the hunt job (J-WOOD-MEAT) is its first maker")]
    Strike(u64),
    /// Cancel its pending op.
    #[allow(dead_code, reason = "the job slices' first maker (a dig abandoned, a build cancelled)")]
    Cancel(OpId),
    /// Its body's sleep cover changes to this (WALL-MATERIALS comfort, [`crate::wear::cover`]).
    Cover(f64),
    /// STATIONS-A: take (`take`) or put back station `station`'s post `post`'s kit.
    Kit { station: u64, post: usize, take: bool },
    /// STATIONS-A: one more of this trade's work done (a kill handed on, a cut taken).
    Practice(Trade),
    /// LATRINE: it went, so (`crate::jobs::relieve`): its urge's last relief.
    Relieved(crate::ReliefKind),
}

/// One colonist as the boundary found it.
#[derive(Clone)]
pub(crate) struct Seat {
    pub id: u64,
    pub entity: Entity,
    pub job: Job,
    pub carry: Carry,
    pub body: Animal,
    pub fleeing: bool,
    /// FLEE-SITE: the places it fled from, as this boundary's step 1 noted them.
    pub wary: Wary,
    /// STATIONS-A: its practice in each trade.
    pub practice: Practice,
    /// LATRINE: its urge to go, as this boundary's step 1 read it.
    pub urge: Urge,
}

/// **What every pass of the boundary reads**: the frozen bodies, the world and plants as the
/// animals read them, the configs and the clock.
pub(crate) struct Ctx<'a> {
    pub view: ExtView<'a>,
    pub world: VoxelView<'a>,
    #[allow(dead_code, reason = "the gather and fell jobs read the stands through it")]
    pub flora: &'a Flora,
    pub config: &'a FaunaConfig,
    pub knobs: &'a SettlementConfig,
    pub tick: u64,
    pub voxel_m: f64,
    pub wrap: cubarium_voxel::WrapM,
    /// Where in the day it is (the animals' horizon clock; noon with the day clock off): what
    /// the sleep job reads (J-GATHER).
    pub horizon: cubarium_voxel_fauna::Horizon,
    /// STATIONS-A: seconds in a world day (the day clock's), what a station's dial counts in.
    pub day_s: f64,
}

/// **What a colonist's plan reads**: the context, the colony's state and the prepared routes.
pub(crate) struct Frozen<'a> {
    pub cx: &'a Ctx<'a>,
    pub state: &'a ColonyState,
    pub routes: &'a RouteCache,
}

impl<'a> std::ops::Deref for Frozen<'a> {
    type Target = Ctx<'a>;
    fn deref(&self) -> &Ctx<'a> {
        self.cx
    }
}

impl Frozen<'_> {
    /// **One tick's travel toward `goal`** (§2.4): arrived within `arrive_m`; else along the
    /// lineage's route field to the goal's approach face ([`cubarium_voxel_fauna::RouteGraph::pursue`]),
    /// straight for the last step (at the approach face, or a body off its graph);
    /// `RouteNotReady` with no epoch, `OutOfReach` with no approach face, `Unreachable` off the
    /// field.
    pub fn travel(&self, body: &Animal, goal: &Goal, arrive_m: f64) -> Travel {
        if crate::route::within(body, goal.at, arrive_m, self.wrap) {
            return Travel::Arrived;
        }
        let straight = || match crate::route::steer(body, (goal.at[0], goal.at[2]), arrive_m, self.wrap) {
            Some(a) => Travel::Go(a),
            None => Travel::Arrived,
        };
        let Some(founder) = body.founder else { return straight() };
        let Some(epoch) = self.routes.epoch(founder) else { return Travel::Blocked(Blocked::RouteNotReady) };
        let site = match self.routes.approach_of(founder, goal.key) {
            None => return straight(),
            Some(None) => return Travel::Blocked(Blocked::OutOfReach),
            Some(Some(site)) => site,
        };
        let Some(field) = self.routes.field(founder, site) else { return straight() };
        let Some(from) = crate::route::node_of(&epoch.graph, &self.world, self.config, body) else { return straight() };
        if !field.contains_key(&from) {
            return Travel::Blocked(Blocked::Unreachable);
        }
        match epoch.graph.pursue(field, from, (body.pose.x, body.pose.z), self.knobs.pursue_steps.max(1)) {
            Some(j) => {
                let c = epoch.graph.centre(j);
                match crate::route::steer(body, c, 0.0, self.wrap) {
                    Some(a) => Travel::Go(a),
                    None => straight(),
                }
            }
            None => straight(),
        }
    }
}

impl Frozen<'_> {
    /// **The travel watchdog** (TRAVEL-ARRIVE) on colonist `me`'s plan `out`, toward `goal`: its
    /// job's new record. While the job travels, the route distance from the node under its body
    /// to the goal's approach face (route steps, its lineage's field) is measured; the record
    /// keeps the shortest, renewed whenever the distance falls by `travel_progress_steps` (an
    /// unmeasured tick — off the graph, no field — makes no progress). Once
    /// `travel_progress_s` passes without that, the plan is replaced by a rest and a
    /// [`Out::Drop`] of `NoProgress`. Phase changes preserve the record for the same target;
    /// actual work or a pickup renews it. Non-travel phases retain it without timing out.
    pub(crate) fn watchdog(&self, me: &Seat, goal: Option<&Goal>, out: &mut Vec<Out>) -> Option<jobs::Watch> {
        let job = &me.job;
        let stopped = out.iter().any(|o| match o {
            Out::Done | Out::TargetGone | Out::Drop(_) => true,
            Out::Job(next) => next.target != job.target || next.dest != job.dest,
            _ => false,
        });
        if stopped { return None; }
        let watch = job.watch.filter(|w| w.target == job.target && w.dest == job.dest);
        let worked = out.iter().any(|o| match o {
            Out::PickUp(_) => true,
            Out::Job(next) => next.progress > job.progress,
            _ => false,
        });
        if worked {
            return watch.map(|w| jobs::Watch { best: None, since: self.tick, ..w });
        }
        let travelling = job.travelling() || out.iter().any(|o| matches!(o, Out::Job(next) if next.travelling()));
        // Let a transaction resolve; requesting it does not itself renew the clock.
        if !travelling || out.iter().any(|o| matches!(o, Out::Block(_) | Out::Yield | Out::Request(_))) {
            return watch;
        }
        let dist = goal.and_then(|goal| me.body.founder.and_then(|founder| {
            let epoch = self.routes.epoch(founder)?;
            let site = self.routes.approach_of(founder, goal.key).flatten()?;
            let field = self.routes.field(founder, site)?;
            let from = crate::route::node_of(&epoch.graph, &self.world, self.config, &me.body)?;
            field.get(&from).copied()
        }));
        let fresh = jobs::Watch { target: job.target, dest: job.dest, best: dist, since: self.tick };
        let w = match watch {
            Some(w) => w,
            None => return Some(fresh),
        };
        let gain = self.knobs.travel_progress_steps.max(1);
        let progressed = match (dist, w.best) {
            (Some(d), Some(best)) => d.saturating_add(gain) <= best,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if progressed {
            return Some(jobs::Watch { best: dist, since: self.tick, ..w });
        }
        if self.tick.saturating_sub(w.since) >= SettlementConfig::ticks(self.knobs.travel_progress_s, cubarium_voxel_fauna::TICK_HZ).max(1) {
            out.clear();
            out.push(Out::Hold(Actions::REST));
            out.push(Out::Drop(Blocked::NoProgress));
            return None;
        }
        Some(w)
    }
}

impl ColonyParam<'_, '_> {
    /// The protected cistern interiors ([`crate::cistern_cells_in`]) for a tick system that
    /// already holds the colony through this parameter.
    pub fn cistern_cells(&self, world: &cubarium_voxel::VoxelView<'_>, config: &cubarium_voxel_fauna::SettlementConfig) -> rustc_hash::FxHashSet<[u32; 3]> {
        crate::cistern_cells_in(&self.state, world, config)
    }

    /// A paused brush read through the same output gate as assignment. Fresh local epochs
    /// avoid depending on the previous boundary, including before the first tick and after
    /// an edit to the terrain. The colony state and bodies stay frozen throughout the read.
    pub(crate) fn fell_available(
        &self,
        fauna: &mut FaunaParam,
        world: &World,
        flora: &Flora,
        stands: &[(u64, cubarium_voxel_flora::Site)],
    ) -> Vec<u64> {
        let config = fauna.core().shared_config();
        let raw: Vec<_> = self
            .colonists
            .iter()
            .map(|(e, id, job, carry, _, wary, practice, urge)| (id.0, e, *job, carry.clone(), wary.clone(), *practice, *urge))
            .collect();
        let seats: Vec<Seat> = {
            let view = fauna.ext_view();
            raw.into_iter()
                .filter_map(|(id, entity, job, carry, wary, practice, urge)| {
                    let body = *view.body(id)?;
                    Some(Seat {
                        id,
                        entity,
                        job,
                        carry,
                        body,
                        fleeing: view.fleeing(id),
                        wary,
                        practice,
                        urge,
                    })
                })
                .collect()
        };
        if seats.is_empty() {
            return Vec::new();
        }
        let mut lineages: Vec<_> = seats.iter().filter_map(|s| s.body.founder).collect();
        lineages.sort_unstable_by_key(|f| f.index());
        lineages.dedup();
        let mut routes = RouteCache::default();
        for founder in lineages {
            let r = fauna.ext_routes(world, founder);
            routes.set_epoch(RouteEpoch {
                founder,
                key: r.key,
                graph: r.graph,
            });
        }
        let wc = world.config();
        let voxel_m = wc.voxel_m;
        let wrap = wc.wrap_m();
        // WAKE-SUN: the colony keeps its hours by the sun in the sky (the drawn sun).
        let horizon = if wc.day.mode == cubarium_voxel::weather::DayMode::Off {
            cubarium_voxel_fauna::Horizon::NOON
        } else {
            cubarium_voxel_fauna::Horizon::of(&world.drawn_sun())
        };
        let cx = Ctx {
            view: fauna.ext_view(),
            world: world.view(),
            flora,
            config: &config,
            knobs: &config.settlement,
            tick: world.tick(),
            voxel_m,
            wrap,
            horizon,
            day_s: wc.day.day_s(),
        };
        let frozen = Frozen {
            cx: &cx,
            state: &self.state,
            routes: &routes,
        };
        stands
            .iter()
            .filter(|(stand, site)| crate::jobs::fell::target(flora, *stand, *site))
            .filter(|(stand, site)| {
                let kind = crate::DesignationKind::Fell {
                    stand: *stand,
                    site: *site,
                };
                crate::assign::designation_goal(&cx, &self.state, &kind).is_some_and(|goal| {
                    seats
                        .iter()
                        .any(|seat| crate::assign::output_open(&frozen, &kind, seat, &goal))
                })
            })
            .map(|(stand, _)| *stand)
            .collect()
    }

    /// **The colony boundary** (module note). With no colonist it touches nothing of the animal
    /// layer; with no output it opens no lane. `world` is the world the animals read this tick,
    /// `flora` the plants as the boundary finds them.
    pub fn boundary(&mut self, fauna: &mut FaunaParam, world: &World, flora: &Flora) {
        let pass = &mut *self.pass;
        *pass = ColonyPass { runs: pass.runs + 1, dropped_on_load: pass.dropped_on_load, orphans_on_load: pass.orphans_on_load, ..ColonyPass::default() };
        self.routes.begin();
        let raw: Vec<(u64, Entity, Job, Carry, Wary, Practice, Urge)> = self.colonists.iter().map(|(e, id, job, carry, _, wary, practice, urge)| (id.0, e, *job, carry.clone(), wary.clone(), *practice, *urge)).collect();
        pass.colonists = raw.len() as u32;
        // DIRT-PILE-TESTS defect: a pile cell the world lost is reconciled even with nobody left.
        if raw.is_empty() && self.state.designations.list.is_empty() && self.state.beacons.0.is_empty() && self.state.piles.list.is_empty() {
            return;
        }
        let config = fauna.core().shared_config();
        let tick = world.tick();
        let wc = world.config();
        let (voxel_m, wrap) = (wc.voxel_m, wc.wrap_m());
        // WRAP-APP-3: the stage clock (measurement only).
        let mut lap = Lap::new(self.times.as_deref_mut());
        // 1. The seats, id order, and their needs.
        let mut seats: Vec<Seat> = {
            let view = fauna.ext_view();
            let mut seats: Vec<Seat> = raw
                .into_iter()
                .filter_map(|(id, entity, job, carry, wary, practice, urge)| {
                    let body = *view.body(id)?;
                    Some(Seat { id, entity, job, carry, body, fleeing: view.fleeing(id), wary, practice, urge })
                })
                .collect();
            seats.sort_unstable_by_key(|s| s.id);
            seats
        };
        pass.eligible = seats.len() as u32;
        // FLEE-SITE: and the places they fled from, from the flights their bodies make.
        let memory = cubarium_voxel_fauna::SettlementConfig::ticks(config.settlement.orders.fled_memory_s, cubarium_voxel_fauna::TICK_HZ);
        {
            let view = fauna.ext_view();
            let day_s = wc.day.day_s();
            for s in &mut seats {
                if let Ok((_, _, _, _, mut n, mut w, _, mut u)) = self.colonists.get_mut(s.entity) {
                    *n = needs::of(&s.body, &config, s.fleeing);
                    s.wary.note(view.flight(s.id), tick, memory);
                    if *w != s.wary {
                        *w = s.wary.clone();
                    }
                    // LATRINE: the urge, from the body and the last reading.
                    let relieving = s.job.kind == jobs::JobKind::Relieve && s.job.phase == jobs::Phase::Await;
                    s.urge = needs::urge(&s.body, &config, day_s, tick, relieving, s.urge);
                    if *u != s.urge {
                        *u = s.urge;
                    }
                }
            }
        }
        lap.book(|t| &mut t.seats_ns);
        // 2. Route preparation: each lineage with a colonist that travels or may be assigned.
        let work = !self.state.items.0.is_empty()
            || self.state.designations.list.iter().any(|d| d.offered(tick))
            || jobs::craft::ordered(&self.state) || jobs::eat::needs_work(&self.state)
            || jobs::butcher::scavenge_due(&config.settlement, &self.state, tick)
            // STATIONS-A: a station may hand an idle colonist its post's work.
            || !self.state.stations.0.is_empty()
            // BEACONS: a working beacon's scan may open orders this boundary.
            || self.state.beacons.working()
            // LATRINE: a colonist whose need to go is due takes the job.
            || seats.iter().any(|s| jobs::relieve::due(&s.urge))
            // CISTERN: a built cistern with room wants water fetched.
            || (jobs::JobKind::Fetch.ready() && jobs::fetch::wanted(&world.view(), &config.settlement, &self.state))
            // CISTERN-2: a colonist thirsty enough to drink looks for water.
            || seats.iter().any(|s| s.job.kind == jobs::JobKind::Idle && jobs::drink::thirsty_body(&config, &s.body));
        let mut lineages: Vec<Founder> =
            seats.iter().filter(|s| s.job.kind != jobs::JobKind::Idle || s.carry.load.is_some() || work).filter_map(|s| s.body.founder).collect();
        lineages.sort_by_key(|f| f.index());
        lineages.dedup();
        for founder in lineages {
            let r = fauna.ext_routes(world, founder);
            self.routes.set_epoch(RouteEpoch { founder, key: r.key, graph: r.graph });
        }
        lap.book(|t| &mut t.routes_ns);
        let view = fauna.ext_view();
        // WAKE-SUN: the colony keeps its hours by the sun in the sky (the drawn sun).
        let horizon = if wc.day.mode == cubarium_voxel::weather::DayMode::Off {
            cubarium_voxel_fauna::Horizon::NOON
        } else {
            cubarium_voxel_fauna::Horizon::of(&world.drawn_sun())
        };
        let cx = Ctx { view, world: world.view(), flora, config: &config, knobs: &config.settlement, tick, voxel_m, wrap, horizon, day_s: wc.day.day_s() };
        // 3. The scavenge pass (FOOD-STAPLE: carcass pools near a store get butcher
        // designations), then the assignment pass.
        // BEACONS: each beacon's orders booked and, on its scan tick, its crew filled from the
        // targets nearest its centre (`crate::beacons`), before anyone is assigned.
        // PLAN-LAYER: the plan's pieces re-derived where the world or the plan changed
        // (`crate::plan`), so the assignment pass sees the diff as it is.
        crate::plan::upkeep(&cx.world, cx.knobs, tick, &mut self.state);
        // DIRT-PILE: pile cells the world lost reconciled; a pile placed when spare dirt needs one.
        crate::pile::upkeep(&cx, &seats, &mut self.state);
        crate::beacons::upkeep(&cx, &mut self.state);
        let people = seats.iter().find_map(|s| s.body.founder);
        crate::jobs::butcher::scavenge(&cx, &mut self.state, &self.routes, people);
        lap.book(|t| &mut t.scavenge_ns);
        let assigned = crate::assign::run(&cx, &mut self.state, &mut self.routes, &mut seats);
        // BEACONS (no stall): the orders a free colonist searched past this pass.
        crate::beacons::after_pass(&mut self.state, assigned.free, &assigned.declined);
        lap.book(|t| &mut t.assign_ns);
        pass.assigned = assigned.jobs;
        // 4. Goals prepared, then the plans; then the travel watchdog on each.
        let mut goals: Vec<Option<Goal>> = Vec::with_capacity(seats.len());
        for s in &seats {
            let f = Frozen { cx: &cx, state: &self.state, routes: &self.routes };
            let goal = jobs::goal(&f, s);
            drop(f);
            if let (Some(goal), Some(founder)) = (goal, s.body.founder) {
                self.routes.prepare(founder, &goal, wrap, config.settlement.route_fields_max as usize);
            }
            goals.push(goal);
        }
        lap.book(|t| &mut t.goals_ns);
        let plans: Vec<(Seat, Vec<Out>, Option<jobs::Watch>)> = {
            let f = Frozen { cx: &cx, state: &self.state, routes: &self.routes };
            seats
                .into_iter()
                .zip(goals)
                .map(|(seat, goal)| {
                    let mut out = Vec::new();
                    let body = seat.body;
                    jobs::plan(&f, &seat, &body, &mut out);
                    // WALL-MATERIALS comfort: the cover of the complete shelter it lies in.
                    let cover = crate::wear::cover(&f, &body);
                    if cover != body.founder_state.sleep_cover {
                        out.push(Out::Cover(cover));
                    }
                    let watch = f.watchdog(&seat, goal.as_ref(), &mut out);
                    (seat, out, watch)
                })
                .collect()
        };
        drop(cx);
        lap.book(|t| &mut t.plans_ns);
        // Assigned jobs are written even when the plan said nothing.
        let any = plans.iter().any(|(seat, out, watch)| !out.is_empty() || *watch != seat.job.watch || (seat.job.designation.is_some() && (seat.body.state == cubarium_voxel_fauna::State::Asleep) != state_asleep(&self.state, &seat))) || assigned.jobs > 0;
        if !any {
            return;
        }
        // 5. One serial apply (timed when the lap drops at the end of the boundary).
        lap.last(|t| &mut t.apply_ns);
        let (state, requests, colonists) = (&mut *self.state, &mut *self.requests, &mut self.colonists);
        let knobs = config.settlement;
        fauna.ext_lane(|lane| {
            for (seat, outs, watch) in plans {
                if lane.body(seat.id).is_none() {
                    continue;
                }
                let Ok((_, _, mut job, mut carry, _, _, mut practice, mut urge)) = colonists.get_mut(seat.entity) else { continue };
                // ORDERS-SIM-A: the order this colonist works as the boundary found it.
                let order = seat.job.designation;
                // The assignment's job (the seat's, if it changed).
                if *job != seat.job {
                    *job = seat.job;
                }
                // An unblocked plan ends the continuous blocked interval, including a yield.
                if !outs.iter().any(|o| matches!(o, Out::Block(_))) {
                    job.blocked = None;
                    job.blocked_since = None;
                }
                for out in outs {
                    match out {
                        Out::Hold(held) => {
                            if lane.hold(seat.id, held) {
                                pass.held += 1;
                            }
                        }
                        Out::Claim(target) => {
                            let stands = |a: u64| lane.body(a).is_some();
                            if !crate::claim(state, &stands, target, seat.id) {
                                pass.lost += 1;
                                crate::release(state, seat.id);
                                // Its designation opens again (as `Done` does), or it would stay
                                // claimed by an idle colonist and never be offered again.
                                if let Some(d) = job.designation.and_then(|d| state.designations.get_mut(d))
                                    && d.status == crate::designate::Status::Claimed(seat.id)
                                {
                                    d.status = crate::designate::Status::Open;
                                }
                                *job = Job::idle().with_generation(job.generation.wrapping_add(1));
                                break;
                            }
                        }
                        Out::PickUp(item) => {
                            let at = state.items.get(item).map(|i| i.at);
                            if crate::pick_up(state, &mut carry, item, seat.id) {
                                pass.taken += 1;
                                // FOOD-STAPLE-3: a haul fills its hands from the lots lying there.
                                if job.kind == jobs::JobKind::Haul
                                    && let Some(at) = at
                                    && let Some(body) = lane.body(seat.id).map(|a| a.body)
                                {
                                    let room = state.reservations.0.get(&seat.id).map_or(0.0, |r| r.room);
                                    crate::pick_up_more(state, &mut carry, at, knobs.carry_load(body).min(room));
                                }
                            }
                        }
                        Out::Request(r) => {
                            let p = match (&r, job.kind, job.target) {
                                (Request::SetDown, jobs::JobKind::Dig, Some(Target::Site(c))) => jobs::dig::cell_point(c, voxel_m),
                                _ => lane.body(seat.id).map(|a| [a.pose.x, a.pose.y_m, a.pose.z]).unwrap_or([0.0; 3]),
                            };
                            let id = crate::request(state, requests, &mut carry, Some((seat.id, job.generation)), r, world.config().width, p, tick);
                            job.op = Some(id);
                            pass.requested += 1;
                        }
                        Out::Consume(op) => {
                            state.receipts.0.remove(&op);
                        }
                        Out::Job(next) => {
                            if next.kind == job.kind && next.generation == job.generation {
                                *job = next;
                            }
                        }
                        Out::Done | Out::TargetGone => {
                            if matches!(out, Out::TargetGone)
                                && let Some(d) = job.designation.and_then(|d| state.designations.get_mut(d))
                            {
                                d.target_gone();
                            }
                            jobs::fetch::release_keeping_room(state, seat.id, &job, &carry);
                            if let Some(d) = job.designation.and_then(|d| state.designations.get_mut(d))
                                && d.status == crate::designate::Status::Claimed(seat.id)
                            {
                                d.status = crate::designate::Status::Open;
                            }
                            *job = Job::idle().with_generation(job.generation.wrapping_add(1));
                        }
                        Out::BeginAccident => {
                            *job = Job {
                                kind: jobs::JobKind::Relieve,
                                phase: jobs::Phase::Await,
                                dest: Some(jobs::Dest::InPlace { accident: true }),
                                since: tick,
                                ..*job
                            };
                        }
                        Out::Block(why) => {
                            job.blocked = Some(why);
                            job.blocked_since.get_or_insert(tick);
                        }
                        Out::Drop(why) => {
                            let until = tick + SettlementConfig::ticks(knobs.travel_shun_s, cubarium_voxel_fauna::TICK_HZ);
                            let ix = Blocked::ALL.iter().position(|b| *b == why).unwrap_or(0);
                            match job.designation.and_then(|d| state.designations.get_mut(d)) {
                                Some(d) => {
                                    if d.status == crate::designate::Status::Claimed(seat.id) {
                                        d.status = crate::designate::Status::Open;
                                    }
                                    d.blocked = Some(why);
                                    d.reasons[ix] = d.reasons[ix].saturating_add(1);
                                    state.shunned.insert((seat.id, Target::Designation(d.id)), until);
                                }
                                None => {
                                    if let Some(t) = job.target {
                                        state.shunned.insert((seat.id, t), until);
                                        if let Target::Item(item) = t {
                                            state.haul_blocked.insert(item, why);
                                        }
                                    }
                                }
                            }
                            // A designated job can also be dropped on its delivery leg. Its
                            // designation shun must follow the carried parcel into hands-go-home.
                            if let Some(load) = &carry.load {
                                state.shunned.insert((seat.id, Target::Item(load.id)), until);
                                state.haul_blocked.insert(load.id, why);
                            }
                            jobs::fetch::release_keeping_room(state, seat.id, &job, &carry);
                            *job = Job { blocked: Some(why), blocked_since: Some(tick), ..Job::idle().with_generation(job.generation.wrapping_add(1)) };
                        }
                        Out::Yield => match job.yielded {
                            None => {
                                job.yielded = Some(Yield { since: tick, released: false });
                                // ORDERS-SIM-A: its body fled: the order is interrupted.
                                if let Some(d) = job.designation.and_then(|d| state.designations.get_mut(d)) {
                                    d.interrupted = Some(Interruption { by: seat.id, cause: Interrupt::Fled, since: tick });
                                }
                            }
                            Some(y) if !y.released && tick.saturating_sub(y.since) >= SettlementConfig::ticks(knobs.yield_hold_s, cubarium_voxel_fauna::TICK_HZ) => {
                                crate::release(state, seat.id);
                                job.yielded = Some(Yield { released: true, ..y });
                            }
                            Some(_) => {}
                        },
                        Out::Resume => {
                            let released = job.yielded.is_some_and(|y| y.released);
                            job.yielded = None;
                            if released
                                && let Some(t) = job.target
                                && !state.claims.take(t, seat.id)
                            {
                                *job = Job::idle().with_generation(job.generation.wrapping_add(1));
                                break;
                            }
                            // ORDERS-SIM-A: resumed: the flight's interruption is over.
                            if let Some(d) = job.designation.and_then(|d| state.designations.get_mut(d))
                                && d.interrupted.is_some_and(|i| i.by == seat.id && i.cause == Interrupt::Fled)
                            {
                                d.interrupted = None;
                            }
                        }
                        Out::Decline(why) => {
                            if let Some(d) = job.designation.and_then(|d| state.designations.get_mut(d)) {
                                if d.status == crate::designate::Status::Claimed(seat.id) {
                                    d.status = crate::designate::Status::Open;
                                }
                                d.refuse(seat.id, why, tick);
                            }
                            crate::release(state, seat.id);
                            *job = Job::idle().with_generation(job.generation.wrapping_add(1));
                            break;
                        }
                        Out::Interrupted(cause) => {
                            if let Some(d) = job.designation.and_then(|d| state.designations.get_mut(d)) {
                                d.interrupted = Some(Interruption { by: seat.id, cause, since: tick });
                            }
                        }
                        Out::Strike(prey) => {
                            lane.strike_intent(seat.id, prey);
                        }
                        Out::Cancel(op) => {
                            crate::cancel_op(state, requests, &mut carry, op, tick);
                        }
                        Out::Cover(saving) => {
                            lane.cover(seat.id, saving);
                        }
                        Out::Kit { station, post, take } => {
                            crate::stations::move_kit(state, station, post, seat.id, take);
                        }
                        Out::Relieved(how) => {
                            urge.last = Some(crate::Relief { how, tick });
                        }
                        Out::Practice(trade) => {
                            practice.grow(trade);
                            // A kill on a hunt its station made is in that station's books,
                            // once (HUNT-PARTY: each member of a party hands the one kill on).
                            if trade == Trade::Hunt
                                && let Some((st, prey)) = job.designation.and_then(|d| state.designations.get(d)).and_then(|d| match d.kind {
                                    crate::designate::DesignationKind::Hunt { animal } => d.station.map(|s| (s, animal)),
                                    _ => None,
                                })
                                && let Some(st) = state.stations.get_mut(st)
                                && st.tally.last_kill != Some(prey)
                            {
                                st.tally.kills += 1;
                                st.tally.last_kill = Some(prey);
                            }
                        }
                    }
                }
                // ORDERS-SIM-A: asleep on an order's job (it keeps the job), the order is
                // interrupted; awake on it again, resumed.
                if let Some(id) = order.filter(|&d| job.designation == Some(d))
                    && let Some(d) = state.designations.get_mut(id)
                {
                    let asleep = seat.body.state == cubarium_voxel_fauna::State::Asleep;
                    if asleep && d.interrupted.is_none_or(|i| i.by != seat.id || i.cause != Interrupt::Slept) {
                        d.interrupted = Some(Interruption { by: seat.id, cause: Interrupt::Slept, since: tick });
                    } else if !asleep && job.yielded.is_none() && d.interrupted.is_some_and(|i| i.by == seat.id && i.cause != Interrupt::Fled) {
                        d.interrupted = None;
                    }
                }
                // Phase changes keep the record; a different job or target starts afresh.
                job.watch = watch.filter(|w| job.kind == seat.job.kind && job.generation == seat.job.generation && job.target == w.target && job.dest == w.dest);
            }
        });
        // A cleared plan's held order may have ended in this pass. Close it and its empty
        // piece now, so an idle colonist does not leave cleared work open for another tick.
        crate::plan::sync_marked(&mut self.state, &world.view(), &config.settlement, tick);
    }
}

/// ORDERS-SIM-A: whether colonist `seat`'s order already reads it asleep (so a body that fell
/// asleep or woke on an order's job still opens the apply).
/// WRAP-APP-3: **the boundary's stage clock** — each [`Lap::book`] adds the time since the last
/// to one [`ColonyTimes`] field; the field named by [`Lap::last`] takes the rest when the lap
/// drops (the apply, whichever way the boundary returns). Nothing without the resource.
struct Lap<'a> {
    times: Option<&'a mut ColonyTimes>,
    at: std::time::Instant,
    last: Option<fn(&mut ColonyTimes) -> &mut u64>,
}

impl<'a> Lap<'a> {
    fn new(times: Option<&'a mut ColonyTimes>) -> Lap<'a> {
        let mut lap = Lap { times, at: std::time::Instant::now(), last: None };
        if let Some(t) = lap.times.as_deref_mut() {
            t.runs += 1;
        }
        lap
    }

    fn book(&mut self, field: fn(&mut ColonyTimes) -> &mut u64) {
        let now = std::time::Instant::now();
        if let Some(t) = self.times.as_deref_mut() {
            *field(t) += now.duration_since(self.at).as_nanos() as u64;
        }
        self.at = now;
    }

    fn last(&mut self, field: fn(&mut ColonyTimes) -> &mut u64) {
        self.last = Some(field);
    }
}

impl Drop for Lap<'_> {
    fn drop(&mut self) {
        if let Some(field) = self.last.take() {
            self.book(field);
        }
    }
}

fn state_asleep(state: &ColonyState, seat: &Seat) -> bool {
    seat.job.designation.and_then(|d| state.designations.get(d)).and_then(|d| d.interrupted).is_some_and(|i| i.by == seat.id && i.cause == Interrupt::Slept)
}
