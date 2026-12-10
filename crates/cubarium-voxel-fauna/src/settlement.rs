//! **The settler colony's numbers** (`fauna.settlement.*`; colony P1 CONTRACT,
//! `design/colony-p1-plan-2026-10-21.md` §3.1, the plan's `colony.*` knobs).
//!
//! The colony layer (`cubarium-voxel-colony`) keeps its state in this layer's world and its save,
//! so its knobs ride in this layer's config: saved with it, set with `--set fauna.settlement.…`,
//! listed in `design/parameters.md`. Named `settlement` because `fauna.colony` is the tree-guard
//! colony's table ([`crate::colony::ColonyTable`]). Nothing in this crate reads them: with no
//! colonist in the world they reach nothing.
//!
//! Every value here is an **interim engineering default** (the plan's §8 questions are Wrysk's):
//! the flush caps aim at the roadmap's ≤ ~100 ms edit hitch at most once a second (§2.1.4), the
//! display units are a readable size for the UI, nothing more.
//!
//! **FOOD-STAPLE (2026-10-22): nothing the sim decides reads the display units.** A load is a
//! share of the carrier's body, work is paced per organic unit, a store's capacity is in each
//! stock's own unit (organic units, cells, m³), and a trip is worth the walk by its net return in
//! the colonist's own physiology ([`SettlementConfig::trip_margin`];
//! `design/7_Research/colonist-food-2026-10-21/budget.md` §5).

use serde::{Deserialize, Serialize};

#[path = "settlement_dig.rs"]
mod dig;
pub use dig::{BuildCost, BuildStock, DigBuildConfig, ShelterShape, VAULTTREE_WOOD_PER_M3, WallKnobs, WallMaterial, WallTable};
#[path = "settlement_wood_meat.rs"]
mod wood_meat;
pub use wood_meat::{saved_strike_hunter, strike_hunter, ColonistStrike, WoodMeatConfig};

/// The settler colony's knobs ([`crate::FaunaConfig::settlement`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SettlementConfig {
    /// Seconds between terrain flushes: colony cell edits wait in a capped queue and are written
    /// as one batch at most this often (plan §2.1.4), counted in sim ticks.
    pub edit_period_s: f64,
    /// Cells one flush writes at most; the rest wait (a visible backlog).
    pub flush_max_cells: u32,
    /// Dirty edit chunks (`cubarium_voxel::edit_log::chunk_of`) one flush touches at most.
    pub flush_max_chunks: u32,
    /// Seconds a cell op that would seal an animal waits (`Occupied`) before it is refused.
    pub occupied_retry_s: f64,
    /// Route fields (one per active destination) the colony keeps at most; the least recently
    /// used is evicted first, ties by goal.
    pub route_fields_max: u32,
    /// Route steps the assignment pass searches outward from an idle colonist for work.
    pub work_search_steps: u32,
    /// Seconds an open designation nobody takes waits before it shows its most common reason.
    pub blocked_after_s: f64,
    /// Seconds a fleeing colonist keeps its job's reservations before releasing them.
    pub yield_hold_s: f64,
    /// Metres from a target a colonist works it from (horizontal, wrapped), and the most a
    /// carry is set down or picked up from.
    pub reach_m: f64,
    /// Route steps ahead a travelling colonist steers at (`RouteGraph::pursue`).
    pub pursue_steps: u32,
    /// A store's capacity for organic stock (fruit, wood, meat, meals), organic units.
    /// FOOD-STAPLE: 500, about one grown frondgrazer's carcass (~450) or five hours of six
    /// colonists' raw food (~16 an hour each, the budget's §2).
    pub store_organic: f64,
    /// A store's capacity for stone and spoil, cells (today's 40 items of 8 cells: unchanged).
    pub store_cells: f64,
    /// **The trip's margin** (FOOD-STAPLE, budget §5): a trip for food or wood is worth the walk
    /// while `yield × take ≥ trip_margin × (maintenance + motor) × body × (walk / cruise + work)`,
    /// in the colonist's own physiology. Dimensionless. 2: the trip pays its own upkeep and as
    /// much again, for the hours the colonist does not work (it sleeps half the day; budget §2's
    /// planning mean is half its walking cost).
    pub trip_margin: f64,
    /// TRAVEL-ARRIVE watchdog: seconds a travel may go without its route distance to its goal
    /// falling by [`SettlementConfig::travel_progress_steps`] before its job is dropped
    /// (`NoProgress`).
    pub travel_progress_s: f64,
    /// TRAVEL-ARRIVE watchdog: route steps a travel's distance to its goal must fall by within
    /// [`SettlementConfig::travel_progress_s`].
    pub travel_progress_steps: u32,
    /// TRAVEL-ARRIVE: seconds a colonist whose travel was dropped for no progress leaves that
    /// work to others before it may take it again.
    pub travel_shun_s: f64,
    /// **Display units**: how much stock one item is, per item kind, in the stock's own unit
    /// (organic units for fruit, wood, meat and meals; cells for stone and spoil; m³ for water).
    /// Only the UI's counts read them (FOOD-STAPLE): no load, work time, capacity or gate does.
    pub units: ItemUnits,
    /// J-GATHER: the gather job's numbers ([`GatherKnobs`]).
    pub gather: GatherKnobs,
    /// J-GATHER: when a colonist heads to a shelter to sleep ([`SleepKnobs`]).
    pub sleep: SleepKnobs,
    /// Dig, dump and build (J-DIG-BUILD): work times, loads, costs and blueprint shapes.
    pub dig: DigBuildConfig,
    /// Fell, hunt and butcher (J-WOOD-MEAT): work times, loads, the chase and the colonist's strike.
    pub wood_meat: WoodMeatConfig,
    /// ORDERS-SIM-A: orders are offers (priority dots, take or refuse) and the drones that
    /// deliver them ([`OrderKnobs`]).
    pub orders: OrderKnobs,
    /// LANDING-PROVISIONS: the landing party and the meals it brings ([`LandingKnobs`]).
    pub landing: LandingKnobs,
    /// STATIONS-A: the hunter's rack and its posts ([`StationKnobs`]).
    pub stations: StationKnobs,
    /// BEACONS (ORDERS-SIM-B1): ongoing work in an area ([`BeaconKnobs`]).
    pub beacons: BeaconKnobs,
    /// PLAN-LAYER (ORDERS-SIM-B2): the AI's plan of the world, its diff worked as dig and build
    /// ([`PlanKnobs`]).
    pub plan: PlanKnobs,
    /// DIRT-PILE: the covered dirt piles the colony keeps spare dug soil on and takes it back
    /// from ([`PileKnobs`]).
    pub pile: PileKnobs,
    /// LATRINE: when a colonist needs to go, and where ([`LatrineKnobs`]).
    pub latrine: LatrineKnobs,
    /// CISTERN: the stone water tank and the colonists' fetching of water to it ([`CisternKnobs`]).
    pub cistern: CisternKnobs,
    /// CISTERN-2: a colonist's thirst, when it drinks, weakens and dies of it ([`ThirstKnobs`]).
    pub thirst: ThirstKnobs,
    /// GOAL-LINE: the demo's staged goals, the spears and the stock they ask for ([`GoalKnobs`]).
    pub goals: GoalKnobs,
}

