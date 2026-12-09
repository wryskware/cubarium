//! Save/load the way [`cubarium_voxel::snapshot`] does it: the animal layer's **state** behind a
//! schema tag, its **config** beside it as a named-field document ([`cubarium_voxel::savedoc`]).
//!
//! **SAVE-FORMAT (schema 98, 2026-10-22)**: the state is written by field name
//! ([`cubarium_voxel::statecodec`]: MessagePack, structs as maps, enum variants by name, the
//! per-founder / per-food / per-cause arrays as maps by the key's name). A routine change to a
//! saved struct is not a new version: a field added loads older saves at its
//! `#[serde(default)]`, a field removed is ignored, a field renamed reads through
//! `#[serde(alias)]`, a new variant or a new founder breaks nothing. **Bump [`SCHEMA`] only when
//! what a saved field means changes** (or a change those rules cannot read: a field retyped).
//! Before 0.1 a bump that does not convert says so in its commit (`no conversion: fauna schema
//! N refuses N-1 saves`); from 0.1 a converter from the previous schema is required. Saves from
//! before this codec (positional postcard, schemas up to 97) are refused by name, not migrated.
//!
//! A config knob added or dropped since the save is not a new version either: the missing knob
//! takes its default, the unknown one is dropped with a note. A saved animal layer whose
//! [`crate::FaunaConfig`] no animal can live under is refused, for the reason
//! [`crate::Fauna::new`] panics on one: it is not a runtime condition.

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::{Fauna, FaunaCore, FaunaConfig};

