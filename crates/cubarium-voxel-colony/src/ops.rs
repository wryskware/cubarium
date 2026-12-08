//! **Requests, ops and receipts** (colony P1 §2.1.2, §2.10: the transaction rule).
//!
//! Every write the colony makes beyond its claims, the carries and the bodies' held actions is
//! a [`Request`], made at the boundary and committed at the tick's Commit phase
//! (`TickPhase::Commit`, after the barrier and before the clock and the observers). A request
//! becomes an [`Op`]:
//! - a stable id (from [`crate::ColonyIds`]), its colonist and that colonist's job generation;
//! - a canonical cell or site (`x` wrapped), and for a cell op the material it expects;
//! - the stock it moves, **owned by the op while it is pending** ([`Op::stock`]): it moved
//!   into the op when it was requested;
//! - pending until Commit checks it and applies it whole, or rejects it, writing **one**
//!   [`Receipt`].
//!
//! Terrain ops ([`Request::is_terrain`]) wait in [`PendingEdits`], a FIFO by op id, flushed at
//! Commit at most once per `edit_period_s`, under the per-flush caps; one pending op per cell
//! ([`Reject::CellBusy`] at once for a second). The rest commit at the Commit of the tick that
//! requested them, in `(colonist, sequence)` order — which is op-id order.
//!
//! Receipts are read once: a job consumes its op's receipt by op id
//! ([`crate::take_receipt`]); a second read finds nothing. A pending op is never sent again:
//! a retry is a new op.

use std::collections::BTreeMap;

use bevy_ecs::prelude::Resource;
use cubarium_voxel::Material;
use cubarium_voxel_flora::{Site, Taken};
use serde::{Deserialize, Serialize};

use crate::stock::{Cell, Held, LotKey, StockId};

/// **CISTERN-2: where a colonist drinks**: a world cell of free water (a lake's or a stream's
/// edge), or a cistern's inside (its highest water first).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaterAt {
    Cell(Cell),
    Cistern(u64),
}

/// An op's identity ([`crate::ColonyIds`]).
pub type OpId = u64;

/// **Every P1 write the colony asks for** (CONTRACT declares them all; each job slice fills in
/// its own commit arm, `crate::commit`). The stock a request moves comes from the claimant's
/// carry when it says so ([`Request::takes_carry`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Equip { store: u64 },
    DrawCistern { building: u64, want: f64 },
    Stage { building: u64 },
    Make { building: u64 },
    /// Take from stand `stand` (or a face's pool) at `site`: fruit, dead wood (J-GATHER). The
    /// take goes by site and pro rata, after wildlife ate (§2.3.4).
    Take { site: Site, stand: u64 },
    /// Fell stand `stand` (J-WOOD-MEAT, FLORA-TAKE's `fell_stand`).
    Fell { stand: u64 },
    /// Butcher dead body `remains` (J-WOOD-MEAT; REMAINS: its record, by id).
    Butcher { remains: u64 },
    /// Dig `cell` (J-DIG-BUILD): its face's parcel excavated, its material into stock.
    Dig { cell: Cell },
    /// Dump the carried spoil into `cell` (J-DIG-BUILD).
    Dump { cell: Cell },
    /// Build `cell` of `material` for building `blueprint` from its supplied stock
    /// (J-DIG-BUILD).
    Build { cell: Cell, material: Material, blueprint: u64 },
    /// The carry into building `blueprint`'s cell `cell` as its supplied stock (haul).
    Supply { blueprint: u64, cell: Cell },
    /// The carry set down where the colonist stands: a loose item.
    SetDown,
    /// The carry into store `store`, merged into its lot.
    StoreIn { store: u64 },
    /// `want` (the stock's own unit) out of store `store`'s lot `key` into the carry.
    StoreOut { store: u64, key: LotKey, want: f64 },
    /// The colonist fed from store `store`'s lot `key`, at most its stomach's room (§2.5.3).
    Feed { store: u64, key: LotKey },
    /// LATRINE: the colonist goes (`crate::jobs::relieve`): its whole bowel into the soil at
    /// latrine `latrine`'s pit (its origin face; it must be in reach), or at its own face with
    /// `None`.
    Relieve { latrine: Option<u64> },
    /// CISTERN: `want` m³ of free water drawn out of the world's cell `cell` (in reach) into the
    /// carry (`crate::jobs::fetch`): what the cell held, at most `want`, leaves the world's water
    /// and is booked the colony's `water_from_world_m3`.
    Draw { cell: Cell, want: f64 },
    /// CISTERN-2: the water in the carry poured back into the world (`crate::jobs::fetch`): into
    /// cistern `cistern`'s inside, lowest cells first, at most its room (the colonist in reach of
    /// its pouring spot); with `None`, onto the ground where the colonist stands (nowhere to take
    /// it). Booked the colony's `water_to_world_m3`; what does not go in stays in hand.
    Pour { cistern: Option<u64> },
    /// CISTERN-2: the colonist drinks (`crate::jobs::drink`) at most its thirst from `from`: the
    /// world's free water leaves the world and its thirst falls by as much; the body passes the
    /// water on to the air.
    Drink { from: WaterAt },
    /// The carry handed back to the plants at `site` (spoil's parcels, ash; J-DIG-BUILD,
    /// J-CRAFT) through `deposit_recycled`.
    Return { site: Site },
    /// **The generic cell op** ([`crate::request_cell`]; tests, the quick): `cell` from `expect`
    /// to `to`. A solid `expect` becomes a cells stock (with its face's parcel); a solid `to`
    /// takes one cell of it from the op's stock.
    Cell { cell: Cell, expect: Material, to: Material },
}

