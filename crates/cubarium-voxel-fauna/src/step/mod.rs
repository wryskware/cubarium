//! One tick of the animal layer.
//!
//! # Order within a tick, in one place
//!
//! 1. **Terrain.** An animal whose support was dug away falls to support below in its
//!    column; walkers take the drop's wound, perched flyers enter falling flight. A body
//!    still unsupported or buried leaves the world, booked `removed_*_out`, without a corpse.
//! 2. **Maintenance.** `maintenance_per_s · body · dt` of organic matter is respired from
//!    fuel, then reserve, then body (dieback). The energy in it leaves as heat at each
//!    stock's density; tissue mineral is **shed to the gut** by the same fraction. Every
//!    `LifeConfig::gut_void_s` the gut is voided as litter (dung), or held in a bowel by a
//!    lineage with one. Ages
//!    advance here, so `age_ticks` is the number of maintenance payments it has made.
//!    A parasite rider then **takes** from its host (`parasite_take_body_per_day` × its
//!    own body per ecological day, at most what the host bears, by the same pro-rata rule).
//!    Then **growth**: the reserve pays
//!    for new structure at no more than `growth_max_per_s`, scaled by how full it is,
//!    until `body_max`; a rider grown to its detach size, or past what its host bears,
//!    **drops off**.
//! 3. **Cue field.** On due ticks, update emission, decay and diffusion after maintenance
//!    and before any controller samples.
//! 4. **Controllers** — the sampling point, explicit and shared. Every founder whose
//!    controller period is due is sampled from the tick's pre-action state: its
//!    prior-interval feedback is consumed into the observation, its controller (a
//!    diagnostic heuristic or a GRU — interchangeable behind [`crate::Controller`]) is
//!    driven, and the resolved, deadbanded actions are **held** until the next sampling.
//! 5. **Act**, parallel motion then serial feeding in id order: resolve each founder's
//!    held actions — the motor budget is paid on the requested equivalent displacement,
//!    the pose sweeps in bounded sub-steps, and on the due tick one local bite is attempted
//!    through the plant layer's real transfers — then record the interval's feedback. A
//!    glider's whole act runs in the serial pass. A body with no lineage rests. Every bite
//!    is **sated**: it asks at the held feeding effort, takes `E / (E + K)` of that from food
//!    holding `E`, and is bounded by the stomach's room. Food enters the stomach raw;
//!    later digestion stores tissue and fuel, egests the unabsorbed share and respires overflow. A rider does none of this: after the act
//!    it is **carried** to its host's face and pose.
//! 6. **Reproduction.** A clutch whose face is gone or drowned goes to carrion; every
//!    body's surplus counter and refractory move; a gestating frondgrazer pays its
//!    instalment into its escrow and gives birth at term; a littershredder in surplus
//!    lays a clutch on the litter it stands on; and clutches at term hatch, a dormant egg
//!    at dusk only onto a host in reach (parasite hatchlings). Only bodies
//!    that were alive at the start of the tick reproduce, so a newborn cannot itself
//!    breed on the tick it appears.
//! 7. **Death.** Starvation (`body < body_min`) or drowning (standing water over its feet
//!    deeper than its drown depth for its lineage's `drown_after_s`) hands the whole animal back as **carrion** and
//!    books a death. A newborn is a body from the end of its birth tick (ECS-S5: its entity is
//!    spawned at the barrier), so its drying clock, drown count, death check and burrs start
//!    on the next tick.
//!
//! Withdrawals and deposits are the plant layer's between-tick transfers
//! (`cubarium_voxel_flora::step`'s module doc): a bite lowers the foliage the *next* plant
//! tick reads, and a deposit is in the snapshot of the next plant tick's decomposition.
//! This layer therefore steps **after** `Flora::step`, and the whole coupled tick is
//! `World::step`, `Flora::step`, `Fauna::step`.
//!
//! # What is deterministic, and from what
//!
//! Every choice that could depend on iteration order is made from a **keyed splitmix64
//! stream** — the flora layer's own, key `(domain, world seed, animal id, tick)` — so the
//! same world, the same animal and the same tick always break a tie the same way, and
//! nothing about storage order can reach the result. The frozen roster is in id order;
//! parallel passes emit shared writes that are applied in id order.

use cubarium_voxel::{DT, VoxelView, World};
use cubarium_voxel_flora::{DepositKind, Flora, Site, Taken};

use crate::body;
#[cfg(test)]
#[path = "../testpass3_snail_taste_tests.rs"]
mod testpass3_snail_taste_tests;
use crate::controller::Actions;
use crate::manifest::Founder;
use crate::predation::{Hit, Rest, Strike, StrikePhase};
use crate::{Animal, Departure, FaunaCore, Food, IntervalFeedback, SpeciesConfig, State};
#[cfg(test)]
use crate::Fauna;
use crate::ecs::Bodies;
use crate::live::Cx;