/// The animal layer's state format.
///
/// **What needs a bump** (SAVE-FORMAT, Wrysk 2026-10-22; module note): a change to what a
/// saved field *means*, or a change the named codec cannot read (a field retyped, a field added
/// without a default). **What does not:** a field added with `#[serde(default)]`, removed, or
/// renamed with `#[serde(alias)]`; a new enum variant; a new founder, food or departure cause
/// (the per-key arrays are maps by name); any config knob. Before 0.1 a bump without a
/// converter is flagged "no conversion" in its commit; from 0.1 a converter is required.
///
/// Up to 97 the state was positional postcard and every layout change was a bump (from 72 the
/// config was already a named document beside it). Before 72 every knob was a bump too:
// 28: F1 (tests-first stubs) — `Pose::y_m`, `Mobility::{mode, perch}`, `Animal::last_bloom`,
// `FounderPhysiology::flight`, the bellwing lineage and the nectar food class.
// 29: F1 — `Perch::anchor`, `Mobility::falling`, `FounderState::lift`, `Flight::lift_speed_fraction`,
// the flight ledger lines and the bellwing's own physiology.
// 30: F3 (tests-first stubs) — the seedporter lineage, the fruit food class,
// `FounderPhysiology::{glider, gut_seeds}`.
// 31: F3 — the seedporter climbs, glides and carries gut seeds (`Animal::gut_seeds`,
// `Glider::roost_search_m`, the glider ledger lines).
// 32: R3 (tests-first stubs) — the chorister lineage, `FounderPhysiology::pack`,
// `Founding::Pack`, `Animal::pack`, `Fauna::packs`, the provisioning ledger lines.
// 33: R3 — the chorister lives: its physiology, the pack tactic's state on
// `PackRecord`, `Animal::{homing_ticks, yielding}`, `Escrow::young`, the pack and yield
// ledger lines, `PredationConfig::{carcass_yield_radius_m, threat_clear_m}`.
// 34: merge with main's crag fixes — `LifeConfig::wall_friction`,
// `FoundingConfig::clearance_margin_m` in the saved config.
// 35: roster mechanics — `LifeConfig::shallows_search_m`, `Glider::fruit_search_m` in
//     the saved config.
// 36: the minimal gut — `Animal::{stomach, eating, emergency, bout}`, the gut ledger
//     lines, `FounderPhysiology::{gut, emergency_clear_hunger}`, `Hunter` without its
//     satiated rest, `Rest` without `Satiated`, `FaunaConfig::parasite_take_body_per_day`,
//     `LifeConfig::ecological_day_s`; per-day upkeep and the new lifespans.
// 37: springturf spread — `FounderPhysiology::burr_coat`.
// 38: scenario maps — `FoundingConfig::reference_land_m2` in the saved config.
// 39: the detritus web — `Activity::DarkActive`, `Reproduction::{clutch_max,
//     nest_radius_m, nest_crowd_max, nest_retry_s}`, `ReproductionState::{native,
//     retry_ticks}`, `FaunaConfig::lineage_body_ceiling`, `TeacherConfig::{
//     forage_stay_forward, forage_turn_back_samples}`, the readout ledger lines.
// 40: the capgnawer package — `EggSite::Fungus`, `Reproduction::{clutch_hold_max_s,
//     egg_fungus_radius_m}`, `ReproductionState::clutch_wait_ticks`,
//     `CueConfig::fungal_half_life_s`.
// 41: generation time (D1b) — `Gut::mass_exponent`, `Reproduction::brood_share`,
//     `ReproductionState::brood`.
// 42: the lanternjaw's patrol (D2) — `FaunaConfig::hunt`, `Animal::hunt`, the patrol's
//     ledger lines, the lanternjaw's clutch from surplus and smaller reserve cap.
// 43: the lanternjaw's switching (D2b) — `HuntConfig::{share_switching, switch_exponent,
//     attack_prior_s, strike_chosen_only}`, the declined-contact and unchosen-strike ledger
//     lines.
// 44: HUNTER-MEAL — `HuntConfig::{meal_first, carcass_scan_m, reachable_only,
//     route_refresh_s, success_memory_s, success_boost}`, `HuntMemory::productive`, the meal
//     and route ledger lines.
// 45: VEILHOUND-SEARCH — `FounderPhysiology::senses` (`SenseTable`), `PackRecord::drawn`,
//     the senses' ledger lines.
// 46: SENSES-CORE — `SenseTable`'s new fields (night and still sight, hearing's floor,
//     tremor, smell, live, scent channel), `FaunaConfig::{perception, scent}`, the percept
//     records (`Fauna::percepts`), `PackRecord::drawn_scent`, `ChaseEnd::Lost`, the funnel
//     and the perception ledger lines; `pack_*_by_sense` widened to four modalities.
// 47: S2 GROUND RESPONSES — `Percept::vigil` (`Vigil`), `Track::heading`, `SenseTable::
//     {feeding_sight_fraction, kin_tracks}`, `FounderPhysiology::vigilance`, `Pack::{stalk_margin,
//     commit_m, stalk_freeze}`, `PredationConfig::{awareness_sensed, awareness_unaware,
//     aware_within_s}`, `HuntConfig::patch_scent_weight`, the `vigil` ledger lines.
// 48: AMPHIBIOUS SNAIL — `FounderPhysiology::amphibious` (`Amphibious`: the water rule, the
//     drying clock, the thirst return, retraction and the roam reflex), `Mobility::{dryness,
//     ashore, retract_ticks, thirsty}`, `Departure::Desiccation`, `Fauna::last_rain_tick`,
//     the ledger's `amphibious_ticks`, `retracts` and `ashore_assimilated`.
// 49: HUNKER — `FounderPhysiology::hunker` (`Hunker`), `Animal::hunkered`, `Vigil::{flee_id,
//     flee_tick, hunkered, hunker_close, pry, opened_until}`, the `vigil` ledger's hunker lines.
// 50: GAIT — `FounderPhysiology::sprint` (`Sprint`), `FounderState::{sprint_spent, winded}`,
//     `Glider::glide_speed_fraction` (replaces `glide_body_lengths_per_s`), the ledger's
//     `sprint_ticks_by_founder` and `winded_by_founder`; the Veilhound's and the seedporter's
//     cruise and motor defaults.
// 51: PACK-TUNE — `Pack::{select_kin_m, select_kin_factor, select_kin_max,
//     select_aware_factor, select_wound_gain, select_airborne_factor, select_body_exp,
//     select_judge_m, select_min_prospect, break_off_below, shun_s}`, `PackRecord::shunned`,
//     `ChaseEnd::BrokeOff`, the ledger's `pack_break_offs` and `pack_declined`; the hunker's
//     `pry_per_member_s` default and the resistance's growth with the body.
// Renamed light channel: `uv` (now `nir`), `uv_innate` (now `nir_innate`),
// `lure_uv` (now `lure_nir`); the UV signal is now called near-IR. Layout unchanged.
// 52: S3 LIGHT AND FLIGHT with S3b WHICH LIGHT PAYS — `SenseTable::{light_m, light_min, uv,
//     loom_m}` (the bellwing's and the capgnawer's tables live), `ScentChannel::Nectar` and
//     `ScentConfig::nectar_per_s`, `FaunaConfig::light` (with `learn, uv_innate, cyan_innate,
//     learn_rate, forget_s, expect_min, loom_tau_s`), the percept record's light reading,
//     failed-visit marks and visit, `Percept::{expect, expect_tick, last_sip}`, the lanternjaw
//     `DarkActive`, the light ledger lines (`light_budget`, `stalled_visits`, `sipped_visits`,
//     `naive_kills`).
// 53: CHURN — `Pack::{chase_progress_m, switch_margin}`, `PackRecord::{chase_progress_tick,
//     chase_best_m, chase_work}`, `ChaseEnd::Switched`, the ledger's `pack_switches`; a
//     chase's give-up reads time without progress, not a chase clock. CHURN2 (same 53, the
//     branch unmerged): `Pack::switch_stall_s`; a switch only after that long stalled.
//     STRIKE (same 53, the branch unmerged): `Pack::{close_in_m, stand_off_reach_fraction}`,
//     the ledger's `pack_close_in_samples, pack_step_offs, pack_pivots, pack_out_of_reach`.
// 54: LIFE-HISTORY — `Reproduction::{litters_per_year, breeding_phase, breeding_window,
//     gestation_upkeep_factor}`, `Pack::{breed_reserve_fraction, litter_by_condition}`,
//     `ReproductionState::season` and `PackRecord::season` (`Season`), the ledger's
//     `pups_independent` and `season_waits`; the Veilhound's season, gestation and rearing.
// 55: STRIKE-2 — `Pack::herd_shun_m`; a member out of its target's jaw band steps to a level
//     that meets it, and a pack that drops an armoured target leaves its armoured herd-mates.
// 56: PIT and PIT-2 — `Pack::{pit_search_m, route_swing_voxels, whelp_at_den}`; a pup or a
//     Veilhound going home follows the route, a body off its graph walks back on, dens on
//     founding faces, route walks land on the route at a bend.
// 57: BELLWING — `LightConfig::{lure_uv, lure_scent}` (the lure mimics a flower: UV and the
//     nectar scent); the bellwing's r-strategist reproduction defaults.
// 58: EDGE and EDGE-2 — `TeacherConfig::{press_replan_s, press_shun_s, route_refresh_s,
//     route_detour, way_on_m}`; reflex walks take reachable stands by the route, a pressed walk
//     re-plans, a flight turns along the strip's end, a body caught in solid steps out.
// 59: FINDINGS-FIX-2 — `Strike::lure` (a lure kill is booked by the lure draw at the lunge).
// 60: DROP — `FounderPhysiology::drop` (`DropRule`), `Departure::Fell`, the ledger's
//     `drops_by_founder`, `drop_m_by_founder` and `drop_wound_by_founder`; a trapped body jumps
//     down past its step at a wound.
// 61: SNAIL-LAND — `EggSite::Shore`, `Amphibious::{egg_water_max_m, egg_climb_max_m,
//     egg_moisture_min, egg_drown_s, egg_dry_moisture, egg_dry_s}`, `Clutch::{wet_ticks,
//     dry_ticks}`, the ledger's `eggs_drowned_by_founder` and `eggs_dried_by_founder`.
//     SNAIL-LAND-2 (same 61) — `Amphibious::{egg_search_m, graze_give_up, graze_worth, graze_search_m}`.
// 62: FEAR and FEAR-2 — `Vigilance::{watch_calm, calm_margin_m, calm_facing_deg, lost_calm_s}`,
//     `Vigil::{calm_walk, refuge}`, `Track::posture`; prey watch a sleeping or still Veilhound
//     facing away, a flight ends in a perch or once its hunter is lost.
// 63: HERD — Hunker run/catch/shelter config; VigilLedger runs_to_hunker and exact
//     grazer kill classes. Shelter is derived from live geometry, not a saved flag.
// 64: PUP — `Pack::{regurgitate_reserve_fraction, provision_scramble, pup_starves_on_empty}`;
//     `FaunaLedger::{pup_swallowed_organic, pup_regurgitated_surplus, pup_regurgitated_lean,
//     pup_upkeep_organic, pups_starved, pups_lost_other, provision_withheld_ticks}`.
// 65: GLOWCAP — living mycelium intake by founder, included in CapTissue.
// 66: MIMIC and MIMIC-2 — FounderPhysiology daytime lure/flower ambush, opportunistic
//     catch and bounded, density-led catch foray config.
// 67: CATCH-SWITCH — `FounderPhysiology::opportunist`: the hunter table exists only while
//     `catch_bellwings` is on.
// 68: ROOSTS-RAIN — `Glider::{roost_budget_m, roost_reserve_share, roost_ledge_min_m}`,
//     `Flight::{rain_ground_m_per_s, rain_ground_hysteresis_m_per_s}`,
//     `Mobility::rain_grounded`; a vine climb that tops out perches on the ledge top.
// 69: FORAGE-LEAVE — `TeacherConfig::{give_up_fraction, give_up_min_s, give_up_window_s,
//     give_up_shun_s, give_up_zone_bl, give_up_leave_s}`; a heuristic forager leaves a patch whose bites
//     cannot end a meal.
// 70: HUNGRY-SEARCH — `TeacherConfig::{search_patience_s, search_leg_bl, search_cell_bl,
//     search_memory_half_life_s}`; a hungry heuristic forager with nothing in sense ranges
//     on legs away from ground it has covered.
// 71: LEADS-PAY — `TeacherConfig::lead_give_up_bl`; a heuristic body's lead (food in view, a
//     scent, a still light) that never brings a taste is given up.
// 72: SAVE-EXTENSIBLE — the config moved out of the positional state into a named-field
//     document beside it.
// 73: RHYTHMS-CADENCE — `Animal::rest_ticks` (a leaning's rest bout), `Activity::Leaning`,
//     `FounderPhysiology::{rhythm, cadence}` (`Rhythm`, `Cadence`), `SenseTable::{still_gain,
//     still_settle_s}`, `Vigilance::sleep_hearing`, and the ledger's `alive_day_ticks`,
//     `awake_day_ticks`, `rest_bouts`, `alarm_wakes`, `paced_ticks`, `paused_ticks` by founder.
// 74: VINE-C — `Clutch::face` (a clutch in the vines: a state layout change). The new
//     `EggSite::Vine` and `Flight::nest_search_m` are config, not bumps.
// 75: SEEDPORTER-POLLEN — `FaunaLedger::contact_visits_by_founder` (a state layout change);
//     `Animal::last_bloom` now also holds the vine flower a contact pollinator last brushed.
//     The `FounderPhysiology::pollen_by_contact` switch is config, not a bump.
// 76: V3-PLACES — saved per-body last-used home-place memory (state layout change).
//     Sensed cache is skipped; PerceptionConfig::place_memory_fade_s is named config.
// 77: HUNT-ESCAPE — the ledger's `flushes_by_founder`, `flush_escapes_by_founder`,
//     `counters_by_founder` and `counter_wound_by_founder` (a state layout change). The
//     `Flight::flush_*` knobs and the lanternjaw's `counter` are config, not bumps; the
//     flushes in progress are session state.
// 78: FUEL — `Animal::{fuel, fuel_energy}` (a state layout change). The relative
//     `SpeciesConfig::fuel_cap` is named config, not itself a schema bump.
// 79: SP-NURSE — `Animal::mother` and the ledger's `nursed_given_by_founder` and
//     `nursed_received_by_founder` (a state layout change). `FounderPhysiology::nursing`
//     (`Nursing`) is config, not a bump.
// 80: SP-GROOM — saved continuous contacts, grooming counters, and a departure cause.
//     The per-founder grooming table is named config, not itself a schema bump.
// 81: CONTRACTS (behaviour-AI §11) — `Animal::{intent, kick}` (the intent record: proposal,
//     held intent, subject, hold start, executed actions, override; the kick's phase),
//     `Fauna::heard` (call records), `Track::lame`, and the envelope's brains' memories
//     (`Controller::memory`). The intent, kick and call tables are named config.
// 82: CALLS-REST (behaviour-AI §2.1, §3.4) — `Animal::doze` (light rest and deep bouts),
//     `Vigil::{wound_seen, heard_from}`, `CallRecord::heading`, the vigil ledger's `calls` and
//     `call_reactions`, the ledger's light, deep and deep-bout counters. The rest and call
//     tables are named config.
// 83: VH-TACTICS (behaviour-AI §4, §11.4-§11.6) — `Fauna::hounds` (each Veilhound's tactical
//     memory, `Hound`) and the ledger's `hound_tests`, `hound_test_commits`, `hound_give_ups`,
//     `hound_substitutions` and `lunges_blocked` (a state layout change). `Pack::tactics`
//     (`Tactics`) and `Hunter::lunge_blocks` are named config, not bumps.
// 84: LS-DEFEND (behaviour-AI §3, §11.4-§11.6) — `Animal::stance`, `Track::stance`,
//     `Vigil::{defend_held, defend_since}` (the defence layer's own hold) and the ledger's
//     `defence_samples`, `kicks_landed_by_founder` and `kick_backs` (a state layout change).
//     `FounderPhysiology::defence` (`Defence`) and the loftstrider's kick table are named
//     config, not bumps.
// 85: BRAIN-REST — `Fauna::rest_asks` (a brain's rest ask, now saved) and
//     `Fauna::brain_bouts` (the end tick of a granted brain rest bout). `rest.brain_bout_s`
//     is named config, not a bump.
// 86: NUTS — `Fauna::tree_checks` (each glider's tree-check memory, `TreeChecks`) and the
//     ledger's `fruit_eaten_by_plant` (a state layout change). `Glider::{check_search_m,
//     check_memory_s}` are named config, not bumps.
// 87: LARVA — `Fauna::larvae` (the larva field: hosts, cohorts), `FaunaLedger::larva` (its
//     books) and `Food::Larva` (every per-food array gains an entry: a state layout change).
//     `FounderPhysiology::{larva, larva_bite_half_stock, larva_sight_m}` are named config.
//     ECO-INT (same bump): the tree-check memory keys its hosts by `LarvaHost` (a stand or a
//     vine), not a stand id.
// 88: LARVA-FIX — `LarvaField::pool` (each lineage's pool of ready larvae), `Cohort::unfed_s`
//     (the starvation clock) and the ledger loses `died_remainder` (a state layout change).
//     `Larva::starve_s` is named config.
// 89: N-POOL — `Animal::n_pool` (the absorbed-nitrogen pool, a state layout change).
//     `FounderPhysiology::protein_digestibility` and `SpeciesConfig::{n_pool_half_life_s,
//     n_pool_cap}` are named config.
// 90: TEMPERAMENT — `Animal::temperament` (each body's three dials) and `Clutch::temperament`
//     (the layer's dials for its hatchlings): a state layout change.
//     `FounderPhysiology::temperament` is named config.
// 90: COLONY C1 — `Founder::Colony` (every per-founder array gains an entry), `Animal::anchor`
//     (the colony's anchor), `BodyActions::{focus, defend, release}`, `FaunaLedger::colony`
//     and `LarvaLedger::{eaten_colony, eaten_colony_out}` (state layout changes). Old worlds
//     are refused: always fresh. `FaunaConfig::colony` is named config.
// 91: COLONY C2/C3 — `Animal::colony` (a colony's brood stages and swarm pool, a state
//     layout change). `ColonyTable::found_per_host` and `Founding::PerHost` are named config.
// 92: COLONY C4/C5/C6 — `ColonyStores` gains the executed focus/defend, the bites at the
//     crown and the observation's memory; `ColonyLedger` gains `defend_out`, the kill counts
//     and `held_samples`; `FaunaLedger::foliage_bites_by_founder_plant` (state layout changes).
// 93: COLONY after TEMPERAMENT — colony (90–92) merged onto temperament's 90; both layouts.
// 91: BW-INHERIT — `larva::Cohort::mother` and `larva::ReadyPool::mother` (each cohort's and
//     pool's one mother, so bellwing young inherit): a state layout change.
// 92: GC-PERCH — `PerchAnchor::Field` (a perch on a ground-cover field cell's layer, keyed by
//     cell site and species): a saved perch may hold a variant older builds cannot read.
// 94: COLONY after BW-INHERIT and GC-PERCH — both layouts, including colony state.
// (no bump) ECS-S9: an optional trailer after the envelope, the save extensions' bytes by name
//     (`crate::ext`); written only when an extension holds state, so other saves are unchanged.
// 95: ECS-S7a SIDE-COMPONENTS-1 — the bodies are saved as one record each, in id order: the
//     `Animal` and its saved side state ([`crate::side::SavedSides`]: percept record, rest ask,
//     tree checks), instead of the roster plus the id-keyed `percepts`, `rest_asks` and
//     `tree_checks` maps (a state layout change). Old worlds are refused: always fresh.
// 96: ECS-S7b SIDE-COMPONENTS-2 — the remaining per-body maps join the bodies' records: home
//     place memory, brain rest bout, call records, Veilhound tactical memory and grooming
//     contact are saved in each body's `SavedSides` instead of as id-keyed maps on the layer
//     (a state layout change). Schema-95 worlds are refused: always fresh.
// 97: COLONIST-BODY — `Founder::Colonist` (every per-founder array, the ledger's and the
//     departures', gains an entry: a state layout change). Schema-96 worlds are refused:
//     always fresh. `Reproduction::breeds` is named config.
// 98: SAVE-FORMAT — the state written by field name ([`cubarium_voxel::statecodec`]): the
//     envelope, the bodies and their side state, the brains' memories and the extension
//     trailer are named MessagePack, the per-key arrays maps by name. The positional saves
//     (97 and before) are refused by name: no conversion (Wrysk: "dont worry about migrating
//     any saves from before we make this change"). Colony P1 CONTRACT's
//     `FaunaLedger::swallowed_colony` (the colony's feeding inflow) is a `#[serde(default)]`
//     field under the same schema, not a bump (the colony line's own positional 98 is gone).
//     WALL-MATERIALS' `FounderState::sleep_cover` (a shelter's saving on its sleeper's upkeep)
//     is a `#[serde(default)]` field under 98 too, not a bump.
// 99: ECO-C1 — 1 organic unit = 1 kg dry across every lineage, colony worker, and food
//     interface stock. Schema-98 worlds carry incompatible pre-kg organic units and are
//     refused cleanly: no dual-version loader code (Wrysk, 2026-12-02).
// 100: ARRIVAL — arrival by capacity (Wrysk 2026-12-03): the layer carries the pending roster
//     ([`crate::arrival::Arrivals`]: each lineage pending or arrived, its arrival time, the last
//     check's supply and need, the production meter), and a fresh world founds no animal
//     lineage until it arrives. A schema-99 world has every lineage placed at founding and no
//     roster, so it is refused: no conversion, no dual-version code (no conversion: fauna
//     schema 100 refuses 99 saves).
// 101: BONDS stage 1 — bonds replace the stored Veilhound pack (the bond plan of 2026-12-04):
//     no `Animal::pack` and no pack records; each body carries its bond table and pedigree
//     (side kinds `bonds`, `kin`), its own den in its place memory, its last litter
//     (`ReproductionState::last_litter_tick`); a gestation names its sire (`Escrow::sire`); a
//     hound's own feast (`Hound::{feast, feast_eaten}`); a kill's first judgment
//     (`Remains::judged`); the layer holds the identified scent marks. A schema-100 world's
//     packs, breeders and pack dens have no reading here, so it is refused (no conversion:
//     fauna schema 101 refuses 100 saves).
// 102: BONDS-ODOUR — a Veilhound's pack is the odour it carries (Wrysk 2026-12-06): each hound
//     carries the side kind `odour` (at most three weighted keys), a scent mark carries its
//     pack's key where it named its marker, and a cell's ground reads own or foreign. A
//     schema-101 world's hounds carry no odour and its marks name bodies, so it is refused (no
//     conversion: fauna schema 102 refuses 101 saves).
// 103: BELLWING-LIFE — the bellwing's hummingbird life replaces its insect life (Wrysk
//     2026-12-03, 2026-12-07): each body carries its nesting state (`Animal::nesting`: a
//     female's held flower patch and its male seat, a male's seat, a nest with its eggs or
//     nestlings, a shun, its fledging) and the ledger the nesting books; the bellwing has no
//     larvae on hosts. A schema-102 world's bellwings breed as insects with larvae in the field,
//     so it is refused (no conversion: fauna schema 103 refuses 102 saves).
// 104: RS-SEAMS — the rimling and the skewgaze (plan /build/scratch/RIMLING-PLAN/plan.md): the
//     layer holds the rimling's soil egg bank (`FaunaCore::eggs`, rain episodes counted) and its
//     pods (`FaunaCore::pods`); a larva cohort and a body carry a pesticide dose; the ledger
//     books the rimling's catches; nesting claims are per lineage.
//     SAVE-103 (2026-12-08, Wrysk: their world "World 6 kept" loads on main): a schema-103
//     state reads as 104 unchanged. What 104 added is defaulted state (no egg bank, no pods,
//     a zero dose, no catches booked) and the claim maps are rebuilt after any load, so the
//     saved fields mean the same. The one gap is the arrival roster: a 103 world has no record
//     for the two new lineages, so the loader names them ([`crate::Fauna::added_since_save`])
//     and the sim puts them on the roster as a fresh founding of that world would
//     (`cubarium_voxel_sim::arrival::admit_added`).
pub const SCHEMA: u32 = 104;

