//! **The demo's staged goals** (GOAL-LINE; Wrysk, 2026-12-07/08,
//! `design/demo-loop-checklist-2026-12-07.md` rows 3 and 22): an objective tracker. Five goals
//! before the first dry season, in order; the app shows only the current one as one line, ticks
//! it when it is done, and the next replaces it. No count, no timer, no failure.
//!
//! 1. a store and a cistern stand built;
//! 2. a grill stands built;
//! 3. the colony holds spears, `goals.spears_per_colonist` for each colonist at landing (rounded
//!    up: 3 for the demo's party of three);
//! 4. the stores hold the landing party's food, and the cisterns its water, for `goals.dry_share`
//!    (0.5) of the first dry season's days: food is [`crate::provisions_per_colonist`] a
//!    colonist-day (meat; fruit and meals counted at the colonist's yield of them against its
//!    meat yield), water [`crate::water_need_m3_per_day`];
//! 5. the first dry season ends with at least one colonist standing.
//!
//! Each shows once the one before is done, and one already met when it comes up is done at once.
//! A goal once done stays done. Goals 1 to 4 never fail: when the dry season comes first they
//! stay as they are, and goal 5's outcome is kept apart ([`Goals::came_through`]), so it ticks as
//! soon as it comes up when the season already ended with a colonist standing.
//!
//! **The first dry season** is the colony's: the one running, or the next to come, when the
//! goals first see colonists (the landing, or the first boundary after a save from before
//! loads), its cycle kept in [`Goals::season`]. Its length is the climate's own
//! ([`cubarium_voxel::weather::Climate::dry_season_cycle_lengths`]); its end is the climate's clock
//! leaving it. With dry seasons off there is none: goal 4 asks for nothing and goal 5 never ends.
//!
//! The state is advanced between ticks ([`advance`]) from what the colony holds, and saved with
//! the colony ([`crate::ColonyState::goals`]; a save without it starts at goal 1 and is checked
//! again at once).

use cubarium_voxel::VoxelView;
use cubarium_voxel::weather::{Climate, DrySeasonClock};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Food, Founder};
use serde::{Deserialize, Serialize};

use crate::stock::{BioFood, Stock};
use crate::{BuildingKind, ColonyState};

/// The five goals, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Goal {
    StoreAndCistern,
    Grill,
    Spears,
    Stocked,
    DrySeason,
}

impl Goal {
    pub const ALL: [Goal; 5] = [Goal::StoreAndCistern, Goal::Grill, Goal::Spears, Goal::Stocked, Goal::DrySeason];

    pub fn name(self) -> &'static str {
        match self {
            Goal::StoreAndCistern => "store_and_cistern",
            Goal::Grill => "grill",
            Goal::Spears => "spears",
            Goal::Stocked => "stocked",
            Goal::DrySeason => "dry_season",
        }
    }
}

/// How many goals there are.
pub const COUNT: u8 = Goal::ALL.len() as u8;

/// **The goals' state**, saved with the colony (module note). Every field defaults, so a save
/// from before loads at goal 1 with nothing seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Goals {
    /// Goals done, in order (0 to [`COUNT`]); the current goal is the next one.
    #[serde(default)]
    pub done: u8,
    /// The colonists when the goals first saw the colony (its landing party); 0: not yet.
    #[serde(default)]
    pub party: u32,
    /// The dry-season cycle the goals prepare for (module note); none with dry seasons off.
    #[serde(default)]
    pub season: Option<u64>,
    /// How that dry season ended: with a colonist standing (true) or none (false); none while it
    /// has not ended.
    #[serde(default)]
    pub came_through: Option<bool>,
}

impl Goals {
    /// The goal shown now; none once all are done.
    pub fn current(&self) -> Option<Goal> {
        Goal::ALL.get(usize::from(self.done)).copied()
    }

    /// Whether the goals have seen the colony (its landing party is known).
    pub fn started(&self) -> bool {
        self.party > 0
    }
}

/// **What goals 3 and 4 ask for** (module note), for the landing party `party` and dry-season
/// cycle `season` of `climate`, a world day `day_s` seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Targets {
    pub spears: u32,
    /// Food in the stores, meat-equivalent organic units.
    pub food: f64,
    /// Water in the cisterns, m³.
    pub water_m3: f64,
}

pub fn targets(config: &FaunaConfig, climate: &Climate, day_s: f64, party: u32, season: Option<u64>) -> Targets {
    let k = config.settlement.goals;
    let days = season.map_or(0.0, |c| climate.dry_season_cycle_lengths(c).0) * k.dry_share.max(0.0);
    Targets {
        spears: (k.spears_per_colonist.max(0.0) * f64::from(party)).ceil() as u32,
        food: crate::provisions_per_colonist(config, day_s) * f64::from(party) * days,
        water_m3: crate::water_need_m3_per_day(config, party) * days,
    }
}