#[cfg(test)]
#[path = "../groom_tests.rs"]
mod groom_tests;

#[cfg(test)]
#[path = "../snail_stuck_tests.rs"]
mod snail_stuck_tests;

// ECS-B-TESTS-1: to_frozen, first_feedback and the parents' fused pass (ECS-S5, S6).
#[cfg(test)]
#[path = "../ecs_life_tests.rs"]
mod ecs_life_tests;

// BIRTH-QUERY: a parent held before her site makes no site query, tested independently.
#[cfg(test)]
#[path = "../birth_query_indep_tests.rs"]
mod birth_query_indep_tests;

// SCHEDULE-TESTS: the cue fields' phases (FIELD-PHASES), tested independently.
#[cfg(test)]
#[path = "../field_phases_indep_tests.rs"]
mod field_phases_indep_tests;

/// What a respiration is for, as [`FaunaLedger`](crate::FaunaLedger) books it. Upkeep,
/// motor, digestion, failed gestation, hunts and healing each have a split counter;
/// provisioning loss is included only in `respired_out` and its provisioning readouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Respiration {
    /// Basal upkeep, every animal.
    Maintenance,
    /// The founder's paid motion, `motor_respiration_per_s` scaled by the requested
    /// equivalent displacement.
    Motor,
    /// Digestion: absorbed matter that overflows the reserve, or that mineral cannot
    /// fund as tissue and the fuel store cannot hold. The undigested share is egested
    /// to the gut, not respired.
    Digestion,
    /// An interrupted gestation: the loss fraction of an escrow whose parent could not
    /// pay the next instalment, or died carrying it.
    Gestation,
    /// A hunt: a strike's cost and a lit lure (predation §2.3, §2.2).
    Hunt,
    /// Healing a wound (predation §2.4).
    Heal,
    /// The provisioning loss (roster R3): the share of what an adult passes a pup that the
    /// pup does not receive. Only in `respired_out`; the ledger's provisioning lines carry
    /// the split.
    Provision,
}

pub(crate) use cubarium_voxel::KeyedRng as Rng;

/// FAUNA-PAR: whether a rule's answer took its body over, for the per-rule profile
/// (`cubarium_voxel::profile::rules`).
#[cfg_attr(not(feature = "profile"), allow(dead_code))]
pub(crate) trait Took {
    fn took(&self) -> bool;
}
impl<T> Took for Option<T> {
    fn took(&self) -> bool {
        self.is_some()
    }
}
impl Took for bool {
    fn took(&self) -> bool {
        *self
    }
}
impl Took for () {
    fn took(&self) -> bool {
        false
    }
}
impl<T> Took for Vec<T> {
    fn took(&self) -> bool {
        false
    }
}
impl<A, B> Took for (A, B) {
    fn took(&self) -> bool {
        false
    }
}

/// FAUNA-PAR: evaluate `$e`, booking its time and whether it took the body over against
/// the profile rule `$rule` (`cubarium_voxel::profile::rules::Rule`). With the `profile`
/// feature off it is `$e`.
macro_rules! timed {
    ($rule:ident, $e:expr) => {{
        #[cfg(feature = "profile")]
        let at = cubarium_voxel::profile::now();
        let out = $e;
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::rules::book(
            cubarium_voxel::profile::rules::Rule::$rule,
            at,
            $crate::step::Took::took(&out),
        );
        out
    }};
}

#[path = "../glider.rs"]
mod glider;
#[path = "../places.rs"]
pub(crate) mod places;
#[cfg(test)]
pub(crate) use glider::{better_roost, safe_crown, Roost};
pub(crate) use glider::{ledges_of, ledges_current, ledges_fresh, ledges_pick, off_graph_exit_own};
#[cfg(test)]
pub(crate) use glider::fruit_candidates;
pub(crate) use glider::{on_ledge_top, refuge_height_m, OffGraph, glider_fruit_in_reach, glider_larva_in_reach, hand_picker, leafy_vine_in_reach};
#[cfg(test)]
pub(crate) use glider::off_graph_exit;
#[cfg(test)]
pub(crate) use glider::fruit_candidates as glider_fruit_candidates;
#[path = "../jump.rs"]
pub(crate) mod jump;
#[path = "../forage.rs"]
pub(crate) mod forage;
#[path = "../rove.rs"]
pub(crate) mod rove;

