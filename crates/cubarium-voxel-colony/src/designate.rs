//! **Designations and blocked reasons** (colony P1 §2.3.1, §2.3.6).
//!
//! A designation is an order a player gives (indirect control): fell this stand, gather these,
//! hunt that animal, dig these cells, build that blueprint. Hauling is implicit: every loose
//! colony item is hauled. [`Designations`] holds them sorted by id, with a **per-chunk index**
//! (the engine lessons' points-of-interest index, derived, rebuilt on load) that the
//! assignment pass's bounded search reads.

use std::collections::BTreeMap;

use bevy_ecs::prelude::Resource;
use cubarium_voxel_flora::Site;
use serde::{Deserialize, Serialize};

use crate::stock::{Cell, StockId};

/// The column-chunk edge the index groups designations by: the edit log's
/// (`cubarium_voxel::edit_log::EDIT_CHUNK`).
pub const INDEX_CHUNK: u32 = cubarium_voxel::edit_log::EDIT_CHUNK;

/// What a designation orders.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignationKind {
    /// Fell stand `stand` rooted at `site`.
    Fell { stand: u64, site: Site },
    /// Gather from these faces' stands (fruit, dead wood).
    Gather { sites: Vec<Site> },
    /// Hunt animal `animal`; at the kill it hands on to a [`DesignationKind::Butcher`].
    Hunt { animal: u64 },
    /// Butcher dead body `remains` (REMAINS: its record, by the dead animal's id; a claim on
    /// taking from it, never ownership), which lay on `site` when it was designated (the
    /// designation's place and marks; the job works where the body lies now).
    Butcher { remains: u64, site: Site },
    /// Dig these cells.
    Dig { cells: Vec<Cell> },
    /// Dump spoil into these cells.
    Dump { cells: Vec<Cell> },
    /// Build blueprint (building) `blueprint`.
    Build { blueprint: u64 },
    /// Haul loose item `item` (implicit: never stored, listed for the query and the marks).
    Haul { item: StockId },
}

impl DesignationKind {
    pub fn name(&self) -> &'static str {
        match self {
            DesignationKind::Fell { .. } => "fell",
            DesignationKind::Gather { .. } => "gather",
            DesignationKind::Hunt { .. } => "hunt",
            DesignationKind::Butcher { .. } => "butcher",
            DesignationKind::Dig { .. } => "dig",
            DesignationKind::Dump { .. } => "dump",
            DesignationKind::Build { .. } => "build",
            DesignationKind::Haul { .. } => "haul",
        }
    }

    /// The column it is indexed under (its first cell or site), `(x, z)`; `None` for one with no
    /// place of its own (a hunt, whose animal moves; a build, at its blueprint's origin, which
    /// the caller supplies).
    pub fn anchor(&self) -> Option<(u32, u32)> {
        match self {
            DesignationKind::Fell { site, .. } | DesignationKind::Butcher { site, .. } => Some((site.x, site.z)),
            DesignationKind::Gather { sites } => sites.first().map(|s| (s.x, s.z)),
            DesignationKind::Dig { cells } | DesignationKind::Dump { cells } => cells.first().map(|c| (c[0], c[2])),
            DesignationKind::Hunt { .. } | DesignationKind::Build { .. } | DesignationKind::Haul { .. } => None,
        }
    }
}

/// Where a designation stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Open,
    /// A colonist (its animal id) took it.
    Claimed(u64),
    Done,
}

/// **Why work is not happening** (§2.3.6): on a designation nobody takes, or on a colonist's
/// stopped job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocked {
    Unreachable,
    /// No prepared route graph yet: not unreachable.
    RouteNotReady,
    NoColonistFree,
    ClaimedByAnother,
    NoStoreRoom,
    NoReachableStore,
    MissingMaterials,
    TargetGone,
    /// No approach face within reach.
    OutOfReach,
    /// The terrain flush's backlog.
    WaitingToCommit,
    /// An animal stands in the cell.
    Occupied,
    /// Standing water in a cell being filled.
    Flooded,
    /// Every colonist asleep or fleeing.
    AllResting,
    /// A travel whose route distance to its goal stopped falling (TRAVEL-ARRIVE's watchdog):
    /// its job dropped, the work open again.
    NoProgress,
}

