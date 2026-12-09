//! **The colony's save** (colony P1 §2.5; Astra 13–15): [`COLONY_SCHEMA`] 7, inside the animal
//! layer's snapshot ([`SaveExt`]), written by field name ([`cubarium_voxel::statecodec`]; its
//! tolerance rules there and at [`COLONY_SCHEMA`]).
//!
//! It holds the colonists' components (each with its body's pose at save, where an orphaned
//! carry is set down) and the whole [`ColonyState`], every map written as its entries in key
//! order. A read checks **every rule before the first write** ([`ColonySave::validate`]), so a
//! refusal leaves the world as it was:
//! - records each once in id order, every id below `ids.next`, and the record ids (stocks,
//!   stores, buildings, designations, ops) unique across all of them (one counter);
//! - **one owner per stock**: a stock id in exactly one of a carry, a loose item, a store lot, a
//!   blueprint cell or a pending op, and every stock keeping its own rules;
//! - a store's building a store building that names it back, its lots each once by key;
//! - the queue: each id a pending terrain op, once, no two on one cell, and every pending
//!   terrain op in it; every other pending op a non-terrain one waiting for the next Commit;
//! - a receipt's op an id below `ids.next` and not pending;
//! - claims and reservations held by saved colonists, an item claim on a loose item or on the
//!   load in its claimant's own hands, a designation claim on a designation, a reservation's
//!   store one of the stores;
//! - needs in `[0, 1]`, places and quantities finite, the ledger finite.
//!
//! **A colonist whose body no longer stands** (one that died while no colony codec was
//! installed) is dropped, not refused: its carry set down loose at its saved pose, its claims,
//! reservations and designations released, its pending ops cancelled (their stocks loose at
//! their sites, one `Cancelled` receipt each), all counted in `ColonyPass`.

use bevy_ecs::world::World as EcsWorld;
use cubarium_voxel_fauna::SaveExt;
use cubarium_voxel_fauna::ecs::{AnimalId, Body, IdIndex, Roster};
use serde::{Deserialize, Serialize};

use crate::assign::{Claims, Reservation, Reservations, Target};
use crate::buildings::{BuildingKind, Buildings, Stores};
use crate::designate::{Designation, Designations, Status};
use crate::jobs::Job;
use crate::ledger::ColonyLedger;
use crate::ops::{Op, OpId, Ops, Outcome, PendingEdits, Receipt, Receipts, Reject};
use crate::stock::Held;
use crate::{COLONY_SCHEMA, Carry, Colonist, ColonyIds, ColonyPass, ColonyState, Items, LooseItem, Needs, Practice, SAVE_NAME, Stations, Urge, Wary};

/// One colonist's components, by its animal id, and its body's pose (metres) when saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyRecord {
    pub id: u64,
    pub colonist: Colonist,
    pub job: Job,
    pub carry: Carry,
    pub needs: Needs,
    pub at: [f64; 3],
    /// FLEE-SITE: the places it fled from (a save without it: no memory).
    #[serde(default)]
    pub wary: Wary,
    /// STATIONS-A: its practice in each trade (a save without it: none).
    #[serde(default)]
    pub practice: Practice,
    /// LATRINE: its urge to go (a save without it: none; the next boundary reads it again).
    #[serde(default)]
    pub urge: Urge,
}

/// **The save's layout**: every map as its entries in key order, so a key written twice or out
/// of order is seen and refused rather than collapsed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColonySave {
    /// First, so [`cubarium_voxel::statecodec::head`] reads it without the rest.
    pub schema: u32,
    pub bodies: Vec<BodyRecord>,
    pub ids: ColonyIds,
    pub items: Items,
    pub stores: Stores,
    pub buildings: Buildings,
    pub claims: Vec<(Target, u64)>,
    pub reservations: Vec<(u64, Reservation)>,
    pub designations: Vec<Designation>,
    pub ops: Vec<Op>,
    pub receipts: Vec<Receipt>,
    pub queue: Vec<OpId>,
    pub next_flush_tick: u64,
    pub ledger: ColonyLedger,
    pub haul_blocked: std::collections::BTreeMap<u64, crate::designate::Blocked>,
    pub shunned: Vec<((u64, Target), u64)>,
    /// STATIONS-A: the stations (a save without them: none).
    #[serde(default)]
    pub stations: Stations,
    /// BEACONS: the beacons (a save without them: none).
    #[serde(default)]
    pub beacons: crate::beacons::Beacons,
    /// PLAN-LAYER: the plan's pieces (a save without them: none).
    #[serde(default)]
    pub plan: Vec<crate::plan::Piece>,
    /// DIRT-PILE: the covered dirt piles (a save without them: none).
    #[serde(default)]
    pub piles: Vec<crate::pile::Pile>,
    #[serde(default, skip_serializing_if = "zero_tick")]
    pub pile_next_try: u64,
    /// CRAFT-SIM: whether the colony has had the ship's goods. Always written; absent only in a save
    /// from before them, whose colony `land_missing_ship_goods` gives them once on load.
    #[serde(default)]
    pub ship_goods_landed: Option<bool>,
    /// GOAL-LINE: the staged goals (a save without them: goal 1, checked again at once).
    #[serde(default)]
    pub goals: crate::goals::Goals,
}

fn zero_tick(tick: &u64) -> bool { *tick == 0 }

/// The colonists whose bodies are in the roster, in id order. (An entity whose body left the
/// roster since the last barrier is not saved: its components go with it at the barrier.)
pub fn body_records(world: &EcsWorld) -> Vec<BodyRecord> {
    let Some(mut q) = world.try_query::<(&AnimalId, &Colonist, &Job, &Carry, &Needs, Option<&Wary>, Option<&Body>, Option<&Practice>, Option<&Urge>)>() else { return Vec::new() };
    let Some(roster) = world.get_resource::<Roster>() else { return Vec::new() };
    let roster = roster.animals();
    let mut out: Vec<BodyRecord> = q
        .iter(world)
        .filter(|(id, ..)| roster.binary_search_by_key(&id.0, |a| a.id).is_ok())
        .map(|(id, &colonist, &job, carry, &needs, wary, body, practice, urge)| {
            let at = body.map_or([0.0; 3], |b| [b.0.pose.x, b.0.pose.y_m, b.0.pose.z]);
            BodyRecord { id: id.0, colonist, job, carry: carry.clone(), needs, at, wary: wary.cloned().unwrap_or_default(), practice: practice.copied().unwrap_or_default(), urge: urge.copied().unwrap_or_default() }
        })
        .collect();
    out.sort_by_key(|r| r.id);
    out
}

fn unit_ok(x: f64) -> bool {
    (0.0..=1.0).contains(&x)
}

fn place_ok(at: &[f64; 3]) -> bool {
    at.iter().all(|c| c.is_finite())
}

fn qty_ok(x: f64) -> bool {
    x.is_finite() && x >= 0.0
}