/// Every fauna schema this build reads: [`SCHEMA`], and 103 as it stands (SAVE-103).
pub const READS: [u32; 2] = [103, SCHEMA];

/// Whether this build reads an animal layer saved under `schema` (a save list's check, beside
/// the loader's own).
pub fn reads(schema: u32) -> bool {
    READS.contains(&schema)
}

/// The lineages a schema-103 world has no roster record for (SAVE-103).
const ADDED_IN_104: [crate::Founder; 2] = [crate::Founder::Rimling, crate::Founder::Skewgaze];

#[derive(Serialize)]
struct EnvelopeOut<'a> {
    /// First, so [`cubarium_voxel::statecodec::head`] reads it without the rest.
    schema: u32,
    #[serde(with = "cubarium_voxel::statecodec::bytes")]
    config: Vec<u8>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    explicit_retired: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    retain_dust: bool,
    /// SAVE-LAW: the layer was past its startup ([`FaunaCore::startup`]) and held no walking
    /// route state: a load leaves its routes to be built when first asked, not prepared.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    empty_routes: bool,
    fauna: &'a FaunaCore,
    #[serde(skip_serializing_if = "Option::is_none")]
    routes: Option<Box<crate::encounter::route_history::RouteHistory>>,
    /// SAVE-LAW: the vine nesters' open air and the tick it was built (`FaunaCore::open_air`),
    /// past the layer's startup.
    #[serde(skip_serializing_if = "Option::is_none")]
    open_air: Option<&'a (u64, std::sync::Arc<crate::flight::OpenAir>)>,
    /// ECS-S7a: each body's record, in id order: its `Animal` and its saved side state.
    bodies: Vec<(&'a crate::Animal, crate::side::SavedSides)>,
    /// CONTRACTS: each brain's memory that has one (§11.3), restored before its next sample.
    brains: Vec<(u64, crate::BrainMemory)>,
}

#[derive(Deserialize)]
struct EnvelopeIn {
    #[serde(rename = "schema")]
    _schema: u32,
    #[serde(with = "cubarium_voxel::statecodec::bytes")]
    config: Vec<u8>,
    #[serde(default)]
    explicit_retired: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    retain_dust: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    empty_routes: bool,
    fauna: FaunaCore,
    #[serde(default)]
    routes: Option<Box<crate::encounter::route_history::RouteHistory>>,
    #[serde(default)]
    open_air: Option<(u64, std::sync::Arc<crate::flight::OpenAir>)>,
    bodies: Vec<(crate::Animal, crate::side::SavedSides)>,
    brains: Vec<(u64, crate::BrainMemory)>,
}

/// Knobs renamed since saves began carrying named configs, `(old, new)`
/// ([`cubarium_voxel::savedoc::from_doc_renamed`]). 2026-10-08: the flowers' and the lure's
/// light channel is near-IR, not UV (Wrysk: "its a red dwarf sun").
const RENAMED_KNOBS: &[(&str, &str)] = &[("uv", "nir"), ("lure_uv", "lure_nir"), ("uv_innate", "nir_innate")];

/// The config's lists with one entry per lineage, in [`crate::Founder::ALL`] order
/// ([`cubarium_voxel::savedoc::from_doc_grown`], SAVE-103): the founder table and each strike
/// table's prey columns. Lineages are added at the end of that order, so a list saved before
/// one existed is its first entries; the lineage added takes today's default.
const GROWN_LISTS: &[&str] = &["founders", "prey", "prey_weight", "prey_juveniles_only", "prey_ashore_only"];

/// **The whole layer's save** ([`Fauna::save`]): the core's envelope and the installed save
/// extensions' state ([`crate::ext`]). This is what a save writes; [`decode`] reads it back.
pub fn encode(fauna: &Fauna) -> Vec<u8> {
    encode_with_exts(fauna, &fauna.save_exts())
}

/// **The core's envelope alone** (ASTRA-FIX-1 R1): the bodies, ledger and the rest of
/// [`FaunaCore`], **without** the save extensions' state (a colonist's components, the colony's
/// resources), so it is not a save of a layer that has any. For comparing a layer's core
/// bytes in tests and tools; a save goes through [`encode`] / [`Fauna::save`]. Named apart so a
/// `&Fauna` cannot reach it by deref coercion where [`encode`] was meant.
pub fn encode_core_only(fauna: &(impl crate::live::AsSee + ?Sized)) -> Vec<u8> {
    let fauna = &fauna.see();
    assert!(fauna.anchored_aside.is_empty(), "cannot save fauna during an unfinished tick: anchored bodies are set aside");
    let startup = fauna.at_startup();
    cubarium_voxel::statecodec::encode(&EnvelopeOut {
        schema: SCHEMA,
        explicit_retired: cubarium_voxel::savedoc::explicit_retired(&*fauna.config, &FaunaConfig::default(), crate::registry::registry()),
        config: cubarium_voxel::savedoc::to_doc(&*fauna.config),
        retain_dust: fauna.animals.iter().any(|a| [a.reserve, a.fuel, a.fuel_energy, a.mineral, a.n_pool, a.energy].iter().any(|&n| n < 0.0)),
        // SAVE-LAW: at its startup the layer's session caches are what preparation builds again
        // from this save, so they are left out, and a load prepares them as the start did.
        empty_routes: !startup && fauna.route_water.is_none() && fauna.saved_routes.is_none(),
        fauna: fauna.core(),
        routes: if startup { None } else { crate::encounter::route_history::RouteHistory::capture(fauna.core()) },
        open_air: if startup { None } else { fauna.open_air.as_ref() },
        bodies: fauna.animals.iter().map(|a| (a, fauna.side.saved_of(a.id))).collect(),
        brains: brains_of(fauna),
    })
}

