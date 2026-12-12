//! **Beacons** (BEACONS, ORDERS-SIM-B1; Wrysk, 2026-10-22, `design/colony-orders-brainstorm-2026-10-22.md`
//! "Wrysk's reactions", "Combined model", §3 Beacons): the brush is for one-off touches; a beacon
//! is **ongoing work in an area** — a job (fell, gather, hunt), a radius, an optional "until"
//! (his example: "fell until 20 logs are stored") and a crew size. "Colonists work outward from
//! the beacon, nearest first": a designation that grows outward instead of a fixed box.
//!
//! **An order like any other.** A beacon is placed by an edit and flown out by a drone from the
//! colony's first store exactly as a painted order is ([`crate::designate::drone`]); it works
//! from the tick its drone arrives (`instant`: at once, dev and tests). It carries priority dots,
//! and every order it opens carries them, so each is an offer weighed by the offer rule
//! (`crate::offer`) like every other.
//!
//! **It grows outward** ([`upkeep`], one serial step of the colony boundary before the
//! assignment pass). While a delivered beacon has fewer than `crew` of its own orders open or
//! taken, its scan opens the next targets nearest its centre within its radius (horizontal
//! cells, x wrapped, z too on a torus; ties by target id), by the brush's own filters
//! ([`crate::brush`]): fell, a fellable stand; gather, a site holding something to take, one
//! order naming the nearest `beacons.gather_sites` of them; hunt, a body the brush paints that
//! a colonist can hunt ([`crate::quarry::can_hunt`]). A target another order already names is
//! not opened twice. Targets that appear later (fruit ripens, prey walks in) are found by the
//! next scan: one each `beacons.scan_s`, a bounded search of its own radius (the stands' and
//! grounds' site order, a slab per column of x in reach; the bodies for a hunt), never a
//! whole-world pass per tick.
//!
//! **No stall.** An order of a beacon that stays open while a free colonist searches for work
//! and does not take it — every free colonist refused it, could not reach it, or found it not
//! worth the walk — or that a searcher (a hungry one too) refused or found closed to it, counts
//! those searched ticks; once they reach `beacons.stale_s` the order is
//! **withdrawn** (removed, as nobody holds it) and its target skipped by the beacon's scans for
//! `beacons.skip_s`, so its crew slot goes to the next target. Ticks with nobody searching
//! (all busy, asleep or fleeing), or only hungry colonists after food work it is not, do not
//! count: an order waiting for hands is not stuck. A
//! target that turns impossible goes the same way (an unreachable one: the searchers pass it),
//! or closes as its order does (gone: `target_gone`); a gather order whose sites hold nothing
//! closes too (done once someone worked it, gone if not).
//!
//! **Until.** Optional: the colony's stores holding at least `items` of an item (item units, the
//! query's), or `n` of its orders finished (a fell felled, a hunt's kill handed on, a gather's
//! sites taken). When met, the beacon **finishes**: its open untaken orders close (removed),
//! taken ones run to their end. Without one it stays until removed.
//!
//! **Visible to the AI** (the colony query, `crate::query::BeaconRow`): its state in the orders'
//! vocabulary — not delivered (its drone in flight, or failed), working (a colonist holds one of
//! its orders), waiting (why: [`Wait`]), done — its done count, its open and taken orders, and
//! the ticks it was placed, arrived and finished. A beacon's look is Wrysk's: nothing here draws.

use cubarium_voxel_fauna::{Fauna, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::Site;
use serde::{Deserialize, Serialize};

use crate::assign::Target;
use crate::boundary::Ctx;
use crate::designate::{Blocked, Delivery, Designation, DesignationKind, Status};
use crate::query::BrushKind;
use crate::stock::{Cell, Item};
use crate::ColonyState;

/// **A beacon's stop condition** (module note). `{"stored": {"item": "wood", "items": 20}}` or
/// `{"done": 5}`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Until {
    /// The colony's stores hold at least `items` of `item`, in item units (the query's
    /// `StockRow::items`, `fauna.settlement.units`).
    Stored { item: Item, items: f64 },
    /// `n` of its orders finished.
    Done(u32),
}