/// The tick's sky, read once (F1): what a flyer's act needs of the weather and the clock.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sky {
    /// A downpour is falling: no takeoff, and a flyer aloft comes down (§3.8).
    pub downpour: bool,
    /// The rain rate now, metres per game second (the shower cost's numerator).
    pub rain_m_per_s: f64,
    pub clock_on: bool,
    /// The drawn sun's daylight (WAKE-SUN, [`cubarium_voxel::World::drawn_sun`]): what the
    /// animals wake, sleep, hunt and see by.
    pub daylight: f64,
    /// The life sun's daylight ([`cubarium_voxel::World::life_daylight`]): the amounts only,
    /// today the drying of a body ashore. Equal to `daylight` at a life effect of 1.
    pub life_daylight: f64,
}
use cubarium_voxel::organism::{Budget, build_from, tissue_funded};
use cubarium_voxel::pro_rata;

// ECS-S1a: the tick's stages, one file each (the order in the module doc).
mod begin;
mod maintenance;
mod field;
mod windows;
mod controllers;
mod reflex_scan;
mod act;
mod births;
mod deaths;
pub(crate) use begin::*;
pub(crate) use maintenance::*;
use field::*;
pub(crate) use windows::*;
pub(crate) use controllers::*;
pub(crate) use act::*;
pub(crate) use births::*;
pub use births::shore_egg_site;
pub(crate) use deaths::*;

pub(crate) fn step(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, world: &World, flora: &mut Flora, threads: usize) {
    tick_inner(fauna, bodies, world, flora, None, threads);
}

/// The static arena's tick: [`step`] with the per-arena [`Senses`] handle. The camera-free
/// side effect is the field update, which the tick fires at [`UPDATE_TICKS`] cadence
/// before any controller samples, per the frozen arena's tick order.
pub(crate) fn step_with_senses(
    fauna: &mut FaunaCore,
    bodies: &mut Bodies<'_, '_>,
    world: &World,
    flora: &mut Flora,
    senses: &mut crate::Senses,
    threads: usize,
) {
    tick_inner(fauna, bodies, world, flora, Some(senses), threads);
}

/// ECS-S8a: every stage writes the bodies as components over `bodies` (`crate::ecs`): in
/// parallel passes, and in lanes for the serial applies (`crate::live`). The roster is gathered
/// at the frozen points the stages name (`Bodies::to_frozen`); no stage writes it.
fn tick_inner(
    fauna: &mut FaunaCore,
    bodies: &mut Bodies<'_, '_>,
    world: &World,
    flora: &mut Flora,
    mut senses: Option<&mut crate::Senses>,
    threads: usize,
) {
    cubarium_voxel::voxel_phase!(FaunaStep, {
        let start = begin(fauna, bodies, world, flora, threads);
        read(fauna, bodies, world, flora, senses.as_deref_mut(), &start, threads);
        finish(fauna, bodies, world, flora, start);
    });
}

/// What one animal tick carries from its start ([`begin`]) through its read side
/// ([`read`]) to its writes ([`finish`]): the tick it produces and what it read of the
/// world's clock and weather when it began.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TickStart {
    tick: u64,
    seed: u64,
    dusk: bool,
    sky: Sky,
}

