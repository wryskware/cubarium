//! **The job table and the plan dispatch** (colony P1 §2.3, §2.5; CONTRACT owns this file).
//!
//! A colonist's [`Job`] is a kind, a phase, a generation and the job's own fields (its target,
//! its destination, the op it waits on, its progress). Every P1 kind is declared here; each
//! job slice fills in only its own module (`jobs/<kind>.rs`), whose `plan` the dispatch calls
//! and whose `commit_*` the Commit's dispatcher calls. A stub plans nothing and its commit is
//! refused ([`crate::ops::Reject::Unsupported`]); its `READY` is `false`, so the assignment pass
//! never hands one out. [`haul`] is the reference job, fully implemented.
//!
//! **One driver per phase** (§2.5.2, Astra 15). Travel, work, `SeekingFood` and
//! `TravelToRest` are the job's: it holds the body's actions (feed 0). Eating, sleeping, fleeing
//! and drinking are the body's: the job holds nothing. **Fleeing preempts any phase**: the job
//! keeps its carry and its phase, keeps its reservations for `yield_hold_s`, then releases
//! them, and reweighs its order when the flight ends: it resumes from its phase if accepted,
//! otherwise declines it. A load in hand goes on to delivery without reweighing.
//!
//! The generation rises whenever the job changes kind (assigned, done, dropped, set by a dev
//! op): an op asked for under an older generation is refused at Commit.

pub mod build;
pub mod butcher;
pub mod craft;
pub mod dig;
pub mod drink;
pub mod eat;
pub mod fell;
pub mod fetch;
pub mod gather;
pub mod haul;
pub mod hunt;
pub mod kit;
pub mod muster;
pub mod relieve;
pub mod sleep;

use bevy_ecs::prelude::Component;
use cubarium_voxel_fauna::{Actions, Animal};
use serde::{Deserialize, Serialize};

use crate::assign::Target;
use crate::boundary::{Frozen, Out, Seat};
use crate::designate::Blocked;
use crate::ops::OpId;
use crate::route::{Goal, Travel};
use crate::stock::Cell;

/// What a job is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    #[default]
    Idle,
    /// **Probe** (COLONY-BRIDGE, not gameplay): walk to the centre of a column.
    WalkTo,
    /// Carry a loose item to a store with room (or a blueprint cell, or a dump): the reference
    /// job.
    Haul,
    Gather,
    Eat,
    Sleep,
    Dig,
    Build,
    Fell,
    Hunt,
    Butcher,
    Craft,
    /// STATIONS-A: take a station post's kit, or put it back (`crate::stations`).
    Kit,
    /// HUNT-PARTY: hold a seat in a hunt party mustering at a station, walk there and wait for
    /// the party to set off (`crate::stations`, [`muster`]).
    Muster,
    /// LATRINE: go, at a latrine, off away from camp or where it stands ([`relieve`]).
    Relieve,
    /// CISTERN: carry water from the world's water to a cistern with room ([`fetch`]).
    Fetch,
    /// CISTERN-2: a thirsty colonist drinks at the nearest reachable water ([`drink`]).
    Drink,
}

impl JobKind {
    pub const ALL: [JobKind; 17] = [
        JobKind::Idle,
        JobKind::WalkTo,
        JobKind::Haul,
        JobKind::Gather,
        JobKind::Eat,
        JobKind::Sleep,
        JobKind::Dig,
        JobKind::Build,
        JobKind::Fell,
        JobKind::Hunt,
        JobKind::Butcher,
        JobKind::Craft,
        JobKind::Kit,
        JobKind::Muster,
        JobKind::Relieve,
        JobKind::Fetch,
        JobKind::Drink,
    ];

