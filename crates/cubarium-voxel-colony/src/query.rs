//! **The colony's API shapes** (colony P1 §2.7.3–4; Astra 21): the serde types for
//! `edit({"colony": …})` and the replies to `query("colony")` and `query("colonist", {id})`,
//! frozen here so UI-SHELL's gdscript and SESSION-COLONY's Rust read the same fixture files
//! (`examples/colony_fixtures.rs` writes them from these types).
//!
//! **The drag payload**: `{"colony": {"op": "designate", "kind": …, "box": {"x": [x0, len],
//! "y": [y0, y1], "z": [z0, len]}, "layer": "top" | "slice", "face": [nx, ny, nz]}}`.
//! - `x` and `z` are canonical intervals, a start (in `0..width`, `0..depth`) and a length
//!   (≥ 1): `x` wraps on every world and `z` on a torus, so a box across either seam is one
//!   box; on a ring `z` never crosses (`z0 + len <= depth`). One format for every world
//!   (WRAP-APP, 2026-10-23: `z` was `[z0, z1]`). `y` is inclusive bounds;
//! - `layer` is explicit: the top face under the box (`top`), or a slice at the picked height
//!   (`slice`, `y0 == y1`);
//! - `face` is the picked face's normal: where a build goes when it is placed on a face.

use serde::{Deserialize, Serialize};

use crate::buildings::BuildingKind;
use crate::stock::Item;

/// The envelope: `{"colony": <op>}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditEnvelope {
    pub colony: ColonyEdit,
}

/// **A colony edit** (its `op` tag).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ColonyEdit {
    /// Set a "make N" order at a grill or workbench (CRAFT-SIM: replacing any order).
    Craft { building: u64, count: u32 },
    /// CRAFT-SIM: set a "keep N in the store" order at a grill or workbench, replacing any order.
    CraftKeep { building: u64, count: u32 },
    /// CRAFT-SIM: clear a grill's or workbench's order (`crate::jobs::craft::cancel`).
    CraftCancel { building: u64 },
    /// A designation from a drag or a click.
    Designate {
        kind: DesignateKind,
        #[serde(rename = "box")]
        bounds: BoxSel,
        layer: Layer,
        face: [i8; 3],
        /// ORDERS-SIM-A: its priority dots (normal when absent; held to the levels).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<u8>,
        /// ORDERS-SIM-A, dev/test: open at once, no drone flight.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        instant: bool,
    },
    /// Paint picked cells with one brush job; radius is horizontal cells, x wrapped.
    Paint {
        kind: BrushKind,
        at: Vec<[i64; 3]>,
        radius: f64,
        animals: Vec<u64>,
        /// PICK-STAND: the plant stand ids under the cursor during the stroke (`free_pick`'s
        /// `stand`), so a stroke on a tree's crown reaches that tree; fell and gather take
        /// them by their own filters, hunt ignores them. Absent: none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        stands: Vec<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<u8>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        instant: bool,
    },
    /// ORDERS-SIM-A: set designation `id`'s priority dots (held to the levels).
    Priority { id: u64, dots: u8 },
    /// Cancel designation (or blueprint) `id`.
    Cancel { id: u64 },
    /// Place a blueprint of `kind` with its origin at `at` (a cell), on the picked face; a
    /// shelter's walls of `wall` (WALL-MATERIALS: timber, stone or earth; none: the knob
    /// `dig.shelter_wall`). PLAN-VIEW: its Build orders at `priority` dots (normal when
    /// absent; held to the levels), set as they open.
    Blueprint {
        kind: BuildingKind,
        at: [i64; 3],
        face: [i8; 3],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wall: Option<cubarium_voxel_fauna::settlement::WallMaterial>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<u8>,
    },
    /// Dev: land `n` colonists round `at` (metres), with their store and its provisions
    /// (LANDING-PROVISIONS); none: the landing party knob (`fauna.settlement.landing.party`).
    Spawn {
        at: [f64; 3],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        n: Option<u32>,
    },
    /// SUMMON-READY: land the landing party (`fauna.settlement.landing.party`), with its store
    /// and provisions, at the site the readiness check (`crate::readiness`) judged best;
    /// refused, with the check's words, while the world is not ready. `ages` (SUMMON-AGES):
    /// the party's ages, `"young"` (young adults, every one a full life) or `"mixed"` (a
    /// steady population's ages); absent: young.
    Summon {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ages: Option<cubarium_voxel_fauna::ArrivalAge>,
    },
    /// Dev: grant an unlock (no research in P1).
    Unlock { what: String },
    /// **BEACONS: place a beacon** (`crate::beacons`): ongoing `kind` work round cell `at`
    /// within `radius` horizontal cells (x wrapped, z on a torus), keeping `crew` of its orders
    /// open or taken (none: `fauna.settlement.beacons.crew`), until `until` (none: until
    /// removed), its orders at `priority` dots (normal when absent). A drone flies it out like a
    /// painted order; `instant` (dev/test) opens it at once. Removed by `cancel` with its id.
    Beacon {
        kind: BrushKind,
        at: [i64; 3],
        radius: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        crew: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<crate::beacons::Until>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<u8>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        instant: bool,
    },
    /// BEACONS: set beacon `id`'s radius, crew, until (`"never"` clears it) or priority dots;
    /// what is absent stays.
    BeaconSet {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        radius: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        crew: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<UntilSet>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<u8>,
    },
    /// BEACONS: move beacon `id` to cell `at` (a drone flies it there; `instant` at once); its
    /// open untaken orders close, taken ones run to their end.
    BeaconMove {
        id: u64,
        at: [i64; 3],
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        instant: bool,
    },
    /// **PLAN-LAYER: plan cells as `target`** (`crate::plan`): every cell of the box (all its
    /// rows, `y` inclusive) and of `cells`, at `priority` dots (normal when absent). No drone:
    /// the plan's diff opens at once. Bedrock cells are skipped. `count`: cells planned; `ids`:
    /// the orders opened.
    Plan {
        #[serde(rename = "box", default, skip_serializing_if = "Option::is_none")]
        bounds: Option<BoxSel>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cells: Vec<[i64; 3]>,
        target: crate::plan::PlanTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<u8>,
    },
    /// PLAN-LAYER: clear the box's and `cells`' planned cells from the plan; their open work
    /// goes at once (built fills stay built). `count`: cells cleared.
    PlanClear {
        #[serde(rename = "box", default, skip_serializing_if = "Option::is_none")]
        bounds: Option<BoxSel>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cells: Vec<[i64; 3]>,
    },
    /// PLAN-LAYER: set the dots of the box's and `cells`' planned cells (held to the levels).
    /// `count`: cells re-dotted.
    PlanPriority {
        #[serde(rename = "box", default, skip_serializing_if = "Option::is_none")]
        bounds: Option<BoxSel>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cells: Vec<[i64; 3]>,
        dots: u8,
    },
    /// **DIRT-PILE: place a covered dirt pile** (`crate::pile::place_at`) with its footprint
    /// centred on the column of cell `at` (`y` ignored: it sits on the column's surface); refused
    /// unless the footprint is clear, flat and dry. Its id.
    Pile { at: [i64; 3] },
}