impl Until {
    /// Whether it holds a finite, non-negative amount.
    pub fn valid(&self) -> bool {
        match *self {
            Until::Stored { items, .. } => items.is_finite() && items >= 0.0,
            Until::Done(_) => true,
        }
    }
}

/// **A target a beacon opened** (or skips): a stand to fell, a site to gather, an animal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aim {
    Stand(u64),
    Site(Site),
    Animal(u64),
}

/// **One of a beacon's orders**: its designation, the targets it names, the boundary ticks a free
/// colonist searched for work and left it open (module note: no stall), and whether a colonist
/// ever took it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BeaconOrder {
    pub id: u64,
    pub aims: Vec<Aim>,
    #[serde(default)]
    pub idle: u64,
    #[serde(default)]
    pub worked: bool,
}

/// **A skipped target**: not opened again by its beacon before tick `until`. `stale`: withdrawn
/// because nobody took it (else the AI cancelled its order).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Skip {
    pub aim: Aim,
    pub until: u64,
    #[serde(default)]
    pub stale: bool,
}

/// **A beacon** (module note). Saved by field name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Beacon {
    pub id: u64,
    pub colony: u64,
    pub kind: BrushKind,
    /// Its centre cell (canonical: x in the world, z too).
    pub at: Cell,
    /// Horizontal cells round its centre, x wrapped (z on a torus), as the brush's radius.
    pub radius: f64,
    /// How many of its orders it keeps open or taken at once, at least 1.
    pub crew: u32,
    #[serde(default)]
    pub until: Option<Until>,
    /// Its priority dots, which its orders carry.
    pub priority: u8,
    /// The tick it was placed (or last moved).
    pub since: u64,
    /// How it reached the colony (its drone).
    pub delivery: Delivery,
    /// The drone's launch origin in metres.
    #[serde(default)]
    pub delivery_from: Option<[f64; 3]>,
    /// The tick its drone arrived (none before).
    #[serde(default)]
    pub arrived: Option<u64>,
    /// The tick of its next scan.
    #[serde(default)]
    pub next_scan: u64,
    /// Its orders not yet ended, by id.
    #[serde(default)]
    pub orders: Vec<BeaconOrder>,
    /// Its orders finished (the until's count).
    #[serde(default)]
    pub done: u32,
    /// Its orders withdrawn for nobody taking them.
    #[serde(default)]
    pub withdrawn: u32,
    /// The targets its scans skip for now.
    #[serde(default)]
    pub skip: Vec<Skip>,
    /// The tick its until was met (it opens nothing more).
    #[serde(default)]
    pub finished: Option<u64>,
}

impl Beacon {
    /// Its centre in metres (the cell's centre).
    pub fn centre(&self, voxel_m: f64) -> [f64; 3] {
        let c = |v: u32| (f64::from(v) + 0.5) * voxel_m;
        [c(self.at[0]), c(self.at[1]), c(self.at[2])]
    }
}

/// The beacons, sorted by id (saved).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Beacons(pub Vec<Beacon>);

impl Beacons {
    pub fn get(&self, id: u64) -> Option<&Beacon> {
        self.0.binary_search_by_key(&id, |b| b.id).ok().map(|k| &self.0[k])
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Beacon> {
        self.0.binary_search_by_key(&id, |b| b.id).ok().map(move |k| &mut self.0[k])
    }

    /// Whether any beacon still works (one not finished): the boundary prepares routes for it.
    pub fn working(&self) -> bool {
        self.0.iter().any(|b| b.finished.is_none())
    }
}

/// **Why a delivered beacon nobody works waits** (the query's `why`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wait {
    /// Its scan finds nothing more to open within its radius, and nobody holds what it opened.
    NothingInReach,
    /// Its crew of orders is open, waiting for colonists to take them.
    CrewFull,
    /// Every order it has open was refused, or it withdrew them all for nobody taking them.
    AllRefused,
}

impl Wait {
    pub fn name(self) -> &'static str {
        match self {
            Wait::NothingInReach => "nothing_in_reach",
            Wait::CrewFull => "crew_full",
            Wait::AllRefused => "all_refused",
        }
    }
}

