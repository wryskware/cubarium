//! **Stations and posts** (STATIONS-A; Wrysk, 2026-10-23, `design/colony-orders-brainstorm-2026-10-22.md`
//! "Wrysk's reactions", Stations): "it could be done via stations - like a hunters rack or whatever
//! and someone will do it (preferably whoever has the most hunting / fighting skills) because its
//! an open job role, rather than directly having to assign roles to a colonist. the rack also can
//! proxy for equipment (and even costume) for the role." On the worked proposal: "probably need an
//! upgrade path so that stations support more than a single worker".
//!
//! **The data.** A [`Station`] is a record pinned to its building (the plan's "workstations are
//! entities pinned to a cell": the building's origin cell), with its upgrade `level` (each level
//! adds `fauna.settlement.stations.posts_per_level` posts) and its [`Post`]s. The hunter's rack
//! ([`StationKind::HuntersRack`], building [`BuildingKind::HuntersRack`]) is the first. It carries
//! a **keep-this-much-meat dial** (`keep_days`: world days of a colonist's meat per standing
//! colonist, [`crate::provisions_per_colonist`]; a new rack takes `stations.rack_keep_days`).
//! Each colonist keeps its own [`Practice`]: a count per trade that grows with each kill (hunt)
//! and each cut (butcher), whatever made the work (a post or a painted order).
//!
//! **The rules** ([`upkeep`], one serial step at the start of the assignment pass):
//! - a station whose building is complete is **open** while the colony's stores hold less meat
//!   than its dial ([`keep`]);
//! - a **holder keeps its post** until the post closes, its body must eat or sleep (its job is an
//!   eat or a sleep, or it sleeps), or it leaves the world — never because someone better came;
//! - an open post with no holder goes to **the best-suited free colonist**: idle, awake, not
//!   fleeing, hands empty, holding no other post, not about to eat from a store, and taking the
//!   post as an offer at normal dots by the offer rule's own weigh (`crate::offer`: danger at the
//!   rack, hunger, tiredness). Ranked by its practice in the station's trade, then its fighting
//!   (its body's structure, what the strike machine hits with), then its bold score; ties by id.
//!   A post whose kit another colonist still holds waits for that colonist (it keeps it again
//!   when free and willing, or returns the kit).
//!
//! **The holder's work** (the assignment pass, after the body's needs): first the chain its trade
//! hands on to (a butcher order, a meat haul, a painted hunt), as offers like any order; else
//! the post's own work. **The kit** is an abstract held state ([`Kit`]): with the kit on the rack
//! it walks there and takes it (`jobs::kit`); with the kit in hand it picks a quarry — every
//! standing animal a colonist can hunt ([`crate::quarry::can_hunt`]: not a colonist, not a flyer,
//! big enough) on its route field, nearest first, each weighed as a hunt
//! offer by the offer rule ([`crate::offer::weigh`] with [`crate::offer::quarry`], hunger not
//! counted: a hunt is food work), so the rack inherits any change to that rule — and hunts the
//! first it accepts through an ordinary hunt order the station makes and the holder claims. The
//! hunt hands its kill to the butcher-and-haul chain as a painted hunt does. A colonist with a
//! kit and no post takes it back to the rack first. Nothing here scores or rewards an action:
//! the rules read the bodies' state and the stores.
//!
//! **Hunt parties** (HUNT-PARTY; Wrysk, 2026-10-25, option A: "The rack offers a hunt, and
//! colonists sign up for it. It starts once the party is big enough that each member, weighing
//! their own odds, is willing, and then they set off together"; `design/hunt-odds-2026-10-25.md`):
//! - **The leader** is the post's holder. When it accepts no quarry alone (today's weighing,
//!   unchanged), it weighs them all again at parties of 2, then 3, up to `stations.party_max`,
//!   never more seats than it has free colonists to fill (the post's own free test, [`free`]),
//!   nearest first at each size: the first quarry it accepts at the smallest party wins. A seat
//!   nobody holds yet is weighed as a colonist like itself. A lone hunt it accepts anywhere always
//!   comes first, so with one accepted the rack does exactly what it did before parties.
//! - **Mustering**: the post opens a [`Muster`] of that many seats, the leader in seat 0, and the
//!   leader walks to the rack and waits (`jobs::muster`). Each serial step ([`muster`]) offers the
//!   empty seats to the free colonists, best-suited first (the post's own ranking): each weighs
//!   the hunt by the offer rule with the party as it would be (itself, the leader and the members
//!   as they are, a colonist like itself in each seat still empty), its own bold, fear and
//!   tiredness, hunger not counted (a hunt is food work; a hungry colonist with food in a store is
//!   not free). One that accepts claims the seat ([`crate::assign::Target::Seat`]) and walks to
//!   the rack. When every seat is held and every member waits at the rack, the party sets off:
//!   each member gets an ordinary hunt order of the quarry, made by the station and claimed by it.
//!   From then on each hunt counts the others in its fight (`crate::quarry`), so the party's kill
//!   is one carcass, one butcher order, and every member's hunt practice.
//! - **Give-up**: a muster not full and gathered `stations.muster_s` game seconds after it opened
//!   closes; its joiners go free, and the leader sets the quarry aside (refused) until its next
//!   hunt. It breaks up at once when the leader leaves its post or its seat, or the quarry is gone.

