//! **THIRST-B: a wild animal's thirst** (Wrysk, 2026-12-08, design/direction.md "Animals get
//! thirst"; plan `design/thirst-plan-2026-12-08.md` package B). The clock, food water, weakening and
//! death, and the walk to water and its measured sip (package D).
//!
//! - **Who:** a lineage with a wild water need above 0
//!   ([`crate::FounderPhysiology::water_need_m3_per_day`]): the frondgrazer, the loftstrider and
//!   the Veilhound. Every other lineage's food covers its water: no clock, no per-tick work. The
//!   colonist keeps its own thirst ([`crate::thirst`], `fauna.settlement.thirst`), and
//!   [`crate::thirst`] sends every other body here.
//! - **The clock:** [`Animal::thirst_m3`], the body's shortfall in m³, rises every tick at its own
//!   need over the world's day: the adult need × `body / body_max`, as upkeep scales with the body
//!   ([`body_need_m3_per_day`]). Thresholds are in **days of that need**
//!   ([`WildThirstConfig`]): past `seek_days` the [`Animal::drinking`] latch sets, at `stop_days`
//!   it clears; from `weak_days` it slows; at `lethal_days` it dies
//!   ([`crate::Departure::Desiccation`], an ordinary carcass; starvation and drowning first).
//! - **Water in food:** each swallow credits the dry mass actually swallowed (after spill and gut
//!   room) × its food's litres per dry kg ([`FoodWater`]), at most the shortfall
//!   ([`credit_food`]). Leaf bitten off a cured stand or field cell carries the cured value.
//!   Food carried for others (a bill load) credits nothing until it is swallowed.
//! - **Off** (`fauna.wild_thirst.on`, when switched off): nothing ticks, nothing is
//!   credited, nothing slows or dies; every function returns at its first test.
//!
//! Water is not body mass: nothing here moves matter, and the mass ledgers are untouched. The
//! books are [`ThirstBooks`] (`FaunaLedger::thirst`).

use crate::maps::drinking::{DrinkRoute, WaterCell, drink_source};
use cubarium_voxel::{Command, VoxelView, World};
use rustc_hash::FxHashSet;

use serde::{Deserialize, Serialize};

use crate::{Animal, FaunaConfig, Food, Founder};

/// **`fauna.wild_thirst`**: the switch, the thresholds every drinking lineage shares, and the
/// water in each food.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WildThirstConfig {
    /// The wild thirst runs (false: no wild body grows thirsty, takes water from food, slows or
    /// dies of thirst).
    pub on: bool,
    /// Days of its own need short at which a body's [`Animal::drinking`] latch sets (it goes to
    /// drink). 0.5.
    pub seek_days: f64,
    /// Days of its own need short at or under which the latch clears (it has drunk its fill).
    /// 0.05.
    pub stop_days: f64,
    /// Days of its own need short from which it slows. 1.0.
    pub weak_days: f64,
    /// Days of its own need short at which it dies of thirst ([`crate::Departure::Desiccation`]).
    /// 2.5.
    pub lethal_days: f64,
    /// The share of its speed it has lost at `lethal_days`, rising linearly from 0 at
    /// `weak_days` (multiplies any wound's slowing). 0.5.
    pub weak_slow: f64,
    /// Litres of water per dry kg swallowed, by food ([`FoodWater`]).
    pub food_water: FoodWater,
}

impl Default for WildThirstConfig {
    fn default() -> WildThirstConfig {
        WildThirstConfig {
            on: true,
            seek_days: 0.5,
            stop_days: 0.05,
            weak_days: 1.0,
            lethal_days: 2.5,
            weak_slow: 0.5,
            food_water: FoodWater::default(),
        }
    }
}

/// **Water in food**, litres per dry kg (= per organic unit, ECO-C1) swallowed: a tissue `f`
/// water by fresh mass carries `f / (1 − f)` L per dry kg (thirst plan, the two proposals'
/// tables).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoodWater {
    /// Green leaf: a stand's, a vine's, browse and field turf (about 67 % water). 2.0.
    pub leaf: f64,
    /// Cured leaf: bitten off a stand or field cell in drought dormancy, straw (about 20 %
    /// water). 0.25.
    pub cured_leaf: f64,
    /// Fruit (about 80 % water). 4.0.
    pub fruit: f64,
    /// Nectar (about 80 % water). 4.0.
    pub nectar: f64,
    /// Ground litter (about 50 % water). 1.0.
    pub litter: f64,
    /// Cap tissue and mycelium (about 85 % water). 5.5.
    pub caps: f64,
    /// Glassfilm (about 85 % water). 5.5.
    pub film: f64,
    /// Prey, carrion, larvae and rimlings (about 70 % water). 2.33.
    pub prey: f64,
}

