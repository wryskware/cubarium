//! Act diagnostics, compiled out with the existing `profile` feature off.
//! Worker scopes sum elapsed time across threads; only `*_wall` scopes measure wall time.
//! Nested scopes overlap. No simulation rule reads these counters.
//!
//! The outer act partitions are `balance_wall` (alive/awake bookkeeping), `prepare_wall`
//! (hunter roster), `motion_wall` (parallel dispatch, motion and component writes),
//! `serial_wall` (the entire id-order lane, including its component sync), and
//! `finish_wall` (kick/pry/hit application and grooming). `flush_wall` and `carry_wall`
//! are inside the serial lane. Wall calls count batches, usually one per tick.
//!
//! Per-species scopes: `motion` is each body's parallel pass; `walk_motion` and
//! `fly_motion` are nested movement implementations. `serial_body` contains `claims`
//! (side state and deferred writes), the tail and `post` (pollen and speed bookkeeping).
//! `feed_tail` includes prey targeting and the walker's `eat`; `sip`, `glider_feed`,
//! `hand_feed` and `eat_larva` include attempts and food scans, even unsuccessful ones.
//! `glider` contains its whole serial act, split by ground/climb/glide/perched state.
//! `route_*` includes graph acquisition, candidate checks and route search, only when
//! called inside an act. `strike` advances a strike; `colony_strike` resolves an intent.
//! `drive_*` times the actual controller drive/decide by species and controller layer
//! in senses, outside act.
//! ACT-TAILS: `eat_plan` and `sip_plan` are the feeding tails' searches made in the motion
//! pass; `tail_planned` is a planned withdrawal taken in the serial lane, `tail_stale` a plan
//! the serial lane found stale (its body then searches again, serially, under `eat` or `sip`).
//! So `eat` and `sip` count the searches still made in the serial lane. ACT-LANE: `prey_scan`
//! is every capsule scan for a prey (a hunter's feed tail, a glider's catch), `prey_plan` those
//! made in the motion pass, and `prey_stale` a planned scan the lane could not use. Inside a bite's take,
//! `litter_fragment` is a littershredder's fragmenting of the litter in reach and `ingest` the
//! swallow (with a sloppy feeder's spill to the litter). Scope calls include early returns; they are not successes.
//! Roster lanes count actual act participants, averaged over every tick in a window:
//! riders and grooming-held bodies have their own lanes, asleep bodies keep their
//! movement lane. Anchored bodies excluded from act are absent from this roster.

use crate::{Animal, FaunaConfig, Founder};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

macro_rules! stages {
    ($($v:ident => $name:literal),* $(,)?) => {
        #[derive(Clone, Copy)]
        pub enum Stage { $($v),* }
        impl Stage {
            pub const ALL: &'static [Self] = &[$(Self::$v),*];
            pub fn name(self) -> &'static str { match self { $(Self::$v => $name),* } }
        }
    };
}
stages! {
    Prepare => "prepare_wall", Balance => "balance_wall", MotionWall => "motion_wall",
    SerialWall => "serial_wall", Finish => "finish_wall",
    Motion => "motion", WalkMotion => "walk_motion", FlyMotion => "fly_motion",
    Claims => "claims", SerialBody => "serial_body", FeedTail => "feed_tail",
    Eat => "eat", Sip => "sip", Strike => "strike", Post => "post",
    GliderFeed => "glider_feed", HandFeed => "hand_feed", EatLarva => "eat_larva",
    Glider => "glider", GliderGround => "glider_ground", GliderClimb => "glider_climb",
    GliderGlide => "glider_glide", GliderPerched => "glider_perched",
    RouteWalk => "route_walk", RouteRoost => "route_roost", RouteExit => "route_exit",
    Flush => "flush_wall", ColonyStrike => "colony_strike", Carry => "carry_wall",
    DriveHeuristic => "drive_heuristic", DriveBrain => "drive_brain",
    EatPlan => "eat_plan", SipPlan => "sip_plan", Planned => "tail_planned", Stale => "tail_stale",
    Fragment => "litter_fragment", Ingest => "ingest",
    // ACT-LANE: every capsule scan for a prey (`prey_in_capsule`), wherever it runs, and the
    // scans made as plans in the motion pass (`prey_plan`); the lane's own are the difference.
    PreyScan => "prey_scan", PreyPlan => "prey_plan", PreyStale => "prey_stale",
    // PROFILE-3X: a due body's observation and its write side, per lineage.
    ObserveBody => "observe_body", DecideBody => "decide_body",
}

pub const LANES: &[&str] = &[
    "walker_parallel",
    "flyer_parallel",
    "glider_serial",
    "rider",
    "held",
    "unassigned",
];
const SPECIES: usize = Founder::COUNT + 1;
const GLOBAL: usize = SPECIES;
const WIDTH: usize = SPECIES + 1;
const SLOTS: usize = Stage::ALL.len() * WIDTH;
// Each species has a separate cache line: avoid worker contention across species.
#[repr(align(64))]
struct Counter {
    nanos: AtomicU64,
    calls: AtomicU64,
}
static TIMES: [Counter; SLOTS] = [const {
    Counter {
        nanos: AtomicU64::new(0),
        calls: AtomicU64::new(0),
    }
}; SLOTS];
static BODIES: [AtomicU64; SPECIES * LANES.len()] =
    [const { AtomicU64::new(0) }; SPECIES * LANES.len()];
