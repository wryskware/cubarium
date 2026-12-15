//! **The voxel tick's backbone.** One [`bevy_ecs`] world holding the three layers as
//! resources, and one [`Schedule`] whose systems are the tick's phases in the order the
//! ledger needs.
//!
//! Wrysk (2026-09-18) decided the sim uses a real ECS crate rather than hand-rolled sets,
//! with multithreading early; the brief is
//! `design/handoffs/voxel-schedule-brief-2026-09-18.md` and the measurements it is aimed
//! at are `design/7_Research/voxel-tick-profile-2026-09-18.md`.
//!
//! # What is an entity here, and what is not
//!
//! **The animals** (ECS-S1b, `design/fauna-ecs-plan-2026-10-19.md`): the Sim's world is the
//! animal layer's own ([`Fauna`] owns it; [`Sim::fauna`] is that owner), holding the
//! animal core (`cubarium_voxel_fauna::FaunaCore`) as a resource and one entity per body.
//! The bio systems take it as [`FaunaParam`]; the barrier in [`TickPhase::Settle`] spawns
//! and despawns the bodies' entities and leaves them equal to the roster.
//!
//! The voxel grid is a dense resource and never one entity per voxel:
//! `material` is static, every water rule needs random access, and 147,456 entities would
//! buy nothing but archetype churn. Stands stay in the plant layer's sorted store. So what
//! this crate buys besides the animals' home is the **schedule**: a declared phase order,
//! system sets a host can hang its own observers on, and one place that owns the thread
//! pool.
//!
//! # Order is the rule; parallelism is inside a phase — and, overlapped, between two legs
//!
//! The tick is a dependency chain — rain feeds infiltration, infiltration feeds the
//! exchange, the exchange feeds what the plants drink, the plants feed the animals. On the
//! **chained** tick ([`Tick`], `SimConfig::overlap` off) **no two phases ever run at the
//! same time**: the schedule is `.chain()`ed and its executor is the single-threaded one.
//! The **overlapped** tick ([`OverlapTick`], the default since
//! `design/handoffs/voxel-phase-overlap-2026-09-24.md`) cuts exactly one link: the plants
//! and animals read the world as it stood when the tick began, so
//! `Water(t) ‖ (Flora(t) → Fauna(t))` run side by side on the multi-threaded executor and
//! the plants' drink is withdrawn after the water and bio reads, and booked after both legs.
//! CPU water lends a [`LaggedWorld`] to concurrent readers. With GPU water the live mirror
//! supplies their view between submission and readback. Serial CPU water also reads in place.
//!
//! Inside the bio leg the plant tick overlaps too
//! (`design/7_Research/tick-stage-dependencies-2026-10-04.md`, proposals 1 and 2): the
//! plant step falls on the coarse water's tick ([`cubarium_voxel_flora::FloraConfig::step_every`]
//! keeps the water's phase), and on it the plants' reads (light, the planned drink) run
//! beside the animals' (the litter field, the controller stage), neither writing what the
//! other reads; the drink's withdrawal then runs beside the rest of the plant step and the
//! animals' writes. So on a plant tick the animals **sense the plants as the previous
//! plant step left them** — less what this step's terrain pruning and drowning removed —
//! as on every other tick, and eat what this step grew. Speed otherwise comes from
//! splitting the work *inside* a phase:
//!
//! | phase | parallel? | why |
//! | --- | --- | --- |
//! | `rain`, `evaporate` | no | one sky cell per column, a few hundredths of a millisecond on the desktop terrarium |
//! | `infiltrate`, `fall`, `drain` | **yes**, by column | every move is up or down one column; the active sets are per-column row masks each task keeps for its own columns; drainage sums what it hands the aquifer per chunk |
//! | `exchange` | **yes**, by column | read-old/write-new; a proposal into a neighbour's cell is an atomic add |
//! | `water_table` | **yes**, by column, when the aquifer can pay | it shares a scarce stock in index order **by rule**, so when the stock binds it runs in that order on one thread |
//! | `spring`, `outlet` | no | one cell each |
//! | `flora` | **yes**, per stand and per voxel band | see [`Sim::step`] |
//! | `fauna` | **yes**, its `sense` | one read-only plan per animal, applied serially in id order |
//!
//! Everything that is left serial is left serial for a stated reason and not for want of
//! trying; [`Sim::step`]'s doc carries the list.
//!
//! # Determinism
//!
//! Not a requirement (Wrysk, 2026-09-18: measurements are statistical, never bit-exact),
//! but the two cautions the profile note raised still hold and this crate keeps them: no
//! sum or draw is taken over a thread's arrival order — every parallel phase gathers its
//! results per chunk and folds them back in **chunk order**, so the fold is the same fold
//! the serial pass does — and nothing here iterates a hash map.
//!
//! # Always fresh
//!
//! This crate stores nothing of its own, so it has no schema and refuses no world: a
//! snapshot is still the three layers' own bytes, saved and loaded through them.

use bevy_ecs::prelude::*;
use bevy_ecs::schedule::{MultiThreadedExecutor, ScheduleLabel, SingleThreadedExecutor};
use bevy_ecs::system::{NonSendMarker, ScheduleSystem};
use bevy_tasks::{ComputeTaskPool, TaskPoolBuilder};

use cubarium_voxel::water;
use cubarium_voxel_colony::ColonyParam;
/// The colony layer (colony P1 CONTRACT), for the hosts that read its marks and drive its dev ops.
pub use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{Fauna, FaunaParam, Senses};
use cubarium_voxel_flora::Flora;

mod arena;
pub mod arrival;
#[cfg(test)]
mod arrival_tests;
// RS-ARRIVAL-TESTS: independent tests of the rimling's and the skewgaze's arrival.
#[cfg(test)]
mod rs_arrival_indep_tests;
// SAVE-103-TESTS: independent tests of admitting lineages added since a schema-103 save.
#[cfg(test)]
mod arrival_save103_indep_tests;
pub mod colony_start;
pub mod edit;
pub mod engagement;
pub mod mode_scenes;
#[cfg(test)]
mod mode_scenes_tests;
#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod water_backend_tests;
/// GPU-WATER-D's crate, for probes reading [`WaterBackendState::last`].
#[cfg(feature = "gpu-water")]
pub use cubarium_water_gpu as water_gpu;
pub mod found;
pub mod grown;
#[cfg(test)]
mod grown_tests;
#[cfg(test)]
mod genome_tests;
pub mod habitat;
pub mod params;
pub mod pyramid;
pub mod refound;
#[cfg(test)]
mod introduce_tests;
pub mod saved;
#[cfg(test)]
mod saved_tests;
pub mod scene;
pub mod staged;
pub use arena::{
    ARENA_BYSTANDERS, ARENA_FOUNDERS, ARENA_DEPTH, ARENA_HEIGHT, ARENA_VOXEL_M, ARENA_WIDTH, Arena, ArenaGrid,
    arena_start_hour,
    BROWSER_FOLIAGE_PER_STAND, FOUNDER_START, GROUND_Y, LITTER_PER_TILE, PatchKind, Placement,
    REACQUISITION_INITIAL_PATCH_FRACTION, REACQUISITION_LITTER_PER_PATCH, ReacquisitionArena,
    SuccessorBand, edible_stock, populate,
};
/// A support face: the coordinate a resource patch, a stand and a deposit all live at.
/// Re-exported so a caller holding an [`Arena`] can name its patch sites without
/// depending on the plant layer directly.
pub use cubarium_voxel_flora::Site;
pub use found::{LayerConfig, Seeds};

/// The sensory state as a bevy resource: the litter field and the per-body trend stores.
///
/// The **static arena** gets one from [`Sim::new_static`] (settled there, before the first
/// tick can sample it) or [`Sim::new_static_prepared`]. The **live schedule** gets one when
/// its caller hands [`Sim::new`] a settled [`Senses`] — the seeded habitat does, so its
/// founders smell the litter the living flora actually drops, decomposes and is eaten off.
/// Either schedule **without** one runs senses-free, which is exactly what the live path
/// was before this resource could reach it. Read through [`Sim::senses`].
#[derive(Resource)]
pub struct SenseField(pub Senses);

/// The voxel grid, free water, pore water and the aquifer: a **dense resource**, never one
/// entity per voxel.
#[derive(Resource)]
pub struct VoxelWorld(pub cubarium_voxel::World);

/// **The overlapped tick's read copy** (`design/handoffs/voxel-phase-overlap-2026-09-24.md`):
/// the world as it stood when the tick began — after the previous tick's water, its
/// barrier and whatever a host commanded between ticks. At the start of a concurrent CPU water
/// tick the live world's water arrays are **swapped** into it
/// ([`World::take_readable_from`](cubarium_voxel::World::take_readable_from)), which costs
/// nothing, and the water leg's first act copies them back
/// ([`World::restore_water_from`](cubarium_voxel::World::restore_water_from)) while the
/// plants and animals already read this: the copy is on the water leg, not ahead of
/// both. It is never stepped or commanded. Allocated only for concurrent CPU water.
///
/// **Between the swap and the restore the live [`VoxelWorld`]'s water is stale**: a
/// host's own system in the overlapped tick that reads it belongs in
/// [`TickPhase::Sample`], or at least after [`TickPhase::Water`].
#[derive(Resource)]
pub struct LaggedWorld(pub cubarium_voxel::World);

/// What the overlapped tick's water leg needs to copy back only the cells that can have
/// changed since the last lend ([`cubarium_voxel::WaterLend`]); the water side's, so the
/// read copy stays shared with the plants and animals.
#[derive(Resource, Default)]
pub struct Lend(pub cubarium_voxel::WaterLend);

/// The overlapped tick's planned drink between the plant step and the barrier: taken out
/// of the plant layer after its reads, withdrawn from the live world as soon as both
/// the water leg and the bio reads are done — beside the rest of the bio leg — and handed back
/// to the layer at the barrier ([`cubarium_voxel_flora::DrinkPlan`]).
#[derive(Resource, Default)]
pub struct PendingDrink(pub Option<cubarium_voxel_flora::DrinkPlan>);

/// The overlapped tick's bio leg between its systems: the plant step (on a plant tick)
/// and the animal tick between their parts. Empty between ticks.
#[derive(Resource, Default)]
struct BioStage {
    plant: Option<cubarium_voxel_flora::PlantStep>,
    animal: Option<cubarium_voxel_fauna::FaunaTick>,
}

/// The plant layer, with its own sorted stand and ground stores.
#[derive(Resource)]
pub struct FloraLayer(pub Flora);

/// How the tick is *executed*: worker counts, water/bio overlap and water fidelity.
/// Thread counts change execution only, to within float reassociation; overlap changes
/// when biology reads water, and coarse water changes the solver cadence.
#[derive(Resource, Clone, Copy, Debug)]
pub struct SimConfig {
    /// Worker threads for the in-phase splits. `1` keeps that work on the caller;
    /// the default is [`cubarium_voxel::thread_override`] when a tool pinned one (`threads=`, `CUBARIUM_THREADS`), else
    /// [`std::thread::available_parallelism`].
    ///
    /// Pool-split measurements are recorded on [`SimConfig::overlap_split`].
    pub threads: usize,
    /// **Overlap the water with the plants and animals** (default on;
    /// `design/handoffs/voxel-phase-overlap-2026-09-24.md`). On, the live tick runs
    /// `Water(t) ‖ (Flora(t) → Fauna(t))` and then a barrier: the plants and animals read
    /// the world as it stood when the tick began, one tick (50 ms) behind the water, and the plants' drink is applied to the live world at the
    /// barrier. That lag is the one rule it changes. Off is the chained tick, water then
    /// plants then animals, so two runs can be compared. The static and frozen-water
    /// schedules ignore it.
    pub overlap: bool,
    /// **Coarse water, per mode** ([`cubarium_voxel::World::set_water_every`]): the lateral
    /// and groundwater phases on one tick in this many, at that many ticks' worth. A
    /// fidelity setting, chosen by the mode and never by one global default:
    /// - the display (`Default`, the ambient host): `1`, the live water, unless its
    ///   config asks otherwise;
    /// - training, search and experiment runs ([`SimConfig::experiment`]):
    ///   [`EXPERIMENT_WATER_EVERY`], or what the run line's `water_every=` says.
    ///
    /// [`Sim::new`] applies it to the world when it is above `1`; `1` leaves the world's
    /// own setting alone.
    pub water_every: u32,
}