/// **PLAN-LAYER: the cells a plan edit names**: every cell of `bounds` (its columns, x wrapped,
/// z on a torus, and every row of its `y`) and of `cells` (each inside the world `wrap`, `height`
/// rows), each once in cell order; refused over `max` cells (before the box is walked).
pub fn plan_cells(bounds: Option<&BoxSel>, cells: &[[i64; 3]], wrap: cubarium_voxel::Wrap, height: u32, max: u32) -> Result<Vec<crate::stock::Cell>, String> {
    let mut out: Vec<crate::stock::Cell> = Vec::new();
    if let Some(b) = bounds {
        let region = b.region(wrap, height)?;
        let rows = u64::from(region.y.1 - region.y.0) + 1;
        let volume = u64::from(region.x.len) * u64::from(region.z.len) * rows;
        if volume + cells.len() as u64 > u64::from(max) {
            return Err(format!("a plan edit of {volume} cells is over plan.edit_max_cells ({max})"));
        }
        region.for_each_col(|x, z| {
            for y in region.y.0..=region.y.1 {
                out.push([x, y, z]);
            }
        });
    }
    if out.len() + cells.len() > max as usize {
        return Err(format!("a plan edit of {} cells is over plan.edit_max_cells ({max})", out.len() + cells.len()));
    }
    for c in cells {
        if c[0] < 0 || c[0] >= i64::from(wrap.width) || c[1] < 0 || c[1] >= i64::from(height) || c[2] < 0 || c[2] >= i64::from(wrap.depth) {
            return Err(format!("plan cell {c:?} is outside the world"));
        }
        out.push([c[0] as u32, c[1] as u32, c[2] as u32]);
    }
    if out.is_empty() {
        return Err("a plan edit names no cells".into());
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// **BEACONS: a beacon's until as `beacon_set` takes it**: a stop condition, or `"never"` to
/// clear it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum UntilSet {
    Never,
    Stored { item: Item, items: f64 },
    Done(u32),
}

impl UntilSet {
    /// The beacon's until it sets (none for `never`).
    pub fn until(self) -> Option<crate::beacons::Until> {
        match self {
            UntilSet::Never => None,
            UntilSet::Stored { item, items } => Some(crate::beacons::Until::Stored { item, items }),
            UntilSet::Done(n) => Some(crate::beacons::Until::Done(n)),
        }
    }
}

/// What a designate tool orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignateKind {
    Fell,
    Gather,
    Hunt,
    Dig,
    Dump,
}

/// The P1 brush's fixed verb order: fell, gather, hunt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrushKind {
    Fell,
    Gather,
    Hunt,
}

/// The picked target's kind, even when it currently offers no brush job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrushTarget {
    Stand,
    Vine,
    Animal,
    Ground,
    None,
}

/// `query("jobs_at", {cell: [x,y,z], animal: id or -1})`; PICK-STAND adds the optional
/// `stand` (a stand id or −1, `free_pick`'s `stand`) and `face` (`free_pick`'s face number,
/// or −1), so a crown pick names its tree and a wall pick its vine face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JobsAtReply {
    pub jobs: Vec<BrushKind>,
    pub target: BrushTarget,
    /// Display name used by the field guide, when a species is present.
    pub species: Option<String>,
    /// MYC-DRAW: the glowcap troop the pick named (its species `glowcap`, target `stand`);
    /// absent for anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub troop: Option<TroopPick>,
}

