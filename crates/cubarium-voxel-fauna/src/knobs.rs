//! **The animal layer's knobs that no single lineage owns** (package R2-fauna,
//! `design/handoffs/registry-r2-2026-10-01.md`): the numbers that used to be `const`s and
//! inline literals in the predation, healing, sleep, cue-field, heuristic-controller and
//! founding code. Each is a named field with a unit and a registry row
//! ([`crate::registry`]); the defaults are the values the code ran on before the move.
//!
//! They hang off [`crate::FaunaConfig`] (`predation`, `life`, `cue`, `teachers`,
//! `founding`), so the snapshot carries them and a saved world is refused by a build that
//! reads them differently (schema bump).

use serde::{Deserialize, Serialize};

/// Predation, perception of threats, wounds and the dormant egg bank
/// (`design/predation-and-flight-2026-09-28.md`). Every number here was a `pub const` in
/// `predation.rs` / `lib.rs` or an inline literal in the dodge table, the tremor and the
/// egg draw.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
// A knob a saved or authored config lacks takes its default (SAVE-EXTENSIBLE).
#[serde(default)]
pub struct PredationConfig {
    /// §2.2: a body is still once it has not moved faster than `still_speed_bl_per_s` for
    /// this long, seconds.
    pub still_after_s: f64,
    /// §2.2: the ground speed, in the body's own lengths per second, that counts as
    /// moving.
    pub still_speed_bl_per_s: f64,
    /// §2.2: a still threat reads as a threat inside this distance, metres.
    pub still_threat_near_m: f64,
    /// §2.2: tremor is summed over bodies within this radius, metres.
    pub tremor_radius_m: f64,
    /// §2.13: an egg hears prey that pass within this radius, metres.
    pub footfall_radius_m: f64,
    /// §2.13: an adult of the egg's lineage within this distance suppresses its hatching,
    /// metres, while [`PredationConfig::hatch_suppress`] is on.
    pub hatch_suppress_m: f64,
    /// **The adult-nearby hatch block** (§2.13's trigger), on or off. LJ-QUEST (Wrysk
    /// 2026-10-27: "im not sure adult nearby is something we still need tbh. seems like the
    /// population is already fairly self limiting. try without that and if it explodes, we
    /// can turn it back on, or instead of "any" its a max-of-N"): default off, a regulator
    /// held in reserve. On, an egg does not hatch while more than
    /// [`PredationConfig::hatch_suppress_max_adults`] adults of its lineage stand within
    /// [`PredationConfig::hatch_suppress_m`]; on with that at 0 is the earlier rule, any
    /// adult blocks.
    pub hatch_suppress: bool,
    /// The block's max-of-N (LJ-QUEST): while [`PredationConfig::hatch_suppress`] is on, the
    /// adults of the egg's lineage within `hatch_suppress_m` it tolerates, count. Default 0:
    /// any adult blocks.
    pub hatch_suppress_max_adults: u32,
    /// The tremor a footstep must make at an egg to be heard (§2.13 pins the rule, not
    /// the number), in the tremor's own units, organic matter × m/s / m². 5e-4 is a
    /// walking littershredder at a quarter of its cruise, 2 m off.
    pub footfall_tremor_min: f64,
    /// Distances below this are read as this in the tremor's `1 / d²`, metres, so two
    /// bodies in one place do not make an infinite tremor.
    pub tremor_near_m: f64,
    /// §2.3 dodge table, the awareness column: walking.
    pub awareness_walking: f64,
    /// Awake and resting.
    pub awareness_resting: f64,
    /// Cropping (feeding) and climbing.
    pub awareness_cropping: f64,
    /// Asleep.
    pub awareness_asleep: f64,
    /// §2.3: the dodge's aspect factor when struck from the rear half (the front is 1).
    pub dodge_rear_aspect: f64,
    /// §2.3: the dodge's condition factor is the reserve fraction clamped to
    /// `[dodge_condition_floor, 1]`.
    pub dodge_condition_floor: f64,
    /// §2.13: a dormant egg's footfall threshold is drawn uniform over this many distinct
    /// prey, lowest, count.
    pub egg_footfall_min: u32,
    /// Highest of that draw, count.
    pub egg_footfall_max: u32,
    /// §2.13: a dormant egg's median viability, seconds; the draw is log-uniform over
    /// `median / spread ..= median × spread`.
    pub egg_viability_median_s: f64,
    /// The viability draw's multiplicative spread each way, a factor of at least one.
    pub egg_viability_spread: f64,
    /// §2.4: the rate a wound heals, wound units per second. CARE-COSTS (Wrysk 2026-11-02,
    /// "match more realistic numbers from biology"): a half-depth wound (0.5) closes in 1.5
    /// game days (10,800 s), so 0.5 / 10,800.
    pub wound_heal_per_s: f64,
    /// §2.4: organic matter a unit of wound costs to heal, per unit of body; a lineage's
    /// [`crate::FounderPhysiology::heal_cost`] overrides it. CARE-COSTS: real injury raises
    /// resting metabolism by about 10–50 % (Long et al. 1979), so healing at full speed costs
    /// +30 % of awake upkeep: `0.3 × upkeep per body / wound_heal_per_s`, 0.072 for the
    /// Veilhound and seedporter (upkeep 1.11e-5 per body per second); a half wound then costs
    /// 3.6 % of a body, "a few per cent of body protein".
    pub heal_cost: f64,
    /// §2.4, CARE-COSTS: a body heals only while its reserve stands above this fraction of its
    /// reserve cap (`reserve_cap · body`), and never pays itself below it; healing resumes once
    /// the reserve rises past it again. Nursing's `nurse_reserve_floor` is the same rule: a
    /// starving animal suppresses repair. 0: heals down to an empty reserve (before CARE-COSTS).
    pub heal_reserve_floor: f64,
    /// §2.13: what a dormant egg respires, per unit of its own organic matter per second.
    pub egg_upkeep_per_s: f64,
    /// How long a hit keeps its prey awake, seconds.
    pub alert_s: f64,
    /// §2.4: a wound slows a body: its speed is multiplied by `1 - wound_slow × wound`.
    pub wound_slow: f64,
    /// §2.4: a strike's recovery is walked at this fraction of the speed.
    pub recovery_speed: f64,
    /// §2.7: how far a sighted prey heuristic looks for a threat, metres.
    pub flee_sight_m: f64,
    /// §2.7: the tremor a blind prey heuristic flees, `left + right`, in the tremor's own
    /// units.
    pub flee_tremor: f64,
    /// Roster R3 (Fable): a lanternjaw feeding at a carcass under its heuristic leaves it
    /// when a body that hunts it comes within this, metres. 3.
    pub carcass_yield_radius_m: f64,
    /// ...and walks directly away until none is within this, then resumes, metres. 5.
    pub threat_clear_m: f64,
    /// **D5, the senses as the dodge's awareness** (S2, [`crate::vigil::awareness`]): a prey
    /// of a live lineage whose record holds its striker dodges at this awareness. 1.
    #[serde(default = "awareness_sensed")]
    pub awareness_sensed: f64,
    /// ...and one whose record does not, at this (the review's unaware value, the asleep
    /// column's). 0.
    #[serde(default = "awareness_unaware")]
    pub awareness_unaware: f64,
    /// ...sensed within this long before the lunge's contact, seconds. 1.
    #[serde(default = "aware_within_s")]
    pub aware_within_s: f64,
}

fn awareness_sensed() -> f64 {
    PredationConfig::default().awareness_sensed
}

fn awareness_unaware() -> f64 {
    PredationConfig::default().awareness_unaware
}

fn aware_within_s() -> f64 {
    PredationConfig::default().aware_within_s
}

impl Default for PredationConfig {
    fn default() -> PredationConfig {
        PredationConfig {
            still_after_s: 2.0,
            still_speed_bl_per_s: 0.1,
            still_threat_near_m: 0.5,
            tremor_radius_m: 1.5,
            footfall_radius_m: 2.0,
            hatch_suppress_m: 4.0,
            hatch_suppress: false,
            hatch_suppress_max_adults: 0,
            footfall_tremor_min: 5.0e-4,
            tremor_near_m: 0.1,
            awareness_walking: 1.0,
            awareness_resting: 0.7,
            awareness_cropping: 0.4,
            awareness_asleep: 0.0,
            dodge_rear_aspect: 0.5,
            dodge_condition_floor: 0.5,
            egg_footfall_min: 2,
            egg_footfall_max: 10,
            egg_viability_median_s: 0.5 * 28_800.0,
            egg_viability_spread: 2.0,
            wound_heal_per_s: 0.5 / (1.5 * 720.0),
            heal_cost: 0.047,
            heal_reserve_floor: 0.25,
            // ECO-C3: scaled for the 8-h biological year (viability median 4 h, max 8 h).
            egg_upkeep_per_s: 2.0e-6,
            alert_s: 60.0,
            wound_slow: 0.5,
            recovery_speed: 0.5,
            flee_sight_m: 3.0,
            flee_tremor: 0.015,
            carcass_yield_radius_m: 3.0,
            threat_clear_m: 5.0,
            awareness_sensed: 1.0,
            awareness_unaware: 0.0,
            aware_within_s: 1.0,
        }
    }
}

impl PredationConfig {
    /// The awareness column of the dodge table for a [`crate::State`].
    pub fn awareness(&self, state: crate::State) -> f64 {
        match state {
            crate::State::Walking => self.awareness_walking,
            crate::State::Resting => self.awareness_resting,
            crate::State::Cropping | crate::State::Climbing => self.awareness_cropping,
            crate::State::Asleep => self.awareness_asleep,
        }
    }