/// **The minds a save writes** (LOAD-EQUAL), in id order: each controller's memory, and a
/// loaded body's memory that no controller has taken yet (that one wins: until it is taken the
/// body's controller, if any, has not read it, and a bare load or a clone has no controller to
/// hold it), so a layer loaded or cloned without its drivers saves the minds it was given.
/// A memory equal to a fresh controller's from this layer's factory for the body's lineage is
/// left out, as a default is: the loader's factory makes that controller again, so a layer
/// whose driver installed fresh controllers saves as one whose bodies had none yet.
fn brains_of(fauna: &crate::live::See<'_>) -> Vec<(u64, crate::BrainMemory)> {
    let pending = fauna.side.brain_memory();
    let mut brains: Vec<(u64, crate::BrainMemory)> =
        fauna.controllers.memories().into_iter().filter(|(id, _)| !pending.contains_key(id)).collect();
    brains.extend(pending.iter().map(|(id, m)| (*id, m.clone())));
    if brains.is_empty() {
        return brains;
    }
    brains.sort_unstable_by_key(|b| b.0);
    let founders: rustc_hash::FxHashMap<u64, crate::Founder> =
        fauna.animals.iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    let mut fresh: [Option<Option<crate::BrainMemory>>; crate::Founder::COUNT] = std::array::from_fn(|_| None);
    brains.retain(|(id, m)| {
        let Some(&f) = founders.get(id) else { return true };
        let fresh = fresh[f.index()].get_or_insert_with(|| fauna.factories.make(f).and_then(|c| c.memory()));
        fresh.as_ref() != Some(m)
    });
    brains
}

/// The extension trailer as written: each extension's name and its bytes (a binary entry).
type TrailerOut<'a> = Vec<(&'a str, &'a cubarium_voxel::statecodec::bytes::Bytes)>;
/// The extension trailer as read.
type TrailerIn = Vec<(String, cubarium_voxel::statecodec::bytes::ByteBuf)>;

/// The save extensions' trailer (`exts`, by name in order) as [`encode_with_exts`] appends it
/// after the envelope: for tests and tools that build a save around a hand-made extension.
pub fn trailer(exts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let t: TrailerOut = exts.iter().map(|(n, b)| (n.as_str(), cubarium_voxel::statecodec::bytes::Bytes::new(b))).collect();
    cubarium_voxel::statecodec::encode(&t)
}

/// What [`trailer`] wrote, read back: `None` when `bytes` is not one trailer.
pub fn read_trailer(bytes: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let t: TrailerIn = cubarium_voxel::statecodec::decode(bytes).ok()?;
    Some(t.into_iter().map(|(n, b)| (n, b.into_vec())).collect())
}

/// [`encode_core_only`], then the save extensions' bytes (`crate::ext`) as a trailer when there
/// are any.
pub(crate) fn encode_with_exts(fauna: &(impl crate::live::AsSee + ?Sized), exts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let fauna = &fauna.see();
    let mut out = encode_core_only(fauna);
    if !exts.is_empty() {
        out.extend(trailer(exts));
    }
    out
}

/// The save extensions in `rest`, the bytes after the envelope: one trailer and nothing after
/// it, each name once in order (ASTRA-FIX-1 R2: a save writes each extension once, by name in
/// order; two under one name would otherwise keep the last silently).
fn trailer_after(rest: &[u8]) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
    let (exts, tail): (TrailerIn, &[u8]) =
        cubarium_voxel::statecodec::decode_prefix(rest).context("the voxel fauna snapshot's extension trailer")?;
    if !tail.is_empty() {
        bail!("the voxel fauna snapshot has {} bytes after its extension trailer", tail.len());
    }
    let exts: Vec<(String, Vec<u8>)> = exts.into_iter().map(|(n, b)| (n, b.into_vec())).collect();
    if let Some(w) = exts.windows(2).find(|w| w[0].0 >= w[1].0) {
        bail!("the voxel fauna snapshot's extension trailer has {:?} twice or out of order", w[1].0);
    }
    Ok(exts)
}

/// **The save extensions of a saved animal layer read apart** (compressed or not), for a layer
/// whose envelope this build may not read (another schema): the envelope is skipped as one
/// MessagePack value of any shape, nothing in it interpreted, and the trailer after it read as
/// written. Empty when there is no trailer. Err for a positional or unrecognisable file, or a
/// trailer that does not read.
pub fn exts_apart(bytes: &[u8]) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
    use cubarium_voxel::statecodec::{Head, head};
    let decoded = cubarium_voxel::savefile::decompress(bytes)?;
    let bytes = decoded.as_ref();
    match head(bytes) {
        Some(Head::Named(_)) => {}
        Some(Head::Positional(tag)) => bail!("{}", cubarium_voxel::statecodec::positional_refusal("voxel fauna", tag)),
        None => bail!("not a voxel fauna snapshot"),
    }
    let (_, rest): (serde::de::IgnoredAny, &[u8]) =
        cubarium_voxel::statecodec::decode_prefix(bytes).context("the voxel fauna snapshot's envelope is not one value")?;
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    trailer_after(rest)
}

pub fn decode(bytes: &[u8]) -> anyhow::Result<Fauna> {
    decode_over(bytes, &FaunaConfig::default(), crate::registry::registry())
}

/// Load fauna and its colony config against a given set of current and retired defaults.
pub(crate) fn decode_over(
    bytes: &[u8],
    defaults: &FaunaConfig,
    registry: &cubarium_voxel::registry::Registry,
) -> anyhow::Result<Fauna> {
    use cubarium_voxel::statecodec::{Head, head};
    let decoded = cubarium_voxel::savefile::decompress(bytes)?;
    let bytes = decoded.as_ref();
    let mut moved_to = None;
    let mut fauna = match head(bytes) {
        Some(Head::Named(found)) if reads(found) => {
            let (env, rest): (EnvelopeIn, &[u8]) = cubarium_voxel::statecodec::decode_prefix(bytes).with_context(|| {
                format!(
                    "the voxel fauna state does not read as schema {found} (a damaged file, or a \
                     build that changed what the state holds without a default or a bump)"
                )
            })?;
            let (config, ignored) =
                cubarium_voxel::savedoc::from_doc_grown(&env.config, defaults, RENAMED_KNOBS, GROWN_LISTS)
                    .context("the voxel fauna snapshot's config")?;
            cubarium_voxel::savedoc::note_ignored("voxel fauna", &ignored);
            // SAVE-DEFAULTS: a knob at a retired default takes its current one, applied below
            // as a live change (`Fauna::replace_config`) once the layer stands as saved.
            let (current, moved) =
                cubarium_voxel::savedoc::take_snapshot_defaults(config.clone(), defaults, registry, &env.explicit_retired)
                    .context("the voxel fauna snapshot's config")?;
            cubarium_voxel::savedoc::note_moved("voxel fauna", &moved);
            if !moved.is_empty() {
                moved_to = Some(current);
            }
            let mut core = env.fauna;
            if found == 103 {
                core.added_since_save = ADDED_IN_104.to_vec();
            }
            core.config = std::sync::Arc::new(config);
            core.saved_routes = env.routes;
            core.open_air = env.open_air;
            // A save with no route fields was written at its startup (or by an older writer): the
            // loaded layer stands at its startup, and preparing it builds what the start built.
            core.startup = (core.saved_routes.is_none() && !env.empty_routes).then_some(core.tick);
            // ECS-S8b: the bodies and their side state into the roster before the layer is made
            // (its entities spawn from them); the stocks' float dust cleared first.
            let mut rows = Vec::with_capacity(env.bodies.len());
            let mut table = crate::side::SideTable::default();
            for (a, sides) in env.bodies {
                table.put_saved(a.id, sides);
                rows.push(a);
            }
            for (id, m) in env.brains {
                table.load_brain_memory(id, m);
            }
            if !env.retain_dust { clear_dust(&mut rows); }
            let mut fauna = Fauna::from_parts(core, crate::live::Roster::of(rows, table));
            if !rest.is_empty() {
                fauna.set_pending_exts(trailer_after(rest)?);
            }
            fauna
        }
        Some(Head::Named(100)) => bail!(
            "voxel fauna snapshot schema 100 is not {SCHEMA}: it stores the Veilhound packs as records \
             (a pack id on each body, one breeder and one den per pack), which bonds replaced in \
             schema 101; it has no conversion: start a fresh world"
        ),
        Some(Head::Named(found)) => bail!(
            "voxel fauna snapshot schema {found} is not {SCHEMA}: made by another version of \
             Cubarium whose animal state means something else; start a fresh world"
        ),
        Some(Head::Positional(tag)) => bail!("{}", cubarium_voxel::statecodec::positional_refusal("voxel fauna", tag)),
        None => bail!("not a voxel fauna snapshot"),
    };
    if let Err(e) = fauna.config().validate() {
        bail!("invalid voxel fauna snapshot — {e}");
    }
    if let Err(e) = validate(&fauna) {
        bail!("invalid voxel fauna snapshot — {e}");
    }
    if let Some(current) = moved_to {
        if let Err(e) = fauna.replace_config(current) {
            bail!("invalid voxel fauna snapshot at its new defaults — {e}");
        }
    }
    // LOAD-EQUAL: the hatchlings' quests are saved, their readout is not (it counts since the
    // load): the quests in flight at the load set out within it, so the readout's books still
    // balance (set out = hosted + gave up + grew + still seeking).
    fauna.hatch_quest_tally.set_out = fauna.hatch_seekers() as u64;
    Ok(fauna)
}

/// **Float dust**, per unit of an animal's body: a stock below zero by no more than this ×
/// its body is rounding left by arithmetic on stocks of very different sizes (RESERVE-DUST:
/// a rider's reserve 2.2e-11 below zero on a body of 0.14), not a state the sim meant, and
/// it loads as zero. Not an ecological number: 1e-9 of a body is millions of ulps of
/// the body's own size, so honest drift fits, and still far below any amount a rate or a
/// cost could produce, so a real negative stock (a bug's) is refused as before.
const DUST_PER_BODY: f64 = 1e-9;

/// [`DUST_PER_BODY`]: every animal's stock that is negative within its dust is set to zero
/// before [`validate`] reads it. Anything further below zero, or not finite, is left for
/// [`validate`] to refuse.
fn clear_dust(rows: &mut [crate::Animal]) {
    // A decoder's write, before the layer is made from the rows (ECS-S8b).
    for a in rows.iter_mut() {
        let dust = DUST_PER_BODY * if a.body.is_finite() { a.body.abs() } else { 0.0 };
        for stock in [
            &mut a.reserve,
            &mut a.fuel,
            &mut a.fuel_energy,
            &mut a.mineral,
            &mut a.n_pool,
            &mut a.energy,
        ] {
            if *stock < 0.0 && *stock >= -dust {
                *stock = 0.0;
            }
        }
    }
}