/// MYC-DRAW: **a picked glowcap troop**: its network, the caps it shows and their mass, and
/// the network's health, its mycelium over what its ground can carry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TroopPick {
    /// The network's id.
    pub net: u32,
    /// The caps standing (drawn) now.
    pub caps: u32,
    /// The caps' mass, kg.
    pub cap_kg: f64,
    /// The network's mycelium, kg, and its faces' capacity, kg, at its last closed cycle.
    pub mass_kg: f64,
    pub capacity_kg: f64,
    /// `mass_kg / capacity_kg` (0 with no capacity).
    pub health: f64,
}

/// **A box of cells** (module note): `x = [x0, len]` and `z = [z0, len]` canonical intervals
/// (x wrapping, z wrapping on a torus), `y` inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoxSel {
    pub x: [i64; 2],
    pub y: [i64; 2],
    pub z: [i64; 2],
}

/// One axis of [`BoxSel::from_corners`]: `[start, len]` from picks `a` and `b` on an axis of
/// `n` cells, the shorter way round when it wraps (ties forward from `a`), their bounds when it
/// does not.
fn interval(a: i64, b: i64, n: i64, wraps: bool) -> [i64; 2] {
    let n = n.max(1);
    if !wraps {
        return [a.min(b), (a - b).abs() + 1];
    }
    let (a, b) = (a.rem_euclid(n), b.rem_euclid(n));
    let fwd = (b - a).rem_euclid(n);
    let (start, len) = if fwd <= n - fwd { (a, fwd + 1) } else { (b, n - fwd + 1) };
    [start, len.min(n)]
}

impl BoxSel {
    /// The box from two picked cells `a` and `b` in the world `wrap`: x the shorter way round
    /// from `a` to `b` (so a drag across the seam is one box), z the same on a torus and their
    /// bounds on a ring, y their bounds.
    pub fn from_corners(a: [i64; 3], b: [i64; 3], wrap: cubarium_voxel::Wrap) -> BoxSel {
        BoxSel {
            x: interval(a[0], b[0], i64::from(wrap.width), true),
            y: [a[1].min(b[1]), a[1].max(b[1])],
            z: interval(a[2], b[2], i64::from(wrap.depth), wrap.wrap_z),
        }
    }

    /// **The box as a [`Region`](cubarium_voxel::Region) of the world `wrap`, `height` rows
    /// tall**: its intervals checked canonical (a start inside the axis, a length of 1 up to the
    /// axis; on a ring's z, no crossing of the walls) and its rows inside.
    pub fn region(&self, wrap: cubarium_voxel::Wrap, height: u32) -> Result<cubarium_voxel::Region, String> {
        use cubarium_voxel::Span;
        self.validate()?;
        let axis = |v: [i64; 2], n: u32, wraps: bool, name: &str| -> Result<Span, String> {
            let n64 = i64::from(n);
            if v[0] < 0 || v[0] >= n64 || v[1] > n64 || (!wraps && v[0] + v[1] > n64) {
                return Err(format!("box {name} interval {v:?} is outside the world or not canonical"));
            }
            Ok(Span { start: v[0] as u32, len: v[1] as u32, n, wraps })
        };
        let x = axis(self.x, wrap.width, true, "x")?;
        let z = axis(self.z, wrap.depth, wrap.wrap_z, "z")?;
        if self.y[0] < 0 || self.y[1] >= i64::from(height) {
            return Err(format!("box y {:?} is outside the world", self.y));
        }
        Ok(cubarium_voxel::Region { x, y: (self.y[0] as u32, self.y[1] as u32), z })
    }

    /// Every column `(x, z)` in it, canonical, x fastest (z outer), each once; nothing for a
    /// box [`Self::region`] refuses.
    pub fn columns(&self, wrap: cubarium_voxel::Wrap) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        if let Ok(r) = self.region(wrap, u32::MAX) {
            r.for_each_col(|x, z| out.push((x, z)));
        }
        out
    }

    /// Its rules: lengths of at least one, y bounds in order.
    pub fn validate(&self) -> Result<(), String> {
        if self.x[1] < 1 {
            return Err(format!("box x length {} is below 1", self.x[1]));
        }
        if self.z[1] < 1 {
            return Err(format!("box z length {} is below 1", self.z[1]));
        }
        if self.y[0] > self.y[1] {
            return Err(format!("box bounds out of order: y {:?}", self.y));
        }
        Ok(())
    }
}

/// Which cells of a box a designation takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    /// The top face under each column of the box.
    Top,
    /// The cells at the picked height (`y0 == y1`).
    Slice,
}

/// The reply to an edit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditReply {
    pub ok: bool,
    /// The new record's id (a designation, a blueprint, the first colonist).
    pub id: Option<u64>,
    /// How many records it made (cells designated, colonists spawned).
    pub count: u32,
    /// Every designation made by this edit, in creation order.
    #[serde(default)]
    pub ids: Vec<u64>,
    pub error: Option<String>,
}

/// A stock as the UI shows it: its item and item units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StockRow {
    pub id: u64,
    pub item: Item,
    pub items: f64,
}