/// `ids` strictly rising (each once, in order).
fn rising(ids: impl IntoIterator<Item = u64>) -> bool {
    let mut last: Option<u64> = None;
    ids.into_iter().all(|id| {
        let ok = last.is_none_or(|l| l < id);
        last = Some(id);
        ok
    })
}

impl ColonySave {
    /// The save of `state` and `bodies` (claims and reservations only of saved colonists).
    pub fn of(state: &ColonyState, bodies: Vec<BodyRecord>) -> ColonySave {
        let saved = |by: &u64| bodies.binary_search_by_key(by, |r| r.id).is_ok();
        ColonySave {
            schema: COLONY_SCHEMA,
            ids: state.ids,
            items: state.items.clone(),
            stores: state.stores.clone(),
            buildings: state.buildings.clone(),
            claims: state.claims.0.iter().filter(|(_, by)| saved(by)).map(|(&t, &by)| (t, by)).collect(),
            reservations: state.reservations.0.iter().filter(|(by, _)| saved(by)).map(|(&by, &r)| (by, r)).collect(),
            designations: state.designations.list.clone(),
            ops: state.ops.0.values().cloned().collect(),
            receipts: state.receipts.0.values().copied().collect(),
            queue: state.pending.queue.clone(),
            next_flush_tick: state.pending.next_flush_tick,
            ledger: state.ledger,
            haul_blocked: state.haul_blocked.clone(),
            shunned: state.shunned.iter().filter(|((by, _), _)| saved(by)).map(|(&k, &t)| (k, t)).collect(),
            stations: state.stations.clone(),
            beacons: state.beacons.clone(),
            plan: state.plan.pieces.clone(),
            piles: state.piles.list.clone(),
            pile_next_try: state.piles.next_try,
            ship_goods_landed: Some(state.ship_goods_landed),
            goals: state.goals,
            bodies,
        }
    }