impl Default for FoodWater {
    fn default() -> FoodWater {
        FoodWater { leaf: 2.0, cured_leaf: 0.25, fruit: 4.0, nectar: 4.0, litter: 1.0, caps: 5.5, film: 5.5, prey: 2.33 }
    }
}

impl FoodWater {
    /// Litres per dry kg of `food`; `cured` picks the cured value for leaf (and nothing else).
    pub fn l_per_kg(&self, food: Food, cured: bool) -> f64 {
        match food {
            Food::Foliage if cured => self.cured_leaf,
            Food::Foliage => self.leaf,
            Food::Fruit => self.fruit,
            Food::Nectar => self.nectar,
            Food::Litter => self.litter,
            Food::CapTissue => self.caps,
            Food::Film => self.film,
            Food::Carrion | Food::Larva => self.prey,
        }
    }
}

/// **The books** (`FaunaLedger::thirst`), by lineage, cumulative. Water, m³: not matter, so in no
/// mass ledger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThirstBooks {
    /// Water credited from food swallowed (capped at each body's shortfall), m³.
    #[serde(with = "crate::keys::by_founder")]
    pub food_water_m3: [f64; Founder::COUNT],
    /// Water drunk ([`drink`]), m³.
    #[serde(with = "crate::keys::by_founder")]
    pub drunk_m3: [f64; Founder::COUNT],
    /// Bodies dead of thirst.
    #[serde(with = "crate::keys::by_founder")]
    pub deaths: [u64; Founder::COUNT],
}

/// The adult water need per world day of each lineage at the default clocks, m³ (Nagy and
/// Peterson 1988 field water turnover on live mass, times the 1.5 Earth days of metabolism a
/// world day; thirst plan). 0 for a lineage whose food covers its water.
fn adult_need_at_default(founder: Founder) -> f64 {
    match founder {
        Founder::Browser => 0.0017,
        Founder::Loftstrider => 0.0076,
        Founder::Chorister => 0.0019,
        _ => 0.0,
    }
}

/// **A lineage's adult water need per world day**, m³, under `clocks`: the default's, scaled by
/// the metabolic clock (`k_metab_over_day` over its default) as the daily upkeep is
/// ([`crate::derive::daily_awake_need`]). A world day's length alone does not change it.
pub fn need_derived(founder: Founder, clocks: cubarium_voxel::weather::EcologyClocks) -> f64 {
    let k_scale = clocks.k_metab_over_day / cubarium_voxel::weather::EcologyClocks::DEFAULT.k_metab_over_day;
    adult_need_at_default(founder) * k_scale
}

fn drinking_lineage(config: &FaunaConfig, a: &Animal) -> Option<Founder> {
    let f = a.founder?;
    (config.wild_thirst.on && f != Founder::Colonist && !crate::anchored(a)
        && config.founder(f).water_need_m3_per_day > 0.0).then_some(f)
}

/// A wild drinker keeps its own clock once it can leave the den or is weaned.
pub fn applies(config: &FaunaConfig, a: &Animal) -> bool {
    let Some(f) = drinking_lineage(config, a) else { return false };
    !crate::nurse::dependent_body(config, a)
        && !config.founder(f).pack.as_ref().is_some_and(|pk| crate::social::dependent(config, a)
            && !crate::pack::tactics::pup_travels(pk, a))
}

/// **Body `a`'s own need per world day**, m³: its lineage's adult need × `body / body_max`, as
/// its upkeep scales with its body. 0 for a body without wild thirst.
pub fn body_need_m3_per_day(config: &FaunaConfig, a: &Animal) -> f64 {
    if !applies(config, a) {
        return 0.0;
    }
    let Some(f) = a.founder else { return 0.0 };
    let phys = config.founder(f);
    let max = phys.core.body_max;
    if !(max > 0.0) {
        return 0.0;
    }
    let need = phys.water_need_m3_per_day * a.body.max(0.0) / max;
    if need.is_finite() { need.max(0.0) } else { 0.0 }
}

/// Body `a`'s shortfall in days of its own need (0 without wild thirst).
pub fn days(config: &FaunaConfig, a: &Animal) -> f64 {
    let need = body_need_m3_per_day(config, a);
    if need > 0.0 { a.thirst_m3.max(0.0) / need } else { 0.0 }
}

/// The latch after a change of shortfall: set at `seek_days`, cleared at `stop_days`.
fn latch(config: &FaunaConfig, me: &mut Animal) {
    let d = days(config, me);
    let k = &config.wild_thirst;
    if d >= k.seek_days {
        me.drinking = true;
    } else if d <= k.stop_days {
        me.drinking = false;
    }
}