/// One colonist in `query("colony")`, and the head of `query("colonist", {id})`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColonistRow {
    pub id: u64,
    /// Its job kind and phase (`crate::jobs::JobKind::name`, `Phase::name`).
    pub job: String,
    pub phase: String,
    /// Why its job stopped, if it did (`Blocked::name`): the **impossible** case.
    pub blocked: Option<String>,
    pub carry: Option<StockRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equipped: Option<StockRow>,
    pub hunger: f64,
    pub rest: f64,
    pub fear: f64,
    /// Metres.
    pub at: [f64; 3],
    /// ORDERS-SIM-A **interrupted**: what last took it off an order's job (the newest), until
    /// it resumes or the order is taken again.
    pub interrupted: Option<InterruptRow>,
    /// ORDERS-SIM-A **refused**: the open orders it weighed and declined, by order id.
    pub refused: Vec<RefusalRow>,
    /// DIRT-PILE: what its job is doing at a pile, when it is (`crate::pile::doing`):
    /// `"piling"` (carrying spoil to a pile cell) or `"taking"` (taking a cell off a pile).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// LATRINE: its urge to go in `[0, 1]` (1 due; `crate::Urge::level`).
    #[serde(default)]
    pub relieve: f64,
    /// LATRINE: the last time it went: `how` (`latrine`, `away`, `here`, `accident`) and the tick.
    #[serde(default)]
    pub relieved: Option<ReliefRow>,
}

/// LATRINE: one time a colonist went ([`crate::Relief`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReliefRow {
    pub how: String,
    pub tick: u64,
}

impl ReliefRow {
    pub fn of(r: crate::Relief) -> ReliefRow {
        ReliefRow { how: r.how.name().into(), tick: r.tick }
    }
}

/// One designation in `query("colony")`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DesignationRow {
    pub id: u64,
    /// Metres, from Designation::place; hunts follow their live target.
    pub at: Option<[f64; 3]>,
    pub kind: String,
    pub status: String,
    /// The colonist working it.
    pub by: Option<u64>,
    pub cells: u32,
    /// The **impossible** case: its blocked reason (`Blocked::name`).
    pub blocked: Option<String>,
    /// ORDERS-SIM-A: its priority dots.
    pub priority: u8,
    /// ORDERS-SIM-A **not delivered**: its drone en route (with its arrival) or failed.
    pub not_delivered: Option<NotDeliveredRow>,
    /// ORDERS-SIM-A **interrupted**: what took its colonist off its job.
    pub interrupted: Option<InterruptRow>,
    /// ORDERS-SIM-A **refused**: who declined it, why, when; by colonist id.
    pub refused: Vec<RefusalRow>,
    /// BEACONS: the beacon that opened it (absent: none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beacon: Option<u64>,    /// PLAN-LAYER: the plan piece whose diff opened it (absent: none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<u64>,
}

/// ORDERS-SIM-A: an order not yet delivered: `reason` is `en_route` (its drone flying, arriving
/// at `eta_tick`, `eta_s` seconds from the query) or why it never will be
/// (`crate::designate::Undelivered::name`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NotDeliveredRow {
    pub reason: String,
    pub eta_tick: Option<u64>,
    pub eta_s: Option<f64>,
    /// Drone launch origin in metres; null when no origin exists.
    pub from: Option<[f64; 3]>,
    pub launched_tick: u64,
}

/// ORDERS-SIM-A: an order's interruption: colonist `by` was taken off order `designation` by
/// `cause` (`fled`, `ate`, `slept`) at tick `since`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InterruptRow {
    pub designation: u64,
    pub by: u64,
    pub cause: String,
    pub since: u64,
}

/// ORDERS-SIM-A: colonist `by` declined order `designation` for `why` (`danger`, `hunger`,
/// `tired`), first at tick `since` for that reason, last at `last`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefusalRow {
    pub designation: u64,
    pub by: u64,
    pub why: String,
    pub since: u64,
    pub last: u64,
}

/// ORDERS-SIM-A: designation `d`'s **not delivered** row at `tick`, when it is not.
pub fn not_delivered(d: &crate::Designation, tick: u64) -> Option<NotDeliveredRow> {
    not_delivered_of(d.delivery, d.delivery_from, d.since, tick)
}

/// The **not delivered** row at `tick` of a `delivery` launched from `from` at tick `since`
/// (an order's, a beacon's), when it is not delivered.
pub fn not_delivered_of(delivery: crate::Delivery, from: Option<[f64; 3]>, since: u64, tick: u64) -> Option<NotDeliveredRow> {
    match delivery {
        crate::Delivery::Instant => None,
        crate::Delivery::Drone { eta } if tick >= eta => None,
        crate::Delivery::Drone { eta } => Some(NotDeliveredRow {
            reason: "en_route".into(),
            from,
            launched_tick: since,
            eta_tick: Some(eta),
            eta_s: Some((eta - tick) as f64 / f64::from(cubarium_voxel_fauna::TICK_HZ)),
        }),
        crate::Delivery::Failed(why) => Some(NotDeliveredRow { reason: why.name().into(), eta_tick: None, eta_s: None, from, launched_tick: since }),
    }
}