/// **A beacon's state** in the orders' vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeaconState {
    NotDelivered,
    Working,
    Waiting(Wait),
    Done,
}

impl BeaconState {
    pub fn name(self) -> &'static str {
        match self {
            BeaconState::NotDelivered => "not_delivered",
            BeaconState::Working => "working",
            BeaconState::Waiting(_) => "waiting",
            BeaconState::Done => "done",
        }
    }
}

/// Beacon `b`'s orders by status in `state`: `(open, taken)`, rising id.
pub fn orders_of(state: &ColonyState, b: &Beacon) -> (Vec<u64>, Vec<u64>) {
    let (mut open, mut taken) = (Vec::new(), Vec::new());
    for o in &b.orders {
        match state.designations.get(o.id).map(|d| d.status) {
            Some(Status::Open) => open.push(o.id),
            Some(Status::Claimed(_)) => taken.push(o.id),
            _ => {}
        }
    }
    (open, taken)
}

/// **Beacon `b`'s state at `tick`** (module note): done once finished; not delivered while its
/// drone flies (or failed); working while a colonist holds one of its orders; else waiting — all
/// refused when each of its open orders was refused (or, with none open, it withdrew some for
/// nobody taking them), crew full when its crew of orders is open, else nothing in reach.
pub fn state_of(state: &ColonyState, b: &Beacon, tick: u64) -> BeaconState {
    if b.finished.is_some() {
        return BeaconState::Done;
    }
    if !b.delivery.delivered(tick) {
        return BeaconState::NotDelivered;
    }
    let (open, taken) = orders_of(state, b);
    if !taken.is_empty() {
        return BeaconState::Working;
    }
    let refused = |id: &u64| state.designations.get(*id).is_some_and(|d| !d.refusals.is_empty());
    let wait = if (!open.is_empty() && open.iter().all(refused)) || (open.is_empty() && b.skip.iter().any(|s| s.stale && s.until > tick)) {
        Wait::AllRefused
    } else if open.len() >= b.crew.max(1) as usize {
        Wait::CrewFull
    } else {
        Wait::NothingInReach
    };
    BeaconState::Waiting(wait)
}

/// **Whether beacon `b`'s until is met** in `state` (item units `units`).
pub fn until_met(state: &ColonyState, b: &Beacon, units: &cubarium_voxel_fauna::ItemUnits) -> bool {
    match b.until {
        None => false,
        Some(Until::Done(n)) => b.done >= n,
        Some(Until::Stored { item, items }) => {
            let held: f64 = state.stores.0.iter().flat_map(|s| s.lots.iter()).filter(|h| h.stock.item() == item).map(|h| h.stock.items(units)).sum();
            held + 1e-9 >= items
        }
    }
}

// ------------------------------------------------------------------ the boundary's steps

/// **The beacons' serial step** (module note), before the assignment pass: each beacon's orders
/// booked (finished, gone, emptied), its arrival noted, its until weighed, and on its scan tick
/// its stale orders withdrawn and its crew filled from the targets nearest its centre.
pub(crate) fn upkeep(f: &Ctx<'_>, state: &mut ColonyState) {
    if state.beacons.0.is_empty() {
        return;
    }
    let mut beacons = std::mem::take(&mut state.beacons.0);
    for b in &mut beacons {
        tend(f, state, b);
    }
    state.beacons.0 = beacons;
}

/// **After the assignment pass**: `free` when a free colonist searched for work this pass (an
/// idle one, awake, not fleeing, its needs met), `declined` the orders a searcher (a hungry one
/// too) refused or found closed to it: each beacon order left open while a free colonist
/// searched, or declined, counts one searched tick; a taken one is worked, its count cleared.
pub(crate) fn after_pass(state: &mut ColonyState, free: bool, declined: &[u64]) {
    let ColonyState { beacons, designations, .. } = state;
    for b in &mut beacons.0 {
        for o in &mut b.orders {
            match designations.get(o.id).map(|d| d.status) {
                Some(Status::Open) if free || declined.binary_search(&o.id).is_ok() => o.idle = o.idle.saturating_add(1),
                Some(Status::Claimed(_)) => {
                    o.idle = 0;
                    o.worked = true;
                }
                _ => {}
            }
        }
    }
}