/// **Riders** (schema 22): every rider's host is present, is not of the rider's own
/// lineage, does not itself ride, and carries no more than `parasite_max_per_host`
/// riders — the conditions the hatching rule establishes and the drain and the carry
/// read.
fn riders(fauna: &Fauna) -> Result<(), String> {
    let animals = &fauna.view().animals;
    let most = fauna.config().parasite_max_per_host as usize;
    for a in animals.iter() {
        let Some(hold) = a.attached else { continue };
        let host = animals
            .binary_search_by_key(&hold.host, |h| h.id)
            .ok()
            .map(|j| &animals[j])
            .ok_or_else(|| {
                format!(
                    "animal #{} rides host #{}, which is not here",
                    a.id, hold.host
                )
            })?;
        if host.founder == a.founder {
            return Err(format!(
                "animal #{} rides host #{}, a body of its own lineage",
                a.id, host.id
            ));
        }
        if host.attached.is_some() {
            return Err(format!(
                "animal #{} rides host #{}, itself a rider",
                a.id, host.id
            ));
        }
        let on = animals.iter().filter(|r| r.attached == Some(hold)).count();
        if on > most {
            return Err(format!(
                "host #{} carries {on} riders, more than parasite_max_per_host {most}",
                host.id
            ));
        }
    }
    Ok(())
}