use bevy_ecs::prelude::Component;
use cubarium_voxel_fauna::SettlementConfig;
use serde::{Deserialize, Serialize};

use crate::assign::Target;
use crate::boundary::{Ctx, Seat};
use crate::buildings::BuildingKind;
use crate::designate::{Delivery, Designation, DesignationKind, Refuse, Status};
use crate::jobs::{Dest, Job, JobKind, Phase};
use crate::route::{Goal, GoalKey, RouteCache};
use crate::stock::{BioFood, LotKey};
use crate::ColonyState;

/// **A trade**: work that grows with practice ([`Practice`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trade {
    Hunt,
    Butcher,
}

impl Trade {
    pub fn name(self) -> &'static str {
        match self {
            Trade::Hunt => "hunt",
            Trade::Butcher => "butcher",
        }
    }
}

/// **A colonist's practice**: how many times it has done each trade's work (a kill handed on, a
/// cut taken). Saved by field name, so a trade added is a field added (no new save version).
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub struct Practice {
    #[serde(default)]
    pub hunt: u32,
    #[serde(default)]
    pub butcher: u32,
}

impl Practice {
    /// Its practice in `trade`.
    pub fn of(&self, trade: Trade) -> u32 {
        match trade {
            Trade::Hunt => self.hunt,
            Trade::Butcher => self.butcher,
        }
    }

    /// One more of `trade`.
    pub fn grow(&mut self, trade: Trade) {
        let n = match trade {
            Trade::Hunt => &mut self.hunt,
            Trade::Butcher => &mut self.butcher,
        };
        *n = n.saturating_add(1);
    }
}

/// What a station is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StationKind {
    /// The hunter's rack: keeps the stores in meat.
    HuntersRack,
}

impl StationKind {
    pub fn name(self) -> &'static str {
        match self {
            StationKind::HuntersRack => "hunters_rack",
        }
    }

    /// The trade its posts work (what ranks a candidate first).
    pub fn trade(self) -> Trade {
        match self {
            StationKind::HuntersRack => Trade::Hunt,
        }
    }

    /// The station a building of `kind` is, if any.
    pub fn of(kind: BuildingKind) -> Option<StationKind> {
        match kind {
            BuildingKind::HuntersRack => Some(StationKind::HuntersRack),
            _ => None,
        }
    }
}

/// **Where a post's kit is** (an abstract held state: its gear and outfit).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kit {
    /// On the station.
    #[default]
    Rack,
    /// In this colonist's hands.
    Held(u64),
}

/// Why a colonist was given a post: what set it above the next free colonist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickWhy {
    /// Nobody else was free and willing.
    Only,
    /// It still had the post's kit.
    Kit,
    /// More practice in the trade.
    Practice,
    /// The same practice, more fighting.
    Fighting,
    /// The same practice and fighting, bolder.
    Temperament,
    /// Equal in all three: the lower id.
    Order,
}

impl PickWhy {
    pub fn name(self) -> &'static str {
        match self {
            PickWhy::Only => "only",
            PickWhy::Kit => "kit",
            PickWhy::Practice => "practice",
            PickWhy::Fighting => "fighting",
            PickWhy::Temperament => "temperament",
            PickWhy::Order => "order",
        }
    }
}

/// Why a holder left its post.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftWhy {
    /// Its body went to eat.
    Ate,
    /// Its body went to sleep.
    Slept,
    /// The post closed: the stores hold the dial's meat.
    Closed,
    /// It left the world.
    Gone,
}

impl LeftWhy {
    pub fn name(self) -> &'static str {
        match self {
            LeftWhy::Ate => "ate",
            LeftWhy::Slept => "slept",
            LeftWhy::Closed => "closed",
            LeftWhy::Gone => "gone",
        }
    }
}

/// Who took a post, why, and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    pub by: u64,
    pub why: PickWhy,
    pub tick: u64,
}

/// Who left a post, why, and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    pub by: u64,
    pub why: LeftWhy,
    pub tick: u64,
}

/// **HUNT-PARTY: a hunt party mustering at a post** (module note). Who holds each seat is in the
/// claims ([`crate::assign::Target::Seat`]), seat 0 the leader's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Muster {
    /// Its id (the colony's id counter): what its seats' claims name.
    pub id: u64,
    /// The quarry it musters for.
    pub quarry: u64,
    /// Its seats, the leader's included.
    pub seats: u32,
    /// The post's holder that called it.
    pub leader: u64,
    /// The tick it opened.
    pub since: u64,
}

/// How a hunt party's muster ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartyEnd {
    /// Every seat held and gathered: the party set off together.
    SetOff,
    /// Not full and gathered within `stations.muster_s`: the order closed.
    GaveUp,
    /// The leader left its post or its seat, or the quarry was gone.
    Broke,
}