/// **The animal tick's read side**: the litter field's due update and the controller
/// stage. Reads the plant layer only (`&Flora`), so a schedule may run it beside a
/// plant step's own reads (light and the planned drink), which write nothing it reads.
/// Writes the animals' held actions and the senses.
pub(crate) fn read(
    fauna: &mut FaunaCore,
    bodies: &mut Bodies<'_, '_>,
    world: &World,
    flora: &Flora,
    mut senses: Option<&mut crate::Senses>,
    start: &TickStart,
    threads: usize,
) {
    // ECS-S6: the field reads the bodies from the roster as the frozen view and writes only
    // resources, so it needs the roster current and leaves the sync as it was.
    bodies.to_frozen(fauna);
    let view = world.view();
    // Maintenance and age settle first. A due field update then reads the litter as
    // it stands after the previous tick's feeding, before this tick's controllers.
    cubarium_voxel::voxel_phase!(FaunaField, { field(fauna, bodies, &view, flora, senses.as_deref_mut(), start, threads) });
    cubarium_voxel::voxel_phase!(FaunaSense, {
        // ECS-S6: the first sampling's feedback cleared, in component mode (when any).
        first_feedback(fauna, bodies);
        // The controller stage: its windows and remote senses (ECS-S6) read the roster frozen
        // and write no body; its observe and write sides are passes, its applies a lane
        // (ECS-S3, S8a). ECS-S8a: the roster current for the dry-run teachers' copy (after a
        // first sampling's clear) and the stage's frozen reads.
        bodies.to_frozen(fauna);
        // The controller stage: sample due founders and hold their actions, before
        // anything moves or eats this tick, from the same pre-action state every
        // controller of the tick reads.
        // BRAIN-NEXT: the dry-run teachers read the layer as it stands before the stage,
        // after it, on a copy (`crate::dry`); the stage itself runs as without them.
        let before = crate::dry::before(fauna, bodies);
        // NEST-INDEX: nothing moves, is born, dies or lays in the controller stage.
        fauna.nest.open();
        fauna.pool_threads = threads.max(1);
        // BELLWING-LIFE: the patches as the bodies hold them, one map per nesting lineage, read
        // by this tick's controllers and sips ([`crate::nesting::claim_maps`]); nothing when no
        // lineage nests.
        if fauna.config.founders.iter().any(|p| p.nest.is_some()) {
            fauna.claims = crate::nesting::claim_maps(&view, &fauna.config, bodies.roster().iter(), fauna.tick);
        }
        // RS-SEAMS: the pods, flying or settled, binned for this tick's senses ([`crate::pods::PodBins`]),
        // from the pods as the last tick left them; read from the frozen view.
        if !fauna.pods.is_empty() || !fauna.pod_bins.is_empty() {
            let bin_m = fauna.config.rimling.pod_bin_m;
            fauna.pod_bins = crate::pods::PodBins::build(&fauna.pods, view.config.wrap_m(), bin_m, fauna.tick);
        }
        controllers(fauna, bodies, &view, flora, senses, &start.sky, threads, None);
        // ECS-S8a: the frozen point the act reads (after the stage's applies), gathered here
        // so a split tick's caller reads the roster between the parts.
        bodies.to_frozen(fauna);
        fauna.nest.close();
        if let Some(copy) = before {
            crate::dry::after(fauna, bodies, copy, &view, flora, &start.sky, threads);
        }
    });
}