/// The water a training, search or experiment run takes unless its run line says otherwise.
/// **1, the live water, since 2026-10-19:** at 20 (one water step a second, 2026-10-09 to
/// 2026-10-19) the lateral exchange ran 4 substeps a second instead of 80, so no generated
/// creek could carry even the base stream; studies grew a flooded valley floor and drowned turf
/// the display never has (FLOOR-WATER, CREEK). Wrysk, asked whether studies should run the
/// full water at about 1.4x the cost so they match the display: "yeah probably should do
/// full". A run line's `water_every=` still pins a coarser value for a tool that wants one.
pub const EXPERIMENT_WATER_EVERY: u32 = 1;

/// The app's fast-forward mode's coarse water (`fast_forward_water_every`): a display mode
/// above 1x may trade water fidelity for speed (Wrysk, 2026-10-04), unlike studies.
pub const FAST_FORWARD_WATER_EVERY: u32 = 20;

static WATER_EVERY_OVERRIDE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Pin [`SimConfig::experiment`]'s coarse water for this process (`water_every=` on a
/// study's run line). `0` clears it.
pub fn set_water_every_override(every: u32) {
    WATER_EVERY_OVERRIDE.store(every, std::sync::atomic::Ordering::Relaxed);
}

/// A study tool's run-line execution settings: `threads=T` pins the worker count and
/// `water_every=K` the coarse water, for every [`SimConfig::experiment`] the tool builds.
/// Says on stderr which water the run takes, so the run line names it.
pub fn experiment_args(args: &[String]) {
    let find = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    if let Some(n) = find("threads=").and_then(|s| s.parse().ok()) {
        cubarium_voxel::set_thread_override(n);
    }
    if let Some(k) = find("water_every=").and_then(|s| s.parse::<u32>().ok()) {
        set_water_every_override(k.max(1));
    }
    let every = SimConfig::experiment().water_every;
    eprintln!(
        "water_every={every}{}",
        if find("water_every=").is_some() { " (run line)" } else { " (experiment preset)" }
    );
}

impl Default for SimConfig {
    /// The display's execution: every core (or the pinned count), overlap on, live water.
    fn default() -> SimConfig {
        SimConfig {
            threads: cubarium_voxel::thread_override().unwrap_or_else(|| {
                std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
            }),
            overlap: true,
            water_every: 1,
        }
    }
}

impl SimConfig {
    /// A training, search or experiment run's execution: [`SimConfig::default`] with the
    /// experiment's coarse water ([`EXPERIMENT_WATER_EVERY`], or the run line's
    /// `water_every=` through [`experiment_args`]).
    pub fn experiment() -> SimConfig {
        let pinned = WATER_EVERY_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed);
        SimConfig {
            water_every: if pinned > 0 { pinned } else { EXPERIMENT_WATER_EVERY },
            ..SimConfig::default()
        }
    }

    /// `threads` in-phase workers, subject to [`SimConfig::overlap_split`] and the
    /// process-global compute pool, with the default [`SimConfig::overlap`].
    pub fn with_threads(threads: usize) -> SimConfig {
        SimConfig {
            threads,
            ..SimConfig::default()
        }
    }

    /// Under overlap, the two legs' worker counts: `(water, plants and animals)`.
    ///
    /// The water's rayon pool and the compute pool the plants and animals split their
    /// reads over are separate, and the two legs run at once, so both at `threads` can
    /// put twice as many busy threads as cores. **Both at `threads` anyway**: it was the
    /// fastest split measured (eidolon, terrarium seed 1, 3 cores / 6 threads, minutes
    /// 242-290, ms/tick): 6:6 12.80, 6:3 13.19, 4:2 13.19, 6:2 13.63, 4:1 15.32, 5:1 15.39,
    /// chained 14.01. The plant leg is the long one on a grown world and its light and
    /// drink reads need their workers; fewer water workers buy it nothing. Giving it a
    /// physical core of its own (`cubarium::voxel::chiplet::split_overlap_pools`) was 4 %
    /// faster at hour 6 and 40 % slower while the young world is water-bound; renicing
    /// the water pool changed nothing. `CUBARIUM_OVERLAP_SPLIT=W,B` and
    /// [`set_overlap_split`] override it for measurement.
    pub fn overlap_split(&self) -> (usize, usize) {
        let n = self.threads.max(1);
        if let Some((w, b)) = split_override() {
            return (w.clamp(1, n), b.clamp(1, n));
        }
        (n, n)
    }
}

/// Build the process's compute pool — the plant and animal leg's in-phase workers — of
/// `threads` workers now, if it does not exist yet. [`Sim::new`] does this itself; a host
/// that wants that pool's threads on CPUs of their own sets its thread's affinity first
/// and calls this (a spawned thread inherits its spawner's affinity), then builds the
/// water pool (`cubarium_voxel::water::prepare_pool`) under another.
pub fn prepare_compute_pool(threads: usize) {
    if threads > 1 {
        ComputeTaskPool::get_or_init(|| TaskPoolBuilder::new().num_threads(threads).build());
    }
}

/// Set by [`set_overlap_split`]: `water << 16 | bio`, `0` unset.
static SPLIT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// **Measurement only**: pin [`SimConfig::overlap_split`] for the whole process, `None`
/// to clear, so one run can time several splits on one world. A water count the process
/// has no pool for yet builds one on first use.
pub fn set_overlap_split(split: Option<(usize, usize)>) {
    let packed = split.map_or(0, |(w, b)| (w.clamp(1, 0xffff) << 16) | b.clamp(1, 0xffff));
    SPLIT.store(packed, std::sync::atomic::Ordering::Relaxed);
}

/// [`set_overlap_split`]'s, else `CUBARIUM_OVERLAP_SPLIT=W,B` from the environment.
fn split_override() -> Option<(usize, usize)> {
    match SPLIT.load(std::sync::atomic::Ordering::Relaxed) {
        0 => {}
        p => return Some((p >> 16, p & 0xffff)),
    }
    static ENV: std::sync::OnceLock<Option<(usize, usize)>> = std::sync::OnceLock::new();
    *ENV.get_or_init(|| {
        let s = std::env::var("CUBARIUM_OVERLAP_SPLIT").ok()?;
        let (w, b) = s.split_once(',')?;
        Some((w.trim().parse().ok()?, b.trim().parse().ok()?))
    })
}

/// The phases of one tick, as system sets, so a host can order its own systems against
/// them (`.after(TickPhase::Fauna)` for a presenter, `.in_set(TickPhase::Sample)` for a
/// harness observer) without naming a private system.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TickPhase {
    /// Rebuild any active set a direct write invalidated. Always first.
    Begin,
    /// Prescribed rain and evaporation, then the substep loop, then drainage, the water
    /// table, the spring and the outlet: [`cubarium_voxel::water`]'s own order.
    Water,
    /// [`Flora::step`]. On the overlapped tick: the plant step's and the animal tick's
    /// starts and their reads, side by side — not the whole plant step.
    Flora,
    /// ECS-S9, COLONY-BRIDGE: **the colony boundary** ([`cubarium_voxel_colony::ColonyParam::boundary`]),
    /// after the animals' reads (the controllers' decisions) and before their act, so a
    /// colonist's job sets its held actions for the same tick's act. On the overlapped tick
    /// it sits between [`TickPhase::Flora`] and [`TickPhase::Fauna`]; on the other schedules
    /// it is inside [`TickPhase::Fauna`], between the animals' reads and their writes.
    ///
    /// **It holds the boundary alone.** A colony job is a stage of the boundary, never a
    /// system of its own here: the one-thread overlapped tick runs the whole animal tick
    /// before the water, inside [`TickPhase::Begin`], and calls the boundary inline at its
    /// point there, so a system added to this set would run after that tick's act on that
    /// driver alone (Astra's Phase C review R2).
    Colony,
    /// [`Fauna::step`]. On the overlapped tick: the rest of the plant step, then the
    /// animals' writes.
    Fauna,
    /// The overlapped tick's barrier, after both legs: the withdrawn drink booked in
    /// the plant layer and any shortfall settled. On every schedule, after the fauna leg:
    /// the animals' barrier (ECS-S1b: their entities spawned and despawned to match the roster, and the two
    /// left equal).
    Settle,
    /// Colony P1 (CONTRACT): **the colony's Commit** ([`cubarium_voxel_colony::commit::commit`]),
    /// after the barrier and before the clock and the observers, on every schedule: this
    /// tick's requests (by op id), then — when due — the terrain flush, one batch through the
    /// world's edit path; the receipts written, the marks published. A request made at a tick's
    /// boundary commits in that tick's Commit, so a sampler sees it at that tick.
    Commit,
    /// The world's tick counter moves here, after every phase that reads it.
    Advance,
    /// **Empty in this crate.** Where a caller's observers go: they run after the tick and
    /// before the next one, which is the only point at which the three layers agree.
    Sample,
}

/// The overlapped tick's water leg itself, inside [`TickPhase::Water`]: a host's hook in that
/// phase that must see the live world's water as the leg left it orders `.after(WaterLeg)`
/// (left unordered, it may run before the leg puts the lent water back). ECS-S9: adding the
/// colony pass changed which way the executor broke that tie, and a test relied on it.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WaterLeg;

/// The label of the tick schedule.
#[derive(ScheduleLabel, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tick;

/// The label of the **overlapped** live tick ([`SimConfig::overlap`]): `Begin` (and the
/// read copy, or serial biology), then `Water` beside the bio leg, then `Settle`,
/// `Commit`, `Advance` and `Sample`.
/// The bio leg: [`TickPhase::Flora`] is the plants' and animals' starts, then their
/// reads side by side; [`TickPhase::Colony`] runs the colony boundary;
/// [`TickPhase::Fauna`] is the rest of the plant step, then the
/// animals' writes. The planned drink is withdrawn once both the water and the reads are
/// done, beside [`TickPhase::Fauna`].
/// [`Sim::step`] runs it instead of [`Tick`] while overlap is on.
#[derive(ScheduleLabel, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OverlapTick;

/// The label of the inner free-water substep schedule, run `water_substeps` times by the
/// [`TickPhase::Water`] leg.
#[derive(ScheduleLabel, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Substep;

/// The label of the **static arena** schedule: the [`Tick`] schedule with the `Begin`,
/// `Water` and `Flora` legs left out. Terrain, water and plant geometry were prepared once
/// by the arena builder and do not evolve; the fauna leg, the clock and a caller's samplers
/// still run (`design/voxel-senses-phase1-plan.md`, "Frozen arena contract").
#[derive(ScheduleLabel, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StaticTick;

/// The label of the **frozen-water** schedule: the static schedule with the live `Flora`
/// leg put back — plants grow, shed litter, decompose it and feed the cue's sources — and
/// still no `Begin` or `Water` leg (P5-C S1: shredder landscape episodes carry the
/// litter production the live world has, on water that does not move).
#[derive(ScheduleLabel, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrozenWaterTick;

/// Which schedule [`Sim::step`] runs. The live schedule is the default and is unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScheduleMode {
    /// World, flora, fauna, advance: the full coupled tick.
    #[default]
    Live,
    /// Fauna and advance only: a frozen arena.
    Static,
    /// Flora, fauna and advance: live plants on frozen water ([`FrozenWaterTick`]).
    FrozenWater,
}

/// One coupled voxel simulation: the three layers, the schedule that steps them, and the
/// thread pool the parallel phases use.
pub struct Sim {
    /// ECS-S1b: the animal layer's owner, whose bevy world is the Sim's world: the voxel
    /// and plant layers, the config and the schedules live in it beside the animals'
    /// core and bodies (`cubarium_voxel_fauna::ecs`).
    fauna: Fauna,
    mode: ScheduleMode,
}