impl PartyEnd {
    pub fn name(self) -> &'static str {
        match self {
            PartyEnd::SetOff => "set_off",
            PartyEnd::GaveUp => "gave_up",
            PartyEnd::Broke => "broke",
        }
    }
}

/// **The latest hunt party a post mustered**, once its muster ended: its members (the leader
/// first, then by seat) and how it ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Party {
    pub id: u64,
    pub quarry: u64,
    pub seats: u32,
    pub members: Vec<u64>,
    pub end: PartyEnd,
    pub tick: u64,
}

/// **One post of a station** (module note).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Post {
    pub holder: Option<u64>,
    #[serde(default)]
    pub kit: Kit,
    /// The latest pick (kept after the holder leaves).
    #[serde(default)]
    pub pick: Option<Pick>,
    /// The latest leaving.
    #[serde(default)]
    pub left: Option<Left>,
    /// The quarries its holder weighed and refused since its last hunt began, with the burden
    /// (each counted once in the tally).
    #[serde(default)]
    pub refused: Vec<(u64, Refuse)>,
    /// HUNT-PARTY: the party mustering for its holder, if any (a save without it: none).
    #[serde(default)]
    pub muster: Option<Muster>,
    /// HUNT-PARTY: the quarries whose muster gave up, set aside until its holder's next hunt.
    #[serde(default)]
    pub gave_up: Vec<u64>,
    /// HUNT-PARTY: the latest party whose muster ended.
    #[serde(default)]
    pub party: Option<Party>,
}

/// **A station's books** (diagnostics: no rule reads them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    /// Hunts its holders began.
    #[serde(default)]
    pub hunts: u64,
    /// Of them, kills handed on to the butcher chain.
    #[serde(default)]
    pub kills: u64,
    /// Quarries refused (each once per holder between hunts), by burden.
    #[serde(default)]
    pub refused_danger: u64,
    #[serde(default)]
    pub refused_hunger: u64,
    #[serde(default)]
    pub refused_tired: u64,
    /// Searches that found no quarry in reach (none on the field at all).
    #[serde(default)]
    pub no_quarry: u64,
    /// Posts taken, and left.
    #[serde(default)]
    pub taken: u64,
    #[serde(default)]
    pub left: u64,
    /// HUNT-PARTY: musters opened; of them, parties that set off, and musters that gave up.
    #[serde(default)]
    pub musters: u64,
    #[serde(default)]
    pub parties: u64,
    #[serde(default)]
    pub musters_gave_up: u64,
    /// The quarry of the latest kill booked (a party's members each hand the one kill on; it is
    /// booked once).
    #[serde(default)]
    pub last_kill: Option<u64>,
}

/// **A station** (module note).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Station {
    pub id: u64,
    pub colony: u64,
    pub kind: StationKind,
    /// Its building ([`crate::Buildings`]): its place is the building's origin.
    pub building: u64,
    /// Its upgrade level, from 1.
    pub level: u32,
    /// The keep-this-much-meat dial: world days of a colonist's meat per standing colonist.
    pub keep_days: f64,
    pub posts: Vec<Post>,
    /// Whether its need was unmet at the last pass (its posts open).
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub tally: Tally,
}

/// The stations, sorted by id (saved).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stations(pub Vec<Station>);