/// ORDERS-SIM-A: designation `d`'s **interrupted** row (none once done).
pub fn interrupted(d: &crate::Designation) -> Option<InterruptRow> {
    let i = d.interrupted.filter(|_| d.status != crate::Status::Done)?;
    Some(InterruptRow { designation: d.id, by: i.by, cause: i.cause.name().into(), since: i.since })
}

/// ORDERS-SIM-A: designation `d`'s **refused** rows, by colonist (none once done).
pub fn refused(d: &crate::Designation) -> Vec<RefusalRow> {
    if d.status == crate::Status::Done {
        return Vec::new();
    }
    d.refusals.iter().map(|r| RefusalRow { designation: d.id, by: r.by, why: r.why.name().into(), since: r.since, last: r.last }).collect()
}

/// ORDERS-SIM-A: colonist `id`'s **interrupted** row (its newest) and **refused** rows (by order
/// id), from the orders in `state`.
pub fn colonist_offers(state: &crate::ColonyState, id: u64) -> (Option<InterruptRow>, Vec<RefusalRow>) {
    let mut last: Option<InterruptRow> = None;
    let mut refusals = Vec::new();
    for d in &state.designations.list {
        if let Some(i) = interrupted(d).filter(|i| i.by == id)
            && last.as_ref().is_none_or(|l| (i.since, i.designation) > (l.since, l.designation))
        {
            last = Some(i);
        }
        refusals.extend(refused(d).into_iter().filter(|r| r.by == id));
    }
    (last, refusals)
}

/// One store in `query("colony")`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoreRow {
    pub id: u64,
    pub building: u64,
    pub capacity: f64,
    pub held_items: f64,
    pub lots: Vec<StockRow>,
}

/// The terrain queue in `query("colony")`: ops and cells waiting to commit.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Backlog {
    pub ops: u32,
    pub next_flush_tick: u64,
}

/// Priority dot controls, from the running world's order knobs.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrderLevels {
    pub levels: u8,
    pub normal: u8,
}

/// **STATIONS-A: one station in `query("colony")`**: its building and place, whether its need is
/// unmet (its posts open), its dial and what the stores hold against it (organic units of meat),
/// and its posts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StationRow {
    pub id: u64,
    /// Its kind's name (`hunters_rack`).
    pub kind: String,
    pub building: u64,
    pub level: u32,
    /// Its building's origin face, metres.
    pub at: [f64; 3],
    /// Its building is built.
    pub built: bool,
    pub open: bool,
    /// The dial, organic units of meat, and the meat the stores hold.
    pub keep: f64,
    pub meat: f64,
    pub posts: Vec<PostRow>,
}

/// One post of a [`StationRow`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PostRow {
    pub holder: Option<u64>,
    /// The colonist holding its kit (none: on the rack).
    pub kit: Option<u64>,
    /// Who last took it and why (`PickWhy`'s name).
    pub taken_by: Option<u64>,
    pub taken_why: Option<String>,
    /// Who last left it and why (`LeftWhy`'s name).
    pub left_by: Option<u64>,
    pub left_why: Option<String>,
    /// HUNT-PARTY: the party mustering for its holder, if any.
    #[serde(default)]
    pub muster: Option<MusterRow>,
    /// HUNT-PARTY: the latest party whose muster ended, and how (`PartyEnd`'s name).
    #[serde(default)]
    pub party: Option<PartyRow>,
}

/// **HUNT-PARTY: a mustering party's row**: its id, quarry, seats, leader and the colonists
/// holding seats (the leader first, then by seat), and the game seconds it has mustered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusterRow {
    pub id: u64,
    pub quarry: u64,
    pub seats: u32,
    pub leader: u64,
    pub members: Vec<u64>,
    pub mustered_s: f64,
}

/// **HUNT-PARTY: an ended party's row**: its id, quarry, seats, members and how it ended.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartyRow {
    pub id: u64,
    pub quarry: u64,
    pub seats: u32,
    pub members: Vec<u64>,
    pub end: String,
}

/// **`query("colony")`'s reply.**
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColonyReply {
    pub orders: OrderLevels,
    pub colonists: Vec<ColonistRow>,
    pub designations: Vec<DesignationRow>,
    pub stores: Vec<StoreRow>,
    pub loose: Vec<StockRow>,
    pub backlog: Backlog,
    /// STATIONS-A: the stations (none: an older reply).
    #[serde(default)]
    pub stations: Vec<StationRow>,
    /// BEACONS: the beacons (absent: none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beacons: Vec<BeaconRow>,    /// PLAN-LAYER: the plan's pieces, their counts per state (absent: no plan). Their cells
    /// come from `query("plan")`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<PlanPieceRow>,
    /// DIRT-PILE: the covered dirt piles (absent: none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub piles: Vec<crate::pile::PileRow>,
    /// CRAFT-SIM: one row per crafting building, built or not (absent: none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crafting: Vec<CraftingRow>,
    /// GOAL-LINE: the staged goals (absent: an older reply).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<GoalRow>,
}

/// **CRAFT-SIM: one crafting building in `query("colony")`** (the colony window's contract,
/// `crate::jobs::craft::rows`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CraftingRow {
    /// The building id.
    pub id: u64,
    /// `grill` or `workbench`.
    pub kind: String,
    pub built: bool,
    pub recipes: Vec<RecipeRow>,
    pub order: Option<CraftOrderRow>,
    /// The one being made now.
    pub making: Option<MakingRow>,
    /// Why its order waits: `no_meat`, `no_wood`, `no_water`, `no_stone`, `nobody_free`,
    /// `store_full`.
    pub waiting: Option<String>,
    /// Items already brought for the current one (`Item::name`).
    pub inputs_held: Vec<String>,
}