impl Blocked {
    pub const ALL: [Blocked; 14] = [
        Blocked::Unreachable,
        Blocked::RouteNotReady,
        Blocked::NoColonistFree,
        Blocked::ClaimedByAnother,
        Blocked::NoStoreRoom,
        Blocked::NoReachableStore,
        Blocked::MissingMaterials,
        Blocked::TargetGone,
        Blocked::OutOfReach,
        Blocked::WaitingToCommit,
        Blocked::Occupied,
        Blocked::Flooded,
        Blocked::AllResting,
        Blocked::NoProgress,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Blocked::Unreachable => "unreachable",
            Blocked::RouteNotReady => "route_not_ready",
            Blocked::NoColonistFree => "no_colonist_free",
            Blocked::ClaimedByAnother => "claimed_by_another",
            Blocked::NoStoreRoom => "no_store_room",
            Blocked::NoReachableStore => "no_reachable_store",
            Blocked::MissingMaterials => "missing_materials",
            Blocked::TargetGone => "target_gone",
            Blocked::OutOfReach => "out_of_reach",
            Blocked::WaitingToCommit => "waiting_to_commit",
            Blocked::Occupied => "occupied",
            Blocked::Flooded => "flooded",
            Blocked::AllResting => "all_resting",
            Blocked::NoProgress => "no_progress",
        }
    }
}

// ------------------------------------------------------------------ ORDERS-SIM-A: offers

/// A designation saved before ORDERS-SIM-A: the default normal dots.
fn normal_dots() -> u8 {
    cubarium_voxel_fauna::settlement::OrderKnobs::default().normal
}

/// A designation saved before ORDERS-SIM-A: delivered.
fn delivered() -> Delivery {
    Delivery::Instant
}

/// **How an order reached the colony** (ORDERS-SIM-A): a drone lays each new order, which opens
/// when it arrives. Until then it is **not delivered**, one of the four "why not" cases (with
/// impossible — [`Blocked`] —, interrupted and refused).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    /// Open at once: a dev or test placement (an explicit flag), or one the colony made itself
    /// (a hunt's butcher hand-off, the scavenge pass, a blueprint's crews).
    Instant,
    /// Its drone arrives at tick `eta`: not delivered before.
    Drone { eta: u64 },
    /// Its drone could not fly: never delivered.
    Failed(Undelivered),
}

impl Delivery {
    /// Whether it is delivered at `tick`.
    pub fn delivered(self, tick: u64) -> bool {
        match self {
            Delivery::Instant => true,
            Delivery::Drone { eta } => tick >= eta,
            Delivery::Failed(_) => false,
        }
    }
}

/// Why a drone could not deliver an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Undelivered {
    /// The colony has no drone origin (no store yet).
    NoDroneOrigin,
    /// The order names no place a drone can fly to (its animal or blueprint gone).
    NoPlace,
}

impl Undelivered {
    pub fn name(self) -> &'static str {
        match self {
            Undelivered::NoDroneOrigin => "no_drone_origin",
            Undelivered::NoPlace => "no_place",
        }
    }
}

/// **What took a colonist off an order's job** (ORDERS-SIM-A: interrupted).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interrupt {
    /// Its body fled (the job yielded).
    Fled,
    /// Its body wanted food (its eating latch) and the job let it go.
    Ate,
    /// Its body slept, or its hour to rest with a shelter to go to let the job go.
    Slept,
    /// LATRINE: it needed to go (`crate::jobs::relieve`): due between loads, or urgent.
    Relieved,
}

impl Interrupt {
    pub fn name(self) -> &'static str {
        match self {
            Interrupt::Fled => "fled",
            Interrupt::Ate => "ate",
            Interrupt::Slept => "slept",
            Interrupt::Relieved => "relieved",
        }
    }
}

/// An order's interruption: who, why, since when. Cleared when that colonist resumes the job,
/// or anyone takes the order again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interruption {
    pub by: u64,
    pub cause: Interrupt,
    pub since: u64,
}

/// **Why a colonist declined an offer** (ORDERS-SIM-A: refused): the burden furthest over what
/// the offer's dots buy (`crate::offer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refuse {
    Danger,
    Hunger,
    Tired,
}

impl Refuse {
    pub fn name(self) -> &'static str {
        match self {
            Refuse::Danger => "danger",
            Refuse::Hunger => "hunger",
            Refuse::Tired => "tired",
        }
    }
}