/// **The demo's staged goals** (GOAL-LINE; Wrysk, 2026-12-07/08, `design/demo-loop-checklist-2026-12-07.md`
/// rows 3 and 22): five goals shown one at a time before the first dry season
/// (`cubarium_voxel_colony::goals`). Two of them ask for an amount, set here.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GoalKnobs {
    /// **Spears the third goal asks for, per colonist at landing** (rounded up). 1.0: a spear
    /// each, 3 for the demo's party of three.
    pub spears_per_colonist: f64,
    /// **The share of the first dry season the fourth goal stocks for**: the store's food and the
    /// cistern's water each cover the landing party for this share of the season's days. 0.5
    /// (Wrysk, 2026-12-07: about half the dry season's needs, so the colony still forages and
    /// hunts during it).
    pub dry_share: f64,
}

impl Default for GoalKnobs {
    fn default() -> GoalKnobs {
        GoalKnobs { spears_per_colonist: 1.0, dry_share: 0.5 }
    }
}

/// **The cistern** (CISTERN; Wrysk, 2026-12-07: the water store is "its own thing. a big
/// cistern", filled first by colonists hauling water). CISTERN-3 (Wrysk, 2026-12-08: "an
/// above-ground open stone tank seems kindof off. cistern should be covered and perhapse put into
/// the ground", "cistern is lined ... plastic film", and of the cover "A is fine": a plank lid
/// with an open draw hatch): a pit dug into the ground, lined with the ship's plastic film
/// (`Material::Liner`, sealed) so it does not seep, a low stone kerb one course round its rim at
/// ground level and a plank lid over it, every cell but the draw hatch at the front, through
/// which colonists pour and draw and the player sees the water. The water it holds is the
/// world's own free water in its inside cells (CISTERN-2), at most the inside's volume; the lid
/// keeps rain and the sun off all but the hatch. Placeholders, untuned.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CisternKnobs {
    /// **The pit's inside along x, cells** (at least one). 3 (0.375 m at the 0.125 m voxel).
    pub inner_x: u32,
    /// **The pit's inside along z, cells** (at least one). 3.
    pub inner_z: u32,
    /// **The courses of water it holds, cells** (at least one), all below the ground face it is
    /// placed on; its liner floor lies one course lower. 4 (0.5 m at the 0.125 m voxel). The
    /// capacity is the inside's volume, `inner_x × inner_z × depth` cells (0.0703 m³, about 70 l,
    /// with these defaults: about eight days of three colonists' drinking at
    /// [`ThirstKnobs::drink_m3_per_day`], before what the sun lifts through the hatch).
    pub depth: u32,
    /// **Water one trip carries, m³**: a 5 l jug from the ship's stock (CISTERN-3; Wrysk,
    /// 2026-12-08: colonists "fill large jugs", the jug 5 l). 0.005 (it was 0.0005).
    /// `cubarium_voxel_colony::jobs::fetch::load_m3` reads it.
    pub load_m3: f64,
    /// Game seconds filling the vessel takes at the water's edge. 4.
    pub fill_s: f64,
    /// **CRAFT-SIM: the liner film one sheet covers, m²** (Wrysk, 2026-12-08: the ship's stock
    /// is counted; "plastic film i think is already generic enough"). A cistern's blueprint
    /// needs its liner's area over this, rounded up, in sheets (its liner cells, one face of
    /// `voxel_m²` each: about 0.9 m², so 1 sheet, for today's pit at the 0.125 m voxel). 1.
    /// 0: the liner takes no film.
    pub film_sheet_m2: f64,
}

