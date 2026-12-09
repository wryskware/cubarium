//! GOAL-LINE-TESTS: the independent pass over the demo's five staged goals (Wrysk, 2026-12-07/08,
//! `design/demo-loop-checklist-2026-12-07.md` rows 2, 3 and 22). The expectations come from the
//! requirement, not from the branch's output:
//! 1. a store and a cistern built; 2. a grill built; 3. spears, as many as the landing party
//!    (`goals.spears_per_colonist`); 4. the stores' food and the built cisterns' water cover the
//!    party for `goals.dry_share` of the first dry season's days; 5. the first dry season ends with
//!    a colonist alive.
//!
//! In order; a goal already met when it comes up completes at once; a completed goal stays
//! completed; a dry season arriving before goal 4 fails nothing; no failure state; the state is
//! saved with the colony, and a save without it loads at goal 1 and is checked at once. Read the
//! way the app reads it, `query("colony")`'s `goal {done, current, started}` row.
//!
//! The clock is forced (the world's tick moved on, no simulation) and the goals advanced through
//! the host's call, [`Sim::advance_goals`]; one case goes through [`Sim::step`].
//!
//! **The case's knobs and the numbers they give, by hand** (never the shipped values):
//! - a world day of `DAY_MIN` = 1 min = 60 s, 20 ticks a second: 1200 ticks a day;
//! - dry seasons: the first `PHASE` = 1 day after founding, `LEN` = 4 days long, every
//!   `EVERY` = 10 days, no ramp, no jitter: cycle 0 is dry over days [1, 5), cycle 1 over [11, 15);
//! - the colonist's upkeep `MAINT` = 1e-4 of its body a second, `BODY` = 40, meat yield `Y_MEAT` = 0.5:
//!   a colonist-day of food is 1e-4 × 40 × 60 / 0.5 = 0.48 organic units (`provisions_per_colonist`);
//! - its drink `DRINK` = 0.003 m³ a day (the requirement's 3 L);
//! - `dry_share` 0.5, `spears_per_colonist` 1.0; a party of 2.
//!
//! Goal 4 for the party of 2 and a 4-day first dry season: days = 0.5 × 4 = 2;
//! food = 0.48 × 2 colonists × 2 days = 1.92 organic units; water = 0.003 × 2 × 2 = 0.012 m³.
//! Goal 3: ceil(1.0 × 2) = 2 spears (3 for a party of 3).

use cubarium_voxel::weather::{Climate, DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::query::GoalRow;
use colony::stock::Spear;
use colony::{BioFood, BuildingKind, ColonyState, Held, SiteCell, Stock};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Food, Founder, SettlementConfig};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig, saved};

const V: f64 = 0.25;
const W: u32 = 32;
const H: u32 = 12;
const DEPTH: u32 = 16;
const TOP: u32 = 5;

const DAY_MIN: f64 = 1.0;
const TICKS_PER_DAY: f64 = DAY_MIN * 60.0 * 20.0;
const PHASE: f64 = 1.0;
const LEN: f64 = 4.0;
const EVERY: f64 = 10.0;
const MAINT: f64 = 1e-4;
const BODY: f64 = 40.0;
const Y_MEAT: f64 = 0.5;
const DRINK: f64 = 0.003;

/// Goal 4 for a party of 2 (module note's arithmetic).
const FOOD_2: f64 = 1.92;
const WATER_2: f64 = 0.012;

const STORE_AT: [u32; 3] = [8, TOP, 2];
const GRILL_AT: [u32; 3] = [12, TOP, 2];
const CISTERN_AT: [u32; 3] = [16, TOP, 2];
const CISTERN_B_AT: [u32; 3] = [22, TOP, 2];
const POND: [u32; 3] = [28, TOP, 10];

fn climate(on: bool) -> Climate {
    Climate {
        dry_season: on,
        dry_season_every_days: EVERY,
        dry_season_len_days: LEN,
        dry_season_phase_days: PHASE,
        dry_season_len_step_days: 0.0,
        dry_season_len_max_days: LEN,
        dry_season_wet_step_days: 0.0,
        dry_season_wet_min_days: 0.0,
        dry_season_jitter_days: 0.0,
        ..Climate::default()
    }
}

