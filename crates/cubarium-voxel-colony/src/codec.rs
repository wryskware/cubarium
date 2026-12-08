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
        use cubarium_voxel::statecodec::{Head, head};
        match head(bytes) {
            Some(Head::Named(COLONY_SCHEMA)) => {}
            Some(Head::Named(schema)) => anyhow::bail!("colony save schema {schema} is not {COLONY_SCHEMA}: start a fresh world"),
            Some(Head::Positional(tag)) => anyhow::bail!("{}", cubarium_voxel::statecodec::positional_refusal("colony", tag)),
            None => anyhow::bail!("not a colony save"),
        }
        let save: ColonySave =
            cubarium_voxel::statecodec::decode(bytes).map_err(|e| anyhow::anyhow!("the colony save does not read: {e}"))?;
        // Every check before the first write, so a refusal leaves the world as it was.
        save.validate().map_err(|e| anyhow::anyhow!("invalid colony save — {e}"))?;
        let (mut state, bodies) = save.into_state();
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