    /// Ticks of stillness after which a body is still.
    pub fn still_after_ticks(&self) -> u64 {
        (self.still_after_s / crate::DT).round() as u64
    }
}

/// A body's day and its life: the daylight lines of the circadian rhythm, the lifespan
/// draw and the gut.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
// A knob a saved or authored config lacks takes its default (SAVE-EXTENSIBLE).
#[serde(default)]
pub struct LifeConfig {
    /// The daylight (0 night, 1 full day) a diurnal animal wakes above and a nocturnal one
    /// sleeps above.
    pub day_line: f64,
    /// The lower edge of the daylight band that counts as twilight, for a crepuscular
    /// animal.
    pub twilight_lo: f64,
    /// The upper edge of the twilight band.
    pub twilight_hi: f64,
    /// How often an animal voids its gut onto its own face, seconds.
    pub gut_void_s: f64,
    /// **The lifespan law's shape** (LIFESPAN-SPREAD, [`crate::lifespan_multiple`]): the
    /// Weibull shape `k` of a newborn's lifespan around its kind's median. Larger is
    /// tighter: 6 spreads about ±19 % (one standard deviation), with a longer early tail
    /// than late one, as senescence does.
    pub lifespan_shape: f64,
    /// The shortest lifespan a draw takes, in medians (at most 1): no old-age death in
    /// infancy.
    pub lifespan_draw_min: f64,
    /// The longest lifespan a draw takes, in medians (at least 1): no immortals.
    pub lifespan_draw_max: f64,
    /// An **arriving** body (an introduced founder) arrives at a steady population's age,
    /// but at least this old, in medians of its kind: the stand-in for its age at
    /// maturity (maturity itself is reached by mass), so a founder is never a youngster
    /// by age ([`crate::draw_lifespan_ticks`]). A **young adult** arrival (a summon's Young
    /// adults) is exactly this old ([`crate::draw_young_lifespan_ticks`]).
    pub arriving_age_min: f64,
    /// **Wall slide** (crag fix 4, 2026-10-02): the share of a walking request's
    /// along-wall component a wall takes away, `[0, 1]`. 0 slides the disc along the wall
    /// at the full tangential share of the request; 1 is the old motor, which stops at
    /// the wall. The refused remainder is paid for either way.
    #[serde(default = "default_wall_friction")]
    pub wall_friction: f64,
    /// **The shallows reflex's reach** (roster mechanics fix 2), metres: a walker driven by
    /// its own heuristic that stands in water deeper than it wades (dropped in, the water
    /// rose, or a starving body shrank under it) heads for the nearest face within this
    /// horizontal distance whose water it wades. A heuristic world query, not a sense.
    #[serde(default = "default_shallows_search_m")]
    pub shallows_search_m: f64,
    /// **The ecological day**, seconds (the minimal gut, 2026-10-03): the day per-day
    /// physiology is written in — `maintenance_per_s` is a lineage's daily need `f` over
    /// it, and a rider's [`crate::FaunaConfig::parasite_take_body_per_day`] is spread over it.
    /// 7,200, the default cycle's two hours. Fixed, so the picture clock (a `local` day, a
    /// changed cycle) never changes physiology.
    #[serde(default = "default_ecological_day_s")]
    pub ecological_day_s: f64,
}

fn default_ecological_day_s() -> f64 {
    LifeConfig::default().ecological_day_s
}

fn default_shallows_search_m() -> f64 {
    LifeConfig::default().shallows_search_m
}

fn default_wall_friction() -> f64 {
    LifeConfig::default().wall_friction
}

impl Default for LifeConfig {
    fn default() -> LifeConfig {
        LifeConfig {
            day_line: 0.3,
            twilight_lo: 0.05,
            twilight_hi: 0.95,
            gut_void_s: 30.0,
            lifespan_shape: 6.0,
            lifespan_draw_min: 0.5,
            lifespan_draw_max: 1.4,
            arriving_age_min: 0.1,
            wall_friction: 0.0,
            shallows_search_m: 8.0,
            ecological_day_s: 720.0,
        }
    }
}

/// The detritus cue field the blind lineage follows, and the references it and the mouth
/// read through (`design/voxel-senses.md` §1, §3). The update cadence
/// ([`crate::UPDATE_TICKS`]) is a numeric step of the field and stays a `const`; how often the
/// smell fields read their sources ([`CueConfig::field_period_s`]) is a knob.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
// A knob a saved or authored config lacks takes its default (SAVE-EXTENSIBLE).
#[serde(default)]
pub struct CueConfig {
    /// The detritus stock at which a scent source emits at full strength, organic units.
    pub emit_reference: f64,
    /// Cue half-life, seconds.
    pub half_life_s: f64,
    /// **The fungal field's own half-life** (the capgnawer package, 2026-10-05), seconds:
    /// the capgnawer's `Chem(fungal)` with the same transport but a longer-lived scent, so
    /// a grove is smelled metres off rather than only from the next face (the field
    /// reaches about `sqrt(0.29 · this)` faces before it falls by `e`, with the shipped
    /// diffusion). The detritus and film fields keep [`CueConfig::half_life_s`].
    #[serde(default = "default_fungal_half_life_s")]
    pub fungal_half_life_s: f64,
    /// The convex nearest-neighbour mix of one diffusion step, a fraction.
    pub diffuse_fraction: f64,
    /// Cue values below this are dropped after an update (cue units).
    pub threshold: f64,
    /// **How often each smell field re-reads its sources** (SIM3X-SMELL, 2026-12-02),
    /// seconds: the ground's detritus, film and carrion and the saprotroph stands, for the
    /// detritus, fungal and film cue fields and the animals' scent field, each on its own tick.
    /// The fields still update every 0.5 s ([`crate::UPDATE_TICKS`]) and emit the sources the
    /// last read found, so a source that appears, moves or is eaten is smelled at most this
    /// late; the bodies' own scent is read at every update. Rounded to whole 0.5 s updates, at
    /// least one. 2 s; 0.5 s reads them at every update, as before.
    pub field_period_s: f64,
}

impl Default for CueConfig {
    fn default() -> CueConfig {
        CueConfig {
            emit_reference: 0.005,
            half_life_s: 2.0,
            fungal_half_life_s: default_fungal_half_life_s(),
            diffuse_fraction: 0.4,
            threshold: 1e-5,
            field_period_s: 2.0,
        }
    }
}

fn default_fungal_half_life_s() -> f64 {
    FUNGAL_HALF_LIFE_S
}

/// The code default of [`CueConfig::fungal_half_life_s`]: the shared field's 2 s, so a
/// world that does not ask for the long scent is unchanged.
pub const FUNGAL_HALF_LIFE_S: f64 = 2.0;