fn world(dry_seasons: bool) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: DEPTH,
        voxel_m: V,
        day: DayClock { mode: DayMode::Off, length_min: DAY_MIN, ..DayClock::default() },
        climate: climate(dry_seasons),
        evaporation_m_per_s: 0.0,
        rain_m_per_s: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn knobs() -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.goals.spears_per_colonist = 1.0;
    k.goals.dry_share = 0.5;
    k.thirst.drink_m3_per_day = DRINK;
    k.cistern.inner_x = 2;
    k.cistern.inner_z = 2;
    k.cistern.depth = 3;
    k
}

fn sim_of(world: World) -> Sim {
    let mut config = FaunaConfig { settlement: knobs(), ..FaunaConfig::default() };
    let phys = &mut config.founders[Founder::Colonist.index()];
    phys.core.maintenance_per_s = MAINT;
    phys.core.body_max = BODY;
    phys.yield_by_food[Food::Carrion.index()] = Y_MEAT;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    // The fixture's unit of food is the hand-worked one (module note).
    let per_day = colony::provisions_per_colonist(sim.fauna().config(), sim.world().config().day.day_s());
    assert!((per_day - 0.48).abs() < 1e-12, "fixture: a colonist-day of food is 0.48, got {per_day}");
    sim
}

/// `n` colonists land together, then the goals first see them.
fn land(sim: &mut Sim, n: u32) -> Vec<u64> {
    let ids = (0..n).map(|i| sim.spawn_colonist(At::Face { x: 2 + 2 * i, y: TOP, z: 12 }, 0.0).expect("a colonist")).collect();
    sim.advance_goals();
    ids
}

fn row(sim: &Sim) -> GoalRow {
    colony::query::goal_row(&colony::state(sim.fauna()))
}

fn at(row: &GoalRow, done: u8, current: Option<&str>) -> bool {
    row.done == done && row.current.as_deref() == current
}

fn check(sim: &mut Sim, done: u8, current: Option<&str>, when: &str) {
    sim.advance_goals();
    let r = row(sim);
    assert!(at(&r, done, current), "{when}: want {done} done, showing {current:?}; got {r:?}");
}

fn state_mut(sim: &mut Sim) -> bevy_ecs::world::Mut<'_, ColonyState> {
    sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>()
}

/// A complete store (no cells) with room to spare; its store id.
fn store(sim: &mut Sim) -> u64 {
    let b = colony::place_building(sim.fauna_mut(), BuildingKind::Store, STORE_AT, Vec::new(), 1e6).expect("a store");
    colony::state(sim.fauna()).buildings.get(b).and_then(|b| b.store).expect("its store")
}

fn grill(sim: &mut Sim) -> u64 {
    colony::place_building(sim.fauna_mut(), BuildingKind::Grill, GRILL_AT, Vec::new(), 0.0).expect("a grill")
}

/// A cistern at `origin`, its inside dug out of the soil; complete, or with one kerb cell unbuilt.
fn cistern(sim: &mut Sim, origin: [u32; 3], complete: bool) -> u64 {
    for c in inside(sim, origin) {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material: Material::Air });
    }
    let cells = if complete { Vec::new() } else { vec![SiteCell::new([origin[0], origin[1] + 1, origin[2]], Material::Rock, None)] };
    let b = colony::place_building(sim.fauna_mut(), BuildingKind::Cistern, origin, cells, 0.0).expect("a cistern");
    assert_eq!(colony::state(sim.fauna()).buildings.get(b).expect("placed").complete, complete, "fixture: the cistern's state");
    b
}

fn inside(sim: &Sim, origin: [u32; 3]) -> Vec<[u32; 3]> {
    colony::blueprints::cistern_inside(&sim.fauna().config().settlement, origin, sim.world().config())
}