/// **One tick of thirst** on body `me`'s own record: `body need / day_s × DT` more short of
/// water, then the latch. Nothing for a body without wild thirst.
pub fn tick(config: &FaunaConfig, day_s: f64, me: &mut Animal) {
    if !applies(config, me) {
        return;
    }
    let rate = body_need_m3_per_day(config, me) / day_s;
    if rate.is_finite() && rate > 0.0 {
        me.thirst_m3 = me.thirst_m3.max(0.0) + rate * cubarium_voxel::DT;
    }
    latch(config, me);
}

/// Whether body `a` has gone so long without water that it dies (`lethal_days` of its need).
pub fn lethal(config: &FaunaConfig, a: &Animal) -> bool {
    applies(config, a) && days(config, a) >= config.wild_thirst.lethal_days
}

/// The share of its speed body `a`'s thirst leaves it: `1 − weak_slow × s`, `s` from 0 at
/// `weak_days` to 1 at `lethal_days`; 1 for a body without wild thirst.
pub fn speed_factor(config: &FaunaConfig, a: &Animal) -> f64 {
    if !applies(config, a) {
        return 1.0;
    }
    let k = &config.wild_thirst;
    let d = days(config, a);
    if !(d > k.weak_days) {
        return 1.0;
    }
    let span = (k.lethal_days - k.weak_days).max(1e-9);
    let s = ((d - k.weak_days) / span).clamp(0.0, 1.0);
    (1.0 - k.weak_slow.clamp(0.0, 1.0) * s).clamp(0.0, 1.0)
}

/// **The water in `organic` dry kg of `food` swallowed by body `i`** (leaf off a cured stand or
/// field cell when `cured`): `organic × L per kg / 1000` m³, at most its shortfall, off its
/// shortfall and booked. Returns the water credited (0 for a body without wild thirst). Called
/// once, at swallowing, with what entered the stomach.
pub(crate) fn credit_food(fauna: &mut crate::live::Cx<'_>, i: usize, food: Food, organic: f64, cured: bool) -> f64 {
    if !fauna.config.wild_thirst.on {
        return 0.0;
    }
    let a = &fauna.animals[i];
    if !(organic > 0.0) || !(a.thirst_m3 > 0.0) {
        return 0.0;
    }
    // A dependent young can clear an existing shortfall with its parent's ration.
    let Some(f) = drinking_lineage(&fauna.config, a) else { return 0.0 };
    let water = organic * fauna.config.wild_thirst.food_water.l_per_kg(food, cured).max(0.0) / 1000.0;
    let took = water.min(a.thirst_m3.max(0.0));
    if !(took > 0.0) {
        return 0.0;
    }
    take_off(fauna, i, took);
    fauna.ledger_mut().thirst.food_water_m3[f.index()] += took;
    took
}

/// `took` m³ off body `i`'s shortfall, and the latch after it.
fn take_off(fauna: &mut crate::live::Cx<'_>, i: usize, took: f64) {
    let mut after = fauna.animals[i];
    after.thirst_m3 = (after.thirst_m3 - took).max(0.0);
    latch(&fauna.config, &mut after);
    let me = &mut fauna.animals[i];
    me.thirst_m3 = after.thirst_m3;
    me.drinking = after.drinking;
}

/// **A drink** (package D's call, in its serial commit): body `i` drank `m3` of water; its
/// shortfall falls by what it could take (at most the shortfall), booked drunk, and the latch
/// follows. Returns the water taken off the shortfall (0 for a body without wild thirst).
pub(crate) fn drink(fauna: &mut crate::live::Cx<'_>, i: usize, m3: f64) -> f64 {
    let Some(a) = fauna.animals.get(i) else { return 0.0 };
    if !applies(&fauna.config, a) || !(m3 > 0.0) {
        return 0.0;
    }
    let Some(f) = a.founder else { return 0.0 };
    let took = m3.min(a.thirst_m3.max(0.0));
    take_off(fauna, i, took);
    if took > 0.0 {
        fauna.ledger_mut().thirst.drunk_m3[f.index()] += took;
    }
    took
}

/// A sleeping drinker must get up when its shortfall reaches the weakness threshold.
pub(crate) fn weak(config: &FaunaConfig, a: &Animal) -> bool {
    a.drinking && applies(config, a) && days(config, a) >= config.wild_thirst.weak_days
}