/// **The animal tick's writes**: the act (motion, feeding through the plant layer's
/// `take_*`, strikes), births, deaths and the burr pass.
///
/// ECS-S8a: the serial applies run in lanes on the components (`crate::live`): the act's
/// serial pass and the riders' carry (inside [`act`]); the kicks, the pack's work on hunkered
/// prey, the hits and grooming; the births' applies (inside [`reproduce`]) and the anchored
/// bodies' return; the deaths' departures (inside [`deaths`]) and the burrs.
pub(crate) fn finish(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, world: &World, flora: &mut Flora, start: TickStart) {
    // The balance measures and the act's motion read the roster as the act begins (the
    // frozen point after the controller stage).
    bodies.to_frozen(fauna);
    let TickStart { tick, seed, dusk, sky } = start;
    let view = world.view();
    cubarium_voxel::voxel_phase!(FaunaAct, {
        // Strike outcomes are events: the act only reads other bodies, and the hits
        // are applied here, serially, in the order the strikers acted.
        let mut hits: Vec<Hit> = Vec::new();
        // The balance measures: a free founder awake with its eating latch on wants
        // food this tick (a counter only).
        // ECS-S8b: an apply over the frozen view (the books are written only in one).
        #[cfg(feature = "profile")]
        let balance_timer = crate::act_profile::wall(crate::act_profile::Stage::Balance);
        let mut books = bodies.apply(fauna);
        books.drink_claims.clear();
        for a in bodies.roster().iter() {
            if let Some(sip) = crate::wild_thirst::sip(&books.config, a) {
                books.drink_claims.push(sip);
            }
            if let Some(f) = a.founder
                && a.attached.is_none()
            {
                books.ledger_mut().alive_ticks_by_founder[f.index()] += 1;
                if books.horizon.up {
                    books.ledger_mut().alive_day_ticks_by_founder[f.index()] += 1;
                }
            }
            if let Some(f) = a.founder
                && a.state != State::Asleep
                && a.attached.is_none()
            {
                books.ledger_mut().awake_ticks_by_founder[f.index()] += 1;
                if books.horizon.up {
                    books.ledger_mut().awake_day_ticks_by_founder[f.index()] += 1;
                }
                if a.eating {
                    books.ledger_mut().wanting_ticks_by_founder[f.index()] += 1;
                }
            }
        }
        // ECS-S4: the act's motion pass runs in component mode, its serial pass in a lane.
        #[cfg(feature = "profile")]
        drop(balance_timer);
        act(fauna, bodies, &view, flora, seed, tick, &sky, &mut hits);
        #[cfg(feature = "profile")]
        let _finish = crate::act_profile::wall(crate::act_profile::Stage::Finish);
        // ECS-S8a: the kicks, the pack's work on hunkered prey, the hits and grooming, one lane.
        bodies.lane(fauna, |fauna| {
            // CONTRACTS: the kicks' windups, contacts and recoveries (none without a kick table).
            let kicks = crate::kick::advance(fauna, &view, seed);
            let ring = view.config.wrap_m();
            // HUNKER: the pack's work on its hunkered prey, before this tick's strikes land.
            crate::vigil::pry(fauna, ring);
            for hit in hits {
                if hit.counter {
                    apply_counter(fauna, flora, &hit, Some(&view));
                    continue;
                }
                let stood = fauna
                    .animals
                    .binary_search_by_key(&hit.prey, |a| a.id)
                    .ok()
                    .map(|j| (fauna.animals[j].pose.x, fauna.animals[j].pose.z));
                // FINDINGS-FIX-2: a kill by a strike that began on a prey drawn to a lure is a
                // lure kill, though the lunge's loom closed the visit (booked once: the kill
                // books it itself while the prey is still drawn).
                let lure_kill = hit.lure && !crate::light::drawn_to_lure(fauna, hit.prey);
                let prey_founder = fauna.animals.binary_search_by_key(&hit.prey, |a| a.id).ok().and_then(|j| fauna.animals[j].founder);
                let tapped = hit.by == crate::Founder::Seedporter && prey_founder == Some(crate::Founder::Bellwing) && sp_miss_enabled();
                apply_hit(fauna, flora, hit.prey, hit.damage, hit.by, Some(&view));
                // CONTRACTS: a bite that landed may draw the bitten body's kick-back (its kick
                // table's switch; no lineage has one by default).
                crate::kick::kick_back(fauna, hit.prey, hit.striker);
                if tapped { eprintln!("SPMISS hit tick={} hunter={} prey={} damage={} killed={}", tick, hit.striker, hit.prey, hit.damage, fauna.animals.binary_search_by_key(&hit.prey, |a| a.id).is_err()); }

                if let (true, Some(f)) = (lure_kill, prey_founder) {
                    if fauna.animals.binary_search_by_key(&hit.prey, |a| a.id).is_err() {
                        fauna.ledger_mut().lure_kills[f.index()] += 1;
                    }
                }
                // HUNTER-MEAL: a kill marks its place productive in the striker's memory.
                if let Some((x, z)) = stood {
                    if fauna.animals.binary_search_by_key(&hit.prey, |a| a.id).is_err() {
                        crate::hunt::remember_kill(fauna, hit.striker, x, z, ring);
                    }
                }
            }
            for k in kicks {
                fauna.ledger_mut().kicks_landed_by_founder[k.by.index()] += 1;
                // LS-CALM readout: was the kicked body hunting (its own bookkeeping, never read
                // by a rule)?
                let striking = fauna.animals.binary_search_by_key(&k.target, |a| a.id).ok().is_some_and(|j| fauna.animals[j].strike.is_some());
                if striking || fauna.side.hounds.get(&k.target).is_some_and(|h| h.target.is_some()) {
                    fauna.ledger_mut().kicks_at_hunters_by_founder[k.by.index()] += 1;
                }
                wound(fauna, flora, k.target, k.damage, k.by, Some(&view));
                // VH-FEED-KICK: a hound feels the kick that landed on it, and whose it was.
                crate::pack::tactics::felt_kick(fauna, k.target, k.kicker);
            }
            crate::groom::step(fauna, &view, flora);
        });
    });
    // ECS-S5: the births' and the deaths' per-body decisions run in component mode, their
    // applies on the roster. A newborn is a pending spawn (a row without an entity) until
    // the barrier, so the deaths and the burrs below pass it by this tick.
    cubarium_voxel::voxel_phase!(FaunaBirths, { reproduce(fauna, bodies, &view, flora, dusk) });
    // COLONY C1: `reproduce` put the anchored bodies back; this makes sure of it.
    if !fauna.anchored_aside.is_empty() {
        bodies.lane(fauna, restore_anchored);
    }
    cubarium_voxel::voxel_phase!(FaunaDeaths, { deaths(fauna, bodies, &view, flora, &sky) });
    // Burrs ride the bodies as they now stand: a seed latches on a step onto a donor's
    // face, falls off as its carrier walks, and drops where a body died. (A lane that only
    // reads: the bodies as the deaths left them.)
    let pending_from = bodies.pending_from();
    let count = cubarium_voxel::voxel_phase!(FaunaBurrs, {
        bodies.lane(fauna, |fauna| {
            burrs(fauna, world, flora, pending_from);
            fauna.animals.len()
        })
    });
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add(cubarium_voxel::profile::Count::Animals, count as u64);
    let _ = count;
    // ECS-S8a: the tick's last frozen point (the barrier's gather, made here so a split
    // tick's caller reads the roster before the barrier).
    bodies.to_frozen(fauna);
}