fn tend(f: &Ctx<'_>, state: &mut ColonyState, b: &mut Beacon) {
    let tick = f.tick;
    let k = &f.knobs.beacons;
    let skip_until = tick.saturating_add(SettlementConfig::ticks(k.skip_s, TICK_HZ));
    book(f, state, b, skip_until);
    if b.finished.is_some() || !b.delivery.delivered(tick) {
        return;
    }
    if b.arrived.is_none() {
        b.arrived = Some(match b.delivery {
            Delivery::Drone { eta } => eta.min(tick),
            _ => tick,
        });
    }
    if until_met(state, b, &f.knobs.units) {
        // Its open untaken orders close; the taken ones run to their end.
        let (open, _) = orders_of(state, b);
        for id in &open {
            state.designations.remove(*id);
            state.claims.0.remove(&Target::Designation(*id));
        }
        b.orders.retain(|o| !open.contains(&o.id));
        b.finished = Some(tick);
        return;
    }
    if tick < b.next_scan {
        return;
    }
    b.next_scan = tick.saturating_add(SettlementConfig::ticks(k.scan_s, TICK_HZ).max(1));
    // No stall: an order free colonists left open for `stale_s` of searching is withdrawn.
    let stale = SettlementConfig::ticks(k.stale_s, TICK_HZ).max(1);
    let mut gone = Vec::new();
    for o in &b.orders {
        if o.idle >= stale && state.designations.get(o.id).is_some_and(|d| d.status == Status::Open) {
            gone.push(o.id);
        }
    }
    for id in &gone {
        state.designations.remove(*id);
        state.claims.0.remove(&Target::Designation(*id));
        if let Some(o) = b.orders.iter().find(|o| o.id == *id) {
            b.skip.extend(o.aims.iter().map(|&aim| Skip { aim, until: skip_until, stale: true }));
        }
        b.withdrawn = b.withdrawn.saturating_add(1);
    }
    b.orders.retain(|o| !gone.contains(&o.id));
    b.skip.retain(|s| s.until > tick);
    let want = (b.crew.max(1) as usize).saturating_sub(b.orders.len());
    if want == 0 {
        return;
    }
    for (aims, kind) in targets(f, state, b, want) {
        let id = state.ids.take();
        let mut d = Designation::new(id, kind, tick, b.priority, Delivery::Instant);
        d.beacon = Some(b.id);
        state.designations.push(d);
        b.orders.push(BeaconOrder { id, aims, idle: 0, worked: false });
    }
}

/// Beacon `b`'s orders booked: one finished is counted (done) and dropped; one gone (removed by
/// a cancel: its targets skipped until `skip_until`; closed for its target gone) dropped; a
/// gather order whose sites hold nothing closes (done once worked, gone if not); a taken one is
/// worked.
fn book(f: &Ctx<'_>, state: &mut ColonyState, b: &mut Beacon, skip_until: u64) {
    let mut keep = Vec::with_capacity(b.orders.len());
    for mut o in std::mem::take(&mut b.orders) {
        let Some(d) = state.designations.get_mut(o.id) else {
            b.skip.extend(o.aims.iter().map(|&aim| Skip { aim, until: skip_until, stale: false }));
            continue;
        };
        match d.status {
            Status::Done => {
                if o.worked && d.blocked != Some(Blocked::TargetGone) {
                    b.done = b.done.saturating_add(1);
                }
            }
            Status::Claimed(_) => {
                o.worked = true;
                o.idle = 0;
                keep.push(o);
            }
            Status::Open => {
                let spent = match &d.kind {
                    DesignationKind::Gather { sites } => !sites.iter().any(|&s| crate::brush::gather(f.flora, s)),
                    _ => false,
                };
                if !spent {
                    keep.push(o);
                    continue;
                }
                if o.worked {
                    d.status = Status::Done;
                    b.done = b.done.saturating_add(1);
                } else {
                    d.target_gone();
                }
            }
        }
    }
    b.orders = keep;
}