    /// **The state's rules** (module note), checked before anything is installed.
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != COLONY_SCHEMA {
            return Err(format!("schema {} is not {COLONY_SCHEMA}", self.schema));
        }
        let next = self.ids.next;
        // Colonists.
        if !rising(self.bodies.iter().map(|r| r.id)) {
            return Err("its colonists are not each once in id order".into());
        }
        let colonist = |by: u64| self.bodies.binary_search_by_key(&by, |r| r.id).is_ok();
        // Every record id with its kind, for the one-counter and one-owner rules.
        let mut record: Vec<(u64, String)> = Vec::new();
        let stock = |h: &Held, owner: String, record: &mut Vec<(u64, String)>| -> Result<(), String> {
            h.stock.validate().map_err(|e| format!("stock {} ({owner}): {e}", h.id))?;
            record.push((h.id, owner));
            Ok(())
        };
        for r in &self.bodies {
            let n = r.needs;
            if !(unit_ok(n.hunger) && unit_ok(n.rest) && unit_ok(n.fear)) {
                return Err(format!("colonist {}'s needs {n:?} are not each in [0, 1]", r.id));
            }
            if !place_ok(&r.at) {
                return Err(format!("colonist {} was saved at {:?}", r.id, r.at));
            }
            if let Some(f) = r.wary.fled.iter().find(|f| !(f.x.is_finite() && f.z.is_finite()) || f.last < f.since) {
                return Err(format!("colonist {}'s fled-from place {f:?} is not finite, or ends before it began", r.id));
            }
            if let Some(h) = &r.carry.spear {
                if !matches!(&h.stock, crate::Stock::Spears(s) if s.len() == 1) { return Err("invalid held spear".into()); }
                stock(h, format!("colonist {} held spear", r.id), &mut record)?;
            }
            if let Some(h) = &r.carry.load {
                stock(h, format!("colonist {}'s carry", r.id), &mut record)?;
            }
        }
        // Loose items.
        if !rising(self.items.0.iter().map(|i| i.stock.id)) {
            return Err("its loose items are not each once in id order".into());
        }
        for i in &self.items.0 {
            if !place_ok(&i.at) {
                return Err(format!("item {} lies at {:?}", i.stock.id, i.at));
            }
            stock(&i.stock, "a loose item".into(), &mut record)?;
        }
        // Buildings and their cells.
        if !rising(self.buildings.0.iter().map(|b| b.id)) {
            return Err("its buildings are not each once in id order".into());
        }
        for b in &self.buildings.0 {
            if !b.craft.empty() && !matches!(b.kind, crate::BuildingKind::Grill | crate::BuildingKind::Workbench) {
                return Err(format!("orders on non-crafting building {}", b.id));
            }
            let mut keys = std::collections::BTreeSet::new();
            for h in &b.craft.inputs {
                if !keys.insert(h.stock.key()) { return Err(format!("duplicate input at station {}", b.id)); }
                stock(h, format!("station {} input", b.id), &mut record)?;
            }
            record.push((b.id, format!("building {}", b.id)));
            if b.cells.windows(2).any(|w| w[0].cell >= w[1].cell) {
                return Err(format!("building {}'s cells are not each once in order", b.id));
            }
            for c in &b.cells {
                if let Some(h) = &c.stock {
                    stock(h, format!("building {} cell {:?}", b.id, c.cell), &mut record)?;
                }
                if let Some((_, q)) = c.need
                    && !qty_ok(q)
                {
                    return Err(format!("building {} cell {:?} needs {q}", b.id, c.cell));
                }
            }
            // CRAFT-SIM: its parts, each lot once, in key order, holding only their own lot.
            if b.parts.windows(2).any(|w| w[0].need.0 >= w[1].need.0) {
                return Err(format!("building {}'s parts are not each once in order", b.id));
            }
            for p in &b.parts {
                if !qty_ok(p.need.1) {
                    return Err(format!("building {} part {:?} needs {}", b.id, p.need.0, p.need.1));
                }
                if let Some(h) = &p.stock {
                    if h.stock.key() != p.need.0 {
                        return Err(format!("building {}'s {:?} part holds {:?}", b.id, p.need.0, h.stock.key()));
                    }
                    stock(h, format!("building {} part {:?}", b.id, p.need.0), &mut record)?;
                }
            }
            if b.complete != b.cells.iter().all(|c| c.built) {
                return Err(format!("building {} is marked complete {} against its cells", b.id, b.complete));
            }
            match (b.kind, b.store) {
                (BuildingKind::Store, Some(s)) => {
                    if self.stores.get(s).is_none_or(|s| s.building != b.id) {
                        return Err(format!("store building {} names store {s}, which does not name it back", b.id));
                    }
                }
                (BuildingKind::Store, None) => return Err(format!("store building {} has no store", b.id)),
                (_, Some(s)) => return Err(format!("building {} is not a store building but names store {s}", b.id)),
                (_, None) => {}
            }
        }
        // STATIONS-A: the stations, each on a building of its kind.
        if !rising(self.stations.0.iter().map(|s| s.id)) {
            return Err("its stations are not each once in id order".into());
        }
        for s in &self.stations.0 {
            record.push((s.id, format!("station {}", s.id)));
            if self.buildings.get(s.building).is_none_or(|b| crate::stations::StationKind::of(b.kind) != Some(s.kind)) {
                return Err(format!("station {} is on building {}, which is not its kind", s.id, s.building));
            }
            if s.level == 0 || !qty_ok(s.keep_days) {
                return Err(format!("station {} is at level {} with a dial of {}", s.id, s.level, s.keep_days));
            }
        }
        // BEACONS: each once in id order, its crew and dots at least one, its radius and until
        // finite, its orders each once in id order (one cancelled since its last boundary may be
        // gone: the beacon's next boundary books it).
        if !rising(self.beacons.0.iter().map(|b| b.id)) {
            return Err("its beacons are not each once in id order".into());
        }
        for b in &self.beacons.0 {
            record.push((b.id, format!("beacon {}", b.id)));
            if b.crew == 0 || b.priority == 0 || !qty_ok(b.radius) || b.until.is_some_and(|u| !u.valid()) {
                return Err(format!("beacon {} has crew {}, dots {}, radius {}, until {:?}", b.id, b.crew, b.priority, b.radius, b.until));
            }
            if !rising(b.orders.iter().map(|o| o.id)) || b.orders.iter().any(|o| o.id >= next) {
                return Err(format!("beacon {}'s orders are not each once in id order", b.id));
            }
        }
        // PLAN-LAYER: the pieces each once in id order; each piece's cells each once in cell
        // order, no cell in two pieces, every cell's dots at least one; its building a plan
        // building.
        if !rising(self.plan.iter().map(|p| p.id)) {
            return Err("its plan pieces are not each once in id order".into());
        }
        let mut planned: Vec<crate::stock::Cell> = Vec::new();
        for p in &self.plan {
            record.push((p.id, format!("plan piece {}", p.id)));
            if p.cells.windows(2).any(|w| w[0].cell >= w[1].cell) {
                return Err(format!("plan piece {}'s cells are not each once in order", p.id));
            }
            if p.cells.iter().any(|c| c.priority == 0) {
                return Err(format!("plan piece {} has a cell with no priority dots", p.id));
            }
            if let Some(b) = p.building
                && self.buildings.get(b).is_none_or(|b| b.kind != BuildingKind::Plan)
            {
                return Err(format!("plan piece {} names building {b}, which is not a plan building", p.id));
            }
            planned.extend(p.cells.iter().map(|c| c.cell));
        }
        planned.sort_unstable();
        if planned.windows(2).any(|w| w[0] == w[1]) {
            return Err("a cell is planned in two plan pieces".into());
        }
        // DIRT-PILE: the piles each once in id order, each on its own pile building (every cell
        // of it piled: built, of the pile's material), its footprint at least a cell, its slope
        // finite and not negative.
        if !rising(self.piles.iter().map(|p| p.id)) {
            return Err("its piles are not each once in id order".into());
        }
        for p in &self.piles {
            record.push((p.id, format!("pile {}", p.id)));
            let Some(b) = self.buildings.get(p.building).filter(|b| b.kind == BuildingKind::DirtPile) else {
                return Err(format!("pile {} names building {}, which is not a dirt pile building", p.id, p.building));
            };
            if self.piles.iter().filter(|q| q.building == p.building).count() > 1 {
                return Err(format!("building {} is the building of two piles", p.building));
            }
            if p.cols == 0 || !qty_ok(p.rise) {
                return Err(format!("pile {} has a footprint of {} cells and a rise of {}", p.id, p.cols, p.rise));
            }
            if b.cells.iter().any(|c| !c.built || c.material != cubarium_voxel::Material::DirtPile) {
                return Err(format!("pile {}'s building lists a cell that is not piled", p.id));
            }
        }
        // Stores and their lots.
        if !rising(self.stores.0.iter().map(|s| s.id)) {
            return Err("its stores are not each once in id order".into());
        }
        for s in &self.stores.0 {
            record.push((s.id, format!("store {}", s.id)));
            if self.buildings.get(s.building).is_none_or(|b| b.store != Some(s.id)) {
                return Err(format!("store {} is in building {}, which does not name it", s.id, s.building));
            }
            if !qty_ok(s.capacity) || !qty_ok(s.capacity_cells) || !place_ok(&s.at) {
                return Err(format!("store {} holds {} at {:?}", s.id, s.capacity, s.at));
            }
            if s.lots.windows(2).any(|w| w[0].stock.key() >= w[1].stock.key()) {
                return Err(format!("store {}'s lots are not each once in key order", s.id));
            }
            for h in &s.lots {
                stock(h, format!("store {}'s lot", s.id), &mut record)?;
            }
        }
        // Designations.
        if !rising(self.designations.iter().map(|d| d.id)) {
            return Err("its designations are not each once in id order".into());
        }
        for d in &self.designations {
            record.push((d.id, format!("designation {}", d.id)));
            if let Status::Claimed(by) = d.status
                && !colonist(by)
            {
                return Err(format!("designation {} is claimed by {by}, which is not a colonist", d.id));
            }
            // ORDERS-SIM-A: dots at least one; refusals each once, in colonist order.
            if d.priority == 0 {
                return Err(format!("designation {} has no priority dots", d.id));
            }
            if !rising(d.refusals.iter().map(|r| r.by)) || d.refusals.iter().any(|r| r.since > r.last) {
                return Err(format!("designation {}'s refusals are not each once in colonist order", d.id));
            }
        }
        // Ops and the queue.
        if !rising(self.ops.iter().map(|o| o.id)) {
            return Err("its ops are not each once in id order".into());
        }
        for o in &self.ops {
            record.push((o.id, format!("op {}", o.id)));
            if !place_ok(&o.at) {
                return Err(format!("op {} is at {:?}", o.id, o.at));
            }
            if let Some(h) = &o.stock {
                stock(h, format!("op {}", o.id), &mut record)?;
            }
            if let Some(c) = o.colonist
                && !colonist(c)
            {
                return Err(format!("op {} is colonist {c}'s, which is not a colonist", o.id));
            }
        }
        let op = |id: OpId| self.ops.binary_search_by_key(&id, |o| o.id).ok().map(|k| &self.ops[k]);
        let mut queued = self.queue.clone();
        queued.sort_unstable();
        if !rising(queued.iter().copied()) {
            return Err("its terrain queue lists an op twice".into());
        }
        let mut cells = Vec::with_capacity(self.queue.len());
        for &id in &self.queue {
            let Some(o) = op(id) else { return Err(format!("its terrain queue lists op {id}, which is not pending")) };
            let Some(cell) = o.request.cell().filter(|_| o.request.is_terrain()) else {
                return Err(format!("its terrain queue lists op {id}, which is not a terrain op"));
            };
            cells.push(cell);
        }
        cells.sort_unstable();
        if cells.windows(2).any(|w| w[0] == w[1]) {
            return Err("its terrain queue has two ops on one cell".into());
        }
        if let Some(o) = self.ops.iter().find(|o| o.request.is_terrain() && queued.binary_search(&o.id).is_err()) {
            return Err(format!("terrain op {} is pending but not queued", o.id));
        }
        // Receipts.
        if !rising(self.receipts.iter().map(|r| r.op)) {
            return Err("its receipts are not each once in op order".into());
        }
        if let Some(r) = self.receipts.iter().find(|r| r.op >= next || op(r.op).is_some()) {
            return Err(format!("the receipt of op {} names an op not yet made or still pending", r.op));
        }
        // One counter, one owner.
        record.sort_by_key(|(id, _)| *id);
        if let Some(w) = record.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(format!("id {} is both {} and {}", w[0].0, w[0].1, w[1].1));
        }
        if let Some((top, what)) = record.last().filter(|(top, _)| *top >= next) {
            return Err(format!("its next id {next} is not above {top} ({what}), which is in use"));
        }
        // Claims and reservations.
        if self.claims.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err("a target is claimed twice or out of order".into());
        }
        for &(target, by) in &self.claims {
            if !colonist(by) {
                return Err(format!("{target:?} is claimed by {by}, which is not a colonist"));
            }
            match target {
                // A claim on an item is on a loose one, or on the load in its claimant's own
                // hands (the assignment pass's resume claim: a carried load sent home keeps a
                // claim on its own stock id, `assign.rs`).
                Target::Item(id)
                    if self.items.get(id).is_none()
                        && !self.bodies.iter().any(|r| r.id == by && r.carry.load.as_ref().is_some_and(|h| h.id == id)) =>
                {
                    return Err(format!("item {id} is claimed but neither lies loose nor is in its claimant's hands"));
                }
                Target::Designation(id) if self.designations.binary_search_by_key(&id, |d| d.id).is_err() => {
                    return Err(format!("designation {id} is claimed but is not one"));
                }
                // HUNT-PARTY: a seat is of a party still mustering.
                Target::Seat { party, .. } if !self.stations.0.iter().any(|s| s.posts.iter().any(|p| p.muster.is_some_and(|m| m.id == party))) => {
                    return Err(format!("a seat of party {party} is claimed but no party musters"));
                }
                _ => {}
            }
        }
        if !rising(self.reservations.iter().map(|(by, _)| *by)) {
            return Err("a colonist has two reservations or they are out of order".into());
        }
        for (by, r) in &self.reservations {
            if !colonist(*by) {
                return Err(format!("{by} holds a reservation but is not a colonist"));
            }
            if !qty_ok(r.qty) || !qty_ok(r.room) {
                return Err(format!("colonist {by}'s reservation {r:?}"));
            }
            if let Some(s) = r.store
                && self.stores.get(s).is_none()
            {
                return Err(format!("colonist {by} reserves room in store {s}, which is not one"));
            }
        }
        // The books.
        let l = &self.ledger;
        let finite = [l.granted_in, l.landed_in, l.from_flora, l.from_fauna, l.to_flora, l.eaten_out, l.burned_out].iter().all(|t| t.organic.is_finite() && t.mineral.is_finite() && t.energy.is_finite())
            && [l.water_granted_in_m3, l.water_from_world_m3, l.water_to_world_m3, l.water_drunk_m3, l.water_cooked_m3].iter().all(|w| w.is_finite());
        if !finite {
            return Err("its ledger is not finite".into());
        }
        if self.goals.done > crate::goals::COUNT {
            return Err(format!("its goals count {} done of {}", self.goals.done, crate::goals::COUNT));
        }
        Ok(())
    }

    /// The state it holds (the derived indices rebuilt).
    fn into_state(self) -> (ColonyState, Vec<BodyRecord>) {
        let ops = Ops(self.ops.into_iter().map(|o| (o.id, o)).collect());
        let mut pending = PendingEdits { queue: self.queue, by_cell: Default::default(), next_flush_tick: self.next_flush_tick };
        pending.reindex(&ops);
        let state = ColonyState {
            ids: self.ids,
            items: self.items,
            stores: self.stores,
            buildings: self.buildings,
            claims: Claims(self.claims.into_iter().collect()),
            reservations: Reservations(self.reservations.into_iter().collect()),
            designations: Designations::from_list(self.designations),
            ops,
            receipts: Receipts(self.receipts.into_iter().map(|r| (r.op, r)).collect()),
            pending,
            ledger: self.ledger,
            haul_blocked: self.haul_blocked,
            shunned: self.shunned.into_iter().collect(),
            stations: self.stations,
            beacons: self.beacons,
            plan: crate::plan::Plan::from_pieces(self.plan),
            piles: crate::pile::Piles { list: self.piles, next_try: self.pile_next_try },
            // CRAFT-SIM: a diagnostic, not saved; the next assignment pass refreshes it.
            craft_dry: Default::default(),
            ship_goods_landed: self.ship_goods_landed.unwrap_or(false),
            ship_goods_owed: self.ship_goods_landed.is_none(),
            goals: self.goals,
        };
        (state, self.bodies)
    }
}