/// CRAFT-SIM: one recipe: its product's key (`meal`, `spear`), game minutes of a colonist's work
/// for one, and what one takes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecipeRow {
    pub key: String,
    pub work_min: f64,
    pub takes: Vec<TakeRow>,
}

/// CRAFT-SIM: what a recipe takes of one item (`Item::name`), in `unit`: `item`, `l`, `cell`,
/// `sheet` or `piece`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TakeRow {
    pub item: String,
    pub amount: f64,
    pub unit: String,
}

/// CRAFT-SIM: a building's order: `mode` `make` or `keep`, its N, how many were made since it
/// was set, and `remaining` (make: still to make; keep: how many short of N the stores are now).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CraftOrderRow {
    pub recipe: String,
    pub mode: String,
    pub count: u32,
    pub made: u32,
    pub remaining: u32,
}

/// CRAFT-SIM: the colonist making one and how far along, `0..1`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MakingRow {
    pub colonist: u64,
    pub progress: f64,
}

/// **CRAFT-SIM: `query("building_at", {cell})`'s reply** when a building's footprint holds the
/// cell (`crate::jobs::craft::building_at`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BuildingAtReply {
    pub id: u64,
    pub kind: String,
    /// It takes crafting orders (a grill or workbench).
    pub crafting: bool,
    /// It is a store.
    pub store: bool,
}

/// **GOAL-LINE: the staged goals in `query("colony")`** (`crate::goals`): how many are done in
/// order, the one shown now by name (`crate::goals::Goal::name`; none once all five are done),
/// and whether the goals have seen the colony's colonists yet (before the landing nothing is
/// shown).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GoalRow {
    pub done: u8,
    pub current: Option<String>,
    pub started: bool,
}

/// [`GoalRow`] of `state`'s goals.
pub fn goal_row(state: &crate::ColonyState) -> GoalRow {
    let g = state.goals;
    GoalRow { done: g.done, current: g.current().map(|c| c.name().to_string()), started: g.started() }
}

/// **PLAN-LAYER: one plan piece in `query("colony")` and `query("plan")`** (`crate::plan`): its
/// tile and the index chunk of its first cell, its cells counted by state (`crate::plan::cell_state`:
/// `dig`, `fill`, `working`, `done`, and `blocked` by why), the orders its diff opened (each
/// naming it) and its plan building.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanPieceRow {
    pub id: u64,
    pub tile: [u32; 2],
    pub chunk: u32,
    pub cells: u32,
    pub dig: u32,
    pub fill: u32,
    pub working: u32,
    pub done: u32,
    /// Blocked cells by why.
    pub blocked: std::collections::BTreeMap<String, u32>,
    pub orders: Vec<u64>,
    pub building: Option<u64>,
    /// PLAN-VIEW: where its tag goes, in cells: its cells' mean column, centred, over its top
    /// cell (`[x̄ + 0.5, top + 1, z̄ + 0.5]`).
    #[serde(default)]
    pub centre: [f64; 3],
    /// PLAN-VIEW: what it fills with (its last fill cell's target); none: it is all dig.
    #[serde(default)]
    pub material: Option<crate::plan::PlanTarget>,
    /// PLAN-VIEW: its highest dots.
    #[serde(default)]
    pub priority: u8,
}

/// PLAN-LAYER: one planned cell in `query("plan")`: its target, dots, state and why (blocked).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanCellRow {
    pub cell: [u32; 3],
    pub target: crate::plan::PlanTarget,
    pub priority: u8,
    pub piece: u64,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// PLAN-LAYER: the planned cells of one index chunk (`crate::designate::INDEX_CHUNK` columns,
/// `Designations::chunk`), in cell order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanChunkRow {
    pub chunk: u32,
    pub cells: Vec<PlanCellRow>,
}

/// **PLAN-LAYER: `query("plan", {chunks?: [n…]})`'s reply**: every piece's row, and the planned
/// cells, sparse, by index chunk (only the chunks asked for, when given).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanReply {
    pub pieces: Vec<PlanPieceRow>,
    pub chunks: Vec<PlanChunkRow>,
}