/// What a loaded layer has to satisfy beyond its schema tag and its config: the
/// **state**, and not only the configuration.
///
/// Three things, each of which an invariant of this layer depends on rather than a taste:
/// every stock is a finite nonnegative number, because a `NaN` body is a `NaN` in the
/// ledger within one step and a negative one is matter that does not exist; the ids are
/// **sorted and unique**, because every pass over `animals` is a binary search over that
/// order; and [`crate::FaunaLedger::births`] — the counter the next id comes from — is
/// **above every id present**, because an id is never reused and `Fauna::insert` treats a
/// collision as unreachable. A phase-one body also has to carry a finite [`crate::Pose`],
/// because the founder's movement and sensing read it and a `NaN` position is a `NaN` in
/// the world within a tick. And a founder's held actions are bounded actions with finite
/// feedback — the loader refuses anything that would drive a body outside the manifest's
/// caps or feed the observation a non-finite channel.
///
/// A [`crate::Clutch`] is held to the same three conditions as a body — finite
/// nonnegative currencies, at least one egg, and a laying tick that is not in the
/// layer's future — because it is a paid package the stored totals count and an
/// incubation counted from a future tick would never hatch.
///
/// Postcard bytes are not the only way in: a hand-built or hand-edited snapshot is exactly
/// what this is for, and a round trip of a live layer cannot fail it.
fn validate(fauna: &Fauna) -> Result<(), String> {
    let v = fauna.view();
    riders(fauna)?;
    let mut last: Option<u64> = None;
    for a in v.animals {
        for (field, value) in [
            ("body", a.body),
            ("reserve", a.reserve),
            ("fuel", a.fuel),
            ("fuel energy", a.fuel_energy),
            ("mineral", a.mineral),
            ("absorbed-N pool", a.n_pool),
            ("energy", a.energy),
        ] {
            let minimum = if field == "body" { 0.0 } else { -DUST_PER_BODY * a.body.abs() };
            if !value.is_finite() || value < minimum {
                return Err(format!(
                    "animal #{}'s {field} is {value}, not a finite nonnegative stock",
                    a.id
                ));
            }
        }
        // The minimal gut (repair 3, Astra's finding 9): every stomach pool's three
        // currencies are finite nonnegative stocks too.
        for (k, p) in a.stomach.pools.iter().enumerate() {
            for (field, value) in [("organic", p.organic), ("mineral", p.mineral), ("energy", p.energy)] {
                if !value.is_finite() || value < 0.0 {
                    return Err(format!(
                        "animal #{}'s stomach pool {k} {field} is {value}, not a finite nonnegative stock",
                        a.id
                    ));
                }
            }
        }
        if !a.pose.is_finite() {
            return Err(format!("animal #{}'s pose is not finite", a.id));
        }
        if let Some(f) = a.founder {
            let held = a.founder_state.held;
            // GAIT: a rush or a ground dash holds a forward up to its lineage's sprint.
            let fp = fauna.config().founder(f);
            let top = fp.sprint.effort(fp.cruise_body_lengths_per_s).max(1.0);
            for (field, value, most) in [("forward", held.forward, top), ("feed", held.feed, 1.0)] {
                if !value.is_finite() || !(0.0..=most).contains(&value) {
                    return Err(format!(
                        "animal #{}'s held {field} is {value}, not a bounded action",
                        a.id
                    ));
                }
            }
            if !held.turn.is_finite() || !(-1.0..=1.0).contains(&held.turn) {
                return Err(format!(
                    "animal #{}'s held turn is {}, not a bounded action",
                    a.id, held.turn
                ));
            }
            let fb = a.founder_state.feedback;
            for (field, value) in [
                ("intake", fb.intake),
                ("structural_loss", fb.structural_loss),
                ("attempted equivalent displacement", fb.attempted_equivalent),
                ("delivered equivalent displacement", fb.delivered_equivalent),
                ("delivered forward", fb.delivered_forward),
                ("motor respiration", fb.motor_respiration),
            ] {
                if !value.is_finite() || value < 0.0 {
                    return Err(format!(
                        "animal #{}'s {field} feedback is {value}, not finite nonnegative",
                        a.id
                    ));
                }
            }
            if !fb.delivered_turn.is_finite() {
                return Err(format!(
                    "animal #{}'s delivered turn feedback is not finite",
                    a.id
                ));
            }
        }
        // Predation (schema 20): the wound stock, the body's speed, and a strike's phase.
        if !a.wound.is_finite() || !(0.0..=1.0).contains(&a.wound) {
            return Err(format!(
                "animal #{}'s wound is {}, not a finite stock within 0..=1",
                a.id, a.wound
            ));
        }
        if !a.speed_m_s.is_finite() || a.speed_m_s < 0.0 {
            return Err(format!(
                "animal #{}'s speed is {}, not finite nonnegative",
                a.id, a.speed_m_s
            ));
        }
        if let Some(st) = a.strike {
            let hunter = a
                .founder
                .and_then(|f| crate::settlement::saved_strike_hunter(fauna.config(), f))
                .ok_or_else(|| format!("animal #{} is striking and is no hunter", a.id))?;
            let most = match st.phase {
                crate::StrikePhase::Windup => crate::Hunter::ticks(hunter.windup_s),
                crate::StrikePhase::Lunge => crate::Hunter::ticks(hunter.lunge_s),
                crate::StrikePhase::Recovery => crate::Hunter::ticks(hunter.recovery_s),
            };
            if !(st.from_x.is_finite() && st.from_z.is_finite())
                || st.ticks_left == 0
                || st.ticks_left > most
            {
                return Err(format!(
                    "animal #{}'s strike is malformed: {:?} with {} ticks left (at most {most})",
                    a.id, st.phase, st.ticks_left
                ));
            }
        }
        let r = a.reproduction;
        if let Some(e) = r.escrow {
            for (field, value) in [
                ("escrowed organic", e.organic),
                ("escrowed mineral", e.mineral),
                ("escrowed energy", e.energy),
            ] {
                if !value.is_finite() || value < 0.0 {
                    return Err(format!(
                        "animal #{}'s {field} is {value}, not a finite nonnegative stock",
                        a.id
                    ));
                }
            }
        }
        if let Some(prev) = last {
            if a.id <= prev {
                return Err(format!(
                    "animal ids are not sorted and unique: #{} comes after #{prev}",
                    a.id
                ));
            }
        }
        last = Some(a.id);
    }
    if let Some(max) = last {
        if v.ledger.births <= max {
            return Err(format!(
                "the next id is {} and animal #{max} already holds it: an id is never reused",
                v.ledger.births
            ));
        }
    }
    // A clutch is a paid package the layer's stored totals count, so the same three
    // conditions apply to it as to a body: finite nonnegative currencies, and at least
    // one egg — a clutch of nothing is matter with nowhere to go.
    for c in v.clutches {
        if c.count == 0 {
            return Err(format!(
                "the clutch at {:?} holds no eggs: a clutch of nothing cannot hatch",
                c.site
            ));
        }
        for (field, value) in [
            ("organic", c.organic),
            ("mineral", c.mineral),
            ("energy", c.energy),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(format!(
                    "the clutch at {:?} has {field} {value}, not a finite nonnegative stock",
                    c.site
                ));
            }
        }
        if let Some(d) = c.dormancy {
            let heard_late = d.heard.iter().any(|&(id, t)| id != 0 && t > v.tick);
            if c.count != 1 || d.threshold == 0 || d.viable_until_tick < c.laid_tick || heard_late
            {
                return Err(format!(
                    "the dormant egg at {:?} is malformed: count {}, threshold {}, viable \
                     until {} (laid {}), a footfall heard after tick {}",
                    c.site, c.count, d.threshold, d.viable_until_tick, c.laid_tick, v.tick
                ));
            }
        }
        if c.laid_tick > v.tick {
            return Err(format!(
                "the clutch at {:?} was laid on tick {} and the layer is on tick {}: a \
                 clutch cannot be laid in the future",
                c.site, c.laid_tick, v.tick
            ));
        }
    }
    // REMAINS: a dead body's record holds matter the layer's totals count, under the same
    // three conditions as a clutch's; the list is in id order, each id once, none a living
    // body's or one not yet issued, and none dead in the future.
    let mut last: Option<u64> = None;
    for r in v.remains {
        if last.is_some_and(|p| r.id <= p) {
            return Err(format!("the remains are not sorted and unique: #{} comes after #{}", r.id, last.unwrap_or(0)));
        }
        last = Some(r.id);
        if v.animal(r.id).is_some() || r.id >= v.ledger.births {
            return Err(format!("remains #{} name a living body or an id never issued", r.id));
        }
        for (field, value) in [
            ("organic", r.held.organic),
            ("mineral", r.held.mineral),
            ("energy", r.held.energy),
            ("organic at death", r.at_death.organic),
            ("rot", r.rot),
            ("body", r.body),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(format!("remains #{} have {field} {value}, not a finite nonnegative number", r.id));
            }
        }
        if r.died_tick > v.tick || !(r.pose.x.is_finite() && r.pose.z.is_finite() && r.pose.heading_rad.is_finite() && r.pose.y_m.is_finite()) {
            return Err(format!("remains #{} died on tick {} (the layer is on {}) or lie at a pose not finite", r.id, r.died_tick, v.tick));
        }
    }
    // RS-SEAMS: the pods are in id order, each id once and under the next id, none empty, their
    // heads by age summing to their heads, every store and place finite and no store negative;
    // the egg cohorts likewise.
    let mut last: Option<u64> = None;
    for p in v.pods.pods() {
        if last.is_some_and(|q| p.id <= q) || p.id >= v.pods.next_id {
            return Err(format!("pod #{} is out of order, twice, or past the next id {}", p.id, v.pods.next_id));
        }
        last = Some(p.id);
        let aged: u64 = p.ages.iter().map(|b| u64::from(b.count)).sum();
        if p.count == 0 || aged != u64::from(p.count) {
            return Err(format!("pod #{} holds {} heads, {aged} by age", p.id, p.count));
        }
        let stores = [("body", p.body), ("reserve", p.reserve), ("mineral", p.mineral), ("energy", p.energy), ("dose", p.dose)];
        if let Some((field, value)) = stores.into_iter().find(|(_, x)| !x.is_finite() || *x < 0.0) {
            return Err(format!("pod #{} has {field} {value}, not a finite nonnegative number", p.id));
        }
        if !p.pos.iter().chain(p.prev_pos.iter()).all(|x| x.is_finite()) {
            return Err(format!("pod #{} stands at a place not finite", p.id));
        }
    }
    for (site, cohorts) in v.eggs.cells() {
        for c in cohorts {
            let stores = [("organic", c.organic), ("mineral", c.mineral), ("energy", c.energy), ("age", c.age_s), ("dose", c.dose)];
            if let Some((field, value)) = stores.into_iter().find(|(_, x)| !x.is_finite() || *x < 0.0) {
                return Err(format!("the eggs at {site:?} have {field} {value}, not a finite nonnegative number"));
            }
            if c.count == 0 || !(0.0..=1.0).contains(&c.viability) {
                return Err(format!("the eggs at {site:?} hold {} eggs at viability {}", c.count, c.viability));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Animal, FaunaConfig, FaunaLedger, Site, Species, State};

    #[test]
    fn census_readout_does_not_change_saved_bytes_or_survive_load() {
        let mut fauna = Fauna::new(FaunaConfig::default());
        let before = encode(&fauna);
        fauna.set_census_readout(true);
        let r = fauna.census_readout_mut().as_mut().unwrap();
        r.introduced[0] = 2;
        r.organic_given[0] = 0.25;
        r.predation.push(crate::CensusPredation { prey_id: 1, predator: crate::Founder::Lanternjaw,
            prey: crate::Founder::Browser, prey_body: 0.5, kill: true });
        assert_eq!(before, encode(&fauna));
        let loaded = decode(&before).unwrap();
        assert!(loaded.census_readout().is_none());
    }

    #[test]
    fn old_light_channel_keys_load_and_round_trip_the_saved_values() {
        use cubarium_voxel::savedoc::to_doc;
        let from_doc = |doc: &[u8], base: &FaunaConfig| {
            cubarium_voxel::savedoc::from_doc_renamed(doc, base, RENAMED_KNOBS)
        };
        let mut saved = FaunaConfig::default();
        saved.light.lure_nir = 0.37;
        saved.light.nir_innate = 0.23;
        for founder in &mut saved.founders {
            founder.senses.nir = !founder.senses.nir;
        }
        // Write the actual config tree using the spellings an older build saved.
        fn old_keys(value: &mut ciborium::Value) {
            match value {
                ciborium::Value::Map(fields) => {
                    for (key, value) in fields {
                        if let ciborium::Value::Text(name) = key {
                            *name = match name.as_str() {
                                "nir" => "uv".into(),
                                "lure_nir" => "lure_uv".into(),
                                "nir_innate" => "uv_innate".into(),
                                _ => name.clone(),
                            };
                        }
                        old_keys(value);
                    }
                }
                ciborium::Value::Array(values) => values.iter_mut().for_each(old_keys),
                _ => {}
            }
        }
        let mut old = ciborium::Value::serialized(&saved).unwrap();
        old_keys(&mut old);
        let doc = to_doc(&old);
        // Both serde aliases and the named-field overlay (with the layer's renames) accept the
        // old keys.
        let direct: FaunaConfig = ciborium::from_reader(doc.as_slice()).unwrap();
        assert_eq!(to_doc(&direct), to_doc(&saved));
        let (loaded, ignored) = from_doc(&doc, &FaunaConfig::default()).unwrap();
        assert!(ignored.is_empty(), "{ignored:?}");
        assert_eq!(to_doc(&loaded), to_doc(&saved));
        let (again, ignored) = from_doc(&to_doc(&loaded), &FaunaConfig::default()).unwrap();
        assert!(ignored.is_empty());
        assert_eq!(to_doc(&again), to_doc(&saved));
    }

    /// Predation's state is checked too: a NaN wound is refused, and a wound in range
    /// loads.
    #[test]
    fn a_nan_wound_is_refused() {
        let mut bad = animal(0, 0.05);
        bad.wound = f64::NAN;
        let err = decode(&encode(&layer(vec![bad], 1))).expect_err("a NaN wound");
        assert!(format!("{err:#}").contains("wound"), "{err:#}");
        let mut ok = animal(0, 0.05);
        ok.wound = 0.4;
        decode(&encode(&layer(vec![ok], 1))).expect("a wound in range loads");
    }

    /// A layer built by hand, which is the only way to write a snapshot this module has to
    /// refuse: a live layer's own bytes cannot fail these checks.
    fn layer(animals: Vec<Animal>, births: u64) -> Fauna {
        layer_with(FaunaConfig::default(), animals, births)
    }

    fn layer_with(config: FaunaConfig, animals: Vec<Animal>, births: u64) -> Fauna {
        let mut fauna = Fauna::new(config);
        *fauna.ledger_mut() = FaunaLedger {
            births,
            ..FaunaLedger::default()
        };
        // ECS-S8b: the rows as given (sorted or not: what a hand-built snapshot holds).
        Fauna::from_parts(fauna.core().clone(), crate::live::Roster::of(animals, Default::default()))
    }

    fn animal(id: u64, body: f64) -> Animal {
        Animal {
            id,
            species: Species::Frondgrazer,
            site: Site { x: 1, y: 2, z: 0 },
            pose: crate::Pose::at_site(Site { x: 1, y: 2, z: 0 }, 1.0),
            founder: None,
            founder_state: crate::FounderState::default(),
            reproduction: crate::ReproductionState::default(),
            body,
            reserve: 0.5 * body,
            fuel: 0.0,
            fuel_energy: 0.0,
            mineral: 0.05 * body,
            energy: 2.0 * body,
            age_ticks: 0,
            lifespan_ticks: 0,
            arrival_age_ticks: 0,
            gut: cubarium_voxel_flora::Taken::default(),
            n_pool: 0.0,
            bowel: cubarium_voxel_flora::Taken::default(),
            bowel_since: 0,
            thirst_m3: 0.0,
            drinking: false,
            drink_goal: None,
            state: State::Resting,
            mobility: crate::Mobility::default(),
            wound: 0.0,
            strike: None,
            rest: None,
            still_ticks: 0,
            speed_m_s: 0.0,
            alert_ticks: 0,
            attached: None,
            last_bloom: None,
            gut_seeds: crate::GutSeedLots::default(),
            homing_ticks: 0,
            rest_ticks: 0,
            doze: crate::sleep::Doze::default(),
            yielding: false,
            hunkered: false,
            stomach: crate::Stomach::default(),
            eating: false,
            emergency: false,
            bout: None,
            hunt: crate::HuntMemory::default(),
            mother: None,
            temperament: crate::Temperament::NEUTRAL,
            intent: crate::IntentRecord::default(),
        kick: crate::kick::KickState::default(),
        stance: 0,
            bite: crate::LastBite::default(),
            anchor: None,
            colony: crate::colony::ColonyStores::default(),
            pigment: Default::default(),
            nesting: Default::default(),
            dose: 0.0,
        }
    }

    /// The last bite (FEED-ROLLOUT round 2's aim) is presentation memory: a body that has
    /// one is the same body to every comparison, and its save is the same bytes.
    #[test]
    fn the_last_bite_is_neither_saved_nor_compared() {
        let plain = animal(1, 1.0);
        let mut bitten = plain;
        bitten.bite = crate::LastBite(Some(Site { x: 3, y: 4, z: 0 }));
        assert_eq!(bitten, plain);
        assert_eq!(encode(&layer(vec![bitten], 2)), encode(&layer(vec![plain], 2)));
    }

    /// **Schema 6 carries the founder bodies and refuses an older world.**
    ///
    /// The bodies: lineage marker, pose, held actions and prior-interval feedback all
    /// come back as they went in. The lineage's `policy_driven` flag comes back too,
    /// which is the whole reason the schema moved — a loader that could not tell a
    /// trained lineage from a heuristic one would put the heuristic back in silence.
    /// The controllers themselves do **not** come back: a mind is session state, and a
    /// loaded layer's founders rest until a driver installs controllers again.
    ///
    /// The refusal is checked by rewriting the envelope's schema entry
    /// ([`cubarium_voxel::statecodec::retag`]). No hash is pinned and no old bytes are kept in
    /// the tree.
    #[test]
    fn the_current_schema_round_trips_a_founder_world_and_refuses_an_older_one() {
        let mut body = animal(0, 0.02);
        body.founder = Some(crate::Founder::Browser);
        body.founder_state.held = crate::Actions {
            forward: 0.75,
            turn: -0.5,
            feed: 1.0,
        };
        body.founder_state.feedback.intake = 1e-4;
        body.pose = crate::Pose {
            heading_rad: 1.25,
            ..body.pose
        };

        let mut fauna = layer(vec![body], 1);
        fauna.set_policy_driven(crate::Founder::Browser, true);
        fauna.set_policy_digest(crate::Founder::Browser, 0xdead_beef_cafe_1234);
        fauna.ledger_mut().bites_by_founder[crate::Founder::Browser.index()] = 3;
        fauna.ledger_mut().assimilated_by_founder[crate::Founder::Browser.index()] = 2.5e-4;
        // A mind installed before the save is not part of the save.
        assert!(fauna.set_controller(
            0,
            Box::new(crate::Scripted::new(vec![body.founder_state.held]))
        ));

        let bytes = encode(&fauna);
        let mut back = decode(&bytes).expect("a founder world round-trips");
        assert_eq!(back.view().animals, fauna.view().animals);
        assert_eq!(back.view().ledger, fauna.view().ledger);
        assert!(back.policy_driven(crate::Founder::Browser));
        assert!(!back.policy_driven(crate::Founder::Blind));
        assert_eq!(
            back.policy_digest(crate::Founder::Browser),
            0xdead_beef_cafe_1234
        );
        assert_eq!(back.policy_digest(crate::Founder::Blind), 0);
        assert!(
            back.take_controller(0).is_none(),
            "a loaded layer's founders rest until a driver installs controllers again"
        );

        let older = cubarium_voxel::statecodec::retag(&bytes, SCHEMA - 2).expect("a named envelope");
        let err = format!("{:#}", decode(&older).expect_err("an older world"));
        assert!(err.contains("start a fresh world"), "{err}");
        assert!(err.contains(&format!("is not {SCHEMA}")), "{err}");
    }

    #[test]
    fn fuel_round_trip_refuses_schema_77() {
        let mut a = animal(0, 0.02);
        a.fuel = layer(Vec::new(), 0).config.frondgrazer.fuel_cap * a.body;
        a.fuel_energy = a.fuel * a.energy / (a.body + a.reserve);
        let fauna = layer(vec![a], 1);
        let bytes = encode(&fauna);
        let back = decode(&bytes).expect("fuel world round trip");
        assert_eq!(back.animals()[0].fuel, a.fuel);
        assert_eq!(back.animals()[0].fuel_energy, a.fuel_energy);
        assert_eq!(back.view().energy(), fauna.view().energy());
        let bytes = cubarium_voxel::statecodec::retag(&bytes, 77).expect("a named envelope");
        let err = format!("{:#}", decode(&bytes).expect_err("schema 77 refused"));
        assert!(err.contains("start a fresh world"), "{err}");
    }

    fn with_doc(fauna: &Fauna, doc: Vec<u8>) -> Vec<u8> {
        let bodies = fauna.animals().iter().map(|a| (a, fauna.side().saved_of(a.id))).collect();
        cubarium_voxel::statecodec::encode(&EnvelopeOut { schema: SCHEMA, explicit_retired: Vec::new(), config: doc, retain_dust: false, empty_routes: false, fauna, routes: None, open_air: None, bodies, brains: Vec::new() })
    }

    /// The config document as a CBOR tree, edited by `f`.
    fn edited_doc(config: &FaunaConfig, f: impl FnOnce(&mut ciborium::Value)) -> Vec<u8> {
        let mut v = ciborium::Value::serialized(config).unwrap();
        f(&mut v);
        let mut doc = Vec::new();
        ciborium::into_writer(&v, &mut doc).unwrap();
        doc
    }

    /// The map at `key` in a map.
    fn field<'a>(v: &'a mut ciborium::Value, key: &str) -> &'a mut ciborium::Value {
        let ciborium::Value::Map(m) = v else { panic!("not a map") };
        &mut m.iter_mut().find(|(k, _)| k.as_text() == Some(key)).expect(key).1
    }

    fn pop(v: &mut ciborium::Value) {
        let ciborium::Value::Map(m) = v else { panic!("not a map") };
        m.pop();
    }

    #[test]
    fn a_round_trip_keeps_every_config_value() {
        let mut config = FaunaConfig::default();
        config.hatch_chance_per_dusk = 0.1 + 0.2;
        let fauna = layer_with(config.clone(), vec![animal(0, 0.02)], 1);
        let back = decode(&encode(&fauna)).expect("its own format");
        assert_eq!(back.config(), &config);
    }

    #[test]
    fn old_bare_hand_defaults_move_but_a_new_explicit_setting_stays() {
        let defaults = FaunaConfig::default();
        for power in [0.5, 0.008] {
            let mut saved = defaults.clone();
            saved.settlement.wood_meat.strike.power = power;
            let fauna = layer_with(saved.clone(), Vec::new(), 0);
            let doc = cubarium_voxel::savedoc::to_doc(&saved);
            let migrated = decode(&with_doc(&fauna, doc)).expect("old fauna document");
            assert_eq!(migrated.config(), &defaults);

            let reloaded = decode(&encode(&fauna)).expect("new save with explicit overrides");
            assert_eq!(reloaded.config(), &saved);
        }
    }

    #[test]
    fn care_and_meat_saved_defaults_follow_the_registry() {
        use crate::{Food, Founder};

        let fauna = layer(Vec::new(), 0);
        let carrion = Food::Carrion.index();
        let larva = Food::Larva.index();
        let yields = [
            (Founder::Blind, carrion, 0.5),
            (Founder::Colony, carrion, 0.5),
            (Founder::Seedporter, carrion, 0.5),
            (Founder::Seedporter, larva, 0.5),
        ];
        for (wound_rate, provision_rate, veilhound_yield) in [
            (0.00045544584368506117, 0.01, 0.5),
            (0.5 / 1800.0, 1.6e-4, 0.6),
        ] {
            let mut saved = FaunaConfig::default();
            saved.predation.wound_heal_per_s = wound_rate;
            saved.predation.heal_cost = 1.0;
            saved.founders[Founder::Seedporter.index()].nursing.nurse_rate_per_s = 2e-4;
            let veilhound = &mut saved.founders[Founder::Chorister.index()];
            veilhound.pack.as_mut().unwrap().provision_rate_per_s = provision_rate;
            veilhound.gut.mass_exponent = 0.75;
            veilhound.yield_by_food[carrion] = veilhound_yield;
            veilhound.yield_by_food[Food::Litter.index()] = 0.6;
            for (founder, food, old) in yields {
                saved.founders[founder.index()].yield_by_food[food] = old;
            }

            let bytes = with_doc(&fauna, cubarium_voxel::savedoc::to_doc(&saved));
            let loaded = decode(&bytes).expect("old fauna document");
            let def = FaunaConfig::default();
            let def_vh = def.founder(Founder::Chorister);
            let cfg = loaded.config();
            let veilhound = cfg.founder(Founder::Chorister);
            assert_eq!(cfg.predation.wound_heal_per_s, def.predation.wound_heal_per_s);
            assert_eq!(cfg.predation.heal_cost, def.predation.heal_cost);
            assert_eq!(cfg.founder(Founder::Seedporter).nursing.nurse_rate_per_s, def.founder(Founder::Seedporter).nursing.nurse_rate_per_s);
            assert_eq!(veilhound.pack.as_ref().unwrap().provision_rate_per_s, def_vh.pack.as_ref().unwrap().provision_rate_per_s);
            assert_eq!(veilhound.gut.mass_exponent, def_vh.gut.mass_exponent);
            assert_eq!(veilhound.yield_by_food[carrion], def_vh.yield_by_food[carrion]);
            assert_eq!(veilhound.yield_by_food[Food::Litter.index()], 0.6);
            for (founder, food, _) in yields {
                assert_eq!(cfg.founder(founder).yield_by_food[food], def.founder(founder).yield_by_food[food], "{}", founder.name());
            }
        }
    }

    /// **A save written before a knob existed takes the knob's default** — every knob of the
    /// default config one at a time (`savedoc::knobs_a_save_cannot_lack`), and through the whole
    /// envelope: a top-level knob, a teacher knob, and a knob of a lineage's `Some` table whose
    /// default is `None` (it borrows another lineage's table as its base).
    #[test]
    fn a_save_without_a_knob_takes_its_default() {
        assert_eq!(
            cubarium_voxel::savedoc::knobs_a_save_cannot_lack(&FaunaConfig::default()),
            Vec::<String>::new()
        );
        let fauna = layer(vec![animal(0, 0.02)], 1);
        let config = fauna.config().clone();
        let doc = edited_doc(&config, |v| {
            pop(v);
            pop(field(v, "teachers"));
        });
        let back = decode(&with_doc(&fauna, doc)).expect("a save without two knobs loads");
        assert_eq!(back.config(), &config);

        // A lineage given a hunter its default lacks, saved before a hunter knob existed.
        let mut config = FaunaConfig::default();
        let (with, without) = (0..crate::Founder::COUNT)
            .map(|i| (i, config.founders[i].hunter.is_some()))
            .fold((None, None), |(w, wo), (i, h)| {
                (if h { w.or(Some(i)) } else { w }, if h { wo } else { wo.or(Some(i)) })
            });
        let (with, without) = (with.expect("a hunter lineage"), without.expect("a lineage without one"));
        config.founders[without].hunter = config.founders[with].hunter;
        let fauna = layer_with(config.clone(), vec![animal(0, 0.02)], 1);
        let doc = edited_doc(&config, |v| {
            let ciborium::Value::Array(f) = field(v, "founders") else { panic!("founders") };
            pop(field(&mut f[without], "hunter"));
        });
        let back = decode(&with_doc(&fauna, doc)).expect("a hunter table without a knob loads");
        assert_eq!(back.config(), &config);
    }

    /// **A save from before LJ-QUEST** (no `hatch_quest`, no `predation.hatch_suppress` or
    /// `hatch_suppress_max_adults`) loads with the new knobs at their defaults — the quest on,
    /// the adult-nearby block off at a count of 0 — every other knob as saved, and its dormant
    /// eggs as they were.
    #[test]
    fn a_save_from_before_lj_quest_loads_with_its_eggs_and_the_new_defaults() {
        fn remove(v: &mut ciborium::Value, key: &str) {
            let ciborium::Value::Map(m) = v else { panic!("not a map") };
            let before = m.len();
            m.retain(|(k, _)| k.as_text() != Some(key));
            assert_eq!(m.len() + 1, before, "{key} was in the save");
        }
        let mut config = FaunaConfig::default();
        config.predation.hatch_suppress_m = 3.5;
        let mut fauna = layer_with(config.clone(), vec![animal(0, 0.02)], 1);
        for serial in 0..3u64 {
            fauna.clutches.push(crate::Clutch {
                site: Site { x: 4 + serial as u32, y: 2, z: 5 },
                count: 1,
                organic: 0.01,
                mineral: 0.001,
                energy: 0.02,
                laid_tick: 0,
                lineage: crate::Founder::Lanternjaw,
                dormancy: Some(crate::Dormancy::draw(&config.predation, 7, serial, 0)),
                wet_ticks: 0,
                dry_ticks: 0,
                face: None,
                temperament: None,
            });
        }
        let doc = edited_doc(&config, |v| {
            remove(v, "hatch_quest");
            let p = field(v, "predation");
            remove(p, "hatch_suppress");
            remove(p, "hatch_suppress_max_adults");
        });
        let back = decode(&with_doc(&fauna, doc)).expect("a save from before LJ-QUEST loads");
        let c = back.config();
        assert!(c.hatch_quest, "the quest on");
        assert!(!c.predation.hatch_suppress, "the block off");
        assert_eq!(c.predation.hatch_suppress_max_adults, 0);
        assert_eq!(c.predation.hatch_suppress_m, 3.5, "a saved knob stays the save's");
        assert_eq!(c, &config);
        assert_eq!(back.clutches, fauna.clutches, "its eggs as they were");
    }

    #[test]
    fn old_lanternjaw_mother_finishes_her_paid_cycle_and_uses_new_defaults() {
        let lj = crate::Founder::Lanternjaw;
        let current = FaunaConfig::default();
        let mut old = current.clone();
        let rule = &mut old.founders[lj.index()].core.reproduction;
        rule.birth_interval_s = 7200.0;
        rule.egg_organic = 0.156;
        old.parasite_take_body_per_day = 4.0;
        old.predation.egg_upkeep_per_s = 3.5e-6; // Former shipped desktop rate.
        old.parasite_switch_radius_m = 2.75; // An authored range survives the update.
        let mut mother = animal(0, 1.0);
        mother.founder = Some(lj);
        mother.reproduction.refractory_ticks = 37;
        let fauna = layer_with(old.clone(), vec![mother], 1);
        let doc = edited_doc(&old, |v| {
            let ciborium::Value::Map(entries) = v else { panic!("named config") };
            entries.retain(|(key, _)| !matches!(key.as_text(), Some(
                "parasite_tissue_yield" | "hatchling_carcass_range_fraction" |
                "hatchling_carrion_throughput_fraction"
            )));
        });
        let back = decode(&with_doc(&fauna, doc)).expect("pre-change mother loads");
        let mut expected = current;
        expected.parasite_switch_radius_m = old.parasite_switch_radius_m;
        assert_eq!(back.config(), &expected);
        assert_eq!(back.view().animal(0).unwrap().reproduction.refractory_ticks, 37);
        assert_eq!(back.view().animal(0).unwrap().reserve, mother.reserve);
    }

    #[test]
    fn a_save_with_an_unknown_knob_loads() {
        let fauna = layer(vec![animal(0, 0.02)], 1);
        let doc = edited_doc(fauna.config(), |v| {
            let ciborium::Value::Map(m) = field(v, "teachers") else { panic!("teachers") };
            m.push(("a_knob_from_another_build".into(), 2.into()));
        });
        let back = decode(&with_doc(&fauna, doc)).expect("an unknown knob is dropped");
        assert_eq!(back.config(), fauna.config());
    }

    /// A state that does not read under this schema's tag is named as that (another build's
    /// layout, or damage), never a bare "corrupt snapshot".
    #[test]
    fn a_state_that_does_not_read_is_named() {
        let bytes = encode(&layer(vec![animal(0, 0.02), animal(1, 0.03)], 2));
        let err = format!("{:#}", decode(&bytes[..bytes.len() - 9]).expect_err("a cut state"));
        assert!(err.contains("does not read as schema"), "{err}");
    }

    /// A founder's held actions are bounded actions and its feedback is finite: the
    /// loader refuses a hand-built layer that would move a body outside the manifest's
    /// caps or feed the observation a non-finite channel.
    #[test]
    fn the_loader_refuses_a_founder_state_it_could_not_have_produced() {
        let mut held = animal(0, 0.02);
        held.founder = Some(crate::Founder::Blind);
        held.founder_state.held.turn = 7.0;
        let err = format!(
            "{:#}",
            decode(&encode(&layer(vec![held], 1))).expect_err("held turn 7")
        );
        assert!(err.contains("held turn"), "{err}");

        let mut feed = animal(0, 0.02);
        feed.founder = Some(crate::Founder::Blind);
        feed.founder_state.held.feed = -0.5;
        let err = format!(
            "{:#}",
            decode(&encode(&layer(vec![feed], 1))).expect_err("held feed -0.5")
        );
        assert!(err.contains("held feed"), "{err}");

        let mut nan = animal(0, 0.02);
        nan.founder = Some(crate::Founder::Blind);
        nan.founder_state.feedback.structural_loss = f64::NAN;
        let err = format!(
            "{:#}",
            decode(&encode(&layer(vec![nan], 1))).expect_err("a NaN channel")
        );
        assert!(err.contains("structural_loss"), "{err}");

        // And a body with no lineage, whose founder state is all default, never trips it.
        assert!(decode(&encode(&layer(vec![animal(0, 0.02)], 1))).is_ok());
    }

    /// **R9.6: the loader validates the state.** Two well-formed animals round-trip; a
    /// `NaN` or negative stock, an unsorted or repeated id, and a next-id counter that
    /// would reuse an id are each refused with the reason named.
    #[test]
    fn the_loader_refuses_a_snapshot_whose_state_cannot_be_true() {
        let good = layer(vec![animal(0, 0.02), animal(3, 0.04)], 4);
        let back = decode(&encode(&good)).expect("a well-formed layer");
        assert_eq!(back.view().animals, good.view().animals);

        let cases: [(&str, Fauna); 6] = [
            ("body", layer(vec![animal(0, f64::NAN)], 1)),
            ("reserve", {
                let mut a = animal(0, 0.02);
                a.reserve = -1e-9;
                layer(vec![a], 1)
            }),
            ("energy", {
                let mut a = animal(0, 0.02);
                a.energy = f64::INFINITY;
                layer(vec![a], 1)
            }),
            ("pose", {
                let mut a = animal(0, 0.02);
                a.pose = crate::Pose {
                    x: f64::NAN,
                    ..a.pose
                };
                layer(vec![a], 1)
            }),
            (
                "sorted and unique",
                layer(vec![animal(3, 0.02), animal(1, 0.02)], 4),
            ),
            (
                "never reused",
                layer(vec![animal(0, 0.02), animal(3, 0.02)], 3),
            ),
        ];
        for (what, fauna) in cases {
            let err = format!(
                "{:#}",
                decode(&encode(&fauna)).expect_err("a refusable layer")
            );
            assert!(err.contains(what), "{what}: {err}");
        }

        // A duplicate id is the same refusal as an unsorted one, and an empty layer with a
        // counter of its own is fine: nothing holds an id.
        let err = format!(
            "{:#}",
            decode(&encode(&layer(vec![animal(2, 0.02), animal(2, 0.03)], 3)))
                .expect_err("two animals cannot share an id")
        );
        assert!(err.contains("sorted and unique"), "{err}");
        assert!(decode(&encode(&layer(Vec::new(), 7))).is_ok());
    }

    /// **RESERVE-DUST: rounding dust loads as zero; a real negative is still refused.** A
    /// stock a hair below zero — within [`DUST_PER_BODY`] × the body — reads back as 0
    /// with everything else as saved; one a few times past that is refused by name.
    #[test]
    fn a_dust_negative_stock_loads_as_zero_and_a_real_one_is_refused() {
        let body = 0.14;
        let dust = DUST_PER_BODY * body;
        for (field, set) in [
            ("reserve", (|a: &mut Animal, v: f64| a.reserve = v) as fn(&mut Animal, f64)),
            ("fuel", |a, v| a.fuel = v),
            ("energy", |a, v| a.energy = v),
        ] {
            let mut a = animal(0, body);
            set(&mut a, -0.5 * dust);
            let f = layer(vec![a], 1);
            assert_eq!(decode(&encode(&f)).unwrap().animals()[0], a, "new snapshot preserves {field}");
            let back = decode(&with_doc(&f, cubarium_voxel::savedoc::to_doc(f.config()))).expect("legacy dust loads");
            let mut want = a;
            set(&mut want, 0.0);
            assert_eq!(back.view().animals, &[want][..], "{field}");

            let mut a = animal(0, body);
            set(&mut a, -4.0 * dust);
            let err = format!("{:#}", decode(&encode(&layer(vec![a], 1))).expect_err("a real negative"));
            assert!(err.contains(field), "{field}: {err}");
        }
    }

    /// **READ-APART: the extensions of a layer this build cannot read.** A layer with bodies
    /// and two extensions, its schema faked one higher (never today's number written by hand):
    /// `decode` refuses it, `exts_apart` gives the extensions as written, compressed or not.
    #[test]
    fn exts_apart_reads_the_trailer_of_a_layer_of_another_schema() {
        use cubarium_voxel::statecodec::retag;
        let f = layer(vec![animal(0, 0.5), animal(1, 0.25)], 3);
        let exts = vec![("ambient_cues".to_string(), vec![1u8, 2, 3]), ("colony".to_string(), vec![0x90, 7, 8, 9])];
        let ours = encode_with_exts(&f, &exts);
        assert_eq!(exts_apart(&ours).unwrap(), exts, "today's layer reads apart too");
        let other = retag(&ours, SCHEMA + 1).expect("a named envelope retags");
        assert!(decode(&other).is_err(), "the faked schema is refused by the full decode");
        assert_eq!(exts_apart(&other).unwrap(), exts);
        let packed = cubarium_voxel::savefile::compress(&other);
        assert_eq!(exts_apart(&packed).unwrap(), exts, "a compressed file reads apart");
        // No trailer: none.
        let bare = retag(&encode_core_only(&f), SCHEMA + 1).unwrap();
        assert_eq!(exts_apart(&bare).unwrap(), Vec::<(String, Vec<u8>)>::new());
    }

    /// A positional file, garbage, an envelope cut short, or a damaged trailer is an error.
    #[test]
    fn exts_apart_refuses_what_is_not_a_named_layer_with_a_trailer() {
        let f = layer(vec![animal(0, 0.5)], 3);
        let exts = vec![("colony".to_string(), vec![1u8, 2, 3])];
        let ours = cubarium_voxel::statecodec::retag(&encode_with_exts(&f, &exts), SCHEMA + 1).unwrap();
        assert!(exts_apart(&[42u8, 1, 2, 3]).is_err(), "positional");
        assert!(exts_apart(&[0xc1, 0xc1]).is_err(), "garbage");
        assert!(exts_apart(&[]).is_err(), "empty");
        let core = encode_core_only(&f).len();
        assert!(exts_apart(&ours[..core / 2]).is_err(), "envelope cut short");
        assert!(exts_apart(&ours[..ours.len() - 1]).is_err(), "trailer cut short");
        let mut extra = ours.clone();
        extra.push(0);
        assert!(exts_apart(&extra).is_err(), "bytes after the trailer");
        let twice = vec![("colony".to_string(), vec![1u8]), ("colony".to_string(), vec![2u8])];
        let mut dup = cubarium_voxel::statecodec::retag(&encode_core_only(&f), SCHEMA + 1).unwrap();
        dup.extend(trailer(&twice));
        assert!(exts_apart(&dup).is_err(), "a name twice");
    }
}