/// `m3` of water into world cells `cells` (air), each filled before the next; all of it goes in.
fn pour(sim: &mut Sim, cells: &[[u32; 3]], m3: f64) {
    let mut rest = m3;
    for c in cells {
        rest -= sim.world_mut().apply(WorldCommand::AddWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: rest });
        if rest <= 1e-15 {
            return;
        }
    }
    panic!("fixture: {rest} of {m3} m³ found no room in {cells:?}");
}

/// `m3` of water into the cistern at `origin`, lowest cells first.
fn fill(sim: &mut Sim, origin: [u32; 3], m3: f64) {
    let cells = inside(sim, origin);
    pour(sim, &cells, m3);
}

fn stow(sim: &mut Sim, store: u64, stock: Stock) {
    let mut s = state_mut(sim);
    let id = s.ids.take();
    let st = s.stores.get_mut(store).expect("the store");
    match st.lots.binary_search_by_key(&stock.key(), |h| h.stock.key()) {
        Ok(k) => st.lots[k].stock.merge(stock).expect("one key"),
        Err(k) => st.lots.insert(k, Held { id, stock }),
    }
}

fn meat(organic: f64) -> Stock {
    Stock::bio(BioFood::Meat, Taken { organic, mineral: 0.0, energy: 0.0 })
}

/// The store's meat set to exactly `organic`.
fn set_meat(sim: &mut Sim, store: u64, organic: f64) {
    state_mut(sim).stores.get_mut(store).expect("the store").lots.retain(|h| !matches!(h.stock, Stock::Bio { food: BioFood::Meat, .. }));
    stow(sim, store, meat(organic));
}

fn spears(n: usize) -> Stock {
    Stock::Spears(vec![Spear { wood: Taken { organic: 0.1, mineral: 0.0, energy: 0.4 }, stone: 1, parcels: Vec::new() }; n])
}

/// The world's clock moved on to world day `day` (no simulation).
fn to_day(sim: &mut Sim, day: f64) {
    let target = (day * TICKS_PER_DAY).ceil() as u64;
    assert!(sim.world().tick() <= target, "fixture: the clock only moves on");
    while sim.world().tick() < target {
        sim.world_mut().advance_tick();
    }
}

/// Goals 1 to 3 in place for a party of 2 (a store, a built cistern, a grill, 2 spears). The store.
fn first_three(sim: &mut Sim) -> u64 {
    let s = store(sim);
    cistern(sim, CISTERN_AT, true);
    grill(sim);
    stow(sim, s, spears(2));
    s
}

/// **In order, and a later goal already met completes at once when its turn comes.** Before
/// the landing nothing has started. A world holding a grill, the party's spears and the whole
/// stock (food in the store, water in a built cistern) but no store-and-cistern pair yet stays at
/// goal 1. When the missing piece is built, one tick ([`Sim::step`], the game's path) completes
/// goals 1 to 4 together and shows goal 5. Rejects: goals ticked out of order, a later goal
/// waiting a tick per goal, the goals not advanced by the tick.
#[test]
fn goals_go_in_order_and_one_already_met_completes_at_once() {
    let mut sim = sim_of(world(true));
    sim.advance_goals();
    assert!(!row(&sim).started, "before the landing the goals have not started: {:?}", row(&sim));
    land(&mut sim, 2);
    let r = row(&sim);
    assert!(r.started && at(&r, 0, Some("store_and_cistern")), "after the landing: goal 1 shown, {r:?}");

    // Everything but the cistern: a store with spears and twice the food, a grill, and a
    // cistern that is only planned (one kerb cell unbuilt) already holding twice the water.
    let s = store(&mut sim);
    grill(&mut sim);
    stow(&mut sim, s, spears(2));
    stow(&mut sim, s, meat(2.0 * FOOD_2));
    check(&mut sim, 0, Some("store_and_cistern"), "a store and a grill, no cistern");
    cistern(&mut sim, CISTERN_B_AT, false);
    fill(&mut sim, CISTERN_B_AT, 2.0 * WATER_2);
    check(&mut sim, 0, Some("store_and_cistern"), "the cistern only planned");

    cistern(&mut sim, CISTERN_AT, true);
    fill(&mut sim, CISTERN_AT, 2.0 * WATER_2);
    sim.step();
    let r = row(&sim);
    assert!(at(&r, 4, Some("dry_season")), "one tick after the cistern is built: goals 1-4 done, goal 5 shown; {r:?}");
}