/// **Thirst** (CISTERN-2; Wrysk, 2026-12-07: "build thirst for colonists"). A colonist's body runs
/// short of water at a plain rate, [`ThirstKnobs::drink_m3_per_day`] a world day (the body model
/// has no stored work rate and no body heat to scale it by); the shortfall is its thirst,
/// `fauna::Animal::thirst_m3`, read here in **days of need** (shortfall ÷ the day's need, which is
/// also world days gone without water). Past [`ThirstKnobs::drink_days`] it goes to drink at the
/// nearest reachable water (a lake, a stream, a cistern), drinking its shortfall; past
/// [`ThirstKnobs::weak_days`] it weakens (slower, rising to [`ThirstKnobs::weak_slow`] at the
/// lethal point); at [`ThirstKnobs::lethal_days`] it dies of thirst (`Departure::Desiccation`).
///
/// **Spans are scaled as hunger's are**: the body's clock runs `k_metab_over_day` = 1.5 Earth days
/// of metabolism a world day (`world.ecology`, the 180× metabolic clock over the 120× day), so a
/// real span of `d` Earth days is `d / 1.5` world days. People last about three days without
/// water (weeks without food: the colonist's own fuel and reserve alone last about a week of
/// world days at its upkeep). Placeholders, untuned.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThirstKnobs {
    /// The switch: off, no body grows thirsty (the arm the check compares against). Not a
    /// number, so no registry row.
    pub on: bool,
    /// **What one colonist drinks in a world day, m³**: its thirst's rate, and the dry-season
    /// goal's arithmetic (`cubarium_voxel_colony::water_need_m3_per_day`). 0.003 (CISTERN-3;
    /// Wrysk, 2026-12-08, on raising it to about 3 l: "okay this plan sounds good"): a working
    /// colonist in the heat. It was 0.001725, the Holliday-Segar maintenance rule's 1.15 l an
    /// Earth day for the ~13 kg colonist × 1.5 Earth days of metabolism a world day, a body at
    /// rest. The thirst's spans are in days of need, so they keep their days.
    pub drink_m3_per_day: f64,
    /// **It goes to drink at this many days of need short.** 0.13 (≈ 0.2 Earth day, about five
    /// hours: a person drinks several times a day, at the first thirst, ~1 % of body water).
    pub drink_days: f64,
    /// **It weakens from this many days without water.** 0.67 (one Earth day: by then a body has
    /// lost several per cent of its water, and strength and endurance fall).
    pub weak_days: f64,
    /// **It dies of thirst at this many days without water.** 2.0 (three Earth days, the common
    /// span a person lasts without water at rest).
    pub lethal_days: f64,
    /// **How much thirst slows it at the lethal point**: its speed is × `1 − weak_slow × s`, `s`
    /// rising from 0 at `weak_days` to 1 at `lethal_days`. 0.5 (a wound's `wound_slow`: badly
    /// weakened, still on its feet).
    pub weak_slow: f64,
}

impl Default for ThirstKnobs {
    fn default() -> ThirstKnobs {
        ThirstKnobs { on: true, drink_m3_per_day: 0.003, drink_days: 0.13, weak_days: 0.67, lethal_days: 2.0, weak_slow: 0.5 }
    }
}

impl ThirstKnobs {
    /// A body's thirst in days of need: `thirst_m3` over a day's need (0 with no need).
    pub fn days(&self, thirst_m3: f64) -> f64 {
        if self.drink_m3_per_day > 0.0 { thirst_m3.max(0.0) / self.drink_m3_per_day } else { 0.0 }
    }

    /// **The thirst's slowing**: the share of its speed a body `days` of need short keeps,
    /// `1 − weak_slow × s` with `s` from 0 at `weak_days` to 1 at `lethal_days`; 1 when off.
    pub fn speed_factor(&self, days: f64) -> f64 {
        if !self.on || !(days > self.weak_days) {
            return 1.0;
        }
        let span = (self.lethal_days - self.weak_days).max(1e-9);
        let s = ((days - self.weak_days) / span).clamp(0.0, 1.0);
        (1.0 - self.weak_slow * s).clamp(0.0, 1.0)
    }
}