fn can_go(config: &FaunaConfig, a: &Animal) -> bool {
    a.drinking && a.state != crate::State::Asleep && a.strike.is_none()
        && a.kick.phase != crate::kick::Phase::Windup && !a.mobility.falling
        && a.mobility.mode == crate::MobilityMode::Ground && a.attached.is_none()
        && applies(config, a)
}

/// A learned controller keeps its defence or pursuit. Otherwise it uses the same
/// bank and drink as the heuristic, and keeps its own actions when the field has no route.
pub(crate) fn brain_can_drink(own: &crate::own::Own<'_>, f: Founder, decision: Option<crate::Decision>, view: &VoxelView<'_>) -> bool {
    if crate::vigil::pressing_since(own, &own.me, 0, view) { return false; }
    let intent = decision.map(|d| crate::intent::menu_of(f).name(d.intent));
    match f {
        Founder::Chorister => crate::pack::tactics::free_to_drink(own, &own.me)
            && matches!(intent, None | Some("rest" | "den" | "search" | "feed")),
        Founder::Loftstrider => !decision.is_some_and(|d| d.kick)
            && matches!(intent, None | Some("graze" | "rest" | "explore" | "stay_with_family")),
        _ => true,
    }
}

/// Choose one edge, or turn to the source without taking another step. A bite already
/// swallowed in the act is complete before this decision. No new bite starts on this goal.
pub(crate) fn goal(core: &crate::FaunaCore, a: &Animal, view: &VoxelView<'_>) -> Option<(DrinkRoute, crate::Actions)> {
    if !can_go(&core.config, a) { return None; }
    #[cfg(feature = "profile")]
    let _spot = cubarium_voxel::profile::spot::start("drinking.goal");
    let f = a.founder?;
    let phys = core.config.founder(f);
    if view.water_depth_m(i64::from(a.site.x), a.site.y, a.site.z) > phys.wade_depth_m(&phys.body_at(a.body)) {
        return None;
    }
    let route = core.drinking_field(f)?.route(a.site)?;
    Some((route, steer_to(a, view, route)))
}

pub(crate) fn steer_to(a: &Animal, view: &VoxelView<'_>, route: DrinkRoute) -> crate::Actions {
    match route {
        DrinkRoute::Walk { next, .. } => crate::step::walk_to_place(a, view, next, 0.0),
        DrinkRoute::Drink { cell: [x, y, z] } => {
            let mut face = crate::step::walk_to_place(a, view, crate::Site { x, y, z }, 0.0);
            face.forward = 0.0;
            face
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sip {
    id: u64,
    cell: WaterCell,
    want: f64,
}

/// Sample the held goal every tick, including ticks between controller decisions.
pub(crate) fn sip(config: &FaunaConfig, a: &Animal) -> Option<Sip> {
    let DrinkRoute::Drink { cell } = a.drink_goal? else { return None };
    if !can_go(config, a) { return None; }
    let rate = config.founder(a.founder?).drink_days_per_s * body_need_m3_per_day(config, a);
    let want = (rate * cubarium_voxel::DT).min(a.thirst_m3);
    (want > 0.0).then_some(Sip { id: a.id, cell, want })
}

pub(crate) fn commit(cx: &mut crate::live::Cx<'_>, world: &mut World, protected: &FxHashSet<WaterCell>) {
    #[cfg(feature = "profile")]
    let _spot = cubarium_voxel::profile::spot::start("drinking.commit");
    let mut claims = std::mem::take(&mut cx.drink_claims);
    // The pre-act roster is in id order. Deaths and colony commits can intervene.
    for claim in claims.drain(..) {
        let Some(i) = cx.animals.index_of(claim.id) else { continue };
        let a = &cx.animals[i];
        if !can_go(&cx.config, a) || a.body < crate::body::effective_config(&cx.config, a).body_min {
            continue;
        }
        let phys = cx.config.founder(a.founder.expect("a drinker has a lineage"));
        let body = phys.body_at(a.body);
        if drink_source(&world.view(), a.site, &body, phys.wade_depth_m(&body), cx.config.maps.min_drink_depth_m, protected) != Some(claim.cell) {
            continue;
        }
        let [x, y, z] = claim.cell;
        let got = -world.apply(Command::RemoveWater { x: i64::from(x), y, z, volume_m3: claim.want.min(a.thirst_m3) });
        if got > 0.0 {
            drink(cx, i, got);
            world.apply(Command::AddAtmosphere { volume_m3: got });
        }
    }
    cx.drink_claims = claims;
}

impl crate::FaunaCore {
    /// Whether this tick requested any water from the authoritative world.
    pub fn has_drink_claims(&self) -> bool { !self.drink_claims.is_empty() }
}