// COLONY-T's laws (b071fc5f). Its `worker_organic` fixture helper has no caller yet.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../colony_tests.rs"]
mod colony_tests;
#[cfg(test)]
#[path = "../colony_fix_tests.rs"]
mod colony_fix_tests;
#[cfg(test)]
#[path = "../colony_show_tests.rs"]
mod colony_show_tests;
#[cfg(test)]
#[path = "../capgnawer_tests.rs"]
mod capgnawer_tests;
// MYC-PAIR-TESTS: the independent pass over capgnawers eating glowcap troops (package 2).
#[cfg(test)]
#[path = "../myc_eaters_indep_tests.rs"]
mod myc_eaters_indep_tests;
#[cfg(test)]
#[path = "../defended_stand_tests.rs"]
mod defended_stand_tests;
#[cfg(test)]
#[path = "../taste_tests.rs"]
mod taste_tests;
#[cfg(test)]
#[path = "../circadian_tests.rs"]
mod circadian_tests;

#[cfg(test)]
#[path = "../den_rest_birth_tests.rs"]
mod den_rest_birth_tests;
#[cfg(test)]
#[path = "../pup_home_tests.rs"]
mod pup_home_tests;
#[cfg(test)]
#[path = "../detritivore_tests.rs"]
mod detritivore_tests;
#[cfg(test)]
#[path = "../shredder_nest_tests.rs"]
mod shredder_nest_tests;

#[cfg(test)]
#[path = "../shred_nest_tests.rs"]
mod shred_nest_tests;
#[cfg(test)]
#[path = "../nest_index_off_tests.rs"]
mod nest_index_off_tests;
#[cfg(test)]
#[path = "../generation_tests.rs"]
mod generation_tests;
#[cfg(test)]
#[path = "../dung_tests.rs"]
mod dung_tests;
#[cfg(test)]
#[path = "../bowel_tests.rs"]
mod bowel_tests;
#[cfg(test)]
#[path = "../n_pool_tests.rs"]
mod n_pool_tests;
#[cfg(test)]
#[path = "../predation_fixture.rs"]
mod predation_fixture;
#[cfg(test)]
#[path = "../predation_tests.rs"]
mod predation_tests;
// ANIMAL-WARM: the independent pass over the stage's side-by-side cache refreshes.
#[cfg(test)]
mod animal_warm_indep_tests;
#[cfg(test)]
#[path = "../predation_senses_tests.rs"]
mod predation_senses_tests;
#[cfg(test)]
#[path = "../predation_life_tests.rs"]
mod predation_life_tests;
#[cfg(test)]
#[path = "../parasite_tests.rs"]
mod parasite_tests;
#[cfg(test)]
#[path = "../sim_small_indep_tests.rs"]
mod sim_small_indep_tests;
#[cfg(test)]
#[path = "../trim_ab_tests.rs"]
mod trim_ab_tests;
#[cfg(test)]
#[path = "../trim_indep_tests.rs"]
mod trim_indep_tests;
#[cfg(test)]
#[path = "../diet_tests.rs"]
mod diet_tests;
#[cfg(test)]
#[path = "../bonds_p2_tests.rs"]
mod bonds_p2_tests;
#[cfg(test)]
#[path = "../bonds_p4_tests.rs"]
mod bonds_p4_tests;
// VEILHOUND-DISPLAY: a meeting's display read out for the presenter.
#[cfg(test)]
#[path = "../bonds_display_tests.rs"]
mod bonds_display_tests;
// TESTS-DISPLAY: the independent pass over a meeting's display read out for the presenter.
#[cfg(test)]
#[path = "../bonds_display_indep_tests.rs"]
mod bonds_display_indep_tests;
// BONDS-RESOLVE: Veilhound meetings decided by numbers and old hounds; the chase anywhere; a
// fight over food underfoot.
#[cfg(test)]
#[path = "../bonds_resolve_tests.rs"]
mod bonds_resolve_tests;
// BONDS-BATCH3: size counts on both sides of a meeting.
#[cfg(test)]
#[path = "../bonds_batch3_size_tests.rs"]
mod bonds_batch3_size_tests;
// BONDS-CHASE: the chase starts the moment the loser breaks off, at a knob's pace.
#[cfg(test)]
#[path = "../bonds_chase_tests.rs"]
mod bonds_chase_tests;
// BONDS-DENS: the mate rule and the litter rule for dens.
#[cfg(test)]
#[path = "../bonds_dens_tests.rs"]
mod bonds_dens_tests;
// BONDS-SECOND: a second pair breeds apart, only in abundance.
#[cfg(test)]
#[path = "../bonds_second_tests.rs"]
mod bonds_second_tests;
// BONDS-SECOND: the independent pass over a second pair breeding apart in abundance.
#[cfg(test)]
#[path = "../bonds_second_indep_tests.rs"]
mod bonds_second_indep_tests;
// BONDS-DENS: the independent pass over the mate rule and the litter rule for dens.
#[cfg(test)]
#[path = "../bonds_dens_indep_tests.rs"]
mod bonds_dens_indep_tests;
// BONDS-T3: the independent pass over Veilhound meetings.
#[cfg(test)]
#[path = "../bonds_meet_indep_tests.rs"]
mod bonds_meet_indep_tests;
// TESTS-DEAD-RIVAL: the independent pass over a Veilhound's meeting with a rival that dies.
#[cfg(test)]
#[path = "../bonds_dead_rival_indep_tests.rs"]
mod bonds_dead_rival_indep_tests;
#[cfg(test)]
#[path = "../chorister_tests.rs"]
mod chorister_tests;
#[cfg(test)]
#[path = "../life_history_tests.rs"]
mod life_history_tests;
#[cfg(test)]
#[path = "../pup_tests.rs"]
mod pup_tests;
#[cfg(test)]
#[path = "../night_survival_tests.rs"]
mod night_survival_tests;
#[cfg(test)]
#[path = "../gut_tests.rs"]
mod gut_tests;