impl Default for CisternKnobs {
    fn default() -> CisternKnobs {
        CisternKnobs { inner_x: 3, inner_z: 3, depth: 4, load_m3: 0.005, fill_s: 4.0, film_sheet_m2: 1.0 }
    }
}

/// **Covered dirt piles** (DIRT-PILE; Wrysk, 2026-10-25: "gonna need a dirt or stone pile ...
/// the idea is that its easy to take from. but also it can just be a pile ... a dump is
/// uncovered and a dirt pile they cover so that stuff wont grow and it doesnt get soggy"). Spare
/// dug soil with no plan fill or dump to go to is heaped on a pile beside the colony's first
/// store, bottom up at a natural slope; a fill short of soil takes from it first. Placeholder
/// values: Wrysk tunes them (`cubarium_voxel_colony::pile`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PileKnobs {
    /// **A pile's footprint edge, metres**: a square this wide (whole cells, at least one) on
    /// flat dry ground. 1.5 (12 cells at the 0.125 m voxel: a heap about a colonist and a half
    /// across).
    pub footprint_m: f64,
    /// **Its slope, rise per run**: a cell `k` levels up stands only where it is at least
    /// `k / rise` cells in from the footprint's edge, so the heap rises as a stepped cone. 0.7
    /// (tan 35°, loose soil's angle of repose).
    pub rise: f64,
    /// **Seconds of work to take one cell off a pile's top** (shovelling loose dirt, much
    /// quicker than digging the same cell out of the ground, `dig.dig_soil_s`). 0.5.
    pub take_s: f64,
    /// The most piles the colony keeps: a full pile gets another beside it until this many. 2.
    pub max_piles: u32,
    /// How far from its first store, metres, the colony looks for a pile's footprint (the
    /// nearest clear flat one first). 6.
    pub search_m: f64,
    /// The clear walkway, metres, kept round a footprint: no building, store, plan cell, order
    /// cell or other pile within it. 0.25 (two cells at the 0.125 m voxel).
    pub gap_m: f64,
    /// After a placement found no footprint, seconds before it looks again. 30.
    pub retry_s: f64,
}

impl Default for PileKnobs {
    fn default() -> PileKnobs {
        PileKnobs { footprint_m: 1.5, rise: 0.7, take_s: 0.5, max_piles: 2, search_m: 6.0, gap_m: 0.25, retry_s: 30.0 }
    }
}

/// **Latrines** (LATRINE; Wrysk, 2026-10-26: "colonists have to poop obviously, so we need to set
/// up bathrooms so they arent just randomly pooping everywhere"; option A: hold it and go at a
/// latrine, else off away from camp, else where it stands; "1/day is minimum tho"). The bowel's
/// own numbers are the body's (`fauna.founders.<lineage>.bowel`, `crate::Bowel`); these are the
/// colony's: when the need is due and urgent, and the places. Placeholders, untuned.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LatrineKnobs {
    /// **At least once a game day**: a colonist holding anything for this many world days
    /// (`DayClock::day_s`) needs to go, however little it holds. 1 (Wrysk's minimum).
    pub max_hold_days: f64,
    /// Game seconds a due need may wait for the colonist's job to end; then it is urgent and the
    /// colonist drops its work to go. 600 (ten game minutes).
    pub urgent_after_s: f64,
    /// Game seconds an urgent colonist has to reach its place; then it goes where it stands (an
    /// accident). 300.
    pub hold_s: f64,
    /// Game seconds going takes, at a latrine, away from camp or where it stands (not an
    /// accident, which is at once). 30.
    pub use_s: f64,
    /// **Away from camp**: with no latrine in reach, the spot it walks to is the nearest dry
    /// ground it can reach at least this far (metres, horizontal) from every store and camp
    /// building (shelters, stations, workbenches), off plan cells and blueprints. 10.
    pub away_m: f64,
    /// Colonists one latrine takes at once (more go to the next latrine, or away). 1.
    pub users: u32,
    /// Timber cells a latrine blueprint stacks behind its floor face (its interim screen, built
    /// like wall cells; 0: complete at once). 2.
    pub screen_cells: u32,
}

impl Default for LatrineKnobs {
    fn default() -> LatrineKnobs {
        LatrineKnobs { max_hold_days: 1.0, urgent_after_s: 60.0, hold_s: 30.0, use_s: 30.0, away_m: 10.0, users: 1, screen_cells: 2 }
    }
}