/// The heuristic ("teacher") controllers' reflexes: how the shredder, the grazer and the
/// lanternjaw's ambush behave when a policy is not driving them. These are what the live
/// animals run on until a policy is installed ([`crate::BlindForager::with_config`] and
/// its siblings read this).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
// A knob a saved or authored config lacks takes its default (SAVE-EXTENSIBLE).
#[serde(default)]
pub struct TeacherConfig {
    /// `Self.motor_delivery` below this is a refused motor (a wall, a drop, water, the
    /// strip's edge), a fraction.
    pub motor_refused: f64,
    /// Controller samples an escape lasts once triggered, count.
    pub escape_samples: u32,
    /// Forward effort while turning away, after the first sample of an escape.
    pub escape_creep: f64,
    /// The share of a sector's rays that are clear on flat open ground (the two downward
    /// pitch rows hit the floor; the other nine of fifteen do not). Fraction of rays.
    pub flat_clear: f64,
    /// Half a ray's share of a sector (a drop is more clear than flat ground by this).
    pub half_ray: f64,
    /// A forward sector whose only hits are the floor rows, reading this far on average
    /// (`1 - d / range`), is looking over an edge.
    pub drop_proximity: f64,
    /// Samples a wander holds its heading, drawn uniform from this lowest, count.
    pub wander_hold_min: u32,
    /// Highest of that draw, count.
    pub wander_hold_max: u32,
    /// Samples a wander turn lasts, drawn uniform from this lowest, count.
    pub wander_turn_samples_min: u32,
    /// Highest of that draw, count.
    pub wander_turn_samples_max: u32,
    /// Turn effort while a wander turn runs.
    pub wander_turn: f64,
    /// The heuristics feed when the mouth's taste cue is above this.
    pub feed_gate: f64,
    /// Forward effort when the front contact is blocked.
    pub blocked_forward: f64,
    /// The blind heuristic follows a chem signal whose response is at least this.
    pub chem_response_gate: f64,
    /// A chem trend above this is rising, below its negative falling.
    pub chem_trend_gate: f64,
    /// Turn effort of the blind heuristic's turn away from a wall and a falling signal.
    pub blind_turn: f64,
    /// The cone heuristics (browser and ambush) see foliage in a sector above this
    /// fraction of its rays.
    pub browser_sector_gate: f64,
    /// Turn effort of the browser's gaze at the richest sector.
    pub browser_gaze_turn: f64,
    /// Turn effort of the browser's no-signal wander.
    pub browser_wander_turn: f64,
    /// Samples the browser's no-signal wander holds a side before flipping, count.
    pub browser_wander_flip: u32,
    /// The ambush: a body this close (`1 - d / range`) is inside or at the edge of the
    /// strike capsule.
    pub strike_proximity: f64,
    /// The ambush's forward effort while stalking a body.
    pub stalk: f64,
    /// A crown this near ahead (`foliage_proximity`) is a waiting spot.
    pub near_crown: f64,
    /// Samples it waits at a spot with nothing in sight before it leaves, count.
    pub wait_samples: u32,
    /// Samples it walks off after a fruitless wait, count.
    pub leave_samples: u32,
    /// The ambush's turn effort toward a body it sees off-centre.
    pub ambush_face_turn: f64,
    /// The ambush's turn effort leaving a spot.
    pub ambush_leave_turn: f64,
    /// The ambush's turn effort toward foliage while seeking a crown.
    pub ambush_gaze_turn: f64,
    /// The ambush's no-signal wander turn effort.
    pub ambush_wander_turn: f64,
    /// Samples the ambush's wander holds a side before flipping, count.
    pub ambush_wander_flip: u32,
    /// The height it searches at, a fraction of its band (`Self.altitude`).
    #[serde(default = "bw_altitude")]
    pub bellwing_cruise_altitude: f64,
    /// Lift effort per unit of altitude error (fraction of the band), clamped to ±1.
    #[serde(default = "bw_gain")]
    pub bellwing_altitude_gain: f64,
    /// A fan sector sees blooms above this fraction of its rays.
    #[serde(default = "bw_bloom_gate")]
    pub bellwing_bloom_gate: f64,
    /// A bloom this near (`1 - d / range`) is close: it slows and comes down to it.
    #[serde(default = "bw_bloom_near")]
    pub bellwing_bloom_near: f64,
    /// Turn effort toward the sector with the most bloom.
    #[serde(default = "bw_gaze")]
    pub bellwing_gaze_turn: f64,
    /// Forward effort while it wanders with nothing in sight.
    #[serde(default = "bw_wander_forward")]
    pub bellwing_wander_forward: f64,
    /// Cover overhead closer than this (`Air.overhead`, a fraction of the band) is low: going
    /// to rest it rises into it (an underside), otherwise it comes down onto what is
    /// below; searching it never climbs toward it; taking off under it, it goes out level.
    #[serde(default = "bw_roost_ceiling")]
    pub bellwing_roost_ceiling: f64,
    /// **Stay on food** (the detritus web, §3.1A): the blind forager's and, since
    /// JUVENILE-FOOD, the browser's (frondgrazer, loftstrider) forward effort
    /// while its mouth tastes food over [`TeacherConfig::feed_gate`]. 0 stops and feeds
    /// until the face under its mouth falls below the gate (an exhausted patch), then
    /// walks on; 1 is the old forager, which crossed a pile at full walk. A refused motor's
    /// escape and the prey flee rule still come first.
    #[serde(default = "stay_forward")]
    pub forage_stay_forward: f64,
    /// Samples the blind forager turns, the way its remembered preference says, right
    /// after it leaves an exhausted patch (area-restricted search: stay near where food
    /// was), count. 0 walks straight on.
    #[serde(default = "turn_back_samples")]
    pub forage_turn_back_samples: u32,
    /// **The capgnawer stays only on food worth staying for** (CAPGNAWER-CAPS, role call
    /// 5A): its taste reads the worth of a bite against a full bite of its best food
    /// ([`crate::FounderPhysiology::taste_by_yield`]), and its forager holds still to feed
    /// only where that worth is at least this, a fraction of a full cap bite. Weaker food
    /// over [`TeacherConfig::feed_gate`] (its litter, worth its yield ratio however deep
    /// the pile) it eats on the move while its search, the fungal scent included, goes
    /// on. Read by the capgnawer's forager only, and meaningful only with its switch on;
    /// 0 stays on any food it feeds on, the other blind foragers' rule.
    #[serde(default = "capgnawer_stay_worth")]
    pub capgnawer_stay_worth: f64,
    /// **EDGE, a pressed walk re-plans**: a reflex walking a body to a target (a glider's
    /// refuge, roost or fruit) that has asked it forward this long without its moving
    /// gives that target up, seconds. A fruit approach that asks no motion, or a hungry
    /// vine perch with no reachable fruit, also re-plans after this long with no progress.
    #[serde(default = "press_replan_s")]
    pub press_replan_s: f64,
    /// How long a target given up that way stays given up, seconds.
    #[serde(default = "press_shun_s")]
    pub press_shun_s: f64,
    /// **EDGE**: how long a trapped body's reading of its way off its route graph, its drop
    /// plan and a glider's roost ledges stand before they are read again, seconds. The
    /// walking route graph itself is kept current (ROUTE-GRAPH, [`crate::Fauna::routes`]).
    #[serde(default = "route_refresh_s")]
    pub route_refresh_s: f64,
    /// **FAUNA-MAPS M3, the route water clock**: the walking graphs' shared water read
    /// ([`crate::Fauna::routes`]) is taken again this often, seconds, and each lineage then
    /// re-resolves its deep (unwadeable) nodes against it, one lineage a tick, so a wade mask
    /// can be this old plus one tick per lineage. A terrain change still reads and resolves at
    /// once. 0: every tick, every lineage, as before. 1 s.
    #[serde(default = "route_water_every_s")]
    pub route_water_every_s: f64,
    /// A target counts as in reach when its route is at most this many times the reflex's
    /// own search radius (its sight, `fruit_search_m`, `roost_search_m`,
    /// `refuge_search_m`), a ratio.
    #[serde(default = "route_detour")]
    pub route_detour: f64,
    /// How far round itself a cornered body off its route graph looks for its own way back
    /// onto it (`RouteGraph::way_on`), metres.
    #[serde(default = "way_on_m")]
    pub way_on_m: f64,
    /// **FORAGE-LEAVE, giving up a depleted patch** (`crate::step::forage`): a heuristic
    /// body that has held still to feed for `give_up_min_s` gives the patch up when the
    /// trailing offer of its bites falls under this fraction of the intake that fills its
    /// stomach (`full_tolerance · K / τ`, its own gut; at 1 the patch could just end a
    /// meal), a fraction. 0.5: a patch offering under half a filling rate — for a lineage
    /// on the default bite (`b = 2k/τ`) a stock under about a third of its
    /// `bite_half_stock` — never ends a meal, and is left. A lineage's
    /// `FounderPhysiology::give_up_fraction` overrides this. 0 turns the rule off.
    #[serde(default = "give_up_fraction")]
    pub give_up_fraction: f64,
    /// The least time on a patch before it may be given up, seconds: a just-arrived body is
    /// not pushed off. 20 s: about the time the default bite takes to fill a stomach from
    /// its appetite floor on a rich patch at the seedporter's 60 s digestion, and under the
    /// shredders' 120 s.
    #[serde(default = "give_up_min_s")]
    pub give_up_min_s: f64,
    /// The trailing window the offer is averaged over, the time constant of its running
    /// mean, seconds.
    #[serde(default = "give_up_window_s")]
    pub give_up_window_s: f64,
    /// How long a patch given up stays given up (the body walks off it rather than feed
    /// there, and the stand it fed from leaves the fruit search's list), seconds.
    #[serde(default = "give_up_shun_s")]
    pub give_up_shun_s: f64,
    /// The patch's extent: a stay continues, and a given-up patch is avoided, within this
    /// many of the body's current lengths of where the stay began, body lengths.
    #[serde(default = "give_up_zone_bl")]
    pub give_up_zone_bl: f64,
    /// The walk off a patch just given up: for this long any feeding answer of its
    /// heuristic (a stop, or a turn to food it sees — often the patch it left) becomes a
    /// walk straight on without feeding, seconds.
    #[serde(default = "give_up_leave_s")]
    pub give_up_leave_s: f64,
    /// **LS-ROAM**: the time constant of a body's remembered intake while foraging (its
    /// trailing mean offer with the eating latch on, travel included), which a lineage with
    /// `FounderPhysiology::give_up_vs_memory` weighs a patch against, seconds. 600 s: ten
    /// minutes, several patches and the walks between them.
    #[serde(default = "give_up_memory_s")]
    pub give_up_memory_s: f64,
    /// **CAPGNAWER-STAGE: the patch's induced defence counts in its offer**, a fraction: a
    /// stand that has raised its grazing defence `d` gives a bite `(1 − d)` of the ask
    /// (`cubarium_voxel_flora::Flora::take_foliage_of`), and the giving-up rule weighs the
    /// patch by `1 − weight · d` of the stock-limited bite. 1: the offer is what the mouth
    /// actually gets, so a body leaves a stand that defends itself as it leaves a bare one.
    /// 0: the stock alone, as before. Without it a capgnawer young (its many small bites
    /// raise the defence per bite) sat at a cap defended to ~0.93 for its whole life,
    /// taking about 7 % of each bite while the other glowcaps stood undefended.
    #[serde(default = "give_up_defence_weight")]
    pub give_up_defence_weight: f64,
    /// **HUNGRY-SEARCH** (`step::rove`): this long after its last taste of food, a
    /// heuristic forager wanting food (its eating or emergency latch on) sets out on
    /// straight search legs away from ground it has covered whenever its own answer is its
    /// no-signal search, seconds. Until then its own wander is the area-restricted search
    /// near where food last was; a lead it steers by (food in view, a scent) is followed
    /// either way. 30 s: about 30 body lengths of zigzag at cruise.
    #[serde(default = "search_patience_s")]
    pub search_patience_s: f64,
    /// One search leg, in the body's current lengths: it holds the leg's heading until it
    /// has made this much net way, food comes into sense or something in its way ends it
    /// (a leg also lapses after twice its time at cruise). 12: a run of ~12 s at the
    /// walkers' 1 body length per second. 0 turns the search off.
    #[serde(default = "search_leg_bl")]
    pub search_leg_bl: f64,
    /// The visited-ground memory's cell, the body's current lengths across: a sample marks
    /// the cell it stands in. 2: about what its mouth and near senses cover in passing.
    #[serde(default = "search_cell_bl")]
    pub search_cell_bl: f64,
    /// Half-life of that memory: ground covered this long ago counts half, seconds. 300 s:
    /// several legs, so a search does not double back onto ground it just left.
    #[serde(default = "search_memory_half_life_s")]
    pub search_memory_half_life_s: f64,
    /// **LEADS-PAY** (`step::rove`, [`crate::light`]): a heuristic body wanting food that
    /// has steered by leads — food in view, a scent's gradient, a still light — for this
    /// many of its body lengths at cruise (`lead_give_up_bl / cruise_body_lengths_per_s`
    /// seconds of leading, summed) since its last taste gives the lead up: a still light or
    /// a scent's source is marked "no reward here" for the light's `mark_s`, and its own
    /// heuristic's lead becomes one search leg away. A taste, or the latch letting go,
    /// starts the count over. 150: half again the longest lead a sense reaches (a juvenile
    /// bellwing smells nectar about 100 of its lengths off), about 19 s for a bellwing
    /// and 150 s for a 1-length-a-second walker. 0 turns it off.
    #[serde(default = "lead_give_up_bl")]
    pub lead_give_up_bl: f64,
}