impl Sim {
    /// Take ownership of three built layers and wire the tick schedule around them.
    ///
    /// The compute pool is **process-global** (`bevy_tasks::ComputeTaskPool`), so the
    /// first `Sim` in a process fixes its size; a second one with a different
    /// `SimConfig::threads` gets the pool that already exists. That is why the bench runs
    /// one process per thread count. The water phases' rayon pool is process-global too
    /// (`cubarium_voxel::water::prepare_pool`), one per thread count, so sims side by side
    /// asking for the same count share one; `threads = 1` builds neither and runs every
    /// phase on the calling thread.
    ///
    /// `senses` is the **live schedule's** optional sensory state: a [`Senses`] already
    /// settled by the caller against the layers it is passing in (settling is not done
    /// here — a caller that has one settled for this exact source layout should not pay
    /// twice, and the static entry points below settle for their own reasons). With one,
    /// the fauna leg steps through [`Fauna::step_with_senses`], so the litter field
    /// updates at its own [`cubarium_voxel_fauna::UPDATE_TICKS`] cadence from the *live*
    /// flora — which grows, drops litter, decomposes it and has it eaten. With `None`,
    /// the fauna leg is exactly what it was: senses-free, `Chem` reading zero with
    /// validity 0 for any founder body.
    pub fn new(
        world: cubarium_voxel::World,
        flora: Flora,
        fauna: Fauna,
        config: SimConfig,
        senses: Option<Senses>,
    ) -> Sim {
        let threads = config.threads.max(1);
        if threads > 1 {
            ComputeTaskPool::get_or_init(|| TaskPoolBuilder::new().num_threads(threads).build());
            // The water phases' rayon pool of the same size, built now rather than on the
            // first exchange so its workers exist before a host pins its loop (a spawned
            // thread inherits its spawner's affinity). On the chained tick the two pools
            // never run at once; the overlapped tick runs them side by side, its water on
            // a pool of its own split's size (`SimConfig::overlap_split`).
            water::prepare_pool(threads);
            water::prepare_pool(config.overlap_split().0);
        }

        // Founding grows these vectors geometrically. Retain their elements, not
        // the unused construction capacity, when installing the live schedule.
        let mut flora = flora;
        flora.trim_capacity();
        let mut world = world;
        if config.water_every > 1 {
            world.set_water_every(config.water_every);
        }
        // ECS-S1b: the animal layer's world is the Sim's world.
        let mut fauna = fauna;
        fauna.prepare_routes(&world.view(), config.overlap_split().1);
        // ECS-S9: the colony layer's resources and save codec (reading a load's colony state).
        // A loaded layer comes through `saved::decode_fauna`, which installed it already and
        // refused bad colony bytes as an `Err` (ASTRA-FIX-1 D1); this panics only for a layer
        // read with a bare `Fauna::load` whose colony bytes are bad.
        cubarium_voxel_colony::install(&mut fauna).unwrap_or_else(|e| {
            panic!("the animal layer's colony state does not read (load it with saved::decode_fauna): {e:#}")
        });
        let senses = senses.map(|initial| {
            fauna.install_save_ext(std::sync::Arc::new(saved::AmbientCues))
                .expect("load saved animals through saved::decode_fauna");
            fauna.ecs_mut().remove_resource::<cubarium_voxel_fauna::SavedSenses>()
                .map_or(initial, |saved| Senses::restore(saved, &world.view(), fauna.config().cue))
        });
        // CRAFT-SIM: a colony saved before the ship's goods gets them once.
        cubarium_voxel_colony::land_missing_ship_goods(&mut fauna);
        let ecs = fauna.ecs_mut();
        // The animal tick between its parts (every schedule splits it round the colony pass).
        ecs.init_resource::<BioStage>();
        ecs.init_resource::<PendingDrink>();
        // GPU-WATER-D: the water backend's state (empty until `water_backend = "gpu"` asks).
        ecs.init_resource::<WaterBackendState>();
        ecs.insert_resource(cubarium_voxel_colony::Geometry::new(world.config()));
        // A restored world can open paused, before the colony's first Commit.
        cubarium_voxel_colony::marks::publish(ecs, &world.view());
        ecs.insert_resource(VoxelWorld(world));
        ecs.insert_resource(FloraLayer(flora));
        ecs.insert_resource(config);
        if let Some(senses) = senses {
            ecs.insert_resource(SenseField(senses));
        }

        let mut substep = Schedule::new(Substep);
        substep.set_executor(SingleThreadedExecutor::new());
        substep.add_systems((sys_infiltrate, sys_fall, sys_exchange.run_if(water_due)).chain());
        ecs.add_schedule(substep);

        let mut tick = Schedule::new(Tick);
        tick.set_executor(SingleThreadedExecutor::new());
        tick.configure_sets(
            (
                TickPhase::Begin,
                TickPhase::Water,
                TickPhase::Flora,
                TickPhase::Fauna,
                TickPhase::Settle,
                TickPhase::Commit,
                TickPhase::Advance,
                TickPhase::Sample,
            )
                .chain(),
        );
        // A training world may coarsen the lateral and groundwater phases
        // ([`cubarium_voxel::World::set_water_every`]): they then run on one tick in
        // `every`, and the vertical ones every tick as always. The run condition is the
        // world's own, so a live world pays one test per coarse phase. Drainage and the water
        // table run on the slow water clock on top of that
        // (`Config::slow_water_every`, [`cubarium_voxel::water::slow_phases`]).
        tick.add_systems(sys_begin.in_set(TickPhase::Begin));
        tick.add_systems(
            (
                // GPU-WATER-D: the GPU backend, when on, steps the weather's rain and the
                // substeps; the CPU's systems below then skip them.
                sys_gpu_water,
                sys_rain.run_if(cpu_weather),
                sys_evaporate.run_if(cpu_weather),
                sys_substeps.run_if(cpu_substeps),
                sys_dry_soil.run_if(slow_water_due),
                sys_drain.run_if(slow_water_due),
                sys_water_table.run_if(slow_water_due),
                sys_core_draw.run_if(water_due),
                sys_core_return.run_if(water_due),
                sys_spring.run_if(water_due),
                sys_outlet.run_if(water_due),
            )
                .chain()
                .in_set(TickPhase::Water),
        );
        tick.add_systems(sys_flora.in_set(TickPhase::Flora));
        add_fauna_split(&mut tick);
        tick.add_systems(sys_fauna_settle.in_set(TickPhase::Settle));
        tick.add_systems((sys_colony_commit, sys_wild_drink_commit).chain().in_set(TickPhase::Commit));
        tick.add_systems(sys_advance.in_set(TickPhase::Advance));
        ecs.add_schedule(tick);

        // The overlapped tick: the water leg on the thread that runs the schedule (its
        // exchange scratch is per thread and world-sized), the plant and animal leg on a
        // compute-pool worker beside it, reading the read copy; the barrier after both.
        // At one thread, finish biology before water and settle its drink at that barrier.
        let mut overlap = Schedule::new(OverlapTick);
        if threads > 1 {
            overlap.set_executor(MultiThreadedExecutor::new());
        } else {
            overlap.set_executor(SingleThreadedExecutor::new());
        }
        overlap.configure_sets(
            (
                TickPhase::Begin,
                TickPhase::Water,
                TickPhase::Settle,
                TickPhase::Commit,
                TickPhase::Advance,
                TickPhase::Sample,
            )
                .chain(),
        );
        overlap.configure_sets(
            (
                TickPhase::Begin,
                TickPhase::Flora,
                TickPhase::Colony,
                TickPhase::Fauna,
                TickPhase::Settle,
            )
                .chain(),
        );
        // The drinkers' fields: before the lend on the copied path (its journal gets a fresh
        // identity at every lend); in place they warm beside the plants' start (`in_place_bio`).
        overlap.add_systems((sys_begin, sys_warm_wild_drinkers.run_if(copied_overlap), sys_read_copy.run_if(copied_overlap)).chain().in_set(TickPhase::Begin));
        overlap.add_systems((
            sys_water_leg.run_if(copied_overlap),
            sys_water_in_place.run_if(bevy_ecs::schedule::common_conditions::not(copied_overlap)),
        ).in_set(TickPhase::Water).in_set(WaterLeg));
        overlap.add_systems(
            (sys_bio_begin, sys_bio_reads)
                .chain()
                .run_if(copied_overlap)
                .in_set(TickPhase::Flora),
        );
        overlap.add_systems(
            sys_colony_lagged
                .run_if(copied_overlap)
                .in_set(TickPhase::Colony),
        );
        overlap.add_systems(
            sys_bio_finish
                .run_if(copied_overlap)
                .in_set(TickPhase::Fauna),
        );
        overlap.add_systems(
            sys_withdraw
                .after(TickPhase::Water)
                .after(TickPhase::Flora)
                .before(TickPhase::Settle),
        );
        overlap.add_systems((sys_settle, sys_fauna_settle).chain().in_set(TickPhase::Settle));
        overlap.add_systems((sys_colony_commit, sys_wild_drink_commit).chain().in_set(TickPhase::Commit));
        overlap.add_systems(sys_advance.in_set(TickPhase::Advance));
        ecs.add_schedule(overlap);

        // The static arena: the same split fauna tick and `sys_advance`, with no `Begin`, no
        // `Water` and no `Flora`. Nothing in the skipped legs is a rule of the fauna tick,
        // so an animal cannot tell which schedule stepped it except that the world around
        // it never moved.
        let mut stat = Schedule::new(StaticTick);
        stat.set_executor(SingleThreadedExecutor::new());
        stat.configure_sets((TickPhase::Fauna, TickPhase::Settle, TickPhase::Commit, TickPhase::Advance, TickPhase::Sample).chain());
        add_fauna_split(&mut stat);
        stat.add_systems(sys_fauna_settle.in_set(TickPhase::Settle));
        stat.add_systems((sys_colony_commit, sys_wild_drink_commit).chain().in_set(TickPhase::Commit));
        stat.add_systems(sys_advance.in_set(TickPhase::Advance));
        ecs.add_schedule(stat);

        // Frozen water: the static schedule plus the live plant leg, in the live order.
        let mut frozen = Schedule::new(FrozenWaterTick);
        frozen.set_executor(SingleThreadedExecutor::new());
        frozen.configure_sets(
            (
                TickPhase::Flora,
                TickPhase::Fauna,
                TickPhase::Settle,
                TickPhase::Commit,
                TickPhase::Advance,
                TickPhase::Sample,
            )
                .chain(),
        );
        frozen.add_systems(sys_flora.in_set(TickPhase::Flora));
        add_fauna_split(&mut frozen);
        frozen.add_systems(sys_fauna_settle.in_set(TickPhase::Settle));
        frozen.add_systems((sys_colony_commit, sys_wild_drink_commit).chain().in_set(TickPhase::Commit));
        frozen.add_systems(sys_advance.in_set(TickPhase::Advance));
        ecs.add_schedule(frozen);

        let mut sim = Sim {
            fauna,
            mode: ScheduleMode::Live,
        };
        // GOAL-LINE: a loaded colony's goals checked at once (a save from before starts at goal 1).
        sim.advance_goals();
        sim
    }

    /// Construct the live receptors before the first tick. Founders and saves
    /// predating cue history settle against the initial stocks.
    pub fn with_live_senses(world: cubarium_voxel::World, flora: Flora, mut fauna: Fauna, config: SimConfig) -> Sim {
        fauna.install_save_ext(std::sync::Arc::new(saved::AmbientCues)).expect("load saved animals through saved::decode_fauna");
        let senses = if let Some(saved) = fauna.ecs_mut().remove_resource::<cubarium_voxel_fauna::SavedSenses>() {
            Senses::restore(saved, &world.view(), fauna.config().cue)
        } else {
            let mut initial = Senses::with_cue(fauna.config().cue);
            initial.settle(&world.view(), &flora.view());
            initial
        };
        Sim::new(world, flora, fauna, config, Some(senses))
    }