/// **A completed goal stays completed.** Goals 1 to 3 done; then the spears, the grill and the
/// cistern are all gone (a goal's condition stops holding): it stays at 3 done, showing goal 4.
#[test]
fn a_completed_goal_never_unticks() {
    let mut sim = sim_of(world(true));
    land(&mut sim, 2);
    let s = first_three(&mut sim);
    check(&mut sim, 3, Some("stocked"), "goals 1-3 in place");
    {
        let mut st = state_mut(&mut sim);
        st.stores.get_mut(s).expect("the store").lots.clear();
        st.buildings.0.retain(|b| b.kind != BuildingKind::Grill && b.kind != BuildingKind::Cistern);
    }
    check(&mut sim, 3, Some("stocked"), "spears, grill and cistern gone");
}

/// **Goal 3 counts the spears the colony holds now, wherever it holds them, against the
/// landing party.** A party of 3 needs 3. Three were made (one in the store, one in a
/// colonist's hands, one loose) but the loose one is gone again before goal 3 comes up: with
/// goals 1 and 2 met it stops at goal 3 (2 held < 3). One more laid loose completes it.
/// Rejects: counting spears ever made, counting only the store's, a target from a later head
/// count or a fixed number.
#[test]
fn spears_count_those_held_anywhere_against_the_landing_party() {
    let mut sim = sim_of(world(true));
    let ids = land(&mut sim, 3);
    let s = store(&mut sim);
    stow(&mut sim, s, spears(1));
    colony::give_carry(sim.fauna_mut(), ids[0], spears(1)).expect("a spear in hand");
    let loose = colony::place_item(sim.fauna_mut(), spears(1), [2.0, TOP as f64 * V + V, 1.0]).expect("a loose spear");
    state_mut(&mut sim).items.take(loose).expect("the loose spear is lost");

    cistern(&mut sim, CISTERN_AT, true);
    grill(&mut sim);
    check(&mut sim, 2, Some("spears"), "two spears held for a party of three");
    colony::place_item(sim.fauna_mut(), spears(1), [3.0, TOP as f64 * V + V, 1.0]).expect("a loose spear");
    check(&mut sim, 3, Some("stocked"), "store 1 + hands 1 + loose 1 for a party of three");
}

/// **Goal 4's amounts, worked by hand from the knobs** (module note: 1.92 food, 0.012 m³ water
/// for 2 colonists over half a 4-day dry season), each needed: 2 % short of either keeps it
/// open, 2 % over both completes it. Rejects: food or water off by the party, the share, the
/// day length or the yield (each at least a factor of 2 here), or only one of the two checked.
#[test]
fn the_stock_goal_wants_half_the_first_dry_seasons_food_and_water() {
    let mut sim = sim_of(world(true));
    land(&mut sim, 2);
    let s = first_three(&mut sim);
    set_meat(&mut sim, s, 1.02 * FOOD_2);
    fill(&mut sim, CISTERN_AT, 0.98 * WATER_2);
    check(&mut sim, 3, Some("stocked"), "food enough, water 2 % short");
    set_meat(&mut sim, s, 0.98 * FOOD_2);
    fill(&mut sim, CISTERN_AT, 0.04 * WATER_2);
    check(&mut sim, 3, Some("stocked"), "water enough, food 2 % short");
    set_meat(&mut sim, s, 1.02 * FOOD_2);
    check(&mut sim, 4, Some("dry_season"), "both 2 % over");
}