/// One colonist's refusal of an order: who, why, the tick it first refused for this reason and
/// the last tick it weighed the offer and refused it. Kept until that colonist takes the order,
/// the order closes, or the colonist leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub by: u64,
    pub why: Refuse,
    pub since: u64,
    pub last: u64,
}

impl cubarium_voxel::statecodec::Key for Blocked {
    const COUNT: usize = Blocked::ALL.len();
    fn key(i: usize) -> &'static str {
        Blocked::ALL[i].name()
    }
}

cubarium_voxel::keyed_with! {
    by_blocked = Keyed<crate::designate::Blocked, Plain>;
}

/// **One designation.**
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Designation {
    pub id: u64,
    pub colony: u64,
    pub kind: DesignationKind,
    pub status: Status,
    /// The tick it was made.
    pub since: u64,
    /// Why nobody takes it now (BRUSH-REASON: the latest assignment pass's reason, set while it
    /// is open and delivered, cleared when taken or the cause goes), or its owner's mark (the
    /// watchdog's `NoProgress`, a dig's loose spoil, a target gone).
    pub blocked: Option<Blocked>,
    /// Each reason's count since it opened (for "the most common"), by [`Blocked::ALL`] order;
    /// saved as a map by reason name, so a reason added is not a new layout.
    #[serde(with = "by_blocked")]
    pub reasons: [u32; Blocked::ALL.len()],
    /// ORDERS-SIM-A: its priority dots, 1..=`fauna.settlement.orders.levels` (a save without it
    /// loads at the default normal dots).
    #[serde(default = "normal_dots")]
    pub priority: u8,
    /// ORDERS-SIM-A: how it reached the colony (its drone; a save without it: delivered).
    #[serde(default = "delivered")]
    pub delivery: Delivery,
    /// The drone's launch origin in metres (kept if the store later changes).
    #[serde(default)]
    pub delivery_from: Option<[f64; 3]>,
    /// ORDERS-SIM-A: what last took a colonist off its job, until resumed or retaken.
    #[serde(default)]
    pub interrupted: Option<Interruption>,
    /// ORDERS-SIM-A: the colonists that weighed it and declined, by colonist id.
    #[serde(default)]
    pub refusals: Vec<Refusal>,
    /// STATIONS-A: the station whose post made it (a rack holder's hunt), none for a painted
    /// order. Such an order is its holder's alone: open again, it is removed.
    #[serde(default)]
    pub station: Option<u64>,
    /// BEACONS: the beacon whose growth opened it ([`crate::beacons`]), none for an order of
    /// any other making. A save without it: none.
    #[serde(default)]
    pub beacon: Option<u64>,
    /// PLAN-LAYER: the plan piece whose diff opened it ([`crate::plan`]), none for an order of
    /// any other making. Such an order is the plan's: the plan's sync rewrites, closes and
    /// reopens it as the world and the plan change. A save without it: none.
    #[serde(default)]
    pub plan: Option<u64>,
}

impl Designation {
    /// **A new order** of the placeholder colony, open, made at `since`, with `priority` dots
    /// and its `delivery`.
    pub fn new(id: u64, kind: DesignationKind, since: u64, priority: u8, delivery: Delivery) -> Designation {
        Designation {
            id,
            colony: crate::PLACEHOLDER_COLONY,
            kind,
            status: Status::Open,
            since,
            blocked: None,
            reasons: [0; Blocked::ALL.len()],
            priority,
            delivery,
            delivery_from: None,
            interrupted: None,
            refusals: Vec::new(),
            station: None,
            beacon: None,
            plan: None,
        }
    }

    /// Whether it is open and delivered at `tick`: what a colonist can be offered.
    pub fn offered(&self, tick: u64) -> bool {
        self.status == Status::Open && self.delivery.delivered(tick)
    }

    /// Colonist `by` refused it for `why` at `tick` (the first tick kept while the reason holds).
    pub(crate) fn refuse(&mut self, by: u64, why: Refuse, tick: u64) {
        match self.refusals.binary_search_by_key(&by, |r| r.by) {
            Ok(k) => {
                let r = &mut self.refusals[k];
                if r.why != why {
                    r.why = why;
                    r.since = tick;
                }
                r.last = tick;
            }
            Err(k) => self.refusals.insert(k, Refusal { by, why, since: tick, last: tick }),
        }
    }