    /// **The ambient assembly** of founded layers: the sense field settled against them as
    /// they stand, the live schedule, and — under a closed water budget — the outlet
    /// opened, because there it is the return flow into the atmosphere, not an export,
    /// and a closed world without it never starts its cycle. What a founded world (the
    /// host's, a live training world, a study's) runs as from its first tick.
    pub fn ambient(
        world: cubarium_voxel::World,
        flora: Flora,
        fauna: Fauna,
        config: SimConfig,
    ) -> Sim {
        let mut sim = Sim::with_live_senses(world, flora, fauna, config);
        if sim.world().config().closed_water_budget && !sim.world().outlet_open() {
            sim.world_mut()
                .apply(cubarium_voxel::Command::SetOutlet { open: true });
        }
        sim
    }

    /// Build the layers and wire them into a [`Sim`] in [`ScheduleMode::Static`]: the static
    /// arena's entry point. Everything else is [`Sim::new`].
    ///
    /// The static arena's own [`Senses`] is built and **settled here**, before any tick can
    /// sample it: at most 120 field updates, stopping early on convergence, in the same
    /// update order the tick itself uses. The cost is part of this construction — the setup
    /// the benchmark charges — and the field then evolves inside the tick at its own
    /// cadence. A caller that has already settled a field for this exact source layout
    /// passes it to [`Sim::new_static_prepared`] instead of paying again.
    pub fn new_static(
        world: cubarium_voxel::World,
        flora: Flora,
        fauna: Fauna,
        config: SimConfig,
    ) -> Sim {
        let mut sim = Sim::new(world, flora, fauna, config, None);
        sim.mode = ScheduleMode::Static;
        // Settle against the layers as they stand, then hold the field as a resource.
        let (w, f) = (sim.world(), sim.flora());
        let mut senses = Senses::with_cue(sim.fauna().config().cue);
        senses.settle(&w.view(), &f.view());
        // Terrain, water and growth are frozen here: the cone occupancy is held across
        // controller stages and patched from bites and deaths (cone-speed item 4), and
        // the light receptor is memoed per standing face.
        senses.hold_cone();
        senses.hold_light();
        sim.fauna.ecs_mut().insert_resource(SenseField(senses));
        sim
    }

    /// [`Sim::new_static`] with a caller-prepared [`Senses`]: a field settled earlier for
    /// this exact source layout — the same frozen terrain and the same resource stocks, or
    /// the prepared state is wrong — reused instead of re-settled. The per-body trend
    /// stores are cleared here whatever the caller passed: they are episode-private, and a
    /// stale trend history would read a false gradient on a new episode's first sample.
    pub fn new_static_prepared(
        world: cubarium_voxel::World,
        flora: Flora,
        fauna: Fauna,
        config: SimConfig,
        mut senses: Senses,
    ) -> Sim {
        let mut sim = Sim::new(world, flora, fauna, config, None);
        sim.mode = ScheduleMode::Static;
        senses.reset_trends();
        senses.hold_cone();
        senses.hold_light();
        sim.fauna.ecs_mut().insert_resource(SenseField(senses));
        sim
    }

    /// Build the three layers from their configs and wire them up: the ordinary entry
    /// point.
    pub fn from_configs(
        voxel: cubarium_voxel::Config,
        flora: cubarium_voxel_flora::FloraConfig,
        fauna: cubarium_voxel_fauna::FaunaConfig,
        config: SimConfig,
    ) -> Sim {
        Sim::new(
            cubarium_voxel::World::new(voxel),
            Flora::new(flora),
            Fauna::new(fauna),
            config,
            None,
        )
    }

    /// One coupled tick: the whole [`Tick`] schedule.
    ///
    /// Equivalent to the sequence `water::step(&mut world, threads);
    /// flora.step_clocked(&mut world, threads); fauna.step(&world, &mut flora);
    /// world.advance_tick();` — the layers' own `step`s, which the core fixtures drive —
    /// with the water leg unrolled into its phases. The world's clock moves last, so the
    /// plant clock reads the tick the water read ([`cubarium_voxel_flora::FloraConfig::step_every`]).
    ///
    /// **What did not parallelise, and what blocks it.** Stated here because a reader of
    /// the bench table needs it:
    ///
    /// - `rain`, `evaporate`, `infiltrate`, `fall`, `drain`: every one of them writes free
    ///   or pore water through `add_free`/`take_free`/`add_pore`/`take_pore`, and those
    ///   maintain [`cubarium_voxel`]'s two `CellSet`s — one shared `Vec` plus a dense slot
    ///   array, with swap-removal. Two threads inserting into it cannot both be right.
    ///   Splitting the sets per band is a data-structure change, not a scheduling one.
    /// - `water_table`: its module doc makes the share order a **rule** — "within a step
    ///   the fill runs bottom-up in index order, which is also the order a scarce stock is
    ///   shared in". Parallelising it would change who gets the last of a nearly empty
    ///   aquifer, which is a rule change and not mine.
    /// - `spring`, `outlet`: one cell each.
    /// - `flora`: split since the plant-phase package
    ///   (`design/handoffs/voxel-phase-overlap-2026-09-24.md`, option 1) — light (layers,
    ///   shade index, sky pass, receivers), the drink (read, per-voxel totals and plan by
    ///   voxel band, credits), the feed's wants, growth, drowning and the crown cache run
    ///   over `threads`. Left serial: the chained tick's withdrawals (each a world command),
    ///   the feed's pool withdrawals, deaths, decomposition, the seed bank and propagation.
    pub fn step(&mut self) {
        // ARRIVAL: once a world day, between ticks, the pending roster's readiness check
        // (`arrival::check`); a lineage that arrives is introduced before the reconcile below
        // gives its bodies their entities. Every other tick this is one comparison.
        if matches!(self.mode, ScheduleMode::Live) && self.fauna.arrivals().due(arrival::now_s(self.world())) {
            self.with_layers_mut(|world, flora, fauna| arrival::check(world, flora, fauna));
        }
        // ECS-S1b: what a host changed between ticks (an introduction, an edit) gets its
        // entities before the tick's first component-mode stage.
        self.fauna.reconcile();
        let mode = self.mode;
        let ecs = self.fauna.ecs_mut();
        match mode {
            ScheduleMode::Live if ecs.resource::<SimConfig>().overlap => {
                let world = &ecs.resource::<VoxelWorld>().0;
                let gpu = cfg!(feature = "gpu-water")
                    && world.config().water_backend == cubarium_voxel::WaterBackend::Gpu
                    && !ecs.resource::<WaterBackendState>().is_off()
                    && water::gpu::unsupported(world).is_none();
                let needs_copy = !gpu && !serial_overlap(ecs.resource::<SimConfig>()) && !in_place_override();
                if needs_copy && !ecs.contains_resource::<LaggedWorld>() {
                    let copy = world.clone_for_read();
                    ecs.insert_resource(LaggedWorld(copy));
                    ecs.init_resource::<Lend>();
                } else if !needs_copy {
                    ecs.remove_resource::<LaggedWorld>();
                    ecs.remove_resource::<Lend>();
                }
                ecs.run_schedule(OverlapTick)
            }
            ScheduleMode::Live => {
                ecs.remove_resource::<LaggedWorld>();
                ecs.remove_resource::<Lend>();
                ecs.run_schedule(Tick)
            }
            ScheduleMode::Static => ecs.run_schedule(StaticTick),
            ScheduleMode::FrozenWater => ecs.run_schedule(FrozenWaterTick),
        }
        self.advance_goals();
    }

    /// **GOAL-LINE: the demo's staged goals advanced** from what the colony holds now
    /// ([`cubarium_voxel_colony::goals::advance`]). [`Sim::step`] runs it after every tick and a
    /// new or loaded Sim once; a host calls it after a change between ticks it wants seen at once.
    /// Whether they changed. Between ticks only.
    pub fn advance_goals(&mut self) -> bool {
        let ecs = self.fauna.ecs();
        let open = ecs.get_resource::<cubarium_voxel_colony::ColonyState>().is_some_and(|s| s.goals.done < cubarium_voxel_colony::goals::COUNT);
        if !open {
            return false;
        }
        self.with_layers_mut(|world, _, fauna| cubarium_voxel_colony::goals::advance(fauna, &world.view()))
    }

    /// **One water-and-weather tick** (map editor 2 contract §1): exactly
    /// [`cubarium_voxel::water::step`] then `advance_tick` on the Sim's world, at the Sim's
    /// water thread count — rain, weather, evaporation, the substeps, the drain, the table,
    /// the spring and the outlet. No plant, animal or colony system runs and the animal
    /// layer is not reconciled. Any [`LaggedWorld`] read copy is dropped, so an overlapped
    /// tick after this can never read a stale copy (the next one makes a fresh copy).
    pub fn step_water(&mut self) {
        let ecs = self.fauna.ecs_mut();
        ecs.remove_resource::<LaggedWorld>();
        ecs.remove_resource::<Lend>();
        #[cfg(feature = "gpu-water")]
        if let Some(leg) = ecs.resource_mut::<WaterBackendState>().leg.as_mut() {
            leg.reset();
        }
        let threads = water_threads(ecs.resource::<SimConfig>(), ecs.get_resource::<WaterPool>());
        let world = &mut ecs.resource_mut::<VoxelWorld>().into_inner().0;
        water::step(world, threads);
        world.advance_tick();
    }

    /// Force one **static arena** tick whatever the mode: no `Begin`, `Water` or `Flora`
    /// leg, just the fauna leg and the clock. This is the static schedule's own system
    /// (the split fauna tick, `add_fauna_split`, with the arena's [`SenseField`]
    /// threaded through), so a static episode uses the production fauna path with the
    /// field its construction settled.
    pub fn step_static(&mut self) {
        self.fauna.reconcile();
        self.fauna.ecs_mut().run_schedule(StaticTick);
    }

    /// **Dev op (ECS-S9): make body `id` a colonist** of the placeholder colony
    /// ([`cubarium_voxel_colony::make_colonist`]): a standing founder body, which keeps its
    /// lineage's body and rules. Between ticks only.
    pub fn make_colonist(&mut self, id: u64) -> Result<(), String> {
        cubarium_voxel_colony::make_colonist(&mut self.fauna, id)
    }

    /// **Dev op (COLONIST-BODY): place a new colonist** — a body of the colonist lineage
    /// ([`cubarium_voxel_fauna::Founder::Colonist`]), grown, its reserve and stomach full — at
    /// `at` (as [`crate::edit::Edit::place_animal`] snaps it), a member of the placeholder
    /// colony ([`cubarium_voxel_colony::make_colonist`]). It makes matter (a god tool's, booked
    /// `introduced_*_in`), so it is never gameplay. Its id, or why not (nothing changed).
    /// Between ticks only.
    pub fn spawn_colonist(&mut self, at: crate::edit::At, heading_rad: f64) -> Result<u64, String> {
        self.spawn_colonist_arriving(at, heading_rad, 1.0, 1.0)
    }

    /// **LANDING-PROVISIONS: the landing party's size** unless told otherwise
    /// (`fauna.settlement.landing.party`).
    pub fn landing_party(&self) -> u32 {
        self.fauna.config().settlement.landing.party
    }

    /// **LANDING-PROVISIONS: a landing's meals** for `party` colonists into colony store `store`
    /// ([`cubarium_voxel_colony::provision`]), a world day this world's `DayClock::day_s`.
    /// Booked `landed_in` in the colony's books. What it put in. Between ticks only.
    pub fn provision_landing(&mut self, store: u64, party: u32) -> Result<cubarium_voxel_flora::Taken, String> {
        let day_s = self.world().config().day.day_s();
        cubarium_voxel_colony::provision(&mut self.fauna, store, party, day_s)
    }