impl Request {
    /// Whether it writes terrain: it waits for the flush ([`PendingEdits`]).
    pub fn is_terrain(&self) -> bool {
        matches!(self, Request::Dig { .. } | Request::Dump { .. } | Request::Build { .. } | Request::Cell { .. })
    }

    /// Its cell, for a cell op.
    pub fn cell(&self) -> Option<Cell> {
        match self {
            Request::Dig { cell } | Request::Dump { cell } | Request::Build { cell, .. } | Request::Cell { cell, .. } => Some(*cell),
            _ => None,
        }
    }

    /// Whether it moves the claimant's carry into the op when requested.
    pub fn takes_carry(&self) -> bool {
        matches!(self, Request::Stage { .. } | Request::Supply { .. } | Request::SetDown | Request::StoreIn { .. } | Request::Dump { .. } | Request::Return { .. })
    }

    pub fn name(&self) -> &'static str {
        match self {
            Request::Equip { .. } => "equip",
            Request::Stage { .. } => "stage",
            Request::Make { .. } => "make",
            Request::DrawCistern { .. } => "draw_cistern",
            Request::Take { .. } => "take",
            Request::Fell { .. } => "fell",
            Request::Butcher { .. } => "butcher",
            Request::Dig { .. } => "dig",
            Request::Dump { .. } => "dump",
            Request::Build { .. } => "build",
            Request::Supply { .. } => "supply",
            Request::SetDown => "set_down",
            Request::StoreIn { .. } => "store_in",
            Request::StoreOut { .. } => "store_out",
            Request::Feed { .. } => "feed",
            Request::Return { .. } => "return",
            Request::Relieve { .. } => "relieve",
            Request::Cell { .. } => "cell",
            Request::Draw { .. } => "draw",
            Request::Pour { .. } => "pour",
            Request::Drink { .. } => "drink",
        }
    }
}