/// **Colonists `ids` (rising) are gone**: their claims, the claims on them, their reservations
/// released, the designations they held open again, their pending ops cancelled (stocks loose at
/// the ops' sites, one `Cancelled` receipt each). The number of ops cancelled.
pub(crate) fn forget(state: &mut ColonyState, ids: &[u64], tick: u64) -> u32 {
    crate::stations::forget(state, ids, tick);
    state.claims.release(ids);
    state.reservations.release(ids);
    state.shunned.retain(|(by, _), _| ids.binary_search(by).is_err());
    for d in &mut state.designations.list {
        if let Status::Claimed(by) = d.status
            && ids.binary_search(&by).is_ok()
        {
            d.status = Status::Open;
        }
        // ORDERS-SIM-A: a gone colonist's refusals and interruptions go with it.
        d.refusals.retain(|r| ids.binary_search(&r.by).is_err());
        if d.interrupted.is_some_and(|i| ids.binary_search(&i.by).is_ok()) {
            d.interrupted = None;
        }
    }
    let theirs: Vec<OpId> = state.ops.0.values().filter(|o| o.colonist.is_some_and(|c| ids.binary_search(&c).is_ok())).map(|o| o.id).collect();
    for &id in &theirs {
        let Some(mut o) = state.ops.0.remove(&id) else { continue };
        state.pending.dequeue(id);
        if let Some(h) = o.stock.take() {
            state.put_loose(h, o.at);
        }
        state.receipts.0.insert(id, Receipt { op: id, colonist: o.colonist, tick, outcome: Outcome::Rejected(Reject::Cancelled) });
    }
    theirs.len() as u32
}