/// The cycle of the dry season running, or the next to come, on `clock`.
fn season_of(clock: DrySeasonClock) -> Option<u64> {
    match clock {
        DrySeasonClock::Off => None,
        DrySeasonClock::BeforeFirst => Some(0),
        DrySeasonClock::Cycle(c) => Some(if c.in_dry { c.cycle } else { c.cycle + 1 }),
    }
}

/// Whether dry-season cycle `season` has ended on `clock`.
fn ended(clock: DrySeasonClock, season: u64) -> bool {
    matches!(clock, DrySeasonClock::Cycle(c) if c.cycle > season || (c.cycle == season && !c.in_dry))
}

/// Whether a building of `kind` stands built.
fn built(state: &ColonyState, kind: BuildingKind) -> bool {
    state.buildings.0.iter().any(|b| b.kind == kind && b.complete)
}

/// The spears the colony holds: in its stores, lying loose, on its buildings and ops, and in
/// its colonists' hands and on their backs.
fn spears(state: &ColonyState, fauna: &Fauna) -> u32 {
    let count = |s: &Stock| if let Stock::Spears(v) = s { v.len() as u32 } else { 0 };
    let held: u32 = state.stocks().map(|(_, h)| count(&h.stock)).sum();
    let carried: u32 = crate::codec::body_records(fauna.ecs()).iter().flat_map(|r| [&r.carry.load, &r.carry.spear]).flatten().map(|h| count(&h.stock)).sum();
    held + carried
}

/// The food in the colony's stores, meat-equivalent organic units: each food lot's organic
/// matter at the colonist's yield of its class over its meat yield (wood is not food).
pub fn stored_food(state: &ColonyState, config: &FaunaConfig) -> f64 {
    let phys = config.founder(Founder::Colonist);
    let y_meat = phys.yield_by_food[Food::Carrion.index()];
    if !(y_meat > 0.0) {
        return 0.0;
    }
    let worth = |food: BioFood, organic: f64| food.gut().map_or(0.0, |g| organic.max(0.0) * phys.yield_by_food[g.index()] / y_meat);
    let mut sum = 0.0;
    for store in &state.stores.0 {
        for h in &store.lots {
            sum += match &h.stock {
                Stock::Bio { food, amount } => worth(*food, amount.organic),
                Stock::Meal { parts, .. } => parts.iter().map(|p| worth(p.food, p.amount.organic)).sum(),
                _ => 0.0,
            };
        }
    }
    sum
}

/// Whether `goal` is met now.
fn met(goal: Goal, g: &Goals, state: &ColonyState, fauna: &Fauna, world: &VoxelView<'_>) -> bool {
    let config = fauna.config();
    let target = || targets(config, &world.config.climate, world.config.day.day_s(), g.party, g.season);
    match goal {
        Goal::StoreAndCistern => built(state, BuildingKind::Store) && built(state, BuildingKind::Cistern),
        Goal::Grill => built(state, BuildingKind::Grill),
        Goal::Spears => spears(state, fauna) >= target().spears,
        Goal::Stocked => {
            let t = target();
            let water: f64 = crate::cisterns_in(state, &config.settlement, world).iter().filter(|c| c.complete).map(|c| c.m3).sum();
            stored_food(state, config) >= t.food && water >= t.water_m3
        }
        Goal::DrySeason => g.came_through == Some(true),
    }
}

/// **Advance the goals** from what the colony holds in `world` (module note). Between ticks
/// only. Whether they changed.
pub fn advance(fauna: &mut Fauna, world: &VoxelView<'_>) -> bool {
    let Some(state) = fauna.ecs().get_resource::<ColonyState>() else { return false };
    let mut g = state.goals;
    if g.done >= COUNT {
        return false;
    }
    let colonists = crate::colonists(fauna).len() as u32;
    let clock = world.dry_season_clock();
    if !g.started() {
        if colonists == 0 {
            return false;
        }
        g.party = colonists;
        g.season = season_of(clock);
    }
    if g.came_through.is_none() && g.season.is_some_and(|s| ended(clock, s)) {
        g.came_through = Some(colonists > 0);
    }
    while let Some(goal) = g.current() {
        if !met(goal, &g, state, fauna, world) {
            break;
        }
        g.done += 1;
    }
    if g == state.goals {
        return false;
    }
    fauna.ecs_mut().resource_mut::<ColonyState>().goals = g;
    true
}