fn search_patience_s() -> f64 {
    30.0
}
fn search_leg_bl() -> f64 {
    12.0
}
fn search_cell_bl() -> f64 {
    2.0
}
fn search_memory_half_life_s() -> f64 {
    300.0
}
fn lead_give_up_bl() -> f64 {
    150.0
}

fn way_on_m() -> f64 {
    4.0
}

fn give_up_fraction() -> f64 {
    0.5
}
fn give_up_min_s() -> f64 {
    20.0
}
fn give_up_window_s() -> f64 {
    10.0
}
fn give_up_shun_s() -> f64 {
    180.0
}
fn give_up_zone_bl() -> f64 {
    2.0
}
fn give_up_memory_s() -> f64 {
    600.0
}
fn give_up_defence_weight() -> f64 {
    1.0
}
fn give_up_leave_s() -> f64 {
    3.0
}

fn press_replan_s() -> f64 {
    3.0
}
fn press_shun_s() -> f64 {
    60.0
}
fn route_refresh_s() -> f64 {
    60.0
}
fn route_water_every_s() -> f64 {
    1.0
}
fn route_detour() -> f64 {
    2.0
}

fn stay_forward() -> f64 {
    0.0
}
fn turn_back_samples() -> u32 {
    2
}
fn capgnawer_stay_worth() -> f64 {
    0.25
}

fn bw_altitude() -> f64 {
    0.4
}
fn bw_gain() -> f64 {
    4.0
}
fn bw_bloom_gate() -> f64 {
    0.02
}
fn bw_bloom_near() -> f64 {
    0.6
}
fn bw_gaze() -> f64 {
    0.8
}
fn bw_wander_forward() -> f64 {
    0.7
}
fn bw_roost_ceiling() -> f64 {
    0.4
}

impl Default for TeacherConfig {
    fn default() -> TeacherConfig {
        TeacherConfig {
            motor_refused: 0.5,
            escape_samples: 3,
            escape_creep: 0.3,
            flat_clear: 9.0 / 15.0,
            half_ray: 0.5 / 15.0,
            drop_proximity: 0.55,
            wander_hold_min: 8,
            wander_hold_max: 24,
            wander_turn_samples_min: 1,
            wander_turn_samples_max: 4,
            wander_turn: 0.8,
            feed_gate: 0.02,
            blocked_forward: 0.1,
            chem_response_gate: 0.02,
            chem_trend_gate: 0.05,
            blind_turn: 0.8,
            browser_sector_gate: 0.02,
            browser_gaze_turn: 0.8,
            browser_wander_turn: 0.6,
            browser_wander_flip: 3,
            strike_proximity: 0.45,
            stalk: 0.07,
            near_crown: 0.6,
            wait_samples: 240,
            leave_samples: 20,
            ambush_face_turn: 0.4,
            ambush_leave_turn: 0.2,
            ambush_gaze_turn: 0.8,
            ambush_wander_turn: 0.4,
            ambush_wander_flip: 8,
            bellwing_cruise_altitude: bw_altitude(),
            bellwing_altitude_gain: bw_gain(),
            bellwing_bloom_gate: bw_bloom_gate(),
            bellwing_bloom_near: bw_bloom_near(),
            bellwing_gaze_turn: bw_gaze(),
            bellwing_wander_forward: bw_wander_forward(),
            bellwing_roost_ceiling: bw_roost_ceiling(),
            forage_stay_forward: stay_forward(),
            forage_turn_back_samples: turn_back_samples(),
            capgnawer_stay_worth: capgnawer_stay_worth(),
            press_replan_s: press_replan_s(),
            press_shun_s: press_shun_s(),
            route_refresh_s: route_refresh_s(),
            route_water_every_s: route_water_every_s(),
            route_detour: route_detour(),
            way_on_m: way_on_m(),
            give_up_fraction: give_up_fraction(),
            give_up_min_s: give_up_min_s(),
            give_up_window_s: give_up_window_s(),
            give_up_shun_s: give_up_shun_s(),
            give_up_zone_bl: give_up_zone_bl(),
            give_up_leave_s: give_up_leave_s(),
            give_up_memory_s: give_up_memory_s(),
            give_up_defence_weight: give_up_defence_weight(),
            search_patience_s: search_patience_s(),
            search_leg_bl: search_leg_bl(),
            search_cell_bl: search_cell_bl(),
            search_memory_half_life_s: search_memory_half_life_s(),
            lead_give_up_bl: lead_give_up_bl(),
        }
    }
}

/// How a fresh world is founded: the stores a founder arrives with, the litter laid under
/// the shredders and the acceptance bar (`cubarium_voxel_sim::habitat`'s seeder). The
/// founder **counts** are each lineage's own
/// [`crate::FounderPhysiology::founding_count`] ([`crate::FaunaConfig::founder_counts`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
// A knob a saved or authored config lacks takes its default (SAVE-EXTENSIBLE).
#[serde(default)]
pub struct FoundingConfig {
    /// A seeded founder arrives at this fraction of its adult body (`StartingStores`).
    pub arrival_body: f64,
    /// A seeded founder arrives with this fraction of its reserve cap.
    pub arrival_reserve: f64,
    /// **The stomach a founder arrives with**, a fraction of its stomach capacity `K`
    /// ([`crate::Gut::capacity`]) of its lineage's first food. Founders arrive fed, as
    /// with the reserve (founding fix, 2026-10-08): at the old `s0 · K` every founder sat
    /// on its appetite floor and opened with an eating bout at t = 0, so the founded
    /// Veilhound pack hunted in minute 1. 1.0: full.
    #[serde(default = "default_arrival_stomach")]
    pub arrival_stomach: f64,
    /// Leaf litter laid under each seeded littershredder, organic units.
    pub starter_litter_organic: f64,
    /// Mineral share of that litter, fraction of organic.
    pub starter_litter_mineral_fraction: f64,
    /// Retained energy density of that litter, energy per organic unit.
    pub starter_litter_energy_density: f64,
    /// The acceptance bar: a lineage's component must hold at least this many
    /// founder-hours of adult basal upkeep in reachable edible stock for every founder
    /// placed in it (decisions §8), hours.
    pub accept_founder_hours: f64,
    /// Founders go only where the disc, this much wider than the body's footprint, clears
    /// its headroom at a face and between faces, in the largest such component
    /// (`encounter::founding_faces`), metres. A slack against corridors exactly as wide
    /// as the body, which the live body passes only on its exact centre line.
    #[serde(default = "default_clearance_margin_m")]
    pub clearance_margin_m: f64,
    /// **The founding table's land area**, square metres: the dry support-face area the
    /// lineages' `founding_count`s are written for. When positive, a founding scales every
    /// lineage's count (and each plant species' founder cap) by the world's own dry
    /// support area over this, so a smaller or larger map keeps the table's densities; a
    /// lineage asked for at all keeps at least one. Zero, the default, takes the counts as
    /// they are written. A map leaves a lineage out with `founding_count = 0`, never by
    /// letting its placement fail (scenario maps, 2026-10-04).
    #[serde(default)]
    pub reference_land_m2: f64,
    /// **Arrival by capacity** ([`ArrivalConfig`], Wrysk 2026-12-03, `design/ecology-balance.md`,
    /// "Populations and carrying capacity"):
    /// whether the animal lineages are placed at founding or arrive when the level below
    /// can carry their smallest viable group.
    #[serde(default)]
    pub arrival: ArrivalConfig,
}

/// **How the animal lineages enter a fresh world** ([`ArrivalConfig::mode`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrivalMode {
    /// **Arrival by capacity** (the default): no animal lineage is placed at founding.
    /// Each waits on a pending roster with its smallest viable group, and arrives when the
    /// level below can carry that group (`cubarium_voxel_sim::arrival`).
    #[default]
    ByCapacity,
    /// **Everything at founding**, as before arrival by capacity: every lineage's founders
    /// are placed when the world is founded. The rate probe, tests and study tools that
    /// need animals at minute 0 select this by name (`fauna.founding.arrival.mode =
    /// "at_founding"`).
    AtFounding,
}