/// **A colony save read and checked** (its head, its decode, [`ColonySave::validate`]): what
/// [`ColonyCodec::load`] installs and [`detach`] releases. Nothing is written.
fn read(bytes: &[u8]) -> anyhow::Result<ColonySave> {
    use cubarium_voxel::statecodec::{Head, head};
    match head(bytes) {
        Some(Head::Named(COLONY_SCHEMA)) => {}
        Some(Head::Named(schema)) => anyhow::bail!("colony save schema {schema} is not {COLONY_SCHEMA}: start a fresh world"),
        Some(Head::Positional(tag)) => anyhow::bail!("{}", cubarium_voxel::statecodec::positional_refusal("colony", tag)),
        None => anyhow::bail!("not a colony save"),
    }
    let save: ColonySave =
        cubarium_voxel::statecodec::decode(bytes).map_err(|e| anyhow::anyhow!("the colony save does not read: {e}"))?;
    save.validate().map_err(|e| anyhow::anyhow!("invalid colony save — {e}"))?;
    Ok(save)
}

/// **A colony read apart from its animals** ([`detach`]): its state with every animal id it
/// named released, and each colonist's record by its old animal id (the key a re-founding binds
/// a new body to), its job idle.
#[derive(Clone, Debug, PartialEq)]
pub struct Detached {
    state: ColonyState,
    /// Each colonist's record, in old-id order: its carry, needs, practice, wariness and urge
    /// as saved, its place when saved, its job idle.
    pub colonists: Vec<BodyRecord>,
}

impl Detached {
    pub fn buildings(&self) -> usize {
        self.state.buildings.0.len()
    }

    pub fn stores(&self) -> usize {
        self.state.stores.0.len()
    }

    /// The state [`attach`] installs.
    pub fn state(&self) -> &ColonyState {
        &self.state
    }
}

/// **Read a colony save apart from its animals** (the re-founding, `design/save-refound-plan`):
/// head, decode and validate as [`ColonyCodec::load`] does, then release every reference to an
/// animal id, since the layer it is attached to gives its bodies new ids:
/// - every colonist through [`forget`] (its claims, reservations, shunned targets, held
///   designations, refusals, interruptions, posts and kits; its pending ops cancelled, their
///   stocks loose at their sites), and the receipts that name a colonist (no job is left to
///   read them);
/// - claims on animals; hunt and butcher designations (their beacon orders with them, and a
///   beacon's skipped animals); a dev op on a dead body's remains (cancelled as above);
/// - each station post's history naming a body (its pick, its leaving, its refused and
///   given-up quarries, its muster and its last party) and its last kill;
/// - each colonist's job, set idle (its designation, target, op and craft task dropped).
///
/// Its carry, needs, practice, wariness and urge stay on its record. `tick` books the
/// cancellations.
pub fn detach(bytes: &[u8], tick: u64) -> anyhow::Result<Detached> {
    let (mut state, mut colonists) = read(bytes)?.into_state();
    // Rising: the save's colonists are each once in id order (validated).
    let ids: Vec<u64> = colonists.iter().map(|r| r.id).collect();
    forget(&mut state, &ids, tick);
    // Every claim, reservation and shunned target was a colonist's (`ColonySave::of`); the
    // animal claims named explicitly all the same.
    state.claims.0.retain(|t, _| !matches!(t, Target::Animal(_)));
    state.shunned.clear();
    state.receipts.0.retain(|_, r| r.colonist.is_none());
    // Hunts and butcherings, and what names them.
    let dropped: Vec<u64> = state
        .designations
        .list
        .iter()
        .filter(|d| matches!(d.kind, crate::DesignationKind::Hunt { .. } | crate::DesignationKind::Butcher { .. }))
        .map(|d| d.id)
        .collect();
    for &id in &dropped {
        state.designations.remove(id);
    }
    for b in &mut state.beacons.0 {
        b.orders.retain(|o| dropped.binary_search(&o.id).is_err());
        for o in &mut b.orders {
            o.aims.retain(|a| !matches!(a, crate::beacons::Aim::Animal(_)));
        }
        b.skip.retain(|s| !matches!(s.aim, crate::beacons::Aim::Animal(_)));
    }
    let remains: Vec<OpId> = state.ops.0.values().filter(|o| matches!(o.request, crate::Request::Butcher { .. })).map(|o| o.id).collect();
    for id in remains {
        let Some(mut o) = state.ops.0.remove(&id) else { continue };
        state.pending.dequeue(id);
        if let Some(h) = o.stock.take() {
            state.put_loose(h, o.at);
        }
        state.receipts.0.insert(id, Receipt { op: id, colonist: o.colonist, tick, outcome: Outcome::Rejected(Reject::Cancelled) });
    }
    for s in &mut state.stations.0 {
        s.tally.last_kill = None;
        for p in &mut s.posts {
            p.pick = None;
            p.left = None;
            p.refused.clear();
            p.muster = None;
            p.gave_up.clear();
            p.party = None;
        }
    }
    for r in &mut colonists {
        r.job = Job { generation: r.job.generation.wrapping_add(1), since: tick, ..Job::default() };
    }
    Ok(Detached { state, colonists })
}

/// What [`attach`] did: records bound to a new body, and stocks set down loose from records
/// that got none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attached {
    pub bound: u32,
    pub set_down: u32,
}