/// **The plan layer** (PLAN-LAYER, ORDERS-SIM-B2; Wrysk, 2026-10-22: the plan layer is
/// "definitely how building and digging should work"): the AI sculpts a target material per
/// cell, and the difference between the plan and the world is worked as dig and build orders,
/// in pieces several colonists can work at once. Engineering values: Wrysk tunes them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlanKnobs {
    /// **A piece's edge, columns**: the plan's cells are grouped into square tiles this many
    /// columns across (x wrapped, z on a torus); each tile's diff is one Dig order and one plan
    /// building with its Build orders, so a plan over several tiles is worked by several
    /// colonists at once. 8 (one metre at the 0.125 m voxel, about a colonist's own reach round
    /// it).
    pub piece_cols: u32,
    /// Build orders each piece's plan building keeps open or taken while it has cells to build
    /// (one colonist works each). 1: pieces are small; more colonists work more pieces.
    pub crews: u32,
    /// The most cells one plan edit may set, clear or re-dot (a box over this is refused). 65536
    /// (a 32 x 32 x 64 sculpt).
    pub edit_max_cells: u32,
}

impl Default for PlanKnobs {
    fn default() -> PlanKnobs {
        PlanKnobs { piece_cols: 8, crews: 1, edit_max_cells: 65_536 }
    }
}

/// **Beacons** (BEACONS, ORDERS-SIM-B1; Wrysk, 2026-10-22, `design/colony-orders-brainstorm-2026-10-22.md`
/// §3: a beacon is ongoing work in an area, "colonists work outward from the beacon, nearest
/// first", with a job, a radius, an optional "until" and a crew size). A delivered beacon keeps
/// up to its crew of its own orders open or taken, opening the next target nearest its centre.
/// Engineering values: Wrysk tunes them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BeaconKnobs {
    /// The crew a new beacon gets unless the AI sets one: how many of its orders it keeps open
    /// or taken at once. 2.
    pub crew: u32,
    /// How often a beacon looks for new targets, seconds (its scan; every boundary with 0 or
    /// below). 2: a scan is a bounded search of its own radius, and fruit ripening or prey
    /// walking in is found within a couple of seconds.
    pub scan_s: f64,
    /// **No stall**: an order of a beacon left open this long while a free colonist searched
    /// for work and did not take it (every free colonist refused it, could not reach it, or it
    /// was not worth the walk) is withdrawn, so its crew slot goes to the next target. Seconds
    /// of such searching, not of wall time. 30.
    pub stale_s: f64,
    /// A withdrawn target (stale, cancelled by the AI) is skipped by its beacon's scans this
    /// long, seconds. 300 (FLEE-SITE's memory, `orders.fled_memory_s`): a refusal for danger
    /// has faded by then.
    pub skip_s: f64,
    /// The sites one gather order of a beacon names, its nearest stocked sites not in another
    /// order: a gatherer's trip takes from them nearest first until its load is full (one site
    /// alone is rarely worth the walk). 8.
    pub gather_sites: u32,
}

impl Default for BeaconKnobs {
    fn default() -> BeaconKnobs {
        BeaconKnobs { crew: 2, scan_s: 2.0, stale_s: 30.0, skip_s: 300.0, gather_sites: 8 }
    }
}

/// **Stations** (STATIONS-A; Wrysk, 2026-10-23: "it could be done via stations - like a hunters
/// rack ... someone will do it ... because its an open job role"; "probably need an upgrade path
/// so that stations support more than a single worker"). A station opens posts while its need
/// is unmet; the best-suited free colonist takes one. Engineering values: Wrysk tunes them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StationKnobs {
    /// **The hunter's rack's "keep this much meat" dial** a new rack starts with, in world days
    /// (`DayClock::day_s`) of meat per standing colonist (the landing's own per-colonist day,
    /// `cubarium_voxel_colony::provisions_per_colonist`). Its post is open while the stores hold
    /// less meat than this. 1 (his "about a day of food per colonist").
    pub rack_keep_days: f64,
    /// Posts each upgrade level of a station adds. 1: a level-1 rack has one post.
    pub posts_per_level: u32,
    /// Timber cells a rack blueprint stacks on its floor face (its stand-in block, built by the
    /// Build job like any wall cell). 1.
    pub rack_cells: u32,
    /// **HUNT-PARTY: the largest hunt party a rack's holder musters**, the holder included (Wrysk,
    /// 2026-10-25, option A: "The rack offers a hunt, and colonists sign up for it"). It weighs
    /// each quarry at parties of 1 up to this. 3 (the landing party); a placeholder.
    pub party_max: u32,
    /// **HUNT-PARTY: game seconds a mustering party waits** at the rack for its seats to fill
    /// before the order closes, its joiners go free and the holder sets that quarry aside until
    /// its next hunt. 120; a placeholder.
    pub muster_s: f64,
}

impl Default for StationKnobs {
    fn default() -> StationKnobs {
        // ECO-C4a: 3.0 world days (36 real min on a 12-min day; working default for the
        // colony thread to tune).
        StationKnobs { rack_keep_days: 3.0, posts_per_level: 1, rack_cells: 1, party_max: 3, muster_s: 120.0 }
    }
}