#[cfg(test)]
#[path = "../fuel_tests.rs"]
mod fuel_tests;
#[cfg(test)]
#[path = "../carcass_spread_tests.rs"]
mod carcass_spread_tests;
#[cfg(test)]
#[path = "../carcass_spread_indep_tests.rs"]
mod carcass_spread_indep_tests;
#[cfg(test)]
#[path = "../remains_tests.rs"]
mod remains_tests;
#[cfg(test)]
#[path = "../lj_budget_tests.rs"]
mod lj_budget_tests;
#[cfg(test)]
#[path = "../lj_choice_tests.rs"]
mod lj_choice_tests;
#[cfg(test)]
#[path = "../lj_grow_tests.rs"]
mod lj_grow_tests;
#[cfg(test)]
#[path = "../lj_ramp_indep_tests.rs"]
mod lj_ramp_indep_tests;
#[cfg(test)]
#[path = "../lj_rider_independent_tests.rs"]
mod lj_rider_independent_tests;
#[cfg(test)]
#[path = "../hunt_tests.rs"]
mod hunt_tests;
// WRAP-FAUNA-JOIN-TESTS: the independent pass on animals across the torus seams.
#[cfg(test)]
#[path = "../wrap_join_indep_tests.rs"]
mod wrap_join_indep_tests;
#[cfg(test)]
#[path = "../hunt_meal_tests.rs"]
mod hunt_meal_tests;
// BONDS-T2: the independent pass over how Veilhounds live by bonds.
#[cfg(test)]
#[path = "../bonds_life_indep_tests.rs"]
mod bonds_life_indep_tests;
// BONDS-ODOUR: the pack odour on the sense pass.
#[cfg(test)]
#[path = "../bonds_odour_tests.rs"]
mod bonds_odour_tests;
// ECO-LJ-YOUNG: hostless lanternjaw young scavenge free (Wrysk 2026-11-30), on the stepped rules.
#[cfg(test)]
#[path = "../lj_young_tests.rs"]
mod lj_young_tests;
#[cfg(test)]
#[path = "../lj_hunt_tests.rs"]
mod lj_hunt_tests;
#[cfg(test)]
#[path = "../vh_bold_tests.rs"]
mod vh_bold_tests;
#[cfg(test)]
#[path = "../vh_isle_tests.rs"]
mod vh_isle_tests;
#[cfg(test)]
#[path = "../vh_bold_indep_tests.rs"]
mod vh_bold_indep_tests;
#[cfg(test)]
#[path = "../senses_core_tests.rs"]
mod senses_core_tests;
#[cfg(test)]
#[path = "../rhythm_tests.rs"]
mod rhythm_tests;
#[cfg(test)]
#[path = "../light_tests.rs"]
mod light_tests;
#[cfg(test)]
#[path = "../fanless_perch_tests.rs"]
mod fanless_perch_tests;
#[cfg(test)]
#[path = "../nectar_scent_tests.rs"]
mod nectar_scent_tests;
#[cfg(test)]
#[path = "../light_learning_tests.rs"]
mod light_learning_tests;
#[cfg(test)]
#[path = "../flower_fruit_light_tests.rs"]
mod flower_fruit_light_tests;
#[cfg(test)]
#[path = "../bellwing_lure_tests.rs"]
mod bellwing_lure_tests;
#[cfg(test)]
#[path = "../grow2_index_tests.rs"]
mod grow2_index_tests;
#[cfg(test)]
#[path = "../plant_spread_indep_tests.rs"]
mod plant_spread_indep_tests;
#[cfg(test)]
#[path = "../lure_dusk_tests.rs"]
mod lure_dusk_tests;
#[cfg(test)]
#[path = "../wake_sun_tests.rs"]
mod wake_sun_tests;
#[cfg(test)]
#[path = "../wake_sun_indep_tests.rs"]
mod wake_sun_indep_tests;