/// **PLAN-LAYER: the plan's rows** from `state` against `world`: every piece's counts and, when
/// `cells`, the planned cells by chunk (only `only`'s chunks when given). `job_blocked` reads a
/// working colonist's stopped job's reason.
pub fn plan_rows(state: &crate::ColonyState, world: &cubarium_voxel::VoxelView<'_>, job_blocked: &dyn Fn(u64) -> Option<crate::Blocked>, cells: bool, only: Option<&[u32]>) -> PlanReply {
    let width = world.config.width;
    let spoil = crate::plan::spoil_coming(state, world);
    let orders = crate::plan::PlanOrders::of(state);
    let mut pieces = Vec::new();
    let mut chunks: std::collections::BTreeMap<u32, Vec<PlanCellRow>> = std::collections::BTreeMap::new();
    for p in &state.plan.pieces {
        let mut row = PlanPieceRow {
            id: p.id,
            tile: p.tile,
            chunk: p.cells.first().map_or(0, |c| crate::Designations::chunk(width, c.cell[0], c.cell[2])),
            cells: p.cells.len() as u32,
            dig: 0,
            fill: 0,
            working: 0,
            done: 0,
            blocked: Default::default(),
            orders: state.designations.list.iter().filter(|d| d.plan == Some(p.id) && d.status != crate::Status::Done).map(|d| d.id).collect(),
            building: p.building,
            centre: [0.0; 3],
            material: None,
            priority: 0,
        };
        // PLAN-VIEW: the display aggregates the plan view's tags and rows read, so it need not
        // fetch every cell (`query("plan")`) to place and name them.
        let (mut sx, mut sz, mut top) = (0.0, 0.0, 0u32);
        for c in &p.cells {
            sx += f64::from(c.cell[0]);
            sz += f64::from(c.cell[2]);
            top = top.max(c.cell[1]);
            if c.target != crate::plan::PlanTarget::Air {
                row.material = Some(c.target);
            }
            row.priority = row.priority.max(c.priority);
        }
        let n = p.cells.len().max(1) as f64;
        row.centre = [sx / n + 0.5, f64::from(top) + 1.0, sz / n + 0.5];
        for c in &p.cells {
            let (st, why) = crate::plan::cell_state(state, world, &orders, p, c, spoil, job_blocked);
            match st {
                "dig" => row.dig += 1,
                "fill" => row.fill += 1,
                "working" => row.working += 1,
                "done" => row.done += 1,
                _ => *row.blocked.entry(why.unwrap_or("unknown").to_string()).or_default() += 1,
            }
            let chunk = crate::Designations::chunk(width, c.cell[0], c.cell[2]);
            if cells && only.is_none_or(|o| o.contains(&chunk)) {
                chunks.entry(chunk).or_default().push(PlanCellRow { cell: c.cell, target: c.target, priority: c.priority, piece: p.id, state: st.into(), why: why.map(Into::into) });
            }
        }
        pieces.push(row);
    }
    let chunks = chunks
        .into_iter()
        .map(|(chunk, mut cells)| {
            cells.sort_by_key(|c| c.cell);
            PlanChunkRow { chunk, cells }
        })
        .collect();
    PlanReply { pieces, chunks }
}

/// **BEACONS: one beacon in `query("colony")`** (`crate::beacons`): its terms, its state in the
/// orders' vocabulary (`not_delivered`, `working`, `waiting` with `why` — `nothing_in_reach`,
/// `crew_full`, `all_refused` — or `done`), its done count, its orders open and taken, and the
/// ticks it was placed (or moved), arrived and finished (its until met).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BeaconRow {
    pub id: u64,
    /// `fell`, `gather` or `hunt`.
    pub kind: String,
    /// Its centre, metres, and its cell.
    pub at: [f64; 3],
    pub cell: [u32; 3],
    pub radius: f64,
    pub crew: u32,
    pub until: Option<crate::beacons::Until>,
    pub priority: u8,
    pub state: String,
    pub why: Option<String>,
    /// Its drone en route (with its arrival) or failed.
    pub not_delivered: Option<NotDeliveredRow>,
    pub done: u32,
    /// Its orders withdrawn for nobody taking them.
    pub withdrawn: u32,
    pub open: Vec<u64>,
    pub taken: Vec<u64>,
    pub placed_tick: u64,
    pub arrived_tick: Option<u64>,
    pub finished_tick: Option<u64>,
}

/// **BEACONS: the beacons' rows** from `state` at `tick`, with the voxel edge `voxel_m`.
pub fn beacon_rows(state: &crate::ColonyState, tick: u64, voxel_m: f64) -> Vec<BeaconRow> {
    state
        .beacons
        .0
        .iter()
        .map(|b| {
            let (open, taken) = crate::beacons::orders_of(state, b);
            let st = crate::beacons::state_of(state, b, tick);
            BeaconRow {
                id: b.id,
                kind: match b.kind {
                    BrushKind::Fell => "fell",
                    BrushKind::Gather => "gather",
                    BrushKind::Hunt => "hunt",
                }
                .into(),
                at: b.centre(voxel_m),
                cell: b.at,
                radius: b.radius,
                crew: b.crew,
                until: b.until,
                priority: b.priority,
                state: st.name().into(),
                why: match st {
                    crate::beacons::BeaconState::Waiting(w) => Some(w.name().into()),
                    _ => None,
                },
                not_delivered: not_delivered_of(b.delivery, b.delivery_from, b.since, tick),
                done: b.done,
                withdrawn: b.withdrawn,
                open,
                taken,
                placed_tick: b.since,
                arrived_tick: b.arrived,
                finished_tick: b.finished,
            }
        })
        .collect()
}

