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
    /// Butcher the carrion pool at `site` (a claim on taking from it, never the carcass).
    Butcher { site: Site },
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
            DesignationKind::Fell { site, .. } | DesignationKind::Butcher { site } => Some((site.x, site.z)),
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
    /// The most common reason nobody took it, once nobody has for `blocked_after_s`.
    pub blocked: Option<Blocked>,
    /// Each reason's count since it opened (for "the most common"), by [`Blocked::ALL`] order;
    /// saved as a map by reason name, so a reason added is not a new layout.
    #[serde(with = "by_blocked")]
    pub reasons: [u32; Blocked::ALL.len()],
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
    /// `(x, z)`** (x wrapping round a ring `width` wide, z clipped to `depth`), rising id, plus
    /// every open one with no anchor. The index is rebuilt first when stale.
    pub fn open_near(&mut self, width: u32, depth: u32, x: u32, z: u32, r: u32) -> Vec<u64> {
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
            let zz = i64::from(cz) + dz;
            if zz < 0 || zz >= i64::from(cd) {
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