impl Stations {
    pub fn get(&self, id: u64) -> Option<&Station> {
        self.0.binary_search_by_key(&id, |s| s.id).ok().map(|k| &self.0[k])
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Station> {
        self.0.binary_search_by_key(&id, |s| s.id).ok().map(move |k| &mut self.0[k])
    }

    /// The post colonist `id` holds, `(station, post)`.
    pub fn holding(&self, id: u64) -> Option<(u64, usize)> {
        self.0.iter().find_map(|s| s.posts.iter().position(|p| p.holder == Some(id)).map(|k| (s.id, k)))
    }

    /// The post whose kit colonist `id` holds, `(station, post)`.
    pub fn kit_of(&self, id: u64) -> Option<(u64, usize)> {
        self.0.iter().find_map(|s| s.posts.iter().position(|p| p.kit == Kit::Held(id)).map(|k| (s.id, k)))
    }

    /// Whether any station has work for an idle colonist: an open one, or a kit out.
    pub fn any_work(&self) -> bool {
        self.0.iter().any(|s| s.open || s.posts.iter().any(|p| p.kit != Kit::Rack || p.holder.is_some()))
    }
}

/// The number of posts a station of `level` has.
pub fn posts(knobs: &SettlementConfig, level: u32) -> usize {
    (level.max(1) as usize).saturating_mul(knobs.stations.posts_per_level as usize)
}

/// **A new station for building `building`** of `kind` (none for a kind that is no station),
/// level 1, its dial `stations.rack_keep_days`; its id.
pub(crate) fn found(state: &mut ColonyState, building: u64, kind: BuildingKind, knobs: &SettlementConfig) -> Option<u64> {
    let kind = StationKind::of(kind)?;
    let id = state.ids.take();
    let n = posts(knobs, 1);
    state.stations.0.push(Station { id, colony: crate::PLACEHOLDER_COLONY, kind, building, level: 1, keep_days: knobs.stations.rack_keep_days, posts: vec![Post::default(); n], open: false, tally: Tally::default() });
    Some(id)
}

/// **The meat the colony's stores hold**, organic units.
pub fn meat(state: &ColonyState) -> f64 {
    state.stores.0.iter().filter_map(|s| s.lot(LotKey::Bio(BioFood::Meat))).map(|h| h.stock.qty()).sum()
}

/// **Station `s`'s dial in organic units of meat**: `keep_days` world days of `day_s` seconds of
/// one colonist's meat ([`crate::provisions_per_colonist`]) for each of `colonists`.
pub fn keep(config: &cubarium_voxel_fauna::FaunaConfig, s: &Station, colonists: usize, day_s: f64) -> f64 {
    s.keep_days.max(0.0) * crate::provisions_per_colonist(config, day_s) * colonists as f64
}

/// The station's goal: its building's origin face (where the kit is taken and put back).
pub(crate) fn goal(f: &Ctx<'_>, state: &ColonyState, station: u64) -> Option<Goal> {
    let s = state.stations.get(station)?;
    let b = state.buildings.get(s.building)?;
    Some(Goal { key: GoalKey::Building(b.id), at: b.at(f.voxel_m), reach_m: f.knobs.reach_m })
}

/// **The rules' serial step** (module note): each station's need read, its holders kept or let
/// go, its open posts filled. `seats` are the boundary's, in id order.
pub(crate) fn upkeep(f: &Ctx<'_>, state: &mut ColonyState, seats: &[Seat]) {
    if state.stations.0.is_empty() {
        return;
    }
    // A station's building gone (a cancelled blueprint): the station goes with it.
    let buildings = &state.buildings;
    state.stations.0.retain(|s| buildings.get(s.building).is_some());
    // The hunts a station made that nobody works any more (given up, dropped): gone, not left
    // open as orders nobody painted.
    let stale: Vec<u64> = state.designations.list.iter().filter(|d| d.station.is_some() && d.status == Status::Open).map(|d| d.id).collect();
    for d in stale {
        state.designations.remove(d);
        state.claims.0.remove(&Target::Designation(d));
    }
    let seat = |id: u64| seats.binary_search_by_key(&id, |s| s.id).ok().map(|k| &seats[k]);
    let meat = meat(state);
    let day_s = f.day_s;
    let tick = f.tick;
    let mut taken: Vec<u64> = state.stations.0.iter().flat_map(|s| s.posts.iter().filter_map(|p| p.holder)).collect();
    for k in 0..state.stations.0.len() {
        let (complete, at) = {
            let s = &state.stations.0[k];
            let b = state.buildings.get(s.building).expect("kept above");
            (b.complete, b.at(f.voxel_m))
        };
        let n = posts(f.knobs, state.stations.0[k].level);
        let s = &mut state.stations.0[k];
        if s.posts.len() < n {
            s.posts.resize(n, Post::default());
        }
        s.open = complete && meat + 1e-12 < keep(f.config, s, seats.len(), day_s);
        let open = s.open;
        for p in &mut s.posts {
            // A kit whose colonist left the world is back on the rack.
            if let Kit::Held(c) = p.kit
                && seat(c).is_none()
            {
                p.kit = Kit::Rack;
            }
            let Some(h) = p.holder else { continue };
            let why = match seat(h) {
                None => Some(LeftWhy::Gone),
                Some(_) if !open => Some(LeftWhy::Closed),
                Some(me) if me.body.state == cubarium_voxel_fauna::State::Asleep || me.job.kind == JobKind::Sleep => Some(LeftWhy::Slept),
                Some(me) if me.job.kind == JobKind::Eat => Some(LeftWhy::Ate),
                Some(_) => None,
            };
            if let Some(why) = why {
                // A holder its body calls away (to eat or sleep) puts the gear back (Wrysk's shape:
                // "put back when the need is met or the holder is tired/hungry"), so the post goes
                // to the next free colonist at once. The kit is abstract for now, so it is back on
                // the rack the moment the holder leaves.
                if matches!(why, LeftWhy::Ate | LeftWhy::Slept) {
                    p.kit = Kit::Rack;
                }
                p.holder = None;
                p.left = Some(Left { by: h, why, tick });
                p.refused.clear();
                p.gave_up.clear();
                s.tally.left += 1;
                taken.retain(|&t| t != h);
            }
        }
        if open {
            fill(f, state, k, seats, &mut taken, at, tick);
        }
    }
}

/// Whether any store holds food a gut takes.
pub(crate) fn stores_edible(stores: &crate::Stores) -> bool {
    stores.0.iter().any(|s| crate::jobs::eat::edible(s).is_some())
}

/// Whether seat `c` is free and willing to take a post at `at`: idle, awake, not fleeing, hands
/// empty, not about to eat from a store, and the post weighed as an offer at normal dots
/// accepted ([`crate::offer::weigh`]).
fn free(f: &Ctx<'_>, store_food: bool, c: &Seat, at: [f64; 3]) -> bool {
    if c.job.kind != JobKind::Idle || c.fleeing || c.body.state == cubarium_voxel_fauna::State::Asleep || c.carry.load.is_some() {
        return false;
    }
    if store_food && crate::jobs::eat::hungry(&c.body) {
        return false;
    }
    let orders = f.knobs.orders;
    let b = crate::offer::Weigher::of(f, c).at(at, orders.danger_radius_m, f.wrap, None);
    crate::offer::weigh(&orders, f.config, &c.body, orders.normal_dots(), b).is_none()
}

/// Fill station `k`'s open posts (module note): each with no holder goes to the best-suited free
/// colonist not in `taken`, or to the colonist holding its kit.
fn fill(f: &Ctx<'_>, state: &mut ColonyState, k: usize, seats: &[Seat], taken: &mut Vec<u64>, at: [f64; 3], tick: u64) {
    let store_food = stores_edible(&state.stores);
    let s = &mut state.stations.0[k];
    let trade = s.kind.trade();
    for p in s.posts.iter_mut() {
        if p.holder.is_some() {
            continue;
        }
        let willing = |c: &&Seat| !taken.contains(&c.id) && free(f, store_food, c, at);
        let pick = match p.kit {
            Kit::Held(c) => seats.iter().filter(willing).find(|s| s.id == c).map(|s| (s.id, PickWhy::Kit)),
            Kit::Rack => best(seats.iter().filter(willing), trade),
        };
        if let Some((by, why)) = pick {
            p.holder = Some(by);
            p.pick = Some(Pick { by, why, tick });
            p.refused.clear();
            p.gave_up.clear();
            s.tally.taken += 1;
            taken.push(by);
        }
    }
}

/// `seats` ranked best-suited first for `trade` (module note): practice, then fighting (body),
/// then bold, then the lower id.
fn rank<'a>(seats: &mut [&'a Seat], trade: Trade) {
    let key = |s: &Seat| (std::cmp::Reverse(s.practice.of(trade)), s.body.body, s.body.temperament.bold, s.id);
    seats.sort_by(|a, b| {
        let (ka, kb) = (key(a), key(b));
        ka.0.cmp(&kb.0).then(kb.1.total_cmp(&ka.1)).then(kb.2.total_cmp(&ka.2)).then(ka.3.cmp(&kb.3))
    });
}