    /// **A landing** (LANDING-PROVISIONS): `n` colonists (none: the landing party knob) round
    /// `at` (metres), with their store and its provisions. The store is placed at the first
    /// colonist when the colony has none (ORDERS-UI-LIVE: without one no drone can fly an order
    /// out); otherwise the meals go into the colony's first store, the drones' origin. The
    /// first colonist's id and how many landed (a valid request can exhaust suitable places:
    /// the actual count). The party arrives at mixed ages ([`Sim::land_with`]). Between ticks
    /// only.
    pub fn land(&mut self, at: [f64; 3], n: Option<u32>) -> Result<(Option<u64>, u32), String> {
        self.land_with(at, n, cubarium_voxel_fauna::ArrivalAge::Mixed)
    }

    /// **[`Sim::land`] with the party's ages** (SUMMON-AGES): every colonist of the landing
    /// arrives as `ages` says ([`cubarium_voxel_fauna::ArrivalAge`]). Between ticks only.
    pub fn land_with(&mut self, at: [f64; 3], n: Option<u32>, ages: cubarium_voxel_fauna::ArrivalAge) -> Result<(Option<u64>, u32), String> {
        self.with_layers_mut(|world, flora, fauna| land_layers(world, flora, fauna, at, n, ages))
    }

    /// **SUMMON-READY: whether this world is ready for the landing party**
    /// ([`cubarium_voxel_colony::readiness::report`], the party knob), at its best site.
    pub fn readiness(&self) -> cubarium_voxel_colony::readiness::Readiness {
        cubarium_voxel_colony::readiness::report(self.world(), self.flora(), &self.fauna, self.landing_party())
    }

    /// **SUMMON-READY: summon the colonists** — the landing party, with its provisions
    /// ([`Sim::land`]), at the site the readiness check judged best. Refused with the check's
    /// words while the world is not ready, and refused once the world has colonists (one party a
    /// world, as the app's menu offers it; SUMMON-TESTS). The readiness it landed on and what
    /// [`Sim::land`] said. The party arrives as young adults ([`Sim::summon_with`]). Between
    /// ticks only.
    pub fn summon(&mut self) -> Result<(cubarium_voxel_colony::readiness::Readiness, Option<u64>, u32), String> {
        self.summon_with(cubarium_voxel_fauna::ArrivalAge::Young)
    }

    /// **[`Sim::summon`] with the party's ages** (SUMMON-AGES, Wrysk 2026-10-25): young adults
    /// (an easy start: everyone a full life) or mixed ages (a steady population's: some old).
    /// The same refusals and return. Between ticks only.
    pub fn summon_with(&mut self, ages: cubarium_voxel_fauna::ArrivalAge) -> Result<(cubarium_voxel_colony::readiness::Readiness, Option<u64>, u32), String> {
        if !cubarium_voxel_colony::colonists(&self.fauna).is_empty() {
            return Err("colonists are already here".to_string());
        }
        let r = self.readiness();
        let Some(at) = r.site.filter(|_| r.ready) else {
            return Err(r.why());
        };
        let (first, count) = self.land_with(at, Some(r.party), ages)?;
        Ok((r, first, count))
    }

    /// **Dev op (COLONY-QUICKS): [`Sim::spawn_colonist`] with its arrival set** — its reserve
    /// as a fraction of what its body carries and its stomach as a fraction of its capacity,
    /// each `0..=1` (`1.0, 1.0` is `spawn_colonist`). A quick's fixture (a hungry arrival
    /// for an eat check), never the game's placement.
    pub fn spawn_colonist_arriving(&mut self, at: crate::edit::At, heading_rad: f64, reserve: f64, stomach: f64) -> Result<u64, String> {
        self.spawn_colonist_aged(at, heading_rad, reserve, stomach, cubarium_voxel_fauna::ArrivalAge::Mixed)
    }

    /// [`Sim::spawn_colonist_arriving`] at `age` (SUMMON-AGES: a landing's ages).
    fn spawn_colonist_aged(
        &mut self,
        at: crate::edit::At,
        heading_rad: f64,
        reserve: f64,
        stomach: f64,
        age: cubarium_voxel_fauna::ArrivalAge,
    ) -> Result<u64, String> {
        let spec = cubarium_voxel_fauna::BodySpec { fullness: Some(reserve), stomach: Some(stomach), heading_rad, age, ..cubarium_voxel_fauna::BodySpec::default() };
        match self.edit(|e| e.place_animal(cubarium_voxel_fauna::Founder::Colonist, at, spec))? {
            cubarium_voxel_fauna::Placed::Body { id, .. } => Ok(id),
            other => Err(format!("a colonist placement made {other:?}")),
        }
    }

    /// **Dev op (COLONY-BRIDGE): set colonist `id`'s job** — a probe, not gameplay
    /// ([`cubarium_voxel_colony::set_job`]). Between ticks only.
    pub fn set_colonist_job(&mut self, id: u64, job: cubarium_voxel_colony::Job) -> Result<(), String> {
        cubarium_voxel_colony::set_job(&mut self.fauna, id, job)
    }

    /// Colony P1 (CONTRACT, §2.7.5): **the newest published colony marks** — designations,
    /// blueprint ghosts, pending cells, loose items, stores and workbenches — one immutable,
    /// versioned value the Commit publishes when they change (version 0: none yet). The live
    /// hook hands it to the snapshot beside the three views; it never dirties a brick.
    pub fn colony_marks(&self) -> std::sync::Arc<cubarium_voxel_colony::ColonyMarks> {
        cubarium_voxel_colony::marks(&self.fauna)
    }

    /// Which schedule [`Sim::step`] runs.
    pub fn mode(&self) -> ScheduleMode {
        self.mode
    }

    /// Select the live or static schedule.
    pub fn set_mode(&mut self, mode: ScheduleMode) {
        self.mode = mode;
        // What the senses may hold depends on what the schedule freezes. The held cone
        // occupancy pays only while plants are frozen: with the plant leg running every
        // stand's crown moves between stages and a held grid would be rebuilt whole every
        // stage, dearer than the per-stage window. The light memo reads terrain alone, so
        // frozen water keeps it; the live schedule holds neither, as it never did.
        if let Some(mut field) = self.fauna.ecs_mut().get_resource_mut::<SenseField>() {
            let senses = &mut field.0;
            match mode {
                ScheduleMode::Static => {
                    senses.hold_cone();
                    senses.hold_light();
                }
                ScheduleMode::FrozenWater => {
                    senses.release_cone();
                    senses.hold_light();
                }
                ScheduleMode::Live => {
                    senses.release_cone();
                    senses.release_light();
                }
            }
        }
    }

    /// Turn [`SimConfig::overlap`] on or off between ticks. Nothing is pending at a tick
    /// boundary, so either tick can follow either.
    pub fn set_overlap(&mut self, on: bool) {
        self.fauna.ecs_mut().resource_mut::<SimConfig>().overlap = on;
    }

    /// Add systems to [`TickPhase::Sample`]: a host's observers, run once per tick after
    /// every layer has stepped. The live schedules only — the chained and the overlapped
    /// tick both get them, hence `Clone`; [`Sim::add_static_samplers`] is the static
    /// schedule's.
    pub fn add_samplers<M>(
        &mut self,
        systems: impl IntoScheduleConfigs<ScheduleSystem, M> + Clone,
    ) {
        let again = systems.clone();
        self.fauna.ecs_mut().schedule_scope(Tick, |_, schedule| {
            schedule.add_systems(systems.in_set(TickPhase::Sample));
        });
        self.fauna.ecs_mut().schedule_scope(OverlapTick, |_, schedule| {
            schedule.add_systems(again.in_set(TickPhase::Sample));
        });
    }

    /// Add systems to **both live schedules**, placed by the caller (`.in_set(...)`): a
    /// harness's hook inside a phase. `make` is called once per schedule.
    pub fn add_live_systems<M, S: IntoScheduleConfigs<ScheduleSystem, M>>(
        &mut self,
        make: impl Fn() -> S,
    ) {
        self.fauna.ecs_mut().schedule_scope(Tick, |_, schedule| {
            schedule.add_systems(make());
        });
        self.fauna.ecs_mut().schedule_scope(OverlapTick, |_, schedule| {
            schedule.add_systems(make());
        });
    }

    /// Add systems to [`TickPhase::Sample`] of the **static** schedule. A caller that runs
    /// a static arena and wants per-tick observers uses this; the same system shape as
    /// [`Sim::add_samplers`], on the other schedule.
    pub fn add_static_samplers<M>(&mut self, systems: impl IntoScheduleConfigs<ScheduleSystem, M>) {
        self.fauna.ecs_mut().schedule_scope(StaticTick, |_, schedule| {
            schedule.add_systems(systems.in_set(TickPhase::Sample));
        });
    }

    pub fn config(&self) -> SimConfig {
        *self.fauna.ecs().resource::<SimConfig>()
    }

    /// **This world's** in-phase worker count from the next tick on
    /// (`design/handoffs/tail-threads-2026-10-03.md`): several sims in one process can each
    /// take a different count, and change it between ticks, with no process-global.
    /// Execution only, like [`SimConfig::threads`]. A count above one makes sure the water's
    /// rayon pool of that size exists; the compute pool is process-global and sized by its
    /// first user, so a host that will raise counts later builds it at full size first
    /// ([`prepare_compute_pool`]). The overlapped tick keeps the executor it was built with:
    /// a sim built at one thread runs that schedule's two legs one after the other.
    pub fn set_threads(&mut self, threads: usize) {
        let threads = threads.max(1);
        let mut config = self.fauna.ecs_mut().resource_mut::<SimConfig>();
        if config.threads == threads {
            return;
        }
        config.threads = threads;
        let water = config.overlap_split().0;
        if threads > 1 {
            prepare_compute_pool(threads);
            water::prepare_pool(threads);
            water::prepare_pool(water);
        }
    }

    /// Run this sim's chained-tick water phases on the process's pool of `workers` (when
    /// wider than [`SimConfig::threads`] and the sim is not serial), `None` to go back to
    /// [`SimConfig::threads`]'s pool. See [`WaterPool`]; the overlapped tick's water leg
    /// keeps [`SimConfig::overlap_split`].
    pub fn set_water_pool(&mut self, workers: Option<usize>) {
        match workers {
            Some(n) if n > 1 => {
                water::prepare_pool(n);
                self.fauna.ecs_mut().insert_resource(WaterPool(n));
            }
            _ => {
                self.fauna.ecs_mut().remove_resource::<WaterPool>();
            }
        }
    }

    pub fn world(&self) -> &cubarium_voxel::World {
        &self.fauna.ecs().resource::<VoxelWorld>().0
    }

    /// GPU-WATER-D: the water backend's state (what ran this tick, the last GPU tick's numbers).
    pub fn water_backend(&self) -> &WaterBackendState {
        self.fauna.ecs().resource::<WaterBackendState>()
    }

    pub fn world_mut(&mut self) -> &mut cubarium_voxel::World {
        &mut self.fauna.ecs_mut().resource_mut::<VoxelWorld>().into_inner().0
    }

    pub fn flora(&self) -> &Flora {
        &self.fauna.ecs().resource::<FloraLayer>().0
    }

    pub fn flora_mut(&mut self) -> &mut Flora {
        &mut self.fauna.ecs_mut().resource_mut::<FloraLayer>().into_inner().0
    }

    pub fn fauna(&self) -> &Fauna {
        &self.fauna
    }

    /// The animal layer's owner. A write through it marks the roster ahead of the bodies
    /// (`cubarium_voxel_fauna::ecs`); the next tick picks it up. Never replace it wholesale:
    /// its world is the Sim's.
    pub fn fauna_mut(&mut self) -> &mut Fauna {
        &mut self.fauna
    }

    /// The world and both layers at once, for a caller that has to read all three
    /// together — a presenter, a harness observer, a conservation check.
    pub fn layers(&self) -> (&cubarium_voxel::World, &Flora, &Fauna) {
        (self.world(), self.flora(), self.fauna())
    }