/// **Goal 4's water is the water standing in built cisterns, nothing else.** Food enough, the
/// built cistern dry, and twice the water elsewhere: in a pond, as a water lot in the store, in
/// a colonist's hands, and inside a second cistern that is not finished. It stays at goal 4
/// until the built cistern holds the amount.
#[test]
fn the_stock_goal_counts_only_water_in_built_cisterns() {
    let mut sim = sim_of(world(true));
    let ids = land(&mut sim, 2);
    let s = first_three(&mut sim);
    set_meat(&mut sim, s, 1.02 * FOOD_2);
    let pond = [POND, [POND[0] + 1, POND[1], POND[2]]];
    for c in pond {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material: Material::Air });
    }
    pour(&mut sim, &pond, 2.0 * WATER_2);
    stow(&mut sim, s, Stock::Water { m3: 2.0 * WATER_2 });
    colony::give_carry(sim.fauna_mut(), ids[1], Stock::Water { m3: 2.0 * WATER_2 }).expect("water in hand");
    cistern(&mut sim, CISTERN_B_AT, false);
    fill(&mut sim, CISTERN_B_AT, 2.0 * WATER_2);
    check(&mut sim, 3, Some("stocked"), "water everywhere but a built cistern");
    fill(&mut sim, CISTERN_AT, 1.02 * WATER_2);
    check(&mut sim, 4, Some("dry_season"), "the built cistern holds the amount");
}

/// **Goal 5 is the first dry season after the landing, and only its end.** The party lands in
/// the wet spell after dry season 0 has ended (day 6), so its first dry season is cycle 1, days
/// [11, 15). Goals 1 to 4 done: still open at landing, in the wet spell (day 10), inside the dry
/// season (day 12); done once it has ended (day 15.5) with the colonists alive. Rejects: an
/// earlier, already ended season counted, completing when the season starts or while it runs.
#[test]
fn the_dry_season_goal_completes_when_the_first_dry_season_after_landing_ends() {
    let mut sim = sim_of(world(true));
    to_day(&mut sim, 6.0);
    land(&mut sim, 2);
    let s = first_three(&mut sim);
    set_meat(&mut sim, s, 1.02 * FOOD_2);
    fill(&mut sim, CISTERN_AT, 1.02 * WATER_2);
    check(&mut sim, 4, Some("dry_season"), "landed after dry season 0 ended");
    to_day(&mut sim, 10.0);
    check(&mut sim, 4, Some("dry_season"), "day 10, wet");
    to_day(&mut sim, 12.0);
    check(&mut sim, 4, Some("dry_season"), "day 12, inside the first dry season");
    to_day(&mut sim, 15.5);
    check(&mut sim, 5, None, "day 15.5, the first dry season over, colonists alive");
}

/// **No colonist alive when the first dry season ends: goal 5 never completes, and nothing
/// else happens.** Landed on day 0.5; goals 1 to 4 done; every colonist gone on day 3 (inside
/// the season): the row is unchanged (no failure state). Past the season's end (day 5.5) still
/// open; a newcomer after it does not complete it, nor does the next dry season's end
/// (day 15.5). Rejects: "alive now" checked instead of at the season's end, a later season
/// counted.
#[test]
fn the_dry_season_goal_needs_a_colonist_alive_at_its_end() {
    let mut sim = sim_of(world(true));
    to_day(&mut sim, 0.5);
    let ids = land(&mut sim, 2);
    let s = first_three(&mut sim);
    set_meat(&mut sim, s, 1.02 * FOOD_2);
    fill(&mut sim, CISTERN_AT, 1.02 * WATER_2);
    check(&mut sim, 4, Some("dry_season"), "goals 1-4 before the season");
    to_day(&mut sim, 3.0);
    for id in ids {
        sim.edit(|e| e.remove_animal(id)).expect("a colonist gone");
    }
    check(&mut sim, 4, Some("dry_season"), "the last colonist gone mid-season");
    to_day(&mut sim, 5.5);
    check(&mut sim, 4, Some("dry_season"), "the season over with nobody alive");
    sim.spawn_colonist(At::Face { x: 4, y: TOP, z: 12 }, 0.0).expect("a newcomer");
    check(&mut sim, 4, Some("dry_season"), "a newcomer after the season");
    to_day(&mut sim, 15.5);
    check(&mut sim, 4, Some("dry_season"), "the next dry season over");
}