/// **The next targets** of beacon `b` (module note), nearest its centre first (ties by target
/// id), at most `want` orders: each a fell of a stand, a hunt of an animal, or a gather of the
/// nearest `gather_sites` sites, with the targets it names. None another order names, none it
/// skips.
fn targets(f: &Ctx<'_>, state: &ColonyState, b: &Beacon, want: usize) -> Vec<(Vec<Aim>, DesignationKind)> {
    let wrap = f.world.config.wrap();
    let (cx, cz) = (i64::from(b.at[0]), i64::from(b.at[2]));
    let r = b.radius.max(0.0);
    let dist = |x: u32, z: u32| -> Option<f64> {
        let dx = wrap.dx(cx, i64::from(x)) as f64;
        let dz = wrap.dz(cz, i64::from(z)) as f64;
        let d = dx.hypot(dz);
        (d <= r).then_some(d)
    };
    let skipped = |aim: Aim| b.skip.iter().any(|s| s.aim == aim && s.until > f.tick);
    // What other orders already name (not done).
    let live = state.designations.list.iter().filter(|d| d.status != Status::Done);
    let mut named: std::collections::BTreeSet<Aim> = std::collections::BTreeSet::new();
    for d in live {
        match &d.kind {
            DesignationKind::Fell { stand, .. } => {
                named.insert(Aim::Stand(*stand));
            }
            DesignationKind::Hunt { animal } => {
                named.insert(Aim::Animal(*animal));
            }
            DesignationKind::Gather { sites } => named.extend(sites.iter().map(|&s| Aim::Site(s))),
            _ => {}
        }
    }
    let free = |aim: Aim| !named.contains(&aim) && !skipped(aim);
    // The columns of x in reach, each once (the window's half-width held to half the ring).
    let rx = (r.ceil() as i64).min(i64::from(wrap.width / 2));
    let xs: std::collections::BTreeSet<u32> = (-rx..=rx).map(|dx| wrap.x(cx + dx)).collect();
    let flora = f.flora.view();
    let mut ranked: Vec<(f64, Aim, Site)> = Vec::new();
    match b.kind {
        BrushKind::Fell | BrushKind::Gather => {
            let mut sites: Vec<(f64, Site)> = Vec::new();
            for &x in &xs {
                let a = flora.stands.partition_point(|s| s.site.x < x);
                let e = flora.stands.partition_point(|s| s.site.x <= x);
                for s in flora.stands.range(a..e) {
                    let Some(d) = dist(s.site.x, s.site.z) else { continue };
                    if b.kind == BrushKind::Fell {
                        if free(Aim::Stand(s.id)) && crate::brush::fell(f.flora, s.id, s.site) {
                            ranked.push((d, Aim::Stand(s.id), s.site));
                        }
                    } else {
                        sites.push((d, s.site));
                    }
                }
                if b.kind == BrushKind::Gather {
                    let a = flora.ground.partition_point(|g| g.site.x < x);
                    let e = flora.ground.partition_point(|g| g.site.x <= x);
                    for g in &flora.ground[a..e] {
                        if let Some(d) = dist(g.site.x, g.site.z) {
                            sites.push((d, g.site));
                        }
                    }
                }
            }
            if b.kind == BrushKind::Gather {
                sites.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
                sites.dedup_by(|p, q| p.1 == q.1);
                ranked.extend(sites.into_iter().filter(|&(_, s)| free(Aim::Site(s)) && crate::brush::gather(f.flora, s)).map(|(d, s)| (d, Aim::Site(s), s)));
            }
        }
        BrushKind::Hunt => {
            for a in f.view.bodies() {
                let Some(d) = dist(a.site.x, a.site.z) else { continue };
                if crate::brush::hunt(a) && crate::quarry::can_hunt(f.config, a) && free(Aim::Animal(a.id)) && state.claims.holder(Target::Animal(a.id)).is_none() {
                    ranked.push((d, Aim::Animal(a.id), a.site));
                }
            }
        }
    }
    ranked.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    match b.kind {
        BrushKind::Gather => {
            let per = f.knobs.beacons.gather_sites.max(1) as usize;
            ranked.chunks(per).take(want).map(|c| (c.iter().map(|p| p.1).collect(), DesignationKind::Gather { sites: c.iter().map(|p| p.2).collect() })).collect()
        }
        _ => ranked
            .into_iter()
            .take(want)
            .filter_map(|(_, aim, site)| match aim {
                Aim::Stand(stand) => Some((vec![aim], DesignationKind::Fell { stand, site })),
                Aim::Animal(animal) => Some((vec![aim], DesignationKind::Hunt { animal })),
                Aim::Site(_) => None,
            })
            .collect(),
    }
}