    /// The world and both layers mutably at once, for the command plumbing that seeds a
    /// stand or introduces an animal against the world it stands in. Three nested
    /// ECS-S1b: the animal layer owns the Sim's world, so the voxel and plant layers are
    /// taken out of it for the call (as a `resource_scope` does) and put back after.
    pub fn with_layers_mut<R>(
        &mut self,
        f: impl FnOnce(&mut cubarium_voxel::World, &mut Flora, &mut Fauna) -> R,
    ) -> R {
        let ecs = self.fauna.ecs_mut();
        let mut w = ecs.remove_resource::<VoxelWorld>().expect("the Sim holds its voxel world");
        let mut fl = ecs.remove_resource::<FloraLayer>().expect("the Sim holds its plant layer");
        let out = f(&mut w.0, &mut fl.0, &mut self.fauna);
        let ecs = self.fauna.ecs_mut();
        ecs.insert_resource(w);
        ecs.insert_resource(fl);
        out
    }

    /// The bevy world, for a host that wants to add its own resources and samplers.
    pub fn ecs(&mut self) -> &mut World {
        self.fauna.ecs_mut()
    }

    /// The static arena's settled litter field, if this sim holds one: read-only, for a
    /// benchmark that wants the settle cost separated or a driver that wants to cache a
    /// prepared copy for an unchanged source layout (clone it and [`Senses::reset_trends`]
    /// the copy, or hand it to [`Sim::new_static_prepared`]). `None` when this sim holds
    /// no field: every static arena has one, and a live schedule has one only when its
    /// caller gave [`Sim::new`] a settled [`Senses`].
    pub fn senses(&self) -> Option<&Senses> {
        self.fauna.ecs().get_resource::<SenseField>().map(|s| &s.0)
    }
}

// ------------------------------------------------------------------ the systems
//
// One per phase, each a thin call into the layer that owns the rule. The phase order is
// the chain above; nothing here decides anything.

fn water_due(w: Res<VoxelWorld>) -> bool {
    w.0.water_due()
}

/// The slow water clock's ticks ([`cubarium_voxel::World::slow_water_due`]).
fn slow_water_due(w: Res<VoxelWorld>) -> bool {
    w.0.slow_water_due()
}

fn sys_begin(mut w: ResMut<VoxelWorld>) {
    water::begin(&mut w.0);
}

fn sys_rain(mut w: ResMut<VoxelWorld>, config: Res<SimConfig>, pool: Option<Res<WaterPool>>) {
    water::rain_with(&mut w.0, water_threads(&config, pool.as_deref()));
}

fn sys_evaporate(mut w: ResMut<VoxelWorld>, config: Res<SimConfig>, pool: Option<Res<WaterPool>>) {
    water::evaporate_with(&mut w.0, water_threads(&config, pool.as_deref()));
}

/// The free-water substep loop: the [`Substep`] schedule, run `water_substeps` times.
///
/// An exclusive system, because running a schedule needs the whole world. The substep
/// count and `sub_dt` come off the world's own config, exactly as
/// [`cubarium_voxel::water::step`] reads them.
fn sys_substeps(ecs: &mut World) {
    let substeps = ecs
        .resource::<VoxelWorld>()
        .0
        .config()
        .water_substeps
        .max(1);
    for _ in 0..substeps {
        ecs.run_schedule(Substep);
    }
}

/// **A sim's water on a wider pool** than its own thread count
/// ([`Sim::set_water_pool`]): absent, the chained tick's water phases run on the process's
/// pool of [`SimConfig::threads`] workers, which every sim at that count shares. A runner
/// that splits the machine among several worlds gives each world's water the one
/// full-size pool instead, so worlds at the same count do not crowd one small pool while
/// the rest of the machine idles. Execution only.
#[derive(Resource, Clone, Copy, Debug)]
pub struct WaterPool(pub usize);

/// The chained tick's water worker count: one when the sim runs serially, else its
/// [`WaterPool`] when that is wider than [`SimConfig::threads`].
fn water_threads(config: &SimConfig, pool: Option<&WaterPool>) -> usize {
    match (config.threads, pool) {
        (0 | 1, _) => 1,
        (n, Some(p)) => n.max(p.0),
        (n, None) => n,
    }
}

fn sys_infiltrate(mut w: ResMut<VoxelWorld>, config: Res<SimConfig>, pool: Option<Res<WaterPool>>) {
    let substeps = w.0.config().water_substeps.max(1);
    let sub_dt = cubarium_voxel::DT / substeps as f64;
    water::infiltrate(&mut w.0, sub_dt, water_threads(&config, pool.as_deref()));
}

fn sys_fall(mut w: ResMut<VoxelWorld>, config: Res<SimConfig>, pool: Option<Res<WaterPool>>) {
    water::fall(&mut w.0, water_threads(&config, pool.as_deref()));
}

fn sys_exchange(mut w: ResMut<VoxelWorld>, config: Res<SimConfig>, pool: Option<Res<WaterPool>>) {
    water::exchange(&mut w.0, water_threads(&config, pool.as_deref()));
}

/// The dry season's sun drying the topsoil, on the slow water clock before drainage
/// ([`water::dry_soil`], as `water::slow_phases` orders it).
fn sys_dry_soil(mut w: ResMut<VoxelWorld>, config: Res<SimConfig>, pool: Option<Res<WaterPool>>) {
    let n = w.0.slow_water_steps();
    water::dry_soil(&mut w.0, water_threads(&config, pool.as_deref()), n);
}

/// The Core's draw on the dry season's sky, every water step before the spring
/// ([`water::core_draw`], as `water::slow_phases` orders it).
fn sys_core_draw(mut w: ResMut<VoxelWorld>) {
    water::core_draw(&mut w.0);
}

/// The Core's return of the dry season's vapour to the sky once the season is over, every
/// water step after the draw ([`water::core_return`], as `water::slow_phases` orders it).
fn sys_core_return(mut w: ResMut<VoxelWorld>) {
    water::core_return(&mut w.0);
}

fn sys_drain(mut w: ResMut<VoxelWorld>, config: Res<SimConfig>, pool: Option<Res<WaterPool>>) {
    let n = w.0.slow_water_steps();
    water::drain_over(&mut w.0, water_threads(&config, pool.as_deref()), n);
}

fn sys_water_table(mut w: ResMut<VoxelWorld>, config: Res<SimConfig>, pool: Option<Res<WaterPool>>) {
    let n = w.0.slow_water_steps();
    water::water_table_over(&mut w.0, water_threads(&config, pool.as_deref()), n);
}

fn sys_spring(mut w: ResMut<VoxelWorld>) {
    water::spring(&mut w.0);
}

fn sys_outlet(mut w: ResMut<VoxelWorld>) {
    water::outlet(&mut w.0);
}

fn sys_flora(mut w: ResMut<VoxelWorld>, mut flora: ResMut<FloraLayer>, config: Res<SimConfig>) {
    // On the plant clock (`FloraConfig::step_every`): most ticks only move its counter.
    flora.0.step_clocked(&mut w.0, config.threads);
}

/// The **live** fauna leg. With a [`SenseField`] in the world — the seeded habitat's
/// settled litter field, handed to [`Sim::new`] — it steps through
/// [`Fauna::step_with_senses`], so the field updates at its own cadence from the living
/// flora before any controller samples it. Without one it is
/// [`Fauna::step_with`], byte for byte the senses-free path this system always was.
/// ECS-S9: the animal tick on the chained, static and frozen-water schedules, split round the
/// colony boundary: [`sys_fauna_reads`] (the start and the read side), [`TickPhase::Colony`]
/// ([`sys_colony_live`]), then [`sys_fauna_finish`] (the writes). The three parts in that order
/// are the whole `Fauna::step_with_senses` (`step_with` with no senses) and the colony's jobs.
fn add_fauna_split(schedule: &mut Schedule) {
    schedule.configure_sets(
        TickPhase::Colony
            .in_set(TickPhase::Fauna)
            .after(sys_fauna_reads)
            .before(sys_fauna_finish),
    );
    schedule.add_systems((sys_warm_wild_drinkers, sys_fauna_reads, sys_fauna_finish).chain().in_set(TickPhase::Fauna));
    schedule.add_systems(sys_colony_live.in_set(TickPhase::Colony));
}

/// COLONY-BRIDGE: the colony boundary on the chained, static and frozen-water schedules, over
/// the world the animals read there (the live one).
fn sys_colony_live(w: Res<VoxelWorld>, flora: Res<FloraLayer>, mut fauna: FaunaParam, mut colony: ColonyParam) {
    colony_boundary(&mut colony, &mut fauna, &w.0, &flora.0);
}

/// COLONY-BRIDGE: the colony boundary on the overlapped tick's copied path, over the read copy
/// the animals read there.
fn sys_colony_lagged(lagged: Res<LaggedWorld>, flora: Res<FloraLayer>, mut fauna: FaunaParam, mut colony: ColonyParam) {
    colony_boundary(&mut colony, &mut fauna, &lagged.0, &flora.0);
}

/// **The colony boundary, the one call every driver makes** (after the animals' reads, before
/// their act): the systems above, and inline in [`in_place_bio`].
fn colony_boundary(colony: &mut ColonyParam, fauna: &mut FaunaParam, world: &cubarium_voxel::World, flora: &Flora) {
    cubarium_voxel::voxel_phase!(Colony, { colony.boundary(fauna, world, flora) });
}

/// Colony P1 (CONTRACT): **the colony's Commit** ([`TickPhase::Commit`]): the live world and
/// plants lent to [`cubarium_voxel_colony::commit::commit`] for the call (the same lending as
/// [`Sim::with_layers_mut`]). With no colony state it returns at once.
fn sys_colony_commit(ecs: &mut World) {
    if !ecs.contains_resource::<cubarium_voxel_colony::ColonyState>() {
        return;
    }
    let mut w = ecs.remove_resource::<VoxelWorld>().expect("the Sim holds its voxel world");
    let mut fl = ecs.remove_resource::<FloraLayer>().expect("the Sim holds its plant layer");
    // Profiled with the boundary (the voxel crate's phase list is not this slice's).
    cubarium_voxel::voxel_phase!(Colony, { cubarium_voxel_colony::commit::commit(ecs, &mut w.0, &mut fl.0) });
    ecs.insert_resource(w);
    ecs.insert_resource(fl);
}

fn sys_warm_wild_drinkers(w: Res<VoxelWorld>, mut fauna: FaunaParam, colony: Option<Res<cubarium_voxel_colony::ColonyState>>) {
    let view = w.0.view();
    let protected = colony.as_ref().map(|c| cubarium_voxel_colony::cistern_cells_in(c, &view, &fauna.core().config().settlement)).unwrap_or_default();
    fauna.warm_wild_drinkers(&view, &protected);
}

fn sys_wild_drink_commit(ecs: &mut World) {
    let core = ecs.resource::<cubarium_voxel_fauna::FaunaCore>();
    if !core.has_drink_claims() { return; }
    #[cfg(feature = "profile")]
    let _spot = cubarium_voxel::profile::spot::start("drinking.commit");
    let protected = ecs.get_resource::<cubarium_voxel_colony::ColonyState>().map(|c| {
        cubarium_voxel_colony::cistern_cells_in(c, &ecs.resource::<VoxelWorld>().0.view(), &core.config().settlement)
    }).unwrap_or_default();
    ecs.resource_scope(|ecs, mut w: Mut<VoxelWorld>| {
        cubarium_voxel_fauna::ecs::commit_wild_drinks(ecs, &mut w.0, &protected);
    });
}

fn sys_fauna_reads(
    w: Res<VoxelWorld>,
    mut flora: ResMut<FloraLayer>,
    mut fauna: FaunaParam,
    mut stage: ResMut<BioStage>,
    config: Res<SimConfig>,
    mut senses: Option<ResMut<SenseField>>,
) {
    let tick = fauna.begin_tick(&w.0, &mut flora.0, config.threads);
    fauna.read_tick(&tick, &w.0, &flora.0, senses.as_deref_mut().map(|s| &mut s.0), config.threads);
    stage.animal = Some(tick);
}

fn sys_fauna_finish(
    w: Res<VoxelWorld>,
    mut flora: ResMut<FloraLayer>,
    mut fauna: FaunaParam,
    mut stage: ResMut<BioStage>,
) {
    let tick = stage.animal.take().expect("the animal tick's reads ran this tick");
    fauna.finish_tick(tick, &w.0, &mut flora.0);
}