/// **Arrival by capacity** (Wrysk, 2026-12-03: "arrival by capacity sounds fine"; the
/// arithmetic is `design/7_Research/food-pyramid-2026-12-03.md`). Once every
/// `check_days` world days the live world is read: a plant-eater is ready when
/// `plant_take_share` of the yearly production of the foods it reaches (metered over the
/// last check interval) covers what its group must take, a hunter when `hunter_take_share`
/// of its prey's yearly yield covers its group's need. A lineage ready for `sustain_days`
/// arrives, fed, by the founding's own placement; after that it grows only by breeding.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArrivalConfig {
    /// At founding, or by capacity (the default).
    pub mode: ArrivalMode,
    /// The share of its foods' yearly production a plant-eating lineage's group may take.
    pub plant_take_share: f64,
    /// Fraction of yearly photosynthetic leaf production available to a rimling founding group.
    pub rimling_take_share: f64,
    /// Dry kg of leaf eaten per rimling that reaches adulthood, including juvenile losses.
    pub rimling_leaf_per_emergence: f64,
    /// Fraction of founding eggs or young expected to reach adulthood for the arrival budget.
    pub rimling_emergence_share: f64,
    /// World days per rimling generation in the arrival budget.
    pub rimling_generation_days: f64,
    /// Most founding eggs sown in one damp soil face.
    pub rimling_eggs_per_host: u32,
    /// Most young placed under the leaves at one founding host.
    pub rimling_young_per_host: u32,
    /// Dry kg of yearly upkeep and movement per adult skewgaze in the arrival budget.
    pub skewgaze_spend_kg_yr: f64,
    /// Dry kg kept by a chick to cover the growth and upkeep needed to fledge.
    pub skewgaze_fledgling_kg: f64,
    /// Fraction of the skewgaze's adult spend budgeted against rimlings; chicks eat rimlings.
    pub skewgaze_rimling_share: f64,
    /// The share of its prey's yearly yield a hunting lineage's group may take.
    pub hunter_take_share: f64,
    /// World days a lineage must stay ready, check after check, before its group arrives.
    pub sustain_days: f64,
    /// World days between readiness checks; production is metered over each interval.
    pub check_days: f64,
    /// A lineage that has arrived and died out goes back on the pending roster (off: it
    /// stays gone).
    pub rearrive: bool,
    /// **How many arrive** (ARRIVAL-3): on, the group that arrives is what the arriving
    /// check's supply carries at the take share, `floor(supply / need of one unit)`, no
    /// fewer than `arrival_group` and no more than the founding count the world would have
    /// placed (scaled by land unless founded per world). Off: exactly `arrival_group`.
    pub fill: bool,
    /// The share of its reserve cap a prey carcass carries beyond its body, for the prey
    /// yield a hunter's readiness reads (the pyramid tool's `carcass_reserve`).
    pub carcass_reserve: f64,
}

impl Default for ArrivalConfig {
    fn default() -> ArrivalConfig {
        ArrivalConfig {
            mode: ArrivalMode::ByCapacity,
            plant_take_share: 0.20,
            rimling_take_share: 0.02,
            rimling_leaf_per_emergence: 0.0015,
            rimling_emergence_share: 0.5,
            rimling_generation_days: 6.0,
            rimling_eggs_per_host: 30,
            rimling_young_per_host: 20,
            skewgaze_spend_kg_yr: 0.134,
            skewgaze_fledgling_kg: 0.040,
            skewgaze_rimling_share: 0.75,
            hunter_take_share: 0.25,
            sustain_days: 1.0,
            check_days: 1.0,
            rearrive: false,
            fill: true,
            carcass_reserve: 0.5,
        }
    }
}

impl ArrivalConfig {
    /// Whether the animal lineages arrive by capacity rather than at founding.
    pub fn by_capacity(&self) -> bool {
        self.mode == ArrivalMode::ByCapacity
    }
}

fn default_arrival_stomach() -> f64 {
    FoundingConfig::default().arrival_stomach
}

fn default_clearance_margin_m() -> f64 {
    FoundingConfig::default().clearance_margin_m
}

impl Default for FoundingConfig {
    fn default() -> FoundingConfig {
        FoundingConfig {
            arrival_body: 1.0,
            // Night survival 1a (2026-10-02): founders arrive full, so each enters its
            // first sleep at f0 = 1 (was 0.5).
            arrival_reserve: 1.0,
            arrival_stomach: 1.0,
            // ECO-C1 (1 org = 1 kg dry): ~0.5× a 0.12 kg adult littershredder body
            // (~3 hours of basal upkeep), keeping the pre-kg 0.5-body founding margin.
            starter_litter_organic: 0.06,
            starter_litter_mineral_fraction: 0.02,
            starter_litter_energy_density: 2.0,
            // ECO-C4a: restored to 0.05 real hours (~3 real min = 0.25 world days of adult upkeep
            // per founder) now that fresh worlds seed realistic starting plant cover instead of
            // ~1% pioneer clumps.
            accept_founder_hours: 0.05,
            clearance_margin_m: 0.03,
            reference_land_m2: 0.0,
            arrival: ArrivalConfig::default(),
        }
    }
}