// ------------------------------------------------------------------ the AI's edits

/// **A new beacon's terms** (the place edit's): its job, centre cell, radius, crew (the knob's
/// when none), until and dots (normal when none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Terms {
    pub kind: BrushKind,
    pub at: Cell,
    pub radius: f64,
    pub crew: Option<u32>,
    pub until: Option<Until>,
    pub dots: Option<u8>,
}

fn check(radius: Option<f64>, crew: Option<u32>, until: Option<&Until>) -> Result<(), String> {
    if radius.is_some_and(|r| !r.is_finite() || r < 0.0) {
        return Err("a beacon's radius must be finite and nonnegative".into());
    }
    if crew == Some(0) {
        return Err("a beacon's crew is at least 1".into());
    }
    if until.is_some_and(|u| !u.valid()) {
        return Err("a beacon's until must hold a finite, nonnegative amount".into());
    }
    Ok(())
}

/// The delivery of something placed at metres `to` at `tick`: at once when `instant`, else its
/// drone's ([`crate::designate::drone`]), with the drone's origin.
fn deliver(fauna: &Fauna, to: [f64; 3], instant: bool) -> Result<(Delivery, Option<[f64; 3]>), String> {
    if instant {
        return Ok((Delivery::Instant, None));
    }
    let g = crate::geometry(fauna)?;
    let state = fauna.ecs().resource::<ColonyState>();
    let knobs = fauna.config().settlement.orders;
    Ok((crate::designate::drone(state, Some(to), &knobs, fauna.tick(), g.wrap_m()), crate::designate::drone_origin(state)))
}

/// **Place a beacon** of `terms` (module note): an order like any other, flown out by a drone
/// unless `instant`. `at` must be a cell of the world. Its id. Between ticks only.
pub fn place(fauna: &mut Fauna, terms: Terms, instant: bool) -> Result<u64, String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    check(Some(terms.radius), terms.crew, terms.until.as_ref())?;
    let g = crate::geometry(fauna)?;
    if terms.at[0] >= g.width || terms.at[1] >= g.height || terms.at[2] >= g.depth {
        return Err("a beacon's cell is outside the world".into());
    }
    let knobs = fauna.config().settlement;
    let tick = fauna.tick();
    let probe = Beacon {
        id: 0,
        colony: crate::PLACEHOLDER_COLONY,
        kind: terms.kind,
        at: terms.at,
        radius: terms.radius,
        crew: terms.crew.unwrap_or(knobs.beacons.crew).max(1),
        until: terms.until,
        priority: knobs.orders.dots(terms.dots.unwrap_or(knobs.orders.normal)),
        since: tick,
        delivery: Delivery::Instant,
        delivery_from: None,
        arrived: None,
        next_scan: 0,
        orders: Vec::new(),
        done: 0,
        withdrawn: 0,
        skip: Vec::new(),
        finished: None,
    };
    let (delivery, from) = deliver(fauna, probe.centre(g.voxel_m), instant)?;
    let mut state = crate::state_mut(fauna)?;
    let id = state.ids.take();
    let next_scan = match delivery {
        Delivery::Drone { eta } => eta,
        _ => tick,
    };
    state.beacons.0.push(Beacon { id, delivery, delivery_from: from, next_scan, ..probe });
    Ok(id)
}