/// **The best-suited of `free`** for `trade` (module note) and what set it above the next.
fn best<'a>(free: impl Iterator<Item = &'a Seat>, trade: Trade) -> Option<(u64, PickWhy)> {
    let mut ranked: Vec<&Seat> = free.collect();
    rank(&mut ranked, trade);
    let first = *ranked.first()?;
    let why = match ranked.get(1) {
        None => PickWhy::Only,
        Some(next) if next.practice.of(trade) != first.practice.of(trade) => PickWhy::Practice,
        Some(next) if next.body.body != first.body.body => PickWhy::Fighting,
        Some(next) if next.body.temperament.bold != first.body.temperament.bold => PickWhy::Temperament,
        Some(_) => PickWhy::Order,
    };
    Some((first.id, why))
}

/// **The kit's errand** for colonist `me` at station `station`'s post `post`: to the station to
/// take it (`take`) or to put it back.
pub(crate) fn kit_job(station: u64, post: usize, take: bool) -> Job {
    Job { kind: JobKind::Kit, phase: if take { Phase::Travel } else { Phase::Deliver }, dest: Some(Dest::Station(station)), count: post as u32, ..Job::default() }
}

/// **A kit moved** at its station (the serial apply): taken by `by`, when it holds the post and
/// the kit is on the rack; or put back, when `by` holds it. Whether it moved.
pub(crate) fn move_kit(state: &mut ColonyState, station: u64, post: usize, by: u64, take: bool) -> bool {
    let Some(p) = state.stations.get_mut(station).and_then(|s| s.posts.get_mut(post)) else { return false };
    match (take, p.kit) {
        (true, Kit::Rack) if p.holder == Some(by) => p.kit = Kit::Held(by),
        (false, Kit::Held(c)) if c == by => p.kit = Kit::Rack,
        _ => return false,
    }
    true
}