/// **The lanternjaw's patrol** (the detritus web D2,
/// `design/lanternjaw-detritus-web-proposal-2026-10-05.md` §3.2 with Astra's corrections in
/// `design/7_Research/astra-detritus-web-review-2026-10-05.md`): a mobile sit-and-wait
/// hunter of small ground prey. It walks between patches its prey's food marks, waits
/// still on each with the lure lit, leaves a fruitless one and remembers it, turns to prey
/// tremor, and attacks the prey it meets often more readily than the prey it meets rarely.
/// Every number is a plausible starting value, untuned ([`crate::hunt`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
// A knob a saved or authored config lacks takes its default (SAVE-EXTENSIBLE).
#[serde(default)]
pub struct HuntConfig {
    /// The patrol on. Off, the lanternjaw's heuristic is the P1 crown-seeking ambush
    /// ([`crate::LanternjawAmbush`]) unchanged: the baseline arm.
    pub patrol: bool,
    /// How far around itself a patroller reads its prey's food (litter, film, caps, crowns,
    /// blooms) to choose the next patch, metres. It stands for the reach of the cue fields
    /// it follows; a world query, not a sense in its manifest. 6 m, ten seconds' walk.
    pub cue_scan_m: f64,
    /// Food cells are pooled into square patches this wide, metres: about one prey's
    /// feeding spot plus a strike's reach. 1 m.
    pub patch_m: f64,
    /// The nearest a next patch may be, metres: beyond its own tremor range, so a new patch
    /// is new ground. 1.5 m.
    pub patch_min_hop_m: f64,
    /// It has arrived on a patch within this of its centre, metres. 0.4 m.
    pub patch_arrive_m: f64,
    /// How long it waits still on a patch before leaving it as fruitless, seconds (the
    /// proposal's 20–30 s, against the ambush's minute). 25 s.
    pub patch_wait_s: f64,
    /// A walk to a patch is given up after this long, and the patch is remembered as
    /// fruitless (it could not get there), seconds. 60 s.
    pub patrol_give_up_s: f64,
    /// How long a fruitless patch is avoided, seconds: a quarter of a world day. 1,800 s.
    pub fruitless_memory_s: f64,
    /// A patch whose centre is within this of a remembered fruitless one is that one,
    /// metres. 1 m.
    pub fruitless_radius_m: f64,
    /// The share of patch choices made uniformly among the open patches instead of by its
    /// search image (exploration: a food cue marks habitat, not prey). 0.2.
    pub patrol_explore: f64,
    /// How far it sees a prey body, metres, ahead of it and not hidden (the interim cone's
    /// 2 m range). 2 m.
    pub sight_m: f64,
    /// **The tremor sense** (predation §2.2, two channels): the faintest prey tremor,
    /// `left + right` over size-eligible prey within the tremor radius, that turns it toward
    /// the louder side, in the tremor's own units. 0.003: a walking ripple-snail at the
    /// tremor radius.
    pub tremor_turn: f64,
    /// **The search image's memory**: the e-fold time of its encounter memory per prey
    /// lineage, seconds. Shorter than a prey's crash, so the image follows a collapse within
    /// the night it happens: a night on the 120-minute day is about 40 minutes, and the small
    /// prey crashed on `patch-hunters` within one (2026-10-05). 600 s, a quarter of a night.
    /// (D2 had the proposal's one world day, 7,200 s.)
    pub search_memory_s: f64,
    /// **Switching on encounter share** (the detritus web D2b). On, the attack preference
    /// for a lineage is its share of the recent eligible encounters relative to the most
    /// met lineage's, raised to [`HuntConfig::switch_exponent`] ([`crate::attack_preference`]):
    /// a lineage that turns rare among the prey it meets is passed over even when met. Off,
    /// D2's rule on absolute contact over the exploration floor (`attack_half_s`,
    /// `attack_explore`). Off by default (2026-10-05, Wrysk: a generalist hunter is
    /// opportunistic, not loyal to a species; the 2 h arms showed no measurable refuge from
    /// switching): with `attack_explore` 1 it takes whatever profitable prey it meets.
    pub share_switching: bool,
    /// **The switching exponent** `γ` (share switching): the preference is the relative
    /// encounter share to this power. Above 1 the preference falls faster than the share (a
    /// type III response in the prey's relative abundance, Murdoch's switching); 1 is
    /// proportional, no switching. 2.
    pub switch_exponent: f64,
    /// **The naive hunter's expectation** (share switching): seconds of contact credited to
    /// every lineage on its list before the shares are taken. With little met lately every
    /// lineage stays near an equal share, so a hunter in a lean spell takes whatever it
    /// meets (its exploration); once one lineage dominates its recent encounters, this fades
    /// and a rare lineage's preference goes toward 0 — no floor. 15 s.
    pub attack_prior_s: f64,
    /// (D2's rule, share switching off.) The encounter memory, in seconds of contact, at
    /// which its attack preference for a lineage is halfway between `attack_explore` and 1.
    /// 60 s.
    pub attack_half_s: f64,
    /// (D2's rule, share switching off.) The attack preference for a prey it has not met
    /// lately: the floor. 1, opportunistic: every listed prey at full preference, so the
    /// attack chance is its [`crate::profitability`] alone and the search image changes
    /// nothing. (D2 had 0.15.)
    pub attack_explore: f64,
    /// One attack decision on one prey stands this long, seconds, so a prey it declined is
    /// not re-drawn every sample. 20 s.
    pub attack_decision_s: f64,
    /// **Strike only what it chose** (D2b). On, a patroller's strike capsule takes only a
    /// prey its attack choice accepts this decision window (the same draw the patrol makes),
    /// so a prey it passes over is not struck because it stood in reach while the hunter
    /// went for another. Off (the default, opportunistic), any size-eligible prey in the
    /// capsule, as D2 did.
    pub strike_chosen_only: bool,
    /// **The jaw ready in ambush** (LJ-HUNT). On, a patroller waiting still on its patch holds
    /// `feed`, as it does while engaged, so a size-eligible prey that walks or flies into its
    /// strike capsule is struck there (an ambush predator's strike), by the capsule's rule
    /// and [`HuntConfig::strike_chosen_only`]. Off, main's rule: it strikes only a prey its
    /// patrol has engaged — seen ahead and accepted — and a prey that wanders into reach while
    /// it waits, or one drawn to its lure, unseen, is let go.
    pub wait_strikes: bool,
    /// **The lunge sweeps its band** (LJ-HUNT). On, a lanternjaw's lunge contact test takes the
    /// jaw band from the height the lunge began at to the one it ends at, so a lunge that steps
    /// down a ledge (the terraced ground does, a voxel at a time) still meets the prey it was
    /// aimed at — a bellwing hovering at its lure's height. Off, main's rule: the band where the
    /// lunge ends only. Other hunters keep main's rule.
    pub lunge_sweeps_band: bool,
    /// **Eat the kill first** (HUNTER-MEAL, Astra's open questions §3). On, a hungry hunter
    /// (the lanternjaw's patrol, and a Veilhound between its pack's hunts) with a usable
    /// carcass — carrion under the plant layer's carcass record — that it can walk to within
    /// [`HuntConfig::carcass_scan_m`] goes to it and eats until its stomach is full or the
    /// carcass is gone, taking no new prey on the way; and a hunter whose mouth is over a
    /// usable carcass eats it instead of striking a prey in its capsule. Off, main's rule:
    /// a carcass is eaten only where the mouth already tastes it, and a strike wins over it.
    pub meal_first: bool,
    /// How far a hungry hunter looks for a usable carcass to eat (its own kill's or any
    /// other's), metres, from its centre to the carcass's face. 3 m: a lunge and a turn
    /// past the 2 m it sees.
    pub carcass_scan_m: f64,
    /// **Reachable destinations only** (HUNTER-MEAL). On, the patrol's next patch and a
    /// carcass to eat are chosen only among places on the hunter's walking route graph
    /// (the Veilhound's chase graph: faces its adult disc stands clear on, joined within
    /// its mutual step where the disc passes, walls for a climber) within the route steps
    /// it walks before [`HuntConfig::patrol_give_up_s`]; and it walks there along the graph
    /// where the straight line is not walkable. Off, main's rule: squares by horizontal
    /// distance, walked straight at.
    pub reachable_only: bool,
    /// Not read since ROUTE-GRAPH (2026-10-18): the walking route graph is kept current
    /// ([`crate::Fauna::routes`]) instead of being rebuilt after this many seconds. Kept so
    /// the configs that name it load. 60.
    pub route_refresh_s: f64,
    /// **Kills raise a place's appeal** (HUNTER-MEAL): a kill marks its place productive in
    /// the killer's memory for this long, seconds, and the patrol's choice favours it (and
    /// no longer holds it fruitless). 1,800 s, the fruitless memory's.
    pub success_memory_s: f64,
    /// A patch within [`HuntConfig::fruitless_radius_m`] of a remembered productive place
    /// scores `1 + success_boost` times its food cue. 1: twice as appealing. Exploration
    /// ([`HuntConfig::patrol_explore`]) still draws uniformly among the open patches.
    pub success_boost: f64,
    /// **Scent in the patch choice** (S2, review §4 item 3): the scent of the channels its
    /// prey lay ([`crate::perception::prey_channels`]: the lanternjaw's small-prey channel)
    /// on a square's food faces is one more cue, scaled to its best square like the food
    /// cues and weighted by this, so a boom's scent draws it. 0 reads no scent. 1.
    #[serde(default = "patch_scent_weight")]
    pub patch_scent_weight: f64,
    /// **Follow the carrion scent** (SCENT-CARRION, Wrysk 2026-10-22: "definitely connect the
    /// smell sense"). On, a hungry hunter that eats carrion and smells
    /// ([`crate::perception::follows_carrion`]) reads the carrion channel the ground's carrion
    /// lays: a Veilhound off a hunt, with no usable carcass in its carcass scan, walks up the
    /// carrion gradient it smells (at its `smell_min` or above) until its scan finds the
    /// carcass, as it would go to one it knows (a carcass before a new hunt); a patrolling
    /// lanternjaw counts it among its patch cues ([`HuntConfig::patch_scent_weight`]). Off,
    /// main's rule: no rule reads the carrion channel. A switch.
    pub carrion_scent: bool,
    /// A carrion trail (SCENT-CARRION) that has not brought its scan to a carcass after this
    /// long is given up and its place remembered fruitless for
    /// [`HuntConfig::fruitless_memory_s`] (a smell it cannot reach: a carcass up a ledge, or
    /// carrion under its carcass record's cut-off, which no mouth takes), seconds. 60 s, the
    /// patrol's give-up: a full carcass is smelled from ~17 m, about 15 s at a Veilhound's cruise.
    pub carrion_trail_give_up_s: f64,
    /// A given-up carrion trail is not taken again while the hunter, or the point it would step
    /// to, is within this of where it gave up, metres. 3 m, the carcass scan: closer, the scan
    /// would have found what it smelled.
    pub carrion_trail_shun_m: f64,
}

fn patch_scent_weight() -> f64 {
    HuntConfig::default().patch_scent_weight
}

impl Default for HuntConfig {
    fn default() -> HuntConfig {
        HuntConfig {
            patrol: true,
            cue_scan_m: 6.0,
            patch_m: 1.0,
            patch_min_hop_m: 1.5,
            patch_arrive_m: 0.4,
            patch_wait_s: 25.0,
            patrol_give_up_s: 60.0,
            fruitless_memory_s: 1800.0,
            fruitless_radius_m: 1.0,
            patrol_explore: 0.2,
            sight_m: 2.0,
            tremor_turn: 0.003,
            search_memory_s: 600.0,
            share_switching: false,
            switch_exponent: 2.0,
            attack_prior_s: 15.0,
            attack_half_s: 60.0,
            attack_explore: 1.0,
            attack_decision_s: 20.0,
            strike_chosen_only: false,
            wait_strikes: true,
            lunge_sweeps_band: true,
            meal_first: true,
            carcass_scan_m: 3.0,
            reachable_only: true,
            route_refresh_s: 60.0,
            success_memory_s: 1800.0,
            success_boost: 1.0,
            patch_scent_weight: 1.0,
            carrion_scent: true,
            carrion_trail_give_up_s: 60.0,
            carrion_trail_shun_m: 3.0,
        }
    }
}

/// **The perception core's knobs** (SENSES-CORE, S1; `design/7_Research/senses-review-2026-10-06.md`
/// §3): how often and how widely the pairwise senses (sight, hearing, tremor) look, the one
/// terrain ray's occlusion, hearing's emission rule and the pursuit's memory. Per-lineage
/// ranges are each lineage's [`crate::SenseTable`]. Every number a plausible start, untuned.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerceptionConfig {
    /// Remote sensing (sight, hearing and the tremor mark of a pair) runs this often per
    /// body, Hz: on the ticks where `tick ≡ id (mod TICK_HZ / remote_hz)`, staggered by id.
    /// Contact, the tremor reading and flight run at tick rate. 4 Hz.
    pub remote_hz: f64,
    /// At most this many bodies (prey and threats, nearest first) are weighed per observer
    /// per remote sensing, each with one terrain ray; the nearest of its own lineage besides.
    /// 8.
    pub max_candidates: u32,
    /// The spatial bins bodies are sorted into each tick, metres on a side. 2 m.
    pub bin_m: f64,
    /// Hearing and tremor through terrain (the ray blocked) are multiplied by this; sight
    /// is stopped. 0.25.
    pub occlusion: f64,
    /// Hearing's emission is `speed^speed_exp × length^size_exp` (speed in m/s, length in
    /// m). 1.
    pub hearing_speed_exp: f64,
    /// 1.
    pub hearing_size_exp: f64,
    /// Received loudness is emission over the distance, read as at least this, metres.
    /// 0.5.
    pub hearing_near_m: f64,
    /// **The pursuit's memory**: a body not sensed again within this long is given up, and
    /// a pursuit walks to its last-known point until then, seconds. 10 s.
    pub give_up_s: f64,
    /// Seconds until a last-used roost, water, den or nest fades to zero without a
    /// visit. Linear freshness; 0 disables recall. Ten minutes allows return trips
    /// while forgetting abandoned homes; a plausible untuned start.
    pub place_memory_fade_s: f64,
    /// **A visible limp** (CONTRACTS, behaviour-AI §2.1): a body seen with a wound at or over
    /// this reads lame on a sight track. A placeholder: a third of a death, where a grown
    /// hound bitten once (0.36) limps.
    pub lame_wound: f64,
}

impl Default for PerceptionConfig {
    fn default() -> PerceptionConfig {
        PerceptionConfig {
            remote_hz: 4.0,
            max_candidates: 8,
            bin_m: 2.0,
            occlusion: 0.25,
            hearing_speed_exp: 1.0,
            hearing_size_exp: 1.0,
            hearing_near_m: 0.5,
            give_up_s: 10.0,
            place_memory_fade_s: 600.0,
            lame_wound: 0.3,
        }
    }
}