/// **A detached colony onto a layer's new bodies**: the colony layer installed and its state
/// put in, each colonist record onto its new body (`(old id, Some(new id))`) with its carry,
/// needs, practice, wariness and urge and an idle job (a carried spear equips the new body); a
/// record with `None`, or not listed, has its carry set down loose at its saved place (the
/// load's orphan rule). Every check before the first write: the layer must have no colony
/// state and no colonist yet; each old id listed once; each new id a standing founder body,
/// given to one record.
pub fn attach(fauna: &mut cubarium_voxel_fauna::Fauna, detached: Detached, bodies: &[(u64, Option<u64>)]) -> anyhow::Result<Attached> {
    use std::collections::BTreeMap;
    let mut new_of: BTreeMap<u64, Option<u64>> = BTreeMap::new();
    let mut taken = std::collections::BTreeSet::new();
    for &(old, new) in bodies {
        if new_of.insert(old, new).is_some() {
            anyhow::bail!("colonist {old} is given two bodies");
        }
        if let Some(n) = new
            && !taken.insert(n)
        {
            anyhow::bail!("body {n} is given to two colonists");
        }
    }
    for &n in &taken {
        match fauna.view().animals.binary_search_by_key(&n, |a| a.id) {
            Ok(k) if fauna.view().animals[k].founder.is_some() => {}
            Ok(_) => anyhow::bail!("body {n} is not a founder lineage's body"),
            Err(_) => anyhow::bail!("no body {n} to attach a colonist to"),
        }
    }
    crate::install(fauna)?;
    fauna.reconcile();
    {
        let world = fauna.ecs_mut();
        if !world.resource::<ColonyState>().is_empty() {
            anyhow::bail!("the layer has a colony already");
        }
        if world.query::<&Colonist>().iter(world).next().is_some() {
            anyhow::bail!("the layer has colonists already");
        }
    }
    let Detached { mut state, colonists } = detached;
    let (mut bound, mut set_down, mut unbound) = (0u32, 0u32, 0u32);
    let mut place = Vec::new();
    for r in colonists {
        match new_of.get(&r.id).copied().flatten() {
            Some(n) => {
                place.push((n, r));
                bound += 1;
            }
            None => {
                unbound += 1;
                for h in [r.carry.load, r.carry.spear].into_iter().flatten() {
                    state.put_loose(h, r.at);
                    set_down += 1;
                }
            }
        }
    }
    let armed: Vec<u64> = place.iter().filter(|(_, r)| r.carry.spear.is_some()).map(|(n, _)| *n).collect();
    {
        let world = fauna.ecs_mut();
        let index = world.resource::<IdIndex>();
        let place = place
            .into_iter()
            .map(|(n, r)| index.get(n).map(|e| (e, r)).ok_or_else(|| anyhow::anyhow!("body {n} has no entity")))
            .collect::<anyhow::Result<Vec<_>>>()?;
        for (e, r) in place {
            world.entity_mut(e).insert((r.colonist, r.job, r.carry, r.needs, r.wary, r.practice, r.urge));
        }
        world.insert_resource(state);
        let mut pass = world.resource_mut::<ColonyPass>();
        pass.dropped_on_load += unbound;
        pass.orphans_on_load += set_down;
    }
    for n in armed {
        fauna.body_mut(n).founder_state.spear_equipped = true;
    }
    Ok(Attached { bound, set_down })
}

/// The animal layer's tick (0 when it has no core yet).
fn tick_of(world: &EcsWorld) -> u64 {
    world.get_resource::<cubarium_voxel_fauna::FaunaCore>().map_or(0, |c| c.tick())
}

/// The colony's save codec ([`SaveExt`]).
pub struct ColonyCodec;

impl SaveExt for ColonyCodec {
    fn name(&self) -> &'static str {
        SAVE_NAME
    }

    fn save(&self, world: &EcsWorld) -> Option<Vec<u8>> {
        let bodies = body_records(world);
        let state = world.get_resource::<ColonyState>().cloned().unwrap_or_default();
        if bodies.is_empty() && state.is_empty() {
            return None;
        }
        Some(cubarium_voxel::statecodec::encode(&ColonySave::of(&state, bodies)))
    }

    fn load(&self, world: &mut EcsWorld, bytes: &[u8]) -> anyhow::Result<()> {
        // Every check before the first write, so a refusal leaves the world as it was.
        let (mut state, bodies) = read(bytes)?.into_state();
        let mut placed = Vec::with_capacity(bodies.len());
        let mut gone = Vec::new();
        let mut orphans = 0u32;
        for r in bodies {
            match world.resource::<IdIndex>().get(r.id) {
                Some(e) => placed.push((r, e)),
                None => {
                    gone.push(r.id);
                    for h in [r.carry.load, r.carry.spear].into_iter().flatten() {
                        state.put_loose(h, r.at);
                        orphans += 1;
                    }
                }
            }
        }
        if !gone.is_empty() {
            eprintln!("colony: dropped {} colonist records whose bodies no longer stand ({gone:?}); {orphans} carries set down", gone.len());
            forget(&mut state, &gone, tick_of(world));
        }
        // A claim on an animal that no longer stands (one that died while no codec was
        // installed) is released too: a claim is a live reservation.
        let stands = |id: u64| world.resource::<IdIndex>().get(id).is_some();
        state.claims.0.retain(|t, _| !matches!(*t, Target::Animal(a) if !stands(a)));
        for (r, e) in placed {
            world.entity_mut(e).insert((r.colonist, r.job, r.carry, r.needs, r.wary, r.practice, r.urge));
        }
        {
            let mut pass = world.get_resource_or_insert_with(ColonyPass::default);
            pass.dropped_on_load += gone.len() as u32;
            pass.orphans_on_load += orphans;
        }
        world.insert_resource(state);
        Ok(())
    }

    /// The claims of, and on, bodies that left; their reservations, designations and ops.
    fn departed(&self, world: &mut EcsWorld, ids: &[u64]) {
        let tick = tick_of(world);
        if let Some(mut state) = world.get_resource_mut::<ColonyState>() {
            forget(&mut state, ids, tick);
        }
    }

    /// A colonist leaving for good with a load sets it down where it stood, a loose item under
    /// its own stock id, so the colony's holdings are kept. A lift keeps its carry instead.
    fn leaving(&self, world: &mut EcsWorld, ids: &[u64]) {
        let set_down: Vec<(Held, [f64; 3])> = {
            let index = world.resource::<IdIndex>();
            ids.iter()
                .filter_map(|&id| {
                    let e = world.entity(index.get(id)?);
                    let carry = e.get::<Carry>()?;
                    let p = e.get::<Body>()?.0.pose;
                    Some([carry.load.clone(), carry.spear.clone()].into_iter().flatten().map(move |h| (h, [p.x, p.y_m, p.z])))
                })
                .flatten().collect()
        };
        if set_down.is_empty() {
            return;
        }
        let mut state = world.get_resource_or_insert_with(ColonyState::default);
        for (held, at) in set_down {
            state.items.put(LooseItem { stock: held, at });
        }
    }

    /// A lifted colonist's components (its claims are released when it departs: it is off the
    /// world), its carry with it.
    fn lift(&self, world: &EcsWorld, ids: &[u64]) -> Option<Vec<u8>> {
        let index = world.resource::<IdIndex>();
        let records: Vec<BodyRecord> = ids
            .iter()
            .filter_map(|&id| {
                let e = world.entity(index.get(id)?);
                let at = e.get::<Body>().map_or([0.0; 3], |b| [b.0.pose.x, b.0.pose.y_m, b.0.pose.z]);
                Some(BodyRecord { id, colonist: *e.get::<Colonist>()?, job: *e.get::<Job>()?, carry: e.get::<Carry>()?.clone(), needs: *e.get::<Needs>()?, at, wary: e.get::<Wary>().cloned().unwrap_or_default(), practice: e.get::<Practice>().copied().unwrap_or_default(), urge: e.get::<Urge>().copied().unwrap_or_default() })
            })
            .collect();
        (!records.is_empty()).then(|| cubarium_voxel::statecodec::encode(&records))
    }

    /// The lifted colonists' components back on their entities.
    fn reenter(&self, world: &mut EcsWorld, bytes: &[u8]) -> anyhow::Result<()> {
        let records: Vec<BodyRecord> =
            cubarium_voxel::statecodec::decode(bytes).map_err(|e| anyhow::anyhow!("lifted colonist records do not read: {e}"))?;
        for r in records {
            let e = world.resource::<IdIndex>().get(r.id).ok_or_else(|| anyhow::anyhow!("lifted colonist {} has no entity", r.id))?;
            world.entity_mut(e).insert((r.colonist, r.job, r.carry, r.needs, r.wary, r.practice, r.urge));
        }
        Ok(())
    }
}