/// **The landing** (LANDING-PROVISIONS; Wrysk, 2026-10-22: "shouldnt colonists land with enough
/// provisions to get them through the first day or so? and id start with 3 tbh, but that can vary
/// and depend on map size or adjust later"). Colonists arrive as a party with their store, and
/// the store holds meals for the party: meat, the colony's staple (FOOD-STAPLE), sized from the
/// colonist's own upkeep (`cubarium_voxel_colony::provisions`). The meat is an import, booked
/// `landed_in` in the colony's books.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LandingKnobs {
    /// Colonists a landing brings unless told otherwise. 3 (his pick). Scaling it with the map's
    /// size would go here ("can vary and depend on map size"); not built.
    pub party: u32,
    /// World days (`DayClock::day_s`) of meals the landing's store holds for its party. 1.5
    /// ("the first day or so"). 0: none.
    pub provisions_days: f64,
    /// SUMMON-READY: when a world is ready for a landing ([`ReadyKnobs`]).
    pub ready: ReadyKnobs,
    /// **CRAFT-SIM: sheets of plastic film the landing brings** in its store, with the food
    /// (Wrysk, 2026-12-08: the ship's stock is counted; building a cistern's liner uses it).
    /// 2 (a first guess: two cisterns of today's size).
    pub film_sheets: u32,
    /// **CRAFT-SIM: pieces of scrap metal the landing brings** in its store ("grill would use
    /// some like scrap metal ... generic enough that other buildings or crafting might require
    /// it early on"). 6 (a first guess: three grills' grates).
    pub scrap_metal_pieces: u32,
}

impl Default for LandingKnobs {
    fn default() -> LandingKnobs {
        // ECO-C4a: 5.0 world days (60 real min on a 12-min day, ~1 colonist fasting window;
        // working default for the colony thread to tune).
        LandingKnobs { party: 3, provisions_days: 5.0, ready: ReadyKnobs::default(), film_sheets: 2, scrap_metal_pieces: 6 }
    }
}

/// **When a world is ready for colonists** (SUMMON-READY; Wrysk, 2026-10-24: "C was the plan",
/// summoning unlocks once a world passes a readiness check, on any grown or saved world; the
/// colonists' meat comes from hunting, not carrion). The check
/// (`cubarium_voxel_colony::readiness`) asks whether the food in reach of a landing site feeds
/// the party for `days` world days once its provisions are gone (they are not counted): the
/// huntable prey in reach (a share `prey_take` of its standing meat) plus the fruit the reach
/// sets over those days, at least `prey_share` of it from prey and `fruit_share` from fruit.
/// Carcasses never count. Across the whole world, at least `born_share` of huntable bodies
/// must have been born here. Interim engineering values, for Wrysk to tune.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReadyKnobs {
    /// Horizontal distance from the landing site, metres, within which food counts as in
    /// reach. 30: half a minute's walk each way at a colonist's ~1 m/s cruise; from its middle
    /// it covers most of the 80 m strip and of a 64 m square world.
    pub reach_m: f64,
    /// World days (`DayClock::day_s`) of the party's food the reach must hold. 3: "a few days"
    /// past the provisions.
    pub days: f64,
    /// Share of the standing huntable meat in reach (the bodies' organic matter, what a kill
    /// pools) the party may count on, 0..1. 0.25: a herd hunted out is no food supply, and the
    /// wildlife's own hunters take their share.
    pub prey_take: f64,
    /// Least share of the need that must come from prey, 0..1. 0.5: meat is the staple
    /// (FOOD-STAPLE), from hunting.
    pub prey_share: f64,
    /// Least share of the need that must come from fruit, 0..1. 0.05: fruit is the side food
    /// (the 10-21 food budget: all of a grown wide world's fruit feeds about 0.6 colonist), but
    /// a world with no fruit setting near the site is not yet the live world they find.
    pub fruit_share: f64,
    /// Least share of all huntable bodies in the world that must have been born here,
    /// 0..1. An empty herd has share 0; 0 disables this gate. Interim 0.5 (Wrysk, 2026-10-25).
    pub born_share: f64,
    /// Spacing of the candidate landing sites the check weighs, metres (a square grid over
    /// the world's dry land; the best one is where a summon lands). 4: a cost and resolution
    /// value, not an ecological one.
    pub site_step_m: f64,
    /// SUMMON-2: **no landing near a pack**: a candidate site within this horizontal distance,
    /// metres, of a pack's den or of any pack member (the Veilhound, the one lineage with a
    /// pack table today) is not a landing site. 10: the Veilhound's `pack.territory_radius_m`
    /// (a pack's heuristic never paths within that of another pack's den), the pack table's
    /// own measure of the ground a den holds.
    pub pack_clear_m: f64,
    /// SUMMON-2: **what a colonist can hunt**: the least body (structure, organic units) a
    /// huntable prey has, as a share of the colonist's adult body (`core.body_max`); flying
    /// lineages never count. 0.1: a body a tenth of a colonist's (a ~1 m humanoid) or more —
    /// the grazers and the tall browser; the shredders, gnawers, snails, seedporters and a
    /// young lanternjaw are snacks, not a staple.
    pub prey_min_body_share: f64,
}