/// **The first dry season arriving before the stock fails nothing, and goal 5 still counts it.**
/// Landed on day 0.5 with goals 1 to 3 done and no stock: inside the season (day 3) and after it
/// (day 5.5) the row stays at goal 4. Stocked on day 6 (for that first season's 4 days), goals 4
/// and 5 complete together. Rejects: a failure or skip when the season comes first, goal 5
/// waiting for a later season.
#[test]
fn a_dry_season_before_the_stock_fails_nothing_and_still_counts() {
    let mut sim = sim_of(world(true));
    to_day(&mut sim, 0.5);
    land(&mut sim, 2);
    let s = first_three(&mut sim);
    check(&mut sim, 3, Some("stocked"), "no stock before the season");
    to_day(&mut sim, 3.0);
    check(&mut sim, 3, Some("stocked"), "inside the season, unstocked");
    to_day(&mut sim, 5.5);
    check(&mut sim, 3, Some("stocked"), "the season over, unstocked");
    to_day(&mut sim, 6.0);
    set_meat(&mut sim, s, 1.02 * FOOD_2);
    fill(&mut sim, CISTERN_AT, 1.02 * WATER_2);
    check(&mut sim, 5, None, "stocked after the season it came through");
}

/// The world, plants and animals saved and loaded into a new Sim (its construction is the load).
fn reload(sim: &Sim) -> Sim {
    let (world, flora, fauna) = saved::decode(&sim.world().save(), &cubarium_voxel_flora::snapshot::encode(sim.flora()), &sim.fauna().save(), &[]).expect("the save loads");
    Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

/// **A save from before the goals loads at goal 1 and is checked at once.** The colony holds
/// goals 1 to 3's buildings and spears, its goal state the empty one a save from before reads
/// as (`#[serde(default)]`). Loaded, with no tick run: started, and 3 done.
#[test]
fn a_save_from_before_is_checked_at_once_on_load() {
    let mut sim = sim_of(world(true));
    sim.spawn_colonist(At::Face { x: 2, y: TOP, z: 12 }, 0.0).expect("a colonist");
    sim.spawn_colonist(At::Face { x: 4, y: TOP, z: 12 }, 0.0).expect("a colonist");
    first_three(&mut sim);
    state_mut(&mut sim).goals = Default::default();
    assert!(!row(&sim).started && row(&sim).done == 0, "fixture: no goal state, {:?}", row(&sim));
    let back = reload(&sim);
    let r = row(&back);
    assert!(r.started && at(&r, 3, Some("stocked")), "loaded, before any tick: {r:?}");
}

/// **The goal state is saved with the colony.** Goals 1 to 3 done, then the spears gone (still
/// 3 done); after a save and a load it is 3 done, not the 2 a re-check of the world alone
/// would give.
#[test]
fn the_goal_state_survives_a_save_and_load() {
    let mut sim = sim_of(world(true));
    land(&mut sim, 2);
    let s = first_three(&mut sim);
    check(&mut sim, 3, Some("stocked"), "goals 1-3 in place");
    state_mut(&mut sim).stores.get_mut(s).expect("the store").lots.clear();
    check(&mut sim, 3, Some("stocked"), "the spears gone");
    let back = reload(&sim);
    let r = row(&back);
    assert!(r.started && at(&r, 3, Some("stocked")), "after the load: {r:?}");
}

/// **With dry seasons off there is no first dry season**: goal 4 asks for nothing (half of
/// zero days' needs) and goal 5 never completes, however long the colony lives (day 40).
/// Rejects: a dry season taken to have ended when there is none, a non-finite or stray target.
#[test]
fn with_dry_seasons_off_the_last_goal_never_completes() {
    let mut sim = sim_of(world(false));
    land(&mut sim, 2);
    first_three(&mut sim);
    check(&mut sim, 4, Some("dry_season"), "dry seasons off, goals 1-3 done, no stock");
    to_day(&mut sim, 40.0);
    check(&mut sim, 4, Some("dry_season"), "day 40, dry seasons off");
}