/// READ-APART: a colony read apart from a layer whose animals this build cannot read, and
/// attached to new bodies.
#[cfg(test)]
mod read_apart_tests {
    use super::*;
    use cubarium_voxel::{Command as WorldCommand, Config, Material, World};
    use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Founder, Placed, Spot};
    use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

    use crate::designate::DesignationKind;
    use crate::ops::Request;
    use crate::stock::{BioFood, Spear, Stock, StockId};

    const VOXEL_M: f64 = 0.25;

    fn world() -> World {
        let mut world = World::empty(Config { width: 16, height: 8, depth: 16, voxel_m: VOXEL_M, ..Config::default() });
        for x in 0..16 {
            for z in 0..16 {
                world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
            }
        }
        world
    }

    fn body(fauna: &mut Fauna, world: &World, flora: &Flora, founder: Founder, x: u32, z: u32) -> u64 {
        match fauna.place_body(world, flora, founder, Spot::Face(Site { x, y: 1, z }), BodySpec::default()).unwrap() {
            Placed::Body { id, .. } => id,
            other => panic!("not a body: {other:?}"),
        }
    }

    fn meat(organic: f64) -> Stock {
        Stock::bio(BioFood::Meat, Taken { organic, mineral: 0.01 * organic, energy: 4.0 * organic })
    }

    struct Old {
        bytes: Vec<u8>,
        state: ColonyState,
        records: Vec<BodyRecord>,
        colonists: [u64; 3],
        dig: u64,
        set_down_op_stock: StockId,
    }

    /// An old layer: dummy bodies first (so its colonists' ids are not the new layer's), a prey
    /// body, three colonists; a store with provisions, a loose item, carries (one a spear), an
    /// open dig, a hunt and a butcher order on the prey, claims, a reservation, a shunned
    /// target, a colonist's pending op with a stock, a dev op on the prey's remains, a receipt.
    fn old_layer(world: &World, flora: &Flora) -> Old {
        let mut fauna = Fauna::new(FaunaConfig::default());
        fauna.ecs_mut().insert_resource(crate::Geometry::new(world.config()));
        for x in 0..4 {
            body(&mut fauna, world, flora, Founder::Colonist, x, 12);
        }
        let prey = body(&mut fauna, world, flora, Founder::Browser, 10, 10);
        let colonists = [2, 4, 6].map(|x| {
            let id = body(&mut fauna, world, flora, Founder::Colonist, x, 4);
            crate::make_colonist(&mut fauna, id).unwrap();
            id
        });
        let [a, b, c] = colonists;
        let store = crate::place_store(&mut fauna, [1.0, 0.5, 1.0], VOXEL_M, 100.0).unwrap();
        crate::provision(&mut fauna, store, 3, 600.0).unwrap();
        let item = crate::place_item(&mut fauna, meat(0.2), [2.0, 0.5, 2.0]).unwrap();
        crate::give_carry(&mut fauna, a, meat(0.1)).unwrap();
        crate::set_practice(&mut fauna, a, crate::Practice { hunt: 3, butcher: 2 }).unwrap();
        let dig = crate::offer(&mut fauna, DesignationKind::Dig { cells: vec![[8, 1, 8]] }, None, true).unwrap();
        let hunt = crate::offer(&mut fauna, DesignationKind::Hunt { animal: prey }, None, true).unwrap();
        crate::offer(&mut fauna, DesignationKind::Butcher { remains: prey, site: Site { x: 10, y: 1, z: 10 } }, None, true).unwrap();
        let tick = fauna.tick();
        let set_down_op_stock;
        {
            let ecs = fauna.ecs_mut();
            let e = ecs.resource::<IdIndex>().get(b).unwrap();
            {
                let mut e = ecs.entity_mut(e);
                e.get_mut::<Carry>().unwrap().spear = None;
                e.get_mut::<Needs>().unwrap().hunger = 0.25;
                e.get_mut::<Job>().unwrap().designation = Some(hunt);
            }
            let mut state = ecs.resource_mut::<ColonyState>();
            let spear = state.ids.take();
            let op = state.ids.take();
            set_down_op_stock = state.ids.take();
            let dev = state.ids.take();
            let read = state.ids.take();
            state.designations.get_mut(hunt).unwrap().status = Status::Claimed(b);
            state.claims.0.insert(Target::Animal(prey), b);
            state.claims.0.insert(Target::Designation(hunt), b);
            state.claims.0.insert(Target::Item(item), a);
            state.reservations.0.insert(a, Reservation { qty: 0.1, store: Some(store), room: 0.1, measure: Default::default(), cistern: None });
            state.shunned.insert((c, Target::Animal(prey)), tick + 100);
            state.ops.0.insert(op, Op { id: op, colonist: Some(c), generation: 0, request: Request::SetDown, at: [3.0, 0.5, 3.0], stock: Some(Held { id: set_down_op_stock, stock: meat(0.05) }), tick, deferred_since: None });
            state.ops.0.insert(dev, Op { id: dev, colonist: None, generation: 0, request: Request::Butcher { remains: prey }, at: [2.5, 0.5, 2.5], stock: None, tick, deferred_since: None });
            state.receipts.0.insert(read, Receipt { op: read, colonist: Some(a), tick, outcome: Outcome::Rejected(Reject::Cancelled) });
            drop(state);
            let e = ecs.resource::<IdIndex>().get(b).unwrap();
            let held = Held { id: spear, stock: Stock::Spears(vec![Spear { wood: Taken { organic: 0.1, mineral: 0.0, energy: 0.4 }, stone: 1, parcels: Vec::new() }]) };
            ecs.entity_mut(e).get_mut::<Carry>().unwrap().spear = Some(held);
        }
        let bytes = fauna.save();
        // The old layer is a valid save of this build: it reads back with its colony.
        let mut back = Fauna::load(&bytes).unwrap();
        crate::install(&mut back).expect("the fixture's colony validates");
        let state = crate::state(&fauna);
        let records = body_records(fauna.ecs());
        assert_eq!(records.iter().map(|r| r.id).collect::<Vec<_>>(), colonists);
        Old { bytes, state, records, colonists, dig, set_down_op_stock }
    }

    /// The colony's bytes out of the old layer with its animal schema faked one higher.
    fn colony_apart(old: &[u8]) -> Vec<u8> {
        let raw = cubarium_voxel::savefile::decompress(old).unwrap().into_owned();
        let other = cubarium_voxel::statecodec::retag(&raw, cubarium_voxel_fauna::SCHEMA + 1).unwrap();
        assert!(Fauna::load(&other).is_err(), "the faked schema does not read");
        let exts = cubarium_voxel_fauna::exts_apart(&other).unwrap();
        exts.into_iter().find(|(n, _)| n == SAVE_NAME).expect("the colony's entry").1
    }

    #[test]
    fn detach_releases_every_animal_id_and_keeps_the_rest() {
        let (world, flora) = (world(), Flora::new(FloraConfig::default()));
        let old = old_layer(&world, &flora);
        let [a, b, c] = old.colonists;
        let d = detach(&colony_apart(&old.bytes), 77).unwrap();
        assert_eq!((d.buildings(), d.stores()), (1, 1));
        assert_eq!(d.colonists.iter().map(|r| r.id).collect::<Vec<_>>(), old.colonists);
        for (r, o) in d.colonists.iter().zip(&old.records) {
            assert_eq!((r.carry.clone(), r.needs, r.practice, r.wary.clone(), r.urge, r.at), (o.carry.clone(), o.needs, o.practice, o.wary.clone(), o.urge, o.at));
            assert_eq!((r.job.kind, r.job.designation, r.job.op, r.job.target), (crate::JobKind::Idle, None, None, None));
        }
        let s = d.state();
        assert_eq!((s.buildings.clone(), s.stores.clone(), s.ledger, s.ids), (old.state.buildings.clone(), old.state.stores.clone(), old.state.ledger, old.state.ids));
        assert!(s.claims.0.is_empty() && s.reservations.0.is_empty() && s.shunned.is_empty());
        let kinds: Vec<_> = s.designations.list.iter().map(|d| (d.id, d.status)).collect();
        assert_eq!(kinds, vec![(old.dig, Status::Open)], "only the dig is kept");
        assert!(s.ops.0.is_empty(), "the colonist's op and the dev butcher are cancelled");
        assert!(s.receipts.0.values().all(|r| r.colonist.is_none()));
        // The cancelled op's stock lies loose beside the item that was loose.
        let mut loose: Vec<_> = old.state.items.0.iter().map(|i| i.stock.id).collect();
        loose.push(old.set_down_op_stock);
        loose.sort_unstable();
        assert_eq!(s.items.0.iter().map(|i| i.stock.id).collect::<Vec<_>>(), loose);
        // No colony record names an old colonist.
        let names = |id: u64| format!("{s:?}").contains(&format!("Claimed({id})"));
        assert!(![a, b, c].iter().any(|&id| names(id)));
    }

    #[test]
    fn attached_to_new_bodies_the_colony_saves_and_reads_back() {
        let (world, flora) = (world(), Flora::new(FloraConfig::default()));
        let old = old_layer(&world, &flora);
        let [a, b, c] = old.colonists;
        let d = detach(&colony_apart(&old.bytes), 0).unwrap();
        let kept = d.state().clone();
        let mut fauna = Fauna::new(FaunaConfig::default());
        let x = body(&mut fauna, &world, &flora, Founder::Colonist, 3, 3);
        let y = body(&mut fauna, &world, &flora, Founder::Colonist, 5, 3);
        assert!(![a, b, c].contains(&x) && ![a, b, c].contains(&y));
        let done = attach(&mut fauna, d, &[(a, Some(x)), (b, Some(y)), (c, None)]).unwrap();
        let c_carry = old.records.iter().find(|r| r.id == c).unwrap().carry.clone();
        let c_stocks = [&c_carry.load, &c_carry.spear].iter().filter(|h| h.is_some()).count() as u32;
        assert_eq!(done, Attached { bound: 2, set_down: c_stocks });
        assert_eq!(crate::colonists(&fauna).iter().map(|(id, _)| *id).collect::<Vec<_>>(), vec![x, y]);
        for (old_id, new_id) in [(a, x), (b, y)] {
            let o = old.records.iter().find(|r| r.id == old_id).unwrap();
            let (_, job, carry, needs) = crate::colonist(&fauna, new_id).unwrap();
            assert_eq!((carry, needs, crate::practice(&fauna, new_id).unwrap()), (o.carry.clone(), o.needs, o.practice));
            assert_eq!(job.kind, crate::JobKind::Idle);
        }
        let view = fauna.view();
        let equipped = |id: u64| view.animal(id).unwrap().founder_state.spear_equipped;
        assert!(equipped(y) && !equipped(x), "the spear's carrier is armed");
        // Saved and read back: the colony's own validation passes, and it holds what it held.
        let again = fauna.save();
        let mut back = Fauna::load(&again).unwrap();
        crate::install(&mut back).expect("the attached colony validates on reload");
        let s = crate::state(&back);
        assert_eq!((s.buildings.clone(), s.stores.clone(), s.designations.list.clone()), (kept.buildings.clone(), kept.stores.clone(), kept.designations.list.clone()));
        let mut want = kept.items.0.iter().map(|i| i.stock.id).collect::<Vec<_>>();
        want.extend([&c_carry.load, &c_carry.spear].into_iter().flatten().map(|h| h.id));
        want.sort_unstable();
        assert_eq!(s.items.0.iter().map(|i| i.stock.id).collect::<Vec<_>>(), want, "c's carry lies loose");
        assert_eq!(crate::colonists(&back).iter().map(|(id, _)| *id).collect::<Vec<_>>(), vec![x, y]);
    }

    #[test]
    fn attach_checks_before_it_writes_and_detach_refuses_another_colony_schema() {
        let (world, flora) = (world(), Flora::new(FloraConfig::default()));
        let old = old_layer(&world, &flora);
        let [a, b, _] = old.colonists;
        let bytes = colony_apart(&old.bytes);
        let mut fauna = Fauna::new(FaunaConfig::default());
        let x = body(&mut fauna, &world, &flora, Founder::Colonist, 3, 3);
        for bad in [vec![(a, Some(x)), (b, Some(x))], vec![(a, Some(x + 100))], vec![(a, Some(x)), (a, None)]] {
            assert!(attach(&mut fauna, detach(&bytes, 0).unwrap(), &bad).is_err(), "{bad:?}");
            assert!(crate::colonists(&fauna).is_empty());
            assert!(fauna.ecs().get_resource::<ColonyState>().is_none_or(ColonyState::is_empty));
        }
        attach(&mut fauna, detach(&bytes, 0).unwrap(), &[(a, Some(x))]).unwrap();
        assert!(attach(&mut fauna, detach(&bytes, 0).unwrap(), &[]).is_err(), "a second colony");
        let newer = cubarium_voxel::statecodec::retag(&bytes, COLONY_SCHEMA + 1).unwrap();
        assert!(detach(&newer, 0).is_err());
        assert!(detach(&bytes[..bytes.len() / 2], 0).is_err(), "damaged");
    }
}