impl PerceptionConfig {
    /// Ticks between a body's remote sensings, at least one.
    pub fn stagger_ticks(&self) -> u64 {
        if self.remote_hz.is_finite() && self.remote_hz > 0.0 {
            (f64::from(crate::TICK_HZ) / self.remote_hz).round().max(1.0) as u64
        } else {
            1
        }
    }
}

/// **The scent field's knobs** (SENSES-CORE, [`crate::scent`]): animals lay scent on the
/// surface where they stand, by mass; carrion by its stock; it decays and spreads only
/// between connected surface cells.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScentConfig {
    /// The field's cell, metres on a side (rounded to whole voxels): surface faces in one
    /// cell's columns that connect are one node. 0.5 m.
    pub cell_m: f64,
    /// Scent's half-life, seconds. 60 s.
    pub half_life_s: f64,
    /// The share of a node's difference to its neighbours mixed in per update (every
    /// 0.5 s), at most 1. 0.5.
    pub diffuse_fraction: f64,
    /// Levels below this are dropped after an update. 1e-6.
    pub threshold: f64,
    /// A standing body lays this much per unit of its organic matter per second. 1.
    pub deposit_per_s: f64,
    /// Carrion lays this much per unit of its stock per second. 1.
    pub carrion_per_s: f64,
    /// Two neighbouring surface faces connect when their heights differ by at most this,
    /// metres, with open air over the lower face up to the higher (a ledge connects, a
    /// wall does not). 0.5 m.
    pub step_m: f64,
    /// **The nectar plume** (S3, NECTAR-SCENT): a flower holding [`ScentConfig::nectar_full`]
    /// nectar units gives off this much a second at its bloom, and
    /// any flower (a bloomcrown's head, a latticevine face in flower) in proportion to the
    /// nectar it holds, in the air around it ([`crate::scent::nectar_plume`]). 2.25 (an adult
    /// frondgrazer's organic matter at `deposit_per_s`, so the smell floors' calibration
    /// reads in metres).
    pub nectar_per_s: f64,
    /// Nectar units held by a full flower: its scent rate is `nectar_per_s` times
    /// its nectar divided by this reference. When not positive, every flower gives
    /// the full rate. 0.02, the bloomcrown's first nectar capacity: a fixed unit, so
    /// smell and near-IR per unit of nectar stay what they were when a plant's cap moves
    /// (POLLINATION, 2026-10-22: the bloomcrown's cap went to 0.005 and its flower reads at
    /// a quarter, as the lanternberry's does).
    pub nectar_full: f64,
}

impl Default for ScentConfig {
    fn default() -> ScentConfig {
        ScentConfig {
            cell_m: 0.5,
            half_life_s: 60.0,
            diffuse_fraction: 0.5,
            threshold: 1e-6,
            deposit_per_s: 1.0,
            // ECO-C1 (1 org = 1 kg dry): a carcass carries much stronger odour than a living body
            // of equal kg, so a 5-7 kg kill is smelled past a hunter's direct scan and around walls.
            carrion_per_s: 30.0,
            step_m: 0.5,
            nectar_per_s: 2.25,
            // ECO-C1 (1 org = 1 kg dry): a full bloomcrown/vine flower holds ~2e-4 kg dry nectar.
            nectar_full: 0.0002,
        }
    }
}

/// **Light and the bright things** (S3 LIGHT AND FLIGHT; `design/7_Research/senses-review-2026-10-06.md`
/// §1, §2 and §5 S3, [`crate::light`]): the beacons' brightness, the photoreceptor's falloff,
/// the lanternjaw's lure point, the inspection of a beacon and the failed-visit mark. Ranges
/// and floors are each lineage's [`crate::SenseTable`]. Every number a plausible start, untuned.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightConfig {
    /// A nectar flower's brightness (its near-IR) per unit of the light falling on it (`sky ×
    /// daylight` at its head), full of nectar: a reflector, dark at night. 1.
    pub flower_reflectance: f64,
    /// **Nectar is near-IR reflective** (Wrysk 2026-10-09: "nectar can be made 'IR
    /// reflective'. thats fairly sound actually"): the share of a full flower's reflectance
    /// that is its nectar's. A flower's reflectance is `flower_reflectance · (1 − this +
    /// this · fill)`, `fill` its nectar over a full flower's (`scent.nectar_full`, at most 1),
    /// so a drained flower is dimmer — an honest signal — and a full one is as bright as
    /// before. 0: nectar changes nothing. 0.5, a plausible start, untuned.
    pub nectar_nir_share: f64,
    /// A glowcap's own light, in the same units (it needs no light to be seen). 0.3.
    pub glowcap_emission: f64,
    /// A fully lit lure's own light (its cyan). 1.
    pub lure_emission: f64,
    /// **The lure mimics a flower** (BELLWING, Wrysk 2026-10-06: "make lure mimic flowers"):
    /// a fully lit lure also emits near-IR, this × a flower's reflectance (`flower_reflectance`) —
    /// what a flower in full light shows. A body with the `nir` channel sees the lure's near-IR and
    /// its cyan together and reads it as the **near-IR class** (a flower): its learned near-IR
    /// expectation draws it; a visit that finds no nectar is a failed near-IR visit. A body
    /// without near-IR sees the cyan alone (the cyan class, as before). 0: no near-IR, the lure is
    /// cyan to every eye. 1: aggressive mimicry matches its model's signal (Photuris
    /// fireflies copy the prey species' flash code, Lloyd 1965; bolas spiders the moth's
    /// sex pheromone, Eberhard 1977; the anglerfish's lure is light alone).
    #[serde(alias = "lure_uv")]
    pub lure_nir: f64,
    /// **The lure's scent** (BELLWING): a lit lure lays this × a flower's nectar scent
    /// (`fauna.scent.nectar_per_s`) on the face its lanternjaw stands on, × its lit fraction,
    /// so a flyer that smells nectar is led toward it as toward a flower (bolas spiders lure
    /// moths by scent alone, Eberhard 1977). 0: light alone. 1: a flower's: the BELLWING
    /// probe found light alone never reaches an awake bellwing — lit lures and awake
    /// bellwings overlap only at dusk, and in two seeds' dusks no pair came within the
    /// bellwing's 4 m light range (74 of 253 s within 10 m).
    pub lure_scent: f64,
    /// A beacon is seen by its **contrast**: its brightness over the light around it (`sky ×
    /// daylight` where it is) plus this floor, the darkest background. 0.05.
    pub background_floor: f64,
    /// The received level is the contrast × `1 / (1 + (d / half_m)²)`, metres. 1 m.
    pub half_m: f64,
    /// The lure hangs this far over the lanternjaw's standing surface, × its body height —
    /// inside its jaw band — at the middle of its strike capsule. 0.4.
    pub lure_height_fraction: f64,
    /// A body this close (horizontally, metres) to a beacon is **inspecting** it. 0.25 m.
    pub visit_m: f64,
    /// An inspection that brings no meal within this long fails, seconds. 3 s.
    pub visit_s: f64,
    /// **The left visit** (FINDINGS-FIX): an open inspection whose body has flown farther
    /// than `visit_m` + this (horizontally, metres) from its beacon is closed as failed
    /// (marked, counted, its class taught 0), so a later sip elsewhere cannot credit it.
    /// 0.5 m.
    pub visit_leave_m: f64,
    /// **The failed-visit mark**: a failed inspection marks the place "no reward here" for
    /// this long, seconds; a marked beacon is not approached until it decays. 120 s.
    pub mark_s: f64,
    /// A mark covers beacons within this of its centre, metres. 0.5 m.
    pub mark_radius_m: f64,
    /// A flyer approaching a beacon climbs or drops toward its height at this lift per metre
    /// of difference (clamped to ±1). 4 per m.
    pub lift_per_m: f64,
    /// Inside this (horizontally, metres) of the beacon, a flyer slows to `near_forward`. 1 m.
    pub near_m: f64,
    /// A flyer's forward effort near a beacon. 0.3.
    pub near_forward: f64,
    /// **The glow's pull without scent** (D2): a hungry ground body with a light sense is
    /// drawn to a still cyan light only while its food chemistry — the response its `Chem`
    /// reads, `cue / (cue + chem_saturation)`, of the capgnawer's fungal field at its receptor
    /// — is below this. 0.05.
    pub glow_scent_gate: f64,
    /// **Which light pays** (S3b, [`crate::light`] "Learning"): a flyer with a light sense
    /// keeps a reward expectation per beacon class — near-IR (flowers) and cyan (glowcaps, lures)
    /// — and is drawn to a still beacon by its level × its class's expectation. Off: by its
    /// level alone (S3). A switch, no registry row. On.
    pub learn: bool,
    /// **The lure entrances** (LJ-HUNT, Wrysk 2026-10-10: "a lured bellwing doesn't react").
    /// On, a flyer drawn to a lure ([`crate::light`]'s `drawn_to_lure`) sees no loom in a lit
    /// lanternjaw, nor in a strike begun on it while it was lured ([`crate::Strike::lure`]),
    /// and that lure moving (the lunge) stays the still light it follows instead of turning
    /// into a moving light that repels: the looming shadow and the moving light repel it from
    /// everything else, but not from the jaw behind the light it is inspecting. Off, main's
    /// rule: the lunge at a lured bellwing looms and its lure repels like any other, and it
    /// climbs out of the capsule before the jaw arrives. A switch, no registry row. On.
    pub lure_masks_loom: bool,
    /// The **innate** expectation (a probability of reward, `0..=1`) of a near-IR reflector: what
    /// a naive body expects, and what a learned one relaxes back to. 0.5: either colour may pay
    /// (pollinators come with a colour bias but are drawn to both; Giurfa et al. 1995).
    #[serde(alias = "uv_innate")]
    pub nir_innate: f64,
    /// The innate expectation of a cyan emitter. 0.12 (FLOWER-FRUIT, Wrysk 2026-10-09: a
    /// bellwing mistakes a glowcap only when it is close and only if it has not made that
    /// mistake recently): under `expect_min / (1 − learn_rate)`, so one failed cyan visit
    /// puts the class under `expect_min` and the bellwing passes glowcaps by until the
    /// offset relaxes over `forget_s`; how close is the lineage's `senses.cyan_m`. It was
    /// 0.5, like near-IR. (The lure is a flower, near-IR, to a near-IR eye.)
    pub cyan_innate: f64,
    /// Each outcome moves its class's expectation this fraction of the way to it: 1 after a
    /// sip, 0 after a failed visit (Rescorla–Wagner). 0.3: bees and bumblebees learn a
    /// colour–reward pairing within a few visits (Menzel 1985; Dukas & Real 1991).
    pub learn_rate: f64,
    /// A learned expectation relaxes back toward innate with this time constant, seconds
    /// (the offset shrinks by e each `forget_s`). 3600 s: half the 2 h world day — a colour
    /// memory that lasts days at life scale (Menzel 1999), compressed like the day.
    pub forget_s: f64,
    /// A still beacon whose class is expected to pay less than this is not approached at all.
    /// 0.1.
    pub expect_min: f64,
    /// **Looming is an approach** (S3b): a moving body within `loom_m` looms only while it
    /// closes in fast enough to reach the eye within this, seconds — distance over closing
    /// speed, the time-to-contact an insect's looming detector reads (Gabbiani et al. 1999;
    /// Card & Dickinson 2008). 0: any moving body within `loom_m` looms (S3). 1 s.
    pub loom_tau_s: f64,
}