/// **Set beacon `id`'s terms**: any of its radius, crew, until (`Some(None)` clears it) and
/// dots (held to the levels; its orders not done take them too). A new radius or crew closes its
/// open untaken orders (taken ones run on). Its next scan is now, so the orders are refilled
/// within the new terms at the next boundary. Between ticks only.
pub fn set(fauna: &mut Fauna, id: u64, radius: Option<f64>, crew: Option<u32>, until: Option<Option<Until>>, dots: Option<u8>) -> Result<(), String> {
    check(radius, crew, until.as_ref().and_then(|u| u.as_ref()))?;
    let dots = dots.map(|d| fauna.config().settlement.orders.dots(d));
    let tick = fauna.tick();
    let mut state = crate::state_mut(fauna)?;
    let state = &mut *state;
    let b = state.beacons.get_mut(id).ok_or_else(|| format!("no beacon {id}"))?;
    // A new radius or crew closes its open untaken orders (taken ones run to their end), so
    // the scan below refills them, nearest first, within the new terms.
    if radius.is_some_and(|r| r != b.radius) || crew.is_some_and(|c| c != b.crew) {
        let open: Vec<u64> = b.orders.iter().filter(|o| state.designations.get(o.id).is_some_and(|d| d.status == Status::Open)).map(|o| o.id).collect();
        for d in &open {
            state.designations.remove(*d);
            state.claims.0.remove(&Target::Designation(*d));
        }
        b.orders.retain(|o| !open.contains(&o.id));
    }
    if let Some(r) = radius {
        b.radius = r;
    }
    if let Some(c) = crew {
        b.crew = c;
    }
    if let Some(u) = until {
        b.until = u;
    }
    if let Some(dots) = dots {
        b.priority = dots;
        for o in &b.orders {
            if let Some(d) = state.designations.get_mut(o.id)
                && d.status != Status::Done
            {
                d.priority = dots;
            }
        }
    }
    b.next_scan = b.next_scan.min(tick);
    Ok(())
}

/// **Move beacon `id` to cell `at`**: a drone flies it there (at once when `instant`); its open
/// untaken orders, in the old place, close (taken ones run to their end), and it scans from its
/// arrival. Between ticks only.
pub fn move_to(fauna: &mut Fauna, id: u64, at: Cell, instant: bool) -> Result<(), String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    let g = crate::geometry(fauna)?;
    if at[0] >= g.width || at[1] >= g.height || at[2] >= g.depth {
        return Err("a beacon's cell is outside the world".into());
    }
    let tick = fauna.tick();
    let centre = {
        let state = fauna.ecs().resource::<ColonyState>();
        let b = state.beacons.get(id).ok_or_else(|| format!("no beacon {id}"))?;
        Beacon { at, ..b.clone() }.centre(g.voxel_m)
    };
    let (delivery, from) = deliver(fauna, centre, instant)?;
    let mut state = crate::state_mut(fauna)?;
    let state = &mut *state;
    let b = state.beacons.get_mut(id).ok_or_else(|| format!("no beacon {id}"))?;
    let open: Vec<u64> = b.orders.iter().filter(|o| state.designations.get(o.id).is_some_and(|d| d.status == Status::Open)).map(|o| o.id).collect();
    for d in &open {
        state.designations.remove(*d);
    }
    b.orders.retain(|o| !open.contains(&o.id));
    b.at = at;
    b.since = tick;
    b.delivery = delivery;
    b.delivery_from = from;
    b.arrived = None;
    b.skip.clear();
    b.next_scan = match delivery {
        Delivery::Drone { eta } => eta,
        _ => tick,
    };
    Ok(())
}

/// **Beacon `id`'s orders not done** (its open and taken ones), what removing it cancels.
pub fn live_orders(state: &ColonyState, id: u64) -> Option<Vec<u64>> {
    let b = state.beacons.get(id)?;
    Some(b.orders.iter().filter(|o| state.designations.get(o.id).is_some_and(|d| d.status != Status::Done)).map(|o| o.id).collect())
}

/// **Remove beacon `id`** (its orders already cancelled by the caller, the way `Cancel` does
/// for others). Whether it was there.
pub fn remove(state: &mut ColonyState, id: u64) -> bool {
    let n = state.beacons.0.len();
    state.beacons.0.retain(|b| b.id != id);
    state.beacons.0.len() != n
}