impl Default for ReadyKnobs {
    fn default() -> ReadyKnobs {
        // ECO-C4a: 5.0 world days (60 real min on a 12-min day; working default for the
        // colony thread to tune).
        ReadyKnobs { reach_m: 30.0, days: 5.0, prey_take: 0.25, prey_share: 0.5, fruit_share: 0.05, born_share: 0.5, site_step_m: 4.0, pack_clear_m: 10.0, prey_min_body_share: 0.1 }
    }
}

/// One item's worth of stock, per item kind ([`SettlementConfig::units`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ItemUnits {
    /// Organic units in one fruit portion.
    pub fruit: f64,
    /// Organic units in one log.
    pub wood: f64,
    /// Cells in one stone.
    pub stone: f64,
    /// Organic units in one meat portion.
    pub meat: f64,
    /// Organic units in one meal.
    pub meal: f64,
    /// Cells in one load of spoil.
    pub spoil: f64,
    /// Cubic metres in one water load.
    pub water: f64,
}

impl Default for ItemUnits {
    fn default() -> ItemUnits {
        ItemUnits { fruit: 0.02, wood: 0.84, stone: 8.0, meat: 0.05, meal: 0.05, spoil: 8.0, water: 0.01 }
    }
}

impl Default for SettlementConfig {
    fn default() -> SettlementConfig {
        SettlementConfig {
            edit_period_s: 1.0,
            // An 8x8x2 dig (128 cells) is the readout's measured shape; 4 chunks bounds how
            // spread one batch can be (plan §1, §2.1.4).
            flush_max_cells: 128,
            flush_max_chunks: 4,
            occupied_retry_s: 10.0,
            route_fields_max: 64,
            work_search_steps: 320,
            blocked_after_s: 30.0,
            yield_hold_s: 60.0,
            reach_m: 0.5,
            pursue_steps: 8,
            // ECO-C1 (1 org = 1 kg dry): 500 × 0.42 = 210 kg dry (~100 vaulttrees of wood,
            // ~100 colonist-days of meat).
            store_organic: 210.0,
            store_cells: 320.0,
            trip_margin: 2.0,
            // A walker covers several steps a second; twenty seconds without four is a loop.
            travel_progress_s: 20.0,
            travel_progress_steps: 4,
            travel_shun_s: 120.0,
            units: ItemUnits::default(),
            gather: GatherKnobs::default(),
            sleep: SleepKnobs::default(),
            dig: DigBuildConfig::default(),
            wood_meat: WoodMeatConfig::default(),
            orders: OrderKnobs::default(),
            landing: LandingKnobs::default(),
            stations: StationKnobs::default(),
            beacons: BeaconKnobs::default(),
            plan: PlanKnobs::default(),
            pile: PileKnobs::default(),
            latrine: LatrineKnobs::default(),
            cistern: CisternKnobs::default(),
            thirst: ThirstKnobs::default(),
            goals: GoalKnobs::default(),
        }
    }
}

impl SettlementConfig {
    /// [`SettlementConfig::edit_period_s`] in ticks at `tick_hz`, at least one.
    pub fn edit_period_ticks(&self, tick_hz: u32) -> u64 {
        ((self.edit_period_s * f64::from(tick_hz)).round().max(1.0)) as u64
    }

    /// A seconds knob in ticks at `tick_hz` (rounded, not below zero).
    pub fn ticks(s: f64, tick_hz: u32) -> u64 {
        (s * f64::from(tick_hz)).round().max(0.0) as u64
    }

    /// **One carried load** (FOOD-STAPLE-2): the organic units a carrier of `body` organic units
    /// takes in its hands, `gather.carry_body_fraction` of its body. Every load a colonist picks,
    /// gathers or cuts off a carcass is this size; the gates that need room for one load read it.
    pub fn carry_load(&self, body: f64) -> f64 {
        (self.gather.carry_body_fraction * body).max(0.0)
    }
}

/// **The gather job's numbers** (J-GATHER, colony P1 §3 wave 2: fruit from designated stands and
/// vine faces, and dead wood). FOOD-STAPLE: every one physiological, none in display units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GatherKnobs {
    /// Work seconds per organic unit of fruit picked, off a stand or a vine face. 20: the old
    /// pace (10 s a 0.5-unit portion), so a picker is no faster or slower than before.
    pub fruit_s_per_org: f64,
    /// Work seconds per organic unit of dead wood gathered off the ground. 10: the old pace
    /// (20 s a 2-unit log).
    pub wood_s_per_org: f64,
    /// A carrier's load (gather, and a butcher's cut: [`SettlementConfig::carry_load`]), organic
    /// units, as a share of its own body's organic units. 0.2: a
    /// person carries about a fifth of their mass all day (a 13 kg colonist's 2.6 kg; 58.5 of
    /// its 292.5).
    pub carry_body_fraction: f64,
    /// What a unit of dead wood is worth on the trip's scale, per organic unit, where food counts
    /// at its eater's yield (`yield_by_food`). 1: its whole organic matter (no gut takes a share;
    /// the colony burns or builds with all of it).
    pub wood_yield: f64,
}