impl Default for LightConfig {
    fn default() -> LightConfig {
        LightConfig {
            flower_reflectance: 1.0,
            nectar_nir_share: 0.5,
            glowcap_emission: 0.3,
            lure_emission: 1.0,
            lure_nir: 1.0,
            lure_scent: 1.0,
            background_floor: 0.05,
            half_m: 1.0,
            lure_height_fraction: 0.4,
            visit_m: 0.25,
            visit_s: 3.0,
            visit_leave_m: 0.5,
            mark_s: 120.0,
            mark_radius_m: 0.5,
            lift_per_m: 4.0,
            near_m: 1.0,
            near_forward: 0.3,
            glow_scent_gate: 0.05,
            learn: true,
            lure_masks_loom: true,
            nir_innate: 0.5,
            cyan_innate: 0.12,
            learn_rate: 0.3,
            forget_s: 3600.0,
            expect_min: 0.1,
            loom_tau_s: 1.0,
        }
    }
}

/// **A lineage's social memory** (BONDS stage 1, `fauna.founders.<lineage>.social`): the bond
/// table each body keeps of the others it knows, the pedigree it reads relatedness from, and the
/// identified scent marks it lays on its ground. `None` for a lineage that keeps no bonds; the
/// Veilhound's are [`Social::VEILHOUND`]. Time knobs are in world days
/// ([`LifeConfig::ecological_day_s`]), so they follow the world's day as the pack's times do.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
// A knob a saved or authored config lacks takes its default (SAVE-EXTENSIBLE).
#[serde(default)]
pub struct Social {
    /// The most bodies one remembers, slots: a capacity and the cost bound. 8.
    pub bond_slots: u32,
    /// A sensed relative this near, both calm, counts as time together, metres. 4.
    pub bond_near_m: f64,
    /// Time together that takes a stranger's tie towards `group_level`, world days. 5.
    pub familiar_after_days: f64,
    /// Half-life of a tie while apart, world days. 20.
    pub half_fade_days: f64,
    /// Resting or eating within `bond_near_m` counts this many times plain time together. 2.
    pub together_rest_weight: f64,
    /// Each tick of a food transfer counts this many times time together, on both care ties. 2.
    pub care_weight: f64,
    /// A tie at or above this is no longer a stranger's, strength 0-1. 0.25.
    pub familiar_level: f64,
    /// A dependent young's care tie never reads under this while it is dependent, strength
    /// 0-1. 0.5.
    pub group_level: f64,
    /// A tie faded under this frees its slot, strength 0-1. 0.05.
    pub bond_drop: f64,
    /// The carrier's and the newborn's tie at birth, strength 0-1. 1.
    pub birth_bond: f64,
    /// The newborn's tie with its carrier's mate, strength. 0.5.
    pub birth_bond_others: f64,
    /// Littermates' tie at birth, strength. 0.5.
    pub littermate_bond: f64,
    /// A companion's tie needed to court it, strength. 0.5.
    pub pair_level: f64,
    /// How often an unpaired grown adult weighs its candidates, seconds. 10.
    pub pair_check_s: f64,
    /// A candidate this related or more waits for `kin_patience_days`, relatedness. 0.25.
    pub kin_close_r: f64,
    /// A candidate this related or more is never taken as a mate, relatedness (BONDS-ODOUR,
    /// Wrysk 2026-12-06). 0.5: parent and young and full siblings; wolves avoid such pairings
    /// almost completely.
    pub kin_bar_r: f64,
    /// Kin this related or more is known for life by the pedigree (a known neighbour, never a
    /// stranger), relatedness (BONDS-ODOUR). 0.25: parents, young, siblings, half siblings,
    /// grandparents, aunts and uncles — the family a hound grows up among.
    pub kin_known_r: f64,
    /// Time unpaired as an adult before a close relative is accepted, world days. 10.
    pub kin_patience_days: f64,
    /// A conception needs the mate met within this, world days. 2.
    pub mate_recent_days: f64,
    /// A dependent that met no carer this long follows any grown body of its lineage, world
    /// days. 0.5.
    pub orphan_days: f64,
    /// A den not slept at this long is forgotten, world days. 10.
    pub den_forget_days: f64,
    /// A carrier's gestation makes its den **active** (BONDS-DENS: a den that holds a litter,
    /// the one its packmates converge on) once at most this share of the gestation is left,
    /// fraction (1: from conception). 0.5.
    pub den_term_share: f64,
    /// **Abundance** (BONDS-SECOND, Wrysk 2026-12-05: a second pair breeds "only if theres
    /// really an abundance of food"): a grown hound's tick counts as abundant while its reserve
    /// is at or above this share of its cap and it is not hungry ([`crate::pack::hungry`]),
    /// fraction. Well above the carrier's `pack.breed_reserve_fraction`. 0.85.
    pub abundance_reserve_fraction: f64,
    /// The span abundance is read over, world days: one big meal is not abundance. 2.
    pub abundance_days: f64,
    /// A hound is in abundance when at least this share of the last `abundance_days` was
    /// abundant (the conception hold's reading, [`crate::SurplusWindow`]), fraction; 0 lifts
    /// the gate. 0.8.
    pub abundance_share: f64,
    /// Side of a mark cell, metres (columns; height ignored). 2.
    pub mark_cell_m: f64,
    /// Read-time half-life of a mark, world days. 2.
    pub mark_half_life_days: f64,
    /// A mark counts while its fade is above this fraction. 0.25 (about two half-lives).
    pub mark_fresh: f64,
    /// A body re-marks its own cell no sooner than this, world days. 0.5.
    pub mark_refresh_days: f64,
    /// Founding and arrival place a new group's den at least this far from the dens living
    /// bodies remember, metres. 20.
    pub found_den_spacing_m: f64,
    /// **Pack odour** (BONDS-ODOUR, [`crate::odour`]): two hounds are one pack when their
    /// odours overlap at least this much, fraction. 0.6: above one half, so a hound matches
    /// one pure pack at most, and a newcomer counts once most of its smell is the pack's.
    pub odour_match: f64,
    /// A hound asleep beside sleeping kin moves its odour toward theirs by its sensing
    /// interval over this, world days of sensed sleep (a time constant: it passes
    /// `odour_match` after about 0.9 of it). 3: a few nights' sleep together, ahead of the
    /// five days of time together that make a companion familiar.
    pub odour_take_days: f64,
}

impl Social {
    /// The Veilhound's table (the stage-1 bond plan, 2026-12-04).
    pub const VEILHOUND: Social = Social {
        bond_slots: 8,
        bond_near_m: 4.0,
        familiar_after_days: 5.0,
        half_fade_days: 20.0,
        together_rest_weight: 2.0,
        care_weight: 2.0,
        familiar_level: 0.25,
        group_level: 0.5,
        bond_drop: 0.05,
        birth_bond: 1.0,
        birth_bond_others: 0.5,
        littermate_bond: 0.5,
        pair_level: 0.5,
        pair_check_s: 10.0,
        kin_close_r: 0.25,
        kin_bar_r: 0.5,
        kin_known_r: 0.25,
        kin_patience_days: 10.0,
        mate_recent_days: 2.0,
        orphan_days: 0.5,
        den_forget_days: 10.0,
        den_term_share: 0.5,
        abundance_reserve_fraction: 0.85,
        abundance_days: 2.0,
        abundance_share: 0.8,
        mark_cell_m: 2.0,
        mark_half_life_days: 2.0,
        mark_fresh: 0.25,
        mark_refresh_days: 0.5,
        found_den_spacing_m: 20.0,
        odour_match: 0.6,
        odour_take_days: 3.0,
    };
}

impl Default for Social {
    fn default() -> Social {
        Social::VEILHOUND
    }
}