    pub fn name(self) -> &'static str {
        match self {
            JobKind::Idle => "idle",
            JobKind::WalkTo => "walk_to",
            JobKind::Haul => "haul",
            JobKind::Gather => "gather",
            JobKind::Eat => "eat",
            JobKind::Sleep => "sleep",
            JobKind::Dig => "dig",
            JobKind::Build => "build",
            JobKind::Fell => "fell",
            JobKind::Hunt => "hunt",
            JobKind::Butcher => "butcher",
            JobKind::Craft => "craft",
            JobKind::Kit => "kit",
            JobKind::Muster => "muster",
            JobKind::Relieve => "relieve",
            JobKind::Fetch => "fetch",
            JobKind::Drink => "drink",
        }
    }

    /// Whether its module plans and commits (else a stub: never assigned).
    pub fn ready(self) -> bool {
        match self {
            JobKind::Idle | JobKind::WalkTo => true,
            JobKind::Haul => haul::READY,
            JobKind::Gather => gather::READY,
            JobKind::Eat => eat::READY,
            JobKind::Sleep => sleep::READY,
            JobKind::Dig => dig::READY,
            JobKind::Build => build::READY,
            JobKind::Fell => fell::READY,
            JobKind::Hunt => hunt::READY,
            JobKind::Butcher => butcher::READY,
            JobKind::Craft => craft::READY,
            JobKind::Kit => kit::READY,
            JobKind::Muster => muster::READY,
            JobKind::Relieve => relieve::READY,
            JobKind::Fetch => fetch::READY,
            JobKind::Drink => drink::READY,
        }
    }
}

/// Where a job is in its kind's machine. Job-driven: `Travel`, `Work`, `Deliver`, `Await`,
/// `SeekingFood`, `TravelToRest`. Body-driven: `Eating`, `Sleeping`, `Drinking` (a fleeing
/// body keeps its phase and is marked [`Job::yielded`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Idle,
    /// To its target.
    Travel,
    /// Working its target (`progress` seconds).
    Work,
    /// To its destination, carrying.
    Deliver,
    /// Waiting on its op's receipt ([`Job::op`]).
    Await,
    SeekingFood,
    TravelToRest,
    Eating,
    Sleeping,
    Drinking,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Travel => "travel",
            Phase::Work => "work",
            Phase::Deliver => "deliver",
            Phase::Await => "await",
            Phase::SeekingFood => "seeking_food",
            Phase::TravelToRest => "travel_to_rest",
            Phase::Eating => "eating",
            Phase::Sleeping => "sleeping",
            Phase::Drinking => "drinking",
        }
    }

    /// Whether the body, not the job, drives it.
    pub fn body_driven(self) -> bool {
        matches!(self, Phase::Eating | Phase::Sleeping | Phase::Drinking)
    }
}

/// Where a job delivers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dest {
    Store(u64),
    /// A blueprint's cell (its supplied stock).
    Blueprint { building: u64, cell: Cell },
    /// A dump cell.
    Dump(Cell),
    /// A shelter (sleep).
    Shelter(u64),
    /// A column's centre (the walk probe).
    Column { x: u32, z: u32 },
    /// STATIONS-A: a station (its kit's errand).
    Station(u64),
    /// DIRT-PILE: a pile's top cell, taken from (`crate::pile`, the build job's take).
    Pile(Cell),
    /// LATRINE: a latrine (its pit, the building's origin face).
    Latrine(u64),
    /// LATRINE: a spot off away from camp, a support face.
    Away(Cell),
    /// LATRINE: where it stands; `accident` when it could not hold it.
    InPlace { accident: bool },
    /// CISTERN-2: a cistern (its building): its pouring spot, to pour water in or drink.
    Cistern(u64),
}

/// A fleeing colonist's yield (§2.5.2): since when, and whether its reservations went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Yield {
    pub since: u64,
    pub released: bool,
}

/// **A colonist's job** (module note). Saved whole, so a reload continues it exactly.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub struct Job {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub craft: Option<craft::Task>,
    pub kind: JobKind,
    pub phase: Phase,
    /// Rises when the job changes kind (module note).
    pub generation: u32,
    /// The designation it works, if any.
    pub designation: Option<u64>,
    pub target: Option<Target>,
    pub dest: Option<Dest>,
    /// The op it waits on.
    pub op: Option<OpId>,
    /// Work seconds done on its target.
    pub progress: f64,
    /// A count its kind keeps (cells done, retries).
    pub count: u32,
    /// The tick its phase began.
    pub since: u64,
    pub yielded: Option<Yield>,
    /// Why it stopped, when it did.
    pub blocked: Option<Blocked>,
    /// Start of the current uninterrupted block, independent of the phase clock.
    pub blocked_since: Option<u64>,
    /// The travel watchdog's record for this target, shared across phases.
    pub watch: Option<Watch>,
}

/// **The travel watchdog's record**: the target and destination it watches, the shortest
/// measured route distance, and the tick of the last route or work progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    pub target: Option<Target>,
    pub dest: Option<Dest>,
    pub best: Option<u32>,
    pub since: u64,
}

impl Job {
    /// Idle.
    pub fn idle() -> Job {
        Job::default()
    }