fn sys_fauna_settle(world: &mut World) {
    cubarium_voxel::voxel_spot!("tl.12 fauna_settle", { cubarium_voxel_fauna::ecs::settle(world) });
}

fn sys_advance(mut w: ResMut<VoxelWorld>) {
    w.0.advance_tick();
}

// ------------------------------------------------------- the overlapped tick's systems

fn serial_overlap(config: &SimConfig) -> bool {
    config.threads == 1 && config.overlap_split() == (1, 1)
}

fn copied_overlap(lagged: Option<Res<LaggedWorld>>) -> bool {
    lagged.is_some()
}

/// **Measurement only**: `CUBARIUM_OVERLAP_INPLACE=1` runs the overlapped tick in place with
/// the water on the CPU at any thread count: the plants and animals first, against the live
/// world, then the whole water leg, one after the other. That is the plant and animal leg as
/// the GPU water gives it to the game (nothing beside it but the device), so a host with no
/// card for the water times that leg as the game runs it. The tick's wall time then holds
/// the CPU water too: read it less `WaterLeg`.
fn in_place_override() -> bool {
    static ENV: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    IN_PLACE.load(std::sync::atomic::Ordering::Relaxed)
        || *ENV.get_or_init(|| std::env::var("CUBARIUM_OVERLAP_INPLACE").is_ok_and(|v| v == "1"))
}

/// Set by [`set_overlap_in_place`].
static IN_PLACE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// **Measurement and tests only**: what `CUBARIUM_OVERLAP_INPLACE=1` does, for the whole
/// process from the next tick on (as [`set_overlap_split`] pins the split).
pub fn set_overlap_in_place(on: bool) {
    IN_PLACE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Finish every biological read against the tick-start mirror. This is the
/// same pre-water world the read copy supplied. Keep the drink planned until water
/// finishes, so withdrawals and shortfalls still settle at the original barrier.
fn in_place_bio(
    world: &cubarium_voxel::World,
    flora: &mut FloraLayer,
    fauna: &mut FaunaParam,
    pending: &mut PendingDrink,
    mut senses: Option<ResMut<SenseField>>,
    colony: &mut ColonyParam,
    threads: usize,
) {
    let mut stage = BioStage::default();
    let protected = colony.cistern_cells(&world.view(), &fauna.core().config().settlement);
    stage.begin(world, flora, fauna, threads, Some(&protected));
    stage.read(world, flora, fauna, pending, senses.as_deref_mut().map(|s| &mut s.0), threads);
    cubarium_voxel::voxel_spot!("tl.6 colony", { colony_boundary(colony, fauna, world, &flora.0) });
    stage.finish(world, flora, fauna, threads);
}

/// Lend the concurrent CPU water leg's tick-start fields to biology.
fn sys_read_copy(
    mut w: ResMut<VoxelWorld>,
    mut lagged: ResMut<LaggedWorld>,
    mut lend: ResMut<Lend>,
) {
    lagged.0.take_readable_from(&mut w.0, &mut lend.0);
}

/// The whole water leg, in the chained tick's phase order, as one system on the thread
/// running the schedule ([`NonSendMarker`]): the exchange keeps a world-sized scratch per
/// calling thread, so the leg must not wander across pool workers.
fn sys_water_leg(
    _main: NonSendMarker,
    mut w: ResMut<VoxelWorld>,
    lagged: Res<LaggedWorld>,
    mut lend: ResMut<Lend>,
    config: Res<SimConfig>,
    mut backend: ResMut<WaterBackendState>,
) {
    let threads = config.overlap_split().0;
    let w = &mut w.0;
    cubarium_voxel::voxel_phase!(WaterLeg, {
        // The water the read copy was lent at the tick's start, back before anything
        // reads it; the plants and animals are reading the copy meanwhile.
        cubarium_voxel::voxel_phase!(ReadCopy, {
            w.restore_water_from(&lagged.0, &mut lend.0, threads)
        });
        run_water_leg(w, threads, &mut backend);
    });
}

/// The device owns the next water state. Biology can finish on the live mirror before
/// readback. A serial CPU leg also reads in place, before its first water write.
fn sys_water_in_place(
    _main: NonSendMarker, mut world: ResMut<VoxelWorld>, mut flora: ResMut<FloraLayer>,
    mut fauna: FaunaParam, mut colony: ColonyParam, mut pending: ResMut<PendingDrink>,
    mut senses: Option<ResMut<SenseField>>, config: Res<SimConfig>, mut backend: ResMut<WaterBackendState>,
) {
    let (water_threads, bio_threads) = config.overlap_split();
    let w = &mut world.0;
    #[cfg(feature = "profile")]
    let timer = || cubarium_voxel::profile::start(cubarium_voxel::profile::Phase::WaterLeg);
    #[cfg(feature = "profile")]
    let mut water_timer = Some(timer());
    let mut read = |world: &cubarium_voxel::World| {
        #[cfg(feature = "profile")]
        drop(water_timer.take());
        in_place_bio(world, &mut flora, &mut fauna, &mut pending, senses.take(), &mut colony, bio_threads);
        #[cfg(feature = "profile")]
        { water_timer = Some(timer()); }
    };
    let ran = cubarium_voxel::voxel_spot!("tl.0 water_in_place (bio inside)", { backend.step_with(w, water_threads, Some(&mut read)) });
    cubarium_voxel::voxel_spot!("tl.9 water_finish", { finish_water_leg(w, water_threads, ran) });
}

pub(crate) fn run_water_leg(w: &mut cubarium_voxel::World, threads: usize, backend: &mut WaterBackendState) {
    let ran = backend.step_with(w, threads, None);
    finish_water_leg(w, threads, ran);
}

fn finish_water_leg(w: &mut cubarium_voxel::World, threads: usize, ran: GpuRan) {
    if ran == GpuRan::No {
        water::rain_with(w, threads);
        water::evaporate_with(w, threads);
    }
    if ran != GpuRan::Yes {
        run_cpu_substeps(w, threads);
    }
    if w.water_due() {
        // Drainage and the water table on the slow water clock; the spring and outlet
        // every water step (`water::slow_phases`, `Config::slow_water_every`).
        water::slow_phases(w, threads);
    }
}

fn run_cpu_substeps(w: &mut cubarium_voxel::World, threads: usize) {
    let substeps = w.config().water_substeps.max(1);
    let sub_dt = cubarium_voxel::DT / substeps as f64;
    // A training world's coarse water ([`cubarium_voxel::World::set_water_every`]):
    // the lateral and groundwater phases on one tick in `every`, as the chained tick.
    let due = w.water_due();
    for _ in 0..substeps {
        water::infiltrate(w, sub_dt, threads);
        water::fall(w, threads);
        if due {
            water::exchange(w, threads);
        }
    }
}

/// GPU-WATER-D: what [`WaterBackendState::step`] did this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GpuRan {
    /// Nothing: the CPU steps the whole leg.
    #[default]
    No,
    /// The weather and the substeps.
    Yes,
    /// The weather only (the device failed after it): the CPU steps the substeps.
    WeatherOnly,
}

/// **The water backend's state** (GPU-WATER-D, `world.water_backend`): the GPU leg, opened on
/// the first tick that asks for it, and what it did this tick. With `water_backend = "cpu"`
/// it stays empty and costs one comparison a tick; `gpu` is the default (GPU-WATER-DEFAULT).
/// The device is this sim's own (headless, the high-performance adapter or the one
/// `CUBARIUM_GPU` names); where it cannot be opened (no adapter, or refused: the kill switch,
/// an agent's or labd's run naming no card, a test not opted in, `cubarium_water_gpu::guard`),
/// or fails, the CPU steps the water from then on, said once.
#[derive(Resource, Default)]
pub struct WaterBackendState {
    #[cfg(feature = "gpu-water")]
    leg: Option<cubarium_water_gpu::leg::GpuLeg>,
    /// How the device is opened (`GpuLeg::open` when `None`; a test's failing opener).
    #[cfg(feature = "gpu-water")]
    opener: Option<fn() -> anyhow::Result<cubarium_water_gpu::leg::GpuLeg>>,
    /// The GPU is off for this sim (no adapter, or it failed).
    off: bool,
    /// Said once that the world asks for what the GPU does not run.
    warned: bool,
    /// This tick's.
    pub ran: GpuRan,
    /// The last GPU tick's numbers.
    #[cfg(feature = "gpu-water")]
    pub last: Option<cubarium_water_gpu::Tick>,
}

impl WaterBackendState {
    /// Step the water's weather and substeps on the GPU when the world asks for it and the GPU
    /// can: what ran ([`GpuRan`]). The slow phases are the caller's either way.
    pub fn step(&mut self, w: &mut cubarium_voxel::World) -> GpuRan {
        self.step_with(w, cubarium_voxel::default_threads(), None)
    }

    fn step_with(&mut self, w: &mut cubarium_voxel::World, threads: usize, mut reader: Option<&mut dyn FnMut(&cubarium_voxel::World)>) -> GpuRan {
        self.ran = self.try_step(w, threads, &mut reader);
        if let Some(read) = reader { read(w); }
        self.ran
    }

    /// A state whose device opens with `open` (a test's stand-in for an adapter).
    #[cfg(feature = "gpu-water")]
    pub fn with_opener(open: fn() -> anyhow::Result<cubarium_water_gpu::leg::GpuLeg>) -> WaterBackendState {
        WaterBackendState { opener: Some(open), ..WaterBackendState::default() }
    }

    /// The GPU is off for this sim: no device, or it failed.
    pub fn is_off(&self) -> bool {
        self.off
    }

    /// The GPU water device's name, when one is open.
    pub fn device(&self) -> Option<String> {
        #[cfg(feature = "gpu-water")]
        {
            self.leg.as_ref().map(|l| format!("{} ({})", l.gpu().name, l.gpu().driver))
        }
        #[cfg(not(feature = "gpu-water"))]
        {
            None
        }
    }

    #[cfg(not(feature = "gpu-water"))]
    fn try_step(&mut self, w: &mut cubarium_voxel::World, _threads: usize, _reader: &mut Option<&mut dyn FnMut(&cubarium_voxel::World)>) -> GpuRan {
        if w.config().water_backend == cubarium_voxel::WaterBackend::Gpu && !self.warned {
            eprintln!("water: water_backend = \"gpu\", but this build has no GPU water (feature gpu-water); the CPU steps the water");
            self.warned = true;
        }
        GpuRan::No
    }

    #[cfg(feature = "gpu-water")]
    fn try_step(&mut self, w: &mut cubarium_voxel::World, threads: usize, reader: &mut Option<&mut dyn FnMut(&cubarium_voxel::World)>) -> GpuRan {
        use cubarium_water_gpu::leg::{Failed, GpuLeg, Unsupported};
        if w.config().water_backend != cubarium_voxel::WaterBackend::Gpu || self.off {
            self.leg = None;
            return GpuRan::No;
        }
        if self.leg.is_none() {
            match self.opener.map_or_else(GpuLeg::open, |open| open()) {
                Ok(l) => {
                    eprintln!("water: the GPU steps the water on {} ({})", l.gpu().name, l.gpu().driver);
                    self.leg = Some(l);
                }
                Err(e) => {
                    eprintln!("water: no GPU for the water ({e:#}); the CPU steps it");
                    self.off = true;
                    return GpuRan::No;
                }
            }
        }
        let leg = self.leg.as_mut().expect("just opened");
        match leg.step_with(w, threads, reader.take()) {
            Ok(t) => {
                self.last = Some(t);
                GpuRan::Yes
            }
            Err(e) if e.downcast_ref::<Unsupported>().is_some() => {
                leg.reset();
                if !self.warned {
                    eprintln!("water: {e}; the CPU steps it");
                    self.warned = true;
                }
                GpuRan::No
            }
            Err(e) => {
                eprintln!("water: the GPU water failed ({e:#}); the CPU steps the water from here on");
                let after = e.downcast_ref::<Failed>().is_some_and(|f| f.after_weather);
                self.off = true;
                self.leg = None;
                if after { GpuRan::WeatherOnly } else { GpuRan::No }
            }
        }
    }
}