/// **A pending op** (module note).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Op {
    pub id: OpId,
    /// The colonist that asked (its animal id), `None` for a dev op.
    pub colonist: Option<u64>,
    /// That colonist's job generation when it asked: a commit for a job it no longer holds is
    /// refused ([`Reject::StaleJob`]).
    pub generation: u32,
    pub request: Request,
    /// Where it is, metres: where a returned stock is set down.
    pub at: [f64; 3],
    /// The stock it moves, its owner while pending.
    pub stock: Option<Held>,
    /// The tick it was asked for.
    pub tick: u64,
    /// The tick an occupant first deferred it ([`Reject::Occupied`] once `occupied_retry_s`
    /// has passed since).
    pub deferred_since: Option<u64>,
}

/// What a committed op moved, in each currency.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Amounts {
    pub taken: Taken,
    /// Cells it took out of the world (positive) or set in (negative).
    pub cells: i64,
    pub m3: f64,
    /// The stock its result became (a carry, a loose item, a lot), if any.
    pub stock: Option<StockId>,
}

/// Why an op was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reject {
    /// Its job's commit is not implemented yet (a stub: a later slice's).
    Unsupported,
    /// Another op is pending on its cell.
    CellBusy,
    /// Its cell is out of the world.
    OutOfRange,
    /// Its cell no longer holds the material it expected.
    MaterialChanged,
    /// An animal stood in the cell past `occupied_retry_s`.
    Occupied,
    /// The cell it would fill holds standing water.
    Flooded,
    /// Its colonist no longer stands.
    ClaimantGone,
    /// Its colonist's job changed since it asked.
    StaleJob,
    /// Its colonist is out of reach of the target.
    OutOfReach,
    /// The target (a store, a lot, a blueprint, a stand) is gone.
    TargetGone,
    /// No room: a store's capacity, a carry already holding another kind, a full stomach.
    NoRoom,
    /// Nothing to feed on (no lot, or a lot no gut takes).
    NotFood,
    /// It had no stock to move, or the wrong kind.
    WrongStock,
    /// Cancelled before it committed.
    Cancelled,
    /// The plants refused a return.
    Refused,
}

/// How an op ended.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Committed(Amounts),
    Rejected(Reject),
}

/// **An op's one receipt**, unread until its job (or a dev reader) consumes it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub op: OpId,
    pub colonist: Option<u64>,
    /// The tick it committed or was refused.
    pub tick: u64,
    pub outcome: Outcome,
}

/// **The pending ops**, by id (resource; saved).
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ops(pub BTreeMap<OpId, Op>);

/// **The unread receipts**, by op id (resource; saved).
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Receipts(pub BTreeMap<OpId, Receipt>);

/// **The terrain queue** (§2.1.4): the terrain ops waiting for a flush, FIFO by op id, one per
/// cell, and the flush clock (resource; saved).
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PendingEdits {
    /// The waiting terrain ops, rising op id (the flush order).
    pub queue: Vec<OpId>,
    /// The cell each waiting op holds ([`Reject::CellBusy`]).
    pub by_cell: BTreeMap<Cell, OpId>,
    /// The next tick on the edit period's phase (`cubarium_voxel::cadence::COLONY_FLUSH`).
    /// Saved for backlog reporting; Commit checks the world's tick against the configured
    /// period's phase, including after idle gaps.
    pub next_flush_tick: u64,
}

impl PendingEdits {
    /// Ops waiting, and the cells they hold.
    pub fn backlog(&self) -> usize {
        self.queue.len()
    }
}

/// **This tick's non-terrain ops**, in the order asked (op-id order): what the Commit drains.
/// Empty between ticks; session state (a save sees none).
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct ColonyRequests(pub Vec<OpId>);

/// What the last Commit did (session state, not saved).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommitPass {
    /// Commits run in this session.
    pub runs: u64,
    /// Ops it committed and refused.
    pub committed: u32,
    pub rejected: u32,
    /// Whether it flushed the terrain queue, and the cells and chunks it wrote.
    pub flushed: bool,
    pub cells: u32,
    pub chunks: u32,
    /// Terrain ops it deferred for an occupant.
    pub deferred: u32,
    /// The terrain queue after it.
    pub backlog: u32,
}