/// **STATIONS-A: the stations' rows** from `state`, with `colonists` standing, a world day of
/// `day_s` seconds and the voxel edge `voxel_m`, at tick `tick`.
pub fn station_rows(state: &crate::ColonyState, config: &cubarium_voxel_fauna::FaunaConfig, colonists: usize, day_s: f64, voxel_m: f64, tick: u64) -> Vec<StationRow> {
    let meat = crate::stations::meat(state);
    state
        .stations
        .0
        .iter()
        .map(|s| {
            let b = state.buildings.get(s.building);
            StationRow {
                id: s.id,
                kind: s.kind.name().into(),
                building: s.building,
                level: s.level,
                at: b.map_or([0.0; 3], |b| b.at(voxel_m)),
                built: b.is_some_and(|b| b.complete),
                open: s.open,
                keep: crate::stations::keep(config, s, colonists, day_s),
                meat,
                posts: s
                    .posts
                    .iter()
                    .map(|p| PostRow {
                        holder: p.holder,
                        kit: match p.kit {
                            crate::Kit::Rack => None,
                            crate::Kit::Held(c) => Some(c),
                        },
                        taken_by: p.pick.map(|k| k.by),
                        taken_why: p.pick.map(|k| k.why.name().into()),
                        left_by: p.left.map(|l| l.by),
                        left_why: p.left.map(|l| l.why.name().into()),
                        muster: p.muster.map(|m| MusterRow {
                            id: m.id,
                            quarry: m.quarry,
                            seats: m.seats,
                            leader: m.leader,
                            members: crate::stations::members(state, m.id),
                            mustered_s: tick.saturating_sub(m.since) as f64 / f64::from(cubarium_voxel_fauna::TICK_HZ),
                        }),
                        party: p.party.as_ref().map(|q| PartyRow { id: q.id, quarry: q.quarry, seats: q.seats, members: q.members.clone(), end: q.end.name().into() }),
                    })
                    .collect(),
            }
        })
        .collect()
}

/// **`query("colonist", {id})`'s reply**: the row, its job's fields and its last receipts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColonistReply {
    pub colonist: ColonistRow,
    pub designation: Option<u64>,
    pub target: Option<String>,
    pub dest: Option<String>,
    pub op: Option<u64>,
    pub progress: f64,
}

/// **CRAFT-SIM: the building at world cell `cell`** (`query("building_at")`, the app's pick
/// cell as `jobs_at` takes it): a building one of whose cells it is, else one whose footprint
/// holds it, ties by id. A footprint is its columns (a store's `dig.store_x × store_z`, a
/// workbench's `bench_x × bench_z`, a grill's 5 × 5 ring, a cistern's kerb, from its origin
/// corner; any other building's its cells' columns) from the course of its floor face (the
/// ground a pick on its model lands on) or its lowest cell up to two courses over its floor or
/// its top cell. A plan piece's building is never one.
pub fn building_at(state: &crate::ColonyState, config: &cubarium_voxel_fauna::FaunaConfig, wc: &cubarium_voxel::Config, cell: [i64; 3]) -> Option<BuildingAtReply> {
    if cell[1] < 0 || cell[1] >= i64::from(wc.height) || wc.width == 0 {
        return None;
    }
    let wrap = wc.wrap();
    let x = cell[0].rem_euclid(i64::from(wc.width));
    let z = if wrap.wrap_z { cell[2].rem_euclid(i64::from(wc.depth.max(1))) } else { cell[2] };
    let (y, x, z) = (cell[1], x, z);
    let k = &config.settlement;
    let reply = |b: &crate::Building| BuildingAtReply {
        id: b.id,
        kind: b.kind.name().into(),
        crafting: crate::jobs::craft::product(b.kind).is_some(),
        store: b.store.is_some(),
    };
    let candidates = || state.buildings.0.iter().filter(|b| b.kind != BuildingKind::Plan);
    if (0..i64::from(u32::MAX)).contains(&z) {
        let c = [x as u32, y as u32, z as u32];
        if let Some(b) = candidates().find(|b| b.cell(c).is_some()) {
            return Some(reply(b));
        }
    }
    let box_of = |b: &crate::Building| -> Option<(i64, i64)> {
        match b.kind {
            BuildingKind::Store => Some((i64::from(k.dig.store_x.max(1)), i64::from(k.dig.store_z.max(1)))),
            BuildingKind::Workbench => Some((i64::from(k.dig.bench_x.max(1)), i64::from(k.dig.bench_z.max(1)))),
            BuildingKind::Grill => Some((5, 5)),
            BuildingKind::Cistern => Some((i64::from(k.cistern.inner_x.max(1) + 2), i64::from(k.cistern.inner_z.max(1) + 2))),
            _ => None,
        }
    };
    candidates().find(|b| {
        let floor = i64::from(b.origin[1]);
        let low = b.cells.iter().map(|c| i64::from(c.cell[1])).min().unwrap_or(floor).min(floor);
        let high = b.cells.iter().map(|c| i64::from(c.cell[1])).max().unwrap_or(floor).max(floor + 2);
        if y < low || y > high {
            return false;
        }
        match box_of(b) {
            Some((nx, nz)) => {
                let dx = (x - i64::from(b.origin[0])).rem_euclid(i64::from(wc.width));
                let dz = if wrap.wrap_z { (z - i64::from(b.origin[2])).rem_euclid(i64::from(wc.depth.max(1))) } else { z - i64::from(b.origin[2]) };
                dx < nx && (0..nz).contains(&dz)
            }
            None => b.cells.iter().any(|c| i64::from(c.cell[0]) == x && i64::from(c.cell[2]) == z),
        }
    })
    .map(reply)
}