#[cfg(test)]
#[path = "../ground_response_tests.rs"]
mod ground_response_tests;
#[cfg(test)]
#[path = "../calls_rest_tests.rs"]
mod calls_rest_tests;
#[cfg(test)]
#[path = "../brain_rest_tests.rs"]
mod brain_rest_tests;
#[cfg(test)]
#[path = "../edge_tests.rs"]
mod edge_tests;
#[cfg(test)]
#[path = "../fear_tests.rs"]
mod fear_tests;
#[cfg(test)]
#[path = "../fear2_tests.rs"]
mod fear2_tests;
#[cfg(test)]
#[path = "../drop_tests.rs"]
mod drop_tests;
#[cfg(test)]
#[path = "../route_walk_tests.rs"]
mod route_walk_tests;
#[cfg(test)]
#[path = "../hunker_tests.rs"]
mod hunker_tests;
#[cfg(test)]
#[path = "../grazer_drink_tests.rs"]
mod grazer_drink_tests;
#[cfg(test)]
#[path = "../grazer_drink_indep_tests.rs"]
mod grazer_drink_indep_tests;
#[cfg(test)]
#[path = "../gait_tests.rs"]
mod gait_tests;

#[cfg(test)]
#[path = "../body_actions_tests.rs"]
mod body_actions_tests;
#[cfg(test)]
#[path = "../testpass_vigil_tests.rs"]
mod testpass_vigil_tests;
#[cfg(test)]
#[path = "../colonist_tests.rs"]
mod colonist_tests;
#[cfg(test)]
#[path = "../colonist_indep_tests.rs"]
mod colonist_indep_tests;
#[cfg(test)]
#[path = "../door_route_tests.rs"]
mod door_route_tests;
#[cfg(test)]
#[path = "../door_route_indep_tests.rs"]
mod door_route_indep_tests;
#[cfg(test)]
#[path = "../testpass_light_tests.rs"]
mod testpass_light_tests;
#[cfg(test)]
#[path = "../testpass_snail_tests.rs"]
mod testpass_snail_tests;
#[cfg(test)]
#[path = "../testpass2_life_tests.rs"]
mod testpass2_life_tests;
#[cfg(test)]
#[path = "../post_dry_breeding_indep_tests.rs"]
mod post_dry_breeding_indep_tests;
#[cfg(test)]
#[path = "../testpass2_light_tests.rs"]
mod testpass2_light_tests;
#[cfg(test)]
#[path = "../testpass2_edge_tests.rs"]
mod testpass2_edge_tests;
#[cfg(test)]
#[path = "../testpass4_pup_tests.rs"]
mod testpass4_pup_tests;
#[cfg(test)]
#[path = "../testpass4_mimic_tests.rs"]
mod testpass4_mimic_tests;
#[cfg(test)]
#[path = "../testpass4_glowcap_tests.rs"]
mod testpass4_glowcap_tests;

#[cfg(test)]
#[path = "../mimic_tests.rs"]
mod mimic_tests;

#[cfg(test)]
#[path = "../hunt_escape_tests.rs"]
mod hunt_escape_tests;

#[cfg(test)]
#[path = "../traps_tests.rs"]
mod traps_tests;
#[cfg(test)]
#[path = "../sp_protein_tests.rs"]
mod sp_protein_tests;

#[cfg(test)]
#[path = "../dispersal_tests.rs"]
mod dispersal_tests;
#[cfg(test)]
#[path = "../roles5_tests.rs"]
mod roles5_tests;
#[cfg(test)]
#[path = "../size_not_mass_step_tests.rs"]
mod size_not_mass_tests;

#[cfg(test)]
#[path = "../sp_loop_tests.rs"]
mod sp_loop_tests;

// ECS-B-TESTS-2: the maintenance (ECS-S2) and act (ECS-S4) slices' rules.
#[cfg(test)]
#[path = "../ecs_stage_order_tests.rs"]
mod ecs_stage_order_tests;
#[cfg(test)]
#[path = "../review_sim_fix_knobs_indep_tests.rs"]
mod review_sim_fix_knobs_indep_tests;

#[cfg(test)]
#[path = "../remains_contract_tests.rs"]
mod remains_contract_tests;