    /// **Probe**: walk to the centre of column `(x, z)`, idle on arrival.
    pub fn walk_to(x: u32, z: u32) -> Job {
        Job { kind: JobKind::WalkTo, phase: Phase::Travel, dest: Some(Dest::Column { x, z }), ..Job::default() }
    }

    /// Haul loose item `item` to `dest` (the assignment pass's, or a dev op's).
    pub fn haul(item: u64, dest: Dest) -> Job {
        Job { kind: JobKind::Haul, phase: Phase::Travel, target: Some(Target::Item(item)), dest: Some(dest), ..Job::default() }
    }

    /// This job, its generation `generation` (a new kind is a new generation).
    pub fn with_generation(mut self, generation: u32) -> Job {
        self.generation = generation;
        self
    }

    /// The same job in `phase` from `tick`.
    pub fn at(mut self, phase: Phase, tick: u64) -> Job {
        self.phase = phase;
        self.since = tick;
        self.blocked = None;
        self.blocked_since = None;
        self
    }

    /// Whether its phase is a travel the watchdog watches: the job's own walking phases, for
    /// every kind but the hunt (its goal is a fleeing animal: its route distance need not fall).
    pub fn travelling(&self) -> bool {
        matches!(self.phase, Phase::Travel | Phase::Deliver | Phase::SeekingFood | Phase::TravelToRest)
            && !matches!(self.kind, JobKind::Idle | JobKind::Hunt)
            && self.yielded.is_none()
    }
}

/// **Where a job's work step accepts its colonist** (TRAVEL-ARRIVE): the one arrival rule every
/// job's travel shares ([`in_reach`], [`arrive`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Spot {
    /// Within `reach_m` of a point (an item, a store, a stand's or carcass's site, a shelter):
    /// what the commit's `in_reach` accepts (it takes 1.5 × that across).
    Point([f64; 3]),
    /// Within `reach_m` of a cell's bottom centre, not standing on it (a dig: `dig::work`).
    Dig(Cell),
    /// Within `reach_m` of a cell's bottom centre, clear of it by an arrival's slack (a dump, a
    /// blueprint cell supplied or built: `dig::work_dump`, `build::work`).
    Fill(Cell),
}

/// **Whether `body` may work `spot` where it stands**: within `reach_m` of the spot's point
/// (horizontally, wrapped; twice it in height, as [`crate::route::within`]), standing on its
/// lineage's walking graph (its own support face is the node under it), and for a cell the
/// dig's or the fill's rule. A travel that comes this near has arrived: the exact standing face
/// is only the route's goal. (DIG-CLOSE: held to half a voxel of that face, colonists bound for
/// faces inside a dug bank overshot it, stepped off its ledges and circled the bank.)
pub(crate) fn in_reach(f: &Frozen<'_>, body: &Animal, spot: Spot) -> bool {
    let Some(founder) = body.founder else { return false };
    let at = match spot {
        Spot::Point(p) => p,
        Spot::Dig(c) | Spot::Fill(c) => dig::cell_point(c, f.voxel_m),
    };
    if !crate::route::within(body, at, f.knobs.reach_m, f.wrap) {
        return false;
    }
    let on_graph = f.routes.epoch(founder).is_some_and(|e| crate::route::node_of(&e.graph, &f.world, f.config, body).is_some_and(|i| e.graph.faces[i] == body.site));
    if !on_graph {
        return false;
    }
    match spot {
        Spot::Point(_) => true,
        Spot::Dig(c) => [body.site.x, body.site.y, body.site.z] != c,
        Spot::Fill(c) => {
            let b = f.config.founder(founder).body_at(body.body);
            !dig::overlaps(c, f.voxel_m, f.wrap, (body.pose.x, body.pose.y_m, body.pose.z), b.footprint_radius() + ARRIVE_VOXELS * f.voxel_m, b.height_m)
        }
    }
}

/// **One tick's travel toward `goal`, arrived once [`in_reach`] of `spot`** (or within
/// `arrive_m` of the goal's point, the route's own arrival).
pub(crate) fn arrive(f: &Frozen<'_>, body: &Animal, goal: &Goal, arrive_m: f64, spot: Spot) -> Travel {
    if in_reach(f, body, spot) { Travel::Arrived } else { f.travel(body, goal, arrive_m) }
}

/// [`Job::walk_to`]'s arrival: this many voxels from the column's centre, horizontally (a probe's
/// constant).
pub const ARRIVE_VOXELS: f64 = 0.5;