/// **The post's own work** for its holder `me` (seat `seat`, with its lineage's graph and its
/// route field from where it stands): the kit's errand while the kit is on the rack; with the kit
/// in hand, a hunt of the nearest quarry on its field the offer rule accepts (module note) — a
/// hunt order the station makes, claimed by `me` — or, when it accepts none alone, a hunt party
/// mustered for the first quarry it accepts at the smallest party (HUNT-PARTY: seats filled from
/// `seats`' free colonists). `None`: nothing to do now (the kit is with another, no store has
/// room for the meat, no quarry it takes).
#[allow(clippy::too_many_arguments)]
pub(crate) fn work(f: &Ctx<'_>, state: &mut ColonyState, routes: &mut RouteCache, graph: &cubarium_voxel_fauna::RouteGraph, field: &rustc_hash::FxHashMap<usize, u32>, seat: &Seat, station: u64, post: usize, seats: &[Seat]) -> Option<Job> {
    let kit = state.stations.get(station)?.posts.get(post)?.kit;
    match kit {
        Kit::Rack => return Some(kit_job(station, post, true)),
        Kit::Held(c) if c == seat.id => {}
        Kit::Held(_) => return None,
    }
    let founder = seat.body.founder?;
    // REACH-GATES-2, as a painted hunt: a store with room for one meat load on its component.
    let rack = goal(f, state, station)?;
    {
        let probe = DesignationKind::Hunt { animal: 0 };
        let frozen = crate::boundary::Frozen { cx: f, state, routes };
        if !crate::assign::output_open(&frozen, &probe, seat, &rack) {
            return None;
        }
    }
    let mut hunted: std::collections::BTreeSet<u64> = state
        .designations
        .list
        .iter()
        .filter(|d| d.status != Status::Done)
        .filter_map(|d| match d.kind {
            DesignationKind::Hunt { animal } => Some(animal),
            _ => None,
        })
        .collect();
    // HUNT-PARTY: a quarry a party musters for is taken, and one whose muster gave up is set
    // aside until this post's next hunt.
    hunted.extend(state.stations.0.iter().flat_map(|s| s.posts.iter().filter_map(|p| p.muster.map(|m| m.quarry))));
    hunted.extend(state.stations.get(station)?.posts.get(post)?.gave_up.iter().copied());
    let mut ranked: Vec<(u32, u64, [f64; 3])> = Vec::new();
    for a in f.view.bodies() {
        // HUNT-ODDS: only what a colonist can hunt ([`crate::quarry::can_hunt`]).
        if !crate::quarry::can_hunt(f.config, a) || hunted.contains(&a.id) || state.claims.holder(Target::Animal(a.id)).is_some() {
            continue;
        }
        let at = [a.pose.x, a.pose.y_m, a.pose.z];
        let g = Goal { key: GoalKey::Animal(a.id), at, reach_m: f.knobs.reach_m };
        let Some(site) = routes.resolve(founder, &g, f.wrap) else { continue };
        let Some(node) = graph.face(site) else { continue };
        let Some(&steps) = field.get(&node) else { continue };
        ranked.push((steps, a.id, at));
    }
    ranked.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    let orders = f.knobs.orders;
    let dots = orders.normal_dots();
    let weigher = crate::offer::Weigher::of(f, seat);
    // The hunt of `animal` at `at` weighed with `mates` beside it: accepted or why not.
    let weigh = |state: &ColonyState, animal: u64, at: [f64; 3], mates: &[crate::quarry::Hunter]| {
        let kind = DesignationKind::Hunt { animal };
        let hunt = crate::offer::quarry_with(f, state, seat, &kind, &weigher, at, mates);
        let mut b = weigher.at(at, orders.danger_radius_m, f.wrap, hunt.as_ref());
        // LANDING-PROVISIONS: a hunt is food work; hunger never refuses it.
        b.hunger = 0.0;
        crate::offer::weigh(&orders, f.config, &seat.body, dots, b)
    };
    let mut chosen = None;
    let mut refused: Vec<(u64, Refuse)> = Vec::new();
    for &(_, animal, at) in &ranked {
        match weigh(state, animal, at, &[]) {
            None => {
                chosen = Some(animal);
                break;
            }
            Some(why) => refused.push((animal, why)),
        }
    }
    // HUNT-PARTY: none alone; the smallest party it would go with, nearest first at each size,
    // never more seats than free colonists to fill them.
    let mut party = None;
    if chosen.is_none() && !ranked.is_empty() && f.knobs.stations.party_max > 1 {
        let store_food = stores_edible(&state.stores);
        let holders: Vec<u64> = state.stations.0.iter().flat_map(|s| s.posts.iter().filter_map(|p| p.holder)).collect();
        let free_n = seats.iter().filter(|c| c.id != seat.id && !holders.contains(&c.id) && free(f, store_food, c, rack.at)).count();
        let most = (f.knobs.stations.party_max as usize).min(1 + free_n);
        let like_me = crate::quarry::hunter_of(f.config, &seat.body);
        'sizes: for n in 2..=most {
            let mates = vec![like_me; n - 1];
            for &(_, animal, at) in &ranked {
                if weigh(state, animal, at, &mates).is_none() {
                    party = Some((animal, n as u32));
                    break 'sizes;
                }
            }
        }
    }
    let s = state.stations.get_mut(station)?;
    if ranked.is_empty() {
        s.tally.no_quarry += 1;
    }
    let p = &mut s.posts[post];
    for r in refused {
        if !p.refused.contains(&r) {
            p.refused.push(r);
            match r.1 {
                Refuse::Danger => s.tally.refused_danger += 1,
                Refuse::Hunger => s.tally.refused_hunger += 1,
                Refuse::Tired => s.tally.refused_tired += 1,
            }
        }
    }
    if chosen.is_none()
        && let Some((quarry, seats)) = party
    {
        let id = state.ids.take();
        let s = state.stations.get_mut(station)?;
        s.posts[post].muster = Some(Muster { id, quarry, seats, leader: seat.id, since: f.tick });
        s.tally.musters += 1;
        let target = Target::Seat { party: id, seat: 0 };
        state.claims.take(target, seat.id);
        return Some(muster_job(station, post, target));
    }
    let animal = chosen?;
    let s = state.stations.get_mut(station)?;
    s.posts[post].refused.clear();
    s.posts[post].gave_up.clear();
    s.tally.hunts += 1;
    let id = state.ids.take();
    let mut d = Designation::new(id, DesignationKind::Hunt { animal }, f.tick, dots, Delivery::Instant);
    d.station = Some(station);
    d.status = Status::Claimed(seat.id);
    state.designations.push(d);
    state.claims.take(Target::Designation(id), seat.id);
    Some(Job { kind: JobKind::Hunt, phase: Phase::Travel, designation: Some(id), ..Job::default() })
}