thread_local! { static CONTEXT: Cell<Option<usize>> = const { Cell::new(None) }; }

fn kind(f: Option<Founder>) -> usize {
    f.map_or(Founder::COUNT, Founder::index)
}
pub fn species_name(k: usize) -> &'static str {
    if k == GLOBAL {
        "all"
    } else if k == Founder::COUNT {
        "unassigned"
    } else if Founder::ALL[k] == Founder::Chorister {
        "veilhound"
    } else {
        Founder::ALL[k].name()
    }
}

pub struct Context(Option<usize>);
impl Context {
    pub fn enter(f: Option<Founder>) -> Self {
        Self(CONTEXT.with(|c| c.replace(Some(kind(f)))))
    }
}
impl Drop for Context {
    fn drop(&mut self) {
        CONTEXT.with(|c| c.set(self.0));
    }
}

/// FAUNA-TRIM: off, and no clock read, unless the fine clocks are on
/// (`cubarium_voxel::profile::set_fine`).
pub struct Timer {
    slot: usize,
    at: Option<Instant>,
}
fn timer(stage: Stage, k: usize) -> Timer {
    Timer {
        slot: stage as usize * WIDTH + k,
        at: cubarium_voxel::profile::now(),
    }
}
pub fn start(stage: Stage, f: Option<Founder>) -> Timer {
    timer(stage, kind(f))
}
pub fn wall(stage: Stage) -> Timer {
    timer(stage, GLOBAL)
}
/// Only count helpers called from an act body, excluding queries from senses/births.
pub fn nested(stage: Stage) -> Option<Timer> {
    CONTEXT.with(|c| c.get().map(|k| timer(stage, k)))
}
impl Drop for Timer {
    fn drop(&mut self) {
        let Some(at) = self.at else { return };
        TIMES[self.slot]
            .nanos
            .fetch_add(at.elapsed().as_nanos() as u64, Relaxed);
        TIMES[self.slot].calls.fetch_add(1, Relaxed);
    }
}

pub(crate) fn body(a: &Animal, config: &FaunaConfig, held: bool) {
    if !cubarium_voxel::profile::fine() {
        return;
    }
    let lane = if a.attached.is_some() {
        3
    } else if held {
        4
    } else if let Some(f) = a.founder {
        let p = config.founder(f);
        if p.flight.is_some() {
            1
        } else if p.glider.is_some() {
            2
        } else {
            0
        }
    } else {
        5
    };
    BODIES[kind(a.founder) * LANES.len() + lane].fetch_add(1, Relaxed);
}

/// A census owns its own baseline; no global reset or cross-thread reset races.
pub struct Window {
    times: Vec<[u64; 2]>,
    bodies: Vec<u64>,
}
impl Default for Window {
    fn default() -> Self {
        Self {
            times: TIMES
                .iter()
                .map(|c| [c.nanos.load(Relaxed), c.calls.load(Relaxed)])
                .collect(),
            bodies: BODIES.iter().map(|c| c.load(Relaxed)).collect(),
        }
    }
}
impl Window {
    /// `ms` and `calls` are per tick; `bodies` is the mean act roster per tick.
    pub fn report(&mut self, minute: u64, ticks: u64) {
        let now = Self::default();
        let bodies: Vec<f64> = now
            .bodies
            .iter()
            .zip(&self.bodies)
            .map(|(n, b)| n.saturating_sub(*b) as f64 / ticks as f64)
            .collect();
        for k in 0..SPECIES {
            for (l, lane) in LANES.iter().enumerate() {
                eprintln!(
                    "fauna-act-roster: min={minute} species={} lane={lane} bodies={:.6}",
                    species_name(k),
                    bodies[k * LANES.len() + l]
                );
            }
        }
        for stage in Stage::ALL {
            for k in 0..WIDTH {
                let i = *stage as usize * WIDTH + k;
                let ns = now.times[i][0].saturating_sub(self.times[i][0]);
                let calls = now.times[i][1].saturating_sub(self.times[i][1]);
                if calls == 0 {
                    continue;
                }
                let n: f64 = if k == GLOBAL {
                    bodies.iter().sum()
                } else {
                    bodies[k * LANES.len()..(k + 1) * LANES.len()].iter().sum()
                };
                eprintln!(
                    "fauna-act: min={minute} species={} stage={} ms={:.6} calls={:.6} bodies={n:.6}",
                    species_name(k),
                    stage.name(),
                    ns as f64 / 1e6 / ticks as f64,
                    calls as f64 / ticks as f64
                );
            }
        }
        *self = now;
    }
}