impl Default for GatherKnobs {
    fn default() -> GatherKnobs {
        GatherKnobs { fruit_s_per_org: 500.0, wood_s_per_org: 25.0, carry_body_fraction: 0.2, wood_yield: 1.0 }
    }
}

/// **When a colonist goes to a shelter to sleep** (J-GATHER, colony P1 §2.5.4: the colony adds
/// "in the shelter"; the body's own rhythm still decides when it sleeps). Interim.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SleepKnobs {
    /// An idle colonist with a shelter heads there while its lineage's waking chance
    /// (`fauna.founders.colonist.rhythm`, at the hour) is below this, and stays until it is not.
    /// Fraction; 0 never.
    pub go_below: f64,
}

impl Default for SleepKnobs {
    fn default() -> SleepKnobs {
        SleepKnobs { go_below: 0.6 }
    }
}

/// **Orders are offers** (ORDERS-SIM-A; Wrysk, 2026-10-22: "agree with 6 completely", "lets start
/// with A", `design/colony-orders-brainstorm-2026-10-22.md` "Combined model"). Every designation
/// carries a few **priority dots**, normal by default; a colonist weighs an offer against its
/// danger, hunger and tiredness, and more dots raise what it accepts. A drone lays each new
/// order: it opens when the drone arrives. Interim engineering values, Wrysk's to tune.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OrderKnobs {
    /// How many dot levels an offer has: dots run 1..=levels.
    pub levels: u8,
    /// The dots a new order gets unless the player sets them ("normal"), within 1..=levels.
    pub normal: u8,
    /// What one dot above normal adds to each allowance below (one below takes it off), in the
    /// burdens' 0..1 scale.
    pub allow_per_dot: f64,
    /// The danger a colonist accepts at normal dots, 0..1: its fear reading (alert ½, fleeing 1)
    /// or the nearness of a threat it senses to the work (1 on it, 0 at `danger_radius_m`). ½:
    /// an alert body still takes normal work; one that knows a threat within half the radius of
    /// the work does not. The bold accept more, the shy less (their lineage's temperament
    /// amplitude on `bold`).
    pub danger_allow: f64,
    /// The hunger a colonist accepts at normal dots, 0..1 (its gut and reserve's reading, at
    /// least ½ with its eating latch on). ¾: only a body whose reserve has run well down turns
    /// a normal order away.
    pub hunger_allow: f64,
    /// The tiredness a colonist accepts at normal dots, 0..1 (1 while its lineage's rhythm says
    /// its hour to rest is near, the sleep job's own test). 1: a normal order is taken at any
    /// hour, as before offers; below normal a tired colonist declines.
    pub tired_allow: f64,
    /// How near the work a threat the colonist senses counts as danger, metres (0: threats near
    /// the work never count). 16: the colonist's day sight, the scavenge radius.
    pub danger_radius_m: f64,
    /// **FLEE-SITE**: how long a colonist remembers a place it fled from, seconds (0: no
    /// memory). Its danger there is the nearness to the work of the point it fled (1 on it, 0
    /// at `danger_radius_m`, as a threat it senses) times the memory's freshness, which fades
    /// from 1 when the flight ends to 0 after this long. 300 (5 sim-minutes): in the 2026-10-22
    /// live capture the pack held its butcher sites for the whole 9 minutes and the same site
    /// was fled again 29–111 s later; at normal dots (`danger_allow` ½) the place itself stays
    /// refused for the first half of the memory (150 s), longer than those returns, and the
    /// memory is gone within the capture's span, so a site the pack leaves is worked again.
    pub fled_memory_s: f64,
    /// A drone's straight-line speed from the colony's first store to a new order, m/s; the
    /// order opens when it arrives (0 or below: no flight time, orders open at once).
    pub drone_speed_mps: f64,
}

impl Default for OrderKnobs {
    fn default() -> OrderKnobs {
        OrderKnobs { levels: 5, normal: 3, allow_per_dot: 0.25, danger_allow: 0.5, hunger_allow: 0.75, tired_allow: 1.0, danger_radius_m: 16.0, fled_memory_s: 300.0, drone_speed_mps: 5.0 }
    }
}

impl OrderKnobs {
    /// `dots` held to 1..=levels.
    pub fn dots(&self, dots: u8) -> u8 {
        dots.clamp(1, self.levels.max(1))
    }

    /// The normal dots, held to 1..=levels.
    pub fn normal_dots(&self) -> u8 {
        self.dots(self.normal)
    }

    /// An allowance of `base` at normal dots, at `dots`: `base + allow_per_dot × (dots − normal)`.
    pub fn allowance(&self, base: f64, dots: u8) -> f64 {
        base + self.allow_per_dot * (f64::from(self.dots(dots)) - f64::from(self.normal_dots()))
    }
}