/// HUNT-PARTY: the job of a colonist holding seat `seat` of a party mustering at station
/// `station`'s post `post` (`jobs::muster`): to the station, then wait.
fn muster_job(station: u64, post: usize, seat: Target) -> Job {
    Job { kind: JobKind::Muster, phase: Phase::Travel, dest: Some(Dest::Station(station)), target: Some(seat), count: post as u32, ..Job::default() }
}

/// The seats of party `party` held, `(seat, colonist)` in seat order.
fn seats_of(state: &ColonyState, party: u64) -> Vec<(u32, u64)> {
    state
        .claims
        .0
        .range(Target::Seat { party, seat: 0 }..=Target::Seat { party, seat: u32::MAX })
        .filter_map(|(t, &by)| match *t {
            Target::Seat { seat, .. } => Some((seat, by)),
            _ => None,
        })
        .collect()
}

/// **The colonists holding party `party`'s seats** (the leader first, then by seat).
pub fn members(state: &ColonyState, party: u64) -> Vec<u64> {
    seats_of(state, party).into_iter().map(|s| s.1).collect()
}

/// **HUNT-PARTY: the musters' serial step** (module note), after [`upkeep`]: each mustering
/// party kept, broken up, given up, filled from the free colonists, or set off. The jobs it
/// gives or ends are written into `seats` (id order), as the assignment pass writes its own.
pub(crate) fn muster(f: &Ctx<'_>, state: &mut ColonyState, seats: &mut [Seat]) {
    if !state.stations.0.iter().any(|s| s.posts.iter().any(|p| p.muster.is_some())) {
        return;
    }
    let tick = f.tick;
    let limit = cubarium_voxel_fauna::SettlementConfig::ticks(f.knobs.stations.muster_s, cubarium_voxel_fauna::TICK_HZ);
    let store_food = stores_edible(&state.stores);
    let orders = f.knobs.orders;
    let dots = orders.normal_dots();
    let ix = |seats: &[Seat], id: u64| seats.binary_search_by_key(&id, |s| s.id).ok();
    let on = |s: &Seat, target: Target| s.job.kind == JobKind::Muster && s.job.target == Some(target);
    for k in 0..state.stations.0.len() {
        let (station, trade) = (state.stations.0[k].id, state.stations.0[k].kind.trade());
        for post in 0..state.stations.0[k].posts.len() {
            let Some(m) = state.stations.0[k].posts[post].muster else { continue };
            // Its seats, less any whose colonist no longer works it (its claim goes).
            let mut held = seats_of(state, m.id);
            held.retain(|&(seat, by)| {
                let target = Target::Seat { party: m.id, seat };
                let keep = ix(seats, by).is_some_and(|i| on(&seats[i], target));
                if !keep {
                    state.claims.0.remove(&target);
                }
                keep
            });
            let p = &state.stations.0[k].posts[post];
            let leads = p.holder == Some(m.leader) && p.kit == Kit::Held(m.leader) && held.first() == Some(&(0, m.leader));
            let quarry = f.view.bodies().binary_search_by_key(&m.quarry, |a| a.id).ok().map(|i| &f.view.bodies()[i]);
            let end = if !leads || quarry.is_none() {
                Some(PartyEnd::Broke)
            } else if held.len() as u32 >= m.seats && held.iter().all(|&(_, by)| ix(seats, by).is_some_and(|i| seats[i].job.phase == Phase::Await)) {
                Some(PartyEnd::SetOff)
            } else if tick.saturating_sub(m.since) > limit {
                Some(PartyEnd::GaveUp)
            } else {
                None
            };
            if let Some(end) = end {
                close(state, seats, k, post, m, &held, end, tick, dots);
                continue;
            }
            if held.len() as u32 >= m.seats {
                continue;
            }
            // The empty seats offered to the free colonists, best-suited first.
            let Some(quarry) = quarry else { continue };
            let at = [quarry.pose.x, quarry.pose.y_m, quarry.pose.z];
            let Some(rack) = goal(f, state, station) else { continue };
            let holders: Vec<u64> = state.stations.0.iter().flat_map(|s| s.posts.iter().filter_map(|p| p.holder)).collect();
            let mut free_now: Vec<&Seat> = seats.iter().filter(|c| !holders.contains(&c.id) && free(f, store_food, c, rack.at)).collect();
            rank(&mut free_now, trade);
            let order: Vec<u64> = free_now.iter().map(|c| c.id).collect();
            let kind = DesignationKind::Hunt { animal: m.quarry };
            for by in order {
                if held.len() as u32 >= m.seats {
                    break;
                }
                let Some(i) = ix(seats, by) else { continue };
                let c = &seats[i];
                // The party as it would be: the members as they are, a colonist like itself in
                // each seat still empty.
                let mut mates: Vec<crate::quarry::Hunter> = held.iter().filter_map(|&(_, member)| f.view.body(member)).map(|b| crate::quarry::hunter_of(f.config, b)).collect();
                let like_me = crate::quarry::hunter_of(f.config, &c.body);
                mates.resize(m.seats as usize - 1, like_me);
                let w = crate::offer::Weigher::of(f, c);
                let hunt = crate::offer::quarry_with(f, state, c, &kind, &w, at, &mates);
                let mut b = w.at(at, orders.danger_radius_m, f.wrap, hunt.as_ref());
                // LANDING-PROVISIONS: a hunt is food work; hunger never refuses it.
                b.hunger = 0.0;
                if crate::offer::weigh(&orders, f.config, &c.body, dots, b).is_some() {
                    continue;
                }
                let seat = (0..).find(|s| !held.iter().any(|h| h.0 == *s)).expect("a free seat");
                let target = Target::Seat { party: m.id, seat };
                if !state.claims.take(target, by) {
                    continue;
                }
                held.push((seat, by));
                held.sort_unstable();
                let generation = seats[i].job.generation.wrapping_add(1);
                seats[i].job = Job { generation, since: tick, ..muster_job(station, post, target) };
            }
        }
    }
}