/// The chained tick's GPU water: [`WaterBackendState::step`].
fn sys_gpu_water(mut w: ResMut<VoxelWorld>, mut backend: ResMut<WaterBackendState>, config: Res<SimConfig>, pool: Option<Res<WaterPool>>) {
    backend.step_with(&mut w.0, water_threads(&config, pool.as_deref()), None);
}

/// The CPU's rain and evaporation run: the GPU did not step the weather.
fn cpu_weather(backend: Res<WaterBackendState>) -> bool {
    backend.ran == GpuRan::No
}

/// The CPU's substeps run: the GPU did not step them.
fn cpu_substeps(backend: Res<WaterBackendState>) -> bool {
    backend.ran != GpuRan::Yes
}

/// The bio leg's starts, against the read copy: the plant clock and, on a plant tick,
/// the plant step's prep (pruning, drowning, the cover's prep); then the animals' clock,
/// terrain and maintenance, whose voiding writes the plants' ground.
fn sys_bio_begin(
    lagged: Res<LaggedWorld>,
    mut flora: ResMut<FloraLayer>,
    mut fauna: FaunaParam,
    mut stage: ResMut<BioStage>,
    config: Res<SimConfig>,
) {
    stage.begin(&lagged.0, &mut flora, &mut fauna, config.overlap_split().1, None);
}

/// The bio leg's reads. On a plant tick the plants' (light, the drink's plan) and the
/// animals' (the litter field, the controller stage) run side by side: both read the
/// plant layer through `&Flora`, the plants write only their [`PlantStep`] and the animals
/// only themselves and the senses. Then the drink is planned and handed out for the
/// live world to take beside the rest of the leg.
///
/// [`PlantStep`]: cubarium_voxel_flora::PlantStep
fn sys_bio_reads(
    lagged: Res<LaggedWorld>,
    mut flora: ResMut<FloraLayer>,
    mut fauna: FaunaParam,
    mut stage: ResMut<BioStage>,
    mut pending: ResMut<PendingDrink>,
    config: Res<SimConfig>,
    mut senses: Option<ResMut<SenseField>>,
) {
    stage.read(&lagged.0, &mut flora, &mut fauna, &mut pending,
        senses.as_deref_mut().map(|s| &mut s.0), config.overlap_split().1);
}

/// The rest of the bio leg: the plant step's feed, growth, decomposition, seeds and
/// crowns, then the animals' act, births, deaths and burrs — which eat what this step
/// grew.
fn sys_bio_finish(
    lagged: Res<LaggedWorld>,
    mut flora: ResMut<FloraLayer>,
    mut fauna: FaunaParam,
    mut stage: ResMut<BioStage>,
    config: Res<SimConfig>,
) {
    stage.finish(&lagged.0, &mut flora, &mut fauna, config.overlap_split().1);
}

impl BioStage {
    /// `drinkers`: in place, the colony's protected cistern cells, and the wild drinkers'
    /// fields warm here **beside the plants' start** rather than before the leg. Both read
    /// this world's water as the controllers will; the plants' start writes the plant layer
    /// and the warm-up only the animals' drinking fields, which nothing reads before the
    /// animals' own start. `None` on the copied path, which warmed them before the lend.
    fn begin(&mut self, world: &cubarium_voxel::World, flora: &mut FloraLayer, fauna: &mut FaunaParam, threads: usize,
        drinkers: Option<&rustc_hash::FxHashSet<[u32; 3]>>) {
        self.plant = cubarium_voxel::voxel_spot!("tl.1 plant_begin", {
            match drinkers {
                Some(protected) => {
                    let fl = &mut flora.0;
                    let warm = &mut *fauna;
                    let mut plant = None;
                    let started = &mut plant;
                    side_by_side(threads,
                        || *started = cubarium_voxel::voxel_spot!("tl.1a plant_begin (beside)", { fl.begin_planned_clocked(world, threads) }),
                        || cubarium_voxel::voxel_spot!("tl.1b drinkers (beside)", { warm.warm_wild_drinkers(&world.view(), protected) }),
                    );
                    plant
                }
                None => flora.0.begin_planned_clocked(world, threads),
            }
        });
        self.animal = Some(cubarium_voxel::voxel_spot!("tl.2 animal_begin", { fauna.begin_tick(world, &mut flora.0, threads) }));
    }

    fn read(&mut self, world: &cubarium_voxel::World, flora: &mut FloraLayer, fauna: &mut FaunaParam,
        pending: &mut PendingDrink, senses: Option<&mut Senses>, threads: usize) {
        let animal = self.animal.as_ref().expect("the bio leg's start ran this tick");
        if let Some(step) = self.plant.as_mut() {
            let fl = &flora.0;
            cubarium_voxel::voxel_spot!("tl.3 reads_side_by_side", {
            side_by_side(threads,
                || cubarium_voxel::voxel_spot!("tl.3a plant_reads (beside)", { fl.read_planned(step, world, threads) }),
                || cubarium_voxel::voxel_spot!("tl.3b animal_reads (beside)", { fauna.read_tick(animal, world, fl, senses, threads) }),
            );
            });
            cubarium_voxel::voxel_spot!("tl.4 plan_drink", { flora.0.plan_drink(step, world, threads) });
        } else {
            cubarium_voxel::voxel_spot!("tl.3 animal_reads (alone)", { fauna.read_tick(animal, world, &flora.0, senses, threads) });
        }
        pending.0 = cubarium_voxel::voxel_spot!("tl.5 take_plan", { flora.0.take_drink_plan() });
    }

    fn finish(&mut self, world: &cubarium_voxel::World, flora: &mut FloraLayer, fauna: &mut FaunaParam, threads: usize) {
        if let Some(step) = self.plant.take() {
            cubarium_voxel::voxel_spot!("tl.7 plant_finish", { flora.0.finish_planned(step, world, threads) });
        }
        let animal = self.animal.take().expect("the bio leg's start ran this tick");
        cubarium_voxel::voxel_spot!("tl.8 animal_finish", { fauna.finish_tick(animal, world, &mut flora.0) });
    }
}

/// `a` and `b` at once on the compute pool with more than one thread, else one after the
/// other. Each splits its own work over the same pool.
fn side_by_side(threads: usize, a: impl FnOnce() + Send, b: impl FnOnce() + Send) {
    if threads > 1 {
        let pool = ComputeTaskPool::get_or_init(|| TaskPoolBuilder::new().num_threads(threads).build());
        pool.scope(|scope| {
            scope.spawn(async move { a() });
            scope.spawn(async move { b() });
        });
    } else {
        a();
        b();
    }
}

/// The planned drink withdrawn from the live world once this tick's water is done, each
/// voxel bounded by what it holds now. Runs beside the animal step, which reads only the
/// read copy; on the schedule's thread, like the water leg.
/// PAR-START: the bounds and the withdrawal split over the pools, the same receipts at any
/// thread count ([`cubarium_voxel_flora::DrinkPlan::withdraw_with`]).
fn sys_withdraw(_main: NonSendMarker, mut w: ResMut<VoxelWorld>, mut pending: ResMut<PendingDrink>, config: Res<SimConfig>) {
    if let Some(plan) = pending.0.as_mut() {
        let threads = config.overlap_split().0;
        cubarium_voxel::voxel_spot!("tl.10 withdraw", { cubarium_voxel::voxel_phase!(Settle, { plan.withdraw_with(&mut w.0, threads) }) });
    }
}

/// The barrier: the withdrawn drink booked in the plant layer, each shortfall off whoever
/// asked.
fn sys_settle(mut flora: ResMut<FloraLayer>, mut pending: ResMut<PendingDrink>) {
    if let Some(plan) = pending.0.take() {
        cubarium_voxel::voxel_spot!("tl.11 finish_drink", { flora.0.finish_drink(plan) });
    }
}

/// Accounting is valid between ticks: phase-local temporaries have been returned.
impl cubarium_voxel::memory::HeapBytes for Sim {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        self.world().heap_bytes(r, &child(p, "world"));
        self.flora().heap_bytes(r, &child(p, "flora"));
        self.fauna.heap_bytes(r, &child(p, "fauna"));
        let ecs = self.fauna.ecs();
        if let Some(w) = ecs.get_resource::<LaggedWorld>() {
            w.0.heap_bytes(r, &child(p, "lagged_world"));
        }
        if let Some(lend) = ecs.get_resource::<Lend>() {
            lend.0.heap_bytes(r, &child(p, "lend"));
        }
        if let Some(pending) = ecs.get_resource::<PendingDrink>() {
            pending.0.heap_bytes(r, &child(p, "pending_drink"));
        }
        if let Some(senses) = self.senses() {
            senses.heap_bytes(r, &child(p, "senses"));
        }
    }
}

/// **A landing on the layers** ([`Sim::land_with`], LANDING-PROVISIONS, SUMMON-AGES): `n`
/// colonists (none: the landing party knob, `fauna.settlement.landing.party`) round `at`
/// (metres), each placed as [`crate::edit::Edit::place_animal`] places a colonist (grown, its
/// reserve and stomach full, at `ages`), with their store and its provisions. The store is
/// placed at the first colonist when the colony has none (ORDERS-UI-LIVE: without one no drone
/// can fly an order out); otherwise the meals go into the colony's first store, the drones'
/// origin. The first colonist's id and how many landed (a valid request can exhaust suitable
/// places: the actual count). A re-founded save's landing party ([`crate::refound`]) is this
/// call. Between ticks only.
pub fn land_layers(
    world: &cubarium_voxel::World,
    flora: &mut Flora,
    fauna: &mut Fauna,
    at: [f64; 3],
    n: Option<u32>,
    ages: cubarium_voxel_fauna::ArrivalAge,
) -> Result<(Option<u64>, u32), String> {
    let n = n.unwrap_or(fauna.config().settlement.landing.party);
    let c = world.config();
    if !at.iter().all(|v| v.is_finite())
        || at[0] < 0.0
        || at[0] >= f64::from(c.width) * c.voxel_m
        || at[1] < 0.0
        || at[1] >= f64::from(c.height) * c.voxel_m
        || at[2] < 0.0
        || at[2] >= f64::from(c.depth) * c.voxel_m
        || n == 0
        || u64::from(n) > u64::from(c.width) * u64::from(c.depth)
    {
        return Err("spawn needs an in-world point and a positive count no larger than the world's column count".into());
    }
    let mut first = None;
    let mut count = 0;
    for _ in 0..n {
        let spec = cubarium_voxel_fauna::BodySpec { fullness: Some(1.0), stomach: Some(1.0), heading_rad: 0.0, age: ages, ..cubarium_voxel_fauna::BodySpec::default() };
        let placed = crate::edit::Edit::new(world, flora, fauna)
            .place_animal(cubarium_voxel_fauna::Founder::Colonist, crate::edit::At::Point { x_m: at[0], y_m: at[1], z_m: at[2], aloft: false }, spec)
            .and_then(|p| match p {
                cubarium_voxel_fauna::Placed::Body { id, .. } => Ok(id),
                other => Err(format!("a colonist placement made {other:?}")),
            });
        match placed {
            Ok(id) => {
                first.get_or_insert(id);
                count += 1;
            }
            Err(e) if count == 0 => return Err(e),
            Err(_) => break,
        }
    }
    let mut store = cubarium_voxel_colony::state(fauna).stores.0.iter().map(|s| s.id).min();
    if let Some(id) = first.filter(|_| store.is_none()) {
        if let Some(a) = fauna.view().animals.iter().find(|a| a.id == id).copied() {
            let (v, cap) = (c.voxel_m, fauna.config().settlement.store_organic);
            store = Some(cubarium_voxel_colony::place_store(fauna, [a.pose.x, a.pose.y_m, a.pose.z], v, cap)?);
        }
    }
    if let Some(store) = store.filter(|_| count > 0) {
        cubarium_voxel_colony::provision(fauna, store, count, c.day.day_s())?;
    }
    Ok((first, count))
}