    /// Colonist `by` took it: its refusal and any interruption are over.
    pub(crate) fn taken(&mut self, by: u64) {
        self.refusals.retain(|r| r.by != by);
        self.interrupted = None;
    }

    /// Where a drone flies to deliver it, metres: its first cell's or site's centre, its
    /// animal's place (`animal_at`), its blueprint's origin (`origin_of`). `None` with none.
    pub fn place(&self, voxel_m: f64, animal_at: impl Fn(u64) -> Option<[f64; 3]>, origin_of: impl Fn(u64) -> Option<Cell>) -> Option<[f64; 3]> {
        let centre = |c: Cell| [(f64::from(c[0]) + 0.5) * voxel_m, (f64::from(c[1]) + 0.5) * voxel_m, (f64::from(c[2]) + 0.5) * voxel_m];
        match &self.kind {
            DesignationKind::Fell { site, .. } | DesignationKind::Butcher { site, .. } => Some(centre([site.x, site.y, site.z])),
            DesignationKind::Gather { sites } => sites.first().map(|s| centre([s.x, s.y, s.z])),
            DesignationKind::Dig { cells } | DesignationKind::Dump { cells } => cells.first().map(|&c| centre(c)),
            DesignationKind::Hunt { animal } => animal_at(*animal),
            DesignationKind::Build { blueprint } => origin_of(*blueprint).map(centre),
            DesignationKind::Haul { .. } => None,
        }
    }
}

/// **The drone origin** (ORDERS-SIM-A): the colony's first store (lowest id), metres — the one
/// anchor every colony has once it is founded. `None` with no store.
pub fn drone_origin(state: &crate::ColonyState) -> Option<[f64; 3]> {
    state.stores.0.iter().min_by_key(|s| s.id).map(|s| s.at)
}

/// **A drone's delivery** of an order at `place` made at `tick`: from the [`drone_origin`] in a
/// straight line (the short way round the world `wrap`: x, and z on a torus) at `drone_speed_mps`, arriving at the
/// tick it covers the distance (at once with a speed of 0 or below). Failed with no origin or
/// no place.
pub fn drone(state: &crate::ColonyState, place: Option<[f64; 3]>, knobs: &cubarium_voxel_fauna::OrderKnobs, tick: u64, wrap: cubarium_voxel::WrapM) -> Delivery {
    let Some(origin) = drone_origin(state) else { return Delivery::Failed(Undelivered::NoDroneOrigin) };
    let Some(to) = place else { return Delivery::Failed(Undelivered::NoPlace) };
    let speed = knobs.drone_speed_mps;
    if !(speed > 0.0) || !speed.is_finite() {
        return Delivery::Drone { eta: tick };
    }
    // Each wrapping axis the short way round (z on a torus only), as the ring's x always was.
    let short = |d: f64, period: f64| {
        let d = d.abs();
        if period > 0.0 {
            let d = d.rem_euclid(period);
            d.min(period - d)
        } else {
            d
        }
    };
    let dx = short(to[0] - origin[0], wrap.x_m);
    let dz = short(to[2] - origin[2], wrap.z_m);
    let d = (dx * dx + (to[1] - origin[1]).powi(2) + dz * dz).sqrt();
    let ticks = (d / speed * f64::from(cubarium_voxel_fauna::TICK_HZ)).ceil();
    Delivery::Drone { eta: tick.saturating_add(if ticks.is_finite() { ticks.max(0.0) as u64 } else { u64::MAX / 2 }) }
}

impl Designation {
    /// Close missing-target work, retaining its terminal reason for queries and notices.
    pub(crate) fn target_gone(&mut self) {
        if self.status == Status::Done {
            return;
        }
        self.status = Status::Done;
        self.blocked = Some(Blocked::TargetGone);
        let ix = Blocked::ALL.iter().position(|b| *b == Blocked::TargetGone).expect("target gone reason");
        self.reasons[ix] = self.reasons[ix].saturating_add(1);
    }
}

/// **The designations**, sorted by id (resource; saved), and the per-chunk index (derived).
#[derive(Resource, Clone, Debug, Default, Serialize, Deserialize)]
pub struct Designations {
    pub list: Vec<Designation>,
    #[serde(skip)]
    index: BTreeMap<u32, Vec<u64>>,
    #[serde(skip)]
    indexed: bool,
}