/// **A muster ended** (`end`): its seats' claims released; on setting off each member gets an
/// ordinary hunt order of the quarry the station makes and the member claims; else its members
/// go free, and a give-up sets the quarry aside until the post's next hunt.
#[allow(clippy::too_many_arguments)]
fn close(state: &mut ColonyState, seats: &mut [Seat], k: usize, post: usize, m: Muster, held: &[(u32, u64)], end: PartyEnd, tick: u64, dots: u8) {
    let station = state.stations.0[k].id;
    for &(seat, by) in held {
        state.claims.0.remove(&Target::Seat { party: m.id, seat });
        let Some(i) = seats.binary_search_by_key(&by, |s| s.id).ok() else { continue };
        let generation = seats[i].job.generation.wrapping_add(1);
        seats[i].job = if end == PartyEnd::SetOff {
            let id = state.ids.take();
            let mut d = Designation::new(id, DesignationKind::Hunt { animal: m.quarry }, tick, dots, Delivery::Instant);
            d.station = Some(station);
            d.status = Status::Claimed(by);
            state.designations.push(d);
            state.claims.take(Target::Designation(id), by);
            Job { kind: JobKind::Hunt, phase: Phase::Travel, designation: Some(id), generation, since: tick, ..Job::default() }
        } else {
            Job { generation, since: tick, ..Job::idle() }
        };
    }
    let s = &mut state.stations.0[k];
    let p = &mut s.posts[post];
    p.muster = None;
    p.party = Some(Party { id: m.id, quarry: m.quarry, seats: m.seats, members: held.iter().map(|h| h.1).collect(), end, tick });
    match end {
        PartyEnd::SetOff => {
            p.refused.clear();
            p.gave_up.clear();
            s.tally.hunts += 1;
            s.tally.parties += 1;
        }
        PartyEnd::GaveUp => {
            if !p.gave_up.contains(&m.quarry) {
                p.gave_up.push(m.quarry);
            }
            if !p.refused.iter().any(|r| r.0 == m.quarry) {
                p.refused.push((m.quarry, Refuse::Danger));
                s.tally.refused_danger += 1;
            }
            s.tally.musters_gave_up += 1;
        }
        PartyEnd::Broke => {}
    }
}

/// **Whether a candidate is the chain a holder's trade hands on to**: a butcher order, a painted
/// hunt, or a haul of meat.
pub(crate) fn chain(state: &ColonyState, job: &Job) -> bool {
    match job.kind {
        JobKind::Craft => matches!(job.target, Some(Target::ArmAtStore(_))),
        JobKind::Butcher | JobKind::Hunt => true,
        JobKind::Haul => matches!(job.target, Some(Target::Item(id)) if state.items.get(id).is_some_and(|i| i.stock.stock.item() == crate::stock::Item::Meat)),
        _ => false,
    }
}

/// **Colonists `ids` (rising) are gone**: the posts they held are open, the kits they held back on
/// their racks.
pub(crate) fn forget(state: &mut ColonyState, ids: &[u64], tick: u64) {
    let gone = |id: u64| ids.binary_search(&id).is_ok();
    for s in &mut state.stations.0 {
        for p in &mut s.posts {
            if let Some(h) = p.holder.filter(|&h| gone(h)) {
                p.holder = None;
                p.left = Some(Left { by: h, why: LeftWhy::Gone, tick });
                s.tally.left += 1;
            }
            if matches!(p.kit, Kit::Held(c) if gone(c)) {
                p.kit = Kit::Rack;
            }
        }
    }
}