/// **The goal a colonist's job travels to this tick**, if any: what the boundary prepares a route
/// field for before the plans run (the plans read the route cache, never write it).
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    if me.job.yielded.is_some() || me.job.phase.body_driven() {
        return None;
    }
    match me.job.kind {
        JobKind::Idle => None,
        JobKind::WalkTo => match me.job.dest {
            Some(Dest::Column { x, z }) => Some(Goal::column(x, z, f)),
            _ => None,
        },
        JobKind::Haul => haul::goal(f, me),
        JobKind::Gather => gather::goal(f, me),
        JobKind::Eat => eat::goal(f, me),
        JobKind::Sleep => sleep::goal(f, me),
        JobKind::Dig => dig::goal(f, me),
        JobKind::Build => build::goal(f, me),
        JobKind::Fell => fell::goal(f, me),
        JobKind::Hunt => hunt::goal(f, me),
        JobKind::Butcher => butcher::goal(f, me),
        JobKind::Craft => craft::goal(f, me),
        JobKind::Kit => kit::goal(f, me),
        JobKind::Muster => muster::goal(f, me),
        JobKind::Relieve => relieve::goal(f, me),
        JobKind::Fetch => fetch::goal(f, me),
        JobKind::Drink => drink::goal(f, me),
    }
}

/// **The plan dispatch**: what colonist `me`'s job does this tick, from the frozen view alone.
/// A fleeing body yields (the job keeps its phase); a body-driven phase holds nothing.
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    if relieve::daily_accident(f, me, body, out) {
        return;
    }
    if f.view.fleeing(me.id) {
        if me.job.kind != JobKind::Idle {
            out.push(Out::Yield);
        }
        return;
    }
    if me.job.yielded.is_some() {
        // FLEE-SITE: the flight is over; the order it held is an offer again, weighed with the
        // place it just fled in its memory (`crate::offer`).
        if let Some(why) = crate::offer::reweigh(f, me) {
            out.push(Out::Decline(why));
            return;
        }
        out.push(Out::Resume);
    }
    // LATRINE: an urgent need to go drops the work (the order is interrupted), as a flight
    // yields it; the next assignment pass sends it to go.
    if crate::jobs::relieve::interrupts(f, me) {
        out.push(Out::Interrupted(crate::designate::Interrupt::Relieved));
        out.push(Out::Done);
        return;
    }
    if me.job.phase.body_driven() {
        // The job holds nothing; its kind says when the body's phase is over (J-GATHER).
        if me.job.kind == JobKind::Sleep {
            sleep::body_phase(f, me, body, out);
        }
        return;
    }
    match me.job.kind {
        JobKind::Idle => {}
        JobKind::WalkTo => walk_to(f, me, body, out),
        JobKind::Haul => haul::plan(f, me, body, out),
        JobKind::Gather => gather::plan(f, me, body, out),
        JobKind::Eat => eat::plan(f, me, body, out),
        JobKind::Sleep => sleep::plan(f, me, body, out),
        JobKind::Dig => dig::plan(f, me, body, out),
        JobKind::Build => build::plan(f, me, body, out),
        JobKind::Fell => fell::plan(f, me, body, out),
        JobKind::Hunt => hunt::plan(f, me, body, out),
        JobKind::Butcher => butcher::plan(f, me, body, out),
        JobKind::Craft => craft::plan(f, me, body, out),
        JobKind::Kit => kit::plan(f, me, body, out),
        JobKind::Muster => muster::plan(f, me, body, out),
        JobKind::Relieve => relieve::plan(f, me, body, out),
        JobKind::Fetch => fetch::plan(f, me, body, out),
        JobKind::Drink => drink::plan(f, me, body, out),
    }
}

/// The walk probe: travel to the column's centre (within [`ARRIVE_VOXELS`]), idle on arrival.
fn walk_to(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let Some(Dest::Column { x, z }) = me.job.dest else {
        out.push(Out::Done);
        return;
    };
    let goal = Goal::column(x, z, f);
    match f.travel(body, &goal, ARRIVE_VOXELS * f.voxel_m) {
        Travel::Arrived => {
            out.push(Out::Hold(Actions::REST));
            out.push(Out::Done);
        }
        Travel::Go(held) => out.push(Out::Hold(held)),
        Travel::Blocked(why) => {
            out.push(Out::Hold(Actions::REST));
            out.push(Out::Block(why));
        }
    }
}