impl PartialEq for Designations {
    /// The designations alone (the index is derived).
    fn eq(&self, other: &Designations) -> bool {
        self.list == other.list
    }
}

impl Designations {
    /// Designations sorted by id, the index stale.
    pub fn from_list(list: Vec<Designation>) -> Designations {
        Designations { list, index: BTreeMap::new(), indexed: false }
    }

    /// Designation `id`.
    pub fn get(&self, id: u64) -> Option<&Designation> {
        self.list.binary_search_by_key(&id, |d| d.id).ok().map(|k| &self.list[k])
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Designation> {
        self.list.binary_search_by_key(&id, |d| d.id).ok().map(move |k| &mut self.list[k])
    }

    /// Add `d` (its id above every one held: ids only rise). The index follows.
    pub fn push(&mut self, d: Designation) {
        debug_assert!(self.list.last().is_none_or(|l| l.id < d.id));
        self.list.push(d);
        self.indexed = false;
    }

    /// **Set Dig or Dump designation `id`'s cells** (PLAN-LAYER: a plan piece's diff moves);
    /// the index follows (its anchor may move). Whether it was one.
    pub fn set_cells(&mut self, id: u64, new: Vec<Cell>) -> bool {
        let Some(d) = self.get_mut(id) else { return false };
        match &mut d.kind {
            DesignationKind::Dig { cells } | DesignationKind::Dump { cells } => *cells = new,
            _ => return false,
        }
        self.indexed = false;
        true
    }

    /// Remove designation `id`.
    pub fn remove(&mut self, id: u64) -> Option<Designation> {
        let k = self.list.binary_search_by_key(&id, |d| d.id).ok()?;
        self.indexed = false;
        Some(self.list.remove(k))
    }

    /// The chunk of column `(x, z)`.
    pub fn chunk(width: u32, x: u32, z: u32) -> u32 {
        (z / INDEX_CHUNK) * width.div_ceil(INDEX_CHUNK) + x / INDEX_CHUNK
    }

    /// **The open designations whose anchor lies in the chunks within `r` columns of column
    /// `(x, z)`** (x wrapping round the world `wrap`, z too on a torus, else clipped to its
    /// depth), rising id, plus every open one with no anchor. The index is rebuilt first when
    /// stale.
    pub fn open_near(&mut self, wrap: cubarium_voxel::Wrap, x: u32, z: u32, r: u32) -> Vec<u64> {
        let (width, depth) = (wrap.width, wrap.depth);
        if !self.indexed {
            self.index.clear();
            for d in &self.list {
                if let Some((ax, az)) = d.kind.anchor() {
                    self.index.entry(Self::chunk(width, ax, az)).or_default().push(d.id);
                }
            }
            self.indexed = true;
        }
        let cw = width.div_ceil(INDEX_CHUNK).max(1);
        let cd = depth.div_ceil(INDEX_CHUNK).max(1);
        let rc = r.div_ceil(INDEX_CHUNK) + 1;
        let (cx, cz) = (x / INDEX_CHUNK, z / INDEX_CHUNK);
        let mut chunks = std::collections::BTreeSet::new();
        let span_x = (2 * rc + 1).min(cw);
        for dz in -(rc as i64)..=(rc as i64) {
            let mut zz = i64::from(cz) + dz;
            if wrap.wrap_z {
                // Chunk rows round the torus (a partial last chunk is within the margin `rc`
                // keeps); a row met twice is one entry of the set.
                zz = zz.rem_euclid(i64::from(cd));
            } else if !(0..i64::from(cd)).contains(&zz) {
                continue;
            }
            for k in 0..span_x {
                let xx = (i64::from(cx) - i64::from(rc.min(cw / 2)) + i64::from(k)).rem_euclid(i64::from(cw));
                chunks.insert(zz as u32 * cw + xx as u32);
            }
        }
        let mut out: Vec<u64> = chunks.iter().filter_map(|c| self.index.get(c)).flatten().copied().collect();
        out.extend(self.list.iter().filter(|d| d.kind.anchor().is_none()).map(|d| d.id));
        out.sort_unstable();
        out.dedup();
        out.retain(|id| self.get(*id).is_some_and(|d| d.status == Status::Open));
        out
    }
}
